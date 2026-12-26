//
//  KontrolLayout.swift
//  Dub
//
//  Where everything is on a Traktor Kontrol X1 (the first one) and an F1:
//  in what they say, and in what their lights are sent. The X1's comes from
//  `Opa-/x1-mk1-usb2midi` (Apache-2.0), the F1's from `shaduzlabs/cabl`
//  (MIT), `openAV-Ctlra` (BSD-3) and `node-traktor-f1` (ISC): facts read
//  there, no code taken. Never from Mixxx, which is GPL.
//

import Foundation

struct KontrolLayout {
    /// What is printed beside a control: whole for a list, and four letters
    /// at most for the corner of a pad, where the side goes without saying.
    struct Name {
        let whole: String, mark: String

        init(_ whole: String, _ mark: String? = nil) {
            self.whole = whole
            let isOnASide = whole.hasPrefix("L ") || whole.hasPrefix("R ")
            self.mark = mark ?? (isOnASide ? String(whole.dropFirst(2)) : whole)
        }
    }
    enum Light {
        case none
        /// These bytes, all the same.
        case white([Int])
        /// Three bytes from here on: blue, red, green.
        case colour(Int)
    }
    struct Button {
        let name: Name
        let byte: Int, bit: Int
        let light: Light
        /// Its place on the wire, so a saved map means the same for good.
        var number: UInt8 { UInt8(byte * 8 + bit) }
    }
    struct Knob {
        let name: Name
        let high: Int, low: Int
        var number: UInt8 { UInt8(64 + min(high, low)) }
    }
    /// An endless knob, whose place is half a byte.
    struct Dial {
        let name: Name
        let byte: Int, shift: Int
        var number: UInt8 { UInt8(100 + byte * 2 + shift / 4) }
    }

    /// Two digits: the byte of each bar in the order of `KontrolDigits`' bits.
    struct Screen {
        let left: [Int], right: [Int]
    }

    /// Its name in a map and on the screen.
    let device: String
    let usbProduct: Int
    /// What its report starts with, if it says.
    let reportID: UInt8?
    let reportLength: Int
    /// What its lights are sent with everything dark.
    let frame: [UInt8]
    let buttons: [Button]
    let knobs: [Knob]
    let dials: [Dial]
    var screen: Screen?

    static let usbVendor = 0x17CC

    func control(_ number: UInt8) -> MidiControl {
        MidiControl(device: device, kind: .change, channel: 0, number: number)
    }

    /// The control with this printed beside it, and what kind it is.
    func find(_ name: String) -> (MidiControl, MidiStyle)? {
        if let button = buttons.first(where: { $0.name.whole == name }) { return (control(button.number), .gate) }
        if let knob = knobs.first(where: { $0.name.whole == name }) { return (control(knob.number), .knob) }
        if let dial = dials.first(where: { $0.name.whole == name }) { return (control(dial.number), .turnTwos) }
        return nil
    }

    /// Both have a SHIFT, which is the keyboard's ⇧ until it is mapped.
    static let shifts: [MidiControl] = [x1, f1].compactMap { $0.find("SHIFT")?.0 }

    /// What is printed beside a control, for one of these.
    static func name(of control: MidiControl) -> Name? { names[control] }

    private static let names: [MidiControl: Name] = {
        var names: [MidiControl: Name] = [:]
        for layout in [x1, f1] {
            for button in layout.buttons { names[layout.control(button.number)] = button.name }
            for knob in layout.knobs { names[layout.control(knob.number)] = knob.name }
            for dial in layout.dials { names[layout.control(dial.number)] = dial.name }
        }
        return names
    }()

    private static func button(
        _ name: String, _ byte: Int, _ bit: Int, _ light: Int? = nil, as mark: String? = nil
    ) -> Button {
        Button(name: Name(name, mark), byte: byte, bit: bit, light: light.map { .white([$0]) } ?? .none)
    }

    private static func knob(_ name: String, _ mark: String, _ high: Int) -> Knob {
        Knob(name: Name(name, mark), high: high, low: high + 1)
    }

    // MARK: The X1. L and R are its two halves

    static let x1 = KontrolLayout(
        device: "Traktor Kontrol X1", usbProduct: 0x2305, reportID: nil, reportLength: 24,
        frame: [0x0C] + [UInt8](repeating: 0, count: 31),
        buttons: [
            button("L PLAY", 1, 0, 24), button("L CUE", 1, 1, 22), button("L BEAT◂", 1, 2, 20, as: "BT◂"),
            button("L OUT", 1, 3, 17), button("L FX2", 2, 0, 26), button("L FX1", 2, 1, 25),
            button("L IN", 3, 4, 18), button("L BEAT▸", 3, 5, 19, as: "BT▸"), button("L CUP", 3, 6, 21),
            button("L SYNC", 3, 7, 23), button("L LOAD", 4, 0), button("L LOOP", 4, 2),
            button("R PLAY", 3, 0, 10), button("R CUE", 3, 1, 12), button("R BEAT◂", 3, 2, 14, as: "BT◂"),
            button("R OUT", 3, 3, 15), button("R FX2", 5, 5, 28), button("R FX1", 5, 6, 27),
            button("R IN", 2, 4, 16), button("R BEAT▸", 2, 5, 13, as: "BT▸"), button("R CUP", 2, 6, 11),
            button("R SYNC", 2, 7, 9), button("R LOAD", 4, 1), button("R LOOP", 4, 3),
            button("FX1 ON", 4, 4, 8, as: "ON1"), button("FX1 1", 4, 5, 7, as: "1·1"),
            button("FX1 2", 4, 6, 6, as: "1·2"), button("FX1 3", 4, 7, 5, as: "1·3"),
            button("FX2 ON", 5, 0, 4, as: "ON2"), button("FX2 1", 5, 1, 3, as: "2·1"),
            button("FX2 2", 5, 2, 2, as: "2·2"), button("FX2 3", 5, 3, 1, as: "2·3"),
            button("SHIFT", 5, 4, 29, as: "SHFT"), button("HOTCUE", 5, 7, 31, as: "HOT"),
        ],
        knobs: [
            knob("FX1 DRY", "DRY1", 16), knob("FX1 K1", "K1·1", 20),
            knob("FX1 K2", "K1·2", 22), knob("FX1 K3", "K1·3", 18),
            knob("FX2 DRY", "DRY2", 12), knob("FX2 K1", "K2·1", 10),
            knob("FX2 K2", "K2·2", 8), knob("FX2 K3", "K2·3", 14),
        ],
        dials: [
            Dial(name: Name("L BROWSE", "BRWS"), byte: 6, shift: 0),
            Dial(name: Name("R BROWSE", "BRWS"), byte: 6, shift: 4),
            Dial(name: Name("L LOOP TURN", "SIZE"), byte: 7, shift: 0),
            Dial(name: Name("R LOOP TURN", "SIZE"), byte: 7, shift: 4),
        ])

    // MARK: The F1

    static let f1 = KontrolLayout(
        device: "Traktor Kontrol F1", usbProduct: 0x1120, reportID: 1, reportLength: 22,
        frame: [0x80] + [UInt8](repeating: 0, count: 80),
        buttons: f1Pads + f1Stops + [
            button("SHIFT", 3, 7, 21, as: "SHFT"), button("REVERSE", 3, 6, 20, as: "REV"), button("TYPE", 3, 5, 19),
            button("SIZE", 3, 4, 18), button("BROWSE", 3, 3, 17, as: "BRWS"), button("PUSH", 3, 2),
            button("SYNC", 4, 3, 24), button("QUANT", 4, 2, 23, as: "QNT"), button("CAPTURE", 4, 1, 22, as: "CAP"),
        ],
        knobs: f1Row("FILTER", "FL", from: 6) + f1Row("FADER", "FD", from: 14),
        dials: [Dial(name: Name("DIAL"), byte: 5, shift: 0)],
        screen: Screen(left: [13, 12, 11, 16, 15, 14, 10, 9], right: [5, 4, 3, 8, 7, 6, 2, 1]))

    /// They read like a page, 1 at the top left.
    private static let f1Pads: [Button] = (0..<16).map { i in
        Button(name: Name("PAD \(i + 1)", "P\(i + 1)"), byte: 1 + i / 8, bit: 7 - i % 8, light: .colour(25 + 3 * i))
    }

    /// Two lamps each, and wired from the right.
    private static let f1Stops: [Button] = (0..<4).map { i in
        let light = 79 - 2 * i
        return Button(name: Name("STOP \(i + 1)", "ST\(i + 1)"), byte: 4, bit: 7 - i, light: .white([light, light + 1]))
    }

    private static func f1Row(_ name: String, _ mark: String, from byte: Int) -> [Knob] {
        (0..<4).map { i in
            let low = byte + 2 * i
            return Knob(name: Name("\(name) \(i + 1)", "\(mark)\(i + 1)"), high: low + 1, low: low)
        }
    }
}
