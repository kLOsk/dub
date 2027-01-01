//! The `Library` struct: a typed handle to the Dub SQLite database
//! plus the small surface of M11a-shipping operations (open / migrate
//! / volume registration). M11b–M11f will grow this surface with the
//! fingerprint cache, file registration, metadata-source writes,
//! crate management, browser queries, and exporters.
//!
//! ## Threading
//!
//! `Library` owns a single `rusqlite::Connection`. It is **not**
//! `Sync`; the M11d browser will hold one connection on the UI
//! thread (read-only `SELECT`s) and a second connection on the
//! background importer thread. WAL mode (set in `schema::open_and_migrate`)
//! means the two connections don't block each other for normal use.
//!
//! Audio-thread access is forbidden — the database is on disk and
//! every operation can block on I/O. The engine never touches the
//! library directly; the Apple shell / CLI reads the library and
//! hands `Arc<Track>` snapshots to the engine via the existing
//! load path (PRD §6.4).

use std::path::{Path, PathBuf};

use dub_fingerprint::Fingerprint;
use rusqlite::{params, Connection, OptionalExtension};

use crate::backup::{back_up, BackupReason};
use crate::columns::{ColumnSet, ColumnValue};
use crate::error::{LibraryError, Result};
use crate::history::HistoryWrite;
use crate::paths::default_library_db_path;
use crate::schema::{on_disk_version, open_and_migrate, SCHEMA_VERSION};
use crate::volumes::{self, DiscoveredVolume};

/// Normalise an optional metadata string: trim whitespace, return
/// `None` when the result is empty. Matches the schema's
/// "absent = NULL, not empty string" convention so a downstream
/// `COALESCE(artist, ...)` chain doesn't accidentally pick an
/// empty string as a real value.
fn nonempty(s: Option<&str>) -> Option<&str> {
    s.and_then(|v| {
        let t = v.trim();
        if t.is_empty() {
            None
        } else {
            Some(v.trim())
        }
    })
}

/// Map a `crates` write error to a typed [`LibraryError`]. A
/// `UNIQUE (parent_crate_id, name)` violation becomes
/// [`LibraryError::CrateNameConflict`] so the UI can show a friendly
/// message; everything else passes through as a generic `Sqlite`
/// error tagged with `context`.
fn map_crate_constraint(e: rusqlite::Error, name: &str, context: &'static str) -> LibraryError {
    if let rusqlite::Error::SqliteFailure(err, _) = &e {
        if err.code == rusqlite::ErrorCode::ConstraintViolation {
            return LibraryError::CrateNameConflict {
                name: name.to_string(),
            };
        }
    }
    LibraryError::sqlite(context, e)
}

/// One row returned by [`Library::list_files_for_scan`] for the
/// M11d.4 background missing-files scanner. The scanner reads the
/// rows, calls `access()` per absolute path, and feeds the result
/// back into [`Library::mark_file_state`].
#[derive(Debug, Clone, PartialEq)]
pub struct FileScanRow {
    /// Primary key of the `track_files` row. Re-used by
    /// `mark_file_state` to address the same row without
    /// re-resolving by `(volume_uuid, relative_path)`.
    pub file_id: i64,
    /// Canonical track this file belongs to.
    pub track_id: String,
    /// Volume the file lives on.
    pub volume_uuid: String,
    /// Volume-relative path.
    pub relative_path: String,
    /// Current `is_missing` flag. The scanner uses this to skip
    /// no-op writes when the verdict hasn't changed.
    pub was_missing: bool,
    /// `volumes.last_known_mount_point` joined-in for caller
    /// convenience. `None` means the volume itself is offline,
    /// in which case the scanner treats the row as missing
    /// without paying a `stat()` syscall.
    pub mount_point: Option<String>,
}

/// One row returned by [`Library::list_missing_tracks`] for the
/// M11d.4 Relocate panel. Carries the identity signals the matcher
/// uses to confirm a candidate file on the user-supplied directory
/// matches one of the missing tracks: fingerprint, duration, and
/// the original filename.
#[derive(Debug, Clone, PartialEq)]
pub struct MissingTrack {
    /// Canonical track UUID.
    pub track_id: String,
    /// `fingerprints.id` for [`Library::load_fingerprint`].
    pub fingerprint_id: i64,
    /// Original track duration in milliseconds. Matcher uses
    /// `|cand.duration - track.duration| < 200 ms` (mirrors
    /// PRD §8.1 dedupe threshold).
    pub duration_ms: u32,
    /// The relative path the track was last seen at, if any.
    /// Useful UX context for the Relocate panel.
    pub last_relative_path: Option<String>,
    /// Just the basename of `last_relative_path` for filename
    /// matching. Cached at SELECT-time so the Apple side doesn't
    /// parse paths twice.
    pub last_filename: Option<String>,
}

/// Missing tracks by why they are missing. See [`Library::split_missing`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MissingSplit {
    /// The file is gone from a drive that is plugged in.
    pub gone: Vec<String>,
    /// The track has a file on a drive that is not plugged in.
    pub unplugged: Vec<String>,
    /// Those drives, by name.
    pub drives: Vec<String>,
}

/// One row in the M11d browser's track list. The PRD §8.1
/// priority chain (`serato > rekordbox > traktor > id3 > filename`)
/// is baked in at the SELECT level via COALESCE so the browser
/// doesn't have to reimplement the chain. All five sources are
/// joined; `traktor` is populated by the M12b NML importer, `id3`
/// and `filename` by the M11c folder importer, and the `serato` /
/// `rekordbox` slots light up once those importers land — a source
/// with no row simply contributes NULL and the COALESCE skips it.
///
/// **Per-column carve-outs.** `year` deviates and is filename-first
/// because the `[YYYY]` filename tail is more reliable than ID3
/// year in DJ-rip-naming conventions (file-format-stamped year,
/// not ripper-stamped). The deviation is documented per-field.
///
/// **Junk ID3 titles** (PRD §8.4: `Track 01`, `Unknown`, blogspot
/// noise, …) are not yet filtered at display time. When the user
/// has junk ID3 titles, the browser will show the junk title
/// instead of falling through to the filename source. A future
/// patch will register an `is_junk_title` SQL scalar function so
/// the COALESCE skips junk verbatim-preserved ID3 titles per
/// §8.1's "preserved verbatim" rule.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackRow {
    /// Canonical UUID from `tracks.id`.
    pub id: String,
    /// Display title. PRD §8.1 priority: id3 source preferred over
    /// filename source. Falls through to filename when ID3 row has
    /// no title.
    pub title: Option<String>,
    /// Display artist. PRD §8.1 priority: id3 source preferred over
    /// filename source. Falls through to filename when ID3 row has
    /// no artist.
    pub artist: Option<String>,
    /// Album (id3 source).
    pub album: Option<String>,
    /// Genre (id3 source).
    pub genre: Option<String>,
    /// Year (filename source preferred over id3; the filename
    /// `[YYYY]` tail is the more reliable signal in DJ-rip-naming
    /// conventions).
    pub year: Option<i32>,
    /// BPM from the active beat grid (`track_beatgrids` where
    /// `is_active = 1`). Honours PRD §8.3 priority: an imported
    /// Serato / rekordbox / Traktor grid wins over the auto grid;
    /// the auto grid wins over nothing. `None` for tracks that
    /// Until the track has a grid, the BPM a DJ library carries (Apple
    /// Music's BPM field above all): an Apple Music library read for the
    /// first time otherwise showed no tempo at all (Daniel, 2026-11-18).
    /// A file's own ID3 TBPM still never shows: whatever tool last wrote
    /// it, nobody vouched for it. Display and the Matching crate only:
    /// the deck binds to `track_beatgrids`, never to this number. `None`
    /// when neither exists; the browser renders an em-dash.
    pub bpm: Option<f64>,
    /// Musical key from the active row of `track_keys` (M11c.2).
    /// Always Camelot when present (e.g. `8B`); the per-source
    /// original notation is preserved in
    /// `track_keys.original_notation` for export round-trip but
    /// is **not** what the browser displays. `None` for tracks
    /// that have never been analysed (M11c.2 onward). The
    /// browser renders `None` as an em-dash; ID3 `TKEY` is **not**
    /// used as a fallback because it would break the
    /// "unanalysed = no key shown" visual contract.
    pub key: Option<String>,
    /// Duration in milliseconds, from `tracks.duration_ms`.
    ///
    /// `0` means "unknown yet". M11c.4 imports are metadata-only:
    /// fresh rows keep `tracks.duration_ms = NULL` until first
    /// deck-load analysis attaches the fingerprint and measured
    /// duration. The browser must still list those rows.
    pub duration_ms: u32,
    /// Comma-separated canonical version-tokens (filename source
    /// preferred). `None` when no tokens were detected.
    pub version_tokens: Option<String>,
    /// `Some(other_track_id)` when this row has a sibling-version
    /// link per §8.1 dedupe. Drives the M11d.3 potential-duplicate
    /// indicator.
    pub potential_duplicate_id: Option<String>,
    /// Free-form per-track comment from `track_metadata_source.
    /// comment` (id3 source today; M11e+ importers add Serato /
    /// Traktor / rekordbox comment fields under their own sources
    /// and we'll switch to COALESCE once the priority is settled).
    /// `None` when the file carries no comment frame, which is
    /// common for DJ rips. Surfaced in the M11d.5 LibraryView
    /// rebuild so DJs can read the per-track notes Mixed In Key
    /// / Lexicon / hand-written tooling stamps in there (cue
    /// timestamps, version hints, "energy 7", etc).
    pub comment: Option<String>,
    /// Composer (`TCOM` ID3 / equivalent). id3 source only in v1.
    pub composer: Option<String>,
    /// Track number (`TRCK` ID3 / equivalent). id3 source only in
    /// v1. `None` when the tag is absent.
    pub track_number: Option<i32>,
    /// Origin source — `"filesystem"` for M11c-imported rows;
    /// `"serato"` / `"traktor"` / `"rekordbox"` / `"itunes"` for
    /// future M11e+ importers. Synthesised from the per-source
    /// metadata-row `source` column.
    pub source: String,
    /// Volume UUID of the most-recently-confirmed file row for
    /// this track. `None` only for tracks with no `track_files`
    /// row (a state the importer never produces but a hand-
    /// inserted row could). The M11d.3 browser uses this to
    /// drive the missing-file glyph via a per-volume reachability
    /// cache — checking 5 volumes is cheap; checking 5 000 files
    /// per refresh would not be.
    pub primary_volume_uuid: Option<String>,
    /// Last-known mount point of the primary volume. Combined
    /// with `primary_relative_path` to reconstruct an absolute
    /// path on the Apple side without a per-row FFI round-trip.
    /// `None` when the volume is currently unmounted (the
    /// `volumes.last_known_mount_point` schema column is
    /// nullable for exactly this reason).
    pub primary_volume_mount_point: Option<String>,
    /// Volume-relative path of the primary file. Combined with
    /// `primary_volume_mount_point` to reconstruct the absolute
    /// path the browser drags / Space-loads.
    pub primary_relative_path: Option<String>,
    /// `true` once auto-analysis (M11c.1) has run against this
    /// track's fingerprint, regardless of whether a grid was
    /// found. Derived from `analysis_cache.analyzed_at IS NOT NULL`
    /// in the SELECT below. Drives the M11c.1 browser dimming:
    /// unanalyzed rows render at reduced opacity; analyzed rows
    /// render at full opacity even when the analyser declined to
    /// place a grid (silence stems, ambient pieces). Imported
    /// grids (M11e Serato/Traktor/rekordbox) also flip this flag
    /// because the importer writes `analysis_cache.has_active_grid
    /// = 1` for the fingerprint as it lands the imported grid.
    pub is_analyzed: bool,
    /// `true` when at least two `track_keys` rows for this track
    /// hold non-equivalent Camelot families per the relative-major-
    /// aware predicate in `dub_spectral::camelot_keys_disagree`
    /// (PRD §8.3.2). Two sources that round to the same Camelot
    /// *number* — e.g. C major (8B) vs A minor (8A) — are not
    /// flagged (legitimate K-K template ambiguity). Parallel
    /// disagreements — e.g. C major (8B) vs C minor (5A) — are.
    /// In M11c.2 only the `auto` source writes; this flag will
    /// always be `false` until M11e (Serato importer) lands a
    /// second source. The plumbing ships now so M11e is a pure
    /// data-load milestone with no UI changes required.
    pub key_disagreement: bool,
    /// M11d.7: locked grids skip auto re-analysis on reload.
    pub grid_locked: bool,
    /// M11d.7: LSQ drift slope (ms/min) for the ⚠ indicator.
    pub grid_drift_quality: Option<f32>,
    /// Star rating 0–5 (v8). The DJ's own `tracks.user_rating` if set,
    /// else the highest-priority imported per-source rating (iTunes
    /// today). `None` when neither exists. The browser renders it as a
    /// clickable star column.
    pub rating: Option<i32>,
    /// User colour label (v8) — a palette token or `#RRGGBB` from
    /// `tracks.color`. `None` when unset. The browser tints the row
    /// background with it.
    pub color: Option<String>,
    /// `true` when the active grid is an app's and disagrees with Dub's own
    /// analysis by more than [`BPM_DISAGREEMENT_FRACTION`] in tempo or
    /// [`ANCHOR_DISAGREEMENT_SECS`] in downbeat phase (PRD §8.3).
    /// Drives the ⚠ in the BPM column — the at-a-glance form of what
    /// the per-source `{source}_bpm` columns spell out. Always `false`
    /// until the track is analysed, and on a grid set in Dub.
    pub bpm_disagreement: bool,
    /// The kind of the track's saved tempo map (schema v11) —
    /// `"followed"` when its grid follows a band — or `None` for an even
    /// grid. The browser colours a moving grid's BPM by it.
    pub tempo_map_kind: Option<String>,
    /// The band's tempo range across the saved map, for the BPM tooltip.
    pub tempo_bpm_min: Option<f64>,
    /// See [`Self::tempo_bpm_min`].
    pub tempo_bpm_max: Option<f64>,
    /// Cells for the configurable columns (PRD §8.5.3.1), in the
    /// order of the [`Library`]'s active [`ColumnSet`]. Empty — and
    /// free — until the user switches a column on.
    pub extras: Vec<ColumnValue>,
}

/// One Played Into aggregate row (M11d-history): a track the DJ
/// has handed over to from the queried track, with how often and
/// how recently.
#[derive(Debug, Clone)]
pub struct TransitionStat {
    /// The other side of the transition edge.
    pub track: TrackRow,
    /// How many handovers recorded for this pair.
    pub count: u32,
    /// Unix-millis of the most recent one.
    pub last_played_ms: i64,
}

/// One session set-list row (M11d-history): a track played this
/// session plus the edge it was mixed in from, when one was
/// recorded.
#[derive(Debug, Clone)]
pub struct SessionPlay {
    /// The played track.
    pub track: TrackRow,
    /// Unix-millis of the track's first `play_start` this session.
    pub first_played_ms: i64,
    /// Display title of the most recent `transition_in` source
    /// this session, for the "← from <track>" annotation.
    pub from_track_title: Option<String>,
}

/// Sort columns the M11d.2 browser table header can drive.
///
/// Constrained to an enum (rather than an open string) so user
/// input never reaches the SQL string — only the `sql_column`
/// helper below maps an enum variant to a column expression.
/// Every variant resolves to a column that exists in
/// `TRACK_ROW_SELECT` so SQLite's planner picks it up without a
/// re-prepare on each direction toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackSortKey {
    /// `tracks.created_at` — the natural "import order" sort.
    /// Default in [`Library::list_tracks`].
    CreatedAt,
    /// Display title. id3 source preferred over filename per PRD
    /// §8.1; expression matches the COALESCE chain in
    /// `TRACK_ROW_SELECT` so SQLite reuses the prepared statement
    /// across direction flips.
    Title,
    /// Display artist. id3 source preferred over filename per PRD
    /// §8.1.
    Artist,
    /// Album name (id3 source).
    Album,
    /// BPM from the active beat grid (`track_beatgrids` where
    /// `is_active = 1`). `None` BPMs sort last in both directions.
    Bpm,
    /// Duration in milliseconds.
    Duration,
    /// Year (filename source preferred over id3).
    Year,
    /// Composer (id3 source).
    Composer,
    /// Track number (id3 source).
    TrackNumber,
}

impl TrackSortKey {
    /// SQL column expression for this sort key. Every value is
    /// either a stable canonical column or the same COALESCE
    /// chain that `TRACK_ROW_SELECT` exposes — keeping the
    /// expressions identical means SQLite's expression cache can
    /// re-use the prepared statement across direction flips.
    fn sql_column(self) -> &'static str {
        match self {
            Self::CreatedAt => "t.created_at",
            Self::Title => "COALESCE(sr.title, rb.title, tr.title, it.title, i3.title, fn.title)",
            Self::Artist => {
                "COALESCE(sr.artist, rb.artist, tr.artist, it.artist, i3.artist, fn.artist)"
            }
            Self::Album => "COALESCE(sr.album, rb.album, tr.album, it.album, i3.album)",
            Self::Bpm => "COALESCE(ag.bpm, sr.bpm, rb.bpm, tr.bpm, it.bpm)",
            Self::Duration => "t.duration_ms",
            Self::Year => "COALESCE(fn.year, sr.year, rb.year, tr.year, it.year, i3.year)",
            Self::Composer => {
                "COALESCE(sr.composer, rb.composer, tr.composer, it.composer, i3.composer)"
            }
            Self::TrackNumber => {
                "COALESCE(sr.track_number, rb.track_number, tr.track_number, it.track_number, \
                 i3.track_number)"
            }
        }
    }
}

/// Canonical SELECT for a [`TrackRow`]. The COALESCE chains
/// implement the §8.1 source-priority for the display fields. We
/// LEFT JOIN all five metadata sources (serato, rekordbox, traktor,
/// id3, filename) so a track with any subset still surfaces
/// correctly. The `source` label is a priority CASE — the first
/// present source in §8.1 order — replacing the old `MIN(source)`
/// placeholder (which sorted alphabetically and so always reported
/// 'filename' over 'id3').
///
/// `pf.*` is a single-row subquery exposing the most-recently-
/// confirmed file for the track (ordered by `last_seen_at DESC`).
/// A track with zero file rows leaves these columns NULL, which
/// the browser renders as "missing"; a track with multiple file
/// rows resolves to the last one we touched. Volume mount point
/// is fetched via a correlated subquery against `volumes` so the
/// JOIN order doesn't reshuffle the per-row cost on huge
/// libraries.
///
/// Split into a fixed column list, a fixed join list and a
/// dynamically assembled tail (see [`track_row_select`]) so the
/// M11d-columns configurable groups can add expressions and joins
/// without a second, drifting copy of this SELECT.
const TRACK_ROW_COLUMNS: &str = "\
    t.id, \
           COALESCE(sr.title,  rb.title,  tr.title,  it.title,  i3.title,  fn.title)  AS title, \
           COALESCE(sr.artist, rb.artist, tr.artist, it.artist, i3.artist, fn.artist) AS artist, \
           COALESCE(sr.album,  rb.album,  tr.album,  it.album,  i3.album)             AS album, \
           COALESCE(sr.genre,  rb.genre,  tr.genre,  it.genre,  i3.genre)             AS genre, \
           COALESCE(fn.year, sr.year, rb.year, tr.year, it.year, i3.year)          AS year, \
           COALESCE(ag.bpm, sr.bpm, rb.bpm, tr.bpm, it.bpm) AS bpm, \
           ak.key_notation                     AS key, \
           t.duration_ms                       AS duration_ms, \
           COALESCE(fn.version_token, i3.version_token) AS version_tokens, \
           t.duplicate_link_track_id           AS potential_duplicate_id, \
           CASE \
               WHEN sr.track_id IS NOT NULL THEN 'serato' \
               WHEN rb.track_id IS NOT NULL THEN 'rekordbox' \
               WHEN tr.track_id IS NOT NULL THEN 'traktor' \
               WHEN it.track_id IS NOT NULL THEN 'itunes' \
               WHEN i3.track_id IS NOT NULL THEN 'id3' \
               WHEN fn.track_id IS NOT NULL THEN 'filename' \
               ELSE NULL \
           END                                 AS source, \
           pf.volume_uuid                      AS primary_volume_uuid, \
           ( \
               SELECT v.last_known_mount_point \
               FROM volumes v \
               WHERE v.volume_uuid = pf.volume_uuid \
           )                                   AS primary_volume_mount_point, \
           pf.relative_path                    AS primary_relative_path, \
           CASE WHEN ac.analyzed_at IS NOT NULL THEN 1 ELSE 0 END AS is_analyzed, \
           ( \
               SELECT CASE WHEN COUNT(DISTINCT \
                   CASE substr(key_notation, 1, length(key_notation) - 1) \
                        WHEN '' THEN NULL ELSE \
                          substr(key_notation, 1, length(key_notation) - 1) \
                   END) > 1 THEN 1 ELSE 0 END \
               FROM track_keys tk WHERE tk.track_id = t.id \
           )                                   AS key_disagreement, \
           COALESCE(sr.comment,  rb.comment,  tr.comment,  it.comment,  i3.comment)       AS comment, \
           COALESCE(sr.composer, rb.composer, tr.composer, it.composer, i3.composer)      AS composer, \
           COALESCE(sr.track_number, rb.track_number, tr.track_number, it.track_number, i3.track_number) \
                                               AS track_number, \
           t.grid_locked                       AS grid_locked, \
           t.grid_drift_quality                AS grid_drift_quality, \
           COALESCE(t.user_rating, sr.rating, rb.rating, tr.rating, it.rating, i3.rating) \
                                               AS rating, \
           COALESCE(t.color, sr.color, rb.color, tr.color, it.color) AS color";

/// Fixed column count in [`TRACK_ROW_COLUMNS`] plus the appended
/// `bpm_disagreement` and the three tempo-map columns. Configurable
/// columns start at this index.
const FIXED_COLUMN_COUNT: usize = 28;

/// PRD §8.3: two sources' grids disagree when their tempi differ by
/// more than this fraction. The motivating case is an octave error —
/// "Serato says 92 BPM but the audio looks like 184" — which no
/// tolerance should ever fold away, so the comparison is on raw BPM
/// with no octave normalisation.
const BPM_DISAGREEMENT_FRACTION: f64 = 0.05;

/// PRD §8.3: …or when their downbeats sit more than this many seconds
/// apart. Compared as *phase* within one beat, because two grids that
/// agree on the beat but anchor on different bars are not in conflict.
const ANCHOR_DISAGREEMENT_SECS: f64 = 0.050;

/// The §8.3 grid-disagreement predicate, as a correlated subquery: the
/// grid the deck will play, when it is an app's, against Dub's own
/// analysis of the audio. Not every pair: with Serato and Traktor grids
/// both read from the files, comparing them with each other flagged 509
/// of Daniel's tracks (2026-11-18), most of them songs where the grid in
/// use agrees with the audio and the *other* app is off. A grid the DJ set
/// in Dub is never flagged; they placed it by ear.
///
/// A track whose grid follows the band (a `track_tempo_maps` row) is
/// compared on tempo only. Two even grids laid over a tempo that
/// wanders each fit a different stretch of the song, so their downbeats
/// part by more than 50 ms whichever is right — and neither is what the
/// deck plays, which is the followed lines (*How You Keep A Dance*,
/// 172 ms apart at 72.1–73.1 BPM, 2026-11-22).
fn bpm_disagreement_sql() -> String {
    let period = "(60.0 / g1.bpm)";
    let delta = "ABS(g1.anchor_secs - g2.anchor_secs)";
    // `CAST(x AS INTEGER)` truncates toward zero, which is a floor for
    // the non-negative `delta` — i.e. `delta` modulo one beat.
    let phase = format!("({delta} - CAST({delta} / {period} AS INTEGER) * {period})");
    format!(
        "( \
             SELECT CASE WHEN COUNT(*) > 0 THEN 1 ELSE 0 END \
             FROM track_beatgrids g1 \
             JOIN track_beatgrids g2 \
               ON g2.track_id = g1.track_id AND g2.source = 'auto' \
             WHERE g1.track_id = t.id AND g1.is_active = 1 \
               AND g1.source NOT IN ('auto', 'user_tap') \
               AND g1.bpm > 0 AND g2.bpm > 0 \
               AND (ABS(g1.bpm - g2.bpm) > \
                        {BPM_DISAGREEMENT_FRACTION} * MIN(g1.bpm, g2.bpm) \
                    OR (MIN({phase}, {period} - {phase}) > {ANCHOR_DISAGREEMENT_SECS} \
                        AND NOT EXISTS (SELECT 1 FROM track_tempo_maps m \
                                        WHERE m.track_id = t.id))) \
         )"
    )
}

/// Joins the fixed columns need. Every metadata source is here
/// because the §8.1 priority chain reads all of them — which is why
/// the per-source column group costs no extra join.
///
/// An app the DJ switched off (`library_settings.disabled_sources`,
/// `crate::import_order`) joins as if it had no row: its names, comment
/// and BPM drop out of every column until it is switched back on.
const TRACK_ROW_JOINS: &str = "\
    FROM tracks t \
    LEFT JOIN track_metadata_source fn \
              ON fn.track_id = t.id AND fn.source = 'filename' \
    LEFT JOIN track_metadata_source i3 \
              ON i3.track_id = t.id AND i3.source = 'id3' \
    LEFT JOIN track_metadata_source sr \
              ON sr.track_id = t.id AND sr.source = 'serato' \
             AND NOT EXISTS (SELECT 1 FROM library_settings ls WHERE ls.key = 'disabled_sources' \
                             AND instr(',' || ls.value || ',', ',serato,') > 0) \
    LEFT JOIN track_metadata_source rb \
              ON rb.track_id = t.id AND rb.source = 'rekordbox' \
             AND NOT EXISTS (SELECT 1 FROM library_settings ls WHERE ls.key = 'disabled_sources' \
                             AND instr(',' || ls.value || ',', ',rekordbox,') > 0) \
    LEFT JOIN track_metadata_source tr \
              ON tr.track_id = t.id AND tr.source = 'traktor' \
             AND NOT EXISTS (SELECT 1 FROM library_settings ls WHERE ls.key = 'disabled_sources' \
                             AND instr(',' || ls.value || ',', ',traktor,') > 0) \
    LEFT JOIN track_metadata_source it \
              ON it.track_id = t.id AND it.source = 'itunes' \
             AND NOT EXISTS (SELECT 1 FROM library_settings ls WHERE ls.key = 'disabled_sources' \
                             AND instr(',' || ls.value || ',', ',itunes,') > 0) \
    LEFT JOIN track_beatgrids ag \
              ON ag.track_id = t.id AND ag.is_active = 1 \
    LEFT JOIN track_keys ak \
              ON ak.track_id = t.id AND ak.is_active = 1 \
    LEFT JOIN analysis_cache ac \
              ON ac.fingerprint_id = t.fingerprint_id \
    LEFT JOIN track_tempo_maps tm \
              ON tm.track_id = t.id ";

/// The primary-file subquery, with the projected `track_files`
/// columns left to the caller so the audio-file column group is paid
/// for only when it is switched on.
fn primary_file_join(extra_columns: &[&str]) -> String {
    let extra: String = extra_columns
        .iter()
        .map(|c| format!(", tf.{c}"))
        .collect::<Vec<_>>()
        .join("");
    format!(
        "LEFT JOIN ( \
            SELECT tf.track_id, tf.volume_uuid, tf.relative_path{extra} \
            FROM track_files tf \
            JOIN ( \
                SELECT track_id, MAX(id) AS max_id \
                FROM track_files \
                WHERE last_seen_at = ( \
                    SELECT MAX(last_seen_at) FROM track_files tf2 \
                    WHERE tf2.track_id = track_files.track_id \
                ) \
                GROUP BY track_id \
            ) latest \
              ON latest.track_id = tf.track_id \
              AND latest.max_id   = tf.id \
        ) pf ON pf.track_id = t.id "
    )
}

/// Assemble the track SELECT for a given configurable column set.
///
/// An empty set produces the fixed browser query and nothing else —
/// PRD §8.5.3.1's "disabled columns cost zero query time" is a
/// property of this function, and `column_set_generates_no_extra_sql`
/// is what holds it to that.
fn track_row_select(set: &ColumnSet) -> String {
    format!(
        "SELECT {TRACK_ROW_COLUMNS}, {disagreement} AS bpm_disagreement, \
                tm.kind AS tempo_map_kind, tm.bpm_min AS tempo_bpm_min, \
                tm.bpm_max AS tempo_bpm_max{extras} \
         {TRACK_ROW_JOINS}{files}{joins}",
        disagreement = bpm_disagreement_sql(),
        extras = set.select_fragment(),
        files = primary_file_join(&set.primary_file_columns()),
        joins = set.join_fragment(),
    )
}

/// Map a SELECT-shaped row to [`TrackRow`]. Used by every
/// `list_*` / `search_*` / `recently_*` method so column order
/// stays in lockstep with [`track_row_select`].
fn track_row_from_columns(
    r: &rusqlite::Row<'_>,
    extra_columns: &ColumnSet,
) -> rusqlite::Result<TrackRow> {
    let duration_ms: Option<i64> = r.get(8)?;
    Ok(TrackRow {
        id: r.get(0)?,
        title: r.get(1)?,
        artist: r.get(2)?,
        album: r.get(3)?,
        genre: r.get(4)?,
        year: r.get(5)?,
        bpm: r.get(6)?,
        key: r.get(7)?,
        duration_ms: duration_ms.unwrap_or(0).max(0) as u32,
        version_tokens: r.get(9)?,
        potential_duplicate_id: r.get(10)?,
        source: r
            .get::<_, Option<String>>(11)?
            .unwrap_or_else(|| "unknown".to_string()),
        primary_volume_uuid: r.get(12)?,
        primary_volume_mount_point: r.get(13)?,
        primary_relative_path: r.get(14)?,
        is_analyzed: {
            let flag: i64 = r.get(15)?;
            flag != 0
        },
        key_disagreement: {
            let flag: i64 = r.get(16)?;
            flag != 0
        },
        comment: r.get(17)?,
        composer: r.get(18)?,
        track_number: r.get(19)?,
        grid_locked: {
            let flag: i64 = r.get(20)?;
            flag != 0
        },
        grid_drift_quality: r.get(21)?,
        rating: r.get(22)?,
        color: r.get(23)?,
        bpm_disagreement: {
            let flag: i64 = r.get(24)?;
            flag != 0
        },
        tempo_map_kind: r.get(25)?,
        tempo_bpm_min: r.get(26)?,
        tempo_bpm_max: r.get(27)?,
        extras: extra_columns.read_row(r, FIXED_COLUMN_COUNT)?,
    })
}

/// Walk an imported-crate id up its parent chain in a pre-loaded
/// `id → (name, parent)` map and return the slash-joined root→leaf path.
/// Bounded so a malformed cycle can't loop forever. Used by
/// [`Library::resolve_imported_path`] to match a favourite's stored path
/// against the current mirror.
fn path_for(by_id: &std::collections::HashMap<i64, (String, Option<i64>)>, id: i64) -> String {
    let mut names = Vec::new();
    let mut current = Some(id);
    for _ in 0..256 {
        let Some(cur) = current else { break };
        let Some((name, parent)) = by_id.get(&cur) else {
            break;
        };
        names.push(name.clone());
        current = *parent;
    }
    names.reverse();
    names.join("/")
}

/// Collect a row-mapped iterator into `Vec<TrackRow>`, propagating
/// the first SQL error with the calling context tag for `Library
/// Error::Sqlite`.
fn collect_track_rows<I>(rows: I, context: &'static str) -> Result<Vec<TrackRow>>
where
    I: Iterator<Item = rusqlite::Result<TrackRow>>,
{
    let mut out = Vec::new();
    for row in rows {
        let row = row.map_err(|e| LibraryError::sqlite(context, e))?;
        out.push(row);
    }
    Ok(out)
}

/// Build an FTS5 MATCH expression from a free-text query per PRD
/// §8.5.4. Whitespace-separated tokens are ANDed; each token is
/// suffix-matched (`workin*` hits `Workinonit`). Tokens shorter
/// than 2 ASCII chars are dropped to avoid noise on a 100k-track
/// library. Returns the empty string when the input yields no
/// usable tokens; callers treat that as "no search → no results".
fn build_fts_query(query: &str) -> String {
    let mut tokens = Vec::new();
    for raw in query.split_whitespace() {
        // FTS5's syntax is unhappy with bare quotes and dashes
        // glued to tokens; strip them before suffix-matching.
        let cleaned: String = raw
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '\'' || *c == '-' || *c == '.')
            .collect();
        let trimmed = cleaned.trim_matches(|c: char| !c.is_alphanumeric());
        if trimmed.chars().count() < 2 {
            continue;
        }
        tokens.push(format!("\"{}\"*", trimmed.replace('"', "")));
    }
    tokens.join(" AND ")
}

/// A handle to an open Dub library database. Owns one SQLite
/// connection in WAL mode with PRAGMAs applied per
/// `docs/spec/LIBRARY-SCHEMA.md`.
pub struct Library {
    conn: Connection,
    db_path: PathBuf,
    /// Whether a volume is plugged in, by UUID and mount point. A field so
    /// a test can pull the drive.
    is_mounted: fn(&str, &Path) -> bool,
    /// PRD-BEATS C1 (round 4) — per-Library override for the
    /// waveform-sidecar cache directory. `None` falls back to
    /// [`crate::paths::default_waveforms_cache_dir`] (i.e.
    /// `~/Library/Caches/Dub/waveforms/`). Tests that exercise
    /// `analyze_track` set this to a per-test tempdir so the
    /// suite stays hermetic against concurrent fp-id collisions.
    waveforms_cache_dir_override: Option<PathBuf>,
    /// Owned tempdir backing
    /// [`Self::waveforms_cache_dir_override`] when the override
    /// was minted by [`Self::open_in_memory`]. Stored on the
    /// struct so the dir is deleted when the Library is dropped
    /// (i.e. when the test ends). `None` for libraries opened
    /// via `open_default` / `open_at`, which keep theirs.
    _owned_waveforms_tempdir: Option<tempfile::TempDir>,
    /// M11d-columns — the configurable columns the browser currently
    /// shows (PRD §8.5.3.1). Held on the handle rather than passed to
    /// every listing call because the Apple shell keeps **one global
    /// column set** across all sidebar sources, and because it keeps
    /// the column vocabulary out of a dozen call signatures.
    extra_columns: ColumnSet,
    /// [`track_row_select`] for [`Self::extra_columns`], assembled
    /// once per column-set change rather than per query.
    track_select: String,
}

/// A fingerprint row read back from the `fingerprints` table.
/// Carries the deserialised [`Fingerprint`] alongside the row id and
/// the supplementary columns the M11b dedupe pipeline doesn't strictly
/// need but later analysis (M11c filesystem scanner, M11e Serato
/// importer) does.
#[derive(Debug, Clone)]
pub struct StoredFingerprint {
    /// `fingerprints.id` — the primary key. This is what
    /// `tracks.fingerprint_id` references.
    pub id: i64,
    /// The fingerprint itself, ready for [`dub_fingerprint::similarity`].
    pub fingerprint: Fingerprint,
    /// Sample rate of the source audio at fingerprint time. Optional
    /// because the importer may not yet know it (e.g. when computing
    /// fingerprints from a pre-decoded buffer without metadata).
    pub sample_rate: Option<u32>,
    /// Channel count of the source audio at fingerprint time.
    pub channel_count: Option<u32>,
    /// File size in bytes for the source file. Used as a fast first-
    /// pass dedupe filter (different sizes → almost certainly
    /// different recordings, and we can skip the Hamming compare).
    pub file_size: Option<u64>,
}

/// One Dub-crate node for the M11d-next "Dub Crates" source-tree
/// section (PRD §8.5.1). User-created, editable, nestable, and
/// persisted in the `crates` / `crate_tracks` tables. `track_count`
/// is the number of direct members (it does **not** roll up child
/// crates — the sidebar shows the count of tracks the user dragged
/// onto this node specifically).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateRow {
    /// `crates.id` primary key.
    pub id: i64,
    /// User-facing crate name. Unique among siblings sharing the
    /// same `parent_id`.
    pub name: String,
    /// Parent crate id for nesting, or `None` for a top-level crate.
    pub parent_id: Option<i64>,
    /// Number of tracks directly in this crate (not counting
    /// descendants).
    pub track_count: u64,
}

/// One node of the read-only imported-crate mirror (`imported_crates`),
/// for the sidebar's per-source (Serato / Traktor / iTunes) tree. Unlike
/// [`CrateRow`] these are **not** user-editable — they are rebuilt wholesale
/// on each re-import (the writers live in `imported_crates.rs`).
/// `track_count` is direct members only (no child roll-up), matching
/// [`CrateRow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedCrateRow {
    /// `imported_crates.id` primary key.
    pub id: i64,
    /// Source tag (`serato` / `traktor` / `rekordbox` / `itunes`).
    pub source: String,
    /// Display name (the source's crate / playlist / folder name).
    pub name: String,
    /// Parent imported-crate id for nesting, or `None` at the top level.
    pub parent_id: Option<i64>,
    /// Number of tracks directly in this node (not counting descendants).
    pub track_count: u64,
}

/// One favourite-playlist quick-access slot (v8). Backs the fixed
/// 8-slot strip above the library. A slot points at either a Dub crate
/// or an imported node playlist; `resolved_id` is the *current*
/// `crates.id` / `imported_crates.id` the reference resolves to, or
/// `None` when the target no longer exists (e.g. an imported playlist
/// that vanished from the source on the last re-scan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FavoriteSlot {
    /// 0–7 slot position in the strip.
    pub slot_index: u32,
    /// `"dub_crate"` or `"imported_crate"`.
    pub kind: String,
    /// Cached display name (rendered before resolution).
    pub label: String,
    /// Source tag for an imported slot (`serato` / … ); `None` for a
    /// Dub-crate slot.
    pub source: Option<String>,
    /// Current resolved id (`crates.id` for a Dub crate, the live
    /// `imported_crates.id` for an imported playlist), or `None` if the
    /// target is gone.
    pub resolved_id: Option<i64>,
}

/// A raw `favorite_slots` reference row:
/// `(kind, dub_crate_id, imported_source, imported_path)`. Aliased to
/// keep the query mapper under clippy's type-complexity threshold.
type FavoriteSlotRef = (String, Option<i64>, Option<String>, Option<String>);

impl Library {
    /// Open (creating if missing) the library at the default platform
    /// path. On macOS this is `~/Library/Application Support/Dub/library.sqlite`.
    /// Runs every outstanding schema migration before returning.
    pub fn open_default() -> Result<Self> {
        let path = default_library_db_path()?;
        Self::open_at(&path)
    }

    /// Open (creating if missing) the library at an explicit path.
    /// Used by tests (`tempfile`-backed DBs) and CLI tools that
    /// pass `--library /custom/path.sqlite`.
    ///
    /// Returns `LibraryError::SchemaTooNew` if the on-disk
    /// `schema_version` is higher than this binary supports.
    pub fn open_at(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| LibraryError::io(parent, e))?;
            }
        }
        let mut conn = Connection::open(path).map_err(|e| LibraryError::sqlite("open", e))?;
        if on_disk_version(&conn)?.is_some_and(|v| (1..SCHEMA_VERSION).contains(&v)) {
            // Each step of the upgrade lands whole or not at all, so a full
            // disk is no reason to keep a DJ out of the library.
            if let Err(e) = back_up(path, BackupReason::Upgrade) {
                eprintln!("dub-library: no copy before the upgrade: {e}");
            }
        }
        open_and_migrate(&mut conn)?;
        Ok(Self {
            conn,
            db_path: path.to_path_buf(),
            is_mounted: volumes::is_mounted,
            waveforms_cache_dir_override: crate::paths::waveforms_beside(path),
            _owned_waveforms_tempdir: None,
            extra_columns: ColumnSet::default(),
            track_select: track_row_select(&ColumnSet::default()),
        })
    }

    /// Open an in-memory database (`:memory:`). Migrations applied;
    /// used by tests that never touch the disk.
    ///
    /// PRD-BEATS C1 (round 4): in-memory libraries also mint their
    /// own per-Library tempdir for waveform-sidecar writes. Without
    /// this, every test that calls `analyze_track` would write
    /// into the developer's `~/Library/Caches/Dub/waveforms/` and
    /// races between parallel tests sharing the same
    /// `fingerprint_id` (in-memory DBs reset the autoincrement
    /// counter) would cause flaky cache content.
    pub fn open_in_memory() -> Result<Self> {
        let mut conn =
            Connection::open_in_memory().map_err(|e| LibraryError::sqlite("open_in_memory", e))?;
        open_and_migrate(&mut conn)?;
        let tempdir =
            tempfile::tempdir().map_err(|e| LibraryError::io(Path::new("<tempdir>"), e))?;
        let dir_path = tempdir.path().to_path_buf();
        Ok(Self {
            conn,
            db_path: PathBuf::from(":memory:"),
            is_mounted: volumes::is_mounted,
            waveforms_cache_dir_override: Some(dir_path),
            _owned_waveforms_tempdir: Some(tempdir),
            extra_columns: ColumnSet::default(),
            track_select: track_row_select(&ColumnSet::default()),
        })
    }

    /// Set the configurable columns every subsequent listing returns
    /// cells for (PRD §8.5.3.1). The Apple shell calls this when the
    /// user changes the column picker; the order given is the order
    /// [`TrackRow::extras`] comes back in.
    pub fn set_extra_columns(&mut self, columns: ColumnSet) {
        self.track_select = track_row_select(&columns);
        self.extra_columns = columns;
    }

    /// The active configurable column set.
    pub fn extra_columns(&self) -> &ColumnSet {
        &self.extra_columns
    }

    /// Row mapper bound to the active column set, for the `query_map`
    /// / `query_row` calls in every listing method.
    fn map_track_row(&self) -> impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<TrackRow> + '_ {
        let extra_columns = &self.extra_columns;
        move |row| track_row_from_columns(row, extra_columns)
    }

    /// Redirect waveform-sidecar writes to `dir` instead of the
    /// platform default. Returns a new Library with the override
    /// applied. Used by the dub-library test suite (so
    /// concurrent tests don't collide on `~/Library/Caches/...`)
    /// and reserved for a future Preferences "Cache location"
    /// setting.
    #[must_use]
    pub fn with_waveforms_cache_dir(mut self, dir: PathBuf) -> Self {
        self.waveforms_cache_dir_override = Some(dir);
        self._owned_waveforms_tempdir = None;
        self
    }

    /// Resolve the waveform-sidecar cache directory, honouring
    /// any per-Library override set via
    /// [`Self::with_waveforms_cache_dir`].
    pub(crate) fn waveforms_cache_dir(&self) -> Result<PathBuf> {
        if let Some(dir) = &self.waveforms_cache_dir_override {
            std::fs::create_dir_all(dir).map_err(|e| LibraryError::io(dir, e))?;
            return Ok(dir.clone());
        }
        crate::paths::default_waveforms_cache_dir()
    }

    /// Read-only access to the on-disk path the library was opened
    /// from. Used by callers that want to surface the location to
    /// the user (Preferences → "Library location").
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Read-only access to the underlying connection. Exposed for
    /// integration tests and for the migration runner; M11b will
    /// replace direct connection access with typed accessor methods
    /// per repository.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Mutable access to the underlying connection. Used by the
    /// importer and by tests. M11b will likewise narrow this.
    pub fn connection_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Register (or refresh) a volume in the `volumes` table.
    ///
    /// Idempotent: re-registering a known UUID updates the
    /// mount-point and `last_seen_at` without touching the rest of
    /// the row, which means the M11c filesystem scanner can call
    /// this on every track-file registration without worrying about
    /// row count.
    pub fn upsert_volume(&self, volume: &DiscoveredVolume) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO volumes \
                 (volume_uuid, display_name, last_known_mount_point, last_seen_at, is_internal) \
                 VALUES (?1, ?2, ?3, strftime('%s','now'), ?4) \
                 ON CONFLICT(volume_uuid) DO UPDATE SET \
                     display_name           = excluded.display_name, \
                     last_known_mount_point = excluded.last_known_mount_point, \
                     last_seen_at           = excluded.last_seen_at, \
                     is_internal            = excluded.is_internal",
                params![
                    volume.volume_uuid,
                    volume.display_name,
                    volume.mount_point.to_string_lossy(),
                    volume.is_internal as i32,
                ],
            )
            .map_err(|e| LibraryError::sqlite("upsert_volume", e))?;
        Ok(())
    }

    /// Insert a freshly computed fingerprint into the `fingerprints`
    /// table and return the row's id. M11b's dedupe pipeline calls
    /// this when registering a new canonical recording; the returned
    /// id is what `tracks.fingerprint_id` points at.
    ///
    /// We do not deduplicate the `fingerprints` table at the SQL
    /// level — two different canonical tracks may produce two
    /// fingerprint rows even though their Hamming distance is tiny.
    /// The collapsing happens at the `tracks` layer via the §8.1
    /// dedupe decision.
    pub fn upsert_fingerprint(
        &self,
        fingerprint: &Fingerprint,
        sample_rate: Option<u32>,
        channel_count: Option<u32>,
        file_size: Option<u64>,
    ) -> Result<i64> {
        let blob = fingerprint.to_blob();
        self.conn
            .execute(
                "INSERT INTO fingerprints \
                 (chromaprint_blob, duration_ms, file_size, sample_rate, channel_count, computed_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, strftime('%s','now'))",
                params![
                    blob,
                    fingerprint.duration_ms() as i64,
                    file_size.map(|v| v as i64),
                    sample_rate.map(|v| v as i64),
                    channel_count.map(|v| v as i64),
                ],
            )
            .map_err(|e| LibraryError::sqlite("insert_fingerprint", e))?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Return every stored fingerprint whose `duration_ms` falls
    /// within `[duration_ms - delta_ms, duration_ms + delta_ms]`.
    /// This is the M11c importer's fast first-pass dedupe filter:
    /// the duration window is cheap to query (the
    /// `idx_fingerprints_duration` index makes it index-only) and
    /// dramatically reduces the number of candidates we Hamming-
    /// compare. The §8.1 dedupe-merge threshold is 200 ms; the
    /// caller typically passes that, but loosening the window for
    /// "potential duplicate" detection is supported.
    pub fn find_fingerprint_neighbours(
        &self,
        duration_ms: u32,
        delta_ms: u32,
    ) -> Result<Vec<StoredFingerprint>> {
        let lo = duration_ms.saturating_sub(delta_ms) as i64;
        let hi = duration_ms.saturating_add(delta_ms) as i64;
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT id, chromaprint_blob, duration_ms, sample_rate, channel_count, file_size \
                 FROM fingerprints \
                 WHERE duration_ms BETWEEN ?1 AND ?2",
            )
            .map_err(|e| LibraryError::sqlite("prepare_find_fingerprint_neighbours", e))?;
        let rows = stmt
            .query_map(params![lo, hi], |r| {
                let id: i64 = r.get(0)?;
                let blob: Vec<u8> = r.get(1)?;
                let duration_ms: i64 = r.get(2)?;
                let sample_rate: Option<i64> = r.get(3)?;
                let channel_count: Option<i64> = r.get(4)?;
                let file_size: Option<i64> = r.get(5)?;
                Ok((id, blob, duration_ms, sample_rate, channel_count, file_size))
            })
            .map_err(|e| LibraryError::sqlite("query_find_fingerprint_neighbours", e))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, blob, duration_ms, sample_rate, channel_count, file_size) =
                row.map_err(|e| LibraryError::sqlite("row_find_fingerprint_neighbours", e))?;
            let fp = Fingerprint::from_blob(&blob, duration_ms as u32).map_err(|e| {
                LibraryError::Sqlite {
                    context: "find_fingerprint_neighbours_blob",
                    source: rusqlite::Error::ToSqlConversionFailure(Box::new(e)),
                }
            })?;
            out.push(StoredFingerprint {
                id,
                fingerprint: fp,
                sample_rate: sample_rate.map(|v| v as u32),
                channel_count: channel_count.map(|v| v as u32),
                file_size: file_size.map(|v| v as u64),
            });
        }
        Ok(out)
    }

    /// Insert a canonical `tracks` row. The caller supplies a
    /// freshly minted UUID (typically `uuid::Uuid::new_v4()`); we
    /// don't generate it here so the caller can record the UUID
    /// in their in-memory work queue before any SQL fires.
    /// `duplicate_link_track_id` is `Some(other_uuid)` for sibling-
    /// version registration; `None` otherwise.
    ///
    /// Both `fingerprint_id` and `duration_ms` are nullable. The
    /// M11c.4 lazy-fingerprint model uses `None` for both at import
    /// time and fills them in on the first deck-load via
    /// [`Library::attach_fingerprint`]. Importers that *do* have a
    /// fingerprint at registration time (e.g. the M11d.4 Relocate
    /// path) pass `Some(...)` as before.
    pub fn insert_track(
        &self,
        track_uuid: &str,
        fingerprint_id: Option<i64>,
        duration_ms: Option<u32>,
        duplicate_link_track_id: Option<&str>,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO tracks \
                 (id, fingerprint_id, duration_ms, duplicate_link_track_id, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, strftime('%s','now'), strftime('%s','now'))",
                params![
                    track_uuid,
                    fingerprint_id,
                    duration_ms.map(|v| v as i64),
                    duplicate_link_track_id,
                ],
            )
            .map_err(|e| LibraryError::sqlite("insert_track", e))?;
        Ok(())
    }

    /// Set `tracks.duration_ms` from a source-provided value **only if it is
    /// currently NULL**. Used by the external-library importers to show a
    /// length in the browser before the track is ever decoded (Traktor
    /// `PLAYTIME`, iTunes `Total Time`). Never clobbers a decoded duration:
    /// once `analyze_track` runs (`attach_fingerprint` overwrites
    /// `duration_ms` while `fingerprint_id IS NULL`), the authoritative value
    /// wins. Safe to call on every (re-)import.
    pub fn set_duration_if_absent(&self, track_uuid: &str, duration_ms: u32) -> Result<()> {
        self.conn
            .execute(
                "UPDATE tracks SET duration_ms = ?2, updated_at = strftime('%s','now') \
                 WHERE id = ?1 AND duration_ms IS NULL",
                params![track_uuid, i64::from(duration_ms)],
            )
            .map_err(|e| LibraryError::sqlite("set_duration_if_absent", e))?;
        Ok(())
    }

    /// Attach a freshly-computed fingerprint to a track that was
    /// imported with `fingerprint_id = NULL` under the M11c.4 lazy
    /// model. Idempotent: if the track already has a fingerprint
    /// (e.g. a concurrent analyse won the race) the existing row
    /// is left in place and `Ok(false)` is returned. Otherwise the
    /// fingerprint id and duration are written and `Ok(true)`.
    ///
    /// The `duration_ms` parameter is the authoritative duration
    /// measured during decode — the same value used to populate
    /// `fingerprints.duration_ms`. We update `tracks.duration_ms`
    /// in the same statement so the browser's duration column
    /// stops showing "—" the instant analysis completes.
    pub fn attach_fingerprint(
        &self,
        track_uuid: &str,
        fingerprint_id: i64,
        duration_ms: u32,
    ) -> Result<bool> {
        let updated = self
            .conn
            .execute(
                "UPDATE tracks \
                    SET fingerprint_id = ?1, \
                        duration_ms    = ?2, \
                        updated_at     = strftime('%s','now') \
                  WHERE id = ?3 \
                    AND fingerprint_id IS NULL",
                params![fingerprint_id, duration_ms as i64, track_uuid],
            )
            .map_err(|e| LibraryError::sqlite("attach_fingerprint", e))?;
        Ok(updated > 0)
    }

    /// Upsert a `track_files` row for the given canonical track and
    /// `(volume_uuid, relative_path)`. The UNIQUE index on
    /// `(volume_uuid, relative_path)` enforces single-file identity;
    /// re-import refreshes the codec / sample_rate / mtime fields
    /// without duplicating rows.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_track_file(
        &self,
        track_uuid: &str,
        volume_uuid: &str,
        relative_path: &str,
        codec: Option<&str>,
        sample_rate: Option<u32>,
        bit_depth: Option<u32>,
        channel_count: Option<u32>,
        file_size: Option<u64>,
        mtime: Option<i64>,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO track_files \
                 (track_id, volume_uuid, relative_path, codec, sample_rate, bit_depth, \
                  channel_count, file_size, mtime, last_seen_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, strftime('%s','now')) \
                 ON CONFLICT(volume_uuid, relative_path) DO UPDATE SET \
                     track_id      = excluded.track_id, \
                     codec         = excluded.codec, \
                     sample_rate   = excluded.sample_rate, \
                     bit_depth     = excluded.bit_depth, \
                     channel_count = excluded.channel_count, \
                     file_size     = excluded.file_size, \
                     mtime         = excluded.mtime, \
                     last_seen_at  = strftime('%s','now')",
                params![
                    track_uuid,
                    volume_uuid,
                    relative_path,
                    codec,
                    sample_rate.map(|v| v as i64),
                    bit_depth.map(|v| v as i64),
                    channel_count.map(|v| v as i64),
                    file_size.map(|v| v as i64),
                    mtime,
                ],
            )
            .map_err(|e| LibraryError::sqlite("upsert_track_file", e))?;
        Ok(())
    }

    /// Find the `track_id` that owns the given
    /// `(volume_uuid, relative_path)`. Used by idempotent re-import:
    /// when a previously-seen file is re-encountered, the
    /// `track_files` lookup tells us the canonical track without
    /// needing to re-decode and re-fingerprint.
    pub fn find_track_file_owner(
        &self,
        volume_uuid: &str,
        relative_path: &str,
    ) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT track_id FROM track_files \
                 WHERE volume_uuid = ?1 AND relative_path = ?2",
                params![volume_uuid, relative_path],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| LibraryError::sqlite("find_track_file_owner", e))
    }

    /// Upsert a per-source metadata row. The UNIQUE index on
    /// `(track_id, source)` means re-import overwrites the existing
    /// row (refreshes the metadata) rather than duplicating it.
    /// Empty strings in any field are stored as `NULL` to match the
    /// schema's "absent = NULL" convention.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_metadata_source(
        &self,
        track_uuid: &str,
        source: &str,
        artist: Option<&str>,
        title: Option<&str>,
        album: Option<&str>,
        genre: Option<&str>,
        comment: Option<&str>,
        composer: Option<&str>,
        year: Option<i32>,
        track_number: Option<i32>,
        bpm: Option<f64>,
        key: Option<&str>,
        gain_db: Option<f64>,
        rating: Option<i32>,
        version_token: Option<&str>,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO track_metadata_source \
                 (track_id, source, artist, title, album, genre, comment, composer, year, \
                  track_number, bpm, key, gain_db, rating, version_token, imported_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                         strftime('%s','now')) \
                 ON CONFLICT(track_id, source) DO UPDATE SET \
                     artist        = excluded.artist, \
                     title         = excluded.title, \
                     album         = excluded.album, \
                     genre         = excluded.genre, \
                     comment       = excluded.comment, \
                     composer      = excluded.composer, \
                     year          = excluded.year, \
                     track_number  = excluded.track_number, \
                     bpm           = excluded.bpm, \
                     key           = excluded.key, \
                     gain_db       = excluded.gain_db, \
                     rating        = excluded.rating, \
                     version_token = excluded.version_token, \
                     imported_at   = strftime('%s','now')",
                params![
                    track_uuid,
                    source,
                    nonempty(artist),
                    nonempty(title),
                    nonempty(album),
                    nonempty(genre),
                    nonempty(comment),
                    nonempty(composer),
                    year,
                    track_number,
                    bpm,
                    nonempty(key),
                    gain_db,
                    rating,
                    nonempty(version_token),
                ],
            )
            .map_err(|e| LibraryError::sqlite("upsert_metadata_source", e))?;
        Ok(())
    }

    /// Record a deck-load event in `play_history`. Backs the
    /// "Recently Played" smart crate (§8.5.2) and the v1.x
    /// Played From / Played Into side panel. `deck` is 0 (= A)
    /// or 1 (= B); `timestamp_ms` is unix-millis (the caller is
    /// responsible for capturing the wall clock — usually
    /// `Date().timeIntervalSince1970 * 1000`). No-op when
    /// `track_id` doesn't match any canonical row (the FK
    /// constraint rejects the insert; we surface that as a
    /// query error so a stale Apple-side selection doesn't
    /// silently swallow plays).
    pub fn record_load(&self, track_id: &str, deck: u32, timestamp_ms: i64) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO play_history (track_id, deck, event_type, timestamp_ms) \
                 VALUES (?1, ?2, 'load', ?3)",
                params![track_id, deck as i64, timestamp_ms],
            )
            .map_err(|e| LibraryError::sqlite("record_load", e))?;
        Ok(())
    }

    /// Persist a batch of [`crate::SessionTracker`] writes in one
    /// transaction, stamping `session_id` onto every row
    /// (M11d-history). Atomic so a transition's `transition_out` /
    /// `transition_in` pair can never half-land. Unknown track ids
    /// surface as query errors via the FK constraints, matching
    /// [`Self::record_load`] semantics.
    pub fn record_history(&self, session_id: &str, writes: &[HistoryWrite]) -> Result<()> {
        if writes.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| LibraryError::sqlite("record_history_begin", e))?;
        for w in writes {
            tx.execute(
                "INSERT INTO play_history (track_id, deck, event_type, timestamp_ms, \
                                           duration_played_ms, from_track_id, to_track_id, \
                                           session_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    w.track_id,
                    w.deck as i64,
                    w.event.as_str(),
                    w.timestamp_ms,
                    w.duration_played_ms,
                    w.from_track_id,
                    w.to_track_id,
                    session_id,
                ],
            )
            .map_err(|e| LibraryError::sqlite("record_history", e))?;
        }
        tx.commit()
            .map_err(|e| LibraryError::sqlite("record_history_commit", e))
    }

    /// Played Into for one track (M11d-history, PRD §8.5): the
    /// tracks the DJ has historically handed over to from
    /// `track_id`, most-mixed first (recency breaks ties). Counts
    /// `transition_out` rows — each handover writes exactly one, so
    /// the count is the number of times the pair was actually
    /// mixed.
    pub fn played_into(&self, track_id: &str, limit: u32) -> Result<Vec<TransitionStat>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT to_track_id, COUNT(*) AS n, MAX(timestamp_ms) AS last_ms \
                 FROM play_history \
                 WHERE event_type = 'transition_out' AND from_track_id = ?1 \
                   AND to_track_id IS NOT NULL \
                 GROUP BY to_track_id \
                 ORDER BY n DESC, last_ms DESC LIMIT ?2",
            )
            .map_err(|e| LibraryError::sqlite("prepare_played_into", e))?;
        let agg = stmt
            .query_map(params![track_id, limit as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| LibraryError::sqlite("query_played_into", e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| LibraryError::sqlite("collect_played_into", e))?;
        let mut out = Vec::with_capacity(agg.len());
        for (other_id, count, last_ms) in agg {
            // A track deleted since the transition leaves a NULL-ed
            // edge (FK is ON DELETE SET NULL) or a missing row;
            // skip rather than fail the whole stat list.
            if let Some(track) = self.track_row_by_id(&other_id)? {
                out.push(TransitionStat {
                    track,
                    count: u32::try_from(count).unwrap_or(u32::MAX),
                    last_played_ms: last_ms,
                });
            }
        }
        Ok(out)
    }

    /// This session's set list (M11d-history): distinct tracks with
    /// a `play_start` in `session_id`, ordered newest-first by
    /// first play. Each row resolves the most recent
    /// `transition_in` edge of the session so the browser can
    /// annotate "← from <track>".
    pub fn session_history(&self, session_id: &str, limit: u32) -> Result<Vec<SessionPlay>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT track_id, MIN(timestamp_ms) AS first_ms \
                 FROM play_history \
                 WHERE session_id = ?1 AND event_type = 'play_start' \
                 GROUP BY track_id \
                 ORDER BY first_ms DESC LIMIT ?2",
            )
            .map_err(|e| LibraryError::sqlite("prepare_session_history", e))?;
        let agg = stmt
            .query_map(params![session_id, limit as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(|e| LibraryError::sqlite("query_session_history", e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| LibraryError::sqlite("collect_session_history", e))?;
        let mut from_stmt = self
            .conn
            .prepare_cached(
                "SELECT from_track_id FROM play_history \
                 WHERE session_id = ?1 AND event_type = 'transition_in' \
                   AND track_id = ?2 AND from_track_id IS NOT NULL \
                 ORDER BY timestamp_ms DESC LIMIT 1",
            )
            .map_err(|e| LibraryError::sqlite("prepare_session_history_from", e))?;
        let mut out = Vec::with_capacity(agg.len());
        for (track_id, first_ms) in agg {
            let Some(track) = self.track_row_by_id(&track_id)? else {
                continue;
            };
            let from_id: Option<String> = from_stmt
                .query_row(params![session_id, track_id], |r| r.get(0))
                .optional()
                .map_err(|e| LibraryError::sqlite("query_session_history_from", e))?;
            let from_track_title = match from_id {
                Some(id) => self.track_row_by_id(&id)?.and_then(|t| t.title),
                None => None,
            };
            out.push(SessionPlay {
                track,
                first_played_ms: first_ms,
                from_track_title,
            });
        }
        Ok(out)
    }

    /// Single-row variant of the canonical browser query. `None`
    /// when the id doesn't resolve (deleted track).
    pub(crate) fn track_row_by_id(&self, track_id: &str) -> Result<Option<TrackRow>> {
        let sql = format!("{} WHERE t.id = ?1", self.track_select);
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_track_row_by_id", e))?;
        stmt.query_row(params![track_id], self.map_track_row())
            .optional()
            .map_err(|e| LibraryError::sqlite("query_track_row_by_id", e))
    }

    // === M11d.4 missing-files scanner =====================================

    /// List `track_files` rows for the background scanner per
    /// PRD §8.5.5. Returns a batch ordered by "stalest first" —
    /// `last_checked_at ASC NULLS FIRST` so rows that were never
    /// checked (just imported) get the earliest priority. The
    /// Apple shell calls this with a small `batch_size` (typically
    /// 100) on a low-priority interval, then for each result
    /// runs `access(absolute_path)` and calls `mark_file_state`.
    /// Rate-limiting is the caller's responsibility — the SQL is
    /// stateless w.r.t. how often you ask.
    pub fn list_files_for_scan(&self, batch_size: u32) -> Result<Vec<FileScanRow>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT tf.id, tf.track_id, tf.volume_uuid, tf.relative_path, \
                        tf.is_missing, v.last_known_mount_point \
                 FROM track_files tf \
                 LEFT JOIN volumes v ON v.volume_uuid = tf.volume_uuid \
                 ORDER BY tf.last_checked_at IS NOT NULL, tf.last_checked_at ASC \
                 LIMIT ?1",
            )
            .map_err(|e| LibraryError::sqlite("prepare_list_files_for_scan", e))?;
        let rows = stmt
            .query_map(params![batch_size as i64], |r| {
                let id: i64 = r.get(0)?;
                let was_missing: i64 = r.get(4)?;
                Ok(FileScanRow {
                    file_id: id,
                    track_id: r.get(1)?,
                    volume_uuid: r.get(2)?,
                    relative_path: r.get(3)?,
                    was_missing: was_missing != 0,
                    mount_point: r.get(5)?,
                })
            })
            .map_err(|e| LibraryError::sqlite("query_list_files_for_scan", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LibraryError::sqlite("collect_list_files_for_scan", e))?);
        }
        Ok(out)
    }

    /// Stamp a `track_files` row with the scanner's verdict.
    /// `is_missing = true` when `access()` failed; `false` when
    /// the file is present. `last_checked_at` is always updated
    /// to the supplied unix-seconds value so the rate-limiter
    /// can skip recently-checked rows.
    pub fn mark_file_state(
        &self,
        file_id: i64,
        is_missing: bool,
        last_checked_at: i64,
    ) -> Result<()> {
        self.conn
            .execute(
                "UPDATE track_files \
                 SET is_missing = ?1, last_checked_at = ?2 \
                 WHERE id = ?3",
                params![if is_missing { 1 } else { 0 }, last_checked_at, file_id],
            )
            .map_err(|e| LibraryError::sqlite("mark_file_state", e))?;
        Ok(())
    }

    /// Count of tracks the browser should flag as missing —
    /// canonical tracks where *every* `track_files` row is
    /// `is_missing = 1` (or the track has no files at all). A
    /// track with one missing and one healthy file is *not*
    /// missing because the user can still reach it through the
    /// healthy path. Drives the M11d browser footer per §8.5.5.
    pub fn missing_track_count(&self) -> Result<u64> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM tracks t \
                 WHERE NOT EXISTS ( \
                    SELECT 1 FROM track_files tf \
                    WHERE tf.track_id = t.id AND tf.is_missing = 0 \
                 )",
                [],
                |r| r.get(0),
            )
            .map_err(|e| LibraryError::sqlite("missing_track_count", e))?;
        Ok(n.max(0) as u64)
    }

    /// The missing tracks as browser rows, for the list the DJ reads
    /// them in: the same tracks [`Self::missing_track_count`] counts,
    /// whichever library they came from, oldest in the library first.
    pub fn missing_track_rows(&self, limit: u32) -> Result<Vec<TrackRow>> {
        let select = &self.track_select;
        let sql = format!(
            "{select} \
             WHERE NOT EXISTS ( \
                SELECT 1 FROM track_files tf \
                WHERE tf.track_id = t.id AND tf.is_missing = 0 \
             ) \
             ORDER BY t.created_at ASC LIMIT ?1"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_missing_track_rows", e))?;
        let rows = stmt
            .query_map(params![i64::from(limit)], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("query_missing_track_rows", e))?;
        collect_track_rows(rows, "missing_track_rows")
    }

    /// Sort the missing ones among `track_ids` by why they are missing:
    /// the file is gone from a drive that is here, or the drive is not
    /// plugged in. Only the first is a track nobody can play again; an
    /// unplugged drive brings all of its own back.
    pub fn split_missing(&self, track_ids: &[String]) -> Result<MissingSplit> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT tf.is_missing, v.volume_uuid, v.last_known_mount_point, v.display_name \
                 FROM tracks t \
                 LEFT JOIN track_files tf ON tf.track_id = t.id \
                 LEFT JOIN volumes v ON v.volume_uuid = tf.volume_uuid \
                 WHERE t.id = ?1",
            )
            .map_err(|e| LibraryError::sqlite("prepare_split_missing", e))?;
        let mut split = MissingSplit::default();
        // Asked once a drive, not once a track.
        let mut mounted = std::collections::HashMap::new();
        for id in track_ids {
            let files = stmt
                .query_map(params![id], |r| {
                    Ok((
                        r.get::<_, Option<bool>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                })
                .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
                .map_err(|e| LibraryError::sqlite("query_split_missing", e))?;
            if files.is_empty() || files.iter().any(|(missing, ..)| *missing == Some(false)) {
                continue;
            }
            let mut waits = false;
            for (_, uuid, mount, name) in files {
                let Some(uuid) = uuid else { continue };
                let here = *mounted.entry(uuid).or_insert_with_key(|uuid| {
                    mount
                        .as_deref()
                        .is_some_and(|m| (self.is_mounted)(uuid, Path::new(m)))
                });
                if !here {
                    waits = true;
                    let name = name.unwrap_or_default();
                    if !split.drives.contains(&name) {
                        split.drives.push(name);
                    }
                }
            }
            if waits {
                split.unplugged.push(id.clone());
            } else {
                split.gone.push(id.clone());
            }
        }
        Ok(split)
    }

    /// Remove `track_id` from the catalog if, and only if, it is
    /// missing: none of its files is still there. Returns whether it
    /// was removed. The guard is here rather than in the caller so a
    /// list that went stale — the drive came back, the file was
    /// relocated — cannot take a track that can be played with it.
    ///
    /// A track on an unplugged drive counts as missing here: whether it
    /// goes is the caller's to decide, with [`Self::split_missing`].
    ///
    /// Everything Dub holds for the track goes with it (cues, grids,
    /// crate membership); see [`Self::delete_track`]. A track another
    /// app's library still lists comes back, missing again, with that
    /// app's next import.
    pub fn remove_track_if_missing(&self, track_id: &str) -> Result<bool> {
        let changed = self
            .conn
            .execute(
                "DELETE FROM tracks WHERE id = ?1 AND NOT EXISTS ( \
                    SELECT 1 FROM track_files tf \
                    WHERE tf.track_id = tracks.id AND tf.is_missing = 0 \
                 )",
                params![track_id],
            )
            .map_err(|e| LibraryError::sqlite("remove_track_if_missing", e))?;
        Ok(changed > 0)
    }

    /// List missing canonical tracks for the M11d.4 Relocate
    /// panel. Returns up to `limit` rows, each carrying enough
    /// signal for the matcher: original filename (last path
    /// component of the most-recent `track_files.relative_path`),
    /// duration in milliseconds, and `fingerprint_id` so the
    /// matcher can pull the stored Chromaprint blob via
    /// [`Library::load_fingerprint`] without re-decoding.
    pub fn list_missing_tracks(&self, limit: u32) -> Result<Vec<MissingTrack>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT t.id, t.fingerprint_id, t.duration_ms, \
                        ( \
                            SELECT tf.relative_path FROM track_files tf \
                            WHERE tf.track_id = t.id \
                            ORDER BY tf.last_seen_at DESC, tf.id DESC LIMIT 1 \
                        ) AS last_relative_path \
                 FROM tracks t \
                 WHERE NOT EXISTS ( \
                    SELECT 1 FROM track_files tf \
                    WHERE tf.track_id = t.id AND tf.is_missing = 0 \
                 ) \
                   AND t.fingerprint_id IS NOT NULL \
                 ORDER BY t.created_at ASC LIMIT ?1",
            )
            .map_err(|e| LibraryError::sqlite("prepare_list_missing_tracks", e))?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                let dur: i64 = r.get(2)?;
                let path: Option<String> = r.get(3)?;
                let filename = path.as_deref().and_then(|p| {
                    std::path::Path::new(p)
                        .file_name()
                        .and_then(|f| f.to_str())
                        .map(str::to_string)
                });
                Ok(MissingTrack {
                    track_id: r.get(0)?,
                    fingerprint_id: r.get(1)?,
                    duration_ms: dur.max(0) as u32,
                    last_relative_path: path,
                    last_filename: filename,
                })
            })
            .map_err(|e| LibraryError::sqlite("query_list_missing_tracks", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LibraryError::sqlite("collect_list_missing_tracks", e))?);
        }
        Ok(out)
    }

    /// Register a new on-disk location for an existing canonical
    /// track, used by the M11d.4 Relocate panel after the matcher
    /// has confirmed the file's identity. Inserts a fresh
    /// `track_files` row (rather than mutating an existing one)
    /// so the original location stays on record — when the
    /// touring SSD comes back online, the previous file row is
    /// already there, the scanner flips it back to
    /// `is_missing = 0`, and the user has both locations
    /// available. PRD §8.5.5: "Metadata is never deleted when a
    /// file goes missing."
    #[allow(clippy::too_many_arguments)]
    pub fn relocate_track(
        &self,
        track_id: &str,
        volume_uuid: &str,
        relative_path: &str,
        codec: Option<&str>,
        sample_rate: Option<u32>,
        channel_count: Option<u32>,
        file_size: Option<u64>,
        mtime: Option<i64>,
    ) -> Result<()> {
        // upsert_track_file already handles the
        // (volume_uuid, relative_path) UNIQUE conflict by
        // refreshing the existing row; relocate uses the same
        // path so a re-relocate to a path Dub already knew about
        // becomes a no-op refresh. last_checked_at is stamped to
        // "now" + is_missing reset to 0 so the row leaves
        // "missing" status immediately.
        self.upsert_track_file(
            track_id,
            volume_uuid,
            relative_path,
            codec,
            sample_rate,
            None,
            channel_count,
            file_size,
            mtime,
        )?;
        self.conn
            .execute(
                "UPDATE track_files \
                 SET is_missing = 0, last_checked_at = strftime('%s','now') \
                 WHERE track_id = ?1 AND volume_uuid = ?2 AND relative_path = ?3",
                params![track_id, volume_uuid, relative_path],
            )
            .map_err(|e| LibraryError::sqlite("relocate_track_clear_missing", e))?;
        Ok(())
    }

    /// Collection-track count. Backs the M11d browser footer and the
    /// §8.5 source-tree "All Tracks" badge — both of which describe the
    /// user's *collection*, so this counts members only (PRD §8.4.1).
    /// External-source-only, never-played rows are excluded, matching
    /// what [`Self::list_tracks`] returns.
    pub fn track_count(&self) -> Result<u64> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM tracks WHERE in_collection = 1",
                [],
                |r| r.get(0),
            )
            .map_err(|e| LibraryError::sqlite("track_count", e))?;
        Ok(n.max(0) as u64)
    }

    /// Promote a track into the user's collection (PRD §8.4.1):
    /// `in_collection := 1`. Idempotent — a track already a member,
    /// or already gone, is a harmless no-op. Called by the folder
    /// importer (deliberate "this is mine" ingest) and the play-history
    /// path (a node track the DJ actually played). External-library
    /// scans never call it: their rows stay browse-only under the
    /// source node until one of those two things happens.
    pub fn promote_to_collection(&self, track_uuid: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE tracks SET in_collection = 1, \
                     updated_at = strftime('%s','now') \
                 WHERE id = ?1 AND in_collection = 0",
                params![track_uuid],
            )
            .map_err(|e| LibraryError::sqlite("promote_to_collection", e))?;
        Ok(())
    }

    /// Set the DJ's own star rating (v8). `Some(0..=5)` stores a rating
    /// that overrides any imported per-source rating; `None` clears it
    /// (the browser falls back to the imported rating). Values are
    /// clamped to `0..=5` so a bad caller can't trip the CHECK.
    pub fn set_user_rating(&self, track_uuid: &str, rating: Option<u8>) -> Result<()> {
        let clamped = rating.map(|r| i64::from(r.min(5)));
        self.conn
            .execute(
                "UPDATE tracks SET user_rating = ?2, \
                     updated_at = strftime('%s','now') WHERE id = ?1",
                params![track_uuid, clamped],
            )
            .map_err(|e| LibraryError::sqlite("set_user_rating", e))?;
        Ok(())
    }

    /// Set the user colour label (v8). `Some(token)` stores a palette
    /// token or `#RRGGBB`; `None` clears it. The browser tints the
    /// track's row background with it.
    pub fn set_track_color(&self, track_uuid: &str, color: Option<&str>) -> Result<()> {
        self.conn
            .execute(
                "UPDATE tracks SET color = ?2, \
                     updated_at = strftime('%s','now') WHERE id = ?1",
                params![track_uuid, color],
            )
            .map_err(|e| LibraryError::sqlite("set_track_color", e))?;
        Ok(())
    }

    /// Set the imported per-source colour token (schema v9) on an
    /// existing `track_metadata_source` row — the rekordbox / Traktor
    /// importers call this after upserting their metadata row to record
    /// the source's colour label. `None` clears it (so a re-import that
    /// no longer carries a colour drops the stale one). The browser
    /// shows `COALESCE(tracks.color, …source colours…)`, so the DJ's own
    /// colour still wins. No-op when the `(track, source)` row is absent.
    pub fn set_metadata_source_color(
        &self,
        track_uuid: &str,
        source: &str,
        color: Option<&str>,
    ) -> Result<()> {
        self.conn
            .execute(
                "UPDATE track_metadata_source SET color = ?3 \
                 WHERE track_id = ?1 AND source = ?2",
                params![track_uuid, source, color],
            )
            .map_err(|e| LibraryError::sqlite("set_metadata_source_color", e))?;
        Ok(())
    }

    /// List canonical tracks for the M11d browser "All Tracks"
    /// surface. Returns the assembled [`TrackRow`] (filename →
    /// id3 priority chain per §8.1) sliced by `limit` / `offset`.
    /// Ordering is stable by `tracks.created_at` ascending so the
    /// browser doesn't reshuffle on every re-open.
    ///
    /// Convenience wrapper over [`list_tracks_sorted`] for callers
    /// who don't care about column sort.
    pub fn list_tracks(&self, limit: u32, offset: u32) -> Result<Vec<TrackRow>> {
        self.list_tracks_sorted(limit, offset, TrackSortKey::CreatedAt, true)
    }

    /// Sortable variant of [`list_tracks`] for the M11d.2 browser
    /// table header. The sort key is picked from the safe-list
    /// enum so user input never reaches the SQL string; this is
    /// the only place in the crate where a sort column is
    /// interpolated. NULL handling is deterministic — NULLs sort
    /// last in both directions so a few missing-tag rows don't
    /// jump to the top when the user clicks "Artist". A stable
    /// secondary key (`t.created_at ASC`) keeps the order
    /// reproducible across re-queries.
    pub fn list_tracks_sorted(
        &self,
        limit: u32,
        offset: u32,
        sort: TrackSortKey,
        ascending: bool,
    ) -> Result<Vec<TrackRow>> {
        let direction = if ascending { "ASC" } else { "DESC" };
        let column = sort.sql_column();
        // COLLATE NOCASE on text columns so "abba" sorts next to
        // "ABBA", not after the entire lowercase block. Numeric
        // columns ignore the collate hint, so adding it
        // unconditionally is harmless and keeps the SQL shape
        // identical across sort keys.
        // `WHERE t.in_collection = 1`: "All Tracks" is the user's
        // *collection*, not every track Dub has a row for. External-
        // source scans (Serato / Traktor / rekordbox / iTunes) mint
        // browse-only rows that stay out of here until played or
        // folder-imported (PRD §8.4.1). The per-source nodes
        // (`list_tracks_by_source`, imported-crate listings) deliberately
        // do *not* apply this filter.
        let select = &self.track_select;
        let sql = format!(
            "{select} \
             WHERE t.in_collection = 1 \
             ORDER BY {column} IS NULL, {column} COLLATE NOCASE {direction}, \
                      t.created_at ASC \
             LIMIT ?1 OFFSET ?2"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_list_tracks_sorted", e))?;
        let rows = stmt
            .query_map(params![limit as i64, offset as i64], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("query_list_tracks_sorted", e))?;
        collect_track_rows(rows, "list_tracks_sorted")
    }

    /// The collection's genres, most-used first — what the rip review's
    /// genre field offers while the DJ types. Resolved by the same
    /// source priority as [`TRACK_ROW_COLUMNS`], so a genre reads as the
    /// browser shows it; spellings differing only in case count as one;
    /// empty and whitespace-only values are skipped.
    pub fn distinct_genres(&self, limit: u32) -> Result<Vec<String>> {
        let sql = "SELECT MIN(g) AS genre, COUNT(*) AS n FROM ( \
                SELECT TRIM(COALESCE(NULLIF(TRIM(sr.genre), ''), NULLIF(TRIM(rb.genre), ''), \
                                     NULLIF(TRIM(tr.genre), ''), NULLIF(TRIM(it.genre), ''), \
                                     NULLIF(TRIM(i3.genre), ''))) AS g \
                FROM tracks t \
                LEFT JOIN track_metadata_source i3 ON i3.track_id = t.id AND i3.source = 'id3' \
                LEFT JOIN track_metadata_source sr ON sr.track_id = t.id AND sr.source = 'serato' \
                LEFT JOIN track_metadata_source rb ON rb.track_id = t.id AND rb.source = 'rekordbox' \
                LEFT JOIN track_metadata_source tr ON tr.track_id = t.id AND tr.source = 'traktor' \
                LEFT JOIN track_metadata_source it ON it.track_id = t.id AND it.source = 'itunes' \
                WHERE t.in_collection = 1) \
             WHERE g IS NOT NULL AND g <> '' \
             GROUP BY g COLLATE NOCASE \
             ORDER BY n DESC, genre COLLATE NOCASE ASC \
             LIMIT ?1";
        let mut stmt = self
            .conn
            .prepare_cached(sql)
            .map_err(|e| LibraryError::sqlite("prepare_distinct_genres", e))?;
        let rows = stmt
            .query_map(params![i64::from(limit)], |r| r.get::<_, String>(0))
            .map_err(|e| LibraryError::sqlite("query_distinct_genres", e))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| LibraryError::sqlite("row_distinct_genres", e))
    }

    /// The genre most of an artist's tracks in the collection are filed
    /// under, spelled as it is there; `None` for an artist it does not have,
    /// or one filed nowhere. Resolved like [`Self::distinct_genres`].
    pub fn usual_genre_of(&self, artist: &str) -> Result<Option<String>> {
        let sql = "SELECT MIN(g) FROM ( \
                SELECT TRIM(COALESCE(NULLIF(TRIM(sr.artist), ''), NULLIF(TRIM(rb.artist), ''), \
                                     NULLIF(TRIM(tr.artist), ''), NULLIF(TRIM(it.artist), ''), \
                                     NULLIF(TRIM(i3.artist), ''))) AS a, \
                       TRIM(COALESCE(NULLIF(TRIM(sr.genre), ''), NULLIF(TRIM(rb.genre), ''), \
                                     NULLIF(TRIM(tr.genre), ''), NULLIF(TRIM(it.genre), ''), \
                                     NULLIF(TRIM(i3.genre), ''))) AS g \
                FROM tracks t \
                LEFT JOIN track_metadata_source i3 ON i3.track_id = t.id AND i3.source = 'id3' \
                LEFT JOIN track_metadata_source sr ON sr.track_id = t.id AND sr.source = 'serato' \
                LEFT JOIN track_metadata_source rb ON rb.track_id = t.id AND rb.source = 'rekordbox' \
                LEFT JOIN track_metadata_source tr ON tr.track_id = t.id AND tr.source = 'traktor' \
                LEFT JOIN track_metadata_source it ON it.track_id = t.id AND it.source = 'itunes' \
                WHERE t.in_collection = 1) \
             WHERE a = TRIM(?1) COLLATE NOCASE AND g IS NOT NULL AND g <> '' \
             GROUP BY g COLLATE NOCASE \
             ORDER BY COUNT(*) DESC, MIN(g) COLLATE NOCASE ASC \
             LIMIT 1";
        self.conn
            .query_row(sql, params![artist], |r| r.get(0))
            .optional()
            .map_err(|e| LibraryError::sqlite("usual_genre_of", e))
    }

    /// Tracks that carry a metadata row for `source` (e.g. `serato`,
    /// `traktor`, `itunes`), for the sidebar's per-source "all tracks from
    /// this source" node. The rows are the **unified** [`TrackRow`] — display
    /// fields merged across every source by the §8.1 priority chain — just
    /// filtered to those a given source contributed to. Newest-first, paged.
    /// A row the source has since dropped (`imported_at = 0`, see
    /// [`Self::retire_metadata_source`]) no longer counts as membership.
    pub fn list_tracks_by_source(
        &self,
        source: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<TrackRow>> {
        let select = &self.track_select;
        let sql = format!(
            "{select} \
             WHERE EXISTS (SELECT 1 FROM track_metadata_source ms \
                           WHERE ms.track_id = t.id AND ms.source = ?1 \
                             AND ms.imported_at > 0) \
             ORDER BY t.created_at ASC LIMIT ?2 OFFSET ?3"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_list_tracks_by_source", e))?;
        let rows = stmt
            .query_map(
                params![source, limit as i64, offset as i64],
                self.map_track_row(),
            )
            .map_err(|e| LibraryError::sqlite("query_list_tracks_by_source", e))?;
        collect_track_rows(rows, "list_tracks_by_source")
    }

    /// Tracks recorded from vinyl: whose file lies in a session's folder
    /// under `rips_dir` (relative to its volume). The latest side first, and
    /// each side in the order it plays.
    pub fn list_ripped_tracks(
        &self,
        volume_uuid: &str,
        rips_dir: &str,
        limit: u32,
    ) -> Result<Vec<TrackRow>> {
        let select = &self.track_select;
        // The files are read once. Asked for track by track, SQLite took the
        // volume's index each time and went through all of them again: 1.5 s
        // on 2,666 tracks, with the last list still on screen.
        let sql = format!(
            "{select} \
             WHERE t.id IN (SELECT rf.track_id FROM track_files rf \
                            WHERE rf.volume_uuid = ?1 \
                              AND substr(rf.relative_path, 1, length(?2)) = ?2) \
             ORDER BY t.created_at ASC, t.rowid ASC"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_list_ripped_tracks", e))?;
        let folder = format!("{}/", rips_dir.trim_end_matches('/'));
        let rows = stmt
            .query_map(params![volume_uuid, folder], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("query_list_ripped_tracks", e))?;
        let mut rows = collect_track_rows(rows, "list_ripped_tracks")?;
        // Sessions are folders named after the moment they were recorded.
        let session = |row: &TrackRow| {
            let path = row.primary_relative_path.as_deref().unwrap_or_default();
            path.strip_prefix(&folder)
                .and_then(|rest| rest.split('/').next())
                .unwrap_or_default()
                .to_owned()
        };
        rows.sort_by_cached_key(|row| std::cmp::Reverse(session(row)));
        rows.truncate(limit as usize);
        Ok(rows)
    }

    /// Count of distinct tracks carrying a `source` metadata row, for the
    /// per-source sidebar badge.
    pub fn count_tracks_by_source(&self, source: &str) -> Result<u64> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(DISTINCT track_id) FROM track_metadata_source \
                 WHERE source = ?1 AND imported_at > 0",
                params![source],
                |r| r.get(0),
            )
            .map_err(|e| LibraryError::sqlite("count_tracks_by_source", e))?;
        Ok(n.max(0) as u64)
    }

    /// Track ids that `source` currently vouches for (rows not retired).
    pub fn source_track_ids(&self, source: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT track_id FROM track_metadata_source \
                 WHERE source = ?1 AND imported_at > 0",
            )
            .map_err(|e| LibraryError::sqlite("prepare_source_track_ids", e))?;
        let rows = stmt
            .query_map(params![source], |r| r.get::<_, String>(0))
            .map_err(|e| LibraryError::sqlite("query_source_track_ids", e))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| LibraryError::sqlite("collect_source_track_ids", e))
    }

    /// Mark a track as no longer in `source` (the DJ removed it from that
    /// app, or switched to another of its libraries) without deleting the
    /// row: its title, artist and BPM still feed the display chain, so a
    /// track that came only from that app keeps its name in All Tracks.
    /// `imported_at = 0` is the marker; nothing else reads that column,
    /// and the next import that sees the track again stamps it afresh.
    pub fn retire_metadata_source(&self, track_uuid: &str, source: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE track_metadata_source SET imported_at = 0 \
                 WHERE track_id = ?1 AND source = ?2",
                params![track_uuid, source],
            )
            .map_err(|e| LibraryError::sqlite("retire_metadata_source", e))?;
        Ok(())
    }

    /// FTS5-backed substring search per PRD §8.5.4. Whitespace-
    /// separated tokens are ANDed; tokens are wrapped with `*`
    /// suffix-match so a partial query (`workin`) hits `Workinonit`.
    /// Tokens shorter than 2 chars are dropped (single-letter
    /// suffix-matches would produce noise on a 100k-track library).
    /// Quotes are stripped to keep the FTS5 syntax happy.
    pub fn search_tracks(&self, query: &str, limit: u32) -> Result<Vec<TrackRow>> {
        let fts_query = build_fts_query(query);
        if fts_query.is_empty() {
            return Ok(Vec::new());
        }
        // This backs the "All Tracks" search field, so it shares that
        // surface's collection-only scope (PRD §8.4.1). Searching any
        // other list goes through `search_track_ids`.
        let select = &self.track_select;
        let sql = format!(
            "{select} \
             WHERE t.in_collection = 1 \
               AND t.id IN (\
                SELECT DISTINCT track_id FROM track_metadata_fts \
                WHERE track_metadata_fts MATCH ?1\
             ) \
             ORDER BY t.created_at ASC LIMIT ?2"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_search_tracks", e))?;
        let rows = stmt
            .query_map(params![fts_query, limit as i64], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("query_search_tracks", e))?;
        collect_track_rows(rows, "search_tracks")
    }

    /// Every track the search matches, in the collection or not, by the
    /// same rules as [`Self::search_tracks`].
    ///
    /// The browser shows these under the matches from the list on screen
    /// (Daniel, 2026-11-22: a search should find the record wherever it
    /// is, not only in the playlist that happens to be open).
    ///
    /// `hidden` names the apps whose libraries the DJ took out of the
    /// sidebar. A track that can only be reached through those — not in
    /// the collection, in no Dub crate, in no other app's library — is
    /// left out: hidden means hidden, in search too.
    pub fn search_tracks_anywhere(
        &self,
        query: &str,
        limit: u32,
        hidden: &[String],
    ) -> Result<Vec<TrackRow>> {
        let fts_query = build_fts_query(query);
        if fts_query.is_empty() {
            return Ok(Vec::new());
        }
        let hidden = format!(",{},", hidden.join(","));
        let select = &self.track_select;
        let apps = "ms.track_id = t.id AND ms.imported_at > 0 \
                    AND ms.source IN ('serato', 'traktor', 'rekordbox', 'itunes')";
        let sql = format!(
            "{select} \
             WHERE t.id IN (\
                SELECT DISTINCT track_id FROM track_metadata_fts \
                WHERE track_metadata_fts MATCH ?1\
             ) \
             AND (t.in_collection = 1 \
                  OR EXISTS (SELECT 1 FROM crate_tracks ct WHERE ct.track_id = t.id) \
                  OR NOT EXISTS (SELECT 1 FROM track_metadata_source ms WHERE {apps}) \
                  OR EXISTS (SELECT 1 FROM track_metadata_source ms WHERE {apps} \
                             AND instr(?3, ',' || ms.source || ',') = 0)) \
             ORDER BY t.created_at ASC LIMIT ?2"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_search_tracks_anywhere", e))?;
        let rows = stmt
            .query_map(
                params![fts_query, i64::from(limit), hidden],
                self.map_track_row(),
            )
            .map_err(|e| LibraryError::sqlite("query_search_tracks_anywhere", e))?;
        collect_track_rows(rows, "search_tracks_anywhere")
    }

    /// The ids of every track the search matches, in the collection or
    /// not, by the same rules as [`Self::search_tracks`].
    ///
    /// For searching a list the DJ is looking at — another app's
    /// library, one of its playlists, a crate — whose tracks are mostly
    /// not in Dub's collection. The caller already holds that list's
    /// rows in the list's order and keeps the ones named here.
    pub fn search_track_ids(&self, query: &str, limit: u32) -> Result<Vec<String>> {
        let fts_query = build_fts_query(query);
        if fts_query.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT DISTINCT track_id FROM track_metadata_fts \
                 WHERE track_metadata_fts MATCH ?1 LIMIT ?2",
            )
            .map_err(|e| LibraryError::sqlite("prepare_search_track_ids", e))?;
        let ids = stmt
            .query_map(params![fts_query, i64::from(limit)], |row| row.get(0))
            .map_err(|e| LibraryError::sqlite("query_search_track_ids", e))?
            .collect::<std::result::Result<Vec<String>, _>>()
            .map_err(|e| LibraryError::sqlite("search_track_ids", e))?;
        Ok(ids)
    }

    /// Recently Played smart crate per §8.5.2. Reads `play_history`
    /// for the last `limit` distinct tracks, newest first; only
    /// `event_type = 'load'` rows count (we don't want a single
    /// 5-second play_start to overshadow earlier real loads).
    /// Empty when `play_history` carries no rows (v1.0 day-one
    /// default state until the deck transport actually fires the
    /// history-write hook in a follow-up sub-milestone).
    pub fn recently_played(&self, limit: u32) -> Result<Vec<TrackRow>> {
        let select = &self.track_select;
        let sql = format!(
            "{select} \
             JOIN (\
                SELECT track_id, MAX(timestamp_ms) AS last_loaded \
                FROM play_history \
                WHERE event_type = 'load' \
                GROUP BY track_id\
             ) ph ON ph.track_id = t.id \
             ORDER BY ph.last_loaded DESC LIMIT ?1"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_recently_played", e))?;
        let rows = stmt
            .query_map(params![limit as i64], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("query_recently_played", e))?;
        collect_track_rows(rows, "recently_played")
    }

    /// Just Imported smart crate per §8.5.2. Tracks whose
    /// `tracks.created_at` is >= the given unix-seconds boundary.
    /// Caller chooses the boundary (typically: app-launch time).
    pub fn just_imported(&self, since_unix_secs: i64, limit: u32) -> Result<Vec<TrackRow>> {
        // Collection-scoped (PRD §8.4.1): enabling a source and
        // scanning a foreign app's whole library this session is not
        // "just imported" — only folder imports (and anything promoted
        // by a play) are members, so this surfaces them, not the scan.
        let select = &self.track_select;
        let sql = format!(
            "{select} \
             WHERE t.in_collection = 1 AND t.created_at >= ?1 \
             ORDER BY t.created_at DESC LIMIT ?2"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_just_imported", e))?;
        let rows = stmt
            .query_map(params![since_unix_secs, limit as i64], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("query_just_imported", e))?;
        collect_track_rows(rows, "just_imported")
    }

    // === Dub crates (M11d-next) ==========================================
    //
    // User-created, editable, nestable crates backed by `crates` /
    // `crate_tracks` (PRD §8.5.1). The split between these (owned,
    // editable) and the read-only `imported_crates` mirror is
    // non-negotiable — see the PRD section. Every mutator bumps
    // `crates.updated_at` so a future "sort by recently-edited"
    // sidebar order has the data it needs. Ordinals are dense
    // (0..n) and rewritten wholesale on reorder; `add_track_to_crate`
    // appends at `MAX(ordinal) + 1`.

    /// List every Dub crate with its direct-member track count, for
    /// the sidebar's "Dub Crates" section. Ordered case-insensitively
    /// by name so the tree is stable across re-opens. Returns the
    /// flat set; the caller reconstructs nesting from `parent_id`.
    pub fn list_crates(&self) -> Result<Vec<CrateRow>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT c.id, c.name, c.parent_crate_id, \
                        COUNT(ct.track_id) AS track_count \
                 FROM crates c \
                 LEFT JOIN crate_tracks ct ON ct.crate_id = c.id \
                 GROUP BY c.id \
                 ORDER BY c.name COLLATE NOCASE ASC",
            )
            .map_err(|e| LibraryError::sqlite("prepare_list_crates", e))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(CrateRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: r.get(2)?,
                    track_count: r.get::<_, i64>(3)?.max(0) as u64,
                })
            })
            .map_err(|e| LibraryError::sqlite("query_list_crates", e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| LibraryError::sqlite("collect_list_crates", e))?);
        }
        Ok(out)
    }

    /// List the read-only imported-crate mirror for `source` (the read side
    /// of the writers in `imported_crates.rs`), for the sidebar's per-source
    /// tree. Document order (`id` ASC), so the tree matches the source's own
    /// ordering and parents precede children; the caller reconstructs nesting
    /// from `parent_id`. Direct-member counts via a LEFT JOIN.
    pub fn list_imported_crates(&self, source: &str) -> Result<Vec<ImportedCrateRow>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT ic.id, ic.source, ic.name, ic.parent_imported_crate_id, \
                        COUNT(ict.track_id) AS track_count \
                 FROM imported_crates ic \
                 LEFT JOIN imported_crate_tracks ict ON ict.imported_crate_id = ic.id \
                 WHERE ic.source = ?1 \
                 GROUP BY ic.id \
                 ORDER BY ic.id ASC",
            )
            .map_err(|e| LibraryError::sqlite("prepare_list_imported_crates", e))?;
        let rows = stmt
            .query_map(params![source], |r| {
                Ok(ImportedCrateRow {
                    id: r.get(0)?,
                    source: r.get(1)?,
                    name: r.get(2)?,
                    parent_id: r.get(3)?,
                    track_count: r.get::<_, i64>(4)?.max(0) as u64,
                })
            })
            .map_err(|e| LibraryError::sqlite("query_list_imported_crates", e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| LibraryError::sqlite("collect_list_imported_crates", e))?);
        }
        Ok(out)
    }

    /// Tracks in one imported-crate node and in everything under it, each
    /// once: the node's own in the source's playlist order
    /// (`imported_crate_tracks.ordinal`), then each node below it, nearer
    /// ones first and in the order they were imported. For a playlist
    /// that is the playlist; for a folder it is all the folder holds,
    /// which is what a click on it should show. The read-only sibling of
    /// the user-crate track listing, against the imported mirror.
    pub fn imported_crate_tracks(&self, imported_crate_id: i64) -> Result<Vec<TrackRow>> {
        let select = &self.track_select;
        // The walk down is bounded so a malformed cycle can't hang.
        let sql = format!(
            "WITH RECURSIVE under(id, depth) AS (\
                SELECT ?1, 0 \
                UNION ALL \
                SELECT c.id, u.depth + 1 FROM imported_crates c \
                  JOIN under u ON c.parent_imported_crate_id = u.id \
                 WHERE u.depth < 32\
             ), placed AS (\
                SELECT track_id, MIN(place) AS place FROM (\
                    SELECT ict.track_id AS track_id, \
                           ROW_NUMBER() OVER (ORDER BY u.depth, u.id, ict.ordinal) AS place \
                      FROM imported_crate_tracks ict \
                      JOIN under u ON ict.imported_crate_id = u.id\
                ) GROUP BY track_id\
             ) \
             {select} \
             JOIN placed ON placed.track_id = t.id \
             ORDER BY placed.place ASC"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_imported_crate_tracks", e))?;
        let rows = stmt
            .query_map(params![imported_crate_id], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("query_imported_crate_tracks", e))?;
        collect_track_rows(rows, "imported_crate_tracks")
    }

    // === Favourite slots (v8) ============================================
    //
    // The fixed 8-slot quick-access strip above the library. A Dub-crate
    // slot stores `crates.id` directly (stable, FK-cascaded). An imported
    // slot stores `(source, name-path)` instead of `imported_crates.id`,
    // because the imported mirror is truncate-and-rewritten on every
    // re-scan — the id changes, the path doesn't. The path is the slash-
    // joined node names from the root down to the playlist.

    /// Compute `(source, path, label)` for an imported crate by walking
    /// its parent chain. `path` is the slash-joined names root→leaf (the
    /// re-scan-stable key); `label` is the node's own name. `None` if the
    /// id is unknown. The walk is bounded so a malformed cycle can't hang.
    fn imported_crate_path(&self, id: i64) -> Result<Option<(String, String, String)>> {
        let mut names: Vec<String> = Vec::new();
        let mut source: Option<String> = None;
        let mut current = Some(id);
        for _ in 0..256 {
            let Some(cur) = current else { break };
            let row: Option<(String, String, Option<i64>)> = self
                .conn
                .query_row(
                    "SELECT source, name, parent_imported_crate_id \
                     FROM imported_crates WHERE id = ?1",
                    params![cur],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| LibraryError::sqlite("imported_crate_path", e))?;
            let Some((src, name, parent)) = row else {
                break;
            };
            source.get_or_insert(src);
            names.push(name);
            current = parent;
        }
        let Some(source) = source else {
            return Ok(None);
        };
        let label = names.first().cloned().unwrap_or_default();
        names.reverse();
        Ok(Some((source, names.join("/"), label)))
    }

    /// Resolve a `(source, path)` imported key back to the current
    /// `imported_crates.id`, or `None` if no node matches (the playlist
    /// was removed from the source before the last re-scan). If two nodes
    /// share a path (sources like iTunes allow duplicate playlist names),
    /// the match is arbitrary-but-stable for a given scan.
    fn resolve_imported_path(&self, source: &str, path: &str) -> Result<Option<i64>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, name, parent_imported_crate_id \
                 FROM imported_crates WHERE source = ?1",
            )
            .map_err(|e| LibraryError::sqlite("prepare_resolve_imported_path", e))?;
        let rows = stmt
            .query_map(params![source], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })
            .map_err(|e| LibraryError::sqlite("query_resolve_imported_path", e))?;
        let mut by_id: std::collections::HashMap<i64, (String, Option<i64>)> =
            std::collections::HashMap::new();
        for row in rows {
            let (id, name, parent) =
                row.map_err(|e| LibraryError::sqlite("resolve_imported_path_row", e))?;
            by_id.insert(id, (name, parent));
        }
        let mut best: Option<i64> = None;
        for &id in by_id.keys() {
            if path_for(&by_id, id) == path {
                // Lowest id wins for determinism when paths collide.
                best = Some(best.map_or(id, |b| b.min(id)));
            }
        }
        Ok(best)
    }

    /// Pin a Dub crate to favourite `slot` (0–7), replacing whatever was
    /// there. The crate's name is cached as the slot label.
    pub fn set_favorite_dub_crate(&self, slot: u32, crate_id: i64) -> Result<()> {
        let label: String = self
            .conn
            .query_row(
                "SELECT name FROM crates WHERE id = ?1",
                params![crate_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| LibraryError::sqlite("favorite_crate_label", e))?
            .ok_or(LibraryError::CrateNotFound { crate_id })?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO favorite_slots \
                 (slot_index, kind, dub_crate_id, imported_source, imported_path, label, added_at) \
                 VALUES (?1, 'dub_crate', ?2, NULL, NULL, ?3, strftime('%s','now'))",
                params![slot, crate_id, label],
            )
            .map_err(|e| LibraryError::sqlite("set_favorite_dub_crate", e))?;
        Ok(())
    }

    /// Pin an imported node playlist to favourite `slot` (0–7), stored by
    /// its re-scan-stable `(source, path)` key. Errors if the id is
    /// unknown.
    pub fn set_favorite_imported_crate(&self, slot: u32, imported_crate_id: i64) -> Result<()> {
        let (source, path, label) =
            self.imported_crate_path(imported_crate_id)?
                .ok_or(LibraryError::CrateNotFound {
                    crate_id: imported_crate_id,
                })?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO favorite_slots \
                 (slot_index, kind, dub_crate_id, imported_source, imported_path, label, added_at) \
                 VALUES (?1, 'imported_crate', NULL, ?2, ?3, ?4, strftime('%s','now'))",
                params![slot, source, path, label],
            )
            .map_err(|e| LibraryError::sqlite("set_favorite_imported_crate", e))?;
        Ok(())
    }

    /// Empty favourite `slot`. A no-op when the slot is already empty.
    pub fn clear_favorite_slot(&self, slot: u32) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM favorite_slots WHERE slot_index = ?1",
                params![slot],
            )
            .map_err(|e| LibraryError::sqlite("clear_favorite_slot", e))?;
        Ok(())
    }

    /// List the occupied favourite slots, each with its current resolved
    /// target id (`None` if the target no longer exists). Sparse —
    /// unoccupied slots are simply absent.
    pub fn list_favorite_slots(&self) -> Result<Vec<FavoriteSlot>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT slot_index, kind, dub_crate_id, imported_source, imported_path, label \
                 FROM favorite_slots ORDER BY slot_index ASC",
            )
            .map_err(|e| LibraryError::sqlite("prepare_list_favorite_slots", e))?;
        let raw = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| LibraryError::sqlite("query_list_favorite_slots", e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| LibraryError::sqlite("collect_list_favorite_slots", e))?;

        let mut out = Vec::with_capacity(raw.len());
        for (slot_index, kind, dub_crate_id, source, path, label) in raw {
            let resolved_id = match kind.as_str() {
                "dub_crate" => match dub_crate_id {
                    Some(id) => self
                        .conn
                        .query_row(
                            "SELECT 1 FROM crates WHERE id = ?1",
                            params![id],
                            |_| Ok(()),
                        )
                        .optional()
                        .map_err(|e| LibraryError::sqlite("favorite_resolve_dub", e))?
                        .map(|()| id),
                    None => None,
                },
                _ => match (source.as_deref(), path.as_deref()) {
                    (Some(s), Some(p)) => self.resolve_imported_path(s, p)?,
                    _ => None,
                },
            };
            out.push(FavoriteSlot {
                slot_index: slot_index as u32,
                kind,
                label,
                source,
                resolved_id,
            });
        }
        Ok(out)
    }

    /// Tracks behind favourite `slot`, resolving its reference to the
    /// current crate. Empty when the slot is unoccupied or its target no
    /// longer resolves.
    pub fn favorite_slot_tracks(&self, slot: u32) -> Result<Vec<TrackRow>> {
        let row: Option<FavoriteSlotRef> = self
            .conn
            .query_row(
                "SELECT kind, dub_crate_id, imported_source, imported_path \
                 FROM favorite_slots WHERE slot_index = ?1",
                params![slot],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|e| LibraryError::sqlite("favorite_slot_tracks", e))?;
        let Some((kind, dub_crate_id, source, path)) = row else {
            return Ok(Vec::new());
        };
        match kind.as_str() {
            "dub_crate" => match dub_crate_id {
                Some(id) => self.list_crate_tracks(id),
                None => Ok(Vec::new()),
            },
            _ => match (source.as_deref(), path.as_deref()) {
                (Some(s), Some(p)) => match self.resolve_imported_path(s, p)? {
                    Some(id) => self.imported_crate_tracks(id),
                    None => Ok(Vec::new()),
                },
                _ => Ok(Vec::new()),
            },
        }
    }

    /// Create a Dub crate and return its new id. `parent_id` nests it
    /// under another crate (or `None` for a top-level crate). The
    /// `UNIQUE (parent_crate_id, name)` constraint maps to
    /// [`LibraryError::CrateNameConflict`] so the UI can show a
    /// friendly "name already exists" message instead of a raw
    /// SQLite string.
    pub fn create_crate(&self, name: &str, parent_id: Option<i64>) -> Result<i64> {
        // SQLite's `UNIQUE (parent_crate_id, name)` does NOT fire for
        // top-level crates: two rows with `parent_crate_id IS NULL`
        // and the same name are "distinct" because NULL != NULL in SQL
        // uniqueness. So we pre-check siblings explicitly (the `IS`
        // operator compares NULLs as equal); the table constraint stays
        // as a backstop for non-NULL parents.
        if self.crate_name_taken(name, parent_id, None)? {
            return Err(LibraryError::CrateNameConflict {
                name: name.to_string(),
            });
        }
        self.conn
            .execute(
                "INSERT INTO crates (name, parent_crate_id, created_at, updated_at) \
                 VALUES (?1, ?2, strftime('%s','now'), strftime('%s','now'))",
                params![name, parent_id],
            )
            .map_err(|e| map_crate_constraint(e, name, "create_crate"))?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Rename a Dub crate. Errors with [`LibraryError::CrateNotFound`]
    /// when no crate carries the id, and
    /// [`LibraryError::CrateNameConflict`] on a sibling-name clash.
    pub fn rename_crate(&self, crate_id: i64, new_name: &str) -> Result<()> {
        // Resolve the crate's parent so we can scope the sibling-name
        // pre-check (see `create_crate` for why the table UNIQUE alone
        // isn't enough for top-level crates). `None` parent on a missing
        // id is caught by the row-count check below.
        let parent_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT parent_crate_id FROM crates WHERE id = ?1",
                params![crate_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| LibraryError::sqlite("rename_crate_lookup_parent", e))?
            .ok_or(LibraryError::CrateNotFound { crate_id })?;
        if self.crate_name_taken(new_name, parent_id, Some(crate_id))? {
            return Err(LibraryError::CrateNameConflict {
                name: new_name.to_string(),
            });
        }
        let changed = self
            .conn
            .execute(
                "UPDATE crates SET name = ?1, updated_at = strftime('%s','now') \
                 WHERE id = ?2",
                params![new_name, crate_id],
            )
            .map_err(|e| map_crate_constraint(e, new_name, "rename_crate"))?;
        if changed == 0 {
            return Err(LibraryError::CrateNotFound { crate_id });
        }
        Ok(())
    }

    /// `true` when a sibling crate (same `parent_id`, NULLs compared
    /// equal via SQL `IS`) already carries `name`, optionally excluding
    /// a crate id (used by rename so a no-op rename onto the same name
    /// doesn't self-conflict).
    fn crate_name_taken(
        &self,
        name: &str,
        parent_id: Option<i64>,
        exclude_id: Option<i64>,
    ) -> Result<bool> {
        let taken: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(\
                    SELECT 1 FROM crates \
                    WHERE name = ?1 \
                      AND parent_crate_id IS ?2 \
                      AND (?3 IS NULL OR id != ?3)\
                 )",
                params![name, parent_id, exclude_id],
                |r| r.get(0),
            )
            .map_err(|e| LibraryError::sqlite("crate_name_taken", e))?;
        Ok(taken)
    }

    /// Delete a Dub crate. `crate_tracks` rows and any child crates
    /// cascade via the schema's `ON DELETE CASCADE`. Errors with
    /// [`LibraryError::CrateNotFound`] when the id is unknown so the
    /// UI can distinguish a no-op from a real delete.
    /// Whether a canonical track row exists.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Sqlite`] if the query fails.
    pub fn track_exists(&self, track_id: &str) -> Result<bool> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get(0),
            )
            .map_err(|e| LibraryError::sqlite("track_exists", e))?;
        Ok(count > 0)
    }

    /// Remove a track from the catalog entirely.
    ///
    /// Every table that references `tracks(id)` declares `ON DELETE
    /// CASCADE` (files, metadata sources, cues, loops, grids, crate
    /// membership, analysis) or `ON DELETE SET NULL` (history
    /// transitions, duplicate links), and `foreign_keys` is `ON` for
    /// every connection, so this one statement is the whole removal —
    /// including the FTS rows, which a trigger on
    /// `track_metadata_source` cleans up.
    ///
    /// **Does not touch the file on disk.** The only caller today is
    /// the M26b re-split, which replaces a rip's earlier tracks with a
    /// new split of the same side; the audio it removes is still in
    /// the session directory.
    ///
    /// # Errors
    ///
    /// [`LibraryError::TrackNotFound`] if no such track exists — a
    /// silent no-op would hide a caller working from stale ids.
    pub fn delete_track(&self, track_id: &str) -> Result<()> {
        let changed = self
            .conn
            .execute("DELETE FROM tracks WHERE id = ?1", params![track_id])
            .map_err(|e| LibraryError::sqlite("delete_track", e))?;
        if changed == 0 {
            return Err(LibraryError::TrackNotFound {
                track_id: track_id.to_string(),
            });
        }
        Ok(())
    }

    /// Delete a Dub crate. `crate_tracks` rows and any child crates
    /// cascade via the schema's `ON DELETE CASCADE`. Errors with
    /// [`LibraryError::CrateNotFound`] when the id is unknown so the
    /// UI can distinguish a no-op from a real delete.
    pub fn delete_crate(&self, crate_id: i64) -> Result<()> {
        let changed = self
            .conn
            .execute("DELETE FROM crates WHERE id = ?1", params![crate_id])
            .map_err(|e| LibraryError::sqlite("delete_crate", e))?;
        if changed == 0 {
            return Err(LibraryError::CrateNotFound { crate_id });
        }
        Ok(())
    }

    /// Append a track to a crate at the next ordinal. Idempotent:
    /// re-adding a track already in the crate is a no-op and returns
    /// `Ok(false)`; a fresh insert returns `Ok(true)`. Validates that
    /// both the crate and the track exist first so the caller gets a
    /// typed [`LibraryError::CrateNotFound`] / [`LibraryError::TrackNotFound`]
    /// instead of a raw foreign-key failure.
    pub fn add_track_to_crate(&self, crate_id: i64, track_id: &str) -> Result<bool> {
        self.ensure_crate_exists(crate_id)?;
        self.ensure_track_exists(track_id)?;
        let inserted = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO crate_tracks (crate_id, track_id, ordinal, added_at) \
                 VALUES (\
                    ?1, ?2, \
                    (SELECT COALESCE(MAX(ordinal), -1) + 1 \
                       FROM crate_tracks WHERE crate_id = ?1), \
                    strftime('%s','now')\
                 )",
                params![crate_id, track_id],
            )
            .map_err(|e| LibraryError::sqlite("add_track_to_crate", e))?;
        if inserted > 0 {
            self.touch_crate(crate_id)?;
        }
        Ok(inserted > 0)
    }

    /// Remove a track from a crate. Idempotent — removing a track that
    /// isn't a member is a successful no-op. Leaves a gap in the
    /// ordinal sequence; ordinals are only used for relative ordering,
    /// not as dense keys, and the next reorder rewrites them anyway.
    pub fn remove_track_from_crate(&self, crate_id: i64, track_id: &str) -> Result<()> {
        let changed = self
            .conn
            .execute(
                "DELETE FROM crate_tracks WHERE crate_id = ?1 AND track_id = ?2",
                params![crate_id, track_id],
            )
            .map_err(|e| LibraryError::sqlite("remove_track_from_crate", e))?;
        if changed > 0 {
            self.touch_crate(crate_id)?;
        }
        Ok(())
    }

    /// Rewrite the member ordering of a crate to match `ordered_track_ids`
    /// (0-based, in the given order). Ids not currently in the crate are
    /// ignored; members absent from the list keep their old ordinal and
    /// therefore sort after the reordered block (the UI always sends the
    /// full member list, so this is a defensive corner). Runs in a single
    /// transaction so a mid-write failure can't leave a half-reordered
    /// crate.
    pub fn set_crate_track_order(&self, crate_id: i64, ordered_track_ids: &[&str]) -> Result<()> {
        self.ensure_crate_exists(crate_id)?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| LibraryError::sqlite("begin_set_crate_track_order", e))?;
        {
            let mut stmt = tx
                .prepare_cached(
                    "UPDATE crate_tracks SET ordinal = ?1 \
                     WHERE crate_id = ?2 AND track_id = ?3",
                )
                .map_err(|e| LibraryError::sqlite("prepare_set_crate_track_order", e))?;
            for (ordinal, track_id) in ordered_track_ids.iter().enumerate() {
                stmt.execute(params![ordinal as i64, crate_id, track_id])
                    .map_err(|e| LibraryError::sqlite("set_crate_track_order", e))?;
            }
        }
        tx.execute(
            "UPDATE crates SET updated_at = strftime('%s','now') WHERE id = ?1",
            params![crate_id],
        )
        .map_err(|e| LibraryError::sqlite("touch_set_crate_track_order", e))?;
        tx.commit()
            .map_err(|e| LibraryError::sqlite("commit_set_crate_track_order", e))?;
        Ok(())
    }

    /// List a crate's member tracks in ordinal order, assembled into
    /// the same [`TrackRow`] shape the browser uses everywhere else.
    /// Empty for an empty (or unknown) crate.
    pub fn list_crate_tracks(&self, crate_id: i64) -> Result<Vec<TrackRow>> {
        let select = &self.track_select;
        let sql = format!(
            "{select} \
             JOIN crate_tracks ct ON ct.track_id = t.id \
             WHERE ct.crate_id = ?1 \
             ORDER BY ct.ordinal ASC"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| LibraryError::sqlite("prepare_list_crate_tracks", e))?;
        let rows = stmt
            .query_map(params![crate_id], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("query_list_crate_tracks", e))?;
        collect_track_rows(rows, "list_crate_tracks")
    }

    /// Bump a crate's `updated_at`. Called after every membership
    /// mutation. Silently does nothing for an unknown id (the
    /// mutators that call this have already validated the crate).
    fn touch_crate(&self, crate_id: i64) -> Result<()> {
        self.conn
            .execute(
                "UPDATE crates SET updated_at = strftime('%s','now') WHERE id = ?1",
                params![crate_id],
            )
            .map_err(|e| LibraryError::sqlite("touch_crate", e))?;
        Ok(())
    }

    /// Return [`LibraryError::CrateNotFound`] unless the crate exists.
    fn ensure_crate_exists(&self, crate_id: i64) -> Result<()> {
        let exists: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM crates WHERE id = ?1)",
                params![crate_id],
                |r| r.get(0),
            )
            .map_err(|e| LibraryError::sqlite("ensure_crate_exists", e))?;
        if exists {
            Ok(())
        } else {
            Err(LibraryError::CrateNotFound { crate_id })
        }
    }

    /// Return [`LibraryError::TrackNotFound`] unless the track exists.
    fn ensure_track_exists(&self, track_id: &str) -> Result<()> {
        let exists: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1)",
                params![track_id],
                |r| r.get(0),
            )
            .map_err(|e| LibraryError::sqlite("ensure_track_exists", e))?;
        if exists {
            Ok(())
        } else {
            Err(LibraryError::TrackNotFound {
                track_id: track_id.to_string(),
            })
        }
    }

    /// Resolve a canonical `track_id` to one of its on-disk paths.
    /// Returns the *first* `track_files` row by `last_seen_at`
    /// descending (so the most-recently-confirmed path wins),
    /// joined against the `volumes` table to reconstruct the
    /// absolute path. Returns `None` when the track has no file
    /// rows (deleted from disk) or the volume isn't mounted.
    /// Used by the M11d browser to back drag-and-drop and Space-
    /// load with a real file URL.
    pub fn resolve_track_path(&self, track_id: &str) -> Result<Option<std::path::PathBuf>> {
        let row = self
            .conn
            .query_row(
                "SELECT v.last_known_mount_point, tf.relative_path \
                 FROM track_files tf \
                 JOIN volumes v ON v.volume_uuid = tf.volume_uuid \
                 WHERE tf.track_id = ?1 \
                 ORDER BY tf.last_seen_at DESC, tf.id DESC LIMIT 1",
                params![track_id],
                |r| {
                    let mount: Option<String> = r.get(0)?;
                    let rel: String = r.get(1)?;
                    Ok((mount, rel))
                },
            )
            .optional()
            .map_err(|e| LibraryError::sqlite("resolve_track_path", e))?;
        // `last_known_mount_point` is nullable in the schema — a
        // volume that's currently unmounted has no path to attach.
        // We treat that as "track is unreachable right now" and
        // return None; the M11d.4 missing-files panel will flag it.
        Ok(row.and_then(|(mount, rel)| {
            mount.map(|m| {
                let mut p = std::path::PathBuf::from(m);
                p.push(rel);
                p
            })
        }))
    }

    /// Reverse of [`Self::resolve_track_path`]: given an absolute
    /// on-disk path, return the canonical `tracks.id` when the file
    /// is registered in `track_files`. Used by the Apple shell to
    /// stamp `loadedLibraryTrackId` and fire lazy analysis when a
    /// deck load came from a library drag that didn't update the
    /// browser selection first.
    pub fn track_id_for_absolute_path(&self, path: &Path) -> Result<Option<String>> {
        let volume = crate::volumes::discover_for_path(path)?;
        let relative_path = volume.relative_to(path).ok_or_else(|| LibraryError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "path is not under discovered volume mount point",
            ),
        })?;
        self.find_track_file_owner(&volume.volume_uuid, &relative_path)
    }

    /// Resolve a fingerprint row id to `(track_uuid, display_string)`
    /// for one of the tracks pointing at it. Used by the M11c
    /// importer's dedupe step: a `find_fingerprint_neighbours` hit
    /// gives us the candidate fingerprint but not the canonical
    /// track UUID; this method bridges that gap and assembles a
    /// title-or-filename string from the per-source metadata rows
    /// for the version-token check.
    ///
    /// Returns `None` for orphan fingerprints (rows whose owning
    /// track has been deleted but whose fingerprint row survives
    /// — possible during the brief window of a v1.x merge UI).
    /// When multiple tracks reference the same fingerprint id
    /// (only possible via the duplicate_link path), the first by
    /// `tracks.created_at` wins; in normal operation only one row
    /// per fingerprint exists.
    pub fn find_track_owner_by_fingerprint_id(
        &self,
        fingerprint_id: i64,
    ) -> Result<Option<(String, String)>> {
        // Display-string assembly: prefer the filename source's
        // title (carries version tokens verbatim) over id3 (which
        // may have been written by a tag editor that stripped
        // them). The COALESCE chain picks the first non-NULL.
        self.conn
            .query_row(
                "SELECT t.id, \
                        COALESCE(\
                            CASE WHEN fn.artist IS NOT NULL AND fn.title IS NOT NULL \
                                 THEN fn.artist || ' - ' || fn.title \
                                 ELSE fn.title END, \
                            CASE WHEN i3.artist IS NOT NULL AND i3.title IS NOT NULL \
                                 THEN i3.artist || ' - ' || i3.title \
                                 ELSE i3.title END, \
                            '') AS display \
                 FROM tracks t \
                 LEFT JOIN track_metadata_source fn \
                          ON fn.track_id = t.id AND fn.source = 'filename' \
                 LEFT JOIN track_metadata_source i3 \
                          ON i3.track_id = t.id AND i3.source = 'id3' \
                 WHERE t.fingerprint_id = ?1 \
                 ORDER BY t.created_at ASC \
                 LIMIT 1",
                params![fingerprint_id],
                |r| {
                    let uuid: String = r.get(0)?;
                    let display: String = r.get(1)?;
                    Ok((uuid, display))
                },
            )
            .optional()
            .map_err(|e| LibraryError::sqlite("find_track_owner_by_fingerprint_id", e))
    }

    /// Look up a stored fingerprint by its primary key. Used by the
    /// dedupe pipeline to materialise the existing-track side of a
    /// near-match comparison.
    pub fn load_fingerprint(&self, id: i64) -> Result<Option<StoredFingerprint>> {
        self.conn
            .query_row(
                "SELECT chromaprint_blob, duration_ms, sample_rate, channel_count, file_size \
                 FROM fingerprints WHERE id = ?1",
                params![id],
                |r| {
                    let blob: Vec<u8> = r.get(0)?;
                    let duration_ms: i64 = r.get(1)?;
                    let sample_rate: Option<i64> = r.get(2)?;
                    let channel_count: Option<i64> = r.get(3)?;
                    let file_size: Option<i64> = r.get(4)?;
                    Ok((blob, duration_ms, sample_rate, channel_count, file_size))
                },
            )
            .optional()
            .map_err(|e| LibraryError::sqlite("load_fingerprint", e))?
            .map(
                |(blob, duration_ms, sample_rate, channel_count, file_size)| {
                    let fp = Fingerprint::from_blob(&blob, duration_ms as u32).map_err(|e| {
                        // Surface as Sqlite-context error rather than a
                        // separate variant; the BLOB came from the DB
                        // so a malformed value is a corruption-class
                        // condition rather than a typed library error.
                        LibraryError::Sqlite {
                            context: "load_fingerprint_blob",
                            source: rusqlite::Error::ToSqlConversionFailure(Box::new(e)),
                        }
                    })?;
                    Ok(StoredFingerprint {
                        id,
                        fingerprint: fp,
                        sample_rate: sample_rate.map(|v| v as u32),
                        channel_count: channel_count.map(|v| v as u32),
                        file_size: file_size.map(|v| v as u64),
                    })
                },
            )
            .transpose()
    }

    /// Look up a volume row by UUID. Returns `None` if the volume
    /// is not registered.
    pub fn find_volume(&self, volume_uuid: &str) -> Result<Option<DiscoveredVolume>> {
        let row = self
            .conn
            .query_row(
                "SELECT volume_uuid, display_name, last_known_mount_point, is_internal \
                 FROM volumes WHERE volume_uuid = ?1",
                params![volume_uuid],
                |r| {
                    let uuid: String = r.get(0)?;
                    let display: String = r.get(1)?;
                    let mount: Option<String> = r.get(2)?;
                    let is_internal: i64 = r.get(3)?;
                    Ok((uuid, display, mount, is_internal))
                },
            )
            .ok();
        Ok(
            row.map(|(uuid, display, mount, is_internal)| DiscoveredVolume {
                volume_uuid: uuid,
                mount_point: mount.map(PathBuf::from).unwrap_or_default(),
                display_name: display,
                is_internal: is_internal != 0,
            }),
        )
    }
}

impl Library {
    /// Every track Dub holds a file for, for export (M11f).
    ///
    /// Deliberately **not** filtered by `in_collection`, unlike
    /// [`Self::list_tracks`]. "All Tracks" is the user's curated
    /// collection and external-source scans mint browse-only rows that
    /// stay out of it until played or folder-imported (PRD §8.4.1) —
    /// correct for a browser, wrong for an export whose entire purpose
    /// is that the user's data is not trapped. A DJ who imported a
    /// Serato library and never promoted anything would otherwise
    /// export an empty file, which is exactly the failure PRD §8.6 is
    /// written to prevent.
    ///
    /// Tracks with no file row are skipped: the interchange format is
    /// keyed on `Location`, so a row we cannot point at is not
    /// something another app can use.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Sqlite`] if the query fails.
    pub fn list_tracks_for_export(&self, limit: u32, offset: u32) -> Result<Vec<TrackRow>> {
        let select = &self.track_select;
        let sql = format!(
            "{select} \
             WHERE EXISTS (SELECT 1 FROM track_files tf WHERE tf.track_id = t.id) \
             ORDER BY t.created_at ASC, t.id ASC \
             LIMIT ?1 OFFSET ?2"
        );
        let mut stmt = self
            .conn
            .prepare(&sql)
            .map_err(|e| LibraryError::sqlite("list_tracks_for_export_prepare", e))?;
        let rows = stmt
            .query_map(params![limit, offset], self.map_track_row())
            .map_err(|e| LibraryError::sqlite("list_tracks_for_export_query", e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| LibraryError::sqlite("list_tracks_for_export_row", e))?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::{LibraryColumnId, MetadataField, MetadataSource};
    use tempfile::tempdir;

    #[test]
    fn open_at_creates_parent_directory_chain() {
        let tmp = tempdir().unwrap();
        // Nest two levels deep to verify `create_dir_all` semantics.
        let path = tmp.path().join("a/b/library.sqlite");
        let lib = Library::open_at(&path).expect("open succeeds and creates parents");
        assert!(path.exists(), "library file must exist after open");
        assert_eq!(lib.db_path(), path);
    }

    /// M26b re-split removes the tracks an earlier split imported, so
    /// the cascade has to be real, not just declared in the schema.
    #[test]
    fn delete_track_cascades_to_every_child_row() {
        let lib = Library::open_in_memory().unwrap();
        let track = "11111111-2222-3333-4444-555555555555";
        lib.upsert_volume(&DiscoveredVolume {
            volume_uuid: "00112233-4455-6677-8899-aabbccddeeff".to_string(),
            mount_point: PathBuf::from("/Volumes/Rips"),
            display_name: "Rips".to_string(),
            is_internal: false,
        })
        .unwrap();
        lib.insert_track(track, None, Some(180_000), None).unwrap();
        lib.upsert_track_file(
            track,
            "00112233-4455-6677-8899-aabbccddeeff",
            "Rips/side/01 Track.flac",
            Some("flac"),
            Some(44_100),
            Some(24),
            Some(2),
            Some(1_024),
            Some(0),
        )
        .unwrap();
        let crate_id = lib.create_crate("Rips", None).unwrap();
        lib.add_track_to_crate(crate_id, track).unwrap();

        let count = |table: &str| -> i64 {
            lib.conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE track_id = ?1"),
                    params![track],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(count("track_files"), 1);
        assert_eq!(count("crate_tracks"), 1);

        lib.delete_track(track).unwrap();

        assert_eq!(count("track_files"), 0, "files must cascade");
        assert_eq!(count("crate_tracks"), 0, "crate membership must cascade");
        let tracks: i64 = lib
            .conn
            .query_row(
                "SELECT COUNT(*) FROM tracks WHERE id = ?1",
                params![track],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tracks, 0);
        // The crate itself survives — only the membership went.
        let crates: i64 = lib
            .conn
            .query_row("SELECT COUNT(*) FROM crates", [], |r| r.get(0))
            .unwrap();
        assert_eq!(crates, 1);
    }

    #[test]
    fn delete_track_rejects_an_unknown_id() {
        let lib = Library::open_in_memory().unwrap();
        assert!(matches!(
            lib.delete_track("nope"),
            Err(LibraryError::TrackNotFound { .. })
        ));
    }

    #[test]
    fn re_open_is_idempotent() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("library.sqlite");
        drop(Library::open_at(&path).unwrap());
        // Re-open the same DB. Should succeed without re-applying
        // migrations (the runner is itself idempotent but the
        // observable behaviour is "open works twice").
        drop(Library::open_at(&path).unwrap());
    }

    #[test]
    fn upsert_volume_round_trip() {
        let lib = Library::open_in_memory().unwrap();
        let v = DiscoveredVolume {
            volume_uuid: "00112233-4455-6677-8899-aabbccddeeff".to_string(),
            mount_point: PathBuf::from("/Volumes/Touring SSD"),
            display_name: "Touring SSD".to_string(),
            is_internal: false,
        };
        lib.upsert_volume(&v).unwrap();
        let got = lib
            .find_volume(&v.volume_uuid)
            .unwrap()
            .expect("registered");
        assert_eq!(got.volume_uuid, v.volume_uuid);
        assert_eq!(got.display_name, v.display_name);
        assert_eq!(got.mount_point, v.mount_point);
        assert!(!got.is_internal);
    }

    /// Build a small but real fingerprint for round-trip tests.
    /// Mirrors the `tone` helper in `dub-fingerprint::tests`; we
    /// can't import a test-only helper from another crate so the
    /// minimal copy lives here.
    fn fingerprint_for(freq: f32, secs: f32) -> Fingerprint {
        let n = (11025_f32 * secs) as usize;
        let mut samples = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / 11025_f32;
            samples.push(0.5 * (2.0 * std::f32::consts::PI * freq * t).sin());
        }
        Fingerprint::compute_from_f32(&samples, 11025, 1).expect("compute")
    }

    #[test]
    fn fingerprint_round_trip_via_sqlite() {
        let lib = Library::open_in_memory().unwrap();
        let fp = fingerprint_for(440.0, 10.0);
        let id = lib
            .upsert_fingerprint(&fp, Some(44_100), Some(2), Some(8_000_000))
            .expect("insert fingerprint");
        let stored = lib
            .load_fingerprint(id)
            .expect("query fingerprint")
            .expect("row exists");
        assert_eq!(stored.id, id);
        assert_eq!(stored.fingerprint, fp);
        assert_eq!(stored.sample_rate, Some(44_100));
        assert_eq!(stored.channel_count, Some(2));
        assert_eq!(stored.file_size, Some(8_000_000));
    }

    #[test]
    fn load_fingerprint_returns_none_for_missing_id() {
        let lib = Library::open_in_memory().unwrap();
        assert!(lib.load_fingerprint(999).unwrap().is_none());
    }

    #[test]
    fn upsert_volume_updates_mount_point_on_remount() {
        // Touring SSD re-plugged into a different USB slot mounts
        // at a different path. The UUID is invariant; the mount
        // point updates. The upsert path must reflect that without
        // creating a duplicate row.
        let lib = Library::open_in_memory().unwrap();
        let uuid = "deadbeef-0000-0000-0000-000000000000";
        lib.upsert_volume(&DiscoveredVolume {
            volume_uuid: uuid.to_string(),
            mount_point: PathBuf::from("/Volumes/Touring SSD"),
            display_name: "Touring SSD".to_string(),
            is_internal: false,
        })
        .unwrap();
        lib.upsert_volume(&DiscoveredVolume {
            volume_uuid: uuid.to_string(),
            mount_point: PathBuf::from("/Volumes/Touring SSD 1"),
            display_name: "Touring SSD".to_string(),
            is_internal: false,
        })
        .unwrap();
        let count: i64 = lib
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM volumes WHERE volume_uuid = ?1",
                params![uuid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "upsert must not duplicate rows");
        let got = lib.find_volume(uuid).unwrap().unwrap();
        assert_eq!(got.mount_point, PathBuf::from("/Volumes/Touring SSD 1"));
    }

    /// Seed a library with N synthetic tracks (filename source only;
    /// fingerprint, track_file row, both metadata rows). Returns the
    /// minted UUIDs in insertion order so tests can assert on them.
    /// Used by every M11d.1 browser-query test below.
    #[allow(clippy::too_many_arguments)]
    fn set_genre(lib: &Library, id: &str, source: &str, genre: Option<&str>) {
        lib.upsert_metadata_source(
            id, source, None, None, None, genre, None, None, None, None, None, None, None, None,
            None,
        )
        .unwrap();
    }

    /// The rip review's genre field suggests the collection's own
    /// genres (rig, 2026-09-25): resolved by the same source priority
    /// the browser shows, most-used first, one entry per spelling
    /// regardless of case, blanks left out.
    #[test]
    fn distinct_genres_follow_the_collection() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["a", "b", "c", "d", "e"]);
        // Seeded id3 genre is "Test Genre" on every track.
        set_genre(&lib, &ids[0], "serato", Some("Hip-Hop"));
        set_genre(&lib, &ids[1], "serato", Some("hip-hop"));
        set_genre(&lib, &ids[2], "serato", Some("Hip-Hop"));
        set_genre(&lib, &ids[3], "serato", Some("Dub"));
        set_genre(&lib, &ids[4], "serato", Some("  "));

        let genres = lib.distinct_genres(50).unwrap();
        assert_eq!(genres.len(), 3, "{genres:?}");
        assert!(genres[0].eq_ignore_ascii_case("hip-hop"), "{genres:?}");
        assert!(genres.contains(&"Dub".to_string()), "{genres:?}");
        // The blank Serato genre falls through to the id3 row.
        assert!(genres.contains(&"Test Genre".to_string()), "{genres:?}");
        assert_eq!(lib.distinct_genres(1).unwrap().len(), 1);
    }

    /// Identify fills the genre in from here first (Daniel, 2026-12-31):
    /// the DJ's own name for what this artist is, not a database's.
    #[test]
    fn an_artists_usual_genre_is_the_one_most_of_their_tracks_have() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["a", "b", "c", "d"]);
        for (id, artist, genre) in [
            (&ids[0], "Cypress Hill", "Hip-Hop - Mid Age"),
            (&ids[1], "cypress hill ", "Hip-Hop - Mid Age"),
            (&ids[2], "Cypress Hill", "Party"),
            (&ids[3], "Burning Spear", "Reggae - Roots"),
        ] {
            lib.upsert_metadata_source(
                id,
                "traktor",
                Some(artist),
                None,
                None,
                Some(genre),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        }
        let usual = |artist| lib.usual_genre_of(artist).unwrap();
        assert_eq!(usual("CYPRESS HILL").as_deref(), Some("Hip-Hop - Mid Age"));
        assert_eq!(usual("Burning Spear").as_deref(), Some("Reggae - Roots"));
        assert_eq!(usual("Nobody"), None);
        assert_eq!(usual(""), None);
    }

    fn seed_tracks(lib: &Library, titles: &[&str]) -> Vec<String> {
        // Register a synthetic volume so the (volume_uuid, relative_path)
        // FK on track_files holds.
        let volume = DiscoveredVolume {
            volume_uuid: "11111111-1111-1111-1111-111111111111".into(),
            mount_point: PathBuf::from("/"),
            display_name: "Macintosh HD".into(),
            is_internal: true,
        };
        lib.upsert_volume(&volume).unwrap();

        // Each track needs a unique fingerprint blob so the
        // `fingerprints` table doesn't reject duplicates via the
        // future fingerprints-uniqueness index; today's schema does
        // not enforce that but the rows are still semantically
        // distinct.
        let mut uuids = Vec::new();
        for (i, title) in titles.iter().enumerate() {
            let id = uuid::Uuid::new_v4().to_string();
            let fp_blob: Vec<u8> = (0..32_u8).map(|b| b.wrapping_add(i as u8)).collect();
            let fp = dub_fingerprint::Fingerprint::from_blob(&fp_blob, 10_000).unwrap();
            let fp_id = lib
                .upsert_fingerprint(&fp, Some(44_100), Some(1), Some(123_456))
                .unwrap();
            lib.insert_track(&id, Some(fp_id), Some(10_000), None)
                .unwrap();
            // These fixtures stand in for folder-imported tracks (they
            // carry filename + id3 metadata rows), which the real
            // importer promotes into the collection — mirror that so
            // the `list_tracks` / `track_count` / search assertions see
            // them under the v7 membership filter (PRD §8.4.1).
            lib.promote_to_collection(&id).unwrap();
            lib.upsert_track_file(
                &id,
                &volume.volume_uuid,
                &format!("test/{title}.wav"),
                Some("wav"),
                Some(44_100),
                None,
                Some(1),
                Some(123_456),
                Some(1_700_000_000 + i as i64),
            )
            .unwrap();
            lib.upsert_metadata_source(
                &id,
                "filename",
                Some("Test Artist"),
                Some(title),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            // ID3 source has only album + bpm so the COALESCE chains
            // exercise both sources independently. id3.title is
            // left NULL on purpose so the `list_tracks_*` sort /
            // search / pagination tests can keep asserting against
            // the raw `title` input string — the COALESCE falls
            // through to the filename row in that case regardless
            // of which source the priority chain prefers. The
            // priority-chain tests below override id3.title
            // explicitly to exercise PRD §8.1's `id3 > filename`
            // contract.
            lib.upsert_metadata_source(
                &id,
                "id3",
                None,
                None,
                Some("Test Album"),
                Some("Test Genre"),
                None,
                None,
                None,
                None,
                Some(123.45),
                None,
                None,
                None,
                None,
            )
            .unwrap();
            uuids.push(id);
        }
        uuids
    }

    #[test]
    fn track_count_starts_at_zero_and_climbs_with_inserts() {
        let lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.track_count().unwrap(), 0);
        seed_tracks(&lib, &["A", "B", "C"]);
        assert_eq!(lib.track_count().unwrap(), 3);
    }

    #[test]
    fn list_tracks_assembles_priority_chain_correctly() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["First", "Second"]);
        let rows = lib.list_tracks(10, 0).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, ids[0]);
        // `seed_tracks` leaves id3.title NULL → COALESCE falls
        // through to filename per PRD §8.4 fallback. The priority
        // direction itself (id3 > filename when both present) is
        // exercised by `list_tracks_prefers_id3_title_over_filename`
        // below.
        assert_eq!(rows[0].title.as_deref(), Some("First"));
        assert_eq!(rows[0].artist.as_deref(), Some("Test Artist"));
        // Album from id3.
        assert_eq!(rows[0].album.as_deref(), Some("Test Album"));
        // BPM now comes from the active beatgrid (M11c.1) — a
        // seeded track with no `track_beatgrids` row reports
        // `None`. ID3 BPM stays preserved verbatim in
        // `track_metadata_source` but never bleeds into the
        // browser column; a DJ library's BPM does, until there is
        // a grid (`a_librarys_bpm_shows_until_the_track_has_a_grid`).
        assert!(rows[0].bpm.is_none());
        // No `analysis_cache` row yet → row reads as unanalyzed.
        assert!(!rows[0].is_analyzed);
    }

    #[test]
    fn list_tracks_tolerates_unknown_import_duration() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Fresh Import", "Known Duration"]);
        lib.connection()
            .execute(
                "UPDATE tracks SET duration_ms = NULL WHERE id = ?1",
                params![ids[0]],
            )
            .unwrap();

        let rows = lib.list_tracks(10, 0).unwrap();
        let fresh = rows.iter().find(|r| r.id == ids[0]).unwrap();
        let known = rows.iter().find(|r| r.id == ids[1]).unwrap();

        assert_eq!(fresh.title.as_deref(), Some("Fresh Import"));
        assert_eq!(fresh.duration_ms, 0);
        assert_eq!(known.duration_ms, 10_000);
    }

    /// Regression for the M11d.6 fix: PRD §8.1 priority chain has
    /// `id3 > filename` for title and artist. The previous SQL
    /// (`COALESCE(fn.title, i3.title)`) inverted this and surfaced
    /// the parsed filename even when the file carried a perfectly
    /// good ID3 title — the user-visible "library shows filename
    /// instead of ID3 title" report. This test overrides the id3
    /// row's title/artist (the default `seed_tracks` leaves them
    /// NULL) and asserts the id3 row's value wins over the
    /// filename row.
    #[test]
    fn list_tracks_prefers_id3_title_over_filename() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Filename Title"]);
        // Stamp distinct id3.title / id3.artist. The filename
        // source already carries "Filename Title" / "Test Artist"
        // via `seed_tracks`. With the §8.1 chain (id3 > filename)
        // the browser must surface the id3 values.
        lib.connection()
            .execute(
                "UPDATE track_metadata_source \
                 SET title = 'ID3 Title', artist = 'ID3 Artist' \
                 WHERE track_id = ?1 AND source = 'id3'",
                params![ids[0]],
            )
            .unwrap();
        let row = lib
            .list_tracks(10, 0)
            .unwrap()
            .into_iter()
            .find(|r| r.id == ids[0])
            .unwrap();
        assert_eq!(row.title.as_deref(), Some("ID3 Title"));
        assert_eq!(row.artist.as_deref(), Some("ID3 Artist"));
    }

    /// M12b: the §8.1 chain now joins serato / rekordbox / traktor above
    /// id3 / filename. A `traktor` metadata row must win the display fields
    /// over id3, the `source` label must report the winning source (not the
    /// alphabetical `MIN` the old SELECT used), and a higher-priority
    /// `serato` row must in turn win over traktor.
    #[test]
    fn list_tracks_prefers_external_sources_over_id3_and_labels_source() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Filename Title"]);
        // Give id3 a real title so we can prove traktor beats it (not just
        // fills a NULL).
        lib.connection()
            .execute(
                "UPDATE track_metadata_source SET title = 'ID3 Title' \
                 WHERE track_id = ?1 AND source = 'id3'",
                params![ids[0]],
            )
            .unwrap();
        lib.upsert_metadata_source(
            &ids[0],
            "traktor",
            Some("TK Artist"),
            Some("TK Title"),
            Some("TK Album"),
            Some("TK Genre"),
            Some("TK Comment"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();

        let find = |lib: &Library| {
            lib.list_tracks(10, 0)
                .unwrap()
                .into_iter()
                .find(|r| r.id == ids[0])
                .unwrap()
        };

        let row = find(&lib);
        assert_eq!(row.title.as_deref(), Some("TK Title"));
        assert_eq!(row.artist.as_deref(), Some("TK Artist"));
        assert_eq!(row.album.as_deref(), Some("TK Album"));
        assert_eq!(row.genre.as_deref(), Some("TK Genre"));
        assert_eq!(row.comment.as_deref(), Some("TK Comment"));
        assert_eq!(row.source, "traktor");

        // Serato outranks traktor (§8.1).
        lib.upsert_metadata_source(
            &ids[0],
            "serato",
            None,
            Some("SR Title"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let row = find(&lib);
        assert_eq!(row.title.as_deref(), Some("SR Title"));
        // Artist has no serato value → falls through to traktor.
        assert_eq!(row.artist.as_deref(), Some("TK Artist"));
        assert_eq!(row.source, "serato");
    }

    /// Sort companion to the priority-chain regression: the sort
    /// column expression in `TrackSortKey::sql_column` must use
    /// the same COALESCE order as the SELECT, otherwise rows can
    /// sort by one source's value but display another's. Seed
    /// three tracks with id3 titles that intentionally invert the
    /// filename alphabetical order and assert the rows come back
    /// sorted by id3 (the displayed value), not by filename.
    #[test]
    fn list_tracks_sort_by_title_uses_id3_when_present() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["AAA filename", "BBB filename", "CCC filename"]);
        // Filename order ascending is AAA, BBB, CCC. Stamp id3
        // titles that reverse the order so an id3-first sort
        // surfaces ZZZ, YYY, XXX while a filename-first sort
        // would keep AAA, BBB, CCC.
        for (id, t) in ids.iter().zip(["ZZZ id3", "YYY id3", "XXX id3"]) {
            lib.connection()
                .execute(
                    "UPDATE track_metadata_source SET title = ?2 \
                     WHERE track_id = ?1 AND source = 'id3'",
                    params![id, t],
                )
                .unwrap();
        }
        let rows = lib
            .list_tracks_sorted(10, 0, TrackSortKey::Title, true)
            .unwrap();
        assert_eq!(rows[0].title.as_deref(), Some("XXX id3"));
        assert_eq!(rows[1].title.as_deref(), Some("YYY id3"));
        assert_eq!(rows[2].title.as_deref(), Some("ZZZ id3"));
    }

    /// Clicking a folder in another app's library shows what is in it:
    /// every playlist under it, however deep, each track once, the
    /// playlists in the order they were imported and each in its own
    /// order. A folder used to list nothing — it has no tracks of its own
    /// — so the browser could only fold it (Daniel, 2026-11-20).
    #[test]
    fn a_folder_lists_the_tracks_of_the_playlists_under_it() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Alpha", "Bravo", "Charlie", "Delta"]);
        let folder = lib.create_imported_crate("itunes", "Sets", None).unwrap();
        let friday = lib
            .create_imported_crate("itunes", "Friday", Some(folder))
            .unwrap();
        let inner = lib
            .create_imported_crate("itunes", "Late", Some(folder))
            .unwrap();
        let saturday = lib
            .create_imported_crate("itunes", "Saturday", Some(inner))
            .unwrap();
        let elsewhere = lib.create_imported_crate("itunes", "Other", None).unwrap();
        lib.add_track_to_imported_crate(friday, &ids[1], 0).unwrap();
        lib.add_track_to_imported_crate(friday, &ids[0], 1).unwrap();
        // Bravo again, and Charlie, two levels down.
        lib.add_track_to_imported_crate(saturday, &ids[1], 0)
            .unwrap();
        lib.add_track_to_imported_crate(saturday, &ids[2], 1)
            .unwrap();
        lib.add_track_to_imported_crate(elsewhere, &ids[3], 0)
            .unwrap();

        let listed: Vec<String> = lib
            .imported_crate_tracks(folder)
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(listed, vec![ids[1].clone(), ids[0].clone(), ids[2].clone()]);

        // A playlist still lists itself, in its own order.
        let own: Vec<String> = lib
            .imported_crate_tracks(saturday)
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(own, vec![ids[1].clone(), ids[2].clone()]);
    }

    #[test]
    fn imported_crate_and_by_source_reads() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Alpha", "Bravo"]);
        // A traktor playlist mirror holding both tracks (ordinals 0, 1).
        let cr = lib
            .create_imported_crate("traktor", "My Set", None)
            .unwrap();
        lib.add_track_to_imported_crate(cr, &ids[0], 0).unwrap();
        lib.add_track_to_imported_crate(cr, &ids[1], 1).unwrap();
        // Only Alpha carries a traktor metadata row.
        lib.upsert_metadata_source(
            &ids[0],
            "traktor",
            Some("A"),
            Some("Alpha"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();

        let crates = lib.list_imported_crates("traktor").unwrap();
        assert_eq!(crates.len(), 1);
        assert_eq!(crates[0].name, "My Set");
        assert_eq!(crates[0].parent_id, None);
        assert_eq!(crates[0].track_count, 2);
        assert!(lib.list_imported_crates("serato").unwrap().is_empty());

        // Members come back in playlist (ordinal) order.
        let members = lib.imported_crate_tracks(cr).unwrap();
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].id, ids[0]);
        assert_eq!(members[1].id, ids[1]);

        // by-source filter sees only the track with a traktor metadata row.
        let by_src = lib.list_tracks_by_source("traktor", 10, 0).unwrap();
        assert_eq!(by_src.len(), 1);
        assert_eq!(by_src[0].id, ids[0]);
        assert_eq!(lib.count_tracks_by_source("traktor").unwrap(), 1);
        assert_eq!(lib.count_tracks_by_source("serato").unwrap(), 0);
    }

    #[test]
    fn list_tracks_bpm_column_reads_from_active_beatgrid() {
        // M11c.1 contract: TrackRow.bpm comes from
        // `track_beatgrids WHERE is_active = 1`, not from
        // id3.bpm. Land an auto grid by hand (mirrors what the
        // analysis module would do) and assert the row reflects
        // it. Also assert `is_analyzed` flips once `analysis_cache`
        // is stamped.
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["First"]);
        let now = 1_700_000_000_i64;
        lib.connection()
            .execute(
                "INSERT INTO track_beatgrids \
                 (track_id, source, anchor_secs, bpm, is_active, captured_at) \
                 VALUES (?1, 'auto', 0.0, 92.5, 1, ?2)",
                params![ids[0], now],
            )
            .unwrap();
        let fp_id: i64 = lib
            .connection()
            .query_row(
                "SELECT fingerprint_id FROM tracks WHERE id = ?1",
                params![ids[0]],
                |r| r.get(0),
            )
            .unwrap();
        lib.connection()
            .execute(
                "INSERT INTO analysis_cache \
                 (fingerprint_id, has_active_grid, analyzed_at) \
                 VALUES (?1, 1, ?2)",
                params![fp_id, now],
            )
            .unwrap();

        let rows = lib.list_tracks(10, 0).unwrap();
        let row = rows.iter().find(|r| r.id == ids[0]).unwrap();
        assert!((row.bpm.unwrap() - 92.5).abs() < 1e-6);
        assert!(row.is_analyzed);
    }

    #[test]
    fn a_librarys_bpm_shows_until_the_track_has_a_grid() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["The Wave"]);
        lib.upsert_metadata_source(
            &ids[0],
            "itunes",
            Some("SOSA UK"),
            Some("The Wave"),
            None,
            Some("House"),
            None,
            None,
            None,
            None,
            Some(132.0),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let bpm = |lib: &Library| {
            let rows = lib.list_tracks(10, 0).unwrap();
            rows.iter().find(|r| r.id == ids[0]).unwrap().bpm
        };
        assert_eq!(bpm(&lib), Some(132.0), "Apple Music's BPM before analysis");

        lib.connection()
            .execute(
                "INSERT INTO track_beatgrids \
                 (track_id, source, anchor_secs, bpm, is_active, captured_at) \
                 VALUES (?1, 'auto', 0.0, 131.5, 1, 1)",
                params![ids[0]],
            )
            .unwrap();
        assert_eq!(bpm(&lib), Some(131.5), "the grid wins once there is one");
    }

    #[test]
    fn list_tracks_key_column_reads_from_active_track_keys() {
        // M11c.2 contract: TrackRow.key comes from
        // `track_keys WHERE is_active = 1`, *always* Camelot.
        // ID3 TKEY is never read into TrackRow.key (it would
        // break the unanalysed = no key visual contract).
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["KeyTrack"]);
        let now = 1_700_000_000_i64;
        lib.connection()
            .execute(
                "INSERT INTO track_keys \
                 (track_id, source, key_notation, original_notation, confidence, is_active, captured_at) \
                 VALUES (?1, 'auto', '8B', '8B', 0.42, 1, ?2)",
                params![ids[0], now],
            )
            .unwrap();
        let rows = lib.list_tracks(10, 0).unwrap();
        let row = rows.iter().find(|r| r.id == ids[0]).unwrap();
        assert_eq!(row.key.as_deref(), Some("8B"));
        assert!(
            !row.key_disagreement,
            "single source -> never flagged disagreement"
        );
    }

    #[test]
    fn list_tracks_flags_key_disagreement_only_on_parallel_pairs() {
        // PRD §8.3.2 relative-major-aware rule: same Camelot
        // *number* across sources is never flagged (legitimate
        // K-K template ambiguity, e.g. 8B vs 8A). Different
        // Camelot numbers (e.g. 8B vs 5A — C major vs C minor)
        // do flag.
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Relative", "Parallel"]);
        let now = 1_700_000_000_i64;

        // Track 0: 8B (auto) + 8A (serato) — same family,
        // should NOT flag.
        lib.connection()
            .execute(
                "INSERT INTO track_keys (track_id, source, key_notation, original_notation, confidence, is_active, captured_at) \
                 VALUES (?1, 'auto', '8B', '8B', 0.5, 1, ?2), \
                        (?1, 'serato', '8A', '8A', NULL, 0, ?2)",
                params![ids[0], now],
            )
            .unwrap();

        // Track 1: 8B (auto) + 5A (serato) — different families,
        // SHOULD flag.
        lib.connection()
            .execute(
                "INSERT INTO track_keys (track_id, source, key_notation, original_notation, confidence, is_active, captured_at) \
                 VALUES (?1, 'auto', '8B', '8B', 0.5, 1, ?2), \
                        (?1, 'serato', '5A', 'C minor', NULL, 0, ?2)",
                params![ids[1], now],
            )
            .unwrap();

        let rows = lib.list_tracks(10, 0).unwrap();
        let relative = rows.iter().find(|r| r.id == ids[0]).unwrap();
        let parallel = rows.iter().find(|r| r.id == ids[1]).unwrap();
        assert!(
            !relative.key_disagreement,
            "8B vs 8A is a relative-key pair; must not flag"
        );
        assert!(
            parallel.key_disagreement,
            "8B vs 5A is a parallel-key pair; must flag"
        );
    }

    #[test]
    fn list_tracks_paginates_via_limit_offset() {
        let lib = Library::open_in_memory().unwrap();
        seed_tracks(&lib, &["A", "B", "C", "D", "E"]);
        let page1 = lib.list_tracks(2, 0).unwrap();
        let page2 = lib.list_tracks(2, 2).unwrap();
        assert_eq!(page1.len(), 2);
        assert_eq!(page2.len(), 2);
        assert_ne!(page1[0].id, page2[0].id);
    }

    #[test]
    fn search_tracks_matches_via_fts5_suffix() {
        let lib = Library::open_in_memory().unwrap();
        seed_tracks(&lib, &["Workinonit", "Stakes Is High", "Donuts"]);
        let hits = lib.search_tracks("workin", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title.as_deref(), Some("Workinonit"));

        // Multi-token query ANDs the tokens.
        let hits = lib.search_tracks("stakes high", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title.as_deref(), Some("Stakes Is High"));

        // Empty / too-short queries return empty.
        let hits = lib.search_tracks("", 10).unwrap();
        assert!(hits.is_empty());
        let hits = lib.search_tracks("a", 10).unwrap();
        assert!(hits.is_empty());

        // No-match query returns empty.
        let hits = lib.search_tracks("nonexistent", 10).unwrap();
        assert!(hits.is_empty());
    }

    /// A DJ browsing another app's library searches what is in front of
    /// them. Most of those tracks are not in Dub's collection — 2,540 of
    /// 2,654 on the rig, 2026-11-19 — and the collection-only search
    /// answered "no matches" for every one of them.
    #[test]
    fn search_track_ids_finds_tracks_outside_the_collection() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Stakes Is High", "High Tide"]);
        lib.conn
            .execute(
                "UPDATE tracks SET in_collection = 0 WHERE id = ?1",
                params![ids[1]],
            )
            .unwrap();

        let in_collection = lib.search_tracks("high", 10).unwrap();
        assert_eq!(
            in_collection.len(),
            1,
            "the collection search stays in the collection"
        );

        let mut anywhere = lib.search_track_ids("high", 10).unwrap();
        anywhere.sort();
        let mut both = ids.clone();
        both.sort();
        assert_eq!(anywhere, both);

        assert!(lib.search_track_ids("a", 10).unwrap().is_empty());
        assert_eq!(lib.search_track_ids("high", 1).unwrap().len(), 1);

        let anywhere = |hidden: &[&str]| -> Vec<String> {
            let hidden: Vec<String> = hidden.iter().map(|s| (*s).to_string()).collect();
            let mut rows: Vec<String> = lib
                .search_tracks_anywhere("high", 10, &hidden)
                .unwrap()
                .into_iter()
                .map(|r| r.id)
                .collect();
            rows.sort();
            rows
        };
        assert_eq!(
            anywhere(&[]),
            both,
            "the rows of both, not only the collection's"
        );
        assert!(lib.search_tracks_anywhere("a", 10, &[]).unwrap().is_empty());

        // The track outside the collection is known only from Traktor's
        // library. With that library hidden it is not found; in a crate,
        // or in another app's library as well, it is.
        lib.conn
            .execute(
                "INSERT INTO track_metadata_source (track_id, source, title, imported_at) \
                 VALUES (?1, 'traktor', 'High Tide', 1)",
                params![ids[1]],
            )
            .unwrap();
        assert_eq!(anywhere(&[]), both);
        assert_eq!(anywhere(&["traktor"]), vec![ids[0].clone()]);
        lib.conn
            .execute(
                "INSERT INTO track_metadata_source (track_id, source, title, imported_at) \
                 VALUES (?1, 'itunes', 'High Tide', 1)",
                params![ids[1]],
            )
            .unwrap();
        assert_eq!(anywhere(&["traktor"]), both);
        assert_eq!(anywhere(&["traktor", "itunes"]), vec![ids[0].clone()]);
    }

    #[test]
    fn just_imported_filters_by_created_at_threshold() {
        let lib = Library::open_in_memory().unwrap();
        seed_tracks(&lib, &["A", "B"]);
        // strftime('%s','now') is the seed time → all rows are
        // "since the dawn of time"; from-the-future threshold
        // returns empty.
        let none = lib.just_imported(i64::MAX - 1, 10).unwrap();
        assert!(none.is_empty());
        let all = lib.just_imported(0, 10).unwrap();
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn recently_played_returns_empty_when_no_history() {
        let lib = Library::open_in_memory().unwrap();
        seed_tracks(&lib, &["A", "B"]);
        let rows = lib.recently_played(10).unwrap();
        // No play_history rows seeded → empty result, *not* a fallback
        // to all-tracks. Keeps the smart-crate semantics honest.
        assert!(rows.is_empty());
    }

    /// Handcraft one transition pair the way `SessionTracker`
    /// emits it: both rows carry both edge ids.
    fn transition_pair(from: &str, to: &str, ts: i64) -> Vec<crate::HistoryWrite> {
        use crate::{HistoryEventType, HistoryWrite};
        vec![
            HistoryWrite {
                track_id: from.into(),
                deck: 0,
                event: HistoryEventType::TransitionOut,
                timestamp_ms: ts,
                duration_played_ms: None,
                from_track_id: Some(from.into()),
                to_track_id: Some(to.into()),
            },
            HistoryWrite {
                track_id: to.into(),
                deck: 1,
                event: HistoryEventType::TransitionIn,
                timestamp_ms: ts,
                duration_played_ms: None,
                from_track_id: Some(from.into()),
                to_track_id: Some(to.into()),
            },
        ]
    }

    #[test]
    fn record_history_persists_tracker_writes_end_to_end() {
        use crate::{HistoryEventType, SessionTracker};
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B"]);
        let mut tr = SessionTracker::new();
        let t0 = 1_700_000_000_000_i64;
        let min = crate::MIN_TRANSITION_PLAY_MS;
        let mut writes = Vec::new();
        writes.extend(tr.deck_loaded(0, &ids[0], t0));
        writes.extend(tr.play_started(0, t0));
        writes.extend(tr.deck_loaded(1, &ids[1], t0 + min));
        writes.extend(tr.play_started(1, t0 + min));
        writes.extend(tr.play_ended(0, t0 + min + 5_000));
        assert!(writes
            .iter()
            .any(|w| w.event == HistoryEventType::TransitionOut));
        lib.record_history(tr.session_id(), &writes).unwrap();

        let into = lib.played_into(&ids[0], 5).unwrap();
        assert_eq!(into.len(), 1);
        assert_eq!(into[0].track.id, ids[1]);
        assert_eq!(into[0].count, 1);
        assert_eq!(into[0].last_played_ms, t0 + min + 5_000);

        // The 'load' rows flow into Recently Played as before.
        let recent = lib.recently_played(10).unwrap();
        assert_eq!(recent.len(), 2);
    }

    #[test]
    fn played_into_orders_by_count_then_recency() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B", "C"]);
        let t0 = 1_700_000_000_000_i64;
        let mut writes = Vec::new();
        writes.extend(transition_pair(&ids[0], &ids[1], t0));
        writes.extend(transition_pair(&ids[0], &ids[1], t0 + 1_000));
        writes.extend(transition_pair(&ids[0], &ids[2], t0 + 2_000));
        lib.record_history("s1", &writes).unwrap();

        let into = lib.played_into(&ids[0], 5).unwrap();
        assert_eq!(into.len(), 2);
        // A→B twice beats A→C once despite C being more recent.
        assert_eq!(into[0].track.id, ids[1]);
        assert_eq!(into[0].count, 2);
        assert_eq!(into[1].track.id, ids[2]);

        // Nothing recorded out of B.
        assert!(lib.played_into(&ids[1], 5).unwrap().is_empty());
    }

    #[test]
    fn record_history_rejects_unknown_track_id() {
        let lib = Library::open_in_memory().unwrap();
        seed_tracks(&lib, &["A"]);
        let writes = transition_pair("nope-1", "nope-2", 1_000);
        assert!(lib.record_history("s1", &writes).is_err());
    }

    #[test]
    fn session_history_lists_session_plays_newest_first_with_from_edge() {
        use crate::{HistoryEventType, HistoryWrite};
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B"]);
        let t0 = 1_700_000_000_000_i64;
        let start = |track: &str, deck: u32, ts: i64| HistoryWrite {
            track_id: track.into(),
            deck,
            event: HistoryEventType::PlayStart,
            timestamp_ms: ts,
            duration_played_ms: None,
            from_track_id: None,
            to_track_id: None,
        };
        let mut writes = vec![start(&ids[0], 0, t0), start(&ids[1], 1, t0 + 60_000)];
        writes.extend(transition_pair(&ids[0], &ids[1], t0 + 90_000));
        lib.record_history("s1", &writes).unwrap();
        // A second session that must not bleed into s1's history.
        lib.record_history("s2", &[start(&ids[0], 0, t0 + 200_000)])
            .unwrap();

        let plays = lib.session_history("s1", 10).unwrap();
        assert_eq!(plays.len(), 2);
        // Newest-first: B (started later) leads.
        assert_eq!(plays[0].track.id, ids[1]);
        assert_eq!(plays[0].first_played_ms, t0 + 60_000);
        assert_eq!(plays[0].from_track_title.as_deref(), Some("A"));
        assert_eq!(plays[1].track.id, ids[0]);
        assert_eq!(plays[1].from_track_title, None);

        assert!(lib.session_history("unknown", 10).unwrap().is_empty());
    }

    #[test]
    fn list_files_for_scan_returns_unchecked_first() {
        // PRD §8.5.5: the scanner prioritises rows that have
        // never been checked. Two seeded tracks → two file rows
        // → first batch returns both with `was_missing = false`
        // and `last_checked_at = NULL`-ordered first.
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B"]);
        let rows = lib.list_files_for_scan(10).unwrap();
        assert_eq!(rows.len(), 2);
        for r in &rows {
            assert!(!r.was_missing);
            assert!(ids.contains(&r.track_id));
            assert_eq!(r.mount_point.as_deref(), Some("/"));
        }
    }

    #[test]
    fn mark_file_state_flips_is_missing_and_stamps_checked_at() {
        let lib = Library::open_in_memory().unwrap();
        let _ids = seed_tracks(&lib, &["A"]);
        let row = lib.list_files_for_scan(1).unwrap().pop().unwrap();
        assert!(!row.was_missing);
        lib.mark_file_state(row.file_id, true, 1_700_000_000)
            .unwrap();
        // Re-list: same row should now have was_missing=true and
        // sort *last* because it's been checked once.
        let next = lib.list_files_for_scan(1).unwrap().pop().unwrap();
        assert!(next.was_missing);
        assert_eq!(next.file_id, row.file_id);
    }

    #[test]
    fn missing_track_count_only_counts_fully_unreachable_tracks() {
        // Two tracks; one gets a second healthy file row before
        // its first is marked missing, the other only ever had
        // one file row.
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["StillReachable", "Lost"]);
        // Second healthy file for the first track.
        lib.upsert_track_file(
            &ids[0],
            "11111111-1111-1111-1111-111111111111",
            "test/StillReachable-copy.wav",
            Some("wav"),
            Some(44_100),
            None,
            Some(1),
            Some(123_456),
            Some(1_700_000_000),
        )
        .unwrap();
        // Mark every file of the first track *except* the new one
        // missing; mark the only file of the second track missing.
        let all = lib.list_files_for_scan(10).unwrap();
        for r in all {
            if r.relative_path != "test/StillReachable-copy.wav" {
                lib.mark_file_state(r.file_id, true, 1_700_000_001).unwrap();
            }
        }
        // The first track has at least one healthy file → not
        // missing. The second has zero → missing.
        let n = lib.missing_track_count().unwrap();
        assert_eq!(n, 1);
        let rows = lib.list_missing_tracks(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].track_id, ids[1]);
        // Filename derived from the most-recent relative_path.
        assert_eq!(rows[0].last_filename.as_deref(), Some("Lost.wav"));

        // The browser's list is the same one track.
        let listed = lib.missing_track_rows(10).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, ids[1]);

        // Only a missing track can be removed this way.
        assert!(!lib.remove_track_if_missing(&ids[0]).unwrap());
        assert!(lib.track_row_by_id(&ids[0]).unwrap().is_some());
        assert!(lib.remove_track_if_missing(&ids[1]).unwrap());
        assert!(lib.track_row_by_id(&ids[1]).unwrap().is_none());
        assert_eq!(lib.missing_track_count().unwrap(), 0);
        assert!(!lib.remove_track_if_missing(&ids[1]).unwrap());
    }

    #[test]
    fn a_track_on_an_unplugged_drive_is_not_a_track_that_is_gone() {
        let mut lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Here", "Deleted", "OnTheSsd", "OnBoth"]);
        let ssd = DiscoveredVolume {
            volume_uuid: "22222222-2222-2222-2222-222222222222".into(),
            mount_point: PathBuf::from("/Volumes/Touring SSD"),
            display_name: "Touring SSD".into(),
            is_internal: false,
        };
        lib.upsert_volume(&ssd).unwrap();
        for id in &ids[2..] {
            lib.upsert_track_file(
                id,
                &ssd.volume_uuid,
                &format!("{id}.wav"),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        }
        // "OnTheSsd" has no other file; "OnBoth" lost its internal one too.
        lib.conn
            .execute(
                "DELETE FROM track_files WHERE track_id = ?1 AND volume_uuid != ?2",
                params![ids[2], ssd.volume_uuid],
            )
            .unwrap();
        for row in lib.list_files_for_scan(10).unwrap() {
            if row.track_id != ids[0] {
                lib.mark_file_state(row.file_id, true, 1).unwrap();
            }
        }

        lib.is_mounted = |_, mount| mount == Path::new("/");
        let split = lib.split_missing(&ids).unwrap();
        assert_eq!(split.gone, vec![ids[1].clone()]);
        assert_eq!(split.unplugged, ids[2..].to_vec());
        assert_eq!(split.drives, vec!["Touring SSD".to_string()]);

        // Plugged in, and still not there: gone like the other.
        lib.is_mounted = |_, _| true;
        let split = lib.split_missing(&ids).unwrap();
        assert_eq!(split.gone, ids[1..].to_vec());
        assert!(split.unplugged.is_empty() && split.drives.is_empty());
    }

    #[test]
    fn relocate_track_inserts_new_path_and_clears_missing_state() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Workinonit"]);
        // Mark the original file missing.
        let orig = lib.list_files_for_scan(1).unwrap().pop().unwrap();
        lib.mark_file_state(orig.file_id, true, 1_700_000_000)
            .unwrap();
        assert_eq!(lib.missing_track_count().unwrap(), 1);

        // Relocate to a new path. PRD §8.5.5: the original row
        // stays on record (no deletion); a new track_files row
        // appears and the track count drops back to 0 missing.
        lib.relocate_track(
            &ids[0],
            "11111111-1111-1111-1111-111111111111",
            "relocated/Workinonit.wav",
            Some("wav"),
            Some(44_100),
            Some(1),
            Some(234_567),
            Some(1_700_000_100),
        )
        .unwrap();
        assert_eq!(lib.missing_track_count().unwrap(), 0);
        // Both file rows still exist (original + relocated).
        let count: i64 = lib
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM track_files WHERE track_id = ?1",
                params![ids[0]],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn list_tracks_populates_primary_file_columns() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["First"]);
        let rows = lib.list_tracks(10, 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, ids[0]);
        assert_eq!(
            rows[0].primary_volume_uuid.as_deref(),
            Some("11111111-1111-1111-1111-111111111111")
        );
        // seed_tracks registers the volume with mount_point = "/".
        assert_eq!(rows[0].primary_volume_mount_point.as_deref(), Some("/"));
        assert_eq!(
            rows[0].primary_relative_path.as_deref(),
            Some("test/First.wav")
        );
    }

    #[test]
    fn track_row_returns_most_recent_track_file_on_multi_file_track() {
        // A track gets re-imported from a different path (e.g. the
        // DJ moved it). track_files now has two rows; the browser
        // must surface the *newer* one because that's the one the
        // user can still reach.
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Workinonit"]);
        // Second file row, newer `last_seen_at`.
        lib.upsert_track_file(
            &ids[0],
            "11111111-1111-1111-1111-111111111111",
            "moved/Workinonit.wav",
            Some("wav"),
            Some(44_100),
            None,
            Some(1),
            Some(123_456),
            Some(2_000_000_000),
        )
        .unwrap();
        let rows = lib.list_tracks(10, 0).unwrap();
        assert_eq!(
            rows[0].primary_relative_path.as_deref(),
            Some("moved/Workinonit.wav")
        );
    }

    #[test]
    fn record_load_appears_in_recently_played_newest_first() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["First", "Second", "Third"]);
        // Three loads, oldest → newest. Recently Played should
        // return newest first (last load wins).
        lib.record_load(&ids[0], 0, 1_700_000_000_000).unwrap();
        lib.record_load(&ids[1], 1, 1_700_000_001_000).unwrap();
        lib.record_load(&ids[2], 0, 1_700_000_002_000).unwrap();

        let rows = lib.recently_played(10).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id, ids[2]);
        assert_eq!(rows[1].id, ids[1]);
        assert_eq!(rows[2].id, ids[0]);
    }

    #[test]
    fn record_load_idempotent_for_same_track_uses_latest_timestamp() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B"]);
        // Two loads of the same track; "Recently Played" must
        // show it once (DISTINCT track_id) at the *latest*
        // timestamp.
        lib.record_load(&ids[0], 0, 1_700_000_000_000).unwrap();
        lib.record_load(&ids[1], 0, 1_700_000_001_000).unwrap();
        lib.record_load(&ids[0], 1, 1_700_000_002_000).unwrap();
        let rows = lib.recently_played(10).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, ids[0]);
        assert_eq!(rows[1].id, ids[1]);
    }

    #[test]
    fn record_load_rejects_unknown_track_id() {
        let lib = Library::open_in_memory().unwrap();
        seed_tracks(&lib, &["A"]);
        // FK constraint catches a stale Apple-side selection
        // pointing at a track that was deleted between selection
        // and load.
        let err = lib.record_load("ffffffff-0000-0000-0000-000000000000", 0, 1_700_000_000_000);
        assert!(err.is_err());
    }

    #[test]
    fn list_tracks_sorted_orders_by_title_ascending() {
        let lib = Library::open_in_memory().unwrap();
        seed_tracks(&lib, &["Cherry", "Apple", "Banana"]);
        let rows = lib
            .list_tracks_sorted(10, 0, TrackSortKey::Title, true)
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].title.as_deref(), Some("Apple"));
        assert_eq!(rows[1].title.as_deref(), Some("Banana"));
        assert_eq!(rows[2].title.as_deref(), Some("Cherry"));
    }

    #[test]
    fn list_tracks_sorted_descending_inverts_order() {
        let lib = Library::open_in_memory().unwrap();
        seed_tracks(&lib, &["Cherry", "Apple", "Banana"]);
        let rows = lib
            .list_tracks_sorted(10, 0, TrackSortKey::Title, false)
            .unwrap();
        assert_eq!(rows[0].title.as_deref(), Some("Cherry"));
        assert_eq!(rows[2].title.as_deref(), Some("Apple"));
    }

    #[test]
    fn list_tracks_sorted_is_case_insensitive() {
        let lib = Library::open_in_memory().unwrap();
        // "abba" and "ABBA" should sort adjacent under NOCASE
        // collation; without it, the entire uppercase block would
        // precede the lowercase block.
        seed_tracks(&lib, &["abba", "Zoso", "ABBA"]);
        let rows = lib
            .list_tracks_sorted(10, 0, TrackSortKey::Title, true)
            .unwrap();
        // abba / ABBA in some order, Zoso last.
        assert!(matches!(rows[0].title.as_deref(), Some("abba" | "ABBA")));
        assert!(matches!(rows[1].title.as_deref(), Some("abba" | "ABBA")));
        assert_eq!(rows[2].title.as_deref(), Some("Zoso"));
    }

    #[test]
    fn list_tracks_sorted_nulls_sort_last_in_both_directions() {
        // M11c.1 changed TrackRow.bpm to read from
        // `track_beatgrids` (active row), not from
        // `track_metadata_source.bpm`. Seed two tracks, give one
        // of them an active auto grid; the row without a grid is
        // the NULL-BPM case and must sort last in both directions.
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["With Bpm", "Also With Bpm"]);
        let now = 1_700_000_000_i64;
        lib.connection()
            .execute(
                "INSERT INTO track_beatgrids \
                 (track_id, source, anchor_secs, bpm, is_active, captured_at) \
                 VALUES (?1, 'auto', 0.0, 140.0, 1, ?2)",
                params![ids[1], now],
            )
            .unwrap();
        let asc = lib
            .list_tracks_sorted(10, 0, TrackSortKey::Bpm, true)
            .unwrap();
        // NULL row (ids[0] — no grid) must be last in ASC.
        assert_eq!(asc[1].id, ids[0]);
        let desc = lib
            .list_tracks_sorted(10, 0, TrackSortKey::Bpm, false)
            .unwrap();
        // NULL row stays last in DESC too.
        assert_eq!(desc[1].id, ids[0]);
    }

    #[test]
    fn ripped_tracks_are_the_ones_in_the_rips_folder_latest_side_first() {
        let lib = Library::open_in_memory().unwrap();
        let sides = [
            (
                "Test 1",
                "Users/dj/Music/Dub/Rips/20260705-235849/01 Test 1.flac",
            ),
            ("Bought", "Users/dj/Music/Bought.flac"),
            (
                "What Go Around",
                "Users/dj/Music/Dub/Rips/20261231-134906/What Go Around.flac",
            ),
            (
                "A to the K",
                "Users/dj/Music/Dub/Rips/20261231-134906/A to the K.flac",
            ),
            ("Not ours", "Users/dj/Music/Dub/Rips old/A.flac"),
        ];
        let titles: Vec<_> = sides.iter().map(|(title, _)| *title).collect();
        let ids = seed_tracks(&lib, &titles);
        for (id, (_, path)) in ids.iter().zip(sides) {
            lib.conn
                .execute(
                    "UPDATE track_files SET relative_path = ?2 WHERE track_id = ?1",
                    params![id, path],
                )
                .unwrap();
        }
        let volume = "11111111-1111-1111-1111-111111111111";
        let list = |volume, limit| {
            let rows = lib
                .list_ripped_tracks(volume, "Users/dj/Music/Dub/Rips", limit)
                .unwrap();
            rows.into_iter()
                .map(|r| r.title.unwrap_or_default())
                .collect::<Vec<_>>()
        };
        assert_eq!(list(volume, 10), ["What Go Around", "A to the K", "Test 1"]);
        assert_eq!(list(volume, 2), ["What Go Around", "A to the K"]);
        assert!(list("another disk", 10).is_empty());
    }

    #[test]
    fn resolve_track_path_joins_volume_to_relative_path() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Workinonit"]);
        let path = lib.resolve_track_path(&ids[0]).unwrap().unwrap();
        assert_eq!(path, PathBuf::from("/").join("test/Workinonit.wav"));
        // Bogus id → None, not error.
        let missing = lib
            .resolve_track_path("00000000-0000-0000-0000-000000000000")
            .unwrap();
        assert!(missing.is_none());
    }

    // === Dub crates (M11d-next) ==========================================

    #[test]
    fn create_crate_returns_id_and_lists_with_zero_tracks() {
        let lib = Library::open_in_memory().unwrap();
        let id = lib.create_crate("Reggae 45s", None).unwrap();
        assert!(id > 0);
        let crates = lib.list_crates().unwrap();
        assert_eq!(crates.len(), 1);
        assert_eq!(crates[0].id, id);
        assert_eq!(crates[0].name, "Reggae 45s");
        assert_eq!(crates[0].parent_id, None);
        assert_eq!(crates[0].track_count, 0);
    }

    #[test]
    fn create_crate_rejects_duplicate_sibling_name() {
        let lib = Library::open_in_memory().unwrap();
        lib.create_crate("Dubplates", None).unwrap();
        let err = lib.create_crate("Dubplates", None).unwrap_err();
        assert!(
            matches!(err, LibraryError::CrateNameConflict { ref name } if name == "Dubplates"),
            "expected CrateNameConflict, got {err:?}"
        );
    }

    #[test]
    fn nested_crate_can_reuse_sibling_name_under_different_parent() {
        let lib = Library::open_in_memory().unwrap();
        let parent_a = lib.create_crate("Sets", None).unwrap();
        let parent_b = lib.create_crate("Archive", None).unwrap();
        // "Friday" under two different parents is allowed; the UNIQUE
        // constraint is scoped to (parent_crate_id, name).
        lib.create_crate("Friday", Some(parent_a)).unwrap();
        lib.create_crate("Friday", Some(parent_b)).unwrap();
        let crates = lib.list_crates().unwrap();
        assert_eq!(crates.len(), 4);
    }

    #[test]
    fn rename_crate_changes_name_and_flags_conflicts() {
        let lib = Library::open_in_memory().unwrap();
        let id = lib.create_crate("Workhouse", None).unwrap();
        lib.create_crate("Taken", None).unwrap();
        lib.rename_crate(id, "Workshop").unwrap();
        assert_eq!(lib.list_crates().unwrap()[0].name, "Taken");
        // Renaming onto a sibling's name conflicts.
        let conflict = lib.rename_crate(id, "Taken").unwrap_err();
        assert!(matches!(conflict, LibraryError::CrateNameConflict { .. }));
        // Renaming a non-existent crate is CrateNotFound.
        let missing = lib.rename_crate(9999, "Whatever").unwrap_err();
        assert!(matches!(
            missing,
            LibraryError::CrateNotFound { crate_id: 9999 }
        ));
    }

    #[test]
    fn delete_crate_cascades_membership_and_children() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B"]);
        let parent = lib.create_crate("Parent", None).unwrap();
        let child = lib.create_crate("Child", Some(parent)).unwrap();
        lib.add_track_to_crate(parent, &ids[0]).unwrap();
        lib.add_track_to_crate(child, &ids[1]).unwrap();
        lib.delete_crate(parent).unwrap();
        // Parent + cascaded child are both gone.
        assert!(lib.list_crates().unwrap().is_empty());
        // crate_tracks rows for both crates cascaded away; the tracks
        // themselves survive.
        assert_eq!(lib.track_count().unwrap(), 2);
        // Deleting a missing crate is CrateNotFound.
        let missing = lib.delete_crate(parent).unwrap_err();
        assert!(matches!(missing, LibraryError::CrateNotFound { .. }));
    }

    #[test]
    fn add_track_is_idempotent_and_counts_members() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["One", "Two"]);
        let id = lib.create_crate("Bag", None).unwrap();
        assert!(lib.add_track_to_crate(id, &ids[0]).unwrap());
        // Re-adding the same track is a no-op.
        assert!(!lib.add_track_to_crate(id, &ids[0]).unwrap());
        assert!(lib.add_track_to_crate(id, &ids[1]).unwrap());
        assert_eq!(lib.list_crates().unwrap()[0].track_count, 2);
    }

    #[test]
    fn add_track_validates_crate_and_track_existence() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["Real"]);
        let id = lib.create_crate("Bag", None).unwrap();
        // Unknown crate.
        let no_crate = lib.add_track_to_crate(4242, &ids[0]).unwrap_err();
        assert!(matches!(
            no_crate,
            LibraryError::CrateNotFound { crate_id: 4242 }
        ));
        // Unknown track.
        let no_track = lib
            .add_track_to_crate(id, "00000000-0000-0000-0000-000000000000")
            .unwrap_err();
        assert!(matches!(no_track, LibraryError::TrackNotFound { .. }));
    }

    #[test]
    fn list_crate_tracks_returns_members_in_insertion_order() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["First", "Second", "Third"]);
        let id = lib.create_crate("Order", None).unwrap();
        lib.add_track_to_crate(id, &ids[0]).unwrap();
        lib.add_track_to_crate(id, &ids[1]).unwrap();
        lib.add_track_to_crate(id, &ids[2]).unwrap();
        let rows = lib.list_crate_tracks(id).unwrap();
        let got: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(got, vec![&ids[0], &ids[1], &ids[2]]);
    }

    #[test]
    fn remove_track_is_idempotent() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["X"]);
        let id = lib.create_crate("C", None).unwrap();
        lib.add_track_to_crate(id, &ids[0]).unwrap();
        lib.remove_track_from_crate(id, &ids[0]).unwrap();
        assert!(lib.list_crate_tracks(id).unwrap().is_empty());
        // Removing again is a successful no-op.
        lib.remove_track_from_crate(id, &ids[0]).unwrap();
    }

    #[test]
    fn set_crate_track_order_rewrites_ordinals() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B", "C"]);
        let id = lib.create_crate("Reorder", None).unwrap();
        for t in &ids {
            lib.add_track_to_crate(id, t).unwrap();
        }
        // Reverse the order.
        let reversed: Vec<&str> = vec![ids[2].as_str(), ids[1].as_str(), ids[0].as_str()];
        lib.set_crate_track_order(id, &reversed).unwrap();
        let got: Vec<String> = lib
            .list_crate_tracks(id)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(got, vec![ids[2].clone(), ids[1].clone(), ids[0].clone()]);
    }

    #[test]
    fn add_track_appends_after_reorder() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B", "C"]);
        let id = lib.create_crate("Append", None).unwrap();
        lib.add_track_to_crate(id, &ids[0]).unwrap();
        lib.add_track_to_crate(id, &ids[1]).unwrap();
        // Reorder so B is first, then add C — C should land last.
        lib.set_crate_track_order(id, &[ids[1].as_str(), ids[0].as_str()])
            .unwrap();
        lib.add_track_to_crate(id, &ids[2]).unwrap();
        let got: Vec<String> = lib
            .list_crate_tracks(id)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(got, vec![ids[1].clone(), ids[0].clone(), ids[2].clone()]);
    }

    #[test]
    fn external_source_track_is_browse_only_until_promoted() {
        // PRD §8.4.1: an external-library scan mints a `tracks` row but
        // leaves it out of the collection until played. Simulate that —
        // an identity + a 'serato' metadata row, never promoted.
        let lib = Library::open_in_memory().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        lib.insert_track(&id, None, None, None).unwrap();
        lib.upsert_metadata_source(
            &id,
            "serato",
            Some("Artist"),
            Some("Browse Only"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();

        // Not a collection member: absent from All Tracks, search, and
        // the count — but present under its source node.
        assert!(lib.list_tracks(100, 0).unwrap().is_empty());
        assert!(lib.search_tracks("Browse", 100).unwrap().is_empty());
        assert_eq!(lib.track_count().unwrap(), 0);
        let by_source = lib.list_tracks_by_source("serato", 100, 0).unwrap();
        assert_eq!(by_source.len(), 1, "node browsing ignores membership");
        assert_eq!(by_source[0].id, id);

        // Promotion (what a play does) pulls it into the collection,
        // without removing it from the node.
        lib.promote_to_collection(&id).unwrap();
        let all = lib.list_tracks(100, 0).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, id);
        assert_eq!(lib.search_tracks("Browse", 100).unwrap().len(), 1);
        assert_eq!(lib.track_count().unwrap(), 1);
        assert_eq!(
            lib.list_tracks_by_source("serato", 100, 0).unwrap().len(),
            1
        );
    }

    #[test]
    fn promote_to_collection_is_idempotent() {
        let lib = Library::open_in_memory().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        lib.insert_track(&id, None, None, None).unwrap();
        lib.promote_to_collection(&id).unwrap();
        lib.promote_to_collection(&id).unwrap();
        assert_eq!(lib.track_count().unwrap(), 1);
    }

    #[test]
    fn user_rating_and_color_surface_and_clear() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A"]);
        let id = &ids[0];
        let row0 = lib.list_tracks(10, 0).unwrap();
        assert_eq!(row0[0].rating, None);
        assert_eq!(row0[0].color, None);

        lib.set_user_rating(id, Some(4)).unwrap();
        lib.set_track_color(id, Some("red")).unwrap();
        let row1 = lib.list_tracks(10, 0).unwrap();
        assert_eq!(row1[0].rating, Some(4));
        assert_eq!(row1[0].color.as_deref(), Some("red"));

        lib.set_user_rating(id, None).unwrap();
        lib.set_track_color(id, None).unwrap();
        let row2 = lib.list_tracks(10, 0).unwrap();
        assert_eq!(row2[0].rating, None);
        assert_eq!(row2[0].color, None);
    }

    #[test]
    fn itunes_rating_surfaces_and_user_rating_overrides() {
        let lib = Library::open_in_memory().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        lib.insert_track(&id, None, None, None).unwrap();
        lib.promote_to_collection(&id).unwrap();
        lib.upsert_metadata_source(
            &id,
            "itunes",
            Some("A"),
            Some("T"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(3),
            None,
        )
        .unwrap();
        assert_eq!(lib.list_tracks(10, 0).unwrap()[0].rating, Some(3));
        // User rating wins over the imported one.
        lib.set_user_rating(&id, Some(5)).unwrap();
        assert_eq!(lib.list_tracks(10, 0).unwrap()[0].rating, Some(5));
        // Clearing it falls back to the imported rating again.
        lib.set_user_rating(&id, None).unwrap();
        assert_eq!(lib.list_tracks(10, 0).unwrap()[0].rating, Some(3));
    }

    #[test]
    fn itunes_only_track_surfaces_its_metadata() {
        // Regression: an iTunes-only track must show its title / artist /
        // album / genre / year, not render as "untitled". The browse
        // query joins the `itunes` source into the §8.1 display chain
        // (Apple Music tracks were showing blank before v8).
        let lib = Library::open_in_memory().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        lib.insert_track(&id, None, None, None).unwrap();
        lib.promote_to_collection(&id).unwrap();
        lib.upsert_metadata_source(
            &id,
            "itunes",
            Some("Burial"),
            Some("Archangel"),
            Some("Untrue"),
            Some("Dubstep"),
            None,
            None,
            Some(2007),
            Some(2),
            None,
            None,
            None,
            Some(5),
            None,
        )
        .unwrap();
        let rows = lib.list_tracks(10, 0).unwrap();
        let row = &rows[0];
        assert_eq!(row.title.as_deref(), Some("Archangel"));
        assert_eq!(row.artist.as_deref(), Some("Burial"));
        assert_eq!(row.album.as_deref(), Some("Untrue"));
        assert_eq!(row.genre.as_deref(), Some("Dubstep"));
        assert_eq!(row.year, Some(2007));
        assert_eq!(row.track_number, Some(2));
        assert_eq!(row.source, "itunes");
        assert_eq!(row.rating, Some(5));
    }

    #[test]
    fn per_source_color_surfaces_and_user_color_overrides() {
        let lib = Library::open_in_memory().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        lib.insert_track(&id, None, None, None).unwrap();
        lib.promote_to_collection(&id).unwrap();
        lib.upsert_metadata_source(
            &id,
            "rekordbox",
            Some("A"),
            Some("T"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        // Imported per-source colour surfaces (schema v9 COALESCE).
        lib.set_metadata_source_color(&id, "rekordbox", Some("blue"))
            .unwrap();
        assert_eq!(
            lib.list_tracks(10, 0).unwrap()[0].color.as_deref(),
            Some("blue")
        );
        // The DJ's own colour wins over the imported one.
        lib.set_track_color(&id, Some("red")).unwrap();
        assert_eq!(
            lib.list_tracks(10, 0).unwrap()[0].color.as_deref(),
            Some("red")
        );
        // Clearing the user colour falls back to the imported one.
        lib.set_track_color(&id, None).unwrap();
        assert_eq!(
            lib.list_tracks(10, 0).unwrap()[0].color.as_deref(),
            Some("blue")
        );
    }

    #[test]
    fn favorite_dub_crate_slot_round_trips_and_clears() {
        let lib = Library::open_in_memory().unwrap();
        let ids = seed_tracks(&lib, &["A", "B", "C"]);
        let crate_id = lib.create_crate("My Set", None).unwrap();
        lib.add_track_to_crate(crate_id, &ids[0]).unwrap();
        lib.add_track_to_crate(crate_id, &ids[1]).unwrap();
        lib.set_favorite_dub_crate(0, crate_id).unwrap();

        let slots = lib.list_favorite_slots().unwrap();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].slot_index, 0);
        assert_eq!(slots[0].kind, "dub_crate");
        assert_eq!(slots[0].label, "My Set");
        assert_eq!(slots[0].resolved_id, Some(crate_id));
        assert_eq!(lib.favorite_slot_tracks(0).unwrap().len(), 2);

        lib.clear_favorite_slot(0).unwrap();
        assert!(lib.list_favorite_slots().unwrap().is_empty());
        assert!(lib.favorite_slot_tracks(0).unwrap().is_empty());
    }

    #[test]
    fn favorite_imported_slot_resolves_by_path_across_reimport() {
        // An imported favourite is keyed by (source, name-path), so it
        // survives the truncate-and-rewrite of the mirror on a re-scan
        // even though `imported_crates.id` changes underneath it.
        let lib = Library::open_in_memory().unwrap();
        let now = 1_700_000_000_i64;
        lib.connection()
            .execute(
                "INSERT INTO imported_crates \
                 (id, source, name, parent_imported_crate_id, imported_at) \
                 VALUES (1, 'serato', 'Hip Hop', NULL, ?1), \
                        (2, 'serato', '90s', 1, ?1)",
                params![now],
            )
            .unwrap();
        lib.set_favorite_imported_crate(0, 2).unwrap();
        let slots = lib.list_favorite_slots().unwrap();
        assert_eq!(slots[0].kind, "imported_crate");
        assert_eq!(slots[0].source.as_deref(), Some("serato"));
        assert_eq!(slots[0].label, "90s");
        assert_eq!(slots[0].resolved_id, Some(2));

        // Re-scan: same tree, brand-new ids.
        lib.connection()
            .execute("DELETE FROM imported_crates", [])
            .unwrap();
        lib.connection()
            .execute(
                "INSERT INTO imported_crates \
                 (id, source, name, parent_imported_crate_id, imported_at) \
                 VALUES (10, 'serato', 'Hip Hop', NULL, ?1), \
                        (11, 'serato', '90s', 10, ?1)",
                params![now],
            )
            .unwrap();
        let slots = lib.list_favorite_slots().unwrap();
        assert_eq!(
            slots[0].resolved_id,
            Some(11),
            "path key must resolve to the new id after a re-scan"
        );

        // A path that no longer exists resolves to None (no panic).
        lib.connection()
            .execute("DELETE FROM imported_crates WHERE id = 11", [])
            .unwrap();
        assert_eq!(lib.list_favorite_slots().unwrap()[0].resolved_id, None);
        assert!(lib.favorite_slot_tracks(0).unwrap().is_empty());
    }

    // ---- M11d-columns: configurable column plumbing (PRD §8.5.3.1) ----

    /// A track with two sources that disagree about it, a file row on a
    /// known volume, one crate, and one play — everything the
    /// configurable groups read from.
    fn seed_column_fixture(lib: &Library) -> String {
        let track = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".to_string();
        lib.upsert_volume(&DiscoveredVolume {
            volume_uuid: "11112222-3333-4444-5555-666677778888".to_string(),
            mount_point: PathBuf::from("/Volumes/Crates"),
            display_name: "Crates".to_string(),
            is_internal: false,
        })
        .unwrap();
        lib.insert_track(&track, None, Some(240_000), None).unwrap();
        lib.upsert_track_file(
            &track,
            "11112222-3333-4444-5555-666677778888",
            "Hip Hop/apache.flac",
            Some("flac"),
            Some(44_100),
            Some(24),
            Some(2),
            Some(4_096),
            Some(1_700_000_000),
        )
        .unwrap();
        lib.upsert_metadata_source(
            &track,
            "id3",
            Some("Incredible Bongo Band"),
            Some("Apache"),
            Some("Bongo Rock"),
            None,
            Some("energy 8"),
            None,
            Some(1973),
            None,
            Some(115.0),
            Some("8A"),
            None,
            None,
            None,
        )
        .unwrap();
        lib.upsert_metadata_source(
            &track,
            "serato",
            Some("Incredible Bongo Band"),
            Some("Apache"),
            None,
            None,
            None,
            None,
            None,
            None,
            Some(57.5),
            Some("8B"),
            None,
            None,
            None,
        )
        .unwrap();
        track
    }

    fn insert_grid(lib: &Library, track: &str, source: &str, anchor_secs: f64, bpm: f64) {
        lib.connection()
            .execute(
                "INSERT INTO track_beatgrids \
                 (track_id, source, anchor_secs, bpm, is_active, captured_at) \
                 VALUES (?1, ?2, ?3, ?4, 0, 0)",
                params![track, source, anchor_secs, bpm],
            )
            .unwrap();
    }

    fn activate(lib: &Library, track: &str, source: &str) {
        let conn = lib.connection();
        conn.execute(
            "UPDATE track_beatgrids SET is_active = 0 WHERE track_id = ?1",
            params![track],
        )
        .unwrap();
        conn.execute(
            "UPDATE track_beatgrids SET is_active = 1 WHERE track_id = ?1 AND source = ?2",
            params![track, source],
        )
        .unwrap();
    }

    fn disagrees(lib: &Library, track: &str) -> bool {
        lib.track_row_by_id(track)
            .unwrap()
            .unwrap()
            .bpm_disagreement
    }

    fn extras_for(lib: &Library, track: &str) -> Vec<ColumnValue> {
        lib.track_row_by_id(track)
            .unwrap()
            .expect("fixture track resolves")
            .extras
    }

    /// PRD §8.5.3.1: "disabled columns cost zero query time". The
    /// default handle must generate the query the browser used before
    /// the registry existed — no extra expressions, no extra joins, and
    /// no extra columns projected out of the primary-file subquery.
    #[test]
    fn an_empty_column_set_adds_nothing_to_the_query() {
        let lib = Library::open_in_memory().unwrap();
        let sql = &lib.track_select;
        assert!(!sql.contains(" AS x0"), "no configurable expression");
        for alias in ["track_beatgrids xg", "track_keys xk", ") xc ", ") xh "] {
            assert!(!sql.contains(alias), "{alias} must not be joined");
        }
        assert!(
            sql.contains("SELECT tf.track_id, tf.volume_uuid, tf.relative_path FROM"),
            "primary-file subquery projects only what the fixed row needs"
        );
    }

    /// The migration-trust feature: Serato's tempo claim next to
    /// Dub's, in the same row, sortable by the difference.
    #[test]
    fn per_source_columns_show_each_source_verbatim() {
        let mut lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        lib.set_extra_columns(ColumnSet::new([
            LibraryColumnId::PerSource(MetadataSource::Serato, MetadataField::Bpm),
            LibraryColumnId::PerSource(MetadataSource::Id3, MetadataField::Bpm),
            LibraryColumnId::PerSource(MetadataSource::Serato, MetadataField::Key),
            LibraryColumnId::PerSource(MetadataSource::Id3, MetadataField::Comment),
            LibraryColumnId::PerSource(MetadataSource::Traktor, MetadataField::Bpm),
        ]));

        assert_eq!(
            extras_for(&lib, &track),
            vec![
                ColumnValue::Real(57.5),
                ColumnValue::Real(115.0),
                ColumnValue::Text("8B".to_string()),
                ColumnValue::Text("energy 8".to_string()),
                ColumnValue::Empty,
            ],
            "cells come back in the configured order; an absent source is Empty"
        );
    }

    #[test]
    fn changing_the_column_set_changes_the_cells() {
        let mut lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        lib.set_extra_columns(ColumnSet::new([LibraryColumnId::Codec]));
        assert_eq!(
            extras_for(&lib, &track),
            vec![ColumnValue::Text("flac".to_string())]
        );

        lib.set_extra_columns(ColumnSet::new([
            LibraryColumnId::SampleRate,
            LibraryColumnId::BitDepth,
            LibraryColumnId::ChannelCount,
            LibraryColumnId::FileSize,
            LibraryColumnId::FileModified,
            LibraryColumnId::FilePath,
        ]));
        assert_eq!(
            extras_for(&lib, &track),
            vec![
                ColumnValue::Int(44_100),
                ColumnValue::Int(24),
                ColumnValue::Int(2),
                ColumnValue::Int(4_096),
                ColumnValue::Int(1_700_000_000),
                ColumnValue::Text("/Volumes/Crates/Hip Hop/apache.flac".to_string()),
            ]
        );

        lib.set_extra_columns(ColumnSet::default());
        assert!(extras_for(&lib, &track).is_empty());
    }

    #[test]
    fn mix_history_columns_aggregate_play_history() {
        let mut lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        // Two plays inside the window, one a fortnight old.
        lib.record_load(&track, 0, now_ms - 60_000).unwrap();
        lib.record_history(
            "session-1",
            &[
                HistoryWrite {
                    track_id: track.clone(),
                    deck: 0,
                    event: crate::HistoryEventType::PlayStart,
                    timestamp_ms: now_ms - 60_000,
                    duration_played_ms: None,
                    from_track_id: None,
                    to_track_id: None,
                },
                HistoryWrite {
                    track_id: track.clone(),
                    deck: 0,
                    event: crate::HistoryEventType::PlayStart,
                    timestamp_ms: now_ms - 3 * 86_400_000,
                    duration_played_ms: None,
                    from_track_id: None,
                    to_track_id: None,
                },
                HistoryWrite {
                    track_id: track.clone(),
                    deck: 0,
                    event: crate::HistoryEventType::PlayStart,
                    timestamp_ms: now_ms - 14 * 86_400_000,
                    duration_played_ms: None,
                    from_track_id: None,
                    to_track_id: None,
                },
            ],
        )
        .unwrap();

        lib.set_extra_columns(ColumnSet::new([
            LibraryColumnId::PlayCount,
            LibraryColumnId::PlayedLast7d,
            LibraryColumnId::LastPlayed,
            LibraryColumnId::LastLoaded,
        ]));
        let cells = extras_for(&lib, &track);
        assert_eq!(cells[0], ColumnValue::Int(3), "lifetime plays");
        assert_eq!(cells[1], ColumnValue::Int(2), "plays in the last 7 days");
        assert_eq!(
            cells[2],
            ColumnValue::Int((now_ms - 60_000) / 1000),
            "timestamps are unix seconds regardless of the source table"
        );
        assert_eq!(cells[3], ColumnValue::Int((now_ms - 60_000) / 1000));
    }

    /// A track no one has played must still list — the aggregate is a
    /// LEFT JOIN, and "never played" is 0, not absent.
    #[test]
    fn mix_history_columns_are_zero_for_an_unplayed_track() {
        let mut lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        lib.set_extra_columns(ColumnSet::new([
            LibraryColumnId::PlayCount,
            LibraryColumnId::LastPlayed,
        ]));
        assert_eq!(
            extras_for(&lib, &track),
            vec![ColumnValue::Int(0), ColumnValue::Empty]
        );
    }

    #[test]
    fn library_group_columns_read_crates_dupes_and_missing() {
        let mut lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        let hip_hop = lib.create_crate("Hip Hop", None).unwrap();
        let breaks = lib.create_crate("Breaks", None).unwrap();
        lib.add_track_to_crate(hip_hop, &track).unwrap();
        lib.add_track_to_crate(breaks, &track).unwrap();

        lib.set_extra_columns(ColumnSet::new([
            LibraryColumnId::InCrates,
            LibraryColumnId::Duplicate,
            LibraryColumnId::Missing,
            LibraryColumnId::DateAdded,
        ]));
        let cells = extras_for(&lib, &track);
        match &cells[0] {
            ColumnValue::Text(names) => {
                assert!(names.contains("Hip Hop") && names.contains("Breaks"));
            }
            other => panic!("crate names must be text, got {other:?}"),
        }
        assert_eq!(cells[1], ColumnValue::Flag(false));
        assert_eq!(cells[2], ColumnValue::Flag(false));
        assert!(matches!(cells[3], ColumnValue::Int(_)), "date added");

        let file_id: i64 = lib
            .connection()
            .query_row(
                "SELECT id FROM track_files WHERE track_id = ?1",
                params![track],
                |r| r.get(0),
            )
            .unwrap();
        lib.mark_file_state(file_id, true, 0).unwrap();
        assert_eq!(extras_for(&lib, &track)[2], ColumnValue::Flag(true));
    }

    #[test]
    fn analysis_columns_sit_next_to_the_active_ones() {
        let mut lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        insert_grid(&lib, &track, "auto", 0.5, 115.0);
        lib.connection()
            .execute(
                "INSERT INTO track_keys \
                 (track_id, source, key_notation, is_active, captured_at) \
                 VALUES (?1, 'auto', '8A', 0, 0)",
                params![track],
            )
            .unwrap();

        lib.set_extra_columns(ColumnSet::new([
            LibraryColumnId::BpmAuto,
            LibraryColumnId::KeyAuto,
            LibraryColumnId::Prepared,
        ]));
        let cells = extras_for(&lib, &track);
        assert_eq!(cells[0], ColumnValue::Real(115.0));
        assert_eq!(cells[1], ColumnValue::Text("8A".to_string()));
        assert_eq!(
            cells[2],
            ColumnValue::Flag(false),
            "no analysis_cache row is a definite 'not ready for tonight', not a blank"
        );
    }

    /// PRD §8.3's motivating case: an imported grid claiming half the
    /// tempo the analyser found.
    #[test]
    fn bpm_disagreement_flags_an_octave_split() {
        let lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        insert_grid(&lib, &track, "auto", 0.5, 184.0);
        insert_grid(&lib, &track, "serato", 0.5, 92.0);
        activate(&lib, &track, "serato");
        assert!(
            lib.track_row_by_id(&track)
                .unwrap()
                .unwrap()
                .bpm_disagreement
        );
    }

    /// Two grids that agree on the beat but anchor a whole bar apart
    /// are not in conflict — the phase, not the raw offset, is what
    /// §8.3's 50 ms is about.
    #[test]
    fn bpm_disagreement_ignores_an_anchor_a_whole_beat_apart() {
        let lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        let beat = 60.0 / 120.0;
        insert_grid(&lib, &track, "auto", 0.25, 120.0);
        insert_grid(&lib, &track, "serato", 0.25 + 4.0 * beat, 120.0);
        activate(&lib, &track, "serato");
        assert!(
            !lib.track_row_by_id(&track)
                .unwrap()
                .unwrap()
                .bpm_disagreement
        );
    }

    #[test]
    fn bpm_disagreement_flags_a_downbeat_off_by_more_than_50ms() {
        let lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        insert_grid(&lib, &track, "auto", 0.25, 120.0);
        insert_grid(&lib, &track, "serato", 0.33, 120.0);
        activate(&lib, &track, "serato");
        assert!(
            lib.track_row_by_id(&track)
                .unwrap()
                .unwrap()
                .bpm_disagreement
        );
    }

    /// A track that follows the band plays neither even grid, and two
    /// even grids over a wandering tempo always part somewhere.
    #[test]
    fn a_followed_track_is_not_flagged_for_its_downbeat() {
        let lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        insert_grid(&lib, &track, "auto", 0.25, 120.0);
        insert_grid(&lib, &track, "serato", 0.33, 120.0);
        activate(&lib, &track, "serato");
        let map = crate::tempo_map::TempoMap {
            kind: "followed".to_string(),
            beats: vec![0.33, 0.83, 1.34],
            bar_phase: 0,
            base_source: "serato".to_string(),
            base_bpm: 120.0,
            base_anchor_secs: 0.33,
            bpm_min: 119.0,
            bpm_max: 121.0,
        };
        lib.save_tempo_map(&track, &map).unwrap();
        let flagged = |lib: &Library| {
            lib.track_row_by_id(&track)
                .unwrap()
                .unwrap()
                .bpm_disagreement
        };
        assert!(!flagged(&lib), "a downbeat apart on a followed track");

        lib.connection()
            .execute(
                "UPDATE track_beatgrids SET bpm = 240.0 WHERE track_id = ?1 AND source = 'auto'",
                params![track],
            )
            .unwrap();
        assert!(flagged(&lib), "an octave split still shows");

        lib.delete_tempo_map(&track).unwrap();
        lib.connection()
            .execute(
                "UPDATE track_beatgrids SET bpm = 120.0 WHERE track_id = ?1 AND source = 'auto'",
                params![track],
            )
            .unwrap();
        assert!(flagged(&lib), "even again, the downbeat counts again");
    }

    /// Two apps disagreeing with each other is not the warning: the grid
    /// in use agrees with the audio.
    #[test]
    fn another_apps_grid_off_the_beat_is_not_flagged() {
        let lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        insert_grid(&lib, &track, "auto", 0.25, 120.0);
        insert_grid(&lib, &track, "traktor", 0.26, 120.0);
        insert_grid(&lib, &track, "serato", 0.50, 120.0);
        activate(&lib, &track, "traktor");
        assert!(!disagrees(&lib, &track));
        activate(&lib, &track, "serato");
        assert!(
            disagrees(&lib, &track),
            "the grid in use is the one off the beat"
        );
    }

    #[test]
    fn no_analysis_and_a_grid_set_in_dub_are_not_flagged() {
        let lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        insert_grid(&lib, &track, "traktor", 0.26, 120.0);
        insert_grid(&lib, &track, "serato", 0.50, 120.0);
        activate(&lib, &track, "serato");
        assert!(
            !disagrees(&lib, &track),
            "nothing of Dub's own to compare with"
        );
        insert_grid(&lib, &track, "auto", 0.25, 120.0);
        insert_grid(&lib, &track, "user_tap", 0.40, 121.0);
        activate(&lib, &track, "user_tap");
        assert!(!disagrees(&lib, &track), "set by ear in Dub");
    }

    #[test]
    fn a_single_grid_never_disagrees_with_itself() {
        let lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        insert_grid(&lib, &track, "auto", 0.25, 120.0);
        assert!(
            !lib.track_row_by_id(&track)
                .unwrap()
                .unwrap()
                .bpm_disagreement
        );
    }

    /// Every listing surface returns the configured cells, not just the
    /// single-row lookup the other tests use.
    #[test]
    fn every_listing_surface_carries_the_configured_cells() {
        let mut lib = Library::open_in_memory().unwrap();
        let track = seed_column_fixture(&lib);
        lib.promote_to_collection(&track).unwrap();
        let crate_id = lib.create_crate("Tonight", None).unwrap();
        lib.add_track_to_crate(crate_id, &track).unwrap();
        lib.set_extra_columns(ColumnSet::new([LibraryColumnId::Codec]));

        let expected = vec![ColumnValue::Text("flac".to_string())];
        assert_eq!(lib.list_tracks(10, 0).unwrap()[0].extras, expected);
        assert_eq!(
            lib.list_tracks_sorted(10, 0, TrackSortKey::Title, true)
                .unwrap()[0]
                .extras,
            expected
        );
        assert_eq!(lib.search_tracks("Apache", 10).unwrap()[0].extras, expected);
        assert_eq!(lib.list_crate_tracks(crate_id).unwrap()[0].extras, expected);
        assert_eq!(
            lib.list_tracks_by_source("serato", 10, 0).unwrap()[0].extras,
            expected
        );
        assert_eq!(
            lib.list_tracks_for_export(10, 0).unwrap()[0].extras,
            expected
        );
    }
}
