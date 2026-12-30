//
//  RipFailedBar.swift
//  Dub
//

import SwiftUI

/// A recording that came to nothing, and why, over Prep's pads until it is
/// dismissed.
struct RipFailedBar: View {
    let message: String
    var onDismiss: () -> Void = {}

    var body: some View {
        HStack(spacing: DubSpacing.md) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 10))
                .foregroundStyle(DubColor.stateError)
            Text(message)
                .font(DubFont.body)
                .foregroundStyle(DubColor.stateError)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 0)
            Button(action: onDismiss) {
                Text("Dismiss")
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textSecondary)
                    .padding(.horizontal, DubSpacing.md)
                    .padding(.vertical, 2)
                    .background(DubColor.surface2)
                    .clipShape(Capsule())
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, DubSpacing.md)
        .padding(.vertical, DubSpacing.sm)
        .background(DubColor.surface1)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel))
    }
}
