//
//  MidiRig.swift
//  Dub
//
//  The way of a controller that stands in for turntables and mixer: from
//  CoreMIDI's thread straight into the engine, past everything here that
//  waits for the screen. The engine keeps what is its own, a wheel in a
//  session or a part being learned, and hands back what is Dub's.
//

import CoreMIDI
import Foundation

struct MidiRig: Sendable {
    /// Which controller, whole messages of three bytes and how old they are in
    /// nanoseconds; gives back the ones that are not the engine's.
    let hear: @Sendable (String, [UInt8], UInt64) -> [UInt8]

    /// One packet's words, said at `stamp` (in the host's ticks, 0 for now).
    func pass(_ words: [UInt32], from device: String, stamp: MIDITimeStamp) -> [UInt32] {
        var bytes: [UInt8] = [], i = 0
        while i < words.count {
            let word = words[i], type = Int(word >> 28)
            if type == 2 { bytes += [UInt8(word >> 16 & 0xFF), UInt8(word >> 8 & 0x7F), UInt8(word & 0x7F)] }
            // A long message's second word may look like one of these.
            i += MidiEvent.wordsPerMessage[type]
        }
        guard !bytes.isEmpty else { return [] }
        let rest = hear(device, bytes, Self.age(of: stamp))
        return stride(from: 0, to: rest.count - rest.count % 3, by: 3).map { i in
            0x2000_0000 | UInt32(rest[i]) << 16 | UInt32(rest[i + 1]) << 8 | UInt32(rest[i + 2])
        }
    }

    private static let ticks: mach_timebase_info_data_t = {
        var info = mach_timebase_info_data_t()
        mach_timebase_info(&info)
        return info
    }()

    static func age(of stamp: MIDITimeStamp, now: UInt64 = mach_absolute_time()) -> UInt64 {
        guard stamp != 0, stamp < now, ticks.denom != 0 else { return 0 }
        return (now - stamp) * UInt64(ticks.numer) / UInt64(ticks.denom)
    }
}

/// The lights of the buttons the engine has on one controller. It says what
/// they show; only what changed goes out, and all of it once a second, because
/// a button may put out its own light.
struct MidiRigLights {
    let device: String
    private var shown: [UInt8] = []
    private var saidAt: TimeInterval = 0

    init(device: String) { self.device = device }

    /// `now` is every light as three bytes, or nothing when no session has
    /// the controller.
    mutating func show(_ now: [UInt8], at time: TimeInterval) -> [MidiEvent] {
        var messages = Self.messages(now)
        let before = Self.messages(shown)
        if now.isEmpty {
            messages = before.map { [$0[0], $0[1], 0] }
        } else if time - saidAt < 1 {
            messages = messages.filter { !before.contains($0) }
        } else {
            saidAt = time
        }
        shown = now
        return messages.map { m in
            let kind: MidiControl.Kind = m[0] >> 4 == 0xB ? .change : .note
            return MidiEvent(
                MidiControl(device: device, kind: kind, channel: m[0] & 0x0F, number: m[1]), value: m[2])
        }
    }

    private static func messages(_ bytes: [UInt8]) -> [[UInt8]] {
        stride(from: 0, to: bytes.count - bytes.count % 3, by: 3).map { Array(bytes[$0..<$0 + 3]) }
    }
}
