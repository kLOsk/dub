# Library import formats

> Field notes for parsing external DJ library formats. Filled in as the
> import adapters in `crates/dub-library/src/` land.

## Status

Format notes for external DJ libraries. Shipped: Dub-native filesystem import
(M11c), the **Serato importer (M11e)**, the **Traktor NML importer (M12b)**, the
**iTunes / Apple Music importer (M12c)**, and the **rekordbox XML importer
(M12d)**. Lexicon needs no importer of its own: it syncs into those apps'
files, and **M12-lexicon** documents which of them Dub reads (one does not:
Serato 4/5). Keep format-specific quirks here rather than expanding PRD §8.

Each section should end up with:

- Where the format lives on disk
- Schema overview (with examples)
- How beatgrids and cue points are encoded
- Known gotchas / wire-format quirks
- Fuzz target reference (PRD §2.2.5)

## Sources to import

### Serato — **shipped (M11e)**

- **Folder:** `~/Music/_Serato_` (boot volume); each external drive has its own
  `/Volumes/<drive>/_Serato_`.
- **Database:** `_Serato_/database V2` — metadata + the master track list.
- **Crate files:** `_Serato_/Subcrates/*.crate` — the crate tree.
- Parser: `crates/dub-library/src/serato/` (pure); adapter:
  `crates/dub-library/src/serato_import.rs`.

**Container format** (both `database V2` and `.crate`): a flat sequence of tags,
each `[4-byte ASCII type][4-byte big-endian u32 length][payload]`. Text payloads
are **UTF-16 big-endian**; paths are **relative to the volume root** (no leading
slash). `database V2` = `vrsn` then one `otrk` per track; each `otrk` payload is
itself a tag sequence:

| tag | field | tag | field |
|-----|-------|-----|-------|
| `pfil` | file path (rel. to volume) | `tbpm` | BPM (text) |
| `ttyp` | file type | `tkey` | key (musical, e.g. `Em`) |
| `tsng` | title | `tcmt` | comment |
| `tart` | artist | `tcom` | composer |
| `talb` | album | `tgrp` | grouping |
| `tgen` | genre | `tlbl` | label |

*(Validated against a real export: paths reconstruct as `mount_point + pfil`;
keys come back `Em` / `Bm` / `Ebm` — converted to Camelot for display, raw kept
in `track_keys.original_notation`.)*

**Crate nesting** is encoded in the `.crate` *filename* with `%%`
(`Hip Hop%%90s.crate` → folder "Hip Hop" › crate "90s"); each `.crate` is
`vrsn` + sort/column tags + one `otrk` per member carrying a `ptrk` path.

**Beat grid / cues / loops / gain** are **not** in `database V2` — they live in
ID3v2 `GEOB` frames inside each audio file (read via the `id3` crate; MP3 / AIFF
/ WAV — MP4 / FLAC deferred):

- `Serato BeatGrid` — raw binary. `01 00` + u32 total-marker-count; the first
  count-1 markers are non-terminal (`f32 position_secs` + `u32 beats_to_next`),
  the **last** is terminal (`f32 position_secs` + `f32 bpm`). Dub takes the first
  marker's position as the downbeat anchor + a single BPM. *(Validated: a
  constant-tempo track is `count == 1`, 15 bytes, e.g. anchor `0.401`s / `91.0`
  BPM — matching `tbpm`.)*
- `Serato Markers2` — `01 01` + base64 (sometimes padded/newline-wrapped → use a
  padding-indifferent decoder) of NUL-terminated-name entries (`name\0` +
  `u32 len` + body). `CUE` body = `00 index(1) position_be_u32_ms 00 color(3)
  00 00 name\0` → hot cue (ms). `LOOP` body = `00 index start_ms end_ms …`.
  `COLOR` skipped. `BPMLOCK` (one byte, non-zero = locked) → Dub's grid lock
  when Serato's grid is the active one (PRD-BEATS §4.4).
- `Serato Autotags` — short header + ASCII BPM / auto-gain / gain (NUL-separated;
  parsed tolerantly). Gain → `track_metadata_source.gain_db`.

**Serato's MP3 timeline (2026-11-18).** Serato plays an MP3's encoder header
frame (`Xing` / `Info` / `VBRI`) as silence, as Traktor does, and drops the
decoder's 529-sample delay, which Dub keeps. Every GEOB position in an MP3 —
grid, cues, loops — is moved by `header frame − 529 samples` on import
(`crate::mp3_frames::serato_lead_secs`): 14.1 ms earlier with the frame,
12.0 ms *later* without it, at 44.1 kHz. ✓ Measured against Traktor's
corrected grids on 1,456 of Daniel's MP3s carrying both: the gap went from
+11.4 / −16.9 ms (with / without the frame) to −3.4 ms median, the rest being
the two analysers' own placement. Mixxx corrects Serato MP3 positions by
12–60 ms depending on decoder and encoder (`SeratoTags::guessTimingOffsetMillis`);
12 ms is this model's no-frame case.

**GEOBs in files outside a Serato library.** The Apple Music and folder
imports read the same GEOBs from each file (grid, cues, loops under
`source='serato'`; no metadata row, so the file doesn't join the Serato
node), in the same once-per-file-version pass as Traktor's frame
(`crate::traktor_tag::sync_file_tags`).

### Traktor — **shipped (M12b)**

- **Collection:** `~/Documents/Native Instruments/Traktor X.X.X/collection.nml`
- One monolithic XML file. Parsed by `crates/dub-library/src/traktor.rs`
  (pure, streaming, `quick-xml`); imported by
  `crates/dub-library/src/traktor_import.rs`.

**Document shape**

```xml
<NML VERSION="19">
  <COLLECTION ENTRIES="N">
    <ENTRY TITLE="…" ARTIST="…">
      <LOCATION DIR="/:Users/:dj/:Music/:" FILE="track.mp3" VOLUME="Macintosh HD"/>
      <ALBUM TITLE="…"/>
      <INFO GENRE="…" COMMENT="…"/>
      <TEMPO BPM="174.500000"/>
      <MUSICAL_KEY VALUE="21"/>
      <CUE_V2 NAME="AutoGrid" TYPE="4" START="0.0"     LEN="0"      HOTCUE="-1"/>
      <CUE_V2 NAME="Drop"     TYPE="0" START="16000.0" LEN="0"      HOTCUE="1"/>
      <CUE_V2 NAME="Roll"     TYPE="5" START="32000.0" LEN="4000.0" HOTCUE="0"/>
    </ENTRY>
  </COLLECTION>
  <PLAYLISTS>…</PLAYLISTS>
</NML>
```

**Paths.** `<LOCATION>` splits the path across attributes: `VOLUME` is the
volume *name*, `DIR` uses `/:` as its separator (and has a leading + trailing
`/:`), `FILE` is the basename. Reconstruction: `DIR.replace("/:", "/")`, then
map the volume — `"Macintosh HD"` (the boot volume) → filesystem root,
anything else → `/Volumes/<name>`. *(Validated against a real export: e.g.
`VOLUME="Macintosh HD" DIR="/:Users/:klos/:Downloads/:…/:" FILE="x.wav"` →
`/Users/klos/Downloads/…/x.wav`.)*

**Beatgrid.** `<TEMPO BPM>` + the first `<CUE_V2 TYPE="4">` (AutoGrid) as the
downbeat anchor. Imported as `track_beatgrids(source='traktor')` with
`bar_phase = 0` (a Traktor grid anchor *is* beat 1).

**Cues / loops.** `<CUE_V2>` `START` and `LEN` are in **milliseconds**
(validated — a non-zero AutoGrid at `2150.96` ms decodes to `2.15 s`).
`TYPE`: `4` = grid anchor (→ beatgrid, not a cue), `5` = loop (→ `track_loops`,
`out = START + LEN`), anything else = cue (→ `track_cues`). `HOTCUE ≥ 0` is the
pad slot (→ `cue_index`, `kind='hot_cue'`); `HOTCUE = -1` is an unslotted
memory marker (`kind='memory'`, indexed above the pad range so it can't alias
a real pad). `NAME="n.n."` is Traktor's "no name" sentinel → dropped.

**Key.** `<MUSICAL_KEY VALUE>` is `0–23` chromatic (`0–11` = major C…B,
`12–23` = minor C…B), mapped to Camelot (e.g. `21` = A minor = `8A`). The
raw `VALUE` is preserved in `track_keys.original_notation`. *(The 0–23
ordering is the assumption; the file carries no text key to cross-check it
against, so treat the exact per-value mapping as best-effort until a tagged
export confirms it.)*

**Rating / colour.** `<INFO RANKING>` is `0–255` in steps of 51 → `0–5` stars
(`track_metadata_source.rating`). `<INFO COLOR>` is a small palette index mapped
best-effort to a Dub colour token (`track_metadata_source.color`, schema v9).
*(Like the key mapping, the colour-index→token ordering is unconfirmed against a
real tagged `collection.nml` — re-validate when one is available.)*

**Playlists.** `<PLAYLISTS>` is a `<NODE>` tree: `TYPE="FOLDER"` (nesting),
`TYPE="PLAYLIST"` (members via `<ENTRY><PRIMARYKEY KEY="…"/>`), `TYPE="SMARTLIST"`
(dynamic — skipped, we can't resolve it to fixed tracks). The `$ROOT` folder is
transparent. A `PRIMARYKEY` `KEY` is a single `VOLUME/:dir/:file` string that
reconstructs to the *same* path as the matching `<LOCATION>` (the join key).
The tree is mirrored into the read-only `imported_crates` /
`imported_crate_tracks` tables (truncate-and-rewrite per source); folders
become parentless/parented crate rows, playlists carry the members.

**Import behaviour.** Idempotent by `(volume_uuid, relative_path)` — the *same*
identity the folder importer uses, so Traktor metadata/grid/key/cues enrich a
track the DJ already imported rather than duplicating it. Lazy (PRD §8.4): no
decode, no fingerprint at import; a track first seen via NML lands with
`fingerprint_id = NULL`. A reference whose file isn't on this machine is
reported in `ImportSummary::skipped` (with a reason), never inserted. Run it
headless with `dub import --traktor <collection.nml>`.

**Traktor's data inside the file (2026-11-18).** Traktor also writes each
track's analysis into the file it plays: an ID3 `PRIV` frame owned by
`TRAKTOR4` (`crate::traktor_tag`). It is a chunk tree — four-character tag
stored byte-reversed (`DMRT` = `TRMD`), `u32` payload length, `u32` child
count, little-endian — and `TRMD/DATA` mirrors the collection entry: `HBPM`
(`f32`, = `TEMPO BPM`), `MKEY` (`u32`, = `MUSICAL_KEY VALUE`), and `CUEP`
(`u32` count, then per cue `u32` version 1, `u32` UTF-16 name length + name,
`u32` display order, `i32` type, `f64` start ms, `f64` length ms, `i32`
repeats, `i32` hot cue: the `<CUE_V2>` record). Also present, unread:
`TIT2`/`TPE1`/`TALB`/`TCON`/`TKEY` (copies of the ID3 text), `ARTW`, `TRN3`
(transients), `SYNC/LOCK`. ✓ Validated on Daniel's library: BPM, key value
and AutoGrid start identical to the collection for the file in both; every
`CUEP` of 2,168 real frames parses to its exact length. The Apple Music and
folder imports read it (grid, key, cues and loops under `source='traktor'`,
no metadata row, so the file doesn't join the Traktor node), once per file
version (`track_files.tags_read_mtime`, schema v12).

**Traktor's MP3 timeline is one frame later.** An MP3 that opens with an
encoder header frame (`Xing` / `Info` / `VBRI`, i.e. most of them) is played
by Traktor with that frame as silence; Dub's decoder skips it. Every Traktor
position in such a file — collection *and* file tag — is moved one frame
earlier on import (`crate::mp3_frames`; 1,152 samples, 26.1 ms at 44.1 kHz).
✓ Measured against Daniel's own set-the-1 taps on 20 MP3s: +27.4 ms median
before, +1.4 ms after; MP3s without the frame and AIFF were already within
±4 ms.

**Fuzz target.** `fuzz/fuzz_targets/fuzz_traktor_nml.rs` over `parse_nml`
(PRD §2.2.5). The parser's contract is *never panic / hang / OOB on any bytes*
— only `Ok(ParsedCollection)` or `Err(ParseError)`.

### rekordbox — **shipped (M12d)**

- **Library:** the XML export (`File → Export Collection in xml format`), e.g.
  `~/Documents/rekordbox/rekordbox.xml`. We deliberately read the **XML export**,
  not the encrypted `~/Library/Pioneer/rekordbox/master.db` (SQLCipher, DB6):
  the XML is the documented, GPL-clean interchange format and reuses `quick-xml`,
  where `master.db` would need a reverse-engineered key + C crypto + an
  undocumented, version-fragile schema. (`master.db` decode is parked; if it's
  ever wanted it stays confined behind an opt-in feature.)
- Parser: `crates/dub-library/src/rekordbox.rs` (streaming `quick-xml`); adapter:
  `crates/dub-library/src/rekordbox_import.rs`.

**Shape.** `<DJ_PLAYLISTS>` → a `<COLLECTION>` of `<TRACK>` elements + a
`<PLAYLISTS>` `<NODE>` tree. A `<TRACK>` carries all metadata as attributes
(`Name` / `Artist` / `Album` / `Composer` / `Genre` / `Comments` / `Year` /
`TrackNumber` / `AverageBpm` / `Tonality` / `TotalTime` / `Location`); `Year` /
`TrackNumber` `0` = unset. **`TotalTime` is integer seconds** (coarser than
iTunes' ms). A track with a grid/cues is a container with `<TEMPO>` /
`<POSITION_MARK>` children; otherwise it self-closes.

**Paths.** `Location` is a percent-encoded `file://localhost/…` URL → strip the
scheme + `localhost`, percent-decode → absolute path (same shape as iTunes).

**Grid.** The first `<TEMPO Inizio Bpm Battito>` is the grid anchor (`Inizio`
seconds, `Bpm`, `Battito` 1–4: the anchor's place in the bar, so the 1 falls
`(5 − Battito) mod 4` beats after it, which is our bar phase). Extra `<TEMPO>`s are
per-beat / variable-tempo markers we don't model. `AverageBpm` is the metadata
BPM (falls back to the grid tempo when `0`).

**Cues / loops.** `<POSITION_MARK Type Start End Num Red Green Blue>`: `Type` 0 =
cue, 4 = loop (1/2 fade, 3 load → skipped). `Num` −1 = memory cue, 0–7 = hot-cue
pad slot. `Start`/`End` seconds; `Red`/`Green`/`Blue` 0–255 → `#RRGGBB`. Memory
markers get an index ≥ 8 so they never alias a hot pad.

**Key.** `Tonality` is stored verbatim (rekordbox's own notation — Camelot `8B`,
Open-Key `5d`, or classical `Abm`; `track_keys` keeps it as-is).

**Rating / colour.** `Rating` is `0–255` in steps of 51 → `0–5` stars
(`track_metadata_source.rating`; `0` = unrated → NULL). `Colour` is a hex value
(`0xRRGGBB`) mapped to the nearest of Dub's 8 palette tokens by hue
(`track_metadata_source.color`, schema v9; `crate::color_label`). The DJ's own
`tracks.color` overrides the imported one in the browser.

**Playlists.** `<NODE Type="0">` = folder (the top `Name="ROOT"` is transparent),
`Type="1"` = playlist whose `<TRACK Key="…"/>` children reference collection
tracks by `TrackID` (`KeyType="0"`). Location-keyed playlists (`KeyType="1"`) are
rare and import with no members.

**Import behaviour.** Idempotent by `(volume_uuid, relative_path)` — shared
identity with the other importers — lazy; `metadata_source('rekordbox')` +
imported grid / key / cues / loops + the playlist mirror. *(Validated against a
real rekordbox 7.2 export: 18 tracks all resolved, 14 grids; the export carried
no `POSITION_MARK` cues, `Tonality`, or populated user playlists, so those paths
are pinned by synthetic fixtures — re-confirm against an export that has them.)*
Run headless with `dub import --rekordbox <rekordbox.xml>`.

**Fuzz target.** `fuzz/fuzz_targets/fuzz_rekordbox_xml.rs` over `parse_xml`.

### rekordbox XML + M3U8 — **export, shipped (M11f)**

The other direction, and PRD §8.6's anti-lock-in commitment: `dub export
--rekordbox <out.xml>` / `--m3u8 <out.m3u8>`, optionally `--crate NAME`.

**The writer is the reader's inverse, deliberately.**
`rekordbox_export::write_xml` takes the same `ParsedLibrary` that
`rekordbox::parse_xml` produces, so the round trip is testable with no
database at all: build a library, write it, read it back, assert
equality. If the two ever drift, that test fails rather than a user
quietly losing their cues.

**What it emits.** `<DJ_PLAYLISTS>` → `<PRODUCT Name="Dub">` → a
`<COLLECTION>` of `<TRACK>` (metadata as attributes, `Location` as a
percent-encoded `file://localhost/…` URL) with `<TEMPO>` and
`<POSITION_MARK>` children where a grid / cues / loops exist, then a
`<PLAYLISTS>` tree with the `ROOT` folder and one `Type="1"` node per
Dub crate. `TrackID` is positional (1-based) because Dub's own ids are
UUIDs the format cannot carry.

**Fidelity, precisely.** Seconds are written to 3 decimals and BPM to 2
— rekordbox's own precision, so "lossless" means at the format's
resolution rather than bit-exact on an `f64`; pinned by a test so it is
not a surprise. Colour round-trips at *token* fidelity: import already
mapped any hue onto one of eight palette tokens, so what is guaranteed
is that a token survives unchanged, not the original hex. Key is emitted
as Camelot (`track_keys`' active notation); the per-source original
notation is still in the schema if exact source fidelity is ever wanted.

**Two gaps M11f had to close.** `hot_cues` returns only the DJ's own
cues, and loops had **no read path at all** — they had been write-only
since M11e. PRD §8.6 promises imported cues and loops round-trip, and
the storage was there from day one, but nothing could read them back;
`Library::all_cues` / `all_loops` / `track_path` are the missing half.

**Scope.** Export uses `list_tracks_for_export`, which deliberately does
*not* filter on `in_collection` the way the browser's "All Tracks" does.
A DJ who imported a Serato library and never promoted anything would
otherwise export an empty file — exactly the failure this feature
exists to prevent. Tracks with no file row are skipped, since
`Location` is the whole point.

**One source's cues, not a merge.** A track can carry a Serato set and a
Traktor set on overlapping pad indices; emitting both would put two
markers on pad 1. The DJ's own cues win, then the source with the most
to say, tie-broken by name so the same library always exports the same
bytes.

**M3U8** (`m3u.rs`) is the lossy universal option: `#EXTM3U`, one
`#EXTINF:<secs>,<artist> - <title>` + absolute path per track, `-1` for
an unknown length. UTF-8 (the `8` in M3U8) because a plain `.m3u` is
nominally Latin-1 and mangles the first non-ASCII artist it meets.

**In the app.** File → Export Library As… (⇧⌘E) and Export As… on a
crate's context menu, both opening an `NSSavePanel` with a Format popup
that renames the extension as it changes. `DubLibrary::export` (FFI 63)
runs it. Success reveals the file in Finder.

*(Validated end-to-end against a real 469-track library: well-formed to
an independent XML parser, and all 469 `Location` URLs decode back to
files that exist on disk.)*

### iTunes / Apple Music — **shipped (M12c)**

- **Library:** `~/Music/iTunes/iTunes Library.xml` (legacy) or
  `~/Music/Music/Library.xml` (Apple Music "Share Library XML" export).
- Apple **plist** (XML). No beat grids, no cues — metadata + playlists only.
- Parser: `crates/dub-library/src/itunes.rs` (streaming `quick-xml`); adapter:
  `crates/dub-library/src/itunes_import.rs`.

**Shape.** A top `<dict>` whose `Tracks` key is a dict of `trackID → <dict>`
and whose `Playlists` key is an array of playlist `<dict>`s. Plist values pair
positionally: `<key>NAME</key>` then a value element (`<string>`, `<integer>`,
`<true/>`, `<dict>`, `<array>`, …). The Tracks dict is streamed entry-by-entry
(never held whole). Track fields read: `Name` / `Artist` / `Album` / `Composer`
/ `Genre` / `BPM` (integer) / `Year` / `Total Time` (ms) / `Location`.

**Paths.** `Location` is a percent-encoded `file://` URL
(`file:///Users/dj/Music/a%20b.mp3` or `file://localhost/…`) → strip the scheme
+ optional `localhost`, percent-decode → absolute path. Non-`file://` (remote /
streaming) entries are skipped.

**Playlists.** The `Playlists` array → `imported_crates('itunes')`, nested via
`Parent Persistent ID` (resolved against `Playlist Persistent ID`, forward refs
handled). **Skipped:** the `Master` library playlist and any with a
`Distinguished Kind` (the built-in Music / Films / Downloaded / Audiobooks /
TV Programmes lists) — only user playlists + folders become crate nodes.

**Import behaviour.** Idempotent by `(volume_uuid, relative_path)` — shared
identity with the other importers. Lazy; metadata-source `'itunes'` only (no
grid/key/cue). *(Validated against a real export: 2022 tracks + 166 playlists
parsed; the 158 user playlists/folders mirror cleanly — iTunes allows duplicate
playlist names at one level, so `imported_crates` has no name-uniqueness
constraint, schema v6.)* Run headless with `dub import --itunes <Library.xml>`.

**Fuzz target.** `fuzz/fuzz_targets/fuzz_itunes_xml.rs` over `parse_library`.

### Lexicon DJ — **documented path (M12-lexicon)**

Lexicon is a library manager, not a player: it keeps its own database and
*syncs* it into the DJ apps' own files. Dub never reads Lexicon's database —
it is private, unversioned, and not the DJ's interchange point. We read
whatever Lexicon wrote into an app whose format we already import. No
Lexicon-specific code exists, on purpose.

Lexicon's sync is **Sync to → *app*** in its Sync window; every target
needs the app fully closed while it writes, and backs the app's library up
first. Per target, as of Lexicon 1.10 (from its manual, linked below):

| Lexicon target | What Lexicon writes | Dub reads it? |
|---|---|---|
| **Rekordbox 5 & 6 XML** — *Save Rekordbox XML* | an XML file, wherever the DJ saves it | **Yes — the recommended path.** rekordbox importer (M12d). |
| Rekordbox 6 & 7 Direct | rekordbox's own database | No — Dub does not read `master.db` (PRD §8.1, parked). |
| **Traktor** | `collection.nml` in Traktor's root folder (the newest version's, or `traktorNmlPath` in Lexicon's advanced settings) | **Yes.** Traktor importer (M12b), same auto-discovery. |
| Serato 3 | `_Serato_` crates + database on the Music folder and each drive | **Yes.** Serato importer (M11e). |
| Serato 4 / 5 | the new library in `~/Library/Application Support/Serato/Library` | **Tracks + crates (2026-11-18)**, `serato_sqlite`; grids/cues from GEOB as for Serato 3. Checked on Serato 4.0.7 only. See below. |

**The recommended path: Lexicon → rekordbox XML → Dub.** In Lexicon, Sync to
→ *Rekordbox 5 & 6 XML* → *Save Rekordbox XML*. Save it as
`~/Documents/rekordbox/rekordbox.xml` and Dub's rekordbox source finds it on
its own (`sources::discover_rekordbox` checks there first); anywhere else,
use Import ▸ rekordbox.xml… and pick it. It is the one target that is a
file Lexicon hands the DJ rather than a database it edits in place, and the
format is the documented interchange standard (PRD §8.6) — the same one
Dub's own export writes.

**What survives the XML route** — Lexicon's side from its manual, Dub's
from the rekordbox section above:

- **Grid:** Lexicon converts fluid grids with their tempo changes; Dub keeps
  the **first** `<TEMPO>` as anchor + BPM + bar phase and drops the rest. A
  variable-tempo grid arrives as a fixed one from its first marker — fine for
  the electronic records most grids come from, wrong for a live-drummer
  track, which `dub-bpm`'s cross-check flags with ⚠.
- **Cues:** hot cues (pads 0–7) and memory cues (`Num −1`) both, by
  Lexicon's *Cue Destination* setting. Hot-cue colours come across; the XML
  has no memory-cue colour. Lexicon notes rekordbox reads only 8 hot cues
  of the 16 it can hold — the same 8 Dub has.
- **Loops:** saved loops arrive as `POSITION_MARK Type="4"`. The XML does
  not mark a loop *active*.
- **Key:** `Tonality` in whatever notation Lexicon wrote; Dub stores it
  verbatim and shows Camelot.
- **Rating / colour / comments:** rating and colour through the same
  mapping as a rekordbox export; comments as metadata.
- **Playlists:** folders and playlists mirror into `imported_crates`.
  Lexicon smartlists arrive as **plain playlists frozen at export time** —
  the XML has no rules — and MyTags do not travel at all.

**Re-syncing.** The XML route only ever *adds and updates*: a track removed
in Lexicon is not removed from the XML's consumers. Dub's re-import is
idempotent by `(volume_uuid, relative_path)` (shared with every importer),
refreshes each source row, and truncates-and-rewrites the playlist mirror —
so after a fresh *Save Rekordbox XML*, re-import picks up new tracks, new
cues and the current playlist tree, and leaves Dub's own crates, grid taps
and history alone.

**The Traktor route** works too, with Traktor's limits: Traktor has no cue
colours, so none come back; Lexicon's handling of variable grids for
Traktor is undocumented, and Dub keeps one AutoGrid anchor anyway. Traktor
must be closed while Lexicon writes, and Dub reads the NML only on import,
so re-import after a sync. Lexicon's backups go in a `Lexicon` folder
*inside* the Traktor folder; discovery only looks for `collection.nml` at
each `Traktor*` folder's top level, so they are never mistaken for the
collection.

**Serato 4 / 5 (read since 2026-11-18).** Serato's newer versions keep the
library in SQLite under `~/Library/Application Support/Serato/Library`
(`master.sqlite` + `root.sqlite`), not in `_Serato_/database V2`, and Serato
DJ Pro 4.0.7 stops writing the old files. Lexicon's Serato 4/5 sync writes
there too. `serato_sqlite.rs` reads a copy of `master.sqlite` (+ `-wal`):

- `asset` — `portable_id` (path relative to `location.path`; '' = `/`),
  name, artist, album, genre, comments, composer, grouping, label, key
  (musical), bpm.
- `space` — Serato's sources. Only `Serato Library` is the DJ's; `iTunes`,
  `Tidal`, … are Serato's views of elsewhere and are not read.
- `container` (`space_id`, `parent_id`, `list_order`) — the crate tree; a row
  in `smart_crate_rules` marks a smart crate (skipped, with its subtree).
- `container_asset` → `location_container` → `container` — membership.
- No cue / grid tables: they stay in the files' GEOB tags, so each track goes
  through the Serato 3 per-track path.

Discovery reads whichever of `database V2` / `master.sqlite` (+`-wal`) was
written last. Unverified: Serato 5, a library on an external drive (a
non-empty `location.path`; a bare name is read as `/Volumes/<name>`), and
Lexicon's Serato 5 grids, which its manual says go "to a new tag" the GEOB
reader may not know. Until those are seen, a Lexicon user on Serato 5 is
better off on rekordbox XML.

**Going the other way.** Dub's export (M11f) writes rekordbox XML, the same
format, so a DJ can bring Dub crates, cues and grid corrections back into
Lexicon through its rekordbox XML import. Not yet round-tripped against a
real Lexicon.

*(Not yet validated against a real Lexicon export; Lexicon 1.10.7 is on the
dev machine, so the XML route can be pinned with a fixture the first time
one is saved. Everything about Lexicon's side here is from its manual —
[sync](https://www.lexicondj.com/manual/sync),
[rekordbox XML](https://www.lexicondj.com/manual/sync-rekordbox-xml),
[Serato](https://www.lexicondj.com/manual/sync-serato),
[Traktor](https://www.lexicondj.com/manual/sync-traktor),
[limitations](https://www.lexicondj.com/manual/library-conversion-limitations)
— read 2026-11-16.)*

## Common concerns

- **Dub never modifies source library files or databases.** Read-only always.
  Source files open with `O_RDONLY` semantics; no advisory locks; concurrent
  use of Serato / Traktor / rekordbox is fine.
- **External sources are browse-only until played.** Enabling Serato / Traktor /
  rekordbox / iTunes mirrors that app's library for *browsing* (its source node
  + playlist tree), but a track only enters Dub's collection ("All Tracks") when
  the DJ folder-imports it or **plays** it from a node — `tracks.in_collection`,
  schema v7; PRD §8.4.1. The importers still mint one `tracks` row per file so
  playlists and shared-identity dedupe resolve; those rows just start
  `in_collection = 0`. The importers never set the flag — only the folder
  importer and the play-history path do.
- **Canonical track identity** lives in `tracks` as a stable UUID; the
  fingerprint match is `chromaprint_similarity ≥ 0.98 AND duration_delta <
  200 ms AND no version-token differs`. See PRD §8.1 for the version-token
  list (`clean / dirty / instrumental / acapella / radio / edit / extended
  / club / dub / vip / remix / remaster / mono / stereo / intro / outro
  / short / long / 7" / 12" / lp`).
- **Per-source metadata is preserved verbatim,** not destructively merged.
  Each source's row in `track_metadata_source` carries that source's
  opinion (artist / title / album / comment / bpm / key / gain /
  version_token); the browser's displayed value is chosen by the priority
  chain `serato > rekordbox > traktor > itunes > id3 > filename` but every source's
  raw value remains queryable. Re-import refreshes the per-source row only.
- **Beatgrid priority:** default order `Serato > rekordbox > Traktor >
  auto-detect`, user-configurable in Preferences (PRD §8.3). Per-track
  override available from the browser context menu. Every imported grid
  is cross-validated against `dub-bpm`; disagreement flags a ⚠ on the
  row.
- **Imported hot cues and loops** are written to `track_cues` /
  `track_loops` from v1.0 day one even though the v1 UI does not surface
  them (PRD §6.6, §8.6). This is what makes the rekordbox-XML export at
  M11f a lossless round-trip (Serato in → rekordbox XML out, cues
  preserved).
- **Path-by-volume-UUID.** `track_files` stores `(volume_uuid,
  relative_path_from_volume_root)`; resolution falls back through
  last-known mount → basename + fingerprint search → prompt the user.
  PRD §8.2.
- **Failure modes:** corrupted file → graceful error, never crash. PRD
  §2.2.5 fuzz targets must cover every parser in this doc.

## See also

- `docs/PRD.md` §8 — Library (philosophy, imports, schema, beatgrids,
  analysis, browser UX, export, schema-as-public-API)
- `docs/LIBRARY-SCHEMA.md` — public SQLite schema reference
- `crates/dub-library/src/` — implementations
