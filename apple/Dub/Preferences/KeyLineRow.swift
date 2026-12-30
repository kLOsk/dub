//
//  KeyLineRow.swift
//  Dub
//

import SwiftUI

/// A line of the Keys page: the name, and what it is mapped to on each deck.
struct KeyLineRow: View {
    @ObservedObject var model: WaveformAppModel
    @ObservedObject var midi: MidiDesk
    @ObservedObject var keymap: DubKeymapStore
    let line: KeyLine
    var last = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .center, spacing: DubSpacing.sm) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(line.first.nameOnEitherDeck(in: model))
                        .font(DubFont.body)
                        .foregroundStyle(DubColor.textPrimary)
                    if let question = line.first.question { PreferenceNote(question) }
                }
                Spacer(minLength: DubSpacing.sm)
                cell(line.first)
                if let deckB = line.deckB {
                    cell(deckB)
                } else {
                    Color.clear.frame(width: KeyCell.width, height: 1)
                }
            }
            .padding(.vertical, DubSpacing.xs)
            if !last { Divider() }
        }
    }

    private func cell(_ action: DubAction) -> some View {
        KeyCell(
            name: action.name(in: model), action: action, midi: midi, midis: keymap.midis(for: action),
            isArmed: model.mapArmed == action, arm: { model.armFromPreferences(action) })
    }
}
