//
//  PreferenceStepper.swift
//  Dub
//

import SwiftUI

/// A setting that is a value, moved by − and +.
struct PreferenceStepper: View {
    let title: String
    let detail: String
    let value: String
    var last = false
    /// −1 for a press on −, 1 for one on +.
    let onStep: (Int) -> Void

    init(_ title: String, _ detail: String, value: String, last: Bool = false, onStep: @escaping (Int) -> Void) {
        self.title = title
        self.detail = detail
        self.value = value
        self.last = last
        self.onStep = onStep
    }

    var body: some View {
        PreferenceRow(title: title, detail: detail, last: last) {
            HStack(spacing: DubSpacing.md) {
                Text(value)
                    .font(DubFont.body)
                    .monospacedDigit()
                    .foregroundStyle(DubColor.textPrimary)
                    .frame(minWidth: 72, alignment: .trailing)
                ControlGroup {
                    Button { onStep(-1) } label: { Image(systemName: "minus") }
                        .accessibilityLabel("Less")
                    Button { onStep(1) } label: { Image(systemName: "plus") }
                        .accessibilityLabel("More")
                }
                .controlSize(.small)
                .frame(width: 64)
            }
        }
    }
}
