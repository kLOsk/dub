//
//  RigTests.swift
//  DubTests
//
//  The DUB FX table's rules: what a knob's position means, what a press
//  does, and that the picture and the code agree on what is on the table.
//

import DubCore
import XCTest

@testable import Dub

final class RigTests: XCTestCase {

    // MARK: Knobs

    func testEveryKnobGoesWhereItIsTurned() {
        for knob in RigKnob.allCases where knob != .sirenDub {
            for position in [0, 0.2, 0.6, 1] {
                var c = RigControls()
                c.set(knob, to: position)
                XCTAssertEqual(c.position(knob), position, accuracy: 1e-9, "\(knob)")
            }
            var c = RigControls()
            c.set(knob, to: 7)
            XCTAssertEqual(c.position(knob), 1, accuracy: 1e-9, "\(knob) stops at its end")
        }
    }

    func testTimeFindsTheBeatAgain() {
        var c = RigControls()
        c.set(.tripTime, to: 0.52)
        XCTAssertEqual(c.time, 0, "close to the middle is the beat")
        c.set(.tripTime, to: 0.7)
        XCTAssertEqual(c.time, 0.4, accuracy: 1e-9)
    }

    func testLoudAtItsMarkLeavesTheSamplesAlone() {
        XCTAssertEqual(RigControls().loudLevel, 1, accuracy: 1e-9)
        var c = RigControls()
        c.set(.padsLoud, to: 0)
        XCTAssertEqual(c.loudLevel, 0)
        c.set(.padsLoud, to: 1)
        XCTAssertLessThanOrEqual(c.loudLevel, 2, "what the engine takes")
    }

    // MARK: Buttons

    func testOneHeadAlwaysStaysDown() {
        var c = RigControls()
        XCTAssertEqual(c.heads, [false, true, false])
        c.toggleHead(1)
        XCTAssertEqual(c.heads, [false, true, false], "the last one stays")
        c.toggleHead(0)
        c.toggleHead(1)
        XCTAssertEqual(c.heads, [true, false, false])
        XCTAssertEqual(c.headsText, "½")
    }

    func testAKeyMappedOnTheOldRackStillDoesItsJob() {
        XCTAssertEqual(RigKey.power(.roundTrip).action, .fxToggle(2), "was the Space Echo")
        XCTAssertEqual(RigKey.power(.thunderTank).action, .fxToggle(3), "was the spring")
        XCTAssertEqual(RigKey.hitTank.action, .fxKick)
    }

    func testEveryRigActionSurvivesItsId() {
        let actions: [DubAction] = [
            .fxToggle(3), .fxKick, .fxChange, .fxBin(up: true), .fxBin(up: false), .fxTopsOut,
            .fxHead(2), .fxSource, .fxHold, .fxTap,
        ]
        for action in actions { XCTAssertEqual(DubAction(id: action.id), action, action.id) }
        XCTAssertEqual(Set(actions.map(\.id)).count, actions.count)
    }

    func testTheStripSaysWhatItDraws() {
        var c = RigControls()
        func words(_ held: Bool, _ change: RigChange) -> String {
            RigStripLabel.words(c, held: held, change: change)
        }
        XCTAssertEqual(words(false, .playing), "FX")
        c.on = [.roundTrip]
        c.heads = [true, true, false]
        XCTAssertEqual(words(false, .waiting), "ECHO · ½ · ¾")
        XCTAssertEqual(words(true, .playing), "HOLDING")
        XCTAssertEqual(words(false, .holding), "HOLDING")
        XCTAssertEqual(words(false, .cueing), "HOLDING · CUE")
    }

    /// The engine takes the new record off the echo when it lets it in; the
    /// lamps used to stay on.
    @MainActor
    func testTheEchoIsOffAfterARecordChange() {
        let rig = RigStore(engine: DubEngine())
        rig.enter(on: .b)
        rig.toggle(.roundTrip)
        rig.toggle(.thunderTank)
        rig.toggleHold()
        for change in [RigChange.waiting, .playing] { rig.follow(change) }
        XCTAssertEqual(rig.controls.on, [.roundTrip, .thunderTank], "called off before the beat")
        XCTAssertTrue(rig.held)
        for change in [RigChange.waiting, .holding, .cueing] { rig.follow(change) }
        XCTAssertEqual(rig.controls.on, [.roundTrip, .thunderTank])
        rig.follow(.playing)
        XCTAssertEqual(rig.controls.on, [.thunderTank])
        XCTAssertFalse(rig.held)
    }

    // MARK: Tapping

    func testTapsReadTheirTempo() throws {
        XCTAssertEqual(try XCTUnwrap(TapTempo.bpm([0, 0.8, 1.6, 2.4])), 75, accuracy: 0.001)
        XCTAssertNil(TapTempo.bpm([10]))
        XCTAssertNil(TapTempo.bpm([]))
        // A pause starts a new count.
        XCTAssertEqual(try XCTUnwrap(TapTempo.bpm([0, 0.3, 10, 10.8, 11.6])), 75, accuracy: 0.001)
    }

    // MARK: The picture

    private func art() throws -> RigArt {
        try XCTUnwrap(RigArt.load(from: .main), "the table's pictures are in the app")
    }

    func testThePictureHasEverythingOnTheTable() throws {
        let art = try art()
        XCTAssertEqual(art.size, RigSplit.table)
        for knob in RigKnob.allCases {
            XCTAssertNotNil(art.knobs[knob], "\(knob)")
            for i in 1...3 { XCTAssertNotNil(art.cuts["\(knob.rawValue).\(i)"], "\(knob) \(i)") }
        }
        XCTAssertEqual(Set(art.keys.map(\.name)), Set(RigKey.named.keys))
        for name in ["paper", "selector1", "selector2", "binBat", "seaBat", "tripBat", "meter.lit",
                     "record.lit", "change.lit", "change.down", "beacon.lit", "hold.lit", "hold.down",
                     "tap.lit", "in.lit"]
            + (0...RigControls.lastStep).map({ "step\($0)" })
            + (0..<SampleBank.count).flatMap({ ["pad\($0).lit", "pad\($0).down", "label\($0)"] })
        {
            XCTAssertNotNil(art.cuts[name], name)
        }
        for name in ["needle", "wheelA", "wheelB", "springs", "tape"] {
            XCTAssertNotNil(art.spots[name], name)
        }
    }

    /// The five tones, the snare and the laser are painted on the box in the
    /// order of the engine's bank.
    func testTheSirenBoxIsPaintedInTheBanksOrder() {
        let painted = ["FALL", "WAIL", "RISE", "TWO-TONE", "PULSE", "SNARE", "LASER"]
        XCTAssertEqual(sirenPresetNames().map { $0.uppercased() }, painted)
    }

    func testAPressLandsOnWhatIsDrawnThere() throws {
        let art = try art()
        for (key, name, spot) in art.keys {
            XCTAssertEqual(art.target(at: spot.at), .key(key), name)
        }
        for (knob, spot) in art.knobs {
            XCTAssertEqual(art.target(at: spot.at), .knob(knob), "\(knob)")
        }
        XCTAssertNil(art.target(at: CGPoint(x: 300, y: 20)), "bare wood")
    }

    func testTheTapeRunsRoundItsLoop() throws {
        let way = TapeWay(try art().tape)
        XCTAssertGreaterThan(way.length, 600)
        let start = way.point(at: 0), round = way.point(at: way.length)
        XCTAssertEqual(start.x, round.x, accuracy: 2.5)
        XCTAssertEqual(start.y, round.y, accuracy: 2.5)
        for d in stride(from: CGFloat(0), to: way.length, by: 10) {
            let a = way.point(at: d), b = way.point(at: d + 4)
            XCTAssertLessThan(hypot(b.x - a.x, b.y - a.y), 6.5, "no jump at \(d)")
        }
    }

    func testAFlutedKnobComesRoundToTheSameDrawing() {
        // 14 flutes at radius 28 · 0.55 = 15.4 → 15: 24° apart, 6° a drawing.
        XCTAssertEqual(RigBoard.flutePhase(degrees: 0, radius: 28), 0)
        XCTAssertEqual(RigBoard.flutePhase(degrees: 24, radius: 28), 0)
        XCTAssertEqual(RigBoard.flutePhase(degrees: -6, radius: 28), 1)
        XCTAssertEqual(RigBoard.flutePhase(degrees: 6, radius: 28), 3)
    }

    // MARK: Beside the decks

    func testThePlayingDeckKeepsItsControls() {
        for size in [CGSize(width: 1280, height: 772), CGSize(width: 1440, height: 872),
                     CGSize(width: 1512, height: 954), CGSize(width: 1920, height: 1052)] {
            let table = RigSplit.tableWidth(in: size)
            XCTAssertGreaterThanOrEqual(size.width - table, RigSplit.surfaceMinWidth, "\(size)")
            XCTAssertGreaterThan(table, 440, "still a table at \(size)")
        }
        XCTAssertEqual(RigSplit.tableWidth(in: CGSize(width: 1440, height: 872)), 605)
    }

    func test_aPadsTapeSaysTheFilesNameWithoutItsEnding() {
        XCTAssertEqual(RigLook.Pad.tape("Deep Horn.mp3"), "Deep Horn")
        XCTAssertEqual(RigLook.Pad.tape("Dr. Dub 1.5.wav"), "Dr. Dub 1.5")
        XCTAssertEqual(RigLook.Pad.tape("Pull up vol. 2"), "Pull up vol. 2")
        XCTAssertNil(RigLook.Pad.tape(nil))
    }
}
