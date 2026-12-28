//
//  ActionDispatch.swift
//  Dub
//
//  What every mappable action does, whoever asked for it: the key monitor
//  and a MIDI controller come through here, so a pad and a key bound to the
//  same thing cannot do two things.
//

import AppKit
import DubCore

extension WaveformAppModel {
    /// Do `action`. `shift` and `option` are what the press was held with
    /// where the binding does not claim them: ⇧ clears a cue, extends the
    /// selection and halves a tempo, ⌥ doubles it. `times` is an endless
    /// knob that went several steps at once.
    func perform(_ action: DubAction, shift: Bool = false, option: Bool = false, times: Int = 1) {
        switch action {
        case .loadSelection:
            // In rip review the side is the only thing on a deck and there
            // is no browser selection to load: Space is play / pause, which
            // is what the hands reach for while placing splits (2026-09-23).
            if ripPhase == .review {
                ripTogglePlay()
            } else {
                Task { await loadBrowserSelectionIntoTargetDeck() }
            }
        case .loadInto(let side):
            // A rip's review owns deck A and has no selection to load, and
            // these have no play / pause meaning there.
            guard ripPhase == .none else { return }
            Task { await loadBrowserSelectionIntoTargetDeck(side: side) }
        case .toStart(let side): seekDeck(side: side, absoluteSecs: 0)
        case .loopToggle(let side): toggleLoop(side)
        case .loopSize(let side, let index): loopSizeFromKey(side, index: index)
        case .loopScale(let side, let double): for _ in 0..<times { scaleLoop(side, double: double) }
        case .focusSearch: libraryModel.searchFocusRequest &+= 1
        case .browse(let next):
            libraryModel.browseRequest = LibraryBrowseRequest(next: next, extend: shift, steps: times, token: UUID())
        case .sidebar(let next):
            libraryModel.sidebarRequest = LibrarySidebarRequest(step: .move(next: next), steps: times, token: UUID())
        case .folder(let open):
            libraryModel.sidebarRequest = LibrarySidebarRequest(step: .fold(open: open), token: UUID())
        case .hotCue(let index): handleHotCue(focusedDeckForGridNudge, index: index, clear: shift)
        case .deckCue(let side, let index): handleHotCue(side, index: index, clear: shift)
        case .sirenPreset(let index): pressSiren(index: index)
        case .instantDouble(let toDeckB): instantDouble(toDeckB: toDeckB)
        case .sampler(let slot): triggerSampler(slot)
        case .quickScratch(let side, let pad): toggleQuickScratch(side, pad: pad)
        case .fxToggle, .fxKick, .fxChange, .fxBin, .fxTopsOut, .fxHead, .fxSource, .fxHold, .fxTap:
            rigKey(action)
        case .echoOut(let side): toggleEchoOut(side)
        case .keyLock(let side): toggleKeyLock(side: side)
        case .tapTempo(let side):
            if shift || option {
                scaleBpmFromKey(side, multiplier: shift ? 0.5 : 2.0)
            } else {
                tapBpm(side)
            }
        // ⌘, is the window's own, and a knob is turned, not pressed.
        case .openPreferences, .knob: break
        }
    }

    /// Let go of what sounds while it is held.
    func letGo(_ action: DubAction) {
        if case .sirenPreset(let index) = action { letGoSiren(index: index) }
    }
}

extension WaveformAppModel: MidiHands {
    /// ⇧ on the keyboard clears a cue from a pad too.
    func press(_ action: DubAction, times: Int, shift: Bool) {
        let flags = NSEvent.modifierFlags
        perform(action, shift: shift || flags.contains(.shift), option: flags.contains(.option), times: times)
    }

    func hold(_ action: DubAction, down: Bool) {
        if down { perform(action) } else { letGo(action) }
    }

    func turn(_ knob: RigKnob, to position: Double) {
        if knob == .sirenDub { setSirenDubOnRack(position) } else { rig.turn(knob, to: position) }
    }

    func position(of knob: RigKnob) -> Double? {
        if knob == .sirenDub { return sirenEnabled || rig.side != nil ? sirenDub : nil }
        return rig.side == nil ? nil : rig.controls.position(knob)
    }

    func isLit(_ action: DubAction) -> Bool? {
        switch action {
        case .loopToggle(let side):
            let deck = state(for: side)
            // On a scratch record the loop's key is EVERY TURN.
            if let scratch = deck.quickScratch, let record = scratch.record {
                return sampleBank.pressing(scratch.slot)?.everyTurn ?? record.everyTurn
            }
            return deck.loopActive
        case .loopSize(let side, let index):
            let deck = state(for: side)
            guard deck.loopActive, let beats = deck.activeLoopBeats, LoopEngine.sizes.indices.contains(index)
            else { return false }
            return abs(LoopEngine.sizes[index] - beats) < 1e-9
        case .hotCue(let index): return isLit(.deckCue(focusedDeckForGridNudge, index))
        case .deckCue(let side, let index):
            let cues = state(for: side).hotCues
            return cues.indices.contains(index) && cues[index] != nil
        case .sirenPreset(let index): return rig.sirenDown.contains(index)
        case .sampler(let slot): return sampleBank.slot(slot) != nil
        case .quickScratch(let side, let pad): return state(for: side).quickScratch?.pad == pad
        case .echoOut(let side): return state(for: side).echoDivision != nil
        case .keyLock(let side): return state(for: side).keyLockOn
        case .fxToggle, .fxChange, .fxTopsOut, .fxHead, .fxHold: return rig.side != nil && rig.isLit(action)
        case .loadSelection, .loadInto, .openPreferences, .toStart, .loopScale, .focusSearch, .browse, .sidebar, .folder,
             .instantDouble, .fxKick, .fxBin, .fxSource, .fxTap, .tapTempo, .knob:
            return nil
        }
    }
}

extension WaveformAppModel {
    func isThere(_ action: DubAction) -> Bool {
        switch action {
        case .sampler(let slot): return sampleBank.slot(slot) != nil
        case .quickScratch(_, let pad): return sampleBank.quickScratchSlot(pad: pad) != nil
        case .sirenPreset: return sirenEnabled || rig.side != nil
        case .fxToggle, .fxKick, .fxChange, .fxBin, .fxTopsOut, .fxHead, .fxSource, .fxHold, .fxTap:
            return rig.side != nil
        default: return true
        }
    }

    /// The deck the room hears: its tempo as its header has it, and in the
    /// last minute the seconds that are left. A loop is not running out.
    var reading: KontrolReading? {
        guard let side = masterDeck else { return nil }
        let deck = state(for: side)
        guard deck.isPlaying else { return nil }
        if deck.isThru { return deck.thruReadout?.tempo.map(KontrolReading.tempo) }
        if deck.hasTrack, !deck.loopActive, deck.quickScratch == nil {
            let left = engine.positionSnapshot(deckIdx: side.ffiDeckIdx).remainingSecs
            if left < 60 { return .left(left) }
        }
        return DeckHeaderState.liveBpm(
            base: deck.playingBpm, pitch: livePitchPercent(side), tempoPitch: deck.tempoPitchPercent
        ).map(KontrolReading.tempo)
    }

    /// As its pad on the screen is.
    func tint(of action: DubAction) -> MidiTint {
        switch action {
        case .loopToggle(let side) where state(for: side).quickScratch?.record != nil:
            return .of(DubColor.deckTint(side))
        case .loopToggle, .loopSize, .loopScale: return .of(DubColor.loop)
        case .hotCue(let index): return tint(of: .deckCue(focusedDeckForGridNudge, index))
        case .deckCue(let side, let index):
            let cues = state(for: side).hotCues
            let own = cues.indices.contains(index) ? cues[index]?.color : nil
            return .of(DubColor.trackLabel(own) ?? DubColor.hotCue)
        case .sirenPreset: return .of(DubColor.siren)
        case .echoOut: return .of(DubColor.echo)
        case .loadInto(let side), .toStart(let side), .keyLock(let side), .tapTempo(let side):
            return .of(DubColor.deckTint(side))
        default: return .of(DubColor.controlAccent)
        }
    }
}

extension RigStore {
    /// Whether the lamp of one of the table's buttons is on.
    func isLit(_ action: DubAction) -> Bool {
        switch action {
        case .fxToggle(let i): return RigBox.table.indices.contains(i) && controls.on.contains(RigBox.table[i])
        case .fxChange: return change != .playing
        case .fxTopsOut: return controls.topsOut
        case .fxHead(let i): return controls.heads.indices.contains(i) && controls.heads[i]
        case .fxHold: return held
        default: return false
        }
    }
}
