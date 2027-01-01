//
//  GuideMeter.swift
//  Dub
//

import SwiftUI

/// What comes in on the inputs a deck is set to: green once it is timecode.
struct GuideMeter: View {
    /// 0…1.
    let level: Double
    let check: DeckSignalCheck

    private static let count = 14

    /// From 48 dB under full up to 8 under, as `InputSignal` has it.
    static func level(rms: Float) -> Double {
        guard rms > 1e-6 else { return 0 }
        return min(1, max(0, (20 * log10(Double(rms)) + 48) / 40))
    }

    var body: some View {
        let lit = Int((level * Double(Self.count)).rounded())
        HStack(spacing: 3) {
            ForEach(0..<Self.count, id: \.self) { i in
                RoundedRectangle(cornerRadius: 1.5)
                    .fill(i < lit ? colour : DubColor.divider)
                    .frame(width: 6, height: 18)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Signal")
        .accessibilityValue(words)
    }

    private var words: String {
        switch check {
        case .timecode, .locked: return "timecode"
        case .tooLoud: return "too loud"
        case .music: return "music"
        case .signal, .nothing, .notOpen: return level > 0 ? "something" : "nothing"
        }
    }

    private var colour: Color {
        switch check {
        case .timecode, .locked: return DubColor.stateLocked
        case .tooLoud: return DubColor.stateError
        case .music: return DubColor.stateTentative
        case .signal, .nothing, .notOpen: return DubColor.textSecondary
        }
    }
}
