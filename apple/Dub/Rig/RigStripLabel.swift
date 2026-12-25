//
//  RigStripLabel.swift
//  Dub
//
//  What the rig's own strip is drawing, at its foot: the echo and where it
//  answers, HOLDING while the echo has the room, and CUE once the record's
//  channel is open again: from there a fader that is up is heard.
//

import DubCore
import SwiftUI

struct RigStripLabel: View {
    @ObservedObject var rig: RigStore

    static func words(_ controls: RigControls, held: Bool, change: RigChange) -> String {
        if change == .cueing { return "HOLDING · CUE" }
        if held || change == .holding { return "HOLDING" }
        return controls.on.contains(.roundTrip) ? "ECHO · " + controls.headsText : "FX"
    }

    var body: some View {
        let holding = rig.held || rig.change.holdsTheRoom
        Text(Self.words(rig.controls, held: rig.held, change: rig.change))
            .font(DubFont.caps)
            .tracking(0.8)
            .foregroundStyle(holding ? DubColor.textPrimary : DubColor.echo)
            .padding(.horizontal, DubSpacing.sm)
            .padding(.vertical, DubSpacing.xs)
            .background(holding ? DubColor.stateError : DubColor.surface0)
            .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
            .padding(.bottom, DubSpacing.md)
            .allowsHitTesting(false)
    }
}
