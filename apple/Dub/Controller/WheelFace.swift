//
//  WheelFace.swift
//  Dub
//
//  A controller's wheel in its picture: a knurled rim, a metal top with a
//  mark that goes round with the real one, and the deck's letter.
//

import DubCore
import SwiftUI

struct WheelFace: View {
    let side: DeckSide
    let u: CGFloat
    /// Turns.
    let at: Double
    /// What a hand is asked to do on it.
    var ask: ControllerAsk?
    var count = 0

    /// In the picture's own points.
    static let size: CGFloat = 250
    /// The top across.
    static let top: CGFloat = 200

    var body: some View {
        ZStack {
            rim
            top
            Capsule()
                .fill(DubColor.textPrimary)
                .frame(width: 3 * u, height: 26 * u)
                .offset(y: -(Self.top / 2 - 19) * u)
                .rotationEffect(.degrees(at * 360))
            hub
            if let ask { WheelHint(ask: ask, count: count, u: u) }
        }
        .frame(width: Self.size * u, height: Self.size * u)
    }

    private var rim: some View {
        ZStack {
            Circle().fill(DubColor.Plate.rim)
                .shadow(color: .black.opacity(0.65), radius: 7 * u, y: 5 * u)
            Knurling().fill(DubColor.Plate.knurl)
            Circle().strokeBorder(DubColor.Plate.rimEdge, lineWidth: 1)
        }
        .padding(5 * u)
    }

    private var top: some View {
        ZStack {
            Circle().fill(DubColor.Plate.gap).padding(-3 * u)
            Circle().fill(
                AngularGradient(
                    stops: DubColor.Plate.sheen, center: .center, startAngle: .degrees(-70), endAngle: .degrees(290)))
            Circle().fill(
                RadialGradient(
                    colors: [.clear, .black.opacity(0.3)], center: .center,
                    startRadius: Self.top * 0.38 * u, endRadius: Self.top * 0.5 * u))
            Circle().strokeBorder(DubColor.Plate.light, lineWidth: 1)
        }
        .frame(width: Self.top * u, height: Self.top * u)
    }

    private var hub: some View {
        Text(side == .a ? "A" : "B")
            .font(.system(size: 26 * u, weight: .bold))
            .foregroundStyle(DubColor.surface0)
            .frame(width: 65 * u, height: 65 * u)
            .background(Circle().fill(side == .a ? DubColor.deckATint : DubColor.deckBTint))
            .background(Circle().fill(DubColor.surface1).padding(-3 * u))
    }
}

/// Ninety ribs round a wheel's rim.
private struct Knurling: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        let middle = CGPoint(x: rect.midX, y: rect.midY), radius = rect.width / 2
        for i in 0..<90 {
            let from = Angle.degrees(Double(i) * 4 - 90)
            path.move(to: middle)
            path.addArc(center: middle, radius: radius, startAngle: from, endAngle: from + .degrees(1.6), clockwise: false)
            path.closeSubpath()
        }
        return path
    }
}
