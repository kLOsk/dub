//
//  SteadyChip.swift
//  Dub
//

import SwiftUI

/// Steadying (Alpha), beside the tempo it holds: a wave while the band plays
/// as it played, flat while the record is held at one tempo for the mix
/// (Daniel, 2026-12-26). In the BPM's own blue, which is what says the grid
/// follows a band; only drawn on such a record, since one with an even grid
/// has one tempo already.
struct SteadyChip: View {
    let on: Bool
    /// `nil` where it is only a picture of itself (Preferences).
    var action: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static let size = CGSize(width: 20, height: 19)

    var body: some View {
        let tint = DubColor.gridMoving
        let shape = RoundedRectangle(cornerRadius: 5, style: .continuous)
        TempoWave(swing: on ? 0 : 1)
            .stroke(
                on ? DubColor.surface0 : tint,
                style: StrokeStyle(lineWidth: 1.7, lineCap: .round, lineJoin: .round))
            .frame(width: 12, height: 7)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: on)
            .frame(width: Self.size.width, height: Self.size.height)
            .background(on ? tint : DubColor.surface2, in: shape)
            .overlay(shape.strokeBorder(on ? tint : DubColor.divider, lineWidth: 1))
            .contentShape(Rectangle())
            .onPressDown(enabled: action != nil) { action?() }
            .help(on
                  ? "Steady on — the track is held at one tempo. Click to let the band play as it played"
                  : "Steady off — the band plays as it played. Click to hold one tempo while you mix")
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Steady")
            .accessibilityValue(on ? "on" : "off")
            .accessibilityAddTraits(.isButton)
    }
}

/// One and a half waves across the box, `swing` of its height: 0 is flat.
struct TempoWave: Shape {
    var swing: CGFloat

    var animatableData: CGFloat {
        get { swing }
        set { swing = newValue }
    }

    func path(in rect: CGRect) -> Path {
        let steps = 24
        return Path { path in
            for step in 0...steps {
                let along = CGFloat(step) / CGFloat(steps)
                let point = CGPoint(
                    x: rect.minX + rect.width * along,
                    y: rect.midY - sin(along * 3 * .pi) * swing * rect.height / 2)
                if step == 0 { path.move(to: point) } else { path.addLine(to: point) }
            }
        }
    }
}

#Preview {
    HStack {
        SteadyChip(on: false)
        SteadyChip(on: true)
    }
    .padding()
    .background(DubColor.surface1)
}
