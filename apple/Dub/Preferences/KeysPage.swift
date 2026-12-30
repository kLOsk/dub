//
//  KeysPage.swift
//  Dub
//

import SwiftUI

/// The whole map, a section for each thing a key is for. A click on a cap
/// arms it, as a control on the surface is armed with MAP on.
struct KeysPage: View {
    /// Not observed: only `KeyLineRow` shows what the model changes.
    let model: WaveformAppModel
    /// So a rebind on the surface behind the sheet shows up here.
    @ObservedObject var keymap: DubKeymapStore
    /// Which MIDI controllers are plugged in.
    @ObservedObject var midi: MidiDesk

    var body: some View {
        PreferenceGroup("How to map") {
            PreferenceNote("Click a cap, then press the key you want there, or a button on a MIDI controller. A key that was somewhere else moves. Escape backs out, ⌫ leaves it without one. MAP in the top bar does the same on the decks themselves. What comes without a key, such as the siren, key lock and DUB FX, is listed here once you gave it one.")
        }
        let listed = keymap.listed
        ForEach(KeySection.allCases, id: \.self) { section in
            let lines = section.lines(of: listed)
            if !lines.isEmpty {
                KeySectionRows(model: model, midi: midi, keymap: keymap, section: section, lines: lines)
            }
        }
        PreferenceGroup("With ⇧, ⌥ and ⌘") {
            PreferenceNote("A key with one of these held is a key of its own: ⇧← loads deck A while ← does something else. Where nothing is mapped to it, ⇧ with a hot cue's key clears that cue (so does ⌘⇧, as in Serato).")
        }
        PreferenceGroup("MIDI controller") {
            PreferenceNote(midiNote)
        }
        ResetKeysButton(keymap: keymap)
    }

    /// Who is plugged in, and what that is good for.
    private var midiNote: String {
        let how = "An endless knob plays both of a pair, such as next and previous track. A button's light shows what it does, if the controller lets Dub light it. Dub hears by itself whether a button lets go (GATE) or stays in (LATCH); if it got one wrong, click the word. A Traktor Kontrol X1 (the first one) or F1 comes with a map; yours goes over it."
        guard !midi.devices.isEmpty else { return "None connected. " + how }
        return "Connected: \(midi.devices.joined(separator: ", ")). " + how
    }
}
