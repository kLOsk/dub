//
//  KontrolPort.swift
//  Dub
//
//  The Traktor Kontrols on the table, beside `MidiPort` and with the same
//  two ends: what they say arrives on the main thread as MIDI would, and
//  the lights they are sent are MIDI messages too. In between everything is
//  on a queue of its own, nowhere near the audio thread.
//

import Foundation

final class KontrolPort: @unchecked Sendable {
    private let inbox: MidiInbox
    /// On the main thread: the ones there are now, by name.
    private let changed: @MainActor ([String]) -> Void

    private let queue = DispatchQueue(label: "dub.kontrol", qos: .userInteractive)
    // On `queue` only.
    private var links: [KontrolLink] = []
    private var there: [String: Kontrol] = [:]

    init(
        heard: @escaping @MainActor ([MidiEvent], TimeInterval) -> Void,
        changed: @escaping @MainActor ([String]) -> Void
    ) {
        inbox = MidiInbox(heard)
        self.changed = changed
    }

    func start() {
        queue.async { [weak self] in
            guard let self, links.isEmpty else { return }
            links = [
                KontrolHid(.f1, on: queue) { [weak self] in self?.take($0, from: .f1) },
                KontrolUsb(.x1, on: queue) { [weak self] in self?.take($0, from: .x1) },
            ]
            for link in links { link.start() }
        }
    }

    /// Put these on their lights; those of other controllers are let be.
    func send(_ events: [MidiEvent]) {
        guard !events.isEmpty else { return }
        queue.async { [weak self] in self?.light(events) }
    }

    /// Put these on every pair of digits there is.
    func show(_ digits: KontrolDigits) {
        queue.async { [weak self] in
            guard let self else { return }
            for device in there.keys where there[device]?.show(digits) == true {
                if let frame = there[device]?.frame { link(to: device)?.write(frame) }
            }
        }
    }

    /// Everything off, and wait until it is out, but not for long.
    func goDark() {
        let done = DispatchSemaphore(value: 0)
        queue.async { [self] in
            for device in there.keys {
                there[device]?.goDark()
                if let frame = there[device]?.frame { link(to: device)?.writeNow(frame) }
            }
            done.signal()
        }
        _ = done.wait(timeout: .now() + 0.3)
    }

    // MARK: On the queue

    private func take(_ news: KontrolNews, from layout: KontrolLayout) {
        switch news {
        case .came:
            let new = Kontrol(layout)
            there[layout.device] = new
            link(to: layout.device)?.write(new.frame)
            tellWho()
        case .said(let report):
            guard let events = there[layout.device]?.read(report), !events.isEmpty else { return }
            inbox.put(events)
        case .gone:
            there[layout.device] = nil
            tellWho()
        }
    }

    private func light(_ events: [MidiEvent]) {
        for (device, events) in Dictionary(grouping: events, by: \.control.device) {
            guard there[device]?.light(events) == true, let frame = there[device]?.frame else { continue }
            link(to: device)?.write(frame)
        }
    }

    private func link(to device: String) -> KontrolLink? { links.first { $0.layout.device == device } }

    private func tellWho() {
        let names = there.keys.sorted()
        DispatchQueue.main.async { [changed] in
            MainActor.assumeIsolated { changed(names) }
        }
    }
}
