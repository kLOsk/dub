//
//  RigBoard.swift
//  Dub
//
//  The table as Core Animation layers: one still picture, and over it a
//  small cut-out for each thing that is lit, turned or pressed. All in the
//  picture's own points; the view scales it. Nothing here redraws while it
//  runs — a tick moves a needle, two wheels, the tape and the springs.
//

import AppKit
import DubCore
import QuartzCore

@MainActor
final class RigBoard {
    let art: RigArt
    let root = CALayer()

    private var cuts: [String: CALayer] = [:]
    private var pointers: [RigKnob: CAShapeLayer] = [:]
    private var texts: [String: CATextLayer] = [:]
    private let wheels = [CALayer(), CALayer()]
    private var discs = [RigDisc(), RigDisc()]
    private let needle = CAShapeLayer()
    private let needleShadow = CAShapeLayer()
    private var strips: [CALayer] = []
    private var splices: [CAShapeLayer] = []

    private var look = RigLook()
    private var pressed: Set<RigKey> = []
    private var textScale: CGFloat = 2

    // Things that carry over from tick to tick.
    private var needleAt = 0.0
    private var shake = 0.0
    private var kick = 0.0
    private var tapeAt = 0.0
    private var tapeSpeed = 0.0
    private var tapFlash = 0.0
    private var clock = 0.0
    private let tape: TapeWay

    init(art: RigArt) {
        self.art = art
        tape = TapeWay(art.tape)
        root.bounds = CGRect(origin: .zero, size: art.size)
        root.anchorPoint = .zero
        build()
        show(RigLook(), pressed: [])
    }

    // MARK: - The parts

    /// Bottom to top.
    private func build() {
        let table = CALayer()
        table.contents = art.table
        table.frame = art.extent
        root.addSublayer(table)
        buildWheels()
        buildSprings()
        buildTape()
        for name in art.cuts.keys.sorted(by: { Self.height($0) < Self.height($1) }) {
            guard let cut = art.cuts[name] else { continue }
            let layer = CALayer()
            layer.contents = cut.image
            layer.frame = cut.rect
            layer.isHidden = true
            cuts[name] = layer
            root.addSublayer(layer)
        }
        buildPointers()
        buildNeedle()
        buildGlass()
        buildTexts()
        cuts["paper"]?.isHidden = false
    }

    /// Lights go over what they light, and lamps over a button's glow.
    private static func height(_ name: String) -> Int {
        if name.hasSuffix(".down") { return 1 }
        if name.hasSuffix(".lit") { return 2 }
        return 0
    }

    private func buildPointers() {
        for (knob, spot) in art.knobs {
            let layer = CAShapeLayer()
            let r = spot.half.width
            // Cream knobs carry the line from the middle, capped ones on
            // the skirt.
            let inner = knob.isCream ? r * 0.12 : r * 0.63
            let path = CGMutablePath()
            path.move(to: CGPoint(x: 0, y: -inner))
            path.addLine(to: CGPoint(x: 0, y: -r * 0.86))
            layer.path = path
            layer.lineWidth = max(1.6, r * 0.07)
            layer.lineCap = .round
            layer.strokeColor = knob.isCream
                ? CGColor(srgbRed: 0.13, green: 0.11, blue: 0.10, alpha: 1)
                : CGColor(srgbRed: 0.95, green: 0.93, blue: 0.88, alpha: 1)
            layer.position = spot.at
            pointers[knob] = layer
            root.addSublayer(layer)
        }
    }

    private func buildWheels() {
        let colours = [
            CGColor(srgbRed: 0.086, green: 0.196, blue: 0.227, alpha: 0.94),
            CGColor(srgbRed: 0.486, green: 0.141, blue: 0.082, alpha: 0.94),
        ]
        for (i, wheel) in wheels.enumerated() {
            guard let at = art.spots[i == 0 ? "wheelA" : "wheelB"]?.at else { continue }
            wheel.position = at
            let arms = CAShapeLayer()
            arms.path = Self.spiral(turning: i == 0 ? 1 : -1)
            arms.fillColor = colours[i]
            wheel.addSublayer(arms)
            root.addSublayer(wheel)
            let hub = CAShapeLayer()
            hub.path = CGPath(ellipseIn: CGRect(x: -5.2, y: -5.2, width: 10.4, height: 10.4), transform: nil)
            hub.fillColor = CGColor(srgbRed: 0.725, green: 0.698, blue: 0.643, alpha: 1)
            hub.strokeColor = CGColor(srgbRed: 0.30, green: 0.28, blue: 0.24, alpha: 1)
            hub.lineWidth = 0.8
            hub.position = at
            root.addSublayer(hub)
        }
    }

    /// Two arms wound out from the hub, so a turning wheel reads as one.
    /// Each ends along the rim itself: closed straight across, the ends
    /// were flats that went round with the disc.
    static func spiral(turning way: CGFloat) -> CGPath {
        let rim: CGFloat = 43.5
        let wound = CGFloat.pi * 3.4, widest: CGFloat = 1.4
        let path = CGMutablePath()
        for start in [CGFloat(0), .pi] {
            var outer: [CGPoint] = [], inner: [CGPoint] = []
            for i in 0...120 {
                let t = CGFloat(i) / 120
                let r = 3 + t * (rim - 3)
                let a = start + way * t * wound
                let b = a + way * (0.95 + (widest - 0.95) * t)
                outer.append(CGPoint(x: r * cos(a), y: r * sin(a)))
                inner.append(CGPoint(x: r * cos(b), y: r * sin(b)))
            }
            let along = (1..<24).map { i -> CGPoint in
                let a = start + way * (wound + widest * CGFloat(i) / 24)
                return CGPoint(x: rim * cos(a), y: rim * sin(a))
            }
            path.addLines(between: outer + along + inner.reversed())
            path.closeSubpath()
        }
        return path
    }

    /// The three springs, each cut out of the picture so it can shake.
    private func buildSprings() {
        guard let at = art.spots["springs"]?.at else { return }
        for dy in [CGFloat(-23.7), 0.4, 25.4] {
            let window = CGRect(x: at.x - 98, y: at.y + dy - 11, width: 196, height: 22)
            let clip = CALayer()
            clip.frame = window
            clip.masksToBounds = true
            clip.isHidden = true
            let spring = CALayer()
            spring.contents = art.table
            spring.contentsRect = CGRect(
                x: (window.minX - art.extent.minX) / art.extent.width,
                y: (window.minY - art.extent.minY) / art.extent.height,
                width: window.width / art.extent.width, height: window.height / art.extent.height)
            spring.frame = CGRect(origin: .zero, size: window.size)
            clip.addSublayer(spring)
            strips.append(clip)
            root.addSublayer(clip)
        }
    }

    /// Bright joins in the tape loop: where they are is how it runs.
    private func buildTape() {
        guard let at = art.spots["tape"] else { return }
        let box = CALayer()
        box.position = at.at
        box.setAffineTransform(CGAffineTransform(rotationAngle: at.tilt).translatedBy(x: 4, y: 4))
        for i in 0..<3 {
            let splice = CAShapeLayer()
            let path = CGMutablePath()
            path.move(to: .zero)
            path.addLine(to: CGPoint(x: i == 0 ? 7 : 5, y: 0))
            splice.path = path
            splice.lineCap = .round
            splice.lineWidth = i == 0 ? 3.4 : 2
            splice.strokeColor = i == 0
                ? CGColor(srgbRed: 1, green: 0.96, blue: 0.86, alpha: 0.95)
                : CGColor(srgbRed: 0.91, green: 0.72, blue: 0.47, alpha: 0.55)
            splices.append(splice)
            box.addSublayer(splice)
        }
        root.addSublayer(box)
    }

    private func buildNeedle() {
        guard let pivot = art.spots["needle"] else { return }
        let glass = CALayer()
        glass.masksToBounds = true
        glass.anchorPoint = CGPoint(x: 0.5, y: 69.0 / 68)
        glass.bounds = CGRect(x: 0, y: 0, width: 112, height: 68)
        glass.position = pivot.at
        glass.setAffineTransform(CGAffineTransform(rotationAngle: pivot.tilt))
        for (layer, dx, dy) in [(needleShadow, CGFloat(2.5), CGFloat(2.5)), (needle, 0, 0)] {
            let path = CGMutablePath()
            path.move(to: .zero)
            path.addLine(to: CGPoint(x: 0, y: -54))
            layer.path = path
            layer.position = CGPoint(x: 56 + dx, y: 69 + dy)
            layer.lineWidth = layer === needle ? 1.7 : 2.4
            layer.strokeColor = layer === needle
                ? CGColor(srgbRed: 0.106, green: 0.086, blue: 0.075, alpha: 1)
                : CGColor(srgbRed: 0.357, green: 0.29, blue: 0.188, alpha: 0.45)
            glass.addSublayer(layer)
        }
        let hub = CAShapeLayer()
        hub.path = CGPath(ellipseIn: CGRect(x: 50, y: 63, width: 12, height: 12), transform: nil)
        hub.fillColor = needle.strokeColor
        glass.addSublayer(hub)
        root.addSublayer(glass)
    }

    /// The light in the tape's window and the meter's.
    private func buildGlass() {
        guard let at = art.spots["tape"] else { return }
        let panes: [([CGPoint], CGFloat)] = [
            ([CGPoint(x: 292, y: 26), CGPoint(x: 350, y: 26), CGPoint(x: 306, y: 94), CGPoint(x: 292, y: 94)], 0.10),
            ([CGPoint(x: 20, y: 22), CGPoint(x: 116, y: 22), CGPoint(x: 46, y: 144), CGPoint(x: 20, y: 144)], 0.045),
            ([CGPoint(x: 138, y: 22), CGPoint(x: 164, y: 22), CGPoint(x: 94, y: 144), CGPoint(x: 68, y: 144)], 0.035),
        ]
        for (corners, light) in panes {
            let pane = CAShapeLayer()
            let path = CGMutablePath()
            path.addLines(between: corners)
            path.closeSubpath()
            pane.path = path
            pane.fillColor = CGColor(gray: 1, alpha: light)
            pane.position = at.at
            pane.setAffineTransform(CGAffineTransform(rotationAngle: at.tilt))
            root.addSublayer(pane)
        }
    }

    // MARK: - Words

    /// What is written by hand or printed after the fact: the samples'
    /// names on their tape, and the keys on the pads and the siren.
    private func buildTexts() {
        for i in 0..<SampleBank.count {
            if let spot = art.spots["label\(i)"] {
                addText("label\(i)", at: spot, size: CGSize(width: 74, height: 17), type: .handwriting)
            }
            if let spot = art.keys.first(where: { $0.key == .pad(i) })?.spot {
                addText("pad\(i)", at: spot, size: CGSize(width: 70, height: 17), type: .padKey)
            }
        }
        for (key, _, spot) in art.keys {
            guard case .siren(let i) = key else { continue }
            addText(
                "siren\(i)", at: spot, size: CGSize(width: 34, height: 17), type: i < 5 ? .domeKey : .buttonKey)
        }
    }

    private enum Lettering {
        case handwriting, padKey, domeKey, buttonKey

        var font: NSFont {
            switch self {
            case .handwriting:
                return NSFont(name: "BradleyHandITCTT-Bold", size: 13.5) ?? .systemFont(ofSize: 12, weight: .semibold)
            case .padKey, .domeKey: return .systemFont(ofSize: 13, weight: .bold)
            case .buttonKey: return .systemFont(ofSize: 11, weight: .bold)
            }
        }

        var colour: CGColor {
            switch self {
            case .handwriting: return CGColor(srgbRed: 0.137, green: 0.114, blue: 0.086, alpha: 1)
            case .domeKey: return CGColor(srgbRed: 0.2, green: 0.16, blue: 0.12, alpha: 0.8)
            case .padKey, .buttonKey: return CGColor(srgbRed: 0.93, green: 0.91, blue: 0.86, alpha: 0.75)
            }
        }
    }

    private func addText(_ name: String, at spot: RigArt.Spot, size: CGSize, type: Lettering) {
        let text = CATextLayer()
        text.bounds = CGRect(origin: .zero, size: size)
        text.position = spot.at
        text.setAffineTransform(CGAffineTransform(rotationAngle: spot.tilt))
        text.font = type.font
        text.fontSize = type.font.pointSize
        text.foregroundColor = type.colour
        text.alignmentMode = .center
        text.truncationMode = .end
        texts[name] = text
        root.addSublayer(text)
    }

    private func write(_ words: String?, on name: String) {
        guard let text = texts[name] else { return }
        let words = words ?? ""
        text.isHidden = words.isEmpty
        guard text.string as? String != words else { return }
        text.string = words
        guard let font = text.font as? NSFont else { return }
        // A long name is written smaller before it is cut short.
        let width = (words as NSString).size(withAttributes: [.font: font]).width
        text.fontSize = font.pointSize * min(1, max(0.72, text.bounds.width / max(width, 1)))
    }

    /// Pixels per point of the table, for the lettering.
    func setPixels(perPoint scale: CGFloat) {
        guard abs(scale - textScale) > 0.01 else { return }
        textScale = scale
        for text in texts.values { text.contentsScale = scale }
        for shape in pointers.values { shape.contentsScale = scale }
        needle.contentsScale = scale
        needleShadow.contentsScale = scale
        for wheel in wheels { wheel.sublayers?.forEach { $0.contentsScale = scale } }
        for splice in splices { splice.contentsScale = scale }
    }

    // MARK: - What the hands did

    func show(_ next: RigLook, pressed down: Set<RigKey>) {
        if down.contains(.hitTank), !pressed.contains(.hitTank) { kick = 1 }
        if down.contains(.tap), !pressed.contains(.tap) { tapFlash = 1 }
        look = next
        pressed = down
        still {
            for knob in RigKnob.allCases { showKnob(knob) }
            showKeys()
            showLamps()
            showWords()
        }
    }

    private func showKnob(_ knob: RigKnob) {
        guard let spot = art.knobs[knob] else { return }
        let degrees = (look.position(knob) * 2 - 1) * Double(RigKnob.sweep)
        pointers[knob]?.setAffineTransform(CGAffineTransform(rotationAngle: degrees * .pi / 180))
        let phase = Self.flutePhase(degrees: degrees, radius: Double(spot.half.width))
        for i in 1...3 { cuts["\(knob.rawValue).\(i)"]?.isHidden = i != phase }
    }

    /// Which of the four drawings of a fluted knob is nearest to one turned
    /// this far: they are a quarter of a flute apart.
    nonisolated static func flutePhase(degrees: Double, radius: Double) -> Int {
        let flutes = floor(min(max(radius * 0.55, 12), 30))
        let quarters = (-degrees / (360 / flutes) * 4).rounded()
        let phase = Int(quarters.truncatingRemainder(dividingBy: 4))
        return (phase + 4) % 4
    }

    private func showKeys() {
        for (key, name, _) in art.keys {
            let isDown: Bool
            if case .siren(let i) = key {
                isDown = pressed.contains(key) || look.sirenDown.contains(i)
            } else {
                isDown = pressed.contains(key)
            }
            cuts[name + ".down"]?.isHidden = !isDown
        }
        for i in 0..<3 { cuts["head\(i).lit"]?.isHidden = !look.isLit(.head(i)) }
        for i in 0..<5 { cuts["tone\(i).lit"]?.isHidden = !look.isLit(.siren(i)) }
        for i in 0..<SampleBank.count {
            cuts["pad\(i).lit"]?.isHidden = !look.isLit(.pad(i))
            cuts["label\(i)"]?.isHidden = look.pads[i].name == nil
        }
        cuts["hold.lit"]?.isHidden = !look.isHolding
        throwOver("binBat", look.controls.topsOut)
        for (box, name) in [(RigBox.bassBin, "binPower"), (.seasick, "seaBat"), (.thunderTank, "tankBat"), (.roundTrip, "tripBat")] {
            throwOver(name, look.controls.on.contains(box))
        }
        for i in 0...RigControls.lastStep { cuts["step\(i)"]?.isHidden = i != look.controls.binStep }
        let source = look.controls.source
        cuts["selector1"]?.isHidden = source != .send
        cuts["selector2"]?.isHidden = source != .mic
        for (i, s) in [RigSource.record, .send, .mic].enumerated() { cuts["hot\(i)"]?.isHidden = s != source }
    }

    private func throwOver(_ name: String, _ up: Bool) { cuts[name]?.isHidden = !up }

    private func showLamps() {
        let on = look.controls.on
        for (box, name) in [(RigBox.bassBin, "bin"), (.seasick, "sea"), (.thunderTank, "tank"), (.roundTrip, "trip")] {
            cuts[name + ".lit"]?.isHidden = !on.contains(box)
        }
        cuts["meter.lit"]?.isHidden = !on.contains(.roundTrip)
        cuts["record.lit"]?.isHidden = !on.contains(.roundTrip) || look.isHolding
        for i in 0..<3 { cuts["led\(i + 1).lit"]?.isHidden = !look.isLit(.head(i)) }
        for strip in strips { strip.isHidden = true }
        cuts["beacon.lit"]?.isHidden = look.sirenDown.isEmpty
        cuts["beacon.lit"]?.opacity = 1
        cuts["change.lit"]?.isHidden = look.change == .playing
        cuts["change.lit"]?.opacity = 1
        cuts["tap.lit"]?.isHidden = !pressed.contains(.tap)
        cuts["in.lit"]?.isHidden = true
    }

    private func showWords() {
        for (i, pad) in look.pads.enumerated() {
            write(pad.missing ? "file gone" : pad.name, on: "label\(i)")
            write(pad.legend, on: "pad\(i)")
            texts["pad\(i)"]?.foregroundColor = pad.playing ? Lettering.domeKey.colour : Lettering.padKey.colour
        }
        for i in 0..<7 {
            write(look.sirenLegends.indices.contains(i) ? look.sirenLegends[i] : nil, on: "siren\(i)")
        }
    }

    // MARK: - What moves by itself

    func tick(_ reading: RigReading, dt: Double) {
        let dt = min(max(dt, 0), 0.1)
        clock += dt
        needleAt += (RigReading.needle(reading.echo) - needleAt) * (1 - exp(-dt / 0.07))
        kick *= exp(-dt / 0.35)
        shake = max(kick, min(reading.springs * 5, 1))
        tapFlash = max(0, tapFlash - dt / 0.18)
        // The tape runs while the box is on, faster the shorter its loop.
        let running = look.controls.on.contains(.roundTrip)
        let want = running ? 95 / min(max(reading.loopSecs, 0.35), 2.5) : 0
        tapeSpeed += (want - tapeSpeed) * (1 - exp(-dt / 0.25))
        tapeAt = (tapeAt + tapeSpeed * dt).truncatingRemainder(dividingBy: Double(tape.length))
        still {
            for (i, turns) in reading.wheels.prefix(2).enumerated() {
                let speed = look.controls.speedHz * (i == 0 ? 1 : RigControls.secondDisc)
                discs[i].follow(turns, speed: speed, dt: dt)
                wheels[i].setAffineTransform(CGAffineTransform(rotationAngle: discs[i].at * 2 * .pi))
            }
            let angle = (-46 + 92 * needleAt) * .pi / 180
            needle.setAffineTransform(CGAffineTransform(rotationAngle: angle))
            needleShadow.setAffineTransform(CGAffineTransform(rotationAngle: angle))
            moveSprings()
            moveTape()
            blink(reading)
        }
    }

    private func moveSprings() {
        let quiet = shake < 0.015
        for (i, strip) in strips.enumerated() {
            strip.isHidden = quiet
            guard !quiet else { continue }
            let phase = clock * (83 + 9 * Double(i)) + Double(i) * 2.1
            strip.sublayers?.first?.position = CGPoint(
                x: strip.bounds.midX + 0.9 * shake * sin(phase * 0.71),
                y: strip.bounds.midY + 2.4 * shake * sin(phase))
        }
        let nod = quiet ? 0 : 0.02 * shake * sin(clock * 71)
        cuts["paper"]?.setAffineTransform(
            CGAffineTransform(rotationAngle: nod).scaledBy(x: 1 - kick * 0.03, y: 1 - kick * 0.03))
    }

    private func moveTape() {
        for (i, splice) in splices.enumerated() {
            let d = CGFloat(tapeAt) + CGFloat(i) * tape.length / 3
            let from = tape.point(at: d), to = tape.point(at: d + 5)
            splice.position = from
            splice.setAffineTransform(CGAffineTransform(rotationAngle: atan2(to.y - from.y, to.x - from.x)))
        }
    }

    private func blink(_ reading: RigReading) {
        switch look.change {
        case .waiting: cuts["change.lit"]?.opacity = Float(0.5 + 0.5 * sin(clock * 2 * .pi * 4))
        // Slowly, all the while the next record is cued: it wants pressing.
        case .cueing: cuts["change.lit"]?.opacity = Float(0.65 + 0.35 * cos(clock * 2 * .pi * 0.8))
        case .playing, .holding: break
        }
        if !look.sirenDown.isEmpty {
            cuts["beacon.lit"]?.opacity = Float(0.5 + 0.5 * cos(clock * 2 * .pi * 2.2))
        }
        if let tap = cuts["tap.lit"] {
            tap.isHidden = tapFlash <= 0 && !pressed.contains(.tap)
            tap.opacity = pressed.contains(.tap) ? 1 : Float(tapFlash)
        }
        if let lamp = cuts["in.lit"] {
            let level = min(1, reading.input * 6)
            lamp.isHidden = level < 0.02
            lamp.opacity = Float(level.squareRoot())
        }
    }

    private func still(_ change: () -> Void) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        change()
        CATransaction.commit()
    }
}

extension RigKnob {
    /// Seasick's four are cream; the rest are black with a metal cap.
    var isCream: Bool { [.seaSpeed, .seaDepth, .seaAgain, .seaMix].contains(self) }
}

/// One of Seasick's discs. The sound says where its sweep is once a block,
/// and blocks and pictures do not keep step, so a disc drawn there jerks. It
/// runs at the speed set instead, drawn towards the sweep and never back, and
/// runs down like a motor when the sweep stands.
struct RigDisc {
    /// Turns.
    private(set) var at = 0.0
    private var speed = 0.0
    private var heard: Double?
    private var stood = Double.infinity

    mutating func follow(_ turns: Double, speed set: Double, dt: Double) {
        guard let last = heard else {
            at = turns
            heard = turns
            return
        }
        heard = turns
        stood = turns == last ? stood + dt : 0
        let running = stood < 0.1
        speed += ((running ? set : 0) - speed) * (1 - exp(-dt / 0.2))
        at += speed * dt
        guard running else { return }
        let behind = (turns - at) - (turns - at).rounded()
        let most = abs(speed) / 2
        at += min(max(behind / 0.2, -most), most) * dt
    }
}

/// A closed path as points a fixed way apart, so a splice can be put any
/// distance along it.
struct TapeWay {
    let length: CGFloat
    private let points: [CGPoint]
    private static let step: CGFloat = 2

    init(_ path: CGPath) {
        var flat: [CGPoint] = []
        path.applyWithBlock { element in
            let e = element.pointee
            switch e.type {
            case .moveToPoint, .addLineToPoint: flat.append(e.points[0])
            case .addCurveToPoint:
                guard let from = flat.last else { return }
                let (a, b, to) = (e.points[0], e.points[1], e.points[2])
                for i in 1...24 {
                    let t = CGFloat(i) / 24, u = 1 - t
                    let k0 = u * u * u, k1 = 3 * u * u * t, k2 = 3 * u * t * t, k3 = t * t * t
                    flat.append(CGPoint(
                        x: k0 * from.x + k1 * a.x + k2 * b.x + k3 * to.x,
                        y: k0 * from.y + k1 * a.y + k2 * b.y + k3 * to.y))
                }
            case .closeSubpath: if let first = flat.first { flat.append(first) }
            default: break
            }
        }
        var even: [CGPoint] = [], left: CGFloat = 0, total: CGFloat = 0
        for (p, q) in zip(flat, flat.dropFirst()) {
            let run = hypot(q.x - p.x, q.y - p.y)
            var d = left
            while d < run {
                even.append(CGPoint(x: p.x + (q.x - p.x) * d / run, y: p.y + (q.y - p.y) * d / run))
                d += Self.step
            }
            left = d - run
            total += run
        }
        points = even
        length = max(total, 1)
    }

    func point(at distance: CGFloat) -> CGPoint {
        guard !points.isEmpty else { return .zero }
        let d = distance.truncatingRemainder(dividingBy: length)
        return points[min(Int((d < 0 ? d + length : d) / Self.step), points.count - 1)]
    }
}
