//
//  DubMapBadge.swift
//  Dub
//
//  What a control in map mode says in its corner: the key and the MIDI
//  control it has, what it waits for once clicked, and, for a MIDI button
//  mapped a moment ago, which kind Dub took it for.
//

import SwiftUI

struct DubMapBadge: View {
    let action: DubAction
    let armed: Bool
    let mapping: DubMapping

    var body: some View {
        let midi = DubKeymapStore.shared.midi(for: action)
        if armed {
            DubMapAsk(text: action.mapAsk(hasMidi: mapping.hasMidi).cap)
                .allowsHitTesting(false)
        } else if let midi, mapping.learned.map({ DubKeymapStore.shared.midi(for: $0) == midi }) ?? false {
            MidiCap(binding: midi, onFlip: { mapping.flip(action) })
        } else {
            HStack(spacing: 2) {
                let key = DubKeymap.legend(for: action)
                if key != nil || midi == nil {
                    DubKeycap(key: key ?? "", bound: key != nil)
                }
                if let midi { MidiCap(binding: midi) }
            }
            .allowsHitTesting(false)
        }
    }
}

/// The ask on an armed control.
struct DubMapAsk: View {
    let text: String
    var size: DubKeycap.Size = .pad

    var body: some View {
        Text(text)
            .font(.system(size: size == .list ? 9 : 8, weight: .bold))
            .tracking(0.6)
            .lineLimit(1)
            .fixedSize()
            .foregroundStyle(DubColor.surface0)
            .padding(.horizontal, size == .list ? 6 : 4)
            .padding(.vertical, size == .list ? 4 : 2)
            .background(DubColor.controlAccent)
            .clipShape(RoundedRectangle(cornerRadius: size == .list ? 4 : 3, style: .continuous))
    }
}
