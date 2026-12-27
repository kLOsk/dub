//
//  ControlLegendRow.swift
//  Dub
//

import SwiftUI

/// Not a setting: a control of the surface, drawn off and on, and what it
/// does. For the controls that are a sign and not a word.
struct ControlLegendRow<Picture: View>: View {
    let title: String
    let detail: String
    var last = false
    /// The control as it looks, off and on.
    @ViewBuilder let picture: (_ on: Bool) -> Picture

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: DubSpacing.md) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(title)
                        .font(DubFont.body)
                        .foregroundStyle(DubColor.textPrimary)
                    Text(detail)
                        .font(DubFont.micro)
                        .foregroundStyle(DubColor.textTertiary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: DubSpacing.md)
                HStack(spacing: DubSpacing.sm) {
                    ForEach([false, true], id: \.self) { on in
                        VStack(spacing: 3) {
                            picture(on)
                            Text(on ? "ON" : "OFF")
                                .font(DubFont.caps)
                                .tracking(DubFont.capsTracking)
                                .foregroundStyle(DubColor.textTertiary)
                        }
                        .frame(width: 48)
                    }
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
            .padding(.vertical, DubSpacing.sm)
            if !last { Divider() }
        }
    }
}

/// The two switches over each waveform, where Preferences ▸ Decks explains
/// them.
struct StripControlsLegend: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ControlLegendRow(
                title: "Key lock",
                detail: "The key over each waveform is the button. Lock open, the pitch goes up and down with the record. Click it: the lock shuts, the key lights up, and the track stays in that key at any speed. Each deck has its own, and Dub remembers it.",
                picture: { KeyLockChip(key: "8A", on: $0) })
            ControlLegendRow(
                title: "Steady",
                detail: "The wave beside a blue BPM. It is there when the beat grid follows a band whose tempo wanders (Alpha ▸ Following beat grid). Click it and it goes flat: the track holds one tempo, so you can mix another record to it. Click it again and the band plays as it played. A new track starts with it off.",
                last: true,
                picture: { SteadyChip(on: $0) })
        }
    }
}

#Preview {
    StripControlsLegend()
        .frame(width: 520)
        .padding()
        .background(DubColor.surface0)
}
