//
//  LibraryAppModel.swift
//  Dub
//
//  Per-library `ObservableObject` carrying every `@Published` field
//  the LibraryView (and the import / analysis / relocate sub-flows
//  it owns) reads or writes. Split out of `WaveformAppModel` so a
//  library mutation (import progress tick, analysis-generation
//  bump, row patch, missing-track recount, …) does **not** fire
//  `WaveformAppModel.objectWillChange` and therefore does not
//  invalidate `PerformanceView`. Pre-split, every analysis row
//  patch rebuilt the entire performance surface (both
//  `WaveformView` wrappers, both `TrackOverviewView`s, both
//  `DeckHeader`s, the FX bar, the status strip, and the 3 049-line
//  `LibraryView` itself). The Metal renderer kept its own state
//  cache so it wasn't *visually* affected, but the SwiftUI
//  invalidation cascade still ran on the main actor and competed
//  with the renderer for runloop time — the kind of contention
//  that takes a couple of frames off waveform smoothness during
//  long imports or batch-analyze runs.
//
//  WaveformAppModel still owns the `library` connection itself
//  (it sits on the actor's `init` and outlives the LibraryView's
//  lifetime). This model just publishes the UI-observable bits
//  that derive from library / analysis activity. Consumers:
//
//  * `LibraryView` — observes via `@ObservedObject`, reads all
//    fields, drives selection writes.
//  * `WaveformAppModel` — owns a single instance as a `let`
//    (model identity stable for the app lifetime), mutates the
//    fields from its import / scanner / analysis / relocate
//    helpers.
//

import Foundation
import DubCore

/// The external DJ apps Dub imports from, each surfaced as a sidebar
/// node under "Imported Sources". `rawValue` is the schema `source`
/// tag every FFI call uses (`listImportedCrates`, `listTracksBySource`,
/// `importSerato`, …), so it must match the Rust `source` strings.
enum ImportedSourceKind: String, CaseIterable, Hashable, Identifiable {
    case serato
    case traktor
    case rekordbox
    case itunes

    var id: String { rawValue }

    /// Schema / FFI `source` tag.
    var sourceTag: String { rawValue }

    /// Sidebar display name.
    var label: String {
        switch self {
        case .serato:    return "Serato"
        case .traktor:   return "Traktor"
        case .rekordbox: return "rekordbox"
        // The app is "Apple Music" now; the library file is still the
        // iTunes-format XML it (or legacy iTunes) wrote.
        case .itunes:    return "Apple Music"
        }
    }

    /// SF Symbol for the source's sidebar row.
    var systemImage: String {
        switch self {
        case .serato:    return "s.square.fill"
        case .traktor:   return "t.square.fill"
        case .rekordbox: return "r.square.fill"
        case .itunes:    return "music.note"
        }
    }
}

/// One imported source for the sidebar: its "all tracks from this
/// source" count plus its flat crate/playlist tree (nesting via
/// `parentId`, document order). Built by
/// `WaveformAppModel.reloadImportedSources()` from the FFI mirror.
struct ImportedSourceGroup: Identifiable {
    let kind: ImportedSourceKind
    var trackCount: UInt64
    var crates: [LibraryImportedCrate]
    var id: ImportedSourceKind { kind }
}

/// Library / analysis / relocate UI state split out of
/// `WaveformAppModel` so updates here don't invalidate
/// `PerformanceView`. See file header for the why.
///
/// All mutation happens on the main actor — every writer is a
/// `@MainActor`-isolated method on `WaveformAppModel` (the
/// importer, scanner, analyzer, relocate helper). The class is
/// `@MainActor` to keep that invariant explicit in the type
/// system. Fields use plain `@Published var` (no `private(set)`)
/// because there is exactly one writer (`WaveformAppModel`) and
/// the call sites read more naturally with direct assignment
/// (`libraryModel.libraryTrackCount = count`) than through a
/// setter chain. The single-writer invariant is a documentation
/// concern, not a type-system one.
@MainActor
/// One "show me this song in the Matching crate" request: a click on the
/// song a deck suggests (PRD §9.5). `token` differs per click, so asking
/// for the same song twice still fires the browser's `.onChange`.
struct LibraryRevealRequest: Equatable {
    let trackId: String
    let token: UUID
}

/// A mapped next / previous track key: move the browser selection one
/// row, or with Shift held grow or shrink it by one row, as a
/// Shift-click would. An endless knob can go several rows at once. The
/// token makes two presses in a row two changes.
struct LibraryBrowseRequest: Equatable {
    let next: Bool
    var extend = false
    var steps = 1
    let token: UUID
}

/// A key on the Camelot wheel: 1…12, minor (`A`) or major (`B`).
///
/// Libraries hold keys in several spellings — Dub's own analysis and
/// Mixed In Key write Camelot (`8A`), Traktor and rekordbox exports often
/// musical notation (`Am`, `F#`, `Bb minor`), Traktor's own display Open
/// Key (`1m`, `1d`). All of them land on the one wheel here, so matching
/// compares like with like.
struct CamelotKey: Hashable {
    let number: Int
    let minor: Bool

    init(number: Int, minor: Bool) {
        self.number = number
        self.minor = minor
    }

    init?(_ notation: String?) {
        guard let raw = notation?.trimmingCharacters(in: .whitespaces), !raw.isEmpty else { return nil }
        let upper = raw.uppercased()
        // Camelot: 8A / 12B.
        if let last = upper.last, last == "A" || last == "B",
           let n = Int(upper.dropLast()), (1...12).contains(n)
        {
            self.init(number: n, minor: last == "A")
            return
        }
        // Open Key: 1m / 1d — 1d is C major, Camelot 8B.
        if let last = upper.last, last == "M" || last == "D",
           let n = Int(upper.dropLast()), (1...12).contains(n)
        {
            self.init(number: (n + 6) % 12 + 1, minor: last == "M")
            return
        }
        // Musical: a note, an accidental, then a mode word or `m`.
        let notes: [Character: Int] = ["C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11]
        var chars = Array(raw)
        guard let first = chars.first.map({ Character($0.uppercased()) }), var pc = notes[first]
        else { return nil }
        chars.removeFirst()
        if let acc = chars.first {
            if acc == "#" || acc == "♯" { pc += 1; chars.removeFirst() }
            else if acc == "b" || acc == "♭" { pc -= 1; chars.removeFirst() }
        }
        pc = (pc + 12) % 12
        let mode = String(chars).trimmingCharacters(in: .whitespaces).lowercased()
        let minor: Bool
        switch mode {
        case "", "maj", "major", "dur": minor = false
        case "m", "min", "minor", "moll": minor = true
        default: return nil
        }
        // A major key's place on the wheel walks in fifths from C (8B);
        // a minor key sits with its relative major, three semitones up.
        let major = minor ? (pc + 3) % 12 : pc
        self.init(number: ((major * 7) % 12 + 7) % 12 + 1, minor: minor)
    }

    var notation: String { "\(number)\(minor ? "A" : "B")" }

    /// Steps round the wheel to `other`: 0 the same key, 1 a neighbour
    /// either way or the relative major / minor, and so on — crossing
    /// between minor and major costs a step.
    func distance(to other: CamelotKey) -> Int {
        let step = abs(other.number - number)
        return min(step, 12 - step) + (other.minor == minor ? 0 : 1)
    }

    /// Every key within `steps` of this one, nearest first.
    func neighbours(within steps: Int) -> [CamelotKey] {
        (1...12).flatMap { n in [CamelotKey(number: n, minor: true), CamelotKey(number: n, minor: false)] }
            .filter { distance(to: $0) <= steps }
            .sorted { (distance(to: $0), $0.number, $0.minor ? 0 : 1) < (distance(to: $1), $1.number, $1.minor ? 0 : 1) }
    }
}

/// The track the Matching smart crate matches against: the one playing.
struct MatchReference: Equatable {
    let trackId: String
    let title: String?
    let artist: String?
    /// The tempo matched against: the track's BPM, or with "current
    /// pitch" on the tempo the deck plays at now.
    let bpm: Double
    /// Whether `bpm` carries the platter's pitch.
    var pitched: Bool = false
    let key: CamelotKey
    /// The tracks on the decks now, the reference among them: a match
    /// list that offers what is already playing is no help.
    let onDecks: Set<String>
}

/// How wide the Matching smart crate looks — Preferences ▸ Browsing
/// (Daniel, 2026-11-17: "prefs should allow the user to decide on bpm
/// distance and on key distance").
struct MatchWindow: Equatable {
    /// BPM either side of the playing track's.
    var bpm: Double = 3
    /// Steps round the Camelot wheel: 0 the same key only, 1 a neighbour
    /// either way and the relative major / minor.
    var keySteps: Int = 1
    /// Also match at half and double time — an 87 BPM dub track against a
    /// 174 drum'n'bass one. Off by default (Daniel, 2026-11-17).
    var halfDouble: Bool = false
    /// Match the tempo the playing deck runs at now — its track BPM with
    /// the platter's pitch on it — rather than the track's own BPM. On
    /// by default since 2026-12-30: it is the tempo the DJ mixes at.
    var followPitch: Bool = true

    static let bpmRange: ClosedRange<Double> = 1...10
    static let keyStepsRange: ClosedRange<Int> = 0...3
}

/// The Matching smart crate's rule (Daniel, 2026-11-17: "songs with the
/// same key (or one above / below) and same bpm (plus minus 2–3 bpm) of
/// the currently playing song"). Pure, so tested.
enum TrackMatching {
    /// How far the crate looks: every track, in practice.
    private static let scanLimit: UInt32 = 200_000

    /// What the crate looks through: the collection, and the other apps'
    /// libraries the sidebar shows. A track joins the collection when Dub
    /// first plays it, so the collection alone only ever offered what had
    /// been played before (2026-12-25: 385 of 2 646).
    static func pool(in library: DubLibrary, sources: [ImportedSourceKind]) throws -> [LibraryTrack] {
        var tracks = try library.listTracks(limit: scanLimit, offset: 0)
        var known = Set(tracks.map(\.id))
        for source in sources {
            tracks += try library.listTracksBySource(source: source.sourceTag, limit: scanLimit, offset: 0)
                .filter { known.insert($0.id).inserted }
        }
        return tracks
    }

    /// The tracks whose file Dub has looked for and not found.
    static func missing(in library: DubLibrary) throws -> Set<String> {
        Set(try library.missingTracks(limit: scanLimit).map(\.id))
    }

    /// Where `track` ranks against `ref`, or `nil` when it isn't a match:
    /// key distance first, then how near its tempo is.
    static func rank(
        bpm: Double?, key: String?, id: String, against ref: MatchReference,
        window: MatchWindow = MatchWindow()
    ) -> (keyDistance: Int, bpmDelta: Double)? {
        guard !ref.onDecks.contains(id), let bpm, bpm > 0, let k = CamelotKey(key) else { return nil }
        let distance = ref.key.distance(to: k)
        let delta = (window.halfDouble ? [bpm, bpm * 2, bpm / 2] : [bpm])
            .map { abs($0 - ref.bpm) }.min() ?? .infinity
        guard distance <= window.keySteps, delta <= window.bpm + 1e-9 else { return nil }
        return (distance, delta)
    }

    /// The tracks that match, best first.
    static func matches(
        _ tracks: [LibraryTrack], against ref: MatchReference, window: MatchWindow = MatchWindow()
    ) -> [LibraryTrack] {
        tracks
            .compactMap { t in
                rank(bpm: t.bpm, key: t.key, id: t.id, against: ref, window: window).map { (t, $0) }
            }
            .sorted { a, b in
                a.1.keyDistance != b.1.keyDistance
                    ? a.1.keyDistance < b.1.keyDistance : a.1.bpmDelta < b.1.bpmDelta
            }
            .map(\.0)
    }
}

/// The one song the playing deck suggests: out of what the Matching crate
/// lists for that deck's track, the one to try first.
struct MatchSuggestion: Equatable {
    /// The track playing, which it goes with.
    let playingId: String
    let trackId: String
    /// Title · artist, as the library lists them.
    let label: String

    /// The crate says what matches; of those, songs nearest the playing
    /// track's own genre come first — a roots tune at the tempo and in the
    /// key of a house record is a match on paper only — and the crate's
    /// order decides between equals. What has gone out already tonight, and
    /// what `usable` refuses, is not offered.
    static func best(
        of tracks: [LibraryTrack], for ref: MatchReference, window: MatchWindow,
        played: Set<String>, usable: (LibraryTrack) -> Bool
    ) -> MatchSuggestion? {
        let own = genres(tracks.first { $0.id == ref.trackId }?.genre)
        let offered = TrackMatching.matches(tracks, against: ref, window: window)
            .filter { !played.contains($0.id) && usable($0) && !label(of: $0).isEmpty }
        // `min` keeps the first of equals, which is the crate's order.
        let pick = offered.min { distance(own, genres($0.genre)) < distance(own, genres($1.genre)) }
        return pick.map { MatchSuggestion(playingId: ref.trackId, trackId: $0.id, label: label(of: $0)) }
    }

    /// A genre field as the genres in it: DJs keep several in one, the main
    /// one first ("Reggae - Modern", "Hip-Hop/Rap").
    static func genres(_ field: String?) -> [String] {
        (field ?? "").replacingOccurrences(of: " - ", with: "/").lowercased()
            .split(whereSeparator: { "/,;|".contains($0) })
            .map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    /// 0 the same main genre, 1 one in common, 2 nothing.
    private static func distance(_ a: [String], _ b: [String]) -> Int {
        guard let main = a.first, let other = b.first else { return 2 }
        return main == other ? 0 : Set(a).isDisjoint(with: b) ? 2 : 1
    }

    private static func label(of track: LibraryTrack) -> String {
        [track.title, track.artist].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

/// A sidebar key: walk the playlists, or open / close the folder.
enum LibrarySidebarStep: Equatable {
    case move(next: Bool)
    case fold(open: Bool)
}

/// A mapped sidebar key; LibraryView consumes it. The token makes two
/// presses in a row two changes.
struct LibrarySidebarRequest: Equatable {
    let step: LibrarySidebarStep
    var steps = 1
    let token: UUID
}

final class LibraryAppModel: ObservableObject {

    /// The track playing now, for the Matching smart crate. Kept when the
    /// decks stop, so the crate doesn't empty between two tracks.
    @Published var matchReference: MatchReference? = nil

    /// How wide the Matching crate looks, from Preferences ▸ Browsing.
    @Published var matchWindow: MatchWindow = LibraryAppModel.loadMatchWindow() {
        didSet {
            UserDefaults.standard.set(matchWindow.bpm, forKey: "dub.matchingBpm")
            UserDefaults.standard.set(matchWindow.keySteps, forKey: "dub.matchingKeySteps")
            UserDefaults.standard.set(matchWindow.halfDouble, forKey: "dub.matchingHalfDouble")
            UserDefaults.standard.set(matchWindow.followPitch, forKey: "dub.matchingFollowPitch")
        }
    }

    private static func loadMatchWindow() -> MatchWindow {
        let d = UserDefaults.standard
        var w = MatchWindow()
        if d.object(forKey: "dub.matchingBpm") != nil {
            w.bpm = min(max(d.double(forKey: "dub.matchingBpm"), MatchWindow.bpmRange.lowerBound),
                        MatchWindow.bpmRange.upperBound)
        }
        if d.object(forKey: "dub.matchingKeySteps") != nil {
            w.keySteps = min(max(d.integer(forKey: "dub.matchingKeySteps"), 0),
                             MatchWindow.keyStepsRange.upperBound)
        }
        w.halfDouble = d.bool(forKey: "dub.matchingHalfDouble")
        w.followPitch = d.object(forKey: "dub.matchingFollowPitch") as? Bool ?? w.followPitch
        return w
    }

    /// The mapped sidebar keys (`⌘⇧` arrows by default).
    @Published var sidebarRequest: LibrarySidebarRequest? = nil

    /// The mapped "jump to search" key, bumped per press; LibraryView
    /// puts the cursor in its search field on each change.
    @Published var searchFocusRequest: Int = 0

    /// The mapped next / previous track key; LibraryView consumes it.
    @Published var browseRequest: LibraryBrowseRequest? = nil

    /// `true` once `library.openDefault()` has succeeded. Drives
    /// the browser's "Open library" affordance — until this flips,
    /// the LibraryView shows a one-shot "preparing library…"
    /// placeholder rather than a blank list (which a DJ would read
    /// as "Dub forgot everything").
    @Published var libraryIsOpen: Bool = false

    /// A click on the song a deck suggests. LibraryView opens the
    /// Matching crate and selects the song there.
    @Published var revealTrackRequest: LibraryRevealRequest? = nil

    /// Total canonical-track count, refreshed after every import.
    /// Browser footer reads this directly.
    @Published var libraryTrackCount: UInt64 = 0

    /// Most recent import outcome, surfaced in the LibraryView
    /// footer for ~5 s after an import-folder run completes.
    /// `nil` while no import has run this session.
    @Published var lastImportSummary: LibraryImportSummary? = nil

    /// U-15's quiet channel: the last informational notice — an analysis
    /// that failed, a row whose file has gone, files an import skipped —
    /// shown as a line in the footer for a few seconds and never as the
    /// banner. `nil` when nothing is being said.
    @Published var lastNotice: String? = nil

    /// Songs whose key is being heard again (`renewOldKeys`), still to go.
    @Published var keysToHear = 0

    /// `true` while an import is in progress. Drives the
    /// browser's progress indicator and disables the
    /// "Import Folder…" button to prevent overlapping runs (the
    /// importer is safe to run twice but the UX is confusing).
    @Published var libraryImportInProgress: Bool = false

    /// M11d.3 — per-volume reachability cache. The LibraryView
    /// reads this to drive the missing-file indicator without a
    /// `FileManager.fileExists` round-trip per visible row. Keys
    /// are mount paths (e.g. `"/"`, `"/Volumes/Touring SSD"`);
    /// values are `true` when the mount point is a directory
    /// that currently exists, `false` when it does not. A track
    /// is missing iff its primary volume's mount point is absent
    /// from the cache (no recorded answer yet) or maps to
    /// `false`. Recomputed on a coarse cadence in
    /// `refreshVolumeReachability()` rather than per-keystroke
    /// or per-frame.
    @Published var volumeReachability: [String: Bool] = [:]

    /// M11d.4 — count of canonical tracks whose every
    /// `track_files` row has been flagged as missing by the
    /// background scanner. Drives the LibraryView footer:
    /// `247 tracks missing. Click to relocate.` Refreshed by
    /// the scanner after each batch and after a Relocate run.
    @Published var missingTrackCount: UInt64 = 0

    /// M11c.1 — analysis-completion generation counter. Bumped
    /// every time `ensureTrackAnalyzed` or `analyzeTracks` finishes
    /// a *successful* per-track analysis, regardless of whether
    /// the analyzer actually placed a grid or a key (silence and
    /// non-musical input still flip `analysis_cache.analyzed_at`
    /// and so still need a LibraryView refresh to un-dim the row).
    /// Failed analyses **do not** bump the counter — `analyze_track`
    /// writes nothing to the library on failure, so a failure-
    /// triggered refresh would just repaint identical rows.
    /// LibraryView observes this via `.onChange` and re-runs
    /// `refreshTracks()` so the BPM badge / dim-state on the
    /// affected rows lands without a per-row push channel. A single
    /// counter is enough because the work happens on a background
    /// actor; the LibraryView's debounced refresh path collapses
    /// bursts.
    @Published var analysisGeneration: UInt64 = 0

    /// The following grid (alpha) is switched on, so a track's saved
    /// tempo map is what its deck plays — and the BPM column shows a
    /// moving grid in `DubColor.gridMoving`. Off, the decks play even
    /// grids and the column says nothing of the saved maps.
    @Published var movingGridsShown: Bool = false

    /// Tracks played since Dub started — thirty seconds or more on a
    /// deck (`PlayedTally`). Their rows are dimmed, so the DJ sees what
    /// has already gone out tonight. Not kept across a restart.
    @Published var playedThisSession: Set<String> = []

    /// M11c.1 — immediate row patch for the LibraryView BPM / key /
    /// dim-state columns. Emitted alongside `analysisGeneration`
    /// so the browser can update the affected row before the async
    /// listing refetch completes.
    @Published var libraryRowAnalysisUpdate: LibraryRowAnalysisUpdate?

    /// M11c.1 — count of analyses currently in flight, batch or
    /// not. Drives the spinner-vs-quiescent decision on the
    /// LibraryView footer ("any work happening at all?") and, with
    /// no batch running, U-14's quiet "Analyzing 1 track…" line. NOT
    /// the right value for "N of M" progress — analyses inside
    /// `analyzeTracks` run serially, so this counter is at most 1
    /// for the duration of a batch even when 200 tracks are
    /// queued. Use `analysisBatchCompleted` for the visible "N of
    /// M" line. It is a count and not a flag on purpose (C-28): two
    /// deck loads, or a deck load during a batch, overlap.
    @Published var analysisInFlightCount: UInt32 = 0

    /// Committed rip sessions for the "Real Records" node (M26b,
    /// R-44), newest first. Lives here rather than on
    /// `WaveformAppModel` for this file's whole reason for existing:
    /// a browser refresh must not invalidate the performance surface.
    @Published var pastRips: [RipPastSessionUi] = []
    @Published var pastRipsLoading: Bool = false

    /// M11c.1 — number of tracks already processed in the current
    /// batch (post-fix for the "Analyzing 5 of 5…" bug where the
    /// view tried to derive `done` from `analysisInFlightCount`).
    /// Incremented after each track in `analyzeTracks` finishes —
    /// success or failure both count, because the user-visible
    /// thing is "how much of the batch is left". Reset to 0 when
    /// the batch starts; the deferred cleanup also zeroes it when
    /// the batch ends.
    @Published var analysisBatchCompleted: UInt32 = 0

    /// M11c.1 — total tracks queued for the current batch-analyze
    /// run. The view renders `"Analyzing \(analysisBatchCompleted
    /// + 1) of \(analysisBatchTotal)…"` while the batch is live.
    /// `0` when no batch is active (single-deck-load analyses
    /// fire through `ensureTrackAnalyzed` and don't show a batch
    /// progress line).
    @Published var analysisBatchTotal: UInt32 = 0

    /// M11d.4 — `true` while a Relocate run is in progress.
    /// Drives the Relocate sheet's progress indicator and
    /// disables the "Match Folder…" button.
    @Published var relocateInProgress: Bool = false

    /// M11d.4 — number of missing tracks that found a match on
    /// the last Relocate run. Surfaced in the Relocate sheet
    /// post-run.
    @Published var lastRelocateMatches: UInt32 = 0

    /// M11d.4 — number of missing tracks left unmatched after
    /// the last Relocate run (i.e. the user must point Dub at a
    /// different folder, or the file is truly gone).
    @Published var lastRelocateUnmatched: UInt32 = 0

    /// M11d-next — user-created Dub crates (PRD §8.5.1), flat list
    /// ordered case-insensitively by name (the FFI sorts). Drives
    /// the sidebar's "Dub Crates" section. Refreshed on library
    /// open and after every crate mutation (create / rename /
    /// delete / add / remove / reorder) by `reloadCrates()`.
    @Published var crates: [LibraryCrate] = []

    /// M11d-next — bumped whenever a crate's *membership or order*
    /// changes (add / remove / reorder). LibraryView observes this
    /// via `.onChange` and re-runs `refreshTracks()` so a crate
    /// that's currently selected reflects the edit immediately,
    /// without a per-crate push channel. The crate *list* itself
    /// (names / counts) is observed directly through `crates`.
    @Published var crateContentGeneration: UInt64 = 0

    /// Imported-source nodes (Serato / Traktor / iTunes) for the
    /// sidebar's "Imported Sources" section, one per source that has
    /// data (or, once Preferences toggles land, is enabled). Each
    /// carries its track count + flat crate tree. Refreshed on library
    /// open and after every source import by
    /// `WaveformAppModel.reloadImportedSources()`.
    @Published var importedSources: [ImportedSourceGroup] = []

    /// The playlists the last read of a source gave a new id, old to new
    /// (`SidebarFolding.renumbered`), for whoever holds on to one.
    @Published var importedCrateMoves: [Int64: Int64] = [:]

    /// v8 — the last user-owned per-track attribute change (star
    /// rating, colour label).
    ///
    /// This used to be a bare generation counter, and `LibraryView`
    /// answered it with `refreshTracks(preserveSelection:)` — a full
    /// re-fetch of every row over FFI, a re-sort, and a rebuild of the
    /// whole table, to repaint one swatch. Clicking a colour took about
    /// a second to land. Carrying *which* row changed lets the view
    /// patch that row in place, the same way `applyAnalysisUpdate` does.
    @Published var rowAttributePatch: LibraryRowAttributePatch?

    /// v8 — the occupied favourite-playlist slots (sparse, 0–7), backing
    /// the quick-access strip above the library. Refreshed on library
    /// open, after every favourite pin / clear and with the imported
    /// sources, whose playlists they point at by id, by
    /// `WaveformAppModel.reloadFavoriteSlots()`.
    @Published var favoriteSlots: [LibraryFavoriteSlot] = []
}

/// One user-owned per-track attribute change, pushed to the browser so
/// it can patch a single row instead of re-fetching the listing.
struct LibraryRowAttributePatch: Equatable {
    enum Attribute: Equatable {
        case rating(Int32?)
        case color(String?)
    }

    let trackId: String
    let attribute: Attribute
    /// Makes two identical changes distinct, so setting the same colour
    /// twice still publishes.
    let token: UUID
}

/// What is folded in the library sidebar (Daniel, 2026-11-16: "library
/// left needs more folding options … sections should be collapsible").
///
/// Three kinds of fold, one set of keys, persisted as one string so it
/// survives a relaunch:
/// - a **section** (Library, Smart Crates, Dub Crates, Imported Sources,
///   Real Records) — open until folded;
/// - an **imported source** (Serato, Traktor, Apple Music …) — open
///   until folded;
/// - a **folder** inside a source (an Apple Music playlist folder, a
///   Traktor folder) — **folded until opened**: a big iTunes library is
///   dozens of folders, and showing every playlist in every one buried
///   the rest of the sidebar.
///
/// Folders are keyed by their source and the names on the path down to
/// them, not by row id: a rescan re-imports the tree, and the folds
/// should survive it.
struct SidebarFolding: Equatable {
    private(set) var keys: Set<String>

    init(raw: String = "") {
        keys = Set(raw.split(separator: "\n").map(String.init))
    }

    var raw: String { keys.sorted().joined(separator: "\n") }

    static func sectionKey(_ heading: String) -> String { "section:" + heading.lowercased() }
    static func sourceKey(_ kind: ImportedSourceKind) -> String { "source:" + kind.rawValue }
    static func folderKey(_ kind: ImportedSourceKind, path: [String]) -> String {
        "folder:" + kind.rawValue + ":" + path.joined(separator: "\u{1F}")
    }

    func isSectionFolded(_ heading: String) -> Bool { keys.contains(Self.sectionKey(heading)) }
    func isSourceFolded(_ kind: ImportedSourceKind) -> Bool { keys.contains(Self.sourceKey(kind)) }
    /// Folders start folded: the key marks one the DJ opened.
    func isFolderOpen(_ kind: ImportedSourceKind, path: [String]) -> Bool {
        keys.contains(Self.folderKey(kind, path: path))
    }

    mutating func toggleSection(_ heading: String) { toggle(Self.sectionKey(heading)) }
    mutating func toggleSource(_ kind: ImportedSourceKind) { toggle(Self.sourceKey(kind)) }
    mutating func toggleFolder(_ kind: ImportedSourceKind, path: [String]) {
        toggle(Self.folderKey(kind, path: path))
    }

    /// Open what hides an imported playlist: the section, its source and
    /// every folder above it. The playlist's own fold is left alone.
    mutating func open(to crateId: Int64, in crates: [LibraryImportedCrate], kind: ImportedSourceKind) {
        let byId = Dictionary(crates.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        guard let path = Self.path(to: crateId, in: byId) else { return }
        let above = path.dropLast()
        openSection("Imported Sources")
        keys.remove(Self.sourceKey(kind))
        for depth in above.indices { keys.insert(Self.folderKey(kind, path: Array(above[...depth]))) }
    }

    /// The names from the source's root down to this node.
    private static func path(to crateId: Int64, in byId: [Int64: LibraryImportedCrate]) -> [String]? {
        guard var at = byId[crateId] else { return nil }
        var path = [at.name]
        // As many steps as there are rows, so a damaged tree cannot hang it.
        for _ in 0..<byId.count {
            guard let up = at.parentId.flatMap({ byId[$0] }) else { break }
            path.insert(up.name, at: 0)
            at = up
        }
        return path
    }

    /// Reading a source again writes its tree anew, every row under a new
    /// id: the old id of each playlist still there, to its new one.
    static func renumbered(
        from old: [ImportedSourceGroup], to new: [ImportedSourceGroup]
    ) -> [Int64: Int64] {
        var moves: [Int64: Int64] = [:]
        for group in old {
            guard let now = new.first(where: { $0.kind == group.kind }) else { continue }
            let was = Dictionary(group.crates.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            let byId = Dictionary(now.crates.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            var ids: [[String]: Int64] = [:]
            for crate in now.crates {
                guard let path = path(to: crate.id, in: byId), ids[path] == nil else { continue }
                ids[path] = crate.id
            }
            for crate in group.crates where byId[crate.id] == nil {
                moves[crate.id] = path(to: crate.id, in: was).flatMap { ids[$0] }
            }
        }
        return moves
    }

    mutating func openSection(_ heading: String) { keys.remove(Self.sectionKey(heading)) }

    private mutating func toggle(_ key: String) {
        if keys.contains(key) { keys.remove(key) } else { keys.insert(key) }
    }

    /// One row of an imported source's tree as the sidebar draws it.
    struct Node {
        let crate: LibraryImportedCrate
        let depth: Int
        /// The names from the source's root down to this node.
        let path: [String]
        let hasChildren: Bool
        let isOpen: Bool
        /// The playlists under a folder, nested folders' included — what
        /// its counter shows, since a folder holds playlists, not tracks
        /// (Daniel, 2026-11-16). 0 for a playlist.
        let playlistCount: Int

        /// What the row's counter says: a folder with no tracks of its
        /// own counts its playlists; anything holding tracks (a playlist,
        /// or a Serato crate with sub-crates) counts its tracks.
        var count: (value: Int, isPlaylists: Bool) {
            hasChildren && crate.trackCount == 0
                ? (playlistCount, true) : (Int(crate.trackCount), false)
        }
    }

    /// An imported source's tree (flat list + `parentId`, document
    /// order) as the rows to draw: depth-first, each folder's children
    /// under it — and only under an open folder.
    func visibleNodes(
        _ crates: [LibraryImportedCrate], kind: ImportedSourceKind
    ) -> [Node] {
        var children: [Int64: [LibraryImportedCrate]] = [:]
        var roots: [LibraryImportedCrate] = []
        for c in crates {
            if let parent = c.parentId { children[parent, default: []].append(c) } else { roots.append(c) }
        }
        var playlists: [Int64: Int] = [:]
        func countPlaylists(_ c: LibraryImportedCrate) -> Int {
            if let known = playlists[c.id] { return known }
            let kids = children[c.id] ?? []
            let n = kids.reduce(0) { $0 + ((children[$1.id] ?? []).isEmpty ? 1 : countPlaylists($1)) }
            playlists[c.id] = n
            return n
        }
        var out: [Node] = []
        func visit(_ c: LibraryImportedCrate, _ depth: Int, _ above: [String]) {
            let path = above + [c.name]
            let kids = children[c.id] ?? []
            let open = !kids.isEmpty && isFolderOpen(kind, path: path)
            out.append(Node(
                crate: c, depth: depth, path: path, hasChildren: !kids.isEmpty, isOpen: open,
                playlistCount: countPlaylists(c)))
            guard open else { return }
            for child in kids { visit(child, depth + 1, path) }
        }
        for root in roots { visit(root, 0, []) }
        return out
    }
}
