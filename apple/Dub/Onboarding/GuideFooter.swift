//
//  GuideFooter.swift
//  Dub
//

import SwiftUI

/// Where the DJ is in the guide, and the way on.
struct GuideFooter: View {
    let step: GuideStep
    let go: (GuideStep) -> Void
    let finish: () -> Void

    static let height: CGFloat = 62
    /// The guide's left and right margin.
    static let edge: CGFloat = 32

    var body: some View {
        HStack(spacing: 20) {
            ForEach(GuideStep.allCases, id: \.self) { trail($0) }
            Spacer(minLength: 0)
            if step.next != nil {
                Button("Skip", action: finish)
                    .buttonStyle(.plain)
                    .font(GuideFont.text.weight(.medium))
                    .foregroundStyle(DubColor.textSecondary)
                    .keyboardShortcut(.cancelAction)
            }
            if let back = step.back {
                Button("Back") { go(back) }
                    .buttonStyle(DubButtonStyle(height: 34))
            }
            Button(step.next == nil ? "Start" : "Next") { step.next.map(go) ?? finish() }
                .buttonStyle(DubButtonStyle(kind: .first, height: 34))
                .keyboardShortcut(.defaultAction)
        }
        .padding(.horizontal, Self.edge)
        .frame(height: Self.height)
        .overlay(alignment: .top) { DubColor.divider.frame(height: 1) }
        .background(escapeAtTheEnd)
    }

    private func trail(_ one: GuideStep) -> some View {
        Button { go(one) } label: {
            HStack(spacing: 7) {
                Circle()
                    .fill(one == step
                        ? DubColor.controlAccent : one.rawValue < step.rawValue ? DubColor.stateLocked : DubColor.textPlaceholder)
                    .frame(width: 7, height: 7)
                Text(one.name)
                    .font(GuideFont.text.weight(one == step ? .bold : .medium))
                    .foregroundStyle(one == step ? DubColor.textPrimary : DubColor.textSecondary)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(one == step ? .isSelected : [])
    }

    /// The last page has no Skip, and Esc still leaves.
    @ViewBuilder
    private var escapeAtTheEnd: some View {
        if step.next == nil {
            Button("Close", action: finish)
                .keyboardShortcut(.cancelAction)
                .hidden()
        }
    }
}
