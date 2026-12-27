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
        for name in ["paper", "selector1", "selector2", "binBat", "binPower", "seaBat", "tankBat", "tripBat",
                     "bin.lit", "sea.lit", "tank.lit", "trip.lit", "meter.lit",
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

    /// Two boxes went on at a switch and two by a press on their lamp
    /// (Daniel, 2026-12-27): every one has a switch now, and a lamp only shows.
    func testEveryBoxHasOneSwitchAndALampThatOnlyShows() throws {
        let art = try art()
        for (box, lamp) in [
            (RigBox.bassBin, "binLamp"), (.seasick, "seaLamp"), (.thunderTank, "tankLamp"), (.roundTrip, "tripLamp"),
        ] {
            let switches = art.keys.filter { $0.key == .power(box) }
            XCTAssertEqual(switches.count, 1, box.title)
            let toggle = try XCTUnwrap(switches.first).spot.at
            let light = try XCTUnwrap(art.spots[lamp], lamp).at
            XCTAssertNil(art.target(at: light), "\(box.title): a press on the lamp does nothing")
            XCTAssertEqual(light.x, toggle.x, accuracy: 1.5, "the lamp is over its switch")
            XCTAssertLessThan(light.y, toggle.y)
        }
    }

    /// The springs shake behind the HIT IT! plate, so nothing of them may
    /// come through it (Daniel, 2026-12-25): cut out as a difference from
    /// the picture under it, it was half see-through.
    func testTheHitPlateHidesTheSpringsBehindIt() throws {
        let art = try art()
        let paper = try XCTUnwrap(art.cuts["paper"])
        let plate = try XCTUnwrap(art.keys.first { $0.name == "tankPaper" }).spot.at
        let rep = NSBitmapImageRep(cgImage: paper.image)
        let scale = CGFloat(rep.pixelsWide) / paper.rect.width
        for dx in stride(from: CGFloat(-29), through: 29, by: 2) {
            for dy in stride(from: CGFloat(-42), through: 42, by: 2) {
                let x = Int((plate.x + dx - paper.rect.minX) * scale)
                let y = Int((plate.y + dy - paper.rect.minY) * scale)
                let alpha = try XCTUnwrap(rep.colorAt(x: x, y: y)).alphaComponent
                XCTAssertEqual(alpha, 1, accuracy: 0.001, "at \(dx), \(dy)")
            }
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
        XCTAssertNil(art.target(at: CGPoint(x: 300, y: 20)), "the bare mat")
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

    // MARK: Seasick's discs

    /// Just inside the rim the two arms cover what they cover anywhere: a
    /// straight cut across their ends turned with the disc and made it look
    /// out of round.
    @MainActor
    func testTheSpiralsArmsRunOutOnTheRim() {
        for way in [CGFloat(1), -1] {
            let arms = RigBoard.spiral(turning: way)
            let painted = (0..<720).map { i -> Bool in
                let a = CGFloat(i) / 720 * 2 * .pi
                return arms.contains(CGPoint(x: 43.2 * cos(a), y: 43.2 * sin(a)))
            }
            let arcs = painted.indices.filter { painted[$0] && !painted[($0 + 719) % 720] }.count
            XCTAssertEqual(arcs, 2, "one arc an arm")
            XCTAssertEqual(Double(painted.filter { $0 }.count) / 720, 2.8 / (2 * .pi), accuracy: 0.02)
        }
    }

    /// The sound hands over an angle once a block; 512 frames is most of a
    /// picture's time.
    private func sweep(_ time: Double, speed: Double) -> Double {
        let block = 512.0 / 48_000
        let turns = (time / block).rounded(.down) * block * speed
        return Double(Float(turns - turns.rounded(.down)))
    }

    func testADiscTurnsEvenlyBetweenBlocksOfSound() {
        for speed in [0.05, 1, -0.618, 8] {
            var disc = RigDisc()
            var steps: [Double] = []
            for i in 0..<240 {
                let before = disc.at, time = Double(i) / 60
                disc.follow(sweep(time, speed: speed), speed: speed, dt: 1.0 / 60)
                guard i > 120 else { continue }
                steps.append((disc.at - before) * 60 / speed)
                let off = disc.at - time * speed
                XCTAssertEqual(off - off.rounded(), 0, accuracy: 0.015 * abs(speed) + 1e-3, "with the sweep")
            }
            XCTAssertGreaterThan(steps.min() ?? 0, 0.94, "\(speed)")
            XCTAssertLessThan(steps.max() ?? 9, 1.06, "\(speed)")
        }
    }

    func testADiscRunsDownAndNeverTurnsBack() {
        var disc = RigDisc()
        var at = 0.0
        func run(_ seconds: Double, _ turns: (Double) -> Double) {
            for i in 0..<Int(seconds * 60) {
                disc.follow(turns(Double(i) / 60), speed: 0.5, dt: 1.0 / 60)
                XCTAssertGreaterThanOrEqual(disc.at, at)
                at = disc.at
            }
        }
        run(2) { self.sweep($0, speed: 0.5) }
        let off = at
        run(2) { _ in 0.99 }
        XCTAssertGreaterThan(at - off, 0.05, "a motor runs down")
        let rest = at
        run(1) { _ in 0.99 }
        XCTAssertEqual(at, rest, accuracy: 1e-3, "and stands")
        // Back on, from anywhere in the sweep.
        run(4) { self.sweep($0 + 0.7, speed: 0.5) }
        let behind = at - (4 + 0.7) * 0.5
        XCTAssertEqual(behind - behind.rounded(), 0, accuracy: 0.03, "with the sweep again")
    }

    func testADiscStandsWhereThePictureSays() {
        var disc = RigDisc()
        for _ in 0..<40 { disc.follow(0.3, speed: 2, dt: 0.05) }
        XCTAssertEqual(disc.at, 0.3)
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
