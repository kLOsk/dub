//
//  LaunchScreenTests.swift
//  DubTests
//

import AppKit
import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

@MainActor
final class LaunchScreenTests: XCTestCase {

    // MARK: The turn

    func testTheRecordRunsAt33AndIsBrakedEvenlyToTwelve() throws {
        let steps = LaunchTurn.steps
        let free = (steps[1].turns - steps[0].turns) / (steps[1].secs - steps[0].secs)
        XCTAssertEqual(free * 60, 100.0 / 3, accuracy: 1e-9, "turns a minute")
        // An even brake goes half as far as the free record in its time, so
        // there is no jerk where the hand comes down.
        let braked = (steps[2].turns - steps[1].turns) / (steps[2].secs - steps[1].secs)
        XCTAssertEqual(braked, free / 2, accuracy: 1e-9)
        XCTAssertEqual(steps[2], LaunchTurn.Step(secs: LaunchTurn.secs, turns: 0))
        XCTAssertEqual(try XCTUnwrap(steps.last).turns, 0)
        XCTAssertEqual(steps.map(\.secs), steps.map(\.secs).sorted())
        XCTAssertLessThan(try XCTUnwrap(steps.last).secs, LaunchTurn.secs + LaunchTurn.restSecs)
    }

    /// Daniel, 2026-12-28: 0.9 s was a bit too fast, 4.2 s too slow, and it
    /// may stand at twelve a little longer.
    func testThePaceIsDaniels() {
        XCTAssertEqual(LaunchTurn.secs, 1.66, accuracy: 0.001)
        XCTAssertEqual(LaunchTurn.restSecs, 0.6)
    }

    // MARK: After a crash

    func testOnlyADubThatWasNotClosedIsOpenedInAHurry() {
        let settings = SettingsInMemory()
        // Not the app's own: the runner is a whole Dub, which would close.
        let center = NotificationCenter()
        func open() -> LaunchScreen { LaunchScreen(defaults: settings, calm: false, center: center) }
        XCTAssertFalse(open().inAHurry)
        let second = open()
        XCTAssertTrue(second.inAHurry, "the first never closed")
        center.post(name: NSApplication.willTerminateNotification, object: nil)
        XCTAssertFalse(open().inAHurry)
    }

    func testInAHurryTheDecksDoNotWaitForTheRecord() async {
        let settings = SettingsInMemory()
        settings.set(true, forKey: LaunchScreen.openKey)
        let screen = LaunchScreen(defaults: settings, calm: false, center: NotificationCenter())
        let began = Date()
        await screen.opened()
        XCTAssertFalse(screen.isUp)
        XCTAssertLessThan(Date().timeIntervalSince(began), LaunchTurn.secs)
    }

    // MARK: The stamp

    func testEveryDubBefore1_0IsATestPressing() {
        XCTAssertEqual(LaunchLabel.stamp("1.0.0-alpha.5"), "1.0.0 alpha 5")
        XCTAssertEqual(LaunchLabel.stamp("1.0.0-rc.1"), "1.0.0 rc 1")
        XCTAssertNil(LaunchLabel.stamp("1.0.0"))
    }

    // MARK: Pictures

    private func check(
        _ layer: CALayer, _ size: CGSize, scale: CGFloat, named name: String,
        testName: String = #function, line: UInt = #line
    ) throws {
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        let context = try XCTUnwrap(CGContext(
            data: nil, width: Int(size.width * scale), height: Int(size.height * scale),
            bitsPerComponent: 8, bytesPerRow: 0, space: space,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.scaleBy(x: scale, y: scale)
        context.interpolationQuality = .high
        context.setFillColor(CGColor(srgbRed: 11 / 255, green: 12 / 255, blue: 15 / 255, alpha: 1))
        context.fill(CGRect(origin: .zero, size: size))
        layer.render(in: context)
        let image = try XCTUnwrap(context.makeImage())
        let picture = NSImage(size: NSSize(width: image.width, height: image.height))
        picture.addRepresentation(NSBitmapImageRep(cgImage: image))
        assertSnapshot(
            of: picture, as: PixelDiff.snapshotting(), named: name, testName: testName, line: line)
    }

    private func record(_ size: CGSize, turned: Double = 0) throws -> CALayer {
        let view = LaunchRecordView(frame: CGRect(origin: .zero, size: size))
        let pictures = LaunchPictures.get()
        view.show(pictures)
        view.turned = turned
        view.layoutSubtreeIfNeeded()
        let layer = try XCTUnwrap(view.layer)
        // The label carries this Dub's version, and a new version is not a
        // new picture.
        let own = try XCTUnwrap(pictures.label)
        let worn = try XCTUnwrap(Self.layer(in: layer, showing: own))
        worn.contents = try XCTUnwrap(LaunchLabel.image(version: "1.0.0-alpha.5"))
        return layer
    }

    private static func layer(in layer: CALayer, showing picture: CGImage) -> CALayer? {
        if let contents = layer.contents, CFEqual(contents as CFTypeRef, picture) { return layer }
        return (layer.sublayers ?? []).lazy.compactMap { Self.layer(in: $0, showing: picture) }.first
    }

    func test_launchScreen() throws {
        let window = CGSize(width: 1440, height: 900)
        try check(record(window), window, scale: 1, named: "at-twelve")
        try check(record(window, turned: -LaunchTurn.turns), window, scale: 0.5, named: "let-go")
    }

    /// The About window's, and a finished version's: no stamp.
    func test_smallRecord() throws {
        let panel = CGSize(width: 488, height: 305)
        try check(record(panel), panel, scale: 2, named: "about")
        let label = CALayer()
        label.contents = try XCTUnwrap(LaunchLabel.image(version: "1.0.0"))
        label.frame = CGRect(x: 0, y: 0, width: 476, height: 476)
        try check(label, label.bounds.size, scale: 1, named: "no-stamp")
    }
}
