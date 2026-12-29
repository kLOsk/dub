//
//  CrossfaderFace.swift
//  Dub
//
//  The crossfader in a controller's picture.
//

import SwiftUI

struct CrossfaderFace: View {
    let u: CGFloat
    /// 0 at A, 1 at B.
    let at: Double

    /// In the picture's own points.
    static let size = CGSize(width: 278, height: 72)
    /// The cap's left edge at either end.
    private static let way: ClosedRange<CGFloat> = 42...216

    var body: some View {
        ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 3 * u)
                .fill(DubColor.Plate.slot)
                .overlay(RoundedRectangle(cornerRadius: 3 * u).stroke(DubColor.divider, lineWidth: 1))
                .frame(width: 198 * u, height: 6 * u)
                .offset(x: 40 * u, y: 35 * u)
            ForEach(0..<9, id: \.self) { i in
                DubColor.Plate.tick.frame(width: 1, height: (i == 4 ? 11 : 7) * u)
                    .offset(x: (44 + 23.7 * CGFloat(i)) * u, y: (i == 4 ? 20 : 24) * u)
            }
            FaderCap(isUpright: false, u: u)
                .offset(x: (Self.way.lowerBound + (Self.way.upperBound - Self.way.lowerBound) * at) * u, y: 22 * u)
            end("A", DubColor.deckATint).offset(x: 14 * u, y: 30 * u)
            end("B", DubColor.deckBTint).offset(x: 248 * u, y: 30 * u)
        }
        .frame(width: Self.size.width * u, height: Self.size.height * u, alignment: .topLeading)
        .overlay(alignment: .bottom) { PlatePrint("CROSSFADER", u: u).padding(.bottom, 3 * u) }
    }

    private func end(_ letter: String, _ tint: Color) -> some View {
        Text(letter)
            .font(.system(size: 13 * u, weight: .bold))
            .foregroundStyle(tint)
            .frame(width: 16 * u, height: 16 * u)
    }
}
