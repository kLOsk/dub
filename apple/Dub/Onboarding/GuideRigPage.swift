//
//  GuideRigPage.swift
//  Dub
//

import AVFoundation
import DubCore
import SwiftUI

/// Turntables on an interface. Reads the engine ten times a second, and only
/// while this page is up.
struct GuideRigPage: View {
    let model: WaveformAppModel
    @ObservedObject var interfaces: InterfaceDesk
    let device: AudioDeviceInfo
    let hearing: GuideRig.Hearing
    let isOpen: Bool
    let art: GuideArt
    let onAsk: (GuideLine.Ask) -> Void

    @State private var inputs: UInt32 = 0
    @State private var shown: InterfaceReport?

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.1)) { _ in
            let decks = isOpen ? (model.twoDeckMode ? [DeckSide.a, .b] : [.a]).map(read) : []
            page(rig(decks), levels: Dictionary(uniqueKeysWithValues: decks.map { ($0.side, $0.level) }))
        }
        .onAppear(perform: start)
        .onChange(of: isOpen) { _ in start() }
        .sheet(item: $shown) { InterfaceReportSheet(desk: interfaces, report: $0) }
    }

    private func page(_ rig: GuideRig, levels: [DeckSide: Double]) -> some View {
        GuidePage(title: "Your rig", lead: rig.lead) {
            GuideRigPicture(art: art, a: rig.a, b: rig.b)
        } content: {
            if rig.isRouted, inputs > 0 {
                VStack(alignment: .leading, spacing: 10) {
                    GuideRouting(model: model, device: device, inputs: inputs, rig: rig, levels: levels)
                    // One line has room under the channels, and Phase's is
                    // about playing.
                    if let phase = rig.phase {
                        phaseRow(phase)
                    } else if let offer = InterfaceOffer.State(interfaces, isTried: false), offer != .waiting {
                        InterfaceOffer(name: rig.name, state: offer) { shown = interfaces.report }
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: 20) {
                    GuideLines(lines: rig.lines, onAsk: onAsk)
                    rig.phase.map(phaseRow)
                }
            }
        }
    }

    private func phaseRow(_ phase: GuidePhase) -> some View {
        GuidePhaseRow(phase: phase) {
            for side in [DeckSide.a, .b] { try? model.engine.calibrateDeck(deckIdx: side.ffiDeckIdx) }
        }
    }

    // MARK: Reading

    private struct Reading {
        let side: DeckSide
        let deck: GuideRig.Deck
        let level: Double
    }

    private func read(_ side: DeckSide) -> Reading {
        let t = model.engine.deckTelemetry(deckIdx: side.ffiDeckIdx)
        return Reading(
            side: side,
            deck: GuideRig.Deck(
                check: .of(
                    hasInput: t.hasTimecodeInput, rms: max(t.inputRmsLeft, t.inputRmsRight), sourceClass: t.sourceClass, lockState: t.lockState),
                record: interfaces.heard[side]),
            level: GuideMeter.level(rms: t.inputRms))
    }

    private func rig(_ decks: [Reading]) -> GuideRig {
        let known = model.knownInterface(device)
        return GuideRig(
            name: known?.displayName ?? device.name,
            map: known == nil ? .none : known?.verified == true ? .tried : .untried,
            isMaybeController: isMaybeController, hearing: hearing, isOpen: isOpen,
            a: decks.first?.deck ?? .init(),
            b: isOpen && !model.twoDeckMode ? nil : decks.last { $0.side == .b }?.deck ?? .init())
    }

    private var isMaybeController: Bool { model.standIns.boxes[device.uid] != nil }

    /// An interface nobody has set up runs one deck on the first pair. The
    /// guide starts it with two where it has the channels, so both turntables
    /// have a meter to move.
    private func start() {
        inputs = isOpen ? model.inputChannelCount(device) : 0
        guard inputs > 0, !isMaybeController, model.knownInterface(device) == nil, !model.hasSavedRouting(device), !model.hasMusic,
              !model.deckA.hasTrack
        else { return }
        let routing = AudioRouting.starting(inputs: inputs, outputs: device.outputChannels)
        if routing != model.currentRouting(device) { model.setAudioRouting(routing, for: device) }
    }
}
