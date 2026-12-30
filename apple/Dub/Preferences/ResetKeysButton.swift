//
//  ResetKeysButton.swift
//  Dub
//

import SwiftUI

/// Every key back to Dub's own map. Dark until something differs from it.
struct ResetKeysButton: View {
    @ObservedObject var keymap: DubKeymapStore
    @State private var asks = false

    var body: some View {
        HStack {
            Spacer(minLength: 0)
            Button("Reset all bindings…") { asks = true }
                .buttonStyle(.plain)
                .font(DubFont.body)
                .foregroundStyle(keymap.hasOverrides ? DubColor.stateError : DubColor.textPlaceholder)
                .disabled(!keymap.hasOverrides)
                .confirmationDialog(
                    "Reset every key binding?", isPresented: $asks, titleVisibility: .visible
                ) {
                    Button("Reset", role: .destructive) { keymap.reset() }
                } message: {
                    Text("Every key goes back to Dub's own map; what you mapped yourself is forgotten, MIDI too.")
                }
        }
        .padding(.top, DubSpacing.sm)
    }
}
