//
//  ScratchPad.swift
//  Dub
//
//  A Quick Scratch pad: a record in its sleeve (Daniel, 2026-12-28). As plain
//  key-and-name tiles the four looked like four more hot cues. Press one and
//  its record is on the deck: the sleeve is empty and lit, and says how the
//  tune comes back.
//

import SwiftUI

struct ScratchPad: View {
    let pad: ScratchPadState
    let side: DeckSide
    /// Map mode draws its own cap on the pad.
    var mapping = false
    var onPress: () -> Void = {}
    var onRename: () -> Void = {}
    var onColor: (String?) -> Void = { _ in }

    static let height = DubLayout.deckColumnScratchPadHeight
    /// How much of the record is out of the sleeve; less on a narrow column.
    /// The sleeve's edge has to cut the sticker: with the whole of it out it
    /// lay on the sleeve, to the eye (Daniel, 2026-12-28).
    private static let out: CGFloat = 25
    private static let outNarrow: CGFloat = 20
    private static let narrow: CGFloat = 126

    private var tint: Color { DubColor.deckTint(side) }
    private var bound: Bool { pad.name != nil }
    /// The DJ's own colour, for the sticker and, quieter, the sleeve.
    private var card: Color? { bound ? DubColor.trackLabel(pad.color) : nil }

    var body: some View {
        GeometryReader { geo in
            let out = geo.size.width < Self.narrow ? Self.outNarrow : Self.out
            ZStack(alignment: .leading) {
                record(out: out)
                sleeve
                    .padding(.leading, out)
                face(compact: out < Self.out)
                    .padding(.leading, out + (out < Self.out ? 5 : 8))
                    .padding(.trailing, 5)
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: Self.height)
        .contentShape(Rectangle())
        .onPressDown(enabled: bound, perform: onPress)
        // Only while it is off the deck: a right-click mid-scratch is a hand
        // that slipped, not a request for a dialog.
        .onSecondaryClick {
            guard bound, !pad.engaged else { return .handled }
            return .menu([
                SecondaryMenuItem("Rename…", action: onRename),
                .color(pad.color, pick: onColor),
            ])
        }
        .help(help)
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(pad.name.map { "Quick Scratch \($0)" } ?? "Quick Scratch \(pad.pad + 1), no sample")
        .accessibilityValue(pad.engaged ? "on the deck" : "")
        .mappable(.quickScratch(side, pad.pad))
    }

    /// The edge of the sleeve runs over the record's sticker.
    @ViewBuilder
    private func record(out: CGFloat) -> some View {
        if pad.engaged {
            Circle()
                .strokeBorder(DubColor.textPlaceholder, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                .padding(1)
                .frame(width: Self.height, height: Self.height)
                .mask(alignment: .leading) { Rectangle().frame(width: out) }
        } else if bound, pad.fault == nil, let cover = pad.cover {
            Image(decorative: cover, scale: 2)
                .frame(width: Self.height, height: Self.height)
                .overlay { sticker }
                .overlay(alignment: .leading) { shadow(out: out) }
                .clipShape(Circle())
                .mask(alignment: .leading) { Rectangle().frame(width: out + 2) }
        }
    }

    /// The colour on the cover's white one.
    @ViewBuilder
    private var sticker: some View {
        if let tint = ScratchLabel.tint(pad.color) {
            Circle()
                .fill(tint)
                .frame(width: Self.height * ScratchLabel.share, height: Self.height * ScratchLabel.share)
                .blendMode(.multiply)
        }
    }

    /// The sleeve's, on the record that goes into it.
    private func shadow(out: CGFloat) -> some View {
        LinearGradient(
            colors: [.clear, .black.opacity(0.55)], startPoint: .leading, endPoint: .trailing)
            .frame(width: 6)
            .padding(.leading, out - 6)
    }

    private var sleeve: some View {
        let shape = RoundedRectangle(cornerRadius: 3, style: .continuous)
        return shape
            .fill(card.map { $0.opacity(pad.engaged ? 0.16 : 0.2) } ?? .clear)
            .background(shape.fill(fill))
            .overlay(
                shape.strokeBorder(
                    stroke, style: StrokeStyle(lineWidth: pad.engaged ? 2 : 1, dash: bound ? [] : [3, 3])))
    }

    /// Darker where the record goes in.
    private var fill: LinearGradient {
        let flat = pad.engaged ? tint.opacity(card == nil ? 0.2 : 0) : bound ? DubColor.surface2 : .clear
        let mouth = pad.engaged || !bound ? flat : DubColor.surface0
        return LinearGradient(
            stops: [.init(color: mouth, location: 0), .init(color: flat, location: 0.09)],
            startPoint: .leading, endPoint: .trailing)
    }

    private var stroke: Color {
        if pad.engaged { return tint }
        if pad.fault != nil { return DubColor.stateError.opacity(0.6) }
        return card ?? (bound ? DubColor.textPlaceholder : DubColor.plateEdge)
    }

    private func face(compact: Bool) -> some View {
        HStack(spacing: compact ? 5 : 8) {
            cap
            if pad.engaged {
                Text("Put back")
                    .font(.system(size: compact ? 11 : 14, weight: .semibold))
                    .foregroundStyle(DubColor.textPrimary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
            } else if let name = pad.name {
                if let fault = pad.fault {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(name)
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(DubColor.textTertiary)
                            .lineLimit(1)
                        SampleFaultBadge(fault: fault)
                    }
                } else {
                    PadName(text: name, oneLine: 14, twoLines: 12)
                }
            } else {
                Text("No sample")
                    .font(.system(size: compact ? 10 : 12, weight: .medium))
                    .foregroundStyle(DubColor.textPlaceholder)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private var cap: some View {
        if let legend = pad.legend {
            DubKeycap(
                key: legend, size: .lead,
                fill: pad.engaged ? tint : bound ? nil : .clear,
                ink: pad.engaged ? DubColor.surface0
                    : bound ? DubColor.textPrimary : DubColor.textSecondary)
                .opacity(mapping ? 0 : 1)
        } else if !bound {
            // No key and no sample: the pad's place is all there is to say.
            Text("\(pad.pad + 1)")
                .font(.system(size: 12, weight: .medium, design: .monospaced))
                .foregroundStyle(DubColor.textPlaceholder)
                .frame(width: DubKeycap.leadSide)
        }
    }

    private var help: String {
        guard let name = pad.name else {
            return "Quick Scratch \(pad.pad + 1) — tag a sample with it: right-click a SAMPLES tile"
        }
        if let fault = pad.fault { return "\(name) — \(fault.sentence)" }
        return pad.engaged
            ? "\(name) is on the deck — press to bring the tune back"
            : "Put \(name) on the deck under the needle; the tune parks and comes back "
                + "when you press again"
    }
}
