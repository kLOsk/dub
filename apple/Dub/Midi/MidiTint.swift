//
//  MidiTint.swift
//  Dub
//

import SwiftUI

/// The colour of a light that has one, each part 0…127.
struct MidiTint: Hashable {
    var red: UInt8, green: UInt8, blue: UInt8

    static let white = MidiTint(red: 127, green: 127, blue: 127)

    init(red: UInt8, green: UInt8, blue: UInt8) {
        (self.red, self.green, self.blue) = (red, green, blue)
    }

    /// A screen makes a part look darker than its number says and a lamp
    /// does not: without the square every colour comes out nearly white.
    init(_ color: Color) {
        let parts = HotCueMarker.components(color)
        func lamp(_ part: Float) -> UInt8 { UInt8((min(max(part, 0), 1) * min(max(part, 0), 1) * 127).rounded()) }
        self.init(red: lamp(parts.x), green: lamp(parts.y), blue: lamp(parts.z))
    }

    /// The same, worked out once: every light asks thirty times a second.
    @MainActor static func of(_ color: Color) -> MidiTint {
        if let known = known[color] { return known }
        let tint = MidiTint(color)
        known[color] = tint
        return tint
    }

    /// No more of them than Dub has colours.
    @MainActor private static var known: [Color: MidiTint] = [:]
}
