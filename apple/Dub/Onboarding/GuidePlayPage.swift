//
//  GuidePlayPage.swift
//  Dub
//

import DubCore
import SwiftUI

struct GuidePlayPage: View {
    @ObservedObject var model: WaveformAppModel
    @ObservedObject private var keymap = DubKeymapStore.shared
    let rig: OnboardingRig
    let art: GuideArt

    /// The tune Dub comes with, if the DJ still has it.
    @State private var tune: LibraryTrack?
    @State private var isLoaded = false

    init(model: WaveformAppModel, rig: OnboardingRig, art: GuideArt) {
        self.model = model
        self.rig = rig
        self.art = art
    }

    var body: some View {
        let play = GuidePlay(
            rig: rig, load: keymap.resolvedByAction[.loadSelection]?.legend,
            cue: keymap.resolvedByAction[.deckCue(.a, 0)]?.legend)
        GuidePage(title: "Play something", lead: play.lead) {
            GuideWays(art: art, ways: play.ways)
        } content: {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 16) {
                    if let tune { load(tune) }
                    Link(destination: OnboardingSheet.manualURL) {
                        Text("Your first set, in the manual")
                            .font(GuideFont.head)
                            .underline()
                            .foregroundStyle(DubColor.controlAccent)
                    }
                }
                .frame(height: 34)
                Text(play.small)
                    .font(GuideFont.text)
                    .lineSpacing(2)
                    .foregroundStyle(DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: 740, alignment: .leading)
            }
        }
        .task { tune = await model.ownTune() }
    }

    private func load(_ tune: LibraryTrack) -> some View {
        let place = rig == .none ? "" : " on deck A"
        return Button(isLoaded ? "“Speaker Box” is\(place.isEmpty ? " loaded" : place)" : "Load “Speaker Box”\(place)") {
            Task { isLoaded = await model.loadOwnTune(tune) }
        }
        .buttonStyle(DubButtonStyle(height: 34))
        .disabled(isLoaded || !model.isRunning)
    }
}
