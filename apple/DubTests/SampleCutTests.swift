import XCTest
@testable import Dub

/// The marked piece of a track, as a hand moves it.
@MainActor
final class SampleCutTests: XCTestCase {

    /// 120 BPM from half a second in: a beat every half second.
    private let beats = (0..<200).map { 0.5 + Double($0) * 0.5 }

    private func cut(
        playhead: Double = 10, isPlaying: Bool = false, loop: ClosedRange<Double>? = nil,
        beats: [Double]? = nil, duration: Double = 100
    ) -> SampleCut {
        var cut = SampleCut(
            durationSecs: duration, beats: beats ?? self.beats,
            playhead: playhead, isPlaying: isPlaying, loop: loop)
        cut.fit(width: 1000, scale: 2)
        return cut
    }

    // MARK: What it begins with

    func test_aStoppedTrackOffersTheBarFromThePlayhead() {
        let cut = cut(playhead: 10.13)
        XCTAssertEqual(cut.inSecs, 10.13, accuracy: 1e-9)
        XCTAssertEqual(cut.outSecs, 12.13, accuracy: 1e-9)
    }

    func test_aPlayingTrackOffersTheBarJustHeard() {
        let cut = cut(playhead: 10.13, isPlaying: true)
        XCTAssertEqual(cut.inSecs, 8, accuracy: 1e-9)
        XCTAssertEqual(cut.outSecs, 10, accuracy: 1e-9)
        XCTAssertEqual(cut.beatsText, "4 beats")
    }

    func test_aRunningLoopIsThePiece() {
        let cut = cut(playhead: 20.4, isPlaying: true, loop: 20...20.5)
        XCTAssertEqual([cut.inSecs, cut.outSecs], [20, 20.5])
        XCTAssertEqual(cut.beatsText, "1 beat")
    }

    func test_withoutBeatsItIsTwoSeconds() {
        let cut = cut(playhead: 3, beats: [])
        XCTAssertEqual([cut.inSecs, cut.outSecs], [3, 5])
        XCTAssertNil(cut.beatsText)
    }

    func test_itStaysInsideTheTrack() {
        XCTAssertEqual(cut(playhead: 99.5).outSecs, 100, accuracy: 1e-9)
        XCTAssertEqual(cut(playhead: 0.2, isPlaying: true).inSecs, 0, accuracy: 1e-9)
        let short = cut(playhead: 0, duration: 0.4)
        XCTAssertEqual(short.lengthSecs, 0.4, accuracy: 1e-9)
    }

    // MARK: What is on show

    func test_thePieceOpensInTheMiddleWithRoomBesideIt() {
        for loop in [20.0...20.1, 20.0...22.0, 20.0...40.0] {
            let cut = cut(loop: loop)
            XCTAssertEqual(cut.x(cut.inSecs) + cut.x(cut.outSecs), 1000, accuracy: 0.01)
            XCTAssertLessThanOrEqual(cut.x(cut.outSecs) - cut.x(cut.inSecs), 500)
        }
    }

    func test_theStripIsHeldAQuarterIntoThePicture() {
        let cut = cut()
        XCTAssertEqual(cut.x(cut.heldSecs), 250, accuracy: 0.01)
        XCTAssertEqual(cut.secs(atX: cut.x(12.34)), 12.34, accuracy: 1e-9)
    }

    func test_zoomingKeepsWhatIsUnderThePointer() {
        var cut = cut()
        let there = cut.secs(atX: 700)
        cut.zoom(in: true, aroundX: 700)
        XCTAssertEqual(cut.secs(atX: 700), there, accuracy: 1e-9)
        while cut.canZoomIn { cut.zoom(in: true) }
        let closest = cut
        cut.zoom(in: true)
        XCTAssertEqual(cut, closest)
    }

    func test_thePictureStopsNearTheEndsOfTheTrack() {
        var cut = cut()
        cut.pan(by: 1_000_000)
        XCTAssertEqual(cut.leftSecs, -cut.windowSecs / 4, accuracy: 1e-9)
        cut.pan(by: -1_000_000)
        XCTAssertEqual(cut.leftSecs + cut.windowSecs, 100 + cut.windowSecs / 4, accuracy: 1e-9)
    }

    func test_aHandToTheRightTakesThePictureAlong() {
        var cut = cut()
        let was = cut.x(cut.inSecs)
        cut.pan(by: 40)
        XCTAssertEqual(cut.x(cut.inSecs), was + 40, accuracy: 0.01)
    }

    func test_aWheelScrollsAlongTheStripToo() {
        XCTAssertEqual(ScrollOrPinchView.points(x: 12, y: 3, precise: true), 12)
        XCTAssertEqual(ScrollOrPinchView.points(x: 0, y: -1, precise: false), -24)
    }

    // MARK: Under a hand

    func test_anEdgeJumpsToABeatItComesNearAndOnlyThen() {
        var cut = cut()
        let near = SampleCut.magnetPoints * cut.secsPerPoint
        cut.move(.start, to: 9 + near * 0.9)
        XCTAssertEqual(cut.inSecs, 9, accuracy: 1e-9)
        cut.move(.start, to: 9 + near * 1.5)
        XCTAssertEqual(cut.inSecs, 9 + near * 1.5, accuracy: 1e-9)
    }

    func test_edgesNeverCross() {
        var cut = cut(loop: 20...21)
        cut.move(.start, to: 50)
        XCTAssertEqual(cut.lengthSecs, SampleCut.shortestSecs, accuracy: 1e-9)
        XCTAssertEqual(cut.outSecs, 21)
        cut.move(.end, to: 0)
        XCTAssertGreaterThan(cut.outSecs, cut.inSecs)
        cut.move(.end, to: 5000)
        XCTAssertEqual(cut.outSecs, 100)
    }

    func test_slidingKeepsTheLength() {
        var cut = cut(loop: 20.1...21.3)
        cut.slide(startTo: 30.02)
        XCTAssertEqual(cut.lengthSecs, 1.2, accuracy: 1e-9)
        cut.slide(startTo: -5)
        XCTAssertEqual([cut.inSecs, cut.outSecs][0], 0)
        cut.slide(startTo: 400)
        XCTAssertEqual(cut.outSecs, 100, accuracy: 1e-9)
        XCTAssertEqual(cut.lengthSecs, 1.2, accuracy: 1e-9)
    }

    func test_aNewPieceIsMarkedEitherWay() {
        var cut = cut()
        cut.mark(from: 14.2, to: 12.8)
        XCTAssertEqual([cut.inSecs, cut.outSecs], [12.8, 14.2])
    }

    func test_goingSomewhereElseTakesTheLengthAlong() {
        var cut = cut(loop: 20...21.5)
        cut.restart(at: 70.25)
        XCTAssertEqual([cut.inSecs, cut.outSecs], [70.25, 71.75])
        XCTAssertTrue((0...1000).contains(cut.x(cut.inSecs)), "and is on show there")
    }

    func test_onlyALengthThatLoopsIsCalledBeats() {
        XCTAssertEqual(cut(loop: 20...20.25).beatsText, "½ beat")
        XCTAssertEqual(cut(loop: 20...28).beatsText, "16 beats")
        XCTAssertNil(cut(loop: 20...21.2).beatsText)
    }

    // MARK: The cut in hand

    func test_whatWasKeptIsForgottenOnceThePieceMoves() {
        let cutter = SampleCutter()
        cutter.begin(cut(), cameFromSecs: 3)
        cutter.keptName = "Fi Gwan 1"
        cutter.change { $0.zoom(in: true) }
        XCTAssertNotNil(cutter.keptName, "looking closer changes nothing")
        cutter.change { $0.move(.end, to: 13.3) }
        XCTAssertNil(cutter.keptName)
        cutter.end()
        cutter.change { $0.move(.end, to: 14) }
        XCTAssertNil(cutter.cut)
    }
}
