//
//  GuideTick.swift
//  Dub
//

import SwiftUI

/// A line's mark: done, wanted, or not there yet.
struct GuideTick: View {
    let kind: GuideLine.Kind

    static let size: CGFloat = 20

    var body: some View {
        mark
            .frame(width: Self.size, height: Self.size)
            .accessibilityLabel(kind == .good ? "Done" : kind == .ask ? "To do" : "Not yet")
    }

    @ViewBuilder
    private var mark: some View {
        switch kind {
        case .good: sign("checkmark", on: DubColor.stateLocked)
        case .ask: sign("exclamationmark", on: DubColor.stateTentative)
        case .wait:
            Circle()
                .strokeBorder(DubColor.textTertiary, style: StrokeStyle(lineWidth: 1.8, dash: [3, 3.2]))
                .padding(1)
        }
    }

    private func sign(_ name: String, on colour: Color) -> some View {
        Circle()
            .fill(colour)
            .padding(1)
            .overlay {
                Image(systemName: name)
                    .font(.system(size: 10, weight: .black))
                    .foregroundStyle(DubColor.surface0)
            }
    }
}
