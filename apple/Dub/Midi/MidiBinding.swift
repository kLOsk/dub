//
//  MidiBinding.swift
//  Dub
//
//  A control on a MIDI controller and how it behaves, which its messages
//  do not say outright and Dub works out from what it hears while mapping.
//

import Foundation

/// How a control on a controller talks.
enum MidiStyle: String, Codable, Hashable {
    /// A button that says "off" when it is let go. The press counts; the
    /// let-go only ends what is held.
    case gate
    /// A button that stays in: "off" is the next press. Both count.
    case latch
    /// A knob or fader with ends: it says where it stands.
    case knob
    /// An endless knob: it says how far it was turned, in one of the three
    /// ways controllers write a step backwards.
    case turnTwos, turnOffset, turnSigned

    var isButton: Bool { self == .gate || self == .latch }
    var isTurn: Bool { !isButton && self != .knob }

    /// How far one message of an endless knob goes, right positive.
    func steps(_ value: UInt8) -> Int {
        let v = Int(value)
        switch self {
        case .turnTwos: return v < 64 ? v : v - 128
        case .turnOffset: return v - 64
        case .turnSigned: return v < 64 ? v : 64 - v
        default: return 0
        }
    }
}

struct MidiBinding: Codable, Hashable {
    var control: MidiControl
    var style: MidiStyle

    /// Whether Dub may have taken a gate for a latch: not with a controller
    /// it knows by heart.
    var canFlip: Bool { style.isButton && control.printed == nil }
}

/// What has been heard from one control while mapping, and what that makes it.
struct MidiHeard {
    /// A button let go sooner than this was let go; a button that says off
    /// later was pressed again.
    static let holdSecs: TimeInterval = 1.5
    /// Messages closer together than this are one turn, not presses.
    private static let turnGapSecs: TimeInterval = 0.25
    /// Enough to know a control by.
    private static let kept = 64

    private(set) var events: [(at: TimeInterval, value: UInt8)] = []
    /// The control also sends a fine half (CC n + 32): a knob, however it
    /// repeats itself in the coarse one.
    var isFine = false
    let kind: MidiControl.Kind

    init(_ kind: MidiControl.Kind) { self.kind = kind }

    mutating func hear(_ value: UInt8, at now: TimeInterval) {
        events.append((now, value))
        if events.count > Self.kept { events.removeFirst(events.count - Self.kept) }
    }

    /// The style so far, `nil` while it could still be either. It sharpens
    /// as more is heard: a button is a gate until its let-go is overdue.
    func style(at now: TimeInterval) -> MidiStyle? {
        switch kind {
        case .bend: return .knob
        case .note: return button(at: now)
        case .change: break
        }
        guard !events.isEmpty else { return nil }
        if isFine { return .knob }
        let levels = Set(events.map(\.value)).subtracting([0])
        if let turn = turn(levels) { return turn }
        if levels.count > 1 { return events.count > 2 ? .knob : nil }
        // One level, and off between: a button. A level that is neither full
        // nor ever off may as well be a knob on its way.
        if !levels.isSubset(of: [127]), !events.contains(where: { $0.value == 0 }) { return nil }
        return button(at: now)
    }

    /// It has said off soon enough after an on to have been let go.
    var hasLetGo: Bool {
        zip(events, events.dropFirst()).contains {
            $0.value > 0 && $1.value == 0 && $1.at - $0.at < Self.holdSecs
        }
    }

    /// Two offs with no on between them, too far apart to be one said twice.
    /// Only a button that stays in does that, when its light was put back on
    /// from here in the meantime (Native Instruments' do).
    static func cameOutTwice(_ first: TimeInterval, _ second: TimeInterval) -> Bool { second - first > 0.05 }

    private func button(at now: TimeInterval) -> MidiStyle? {
        guard let last = events.last else { return nil }
        // Off with no on before it: the button was in, and came out.
        if events.allSatisfy({ $0.value == 0 }) { return .latch }
        if zip(events, events.dropFirst()).contains(where: {
            $0.value == 0 && $1.value == 0 && Self.cameOutTwice($0.at, $1.at)
        }) { return .latch }
        if hasLetGo { return .gate }
        // It has never let go in time. Give the last press its time first,
        // unless an earlier one already ran out of it.
        let overdue = events.count > 1 || now - last.at >= Self.holdSecs
        return overdue ? .latch : .gate
    }

    /// An endless knob says the same small step over and over, which one
    /// with ends never does.
    private func turn(_ levels: Set<UInt8>) -> MidiStyle? {
        guard events.count > 2, !events.contains(where: { $0.value == 0 }) else { return nil }
        let repeats = zip(events, events.dropFirst()).contains {
            $0.value == $1.value && $1.at - $0.at < Self.turnGapSecs
        }
        guard repeats else { return nil }
        if levels.allSatisfy({ $0 <= 16 || $0 >= 112 }) { return .turnTwos }
        if levels.allSatisfy({ (48...80).contains($0) && $0 != 64 }) { return .turnOffset }
        if levels.allSatisfy({ $0 <= 16 || (65...80).contains($0) }) { return .turnSigned }
        return nil
    }
}
