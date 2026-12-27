//
//  DebugRigTests.swift
//  DubTests
//
//  What a Debug build is told to play on, and where its sound comes out.
//

import DubCore
import SnapshotTesting
import SwiftUI
import XCTest
@testable import Dub

@MainActor
final class DebugRigTests: XCTestCase {

    private func device(_ name: String, outputs: UInt32 = 4) -> AudioDeviceInfo {
        AudioDeviceInfo(
            uid: "uid \(name)", name: name, manufacturer: "", inputChannels: 0, outputChannels: outputs,
            category: outputs > 2 ? .performanceInterface : .builtInOutput)
    }

    private func choices(
        _ interfaces: [AudioDeviceInfo], told rig: DebugRig = .automatic, output: AudioDeviceInfo? = nil
    ) -> DebugChoices {
        DebugChoices(
            rig: rig, interfaces: interfaces,
            outputs: interfaces + [device("MacBook Pro Speakers", outputs: 2)],
            chosenOutput: output?.uid, isController: { $0.name.contains(Flx2.device) })
    }

    func testAutomaticSaysWhatItFound() {
        XCTAssertEqual(choices([]).automatic, "Automatic: Prep, nothing is plugged in")
        let one = choices([device("SL 3")])
        XCTAssertEqual(one.automatic, "Automatic: SL 3")
        XCTAssertTrue(one.interfaces.isEmpty, "alone it is what Automatic plays on")
        XCTAssertEqual(choices([device("SL 3"), device("DDJ-FLX2")]).interfaces.count, 2)
    }

    func testAControllersSoundMovesAndAnInterfacesDoesNot() {
        let flx2 = device("DDJ-FLX2"), sl3 = device("SL 3"), mac = device("MacBook Pro Speakers", outputs: 2)
        let own = choices([flx2])
        XCTAssertEqual(own.ownSound, "The DDJ-FLX2 itself")
        XCTAssertEqual(own.outputs.map(\.name), ["MacBook Pro Speakers"], "itself is the first line already")
        XCTAssertNil(own.note)

        let macs = choices([flx2], output: mac)
        XCTAssertEqual(macs.shownOutput, mac.uid)
        XCTAssertNotNil(macs.note, "it says that the headphones are left out")

        let vinyl = choices([sl3], output: mac)
        XCTAssertFalse(vinyl.canMoveSound)
        XCTAssertNil(vinyl.shownOutput, "not a choice that does nothing")
        XCTAssertTrue(choices([sl3], told: .noHardware, output: mac).canMoveSound)
    }

    func testAnInterfaceThatWasUnpluggedIsNoLongerShown() {
        let gone = DebugRig.interface(uid: "uid SL 3")
        XCTAssertEqual(choices([device("DDJ-FLX2")], told: gone).shown, .automatic)
        let both = choices([device("DDJ-FLX2"), device("SL 3")], told: gone)
        XCTAssertEqual(both.shown, gone)
        XCTAssertFalse(both.canMoveSound, "it is the SL 3's session")
    }

    func testTheCommandLinePicks() throws {
        let name = "dub.tests.debugrig"
        let suite = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { suite.removePersistentDomain(forName: name) }
        XCTAssertEqual(DebugRig.fromArguments(suite), .automatic)
        suite.set("perf", forKey: "dubForceMode")
        XCTAssertEqual(DebugRig.fromArguments(suite), .noHardware)
        suite.set("prep", forKey: "dubForceMode")
        XCTAssertEqual(DebugRig.fromArguments(suite), .prep)
        XCTAssertNil(DebugRig.automatic.mode)
    }

    func testTheSection() {
        let model = WaveformAppModel()
        for (name, interface, output) in [
            ("flx2-on-the-mac", device("DDJ-FLX2"), device("MacBook Pro Speakers", outputs: 2) as AudioDeviceInfo?),
            ("sl3", device("SL 3"), nil),
        ] {
            model.performanceDevices = [interface]
            model.outputDevices = [interface, device("MacBook Pro Speakers", outputs: 2)]
            model.selectedOutputUID = output?.uid
            let view = DebugSection(model: model)
                .frame(width: 520)
                .padding(DubSpacing.lg)
                .background(DubColor.surface0)
            let host = NSHostingView(rootView: view)
            host.frame = CGRect(origin: .zero, size: host.fittingSize)
            assertSnapshot(of: host, as: .image(precision: 0.99, perceptualPrecision: 0.98), named: name)
        }
    }
}
