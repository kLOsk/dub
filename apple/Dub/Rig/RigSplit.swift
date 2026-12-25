//
//  RigSplit.swift
//  Dub
//
//  The decks and the library beside the DUB FX table. The first child is
//  the surface, the second, when there is one, the table: on the side of
//  the deck it stands for, at the picture's own shape, and never so wide
//  that the playing deck loses its controls. One child or two, the surface
//  stays the same view, so putting the rig up rebuilds nothing.
//

import SwiftUI

struct RigSplit: Layout {
    /// The deck that is the rig; `nil` when none is.
    let side: DeckSide?

    /// The picture's size, in points (`rig.json`).
    static let table = CGSize(width: 605, height: 872)
    /// What the playing deck, both strips and the gutter need.
    static let surfaceMinWidth =
        DubLayout.performanceDeckColumnMinWidth + stripsWidth

    /// Both strips, the gutter and the two hairlines.
    static let stripsWidth =
        DubLayout.performanceWaveformWidthCap * 2 + DubLayout.phaseMeterGutterWidth + 2

    static func tableWidth(in size: CGSize) -> CGFloat {
        let shape = (size.height * table.width / table.height).rounded(.down)
        return max(0, min(shape, size.width - surfaceMinWidth))
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions(by: CGSize(width: 1440, height: 872))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let surface = subviews.first else { return }
        let beside = side != nil && subviews.count > 1 ? Self.tableWidth(in: bounds.size) : 0
        let left = side == .a ? beside : 0
        surface.place(
            at: CGPoint(x: bounds.minX + left, y: bounds.minY), anchor: .topLeading,
            proposal: ProposedViewSize(width: bounds.width - beside, height: bounds.height))
        guard subviews.count > 1 else { return }
        subviews[1].place(
            at: CGPoint(x: side == .a ? bounds.minX : bounds.maxX - beside, y: bounds.minY),
            anchor: .topLeading, proposal: ProposedViewSize(width: beside, height: bounds.height))
    }
}
