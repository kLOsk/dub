//
//  UpdateDesk.swift
//  Dub
//
//  Says when there is a new Dub and puts it in on a click (PRD §12, M23).
//  By itself it only asks which version is the newest, when Dub starts and
//  once a day after that, and opens the page of a new one once. Downloading
//  and installing are the DJ's two clicks, and nothing is installed while
//  there is music.
//

import SwiftUI

@MainActor
final class UpdateDesk: ObservableObject {
    enum Step: Equatable {
        case idle
        case asking
        case upToDate
        case noAnswer
        case found
        case loading(Double)
        case checking
        case ready
        case failed(UpdateFault)
    }

    @Published private(set) var release: DubRelease?
    @Published private(set) var step = Step.idle
    @Published private(set) var skipped: String?
    @Published var asksByItself: Bool {
        didSet { defaults.set(asksByItself, forKey: Self.byItselfKey) }
    }

    let running: DubVersion?
    let obstacle: UpdateObstacle?

    private let source: URL?
    private let swap: AppSwap
    private let session: URLSession
    private let defaults: UserDefaults
    /// Quits and comes back as the new version.
    private let restart: (URL) -> Void
    private var hasMusic: () -> Bool = { false }
    private var work: Task<Void, Never>?
    /// The new app, unpacked and checked.
    private var new: URL?

    nonisolated static let byItselfKey = "dub.asksForUpdates"
    nonisolated static let skippedKey = "dub.updateSkipped"
    nonisolated static let seenKey = "dub.updateSeen"

    init(
        running: DubVersion? = .ofThisBuild,
        source: URL? = UpdateSource.ofThisBuild,
        swap: AppSwap = .ofThisBuild,
        session: URLSession = URLSession(configuration: .ephemeral),
        defaults: UserDefaults = .standard,
        restart: @escaping (URL) -> Void = UpdateDesk.restartDub
    ) {
        self.running = running
        self.source = source
        self.swap = swap
        self.session = session
        self.defaults = defaults
        self.restart = restart
        obstacle = swap.obstacle
        asksByItself = defaults.object(forKey: Self.byItselfKey) as? Bool ?? true
        skipped = defaults.object(forKey: Self.skippedKey) as? String
    }

    /// What the line in the status strip is about; `nil` hides it.
    var offered: DubRelease? {
        guard let release, release.version.description != skipped else { return nil }
        return release
    }

    /// Its page has not been on the screen yet, so it may open by itself
    /// (Daniel overlooked the line in the strip, 2027-01-02). Once: a DJ who
    /// says Later has the line.
    var isNewToTheDJ: Bool {
        guard step == .found, let offered else { return false }
        return defaults.string(forKey: Self.seenKey) != offered.version.description
    }

    /// The page is on the screen.
    func seen() {
        guard let release else { return }
        defaults.set(release.version.description, forKey: Self.seenKey)
    }

    // MARK: - Asking

    /// - Parameter firstAfter: the page is to come up before the DJ has
    ///   begun with something, and not in the middle of it.
    func start(hasMusic: @escaping () -> Bool, firstAfter: TimeInterval = 1) {
        self.hasMusic = hasMusic
        guard UpdateSource.asksByItself else { return }
        askEveryDay(firstAfter: firstAfter)
    }

    func askEveryDay(firstAfter: TimeInterval) {
        Task { [weak self] in
            var asked = Date.distantPast
            try? await Task.sleep(nanoseconds: UInt64(firstAfter * 1_000_000_000))
            while let desk = self {
                if desk.asksByItself, !desk.hasMusic(), Date().timeIntervalSince(asked) >= 24 * 3_600,
                   await desk.askQuietly() {
                    asked = Date()
                }
                try? await Task.sleep(nanoseconds: 15 * 60 * 1_000_000_000)
            }
        }
    }

    /// Nobody asked for this one, so only a new version is worth a word.
    /// - Returns: whether there was an answer.
    @discardableResult
    func askQuietly() async -> Bool {
        guard isFree, let answer = await answer() else { return false }
        if isFree, isNews(answer) {
            release = answer
            step = .found
        }
        return true
    }

    /// From the menu, or the page's button.
    func ask() async {
        guard isFree else { return }
        step = .asking
        let answer = await answer()
        guard step == .asking else { return }
        guard let answer else {
            step = release == nil ? .noAnswer : .found
            return
        }
        release = isNews(answer) ? answer : nil
        step = release == nil ? .upToDate : .found
    }

    private func answer() async -> DubRelease? {
        guard let source,
              let (data, response) = try? await session.data(for: DubRelease.question(to: source)),
              (response as? HTTPURLResponse)?.statusCode == 200
        else { return nil }
        return DubRelease(github: data)
    }

    private func isNews(_ release: DubRelease) -> Bool {
        running.map { release.version > $0 } ?? false
    }

    /// Nothing is under way that an answer would pull the floor from.
    private var isFree: Bool {
        switch step {
        case .idle, .upToDate, .noAnswer, .found, .failed: return true
        case .asking, .loading, .checking, .ready: return false
        }
    }

    func skip() {
        guard let release else { return }
        skipped = release.version.description
        defaults.set(skipped, forKey: Self.skippedKey)
    }

    // MARK: - Installing

    func load() {
        guard isFree, obstacle == nil, let release, let running, let download = release.download else { return }
        step = .loading(0)
        work = Task { [swap, session] in
            do {
                let zip = try await UpdateFetch.file(download.url, with: session) { part in
                    Task { @MainActor [weak self] in self?.loaded(part) }
                }
                defer { try? FileManager.default.removeItem(at: zip) }
                try Task.checkCancellation()
                step = .checking
                let new = try await Task.detached(priority: .utility) {
                    try swap.unpack(zip, of: release, over: running)
                }.value
                self.new = new
                step = .ready
            } catch {
                step = Task.isCancelled ? .found : .failed(error as? UpdateFault ?? .notLoaded)
            }
        }
    }

    private func loaded(_ part: Double) {
        guard case .loading(let before) = step, part > before else { return }
        step = .loading(part)
    }

    func stopLoading() {
        guard case .loading = step else { return }
        work?.cancel()
    }

    /// Dub closes and opens again in this. Never while there is music.
    func install() async {
        guard step == .ready, let new, let release, let running, !hasMusic() else { return }
        step = .checking
        do {
            let swap = swap
            try await Task.detached(priority: .userInitiated) {
                try swap.check(new, is: release.version, over: running)
            }.value
            // A needle can come down while the files are looked at.
            guard !hasMusic() else {
                step = .ready
                return
            }
            try swap.changePlaces(with: new)
        } catch {
            swap.clear(new)
            self.new = nil
            step = .failed(error as? UpdateFault ?? .notReplaced)
            return
        }
        restart(swap.app)
    }

    nonisolated static func restartDub(at app: URL) {
        Task { @MainActor in
            // Without the one that opens it again, the DJ finds Dub closed
            // and starts the new one by hand.
            _ = AppSwap.openAfterQuitting(app)
            QuitGuard.shared.confirm()
        }
    }
}
