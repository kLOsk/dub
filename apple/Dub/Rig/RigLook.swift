//
//  RigLook.swift
//  Dub
//
//  What the table shows, in two parts: `RigLook` is what the hands have
//  done, and changes when they do something; `RigReading` moves on its own
//  and is read off the engine while the table is on screen.
//

import DubCore
import Foundation
import UniformTypeIdentifiers

struct RigLook: Equatable {
    /// One of the eight pads.
    struct Pad: Equatable {
        /// Written on the tape under it; `nil` is an empty pad.
        var name: String?
        var playing = false
        /// Its file is gone.
        var missing = false
        /// The key that fires it.
        var legend: String?

        /// What somebody would write on the tape: a file's name without its
        /// ending. A name the DJ gave the pad stays as it is.
        static func tape(_ name: String?) -> String? {
            guard let name else { return nil }
            let file = name as NSString
            let ending = UTType(filenameExtension: file.pathExtension)
            return ending?.conforms(to: .audio) == true ? file.deletingPathExtension : name
        }
    }

    var controls = RigControls()
    var held = false
    var change: RigChange = .playing
    var sirenDown: Set<Int> = []
    /// The key printed on each siren button, where one is bound.
    var sirenLegends: [String?] = []
    var sirenDub = 0.0
    var pads = [Pad](repeating: Pad(), count: SampleBank.count)

    func position(_ knob: RigKnob) -> Double {
        knob == .sirenDub ? sirenDub : controls.position(knob)
    }

    /// The echo is going round and round, by HOLD or by the swap.
    var isHolding: Bool { held || change.holdsTheRoom }

    /// Whether a key's own light is on.
    func isLit(_ key: RigKey) -> Bool {
        switch key {
        case .power(let box): return controls.on.contains(box)
        case .head(let i): return controls.heads[i] && controls.on.contains(.roundTrip)
        case .hold: return isHolding
        case .change: return change.holdsTheRoom
        case .siren(let i): return sirenDown.contains(i)
        case .pad(let i): return pads.indices.contains(i) && pads[i].playing
        case .topsOut: return controls.topsOut
        case .source(let s): return controls.source == s
        case .hitTank, .tap, .nextSource: return false
        }
    }
}

struct RigReading {
    /// Turns.
    var wheels: [Double] = [0, 0]
    /// Linear levels.
    var echo = 0.0
    var springs = 0.0
    var input = 0.0
    /// The echo's loop, in seconds: how fast its tape runs.
    var loopSecs = 0.0

    /// Where a VU needle stands for `level`, 0…1. A real one moves with the
    /// voltage, not the decibels, and its 0 is seven tenths of the way.
    static func needle(_ level: Double) -> Double {
        let zero = 0.2
        return min(max(level / zero * 0.71, 0), 1.06)
    }
}
