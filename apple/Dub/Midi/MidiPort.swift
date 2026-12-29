//
//  MidiPort.swift
//  Dub
//
//  CoreMIDI, and nothing else: every controller plugged in is listened to,
//  one plugged in later joins by itself, and what they say arrives on the
//  main thread in order. Everything else happens on `MidiThread`; nothing
//  here is near the audio thread.
//

import CoreMIDI
import Foundation
import os

/// Who is there over MIDI.
struct MidiCompany: Equatable {
    /// Everyone, by name.
    var names: [String] = []
    /// Those of them that are a thing on the table.
    var boxes: [String] = []
}

final class MidiPort: @unchecked Sendable {
    private let inbox: MidiInbox
    /// Where a controller goes first, as it may stand in for the rig.
    private let rig: MidiRig?
    /// On the main thread: who is there now.
    private let changed: @MainActor (MidiCompany) -> Void

    private let thread = MidiThread.shared
    // On `thread` only.
    private var client = MIDIClientRef()
    private var input = MIDIPortRef()
    private var output = MIDIPortRef()
    private var sources: [MIDIEndpointRef: String] = [:]
    private var lights: [String: [MIDIEndpointRef]] = [:]

    /// The same as `sources`, for CoreMIDI's own thread.
    private let names = OSAllocatedUnfairLock(initialState: [MIDIEndpointRef: String]())

    init(
        rig: MidiRig? = nil,
        heard: @escaping @MainActor ([MidiEvent], TimeInterval) -> Void,
        changed: @escaping @MainActor (MidiCompany) -> Void
    ) {
        self.rig = rig
        inbox = MidiInbox(heard)
        self.changed = changed
    }

    deinit {
        if client != 0 { MIDIClientDispose(client) }
    }

    func start() {
        thread.run { [weak self] in self?.open() }
    }

    /// Put these on the controllers' lights.
    func send(_ events: [MidiEvent]) {
        guard !events.isEmpty else { return }
        thread.run { [weak self] in self?.light(events) }
    }

    /// The same, and wait until it is out: Dub is about to be gone.
    func sendNow(_ events: [MidiEvent]) {
        thread.runAndWait { [self] in light(events) }
    }

    // MARK: On the MIDI thread

    private func open() {
        guard client == 0 else { return }
        let opened = MIDIClientCreateWithBlock("Dub" as CFString, &client) { [weak self] note in
            guard note.pointee.messageID == .msgSetupChanged else { return }
            self?.thread.run { self?.look() }
        }
        guard opened == noErr else {
            dubLog.error("MIDI: no client (\(opened, privacy: .public))")
            return
        }
        let listening = MIDIInputPortCreateWithProtocol(client, "Dub in" as CFString, ._1_0, &input) {
            [weak self] list, from in
            self?.take(list, from: MIDIEndpointRef(UInt(bitPattern: from)))
        }
        let sending = MIDIOutputPortCreate(client, "Dub lights" as CFString, &output)
        if listening != noErr || sending != noErr {
            dubLog.error("MIDI: ports \(listening, privacy: .public) \(sending, privacy: .public)")
        }
        look()
    }

    /// Who is plugged in now.
    private func look() {
        var found: [MIDIEndpointRef: String] = [:]
        var lit: [String: [MIDIEndpointRef]] = [:]
        var boxes: Set<String> = []
        for i in 0..<MIDIGetNumberOfSources() {
            let source = MIDIGetSource(i)
            guard source != 0, let name = Self.name(source) else { continue }
            found[source] = name
            if Self.isBox(source) { boxes.insert(name) }
            if let light = Self.lights(of: source, name: name) { lit[name, default: []].append(light) }
        }
        let gone = sources.keys.filter { found[$0] == nil }
        let new = found.keys.filter { sources[$0] == nil }
        sources = found
        lights = lit
        let all = found
        names.withLock { $0 = all }
        for source in gone { MIDIPortDisconnectSource(input, source) }
        for source in new {
            MIDIPortConnectSource(input, source, UnsafeMutableRawPointer(bitPattern: UInt(source)))
        }
        let company = MidiCompany(names: Set(found.values).sorted(), boxes: boxes.sorted())
        DispatchQueue.main.async { [changed] in
            MainActor.assumeIsolated { changed(company) }
        }
    }

    private func light(_ events: [MidiEvent]) {
        for (device, events) in Dictionary(grouping: events, by: \.control.device) {
            for destination in lights[device] ?? [] {
                for event in events {
                    var list = MIDIEventList()
                    let packet = MIDIEventListInit(&list, ._1_0)
                    var word = event.word
                    _ = MIDIEventListAdd(&list, MemoryLayout<MIDIEventList>.size, packet, 0, 1, &word)
                    MIDISendEventList(output, destination, &list)
                }
            }
        }
    }

    // MARK: On CoreMIDI's thread

    private func take(_ list: UnsafePointer<MIDIEventList>, from source: MIDIEndpointRef) {
        guard let name = names.withLock({ $0[source] }) else { return }
        var words: [UInt32] = []
        for packet in list.unsafeSequence() {
            let said = Array(packet.words())
            words += rig?.pass(said, from: name, stamp: packet.pointee.timeStamp) ?? said
        }
        inbox.put(MidiEvent.read(words, from: name))
    }

    // MARK: Names

    private static func string(_ object: MIDIObjectRef, _ property: CFString) -> String? {
        var value: Unmanaged<CFString>?
        guard MIDIObjectGetStringProperty(object, property, &value) == noErr else { return nil }
        return value?.takeRetainedValue() as String?
    }

    /// A controller's name. Native Instruments call the two ends of one
    /// "… Input" and "… Output"; to Dub it is one controller.
    private static func name(_ endpoint: MIDIEndpointRef) -> String? {
        guard let name = string(endpoint, kMIDIPropertyDisplayName) ?? string(endpoint, kMIDIPropertyName)
        else { return nil }
        for end in [" Input", " Output"] where name.hasSuffix(end) && name.count > end.count {
            return String(name.dropLast(end.count))
        }
        return name
    }

    /// Whether there is a real thing on the table behind it. Other programs
    /// have MIDI ports too, and the Mac has its own bus and network.
    private static func isBox(_ source: MIDIEndpointRef) -> Bool {
        var entity = MIDIEntityRef()
        let isReal = MIDIEndpointGetEntity(source, &entity) == noErr && entity != 0
        #if DEBUG
        // One made of software plays a test.
        if !isReal { return true }
        #endif
        let own = ["com.apple.AppleMIDIIACDriver", "com.apple.AppleMIDIRTPDriver"]
        return isReal && !own.contains(string(source, kMIDIPropertyDriverOwner) ?? "")
    }

    /// Where a controller's lights are: the way back into the same socket,
    /// or for one made of software, its own end of the same name. Never the
    /// Mac's IAC bus: that one hands back whatever it is sent, and Dub would
    /// press its own buttons.
    private static func lights(of source: MIDIEndpointRef, name: String) -> MIDIEndpointRef? {
        if string(source, kMIDIPropertyDriverOwner) == "com.apple.AppleMIDIIACDriver" { return nil }
        var entity = MIDIEntityRef()
        if MIDIEndpointGetEntity(source, &entity) == noErr, entity != 0 {
            return MIDIEntityGetNumberOfDestinations(entity) > 0 ? MIDIEntityGetDestination(entity, 0) : nil
        }
        return (0..<MIDIGetNumberOfDestinations()).map(MIDIGetDestination).first {
            var owner = MIDIEntityRef()
            return (MIDIEndpointGetEntity($0, &owner) != noErr || owner == 0) && Self.name($0) == name
        }
    }
}
