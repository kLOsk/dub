//
//  GuideCrate.swift
//  Dub
//

import SwiftUI

/// The record crate: a bin for every place there is music, full when Dub
/// reads from it. It is drawn twice, full and empty, and each bin shows its
/// own slice of one of them.
struct GuideCrate: View {
    let art: GuideArt
    let bins: [GuideMusic.Bin]
    let onSwitch: (ImportedSourceKind, Bool) -> Void
    let onFolder: () -> Void

    var body: some View {
        let plates = art.places?.crate.map { CGPoint(x: $0.plate[0], y: $0.plate[1]) } ?? []
        ZStack(alignment: .topLeading) {
            art.picture("crate-empty")
            ForEach(Array(zip(bins, plates).enumerated()), id: \.offset) { i, pair in
                art.picture("crate-full")
                    .mask(alignment: .leading) {
                        let slice = Self.slice(i, of: plates.map(\.x))
                        Rectangle()
                            .frame(width: slice.upperBound - slice.lowerBound)
                            .offset(x: slice.lowerBound)
                    }
                    .opacity(pair.0.isFull ? 1 : 0)
                    .animation(.easeOut(duration: 0.2), value: pair.0.isFull)
                    .accessibilityHidden(true)
            }
            ForEach(Array(zip(bins, plates).enumerated()), id: \.offset) { _, pair in
                GuidePlate(bin: pair.0, onSwitch: onSwitch, onFolder: onFolder)
                    .position(pair.1)
            }
        }
        .frame(width: GuideArt.size.width, height: GuideArt.size.height)
    }

    /// Halfway to its neighbours, and to the picture's edge at either end.
    static func slice(_ i: Int, of plates: [CGFloat]) -> Range<CGFloat> {
        let left = i == 0 ? 0 : (plates[i - 1] + plates[i]) / 2
        let right = i == plates.count - 1 ? GuideArt.size.width : (plates[i] + plates[i + 1]) / 2
        return left..<right
    }
}
