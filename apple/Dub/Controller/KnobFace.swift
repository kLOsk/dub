//
//  KnobFace.swift
//  Dub
//
//  A mixer's knob in a controller's picture, turned as the real one.
//

import SwiftUI

struct KnobFace: View {
    let label: String
    let u: CGFloat
    /// 0 all the way left, 1 all the way right.
    let at: Double

    /// In the picture's own points.
    static let size = CGSize(width: 76, height: 64)
    /// How far it goes each way from the middle.
    private static let reach = 140.0

    var body: some View {
        VStack(spacing: 1 * u) {
            ZStack {
                ForEach(0..<8, id: \.self) { i in
                    DubColor.Plate.line.frame(width: 1.2 * u, height: 3 * u)
                        .offset(y: -22 * u)
                        .rotationEffect(.degrees(Double(i) * 40 - Self.reach))
                }
                Circle().fill(.black.opacity(0.5)).frame(width: 34 * u).offset(y: 1.5 * u)
                Circle().fill(DubColor.Plate.knob).frame(width: 34 * u)
                Circle().stroke(DubColor.Plate.line, lineWidth: 1).frame(width: 34 * u)
                Circle().fill(DubColor.Plate.knobTop).frame(width: 25 * u)
                Capsule().fill(DubColor.textPrimary).frame(width: 2.4 * u, height: 9 * u)
                    .offset(y: -11 * u)
                    .rotationEffect(.degrees((at * 2 - 1) * Self.reach))
            }
            .frame(width: 50 * u, height: 47 * u)
            PlatePrint(label, u: u).frame(width: 50 * u)
        }
        // The cap has the left corner.
        .padding(.trailing, 4 * u)
        .frame(width: Self.size.width * u, height: Self.size.height * u, alignment: .trailing)
    }
}
