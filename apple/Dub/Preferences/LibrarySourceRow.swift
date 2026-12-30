//
//  LibrarySourceRow.swift
//  Dub
//

import DubCore
import SwiftUI
import UniformTypeIdentifiers

/// One DJ app: whether its library was found, and the switch that reads it.
/// Read-only on the app's side.
struct LibrarySourceRow: View {
    @ObservedObject var model: WaveformAppModel
    let kind: ImportedSourceKind
    @Binding var isOn: Bool
    let location: LibrarySourceLocation?
    var detail: String?
    var last = false
    /// Apple Music only: another library chosen, or the default one again.
    var onLocationChange: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: DubSpacing.md) {
                words
                Spacer(minLength: DubSpacing.md)
                if kind == .itunes { whichLibrary }
                if isOn { whileOn }
                Toggle(kind.label, isOn: $isOn)
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .controlSize(.small)
            }
            .padding(.vertical, DubSpacing.sm)
            if !last { Divider() }
        }
        .onChange(of: isOn) { _ in model.sourceSwitched(kind) }
    }

    private var found: Bool { location?.exists == true }

    private var words: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(kind.label)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textPrimary)
            Text(status)
                .font(DubFont.micro)
                .foregroundStyle(found ? DubColor.textTertiary : DubColor.textPlaceholder)
                .lineLimit(1)
                .truncationMode(.middle)
            if let detail { PreferenceNote(detail) }
        }
    }

    private var status: String {
        guard let location else { return "Not found." }
        return found ? "Found: \(location.path)" : "Not found at \(location.path)"
    }

    @ViewBuilder
    private var whichLibrary: some View {
        if model.itunesLibraryPath != nil {
            quiet("Default", help: "Follow the library at Apple Music's default location again.") {
                model.chooseItunesLibrary(nil)
                onLocationChange()
            }
        }
        quiet("Choose…", help: "Pick which Apple Music library Dub follows.") { chooseLibrary() }
    }

    @ViewBuilder
    private var whileOn: some View {
        if model.isHiddenInSidebar(kind) {
            quiet("Show in sidebar", help: "Its library is hidden: the grids, keys and cues are in use, the playlists are not shown and are not searched.") {
                model.setHiddenInSidebar(kind, hidden: false)
            }
        }
        quiet("Rescan", help: "Read \(kind.label)'s library again.") { model.scanEnabledSources() }
            .disabled(!found || !model.libraryModel.libraryIsOpen)
    }

    private func quiet(_ title: String, help: String, action: @escaping () -> Void) -> some View {
        Button(title, action: action)
            .buttonStyle(.plain)
            .font(DubFont.micro)
            .foregroundStyle(DubColor.textSecondary)
            .help(help)
    }

    /// Pick the Apple Music library XML Dub follows. Choosing turns the
    /// source on: picking a library is asking for it.
    private func chooseLibrary() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = [.xml]
        panel.prompt = "Follow"
        panel.message = "Choose the Apple Music library XML Dub should follow."
        if let current = model.itunesLibraryLocation?.path {
            panel.directoryURL = URL(fileURLWithPath: current).deletingLastPathComponent()
        }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        model.chooseItunesLibrary(url.path)
        if !isOn { isOn = true }
        onLocationChange()
    }
}
