//
//  UpdateTests.swift
//  DubTests
//
//  A new Dub: which one is newer, what Dub asks GitHub, and the way from
//  the download to the changed places. The apps here are stand-ins of two
//  files, signed by nobody, in a folder of their own.
//

@testable import Dub
import SnapshotTesting
import SwiftUI
import XCTest

@MainActor
final class UpdateTests: XCTestCase {

    // MARK: - Versions

    func testNewerIsNewer() throws {
        let inOrder = [
            "0.9.12", "1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.5", "1.0.0-alpha.10",
            "1.0.0-alpha.beta", "1.0.0-beta.2", "1.0.0-rc.1", "1.0.0", "1.0.1-beta.1", "1.0.1", "1.1.0", "1.10.0", "2.0.0",
        ]
        let versions = try inOrder.map { try XCTUnwrap(DubVersion($0), $0) }
        XCTAssertEqual(versions.map(\.description), inOrder)
        for (i, old) in versions.enumerated() {
            XCTAssertFalse(old < old)
            for new in versions[(i + 1)...] {
                XCTAssertLessThan(old, new)
                XCTAssertFalse(new < old, "\(new) < \(old)")
            }
        }
        XCTAssertEqual(DubVersion("v1.0.0-alpha.5"), DubVersion("1.0.0-alpha.5"))
        XCTAssertEqual(DubVersion("1.0.0+7"), DubVersion("1.0.0"))
        for wrong in ["", "v", "1", "1.0", "1.0.0.0", "1.0.x", "1.0.0-", "1.0.0-a..b", "1.0.0-../../x", "-1.0.0", "1.0.0-ä"] {
            XCTAssertNil(DubVersion(wrong), wrong)
        }
    }

    func testDubKnowsItsOwnVersion() {
        XCTAssertNotNil(DubVersion.ofThisBuild)
    }

    // MARK: - GitHub

    func testReadsTheNewestRelease() throws {
        let release = try XCTUnwrap(DubRelease(github: Self.answer("1.0.0-alpha.6")))
        XCTAssertEqual(release.version.description, "1.0.0-alpha.6")
        XCTAssertEqual(release.page.absoluteString, "https://github.com/kLOsk/dub/releases/tag/v1.0.0-alpha.6")
        XCTAssertEqual(
            release.download?.url.absoluteString,
            "https://github.com/kLOsk/dub/releases/download/v1.0.0-alpha.6/Dub-macOS-universal.zip")
        XCTAssertEqual(release.download?.sha256, "ab12")
        XCTAssertNil(try XCTUnwrap(DubRelease(github: Self.answer("1.0.0", files: []))).download, "not up yet")
        let other = ["Dub-macOS-universal.zip.sha256", "Source.zip"]
        XCTAssertNil(try XCTUnwrap(DubRelease(github: Self.answer("1.0.0", files: other))).download, "not the app")
        XCTAssertNil(try XCTUnwrap(DubRelease(github: Self.answer("1.0.0", base: "http://github.com", page: "https://github.com"))).download)
        XCTAssertNil(DubRelease(github: Self.answer("1.0.0", page: "file:///etc")))
        XCTAssertNil(DubRelease(github: Self.answer("nightly")))
        XCTAssertNil(DubRelease(github: Data("{\"message\": \"API rate limit exceeded\"}".utf8)))
    }

    /// GitHub learns that a Dub asks, not which one or on what.
    func testTheQuestionSaysNothingAboutTheDJ() throws {
        let address = try XCTUnwrap(UpdateSource.ofThisBuild)
        XCTAssertEqual(address.absoluteString, "https://api.github.com/repos/kLOsk/dub/releases/latest")
        let request = DubRelease.question(to: address)
        XCTAssertNil(request.httpBody)
        XCTAssertEqual(request.allHTTPHeaderFields, [
            "Accept": "application/vnd.github+json", "User-Agent": "Dub", "Accept-Language": "en",
        ])
    }

    func testNotesAsThePageShowsThem() {
        let pieces = ReleaseNotes.pieces("""
        # Dub 1.0.0-alpha.6

        Updates and
        **crash reports**.

        > **Still an alpha.** Try it
        > at home.

        ## Download
        1. Unzip it.
        ## What's new
        - One line
          and its rest
          - deeper
        """)
        XCTAssertEqual(pieces, [
            .init(kind: .text, text: "Updates and **crash reports**."),
            .init(kind: .text, text: "**Still an alpha.** Try it at home."),
            .init(kind: .heading, text: "What's new"),
            .init(kind: .point(depth: 0), text: "One line and its rest"),
            .init(kind: .point(depth: 1), text: "deeper"),
        ])
    }

    // MARK: - Asking

    func testANewVersionIsOfferedUntilItIsSkipped() async throws {
        let place = try Place()
        place.offer("1.0.0-alpha.6")
        let desk = place.desk()
        await desk.askQuietly()
        XCTAssertEqual(desk.offered?.version.description, "1.0.0-alpha.6")

        desk.skip()
        XCTAssertNil(desk.offered)
        let next = place.desk()
        await next.askQuietly()
        XCTAssertNil(next.offered, "skipped for good")

        place.offer("1.0.0-alpha.7")
        await next.askQuietly()
        XCTAssertEqual(next.offered?.version.description, "1.0.0-alpha.7")
    }

    func testANewVersionOpensItsPageOnce() async throws {
        let place = try Place()
        let desk = place.desk()
        XCTAssertFalse(desk.isNewToTheDJ, "nothing was asked yet")
        place.offer("1.0.0-alpha.6")
        await desk.askQuietly()
        XCTAssertTrue(desk.isNewToTheDJ)
        let later = place.desk()
        await later.askQuietly()
        XCTAssertTrue(later.isNewToTheDJ, "a page that had no room to open is still to come")

        later.seen()
        XCTAssertFalse(later.isNewToTheDJ)
        XCTAssertNotNil(later.offered, "the line in the strip stays")
        let next = place.desk()
        await next.askQuietly()
        XCTAssertFalse(next.isNewToTheDJ, "kept across starts")

        place.offer("1.0.0-alpha.7")
        await next.askQuietly()
        XCTAssertTrue(next.isNewToTheDJ)
        next.skip()
        XCTAssertFalse(next.isNewToTheDJ)
    }

    func testAPageWithNothingNewMarksNothingAsSeen() async throws {
        let place = try Place()
        place.offer("1.0.0-alpha.5")
        let desk = place.desk()
        await desk.ask()
        desk.seen()
        place.offer("1.0.0-alpha.6")
        await desk.askQuietly()
        XCTAssertTrue(desk.isNewToTheDJ)
    }

    func testNothingNewIsNoNews() async throws {
        let place = try Place()
        for version in ["1.0.0-alpha.5", "1.0.0-alpha.4"] {
            place.offer(version)
            let desk = place.desk()
            await desk.askQuietly()
            XCTAssertNil(desk.offered)
            XCTAssertEqual(desk.step, .idle, "nobody asked, so nobody is told")
            await desk.ask()
            XCTAssertEqual(desk.step, .upToDate)
        }
        GitHubStandIn.files = [:]
        let desk = place.desk()
        await desk.askQuietly()
        XCTAssertEqual(desk.step, .idle)
        await desk.ask()
        XCTAssertEqual(desk.step, .noAnswer)
    }

    func testDubAsksByItselfOnlyWhenItMay() async throws {
        let place = try Place()
        place.offer("1.0.0-alpha.6")
        let off = place.desk()
        off.asksByItself = false
        off.askEveryDay(firstAfter: 0)
        let playing = place.desk()
        XCTAssertFalse(playing.asksByItself, "kept across starts")
        playing.asksByItself = true
        playing.start(hasMusic: { true })
        playing.askEveryDay(firstAfter: 0)
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertNil(off.release)
        XCTAssertNil(playing.release)

        let on = place.desk()
        on.askEveryDay(firstAfter: 0)
        try await Self.until { on.release != nil }
        XCTAssertEqual(on.step, .found, "and downloads nothing")
    }

    // MARK: - Installing

    func testTheNewDubTakesThePlaceOfTheOldOne() async throws {
        let place = try Place()
        try place.release("1.0.0-alpha.6")
        let desk = place.desk()
        await desk.ask()
        desk.load()
        try await Self.until { desk.step == .ready }
        XCTAssertEqual(try place.installed(), "1.0.0-alpha.5", "not before the click")
        XCTAssertTrue(place.restarts.list.isEmpty)

        await desk.install()
        XCTAssertEqual(try place.installed(), "1.0.0-alpha.6")
        XCTAssertEqual(try place.trashed(), "1.0.0-alpha.5")
        XCTAssertEqual(place.restarts.list.map(\.lastPathComponent), ["Dub.app"])
    }

    func testNothingIsInstalledWhileThereIsMusic() async throws {
        let place = try Place()
        try place.release("1.0.0-alpha.6")
        let desk = place.desk()
        var music = true
        desk.start(hasMusic: { music })
        await desk.ask()
        desk.load()
        try await Self.until { desk.step == .ready }
        await desk.install()
        XCTAssertEqual(desk.step, .ready)

        // The needle comes down while the files are looked at.
        var asked = 0
        desk.start(hasMusic: { asked += 1; return asked > 1 })
        await desk.install()
        XCTAssertEqual(asked, 2)
        XCTAssertEqual(desk.step, .ready)
        XCTAssertEqual(try place.installed(), "1.0.0-alpha.5")

        music = false
        desk.start(hasMusic: { music })
        await desk.install()
        XCTAssertEqual(try place.installed(), "1.0.0-alpha.6")
    }

    /// Every way a download can be wrong leaves the running Dub alone.
    func testWhatIsNotRightIsNotInstalled() async throws {
        let cases: [(UpdateFault, (Place) throws -> Void)] = [
            (.notLoaded, { try $0.release("1.0.0-alpha.6"); $0.takeDownloadAway() }),
            (.damaged, { try $0.release("1.0.0-alpha.6", sum: "ab12") }),
            (.damaged, { $0.offer("1.0.0-alpha.6", zip: Data("no zip at all".utf8)) }),
            (.notOurs, { try $0.release("1.0.0-alpha.6", after: { app in
                try Data("changed".utf8).write(to: app.appendingPathComponent("Contents/Resources/hello.txt"))
            }) }),
            (.notOurs, { try $0.release("1.0.0-alpha.6", bundleID: "com.somebody.else") }),
            (.otherVersion, { try $0.release("1.0.0-alpha.6", holding: "1.0.0-alpha.4") }),
            (.needsMacOS("99.0"), { try $0.release("1.0.0-alpha.6", needs: "99.0") }),
        ]
        for (fault, prepare) in cases {
            let place = try Place()
            try prepare(place)
            let desk = place.desk()
            await desk.ask()
            desk.load()
            try await Self.until(fault.text) { if case .failed = desk.step { return true } else { return false } }
            XCTAssertEqual(desk.step, .failed(fault))
            await desk.install()
            XCTAssertEqual(try place.installed(), "1.0.0-alpha.5")
            XCTAssertTrue(place.restarts.list.isEmpty)
        }
    }

    /// The new app waited, and somebody or something was at it.
    func testItIsLookedAtAgainBeforeItGoesIn() async throws {
        let place = try Place()
        try place.release("1.0.0-alpha.6")
        let swap = place.swap
        let release = try XCTUnwrap(DubRelease(github: XCTUnwrap(GitHubStandIn.files["/latest"])))
        let running = try XCTUnwrap(DubVersion("1.0.0-alpha.5"))
        let new = try swap.unpack(place.zip, of: release, over: running)
        XCTAssertNoThrow(try swap.check(new, is: release.version, over: running))
        try Data("changed".utf8).write(to: new.appendingPathComponent("Contents/Resources/hello.txt"))
        XCTAssertThrowsError(try swap.check(new, is: release.version, over: running)) {
            XCTAssertEqual($0 as? UpdateFault, .notOurs)
        }
        swap.clear(new)
        XCTAssertFalse(FileManager.default.fileExists(atPath: new.path))
    }

    func testStoppingADownloadGoesBackToTheOffer() async throws {
        let place = try Place()
        try place.release("1.0.0-alpha.6")
        defer { GitHubStandIn.holds = false }
        let desk = place.desk()
        await desk.ask()
        GitHubStandIn.holds = true
        desk.load()
        try await Task.sleep(nanoseconds: 50_000_000)
        desk.stopLoading()
        try await Self.until { desk.step == .found }
    }

    /// The page the click comes from does not hold the restart up.
    func testAnOpenPageLetsDubQuit() {
        let page = NSWindow()
        XCTAssertTrue(page.preventsApplicationTerminationWhenModal, "macOS's own way")
        QuitGuard.letGo([page])
        XCTAssertFalse(page.preventsApplicationTerminationWhenModal)
    }

    // MARK: - Whose app it is

    /// The rule of a release: Apple's certificate, our team.
    func testARealReleaseNeedsOurSignature() throws {
        let seal = AppSeal.developerID(team: "ABCDE12345")
        let place = try Place()
        XCTAssertFalse(seal.fits(place.app), "signed by nobody")
        XCTAssertFalse(seal.fits(URL(fileURLWithPath: "/System/Applications/Calculator.app")), "signed by Apple")
        XCTAssertFalse(seal.fits(place.app.appendingPathComponent("not there")))
    }

    func testACopyThatCannotReplaceItselfSaysSoFirst() throws {
        let place = try Place()
        XCTAssertNil(place.swap.obstacle)
        XCTAssertEqual(AppSwap(app: place.app, seal: nil).obstacle, .notSigned)
        XCTAssertEqual(
            AppSwap(app: URL(fileURLWithPath: "/private/var/x/AppTranslocation/y/d/Dub.app"), seal: place.swap.seal).obstacle,
            .notMoved)
        XCTAssertEqual(
            AppSwap(app: URL(fileURLWithPath: "/System/Applications/Calculator.app"), seal: place.swap.seal).obstacle,
            .notAllowed)
        // This very Dub is a Debug build and has no business replacing itself.
        XCTAssertEqual(AppSwap.ofThisBuild.obstacle, .notSigned)
    }

    func testTheMacOSAVersionNeeds() {
        XCTAssertTrue(AppSwap.thisMacHas("13.0"))
        XCTAssertTrue(AppSwap.thisMacHas("13"))
        XCTAssertFalse(AppSwap.thisMacHas("99.1.2"))
    }

    // MARK: - Looks

    func testLooks() throws {
        let release = try XCTUnwrap(DubRelease(github: Self.answer("1.0.0-alpha.6", notes: """
        # Dub 1.0.0-alpha.6

        The sixth alpha is about **your voice and your trust**.

        ## What's new

        **Updates**
        - Dub says when there is a new version and installs it on a click,
          never while a deck plays.
        - It asks GitHub, see [the manual](https://example.test).

        **Sounds**
        - Fifteen samples come with Dub.
        """)))
        let page = { (step: UpdateDesk.Step, release: DubRelease?, obstacle: UpdateObstacle?, music: Bool) in
            UpdatePage(
                running: "1.0.0-alpha.5", release: release, step: step, obstacle: obstacle,
                hasMusic: music, asksByItself: .constant(true), act: { _ in })
        }
        let view = HStack(alignment: .top, spacing: DubSpacing.lg) {
            VStack(spacing: DubSpacing.lg) {
                StripChip.update(open: {})
                page(.found, release, nil, false)
                page(.loading(0.43), release, nil, false)
                page(.upToDate, nil, nil, false)
            }
            VStack(spacing: DubSpacing.lg) {
                page(.ready, release, nil, false)
                page(.ready, release, nil, true)
                page(.noAnswer, nil, nil, false)
            }
            VStack(spacing: DubSpacing.lg) {
                page(.failed(.notOurs), release, nil, false)
                page(.found, release, .notSigned, false)
                page(.asking, nil, nil, false)
            }
        }
        .padding(DubSpacing.lg)
        .background(DubColor.surface1)
        .environment(\.colorScheme, .dark)

        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: PixelDiff.view(), named: "update-chip-and-page")
    }

    // MARK: - Helpers

    private static func until(_ what: String = "", _ done: @MainActor () -> Bool) async throws {
        for _ in 0..<1_000 where !done() { try await Task.sleep(nanoseconds: 10_000_000) }
        XCTAssertTrue(done(), what)
    }

    nonisolated static func answer(
        _ version: String, base: String = "https://github.com", page: String? = nil,
        sum: String = "ab12", notes: String = "", files: [String]? = nil
    ) -> Data {
        let names = files ?? ["Dub-macOS-universal.zip"]
        let answer: [String: Any] = [
            "tag_name": "v\(version)", "body": notes,
            "html_url": "\(page ?? base)/kLOsk/dub/releases/tag/v\(version)",
            "assets": names.map {
                ["name": $0, "digest": "sha256:\(sum)",
                 "browser_download_url": "\(base)/kLOsk/dub/releases/download/v\(version)/\($0)"]
            },
        ]
        return (try? JSONSerialization.data(withJSONObject: answer)) ?? Data()
    }

    /// A folder with a small Dub.app in it, and a GitHub that has another.
    private struct Place {
        final class Restarts { var list: [URL] = [] }

        let folder: URL
        let app: URL
        let zip: URL
        let trash: URL
        let defaults = SettingsInMemory()
        let restarts = Restarts()

        init() throws {
            folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            app = folder.appendingPathComponent("Applications/Dub.app")
            zip = folder.appendingPathComponent("Dub.zip")
            trash = folder.appendingPathComponent("Trash")
            try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
            try Self.make(app, version: "1.0.0-alpha.5")
            GitHubStandIn.files = [:]
        }

        var swap: AppSwap {
            AppSwap(app: app, seal: AppSeal(rule: "identifier \"com.klos.dub\""), toTrash: { [trash] old in
                try FileManager.default.moveItem(at: old, to: trash.appendingPathComponent("Dub.app"))
            })
        }

        @MainActor
        func desk() -> UpdateDesk {
            let sessions = URLSessionConfiguration.ephemeral
            sessions.protocolClasses = [GitHubStandIn.self]
            return UpdateDesk(
                running: DubVersion("1.0.0-alpha.5"), source: URL(string: "https://example.test/latest"),
                swap: swap, session: URLSession(configuration: sessions), defaults: defaults,
                restart: { [restarts] in restarts.list.append($0) })
        }

        func offer(_ version: String, zip: Data? = nil, sum: String? = nil) {
            let answer = UpdateTests.answer(version, sum: sum ?? "")
            GitHubStandIn.files["/latest"] = zip != nil && sum == nil
                ? Data(String(decoding: answer, as: UTF8.self).replacingOccurrences(of: "sha256:", with: "none:").utf8)
                : answer
            GitHubStandIn.files["/kLOsk/dub/releases/download/v\(version)/Dub-macOS-universal.zip"] = zip
        }

        func takeDownloadAway() {
            GitHubStandIn.files = GitHubStandIn.files.filter { $0.key == "/latest" }
        }

        func release(
            _ version: String, holding: String? = nil, sum: String? = nil,
            bundleID: String = "com.klos.dub", needs: String = "13.0", after: (URL) throws -> Void = { _ in }
        ) throws {
            let new = folder.appendingPathComponent("new/Dub.app")
            try Self.make(new, version: holding ?? version, bundleID: bundleID, needs: needs)
            try after(new)
            try Self.run("/usr/bin/ditto", ["-c", "-k", "--sequesterRsrc", "--keepParent", new.path, zip.path])
            let data = try Data(contentsOf: zip)
            let real = try Self.run("/usr/bin/shasum", ["-a", "256", zip.path])
            offer(version, zip: data, sum: sum ?? String(real.prefix(64)))
        }

        func installed() throws -> String { try Self.version(of: app) }
        func trashed() throws -> String { try Self.version(of: trash.appendingPathComponent("Dub.app")) }

        private static func version(of app: URL) throws -> String {
            let facts = NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist"))
            return try XCTUnwrap(facts?["CFBundleShortVersionString"] as? String)
        }

        private static func make(
            _ app: URL, version: String, bundleID: String = "com.klos.dub", needs: String = "13.0"
        ) throws {
            let files = FileManager.default
            let contents = app.appendingPathComponent("Contents")
            for folder in ["MacOS", "Resources"] {
                try files.createDirectory(
                    at: contents.appendingPathComponent(folder), withIntermediateDirectories: true)
            }
            try files.copyItem(
                at: URL(fileURLWithPath: "/usr/bin/true"), to: contents.appendingPathComponent("MacOS/Dub"))
            try Data("hello".utf8).write(to: contents.appendingPathComponent("Resources/hello.txt"))
            let facts: NSDictionary = [
                "CFBundleIdentifier": bundleID, "CFBundleExecutable": "Dub", "CFBundlePackageType": "APPL",
                "CFBundleShortVersionString": version, "LSMinimumSystemVersion": needs,
            ]
            try facts.write(to: contents.appendingPathComponent("Info.plist"))
            try run("/usr/bin/codesign", ["--force", "--sign", "-", app.path])
        }

        @discardableResult
        private static func run(_ tool: String, _ arguments: [String]) throws -> String {
            let process = Process()
            let out = Pipe()
            process.executableURL = URL(fileURLWithPath: tool)
            process.arguments = arguments
            process.standardOutput = out
            process.standardError = FileHandle.nullDevice
            try process.run()
            let said = out.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            XCTAssertEqual(process.terminationStatus, 0, tool)
            return String(decoding: said, as: UTF8.self)
        }
    }
}

/// GitHub, without leaving the Mac.
private final class GitHubStandIn: URLProtocol {
    nonisolated(unsafe) static var files: [String: Data] = [:]
    /// Answers nothing, as a slow line does.
    nonisolated(unsafe) static var holds = false

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        guard !Self.holds, let url = request.url else { return }
        let data = Self.files[url.path]
        if let answer = HTTPURLResponse(
            url: url, statusCode: data == nil ? 404 : 200, httpVersion: nil,
            headerFields: ["Content-Length": String(data?.count ?? 0)]) {
            client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
        }
        if let data { client?.urlProtocol(self, didLoad: data) }
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}
