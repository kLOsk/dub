//
//  KeyCell.swift
//  Dub
//

import SwiftUI

/// What an action is mapped to: its key, which a click arms for the next one
/// — PRESS A KEY while it waits — and its MIDI buttons and knobs.
struct KeyCell: View {
    let name: String
    let action: DubAction
    let midi: MidiDesk
    let midis: [MidiBinding]
    let isArmed: Bool
    let arm: () -> Void

    /// One deck's column. Room for a key and a button of a controller.
    static let width: CGFloat = 132

    var body: some View {
        HStack(spacing: DubSpacing.xs) {
            Button(action: arm) { cap }
                .buttonStyle(.plain)
                .help(isArmed ? ask.help : "Click, then press the key for this, or a button on a MIDI controller")
                .accessibilityLabel(name)
                .accessibilityValue(DubKeymap.legend(for: action) ?? "No key")
            if !isArmed, !midis.isEmpty {
                VStack(alignment: .leading, spacing: 2) { MidiCaps(midi: midi, action: action, midis: midis) }
            }
        }
        .frame(minWidth: Self.width, alignment: .leading)
    }

    private var ask: (cap: String, help: String) { action.mapAsk(hasMidi: !midi.devices.isEmpty) }

    @ViewBuilder
    private var cap: some View {
        if isArmed {
            DubMapAsk(text: ask.cap, size: .list)
        } else if let legend = DubKeymap.legend(for: action) {
            DubKeycap(key: legend, size: .list)
        } else {
            Text("Set key")
                .font(DubFont.micro)
                .foregroundStyle(DubColor.textSecondary)
                .padding(.horizontal, 6)
                .padding(.vertical, 4)
                .overlay(
                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                        .strokeBorder(
                            DubColor.controlAccent.opacity(0.55),
                            style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
        }
    }
}
