//
//  FaderCap.swift
//  Dub
//
//  The cap on a fader in a controller's picture, with the white line across.
//

import SwiftUI

struct FaderCap: View {
    /// On one that goes up and down; the crossfader's lies on its side.
    let isUpright: Bool
    let u: CGFloat

    var body: some View {
        let (long, short) = isUpright ? (34 * u, 20 * u) : (32 * u, 20 * u)
        let shape = RoundedRectangle(cornerRadius: 3 * u, style: .continuous)
        shape
            .fill(
                LinearGradient(
                    stops: [
                        .init(color: DubColor.Plate.light, location: 0),
                        .init(color: DubColor.Plate.knob, location: 0.45),
                        .init(color: DubColor.Plate.mid, location: 1),
                    ],
                    startPoint: isUpright ? .top : .leading, endPoint: isUpright ? .bottom : .trailing))
            .overlay(shape.strokeBorder(DubColor.Plate.line, lineWidth: 1))
            .overlay {
                DubColor.textPrimary.frame(width: isUpright ? long : 2 * u, height: isUpright ? 2 * u : long)
            }
            .frame(width: isUpright ? long : short, height: isUpright ? short : long)
            .shadow(color: .black.opacity(0.7), radius: 3 * u, y: 3 * u)
    }
}
