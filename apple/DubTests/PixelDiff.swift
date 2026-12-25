//
//  PixelDiff.swift
//  DubTests
//
//  Two pictures compared on the CPU. The library's own perceptual compare
//  runs a Metal threshold filter that crashes the Intel graphics driver on
//  the DUB FX table (2026-12-24), and takes the whole suite's result with it.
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
        Snapshotting(pathExtension: "png", diffing: Diffing(
            toData: { image in
                rep(image)?.representation(using: .png, properties: [:]) ?? Data()
            },
            fromData: { NSImage(data: $0) ?? NSImage() },
            diff: { was, now in
                guard let message = message(was, now) else { return nil }
                return (message, [XCTAttachment(image: was), XCTAttachment(image: now)])
            }))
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

    static func message(_ was: NSImage, _ now: NSImage) -> String? {
        guard let a = pixels(was), let b = pixels(now) else { return "a picture could not be read" }
        guard a.width == b.width, a.height == b.height else {
            return "was \(a.width) × \(a.height), is \(b.width) × \(b.height)"
        }
        var other = 0
        for p in stride(from: 0, to: a.bytes.count, by: 4)
        where (0..<3).contains(where: { abs(Int(a.bytes[p + $0]) - Int(b.bytes[p + $0])) > tolerance }) {
            other += 1
        }
        let share = Double(other) / Double(a.width * a.height)
        return share <= Self.share ? nil : "\(other) pixels are different (\(String(format: "%.2f", share * 100)) %)"
    }
}
