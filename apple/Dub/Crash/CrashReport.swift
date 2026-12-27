//
//  CrashReport.swift
//  Dub
//
//  What Dub says about a crash, taken from the report macOS writes for
//  every app that crashes (`~/Library/Logs/DiagnosticReports/Dub-*.ips`).
//
//  A list of what goes in, not of what stays out: Apple's report also
//  holds the account's home folder, serial-like keys of the Mac and the
//  memory around the crash, and whatever a later macOS adds would come
//  along by itself. Nothing here can hold a track, a path or a name.
//

import Foundation

struct CrashReport: Equatable, Identifiable {
    /// One step of what the thread was doing, the latest first.
    struct Step: Equatable {
        let function: String
        /// The program or system part it belongs to.
        let library: String
        /// Dub's own code, not the system's.
        let isDub: Bool
    }

    /// Made up here, so that sending the same report twice is one report.
    let id: UUID
    let date: Date
    let version: String
    let build: String
    let macOS: String
    let macOSBuild: String
    let mac: String
    let chip: String
    /// `EXC_BAD_ACCESS`, and the signal it came as.
    let kind: String
    let signal: String
    let thread: String
    let steps: [Step]
    /// Signed with a developer certificate, so a build Dub gave out.
    let isRelease: Bool
    /// How often Dub crashed since the DJ last answered, this one included.
    var times = 1

    /// More than Sentry keeps of one thread.
    static let mostSteps = 50
}

extension CrashReport {
    /// Reads an `.ips` file: one line about the report, then the report.
    /// `nil` when it is not a crash of Dub's.
    init?(ips: String, bundleID: String = "com.klos.dub") {
        guard let lineEnd = ips.firstIndex(of: "\n"),
              let head = Self.object(ips[..<lineEnd]),
              let body = Self.object(ips[ips.index(after: lineEnd)...]),
              head["bundleID"] as? String == bundleID,
              let written = head["timestamp"] as? String,
              let date = Self.dates.date(from: (body["captureTime"] as? String) ?? written)
                ?? Self.dates.date(from: written),
              let exception = body["exception"] as? [String: Any],
              let threads = body["threads"] as? [[String: Any]],
              let at = body["faultingThread"] as? Int, threads.indices.contains(at)
        else { return nil }

        let images = (body["usedImages"] as? [[String: Any]] ?? []).map(Self.imageName)
        // Dub's own tests run inside Dub.
        guard !images.contains("DubTests") else { return nil }

        // An error thrown by macOS's own code ends in the same few
        // functions every time; where it was thrown is kept beside them.
        let frames = body["lastExceptionBacktrace"] as? [[String: Any]]
            ?? threads[at]["frames"] as? [[String: Any]] ?? []

        id = UUID()
        self.date = date
        version = head["app_version"] as? String ?? ""
        build = head["build_version"] as? String ?? ""
        let system = body["osVersion"] as? [String: Any]
        macOS = (system?["train"] as? String ?? "").replacingOccurrences(of: "macOS ", with: "")
        macOSBuild = system?["build"] as? String ?? ""
        mac = body["modelCode"] as? String ?? ""
        chip = body["cpuType"] as? String == "ARM-64" ? "Apple" : "Intel"
        kind = exception["type"] as? String ?? "Crash"
        signal = exception["signal"] as? String ?? ""
        thread = Self.threadName(threads[at], index: at)
        steps = frames.prefix(Self.mostSteps).map { Self.step($0, images: images) }
        isRelease = !(body["codeSigningTeamID"] as? String ?? "").isEmpty
    }

    private static func object(_ text: Substring) -> [String: Any]? {
        (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any]
    }

    /// The file's name, never where it lies.
    private static func imageName(_ image: [String: Any]) -> String {
        let name = image["name"] as? String ?? image["path"] as? String ?? ""
        return (name as NSString).lastPathComponent
    }

    private static func threadName(_ thread: [String: Any], index: Int) -> String {
        if index == 0 { return "main" }
        return thread["name"] as? String ?? thread["queue"] as? String ?? "thread \(index)"
    }

    private static func step(_ frame: [String: Any], images: [String]) -> Step {
        let at = frame["imageIndex"] as? Int ?? -1
        let library = images.indices.contains(at) ? images[at] : ""
        let offset = frame["imageOffset"] as? Int ?? 0
        return Step(
            function: (frame["symbol"] as? String).map(plainName) ?? "\(library) + \(offset)",
            library: library,
            isDub: library.hasPrefix("Dub"))
    }

    /// Rust ends a function's name in a number that is another one in the
    /// next build, and the same crash would count as a new one there.
    static func plainName(_ symbol: String) -> String {
        symbol.replacingOccurrences(of: "::h[0-9a-f]{16}$", with: "", options: .regularExpression)
    }

    private static let dates: DateFormatter = {
        let reader = DateFormatter()
        reader.locale = Locale(identifier: "en_US_POSIX")
        reader.dateFormat = "yyyy-MM-dd HH:mm:ss.SSSS Z"
        return reader
    }()
}
