//
//  TuneCrossing.swift
//  Dub
//
//  What goes along when a tune is put on the other deck, beyond the track
//  itself: its loop, and the key lock it plays with. A Quick Scratch lends the
//  tune until the pad is pressed again, an instant double leaves a copy there. The
//  engine moves both with the sound; this moves what the decks show.
//

import Foundation

/// The key lock of a deck that has taken in another one's tune for the length
/// of a Quick Scratch.
struct LentKeyLock: Equatable {
    /// The deck's own, for when the tune has left.
    let own: KeyLockSelection
    /// What the tune came with.
    let carried: KeyLockSelection

    /// What goes home with the tune, the deck's button being at `now`: a
    /// change made while it was here was made for it.
    func goesHome(now: KeyLockSelection) -> KeyLockSelection? {
        now == carried ? nil : now
    }
}

extension DeckState {
    /// How long the engine may take to say that a loop is on.
    static let loopDueSecs: TimeInterval = 0.15

    /// Whether a loop was asked for that the engine has not reported yet.
    func loopIsDue(at now: TimeInterval) -> Bool {
        loopActive && now - loopAskedAt < Self.loopDueSecs
    }

    /// The loop `other` is in, and how this deck shows it.
    mutating func adoptLoop(
        from other: DeckState, at now: TimeInterval = ProcessInfo.processInfo.systemUptime
    ) {
        loopActive = other.loopActive
        loopInSecs = other.loopInSecs
        loopOutSecs = other.loopOutSecs
        activeLoopBars = other.activeLoopBars
        activeLoopBeats = other.activeLoopBeats
        loopBeats = other.loopBeats
        pendingLoopInSecs = other.pendingLoopInSecs
        loopAskedAt = now
    }
}

extension WaveformAppModel {
    /// The tune on `side` has gone over to `host`.
    func keyLockGoesOver(from side: DeckSide, to host: DeckSide) {
        let carried = keyLockSelection(side)
        // Of a deck that already had a tune in, the own one is the first.
        let own = lentKeyLocks[host]?.own ?? keyLockSelection(host)
        lentKeyLocks[host] = LentKeyLock(own: own, carried: carried)
        setKeyLockSelection(side: host, carried, keep: false)
    }

    /// And is back on `side`.
    func keyLockComesBack(from host: DeckSide, to side: DeckSide) {
        guard let lent = lentKeyLocks.removeValue(forKey: host) else { return }
        if let changed = lent.goesHome(now: keyLockSelection(host)) {
            setKeyLockSelection(side: side, changed)
        }
        setKeyLockSelection(side: host, lent.own, keep: false)
    }

    /// A copy of the tune on `side` has been put on `other`, to stay.
    func keyLockIsCopied(from side: DeckSide, to other: DeckSide) {
        let copied = keyLockSelection(side)
        let own = ownKeyLock(other) ?? keyLockSelection(other)
        lentKeyLocks[other] = nil
        keyLocksUnderCopies[other] = own
        setKeyLockSelection(side: other, copied, keep: false)
    }

    /// The tune that came in on `side` is gone: another one is on, or none.
    func giveBackKeyLock(_ side: DeckSide) {
        guard let own = ownKeyLock(side) else { return }
        lentKeyLocks[side] = nil
        keyLocksUnderCopies[side] = nil
        setKeyLockSelection(side: side, own, keep: false)
    }

    /// The deck's own key lock, if it plays with another deck's. A scratch
    /// may have come in over a copy.
    private func ownKeyLock(_ side: DeckSide) -> KeyLockSelection? {
        keyLocksUnderCopies[side] ?? lentKeyLocks[side]?.own
    }
}
