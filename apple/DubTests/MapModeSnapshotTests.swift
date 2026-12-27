//
//  MapModeSnapshotTests.swift
//  DubTests
//
//  Map mode (M18): MAP on, every bindable control draws its cap and a
//  ring, the clicked one pulses and asks for a key. The mode reaches the
//  value-driven views as an environment value, which is what a snapshot
//  sets here — no model, no key events.
//
//  First run records new references and reports them as failures; the
//  committed PNGs make subsequent runs pass. Re-record intentionally
//  with `record: true` on a specific assertion.
//

import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

final class MapModeSnapshotTests: XCTestCase {

    private func snap(
        _ view: some View,
        width: CGFloat,
        height: CGFloat,
        named name: String,
        file: StaticString = #filePath,
        testName: String = #function,
        line: UInt = #line
    ) {
        let sized = view.frame(width: width, height: height)
        let host = NSHostingView(rootView: sized)
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(
            of: host, as: .image(perceptualPrecision: 0.98), named: name,
            file: file, testName: testName, line: line)
    }

    /// The bar with MAP on and the siren's TWO-TONE key armed: the six other
    /// keys and every loaded tile ring dashed with their caps (two bound,
    /// the rest `—`), TWO-TONE solid and asking. `motion` is off so the
    /// armed ring holds one phase.
    func test_rackBar_mapMode_sirenKeyArmed() {
        var state = GlobalRackBarState.fixture(focus: .a)
        state.siren?.legends = ["Z", "", "", "", "B", "", ""]
        state.sampler.slots[0].legend = "A"
        let mapping = DubMapping(armed: .sirenPreset(3), revision: 1, motion: false)
        snap(
            GlobalRackBar(state: state)
                .background(DubColor.surface0)
                .environment(\.dubMapping, mapping),
            width: 1440, height: DubLayout.rackBarHeight,
            named: "rack-bar-map-armed")
    }

    /// Map mode off, keys bound: the caps print on the siren keys and the
    /// tile, and nothing else about the bar changes.
    func test_rackBar_boundCaps_mapModeOff() {
        var state = GlobalRackBarState.fixture(focus: .a)
        state.siren?.legends = ["Z", "X", "C", "V", "B", "N", "M"]
        state.sampler.slots[0].legend = "A"
        state.sampler.slots[1].legend = "S"
        snap(
            GlobalRackBar(state: state).background(DubColor.surface0),
            width: 1440, height: DubLayout.rackBarHeight,
            named: "rack-bar-bound-caps")
    }

    /// A deck column with MAP on and LOOP armed: one cap on every pad, the
    /// mode's own — the pads' own caps step aside.
    func test_deckColumn_mapMode_loopArmed() {
        let mapping = DubMapping(armed: .loopToggle(.a), revision: 1, motion: false)
        snap(
            DeckColumn(
                state: .loadedFixture(side: .a)
            ) { DubColor.surface0.frame(height: DubLayout.deckColumnOverviewHeight) }
                .environment(\.dubMapping, mapping),
            width: 641, height: 436, named: "deck-column-map-armed")
    }

    /// Map mode with a MIDI controller plugged in: a pad on LOOP, its cap
    /// beside the key's; the one mapped a moment ago says it is a GATE;
    /// ECHO OUT is armed, and asks for either.
    func test_deckColumn_mapMode_midi() throws {
        try withMidiMap {
            let mapping = DubMapping(
                armed: .echoOut(.a), revision: 1, hasMidi: true, learned: .loopToggle(.a), motion: false)
            snap(
                DeckColumn(
                    state: .loadedFixture(side: .a)
                ) { DubColor.surface0.frame(height: DubLayout.deckColumnOverviewHeight) }
                    .environment(\.dubMapping, mapping),
                width: 641, height: 436, named: "deck-column-map-midi")
        }
    }

    /// Over the strip there are two to map, the BPM and the key: free, armed
    /// and carrying what is on them.
    func test_tempoHeader_mapMode() throws {
        try withMidiMap([:]) {
            DubKeymapStore.shared.bind(.tapTempo(.b), to: DubKeyChord(code: 0x7D, legend: "↓"))
            DubKeymapStore.shared.bind(.keyLock(.b), to: DubKeyChord(code: 0x28, legend: "K"))
            let free = DubMapping(armed: .loadInto(.a), revision: 1, motion: false)
            let armed = DubMapping(armed: .keyLock(.a), revision: 1, motion: false)
            snap(
                HStack(spacing: 60) {
                    DeckTempoHeader(state: .fixture()).environment(\.dubMapping, free)
                    DeckTempoHeader(state: .fixture()).environment(\.dubMapping, armed)
                    DeckTempoHeader(state: .fixture(side: .b, keyLock: true)).environment(\.dubMapping, free)
                }
                .padding(DubSpacing.xl)
                .background(DubColor.waveformLane),
                width: 528, height: 110, named: "tempo-header-map")
        }
    }

    /// The smallest of them: jump to start, free, armed and mapped to a key.
    func test_jumpToStart_mapMode() throws {
        try withMidiMap([:]) {
            DubKeymapStore.shared.bind(.toStart(.b), to: DubKeyChord(code: 0x73, legend: "↖"))
            let mapping = DubMapping(armed: .loadInto(.a), revision: 1, hasMidi: true, motion: false)
            let armed = DubMapping(armed: .toStart(.a), revision: 1, hasMidi: true, motion: false)
            let button = OverviewJumpToStart(height: DubLayout.deckColumnOverviewHeight, enabled: true) {}
            snap(
                HStack(spacing: 60) {
                    button.mappable(.toStart(.a)).environment(\.dubMapping, mapping)
                    button.mappable(.toStart(.a)).environment(\.dubMapping, armed)
                    button.mappable(.toStart(.b)).environment(\.dubMapping, mapping)
                }
                .padding(DubSpacing.md)
                .background(DubColor.surface1),
                width: 260, height: 90, named: "jump-to-start-map")
        }
    }

    /// On an X1 the caps print what stands beside its buttons, down to the
    /// smallest control on the deck, and there is no GATE or LATCH to ask.
    func test_deckColumn_mapMode_x1() throws {
        func x1(_ name: String) throws -> MidiBinding {
            let button = try XCTUnwrap(KontrolLayout.x1.buttons.first { $0.name.whole == name }, name)
            return MidiBinding(control: KontrolLayout.x1.control(button.number), style: .gate)
        }
        let map: [DubAction: MidiBinding] = [
            .loopToggle(.a): try x1("L IN"), .loopSize(.a, 3): try x1("L OUT"),
            .loopScale(.a, double: false): try x1("L BEAT◂"), .loopScale(.a, double: true): try x1("L BEAT▸"),
            .deckCue(.a, 0): try x1("L CUE"), .deckCue(.a, 1): try x1("L CUP"),
            .keyLock(.a): try x1("L SYNC"), .echoOut(.a): try x1("FX1 ON"), 
            .quickScratch(.a, 0): try x1("L PLAY"), .tapTempo(.a): try x1("SHIFT"),
        ]
        try withMidiMap(map) {
            let mapping = DubMapping(revision: 1, hasMidi: true, learned: .loopToggle(.a), motion: false)
            snap(
                DeckColumn(
                    state: .loadedFixture(side: .a)
                ) { DubColor.surface0.frame(height: DubLayout.deckColumnOverviewHeight) }
                    .environment(\.dubMapping, mapping),
                width: 641, height: 436, named: "deck-column-map-x1")
        }
    }

    /// The maps the X1 and the F1 come with, on a deck and on the rack bar.
    func test_mapMode_comesWithAMap() throws {
        let mapping = DubMapping(revision: 1, hasMidi: true, motion: false)
        try withMidiMap([:]) {
            DubKeymapStore.shared.controllers = [KontrolLayout.x1.device]
            snap(
                DeckColumn(
                    state: .loadedFixture(side: .b)
                ) { DubColor.surface0.frame(height: DubLayout.deckColumnOverviewHeight) }
                    .environment(\.dubMapping, mapping),
                width: 641, height: 436, named: "deck-column-map-x1-given")
            DubKeymapStore.shared.controllers = [KontrolLayout.f1.device]
            snap(
                GlobalRackBar(state: .fixture(focus: .a))
                    .background(DubColor.surface0)
                    .environment(\.dubMapping, mapping),
                width: 1440, height: DubLayout.rackBarHeight, named: "rack-bar-map-f1-given")
        }
    }

    /// The siren's DUB can be mapped to a knob, and asks for one.
    func test_rackBar_mapMode_midiKnob() throws {
        try withMidiMap {
            let mapping = DubMapping(armed: .knob(.sirenDub), revision: 1, hasMidi: true, motion: false)
            snap(
                GlobalRackBar(state: .fixture(focus: .a))
                    .background(DubColor.surface0)
                    .environment(\.dubMapping, mapping),
                width: 1440, height: DubLayout.rackBarHeight, named: "rack-bar-map-midi")
        }
    }

    /// A map of its own for `body`, never the DJ's.
    private func withMidiMap(_ map: [DubAction: MidiBinding]? = nil, _ body: () -> Void) throws {
        let saved = DubKeymapStore.shared, suite = "dub.tests.midimap.\(UUID().uuidString)"
        let store = DubKeymapStore(defaults: try XCTUnwrap(UserDefaults(suiteName: suite)))
        DubKeymapStore.shared = store
        defer {
            DubKeymapStore.shared = saved
            UserDefaults(suiteName: suite)?.removePersistentDomain(forName: suite)
        }
        func pad(_ n: UInt8) -> MidiBinding {
            MidiBinding(control: MidiControl(device: "Pad", kind: .note, channel: 0, number: n), style: .gate)
        }
        let pads: [DubAction: MidiBinding] = [
            .loopToggle(.a): pad(36), .keyLock(.a): pad(37), .sirenPreset(0): pad(38),
        ]
        for (action, binding) in map ?? pads { store.bind(action, to: binding) }
        body()
    }

    /// The status strip's MAP button, off and on.
    func test_statusStrip_mapButton() {
        let base = StatusStripState(
            engineVersion: "0.0.1", sampleRate: 48_000, isRunning: true,
            clockText: "21:47", power: PowerState(isCharging: true, percent: 87),
            lastError: nil)
        var on = base
        on.mapMode = true
        snap(
            VStack(spacing: 1) {
                StatusStrip(state: base, openPreferences: nil, openAbout: nil)
                StatusStrip(state: on, openPreferences: nil, openAbout: nil)
            },
            width: 900, height: DubLayout.statusStripHeight * 2 + 1,
            named: "map-button-off-on")
    }
}
