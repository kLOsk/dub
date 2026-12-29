import DubCore
import XCTest

@testable import Dub

/// Who plays Dub out of what is plugged in, and where a controller sounds.
@MainActor
final class StandInsTests: XCTestCase {

    private func card(
        _ name: String, _ outs: UInt32 = 4, _ category: AudioDeviceCategory = .performanceInterface
    ) -> AudioDeviceInfo {
        AudioDeviceInfo(
            uid: "uid \(name)", name: name, manufacturer: "", inputChannels: 0, outputChannels: outs, category: category)
    }

    private func standIns(
        _ cards: [AudioDeviceInfo], boxes: [String], plays: Set<String> = [], held: OpenInterface? = nil
    ) -> StandIns {
        StandIns(
            cards: cards, boxes: boxes, isByItself: { $0.name.contains(Flx2.device) },
            isKnown: { $0.name == "SL 3" }, plays: plays.contains, held: held)
    }

    func testAnInterfaceAlwaysComesFirst() {
        let sl3 = card("SL 3"), flx2 = card(Flx2.device)
        let both = standIns([flx2, sl3], boxes: [Flx2.device, "SL 3"], plays: ["SL 3"])
        XCTAssertEqual(both.interfaces, [sl3], "an interface Dub knows is never a controller")
        XCTAssertEqual(both.controllers, [flx2])
        XCTAssertEqual(both.boxes, [flx2.uid: Flx2.device])
    }

    func testTheFlx2NeedsItsCard() {
        let early = standIns([], boxes: [Flx2.device], plays: [Flx2.device])
        XCTAssertEqual(early.controllers, [], "its MIDI port is there a moment before its sound card")
        let ready = standIns([card(Flx2.device)], boxes: [])
        XCTAssertEqual(ready.controllers.map(\.name), [Flx2.device])
        XCTAssertEqual(ready.boxes.values.first, Flx2.device)
    }

    /// It may be an interface with a MIDI socket: only a wheel or a PLAY says
    /// otherwise.
    func testAnUnknownCardWithAMidiPort() {
        let s2 = card("Traktor Kontrol S2 MK3")
        let before = standIns([s2], boxes: ["Kontrol S2 MK3"])
        XCTAssertEqual(before.interfaces, [s2])
        XCTAssertEqual(before.boxes, [s2.uid: "Kontrol S2 MK3"], "MAP can show it")
        let after = standIns([s2], boxes: ["Kontrol S2 MK3"], plays: ["Kontrol S2 MK3"])
        XCTAssertEqual(after.controllers, [s2])
        // Not while the hand is on it.
        let open = OpenInterface(uid: s2.uid, name: s2.name)
        XCTAssertEqual(standIns([s2], boxes: ["Kontrol S2 MK3"], plays: ["Kontrol S2 MK3"], held: open).interfaces, [s2])
    }

    func testAControllerWithNoCardOrASmallOne() {
        XCTAssertEqual(standIns([], boxes: ["Mixtrack"]).controllers, [], "a box of pads is not in the way")
        let bare = standIns([], boxes: ["Mixtrack"], plays: ["Mixtrack"])
        XCTAssertEqual(bare.controllers.map(\.name), ["Mixtrack"])
        XCTAssertEqual(bare.controllers.first?.outputChannels, 0)
        let small = card("Mixtrack", 2, .otherOutput)
        XCTAssertEqual(standIns([small], boxes: ["Mixtrack"], plays: ["Mixtrack"]).controllers, [small])
    }

    func testNamesThatMeanOneThing() {
        XCTAssertTrue(StandIns.isSame("DDJ-SB3", "PIONEER DDJ-SB3"))
        XCTAssertTrue(StandIns.isSame("Mixtrack Pro", "mixtrack pro"))
        XCTAssertFalse(StandIns.isSame("SL", "SL 3 Slim"), "too short to say anything")
        XCTAssertFalse(StandIns.isSame("DDJ-SB3", "SL 3"))
    }

    // MARK: Sound

    func testAControllerPlaysOnItself() {
        let flx2 = card(Flx2.device), mac = card("MacBook Speakers", 2, .otherOutput)
        let sound = ControllerSound(own: flx2, cards: [flx2, mac], choice: ControllerSoundChoice())
        XCTAssertEqual(sound.rooms.map(\.title), [
            "This controller, 1+2", "This controller, 3+4", "The Mac's output", "MacBook Speakers",
        ])
        XCTAssertEqual(sound.roomTitle, "This controller, 1+2")
        XCTAssertEqual(sound.phones.map(\.title), ["This controller, 3+4", "Nowhere"])
        XCTAssertEqual(sound.phoneTitle, "This controller, 3+4")
        XCTAssertEqual(sound.cardName, flx2.name)
        XCTAssertEqual(sound.outs, ControllerOuts(room: 0, phones: 2))
    }

    func testOneWithNoSoundPlaysOnTheMac() {
        let mac = card("MacBook Speakers", 2, .otherOutput)
        let sound = ControllerSound(own: nil, cards: [mac], choice: ControllerSoundChoice())
        XCTAssertEqual(sound.roomTitle, "The Mac's output")
        XCTAssertEqual(sound.phones.map(\.title), ["Nowhere"])
        XCTAssertEqual(sound.cardName, "")
        XCTAssertNil(sound.cardUid)
        XCTAssertEqual(sound.outs, ControllerOuts(room: 0, phones: nil))
    }

    func testWhatThePersonPickedHolds() {
        let own = card("Mixtrack Platinum"), six = card("Audio 6", 6)
        let other = ControllerSoundChoice.Place(card: .other(uid: six.uid), pair: 1)
        let sound = ControllerSound(own: own, cards: [own, six], choice: ControllerSoundChoice(room: other))
        XCTAssertEqual(sound.cardUid, six.uid)
        XCTAssertEqual(sound.outs, ControllerOuts(room: 2, phones: nil), "another card's second pair may be a mixer's")
        let both = ControllerSound(own: own, cards: [own, six], choice: ControllerSoundChoice(room: other, phones: .pair(2)))
        XCTAssertEqual(both.outs, ControllerOuts(room: 2, phones: 4))
        XCTAssertEqual(both.phoneTitle, "Audio 6, 5+6")
        // It was pulled out: back to its own.
        let gone = ControllerSound(own: own, cards: [own], choice: ControllerSoundChoice(room: other, phones: .pair(2)))
        XCTAssertEqual(gone.cardUid, own.uid)
        XCTAssertEqual(gone.outs, ControllerOuts(room: 0, phones: 2))
        // Swapped round.
        let swapped = ControllerSoundChoice(room: .init(card: .own, pair: 1), phones: .pair(0))
        XCTAssertEqual(ControllerSound(own: own, cards: [own], choice: swapped).outs, ControllerOuts(room: 2, phones: 0))
    }
}
