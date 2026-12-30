//
//  SentryPost.swift
//  Dub
//
//  A crash report, or the map of an interface (`InterfaceReport`), as Sentry
//  wants it: a POST with a few lines of JSON. Sentry's own kit would watch
//  the whole app and decide itself what to send; this sends what the DJ was
//  shown and nothing else.
//
//  https://develop.sentry.dev/sdk/foundations/envelopes/
//

import Foundation

/// Where the reports go, from the address Sentry gives a project
/// (`https://KEY@HOST/PROJECT`). The key can only hand reports in.
struct SentryAddress: Equatable {
    let endpoint: URL
    let key: String

    init?(_ address: String) {
        guard var parts = URLComponents(string: address.trimmingCharacters(in: .whitespaces)),
              let key = parts.user, !key.isEmpty, parts.host != nil,
              ["https", "http"].contains(parts.scheme)
        else { return nil }
        var path = parts.path.split(separator: "/").map(String.init)
        guard let project = path.popLast() else { return nil }
        parts.user = nil
        parts.password = nil
        parts.path = "/" + (path + ["api", project, "envelope"]).joined(separator: "/") + "/"
        guard let endpoint = parts.url else { return nil }
        self.endpoint = endpoint
        self.key = key
    }

    /// A given-out Dub has the address in its Info.plist. A Debug build
    /// asks only where a test tells it to send: its crashes are the
    /// developer's, who has the whole report on the same Mac.
    static let ofThisBuild: SentryAddress? = {
        #if DEBUG
        return toldByATest
        #else
        return given
        #endif
    }()

    /// The map of an interface is worth as much from a build of one's own,
    /// and goes only when it is sent by hand.
    static let forInterfaces: SentryAddress? = {
        #if DEBUG
        return toldByATest ?? given
        #else
        return given
        #endif
    }()

    private static let toldByATest =
        ProcessInfo.processInfo.environment["DUB_CRASH_REPORTS_TO"].flatMap(SentryAddress.init)
    private static let given =
        (Bundle.main.object(forInfoDictionaryKey: "DubCrashReportsTo") as? String).flatMap(SentryAddress.init)
}

enum SentryPost {
    static func request(_ report: CrashReport, to address: SentryAddress) throws -> URLRequest {
        try request(envelope(report), version: report.version, to: address)
    }

    static func request(_ report: InterfaceReport, to address: SentryAddress) throws -> URLRequest {
        try request(envelope(event(report)), version: report.dub.version, to: address)
    }

    private static func request(_ body: Data, version: String, to address: SentryAddress) throws -> URLRequest {
        var request = URLRequest(url: address.endpoint, timeoutInterval: 20)
        request.httpMethod = "POST"
        request.httpBody = body
        request.setValue("application/x-sentry-envelope", forHTTPHeaderField: "Content-Type")
        request.setValue(
            "Sentry sentry_version=7, sentry_client=dub/\(version), sentry_key=\(address.key)",
            forHTTPHeaderField: "X-Sentry-Auth")
        // Left to itself the system adds the Mac's version and languages.
        request.setValue("dub/\(version)", forHTTPHeaderField: "User-Agent")
        request.setValue("en", forHTTPHeaderField: "Accept-Language")
        return request
    }

    /// Three lines: which report, how long it is, the report.
    static func envelope(_ report: CrashReport) throws -> Data { try envelope(event(report)) }

    private static func envelope(_ event: [String: Any]) throws -> Data {
        let payload = try line(event)
        var data = try line(["event_id": event["event_id"] ?? ""])
        data.append(0x0A)
        data.append(try line(["type": "event", "length": payload.count]))
        data.append(0x0A)
        data.append(payload)
        data.append(0x0A)
        return data
    }

    static func event(_ report: CrashReport) -> [String: Any] {
        [
            "event_id": text(report.id),
            "timestamp": report.date.timeIntervalSince1970,
            "platform": "native",
            "level": "fatal",
            "release": "dub@\(report.version)+\(report.build)",
            "environment": report.isRelease ? "release" : "own build",
            "sdk": sdk(report.version),
            "tags": ["thread": report.thread, "times": String(report.times)],
            "contexts": [
                "os": ["name": "macOS", "version": report.macOS, "build": report.macOSBuild],
                "device": ["name": "Mac", "model": report.mac, "arch": report.chip],
            ],
            "exception": ["values": [[
                "type": report.kind,
                "value": report.signal,
                // Named after the function it happened in, not after the
                // signal every other crash has too.
                "mechanism": ["type": "crash", "handled": false, "synthetic": true] as [String: Any],
                "stacktrace": ["frames": report.steps.reversed().map(frame)],
            ] as [String: Any]]],
        ]
    }

    /// One issue there for one interface, however many DJs send it. `entry` is
    /// the same facts as `devices.toml` has them, ready to be pasted.
    static func event(_ report: InterfaceReport, id: UUID = UUID(), at date: Date = Date()) -> [String: Any] {
        var facts: [String: Any] = ["maker": report.maker, "inputs": report.inputs, "outputs": report.outputs]
        for deck in report.decks {
            facts[deck.side == .a ? "deck_a" : "deck_b"] =
                "in \(deck.comesIn), out \(deck.goesOut), \(deck.record.words)"
        }
        facts["entry"] = report.routing.registryEntry(deviceName: report.name, outputChannels: report.outputs)
        return [
            "event_id": text(id),
            "timestamp": date.timeIntervalSince1970,
            "platform": "native",
            "level": "info",
            "logger": "interface",
            "message": ["formatted": "Interface: \(report.name)"],
            "fingerprint": ["interface", report.name],
            "release": "dub@\(report.dub.version)+\(report.dub.build)",
            "environment": report.dub.isRelease ? "release" : "own build",
            "sdk": sdk(report.dub.version),
            "tags": ["interface": report.name],
            "contexts": ["os": ["name": "macOS", "version": report.dub.macOS], "interface": facts] as [String: Any],
        ]
    }

    /// Sentry is not to keep the address a report came from.
    private static func sdk(_ version: String) -> [String: Any] {
        ["name": "dub", "version": version, "settings": ["infer_ip": "never"]]
    }

    private static func frame(_ step: CrashReport.Step) -> [String: Any] {
        ["function": step.function, "package": step.library, "in_app": step.isDub]
    }

    private static func text(_ id: UUID) -> String {
        id.uuidString.replacingOccurrences(of: "-", with: "").lowercased()
    }

    private static func line(_ object: [String: Any]) throws -> Data {
        try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])
    }
}
