//
//  PlateMenuFace.swift
//  Dub
//
//  The box round the menus and the button beside a controller's picture.
//

import SwiftUI

struct PlateMenuFace: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(DubColor.textPrimary)
            .padding(.horizontal, 11)
            .frame(maxWidth: .infinity, minHeight: 30, alignment: .leading)
            .plateMenuBox()
            .contentShape(Rectangle())
            .opacity(configuration.isPressed ? 0.7 : 1)
    }
}

extension View {
    func plateMenuBox() -> some View {
        let shape = RoundedRectangle(cornerRadius: 6, style: .continuous)
        return background(shape.fill(DubColor.surface2))
            .overlay(shape.strokeBorder(DubColor.Plate.edge, lineWidth: 1).allowsHitTesting(false))
    }
}
