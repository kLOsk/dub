//
//  MidiCaps.swift
//  Dub
//

import SwiftUI

/// The MIDI buttons and knobs that fire an action, one cap each.
struct MidiCaps: View {
    let midi: MidiDesk
    let action: DubAction
    let midis: [MidiBinding]

    var body: some View {
        ForEach(midis, id: \.self) { binding in
            MidiCap(binding: binding, size: .list, onFlip: { midi.flip(action) })
        }
    }
}
