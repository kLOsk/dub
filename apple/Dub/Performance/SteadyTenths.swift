//
//  SteadyTenths.swift
//  Dub
//
//  The tenth a live number is printed to, held against flicker.
//

import Foundation

/// Rounds a live number to the tenth it is printed to, and keeps that
/// tenth while the number only trembles at the rounding edge.
///
/// Rounded plainly, a tempo resting at 127.95 turns the last digit over
/// with every thousandth it moves: on the first set that was half the
/// flicker of a steady deck's BPM (22 changes a minute, 10 without it;
/// `dub deck-replay`, 2026-12-21). So the digit changes when the number
/// is past the edge by `margin` — a hand on the fader is, at once — or
/// when plain rounding has said the same other tenth for `settleReads`
/// in a row. The second keeps it true: a pitch come to rest at +0.03
/// reads +0.0, not the +0.1 it came down through.
///
/// A class, so a readout's closure can hand it on between reads.
final class SteadyTenths {
    /// Past the rounding edge, in tenths.
    static let margin = 0.3
    /// Reads of the readout's ten a second (`LayerReadoutView`): 2 s.
    static let settleReads = 20

    private var shown: Double?
    private var other = 0.0
    private var otherReads = 0

    /// `value` to the tenth.
    func tenths(_ value: Double) -> Double {
        let scaled = value * 10
        let nearest = scaled.rounded()
        guard let held = shown, nearest != held else { return show(nearest) }
        if abs(scaled - held) > 0.5 + Self.margin { return show(nearest) }
        otherReads = nearest == other ? otherReads + 1 : 1
        other = nearest
        return otherReads >= Self.settleReads ? show(nearest) : held / 10
    }

    /// `value` to the tenth, for one that is known and does not tremble.
    static func nearest(_ value: Double) -> Double {
        (value * 10).rounded() / 10 + 0
    }

    /// The deck stopped, or has another track: nothing to hold on to.
    func forget() {
        shown = nil
        otherReads = 0
    }

    private func show(_ tenth: Double) -> Double {
        shown = tenth
        otherReads = 0
        return tenth / 10
    }
}
