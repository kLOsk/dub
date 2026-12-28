//
//  ScratchLabel.swift
//  Dub
//
//  The label in the middle of the Quick Scratch record: a white label, so
//  paper with a grain, the ring the press leaves, wear round the hole, the
//  name in ink and a stamp. Flat colours were turned down (Daniel,
//  2026-12-28). Drawn once for each sample and length, then only turned.
//

import AppKit
import SwiftUI
import os

enum ScratchLabel {
    /// Pixels across: twice what the largest record shows, for the turning.
    static let size = 480

    private struct Key: Hashable {
        var name: String
        var hundredths: Int
        var seed: Int
        var color: String?
    }
    private static let sheets = OSAllocatedUnfairLock<[Key: CGImage]>(initialState: [:])

    /// `image`, kept: it is drawn when the sample is pressed, so nothing
    /// waits for it when the pad is hit.
    static func sheet(name: String, secs: Double, seed: Int, color: String?) -> CGImage? {
        let key = Key(name: name, hundredths: Int((secs * 100).rounded()), seed: seed, color: color)
        if let kept = sheets.withLock({ $0[key] }) { return kept }
        guard let made = image(name: name, secs: secs, seed: seed, color: color) else { return nil }
        sheets.withLock {
            // Twelve tones either way on four pads would be ninety megabytes.
            if $0.count >= 16 { $0.removeAll() }
            $0[key] = made
        }
        return made
    }

    /// The same paper with nothing on it, for a record too small to read.
    static let blank: CGImage? = {
        guard let sheet = Sheet() else { return nil }
        let context = sheet.context
        context.setFillColor(grey(225, 223, 217, 1))
        context.fill(CGRect(x: 0, y: 0, width: size, height: size))
        context.setStrokeColor(grey(60, 48, 30, 0.42))
        context.setLineWidth(26)
        context.addArc(
            center: CGPoint(x: radius, y: radius), radius: radius * 0.74, startAngle: 0,
            endAngle: 2 * .pi, clockwise: false)
        context.strokePath()
        return context.makeImage()
    }()

    /// `name` and the seconds the sound lasts, on paper. `seed` is the pad:
    /// each has its own sheet.
    static func image(name: String, secs: Double, seed: Int, color: String? = nil) -> CGImage? {
        guard let sheet = Sheet() else { return nil }
        var random = Random(seed: 911 + seed * 137)
        paper(sheet.context, &random)
        grain(sheet, &random)
        press(sheet.context, &random)
        guard let ink = ink(name: name, secs: secs, &random) else { return nil }
        sheet.context.setBlendMode(.multiply)
        if let tint = tint(color) {
            sheet.context.setFillColor(NSColor(tint).cgColor)
            sheet.context.fill(CGRect(x: 0, y: 0, width: size, height: size))
        }
        sheet.context.draw(ink, in: CGRect(x: 0, y: 0, width: size, height: size))
        return sheet.context.makeImage()
    }

    /// How much of the record's radius it covers (`ScratchRecord.metal`).
    static let share: CGFloat = 0.36

    /// Coloured paper for a sample the DJ has given a track's colour (Daniel,
    /// 2026-12-28): multiplied into the white, so grain and ink stay. A little
    /// paler than the swatch, for black ink to be read on it.
    static func tint(_ color: String?) -> Color? {
        guard let swatch = DubColor.trackLabel(color),
            let paler = NSColor(swatch).usingColorSpace(.sRGB)?.blended(withFraction: 0.15, of: .white)
        else { return nil }
        return Color(nsColor: paler)
    }

    private static let radius = CGFloat(size) / 2

    /// A bitmap to draw on, its middle and y pointing up.
    private final class Sheet {
        let context: CGContext

        init?() {
            guard let space = CGColorSpace(name: CGColorSpace.sRGB),
                let context = CGContext(
                    data: nil, width: size, height: size, bitsPerComponent: 8,
                    bytesPerRow: size * 4, space: space,
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return nil }
            self.context = context
        }
    }

    /// The same sheet every time: Lehmer's generator.
    private struct Random {
        private var state: Int
        init(seed: Int) { state = seed }
        mutating func next() -> CGFloat {
            state = state * 16807 % 2_147_483_647
            return CGFloat(state) / 2_147_483_647
        }
        /// −0.5…0.5.
        mutating func around() -> CGFloat { next() - 0.5 }
    }

    private static func grey(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat) -> CGColor {
        CGColor(srgbRed: r / 255, green: g / 255, blue: b / 255, alpha: a)
    }

    private static func fade(
        _ context: CGContext, at: CGPoint, from: CGFloat, to: CGFloat, _ inner: CGColor, _ outer: CGColor
    ) {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
            let gradient = CGGradient(
                colorsSpace: space, colors: [inner, outer] as CFArray, locations: [0, 1])
        else { return }
        context.drawRadialGradient(
            gradient, startCenter: at, startRadius: from, endCenter: at, endRadius: to,
            options: [])
    }

    /// `DubColor.recordPaper`, unevenly bright.
    private static func paper(_ context: CGContext, _ random: inout Random) {
        let side = CGFloat(size)
        context.setFillColor(grey(225, 223, 217, 1))
        context.fill(CGRect(x: 0, y: 0, width: side, height: side))
        for i in 0..<46 {
            let at = CGPoint(x: random.next() * side, y: random.next() * side)
            let far = 30 + random.next() * 80
            fade(
                context, at: at, from: 0, to: far,
                i % 2 == 1 ? grey(96, 78, 52, 0.10) : grey(255, 255, 255, 0.22),
                i % 2 == 1 ? grey(96, 78, 52, 0) : grey(255, 255, 255, 0))
        }
    }

    /// A grain of two pixels, and loose fibres.
    private static func grain(_ sheet: Sheet, _ random: inout Random) {
        if let data = sheet.context.data {
            let bytes = data.assumingMemoryBound(to: UInt8.self)
            let row = sheet.context.bytesPerRow
            for y in stride(from: 0, to: size, by: 2) {
                for x in stride(from: 0, to: size, by: 2) {
                    let lift = Int(random.around() * 34)
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        for channel in 0..<3 {
                            let at = (y + dy) * row + (x + dx) * 4 + channel
                            bytes[at] = UInt8(min(max(Int(bytes[at]) + lift, 0), 255))
                        }
                    }
                }
            }
        }
        let context = sheet.context
        context.setLineCap(.round)
        context.setLineWidth(1.4)
        for i in 0..<150 {
            let side = CGFloat(size)
            let from = CGPoint(x: random.next() * side, y: random.next() * side)
            let angle = random.next() * 7
            let long = 8 + random.next() * 22
            context.setStrokeColor(i % 3 == 0 ? grey(255, 255, 255, 0.5) : grey(86, 72, 50, 0.20))
            context.move(to: from)
            context.addQuadCurve(
                to: CGPoint(
                    x: from.x + cos(angle + 0.7) * long * 1.6, y: from.y + sin(angle + 0.7) * long * 1.6),
                control: CGPoint(x: from.x + cos(angle) * long, y: from.y + sin(angle) * long))
            context.strokePath()
        }
    }

    /// The darker rim, the rings the press leaves, and wear round the hole.
    private static func press(_ context: CGContext, _ random: inout Random) {
        let middle = CGPoint(x: radius, y: radius)
        fade(
            context, at: middle, from: radius * 0.72, to: radius,
            grey(70, 56, 36, 0), grey(70, 56, 36, 0.34))
        func ring(_ at: CGFloat, _ width: CGFloat, _ colour: CGColor) {
            context.setStrokeColor(colour)
            context.setLineWidth(width)
            context.addArc(
                center: middle, radius: at * radius, startAngle: 0, endAngle: 2 * .pi, clockwise: false)
            context.strokePath()
        }
        ring(0.845, 5, grey(60, 48, 30, 0.34))
        ring(0.87, 4, grey(255, 255, 255, 0.62))
        ring(0.2, 4, grey(60, 48, 30, 0.28))
        ring(0.216, 3, grey(255, 255, 255, 0.55))
        for _ in 0..<26 {
            let from = random.next() * 7
            let at = (0.06 + random.next() * 0.2) * radius
            context.setStrokeColor(grey(70, 60, 46, 0.12 + random.next() * 0.26))
            context.setLineWidth(1.5 + random.next() * 2)
            context.addArc(
                center: CGPoint(
                    x: middle.x + random.around() * 14, y: middle.y + random.around() * 14),
                radius: at, startAngle: from, endAngle: from + 0.3 + random.next() * 1.1,
                clockwise: false)
            context.strokePath()
        }
    }

    /// The name, how long it lasts, and Dub's stamp, with the specks a dry
    /// stamp leaves out.
    private static func ink(name: String, secs: Double, _ random: inout Random) -> CGImage? {
        guard let sheet = Sheet() else { return nil }
        let context = sheet.context
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
        context.translateBy(x: radius, y: radius)

        let black = NSColor(srgbRed: 23 / 255, green: 20 / 255, blue: 15 / 255, alpha: 1)
        titles(name, black)
        black.setFill()
        NSBezierPath.fill(NSRect(x: -radius * 0.7, y: -radius * 0.3 - 3, width: radius * 0.62, height: 3))
        let long = NSAttributedString(
            string: String(format: "%.2f", secs),
            attributes: [
                .font: NSFont.monospacedSystemFont(ofSize: 40, weight: .semibold),
                .foregroundColor: black,
            ])
        long.draw(at: NSPoint(x: -radius * 0.39 - long.size().width / 2, y: -radius * 0.28))
        stamp(context)

        context.setBlendMode(.destinationOut)
        for _ in 0..<1500 {
            context.setFillColor(grey(0, 0, 0, 0.25 + random.next() * 0.6))
            let speck = 0.8 + random.next() * 1.9
            context.fillEllipse(in: CGRect(
                x: random.around() * CGFloat(size) - speck, y: random.around() * CGFloat(size) - speck,
                width: speck * 2, height: speck * 2))
        }
        return context.makeImage()
    }

    /// On one line as large as it fits, on two when that is larger.
    private static func titles(_ name: String, _ colour: NSColor) {
        func set(_ text: String, _ size: CGFloat) -> NSAttributedString {
            NSAttributedString(
                string: text,
                attributes: [
                    .font: NSFont.systemFont(ofSize: size, weight: .heavy), .foregroundColor: colour,
                ])
        }
        let room = radius * 1.36
        func fits(_ text: String) -> CGFloat {
            min(116, floor(100 * room / max(set(text, 100).size().width, 1)))
        }
        func write(_ text: String, _ size: CGFloat, baseline: CGFloat) {
            let line = set(text, size)
            let font = NSFont.systemFont(ofSize: size, weight: .heavy)
            line.draw(at: NSPoint(x: -line.size().width / 2, y: baseline + font.descender))
        }
        let whole = fits(name)
        let words = name.split(separator: " ").map(String.init)
        if whole < 72, words.count > 1 {
            // Split where the longer half is shortest.
            let cut = (1..<words.count).min { a, b in
                longest(words, a) < longest(words, b)
            } ?? 1
            let upper = words[..<cut].joined(separator: " ")
            let lower = words[cut...].joined(separator: " ")
            let size = min(fits(upper), fits(lower), 76)
            if size > whole {
                write(upper, size, baseline: radius * 0.27 + size * 0.42)
                write(lower, size, baseline: radius * 0.27 - size * 0.52)
                return
            }
        }
        write(name, max(whole, 34), baseline: radius * 0.27)
    }

    private static func longest(_ words: [String], _ cut: Int) -> Int {
        max(words[..<cut].joined(separator: " ").count, words[cut...].joined(separator: " ").count)
    }

    private static func stamp(_ context: CGContext) {
        let rust = NSColor(srgbRed: 180 / 255, green: 86 / 255, blue: 31 / 255, alpha: 1)
        context.saveGState()
        context.translateBy(x: radius * 0.36, y: -radius * 0.34)
        context.rotate(by: 0.2)
        rust.setStroke()
        let box = NSBezierPath(
            roundedRect: NSRect(
                x: -radius * 0.31, y: -radius * 0.16, width: radius * 0.62, height: radius * 0.32),
            xRadius: 12, yRadius: 12)
        box.lineWidth = 7
        box.stroke()
        let word = NSAttributedString(
            string: "DUB",
            attributes: [.font: NSFont.systemFont(ofSize: 58, weight: .black), .foregroundColor: rust])
        let at = word.size()
        word.draw(at: NSPoint(x: -at.width / 2, y: -at.height / 2))
        context.restoreGState()
    }
}
