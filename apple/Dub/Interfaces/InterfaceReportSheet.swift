//
//  InterfaceReportSheet.swift
//  Dub
//

import SwiftUI

struct InterfaceReportSheet: View {
    @ObservedObject var desk: InterfaceDesk
    /// As it was when the sheet was opened: with the cable pulled the desk
    /// has none any more, and the DJ is still reading.
    let report: InterfaceReport
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        InterfaceReportPage(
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
