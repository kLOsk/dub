//
//  DeckSections.swift
//  Dub
//
//  The control sections both surfaces draw.
//
//  These began inside `PrepRack` as private types, on the assumption
//  that Prep's surface was its own thing. It is not: Performance's
//  redesign puts the same marks and the same loop in its deck column,
//  and a hot cue has to look and behave identically wherever the DJ
//  meets it. PRD §3.1 — the `cueGroup()` / `CuePadRow` duplication was
//  removed for exactly this reason; re-creating it one surface later
//  would be the same mistake with a different filename.
//
//  What differs between the surfaces is *arrangement*, not component.
//

import AppKit
import SwiftUI

// MARK: - State

/// One cue pad, as the bank draws it.
struct CueSlotState: Equatable, Identifiable {
    let index: Int
    /// `nil` is an empty pad.
    var mark: CueMark?
    /// The key that fires the pad, from the map; `nil` until bound — the
    /// default map reaches the first five.
    var legend: String?
    var id: Int { index }

    var isSet: Bool { mark != nil }
}

/// The last hot cue hit on a deck, by mouse or key: its pad lights with it
/// and fades. `held` for as long as a preview is held down.
struct CueHit: Equatable {
    var index: Int
    var at = Date()
    var held = false

    /// A hit the eye can still be looking for. A pad that comes on screen
    /// later — back from Prep, say — stays dark.
    var isFresh: Bool { Date().timeIntervalSince(at) < 0.5 }
}

/// How a section announces itself: a caps label, and on the right what
/// there is to say about it.
///
/// A hairline ran between the two until 2026-12-25, and most sections
/// printed a count or ○ OFF at the end of it. The rule and the counts said
/// nothing the pads under them do not.
struct SectionHeading: View {
    let title: String
    let accent: Color
    var trailing: String?
    var trailingAccent: Color?
    var height: CGFloat = 14

    var body: some View {
        HStack(spacing: DubSpacing.sm) {
            Text(title)
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(accent)
                .fixedSize()
            Spacer(minLength: 0)
            if let trailing {
                Text(trailing)
                    .font(DubFont.micro)
                    .tracking(DubFont.capsTracking)
                    .foregroundStyle(trailingAccent ?? DubColor.textTertiary)
                    .fixedSize()
            }
        }
        .frame(height: height)
    }
}

// MARK: - Names on pads

/// The size a name is printed at to fit the width its pad leaves.
///
/// Measured, because a name's length is the DJ's to choose: one line at the
/// largest size that holds it, two lines a step smaller, and cut only when
/// neither does. A word is never broken over two lines.
enum PadNameFit {
    static let smallest: CGFloat = 11

    /// `oneLine` and `twoLines` are the largest sizes for each. What fits
    /// at no size is cut at the smallest — on one line when a word of it is
    /// wider than the pad, which two lines would break in the middle.
    static func fit(
        _ text: String, width: CGFloat, oneLine: CGFloat, twoLines: CGFloat
    ) -> (size: CGFloat, lines: Int) {
        var size = oneLine
        while size >= smallest {
            if let lines = lines(text, size: size, width: width), lines == 1 || (lines == 2 && size <= twoLines) {
                return (size, lines)
            }
            size -= 1
        }
        return (smallest, lines(text, size: smallest, width: width) == nil ? 1 : 2)
    }

    /// Lines the name takes at `size`, or `nil` when one of its words is
    /// wider than the pad.
    private static func lines(_ text: String, size: CGFloat, width: CGFloat) -> Int? {
        let space = measure(" ", size: size)
        var count = 1
        var used: CGFloat = 0
        for word in text.split(separator: " ") {
            let w = measure(String(word), size: size)
            guard w <= width else { return nil }
            if used > 0, used + space + w > width {
                count += 1
                used = w
            } else {
                used += (used > 0 ? space : 0) + w
            }
        }
        return count
    }

    static func measure(_ text: String, size: CGFloat) -> CGFloat {
        let font = NSFont.systemFont(ofSize: size, weight: .semibold)
        return (text as NSString).size(withAttributes: [.font: font]).width.rounded(.up)
    }
}

/// A pad's name at the size `PadNameFit` picks, filling what it is given.
struct PadName: View {
    let text: String
    var ink: Color = DubColor.textPrimary
    var oneLine: CGFloat = 14
    var twoLines: CGFloat = 13

    var body: some View {
        GeometryReader { geo in
            let fit = PadNameFit.fit(
                text, width: geo.size.width, oneLine: oneLine, twoLines: twoLines)
            Text(text)
                .font(.system(size: fit.size, weight: .semibold))
                .lineLimit(fit.lines)
                .foregroundStyle(ink)
                .frame(width: geo.size.width, height: geo.size.height, alignment: .leading)
        }
    }
}

// MARK: - HOT CUES

/// Eight pads, four to a row. A pad is its key, in the cue's colour, and
/// the cue's name (2026-12-25): what to press and what it does. It carried
/// a number, a stripe, the name and a time before, the name at 12 pt and
/// the key nowhere — and the number was the key on the first deck only.
///
/// A pad the default map does not reach keeps a small square of its colour
/// where the cap would be, so it still reads as a set cue.
struct CueRowBank: View {
    let slots: [CueSlotState]
    let hasTrack: Bool
    let isPlaying: Bool
    let onCue: (Int, Bool) -> Void
    let onPreviewDown: (Int) -> Void
    let onPreviewUp: () -> Void
    let onRename: (Int) -> Void
    let onColor: (Int, String?) -> Void
    /// The deck the bank belongs to: map mode binds a pad to *that*
    /// deck's cue.
    var side: DeckSide = .a
    /// How many columns to split the bank across.
    ///
    /// Fixed, not adaptive. This was briefly a `ViewThatFits` ladder
    /// picking the widest arrangement that fitted — and `ViewThatFits`
    /// *builds every candidate* to measure it, so the bank rendered its
    /// eight rows two or three times over on every layout pass. Inside
    /// a column whose own width is negotiated against the waveform,
    /// that measurement never settled and the main thread pinned a core
    /// with the app idle.
    var columns: Int = 4
    /// Height of one row, or `nil` to divide `contentHeight` between
    /// them. Prep divides; Performance sets it.
    var rowHeight: CGFloat?
    /// Pin the bank to a height, or let the rows size themselves.
    var contentHeight: CGFloat?
    /// The app these cues came from while the pads show an import's
    /// (`DeckState.hotCuesFrom`); the heading says so, so a Traktor set
    /// is never mistaken for cues set in Dub. `nil` for the DJ's own.
    var cuesFrom: String? = nil
    /// The last cue hit on the deck.
    var hit: CueHit? = nil
    var headingHeight: CGFloat = 14
    var headingGap: CGFloat = DubSpacing.sm

    /// The source tag as the heading prints it.
    static func appName(_ source: String) -> String {
        switch source {
        case "rekordbox": return "REKORDBOX"
        case "itunes": return "APPLE MUSIC"
        default: return source.uppercased()
        }
    }

    /// Rows needed to hold every slot at `columns` per row, rounded up
    /// so the last row is the short one.
    private func rowCount(_ columns: Int) -> Int {
        max(1, Int((Double(slots.count) / Double(max(1, columns))).rounded(.up)))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: headingGap) {
            SectionHeading(
                title: "HOT CUES", accent: DubColor.hotCue,
                trailing: cuesFrom.map { "FROM \(Self.appName($0))" }, height: headingHeight)
            grid(columns: columns)
        }
    }

    /// Row-major: 1-4 across the top, 5-8 across the bottom — the
    /// same shape as a hardware pad bank, which is the arrangement the
    /// hand already knows.
    private func grid(columns: Int) -> some View {
        let cols = max(1, columns)
        return VStack(spacing: DubSpacing.xs) {
            ForEach(0..<rowCount(cols), id: \.self) { line in
                HStack(spacing: DubSpacing.sm) {
                    ForEach(slots.filter { $0.index / cols == line }) { slot in
                        CuePad(
                            slot: slot, side: side, hasTrack: hasTrack, isPlaying: isPlaying,
                            hit: hit?.index == slot.index ? hit : nil,
                            onCue: onCue, onPreviewDown: onPreviewDown, onPreviewUp: onPreviewUp,
                            onRename: onRename, onColor: onColor)
                            // Either a set height or a share of
                            // `contentHeight` — see `rowHeight`.
                            .frame(height: rowHeight)
                            .frame(maxHeight: rowHeight == nil ? .infinity : nil)
                    }
                }
            }
        }
        .frame(height: contentHeight)
    }
}

/// One hot cue.
struct CuePad: View {
    let slot: CueSlotState
    let side: DeckSide
    let hasTrack: Bool
    let isPlaying: Bool
    /// Set when this pad is the one just hit.
    let hit: CueHit?
    let onCue: (Int, Bool) -> Void
    let onPreviewDown: (Int) -> Void
    let onPreviewUp: () -> Void
    let onRename: (Int) -> Void
    let onColor: (Int, String?) -> Void

    /// Map mode draws its own cap on every pad; the pad's steps aside.
    @Environment(\.dubMapping) private var mapping
    @State private var flash = false

    private var tint: Color { DubColor.trackLabel(slot.mark?.color) ?? DubColor.hotCue }
    /// Lit for the moment after a hit, and for as long as a preview is held.
    private var lit: Bool { slot.isSet && (flash || hit?.held == true) }

    var body: some View {
        HStack(spacing: DubSpacing.sm) {
            cap
                .frame(minWidth: DubKeycap.leadSide)
                .opacity(mapping == nil ? 1 : 0)
            name
        }
        .padding(.horizontal, 7)
        .frame(minWidth: DubLayout.cueCellMinWidth, maxWidth: .infinity, maxHeight: .infinity)
        .background(lit ? tint : slot.isSet ? DubColor.surface2 : Color.clear)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
                .strokeBorder(
                    lit ? tint : slot.isSet ? DubColor.divider : DubColor.plateEdge,
                    style: StrokeStyle(lineWidth: 1, dash: slot.isSet ? [] : [3, 3])))
        .contentShape(Rectangle())
        // A set cue on a *paused* deck previews while held — the CDJ
        // gesture. Everything else (setting an empty pad, ⇧-clearing,
        // jumping on a running deck) stays mouse-down, because a cue
        // handler has to capture the playhead at the press.
        .modifier(
            CueRowGesture(
                previewable: hasTrack && slot.isSet && !isPlaying,
                enabled: hasTrack,
                onDown: { onPreviewDown(slot.index) },
                onUp: onPreviewUp,
                onClick: { onCue(slot.index, NSEvent.modifierFlags.contains(.shift)) }))
        .help(helpText)
        .contextMenu {
            if slot.isSet {
                Button("Rename…") { onRename(slot.index) }
                Menu("Colour") {
                    Button("None") { onColor(slot.index, nil) }
                    ForEach(Array(DubColor.trackLabelPalette.enumerated()), id: \.offset) {
                        _, entry in
                        Button(entry.token.capitalized) { onColor(slot.index, entry.token) }
                    }
                }
                Divider()
                Button("Clear") { onCue(slot.index, true) }
            }
        }
        .mappable(.deckCue(side, slot.index))
        .task(id: hit) { await light() }
    }

    /// Full at once and gone in a third of a second: long enough to catch
    /// in the corner of the eye, short enough that the next hit shows.
    private func light() async {
        guard let hit, hit.held || hit.isFresh else {
            flash = false
            return
        }
        flash = true
        guard !hit.held else { return }
        try? await Task.sleep(nanoseconds: 90_000_000)
        guard !Task.isCancelled else { return }
        withAnimation(.easeOut(duration: 0.28)) { flash = false }
    }

    @ViewBuilder
    private var cap: some View {
        if let legend = slot.legend {
            DubKeycap(
                key: legend, size: .lead,
                fill: slot.isSet ? (lit ? DubColor.surface0 : tint) : .clear,
                ink: slot.isSet ? (lit ? tint : DubColor.surface0) : DubColor.textSecondary)
        } else if slot.isSet {
            RoundedRectangle(cornerRadius: 3, style: .continuous)
                .fill(lit ? DubColor.surface0 : tint)
                .frame(width: 12, height: 12)
        } else {
            Color.clear.frame(width: 12, height: 12)
        }
    }

    /// The cue's name; its time when it has none, which most have when they
    /// are dropped mid-listen.
    @ViewBuilder
    private var name: some View {
        if let mark = slot.mark {
            let ink = lit ? DubColor.surface0 : DubColor.textPrimary
            if let name = mark.name, !name.isEmpty {
                PadName(text: name, ink: ink)
            } else {
                Text(CueTimecode.format(mark.positionSecs))
                    .font(.system(size: 13, weight: .medium, design: .monospaced))
                    .foregroundStyle(ink)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        } else {
            Spacer(minLength: 0)
        }
    }

    private var helpText: String {
        let n = slot.index + 1
        guard let mark = slot.mark else {
            return hasTrack ? "Hot cue \(n) — click to set at the playhead" : "Hot cue \(n) — load a track first"
        }
        let what = "Hot cue \(n)" + (mark.name.map { " · \($0)" } ?? "")
            + " at \(CueTimecode.format(mark.positionSecs))"
        return isPlaying
            ? "\(what) — click to jump, ⇧-click to clear"
            : "\(what) — hold to preview, ⇧-click to clear"
    }
}

/// Routes a cue row to press-and-hold or to mouse-down. One or the
/// other — a view carrying both would have the hold gesture swallow the
/// click that sets an empty pad.
struct CueRowGesture: ViewModifier {
    let previewable: Bool
    let enabled: Bool
    let onDown: () -> Void
    let onUp: () -> Void
    let onClick: () -> Void

    func body(content: Content) -> some View {
        if previewable {
            content.onPressHold(onDown: onDown, onUp: onUp)
        } else {
            content.onPressDown(enabled: enabled, perform: onClick)
        }
    }
}

private extension View {
    /// Fills the button's height; in map mode the label sits at the foot of
    /// it, out from under the mode's cap in the top corner.
    func clearOfMapCap(_ mapping: Bool) -> some View {
        frame(maxHeight: .infinity, alignment: mapping ? .bottom : .center)
            .padding(.bottom, mapping ? DubSpacing.xs : 0)
    }
}

// MARK: - LOOP

/// LOOP, ÷2, every length, ×2.
///
/// The lengths are in **beats**, ascending left to right, all eight on the
/// row (2026-12-25). It showed four at a time with ‹ › walking them, and
/// the same two buttons turned into ÷2 and ×2 once a loop ran: two controls
/// in one place, and a length out of view had to be fetched first.
///
/// One length is always marked. LOOP — or its key — starts a loop of it and
/// ends the running one; ÷2 and ×2 move the mark, and a running loop with
/// it, keeping the loop's start. A click on a length loops it, a click on
/// the running one ends it.
struct LoopEngine: View {
    /// The marked length: the running loop's, else the one LOOP starts.
    /// `nil` while a loop runs that is no whole length of these.
    let marked: Double?
    let engaged: Bool
    let hasTrack: Bool
    /// The deck, so map mode binds a length or a stepper to *its* loop.
    var side: DeckSide = .a
    var legends = Legends()
    /// Narrower buttons, for a column near its floor.
    var compact = false
    let onToggle: () -> Void
    let onLoop: (Double) -> Void
    let onScale: (_ double: Bool) -> Void
    let onExit: () -> Void

    /// The keys, from the map; `nil` until bound.
    struct Legends: Equatable {
        var toggle: String?
        var half: String?
        var double: String?
    }

    @Environment(\.dubMapping) private var mapping

    static let sizes: [Double] = [0.125, 0.25, 0.5, 1, 2, 4, 8, 16]

    /// The length one ÷2 or ×2 away, `nil` past either end.
    static func step(_ beats: Double, double: Bool) -> Double? {
        let next = double ? beats * 2 : beats / 2
        return sizes.first { abs($0 - next) < 1e-9 }
    }

    private static let gap: CGFloat = 6
    private static let compactLoop: CGFloat = 72
    private static let compactStepper: CGFloat = 30
    private static let lengthMinWidth: CGFloat = 22
    /// The narrowest the row lays out at (`test_deckColumn_floorHoldsItsRows`).
    static let minWidth = compactLoop + compactStepper * 2 + gap * 3 + lengthMinWidth * CGFloat(sizes.count)

    var body: some View {
        HStack(spacing: Self.gap) {
            loopButton
            stepper(double: false, legend: legends.half)
            lengths
            stepper(double: true, legend: legends.double)
        }
        .frame(height: DubLayout.deckColumnLoopHeight)
    }

    private var loopButton: some View {
        HStack(spacing: compact ? 5 : DubSpacing.sm) {
            Text("LOOP")
                .font(.system(size: 13, weight: .bold))
                .tracking(0.4)
                .fixedSize()
            if let key = legends.toggle {
                DubKeycap(
                    key: key, size: .lead,
                    fill: engaged ? DubColor.surface0 : nil,
                    ink: engaged ? DubColor.loop : DubColor.textPrimary)
                    .opacity(mapping == nil ? 1 : 0)
            }
        }
        .foregroundStyle(
            engaged ? DubColor.surface0 : hasTrack ? DubColor.loop : DubColor.textPlaceholder)
        .frame(width: compact ? Self.compactLoop : 84)
        .clearOfMapCap(mapping != nil)
        .background(engaged ? DubColor.loop : DubColor.surface2)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
                .strokeBorder(engaged ? DubColor.loop : DubColor.divider, lineWidth: 1))
        .contentShape(Rectangle())
        .onPressDown(enabled: hasTrack, perform: onToggle)
        .help(engaged
            ? "Leave the loop"
            : "Loop the last \(Self.words(marked ?? 4)) — the marked length")
        .mappable(.loopToggle(side))
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel("Loop")
        .accessibilityValue(engaged ? "on" : "off")
    }

    private var lengths: some View {
        HStack(spacing: 0) {
            ForEach(Array(Self.sizes.enumerated()), id: \.offset) { index, beats in
                let here = marked.map { abs($0 - beats) < 1e-9 } ?? false
                let on = here && engaged
                Text(Self.label(beats))
                    .font(.system(size: beats < 1 ? 12 : 15, weight: here ? .bold : .semibold))
                    .foregroundStyle(
                        on ? DubColor.surface0
                            : !hasTrack ? DubColor.textPlaceholder
                            : here ? DubColor.loop : DubColor.textSecondary)
                    .fixedSize()
                    .frame(minWidth: Self.lengthMinWidth, maxWidth: .infinity)
                    .clearOfMapCap(mapping != nil)
                    .background(on ? DubColor.loop : DubColor.surface3)
                    .overlay {
                        if here, !engaged, hasTrack {
                            Rectangle().strokeBorder(DubColor.loop, lineWidth: 2)
                        }
                    }
                    .overlay(alignment: .leading) {
                        if index > 0, !here {
                            Rectangle().fill(DubColor.divider).frame(width: 1)
                        }
                    }
                    .contentShape(Rectangle())
                    .onPressDown(enabled: hasTrack) {
                        if on { onExit() } else { onLoop(beats) }
                    }
                    .mappable(.loopSize(side, index))
                    .help(on
                        ? "Looping \(Self.words(beats)) — press again to leave"
                        : "Loop the last \(Self.words(beats))")
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
                .strokeBorder(DubColor.divider, lineWidth: 1))
    }

    private func stepper(double: Bool, legend: String?) -> some View {
        let enabled = hasTrack && (marked.map { Self.step($0, double: double) != nil } ?? engaged)
        return VStack(spacing: 0) {
            Text(double ? "×2" : "÷2")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(enabled ? DubColor.textPrimary : DubColor.textPlaceholder)
            if let legend, mapping == nil {
                Text(legend)
                    .font(.system(size: 11, weight: .semibold, design: .monospaced))
                    .foregroundStyle(DubColor.textSecondary)
            }
        }
        .fixedSize()
        .frame(width: compact ? Self.compactStepper : 42)
        .clearOfMapCap(mapping != nil)
        .background(DubColor.surface2)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
                .strokeBorder(DubColor.divider, lineWidth: 1))
        .contentShape(Rectangle())
        .onPressDown(enabled: enabled) { onScale(double) }
        .mappable(.loopScale(side, double: double))
        .help(engaged
            ? (double ? "Double the running loop" : "Halve the running loop, keeping its start")
            : (double ? "Mark the next longer length" : "Mark the next shorter length"))
        .accessibilityAddTraits(.isButton)
    }

    /// `1/8` rather than `0.125` — a DJ reads loop sizes as fractions.
    static func label(_ beats: Double) -> String {
        if beats >= 1 { return String(Int(beats)) }
        return "1/\(Int((1 / beats).rounded()))"
    }

    private static func words(_ beats: Double) -> String {
        "\(label(beats)) beat" + (beats > 1 ? "s" : "")
    }
}
