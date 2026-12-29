import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

/// A DDJ-FLX2 in the place of turntables and mixer: what of it is the
/// engine's, what is Dub's, and that the app is as it always was.
@MainActor
final class Flx2Tests: XCTestCase {

    private final class Table: MidiHands {
        var mapMode = false
        var mapArmed: DubAction?
        var pressed: [String] = []
        var lit: Set<DubAction> = []
        var reading: KontrolReading?
        func press(_ action: DubAction, times: Int, shift: Bool) { pressed.append((shift ? "⇧ " : "") + action.id) }
        func hold(_ action: DubAction, down: Bool) { pressed.append((down ? "down " : "up ") + action.id) }
        func turn(_ knob: RigKnob, to position: Double) { pressed.append("knob") }
        func position(of knob: RigKnob) -> Double? { nil }
        func isLit(_ action: DubAction) -> Bool? { lit.contains(action) }
        func isThere(_ action: DubAction) -> Bool { true }
        func tint(of action: DubAction) -> MidiTint { MidiTint(red: 127, green: 127, blue: 127) }
    }

    private var table: Table!
    private var desk: MidiDesk!
    private var sent: [MidiEvent] = []
    private var now: TimeInterval = 100

    override func setUp() async throws {
        DubKeymapStore.shared.reset()
        table = Table()
        sent = []
        desk = MidiDesk(hands: table, send: { [unowned self] in self.sent += $0 })
        desk.plugged([Flx2.device])
        desk.boxesChanged([Flx2.device])
        sent = []
    }

    override func tearDown() async throws {
        desk.plugged([])
        DubKeymapStore.shared.reset()
    }

    /// As it comes off the wire, through the engine, to the table.
    private func say(_ messages: [UInt8]..., rig: MidiRig? = nil) {
        now += 0.3
        let words = messages.map { 0x2000_0000 | UInt32($0[0]) << 16 | UInt32($0[1]) << 8 | UInt32($0[2]) }
        let engine = DubEngine()
        let rig = rig ?? MidiRig { Array(engine.controllerMidi(device: $0, messages: Data($1), ageNs: $2)) }
        desk.hear(MidiEvent.read(rig.pass(words, from: Flx2.device, stamp: 0), from: Flx2.device), at: now)
    }

    private func tap(_ status: UInt8, _ note: UInt8) {
        say([status, note, 127])
        say([status, note, 0])
    }

    private func light(_ status: UInt8, _ note: UInt8) -> UInt8? {
        sent.last { $0.control.channel == status & 0x0F && $0.control.number == note }?.value
    }

    func testTheRigsControlsNeverComeHere() {
        // PLAY, CUE, a wheel, a fader's two halves, headphones.
        tap(0x90, 0x0B)
        tap(0x91, 0x0C)
        say([0xB0, 0x22, 70], [0xB0, 0x21, 60], [0xB0, 0x29, 66], [0xB1, 0x13, 100], [0xB1, 0x33, 5], [0x90, 0x54, 127])
        XCTAssertEqual(table.pressed, [])
        // Not even to be mapped.
        table.mapMode = true
        table.mapArmed = .keyLock(.a)
        tap(0x90, 0x0B)
        XCTAssertEqual(table.mapArmed, .keyLock(.a))
    }

    /// Each pad by the word above it, in all four of its modes.
    func testThePadsPlayWhatTheirModesAreCalled() {
        tap(0x97, 0x00)
        tap(0x99, 0x07)
        tap(0x97, 0x10)
        tap(0x99, 0x65)
        tap(0x97, 0x33)
        XCTAssertEqual(
            table.pressed,
            ["cue.a.0", "cue.b.7", "down siren.preset.0", "up siren.preset.0", "loop.size.b.5", "sampler.3"])
    }

    func testTheButtonsBetweenThem() {
        tap(0x90, 0x58)
        tap(0x91, 0x5C)
        tap(0x90, 0x47)
        tap(0x90, 0x08)
        tap(0x91, 0x07)
        tap(0x96, 0x01)
        XCTAssertEqual(
            table.pressed,
            ["echo.a", "echo.b", "deck.instantDouble.a", "keylock.a", "keylock.b",
             "down siren.preset.0", "up siren.preset.0"])
    }

    /// SHIFT and PLAY put the other deck's tune on the deck pressed. On the
    /// deck that plays alone it would stop the room, so it does nothing.
    func testADoubleNeverStopsTheTuneThatPlays() {
        let stops = WaveformAppModel.doubleWouldStopTheTune
        XCTAssertFalse(stops(true, true, false), "onto the deck that stands")
        XCTAssertFalse(stops(true, true, true), "again, onto the running copy")
        XCTAssertFalse(stops(true, false, false), "getting ready")
        XCTAssertTrue(stops(true, false, true))
        XCTAssertFalse(stops(false, false, true), "a turntable turns on")
    }

    /// With SHIFT a pad says another note, and clears its cue.
    func testShiftClearsACue() {
        say([0x90, 0x3F, 127])
        tap(0x98, 0x02)
        tap(0x98, 0x31)
        say([0x90, 0x3F, 0])
        tap(0x97, 0x02)
        XCTAssertEqual(table.pressed, ["⇧ cue.a.2", "⇧ scratch.a.1", "cue.a.2"])
    }

    func testItsLights() {
        table.lit = [.deckCue(.a, 1), .echoOut(.b)]
        desk.showLights()
        XCTAssertEqual(light(0x97, 0x01), 127)
        XCTAssertEqual(light(0x91, 0x58), 127)
        XCTAssertFalse(sent.contains { $0.value != 127 }, "it cannot glow: the rest stays dark")
        table.lit = []
        desk.showLights()
        XCTAssertEqual(light(0x97, 0x01), 0)
        // PLAY and CUE are the engine's to say.
        sent = []
        desk.showRig({ _ in [0x90, 0x0B, 127, 0x91, 0x0B, 0] }, at: 1)
        XCTAssertEqual(light(0x90, 0x0B), 127)
        sent = []
        desk.showRig({ _ in [0x90, 0x0B, 127, 0x91, 0x0B, 0] }, at: 1.5)
        XCTAssertEqual(sent, [], "nothing changed")
        desk.showRig({ _ in [0x90, 0x0B, 127, 0x91, 0x0B, 127] }, at: 1.6)
        XCTAssertEqual(sent.map(\.word), [0x2091_0B7F])
        sent = []
        desk.showRig({ _ in [0x90, 0x0B, 127, 0x91, 0x0B, 127] }, at: 2.7)
        XCTAssertEqual(sent.count, 2, "said again, for a button that put its own light out")
        sent = []
        desk.showRig({ _ in [] }, at: 2.8)
        XCTAssertEqual(sent.map(\.value), [0, 0], "the session is over")
    }

    func testTheMapHoldsTogether() {
        XCTAssertEqual(Flx2.given.count, 2 + 2 * (4 + 4 * 8 + 8 + 8 + 3 + 4))
        var names: Set<String> = []
        for (control, target) in Flx2.given {
            XCTAssertEqual(DubAction(id: target.action.id), target.action)
            XCTAssertFalse(target.action.isKnob)
            let name = Flx2.name(of: control)
            XCTAssertTrue(names.insert(name?.whole ?? "").inserted, control.detail)
            XCTAssertLessThanOrEqual(name?.mark.count ?? 9, 4, control.detail)
            XCTAssertEqual(KontrolMap.given[control], target)
        }
        // The one to print is the one without SHIFT.
        XCTAssertEqual(DubKeymapStore.shared.midi(for: .deckCue(.a, 2))?.control.legend, "HC3")
        XCTAssertFalse(DubKeymapStore.shared.hasOverrides)
    }

    func testTheDjMapsAPadOver() {
        table.mapMode = true
        desk.mapModeChanged()
        table.mapArmed = .tapTempo(.a)
        tap(0x97, 0x07)
        XCTAssertNil(table.mapArmed)
        table.mapMode = false
        desk.mapModeChanged()
        table.pressed = []
        tap(0x97, 0x07)
        XCTAssertEqual(table.pressed, ["tempo.tap.a"])
    }

    /// SHIFT is held on the way to what is wanted, however long that takes.
    func testShiftIsNeverTheAnswer() {
        table.mapMode = true
        desk.mapModeChanged()
        table.mapArmed = .toStart(.b)
        say([0x90, 0x3F, 127])
        now += 3
        desk.settleUp(at: now)
        XCTAssertEqual(table.mapArmed, .toStart(.b))
        say([0x98, 0x07, 127])
        now += 3
        desk.settleUp(at: now)
        say([0x98, 0x07, 0])
        say([0x90, 0x3F, 0])
        XCTAssertNil(table.mapArmed)
        let binding = DubKeymapStore.shared.midi(for: .toStart(.b))
        XCTAssertEqual(binding?.control.printed, "L SHIFT HOT CUE 8")
        XCTAssertEqual(binding?.style, .gate, "every button of this one lets go, held or not")
        table.mapMode = false
        desk.mapModeChanged()
        table.pressed = []
        say([0x90, 0x3F, 127])
        tap(0x98, 0x07)
        tap(0x98, 0x06)
        XCTAssertEqual(table.pressed, ["transport.start.b", "⇧ cue.a.6"])
    }

    /// Before 2026-12-28 a SHIFT could be mapped, and then was none any more.
    func testAShiftMappedOnceIsAShiftAgain() throws {
        let suite = "dub.tests.flx2.\(UUID().uuidString)", saved = DubKeymapStore.shared
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer {
            DubKeymapStore.shared = saved
            defaults.removePersistentDomain(forName: suite)
        }
        let shift = #"{"style":"latch","control":{"kind":"note","channel":0,"device":"DDJ-FLX2","number":63}}"#
        let pad = #"{"style":"gate","control":{"kind":"note","channel":7,"device":"DDJ-FLX2","number":7}}"#
        let echo = #"{"kind":"note","channel":0,"device":"DDJ-FLX2","number":88}"#
        let taken = #"{"kind":"note","channel":7,"device":"DDJ-FLX2","number":7}"#
        defaults.set(Data(#"{"echo.a":\#(shift),"tempo.tap.a":\#(pad)}"#.utf8), forKey: "dub.midimap.v1")
        defaults.set(Data("[\(echo),\(taken)]".utf8), forKey: "dub.midimap.off.v1")
        DubKeymapStore.shared = DubKeymapStore(defaults: defaults)
        desk.plugged([Flx2.device])
        say([0x90, 0x3F, 127])
        tap(0x98, 0x02)
        say([0x90, 0x3F, 0])
        tap(0x97, 0x07)
        tap(0x90, 0x58)
        XCTAssertEqual(
            table.pressed, ["⇧ cue.a.2", "tempo.tap.a", "echo.a"],
            "what the DJ did map stays, and what SHIFT had taken is back where it was")
    }

    func testAMessageKnowsHowOldItIs() {
        XCTAssertEqual(MidiRig.age(of: 0), 0)
        XCTAssertEqual(MidiRig.age(of: 500, now: 400), 0, "never from the future")
        XCTAssertGreaterThan(MidiRig.age(of: 400, now: 500), 0)
    }

    /// The real rig's cable is out and a controller lies beside it: the decks
    /// wait for the rig.
    func testNeitherTakesTheOthersDecks() {
        let sl3 = OpenInterface(uid: "1", name: "SL 3")
        let flx2 = OpenInterface(uid: "2", name: Flx2.device, isController: true)
        func next(_ open: OpenInterface, inUse: Bool = true, _ present: OpenInterface...) -> InterfaceMove {
            .next(open: open, lost: false, decksInUse: inUse, present: present)
        }
        XCTAssertEqual(next(sl3, flx2), .hold)
        XCTAssertEqual(next(flx2, sl3), .hold)
        XCTAssertEqual(next(sl3, inUse: false, flx2), .leave)
        XCTAssertEqual(next(flx2, sl3, flx2), .carryOn)
        let otherPort = OpenInterface(uid: "3", name: Flx2.device, isController: true)
        XCTAssertEqual(next(flx2, sl3, otherPort), .reconnect(otherPort))
    }

    func testTheEngineKnowsIt() {
        let engine = DubEngine()
        XCTAssertTrue(engine.isController(deviceName: Flx2.device))
        XCTAssertFalse(engine.isController(deviceName: "SL 3"))
        XCTAssertEqual(engine.knownInterface(deviceName: Flx2.device)?.verified, true)
        XCTAssertTrue(engine.controllerLights(device: Flx2.device).isEmpty)
    }

    func testPreferencesSaysWhatItIs() {
        let view = ControllerSection(name: Flx2.device)
            .frame(width: 520)
            .padding(DubSpacing.lg)
            .background(DubColor.surface0)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        assertSnapshot(of: host, as: PixelDiff.view(share: 0.01), named: "controller-section")
    }
}
