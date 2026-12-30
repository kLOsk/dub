//
//  WaveformAppModelGuide.swift
//  Dub
//

import DubCore
import Foundation

extension WaveformAppModel {

    /// The tune Dub comes with; `nil` once the DJ has thrown it out.
    func ownTune() async -> LibraryTrack? {
        guard libraryModel.libraryIsOpen else { return nil }
        let library = self.library
        return await Task.detached(priority: .userInitiated) {
            try? library.search(query: "Speaker Box", limit: 20)
                .first { $0.title == "Speaker Box" && $0.artist == "Dub" }
        }.value
    }

    /// Onto deck A by way of the library's selection, as Space does it: that
    /// is where a deck has the track's key and grid from.
    func loadOwnTune(_ tune: LibraryTrack) async -> Bool {
        selectLibraryTrack(tune.id, snapshot: tune)
        guard let file = librarySelection.browserSelection else { return false }
        return await loadTrack(side: .a, url: file)
    }
}
