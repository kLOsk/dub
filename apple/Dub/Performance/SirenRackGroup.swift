//
//  SirenRackGroup.swift
//  Dub
//
//  The siren block of the global rack bar: five tone keys, a snare and a
//  laser, the tail the DUB knob has set, and the knob.
//
//  The tones are the sound-system box's (the NJD SE-1, the Benidub, the
//  Rigsmith NS1): they sound while the key is down, and let go, the echo
//  carries them. The knob is the only modifier there is — one turn takes the
//  siren deeper and slower and the echo longer, louder and darker, so every
//  stop on it is a good one (Daniel, 2026-12-22). No pitch switch, no rate
//  switch, no echo panel.
//
//  The faces are flat (canvas *Dub Siren Rack*, direction B, 2026-11-14):
//  what tells the keys apart is each one's own shape, drawn as the pitch
//  moves. The snare and the laser stand apart in a column of half-height
//  keys, because they behave apart: a tap plays the whole shot.
//
//  One rack, with the deck it fires on named on its face: a single
//  siren, and `KeyEventMonitorHost` dispatches `.sirenPreset` to the
//  rack's output once map mode binds it — so a cap drawn here is a cap
//  that fires, or nothing.
//

import DubCore
import SwiftUI

/// Keyboard legends for the siren's keys, in order — empty until map
/// mode binds them; the caps then print whatever the DJ picked. Read at
/// draw time (a global `let` froze the launch-time map) and carried on
/// `SirenRackState.legends` so a rebind re-renders the box. One row
/// because there is one keymap — the handler resolves the deck at press
/// time, not the key.
var sirenPresetKeys: [String] {
    DubKeymap.legends({ .sirenPreset($0) }, count: Int(sirenPresetCount()))
}

/// The siren block: keys over a tail row, the DUB dial beside them, under
/// the bar's shared heading.
struct SirenRackGroup: View {
    let state: SirenRackState
    var onPress: (_ index: Int) -> Void = { _ in }
    var onLetGo: (_ index: Int) -> Void = { _ in }
    var onDubMacro: (_ value: Double) -> Void = { _ in }
    var onOutput: ((_ output: RackOutput) -> Void)?

    private static let padGap: CGFloat = 6
    /// Between the tones and the shots: wide enough to read as two groups.
    private static let groupGap: CGFloat = 12
    private static let dialGap: CGFloat = 14
    private static let tailHeight: CGFloat = 14
    private static let rowGap: CGFloat = 8
    private static let padsHeight: CGFloat = DubLayout.sirenPlateHeight - tailHeight - rowGap

    private static let keysWidth: CGFloat =
        DubLayout.sirenKeyWidth * 5 + padGap * 4 + groupGap + DubLayout.sirenShotWidth

    /// The block's width, summed from its parts. Pinned, because the
    /// heading's rule is flexible and would otherwise make the block's
    /// ideal width unbounded — the bar then hands the siren every spare
    /// point and squeezes the shelf to its floor.
    static let width: CGFloat = keysWidth + dialGap + DubLayout.sirenKnobCellWidth

    /// What the knob has set — the same curve the engine applies, so the
    /// readout and the sound cannot disagree.
    private var dub: SirenDubControls {
        sirenDubMacroControls(macroValue: Float(state.dubMacro))
    }

    private var lastShotName: String? {
        state.lastShot.flatMap { state.presetNames.indices.contains($0) ? state.presetNames[$0] : nil }
    }

    private func keys(held: Bool) -> [Int] {
        state.presetNames.indices.filter { sirenPresetIsHeld(presetId: UInt32($0)) == held }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.sm) {
            header
            HStack(spacing: Self.dialGap) {
                VStack(alignment: .leading, spacing: Self.rowGap) {
                    HStack(spacing: Self.groupGap) {
                        HStack(spacing: Self.padGap) {
                            ForEach(keys(held: true), id: \.self) { index in
                                key(index: index, compact: false)
                                    .frame(width: DubLayout.sirenKeyWidth)
                            }
                        }
                        VStack(spacing: DubSpacing.xs) {
                            ForEach(keys(held: false), id: \.self) { index in
                                key(index: index, compact: true)
                            }
                        }
                        .frame(width: DubLayout.sirenShotWidth)
                    }
                    .frame(height: Self.padsHeight)
                    SirenTail(
                        on: state.dubMacro > 0, delayMs: Double(dub.delayMs),
                        beats: state.echoBeats,
                        feedback: Double(dub.feedback), amount: Double(state.dubMacro))
                        .frame(width: Self.keysWidth, height: Self.tailHeight)
                }
                dial
            }
            .frame(height: DubLayout.sirenPlateHeight)
        }
        .frame(width: Self.width, alignment: .leading)
    }

    /// The same heading the shelf and the deck sections use — title,
    /// rule, state — so the bar's two blocks read as one family. The
    /// trailing names the key while it sounds rather than saying ON.
    private var header: some View {
        HStack(spacing: DubSpacing.sm) {
            SectionHeading(
                title: "DUB SIREN", accent: DubColor.siren,
                trailing: state.sounding ? "● \((lastShotName ?? "ON").uppercased())" : "○ OFF",
                trailingAccent: state.sounding ? DubColor.siren : DubColor.textPlaceholder)
            DubDeckPill(state: state.output, onSelect: onOutput)
                .help("Where the siren fires — the master deck by default. "
                    + "Right-click to pin it to A, B or both.")
        }
    }

    @ViewBuilder
    private func key(index: Int, compact: Bool) -> some View {
        let name = state.presetNames[index]
        let legend = index < state.legends.count ? state.legends[index] : ""
        let what = switch index {
        case SirenGlyph.snare: "Hit the \(name); choose which snare in Preferences ▸ FX"
        case SirenGlyph.laser: "Fire the \(name); hold and it keeps firing"
        default: "Hold for \(name); let go and the echo carries it"
        }
        SirenPad(
            title: name, legend: legend, shot: index, compact: compact,
            down: state.sounding && state.lastShot == index)
            .onPressHold(onDown: { onPress(index) }, onUp: { onLetGo(index) })
            .help(legend.isEmpty ? what : "\(what) (\(legend))")
            .mappable(.sirenPreset(index))
    }

    /// The DUB dial. What it has set is on the tail row beside it.
    private var dial: some View {
        SirenDubDial(value: state.dubMacro, onChange: onDubMacro)
            .help(state.dubMacro > 0
                ? "DUB — one knob for the whole siren: turned up it plays deeper and slower, "
                    + "and its echo gets longer, louder and darker. Double-click for DRY."
                : "DUB — DRY: the siren with no echo. Turn it up to take it deeper and slower "
                    + "and bring in its echo. Double-click for DRY.")
            .frame(width: DubLayout.sirenKnobCellWidth)
    }
}

/// One key: its shape, its name, and the keyboard key that plays it in the
/// corner. Lit in the siren's red while it sounds. `compact` is a shot's
/// half-height key, one line.
struct SirenPad: View {
    let title: String
    /// The bound key, or `""` — the corner is then left blank rather
    /// than promising a key that does nothing.
    var legend: String = ""
    /// Which key of the bank, for the glyph.
    let shot: Int
    var compact: Bool = false
    var down: Bool = false

    private var glyph: some View {
        SirenGlyph(shot: shot)
            .stroke(
                down ? DubColor.siren : DubColor.textSecondary,
                style: StrokeStyle(lineWidth: 1.2, lineCap: .round, lineJoin: .round))
    }

    private var name: some View {
        Text(title.uppercased())
            .font(.system(size: 9, weight: .bold))
            .tracking(0.6)
            .lineLimit(1)
            .minimumScaleFactor(0.8)
            .foregroundStyle(down ? DubColor.textPrimary : DubColor.textSecondary)
    }

    @ViewBuilder
    private var cap: some View {
        if !legend.isEmpty {
            Text(legend)
                .font(.system(size: 8, weight: .bold, design: .monospaced))
                .foregroundStyle(DubColor.textTertiary)
        }
    }

    var body: some View {
        ZStack(alignment: .topTrailing) {
            RoundedRectangle(cornerRadius: 4, style: .continuous)
                .fill(down ? DubColor.siren.opacity(0.18) : DubColor.surface3)
            RoundedRectangle(cornerRadius: 4, style: .continuous)
                .stroke(down ? DubColor.siren : DubColor.divider, lineWidth: 1)
            if compact {
                HStack(spacing: 5) {
                    glyph.frame(width: 16, height: 10)
                    name
                    Spacer(minLength: 0)
                    cap
                }
                .padding(.horizontal, 6)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                VStack(spacing: 5) {
                    glyph.frame(width: 26, height: 16)
                    name
                }
                .padding(.horizontal, 3)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                cap
                    .padding(.top, 3)
                    .padding(.trailing, 5)
            }
        }
        .contentShape(Rectangle())
        .accessibilityElement()
        .accessibilityLabel(title)
        .accessibilityAddTraits(.isButton)
    }
}

/// A key's shape, drawn in a 32 × 20 box and scaled to the frame. A tone is
/// its pitch over two sweeps — Fall drops from the top, Wail rises quicker
/// than it falls, Rise climbs and drops, Two-Tone steps, Pulse is one note
/// chopped — and a shot its own wave: the snare's crack and rattle, the
/// laser's zap.
struct SirenGlyph: Shape {
    let shot: Int

    /// The shots' places in the bank.
    static let snare = 5
    static let laser = 6

    private typealias Line = [(CGFloat, CGFloat)]

    /// A capacitor's curve from `a` to `b`, the way the box's pitch moves.
    private static func glide(_ a: (CGFloat, CGFloat), _ b: (CGFloat, CGFloat)) -> Line {
        let whole = 1 - exp(-2.2)
        return (0...12).map { i in
            let t = CGFloat(i) / 12
            return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * (1 - exp(-2.2 * t)) / whole)
        }
    }

    private static let fall: Line = glide((1, 3), (16, 17)) + glide((16, 3), (31, 17))
    private static let wail: Line =
        glide((1, 17), (7, 3)) + glide((7, 3), (16, 17)) + glide((16, 17), (22, 3)) + glide((22, 3), (31, 17))
    private static let rise: Line = glide((1, 17), (16, 3)) + glide((16, 17), (31, 3))
    private static let twoTone: Line = [
        (1, 5), (8, 5), (8, 15), (16, 15), (16, 5), (24, 5), (24, 15), (31, 15),
    ]
    private static let crack: Line = [
        (1, 10), (5, 10), (6.5, 1), (8.5, 19), (10.5, 3), (12.5, 16.5), (14.5, 5), (16.5, 14),
        (18.5, 7), (20.5, 12.5), (22.5, 8.5), (24.5, 11), (27, 10), (31, 10),
    ]
    private static let zap: Line = [
        (1, 10), (2, 3), (3, 17), (4, 3), (5, 17), (6.5, 3), (8, 17), (10, 3),
        (12, 17), (14.5, 3), (17, 17), (20, 3), (23, 17), (27, 3), (31, 17),
    ]

    private var lines: [Line] {
        switch shot {
        case 0: return [Self.fall]
        case 1: return [Self.wail]
        case 2: return [Self.rise]
        case 3: return [Self.twoTone]
        case 4: return [[(1, 10), (7, 10)], [(13, 10), (19, 10)], [(25, 10), (31, 10)]]
        case Self.snare: return [Self.crack]
        default: return [Self.zap]
        }
    }

    func path(in rect: CGRect) -> Path {
        let (sx, sy) = (rect.width / 32, rect.height / 20)
        var path = Path()
        for line in lines {
            for (i, p) in line.enumerated() {
                let at = CGPoint(x: rect.minX + p.0 * sx, y: rect.minY + p.1 * sy)
                if i == 0 { path.move(to: at) } else { path.addLine(to: at) }
            }
        }
        return path
    }
}

/// The echo the DUB knob has set, as its repeats: one segment each, as
/// loud as that repeat is against the shot, with the time between them —
/// in beats while the echo keeps to one — and the feedback in figures. `DRY` with every segment dark when the
/// knob is at zero.
struct SirenTail: View {
    let on: Bool
    let delayMs: Double
    /// The echo's length on the deck's beat; 0 = `delayMs` as it stands.
    var beats: Double = 0
    /// 0…1, the level each repeat keeps of the one before.
    let feedback: Double
    /// The DUB knob, 0…1.
    let amount: Double

    private static let repeats = 12
    private static let dark = 0.08
    /// The last lit segment of a full row, against the first.
    private static let tailEnd = 0.35

    /// How lit segment `i` is: segment 0 is the shot, the other eleven
    /// fill in step with the knob — a twentieth of the knob is the same
    /// stretch of row anywhere on it — and fade along the row the way a
    /// tail does. The partly reached segment lights in part.
    ///
    /// Linear in the knob, on the DJ's call (rig, 2026-11-15). Two
    /// readings of the echo itself came first: by repeat amplitude (half
    /// the knob drew one segment), then by each repeat's dB against the
    /// shot (still about 2 → 5 → 9 → 11 repeats at 10 / 50 / 75 / 100 %,
    /// because the tail itself grows fastest at the top). The row says
    /// how much DUB is dialled in; the figures beside it say what that
    /// sets.
    static func level(repeat i: Int, on: Bool, amount: Double) -> Double {
        guard on else { return dark }
        if i == 0 { return 1 }
        let span = Double(repeats - 1)
        let reach = min(max(amount, 0), 1) * span
        let fill = min(max(reach - Double(i - 1), 0), 1)
        guard fill > 0 else { return dark }
        let fade = 1 - (1 - tailEnd) * Double(i - 1) / (span - 1)
        return dark + (fade - dark) * fill
    }

    /// The time between repeats: `¾ beat`, or `640 ms` with no beat.
    static func time(delayMs: Double, beats: Double) -> String {
        guard beats > 0 else { return "\(Int(delayMs.rounded())) ms" }
        let whole = Int(beats)
        let part = [0.25: "¼", 0.5: "½", 0.75: "¾"][beats - Double(whole)] ?? ""
        return "\(whole > 0 ? "\(whole)" : "")\(part) \(beats > 1 ? "beats" : "beat")"
    }

    private var figures: String {
        "\(Self.time(delayMs: delayMs, beats: beats)) · \(Int((feedback * 100).rounded())) %"
    }

    var body: some View {
        HStack(spacing: DubSpacing.sm) {
            Text("TAIL")
                .font(.system(size: 9, weight: .bold))
                .tracking(0.8)
                .foregroundStyle(DubColor.textTertiary)
            HStack(spacing: 2) {
                ForEach(0..<Self.repeats, id: \.self) { i in
                    RoundedRectangle(cornerRadius: 1, style: .continuous)
                        .fill(DubColor.siren)
                        .opacity(Self.level(repeat: i, on: on, amount: amount))
                        .frame(height: 5)
                }
            }
            Text(on ? figures : "DRY")
                .font(.system(size: 10, weight: .medium, design: .monospaced))
                .foregroundStyle(on ? DubColor.textSecondary : DubColor.textPlaceholder)
                .frame(width: 96, alignment: .trailing)
        }
        .accessibilityElement()
        .accessibilityLabel("Echo tail")
        .accessibilityValue(
            on ? "\(Self.time(delayMs: delayMs, beats: beats)), \(Int((feedback * 100).rounded())) percent feedback"
                : "dry")
    }
}

/// The DUB dial: a flat arc that fills as it turns, an index line, and
/// the value in words underneath. Drag vertically to turn (150 pt for
/// the whole arc, as `DubKnob`), double-click for DRY.
struct SirenDubDial: View {
    /// 0…1.
    let value: Double
    var onChange: (_ value: Double) -> Void = { _ in }

    private static let travel: CGFloat = 150
    private static let size: CGFloat = 46

    @State private var dragOrigin: Double?

    private var clamped: Double { min(max(value, 0), 1) }

    /// The arc, the body and the index line. A plain function with its
    /// types written out: inside the `Canvas` closure the universal
    /// Release build gave up type-checking it.
    private static func draw(in ctx: inout GraphicsContext, size: CGSize, value: Double) {
        let c = CGPoint(x: size.width / 2, y: size.height / 2)
        let r: CGFloat = min(size.width, size.height) / 2 - 3
        let start: Angle = .degrees(135)
        let full: Path = arc(center: c, radius: r, from: start, fraction: 1)
        let stroke = StrokeStyle(lineWidth: 3.5, lineCap: .round)
        ctx.stroke(full, with: .color(DubColor.divider), style: stroke)
        if value > 0 {
            let lit: Path = arc(center: c, radius: r, from: start, fraction: value)
            ctx.stroke(lit, with: .color(DubColor.siren), style: stroke)
        }
        let inner: CGFloat = r - 5.5
        let body = Path(ellipseIn: CGRect(x: c.x - inner, y: c.y - inner, width: inner * 2, height: inner * 2))
        ctx.fill(body, with: .color(DubColor.surface3))
        ctx.stroke(body, with: .color(DubColor.plateEdge), lineWidth: 1)
        let a = CGFloat((start + .degrees(270 * value)).radians)
        let reach: CGFloat = r - 8
        var index = Path()
        index.move(to: CGPoint(x: c.x + cos(a) * 5, y: c.y + sin(a) * 5))
        index.addLine(to: CGPoint(x: c.x + cos(a) * reach, y: c.y + sin(a) * reach))
        ctx.stroke(index, with: .color(DubColor.textPrimary), style: StrokeStyle(lineWidth: 1.5, lineCap: .round))
    }

    private static func arc(center: CGPoint, radius: CGFloat, from start: Angle, fraction: Double) -> Path {
        var p = Path()
        p.addArc(
            center: center, radius: radius, startAngle: start,
            endAngle: start + .degrees(270 * fraction), clockwise: false)
        return p
    }

    var body: some View {
        VStack(spacing: 4) {
            Canvas { ctx, size in Self.draw(in: &ctx, size: size, value: clamped) }
            .frame(width: Self.size, height: Self.size)
            Text(clamped > 0 ? "DUB \(Int((clamped * 100).rounded())) %" : "DRY")
                .font(.system(size: 9, weight: .heavy))
                .tracking(0.8)
                .foregroundStyle(DubColor.textSecondary)
        }
        .frame(maxHeight: .infinity)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 1)
                .onChanged { g in
                    let origin = dragOrigin ?? clamped
                    dragOrigin = origin
                    onChange(min(max(origin - Double(g.translation.height / Self.travel), 0), 1))
                }
                .onEnded { _ in dragOrigin = nil })
        .onTapGesture(count: 2) { onChange(0) }
        .accessibilityElement()
        .accessibilityLabel("Dub")
        .accessibilityValue("\(Int((clamped * 100).rounded())) percent")
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: onChange(min(clamped + 0.05, 1))
            case .decrement: onChange(max(clamped - 0.05, 0))
            @unknown default: break
            }
        }
    }
}
