//
//  GuideRouting.swift
//  Dub
//

import DubCore
import SwiftUI

/// The routing of an interface the DJ sets up, in the guide. A pair another
/// deck has changes hands: with four inputs there is nowhere else to go.
struct GuideRouting: View {
    let model: WaveformAppModel
    let device: AudioDeviceInfo
    let inputs: UInt32
    let rig: GuideRig
    let levels: [DeckSide: Double]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(rig.b == nil ? [DeckSide.a] : [.a, .b], id: \.self) { side in
                GuideRoutingRow(
                    side: side, routing: routing, inputs: inputs, outputs: device.outputChannels,
                    level: levels[side] ?? 0, check: (side == .a ? rig.a : rig.b ?? .init()).check)
            }
        }
    }

    private var routing: Binding<AudioRouting> {
        Binding {
            model.currentRouting(device)
        } set: { wanted in
            let next = Self.swapped(wanted, from: model.currentRouting(device))
            guard next.problem(inputs: inputs, outputs: device.outputChannels) == nil else { return }
            model.setAudioRouting(next, for: device)
        }
    }

    /// The deck whose pair was taken gets the one that became free.
    static func swapped(_ wanted: AudioRouting, from now: AudioRouting) -> AudioRouting {
        guard wanted.twoDeck else { return wanted }
        var next = wanted
        if wanted.deckAIn == wanted.deckBIn {
            if wanted.deckAIn != now.deckAIn { next.deckBIn = now.deckAIn } else { next.deckAIn = now.deckBIn }
        }
        if wanted.deckAOut == wanted.deckBOut {
            if wanted.deckAOut != now.deckAOut { next.deckBOut = now.deckAOut } else { next.deckAOut = now.deckBOut }
        }
        return next
    }
}
