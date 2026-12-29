//
//  PerformanceView.swift
//  Dub
//
//  Top-level performance layout per PRD §9.2.
//
//  Layout (top → bottom):
//
//      ┌─ status strip ──────────────────────────────────────────┐
//      │ DUB · 48.0 kHz · LIVE         21:47   🔋 87%             │
//      ├──────────────────────────────┬──────────────────────────┤
//      │ deck A header (3 rows in     │ deck B header            │
//      │ File mode — adds track-time) │                          │
//      ├──────────────────────────────┼──────────────────────────┤
//      │                              │                          │
//      │  Metal waveform A            │  Metal waveform B        │
//      │  (or idle pane if A          │  (or idle pane if B      │
//      │   offline)                   │   offline)               │
//      │                              │                          │
//      │   playhead at 25 % from top, deck-tinted hairline       │
//      │                                                         │
//      ├─ global rack bar: sampler · siren → A ──────────────────┤
//      ╞═ draggable divider ═════════════════════════════════════╡
//      ├─ library / FS browser (M10.5b) ─────────────────────────┤
//      └─────────────────────────────────────────────────────────┘
//
//  The rack bar holds the three racks that were never per-deck: one
//  siren keymap firing the focused deck, and two four-slot tables whose
//  slots each carry their own target deck. Prep omits it — its siren
//  has a section in `PrepRack` and its vertical budget is the
//  tightest on either surface.
//
//  M10.5b deck panes accept Finder-drop URLs onto each pane,
//  surface a 200 ms red overlay when a load fails because the target
//  deck is currently playing (PRD §5.5 + §6.4), and render the Metal
//  waveform whenever the deck is *either* live Thru *or* has a File
//  track loaded — not just when Thru is capturing.
//

import SwiftUI
import UniformTypeIdentifiers
import DubCore

/// Top-level performance surface. Driven by `WaveformAppModel`.
struct PerformanceView: View {

    @ObservedObject var model: WaveformAppModel
    /// The map — observed so a rebind re-reads every printed cap.
    @ObservedObject private var keymap = DubKeymapStore.shared
    @ObservedObject private var midi: MidiDesk
    /// Callback the status-strip gear button hits to open the
    /// Preferences sheet — owned by `MainView`, passed down so
    /// `PerformanceView` itself stays free of sheet bindings.
    let openPreferences: () -> Void
    /// Callback the status-strip wordmark hits to open the About
    /// sheet — also owned by `MainView`.
    let openAbout: () -> Void
    /// Set while a crash report waits for an answer (`CrashDesk`).
    let openCrashReport: (() -> Void)?
    /// Set while there is a new version (`UpdateDesk`).
    let openUpdate: (() -> Void)?

    /// The decks and the sampler, observed by the whole surface; the
    /// library and the root do not, which is what the split
    /// (ModelStores.swift) was for.
    ///
    /// It was `DeckScope` regions at first, and on the rig the surface
    /// went stale — a mode switch seconds late, knobs doing nothing
    /// visible, the rack bar's fold jumping and slow (2026-09-26). A scope
    /// holds a closure that captured *this view as it was when the scope
    /// was built*: a deck change re-ran it with old values, and a change
    /// to this view's own state (`rackFolded`) never reached it, because
    /// SwiftUI cannot compare a closure and took the scope as unchanged.
    @ObservedObject private var deckStoreA: DeckStore
    @ObservedObject private var deckStoreB: DeckStore
    @ObservedObject private var samplerStore: SamplerStore

    init(
        model: WaveformAppModel, openPreferences: @escaping () -> Void,
        openAbout: @escaping () -> Void, openCrashReport: (() -> Void)? = nil,
        openUpdate: (() -> Void)? = nil
    ) {
        self.model = model
        self.openCrashReport = openCrashReport
        self.openUpdate = openUpdate
        self.openPreferences = openPreferences
        self.openAbout = openAbout
        _deckStoreA = ObservedObject(wrappedValue: model.deckStoreA)
        _deckStoreB = ObservedObject(wrappedValue: model.deckStoreB)
        _samplerStore = ObservedObject(wrappedValue: model.samplerStore)
        _midi = ObservedObject(wrappedValue: model.midi)
    }

    /// Map mode in the view tree (M18): `nil` when it is off, so every
    /// `.mappable` control is exactly what it was.
    private var mapping: DubMapping? {
        guard model.mapMode else { return nil }
        return DubMapping(
            armed: model.mapArmed, revision: keymap.revision,
            arm: { model.armForMapping($0) },
            hasMidi: !midi.devices.isEmpty, learned: midi.learned, flip: { midi.flip($0) })
    }

    var body: some View {
        let _ = LibraryListTiming.windowBody()
        #if DEBUG
        let _ = DebugTrace.printChanges ? Self._printChanges() : ()
        #endif
        surface
            .environment(\.dubMapping, mapping)
    }

    private var surface: some View {
        VStack(spacing: 0) {
            statusStrip
            RigSplit(side: rigSide) {
                decksAndLibrary
                if let rigSide { rigTable(side: rigSide) }
            }
        }
        .background(DubColor.surface0)
        .overlayPreferenceValue(LibraryPlacementKey.self) { placement in
            library(in: placement)
        }
        .onChange(of: model.deckTrackIds) { _ in lowerLibrary() }
        .onChange(of: browseActive) { active in if !active { libraryRaised = false } }
        .onAppear { installBrowseMonitor() }
        .onDisappear { removeBrowseMonitor() }
        .onChange(of: filterBarCollapsed) { collapsed in
            if collapsed { rackOpenedOverFilter = false }
        }
        .onPreferenceChange(DeckColumnHeightKey.self) { height in
            // Whole points, and only when it really moved: this feeds the
            // layout that produced it.
            let rounded = height.rounded(.up)
            if abs(rounded - deckColumnHeight) >= 1 { deckColumnHeight = rounded }
        }
    }

    private var decksAndLibrary: some View {
        VStack(spacing: 0) {
            deckHeaders
            Rectangle().fill(DubColor.divider).frame(height: 1)
            DeckLibrarySplit(
                mode: model.engineMode,
                deckChrome: deckChromeHeight,
                deckChromeBudget: hasRackBar ? DubLayout.rackBarHeight + 1 : 0,
                deckMinimum: model.engineMode == .prep
                    ? DubLayout.prepRegionMinHeight + prepRipLaneHeight
                    : max(deckColumnHeight, DubLayout.waveformMinHeight)
            ) { _ in
                VStack(spacing: 0) {
                    waveformRegion
                    // Prep gets no rack bar. Its vertical budget is the
                    // tightest on either surface, its siren has its own
                    // column, and the 100 pt this slot used to cost it
                    // went to "Coming soon" cards for two features that
                    // had already shipped.
                    if hasRackBar {
                        Rectangle().fill(DubColor.divider).frame(height: 1)
                        GlobalRackBar(
                            state: rackBarState, callbacks: rackBarCallbacks,
                            folded: rackShownFolded, onFold: toggleRackFold)
                    }
                }
            } library: {
                // A slot, not the library: the library is drawn once, over
                // the surface, so browse mode can raise it without
                // rebuilding it — selection, scroll and search survive.
                Color.clear.anchorPreference(key: LibraryPlacementKey.self, value: .bounds) {
                    LibraryPlacement(slot: $0)
                }
            }
        }
    }

    /// The library itself, over the slot the surface left for it.
    private func library(in placement: LibraryPlacement) -> some View {
        GeometryReader { geo in
            if let slot = placement.slot {
                let rect = geo[slot]
                let top = Self.libraryTop(
                    slotTop: rect.minY,
                    overviewBottoms: placement.overviewBottoms.map { geo[$0].y },
                    raised: libraryRaised && browseActive)
                ZStack(alignment: .topLeading) {
                    // Under a controller's picture it stays as it is, for
                    // when MAP is off again.
                    if model.pictured != nil {
                        ControllerMapView(model: model, mapper: model.mapper, session: model.controllerSession)
                            .frame(width: rect.width, height: rect.height)
                            .padding(.leading, rect.minX)
                            .padding(.top, rect.minY)
                    }
                    LibraryView(model: model, libraryModel: model.libraryModel)
                        .opacity(model.pictured == nil ? 1 : 0)
                        .allowsHitTesting(model.pictured == nil)
                        .accessibilityHidden(model.pictured != nil)
                        .overlay(alignment: .top) {
                            if top < rect.minY {
                                Rectangle().fill(DubColor.divider).frame(height: 1)
                            }
                        }
                        .shadow(color: .black.opacity(top < rect.minY ? 0.5 : 0), radius: 8, y: -2)
                        // Read directly, not as a preference: what the
                        // overlay of `overlayPreferenceValue` sets does
                        // not reach the surface, and the frame stayed
                        // zero — every click read as "outside".
                        .background(
                            GeometryReader { lib in
                                let frame = lib.frame(in: .global)
                                Color.clear
                                    .onAppear { libraryWindowFrame = frame }
                                    .onChange(of: frame) { libraryWindowFrame = $0 }
                            })
                        .frame(width: rect.width, height: max(0, rect.maxY - top))
                        .padding(.leading, rect.minX)
                        .padding(.top, top)
                }
            }
        }
    }

    // MARK: - Deck headers
    //
    // M11d.5: the header view tree gets the same `DeckDropTarget`
    // modifier the waveform pane uses, so dragging a file onto the
    // deck header lands the same load the user would get dropping
    // on the strip itself. Pre-fix the drop was on the 80 px
    // waveform column only, which the user reported as "I keep
    // missing the strip — drag should also accept on the header".

    /// **Prep only.** Performance's header band is gone — its contents
    /// moved into `DeckColumn`, beside each waveform instead of above
    /// both. That band was 108 pt of the vertical budget spent on two
    /// blocks of text and six numbers, on the surface where the strip's
    /// height is the whole point; see `DeckColumn`'s file comment.
    @ViewBuilder
    private var deckHeaders: some View {
        if model.engineMode == .prep {
            DeckHeader(side: .a,
                       state: headerState(side: .a),
                       callbacks: headerCallbacks(side: .a),
                       mirrored: false,
                       prepMode: true,
                       hidesTempoAndKey: model.ripPhase != .none,
                       tapSession: model.tapSession(for: .a),
                       liveEngine: model.engine,
                       liveDeckIdx: 0)
                .background(DubColor.divider)
                .modifier(DeckDropTarget(model: model, side: .a))
        }
    }

    // MARK: - Status strip

    private var statusStrip: some View {
        StatusStripContainer(
            engineVersion: engineVersion(),
            sampleRate: model.engine.sampleRate(),
            isRunning: model.isRunning,
            lastError: model.lastError,
            modeSwitch: modeSwitchState,
            onSelectMode: { surface in
                model.selectSurface(surface)
            },
            mapMode: model.mapMode,
            onToggleMap: { model.toggleMap() },
            connecting: model.engineStarts.connecting,
            awaitingMicrophone: model.awaitingInputPermission,
            interfaceLost: model.interfaceLost,
            // Performance only: Prep is prepared with the mouse and has
            // nothing to map, and recording less so (rig, 2026-09-26). But
            // for a controller nobody has mapped yet it is the way in.
            showsMap: model.ripPhase == .none && (model.engineMode == .timecode || model.boxToMap != nil),
            // Not during the music: a Dub that crashed mid-set is back for
            // the set.
            openCrashReport: model.hasMusic ? nil : openCrashReport,
            openUpdate: model.hasMusic ? nil : openUpdate,
            openPreferences: openPreferences,
            openAbout: openAbout)
    }

    /// PREP · REC · PERF, whenever vinyl recording is on. Gated on an
    /// input to record from, it vanished on a laptop with no interface —
    /// taking the way out of a recovered review with it (rig,
    /// 2026-09-25); REC now greys with the reason instead. Which moves
    /// are allowed mid-recording is `StudioSurfaceRules`.
    private var modeSwitchState: ModeSwitchState? {
        guard model.vinylRecordingEnabled else { return nil }
        return ModeSwitchState(
            current: model.studioSurface,
            showsPerf: !model.performanceDevices.isEmpty || model.interfaceLost != nil,
            disabled: model.surfaceDisabled)
    }

    // MARK: - Deck header derivation

    func headerState(side: DeckSide) -> DeckHeaderState {
        let enabled: Bool
        switch side {
        case .a: enabled = deckAEnabled
        case .b: enabled = deckBEnabled
        }
        let deck = (side == .a) ? model.deckA : model.deckB
        var header = DeckHeaderState.from(
            side: side,
            deckState: deck,
            engineRunning: model.isRunning,
            deckEnabled: enabled,
            thruMode: model.engineMode == .timecode && !model.isInternalMixer,
            isMaster: model.masterDeck == side,
            prepMode: model.engineMode == .prep || model.isInternalMixer)
        header.followChoiceOffered = model.followChoiceOffered && deck.loadedLibraryTrackId != nil
        return header
    }

    /// Deck headers are **never** mirrored. Real turntables aren't
    /// mirror images of each other, so neither are Dub's decks: both
    /// headers read identically left-to-right, so your eye always
    /// finds PITCH / BPM / KEY in the same place regardless of which
    /// deck you're looking at. (Pre-redesign, deck B was mirrored,
    /// which forced a left/right re-parse on every glance.)
    private func headerMirrored(side _: DeckSide) -> Bool {
        false
    }

    /// M10.6a Casual-Play transport callbacks for the deck header.
    /// Pure forwarders into the model — the header doesn't get a
    /// direct model reference, which keeps the view trivially
    /// snapshot-testable in M18.
    private func headerCallbacks(side: DeckSide) -> DeckHeaderCallbacks {
        DeckHeaderCallbacks(
            onPlay:    { model.play(side: side) },
            onPause:   { model.pause(side: side) },
            onPanicToggle: { model.panicToggle(side: side) },
            onTapBpm: {
                model.handleTapForGrid(side)
            },
            onDoubleBpm: {
                model.scaleLoadedDeckBpm(side: side, multiplier: 2.0)
            },
            onHalveBpm: {
                model.scaleLoadedDeckBpm(side: side, multiplier: 0.5)
            },
            onResetBpm: {
                model.resetLoadedDeckBeatGrid(side: side)
            },
            onToggleGridLocked: {
                model.toggleLoadedDeckGridLocked(side: side)
            },
            onSetGridFollow: { follow in
                model.setLoadedDeckGridFollow(side: side, follow: follow)
            },
            onToggleSteady: { model.toggleSteady(side: side) },
            onSetInternal: { model.setDeckInternal(side: side) },
            onSetTimecode: { model.setDeckTimecode(side: side) },
            onSetThru: { model.setDeckThru(side: side) })
    }

    // MARK: - Performance pad column

    /// Snapshot of the model for one deck's pad column, mirroring
    /// `headerState(side:)`. Both deck panes used to spell this out as
    /// a twenty-argument initialiser, written twice.
    /// The deck column's values. `headerState` is reused verbatim so the
    /// identity block, the readouts and the source switch cannot drift
    /// from what the header showed before it moved.
    func deckColumnState(side: DeckSide) -> DeckColumnState {
        let deck = (side == .a) ? model.deckA : model.deckB
        let parked = model.quickScratchParkedDeck(side)
        return DeckColumnState(
            side: side,
            header: DeckColumnHeader(
                headerState(side: side),
                suggestion: model.matchSuggestion(for: side)?.label,
                scratch: deck.quickScratch.map { scratch in
                    let host = scratch.doubledTo.map { $0 == .a ? model.deckA : model.deckB }
                    return ScratchBadge(
                        parkedTitle: scratch.parkedTitle,
                        parkedSecs: Int(deck.quickScratchParkedSecs.rounded(.down)),
                        // Only while the other deck still has the tune —
                        // a load over it there makes the ghost the truth.
                        playingOn: host?.sourceURL != nil && host?.sourceURL == parked?.sourceURL
                            ? scratch.doubledTo : nil,
                        stands: host?.isPlaying == false,
                        parkedLength: Int((parked?.durationSecs ?? 0).rounded(.down)))
                }),
            cues: (0..<DeckState.hotCueCount).map {
                CueSlotState(
                    index: $0, mark: deck.hotCues[$0],
                    legend: DubKeymap.legend(for: .deckCue(side, $0)))
            },
            cuesFrom: deck.hotCuesFrom,
            cueHit: deck.cueHit,
            activeLoopBeats: deck.activeLoopBeats,
            loopBeats: deck.loopBeats,
            loopEngaged: deck.loopActive,
            loopLegends: LoopEngine.Legends(
                toggle: DubKeymap.legend(for: .loopToggle(side)),
                half: DubKeymap.legend(for: .loopScale(side, double: false)),
                double: DubKeymap.legend(for: .loopScale(side, double: true))),
            echoEnabled: model.echoOutEnabled,
            echoEngaged: deck.echoDivision != nil,
            hasTrack: deck.hasTrack,
            isThru: deck.isThru,
            thruHasRecord: deck.thruHasRecord,
            thruInput: deck.isThru ? thruInputName(side) : nil,
            isPlaying: deck.isPlaying,
            scratch: (0..<SampleBank.quickScratchCount).map { pad in
                let slot = model.sampleBank.quickScratchSlot(pad: pad)
                return ScratchPadState(
                    pad: pad,
                    name: slot.flatMap { model.sampleBank.label($0) },
                    engaged: deck.quickScratch?.pad == pad,
                    legend: DubKeymap.legend(for: .quickScratch(side, pad)),
                    fault: slot.flatMap { model.sampleFaults[$0] },
                    cover: slot.flatMap { model.scratchCovers[$0] },
                    color: slot.flatMap { model.sampleBank.color($0) })
            },
            fxAvailable: model.dubFxAvailable && side == WaveformAppModel.dubFxSide,
            controllerPlays: model.isOnController ? deck.controllerPlays : nil,
            echoLegend: DubKeymap.legend(for: .echoOut(side)),
            record: scratchRecordState(deck))
    }

    /// EVERY TURN and TONE as the pad has them, so a press shows at once;
    /// the rest as the engine pressed it.
    private func scratchRecordState(_ deck: DeckState) -> ScratchRecordState? {
        guard let scratch = deck.quickScratch, let record = scratch.record else { return nil }
        let pad = model.sampleBank.pressing(scratch.slot)
        return ScratchRecordState(
            name: deck.trackTitle ?? "", pad: scratch.pad,
            color: model.sampleBank.color(scratch.slot),
            everyTurn: pad?.everyTurn ?? record.everyTurn, turns: Int(record.turns),
            semitones: pad?.tone ?? Int(record.semitones), soundSecs: record.soundSecs,
            line: model.scratchLineEnabled)
    }

    /// Where a THRU deck's record comes in, as the DJ patched it: the
    /// interface and the input pair (`SL 3 · IN 3+4`).
    private func thruInputName(_ side: DeckSide) -> String {
        let pair = (side == .a ? model.channelsAText : model.channelsBText)
            .replacingOccurrences(of: ",", with: "+")
            .replacingOccurrences(of: " ", with: "")
        let device = model.selectedInputDevice?.name ?? model.performanceDevices.first?.name
        return [device, pair.isEmpty ? nil : "IN \(pair)"].compactMap { $0 }.joined(separator: " · ")
    }

    /// Pure forwarders into the model, as with `headerCallbacks`. The
    /// source-control four are the header's own, so the switch keeps
    /// behaving exactly as it did in the band.
    func deckColumnCallbacks(side: DeckSide) -> DeckColumnCallbacks {
        let header = headerCallbacks(side: side)
        return DeckColumnCallbacks(
            onCue: { index, clear in
                model.handleHotCue(side, index: index, clear: clear)
            },
            onPreviewDown: { index in model.beginHotCuePreview(side, index: index) },
            onPreviewUp: { model.endHotCuePreview(side) },
            onRenameCue: { index in renameCue(index, side: side) },
            onColorCue: { index, token in
                let deck = (side == .a) ? model.deckA : model.deckB
                model.setHotCueLabel(
                    side, index: index,
                    name: deck.hotCues[index]?.name, color: token)
            },
            onLoop: { beats in model.handleLoopBeats(side, beats: beats) },
            onScaleLoop: { double in model.scaleLoop(side, double: double) },
            onExitLoop: { model.exitLoop(side) },
            onToggleLoop: { model.toggleLoop(side) },
            onEchoToggle: { model.toggleEchoOut(side) },
            onTapTempo: { model.tapBpm(side) },
            onDoubleBpm: { model.scaleLoadedDeckBpm(side: side, multiplier: 2.0) },
            onHalveBpm: { model.scaleLoadedDeckBpm(side: side, multiplier: 0.5) },
            onResetBpm: { model.resetLoadedDeckBeatGrid(side: side) },
            onToggleGridLocked: { model.toggleLoadedDeckGridLocked(side: side) },
            onSetGridFollow: { follow in
                model.setLoadedDeckGridFollow(side: side, follow: follow)
            },
            onSuggestion: { model.revealMatchSuggestion() },
            onScaleTempo: { factor in model.scaleThruTempo(side, by: factor) },
            onResetTempo: { model.resetThruTempo(side) },
            onScratch: { pad in model.toggleQuickScratch(side, pad: pad) },
            onRenameScratch: { pad in
                if let index = model.sampleBank.quickScratchSlot(pad: pad) { renameSample(index) }
            },
            onColorScratch: { pad, color in
                if let index = model.sampleBank.quickScratchSlot(pad: pad) {
                    model.sampleBank.setColor(color, for: index)
                }
            },
            // Select Internal *and* start playing, which is the
            // contract `SourceControlView` documents for the segment
            // ("Select Internal and start playing the loaded file").
            // `setDeckInternal` only sets the control mode, so on its
            // own the button selected a mode and left the deck sitting
            // there — indistinguishable from nothing happening.
            onSetInternal: {
                header.onSetInternal?()
                model.play(side: side)
            },
            onPause: header.onPause,
            onSetTimecode: { header.onSetTimecode?() },
            onSetThru: { header.onSetThru?() },
            onSetFx: { model.setDeckDubFx() },
            onControllerPlay: { model.pressControllerPlay(side: side) },
            onToggleKeyLock: { model.toggleKeyLock(side: side) },
            onToggleSteady: { model.toggleSteady(side: side) })
    }

    // MARK: - DUB FX

    /// The deck that is the DUB FX rig, on the surface that plays.
    var rigSide: DeckSide? { model.engineMode == .prep ? nil : model.dubFxDeck }

    /// The table (`Dub/Rig`), beside the decks and the library.
    @ViewBuilder
    private func rigTable(side: DeckSide) -> some View {
        let deck = side == .a ? model.deckA : model.deckB
        let header = headerCallbacks(side: side)
        RigTable(
            rig: model.rig,
            pads: sampleShelfState(output: nil).slots.map {
                RigLook.Pad(name: RigLook.Pad.tape($0.name), playing: $0.playing, missing: $0.fault != nil, legend: $0.legend)
            },
            sirenLegends: sirenPresetKeys,
            sirenDub: model.sirenDub,
            hands: rigHands,
            read: rigReading(side: side)
        ) {
            if model.isOnController {
                ControllerDeckSwitch(fx: true, onFx: { header.onSetTimecode?() })
            } else {
                SourceControlView(
                    status: .fx,
                    overridden: deck.controlOverridden,
                    isPlaying: deck.isPlaying,
                    side: side,
                    onInternal: {
                        header.onSetInternal?()
                        model.play(side: side)
                    },
                    onPause: header.onPause,
                    onTimecode: { header.onSetTimecode?() },
                    onThru: { header.onSetThru?() },
                    showFx: true)
                .fixedSize()
            }
        }
    }

    private var rigHands: RigHands {
        RigHands(
            press: { key in
                switch key {
                case .siren(let i): model.pressSiren(index: i)
                case .pad(let i): model.triggerSampler(i)
                case .source(let source): model.rig.choose(source)
                default: if let action = key.action { model.rigKey(action) }
                }
            },
            letGo: { key in
                if case .siren(let i) = key { model.letGoSiren(index: i) }
            },
            turn: { model.turn($0, to: $1) },
            reset: { knob in
                if knob == .sirenDub { model.setSirenDubOnRack(0) } else { model.rig.reset(knob) }
            },
            drop: { pad, url in model.setSampleSlot(pad, url: url) },
            rename: { renameSample($0) },
            unload: { model.clearSampleSlot($0) })
    }

    /// What moves by itself on the table, read straight off the engine.
    private func rigReading(side: DeckSide) -> () -> RigReading {
        let fx = side.ffiDeckIdx, record = (side == .a ? DeckSide.b : .a).ffiDeckIdx
        return { [engine = model.engine, rig = model.rig] in
            let state = engine.rigState(deckIdx: fx)
            // The record is another deck's output; the send and the mic come
            // in on this one's plugs.
            let input = rig.controls.source == .record
                ? engine.deckTelemetry(deckIdx: record).outputPeak
                : engine.deckTelemetry(deckIdx: fx).inputPeak
            return RigReading(
                wheels: [Double(state.wheelA), Double(state.wheelB)],
                echo: Double(state.echoLevel), springs: Double(state.tankLevel),
                input: Double(input), loopSecs: Double(state.loopSecs))
        }
    }

    func padsState(side: DeckSide, deckState: DeckState) -> PerformancePadsState {
        PerformancePadsState(
            // Performance still draws cues as numbered pads; its own
            // redesign is open. Positions only until then.
            cues: deckState.hotCues.map { $0?.positionSecs },
            activeLoopBars: deckState.activeLoopBars,
            isPlaying: deckState.isPlaying,
            loopEngaged: deckState.loopActive,
            loopInArmed: deckState.pendingLoopInSecs != nil,
            echoEnabled: model.echoOutEnabled,
            echoEngaged: deckState.echoDivision != nil)
    }

    /// Pure forwarders into the model, as with `headerCallbacks`.
    func padsCallbacks(side: DeckSide) -> PerformancePadsCallbacks {
        PerformancePadsCallbacks(
            onCue: { index, clear in
                model.handleHotCue(side, index: index, clear: clear)
            },
            onPreviewDown: { index in model.beginHotCuePreview(side, index: index) },
            onPreviewUp: { model.endHotCuePreview(side) },
            onLoop: { bars in model.handleLoop(side, bars: bars) },
            onLoopIn: { model.setLoopIn(side) },
            onLoopOut: { model.setLoopOut(side) },
            onExit: { model.exitLoop(side) },
            onEchoToggle: { model.toggleEchoOut(side) })
    }

    /// The rack bar folded to its one-line strip — "I am browsing now".
    /// Remembered across launches, like the library's filter bar.
    @Stored("dub.rackFolded") private var rackFolded: Bool = false

    // MARK: Browse mode

    /// Preferences ▸ Decks ▸ Browse mode: in Performance, a click in the
    /// library raises it over the deck controls, up to the track
    /// overviews; a load or a click outside it lowers it again.
    @Stored(Self.browseModeKey) private var browseMode = false
    static let browseModeKey = "dub.browseMode"
    @State private var libraryRaised = false
    /// The library's frame in window coordinates (top-left origin), for
    /// telling a click in it from a click elsewhere.
    @State private var libraryWindowFrame: CGRect = .zero
    @State private var browseMonitor: Any?

    private var browseActive: Bool { browseMode && model.engineMode != .prep }

    /// Where the library's top edge sits. Lowered, it is its slot under
    /// the rack bar. Raised, it climbs to just under the lowest track
    /// overview — the decks keep title, readouts and overview in view —
    /// and never below its own slot. With no overview drawn it stays put.
    static func libraryTop(slotTop: CGFloat, overviewBottoms: [CGFloat], raised: Bool) -> CGFloat {
        guard raised, let overview = overviewBottoms.max() else { return slotTop }
        return min(slotTop, (overview + DubSpacing.sm).rounded())
    }

    private func raiseLibrary() {
        guard browseActive, !libraryRaised else { return }
        // A switch, not a slide: a slide resizes the AppKit track table
        // on every frame, and it stuttered (rig, 2026-11-15).
        libraryRaised = true
    }

    private func lowerLibrary() {
        guard libraryRaised else { return }
        libraryRaised = false
    }

    /// Clicks are watched at the window, not with SwiftUI gestures: the
    /// track list is an AppKit table and takes its own mouse-downs, and
    /// the decks are full of buttons. The event is always passed on.
    private func installBrowseMonitor() {
        guard browseMonitor == nil else { return }
        browseMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { event in
            guard browseActive, let window = event.window, window === NSApp.mainWindow,
                  !(window is NSPanel), window.attachedSheet == nil,
                  let height = window.contentView?.bounds.height
            else { return event }
            let point = CGPoint(x: event.locationInWindow.x, y: height - event.locationInWindow.y)
            if libraryWindowFrame.contains(point) {
                raiseLibrary()
            } else {
                lowerLibrary()
            }
            return event
        }
    }

    private func removeBrowseMonitor() {
        if let browseMonitor { NSEvent.removeMonitor(browseMonitor) }
        browseMonitor = nil
    }
    /// The library's FILTER bar, read from the key `LibraryView` keeps.
    @Stored("libraryFilterBarCollapsed") private var filterBarCollapsed: Bool = false
    /// The DJ opened the rack while the filter has it folded. Session
    /// state, and dropped when the filter closes.
    @State private var rackOpenedOverFilter = false

    /// Whether the rack bar draws folded.
    ///
    /// An open FILTER folds it (2026-11-15): with both open a 13″ or 14″
    /// screen showed no track rows at all — the boxes take ~194 pt and
    /// the library had ~300 (`ReleaseScreenTests`). Browsing is when the
    /// rows matter, and folding gives back the bar's height. The DJ can
    /// still open it over the filter; that wins until the filter closes.
    static func rackIsFolded(stored: Bool, filterOpen: Bool, openedOverFilter: Bool) -> Bool {
        if stored { return true }
        return filterOpen && !openedOverFilter
    }

    private var rackShownFolded: Bool {
        Self.rackIsFolded(
            stored: rackFolded, filterOpen: !filterBarCollapsed,
            openedOverFilter: rackOpenedOverFilter)
    }

    /// The bar's fold button. Over an open filter it opens and closes
    /// the bar for this browse only; otherwise it is the remembered fold.
    private func toggleRackFold() {
        if !filterBarCollapsed && !rackFolded {
            rackOpenedOverFilter.toggle()
        } else {
            rackFolded.toggle()
        }
    }
    /// The deck columns' own height, as they report it
    /// (`DeckColumnHeightKey`) — what the deck region is cut to in
    /// Performance. Zero until the first layout.
    @State private var deckColumnHeight: CGFloat = 0

    /// Prep has the siren and the samples in columns of their own, the DUB
    /// FX table has them as boxes.
    private var hasRackBar: Bool { model.engineMode != .prep && rigSide == nil }

    /// Fixed chrome carried on the deck side of the divider.
    private var deckChromeHeight: CGFloat {
        guard hasRackBar else { return 0 }
        return (rackShownFolded ? DubLayout.rackBarFoldedHeight : DubLayout.rackBarHeight) + 1
    }

    // MARK: - Global rack bar

    /// Snapshot for the bar. The siren block is omitted in Prep, where
    /// the siren and its Expert panel already have their own column.
    private var rackBarState: GlobalRackBarState {
        let siren = model.sirenOutputState
        let sounding = siren.decks.contains {
            (($0 == .a) ? model.deckA : model.deckB).sirenState == 1
        }
        return GlobalRackBarState(
            siren: (model.sirenEnabled && model.engineMode != .prep)
                ? SirenRackState(
                    output: siren,
                    presetNames: model.sirenPresetLabels,
                    sounding: sounding,
                    lastShot: model.lastSirenShot,
                    dubMacro: model.sirenDub,
                    echoBeats: model.sirenEchoBeats,
                    legends: sirenPresetKeys)
                : nil,
            sampler: sampleShelfState(output: model.samplerOutputState))
    }

    /// The sampler as drawn on either surface: the bank's names over
    /// the engine's lamps. `output` is where the pads fire; Prep passes
    /// `nil` — one deck, no pill.
    private func sampleShelfState(output: RackOutputState?) -> SampleShelfState {
        let voices = model.samplerVoices
        return SampleShelfState(
            slots: (0..<SampleBank.count).map { index in
                let voice = voices.indices.contains(index) ? voices[index] : nil
                return SampleSlotState(
                    index: index,
                    name: model.sampleBank.label(index),
                    wave: model.sampleWaves[index] ?? [],
                    playing: voice?.playing ?? false,
                    progress: Double(voice?.progress ?? 0),
                    quickScratch: model.sampleBank.quickScratchTag(index),
                    legend: DubKeymap.legend(for: .sampler(index)),
                    fault: model.sampleFaults[index])
            },
            output: output)
    }

    private var sampleShelfCallbacks: SampleShelfCallbacks {
        SampleShelfCallbacks(
            onTrigger: { index in model.triggerSampler(index) },
            onStop: { index in model.stopSampler(index) },
            onDrop: { index, url in model.setSampleSlot(index, url: url) },
            onUnload: { index in model.clearSampleSlot(index) },
            onQuickScratch: { index, pad in model.sampleBank.setQuickScratch(pad, for: index) },
            onRename: { index in renameSample(index) },
            onOutput: { output in model.samplerOutput = output },
            onCut: { model.beginSampleCut() })
    }

    /// Name a sampler slot — on its SAMPLES tile and on any Quick
    /// Scratch pad it answers to. Same sheet as naming a cue; a blank
    /// name goes back to the filename, which the field shows as its hint.
    private func renameSample(_ index: Int) {
        guard let url = model.sampleBank.slot(index) else { return }
        let alert = NSAlert()
        alert.messageText = "Name sample \(index + 1)"
        alert.informativeText = url.lastPathComponent
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Cancel")
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 220, height: 24))
        field.stringValue = model.sampleBank.customName(index) ?? ""
        field.placeholderString = SampleBank.label(for: url)
        alert.accessoryView = field
        alert.window.initialFirstResponder = field
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        model.renameSampleSlot(index, to: field.stringValue)
    }

    /// Prep's surface, as values. Read fresh each render; nothing here
    /// holds the model, which is what lets `PrepRack` be snapshotted.
    private var prepRackState: PrepRackState {
        PrepRackState(
            cues: (0..<DeckState.hotCueCount).map {
                CueSlotState(
                    index: $0, mark: model.deckA.hotCues[$0],
                    legend: DubKeymap.legend(for: .deckCue(.a, $0)))
            },
            cuesFrom: model.deckA.hotCuesFrom,
            cueHit: model.deckA.cueHit,
            samples: prepSampleShelfState,
            hasTrack: model.deckA.hasTrack,
            isPlaying: model.deckA.isPlaying)
    }

    private var prepSampleShelfState: SampleShelfState {
        var shelf = sampleShelfState(output: nil)
        shelf.cutter = model.isCuttingSample ? .marking : model.canCutSample ? .ready : .off
        return shelf
    }

    private var prepRackCallbacks: PrepRackCallbacks {
        PrepRackCallbacks(
            onCue: { index, clear in model.handleHotCue(.a, index: index, clear: clear) },
            onPreviewDown: { index in model.beginHotCuePreview(.a, index: index) },
            onPreviewUp: { model.endHotCuePreview(.a) },
            onRenameCue: { index in renameCue(index) },
            onColorCue: { index, token in
                model.setHotCueLabel(
                    .a, index: index,
                    name: model.deckA.hotCues[index]?.name, color: token)
            },
            samples: sampleShelfCallbacks)
    }

    /// Name a cue. A sheet would be heavier than the gesture deserves —
    /// this is a one-field edit on a mark you just dropped — so it is an
    /// `NSAlert` with a text field, the same weight as Finder's rename.
    private func renameCue(_ index: Int, side: DeckSide = .a) {
        let deck = (side == .a) ? model.deckA : model.deckB
        guard let mark = deck.hotCues[index] else { return }
        let alert = NSAlert()
        alert.messageText = "Name cue \(index + 1)"
        alert.informativeText = "At \(CueTimecode.format(mark.positionSecs))."
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Cancel")
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 220, height: 24))
        field.stringValue = mark.name ?? ""
        field.placeholderString = "INTRO"
        alert.accessoryView = field
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        let trimmed = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        model.setHotCueLabel(
            side, index: index,
            name: trimmed.isEmpty ? nil : trimmed,
            color: mark.color)
    }


    /// The siren's output is resolved inside the model at the press
    /// rather than captured here, so a master switch between render and
    /// click routes the press to the deck that has focus *now* — the
    /// same discipline `KeyEventMonitorHost` uses.
    private var rackBarCallbacks: GlobalRackBarCallbacks {
        GlobalRackBarCallbacks(
            onSirenPress: { idx in model.pressSiren(index: idx) },
            onSirenLetGo: { idx in model.letGoSiren(index: idx) },
            onSirenDubMacro: { value in model.setSirenDubOnRack(value) },
            onSirenOutput: { output in model.sirenOutput = output },
            sampler: sampleShelfCallbacks)
    }

    // MARK: - Waveform region

    /// Centre region. **Two-deck modes** keep the §9.2 symmetric
    /// layout invariant (both deck panes side-by-side, idle
    /// placeholder when one deck has no source). **Prep mode**
    /// collapses to a single full-width deck-A pane — Prep mode
    /// is a single-deck shell (PRD §3.1 / M10.8); a phantom "OFF"
    /// deck-B pane is just noise.
    /// Centre region. **Two-deck modes** keep the §9.2 symmetric
    /// layout invariant (both deck panes side-by-side, idle
    /// placeholder when one deck has no source). **Prep mode**
    /// collapses to a single full-width deck-A pane — Prep mode
    /// is a single-deck shell (PRD §3.1 / M10.8); a phantom "OFF"
    /// deck-B pane is just noise.
    @ViewBuilder
    private var waveformRegion: some View {
        if model.engineMode == .prep {
            VStack(spacing: 1) {
                prepOverviewBand
                // Squeeze the waveform, never the controls. When the
                // region is short the strip gives up height first: a
                // shorter waveform on a prep surface is a graceful
                // degradation, an unreachable STOP button is not.
                deckPane(side: .a, deckIdx: 0, enabled: deckAEnabled)
                    .frame(
                        minHeight: DubLayout.waveformPrepMinHeight,
                        idealHeight: DubLayout.waveformPrepHeight,
                        maxHeight: DubLayout.waveformPrepHeight)
                prepPadBar
                    .layoutPriority(1)
            }
            .frame(minHeight: DubLayout.prepRegionMinHeight)
            .background(DubColor.divider)
        } else {
            // **One measurement, then fixed frames.** The deck column
            // used to be `maxWidth: .infinity` and the strip beside it
            // `layoutPriority(1)` with a cap, so SwiftUI negotiated the
            // split on every layout pass — and AppKit lays this window
            // out on every display cycle. With the column's contents
            // being what they now are, that negotiation cost 25 points
            // of CPU on an idle surface: measured 46 % flexible against
            // 19 % with the width pinned. Reading the pane width once
            // and handing both panes a resolved number makes the pass
            // arithmetic instead of a search.
            GeometryReader { geo in
                perfDeckRow(
                    columnWidth: rigSide == nil
                        ? Self.perfColumnWidth(paneWidth: geo.size.width)
                        : Self.columnWidthBesideRig(paneWidth: geo.size.width))
            }
            .background(DubColor.divider)
            .overlay {
                if let name = model.interfaceLost {
                    InterfaceLostPlate(
                        name: name, connecting: model.engineStarts.connecting,
                        onLeave: { model.leaveLostInterface() })
                }
            }
        }
    }

    /// Half of what the strips and the centre gutter do not take, never
    /// below the column's floor.
    /// Zoom is shared: two strips at different scales is a
    /// beatmatching aid that lies. Remembered across launches (Daniel,
    /// 2026-11-20) — but held here as `@State` and written to the
    /// defaults on the side, not read through `@AppStorage`: with that,
    /// a press on the zoom took over a second to show.
    @State private var waveZoomIndex = WaveformZoom.stored()

    /// Drives the zoom control's fade. The *strips* and the gutter
    /// between them count, not the deck columns either side — a
    /// control that appears while you are reading cue names is
    /// answering a question nobody asked.
    @State var waveformHovered = false

    /// Static so `ReleaseScreenTests` sizes its columns with this rule,
    /// not a copy of it.
    static func perfColumnWidth(paneWidth: CGFloat) -> CGFloat {
        let claimed = DubLayout.performanceWaveformWidthCap * 2
            + DubLayout.phaseMeterGutterWidth + 2
        return max(
            DubLayout.performanceDeckColumnMinWidth,
            ((paneWidth - claimed) / 2).rounded(.down))
    }

    /// With the rig up there is one column, and it has all of what the strips
    /// and the gutter leave.
    static func columnWidthBesideRig(paneWidth: CGFloat) -> CGFloat {
        max(DubLayout.performanceDeckColumnMinWidth, paneWidth - RigSplit.stripsWidth)
    }

    @ViewBuilder
    private func perfDeckRow(columnWidth: CGFloat) -> some View {
        // Top-aligned. A pane taller than the region is cut at its foot,
        // like a column; centred, the row grew to the tall pane and the
        // other deck sat halfway down it with its own foot cut off
        // (deck A under a DUB FX deck B, rig 2026-11-27).
        HStack(alignment: .top, spacing: 1) {
            deckPane(
                side: .a, deckIdx: 0, enabled: deckAEnabled,
                columnWidth: columnWidth,
                zoom: WaveformZoom.steps[waveZoomIndex])
            // Centre gutter: the phase meter (round 4, `PhaseMeter.swift`)
            // — Traktor's one-beat meter standing between the strips, a
            // mark for each deck on its own side, late above the
            // line. Tempo is matched by the header numbers and by the two
            // strips scrolling at one speed; this is for the last few
            // milliseconds. It replaced Stillpoint (round 3, kept in
            // docs/investigations/BEATMATCH-AID-STILLPOINT.md as history).
            //
            // The meter takes the gutter's full height and the zoom
            // control stands over its top end — a row above the canvas
            // would push the meter's line off the strips' playheads it
            // has to be collinear with. The gutter is the meter's own
            // width (36 pt), so the control is a column, not a row.
            PhaseMeterView(model: model)
                .frame(width: DubLayout.phaseMeterGutterWidth)
                .frame(maxHeight: .infinity)
                // Under the meter, the gutter's empty foot: what is
                // leaving the soundcard for each deck (`OutputMeter.swift`).
                .overlay { OutputMeterPair(engine: model.engine, fxDeck: rigSide) }
                .overlay(alignment: .top) {
                    // The one place both strips can see it, and out of
                    // the way of either.
                    WaveformZoomControl(
                        index: Binding(
                            get: { waveZoomIndex },
                            set: {
                                waveZoomIndex = WaveformZoom.clamped($0)
                                UserDefaults.standard.set(waveZoomIndex, forKey: WaveformZoom.storageKey)
                            }),
                        visible: waveformHovered)
                        .padding(.top, DubSpacing.sm)
                }
                // Above both panes, so the overhang is not clipped by
                // whichever sibling the stack draws later.
                .zIndex(1)
                // The gutter counts as "over the waveform" so the pointer
                // can travel to the control without dismissing it.
                .onHover { waveformHovered = $0 }
            deckPane(
                side: .b, deckIdx: 1, enabled: deckBEnabled,
                columnWidth: columnWidth,
                zoom: WaveformZoom.steps[waveZoomIndex])
        }
        // No `minHeight` here. `DeckLibrarySplit` assigns this region
        // an explicit height and owns the floor. A `minHeight` inside
        // an explicitly-framed parent reports and draws its minimum
        // regardless of the frame — which is precisely how the pad
        // column came to be painted over by the bar below it.
    }

    /// Prep-mode horizontal Track-Overview strip stacked above
    /// the playing waveform. Always rendered — when no track is
    /// loaded `TrackOverviewView`'s empty-state path draws the
    /// faint dashed midline placeholder, which keeps the
    /// `VStack` layout from jumping when a track loads.
    @ViewBuilder
    private var prepOverviewBand: some View {
        if model.ripPhase == .capture, let session = model.ripSession {
            // M26a — while a rip records, the overview slot shows the
            // live capture envelope instead of the (empty) deck-A
            // overview. Same wire format + decimator as the overview,
            // so the growing shape matches what review shows.
            RipLiveOverview(fetchEnvelope: { startIdx in
                session.envelopeExtend(startIdx: startIdx)
            })
        } else if Self.overviewEnabled {
            ZStack {
                TrackOverviewView(model: model, side: .a, deckIdx: 0,
                                  orientation: .horizontal,
                                  showsPlayed: model.ripPhase != .review)
                // M26a — split-marker editing over the loaded spill
                // during rip review. Shares the overview's fraction
                // grid (`OverviewLayout.endPadding`).
                if model.ripPhase == .review {
                    RipSplitMarkerOverlay(
                        markers: model.ripSplits.map {
                            RipMarkerUi(
                                id: $0.id, secs: $0.secs,
                                label: ripTrackNameStarting(atSecs: $0.secs))
                        },
                        durationSecs: ripSideDurationSecs,
                        trim: ripTrim,
                        dropoutSecs: model.ripStatus?.dropoutSecs ?? [],
                        callbacks: RipSplitOverlayCallbacks(
                            addSplit: { secs in model.addRipSplit(atSecs: secs) },
                            moveSplit: { id, secs in
                                model.moveRipSplit(id: id, toSecs: secs)
                            },
                            removeSplit: { id in model.removeRipSplit(id: id) },
                            audition: { secs in
                                model.ripAudition(fromSecs: secs - 3)
                            },
                            scrub: { secs in
                                model.seekDeck(side: .a, absoluteSecs: secs)
                            },
                            setSideStart: { secs in model.moveRipSideStart(toSecs: secs) },
                            setSideEnd: { secs in model.moveRipSideEnd(toSecs: secs) }))
                }
            }
            .frame(height: DubLayout.deckOverviewHeight)
        }
    }

    /// The name of the segment that starts at a marker, for the
    /// overview's label. Matched on the boundary rather than by index
    /// so a marker dragged past its neighbour still names the track it
    /// actually opens.
    private func ripTrackNameStarting(atSecs secs: Double) -> String {
        guard let seg = model.ripSegments.min(by: {
            abs($0.startSecs - secs) < abs($1.startSecs - secs)
        }), abs(seg.startSecs - secs) < 0.5 else { return "" }
        let title = seg.title ?? ""
        let artist = seg.artist ?? ""
        if title.isEmpty { return artist }
        return artist.isEmpty ? title : "\(artist) — \(title)"
    }

    /// Duration for the marker overlay: the **whole capture**, not the
    /// trimmed side. The axis has to span the lead-in and run-out for
    /// the shaded regions to be visible at all.
    ///
    /// Deck A's loaded spill once the audition load lands; until then
    /// the recorded length off the status. (The old fallback — the
    /// segment plan's end — is now the *trimmed* end, which would have
    /// hidden the run-out exactly while the decode was in flight.)
    private var ripSideDurationSecs: Double {
        if model.deckA.durationSecs > 0 { return model.deckA.durationSecs }
        if let elapsed = model.ripStatus?.elapsedSecs, elapsed > 0 { return elapsed }
        return model.ripSegments.last?.endSecs ?? 0
    }

    /// Length of the side that actually commits — the capture less the
    /// discarded lead-in and run-out. The review panel reports this
    /// while the overlay's axis spans the whole capture: two different
    /// numbers, and the panel must not overstate what it is about to
    /// write to disk.
    private var ripCommittedSideSecs: Double {
        guard let trim = ripTrim else { return ripSideDurationSecs }
        return max(0, trim.endSecs - trim.startSecs)
    }

    /// The side's bounds for the overlay, or `nil` when nothing is
    /// trimmed — a manual rip and every pre-trim session then render
    /// exactly as they did before, with no shade and no brackets.
    private var ripTrim: RipTrimUi? {
        guard let status = model.ripStatus else { return nil }
        let total = ripSideDurationSecs
        guard total > 0 else { return nil }
        let start = max(0, min(status.sideStartSecs, total))
        let end = min(total, max(status.sideEndSecs, start))
        guard start > 0.01 || end < total - 0.01 else { return nil }
        return RipTrimUi(startSecs: start, endSecs: end)
    }

    /// Prep-mode pad bar under the waveform. Prep is the prepare-and-
    /// **test** surface (PRD §3.1): the DJ sets markers and auditions
    /// them, so every control is clickable — usability, not a
    /// performance concern. The CUE row is live (click empty → set at
    /// playhead, click set → jump, ⇧-click → clear). The LOOP row is
    /// live too: each length pad (½/1/2/4 bar) triggers a grid-snapped
    /// reverse loop of the bars just heard, ✕ exits. Cues show as
    /// magenta markers and the loop as a green band on the overview +
    /// strip.
    @ViewBuilder
    private var prepPadBar: some View {
        Group {
            if showsRipReviewPanel {
                // M26a — rip review / encode replaces the pad rows
                // while the recorded side is split, tagged, imported.
                RipReviewPanel(
                    state: ripReviewPanelState,
                    callbacks: ripReviewPanelCallbacks)
                    .onAppear { model.refreshRipGenres() }
            } else {
                prepPadRows
            }
        }
        .padding(.horizontal, DubSpacing.lg)
        .padding(.vertical, DubSpacing.sm)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(DubColor.surface0)
    }

    /// Extra height the pad bar needs while the rip lane is showing.
    ///
    /// The bar used to absorb this in a `ScrollView`; without one the
    /// region has to actually ask for the space, or a capture would push
    /// the rack off its own surface. Rip is leaving Prep for its own
    /// surface, at which point this goes with it.
    private var prepRipLaneHeight: CGFloat {
        var extra: CGFloat = 0
        if model.ripRecoverable.first != nil { extra += 56 }
        if ripBarState != nil { extra += 56 }
        // The review panel replaces the pad rows and needs ~115 pt more
        // than they do; unasked for, its bottom was drawn under the
        // library (`test_ripReviewPanel_fitsThePrepRegion`).
        if showsRipReviewPanel {
            extra += max(0, RipReviewPanel.preferredHeight(rows: model.ripSegments.count)
                + 2 * DubSpacing.sm - DubLayout.prepPadBarMinHeight)
        }
        return extra
    }

    @ViewBuilder
    private var prepPadRows: some View {
        VStack(alignment: .leading, spacing: DubSpacing.sm) {
            // The rip lane spans all three columns and stays *above*
            // them. During a capture it carries the REC clock, the
            // level meter and STOP; burying STOP under ~200 pt of pads
            // inside a scroll view would be a reliability regression,
            // and `RipRecoveryBanner` is by its own contract offered
            // back before anything else in the rip surface.
            if let first = model.ripRecoverable.first {
                RipRecoveryBanner(
                    state: RipRecoveryBannerState(
                        recordedSecs: first.recordedSecs,
                        wasInterrupted: first.wasInterrupted,
                        others: model.ripRecoverable.count - 1),
                    onReview: { model.resumeRip(first) },
                    onDismiss: { model.dismissRecoverableRips() })
            }
            if let ripBarState {
                PrepRipBar(state: ripBarState, callbacks: ripBarCallbacks)
            }
            // No `ScrollView`. It was the escape hatch for the DS01E
            // Expert panel's ~250 pt of user-triggered content, and the
            // Expert panel left Prep with the rest of the FX. A scroll
            // view is greedy — it takes every pixel offered — so with
            // nothing left to expand it was silently claiming the space
            // below the rack and holding it empty, which is the gap the
            // three height re-measurements above kept failing to close.
            // The rack is a fixed height now; the bar sizes to it.
            PrepRack(state: prepRackState, callbacks: prepRackCallbacks)
        }
    }

    // MARK: - Vinyl rip state mapping (M26a)

    /// Review / encoding (and their terminal states) replace the pad
    /// rows with the review panel; a capture failure with nothing
    /// recorded stays in the compact bar.
    private var showsRipReviewPanel: Bool {
        switch model.ripPhase {
        case .review, .encoding, .done:
            return true
        case .failed:
            return !model.ripSegments.isEmpty
        case .none, .capture:
            return false
        }
    }

    /// `nil` hides the rip row entirely (feature off / no interface).
    private var ripBarState: PrepRipBarState? {
        switch model.ripPhase {
        case .none:
            // REC in the status strip is the way in; the lane's own
            // RIP VINYL pill would be a second one.
            return nil
        case .capture:
            // Armed vs recording comes straight from the FFI phase:
            // with auto-start the worker, not the button, decides when
            // the rip actually begins.
            return PrepRipBarState(
                phase: model.ripStatus?.phase == .armed ? .armed : .recording,
                elapsedSecs: model.ripStatus?.elapsedSecs ?? 0,
                levelPeak: model.ripStatus?.levelPeak ?? 0,
                levelRms: model.ripStatus?.levelRms ?? 0,
                clippedSecsAgo: model.ripStatus?.clippedSecsAgo,
                dropoutSecs: model.ripStatus?.dropoutSecs ?? [])
        case .failed:
            return PrepRipBarState(
                phase: .failed,
                errorMessage: model.ripStatus?.error ?? "Recording failed.")
        case .review, .encoding, .done:
            // The review panel owns these phases.
            return nil
        }
    }

    private var ripBarCallbacks: PrepRipBarCallbacks {
        PrepRipBarCallbacks(
            onRecord: { model.startRipCapture() },
            onStop: { model.stopRip() },
            onDismiss: { model.dismissRip() },
            onDiscard: { model.dismissRip() })
    }

    private var ripReviewPanelState: RipReviewPanelState {
        let mode: RipReviewPanelState.Mode
        switch model.ripPhase {
        case .encoding: mode = .encoding
        case .done:     mode = .done
        case .failed:   mode = .failed
        default:        mode = .review
        }
        let segments = model.ripSegments.map { seg in
            RipSegmentUi(
                index: seg.index,
                startSecs: seg.startSecs,
                endSecs: seg.endSecs,
                dropped: seg.dropped,
                title: seg.title ?? "",
                artist: seg.artist ?? "",
                album: seg.album ?? "",
                genre: seg.genre ?? "",
                year: seg.year.map(String.init) ?? "")
        }
        var dots: [RipJobDot] = []
        if let jobs = model.ripJobs, !jobs.perSegment.isEmpty {
            // M26b reports real per-segment progress, so a dot means
            // what it says: exactly the segment being encoded reads
            // amber, the ones behind it are still pending.
            dots = jobs.perSegment
                .sorted { $0.index < $1.index }
                .map { job in
                    switch job.state {
                    case .pending: return .pending
                    case .running: return .running
                    case .done:    return .done
                    case .failed:  return .failed
                    }
                }
        }
        let status: String?
        switch mode {
        case .encoding:
            status = "Encoding \(segments.count) track\(segments.count == 1 ? "" : "s")…"
        case .failed:
            status = model.ripStatus?.error ?? "Some tracks failed to import."
        case .review:
            // Say how the side ended when the operator wasn't the one
            // who ended it — otherwise a rip that stopped itself looks
            // indistinguishable from one that was cut short.
            switch model.ripStatus?.stopReason {
            case .silence:     status = "Side ended — stopped in the run-out."
            case .maxDuration: status = "Hit the 40-minute recording cap."
            case .inputLost:   status = "Input was lost — everything up to that point was kept."
            default:           status = nil
            }
        case .done:
            status = nil
        }
        return RipReviewPanelState(
            mode: mode,
            sideDurationSecs: ripCommittedSideSecs,
            trimmedSecs: max(0, ripSideDurationSecs - ripCommittedSideSecs),
            segments: segments,
            jobDots: dots,
            dropoutSecs: model.ripStatus?.dropoutSecs ?? [],
            overallStatus: status,
            recognition: model.ripRecognition,
            playingIndex: model.ripPlayingSegment,
            genres: model.ripGenres,
            metadataRevision: model.ripMetadataRevision,
            isResplit: model.ripIsResplit)
    }

    private var ripReviewPanelCallbacks: RipReviewPanelCallbacks {
        RipReviewPanelCallbacks(
            addSplitAtPlayhead: { model.addRipSplitAtPlayhead() },
            autoSplit: { model.autoSplitRip() },
            audition: { secs in model.ripAudition(fromSecs: secs) },
            setDropped: { index, dropped in
                model.setRipSegmentDropped(index: index, dropped: dropped)
            },
            togglePlay: { index in model.ripTogglePlaySegment(index: index) },
            setMetadata: { index, meta in
                model.setRipSegmentMetadata(
                    index: index,
                    title: meta.title.isEmpty ? nil : meta.title,
                    artist: meta.artist.isEmpty ? nil : meta.artist,
                    album: meta.album.isEmpty ? nil : meta.album,
                    genre: meta.genre.isEmpty ? nil : meta.genre,
                    year: Int32(meta.year.trimmingCharacters(in: .whitespaces)))
            },
            cancel: { model.cancelRip() },
            identify: { model.identifyRip() },
            applyRecognition: { model.applyRipRecognition() },
            encode: { model.confirmRip() },
            retry: { model.confirmRip() })
    }

}

/// Drops onto a deck. Applied to the deck pane as a whole — header,
/// waveform and column — so dragging onto any part of the deck lands
/// the load; pre-fix it was scoped to the 80 px waveform strip only,
/// which the user reported as "I keep missing the strip; the header
/// should also accept drops".
///
/// Two payloads:
///
/// * A **file URL** (Finder, or a library row) loads the track. In Prep
///   it auto-plays — the drag-to-play idiom from M10.5d. In Performance
///   the drop loads but does not start the deck: playback is driven by
///   the control vinyl (or an explicit Play press), and auto-playing
///   here engaged *user-initiated* Panic-Play, which ignored timecode
///   until the deck was paused — "load auto-starts internal play and
///   the record does nothing".
/// * The **other deck's identity** (`DeckDoubleDrag`) is an instant
///   double: this deck takes the other's tune at its playhead, the
///   same thing `⌘←` / `⌘→` do. Dragging the title onto the deck it is
///   already on does nothing.
///
/// `onDrop(of:)` rather than `dropDestination(for: URL.self)` because
/// one target has to take both payloads, and the deck drag is an
/// in-process string, not a `Transferable`.
struct DeckDropTarget: ViewModifier {
    let model: WaveformAppModel
    let side: DeckSide

    func body(content: Content) -> some View {
        content.onDrop(of: [.fileURL, .plainText], isTargeted: nil) { providers in
            let files = providers.filter {
                $0.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier)
            }
            if files.isEmpty,
               let text = providers.first(where: {
                   $0.hasItemConformingToTypeIdentifier(UTType.plainText.identifier)
               })
            {
                // Item loads complete off the main thread; the double is
                // dispatched back once the sentinel is read.
                text.loadObject(ofClass: NSString.self) { object, _ in
                    guard let from = DeckDoubleDrag.side(in: object as? String ?? ""),
                          from != side
                    else { return }
                    Task { @MainActor in model.instantDouble(toDeckB: side == .b) }
                }
                return true
            }
            guard let provider = files.first else { return false }
            provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                let url: URL?
                if let direct = item as? URL {
                    url = direct
                } else if let data = item as? Data {
                    url = URL(dataRepresentation: data, relativeTo: nil)
                } else {
                    url = nil
                }
                guard let url else { return }
                Task { @MainActor in
                    if await model.loadTrack(side: side, url: url), model.engineMode == .prep {
                        model.play(side: side)
                    }
                }
            }
            return true
        }
    }
}

/// The in-process drag a deck's identity block starts: `dubdeck:a` /
/// `dubdeck:b` as plain text, the way crates drag as `dubcrate:<id>`.
/// The other deck's drop target reads the side off it and doubles.
enum DeckDoubleDrag {
    private static let prefix = "dubdeck:"

    static func provider(for side: DeckSide) -> NSItemProvider {
        NSItemProvider(object: "\(prefix)\(side == .a ? "a" : "b")" as NSString)
    }

    /// What the drag carries under the pointer: the library's chip,
    /// ♪ Artist — Title, so a double looks like the load it is. With the
    /// drag on a clear layer there was nothing to picture, and the
    /// pointer's + went alone (Daniel, 2026-11-26).
    static func chip(artist: String?, title: String?) -> Image {
        Image(nsImage: LibraryDragChip.image(artist: artist, title: title ?? "—"))
    }

    /// The dragged deck, if `text` is the sentinel; `nil` for any other
    /// text that happens to land on a deck.
    static func side(in text: String) -> DeckSide? {
        guard text.hasPrefix(prefix) else { return nil }
        switch text.dropFirst(prefix.count) {
        case "a": return .a
        case "b": return .b
        default: return nil
        }
    }
}

#Preview("Performance — idle") {
    PerformanceView(
        model: WaveformAppModel(),
        openPreferences: {},
        openAbout: {})
        .frame(width: 1440, height: 900)
}


/// Where the library goes: its slot under the deck region, and the
/// track overviews' bottom edges browse mode raises it to.
struct LibraryPlacement {
    var slot: Anchor<CGRect>?
    var overviewBottoms: [Anchor<CGPoint>] = []
}

struct LibraryPlacementKey: PreferenceKey {
    static var defaultValue = LibraryPlacement()
    static func reduce(value: inout LibraryPlacement, nextValue: () -> LibraryPlacement) {
        let next = nextValue()
        value.slot = value.slot ?? next.slot
        value.overviewBottoms += next.overviewBottoms
    }
}
