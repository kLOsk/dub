//
//  Flx2.swift
//  Dub
//
//  A DDJ-FLX2 stands in for two turntables and a mixer (PRD §5.6). Its
//  wheels, PLAY, CUE, faders and knobs never come here: the engine has them
//  (`DubEngine.controllerMidi`), and with them the map for those. This is the rest, which plays Dub like any
//  controller's buttons, each by the word printed on the unit where it has
//  one. Read off a real one: docs/investigations/DDJ-FLX2.md.
//

import Foundation

enum Flx2 {
    /// As macOS has it, for its MIDI and for its sound card.
    static let device = "DDJ-FLX2"

    /// The four things its pads can be, by the note of the first of eight.
    private enum Pads: UInt8, CaseIterable {
        case hotCue = 0x00, padFx = 0x10, loop = 0x60, sampler = 0x30

        var word: String {
            switch self {
            case .hotCue: return "HOT CUE"
            case .padFx: return "PAD FX"
            case .loop: return "LOOP"
            case .sampler: return "SAMPLER"
            }
        }
        var mark: String {
            switch self {
            case .hotCue: return "HC"
            case .padFx: return "FX"
            case .loop: return "LP"
            case .sampler: return "SM"
            }
        }
        func plays(_ side: DeckSide, _ i: Int) -> DubAction {
            switch self {
            case .hotCue: return .deckCue(side, i)
            // Five tones, the snare, the laser, and the echo.
            case .padFx: return i < 7 ? .sirenPreset(i) : .echoOut(side)
            case .loop: return .loopSize(side, i)
            case .sampler: return .sampler(i)
            }
        }
        func playsWithShift(_ side: DeckSide, _ i: Int) -> DubAction? {
            switch self {
            // The same cue, and SHIFT clears it.
            case .hotCue: return .deckCue(side, i)
            case .padFx:
                return [.fxToggle(0), .fxToggle(1), .fxToggle(2), .fxToggle(3), .fxHold, .fxKick, .fxTopsOut, .fxTap][i]
            case .loop: return [.loopScale(side, double: false), .loopScale(side, double: true), .loopToggle(side)][safe: i]
            case .sampler: return i < 4 ? .quickScratch(side, i) : nil
            }
        }
    }

    private struct Button {
        let name: KontrolLayout.Name
        let control: MidiControl
        let plays: DubAction
    }

    private static func note(_ channel: UInt8, _ number: UInt8) -> MidiControl {
        MidiControl(device: device, kind: .note, channel: channel, number: number)
    }

    private static let buttons: [Button] = {
        // SMART FADER and SMART CFX mix by themselves elsewhere. Dub does
        // not, but one plays a siren over the change and one is the change.
        var buttons = [
            Button(name: .init("SMART FADER", "SMRT"), control: note(6, 0x01), plays: .sirenPreset(0)),
            Button(name: .init("SMART CFX", "CFX"), control: note(6, 0x00), plays: .fxChange),
        ]
        for (half, side, ch) in [("L", DeckSide.a, UInt8(0)), ("R", .b, 1)] {
            func add(_ name: String, _ mark: String, _ control: MidiControl, _ plays: DubAction) {
                buttons.append(Button(name: .init("\(half) \(name)", mark), control: control, plays: plays))
            }
            // Held a little longer it says something else.
            add("BEAT SYNC", "SYNC", note(ch, 0x58), .echoOut(side))
            add("BEAT SYNC HELD", "SYN…", note(ch, 0x5C), .echoOut(side))
            // Onto the deck whose PLAY it is, and it plays.
            add("SHIFT PLAY", "⇧PLY", note(ch, 0x47), .instantDouble(toDeckB: side == .b))
            add("SHIFT HEADPHONES", "⇧HP", note(ch, side == .a ? 0x08 : 0x07), .keyLock(side))
            for pads in Pads.allCases {
                for i in 0..<8 {
                    let number = pads.rawValue + UInt8(i)
                    add("\(pads.word) \(i + 1)", "\(pads.mark)\(i + 1)", note(7 + ch * 2, number), pads.plays(side, i))
                    if let plays = pads.playsWithShift(side, i) {
                        add("SHIFT \(pads.word) \(i + 1)", "⇧\(pads.mark)\(i + 1)", note(8 + ch * 2, number), plays)
                    }
                }
            }
        }
        return buttons
    }()

    /// What it plays before the DJ has mapped anything.
    static let given: [MidiControl: MidiTarget] = Dictionary(
        uniqueKeysWithValues: buttons.map { ($0.control, MidiTarget(action: $0.plays, style: .gate)) })

    static let shifts = [note(0, 0x3F), note(1, 0x3F)]

    /// Whether it says this only with SHIFT held.
    static func needsShift(_ control: MidiControl) -> Bool { shifted.contains(control) }
    private static let shifted = Set(names.filter { $0.value.whole.contains(" SHIFT ") }.keys)

    /// What is printed beside the controls that stand in for the rig, by what
    /// they say. For the picture of it in map mode only: they never come here.
    static let printed = [
        "CC34": "WHEEL", "CC33": "WHEEL", "CC0": "TEMPO", "CC7": "HIGH", "CC11": "MID", "CC15": "LOW",
        "CC23": "CFX", "CC24": "CFX", "CC19": "VOL", "CC31": "FADER", "N11": "PLAY", "N12": "CUE", "N84": "PHONES",
    ]

    static func name(of control: MidiControl) -> KontrolLayout.Name? { names[control] }
    private static let names: [MidiControl: KontrolLayout.Name] = {
        var names = Dictionary(uniqueKeysWithValues: buttons.map { ($0.control, $0.name) })
        for (shift, half) in zip(shifts, ["L", "R"]) { names[shift] = .init("\(half) SHIFT", "SHFT") }
        // The pads that do nothing with SHIFT until the DJ maps them.
        for (half, ch) in [("L", UInt8(0)), ("R", 1)] {
            for pads in Pads.allCases {
                for i in 0..<8 where names[note(8 + ch * 2, pads.rawValue + UInt8(i))] == nil {
                    names[note(8 + ch * 2, pads.rawValue + UInt8(i))] =
                        .init("\(half) SHIFT \(pads.word) \(i + 1)", "⇧\(pads.mark)\(i + 1)")
                }
            }
        }
        return names
    }()
}

extension Array {
    fileprivate subscript(safe i: Int) -> Element? { indices.contains(i) ? self[i] : nil }
}
