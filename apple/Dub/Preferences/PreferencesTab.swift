//
//  PreferencesTab.swift
//  Dub
//

/// The pages, in sidebar order: what is played through first, what the DJ
/// plays with last.
enum PreferencesTab: String, CaseIterable, Identifiable {
    case audio
    case decks
    case fx
    case library
    case browsing
    case recording
    case keys
    case beta
    case alpha

    var id: String { rawValue }

    var title: String {
        switch self {
        case .audio: return "Audio"
        case .decks: return "Decks"
        case .fx: return "FX"
        case .library: return "Library"
        case .browsing: return "Browsing"
        case .recording: return "Recording"
        case .keys: return "Keys"
        case .beta: return "Beta"
        case .alpha: return "Alpha"
        }
    }

    /// One line under the page's title: what the page decides.
    var intro: String {
        switch self {
        case .audio: return "Where each deck comes in and goes out. Dub sets this up from the interface you plug in."
        case .decks: return "What a deck shows, and what it does when a track lands on it."
        case .fx: return "The dub instruments on the surface."
        case .library: return "The DJ apps Dub reads into your one collection, and the copies it keeps of it."
        case .browsing: return "How the library looks, and what Dub offers you to play next."
        case .recording: return "Recording records into the library, and naming what you ripped."
        case .keys: return "What each key plays, and each button of a MIDI controller. Click a cap to change it."
        case .beta: return "Finished and measured, but not yet played on many rigs. Each switch says how to set it up."
        case .alpha: return "Features that work but aren't finished. They will change; leave them off at a gig."
        }
    }
}
