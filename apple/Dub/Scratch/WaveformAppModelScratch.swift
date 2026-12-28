//
//  WaveformAppModelScratch.swift
//  Dub
//
//  The model's side of the scratch record: how a pad's sample is pressed, and
//  what stays on show of the tune it parks. The gesture itself is
//  `toggleQuickScratch`.
//

import DubCore
import Foundation

/// What the deck shows of the tune under a scratch, taken as it was parked:
/// from then on the engine speaks of the sample.
struct ScratchTune {
    var grid: ScratchTuneGrid?
    var map: [OverviewBucket]

    @MainActor
    init(engine: DubEngine, side: DeckSide) {
        grid = ScratchTuneGrid(engine.beatGrid(deckIdx: side.ffiDeckIdx))
        map = TrackOverviewView.map(engine: engine, deckIdx: side.ffiDeckIdx)
    }
}

extension WaveformAppModel {
    /// Press slot `index`'s sample as its pad has it. A deck scratching it
    /// goes over to the new one under the needle.
    func pressSample(_ index: Int) {
        guard isRunning, let pressing = sampleBank.pressing(index) else { return }
        let engine = engine
        let name = sampleBank.label(index) ?? ""
        let pad = sampleBank.quickScratchTag(index) ?? 0
        let color = sampleBank.color(index)
        scratchPresses.async { [weak self] in
            let record = try? engine.samplerPress(
                slot: UInt64(index), everyTurn: pressing.everyTurn, semitones: Int32(pressing.tone))
            guard let record else { return }
            // Its label is ready before the pad is hit.
            _ = ScratchLabel.sheet(name: name, secs: record.soundSecs, seed: pad, color: color)
            let printed = ScratchPrint(engine.samplerPrint(slot: UInt64(index)))
            Task { @MainActor in self?.readScratchRecords(of: index) }
            ScratchCover.drawing.async {
                let cover = ScratchCover.image(printed)
                Task { @MainActor in self?.scratchCovers[index] = cover }
                ScratchCover.warm()
            }
        }
    }

    private func readScratchRecords(of slot: Int) {
        for side in [DeckSide.a, .b] {
            var deck = state(for: side)
            guard deck.quickScratch?.slot == slot, deck.quickScratch?.record != nil,
                let record = engine.quickScratchRecord(deckIdx: side.ffiDeckIdx),
                record != deck.quickScratch?.record
            else { continue }
            deck.quickScratch?.record = record
            setState(deck, for: side)
        }
    }

    /// EVERY TURN on the deck's record: the sound comes back each time the
    /// platter does, or plays once like a track. Kept with the pad.
    func toggleScratchEveryTurn(_ side: DeckSide) {
        guard let scratch = state(for: side).quickScratch, let record = scratch.record else { return }
        sampleBank.setEveryTurn(
            !(sampleBank.pressing(scratch.slot)?.everyTurn ?? record.everyTurn), for: scratch.slot)
    }

    /// TONE, in semitones: deeper is slower and longer, as on a record.
    func changeScratchTone(_ side: DeckSide, by steps: Int) {
        guard let scratch = state(for: side).quickScratch, scratch.record != nil else { return }
        sampleBank.setTone(
            (sampleBank.pressing(scratch.slot)?.tone ?? 0) + steps, for: scratch.slot)
    }
}
