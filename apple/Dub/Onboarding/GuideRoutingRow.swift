//
//  GuideRoutingRow.swift
//  Dub
//

import SwiftUI

/// Where one deck comes in and goes out, on an interface the DJ sets up.
struct GuideRoutingRow: View {
    let side: DeckSide
    @Binding var routing: AudioRouting
    let inputs: UInt32
    let outputs: UInt32
    /// 0…1.
    let level: Double
    let check: DeckSignalCheck

    var body: some View {
        HStack(spacing: 14) {
            badge
            Text("Comes in on").guideRoutingWord()
            menu("Inputs", side == .a ? \.deckAIn : \.deckBIn, of: inputs)
            GuideMeter(level: level, check: check)
                .padding(.trailing, 14)
            Text("Goes out on").guideRoutingWord()
            menu("Outputs", side == .a ? \.deckAOut : \.deckBOut, of: outputs)
            Spacer(minLength: 0)
        }
        .frame(height: 34)
    }

    private var badge: some View {
        Text(side == .a ? "A" : "B")
            .font(.system(size: 16, weight: .heavy))
            .foregroundStyle(DubColor.surface0)
            .frame(width: 34, height: 34)
            .background(Circle().fill(DubColor.deckTint(side)))
            .accessibilityLabel(side == .a ? "Deck A" : "Deck B")
    }

    private func menu(_ word: String, _ place: WritableKeyPath<AudioRouting, UInt32>, of channels: UInt32) -> some View {
        func title(_ pair: UInt32) -> String { "\(word) \(pair) and \(pair + 1)" }
        return GuideMenu(
            label: "\(side == .a ? "Deck A" : "Deck B") \(word.lowercased())",
            chosen: title(routing[keyPath: place]),
            options: AudioRouting.pairs(channels: channels).map { pair in
                (title(pair), { routing[keyPath: place] = pair })
            })
    }
}

private extension Text {
    func guideRoutingWord() -> some View {
        font(.system(size: 14))
            .foregroundStyle(DubColor.textSecondary)
            .fixedSize()
    }
}
