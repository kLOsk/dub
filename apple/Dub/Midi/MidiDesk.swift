//
//  MidiDesk.swift
//  Dub
//
//  The controllers on the table and what they are mapped to: in map mode
//  what they say teaches the map, otherwise it plays, and either way their
//  lights show it.
//

import AppKit
import Combine

/// What a controller can get its hands on.
@MainActor
protocol MidiHands: AnyObject {
    var mapMode: Bool { get }
    var mapArmed: DubAction? { get set }
    /// `shift` is the controller's own.
    func press(_ action: DubAction, times: Int, shift: Bool)
    func hold(_ action: DubAction, down: Bool)
    func turn(_ knob: RigKnob, to position: Double)
    /// Where a knob stands, `nil` while there is no such knob on the table.
    func position(of knob: RigKnob) -> Double?
    /// Whether an action's button is lit, `nil` for one that only acts.
    func isLit(_ action: DubAction) -> Bool?
    /// Whether an action would do anything now: a pad with no sample, or a
    /// box with no table to stand on, would not.
    func isThere(_ action: DubAction) -> Bool
    /// The colour an action has in Dub, for a light that can show it.
    func tint(of action: DubAction) -> MidiTint
    /// What is worth two digits now.
    var reading: KontrolReading? { get }
}

@MainActor
final class MidiDesk: ObservableObject {
    /// The controllers plugged in, by name.
    @Published private(set) var devices: [String] = []
    /// The control mapped last, whose cap says what Dub took it for.
    @Published private(set) var learned: DubAction?

    private weak var hands: MidiHands?
    private let send: ([MidiEvent]) -> Void
    private var port: MidiPort?
    private var kontrols: KontrolPort?
    /// Who is there, from each of the two.
    private var overMidi: [String] = [], overUsb: [String] = []
    private var quitting: AnyCancellable?

    private var learner = MidiLearner()
    private var player = MidiPlayer()
    private var turned: [RigKnob: MidiSteps] = [:]
    private var lights = MidiLights()
    private var rigLights = MidiRigLights()
    /// The map before the last lesson, in case it was a mistake.
    private var before: DubKeymapStore.MidiMap?
    /// Each SHIFT that is held.
    private var shifts: Set<MidiControl> = []

    private let show: (KontrolDigits) -> Void
    private var digits = KontrolDigits.dark
    private var tempo: Int?
    /// The knob in hand, which the digits show for a moment.
    private var turning: (knob: RigKnob, until: TimeInterval)?
    private static let knobShownSecs: TimeInterval = 1.2

    private var store: DubKeymapStore { .shared }

    /// Every SHIFT there is, which is the keyboard's ⇧ until it is mapped.
    private static let shiftKeys = KontrolLayout.shifts + Flx2.shifts

    /// `send` and `show` are for a test to listen in; without them the
    /// lights go out through CoreMIDI and USB.
    init(
        hands: MidiHands?, rig: MidiRig? = nil, send: (([MidiEvent]) -> Void)? = nil, show: @escaping (KontrolDigits) -> Void = { _ in }
    ) {
        self.hands = hands
        var out: ([MidiEvent]) -> Void = { _ in }, digits = show
        self.send = { events in out(events) }
        self.show = { digits($0) }
        if let send {
            out = send
        } else {
            let port = MidiPort(
                rig: rig,
                heard: { [weak self] events, now in self?.hear(events, at: now) },
                changed: { [weak self] in self?.overMidi = $0; self?.look() })
            let kontrols = KontrolPort(
                heard: { [weak self] events, now in self?.hear(events, at: now) },
                changed: { [weak self] in self?.overUsb = $0; self?.look() })
            self.port = port
            self.kontrols = kontrols
            // Each has its own controllers and leaves the other's alone.
            out = { [weak port, weak kontrols] in
                port?.send($0)
                kontrols?.send($0)
            }
            digits = { [weak kontrols] in kontrols?.show($0) }
        }
    }

    func start() {
        port?.start()
        kontrols?.start()
        quitting = NotificationCenter.default.publisher(for: NSApplication.willTerminateNotification)
            .sink { [weak self] _ in MainActor.assumeIsolated { self?.goDark() } }
    }

    /// Dub is quitting: leave no light on.
    private func goDark() {
        port?.sendNow(lights.show([:]) + rigLights.show([], at: 0))
        kontrols?.goDark()
    }

    // MARK: Coming in

    private func look() { plugged((overMidi + overUsb).sorted()) }

    func plugged(_ now: [String]) {
        let new = Set(now).subtracting(devices), gone = Set(devices).subtracting(now)
        if devices != now { devices = now }
        store.controllers = now
        shifts = shifts.filter { !gone.contains($0.device) }
        // One that comes back has forgotten them.
        digits = .dark
        if new.contains(Flx2.device) { rigLights.forget() }
        carryOut(player.letGo { gone.contains($0.device) })
        lights.forget { new.contains($0.device) || gone.contains($0.device) }
        showLights()
    }

    func hear(_ events: [MidiEvent], at now: TimeInterval) {
        guard let hands else { return }
        for event in events where Self.shiftKeys.contains(event.control) {
            if event.isOn { shifts.insert(event.control) } else { shifts.remove(event.control) }
        }
        if hands.mapMode || hands.mapArmed != nil || learner.isUnsure(at: now) {
            // Only while mapping: it redraws the surface.
            if let last = events.last(where: { $0.control.printed != nil }) { store.inHand = last.control.device }
            for event in events {
                learn(event, at: now)
                player.overhear(event, at: now)
            }
        } else {
            let moves = player.play(events, at: now, map: store.midiMap)
            carryOut(moves)
            for move in moves {
                switch move {
                case .stand(_, let knob, _), .step(let knob, _): turning = (knob, now + Self.knobShownSecs)
                default: break
                }
            }
        }
        let map = store.midiMap
        for event in events {
            if let style = map[event.control]?.style { lights.heard(event, style: style) }
        }
        showLights(at: now)
    }

    // MARK: Mapping

    /// Map mode came or went.
    func mapModeChanged() {
        carryOut(player.letGo())
        learned = nil
        if hands?.mapMode == true { learner.forgetAll() }
        showLights()
    }

    /// A control was clicked, and waits for something on the controller.
    func armed() { learned = nil }

    /// What a control's cap says it is was wrong: a button that lets go is
    /// one that stays in, or the other way round.
    func flip(_ action: DubAction) {
        guard let binding = store.midi(for: action), binding.canFlip else { return }
        learner.forget(binding.control)
        store.restyle(binding.control, binding.style == .gate ? .latch : .gate)
    }

    private func learn(_ event: MidiEvent, at now: TimeInterval) {
        let armed = hands?.mapArmed
        if let verdict = learner.hear(event, at: now, armed: armed) {
            settle(verdict, new: armed != nil)
        } else if armed == nil, let mapped = store.midiMap[event.control],
            event.isOn || mapped.style != .gate, learned != mapped.action
        {
            // Nothing waits: show where this one is mapped.
            learned = mapped.action
        }
        guard event.isOn, learner.isLearning(event.control) else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + MidiHeard.holdSecs + 0.05) { [weak self] in
            MainActor.assumeIsolated { self?.settleUp(at: ProcessInfo.processInfo.systemUptime) }
        }
    }

    func settleUp(at now: TimeInterval) {
        for verdict in learner.settle(at: now) { settle(verdict, new: false) }
        showLights()
    }

    private func settle(_ verdict: MidiLearner.Verdict, new: Bool) {
        switch verdict {
        case .learned(let action, let binding):
            if new {
                before = store.midi
            } else if store.midiMap[binding.control]?.action == action {
                store.restyle(binding.control, binding.style)
                return
            } else if let before {
                store.putBackMidi(before)
            }
            store.bind(action, to: binding)
            learned = action
            if new { hands?.mapArmed = nil }
        case .mistaken(let asked):
            if let before { store.putBackMidi(before) }
            learned = nil
            hands?.mapArmed = asked
        }
    }

    // MARK: Playing

    private func carryOut(_ moves: [MidiMove]) {
        guard let hands else { return }
        for move in moves {
            switch move {
            case .press(let action, let times): hands.press(action, times: times, shift: isShifted)
            case .hold(let action): hands.hold(action, down: true)
            case .letGo(let action): hands.hold(action, down: false)
            case .stand(_, let knob, let at):
                guard hands.position(of: knob) != nil else { continue }
                hands.turn(knob, to: at)
            case .staysIn(let control): store.restyle(control, .latch)
            case .step(let knob, let by):
                guard let current = hands.position(of: knob) else { continue }
                let amount = Double(by) * knob.turnStep
                hands.turn(knob, to: turned[knob, default: MidiSteps()].step(by: amount, current: current))
                if let shown = hands.position(of: knob) { turned[knob]?.landed(on: shown) }
            }
        }
    }

    /// A SHIFT with a job of its own is no SHIFT.
    private var isShifted: Bool { shifts.contains { store.midiMap[$0] == nil } }

    // MARK: Lights

    /// Everything mapped shows what it is doing: a button whether it is on,
    /// a knob with a ring of lights or a motor where it stands. In map mode
    /// every mapped button is lit, so the controller itself shows its map.
    func showLights(at now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        showDigits(at: now)
        guard let hands, !store.midiMap.isEmpty || !lights.isDark else { return }
        var wanted: [MidiControl: MidiGlow] = [:]
        for (control, target) in store.midiMap where devices.contains(control.device) {
            if case .knob(let knob) = target.action {
                if let at = hands.position(of: knob) { wanted[control] = MidiGlow(value: UInt8((at * 127).rounded())) }
            } else if target.style.isButton {
                let isOn = hands.mapMode || hands.isLit(target.action) == true
                // One Dub reads itself can glow a little: here is something.
                let isOurs = control.isKontrol
                wanted[control] = MidiGlow(
                    value: isOn ? 127 : isOurs && hands.isThere(target.action) ? 1 : 0,
                    tint: isOurs ? hands.tint(of: target.action) : nil)
            }
        }
        if !hands.mapMode {
            for shift in Self.shiftKeys where devices.contains(shift.device) && store.midiMap[shift] == nil {
                wanted[shift] = MidiGlow(value: shifts.contains(shift) ? 127 : shift.isKontrol ? 1 : 0)
            }
        }
        send(lights.show(wanted))
    }

    /// PLAY, CUE and the headphone buttons of a controller that stands in
    /// for the rig, as the engine has them; nothing when no session has it.
    func showRig(_ now: [UInt8], at time: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        let events = rigLights.show(now, at: time)
        if !events.isEmpty { send(events) }
    }

    private func showDigits(at now: TimeInterval) {
        guard let hands, devices.contains(KontrolLayout.f1.device) else { return }
        var reading = hands.reading
        if let turning, now < turning.until, let at = hands.position(of: turning.knob) { reading = .knob(at) }
        if case .tempo(let now)? = reading { tempo = KontrolDigits.whole(now, was: tempo) }
        let next = reading.map { KontrolDigits($0, tempo: tempo ?? 0) } ?? .dark
        guard next != digits else { return }
        digits = next
        show(next)
    }
}

extension RigKnob {
    /// How far one step of an endless knob turns it: Bass Bin clicks from
    /// one stop to the next, the rest go all the way in about four turns.
    var turnStep: Double { self == .binStep ? 1 / Double(RigControls.lastStep) : 0.01 }
}
