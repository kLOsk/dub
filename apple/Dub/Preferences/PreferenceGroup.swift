//
//  PreferenceGroup.swift
//  Dub
//

import SwiftUI

/// A titled group of rows. Its rows stay rows of the page around it, not one
/// block, so a long page builds only what is on the screen
/// (`PreferencesSheet`'s lazy stack).
struct PreferenceGroup<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content

    init(_ title: String, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        Text(title.uppercased())
            .font(DubFont.caps)
            .tracking(DubFont.capsTracking)
            .foregroundStyle(DubColor.textSecondary)
            .padding(.top, DubSpacing.xl - DubSpacing.xs)
            .padding(.bottom, DubSpacing.xs)
            .accessibilityAddTraits(.isHeader)
        content
    }
}
