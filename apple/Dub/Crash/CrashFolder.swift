//
//  CrashFolder.swift
//  Dub
//
//  Where macOS leaves its crash reports. Read, never written: they are the
//  Mac's, and Console shows them to whoever looks there.
//

import Foundation

struct CrashFolder {
    let folders: [URL]

    /// The account's own reports, and the ones macOS has already offered
    /// to Apple, which it moves aside.
    static let ofThisMac: CrashFolder = {
        let reports = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Logs/DiagnosticReports")
        return CrashFolder(folders: [reports, reports.appendingPathComponent("Retired")])
    }()

    /// Past this it is no report of one crash.
    private static let mostBytes = 8_000_000

    /// Dub's newest crash after `answered`, and how many there were.
    func newest(after answered: Date) -> CrashReport? {
        let crashes = files(after: answered)
            .compactMap { try? String(contentsOf: $0, encoding: .utf8) }
            .compactMap { CrashReport(ips: $0) }
            .filter { $0.date > answered }
        guard var newest = crashes.max(by: { $0.date < $1.date }) else { return nil }
        newest.times = crashes.count
        return newest
    }

    private func files(after date: Date) -> [URL] {
        let wanted: Set<URLResourceKey> = [.contentModificationDateKey, .fileSizeKey]
        return folders
            .flatMap {
                (try? FileManager.default.contentsOfDirectory(
                    at: $0, includingPropertiesForKeys: Array(wanted))) ?? []
            }
            .filter { $0.lastPathComponent.hasPrefix("Dub-") && $0.pathExtension == "ips" }
            .filter { file in
                guard let about = try? file.resourceValues(forKeys: wanted),
                      let written = about.contentModificationDate, let bytes = about.fileSize
                else { return false }
                return written > date && bytes < Self.mostBytes
            }
    }
}
