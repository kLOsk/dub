//
//  RigTableSnapshotTests.swift
//  DubTests
//
//  The DUB FX table as drawn, at rest and with everything on, and what it
//  costs while it runs.
//

import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

@MainActor
final class RigTableSnapshotTests: XCTestCase {

    private func table(_ look: RigLook, _ reading: RigReading) throws -> RigTableView {
        let art = try XCTUnwrap(RigArt.load(from: .main))
        let view = RigTableView(art: art)
        view.frame = CGRect(origin: .zero, size: RigSplit.table)
        view.layoutSubtreeIfNeeded()
        view.apply(look)
        view.freeze(reading)
        return view
    }

    /// The layers as they stand, `scale` pixels a point.
    private func picture(_ view: RigTableView, scale: CGFloat = 1) throws -> NSImage {
        let size = CGSize(width: view.bounds.width * scale, height: view.bounds.height * scale)
        let rep = try XCTUnwrap(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(size.width), pixelsHigh: Int(size.height),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        let context = try XCTUnwrap(NSGraphicsContext(bitmapImageRep: rep)).cgContext
        context.translateBy(x: 0, y: size.height)
        context.scaleBy(x: scale, y: -scale)
        try XCTUnwrap(view.layer).render(in: context)
        let image = NSImage(size: size)
        image.addRepresentation(rep)
        return image
    }

    private func snap(
        _ look: RigLook, _ reading: RigReading, named name: String, testName: String = #function
    ) throws {
        if let folder = ProcessInfo.processInfo.environment["DUB_RIG_LOOK"] {
            // For looking closely, not for comparing.
            let big = try picture(try table(look, reading), scale: 2)
            try big.tiffRepresentation?.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(name).tiff"))
        }
        assertSnapshot(
            of: try picture(try table(look, reading)), as: PixelDiff.snapshotting(),
            named: name, testName: testName)
    }

    func test_atRest() throws {
        try snap(RigLook(), RigReading(), named: "at-rest")
    }

    static let busy: RigLook = {
        var look = RigLook()
        look.controls.on = Set(RigBox.table)
        look.controls.heads = [true, true, false]
        look.controls.binStep = 6
        look.controls.topsOut = true
        look.controls.source = .mic
        look.controls.set(.tripAgain, to: 0.85)
        look.change = .holding
        look.sirenDown = [1]
        look.sirenLegends = ["T", "Y", nil, nil, nil, "N", nil]
        look.sirenDub = 0.6
        look.pads[0] = .init(name: "Air horn", playing: true, legend: "Z")
        look.pads[1] = .init(name: "Rewind!", legend: "X")
        look.pads[6] = .init(name: "Lightning over Kingston", legend: "M")
        look.pads[7] = .init(name: "Gone", missing: true)
        return look
    }()

    func test_everythingOn() throws {
        try snap(
            Self.busy,
            RigReading(wheels: [0.1, -0.23], echo: 0.17, springs: 0, input: 0.2, loopSecs: 0.8),
            named: "everything-on")
    }

    /// Hit: the springs shake, and the plate in front of them covers them.
    func test_tankHit() throws {
        try snap(
            RigLook(), RigReading(wheels: [0, 0], echo: 0, springs: 0.5, input: 0, loopSecs: 0.8),
            named: "tank-hit")
    }

    /// The whole Performance surface with deck B (and then A) as the rig, on
    /// a model of its own. For looking only: it draws the user's settings, so
    /// it runs when asked for, with a scratch library —
    /// `TEST_RUNNER_DUB_RIG_LOOK=<folder> TEST_RUNNER_DUB_DATA_DIR=<folder>`.
    func test_lookAtTheWholeSurface() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let folder = env["DUB_RIG_LOOK"], DubDataDir.current != nil else {
            throw XCTSkip("only when asked for")
        }
        _ = await RigArt.shared()
        for (side, size, mapping) in [
            (DeckSide.b, CGSize(width: 1440, height: 900), false), (.b, CGSize(width: 1440, height: 900), true),
            (.a, CGSize(width: 1440, height: 900), false), (.b, CGSize(width: 1280, height: 800), false),
            (.b, CGSize(width: 1920, height: 1080), false),
        ] {
            let model = WaveformAppModel()
            // With no DJ interface plugged in the model starts in Prep.
            model.engineMode = .timecode
            model.deckStoreA.state.controlMode = side == .a ? 3 : 1
            model.deckStoreB.state.controlMode = side == .b ? 3 : 1
            model.rig.enter(on: side)
            model.rig.toggle(.roundTrip)
            model.mapMode = mapping
            if mapping { model.midi.plugged(["Pad"]) }
            let host = NSHostingView(rootView: PerformanceView(model: model, openPreferences: {}, openAbout: {}))
            let window = NSWindow(
                contentRect: CGRect(origin: .zero, size: size), styleMask: [.borderless],
                backing: .buffered, defer: false)
            window.contentView = host
            window.orderFront(nil)
            try await Task.sleep(nanoseconds: 1_500_000_000)
            let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: rep)
            let name = "surface-\(side == .a ? "a" : "b")-\(Int(size.width))\(mapping ? "-map" : "").png"
            try rep.representation(using: .png, properties: [:])?
                .write(to: URL(fileURLWithPath: folder).appendingPathComponent(name))
            window.orderOut(nil)
        }
    }

    /// The table animates on the main thread, sixty times a second, beside
    /// two waveforms that must not lose a frame to it. The quietest of
    /// three one-second windows, because the test host is the whole app and
    /// its own launch work lands on the same thread.
    func test_itRunsForNextToNothing() throws {
        let view = RigTableView(art: try XCTUnwrap(RigArt.load(from: .main)))
        view.frame = CGRect(origin: .zero, size: RigSplit.table)
        view.apply(Self.busy)
        var turns = 0.0
        view.read = {
            turns += 0.01
            return RigReading(wheels: [turns, -turns], echo: 0.1, springs: 0.1, input: 0.2, loopSecs: 0.8)
        }
        let window = NSWindow(
            contentRect: view.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = view
        window.orderFront(nil)
        RunLoop.main.run(until: Date().addingTimeInterval(1))
        var quietest = Double.infinity
        for _ in 0..<3 {
            let before = Self.mainThreadCPU()
            RunLoop.main.run(until: Date().addingTimeInterval(1))
            quietest = min(quietest, Self.mainThreadCPU() - before)
        }
        window.orderOut(nil)
        print("RIG-COST \(Int(quietest * 1000)) ms of main thread a second")
        XCTAssertLessThan(quietest, 0.1)
    }

    private static func mainThreadCPU() -> Double {
        var info = thread_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout<thread_basic_info>.size / MemoryLayout<integer_t>.size)
        let kr = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                thread_info(mach_thread_self(), thread_flavor_t(THREAD_BASIC_INFO), $0, &count)
            }
        }
        guard kr == KERN_SUCCESS else { return 0 }
        return Double(info.user_time.seconds) + Double(info.user_time.microseconds) / 1e6
            + Double(info.system_time.seconds) + Double(info.system_time.microseconds) / 1e6
    }
}
