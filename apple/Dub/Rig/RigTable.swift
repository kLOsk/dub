//
//  RigTable.swift
//  Dub
//
//  The DUB FX rig on the surface: the table with everything on it, the
//  deck's source switch in its corner, and in map mode the keys.
//

import DubCore
import SwiftUI

struct RigTable<Switch: View>: View {
    @ObservedObject var rig: RigStore
    let pads: [RigLook.Pad]
    let sirenLegends: [String?]
    let sirenDub: Double
    let hands: RigHands
    let read: () -> RigReading
    @ViewBuilder let sourceSwitch: Switch

    @State private var art: RigArt?

    private var look: RigLook {
        RigLook(
            controls: rig.controls, held: rig.held, change: rig.change, sirenDown: rig.sirenDown,
            sirenLegends: sirenLegends, sirenDub: sirenDub, pads: pads)
    }

    var body: some View {
        ZStack(alignment: .topLeading) {
            // The mat in the picture runs out into this very colour, so
            // the boxes stand on the app and not on a slab beside it.
            DubColor.surface0
            if let art {
                RigTableHost(art: art, look: look, hands: hands, read: read)
                    .transition(.opacity)
                RigMapOverlay(art: art)
            }
            sourceSwitch
                .padding(DubSpacing.lg)
        }
        .clipped()
        .task {
            guard art == nil else { return }
            let loaded = await RigArt.shared()
            withAnimation(.easeOut(duration: 0.25)) { art = loaded }
        }
    }
}

private struct RigTableHost: NSViewRepresentable {
    let art: RigArt
    let look: RigLook
    let hands: RigHands
    let read: () -> RigReading

    func makeNSView(context: Context) -> RigTableView {
        let view = RigTableView(art: art)
        updateNSView(view, context: context)
        return view
    }

    func updateNSView(_ view: RigTableView, context: Context) {
        view.hands = hands
        view.read = read
        view.apply(look)
    }
}
