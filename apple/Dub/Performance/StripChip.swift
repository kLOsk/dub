//
//  StripChip.swift
//  Dub
//
//  A line in the status strip with a page behind it: a crash report that
//  waits, a new version, an interface Dub could learn. Quiet, since none is
//  about the set, and gone while there is music.
//

import SwiftUI

struct StripChip: View {
    let text: String
    let help: String
    let open: () -> Void

    var body: some View {
        Button(action: open) {
            Text(text)
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(DubColor.textSecondary)
                .padding(.horizontal, DubSpacing.sm)
                .padding(.vertical, 2)
                .overlay(Capsule().stroke(DubColor.divider, lineWidth: 1))
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help(help)
    }
}

extension StripChip {
    static func crash(open: @escaping () -> Void) -> StripChip {
        StripChip(
            text: "DUB CRASHED · SEE THE REPORT",
            help: "What the report says, and whether it is sent, is up to you", open: open)
    }

    static func update(open: @escaping () -> Void) -> StripChip {
        StripChip(
            text: "A NEW DUB IS HERE",
            help: "What is new, and the button that installs it", open: open)
    }

    static func interface(_ name: String, open: @escaping () -> Void) -> StripChip {
        StripChip(
            text: "NEW TO DUB: \(name.uppercased()) · SEND IT IN?",
            help: "Both your records arrive on it. Tell Dub's makers its map, and a later Dub knows it", open: open)
    }
}
