import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

/// An interface that goes in the middle of a set (PRD §2.2, 11 and 13).
@MainActor
final class InterfaceWatchTests: XCTestCase {

    private let sl3 = OpenInterface(uid: "usb-1", name: "SL 3")
    private let spare = OpenInterface(uid: "usb-2", name: "TRAKTOR AUDIO 6")

    private func next(
        lost: Bool = false, decksInUse: Bool = true, _ present: OpenInterface...
    ) -> InterfaceMove {
        .next(open: sl3, lost: lost, decksInUse: decksInUse, present: present)
    }

    func testTheOneInUseIsLeftAlone() {
        XCTAssertEqual(next(sl3), .carryOn)
        XCTAssertEqual(next(spare, sl3), .carryOn, "a second interface moved the set")
    }

    func testADeckInUseWaitsAndAnEmptyOneDoesNot() {
        XCTAssertEqual(next(), .hold)
        XCTAssertEqual(next(lost: true), .hold)
        XCTAssertEqual(next(decksInUse: false), .leave)
    }

    func testItComesBackToItsOwnInterfaceFirst() {
        XCTAssertEqual(next(lost: true, spare, sl3), .reconnect(sl3))
        let otherPort = OpenInterface(uid: "usb-9", name: "SL 3")
        XCTAssertEqual(next(lost: true, spare, otherPort), .reconnect(otherPort))
        XCTAssertEqual(next(spare), .reconnect(spare), "the spare was not taken")
    }

    private func beat(
        _ output: UInt64, _ input: UInt64? = nil, lost: Double = 0
    ) -> AudioHeartbeat {
        AudioHeartbeat(output: output, input: input, lostSecs: lost, openings: 1)
    }

    func testNothingIsOpenedWhileTheMacFallsAsleep() {
        var watch = SleepWatch()
        XCTAssertFalse(watch.isFallingAsleep(now: 0))
        watch.fallsAsleep(now: 10)
        XCTAssertTrue(watch.isFallingAsleep(now: 10.5))
        XCTAssertTrue(watch.isFallingAsleep(now: 25), "a driver may take this long to go down")
        watch.wakes()
        XCTAssertFalse(watch.isFallingAsleep(now: 25.5))
    }

    /// Nobody promises that the word of waking arrives.
    func testAMacThatNeverSaidItWokeIsNotWaitedForForever() {
        var watch = SleepWatch()
        watch.fallsAsleep(now: 10)
        XCTAssertFalse(watch.isFallingAsleep(now: 10 + SleepWatch.limitSecs))
    }

    func testTheListenerHearsBothAndStopsWithItsOwner() {
        var heard: [String] = []
        var listener: MacSleepListener? = MacSleepListener(
            fallsAsleep: { heard.append("asleep") }, wakes: { heard.append("awake") })
        XCTAssertNotNil(listener)
        let center = NSWorkspace.shared.notificationCenter
        center.post(name: NSWorkspace.willSleepNotification, object: nil)
        center.post(name: NSWorkspace.didWakeNotification, object: nil)
        listener = nil
        center.post(name: NSWorkspace.willSleepNotification, object: nil)
        XCTAssertEqual(heard, ["asleep", "awake"])
    }

    /// What waking does with an interface that is there and seems to run: an
    /// SL 3 took the needles in and gave nothing out (2026-12-29).
    func testAfterWakingTheSameInterfaceIsOpenedAgain() {
        XCTAssertEqual(next(lost: true, sl3), .reconnect(sl3))
    }

    /// Twice a second, as the app asks: how much was lost by then.
    private func repairs(_ lost: [Double]) -> [Double?] {
        var watch = SoundHoleWatch()
        return lost.enumerated().map { i, lost in
            watch.hole(beat(1, 1, lost: lost), now: Double(i) * 0.5)
                .flatMap { SoundHoleWatch.needsRepair($0, oldDriver: true) ? $0 : nil }
        }
    }

    func testAHoleInTheMusicIsRepairedOnceTheMacIsCalm() {
        // The four of 2026-12-27, a third of a second apart.
        let asked = repairs([0, 0, 0, 0.13, 0.26, 0.26, 0.26, 0.26, 0.26])
        XCTAssertEqual(asked[6] ?? 0, 0.26, accuracy: 1e-9)
        XCTAssertEqual(asked.compactMap { $0 }.count, 1, "more than once, or while it went on")
    }

    func testAClickIsNotWorthASecondOfSilence() {
        XCTAssertTrue(repairs([0, 0, 0, 0.011, 0.011, 0.011, 0.011]).allSatisfy { $0 == nil })
    }

    func testClicksFarApartDoNotAddUp() {
        let lost = (0..<60).map { Double($0 / 6) * 0.011 }
        XCTAssertTrue(repairs(lost).allSatisfy { $0 == nil })
    }

    func testAnInterfaceThatStumblesComingUpIsLeftAlone() {
        let asked = repairs([3, 9, 14, 14, 14, 14, 14, 14])
        XCTAssertTrue(asked.allSatisfy { $0 == nil }, "it would open it for ever")
    }

    func testAModernDriverIsLeftToRecoverByItself() {
        XCTAssertFalse(SoundHoleWatch.needsRepair(0.3, oldDriver: false))
        XCTAssertFalse(OldAudioDriver.drives("BuiltInSpeakerDevice"))
        XCTAssertFalse(OldAudioDriver.drives(""))
    }

    func testAMacThatKeepsChokingIsNotRepairedAllTheTime() {
        var watch = SoundHoleWatch()
        for t in 0..<3 { _ = watch.hole(beat(1), now: Double(t)) }
        watch.repairing(now: 3)
        watch.streamOpened()
        for t in 5..<8 { _ = watch.hole(beat(1), now: Double(t)) }
        XCTAssertNil(watch.hole(beat(1, lost: 0.2), now: 20))
        XCTAssertNil(watch.hole(beat(1, lost: 0.2), now: 22), "straight after the last repair")
        XCTAssertEqual(watch.hole(beat(1, lost: 0.2), now: 30.5) ?? 0, 0.2, accuracy: 1e-9)
    }

    func testTheNextInterfaceStartsFromNothing() {
        var watch = SoundHoleWatch()
        for i in 0..<4 { _ = watch.hole(beat(1, lost: 1), now: Double(i)) }
        XCTAssertNil(watch.hole(nil, now: 4))
        XCTAssertNil(watch.hole(beat(1, lost: 0.5), now: 5))
        XCTAssertNil(watch.hole(beat(1, lost: 0.5), now: 7))
    }

    func testAudioThatRunsIsNeverStalled() {
        var watch = AudioStallWatch()
        for i in 0..<100 {
            XCTAssertFalse(watch.stalled(beat(UInt64(i), UInt64(i)), now: Double(i) * 0.5))
        }
        // The app itself hung for a minute; the audio did not.
        XCTAssertFalse(watch.stalled(beat(9_000, 9_000), now: 110))
    }

    func testAnOutputThatStopsIsNoticed() {
        var watch = AudioStallWatch()
        XCTAssertFalse(watch.stalled(beat(1, 1), now: 0))
        XCTAssertFalse(watch.stalled(beat(50, 50), now: 0.5))
        XCTAssertFalse(watch.stalled(beat(50, 90), now: 2.4))
        XCTAssertTrue(watch.stalled(beat(50, 130), now: 2.5))
    }

    func testAnInputThatStopsIsNoticed() {
        var watch = AudioStallWatch()
        _ = watch.stalled(beat(1, 1), now: 0)
        _ = watch.stalled(beat(50, 50), now: 0.5)
        XCTAssertTrue(watch.stalled(beat(300, 50), now: 3))
    }

    func testASlowDriverGetsLongerForItsFirstCall() {
        var watch = AudioStallWatch()
        XCTAssertFalse(watch.stalled(beat(0, 0), now: 0))
        XCTAssertFalse(watch.stalled(beat(0, 0), now: 9.5))
        XCTAssertTrue(watch.stalled(beat(0, 0), now: 10))
    }

    func testNothingOpenIsNothingToWatch() {
        var watch = AudioStallWatch()
        _ = watch.stalled(beat(1), now: 0)
        _ = watch.stalled(beat(2), now: 0.5)
        XCTAssertFalse(watch.stalled(nil, now: 60))
        XCTAssertFalse(watch.stalled(beat(2), now: 61), "it remembered the closed one")
    }

    /// The SL 1 is none of CoreAudio's business, so this is all that tells
    /// of one. What is there already is not news, and nor is another box.
    @MainActor
    func testTheUsbWatchKeepsQuietUntilSomethingChanges() {
        let quiet = expectation(description: "nothing came or went")
        quiet.isInverted = true
        let watches = [UsbInterfaceWatch.sl1, (vendor: 0x13E5, product: 0x7FFE)].map {
            UsbInterfaceWatch($0) { quiet.fulfill() }
        }
        XCTAssertTrue(watches.allSatisfy { $0 != nil }, "macOS will not tell")
        wait(for: [quiet], timeout: 0.3)
    }

    func testPlateGone() { picture(InterfaceLostPlate(name: "SL 3"), "gone") }

    func testPlateConnecting() {
        picture(InterfaceLostPlate(name: "SL 3", connecting: "SL 3"), "connecting")
    }

    private func picture(_ plate: InterfaceLostPlate, _ name: String) {
        let size = CGSize(width: 480, height: 200)
        let host = NSHostingView(
            rootView: plate.frame(width: size.width, height: size.height).background(DubColor.surface0))
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: PixelDiff.view(), named: name, testName: "plate")
    }
}
