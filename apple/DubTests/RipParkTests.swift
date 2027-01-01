import XCTest

import DubCore

@testable import Dub

/// "when i clicked on prep and went back to rec all recordings were gone"
/// (Daniel, 2026-12-31): the side was on disk, and REC armed an empty
/// recording where it had been.
@MainActor
final class RipParkTests: XCTestCase {

    private var folder = URL(fileURLWithPath: "/")

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("dub-park-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: folder)
    }

    /// A stopped side of twelve seconds with one split, as a recording
    /// leaves it.
    private func side(_ name: String) throws -> RipRecoverable {
        let dir = folder.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let rate: UInt32 = 8_000
        let frames = rate * 12
        var wav = Data("RIFF".utf8)
        func put<T: FixedWidthInteger>(_ v: T) { withUnsafeBytes(of: v.littleEndian) { wav.append(contentsOf: $0) } }
        let bytes = frames * 8
        put(UInt32(36 + bytes))
        wav.append(Data("WAVEfmt ".utf8))
        put(UInt32(16))
        put(UInt16(3))
        put(UInt16(2))
        put(rate)
        put(rate * 8)
        put(UInt16(8))
        put(UInt16(32))
        wav.append(Data("data".utf8))
        put(bytes)
        wav.append(Data(count: Int(bytes)))
        let track = #"{"meta": {}, "encoded_file": null, "library_uuid": null}"#
        try wav.write(to: dir.appendingPathComponent("side.raw.wav"))
        try Data("""
            {"version": 1, "sample_rate": \(rate), "channels": 2, "recorded_frames": \(frames),
             "boundaries_frames": [\(rate * 6)], "tracks": [\(track), \(track)], "side_archive": null}
            """.utf8).write(to: dir.appendingPathComponent("rip.json"))
        return RipRecoverable(sessionDir: dir.path, recordedSecs: 12, wasInterrupted: false)
    }

    func testRecGoesBackToTheSideThatWasLeft() throws {
        let model = WaveformAppModel()
        let taken = try side("one")
        model.resumeRip(taken)
        XCTAssertEqual(model.ripPhase, .review)
        XCTAssertEqual(model.ripSegments.count, 2)
        model.setRipSegmentMetadata(
            index: 0, title: "Checkmate", artist: "Cypress Hill", album: nil, genre: nil, year: nil)
        let found = RipRecognitionUi(finished: true, named: 2, total: 2)
        model.ripRecognition = found

        model.parkRip()
        XCTAssertEqual(model.ripPhase, .none)
        XCTAssertNil(model.ripSession)

        XCTAssertTrue(model.returnToParkedRip())
        XCTAssertEqual(model.ripPhase, .review)
        XCTAssertEqual(model.ripSession?.sessionDir(), taken.sessionDir)
        XCTAssertEqual(model.ripSegments.map(\.title), ["Checkmate", nil])
        XCTAssertEqual(model.ripRecognition, found, "what Identify found is still there")
        XCTAssertNil(model.ripParked)
        model.stopRipPolling()
    }

    /// Its folder gone: REC records.
    func testThereIsNothingToGoBackToOnceItIsGone() throws {
        let model = WaveformAppModel()
        XCTAssertFalse(model.returnToParkedRip())

        let first = try side("one")
        model.resumeRip(first)
        model.parkRip()
        try FileManager.default.removeItem(atPath: first.sessionDir)
        XCTAssertFalse(model.returnToParkedRip())
        XCTAssertEqual(model.ripPhase, .none)
        XCTAssertNil(model.ripParked)
    }

    /// After a restart nothing is parked, and the side is on disk all the
    /// same: "whcih crate is the old recoridng in i dont find it?" (Daniel,
    /// 2026-12-31). REC offers the latest, and says how many wait behind it.
    func testRecOffersASideFromBeforeTheRestart() throws {
        let model = WaveformAppModel()
        XCTAssertNil(model.ripUnfinished)
        XCTAssertFalse(model.returnToUnfinishedRip())

        let (latest, before) = (try side("two"), try side("one"))
        model.ripRecoverable = [latest, before]
        XCTAssertEqual(model.ripUnfinished, RipUnfinished(recordedSecs: 12, others: 1))
        XCTAssertNil(model.surfaceDisabled[.record], "REC is the way to it, interface or not")

        XCTAssertTrue(model.returnToUnfinishedRip())
        XCTAssertEqual(model.ripPhase, .review)
        XCTAssertEqual(model.ripSession?.sessionDir(), latest.sessionDir)
        model.stopRipPolling()
    }

    /// Another side opened is not swapped for the parked one.
    func testTheOfferOpensTheSideItNames() throws {
        let model = WaveformAppModel()
        let (first, second) = (try side("one"), try side("two"))
        model.resumeRip(first)
        model.parkRip()
        model.resumeRip(second)
        XCTAssertEqual(model.ripSession?.sessionDir(), second.sessionDir)
        model.stopRipPolling()
    }
}
