import XCTest

@testable import Dub

/// The X1 and the F1 read off their USB ports: what their reports mean,
/// what their lights are sent, and that mapping one needs no guessing.
final class KontrolTests: XCTestCase {

    private func report(_ layout: KontrolLayout, _ set: [Int: UInt8] = [:]) -> [UInt8] {
        var bytes = [UInt8](repeating: 0, count: layout.reportLength)
        if let id = layout.reportID { bytes[0] = id }
        for (i, byte) in set { bytes[i] = byte }
        return bytes
    }

    private func names(_ events: [MidiEvent]) -> [String] {
        events.map { "\($0.control.printed ?? "?") \($0.value)" }
    }

    /// Every number means one control, and every light and byte is there.
    func testTheLayoutsHoldTogether() {
        for layout in [KontrolLayout.x1, .f1] {
            let numbers = layout.buttons.map(\.number) + layout.knobs.map(\.number) + layout.dials.map(\.number)
            XCTAssertEqual(Set(numbers).count, numbers.count, layout.device)
            XCTAssertTrue(numbers.allSatisfy { $0 < 128 })
            let names = layout.buttons.map(\.name) + layout.knobs.map(\.name) + layout.dials.map(\.name)
            XCTAssertEqual(Set(names.map(\.whole)).count, names.count)
            XCTAssertEqual(names.map(\.mark).filter { $0.count > 4 }, [], "too long for a pad's corner")
            let bytes = layout.buttons.map(\.byte) + layout.knobs.flatMap { [$0.high, $0.low] } + layout.dials.map(\.byte)
            XCTAssertTrue(bytes.allSatisfy { $0 < layout.reportLength })
            let lights = layout.buttons.flatMap { button -> [Int] in
                switch button.light {
                case .none: return []
                case .white(let bytes): return bytes
                case .colour(let byte): return [byte, byte + 1, byte + 2]
                }
            }
                + (layout.screen.map { $0.left + $0.right } ?? [])
            XCTAssertEqual(Set(lights).count, lights.count, layout.device)
            XCTAssertTrue(lights.allSatisfy { $0 > 0 && $0 < layout.frame.count })
        }
        XCTAssertEqual(KontrolLayout.x1.buttons.count, 34)
        XCTAssertEqual(KontrolLayout.f1.buttons.count, 29)
        XCTAssertEqual(KontrolLayout.f1.frame.count, 81)
    }

    func testTheX1Speaks() {
        var x1 = Kontrol(.x1)
        XCTAssertEqual(x1.read(report(.x1, [1: 1, 6: 0x0F])), [], "the first report is where it stands")
        XCTAssertEqual(names(x1.read(report(.x1, [1: 1, 6: 0x0F]))), [])
        XCTAssertEqual(names(x1.read(report(.x1, [1: 3, 6: 0x0F]))), ["L CUE 127"])
        // Over the edge of its sixteen steps, and the other half beside it.
        XCTAssertEqual(names(x1.read(report(.x1, [1: 1, 6: 0x11]))), ["L CUE 0", "L BROWSE 2", "R BROWSE 1"])
        XCTAssertEqual(names(x1.read(report(.x1, [1: 1, 6: 0x1F]))), ["L BROWSE 126"])
        XCTAssertEqual(MidiStyle.turnTwos.steps(126), -2)
        XCTAssertEqual(x1.read([1, 2, 3]), [], "half a report is none")
    }

    /// A knob at rest trembles, and gets to both of its ends.
    func testAKnobHoldsStill() {
        var x1 = Kontrol(.x1)
        func turn(_ raw: Int) -> [MidiEvent] {
            x1.read(report(.x1, [16: UInt8(raw >> 8), 17: UInt8(raw & 0xFF)]))
        }
        _ = turn(2000)
        XCTAssertEqual([2005, 1994, 2009].flatMap(turn), [])
        let moved = turn(2400)
        XCTAssertEqual(names(moved), ["FX1 DRY 74"])
        XCTAssertEqual(moved.first?.position ?? 0, 2400.0 / 4095, accuracy: 1e-9)
        XCTAssertEqual(moved.first?.style, .knob)
        XCTAssertEqual(turn(4085).first?.position, 1)
        XCTAssertEqual(turn(4095), [])
        XCTAssertEqual(turn(9).first?.position, 0)
    }

    func testTheF1Speaks() {
        var f1 = Kontrol(.f1)
        _ = f1.read(report(.f1))
        XCTAssertEqual(names(f1.read(report(.f1, [1: 0x80, 2: 0x01, 4: 0x40]))), ["PAD 1 127", "PAD 16 127", "STOP 2 127"])
        XCTAssertEqual(
            names(f1.read(report(.f1, [5: 0xFF, 20: 0xFF, 21: 0x0F]))),
            ["PAD 1 0", "PAD 16 0", "STOP 2 0", "DIAL 127", "FADER 4 127"])
        var other = report(.f1, [1: 0x80])
        other[0] = 2
        XCTAssertEqual(f1.read(other), [], "some other report")
    }

    func testTheirLights() throws {
        var x1 = Kontrol(.x1)
        let play = KontrolLayout.x1.control(8)
        XCTAssertEqual(play.legend, "PLAY")
        XCTAssertTrue(x1.light([MidiEvent(play, value: 127)]))
        XCTAssertFalse(x1.light([MidiEvent(play, value: 127)]), "nothing new to send")
        XCTAssertEqual(x1.frame[24], 127)
        XCTAssertEqual(x1.frame[0], 0x0C)
        XCTAssertTrue(x1.light([MidiEvent(play, value: 1)]))
        XCTAssertEqual(x1.frame[24], 5)
        XCTAssertTrue(x1.light([MidiEvent(play, value: 0)]))
        XCTAssertEqual(x1.frame, KontrolLayout.x1.frame)

        var f1 = Kontrol(.f1)
        let pad = try XCTUnwrap(KontrolLayout.f1.buttons.first { $0.name.whole == "PAD 2" })
        var pink = MidiEvent(KontrolLayout.f1.control(pad.number), value: 127)
        pink.tint = MidiTint(red: 120, green: 10, blue: 60)
        XCTAssertTrue(f1.light([pink]))
        XCTAssertEqual(Array(f1.frame[27...31]), [0, 60, 120, 10, 0])
        pink.value = 1
        XCTAssertTrue(f1.light([pink]))
        XCTAssertEqual(Array(f1.frame[27...31]), [0, 2, 4, 1, 0])
    }

    /// 0 has every bar but the middle one, 1 the two on the right.
    func testItsTwoDigits() {
        var f1 = Kontrol(.f1)
        XCTAssertTrue(f1.show(KontrolDigits(10)))
        // Right: dot, middle, then the six around it. Left the same.
        XCTAssertEqual(Array(f1.frame[1...8]), [0, 0, 127, 127, 127, 127, 127, 127])
        XCTAssertEqual(Array(f1.frame[9...16]), [0, 0, 127, 127, 0, 0, 0, 0])
        XCTAssertFalse(f1.show(KontrolDigits(10)))
        XCTAssertTrue(f1.show(KontrolDigits(110)))
        XCTAssertEqual(f1.frame[1], 127, "the dot is the hundred")
        XCTAssertTrue(f1.show(.dark))
        XCTAssertEqual(f1.frame, KontrolLayout.f1.frame)
        var x1 = Kontrol(.x1)
        XCTAssertFalse(x1.show(KontrolDigits(88)))

        XCTAssertEqual(KontrolDigits(.left(9.9), tempo: 0), KontrolDigits(9))
        XCTAssertEqual(KontrolDigits(.knob(1), tempo: 0), KontrolDigits(99))
        XCTAssertEqual([92.4, 92.6, 92.4, 93.1].reduce(into: [Int]()) {
            $0.append(KontrolDigits.whole($1, was: $0.last))
        }, [92, 92, 92, 93])
    }

    /// Every name in the starting maps is on the controller, and every
    /// control can do what it was given.
    func testTheStartingMapsHoldTogether() throws {
        for (layout, plays) in [(KontrolLayout.x1, KontrolMap.x1), (.f1, KontrolMap.f1)] {
            for (name, action) in plays {
                let (control, style) = try XCTUnwrap(layout.find(name), "\(layout.device) has no \(name)")
                XCTAssertEqual(KontrolMap.given[control]?.action, action)
                XCTAssertEqual(DubAction(id: action.id), action, name)
                switch style {
                case .knob: XCTAssertTrue(action.isKnob, name)
                case .turnTwos: XCTAssertEqual(action.turnPair?.right, action, name)
                default:
                    XCTAssertFalse(action.isKnob, name)
                    XCTAssertTrue(action.turnPair == nil, name)
                }
            }
            let free = (layout.buttons.map(\.name) + layout.knobs.map(\.name) + layout.dials.map(\.name))
                .map(\.whole).filter { plays[$0] == nil }
            XCTAssertEqual(free, layout.device == KontrolLayout.f1.device ? ["SHIFT", "SIZE", "BROWSE"] : ["SHIFT"])
            // Two of one thing on one controller only where it has a pair of them.
            let twice = Dictionary(grouping: plays.values, by: { $0 }).filter { $0.value.count > 1 }.keys
            XCTAssertEqual(Set(twice), layout.device == KontrolLayout.x1.device ? [.browse(next: true)] : [])
        }
    }

    /// Cue and loop come out as themselves on a lamp, not as pale versions.
    func testColoursKeepTheirHue() {
        let loop = MidiTint(DubColor.loop)
        XCTAssertGreaterThan(Int(loop.green), 5 * Int(loop.red))
        XCTAssertGreaterThan(loop.green, loop.blue)
        XCTAssertEqual(MidiTint(.white), .white)
    }
}

/// Mapped: the desk is told what the port would tell it.
@MainActor
final class KontrolDeskTests: XCTestCase {

    private final class Table: MidiHands {
        var mapMode = false
        var mapArmed: DubAction?
        var pressed: [DubAction] = []
        var shifted: [DubAction] = []
        var holding: Set<DubAction> = []
        var lit = false
        var on: Set<DubAction> = []
        var missing: Set<DubAction> = []
        func press(_ action: DubAction, times: Int, shift: Bool) {
            pressed += Array(repeating: action, count: times)
            if shift { shifted.append(action) }
        }
        func hold(_ action: DubAction, down: Bool) {
            if down { pressed.append(action); holding.insert(action) } else { holding.remove(action) }
        }
        func turn(_ knob: RigKnob, to position: Double) {}
        func position(of knob: RigKnob) -> Double? { 0.5 }
        func isLit(_ action: DubAction) -> Bool? { lit || on.contains(action) }
        func isThere(_ action: DubAction) -> Bool { !missing.contains(action) }
        var reading: KontrolReading?
        func tint(of action: DubAction) -> MidiTint { .white }
    }

    private var saved = DubKeymapStore.shared
    private var suite = ""
    private var table = Table()
    private var sent: [MidiEvent] = [], shown: [KontrolDigits] = []
    private var clock = 10.0
    private var desk = MidiDesk(hands: nil, send: { _ in })
    private var store: DubKeymapStore { .shared }

    override func setUp() async throws {
        saved = DubKeymapStore.shared
        suite = "dub.tests.kontrol.\(UUID().uuidString)"
        try restart()
        table = Table()
        (sent, shown, clock) = ([], [], 10)
        desk = MidiDesk(hands: table, send: { [weak self] in self?.sent += $0 }, show: { [weak self] in self?.shown.append($0) })
    }

    override func tearDown() async throws {
        DubKeymapStore.shared = saved
        UserDefaults(suiteName: suite)?.removePersistentDomain(forName: suite)
    }

    /// As when Dub is opened again.
    private func restart() throws {
        let plugged = store.controllers
        DubKeymapStore.shared = DubKeymapStore(defaults: try XCTUnwrap(UserDefaults(suiteName: suite)))
        if store !== saved { store.controllers = DubKeymapStore.shared === saved ? [] : plugged }
    }

    private func say(_ name: String, _ value: UInt8, on layout: KontrolLayout = .x1) throws {
        let (control, style) = try XCTUnwrap(layout.find(name), name)
        var event = MidiEvent(control, value: value)
        event.style = style
        clock += 0.05
        desk.hear([event], at: clock)
    }

    private func tap(_ name: String, on layout: KontrolLayout = .x1) throws {
        try say(name, 127, on: layout)
        try say(name, 0, on: layout)
    }

    private func map(_ action: DubAction, _ learn: () throws -> Void) rethrows {
        table.mapMode = true
        desk.mapModeChanged()
        table.mapArmed = action
        desk.armed()
        try learn()
        table.mapMode = false
        desk.mapModeChanged()
    }

    /// The last thing a control's light was sent.
    private func light(_ name: String, on layout: KontrolLayout = .x1) -> UInt8? {
        sent.last { $0.control == layout.find(name)?.0 }?.value
    }

    func testOneTouchMapsIt() throws {
        desk.plugged([KontrolLayout.x1.device])
        func arm(_ action: DubAction) {
            table.mapArmed = action
            desk.armed()
        }
        table.mapMode = true
        desk.mapModeChanged()

        arm(.loopToggle(.a))
        // A sleeve on a knob is no answer, nor is a knob for a button.
        for value: UInt8 in [40, 41, 60, 90] { try say("FX1 DRY", value) }
        XCTAssertNotNil(table.mapArmed)
        try say("L IN", 127)
        XCTAssertNil(table.mapArmed)
        let binding = try XCTUnwrap(store.midi(for: .loopToggle(.a)))
        XCTAssertEqual(binding.style, .gate)
        XCTAssertFalse(binding.canFlip, "there is nothing to correct")
        // However long it is held.
        clock += 3
        desk.settleUp(at: clock)
        try say("L IN", 0)
        XCTAssertEqual(store.midi(for: .loopToggle(.a)), binding)

        arm(.browse(next: true))
        try say("L BROWSE", 1)
        XCTAssertNil(table.mapArmed)
        arm(.knob(.tankWet))
        try say("FX1 DRY", 90)
        XCTAssertNotNil(table.mapArmed)
        try say("FX1 DRY", 95)
        XCTAssertNil(table.mapArmed)

        table.mapMode = false
        sent = []
        desk.mapModeChanged()
        XCTAssertEqual(sent.first { $0.control.printed == "L IN" }?.value, 1, "mapped and off: a glow")
        try say("L IN", 127)
        try say("L IN", 0)
        try say("L BROWSE", 127)
        XCTAssertEqual(table.pressed, [.loopToggle(.a), .browse(next: false)])
        table.lit = true
        sent = []
        desk.showLights()
        XCTAssertEqual(light("L IN"), 127)
    }

    /// Plugged in and played, with nothing mapped; gone when unplugged.
    func testItComesWithAMap() throws {
        XCTAssertNil(store.midi(for: .loopToggle(.a)))
        table.missing = [.sampler(3)]
        desk.plugged([KontrolLayout.x1.device, KontrolLayout.f1.device])
        XCTAssertEqual(store.midi(for: .loopToggle(.a))?.control.printed, "L LOOP")
        try tap("R IN")
        try tap("L LOAD")
        try say("L LOOP TURN", 126)
        try say("R BROWSE", 2)
        try tap("PAD 14", on: .f1)
        XCTAssertEqual(table.pressed, [
            .deckCue(.b, 0), .loadInto(.a), .loopScale(.a, double: false), .loopScale(.a, double: false),
            .browse(next: true), .browse(next: true), .sirenPreset(5),
        ])
        XCTAssertEqual(light("R IN"), 1)
        XCTAssertEqual(light("PAD 3", on: .f1), 1)
        XCTAssertEqual(light("PAD 4", on: .f1), 0, "an empty pad stays dark")
        XCTAssertNil(light("SIZE", on: .f1), "nothing on it")
        // The names on the screen are those of the one in hand.
        table.mapMode = true
        try tap("SHIFT", on: .f1)
        XCTAssertEqual(store.midi(for: .fxToggle(1))?.control.printed, "STOP 2")
        try tap("SHIFT")
        XCTAssertEqual(store.midi(for: .fxToggle(1))?.control.printed, "FX1 1")
        table.mapMode = false
        let revision = store.revision
        try tap("PAD 14", on: .f1)
        XCTAssertEqual(store.revision, revision, "playing redraws nothing")
        XCTAssertEqual(store.midis(for: .fxToggle(1)).count, 2)
        XCTAssertFalse(store.hasOverrides)
        desk.plugged([])
        XCTAssertNil(store.midi(for: .loopToggle(.a)))
    }

    /// The DJ's map goes over it: a control has one job, an action one place
    /// on a controller, and what was taken away stays away.
    func testTheDjsMapGoesOverIt() throws {
        desk.plugged([KontrolLayout.x1.device, KontrolLayout.f1.device])
        try map(.keyLock(.a)) { try tap("L IN") }
        try map(.fxChange) { try tap("R PLAY") }
        func check(_ when: String) throws {
            table.pressed = []
            for name in ["L IN", "R PLAY", "HOTCUE"] { try tap(name) }
            try tap("CAPTURE", on: .f1)
            XCTAssertEqual(table.pressed, [.keyLock(.a), .fxChange, .fxChange], when)
            XCTAssertNil(store.midi(for: .deckCue(.a, 0)), when)
        }
        try check("mapped")
        try restart()
        try check("opened again")

        store.clear(.keyLock(.a))
        store.clear(.browse(next: false))
        table.pressed = []
        try tap("L IN")
        try say("L BROWSE", 1)
        try say("DIAL", 1, on: .f1)
        XCTAssertEqual(table.pressed, [], "a control taken away does nothing, not what it did at first")

        // Back on its own button is back to how it came.
        try map(.fxChange) { try tap("HOTCUE") }
        XCTAssertNil(store.midi.own[DubAction.fxChange.id])
        XCTAssertFalse(store.midi.off.contains(try XCTUnwrap(KontrolLayout.x1.find("HOTCUE")?.0)))
        store.reset()
        XCTAssertFalse(store.hasOverrides)
        try restart()
        try tap("L IN")
        try say("L BROWSE", 1)
        XCTAssertEqual(table.pressed, [.deckCue(.a, 0), .browse(next: true)])
    }

    /// The controller's SHIFT is the keyboard's where nothing is mapped with
    /// it.
    func testItsShiftIsAShift() throws {
        desk.plugged([KontrolLayout.x1.device])
        XCTAssertEqual(light("SHIFT"), 1)
        try say("SHIFT", 127)
        XCTAssertEqual(light("SHIFT"), 127)
        try tap("L IN")
        try say("SHIFT", 0)
        try tap("L OUT")
        XCTAssertEqual(table.pressed, [.deckCue(.a, 0), .deckCue(.a, 1)])
        XCTAssertEqual(table.shifted, [.deckCue(.a, 0)])
        // Pulled out with it held.
        try say("SHIFT", 127)
        desk.plugged([])
        desk.plugged([KontrolLayout.x1.device])
        try tap("L OUT")
        XCTAssertEqual(table.shifted, [.deckCue(.a, 0)])
    }

    /// SHIFT and a button are one control to map, beside the button alone.
    func testShiftAndAButtonAreOneControl() throws {
        desk.plugged([KontrolLayout.x1.device])
        try map(.toStart(.b)) {
            try tap("SHIFT")
            XCTAssertEqual(table.mapArmed, .toStart(.b), "SHIFT alone is no answer")
            try say("SHIFT", 127)
            try tap("L IN")
            try say("SHIFT", 0)
        }
        XCTAssertNil(table.mapArmed)
        func check(_ when: String) throws {
            table.pressed = []
            table.shifted = []
            try tap("L IN")
            try say("SHIFT", 127)
            try tap("L IN")
            // The one beside it has nothing of its own with SHIFT.
            try tap("L OUT")
            try say("SHIFT", 0)
            XCTAssertEqual(table.pressed, [.deckCue(.a, 0), .toStart(.b), .deckCue(.a, 1)], when)
            XCTAssertEqual(table.shifted, [.deckCue(.a, 1)], when)
        }
        try check("mapped")
        let control = try XCTUnwrap(store.midi(for: .toStart(.b))?.control)
        XCTAssertEqual(control.printed, "SHIFT L IN")
        XCTAssertEqual(control.legend, "⇧IN")
        try restart()
        try check("opened again")

        // A cue mapped there is played, not cleared.
        try map(.deckCue(.b, 7)) {
            try say("SHIFT", 127)
            try tap("L IN")
            try say("SHIFT", 0)
        }
        table.pressed = []
        table.shifted = []
        try say("SHIFT", 127)
        try tap("L IN")
        XCTAssertEqual(table.pressed, [.deckCue(.b, 7)])
        XCTAssertEqual(table.shifted, [])
    }

    /// SHIFT let go before the button: it comes up as what it went down as,
    /// or a siren would sound on.
    func testShiftMayBeLetGoFirst() throws {
        desk.plugged([KontrolLayout.x1.device])
        try map(.sirenPreset(2)) {
            try say("SHIFT", 127)
            try say("L IN", 127)
            try say("SHIFT", 0)
            try say("L IN", 0)
        }
        try say("SHIFT", 127)
        try say("L IN", 127)
        XCTAssertEqual(table.holding, [.sirenPreset(2)])
        try say("SHIFT", 0)
        try say("L IN", 0)
        XCTAssertEqual(table.holding, [])
        // And the other way round.
        try map(.sirenPreset(3)) { try tap("L OUT") }
        try say("L OUT", 127)
        try say("SHIFT", 127)
        try say("L OUT", 0)
        XCTAssertEqual(table.holding, [])
    }

    /// The light is the button's, whichever of its two it shows.
    func testALightShowsWhatIsInReach() throws {
        desk.plugged([KontrolLayout.x1.device])
        try map(.keyLock(.b)) {
            try say("SHIFT", 127)
            try tap("L IN")
            try say("SHIFT", 0)
        }
        table.on = [.keyLock(.b)]
        desk.showLights(at: clock)
        XCTAssertEqual(light("L IN"), 1, "the cue's")
        try say("SHIFT", 127)
        XCTAssertEqual(light("L IN"), 127, "key lock's")
        try say("SHIFT", 0)
        XCTAssertEqual(light("L IN"), 1)
        XCTAssertFalse(sent.contains { $0.control.layer != nil }, "no light is called SHIFT and something")
    }

    func testTheDigits() throws {
        table.reading = .tempo(92.4)
        desk.plugged([KontrolLayout.x1.device])
        XCTAssertEqual(shown, [], "an X1 has none")
        desk.plugged([KontrolLayout.f1.device])
        XCTAssertEqual(shown, [KontrolDigits(92)])
        table.reading = .tempo(92.6)
        desk.showLights(at: clock)
        table.reading = .tempo(174)
        desk.showLights(at: clock)
        XCTAssertEqual(shown, [KontrolDigits(92), KontrolDigits(174)])
        shown = []
        try say("FADER 2", 60, on: .f1)
        try say("FADER 2", 90, on: .f1)
        XCTAssertEqual(shown, [KontrolDigits(50)], "where the knob in Dub stands")
        desk.showLights(at: clock + 2)
        table.reading = .left(12.7)
        desk.showLights(at: clock + 2)
        table.reading = nil
        desk.showLights(at: clock + 2)
        XCTAssertEqual(shown, [50, 174, 12].map(KontrolDigits.init) + [.dark])
        // Back after a pulled cable: it has forgotten, and is told again.
        table.reading = .left(11)
        desk.plugged([])
        desk.plugged([KontrolLayout.f1.device])
        XCTAssertEqual(shown.last, KontrolDigits(11))
    }
}
