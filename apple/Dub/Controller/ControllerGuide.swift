//
//  ControllerGuide.swift
//  Dub
//
//  The column to the left of a controller's picture: what to do with the hand
//  now, one step after the other, or what is mapped so far.
//

import DubCore
import SwiftUI

struct ControllerGuide: View {
    struct State: Equatable {
        /// The controller's name.
        var device = ""
        /// Dub came with its map, and nothing in that was changed.
        var isKnown = false
        /// How many of the 21 have a control.
        var mapped = 0
        /// The part learned last.
        var last: String?
        /// The part being asked for, everything asked, and how far that is.
        var armed: RigPart?
        var asks: [ControllerAsk] = []
        var step = 0
        /// The button is down.
        var isHeld = false
        /// It has what it takes to play, once MAP is off.
        var playsAfter = false
    }

    let state: State
    var onHasNone: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let part = state.armed { asking(part) } else { idle }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    // MARK: Asking

    @ViewBuilder
    private func asking(_ part: RigPart) -> some View {
        heading(part.side.map { $0 == .a ? "DECK A" : "DECK B" } ?? "MIXER", part.name)
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(state.asks.enumerated()), id: \.offset) { i, ask in
                ControllerGuideStep(
                    number: i + 1, words: ControllerWords(ask, for: part.kind),
                    state: i < state.step ? .done : i == state.step ? .now : .later,
                    note: i == state.step ? note(ask) : nil)
            }
        }
        switch now {
        case .touch: link("My wheel has no touch")
        case .nudge: link("My wheel has no edge")
        default: EmptyView()
        }
    }

    private var now: ControllerAsk? { state.asks.indices.contains(state.step) ? state.asks[state.step] : nil }

    private func note(_ ask: ControllerAsk) -> String? {
        switch ask {
        case .press where state.isHeld: return "Let go."
        case .toZero, .toOne: return ControllerWords.already
        default: return nil
        }
    }

    private func link(_ words: String) -> some View {
        Text(words)
            .font(.system(size: 12))
            .foregroundStyle(DubColor.controlAccent)
            .underline()
            .contentShape(Rectangle())
            .onPressDown(perform: onHasNone)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { onHasNone() }
    }

    // MARK: Nothing waits

    @ViewBuilder
    private var idle: some View {
        heading("CONTROLLER", state.device)
        if let last = state.last { line(last, tint: DubColor.stateLocked) }
        if state.isKnown {
            line("Dub knows this one, so every part is already mapped.")
            line("Click a part to give its job to another one.")
            line("Its pads are on the decks above.")
        } else {
            line("\(state.mapped) of \(RigPart.all.count) mapped.")
            line("Click a part in the picture, then move that part on your controller.")
            line("Pads and other buttons: click what they should do on the decks above.")
        }
        if state.playsAfter { line("Click MAP again and it plays the decks.") }
    }

    private func line(_ words: String, tint: Color = DubColor.textSecondary) -> some View {
        Text(words)
            .font(.system(size: 13))
            .foregroundStyle(tint)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func heading(_ kicker: String, _ title: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(kicker)
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(DubColor.controlAccent)
            Text(title)
                .font(DubFont.title)
                .foregroundStyle(DubColor.textPrimary)
        }
    }
}
