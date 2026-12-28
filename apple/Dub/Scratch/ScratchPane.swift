//
//  ScratchPane.swift
//  Dub
//
//  What the record and the scratch line have in common: a Metal layer drawn
//  by a render thread of its own, as the strips are, so a busy window cannot
//  hold a hand back on screen.
//

import DubCore
import Metal
import QuartzCore
import SwiftUI
import os

/// One picture, drawn whole every frame.
protocol ScratchPicture: AnyObject {
    /// Read what this frame shows. `hostTimeNs` is when it will be seen, in
    /// the engine's clock; `nil` is now.
    func prepare(hostTimeNs: UInt64?)
    /// Draw it. `pixels` is the target's size.
    func draw(_ encoder: MTLRenderCommandEncoder, pixels: CGSize, pointsPerPixel: Float)
}

enum ScratchPaneError: Error {
    case noDevice, noFunction(String), noImage
}

/// Draws a `ScratchPicture` into a layer.
final class ScratchPaneRenderer: MetalLayerRenderer, @unchecked Sendable {
    let device: MTLDevice
    private let queue: MTLCommandQueue
    private let picture: ScratchPicture
    private let inFlight = DispatchSemaphore(value: 3)

    init(device: MTLDevice, picture: ScratchPicture) throws {
        guard let queue = device.makeCommandQueue() else { throw ScratchPaneError.noDevice }
        self.device = device
        self.queue = queue
        self.picture = picture
    }

    func drawIfPossible(
        into metalLayer: CAMetalLayer, drawableSize: CGSize,
        targetEngineHostTimeNs: UInt64?, targetPresentSeconds: CFTimeInterval?
    ) {
        // The semaphore itself is held by the handler, never the renderer:
        // see `WaveformRenderer.drawIfPossible`.
        let semaphore = inFlight
        guard semaphore.wait(timeout: .now()) != .timedOut else { return }
        guard let drawable = metalLayer.nextDrawable(), let commands = queue.makeCommandBuffer()
        else {
            semaphore.signal()
            return
        }
        picture.prepare(hostTimeNs: targetEngineHostTimeNs)
        encode(
            into: drawable.texture, commands: commands,
            pointsPerPixel: 1 / Float(max(metalLayer.contentsScale, 1)))
        if let targetPresentSeconds {
            commands.present(drawable, atTime: targetPresentSeconds)
        } else {
            commands.present(drawable)
        }
        commands.addCompletedHandler { _ in semaphore.signal() }
        commands.commit()
    }

    private func encode(into texture: MTLTexture, commands: MTLCommandBuffer, pointsPerPixel: Float) {
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = texture
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 0)
        pass.colorAttachments[0].storeAction = .store
        guard let encoder = commands.makeRenderCommandEncoder(descriptor: pass) else { return }
        picture.draw(
            encoder, pixels: CGSize(width: texture.width, height: texture.height),
            pointsPerPixel: pointsPerPixel)
        encoder.endEncoding()
    }

    /// The picture as it stands, off the screen: what the tests compare.
    func image(points: CGSize, scale: CGFloat) throws -> CGImage {
        let wide = Int(points.width * scale)
        let high = Int(points.height * scale)
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm, width: wide, height: high, mipmapped: false)
        descriptor.usage = [.renderTarget]
        descriptor.storageMode = device.hasUnifiedMemory ? .shared : .managed
        guard let texture = device.makeTexture(descriptor: descriptor),
            let commands = queue.makeCommandBuffer()
        else { throw ScratchPaneError.noDevice }
        picture.prepare(hostTimeNs: nil)
        encode(into: texture, commands: commands, pointsPerPixel: Float(1 / scale))
        if descriptor.storageMode == .managed, let blit = commands.makeBlitCommandEncoder() {
            blit.synchronize(resource: texture)
            blit.endEncoding()
        }
        commands.commit()
        commands.waitUntilCompleted()
        var bytes = [UInt8](repeating: 0, count: wide * high * 4)
        texture.getBytes(
            &bytes, bytesPerRow: wide * 4, from: MTLRegionMake2D(0, 0, wide, high), mipmapLevel: 0)
        guard let provider = CGDataProvider(data: Data(bytes) as CFData),
            let space = CGColorSpace(name: CGColorSpace.sRGB),
            let image = CGImage(
                width: wide, height: high, bitsPerComponent: 8, bitsPerPixel: 32,
                bytesPerRow: wide * 4, space: space,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue
                    | CGBitmapInfo.byteOrder32Little.rawValue),
                provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { throw ScratchPaneError.noImage }
        return image
    }
}

private let scratchPipelines = OSAllocatedUnfairLock<[String: MTLRenderPipelineState]>(
    initialState: [:])

/// A pipeline over the whole view, or over `vertex`'s own shapes. `lay` says
/// how it goes over what is there.
///
/// Never on the main thread the first time: a build that has not run before
/// has its shaders compiled by a service of macOS, and that one once kept the
/// window waiting for 31 s (a first launch, 2026-12-28).
extension MTLDevice {
    func scratchPipeline(
        vertex: String = "scratchWholeView", fragment: String,
        lay: (MTLRenderPipelineColorAttachmentDescriptor) -> Void = { _ in }
    ) throws -> MTLRenderPipelineState {
        let key = "\(registryID) \(vertex) \(fragment)"
        if let made = scratchPipelines.withLock({ $0[key] }) { return made }
        let library = try makeDefaultLibrary(bundle: Bundle.main)
        guard let vertexFunction = library.makeFunction(name: vertex) else {
            throw ScratchPaneError.noFunction(vertex)
        }
        guard let fragmentFunction = library.makeFunction(name: fragment) else {
            throw ScratchPaneError.noFunction(fragment)
        }
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.label = "dub.scratch.\(fragment)"
        descriptor.vertexFunction = vertexFunction
        descriptor.fragmentFunction = fragmentFunction
        descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
        lay(descriptor.colorAttachments[0])
        let made = try makeRenderPipelineState(descriptor: descriptor)
        scratchPipelines.withLock { $0[key] = made }
        return made
    }
}

/// The view a picture is drawn in. `picture` is made anew when `id` changes
/// and when the window moves to a display another GPU drives, away from the
/// main thread (`scratchPipeline`).
struct ScratchPane: NSViewRepresentable {
    let engine: DubEngine
    let id: String
    let picture: (MTLDevice) throws -> ScratchPicture

    @MainActor
    final class Coordinator {
        fileprivate var view: ScratchPane
        fileprivate weak var host: WaveformMetalHostView?
        private var thread: WaveformRenderThread?
        private var renderer: ScratchPaneRenderer?
        private var device: MTLDevice?
        private var display: CGDirectDisplayID?
        /// Counts the pictures asked for: one that took so long that another
        /// was wanted meanwhile is dropped.
        private var asked = 0
        private static let making = DispatchQueue(label: "dub.scratch.make", qos: .userInteractive)

        init(_ view: ScratchPane) { self.view = view }

        fileprivate func build(on device: MTLDevice) {
            stop()
            guard let host else { return }
            self.device = device
            host.metalLayer.device = device
            host.metalLayer.drawableSize = host.currentDrawableSize
            let picture = view.picture
            let turn = asked
            Self.making.async { [weak self] in
                let made = Result { try ScratchPaneRenderer(device: device, picture: picture(device)) }
                DispatchQueue.main.async { self?.start(made, turn: turn) }
            }
        }

        private func start(_ made: Result<ScratchPaneRenderer, Error>, turn: Int) {
            guard turn == asked, let host else { return }
            do {
                let renderer = try made.get()
                let thread = WaveformRenderThread(
                    metalLayer: host.metalLayer, renderer: renderer,
                    hostTimeMapping: EngineHostTimeMapping(engine: view.engine),
                    label: "dub.scratch.render")
                if let display { thread.setCurrentDisplay(display) }
                // The tune under it goes on while the record is held still.
                thread.setContinuous(true)
                self.renderer = renderer
                self.thread = thread
            } catch {
                NSLog("ScratchPane \(view.id): \(error)")
            }
        }

        fileprivate func update(_ new: ScratchPane) {
            let changed = new.id != view.id
            view = new
            if changed, let device { build(on: device) }
        }

        /// Paced by the display it is on and drawn on the GPU that drives it
        /// (`WaveformMetalView.Coordinator.displayChanged`).
        fileprivate func displayChanged(_ id: CGDirectDisplayID) {
            display = id
            thread?.setCurrentDisplay(id)
            guard let current = device,
                let wanted = CGDirectDisplayCopyCurrentMetalDevice(id),
                wanted.registryID != current.registryID
            else { return }
            build(on: wanted)
        }

        fileprivate func stop() {
            asked += 1
            thread?.shutdown()
            thread = nil
            renderer = nil
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> WaveformMetalHostView {
        let host = WaveformMetalHostView(frame: .zero)
        host.metalLayer.isOpaque = false
        host.metalLayer.backgroundColor = nil
        context.coordinator.host = host
        if let device = WaveformView.preferredDevice() { context.coordinator.build(on: device) }
        host.onDisplayChange = { [weak coordinator = context.coordinator] in
            coordinator?.displayChanged($0)
        }
        return host
    }

    func updateNSView(_ host: WaveformMetalHostView, context: Context) {
        context.coordinator.update(self)
    }

    static func dismantleNSView(_ host: WaveformMetalHostView, coordinator: Coordinator) {
        coordinator.stop()
        host.onDisplayChange = nil
    }
}
