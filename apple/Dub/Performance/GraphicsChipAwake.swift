//
//  GraphicsChipAwake.swift
//  Dub
//
//  A MacBook Pro with two graphics chips puts the fast one to sleep and
//  wakes it for a picture. For those 0.7 s the kernel is late with packets
//  for a USB interface, and the decks go silent: six wakings cost the SL 1
//  1.3 s of sound, and the SL 3 0.2 s and the two it takes to open again
//  (measured 2027-01-01, and none with the chip kept awake). So it stays
//  awake while an interface is open. Held by a device alone it still goes
//  to sleep after 6 s: it wants work.
//

import Foundation
import Metal

final class GraphicsChipAwake: @unchecked Sendable {

    /// Well inside the 6 s it falls asleep after.
    static let every: TimeInterval = 2

    /// A little work for the fast chip, done when it returns.
    typealias Nudge = () -> Void

    private let queue = DispatchQueue(label: "dub.graphics-chip", qos: .utility)
    private let makeNudge: () -> Nudge?
    private var timer: DispatchSourceTimer?

    init(makeNudge: @escaping () -> Nudge? = GraphicsChipAwake.sleepingChip) {
        self.makeNudge = makeNudge
    }

    deinit { timer?.cancel() }

    /// An interface is about to be opened. Waits for the chip, up to a
    /// second, so that it does not wake under the first bars: not for the
    /// main thread.
    func interfaceOpens() {
        queue.sync {
            guard timer == nil, let nudge = makeNudge() else { return }
            nudge()
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.schedule(deadline: .now() + Self.every, repeating: Self.every, leeway: .milliseconds(200))
            timer.setEventHandler(handler: nudge)
            timer.resume()
            self.timer = timer
        }
    }

    func interfaceClosed() {
        queue.async { self.letGo() }
    }

    private func letGo() {
        timer?.cancel()
        timer = nil
    }

    /// Nil on a Mac with one chip, where there is nothing to wake.
    private static func sleepingChip() -> Nudge? {
        let chips = MTLCopyAllDevices().filter { !$0.isRemovable }
        guard chips.contains(where: \.isLowPower),
              let chip = chips.first(where: { !$0.isLowPower }),
              let queue = chip.makeCommandQueue(),
              let scrap = chip.makeBuffer(length: 16, options: .storageModePrivate)
        else { return nil }
        return {
            guard let work = queue.makeCommandBuffer(), let fill = work.makeBlitCommandEncoder() else { return }
            fill.fill(buffer: scrap, range: 0..<scrap.length, value: 0)
            fill.endEncoding()
            work.commit()
            work.waitUntilCompleted()
        }
    }
}
