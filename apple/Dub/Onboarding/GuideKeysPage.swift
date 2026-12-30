//
//  GuideKeysPage.swift
//  Dub
//

import SwiftUI

struct GuideKeysPage: View {
    @ObservedObject private var keymap = DubKeymapStore.shared

    var body: some View {
        GuidePage(
            title: "Left hand deck A, right hand deck B",
            lead: "Every key can move. Click MAP in the top bar, then a control, then the key you want. Buttons on a MIDI controller work the same way."
        ) {
            GuideKeyboard(keys: GuideKey.all(keymap.resolved))
        } content: {
            HStack(alignment: .top, spacing: 22) {
                swatch(GuideKeyView.inkA, "Deck A", "Cues, loop, echo out and Quick Scratch under the left hand.")
                swatch(GuideKeyView.inkB, "Deck B", "The same under the right hand.")
                swatch(
                    GuideKeyView.inkBoth, "Both", "Samples along the bottom. Space loads into the deck that is free.")
            }
        }
    }

    private func swatch(_ colour: Color, _ head: String, _ text: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Capsule()
                .fill(colour)
                .frame(width: 20, height: 6)
                .frame(height: GuideTick.size)
            VStack(alignment: .leading, spacing: 1) {
                Text(head)
                    .font(GuideFont.head)
                    .foregroundStyle(DubColor.textPrimary)
                    .frame(minHeight: GuideTick.size)
                Text(text)
                    .font(GuideFont.text)
                    .lineSpacing(2)
                    .foregroundStyle(DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}
