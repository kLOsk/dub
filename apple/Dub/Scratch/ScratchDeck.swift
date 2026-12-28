//
//  ScratchDeck.swift
//  Dub
//
//  The upper part of a deck column while a Quick Scratch is on: the record on
//  the side of the strips, and beside it what a scratch still needs to know
//  of the tune (Daniel, 2026-12-28). Cues, loop and tempo are for playing
//  songs and step aside. The same height as what it stands in for, so nothing
//  under it moves.
//

import DubCore
import SwiftUI

/// What the column draws of the record.
struct ScratchRecordState: Equatable {
    /// On its label, with the pad's own sheet of paper.
    var name = ""
    var pad = 0
    /// The paper's, one of the tracks' (`ScratchLabel.tint`).
    var color: String?
    var everyTurn = true
    var turns = 1
    var semitones = 0
    var soundSecs: Double = 0
    /// Whether the scratch is written down beside it (Preferences ▸ Decks).
    var line = true

    /// Changes when the label has to.
    var labelId: String { "\(pad) \(name) \(Int((soundSecs * 100).rounded())) \(color ?? "")" }
}

struct ScratchDeck<Header: View, Times: View, Map: View>: View {
    let record: ScratchRecordState
    let side: DeckSide
    var parts = ScratchParts()
    @ViewBuilder let header: () -> Header
    @ViewBuilder let times: () -> Times
    @ViewBuilder let map: () -> Map

    static var height: CGFloat { ScratchDeckLayout.height }

    var body: some View {
        GeometryReader { geo in
            let disc = ScratchDeckLayout.disc(columnWidth: geo.size.width)
            HStack(alignment: .center, spacing: DubSpacing.lg) {
                VStack(alignment: .leading, spacing: 0) {
                    header()
                    Spacer(minLength: 0).frame(height: DubSpacing.sm)
                    times()
                    Spacer(minLength: 0).frame(height: DubSpacing.xs)
                    map()
                    if record.line {
                        Spacer(minLength: 0).frame(height: DubLayout.deckColumnGroupGap)
                        line
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                parts.record(record)
                    .frame(width: disc, height: disc)
                    .accessibilityElement()
                    .accessibilityLabel("The record: \(record.name)")
            }
        }
        .frame(height: Self.height)
    }

    private var line: some View {
        VStack(alignment: .leading, spacing: DubLayout.deckColumnLabelGap) {
            SectionHeading(
                title: "YOUR SCRATCH", accent: DubColor.deckTint(side),
                height: DubLayout.deckColumnLabelHeight)
            parts.line(record)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(DubColor.surface0)
                .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
                        .strokeBorder(DubColor.divider, lineWidth: 1))
                .help("One bar of the tune across. Up and down is where the needle is in the sound: "
                    + "the dotted line is its start. Thick is loud, thin and grey is silent.")
        }
    }
}

enum ScratchDeckLayout {
    /// The header, the times, the map and the hot cues, with the gaps between
    /// them, as the column has them on a tune.
    static let height: CGFloat =
        24 + DubSpacing.sm + 44 + DubSpacing.sm
        + 24 + DubSpacing.xs + DubLayout.deckColumnOverviewHeight + DubLayout.deckColumnGroupGap
        + DubLayout.deckColumnLabelHeight + DubLayout.deckColumnLabelGap
        + DubLayout.cueRowHeight * 2 + DubSpacing.xs

    /// What the switch, the badge and the names need beside the record.
    private static let beside: CGFloat = 244
    private static let smallest: CGFloat = 150

    /// The record is as tall as there is, and gives way to the names on a
    /// column near its floor.
    static func disc(columnWidth: CGFloat) -> CGFloat {
        min(height, max(smallest, columnWidth - beside - DubSpacing.lg)).rounded(.down)
    }

    /// The map's height: with no scratch line under it, it goes down to the
    /// record's foot.
    static func mapHeight(line: Bool) -> CGFloat {
        guard !line else { return DubLayout.deckColumnOverviewHeight }
        return height - (24 + DubSpacing.sm + 44 + DubSpacing.sm + 24 + DubSpacing.xs)
    }
}

/// The two moving pictures, made by whoever has an engine. Without one —
/// previews, tests — a still stands in.
struct ScratchParts {
    var record: (ScratchRecordState) -> AnyView = { _ in
        AnyView(Circle().fill(DubColor.recordVinyl))
    }
    var line: (ScratchRecordState) -> AnyView = { _ in AnyView(Color.clear) }

    init() {}

    /// Drawn off `deckIdx`. `parked` is the tune under the scratch.
    init(engine: DubEngine, deckIdx: UInt64, side: DeckSide, parked: ScratchTuneGrid?) {
        record = { state in
            AnyView(ScratchPane(engine: engine, id: "record \(state.labelId)") { device in
                guard let label = ScratchLabel.sheet(
                    name: state.name, secs: state.soundSecs, seed: state.pad, color: state.color)
                else { throw ScratchPaneError.noImage }
                return try ScratchRecordPicture(
                    device: device, engine: engine, deckIdx: deckIdx, label: label)
            })
        }
        line = { _ in
            AnyView(ScratchPane(engine: engine, id: "line") { device in
                try ScratchLinePicture(
                    device: device, engine: engine, deckIdx: deckIdx,
                    tint: DubColor.deckTint(side).metal, parked: parked)
            })
        }
    }

    /// Stills, for the tests.
    init(record: Image, line: Image) {
        self.record = { _ in AnyView(record.resizable()) }
        self.line = { _ in AnyView(line.resizable()) }
    }
}

extension Color {
    /// As a shader takes it.
    var metal: SIMD4<Float> {
        guard let own = NSColor(self).usingColorSpace(.sRGB) else { return SIMD4(1, 1, 1, 1) }
        return SIMD4(
            Float(own.redComponent), Float(own.greenComponent), Float(own.blueComponent),
            Float(own.alphaComponent))
    }
}
