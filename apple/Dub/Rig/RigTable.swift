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
            DubColor.rigTable
            if let art {
                RigTableHost(art: art, look: look, hands: hands, read: read)
                RigMapOverlay(art: art)
            }
            sourceSwitch
                .padding(DubSpacing.lg)
        }
        .clipped()
        .task { if art == nil { art = await RigArt.shared() } }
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
