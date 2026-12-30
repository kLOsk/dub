//
//  GuideMenu.swift
//  Dub
//

import SwiftUI

/// A menu as high as the guide's buttons, in Dub's colours.
struct GuideMenu: View {
    let label: String
    let chosen: String
    let options: [(title: String, pick: () -> Void)]
    var width: CGFloat = 158

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 6, style: .continuous)
        Menu {
            ForEach(options, id: \.title) { Button($0.title, action: $0.pick) }
        } label: {
            Text(chosen).font(GuideFont.text.weight(.semibold))
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .padding(.horizontal, 9)
        .frame(width: width, height: 32, alignment: .leading)
        .overlay(alignment: .trailing) {
            Image(systemName: "chevron.down")
                .font(.system(size: 10, weight: .bold))
                .foregroundStyle(DubColor.textSecondary)
                .padding(.trailing, 11)
                .allowsHitTesting(false)
        }
        .background(shape.fill(DubColor.surface3))
        .overlay(shape.strokeBorder(DubColor.plateEdge, lineWidth: 1).allowsHitTesting(false))
        .accessibilityLabel(label)
        .accessibilityValue(chosen)
    }
}
