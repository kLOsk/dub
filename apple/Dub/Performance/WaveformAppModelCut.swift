//
//  WaveformAppModelCut.swift
//  Dub
//
//  Cutting a sample out of the track on Prep's deck: mark a piece on the
//  still strip, hear it go round, put it on a pad. The piece is heard as the
//  deck's own loop, so what goes round is what gets cut.
//

import DubCore
import Foundation

extension WaveformAppModel {

    var canCutSample: Bool {
        isRunning && engineMode == .prep && deckA.hasTrack && !deckA.isLoading
            && ![.capture, .review, .encoding].contains(ripPhase)
    }

    func beginSampleCut() {
        guard canCutSample, !isCuttingSample else { return }
        let at = engine.positionSnapshot(deckIdx: 0)
        guard at.durationSecs > 0 else { return }
        let loop = at.loopActive && at.loopOutSecs > at.loopInSecs
            ? at.loopInSecs...at.loopOutSecs : nil
        sampleCutter.begin(
            SampleCut(
                durationSecs: at.durationSecs, beats: engine.beatGrid(deckIdx: 0).beats,
                playhead: at.elapsedSecs, isPlaying: deckA.isPlaying, loop: loop),
            cameFromSecs: at.elapsedSecs)
        isCuttingSample = true
        loopTheCut()
    }

    /// Done, or never mind: the strip moves again and the playhead is back
    /// where it stood. `goBack` is off where the deck has gone on to
    /// something else already.
    func endSampleCut(goBack: Bool = true) {
        guard isCuttingSample else { return }
        let home = sampleCutter.cameFromSecs
        isCuttingSample = false
        sampleCutter.end()
        guard goBack, isRunning else { return }
        if deckA.isPlaying { pause(side: .a) }
        try? engine.clearLoop(deckIdx: 0)
        exitLoop(.a)
        seekDeck(side: .a, absoluteSecs: home)
    }

    // MARK: Hearing it

    func toggleCutHearing() {
        guard isCuttingSample, let cut = sampleCutter.cut else { return }
        if deckA.isPlaying {
            pause(side: .a)
            seekDeck(side: .a, absoluteSecs: cut.inSecs)
        } else {
            seekDeck(side: .a, absoluteSecs: cut.inSecs)
            play(side: .a)
        }
    }

    /// The piece has changed under a hand that is still on it.
    func loopTheCut() {
        guard isCuttingSample, let cut = sampleCutter.cut else { return }
        try? engine.setManualLoop(deckIdx: 0, inSecs: cut.inSecs, outSecs: cut.outSecs)
    }

    /// The hand has let go: hear what it changed. The end is heard running
    /// into the start, which is where a loop trips.
    func cutChanged(_ edge: SampleCut.Edge) {
        loopTheCut()
        guard deckA.isPlaying, let cut = sampleCutter.cut else { return }
        let from = edge == .start ? cut.inSecs : max(cut.inSecs, cut.outSecs - Self.cutTailSecs)
        seekDeck(side: .a, absoluteSecs: from)
    }

    private static let cutTailSecs = 0.8

    /// Take the piece somewhere else in the track. `false` when nothing is
    /// being cut, and the press means what it always does.
    func cutStarts(at secs: Double, side: DeckSide) -> Bool {
        guard isCuttingSample, side == .a else { return false }
        sampleCutter.change { $0.restart(at: secs) }
        cutChanged(.start)
        return true
    }

    // MARK: Keeping it

    /// Cut the piece and put it on pad `index`, over what was there.
    func putCut(on index: Int) {
        writeCut { [weak self] url in
            guard let self else { return }
            setSampleSlot(index, url: url)
            renameSampleSlot(index, to: url.deletingPathExtension().lastPathComponent)
            endSampleCut()
        }
    }

    /// Cut the piece into the crate and stay for the next one.
    func keepCut() {
        writeCut { [weak self] url in
            self?.sampleCutter.keptName = url.deletingPathExtension().lastPathComponent
        }
    }

    private func writeCut(then done: @escaping @MainActor (URL) -> Void) {
        guard isCuttingSample, !sampleCutter.isWriting, let cut = sampleCutter.cut else { return }
        let engine = self.engine
        let name = deckA.trackTitle ?? deckA.displayName ?? "Sample"
        sampleCutter.isWriting = true
        Task {
            let written = await Task.detached(priority: .userInitiated) {
                Result {
                    try engine.cutSample(
                        deckIdx: 0, inSecs: cut.inSecs, outSecs: cut.outSecs, name: name)
                }
            }.value
            sampleCutter.isWriting = false
            switch written {
            case let .success(path):
                done(URL(fileURLWithPath: path))
                listCut(path)
            case let .failure(error):
                surfaceError(
                    (error as? EngineError).map(describe) ?? error.localizedDescription)
            }
        }
    }

    /// The pad plays without the library; this is so the piece is found
    /// again after something else took its pad.
    private func listCut(_ path: String) {
        guard libraryModel.libraryIsOpen else { return }
        let library = self.library
        Task {
            let listed = await Task.detached(priority: .utility) {
                Result { try library.keepSample(path: path) }
            }.value
            if case let .failure(error) = listed {
                surfaceError(
                    "The sample is cut, but not listed in My Samples: \(error.localizedDescription)")
            }
            reloadCrates()
            libraryModel.crateContentGeneration &+= 1
        }
    }
}
