import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

/// The overview darkens behind the playhead (Daniel, 2026-12-23).
@MainActor
final class PlayedShadeTests: XCTestCase {

    private let band = CGSize(width: 416, height: 56)

    func testItEndsAtThePlayhead() {
        let shaded = PlayedShadeView.shaded(0.25, in: band, .horizontal)
        XCTAssertEqual(shaded, CGRect(x: 0, y: 0, width: 8 + 400 * 0.25, height: 56))
        let column = PlayedShadeView.shaded(0.5, in: CGSize(width: 36, height: 616), .vertical)
        XCTAssertEqual(column, CGRect(x: 0, y: 0, width: 36, height: 8 + 600 * 0.5))
        XCTAssertEqual(PlayedShadeView.shaded(3, in: band, .horizontal).width, 408)
    }

    /// Bars, shade, a cue on each side of the playhead, the playhead: in the
    /// overview's own order, over bars drawn here — the real ones need a
    /// track in a running engine.
    func testHalfPlayed() {
        let bars = Canvas { ctx, size in
            ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .color(DubColor.surface1))
            for i in 0..<100 {
                let height = size.height * (0.35 + 0.5 * abs(sin(Double(i) * 0.21)))
                ctx.fill(
                    Path(CGRect(x: 8 + CGFloat(i) * 4, y: size.height - height, width: 4, height: height)),
                    with: .color(DubColor.deckTint(.a).opacity(0.8)))
            }
        }
        let cues = Canvas { ctx, size in
            for x in [90.0, 330.0] {
                ctx.fill(Path(CGRect(x: x, y: 0, width: 1.5, height: size.height)), with: .color(DubColor.hotCue))
            }
        }
        let view = ZStack {
            bars
            PlayedShade(orientation: .horizontal, fraction: { 0.5 })
            cues
            PlayheadLayer(orientation: .horizontal, fraction: { 0.5 })
        }
        .frame(width: band.width, height: band.height)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: band)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: .image(perceptualPrecision: 0.98), named: "half")
    }
}
