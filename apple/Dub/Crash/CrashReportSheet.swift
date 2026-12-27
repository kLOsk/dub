//
//  CrashReportSheet.swift
//  Dub
//
//  The report, all of it, and two buttons. What the DJ reads here is what
//  is sent: both are made from the same `CrashReport`.
//

import SwiftUI

struct CrashReportSheet: View {
    @ObservedObject var desk: CrashDesk
    let report: CrashReport
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        CrashReportPage(
            report: report,
            sending: desk.sending,
            send: { Task { await desk.send() } },
            dontSend: {
                desk.dontSend()
                dismiss()
            },
            close: { dismiss() })
            .onDisappear { desk.putAway() }
    }
}

struct CrashReportPage: View {
    let report: CrashReport
    let sending: CrashDesk.Sending
    let send: () -> Void
    let dontSend: () -> Void
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.lg) {
            VStack(alignment: .leading, spacing: DubSpacing.xs) {
                Text("Dub crashed")
                    .font(DubFont.title)
                    .foregroundStyle(DubColor.textPrimary)
                Text("Sending this report helps to fix it. Below is everything it says: nothing about your music, your library or you.")
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            facts
            functions
            answers
        }
        .padding(DubSpacing.xl)
        .frame(width: 620)
        .background(DubColor.surface0)
        .tint(DubColor.controlAccent)
    }

    private var facts: some View {
        VStack(alignment: .leading, spacing: DubSpacing.xs) {
            fact("When", report.date.formatted(date: .abbreviated, time: .shortened) + times)
            fact("Dub", "\(report.version) (\(report.build))" + (report.isRelease ? "" : ", own build"))
            fact("Mac", "\(report.mac), \(report.chip)")
            fact("macOS", "\(report.macOS) (\(report.macOSBuild))")
            fact("What", [report.kind, report.signal].filter { !$0.isEmpty }.joined(separator: ", "))
            fact("Where", "Thread “\(report.thread)”, in these functions, the last one first:")
        }
    }

    private var times: String {
        report.times > 1 ? ", the last of \(report.times) crashes" : ""
    }

    private func fact(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: DubSpacing.sm) {
            Text(label)
                .foregroundStyle(DubColor.textSecondary)
                .frame(width: 60, alignment: .leading)
            Text(value)
                .foregroundStyle(DubColor.textPrimary)
        }
        .font(DubFont.body)
    }

    private var functions: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 3) {
                ForEach(Array(report.steps.enumerated()), id: \.offset) { _, step in
                    HStack(alignment: .firstTextBaseline, spacing: DubSpacing.md) {
                        Text(step.library)
                            .foregroundStyle(step.isDub ? DubColor.textPrimary : DubColor.textTertiary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .frame(width: 130, alignment: .leading)
                        Text(step.function)
                            .foregroundStyle(step.isDub ? DubColor.textPrimary : DubColor.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            .font(.system(size: 11, design: .monospaced))
            .textSelection(.enabled)
            .padding(DubSpacing.md)
        }
        .frame(height: 220)
        .background(DubColor.displayWell)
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
            } else {
                Button("Don't send", action: dontSend)
                Button("Send report", action: send)
                    .buttonStyle(.borderedProminent)
                    .disabled(sending == .now)
            }
        }
        .background(escape)
    }

    /// Esc is neither answer: the report waits in the strip.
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
