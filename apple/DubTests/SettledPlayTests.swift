import XCTest
@testable import Dub

final class SettledPlayTests: XCTestCase {
    func testADeckThatFlickersNeverCountsAsStarted() {
        var deck = SettledPlay()
        var t = 0.0
        for i in 0..<200 {
            t += 0.05
            XCTAssertFalse(deck.update(playing: i % 3 != 0, at: t))
            XCTAssertFalse(deck.isPlaying)
        }
    }

    func testADeckThatKeepsPlayingStartsOnceAfterTheHold() {
        var deck = SettledPlay()
        var starts = 0
        var t = 0.0
        while t < 3 {
            if deck.update(playing: true, at: t) { starts += 1 }
            if t < SettledPlay.startSecs - 0.01 { XCTAssertFalse(deck.isPlaying) }
            t += 1.0 / 60.0
        }
        XCTAssertEqual(starts, 1)
        XCTAssertTrue(deck.isPlaying)
    }

    /// Ten seconds of scratching: the record stands for up to a second at a
    /// time. Then it is really held.
    func testAScratchDoesNotStopAPlayingDeck() {
        var deck = SettledPlay()
        deck.force(true)
        for i in 0..<100 {
            XCTAssertFalse(deck.update(playing: i % 11 == 0, at: Double(i) * 0.1), "it never started anew")
            XCTAssertTrue(deck.isPlaying)
        }
        deck.update(playing: true, at: 10)
        deck.update(playing: false, at: 10.1)
        deck.update(playing: false, at: 10 + SettledPlay.stopSecs)
        XCTAssertTrue(deck.isPlaying)
        deck.update(playing: false, at: 10.2 + SettledPlay.stopSecs)
        XCTAssertFalse(deck.isPlaying)
    }

    func testAStartFromDubCountsAtOnce() {
        var deck = SettledPlay()
        deck.force(true)
        XCTAssertTrue(deck.isPlaying)
        XCTAssertFalse(deck.update(playing: true, at: 0))
    }
}

final class MasterRuleTests: XCTestCase {
    private func after(_ steps: (MasterRule.Part, MasterRule.Part)...) -> MasterRule {
        var rule = MasterRule()
        for (a, b) in steps { rule.update(a: a, b: b) }
        return rule
    }

    /// Daniel, 2026-12-28: the running deck keeps it, so a siren does not go
    /// out on the channel that is only in the headphones.
    func testTheRunningDeckKeepsItWhenAnotherStarts() {
        XCTAssertEqual(after((.plays, .stands), (.plays, .plays)).deck, .a)
        XCTAssertEqual(after((.stands, .plays), (.plays, .plays)).deck, .b)
        XCTAssertEqual(after((.plays, .plays), (.stands, .plays), (.plays, .plays)).deck, .b, "and does not give it back")
    }

    func testItStaysWhenNothingPlays() {
        XCTAssertEqual(MasterRule().deck, .a)
        XCTAssertEqual(after((.stands, .plays), (.stands, .stands)).deck, .b)
    }

    /// Echoed out, a deck hands it over while its record still turns, to one
    /// that runs or to the next one dropped.
    func testAnEchoOutHandsItOver() {
        XCTAssertEqual(after((.plays, .plays), (.leaves, .plays)).deck, .b)
        let first = after((.plays, .stands), (.leaves, .stands))
        XCTAssertEqual(first.deck, .a, "nobody to have it")
        XCTAssertEqual(after((.plays, .stands), (.leaves, .stands), (.leaves, .plays)).deck, .b)
    }

    func testAnEchoThrownAndTakenOffAgainGivesItBack() {
        var rule = after((.plays, .plays), (.leaves, .plays))
        rule.comesBack(.a)
        rule.update(a: .plays, b: .plays)
        XCTAssertEqual(rule.deck, .a)

        // Not with another tune on the deck, nor once the record has stopped.
        rule = after((.plays, .plays), (.leaves, .plays))
        rule.isGone(.a)
        rule.comesBack(.a)
        XCTAssertEqual(rule.deck, .b)
        rule = after((.plays, .plays), (.leaves, .plays), (.stands, .plays), (.leaves, .plays))
        rule.comesBack(.a)
        XCTAssertEqual(rule.deck, .b)
        // Nor for a deck that never had it.
        rule = after((.stands, .plays), (.plays, .plays), (.leaves, .plays))
        rule.comesBack(.a)
        XCTAssertEqual(rule.deck, .b)
    }

    func testAThrowIsTwoBarsLong() {
        let echo = WaveformAppModel.EchoTempo(thrownAt: 120, now: 120, since: 10)
        XCTAssertTrue(echo.isThrow(at: 13.9))
        XCTAssertFalse(echo.isThrow(at: 14.1))
    }
}

final class EchoOutTempoTests: XCTestCase {
    /// The old tune echoed out under the new one keeps the new one's time.
    func testTheOtherDecksTimeComesFirst() {
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: 92, other: 96, tapped: nil), 96)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: 92, other: nil, tapped: 100), 92)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: nil, other: 96, tapped: 100), 96)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: nil, other: nil, tapped: 100), 100)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: nil, other: 0, tapped: nil), 120)
    }

    /// Dubstep out under reggae and back: half time and double time are in
    /// time, and an echo of twice the length would be a swoop.
    func testHalfAndDoubleTimeAreInTime() {
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: 140, other: 72, tapped: nil), 144)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: 70, other: 140, tapped: nil), 70)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: 90, other: 110, tapped: nil), 110)
    }
}
