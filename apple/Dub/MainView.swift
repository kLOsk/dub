//
//  MainView.swift
//  Dub
//
//  Top-level SwiftUI view + the app-wide `WaveformAppModel` view
//  model that owns the shared `DubEngine` handle.
//
//  M10.5b refactor: the model is no longer just an engine
//  start/stop wrapper. It owns per-deck state (track info, position,
//  is-playing, load-error flash), drives a 30 Hz polling timer that
//  reads `engine.position(deck)` to keep the deck headers in sync,
//  derives the master deck per PRD §6.4, exposes the FS-browser
//  selection that `Space` loads, and routes drag-and-drop URLs to
//  the engine via `load_track + play`.
//
//  See `PerformanceView.swift` for the actual layout per PRD §9.2
//  and `PreferencesSheet.swift` for the engine-lifecycle controls.
//

import AppKit
import AVFoundation
import Combine
import CoreAudio
import os
import SwiftUI
import UniformTypeIdentifiers

import DubCore

/// App-wide logger. Errors persist in the unified log (Console.app, or
/// `log stream --predicate 'subsystem == "com.dub.app"'` from a terminal),
/// so a failure that only flashed a transient toast is still recoverable
/// after the toast clears.
let dubLog = Logger(subsystem: "com.dub.app", category: "engine")

/// Timecode signal / calibration diagnostics (lock state, confidence,
/// amplitude, pitch, the computed whitening matrix). Separate category so
/// it can be filtered: `log stream --predicate 'subsystem ==
/// "com.dub.app"' --info`.
let dubTimecodeLog = Logger(subsystem: "com.dub.app", category: "timecode")

/// Mode the engine is currently running in. Drives whether the
/// canonical two-deck performance surface (`.timecode`) or the
/// single-deck track-prep shell (`.prep`) is shown, and which
/// `DubEngine` lifecycle entry point gets called on Start.
///
/// PRD §3.1: auto-detect picks the default at launch; user can
/// override in Preferences.
enum EngineMode: String, CaseIterable, Identifiable {
    case timecode = "timecode"
    case prep = "prep"

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .timecode: return "Performance (Timecode)"
        case .prep:     return "Track Preparation"
        }
    }
}

/// Which engine source drives the decks while in Performance mode.
///
/// The shipping product runs `.timecode` (control vinyl drives the
/// loaded file, PRD §5.1). `.thru` (real-record live passthrough,
/// PRD §5.1.1) is currently selectable only via the DEBUG dev
/// override; per-deck automatic detection that chooses between the
/// two will land in a later milestone.
enum PerformanceSource: String, CaseIterable, Identifiable {
    case timecode = "timecode"
    case thru = "thru"
    /// DEV-only: two decks summed to the built-in soundcard, no input,
    /// no timecode — each deck plays its loaded file on its own clock.
    /// Lets the two-deck Performance surface be dogfooded without a DJ
    /// interface. Selectable only from the DEBUG dev override; never
    /// reached in a Release build (the dev picker is compiled out).
    case internalMixer = "internalMixer"

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .timecode:      return "Timecode (control vinyl → file)"
        case .thru:          return "Thru (real record passthrough)"
        case .internalMixer: return "Internal (built-in output, no timecode)"
        }
    }
}

/// Immediate LibraryView row patch after a successful
/// `analyze_track` call. Keeps the BPM column in sync with prep-
/// mode deck loads without waiting for the async listing refetch.
struct LibraryRowAnalysisUpdate: Equatable {
    let trackId: String
    let bpm: Double?
    let key: String?
    let isAnalyzed: Bool
}

/// Per-deck UI state. Driven by the model's 30 Hz polling loop +
/// load-track / play / pause calls. The performance view is a
/// pure function of one of these per deck.
///
/// All time values are wall-clock seconds. `nil`-able fields are
/// `nil` when the deck has no track loaded; the deck header
/// renders em-dashes in that case.
/// One hot cue as the surface needs it: where it points, and what the DJ
/// called it.
///
/// Position alone was enough while a cue pad drew its index and nothing
/// else. The Prep cue bank shows a *named mark* — the Serato convention,
/// and what makes four pads readable instead of four squares — so the name
/// and colour travel with the position rather than being fetched
/// separately at render time.
struct CueMark: Equatable {
    var positionSecs: Double
    /// `nil` renders as the pad number alone.
    var name: String?
    /// Colour-label token from the browser's palette (`"red"`, `"aqua"`).
    /// `nil` renders in the cue accent rather than picking for the DJ.
    var color: String?
}

/// A Quick Scratch as the model tracks it (PRD §7.2).
struct QuickScratchState: Equatable {
    /// The pad pressed, 0-based.
    var pad: Int
    /// The sampler slot on the deck.
    var slot: Int
    /// The parked tune's title, for the header. `nil` when the deck was
    /// empty when the scratch went on.
    var parkedTitle: String?
    /// The deck the tune was doubled onto and keeps playing on, when it
    /// was on air and the other deck idle. `nil` for the ghost / freeze
    /// paths.
    var doubledTo: DeckSide?
}

struct DeckState: Equatable {
    /// True once `load_track` has succeeded on this deck. Cleared
    /// when the engine stops or a load fails.
    var hasTrack: Bool = false

    /// True when the engine is advancing the playhead. Driven by
    /// the 30 Hz poll, not the UI's local pause/play state — keeps
    /// the chrome honest with the engine.
    var isPlaying: Bool = false

    /// True after the playhead reaches the end of the track. The
    /// engine stays at end (auto-stop, not auto-rewind) per PRD
    /// §6.1.3.
    var atEnd: Bool = false

    /// Filename stem of the loaded track. Used as the deck-header
    /// title fallback when the container has no ID3 / Vorbis /
    /// MP4 title tag.
    var displayName: String? = nil

    /// Track title parsed from the container's tag block (M10.5r).
    /// `nil` when the file is untagged — the deck header falls
    /// back to `displayName`.
    var trackTitle: String? = nil

    /// Track artist parsed from the container's tag block (M10.5r).
    /// `nil` when the file is untagged.
    var trackArtist: String? = nil

    /// Format / SR chip ("MP3 · 44.1 kHz · 2 ch"). `nil` until a
    /// track loads.
    var formatChip: String? = nil

    /// Total track duration. 0 if no track loaded.
    var durationSecs: Double = 0

    /// M10.5b `peaks_generation` mirror for SwiftUI consumers.
    /// Refreshed by the 30 Hz poll so `TrackOverviewView` can
    /// re-decimate when the offline-peaks worker lands after
    /// `load_track` (Phase 4 bumps the engine counter ~10–30 ms
    /// after `hasTrack` flips true).
    var peaksGeneration: UInt64 = 0

    /// Bumped on every successful overview / scrub seek so paused
    /// decks force a one-shot Metal redraw (`WaveformView` runs
    /// on-demand when not playing).
    var seekGeneration: UInt64 = 0

    /// Hot cue positions (track seconds) for the four CUE pads;
    /// `nil` = empty slot. Loaded from `library.hotCues(trackId)`
    /// on track load and driven by the cue keys (1–4 set/recall,
    /// Shift+1–4 clear). The waveform draws a marker per set slot;
    /// changes bump `seekGeneration` so a paused deck repaints.
    /// Eight pads, like every DJ surface the DJ already knows. Four was
    /// the number the pad row happened to fit, not a decision.
    static let hotCueCount = 8
    var hotCues: [CueMark?] = Array(repeating: nil, count: DeckState.hotCueCount)
    /// The app `hotCues` came from while they are an import's — `"traktor"`,
    /// `"serato"`, `"rekordbox"` (FFI 88) — so the HOTCUE heading can say
    /// so. `nil` for the DJ's own cues, and from the first edit on, which
    /// takes the set over (`Library::adopt_imported_cues`).
    var hotCuesFrom: String? = nil

    /// Length in *beats* of the loop currently engaged; `nil` when none
    /// is. Beats because that is what the engine takes — the bars field
    /// beside it is the older, lossier view of the same fact.
    var activeLoopBeats: Double?

    /// Set while a hot-cue press-and-hold preview is running; the
    /// position the playhead returns to on release. `nil` when no
    /// preview is in flight.
    var hotCuePreviewFrom: Double?

    /// Active reverse loop, mirrored from `positionSnapshot` each
    /// poll. `loopActive` gates `loopInSecs` / `loopOutSecs` (track
    /// seconds), which the overview + waveform draw as the loop band.
    var loopActive: Bool = false
    var loopInSecs: Double = 0
    var loopOutSecs: Double = 0
    /// Which LOOP length pad is lit, in bars (½, 1, 2, 4). Set when
    /// the user presses a length; cleared when the engine reports the
    /// loop gone (exit, or a track load dropped it). Drives the pad
    /// highlight only — the drawn band comes from `loopIn/OutSecs`.
    var activeLoopBars: Double? = nil
    /// Armed manual Loop In point (track seconds), waiting for the OUT
    /// press that closes the region. `nil` when nothing is armed. Local
    /// UI state, not engine state — the engine only learns about a
    /// manual loop once both edges exist.
    var pendingLoopInSecs: Double? = nil

    /// M10.5u. Estimated tempo for the loaded track, populated
    /// from `engine.beatGrid(deckIdx:)` after a successful
    /// `loadTrack`. `nil` when no track is loaded, when BPM
    /// analysis failed (silence / non-musical / too-short input),
    /// or when the estimator's confidence collapsed to zero. The
    /// deck-header BPM column renders `—` in that case.
    var bpm: Double? = nil

    /// The band's tempo at the playhead when the grid follows the band
    /// (Preferences ▸ Alpha), to the tenth, before pitch — `nil` on an
    /// even grid, whose tempo is `bpm` all the way through.
    var localBpm: Double? = nil

    /// The track's tempo where the playhead is: the band's own on a
    /// following grid, the grid's otherwise. What the readout shows and
    /// the echo and siren time themselves to; `bpm` stays the one number
    /// the library keeps.
    var playingBpm: Double? { localBpm ?? bpm }

    /// M10.5u. Confidence the BPM estimator returned alongside
    /// `bpm`, in `[0, 1]`. `0` when no usable estimate exists.
    /// Currently informational only — the header doesn't gate
    /// the digits on this — but it's plumbed through so a future
    /// "BPM ?" low-confidence affordance can read it without
    /// another FFI poll.
    var bpmConfidence: Double = 0

    /// Deck pitch as a signed percentage `(rate − 1) × 100`, from
    /// `engine.deckTelemetry`. `nil` when the deck isn't actively
    /// driven (paused / lifted / no source) so the header shows `—`.
    /// For File playback this is `+0.0 %`; for timecode it tracks the
    /// platter speed.
    var pitchPercent: Double? = nil

    /// Whether the pitch / live-BPM readout has finished its settling
    /// measurements (wobble fit converged). Header dims the numbers
    /// until then.
    var pitchSettled: Bool = true

    /// Measurement progress [0, 1] for the deck-header calibration
    /// progress line. 1.0 when nothing is measuring.
    var measureProgress: Double = 1.0

    /// Timecode lock state from `engine.deckTelemetry`: 0 none ·
    /// 1 clean · 2 degraded (sticky window) · 3 disengaged (lifted /
    /// scratching / dropout). Drives the deck-header tracking dot.
    var timecodeLockState: UInt8 = 0

    /// M15 echo-out state from `engine.deckTelemetry`: 0 off · 1 engaged.
    /// Engine truth; the UI lights the pad from `echoDivision` (below) so the
    /// toggle is immediate.
    var echoState: UInt8 = 0

    /// Which echo-out division (beats) is currently toggled on, or `nil` when
    /// off. UI-local toggle state; lights the matching ECHO pad and decides
    /// whether the next tap engages or disengages.
    var echoDivision: Double? = nil

    /// Echo-out HOLD (toggle): the thrown beat repeats just under endless,
    /// to carry the room through a one-turntable record swap. Only while
    /// the echo is on; turning the echo off clears it.
    var echoHeld: Bool = false

    /// The pitch the **tempo** readout may use: the platter's pitch
    /// while it is a pitch and not a scratch.
    ///
    /// `pitchPercent` is the truth and the PITCH column prints it, spikes
    /// and all — the smoothed rate runs past ±100 % under the hand, and
    /// that slot reserves six places for exactly that. A BPM cannot
    /// follow it there: 92.9 at −250 % reads "−393.3", which is both
    /// nonsense and wider than the BPM slot, so the row would jump on
    /// every cut. This holds the last believable value instead, which is
    /// what a DJ means by "the tempo it is playing at" — it changes when
    /// you move the fader, not when you touch the record.
    var tempoPitchPercent: Double? = nil

    /// M14 key-lock state from `engine.deckTelemetry`: 0 off · 1 standby
    /// (armed, auto-bypassed at unity or inside a loop) · 2 engaged (the
    /// stretcher is holding the pitch). Engine truth, for the header's
    /// LOCK dot; the button itself lights from `keyLockOn` so the tap is
    /// immediate — the same split the echo pad uses.
    var keyLockState: UInt8 = 0
    /// Steadying as the engine has it (`DeckTelemetry.steadyState`): 0
    /// off · 1 on, the record playing as the band played it for now · 2
    /// on and held to its tempo.
    var steadyState: UInt8 = 0

    /// Whether the DJ asked for key lock on this deck. The engine's own
    /// state lags it (standby until the platter actually leaves unity),
    /// so this is what the button reads.
    var keyLockOn: Bool = false

    /// The widest pitch that reads as a fader rather than a hand.
    static let tempoPitchLimit: Double = 50

    /// The settled tempo moves only when the platter has moved a
    /// readout step (0.1 %) from it. `deckA` / `deckB` publish on any
    /// change and a publish rebuilds every view observing the model, so
    /// a slow fader drift must not re-settle it at every hundredth. The
    /// live pitch is not stored at all — see `readDeckState`.
    static func heldPitch(_ live: Double, prev: Double?) -> Double {
        guard let prev, abs(live - prev) < 0.1 else { return live }
        return prev
    }

    /// M16 dub-siren state from `engine.deckTelemetry`: 0 idle · 1 sounding
    /// (gated, releasing, or the slap-back tail still ringing). Lights the
    /// SIREN panel while the engine says a preset is making sound.
    var sirenState: UInt8 = 0

    /// PRD §7.2 Quick Scratch in progress on this deck: which pad, and
    /// what it parked. `nil` while the deck plays its own track. The
    /// engine confirms it each poll (`deckTelemetry.quickScratchSlot`);
    /// when the engine says the scratch is gone — a load over it, a
    /// source switch — the model drops its park to match.
    var quickScratch: QuickScratchState? = nil

    /// Where the parked tune is, track seconds, from the poll. Moves
    /// under slip, still under freeze; `0` when nothing is parked.
    var quickScratchParkedSecs: Double = 0

    /// Advanced siren "dub" super-knob (0..1): one knob fans across the siren's
    /// Speed + Delay + Feedback + onboard-echo Mix. 0 = dry siren, 1 = slow,
    /// long, self-feeding dub. The engine holds it per deck; the box's one
    /// knob (`WaveformAppModel.sirenDub`) writes both decks and is what
    /// persists. UI-local (the siren's echo isn't polled).
    var sirenDubMacro: Double = 0.0

    /// Siren output level (GS1 "Volume"), default unity. Held for the dub-macro
    /// call; an Expert volume control can surface it later.
    var sirenVolume: Double = 1.0

    /// Prep-mode pitch test step, in percent (M14 key-lock A/B). Lives
    /// here rather than in `PitchTestView`'s `@State` because Prep's
    /// pad grid re-parents that view between layouts, and SwiftUI drops
    /// `@State` when a view's structural identity changes — the
    /// selection would silently reset to 0 while the engine kept the
    /// old rate. Not a performance control (PRD §6.1.3: no pitch
    /// fader); a discrete test affordance.
    var prepPitchPercent: Double = 0

    // ── Expert siren controls (the individual knobs; the DUB macro is the
    //    Advanced one-knob shortcut over the same engine state). ────────────
    /// Whether the EXPERT control section is expanded.
    var sirenExpertShown: Bool = false
    /// Echo TIME (delay, ms, 50–1000), FEEDBACK (0–1), ECHO mix (0–1), FILTER
    /// (0 dark-LP · 0.5 open · 1 thin-HP). `sirenMix` 0 = echo off.
    var sirenDelayMs: Double = 300
    var sirenFeedback: Double = 0.4
    var sirenMix: Double = 0.0
    var sirenFilter: Double = 0.3
    /// GS1 SPEED (HK628 chip clock: pitch + timing, 0.25–4).
    var sirenSpeed: Double = 1.0
    /// DS01E PITCH (0 = low · 1 = mid · 2 = high), RATE (LFO Hz, 0 = MODE
    /// default), TRIGGER continuous (down = latched sustain).
    var sirenPitchIndex: Int = 1
    var sirenRate: Double = 0.0
    var sirenContinuous: Bool = false

    /// Vintage-FX rack engaged flags, in `RackFx` order
    /// (`[Spring, SpaceEcho, BigKnob, Phaser]`). UI-local toggle state (the
    /// rack effects never self-terminate, so there's no engine telemetry to
    /// poll — the toggle is the truth). Lights each slot's button.
    var rackActive: [Bool] = [false, false, false, false]
    /// The DUB FX channel's Expert controls — each unit's own knobs (F-38).
    /// UI-local like `rackActive`: the rack publishes no state, so what the
    /// knob was set to is what the engine has.
    var fxRack: FxRackControls = FxRackControls()
    /// Where the synced Space Echo's tempo is coming from right now, as
    /// the unit prints it; `nil` when SYNC is off or there is no tempo.
    var fxEchoTempo: FxEchoTempo?
    /// The channel's INPUT rocker — what is patched into the pair: the mixer's
    /// send, or a mic straight in. A label the engine does not yet read
    /// (F-38 stage 3 is the routing); the VU and the path line print it.
    var fxInput: FxInputKind = .send
    /// The channel's TRIM, in dB — the deck gain while the deck is the FX
    /// channel. A track load sets the gain back to the track's own.
    var fxTrimDb: Double = 0
    /// Vintage-FX rack macro (super-knob) positions 0..1, same order.
    var rackMacro: [Double] = [0.5, 0.5, 0.5, 0.5]

    /// Source-control state from `engine.deckTelemetry`, for the row-3
    /// Internal/Timecode switch. `hasTimecodeInput` gates whether the
    /// switch is shown at all.
    var hasTimecodeInput: Bool = false

    var controlMode: UInt8 = 0   // 0 internal · 1 timecode · 2 thru · 3 dub fx
    /// The deck is the DUB FX channel — the rack on the mixer's send, not a
    /// turntable (F-38). The pane, the bar and the pills all key off this.
    var isDubFx: Bool { controlMode == 3 }
    /// A live record through the engine — no track, but sound to throw.
    var isThru: Bool { controlMode == 2 }

    /// A THRU deck's tempo as its tracker has it (FFI 82), in tenths so a
    /// tentative estimate wandering in the hundredths does not republish.
    /// `nil` while searching or off THRU.
    var thruBpm: Double? = nil
    var thruLocked: Bool = false
    /// Counts records on the THRU deck: bumps when sound returns after
    /// the needle was up.
    var thruRecordSeq: UInt32 = 0
    var thruNeedleUp: Bool = false
    /// A tempo the DJ tapped, and the record it belongs to.
    var thruTap: ThruTap? = nil
    /// The heard tempo scaled by the DJ — ×2, ÷2, ×1.5 from the BPM's
    /// right-click — and the record it belongs to. It follows the tracker:
    /// a record read at two-thirds stays at ×1.5 as it drifts.
    var thruScale: ThruScale? = nil
    /// Sound has come through since the needle last came up: there is a
    /// record on the platter, not an empty deck waiting for one.
    var thruHasRecord: Bool = false

    /// Where the DJ tapped the 1 on a THRU record, in the live waveform's
    /// seconds, and the record it belongs to. The strip snaps it to the
    /// nearest beat it hears and draws a bar line every four beats from
    /// there. Retires with the record, like the tap.
    var thruOne: ThruOne? = nil

    struct ThruTap: Equatable {
        var bpm: Double
        var recordSeq: UInt32
    }

    struct ThruOne: Equatable {
        var waveSecs: Double
        var recordSeq: UInt32
    }

    /// The 1 the strip should draw for the record on the platter now.
    var thruOneSecs: Double? {
        guard isThru, let one = thruOne, one.recordSeq == thruRecordSeq else { return nil }
        return one.waveSecs
    }

    struct ThruScale: Equatable {
        var factor: Double
        var recordSeq: UInt32
    }

    /// What a THRU deck's BPM readout shows, `nil` off THRU. A tap wins
    /// for the record it was tapped on and gives way to the tracker when
    /// the needle comes up and the next one goes down (Daniel,
    /// 2026-11-11) — tapping is how a half- or double-tempo read is put
    /// right, and the next record is a different tune.
    var thruReadout: ThruTempoReadout? {
        guard isThru else { return nil }
        if let tap = thruTap, tap.recordSeq == thruRecordSeq {
            return ThruTempoReadout(bpm: tap.bpm, tapped: true, locked: true)
        }
        if let scale = thruScale, scale.recordSeq == thruRecordSeq {
            return ThruTempoReadout(
                bpm: thruBpm.map { ($0 * scale.factor * 10).rounded() / 10 },
                locked: thruLocked, scale: scale.factor)
        }
        return ThruTempoReadout(bpm: thruBpm, tapped: false, locked: thruLocked)
    }
    var sourceClass: UInt8 = 0   // 0 silence, 1 timecode, 2 record
    var calibrated: Bool = false
    var calibrating: Bool = false
    /// Whether the user pinned the control mode via the row-3 switch
    /// (auto source-detection suppressed). Drives the "· PINNED" badge.
    var controlOverridden: Bool = false

    /// Wall-clock time (seconds) of the first downbeat in the loaded
    /// track's beat grid, captured alongside `bpm`. With `bpm` +
    /// `gridBeatsPerBar` this lets the phase clock compute the live
    /// bar-phase angle: `((playhead − anchor) / barDuration) mod 1`.
    /// `nil` until a grid lands (or for gridless / Thru decks).
    var gridAnchorSecs: Double? = nil

    /// Beats per bar from the loaded grid (4 for 4/4). Used with
    /// `bpm` to derive the bar duration for the phase clock.
    var gridBeatsPerBar: Int = 4

    /// When set in the future, the deck pane renders a red overlay
    /// with a "deck is playing — lift the needle" message until
    /// this timestamp elapses. Used to surface a load failure
    /// caused by attempting to load into a playing deck (PRD §5.5
    /// + §6.4).
    var errorFlashUntil: Date? = nil
    /// What the flash says — the reason this load was refused.
    var errorFlashMessage: String? = nil

    /// Cached source URL for the loaded file. Used by drag-drop
    /// targeting + the FS browser to highlight which file is
    /// loaded on each deck.
    var sourceURL: URL? = nil

    /// M11d.3 — canonical UUID of the library track currently
    /// loaded on this deck, when the source was a library row
    /// (i.e. `selectedLibraryTrackId` matched the load URL).
    /// `nil` for Finder-drag loads that bypass the library. The
    /// LibraryView reads this to render the loaded-now A / B
    /// glyph in the leftmost gutter column per PRD §8.5.3,
    /// preventing the "I just loaded the track that's already
    /// playing" mistake and visually confirming Instant Doubles
    /// (§7.3).
    var loadedLibraryTrackId: String? = nil

    /// M11c.2 — canonical Camelot key of the loaded library track
    /// (`"8B"` for C major, `"5A"` for C minor, etc.). Stamped from
    /// the `selectedLibraryTrack` snapshot at load time alongside
    /// `loadedLibraryTrackId`. `nil` for Finder drags (no library
    /// row → no `track_keys` association), for tracks whose key
    /// analysis returned zero confidence, and for tracks that
    /// haven't been analyzed yet. The deck header's KEY column
    /// renders an em-dash in that case. Surfaced through
    /// `DeckHeaderState.key` so the deck header doesn't have to
    /// reach into the library on every render.
    var key: String? = nil

    /// M10.5d. `true` while a `load_track` FFI call is in flight on
    /// this deck (decode + offline-peaks-compute happens on a
    /// background `Task.detached` so the SwiftUI main actor stays
    /// responsive). Drives the deck-header source pill to its
    /// `.loading` variant ("LOADING…", amber dot) and gates
    /// concurrent loads (drag-drop + Space on a loading deck flash
    /// the load-error overlay). Cleared by the model on completion
    /// or error of the dispatched task. Independent from
    /// `hasTrack`: a deck mid-replace-load keeps `hasTrack = true`
    /// (the previous track still plays / renders) while `isLoading
    /// = true`; a cold first load has `hasTrack = false` *and*
    /// `isLoading = true`.
    var isLoading: Bool = false

    /// M11d.6 auto-detected grid captured at first analysis (before
    /// manual edits). Used by the calibration log.
    var autoGridBpm: Double? = nil
    var autoGridAnchorSecs: Double? = nil
    var autoGridCaptured: Bool = false
    /// `"auto"`, `"user_tap"`, import source, or `"pending_auto"`.
    var beatGridLoadSource: String? = nil
    /// Count of manual nudge actions this session (phase / BPM / tap).
    var manualGridEditCount: Int = 0

    /// M11d.7 — stamped from library row at load time.
    var gridLocked: Bool = false
    var gridDriftQuality: Float? = nil
    /// The DJ's word on whether this track's grid follows its band
    /// (`DubLibrary.gridFollow`): `nil` leaves it to the tracker.
    var gridFollow: Bool? = nil

    /// M11d-history — display title of the track the DJ has most
    /// often mixed into from this one (`played_into` top-1),
    /// fetched once at load time. Drives the Performance deck column's
    /// "↝ usually: <track>" hint (`DeckColumn.historyHint`). `nil` for
    /// Finder drags, never-transitioned tracks, and closed
    /// libraries — the header simply omits the hint.
    var historyHint: String? = nil

    /// Canonical track id behind `historyHint`, kept so a click on
    /// the hint can reveal the suggested track in the library
    /// browser. Always set/cleared together with `historyHint`.
    var historyHintTrackId: String? = nil

    /// M10.6c. `true` while the engine is in Panic-Play (PRD
    /// §6.1.2): the deck is decoupled from its timecode input and
    /// running at a held last-known-velocity rate. Driven by the
    /// 30 Hz position poll (`PositionInfo.isPanicPlay`), set / cleared
    /// by `WaveformAppModel.{panic, cancelPanic}(side:)` for an
    /// optimistic round-trip, and auto-cleared by the engine when a
    /// clean LFSR re-lock is detected (PRD §6.1.2 auto-resume).
    /// The deck-header source pill flips to `TC · HOLD` and the
    /// Panic glyph fills while this is `true`; in two-deck Timecode
    /// mode the overview click-jump (PRD §6.1) is allowed only when
    /// this is `true`.
    var isPanicPlay: Bool = false

    static let empty = DeckState()

    /// `true` when the deck has a track but isn't currently
    /// playing — a valid target for `Space` load (PRD §6.4 + §5.5).
    var isStopped: Bool { !isPlaying }

    /// Clear the loaded-track identity (title, grid, library linkage,
    /// …) while leaving live telemetry/source-control fields to be
    /// refreshed by the next poll. Used when a deck is unloaded — e.g.
    /// switching to Thru, where the live record replaces the file.
    mutating func clearLoadedTrack() {
        hasTrack = false
        displayName = nil
        trackTitle = nil
        trackArtist = nil
        bpm = nil
        bpmConfidence = 0
        key = nil
        sourceURL = nil
        loadedLibraryTrackId = nil
        historyHint = nil
        historyHintTrackId = nil
        gridAnchorSecs = nil
        autoGridBpm = nil
        autoGridAnchorSecs = nil
        autoGridCaptured = false
        beatGridLoadSource = nil
        manualGridEditCount = 0
        gridLocked = false
        gridDriftQuality = nil
        gridFollow = nil
        isLoading = false
        hotCues = Array(repeating: nil, count: DeckState.hotCueCount)
        hotCuesFrom = nil
    }

    /// Take on another deck's loaded track (M17 §7.3, Instant
    /// Doubles). The inverse of [`clearLoadedTrack`] over the same
    /// field set, and deliberately next to it: these are the fields the
    /// 30 Hz poll does *not* refresh, so a new load-time field needs
    /// adding in both places or a doubled deck will show the previous
    /// track's metadata.
    ///
    /// Transport, duration, waveform generation and loop state are all
    /// polled from the engine, so they are left alone — except the loop
    /// *pads*, which are Swift-only and belong to the track that just
    /// left.
    mutating func adoptLoadedTrack(from other: DeckState) {
        hasTrack = other.hasTrack
        displayName = other.displayName
        trackTitle = other.trackTitle
        trackArtist = other.trackArtist
        formatChip = other.formatChip
        bpm = other.bpm
        bpmConfidence = other.bpmConfidence
        key = other.key
        sourceURL = other.sourceURL
        loadedLibraryTrackId = other.loadedLibraryTrackId
        historyHint = other.historyHint
        historyHintTrackId = other.historyHintTrackId
        gridAnchorSecs = other.gridAnchorSecs
        gridBeatsPerBar = other.gridBeatsPerBar
        autoGridBpm = other.autoGridBpm
        autoGridAnchorSecs = other.autoGridAnchorSecs
        autoGridCaptured = other.autoGridCaptured
        beatGridLoadSource = other.beatGridLoadSource
        manualGridEditCount = other.manualGridEditCount
        gridLocked = other.gridLocked
        gridDriftQuality = other.gridDriftQuality
        gridFollow = other.gridFollow
        // The same track carries the same cues; they are persisted per
        // track, not per deck.
        hotCues = other.hotCues
        hotCuesFrom = other.hotCuesFrom
        // Nothing is being fetched — the engine already has the buffer.
        isLoading = false
        activeLoopBars = nil
        activeLoopBeats = nil
        pendingLoopInSecs = nil
    }
}

/// View-model owning the shared `DubEngine` for the lifetime of the
/// app window. All mutations happen on the main actor (`@MainActor`).
@MainActor
final class WaveformAppModel: ObservableObject {

    // MARK: Engine handle

    let engine: DubEngine

    // MARK: Lifecycle config (driven by Preferences)

    /// Hard-filtered list of DJ-grade input interfaces (the
    /// `AudioDeviceCategory.performanceInterface` subset returned by
    /// `engine.listAudioDevices()`). Drives the Performance-mode
    /// input device picker. The built-in mic, iPhone Continuity
    /// mic, Camo / Teams / Loopback virtuals, AirPods, etc. are all
    /// dropped at the classifier boundary — they never appear here.
    @Published var performanceDevices: [AudioDeviceInfo] = []

    /// Hard-filtered list of output-capable devices the user can
    /// pick in Prep mode (the built-in speakers, plus every
    /// Performance interface — DJs sometimes audition through
    /// headphones plugged into the SL3 instead of the laptop
    /// speakers). Drives the Prep-mode output picker.
    @Published var outputDevices: [AudioDeviceInfo] = []

    /// Stable `kAudioDevicePropertyDeviceUID` of the input device.
    /// We persist by UID, not name, because two SL3s in the same
    /// venue share a name but never a UID. Persisted in
    /// `UserDefaults` under `dub.selectedInputDeviceUID`.
    @Published var selectedInputUID: String? = nil {
        didSet { Self.persistUID(selectedInputUID, key: Self.kSelectedInputUID) }
    }

    /// Stable UID of the output device (M5.7). `nil` keeps the macOS
    /// system default; otherwise we drive that specific device.
    /// Persisted under `dub.selectedOutputDeviceUID`.
    @Published var selectedOutputUID: String? = nil {
        didSet { Self.persistUID(selectedOutputUID, key: Self.kSelectedOutputUID) }
    }

    private static let kSelectedInputUID = "dub.selectedInputDeviceUID"
    private static let kSelectedOutputUID = "dub.selectedOutputDeviceUID"

    private static func persistUID(_ uid: String?, key: String) {
        if let uid, !uid.isEmpty {
            UserDefaults.standard.set(uid, forKey: key)
        } else {
            UserDefaults.standard.removeObject(forKey: key)
        }
    }

    /// Display name of the currently selected input device, derived
    /// from `selectedInputUID` against the classified list. Used by
    /// the picker label and the `startThru` call (the FFI still
    /// takes a substring name to resolve the input device; per-UID
    /// input selection is a future polish).
    var selectedInputDevice: AudioDeviceInfo? {
        guard let uid = selectedInputUID else { return nil }
        return performanceDevices.first(where: { $0.uid == uid })
    }

    /// Display name of the currently selected output device. Used by
    /// the Preferences picker label and by `startThru` / `startEngine`
    /// to pass the UID across the FFI.
    var selectedOutputDevice: AudioDeviceInfo? {
        guard let uid = selectedOutputUID else { return nil }
        return outputDevices.first(where: { $0.uid == uid })
    }

    @Published var channelsAText: String = "1,2"
    /// Empty = single-deck mode (only in `.timecode`); always
    /// ignored in `.prep` (deck B stays off).
    @Published var channelsBText: String = ""
    @Published var palette: WaveformPalette = .serato

    /// While macOS asks whether Dub may use the microphone. The decks and
    /// the strip say so: "open Preferences to pick an input" sent the DJ
    /// the wrong way, and nothing there helps until the prompt is
    /// answered (every rebuilt Debug app asks again; rig, 2026-11-27).
    @Published private(set) var awaitingInputPermission = false

    /// Engine mode the next Start call will use. **Derived state**:
    /// set only by `applyAutoDetect()` (launch + hot-plug) and, in
    /// DEBUG builds, by the dev override below. There is no
    /// user-facing mode switch in a shipping build — the hardware
    /// decides (PRD §3).
    @Published var engineMode: EngineMode = .timecode {
        // MAP lives on Performance only; leaving it must not strand map
        // mode on with no button to turn it off.
        didSet { if engineMode != .timecode, mapMode { mapMode = false } }
    }

    #if DEBUG
    /// DEV-only manual mode override. `nil` means "follow hardware
    /// auto-detect"; a non-nil value pins the mode so the performance
    /// UI can be exercised on a Mac with no DJ interface (you can't
    /// test Performance against built-in audio). Never compiled into a
    /// Release build, so shipping users can't desync mode from
    /// hardware. Setting it re-runs detection + restarts the engine.
    @Published var devForcedMode: EngineMode? = nil {
        didSet {
            guard devForcedMode != oldValue else { return }
            applyAutoDetect()
            applyConfig()
        }
    }

    /// DEV-only Performance source override. Performance mode's product
    /// behaviour is **timecode** — control vinyl drives the loaded
    /// file (PRD §5.1). Until per-deck automatic source detection
    /// (PRD §5.1.1) lands, this toggle lets a developer force the
    /// **Thru** passthrough path instead, to exercise the real-record
    /// live-input rendering against an interface. Never compiled into
    /// Release. Changing it while running restarts the engine.
    @Published var devForcedSource: PerformanceSource =
        UserDefaults.standard.string(forKey: "dubForceSource")
            .flatMap(PerformanceSource.init(rawValue:)) ?? .timecode
    {
        didSet {
            guard devForcedSource != oldValue else { return }
            if engineMode == .timecode { applyConfig() }
        }
    }
    #endif

    /// DEV-only two-deck internal-mixer playback on the built-in
    /// soundcard: forced Performance mode + the `.internalMixer`
    /// source. Both decks sum to the local stereo output
    /// (`INTERNAL_MIXER_ROUTING`) and play on their own clock — no
    /// interface, no input, no timecode. The flag reuses the
    /// two-deck `.timecode` performance layout but routes transport
    /// and loading down the own-clock (Prep-like) paths. Always
    /// `false` in Release, where the dev override doesn't exist.
    var isInternalMixer: Bool {
        #if DEBUG
        return engineMode == .timecode && devForcedSource == .internalMixer
        #else
        return false
        #endif
    }

    /// CoreAudio device-list change listener block. Retained so we can
    /// remove it in `deinit`. `nil` until `installDeviceChangeListener()`
    /// runs.
    private var deviceListenerBlock: AudioObjectPropertyListenerBlock?

    /// Serial token to debounce bursts of `kAudioHardwarePropertyDevices`
    /// notifications (a single plug event often fires several). Bumped on
    /// every callback; the trailing work only runs if its captured token
    /// still matches.
    private var deviceChangeToken: Int = 0

    /// Allow loading a track onto a *playing* deck while in
    /// Performance / Timecode mode. The PRD's default policy (§5.5,
    /// §6.4) is "no — the DJ must lift the needle / pause first",
    /// surfaced as a 200 ms red flash on the rejected pane. Some
    /// users want the rule relaxed (e.g. they're rehearsing
    /// transitions and want to drop a new file mid-play without
    /// pausing first). This toggle lets them opt out of the safety
    /// rule. **Prep mode always allows it** regardless of this
    /// setting — Prep is a single-deck rehearsal shell where the
    /// "deck is playing in front of a crowd" concern doesn't apply.
    ///
    /// Persisted in `UserDefaults` under
    /// `dub.allowLoadIntoRunningDeckInPerformance`. The setting
    /// applies on the next load attempt; in-flight loads are not
    /// retroactively affected.
    @Published var allowLoadIntoRunningDeckInPerformance: Bool {
        didSet {
            UserDefaults.standard.set(
                allowLoadIntoRunningDeckInPerformance,
                forKey: Self.kAllowLoadIntoRunningDeck)
        }
    }

    private static let kAllowLoadIntoRunningDeck = "dub.allowLoadIntoRunningDeckInPerformance"

    /// Loudness auto-gain toggle (PRD §8.4). When on (the default), a
    /// track that has a cached LUFS-I measurement is loaded with a
    /// normalization gain so deck-to-deck levels sit consistently near
    /// the target without the DJ chasing the trim on every load. When
    /// off, tracks load at unity gain and the DJ rides their hardware
    /// trim manually. The toggle gates *application* only — LUFS is
    /// still measured, cached, and shown in the browser either way, so
    /// turning it off never costs the metering.
    ///
    /// Persisted in `UserDefaults` under `dub.loudnessAutoGainEnabled`.
    /// The setting applies on the next load; the gain a deck is already
    /// holding is not retroactively changed.
    @Published var loudnessAutoGainEnabled: Bool {
        didSet {
            UserDefaults.standard.set(
                loudnessAutoGainEnabled,
                forKey: Self.kLoudnessAutoGain)
        }
    }

    private static let kLoudnessAutoGain = "dub.loudnessAutoGainEnabled"

    /// Cue-point grid snap toggle. When on (the default), setting a hot
    /// cue snaps the marker to the nearest beat line of the deck's grid
    /// instead of the raw playhead — the DJ taps roughly on the beat
    /// and the cue lands clean. When off, the cue lands exactly where
    /// the playhead is. Recall always jumps to the stored position
    /// regardless; only the *set* gesture snaps. Tracks with no
    /// analysable grid fall back to the raw position either way.
    ///
    /// Persisted in `UserDefaults` under `dub.cueSnapToGridEnabled`.
    @Published var cueSnapToGridEnabled: Bool {
        didSet {
            UserDefaults.standard.set(
                cueSnapToGridEnabled, forKey: Self.kCueSnapToGrid)
        }
    }

    private static let kCueSnapToGrid = "dub.cueSnapToGridEnabled"

    /// The "↝ usually: <track>" hint on the Performance deck: the track
    /// the DJ has most often mixed into from the loaded one. On by
    /// default; Preferences ▸ Decks turns it off (Daniel, 2026-11-16).
    /// Only the drawing — the hint is still stamped at load, so turning
    /// it back on shows it for the tracks already loaded.
    @Published var historyHintEnabled: Bool {
        didSet { UserDefaults.standard.set(historyHintEnabled, forKey: Self.kHistoryHint) }
    }

    private static let kHistoryHint = "dub.historyHintEnabled"

    /// M26a vinyl-recording feature toggle (Preferences ▸ Recording).
    /// When on — and a DJ interface is present — Prep mode grows a
    /// RIP VINYL row in the pad bar and the status strip shows a
    /// manual PREP / PERF mode switch so a DJ can hop into Prep to
    /// record a side without unplugging the interface. Default off.
    /// Persisted in `UserDefaults` under `dub.vinylRecordingEnabled`.
    @Published var vinylRecordingEnabled: Bool {
        didSet {
            UserDefaults.standard.set(
                vinylRecordingEnabled, forKey: Self.kVinylRecording)
        }
    }

    /// How far the platter may wander and still count as the same
    /// pitch. Wider than the decoder's residual wobble, far narrower
    /// than a fader nudge.
    private static let tempoPitchStillness: Double = 0.2
    /// Polls it has to stay inside that band before the tempo readouts
    /// adopt it — ~⅓ s at the 30 Hz poll.
    private static let tempoPitchSteadyPolls: Int = 10

    private static let kVinylRecording = "dub.vinylRecordingEnabled"

    /// M26c — AcoustID application key for rip recognition.
    ///
    /// `UserDefaults`, not the Keychain, and deliberately: an AcoustID
    /// *application* key identifies the app rather than the user, and
    /// Dub's source is public, so it is public by construction. The
    /// Discogs token below is the opposite and is the one R-42 is about.
    /// Persisted under `dub.acoustIdKey`.
    @Published var acoustIdKey: String {
        didSet { UserDefaults.standard.set(acoustIdKey, forKey: Self.kAcoustIdKey) }
    }

    private static let kAcoustIdKey = "dub.acoustIdKey"

    /// M26c — also identify the *pressing*, not just the tracks.
    ///
    /// Off by default: naming needs one AcoustID request per track,
    /// while identifying the release adds MusicBrainz at one request a
    /// second and often cannot converge on a compilation. Artist and
    /// title are what a rip is for. Persisted under
    /// `dub.ripIdentifyPressing`.
    @Published var ripIdentifyPressing: Bool {
        didSet {
            UserDefaults.standard.set(
                ripIdentifyPressing, forKey: Self.kRipIdentifyPressing)
        }
    }

    private static let kRipIdentifyPressing = "dub.ripIdentifyPressing"

    /// M26c — Discogs personal access token, for style + pressing
    /// detail on top of a release match.
    ///
    /// **R-42, fixed**: a *user* credential, so it lives in the login
    /// Keychain rather than the preferences plist. Any value left in
    /// `UserDefaults` by an earlier build is moved across on first
    /// launch (`SecretMigration`) and the plaintext copy removed.
    ///
    /// A refused Keychain write leaves the token in memory for this
    /// session and simply doesn't persist; the setter can't report
    /// that, and the alternative — discarding what the DJ typed — is
    /// worse. The empty string means "no token", which turns Discogs
    /// enrichment off and leaves recognition itself untouched.
    @Published var discogsToken: String {
        didSet { Self.secrets.setSecret(discogsToken, for: Self.kDiscogsAccount) }
    }

    /// Legacy plaintext location, read once by the migration and then
    /// removed. Do not write to it.
    private static let kDiscogsToken = "dub.discogsToken"
    private static let kDiscogsAccount = "discogsToken"
    private static let secrets: SecretStore = KeychainSecretStore()

    /// M17 §7.1 — the sampler: eight positional slots, loaded on Prep's
    /// shelf, fired from either surface, and the list Quick Scratch
    /// (§7.2) binds from.
    ///
    /// Persisted under `dub.sampleBank`. Changing a slot re-binds it on
    /// the engine, which is where the converted buffer lives.
    @Published var sampleBank: SampleBank {
        didSet {
            UserDefaults.standard.set(sampleBank.persisted, forKey: Self.kSampleBank)
            syncSampler(changedFrom: oldValue)
        }
    }

    private static let kSampleBank = "dub.sampleBank"

    /// Pads whose file was gone or unreadable at the last push, by slot:
    /// the pads draw MISSING / UNREADABLE instead of a name that looks
    /// ready, a press says why it is silent, and a reconnect does not
    /// repeat the notice.
    @Published private(set) var sampleFaults: [Int: SampleFault] = [:]

    /// Where the sampler lands — the master deck by default, or a deck
    /// the DJ pinned it to, or both. Persisted under `dub.samplerOutput`.
    @Published var samplerOutput: RackOutput {
        didSet { UserDefaults.standard.set(samplerOutput.rawValue, forKey: Self.kSamplerOutput) }
    }
    /// Same for the siren. Persisted under `dub.sirenOutput`.
    @Published var sirenOutput: RackOutput {
        didSet {
            UserDefaults.standard.set(sirenOutput.rawValue, forKey: Self.kSirenOutput)
            // The level per deck goes with the output (`sirenLevel`).
            syncSiren()
        }
    }

    /// The siren box's DUB knob, 0…1 — one knob for the one box, written
    /// to both decks (`setSirenDubOnRack`) so re-pinning the output never
    /// lands on a deck with a different echo. Persisted under
    /// `dub.sirenDub`: it used to start dry at every launch, and 0 is
    /// not "a little echo", it is no echo rendered at all.
    @Published var sirenDub: Double {
        didSet { UserDefaults.standard.set(sirenDub, forKey: Self.kSirenDub) }
    }

    /// The shot the box last fired, as a bank index — the display keeps
    /// its name after the tail has gone; `nil` until the first press.
    @Published var lastSirenShot: Int?
    private static let kSamplerOutput = "dub.samplerOutput"
    private static let kSirenOutput = "dub.sirenOutput"
    private static let kSirenDub = "dub.sirenDub"

    /// The sampler's output rule resolved against the current master.
    var samplerOutputState: RackOutputState {
        RackOutputState(samplerOutput, focused: focusedDeckForGridNudge, fxDeck: dubFxDeck)
    }

    /// The siren's output rule resolved against the current master.
    var sirenOutputState: RackOutputState {
        RackOutputState(sirenOutput, focused: focusedDeckForGridNudge, fxDeck: dubFxDeck)
    }

    /// What every sampler slot is doing — sounding, and how far through.
    /// Refreshed by the 30 Hz poll; only republished when something
    /// changed, so an idle rack costs the view nothing. Lives on
    /// `samplerStore`, not here: while a sample sounds it changes every
    /// poll, and on the model that rebuilt the library with it.
    let samplerStore = SamplerStore()
    private(set) var samplerVoices: [SamplerSlotTelemetry] {
        get { samplerStore.voices }
        set { samplerStore.voices = newValue }
    }

    /// What each deck was showing before Quick Scratch took it — the
    /// whole `DeckState`, restored with `adoptLoadedTrack` on release.
    /// The engine parks the audio; this parks the metadata.
    private var quickScratchParked: [DeckSide: DeckState] = [:]
    /// The same for a deck *hosting* a doubled tune: what it showed
    /// before the tune landed, given back when the tune leaves.
    private var doubleHostParked: [DeckSide: DeckState] = [:]
    /// When each deck's scratch went on. The poll treats the engine as
    /// the authority on whether a scratch is still engaged, but the
    /// engage command lands on the next audio block, and a poll tick in
    /// that window would read "nothing engaged" and undo the press.
    private var quickScratchEngagedAt: [DeckSide: Date] = [:]

    /// M26a manual Prep ↔ Performance override, for this session only.
    /// `nil` = follow hardware auto-detect (the shipping default).
    /// Non-nil wins over auto-detect **only while a DJ interface is
    /// present and the vinyl-recording toggle is on**; unplugging the
    /// interface clears it (see `reevaluateModeForDeviceChange`), so
    /// the fail-safe fallback is always auto-Prep.
    ///
    /// Not persisted. It used to be, so the last PREP or REC press
    /// with the interface plugged in carried into the next launch and
    /// Dub opened in Prep at the turntables (2026-11-27). Unplugging
    /// only cleared it while Dub was running. A launch follows the
    /// hardware, as the manual says; an unfinished rip is still
    /// offered the moment Prep is opened.
    ///
    /// Mode re-detection + the engine restart go through
    /// `setModeOverride(_:)` so the hot-plug path can clear the
    /// override without triggering a second restart.
    @Published private(set) var modeOverride: EngineMode?

    /// Where versions before 2026-11-27 saved the override. Removed at
    /// launch so a stale `prep` can't come back with an older build.
    private static let kRetiredModeOverride = "dub.modeOverride"

    /// User-facing setter for the status-strip PREP / PERF switch.
    /// Re-runs detection and restarts the engine exactly like the
    /// hot-plug auto-detect transition (there is deliberately no
    /// separate teardown path to fork).
    func setModeOverride(_ mode: EngineMode?) {
        guard modeOverride != mode else { return }
        modeOverride = mode
        applyAutoDetect()
        applyConfig()
    }

    /// M15 echo-out feature toggle (Preferences ▸ FX). When on, each deck's
    /// pads show a single ECHO OUT button (1-beat, 100 % wet, PRD §6.3). When
    /// off, the button is hidden and any engaged echo is dropped. Default on.
    /// Persisted in `UserDefaults` under `dub.echoOutEnabled`.
    @Published var echoOutEnabled: Bool {
        didSet {
            UserDefaults.standard.set(echoOutEnabled, forKey: Self.kEchoOutEnabled)
            if !echoOutEnabled { disengageAllEcho() }
        }
    }

    private static let kEchoOutEnabled = "dub.echoOutEnabled"

    /// M16 dub-siren feature toggle (Preferences ▸ FX). When on, each deck's
    /// siren box is on the rack bar (PRD §6.3). Off hides it and drops any
    /// held siren. Default on. Persisted under `dub.sirenEnabled`.
    @Published var sirenEnabled: Bool {
        didSet {
            UserDefaults.standard.set(sirenEnabled, forKey: Self.kSirenEnabled)
            if sirenEnabled { syncSiren() } else { disengageAllSiren() }
        }
    }

    private static let kSirenEnabled = "dub.sirenEnabled"

    /// Keep the dub siren's echo on the deck's beat: the DUB knob says how
    /// long, the echo takes the nearest length that is on the beat. Default
    /// on (2026-12-22): one knob that always sounds right has to be in time.
    @Published var sirenDelaySync: Bool {
        didSet { UserDefaults.standard.set(sirenDelaySync, forKey: Self.kSirenDelaySync) }
    }

    private static let kSirenDelaySync = "dub.sirenDelaySync"

    /// Which snare the siren's SNARE key plays, by name: Roots, Fat or Heavy.
    /// The DJ's taste, set once, so it is a preference and not another
    /// control on the box (Daniel, 2026-12-23).
    @Published var sirenSnare: String {
        didSet {
            UserDefaults.standard.set(sirenSnare, forKey: Self.kSirenSnare)
            syncSirenSnare()
        }
    }

    let sirenSnareLabels: [String] = sirenSnareNames()

    private static let kSirenSnare = "dub.sirenSnare"
    static let sirenSnareDefault = "Fat"

    /// Vintage-FX rack feature toggle (Preferences ▸ FX). When on, each deck's
    /// pads carry the FX RACK panel (spring reverb · RE-201 space echo · Big
    /// Knob HPF · phaser, each a toggle + one macro super-knob, PRD §6.3). Off
    /// hides it and bypasses any engaged rack effect. Default on. Persisted
    /// under `dub.rackFxEnabled`.
    @Published var rackFxEnabled: Bool {
        didSet {
            UserDefaults.standard.set(rackFxEnabled, forKey: Self.kRackFxEnabled)
            if !rackFxEnabled { disengageAllRackFx() }
        }
    }

    private static let kRackFxEnabled = "dub.rackFxEnabled"

    /// Preferences ▸ Alpha: the master switch for features that work but
    /// are not finished. Off by default, and off it hides every one of them
    /// whatever its own switch says, so a DJ who turned one on before it was
    /// gated does not find it on a gig (Daniel, 2026-11-12: DUB FX waits
    /// until the rest of 1.0 is done). Persisted under `dub.alphaFeatures`.
    @Published var alphaFeaturesEnabled: Bool {
        didSet {
            UserDefaults.standard.set(alphaFeaturesEnabled, forKey: Self.kAlphaFeatures)
            if !alphaFeaturesEnabled { leaveDubFxEverywhere() }
            syncFollowingGrid()
        }
    }

    private static let kAlphaFeatures = "dub.alphaFeatures"

    /// The DUB FX channel's own switch (Preferences ▸ Alpha, F-38). When on,
    /// each deck's source switch grows a fourth position, `DUB FX`: the deck
    /// stops being a turntable and becomes the outboard rack on the mixer's
    /// send. Default off — it is the dub DJ's feature, and a fourth segment
    /// on the switch is chrome a scratch set never uses. Turning it off puts
    /// any FX deck back on its internal clock. Persisted under
    /// `dub.dubFxEnabled`. Read `dubFxAvailable`, not this.
    @Published var dubFxEnabled: Bool {
        didSet {
            UserDefaults.standard.set(dubFxEnabled, forKey: Self.kDubFxEnabled)
            if !dubFxEnabled { leaveDubFxEverywhere() }
        }
    }

    private static let kDubFxEnabled = "dub.dubFxEnabled"

    /// Preferences ▸ Alpha: a beat grid that follows the band. On, a
    /// track whose band wanders off any even grid — live reggae, soul,
    /// rock — gets a line on each beat it played, worked out when the
    /// track loads; a steady track keeps its even grid. Off, every grid
    /// is even, as before. Nothing is stored, so it is undone by turning
    /// it off and loading the track again. Persisted under
    /// `dub.followingGrid`.
    @Published var followingGridEnabled: Bool {
        didSet {
            UserDefaults.standard.set(followingGridEnabled, forKey: Self.kFollowingGrid)
            syncFollowingGrid()
        }
    }

    private static let kFollowingGrid = "dub.followingGrid"

    /// Tell the engine whether the next load may follow the band, and the
    /// library whether to show moving grids.
    private func syncFollowingGrid() {
        engine.setFollowingGrid(on: alphaFeaturesEnabled && followingGridEnabled)
        libraryModel.movingGridsShown = alphaFeaturesEnabled && followingGridEnabled
    }

    /// DUB FX is on the surface: its own switch, behind the alpha one.
    var dubFxAvailable: Bool { alphaFeaturesEnabled && dubFxEnabled }

    /// Preferences ▸ Beta: follow MWM Phase by counting its signal. A TC
    /// deck whose calibration recognises Phase — a flat tone with no
    /// position code — takes its position from the tone's own cycles, so a
    /// sample stays under the sticker; off, Phase is read for its speed
    /// only and drifts tens of milliseconds over a couple of minutes of
    /// juggling (measured 2026-11-24). Takes effect at once. Persisted
    /// under `dub.phaseCounting`.
    @Published var phaseCountingEnabled: Bool {
        didSet {
            UserDefaults.standard.set(phaseCountingEnabled, forKey: Self.kPhaseCounting)
            engine.setPhaseCounting(on: phaseCountingEnabled)
        }
    }

    private static let kPhaseCounting = "dub.phaseCounting"

    /// The deck that is the DUB FX channel right now, if one is.
    var dubFxDeck: DeckSide? {
        if deckA.isDubFx { return .a }
        if deckB.isDubFx { return .b }
        return nil
    }

    // MARK: Map mode (M18)

    /// MAP on the status strip: every bindable control draws its cap and
    /// a ring, and a click arms it for the next key. Off, the armed
    /// control is dropped too — nothing waits for a key behind a mode
    /// that is no longer showing.
    @Published var mapMode: Bool = false {
        didSet { if !mapMode { mapArmed = nil } }
    }

    /// The control waiting for a key, while map mode is on.
    @Published var mapArmed: DubAction? = nil

    /// A control was clicked in map mode: arm it, or disarm it if it was
    /// the one already waiting.
    func armForMapping(_ action: DubAction) {
        guard mapMode, action.isRemappable else { return }
        mapArmed = (mapArmed == action) ? nil : action
    }

    /// Preferences ▸ Keys arming an action that has no control on the
    /// surface (`DubKeymap.buttonless`). Map mode need not be on — the
    /// key monitor takes the next key for whatever is armed.
    func armFromPreferences(_ action: DubAction) {
        guard action.isRemappable else { return }
        mapArmed = (mapArmed == action) ? nil : action
    }

    /// A key arrived while a control was armed: bind it. The chord takes
    /// the key from whatever else held it (`DubKeymapStore.bind`).
    func bindArmedControl(code: UInt16, characters: String?, flags: NSEvent.ModifierFlags) {
        guard let action = mapArmed else { return }
        let command = flags.contains(.command), shift = flags.contains(.shift)
        let control = flags.contains(.control), option = flags.contains(.option)
        let chord = DubKeyChord(
            code: code, command: command, shift: shift, control: control, option: option,
            legend: DubKeyChord.legend(
                code: code, characters: characters, command: command,
                shift: shift, control: control, option: option))
        DubKeymapStore.shared.bind(action, to: chord)
        mapArmed = nil
    }

    /// ⌫ on an armed control: leave it with no key.
    func unbindArmedControl() {
        guard let action = mapArmed else { return }
        DubKeymapStore.shared.clear(action)
        mapArmed = nil
    }

    /// Escape: stop waiting, keep whatever the control had.
    func cancelMapping() {
        mapArmed = nil
    }

    /// The FX rack's key bindings fire on whichever deck is the channel.
    func fxToggleFromKey(_ unitIndex: Int) {
        guard let side = dubFxDeck, let unit = FxRackUnit(rawValue: unitIndex) else { return }
        toggleFxRackSlot(side, unit.slot)
    }

    func fxKickFromKey() {
        guard let side = dubFxDeck else { return }
        kickFxSpring(side)
    }

    func fxHoldFromKey() {
        guard let side = dubFxDeck else { return }
        toggleFxSpaceEchoHold(side)
    }

    func fxTapFromKey() {
        guard let side = dubFxDeck else { return }
        tapFxEcho(side)
    }

    /// Per-source library-import enables (Preferences ▸ Libraries). When a
    /// source is on, Dub scans its default folder (`~/Music/_Serato_`,
    /// `~/Documents/Native Instruments/Traktor*/collection.nml`, the iTunes
    /// `Library.xml`) on launch and the moment it's toggled on. Default off:
    /// the DJ opts in to each external library. Persisted in `UserDefaults`.
    @Published var seratoImportEnabled: Bool {
        didSet { UserDefaults.standard.set(seratoImportEnabled, forKey: Self.kSeratoImport) }
    }
    @Published var traktorImportEnabled: Bool {
        didSet { UserDefaults.standard.set(traktorImportEnabled, forKey: Self.kTraktorImport) }
    }
    @Published var rekordboxImportEnabled: Bool {
        didSet { UserDefaults.standard.set(rekordboxImportEnabled, forKey: Self.kRekordboxImport) }
    }
    @Published var itunesImportEnabled: Bool {
        didSet { UserDefaults.standard.set(itunesImportEnabled, forKey: Self.kItunesImport) }
    }

    /// The apps whose libraries are out of the sidebar (Daniel,
    /// 2026-11-22: "i use itunes and want traktor beatgrids. i dont care
    /// about the traktor collection node"). The switch above says whether
    /// an app's grids, keys and cues are used; this only says whether its
    /// library is shown. Hidden means hidden: its playlists leave the
    /// sidebar and a track reachable only through it leaves the search.
    @Published private(set) var sidebarHiddenSources: Set<String> = []

    func isHiddenInSidebar(_ kind: ImportedSourceKind) -> Bool {
        sidebarHiddenSources.contains(kind.sourceTag)
    }

    func setHiddenInSidebar(_ kind: ImportedSourceKind, hidden: Bool) {
        var next = sidebarHiddenSources
        if hidden { next.insert(kind.sourceTag) } else { next.remove(kind.sourceTag) }
        guard next != sidebarHiddenSources else { return }
        sidebarHiddenSources = next
        UserDefaults.standard.set(next.sorted().joined(separator: ","), forKey: Self.kSidebarHidden)
        reloadImportedSources()
        libraryModel.analysisGeneration &+= 1
    }

    /// The apps a search does not look through: hidden in the sidebar,
    /// or switched off.
    var searchHiddenSources: [String] {
        Array(sidebarHiddenSources.union(disabledSourceTags)).sorted()
    }

    private static let kSidebarHidden = "dub.sidebarHiddenSources"
    private static let kSeratoImport = "dub.seratoImportEnabled"
    private static let kTraktorImport = "dub.traktorImportEnabled"
    private static let kRekordboxImport = "dub.rekordboxImportEnabled"
    private static let kItunesImport = "dub.itunesImportEnabled"

    /// The Apple Music library XML the DJ chose in Preferences ▸ Library;
    /// nil follows the default location. Music's libraries are separate
    /// files, and a DJ who keeps one for gigs points Dub at that one.
    /// Which app's grid, key and pad cues a track gets when several have
    /// one: `serato`, `rekordbox`, `traktor`, first first (FFI 90). Kept in
    /// the library, read when it opens; Preferences ▸ Library sets it.
    @Published private(set) var importOrder: [String] = ["serato", "rekordbox", "traktor"]

    /// Low end of the DJ's tempo range (FFI 91): a song whose genre says
    /// nothing about tempo is read in `[low, 2 × low)` BPM, so half and
    /// double never trade places. Kept in the library, read when it opens;
    /// Preferences ▸ Library sets it.
    @Published private(set) var tempoRangeLow: Double = WaveformAppModel.tempoRangeChoices[2]

    /// The ranges on offer, by their low end: 60–120 … 100–200.
    static let tempoRangeChoices: [Double] = [60, 68, 78, 88, 100]

    /// Set the tempo range. The library keeps it and analyses by it; the
    /// engine gets a copy for songs loaded from outside the library. Grids
    /// already stored are left alone.
    func setTempoRangeLow(_ low: Double) {
        guard libraryModel.libraryIsOpen, low != tempoRangeLow else { return }
        do {
            try library.setTempoRangeLow(low: low)
            try engine.setTempoRangeLow(low: low)
            tempoRangeLow = low
        } catch {
            surfaceError("Couldn't change the tempo range: \(error.localizedDescription)")
        }
    }

    func isSourceEnabled(_ kind: ImportedSourceKind) -> Bool {
        switch kind {
        case .serato: return seratoImportEnabled
        case .traktor: return traktorImportEnabled
        case .rekordbox: return rekordboxImportEnabled
        case .itunes: return itunesImportEnabled
        }
    }

    /// The apps switched off in Preferences ▸ Library, as the library
    /// names them.
    private var disabledSourceTags: [String] {
        ImportedSourceKind.allCases.filter { !isSourceEnabled($0) }.map(\.sourceTag)
    }

    /// An app switched on or off (Daniel, 2026-11-18: Serato off left its
    /// node and its grids in place). Off, its node goes and the library
    /// stops counting its grids, keys, cues and names — those read from
    /// inside the files too — re-picking every track; on, they come
    /// straight back and the app is read again.
    func sourceSwitched(_ kind: ImportedSourceKind) {
        guard libraryModel.libraryIsOpen else { return }
        reloadImportedSources()
        let library = self.library
        let off = disabledSourceTags
        Task { @MainActor in
            let result: Result<Void, Error> = await Task.detached(priority: .userInitiated) {
                do {
                    try library.setDisabledSources(sources: off)
                    return .success(())
                } catch {
                    return .failure(error)
                }
            }.value
            switch result {
            case .success:
                libraryModel.analysisGeneration &+= 1
                if isSourceEnabled(kind) { scanEnabledSources() }
            case .failure(let err):
                surfaceError("Couldn't switch \(kind.label): \(err.localizedDescription)")
            }
        }
    }

    /// Set the order. Every track the DJ hasn't locked, tapped or keyed by
    /// hand is re-picked, a couple of thousand rows, so off the main actor;
    /// the browser redraws when it lands.
    func setImportOrder(_ order: [String]) {
        guard libraryModel.libraryIsOpen, order != importOrder else { return }
        let previous = importOrder
        importOrder = order
        let library = self.library
        Task { @MainActor in
            let result: Result<Void, Error> = await Task.detached(priority: .userInitiated) {
                do {
                    try library.setImportOrder(order: order)
                    return .success(())
                } catch {
                    return .failure(error)
                }
            }.value
            switch result {
            case .success:
                libraryModel.analysisGeneration &+= 1
                refreshLibraryStats()
            case .failure(let err):
                importOrder = previous
                surfaceError("Couldn't change the app order: \(err.localizedDescription)")
            }
        }
    }

    @Published var itunesLibraryPath: String? {
        didSet { UserDefaults.standard.set(itunesLibraryPath, forKey: Self.kItunesLibraryPath) }
    }
    private static let kItunesLibraryPath = "dub.itunesLibraryPath"

    // MARK: Live engine state

    @Published private(set) var isRunning: Bool = false
    /// Most recent transient error to surface to the user. Mutated
    /// only via `surfaceError(_:)` so the auto-clear timer stays
    /// consistent. Status-strip + Preferences both read this.
    @Published private(set) var lastError: String? = nil
    /// True iff the most recent Start opened the engine in
    /// two-deck mode (Timecode + non-empty deck-B channels).
    @Published private(set) var twoDeckMode: Bool = false

    // MARK: Per-deck state (M10.5b)

    /// Each deck's state lives on its own store (`ModelStores.swift`), so
    /// a deck's change rebuilds the views that observe it — the performance
    /// surface, the overview — and not the library, the status strip or
    /// the root. These read and write through.
    let deckStoreA = DeckStore(label: "deck A")
    let deckStoreB = DeckStore(label: "deck B")
    private(set) var deckA: DeckState {
        get { deckStoreA.state }
        set {
            deckStoreA.state = newValue
            noteDeckTrackIds()
        }
    }
    private(set) var deckB: DeckState {
        get { deckStoreB.state }
        set {
            deckStoreB.state = newValue
            noteDeckTrackIds()
        }
    }

    func deckStore(_ side: DeckSide) -> DeckStore {
        side == .a ? deckStoreA : deckStoreB
    }

    /// The library rows loaded on each deck — all the library needs of
    /// the decks, published only when a load changes it. The library's
    /// on-deck markers used to refresh only because every deck change
    /// rebuilt the library.
    struct DeckTrackIds: Equatable {
        var a: String?
        var b: String?
    }
    @Published private(set) var deckTrackIds = DeckTrackIds()

    private func noteDeckTrackIds() {
        let ids = DeckTrackIds(
            a: deckStoreA.state.loadedLibraryTrackId, b: deckStoreB.state.loadedLibraryTrackId)
        if ids != deckTrackIds { deckTrackIds = ids }
    }

    /// Master deck per PRD §6.4 (sticky single-master). `nil` only
    /// while the engine is stopped.
    @Published private(set) var masterDeck: DeckSide? = nil {
        didSet { if masterDeck != oldValue { updateMatchReference() } }
    }

    // MARK: Vinyl rip (M26a)
    //
    // Stored state for the rip lifecycle; the methods live in
    // `WaveformAppModel+Rip.swift`. Everything below is only ever
    // touched on the main actor.

    /// UI-facing rip lifecycle phase. `.none` when no rip flow is
    /// active; drives which of PrepRipBar / RipLiveOverview /
    /// RipSplitMarkerOverlay / RipReviewPanel are mounted.
    @Published var ripPhase: RipUiPhase = .none

    /// The review is a committed rip reopened with Re-split: leaving it
    /// puts the rip back as it was, so the panel offers "Leave re-split"
    /// where a new recording has "Discard side…".
    @Published var ripIsResplit = false

    /// Which track of the side is rolling in review — the one card
    /// that shows a pause glyph. Republished from the rip poll, and
    /// only when it actually changes (a boundary crossing or a
    /// transport flip), because the review cards carry live text
    /// fields and must not rebuild at the poll's rate.
    @Published var ripPlayingSegment: UInt32? = nil

    /// 10 Hz value snapshot of `ripSession.status()` (phase, elapsed,
    /// level, stop reason, error). `nil` while no session exists.
    @Published var ripStatus: RipUiStatus? = nil

    /// Split markers / derived segments, refetched whenever the
    /// session's generation counter moves (or immediately after a
    /// successful local edit, for responsiveness).
    @Published var ripSplits: [RipSplit] = []
    @Published var ripSegments: [RipSegment] = []

    /// Commit progress, polled while the encode + import worker runs.
    @Published var ripJobs: RipJobProgress? = nil

    /// M26c — recognition summary, polled while the worker runs. `nil`
    /// until a pass has been asked for.
    @Published var ripRecognition: RipRecognitionUi? = nil
    /// The collection's genres, most-used first, for the review's genre
    /// field. Loaded when the review opens.
    @Published private(set) var ripGenres: [String] = []
    /// Bumped when names arrive in the plan from outside a row (Use all),
    /// so the rows re-seed their fields from the session. A row's own
    /// edits coming back through the poll must not re-seed it — that
    /// reset the field mid-typing and it blinked (rig, 2026-09-25).
    @Published private(set) var ripMetadataRevision: Int = 0

    func refreshRipGenres() {
        guard libraryModel.libraryIsOpen else { return }
        ripGenres = (try? library.distinctGenres(limit: 500)) ?? []
    }

    func noteRipMetadataReplaced() {
        ripMetadataRevision &+= 1
    }

    /// M26b — unfinished rips found on disk, offered above the rip bar
    /// on Prep entry. Empty once dismissed or resumed.
    @Published var ripRecoverable: [RipRecoverable] = []

    /// Live FFI session handle. Not published — every UI-visible
    /// consequence flows through the published mirrors above.
    var ripSession: DubRipSession? = nil

    /// 10 Hz poll driving the mirrors; alive only while
    /// `ripSession != nil`.
    var ripPollTimer: Timer? = nil
    var ripLastGeneration: UInt64 = 0

    /// Cancellable 6 s audition auto-pause (marker double-click /
    /// segment-card audition buttons).
    var ripAuditionTask: Task<Void, Never>? = nil

    /// Auto-clears the `.done` confirmation back to `.none`.
    var ripDoneClearTask: Task<Void, Never>? = nil

    // MARK: FS-browser selection (M10.5b)

    /// FS-browser selection now lives on `LibraryAppModel` so a
    /// library / browser row click does not fire
    /// `WaveformAppModel.objectWillChange` and therefore does not
    /// cascade through `PerformanceView` / both waveform Metal
    /// views / both `TrackOverviewView`s. See
    /// `LibraryAppModel.browserSelection` for the full rationale.
    /// Callers should read / write `librarySelection.browserSelection`.

    // MARK: Library (M11d)

    /// Shared library handle backing the M11d browser. Construction
    /// is cheap (no SQLite connection until `openLibrary()` lands).
    /// The handle outlives any one browser view, so search results
    /// and import progress survive transient view churn (sidebar
    /// switches, window resize, etc.).
    let library: DubLibrary = DubLibrary()

    /// M11d.7 per-deck tap-to-grid controllers.
    private let tapToGridA = TapToGridController()
    private let tapToGridB = TapToGridController()

    /// Per-deck published surfaces for the deck-header BPM column
    /// tap-session indicators (`(N)` count chip + italic rolling
    /// preview). Held as plain `let`s (not `@Published`) so a tap
    /// only invalidates the `DeckHeader` that observes the matching
    /// session — `PerformanceView`, `LibraryView`, and both
    /// `TrackOverviewView`s stay inert.
    /// See `TapSessionViewModel`'s doc for the rationale.
    let tapSessionA = TapSessionViewModel()
    let tapSessionB = TapSessionViewModel()

    private func tapToGrid(for side: DeckSide) -> TapToGridController {
        side == .a ? tapToGridA : tapToGridB
    }

    func tapSession(for side: DeckSide) -> TapSessionViewModel {
        side == .a ? tapSessionA : tapSessionB
    }

    /// Each deck's SIGNAL drawer: open, and what it does by itself at
    /// the session's first calibration. Kept here because Prep takes the
    /// Performance surface down and it has to come back as it was; plain
    /// `let`s for the same reason as the tap sessions, so only the
    /// drawer redraws when it moves. `-signalOpen` starts both open, for
    /// profiling the panel.
    let signalDrawerA = SignalDrawer(open: ProcessInfo.processInfo.arguments.contains("-signalOpen"))
    let signalDrawerB = SignalDrawer(open: ProcessInfo.processInfo.arguments.contains("-signalOpen"))

    func signalDrawer(for side: DeckSide) -> SignalDrawer {
        side == .a ? signalDrawerA : signalDrawerB
    }

    private func wireTapToGridControllers() {
        tapToGridA.onTapCountChanged = { [weak self] count in
            self?.tapSessionA.tapCount = count
        }
        tapToGridA.onCommit = { [weak self] taps, whilePlaying in
            self?.commitTapGrid(side: .a, playheadTimes: taps, whilePlaying: whilePlaying)
        }
        tapToGridA.onRollingBpmChanged = { [weak self] bpm in
            self?.tapSessionA.rollingBpm = bpm
        }
        tapToGridB.onTapCountChanged = { [weak self] count in
            self?.tapSessionB.tapCount = count
        }
        tapToGridB.onCommit = { [weak self] taps, whilePlaying in
            self?.commitTapGrid(side: .b, playheadTimes: taps, whilePlaying: whilePlaying)
        }
        tapToGridB.onRollingBpmChanged = { [weak self] bpm in
            self?.tapSessionB.rollingBpm = bpm
        }
    }

    /// PRD-BEATS §4.2 + §7 gates 8 & 9. The deck-header BPM column
    /// is the only entry point for tap-tempo. We gate the tap here
    /// rather than inside `TapToGridController` so the controller
    /// stays a pure session collector: locked-grid rejection (§3.5
    /// "lock is absolute") and transport-playing precondition for
    /// the 3+ tap dispatch (§4.2 "no audible reference") live in
    /// the UI layer where the deck state is authoritative.
    func handleTapForGrid(_ side: DeckSide) {
        guard isRunning else { return }
        // During a rip deck A is the whole side, a temporary track that
        // encode throws away; each track gets its own grid when it
        // encodes. The header hides the control; this closes the key.
        guard ripPhase == .none else { return }
        let deck = state(for: side)
        guard deck.hasTrack, deck.bpm != nil else { return }
        if deck.gridLocked {
            return
        }
        let tapController = tapToGrid(for: side)
        let isPlaying = deck.isPlaying
        // Use the *extrapolated* playhead, not the raw audio-thread
        // publish. The visible waveform / grid is rendered using
        // `positionSnapshotAtHostTime(nextVsync)`, which extrapolates
        // forward through the publish-to-vsync gap. The old
        // `engine.position(...)` path returned `position_secs` from
        // the end of the last audio block (~10–25 ms older than the
        // displayed frame), so the captured `tap_secs` lived in a
        // different clock domain than what the user sees on screen.
        // `set_bar_phase` honours `tap_secs` bit-exact (PRD-BEATS §4.1
        // Round 8 — "tap IS the downbeat"), so any input-side offset
        // shows up directly as a visible "marker lands a bit before
        // the transient I clicked" misalignment. `positionSnapshot()`
        // extrapolates to wall-clock now, which is within ±8 ms of
        // the last-displayed frame on a 60 Hz panel.
        //
        // This is ALREADY the audible position: the engine pairs the
        // published playhead with CoreAudio's output timestamp
        // (`inTimeStamp.mHostTime` + block duration — see
        // `DeckSharedState::publish_host_ns_override`), so extrapolating
        // to "now" yields the position coming out of the speakers, not
        // the one being rendered. No separate output-latency subtraction
        // is needed (and doing it double-counts the buffer/safety
        // offset). xwax derives position from the timecode; Mixxx
        // anchors the visual playhead to the output buffer timing — same
        // idea.
        let playhead = engine.positionSnapshot(deckIdx: side.ffiDeckIdx).elapsedSecs
        // Paused decks dispatch a single set-the-1 immediately
        // through a dedicated path that drops any stale buffered
        // session first. PRD-BEATS §4.2 + gate 9 already rejects
        // the 3+ tap upgrade on paused decks (the user can't hear
        // the track), so the 1.5 s idle window adds zero value;
        // worse, when the user pauses inside a still-fresh playing
        // tap window the buffered playing-tap playhead would leak
        // into the paused commit and the yellow downbeat would
        // land at the prior tap's position instead of the user's
        // current click. `commitSingleTap` cancels that buffer
        // before dispatching the fresh playhead, and the
        // `persistTapGrid` `seekGeneration` bump forces a paused
        // MTKView redraw on the same vsync so the marker snaps
        // into place without requiring Play.
        if !isPlaying {
            tapController.commitSingleTap(playheadSecs: playhead)
            return
        }
        // Playing-deck tap session: 1.5 s idle window so the user
        // can extend a 1-tap set-the-1 into a 3+ tap constrained
        // re-analysis without us committing too early. Locked-grid
        // rejection (§3.5) and the upgrade precondition
        // (§4.2 / gate 9) already passed above.
        tapController.tap(playheadSecs: playhead)
    }

    /// Library / analysis / relocate UI surface, owned as a
    /// separate `ObservableObject` so library mutations don't
    /// invalidate `PerformanceView`. Held as a plain `let` (not
    /// `@Published`) — observers subscribe via
    /// `model.libraryModel` directly. See `LibraryAppModel` for
    /// the field-by-field rationale.
    let libraryModel = LibraryAppModel()

    /// M11d.6 round 2 — selection side-channel split out of
    /// `LibraryAppModel`. Holds `browserSelection`,
    /// `selectedLibraryTrackId`, `selectedLibraryTrack`. The
    /// rationale lives in `LibrarySelectionModel`'s header
    /// comment; tl;dr the three fields are **never read** from
    /// `LibraryView`'s body, only written, so observing them
    /// from there is a pure wasted-cascade cost on every row
    /// click. The new model is observed only by call sites that
    /// actually consume the selection (the deck load path and
    /// the Space-loader).
    let librarySelection = LibrarySelectionModel()

    /// Unix-seconds boundary for the "Just Imported" smart crate
    /// per PRD §8.5.2. Captured at app launch so a DJ who plugs in
    /// a USB stick 10 minutes before the gig sees exactly the
    /// tracks they imported during this session.
    let appLaunchUnixSeconds: Int64 = Int64(Date().timeIntervalSince1970)

    /// M11c.1 — set of track UUIDs currently in flight. Guards
    /// against double-analyzing the same track when the user
    /// rapid-fires Space + Right-click → Analyze, and is consulted
    /// before queueing each batch-analyze entry.
    private var analyzingTrackIds: Set<String> = []

    // MARK: Private state

    /// Sticky master from the previous round when neither deck is
    /// currently playing. Starts at `.a` so the cold-launch UI has
    /// a definite anchor.
    private var stickyMaster: DeckSide = .a
    private var lastPlayStart: [DeckSide: Date] = [:]
    private var settledPlay: [DeckSide: SettledPlay] = [:]

    /// Polling timer for the deck-chrome `@Published` mirrors
    /// (`hasTrack`, `isPlaying`, `durationSecs`, `peaksGeneration`,
    /// `errorFlashUntil`, etc.). Runs at ~10 Hz — the deck-header
    /// chrome doesn't need frame-accurate updates because the
    /// **time row reads `engine.position(deckIdx:)` directly via
    /// the `LiveDeckTimeText` `TimelineView` subtree** and the
    /// Metal waveform refreshes off its own `CVDisplayLink` /
    /// peak-generation observer. Pre-fix the timer ran at 30 Hz,
    /// which meant `WaveformAppModel.deckA` / `.deckB` republished
    /// 30× per second on top of any genuine state change. The
    /// resulting SwiftUI invalidation cascade competed with the
    /// 60 Hz Metal render thread for main-actor time and shaved a
    /// visible margin off waveform smoothness during playback.
    /// 10 Hz keeps the worst-case latency for chrome that **does**
    /// react to polled values (PRD §6.1.2 Panic-Play pill, M11
    /// peaks-generation swap, `errorFlashUntil` clear) ≤100 ms —
    /// well inside human perception while cutting the cascade
    /// frequency by 3×. Disabled when the engine isn't running.
    private var pollTimer: Timer?
    private static let pollIntervalSecs: TimeInterval = 1.0 / 10.0

    /// Throttles the lazy `engine.beatGrid` poll in `readDeckState`
    /// while BPM is still pending. The Metal renderer already
    /// refreshes the grid every draw frame until latched; hitting
    /// the FFI on every 30 Hz deck poll as well was redundant main-
    /// thread work that occasionally stacked with a Metal draw and
    /// delayed transport clicks.
    private var bpmPollTick: [DeckSide: UInt] = [.a: 0, .b: 0]

    /// Candidate platter pitch and how many polls it has held still —
    /// the gate in front of `DeckState.tempoPitchPercent`. Model state
    /// rather than deck state: it changes on most polls and `DeckState`
    /// is published, so putting it there would republish the deck at
    /// 30 Hz for a value no view reads.
    private var tempoPitchSteady: [DeckSide: (candidate: Double, polls: Int)] = [:]

    /// Pending auto-clear task for `lastError`. Cancelled if a new
    /// error supersedes the previous one within the visibility
    /// window.
    private var lastErrorClearTask: Task<Void, Never>?
    /// Ten seconds: five was gone before a DJ mid-mix looked up to read
    /// it (Daniel, 2026-11-15).
    private static let errorVisibilitySecs: UInt64 = 10_000_000_000

    /// M11d.4 — long-lived background missing-files scanner.
    /// Started lazily after the first library open, cancelled
    /// on app shutdown. Runs at `.background` priority with a
    /// 30 s tick inside a batch and a 5 min nap when there's
    /// nothing to do, per PRD §8.5.5 "rate-limited so it does
    /// not trash SSD lifetime".
    private var libraryScannerTask: Task<Void, Never>?

    // MARK: Init / deinit

    init() {
        self.engine = DubEngine()
        self.allowLoadIntoRunningDeckInPerformance =
            UserDefaults.standard.bool(forKey: Self.kAllowLoadIntoRunningDeck)
        // Default ON: `bool(forKey:)` can't distinguish "unset" from
        // "false", so read the raw object and fall back to `true` when
        // the key has never been written.
        self.loudnessAutoGainEnabled =
            UserDefaults.standard.object(forKey: Self.kLoudnessAutoGain) as? Bool ?? true
        self.cueSnapToGridEnabled =
            UserDefaults.standard.object(forKey: Self.kCueSnapToGrid) as? Bool ?? true
        self.historyHintEnabled =
            UserDefaults.standard.object(forKey: Self.kHistoryHint) as? Bool ?? true
        // M26a — vinyl recording defaults OFF, so plain `bool(forKey:)`
        // ("unset" → false) is the correct cold-boot value. The mode
        // override is rehydrated *before* `applyAutoDetect()` below so
        // a persisted PREP pin takes effect on the first detection.
        self.vinylRecordingEnabled =
            UserDefaults.standard.bool(forKey: Self.kVinylRecording)
        // M26c — all three default to "off / empty": recognition is
        // opt-in and does nothing at all until a key is supplied.
        self.acoustIdKey =
            UserDefaults.standard.string(forKey: Self.kAcoustIdKey) ?? ""
        self.ripIdentifyPressing =
            UserDefaults.standard.bool(forKey: Self.kRipIdentifyPressing)
        // R-42: the token is a user credential, so it comes from the
        // Keychain — dragging any plaintext copy an earlier build left
        // in the preferences plist across on the way.
        // Decoded into locals first: `self` cannot be read here until
        // every stored property is initialised.
        self.sampleBank = SampleBank(
            persisted: UserDefaults.standard.string(forKey: Self.kSampleBank) ?? "")
        self.samplerOutput = UserDefaults.standard.string(forKey: Self.kSamplerOutput)
            .flatMap(RackOutput.init(rawValue:)) ?? .auto
        self.sirenOutput = UserDefaults.standard.string(forKey: Self.kSirenOutput)
            .flatMap(RackOutput.init(rawValue:)) ?? .auto
        self.sirenDub = min(max(UserDefaults.standard.double(forKey: Self.kSirenDub), 0), 1)
        self.discogsToken = SecretMigration.migrateFromDefaults(
            account: Self.kDiscogsAccount,
            defaultsKey: Self.kDiscogsToken,
            defaults: .standard,
            store: Self.secrets)
        UserDefaults.standard.removeObject(forKey: Self.kRetiredModeOverride)
        self.echoOutEnabled =
            UserDefaults.standard.object(forKey: Self.kEchoOutEnabled) as? Bool ?? true
        self.sirenEnabled =
            UserDefaults.standard.object(forKey: Self.kSirenEnabled) as? Bool ?? true
        self.sirenDelaySync =
            UserDefaults.standard.object(forKey: Self.kSirenDelaySync) as? Bool ?? true
        self.sirenSnare =
            UserDefaults.standard.string(forKey: Self.kSirenSnare) ?? Self.sirenSnareDefault
        // Deferred to post-release (the rack is being reworked into a deck-role
        // FX channel — see memory). Default OFF and no Preferences toggle, so
        // the deprecated per-deck rack UI stays hidden; the view + DSP + engine
        // code remain in-tree, dormant, for the post-release rebuild.
        self.rackFxEnabled =
            UserDefaults.standard.object(forKey: Self.kRackFxEnabled) as? Bool ?? false
        self.alphaFeaturesEnabled = UserDefaults.standard.bool(forKey: Self.kAlphaFeatures)
        self.dubFxEnabled =
            UserDefaults.standard.object(forKey: Self.kDubFxEnabled) as? Bool ?? false
        let followGrid = UserDefaults.standard.bool(forKey: Self.kFollowingGrid)
        self.followingGridEnabled = followGrid
        // `didSet` does not run in `init`: hand the engine the stored choice.
        engine.setFollowingGrid(
            on: followGrid && UserDefaults.standard.bool(forKey: Self.kAlphaFeatures))
        let phaseCounting = UserDefaults.standard.bool(forKey: Self.kPhaseCounting)
        self.phaseCountingEnabled = phaseCounting
        engine.setPhaseCounting(on: phaseCounting)
        // External-library import enables default OFF, so the plain
        // `bool(forKey:)` ("unset" → false) is the correct cold-boot value.
        self.seratoImportEnabled = UserDefaults.standard.bool(forKey: Self.kSeratoImport)
        self.traktorImportEnabled = UserDefaults.standard.bool(forKey: Self.kTraktorImport)
        self.rekordboxImportEnabled = UserDefaults.standard.bool(forKey: Self.kRekordboxImport)
        self.itunesImportEnabled = UserDefaults.standard.bool(forKey: Self.kItunesImport)
        self.sidebarHiddenSources = Set(
            (UserDefaults.standard.string(forKey: Self.kSidebarHidden) ?? "")
                .split(separator: ",").map(String.init))
        self.itunesLibraryPath = UserDefaults.standard.string(forKey: Self.kItunesLibraryPath)
        // Rehydrate persisted device UIDs from UserDefaults. The
        // `didSet` writes back to disk on every change, so this is
        // the only place the cold-boot value enters the model. We
        // intentionally bypass the `didSet` via setting the backing
        // store directly... wait, Swift's @Published doesn't expose
        // a backing store; the didSet fires here too. That's fine
        // because it just re-writes the same value to UserDefaults
        // on first launch.
        let storedInputUID = UserDefaults.standard.string(forKey: Self.kSelectedInputUID)
        let storedOutputUID = UserDefaults.standard.string(forKey: Self.kSelectedOutputUID)
        self.selectedInputUID = storedInputUID
        self.selectedOutputUID = storedOutputUID
        wireTapToGridControllers()
        libraryModel.movingGridsShown = alphaFeaturesEnabled && followingGridEnabled
        applyAutoDetect()
        // `refreshDevices()` is now TCC-safe in every mode (it goes
        // through `listOutputDevices()`, which never reads an
        // input-scope HAL property), so we can populate the lists
        // unconditionally at launch without risking the
        // microphone-permission prompt. The prompt only fires later,
        // when Performance mode actually opens input capture.
        refreshDevices()
        installDeviceChangeListener()
    }

    deinit {
        // Inline the listener removal: `deinit` is nonisolated, so we
        // can't call the @MainActor `removeDeviceChangeListener()` here.
        // The CoreAudio free function itself is not actor-isolated, and
        // reading a stored property in deinit is allowed.
        if let block = deviceListenerBlock {
            var address = AudioObjectPropertyAddress(
                mSelector: kAudioHardwarePropertyDevices,
                mScope: kAudioObjectPropertyScopeGlobal,
                mElement: kAudioObjectPropertyElementMain)
            AudioObjectRemovePropertyListenerBlock(
                AudioObjectID(kAudioObjectSystemObject),
                &address,
                DispatchQueue.main,
                block)
        }
        libraryScannerTask?.cancel()
        engine.stopEngine()
    }

    // MARK: Device list + auto-detect

    /// Re-probe the device lists. **TCC-safe at all times.**
    ///
    /// Backed by `engine.listOutputDevices()`, which reads only
    /// transport type + OUTPUT-scope channel counts + names — never an
    /// input-scope HAL property — so calling it on launch, in Prep
    /// mode, and from the hot-plug listener never wakes the macOS
    /// microphone-permission prompt. The Performance-mode input
    /// channel layout does not come from here; it comes from the
    /// registry via `engine.performanceRoutingFor(_:)`.
    func refreshDevices() {
        applyDeviceList(engine.listOutputDevices())
    }

    /// The CoreAudio work that can block for seconds — a device list
    /// and the interface check, while a USB interface's driver comes up
    /// — runs here, never on the main thread. Engine starts that talk to
    /// the interface go through it too, so they queue behind a probe
    /// rather than race it. See `EngineStartGate`.
    private let deviceQueue = DispatchQueue(label: "com.dub.devices", qos: .userInitiated)

    /// Background engine starts, and which one may commit. Published for
    /// the status strip's CONNECTING state.
    @Published private(set) var engineStarts = EngineStartGate()

    /// An engine start that talks to the interface: `open` runs on
    /// `deviceQueue`, then `commit` on the main actor, unless a stop or a
    /// newer start overtook it meanwhile. The status strip shows
    /// CONNECTING until then.
    func startOnDeviceQueue(
        device: String,
        _ open: @escaping (DubEngine) throws -> Void,
        commit: @escaping @MainActor (Result<Void, Error>) -> Void
    ) {
        let ticket = engineStarts.begin(device: device)
        let engine = self.engine
        deviceQueue.async {
            let result = Result<Void, Error> { try open(engine) }
            Task { @MainActor [weak self] in
                guard let self, self.engineStarts.finish(ticket) else { return }
                commit(result)
            }
        }
    }

    private func applyDeviceList(_ all: [AudioDeviceInfo]) {
        performanceDevices = all.filter { $0.category == .performanceInterface }
        // Output picker pool (DEV builds only): built-in speakers +
        // every Performance interface. A DJ might listen through the
        // SL3's headphone out while auditioning.
        outputDevices = all.filter { $0.outputChannels >= 2 }
        // Reconcile persisted UIDs against the freshly probed list. If
        // a device is gone (cable unplugged between sessions) clear the
        // selection so we don't drive a dead UID.
        if let uid = selectedInputUID,
           !performanceDevices.contains(where: { $0.uid == uid }) {
            selectedInputUID = nil
        }
        if let uid = selectedOutputUID,
           !outputDevices.contains(where: { $0.uid == uid }) {
            selectedOutputUID = nil
        }
        // Opinionated default: the first classified Performance
        // interface wins (two SL3s plugged in => take the first, per
        // the product spec). Performance mode without an input device
        // is unusable, so always default-select one when present.
        if selectedInputUID == nil {
            selectedInputUID = performanceDevices.first?.uid
        }
    }

    /// Backwards-compatible alias. Both lists are now refreshed from
    /// the single TCC-safe `listOutputDevices()` probe, so the Prep
    /// entry path and the Performance entry path share one method.
    func refreshOutputDevices() {
        refreshDevices()
    }

    /// Derive `engineMode` from what's plugged in. **This is the only
    /// thing that picks the mode in a shipping build** — there is no
    /// user-facing Prep/Performance switch (PRD §3: the hardware
    /// decides). A DEV-only override exists behind `#if DEBUG` for UI
    /// work, since Performance mode can't be exercised on built-in
    /// audio.
    ///
    /// **Permission-safe.** Uses [`DubEngine.hasExternalAudioInterface`]
    /// which now queries transport type + OUTPUT-scope channel counts
    /// only — no input-scope HAL property, no AudioUnit instantiation,
    /// nothing that wakes macOS's microphone-permission (TCC) layer.
    /// External DJ interface present → Performance / Timecode; none
    /// present → Track Preparation / output-only (input never touched).
    private func applyAutoDetect() {
        // In DEBUG builds, a manual override (set via the dev toggle in
        // Preferences) pins the mode so the performance UI can be
        // exercised without a real interface. When the override is
        // nil, fall through to hardware auto-detect.
        #if DEBUG
        // `-dubForceMode perf|prep` on the command line, for profiling
        // and for driving the surface from a script. The Preferences
        // toggle is a `@Published` that resets every launch, which
        // makes Performance unreachable without a DJ interface and a
        // human to click — and Performance is the surface whose render
        // cost needs measuring.
        if let arg = UserDefaults.standard.string(forKey: "dubForceMode") {
            engineMode = arg.lowercased().hasPrefix("perf") ? .timecode : .prep
            return
        }
        if let forced = devForcedMode {
            engineMode = forced
            return
        }
        #endif
        engineMode = detectEngineMode()
    }

    /// Hardware auto-detect + the M26a manual override. The override
    /// (status-strip PREP / PERF switch) wins only while a DJ
    /// interface is actually present *and* the vinyl-recording
    /// feature is on; in every other case the hardware decides,
    /// exactly as before.
    private func detectEngineMode(hasInterface probed: Bool? = nil) -> EngineMode {
        let hasInterface = probed ?? engine.hasExternalAudioInterface()
        if hasInterface, vinylRecordingEnabled, let override = modeOverride {
            return override
        }
        return hasInterface ? .timecode : .prep
    }

    // MARK: Engine lifecycle

    /// Apply the current Preferences config to the engine — start
    /// it if stopped, restart it if running. This is the single
    /// engine-lifecycle entry point used everywhere in M10.5b:
    /// `MainView.onAppear` calls it for the cold-boot auto-start,
    /// and every Preferences `onChange` (mode / device / channels)
    /// calls it so the new config takes effect with zero clicks.
    ///
    /// Use `stop()` for the explicit user-stop path. Don't call
    /// `start()` directly anymore — `applyConfig` is the only
    /// caller that knows whether a restart-vs-fresh-start is needed.
    func applyConfig() {
        // `refreshDevices()` is TCC-safe in every mode now, so we can
        // always keep the lists current before (re)starting.
        if performanceDevices.isEmpty && outputDevices.isEmpty {
            refreshDevices()
        }
        // A start still in flight counts as running: without the stop,
        // this start would land on an engine the first one opened.
        if isRunning || engineStarts.inFlight {
            stop()
        }
        start()
    }

    func start() {
        surfaceError(nil)
        // Each path manages its own `startPolling()`: Prep starts
        // synchronously, while Timecode defers behind the async
        // microphone-permission request and starts polling from its
        // completion handler.
        switch engineMode {
        case .timecode: startTimecode()
        case .prep:     startPrep()
        }
    }

    func stop() {
        stopPolling()
        // Any background start must not commit after this. If one is
        // still opening the interface, `stopEngine` waits for it and then
        // stops what it opened.
        engineStarts.cancel()
        openInterface = nil
        interfaceLost = nil
        stallWatch = AudioStallWatch()
        engine.stopEngine()
        isRunning = false
        twoDeckMode = false
        deckA = .empty
        deckB = .empty
        masterDeck = nil
        stickyMaster = .a
        lastPlayStart.removeAll()
        settledPlay.removeAll()
    }

    // MARK: Microphone permission (Serato-style)

    /// Request microphone access exactly the way Serato does: only at
    /// the moment Performance capture is about to open, never on launch
    /// in Prep mode. Delivers the decision on the main queue.
    ///
    /// - `.authorized` → starts immediately.
    /// - `.notDetermined` → triggers the one-time system prompt and
    ///   reports the user's choice.
    /// - `.denied` / `.restricted` → reports `false`; the caller
    ///   surfaces an error pointing at System Settings.
    ///
    /// Prep mode never calls this, so a Mac with no DJ interface never
    /// sees the prompt.
    ///
    /// Internal (not private) since M26a: the vinyl-rip capture path
    /// (`WaveformAppModel+Rip.swift`) opens input capture from Prep
    /// mode and must go through the same permission gate.
    func ensureInputPermission(_ completion: @escaping @MainActor (Bool) -> Void) {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized:
            // Already on the main actor (this method is @MainActor).
            completion(true)
        case .notDetermined:
            // The system prompt's completion fires on an arbitrary
            // queue; hop back onto the main actor to touch the model.
            awaitingInputPermission = true
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                Task { @MainActor in
                    self?.awaitingInputPermission = false
                    completion(granted)
                }
            }
        case .denied, .restricted:
            completion(false)
        @unknown default:
            completion(false)
        }
    }

    // MARK: Device hot-plug (auto mode switching)

    /// Install a CoreAudio listener on the system device list so the
    /// app reacts live to plugging / unplugging a DJ interface (PRD
    /// §3.1): connect one in Prep mode and we switch to Performance and
    /// move audio to it; unplug it in Performance mode and we fall back
    /// to Prep on the built-in output.
    ///
    /// The callback only reads `hasExternalAudioInterface()` (TCC-safe)
    /// so a device-list change never wakes the mic prompt by itself —
    /// the prompt fires only if the resulting mode switch into
    /// Performance opens capture.
    private func installDeviceChangeListener() {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain)

        let block: AudioObjectPropertyListenerBlock = { [weak self] _, _ in
            // The HAL calls this (on the main queue, passed below) often
            // several times per physical plug event. Hop onto the main
            // actor and debounce so we restart the engine at most once.
            Task { @MainActor in
                self?.scheduleDeviceChangeReevaluation()
            }
        }
        self.deviceListenerBlock = block

        let status = AudioObjectAddPropertyListenerBlock(
            AudioObjectID(kAudioObjectSystemObject),
            &address,
            DispatchQueue.main,
            block)
        if status != noErr {
            // Non-fatal: the app still works, it just won't auto-switch
            // on hot-plug until the next manual config change.
            self.deviceListenerBlock = nil
        }
    }

    private func removeDeviceChangeListener() {
        guard let block = deviceListenerBlock else { return }
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain)
        AudioObjectRemovePropertyListenerBlock(
            AudioObjectID(kAudioObjectSystemObject),
            &address,
            DispatchQueue.main,
            block)
        deviceListenerBlock = nil
    }

    /// Debounce a burst of device-change notifications, then re-evaluate
    /// the desired mode and restart only if it actually changed.
    private func scheduleDeviceChangeReevaluation() {
        deviceChangeToken &+= 1
        let token = deviceChangeToken
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [weak self] in
            Task { @MainActor in
                guard let self, token == self.deviceChangeToken else { return }
                self.reevaluateModeForDeviceChange()
            }
        }
    }

    /// Probe off the main thread, then apply. A USB interface that has
    /// just appeared answers CoreAudio only once its driver is up, which
    /// took 10–13 s for the SL3 — all of it a frozen UI while this ran on
    /// the main thread (rig, 2026-09-23).
    private func reevaluateModeForDeviceChange() {
        let token = deviceChangeToken
        let engine = self.engine
        deviceProbesInFlight += 1
        deviceQueue.async {
            let all = engine.listOutputDevices()
            let hasInterface = engine.hasExternalAudioInterface()
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.deviceProbesInFlight -= 1
                // A newer change is pending: its own probe applies.
                guard token == self.deviceChangeToken else { return }
                self.applyDeviceChange(all: all, hasInterface: hasInterface)
            }
        }
    }

    private func applyDeviceChange(all: [AudioDeviceInfo], hasInterface: Bool) {
        // Always re-probe the (TCC-safe) device lists so the picker and
        // first-interface default reflect what's now attached.
        applyDeviceList(all)

        // In DEBUG, a forced mode pins us regardless of hardware — the
        // whole point of the dev override. Still refresh lists above so
        // a real interface plugged in during UI work shows up.
        #if DEBUG
        if devForcedMode != nil { return }
        #endif

        // M26a — the manual PREP / PERF override only makes sense
        // while the interface it targets is plugged in. Unplug →
        // clear it (persisted too), so the fallback is plain
        // auto-detect (Prep). Any live rip capture is handled by
        // the Rust side (the record tap stops with `inputLost`)
        // and the rip poll's stopped-phase transition.
        if !hasInterface, modeOverride != nil {
            modeOverride = nil
        }

        if engineMode == .timecode, isRunning, !isInternalMixer, let open = openInterface {
            let decksInUse = [deckA, deckB].contains { $0.hasTrack || $0.isThru }
            switch InterfaceMove.next(
                open: open, lost: interfaceLost != nil, decksInUse: decksInUse,
                present: performanceDevices.map { OpenInterface(uid: $0.uid, name: $0.name) })
            {
            case .hold:
                holdDecks()
                return
            case .reconnect(let next):
                holdDecks()
                reconnectInterface(next)
                return
            case .carryOn, .leave:
                break
            }
        }

        let desired = detectEngineMode(hasInterface: hasInterface)
        guard desired != engineMode else { return }
        engineMode = desired
        applyConfig()
    }

    // MARK: An interface that goes mid-set (InterfaceWatch.swift, FFI 100)

    /// The interface Performance opened; `nil` in every other session.
    private var openInterface: OpenInterface?
    /// Its name while it is gone and the decks wait for one.
    @Published private(set) var interfaceLost: String?
    private var stallWatch = AudioStallWatch()
    private var interfaceAskedAt: TimeInterval = 0
    private var deviceProbesInFlight = 0

    /// Keep everything as it stands. The engine still counts as running:
    /// it has only no one to play to.
    private func holdDecks() {
        guard interfaceLost == nil, let open = openInterface else { return }
        interfaceLost = open.name
        dubLog.error("interface lost: \(open.name, privacy: .public); the decks are held")
    }

    /// Twice a second from the poll: is the audio alive, and while it is
    /// not, look for an interface again. macOS says when one arrives, but
    /// one that is listed and will not open yet has to be asked again.
    private func watchInterface() {
        guard engineMode == .timecode, openInterface != nil, !engineStarts.inFlight,
              deviceProbesInFlight == 0
        else { return }
        let now = ProcessInfo.processInfo.systemUptime
        guard now - interfaceAskedAt >= (interfaceLost == nil ? 0.5 : 2) else { return }
        interfaceAskedAt = now
        if interfaceLost == nil {
            guard stallWatch.stalled(engine.audioHeartbeat(), now: now) else { return }
            holdDecks()
        }
        reevaluateModeForDeviceChange()
    }

    private func reconnectInterface(_ next: OpenInterface) {
        guard !engineStarts.inFlight,
              let device = performanceDevices.first(where: { $0.uid == next.uid })
        else { return }
        applySavedRouting(for: device)
        let routing = engine.performanceRoutingFor(deviceName: device.name)
        // The engine was built for as many decks as its interface had. A
        // spare with another number is a new session, decks and all.
        guard routing.twoDeck == twoDeckMode else {
            applyConfig()
            return
        }
        startOnDeviceQueue(device: device.name, { engine in
            try engine.reconnectPerformance(
                deviceName: device.name,
                channelsA: routing.deckAInput,
                channelsB: routing.twoDeck ? routing.deckBInput : [],
                outputDeviceUid: device.uid)
        }, commit: { [weak self] result in
            self?.commitReconnect(result, on: next, routing: routing)
        })
    }

    private func commitReconnect(
        _ result: Result<Void, Error>, on next: OpenInterface, routing: PerformanceRouting
    ) {
        stallWatch = AudioStallWatch()
        interfaceAskedAt = ProcessInfo.processInfo.systemUptime
        switch result {
        case .success:
            let spare = next.name != openInterface?.name
            openInterface = next
            interfaceLost = nil
            selectedInputUID = next.uid
            showChannels(of: routing)
            dubLog.notice("interface back: \(next.name, privacy: .public)")
            // Another interface has its own level and channel balance.
            if spare {
                for (idx, deck) in [deckA, deckB].enumerated() where deck.controlMode == 1 {
                    try? engine.calibrateDeck(deckIdx: UInt64(idx))
                }
            }
        case .failure(EngineError.NotRunning):
            // The engine did not come back from the dead connection. A
            // fresh one is empty, and the next best thing.
            dubLog.error("interface reconnect lost the engine; starting again")
            applyConfig()
        case .failure(let error):
            // Held still; `watchInterface` tries again.
            dubLog.error("interface reconnect failed: \(error.localizedDescription, privacy: .public)")
        }
    }

    /// The way out of the wait: on without an interface.
    func leaveLostInterface() {
        guard interfaceLost != nil else { return }
        engineMode = .prep
        applyConfig()
    }

    private func startTimecode() {
        // DEV internal-mixer: forced Performance with no interface and
        // the `.internalMixer` source. Skip input + mic permission
        // entirely and run both decks summed to the built-in output.
        if isInternalMixer {
            startInternalMixer()
            return
        }
        // Opinionated input selection: the first classified Performance
        // interface (two SL3s => first one). No manual picker drives
        // this in a shipping build.
        guard let inputDevice = selectedInputDevice ?? performanceDevices.first else {
            // No DJ interface present. In a shipping build this only
            // happens if the interface was yanked between detection and
            // start (the hot-plug listener will flip us back to Prep
            // momentarily). In DEBUG with a forced Performance mode it
            // means "show the performance UI without real capture".
            surfaceError("No DJ interface detected — connect one to enter Performance mode.")
            return
        }
        // Serato-style permission: request microphone access right
        // before opening capture. Granted/already-authorized starts
        // immediately; not-determined shows the one-time system prompt
        // and starts on grant; denied surfaces an error and leaves the
        // engine stopped (the user must enable it in System Settings).
        ensureInputPermission { [weak self] granted in
            guard let self else { return }
            guard granted else {
                self.surfaceError(
                    "Microphone access is required for timecode capture. "
                        + "Enable Dub under System Settings > Privacy & Security > Microphone.")
                return
            }
            self.openTimecodeCapture(on: inputDevice)
        }
    }

    /// Open the actual input + output AudioUnits for Performance mode.
    /// Channels and per-deck routing come entirely from the registry
    /// (`engine.performanceRoutingFor`), so the user never types a
    /// channel number; the SL3 maps to deck A on 3+4 / deck B on 5+6
    /// automatically.
    ///
    /// Master output ALWAYS goes back through the interface itself —
    /// the external mixer is wired to its physical outputs, and the
    /// per-deck routing only makes sense on the multi-out interface.
    /// We deliberately ignore `selectedOutputUID` here: it is a
    /// Prep-mode / dev concept that gets persisted, and a stale value
    /// (e.g. the 2-channel built-in speakers, which can't even hold
    /// the 6-channel deck routing) must never silently redirect deck
    /// audio off the interface.
    private func openTimecodeCapture(on inputDevice: AudioDeviceInfo) {
        applySavedRouting(for: inputDevice)
        let routing = engine.performanceRoutingFor(deviceName: inputDevice.name)
        let outputUID: String? = inputDevice.uid
        // Product behaviour is timecode (control vinyl drives the loaded
        // file). In DEBUG a dev override can force the Thru passthrough
        // path instead, to exercise live-input rendering on the
        // interface; release builds always run timecode.
        var useThru = false
        #if DEBUG
        useThru = (devForcedSource == .thru)
        #endif
        // Opening the interface's AudioUnits waits on its driver — about
        // a second on a warm SL3, far longer while it is still coming up
        // after a hot-plug — so it runs on `deviceQueue` and commits
        // here, unless a stop or a newer start overtook it meanwhile
        // (`EngineStartGate`). The status strip shows CONNECTING until
        // then.
        startOnDeviceQueue(device: inputDevice.name, { engine in
            if routing.twoDeck {
                if useThru {
                    try engine.startThruTwoDeck(
                        deviceName: inputDevice.name,
                        channelsA: routing.deckAInput,
                        channelsB: routing.deckBInput,
                        outputDeviceUid: outputUID)
                } else {
                    try engine.startPerformanceTwoDeck(
                        deviceName: inputDevice.name,
                        channelsA: routing.deckAInput,
                        channelsB: routing.deckBInput,
                        outputDeviceUid: outputUID)
                }
            } else {
                if useThru {
                    try engine.startThru(
                        deviceName: inputDevice.name,
                        channels: routing.deckAInput,
                        outputDeviceUid: outputUID)
                } else {
                    try engine.startPerformance(
                        deviceName: inputDevice.name,
                        channels: routing.deckAInput,
                        outputDeviceUid: outputUID)
                }
            }
        }, commit: { [weak self] result in
            guard let self else { return }
            self.commitTimecodeStart(result, routing: routing)
            if case .success = result {
                // Not the DEV live-input session: it has no decks to keep.
                if !useThru {
                    self.openInterface = OpenInterface(uid: inputDevice.uid, name: inputDevice.name)
                }
                self.pointAtAudioIfUnrouted(inputDevice)
            }
        })
    }

    // MARK: Routing an interface Dub does not know (FFI 87)

    /// The interface Performance runs on.
    var activeInterface: AudioDeviceInfo? { selectedInputDevice ?? performanceDevices.first }

    /// The interface as `devices.toml` knows it; `nil` when the DJ routes it.
    func knownInterface(_ device: AudioDeviceInfo) -> KnownInterfaceInfo? {
        engine.knownInterface(deviceName: device.name)
    }

    /// The interface's input channel count. Reads the input scope, which
    /// can raise the microphone prompt, so only while Performance runs —
    /// by then the DJ has granted it.
    func inputChannelCount(_ device: AudioDeviceInfo) -> UInt32 {
        guard engineMode == .timecode, isRunning else { return 0 }
        return engine.listAudioDevices().first(where: { $0.uid == device.uid })?.inputChannels ?? 0
    }

    /// The routing the engine is using for this interface now.
    func currentRouting(_ device: AudioDeviceInfo) -> AudioRouting {
        AudioRouting(engine.performanceRoutingFor(deviceName: device.name))
    }

    /// Whether this interface has a routing the DJ set.
    func hasSavedRouting(_ device: AudioDeviceInfo) -> Bool {
        AudioRoutingStore.load(device.name) != nil
    }

    /// Save the DJ's routing for an unknown interface (`nil` forgets it)
    /// and reconnect it. Applying restarts the audio and empties the
    /// decks, so it is refused while either deck plays; the sheet locks
    /// the pickers then.
    func setAudioRouting(_ routing: AudioRouting?, for device: AudioDeviceInfo) {
        guard !deckA.isPlaying, !deckB.isPlaying, knownInterface(device)?.verified != true else { return }
        let ffi = routing?.ffi(outputChannels: device.outputChannels)
        do {
            try engine.setRoutingOverride(deviceName: device.name, routing: ffi)
        } catch {
            surfaceError("That routing cannot open on \(device.name).")
            return
        }
        AudioRoutingStore.save(routing, for: device.name)
        if engineMode == .timecode { applyConfig() }
    }

    /// A quarter second of 1 kHz on a deck's pair — which mixer channel
    /// lights? The engine ignores it while the deck plays.
    func testTone(_ side: DeckSide) {
        try? engine.testTone(deckIdx: side.ffiDeckIdx)
    }

    /// Before a start: the DJ's routing for an interface Dub does not
    /// know, or knows only by a map nobody has tried. A known, tested
    /// interface keeps its shipped map.
    private func applySavedRouting(for device: AudioDeviceInfo) {
        guard knownInterface(device)?.verified != true, let saved = AudioRoutingStore.load(device.name)
        else { return }
        try? engine.setRoutingOverride(
            deviceName: device.name, routing: saved.ffi(outputChannels: device.outputChannels))
    }

    /// An unknown interface nobody has routed runs one deck on inputs
    /// 1 – 2; say where to change that, once a launch, quietly.
    private func pointAtAudioIfUnrouted(_ device: AudioDeviceInfo) {
        guard knownInterface(device) == nil, !hasSavedRouting(device),
            !pointedAtAudio.contains(device.name)
        else { return }
        pointedAtAudio.insert(device.name)
        surfaceNotice(
            "Dub doesn't know \(device.name) yet: one deck on inputs 1 – 2. Set its channels in Preferences ▸ Audio.")
    }

    private var pointedAtAudio: Set<String> = []

    /// The main-thread half of `openTimecodeCapture`.
    private func commitTimecodeStart(_ result: Result<Void, Error>, routing: PerformanceRouting) {
        switch result {
        case .success:
            twoDeckMode = routing.twoDeck
            showChannels(of: routing)
            isRunning = true
            masterDeck = stickyMaster
            if isRunning { startPolling() }
            // The engine holds the sampler's converted buffers, so a
            // fresh engine has an empty rack (M17 §7.1).
            syncSampler()
            syncSiren()
            syncKeyLock()
        case .failure(let error as EngineError):
            surfaceError(describe(error))
        case .failure(let error):
            surfaceError("Unexpected error: \(error.localizedDescription)")
        }
    }

    /// Mirror the resolved channels into the text fields so the DEV
    /// Preferences surface shows what the registry picked.
    private func showChannels(of routing: PerformanceRouting) {
        channelsAText = routing.deckAInput.map(String.init).joined(separator: ",")
        channelsBText = routing.twoDeck
            ? routing.deckBInput.map(String.init).joined(separator: ",")
            : ""
    }

    /// M26a — flip the model's live-engine mirrors after the rip
    /// capture path successfully opened its Thru engine (the same
    /// bookkeeping `openTimecodeCapture` / `startPrep` do after
    /// their FFI start calls; the setters are `private(set)` so the
    /// rip extension can't write them directly).
    func markEngineStartedForRipCapture() {
        isRunning = true
        twoDeckMode = false
        masterDeck = .a
        startPolling()
    }

    // Internal (not private) since M26a: the rip flow returns to the
    // plain Prep output engine after a capture stops / cancels.
    func startPrep() {
        do {
            // Prep mode: pin the output device by UID when the user
            // picked one in Preferences; otherwise fall through to
            // the macOS default output (matching the pre-classifier
            // behaviour). The default-output fallback also handles
            // the "no built-in speakers found" edge case (e.g. on a
            // Mac mini wired to HDMI only).
            try engine.startEngine(
                outputChannels: 2,
                outputDeviceUid: selectedOutputUID)
            isRunning = true
            twoDeckMode = false
            masterDeck = stickyMaster
            if isRunning { startPolling() }
            // The engine holds the sampler's converted buffers, so a
            // fresh engine has an empty rack (M17 §7.1).
            syncSampler()
            syncSiren()
            syncKeyLock()
            // M26b — offer any rip that never finished. Reads WAV
            // headers only, so it stays off the critical path even
            // with a season's worth of sessions on disk.
            refreshRecoverableRips()
        } catch let error as EngineError {
            surfaceError(describe(error))
        } catch {
            surfaceError("Unexpected error: \(error.localizedDescription)")
        }
    }

    /// DEV-only two-deck internal mixer (see `isInternalMixer`). Starts
    /// the engine output-only on the built-in soundcard — the same path
    /// Prep uses, which already builds both decks and routes them summed
    /// into the built-in stereo pair via `INTERNAL_MIXER_ROUTING` — but
    /// presents the two-deck Performance surface (`twoDeckMode = true`).
    /// No interface, no input, no mic prompt. Both decks play on their
    /// own clock; transport + loading follow the Prep-like own-clock
    /// paths gated on `isInternalMixer`.
    private func startInternalMixer() {
        do {
            try engine.startEngine(
                outputChannels: 2,
                outputDeviceUid: selectedOutputUID)
            isRunning = true
            twoDeckMode = true
            channelsAText = "built-in"
            channelsBText = "built-in"
            masterDeck = stickyMaster
            if isRunning { startPolling() }
            // The engine holds the sampler's converted buffers, so a
            // fresh engine has an empty rack (M17 §7.1).
            syncSampler()
            syncSiren()
            syncKeyLock()
        } catch let error as EngineError {
            surfaceError(describe(error))
        } catch {
            surfaceError("Unexpected error: \(error.localizedDescription)")
        }
    }

    // MARK: Polling

    // Internal (not private) since M26a: the rip capture path starts
    // its own Thru engine and wants the same deck-chrome poll.
    func startPolling() {
        stopPolling()
        // Use a tolerance so the timer can coalesce with other
        // main-runloop work; 30 Hz is the *target*, slightly less
        // is fine for the track-time row.
        // `Timer.scheduledTimer` takes a `@Sendable` closure that
        // the compiler treats as non-isolated. We need to call
        // `pollDecks()` (MainActor-isolated, mutates `@Published`
        // `deckA` / `deckB`) without paying for a `Task { @MainActor
        // in … }` dispatch hop on every 30 Hz tick. The timer is
        // explicitly added to `RunLoop.main` below, so the callback
        // is guaranteed to fire on the main thread —
        // `MainActor.assumeIsolated` encodes that runtime invariant
        // for the type system. The asserting form is intentional:
        // if a future change ever attaches the timer to a non-main
        // runloop, we want a loud trap, not a silent `@Published`
        // race that the user would only see as occasional missed
        // 30 Hz frames or stale BPM digits.
        let timer = Timer.scheduledTimer(
            withTimeInterval: Self.pollIntervalSecs, repeats: true
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.pollDecks()
            }
        }
        timer.tolerance = Self.pollIntervalSecs * 0.25
        RunLoop.main.add(timer, forMode: .common)
        pollTimer = timer
    }

    private func stopPolling() {
        pollTimer?.invalidate()
        pollTimer = nil
    }

    private func pollDecks() {
        guard isRunning else { return }
        stallTimed("pollDecks", threshold: 0.03) { pollDecksTimed() }
    }

    private var playedTally: [DeckSide: PlayedTally] = [:]
    private var playedTalliedAt: TimeInterval?

    /// Add this poll to each deck's playing time, and mark a track as
    /// played this session once it has had thirty seconds.
    private func tallyPlayed() {
        let now = ProcessInfo.processInfo.systemUptime
        let dt = playedTalliedAt.map { now - $0 } ?? 0
        playedTalliedAt = now
        // The decks stand as they were when it went, still "playing".
        guard interfaceLost == nil else { return }
        for (side, deck) in [(DeckSide.a, deckA), (.b, deckB)] {
            // Performance only: in Prep a track is being prepared, not
            // played out, however long it runs.
            let id = engineMode == .timecode && deck.hasTrack && !deck.isThru
                ? deck.loadedLibraryTrackId : nil
            if let played = playedTally[side, default: PlayedTally()].tick(
                trackId: id, playing: deck.isPlaying, dt: dt)
            {
                libraryModel.playedThisSession.insert(played)
            }
        }
    }

    private var interfaceRateAskedAt: TimeInterval = 0

    /// Another app that shares the interface can change its sample rate,
    /// and nothing Dub does inside its own stream puts that right. Said on
    /// the banner for as long as it lasts, with the cure that keeps both
    /// decks loaded: re-opening the audio from here would empty them.
    private func watchInterfaceRate() {
        let now = ProcessInfo.processInfo.systemUptime
        guard now - interfaceRateAskedAt >= 1 else { return }
        interfaceRateAskedAt = now
        guard lastError == nil, let change = engine.audioRateChange() else { return }
        surfaceError(Self.interfaceRateMessage(openedHz: change.openedHz, nowHz: change.nowHz))
    }

    nonisolated static func interfaceRateMessage(openedHz: Float, nowHz: Float) -> String {
        func kHz(_ hz: Float) -> String { String(format: "%g kHz", Double(hz) / 1_000) }
        return "Another app changed the interface from \(kHz(openedHz)) to \(kHz(nowHz)). "
            + "Set it back to \(kHz(openedHz)) in Audio MIDI Setup."
    }

    private func pollDecksTimed() {
        let newA = readDeckState(side: .a, prev: deckA)
        let newB = readDeckState(side: .b, prev: deckB)
        recordTransportHistory(
            aWas: deckA.isPlaying, aNow: newA.isPlaying,
            bWas: deckB.isPlaying, bNow: newB.isPlaying)
        if newA != deckA { deckA = newA }
        if newB != deckB { deckB = newB }
        tallyPlayed()
        watchInterface()
        watchInterfaceRate()
        syncFxEcho()
        recomputeMaster()
        pollSampler()
        logSignalDiagnostics()
    }

    /// The pad lamps and their sweeps (M17 §7.1). Lock-free reads; the
    /// publish is skipped while nothing is sounding and nothing was, so
    /// the common case — an idle rack — never invalidates the bar.
    private func pollSampler() {
        let voices = engine.samplerTelemetry()
        let wasIdle = samplerVoices.allSatisfy { !$0.playing }
        let isIdle = voices.allSatisfy { !$0.playing }
        if wasIdle && isIdle && samplerVoices.count == voices.count { return }
        samplerVoices = voices
    }

    /// M11d-history: report play-state edges to the library's
    /// session tracker, which turns them into `play_history` rows
    /// and inferred handover transitions. Starts are reported
    /// before ends so a same-tick handover (A stops exactly as B
    /// starts) still sees B playing. Trackless decks (Thru, Finder
    /// drags) are no-ops inside the tracker, so the edges are
    /// reported unconditionally. Failures go to the log, not a
    /// toast — a transient DB hiccup mid-set must not interrupt
    /// the DJ.
    private func recordTransportHistory(aWas: Bool, aNow: Bool, bWas: Bool, bNow: Bool) {
        guard libraryModel.libraryIsOpen, (aWas != aNow) || (bWas != bNow) else { return }
        stallTimed("recordTransportHistory") {
            recordTransportHistoryTimed(aWas: aWas, aNow: aNow, bWas: bWas, bNow: bNow)
        }
    }

    private func recordTransportHistoryTimed(aWas: Bool, aNow: Bool, bWas: Bool, bNow: Bool) {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        let edges: [(deck: UInt32, was: Bool, now: Bool)] = [(0, aWas, aNow), (1, bWas, bNow)]
        do {
            for e in edges where !e.was && e.now {
                try library.historyPlayStarted(deck: e.deck, timestampMs: nowMs)
            }
            for e in edges where e.was && !e.now {
                try library.historyPlayEnded(deck: e.deck, timestampMs: nowMs)
            }
        } catch {
            dubLog.error(
                "mix-history transport write failed: \(error.localizedDescription, privacy: .public)")
        }
    }

    /// Per-deck timecode diagnostics → the unified log (subsystem
    /// `com.dub.app`, category `timecode`). Logs on every lock-state or
    /// calibration change, plus a ~1 Hz heartbeat, so the signal /
    /// calibration behaviour is fully recoverable after the fact.
    ///
    /// Read it with (note `/usr/bin/log` — zsh's `log` builtin shadows it):
    /// `/usr/bin/log show --predicate 'subsystem == "com.dub.app"' --last 30m`
    private var diagTick = 0
    private var lastDiag: [(lock: UInt8, calSeq: UInt32, absLocked: Bool)] =
        [(255, .max, false), (255, .max, false)]
    private func logSignalDiagnostics() {
        diagTick &+= 1
        let heartbeat = diagTick % 30 == 0   // ~1 s at 30 Hz
        for idx in 0..<2 {
            let t = engine.deckTelemetry(deckIdx: UInt64(idx))
            guard t.hasTimecodeInput else { continue }
            let changed = t.lockState != lastDiag[idx].lock
                || t.calibrationSeq != lastDiag[idx].calSeq
                || t.absLocked != lastDiag[idx].absLocked
            guard changed || heartbeat else { continue }

            let lock = ["none", "LOCK", "degraded", "no-lock"][Int(min(t.lockState, 3))]
            // M6 absolute bitstream lock: while ABS the pitch is bit-exact
            // and the playhead is drift-free; "rel" means the carrier-phase
            // relative path is driving (acquisition / degraded signal).
            let abs = t.absLocked
                ? String(format: "ABS@%.2fs", t.absPositionSecs)
                : "rel"
            let drift = t.stickerDriftMs.isNaN
                ? "—"
                : String(format: "%+.1fms", t.stickerDriftMs)
            let w = t.whitening
            let wStr = w.count == 4
                ? String(format: "[% .3f % .3f / % .3f % .3f]", w[0], w[1], w[2], w[3])
                : "\(w)"
            // .log (default level), not .info — info isn't persisted, so
            // post-hoc `log show` during on-rig debugging came back empty.
            dubTimecodeLog.log("""
                deck \(idx == 0 ? "A" : "B", privacy: .public): \
                \(lock, privacy: .public) conf=\(t.carrierConfidence, format: .fixed(precision: 3), privacy: .public) \
                amp=\(t.carrierAmplitude, format: .fixed(precision: 3), privacy: .public) \
                pitch=\(t.pitchPercent, format: .fixed(precision: 2), privacy: .public)% \
                abs=\(abs, privacy: .public) \
                drift=\(drift, privacy: .public) \
                settled=\(t.pitchSettled, privacy: .public) \
                cls=\(t.sourceClass, privacy: .public) \
                calibrated=\(t.calibrated, privacy: .public) calibrating=\(t.calibrating, privacy: .public) \
                weak=\(t.weakChannel, privacy: .public) wiring=\(t.wiring, privacy: .public) \
                cal#\(t.calibrationSeq, privacy: .public) whitening=\(wStr, privacy: .public)
                """)
            lastDiag[idx] = (t.lockState, t.calibrationSeq, t.absLocked)
        }
    }

    /// A THRU deck's tempo off its tracker (FFI 82). Fields are only
    /// written when they change, so a steady tracker never republishes the
    /// deck. A new record (the needle up, then down) retires the tap.
    /// Off THRU everything clears — the next THRU session's tracker starts
    /// its record count again, and an old tap must not come back with it.
    private func readThruTempo(side: DeckSide, into next: inout DeckState) {
        guard next.isThru else {
            if next.thruBpm != nil || next.thruTap != nil || next.thruRecordSeq != 0
                || next.thruLocked || next.thruNeedleUp || next.thruScale != nil
                || next.thruHasRecord || next.thruOne != nil
            {
                next.thruBpm = nil
                next.thruLocked = false
                next.thruRecordSeq = 0
                next.thruNeedleUp = false
                next.thruTap = nil
                next.thruOne = nil
                next.thruScale = nil
                next.thruHasRecord = false
                thruTaps[side] = nil
            }
            return
        }
        let t = engine.thruTempo(deckIdx: side.ffiDeckIdx)
        let bpm = t.active && t.bpm > 0 ? (t.bpm * 10).rounded() / 10 : nil
        if next.thruBpm != bpm { next.thruBpm = bpm }
        if next.thruLocked != t.locked { next.thruLocked = t.locked }
        if next.thruNeedleUp != t.needleUp { next.thruNeedleUp = t.needleUp }
        let hasRecord = t.recordSecs >= 0
        if next.thruHasRecord != hasRecord { next.thruHasRecord = hasRecord }
        if next.thruRecordSeq != t.recordSeq {
            next.thruRecordSeq = t.recordSeq
            if let tap = next.thruTap, tap.recordSeq != t.recordSeq {
                next.thruTap = nil
                thruTaps[side] = nil
            }
            if let scale = next.thruScale, scale.recordSeq != t.recordSeq {
                next.thruScale = nil
            }
            if let one = next.thruOne, one.recordSeq != t.recordSeq {
                next.thruOne = nil
            }
        }
    }

    /// What each deck's grid was last checked at for saving: the track,
    /// the engine's grid generation, and the library's analysis
    /// generation (a grid edit's library write bumps it).
    private var tempoMapCheckedAt: [DeckSide: (trackId: String, grid: UInt64, library: UInt64)] = [:]
    private var tempoMapCheckThrottle: [DeckSide: TimeInterval] = [:]

    /// Save the band-followed grid the deck is playing to its track
    /// (schema v11; Daniel, 2026-11-16: "if following beat grid is
    /// enabled the grid should be saved to the track"). Checked once per
    /// grid change, at most once a second: when the engine's grid follows
    /// the band and the library holds no map for the track's current even
    /// grid, the beats are saved against that grid — the base the next
    /// load compares with. A load that played a saved map finds it current
    /// and writes nothing.
    private func saveTempoMapIfNeeded(side: DeckSide, deck: DeckState) {
        guard alphaFeaturesEnabled, followingGridEnabled, libraryModel.libraryIsOpen,
              deck.hasTrack, !deck.isThru, let trackId = deck.loadedLibraryTrackId
        else { return }
        let gridGen = engine.beatGridGeneration(deckIdx: side.ffiDeckIdx)
        let libraryGen = libraryModel.analysisGeneration
        if let at = tempoMapCheckedAt[side], at.trackId == trackId, at.grid == gridGen,
           at.library == libraryGen { return }
        let now = ProcessInfo.processInfo.systemUptime
        guard now - (tempoMapCheckThrottle[side] ?? 0) >= 1 else { return }
        tempoMapCheckThrottle[side] = now
        let grid = engine.beatGrid(deckIdx: side.ffiDeckIdx)
        guard grid.confidence > 0, !grid.beats.isEmpty else { return }
        tempoMapCheckedAt[side] = (trackId, gridGen, libraryGen)
        guard grid.follows else { return }
        let library = self.library
        Task.detached(priority: .background) {
            // The base is the library's active even grid: what the next
            // load hands the engine, and what the map must stand for.
            guard let active = (try? library.activeBeatGrid(trackId: trackId)) ?? nil else { return }
            if let map = active.tempoMap,
               map.baseSource == active.source,
               abs(map.baseBpm - active.bpm) <= 0.001,
               abs(map.baseAnchorSecs - active.anchorSecs) <= 0.002,
               map.beats == grid.beats
            { return }
            do {
                try library.saveTempoMap(
                    trackId: trackId, beats: grid.beats, barPhase: grid.barPhase,
                    baseSource: active.source, baseBpm: active.bpm,
                    baseAnchorSecs: active.anchorSecs)
            } catch { return }
            await MainActor.run { [weak self] in
                self?.libraryModel.analysisGeneration &+= 1
            }
        }
    }

    /// When each deck's local tempo was last read, seconds of uptime.
    private var localBpmReadAt: [DeckSide: TimeInterval] = [:]

    /// The band's tempo at the playhead on a following grid, read four
    /// times a second — it moves a little each beat, and the call takes
    /// the engine lock. Cleared with the track, and when the switch is
    /// off so an even grid is never asked.
    private func readLocalBpm(side: DeckSide, into next: inout DeckState) {
        guard next.hasTrack, !next.isThru, alphaFeaturesEnabled, followingGridEnabled else {
            if next.localBpm != nil { next.localBpm = nil }
            return
        }
        let now = ProcessInfo.processInfo.systemUptime
        guard now - (localBpmReadAt[side] ?? 0) >= 0.25 else { return }
        localBpmReadAt[side] = now
        let bpm = engine.deckLocalBpm(deckIdx: side.ffiDeckIdx)
        let local = bpm > 0 ? (bpm * 10).rounded() / 10 : nil
        if next.localBpm != local { next.localBpm = local }
    }

    /// Tap the record's tempo on a THRU deck. Three taps make a tempo.
    ///
    /// **With a reading on the deck, the tap picks its multiple** (Daniel,
    /// 2026-11-29): ×2, ½, ×1.5, ⅔, ×3 or ⅓ of what the tracker measures,
    /// whichever the tap is nearest — "tapping doesn't really work
    /// reliably", the measurement does, and the tap's whole use is to put
    /// a halved or doubled reading right. The readout stays the measured
    /// tempo times that, and goes on following the record
    /// (`thruScale(forTap:heard:)`). A tap near the reading itself clears
    /// any multiple.
    ///
    /// With no reading — the needle up, or the tracker still listening —
    /// or a tap near no multiple at all, the tap is the tempo as tapped:
    /// it holds for this record, the tracker's reading gives way to it,
    /// and it retires when the needle comes up and the next record goes
    /// down. Tapped while the needle is up, it is for the record about to
    /// go down.
    func tapThruTempo(_ side: DeckSide) {
        var deck = state(for: side)
        guard isRunning, deck.isThru else { return }
        let now = ProcessInfo.processInfo.systemUptime
        var taps = thruTaps[side] ?? []
        let startsRun = taps.last.map { now - $0 > FxRackControls.tapRunGapSecs } ?? true
        taps.append(now)
        taps.removeAll { now - $0 > 8 }
        thruTaps[side] = taps
        // The first tap of a run is the 1, as on a track (Daniel,
        // 2026-11-16): one or two taps set it, and a run tapped on for the
        // tempo keeps the bar where it began. Not with the needle up —
        // there is no record under the tap to put a bar on.
        if startsRun, !deck.thruNeedleUp {
            let wave = Double(engine.peaksLen(deckIdx: side.ffiDeckIdx))
                * engine.peaksChunkDurationSecs(deckIdx: side.ffiDeckIdx)
            if wave > 0 {
                deck.thruOne = DeckState.ThruOne(waveSecs: wave, recordSeq: deck.thruRecordSeq)
                setState(deck, for: side)
            }
        }
        // A tempo takes three taps, as on a track: two would turn a
        // double-tap on the 1 into a tempo.
        guard let bpm = FxRackControls.tappedBpm(taps, minTaps: 3) else { return }
        let record = deck.thruNeedleUp ? deck.thruRecordSeq &+ 1 : deck.thruRecordSeq
        if !deck.thruNeedleUp, let heard = deck.thruBpm,
           let factor = Self.thruScale(forTap: bpm, heard: heard)
        {
            deck.thruTap = nil
            deck.thruScale = abs(factor - 1) < 0.001
                ? nil : DeckState.ThruScale(factor: factor, recordSeq: record)
        } else {
            deck.thruTap = DeckState.ThruTap(bpm: (bpm * 10).rounded() / 10, recordSeq: record)
        }
        setState(deck, for: side)
        syncFxEcho(exact: true)
    }

    /// The multiples of a measured tempo a tap can pick: the ways a
    /// tracker mistakes which pulse is the beat (the same set the engine
    /// holds a lock against, `dub_bpm`'s related tempos), and the reading
    /// itself.
    nonisolated static let thruTapMultiples: [Double] = [1.0 / 3, 0.5, 2.0 / 3, 1, 1.5, 2, 3]

    /// How far a tap may sit from a multiple and still mean it, as a
    /// ratio: 12 %. A hand taps within a few percent; halfway between
    /// two neighbouring multiples is 15 % at the nearest pair.
    nonisolated static let thruTapReach: Double = 1.12

    /// The multiple of `heard` a tap at `tapped` means: the nearest of
    /// `thruTapMultiples`, if the tap is within `thruTapReach` of it and
    /// the result is a tempo a deck may have. `nil` when the tap is about
    /// no multiple — it is then a tempo of its own.
    nonisolated static func thruScale(forTap tapped: Double, heard: Double) -> Double? {
        guard tapped > 0, heard > 0 else { return nil }
        let off = { (factor: Double) in abs(log(tapped / (heard * factor))) }
        guard let factor = thruTapMultiples.min(by: { off($0) < off($1) }),
              off(factor) <= log(thruTapReach),
              thruTempoRange.contains(heard * factor)
        else { return nil }
        return factor
    }

    /// A tap on a deck's BPM, by click or by its mapped key: on THRU the
    /// record's 1 and tempo, on a track the grid's (`handleTapForGrid` —
    /// 1–2 taps set the 1, 3+ the tempo, never on a locked grid).
    func tapBpm(_ side: DeckSide) {
        if state(for: side).isThru {
            tapThruTempo(side)
        } else {
            handleTapForGrid(side)
        }
    }

    /// Tap times per THRU deck, seconds of uptime. Not state anything draws.
    private var thruTaps: [DeckSide: [TimeInterval]] = [:]

    /// The BPM's right-click on a THRU deck: double, halve, or take ×1.5
    /// of the tempo — the tracker's octave mistakes, put right without
    /// tapping (Daniel, 2026-11-14). A tapped tempo is scaled itself;
    /// otherwise the factor rides on the heard one, and stacks (×2 twice
    /// is ×4). Like a tap it holds for the record and retires with it;
    /// made while the needle is up, it is for the record about to go
    /// down. A result outside 40–300 BPM is refused.
    func scaleThruTempo(_ side: DeckSide, by factor: Double) {
        var deck = state(for: side)
        guard deck.isThru, factor > 0 else { return }
        let record = deck.thruNeedleUp ? deck.thruRecordSeq &+ 1 : deck.thruRecordSeq
        if var tap = deck.thruTap, tap.recordSeq == record {
            let bpm = (tap.bpm * factor * 10).rounded() / 10
            guard Self.thruTempoRange.contains(bpm) else { return }
            tap.bpm = bpm
            deck.thruTap = tap
        } else {
            let was = deck.thruScale.flatMap { $0.recordSeq == record ? $0.factor : nil } ?? 1
            let next = was * factor
            if let heard = deck.thruBpm, !Self.thruTempoRange.contains(heard * next) { return }
            deck.thruScale = abs(next - 1) < 0.001
                ? nil : DeckState.ThruScale(factor: next, recordSeq: record)
        }
        setState(deck, for: side)
        syncFxEcho(exact: true)
    }

    /// Drop the tap and the scale: the readout goes back to what the
    /// tracker hears.
    func resetThruTempo(_ side: DeckSide) {
        var deck = state(for: side)
        guard deck.thruTap != nil || deck.thruScale != nil else { return }
        deck.thruTap = nil
        deck.thruScale = nil
        thruTaps[side] = nil
        setState(deck, for: side)
        syncFxEcho(exact: true)
    }

    /// The tempos a THRU override may land on.
    nonisolated static let thruTempoRange: ClosedRange<Double> = 40...300

    private func readDeckState(side: DeckSide, prev: DeckState) -> DeckState {
        // M11d.6 round 5 — lock-free FFI snapshot. The position
        // read no longer contends with library / load-track work
        // because it bypasses the engine mutex entirely.
        let pos = engine.positionSnapshot(deckIdx: side.ffiDeckIdx)
        let nowPlaying = pos.isPlaying
        var next = prev
        next.hasTrack = pos.hasTrack
        next.isPlaying = nowPlaying
        next.atEnd = pos.atEnd
        next.durationSecs = pos.durationSecs
        next.peaksGeneration = engine.peaksGeneration(deckIdx: side.ffiDeckIdx)
        // M11d.5 round 5 — `elapsedSecs` / `remainingSecs` are no
        // longer carried through `DeckState`. The deck-header time
        // text (`LiveDeckTimeText`) and the Track-Overview playhead
        // each read `engine.position(deckIdx:)` directly from
        // inside their own `TimelineView`, so per-second M:SS
        // rollover no longer flows through the `@Published`
        // `model.deck{A,B}` channel and no longer invalidates
        // `PerformanceView`'s body. Round 3 left a 1 Hz residual
        // republish that the user perceived as a subtle leftward
        // jump every second; this fully eliminates that path. See
        // `LiveDeckTimeText` in `DeckHeader.swift` and the
        // `TimelineView` wrapping `TrackOverviewView`'s Canvas for
        // the new consumer-side wiring.
        next.isPanicPlay = pos.isPanicPlay
        // Loop state (reverse loop). The engine is authoritative — a
        // track load drops the loop — so clear the lit length pad
        // whenever the loop goes inactive.
        next.loopActive = pos.loopActive
        next.loopInSecs = pos.loopInSecs
        next.loopOutSecs = pos.loopOutSecs
        if !pos.loopActive {
            next.activeLoopBars = nil
            next.activeLoopBeats = nil
        }
        // M-perf-ui — pitch + timecode lock state for the deck header
        // (tracking dot + PITCH readout). Lock-free, same hot path as
        // the position snapshot. Pitch is only meaningful while the
        // deck is actually being driven; gate on `isPlaying` so a
        // paused / lifted deck (which publishes rate 0 ⇒ −100 %) shows
        // an em-dash instead of a bogus pitch.
        // Pitch is already heavily smoothed in the engine (per audio
        // block, before the UI samples it), so no extra UI filtering —
        // just gate it on playback so a paused deck reads "—".
        let tele = engine.deckTelemetry(deckIdx: side.ffiDeckIdx)
        // The live pitch is **not** stored. Everything that shows or
        // uses it reads the engine itself — the column's PITCH / BPM
        // layers, the phase meter, echo and siren timing — because a
        // model change here rebuilt the whole window, ~90 ms a time on
        // the rig, and a fader move crosses a step many times a second:
        // the strips jumped for exactly as long as the pitch moved.
        next.pitchPercent = nil
        // A turntable's fader is ±8 / ±16 / ±50; anything past that is a
        // hand on the record, not a tempo. Outside the band `next` keeps
        // what `prev` had, so the BPM holds rather than flickering.
        //
        // **And it has to sit still first.** The band alone is not
        // enough: a platter spinning up after STOP, or settling after a
        // scratch, sweeps *through* the band on its way to the fader's
        // value, and everything downstream followed it — the BPM
        // counted up and the waveform, whose axis is scaled by this
        // (`WaveformRenderer.effectiveTimeAxisZoom`), zoomed through
        // every intermediate rate. That is the "weird zoom jumping
        // thingie" on restart and after a cut. A real fader move
        // settles inside a third of a second; a spin-up does not.
        if nowPlaying, abs(tele.pitchPercent) <= DeckState.tempoPitchLimit {
            let seen = tempoPitchSteady[side]
            if let seen, abs(tele.pitchPercent - seen.candidate) <= Self.tempoPitchStillness {
                let polls = seen.polls + 1
                tempoPitchSteady[side] = (seen.candidate, polls)
                if polls >= Self.tempoPitchSteadyPolls {
                    next.tempoPitchPercent = DeckState.heldPitch(
                        seen.candidate, prev: next.tempoPitchPercent)
                }
            } else {
                tempoPitchSteady[side] = (tele.pitchPercent, 0)
            }
        } else {
            tempoPitchSteady[side] = nil
        }
        next.pitchSettled = tele.pitchSettled
        next.measureProgress = Double(tele.measureProgress)
        next.timecodeLockState = tele.lockState
        next.keyLockState = tele.keyLockState
        next.steadyState = tele.steadyState
        next.echoState = tele.echoState
        // M15 auto-off: the engine reports echo_state == 2 once the muted
        // input AND the wet tail have both been silent for a moment — e.g. a
        // Thru deck whose needle was lifted and whose echo has finished, or a
        // file deck whose track ended. Turn the echo off then so the deck
        // doesn't stay muted in silence; this never cuts a still-ringing echo
        // (the engine only reports 2 after the tail is gone). Un-mute the
        // engine and clear the flag here (no separate setState — `next` is
        // about to be committed).
        if next.echoDivision != nil, tele.echoState == 2 {
            releaseEcho(side)
            next.echoDivision = nil
            next.echoHeld = false
        }
        // M16 siren: the engine publishes 0 idle / 1 sounding. No auto-off
        // branch — the siren is additive, so a stuck-sounding deck is never
        // stranded in silence the way a muted echo deck would be.
        next.sirenState = tele.sirenState
        // PRD §7.2: the engine is the authority on whether a scratch is
        // still on. A load over it, a source switch or an engine restart
        // drops the park engine-side; the model follows, and the deck's
        // metadata is whatever that path installed.
        next.quickScratchParkedSecs = tele.quickScratchParkedSecs
        if tele.quickScratchSlot == nil, next.quickScratch != nil,
            Date().timeIntervalSince(quickScratchEngagedAt[side] ?? .distantPast) > 0.25
        {
            next.quickScratch = nil
            quickScratchParked[side] = nil
            doubleHostParked[side == .a ? .b : .a] = nil
        }
        next.hasTimecodeInput = tele.hasTimecodeInput
        next.controlMode = tele.controlMode
        // The input level is not stored: it never sits still, and carried
        // here it republished the deck every poll — on a turntable deck
        // for a meter nobody was looking at, on the DUB FX channel for
        // one that rebuilt the whole rack 30×/s (rig, 2026-09-26). The FX
        // pane's meter reads the engine on its own layers.
        next.sourceClass = tele.sourceClass
        next.calibrated = tele.calibrated
        next.calibrating = tele.calibrating
        next.controlOverridden = tele.controlOverridden
        readThruTempo(side: side, into: &next)
        // The strip draws the THRU deck's coming beats at the tempo the
        // DJ is using, read on its own thread.
        WaveformRenderer.setThruTempo(deckIdx: side.ffiDeckIdx, bpm: next.thruReadout?.tempo)
        WaveformRenderer.setThruOne(deckIdx: side.ffiDeckIdx, waveSecs: next.thruOneSecs)
        readLocalBpm(side: side, into: &next)
        saveTempoMapIfNeeded(side: side, deck: next)
        // Clear stale error flash once it elapses; the deck pane
        // will hide the overlay automatically when it observes
        // `Date() > errorFlashUntil`.
        if let until = next.errorFlashUntil, Date() >= until {
            next.errorFlashUntil = nil
            next.errorFlashMessage = nil
        }
        // M10.5v — `load_track` no longer blocks on
        // `analyze_beat_grid`; the engine spawns the BPM compute
        // on a detached worker thread so playback can start
        // immediately (PRD §6.4 "load never blocks playback").
        // The grid arrives asynchronously, so we poll for it
        // here.  Once we've captured a valid grid we stop polling
        // (the `next.bpm != nil` condition latches).  Tracks with
        // no detectable BPM (silence / too-short / non-musical)
        // keep polling — the cost is one FFI call returning an
        // empty `BeatGrid` per tick (~µs), well below the budget.
        if next.hasTrack, next.bpm == nil || next.gridAnchorSecs == nil {
            let tick = (bpmPollTick[side] ?? 0) &+ 1
            bpmPollTick[side] = tick
            // ~1 Hz is enough for the deck-header BPM chip to light
            // up; the Metal beat-grid pass handles its own refresh.
            if tick % 30 == 0 {
                let grid = engine.beatGrid(deckIdx: side.ffiDeckIdx)
                if grid.confidence > 0, grid.bpm > 0 {
                    next.bpm = grid.bpm
                    next.bpmConfidence = Double(grid.confidence)
                    // Capture the phase-clock anchor: the first
                    // downbeat (bar position 0). `barPhase` is the
                    // bar position of `beats[0]`, so the first
                    // downbeat sits at index `(beatsPerBar − barPhase)
                    // mod beatsPerBar`.
                    let bpb = max(1, Int(grid.beatsPerBar))
                    next.gridBeatsPerBar = bpb
                    let firstDownbeat = (bpb - Int(grid.barPhase) % bpb) % bpb
                    next.gridAnchorSecs = grid.beats.indices.contains(firstDownbeat)
                        ? grid.beats[firstDownbeat]
                        : grid.beats.first
                    // Deck just resolved a BPM that the library row
                    // had been waiting on. The lazy
                    // `ensureTrackAnalyzed` triggered at load time
                    // is what eventually writes that BPM into
                    // `track_beatgrids`, but if `recordLoad`
                    // happened to throw (legacy do/catch swallow)
                    // OR the analyze finishes *after* the engine's
                    // own analyzer, the library row would never get
                    // a BPM until the user re-selected the track.
                    // Calling `ensureTrackAnalyzed` here is
                    // idempotent (the in-flight set + the
                    // `is_track_analyzed` cache early-out makes
                    // repeat calls free) and closes that gap so
                    // the library catches up the same render tick
                    // the deck header lights up.
                    if let trackId = next.loadedLibraryTrackId {
                        ensureTrackAnalyzed(trackId: trackId)
                    }
                }
            }
        } else {
            bpmPollTick[side] = 0
        }
        captureAutoGridIfNeeded(side: side, deck: &next)
        return next
    }

    /// Stamp the first auto-analysed grid into `DeckState` and log
    /// it for offline beatgrid calibration. Skips tracks that loaded
    /// a pre-existing user/import grid.
    private func captureAutoGridIfNeeded(side: DeckSide, deck: inout DeckState) {
        guard deck.hasTrack, !deck.autoGridCaptured, deck.bpm != nil else { return }
        let grid = engine.beatGrid(deckIdx: side.ffiDeckIdx)
        guard grid.confidence > 0,
              grid.bpm > 0,
              let firstBeat = grid.beats.first
        else { return }

        deck.autoGridCaptured = true
        let source = deck.beatGridLoadSource ?? "auto"
        if source == "pending_auto" {
            deck.beatGridLoadSource = "auto"
        }
        guard source == "auto" || source == "pending_auto" else { return }

        deck.autoGridBpm = grid.bpm
        deck.autoGridAnchorSecs = Double(firstBeat)
        BeatgridCalibrationLog.logAutoGrid(
            side: "\(side)",
            trackId: deck.loadedLibraryTrackId,
            path: deck.sourceURL?.path,
            title: deck.trackTitle ?? deck.displayName,
            artist: deck.trackArtist,
            durationSecs: deck.durationSecs,
            source: deck.beatGridLoadSource ?? "auto",
            bpm: grid.bpm,
            anchorSecs: Double(firstBeat),
            confidence: Double(grid.confidence),
            beatCount: grid.beats.count)
    }

    // MARK: Master deck (PRD §6.4)

    private func recomputeMaster() {
        // Single-deck modes (Prep, single-channel Timecode) only
        // ever have deck A. Pinning master to .a keeps the MASTER
        // chip stable and stops the non-master Space-load logic
        // from ever picking the non-existent deck B.
        guard twoDeckMode else {
            if masterDeck != .a { masterDeck = .a }
            stickyMaster = .a
            return
        }
        // A deck counts once its play state has held: a crackling
        // cartridge contact starts and stops a timecode deck many
        // times a second, and must not take the master each time.
        let now = Date()
        for (side, deck) in [(DeckSide.a, deckA), (.b, deckB)]
        where settledPlay[side, default: SettledPlay()].update(
            playing: deck.isPlaying, at: now.timeIntervalSinceReferenceDate) {
            lastPlayStart[side] = now
        }
        let aPlaying = settledPlay[.a]?.isPlaying ?? false
        let bPlaying = settledPlay[.b]?.isPlaying ?? false
        let newMaster: DeckSide
        switch (aPlaying, bPlaying) {
        case (true, false): newMaster = .a
        case (false, true): newMaster = .b
        case (true, true):
            let aTs = lastPlayStart[.a] ?? .distantPast
            let bTs = lastPlayStart[.b] ?? .distantPast
            newMaster = (aTs >= bTs) ? .a : .b
        case (false, false): newMaster = stickyMaster
        }
        if masterDeck != newMaster {
            masterDeck = newMaster
        }
        stickyMaster = newMaster
    }

    // MARK: Track load + transport

    /// Load a track onto `side` (M10.5d background-load).
    ///
    /// **Refuses (and red-flashes the deck pane) when** the target
    /// deck is currently playing **and** the load-into-playing-deck
    /// guard is active (PRD §5.5 + §6.4 — the user must lift the
    /// needle / pause first). M10.5r relaxed the guard:
    ///
    /// * Prep mode always allows the load — Prep is a single-deck
    ///   rehearsal shell, not a stage workflow.
    /// * Performance / Timecode mode respects
    ///   `allowLoadIntoRunningDeckInPerformance` — the user opts in
    ///   from Preferences if they want to drop tracks mid-play.
    ///
    /// Also refuses when another load is already in flight on the
    /// same deck (avoids racing two decoders against each other
    /// and stomping the deck's `Arc<Track>`).
    ///
    /// **Concurrency (M10.5v).** `engine.loadTrack` is the Rust
    /// FFI, which since M10.5v returns the *instant* the audio
    /// thread receives the new `Arc<Track>` (~50 ms decode +
    /// near-zero swap). Offline peaks (~10–30 ms) and
    /// `analyze_beat_grid` (~100–400 ms) run on a detached
    /// `std::thread` inside the engine, so playback is never
    /// gated on analysis (PRD §6.4 "load never blocks playback").
    /// We still wrap the FFI call in `Task.detached` so the
    /// decode itself doesn't block the SwiftUI main actor.
    /// Returns `true` once the engine has accepted the track and
    /// playback is possible — the waveform + BPM may still be a
    /// few frames behind.
    ///
    /// **Optimistic UI.** Title + format chip flip to the *new*
    /// file before decode starts (so the deck immediately reads
    /// "Loading… MyTrack.mp3"); duration / has-track land once the
    /// FFI call returns. The previous track's waveform is cleared
    /// at swap time (engine sets `peaks[idx] = None`); the
    /// renderer's `peaksGeneration` mismatch handler resets the
    /// view at that moment, then re-populates when the detached
    /// peaks thread installs the new data. The BPM column shows
    /// "—" until the detached BPM thread finishes, then populates
    /// via the 30 Hz position poll.
    @discardableResult
    /// Why a load must not happen now, or `nil`. While a recording is
    /// open, deck A holds its side: the rip's trims, split markers and
    /// audition all apply to whatever is on it, so a library track
    /// dropped there played under the recording's trims (rig,
    /// 2026-09-24). The refusal names what ends the recording.
    nonisolated static func loadRefusal(ripPhase: RipUiPhase, ripOwned: Bool) -> String? {
        guard !ripOwned else { return nil }
        switch ripPhase {
        case .none:
            return nil
        case .capture:
            return "Recording in progress — press STOP, then finish the review before loading a track."
        case .review, .failed:
            return "Deck A holds the recording — Encode & Import it or Discard it before loading a track."
        case .encoding:
            return "The recording is being imported — wait for it to finish before loading a track."
        case .done:
            return "Press Done to leave the recording before loading a track."
        }
    }

    /// `ripOwned` is the recording's own loads — the spill for audition,
    /// a re-split side — which are exactly what its phase is for.
    func loadTrack(side: DeckSide, url: URL, ripOwned: Bool = false) async -> Bool {
        if let refusal = Self.loadRefusal(ripPhase: ripPhase, ripOwned: ripOwned) {
            flashLoadError(side: side, message: Self.loadRefusalBadge(ripPhase: ripPhase))
            surfaceError(refusal)
            return false
        }
        guard isRunning else {
            surfaceError("Engine not running. Open Preferences (⌘,) and Start.")
            return false
        }
        let target = state(for: side)
        if target.isPlaying, !canLoadIntoPlayingDeck() {
            flashLoadError(side: side)
            return false
        }
        if target.isLoading {
            flashLoadError(side: side, message: "DECK \(side.label) IS STILL LOADING")
            surfaceError("Deck \(side.label) is already loading a track. Wait or load onto the other deck.")
            return false
        }

        finalizeBeatgridSessionIfNeeded(side: side, deck: target)

        // Optimistic UI: header pill flips to LOADING + new file
        // basename appears before ANY other work — including the
        // library lookups below. Those are sub-ms when the library
        // lock is free, but a busy library (batch import, an
        // analysis commit) can hold it briefly; the pill must not
        // stay frozen in its pre-load state while we wait. We clear
        // the old tag-derived title / artist so the header doesn't
        // show stale metadata from the previous track during the
        // decode window.
        var starting = target
        starting.isLoading = true
        starting.sourceURL = url
        starting.displayName = url.deletingPathExtension().lastPathComponent
        starting.trackTitle = nil
        starting.trackArtist = nil
        starting.bpm = nil
        starting.bpmConfidence = 0
        starting.key = nil
        starting.errorFlashUntil = nil
        starting.errorFlashMessage = nil
        starting.autoGridBpm = nil
        starting.autoGridAnchorSecs = nil
        starting.autoGridCaptured = false
        starting.beatGridLoadSource = "pending_auto"
        starting.manualGridEditCount = 0
        // Loading a new track drops any engaged echo-out — otherwise the deck
        // stays muted (100 % wet) and the fresh track is silent until the
        // operator works out why (M15). Un-mute the engine and clear the flag.
        if target.echoDivision != nil {
            releaseEcho(side)
        }
        starting.echoDivision = nil
        starting.echoHeld = false
        tapToGrid(for: side).cancel()
        setState(starting, for: side)

        let preloadedGrid = libraryBeatGridForPendingLoad(url: url)
        if let source = preloadedGrid?.source {
            var pending = state(for: side)
            pending.beatGridLoadSource = source
            setState(pending, for: side)
        }

        let deckIdx = side.ffiDeckIdx
        let engineRef = engine
        // M11d.5 round 4 — single source of truth for the deck's
        // beat grid. If the load came from a library row (selection
        // + Space, or a library drag where the user selected the
        // row first), look up the active row in `track_beatgrids`
        // and hand it to the engine in the same FFI call. The
        // engine's background worker then installs the library
        // row's `(bpm, anchor_secs)` directly and skips the
        // ~100–400 ms `dub_bpm::analyze_beat_grid` step. The
        // DeckHeader and the LibraryView now read the same number
        // by construction (closes UI-BACKLOG C-26), and the
        // renderer's `confidence > 0` latch on the beat-grid poll
        // fires on the first Metal frame after load instead of
        // polling indefinitely on tracks the engine analyser
        // legitimately rejects (closes UI-BACKLOG B-25). The
        // lookup is a single indexed SELECT, sub-millisecond on
        // any size of library; safe on the main actor.
        //
        // Returns `nil` for the Finder-drag case (no library row),
        // for the library-load-of-fresh-track case (no auto row
        // yet — `ensureTrackAnalyzed` will write one a few seconds
        // after load completes, so subsequent loads of the same
        // file take the fast path), and for the explicit
        // "library row exists but no active grid yet" case
        // (silence-track that the analyser legitimately
        // produced no grid for). All three cases fall through to
        // the engine's existing `analyze_beat_grid` path with no
        // behaviour change.
        let genreForLoad = libraryGenreForPendingLoad(url: url)
        // Auto-gain (M16): resolve the track's stored loudness gain
        // before the load so the engine applies it atomically with the
        // swap. `nil` for unanalyzed tracks / Finder drags → the engine
        // loads at unity. Resolved here, on the main actor, off the
        // same single-SELECT path as the beat grid; never re-read after.
        let autoGainForLoad = autoGainForPendingLoad(url: url)
        let result: Result<Void, Error> = await Task.detached(priority: .userInitiated) {
            do {
                try engineRef.loadTrack(
                    deckIdx: deckIdx,
                    path: url.path,
                    libraryBeatGrid: preloadedGrid,
                    genre: genreForLoad,
                    autoGain: autoGainForLoad
                )
                return .success(())
            } catch {
                return .failure(error)
            }
        }.value

        switch result {
        case .success:
            var next = state(for: side)
            next.hasTrack = true
            next.atEnd = false
            next.isPlaying = false
            next.isLoading = false
            // Drop the previous track's cues; library tracks repopulate
            // theirs in `recordLibraryLoadIfApplicable`, Finder drags
            // stay empty.
            next.hotCues = Array(repeating: nil, count: DeckState.hotCueCount)
            next.hotCuesFrom = nil
            if let info = engine.trackInfo(deckIdx: deckIdx) {
                next.durationSecs = info.durationSecs
                next.formatChip = formatChip(for: url, info: info)
                next.trackTitle = info.title.isEmpty ? nil : info.title
                next.trackArtist = info.artist.isEmpty ? nil : info.artist
            }
            // PRD-BEATS §4.5 instant-display contract: whenever
            // the library has ANY analyzed grid for this track
            // (auto, imported, or user_tap), publish the library
            // row's BPM the same render tick the load handshake
            // resolves. There is no "wait for the engine to re-
            // confirm" branch any more. The engine's later poll
            // tick reports the same number (the engine's grid is
            // built from the library row via `synthesise_beat_grid`
            // for non-auto / locked rows; for auto / unlocked rows
            // the engine re-runs analysis but the BPM should not
            // change for a deterministic track + algorithm pair,
            // and the previous "show — until re-analysis lands"
            // branch was the source of the user's "BPM doesn't
            // appear immediately" complaint).
            //
            // Library-row → deck-header parity is gate 14 in
            // PRD-BEATS §7. The library row publisher and the
            // engine poll publisher must agree the same render
            // frame the load completes; this branch is the
            // single source of truth at load time.
            if let supplied = preloadedGrid {
                next.bpm = supplied.bpm
                next.bpmConfidence = 1.0
            } else {
                next.bpm = nil
                next.bpmConfidence = 0
            }
            setState(next, for: side)
            recomputeMaster()
            // M11d.2: record a play_history row when the source
            // URL came from the library (i.e. the user clicked a
            // row in LibraryView, which populated
            // `selectedLibraryTrackId`). Finder drags don't write
            // history because there's no library row yet; the
            // background importer can pull them in later.
            recordLibraryLoadIfApplicable(side: side, url: url)
            return true
        case .failure(let error):
            var failed = state(for: side)
            failed.isLoading = false
            setState(failed, for: side)
            if let engineError = error as? EngineError {
                surfaceError(describe(engineError))
            } else {
                surfaceError("Unexpected load error: \(error.localizedDescription)")
            }
            return false
        }
    }

    /// Load the FS-browser selection into the appropriate target
    /// deck. PRD §5.5 — bound to `Space` in `MainView`.
    ///
    /// Target deck selection:
    /// * Two-deck (Timecode + non-empty deck-B channels) → the
    ///   non-master deck.
    /// * Single-deck (Timecode single-channel **or** Prep) → deck
    ///   A. Prep mode by definition has no deck B, and single-
    ///   channel Timecode never spins one up, so "non-master" isn't
    ///   meaningful and Space loads onto the only deck that exists.
    // MARK: - Library access (M11d)

    /// Open the canonical library at
    /// `~/Library/Application Support/Dub/library.sqlite`. Safe to
    /// call repeatedly; the FFI handle is idempotent on re-open.
    /// Called once from `MainView.onAppear`.
    func openLibraryIfNeeded() {
        // The test runner hosts the whole app, and this is the DJ's own
        // library: a test run scanned and copied it (2026-12-24).
        guard !libraryModel.libraryIsOpen, !QuitGuard.underTest else { return }
        do {
            try library.openDefault()
            libraryModel.libraryIsOpen = true
            if let order = try? library.importOrder() { importOrder = order }
            if let low = try? library.tempoRangeLow() {
                tempoRangeLow = low
                try? engine.setTempoRangeLow(low: low)
            }
            try? library.setDisabledSources(sources: disabledSourceTags)
            refreshLibraryStats()
            reloadCrates()
            reloadImportedSources()
            reloadFavoriteSlots()
            refreshMissingTrackCount()
            startMissingFilesScanner()
            // Auto-rescan every enabled external library (Serato / Traktor /
            // iTunes) from its default location, in the background. Idempotent
            // + fast for already-known files; the sidebar refreshes when done.
            scanEnabledSources()
        } catch {
            surfaceError("Failed to open library: \(error.localizedDescription)")
            // After this turn: a dialog here would hold up the launch.
            Task { @MainActor in self.offerRestore(after: error) }
        }
    }

    /// Refresh `libraryTrackCount`. Cheap (`SELECT COUNT(*) FROM
    /// tracks`); called on app launch and after every import.
    func refreshLibraryStats() {
        guard libraryModel.libraryIsOpen else { return }
        if let count = try? library.trackCount() {
            libraryModel.libraryTrackCount = count
        }
    }

    // MARK: - Dub crates (M11d-next, PRD §8.5.1)

    /// Re-read the flat crate list into `libraryModel.crates`. Cheap
    /// (`crates` LEFT JOIN `crate_tracks`, GROUP BY); called on
    /// library open and after every crate mutation so the sidebar
    /// names + track counts stay live. Synchronous read on the main
    /// actor — the crate table is tiny (a working DJ has tens of
    /// crates, not thousands), so the SQLite round-trip is sub-
    /// millisecond and not worth a detached hop.
    func reloadCrates() {
        guard libraryModel.libraryIsOpen else {
            libraryModel.crates = []
            return
        }
        do {
            libraryModel.crates = try library.listCrates()
        } catch {
            surfaceError("Couldn't load crates: \(error.localizedDescription)")
        }
    }

    /// Re-read the imported-source crate trees + per-source track counts
    /// into `libraryModel.importedSources`, one group per source that has
    /// data. Called on library open and after every source import so the
    /// sidebar's "Imported Sources" section stays live. Cheap reads on the
    /// main actor (the imported-crate tables are small); Phase B will also
    /// include preference-enabled-but-empty sources so a freshly enabled
    /// source shows a node before its scan finishes.
    func reloadImportedSources() {
        guard libraryModel.libraryIsOpen else {
            libraryModel.importedSources = []
            return
        }
        var groups: [ImportedSourceGroup] = []
        for kind in ImportedSourceKind.allCases
        where isSourceEnabled(kind) && !isHiddenInSidebar(kind) {
            let tag = kind.sourceTag
            let crates = (try? library.listImportedCrates(source: tag)) ?? []
            let count = (try? library.countTracksBySource(source: tag)) ?? 0
            if count > 0 || !crates.isEmpty {
                groups.append(
                    ImportedSourceGroup(kind: kind, trackCount: count, crates: crates))
            }
        }
        libraryModel.importedSources = groups
    }

    /// Create a new top-level Dub crate, refresh the list, and
    /// return its id (so the caller can drop the user straight into
    /// inline-rename). Surfaces a name-conflict inline rather than
    /// as a toast. Returns `nil` on failure.
    @discardableResult
    func createCrate(named name: String) -> Int64? {
        guard libraryModel.libraryIsOpen else { return nil }
        do {
            let id = try library.createCrate(name: name, parentId: nil)
            reloadCrates()
            return id
        } catch {
            surfaceError("Couldn't create crate: \(error.localizedDescription)")
            return nil
        }
    }

    /// Rename a crate. No-ops cleanly when the new name is unchanged
    /// or empty (the caller already trimmed). Reloads on success.
    func renameCrate(_ crateId: Int64, to newName: String) {
        guard libraryModel.libraryIsOpen else { return }
        let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        do {
            try library.renameCrate(crateId: crateId, newName: trimmed)
            reloadCrates()
        } catch {
            surfaceError("Couldn't rename crate: \(error.localizedDescription)")
            reloadCrates()
        }
    }

    /// Delete a crate (members + child crates cascade in SQLite).
    func deleteCrate(_ crateId: Int64) {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.deleteCrate(crateId: crateId)
            reloadCrates()
            libraryModel.crateContentGeneration &+= 1
        } catch {
            surfaceError("Couldn't delete crate: \(error.localizedDescription)")
            reloadCrates()
        }
    }

    /// Add tracks to a crate by canonical id, appending in order.
    /// Returns how many were freshly added (re-adds count as 0).
    /// Reloads counts + bumps the content generation so a currently-
    /// open crate refreshes.
    @discardableResult
    func addTracksToCrate(_ crateId: Int64, trackIds: [String]) -> Int {
        guard libraryModel.libraryIsOpen, !trackIds.isEmpty else { return 0 }
        var added = 0
        do {
            for id in trackIds {
                if try library.addTrackToCrate(crateId: crateId, trackId: id) {
                    added += 1
                }
            }
            reloadCrates()
            libraryModel.crateContentGeneration &+= 1
        } catch {
            surfaceError("Couldn't add to crate: \(error.localizedDescription)")
            reloadCrates()
        }
        return added
    }

    /// Resolve dropped file URLs to canonical track ids (only files
    /// already in the library map; Finder-drag of an un-imported
    /// file resolves to `nil` and is skipped) and add them to the
    /// crate. The on-screen track rows drag a file URL (see
    /// `LibraryView.libraryDragURL`), so this is the same payload
    /// the deck-load drop path consumes.
    func addDroppedURLsToCrate(_ crateId: Int64, urls: [URL]) {
        guard libraryModel.libraryIsOpen, !urls.isEmpty else { return }
        var ids: [String] = []
        for url in urls {
            // `try?` flattens the throwing `String?` return into a
            // single optional, so one `if let` unwraps both layers.
            if let id = try? library.trackIdForPath(path: url.path) {
                ids.append(id)
            }
        }
        addTracksToCrate(crateId, trackIds: ids)
    }

    /// Remove a track from a crate.
    func removeTrackFromCrate(_ crateId: Int64, trackId: String) {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.removeTrackFromCrate(crateId: crateId, trackId: trackId)
            reloadCrates()
            libraryModel.crateContentGeneration &+= 1
        } catch {
            surfaceError("Couldn't remove from crate: \(error.localizedDescription)")
            reloadCrates()
        }
    }

    /// Persist a crate's member ordering. The caller (LibraryView)
    /// computes the new full order locally for instant feedback and
    /// hands it here to write through; we bump the content
    /// generation so the visible list re-fetches the canonical order.
    func setCrateOrder(_ crateId: Int64, orderedTrackIds: [String]) {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.setCrateTrackOrder(
                crateId: crateId, orderedTrackIds: orderedTrackIds)
            libraryModel.crateContentGeneration &+= 1
        } catch {
            surfaceError("Couldn't reorder crate: \(error.localizedDescription)")
            libraryModel.crateContentGeneration &+= 1
        }
    }

    /// The per-volume reachability cache for the set of mount points
    /// present in a track list. Each unique non-nil mount point hits the
    /// filesystem exactly once via `FileManager.fileExists(atPath:
    /// isDirectory:)`; `nil` mount points (volumes the library has on
    /// record but can't currently locate) implicitly map to unreachable
    /// without a syscall. Recomputed by `LibraryView.refreshTracks`
    /// whenever the displayed track set changes (source switch, search,
    /// post-import refresh) — never per frame; an SSD staying plugged
    /// in is the common case and we don't want to syscall every scroll
    /// tick.
    ///
    /// The probe half: pure over its
    /// inputs and free of the model, so `LibraryView.refreshTracks`
    /// runs it on its fetch task. A `stat(2)` per mount point is
    /// nothing for an internal SSD and anything at all for a network
    /// volume that has gone away — which is not a thing to find out on
    /// the main thread.
    nonisolated static func probeVolumeReachability(
        for tracks: [LibraryTrack], previous: [String: Bool]
    ) -> [String: Bool] {
        var mountPoints = Set<String>()
        for t in tracks {
            if let m = t.primaryVolumeMountPoint, !m.isEmpty {
                mountPoints.insert(m)
            }
        }
        // Drop entries for mount points no longer in view so the
        // cache stays bounded.
        var next = previous.filter { mountPoints.contains($0.key) }
        for m in mountPoints {
            var isDir: ObjCBool = false
            let exists = FileManager.default.fileExists(atPath: m, isDirectory: &isDir)
            next[m] = exists && isDir.boolValue
        }
        return next
    }

    /// The publish half: only writes when something changed, so the
    /// common case — an SSD that stayed plugged in — invalidates nothing.
    func applyVolumeReachability(_ next: [String: Bool]) {
        if next != libraryModel.volumeReachability {
            libraryModel.volumeReachability = next
        }
    }

    /// `true` unless we have positive evidence the track's volume is
    /// unreachable. Used by the LibraryView to render the missing-file
    /// glyph.
    ///
    /// Optimistic by design: the reachability cache is populated one
    /// runloop tick *after* rows first render (see
    /// `refreshVolumeReachability`'s call site), so a pessimistic
    /// "unknown → unreachable" default flashes the red ⚠ on every row
    /// in that window — and any path that leaves the cache unpopulated
    /// for a mount point pins the false positive permanently (the bug
    /// this fixes: a healthy internal-volume library showing ⚠ on
    /// every track). We only cry wolf when a probe *positively*
    /// returned `false` for the mount point. A track with no volume on
    /// record is handled by the load path, not this glyph.
    func isTrackReachable(_ track: LibraryTrack) -> Bool {
        guard let m = track.primaryVolumeMountPoint, !m.isEmpty else { return true }
        // `nil` (not yet probed) and `true` both read as reachable;
        // only an explicit `false` flags the track.
        return libraryModel.volumeReachability[m] != false
    }

    // MARK: - M11d.4 Missing-files scanner

    /// Refresh `missingTrackCount` from the library. Cheap
    /// (`COUNT(*)` over a small partial index). Called on
    /// app launch, after every import, and after each scanner
    /// batch + Relocate run.
    func refreshMissingTrackCount() {
        guard libraryModel.libraryIsOpen else { return }
        if let n = try? library.missingTrackCount() {
            libraryModel.missingTrackCount = n
        }
    }

    /// Run one scanner pass. Pulls a batch of `track_files`
    /// rows (stalest first per PRD §8.5.5), probes each path
    /// via `FileManager.fileExists`, and writes the verdict
    /// back through the FFI. Returns the number of files
    /// checked so the caller can decide whether more work
    /// remains.
    ///
    /// Implemented as `async` so the call site (the periodic
    /// scanner Task) can await without blocking the main
    /// actor. The actual filesystem + FFI work is dispatched
    /// to a detached background task; results are merged on
    /// the main actor.
    @discardableResult
    func scanMissingFilesBatch(batchSize: UInt32 = 100) async -> UInt32 {
        guard libraryModel.libraryIsOpen else { return 0 }
        let library = self.library
        let now = Int64(Date().timeIntervalSince1970)
        let processed: UInt32 = await Task.detached(priority: .utility) {
            let rows: [LibraryFileScanRow]
            do {
                rows = try library.listFilesForScan(batchSize: batchSize)
            } catch {
                return 0
            }
            var count: UInt32 = 0
            for r in rows {
                let isMissing: Bool
                if let mount = r.mountPoint, !mount.isEmpty {
                    let abs = (mount as NSString).appendingPathComponent(r.relativePath)
                    isMissing = !FileManager.default.fileExists(atPath: abs)
                } else {
                    isMissing = true
                }
                // One write per scanned row regardless of whether
                // `is_missing` flipped: `mark_file_state` also
                // advances `last_checked_at`, and that's what
                // `list_files_for_scan`'s stalest-first ORDER BY
                // uses to avoid re-picking the same rows on the
                // next pass. The previous if/else here branched on
                // `isMissing != r.wasMissing` but both arms called
                // `markFileState` with identical arguments — pure
                // dead code from an in-flight refactor. PRD §8.5.5
                // (rate-limited scanner) is unaffected: cadence is
                // governed by `startMissingFilesScanner`'s sleep
                // schedule, not by skipping writes.
                do {
                    try library.markFileState(
                        fileId: r.fileId,
                        isMissing: isMissing,
                        timestampUnixSecs: now
                    )
                } catch {
                    continue
                }
                count += 1
            }
            return count
        }.value
        refreshMissingTrackCount()
        return processed
    }

    /// Kick off the long-lived scanner Task that walks the
    /// library on a low-priority cadence per PRD §8.5.5:
    /// ~100 files / 30 s. A scratch DJ's library tops out
    /// around 50–100 k tracks, so a full pass takes
    /// ~15–30 min, which is well below the "drive ejected,
    /// drive re-mounted" event timescale.
    func startMissingFilesScanner() {
        guard libraryScannerTask == nil else { return }
        libraryScannerTask = Task.detached(priority: .background) { [weak self] in
            // Initial fast pass while the user is staring at
            // the browser, then a slow steady-state cadence.
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            var copyAskedAt: Date?
            while !Task.isCancelled {
                // Hourly, for a Dub that stays open for days.
                if copyAskedAt.map({ Date().timeIntervalSince($0) >= 3_600 }) ?? true {
                    copyAskedAt = Date()
                    await self?.backUpLibraryDaily()
                }
                let processed = await self?.scanMissingFilesBatch(batchSize: 100) ?? 0
                let nextDelayNs: UInt64 = processed == 0
                    ? 5 * 60 * 1_000_000_000   // nothing to do → 5 min nap
                    : 30 * 1_000_000_000        // batch processed → 30 s
                try? await Task.sleep(nanoseconds: nextDelayNs)
            }
        }
    }

    /// Stop the scanner. Called on app shutdown.
    func stopMissingFilesScanner() {
        libraryScannerTask?.cancel()
        libraryScannerTask = nil
    }

    /// Run a Relocate pass per PRD §8.5.5. Walks the supplied
    /// directory (recursively), and for each candidate audio
    /// file compares its computed fingerprint + duration +
    /// filename against the set of currently-missing tracks.
    /// On match, registers a new `track_files` row pointing at
    /// the relocated path (the original row stays on record
    /// so the touring SSD can resurrect it later).
    ///
    /// Matching rules mirror PRD §8.1's dedupe:
    ///   * Chromaprint similarity ≥ 0.98, **or**
    ///   * filename match (basename equality), **and**
    ///   * duration delta < 200 ms in both cases.
    ///
    /// Returns `(matched, unmatched)` so the Relocate sheet can
    /// surface a "matched 42 of 247 missing tracks" line.
    @discardableResult
    func runRelocate(matchingFolder folder: URL) async -> (matched: UInt32, unmatched: UInt32) {
        guard libraryModel.libraryIsOpen else { return (0, 0) }
        if libraryModel.relocateInProgress { return (0, 0) }
        libraryModel.relocateInProgress = true
        defer { libraryModel.relocateInProgress = false }

        let library = self.library
        let folderPath = folder.path
        let result: (UInt32, UInt32) = await Task.detached(priority: .userInitiated) {
            return Self.relocateImpl(library: library, folderPath: folderPath)
        }.value
        libraryModel.lastRelocateMatches = result.0
        libraryModel.lastRelocateUnmatched = result.1
        refreshMissingTrackCount()
        return result
    }

    /// Internal worker for `runRelocate`. Pure function over
    /// the FFI handle; called from a detached Task so it never
    /// blocks the main actor. Each candidate file is handed to
    /// `try_relocate_candidate` which does the heavy lifting
    /// (decode + fingerprint + similarity + duration check +
    /// relocate commit) on the Rust side where the dedupe
    /// primitives already live.
    ///
    /// Limit `5 000` matches the browser's "All Tracks" cap;
    /// libraries bigger than that need multiple Relocate
    /// passes, which is acceptable workflow-wise.
    private nonisolated static func relocateImpl(library: DubLibrary, folderPath: String) -> (UInt32, UInt32) {
        // Snapshot the pre-pass count so we can compute
        // `matched = before - after` without trusting per-call
        // success returns (a hung FK insert still bumps
        // `matched` correctly because the count drops only on a
        // successful relocate_track).
        let totalBefore: UInt64
        do {
            totalBefore = try library.missingTrackCount()
        } catch {
            return (0, 0)
        }
        if totalBefore == 0 { return (0, 0) }

        let audioExts: Set<String> = [
            "wav", "flac", "aif", "aiff", "mp3", "m4a", "aac", "ogg", "opus",
        ]
        let enumerator = FileManager.default.enumerator(
            at: URL(fileURLWithPath: folderPath),
            includingPropertiesForKeys: [.isRegularFileKey],
            options: [.skipsHiddenFiles]
        )
        guard let walker = enumerator else {
            return (0, UInt32(min(totalBefore, UInt64(UInt32.max))))
        }
        for case let url as URL in walker {
            if !audioExts.contains(url.pathExtension.lowercased()) { continue }
            _ = try? library.tryRelocateCandidate(
                absolutePath: url.path,
                limitMissing: 5_000
            )
        }
        let totalAfter = (try? library.missingTrackCount()) ?? totalBefore
        let matched = totalBefore > totalAfter ? totalBefore - totalAfter : 0
        return (
            UInt32(min(matched, UInt64(UInt32.max))),
            UInt32(min(totalAfter, UInt64(UInt32.max)))
        )
    }

    /// Walk the supplied folder via the M11c importer. Runs on a
    /// detached background queue so the UI stays responsive; the
    /// completion handler hops back to the main actor to update
    /// `libraryTrackCount` and `lastImportSummary`. Idempotent —
    /// re-importing the same folder refreshes metadata without
    /// duplicating identity rows (proven by
    /// `re_import_is_idempotent` in `dub-library`).
    func importLibraryFolder(_ folder: URL) async {
        guard libraryModel.libraryIsOpen else {
            surfaceError("Library is not open yet.")
            return
        }
        if libraryModel.libraryImportInProgress {
            surfaceError("An import is already running.")
            return
        }
        libraryModel.libraryImportInProgress = true
        let library = self.library
        let path = folder.path
        let result: Result<LibraryImportSummary, Error> = await Task.detached(priority: .userInitiated) {
            do {
                let s = try library.importFolder(path: path)
                return .success(s)
            } catch {
                return .failure(error)
            }
        }.value
        libraryModel.libraryImportInProgress = false
        switch result {
        case .success(let summary):
            libraryModel.lastImportSummary = summary
            refreshLibraryStats()
            refreshMissingTrackCount()
            let changed = summary.added
                + summary.refreshed
                + summary.merged
                + summary.siblingVersions
            if changed == 0 {
                if let first = summary.errors.first {
                    surfaceNotice("Import skipped \(summary.skipped) file(s): \(first)")
                } else {
                    surfaceNotice("Import found no supported audio files.")
                }
            }
        case .failure(let err):
            surfaceError("Import failed: \(err.localizedDescription)")
        }
    }

    // MARK: - External library sources (Serato / Traktor / iTunes)

    /// Discover the default on-disk locations of the importable external
    /// libraries. Cheap; safe to call before the library is open.
    func discoveredSourceLocations() -> [LibrarySourceLocation] {
        var locations = library.discoverDefaultSources()
        if let chosen = itunesLibraryPath {
            let tag = ImportedSourceKind.itunes.sourceTag
            locations.removeAll { $0.kind == tag }
            locations.append(LibrarySourceLocation(
                kind: tag, path: chosen,
                exists: FileManager.default.fileExists(atPath: chosen)))
        }
        return locations
    }

    /// The XML the Apple Music source reads: the DJ's choice, else the
    /// first default location that exists.
    var itunesLibraryLocation: LibrarySourceLocation? {
        discoveredSourceLocations().first { $0.kind == ImportedSourceKind.itunes.sourceTag }
    }

    /// Point the Apple Music source at another library XML (nil: back to
    /// the default) and read it now, which swaps the Apple Music node over
    /// to that library's tracks and playlists.
    func chooseItunesLibrary(_ path: String?) {
        itunesLibraryPath = path
        guard itunesImportEnabled else { return }
        reloadItunesLibrary()
    }

    /// Read the followed Apple Music library again (the sidebar node's
    /// right-click). Besides launch, the only time Dub reads it: no
    /// background watch competes with a set for the disk or the CPU.
    func reloadItunesLibrary() {
        guard let loc = itunesLibraryLocation, loc.exists else {
            surfaceError("Apple Music library not found. Choose it in Preferences ▸ Library.")
            return
        }
        Task { @MainActor in await importExternalSource(.itunes, path: loc.path) }
    }

    /// Import one external source from `path` (the `_Serato_` folder, a
    /// `collection.nml`, a `rekordbox.xml`, or an iTunes `Library.xml`), then
    /// refresh the sidebar's Imported Sources section. Idempotent; the FFI runs on a
    /// background queue. No-op while another import is in flight.
    func importExternalSource(_ kind: ImportedSourceKind, path: String) async {
        guard libraryModel.libraryIsOpen, !libraryModel.libraryImportInProgress else { return }
        libraryModel.libraryImportInProgress = true
        let library = self.library
        let result: Result<LibraryImportSummary, Error> = await Task.detached(
            priority: .userInitiated
        ) {
            do {
                let summary: LibraryImportSummary
                switch kind {
                case .serato: summary = try library.importSerato(path: path)
                case .traktor: summary = try library.importTraktor(path: path)
                case .rekordbox: summary = try library.importRekordbox(path: path)
                case .itunes: summary = try library.importItunes(path: path)
                }
                return .success(summary)
            } catch {
                return .failure(error)
            }
        }.value
        libraryModel.libraryImportInProgress = false
        switch result {
        case .success(let summary):
            libraryModel.lastImportSummary = summary
            refreshLibraryStats()
            reloadImportedSources()
        case .failure(let err):
            surfaceError("\(kind.label) import failed: \(err.localizedDescription)")
        }
    }

    /// Scan + import every *enabled* external source from its default
    /// location (Preferences ▸ Libraries). Called on library open and after
    /// a source is toggled on. Sources import one after another; an app
    /// that isn't installed (location absent) is skipped silently.
    func scanEnabledSources() {
        guard libraryModel.libraryIsOpen else { return }
        let wanted: [ImportedSourceKind] = [
            (ImportedSourceKind.serato, seratoImportEnabled),
            (ImportedSourceKind.traktor, traktorImportEnabled),
            (ImportedSourceKind.rekordbox, rekordboxImportEnabled),
            (ImportedSourceKind.itunes, itunesImportEnabled),
        ]
        .filter(\.1)
        .map(\.0)
        guard !wanted.isEmpty else { return }
        let locations = discoveredSourceLocations()
        Task { @MainActor in
            for kind in wanted {
                guard
                    let loc = locations.first(where: { $0.kind == kind.sourceTag }),
                    loc.exists
                else { continue }
                await importExternalSource(kind, path: loc.path)
            }
        }
    }

    /// Resolve a canonical track id to its on-disk URL and store it
    /// in `browserSelection` so the existing Space-load + drag
    /// paths (PRD §6.4) Just Work. Surfaces a polite error when
    /// the file is currently unreachable (volume unmounted, track
    /// deleted) instead of writing a bogus URL.
    func selectLibraryTrack(_ trackId: String) {
        selectLibraryTrack(trackId, snapshot: nil)
    }

    /// Selection variant that also takes the full `LibraryTrack`
    /// row snapshot, so the load path can stamp the track's key
    /// (and future per-track attributes) onto `DeckState` without
    /// an extra FFI round-trip. LibraryView calls this when the
    /// user clicks a row, passing the row it already has in
    /// memory. The id-only overload above is kept for callers
    /// that haven't yet been threaded with row snapshots.
    func selectLibraryTrack(_ trackId: String, snapshot: LibraryTrack?) {
        guard libraryModel.libraryIsOpen else { return }
        do {
            if let path = try library.trackPath(trackId: trackId) {
                librarySelection.browserSelection = URL(fileURLWithPath: path)
                librarySelection.selectedLibraryTrackId = trackId
                librarySelection.selectedLibraryTrack = snapshot
            } else {
                librarySelection.browserSelection = nil
                librarySelection.selectedLibraryTrackId = nil
                librarySelection.selectedLibraryTrack = nil
                surfaceNotice("Track is unreachable — the source volume may be unmounted.")
            }
        } catch {
            surfaceNotice("Failed to resolve track: \(error.localizedDescription)")
        }
    }

    /// Write a `play_history` row when the just-loaded URL came
    /// from the M11d library (i.e. the user clicked a row in
    /// `LibraryView` rather than dragging a file from Finder).
    /// The matching is done by URL equality against the
    /// previously-cached `selectedLibraryTrackId` — robust to
    /// the Apple shell's path-normalisation foibles because
    /// both sides went through the same
    /// `library.trackPath(trackId:)` → URL conversion.
    ///
    /// The deck index is mapped from `DeckSide` to the
    /// `(0 = A, 1 = B)` convention `play_history.deck`
    /// enforces. `timestamp_ms` is unix-millis from the Swift
    /// wall clock.
    ///
    /// Failures are surfaced silently to `lastError` instead of
    /// flashing the deck pane — a missed history row is a
    /// cosmetic glitch on the smart-crate, not a load failure
    /// the DJ needs to see.
    /// Fetch the genre string the engine should use when picking
    /// its `OctaveProfile` for the (rare) case where the engine
    /// still has to run a fresh analysis on this load — i.e. the
    /// active library row is an `auto` row and not grid-locked.
    /// Locked rows and imported (`user_tap`, `serato`, `traktor`,
    /// `rekordbox`, `itunes`) rows bypass analysis entirely so
    /// the genre is irrelevant; we still return it when we have
    /// it so the worker thread has a hint if it ever falls
    /// through to analysis as a backstop.
    ///
    /// Resolution mirrors `resolveLibraryTrackId(for:)` so any
    /// load source that lands a file already known to the library
    /// (Finder drag, library drag, select+Space, Recently Played
    /// pill) gets the genre it deserves. Pre-fix only the
    /// select+Space path matched, because the genre lives on the
    /// `selectedLibraryTrack` snapshot.
    ///
    /// Returns `nil` for: library closed, the file is not in the
    /// library, the row has no genre tag, or we couldn't read it
    /// off the selection snapshot. There is no FFI today that
    /// fetches genre from a track row by id — adding one is the
    /// next step if the auto-and-unlocked fallback path proves to
    /// need it; the user-visible bug all of this guards (lock
    /// being bypassed at load time) is fixed by
    /// `libraryBeatGridForPendingLoad` below regardless.
    private func libraryGenreForPendingLoad(url: URL) -> String? {
        guard libraryModel.libraryIsOpen,
              let trackId = resolveLibraryTrackId(for: url)
        else { return nil }
        if let snap = librarySelection.selectedLibraryTrack, snap.id == trackId {
            return snap.genre
        }
        return nil
    }

    /// Fetch the active row from `track_beatgrids` for the track
    /// that's about to be loaded, if any. Called from `loadTrack`
    /// to feed the
    /// `DubEngine.loadTrack(deckIdx:path:libraryBeatGrid:…)` FFI
    /// so the engine adopts the library's stored
    /// `(bpm, anchor_secs)` instead of running
    /// `dub_bpm::analyze_beat_grid` from scratch — and, crucially,
    /// so the engine honours the user's grid lock on every load
    /// path, not just select+Space.
    ///
    /// **Grid-lock invariant.** Pre-fix this resolver short-
    /// circuited to `nil` whenever the URL didn't match the
    /// current browser selection (Finder drag, library drag from
    /// a non-selected row, any path-shaped variation that defeats
    /// `standardizedFileURL` equality). The engine then ran a
    /// fresh analyser even on locked tracks, surfacing the
    /// analysed BPM in the deck header and visually breaking the
    /// lock contract. The Oppidan dogfood report — 133.0 locked
    /// in the library, 88.67 in the header — was the canonical
    /// case. Resolution now mirrors `resolveLibraryTrackId(for:)`:
    /// the selection-match fast path falls back to
    /// `library.trackIdForPath(path:)` so any load of a file the
    /// library knows about picks up its active grid.
    ///
    /// Returns `nil` in two legitimate cases, both of which fall
    /// back to the engine's own analyser:
    ///
    /// * **Library not open**, or **file unknown to the library**
    ///   (Finder drag of a file that has never been imported).
    /// * **Track in library but no active beat grid yet** (fresh
    ///   import that lazy analysis hasn't reached, or silence
    ///   that the analyser legitimately produced no grid for).
    ///
    /// The lookup is a single SELECT against the partial unique
    /// index on `track_beatgrids(track_id) WHERE is_active = 1`,
    /// well under a millisecond on any size of library, so it's
    /// safe to call on the main actor immediately before the
    /// detached `Task` that runs `loadTrack`.
    private func libraryBeatGridForPendingLoad(url: URL) -> LibraryBeatGrid? {
        guard libraryModel.libraryIsOpen,
              let trackId = resolveLibraryTrackId(for: url)
        else { return nil }
        do {
            return try library.activeBeatGrid(trackId: trackId)
        } catch {
            // A failed read here is non-fatal: the engine will
            // analyse the file itself, and any database problem
            // worth surfacing (lock contention, schema mismatch)
            // will resurface from a hundred other call sites. We
            // log so a dogfooding session can spot a regression,
            // but we do not block the load.
            print("dub: libraryBeatGridForPendingLoad failed for \(trackId): \(error)")
            return nil
        }
    }

    /// Resolve the stored auto-gain (loudness-normalization) linear
    /// multiplier for the track about to be loaded, if the library has
    /// measured its loudness. Fed to
    /// `DubEngine.loadTrack(…, autoGain:)` so the engine applies it
    /// once, atomically with the deck swap (M16).
    ///
    /// Returns `nil` — and the engine then loads at unity — in every
    /// case the gain shouldn't apply:
    ///
    /// * library not open, or the file is unknown to the library
    ///   (a Finder drag of a never-imported track), or
    /// * the track has been imported but not yet analysed, or was
    ///   analysed as silent / too short (no `lufs_i`).
    ///
    /// The "imported but not yet analysed" case is exactly the
    /// store-only contract: a fresh track plays at unity now, the
    /// background `analyzeTrack` writes its LUFS, and the *next* load
    /// picks the value up here. Mirrors `libraryBeatGridForPendingLoad`
    /// — same sub-millisecond indexed lookup, safe on the main actor
    /// right before the detached load task — and is equally non-fatal
    /// on error.
    private func autoGainForPendingLoad(url: URL) -> Float? {
        guard loudnessAutoGainEnabled else { return nil }
        guard libraryModel.libraryIsOpen,
              let trackId = resolveLibraryTrackId(for: url)
        else { return nil }
        do {
            return try library.trackNormalizationGain(trackId: trackId)
        } catch {
            print("dub: autoGainForPendingLoad failed for \(trackId): \(error)")
            return nil
        }
    }

    private func recordLibraryLoadIfApplicable(side: DeckSide, url: URL) {
        let deck: UInt32 = (side == .a) ? 0 : 1
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        guard libraryModel.libraryIsOpen else {
            var cleared = state(for: side)
            cleared.loadedLibraryTrackId = nil
            cleared.historyHint = nil
            cleared.historyHintTrackId = nil
            setState(cleared, for: side)
            return
        }
        guard let trackId = resolveLibraryTrackId(for: url) else {
            // Finder drag / non-library source replaced whatever
            // the session tracker thought was on this deck — tell
            // it so a later handover can't blame the wrong track.
            var cleared = state(for: side)
            cleared.loadedLibraryTrackId = nil
            cleared.historyHint = nil
            cleared.historyHintTrackId = nil
            setState(cleared, for: side)
            try? library.historyDeckUnloaded(deck: deck, timestampMs: nowMs)
            return
        }
        do {
            // Stamp the loaded-now glyph + the mix-history hint.
            // The track id comes from the browser selection when it
            // matches the load URL, or from a reverse path lookup
            // for library drags that bypassed selection.
            var stamped = state(for: side)
            stamped.loadedLibraryTrackId = trackId
            // Recall the pads' hot cues — the DJ's own, or the ranked
            // import's (FFI 88) — best-effort; a read failure just leaves
            // the pads empty this session.
            let from = (try? library.hotCueSource(trackId: trackId)) ?? nil
            stamped.hotCuesFrom = from == "user" ? nil : from
            if let cues = try? library.hotCues(trackId: trackId) {
                var slots: [CueMark?] = Array(repeating: nil, count: DeckState.hotCueCount)
                for cue in cues where cue.cueIndex < UInt32(DeckState.hotCueCount) {
                    slots[Int(cue.cueIndex)] = CueMark(
                        positionSecs: cue.positionSecs, name: cue.name, color: cue.color)
                }
                stamped.hotCues = slots
            }
            // The key is read by id, not off the browser selection.
            // A track can arrive by drag, by double-click, or onto the
            // deck that isn't the selected one, and in every one of
            // those the snapshot below is nil — so the header showed
            // an em-dash for a track the browser row plainly labelled
            // (FFI 69, `DubLibrary.trackKey`). Best-effort: a read
            // failure leaves the dash, which is what it meant before.
            stamped.key = (try? library.trackKey(trackId: trackId)) ?? nil
            stamped.gridFollow = (try? library.gridFollow(trackId: trackId)) ?? nil
            if librarySelection.selectedLibraryTrackId == trackId,
               let snap = librarySelection.selectedLibraryTrack, snap.id == trackId
            {
                stamped.gridLocked = snap.gridLocked
                stamped.gridDriftQuality = snap.gridDriftQuality
            }
            // M11d-history: top played-into target for the deck
            // column's "↝ usually:" hint. Best-effort — a query failure
            // just omits the hint. The id rides along so a click on the
            // hint can reveal the track in the browser. Title · artist,
            // as the library lists them; the column truncates the tail.
            let topInto = (try? library.playedInto(trackId: trackId, limit: 1))?.first
            let label = topInto.map {
                [$0.track.title, $0.track.artist]
                    .compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
            } ?? ""
            if let topInto, !label.isEmpty {
                stamped.historyHint = label
                stamped.historyHintTrackId = topInto.track.id
            } else {
                stamped.historyHint = nil
                stamped.historyHintTrackId = nil
            }
            setState(stamped, for: side)

            // M11d-history: the tracker closes the previous track's
            // play segment (possibly committing a handover
            // transition) and writes the 'load' row.
            try library.historyDeckLoaded(trackId: trackId, deck: deck, timestampMs: nowMs)
        } catch {
            surfaceNotice("Failed to record play history: \(error.localizedDescription)")
        }
        // PRD-BEATS §4.5: lazy analyse fires regardless of whether
        // `recordLoad` succeeded. A transient `play_history` write
        // failure (DB lock, FK in flight while the importer is
        // still committing the row) must not swallow the library
        // analysis the deck-load is asking for — without this
        // separation, the deck would surface its engine-computed
        // BPM in the header but the library row would never get
        // updated because the `ensureTrackAnalyzed` call sits
        // inside the same `do` block as the failing `try`.
        ensureTrackAnalyzed(trackId: trackId)
    }

    /// Resolve a canonical library track id for a deck load URL.
    /// Prefers the current browser selection when its path matches;
    /// falls back to a reverse lookup so library drags still stamp
    /// `loadedLibraryTrackId` and fire lazy analysis.
    private func resolveLibraryTrackId(for url: URL) -> String? {
        let normalized = url.standardizedFileURL
        // The selection already resolved this id's path once, into
        // `browserSelection` (C-27: this used to be a second
        // `trackPath` SELECT for the same click-then-Space). A volume
        // that unmounted in between fails in `loadTrack` first, so the
        // cached URL is as good as a fresh lookup here.
        if let selected = librarySelection.selectedLibraryTrackId,
           let cached = librarySelection.browserSelection,
           cached.standardizedFileURL == normalized
        {
            return selected
        }
        if let id = try? library.trackIdForPath(path: normalized.path), !id.isEmpty {
            return id
        }
        return nil
    }

    private func publishLibraryRowAnalysisUpdate(
        trackId: String,
        outcome: LibraryAnalysisOutcome,
        refreshLoadedDecks: Bool = false
    ) {
        let bpm: Double? =
            (outcome.wroteGrid && outcome.gridAutoIsActive && outcome.bpm > 0)
            ? outcome.bpm : nil
        let key: String? =
            (outcome.wroteKey && !outcome.camelot.isEmpty) ? outcome.camelot : nil
        libraryModel.libraryRowAnalysisUpdate = LibraryRowAnalysisUpdate(
            trackId: trackId,
            bpm: bpm,
            key: key,
            isAnalyzed: true)
        libraryModel.analysisGeneration &+= 1
        if refreshLoadedDecks {
            refreshLoadedDecksAfterLibraryAnalysis(trackId: trackId, outcome: outcome)
        }
    }

    /// When library analysis finishes for a track that is already
    /// loaded on a deck, push the new grid into the engine and
    /// refresh deck chrome without a reload. Only invoked from
    /// explicit batch re-analyze — never from lazy deck-load
    /// analysis, which would race set-the-1 and reset `bar_phase`.
    private func refreshLoadedDecksAfterLibraryAnalysis(
        trackId: String,
        outcome: LibraryAnalysisOutcome
    ) {
        guard isRunning, libraryModel.libraryIsOpen else { return }
        let activeGrid = try? library.activeBeatGrid(trackId: trackId)
        for side in [DeckSide.a, DeckSide.b] {
            var deck = state(for: side)
            guard deck.loadedLibraryTrackId == trackId, deck.hasTrack else { continue }
            if outcome.wroteKey, outcome.keyAutoIsActive, !outcome.camelot.isEmpty {
                deck.key = outcome.camelot
            }
            guard let grid = activeGrid, grid.bpm > 0 else {
                setState(deck, for: side)
                continue
            }
            guard !deck.gridLocked, !grid.gridLocked else {
                setState(deck, for: side)
                continue
            }
            do {
                try engine.installBeatGridWithPhase(
                    deckIdx: side.ffiDeckIdx,
                    bpm: grid.bpm,
                    anchorSecs: grid.anchorSecs,
                    barPhase: grid.barPhase)
            } catch {
                setState(deck, for: side)
                continue
            }
            deck.bpm = grid.bpm
            deck.bpmConfidence = 1.0
            deck.gridDriftQuality = grid.gridDriftQuality
            deck.seekGeneration &+= 1
            setState(deck, for: side)
        }
    }

    /// The deck reads the key once, as the track loads. A track loaded
    /// before its first analysis has none yet, so the header kept its
    /// em-dash while the library row filled in (Daniel, 2026-11-18).
    /// Only the key: the grid stays out of lazy analysis, which would
    /// race set-the-1 (see `refreshLoadedDecksAfterLibraryAnalysis`).
    private func showKeyOnLoadedDecks(trackId: String, outcome: LibraryAnalysisOutcome) {
        guard outcome.wroteKey, outcome.keyAutoIsActive, !outcome.camelot.isEmpty else { return }
        for side in [DeckSide.a, DeckSide.b] {
            var deck = state(for: side)
            guard deck.loadedLibraryTrackId == trackId, deck.hasTrack || deck.isLoading,
                  deck.key == nil
            else { continue }
            deck.key = outcome.camelot
            setState(deck, for: side)
        }
    }

    /// A track analysed before analysis measured loudness never got
    /// one and played at unity gain on every load (31 in Daniel's
    /// library, 2026-11-22). Measure it now, in the background, without
    /// touching the grid: the gain applies from the next load. A track
    /// that is owed nothing costs one indexed read off the main actor.
    private func backfillLoudness(trackId: String) {
        analyzingTrackIds.insert(trackId)
        let library = self.library
        Task.detached(priority: .utility) {
            _ = try? library.backfillTrackLoudness(trackId: trackId)
            await MainActor.run { [weak self] in
                _ = self?.analyzingTrackIds.remove(trackId)
            }
        }
    }

    /// M11c.1 — kick off lazy analysis for `trackId` if it has
    /// not been analyzed yet. Returns immediately; analysis runs
    /// on a background task and bumps `analysisGeneration` when
    /// the row finishes so the LibraryView refreshes its BPM /
    /// dim cue. Safe to call repeatedly: the in-flight set
    /// guarantees one analysis run per track at a time, and the
    /// `is_track_analyzed` predicate skips fast-path once the
    /// track has been processed once.
    func ensureTrackAnalyzed(trackId: String) {
        guard libraryModel.libraryIsOpen else { return }
        guard !analyzingTrackIds.contains(trackId) else { return }
        // Cheap synchronous check on the calling actor — if the
        // track is already analyzed, skip the background task
        // entirely. Avoids spawning a Task for every Space-load
        // on a fully-analyzed library.
        if let analyzed = try? library.isTrackAnalyzed(trackId: trackId), analyzed {
            backfillLoudness(trackId: trackId)
            return
        }
        analyzingTrackIds.insert(trackId)
        libraryModel.analysisInFlightCount &+= 1
        let library = self.library
        // Swift 6 strict-concurrency: capture `[weak self]` on the
        // main-actor hop, not on the outer @Sendable Task body. The
        // detached body only touches `library` (Sendable) and the
        // `trackId` String; it doesn't need `self`. Reaching back
        // to the actor-isolated instance across the actor boundary
        // is done via the inner closure's own weak capture.
        //
        // `.utility`, not `.background`: on Apple silicon
        // `.background` pins the decode + DSP pass to E-cores and
        // throttles its I/O, stretching a multi-second analysis
        // 2–4×. The pass no longer holds the library lock while it
        // computes, but the user is still waiting on its result
        // (BPM badge, next-load auto-gain), so give it E/P
        // scheduling latitude.
        Task.detached(priority: .utility) {
            let result: Result<LibraryAnalysisOutcome, Error>
            do {
                let outcome = try library.analyzeTrack(trackId: trackId)
                result = .success(outcome)
            } catch {
                result = .failure(error)
            }
            await MainActor.run { [weak self] in
                guard let self = self else { return }
                self.analyzingTrackIds.remove(trackId)
                if self.libraryModel.analysisInFlightCount > 0 {
                    self.libraryModel.analysisInFlightCount -= 1
                }
                switch result {
                case .success(let outcome):
                    self.publishLibraryRowAnalysisUpdate(
                        trackId: trackId, outcome: outcome)
                    self.showKeyOnLoadedDecks(trackId: trackId, outcome: outcome)
                case .failure(let err):
                    // A fresh track shouldn't be locked, but a
                    // racing manual lock toggle between the
                    // `isTrackAnalyzed` check and the actual
                    // analyze call could land us here. Silent
                    // skip per PRD-BEATS §13 (no error toast).
                    if case LibraryFfiError.GridLocked = err {
                        return
                    }
                    self.surfaceNotice(
                        "Analysis failed for track: \(err.localizedDescription)")
                }
            }
        }
    }

    /// M11d.7 — toggle grid lock from the library context menu.
    ///
    /// PRD-BEATS §3.5 + §7 gate 8 (defense in depth): when the
    /// flipped track is currently loaded on either deck, mirror
    /// the new lock state into the engine's per-deck `grid_locked`
    /// so the engine's `install_beat_grid_from_taps` /
    /// `relatch_beat_grid_at_downbeat` independently reject the
    /// next call. Without this, a user could toggle the lock from
    /// the library, then tap the BPM column before the next
    /// `loadTrack` runs — the Swift gate would still see the new
    /// lock (it reads `DeckState.gridLocked`, which we update
    /// below), but the Rust engine wouldn't, and a raced tap
    /// would slip past defense in depth.
    func setGridLocked(trackId: String, locked: Bool) async {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.setGridLocked(trackId: trackId, locked: locked)
            libraryModel.analysisGeneration &+= 1
        } catch {
            surfaceError("Grid lock failed: \(error.localizedDescription)")
            return
        }
        for side in [DeckSide.a, DeckSide.b] {
            var deck = state(for: side)
            guard deck.loadedLibraryTrackId == trackId else { continue }
            deck.gridLocked = locked
            setState(deck, for: side)
            if isRunning {
                _ = try? engine.setDeckGridLocked(
                    deckIdx: side.ffiDeckIdx, locked: locked)
            }
        }
    }

    /// Whether the DJ may say, per track, that its grid follows its band
    /// (the following grid is on).
    var followChoiceOffered: Bool { alphaFeaturesEnabled && followingGridEnabled }

    /// Take the DJ's word on whether a track's grid follows its band
    /// (`nil`: leave it to Dub), and lay the grid again on any deck that
    /// has the track loaded. A grid told to stay even gives up its saved
    /// band-followed beats, so the library stops marking it as following.
    @MainActor
    func setGridFollow(trackId: String, follow: Bool?) async {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.setGridFollow(trackId: trackId, follow: follow)
            if follow == false { try library.deleteTempoMap(trackId: trackId) }
            libraryModel.analysisGeneration &+= 1
        } catch {
            surfaceError("Beat grid choice failed: \(error.localizedDescription)")
            return
        }
        for side in [DeckSide.a, DeckSide.b] {
            var deck = state(for: side)
            guard deck.loadedLibraryTrackId == trackId else { continue }
            deck.gridFollow = follow
            setState(deck, for: side)
            guard isRunning else { continue }
            let engine = self.engine
            let deckIdx = side.ffiDeckIdx
            // Following the band takes a second or so.
            Task.detached(priority: .userInitiated) {
                _ = try? engine.setDeckGridFollow(deckIdx: deckIdx, follow: follow)
            }
        }
    }

    func setLoadedDeckGridFollow(side: DeckSide, follow: Bool?) {
        let deck = state(for: side)
        guard deck.hasTrack, let trackId = deck.loadedLibraryTrackId else { return }
        Task { @MainActor in
            await self.setGridFollow(trackId: trackId, follow: follow)
        }
    }

    /// v8 — set the DJ's star rating for a track. `nil` clears it (the
    /// browser falls back to any imported rating). Bumps
    /// a row patch so the open listing repaints its stars in place.
    @MainActor
    func setTrackRating(trackId: String, rating: UInt8?) async {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.setUserRating(trackId: trackId, rating: rating)
            libraryModel.rowAttributePatch = LibraryRowAttributePatch(
                trackId: trackId,
                attribute: .rating(rating.map(Int32.init)),
                token: UUID())
        } catch {
            surfaceError("Set rating failed: \(error.localizedDescription)")
        }
    }

    /// v8 — set a track's colour label (a palette token), or clear it
    /// with `nil`. Publishes a row patch so the tint and swatch repaint
    /// in place — a full `refreshTracks` here cost about a second.
    @MainActor
    func setTrackColor(trackId: String, color: String?) async {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.setTrackColor(trackId: trackId, color: color)
            libraryModel.rowAttributePatch = LibraryRowAttributePatch(
                trackId: trackId, attribute: .color(color), token: UUID())
        } catch {
            surfaceError("Set colour failed: \(error.localizedDescription)")
        }
    }

    /// v8 — refresh the favourite-slot strip from the library. Called on
    /// library open and after every pin / clear.
    @MainActor
    func reloadFavoriteSlots() {
        guard libraryModel.libraryIsOpen else {
            libraryModel.favoriteSlots = []
            return
        }
        libraryModel.favoriteSlots = (try? library.listFavoriteSlots()) ?? []
    }

    /// v8 — pin a Dub crate to favourite `slot` (0–7).
    @MainActor
    func setFavoriteDubCrate(slot: UInt32, crateId: Int64) async {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.setFavoriteDubCrate(slot: slot, crateId: crateId)
            reloadFavoriteSlots()
        } catch {
            surfaceError("Set favourite failed: \(error.localizedDescription)")
        }
    }

    /// v8 — pin an imported node playlist to favourite `slot` (0–7).
    @MainActor
    func setFavoriteImportedCrate(slot: UInt32, importedCrateId: Int64) async {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.setFavoriteImportedCrate(
                slot: slot, importedCrateId: importedCrateId)
            reloadFavoriteSlots()
        } catch {
            surfaceError("Set favourite failed: \(error.localizedDescription)")
        }
    }

    /// v8 — empty favourite `slot`.
    @MainActor
    func clearFavoriteSlot(slot: UInt32) async {
        guard libraryModel.libraryIsOpen else { return }
        do {
            try library.clearFavoriteSlot(slot: slot)
            reloadFavoriteSlots()
        } catch {
            surfaceError("Clear favourite failed: \(error.localizedDescription)")
        }
    }

    /// Wrap a transient `@Published` "in-progress" flag so SwiftUI
    /// is guaranteed at least one render tick where the flag is
    /// observable before `work` runs (and one before the reset).
    ///
    /// Regression class this exists to prevent: a `set + work +
    /// reset` sequence that runs entirely inside one main-actor
    /// turn (no real suspension point in `work`, or a `work`
    /// body that short-circuits) is published as a single batch
    /// by `ObservableObject`. SwiftUI commits all three changes
    /// into one render pass and the indicator never appears —
    /// the user sees nothing happen even though the work
    /// completed. The `analysisBatchTotal` footer-pill bug
    /// (Re-analyze on a track with a lazy analysis in flight
    /// silently skipped, the pill never showing) was an
    /// instance of this; this helper standardises the
    /// mitigation.
    ///
    /// Implementation: a one-frame sleep (≈ 16 ms at 60 Hz)
    /// between `set()` and `work()` releases the main actor
    /// long enough for SwiftUI's runloop pass to commit the
    /// publish. `Task.yield()` alone is not sufficient because
    /// SwiftUI's render queue is driven by the runloop, not the
    /// cooperative task scheduler. The post-`work` reset goes
    /// through `defer` so an exception in `work` still clears
    /// the flag.
    ///
    /// Apply this anywhere you'd otherwise write
    /// `flag = true; defer { flag = false }; work()` for
    /// transient progress flags. Long-running work that itself
    /// awaits a real I/O suspension point (e.g. `Task.detached`)
    /// doesn't need it, but using the helper consistently keeps
    /// the contract documented at the call site.
    @MainActor
    func withVisibleTransientFlag<T>(
        set: @MainActor () -> Void,
        reset: @MainActor () -> Void,
        _ work: @MainActor () async throws -> T
    ) async rethrows -> T {
        set()
        try? await Task.sleep(nanoseconds: 16_000_000)
        defer { reset() }
        return try await work()
    }

    /// M11c.1 — batch-analyze entry point. Drives the LibraryView
    /// right-click context menu's single Analyze / Re-analyze
    /// action (collapsed in round 3; see §4.4). Iterates serially
    /// so each analysis releases the library lock before the next
    /// acquires it (other UI queries can interleave). Updates the
    /// footer progress counters as it goes.
    ///
    /// PRD-BEATS §3.5 + §4.4: lock-is-absolute. Re-analyze is the
    /// only entry point now (the `forceReanalyze` parameter was
    /// removed when the Rust `analyze_track(force: bool)` signature
    /// collapsed in round 3). The batch always runs analysis on
    /// every selected track; the Rust side returns
    /// `LibraryFfiError.GridLocked` for any locked track and we
    /// surface that as a silent skip (per §13: no error toast).
    /// The right-click menu greys out the menu item for locked
    /// tracks so the user never reaches a state where they ask
    /// for re-analyze on a locked grid and get a refusal — this
    /// fallback exists only for batches where a track was locked
    /// concurrently between menu and dispatch.
    func analyzeTracks(_ trackIds: [String]) async {
        guard libraryModel.libraryIsOpen, !trackIds.isEmpty else { return }
        let library = self.library
        await withVisibleTransientFlag(
            set: {
                self.libraryModel.analysisBatchTotal = UInt32(trackIds.count)
                self.libraryModel.analysisBatchCompleted = 0
            },
            reset: {
                self.libraryModel.analysisBatchTotal = 0
                self.libraryModel.analysisBatchCompleted = 0
            }
        ) {
            await self.analyzeTracksBody(trackIds, library: library)
        }
    }

    private func analyzeTracksBody(_ trackIds: [String], library: DubLibrary) async {
        for trackId in trackIds {
            // Coalesce with any concurrent lazy analysis (e.g. one
            // kicked off by `recordLibraryLoadIfApplicable` or the
            // `readDeckState` BPM-resolution catch-up). Before this
            // wait the contains-check used to `continue` immediately
            // after bumping `analysisBatchCompleted` — for a single
            // track that path set `analysisBatchTotal = 1`, bumped
            // completed to 1, and ran the `defer` reset all in one
            // runloop turn, so SwiftUI never got a render tick where
            // `analysisBatchTotal > 0` was true and the footer pill
            // never appeared. Polling here yields between checks so
            // the @Published assignment above gets a chance to
            // propagate; once the lazy run clears the set we
            // re-enter the analyze normally (PRD-BEATS §4.4 treats
            // "Re-analyze" as idempotent — running the analyser
            // again on a fresh result is cheap and matches what the
            // user clicked for). The 10 s cap keeps us from
            // hanging the batch on a wedged background task.
            var waitTicks = 0
            while analyzingTrackIds.contains(trackId), waitTicks < 200 {
                try? await Task.sleep(nanoseconds: 50_000_000)
                waitTicks &+= 1
            }
            if analyzingTrackIds.contains(trackId) {
                libraryModel.analysisBatchCompleted &+= 1
                continue
            }
            analyzingTrackIds.insert(trackId)
            libraryModel.analysisInFlightCount &+= 1
            let result = await Task.detached(priority: .userInitiated) {
                () -> Result<LibraryAnalysisOutcome, Error> in
                do {
                    // The DJ asked for this pass, so its grid replaces an
                    // imported one on an unlocked track (FFI 94).
                    let outcome = try library.reanalyzeTrack(trackId: trackId)
                    return .success(outcome)
                } catch {
                    return .failure(error)
                }
            }.value
            analyzingTrackIds.remove(trackId)
            if libraryModel.analysisInFlightCount > 0 { libraryModel.analysisInFlightCount -= 1 }
            libraryModel.analysisBatchCompleted &+= 1
            switch result {
            case .success(let outcome):
                publishLibraryRowAnalysisUpdate(
                    trackId: trackId, outcome: outcome, refreshLoadedDecks: true)
            case .failure(let err):
                if case LibraryFfiError.GridLocked = err {
                    continue
                }
                surfaceNotice("Analysis failed for track: \(err.localizedDescription)")
            }
        }
    }

    /// `side` names the deck (the mapped "load into A / B" keys); `nil`
    /// is Space's rule, the deck that is not the master. On one deck,
    /// either key loads that deck.
    func loadBrowserSelectionIntoTargetDeck(side: DeckSide? = nil) async {
        guard isRunning else {
            surfaceError("Engine not running.")
            return
        }
        guard let url = librarySelection.browserSelection else {
            surfaceError("Select a file in the browser first.")
            return
        }
        // Single-click in the browser now selects folders too (so
        // the highlight follows keyboard intuition) — but Space
        // shouldn't try to load a folder as audio. Skip with a
        // polite hint instead of letting the FFI return a decode
        // error.
        var isDir: ObjCBool = false
        if FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir),
           isDir.boolValue {
            surfaceError("Selected entry is a folder — double-click it to enter, or pick an audio file inside.")
            return
        }
        let candidate = twoDeckMode ? (side ?? spaceLoadTarget()) : .a
        let target = state(for: candidate)
        if target.isPlaying, !canLoadIntoPlayingDeck() {
            flashLoadError(side: candidate)
            return
        }
        let didLoad = await loadTrack(side: candidate, url: url)
        // Prep-mode Space-load mirrors the drag-to-play idiom
        // (`DeckDropTarget`): auto-start the deck so Space behaves like
        // a drag-and-drop. Performance mode never auto-plays — playback
        // is driven by the control vinyl or an explicit Play press;
        // auto-playing there would engage user-initiated Panic-Play and
        // ignore the timecode (the "load auto-starts internal play and
        // the record does nothing" bug).
        if didLoad, engineMode == .prep || isInternalMixer {
            play(side: candidate)
        }
    }

    /// `true` when a load is allowed to land on a deck that is
    /// currently playing. See `loadTrack(side:url:)` for the policy:
    ///
    /// * **Prep mode** always allows the load — Prep is a single-
    ///   deck rehearsal shell, no audience-cue concern.
    /// * **Single-deck Performance** (no `twoDeckMode`) — pre-
    ///   M11d.5 this enforced the "lift the needle" safety which
    ///   the user-perceived as "Space-load is broken" because the
    ///   auto-play-on-drop made the only deck "playing" within ~50
    ///   ms of the previous load. With only one deck on the
    ///   surface there is no master / cue split, so the safety has
    ///   nothing to protect; treat it like Prep and always allow.
    /// * **Two-deck Performance** — the canonical PRD §5.5 + §6.4
    ///   safety still applies. The user must lift the needle /
    ///   pause first; the 200 ms red flash signals the rejection.
    ///   `allowLoadIntoRunningDeckInPerformance` is the user-level
    ///   opt-out for users who consciously want to relax even this
    ///   case (rehearsing transitions, etc.).
    private func canLoadIntoPlayingDeck() -> Bool {
        // Internal-mixer is a dev sandbox with no audience cue to
        // protect; treat it like Prep and always allow the swap.
        if isInternalMixer { return true }
        switch engineMode {
        case .prep:
            return true
        case .timecode:
            if !twoDeckMode { return true }
            return allowLoadIntoRunningDeckInPerformance
        }
    }

    /// The deck Space-load targets in the current engine config.
    /// See `loadBrowserSelectionIntoTargetDeck` for the rules.
    private func spaceLoadTarget() -> DeckSide {
        guard twoDeckMode else { return .a }
        return Self.spaceTarget(
            aLoaded: deckA.hasTrack, bLoaded: deckB.hasTrack, master: masterDeck ?? stickyMaster)
    }

    /// Space loads into the empty deck (Daniel, 2026-11-17): A when both
    /// are empty, and when both are loaded the deck that is not the
    /// master — the old rule, refused if that deck plays. Pure, so tested.
    nonisolated static func spaceTarget(aLoaded: Bool, bLoaded: Bool, master: DeckSide) -> DeckSide {
        switch (aLoaded, bLoaded) {
        case (false, _): return .a
        case (true, false): return .b
        case (true, true): return master == .a ? .b : .a
        }
    }

    /// Start audible playback on `side`. M11d.5: in Performance /
    /// Timecode mode this also engages Panic Play so the next
    /// `DropoutHoldRate` render block doesn't pause the deck for
    /// lack of a timecode carrier. Pre-fix, calling `play` in
    /// Performance mode appeared to do nothing because the engine
    /// dutifully started the transport then immediately paused it
    /// on the next audio render (no carrier → DropoutHoldRate
    /// pauses the deck per PRD §6.1.2). Engaging Panic here makes
    /// the play button "just work" without a timecode platter
    /// connected, which is the dominant use case during pre-alpha
    /// dogfooding. The user can later disengage Panic to hand
    /// control to a timecode driver once the disengage UI ships
    /// (see `DeckHeaderState.useTimecodeToggle` doc comment).
    func play(side: DeckSide) {
        guard isRunning else { return }
        // M11d.5: Performance mode's PanicPlay path requires a
        // loaded track (engine returns an error otherwise — the
        // platter has nothing to advance). Prep allows playing
        // out an empty deck via `engine.play`, which is fine
        // because that path is a no-op when there's no source
        // attached. Guard here so a stray click on a cold deck
        // doesn't flash a confusing error banner.
        let deck = state(for: side)
        guard deck.hasTrack else { return }
        do {
            // Internal-mixer decks have no timecode carrier, so they
            // drive their own clock exactly like Prep (rate 1.0 + play)
            // rather than engaging Panic Play.
            if engineMode == .prep || isInternalMixer {
                try engine.setDeckRate(deckIdx: side.ffiDeckIdx, rate: 1.0)
                try engine.play(deckIdx: side.ffiDeckIdx)
                var s = state(for: side)
                s.isPlaying = true
                setState(s, for: side)
            } else {
                try engine.panicPlay(deckIdx: side.ffiDeckIdx)
                var s = state(for: side)
                s.isPlaying = true
                s.isPanicPlay = true
                setState(s, for: side)
            }
            lastPlayStart[side] = Date()
            settledPlay[side, default: SettledPlay()].force(true)
            recomputeMaster()
        } catch let error as EngineError {
            surfaceError(describe(error))
        } catch {
            surfaceError("Play failed: \(error.localizedDescription)")
        }
    }

    /// Pause `side`. M11d.5: in Performance mode this also clears
    /// any engaged Panic flag so the deck doesn't surprise the
    /// user by silently re-starting when they later disengage
    /// Panic from the (forthcoming) INT/ABS button. The pair
    /// `play` + `pause` round-trips cleanly: Pause then Play
    /// leaves the deck in the same logical state Play would have
    /// produced from cold.
    func pause(side: DeckSide) {
        guard isRunning else { return }
        let idx = side.ffiDeckIdx
        // Silence first — `try_push` is non-blocking and the audio
        // thread picks this up within one buffer. Keep this ahead of
        // any `@Published` state writes so a main-thread frame busy
        // in Metal draw doesn't defer the command behind UI work.
        do {
            try engine.pause(deckIdx: idx)
        } catch let error as EngineError {
            surfaceError(describe(error))
            return
        } catch {
            surfaceError("Pause failed: \(error.localizedDescription)")
            return
        }
        if engineMode == .timecode, state(for: side).isPanicPlay {
            try? engine.cancelPanicPlay(deckIdx: idx)
        }
        var s = state(for: side)
        s.isPlaying = false
        s.isPanicPlay = false
        setState(s, for: side)
        settledPlay[side, default: SettledPlay()].force(false)
        recomputeMaster()
    }

    /// M10.6a Casual-Play "Restart" (PRD §6.1.3). Seeks the deck to
    /// 0:00 and resumes playback. No-op if the engine isn't running
    /// or the deck has no track loaded. Genuine mirror of
    /// `play(side:)`: the engine-mode switch + per-mode rate-reset /
    /// PanicPlay engagement must be identical, otherwise restart
    /// from a non-unity-rate state (a Prep-mode mouse-scratch leaves
    /// the deck at the last scratch velocity) would resume playback
    /// at that velocity instead of 1.0×. The bug pre-fix: this
    /// function called `engine.play` directly without resetting the
    /// rate; after a scratch, the user heard the track at scratch
    /// velocity from 0:00 instead of normal speed. Mirroring `play`
    /// also keeps Timecode-mode semantics consistent — Casual
    /// Restart in a Timecode session should engage Panic for the
    /// same reason a Casual Play does (the TT is disconnected /
    /// stopped; the deck must drive its own playback).
    func restart(side: DeckSide) {
        guard isRunning else { return }
        let deck = state(for: side)
        guard deck.hasTrack else { return }
        do {
            try engine.seek(deckIdx: side.ffiDeckIdx, positionSecs: 0)
            // Internal-mixer mirrors Prep's own-clock restart (no
            // timecode carrier to defer to).
            if engineMode == .prep || isInternalMixer {
                try engine.setDeckRate(deckIdx: side.ffiDeckIdx, rate: 1.0)
                try engine.play(deckIdx: side.ffiDeckIdx)
                var s = state(for: side)
                s.atEnd = false
                s.isPlaying = true
                setState(s, for: side)
            } else {
                try engine.panicPlay(deckIdx: side.ffiDeckIdx)
                var s = state(for: side)
                s.atEnd = false
                s.isPlaying = true
                s.isPanicPlay = true
                setState(s, for: side)
            }
            lastPlayStart[side] = Date()
            settledPlay[side, default: SettledPlay()].force(true)
            recomputeMaster()
        } catch let error as EngineError {
            surfaceError(describe(error))
        } catch {
            surfaceError("Restart failed: \(error.localizedDescription)")
        }
    }

    /// M10.6a zoomed click-scrub (PRD §6.1). Given a signed offset
    /// in seconds relative to the current playhead, clamp into the
    /// track's `[0, durationSecs]` range and seek the engine there.
    /// `WaveformView` only invokes this when the parent
    /// `PerformanceView` opts in (Prep mode in M10.6a; Timecode-mode
    /// click-scrub is intentionally disabled per the PRD).
    ///
    /// **Reads the engine directly, not the polled `DeckState`.**
    /// `DeckState` no longer carries the playhead (M11d.5 round 5
    /// removed `elapsedSecs` / `remainingSecs` to stop the
    /// per-second republish from invalidating the deck pane); the
    /// jog seek queries `engine.positionSnapshot(deckIdx:)` here at
    /// the moment of the gesture so it gets the freshest playhead
    /// available, extrapolated forward through the audio-publish-
    /// to-now gap. Using the extrapolated snapshot rather than the
    /// raw publish keeps the relative-seek target in the same
    /// clock domain as the visible playhead the user is jogging
    /// against; otherwise a "+1 s" jog from 60 fps eye perception
    /// of "now" would land 10–25 ms shorter than the user intended.
    func scrub(side: DeckSide, relativeSecs: TimeInterval) {
        guard isRunning else { return }
        let deck = state(for: side)
        guard deck.hasTrack, deck.durationSecs > 0 else { return }
        let pos = engine.positionSnapshot(deckIdx: side.ffiDeckIdx)
        let target = max(0, min(pos.durationSecs, pos.elapsedSecs + relativeSecs))
        seekDeck(side: side, absoluteSecs: target)
    }

    // MARK: - Vinyl-style mouse scratch (M10.5s)
    //
    // PRD §1 / §6.1 — the zoomed-waveform drag is a *scratch*
    // gesture: audio plays only while the mouse is moving, and only
    // at the rate the mouse is moving (left = reverse, right /
    // down = forward). Mouse-still ⇒ silence, identical to a record
    // sitting under a stationary stylus. The previous M10.5r
    // implementation was a seek-and-play loop that ran the deck at
    // 1× under the cursor — that violated the "feels like a
    // turntable" expectation and is gone as of M10.5s.
    //
    // Implementation:
    //
    //   1. `scratchBegin(side:)` — capture pre-scratch transport.
    //      In Timecode mode, engage Panic Play so the timecode
    //      driver doesn't fight `setDeckRate` every block. Pin
    //      `is_playing = true` (so the audio thread renders the
    //      deck), `rate = 0` (so the playhead is frozen until the
    //      first move). Spin up a 60 Hz polling timer.
    //   2. `scratchPointerOffset(side:offsetSecs:)` — the view
    //      reports the cursor's running offset (in audio seconds)
    //      from the drag's start point. The timer reads this
    //      between ticks; nothing else.
    //   3. Timer tick — compute `rate = Δoffset / Δrealtime` since
    //      the previous tick and `setDeckRate(rate)`. When the
    //      mouse is held still both deltas collapse to ~0 and the
    //      deck reads the same sample frame block-after-block,
    //      which the platter de-click in the engine smooths to
    //      silence.
    //   4. `scratchEnd(side:)` — stop the timer, cancel Panic Play
    //      (if we engaged it), restore the pre-scratch transport
    //      (rate = 1.0, set_playing to whatever it was before).
    //
    // **Position drift.** We deliberately don't seek during the
    // drag — the engine's own playhead integration accumulates
    // `rate × block_size` per block, so position naturally tracks
    // the cursor. Seeking every tick would fire a 2 ms de-click
    // on every block (`set_position_frames` ramps amplitude to
    // zero and back), turning the scratch into a tremolo. Drift
    // is bounded by the rate-conversion accuracy of
    // `set_deck_rate`'s SR math; in practice it's <10 ms over a
    // multi-second scratch, well below the visual resolution of
    // the waveform.

    /// Per-deck scratch state. `nil` ⇒ no scratch in flight on
    /// that side. Stored as a class so the polling timer's `[weak
    /// self]` closure doesn't need to chase a per-side enum case
    /// on every tick.
    ///
    /// M10.5t rework: the rate is now derived **per-event** in
    /// `scratchPointerOffset(side:offsetSecs:)` from the elapsed
    /// real-time since the previous event, then low-pass filtered
    /// with an exponential moving average. The old 60 Hz polling
    /// timer's aliasing (sampling a high-rate event stream at a
    /// fixed cadence produced periodic rate spikes that read as
    /// audible "jumping" — confirmed in pre-M10.5t dogfood) is
    /// gone. The timer that remains is a low-rate watchdog whose
    /// only job is to ramp the rate to zero when the cursor
    /// stops moving (no `onChanged` event for > stallThresholdSecs)
    /// so a stationary mouse plays silence like a stationary
    /// platter.
    private final class ScratchState {
        let side: DeckSide
        let priorIsPlaying: Bool
        let engagedPanic: Bool
        /// Most recent cursor offset (in audio seconds) reported
        /// by the gesture overlay. Reset to 0 on begin. Used by
        /// the watchdog for stall detection, not by the end path —
        /// scratch end leaves the engine at its naturally coasted
        /// position rather than snapping back to a predicted
        /// cursor offset (avoids the visible release-time jump).
        var lastEventOffsetSecs: Double = 0
        /// Wall-clock time of the most recent `scratchPointerOffset`
        /// call. Used both to compute `Δt` for the per-event rate
        /// and by the watchdog to detect "cursor still".
        var lastEventAt: Date
        /// Smoothed instantaneous rate. Updated by each gesture
        /// event and ramped toward zero by the watchdog timer
        /// when no event fires for a while. Cached so the
        /// watchdog doesn't have to round-trip through the engine
        /// to check what rate is currently in flight.
        var smoothedRate: Double = 0

        init(
            side: DeckSide,
            priorIsPlaying: Bool,
            engagedPanic: Bool,
            startedAt: Date
        ) {
            self.side = side
            self.priorIsPlaying = priorIsPlaying
            self.engagedPanic = engagedPanic
            self.lastEventAt = startedAt
        }
    }

    /// Deck currently receiving a vinyl-style scratch gesture.
    /// Published so `WaveformView` can keep the Metal draw loop
    /// running during scratch even when the deck was paused before
    /// the drag began.
    @Published private(set) var scratchingDeck: DeckSide? = nil

    /// In-flight scratch per deck. Keyed by side so deck A and B
    /// can be scratched independently (rare in practice — the
    /// user has one mouse — but the model doesn't enforce
    /// exclusivity, the view layer does).
    private var scratchStates: [DeckSide: ScratchState] = [:]

    /// Watchdog timer that ramps the rate toward zero on each
    /// deck whose cursor has been still for longer than
    /// `scratchStallThresholdSecs`. Runs only while ≥ 1 scratch
    /// is in flight; lazily torn down by `scratchEnd`.
    private var scratchTimer: Timer?
    /// Watchdog fires at this cadence. Must be << the typical
    /// gesture event rate so we don't fight the per-event rate
    /// path on a steady drag, but fast enough that "cursor held
    /// still after a fast scratch" responds within one perceptual
    /// frame.
    private static let scratchTickIntervalSecs: TimeInterval = 1.0 / 60.0
    /// If no `scratchPointerOffset` event has fired within this
    /// window, the watchdog treats the cursor as "still" and
    /// ramps the deck's rate toward zero. 50 ms is longer than a
    /// smooth drag's inter-arrival time (≈ 8–17 ms at 60–120 Hz)
    /// but tolerates main-thread stalls from Metal redraw without
    /// falsely decaying the rate mid-drag; still short enough that
    /// holding the cursor still after a fast scratch reads as
    /// immediate silence.
    private static let scratchStallThresholdSecs: TimeInterval = 0.050
    /// Smoothing time constant for the **time-invariant** EMA on
    /// the scratch's per-event instantaneous rate (M11d.5 round 6).
    ///
    /// Previously this was a fixed `alpha = 0.35` per-event constant,
    /// which weighted each event equally regardless of how long it
    /// took to arrive. On a 60 Hz cursor stream that gives the
    /// intended ~50 ms smoothing window, but when macOS delivers
    /// gesture events in bursts (multiple `onChanged` within ~1 ms
    /// after the main thread was busy — a normal occurrence under
    /// any Canvas / Metal redraw load) each burst event still landed
    /// 35 % of the new instantaneous rate even though its `dt` was
    /// 1/16 of a normal frame. The result was that `delta / dt`
    /// spiked toward the rate clamp on each burst sample, the EMA
    /// pulled the smoothed rate up by several ×, and the user heard
    /// "scrubbing is accelerating crazy" — sudden audio rate surges
    /// on what felt like a steady physical drag.
    ///
    /// Fix: compute the EMA alpha from `dt` as
    /// `1 − exp(−dt / scratchRateEMATauSecs)`. Each event then
    /// contributes proportional to the slice of time it represents,
    /// so a 1-ms burst event lands ~2 % weight (vs the old 35 %)
    /// while a normal 16.67-ms event lands ~28 % — the same as the
    /// pre-rework feel for steady drags. Bursts get averaged into
    /// the running rate at their fair time weight, not at the
    /// inflated event-count weight.
    ///
    /// `0.030 s` (30 ms) chosen so the smoothing window is ~2 frames
    /// at 60 Hz: short enough to read as direct (a deliberate
    /// direction change is in the output rate within 2 frames),
    /// long enough that random burst patterns average out cleanly.
    private static let scratchRateEMATauSecs: Double = 0.030
    /// Multiplicative decay applied to the smoothed rate on each
    /// watchdog tick when the cursor is still. Picked so the rate
    /// halves in ~3 ticks (≈ 50 ms): fast enough to read as
    /// "let go of the platter" but smooth enough that the engine
    /// doesn't see a discontinuity that the platter de-click
    /// might otherwise punch through to the speakers.
    private static let scratchRateStallDecay: Double = 0.7

    /// Begin a vinyl-style scratch on `side`. Captures the pre-
    /// scratch transport, engages Panic Play (Timecode mode only),
    /// freezes the playhead via `rate = 0` + `playing = true`, and
    /// spins up the rate-from-velocity polling timer.
    ///
    /// Idempotent on a deck that's already scratching — the second
    /// begin is a no-op so the lazy-begin pattern in the gesture
    /// overlay (begin on every `onChanged` until we see one)
    /// doesn't clobber the captured prior state.
    func scratchBegin(side: DeckSide) {
        guard isRunning else { return }
        let deck = state(for: side)
        guard deck.hasTrack else { return }
        if scratchStates[side] != nil { return }

        let prior = deck.isPlaying
        var engagedPanic = false
        if engineMode == .timecode && !deck.isPanicPlay {
            // Decouple from the timecode driver so our setDeckRate
            // sticks. `panic` updates `isPanicPlay` optimistically.
            panic(side: side)
            engagedPanic = true
        }

        do {
            try engine.setDeckRate(deckIdx: side.ffiDeckIdx, rate: 0.0)
        } catch {
            surfaceError("Scratch start failed: \(error.localizedDescription)")
            return
        }

        if !state(for: side).isPlaying {
            do {
                try engine.play(deckIdx: side.ffiDeckIdx)
                var s = state(for: side)
                s.isPlaying = true
                setState(s, for: side)
            } catch {
                surfaceError("Scratch start failed: \(error.localizedDescription)")
            }
        }

        scratchStates[side] = ScratchState(
            side: side,
            priorIsPlaying: prior,
            engagedPanic: engagedPanic,
            startedAt: Date())
        ensureScratchTimerRunning()
        // Publish last — flipping `scratchingDeck` enables the 60 Hz
        // Metal draw loop and can invalidate a large SwiftUI subtree;
        // keep it after the engine commands so the first scrub sample
        // lands before we pay for rendering.
        scratchingDeck = side
    }

    /// Report the mouse cursor's running offset (in audio seconds)
    /// from the scratch's start point. Positive = forward; negative
    /// = reverse. Each call drives an immediate per-event rate
    /// update so the engine never sees a 60 Hz-aliased velocity
    /// (M10.5t — pre-rework this lived in `scratchTick` and produced
    /// audible "jumping" when the event stream and the tick clock
    /// beat against each other).
    func scratchPointerOffset(side: DeckSide, offsetSecs: Double) {
        guard let state = scratchStates[side] else { return }
        let now = Date()
        let dt = now.timeIntervalSince(state.lastEventAt)
        let delta = offsetSecs - state.lastEventOffsetSecs
        state.lastEventOffsetSecs = offsetSecs
        state.lastEventAt = now

        // First event after begin has `delta == 0` (offsetSecs is 0
        // by definition at the drag's start). Skip the rate update
        // — using `dt` here would compute a zero rate based on a
        // potentially long gap since scratchBegin, and using the
        // raw `delta` would compute a meaningless rate from an
        // artificial zero baseline. The next event provides the
        // first real velocity sample.
        guard dt > 0, abs(delta) > 0 else { return }

        // Floor dt so coalesced cursor events (macOS sometimes
        // delivers several gesture events within < 1 ms of each
        // other after a stall) don't divide by an absurdly small
        // number on the way to `instantRate`. The time-invariant
        // EMA below also limits how much such a sample can move
        // the smoothed rate (its `alpha` collapses toward zero as
        // `dt` shrinks), but flooring `dt` here keeps
        // `instantRate` itself from saturating.
        let effectiveDt = max(dt, 0.001)
        let instantRate = delta / effectiveDt
        // Time-invariant exponential moving average. See the
        // `scratchRateEMATauSecs` doc above for why this replaced
        // the previous fixed `alpha = 0.35`. The identity
        // `1 − exp(−dt/τ)` is the standard continuous-time RC-style
        // low-pass discretised at irregular event timestamps; for
        // very small `dt` it linearises to `dt/τ`, which is what
        // forces burst events to land sub-3 % weight on the
        // smoothed rate.
        let alpha = 1.0 - exp(-dt / Self.scratchRateEMATauSecs)
        let smoothed =
            alpha * instantRate + (1.0 - alpha) * state.smoothedRate
        // Clamp to a sane range so a glitched event burst doesn't
        // send the playhead off to lunch. ±8× is the upper bound
        // a turntablist would ever hand-spin a platter at; the
        // engine itself accepts wider but the resampler quality
        // falls off past ~4×.
        let clamped = max(-8.0, min(8.0, smoothed))
        state.smoothedRate = clamped
        try? engine.setDeckRate(
            deckIdx: side.ffiDeckIdx,
            rate: clamped)
    }

    /// End an in-flight scratch on `side`. Stops the watchdog
    /// timer for this deck, sets rate back to 1.0, restores the
    /// pre-scratch play / pause state, and cancels Panic Play if
    /// we engaged it on `scratchBegin`. No-op on a side that
    /// isn't currently scratching.
    ///
    /// **Why no seek-back to the gesture cursor.** A pre-existing
    /// "snap to `scratchStartElapsed + lastEventOffsetSecs`" step
    /// produced a visible left-jump at release: during the
    /// watchdog's stall-decay (`scratchRateStallDecay`, ~0.7 per
    /// 16 ms tick) the engine plays out a brief platter-coast
    /// past where the cursor last logically pointed. That coast
    /// is what the user sees and hears, so the natural release
    /// position is wherever the rate integration landed —
    /// snapping back to the cursor's logical position warped the
    /// playhead backward by exactly the coast displacement. The
    /// drift from EMA lag itself is bounded by `τ × rate` (≈ 30 ms
    /// at unity, imperceptible) so the legacy "drift-compensation"
    /// rationale doesn't justify the visible glitch.
    func scratchEnd(side: DeckSide) {
        // Drop from the watchdog map before restoring transport.
        // `Timer.invalidate()` does not suppress a `scratchTick`
        // already queued on the run loop; an in-flight tick that
        // still holds a `ScratchState` must fail the dictionary
        // identity check in `scratchTick` rather than clobber the
        // unity rate we set below ("pitch dropped after scrub").
        guard let ended = scratchStates.removeValue(forKey: side) else { return }

        scratchingDeck = scratchStates.isEmpty ? nil : scratchStates.keys.first
        if scratchStates.isEmpty {
            scratchTimer?.invalidate()
            scratchTimer = nil
        }

        let idx = side.ffiDeckIdx
        do {
            try engine.setDeckRate(deckIdx: idx, rate: 1.0)
        } catch let error as EngineError {
            surfaceError(describe(error))
        } catch {
            surfaceError("Scratch end failed: \(error.localizedDescription)")
        }

        // Resume transport mirroring `play(side:)` / `restart(side:)`.
        // Pre-fix we always called `engine.play` here; in Timecode
        // mode the next `DropoutHoldRate` block paused the deck for
        // lack of a carrier because `isPanicPlay` stayed false.
        // `scratchBegin` engages Panic only in Timecode mode (so the
        // scratch rate sticks); the resume path must stay decoupled
        // the same way. Do not blanket-cancel that panic before
        // resume — `cancelPanic` belongs only on the paused-at-end
        // branch where we tear down the temporary engagement.
        if ended.priorIsPlaying {
            do {
                switch engineMode {
                case .prep:
                    try engine.play(deckIdx: idx)
                    var s = state(for: side)
                    s.isPlaying = true
                    s.isPanicPlay = false
                    setState(s, for: side)
                case .timecode:
                    try engine.panicPlay(deckIdx: idx)
                    var s = state(for: side)
                    s.isPlaying = true
                    s.isPanicPlay = true
                    setState(s, for: side)
                }
                lastPlayStart[side] = Date()
                settledPlay[side, default: SettledPlay()].force(true)
                recomputeMaster()
            } catch let error as EngineError {
                surfaceError(describe(error))
            } catch {
                surfaceError("Scratch end failed: \(error.localizedDescription)")
            }
        } else {
            if ended.engagedPanic {
                cancelPanic(side: side)
            }
            pause(side: side)
        }
    }

    private func ensureScratchTimerRunning() {
        if scratchTimer != nil { return }
        // Same MainActor contract as `startPolling()`: the timer
        // fires on `RunLoop.main` (see `.common` below) but the
        // closure is `@Sendable`, so `scratchTick()` needs an
        // explicit isolation expression before it touches
        // `scratchStates` or calls `engine.setDeckRate`.
        let timer = Timer.scheduledTimer(
            withTimeInterval: Self.scratchTickIntervalSecs, repeats: true
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.scratchTick()
            }
        }
        // No tolerance — the watchdog catches cursor-still windows
        // and needs predictable cadence to ramp the rate down on
        // a known schedule.
        RunLoop.main.add(timer, forMode: .common)
        scratchTimer = timer
    }

    private func scratchTick() {
        guard !scratchStates.isEmpty else {
            scratchTimer?.invalidate()
            scratchTimer = nil
            return
        }
        let now = Date()
        let sides = Array(scratchStates.keys)
        for side in sides {
            guard let state = scratchStates[side] else { continue }
            let stalledFor = now.timeIntervalSince(state.lastEventAt)
            guard stalledFor > Self.scratchStallThresholdSecs else { continue }
            // Cursor is still — ramp the rate toward zero. The
            // multiplicative decay produces a brief audible
            // run-out (matching how a real platter coasts after
            // the DJ lifts their finger) rather than slamming to
            // a hard zero, which the audio thread's own platter
            // de-click would otherwise need to absorb in one
            // block.
            if state.smoothedRate == 0 { continue }
            var next = state.smoothedRate * Self.scratchRateStallDecay
            if abs(next) < 0.01 { next = 0 }
            // `scratchEnd` removes the map entry before it sends
            // unity rate; a queued tick may still hold `state`.
            // `!= nil` is insufficient if a new scratch re-used
            // the side — require the same object identity.
            guard scratchStates[side] === state else { continue }
            state.smoothedRate = next
            try? engine.setDeckRate(
                deckIdx: side.ffiDeckIdx,
                rate: next)
        }
    }

    /// Shared seek + optimistic UI update. Used by the overview's
    /// click-to-jump (PRD §6.1) and the Casual-Play restart path.
    /// Surfaces engine errors in the status strip rather than
    /// throwing.
    func seekDeck(side: DeckSide, absoluteSecs: TimeInterval) {
        guard isRunning else { return }
        let deck = state(for: side)
        guard deck.hasTrack, deck.durationSecs > 0 else { return }
        let clamped = max(0, min(deck.durationSecs, absoluteSecs))
        do {
            try engine.seek(deckIdx: side.ffiDeckIdx, positionSecs: clamped)
            var s = state(for: side)
            s.atEnd = false
            s.seekGeneration &+= 1
            setState(s, for: side)
        } catch let error as EngineError {
            surfaceError(describe(error))
        } catch {
            surfaceError("Seek failed: \(error.localizedDescription)")
        }
    }

    // MARK: Panic Play (PRD §6.1.2 / M10.6c)

    /// Engage Panic Play on `side`. Engine decouples the deck from
    /// its timecode input and holds the last-known forward velocity
    /// (M10.6b engine logic). UI-side we set `isPanicPlay` optimistically
    /// so the deck header pill / glyph flip without waiting for the
    /// next 30 Hz poll round-trip; the poll then keeps the field
    /// authoritative (in particular, picking up an engine-side
    /// auto-cancel on clean LFSR re-lock).
    ///
    /// No-op if the engine isn't running or the deck has no track —
    /// Panic Play needs audible audio to recover *to*. The deck-header
    /// glyph is gated to the same conditions, so this is mostly a
    /// defence-in-depth check.
    func panic(side: DeckSide) {
        guard isRunning else { return }
        let deck = state(for: side)
        guard deck.hasTrack else { return }
        do {
            try engine.panicPlay(deckIdx: side.ffiDeckIdx)
            var s = state(for: side)
            s.isPanicPlay = true
            s.isPlaying = true
            setState(s, for: side)
            lastPlayStart[side] = Date()
            settledPlay[side, default: SettledPlay()].force(true)
            recomputeMaster()
        } catch let error as EngineError {
            surfaceError(describe(error))
        } catch {
            surfaceError("Panic Play failed: \(error.localizedDescription)")
        }
    }

    /// Cancel Panic Play on `side` — Serato INT→ABS toggle.
    ///
    /// PRD §6.1.2 / M10.6d: the engine clears its panic flag but
    /// *does not* touch deck transport. The next render block lets
    /// the timecode driver re-engage on a healthy carrier (deck
    /// keeps playing) or pause the deck via the existing
    /// `DropoutHoldRate` arm on a silent / broken cartridge. We
    /// mirror that here: clear `isPanicPlay` optimistically but
    /// leave `isPlaying` alone — the 30 Hz poll will read whatever
    /// the engine decides ≤33 ms from now.
    func cancelPanic(side: DeckSide) {
        guard isRunning else { return }
        do {
            try engine.cancelPanicPlay(deckIdx: side.ffiDeckIdx)
            var s = state(for: side)
            s.isPanicPlay = false
            setState(s, for: side)
            recomputeMaster()
        } catch let error as EngineError {
            surfaceError(describe(error))
        } catch {
            surfaceError("Cancel Panic failed: \(error.localizedDescription)")
        }
    }

    /// Timecode-mode primary-button toggle (M10.6d UI redesign).
    /// Mirrors Serato's INT/ABS button: tap once to switch from
    /// platter-driven playback to internal (panic engaged), tap
    /// again to switch back. The deck-header transport button uses
    /// this directly when `engineMode == .timecode` and a track is
    /// loaded; Prep mode still routes through `play` / `pause`.
    func panicToggle(side: DeckSide) {
        if state(for: side).isPanicPlay {
            cancelPanic(side: side)
        } else {
            panic(side: side)
        }
    }

    // MARK: Source control (Internal / Timecode + calibration)

    /// Select Internal playback for a deck (the deck-header switch).
    /// Coming from Timecode this keeps the platter's last pitch; coming
    /// from Thru it lands at unity, paused.
    func setDeckInternal(side: DeckSide) {
        try? engine.setDeckControlMode(deckIdx: side.ffiDeckIdx, mode: .internalPlay)
        disengageEchoIfEngaged(side)
    }

    /// Select Timecode control for a deck (the deck-header switch).
    func setDeckTimecode(side: DeckSide) {
        try? engine.setDeckControlMode(deckIdx: side.ffiDeckIdx, mode: .timecode)
        disengageEchoIfEngaged(side)
    }

    /// Select Thru — pass the live record straight through (the
    /// deck-header switch). The live record becomes the source, so the
    /// loaded file is unloaded (engine + FFI peaks); clear the model's
    /// cached track identity to match so no ghost title/waveform lingers.
    func setDeckThru(side: DeckSide) {
        try? engine.setDeckControlMode(deckIdx: side.ffiDeckIdx, mode: .thru)
        disengageEchoIfEngaged(side)
        var s = state(for: side)
        let hadLibraryTrack = s.loadedLibraryTrackId != nil
        s.clearLoadedTrack()
        setState(s, for: side)
        // M11d-history: the live record replaced the library track;
        // close its play segment in the session tracker.
        if hadLibraryTrack {
            let deck: UInt32 = (side == .a) ? 0 : 1
            let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
            try? library.historyDeckUnloaded(deck: deck, timestampMs: nowMs)
        }
    }

    /// Select DUB FX — the deck becomes the outboard rack on the mixer's
    /// send (the deck-header switch, F-38). Like Thru, the live input is the
    /// source, so the loaded file is unloaded and the model forgets it. The
    /// rack's Expert controls and the trim are pushed so the engine has
    /// what the faces show, and the channel starts with every unit bypassed
    /// (a send with four effects already in it is not a starting point).
    func setDeckDubFx(side: DeckSide) {
        guard dubFxAvailable else { return }
        try? engine.setDeckControlMode(deckIdx: side.ffiDeckIdx, mode: .fx)
        disengageEchoIfEngaged(side)
        var s = state(for: side)
        let hadLibraryTrack = s.loadedLibraryTrackId != nil
        s.clearLoadedTrack()
        s.rackActive = [false, false, false, false]
        // A hold left on from the last time would sustain whatever reaches
        // the tape first.
        s.fxRack.spaceEchoHold = false
        setState(s, for: side)
        if hadLibraryTrack {
            let deck: UInt32 = (side == .a) ? 0 : 1
            let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
            try? library.historyDeckUnloaded(deck: deck, timestampMs: nowMs)
        }
        pushFxRack(side)
        try? engine.setFxInputTrim(deckIdx: side.ffiDeckIdx, db: Float(s.fxTrimDb))
        try? engine.setFxInputMono(deckIdx: side.ffiDeckIdx, mono: s.fxInput == .mic)
    }

    /// The feature was switched off: any FX deck goes back to its internal
    /// clock, the rack bypassed, so nothing keeps processing a send the
    /// switch can no longer show.
    private func leaveDubFxEverywhere() {
        // HOLD is part of the DUB FX set; with the feature off its button
        // is gone, so nothing may be left held behind it.
        for side in [DeckSide.a, DeckSide.b] where state(for: side).echoHeld {
            var s = state(for: side)
            s.echoHeld = false
            setState(s, for: side)
            try? engine.setEchoHold(deckIdx: side.ffiDeckIdx, on: false)
        }
        for side in [DeckSide.a, DeckSide.b] where state(for: side).isDubFx {
            var s = state(for: side)
            s.rackActive = [false, false, false, false]
            setState(s, for: side)
            guard isRunning else { continue }
            for index in 0..<4 {
                if let fx = rackFx(index) {
                    try? engine.setRackFxActive(deckIdx: side.ffiDeckIdx, fx: fx, active: false)
                }
            }
            try? engine.setDeckControlMode(deckIdx: side.ffiDeckIdx, mode: .internalPlay)
        }
    }

    // MARK: - Key Lock (master tempo) — M14 live A/B

    /// Per-deck key-lock engine selection (which stretch engine, or off).
    /// `resampler` (the default) means key lock disabled — matching the engine.
    ///
    /// Kept across launches, per deck (Daniel, 2026-11-29): a DJ who plays
    /// with key lock on plays every set with it on, and one who never
    /// uses it must not find it lit. Persisted under `dub.keyLock.a` /
    /// `dub.keyLock.b`, and pushed into every freshly started engine,
    /// whose decks come up unlocked (`syncKeyLock`).
    @Published var keyLockSelectionA: KeyLockSelection =
        UserDefaults.standard.bool(forKey: keyLockKey(.a)) ? .ours : .resampler
    @Published var keyLockSelectionB: KeyLockSelection =
        UserDefaults.standard.bool(forKey: keyLockKey(.b)) ? .ours : .resampler

    private static func keyLockKey(_ side: DeckSide) -> String {
        side == .a ? "dub.keyLock.a" : "dub.keyLock.b"
    }

    /// Push the kept key-lock choice into a freshly started engine. Called
    /// wherever the sampler and the siren are re-synced for the same reason.
    private func syncKeyLock() {
        for side in [DeckSide.a, .b] {
            setKeyLockSelection(side: side, keyLockSelection(side), keep: false)
        }
    }

    func keyLockSelection(_ side: DeckSide) -> KeyLockSelection {
        side == .a ? keyLockSelectionA : keyLockSelectionB
    }

    /// Switch a deck's key-lock engine live (the A/B control). `resampler`
    /// disables key lock (pitch shifts with rate); `ours` / `rubberBand` enable
    /// it on the chosen backend. The engine crossfades the transition; the
    /// scratch-aware auto-bypass is automatic.
    func setKeyLockSelection(side: DeckSide, _ selection: KeyLockSelection, keep: Bool = true) {
        if side == .a {
            keyLockSelectionA = selection
        } else {
            keyLockSelectionB = selection
        }
        // Kept when the DJ chooses, not when a fresh engine is told what
        // was chosen: a launch must not write a setting nobody touched.
        if keep {
            UserDefaults.standard.set(selection != .resampler, forKey: Self.keyLockKey(side))
        }
        var deck = state(for: side)
        deck.keyLockOn = selection != .resampler
        setState(deck, for: side)
        switch selection {
        case .resampler:
            try? engine.setDeckStretchBackend(deckIdx: side.ffiDeckIdx, backend: .resamplerOnly)
            try? engine.setDeckKeyLock(deckIdx: side.ffiDeckIdx, on: false)
        case .ours:
            try? engine.setDeckStretchBackend(deckIdx: side.ffiDeckIdx, backend: .dubOwn)
            try? engine.setDeckKeyLock(deckIdx: side.ffiDeckIdx, on: true)
        }
    }

    /// The deck header's LOCK button (M14 on the performance surface).
    /// One tap, because a DJ picking a stretch *backend* mid-set is not a
    /// thing — the A/B selector was a bench control. On is `.ours`.
    func toggleKeyLock(side: DeckSide) {
        setKeyLockSelection(
            side: side, keyLockSelection(side) == .resampler ? .ours : .resampler)
    }

    /// The deck's STEADY switch (Alpha): hold a record whose grid follows
    /// its band to the tempo the band keeps for as long as it is on — the length
    /// of a transition — and let the band play as it played otherwise
    /// (Daniel, 2026-11-19). The engine turns it off at a load.
    func toggleSteady(side: DeckSide) {
        var deck = state(for: side)
        let on = deck.steadyState == 0
        // Lit at once; the next telemetry says what the engine made of it.
        deck.steadyState = on ? 1 : 0
        setState(deck, for: side)
        try? engine.setDeckSteady(deckIdx: side.ffiDeckIdx, on: on)
    }

    /// **Testing only** (M14): set the prep deck's playback rate from the pitch
    /// test buttons — `1.0 + percent/100`. With key lock on, tempo moves and
    /// pitch holds; off, both move. Lets us A/B the key-lock engines without a
    /// turntable.
    func setPrepPitch(side: DeckSide, percent: Double) {
        try? engine.setDeckRate(deckIdx: side.ffiDeckIdx, rate: 1.0 + percent / 100.0)
        switch side {
        case .a: deckA.prepPitchPercent = percent
        case .b: deckB.prepPitchPercent = percent
        }
    }

    /// M11d-history — deck-header hint click. Publishes a reveal
    /// request the LibraryView consumes (select + scroll, falling
    /// back to All Tracks when the track isn't in the current
    /// listing). Space then loads the selection via the existing
    /// flow — no separate load path from the header.
    func revealHistoryHint(side: DeckSide) {
        guard let trackId = state(for: side).historyHintTrackId else { return }
        libraryModel.revealTrackRequest = LibraryRevealRequest(trackId: trackId, token: UUID())
    }

    // MARK: Helpers

    /// Single sink for surfaceable user-facing errors. Updates
    /// `lastError` and schedules a `Task` to clear it after
    /// `errorVisibilitySecs`, cancelling any prior pending clear.
    /// Passing `nil` clears immediately.
    func surfaceError(_ message: String?) {
        lastErrorClearTask?.cancel()
        lastErrorClearTask = nil
        lastError = message
        guard let message else { return }
        // Persist it: the toast auto-clears after a few seconds, but the
        // unified log keeps the full text so an audio-start failure (etc.)
        // is recoverable after the fact.
        dubLog.error("\(message, privacy: .public)")
        let task = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: Self.errorVisibilitySecs)
            guard let self else { return }
            if !Task.isCancelled {
                self.lastError = nil
            }
        }
        lastErrorClearTask = task
    }

    /// The quiet channel (U-15): something the DJ may want to know but
    /// nothing they have to act on now — an analysis that failed on a
    /// five-second track, a row whose file has gone, files an import
    /// skipped. It goes to the log and to the library footer's notice
    /// line, never to the banner across the top of the window, which is
    /// reserved for what stops the set: an engine that will not start, a
    /// library that will not open, a load that failed.
    func surfaceNotice(_ message: String) {
        dubLog.notice("\(message, privacy: .public)")
        libraryModel.lastNotice = message
        libraryNoticeClearTask?.cancel()
        let task = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: Self.noticeVisibilitySecs)
            guard let self, !Task.isCancelled else { return }
            self.libraryModel.lastNotice = nil
        }
        libraryNoticeClearTask = task
    }

    private var libraryNoticeClearTask: Task<Void, Never>?
    private static let noticeVisibilitySecs: UInt64 = 8_000_000_000

    /// A red hit on the strip plus the reason, per PRD §5.5. The hit is
    /// brief; the words stay long enough to read — at 200 ms the DJ saw
    /// a red blink and nothing else (rig, 2026-09-25), and every refusal
    /// said "deck is playing" whatever the reason was.
    private func flashLoadError(
        side: DeckSide, message: String = "DECK IS PLAYING — LIFT THE NEEDLE"
    ) {
        var s = state(for: side)
        s.errorFlashUntil = Date().addingTimeInterval(Self.loadFlashSecs)
        s.errorFlashMessage = message
        setState(s, for: side)
    }

    static let loadFlashSecs: TimeInterval = 3

    /// The strip's short form of `loadRefusal`, for the flash.
    nonisolated static func loadRefusalBadge(ripPhase: RipUiPhase) -> String {
        switch ripPhase {
        case .capture: return "RECORDING — PRESS STOP FIRST"
        case .review, .failed: return "FINISH OR DISCARD THE RECORDING FIRST"
        case .encoding: return "IMPORTING THE RECORDING — WAIT"
        case .done, .none: return "PRESS DONE TO LEAVE THE RECORDING"
        }
    }

    private func state(for side: DeckSide) -> DeckState {
        switch side {
        case .a: return deckA
        case .b: return deckB
        }
    }

    private func setState(_ next: DeckState, for side: DeckSide) {
        switch side {
        case .a: deckA = next
        case .b: deckB = next
        }
        updateMatchReference()
    }

    /// The Matching smart crate follows the track playing now: the
    /// master deck's when it plays, else whichever deck plays. When
    /// nothing plays the last reference stays, so the crate doesn't
    /// empty while the DJ cues the next record. Cheap, and assigned only
    /// on change — this runs on every deck update.
    private func updateMatchReference() {
        let side: DeckSide?
        if let m = masterDeck, state(for: m).isPlaying {
            side = m
        } else if deckA.isPlaying {
            side = .a
        } else if deckB.isPlaying {
            side = .b
        } else {
            side = nil
        }
        guard let side else { return }
        let deck = state(for: side)
        guard let id = deck.loadedLibraryTrackId, let bpm = deck.bpm, bpm > 0,
              let key = CamelotKey(deck.key)
        else { return }
        let other = state(for: side == .a ? .b : .a).loadedLibraryTrackId
        let current = libraryModel.matchReference
        let followPitch = libraryModel.matchWindow.followPitch
        var tempo = bpm
        // A lift or a dropout has no pitch for a moment: keep the
        // pitched tempo the crate already has for this track.
        if followPitch, deck.pitchPercent == nil, let current, current.trackId == id, current.pitched {
            return
        }
        if followPitch, let pitch = deck.pitchPercent {
            tempo = bpm * (1 + pitch / 100)
            // The platter wobbles: hold the tempo until it moves half a
            // BPM, or the crate would rescan the library every poll.
            if let current, current.trackId == id, current.pitched, abs(current.bpm - tempo) < 0.5 {
                tempo = current.bpm
            }
        }
        let reference = MatchReference(
            trackId: id, title: deck.trackTitle, artist: deck.trackArtist,
            bpm: (tempo * 10).rounded() / 10, pitched: followPitch && deck.pitchPercent != nil, key: key,
            onDecks: Set([id, other].compactMap { $0 }))
        if libraryModel.matchReference != reference {
            libraryModel.matchReference = reference
        }
    }

    private func formatChip(for url: URL, info: TrackInfo) -> String {
        let ext = url.pathExtension.uppercased()
        let sr = String(format: "%.1f kHz", Double(info.sampleRate) / 1000.0)
        let ch = info.channels == 1 ? "mono" : "stereo"
        return "\(ext) · \(sr) · \(ch)"
    }

    // MARK: Channel parsing

    private enum ParseResult {
        case success([UInt32])
        case failure(String)
    }

    private func parseChannels(_ text: String, side: String) -> ParseResult {
        let parts = text.split(separator: ",").map {
            $0.trimmingCharacters(in: .whitespaces)
        }
        guard parts.count == 2 else {
            return .failure(
                "Deck \(side) channels need exactly two values, e.g. '1,2' or '3,4'.")
        }
        var out: [UInt32] = []
        for p in parts {
            guard let v = UInt32(p), v >= 1 else {
                return .failure(
                    "Deck \(side): '\(p)' is not a 1-based channel number.")
            }
            out.append(v)
        }
        return .success(out)
    }

    /// ⇧ / ⌥ on the BPM tap key: ½ or 2× the track's tempo, as the BPM
    /// menu does. Not on THRU, whose tempo comes from the taps, nor on a
    /// rip's side; `scaleLoadedDeckBpm` refuses a locked grid.
    func scaleBpmFromKey(_ side: DeckSide, multiplier: Double) {
        guard ripPhase == .none, state(for: side).controlMode != 2 else { return }
        scaleLoadedDeckBpm(side: side, multiplier: multiplier)
    }

    /// M11d.6 — which deck the manual beatgrid nudge controls
    /// (arrow-key shortcuts + on-screen ◀ ▶ + − buttons) target.
    /// Prefer the active master
    /// deck, otherwise fall back to the sticky master (deck A by
    /// default). Always returns a side — callers don't have to
    /// branch on `nil` — but `nudgeBeatGrid*` early-out when the
    /// deck holds no track.
    var focusedDeckForGridNudge: DeckSide {
        masterDeck ?? stickyMaster
    }

    /// Hot cue gesture on the focused deck's pad `index` (0–3):
    /// * `clear` → remove the cue.
    /// * slot SET → jump to it (`engine.seek`), the recall.
    /// * slot EMPTY → drop a marker at the current playhead, the set.
    ///
    /// The playhead from `positionSnapshot` is already the audible
    /// position (the engine pairs it with CoreAudio's output
    /// timestamp), so no latency correction is needed here. Persists
    /// to `track_cues` (`source = 'user'`) so cues survive reload.
    /// Instant Doubles (M17, PRD §7.3). `⌘→` puts deck A's track on
    /// deck B, `⌘←` the reverse, both at the source deck's playhead.
    ///
    /// Silent when the source deck is empty: this is a performance
    /// shortcut, and a mis-keyed `⌘←` mid-set should do nothing rather
    /// than throw a banner across the window.
    func instantDouble(toDeckB: Bool) {
        guard isRunning else { return }
        // A double onto a deck is a load, and a recording owns deck A.
        if let refusal = Self.loadRefusal(ripPhase: ripPhase, ripOwned: false) {
            surfaceError(refusal)
            return
        }
        let from: DeckSide = toDeckB ? .a : .b
        let to: DeckSide = toDeckB ? .b : .a
        let source = state(for: from)
        guard source.hasTrack else { return }

        do {
            try engine.instantDouble(fromDeck: from.ffiDeckIdx, toDeck: to.ffiDeckIdx)
        } catch {
            surfaceError("Instant double failed: \(error.localizedDescription)")
            return
        }

        var destination = state(for: to)
        destination.adoptLoadedTrack(from: source)
        // The playhead jumped; paused decks redraw on demand.
        destination.seekGeneration &+= 1
        setState(destination, for: to)
    }

    /// Fire a sampler slot (M17, PRD §7.1) onto the rack's output — the
    /// master deck by default, so the horn lands on the channel the
    /// crowd is hearing, or the deck(s) the DJ pinned the rack to. The
    /// output is resolved here, at the press, and the take keeps it; a
    /// master switch mid-horn does not hop the sound across the mixer.
    ///
    /// Mouse-driven today: the sampler's keys were reserved and never
    /// live, and were dropped rather than extended to eight — they come
    /// back with map mode. A MIDI note or a key is just another caller
    /// of this.
    func triggerSampler(_ index: Int) {
        guard isRunning, sampleBank.slot(index) != nil else { return }
        if let fault = sampleFaults[index] {
            surfaceNotice("Sampler pad \(index + 1): \(fault.sentence)")
            return
        }
        let output: SamplerOutput
        switch samplerOutputState.decks {
        case [.a]: output = .deckA
        case [.b]: output = .deckB
        default: output = .both
        }
        do {
            try engine.samplerTrigger(slot: UInt64(index), output: output)
        } catch {
            surfaceError("Sampler \(index + 1): \(error.localizedDescription)")
        }
    }

    /// Stop a sounding slot early, ramping out.
    func stopSampler(_ index: Int) {
        guard isRunning else { return }
        try? engine.samplerStop(slot: UInt64(index))
    }

    /// Push the sampler to the engine (M17 §7.1).
    ///
    /// The engine owns the decoded, rate-converted buffers, so they do
    /// not survive an engine restart — this runs on every start as well
    /// as on every edit. `changedFrom` limits the work to slots that
    /// actually moved: `sampler_load` decodes, resamples and measures
    /// a file, so re-binding all eight because one changed would be
    /// absurd. The level is the engine's to set: it measures the clip's
    /// loudness at load and applies the same auto-gain a track gets.
    func syncSampler(changedFrom previous: SampleBank? = nil) {
        guard isRunning else { return }
        let engine = self.engine
        let bank = sampleBank

        for index in 0..<SampleBank.count {
            let url = bank.slot(index)
            guard previous == nil || url != previous?.slot(index) else { continue }
            let ffiSlot = UInt64(index)
            guard let url else {
                sampleFaults[index] = nil
                sampleWaves[index] = nil
                try? engine.samplerClear(slot: ffiSlot)
                continue
            }
            // A file moved or deleted since it was put on the pad. Not
            // something that stops the set, so not the red banner — and
            // not again on every reconnect (rig, 2026-11-11: it greeted
            // every launch and every SL 3 plug-in). The pad itself says
            // MISSING from here on.
            guard FileManager.default.fileExists(atPath: url.path) else {
                try? engine.samplerClear(slot: ffiSlot)
                sampleWaves[index] = nil
                let fault = SampleFault.missing(url.lastPathComponent)
                if sampleFaults[index] != fault {
                    sampleFaults[index] = fault
                    surfaceNotice("Sampler pad \(index + 1): \(fault.sentence)")
                }
                continue
            }
            sampleFaults[index] = nil
            // Decode + resample + measure, so off the main queue. The
            // gain it reports is applied engine-side; the waveform
            // draws the file as decoded (see the deck pane's note on
            // display gain), so nothing here keeps it.
            Task.detached(priority: .userInitiated) {
                do {
                    _ = try engine.samplerLoad(slot: ffiSlot, path: url.path)
                    let wave = engine.samplerWaveform(slot: ffiSlot, bars: UInt32(Self.sampleWaveBars))
                    await MainActor.run { self.sampleWaves[index] = wave }
                } catch {
                    let fault = SampleFault.unreadable(url.lastPathComponent)
                    let detail = error.localizedDescription
                    dubLog.error("Sampler \(index + 1): \(detail, privacy: .public)")
                    await MainActor.run {
                        // Only if the slot still holds this file — a drop
                        // during the decode is the newer truth.
                        guard self.sampleBank.slot(index) == url else { return }
                        self.sampleFaults[index] = fault
                        self.surfaceNotice("Sampler pad \(index + 1): \(fault.sentence)")
                    }
                }
            }
        }
    }

    /// Each loaded sample's shape, for its pad: `sampleWaveBars`
    /// amplitudes in `0...1`, read from the engine once the sample is
    /// in. Absent for an empty pad or one still loading.
    @Published private(set) var sampleWaves: [Int: [Float]] = [:]
    static let sampleWaveBars = 30

    // MARK: Quick Scratch (PRD §7.2)

    /// Quick Scratch pad `pad` pressed on `side`: one gesture, three
    /// outcomes. Nothing engaged → put the pad's sample on the deck and
    /// park the tune — and if the tune was on air with the other deck
    /// idle, double it onto the other deck first, where it keeps
    /// playing out of the other mixer channel. This pad already on →
    /// release, the tune comes back (doubled back in sync, in time from
    /// the ghost, or to the frame if it was paused — the engine and the
    /// FFI decide from the decks' own state). Another pad on → swap the
    /// sample; the park stays.
    ///
    /// The audio side is one command; this side parks the deck's
    /// metadata — title, cues, grid — the same way Instant Doubles
    /// carries it, mirrors it onto the other deck when the tune went
    /// there, and restores it on release.
    func toggleQuickScratch(_ side: DeckSide, pad: Int) {
        // Quick Scratch parks the deck's tune and puts a sample on it —
        // a load, and a recording owns deck A. The shelf is hidden
        // while recording, but a mapped key is not.
        if let refusal = Self.loadRefusal(ripPhase: ripPhase, ripOwned: false) {
            surfaceError(refusal)
            return
        }
        stallTimed("toggleQuickScratch") { toggleQuickScratchTimed(side, pad: pad) }
    }

    private func toggleQuickScratchTimed(_ side: DeckSide, pad: Int) {
        guard isRunning, let slot = sampleBank.quickScratchSlot(pad: pad) else { return }
        var deck = state(for: side)
        if let current = deck.quickScratch, current.pad == pad {
            releaseQuickScratch(side)
            return
        }
        // A pad with no sample behind it would park the tune for silence.
        if let fault = sampleFaults[slot] {
            surfaceNotice("Quick Scratch \(pad + 1): \(fault.sentence)")
            return
        }
        // The sample is a new thing on the deck, as a loaded track is:
        // an echo-out left on would hold it at 100 % wet — silent.
        disengageEchoIfEngaged(side)
        deck = state(for: side)
        let parkedTitle: String?
        if let current = deck.quickScratch {
            parkedTitle = current.parkedTitle
        } else {
            parkedTitle = deck.hasTrack ? (deck.trackTitle ?? deck.displayName) : nil
        }
        let doubledTo: DeckSide?
        do {
            doubledTo = try stallTimed("quickScratchEngage (FFI)") {
                try engine.quickScratchEngage(deckIdx: side.ffiDeckIdx, slot: UInt64(slot))
                    .map { $0 == 0 ? DeckSide.a : .b }
            }
        } catch {
            surfaceError("Quick Scratch \(pad + 1): \(error.localizedDescription)")
            return
        }
        if let other = doubledTo {
            // The tune is on the other deck now: same track, same cues
            // and grid, at the same playhead — what `instantDouble` does.
            // What the host showed is parked, to come back at release.
            // An echo-out on the host would mute the tune it just took.
            disengageEchoIfEngaged(other)
            var destination = state(for: other)
            doubleHostParked[other] = destination
            destination.adoptLoadedTrack(from: deck)
            destination.quickScratch = nil
            destination.seekGeneration &+= 1
            setState(destination, for: other)
            quickScratchParked[other] = nil
        }
        if deck.quickScratch == nil {
            quickScratchParked[side] = deck
        }
        quickScratchEngagedAt[side] = Date()
        var sample = DeckState()
        sample.hasTrack = true
        sample.displayName = sampleBank.label(slot)
        sample.trackTitle = sample.displayName
        sample.sourceURL = sampleBank.slot(slot)
        sample.formatChip = "SAMPLE"
        deck.adoptLoadedTrack(from: sample)
        deck.quickScratch = QuickScratchState(
            pad: pad, slot: slot, parkedTitle: parkedTitle,
            doubledTo: doubledTo ?? deck.quickScratch?.doubledTo)
        deck.atEnd = false
        deck.seekGeneration &+= 1
        setState(deck, for: side)
    }

    /// The file parked behind a quick scratch on `side`, if any.
    func quickScratchParkedSourceURL(_ side: DeckSide) -> URL? {
        quickScratchParked[side]?.sourceURL
    }

    /// The tune comes back. No-op when nothing is engaged.
    func releaseQuickScratch(_ side: DeckSide) {
        guard isRunning, state(for: side).quickScratch != nil else { return }
        let doubledBackFrom: DeckSide?
        do {
            doubledBackFrom = try engine.quickScratchRelease(deckIdx: side.ffiDeckIdx)
                .map { $0 == 0 ? DeckSide.a : .b }
        } catch {
            surfaceError("Quick Scratch release: \(error.localizedDescription)")
            return
        }
        var deck = state(for: side)
        let parked = quickScratchParked.removeValue(forKey: side)
        if let other = doubledBackFrom {
            // Back from the other deck, which has been playing the tune
            // — its cues and grid may have moved on; take its copy. The
            // host then reverts to what it showed before.
            deck.adoptLoadedTrack(from: state(for: other))
            var host = state(for: other)
            host.adoptLoadedTrack(from: doubleHostParked.removeValue(forKey: other) ?? DeckState())
            host.seekGeneration &+= 1
            setState(host, for: other)
        } else {
            doubleHostParked[side == .a ? .b : .a] = nil
            if let parked {
                deck.adoptLoadedTrack(from: parked)
            } else {
                deck.adoptLoadedTrack(from: DeckState())
            }
        }
        deck.quickScratch = nil
        deck.quickScratchParkedSecs = 0
        deck.atEnd = false
        deck.seekGeneration &+= 1
        setState(deck, for: side)
    }

    func handleHotCue(_ side: DeckSide, index: Int, clear: Bool) {
        guard isRunning, index >= 0, index < DeckState.hotCueCount else { return }
        var deck = state(for: side)
        guard deck.hasTrack else { return }

        if clear {
            guard deck.hotCues[index] != nil else { return }
            deck.hotCues[index] = nil
            deck.hotCuesFrom = nil
            deck.seekGeneration &+= 1
            setState(deck, for: side)
            persistHotCue(deck: deck, index: index, position: nil)
            return
        }

        if let position = deck.hotCues[index]?.positionSecs {
            do {
                try engine.seek(deckIdx: side.ffiDeckIdx, positionSecs: position)
            } catch {
                surfaceError("Cue recall failed: \(error.localizedDescription)")
                return
            }
            // Paused decks redraw on-demand; bump so the playhead /
            // waveform jumps to the cue without waiting for Play.
            deck = state(for: side)
            deck.atEnd = false
            deck.seekGeneration &+= 1
            setState(deck, for: side)
        } else {
            var position = engine.positionSnapshot(deckIdx: side.ffiDeckIdx).elapsedSecs
            guard position.isFinite, position >= 0 else { return }
            // Snap the marker to the nearest beat when the setting is on
            // (default) — tap roughly on the beat, land clean.
            if cueSnapToGridEnabled {
                position = snappedToGrid(position, side: side)
            }
            deck.hotCues[index] = CueMark(positionSecs: position)
            deck.hotCuesFrom = nil
            deck.seekGeneration &+= 1
            setState(deck, for: side)
            persistHotCue(deck: deck, index: index, position: position)
        }
    }

    /// Press-and-hold preview from a hot cue on a **paused** deck.
    ///
    /// The CDJ / Serato gesture: hold the pad and the track plays from
    /// the mark, release and it stops and returns there. It is how you
    /// audition a cue you just set without committing the deck to
    /// playing — which is most of what setting cues *is*.
    ///
    /// Only for a paused deck. On a running deck a hot cue jumps and
    /// keeps playing (`handleHotCue`), because stopping a playing record
    /// on mouse-up would be a way to kill a set.
    ///
    /// Returns `true` when a preview actually started, so the caller
    /// knows whether to expect a matching `endHotCuePreview`.
    @discardableResult
    func beginHotCuePreview(_ side: DeckSide, index: Int) -> Bool {
        guard isRunning, index >= 0, index < DeckState.hotCueCount else { return false }
        var deck = state(for: side)
        guard deck.hasTrack, !deck.isPlaying,
              let position = deck.hotCues[index]?.positionSecs
        else { return false }

        do {
            try engine.seek(deckIdx: side.ffiDeckIdx, positionSecs: position)
        } catch {
            surfaceError("Cue preview failed: \(error.localizedDescription)")
            return false
        }
        deck = state(for: side)
        deck.atEnd = false
        deck.seekGeneration &+= 1
        deck.hotCuePreviewFrom = position
        setState(deck, for: side)
        play(side: side)
        return true
    }

    /// End a preview: stop, and return the playhead to the mark it
    /// started from.
    ///
    /// Returning to the mark is the point — a preview that leaves the
    /// playhead wherever the finger came off has moved the thing you
    /// were auditioning.
    func endHotCuePreview(_ side: DeckSide) {
        var deck = state(for: side)
        guard let origin = deck.hotCuePreviewFrom else { return }
        pause(side: side)
        try? engine.seek(deckIdx: side.ffiDeckIdx, positionSecs: origin)
        deck = state(for: side)
        deck.hotCuePreviewFrom = nil
        deck.atEnd = false
        deck.seekGeneration &+= 1
        setState(deck, for: side)
    }

    /// Snap `secs` to the nearest beat line of the deck's grid. Returns
    /// `secs` unchanged when the deck has no analysable grid, so a cue
    /// on an ungridded track still lands where the playhead was.
    private func snappedToGrid(_ secs: Double, side: DeckSide) -> Double {
        let beats = engine.beatGrid(deckIdx: side.ffiDeckIdx).beats
        guard let nearest = beats.min(by: { abs($0 - secs) < abs($1 - secs) }) else {
            return secs
        }
        return nearest
    }

    /// Put `url` in sampler slot `index`, replacing whatever was there.
    /// Slots are positional — see `SampleBank`.
    func setSampleSlot(_ index: Int, url: URL) {
        sampleBank.load(url, into: index)
    }

    /// Empty a sampler slot.
    func clearSampleSlot(_ index: Int) {
        sampleBank.unload(index)
    }

    /// Name a sampler slot on its pads; blank goes back to the filename.
    /// A deck holding it through Quick Scratch shows the new name too.
    func renameSampleSlot(_ index: Int, to name: String?) {
        sampleBank.rename(index, to: name)
        for side in [DeckSide.a, .b] {
            var deck = state(for: side)
            guard deck.quickScratch?.slot == index else { continue }
            deck.displayName = sampleBank.label(index)
            deck.trackTitle = deck.displayName
            setState(deck, for: side)
        }
    }

    /// Name and/or colour an existing cue on `side`.
    ///
    /// Prep work: the DJ sets a mark by ear, then labels it so the bank
    /// reads as `INTRO` / `FIRST VERSE` rather than `1` / `2`. Writes
    /// through the FFI's separate label call, which leaves the position
    /// alone — see `Library::set_hot_cue_label`.
    func setHotCueLabel(_ side: DeckSide, index: Int, name: String?, color: String?) {
        guard index >= 0, index < DeckState.hotCueCount else { return }
        var deck = state(for: side)
        guard var mark = deck.hotCues[index] else { return }
        mark.name = name
        mark.color = color
        deck.hotCues[index] = mark
        deck.hotCuesFrom = nil
        setState(deck, for: side)

        guard libraryModel.libraryIsOpen, let trackId = deck.loadedLibraryTrackId else { return }
        let library = self.library
        let cueIndex = UInt32(index)
        Task.detached(priority: .background) {
            try? library.setHotCueLabel(
                trackId: trackId, cueIndex: cueIndex, name: name, color: color)
        }
    }

    /// Best-effort persistence of one hot cue slot (set when
    /// `position != nil`, else delete). The in-memory cue already
    /// works this session regardless of the DB write.
    private func persistHotCue(deck: DeckState, index: Int, position: Double?) {
        guard libraryModel.libraryIsOpen, let trackId = deck.loadedLibraryTrackId else { return }
        let library = self.library
        let cueIndex = UInt32(index)
        Task.detached(priority: .background) {
            do {
                if let position {
                    try library.setHotCue(
                        trackId: trackId, cueIndex: cueIndex, positionSecs: position)
                } else {
                    try library.deleteHotCue(trackId: trackId, cueIndex: cueIndex)
                }
            } catch {
                // Cue still works in-memory this session; a failed
                // write just means it won't recall after reload.
            }
        }
    }

    /// Engage a grid-snapped reverse loop of `bars` bars on the
    /// focused deck (PRD §3.1 prep). The engine snaps the loop to the
    /// bars just heard and jumps the playhead back in; we light the
    /// matching length pad immediately and let the 30 Hz poll mirror
    /// the engine's authoritative loop state into the deck.
    /// Engage a reverse loop of `beats` beats.
    ///
    /// Beats, not bars. The engine has always taken beats; the bars
    /// wrapper above it multiplied by the grid's meter and rounded to a
    /// whole number, which made every sub-beat size unreachable — and
    /// sub-beat sizes are ordinary auto-loop values. FFI 68 takes the
    /// fraction straight through.
    func handleLoopBeats(_ side: DeckSide, beats: Double) {
        guard isRunning, beats > 0 else { return }
        let deck = state(for: side)
        guard deck.hasTrack else { return }
        do {
            try engine.setReverseLoop(deckIdx: side.ffiDeckIdx, lengthBeats: beats)
        } catch {
            surfaceError("Loop failed: \(error.localizedDescription)")
            return
        }
        var next = state(for: side)
        next.activeLoopBeats = beats
        next.loopActive = true
        next.seekGeneration &+= 1
        setState(next, for: side)
    }

    func handleLoop(_ side: DeckSide, bars: Double) {
        guard isRunning else { return }
        var deck = state(for: side)
        guard deck.hasTrack else { return }
        // Loop length in beats = bars × beats-per-bar from the deck's
        // grid (4 when the grid hasn't reported a meter yet). The
        // engine no-ops if the track has no analysable grid.
        let beatsPerBar = max(1, Int(engine.beatGrid(deckIdx: side.ffiDeckIdx).beatsPerBar))
        let lengthBeats = max(1, Int((bars * Double(beatsPerBar)).rounded()))
        do {
            try engine.setReverseLoop(
                deckIdx: side.ffiDeckIdx, lengthBeats: Double(lengthBeats))
        } catch {
            surfaceError("Loop failed: \(error.localizedDescription)")
            return
        }
        deck.activeLoopBars = bars
        deck.seekGeneration &+= 1
        setState(deck, for: side)
    }

    /// Arm the manual Loop In point at the playhead.
    ///
    /// Manual in/out is the escape hatch from the beat-length grab: it
    /// is the only way to loop a passage on a track the analyser could
    /// not grid, or one whose grid disagrees with the bar the DJ wants.
    /// It snaps to the grid under the same preference hot cues use, so
    /// a track *with* a grid still lands clean.
    func setLoopIn(_ side: DeckSide) {
        guard isRunning else { return }
        var deck = state(for: side)
        guard deck.hasTrack else { return }
        var position = engine.positionSnapshot(deckIdx: side.ffiDeckIdx).elapsedSecs
        guard position.isFinite, position >= 0 else { return }
        if cueSnapToGridEnabled {
            position = snappedToGrid(position, side: side)
        }
        deck.pendingLoopInSecs = position
        setState(deck, for: side)
    }

    /// Close the manual loop at the playhead and engage it.
    ///
    /// The playhead becomes the region's exclusive end, so the engine
    /// wraps it straight back to the IN point — the loop starts
    /// repeating on the press, as the beat-length grab does. A no-op
    /// unless an IN point is armed and the region has length.
    func setLoopOut(_ side: DeckSide) {
        guard isRunning else { return }
        var deck = state(for: side)
        guard let inSecs = deck.pendingLoopInSecs else { return }
        var outSecs = engine.positionSnapshot(deckIdx: side.ffiDeckIdx).elapsedSecs
        guard outSecs.isFinite else { return }
        if cueSnapToGridEnabled {
            outSecs = snappedToGrid(outSecs, side: side)
        }
        // Snapping can collapse a short region onto one beat line. Keep
        // the IN armed rather than dropping it, so the DJ can simply
        // press OUT again a beat later.
        guard outSecs > inSecs else { return }
        do {
            try engine.setManualLoop(
                deckIdx: side.ffiDeckIdx, inSecs: inSecs, outSecs: outSecs)
        } catch {
            surfaceError("Loop failed: \(error.localizedDescription)")
            return
        }
        deck.pendingLoopInSecs = nil
        // A manual region is not one of the preset lengths, so no
        // length pad lights; `loopActive` from the poll is what tells
        // the UI a loop is running.
        deck.activeLoopBars = nil
        deck.seekGeneration &+= 1
        setState(deck, for: side)
    }

    /// Halve or double the running loop, **keeping its start**.
    ///
    /// Not the same operation as picking a length. `set_reverse_loop`
    /// re-anchors from the playhead, so re-firing at half the length
    /// would move the loop; the DJ pressing ÷2 wants the first half of
    /// what is already looping, not a new loop somewhere else. So this
    /// reads the live region and re-issues it as a manual in/out with
    /// the same in-point.
    ///
    /// Clamped to the same 1/8…16-beat range the buttons offer, and a
    /// no-op when nothing is looping — there is nothing to halve.
    /// A loop-length key: that length, or out of the loop when it is the
    /// running one — what a press on the button does.
    func loopSizeFromKey(_ side: DeckSide, index: Int) {
        guard LoopEngine.sizes.indices.contains(index) else { return }
        let beats = LoopEngine.sizes[index]
        let deck = state(for: side)
        if deck.loopActive, let active = deck.activeLoopBeats, abs(active - beats) < 1e-9 {
            exitLoop(side)
        } else {
            handleLoopBeats(side, beats: beats)
        }
    }

    func scaleLoop(_ side: DeckSide, double: Bool) {
        guard isRunning else { return }
        var deck = state(for: side)
        guard deck.hasTrack, deck.loopActive else { return }

        let inSecs = deck.loopInSecs
        let length = deck.loopOutSecs - inSecs
        guard length > 0, inSecs.isFinite else { return }

        if let beats = deck.activeLoopBeats {
            let next = double ? beats * 2 : beats / 2
            guard next >= 0.125 - 1e-9, next <= 16 + 1e-9 else { return }
            deck.activeLoopBeats = next
        }
        let scaled = double ? length * 2 : length / 2
        do {
            try engine.setManualLoop(
                deckIdx: side.ffiDeckIdx, inSecs: inSecs, outSecs: inSecs + scaled)
        } catch {
            surfaceError("Loop resize failed: \(error.localizedDescription)")
            return
        }
        deck.seekGeneration &+= 1
        setState(deck, for: side)
    }

    /// Disengage the loop on the focused deck; playback continues
    /// forward from the current position.
    func exitLoop(_ side: DeckSide) {
        guard isRunning else { return }
        var deck = state(for: side)
        guard deck.activeLoopBars != nil || deck.activeLoopBeats != nil
            || deck.loopActive || deck.pendingLoopInSecs != nil
        else { return }
        try? engine.clearLoop(deckIdx: side.ffiDeckIdx)
        deck.activeLoopBars = nil
        deck.activeLoopBeats = nil
        deck.loopActive = false
        // ✕ also disarms a half-set manual loop, so the pad is one
        // "never mind" rather than two different ones.
        deck.pendingLoopInSecs = nil
        deck.seekGeneration &+= 1
        setState(deck, for: side)
    }

    /// M15 echo-out (PRD §6.3): engage the tap-and-hold dub echo on `side`
    /// at `divisionBeats` beats. The engine captures the last N beats of the
    /// deck's output and recirculates them with feedback decay — on an
    /// internal deck the dry mutes while the echo carries (the deck slips
    /// forward underneath); on a Thru deck it layers over the live record.
    ///
    /// The echo length is tempo-locked, so we pass the deck's *effective*
    /// BPM (analysed tempo scaled by the current pitch). No-op until a BPM is
    /// known — the pad glow follows the engine's `echoState`, so a no-op
    /// engage simply never lights.
    /// M15 echo-out (PRD §6.3): tap-toggle the 100 %-wet dub echo on `side` at
    /// `divisionBeats`. Tapping the off (or a different) division engages it —
    /// the engine mutes the deck's dry and repeats the last N beats with a
    /// feedback decay while the deck slips forward underneath. Tapping the lit
    /// division turns it off and the dry returns at the (slipped) position.
    func toggleEcho(_ side: DeckSide, divisionBeats: Double) {
        guard isRunning, echoOutEnabled else { return }
        var deck = state(for: side)
        let engaging = deck.echoDivision != divisionBeats
        // Paint first, then do the engine work — the same optimistic
        // order the track load uses. `engageEcho` crosses the FFI to
        // build and arm the echo, and the button was waiting on that
        // before it lit: the audio changed at the press and the pad a
        // visible moment later, which reads as an unresponsive control
        // even though nothing was actually late.
        deck.echoDivision = engaging ? divisionBeats : nil
        deck.echoHeld = false
        setState(deck, for: side)
        if engaging {
            engageEcho(side, divisionBeats: divisionBeats)
        } else {
            releaseEcho(side)
        }
    }

    /// Toggle the single 1-beat echo-out on `side` (the one ECHO OUT button).
    func toggleEchoOut(_ side: DeckSide) {
        toggleEcho(side, divisionBeats: 1.0)
    }

    /// HOLD on `side`'s echo-out — a toggle, only while the echo is on:
    /// throw the last phrase, hold it while the needle is lifted and the
    /// next record goes down, then let it go (HOLD again) or cut it (OUT).
    func toggleEchoHold(_ side: DeckSide) {
        guard isRunning, dubFxAvailable else { return }
        var deck = state(for: side)
        guard deck.echoDivision != nil else { return }
        deck.echoHeld.toggle()
        let on = deck.echoHeld
        setState(deck, for: side)
        try? engine.setEchoHold(deckIdx: side.ffiDeckIdx, on: on)
    }

    /// Drop an engaged echo on `side` — called when the deck's context changes
    /// (a new track loads, the source mode is switched) so a muted deck (100 %
    /// wet) never strands the operator in silence (M15). No-op if not engaged.
    func disengageEchoIfEngaged(_ side: DeckSide) {
        var deck = state(for: side)
        guard deck.echoDivision != nil else { return }
        releaseEcho(side)
        deck.echoDivision = nil
        deck.echoHeld = false
        setState(deck, for: side)
    }

    /// Drop any engaged echo on both decks — called when the echo-out feature
    /// is switched off in Preferences so a muted deck never gets stuck.
    private func disengageAllEcho() {
        disengageEchoIfEngaged(.a)
        disengageEchoIfEngaged(.b)
    }

    func engageEcho(_ side: DeckSide, divisionBeats: Double) {
        guard isRunning else { return }
        // Tempo-lock to the deck's analysed BPM when known; otherwise fall
        // back to a neutral 120 so the echo still fires (the division is then
        // in absolute time rather than beat-locked) — better than a silent
        // no-op on an un-analysed track. A THRU record's tempo is the
        // deck's live one — tracked, or tapped on the deck — and failing
        // that the Space Echo's TAP; both are at the platter's real speed
        // already.
        //
        // With the other deck the master and playing, the echo keeps
        // *its* time: echoing the old tune out under the one just
        // dropped in, the repeats have to land on the new tune's beat
        // (Daniel, 2026-11-19).
        let (effectiveBpm, _) = echoLead(side)
        guard effectiveBpm > 0 else { return }
        try? engine.engageEchoOut(
            deckIdx: side.ffiDeckIdx,
            divisionBeats: divisionBeats,
            bpm: effectiveBpm,
            feedback: 0.6,    // PRD §6.3 default feedback (60 %)
            lpfHz: 8000)      // PRD §6.3 default feedback low-pass (8 kHz)
        // The repeats keep the time they were thrown at. They used to
        // follow the master's grid once in, gliding faster or slower onto
        // its beat (2026-11-22); Daniel, 2026-11-28, before a set on the
        // big system: "the echo out follow the grid needs to go". The
        // engine holds the delay when told nothing to follow.
    }

    /// The tempo an echo-out on `side` keeps, and the deck it takes it
    /// from: the other deck while that is the master and playing, else its
    /// own deck.
    private func echoLead(_ side: DeckSide) -> (bpm: Double, deck: DeckSide) {
        let other: DeckSide = side == .a ? .b : .a
        let otherLeads = masterDeck == other && state(for: other).isPlaying
        let bpm = Self.echoOutTempo(
            own: tempoAsHeard(side),
            master: otherLeads ? tempoAsHeard(other) : nil,
            tapped: dubFxDeck.flatMap { state(for: $0).fxRack.spaceEchoTapBpm })
        return (bpm, otherLeads ? other : side)
    }

    /// A deck's tempo as the room hears it: a track's tempo where the
    /// playhead is, at the platter's pitch, or a THRU record's live one.
    /// `nil` with neither.
    private func tempoAsHeard(_ side: DeckSide) -> Double? {
        let deck = state(for: side)
        if !deck.isThru, let bpm = deck.playingBpm, bpm > 0 {
            return bpm * (1.0 + (livePitchPercent(side) ?? 0) / 100.0)
        }
        return deck.thruReadout?.tempo
    }

    /// The tempo an echo-out keeps: the master deck's when that is the
    /// other deck (`master`), else the deck's own, else the tempo tapped
    /// on the Space Echo, else 120.
    nonisolated static func echoOutTempo(own: Double?, master: Double?, tapped: Double?) -> Double {
        for tempo in [master, own, tapped] {
            if let tempo, tempo > 0 { return tempo }
        }
        return 120
    }

    /// Release a held echo-out on `side`; the captured-loop tail decays
    /// naturally to silence and the deck's dry signal returns.
    func releaseEcho(_ side: DeckSide) {
        guard isRunning else { return }
        try? engine.releaseEchoOut(deckIdx: side.ffiDeckIdx)
    }

    // MARK: - M16 dub siren (Simple mode, PRD §6.3)

    /// Names of the siren's keys, in key order: the held tones, then the
    /// snare and the laser. Fetched once from the engine bank; the index drives both
    /// the keys and `pressSiren`.
    let sirenPresetLabels: [String] = sirenPresetNames()

    /// The siren keys that are down and the decks each one sounds on, noted
    /// at the press: re-pinning the box mid-hold must not leave a siren
    /// sounding on the deck it was pinned to before.
    private var sirenKeysDown: [Int: [DeckSide]] = [:]

    /// The platter's pitch right now, for a tempo that has to be exact
    /// at the moment of a press. The model does not carry it (see
    /// `readDeckState`).
    func livePitchPercent(_ side: DeckSide) -> Double? {
        guard state(for: side).isPlaying else { return nil }
        return engine.deckTelemetry(deckIdx: side.ffiDeckIdx).pitchPercent
    }

    /// Sound siren key `index` on `side`. The siren is a generator, so it
    /// sounds with or without a track and is unaffected by echo-out.
    private func fireSirenPreset(_ side: DeckSide, index: Int) {
        let bpm = sirenBeatBpm(side, pitch: livePitchPercent(side) ?? 0)
        try? engine.fireSirenPreset(
            deckIdx: side.ffiDeckIdx,
            presetId: UInt32(index),
            syncBeats: bpm > 0 ? 1.0 : 0.0,
            bpm: bpm)
    }

    /// The tempo the siren's echo keeps to on `side`: a THRU deck's is the
    /// record's as heard (tracked, tapped or scaled) and already at the speed
    /// it plays; a track's is its grid BPM at the platter's pitch. 0 — the
    /// DUB knob's own time — with neither, or with the preference off.
    private func sirenBeatBpm(_ side: DeckSide, pitch: Double) -> Double {
        guard sirenDelaySync else { return 0 }
        let deck = state(for: side)
        if let thru = deck.thruReadout?.tempo, thru > 0 { return thru }
        guard let base = deck.playingBpm, base > 0 else { return 0 }
        return base * (1.0 + pitch / 100.0)
    }

    /// The echo's length in beats, for the box's readout; 0 when it is the
    /// DUB knob's own time.
    var sirenEchoBeats: Double {
        guard isRunning, sirenEnabled, sirenDub > 0 else { return 0 }
        let side = sirenOutputState.primary
        return Double(DubCore.sirenEchoBeats(
            delayMs: sirenDubMacroControls(macroValue: Float(sirenDub)).delayMs,
            bpm: sirenBeatBpm(side, pitch: state(for: side).tempoPitchPercent ?? 0)))
    }

    /// Siren key `index` went down, on the rack's output — the master deck
    /// by default, or the deck(s) the DJ pinned it to. The keyboard and the
    /// box's own keys both come through here so the pill is never a lie
    /// about where a key lands. A tone sounds until `letGoSiren`.
    func pressSiren(index: Int) {
        guard isRunning, sirenEnabled, sirenPresetLabels.indices.contains(index) else { return }
        lastSirenShot = index
        let decks = sirenOutputState.decks
        sirenKeysDown[index] = decks
        for side in decks {
            fireSirenPreset(side, index: index)
        }
    }

    /// Siren key `index` came up: its tone stops and the echo carries it, the
    /// laser stops firing. A snare plays through.
    func letGoSiren(index: Int) {
        guard let decks = sirenKeysDown.removeValue(forKey: index), isRunning else { return }
        for side in decks {
            try? engine.letGoSiren(deckIdx: side.ffiDeckIdx, presetId: UInt32(index))
        }
    }

    /// Let go of every siren key: Dub lost the keyboard, and the key-up that
    /// would have stopped the siren goes to another app.
    func letGoAllSirens() {
        for index in Array(sirenKeysDown.keys) { letGoSiren(index: index) }
    }

    /// The box's DUB knob: one value, both decks — see `sirenDub`.
    func setSirenDubOnRack(_ value: Double) {
        sirenDub = min(max(value, 0), 1)
        for side in [DeckSide.a, .b] {
            setSirenDub(side, sirenDub)
        }
    }

    /// Push the persisted DUB knob, level and snare into a freshly started
    /// engine, whose sirens come up dry, at full level and playing Fat.
    /// Called wherever the sampler is re-synced for the same reason.
    private func syncSiren() {
        syncSirenSnare()
        for side in [DeckSide.a, .b] {
            setSirenDub(side, sirenDub)
        }
    }

    private func syncSirenSnare() {
        guard isRunning, let index = sirenSnareLabels.firstIndex(of: sirenSnare) else { return }
        try? engine.setSirenSnare(snareId: UInt32(index))
    }

    /// Pick the snare in Preferences and hear it: the sheet has the keyboard,
    /// so the key itself is out of reach. Only into silence — never a hit into
    /// the room over a playing deck or a real record.
    func chooseSirenSnare(_ name: String) {
        sirenSnare = name
        let decks = sirenOutputState.decks
        guard isRunning, sirenEnabled,
            decks.allSatisfy({ !state(for: $0).isPlaying && !state(for: $0).isThru }),
            let key = sirenPresetLabels.firstIndex(of: "Snare")
        else { return }
        lastSirenShot = key
        for side in decks { fireSirenPreset(side, index: key) }
    }

    /// Stop any sounding siren on `side` (oscillator fades out, tail rings on).
    func releaseSiren(_ side: DeckSide) {
        guard isRunning else { return }
        try? engine.releaseSiren(deckIdx: side.ffiDeckIdx)
    }

    private func disengageAllSiren() {
        sirenKeysDown.removeAll()
        guard isRunning else { return }
        try? engine.releaseSiren(deckIdx: DeckSide.a.ffiDeckIdx)
        try? engine.releaseSiren(deckIdx: DeckSide.b.ffiDeckIdx)
    }

    /// Set the siren's Advanced "dub" super-knob (0..1) on `side` — drives the
    /// onboard PT2399 echo (Speed/Delay/Feedback/Mix) on one knob. 0 = dry.
    func setSirenDub(_ side: DeckSide, _ value: Double) {
        guard isRunning, sirenEnabled else { return }
        var deck = state(for: side)
        deck.sirenDubMacro = value
        setState(deck, for: side)
        try? engine.setSirenDubMacro(
            deckIdx: side.ffiDeckIdx,
            macroValue: Float(value),
            volume: Float(deck.sirenVolume * sirenOutputState.sirenLevel))
    }

    // ── Expert siren controls ───────────────────────────────────────────────

    /// Toggle the EXPERT control section on `side`.
    func toggleSirenExpert(_ side: DeckSide) {
        var deck = state(for: side)
        deck.sirenExpertShown.toggle()
        setState(deck, for: side)
    }

    /// Push the full echo + level state to the engine (one `set_siren_controls`).
    /// `echoCut` is momentary (true while the ECHO CUT button is held).
    func pushSirenControls(_ side: DeckSide, echoCut: Bool = false) {
        guard isRunning, sirenEnabled else { return }
        let d = state(for: side)
        try? engine.setSirenControls(
            deckIdx: side.ffiDeckIdx,
            speed: Float(d.sirenSpeed),
            delayMs: Float(d.sirenDelayMs),
            feedback: Float(d.sirenFeedback),
            mix: Float(d.sirenMix),
            volume: Float(d.sirenVolume * sirenOutputState.sirenLevel),
            filter: Float(d.sirenFilter),
            echoCut: echoCut)
    }

    /// Push the DS01E voice controls (PITCH / RATE / TRIGGER) to the engine.
    func pushSirenVoice(_ side: DeckSide) {
        guard isRunning, sirenEnabled else { return }
        let d = state(for: side)
        let factors: [Float] = [0.5, 1.0, 2.0]
        let factor = factors[min(max(d.sirenPitchIndex, 0), factors.count - 1)]
        try? engine.setSirenVoice(
            deckIdx: side.ffiDeckIdx,
            pitchFactor: factor,
            rateHz: Float(d.sirenRate),
            continuous: d.sirenContinuous)
    }

    /// Echo TIME (delay ms).
    func setSirenDelay(_ side: DeckSide, _ v: Double) {
        var d = state(for: side); d.sirenDelayMs = v; setState(d, for: side)
        pushSirenControls(side)
    }
    /// Echo FEEDBACK.
    func setSirenFeedback(_ side: DeckSide, _ v: Double) {
        var d = state(for: side); d.sirenFeedback = v; setState(d, for: side)
        pushSirenControls(side)
    }
    /// Echo mix (ECHO VOLUME); 0 = echo off.
    func setSirenMix(_ side: DeckSide, _ v: Double) {
        var d = state(for: side); d.sirenMix = v; setState(d, for: side)
        pushSirenControls(side)
    }
    /// Echo FILTER (0 dark-LP · 0.5 open · 1 thin-HP).
    func setSirenFilter(_ side: DeckSide, _ v: Double) {
        var d = state(for: side); d.sirenFilter = v; setState(d, for: side)
        pushSirenControls(side)
    }
    /// Siren output VOLUME.
    func setSirenVolume(_ side: DeckSide, _ v: Double) {
        var d = state(for: side); d.sirenVolume = v; setState(d, for: side)
        pushSirenControls(side)
    }
    /// GS1 SPEED (chip clock).
    func setSirenSpeed(_ side: DeckSide, _ v: Double) {
        var d = state(for: side); d.sirenSpeed = v; setState(d, for: side)
        pushSirenControls(side)
    }
    /// ECHO CUT — momentary; `true` on press, `false` on release.
    func setSirenEchoCut(_ side: DeckSide, _ cut: Bool) {
        pushSirenControls(side, echoCut: cut)
    }
    /// DS01E PITCH selector (0 low · 1 mid · 2 high).
    func setSirenPitch(_ side: DeckSide, _ index: Int) {
        var d = state(for: side); d.sirenPitchIndex = index; setState(d, for: side)
        pushSirenVoice(side)
    }
    /// DS01E RATE (LFO Hz; 0 = MODE default).
    func setSirenRate(_ side: DeckSide, _ v: Double) {
        var d = state(for: side); d.sirenRate = v; setState(d, for: side)
        pushSirenVoice(side)
    }
    /// DS01E TRIGGER continuous (latched sustain).
    func setSirenContinuous(_ side: DeckSide, _ on: Bool) {
        var d = state(for: side); d.sirenContinuous = on; setState(d, for: side)
        pushSirenVoice(side)
    }

    /// Map a rack slot index (0..3) to the generated FFI `RackFx`. Order is
    /// load-bearing — it must match the engine's `FxSlot` / `RackFx`.
    private func rackFx(_ index: Int) -> RackFx? {
        switch index {
        case 0: return .spring
        case 1: return .spaceEcho
        case 2: return .bigKnob
        case 3: return .phaser
        default: return nil
        }
    }

    /// Toggle vintage-FX rack slot `index` on `side` (engage / bypass). Applies
    /// the slot's current macro so engaging picks up where the knob sits.
    func toggleRackFx(_ side: DeckSide, _ index: Int) {
        guard isRunning, rackFxEnabled, let fx = rackFx(index) else { return }
        var deck = state(for: side)
        guard index < deck.rackActive.count else { return }
        let newActive = !deck.rackActive[index]
        deck.rackActive[index] = newActive
        setState(deck, for: side)
        try? engine.setRackFx(
            deckIdx: side.ffiDeckIdx,
            fx: fx,
            active: newActive,
            macroValue: Float(deck.rackMacro[index]))
    }

    /// Set rack slot `index`'s macro (super-knob, 0..1) on `side`. The engine
    /// applies the macro whether or not the slot is engaged, so the knob is
    /// "armed" before you toggle it on.
    func setRackMacro(_ side: DeckSide, _ index: Int, _ value: Double) {
        guard isRunning, let fx = rackFx(index) else { return }
        var deck = state(for: side)
        guard index < deck.rackMacro.count else { return }
        deck.rackMacro[index] = value
        setState(deck, for: side)
        try? engine.setRackFx(
            deckIdx: side.ffiDeckIdx,
            fx: fx,
            active: deck.rackActive[index],
            macroValue: Float(value))
    }

    // MARK: DUB FX channel — the Expert rack (F-38)

    /// The IN/OUT toggle on a unit's face: engage or bypass slot `index`
    /// without touching its controls (`set_rack_fx` would re-apply the macro).
    func toggleFxRackSlot(_ side: DeckSide, _ index: Int) {
        guard isRunning, let fx = rackFx(index) else { return }
        var deck = state(for: side)
        guard index < deck.rackActive.count else { return }
        deck.rackActive[index].toggle()
        let active = deck.rackActive[index]
        setState(deck, for: side)
        try? engine.setRackFxActive(deckIdx: side.ffiDeckIdx, fx: fx, active: active)
    }

    /// Set the channel's Expert controls in one go — the faces hand back a
    /// whole `FxRackControls` with the one knob changed.
    func setFxRack(_ side: DeckSide, _ controls: FxRackControls) {
        var deck = state(for: side)
        deck.fxRack = controls
        setState(deck, for: side)
        pushFxRack(side)
    }

    /// HOLD on the Space Echo — a toggle: the tape keeps what it has and
    /// sustains through a record swap.
    func toggleFxSpaceEchoHold(_ side: DeckSide) {
        var c = state(for: side).fxRack
        c.spaceEchoHold.toggle()
        setFxRack(side, c)
    }

    /// TAP on the Space Echo: the music's tempo for SYNC when the deck
    /// playing it has none — a real record in THRU. Tapping turns SYNC on.
    func tapFxEcho(_ side: DeckSide) {
        let now = ProcessInfo.processInfo.systemUptime
        fxEchoTaps.append(now)
        fxEchoTaps.removeAll { now - $0 > 8 }
        var c = state(for: side).fxRack
        c.spaceEchoSync = true
        if let bpm = FxRackControls.tappedBpm(fxEchoTaps) {
            c.spaceEchoTapBpm = bpm
        }
        setFxRack(side, c)
        syncFxEcho(exact: true)
    }

    /// TAP's presses, seconds of uptime. Not state anything draws.
    private var fxEchoTaps: [TimeInterval] = []

    /// The tempo SYNC follows: the music deck's — a THRU record's live
    /// tempo (tracked, or tapped on the deck), or a track's analysed tempo
    /// at the platter's pitch — else the tempo tapped on the unit.
    private func fxEchoTempo(fxSide: DeckSide) -> FxEchoTempo? {
        let music: DeckSide = fxSide == .a ? .b : .a
        let deck = state(for: music)
        if let thru = deck.thruReadout?.tempo {
            return FxEchoTempo(source: .deck(music), bpm: thru)
        }
        if deck.hasTrack, !deck.isThru, let base = deck.playingBpm, base > 0 {
            let live = base * (1 + (livePitchPercent(music) ?? 0) / 100)
            return FxEchoTempo(source: .deck(music), bpm: live)
        }
        return state(for: fxSide).fxRack.spaceEchoTapBpm.map { FxEchoTempo(source: .tap, bpm: $0) }
    }

    /// SYNC, on every poll. The repeat follows the platter's pitch, so it
    /// moves while the DJ rides the fader — but the state, which rebuilds
    /// the rack, only changes past `FxRackControls.syncMovesRepeat`'s
    /// threshold. `exact` for the DJ's own act, which lands as tapped.
    private func syncFxEcho(exact: Bool = false) {
        guard let side = dubFxDeck else { return }
        var deck = state(for: side)
        guard deck.fxRack.spaceEchoSync, let tempo = fxEchoTempo(fxSide: side),
              let ms = FxRackControls.syncedRepeatMs(
                bpm: tempo.bpm, division: deck.fxRack.spaceEchoDivision)
        else {
            if deck.fxEchoTempo != nil {
                deck.fxEchoTempo = nil
                setState(deck, for: side)
            }
            return
        }
        guard FxRackControls.syncMovesRepeat(
            fromMs: deck.fxRack.spaceEchoRepeatMs, toMs: ms,
            sourceChanged: deck.fxEchoTempo?.source != tempo.source, exact: exact)
        else { return }
        deck.fxRack.spaceEchoRepeatMs = ms
        deck.fxEchoTempo = tempo
        setState(deck, for: side)
        pushSpaceEcho(side)
    }

    /// KICK — Tubby's thunder into the spring tank. Momentary.
    func kickFxSpring(_ side: DeckSide) {
        guard isRunning else { return }
        try? engine.kickRackSpring(deckIdx: side.ffiDeckIdx)
    }

    /// The channel's TRIM knob, in dB.
    func setFxInputTrim(_ side: DeckSide, db: Double) {
        var deck = state(for: side)
        deck.fxTrimDb = db
        setState(deck, for: side)
        guard isRunning else { return }
        try? engine.setFxInputTrim(deckIdx: side.ffiDeckIdx, db: Float(db))
    }

    /// The INPUT rocker: SEND passes the pair as it comes; MIC sums it to
    /// both channels so a mic on one side of the pair is not hard left
    /// (F-38 stage 3).
    func setFxInput(_ side: DeckSide, _ kind: FxInputKind) {
        var deck = state(for: side)
        deck.fxInput = kind
        setState(deck, for: side)
        guard isRunning else { return }
        try? engine.setFxInputMono(deckIdx: side.ffiDeckIdx, mono: kind == .mic)
    }

    /// Push every unit's Expert controls to the engine.
    private func pushFxRack(_ side: DeckSide) {
        guard isRunning else { return }
        let c = state(for: side).fxRack
        let idx = side.ffiDeckIdx
        try? engine.setRackBigKnob(deckIdx: idx, step: UInt8(c.bigKnobStep), q: Float(c.bigKnobQ))
        try? engine.setRackPhaser(
            deckIdx: idx, rateHz: Float(c.phaserRateHz), depth: Float(c.phaserDepth),
            feedback: Float(c.phaserFeedback), mix: Float(c.phaserMix))
        pushSpaceEcho(side)
        try? engine.setRackSpring(
            deckIdx: idx, decay: Float(c.springDecay), tone: Float(c.springTone),
            wet: Float(c.springWet))
        try? engine.setSpaceEchoHold(deckIdx: idx, on: c.spaceEchoHold)
    }

    private func pushSpaceEcho(_ side: DeckSide) {
        guard isRunning else { return }
        let c = state(for: side).fxRack
        try? engine.setRackSpaceEcho(
            deckIdx: side.ffiDeckIdx, mode: c.spaceEchoMode, repeatMs: Float(c.spaceEchoRepeatMs),
            intensity: Float(c.spaceEchoIntensity), echoVolume: Float(c.spaceEchoVolume),
            reverb: Float(c.spaceEchoReverb), wowFlutter: Float(c.spaceEchoWowFlutter))
    }

    /// Bypass every rack slot on both decks and clear the UI flags (called when
    /// the feature is switched off in Preferences).
    private func disengageAllRackFx() {
        for side in [DeckSide.a, DeckSide.b] {
            var deck = state(for: side)
            deck.rackActive = [false, false, false, false]
            setState(deck, for: side)
        }
        guard isRunning else { return }
        for side in [DeckSide.a, DeckSide.b] {
            for index in 0..<4 where rackFx(index) != nil {
                try? engine.setRackFx(
                    deckIdx: side.ffiDeckIdx,
                    fx: rackFx(index)!,
                    active: false,
                    macroValue: 0.5)
            }
        }
    }

    /// M11d.6 — manual phase nudge for the focused deck's beat
    /// grid. Persists `user_tap` when the deck holds a library track.
    func nudgeBeatGridPhase(
        _ side: DeckSide,
        deltaSecs: Double,
        tier: BeatgridNudgeTier
    ) {
        guard isRunning else { return }
        var deck = state(for: side)
        guard deck.hasTrack else { return }

        do {
            try engine.nudgeBeatGridPhase(
                deckIdx: side.ffiDeckIdx, deltaSecs: deltaSecs)
        } catch let error as EngineError {
            surfaceError(describe(error))
            return
        } catch {
            surfaceError("Grid nudge failed: \(error.localizedDescription)")
            return
        }

        persistNudgedGrid(
            side: side,
            deck: &deck,
            action: "phase",
            tier: tier,
            delta: deltaSecs)
    }

    /// M11d.6 — manual BPM stretch / shrink for the focused deck's
    /// beat grid.
    func nudgeBeatGridBpm(
        _ side: DeckSide,
        deltaBpm: Double,
        tier: BeatgridNudgeTier
    ) {
        guard isRunning else { return }
        var deck = state(for: side)
        guard deck.hasTrack else { return }

        do {
            try engine.nudgeBeatGridBpm(
                deckIdx: side.ffiDeckIdx, deltaBpm: deltaBpm)
        } catch let error as EngineError {
            surfaceError(describe(error))
            return
        } catch {
            surfaceError("Grid nudge failed: \(error.localizedDescription)")
            return
        }

        persistNudgedGrid(
            side: side,
            deck: &deck,
            action: "bpm",
            tier: tier,
            delta: deltaBpm)
    }

    /// M11d.7 — commit a tap-to-grid window (downbeat or tempo).
    ///
    /// PRD-BEATS §4.2 round 3 + gate 8: the Swift gate inside
    /// `handleTapForGrid` already rejects taps on locked decks
    /// before they reach the controller. This commit hook is a
    /// defense-in-depth backstop for the case where the lock
    /// flipped during an open session (so the buffered taps land
    /// on a now-locked deck). In that case the engine returns
    /// `EngineError.GridLocked`; we treat it as a silent no-op
    /// per PRD-BEATS §13 (no error toast).
    func commitTapGrid(side: DeckSide, playheadTimes: [Double], whilePlaying: Bool) {
        guard isRunning, !playheadTimes.isEmpty else { return }
        var deck = state(for: side)
        guard deck.hasTrack else { return }

        // §4.1: 1–2 tap "set the 1" re-anchors the grid at the same BPM
        // (engine.setBarPhase). On a stopped deck the tap is the spot the
        // DJ parked on; on a playing deck it only says which beat is the
        // 1, and the whole song places the lines (2026-11-19: taps while
        // playing hung the grid on one hit, and no two attempts agreed).
        // 3+ taps re-take the tempo, and they are a hint (Daniel,
        // 2026-11-19: "the dj always taps wrong, he's never as accurate
        // as the transients"): the engine finds the track's own tempo
        // near the tapped one and lets the whole track place the lines.
        // It gets the taps' PLAYHEAD positions — the track's own time, so
        // the pitch does not come into it.
        let downbeat = playheadTimes[0]

        do {
            if playheadTimes.count >= 3 {
                try engine.installBeatGridFromTaps(
                    deckIdx: side.ffiDeckIdx,
                    tapTimes: playheadTimes)
            } else {
                try engine.setBarPhase(
                    deckIdx: side.ffiDeckIdx,
                    tapSecs: downbeat,
                    playing: whilePlaying)
            }
        } catch EngineError.GridLocked {
            return
        } catch let error as EngineError {
            surfaceError(describe(error))
            return
        } catch {
            surfaceError("Tap-to-grid failed: \(error.localizedDescription)")
            return
        }

        deck = state(for: side)
        let grid = engine.beatGrid(deckIdx: side.ffiDeckIdx)
        guard grid.confidence > 0, grid.bpm > 0 else { return }

        if playheadTimes.count >= 3 {
            BeatgridCalibrationLog.logTapTempoRecalc(
                side: "\(side)",
                trackId: deck.loadedLibraryTrackId,
                path: deck.sourceURL?.path,
                title: deck.trackTitle ?? deck.displayName,
                tapTimes: playheadTimes,
                autoBpm: deck.autoGridBpm,
                autoAnchorSecs: deck.autoGridAnchorSecs,
                resultBpm: grid.bpm,
                resultAnchorSecs: grid.beats.first ?? downbeat,
                durationSecs: deck.durationSecs)
        } else {
            BeatgridCalibrationLog.logTapDownbeat(
                side: "\(side)",
                trackId: deck.loadedLibraryTrackId,
                path: deck.sourceURL?.path,
                title: deck.trackTitle ?? deck.displayName,
                downbeatSecs: downbeat,
                tapCount: playheadTimes.count,
                autoBpm: deck.autoGridBpm,
                autoAnchorSecs: deck.autoGridAnchorSecs,
                resultBpm: grid.bpm,
                resultAnchorSecs: grid.beats.first ?? downbeat)
        }

        persistTapGrid(
            side: side,
            deck: &deck,
            grid: grid,
            playheadTimes: playheadTimes)
    }

    private func persistTapGrid(
        side: DeckSide,
        deck: inout DeckState,
        grid: BeatGrid,
        playheadTimes: [Double]
    ) {
        // The even grid's anchor, not `beats[0]` — see `persistNudgedGrid`.
        guard !grid.beats.isEmpty else { return }
        let anchor = grid.evenAnchorSecs
        deck.manualGridEditCount += 1
        deck.bpm = grid.bpm
        deck.bpmConfidence = Double(grid.confidence)
        // Paused decks render on-demand (`WaveformView.continuously
        // Rendering = false`), so `WaveformRenderer.refreshBeatGrid
        // IfNeeded` only runs when `MTKView.setNeedsDisplay` fires.
        // SwiftUI invokes that via `updateNSView` whenever
        // `seekGeneration` or `peaksGeneration` change. Without
        // bumping `seekGeneration` here the Rust engine's
        // `bar_phase` rotation lands correctly but the user has
        // to hit Play before the yellow downbeat marker moves —
        // exactly the user-reported "i need to play the deck
        // before the grid change shows" bug. Identical fix to the
        // M11d.6 `persistNudgedGrid` defense; the playing-deck
        // path is unaffected because CVDisplayLink redraws
        // continuously regardless of this counter.
        deck.seekGeneration &+= 1
        setState(deck, for: side)

        guard libraryModel.libraryIsOpen, let trackId = deck.loadedLibraryTrackId else { return }
        let library = self.library
        let quality = grid.quality
        let barPhase = grid.evenBarPhase
        // `[weak self]` on the main-actor closure, not the outer
        // detached body — see ensureTrackAnalyzed comment for the
        // Swift-6 strict-concurrency rationale.
        Task.detached(priority: .background) {
            let persistError: String?
            do {
                try library.upsertUserTapBeatgrid(
                    trackId: trackId,
                    anchorSecs: anchor,
                    bpm: grid.bpm,
                    barPhase: barPhase)
                // PRD-BEATS §3.5 + user-reported regression: user
                // taps must NEVER auto-lock the grid. The auto-lock
                // heuristic is meant for the initial auto-analyse
                // pass — it freezes a tight-LSQ grid that the
                // estimator is confident about. Applying that same
                // heuristic to a user-supplied tap means the user
                // taps once to set the 1, the LSQ refit produces
                // tight residuals (because the grid spacing didn't
                // change), `auto_lock_safe()` returns true, and
                // the deck silently locks itself. The user then
                // can't tap again to refine, can't 2x/½ from the
                // header, can't reset to auto — the only way back
                // is the library context menu. Refresh ONLY the
                // drift indicator so the ⚠ marker stays accurate;
                // the lock flag is left untouched.
                if let quality {
                    try library.setGridDriftQuality(
                        trackId: trackId,
                        driftSlopeMsPerMin: quality.driftSlopeMsPerMin)
                }
                persistError = nil
            } catch {
                persistError = error.localizedDescription
            }
            await MainActor.run { [weak self] in
                guard let self else { return }
                if let persistError {
                    self.surfaceError(
                        "Saved grid on deck but library write failed: \(persistError)")
                } else {
                    self.libraryModel.analysisGeneration &+= 1
                    if let q = quality {
                        var d = self.state(for: side)
                        d.gridDriftQuality = q.driftSlopeMsPerMin
                        // Deliberately do NOT touch `d.gridLocked`
                        // here. See the equivalent comment on the
                        // library-write branch above — the user
                        // explicitly invoked a tap edit, so they
                        // own the lock state.
                        self.setState(d, for: side)
                    }
                    self.libraryModel.libraryRowAnalysisUpdate = LibraryRowAnalysisUpdate(
                        trackId: trackId,
                        bpm: grid.bpm,
                        key: nil,
                        isAnalyzed: true)
                }
            }
        }
    }

    /// Octave-shift the active library beatgrid for the deck loaded
    /// on `side`: multiply BPM by `multiplier` (2.0 for "2×", 0.5
    /// for "½") and re-install the result on the engine while
    /// keeping the visible downbeat anchored at the same musical
    /// position. Backs the deck-header BPM right-click menu.
    ///
    /// Library-only operation: the user_tap row is the source of
    /// truth, so the deck must have a `loadedLibraryTrackId`. If
    /// the track has never been analysed (no active grid), surfaces
    /// a hint asking the user to analyse first. Locked grids are
    /// silently refused — the menu already disables itself in that
    /// case, this guard is defense in depth.
    ///
    /// When the same track is loaded on the other deck we refresh
    /// it too: the library row is shared, so both deck headers must
    /// show the same BPM.
    func scaleLoadedDeckBpm(side: DeckSide, multiplier: Double) {
        guard isRunning, libraryModel.libraryIsOpen else { return }
        let deck = state(for: side)
        guard deck.hasTrack, !deck.gridLocked else { return }
        guard let trackId = deck.loadedLibraryTrackId else {
            surfaceError("Scale BPM: track is not in the library.")
            return
        }
        guard multiplier.isFinite, multiplier > 0 else { return }

        let result: LibraryBeatGrid?
        do {
            result = try library.scaleActiveBeatGrid(
                trackId: trackId,
                multiplier: multiplier)
        } catch {
            surfaceError("Scale BPM failed: \(error.localizedDescription)")
            return
        }
        guard let grid = result else {
            surfaceError("Scale BPM: analyze the track first.")
            return
        }
        installLibraryGridOnLoadedDecks(
            trackId: trackId,
            grid: grid,
            bumpEditCount: true)
    }

    /// Deck-header BPM right-click → "Lock grid" / "Unlock grid".
    /// Mirrors the library row's lock toggle (`setGridLocked`) so
    /// the user can flip the lock without leaving the performance
    /// surface. Necessary because the auto-analyse pass no longer
    /// auto-locks (user feedback: "for now disable auto grid
    /// lock") — without this menu entry there's no performance-
    /// time path to lock a freshly-tuned grid before a gig.
    ///
    /// Idempotent w.r.t. the lock flag itself: reads the current
    /// state and writes its inverse. When the same track is
    /// loaded on the other deck we mirror the new state there too
    /// (same one-row-per-track invariant as `setGridLocked`).
    func toggleLoadedDeckGridLocked(side: DeckSide) {
        let deck = state(for: side)
        guard deck.hasTrack, let trackId = deck.loadedLibraryTrackId else { return }
        let newLocked = !deck.gridLocked
        Task { @MainActor in
            await self.setGridLocked(trackId: trackId, locked: newLocked)
        }
    }

    /// Deck-header BPM context menu "Reset to auto" entry. Drops
    /// the user's manual tap edits and reverts to the auto grid.
    ///
    /// Round 10 contract change: "Reset" now runs a FRESH analysis
    /// (same code path as the library "Reanalyze" right-click
    /// entry), not just a row-flip back to whatever auto grid the
    /// DB happens to have cached. The previous implementation
    /// (`reset_active_beatgrid_to_auto` in `dub-library`) demoted
    /// the active `user_tap` row and re-activated the existing
    /// `auto` row verbatim — but the existing `auto` row might
    /// have been written months ago under a stale algorithm
    /// version (e.g. Round 9's geometric-drift-aware integer-snap
    /// which mis-snapped Chase & Status — Come Back to 175 BPM
    /// before being reverted in Round 10). A user who hit Reset
    /// after that revert would resurrect the stale 175 BPM,
    /// directly contradicting what Round 10 fixed.
    ///
    /// User intent for "Reset" is "throw away my edits and give me
    /// the current-algorithm baseline", which is exactly what
    /// `analyzeTracks([trackId])` delivers. The Rust analyse path
    /// demotes any active `user_tap` row unconditionally and
    /// writes a fresh `auto` row, then `publishLibraryRow
    /// AnalysisUpdate(refreshLoadedDecks: true)` installs it on
    /// the deck without a reload. Same UX surface (footer pill,
    /// row refresh, BPM digit updates immediately) and same
    /// "lock is absolute" gate — the front-end early-out on
    /// `deck.gridLocked` is kept so the operation feels instant
    /// (the Rust side would also refuse with `GridLocked`, but
    /// flashing an error toast for a state the menu already
    /// communicates is hostile).
    func resetLoadedDeckBeatGrid(side: DeckSide) {
        guard isRunning, libraryModel.libraryIsOpen else { return }
        let deck = state(for: side)
        guard deck.hasTrack, !deck.gridLocked else { return }
        guard let trackId = deck.loadedLibraryTrackId else {
            surfaceError("Reset grid: track is not in the library.")
            return
        }
        Task { @MainActor in
            await self.analyzeTracks([trackId])
        }
    }

    /// Push the given library beatgrid onto every loaded deck whose
    /// `loadedLibraryTrackId == trackId`. Mirrors the persist tail
    /// used by `refreshLoadedDecksAfterLibraryAnalysis` so the
    /// waveform redraws on the next vsync (paused decks) and the
    /// deck-header BPM digit updates without a reload. Also
    /// publishes a `LibraryRowAnalysisUpdate` so the LibraryView
    /// row reflects the new BPM immediately.
    private func installLibraryGridOnLoadedDecks(
        trackId: String,
        grid: LibraryBeatGrid,
        bumpEditCount: Bool
    ) {
        guard grid.bpm > 0 else { return }
        for side in [DeckSide.a, DeckSide.b] {
            var deck = state(for: side)
            guard deck.loadedLibraryTrackId == trackId, deck.hasTrack else { continue }
            do {
                try engine.installBeatGridWithPhase(
                    deckIdx: side.ffiDeckIdx,
                    bpm: grid.bpm,
                    anchorSecs: grid.anchorSecs,
                    barPhase: grid.barPhase)
            } catch {
                continue
            }
            deck.bpm = grid.bpm
            deck.bpmConfidence = 1.0
            deck.gridDriftQuality = grid.gridDriftQuality
            deck.gridLocked = grid.gridLocked
            if bumpEditCount {
                deck.manualGridEditCount &+= 1
            }
            // M11d.6 fix mirror: paused decks render on-demand,
            // and the renderer only repaints when seekGeneration /
            // peaksGeneration change. Bumping it here forces an
            // immediate MTKView redraw so the new grid lines up on
            // the same vsync.
            deck.seekGeneration &+= 1
            setState(deck, for: side)
        }
        libraryModel.libraryRowAnalysisUpdate = LibraryRowAnalysisUpdate(
            trackId: trackId,
            bpm: grid.bpm,
            key: nil,
            isAnalyzed: true)
        libraryModel.analysisGeneration &+= 1
    }

    /// Write a finalized calibration record when unloading a track
    /// that received manual grid edits.
    private func finalizeBeatgridSessionIfNeeded(side: DeckSide, deck: DeckState) {
        guard deck.manualGridEditCount > 0 else { return }
        let grid = engine.beatGrid(deckIdx: side.ffiDeckIdx)
        guard grid.confidence > 0,
              grid.bpm > 0,
              let firstBeat = grid.beats.first
        else { return }

        BeatgridCalibrationLog.logFinalized(
            side: "\(side)",
            trackId: deck.loadedLibraryTrackId,
            path: deck.sourceURL?.path,
            title: deck.trackTitle ?? deck.displayName,
            autoBpm: deck.autoGridBpm,
            autoAnchorSecs: deck.autoGridAnchorSecs,
            finalBpm: grid.bpm,
            finalAnchorSecs: Double(firstBeat),
            editCount: deck.manualGridEditCount,
            durationSecs: deck.durationSecs)
    }

    /// Mirror the freshly-nudged grid back into `DeckState`
    /// (BPM column) and persist a `user_tap` row when the deck
    /// holds a library track. Both nudge entry points share this
    /// tail so the on-screen BPM digit refreshes immediately and a
    /// reload picks the nudged grid back up.
    private func persistNudgedGrid(
        side: DeckSide,
        deck: inout DeckState,
        action: String,
        tier: BeatgridNudgeTier,
        delta: Double
    ) {
        let grid = engine.beatGrid(deckIdx: side.ffiDeckIdx)
        // The even grid's anchor, not `beats[0]`: on a following grid the
        // first beat is the band's (FFI 89).
        guard grid.confidence > 0, grid.bpm > 0, !grid.beats.isEmpty else { return }
        let newBpm = grid.bpm
        let newAnchor = grid.evenAnchorSecs
        let playhead = engine.position(deckIdx: side.ffiDeckIdx).elapsedSecs

        deck.manualGridEditCount &+= 1
        BeatgridCalibrationLog.logManualAdjust(
            side: "\(side)",
            trackId: deck.loadedLibraryTrackId,
            path: deck.sourceURL?.path,
            title: deck.trackTitle ?? deck.displayName,
            action: action,
            tier: tier,
            delta: delta,
            playheadSecs: playhead,
            autoBpm: deck.autoGridBpm,
            autoAnchorSecs: deck.autoGridAnchorSecs,
            resultBpm: newBpm,
            resultAnchorSecs: newAnchor,
            editIndex: deck.manualGridEditCount)

        // M11d.6 fix — paused decks render on-demand. The renderer
        // already refetches the grid when `beatGridGeneration`
        // changes (bumped by the FFI nudge), but on-demand redraws
        // only fire when `seekGeneration` / `peaksGeneration`
        // change. Without this bump the Rust grid updates
        // correctly but `MTKView.setNeedsDisplay` never runs on a
        // paused deck, so the user sees no visual change. The
        // playing-deck path is unaffected: it already redraws
        // continuously via `CVDisplayLink`.
        deck.seekGeneration &+= 1

        let nudgedBarPhase = grid.evenBarPhase
        if libraryModel.libraryIsOpen, let trackId = deck.loadedLibraryTrackId {
            let library = self.library
            // `[weak self]` on the main-actor closure, not the outer
            // detached body — see ensureTrackAnalyzed comment for the
            // Swift-6 strict-concurrency rationale.
            Task.detached(priority: .background) {
                let persistError: String?
                do {
                    try library.upsertUserTapBeatgrid(
                        trackId: trackId,
                        anchorSecs: newAnchor,
                        bpm: newBpm,
                        barPhase: nudgedBarPhase)
                    persistError = nil
                } catch {
                    persistError = error.localizedDescription
                }
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    if let persistError {
                        self.surfaceError(
                            "Nudged grid on deck but library write failed: \(persistError)")
                    } else {
                        self.libraryModel.analysisGeneration &+= 1
                        self.libraryModel.libraryRowAnalysisUpdate = LibraryRowAnalysisUpdate(
                            trackId: trackId,
                            bpm: newBpm,
                            key: nil,
                            isAnalyzed: true)
                    }
                }
            }
        }

        deck.bpm = newBpm
        deck.bpmConfidence = 1.0
        setState(deck, for: side)
    }

    private func describe(_ error: EngineError) -> String {
        switch error {
        case .DeviceNotFound:       return "Device not found."
        case .InvalidChannels:      return "Invalid / overlapping channels — use two 1-based numbers per deck."
        case let .AudioStartFailed(message): return "Audio start failed: \(message)"
        case .AlreadyRunning:       return "Engine already running."
        case .NotRunning:           return "Engine not running."
        case .InvalidDeckIndex:     return "Invalid deck index."
        case let .TrackDecodeFailed(message): return "Couldn't decode that track: \(message)"
        case .CommandChannelFull:   return "Audio thread is overloaded — try again."
        case .EngineNotRunning:     return "Engine isn't running — Start it from Preferences (⌘,)."
        case .NoTrackLoaded:        return "No track loaded on that deck."
        case .InvalidBeatGridParams: return "Invalid beat grid — check BPM and anchor."
        case .GridLocked:           return "Grid is locked — unlock from the library row to edit."
        }
    }
}

// MARK: - Top-level shell

/// Top-level shell: the performance surface plus a `⌘,`-triggered
/// Preferences sheet.
struct MainView: View {

    @StateObject private var model = WaveformAppModel()
    @State private var showingPreferences: Bool = false
    @State private var showingAbout: Bool = false
    @State private var showingOnboarding: Bool = false
    @State private var showLaunchSplash: Bool = true
    @ObservedObject private var quitGuard = QuitGuard.shared

    /// U-23 — once the user finishes or skips the first-run guide we
    /// never show it unbidden again. Persisted so it survives relaunch;
    /// re-openable from Preferences via `.dubShowOnboarding`.
    @AppStorage("dub.hasCompletedOnboarding") private var hasCompletedOnboarding = false

    var body: some View {
        #if DEBUG
        let _ = DebugTrace.printChanges ? Self._printChanges() : ()
        #endif
        let _ = LibraryListTiming.windowBody()
        ZStack {
            PerformanceView(
                model: model,
                openPreferences: { showingPreferences = true },
                openAbout: { showingAbout = true })
                .frame(
                    minWidth: DubLayout.mainWindowMinWidth,
                    minHeight: DubLayout.mainWindowMinHeight)

            if showLaunchSplash {
                LaunchSplashOverlay()
                    .transition(.opacity)
                    .zIndex(1)
            }

            if showingAbout {
                AboutOverlay(onDismiss: { showingAbout = false })
                    .transition(.opacity)
                    .zIndex(2)
            }

            if quitGuard.asking {
                QuitOverlay(guardian: quitGuard)
                    .transition(.opacity)
                    .zIndex(3)
            }
        }
        .animation(.easeOut(duration: 0.12), value: quitGuard.asking)
            .sheet(isPresented: $showingPreferences) {
                PreferencesSheet(model: model)
            }
            .sheet(isPresented: $showingOnboarding) {
                OnboardingSheet(model: model) {
                    hasCompletedOnboarding = true
                    showingOnboarding = false
                }
            }
            .background(
                KeyEventMonitorHost(
                    showingPreferences: $showingPreferences,
                    model: model)
            )
            .onReceive(NotificationCenter.default.publisher(for: .dubShowAbout)) { _ in
                showingAbout = true
            }
            .onReceive(NotificationCenter.default.publisher(for: .dubShowPreferences)) { _ in
                showingPreferences = true
            }
            .onReceive(NotificationCenter.default.publisher(for: .dubExportLibrary)) { _ in
                LibraryExport.present(
                    library: model.library,
                    crateId: nil,
                    crateName: nil,
                    onError: { model.surfaceError($0) })
            }
            .onReceive(NotificationCenter.default.publisher(for: .dubShowOnboarding)) { _ in
                // Re-opened from Preferences. Close that sheet first so
                // we don't try to present two sheets at once, then bring
                // up onboarding on the next runloop tick.
                showingPreferences = false
                DispatchQueue.main.async { showingOnboarding = true }
            }
            .task {
                await runColdBoot()
            }
            // Mode is derived state now (hardware auto-detect +
            // hot-plug listener, plus the DEBUG dev override), so there
            // is no `onChange(of: engineMode)` auto-apply — every mode
            // transition already calls `applyConfig()` itself, and an
            // extra reactive call would double-restart the engine.
            //
            // `selectedOutputUID` stays reactive: in DEBUG the output
            // override picker writes it and we want the engine to
            // follow. It never changes on its own in a shipping build
            // (output is auto: the interface in Performance, built-in
            // in Prep), so this is inert there.
            .onChange(of: model.selectedOutputUID) { _ in
                model.applyConfig()
            }
    }

    /// Cold-boot sequence: spin up engine + library, keep the splash
    /// visible for at least ~900 ms so it doesn't flash subliminally,
    /// then fade out.
    private func runColdBoot() async {
        let minimumSplashNs: UInt64 = 900_000_000
        let bootStart = DispatchTime.now()

        if !model.isRunning {
            model.applyConfig()
        }
        model.openLibraryIfNeeded()

        let elapsed = DispatchTime.now().uptimeNanoseconds - bootStart.uptimeNanoseconds
        if elapsed < minimumSplashNs {
            try? await Task.sleep(nanoseconds: minimumSplashNs - elapsed)
        }

        withAnimation(.easeOut(duration: 0.35)) {
            showLaunchSplash = false
        }

        // U-23 — first launch (or a reset flag): greet the user with
        // the onboarding guide once the splash has cleared.
        if !hasCompletedOnboarding {
            showingOnboarding = true
        }
    }
}

// MARK: - Keyboard event monitor

/// Hidden NSView host that installs an `NSEvent.addLocalMonitorForEvents`
/// handler at view-mount. Keyboard shortcuts placed on SwiftUI
/// `Button`s with `.opacity(0)` are unreliable — when a child view
/// (the library list's scroll-view, a TextField, etc.) holds
/// keyboard focus, the synthetic Button doesn't fire. NSEvent's
/// local monitor intercepts every keyDown delivered to the
/// application before any first responder gets it, which is the
/// only way to make `Space` work the way `⌘,` does in macOS.
///
/// ## SwiftUI ↔ AppKit bridge contract
///
/// **Snapshot props**: `model: WaveformAppModel` — captured once
/// at `makeNSView`; reads always go through this reference, so
/// model identity must not change for the host's lifetime.
///
/// **Binding props**: `showingPreferences: Bool` — flipped by the
/// `⌘,` handler. Bindings are captured by reference, so
/// `updateNSView` is a deliberate no-op (the latest binding is
/// always reachable through the captured `$showingPreferences`).
///
/// **Closure props**: callbacks are wired in `Coordinator.install`
/// (`onSpace`, `onCmdComma`, `onTapTempo`, `onHotCue`). Each closure spawns
/// `Task { @MainActor in … }` because the NSEvent monitor's
/// handler block has no implicit actor isolation.
///
/// **Lifecycle**: the monitor handle lives on the Coordinator;
/// `dismantleNSView` releases it via `NSEvent.removeMonitor`.
/// Without this, the monitor outlives the SwiftUI view tree and
/// fires against a torn-down model.
///
/// **Event filtering**: the handler returns `nil` (consume event)
/// when it acts, the original event otherwise. Editable text
/// fields keep their keyDown by detecting the first-responder
/// kind before consuming Space (otherwise typing a space in the
/// search field would load a track).
private struct KeyEventMonitorHost: NSViewRepresentable {
    @Binding var showingPreferences: Bool
    let model: WaveformAppModel

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSView(context: Context) -> NSView {
        let view = NSView(frame: .zero)
        context.coordinator.install(
            onSpace: {
                Task { @MainActor in
                    // In rip review the side is the only thing on a
                    // deck and there is no browser selection to load:
                    // Space is play / pause, which is what the hands
                    // reach for while placing splits (2026-09-23).
                    if model.ripPhase == .review {
                        model.ripTogglePlay()
                    } else {
                        await model.loadBrowserSelectionIntoTargetDeck()
                    }
                }
                return true
            },
            onCmdComma: {
                Task { @MainActor in
                    showingPreferences.toggle()
                }
                return true
            },
            onLoadInto: { side in
                Task { @MainActor in
                    // A rip's review owns deck A and has no selection to
                    // load — as for Space, but these keys have no
                    // play/pause meaning there, so they do nothing.
                    guard model.ripPhase == .none else { return }
                    await model.loadBrowserSelectionIntoTargetDeck(side: side)
                }
                return true
            },
            onLoopOff: { side in
                Task { @MainActor in
                    model.exitLoop(side)
                }
                return true
            },
            onLoopKey: { action in
                Task { @MainActor in
                    switch action {
                    case .loopSize(let side, let index): model.loopSizeFromKey(side, index: index)
                    case .loopScale(let side, let double): model.scaleLoop(side, double: double)
                    default: break
                    }
                }
                return true
            },
            onFocusSearch: {
                Task { @MainActor in
                    model.libraryModel.searchFocusRequest &+= 1
                }
                return true
            },
            onBrowse: { next, extend in
                Task { @MainActor in
                    model.libraryModel.browseRequest = LibraryBrowseRequest(
                        next: next, extend: extend, token: UUID())
                }
                return true
            },
            onHotCue: { side, index, clear in
                Task { @MainActor in
                    model.handleHotCue(side ?? model.focusedDeckForGridNudge, index: index, clear: clear)
                }
                return true
            },
            onSidebar: { step in
                Task { @MainActor in
                    model.libraryModel.sidebarRequest = LibrarySidebarRequest(step: step, token: UUID())
                }
                return true
            },
            onSirenKey: { index, down in
                // In the event itself, not a task: a let-go must never
                // overtake its press.
                MainActor.assumeIsolated {
                    if down { model.pressSiren(index: index) } else { model.letGoSiren(index: index) }
                }
            },
            onLostKeyboard: { MainActor.assumeIsolated { model.letGoAllSirens() } },
            onInstantDouble: { toDeckB in
                Task { @MainActor in
                    model.instantDouble(toDeckB: toDeckB)
                }
                return true
            },
            onSampler: { slot in
                Task { @MainActor in
                    model.triggerSampler(slot)
                }
                return true
            },
            onQuickScratch: { side, pad in
                Task { @MainActor in
                    model.toggleQuickScratch(side, pad: pad)
                }
                return true
            },
            onFxToggle: { unit in
                Task { @MainActor in
                    model.fxToggleFromKey(unit)
                }
                return true
            },
            onFxKick: {
                Task { @MainActor in
                    model.fxKickFromKey()
                }
                return true
            },
            onEchoOut: { side in
                Task { @MainActor in
                    model.toggleEchoOut(side)
                }
                return true
            },
            onEchoHold: { side in
                Task { @MainActor in
                    model.toggleEchoHold(side)
                }
                return true
            },
            onFxHold: {
                Task { @MainActor in
                    model.fxHoldFromKey()
                }
                return true
            },
            onFxTap: {
                Task { @MainActor in
                    model.fxTapFromKey()
                }
                return true
            },
            onKeyLock: { side in
                Task { @MainActor in
                    model.toggleKeyLock(side: side)
                }
                return true
            },
            onTapTempo: { side, halve, double in
                Task { @MainActor in
                    if halve || double {
                        model.scaleBpmFromKey(side, multiplier: halve ? 0.5 : 2.0)
                    } else {
                        model.tapBpm(side)
                    }
                }
                return true
            },
            // Map mode: while a control is armed, the next key is its
            // binding — Escape backs out, ⌫ unbinds. Checked on the main
            // actor synchronously so the key never also fires the action
            // it was about to be bound to.
            mapCapture: { code, characters, flags in
                guard model.mapArmed != nil else { return false }
                switch code {
                case 53: model.cancelMapping()
                case 51, 117: model.unbindArmedControl()
                // Modifier keys alone are not a chord.
                case 54, 55, 56, 57, 58, 59, 60, 61, 62, 63: return true
                default: model.bindArmedControl(code: code, characters: characters, flags: flags)
                }
                return true
            })
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        // Bindings are captured by reference; no per-update work
        // required — the monitor stays installed for the
        // coordinator's lifetime.
    }

    static func dismantleNSView(_ nsView: NSView, coordinator: Coordinator) {
        coordinator.uninstall()
    }

    @MainActor
    final class Coordinator {
        private var monitor: Any?
        private var resignObserver: NSObjectProtocol?
        /// Siren keys that are down, by the physical key that pressed them.
        private var sirenKeysDown: [UInt16: Int] = [:]

        func install(
            onSpace: @escaping () -> Bool,
            onCmdComma: @escaping () -> Bool,
            onLoadInto: @escaping (_ side: DeckSide) -> Bool,
            onLoopOff: @escaping (_ side: DeckSide) -> Bool,
            onLoopKey: @escaping (_ action: DubAction) -> Bool,
            onFocusSearch: @escaping () -> Bool,
            onBrowse: @escaping (_ next: Bool, _ extend: Bool) -> Bool,
            onHotCue: @escaping (_ side: DeckSide?, _ index: Int, _ clear: Bool) -> Bool,
            onSidebar: @escaping (_ step: LibrarySidebarStep) -> Bool,
            onSirenKey: @escaping (_ index: Int, _ down: Bool) -> Void,
            onLostKeyboard: @escaping () -> Void,
            onInstantDouble: @escaping (_ toDeckB: Bool) -> Bool,
            onSampler: @escaping (_ slot: Int) -> Bool,
            onQuickScratch: @escaping (_ side: DeckSide, _ pad: Int) -> Bool,
            onFxToggle: @escaping (_ unit: Int) -> Bool,
            onFxKick: @escaping () -> Bool,
            onEchoOut: @escaping (_ side: DeckSide) -> Bool,
            onEchoHold: @escaping (_ side: DeckSide) -> Bool,
            onFxHold: @escaping () -> Bool,
            onFxTap: @escaping () -> Bool,
            onKeyLock: @escaping (_ side: DeckSide) -> Bool,
            onTapTempo: @escaping (_ side: DeckSide, _ halve: Bool, _ double: Bool) -> Bool,
            mapCapture: @escaping (
                _ code: UInt16, _ characters: String?, _ flags: NSEvent.ModifierFlags
            ) -> Bool
        ) {
            uninstall()
            // A key-up goes to whoever has the keyboard then; without this a
            // siren held through ⌘⇥ would sound until the next press.
            resignObserver = NotificationCenter.default.addObserver(
                forName: NSApplication.didResignActiveNotification, object: nil, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.sirenKeysDown.removeAll() }
                onLostKeyboard()
            }
            monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp]) { [weak self] event in
                guard let self else { return event }
                // The one binding that has a key-up: a siren tone sounds while
                // its key is down. Matched by the key that pressed it, before
                // every guard below — whatever has opened since, it stops.
                if event.type == .keyUp {
                    guard let index = self.sirenKeysDown.removeValue(forKey: event.keyCode) else { return event }
                    onSirenKey(index, false)
                    return nil
                }
                // The quit page owns the keyboard (`QuitGuard`).
                if MainActor.assumeIsolated({ QuitGuard.shared.asking }) { return event }
                let isCmd = event.modifierFlags.contains(.command)
                let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
                if isCmd, event.charactersIgnoringModifiers == "," {
                    if onCmdComma() { return nil }
                    return event
                }
                // Don't intercept Space while the user is typing
                // into a TextField (Preferences channel fields,
                // future search boxes, etc.). `⌘,` is a global
                // shortcut so it always wins.
                if self.isTextFirstResponder() {
                    // One way out of the search field: a next / previous
                    // track key that types nothing (an arrow, a function
                    // key) still browses, so search → ↓ → Space works
                    // with no mouse. The browse takes the cursor out of
                    // the field, so Space then loads.
                    if Coordinator.typesNothing(event.keyCode),
                       case .browse(let next)? = DubKeymap.action(
                           forKeyCode: event.keyCode,
                           character: event.charactersIgnoringModifiers,
                           command: isCmd,
                           shift: flags.contains(.shift),
                           control: flags.contains(.control),
                           option: flags.contains(.option)),
                       onBrowse(next, flags.contains(.shift))
                    {
                        return nil
                    }
                    return event
                }
                // A control armed in map mode takes the key, whatever it
                // is — before the table, so a key already bound elsewhere
                // moves rather than fires.
                // The cap prints the key with no modifier applied — `1`,
                // where `charactersIgnoringModifiers` would say `!` for ⇧1.
                if mapCapture(event.keyCode, event.characters(byApplyingModifiers: []), flags) {
                    return nil
                }
                // Every binding below resolves through `DubKeymap` —
                // one table shared with the caps the pads print, so a
                // rendered legend and the key that fires it cannot drift.
                // A modifier is part of the key first; one the binding
                // didn't claim is an argument (see the keymap's header).
                guard let binding = DubKeymap.binding(
                    forKeyCode: event.keyCode,
                    character: event.charactersIgnoringModifiers,
                    command: isCmd,
                    shift: flags.contains(.shift),
                    control: flags.contains(.control),
                    option: flags.contains(.option))
                else { return event }
                let action = binding.action
                let argShift = flags.contains(.shift) && !binding.requiresShift
                let argOption = flags.contains(.option) && !binding.requiresOption

                switch action {
                case .loadInto(let side):
                    if onLoadInto(side) { return nil }
                case .loopOff(let side):
                    if onLoopOff(side) { return nil }
                case .loopSize, .loopScale:
                    if onLoopKey(action) { return nil }
                case .focusSearch:
                    if onFocusSearch() { return nil }
                case .browse(let next):
                    if onBrowse(next, argShift) { return nil }
                case .hotCue(let index):
                    if onHotCue(nil, index, argShift) { return nil }
                case .deckCue(let side, let index):
                    if onHotCue(side, index, argShift) { return nil }
                case .sidebar(let next):
                    if onSidebar(.move(next: next)) { return nil }
                case .folder(let open):
                    if onSidebar(.fold(open: open)) { return nil }
                case .sirenPreset(let index):
                    // Held down, macOS repeats the key; the siren is one press.
                    if self.sirenKeysDown[event.keyCode] == nil {
                        self.sirenKeysDown[event.keyCode] = index
                        onSirenKey(index, true)
                    }
                    return nil
                case .instantDouble(let toDeckB):
                    if onInstantDouble(toDeckB) { return nil }
                case .loadSelection:
                    if onSpace() { return nil }
                case .openPreferences:
                    // Handled above, before the text-field guard, because
                    // ⌘, must win even while typing.
                    break
                case .sampler(let slot):
                    if onSampler(slot) { return nil }
                case .quickScratch(let side, let pad):
                    if onQuickScratch(side, pad) { return nil }
                case .fxToggle(let unit):
                    if onFxToggle(unit) { return nil }
                case .fxKick:
                    if onFxKick() { return nil }
                case .echoOut(let side):
                    if onEchoOut(side) { return nil }
                case .echoHold(let side):
                    if onEchoHold(side) { return nil }
                case .fxHold:
                    if onFxHold() { return nil }
                case .fxTap:
                    if onFxTap() { return nil }
                case .keyLock(let side):
                    if onKeyLock(side) { return nil }
                case .tapTempo(let side):
                    if onTapTempo(side, argShift, argOption) { return nil }
                }
                return event
            }
        }

        func uninstall() {
            if let m = monitor { NSEvent.removeMonitor(m) }
            monitor = nil
            if let o = resignObserver { NotificationCenter.default.removeObserver(o) }
            resignObserver = nil
        }

        /// Keys that put no character into a text field: the arrows,
        /// Page Up/Down, Home/End and F1–F12.
        nonisolated static func typesNothing(_ code: UInt16) -> Bool {
            [123, 124, 125, 126, 115, 119, 116, 121,
             122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111].contains(code)
        }

        private func isTextFirstResponder() -> Bool {
            guard let responder = NSApp.keyWindow?.firstResponder else {
                return false
            }
            return responder is NSText || responder is NSTextView
        }

        deinit {
            if let m = monitor { NSEvent.removeMonitor(m) }
            if let o = resignObserver { NotificationCenter.default.removeObserver(o) }
        }
    }
}

#Preview {
    MainView()
        .frame(width: 1440, height: 900)
}
