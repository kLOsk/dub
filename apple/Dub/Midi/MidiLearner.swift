//
//  MidiLearner.swift
//  Dub
//
//  Map mode's ear for a controller: the armed control takes the first
//  thing on the controller that suits it, and goes on listening to that
//  until it is sure what it is.
//

import Foundation

extension DubAction {
    /// The action a control of this style lands on when it is offered to
    /// this one, `nil` when it does not suit: a button cannot be a knob, and
    /// a knob is no button, unless it can walk a list both ways. One with
    /// ends can too: many endless knobs count from 0 to 127 as if they had.
    func midiTarget(for style: MidiStyle) -> DubAction? {
        if isKnob { return style.isButton ? nil : self }
        if style.isButton { return self }
        if case .fxBin = self { return .knob(.binStep) }
        return turnPair?.right
    }

    /// The two actions a knob plays, left and right.
    var turnPair: (left: DubAction, right: DubAction)? {
        switch self {
        case .browse: return (.browse(next: false), .browse(next: true))
        case .sidebar: return (.sidebar(next: false), .sidebar(next: true))
        case .loopScale(let side, _): return (.loopScale(side, double: false), .loopScale(side, double: true))
        default: return nil
        }
    }
}

struct MidiLearner {
    enum Verdict: Equatable {
        /// Bind it, or bind it better: the style can change as more is heard.
        case learned(DubAction, MidiBinding)
        /// It was not what it seemed, and does not suit the control after
        /// all: take it back and go on waiting.
        case mistaken(DubAction)
    }

    private struct Lesson {
        /// What was clicked, which the target can differ from.
        var asked: DubAction
        var style: MidiStyle
        var at: TimeInterval
    }

    /// The coarse and fine halves of one knob's message come together.
    private static let pairSecs: TimeInterval = 0.02

    private var heard: [MidiControl: MidiHeard] = [:]
    private var lessons: [MidiControl: Lesson] = [:]
    /// What waits, and from where to where each knob has gone since.
    private var asked: DubAction?
    private var travelled: [MidiControl: ClosedRange<UInt8>] = [:]

    /// How far a knob has to go to be meant, of 127: a sleeve moves one too.
    private static let meant = 3

    mutating func hear(_ event: MidiEvent, at now: TimeInterval, armed: DubAction?) -> Verdict? {
        if let style = event.style { return know(event, style, armed: armed) }
        var control = event.control
        var isPress = event.isOn
        if let coarse = coarseHalf(of: control, at: now) {
            heard[coarse]?.isFine = true
            control = coarse
            isPress = true
        } else {
            heard[control, default: MidiHeard(control.kind)].hear(event.value, at: now)
        }
        guard let style = heard[control]?.style(at: now) else { return nil }
        guard let armed else { return review(control, style) }
        // A let-go is not a press: the finger is still on the button of the
        // control before.
        guard isPress || style != .gate, let target = armed.midiTarget(for: style) else { return nil }
        lessons[control] = Lesson(asked: armed, style: style, at: now)
        return .learned(target, MidiBinding(control: control, style: style))
    }

    /// A control Dub knows for what it is: nothing to find out, only whether
    /// it suits.
    private mutating func know(
        _ event: MidiEvent, _ style: MidiStyle, armed: DubAction?
    ) -> Verdict? {
        if armed != asked {
            asked = armed
            travelled = [:]
        }
        guard let armed, event.isOn || style != .gate, let target = armed.midiTarget(for: style),
            // It has ends, and a list walked with it would have them too.
            style != .knob || target.isKnob
        else { return nil }
        if style == .knob {
            let been = travelled[event.control] ?? event.value...event.value
            let now = min(been.lowerBound, event.value)...max(been.upperBound, event.value)
            travelled[event.control] = now
            guard now.count > Self.meant else { return nil }
        }
        asked = nil
        return .learned(target, MidiBinding(control: event.control, style: style))
    }

    /// Time has passed with nothing said: a button that has not let go by
    /// now is one that stays in.
    mutating func settle(at now: TimeInterval) -> [Verdict] {
        var verdicts: [Verdict] = []
        for control in Array(lessons.keys) {
            guard let style = heard[control]?.style(at: now), let verdict = review(control, style) else { continue }
            verdicts.append(verdict)
        }
        return verdicts
    }

    /// Whether this one is still being listened to.
    func isLearning(_ control: MidiControl) -> Bool { lessons[control] != nil }

    /// Whether something learned a moment ago may yet turn out different: a
    /// button that has not let go, a knob only just moved.
    func isUnsure(at now: TimeInterval) -> Bool {
        lessons.contains { control, lesson in
            now - lesson.at < MidiHeard.holdSecs && !(lesson.style == .gate && heard[control]?.hasLetGo == true)
        }
    }

    /// The DJ has said what it is, or the control means something else now.
    mutating func forget(_ control: MidiControl) {
        heard[control] = nil
        lessons[control] = nil
    }

    mutating func forgetAll() {
        heard = [:]
        lessons = [:]
    }

    private mutating func review(_ control: MidiControl, _ style: MidiStyle) -> Verdict? {
        guard let lesson = lessons[control], lesson.style != style else { return nil }
        guard let target = lesson.asked.midiTarget(for: style) else {
            lessons[control] = nil
            return .mistaken(lesson.asked)
        }
        lessons[control]?.style = style
        return .learned(target, MidiBinding(control: control, style: style))
    }

    private func coarseHalf(of control: MidiControl, at now: TimeInterval) -> MidiControl? {
        guard control.kind == .change, (32..<64).contains(control.number) else { return nil }
        var coarse = control
        coarse.number -= 32
        guard let last = heard[coarse]?.events.last, now - last.at < Self.pairSecs else { return nil }
        return coarse
    }
}
