import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

/// PHONO or LINE on the SL 1, which has no switch of its own for it.
@MainActor
final class RaneSL1SectionTests: XCTestCase {

    private var defaults = UserDefaults()
    private let suite = "dub.tests.sl1"

    override func setUp() async throws {
        defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defaults.removePersistentDomain(forName: suite)
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suite)
    }

    func testItIsPhonoUntilTheDJSaysLineAndStaysThat() {
        XCTAssertTrue(RaneSL1Inputs.choice(in: defaults))
        let inputs = RaneSL1Inputs(defaults: defaults, tell: { $0 })
        inputs.set(phono: false)
        XCTAssertFalse(RaneSL1Inputs.choice(in: defaults))
    }

    func testItShowsWhatTheBoxSaysNotWhatWasAsked() async throws {
        let stubborn = RaneSL1Inputs(defaults: defaults, tell: { _ in true })
        stubborn.set(phono: false)
        try await settle { stubborn.phono == true }
    }

    func testWithNoBoxThereIsNoSwitch() async throws {
        let inputs = RaneSL1Inputs(defaults: defaults, tell: { _ in nil })
        inputs.set(phono: true)
        try await settle { inputs.phono == nil }
    }

    func testTheSwitch() {
        let size = CGSize(width: 520, height: 110)
        let view = RaneSL1Switch(phono: .constant(true))
            .padding(DubSpacing.md)
            .frame(width: size.width, height: size.height)
            .background(DubColor.surface0)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: PixelDiff.view(), named: "phono")
    }

    private func settle(_ done: @MainActor () -> Bool) async throws {
        for _ in 0..<200 where !done() {
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        XCTAssertTrue(done())
    }
}
