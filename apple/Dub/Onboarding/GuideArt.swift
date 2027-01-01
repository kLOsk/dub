//
//  GuideArt.swift
//  Dub
//

import SwiftUI

/// The welcome guide's pictures (`Resources/Guide`, drawn by
/// `tools/guide-art`) and where they go, in points of the 860 × 330 the
/// picture of a page is. Loaded when the guide opens and gone with it.
final class GuideArt: ObservableObject {
    static let size = CGSize(width: 860, height: 330)

    struct Places: Decodable {
        struct Deck: Decodable {
            /// Left, top, width, height.
            let table: [CGFloat]
            /// Where the arm turns.
            let pivot: [CGFloat]
        }
        struct Arm: Decodable {
            let size: [CGFloat]
            /// What of the arm's picture goes on the pivot, 0…1.
            let anchor: [CGFloat]
            /// Degrees, needle up and needle on the record.
            let rest: Double
            let play: Double
        }
        struct Rig: Decodable {
            let a: Deck
            let b: Deck
            let mixer: [CGFloat]
            let arm: Arm
        }
        struct Bin: Decodable {
            /// The middle of its plate.
            let plate: [CGFloat]
        }
        let rig: Rig
        let crate: [Bin]
    }

    static let names = [
        "table-a", "table-b", "mixer", "arm", "ring", "remote", "crate-full", "crate-empty", "play", "prep",
    ]

    let places: Places?
    private let pictures: [String: NSImage]

    init(bundle: Bundle = .main) {
        let folder = bundle.url(forResource: "Guide", withExtension: nil)
        places = folder
            .flatMap { try? Data(contentsOf: $0.appendingPathComponent("guide.json")) }
            .flatMap { try? JSONDecoder().decode(Places.self, from: $0) }
        pictures = Dictionary(uniqueKeysWithValues: Self.names.compactMap { name in
            folder.flatMap { NSImage(contentsOf: $0.appendingPathComponent(name + ".webp")) }.map { (name, $0) }
        })
    }

    func picture(_ name: String) -> Image {
        Image(nsImage: pictures[name] ?? NSImage()).resizable().interpolation(.high)
    }
}
