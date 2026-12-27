//
//  OverviewJumpToStart.swift
//  Dub
//
//  Jump to the start of the track, at the left of a deck column's
//  overview — where the overview's own time axis begins (Daniel,
//  2026-12-05): most DJs he watched found the very start by scrubbing
//  the overview fiddly. A momentary transport trigger, so a click is
//  fine here (PRD §1 — transport is not a Mouse-DJ gesture). Fires on
//  press-down, as the deck's other switches do.
//

import SwiftUI

struct OverviewJumpToStart: View {
    /// The overview band's height, so the button sits as its left end.
    let height: CGFloat
    /// Off with no track loaded: there is no start to go to.
    let enabled: Bool
    /// The key or the controller's button that does the same.
    var legend: String?
    let action: () -> Void

    static let width: CGFloat = 22

    var body: some View {
        Image(systemName: "backward.end.fill")
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(enabled ? DubColor.textSecondary : DubColor.textTertiary.opacity(0.5))
            .frame(width: Self.width, height: height)
            .background(DubColor.surface2)
            .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 4, style: .continuous)
                    .stroke(DubColor.divider, lineWidth: 1))
            .contentShape(Rectangle())
            .onPressDown(enabled: enabled, perform: action)
            .accessibilityLabel("Jump to start")
            .accessibilityAddTraits(.isButton)
            .help("Jump to the start of the track" + (legend.map { " (\($0))" } ?? ""))
    }
}
