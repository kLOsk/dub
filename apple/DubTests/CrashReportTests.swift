//
//  CrashReportTests.swift
//  DubTests
//
//  What leaves the Mac after a crash, and when. The report below is laid
//  out as macOS 14 writes them, with what Dub must leave behind in it.
//

@testable import Dub
import SnapshotTesting
import SwiftUI
import XCTest

@MainActor
final class CrashReportTests: XCTestCase {

    // MARK: - Reading

    func testReadsWhatMacOSWrote() throws {
        let report = try XCTUnwrap(CrashReport(ips: Self.ips()))
        XCTAssertEqual(report.version, "1.0.0")
        XCTAssertEqual(report.build, "7")
        XCTAssertEqual(report.macOS, "14.8.9")
        XCTAssertEqual(report.macOSBuild, "23J631")
        XCTAssertEqual(report.mac, "MacBookPro16,1")
        XCTAssertEqual(report.chip, "Intel")
        XCTAssertEqual(report.kind, "EXC_BAD_ACCESS")
        XCTAssertEqual(report.signal, "SIGSEGV")
        XCTAssertEqual(report.thread, "dub.midi")
        XCTAssertTrue(report.isRelease)
        // 22:15:30.8511 an hour ahead of UTC.
        XCTAssertEqual(report.date.timeIntervalSince1970, 1_798_319_730.851, accuracy: 0.002)
        XCTAssertEqual(report.steps, [
            .init(function: "dub_engine::deck::Deck::render_into", library: "Dub", isDub: true),
            .init(function: "MidiPlayer.play(_:)", library: "Dub", isDub: true),
            .init(function: "CoreMIDI + 7849", library: "CoreMIDI", isDub: false),
        ])
    }

    /// An error thrown inside macOS is reported where it was thrown.
    func testAThrownErrorIsReadWhereItWasThrown() throws {
        let report = try XCTUnwrap(CrashReport(ips: Self.ips(extra: [
            "lastExceptionBacktrace": [["imageIndex": 1, "imageOffset": 3, "symbol": "-[NSArray objectAtIndex:]"]],
        ])))
        XCTAssertEqual(report.steps.map(\.function), ["-[NSArray objectAtIndex:]"])
    }

    func testOtherReportsAreNotDubsCrashes() {
        XCTAssertNil(CrashReport(ips: Self.ips(bundleID: "com.apple.Music")))
        XCTAssertNil(CrashReport(ips: Self.ips(libraries: ["Dub", "DubTests"])), "Dub's own tests")
        XCTAssertNil(CrashReport(ips: ""))
        XCTAssertNil(CrashReport(ips: "{}\n{}"))
        XCTAssertNil(CrashReport(ips: "not json\nat all"))
    }

    // MARK: - Sending

    func testTheAddressOfAProject() throws {
        let address = try XCTUnwrap(SentryAddress("https://abc123@o77.ingest.de.sentry.io/4501"))
        XCTAssertEqual(address.key, "abc123")
        XCTAssertEqual(address.endpoint.absoluteString, "https://o77.ingest.de.sentry.io/api/4501/envelope/")
        for wrong in ["", "abc", "https://o77.ingest.de.sentry.io/4501", "https://abc@host", "file://a@b/1"] {
            XCTAssertNil(SentryAddress(wrong), wrong)
        }
    }

    /// The address the released app has: readable, and in the EU.
    func testTheAppKnowsWhereReportsGo() throws {
        let given = try XCTUnwrap(Bundle.main.object(forInfoDictionaryKey: "DubCrashReportsTo") as? String)
        let address = try XCTUnwrap(SentryAddress(given))
        XCTAssertEqual(address.endpoint.scheme, "https")
        XCTAssertTrue(address.endpoint.host?.hasSuffix(".ingest.de.sentry.io") == true)
        XCTAssertFalse(address.endpoint.absoluteString.contains(address.key), "sent as a header")
    }

    /// Everything in the report that says who or where, looked for in the
    /// bytes that go out.
    func testNothingPrivateLeavesTheMac() throws {
        let report = try XCTUnwrap(CrashReport(ips: Self.ips()))
        let address = try XCTUnwrap(SentryAddress("https://abc123@example.test/1"))
        let request = try SentryPost.request(report, to: address)
        let sent = try XCTUnwrap(String(data: XCTUnwrap(request.httpBody), encoding: .utf8))
        for secret in ["somebody", "Users", "Volumes", "Sister Nancy", "0F1E2D3C", "CAFEBABE", "+0100"] {
            XCTAssertFalse(sent.contains(secret), secret)
        }
        XCTAssertEqual(request.value(forHTTPHeaderField: "User-Agent"), "dub/1.0.0")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Accept-Language"), "en")
    }

    func testTheEnvelope() throws {
        let report = try XCTUnwrap(CrashReport(ips: Self.ips()))
        let data = try SentryPost.envelope(report)
        let lines = data.split(separator: 0x0A)
        XCTAssertEqual(lines.count, 3)
        let head = try Self.object(lines[0])
        let item = try Self.object(lines[1])
        let event = try Self.object(lines[2])
        let id = try XCTUnwrap(event["event_id"] as? String)
        XCTAssertNotNil(id.range(of: "^[0-9a-f]{32}$", options: .regularExpression))
        XCTAssertEqual(head["event_id"] as? String, id)
        XCTAssertEqual(item["type"] as? String, "event")
        XCTAssertEqual(item["length"] as? Int, lines[2].count)
        XCTAssertEqual(event["release"] as? String, "dub@1.0.0+7")
        XCTAssertEqual(event["level"] as? String, "fatal")
        let values = try XCTUnwrap((event["exception"] as? [String: Any])?["values"] as? [[String: Any]])
        let frames = try XCTUnwrap(
            (values.first?["stacktrace"] as? [String: Any])?["frames"] as? [[String: Any]])
        // Sentry reads the oldest first, macOS writes the newest first.
        XCTAssertEqual(
            frames.last?["function"] as? String, "dub_engine::deck::Deck::render_into")
    }

    // MARK: - Asking

    func testACrashIsAskedAboutOnce() async throws {
        let place = try Place()
        let long = Date(timeIntervalSinceNow: -3_600)
        place.defaults.set(long.timeIntervalSince1970, forKey: CrashDesk.answeredKey)
        try place.crash(at: Date(timeIntervalSinceNow: -600))
        try place.crash(at: Date(timeIntervalSinceNow: -60))

        let desk = place.desk()
        desk.start()
        try await Self.until { desk.report != nil }
        XCTAssertEqual(desk.report?.times, 2)

        // Looked at and closed is no answer.
        desk.putAway()
        XCTAssertNotNil(desk.report)

        desk.dontSend()
        XCTAssertNil(desk.report)
        XCTAssertNil(place.folder.newest(after: place.answered))
    }

    /// What crashed before Dub could ask is not dug up, and what crashes
    /// from then on is found.
    func testAFirstStartLooksForwardOnly() async throws {
        let place = try Place()
        try place.crash(at: Date(timeIntervalSinceNow: -60))
        let desk = place.desk()
        desk.start()
        XCTAssertNil(place.folder.newest(after: place.answered))
        try place.crash(at: Date(timeIntervalSinceNow: 60))
        XCTAssertNotNil(place.folder.newest(after: place.answered))
    }

    /// A build without an address never asks and leaves no mark.
    func testWithoutAnAddressNothingHappens() throws {
        let place = try Place()
        place.desk(address: nil).start()
        XCTAssertNil(place.defaults.object(forKey: CrashDesk.answeredKey))
    }

    func testAReportThatDidNotGetThroughCanBeSentAgain() async throws {
        let place = try Place()
        place.defaults.set(Date(timeIntervalSinceNow: -3_600).timeIntervalSince1970, forKey: CrashDesk.answeredKey)
        try place.crash(at: Date(timeIntervalSinceNow: -60))
        let desk = place.desk()
        desk.start()
        try await Self.until { desk.report != nil }

        SentryStandIn.status = 503
        await desk.send()
        XCTAssertEqual(desk.sending, .failed)
        XCTAssertNotNil(place.folder.newest(after: place.answered))

        SentryStandIn.status = 200
        await desk.send()
        XCTAssertEqual(desk.sending, .done)
        XCTAssertNil(place.folder.newest(after: place.answered))
        XCTAssertEqual(SentryStandIn.asked.last?.url?.path, "/api/1/envelope")
        desk.putAway()
        XCTAssertNil(desk.report)
    }

    // MARK: - Looks

    func testLooks() throws {
        var report = try XCTUnwrap(CrashReport(ips: Self.ips()))
        report.times = 3
        // The time is written the way this Mac writes times.
        guard TimeZone.current.secondsFromGMT(for: report.date) == 3_600 else {
            throw XCTSkip("the picture is of Berlin time")
        }
        let page = { (sending: CrashDesk.Sending) in
            CrashReportPage(report: report, sending: sending, send: {}, dontSend: {}, close: {})
        }
        let view = VStack(spacing: DubSpacing.lg) {
            StripChip.crash(open: {})
            page(.notYet)
            page(.failed)
            page(.done)
        }
        .padding(DubSpacing.lg)
        .background(DubColor.surface1)
        .environment(\.colorScheme, .dark)
        .environment(\.locale, Locale(identifier: "en_GB"))

        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: .image(perceptualPrecision: 0.98), named: "crash-chip-and-report")
    }

    // MARK: - Helpers

    private static func object(_ data: Data) throws -> [String: Any] {
        try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private static func until(_ done: @MainActor () -> Bool) async throws {
        for _ in 0..<200 where !done() { try await Task.sleep(nanoseconds: 10_000_000) }
        XCTAssertTrue(done())
    }

    /// A folder of reports and settings of its own.
    private struct Place {
        let folder: CrashFolder
        let defaults: UserDefaults

        init() throws {
            let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            folder = CrashFolder(folders: [url, url.appendingPathComponent("not there")])
            defaults = SettingsInMemory()
        }

        var answered: Date {
            Date(timeIntervalSince1970: defaults.double(forKey: CrashDesk.answeredKey))
        }

        func crash(at date: Date) throws {
            let file = folder.folders[0].appendingPathComponent("Dub-\(UUID().uuidString).ips")
            try CrashReportTests.ips(date: date).write(to: file, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.modificationDate: date], ofItemAtPath: file.path)
        }

        @MainActor
        func desk(address: SentryAddress? = SentryAddress("https://key@example.test/1")) -> CrashDesk {
            let sessions = URLSessionConfiguration.ephemeral
            sessions.protocolClasses = [SentryStandIn.self]
            return CrashDesk(
                address: address, folder: folder, defaults: defaults,
                session: URLSession(configuration: sessions))
        }
    }

    nonisolated static func ips(
        bundleID: String = "com.klos.dub", date: Date? = nil,
        libraries: [String] = ["Dub", "CoreMIDI"], extra: [String: Any] = [:]
    ) -> String {
        let writer = DateFormatter()
        writer.locale = Locale(identifier: "en_US_POSIX")
        writer.dateFormat = "yyyy-MM-dd HH:mm:ss.SSSS Z"
        let when = date.map(writer.string) ?? "2026-12-26 22:15:30.8511 +0100"
        let head: [String: Any] = [
            "app_name": "Dub", "bundleID": bundleID, "app_version": "1.0.0", "build_version": "7",
            "timestamp": when, "incident_id": "0F1E2D3C-A103-42FA-BC6C-5F7083AD88A3",
        ]
        var body: [String: Any] = [
            "captureTime": when, "modelCode": "MacBookPro16,1", "cpuType": "X86-64",
            "osVersion": ["train": "macOS 14.8.9", "build": "23J631"],
            "procPath": "/Users/somebody/Applications/Dub.app/Contents/MacOS/Dub",
            "crashReporterKey": "CAFEBABE-CA84-AD2B-20C5-3661DDBDC44A",
            "codeSigningTeamID": "TEAM", "faultingThread": 1,
            "exception": [
                "type": "EXC_BAD_ACCESS", "signal": "SIGSEGV",
                "message": "/Volumes/Crates/Sister Nancy - Bam Bam.mp3",
            ],
            "asi": ["libsystem_c.dylib": ["/Users/somebody/Music/Sister Nancy.mp3"]],
            "threads": [
                ["queue": "com.apple.main-thread", "frames": [["imageIndex": 0, "imageOffset": 1]]],
                ["name": "dub.midi", "triggered": true, "frames": [
                    ["imageIndex": 0, "imageOffset": 12, "sourceFile": "/Users/somebody/dub/deck.rs",
                     "symbol": "dub_engine::deck::Deck::render_into::h0123456789abcdef"],
                    ["imageIndex": 0, "imageOffset": 40, "symbol": "MidiPlayer.play(_:)"],
                    ["imageIndex": 1, "imageOffset": 7_849],
                ] as [[String: Any]]],
            ] as [[String: Any]],
            "usedImages": libraries.map { ["path": "/Users/somebody/\($0)", "arch": "x86_64"] },
        ]
        body.merge(extra) { $1 }
        return [head, body].map(text).joined(separator: "\n")
    }

    private nonisolated static func text(_ object: [String: Any]) -> String {
        (try? JSONSerialization.data(withJSONObject: object))
            .flatMap { String(data: $0, encoding: .utf8) } ?? ""
    }
}

/// Sentry, without leaving the Mac.
private final class SentryStandIn: URLProtocol {
    nonisolated(unsafe) static var status = 200
    nonisolated(unsafe) static var asked: [URLRequest] = []

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        Self.asked.append(request)
        if let url = request.url,
           let answer = HTTPURLResponse(url: url, statusCode: Self.status, httpVersion: nil, headerFields: nil) {
            client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
        }
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}
