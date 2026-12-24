import AppKit
import XCTest

@testable import Dub

/// A track dragged off a library row and let go over the library again was
/// imported: the row drags as its file's URL, and the library takes files
/// (Daniel, 2026-12-23).
final class LibraryDropTests: XCTestCase {

    private func pasteboard(_ write: (NSPasteboardItem) -> Void) -> NSPasteboard {
        let board = NSPasteboard.withUniqueName()
        let item = NSPasteboardItem()
        item.setString("file:///Music/tune.mp3", forType: .fileURL)
        write(item)
        board.clearContents()
        board.writeObjects([item])
        addTeardownBlock { board.releaseGlobally() }
        return board
    }

    func testAFileFromFinderIsImported() {
        let board = pasteboard { _ in }
        XCTAssertEqual(LibraryDrop.of(board, manualOrder: false), .importFiles)
        XCTAssertEqual(LibraryDrop.of(board, manualOrder: true), .importFiles)
    }

    func testALibraryRowLetGoOverTheLibraryDoesNothing() {
        let board = pasteboard { $0.setString("t1", forType: LibraryDrop.rowType) }
        XCTAssertEqual(LibraryDrop.of(board, manualOrder: false), .nothing)
        XCTAssertEqual(LibraryDrop.of(board, manualOrder: true), .nothing)
    }

    /// In a crate's own order, a row let go past the last one goes there;
    /// let go over the sidebar it stays where it was.
    func testACrateRowPastTheLastOneMovesToTheEnd() {
        let board = pasteboard {
            $0.setString("t1", forType: LibraryDrop.rowType)
            $0.setData(LibraryCrateReorder.payload(ids: ["t1", "t2"]), forType: LibraryCrateReorder.pasteboardType)
        }
        XCTAssertEqual(LibraryDrop.of(board, manualOrder: true), .moveToEnd(["t1", "t2"]))
        XCTAssertEqual(LibraryDrop.of(board, manualOrder: false), .nothing)
    }
}
