//
//  PhaseMeter.swift
//  Dub
//
//  The beatmatch aid, round 4 (2026-09-16): Traktor's phase meter, here
//  one beat long, standing in the gutter between the two running waveforms.
//
//  It replaces Stillpoint — three rounds of a cleverer instrument (role
//  inference, a workflow FSM, honesty gates, a pitch coach) that Daniel
//  called, in the end, worse than the standard. The standard is one
//  bar: half a beat ahead, half a beat behind. It does not care about
//  tempo. Tempo is matched by the numbers in the deck headers and by
//  the two strips scrolling at the same speed; the meter is for the
//  last few milliseconds, and for seeing which way to push.
//
//  **One mark per deck, each on its own side** (Daniel, 2026-12-28: "I
//  can never really judge if I need to speed up the record or slow it
//  down"). There was one mark, the deck's that was not the master, and
//  the master is the deck started last: bring a record in and the mark
//  was the *old* record's, wrong way round for the hand on the new one.
//  Now the left mark is the left record against the right one and the
//  right mark the right record against the left, so they stand like a
//  seesaw and no master comes into it. As in Traktor, where each deck
//  has its own.
//
//  Vertical, because the strips are: the centre line is collinear with
//  the strips' playheads (25 % from the top, PRD §9.1), and the meter
//  spans one beat of the gutter's height centred on it. **Late = above
//  the line, early = below**: push the record and its mark comes down
//  onto the line, hold it back and it goes up. That is against the
//  strips, which scroll up. It ran with them from 2026-12-23, when one
//  mark stood for the other deck; with a mark per deck Daniel tried it
//  and wanted it this way round (2026-12-28). Past half a beat both wrap
//  to the other end, as a phase does.
//
//  The maths is a pure function of both decks' grids and playheads, so
//  the whole thing is unit-testable; the canvas is a pure function of
//  one frame, so it snapshot-tests.
//

import AppKit
import DubCore
import SwiftUI

// MARK: - Model

/// One deck's contribution, sampled together with the other's.
struct PhaseMeterInputs: Equatable {
    var hasTrack = false
    var isPlaying = false
    /// The grid's BPM, in track time.
    var bpm: Double?
    /// The grid's first beat, in track seconds.
    var gridAnchorSecs: Double?
    /// The platter's pitch, so a beat's length in the room is known.
    var pitchPercent: Double?
    var playheadSecs: Double = 0
    /// Every beat of the grid, in track seconds: the lines the strip
    /// draws. The phase is read off these whenever they are known, so
    /// the marker and the lines cannot disagree. Two things did, read off
    /// `bpm` and `gridAnchorSecs` instead: a grid that follows the band
    /// (its beats are not evenly spaced, and the marker wandered with
    /// the band's drift — Daniel, 2026-11-19), and any grid moved after
    /// load, since the model takes the anchor once (the 1 set again, a
    /// tempo tapped: lines side by side, marker off the playhead line —
    /// Daniel, 2026-12-06). `nil` until the grid has been fetched.
    var gridBeats: [Double]?

    /// Whether the deck has a grid to take a phase from.
    var hasGrid: Bool {
        guard hasTrack else { return false }
        if let beats = gridBeats, beats.count >= 2 { return true }
        return (bpm ?? 0) > 0 && gridAnchorSecs != nil
    }

    /// The beat the playhead is in: where it starts and how long it
    /// lasts, in track seconds. Before the grid's first beat and after
    /// its last, the grid carried on at its average spacing — what the
    /// strip draws there (`WaveformRenderer.forEachExtendedBeat`).
    var beatUnderPlayhead: (start: Double, length: Double)? {
        guard hasGrid else { return nil }
        if let beats = gridBeats, beats.count >= 2 {
            let first = beats[0]
            let last = beats[beats.count - 1]
            if playheadSecs < first || playheadSecs >= last {
                let spacing = (last - first) / Double(beats.count - 1)
                guard spacing > 0 else { return nil }
                let edge = playheadSecs < first ? first : last
                let whole = ((playheadSecs - edge) / spacing).rounded(.down)
                return (edge + whole * spacing, spacing)
            }
            // First beat after the playhead, by bisection.
            var (low, high) = (0, beats.count)
            while low < high {
                let middle = (low + high) / 2
                if beats[middle] <= playheadSecs { low = middle + 1 } else { high = middle }
            }
            let i = min(max(low - 1, 0), beats.count - 2)
            let length = beats[i + 1] - beats[i]
            guard length > 0 else { return nil }
            return (beats[i], length)
        }
        guard let bpm, let anchor = gridAnchorSecs else { return nil }
        let length = 60 / bpm
        return (anchor + ((playheadSecs - anchor) / length).rounded(.down) * length, length)
    }

    /// Where the playhead sits inside its beat, 0 ≤ φ < 1 — from the
    /// grid, in track time, so the platter's pitch does not enter.
    var beatPhase: Double? {
        guard let beat = beatUnderPlayhead else { return nil }
        let phase = (playheadSecs - beat.start) / beat.length
        return phase - phase.rounded(.down)
    }

    /// A beat's length in the room, in ms — the grid's beat under the
    /// playhead at the platter's pitch.
    var beatMs: Double? {
        guard let beat = beatUnderPlayhead else { return nil }
        let rate = 1 + (pitchPercent ?? 0) / 100
        guard rate > 0.05 else { return nil }
        return beat.length * 1_000 / rate
    }
}

/// Everything the canvas draws.
struct PhaseMeterFrame: Equatable {
    /// Deck B's beat against deck A's, in beats, −0.5 … 0.5. Negative =
    /// B late, and A early by as much. `nil` when either deck has no grid.
    var phaseBeats: Double?
    /// The same, in the room's milliseconds.
    var phaseMs: Double?
    /// Both records turning. A stopped deck's beat is nowhere in
    /// particular, so the marks are faint until there are two to match.
    var bothPlaying = false
    /// Both playing and inside the lock window.
    var locked = false

    /// How early a deck is against the other one, in beats; late is
    /// negative. The two decks' are always each other's opposite.
    func ownPhase(_ side: DeckSide) -> Double? {
        phaseBeats.map { side == .a ? -$0 : $0 }
    }
}

enum PhaseMeter {
    /// Inside this the marks go green: a beat placed within the
    /// tolerance a room stops hearing as two.
    static let lockWindowMs = 15.0

    /// Compare the two decks' beats.
    static func frame(a: PhaseMeterInputs, b: PhaseMeterInputs) -> PhaseMeterFrame {
        var out = PhaseMeterFrame(bothPlaying: a.isPlaying && b.isPlaying)
        guard let pa = a.beatPhase, let pb = b.beatPhase, let msA = a.beatMs, let msB = b.beatMs
        else { return out }
        // Wrap the difference into (−0.5, 0.5]: past half a beat, the
        // nearer beat is the other one.
        var phi = pb - pa
        phi -= (phi + 0.5).rounded(.down)
        if phi <= -0.5 { phi += 1 }
        out.phaseBeats = phi
        // The longer beat of the two, so green never claims more than
        // is there while the tempos still differ.
        out.phaseMs = phi * max(msA, msB)
        out.locked = out.bothPlaying && abs(phi * max(msA, msB)) <= lockWindowMs
        return out
    }
}

// MARK: - Driver

/// The gutter drawn once, the two marks moved on layers.
///
/// This was the whole canvas in a 60 Hz `TimelineView`: every frame
/// SwiftUI re-rendered the full-height gutter (≈ 72 × 2 400 px on the
/// rig's Retina panel) into a fresh RenderBox surface, and with the
/// window's layout churn gone that became the main thread's biggest
/// cost — 57 % of it asleep in `wait_for_allocations`, the strips
/// short of drawables behind it. The track, ticks and line never move;
/// only the marks do, and a layer's position is a
/// property the compositor applies without drawing anything.
///
/// `model` is not observed: nothing here is rebuilt by a publish. The
/// marks read both decks on their own clock.
struct PhaseMeterView: View {
    let model: WaveformAppModel
    @State private var grids = PhaseMeterGrids()

    var body: some View {
        ZStack {
            PhaseMeterCanvas(frame: PhaseMeterFrame())
                .accessibilityHidden(true)
            PhaseMeterMarks(read: { [model, grids] in PhaseMeterView.frame(model, grids) })
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(DubColor.surface0)
    }

    @MainActor
    static func frame(_ model: WaveformAppModel, _ grids: PhaseMeterGrids) -> PhaseMeterFrame {
        PhaseMeter.frame(
            a: inputs(model, model.deckA, idx: 0, grids),
            b: inputs(model, model.deckB, idx: 1, grids))
    }

    @MainActor
    private static func inputs(
        _ model: WaveformAppModel, _ deck: DeckState, idx: UInt64, _ grids: PhaseMeterGrids
    ) -> PhaseMeterInputs {
        var i = PhaseMeterInputs()
        i.hasTrack = deck.hasTrack
        i.isPlaying = deck.isPlaying
        i.bpm = deck.bpm
        i.gridAnchorSecs = deck.gridAnchorSecs
        i.gridBeats = deck.hasTrack ? grids.beats(model.engine, idx: idx) : nil
        // The engine's, not the model's: the model holds pitch to the
        // readout's 0.1 % steps, and the meter integrates the rate.
        i.pitchPercent = deck.isPlaying
            ? model.engine.deckTelemetry(deckIdx: idx).pitchPercent : nil
        i.playheadSecs = model.engine.positionSnapshot(deckIdx: idx).playheadSecsUnclamped
        return i
    }
}

/// The beats of each deck's grid, fetched once per grid: the marker asks
/// every frame, the two generation counters it checks are atomics, and
/// the grid itself crosses the FFI — taking the engine lock and copying
/// every beat — only when one of them has moved. A track still being
/// analysed has no grid yet; the strip's renderer does not trust a
/// counter to say when it gets one and asks again, and so does this,
/// once a second while the answer is empty.
@MainActor
final class PhaseMeterGrids {
    private struct Held {
        var peaks: UInt64
        var grid: UInt64
        var beats: [Double]?
        var asked: TimeInterval
    }

    private var held: [UInt64: Held] = [:]

    func beats(_ engine: DubEngine, idx: UInt64) -> [Double]? {
        let peaks = engine.peaksGeneration(deckIdx: idx)
        let grid = engine.beatGridGeneration(deckIdx: idx)
        let now = ProcessInfo.processInfo.systemUptime
        if let known = held[idx], known.peaks == peaks, known.grid == grid,
           known.beats != nil || now - known.asked < 1
        {
            return known.beats
        }
        let fetched = engine.beatGrid(deckIdx: idx)
        let beats = fetched.confidence > 0 && fetched.beats.count >= 2 ? fetched.beats : nil
        held[idx] = Held(peaks: peaks, grid: grid, beats: beats, asked: now)
        return beats
    }
}

// MARK: - Canvas

/// The meter: a narrow track one beat tall on the playhead line, a mark
/// for each deck on its own side of it. Pure — a function of the frame
/// and the size.
struct PhaseMeterCanvas: View {
    let frame: PhaseMeterFrame

    /// The playheads' line, PRD §9.1.
    static let lineFraction: CGFloat = 0.25
    /// One beat, in points, at full height; shrinks on a short gutter so
    /// the half-beat above the line stays on screen.
    static let beatHeight: CGFloat = 160
    static let trackWidth: CGFloat = 10
    /// One deck's mark, and the slit between the two: together on the
    /// line they read as one bar across the track.
    static let markWidth: CGFloat = 13
    static let markHeight: CGFloat = 5
    static let markGap: CGFloat = 2
    /// The marks while fewer than two records turn.
    static let restingOpacity: CGFloat = 0.35

    /// Where everything sits in a gutter of `size` — shared with the
    /// live marks' layers, so they land on the track drawn here.
    struct Geometry {
        let lineY: CGFloat
        let beat: CGFloat
        let cx: CGFloat
        let track: CGRect

        /// A deck's mark, for the phase of B against A: late is above the
        /// line, and a push brings it down.
        func markRect(_ side: DeckSide, phi: Double) -> CGRect {
            let own = side == .a ? -phi : phi
            let y = lineY + CGFloat(own) * beat
            let x = side == .a
                ? cx - PhaseMeterCanvas.markGap / 2 - PhaseMeterCanvas.markWidth
                : cx + PhaseMeterCanvas.markGap / 2
            return CGRect(
                x: x, y: y - PhaseMeterCanvas.markHeight / 2,
                width: PhaseMeterCanvas.markWidth, height: PhaseMeterCanvas.markHeight)
        }
    }

    static func geometry(_ size: CGSize) -> Geometry {
        let lineY = size.height * lineFraction
        let beat = min(beatHeight, size.height * lineFraction * 1.8)
        let cx = size.width / 2
        return Geometry(
            lineY: lineY, beat: beat, cx: cx,
            track: CGRect(x: cx - trackWidth / 2, y: lineY - beat / 2, width: trackWidth, height: beat))
    }

    static func tint(_ frame: PhaseMeterFrame, _ side: DeckSide) -> Color {
        frame.locked
            ? DubColor.stateLocked
            : (side == .a ? DubColor.deckATint : DubColor.deckBTint)
    }

    var body: some View {
        Canvas { ctx, size in
            let g = Self.geometry(size)
            let lineY = g.lineY
            let beat = g.beat
            let track = g.track

            // The track: a recessed well, quarter-beat ticks either side.
            let well = Path(roundedRect: track, cornerRadius: Self.trackWidth / 2)
            ctx.fill(well, with: .color(DubColor.surface2))
            ctx.stroke(well, with: .color(DubColor.divider), lineWidth: 1)
            for q in [-0.25, 0.25] {
                let y = lineY + CGFloat(q) * beat
                var tick = Path()
                tick.move(to: CGPoint(x: track.minX - 4, y: y))
                tick.addLine(to: CGPoint(x: track.minX, y: y))
                tick.move(to: CGPoint(x: track.maxX, y: y))
                tick.addLine(to: CGPoint(x: track.maxX + 4, y: y))
                ctx.stroke(tick, with: .color(DubColor.divider), lineWidth: 1)
            }

            // The line: across the whole gutter, so it reads as the same
            // line the two strips draw their playheads on.
            var line = Path()
            line.move(to: CGPoint(x: 0, y: lineY))
            line.addLine(to: CGPoint(x: size.width, y: lineY))
            ctx.stroke(line, with: .color(DubColor.playheadAccent.opacity(0.35)), lineWidth: 1)
            var onTrack = Path()
            onTrack.move(to: CGPoint(x: track.minX - 6, y: lineY))
            onTrack.addLine(to: CGPoint(x: track.maxX + 6, y: lineY))
            ctx.stroke(onTrack, with: .color(DubColor.playheadAccent), lineWidth: 1)

            guard let phi = frame.phaseBeats else { return }
            // At half a beat each mark is at an end of the track and the
            // next frame puts it at the other — the wrap a phase has.
            ctx.opacity = frame.bothPlaying ? 1 : Self.restingOpacity
            for side in [DeckSide.a, .b] {
                let mark = Path(
                    roundedRect: g.markRect(side, phi: phi), cornerRadius: Self.markHeight / 2)
                ctx.fill(mark, with: .color(Self.tint(frame, side)))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement()
        .accessibilityLabel(Self.accessibilityText(frame))
    }

    /// Named after the record to push, as the marks are read.
    static func accessibilityText(_ frame: PhaseMeterFrame) -> String {
        guard let ms = frame.phaseMs else { return "Phase meter, no grid" }
        if frame.locked { return "Decks in phase" }
        return String(format: "Deck %@ late by %.0f milliseconds", ms < 0 ? "B" : "A", abs(ms))
    }
}

// MARK: - Live marks

/// The two marks on Core Animation layers, read at 60 Hz. A tick that
/// changes nothing commits nothing; one that does moves two layers — no
/// SwiftUI update, no RenderBox surface, no layout.
struct PhaseMeterMarks: NSViewRepresentable {
    let read: () -> PhaseMeterFrame

    func makeNSView(context: Context) -> PhaseMeterMarksView {
        let v = PhaseMeterMarksView()
        v.read = read
        return v
    }

    func updateNSView(_ v: PhaseMeterMarksView, context: Context) {
        v.read = read
    }
}

final class PhaseMeterMarksView: NSView {
    var read: () -> PhaseMeterFrame = { PhaseMeterFrame() }

    private static let interval: TimeInterval = 1.0 / 60.0

    private let marks: [(side: DeckSide, layer: CALayer)] = [(.a, CALayer()), (.b, CALayer())]
    private var shown: PhaseMeterFrame?
    private var shownSize: CGSize = .zero
    private var timer: Timer?

    override var isFlipped: Bool { true }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        for (_, mark) in marks {
            mark.actions = [
                "position": NSNull(), "bounds": NSNull(), "hidden": NSNull(),
                "backgroundColor": NSNull(), "opacity": NSNull(),
            ]
            mark.cornerRadius = PhaseMeterCanvas.markHeight / 2
            mark.isHidden = true
            layer?.addSublayer(mark)
        }
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
        setAccessibilityLabel(PhaseMeterCanvas.accessibilityText(PhaseMeterFrame()))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unused") }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        timer?.invalidate()
        timer = nil
        guard window != nil else { return }
        let t = Timer(timeInterval: Self.interval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
        RunLoop.main.add(t, forMode: .common)
        timer = t
        refresh()
    }

    override func layout() {
        super.layout()
        shown = nil
        refresh()
    }

    func refresh() {
        let frame = read()
        let size = bounds.size
        guard frame != shown || size != shownSize else { return }
        shown = frame
        shownSize = size
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        setAccessibilityLabel(PhaseMeterCanvas.accessibilityText(frame))
        guard let phi = frame.phaseBeats, size.width > 0, size.height > 0 else {
            marks.forEach { $0.layer.isHidden = true }
            return
        }
        let g = PhaseMeterCanvas.geometry(size)
        for (side, mark) in marks {
            mark.frame = g.markRect(side, phi: phi)
            mark.backgroundColor = NSColor(PhaseMeterCanvas.tint(frame, side)).cgColor
            mark.opacity = frame.bothPlaying ? 1 : Float(PhaseMeterCanvas.restingOpacity)
            mark.isHidden = false
        }
    }
}
