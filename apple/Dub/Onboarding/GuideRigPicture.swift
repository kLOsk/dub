//
//  GuideRigPicture.swift
//  Dub
//

import SwiftUI

/// Two turntables and the DJ's own mixer. A turntable's needle goes down when
/// something arrives from it, and it lights up when that is timecode.
struct GuideRigPicture: View {
    let art: GuideArt
    let a: GuideRig.Deck
    /// `nil` where the interface has inputs for one deck.
    let b: GuideRig.Deck?

    var body: some View {
        ZStack(alignment: .topLeading) {
            if let rig = art.places?.rig {
                GuideTurntable(art: art, side: .a, deck: a, place: rig.a, arm: rig.arm)
                art.picture("mixer").placed(rig.mixer)
                GuideTurntable(art: art, side: .b, deck: b ?? GuideRig.Deck(), place: rig.b, arm: rig.arm)
                    .opacity(b == nil ? 0.35 : 1)
            }
        }
        .frame(width: GuideArt.size.width, height: GuideArt.size.height, alignment: .topLeading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Two turntables with a timecode record each, and a mixer between them")
    }
}

extension View {
    /// At a place out of `guide.json`: left, top, width, height.
    func placed(_ place: [CGFloat]) -> some View {
        frame(width: place[2], height: place[3]).offset(x: place[0], y: place[1])
    }
}
