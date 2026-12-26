//
//  Kontrol.swift
//  Dub
//
//  A Traktor Kontrol X1 or F1 read straight off its USB port, with none of
//  Native Instruments' software in between. It says where everything on it
//  stands, all at once, many times a second; this makes of it what a MIDI
//  controller would have said, so that mapping, playing and lights have one
//  way to go. Unlike MIDI it leaves nothing to guess: Dub knows which is a
//  button, which a knob, and what is printed beside it.
//

import Foundation

struct Kontrol {
    let layout: KontrolLayout
    /// What its lights show, as it is sent.
    private(set) var frame: [UInt8]

    private var last: [UInt8]?
    /// Where each knob was when it last counted as moved, by its number.
    private var stood: [UInt8: Int] = [:]

    init(_ layout: KontrolLayout) {
        self.layout = layout
        frame = layout.frame
    }

    /// A knob at rest trembles by a few of its 4096 steps.
    private static let tremble = 12
    private static let top = 4095
    /// The last bit to either end is never quite reached.
    private static let slack = 16

    /// What changed since the last report. The first one only says where
    /// everything stands.
    mutating func read(_ report: [UInt8]) -> [MidiEvent] {
        guard report.count >= layout.reportLength, layout.reportID.map({ $0 == report[0] }) ?? true else { return [] }
        defer { last = report }
        guard let last else {
            for knob in layout.knobs { stood[knob.number] = Self.position(knob, report) }
            return []
        }
        var events: [MidiEvent] = []
        for button in layout.buttons {
            let mask = UInt8(1) << button.bit
            guard (report[button.byte] ^ last[button.byte]) & mask != 0 else { continue }
            events.append(event(button.number, report[button.byte] & mask != 0 ? 127 : 0, .gate))
        }
        for dial in layout.dials {
            // Sixteen steps round and on: the short way is the way it went.
            let turned = Int(report[dial.byte] >> dial.shift) - Int(last[dial.byte] >> dial.shift)
            let steps = ((turned + 8) & 15) - 8
            if steps != 0 { events.append(event(dial.number, UInt8(steps & 0x7F), .turnTwos)) }
        }
        for knob in layout.knobs {
            let now = Self.position(knob, report), before = stood[knob.number] ?? now
            guard now != before, abs(now - before) >= Self.tremble || now == 0 || now == Self.top else { continue }
            stood[knob.number] = now
            let position = Double(now) / Double(Self.top)
            events.append(event(knob.number, UInt8((position * 127).rounded()), .knob, position))
        }
        return events
    }

    private func event(_ number: UInt8, _ value: UInt8, _ style: MidiStyle, _ position: Double? = nil) -> MidiEvent {
        var event = MidiEvent(layout.control(number), value: value, position: position)
        event.style = style
        return event
    }

    private static func position(_ knob: KontrolLayout.Knob, _ report: [UInt8]) -> Int {
        let raw = Int(report[knob.high]) << 8 | Int(report[knob.low])
        if raw < slack { return 0 }
        return raw > top - slack ? top : raw
    }

    // MARK: Lights

    /// Full on. Its own software dims to about this for "there, but off".
    private static let bright: UInt8 = 127, dim: UInt8 = 5

    /// Put these on its lights; whether that changed any. 0 is dark, 1 is
    /// mapped and off, which still shows where the button is.
    mutating func light(_ events: [MidiEvent]) -> Bool {
        let before = frame
        for event in events {
            guard let button = layout.buttons.first(where: { $0.number == event.control.number }) else { continue }
            let level: UInt8 = event.value == 0 ? 0 : event.value == 1 ? Self.dim : Self.bright
            switch button.light {
            case .none: break
            case .white(let bytes): for byte in bytes { frame[byte] = level }
            case .colour(let byte):
                let tint = event.tint ?? .white
                for (i, part) in [tint.blue, tint.red, tint.green].enumerated() {
                    // A dim colour keeps every part it has, or it would be another one.
                    let shade = Int(part) * Int(level) / Int(Self.bright)
                    frame[byte + i] = level > 0 && part > 0 ? UInt8(max(shade, 1)) : 0
                }
            }
        }
        return frame != before
    }

    /// Put these on its two digits, if it has any; whether that changed any.
    mutating func show(_ digits: KontrolDigits) -> Bool {
        guard let screen = layout.screen else { return false }
        let before = frame
        for (bars, bytes) in [(digits.left, screen.left), (digits.right, screen.right)] {
            for (bit, byte) in bytes.enumerated() { frame[byte] = bars >> bit & 1 == 1 ? Self.bright : 0 }
        }
        return frame != before
    }

    mutating func goDark() { frame = layout.frame }
}
