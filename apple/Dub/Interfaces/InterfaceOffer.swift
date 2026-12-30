//
//  InterfaceOffer.swift
//  Dub
//

import SwiftUI

/// The line under an interface's routing that offers to send it in: in the
/// welcome guide and in Preferences ▸ Audio.
struct InterfaceOffer: View {
    enum State: Equatable {
        /// Not both records have been recognised yet.
        case waiting
        case ready
        case sent

        @MainActor
        init?(_ desk: InterfaceDesk, isTried: Bool) {
            guard desk.canSend, !isTried else { return nil }
            self = desk.report == nil ? .waiting : desk.isSent ? .sent : .ready
        }
    }

    let name: String
    let state: State
    let open: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: DubSpacing.md) {
            Text(words)
                .font(.system(size: 13))
                .foregroundStyle(state == .ready ? DubColor.textPrimary : DubColor.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: DubSpacing.md)
            if state == .ready {
                Button("Send it in…", action: open)
                    .buttonStyle(DubButtonStyle())
            }
        }
    }

    private var words: String {
        switch state {
        case .waiting:
            return "Once Dub has recognised a record on both decks, you can send this map in, and a later Dub will know the \(name)."
        case .ready:
            return "Both records arrive. Send this map in, and a later Dub will know the \(name) by itself."
        case .sent:
            return "You sent this map in. Thank you: a later Dub will know the \(name)."
        }
    }
}
