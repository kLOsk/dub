//
//  GuideMusicPage.swift
//  Dub
//

import AppKit
import DubCore
import SwiftUI

struct GuideMusicPage: View {
    @ObservedObject var model: WaveformAppModel
    @ObservedObject var libraryModel: LibraryAppModel
    let art: GuideArt

    @State private var locations: [LibrarySourceLocation] = []
    @State private var folder = GuideMusic.Folder.none

    var body: some View {
        let music = self.music
        GuidePage(title: "Your music", lead: GuideMusic.lead) {
            GuideCrate(art: art, bins: music.bins, onSwitch: turn, onFolder: addFolder)
        } content: {
            GuideLines(lines: music.lines)
        }
        .onAppear { locations = model.discoveredSourceLocations() }
        // Back from Music or rekordbox, where they were sent to share it.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            locations = model.discoveredSourceLocations()
        }
        .onChange(of: model.seratoImportEnabled) { _ in model.sourceSwitched(.serato) }
        .onChange(of: model.traktorImportEnabled) { _ in model.sourceSwitched(.traktor) }
        .onChange(of: model.rekordboxImportEnabled) { _ in model.sourceSwitched(.rekordbox) }
        .onChange(of: model.itunesImportEnabled) { _ in model.sourceSwitched(.itunes) }
    }

    private var music: GuideMusic {
        GuideMusic(
            apps: GuideMusic.order.map { kind in
                GuideMusic.App(
                    kind: kind,
                    isFound: locations.first { $0.kind == kind.sourceTag }?.exists == true,
                    isOn: model[keyPath: Self.enabled(kind)],
                    tracks: libraryModel.importedSources.first { $0.kind == kind }?.trackCount ?? 0)
            },
            isReading: libraryModel.libraryImportInProgress,
            folder: folder)
    }

    private static func enabled(_ kind: ImportedSourceKind) -> ReferenceWritableKeyPath<WaveformAppModel, Bool> {
        switch kind {
        case .serato: return \.seratoImportEnabled
        case .traktor: return \.traktorImportEnabled
        case .rekordbox: return \.rekordboxImportEnabled
        case .itunes: return \.itunesImportEnabled
        }
    }

    private func turn(_ kind: ImportedSourceKind, _ on: Bool) {
        model[keyPath: Self.enabled(kind)] = on
    }

    private func addFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Add"
        panel.message = "Choose a folder of audio files to add to the library."
        guard panel.runModal() == .OK, let url = panel.url else { return }
        libraryModel.lastImportSummary = nil
        folder = .reading
        Task { @MainActor in
            await model.importLibraryFolder(url)
            let read = libraryModel.lastImportSummary
            // Tracks Dub had already count: they are in, which is what was asked.
            folder = .added(read.map { Int($0.added + $0.merged + $0.refreshed + $0.siblingVersions) } ?? 0)
        }
    }
}
