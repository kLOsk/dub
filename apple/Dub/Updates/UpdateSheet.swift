//
//  UpdateSheet.swift
//  Dub
//
//  Which Dub this is, which one is the newest, what is new in it, and the
//  two clicks that put it in. Opens once by itself for a new version, and
//  from the line in the status strip and Dub ▸ Check for Updates…
//

import SwiftUI

struct UpdateSheet: View {
    @ObservedObject private var desk: UpdateDesk
    @ObservedObject private var model: WaveformAppModel
    // A deck that starts says so through its own store, not the model's.
    @ObservedObject private var deckA: DeckStore
    @ObservedObject private var deckB: DeckStore
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL

    init(desk: UpdateDesk, model: WaveformAppModel) {
        self.desk = desk
        self.model = model
        deckA = model.deckStoreA
        deckB = model.deckStoreB
    }

    var body: some View {
        UpdatePage(
            running: desk.running?.description ?? "?",
            release: desk.release,
            step: desk.step,
            obstacle: desk.obstacle,
            hasMusic: model.hasMusic,
            asksByItself: $desk.asksByItself,
            act: act)
            .onAppear(perform: desk.seen)
            .onChange(of: desk.release) { _ in desk.seen() }
    }

    private func act(_ action: UpdatePage.Action) {
        switch action {
        case .ask: Task { await desk.ask() }
        case .load: desk.load()
        case .stop: desk.stopLoading()
        case .install: Task { await desk.install() }
        case .openPage: if let page = desk.release?.page { openURL(page) }
        case .skip:
            desk.skip()
            dismiss()
        case .close: dismiss()
        }
    }
}

struct UpdatePage: View {
    enum Action {
        case ask, load, stop, install, openPage, skip, close
    }

    let running: String
    let release: DubRelease?
    let step: UpdateDesk.Step
    let obstacle: UpdateObstacle?
    let hasMusic: Bool
    @Binding var asksByItself: Bool
    let act: (Action) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.lg) {
            heading
            if let release, !release.notes.isEmpty {
                UpdateNotes(pieces: ReleaseNotes.pieces(release.notes))
            }
            if case .loading(let part) = step {
                ProgressView(value: part)
            }
            answers
            Divider().overlay(DubColor.divider)
            byItself
        }
        .padding(DubSpacing.xl)
        .frame(width: 620)
        .background(DubColor.surface0)
        .tint(DubColor.controlAccent)
    }

    private var heading: some View {
        VStack(alignment: .leading, spacing: DubSpacing.xs) {
            Text(title)
                .font(DubFont.title)
                .foregroundStyle(DubColor.textPrimary)
            Text("You have \(running).")
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
        }
    }

    private var title: String {
        if let release { return "Dub \(release.version) is here" }
        switch step {
        case .upToDate: return "This is the newest Dub"
        case .noAnswer: return "GitHub did not answer"
        default: return "Looking for a new version…"
        }
    }

    private var answers: some View {
        VStack(alignment: .leading, spacing: DubSpacing.md) {
            if !note.isEmpty {
                Text(note)
                    .font(DubFont.body)
                    .foregroundStyle(isFault ? DubColor.stateError : DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: DubSpacing.md) {
                Spacer()
                buttons
            }
        }
        .background(escape)
    }

    @ViewBuilder
    private var buttons: some View {
        switch step {
        case .loading:
            Button("Stop") { act(.stop) }
        case .checking:
            EmptyView()
        case .ready:
            Button("Later") { act(.close) }
            Button("Install and restart") { act(.install) }
                .buttonStyle(.borderedProminent)
                .disabled(hasMusic)
        case .found, .failed:
            Button("Skip this version") { act(.skip) }
            Button("Later") { act(.close) }
            if obstacle == nil, release?.download != nil {
                Button(isFault ? "Try again" : "Download") { act(.load) }
                    .buttonStyle(.borderedProminent)
            } else {
                Button("Open the download page") { act(.openPage) }
                    .buttonStyle(.borderedProminent)
            }
        case .noAnswer:
            Button("Close") { act(.close) }
            Button("Ask again") { act(.ask) }
                .buttonStyle(.borderedProminent)
        case .idle, .asking, .upToDate:
            Button("Close") { act(.close) }
        }
    }

    private var escape: some View {
        Button("Later") { act(.close) }
            .keyboardShortcut(.cancelAction)
            .hidden()
    }

    private var isFault: Bool {
        if case .failed = step { return true }
        return false
    }

    private var note: String {
        switch step {
        case .idle, .asking, .upToDate: return ""
        case .noAnswer: return "Is this Mac online?"
        case .found where release?.download == nil: return "Its files are not up yet."
        case .found: return obstacle?.text ?? "It is downloaded and checked first. You say when it goes in."
        case .loading(let part): return "Downloading, \(Int(part * 100)) %"
        case .checking: return "Checking our signature…"
        case .ready where hasMusic: return "It is ready, and waits until no deck is playing."
        case .ready: return "Dub closes and opens again as the new version. Your library and settings stay, the old version goes to the Trash."
        case .failed(let fault): return fault.text
        }
    }

    private var byItself: some View {
        VStack(alignment: .leading, spacing: DubSpacing.xs) {
            Toggle("Look for new versions", isOn: $asksByItself)
                .toggleStyle(.checkbox)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textPrimary)
            Text("When Dub starts and once a day after that, it asks GitHub which version is the newest. It says nothing about you, your Mac or your music, and downloads nothing by itself.")
                .font(DubFont.micro)
                .foregroundStyle(DubColor.textTertiary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
