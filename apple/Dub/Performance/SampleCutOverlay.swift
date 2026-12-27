//
//  SampleCutOverlay.swift
//  Dub
//
//  The marked piece over the still strip: what is outside it darkens, and
//  its two edges have a grip to drag. Drag inside it to slide it, beside it
//  to mark a new one.
//

import SwiftUI

struct SampleCutCallbacks {
    /// The hand is on it: `edge` is the one that is moving.
    var onChange: (_ edit: (inout SampleCut) -> Void) -> Void = { _ in }
    var onLetGo: (_ edge: SampleCut.Edge) -> Void = { _ in }
}

struct SampleCutOverlay: View {
    let cut: SampleCut
    /// Where the sound is, while it goes round.
    var playheadSecs: Double?
    var callbacks = SampleCutCallbacks()

    /// Half the width an edge answers in. Wider than the grip looks: the
    /// edge is what everybody reaches for first.
    private static let reach: CGFloat = 9
    private static let grip = CGSize(width: 9, height: 26)

    private enum Hold: Equatable {
        case edge(SampleCut.Edge)
        /// The piece, and where its start was when it was picked up.
        case piece(start: Double)
        case fresh(from: Double)
    }

    @State private var hold: Hold?

    var body: some View {
        GeometryReader { geo in
            let from = cut.x(cut.inSecs)
            let to = cut.x(cut.outSecs)
            ZStack(alignment: .topLeading) {
                Color.clear
                shade(from: 0, to: from, in: geo.size)
                shade(from: to, to: geo.size.width, in: geo.size)
                edge(at: from, in: geo.size)
                edge(at: to, in: geo.size)
                if let playheadSecs {
                    Rectangle()
                        .fill(DubColor.playheadAccent)
                        .frame(width: 1.5, height: geo.size.height)
                        .offset(x: cut.x(playheadSecs) - 0.75)
                }
            }
            .contentShape(Rectangle())
            .gesture(drag)
        }
        .clipped()
        .help("Drag an edge to move it, inside to slide the piece, beside it to mark a new one")
    }

    @ViewBuilder
    private func shade(from: CGFloat, to: CGFloat, in size: CGSize) -> some View {
        let left = max(0, from)
        let right = min(size.width, to)
        if right > left {
            Rectangle()
                .fill(DubColor.surface0.opacity(0.68))
                .frame(width: right - left, height: size.height)
                .offset(x: left)
        }
    }

    private func edge(at x: CGFloat, in size: CGSize) -> some View {
        ZStack {
            Rectangle()
                .fill(DubColor.textPrimary)
                .frame(width: 2, height: size.height)
            RoundedRectangle(cornerRadius: 3, style: .continuous)
                .fill(DubColor.textPrimary)
                .frame(width: Self.grip.width, height: Self.grip.height)
                .overlay(
                    Rectangle()
                        .fill(DubColor.surface0)
                        .frame(width: 1.5, height: Self.grip.height * 0.45))
        }
        .shadow(color: DubColor.surface0, radius: 2)
        .offset(x: x - Self.grip.width / 2)
    }

    private var drag: some Gesture {
        DragGesture(minimumDistance: 2)
            .onChanged { value in
                let held = hold ?? grab(atX: value.startLocation.x)
                hold = held
                let here = cut.secs(atX: value.location.x)
                switch held {
                case let .edge(edge):
                    callbacks.onChange { $0.move(edge, to: here) }
                case let .piece(start):
                    let by = Double(value.translation.width) * cut.secsPerPoint
                    callbacks.onChange { $0.slide(startTo: start + by) }
                case let .fresh(from):
                    callbacks.onChange { $0.mark(from: from, to: here) }
                }
            }
            .onEnded { _ in
                let ended = hold
                hold = nil
                callbacks.onLetGo(ended == .edge(.end) ? .end : .start)
            }
    }

    /// The nearer edge where both are in reach, so a piece no wider than a
    /// finger can still be opened from either side.
    private func grab(atX x: CGFloat) -> Hold {
        let toStart = abs(x - cut.x(cut.inSecs))
        let toEnd = abs(x - cut.x(cut.outSecs))
        if min(toStart, toEnd) <= Self.reach {
            return .edge(toStart < toEnd ? .start : .end)
        }
        let at = cut.secs(atX: x)
        return (cut.inSecs...cut.outSecs).contains(at)
            ? .piece(start: cut.inSecs) : .fresh(from: at)
    }
}
