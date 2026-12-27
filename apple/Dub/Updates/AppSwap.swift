//
//  AppSwap.swift
//  Dub
//
//  Puts a new Dub where the old one is. Everything is unpacked and checked
//  beside it first; then the two change places in one step of the file
//  system, so there is a whole Dub in the folder at every moment, and the
//  old one goes to the Trash.
//

import AppKit
import CryptoKit

struct AppSwap: Sendable {
    /// The app that is running, and is replaced.
    let app: URL
    let seal: AppSeal?
    var toTrash: @Sendable (URL) throws -> Void = { try FileManager.default.trashItem(at: $0, resultingItemURL: nil) }

    static let ofThisBuild = AppSwap(app: Bundle.main.bundleURL, seal: .ofThisBuild)

    var obstacle: UpdateObstacle? {
        if seal == nil { return .notSigned }
        // An app opened where the browser left it is run by macOS from a
        // read-only copy somewhere else.
        if app.path.contains("/AppTranslocation/") { return .notMoved }
        let files = FileManager.default
        let folder = app.deletingLastPathComponent()
        guard files.isWritableFile(atPath: folder.path), files.isWritableFile(atPath: app.path) else {
            return .notAllowed
        }
        return nil
    }

    /// The new app, unpacked on the volume the old one is on and checked.
    func unpack(_ zip: URL, of release: DubRelease, over running: DubVersion) throws -> URL {
        if let sum = release.download?.sha256 {
            guard let data = try? Data(contentsOf: zip, options: .mappedIfSafe),
                  SHA256.hash(data: data).map({ String(format: "%02x", $0) }).joined() == sum
            else { throw UpdateFault.damaged }
        }
        guard let place = try? FileManager.default.url(
            for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: app, create: true)
        else { throw UpdateFault.notReplaced }
        do {
            guard Self.run("/usr/bin/ditto", ["-x", "-k", zip.path, place.path]) else {
                throw UpdateFault.damaged
            }
            let new = place.appendingPathComponent("Dub.app", isDirectory: true)
            try check(new, is: release.version, over: running)
            return new
        } catch {
            clear(place.appendingPathComponent("Dub.app"))
            throw error
        }
    }

    /// Asked again right before the change of places: the new app may have
    /// waited for hours, in a folder macOS tidies up.
    func check(_ new: URL, is version: DubVersion, over running: DubVersion) throws {
        let kind = try? new.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
        guard kind?.isDirectory == true, kind?.isSymbolicLink != true else { throw UpdateFault.damaged }
        guard let seal, seal.fits(new) else { throw UpdateFault.notOurs }
        guard let facts = NSDictionary(contentsOf: new.appendingPathComponent("Contents/Info.plist")),
              let named = (facts["CFBundleShortVersionString"] as? String).flatMap(DubVersion.init)
        else { throw UpdateFault.damaged }
        // Also keeps an old release from being handed out as a new one.
        guard named == version, named > running else { throw UpdateFault.otherVersion }
        if let needs = facts["LSMinimumSystemVersion"] as? String, !Self.thisMacHas(needs) {
            throw UpdateFault.needsMacOS(needs)
        }
    }

    func changePlaces(with new: URL) throws {
        guard renamex_np(new.path, app.path, UInt32(RENAME_SWAP)) == 0 else {
            throw UpdateFault.notReplaced
        }
        // The new Dub is in. An old one that will not go to the Trash is no
        // reason to say otherwise: macOS clears the folder it is in.
        try? toTrash(new)
        LSRegisterURL(app as CFURL, true)
    }

    /// Removes what `unpack` put there and nothing else.
    func clear(_ new: URL) {
        try? FileManager.default.removeItem(at: new.deletingLastPathComponent())
    }

    /// Opens the app at the same place once this Dub is gone: two at a time
    /// would both want the interface and the library.
    static func openAfterQuitting(_ app: URL) -> Bool {
        let waiter = Process()
        waiter.executableURL = URL(fileURLWithPath: "/bin/sh")
        waiter.arguments = [
            "-c", "while /bin/kill -0 \"$0\" 2>/dev/null; do /bin/sleep 0.2; done; exec /usr/bin/open \"$1\"",
            String(ProcessInfo.processInfo.processIdentifier), app.path,
        ]
        return (try? waiter.run()) != nil
    }

    static func thisMacHas(_ needed: String) -> Bool {
        let parts = needed.split(separator: ".").map { Int($0) ?? 0 } + [0, 0, 0]
        return ProcessInfo.processInfo.isOperatingSystemAtLeast(OperatingSystemVersion(
            majorVersion: parts[0], minorVersion: parts[1], patchVersion: parts[2]))
    }

    private static func run(_ tool: String, _ arguments: [String]) -> Bool {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return false }
        process.waitUntilExit()
        return process.terminationStatus == 0
    }
}
