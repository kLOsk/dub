//
//  PlateButtonFace.swift
//  Dub
//
//  PLAY, CUE and the headphone buttons in a controller's picture. One that is
//  held on the controller is lit here.
//

import SwiftUI

struct PlateButtonFace: View {
    enum Kind { case cue, play, phones }
    let kind: Kind
    let u: CGFloat
    let isDown: Bool

    var body: some View {
        switch kind {
        case .cue: round(tint: DubColor.controlAccent) { Text("CUE").font(.system(size: 13 * u, weight: .bold)).tracking(0.5) }
        case .play: round(tint: DubColor.stateLocked) { Image(systemName: "play.fill").font(.system(size: 16 * u)) }
        case .phones: key
        }
    }

    private var ink: Color { isDown ? DubColor.surface0 : DubColor.textPrimary }

    private func round(tint: Color, @ViewBuilder _ icon: () -> some View) -> some View {
        icon()
            .foregroundStyle(ink)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(
                Circle().fill(
                    RadialGradient(
                        colors: isDown ? [tint, tint] : [DubColor.Plate.mid, DubColor.surface2],
                        center: UnitPoint(x: 0.45, y: 0.35), startRadius: 0, endRadius: 34 * u)))
            .overlay(Circle().strokeBorder(tint, lineWidth: 2 * u))
            .shadow(color: .black.opacity(0.6), radius: 3 * u, y: 3 * u)
            .padding(4 * u)
    }

    private var key: some View {
        let shape = RoundedRectangle(cornerRadius: 5 * u, style: .continuous)
        return Image(systemName: "headphones")
            .font(.system(size: 14 * u, weight: .semibold))
            .foregroundStyle(ink)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(
                shape.fill(
                    LinearGradient(
                        colors: isDown
                            ? [DubColor.controlAccent, DubColor.controlAccent] : [DubColor.Plate.mid, DubColor.Plate.dark],
                        startPoint: .top, endPoint: .bottom)))
            .overlay(shape.strokeBorder(DubColor.Plate.line, lineWidth: 1))
            .shadow(color: .black.opacity(0.6), radius: 2 * u, y: 2 * u)
            .padding(3 * u)
    }
}
