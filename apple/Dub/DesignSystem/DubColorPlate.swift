//
//  DubColorPlate.swift
//  Dub
//
//  The plain controller in map mode is a thing to look at, not a panel: dark
//  metal in a light from above. Its greys are here so a theme finds them.
//

import SwiftUI

extension DubColor {
    enum Plate {
        static let top = Color(hex: 0x20232A)
        static let bottom = Color(hex: 0x181A20)
        static let edge = Color(hex: 0x363A44)

        /// A slot, and the black round a wheel's top.
        static let slot = Color(hex: 0x06070A)
        static let gap = Color(hex: 0x090A0C)
        static let tick = Color(hex: 0x4A4F58)

        /// Knurling on a rim, dark and light.
        static let rim = Color(hex: 0x101216)
        static let knurl = Color(hex: 0x2A2E36)
        static let rimEdge = Color(hex: 0x3A3F49)

        /// A cap, a key and a knob, from the light side to the dark one.
        static let light = Color(hex: 0x4A505B)
        static let mid = Color(hex: 0x343943)
        static let dark = Color(hex: 0x23262D)
        static let line = Color(hex: 0x59606C)
        static let knob = Color(hex: 0x2A2E36)
        static let knobTop = Color(hex: 0x363B45)

        /// The sheen on a turned aluminium top, once round from 20° right of
        /// twelve o'clock.
        static let sheen: [Gradient.Stop] = [
            (0, 0x23262D), (40, 0x343943), (95, 0x1E2127), (170, 0x20232A), (215, 0x383D47), (280, 0x1E2127),
            (360, 0x23262D),
        ].map { Gradient.Stop(color: Color(hex: $0.1), location: $0.0 / 360) }

        /// What is printed on it.
        static let print = Color(hex: 0xA4ACB5)
    }
}
