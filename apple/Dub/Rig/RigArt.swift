//
//  RigArt.swift
//  Dub
//
//  The rig's pictures: the table, and a cut-out for everything on it that
//  can light, turn or go down. Made by `tools/rig-art` — the numbers in
//  `rig.json` are points on that picture, so nothing here says where a knob
//  is.
//

import CoreGraphics
import Foundation
import ImageIO

struct RigArt {
    /// A knob, button or lamp: where on the table, and how askew its box is.
    struct Spot: Equatable {
        var at: CGPoint
        /// Radians.
        var tilt: CGFloat
        /// A knob's radius, or half a button's width and height.
        var half: CGSize
    }

    struct Cut {
        var image: CGImage
        var rect: CGRect
    }

    /// The table, 605 × 872, and what is painted of it past those edges.
    let size: CGSize
    let extent: CGRect
    let table: CGImage
    let cuts: [String: Cut]
    let knobs: [RigKnob: Spot]
    let keys: [(key: RigKey, name: String, spot: Spot)]
    let spots: [String: Spot]
    /// The tape's way round, in the echo box's own points.
    let tape: CGPath

    private struct Manifest: Decodable {
        var table: [CGFloat]
        var extent: [CGFloat]
        var cuts: [String: [CGFloat]]
        var knobs: [String: [CGFloat]]
        var keys: [String: [CGFloat]]
        var spots: [String: [CGFloat]]
        var tapePath: String
    }

    /// Decoded once, off the main thread, and kept: thirty megabytes that
    /// only a DJ who puts the rig up ever loads.
    static func shared() async -> RigArt? { await loading.value }
    private static let loading = Task.detached(priority: .userInitiated) { load(from: .main) }

    static func load(from bundle: Bundle) -> RigArt? {
        guard let folder = bundle.url(forResource: "Rig", withExtension: nil),
            let data = try? Data(contentsOf: folder.appendingPathComponent("rig.json")),
            let m = try? JSONDecoder().decode(Manifest.self, from: data),
            let table = image(folder, "table"), m.table.count == 2, m.extent.count == 4,
            let tape = path(m.tapePath)
        else { return nil }
        let names = m.cuts.keys.sorted()
        var images = [CGImage?](repeating: nil, count: names.count)
        images.withUnsafeMutableBufferPointer { out in
            let slots = UncheckedBuffer(base: out)
            DispatchQueue.concurrentPerform(iterations: names.count) { i in
                slots.base[i] = image(folder, names[i])
            }
        }
        var cuts: [String: Cut] = [:]
        for (name, image) in zip(names, images) {
            guard let image, let r = m.cuts[name], r.count == 4 else { return nil }
            cuts[name] = Cut(image: image, rect: CGRect(x: r[0], y: r[1], width: r[2], height: r[3]))
        }
        return RigArt(
            size: CGSize(width: m.table[0], height: m.table[1]),
            extent: CGRect(x: m.extent[0], y: m.extent[1], width: m.extent[2], height: m.extent[3]),
            table: table, cuts: cuts,
            knobs: Dictionary(
                uniqueKeysWithValues: m.knobs.compactMap { name, v in
                    RigKnob(rawValue: name).map { ($0, spot(v)) }
                }),
            keys: m.keys.sorted { $0.key < $1.key }.compactMap { name, v in
                RigKey.named[name].map { ($0, name, spot(v)) }
            },
            spots: m.spots.mapValues(spot), tape: tape)
    }

    private struct UncheckedBuffer: @unchecked Sendable {
        let base: UnsafeMutableBufferPointer<CGImage?>
    }

    private static func spot(_ v: [CGFloat]) -> Spot {
        let half = v.count > 3 ? v[3] : 0
        return Spot(
            at: CGPoint(x: v[0], y: v[1]), tilt: v[2] * .pi / 180,
            half: CGSize(width: half, height: v.count > 4 ? v[4] : half))
    }

    private static func image(_ folder: URL, _ name: String) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(
            folder.appendingPathComponent(name + ".webp") as CFURL, nil)
        else { return nil }
        return CGImageSourceCreateImageAtIndex(
            source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
    }

    /// `M x y L x y C x y x y x y Z`, which is all the tape needs.
    static func path(_ text: String) -> CGPath? {
        let path = CGMutablePath()
        let scanner = Scanner(string: text)
        func point() -> CGPoint? {
            guard let x = scanner.scanDouble(), let y = scanner.scanDouble() else { return nil }
            return CGPoint(x: x, y: y)
        }
        while !scanner.isAtEnd {
            switch scanner.scanCharacter() {
            case "M":
                guard let p = point() else { return nil }
                path.move(to: p)
            case "L":
                guard let p = point() else { return nil }
                path.addLine(to: p)
            case "C":
                while let a = point() {
                    guard let b = point(), let p = point() else { return nil }
                    path.addCurve(to: p, control1: a, control2: b)
                }
            case "Z": path.closeSubpath()
            default: return nil
            }
        }
        return path.isEmpty ? nil : path
    }

    // MARK: What is under the hand

    enum Target: Equatable {
        case knob(RigKnob)
        case key(RigKey)
    }

    /// What is at `p` on the table: a button before a knob, the nearest
    /// first. A small thing takes a little more room than it is drawn.
    func target(at p: CGPoint) -> Target? {
        func away(_ s: Spot, round: Bool) -> CGFloat {
            let dx = p.x - s.at.x, dy = p.y - s.at.y
            let x = cos(s.tilt) * dx + sin(s.tilt) * dy, y = -sin(s.tilt) * dx + cos(s.tilt) * dy
            if round { return hypot(x, y) / max(s.half.width, 14) }
            return max(abs(x) / (s.half.width + 2), abs(y) / (s.half.height + 2))
        }
        let key = keys.map { ($0.key, away($0.spot, round: false)) }.min { $0.1 < $1.1 }
        if let key, key.1 <= 1 { return .key(key.0) }
        let knob = knobs.map { ($0.key, away($0.value, round: true)) }.min { $0.1 < $1.1 }
        if let knob, knob.1 <= 1 { return .knob(knob.0) }
        return nil
    }
}
