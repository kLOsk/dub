//
//  WheelHint.swift
//  Dub
//
//  Drawn over a wheel that is being asked for: where the finger goes, which
//  way round and how far it has come, and where the edge is.
//

import DubCore
import SwiftUI

struct WheelHint: View {
    let ask: ControllerAsk
    let count: Int
    let u: CGFloat

    var body: some View {
        switch ask {
        case .touch: touch
        case .round: round
        case .nudge: nudge
        default: EmptyView()
        }
    }

    private var touch: some View {
        ZStack {
            Circle().fill(DubColor.controlAccent.opacity(0.17))
            Circle().strokeBorder(DubColor.controlAccent, lineWidth: 2)
            ZStack {
                Circle().stroke(DubColor.controlAccent.opacity(0.45), lineWidth: 1.5 * u).frame(width: 42 * u)
                Circle().stroke(DubColor.controlAccent.opacity(0.75), lineWidth: 1.5 * u).frame(width: 29 * u)
                Circle().fill(DubColor.controlAccent).frame(width: 16 * u)
            }
            .offset(x: 43 * u, y: 41 * u)
        }
        .frame(width: WheelFace.top * u, height: WheelFace.top * u)
    }

    private var round: some View {
        ZStack {
            OnceRound()
                .stroke(DubColor.controlAccent, style: StrokeStyle(lineWidth: 5 * u, lineCap: .round))
            OnceRound.Head().fill(DubColor.controlAccent)
            (Text("\(count)").font(.system(size: max(11, 14 * u), weight: .semibold, design: .monospaced))
                + Text(" steps").font(.system(size: max(10, 11 * u), weight: .semibold)))
                .foregroundStyle(DubColor.textPrimary)
                .offset(y: 49 * u)
        }
        .frame(width: WheelFace.top * 0.76 * u, height: WheelFace.top * 0.76 * u)
    }

    private var nudge: some View {
        ZStack {
            Circle().strokeBorder(DubColor.controlAccent, lineWidth: 17 * u).padding(5 * u)
            ForEach([0.0, 180], id: \.self) {
                BothWays().stroke(
                    DubColor.surface0, style: StrokeStyle(lineWidth: 3.5 * u, lineCap: .round, lineJoin: .round))
                    .rotationEffect(.degrees($0))
            }
            .padding(13.5 * u)
        }
    }
}

/// Clockwise, from just after twelve to just before it.
private struct OnceRound: Shape {
    static let end = Angle.degrees(338 - 90)

    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.addArc(
            center: CGPoint(x: rect.midX, y: rect.midY), radius: rect.width / 2,
            startAngle: .degrees(14 - 90), endAngle: Self.end, clockwise: false)
        return path
    }

    /// Its arrowhead.
    struct Head: Shape {
        func path(in rect: CGRect) -> Path {
            let radius = rect.width / 2, long = radius * 0.17, wide = radius * 0.13
            let (c, s) = (cos(OnceRound.end.radians), sin(OnceRound.end.radians))
            let foot = CGPoint(x: rect.midX + radius * c, y: rect.midY + radius * s)
            var path = Path()
            path.move(to: CGPoint(x: foot.x - s * long, y: foot.y + c * long))
            path.addLine(to: CGPoint(x: foot.x + c * wide, y: foot.y + s * wide))
            path.addLine(to: CGPoint(x: foot.x - c * wide, y: foot.y - s * wide))
            path.closeSubpath()
            return path
        }
    }
}

/// A short bow on the right side of a rim with a tip at each end.
private struct BothWays: Shape {
    func path(in rect: CGRect) -> Path {
        let middle = CGPoint(x: rect.midX, y: rect.midY), radius = rect.width / 2
        func on(_ degrees: Double, _ radius: CGFloat) -> CGPoint {
            // `cos` beside a CGFloat is ambiguous on Apple Silicon otherwise.
            let angle = CGFloat(Angle.degrees(degrees).radians)
            return CGPoint(x: middle.x + radius * cos(angle), y: middle.y + radius * sin(angle))
        }
        var path = Path()
        path.addArc(center: middle, radius: radius, startAngle: .degrees(-17), endAngle: .degrees(17), clockwise: false)
        for (tip, back) in [(-17.0, -10.0), (17, 10)] {
            path.move(to: on(back, radius * 0.95))
            path.addLine(to: on(tip, radius))
            path.addLine(to: on(back, radius * 1.05))
        }
        return path
    }
}
