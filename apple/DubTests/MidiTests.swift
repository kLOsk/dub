import XCTest

@testable import Dub

/// MIDI beside the keys: what a controller's messages are, what Dub takes a
/// button or knob for while mapping, and what it does with it afterwards.
/// No controller is needed: `MidiDesk` is told what one would say.
@MainActor
final class MidiTests: XCTestCase {

    // MARK: A controller and a table to try it on

    private final class Table: MidiHands {
        var mapMode = false
        var mapArmed: DubAction?
        var pressed: [DubAction] = []
        var holding: [DubAction] = []
        var knobs: [RigKnob: Double] = [:]
        var lit: Set<DubAction> = []

        func press(_ action: DubAction, times: Int, shift: Bool) {
            for _ in 0..<times { pressed.append(action) }
        }
        func hold(_ action: DubAction, down: Bool) {
            if down { holding.append(action) } else { holding.removeAll { $0 == action } }
        }
        func turn(_ knob: RigKnob, to position: Double) {
            knobs[knob] = knob == .binStep ? (position * 10).rounded() / 10 : position
        }
        func position(of knob: RigKnob) -> Double? { knobs[knob] }
        func isLit(_ action: DubAction) -> Bool? { lit.contains(action) }
        func isThere(_ action: DubAction) -> Bool { true }
        var reading: KontrolReading?
        func tint(of action: DubAction) -> MidiTint { MidiTint(red: 100, green: 0, blue: 50) }
    }

    private var savedStore: DubKeymapStore?
    private var suiteName = ""
    private var table = Table()
    private var sent: [MidiEvent] = []
    private var desk = MidiDesk(hands: nil, send: { _ in })
    private var clock: TimeInterval = 100

    override func setUp() async throws {
        savedStore = DubKeymapStore.shared
        suiteName = "dub.tests.midi.\(UUID().uuidString)"
        DubKeymapStore.shared = DubKeymapStore(defaults: try XCTUnwrap(UserDefaults(suiteName: suiteName)))
        table = Table()
        sent = []
        clock = 100
        desk = MidiDesk(hands: table, send: { [weak self] in self?.sent += $0 })
        desk.plugged(["Pad"])
    }

    override func tearDown() async throws {
        if let savedStore { DubKeymapStore.shared = savedStore }
        UserDefaults(suiteName: suiteName)?.removePersistentDomain(forName: suiteName)
    }

    private func note(_ n: UInt8, on device: String = "Pad") -> MidiControl {
        MidiControl(device: device, kind: .note, channel: 0, number: n)
    }
    private func cc(_ n: UInt8) -> MidiControl {
        MidiControl(device: "Pad", kind: .change, channel: 0, number: n)
    }

    /// Say `value` on `control`, `after` seconds from the last.
    private func say(_ control: MidiControl, _ value: UInt8, after: TimeInterval = 0.1) {
        clock += after
        desk.hear([MidiEvent(control, value: value)], at: clock)
    }

    private func map(_ action: DubAction, _ body: () -> Void) {
        table.mapMode = true
        desk.mapModeChanged()
        table.mapArmed = action
        desk.armed()
        body()
        clock += 2
        desk.settleUp(at: clock)
        table.mapMode = false
        desk.mapModeChanged()
    }

    private var store: DubKeymapStore { .shared }

    // MARK: Reading

    func testReadsWhatControllersSay() {
        let events = MidiEvent.read(
            [
                0x2093_2440,  // note 36 down on channel 4
                0x1000_00F8,  // clock
                0x2083_2440,  // and up, with a release velocity
                0x3016_7E00, 0x0000_0000,  // two words of a manufacturer message
                0x2093_2400,  // the other way to say up
                0x20B0_1540,  // CC 21
                0x20D0_4000,  // pressure
                0x20E1_7F7F,  // pitch bend at the top
            ], from: "Pad")
        let pad = MidiControl(device: "Pad", kind: .note, channel: 3, number: 36)
        XCTAssertEqual(events.map(\.control), [
            pad, pad, pad, cc(21), MidiControl(device: "Pad", kind: .bend, channel: 1, number: 0),
        ])
        XCTAssertEqual(events.map(\.value), [64, 0, 0, 64, 127])
        XCTAssertEqual(events.last?.position ?? 0, 1, accuracy: 1e-9)
    }

    func testALightIsTheSameMessageBack() {
        for control in [note(36), cc(21), MidiControl(device: "Pad", kind: .bend, channel: 1, number: 0)] {
            let event = MidiEvent(control, value: 99)
            XCTAssertEqual(MidiEvent.read([event.word], from: "Pad").first?.control, control)
            XCTAssertEqual(MidiEvent.read([event.word], from: "Pad").first?.value, 99)
        }
    }

    // MARK: Gate and latch

    /// A button that says off when it is let go is a gate, and only its
    /// press counts afterwards.
    func testAButtonThatLetsGoIsAGate() {
        map(.loopToggle(.a)) {
            say(note(36), 100)
            say(note(36), 0)
        }
        XCTAssertEqual(store.midi(for: .loopToggle(.a)), MidiBinding(control: note(36), style: .gate))
        XCTAssertNil(table.mapArmed)
        XCTAssertEqual(table.pressed, [], "mapping plays nothing")
        for _ in 0..<2 {
            say(note(36), 80)
            say(note(36), 0)
        }
        XCTAssertEqual(table.pressed, [.loopToggle(.a), .loopToggle(.a)])
    }

    /// One that stays in says off only with its next press, so both count.
    func testAButtonThatStaysInIsALatch() {
        map(.loopToggle(.a)) { say(cc(20), 127) }
        XCTAssertEqual(store.midi(for: .loopToggle(.a))?.style, .latch)
        say(cc(20), 0)
        say(cc(20), 127)
        XCTAssertEqual(table.pressed, [.loopToggle(.a), .loopToggle(.a)])
    }

    /// It was already in when it was mapped: the first thing it says is off.
    func testALatchThatWasInSaysOffFirst() {
        map(.keyLock(.b)) { say(note(40), 0) }
        XCTAssertEqual(store.midi(for: .keyLock(.b)), MidiBinding(control: note(40), style: .latch))
    }

    /// Held down long while mapping, a gate looks like a latch until its
    /// next press says otherwise.
    func testASecondPressPutsAGateRight() {
        map(.keyLock(.a)) {
            say(note(36), 100)
            clock += 3
            desk.settleUp(at: clock)
            XCTAssertEqual(store.midi(for: .keyLock(.a))?.style, .latch)
            say(note(36), 0)
            say(note(36), 100)
            say(note(36), 0)
        }
        XCTAssertEqual(store.midi(for: .keyLock(.a))?.style, .gate)
    }

    /// The finger is still on the last pad when the next control is clicked.
    func testALetGoMapsNothing() {
        map(.deckCue(.a, 0)) {
            say(note(36), 100)
            table.mapArmed = .deckCue(.a, 1)
            desk.armed()
            say(note(36), 0)
            XCTAssertEqual(table.mapArmed, .deckCue(.a, 1), "still waiting")
            say(note(37), 100)
            say(note(37), 0)
        }
        XCTAssertEqual(store.midi(for: .deckCue(.a, 0))?.control, note(36))
        XCTAssertEqual(store.midi(for: .deckCue(.a, 1))?.control, note(37))
    }

    /// A click on the word overrules what was heard, for good.
    func testTheDJHasTheLastWord() {
        map(.keyLock(.a)) {
            say(note(36), 100)
            say(note(36), 0)
            desk.flip(.keyLock(.a))
            say(note(36), 100)
            say(note(36), 0)
        }
        XCTAssertEqual(store.midi(for: .keyLock(.a))?.style, .latch)
    }

    /// The siren sounds while a gate is held and between two presses of a
    /// latch, even one that never says off.
    func testTheSirenIsHeld() {
        store.bind(.sirenPreset(0), to: MidiBinding(control: note(36), style: .gate))
        store.bind(.sirenPreset(1), to: MidiBinding(control: note(37), style: .latch))
        say(note(36), 100)
        say(note(37), 127)
        XCTAssertEqual(table.holding, [.sirenPreset(0), .sirenPreset(1)])
        say(note(36), 0)
        XCTAssertEqual(table.holding, [.sirenPreset(1)])
        say(note(37), 127)
        XCTAssertEqual(table.holding, [])
    }

    /// A siren must not go on for ever because its cable was pulled, or
    /// because MAP was clicked with the finger still on it.
    func testNothingIsLeftHeld() {
        store.bind(.sirenPreset(0), to: MidiBinding(control: note(36), style: .gate))
        say(note(36), 100)
        desk.plugged([])
        XCTAssertEqual(table.holding, [])
        desk.plugged(["Pad"])
        say(note(36), 100)
        table.mapMode = true
        desk.mapModeChanged()
        XCTAssertEqual(table.holding, [])
    }

    /// Native Instruments' buttons stay in, and go by the light Dub gives
    /// them: with the loop on they are in, so the next press says off. Pressed
    /// twice in a row while mapping, one passes for a gate, until it says off
    /// twice without an on.
    func testAButtonThatGoesByItsLight() {
        let echo = cc(20)
        store.bind(.loopToggle(.a), to: MidiBinding(control: echo, style: .gate))
        table.lit = [.loopToggle(.a)]
        say(echo, 0)
        XCTAssertEqual(table.pressed, [])
        say(echo, 0)
        XCTAssertEqual(table.pressed, [.loopToggle(.a)], "it is no gate")
        XCTAssertEqual(store.midi(for: .loopToggle(.a))?.style, .latch)
        say(echo, 127)
        say(echo, 0)
        XCTAssertEqual(table.pressed.count, 3)

        store.reset()
        map(.keyLock(.a)) { for v: UInt8 in [127, 0, 0] { say(echo, v, after: 0.4) } }
        XCTAssertEqual(store.midi(for: .keyLock(.a))?.style, .latch)
    }

    /// Such a button lights itself when it is pressed, also for what is over
    /// at once: Dub puts the light out again.
    func testALightThatWentOnByItselfIsPutOut() {
        store.bind(.loadInto(.a), to: MidiBinding(control: cc(20), style: .latch))
        desk.showLights()
        sent = []
        say(cc(20), 127)
        XCTAssertEqual(sent, [MidiEvent(cc(20), value: 0)])
        XCTAssertEqual(table.pressed, [.loadInto(.a)])
    }

    // MARK: Knobs

    func testAKnobTakesAKnob() {
        map(.knob(.tripWet)) {
            say(note(36), 100)
            say(note(36), 0)
            say(cc(9), 127)
            say(cc(9), 0)
            XCTAssertEqual(table.mapArmed, .knob(.tripWet), "a button is not a knob")
            for v: UInt8 in [60, 61, 63] { say(cc(21), v, after: 0.02) }
            XCTAssertNil(table.mapArmed)
        }
        XCTAssertEqual(store.midi(for: .knob(.tripWet)), MidiBinding(control: cc(21), style: .knob))
    }

    /// A button's control takes no knob, even one that starts at its stop
    /// and so first looks like a button; what was there before comes back.
    func testAButtonTakesNoKnob() {
        store.bind(.keyLock(.a), to: MidiBinding(control: note(36), style: .gate))
        map(.keyLock(.a)) {
            for v: UInt8 in [127, 126, 124, 120] { say(cc(21), v, after: 0.02) }
            XCTAssertEqual(table.mapArmed, .keyLock(.a), "it asks again")
            table.mapArmed = nil
        }
        XCTAssertEqual(store.midi(for: .keyLock(.a))?.control, note(36))
    }

    /// The three ways an endless knob writes a step back, turned both ways.
    func testEndlessKnobs() {
        for (values, style) in [
            ([1, 1, 1, 127, 127] as [UInt8], MidiStyle.turnTwos), ([65, 65, 65, 63, 63], .turnOffset),
            ([1, 1, 1, 65, 65], .turnSigned), ([65, 65, 65, 1, 1], .turnSigned), ([127, 127, 127, 1], .turnTwos),
        ] {
            map(.browse(next: false)) {
                for v in values { say(cc(30), v, after: 0.03) }
            }
            XCTAssertEqual(store.midi(for: .browse(next: true)), MidiBinding(control: cc(30), style: style), "\(values)")
            XCTAssertEqual(store.midi(for: .browse(next: false))?.control, cc(30), "both of the pair show it")
            store.reset()
        }
        XCTAssertEqual(MidiStyle.turnTwos.steps(126), -2)
        XCTAssertEqual(MidiStyle.turnOffset.steps(62), -2)
        XCTAssertEqual(MidiStyle.turnSigned.steps(66), -2)
    }

    /// Turned slowly over the middle, or with a fine half beside it, a knob
    /// with ends is still one.
    func testAFineKnobIsNoEndlessOne() {
        map(.knob(.tankWet)) {
            for v: UInt8 in [64, 64, 65, 65, 65] {
                clock += 0.02
                desk.hear([MidiEvent(cc(5), value: v), MidiEvent(cc(37), value: 90)], at: clock)
            }
        }
        XCTAssertEqual(store.midi(for: .knob(.tankWet)), MidiBinding(control: cc(5), style: .knob))
    }

    /// The browse knob walks both ways, and a quick turn loses no rows.
    func testTheBrowseKnobWalksTheList() {
        store.bind(.browse(next: true), to: MidiBinding(control: cc(30), style: .turnTwos))
        desk.hear([1, 1, 2].map { MidiEvent(cc(30), value: $0) }, at: clock)
        XCTAssertEqual(table.pressed, Array(repeating: .browse(next: true), count: 4))
        table.pressed = []
        say(cc(30), 127)
        XCTAssertEqual(table.pressed, [.browse(next: false)])
        XCTAssertEqual(LibraryView.browseTarget(from: 2, in: Array(0..<10), next: true, steps: 4), 6)
        XCTAssertEqual(LibraryView.browseTarget(from: 2, in: Array(0..<10), next: false, steps: 4), 0)
    }

    /// An endless knob that counts from 0 to 127 walks the list as well, and
    /// goes on walking at its ends.
    func testABrowseKnobThatCounts() {
        map(.browse(next: true)) { for v: UInt8 in [1, 2, 3] { say(cc(30), v, after: 0.03) } }
        XCTAssertEqual(store.midi(for: .browse(next: false))?.style, .knob)
        for v: UInt8 in [4, 6] { say(cc(30), v) }
        XCTAssertEqual(table.pressed, Array(repeating: .browse(next: true), count: 3))
        table.pressed = []
        for v: UInt8 in [5, 0, 0, 0] { say(cc(30), v) }
        XCTAssertEqual(table.pressed, Array(repeating: .browse(next: false), count: 8))
    }

    /// Bass Bin's two clicks and its knob: a MIDI knob offered to a click
    /// takes the whole knob.
    func testBassBinTakesAKnobForItsClicks() {
        map(.fxBin(up: true)) {
            for v: UInt8 in [10, 12, 14] { say(cc(21), v, after: 0.02) }
        }
        XCTAssertEqual(store.midi(for: .knob(.binStep))?.style, .knob)
        XCTAssertEqual(store.midi(for: .fxBin(up: false))?.control, cc(21))
    }

    /// The knob on the controller stands somewhere else than the one on the
    /// screen: the first move takes the screen's there, and nothing waits to
    /// be picked up (Daniel, 2026-12-26).
    func testAKnobTakesOverWithItsFirstMove() {
        store.bind(.knob(.tripWet), to: MidiBinding(control: cc(21), style: .knob))
        table.knobs[.tripWet] = 0.7
        say(cc(21), 20)
        XCTAssertEqual(table.knobs[.tripWet] ?? 0, 20.0 / 127, accuracy: 1e-9)
        table.knobs[.tripWet] = 0.9
        say(cc(21), 21)
        XCTAssertEqual(table.knobs[.tripWet] ?? 0, 21.0 / 127, accuracy: 1e-9, "and again after the mouse")
    }

    /// An endless knob has no place of its own: it goes on from the
    /// screen's, wherever the mouse left it.
    func testAnEndlessKnobGoesOnFromWhereTheScreenIs() {
        store.bind(.knob(.tripWet), to: MidiBinding(control: cc(21), style: .turnTwos))
        table.knobs[.tripWet] = 0.7
        say(cc(21), 1)
        let step = (table.knobs[.tripWet] ?? 0) - 0.7
        XCTAssertGreaterThan(step, 0)
        table.knobs[.tripWet] = 0.2
        say(cc(21), 1)
        XCTAssertEqual(table.knobs[.tripWet] ?? 0, 0.2 + step, accuracy: 1e-9)
    }

    /// Bass Bin has eleven stops, and one step of the knob is less than one.
    func testAKnobTurnsAKnobWithStops() {
        store.bind(.knob(.binStep), to: MidiBinding(control: cc(21), style: .knob))
        table.knobs[.binStep] = 0.3
        for v: UInt8 in 0...127 { say(cc(21), v, after: 0.01) }
        XCTAssertEqual(table.knobs[.binStep] ?? 0, 1, accuracy: 1e-9)
    }

    /// Only where a fast turn got to is carried out; every press is.
    func testAFastTurnIsOneMove() {
        var player = MidiPlayer()
        let map = [
            cc(21): MidiTarget(action: .knob(.tripWet), style: .knob),
            note(36): MidiTarget(action: .keyLock(.a), style: .gate),
        ]
        let events = [(cc(21), 1), (note(36), 9), (cc(21), 2), (note(36), 0), (cc(21), 127), (note(36), 9)]
            .map { MidiEvent($0.0, value: UInt8($0.1)) }
        XCTAssertEqual(player.play(events, at: 1, map: map), [
            .press(.keyLock(.a), times: 1), .stand(cc(21), .tripWet, at: 1), .press(.keyLock(.a), times: 1),
        ])
    }

    // MARK: Lights

    func testAButtonShowsItsState() {
        store.bind(.loopToggle(.a), to: MidiBinding(control: note(36), style: .gate))
        desk.showLights()
        XCTAssertEqual(sent, [MidiEvent(note(36), value: 0)])
        sent = []
        table.lit = [.loopToggle(.a)]
        desk.showLights()
        desk.showLights()
        XCTAssertEqual(sent, [MidiEvent(note(36), value: 127)], "only a change is sent")
        sent = []
        // Many pads put their own light out as they come up.
        say(note(36), 100)
        XCTAssertEqual(sent, [])
        say(note(36), 0)
        XCTAssertEqual(sent, [MidiEvent(note(36), value: 127)])
    }

    /// In map mode the controller shows its own map, and a controller that
    /// comes back gets its lights back.
    func testMapModeLightsWhatIsMapped() {
        store.bind(.keyLock(.a), to: MidiBinding(control: note(36), style: .gate))
        desk.showLights()
        sent = []
        table.mapMode = true
        desk.mapModeChanged()
        XCTAssertEqual(sent, [MidiEvent(note(36), value: 127)])
        table.mapMode = false
        desk.mapModeChanged()
        desk.plugged([])
        sent = []
        desk.plugged(["Pad"])
        XCTAssertEqual(sent, [MidiEvent(note(36), value: 0)])
        store.reset()
        sent = []
        desk.showLights()
        XCTAssertEqual(sent, [], "dark already")
    }

    /// A ring of lights or a motor follows the screen, and is left alone
    /// while the hand and the screen agree.
    func testAKnobIsToldWhereItStands() {
        store.bind(.knob(.tripWet), to: MidiBinding(control: cc(21), style: .knob))
        table.knobs[.tripWet] = 0.5
        desk.showLights()
        XCTAssertEqual(sent.map(\.value), [64])
        sent = []
        for v: UInt8 in 65...90 { say(cc(21), v, after: 0.01) }
        XCTAssertEqual(sent, [])
        XCTAssertEqual(table.knobs[.tripWet] ?? 0, 90.0 / 127, accuracy: 1e-9)
    }

    // MARK: The map

    /// One control, one action, whatever controller it is on; and a pad
    /// leaves the key alone.
    func testMidiSitsBesideTheKeys() throws {
        store.bind(.deckCue(.a, 0), to: MidiBinding(control: note(36), style: .gate))
        XCTAssertEqual(DubKeymap.legend(for: .deckCue(.a, 0)), "1")
        store.bind(.deckCue(.b, 0), to: MidiBinding(control: note(36, on: "Other"), style: .gate))
        XCTAssertNotNil(store.midi(for: .deckCue(.a, 0)), "note 36 on another controller is another pad")
        store.bind(.keyLock(.a), to: MidiBinding(control: note(36), style: .gate))
        XCTAssertNil(store.midi(for: .deckCue(.a, 0)))
        let again = DubKeymapStore(defaults: try XCTUnwrap(UserDefaults(suiteName: suiteName)))
        XCTAssertEqual(again.midi, store.midi)
        XCTAssertEqual(again.midiMap[note(36)]?.action, .keyLock(.a))
        store.clear(.keyLock(.a))
        XCTAssertNil(store.midi(for: .keyLock(.a)))
    }

    func testKnobIdsAreStable() {
        for knob in RigKnob.allCases {
            XCTAssertEqual(DubAction(id: "knob.\(knob.rawValue)"), .knob(knob))
            XCTAssertEqual(DubAction.knob(knob).id, "knob.\(knob.rawValue)")
        }
    }

    /// The real thing behind it: a pad and a knob on the DUB FX table, mapped
    /// on the surface and played, and the lamp on the pad.
    func testTheTableIsPlayedFromAController() {
        let model = WaveformAppModel()
        var lights: [MidiEvent] = []
        let desk = MidiDesk(hands: model, send: { lights += $0 })
        desk.plugged(["Pad"])
        model.rig.enter(on: .b)
        store.bind(.fxToggle(0), to: MidiBinding(control: note(36), style: .gate))
        store.bind(.knob(.tankWet), to: MidiBinding(control: cc(21), style: .knob))
        desk.showLights()
        lights = []
        desk.hear([MidiEvent(note(36), value: 100)], at: 1)
        XCTAssertTrue(model.rig.controls.on.contains(.bassBin))
        XCTAssertEqual(lights, [MidiEvent(note(36), value: 127)])
        let wet = model.rig.controls.tankWet
        for v: UInt8 in 0...127 { desk.hear([MidiEvent(cc(21), value: v)], at: 2) }
        XCTAssertGreaterThan(model.rig.controls.tankWet, wet)
        XCTAssertEqual(model.rig.controls.tankWet, 1, accuracy: 1e-9)
        lights = []
        model.rig.leave()
        desk.hear([MidiEvent(note(36), value: 100)], at: 3)
        XCTAssertTrue(lights.contains(MidiEvent(note(36), value: 0)), "no table, no lamp")
    }

    /// With nothing waiting, a press in map mode shows where it is mapped.
    func testAPressShowsWhereItIsMapped() {
        store.bind(.keyLock(.a), to: MidiBinding(control: note(36), style: .gate))
        table.mapMode = true
        desk.mapModeChanged()
        say(note(36), 100)
        XCTAssertEqual(desk.learned, .keyLock(.a))
        XCTAssertEqual(table.pressed, [])
    }
}
