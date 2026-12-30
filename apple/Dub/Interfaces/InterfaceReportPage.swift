//
//  InterfaceReportPage.swift
//  Dub
//

import SwiftUI

/// What would be sent, all of it, and two buttons. As with a crash, what the
/// DJ reads is made from the same report as what goes.
struct InterfaceReportPage: View {
    let report: InterfaceReport
    let sending: InterfaceDesk.Sending
    let send: () -> Void
    let dontSend: () -> Void
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.lg) {
            VStack(alignment: .leading, spacing: DubSpacing.xs) {
                Text("Tell Dub about the \(report.name)")
                    .font(DubFont.title)
                    .foregroundStyle(DubColor.textPrimary)
                Text("Both your records arrive on it, so its map is right. Send it in, and a later Dub sets this interface up by itself, for you and for everyone who has one. Below is everything it says.")
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            facts
            answers
        }
        .padding(DubSpacing.xl)
        .frame(width: 560)
        .background(DubColor.surface0)
    }

    private var facts: some View {
        VStack(alignment: .leading, spacing: DubSpacing.xs) {
            ForEach(report.facts, id: \.label) { fact in
                HStack(alignment: .firstTextBaseline, spacing: DubSpacing.sm) {
                    Text(fact.label)
                        .foregroundStyle(DubColor.textSecondary)
                        .frame(width: 76, alignment: .leading)
                    Text(fact.value)
                        .foregroundStyle(DubColor.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(DubFont.body)
            }
        }
        .padding(DubSpacing.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(DubColor.surface1)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
    }

    private var answers: some View {
        HStack(spacing: DubSpacing.md) {
            Text(note)
                .font(DubFont.micro)
                .foregroundStyle(sending == .failed ? DubColor.stateError : DubColor.textTertiary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: DubSpacing.lg)
            if sending == .done {
                Button("Close", action: close)
                    .buttonStyle(DubButtonStyle())
            } else {
                Button("Don't send", action: dontSend)
                    .buttonStyle(DubButtonStyle())
                Button("Send", action: send)
                    .buttonStyle(DubButtonStyle(kind: .first))
                    .disabled(sending == .now)
            }
        }
        .background(escape)
    }

    /// Esc is neither answer.
    private var escape: some View {
        Button("Later", action: close)
            .keyboardShortcut(.cancelAction)
            .hidden()
    }

    private var note: String {
        switch sending {
        case .notYet: return "It goes to Sentry, where the people who make Dub read it."
        case .now: return "Sending…"
        case .failed: return "It could not be sent. Is this Mac online?"
        case .done: return "Sent. Thank you."
        }
    }
}
