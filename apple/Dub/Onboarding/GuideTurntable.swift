//
//  GuideTurntable.swift
//  Dub
//

import SwiftUI

/// A needle, or a Phase remote on the record and the needle up.
struct GuideTurntable: View {
    let art: GuideArt
    let side: DeckSide
    let deck: GuideRig.Deck
    let place: GuideArt.Places.Deck
    let arm: GuideArt.Places.Arm

    var body: some View {
        ZStack(alignment: .topLeading) {
            art.picture(side == .a ? "table-a" : "table-b").placed(place.table)
            art.picture("remote").placed(place.table)
                .opacity(deck.isPhase ? 1 : 0)
                .animation(.easeOut(duration: 0.25), value: deck.isPhase)
            art.picture("ring").placed(place.table)
                .opacity(deck.isRight ? 1 : 0)
                .animation(.easeOut(duration: 0.25), value: deck.isRight)
            tonearm
        }
    }

    private var isDown: Bool { deck.check.isDown && !deck.isPhase }

    private var tonearm: some View {
        art.picture("arm")
            .frame(width: arm.size[0], height: arm.size[1])
            .rotationEffect(
                .degrees(isDown ? arm.play : arm.rest), anchor: UnitPoint(x: arm.anchor[0], y: arm.anchor[1]))
            .offset(
                x: place.pivot[0] - arm.size[0] * arm.anchor[0],
                y: place.pivot[1] - arm.size[1] * arm.anchor[1])
            .animation(.easeInOut(duration: 0.5), value: isDown)
    }
}
