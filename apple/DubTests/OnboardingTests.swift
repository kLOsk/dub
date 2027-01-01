//
//  OnboardingTests.swift
//  DubTests
//
//  The welcome guide (Daniel's drawing, 2026-12-30): what it says about every
//  rig there can be, the crate, the keyboard, and how all of it looks.
//

@testable import Dub
import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@MainActor
final class OnboardingTests: XCTestCase {

    // MARK: The needle

    /// Green means the wiring is proven: timecode arriving, or locked.
    /// Silence, music and a closed input are not.
    func testSignalCheck() {
        let loud: Float = 0.1
        XCTAssertEqual(DeckSignalCheck.of(hasInput: false, rms: loud, sourceClass: 1, lockState: 1), .notOpen)
        XCTAssertEqual(DeckSignalCheck.of(hasInput: true, rms: 0, sourceClass: 1, lockState: 0), .nothing)
        XCTAssertEqual(DeckSignalCheck.of(hasInput: true, rms: 1e-4, sourceClass: 1, lockState: 0), .nothing,
                       "below the meter's first segment is silence")
        XCTAssertEqual(DeckSignalCheck.of(hasInput: true, rms: loud, sourceClass: 0, lockState: 0), .signal)
        XCTAssertEqual(DeckSignalCheck.of(hasInput: true, rms: loud, sourceClass: 2, lockState: 0), .music)
        XCTAssertEqual(DeckSignalCheck.of(hasInput: true, rms: loud, sourceClass: 1, lockState: 0), .timecode)
        XCTAssertEqual(DeckSignalCheck.of(hasInput: true, rms: loud, sourceClass: 1, lockState: 1), .locked)
        XCTAssertEqual(DeckSignalCheck.of(hasInput: true, rms: 0.99, sourceClass: 1, lockState: 1), .tooLoud)
        let all: [DeckSignalCheck] = [.notOpen, .nothing, .tooLoud, .signal, .music, .timecode, .locked]
        XCTAssertEqual(all.map(\.isGood), [false, false, false, false, false, true, true])
        XCTAssertEqual(all.map(\.isDown), [false, false, true, true, true, true, true])
    }

    // MARK: The rig

    /// macOS asks only once it has been said why, and a no says where the
    /// yes is.
    func testTheMicrophone() {
        var rig = GuideRig(name: "Serato SL 3", map: .tried, hearing: .notAsked, isOpen: false, b: .init())
        XCTAssertEqual(rig.lines.map(\.kind), [.good, .ask, .wait])
        XCTAssertEqual(rig.lines[1].ask, .allowInput)
        rig.hearing = .refused
        XCTAssertEqual(rig.lines[1].ask, .openMicrophoneSettings)
        rig.hearing = .allowed
        XCTAssertNil(rig.lines.first { $0.ask != nil })
    }

    func testADeckSaysWhatItHears() {
        func head(_ a: GuideRig.Deck, _ b: GuideRig.Deck? = .init(check: .nothing)) -> [String] {
            GuideRig(name: "Serato SL 3", map: .tried, a: a, b: b).lines.map(\.head)
        }
        XCTAssertEqual(
            head(.init(check: .nothing)), ["Serato SL 3", "Deck A: drop the needle", "Deck B: drop the needle"])
        XCTAssertEqual(head(.init(check: .timecode)), ["Serato SL 3", "Deck A: timecode", "Deck B: nothing yet"])
        XCTAssertEqual(head(.init(check: .music))[1], "Deck A: music, not timecode")
        XCTAssertEqual(head(.init(check: .signal))[1], "Deck A: listening")
        XCTAssertEqual(head(.init(check: .nothing), nil).count, 2, "one deck, one line")
    }

    /// The needle goes from one record to the other, and the first stays right.
    func testARecordOnceRecognisedStaysRight() {
        let was = GuideRig.Deck(check: .nothing, record: ControlRecord(vinyl: 1, rpm: 33))
        let rig = GuideRig(name: "Serato SL 3", map: .tried, a: was, b: .init(check: .locked))
        XCTAssertEqual(rig.lines.map(\.kind), [.good, .good, .good])
        XCTAssertEqual(rig.lines[1].text, "Serato control vinyl, 33. This side is right.")
        XCTAssertTrue(rig.isAllRight)
    }

    /// What it was named is worth nothing while the input is cut off.
    func testADeckThatIsTooLoudIsNotRight() {
        let loud = GuideRig.Deck(check: .tooLoud, record: ControlRecord(vinyl: 1, rpm: 33))
        let rig = GuideRig(name: "Serato SL 3", map: .tried, a: loud, b: .init(check: .locked))
        XCTAssertFalse(rig.isAllRight)
        XCTAssertEqual(rig.lines[1].kind, .ask)
        XCTAssertTrue(rig.lines[1].text.contains("LINE"))
        // With channels to set there are no lines, so the lead says it.
        XCTAssertTrue(GuideRig(name: "Audio 10", map: .none, a: loud, b: .init()).lead.hasPrefix("Deck A is far too loud"))
        XCTAssertTrue(GuideRig(name: "Audio 10", map: .none, a: .init(), b: loud).lead.hasPrefix("Deck B is far too loud"))
    }

    /// The two switches a DJ with Phase has to set are named until something
    /// is recognised; its own fault after that, and nothing once it is right.
    func testWhatIsSaidAboutPhase() {
        let phase = GuideRig.Deck(check: .locked, record: ControlRecord(vinyl: 1, rpm: 33, synthetic: true))
        let traktorMode = GuideRig.Deck(check: .locked, record: ControlRecord(vinyl: 3, rpm: 33, synthetic: true))
        let vinyl = GuideRig.Deck(check: .locked, record: ControlRecord(vinyl: 1, rpm: 33))
        func said(_ a: GuideRig.Deck, _ b: GuideRig.Deck?, hearing: GuideRig.Hearing = .allowed) -> GuidePhase? {
            GuideRig(name: "Serato SL 3", map: .tried, hearing: hearing, a: a, b: b).phase
        }
        XCTAssertEqual(said(.init(), .init()), .maybe)
        XCTAssertEqual(said(.init(check: .tooLoud), .init()), .maybe)
        XCTAssertNil(said(.init(), .init(), hearing: .notAsked), "one thing at a time")
        XCTAssertNil(said(vinyl, .init()), "a DJ with a needle")
        XCTAssertNil(said(phase, .init()))
        XCTAssertNil(said(vinyl, phase), "one of each")
        XCTAssertEqual(said(phase, traktorMode), .traktorMode)
        XCTAssertEqual(
            GuideRig(name: "Serato SL 3", map: .tried, a: phase, b: .init()).lines[1].head, "Deck A: MWM Phase")
    }

    /// Only an interface nobody has tried is set up here, and only once Dub
    /// can hear it. One that may be a controller must not be: routed, it is
    /// taken for an interface for good.
    func testWhoIsAskedForChannels() {
        let known = GuideRig(name: "SL 3", map: .tried), new = GuideRig(name: "Audio 10", map: .none)
        XCTAssertFalse(known.isRouted)
        XCTAssertTrue(new.isRouted)
        XCTAssertTrue(new.lead.hasPrefix("Dub has not met the Audio 10 before."))
        XCTAssertTrue(GuideRig(name: "Audio 10", map: .untried).lead.hasPrefix("These channels are a guess"))
        XCTAssertFalse(GuideRig(name: "Audio 10", map: .none, hearing: .notAsked).isRouted)
        XCTAssertFalse(GuideRig(name: "Audio 10", map: .none, isOpen: false).isRouted)
        let maybe = GuideRig(name: "Mixtrack", map: .none, isMaybeController: true)
        XCTAssertFalse(maybe.isRouted)
        XCTAssertTrue(maybe.lines[0].text.contains("MAP"))
    }

    /// With four inputs there is no third pair: the decks change places.
    func testAPairThatIsTakenChangesHands() {
        let now = AudioRouting.starting(inputs: 4, outputs: 4)
        var wanted = now
        wanted.deckAIn = 3
        XCTAssertEqual(
            GuideRouting.swapped(wanted, from: now),
            AudioRouting(twoDeck: true, deckAIn: 3, deckBIn: 1, deckAOut: 1, deckBOut: 3))
        wanted = now
        wanted.deckBOut = 1
        XCTAssertEqual(
            GuideRouting.swapped(wanted, from: now),
            AudioRouting(twoDeck: true, deckAIn: 1, deckBIn: 3, deckAOut: 3, deckBOut: 1))
        wanted = now
        wanted.deckBIn = 5
        XCTAssertEqual(GuideRouting.swapped(wanted, from: now), wanted)
    }

    /// The sound goes where the DJ sent it, and the guide says no other place.
    func testWhereAControllerPlays() {
        let own = AudioDeviceInfo(
            uid: "u", name: Flx2.device, manufacturer: "", inputChannels: 0, outputChannels: 4, category: .otherOutput)
        func lines(_ name: String, _ choice: ControllerSoundChoice) -> [GuideLine] {
            GuideController(
                name: name, isKnown: name == Flx2.device, sound: .init(own: own, cards: [own], choice: choice)).lines
        }
        XCTAssertTrue(lines(Flx2.device, .init())[1].text.contains("MASTER"))
        let mac = lines(Flx2.device, .init(room: .init(card: .mac), phones: .nowhere))
        XCTAssertTrue(mac[0].text.contains("Dub knows this one"))
        XCTAssertTrue(mac[1].text.hasPrefix("The Mac's output"))
        XCTAssertEqual(mac[2].kind, .wait)
        XCTAssertTrue(lines("Mixtrack", .init())[0].text.contains("what you showed Dub"))
    }

    // MARK: The music

    func testTheCrate() {
        var music = GuideMusic(apps: [
            .init(kind: .serato, isFound: true, isOn: true, tracks: 4_212),
            .init(kind: .traktor, isFound: false, isOn: true, tracks: 0),
            .init(kind: .rekordbox, isFound: true, isOn: false),
            .init(kind: .itunes, isFound: false, isOn: true),
        ])
        XCTAssertEqual(
            music.bins.map(\.word), ["4,212 tracks", "Not on this Mac", "Off", "Not shared yet", "Any audio files"])
        XCTAssertEqual(music.bins.map(\.isFull), [true, false, false, false, false])
        XCTAssertEqual(
            music.bins.map(\.control),
            [.toggle(true), nil, .toggle(false), .button("Show me how"), .button("Choose…")])
        XCTAssertEqual(music.lines[0].text, "Serato and rekordbox. Switch on the ones you use.")

        // Its library has gone and its tracks have not: it can go off.
        music.apps[1].tracks = 12
        XCTAssertEqual(music.bins[1].control, .toggle(true))

        music.folder = .added(0)
        XCTAssertFalse(music.bins[4].isFull)
        XCTAssertEqual(music.lines[2].kind, .wait)
        music.folder = .added(1)
        XCTAssertEqual(music.bins[4].word, "1 track")
        XCTAssertEqual(music.lines[2].kind, .good)
    }

    func testAnAppThatIsJustSwitchedOnIsBeingRead() {
        var music = GuideMusic(apps: [.init(kind: .serato, isFound: true, isOn: true)], isReading: true)
        XCTAssertEqual(music.bins[0].word, "Reading…")
        music.isReading = false
        XCTAssertEqual(music.bins[0].word, "On")
    }

    /// An app that has to share its library first says how; the others are
    /// simply not there.
    func testWhatIsMissingSaysHowToGetIt() {
        XCTAssertTrue(GuideMusic.how(.itunes)?.contains("Share Library XML") == true)
        XCTAssertTrue(GuideMusic.how(.rekordbox)?.contains("Export Collection") == true)
        XCTAssertNil(GuideMusic.how(.serato))
    }

    /// The bins' slices of the picture lie side by side and leave none out.
    func testTheCratesSlicesMeet() {
        let plates: [CGFloat] = [102, 266, 430, 594, 758]
        let slices = plates.indices.map { GuideCrate.slice($0, of: plates) }
        XCTAssertEqual(slices.first?.lowerBound, 0)
        XCTAssertEqual(slices.last?.upperBound, GuideArt.size.width)
        for (a, b) in zip(slices, slices.dropFirst()) { XCTAssertEqual(a.upperBound, b.lowerBound) }
    }

    // MARK: The keys

    func testTheKeyboardHasTheMapAsItStands() throws {
        let keys = GuideKey.all(DubKeymap.defaults)
        func key(_ cap: String) throws -> GuideKey { try XCTUnwrap(keys.first { $0.cap == cap }) }
        XCTAssertEqual(try key("Q").word, "Tap")
        XCTAssertEqual(try key("Q").side, .a)
        XCTAssertEqual(try key("0").word, "Cue 5")
        XCTAssertEqual(try key("0").side, .b)
        XCTAssertEqual(try key("Z").side, .both)
        XCTAssertNil(try key("G").side)
        XCTAssertNil(try key("◀").side, "it loads only with ⇧ held")
        XCTAssertEqual(keys.first { $0.code == 49 }?.word, "Load the selected track")

        let moved = GuideKey.all([.key(.echoOut(.b), 5, "G")])
        XCTAssertEqual(moved.filter { $0.word != nil }.map(\.cap), ["G"])
    }

    func testTheKeysLieSideBySideOnTheBoard() {
        let keys = GuideKey.all([])
        XCTAssertEqual(Set(keys.map(\.id)).count, keys.count)
        XCTAssertEqual(Set(keys.compactMap(\.code)).count, keys.compactMap(\.code).count)
        for (i, a) in keys.enumerated() {
            XCTAssertTrue(GuideKey.board.contains(a.frame), a.cap)
            for b in keys.dropFirst(i + 1) { XCTAssertFalse(a.frame.intersects(b.frame), "\(a.cap) \(b.cap)") }
        }
    }

    // MARK: Playing

    func testNoRigIsToldAboutAControlItHasNot() {
        func caps(_ rig: OnboardingRig) -> [String] { GuidePlay(rig: rig, load: "SPACE", cue: "1").ways.map(\.cap) }
        XCTAssertEqual(caps(.turntables), ["TC", "INT", "THRU"])
        XCTAssertEqual(caps(.controller), ["SPACE", "▶", "MAP"])
        XCTAssertEqual(caps(.none), ["SPACE", "▶", "1"])
    }

    // MARK: Looks

    func testThePicturesAreThere() throws {
        let places = try XCTUnwrap(GuideArt().places)
        XCTAssertEqual(places.crate.count, GuideMusic.order.count + 1)
        let folder = try XCTUnwrap(Bundle.main.url(forResource: "Guide", withExtension: nil))
        for name in GuideArt.names {
            XCTAssertNotNil(NSImage(contentsOf: folder.appendingPathComponent(name + ".webp")), name)
        }
    }

    func testTheRig() {
        let art = GuideArt()
        func rig(_ rig: GuideRig) -> some View {
            GuidePage(title: "Your rig", lead: rig.lead) {
                GuideRigPicture(art: art, a: rig.a, b: rig.b)
            } content: {
                VStack(alignment: .leading, spacing: 20) {
                    GuideLines(lines: rig.lines)
                    rig.phase.map { GuidePhaseRow(phase: $0) }
                }
            }
        }
        look(rig(.init(name: "Serato SL 3", map: .tried, hearing: .notAsked, isOpen: false, b: .init())), "ask")
        look(rig(.init(
            name: "Serato SL 3", map: .tried, a: .init(check: .locked, record: .init(vinyl: 1, rpm: 33)),
            b: .init(check: .nothing))), "needles")
        look(rig(.init(
            name: "Serato SL 3", map: .tried, a: .init(check: .tooLoud), b: .init(check: .nothing))), "too-loud")
        look(rig(.init(
            name: "Serato SL 3", map: .tried,
            a: .init(check: .locked, record: .init(vinyl: 1, rpm: 33, synthetic: true)),
            b: .init(check: .locked, record: .init(vinyl: 3, rpm: 33, synthetic: true)))), "phase")
    }

    func testAnInterfaceNewToDub() {
        let art = GuideArt()
        let rig = GuideRig(
            name: "Audio 10", map: .none, a: .init(check: .locked, record: .init(vinyl: 2)), b: .init(check: .timecode))
        look(GuidePage(title: "Your rig", lead: rig.lead) {
            GuideRigPicture(art: art, a: rig.a, b: rig.b)
        } content: {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 12) {
                    GuideRoutingRow(
                        side: .a, routing: .constant(.starting(inputs: 4, outputs: 4)), inputs: 4, outputs: 4,
                        level: 0.7, check: .locked)
                    GuideRoutingRow(
                        side: .b, routing: .constant(.starting(inputs: 4, outputs: 4)), inputs: 4, outputs: 4,
                        level: 0.5, check: .timecode)
                }
                InterfaceOffer(name: "Audio 10", state: .ready, open: {})
            }
        }, "new")
    }

    func testWithoutTurntables() {
        look(GuidePrepPage(art: GuideArt(), box: nil), "prep")
        let controller = GuideController(name: Flx2.device, isKnown: true, sound: nil)
        let mapper = ControllerMapper(engine: DubEngine(), setups: ControllerSetups(defaults: nil))
        mapper.show(Flx2.device)
        defer { mapper.show(nil) }
        look(GuidePage(title: "Your controller", lead: GuideController.lead) {
            ControllerPlate(state: ControllerPlateState(mapper), u: 0.746, motion: false)
        } content: {
            GuideLines(lines: controller.lines)
        }, "controller")
    }

    func testMusicKeysAndPlaying() {
        let art = GuideArt()
        let music = GuideMusic(apps: [
            .init(kind: .serato, isFound: true, isOn: true, tracks: 4_212),
            .init(kind: .traktor, isFound: true, isOn: true, tracks: 2_871),
            .init(kind: .rekordbox, isFound: true, isOn: false), .init(kind: .itunes, isFound: false, isOn: false),
        ])
        look(GuidePage(title: "Your music", lead: GuideMusic.lead) {
            GuideCrate(art: art, bins: music.bins, onSwitch: { _, _ in }, onFolder: {})
        } content: {
            GuideLines(lines: music.lines)
        }, "music", step: .music)
        look(GuidePage(title: "Left hand deck A, right hand deck B", lead: "Every key can move.") {
            GuideKeyboard(keys: GuideKey.all(DubKeymap.defaults))
        } content: { EmptyView() }, "keys", step: .keys)
        for (rig, name) in [(OnboardingRig.turntables, "play"), (.none, "play-prep")] {
            let play = GuidePlay(rig: rig, load: "SPACE", cue: "1")
            look(GuidePage(title: "Play something", lead: play.lead) {
                GuideWays(art: art, ways: play.ways)
            } content: { Text(play.small).font(GuideFont.text) }, name, step: .play)
        }
    }

    private func look(
        _ page: some View, _ name: String, step: GuideStep = .rig, testName: String = #function, line: UInt = #line
    ) {
        let view = VStack(spacing: 0) {
            page.frame(maxHeight: .infinity, alignment: .top)
            GuideFooter(step: step, go: { _ in }, finish: {})
        }
        .frame(width: GuideArt.size.width, height: 624)
        .background(DubColor.surface0)
        .environment(\.colorScheme, .dark)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(x: 0, y: 0, width: GuideArt.size.width, height: 624)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: PixelDiff.view(share: 0.001), named: name, testName: testName, line: line)
    }
}
