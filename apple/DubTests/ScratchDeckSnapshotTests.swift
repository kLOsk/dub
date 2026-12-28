//
//  ScratchDeckSnapshotTests.swift
//  DubTests
//
//  What a deck looks like while a sample is scratched. The record and the
//  scratch line are Metal and drawn off the screen here, by the same code the
//  deck uses.
//

import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

final class ScratchDeckSnapshotTests: XCTestCase {

    private static let floor = DubLayout.performanceDeckColumnMinWidth

    private func check(
        _ image: CGImage, named name: String, file: StaticString = #filePath,
        testName: String = #function, line: UInt = #line
    ) {
        let rep = NSBitmapImageRep(cgImage: image)
        let picture = NSImage(size: NSSize(width: image.width, height: image.height))
        picture.addRepresentation(rep)
        assertSnapshot(
            of: picture, as: PixelDiff.snapshotting(), named: name, file: file,
            testName: testName, line: line)
    }

    /// Drawn at two pixels to a point, whatever screen the test runs on.
    @MainActor
    private func check(
        _ view: some View, width: CGFloat, height: CGFloat, named name: String,
        file: StaticString = #filePath, testName: String = #function, line: UInt = #line
    ) throws {
        let host = NSHostingView(rootView: view.frame(width: width, height: height))
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(width * 2), pixelsHigh: Int(height * 2),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        rep.size = NSSize(width: width, height: height)
        host.cacheDisplay(in: host.bounds, to: rep)
        try check(
            XCTUnwrap(rep.cgImage), named: name, file: file, testName: testName, line: line)
    }

    private func record(
        _ printed: ScratchPrint, at secs: Double, name: String = "Ahh", side: CGFloat = 276,
        color: String? = nil
    ) throws -> CGImage {
        let device = try XCTUnwrap(WaveformView.preferredDevice())
        let label = try XCTUnwrap(ScratchLabel.image(
            name: name, secs: printed.soundSecs, seed: 0, color: color))
        let picture = try ScratchRecordPicture(
            device: device, label: label, generation: { 1 }, printed: { printed },
            position: { _ in secs })
        return try ScratchPaneRenderer(device: device, picture: picture)
            .image(points: CGSize(width: side, height: side), scale: 2)
    }

    /// Two slow pushes, a chirp and a rest, written against a bar of 70 BPM.
    private func line(_ printed: ScratchPrint, beats: Int = 4) throws -> CGImage {
        let device = try XCTUnwrap(WaveformView.preferredDevice())
        var at = 0.0
        let hand: (Double) -> Double = { bar in
            switch bar {
            case ..<0.25: return bar / 0.25 * 0.55
            case ..<0.4: return 0.55 * (1 - (bar - 0.25) / 0.15)
            case ..<0.6: return 0.3 * abs(sin((bar - 0.4) / 0.2 * 3 * .pi))
            default: return 0.05
            }
        }
        let picture = try ScratchLinePicture(
            device: device, tint: DubColor.deckTint(.a).metal,
            clock: ScratchBarClock { _ in ScratchBarClock.Now(bars: at, beats: beats, secs: at * 3.43) },
            generation: { 1 }, printed: { printed }, position: { _ in hand(at) })
        while at < 0.72 {
            picture.prepare(hostTimeNs: nil)
            at += 1.0 / 206
        }
        return try ScratchPaneRenderer(device: device, picture: picture)
            .image(points: CGSize(width: 372, height: 80), scale: 2)
    }

    @MainActor
    private func deck(_ state: DeckColumnState, width: CGFloat) throws -> some View {
        let printed = ScratchPrint.fixture(soundSecs: 0.95)
        var parts = ScratchParts()
        if state.record != nil {
            parts = ScratchParts(
                record: Image(decorative: try record(printed, at: 0.2), scale: 2),
                line: Image(decorative: try line(printed), scale: 2))
        }
        return DeckColumn(state: state, scratchParts: parts) {
            Rectangle().fill(DubColor.surface0)
                .frame(height: state.record.map { ScratchDeckLayout.mapHeight(line: $0.line) }
                    ?? DubLayout.deckColumnOverviewHeight)
        }
        .frame(width: width)
        .frame(maxHeight: .infinity, alignment: .top)
        .background(DubColor.surface1)
    }

    // MARK: -

    func test_record() throws {
        let word = ScratchPrint.fixture(soundSecs: 0.95)
        try check(record(word, at: 0), named: "record-at-its-start")
        try check(record(word, at: 1.8 * 7 + 1.2), named: "record-coming-back")
        let long = ScratchPrint.fixture(soundSecs: 2.5, turns: 2)
        try check(record(long, at: 1.9, name: "Scratch Sentence"), named: "record-second-turn")
        let once = ScratchPrint.fixture(soundSecs: 9, everyTurn: false)
        try check(record(once, at: 4, name: "Phrase"), named: "record-plays-once")
    }

    func test_line() throws {
        let word = ScratchPrint.fixture(soundSecs: 0.6)
        try check(line(word), named: "line-against-the-beat")
        try check(line(word, beats: 0), named: "line-without-a-beat")
    }

    @MainActor
    func test_deck() throws {
        try check(deck(.scratchFixture(), width: 660), width: 660, height: 424, named: "deck")
        try check(
            deck(.scratchFixture(side: .b, everyTurn: false, semitones: -3, playingOn: nil), width: 660),
            width: 660, height: 424, named: "deck-parked-plays-once")
        try check(
            deck(.scratchFixture(line: false), width: 660), width: 660, height: 424,
            named: "deck-without-the-line")
        try check(
            deck(.scratchFixture(turns: 2, semitones: 12), width: Self.floor), width: Self.floor,
            height: 424, named: "deck-at-the-floor")
    }

    /// The sleeves are there on a tune as well, and with the record off.
    @MainActor
    func test_sleeves() throws {
        var state = DeckColumnState.loadedFixture(side: .a)
        state.scratch = DeckColumnState.scratchFixture().scratch
        state.scratch[0].engaged = false
        state.scratch[1].fault = .missing("fresh.wav")
        state.scratch[2] = ScratchPadState(pad: 2, legend: "D")
        state.scratch[3].legend = nil
        try check(deck(state, width: 660), width: 660, height: 424, named: "sleeves")
        try check(deck(state, width: Self.floor), width: Self.floor, height: 424, named: "sleeves-at-the-floor")
    }

    /// The sticker is the same paper on the deck as on the pad, and every
    /// colour leaves its ink readable.
    @MainActor
    func test_colouredStickers() throws {
        let tokens = DubColor.trackLabelPalette.map(\.token)
        let records = try tokens.map {
            try record(.fixture(soundSecs: 0.95), at: 0, name: $0.capitalized, side: 200, color: $0)
        }
        let rows = VStack(spacing: DubSpacing.sm) {
            ForEach([0, 4], id: \.self) { from in
                HStack(spacing: DubSpacing.sm) {
                    ForEach(from..<from + 4, id: \.self) { Image(decorative: records[$0], scale: 2) }
                }
            }
        }
        .padding(DubSpacing.md)
        .background(DubColor.surface1)
        try check(rows, width: 848, height: 432, named: "coloured-stickers")
    }

    /// Every colour a pad can have, a plain one, and the one whose record is
    /// on the deck.
    @MainActor
    func test_sleeveColours() throws {
        let tokens = DubColor.trackLabelPalette.map(\.token) + [nil, "red"]
        let pads = tokens.enumerated().map { at, token in
            ScratchPadState(
                pad: at, name: token?.capitalized ?? "Plain", engaged: at == 9, legend: "A",
                cover: DeckColumnState.cover(secs: 0.5 + 0.12 * Double(at)), color: token)
        }
        let rows = VStack(spacing: DubSpacing.sm) {
            ForEach([0, 5], id: \.self) { from in
                HStack(spacing: DubSpacing.sm) {
                    ForEach(pads[from..<from + 5]) { ScratchPad(pad: $0, side: .a) }
                }
            }
        }
        .padding(DubSpacing.md)
        .background(DubColor.surface1)
        try check(rows, width: 800, height: 120, named: "sleeve-colours")
    }
}
