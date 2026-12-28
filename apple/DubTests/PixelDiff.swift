//
//  PixelDiff.swift
//  DubTests
//
//  Two pictures compared on the CPU. The library's own perceptual compare
//  runs a Metal threshold filter that crashes the Intel graphics driver as
//  soon as two pictures differ by a pixel (2026-12-24). The crash takes the
//  test's answer with it, and Xcode starts the whole app again to go on.
//

import AppKit
import SnapshotTesting
import XCTest

enum PixelDiff {
    /// A pixel is another one when a channel moved by more than this of 255:
    /// what the eye passes over in a photograph-like picture.
    static let tolerance = 14
    /// …and a picture is another one past this share of such pixels.
    static let share = 0.0005

    static func snapshotting() -> Snapshotting<NSImage, NSImage> {
        Snapshotting(pathExtension: "png", diffing: diffing { was, now in
            message(was, now, share: share) { a, b in
                (0..<3).contains { abs(Int(a[$0]) - Int(b[$0])) > tolerance }
            }
        })
    }

    /// A view as the app draws it, held against its picture. `share` of the
    /// pixels may differ by more than the eye can tell.
    static func view(share: Double = 0) -> Snapshotting<NSView, NSImage> {
        Snapshotting(
            pathExtension: "png",
            diffing: diffing { was, now in
                message(was, now, share: share) { deltaE($0, $1) > justNoticeable }
            },
            asyncSnapshot: Snapshotting<NSView, NSImage>.image.snapshot)
    }

    private static func diffing(_ message: @escaping (NSImage, NSImage) -> String?) -> Diffing<NSImage> {
        Diffing(
            toData: { image in
                rep(image)?.representation(using: .png, properties: [:]) ?? Data()
            },
            fromData: { NSImage(data: $0) ?? NSImage() },
            diff: { was, now in
                guard let message = message(was, now) else { return nil }
                return (message, [XCTAttachment(image: was), XCTAttachment(image: now)])
            })
    }

    /// The CIE 1994 distance between two colours at which the eye begins to
    /// see one.
    private static let justNoticeable = 2.0

    private static func deltaE(_ a: Pixel, _ b: Pixel) -> Double {
        let (p, q) = (lab(a), lab(b))
        let (c1, c2) = (hypot(p.a, p.b), hypot(q.a, q.b))
        let (dL, dC) = (p.l - q.l, c1 - c2)
        let (da, db) = (p.a - q.a, p.b - q.b)
        let dH2 = max(0, da * da + db * db - dC * dC)
        let (sc, sh) = (1 + 0.045 * c1, 1 + 0.015 * c1)
        return (dL * dL + dC * dC / (sc * sc) + dH2 / (sh * sh)).squareRoot()
    }

    private static func lab(_ pixel: Pixel) -> (l: Double, a: Double, b: Double) {
        func linear(_ v: UInt8) -> Double {
            let c = Double(v) / 255
            return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4)
        }
        func curve(_ t: Double) -> Double { t > 0.008856 ? cbrt(t) : 7.787 * t + 16 / 116 }
        let (r, g, b) = (linear(pixel[0]), linear(pixel[1]), linear(pixel[2]))
        let x = curve((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.9505)
        let y = curve(0.2126 * r + 0.7152 * g + 0.0722 * b)
        let z = curve((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.089)
        return (116 * y - 16, 500 * (x - y), 200 * (y - z))
    }

    private static func rep(_ image: NSImage) -> NSBitmapImageRep? {
        image.representations.compactMap { $0 as? NSBitmapImageRep }.first
    }

    /// The same 8-bit sRGB layout for both, whatever the file came back as.
    private static func pixels(_ image: NSImage) -> (bytes: [UInt8], width: Int, height: Int)? {
        guard let cg = rep(image)?.cgImage, let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        var bytes = [UInt8](repeating: 0, count: cg.width * cg.height * 4)
        let drawn = bytes.withUnsafeMutableBytes { buffer -> Bool in
            guard let context = CGContext(
                data: buffer.baseAddress, width: cg.width, height: cg.height, bitsPerComponent: 8,
                bytesPerRow: cg.width * 4, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return false }
            context.draw(cg, in: CGRect(x: 0, y: 0, width: cg.width, height: cg.height))
            return true
        }
        return drawn ? (bytes, cg.width, cg.height) : nil
    }

    /// Red, green and blue of one pixel.
    typealias Pixel = SIMD3<UInt8>

    private static func message(
        _ was: NSImage, _ now: NSImage, share: Double, isAnother: (Pixel, Pixel) -> Bool
    ) -> String? {
        guard let a = pixels(was), let b = pixels(now) else { return "a picture could not be read" }
        guard a.width == b.width, a.height == b.height else {
            return "was \(a.width) × \(a.height), is \(b.width) × \(b.height)"
        }
        guard a.bytes != b.bytes else { return nil }
        var other = 0
        for p in stride(from: 0, to: a.bytes.count, by: 4) {
            let was = Pixel(a.bytes[p], a.bytes[p + 1], a.bytes[p + 2])
            let now = Pixel(b.bytes[p], b.bytes[p + 1], b.bytes[p + 2])
            if was != now, isAnother(was, now) { other += 1 }
        }
        let found = Double(other) / Double(a.width * a.height)
        return found <= share ? nil : "\(other) pixels are different (\(String(format: "%.2f", found * 100)) %)"
    }
}
