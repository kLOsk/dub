//
//  GuidePhase.swift
//  Dub
//

/// What the welcome guide's first step has to say about MWM Phase, in one line
/// under the decks.
enum GuidePhase: Equatable {
    /// Nothing is recognised yet, and a DJ with one has two switches to set
    /// that nobody with a needle has.
    case maybe
    /// Phase Manager sends Traktor's signal, in which the sticker drifted.
    case traktorMode

    var words: String {
        switch self {
        case .maybe:
            return "Playing with MWM Phase? Set the interface's inputs to LINE, and Phase Manager to Serato."
        case .traktorMode:
            return "Phase Manager is set to Traktor. Set it to Serato there, then let Dub listen again."
        }
    }

    var button: String? {
        switch self {
        case .maybe: return nil
        case .traktorMode: return "Listen again"
        }
    }
}
