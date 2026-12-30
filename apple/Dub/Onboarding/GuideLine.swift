//
//  GuideLine.swift
//  Dub
//

/// One of the up to three things a page of the welcome guide says under its
/// picture: how it stands, what it is, and what to do about it.
struct GuideLine: Equatable {
    enum Kind: Equatable {
        case good
        /// Something is wanted of the DJ.
        case ask
        /// Not there yet, and nothing wrong with that.
        case wait
    }

    enum Ask: Equatable {
        case allowInput
        case openMicrophoneSettings

        var title: String {
            switch self {
            case .allowInput: return "Allow…"
            case .openMicrophoneSettings: return "Open Settings…"
            }
        }
    }

    let kind: Kind
    let head: String
    let text: String
    var ask: Ask?
}
