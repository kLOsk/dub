import DubCore
import XCTest

@testable import Dub

/// The last digit of the live BPM and PITCH: still on a still deck, quick
/// under the hand, and never left on the wrong tenth.
final class SteadyTenthsTests: XCTestCase {

    /// A tempo resting on the rounding edge kept turning the digit over.
    func testATremorAtTheRoundingEdgeHoldsTheDigit() {
        let digits = SteadyTenths()
        var changes = 0
        var last = digits.tenths(127.951)
        for read in 0..<600 {
            let next = digits.tenths(127.95 + (read % 2 == 0 ? 0.004 : -0.004))
            if next != last { changes += 1 }
            last = next
        }
        XCTAssertEqual(changes, 0)
    }

    /// A move of a tenth is on the digit the first time it is read.
    func testAMoveIsShownOnTheNextRead() {
        let digits = SteadyTenths()
        XCTAssertEqual(digits.tenths(128.0), 128.0, accuracy: 1e-9)
        XCTAssertEqual(digits.tenths(128.1), 128.1, accuracy: 1e-9)
        XCTAssertEqual(digits.tenths(127.4), 127.4, accuracy: 1e-9)
        XCTAssertEqual(digits.tenths(-0.3), -0.3, accuracy: 1e-9)
    }

    /// Down from +0.1 to a true zero with a whisker left on it: held for
    /// the tremor's sake at first, and zero within two seconds.
    func testARestingValueEndsOnItsNearestTenth() {
        let digits = SteadyTenths()
        XCTAssertEqual(digits.tenths(0.1), 0.1, accuracy: 1e-9)
        var reads = 0
        while digits.tenths(0.03) != 0, reads < 100 { reads += 1 }
        XCTAssertLessThan(reads, SteadyTenths.settleReads)
    }

    /// A fader's own tempo is shown as it is: no hold, and no minus zero.
    func testAKnownTempoIsNotHeldBack() {
        XCTAssertEqual(SteadyTenths.nearest(127.951), 128.0, accuracy: 1e-9)
        XCTAssertEqual(SteadyTenths.nearest(127.949), 127.9, accuracy: 1e-9)
        XCTAssertEqual(PitchText.signed(SteadyTenths.nearest(-0.03)), PitchText.signed(0))
    }

    /// The header's own reading of a deck that stands, off a turntable and
    /// off a fader.
    @MainActor
    func testAStandingDeckShowsTheFadersTempoOnly() {
        let live = DeckTempoLive(engine: DubEngine(), deckIdx: 0)
        XCTAssertNil(live.pitch(fromFader: false))
        XCTAssertNotNil(live.pitch(fromFader: true))
    }

    /// Another track's tempo is not measured against the last one's.
    func testForgettingStartsAfresh() {
        let digits = SteadyTenths()
        _ = digits.tenths(127.9)
        digits.forget()
        XCTAssertEqual(digits.tenths(127.96), 128.0, accuracy: 1e-9)
    }
}

/// The banner for an interface whose rate another app changed.
final class InterfaceRateMessageTests: XCTestCase {
    func testItNamesBothRatesAndTheCure() {
        XCTAssertEqual(
            WaveformAppModel.interfaceRateMessage(openedHz: 48_000, nowHz: 44_100),
            "Another app changed the interface from 48 kHz to 44.1 kHz. "
                + "Set it back to 48 kHz in Audio MIDI Setup.")
    }
}
