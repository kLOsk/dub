import XCTest

@testable import Dub

/// The request numbers are the box's protocol: a wrong one sets the
/// other deck, or the other switch, on hardware in the middle of a set.
final class TraktorAudioBoxTests: XCTestCase {
    func testEachSwitchHasItsOwnRequest() {
        let all = TraktorAudioSwitch.Kind.allCases.flatMap { kind in
            TraktorAudioSwitch.Channel.allCases.map { TraktorAudioSwitch(kind: kind, channel: $0) }
        }
        let requests = all.map { [UInt16($0.request), $0.index] }
        XCTAssertEqual(Set(requests).count, 8)
    }

    func testRequestsMatchTheBox() {
        let thruA = TraktorAudioSwitch(kind: .directThru, channel: .a)
        let phonoB = TraktorAudioSwitch(kind: .phono, channel: .b)
        XCTAssertEqual([thruA.request, phonoB.request], [0x01, 0x02])
        XCTAssertEqual([thruA.index, phonoB.index], [3, 5])
    }

    /// Main on 1/2, then A to D as printed on the box (Daniel, 2027-01-01).
    /// Dub's decks are on A and B.
    func testTheAudio10HasItsSwitchesForFourChannels() {
        XCTAssertEqual(TraktorAudioBox.Model.audio6.channels.map(\.pair), ["3/4", "5/6"])
        XCTAssertEqual(TraktorAudioBox.Model.audio10.channels.map(\.pair), ["3/4", "5/6", "7/8", "9/10"])
        XCTAssertEqual(
            TraktorAudioBox.Model.audio10.channels.map(\.title), ["Deck A", "Deck B", "Channel C", "Channel D"])
    }

    /// The Audio 10 answers the same requests under its own product number
    /// (read off one on 2027-01-01).
    func testBothBoxesAreKnownByTheirNumber() {
        XCTAssertEqual(TraktorAudioBox.Model.allCases.map(\.rawValue), [0x1011, 0x1021])
        XCTAssertEqual(TraktorAudioBox.Model.allCases.map(\.name), ["Traktor Audio 6", "Traktor Audio 10"])
    }
}
