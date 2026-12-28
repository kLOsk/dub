//
//  LaunchLabel.swift
//  Dub
//
//  The label of the launch screen's record: the paper is drawn beforehand
//  (`tools/launch-art`), the stamp here. TEST PRESSING with the version is on
//  every Dub before 1.0.
//

import AppKit

enum LaunchLabel {
    static func ofThisDub() -> CGImage? {
        image(
            version: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString")
                as? String ?? "")
    }

    /// "1.0.0-alpha.5" is stamped as "1.0.0 alpha 5"; a finished version has
    /// no stamp.
    static func stamp(_ version: String) -> String? {
        guard let dash = version.firstIndex(of: "-") else { return nil }
        let stage = version[version.index(after: dash)...].replacingOccurrences(of: ".", with: " ")
        return "\(version[..<dash]) \(stage)"
    }

    static func image(version: String) -> CGImage? {
        guard let paper = picture("label") else { return nil }
        guard let words = stamp(version), let ink = ink(words) else { return paper }
        let side = paper.width
        guard let context = sheet(side, side) else { return paper }
        let whole = CGRect(x: 0, y: 0, width: side, height: side)
        context.draw(paper, in: whole)
        // Into the paper, not over it.
        context.setBlendMode(.multiply)
        let unit = CGFloat(side) / (2 * LaunchRecordView.labelRadius)
        context.translateBy(x: CGFloat(side) / 2 + 4 * unit, y: CGFloat(side) / 2 - 92 * unit)
        context.rotate(by: 0.1)
        let size = CGSize(width: stampSize.width * unit, height: stampSize.height * unit)
        context.draw(
            ink, in: CGRect(x: -size.width / 2, y: -size.height / 2, width: size.width, height: size.height))
        return context.makeImage() ?? paper
    }

    static func picture(_ name: String) -> CGImage? {
        guard let folder = Bundle.main.resourceURL?.appendingPathComponent("Launch"),
            let source = CGImageSourceCreateWithURL(
                folder.appendingPathComponent(name + ".webp") as CFURL, nil)
        else { return nil }
        return CGImageSourceCreateImageAtIndex(
            source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
    }

    private static func sheet(_ wide: Int, _ high: Int) -> CGContext? {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        return CGContext(
            data: nil, width: wide, height: high, bitsPerComponent: 8, bytesPerRow: 0, space: space,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    }

    /// In the label's own points.
    private static let stampSize = CGSize(width: 246, height: 72)
    private static let rust = NSColor(srgbRed: 180 / 255, green: 86 / 255, blue: 31 / 255, alpha: 1)

    /// The stamp by itself, worn as rubber on paper is.
    private static func ink(_ version: String) -> CGImage? {
        let scale: CGFloat = 1280 / (2 * LaunchRecordView.labelRadius)
        guard
            let context = sheet(Int(stampSize.width * scale), Int(stampSize.height * scale))
        else { return nil }
        context.scaleBy(x: scale, y: scale)
        context.translateBy(x: stampSize.width / 2, y: stampSize.height / 2)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
        rust.setStroke()
        let box = NSBezierPath(
            roundedRect: NSRect(x: -120, y: -33, width: 240, height: 66), xRadius: 7, yRadius: 7)
        box.lineWidth = 4.5
        box.stroke()
        write("TEST PRESSING", .systemFont(ofSize: 27, weight: .black), spaced: 1.4, baseline: 3)
        write(
            version, .monospacedSystemFont(ofSize: 17, weight: .semibold), spaced: 0, baseline: -20)
        NSGraphicsContext.restoreGraphicsState()

        context.setBlendMode(.destinationOut)
        var worn = Lehmer(seed: 911)
        for _ in 0..<460 {
            context.setFillColor(CGColor(gray: 0, alpha: 0.2 + worn.next() * 0.55))
            let speck = 0.3 + worn.next() * 0.85
            context.fillEllipse(
                in: CGRect(
                    x: (worn.next() - 0.5) * stampSize.width, y: (worn.next() - 0.5) * stampSize.height,
                    width: speck * 2, height: speck * 2))
        }
        return context.makeImage()
    }

    private static func write(_ text: String, _ font: NSFont, spaced: CGFloat, baseline: CGFloat) {
        let line = NSAttributedString(
            string: text, attributes: [.font: font, .foregroundColor: rust, .kern: spaced])
        let size = line.size()
        line.draw(at: NSPoint(x: (spaced - size.width) / 2, y: baseline + font.descender))
    }

    /// The same specks every time.
    private struct Lehmer {
        private var state: Int
        init(seed: Int) { state = seed }
        mutating func next() -> CGFloat {
            state = state * 16807 % 2_147_483_647
            return CGFloat(state) / 2_147_483_647
        }
    }
}
