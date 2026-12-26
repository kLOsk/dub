//
//  KontrolDigits.swift
//  Dub
//
//  The two digits on an F1, and what Dub writes there.
//

import Foundation

/// Something worth two digits.
enum KontrolReading: Equatable {
    /// Of the deck that is playing.
    case tempo(Double)
    /// Seconds until its track is over.
    case left(Double)
    /// Where the knob in hand stands, 0…1.
    case knob(Double)
}

struct KontrolDigits: Equatable {
    /// Seven bars each: bit 0 the top one and on clockwise, bit 6 the
    /// middle. Bit 7 is the dot.
    let left: UInt8, right: UInt8

    static let dark = KontrolDigits(left: 0, right: 0)

    private static let bars: [UInt8] = [0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F]

    private init(left: UInt8, right: UInt8) {
        self.left = left
        self.right = right
    }

    /// The last two figures of a number, and a dot for a hundred more:
    /// `74.` is 174.
    init(_ number: Int) {
        let number = max(number, 0)
        left = Self.bars[number / 10 % 10]
        right = Self.bars[number % 10] | (number >= 100 ? 0x80 : 0)
    }

    init(_ reading: KontrolReading, tempo: Int) {
        switch reading {
        case .tempo: self.init(tempo)
        case .left(let seconds): self.init(Int(seconds))
        case .knob(let at): self.init(Int((min(max(at, 0), 1) * 99).rounded()))
        }
    }

    /// A tempo in whole beats that does not flicker between two of them.
    static func whole(_ tempo: Double, was: Int?) -> Int {
        if let was, abs(tempo - Double(was)) < 0.65 { return was }
        return Int(tempo.rounded())
    }
}
