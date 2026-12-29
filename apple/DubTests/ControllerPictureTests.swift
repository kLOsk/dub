import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

/// The controller under the decks in map mode, as Daniel drew it with Dub.
@MainActor
final class ControllerPictureTests: XCTestCase {
    private typealias Stand = ControllerMapper.Stand

    private static let labels: [RigPart: String] = Dictionary(
        uniqueKeysWithValues: RigPart.all.enumerated().map { ($1, $1.kind == .play || $1.kind == .cue ? "N\($0 + 10)" : "CC\($0 + 20)") })

    private func plate(armed: RigPart? = nil, ask: ControllerAsk? = nil, count: Int = 0) -> ControllerPlateState {
        var parts = Self.labels.mapValues { Stand(label: $0) }
        parts[.on(.a, .wheel)]?.at = 0.1
        parts[.on(.b, .high)]?.at = 0.8
        parts[.on(.a, .tempo)]?.at = 0.7
        parts[.on(.a, .play)] = Stand(label: "N11", at: 1, isTouched: true)
        parts[.on(.b, .filter)] = nil
        return ControllerPlateState(
            parts: parts, caps: Self.labels.filter { $0.key != .on(.b, .filter) }, armed: armed, ask: ask, count: count)
    }

    private func check(
        _ guide: ControllerGuide.State, _ plate: ControllerPlateState, size: CGSize = CGSize(width: 1560, height: 420),
        named name: String, testName: String = #function, line: UInt = #line
    ) {
        let card = AudioDeviceInfo(
            uid: "u", name: "Mixtrack", manufacturer: "", inputChannels: 0, outputChannels: 4, category: .performanceInterface)
        let view = ControllerPicture(
            guide: guide, plate: plate, sound: ControllerSound(own: card, cards: [card], choice: .init()),
            canForget: true, motion: false)
            .frame(width: size.width, height: size.height)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: size)
        assertSnapshot(of: host, as: PixelDiff.view(share: 0.01), named: name, testName: testName, line: line)
    }

    private func guide(
        _ part: RigPart? = nil, _ asks: [ControllerAsk] = [], step: Int = 0, held: Bool = false
    ) -> ControllerGuide.State {
        ControllerGuide.State(device: "Mixtrack", mapped: 20, armed: part, asks: asks, step: step, isHeld: held)
    }

    func testNothingAsked() {
        var idle = guide()
        idle.last = "Wheel A is mapped: 415 steps to a turn."
        idle.playsAfter = true
        check(idle, plate(), named: "idle")
        var known = guide()
        (known.device, known.isKnown) = (Flx2.device, true)
        let mapper = ControllerMapper(engine: DubEngine(), setups: ControllerSetups(defaults: nil))
        mapper.show(Flx2.device)
        defer { mapper.show(nil) }
        check(known, ControllerPlateState(mapper), named: "known")
    }

    func testAWheel() {
        let wheel = RigPart.on(.a, .wheel), asks: [ControllerAsk] = [.touch, .round, .nudge]
        for (step, ask) in asks.enumerated() {
            check(
                guide(wheel, asks, step: step), plate(armed: wheel, ask: ask, count: 312), named: "wheel-\(step + 1)")
        }
    }

    func testAFaderAndAButton() {
        check(
            guide(.crossfader, [.toZero, .toOne], step: 1), plate(armed: .crossfader, ask: .toOne), named: "crossfader")
        let cue = RigPart.on(.b, .cue)
        check(guide(cue, [.press], held: true), plate(armed: cue, ask: .press), named: "button")
    }

    /// Its words are wider than the part, and all of them are there.
    func testWhatIsNarrow() {
        let knob = RigPart.on(.b, .high), tempo = RigPart.on(.b, .tempo)
        check(guide(knob, [.toZero, .toOne], step: 1), plate(armed: knob, ask: .toOne), named: "knob")
        check(guide(tempo, [.toZero, .toOne], step: 1), plate(armed: tempo, ask: .toOne), named: "tempo")
    }

    /// Beside the DUB FX table, and on a low window.
    func testInLessRoom() {
        check(guide(), plate(), size: CGSize(width: 860, height: 400), named: "half")
        check(guide(), plate(), size: CGSize(width: 1280, height: 300), named: "low")
    }

    func testItFits() {
        typealias Fit = ControllerPicture.Fit
        for width in stride(from: 700.0, through: 3000, by: 50) {
            for height in stride(from: 200.0, through: 900, by: 50) {
                let fit = Fit(CGSize(width: width, height: height))
                let columns = fit.column * (fit.hasMenus ? 2 : 1)
                XCTAssertLessThanOrEqual(ControllerPlate.size.width * fit.scale + columns, width + 0.01)
                XCTAssertLessThanOrEqual(ControllerPlate.size.height * fit.scale + Fit.above, height)
            }
        }
    }

    func testWhatWasLearned() {
        XCTAssertEqual(
            ControllerMapView.report(.on(.a, .wheel), Stand(steps: 415, feels: true)),
            "Wheel A is mapped: 415 steps to a turn.")
        XCTAssertTrue(ControllerMapView.report(.on(.b, .wheel), Stand(steps: 415)).contains("only nudges"))
        XCTAssertEqual(ControllerMapView.report(.crossfader, Stand()), "Crossfader is mapped.")
    }
}
