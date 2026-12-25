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
    }
}

/// The engine as the live digits read it.
struct DeckTempoLive {
    let engine: DubEngine
    let deckIdx: UInt64

    /// `nil` unless the deck is playing — a paused deck publishes rate 0,
    /// which is not a pitch.
    func pitch() -> Double? {
        guard engine.positionSnapshot(deckIdx: deckIdx).isPlaying else { return nil }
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
    private static let markWidth: CGFloat = 14

    var body: some View {
        GeometryReader { geo in
            VStack(spacing: 0) {
                Rectangle()
                    .fill(DubColor.deckTint(state.side))
                    .frame(height: 3)
                tempo(size: geo.size.width < Self.narrow ? Self.narrowBpmSize : Self.bpmSize)
                    .frame(maxWidth: .infinity)
                    .frame(height: 26)
                secondRow
                    .frame(height: 16)
                    .padding(.horizontal, geo.size.width < Self.narrow ? DubSpacing.xs : DubSpacing.sm)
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

    @ViewBuilder
    private func tempo(size: CGFloat) -> some View {
        if let thru = state.thruTempo {
            thruTempo(thru, size: size)
        } else {
            trackTempo(size: size)
        }
    }

    /// The digits hang from the padlock's side, so `70.0` and `173.9` both
    /// sit about the strip's middle and the padlock never moves. With no
    /// tempo to show, the dash is in the middle.
    private func number(
        _ value: String?, size: CGFloat, tint: Color?, live: (() -> String?)?, mark: some View
    ) -> some View {
        HStack(spacing: DubSpacing.xs) {
            if value == nil {
                slot(nil, widest: "888.8", size: size, tint: nil, alignment: .center, live: nil)
            } else {
                slot(value, widest: "888.8", size: size, tint: tint, alignment: .trailing, live: live)
                mark.frame(width: Self.markWidth, alignment: .leading)
            }
        }
        .fixedSize()
        .contentShape(Rectangle())
    }

    /// A loaded track's BPM is its own tap pad (Daniel, 2026-11-16): 1–2
    /// taps on the beat set the 1, 3 and more re-take the tempo. Fires on
    /// mouse-down — the tap is the moment, and a button's mouse-up lands it
    /// late. A locked grid takes no taps, but its right-click still reaches
    /// Unlock grid.
    private func trackTempo(size: CGFloat) -> some View {
        number(
            state.bpm.map { String(format: "%.1f", $0) }, size: size,
            tint: state.gridMoves ? DubColor.gridMoving : nil,
            live: live.map { l in
                { [base = state.baseBpm, tempo = state.tempoPitchPercent, digits = bpmDigits] in
                    let pitch = l.pitch()
                    if pitch == nil { digits.forget() }
                    return DeckHeaderState.liveBpm(base: base, pitch: pitch, tempoPitch: tempo)
                        .map { String(format: "%.1f", digits.tenths($0)) }
                }
            },
            mark: trackMark)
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

    /// Not controls: a press here lands on the header's own ground.
    private var secondRow: some View {
        HStack(spacing: 0) {
            if let thru = state.thruTempo {
                // A live record has no key and plays at the speed it is
                // heard at: what is left to say is where its tempo is from.
                Text(thru.mark)
                    .font(DubFont.caps)
                    .tracking(DubFont.capsTracking)
                    .foregroundStyle(
                        thru.overridden ? DubColor.deckTint(state.side) : DubColor.textTertiary)
                    .frame(maxWidth: .infinity)
            } else {
                slot(
                    state.key, widest: "12B", size: 13,
                    tint: DubColor.camelotKey(state.key), alignment: .leading, live: nil)
                Spacer(minLength: 0)
                // Six places: the sign, three digits, the point and a tenth.
                // A scratch drives the smoothed rate well past ±100 %.
                slot(
                    state.pitchTenths.map { PitchText.signed($0) }, widest: "-888.8", size: 13,
                    tint: nil, alignment: .trailing,
                    live: live.map { l in
                        { [digits = pitchDigits] in
                            guard let pitch = l.pitch() else {
                                digits.forget()
                                return nil
                            }
                            return PitchText.signed(digits.tenths(pitch))
                        }
                    })
            }
        }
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
                        weight: .semibold)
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
