//
//  GuideStep.swift
//  Dub
//

/// The four steps of the welcome guide, the same for every rig: what is
/// plugged in changes what the first one shows, not how many there are.
enum GuideStep: Int, CaseIterable {
    case rig, music, keys, play

    var name: String {
        switch self {
        case .rig: return "Rig"
        case .music: return "Music"
        case .keys: return "Keys"
        case .play: return "Play"
        }
    }

    var next: GuideStep? { GuideStep(rawValue: rawValue + 1) }
    var back: GuideStep? { GuideStep(rawValue: rawValue - 1) }
}
