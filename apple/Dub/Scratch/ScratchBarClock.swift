//
//  ScratchBarClock.swift
//  Dub
//
//  Where the tune under a scratch is in its bar. The tune is what plays on
//  the other deck, or the one parked under the scratch, which goes on
//  unheard; with neither, or no beat grid on it, the clock on the wall.
//

import DubCore
import Foundation
import QuartzCore
import os

/// The beats of a tune, as the scratch line counts by them.
struct ScratchTuneGrid: Equatable, Sendable {
    var beats: [Double]
    var beatsPerBar: Int
    var barPhase: Int

    init(beats: [Double], beatsPerBar: Int = 4, barPhase: Int = 0) {
        self.beats = beats
        self.beatsPerBar = beatsPerBar
        self.barPhase = barPhase
    }

    init?(_ grid: BeatGrid) {
        guard grid.beats.count > 1, grid.beatsPerBar > 0 else { return nil }
        beats = grid.beats
        beatsPerBar = Int(grid.beatsPerBar)
        barPhase = Int(grid.barPhase)
    }

    /// The bar `secs` is in, and how far into it. The first and the last beat
    /// go on past the ends of the tune.
    func bars(at secs: Double) -> Double {
        guard let first = beats.first, let last = beats.last, beats.count > 1 else { return 0 }
        let beat: Double
        if secs <= first {
            beat = (secs - first) / (beats[1] - first)
        } else if secs >= last {
            beat = Double(beats.count - 1) + (secs - last) / (last - beats[beats.count - 2])
        } else {
            var low = 0
            var high = beats.count - 1
            while high - low > 1 {
                let middle = (low + high) / 2
                if beats[middle] <= secs { low = middle } else { high = middle }
            }
            beat = Double(low) + (secs - beats[low]) / (beats[high] - beats[low])
        }
        return (beat - Double(barPhase)) / Double(beatsPerBar)
    }
}

/// Asked once a frame, on the render thread.
final class ScratchBarClock: @unchecked Sendable {
    struct Now: Equatable {
        var bars: Double
        /// Beats to the bar, 0 with nothing to count by.
        var beats: Int
        /// Seconds on a clock that never stops.
        var secs: Double
    }

    /// Without a beat to go by, the line takes this long across.
    static let plainSecs = 2.0

    private let engine: DubEngine?
    private let deckIdx: UInt64
    private let parked: ScratchTuneGrid?
    private let fixed: ((UInt64?) -> Now)?

    private let otherGrid = OSAllocatedUnfairLock<ScratchTuneGrid?>(initialState: nil)
    private var otherSeen: UInt64?
    private var ghost: (secs: Double, at: Double)?
    private var ghostMoves = false

    init(engine: DubEngine, deckIdx: UInt64, parked: ScratchTuneGrid?) {
        self.engine = engine
        self.deckIdx = deckIdx
        self.parked = parked
        fixed = nil
    }

    /// A clock that says what it is told, for the tests.
    init(_ now: @escaping (UInt64?) -> Now) {
        engine = nil
        deckIdx = 0
        parked = nil
        fixed = now
    }

    func now(hostTimeNs: UInt64?) -> Now {
        if let fixed { return fixed(hostTimeNs) }
        let secs = hostTimeNs.map { Double($0) / 1e9 } ?? CACurrentMediaTime()
        guard let engine else { return Now(bars: secs / Self.plainSecs, beats: 0, secs: secs) }
        if let bars = onTheOtherDeck(engine, hostTimeNs) { return Now(bars: bars.0, beats: bars.1, secs: secs) }
        if let bars = parkedUnderneath(engine, secs) { return Now(bars: bars.0, beats: bars.1, secs: secs) }
        return Now(bars: secs / Self.plainSecs, beats: 0, secs: secs)
    }

    private func onTheOtherDeck(_ engine: DubEngine, _ at: UInt64?) -> (Double, Int)? {
        let other: UInt64 = deckIdx == 0 ? 1 : 0
        let info = at.map { engine.positionSnapshotAtHostTime(deckIdx: other, hostTimeNs: $0) }
            ?? engine.positionSnapshot(deckIdx: other)
        guard info.hasTrack, info.isPlaying else { return nil }
        // The grid's own call takes the engine's lock, which the main thread
        // may hold: fetched beside the render thread, when it has changed.
        let generation = engine.beatGridGeneration(deckIdx: other)
        if otherSeen != generation {
            otherSeen = generation
            otherGrid.withLock { $0 = nil }
            DispatchQueue.global(qos: .userInitiated).async { [otherGrid] in
                let grid = ScratchTuneGrid(engine.beatGrid(deckIdx: other))
                otherGrid.withLock { $0 = grid }
            }
        }
        guard let grid = otherGrid.withLock({ $0 }) else { return nil }
        return (grid.bars(at: info.playheadSecsUnclamped), grid.beatsPerBar)
    }

    /// The engine says where the parked tune is once a block; between two of
    /// them it goes on at its own speed.
    private func parkedUnderneath(_ engine: DubEngine, _ now: Double) -> (Double, Int)? {
        guard let parked else { return nil }
        let secs = engine.deckTelemetry(deckIdx: deckIdx).quickScratchParkedSecs
        if let ghost {
            if secs != ghost.secs {
                ghostMoves = true
                self.ghost = (secs, now)
            } else if now - ghost.at > 0.2 {
                ghostMoves = false
            }
        } else {
            ghost = (secs, now)
        }
        guard ghostMoves, let ghost else { return nil }
        return (parked.bars(at: ghost.secs + min(now - ghost.at, 0.05)), parked.beatsPerBar)
    }
}
