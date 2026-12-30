//
//  PreferenceRow.swift
//  Dub
//

import SwiftUI

/// A setting: its name and its control on one line, what it does underneath.
/// `last` drops the hairline so a group ends clean.
struct PreferenceRow<Control: View>: View {
    let title: String
    let detail: String
    var enabled = true
    var last = false
    @ViewBuilder let control: Control

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: DubSpacing.md) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(title)
                        .font(DubFont.body)
                        .foregroundStyle(enabled ? DubColor.textPrimary : DubColor.textTertiary)
                    PreferenceNote(detail)
                }
                Spacer(minLength: DubSpacing.md)
                control
                    .disabled(!enabled)
            }
            .padding(.vertical, DubSpacing.sm)
            if !last { Divider() }
        }
    }
}
