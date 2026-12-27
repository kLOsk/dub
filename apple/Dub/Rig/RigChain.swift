//
//  RigChain.swift
//  Dub
//
//  How the sound runs through the DUB FX table, for Preferences: each box in
//  its own colour, the record's line above, the dub's below, and the two
//  faders they come out on. The wiring is `dub_rig.rs`'s; change it there and
//  it changes here.
//

import SwiftUI

struct RigChain: View {
    static let size = CGSize(width: 520, height: 166)

    private struct Plate: Identifiable {
        var id: String { lines.joined() }
        var lines: [String]
        var x: CGFloat
        var width: CGFloat
        var y: CGFloat
        var colour: Color
        var ink = DubColor.textPrimary
        /// A fader is a way out: an outline in its deck's colour.
        var isFader = false
    }

    private static let tune: CGFloat = 26, lane: CGFloat = 78, dub: CGFloat = 134
    /// Where the tune is tapped, and where it joins the dub's line.
    private static let tap: CGFloat = 396, joins: [CGFloat] = [112, 250]

    private let plates = [
        Plate(lines: ["THE RECORD"], x: 48, width: 96, y: tune, colour: DubColor.surface3),
        Plate(lines: ["BASS BIN"], x: 182, width: 108, y: tune, colour: DubColor.rigBassBin),
        Plate(lines: ["SEASICK"], x: 318, width: 108, y: tune, colour: DubColor.rigSeasick),
        Plate(lines: ["DECK A'S", "FADER"], x: 472, width: 96, y: tune, colour: DubColor.deckATint, isFader: true),
        Plate(lines: ["DUB SIREN", "SAMPLES"], x: 48, width: 96, y: dub, colour: DubColor.rigSiren),
        Plate(lines: ["ROUND TRIP"], x: 182, width: 108, y: dub, colour: DubColor.rigRoundTrip),
        Plate(
            lines: ["THUNDER TANK"], x: 318, width: 108, y: dub, colour: DubColor.rigTank,
            ink: DubColor.surface0),
        Plate(lines: ["DECK B'S", "FADER"], x: 472, width: 96, y: dub, colour: DubColor.deckBTint, isFader: true),
    ]

    var body: some View {
        ZStack {
            Canvas { context, _ in Self.wires(&context) }
            ForEach(plates) { plate in
                VStack(spacing: 1) {
                    ForEach(plate.lines, id: \.self) { Text($0) }
                }
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(plate.isFader ? plate.colour : plate.ink)
                .frame(width: plate.width, height: 40)
                .background(
                    RoundedRectangle(cornerRadius: 5)
                        .fill(plate.isFader ? DubColor.surface1 : plate.colour))
                .overlay(
                    RoundedRectangle(cornerRadius: 5)
                        .strokeBorder(plate.isFader ? plate.colour : Color.white.opacity(0.12)))
                .position(x: plate.x, y: plate.y)
            }
            Text("TRIM")
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(DubColor.textSecondary)
                .padding(.horizontal, 6)
                .background(DubColor.surface0)
                .position(x: 324, y: Self.lane)
        }
        .frame(width: Self.size.width, height: Self.size.height)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(
            "The record runs through Bass Bin and Seasick to deck A's fader. It also feeds Round Trip and Thunder Tank, with the siren and the samples, and those come out on deck B's fader.")
    }

    private static func wires(_ context: inout GraphicsContext) {
        let ink = GraphicsContext.Shading.color(DubColor.textTertiary)
        var path = Path()
        for y in [tune, dub] {
            path.move(to: CGPoint(x: 48, y: y))
            path.addLine(to: CGPoint(x: 472, y: y))
        }
        path.move(to: CGPoint(x: tap, y: tune))
        path.addLine(to: CGPoint(x: tap, y: lane))
        path.addLine(to: CGPoint(x: joins[0], y: lane))
        for x in joins {
            path.move(to: CGPoint(x: x, y: lane))
            path.addLine(to: CGPoint(x: x, y: dub))
        }
        context.stroke(path, with: ink, lineWidth: 1.5)

        var arrows = Path()
        for y in [tune, dub] {
            for x in [CGFloat(127), 263, 423] {
                arrows.addLines([CGPoint(x: x, y: y), CGPoint(x: x - 7, y: y - 4), CGPoint(x: x - 7, y: y + 4)])
                arrows.closeSubpath()
            }
        }
        for at in [CGPoint(x: tap, y: tune)] + joins.map({ CGPoint(x: $0, y: dub) }) {
            arrows.addEllipse(in: CGRect(x: at.x - 3, y: at.y - 3, width: 6, height: 6))
        }
        context.fill(arrows, with: ink)
    }
}

#Preview {
    RigChain().padding().background(DubColor.surface0)
}
