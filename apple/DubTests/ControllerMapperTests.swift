import DubCore
import XCTest

@testable import Dub

/// A click in the picture, a hand on the controller, and what is left of it
/// the next day. The lessons themselves are `dub-controller`'s to test.
@MainActor
final class ControllerMapperTests: XCTestCase {
    private let box = "Mixtrack"
    private let play = RigPart.on(.a, .play), wheel = RigPart.on(.b, .wheel)

    private var engine: DubEngine!
    private var setups: ControllerSetups!
    private var mapper: ControllerMapper!
    private var clicked = 0

    override func setUp() async throws {
        engine = DubEngine()
        setups = ControllerSetups(defaults: nil)
        clicked = 0
        mapper = ControllerMapper(engine: engine, setups: setups, onArm: { [unowned self] in self.clicked += 1 })
        mapper.show(box)
    }

    override func tearDown() async throws { mapper.show(nil) }

    @discardableResult
    private func say(_ bytes: UInt8...) -> [UInt8] {
        let back = Array(engine.controllerMidi(device: box, messages: Data(bytes), ageNs: 0))
        mapper.look()
        return back
    }

    func testAButtonIsLearnedAndKept() {
        mapper.arm(play)
        XCTAssertEqual(clicked, 1)
        XCTAssertEqual(mapper.armed, play)
        XCTAssertEqual(mapper.lesson?.asks, [.press])
        XCTAssertEqual(say(0x90, 5, 127), [], "it is being learned, so it does nothing else")
        XCTAssertEqual(mapper.lesson?.held, true)
        say(0x90, 5, 0)
        XCTAssertNil(mapper.armed)
        XCTAssertEqual(mapper.last, play)
        XCTAssertEqual(mapper.parts[play]?.label, "N5")
        XCTAssertTrue(mapper.hasOwnMap)
        XCTAssertTrue(engine.controllerHasADeck(device: box))

        // The next day.
        let later = DubEngine()
        let again = ControllerMapper(engine: later, setups: setups)
        again.show(box)
        XCTAssertEqual(again.parts.keys.map(\.id), ["a.play"])
        XCTAssertTrue(later.controllerHasADeck(device: box))
        again.show(nil)
    }

    func testAnotherClickIsNoMore() {
        mapper.arm(play)
        mapper.arm(play)
        XCTAssertNil(mapper.armed)
        XCTAssertEqual(say(0x90, 5, 127), [0x90, 5, 127], "a pad again")
        XCTAssertEqual(mapper.parts, [:])
        mapper.arm(play)
        mapper.arm(wheel)
        XCTAssertEqual(mapper.armed, wheel, "one at a time")
        mapper.show(nil)
        XCTAssertNil(engine.controllerLesson())
    }

    func testTakenAwayAndForgotten() {
        for (part, note) in [(play, UInt8(5)), (.on(.b, .play), 6)] {
            mapper.arm(part)
            say(0x90, note, 127)
            say(0x90, note, 0)
        }
        XCTAssertEqual(mapper.parts.count, 2)
        mapper.arm(play)
        mapper.clear()
        XCTAssertEqual(mapper.parts.keys.map(\.id), ["b.play"])
        mapper.forget()
        XCTAssertEqual(mapper.parts, [:])
        XCTAssertFalse(mapper.hasOwnMap)
        XCTAssertEqual(setups.all, [:])
    }

    func testTheFlx2ComesWithAll() {
        mapper.show(Flx2.device)
        XCTAssertEqual(mapper.parts.count, RigPart.all.count)
        XCTAssertFalse(mapper.hasOwnMap)
        for (part, stand) in mapper.parts {
            XCTAssertNotNil(Flx2.printed[stand.label], "\(part.id) says \(stand.label)")
        }
        // One changed, and back to how it came.
        mapper.arm(play)
        _ = engine.controllerMidi(device: Flx2.device, messages: Data([0x97, 1, 127, 0x97, 1, 0]), ageNs: 0)
        mapper.look()
        XCTAssertTrue(mapper.hasOwnMap)
        mapper.forget()
        XCTAssertFalse(mapper.hasOwnMap)
        XCTAssertEqual(mapper.parts.count, RigPart.all.count)
    }

    func testSetupsAreKept() {
        let defaults = SettingsInMemory()
        let first = ControllerSetups(defaults: defaults)
        first[box].map = "x"
        first[box].sound = ControllerSoundChoice(room: .init(card: .other(uid: "u"), pair: 1), phones: .nowhere)
        XCTAssertEqual(ControllerSetups(defaults: defaults)[box], first[box])
        first[box] = ControllerSetup()
        XCTAssertNil(defaults.object(forKey: ControllerSetups.key), "nothing to keep")
    }

    func testEveryPartHasWords() {
        for part in RigPart.all {
            XCTAssertEqual(RigPart(id: part.id), part)
            XCTAssertTrue(engine.controllerLearn(device: box, part: part.id), part.id)
            for ask in engine.controllerLesson()?.asks ?? [] {
                let words = ControllerWords(ask, for: part.kind)
                XCTAssertFalse(words.cap.isEmpty)
                XCTAssertEqual(words.cap, words.cap.uppercased())
            }
        }
        engine.endControllerLesson()
        XCTAssertNil(RigPart(id: "c.wheel"))
    }
}
