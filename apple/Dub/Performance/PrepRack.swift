//
//  PrepRack.swift
//  Dub
//
//  Prep's control surface.
//
//  Two halves: the track's hot cues and the sample bank. Each is the view
//  Performance plays from, so a pad looks the same where it is prepared as
//  where it is hit, and neither gets a frame of its own — the pads are the
//  objects.
//
//  * **HOT CUES** are the track's marks (`CueRowBank`), set and named here.
//  * **SAMPLES** is a drop target over a pad bank (`SampleShelf`): loaded
//    and tried here.
//
//  ## Why only these two
//
//  Prep is couch work with no rig attached. The FX are not here — echo
//  out, the siren and its Expert panel, Quick Scratch and the vintage rack
//  are things you do to a record playing in front of people. Prep owns
//  preparing marks and getting sounds into the bank.
//
//  There is **no beatgrid editor**, and there is not going to be one.
//  Setting the 1 — the deck-header BPM tap, which re-anchors the grid to
//  the visible kick — plus Analyze covers what a DJ actually does to a
//  grid. The six FFI calls behind a full editor stay unmounted rather than
//  becoming a surface nobody asked for.
//
//  ## Values in, closures out
//
//  No section takes the model. That is what makes the surface
//  snapshot-testable, which `PrepPadSnapshotTests` could not be until
//  `SirenExpertPanel` stopped holding `WaveformAppModel`.
//

import AppKit
import SwiftUI

// MARK: - State

/// Everything Prep's surface draws.
struct PrepRackState: Equatable {
    var cues: [CueSlotState] = (0..<8).map { CueSlotState(index: $0) }
    /// `DeckState.hotCuesFrom`: the app the pads' cues came from.
    var cuesFrom: String?
    /// The last cue hit, for its pad to light.
    var cueHit: CueHit?
    /// The sampler. Fixed slots rather than a growing list, because a
    /// slot is what a pad is.
    var samples: SampleShelfState = .empty
    /// Cue and loop controls do nothing without a deck loaded, and should
    /// say so rather than fail quietly.
    var hasTrack: Bool = false
    /// A paused deck previews a cue while the pad is held; a running one
    /// jumps and keeps going.
    var isPlaying: Bool = false
}

/// Everything it does.
struct PrepRackCallbacks {
    var onCue: (_ index: Int, _ clear: Bool) -> Void = { _, _ in }
    /// Mouse-down on a set cue while the deck is paused: play from it.
    var onPreviewDown: (_ index: Int) -> Void = { _ in }
    /// Mouse-up: stop and return to the mark.
    var onPreviewUp: () -> Void = {}
    var onRenameCue: (_ index: Int) -> Void = { _ in }
    var onColorCue: (_ index: Int, _ token: String?) -> Void = { _, _ in }
    /// The sampler's gestures — fire, stop, drop, unload.
    var samples = SampleShelfCallbacks()
}

// MARK: - The surface

struct PrepRack: View {
    let state: PrepRackState
    var callbacks = PrepRackCallbacks()

    var body: some View {
        HStack(alignment: .top, spacing: DubSpacing.xl) {
            CueRowBank(
                slots: state.cues,
                hasTrack: state.hasTrack,
                isPlaying: state.isPlaying,
                onCue: callbacks.onCue,
                onPreviewDown: callbacks.onPreviewDown,
                onPreviewUp: callbacks.onPreviewUp,
                onRename: callbacks.onRenameCue,
                onColor: callbacks.onColorCue,
                columns: 4,
                contentHeight: DubLayout.prepSectionContent,
                cuesFrom: state.cuesFrom,
                hit: state.cueHit)
                .frame(minWidth: DubLayout.prepRackHalfMin, maxWidth: .infinity, alignment: .leading)

            // An even split. The shelf was held to what the cues left, 200
            // pt at the narrowest window, and its names were three dots.
            SampleShelf(state: state.samples, callbacks: callbacks.samples)
                .frame(minWidth: DubLayout.prepRackHalfMin, maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// `m:ss.t` — tenths, because a cue set by ear is placed to about that
/// precision and more digits would read as false confidence.
enum CueTimecode {
    static func format(_ secs: Double) -> String {
        guard secs.isFinite, secs >= 0 else { return "—" }
        // Round to tenths *first*, then split. Truncating the remainder
        // renders 102.3 as `1:42.2`, because 102.3 - 102 is 0.2999… in
        // binary — an off-by-a-tenth on every cue whose position lands
        // near a boundary, which is most of them.
        let tenthsTotal = (secs * 10).rounded()
        let whole = Int(tenthsTotal / 10)
        let tenths = Int(tenthsTotal) % 10
        return String(format: "%d:%02d.%d", whole / 60, whole % 60, tenths)
    }
}
