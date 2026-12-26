//
//  MidiInbox.swift
//  Dub
//

import Foundation
import os

/// What controllers say, from whichever thread hears it to the main one, in
/// order. What comes while the main thread is busy waits in one batch.
final class MidiInbox: @unchecked Sendable {
    private struct Post {
        var events: [MidiEvent] = []
        var isOnItsWay = false
    }
    private let post = OSAllocatedUnfairLock(initialState: Post())
    private let heard: @MainActor ([MidiEvent], TimeInterval) -> Void

    init(_ heard: @escaping @MainActor ([MidiEvent], TimeInterval) -> Void) { self.heard = heard }

    func put(_ events: [MidiEvent]) {
        guard !events.isEmpty else { return }
        let wake = post.withLock { post -> Bool in
            post.events += events
            defer { post.isOnItsWay = true }
            return !post.isOnItsWay
        }
        guard wake else { return }
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated { self?.deliver() }
        }
    }

    @MainActor
    private func deliver() {
        let events = post.withLock { post -> [MidiEvent] in
            defer { post = Post() }
            return post.events
        }
        heard(events, ProcessInfo.processInfo.systemUptime)
    }
}
