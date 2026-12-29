//
//  FaderFace.swift
//  Dub
//
//  A long fader in a controller's picture, its cap where the real one is.
//

import SwiftUI

struct FaderFace: View {
    let label: String
    let size: CGSize
    let u: CGFloat
    /// 0 at the top, 1 at the bottom.
    let at: Double

    var body: some View {
        let top: CGFloat = 26, bottom = size.height - 30
        ZStack(alignment: .top) {
            RoundedRectangle(cornerRadius: 3 * u)
                .fill(DubColor.Plate.slot)
                .overlay(RoundedRectangle(cornerRadius: 3 * u).stroke(DubColor.divider, lineWidth: 1))
                .frame(width: 6 * u, height: (size.height - 44) * u)
                .offset(y: 22 * u)
            ForEach(0..<7, id: \.self) { i in
                let long = i == 3
                HStack(spacing: 18 * u) {
                    ForEach(0..<2, id: \.self) { _ in
                        DubColor.Plate.tick.frame(width: (long ? 12 : 7) * u, height: 1)
                    }
                }
                .offset(y: (top + (bottom - top) * CGFloat(i) / 6) * u)
            }
            FaderCap(isUpright: true, u: u)
                .offset(y: (top + (bottom - top) * at - 10) * u)
        }
        .frame(width: size.width * u, height: size.height * u, alignment: .top)
        .overlay(alignment: .bottom) { PlatePrint(label, u: u).padding(.bottom, 5 * u) }
    }
}
