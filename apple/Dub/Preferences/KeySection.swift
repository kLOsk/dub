//
//  KeySection.swift
//  Dub
//

/// The sections of Preferences ▸ Keys: what a key is for, the way the decks
/// and the rack are laid out, so a list of sixty is read a part at a time.
enum KeySection: CaseIterable {
    case library, loading, cues, tempo, scratch, samples, siren, dubFx

    var title: String {
        switch self {
        case .library: return "Library"
        case .loading: return "Loading"
        case .cues: return "Hot cues"
        case .tempo: return "Tempo, loops and echo"
        case .scratch: return "Quick Scratch"
        case .samples: return "Samples"
        case .siren: return "Dub siren"
        case .dubFx: return "DUB FX"
        }
    }

    /// The lines of this section, of the actions there are to show. An action
    /// of one deck brings the other deck's along, whether that has a key or not.
    func lines(of actions: [DubAction]) -> [KeyLine] {
        var seen = Set<KeyLine>()
        return actions
            .filter { $0.keyPlace.section == self }
            .sorted { $0.keyPlace.rank < $1.keyPlace.rank }
            .map(KeyLine.init(of:))
            .filter { seen.insert($0).inserted }
    }
}

extension DubAction {
    /// Its section and how far down in it.
    var keyPlace: (section: KeySection, rank: Int) {
        switch self {
        case .focusSearch: return (.library, 0)
        case .browse(let next): return (.library, next ? 1 : 2)
        case .sidebar(let next): return (.library, next ? 3 : 4)
        case .folder(let open): return (.library, open ? 5 : 6)
        case .openPreferences: return (.library, 7)
        case .loadSelection: return (.loading, 0)
        case .loadInto: return (.loading, 1)
        case .instantDouble: return (.loading, 2)
        case .toStart: return (.loading, 3)
        case .deckCue(_, let i): return (.cues, i)
        case .hotCue(let i): return (.cues, 100 + i)
        case .tapTempo: return (.tempo, 0)
        case .keyLock: return (.tempo, 1)
        case .loopToggle: return (.tempo, 2)
        case .loopScale(_, let double): return (.tempo, double ? 4 : 3)
        case .echoOut: return (.tempo, 5)
        case .loopSize(_, let i): return (.tempo, 100 + i)
        case .quickScratch(_, let i): return (.scratch, i)
        case .sampler(let i): return (.samples, i)
        case .sirenPreset(let i): return (.siren, i)
        case .knob(.sirenDub): return (.siren, 100)
        case .fxChange: return (.dubFx, 0)
        case .fxSource: return (.dubFx, 1)
        case .fxTap: return (.dubFx, 2)
        case .fxToggle(let i): return (.dubFx, 10 + i)
        case .fxBin(let up): return (.dubFx, up ? 20 : 21)
        case .fxTopsOut: return (.dubFx, 22)
        case .fxHead(let i): return (.dubFx, 30 + i)
        case .fxHold: return (.dubFx, 40)
        case .fxKick: return (.dubFx, 41)
        case .knob(let knob): return (.dubFx, 100 + (RigKnob.allCases.firstIndex(of: knob) ?? 0))
        }
    }

    /// The same action on deck A and on deck B, for one that belongs to a deck.
    var onDecks: (a: DubAction, b: DubAction)? {
        switch self {
        case .loadInto: return (.loadInto(.a), .loadInto(.b))
        case .instantDouble: return (.instantDouble(toDeckB: false), .instantDouble(toDeckB: true))
        case .toStart: return (.toStart(.a), .toStart(.b))
        case .deckCue(_, let i): return (.deckCue(.a, i), .deckCue(.b, i))
        case .tapTempo: return (.tapTempo(.a), .tapTempo(.b))
        case .keyLock: return (.keyLock(.a), .keyLock(.b))
        case .loopToggle: return (.loopToggle(.a), .loopToggle(.b))
        case .loopScale(_, let double): return (.loopScale(.a, double: double), .loopScale(.b, double: double))
        case .loopSize(_, let i): return (.loopSize(.a, i), .loopSize(.b, i))
        case .echoOut: return (.echoOut(.a), .echoOut(.b))
        case .quickScratch(_, let i): return (.quickScratch(.a, i), .quickScratch(.b, i))
        case .loadSelection, .openPreferences, .focusSearch, .browse, .sidebar, .folder, .hotCue, .sirenPreset,
             .sampler, .fxToggle, .fxKick, .fxChange, .fxBin, .fxTopsOut, .fxHead, .fxSource, .fxHold, .fxTap,
             .knob:
            return nil
        }
    }
}
