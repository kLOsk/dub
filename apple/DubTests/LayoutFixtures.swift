//
//  LayoutFixtures.swift
//  DubTests
//
//  Named state fixtures for the layout suites.
//
//  These exist because the old pad baseline rendered `PerformancePadsView`
//  with the *struct's* defaults, where `sirenEnabled` was false — a
//  configuration the app never runs. The test was green while the real
//  column overflowed its pane by ~144 pt and spilled behind the FX bar.
//
//  A fixture named for what production actually does is harder to drift
//  from than a default value, so tests take these rather than relying on
//  whatever a memberwise initialiser happens to leave unset.
//

@testable import Dub
import DubCore
import SwiftUI

extension PerformancePadsState {
    /// What the model produces at the shipping Preferences defaults:
    /// echo-out on, two cues set and a 2-bar loop running.
    static var shippingDefault: PerformancePadsState {
        PerformancePadsState(
            cues: [12.0, nil, 48.5, nil],
            activeLoopBars: 2,
            loopEngaged: true,
            loopInArmed: false,
            echoEnabled: true,
            echoEngaged: false)
    }
}

extension DeckColumnState {
    /// A loaded, playing deck with all eight cues named — the tallest the
    /// column gets in a shipping configuration.
    static func loadedFixture(side: DeckSide) -> DeckColumnState {
        DeckColumnState(
            side: side,
            header: DeckColumnHeader(DeckHeaderState(
                isLive: true, source: .file,
                trackTitle: "Baddadan (extended mix) (feat. IRah, Flowdan)",
                trackArtist: "Chase & Status",
                bpm: 176.0, pitchPercent: -1.2, timecodeLockState: 1,
                key: "7A", formatChip: "MP3 · 44.1 kHz · stereo",
                timeRow: .remainingOnly,
                isMaster: side == .a, isPlaying: true,
                isPanicPlay: false, useTimecodeToggle: false,
                gridLocked: false, gridDriftQuality: nil)),
            cues: cueFixture(side: side),
            activeLoopBeats: 2, loopEngaged: true,
            loopLegends: side == .a
                ? LoopEngine.Legends(toggle: "W", half: "E", double: "R")
                : LoopEngine.Legends(toggle: "O", half: "U", double: "I"),
            echoEnabled: true, echoEngaged: false,
            hasTrack: true, isPlaying: true,
            scratch: scratchFixture(side: side),
            echoLegend: side == .a ? "T" : "Y")
    }

    /// Eight cues with names of every length, in the default map's keys.
    static func cueFixture(side: DeckSide) -> [CueSlotState] {
        let keys = side == .a ? ["1", "2", "3", "4", "5"] : ["6", "7", "8", "9", "0"]
        let names = [
            "Intro", "First verse", "Hook", "Main drop", nil, "Breakdown", "Second drop", "Outro",
        ]
        let colors = ["pink", "blue", "green", "orange", "purple", "aqua", "yellow", "red"]
        return (0..<8).map {
            CueSlotState(
                index: $0,
                mark: CueMark(
                    positionSecs: Double($0) * 30.1, name: names[$0], color: colors[$0]),
                legend: $0 < keys.count ? keys[$0] : nil)
        }
    }

    static func scratchFixture(side: DeckSide) -> [ScratchPadState] {
        let keys = side == .a ? ["A", "S", "D", "F"] : ["H", "J", "K", "L"]
        let names = ["SCRATCH SENTENCE", "REINTRODUCE", "HORN", "DEEP HORN"]
        return (0..<4).map {
            ScratchPadState(
                pad: $0, name: names[$0], legend: keys[$0], cover: cover(secs: 0.5 + 0.3 * Double($0)))
        }
    }

    /// A made-up sample shape, one per slot.
    static func waveFixture(_ seed: Int, bars: Int = 48) -> [Float] {
        (0..<bars).map { i in
            let x = Double(i)
            return Float(0.15 + 0.8 * abs(sin(x * (0.7 + 0.13 * Double(seed)))) * exp(-x / 40))
        }
    }
}

extension DeckTempoState {
    static func fixture(
        side: DeckSide = .a, bpm: Double? = 173.9, key: String? = "7A", pitch: Double? = -1.2,
        locked: Bool = false, moves: Bool = false, thru: ThruTempoReadout? = nil,
        keyLock: Bool = false, steady: Bool = false
    ) -> DeckTempoState {
        var header = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: bpm == nil ? nil : "Baddadan", trackArtist: "Chase & Status",
            bpm: bpm, pitchPercent: pitch, tempoPitchPercent: 0,
            key: key, formatChip: nil, timeRow: nil,
            isMaster: true, isPlaying: pitch != nil,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: locked, gridDriftQuality: nil)
        header.followingGrid = moves
        header.thruTempo = thru
        header.keyLockOn = keyLock
        header.steadyState = steady ? 2 : 0
        return DeckTempoState(header, side: side, hasTrack: bpm != nil && thru == nil)
    }
}

extension GlobalRackBarState {
    /// A populated bar: the siren box after one shot, its knob part
    /// way up, and three sampler slots loaded — one sounding, one tagged
    /// for Quick Scratch.
    static func fixture(focus: DeckSide) -> GlobalRackBarState {
        GlobalRackBarState(
            siren: SirenRackState(
                output: RackOutputState(focused: focus),
                presetNames: ["Fall", "Wail", "Rise", "Two-Tone", "Pulse", "Snare", "Laser"],
                sounding: false,
                lastShot: 0,
                dubMacro: 0.55,
                echoBeats: 0.75),
            sampler: SampleShelfState(
                slots: [
                    SampleSlotState(
                        index: 0, name: "HORN", wave: DeckColumnState.waveFixture(2), playing: true,
                        progress: 0.4, legend: "Z"),
                    SampleSlotState(
                        index: 1, name: "SCRATCH SENTENCE", wave: DeckColumnState.waveFixture(0),
                        quickScratch: 0, legend: "X"),
                    SampleSlotState(index: 2, legend: "C"),
                    SampleSlotState(index: 3),
                    SampleSlotState(index: 4, name: "Siren Up", fault: .missing("siren-up.wav")),
                    SampleSlotState(index: 5),
                    SampleSlotState(index: 6),
                    SampleSlotState(index: 7),
                ],
                output: RackOutputState(focused: focus)))
    }
}
