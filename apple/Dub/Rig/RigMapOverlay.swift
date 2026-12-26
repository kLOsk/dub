//
//  RigMapOverlay.swift
//  Dub
//
//  Map mode over the DUB FX table: a ring and a cap on everything a key can
//  play, and with a MIDI controller plugged in on every knob. Nothing is
//  there when map mode is off.
//

import SwiftUI

struct RigMapOverlay: View {
    let art: RigArt
    @Environment(\.dubMapping) private var mapping

    private struct Place: Identifiable {
        var action: DubAction
        var rect: CGRect
        var id: String { action.id }
    }

    var body: some View {
        if let mapping {
            GeometryReader { geo in
                let fit = RigTableView.fit(art.size, in: geo.size)
                ForEach(places.filter { $0.action.canBeMapped(hasMidi: mapping.hasMidi) }) { place in
                    Color.black.opacity(0.25)
                        .frame(width: place.rect.width * fit.scale, height: place.rect.height * fit.scale)
                        .mappable(place.action)
                        .position(
                            x: fit.origin.x + place.rect.midX * fit.scale,
                            y: fit.origin.y + place.rect.midY * fit.scale)
                }
            }
        }
    }

    private static func capStandsAbove(_ key: RigKey) -> Bool {
        switch key {
        case .head, .tap: return true
        default: return false
        }
    }

    /// Every button with a key of its own, every knob, and Bass Bin's in two
    /// halves: a click down and a click up. A MIDI knob on either half takes
    /// the whole of it.
    private var places: [Place] {
        var all: [Place] = []
        for (key, _, spot) in art.keys {
            guard let action = key.action, !all.contains(where: { $0.action == action }) else { continue }
            let half = CGSize(width: max(spot.half.width, 13), height: max(spot.half.height, 11))
            // The beat keys are as small as the cap, which would cover the
            // ½ it is there to map: it stands above them.
            let above: CGFloat = Self.capStandsAbove(key) ? 12 : 0
            all.append(Place(
                action: action,
                rect: CGRect(
                    x: spot.at.x - half.width, y: spot.at.y - half.height - above,
                    width: half.width * 2, height: half.height * 2 + above)))
        }
        for knob in RigKnob.allCases where knob != .binStep {
            guard let spot = art.knobs[knob] else { continue }
            let half = CGSize(width: max(spot.half.width * 0.8, 13), height: max(spot.half.height * 0.8, 11))
            all.append(Place(
                action: .knob(knob),
                rect: CGRect(
                    x: spot.at.x - half.width, y: spot.at.y - half.height,
                    width: half.width * 2, height: half.height * 2)))
        }
        if let bin = art.knobs[.binStep] {
            let r = bin.half.width * 0.8
            all.append(Place(
                action: .fxBin(up: false),
                rect: CGRect(x: bin.at.x - r, y: bin.at.y - r / 2, width: r - 2, height: r)))
            all.append(Place(
                action: .fxBin(up: true),
                rect: CGRect(x: bin.at.x + 2, y: bin.at.y - r / 2, width: r - 2, height: r)))
        }
        return all
    }
}
