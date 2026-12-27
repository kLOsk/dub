//
//  WaveformAppModelKeys.swift
//  Dub
//
//  Dub's first key detector was wrong on five songs in six (2026-12-26), and
//  Matching goes by the key. Songs that still have a key from it are heard
//  again, one after the other, while nothing plays.
//

import DubCore
import Foundation

extension WaveformAppModel {
    /// How long it has to be quiet before a song is decoded.
    private static let quietBeforeSecs: TimeInterval = 20
    /// The list is read again after this many, not after every one.
    private static let showEvery = 20

    func renewOldKeys() {
        let library = self.library
        Task.detached(priority: .utility) { [weak self] in
            var done = 0
            while true {
                try? await Task.sleep(nanoseconds: 500_000_000)
                guard let ready = await self?.canHearKeys else { return }
                guard ready else { continue }
                guard let renewed = try? library.renewNextKey() else { break }
                done += 1
                await self?.show(renewed, inList: done % Self.showEvery == 0)
            }
            guard done > 0 else { return }
            await self?.keysAreRenewed()
        }
    }

    private var canHearKeys: Bool {
        !hasMusic && stageAwake.quietSecs() >= Self.quietBeforeSecs
            && libraryModel.analysisInFlightCount == 0 && libraryModel.analysisBatchTotal == 0
            && !libraryModel.libraryImportInProgress
    }

    private func show(_ renewed: RenewedKey, inList: Bool) {
        libraryModel.keysToHear = Int(renewed.left)
        if inList { libraryModel.analysisGeneration &+= 1 }
        guard let key = renewed.camelot else { return }
        for side in [DeckSide.a, .b] {
            var deck = state(for: side)
            guard deck.loadedLibraryTrackId == renewed.trackId, deck.key != key else { continue }
            deck.key = key
            setState(deck, for: side)
        }
    }

    private func keysAreRenewed() {
        libraryModel.keysToHear = 0
        libraryModel.analysisGeneration &+= 1
    }
}
