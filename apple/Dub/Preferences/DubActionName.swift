//
//  DubActionName.swift
//  Dub
//

import DubCore

/// An action's name wherever the map is listed: Preferences ▸ Keys and the
/// welcome guide.
extension DubAction {
    @MainActor
    func name(in model: WaveformAppModel) -> String {
        switch self {
        case .loadSelection: return "Load into the empty deck"
        case .loadInto(let side): return "Load into \(side == .a ? "the left deck (A)" : "the right deck (B)")"
        case .openPreferences: return "Preferences"
        case .toStart(let side): return "Jump to start \(side.label)"
        case .loopToggle(let side): return "Loop on / off \(side.label)"
        case .loopSize(let side, let i):
            let beats = LoopEngine.sizes.indices.contains(i) ? LoopEngine.sizes[i] : 0
            return "Loop \(LoopEngine.label(beats)) \(side.label)"
        case .loopScale(let side, let double): return "Loop \(double ? "×2" : "÷2") \(side.label)"
        case .focusSearch: return "Jump to search"
        case .browse(let next): return next ? "Next track" : "Previous track"
        case .hotCue(let i): return "Hot cue \(i + 1) · master deck"
        case .deckCue(let side, let i): return "Hot cue \(i + 1) · \(side.label)"
        case .sidebar(let next): return next ? "Next playlist" : "Previous playlist"
        case .folder(let open): return open ? "Open folder" : "Close folder"
        case .sirenPreset(let i):
            let names = model.sirenPresetLabels
            return "Siren · \(i < names.count ? names[i] : "key \(i + 1)")"
        case .instantDouble(let toB): return toB ? "Double onto B (from A)" : "Double onto A (from B)"
        case .sampler(let i):
            let name = model.sampleBank.label(i)
            return "Sample \(i + 1)" + (name.map { " · \($0)" } ?? "")
        case .quickScratch(let side, let i): return "Quick Scratch \(side.label) · \(i + 1)"
        case .fxToggle(let i):
            return "DUB FX · " + (RigBox.table.indices.contains(i) ? RigBox.table[i].title : "Box \(i + 1)") + " in/out"
        case .fxKick: return "DUB FX · Hit the spring tank"
        case .fxChange: return "DUB FX · Change record"
        case .fxBin(let up): return "DUB FX · Bass Bin one click \(up ? "up" : "down")"
        case .fxTopsOut: return "DUB FX · Bass Bin, bass out or top out"
        case .fxHead(let i): return "DUB FX · Echo at \(["½", "¾", "1"].indices.contains(i) ? ["½", "¾", "1"][i] : "?") beat"
        case .fxSource: return "DUB FX · What goes in"
        case .echoOut(let side): return "Echo out \(side.label)"
        case .fxHold: return "DUB FX · Echo hold"
        case .fxTap: return "DUB FX · Tap the tempo"
        case .keyLock(let side): return "Key lock \(side.label)"
        case .tapTempo(let side): return "Tap the BPM \(side.label) · ⇧ ½ · ⌥ 2×"
        case .knob(.sirenDub): return "Siren · DUB"
        case .knob(let knob): return "DUB FX · \(knob.label)"
        }
    }

    /// The name in a list with a column for each deck. The same as `name(in:)`
    /// for what belongs to no deck.
    @MainActor
    func nameOnEitherDeck(in model: WaveformAppModel) -> String {
        switch self {
        case .loadInto: return "Load into this deck"
        case .instantDouble: return "Double the other deck's track"
        case .toStart: return "Jump to start"
        case .deckCue(_, let i): return "Hot cue \(i + 1)"
        case .tapTempo: return "Tap the BPM"
        case .keyLock: return "Key lock"
        case .loopToggle: return "Loop on / off"
        case .loopScale(_, let double): return "Loop \(double ? "×2" : "÷2")"
        case .loopSize(_, let i):
            return "Loop " + (LoopEngine.sizes.indices.contains(i) ? LoopEngine.label(LoopEngine.sizes[i]) : "?")
        case .echoOut: return "Echo out"
        case .quickScratch(_, let i): return "Pad \(i + 1)"
        default: return name(in: model)
        }
    }

    /// The line under the name where that alone leaves a question.
    var question: String? {
        switch self {
        case .loadSelection:
            return "The empty one; A if both are. With both loaded, the deck that isn't the master."
        case .loadInto:
            return "Refused while it plays, as for Space."
        case .instantDouble:
            return "At its playhead, playing on if it plays."
        case .tapTempo:
            return "⇧ with the key halves a track's tempo, ⌥ doubles it."
        case .focusSearch:
            return "Type, then the next-track key (an arrow or F-key) leaves the field."
        case .sidebar(next: true):
            return "In the sidebar on the left; a folder is a stop too."
        case .folder(open: false):
            return "On a playlist, goes up to its folder."
        default:
            return nil
        }
    }
}
