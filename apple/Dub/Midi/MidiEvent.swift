//
//  MidiEvent.swift
//  Dub
//
//  What a MIDI controller says, one message at a time: a pad's note, a
//  knob's control change, a fader's pitch bend. Everything else on the
//  wire (clock, pressure, program changes, long manufacturer messages) is
//  nothing a control can be mapped to and is dropped here.
//

import Foundation

/// One pad, button, knob or fader on one controller.
struct MidiControl: Codable, Hashable {
    enum Kind: String, Codable {
        case note, change, bend
    }

    /// The controller's name as macOS has it, so a map finds its controller
    /// again after a replug, in another socket, or on the next night.
    var device: String
    var kind: Kind
    /// 0…15.
    var channel: UInt8
    /// The note or control number; 0 for the bend, which has none.
    var number: UInt8

    /// What a cap prints: the name beside the control where Dub knows it.
    var legend: String {
        if let mark = name?.mark { return mark }
        switch kind {
        case .note: return "N\(number)"
        case .change: return "CC\(number)"
        case .bend: return "PB\(channel + 1)"
        }
    }

    /// The name on the controller itself, for one Dub knows.
    var printed: String? { name?.whole }
    private var name: KontrolLayout.Name? { KontrolLayout.name(of: self) ?? Flx2.name(of: self) }

    /// Dub reads it without MIDI: its lights can glow a little, and have no
    /// mind of their own.
    var isKontrol: Bool { KontrolLayout.name(of: self) != nil }

    /// The whole of it, for a tooltip or a list.
    var detail: String {
        if let printed { return "\(device) · \(printed)" }
        switch kind {
        case .note: return "\(device) · note \(number) · channel \(channel + 1)"
        case .change: return "\(device) · CC \(number) · channel \(channel + 1)"
        case .bend: return "\(device) · pitch bend · channel \(channel + 1)"
        }
    }
}

/// One message from one control.
struct MidiEvent: Hashable {
    var control: MidiControl
    /// 0…127. A note that ends is 0, whichever way the controller says it.
    var value: UInt8
    /// The same, 0…1, as fine as the message has it.
    var position: Double
    /// What kind of control it is, where that is known and not to be found
    /// out from how it talks.
    var style: MidiStyle?
    /// On its way to a light: the colour, for one that has any.
    var tint: MidiTint?

    init(_ control: MidiControl, value: UInt8, position: Double? = nil) {
        self.control = control
        self.value = value
        self.position = position ?? Double(value) / 127
    }

    /// Down, for a button.
    var isOn: Bool { value > 0 }
}

extension MidiEvent {
    /// Every event in a run of Universal MIDI Packet words, as CoreMIDI
    /// hands them over when asked for MIDI 1.0: one word a message, long
    /// messages in words of their own that are stepped over whole.
    static func read(_ words: [UInt32], from device: String) -> [MidiEvent] {
        var events: [MidiEvent] = []
        var i = 0
        while i < words.count {
            let word = words[i]
            let type = Int(word >> 28)
            if type == 2, let event = voice(word, from: device) { events.append(event) }
            i += wordsPerMessage[type]
        }
        return events
    }

    /// How many words a message of each type takes.
    private static let wordsPerMessage = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4]

    private static func voice(_ word: UInt32, from device: String) -> MidiEvent? {
        let status = UInt8((word >> 20) & 0xF), channel = UInt8((word >> 16) & 0xF)
        let one = UInt8((word >> 8) & 0x7F), two = UInt8(word & 0x7F)
        func control(_ kind: MidiControl.Kind, _ number: UInt8) -> MidiControl {
            MidiControl(device: device, kind: kind, channel: channel, number: number)
        }
        switch status {
        case 0x8: return MidiEvent(control(.note, one), value: 0)
        case 0x9: return MidiEvent(control(.note, one), value: two)
        case 0xB: return MidiEvent(control(.change, one), value: two)
        case 0xE:
            let wide = Int(two) << 7 | Int(one)
            return MidiEvent(control(.bend, 0), value: two, position: Double(wide) / 16_383)
        default: return nil
        }
    }

    /// The message that puts this value on the control's light, as one word.
    var word: UInt32 {
        let status: UInt32
        var one = UInt32(control.number)
        switch control.kind {
        case .note: status = 0x9
        case .change: status = 0xB
        case .bend:
            status = 0xE
            one = 0
        }
        return 0x2000_0000 | status << 20 | UInt32(control.channel) << 16 | one << 8 | UInt32(value)
    }
}
