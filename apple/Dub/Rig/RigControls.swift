//
//  RigControls.swift
//  Dub
//
//  The DUB FX rig as numbers: what every knob, switch and button on the
//  table is set to, and what that means to the engine. No drawing here.
//

import CoreGraphics
import DubCore
import Foundation

/// A knob on the table. The raw value is its name in the artwork's
/// manifest (`tools/rig-art/scene.js`), and in a saved MIDI map: never
/// rename one.
enum RigKnob: String, CaseIterable {
    case binStep
    case seaSpeed, seaDepth, seaAgain, seaMix
    case tankLong, tankBright, tankWet
    case tripTime, tripAgain, tripWet, tripWobble
    case trim
    case sirenDub
    case padsLoud

    /// Turned all the way, a hand travels this many points of the table.
    var travel: CGFloat { self == .binStep ? 200 : 130 }

    var label: String {
        switch self {
        case .binStep: return "Bass Bin"
        case .seaSpeed: return "Seasick speed"
        case .seaDepth: return "Seasick depth"
        case .seaAgain: return "Seasick again"
        case .seaMix: return "Seasick mix"
        case .tankLong: return "Thunder Tank long"
        case .tankBright: return "Thunder Tank bright"
        case .tankWet: return "Thunder Tank wet"
        case .tripTime: return "Round Trip time"
        case .tripAgain: return "Round Trip again"
        case .tripWet: return "Round Trip wet"
        case .tripWobble: return "Round Trip wobble"
        case .trim: return "Input trim"
        case .sirenDub: return "Siren dub"
        case .padsLoud: return "Samples loud"
        }
    }

    /// Off the end stops, how far round a full turn goes, either side of up.
    static let sweep: CGFloat = 140
}

/// Something to press.
enum RigKey: Hashable {
    case power(RigBox)
    /// BASS OUT or TOP OUT.
    case topsOut
    case hitTank
    /// A playback head: ½, ¾ or a whole beat.
    case head(Int)
    case tap
    case hold
    case source(RigSource)
    /// The source knob itself: on to the next.
    case nextSource
    /// The siren box, in its bank's order: five tones, the snare, the laser.
    case siren(Int)
    case change
    case pad(Int)

    /// Every name the artwork gives a thing to press.
    static let named: [String: RigKey] = {
        var all: [String: RigKey] = [
            "binLamp": .power(.bassBin), "binBat": .topsOut,
            "seaLamp": .power(.seasick), "seaBat": .power(.seasick),
            "tankLamp": .power(.thunderTank), "tankPaper": .hitTank,
            "tripLamp": .power(.roundTrip), "tripBat": .power(.roundTrip),
            "tap": .tap, "hold": .hold, "change": .change,
            "sourceRecord": .source(.record), "sourceSend": .source(.send), "sourceMic": .source(.mic),
            "selector": .nextSource, "snare": .siren(5), "laser": .siren(6),
        ]
        for i in 0..<3 { all["head\(i)"] = .head(i) }
        for i in 0..<5 { all["tone\(i)"] = .siren(i) }
        for i in 0..<SampleBank.count { all["pad\(i)"] = .pad(i) }
        return all
    }()

    /// What the key plays from the keyboard, where the map has one for it.
    var action: DubAction? {
        switch self {
        case .power(let box): return .fxToggle(RigBox.table.firstIndex(of: box) ?? 0)
        case .hitTank: return .fxKick
        case .tap: return .fxTap
        case .hold: return .fxHold
        case .change: return .fxChange
        case .siren(let i): return .sirenPreset(i)
        case .pad(let i): return .sampler(i)
        case .topsOut: return .fxTopsOut
        case .head(let i): return .fxHead(i)
        case .nextSource: return .fxSource
        case .source: return nil
        }
    }

    var label: String {
        switch self {
        case .power(let box): return box.title
        case .topsOut: return "Bass Bin, take out the top"
        case .hitTank: return "Hit the spring tank"
        case .head(let i): return "Round Trip, \(["half a beat", "three quarters of a beat", "one beat"][i])"
        case .tap: return "Tap the tempo"
        case .hold: return "Round Trip, hold"
        case .source(.record): return "What goes in: the record"
        case .source(.send): return "What goes in: the mixer's send"
        case .source(.mic): return "What goes in: a microphone"
        case .nextSource: return "What goes in"
        case .siren(let i): return "Siren key \(i + 1)"
        case .change: return "Change record"
        case .pad(let i): return "Sample \(i + 1)"
        }
    }
}

extension RigBox {
    /// The boxes as `DubAction.fxToggle` counts them — the order of the rack
    /// this table replaced, so a key mapped then still does its job.
    static let table: [RigBox] = [.bassBin, .seasick, .roundTrip, .thunderTank]

    var title: String {
        switch self {
        case .bassBin: return "Bass Bin"
        case .seasick: return "Seasick"
        case .thunderTank: return "Thunder Tank"
        case .roundTrip: return "Round Trip"
        }
    }
}

/// Everything the table is set to.
struct RigControls: Equatable {
    var source: RigSource = .record
    var on: Set<RigBox> = []
    /// Bass Bin's click, 0…10.
    var binStep = 3
    var topsOut = false
    /// Knobs, 0…1.
    var seaSpeed = 0.29
    var seaDepth = 0.65
    var seaAgain = 0.6
    var seaMix = 0.5
    var tankLong = 0.6
    var tankBright = 0.5
    var tankWet = 0.55
    /// ½ · ¾ · 1.
    var heads = [false, true, false]
    /// −1 half as long … 0 on the beat … 1 twice as long.
    var time = 0.0
    var again = 0.5
    var wet = 0.7
    var wobble = 0.3
    /// Decibels.
    var trimDb = 0.0
    /// The samples' level; `loudUnity` leaves them as they are.
    var loud = 0.75

    static let trimRangeDb = 12.0
    static let loudUnity = 0.75
    static let speedRangeHz = 0.05...8.0
    static let lastStep = 10
    /// TIME finds the beat again by itself within this much of it.
    static let timeCatch = 0.05

    /// Turns of the first wheel per second.
    var speedHz: Double {
        let r = Self.speedRangeHz
        return r.lowerBound * pow(r.upperBound / r.lowerBound, seaSpeed)
    }

    /// The second wheel's speed against the first's, as the phaser turns it.
    static let secondDisc = -0.618

    /// The samples' linear level.
    var loudLevel: Double { pow(loud / Self.loudUnity, 2) }

    // MARK: Knobs as positions

    /// Where a knob points, 0…1 between its end stops.
    func position(_ knob: RigKnob) -> Double {
        switch knob {
        case .binStep: return Double(binStep) / Double(Self.lastStep)
        case .seaSpeed: return seaSpeed
        case .seaDepth: return seaDepth
        case .seaAgain: return seaAgain
        case .seaMix: return seaMix
        case .tankLong: return tankLong
        case .tankBright: return tankBright
        case .tankWet: return tankWet
        case .tripTime: return (time + 1) / 2
        case .tripAgain: return again
        case .tripWet: return wet
        case .tripWobble: return wobble
        case .trim: return (trimDb / Self.trimRangeDb + 1) / 2
        case .padsLoud: return loud
        // The siren's knob belongs to the siren.
        case .sirenDub: return 0
        }
    }

    mutating func set(_ knob: RigKnob, to position: Double) {
        let p = min(max(position, 0), 1)
        switch knob {
        case .binStep: binStep = Int((p * Double(Self.lastStep)).rounded())
        case .seaSpeed: seaSpeed = p
        case .seaDepth: seaDepth = p
        case .seaAgain: seaAgain = p
        case .seaMix: seaMix = p
        case .tankLong: tankLong = p
        case .tankBright: tankBright = p
        case .tankWet: tankWet = p
        case .tripTime:
            let t = p * 2 - 1
            time = abs(t) < Self.timeCatch ? 0 : t
        case .tripAgain: again = p
        case .tripWet: wet = p
        case .tripWobble: wobble = p
        case .trim: trimDb = (p * 2 - 1) * Self.trimRangeDb
        case .padsLoud: loud = p
        case .sirenDub: break
        }
    }

    /// A head's key: up or down, and never the last one down — an echo with
    /// no head is a switched-off echo, and that has its own switch.
    mutating func toggleHead(_ i: Int) {
        guard heads.indices.contains(i) else { return }
        if heads[i], heads.filter({ $0 }).count == 1 { return }
        heads[i].toggle()
    }

    /// The heads as the strip prints them: `½ · ¾`.
    var headsText: String {
        zip(["½", "¾", "1"], heads).filter { $0.1 }.map { $0.0 }.joined(separator: " · ")
    }

    // MARK: What the engine is told

    /// The move a knob makes.
    func move(_ knob: RigKnob) -> RigMove? {
        switch knob {
        case .binStep: return binMove
        case .seaSpeed, .seaDepth, .seaAgain, .seaMix: return seaMove
        case .tankLong, .tankBright, .tankWet: return tankMove
        case .tripTime, .tripAgain, .tripWet, .tripWobble: return tripMove
        case .trim, .padsLoud, .sirenDub: return nil
        }
    }

    var binMove: RigMove { .bassBin(step: UInt8(binStep), topsOut: topsOut) }
    var seaMove: RigMove {
        .seasick(speedHz: Float(speedHz), depth: Float(seaDepth), again: Float(seaAgain), mix: Float(seaMix))
    }
    var tankMove: RigMove {
        .tank(long: Float(tankLong), bright: Float(tankBright), wet: Float(tankWet))
    }
    var tripMove: RigMove {
        .roundTrip(
            half: heads[0], threeQuarters: heads[1], whole: heads[2],
            time: Float(time), again: Float(again), wet: Float(wet), wobble: Float(wobble))
    }

    /// Everything, for an engine that has not been told yet.
    var allMoves: [RigMove] {
        [.source(source: source), binMove, seaMove, tankMove, tripMove]
            + RigBox.table.map { .switch(of: $0, on: on.contains($0)) }
    }
}

/// A tempo tapped by hand.
enum TapTempo {
    /// A gap between taps longer than this starts a new count.
    static let runGapSecs: TimeInterval = 2

    /// The mean of the last few intervals between presses, `taps` in
    /// seconds, oldest first. `nil` until `minTaps` taps belong together —
    /// two on the rig, three on a THRU deck's BPM, where fewer set the 1.
    static func bpm(_ taps: [TimeInterval], minTaps: Int = 2) -> Double? {
        var run: [TimeInterval] = []
        for t in taps {
            if let last = run.last, t - last > runGapSecs { run.removeAll() }
            run.append(t)
        }
        let recent = run.suffix(5)
        guard recent.count >= max(minTaps, 2), let first = recent.first, let last = recent.last
        else { return nil }
        let interval = (last - first) / Double(recent.count - 1)
        guard interval > 0 else { return nil }
        return 60 / interval
    }
}
