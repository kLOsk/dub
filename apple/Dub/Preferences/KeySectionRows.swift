//
//  KeySectionRows.swift
//  Dub
//

import SwiftUI

/// A section of the Keys page: its title, the decks over their columns where
/// it has any, and its lines. Several views, as `PreferenceGroup`, so the
/// page builds only what is on the screen.
struct KeySectionRows: View {
    /// Not observed: only the lines show what the model changes.
    let model: WaveformAppModel
    let midi: MidiDesk
    let keymap: DubKeymapStore
    let section: KeySection
    let lines: [KeyLine]

    var body: some View {
        HStack(spacing: DubSpacing.sm) {
            Text(section.title.uppercased())
                .foregroundStyle(DubColor.textSecondary)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: DubSpacing.sm)
            if lines.contains(where: { $0.deckB != nil }) {
                ForEach([DeckSide.a, .b], id: \.self) { side in
                    Text(side.label)
                        .foregroundStyle(side == .a ? DubColor.deckATint : DubColor.deckBTint)
                        .frame(width: KeyCell.width, alignment: .leading)
                }
            }
        }
        .font(DubFont.caps)
        .tracking(DubFont.capsTracking)
        .padding(.top, DubSpacing.xl - DubSpacing.xs)
        .padding(.bottom, DubSpacing.xs)
        ForEach(lines, id: \.self) { line in
            KeyLineRow(model: model, midi: midi, keymap: keymap, line: line, last: line == lines.last)
        }
    }
}
