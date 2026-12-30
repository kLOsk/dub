//
//  PreferencesSheet.swift
//  Dub
//
//  Preferences. Dub is opinionated about audio (PRD §3): the engine mode is
//  derived from the hardware, not chosen by the user. Plug in a DJ interface
//  and the app runs Performance mode with the deck channels pulled from
//  `devices.toml`; with no interface it runs Track Preparation on the
//  built-in output; hot-plugging switches live. There is therefore NO
//  Prep/Performance switch and no input picker. The one exception to "the
//  registry decides the channels" is an interface `devices.toml` does not
//  know: the Audio page lets the DJ pick its pairs (2026-11-15, FFI 87).
//
//  Nine pages down the left, one per thing the DJ is configuring — the shape
//  of Traktor's preferences and of System Settings, in Dub's own chrome. A
//  row is label and control on one line, the explanation under it in the
//  tertiary tone, so a page scans as a column of decisions. Every control
//  auto-applies; nothing here is committed by a button.
//
//  Each page is its own view and hands its rows to the lazy stack below, so
//  a page builds what is on the screen and not all it has: Library, the
//  longest, stood still for 0.35 s before that and before Browsing was taken
//  out of it (2026-12-30).
//
//  ALPHA holds what works but is not finished, each with a switch that is
//  off by default. BETA holds what is finished and measured but not yet
//  proven on enough rigs, each with how to set it up beside its switch.
//
//  Opened via `⌘,` or the status-strip gear icon. Esc / Close dismiss.
//

import SwiftUI

struct PreferencesSheet: View {

    @ObservedObject var model: WaveformAppModel
    @Environment(\.dismiss) private var dismiss

    /// The page is remembered: a DJ who lives in FX opens on FX.
    @Stored("dub.preferencesTab") private var tab: PreferencesTab = .audio

    private static let sidebarWidth: CGFloat = 148

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.lg) {
            header
            Divider()
            HStack(spacing: 0) {
                sidebar
                    .frame(width: Self.sidebarWidth)
                Divider()
                    .padding(.horizontal, DubSpacing.lg)
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: DubSpacing.xs) {
                        heading
                        page
                    }
                    .padding(.trailing, DubSpacing.sm)
                }
                // A new page starts at its top.
                .id(tab)
            }
            Divider()
            footer
        }
        .padding(DubSpacing.xl)
        // As high as a 900-pt window with its title bar leaves; as wide as the
        // DUB FX picture (`RigChain`) needs beside a scroll bar that stays.
        .frame(width: 780, height: 780)
        .background(DubColor.surface0)
        // "On" is the control accent everywhere else on the surface; the
        // switches say it in the same colour rather than the system blue.
        .tint(DubColor.controlAccent)
        // An action armed on the Keys page must not keep waiting for a key
        // once the sheet is gone and nothing shows that it is.
        .onDisappear { if !model.mapMode { model.cancelMapping() } }
        .onChange(of: tab) { _ in if !model.mapMode { model.cancelMapping() } }
    }

    @ViewBuilder
    private var page: some View {
        switch tab {
        case .audio: AudioPage(model: model)
        case .decks: DecksPage(model: model)
        case .fx: FXPage(model: model)
        case .library: LibraryPage(model: model)
        case .browsing: BrowsingPage(model: model, library: model.libraryModel)
        case .recording: RecordingPage(model: model)
        case .keys: KeysPage(model: model, keymap: .shared, midi: model.midi)
        case .beta: BetaPage(model: model)
        case .alpha: AlphaPage(model: model)
        }
    }

    // MARK: - Sidebar

    /// The tab list: quiet rows, the selected one lifted onto `surface3`
    /// in the primary tone — the library sidebar's own selection idiom,
    /// so the sheet reads as part of the app and not as a dialog.
    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(PreferencesTab.allCases) { entry in
                let selected = entry == tab
                Button {
                    tab = entry
                } label: {
                    Text(entry.title)
                        .font(DubFont.body.weight(selected ? .semibold : .regular))
                        .foregroundStyle(selected ? DubColor.textPrimary : DubColor.textSecondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, DubSpacing.md)
                        .padding(.vertical, 6)
                        .background(selected ? DubColor.surface3 : Color.clear)
                        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
            }
            Spacer(minLength: 0)
        }
    }

    private var heading: some View {
        VStack(alignment: .leading, spacing: DubSpacing.xs) {
            Text(tab.title)
                .font(DubFont.title)
                .foregroundStyle(DubColor.textPrimary)
            Text(tab.intro)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: - Header / footer

    private var header: some View {
        HStack {
            Text("Preferences")
                .font(.system(size: 20, weight: .semibold))
                .foregroundStyle(DubColor.textPrimary)
            Spacer()
            #if DEBUG
            Text("DEBUG build — what it plays on is on the Audio page")
                .font(DubFont.micro)
                .foregroundStyle(DubColor.textPlaceholder)
            #endif
        }
    }

    private var footer: some View {
        HStack(spacing: DubSpacing.md) {
            if let err = model.lastError {
                Text(err)
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.stateError)
                    .lineLimit(2)
            }
            Spacer(minLength: 0)
            // Signal quality lives on the decks now — the SIGNAL tab on
            // each deck pane's outer edge (`DeckSignalSlideOut`)
            // replaced the old sheet that was buried here.
            // U-23 — let users re-open the first-run guide. Dismiss
            // this sheet first; MainView brings onboarding up on the
            // next tick (two sheets can't present at once).
            Button("Show Welcome Guide") {
                dismiss()
                NotificationCenter.default.post(name: .dubShowOnboarding, object: nil)
            }
            .buttonStyle(.plain)
            .font(DubFont.body)
            .foregroundStyle(DubColor.textSecondary)
            // Single Close button bound only to `.cancelAction` (Esc).
            // Everything in this sheet either auto-applies or is
            // read-only, so there is nothing to manually commit.
            Button("Close") { dismiss() }
                .keyboardShortcut(.cancelAction)
        }
    }
}

#Preview {
    PreferencesSheet(model: WaveformAppModel())
}
