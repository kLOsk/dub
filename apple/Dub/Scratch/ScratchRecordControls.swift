//
//  ScratchRecordControls.swift
//  Dub
//
//  What there is to set on a scratch record, where the loop is on a tune and
//  on the loop's own keys: whether the sound comes back with the platter, and
//  how deep it is.
//

import SwiftUI

struct ScratchRecordControls: View {
    let record: ScratchRecordState
    let side: DeckSide
    var legends = LoopEngine.Legends()
    /// Narrower buttons, for a column near its floor.
    var compact = false
    var onEveryTurn: () -> Void = {}
    var onTone: (_ up: Bool) -> Void = { _ in }

    @Environment(\.dubMapping) private var mapping
    private var tint: Color { DubColor.deckTint(side) }

    var body: some View {
        HStack(spacing: DubSpacing.sm) {
            everyTurn
            step(up: false, legend: legends.half)
            tone
            step(up: true, legend: legends.double)
        }
        .frame(height: DubLayout.deckColumnLoopHeight)
    }

    private var everyTurn: some View {
        HStack(spacing: DubSpacing.xs) {
            Text(words)
                .font(.system(size: compact ? 11 : 13, weight: .bold))
                .tracking(compact ? 0 : 0.4)
                .lineLimit(1)
                .fixedSize()
            if let key = legends.toggle {
                DubKeycap(
                    key: key, size: .lead, fill: record.everyTurn ? tint : nil,
                    ink: record.everyTurn ? DubColor.surface0 : DubColor.textPrimary)
                    .opacity(mapping == nil ? 1 : 0)
            }
        }
        .foregroundStyle(DubColor.textPrimary)
        .frame(width: compact ? 116 : 152)
        .frame(maxHeight: .infinity)
        .modifier(ScratchControlPlate(lit: record.everyTurn ? tint : nil))
        .onPressDown(enabled: true, perform: onEveryTurn)
        .mappable(.loopToggle(side))
        .help(record.everyTurn
            ? "The sound comes back every time the marker does. Press to play it once, like a track."
            : "The sound plays once. Press to have it come back every time the platter comes round.")
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel("Every turn")
        .accessibilityValue(record.everyTurn ? "on" : "off")
    }

    /// A sound longer than a turn comes back every second or third.
    private var words: String {
        guard record.everyTurn else { return "PLAYS ONCE" }
        switch record.turns {
        case ...1: return "EVERY TURN"
        case 2: return "EVERY 2ND"
        case 3: return "EVERY 3RD"
        default: return "EVERY \(record.turns)TH"
        }
    }

    private var tone: some View {
        HStack(spacing: DubSpacing.sm) {
            if !compact {
                Text("TONE")
                    .font(.system(size: 13, weight: .bold))
                    .tracking(0.4)
                    .foregroundStyle(DubColor.textSecondary)
                    .fixedSize()
            }
            ScratchToneRuler(semitones: record.semitones, tint: tint)
            Text(Self.signed(record.semitones))
                .font(.system(size: 16, weight: .semibold, design: .monospaced))
                .foregroundStyle(DubColor.textPrimary)
                .fixedSize()
                .frame(width: 32, alignment: .trailing)
        }
        .padding(.horizontal, DubSpacing.sm)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .modifier(ScratchControlPlate())
        .help("How deep the sound is, in semitones. Deeper is slower and longer, as on a record.")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Tone")
        .accessibilityValue("\(record.semitones) semitones")
    }

    static func signed(_ semitones: Int) -> String {
        semitones == 0 ? "0" : semitones > 0 ? "+\(semitones)" : "−\(-semitones)"
    }

    private func step(up: Bool, legend: String?) -> some View {
        let enabled = up
            ? record.semitones < SampleBank.toneRange : record.semitones > -SampleBank.toneRange
        return VStack(spacing: 0) {
            Text(up ? "+" : "−")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(enabled ? DubColor.textPrimary : DubColor.textPlaceholder)
            if let legend, mapping == nil {
                Text(legend)
                    .font(.system(size: 11, weight: .semibold, design: .monospaced))
                    .foregroundStyle(DubColor.textSecondary)
            }
        }
        .fixedSize()
        .frame(width: compact ? 30 : 42)
        .frame(maxHeight: .infinity)
        .modifier(ScratchControlPlate())
        .onPressDown(enabled: enabled) { onTone(up) }
        .mappable(.loopScale(side, double: up))
        .help(up ? "A semitone higher" : "A semitone deeper")
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(up ? "Higher" : "Deeper")
    }
}

/// An octave either way, and where the sound stands on it.
struct ScratchToneRuler: View {
    let semitones: Int
    let tint: Color

    var body: some View {
        Canvas { context, size in
            let step = min(3, size.width / CGFloat(SampleBank.toneRange * 2 + 2))
            let middle = CGPoint(x: size.width / 2, y: size.height / 2)
            for i in -SampleBank.toneRange...SampleBank.toneRange {
                let marked = i % SampleBank.toneRange == 0
                let high: CGFloat = marked ? 12 : 6
                context.fill(
                    Path(CGRect(
                        x: middle.x + CGFloat(i) * step - 0.5, y: middle.y - high / 2,
                        width: 1, height: high)),
                    with: .color(marked ? DubColor.textSecondary : DubColor.textPlaceholder))
            }
            context.fill(
                Path(CGRect(
                    x: middle.x + CGFloat(semitones) * step - 2, y: middle.y - 9, width: 4, height: 18)),
                with: .color(tint))
        }
        .frame(minWidth: 40, maxWidth: 110)
        .frame(height: 20)
    }
}

/// The plate the loop's buttons have.
private struct ScratchControlPlate: ViewModifier {
    var lit: Color?

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
        content
            .background(lit.map { $0.opacity(0.24) } ?? DubColor.surface2)
            .clipShape(shape)
            .overlay(shape.strokeBorder(lit ?? DubColor.divider, lineWidth: 1))
            .contentShape(Rectangle())
    }
}
