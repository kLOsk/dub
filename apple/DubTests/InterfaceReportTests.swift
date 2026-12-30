//
//  InterfaceReportTests.swift
//  DubTests
//
//  Telling Dub's makers about an interface it does not know (Daniel,
//  2026-12-30): when Dub has something to tell, what is in it, that nothing
//  else is, and that it asks once.
//

@testable import Dub
import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@MainActor
final class InterfaceReportTests: XCTestCase {
    private static let card = AudioDeviceInfo(
        uid: "AppleUSBAudioEngine:Native Instruments:Audio 10:SN-0815:1", name: "Traktor Audio 10",
        manufacturer: "Native Instruments", inputChannels: 0, outputChannels: 10, category: .performanceInterface)
    private static let routing = AudioRouting(twoDeck: true, deckAIn: 3, deckBIn: 5, deckAOut: 3, deckBOut: 5)
    private static let dub = InterfaceReport.DubAsItIs(version: "1.0.0", build: "7", isRelease: true, macOS: "14.8.9")
    private static let records: [DeckSide: ControlRecord] = [
        .a: ControlRecord(vinyl: 1, rpm: 33), .b: ControlRecord(vinyl: 2),
    ]

    private static func seat(_ routing: AudioRouting = routing, isTried: Bool = false) -> InterfaceDesk.Seat {
        .init(uid: card.uid, name: card.name, routing: routing, isTried: isTried)
    }

    private static func report(_ routing: AudioRouting = routing) throws -> InterfaceReport {
        try XCTUnwrap(InterfaceReport(device: card, inputs: 10, routing: routing, heard: records, dub: dub))
    }

    // MARK: When there is something to tell

    /// A record is proof of a deck's channels only when Dub has named it.
    func testWhatCountsAsARecord() {
        func record(input: Bool = true, lock: UInt8 = 1, vinyl: UInt8 = 1) -> ControlRecord? {
            var t = DubEngine().deckTelemetry(deckIdx: 0)
            (t.hasTimecodeInput, t.lockState, t.vinyl, t.platterRpm) = (input, lock, vinyl, 33)
            return ControlRecord(t)
        }
        XCTAssertEqual(record()?.words, "Serato control vinyl, 33")
        XCTAssertEqual(record(vinyl: 3)?.words, "Traktor MK2 control vinyl, 33")
        XCTAssertNil(record(input: false))
        XCTAssertNil(record(lock: 0))
        XCTAssertNil(record(vinyl: 0), "locked, and not named yet")
    }

    /// One needle for two turntables is how most would try it.
    func testBothRecordsOneAfterTheOther() {
        let desk = desk()
        desk.listen(on: Self.seat(), [.a: ControlRecord(vinyl: 1, rpm: 33)])
        desk.consider { XCTFail("nothing to report yet, and the driver is asked"); return nil }
        XCTAssertNil(desk.report)
        desk.listen(on: Self.seat(), [.b: ControlRecord(vinyl: 2)])
        desk.consider { (Self.card, 10) }
        XCTAssertEqual(desk.report?.decks.map(\.record), [ControlRecord(vinyl: 1, rpm: 33), ControlRecord(vinyl: 2)])
        XCTAssertEqual(desk.asksAbout, Self.card.name)
        XCTAssertFalse(desk.isListening(on: Self.seat()))
    }

    func testNothingAboutAnInterfaceSomebodyHasTried() {
        let desk = desk()
        desk.listen(on: Self.seat(isTried: true), Self.records)
        desk.consider { XCTFail("asked for its channels"); return nil }
        XCTAssertNil(desk.report)
        XCTAssertEqual(desk.heard.count, 2, "the guide's ticks need them all the same")
    }

    func testNothingWithoutAnAddress() {
        let desk = desk(address: nil)
        desk.listen(on: Self.seat(), Self.records)
        desk.consider { XCTFail("asked for its channels"); return nil }
        XCTAssertNil(desk.report)
        XCTAssertNil(InterfaceOffer.State(desk, isTried: false))
    }

    /// Records heard on other channels, or on another box, prove nothing here.
    func testAnotherRoutingStartsOver() {
        let desk = desk(), other = AudioRouting(twoDeck: true, deckAIn: 1, deckBIn: 5, deckAOut: 3, deckBOut: 5)
        fill(desk)
        XCTAssertNotNil(desk.report)
        XCTAssertTrue(desk.isListening(on: Self.seat(other)))
        desk.listen(on: Self.seat(other), [:])
        XCTAssertNil(desk.report)
        XCTAssertNil(desk.asksAbout)
        XCTAssertTrue(desk.heard.isEmpty)
        fill(desk)
        desk.leave()
        XCTAssertNil(desk.report)
        XCTAssertNil(desk.asksAbout)
    }

    func testOneDeckIsNoMap() {
        let one = AudioRouting(twoDeck: false, deckAIn: 1, deckBIn: 1, deckAOut: 1, deckBOut: 1)
        XCTAssertNil(InterfaceReport(device: Self.card, inputs: 10, routing: one, heard: Self.records, dub: Self.dub))
        XCTAssertNil(InterfaceReport(
            device: Self.card, inputs: 4, routing: Self.routing, heard: Self.records, dub: Self.dub),
            "channels it has not got")
    }

    // MARK: What is in it

    func testWhatTheDJReads() throws {
        XCTAssertEqual(try Self.report().facts.map { "\($0.label): \($0.value)" }, [
            "Interface: Traktor Audio 10, by Native Instruments",
            "Channels: 10 in, 10 out",
            "Deck A: in on 3 – 4, out on 3 – 4, Serato control vinyl, 33",
            "Deck B: in on 5 – 6, out on 5 – 6, Traktor MK1 control vinyl",
            "Dub: 1.0.0 (7)",
            "macOS: 14.8.9",
        ])
    }

    /// All of what goes, written out: whatever is added to it shows up here.
    /// macOS has the box's serial number in its uid, which stays at home.
    func testWhatGoes() throws {
        let id = UUID(), at = Date(timeIntervalSince1970: 1_800_000_000)
        let event = SentryPost.event(try Self.report(), id: id, at: at)
        let expected: [String: Any] = [
            "event_id": id.uuidString.replacingOccurrences(of: "-", with: "").lowercased(),
            "timestamp": 1_800_000_000.0, "platform": "native", "level": "info", "logger": "interface",
            "message": ["formatted": "Interface: Traktor Audio 10"],
            "fingerprint": ["interface", "Traktor Audio 10"],
            "release": "dub@1.0.0+7", "environment": "release",
            "sdk": ["name": "dub", "version": "1.0.0", "settings": ["infer_ip": "never"]] as [String: Any],
            "tags": ["interface": "Traktor Audio 10"],
            "contexts": [
                "os": ["name": "macOS", "version": "14.8.9"],
                "interface": [
                    "maker": "Native Instruments", "inputs": 10, "outputs": 10,
                    "deck_a": "in 3, out 3, Serato control vinyl, 33", "deck_b": "in 5, out 5, Traktor MK1 control vinyl",
                    "entry": """
                        [[interface]]
                        name_pattern = "Traktor Audio 10"
                        display_name = "Traktor Audio 10"
                        output_channels = 10
                        deck_a_first_channel = 3
                        deck_b_first_channel = 5
                        verified = false

                        """,
                ] as [String: Any],
            ] as [String: Any],
        ]
        XCTAssertEqual(event as NSDictionary, expected as NSDictionary)

        let address = try XCTUnwrap(SentryAddress("https://key@example.test/1"))
        let body = try XCTUnwrap(SentryPost.request(try Self.report(), to: address).httpBody)
        let sent = String(decoding: body, as: UTF8.self)
        XCTAssertFalse(sent.contains("SN-0815"))
        XCTAssertFalse(sent.contains(NSUserName()))
        XCTAssertFalse(sent.contains(Host.current().localizedName ?? "no name"))
    }

    // MARK: Asking

    func testSendingAndNotAskingAgain() async throws {
        let settings = SettingsInMemory(), desk = desk(settings)
        fill(desk)
        InterfaceStandIn.status = 503
        await desk.send()
        XCTAssertEqual(desk.sending, .failed)
        XCTAssertEqual(desk.asksAbout, Self.card.name, "it did not arrive")
        XCTAssertFalse(desk.isSent)

        InterfaceStandIn.status = 200
        await desk.send()
        XCTAssertEqual(desk.sending, .done)
        XCTAssertNil(desk.asksAbout)
        XCTAssertEqual(InterfaceOffer.State(desk, isTried: false), .sent)

        // The next evening.
        let later = self.desk(settings)
        fill(later)
        XCTAssertNil(later.asksAbout)
        XCTAssertTrue(later.isSent)
        // Wired another way it is another map, offered and not asked about.
        let other = AudioRouting(twoDeck: true, deckAIn: 5, deckBIn: 3, deckAOut: 3, deckBOut: 5)
        later.listen(on: Self.seat(other), Self.records)
        later.consider { (Self.card, 10) }
        XCTAssertNil(later.asksAbout)
        XCTAssertEqual(InterfaceOffer.State(later, isTried: false), .ready)
    }

    func testDontSend() {
        let settings = SettingsInMemory(), desk = desk(settings)
        fill(desk)
        desk.dontSend()
        XCTAssertNil(desk.asksAbout)
        let later = self.desk(settings)
        fill(later)
        XCTAssertNil(later.asksAbout)
        XCTAssertEqual(InterfaceOffer.State(later, isTried: false), .ready, "Preferences still has it")
    }

    // MARK: Looks

    func testLooks() throws {
        let report = try Self.report()
        let page = { (sending: InterfaceDesk.Sending) in
            InterfaceReportPage(report: report, sending: sending, send: {}, dontSend: {}, close: {})
        }
        let view = VStack(alignment: .leading, spacing: DubSpacing.lg) {
            StripChip.interface(report.name, open: {})
            InterfaceOffer(name: report.name, state: .waiting, open: {})
            InterfaceOffer(name: report.name, state: .ready, open: {})
            InterfaceOffer(name: report.name, state: .sent, open: {})
            page(.notYet)
            page(.done)
        }
        .frame(width: 560)
        .padding(DubSpacing.lg)
        .background(DubColor.surface1)
        .environment(\.colorScheme, .dark)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: PixelDiff.view(), named: "interface-report")
    }

    // MARK: Helpers

    private func desk(
        _ settings: UserDefaults = SettingsInMemory(),
        address: SentryAddress? = SentryAddress("https://key@example.test/1")
    ) -> InterfaceDesk {
        let sessions = URLSessionConfiguration.ephemeral
        sessions.protocolClasses = [InterfaceStandIn.self]
        return InterfaceDesk(address: address, defaults: settings, session: URLSession(configuration: sessions))
    }

    private func fill(_ desk: InterfaceDesk) {
        desk.listen(on: Self.seat(), Self.records)
        desk.consider { (Self.card, 10) }
    }
}

/// Sentry, without leaving the Mac.
private final class InterfaceStandIn: URLProtocol {
    nonisolated(unsafe) static var status = 200

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        if let url = request.url,
           let answer = HTTPURLResponse(url: url, statusCode: Self.status, httpVersion: nil, headerFields: nil) {
            client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
        }
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}
