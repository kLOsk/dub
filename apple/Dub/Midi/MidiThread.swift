//
//  MidiThread.swift
//  Dub
//
//  Where Dub talks to CoreMIDI. CoreMIDI reports a controller plugged in or
//  out on the run loop of the thread that first opened it, so that thread
//  has to stay and to have one: a dispatch queue's worker does not, and
//  nothing was ever reported there. Nor can it be the main thread, which
//  would stand still while the Mac's MIDI server starts, for seconds.
//

import Foundation

final class MidiThread: @unchecked Sendable {
    /// One for the app's whole life.
    static let shared = MidiThread()

    private let loop: CFRunLoop

    private init() {
        let ready = DispatchSemaphore(value: 0)
        let box = LoopBox()
        let thread = Thread {
            box.loop = CFRunLoopGetCurrent()
            // A run loop with nothing to wait for ends at once.
            RunLoop.current.add(NSMachPort(), forMode: .common)
            ready.signal()
            CFRunLoopRun()
        }
        thread.name = "dub.midi"
        thread.qualityOfService = .userInteractive
        thread.start()
        ready.wait()
        loop = box.loop ?? CFRunLoopGetMain()
    }

    private final class LoopBox: @unchecked Sendable {
        var loop: CFRunLoop?
    }

    /// Do this there, in order.
    func run(_ work: @escaping @Sendable () -> Void) {
        CFRunLoopPerformBlock(loop, CFRunLoopMode.commonModes.rawValue, work)
        CFRunLoopWakeUp(loop)
    }

    /// The same, and wait for it, but not for long.
    func runAndWait(_ work: @escaping @Sendable () -> Void) {
        let done = DispatchSemaphore(value: 0)
        run {
            work()
            done.signal()
        }
        _ = done.wait(timeout: .now() + 0.3)
    }
}
