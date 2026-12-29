//
//  RigPart.swift
//  Dub
//
//  The parts of two turntables and a mixer, which a controller can stand in
//  for (PRD §5.6): what the picture in map mode has to click, and what the
//  engine calls them (`controllerLearn`).
//

import Foundation

struct RigPart: Hashable, Identifiable {
    enum Kind: String, CaseIterable {
        case wheel, play, cue, tempo, volume, high, mid, low, filter, phones, crossfader
    }

    let kind: Kind
    /// `nil` for the crossfader, which is on no deck.
    let side: DeckSide?

    static let crossfader = RigPart(kind: .crossfader, side: nil)
    static func on(_ side: DeckSide, _ kind: Kind) -> RigPart { RigPart(kind: kind, side: side) }

    /// All 21.
    static let all: [RigPart] =
        [DeckSide.a, .b].flatMap { side in Kind.allCases.filter { $0 != .crossfader }.map { on(side, $0) } }
        + [crossfader]

    /// The engine's name for it: `a.wheel`, `b.high`, `crossfader`.
    var id: String {
        guard let side else { return kind.rawValue }
        return (side == .a ? "a." : "b.") + kind.rawValue
    }

    init(kind: Kind, side: DeckSide?) { (self.kind, self.side) = (kind, side) }

    init?(id: String) {
        guard let part = Self.all.first(where: { $0.id == id }) else { return nil }
        self = part
    }

    /// What it is called.
    var name: String { kind == .phones ? "Headphones" : kind.rawValue.capitalized }

    /// The same with its deck: `Wheel A`.
    var whole: String { side.map { "\(name) \($0 == .a ? "A" : "B")" } ?? name }
}
