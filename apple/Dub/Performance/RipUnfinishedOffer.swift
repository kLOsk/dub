//
//  RipUnfinishedOffer.swift
//  Dub
//

import SwiftUI

/// A side that was recorded and never imported.
struct RipUnfinished: Equatable {
    var recordedSecs: Double
    /// Dub went down while it recorded: the end of the side may be missing.
    var wasInterrupted = false
    /// How many more are waiting behind this one.
    var others = 0

    var text: String {
        let what = wasInterrupted ? "Interrupted rip" : "Unfinished rip"
        let more = others > 0 ? " · +\(others) more" : ""
        return "\(what) · \(RipDuration.text(recordedSecs))\(more)"
    }
}

/// The way back to it, in the recording panel while it waits for the needle.
/// It used to be a row in Prep, where nobody looked for a recording
/// (Daniel, 2026-12-31). Whoever has come to record the next side drops the
/// needle and it is gone; the side stays on disk.
struct RipUnfinishedOffer: View {
    let rip: RipUnfinished
    var onReview: () -> Void = {}

    var body: some View {
        HStack(spacing: DubSpacing.sm) {
            Text(rip.text)
                .foregroundStyle(DubColor.textPrimary)
            Button(action: onReview) {
                Text("Review")
                    .foregroundStyle(DubColor.surface0)
                    .padding(.horizontal, DubSpacing.md)
                    .padding(.vertical, 2)
                    .background(DubColor.textPrimary)
                    .clipShape(Capsule())
            }
            .buttonStyle(.plain)
            .overlay(HandCursor())
            .help("Name its tracks and import it")
        }
        .font(DubFont.title)
        .lineLimit(1)
        .fixedSize()
    }
}
