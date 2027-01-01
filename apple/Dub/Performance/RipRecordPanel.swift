//
//  RipRecordPanel.swift
//  Dub
//

import SwiftUI

/// What the recording panel shows.
struct RipRecordState: Equatable {
    /// Waiting for the needle; nothing is recorded yet.
    var armed = false
    var elapsedSecs: Double = 0
    /// Held peak and smoothed level, `0...1`.
    var levelPeak: Float = 0
    var levelRms: Float = 0
    /// Seconds since the side last hit full scale, `nil` if never.
    var clippedSecsAgo: Double?
    /// Where sound went missing because the Mac did not keep up.
    var dropoutSecs: [Double] = []
    /// A side from before that still wants importing, offered while armed.
    var unfinished: RipUnfinished?

    /// Held for a moment: a clip lasts a fraction of a second, and the DJ is
    /// watching the record.
    var isClipping: Bool { !armed && (clippedSecsAgo ?? .infinity) <= Self.clipHoldSecs }
    private static let clipHoldSecs: Double = 2.0

    /// How often, and where last. It stays, unlike a clip: one is reason
    /// enough to record the track again.
    var dropoutText: String? {
        guard let last = dropoutSecs.last else { return nil }
        let at = RipDuration.running(last)
        return dropoutSecs.count == 1 ? "DROPOUT \(at)" : "\(dropoutSecs.count) DROPOUTS · LAST \(at)"
    }
}

extension RipRecordState {
    init(_ status: RipUiStatus) {
        self.init(
            armed: status.phase == .armed, elapsedSecs: status.elapsedSecs,
            levelPeak: status.levelPeak, levelRms: status.levelRms,
            clippedSecsAgo: status.clippedSecsAgo, dropoutSecs: status.dropoutSecs)
    }
}

/// The recording panel on the running recording. Watches the clock itself,
/// so nothing around it is drawn again for it.
struct RipRecordPane: View {
    @ObservedObject var live: RipLive
    let unfinished: RipUnfinished?
    let onStop: () -> Void
    let onReview: () -> Void

    var body: some View {
        RipRecordPanel(state: state, onStop: onStop, onReview: onReview)
    }

    private var state: RipRecordState {
        var state = live.status.map(RipRecordState.init) ?? RipRecordState(armed: true)
        state.unfinished = unfinished
        return state
    }
}

/// While a side is recorded, in the place of the pads: is it running, how
/// long, how loud. Whoever reads it stands at the turntable, so it is set
/// for two metres and holds nothing else but STOP.
struct RipRecordPanel: View {
    static let height: CGFloat = 168

    let state: RipRecordState
    var onStop: () -> Void = {}
    var onReview: () -> Void = {}

    var body: some View {
        HStack(spacing: DubSpacing.xl) {
            clock
            VStack(alignment: .leading, spacing: DubSpacing.md) {
                RipLevelMeter(
                    level: state.levelRms, peak: state.levelPeak, clipping: state.isClipping)
                    .frame(height: 76)
                note
            }
            stopButton
        }
        .padding(.horizontal, DubSpacing.lg)
        .frame(maxWidth: .infinity)
        .frame(height: Self.height)
        .background(DubColor.surface1)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel))
    }

    private var clock: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: DubSpacing.sm) {
                Circle()
                    .fill(signal)
                    .frame(width: 16, height: 16)
                Text(state.armed ? "DROP THE NEEDLE" : "REC")
                    .font(DubFont.recordWord)
                    .tracking(DubFont.bannerTracking)
                    .foregroundStyle(signal)
            }
            Text(RipDuration.running(state.elapsedSecs))
                .font(DubFont.recordClock)
                .foregroundStyle(state.armed ? DubColor.textTertiary : DubColor.textPrimary)
        }
        .lineLimit(1)
        .fixedSize()
        // Wide enough for `40:00`, the longest side Dub records, so the
        // meter does not move over when the tenth minute comes.
        .frame(width: 270, alignment: .leading)
    }

    private var signal: Color { state.armed ? DubColor.stateTentative : DubColor.stateError }

    @ViewBuilder
    private var note: some View {
        if state.armed, let unfinished = state.unfinished {
            let offer = RipUnfinishedOffer(rip: unfinished, onReview: onReview)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: DubSpacing.lg) {
                    warnings.fixedSize()
                    Spacer(minLength: 0)
                    offer
                }
                offer
            }
        } else {
            warnings
        }
    }

    private var warnings: some View {
        HStack(spacing: DubSpacing.lg) {
            if state.isClipping {
                Text("TOO LOUD")
                    .foregroundStyle(DubColor.stateError)
            }
            if let dropouts = state.dropoutText {
                Text(dropouts)
                    .monospacedDigit()
                    .foregroundStyle(DubColor.stateTentative)
                    .help("The Mac was too busy to keep up and sound is missing there")
            }
            if !state.isClipping, state.dropoutText == nil {
                Text(state.armed
                    ? "Recording starts by itself." : "Stops by itself at the end of the side.")
                    .foregroundStyle(DubColor.textSecondary)
            }
        }
        .font(DubFont.title)
        .lineLimit(1)
    }

    private var stopButton: some View {
        Button(action: onStop) {
            VStack(spacing: DubSpacing.xs) {
                Image(systemName: state.armed ? "xmark" : "stop.fill")
                    .font(.system(size: 28, weight: .bold))
                Text(state.armed ? "CANCEL" : "STOP")
                    .font(DubFont.caps)
                    .tracking(DubFont.bannerTracking)
            }
            .foregroundStyle(DubColor.textPrimary)
            .frame(width: 104, height: 104)
            .background(state.armed ? DubColor.surface2 : DubColor.stateError.opacity(0.35))
            .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel))
        }
        .buttonStyle(.plain)
        .help(state.armed
            ? "Cancel — nothing has been recorded yet" : "Stop recording and review the side")
    }
}
