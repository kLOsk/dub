//
//  GuideControllerPage.swift
//  Dub
//

import SwiftUI

/// A controller in place of the rig: the picture MAP has, and its parts move
/// with the real one's.
struct GuideControllerPage: View {
    let model: WaveformAppModel
    @ObservedObject var mapper: ControllerMapper
    let controller: GuideController

    private static let u: CGFloat = 0.746

    var body: some View {
        GuidePage(title: "Your controller", lead: GuideController.lead) {
            ControllerPlate(state: ControllerPlateState(mapper), u: Self.u, motion: false)
                .allowsHitTesting(false)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("The controller, with what each part of it does")
        } content: {
            GuideLines(lines: controller.lines)
        }
        .onAppear { model.guideShowsController = true }
        .onDisappear { model.guideShowsController = false }
    }
}
