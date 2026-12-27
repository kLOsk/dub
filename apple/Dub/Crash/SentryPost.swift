//
//  SentryPost.swift
//  Dub
//
//  One crash report as Sentry wants it: a POST with a few lines of JSON.
//  Sentry's own kit would watch the whole app and decide itself what to
//  send; this sends what the DJ was shown and nothing else.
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
        return ProcessInfo.processInfo.environment["DUB_CRASH_REPORTS_TO"].flatMap(SentryAddress.init)
        #else
        return (Bundle.main.object(forInfoDictionaryKey: "DubCrashReportsTo") as? String)
            .flatMap(SentryAddress.init)
        #endif
    }()
}

enum SentryPost {
    static func request(_ report: CrashReport, to address: SentryAddress) throws -> URLRequest {
        var request = URLRequest(url: address.endpoint, timeoutInterval: 20)
        request.httpMethod = "POST"
        request.httpBody = try envelope(report)
        request.setValue("application/x-sentry-envelope", forHTTPHeaderField: "Content-Type")
        request.setValue(
            "Sentry sentry_version=7, sentry_client=dub/\(report.version), sentry_key=\(address.key)",
            forHTTPHeaderField: "X-Sentry-Auth")
        // Left to itself the system adds the Mac's version and languages.
        request.setValue("dub/\(report.version)", forHTTPHeaderField: "User-Agent")
        request.setValue("en", forHTTPHeaderField: "Accept-Language")
        return request
    }

    /// Three lines: which report, how long it is, the report.
    static func envelope(_ report: CrashReport) throws -> Data {
        let payload = try line(event(report))
        var data = try line(["event_id": eventID(report)])
        data.append(0x0A)
        data.append(try line(["type": "event", "length": payload.count]))
        data.append(0x0A)
        data.append(payload)
        data.append(0x0A)
        return data
    }

    static func event(_ report: CrashReport) -> [String: Any] {
        [
            "event_id": eventID(report),
            "timestamp": report.date.timeIntervalSince1970,
            "platform": "native",
            "level": "fatal",
            "release": "dub@\(report.version)+\(report.build)",
            "environment": report.isRelease ? "release" : "own build",
            // Sentry is not to keep the address the report came from.
            "sdk": ["name": "dub", "version": report.version, "settings": ["infer_ip": "never"]],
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

    private static func frame(_ step: CrashReport.Step) -> [String: Any] {
        ["function": step.function, "package": step.library, "in_app": step.isDub]
    }

    private static func eventID(_ report: CrashReport) -> String {
        report.id.uuidString.replacingOccurrences(of: "-", with: "").lowercased()
    }

    private static func line(_ object: [String: Any]) throws -> Data {
        try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])
    }
}
