//
//  SampleCutPane.swift
//  Dub
//
//  Prep's strip while a sample is cut: the same waveform, standing still,
//  with the piece on it. The only one of the cutter's views that knows the
//  engine and the model.
//

import DubCore
import SwiftUI

struct SampleCutPane: View {
    let model: WaveformAppModel
    @ObservedObject var cutter: SampleCutter
    let deck: DeckState

    @Environment(\.displayScale) private var displayScale

    var body: some View {
        VStack(spacing: 0) {
            GeometryReader { geo in
                if let cut = cutter.cut {
                    ZStack {
                        strip(cut)
                        pieceOver(cut)
                    }
                    .onScrollOrPinch(
                        scroll: { points in cutter.change { $0.pan(by: points) } },
                        pinch: { closer, x in
                            cutter.change { $0.zoom(in: closer, aroundX: x) }
                        })
                }
                Color.clear
                    .allowsHitTesting(false)
                    .onAppear { fit(geo.size.width) }
                    .onChange(of: geo.size.width) { width in fit(width) }
                    .onChange(of: displayScale) { scale in
                        cutter.change { $0.fit(width: geo.size.width, scale: scale) }
                    }
            }
            SampleCutBar(state: barState, callbacks: barCallbacks)
        }
        // Another track, another mode, the engine gone: whatever took the
        // strip away, there is nothing left to cut.
        .onChange(of: deck.sourceURL) { _ in model.endSampleCut(goBack: false) }
        .onDisappear { model.endSampleCut(goBack: false) }
    }

    private func fit(_ width: CGFloat) {
        cutter.change { $0.fit(width: width, scale: displayScale) }
    }

    /// Drawing all the while, though it stands still: a new strip has its
    /// beat lines only after some twenty frames, and a single one drawn as it
    /// appears comes out empty. It costs what a playing deck does.
    private func strip(_ cut: SampleCut) -> some View {
        WaveformView(
            engine: model.engine, deckIdx: 0,
            palette: model.palette, side: .a, orientation: .horizontal,
            continuouslyRendering: true,
            peaksGeneration: deck.peaksGeneration,
            timeAxisZoom: SampleCut.zooms[cut.zoomIndex],
            hotCues: deck.hotCues.compactMap { cue in
                cue.map { HotCueMarker(secs: $0.positionSecs, colorToken: $0.color) }
            },
            heldSecs: cut.heldSecs)
            .background(DubColor.waveformLane)
    }

    private func pieceOver(_ cut: SampleCut) -> some View {
        TimelineView(.animation(minimumInterval: 1.0 / 60.0, paused: !deck.isPlaying)) { _ in
            SampleCutOverlay(
                cut: cut,
                playheadSecs: deck.isPlaying
                    ? model.engine.positionSnapshot(deckIdx: 0).elapsedSecs : nil,
                callbacks: SampleCutCallbacks(
                    onChange: { edit in
                        cutter.change(edit)
                        model.loopTheCut()
                    },
                    onLetGo: { edge in model.cutChanged(edge) }))
        }
    }

    private var barState: SampleCutBarState {
        SampleCutBarState(
            isPlaying: deck.isPlaying,
            length: cutter.cut?.lengthText ?? "", beats: cutter.cut?.beatsText,
            keptName: cutter.keptName, isWriting: cutter.isWriting,
            canZoomIn: cutter.cut?.canZoomIn ?? false,
            canZoomOut: cutter.cut?.canZoomOut ?? false)
    }

    private var barCallbacks: SampleCutBarCallbacks {
        SampleCutBarCallbacks(
            onHear: { model.toggleCutHearing() },
            onZoom: { closer in cutter.change { $0.zoom(in: closer) } },
            onKeep: { model.keepCut() },
            onClose: { model.endSampleCut() })
    }
}
