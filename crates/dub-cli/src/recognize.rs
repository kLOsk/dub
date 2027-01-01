//! `dub recognize` — name the tracks on a rip (M26c).
//!
//! Two input modes, because recognition has to be testable away from the
//! turntable for the same reason the gap gates do:
//!
//! - **a committed session directory** — fingerprints each committed
//!   segment and can write the result back with `--apply`.
//! - **a bare capture file** — decodes it, runs the shipped M26b
//!   auto-split over it, and recognises the segments that fall out. This
//!   is how a recorded side in `testdata/rip-baselines/` gets driven
//!   through the whole pipeline without a rig, exactly as `rip-tune`
//!   replays the gap gates. Read-only: there is no manifest to write to.
//!
//! Read-only by default in both modes: it prints what it found and
//! changes nothing, because a wrong match written into the library is
//! worse than no match at all.
//!
//! The key is Dub's AcoustID *application* key, the one lookups send as
//! `client`: it names the app, not a person. The *API key* on an AcoustID
//! account page is a different thing, for submitting fingerprints in that
//! person's name, and Dub never submits. It comes from `--key`, then
//! `$DUB_ACOUSTID_KEY`, then the repo's `.env` (gitignored;
//! `.env.example` is the tracked template), never from the session dir.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

use dub_peaks::DEFAULT_SAMPLES_PER_CHUNK;
use dub_recognize::http::UreqHttp;
use dub_recognize::{Recognizer, SegmentAudio, SideRecognition};
use dub_rip::GapConfig;

use crate::rip_tune::{clock, envelope_of, frames_to_secs, load};

/// Env var holding the AcoustID application key.
const KEY_ENV: &str = "DUB_ACOUSTID_KEY";
/// Env var holding the Discogs personal access token. Unlike the
/// AcoustID key this is a *user* credential; in the app it belongs in
/// the Keychain (R-42), and the env var is the CLI's answer only.
const DISCOGS_ENV: &str = "DUB_DISCOGS_TOKEN";

/// One segment's audio, plus how to name it in the report.
struct Loaded {
    /// Index into the manifest's track list. In capture mode there is no
    /// manifest, and this is just the segment's position on the side.
    index: usize,
    /// What to print for this segment — its committed title, or its time
    /// range when the split came from the detector.
    label: String,
    pcm: Vec<i16>,
    sample_rate: u32,
    channels: u16,
}

pub fn run(args: &[String]) -> Result<()> {
    let opts = parse_args(args)?;

    let key = match opts.key {
        Some(k) => k,
        None => std::env::var(KEY_ENV)
            .ok()
            .filter(|k| !k.trim().is_empty())
            .or_else(|| {
                std::fs::read_to_string(dot_env_path())
                    .ok()
                    .and_then(|text| dot_env_value(&text, KEY_ENV))
            })
            .ok_or_else(|| {
                anyhow!(
                    "no AcoustID key.\n  \
                     Put Dub's application key (acoustid.org/new-application; not the\n  \
                     API key for submitting) in .env at the repo root:\n    \
                     {KEY_ENV}=the-key\n  \
                     or export {KEY_ENV}, or pass --key <key>."
                )
            })?,
    };

    // A directory holding a rip.json is a session; anything else is
    // treated as a capture to split and recognise.
    let is_session = opts.path.join("rip.json").is_file();
    if opts.apply && !is_session {
        return Err(anyhow!(
            "--apply needs a rip session to write to; {} is a capture file",
            opts.path.display()
        ));
    }

    let loaded = if is_session {
        load_session(&opts.path)?
    } else {
        load_capture(&opts.path)?
    };
    if loaded.is_empty() {
        return Err(anyhow!("no audio to recognise"));
    }

    let segments: Vec<SegmentAudio<'_>> = loaded
        .iter()
        .map(|l| SegmentAudio {
            samples: &l.pcm,
            sample_rate: l.sample_rate,
            channels: l.channels,
        })
        .collect();

    println!(
        "recognising {} segment(s) from {}",
        segments.len(),
        opts.path.display()
    );
    println!("  (MusicBrainz allows one request a second, so this takes a moment)");

    // One second between requests is MusicBrainz's published limit and
    // the tightest of the three services, so it governs.
    let http = UreqHttp::new(std::time::Duration::from_secs(1));
    let discogs = opts
        .discogs_token
        .clone()
        .or_else(|| std::env::var(DISCOGS_ENV).ok());
    let mut recognizer = Recognizer::new(&http, key).with_release_lookup(opts.album);
    if let Some(token) = discogs {
        recognizer = recognizer.with_discogs(token);
    }
    let result = recognizer.recognize_side(&segments)?;
    report(&result, &loaded);

    if opts.apply {
        apply(&opts.path, &result, &loaded)?;
    } else if result.named > 0 && is_session {
        println!("\nnothing written — re-run with --apply to save this into rip.json");
    }
    println!("\n{} request(s) made", http.request_count());
    Ok(())
}

/// Load the committed tracks of a rip session.
fn load_session(dir: &Path) -> Result<Vec<Loaded>> {
    let manifest = dub_rip::load_manifest(dir)
        .with_context(|| format!("reading {}", dir.join("rip.json").display()))?;
    if manifest.tracks.is_empty() {
        return Err(anyhow!("that session has no committed tracks"));
    }

    // A segment with no encoded file was never committed; it is reported
    // rather than skipped silently, since a partial side changes what
    // the vote can see.
    let mut out = Vec::new();
    for (i, entry) in manifest.tracks.iter().enumerate() {
        let Some(rel) = entry.encoded_file.as_ref() else {
            eprintln!("  track {} has no encoded file — skipping", i + 1);
            continue;
        };
        let path = dir.join(rel);
        let track = dub_io::Track::load_from_path(&path)
            .map_err(|e| anyhow!("decoding {}: {e}", path.display()))?;
        out.push(Loaded {
            index: i,
            label: entry
                .meta
                .title
                .clone()
                .unwrap_or_else(|| "(untitled)".to_string()),
            pcm: to_i16(track.samples()),
            sample_rate: track.sample_rate(),
            channels: u16::from(track.channels()),
        });
    }
    Ok(out)
}

/// Decode a capture and split it with the shipped auto-split gates.
///
/// This is the offline path: whatever the detector would have produced
/// on the rig is what gets recognised, so a bad split shows up here as a
/// bad match rather than hiding until someone rips a record.
fn load_capture(path: &Path) -> Result<Vec<Loaded>> {
    if !path.is_file() {
        return Err(anyhow!(
            "{} is neither a rip session (no rip.json) nor a file",
            path.display()
        ));
    }
    let (samples, sample_rate, channels, note) = load(path)?;
    let frames = samples.len() as u64 / u64::from(channels.max(1));
    let envelope = envelope_of(&samples, channels);
    let cfg = GapConfig::default();

    let stats = dub_rip::analyze_gaps(&envelope, DEFAULT_SAMPLES_PER_CHUNK, sample_rate, &cfg);
    let gaps = dub_rip::detect_gaps(
        &envelope,
        DEFAULT_SAMPLES_PER_CHUNK,
        sample_rate,
        frames,
        &cfg,
    );
    let boundaries: Vec<u64> = gaps.iter().map(|g| g.boundary_frame).collect();
    // Same both-end trim the committed path applies: a side that the
    // detector refused keeps its whole capture.
    let (side_start, side_end) = if stats.usable && stats.music_end_frame > 0 {
        (
            stats.side_start_frame.min(frames),
            stats.music_end_frame.min(frames),
        )
    } else {
        (0, frames)
    };
    let ranges = dub_rip::segments(&boundaries, side_start, side_end);

    println!(
        "{} — {} at {} Hz, {} track(s) from auto-split{}",
        path.display(),
        clock(frames_to_secs(frames, sample_rate)),
        sample_rate,
        ranges.len(),
        if stats.usable {
            String::new()
        } else {
            " (side refused — recognising it whole)".to_string()
        }
    );

    if !note.is_empty() {
        println!("  source: {note}");
    }

    let ch = usize::from(channels.max(1));
    Ok(ranges
        .iter()
        .enumerate()
        .map(|(i, range)| {
            let (from, to) = (range.start as usize * ch, range.end as usize * ch);
            Loaded {
                index: i,
                label: format!(
                    "{} – {}",
                    clock(frames_to_secs(range.start, sample_rate)),
                    clock(frames_to_secs(range.end, sample_rate))
                ),
                pcm: to_i16(&samples[from.min(samples.len())..to.min(samples.len())]),
                sample_rate,
                channels,
            }
        })
        .collect())
}

/// Chromaprint takes i16; captures and rips are 24-bit in f32.
fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)
        .collect()
}

fn report(result: &SideRecognition, loaded: &[Loaded]) {
    println!();
    println!(
        "NAMED     {} of {} track(s)",
        result.named,
        result.segments.len()
    );
    if let Some(album) = &result.album {
        let facts = result.album_facts.clone().unwrap_or_default();
        println!(
            "ALBUM     {}{}{}",
            album.title,
            facts.year.map_or(String::new(), |y| format!(" ({y})")),
            if facts.genres.is_empty() {
                String::new()
            } else {
                format!(" · {}", facts.genres.join(", "))
            }
        );
    }
    match &result.release {
        Some(rel) => {
            println!("RELEASE");
            println!("  title    {}", rel.title);
            if let Some(a) = &rel.artist {
                println!("  artist   {a}");
            }
            for (label, value) in [
                ("date", rel.date.as_deref()),
                ("label", rel.label.as_deref()),
                ("cat no", rel.catalog_number.as_deref()),
            ] {
                if let Some(v) = value {
                    println!("  {label:<8} {v}");
                }
            }
            println!("  mbid     {}", rel.mbid);
            if let Some(d) = &result.discogs {
                if let Some(g) = d.genre_tag() {
                    println!("  style    {g}");
                }
                if let Some(c) = &d.country {
                    println!(
                        "  pressed  {c}{}",
                        d.year.map_or(String::new(), |y| format!(", {y}"))
                    );
                }
                println!("  discogs  {}", d.id);
            }
            if let Some(side) = result.side {
                println!("  side     {side}");
            }
            println!(
                "  matched  {} of {} segment(s)",
                result.explained,
                result.segments.len()
            );
        }
        None if result.segments.is_empty() => {}
        None if result.album.is_some() => {}
        None => println!("RELEASE   not looked up (pass --album to identify the pressing)"),
    }
    if result.unresolved > 0 {
        println!(
            "  note     {} recording(s) MusicBrainz would not answer for — \
             this side was voted on incomplete data",
            result.unresolved
        );
    }

    println!();
    println!("TRACKS");
    for (seg, l) in result.segments.iter().zip(loaded) {
        match &seg.named {
            Some(t) => {
                let num = t
                    .number
                    .as_deref()
                    .map_or_else(String::new, |n| format!("{n}  "));
                let artist = t.artist.as_deref().unwrap_or("(unknown artist)");
                println!(
                    "  {:>2}. {:<24} → {num}{artist} — {}",
                    l.index + 1,
                    l.label,
                    t.title
                );
                if let Some(album) = &t.album {
                    println!("      off {}", album.title);
                }
            }
            None => {
                let why = seg.note.as_deref().unwrap_or("no match");
                println!("  {:>2}. {:<28} → — ({why})", l.index + 1, l.label);
                // Show what was on offer, so an operator can tell "not in
                // the database" from "matched something on another release".
                for c in seg.candidates.iter().take(2) {
                    let name = c.title.as_deref().unwrap_or(&c.recording_mbid);
                    println!("      considered {name} ({:.2})", c.score);
                }
            }
        }
    }
}

fn apply(session_dir: &Path, result: &SideRecognition, loaded: &[Loaded]) -> Result<()> {
    if result.named == 0 {
        println!("\nnothing to apply — nothing was identified");
        return Ok(());
    }
    let mut manifest = dub_rip::load_manifest(session_dir)?;
    let mut written = 0;
    for (seg, l) in result.segments.iter().zip(loaded) {
        let Some(named) = &seg.named else { continue };
        let Some(entry) = manifest.tracks.get_mut(l.index) else {
            continue;
        };
        // Artist and title are the deliverable and are written whenever
        // they were found, and so is the album they came with.
        entry.meta.title = Some(named.title.clone());
        if let Some(a) = &named.artist {
            entry.meta.artist = Some(a.clone());
        }
        if let Some(album) = &named.album {
            entry.meta.album = Some(album.title.clone());
        }
        if let Some(d) = &result.discogs {
            // Discogs' style taxonomy is the reason to ask it at all —
            // "Philly Soul" files a record where "Funk / Soul" does not.
            if let Some(g) = d.genre_tag() {
                entry.meta.genre = Some(g);
            }
        }
        if let Some(rel) = &result.release {
            entry.meta.album = Some(rel.title.clone());
            // MusicBrainz dates are often just a year; take the leading
            // four digits and only when they parse.
            if let Some(year) = rel
                .date
                .as_deref()
                .and_then(|d| d.get(..4))
                .and_then(|y| y.parse::<i32>().ok())
            {
                entry.meta.year = Some(year);
            }
        }
        written += 1;
    }
    dub_rip::save_manifest(session_dir, &manifest)?;
    println!("\napplied to {written} track(s) in rip.json");
    println!(
        "  re-run `dub rip-resplit {} --auto-split` to re-encode with the new tags,",
        session_dir.display()
    );
    println!("  or edit further in the app's review panel.");
    Ok(())
}

/// The repo's `.env`, found from the workspace this binary was built in,
/// so `cargo run -p dub-cli` reads it from any directory.
fn dot_env_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.env")
}

/// The value of `name` in `.env` text: `NAME=value` lines, `export`
/// allowed, `#` comments, quotes around the value dropped, the last line
/// winning. Empty counts as unset, so `.env.example` copied and not yet
/// filled in reads as no key.
fn dot_env_value(text: &str, name: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != name {
            continue;
        }
        let value = value.trim();
        let value = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or(""),
            _ => value.split(" #").next().unwrap_or("").trim_end(),
        };
        found = (!value.is_empty()).then(|| value.to_string());
    }
    found
}

struct Opts {
    path: PathBuf,
    key: Option<String>,
    apply: bool,
    album: bool,
    discogs_token: Option<String>,
}

fn parse_args(args: &[String]) -> Result<Opts> {
    let mut path: Option<PathBuf> = None;
    let mut key = None;
    let mut apply = false;
    let mut album = false;
    let mut discogs_token = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--key" => {
                key = Some(
                    iter.next()
                        .cloned()
                        .ok_or_else(|| anyhow!("--key expects a value"))?,
                );
            }
            "--apply" => apply = true,
            "--album" => album = true,
            "--discogs-token" => {
                discogs_token = Some(
                    iter.next()
                        .cloned()
                        .ok_or_else(|| anyhow!("--discogs-token expects a value"))?,
                );
            }
            other if other.starts_with("--") => {
                return Err(anyhow!("unknown recognize flag: {other}"));
            }
            other => path = Some(PathBuf::from(other)),
        }
    }
    Ok(Opts {
        path: path.ok_or_else(|| {
            anyhow!(
                "usage: dub recognize <session-dir | side.wav> [--key KEY] [--album] [--apply]\n  \
                 names each track's artist + title from AcoustID — no MusicBrainz, no throttle.\n  \
                 --album  also identify the pressing (album / label / cat no / A1-B3 numbers),\n           \
                 at one MusicBrainz request a second.\n  \
                 --discogs-token TOK  add Discogs style / pressing detail (implies --album);\n           \
                 also read from ${DISCOGS_ENV}.\n  \
                 --apply  write the result into a session's rip.json.\n  \
                 a session dir recognises its committed tracks; any decodable audio file is\n  \
                 auto-split first and is read-only.\n  \
                 the key may also come from ${KEY_ENV} or the repo's .env"
            )
        })?,
        key,
        apply,
        album,
        discogs_token,
    })
}

#[cfg(test)]
mod tests {
    use super::{dot_env_value, KEY_ENV};

    #[test]
    fn a_dot_env_line_gives_its_value() {
        let text = "# keys for test runs\n\nOTHER=1\nDUB_ACOUSTID_KEY=abc123\n";
        assert_eq!(dot_env_value(text, KEY_ENV).as_deref(), Some("abc123"));
        assert_eq!(dot_env_value(text, "OTHER").as_deref(), Some("1"));
    }

    #[test]
    fn export_quotes_spaces_and_trailing_comments_are_dropped() {
        let quoted = "export DUB_ACOUSTID_KEY = \"abc 123\"\n";
        assert_eq!(dot_env_value(quoted, KEY_ENV).as_deref(), Some("abc 123"));
        let single = "DUB_ACOUSTID_KEY='abc'";
        assert_eq!(dot_env_value(single, KEY_ENV).as_deref(), Some("abc"));
        let commented = "DUB_ACOUSTID_KEY=abc # the application key\r\n";
        assert_eq!(dot_env_value(commented, KEY_ENV).as_deref(), Some("abc"));
    }

    /// `.env.example` copied and not yet filled in reads as no key, so
    /// the error says what to do rather than AcoustID refusing "".
    #[test]
    fn an_empty_or_commented_out_key_is_no_key() {
        assert_eq!(dot_env_value("DUB_ACOUSTID_KEY=\n", KEY_ENV), None);
        assert_eq!(dot_env_value("DUB_ACOUSTID_KEY=\"\"\n", KEY_ENV), None);
        assert_eq!(dot_env_value("# DUB_ACOUSTID_KEY=abc\n", KEY_ENV), None);
        assert_eq!(dot_env_value("DUB_ACOUSTID_KEYS=abc\n", KEY_ENV), None);
        assert_eq!(dot_env_value("", KEY_ENV), None);
    }

    #[test]
    fn the_last_line_for_a_key_wins() {
        let text = "DUB_ACOUSTID_KEY=old\nDUB_ACOUSTID_KEY=new\n";
        assert_eq!(dot_env_value(text, KEY_ENV).as_deref(), Some("new"));
    }
}
