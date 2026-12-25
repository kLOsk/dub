import DubCore
import XCTest

@testable import Dub

/// The library sidebar's folds (Daniel, 2026-11-16: "library left needs
/// more folding options … for example folding itunes folders in", "also
/// sections should be collapsible").
final class LibrarySidebarFoldingTests: XCTestCase {

    private func crate(_ id: Int64, _ name: String, parent: Int64? = nil, tracks: UInt64 = 3)
        -> LibraryImportedCrate
    {
        LibraryImportedCrate(id: id, source: "itunes", name: name, parentId: parent, trackCount: tracks)
    }

    /// An Apple Music library: a folder of albums, a playlist on its own,
    /// and a folder inside the folder.
    private var tree: [LibraryImportedCrate] {
        [
            crate(1, "Albums", tracks: 0),
            crate(2, "Barry White", parent: 1),
            crate(3, "Live", parent: 1, tracks: 0),
            crate(4, "Beach Boys Live", parent: 3),
            crate(5, "Warm up"),
        ]
    }

    /// Folders start folded: only the top of the tree shows.
    func testFoldersStartFolded() {
        let rows = SidebarFolding().visibleNodes(tree, kind: .itunes)
        XCTAssertEqual(rows.map(\.crate.name), ["Albums", "Warm up"])
        XCTAssertEqual(rows.map(\.hasChildren), [true, false])
        XCTAssertEqual(rows.map(\.isOpen), [false, false])
    }

    /// Opening a folder shows its children, indented; a folder inside it
    /// stays folded until it is opened too.
    func testOpeningAFolderShowsItsChildren() {
        var f = SidebarFolding()
        f.toggleFolder(.itunes, path: ["Albums"])
        var rows = f.visibleNodes(tree, kind: .itunes)
        XCTAssertEqual(rows.map(\.crate.name), ["Albums", "Barry White", "Live", "Warm up"])
        XCTAssertEqual(rows.map(\.depth), [0, 1, 1, 0])

        f.toggleFolder(.itunes, path: ["Albums", "Live"])
        rows = f.visibleNodes(tree, kind: .itunes)
        XCTAssertEqual(
            rows.map(\.crate.name), ["Albums", "Barry White", "Live", "Beach Boys Live", "Warm up"])
        XCTAssertEqual(rows[3].path, ["Albums", "Live", "Beach Boys Live"])

        f.toggleFolder(.itunes, path: ["Albums"])
        XCTAssertEqual(f.visibleNodes(tree, kind: .itunes).map(\.crate.name), ["Albums", "Warm up"],
                       "folding the outer folder hides everything under it")
    }

    /// A folder holds playlists, not tracks: its counter counts the
    /// playlists under it, nested folders' included (Daniel, 2026-11-16).
    /// A playlist — and a crate that holds tracks beside sub-crates —
    /// counts tracks.
    func testAFolderCountsItsPlaylists() {
        var f = SidebarFolding()
        f.toggleFolder(.itunes, path: ["Albums"])
        let rows = f.visibleNodes(tree, kind: .itunes)
        let albums = rows[0], barry = rows[1], live = rows[2]
        XCTAssertEqual(albums.count.value, 2, "Barry White, and Beach Boys Live inside Live")
        XCTAssertTrue(albums.count.isPlaylists)
        XCTAssertEqual(live.count.value, 1)
        XCTAssertEqual(barry.count.value, 3)
        XCTAssertFalse(barry.count.isPlaylists)

        let serato = [crate(1, "Crate", tracks: 12), crate(2, "Sub", parent: 1)]
        let parent = SidebarFolding().visibleNodes(serato, kind: .serato)[0]
        XCTAssertEqual(parent.count.value, 12)
        XCTAssertFalse(parent.count.isPlaylists)
    }

    /// Picking a quick slot opens the way to its playlist: the section, the
    /// source and each folder above it, and nothing else (Daniel,
    /// 2026-12-25).
    func testOpeningTheWayToAPlaylist() {
        var f = SidebarFolding()
        f.toggleSection("Imported Sources")
        f.toggleSource(.itunes)
        f.open(to: 4, in: tree, kind: .itunes)
        XCTAssertFalse(f.isSectionFolded("Imported Sources"))
        XCTAssertFalse(f.isSourceFolded(.itunes))
        XCTAssertEqual(
            f.visibleNodes(tree, kind: .itunes).map(\.crate.name),
            ["Albums", "Barry White", "Live", "Beach Boys Live", "Warm up"])

        let opened = f
        f.open(to: 4, in: tree, kind: .itunes)
        XCTAssertEqual(f, opened, "open already: nothing folds again")

        var folder = SidebarFolding()
        folder.open(to: 3, in: tree, kind: .itunes)
        XCTAssertEqual(
            folder.visibleNodes(tree, kind: .itunes).map(\.crate.name),
            ["Albums", "Barry White", "Live", "Warm up"], "a folder itself stays as it was")

        var none = SidebarFolding()
        none.open(to: 99, in: tree, kind: .itunes)
        XCTAssertEqual(none, SidebarFolding())
        // A tree that loops back on itself ends too.
        none.open(to: 1, in: [crate(1, "a", parent: 2), crate(2, "b", parent: 1)], kind: .itunes)
    }

    /// The buttons over the list point at their playlists by id, and Apple
    /// Music is read again at every launch: they opened the right list and
    /// left the tree where it was (Daniel, 2026-12-25).
    @MainActor
    func testAQuickSlotFindsItsPlaylistAfterARescan() async throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("dub-slots-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let song = folder.appendingPathComponent("song.mp3")
        try Data([0]).write(to: song)
        let xml = folder.appendingPathComponent("Library.xml")
        try """
            <?xml version="1.0" encoding="UTF-8"?>
            <plist version="1.0"><dict>
            <key>Tracks</key><dict><key>1</key><dict>
            <key>Track ID</key><integer>1</integer><key>Name</key><string>Song</string>
            <key>Location</key><string>\(song.absoluteString)</string></dict></dict>
            <key>Playlists</key><array>
            <dict><key>Name</key><string>Reggae</string><key>Playlist ID</key><integer>10</integer>
            <key>Playlist Persistent ID</key><string>AA</string><key>Folder</key><true/></dict>
            <dict><key>Name</key><string>Roots</string><key>Playlist ID</key><integer>11</integer>
            <key>Playlist Persistent ID</key><string>BB</string><key>Parent Persistent ID</key><string>AA</string>
            <key>Playlist Items</key><array><dict><key>Track ID</key><integer>1</integer></dict></array></dict>
            </array></dict></plist>
            """.write(to: xml, atomically: true, encoding: .utf8)
        // A second library's playlists come after the first one's, so the
        // first, read again, is numbered on from there.
        let other = folder.appendingPathComponent("rekordbox.xml")
        try """
            <?xml version="1.0" encoding="UTF-8"?>
            <DJ_PLAYLISTS Version="1.0.0"><COLLECTION Entries="1">
            <TRACK TrackID="1" Name="Song" Location="\(song.absoluteString)"/></COLLECTION>
            <PLAYLISTS><NODE Type="0" Name="ROOT" Count="1">
            <NODE Name="Set" Type="1" KeyType="0" Entries="1"><TRACK Key="1"/></NODE>
            </NODE></PLAYLISTS></DJ_PLAYLISTS>
            """.write(to: other, atomically: true, encoding: .utf8)

        let model = WaveformAppModel()
        try model.library.openAt(path: folder.appendingPathComponent("library.sqlite").path)
        model.libraryModel.libraryIsOpen = true
        await model.importExternalSource(.itunes, path: xml.path)
        await model.importExternalSource(.rekordbox, path: other.path)
        func roots() throws -> Int64 {
            try XCTUnwrap(model.library.listImportedCrates(source: "itunes").first { $0.name == "Roots" }).id
        }
        let first = try roots()
        try model.library.setFavoriteImportedCrate(slot: 0, importedCrateId: first)
        model.reloadFavoriteSlots()
        XCTAssertEqual(model.libraryModel.favoriteSlots.first?.resolvedId, first)

        await model.importExternalSource(.itunes, path: xml.path)
        let second = try roots()
        XCTAssertNotEqual(first, second, "a rescan that keeps its ids needs none of this")
        XCTAssertEqual(model.libraryModel.favoriteSlots.first?.resolvedId, second)
    }

    /// A playlist is found again by its place in the tree, not by its name
    /// alone; one that is gone, or never moved, is not on the list.
    func testPlaylistsAreFollowedToTheirNewIds() {
        let old = [ImportedSourceGroup(kind: .itunes, trackCount: 3, crates: tree)]
        let new = [
            ImportedSourceGroup(
                kind: .itunes, trackCount: 3,
                crates: [
                    crate(11, "Albums", tracks: 0),
                    crate(13, "Live", parent: 11, tracks: 0),
                    crate(14, "Beach Boys Live", parent: 13),
                    crate(15, "Warm up"),
                    crate(16, "Barry White"),
                ])
        ]
        XCTAssertEqual(
            SidebarFolding.renumbered(from: old, to: new), [1: 11, 3: 13, 4: 14, 5: 15])
        XCTAssertEqual(SidebarFolding.renumbered(from: old, to: old), [:])
        XCTAssertEqual(SidebarFolding.renumbered(from: old, to: []), [:])
    }

    /// A rescan re-imports the tree with new row ids; the folds are kept
    /// by name, so they survive it.
    func testAnOpenFolderSurvivesARescan() {
        var f = SidebarFolding()
        f.toggleFolder(.itunes, path: ["Albums"])
        let rescanned = tree.map { c in
            LibraryImportedCrate(
                id: c.id + 100, source: c.source, name: c.name,
                parentId: c.parentId.map { $0 + 100 }, trackCount: c.trackCount)
        }
        XCTAssertEqual(f.visibleNodes(rescanned, kind: .itunes).count, 4)
    }

    /// The same folder name in two sources is two folders.
    func testFoldsBelongToTheirSource() {
        var f = SidebarFolding()
        f.toggleFolder(.itunes, path: ["Albums"])
        XCTAssertTrue(f.isFolderOpen(.itunes, path: ["Albums"]))
        XCTAssertFalse(f.isFolderOpen(.traktor, path: ["Albums"]))
    }

    /// Sections and sources are open until folded, and every fold
    /// round-trips through the stored string.
    func testSectionsAndSourcesFoldAndPersist() {
        var f = SidebarFolding()
        XCTAssertFalse(f.isSectionFolded("Smart Crates"))
        XCTAssertFalse(f.isSourceFolded(.serato))
        f.toggleSection("Smart Crates")
        f.toggleSource(.serato)
        f.toggleFolder(.itunes, path: ["Albums", "Live"])

        let restored = SidebarFolding(raw: f.raw)
        XCTAssertEqual(restored, f)
        XCTAssertTrue(restored.isSectionFolded("Smart Crates"))
        XCTAssertTrue(restored.isSectionFolded("SMART CRATES"), "the heading's case does not matter")
        XCTAssertTrue(restored.isSourceFolded(.serato))
        XCTAssertTrue(restored.isFolderOpen(.itunes, path: ["Albums", "Live"]))

        f.toggleSection("Smart Crates")
        XCTAssertFalse(f.isSectionFolded("Smart Crates"))
        XCTAssertEqual(SidebarFolding(raw: "").raw, "")
    }
}
