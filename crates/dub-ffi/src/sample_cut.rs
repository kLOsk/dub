//! Prep's sample cutter: a stretch of the loaded track, written to a file
//! of its own.

use std::path::{Path, PathBuf};

use dub_encode::{encode_flac_24bit, write_tags, TrackTags};
use dub_io::{cut_piece, Track};
use dub_rip::sanitize_file_stem;

/// Write `track` between the two edges to `folder` as `<name> 1.flac`, or
/// the next number free there, and return the file.
///
/// # Errors
/// What went wrong, for the DJ to read.
pub(crate) fn write_cut(
    track: &Track,
    in_secs: f64,
    out_secs: f64,
    name: &str,
    folder: &Path,
) -> Result<PathBuf, String> {
    let piece = cut_piece(track, in_secs, out_secs)
        .ok_or("there is nothing between the edges yet — the track may still be loading")?;
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let (path, title) = free_name(folder, name)?;
    encode_flac_24bit(&piece, track.sample_rate(), track.channels(), &path)
        .map_err(|e| e.to_string())?;
    write_tags(
        &path,
        &TrackTags {
            title: Some(title),
            artist: track.artist().map(str::to_owned),
            comment: Some(format!("Cut from {name} at {}", clock(in_secs))),
            ..TrackTags::default()
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(path)
}

/// Numbered from the first one: a second cut of a tune is as likely as the
/// first, and `Fi Gwan` beside `Fi Gwan 2` hides which came first.
fn free_name(folder: &Path, name: &str) -> Result<(PathBuf, String), String> {
    let stem = sanitize_file_stem(name);
    (1..10_000)
        .map(|n| format!("{stem} {n}"))
        .map(|title| (folder.join(format!("{title}.flac")), title))
        .find(|(path, _)| !path.exists())
        .ok_or_else(|| format!("{} is full of cuts of {stem}", folder.display()))
}

fn clock(secs: f64) -> String {
    let minutes = (secs.max(0.0) / 60.0).floor();
    format!("{minutes:.0}:{:04.1}", secs.max(0.0) - minutes * 60.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tune() -> Track {
        #[allow(clippy::cast_precision_loss)]
        let samples = (0..88_200)
            .flat_map(|i| {
                let s = (i as f32 * 0.05).sin() * 0.5;
                [s, -s]
            })
            .collect();
        Track::from_interleaved(samples, 44_100, 2).unwrap()
    }

    #[test]
    fn a_cut_plays_back_as_the_stretch_it_was_cut_from() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("My Samples");
        let tune = tune();
        let path = write_cut(&tune, 0.5, 1.0, "Fi Gwan", &folder).unwrap();
        assert_eq!(path, folder.join("Fi Gwan 1.flac"));

        let back = Track::load_from_path(&path).unwrap();
        assert_eq!((back.sample_rate(), back.channels()), (44_100, 2));
        assert_eq!(back.frames(), 22_050);
        assert_eq!(back.title(), Some("Fi Gwan 1"));
        let (was, is) = (tune.frame(22_050 + 9_000), back.frame(9_000));
        assert!((was[0] - is[0]).abs() < 1e-5 && (was[1] - is[1]).abs() < 1e-5);
    }

    #[test]
    fn the_next_cut_of_a_tune_never_lands_on_the_last() {
        let tmp = tempfile::tempdir().unwrap();
        let tune = tune();
        let cut = || write_cut(&tune, 0.0, 0.2, "A/B: dub", tmp.path()).unwrap();
        let (first, second) = (cut(), cut());
        assert_eq!(first.file_name().unwrap(), "A-B- dub 1.flac");
        assert_eq!(second.file_name().unwrap(), "A-B- dub 2.flac");
        std::fs::remove_file(&first).unwrap();
        assert_eq!(cut(), first, "a number given back is free");
    }

    #[test]
    fn nothing_marked_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(write_cut(&tune(), 1.0, 1.0, "x", tmp.path()).is_err());
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_clock_reads_minutes_and_tenths() {
        assert_eq!(clock(83.46), "1:23.5");
        assert_eq!(clock(5.0), "0:05.0");
    }
}
