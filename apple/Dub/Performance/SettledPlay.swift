import Foundation

/// Whether a deck counts as playing when the master is chosen: its
/// play state, once it has stayed put for a while.
///
/// A timecode deck "plays" whenever the decoder locks: a cartridge with
/// one channel making poor contact locks and drops many times a second
/// (rig, 2026-11-22), and a scratch stops the record at every turn of the
/// hand. Neither starts or stops a deck. A deck the DJ starts or stops
/// from Dub is taken at its word (`force`).
struct SettledPlay: Equatable {
    static let startSecs: TimeInterval = 0.2
    /// Longer than a record is held in a scratch. Traktor hands the master
    /// over at the first one, and the next siren would go out on the
    /// channel that is only in the headphones (Daniel, 2026-12-28).
    static let stopSecs: TimeInterval = 2

    private(set) var isPlaying = false
    private var changeSeenAt: TimeInterval?

    /// Feed the deck's raw state. True at the moment it settles into
    /// playing.
    @discardableResult
    mutating func update(playing: Bool, at now: TimeInterval) -> Bool {
        guard playing != isPlaying else {
            changeSeenAt = nil
            return false
        }
        guard let since = changeSeenAt else {
            changeSeenAt = now
            return false
        }
        guard now - since >= (playing ? Self.startSecs : Self.stopSecs) else { return false }
        isPlaying = playing
        changeSeenAt = nil
        return playing
    }

    mutating func force(_ playing: Bool) {
        isPlaying = playing
        changeSeenAt = nil
    }
}

/// Which of the two decks is the master (PRD §6.1.4): the one that runs,
/// until it stops or is echoed out. A second deck starting beside it, a
/// push, the pitch fader and a scratch change nothing.
struct MasterRule: Equatable {
    enum Part: Int, Comparable {
        case stands
        /// It runs, and its tune is off the air: echoed out, or parked
        /// under a Quick Scratch sample.
        case leaves
        case plays

        static func < (a: Part, b: Part) -> Bool { a.rawValue < b.rawValue }
    }

    private(set) var deck: DeckSide = .a
    /// The deck that lost it by leaving. An echo thrown for two beats and
    /// taken off again is not a change of record.
    private var lentBy: DeckSide?

    mutating func update(a: Part, b: Part) {
        if let lentBy, (lentBy == .a ? a : b) == .stands { self.lentBy = nil }
        let (own, other) = deck == .a ? (a, b) : (b, a)
        guard other > own else { return }
        lentBy = own == .leaves ? deck : nil
        deck = deck == .a ? .b : .a
    }

    /// The DJ has brought the same tune back on `side`.
    mutating func comesBack(_ side: DeckSide) {
        if lentBy == side { deck = side }
        lentBy = nil
    }

    /// The tune that left `side` is not coming back.
    mutating func isGone(_ side: DeckSide) {
        if lentBy == side { lentBy = nil }
    }
}
