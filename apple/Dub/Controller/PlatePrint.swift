//
//  PlatePrint.swift
//  Dub
//
//  A word printed on the controller in map mode.
//

import SwiftUI

struct PlatePrint: View {
    let text: String
    let u: CGFloat

    init(_ text: String, u: CGFloat) { (self.text, self.u) = (text, u) }

    var body: some View {
        Text(text)
            .font(.system(size: max(7.5, 11 * u), weight: .semibold))
            .tracking(0.5 * u)
            .foregroundStyle(DubColor.Plate.print)
            .lineLimit(1)
            .fixedSize()
            .allowsHitTesting(false)
    }
}
