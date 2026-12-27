//
//  SampleCutBar.swift
//  Dub
//
//  What to do with the marked piece, under the strip it is marked on: hear
//  it, look closer, keep it, stop.
//

import SwiftUI

struct SampleCutBarState: Equatable {
    var isPlaying = false
    var length = ""
    var beats: String?
    /// Just put in the crate, under this name.
    var keptName: String?
    var isWriting = false
    var canZoomIn = true
    var canZoomOut = true
}

struct SampleCutBarCallbacks {
    var onHear: () -> Void = {}
    var onZoom: (_ closer: Bool) -> Void = { _ in }
    var onKeep: () -> Void = {}
    var onClose: () -> Void = {}
}

struct SampleCutBar: View {
    let state: SampleCutBarState
    var callbacks = SampleCutBarCallbacks()

    static let height: CGFloat = 32

    var body: some View {
        HStack(spacing: DubSpacing.md) {
            button(
                state.isPlaying ? "STOP" : "HEAR IT",
                symbol: state.isPlaying ? "stop.fill" : "play.fill",
                lit: state.isPlaying, action: callbacks.onHear)
                .help("Play the piece round and round")
            Text([state.length, state.beats].compactMap { $0 }.joined(separator: " · "))
                .font(DubFont.numericInline)
                .foregroundStyle(DubColor.textPrimary)
                .fixedSize()
            Text(advice)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            zoom
            button("KEEP IN CRATE", enabled: !state.isWriting, action: callbacks.onKeep)
                .help("Cut it into the My Samples crate without a pad")
            button("DONE", action: callbacks.onClose)
                .help("Back to the track")
        }
        .padding(.horizontal, DubSpacing.lg)
        .frame(height: Self.height)
        .frame(maxWidth: .infinity)
        .background(DubColor.surface1)
    }

    private var advice: String {
        if state.isWriting { return "Cutting…" }
        if let kept = state.keptName { return "“\(kept)” is in My Samples" }
        return "Drag the edges, then hit the pad it goes on"
    }

    private var zoom: some View {
        HStack(spacing: 2) {
            zoomButton("minus", enabled: state.canZoomOut, closer: false)
                .help("Show more of the track")
            zoomButton("plus", enabled: state.canZoomIn, closer: true)
                .help("Look closer")
        }
    }

    private func zoomButton(_ symbol: String, enabled: Bool, closer: Bool) -> some View {
        Image(systemName: symbol)
            .font(.system(size: 11, weight: .bold))
            .foregroundStyle(enabled ? DubColor.textPrimary : DubColor.textPlaceholder)
            .frame(width: 26, height: 22)
            .background(DubColor.surface3)
            .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
            .contentShape(Rectangle())
            .onPressDown(enabled: enabled) { callbacks.onZoom(closer) }
            .accessibilityLabel(closer ? "Zoom in" : "Zoom out")
    }

    private func button(
        _ title: String, symbol: String? = nil, lit: Bool = false, enabled: Bool = true,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: DubSpacing.xs) {
                if let symbol { Image(systemName: symbol).font(.system(size: 9)) }
                Text(title).font(DubFont.caps).tracking(DubFont.capsTracking)
            }
            .foregroundStyle(
                lit ? DubColor.surface0 : enabled ? DubColor.textPrimary : DubColor.textPlaceholder)
            .padding(.horizontal, DubSpacing.md)
            .frame(height: 22)
            .background(lit ? DubColor.controlAccent : DubColor.surface3)
            .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .fixedSize()
    }
}
