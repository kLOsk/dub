//
//  MidiPlayer.swift
//  Dub
//
//  A mapped controller at work: what a batch of its messages does, and
//  what its lights should show.
//

import Foundation

/// One thing a controller's message does.
enum MidiMove: Equatable {
    case press(DubAction, times: Int)
    /// Down and up, for what sounds while it is held.
    case hold(DubAction)
    case letGo(DubAction)
    /// A knob with ends stands here now.
    case stand(MidiControl, RigKnob, at: Double)
    /// An endless knob went this many steps.
    case step(RigKnob, by: Int)
    /// A button mapped as one that lets go turns out to stay in.
    case staysIn(MidiControl)
}

struct MidiPlayer {
    /// What each control holds down, by the control that pressed it: the
    /// map may have changed under it since.
    private var held: [MidiControl: DubAction] = [:]
    /// Where a knob that walks a list stood last.
    private var stood: [MidiControl: Int] = [:]
    /// When a button last said off, until it says on again.
    private var off: [MidiControl: TimeInterval] = [:]

    mutating func play(
        _ events: [MidiEvent], at now: TimeInterval, map: [MidiControl: MidiTarget]
    ) -> [MidiMove] {
        var moves: [MidiMove] = []
        // A knob turned fast says more than the screen can follow; only
        // where it got to counts.
        var last: [MidiControl: Int] = [:]
        for (i, event) in events.enumerated() { last[event.control] = i }
        for (i, event) in events.enumerated() {
            guard let target = map[event.control] else {
                if !event.isOn, let action = held.removeValue(forKey: event.control) { moves.append(.letGo(action)) }
                continue
            }
            switch target.style {
            case .gate, .latch:
                let before = off[event.control]
                overhear(event, at: now)
                var target = target
                if target.style == .gate, !event.isOn, let before, MidiHeard.cameOutTwice(before, now) {
                    target.style = .latch
                    moves.append(.staysIn(event.control))
                }
                if let move = button(event, target) { moves.append(move) }
            case .knob:
                if case .knob(let knob) = target.action {
                    if last[event.control] == i { moves.append(.stand(event.control, knob, at: event.position)) }
                } else {
                    turn(walked(event), target.action, into: &moves)
                }
            case .turnTwos, .turnOffset, .turnSigned:
                turn(target.style.steps(event.value), target.action, into: &moves)
            }
        }
        return moves
    }

    /// Something was said that was not for playing, while mapping: what the
    /// next word means still depends on it.
    mutating func overhear(_ event: MidiEvent, at now: TimeInterval) {
        off[event.control] = event.isOn ? nil : now
        stood[event.control] = Int(event.value)
    }

    /// How far a knob that says where it stands has gone. At its ends an
    /// endless one goes on saying 0 or 127, once for every step.
    private mutating func walked(_ event: MidiEvent) -> Int {
        let now = Int(event.value)
        defer { stood[event.control] = now }
        guard let before = stood[event.control], now != before else { return now == 0 ? -1 : now == 127 ? 1 : 0 }
        return now - before
    }

    private mutating func button(_ event: MidiEvent, _ target: MidiTarget) -> MidiMove? {
        let control = event.control
        if target.action.isHeld {
            // A button that never says off lets go with its next press.
            if let action = held.removeValue(forKey: control) { return .letGo(action) }
            guard event.isOn else { return nil }
            held[control] = target.action
            return .hold(target.action)
        }
        return event.isOn || target.style == .latch ? .press(target.action, times: 1) : nil
    }

    /// Steps the same way in one batch are one move, so that a list walks
    /// them all.
    private func turn(_ steps: Int, _ action: DubAction, into moves: inout [MidiMove]) {
        guard steps != 0 else { return }
        if case .knob(let knob) = action {
            if case .step(knob, let before)? = moves.last {
                moves[moves.count - 1] = .step(knob, by: before + steps)
            } else {
                moves.append(.step(knob, by: steps))
            }
            return
        }
        guard let pair = action.turnPair else { return }
        let one = steps > 0 ? pair.right : pair.left
        if case .press(one, let before)? = moves.last {
            moves[moves.count - 1] = .press(one, times: before + abs(steps))
        } else {
            moves.append(.press(one, times: abs(steps)))
        }
    }

    /// Everything held comes up: map mode opened, or its controller is gone.
    mutating func letGo(where gone: (MidiControl) -> Bool = { _ in true }) -> [MidiMove] {
        let controls = held.keys.filter(gone)
        return controls.compactMap { held.removeValue(forKey: $0).map(MidiMove.letGo) }
    }
}

/// Where a control on a controller goes.
struct MidiTarget: Equatable {
    var action: DubAction
    var style: MidiStyle
}

/// A knob on a controller against the one on the screen, which the mouse or
/// another set may have left somewhere else. Turning it never makes the
/// value jump: the two close in on each other and arrive at the end stop
/// together at the latest.
struct MidiCatch {
    /// Within this the two are the same place. An endless knob that was sent
    /// the value goes on from it, a step or two away.
    private static let reach = 3.0 / 127

    /// Where the hardware stood last.
    private var stood: Double?
    /// Finer than the screen's own value, which may have steps.
    private var value = 0.0
    /// What the screen made of `value`.
    private var landed: Double?

    mutating func stand(at now: Double, current: Double) -> Double {
        follow(current)
        defer { stood = now }
        if abs(now - value) <= Self.reach {
            // Almost there, coming from the other side: wait for the hand
            // rather than step back to meet it.
            let isComing = stood.map { abs(now - $0) <= Self.reach && (now - $0) * (now - value) < 0 } ?? false
            if !isComing { value = now }
        } else if let stood {
            if now > stood {
                value += (1 - value) * (now - stood) / (1 - stood)
            } else if now < stood {
                value -= value * (stood - now) / stood
            }
        }
        return value
    }

    mutating func step(by amount: Double, current: Double) -> Double {
        follow(current)
        value = min(max(value + amount, 0), 1)
        return value
    }

    mutating func landed(on shown: Double) { landed = shown }

    private mutating func follow(_ current: Double) {
        if landed.map({ abs($0 - current) > 1e-6 }) ?? true { value = current }
    }
}

/// What one light shows.
struct MidiGlow: Equatable {
    var value: UInt8
    var tint: MidiTint?

    /// One step off is rounding, and a motor fader would twitch at it.
    func isNear(_ other: MidiGlow) -> Bool {
        tint == other.tint && abs(Int(value) - Int(other.value)) <= 1
    }
}

/// The lights on the controllers: only what changed is sent.
struct MidiLights {
    private var shown: [MidiControl: MidiGlow] = [:]
    var isDark: Bool { shown.isEmpty }

    mutating func show(_ wanted: [MidiControl: MidiGlow]) -> [MidiEvent] {
        var send: [MidiEvent] = []
        var now = wanted
        for (control, glow) in wanted {
            if let old = shown[control], old.isNear(glow) {
                now[control] = old
            } else {
                var event = MidiEvent(control, value: glow.value)
                event.tint = glow.tint
                send.append(event)
            }
        }
        // A control taken out of the map goes dark, and is let be.
        for (control, glow) in shown where wanted[control] == nil && glow.value > 0 && control.kind != .bend {
            send.append(MidiEvent(control, value: 0))
        }
        shown = now
        return send
    }

    /// The control has said something itself. A knob stands where it says;
    /// a button let go may have put out its own light.
    mutating func heard(_ event: MidiEvent, style: MidiStyle) {
        // One Dub reads itself has no light of its own mind.
        guard event.style == nil else { return }
        switch style {
        // One that stays in lights itself by its own idea of on and off.
        case .knob, .latch: shown[event.control] = MidiGlow(value: event.value, tint: shown[event.control]?.tint)
        case .gate: if !event.isOn { shown[event.control] = nil }
        case .turnTwos, .turnOffset, .turnSigned: break
        }
    }

    /// A controller was plugged in: it shows nothing of ours yet.
    mutating func forget(where changed: (MidiControl) -> Bool) {
        shown = shown.filter { !changed($0.key) }
    }
}
