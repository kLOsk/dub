//
//  DeckSignalCheck.swift
//  Dub
//

/// What arrives on one deck's input, as the welcome guide tells it. Pure, so
/// the rule is tested; the guide reads the engine ten times a second.
enum DeckSignalCheck: Equatable {
    /// The input isn't open — no permission, or the routing has no pair.
    case notOpen
    /// The pair is silent.
    case nothing
    /// Far too loud, its tops cut off: a line source on a PHONO input.
    case tooLoud
    /// Something arrives that is neither timecode nor music yet.
    case signal
    /// A record is playing, not a control record.
    case music
    /// Timecode arrives: the wiring is right.
    case timecode
    /// Timecode arrives and the deck is locked to it.
    case locked

    static func of(hasInput: Bool, rms: Float, sourceClass: UInt8, lockState: UInt8) -> Self {
        guard hasInput else { return .notOpen }
        guard InputSignal.segments(rms: rms) > 0 else { return .nothing }
        guard !SignalStatus.isTooLoud(rms) else { return .tooLoud }
        if lockState == 1 { return .locked }
        switch sourceClass {
        case 1: return .timecode
        case 2: return .music
        default: return .signal
        }
    }

    /// The wiring is proven.
    var isGood: Bool { self == .timecode || self == .locked }

    /// The needle is on a record that turns.
    var isDown: Bool { self != .notOpen && self != .nothing }
}
