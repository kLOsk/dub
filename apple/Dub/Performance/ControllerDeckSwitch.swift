//
//  ControllerDeckSwitch.swift
//  Dub
//
//  What is left of a deck's source switch while a controller stands in for
//  the turntables (PRD §5.6): there is no control record to choose and no
//  real one, so TC and THRU are gone (Daniel, 2026-12-26). ▶ is the PLAY on
//  the controller, light and all. On the switch it put the deck on its own
//  clock and took it off the wheel.
//

import SwiftUI

struct ControllerDeckSwitch: View {
    /// Whether the controller's PLAY is lit; `nil` for no ▶, on the DUB FX
    /// table.
    var plays: Bool?
    /// Whether the deck is the DUB FX table; `nil` while that is off in
    /// Preferences.
    var fx: Bool?
    var onPlay: () -> Void = {}
    var onFx: () -> Void = {}

    var body: some View {
        HStack(spacing: 6) {
            if let plays {
                Image(systemName: plays ? "pause.fill" : "play.fill")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(plays ? DubColor.surface0 : DubColor.textSecondary)
                    .frame(width: 26)
                    .deckSwitchFace(on: plays, filled: plays, action: onPlay)
                    .help(plays ? "Stop, as PLAY on the controller" : "Play, as PLAY on the controller")
                    .accessibilityLabel(plays ? "Stop" : "Play")
            }
            if let fx {
                Text("DUB FX")
                    .font(DubFont.caps)
                    .tracking(DubFont.controlTracking)
                    .foregroundStyle(fx ? DubColor.surface0 : DubColor.textSecondary)
                    .fixedSize()
                    .padding(.horizontal, 6)
                    .deckSwitchFace(on: fx, filled: fx, action: onFx)
                    .help(fx ? "Back to a deck" : "Turn this deck into the DUB FX table")
                    .accessibilityValue(fx ? "on" : "off")
            }
        }
    }
}

extension View {
    /// The face of a switch in a deck's top row.
    /// It lights in the control accent, not the deck's tint: a lit control
    /// means "on" on either deck (`DubColor.controlAccent`).
    func deckSwitchFace(on: Bool, filled: Bool, action: @escaping () -> Void) -> some View {
        let tint = DubColor.controlAccent
        let shape = RoundedRectangle(cornerRadius: 5, style: .continuous)
        return frame(height: 22)
            .background(filled ? tint : on ? tint.opacity(0.16) : DubColor.surface2)
            .clipShape(shape)
            .overlay(shape.strokeBorder(on ? tint : DubColor.divider, lineWidth: 1))
            .contentShape(Rectangle())
            .onPressDown(perform: action)
            .accessibilityAddTraits(.isButton)
    }
}

#Preview("With a controller") {
    VStack(alignment: .leading, spacing: 12) {
        ControllerDeckSwitch(plays: false, fx: false)
        ControllerDeckSwitch(plays: true, fx: false)
        ControllerDeckSwitch(plays: false)
        ControllerDeckSwitch(fx: true)
    }
    .padding()
    .background(DubColor.surface1)
}
