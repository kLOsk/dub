import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

/// The siren's snare and laser keys, and the Preferences row that picks the
/// snare (Daniel, 2026-12-23).
@MainActor
final class SirenSnareTests: XCTestCase {

    /// The glyphs and the tooltips go by place in the engine's bank.
    func testTheShotsAreWhereTheBoxDrawsThem() {
        let names = sirenPresetNames()
        XCTAssertEqual(names[SirenGlyph.snare], "Snare")
        XCTAssertEqual(names[SirenGlyph.laser], "Laser")
        XCTAssertEqual(names.count, 7)
    }

    func testTheDefaultSnareIsOneTheEngineHas() {
        XCTAssertTrue(sirenSnareNames().contains(WaveformAppModel.sirenSnareDefault))
        XCTAssertEqual(sirenSnareNames(), ["Roots", "Fat", "Heavy"])
    }

    private func snap(
        enabled: Bool, named name: String,
        file: StaticString = #filePath, testName: String = #function, line: UInt = #line
    ) {
        let size = CGSize(width: 520, height: 84)
        let view = ChoiceRow(
            title: "The siren's snare",
            detail: "What the SNARE key plays. Roots is tight, with the most spring. "
                + "Fat is deep and squashed. Heavy is deep with a clap on it.",
            options: ["Roots", "Fat", "Heavy"], selected: "Fat", enabled: enabled,
            onChoose: { _ in }
        )
        .padding(DubSpacing.md)
        .frame(width: size.width, height: size.height, alignment: .top)
        .background(DubColor.surface0)
        .preferredColorScheme(.dark)
        let host = NSHostingView(rootView: view)
        host.appearance = NSAppearance(named: .darkAqua)
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(
            of: host, as: .image(perceptualPrecision: 0.98), named: name,
            file: file, testName: testName, line: line)
    }

    func testTheChoiceRow() {
        snap(enabled: true, named: "fat")
        snap(enabled: false, named: "siren-off")
    }
}
