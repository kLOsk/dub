//
//  RigStore.swift
//  Dub
//
//  The DUB FX rig at work: which deck it stands on, what it is set to, and
//  every hand on it passed to the engine. Its own object, not state on the
//  model or a deck (see `ModelStores.swift`): a knob being turned changes it
//  at the mouse's rate, and only the table watches it.
//

import Combine
import DubCore
import Foundation

@MainActor
final class RigStore: ObservableObject {
    /// The deck that is the rig; `nil` when none is.
    @Published private(set) var side: DeckSide?
    @Published private(set) var controls = RigControls()
    /// HOLD is down. The record swap holds the echo too, and is `change`.
    @Published private(set) var held = false
    /// Where a record swap is, as the engine has it.
    @Published private(set) var change: RigChange = .playing
    /// Siren keys that are down, whoever pressed them.
    @Published var sirenDown: Set<Int> = []
    /// The tempo the echo keeps, in BPM; `nil` without one, and the echo
    /// keeps the last.
    private(set) var bpm: Double?
    /// The tempo tapped on TAP, for a record that has none of its own.
    private(set) var tappedBpm: Double?

    private let engine: DubEngine
    private var taps: [TimeInterval] = []

    init(engine: DubEngine) {
        self.engine = engine
    }

    // MARK: Coming and going

    /// The rig stands on `deck` now. What it was set to is still set; every
    /// box starts switched off and nothing is held, so taking the deck over
    /// is not itself a sound.
    func enter(on deck: DeckSide) {
        controls.on = []
        held = false
        change = .playing
        sirenDown = []
        side = deck
        for move in controls.allMoves { send(move) }
        send(.hold(on: false))
        pushTrim()
        try? engine.samplerSetLevel(level: Float(controls.loudLevel))
        if let bpm { pushBeat(bpm) }
    }

    func leave() {
        guard side != nil else { return }
        side = nil
        held = false
        change = .playing
        sirenDown = []
        try? engine.samplerSetLevel(level: 1)
    }

    // MARK: Hands

    func turn(_ knob: RigKnob, to position: Double) {
        var next = controls
        next.set(knob, to: position)
        guard next != controls else { return }
        controls = next
        switch knob {
        case .trim: pushTrim()
        case .padsLoud: try? engine.samplerSetLevel(level: Float(next.loudLevel))
        default: if let move = next.move(knob) { send(move) }
        }
    }

    /// Back to where a new rig has it.
    func reset(_ knob: RigKnob) {
        turn(knob, to: RigControls().position(knob))
    }

    /// Bass Bin one click up or down, from a key.
    func stepBin(up: Bool) {
        let step = controls.binStep + (up ? 1 : -1)
        turn(.binStep, to: Double(step) / Double(RigControls.lastStep))
    }

    func toggle(_ box: RigBox) {
        let on = !controls.on.contains(box)
        if on { controls.on.insert(box) } else { controls.on.remove(box) }
        send(.switch(of: box, on: on))
    }

    func toggleTopsOut() {
        controls.topsOut.toggle()
        send(controls.binMove)
    }

    func toggleHead(_ i: Int) {
        controls.toggleHead(i)
        send(controls.tripMove)
    }

    func choose(_ source: RigSource) {
        controls.source = source
        send(.source(source: source))
    }

    func nextSource() {
        choose(controls.source == .record ? .send : controls.source == .send ? .mic : .record)
    }

    func hitTank() { send(.hitTank(level: 1)) }

    func toggleHold() {
        held.toggle()
        send(.hold(on: held))
    }

    /// CHANGE RECORD: the echo takes the room on the next beat, the next
    /// record is cued on the mixer, and the second press lets the echo go.
    func changeRecord() {
        guard let side else { return }
        try? engine.rigChangeRecord(deckIdx: side.ffiDeckIdx)
        readChange()
    }

    func tap(at now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        taps.append(now)
        taps.removeAll { now - $0 > 8 }
        guard let bpm = TapTempo.bpm(taps) else { return }
        tappedBpm = bpm
        keepTime(with: bpm, exact: true)
    }

    // MARK: The engine

    /// On every poll of the decks: the tempo the record is heard at (`nil`
    /// when nobody knows), and where the swap has got to.
    func poll(recordBpm: Double?) {
        guard side != nil else { return }
        if let bpm = recordBpm ?? tappedBpm { keepTime(with: bpm, exact: false) }
        readChange()
    }

    /// The echo follows the platter's pitch, but not its flutter: a tempo
    /// that moves on its own is passed on past 0.05 %.
    private func keepTime(with next: Double, exact: Bool) {
        guard next.isFinite, next > 0 else { return }
        if let bpm, !exact, abs(next - bpm) < bpm * 0.0005 { return }
        bpm = next
        pushBeat(next)
    }

    private func readChange() {
        guard let side else { return }
        follow(engine.rigState(deckIdx: side.ffiDeckIdx).change)
    }

    /// The swap has got to `now`. The press that ends it also takes the new
    /// record off the echo and lets go of HOLD, so their lamps go out.
    func follow(_ now: RigChange) {
        guard now != change else { return }
        if change.holdsTheRoom, now == .playing {
            controls.on.remove(.roundTrip)
            held = false
        }
        change = now
    }

    private func pushBeat(_ bpm: Double) { send(.beat(secs: 60 / bpm)) }

    private func pushTrim() {
        guard let side else { return }
        try? engine.setFxInputTrim(deckIdx: side.ffiDeckIdx, db: Float(controls.trimDb))
    }

    private func send(_ move: RigMove) {
        guard let side else { return }
        try? engine.rigMove(deckIdx: side.ffiDeckIdx, to: move)
    }
}

extension RigChange {
    /// The echo is all the room hears of the record.
    var holdsTheRoom: Bool { self == .holding || self == .cueing }
}
