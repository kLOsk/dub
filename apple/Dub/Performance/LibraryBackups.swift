//
//  LibraryBackups.swift
//  Dub
//
//  The copies Dub makes of its library (`dub-library/src/backup.rs`,
//  FFI 100), and the way back to one: from Preferences ▸ Library, and as
//  an offer when the library will not open.
//

import AppKit
import DubCore

extension LibraryBackupInfo {

    var date: Date { Date(timeIntervalSince1970: TimeInterval(takenAt)) }

    /// "Today at 14:02", "22 December 2026 at 21:40".
    var dateText: String {
        let formatter = DateFormatter()
        formatter.dateStyle = .long
        formatter.timeStyle = .short
        formatter.doesRelativeDateFormatting = true
        return formatter.string(from: date)
    }
}

/// What "Remove missing" asks, by why the tracks are missing. A track on a
/// drive that is not plugged in is one the DJ still owns: it goes only when
/// it is all there is to remove, and only if they say the drive is gone.
struct RemoveMissingQuestion: Equatable {
    let title: String
    let detail: String
    /// Removing means the tracks of an unplugged drive.
    let unplugged: Bool

    private static let copied =
        "Dub copies the library first, so you can go back to it in Preferences ▸ Library. "
        + "No music file is deleted."

    /// `nil`: nothing is missing any more.
    init?(_ split: LibraryMissingSplit) {
        let drives = split.drives.filter { !$0.isEmpty }.map { "“\($0)”" }
        let drive = drives.isEmpty ? "a drive" : drives.formatted(.list(type: .and).locale(Locale(identifier: "en")))
        let isNot = drives.count > 1 ? "are not" : "is not"
        let (gone, away) = (split.gone.count, split.unplugged.count)
        if gone > 0 {
            unplugged = false
            title = gone == 1
                ? "Remove this missing track from the library?"
                : "Remove \(gone) missing tracks from the library?"
            var text = "Cues, grids and places in crates go too. " + Self.copied
                + " A track that another app's library still lists comes back "
                + "the next time that library is read."
            if away > 0 {
                text += "\n\n\(away) more \(away == 1 ? "is" : "are") on \(drive), "
                    + "which \(isNot) plugged in, and \(away == 1 ? "stays" : "stay")."
            }
            detail = text
        } else if away > 0 {
            unplugged = true
            title = "\(drives.isEmpty ? "The drive" : drive) \(isNot) plugged in"
            detail = (away == 1 ? "This track is" : "These \(away) tracks are")
                + " on it. Plug it in and \(away == 1 ? "it is" : "they are") back, "
                + "with cues, grids and places in crates.\n\nRemove "
                + "\(away == 1 ? "it" : "them") only if the drive is gone for good. " + Self.copied
        } else {
            return nil
        }
    }

    /// Ask. `true` to remove.
    @MainActor
    func confirmed() -> Bool {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = title
        alert.informativeText = detail
        // The first button is the one Return presses.
        alert.addButton(withTitle: unplugged ? "Keep" : "Remove")
        alert.addButton(withTitle: unplugged ? "Remove Anyway" : "Cancel")
        alert.buttons[unplugged ? 1 : 0].hasDestructiveAction = true
        return alert.runModal() == (unplugged ? .alertSecondButtonReturn : .alertFirstButtonReturn)
    }
}

extension WaveformAppModel {

    /// Today's copy, if there is none yet. Not while a record plays: it
    /// can wait, and the disk is the set's.
    func backUpLibraryDaily() async {
        guard libraryModel.libraryIsOpen, !deckA.isPlaying, !deckB.isPlaying else { return }
        let library = self.library
        let failure: Error? = await Task.detached(priority: .utility) {
            do {
                _ = try library.backUpDaily()
                return nil
            } catch {
                return error
            }
        }.value
        if let failure {
            surfaceNotice("Today's copy of the library was not made: \(failure.localizedDescription)")
        }
    }

    /// Why the library cannot be swapped now; `nil` when it can.
    var restoreBlocked: String? {
        if deckA.isPlaying || deckB.isPlaying { return "Stop both decks first." }
        if ripPhase != .none { return "Finish the recording first." }
        if libraryModel.libraryImportInProgress { return "An import is running." }
        return nil
    }

    func confirmRestore(_ backup: LibraryBackupInfo) {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "Go back to the library of \(backup.dateText)?"
        alert.informativeText =
            "Cues, grids, crates and ratings return to what they were then, and the decks are "
            + "emptied. Dub copies the library as it is now first, so you can come back to it."
        alert.addButton(withTitle: "Go Back")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        restoreLibrary(backup)
    }

    /// The library did not open. The cause may pass — another Dub has it,
    /// a disk is full — so the copy is an offer and never the default.
    func offerRestore(after error: Error) {
        guard !QuitGuard.underTest, let newest = (try? library.backups())?.first else { return }
        let alert = NSAlert()
        alert.alertStyle = .critical
        alert.messageText = "Dub can't open its library"
        alert.informativeText =
            "\(error.localizedDescription)\n\nThe newest copy is from \(newest.dateText). "
            + "Going back to it sets the library that won't open aside; it is not deleted. "
            + "If another Dub is running, quit it and open this one again first."
        alert.addButton(withTitle: "Not Now")
        alert.addButton(withTitle: "Go Back to the Copy")
        guard alert.runModal() == .alertSecondButtonReturn else { return }
        restoreLibrary(newest)
    }

    private func restoreLibrary(_ backup: LibraryBackupInfo) {
        guard restoreBlocked == nil else { return }
        stopMissingFilesScanner()
        // What is on the decks may not be in that library.
        if isRunning { applyConfig() }
        libraryModel.libraryIsOpen = false
        let library = self.library
        Task { @MainActor in
            let failure: Error? = await Task.detached(priority: .userInitiated) {
                do {
                    try library.restoreBackup(path: backup.path)
                    return nil
                } catch {
                    return error
                }
            }.value
            if failure == nil || library.isOpen() { openLibraryIfNeeded() }
            // Both make the browser read its list again, whatever the count.
            libraryModel.analysisGeneration &+= 1
            libraryModel.crateContentGeneration &+= 1
            if let failure {
                surfaceError("The library was not changed: \(failure.localizedDescription)")
            }
        }
    }
}
