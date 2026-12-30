//
//  DubButtonStyle.swift
//  Dub
//

import SwiftUI

/// A button in words on a sheet. macOS's own takes the colour the DJ set for
/// the whole Mac, blue as a rule, where Dub's one accent is amber.
struct DubButtonStyle: ButtonStyle {
    enum Kind {
        /// The way on: one to a page.
        case first
        case plain
    }
    var kind = Kind.plain
    var height: CGFloat = 30

    func makeBody(configuration: Configuration) -> some View {
        Face(kind: kind, height: height, configuration: configuration)
    }

    private struct Face: View {
        let kind: Kind
        let height: CGFloat
        let configuration: Configuration
        @Environment(\.isEnabled) private var isEnabled

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: kind == .first ? 7 : 6, style: .continuous)
            configuration.label
                .font(.system(size: kind == .first ? 14 : 13, weight: kind == .first ? .bold : .semibold))
                .foregroundStyle(kind == .first ? DubColor.surface0 : DubColor.textPrimary)
                .lineLimit(1)
                .fixedSize()
                .padding(.horizontal, kind == .first ? 20 : 14)
                .frame(height: height)
                .background(shape.fill(kind == .first ? DubColor.controlAccent : DubColor.surface3))
                .overlay { if kind == .plain { shape.strokeBorder(DubColor.plateEdge, lineWidth: 1) } }
                .brightness(configuration.isPressed ? -0.08 : 0)
                .opacity(isEnabled ? 1 : 0.45)
                .contentShape(shape)
        }
    }
}
