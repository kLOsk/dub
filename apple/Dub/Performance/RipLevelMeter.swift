//
//  RipLevelMeter.swift
//  Dub
//

import SwiftUI

/// The recording level as a ladder of lamps on a decibel scale, big enough
/// to be read from the turntable.
///
/// Two readings, because one cannot answer both questions: the row of lit
/// lamps is the smoothed level (is it loud enough), the single one ahead of
/// it the peak (is it about to clip). A row driven by the raw peak jumped
/// by its own width and told neither.
struct RipLevelMeter: View {
    /// `0...1`, smoothed.
    let level: Float
    /// `0...1`, held and falling.
    let peak: Float
    let clipping: Bool

    private static let lampWidth: CGFloat = 9
    private static let lampGap: CGFloat = 3

    var body: some View {
        VStack(spacing: DubSpacing.xs) {
            Canvas { ctx, size in drawLamps(ctx, size) }
            Canvas { ctx, size in drawScale(ctx, size) }
                .frame(height: 14)
        }
        .accessibilityElement()
        .accessibilityLabel("Recording level")
        .accessibilityValue(
            clipping ? "clipping" : "\(Int(RipMeterScale.decibels(peak).rounded())) decibels")
    }

    private func drawLamps(_ ctx: GraphicsContext, _ size: CGSize) {
        let step = Self.lampWidth + Self.lampGap
        let count = max(1, Int((size.width + Self.lampGap) / step))
        let lit = RipMeterScale.fraction(level) * Double(count)
        let ahead = Int((RipMeterScale.fraction(peak) * Double(count)).rounded(.up)) - 1
        // The lamps fill the width exactly, so the scale below fits them.
        let pitch = (size.width + Self.lampGap) / CGFloat(count)
        for i in 0..<count {
            let on = Double(i) + 0.5 < lit || (i == ahead && peak > 0)
            let rect = CGRect(
                x: CGFloat(i) * pitch, y: 0, width: pitch - Self.lampGap, height: size.height)
            let colour = lampColour(at: (Double(i) + 0.5) / Double(count))
            ctx.fill(
                Path(roundedRect: rect, cornerRadius: 1.5),
                with: .color(on ? colour : DubColor.surface2))
        }
    }

    private func lampColour(at fraction: Double) -> Color {
        if clipping || fraction > RipMeterScale.fraction(decibels: -1) { return DubColor.stateError }
        return fraction > RipMeterScale.fraction(decibels: -6)
            ? DubColor.stateTentative : DubColor.stateLocked
    }

    private func drawScale(_ ctx: GraphicsContext, _ size: CGSize) {
        for mark in RipMeterScale.marks {
            let text = ctx.resolve(
                Text("\(mark)").font(DubFont.micro).foregroundColor(DubColor.textTertiary))
            let x = size.width * RipMeterScale.fraction(decibels: Double(mark))
            ctx.draw(
                text, at: CGPoint(x: x, y: size.height / 2),
                anchor: mark == 0 ? .trailing : .center)
        }
    }
}

/// Where a level lies on the meter: evenly in decibels, as the ear and every
/// recorder have it, from `floor` up to full scale.
enum RipMeterScale {
    static let floor: Double = -48
    static let marks = [-40, -30, -20, -12, -6, 0]

    static func decibels(_ level: Float) -> Double {
        guard level.isFinite, level > 0 else { return floor }
        return min(0, max(floor, 20 * log10(Double(level))))
    }

    static func fraction(decibels: Double) -> Double {
        min(1, max(0, 1 - decibels / floor))
    }

    static func fraction(_ level: Float) -> Double {
        fraction(decibels: decibels(level))
    }
}
