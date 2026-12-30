//
//  ImportOrderRows.swift
//  Dub
//

import SwiftUI

/// The apps that are on, in the DJ's order, each with a button to move it up.
struct ImportOrderRows: View {
    let order: ImportOrder
    let onChange: ([String]) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(order.shown.enumerated()), id: \.element) { index, app in
                HStack(spacing: DubSpacing.md) {
                    Text("\(index + 1)")
                        .font(DubFont.body)
                        .monospacedDigit()
                        .foregroundStyle(DubColor.textTertiary)
                        .frame(width: 16, alignment: .trailing)
                    Text(ImportOrder.name(app))
                        .font(DubFont.body)
                        .foregroundStyle(DubColor.textPrimary)
                    Spacer(minLength: DubSpacing.md)
                    Button {
                        onChange(order.raising(app))
                    } label: {
                        Image(systemName: "chevron.up")
                    }
                    .controlSize(.small)
                    .disabled(index == 0)
                    .help("Move \(ImportOrder.name(app)) up")
                }
                .padding(.vertical, 3)
            }
        }
    }
}
