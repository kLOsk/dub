//
//  SampleShelf.swift
//  Dub
//
//  The sampler, on both surfaces.
//
//  Prep drew this first as a drop shelf — eight tiles, dashed while
//  empty, right-click to unload — and Performance kept a separate row of
//  four `TriggerPadGroup` pads bound from it in Preferences. Same files,
//  two racks, and a slot loaded on the shelf was not a pad you could
//  fire. It is one view now: Prep loads and auditions, Performance fires,
//  and the tile a hand learns in the one place is the tile it finds in
//  the other.
//
//  ## The gestures
//
//  * **Press** fires the slot on mouse-down, like every pad. Pressing a
//    sounding slot starts it over (the engine crossfades the retrigger).
//  * **Right-click while sounding stops it.** No menu — a hand mid-set
//    wants the horn gone, not a list to read.
//  * **Right-click while quiet offers the Quick Scratch tag, Rename… and
//    Unload.**
//    The destructive gesture only exists when there is nothing to
//    interrupt; the tag is prep work and lives on the tile because the
//    tile is where the sample is.
//  * **Drop** loads, onto empty and full alike. There is no Add button:
//    a sample arrives by being dragged from the track list or Finder,
//    which is where the DJ is already looking when they decide something
//    should be a stab.
//
//  Loading is Prep work by the placement rule, but the drop target costs
//  nothing to keep on Performance, and refusing it there would be a
//  gratuitous difference between two drawings of the same thing.
//

import SwiftUI

// MARK: - State

/// One slot as drawn.
struct SampleSlotState: Equatable, Identifiable {
    var index: Int
    /// Display name of the loaded sample; `nil` is an empty slot.
    var name: String?
    /// The sample's shape, `0...1` per bar; empty until it is known.
    var wave: [Float] = []
    /// `true` while the one-shot is sounding.
    var playing: Bool = false
    /// How far through the take, `0...1`. `0` when idle.
    var progress: Double = 0
    /// The Quick Scratch pad this slot answers to (0-based), printed
    /// on the tile as `QS 1`; `nil` when it is a plain sampler slot.
    var quickScratch: Int?
    /// The key that fires the slot, from the map; `nil` until the DJ
    /// binds one in map mode.
    var legend: String?
    /// Set when the slot's file is gone or unreadable: the tile says so
    /// instead of drawing a name that looks ready to fire.
    var fault: SampleFault?

    var id: Int { index }
}

/// Everything the shelf draws.
struct SampleShelfState: Equatable {
    var slots: [SampleSlotState]
    /// Where the pads fire — the master by default, or the deck(s) the
    /// DJ pinned the rack to. `nil` hides the pill: Prep is one deck,
    /// and a `→ A` there would be noise.
    var output: RackOutputState?
    /// Prep's sample cutter; `nil` where there is none to offer.
    var cutter: Cutter?

    /// `off` before a track is loaded. While `marking`, a pad takes the
    /// marked piece instead of playing.
    enum Cutter: Equatable { case off, ready, marking }

    var isMarking: Bool { cutter == .marking }

    init(slots: [SampleSlotState], output: RackOutputState? = nil, cutter: Cutter? = nil) {
        self.slots = slots
        self.output = output
        self.cutter = cutter
    }

    /// Eight idle slots from their names — fixtures and snapshots.
    init(names: [String?], output: RackOutputState? = nil) {
        self.init(
            slots: names.enumerated().map { SampleSlotState(index: $0.offset, name: $0.element) },
            output: output)
    }

    static let empty = SampleShelfState(names: Array(repeating: nil, count: SampleBank.count))
}

/// Everything it does.
struct SampleShelfCallbacks {
    var onTrigger: (_ index: Int) -> Void = { _ in }
    var onStop: (_ index: Int) -> Void = { _ in }
    /// A file dropped onto slot `index` — from the library or Finder.
    /// Dropping onto a filled slot replaces it.
    var onDrop: (_ index: Int, _ url: URL) -> Void = { _, _ in }
    var onUnload: (_ index: Int) -> Void = { _ in }
    /// Tag slot `index` with Quick Scratch pad `pad` (0-based), or
    /// `nil` to clear the tag.
    var onQuickScratch: (_ index: Int, _ pad: Int?) -> Void = { _, _ in }
    /// Rename… on slot `index`: the host asks for the name.
    var onRename: (_ index: Int) -> Void = { _ in }
    /// The pill's right-click: pin the rack's output or let it follow
    /// the master again.
    var onOutput: (_ output: RackOutput) -> Void = { _ in }
    /// CUT A SAMPLE.
    var onCut: () -> Void = {}
}

// MARK: - The shelf

/// A drop target over a pad bank.
///
/// Its outline is the state: dashed while empty, because that is what a
/// drop zone looks like, and solid once it holds something. Neither
/// neighbour on either surface changes its own border, which is what
/// keeps this one identifiable.
struct SampleShelf: View {
    let state: SampleShelfState
    var callbacks = SampleShelfCallbacks()

    /// Row height. Two of these plus a gap is `prepSectionContent`, the
    /// height every Prep section ends on, and what the rack bar's own
    /// height is derived from.
    static let tileHeight: CGFloat = 42
    /// This shelf's tile height: `tileHeight` in Prep, the rack bar's
    /// shorter `DubLayout.rackPadHeight` in Performance.
    var padHeight: CGFloat = SampleShelf.tileHeight

    private var tint: Color {
        guard let output = state.output else { return DubColor.deckATint }
        return output.tintDeck.map(DubColor.deckTint) ?? DubColor.controlAccent
    }

    /// Map mode draws its own cap on every tile; the tile's steps aside.
    @Environment(\.dubMapping) private var mapping

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.sm) {
            heading

            LazyVGrid(
                columns: Array(
                    repeating: GridItem(.flexible(), spacing: DubSpacing.xs), count: 4),
                spacing: DubSpacing.xs
            ) {
                // 1-4 on top, 5-8 underneath — reading order. A pad
                // controller's bottom-up numbering was tried and read
                // wrong against the numbered empties on screen.
                ForEach(Self.slotOrder(count: state.slots.count), id: \.self) { index in
                    tile(state.slots[index])
                }
            }
        }
    }

    private var heading: some View {
        HStack(spacing: DubSpacing.sm) {
            SectionHeading(
                title: "SAMPLES", accent: tint,
                trailing: state.isMarking ? "THE PIECE GOES ON THE PAD YOU HIT" : nil,
                trailingAccent: tint)
            if state.cutter == .ready || state.cutter == .off {
                cutButton(enabled: state.cutter == .ready)
            }
            if let output = state.output {
                DubDeckPill(state: output, onSelect: callbacks.onOutput)
                    .help("Where samples sound — the master deck by default. "
                        + "Right-click to pin them to A, B or both.")
            }
        }
    }

    /// Within the heading's height, so the shelf stays level with the hot
    /// cues beside it.
    private func cutButton(enabled: Bool) -> some View {
        HStack(spacing: DubSpacing.xs) {
            Image(systemName: "scissors").font(.system(size: 9, weight: .semibold))
            Text("CUT A SAMPLE").font(DubFont.caps).tracking(DubFont.capsTracking)
        }
        .foregroundStyle(enabled ? DubColor.textPrimary : DubColor.textPlaceholder)
        .padding(.horizontal, DubSpacing.sm)
        .frame(height: 18)
        .background(DubColor.surface3.opacity(enabled ? 1 : 0.5))
        .clipShape(Capsule())
        .fixedSize()
        .contentShape(Capsule())
        .onPressDown(enabled: enabled) { callbacks.onCut() }
        .help(enabled
            ? "Mark a piece of this track and put it on a pad"
            : "Load a track to cut a sample from it")
        .frame(height: 14)
    }

    /// Slot indices in draw order: reading order, 1–4 over 5–8. A
    /// function rather than a range at the call site so the decision
    /// has one home and a test.
    static func slotOrder(count: Int) -> [Int] {
        Array(0..<count)
    }

    /// One slot: its key, the sample's shape, its name. Empty slots are
    /// dashed — the drop-zone convention — and keep their key, dimmed, or
    /// their number where no key is bound, as in the menus.
    ///
    /// A sounding slot lights in the deck's tint and a sweep crosses it
    /// left to right with the take, so the eye can see how much horn
    /// is left without listening for the end.
    @ViewBuilder
    private func tile(_ slot: SampleSlotState) -> some View {
        let isEmpty = slot.name == nil
        let lit = slot.playing && !isEmpty
        let takes = state.isMarking
        HStack(spacing: DubSpacing.sm) {
            tileCap(slot)
            if let name = slot.name {
                tileFace(slot, name: name, lit: lit)
            } else {
                Spacer(minLength: 0)
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: padHeight)
        .padding(.horizontal, DubSpacing.sm)
        // Sweep first so it sits between the fill and the label:
        // backgrounds stack outward, each behind the last.
        .background(alignment: .leading) {
            if lit {
                GeometryReader { geo in
                    Rectangle()
                        .fill(tint.opacity(0.28))
                        .frame(width: geo.size.width * slot.progress)
                }
            }
        }
        .background(isEmpty ? Color.clear : lit ? tint.opacity(0.24) : DubColor.surface3)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
                .strokeBorder(
                    lit || takes ? tint : slot.fault != nil ? DubColor.stateError.opacity(0.6) : DubColor.divider,
                    style: StrokeStyle(lineWidth: 1, dash: isEmpty ? [3, 3] : [])))
        .overlay(alignment: .topTrailing) {
            if let pad = slot.quickScratch, state.output == nil {
                Text("QS\(pad + 1)")
                    .font(.system(size: 8, weight: .semibold, design: .monospaced))
                    .foregroundStyle(lit ? DubColor.textPrimary : tint)
                    .padding(.horizontal, 3)
                    .padding(.vertical, 1)
                    .background(DubColor.surface0.opacity(0.7))
                    .clipShape(RoundedRectangle(cornerRadius: 3, style: .continuous))
                    .padding(3)
            }
        }
        .contentShape(Rectangle())
        .onPressDown(enabled: !isEmpty || takes) { callbacks.onTrigger(slot.index) }
        .onSecondaryClick {
            guard !isEmpty, !takes else { return .handled }
            if slot.playing {
                callbacks.onStop(slot.index)
                return .handled
            }
            return .menu(quietMenu(slot))
        }
        // Replacing is the same gesture as filling: dropping onto a
        // full slot overwrites it, so there is no "clear it first".
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first else { return false }
            callbacks.onDrop(slot.index, url)
            return true
        }
        .help(help(slot))
        .mappable(.sampler(slot.index))
    }

    @ViewBuilder
    private func tileCap(_ slot: SampleSlotState) -> some View {
        if let legend = slot.legend {
            DubKeycap(
                key: legend, size: .lead, fill: slot.name == nil ? .clear : nil,
                ink: slot.name == nil ? DubColor.textSecondary : DubColor.textPrimary)
                .opacity(mapping == nil ? 1 : 0)
        } else if slot.name == nil {
            Text("\(slot.index + 1)")
                .font(.system(size: 12, weight: .medium, design: .monospaced))
                .foregroundStyle(DubColor.textPlaceholder)
                .frame(width: DubKeycap.leadSide)
        }
    }

    /// The narrowest and widest a tile draws its sample's shape.
    private static let waveWidths: ClosedRange<CGFloat> = 32...140

    /// The shape is what tells two horn stabs apart at a glance, and the
    /// name is what says which: the name gets the width it needs first, and
    /// the shape grows into what is left — with the siren off the shelf has
    /// the whole bar.
    private func tileFace(_ slot: SampleSlotState, name: String, lit: Bool) -> some View {
        GeometryReader { geo in
            // Room for the QS tag in the corner, where it is drawn.
            let tag: CGFloat = slot.quickScratch != nil && state.output == nil ? 22 : 0
            let left = geo.size.width - tag - DubSpacing.sm
                - PadNameFit.measure(name, size: Self.nameSize)
            HStack(spacing: DubSpacing.sm) {
                if let fault = slot.fault {
                    // The badge where the shape would be: a missing file
                    // has no shape, and without the word the tile looked
                    // as if it were still loading.
                    SampleFaultBadge(fault: fault)
                } else if !slot.wave.isEmpty, geo.size.width > 90 {
                    SampleWave(bars: slot.wave, tint: lit ? DubColor.textPrimary : tint)
                        .frame(
                            width: min(max(left, Self.waveWidths.lowerBound), Self.waveWidths.upperBound),
                            height: 18)
                }
                PadName(
                    text: name,
                    ink: slot.fault != nil ? DubColor.textTertiary : DubColor.textPrimary,
                    oneLine: Self.nameSize, twoLines: PadNameFit.smallest)
            }
            .padding(.trailing, tag)
            .frame(height: geo.size.height)
        }
    }

    private static let nameSize: CGFloat = 13

    /// The stopped-state menu: which Quick Scratch pad this sample sits
    /// on, its name, and the way out. Flat rather than a submenu — a
    /// handful of lines, read once.
    private func quietMenu(_ slot: SampleSlotState) -> [SecondaryMenuItem] {
        var items = (0..<SampleBank.quickScratchCount).map { pad in
            SecondaryMenuItem("Quick Scratch \(pad + 1)", checked: slot.quickScratch == pad) {
                callbacks.onQuickScratch(slot.index, slot.quickScratch == pad ? nil : pad)
            }
        }
        items.append(.separator)
        items.append(SecondaryMenuItem("Rename…") { callbacks.onRename(slot.index) })
        items.append(SecondaryMenuItem("Unload") { callbacks.onUnload(slot.index) })
        return items
    }

    private func help(_ slot: SampleSlotState) -> String {
        if state.isMarking {
            return slot.name.map { "Put the piece here instead of \($0)" } ?? "Put the piece here"
        }
        guard let name = slot.name else {
            return "Slot \(slot.index + 1) — drag a track here from the library or Finder"
        }
        if let fault = slot.fault {
            return "\(name) — \(fault.sentence) Right-click to rename or unload."
        }
        let tag = slot.quickScratch.map { " · Quick Scratch \($0 + 1)" } ?? ""
        return slot.playing
            ? "\(name) — click to start over, right-click to stop"
            : "\(name)\(tag) — click to play, right-click for Quick Scratch / rename / "
                + "unload, drop another to replace"
    }
}

/// MISSING / UNREADABLE, in the error red, small enough to sit in a
/// pad beside the name it qualifies. Shared by the SAMPLES tiles and the
/// Quick Scratch pads so the same fault reads the same in both.
struct SampleFaultBadge: View {
    let fault: SampleFault
    var size: CGFloat = 8

    var body: some View {
        Text(fault.badge)
            .font(.system(size: size, weight: .bold, design: .monospaced))
            .foregroundStyle(DubColor.stateError)
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, 3)
            .padding(.vertical, 1)
            .overlay(
                RoundedRectangle(cornerRadius: 3, style: .continuous)
                    .strokeBorder(DubColor.stateError.opacity(0.7), lineWidth: 1))
    }
}


/// A sample's shape on its pad: one bar per slice, mirrored about the
/// middle like the waveform it is cut from. Nothing drawn until the
/// engine has read the sample.
struct SampleWave: View {
    let bars: [Float]
    var tint: Color

    var body: some View {
        Canvas { ctx, size in
            guard !bars.isEmpty else { return }
            let step = size.width / CGFloat(bars.count)
            for (i, a) in bars.enumerated() {
                let h = max(1.5, CGFloat(min(max(a, 0), 1)) * size.height)
                let rect = CGRect(
                    x: CGFloat(i) * step, y: (size.height - h) / 2,
                    width: max(1, step - 0.8), height: h)
                ctx.fill(Path(rect), with: .color(tint))
            }
        }
        .accessibilityHidden(true)
    }
}
