//
//  ScratchLinePicture.swift
//  Dub
//
//  The scratch written down as the hand makes it: across is one bar of the
//  tune underneath, up and down is where the needle is in the sound. How a
//  scratch is drawn on paper, against the beat (Daniel, 2026-12-28).
//

import AppKit
import DubCore
import Metal
import MetalKit

final class ScratchLinePicture: ScratchPicture {
    /// `LineUniforms` in `ScratchRecord.metal`.
    struct Uniforms {
        var size = SIMD2<Float>()
        var pointsPerPixel: Float = 1
        var beats: UInt32 = 0
        var now: Float = 0
        var startLine: Float = 0
        var foot: Float = 0
        var pad: Float = 0
        var tint = SIMD4<Float>()
    }

    /// `Stroke` in `ScratchRecord.metal`.
    struct Stroke {
        var a: SIMD2<Float>
        var b: SIMD2<Float>
        var halfWidth: Float
        var pad: Float = 0
        var pad2 = SIMD2<Float>()
        var colour: SIMD4<Float>
    }

    private static let mostStrokes = 1400
    private static let frames = 3

    private static func pipelines(
        _ device: MTLDevice
    ) throws -> (ground: MTLRenderPipelineState, strokes: MTLRenderPipelineState) {
        let ground = try device.scratchPipeline(fragment: "scratchLineGround")
        let strokes = try device.scratchPipeline(
            vertex: "scratchStrokeVertex", fragment: "scratchStrokeFragment"
        ) {
            $0.isBlendingEnabled = true
            $0.rgbBlendOperation = .max
            $0.alphaBlendOperation = .max
        }
        return (ground, strokes)
    }

    static func warm(_ device: MTLDevice) throws { _ = try pipelines(device) }

    private let ground: MTLRenderPipelineState
    private let strokes: MTLRenderPipelineState
    private let digits: MTLTexture
    private let buffers: [MTLBuffer]
    private var frame = 0
    private let tint: SIMD4<Float>
    private let source: () -> ScratchPrint?
    private let generation: () -> UInt64
    private let position: (UInt64?) -> Double
    private let clock: ScratchBarClock

    private var seen: UInt64?
    private var printed = ScratchPrint()
    private(set) var pen = ScratchPen()

    init(
        device: MTLDevice, tint: SIMD4<Float>, clock: ScratchBarClock,
        generation: @escaping () -> UInt64, printed: @escaping () -> ScratchPrint?,
        position: @escaping (UInt64?) -> Double
    ) throws {
        (ground, strokes) = try Self.pipelines(device)
        guard let image = Self.digitSheet() else { throw ScratchPaneError.noImage }
        digits = try MTKTextureLoader(device: device).newTexture(
            cgImage: image,
            options: [.SRGB: false, .textureUsage: MTLTextureUsage.shaderRead.rawValue])
        buffers = (0..<Self.frames).compactMap { _ in
            device.makeBuffer(
                length: Self.mostStrokes * MemoryLayout<Stroke>.stride, options: .storageModeShared)
        }
        guard buffers.count == Self.frames else { throw ScratchPaneError.noDevice }
        self.tint = tint
        self.clock = clock
        self.generation = generation
        source = printed
        self.position = position
    }

    convenience init(
        device: MTLDevice, engine: DubEngine, deckIdx: UInt64, tint: SIMD4<Float>,
        parked: ScratchTuneGrid?
    ) throws {
        try self.init(
            device: device, tint: tint,
            clock: ScratchBarClock(engine: engine, deckIdx: deckIdx, parked: parked),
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
        if seen != now, let fresh = source() {
            seen = now
            printed = fresh
            pen = ScratchPen()
        }
        pen.move(to: position(hostTimeNs), at: clock.now(hostTimeNs: hostTimeNs), on: printed)
    }

    func draw(_ encoder: MTLRenderCommandEncoder, pixels: CGSize, pointsPerPixel: Float) {
        let size = SIMD2(Float(pixels.width), Float(pixels.height)) * pointsPerPixel
        let page = ScratchPage(size: size, numbered: pen.beats > 0)
        var u = Uniforms()
        u.size = size
        u.pointsPerPixel = pointsPerPixel
        u.beats = UInt32(pen.beats)
        u.now = Float(pen.bars - pen.bars.rounded(.down))
        u.startLine = page.y(0)
        u.foot = page.foot
        u.tint = tint
        encoder.setRenderPipelineState(ground)
        encoder.setFragmentBytes(&u, length: MemoryLayout<Uniforms>.stride, index: 0)
        encoder.setFragmentTexture(digits, index: 0)
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)

        frame = (frame + 1) % Self.frames
        let buffer = buffers[frame]
        let room = buffer.contents().bindMemory(to: Stroke.self, capacity: Self.mostStrokes)
        var count = 0
        pen.forEachStroke(on: page) { stroke in
            guard count < Self.mostStrokes else { return }
            room[count] = stroke
            count += 1
        }
        guard count > 0 else { return }
        encoder.setRenderPipelineState(strokes)
        encoder.setVertexBytes(&u, length: MemoryLayout<Uniforms>.stride, index: 0)
        encoder.setVertexBuffer(buffer, offset: 0, index: 1)
        encoder.setFragmentBytes(&u, length: MemoryLayout<Uniforms>.stride, index: 0)
        encoder.drawPrimitives(
            type: .triangleStrip, vertexStart: 0, vertexCount: 4, instanceCount: count)
    }

    /// 1…8 side by side, white on black, four times the size they are shown.
    private static func digitSheet() -> CGImage? {
        let cell = CGSize(width: 44, height: 60)
        guard let context = CGContext(
            data: nil, width: Int(cell.width) * 8, height: Int(cell.height), bitsPerComponent: 8,
            bytesPerRow: 0, space: CGColorSpaceCreateDeviceGray(),
            bitmapInfo: CGImageAlphaInfo.none.rawValue)
        else { return nil }
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
        for number in 1...8 {
            let digit = NSAttributedString(
                string: "\(number)",
                attributes: [
                    .font: NSFont.monospacedDigitSystemFont(ofSize: 44, weight: .bold),
                    .foregroundColor: NSColor.white,
                ])
            let size = digit.size()
            digit.draw(at: NSPoint(
                x: CGFloat(number - 1) * cell.width + (cell.width - size.width) / 2,
                y: (cell.height - size.height) / 2))
        }
        return context.makeImage()
    }
}
