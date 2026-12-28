//
//  DeckTempoHeader.swift
//  Dub
//
//  Tempo, key and pitch, over the strip they belong to (2026-12-25).
//
//  They stood in the deck column until then, a hand's width from the
//  waveforms the DJ matches them by. Over the two strips the two tempos are
//  the closest pair of numbers on the surface.
//
//  It lies *over* the strip's top rather than above it: the phase meter in
//  the gutter has to stay on the strips' play lines, and a row above them
//  would push both down. What it covers has already played.
//
//  The switches that hold a number sit on it (2026-12-26): the key is KEY
//  LOCK (`KeyLockChip`), and a tempo that wanders has STEADY beside it
//  (`SteadyChip`).
//

import DubCore
import SwiftUI

/// What the header draws, and no more: the deck column does not rebuild for
/// a tempo, nor this for a cue.
struct DeckTempoState: Equatable {
    var side: DeckSide
    /// For the picture a double carries under the pointer.
    var trackTitle: String?
    var trackArtist: String?
    var hasTrack: Bool
    /// The tempo the record is **playing at** — `DeckHeaderState.liveBpm`,
    /// the grid BPM scaled by the platter's pitch — to the tenth the
    /// readout prints. This was once the raw grid BPM, so pitching a deck
    /// moved PITCH and left BPM standing (rig, 2026-09-22).
    var bpm: Double?
    var key: String?
    var pitchTenths: Double?
    /// What the live BPM multiplies — the grid's tempo and the settled
    /// pitch it falls back to past the fader's band. Both move rarely; the
    /// live pitch itself is read by the layer.
    var baseBpm: Double?
    var tempoPitchPercent: Double?
    /// A THRU deck's tempo — the record's, tracked or tapped.
    var thruTempo: ThruTempoReadout?
    /// The BPM takes no taps while its grid is locked, and shows the
    /// padlock the Prep header does.
    var gridLocked: Bool
    /// The grid follows the band: the BPM and its padlock wear
    /// `DubColor.gridMoving`.
    var gridMoves: Bool
    var gridFollowWord: Bool?
    var followChoiceOffered: Bool
    /// Key lock and steadying, as the DJ set them.
    var keyLockOn: Bool
    var steadyOn: Bool
    /// A controller's fader says the tempo (PRD §5.6), so nothing is held
    /// back against a tremor, and a deck that stands shows it too.
    var fromFader = false
    /// A Quick Scratch record is on: a word has no tempo and no key, so there
    /// is only the pitch.
    var onScratchRecord = false

    /// A live record has no key to hold and no band to steady.
    var isThru: Bool { thruTempo != nil }
    var steadyOffered: Bool { !isThru && (gridMoves || steadyOn) }

    init(_ state: DeckHeaderState, side: DeckSide, hasTrack: Bool) {
        self.side = side
        self.hasTrack = hasTrack
        trackTitle = state.trackTitle
        trackArtist = state.trackArtist
        bpm = state.liveBpm.map { ($0 * 10).rounded() / 10 }
        key = state.key
        pitchTenths = state.pitchPercent.map { ($0 * 10).rounded() / 10 }
        baseBpm = state.bpm
        tempoPitchPercent = state.tempoPitchPercent
        thruTempo = state.thruTempo
        gridLocked = state.gridLocked
        gridMoves = state.followingGrid
        gridFollowWord = state.gridFollowWord
        followChoiceOffered = state.followChoiceOffered
        keyLockOn = state.keyLockOn
        steadyOn = state.steadyState != 0
    }
}

/// The engine as the live digits read it.
struct DeckTempoLive {
    let engine: DubEngine
    let deckIdx: UInt64

    /// `nil` unless the deck is playing — a paused deck publishes rate 0,
    /// which is not a pitch. A controller's fader always stands somewhere.
    func pitch(fromFader: Bool) -> Double? {
        guard fromFader || engine.positionSnapshot(deckIdx: deckIdx).isPlaying else { return nil }
        return engine.deckTelemetry(deckIdx: deckIdx).pitchPercent
    }
}

struct DeckTempoHeader: View {
    let state: DeckTempoState
    /// The engine, when there is one: BPM and pitch are then read off it on
    /// layers (`LayerReadout`) rather than rebuilt as `Text` on every tenth
    /// the platter moves. Previews and snapshots have none.
    var live: DeckTempoLive? = nil
    var callbacks = DeckColumnCallbacks()
    @ObservedObject var tapSession = TapSessionViewModel()
    /// The live digits' hold against flicker. State, so it outlives the
    /// closures, which are made anew whenever the state changes.
    @State private var bpmDigits = SteadyTenths()
    @State private var pitchDigits = SteadyTenths()

    /// The BPM's size, and the size it steps down to on a strip too narrow
    /// for it — in a window under about 1240 pt.
    static let bpmSize: CGFloat = 23
    static let narrowBpmSize: CGFloat = 20
    static let narrow: CGFloat = 104
    /// The padlock's place, which a tap run's count borrows.
    static let markWidth: CGFloat = 12
    /// What the rows keep clear of the strip's edges.
    static let edge: CGFloat = 5
    static let narrowEdge: CGFloat = 1

    var body: some View {
        GeometryReader { geo in
            let narrow = geo.size.width < Self.narrow
            VStack(spacing: 0) {
                Rectangle()
                    .fill(DubColor.deckTint(state.side))
                    .frame(height: 3)
                VStack(spacing: 0) {
                    if state.onScratchRecord {
                        HStack(spacing: 0) {
                            Spacer(minLength: 0)
                            pitch(size: narrow ? 17 : Self.narrowBpmSize, narrow: narrow)
                        }
                        .frame(height: 26)
                        Color.clear.frame(height: KeyLockChip.height)
                            .allowsHitTesting(false)
                    } else {
                        tempoRow(narrow: narrow)
                            .frame(height: 26)
                        secondRow(narrow: narrow)
                            .frame(height: KeyLockChip.height)
                    }
                }
                .padding(.horizontal, narrow ? Self.narrowEdge : Self.edge)
            }
            .frame(width: geo.size.width, height: geo.size.height, alignment: .top)
        }
        .frame(height: DubLayout.deckTempoHeight)
        .background {
            // Takes every press the numbers do not, so a hand that misses
            // the BPM does not scratch the strip underneath; and it is the
            // same handle for an instant double the deck's names are.
            DubColor.surface1
                .contentShape(Rectangle())
                .onDrag(if: state.hasTrack) {
                    DeckDoubleDrag.provider(for: state.side)
                } preview: {
                    DeckDoubleDrag.chip(artist: state.trackArtist, title: state.trackTitle)
                }
        }
        .accessibilityElement(children: .contain)
    }

    // MARK: - BPM

    /// STEADY's place is kept on every deck, so the two tempos stand alike
    /// whatever is on them. A strip too narrow for that has it only while it
    /// is offered, where the padlock was.
    private func tempoRow(narrow: Bool) -> some View {
        let size = narrow ? Self.narrowBpmSize : Self.bpmSize
        let keepsPlace = !narrow && (state.isThru ? state.thruTempo?.bpm : state.bpm) != nil
        return HStack(spacing: 0) {
            if state.steadyOffered {
                SteadyChip(on: state.steadyOn, action: callbacks.onToggleSteady)
            } else if keepsPlace {
                // The header's own ground, for its drag.
                Color.clear.frame(width: SteadyChip.size.width).allowsHitTesting(false)
            }
            if let thru = state.thruTempo {
                thruTempo(thru, size: size)
            } else {
                trackTempo(size: size, marked: !narrow || !state.steadyOffered)
            }
        }
    }

    /// The digits hang from the padlock's side, so `70.0` and `173.9` both
    /// sit about the strip's middle and the padlock never moves. With no
    /// tempo to show, the dash is in the middle. All of the row up to
    /// STEADY takes the tap.
    private func number(
        _ value: String?, size: CGFloat, tint: Color?, live: (() -> String?)?,
        mark: some View, marked: Bool = true
    ) -> some View {
        HStack(spacing: 0) {
            Spacer(minLength: 0)
            if value == nil {
                slot(nil, widest: "888.8", size: size, tint: nil, alignment: .center, live: nil)
            } else {
                slot(value, widest: "888.8", size: size, tint: tint, alignment: .trailing, live: live)
            }
            Spacer(minLength: 0)
            if value != nil, marked {
                mark.frame(width: Self.markWidth, alignment: .trailing)
            }
        }
        .frame(maxHeight: .infinity)
        .contentShape(Rectangle())
    }

    /// A loaded track's BPM is its own tap pad (Daniel, 2026-11-16): 1–2
    /// taps on the beat set the 1, 3 and more re-take the tempo. Fires on
    /// mouse-down — the tap is the moment, and a button's mouse-up lands it
    /// late. A locked grid takes no taps, but its right-click still reaches
    /// Unlock grid.
    private func trackTempo(size: CGFloat, marked: Bool) -> some View {
        number(
            state.bpm.map { String(format: "%.1f", $0) }, size: size,
            tint: state.gridMoves ? DubColor.gridMoving : nil,
            live: live.map { l in
                { [base = state.baseBpm, tempo = state.tempoPitchPercent, known = state.fromFader, digits = bpmDigits] in
                    let pitch = l.pitch(fromFader: known)
                    if pitch == nil { digits.forget() }
                    return DeckHeaderState.liveBpm(base: base, pitch: pitch, tempoPitch: tempo)
                        .map { String(format: "%.1f", known ? SteadyTenths.nearest($0) : digits.tenths($0)) }
                }
            },
            mark: trackMark, marked: marked)
            .onPressDown(enabled: state.bpm != nil && !state.gridLocked) { callbacks.onTapTempo() }
            .contextMenu {
                if !state.gridLocked, state.bpm != nil {
                    Button("2×", action: callbacks.onDoubleBpm)
                    Button("½", action: callbacks.onHalveBpm)
                    Divider()
                    Button("Reset to auto", action: callbacks.onResetBpm)
                    Divider()
                }
                Button(
                    state.gridLocked ? "Unlock grid" : "Lock grid",
                    action: callbacks.onToggleGridLocked)
                if state.followChoiceOffered, !state.gridLocked {
                    GridFollowMenu(word: state.gridFollowWord, onSet: callbacks.onSetGridFollow)
                }
            }
            .help(state.gridLocked
                  ? "Grid is locked. Right-click to unlock before tapping."
                  : "Tap on the 1 to set the downbeat (1–2 taps), or tap the beat to re-take "
                    + "the tempo (3+). Right-click for 2× / ½ / Reset / Lock.")
            .mappable(.tapTempo(state.side))
            .accessibilityLabel("Tempo")
            .accessibilityValue(state.bpm.map { String(format: "%.1f BPM", $0) } ?? "none")
    }

    /// How many taps an open run has, else the padlock.
    @ViewBuilder
    private var trackMark: some View {
        if tapSession.tapCount > 0 {
            Text("\(tapSession.tapCount)")
                .font(.system(size: 12, weight: .bold, design: .monospaced))
                .foregroundStyle(DubColor.deckTint(state.side))
                .fixedSize()
        } else if state.gridLocked {
            Image(systemName: "lock.fill")
                .font(.system(size: 10))
                .foregroundStyle(state.gridMoves ? DubColor.gridMoving : DubColor.textSecondary)
                .accessibilityLabel(state.gridMoves ? "Moving grid, accepted" : "Grid locked")
        } else {
            Color.clear
        }
    }

    /// A THRU deck's BPM: the record's tempo as the tracker hears it — dim
    /// while tentative, solid once locked — or as the DJ tapped it. No pitch
    /// scaling: the record is measured at the speed it plays. The tracker's
    /// usual mistake is an octave — or, on drum & bass, two-thirds — so the
    /// fix is one right-click, not four taps (Daniel, 2026-11-14).
    private func thruTempo(_ t: ThruTempoReadout, size: CGFloat) -> some View {
        number(
            t.bpm.map { String(format: "%.1f", $0) }, size: size,
            tint: t.tapped || t.locked ? nil : DubColor.textSecondary, live: nil,
            mark: Color.clear)
            .onPressDown { callbacks.onTapTempo() }
            .contextMenu {
                Button("Double — ×2") { callbacks.onScaleTempo(2) }
                Button("Half — ÷2") { callbacks.onScaleTempo(0.5) }
                Button("×1.5 — drum & bass read at two-thirds") { callbacks.onScaleTempo(1.5) }
                Button("×⅔") { callbacks.onScaleTempo(2.0 / 3) }
                Divider()
                Button("Back to the heard tempo") { callbacks.onResetTempo() }
                    .disabled(!t.overridden)
            }
            .help("The record's tempo, heard live. Tap the beat here to set it, or right-click to "
                + "double, halve or take ×1.5 — either holds until the needle comes up.")
            .accessibilityLabel("Tempo")
            .accessibilityValue(t.bpm.map { String(format: "%.1f BPM", $0) } ?? "listening")
            .mappable(.tapTempo(state.side))
    }

    // MARK: - Key and pitch

    /// The key is KEY LOCK; the pitch is no control, and a press on it lands
    /// on the header's own ground.
    private func secondRow(narrow: Bool) -> some View {
        let size: CGFloat = narrow ? 12 : 13
        return HStack(spacing: 0) {
            if let thru = state.thruTempo {
                // A live record has no key and plays at the speed it is
                // heard at: what is left to say is where its tempo is from.
                Text(thru.mark)
                    .font(DubFont.caps)
                    .tracking(DubFont.capsTracking)
                    .foregroundStyle(
                        thru.overridden ? DubColor.deckTint(state.side) : DubColor.textTertiary)
                    .frame(maxWidth: .infinity)
                    .allowsHitTesting(false)
            } else {
                KeyLockChip(
                    key: state.key, on: state.keyLockOn, compact: narrow,
                    action: callbacks.onToggleKeyLock)
                    .mappable(.keyLock(state.side))
                Spacer(minLength: 0)
                pitch(size: size, narrow: narrow)
            }
        }
    }

    /// Six places: the sign, three digits, the point and a tenth. A scratch
    /// drives the smoothed rate well past ±100 %; on a narrow strip that is
    /// the one reading that may lean over.
    private func pitch(size: CGFloat, narrow: Bool) -> some View {
        slot(
            state.pitchTenths.map { PitchText.signed($0) },
            widest: narrow ? "-88.8" : "-888.8", size: size,
            tint: nil, alignment: .trailing,
            live: live.map { l in
                { [known = state.fromFader, digits = pitchDigits] in
                    guard let pitch = l.pitch(fromFader: known) else {
                        digits.forget()
                        return nil
                    }
                    return PitchText.signed(known ? SteadyTenths.nearest(pitch) : digits.tenths(pitch))
                }
            })
            .allowsHitTesting(false)
    }

    /// One number. `widest` is drawn hidden underneath and sets the slot's
    /// width — measured, so it follows the font — and the value hangs from
    /// one end of it, so no digit arriving moves a neighbour.
    private func slot(
        _ value: String?, widest: String, size: CGFloat, tint: Color?, alignment: Alignment,
        live: (() -> String?)?
    ) -> some View {
        let font = Font.system(size: size, weight: .semibold, design: .monospaced)
        return Text(widest)
            .font(font)
            .hidden()
            .overlay(alignment: alignment) {
                if let live {
                    LayerReadout(
                        read: live, size: size, color: tint ?? DubColor.textPrimary,
                        placeholder: DubColor.textPlaceholder, trailing: alignment == .trailing,
                        weight: .semibold,
                        interval: state.fromFader ? LayerReadoutView.live : LayerReadoutView.calm)
                } else {
                    Text(value ?? "—")
                        .font(font)
                        .foregroundStyle(
                            value == nil ? DubColor.textPlaceholder : (tint ?? DubColor.textPrimary))
                        .fixedSize()
                }
            }
            .fixedSize()
    }
}

/// Skippable, like the deck column: compared on what it draws. The tap run
/// and the live digits come in by their own ways.
extension DeckTempoHeader: Equatable {
    static func == (lhs: DeckTempoHeader, rhs: DeckTempoHeader) -> Bool {
        lhs.state == rhs.state
    }
}
