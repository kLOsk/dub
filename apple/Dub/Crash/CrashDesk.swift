//
//  CrashDesk.swift
//  Dub
//
//  After a crash the next start finds the report macOS wrote, shows it,
//  and sends it if the DJ says so (PRD §2.2.7). There is no setting: every
//  report is asked about, and a DJ who never answers never sends one.
//
//  A Dub that crashed mid-set is started again in a hurry. So nothing
//  opens by itself: a line in the status strip, gone while there is music.
//

import Foundation

@MainActor
final class CrashDesk: ObservableObject {
    enum Sending: Equatable {
        case notYet
        case now
        case failed
        case done
    }

    @Published private(set) var report: CrashReport?
    @Published private(set) var sending = Sending.notYet

    private let address: SentryAddress?
    private let folder: CrashFolder
    private let defaults: UserDefaults
    private let session: URLSession

    nonisolated static let answeredKey = "dub.crashReportsAnswered"

    /// macOS writes a report some seconds after the crash, and a DJ is
    /// quicker than that.
    private static let looksAfterSecs: [UInt64] = [0, 20, 120]

    init(
        address: SentryAddress? = .ofThisBuild,
        folder: CrashFolder = .ofThisMac,
        defaults: UserDefaults = .standard,
        session: URLSession = URLSession(configuration: .ephemeral)
    ) {
        self.address = address
        self.folder = folder
        self.defaults = defaults
        self.session = session
    }

    func start() {
        guard address != nil else { return }
        // Read before anything can crash, so a first start that ends in one
        // has it to show at the second.
        _ = answeredUntil()
        Task { [weak self, folder] in
            for secs in Self.looksAfterSecs {
                try? await Task.sleep(nanoseconds: secs * 1_000_000_000)
                guard let answered = self?.answeredUntil() else { return }
                let found = await Task.detached(priority: .utility) {
                    folder.newest(after: answered)
                }.value
                guard let self, self.report == nil else { return }
                self.report = found
            }
        }
    }

    /// The DJ has answered for every crash up to here. A Dub that has never
    /// asked begins now: what crashed before it could ask stays the Mac's.
    private func answeredUntil() -> Date {
        if let answered = defaults.object(forKey: Self.answeredKey) as? Double {
            return Date(timeIntervalSince1970: answered)
        }
        let now = Date()
        defaults.set(now.timeIntervalSince1970, forKey: Self.answeredKey)
        return now
    }

    func send() async {
        guard let report, let address, sending != .now, sending != .done else { return }
        sending = .now
        let answer = try? await session.data(for: SentryPost.request(report, to: address)).1
        let status = (answer as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            sending = .failed
            return
        }
        answered(report)
        sending = .done
    }

    func dontSend() {
        if let report { answered(report) }
        report = nil
        sending = .notYet
    }

    /// The report is off the screen. One without an answer keeps its line
    /// in the strip, and is asked about again at the next start.
    func putAway() {
        if sending == .done { report = nil }
        if sending != .now { sending = .notYet }
    }

    private func answered(_ report: CrashReport) {
        defaults.set(report.date.timeIntervalSince1970, forKey: Self.answeredKey)
    }
}
