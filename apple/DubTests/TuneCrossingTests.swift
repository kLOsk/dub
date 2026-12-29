//
//  TuneCrossingTests.swift
//  DubTests
//
//  A Quick Scratch puts the running tune on the other deck. What goes along,
//  and what is each deck's own again afterwards.
//

import XCTest

@testable import Dub

final class TuneCrossingTests: XCTestCase {

    func test_aKeyLockSwitchedOnTheOtherDeck_goesHomeWithTheTune() {
        let lent = LentKeyLock(own: .resampler, carried: .ours)
        XCTAssertNil(lent.goesHome(now: .ours), "nothing was switched")
        XCTAssertEqual(lent.goesHome(now: .resampler), .resampler)
    }

    /// What a deck has when nothing of the other's is on it is what is kept.
    @MainActor
    private func model(a: KeyLockSelection, b: KeyLockSelection) throws -> (WaveformAppModel, UserDefaults) {
        let name = "TuneCrossingTests"
        let store = try XCTUnwrap(UserDefaults(suiteName: name))
        store.removePersistentDomain(forName: name)
        addTeardownBlock { store.removePersistentDomain(forName: name) }
        let model = WaveformAppModel()
        model.keyLockStore = store
        model.setKeyLockSelection(side: .a, a, keep: false)
        model.setKeyLockSelection(side: .b, b, keep: false)
        return (model, store)
    }

    @MainActor
    func test_theOtherDeckHasItsOwnKeyLockBack() throws {
        let (model, store) = try model(a: .ours, b: .resampler)
        model.keyLockGoesOver(from: .a, to: .b)
        XCTAssertEqual(model.keyLockSelection(.b), .ours)
        XCTAssertTrue(model.state(for: .b).keyLockOn)
        model.keyLockComesBack(from: .b, to: .a)
        XCTAssertEqual(model.keyLockSelection(.a), .ours)
        XCTAssertEqual(model.keyLockSelection(.b), .resampler)
        XCTAssertFalse(model.state(for: .b).keyLockOn)
        XCTAssertNil(store.object(forKey: "dub.keyLock.a"), "nothing was switched")

        // Switched on deck B for the tune, it is deck A's that is switched.
        model.keyLockGoesOver(from: .a, to: .b)
        model.toggleKeyLock(side: .b)
        XCTAssertNil(store.object(forKey: "dub.keyLock.b"))
        model.keyLockComesBack(from: .b, to: .a)
        XCTAssertEqual(model.keyLockSelection(.a), .resampler)
        XCTAssertEqual(store.object(forKey: "dub.keyLock.a") as? Bool, false)
        XCTAssertNil(store.object(forKey: "dub.keyLock.b"))
    }

    @MainActor
    func test_anInstantDoubleHasTheFirstDecksKeyLock_untilTheNextTrack() throws {
        let (model, store) = try model(a: .ours, b: .resampler)
        // Back and forth, as in juggling.
        model.keyLockIsCopied(from: .a, to: .b)
        model.keyLockIsCopied(from: .b, to: .a)
        model.keyLockIsCopied(from: .a, to: .b)
        XCTAssertTrue(model.state(for: .b).keyLockOn)
        // A scratch that comes in over the copy leaves it as it was.
        model.setKeyLockSelection(side: .a, .resampler, keep: false)
        model.keyLockGoesOver(from: .a, to: .b)
        XCTAssertFalse(model.state(for: .b).keyLockOn)
        model.keyLockComesBack(from: .b, to: .a)
        XCTAssertTrue(model.state(for: .b).keyLockOn, "the copy's")
        model.giveBackKeyLock(.b)
        XCTAssertFalse(model.state(for: .b).keyLockOn, "the next track")
        XCTAssertNil(store.object(forKey: "dub.keyLock.b"))
    }

    /// The copy stays, so what the DJ switches under it is the deck's.
    @MainActor
    func test_aKeyLockSwitchedUnderADouble_isTheDecksOwn() throws {
        let (model, store) = try model(a: .resampler, b: .resampler)
        model.keyLockIsCopied(from: .a, to: .b)
        model.toggleKeyLock(side: .b)
        XCTAssertEqual(store.object(forKey: "dub.keyLock.b") as? Bool, true)
        model.giveBackKeyLock(.b)
        XCTAssertTrue(model.state(for: .b).keyLockOn)
    }

    func test_theDeckSaysWhetherTheTunePlaysOnTheOtherOne() {
        var badge = ScratchBadge(parkedTitle: "Speaker Box", parkedSecs: 29, playingOn: .b)
        XCTAssertEqual(badge.place, "Speaker Box plays on B")
        badge.stands = true
        XCTAssertEqual(badge.place, "Speaker Box waits on B")
        badge.playingOn = nil
        XCTAssertNil(badge.place)
    }

    func test_theLoopIsShownWhereTheTuneIs() {
        var a = DeckState()
        a.loopActive = true
        a.loopInSecs = 8
        a.loopOutSecs = 10
        a.activeLoopBeats = 2
        a.loopBeats = 2
        var b = DeckState()
        b.adoptLoop(from: a, at: 100)
        XCTAssertEqual([b.loopInSecs, b.loopOutSecs, b.loopBeats], [8, 10, 2])
        XCTAssertEqual(b.activeLoopBeats, 2, "the lit length")
        // The engine has it a block later, and is believed after that.
        XCTAssertTrue(b.loopIsDue(at: 100.03))
        XCTAssertFalse(b.loopIsDue(at: 100.2))
        b.adoptLoop(from: DeckState(), at: 200)
        XCTAssertFalse(b.loopIsDue(at: 200.01), "nothing to wait for")
    }
}
