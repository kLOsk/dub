//
//  ScratchRecordPicture.swift
//  Dub
//
//  The record a Quick Scratch puts on the deck (Daniel, 2026-12-28): it turns
//  with the platter, its sound printed round it and a sticker where the sound
//  starts, as scratch DJs mark a record.
//

import DubCore
import Metal
import MetalKit

final class ScratchRecordPicture: ScratchPicture {
    /// `RecordUniforms` in `ScratchRecord.metal`.
    struct Uniforms {
        var size = SIMD2<Float>()
        var pointsPerPixel: Float = 1
        var radius: Float = 0
        var playhead: Float = 0
        var turned: Float = 0
        var turnSecs: Float = 1.8
        var roundSecs: Float = 0
        var soundSecs: Float = 0
        var chunkSecs: Float = 0
        var colourLift: Float = 0
        var chunks: UInt32 = 0
        var bandSlots: UInt32 = 0
        var chunksPerBand: UInt32 = 8
        var markerIsStart: UInt32 = 1
        var markerWide: Float = 17
        /// 0 on a pad: no needle, no hole and no grooves to be seen.
        var onTheDeck: UInt32 = 1
    }

    private static func pipeline(_ device: MTLDevice) throws -> MTLRenderPipelineState {
        try device.scratchPipeline(fragment: "scratchRecordFragment")
    }

    static func warm(_ device: MTLDevice) throws { _ = try pipeline(device) }

    private let device: MTLDevice
    private let pipeline: MTLRenderPipelineState
    private let empty: MTLBuffer
    private let label: MTLTexture
    /// Read again when the record is pressed again, live, under the needle.
    private let reload: () -> ScratchPrint?
    private let generation: () -> UInt64
    /// Where the needle is, seconds from the marker, at a host time.
    private let position: (UInt64?) -> Double

    private var seen: UInt64?
    private var printed = ScratchPrint()
    private var columns: MTLBuffer?
    private var bands: MTLBuffer?
    private var secs: Double = 0
    private let onTheDeck: Bool

    init(
        device: MTLDevice, label: CGImage, onTheDeck: Bool = true,
        generation: @escaping () -> UInt64, printed: @escaping () -> ScratchPrint?,
        position: @escaping (UInt64?) -> Double
    ) throws {
        self.device = device
        pipeline = try Self.pipeline(device)
        guard let empty = device.makeBuffer(length: 256, options: .storageModeShared) else {
            throw ScratchPaneError.noDevice
        }
        self.empty = empty
        self.label = try MTKTextureLoader(device: device).newTexture(
            cgImage: label,
            options: [
                .SRGB: false, .generateMipmaps: true,
                .textureUsage: MTLTextureUsage.shaderRead.rawValue,
            ])
        self.generation = generation
        self.onTheDeck = onTheDeck
        reload = printed
        self.position = position
    }

    /// The record on `deckIdx`, as the engine plays it.
    convenience init(device: MTLDevice, engine: DubEngine, deckIdx: UInt64, label: CGImage) throws {
        try self.init(
            device: device, label: label,
            generation: { engine.peaksGeneration(deckIdx: deckIdx) },
            printed: { ScratchPrint(engine.quickScratchPrint(deckIdx: deckIdx)) },
            position: { at in
                let info = at.map {
                    engine.positionSnapshotAtHostTime(deckIdx: deckIdx, hostTimeNs: $0)
                } ?? engine.positionSnapshot(deckIdx: deckIdx)
                return info.playheadSecsUnclamped
            })
    }

    func prepare(hostTimeNs: UInt64?) {
        let now = generation()
        // Left as it was while the engine has none: the scratch is just
        // ending, and the column goes with the next poll.
        if seen != now, let fresh = reload() {
            seen = now
            printed = fresh
            columns = fresh.columns.withUnsafeBytes { buffer($0) }
            bands = fresh.bands.withUnsafeBytes { buffer($0) }
        }
        secs = position(hostTimeNs)
    }

    private func buffer(_ bytes: UnsafeRawBufferPointer) -> MTLBuffer? {
        guard let base = bytes.baseAddress, bytes.count > 0 else { return nil }
        return device.makeBuffer(bytes: base, length: bytes.count, options: .storageModeShared)
    }

    /// What the shader needs at `secs`. In doubles up to here: a record left
    /// running for an hour has a long way to its marker.
    static func uniforms(_ printed: ScratchPrint, secs: Double) -> Uniforms {
        var u = Uniforms()
        let turns = secs / printed.turnSecs
        let nearest = Int(turns.rounded())
        u.turned = Float(turns - turns.rounded(.down))
        u.turnSecs = Float(printed.turnSecs)
        u.soundSecs = Float(printed.soundSecs)
        u.chunkSecs = Float(max(printed.chunkSecs, 1e-6))
        u.colourLift = log(printed.colourGain)
        u.chunks = UInt32(printed.columns.count)
        u.bandSlots = UInt32(printed.bandSlots)
        u.chunksPerBand = printed.chunksPerBand
        if let round = printed.roundSecs {
            u.roundSecs = Float(round)
            u.playhead = Float(secs - (secs / round).rounded(.down) * round)
            u.markerIsStart = nearest % printed.turns == 0 ? 1 : 0
        } else {
            u.playhead = Float(secs)
            u.markerIsStart = nearest == 0 ? 1 : 0
        }
        return u
    }

    func draw(_ encoder: MTLRenderCommandEncoder, pixels: CGSize, pointsPerPixel: Float) {
        var u = Self.uniforms(printed, secs: secs)
        u.size = SIMD2(Float(pixels.width), Float(pixels.height)) * pointsPerPixel
        u.pointsPerPixel = pointsPerPixel
        u.radius = min(u.size.x, u.size.y) / 2 - (onTheDeck ? 1 : 0)
        if !onTheDeck {
            u.markerWide = 4
            u.onTheDeck = 0
        }
        encoder.setRenderPipelineState(pipeline)
        encoder.setFragmentBytes(&u, length: MemoryLayout<Uniforms>.stride, index: 0)
        encoder.setFragmentBuffer(columns ?? empty, offset: 0, index: 1)
        encoder.setFragmentBuffer(bands ?? empty, offset: 0, index: 2)
        encoder.setFragmentTexture(label, index: 0)
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
    }
}
