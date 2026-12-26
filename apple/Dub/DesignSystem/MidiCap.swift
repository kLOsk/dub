//
//  MidiCap.swift
//  Dub
//
//  A control on a MIDI controller, as the map prints it: `N36` for a pad,
//  `CC21` for a knob, and by its printed name on a controller Dub knows, in
//  the accent so it is not read as a key. Given
//  `onFlip` it also says whether the button is a GATE or a LATCH, and a
//  click makes it the other.
//

import SwiftUI

struct MidiCap: View {
    let binding: MidiBinding
    var size: DubKeycap.Size = .pad
    var onFlip: (() -> Void)?

    var body: some View {
        HStack(spacing: 2) {
            DubKeycap(key: legend, size: size, ink: DubColor.controlAccent)
                .accessibilityLabel(binding.control.detail)
                // On a control a click beside the word is for the control.
                .allowsHitTesting(size == .list)
            if let onFlip, binding.canFlip {
                kind.onPressDown(perform: onFlip)
            }
        }
        .help(help)
    }

    /// A list has room for all of a name.
    private var legend: String {
        size == .list ? binding.control.printed ?? binding.control.legend : binding.control.legend
    }

    private var kind: some View {
        Text(binding.style == .gate ? "GATE" : "LATCH")
            .font(.system(size: size == .list ? 9 : 8, weight: .bold))
            .tracking(0.6)
            .lineLimit(1)
            .fixedSize()
            .foregroundStyle(DubColor.surface0)
            .padding(.horizontal, size == .list ? 6 : 4)
            .padding(.vertical, size == .list ? 5 : 2)
            .background(DubColor.controlAccent)
            .clipShape(RoundedRectangle(cornerRadius: size == .list ? 4 : 3, style: .continuous))
            .contentShape(Rectangle())
            .accessibilityAddTraits(.isButton)
    }

    private var help: String {
        let what = binding.control.detail
        switch binding.style {
        case .gate where onFlip != nil && binding.canFlip:
            return "\(what). GATE: a button that lets go. Click if it is one that stays in."
        case .latch where onFlip != nil && binding.canFlip:
            return "\(what). LATCH: a button that stays in until the next press. Click if it is one that lets go."
        default: return what
        }
    }
}
