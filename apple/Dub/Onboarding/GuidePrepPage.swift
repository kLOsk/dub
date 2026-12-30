//
//  GuidePrepPage.swift
//  Dub
//

import SwiftUI

struct GuidePrepPage: View {
    let art: GuideArt
    let box: String?

    var body: some View {
        GuidePage(title: "No turntables yet", lead: GuidePrep.lead) {
            art.picture("prep")
                .accessibilityLabel("A laptop with Dub in Prep on its screen")
        } content: {
            GuideLines(lines: GuidePrep.lines(box: box))
        }
    }
}
