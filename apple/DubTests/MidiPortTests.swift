import CoreMIDI
import XCTest

@testable import Dub

/// CoreMIDI itself, with a controller made of software: it joins while Dub
/// is running, says something, and gets its light back.
@MainActor
final class MidiPortTests: XCTestCase {

    private final class Box<Value>: @unchecked Sendable {
        private let lock = NSLock()
        private var stored: Value
        init(_ value: Value) { stored = value }
        var value: Value { lock.withLock { stored } }
        func change(_ body: (inout Value) -> Void) { lock.withLock { body(&stored) } }
    }

    func testAControllerJoinsPlaysAndLightsUp() async throws {
        // Named the way Native Instruments' helper names an F1.
        let name = "Dub test pad \(UInt16.random(in: 0...999)) - 1"
        let heard = Box<[MidiEvent]>([]), devices = Box<[String]?>(nil), boxes = Box<[String]>([]), lit = Box<[UInt32]>([])
        let port = MidiPort(
            heard: { events, _ in heard.change { $0 += events.filter { $0.control.device == name } } },
            changed: { now in
                devices.change { $0 = now.names }
                boxes.change { $0 = now.boxes }
            })
        port.start()
        // Once Dub has looked round, so that joining is news.
        try await until("the first look") { devices.value != nil }

        var client = MIDIClientRef(), source = MIDIEndpointRef(), light = MIDIEndpointRef()
        try XCTSkipUnless(
            MIDIClientCreateWithBlock("Dub test" as CFString, &client, nil) == noErr
                && MIDISourceCreateWithProtocol(client, "\(name) Input" as CFString, ._1_0, &source) == noErr
                && MIDIDestinationCreateWithProtocol(client, "\(name) Output" as CFString, ._1_0, &light, { list, _ in
                    for packet in list.unsafeSequence() {
                        let words = Array(packet.words())
                        lit.change { $0 += words }
                    }
                }) == noErr,
            "this Mac makes no software controllers")
        defer { MIDIClientDispose(client) }
        try await until("it joins") { devices.value?.contains(name) == true }

        XCTAssertTrue(boxes.value.contains(name), "one of software plays a test")
        XCTAssertFalse(boxes.value.contains { $0.contains("IAC") }, "the Mac's own bus is no controller")

        let pad = MidiControl(device: name, kind: .note, channel: 0, number: 36)
        for value: UInt8 in [100, 0] {
            var list = MIDIEventList()
            let packet = MIDIEventListInit(&list, ._1_0)
            var word = MidiEvent(pad, value: value).word
            _ = MIDIEventListAdd(&list, MemoryLayout<MIDIEventList>.size, packet, 0, 1, &word)
            MIDIReceivedEventList(source, &list)
        }
        try await until("it is heard") { heard.value.count == 2 }
        XCTAssertEqual(heard.value, [MidiEvent(pad, value: 100), MidiEvent(pad, value: 0)])

        port.send([MidiEvent(pad, value: 127)])
        try await until("its light") { !lit.value.isEmpty }
        XCTAssertEqual(lit.value, [MidiEvent(pad, value: 127).word])

        MIDIEndpointDispose(source)
        try await until("it is gone") { devices.value?.contains(name) == false }
        withExtendedLifetime(port) {}
    }

    /// The Mac's MIDI server starts with the first app that asks for it, and
    /// takes its time.
    private func until(_ what: String, _ done: () -> Bool) async throws {
        let began = Date()
        while !done(), Date().timeIntervalSince(began) < 10 { try await Task.sleep(nanoseconds: 20_000_000) }
        XCTAssertTrue(done(), "waited ten seconds: \(what)")
        print("MIDI \(what) after \(String(format: "%.2f", Date().timeIntervalSince(began))) s")
    }
}
