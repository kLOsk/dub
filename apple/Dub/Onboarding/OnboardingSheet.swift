//
//  OnboardingSheet.swift
//  Dub
//
//  The welcome guide. Three pages about what Dub is became a checklist that
//  reads the rig as it stands (2026-11-17), and that got pictures and four
//  steps (Daniel's drawing, 2026-12-30): the rig, the music, the keys, and
//  something to play.
//
//  The first step is where macOS is allowed to ask for the microphone, once
//  it has been said why; where an interface Dub does not know gets its
//  channels; and where a turntable lights up when its timecode arrives, so
//  the wiring is checked at home and not at the gig.
//
//  It can be left at any step, and is in Preferences (`.dubShowOnboarding`).
//  Finishing or skipping persists `dub.hasCompletedOnboarding`. A new
//  interface does not bring it back (Daniel, 2026-11-17).
//

import AVFoundation
import DubCore
import SwiftUI

struct OnboardingSheet: View {
    @ObservedObject var model: WaveformAppModel
    /// The guide is done or skipped. The host keeps the flag and closes it.
    var onFinish: () -> Void

    @StateObject private var art = GuideArt()
    @State private var step = GuideStep.rig
    @State private var hearing = Self.hearingNow

    static let manualURL = URL(string: "https://dub-3ccc829c.mintlify.site/first-set")!
    private static let microphoneSettings = URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")

    var body: some View {
        VStack(spacing: 0) {
            page
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            GuideFooter(step: step, go: { step = $0 }, finish: onFinish)
        }
        .frame(width: GuideArt.size.width, height: 624)
        .background(DubColor.surface0)
        .tint(DubColor.controlAccent)
        // Back from System Settings.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            hearing = Self.hearingNow
        }
    }

    @ViewBuilder
    private var page: some View {
        switch step {
        case .rig: rigPage
        case .music: GuideMusicPage(model: model, libraryModel: model.libraryModel, art: art)
        case .keys: GuideKeysPage()
        case .play: GuidePlayPage(model: model, rig: rig, art: art)
        }
    }

    @ViewBuilder
    private var rigPage: some View {
        if let device = model.engineMode == .timecode ? model.activeInterface : nil {
            if rig == .controller {
                GuideControllerPage(
                    model: model, mapper: model.mapper,
                    controller: GuideController(
                        name: device.name, isKnown: device.name == Flx2.device, sound: model.controllerSound(of: device)))
            } else {
                GuideRigPage(
                    model: model, interfaces: model.interfaces, device: device, hearing: hearing,
                    isOpen: model.isRunning, art: art, onAsk: answer)
                    .id(device.uid)
            }
        } else {
            GuidePrepPage(art: art, box: model.boxToMap)
        }
    }

    private var rig: OnboardingRig {
        guard model.engineMode == .timecode, let device = model.activeInterface else { return .none }
        return model.isController(device) ? .controller : .turntables
    }

    private func answer(_ ask: GuideLine.Ask) {
        switch ask {
        case .allowInput:
            // Opens the decks with the answer; asked again it only hears
            // what was answered.
            model.stopWaitingForGuide()
            model.ensureInputPermission { _ in hearing = Self.hearingNow }
        case .openMicrophoneSettings:
            Self.microphoneSettings.map { _ = NSWorkspace.shared.open($0) }
        }
    }

    private static var hearingNow: GuideRig.Hearing {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: return .allowed
        case .notDetermined: return .notAsked
        default: return .refused
        }
    }
}

#Preview {
    OnboardingSheet(model: WaveformAppModel(), onFinish: {})
}
