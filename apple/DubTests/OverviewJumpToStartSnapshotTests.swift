import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

/// The jump-to-start button at the left of a deck column's overview
/// (Daniel, 2026-12-05), lit with a track loaded and dimmed without one.
@MainActor
final class OverviewJumpToStartSnapshotTests: XCTestCase {

    private func snap(
        enabled: Bool, named name: String,
        file: StaticString = #filePath, testName: String = #function, line: UInt = #line
    ) {
        let width: CGFloat = 40
        let height = DubLayout.deckColumnOverviewHeight + 16
        let view = OverviewJumpToStart(
            height: DubLayout.deckColumnOverviewHeight, enabled: enabled, action: {}
        )
        .frame(width: width, height: height)
        .background(DubColor.surface0)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(
            of: host, as: .image(perceptualPrecision: 0.98), named: name,
            file: file, testName: testName, line: line)
    }

    func testLitWithATrack() {
        snap(enabled: true, named: "lit")
    }

    func testDimmedWithoutATrack() {
        snap(enabled: false, named: "dimmed")
    }
}
