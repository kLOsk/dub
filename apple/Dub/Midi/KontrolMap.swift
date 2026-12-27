//
//  KontrolMap.swift
//  Dub
//
//  What an X1 and an F1 play before the DJ has mapped anything. The X1 is
//  the decks, its left half A and its right half B, as the keyboard has it;
//  the F1 is everything that is not a record. Both work DUB FX, and what
//  belongs to one box stands together: a row on the X1, a column on the F1.
//

import Foundation

enum KontrolMap {
    /// Every control that has something to do, on both of them and on the
    /// controller that stands in for the rig (`Flx2`).
    static let given: [MidiControl: MidiTarget] = {
        var map: [MidiControl: MidiTarget] = [:]
        for (layout, plays) in [(KontrolLayout.x1, x1), (.f1, f1)] {
            for (name, action) in plays {
                if let (control, style) = layout.find(name) { map[control] = MidiTarget(action: action, style: style) }
            }
        }
        return map.merging(Flx2.given) { own, _ in own }
    }()

    static let x1: [String: DubAction] = {
        var map: [String: DubAction] = [
            "FX1 DRY": .knob(.binStep), "FX1 ON": .fxToggle(0),
            "FX1 K1": .knob(.seaMix), "FX1 1": .fxToggle(1),
            "FX1 K2": .knob(.tripWet), "FX1 2": .fxToggle(2),
            "FX1 K3": .knob(.tankWet), "FX1 3": .fxToggle(3),
            "FX2 DRY": .knob(.sirenDub), "FX2 ON": .sirenPreset(0),
            "FX2 K1": .knob(.seaSpeed), "FX2 1": .fxTopsOut,
            "FX2 K2": .knob(.tripAgain), "FX2 2": .fxHold,
            "FX2 K3": .knob(.tankLong), "FX2 3": .fxKick,
            "HOTCUE": .fxChange,
        ]
        for (half, side) in [("L", DeckSide.a), ("R", .b)] {
            map["\(half) BROWSE"] = .browse(next: true)
            map["\(half) LOAD"] = .loadInto(side)
            map["\(half) LOOP TURN"] = .loopScale(side, double: true)
            map["\(half) LOOP"] = .loopToggle(side)
            map["\(half) FX1"] = .echoOut(side)
            map["\(half) FX2"] = .keyLock(side)
            // Two rows of two each, in the order the deck has them.
            for (i, name) in ["IN", "OUT", "BEAT◂", "BEAT▸"].enumerated() { map["\(half) \(name)"] = .deckCue(side, i) }
            for (i, name) in ["CUE", "CUP", "PLAY", "SYNC"].enumerated() {
                map["\(half) \(name)"] = .quickScratch(side, i)
            }
        }
        return map
    }()

    /// SIZE and BROWSE are left free.
    static let f1: [String: DubAction] = {
        var map: [String: DubAction] = [
            "DIAL": .browse(next: true), "PUSH": .loadSelection,
            "FILTER 1": .knob(.sirenDub), "FADER 1": .knob(.binStep),
            "FILTER 2": .knob(.seaSpeed), "FADER 2": .knob(.seaMix),
            "FILTER 3": .knob(.tripAgain), "FADER 3": .knob(.tripWet),
            "FILTER 4": .knob(.tankLong), "FADER 4": .knob(.tankWet),
            "SYNC": .fxTap, "QUANT": .fxHold, "CAPTURE": .fxChange,
            "REVERSE": .fxTopsOut, "TYPE": .fxSource,
            "PAD 16": .fxKick,
        ]
        for i in 0..<4 { map["STOP \(i + 1)"] = .fxToggle(i) }
        for i in 0..<8 { map["PAD \(i + 1)"] = .sampler(i) }
        // Five tones, the snare, the laser.
        for i in 0..<7 { map["PAD \(i + 9)"] = .sirenPreset(i) }
        return map
    }()
}
