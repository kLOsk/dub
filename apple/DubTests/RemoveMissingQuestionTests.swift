import DubCore
import XCTest

@testable import Dub

/// "Remove missing" with a drive unplugged took every track on it, cues and
/// all (review 2026-12-23, item 9).
final class RemoveMissingQuestionTests: XCTestCase {

    private func ask(gone: Int, unplugged: Int, _ drives: String...) -> RemoveMissingQuestion? {
        RemoveMissingQuestion(LibraryMissingSplit(
            gone: (0..<gone).map { "g\($0)" }, unplugged: (0..<unplugged).map { "u\($0)" },
            drives: drives))
    }

    func testNothingMissingAsksNothing() {
        XCTAssertNil(ask(gone: 0, unplugged: 0))
    }

    func testDeletedFilesGoAndTheDriveStays() throws {
        let q = try XCTUnwrap(ask(gone: 3, unplugged: 214, "Touring SSD"))
        XCTAssertFalse(q.unplugged)
        XCTAssertEqual(q.title, "Remove 3 missing tracks from the library?")
        XCTAssertTrue(
            q.detail.hasSuffix("214 more are on “Touring SSD”, which is not plugged in, and stay."),
            q.detail)
        XCTAssertFalse(try XCTUnwrap(ask(gone: 1, unplugged: 0)).detail.contains("plugged"))
    }

    func testAnUnpluggedDriveIsNamedFirst() throws {
        let one = try XCTUnwrap(ask(gone: 0, unplugged: 1, "Touring SSD"))
        XCTAssertTrue(one.unplugged)
        XCTAssertEqual(one.title, "“Touring SSD” is not plugged in")
        let two = try XCTUnwrap(ask(gone: 0, unplugged: 9, "A", "B"))
        XCTAssertEqual(two.title, "“A” and “B” are not plugged in")
        XCTAssertEqual(try XCTUnwrap(ask(gone: 0, unplugged: 2, "")).title, "The drive is not plugged in")
    }
}
