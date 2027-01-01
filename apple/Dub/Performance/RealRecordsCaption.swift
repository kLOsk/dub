//
//  RealRecordsCaption.swift
//  Dub
//

import SwiftUI

/// The line over Real Records: its tracks, which are what a DJ comes for,
/// or the sides they were cut from. The node used to list the sides alone,
/// by date, and a recording that had just been imported looked as if it were
/// not there (Daniel, 2026-12-31).
struct RealRecordsCaption: View {
    enum Shown: Hashable {
        case tracks
        case sides
    }

    let shown: Shown
    var onShow: (Shown) -> Void = { _ in }

    var body: some View {
        HStack(spacing: DubSpacing.md) {
            DubSegmentedControl(
                segments: [.init(.tracks, "TRACKS"), .init(.sides, "SIDES")],
                selection: shown, tint: DubColor.textPrimary, onSelect: onShow)
            Text(note)
                .font(DubFont.micro)
                .foregroundStyle(DubColor.textSecondary)
                .lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, DubSpacing.lg)
        .padding(.vertical, DubSpacing.xs)
        .background(DubColor.surface1)
    }

    private var note: String {
        switch shown {
        case .tracks: return "Recorded from vinyl, the latest side first."
        case .sides: return "Whole sides as recorded, to split again."
        }
    }
}
