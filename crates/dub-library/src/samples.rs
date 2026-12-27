//! The sounds Dub comes with (`apple/Dub/Resources/Samples`), laid into a
//! library once: copied beside the database, listed in a crate of their
//! own. And the ones the DJ cuts in Prep, in a crate beside it.
//!
//! Copied, not read out of the app: an app opened straight from the
//! download folder runs from a path that is different every time, and a
//! pad remembers a path.

use std::path::{Path, PathBuf};

use crate::error::{LibraryError, Result};
use crate::importer::{has_audio_extension, import_for_crate};
use crate::Library;

/// The files this library has been given, a name to a line. What is on the
/// list and gone was thrown away, and is not brought back.
const GIVEN_KEY: &str = "samples_given";

/// The crate the samples are listed in.
pub const SAMPLE_CRATE: &str = "Dub Samples";

/// The crate the DJ's own cuts are listed in.
pub const OWN_SAMPLE_CRATE: &str = "My Samples";

/// Copy the sounds in `bundled` to `folder` and list them in a crate of
/// their own: each of them once. A later Dub adds what is new in it, and
/// replaces a file it has improved, since a pad plays that file. `true` when
/// something was added.
///
/// The files stay out of "All Tracks": nobody's collection starts with a
/// train horn. Run again after a call that was cut short, it picks up
/// where that one stopped.
///
/// # Errors
/// [`LibraryError::Io`] when a file cannot be copied, and whatever the
/// import or the crate reports. Nothing is marked as given then.
pub fn give_samples(library: &mut Library, bundled: &Path, folder: &Path) -> Result<bool> {
    let given = library.setting(GIVEN_KEY)?.unwrap_or_default();
    let mut given: Vec<String> = given.lines().map(str::to_owned).collect();
    let first_time = given.is_empty();
    let there = crate_named(library, SAMPLE_CRATE)?;
    std::fs::create_dir_all(folder).map_err(|e| LibraryError::io(folder, e))?;

    let mut sounds: Vec<(u32, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(bundled).map_err(|e| LibraryError::io(bundled, e))? {
        let from = entry.map_err(|e| LibraryError::io(bundled, e))?.path();
        let Some(name) = from.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let to = folder.join(name);
        let known = given.iter().any(|g| g == name);
        // No crate and not the first time: the DJ wants none of this.
        if !known && (first_time || there.is_some()) {
            copy(&from, &to)?;
            given.push(name.to_owned());
            if has_audio_extension(&to) {
                sounds.push((track_number(&to), to));
            }
        } else if known && to.exists() && !same(&from, &to) {
            copy(&from, &to)?;
        }
    }
    if sounds.is_empty() {
        return Ok(false);
    }
    sounds.sort();

    let id = match there {
        Some(id) => id,
        None => library.create_crate(SAMPLE_CRATE, None)?,
    };
    for (_, sound) in &sounds {
        let track = import_for_crate(library, sound)?;
        library.add_track_to_crate(id, &track.uuid)?;
    }
    library.store_setting(GIVEN_KEY, &given.join("\n"))?;
    Ok(true)
}

/// List a sample the DJ has cut in [`OWN_SAMPLE_CRATE`], made with the first
/// one. Like Dub's own samples it stays out of "All Tracks".
///
/// # Errors
/// Whatever the import or the crate reports.
pub fn keep_sample(library: &mut Library, file: &Path) -> Result<()> {
    let track = import_for_crate(library, file)?;
    let id = match crate_named(library, OWN_SAMPLE_CRATE)? {
        Some(id) => id,
        None => library.create_crate(OWN_SAMPLE_CRATE, None)?,
    };
    library.add_track_to_crate(id, &track.uuid)?;
    Ok(())
}

fn crate_named(library: &Library, name: &str) -> Result<Option<i64>> {
    Ok(library
        .list_crates()?
        .into_iter()
        .find(|c| c.parent_id.is_none() && c.name == name)
        .map(|c| c.id))
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| LibraryError::io(to, e))
}

/// The crate's order is the files' own track numbers.
fn track_number(path: &Path) -> u32 {
    dub_io::read_metadata(path)
        .ok()
        .and_then(|m| m.track_number)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(u32::MAX)
}

/// The samples are small and this runs once a launch, off the main thread:
/// reading both is 6 MB.
fn same(a: &Path, b: &Path) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{tempdir, TempDir};

    fn tone(path: &Path) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..4_800_i16 {
            wav.write_sample(i % 100 * 80).unwrap();
        }
        wav.finalize().unwrap();
    }

    struct Fixture {
        library: Library,
        bundled: PathBuf,
        folder: PathBuf,
        _tmp: TempDir,
    }

    fn fixture() -> Fixture {
        let tmp = tempdir().unwrap();
        let bundled = tmp.path().join("app/Samples");
        std::fs::create_dir_all(&bundled).unwrap();
        tone(&bundled.join("Air Horn.wav"));
        tone(&bundled.join("Thunder.wav"));
        std::fs::write(bundled.join("About these samples.txt"), "whose they are").unwrap();
        Fixture {
            library: Library::open_at(&tmp.path().join("library.sqlite")).unwrap(),
            bundled,
            folder: tmp.path().join("data/Samples"),
            _tmp: tmp,
        }
    }

    fn crate_titles(library: &Library) -> Vec<String> {
        titles_in(library, SAMPLE_CRATE)
    }

    fn titles_in(library: &Library, name: &str) -> Vec<String> {
        let id = crate_named(library, name).unwrap().unwrap();
        library
            .list_crate_tracks(id)
            .unwrap()
            .into_iter()
            .filter_map(|t| t.title)
            .collect()
    }

    #[test]
    fn the_samples_arrive_once_in_a_crate_of_their_own() {
        let mut f = fixture();
        assert!(give_samples(&mut f.library, &f.bundled, &f.folder).unwrap());
        assert_eq!(crate_titles(&f.library), ["Air Horn", "Thunder"]);
        assert!(f.folder.join("Air Horn.wav").exists());
        assert!(
            f.folder.join("About these samples.txt").exists(),
            "whose they are travels with them"
        );
        assert_eq!(
            f.library.track_count().unwrap(),
            0,
            "a train horn is not part of the DJ's collection"
        );

        assert!(!give_samples(&mut f.library, &f.bundled, &f.folder).unwrap());
        assert_eq!(crate_titles(&f.library).len(), 2);
    }

    #[test]
    fn a_cut_of_the_djs_lands_in_their_own_crate() {
        let mut f = fixture();
        give_samples(&mut f.library, &f.bundled, &f.folder).unwrap();
        let cuts = f.folder.with_file_name("My Samples");
        std::fs::create_dir_all(&cuts).unwrap();
        for name in ["Fi Gwan 1.wav", "Fi Gwan 2.wav"] {
            tone(&cuts.join(name));
            keep_sample(&mut f.library, &cuts.join(name)).unwrap();
        }
        assert_eq!(
            titles_in(&f.library, OWN_SAMPLE_CRATE),
            ["Fi Gwan 1", "Fi Gwan 2"]
        );
        assert_eq!(crate_titles(&f.library).len(), 2, "Dub's own are apart");
        assert_eq!(f.library.track_count().unwrap(), 0);

        // The crate thrown away: the next cut starts a new one.
        let id = crate_named(&f.library, OWN_SAMPLE_CRATE).unwrap().unwrap();
        f.library.delete_crate(id).unwrap();
        tone(&cuts.join("Fi Gwan 3.wav"));
        keep_sample(&mut f.library, &cuts.join("Fi Gwan 3.wav")).unwrap();
        assert_eq!(titles_in(&f.library, OWN_SAMPLE_CRATE), ["Fi Gwan 3"]);
    }

    #[test]
    fn a_crate_thrown_away_stays_away() {
        let mut f = fixture();
        give_samples(&mut f.library, &f.bundled, &f.folder).unwrap();
        let id = f.library.list_crates().unwrap()[0].id;
        f.library.delete_crate(id).unwrap();
        std::fs::remove_file(f.folder.join("Thunder.wav")).unwrap();

        assert!(!give_samples(&mut f.library, &f.bundled, &f.folder).unwrap());
        assert!(f.library.list_crates().unwrap().is_empty());
        assert!(!f.folder.join("Thunder.wav").exists());
    }

    #[test]
    fn a_later_dub_adds_its_new_ones_and_mends_the_old() {
        let mut f = fixture();
        give_samples(&mut f.library, &f.bundled, &f.folder).unwrap();
        std::fs::remove_file(f.folder.join("Thunder.wav")).unwrap();

        tone(&f.bundled.join("Train Horn.wav"));
        std::fs::copy(
            f.bundled.join("About these samples.txt"),
            f.bundled.join("Air Horn.wav"),
        )
        .unwrap();
        assert!(give_samples(&mut f.library, &f.bundled, &f.folder).unwrap());
        assert_eq!(
            crate_titles(&f.library),
            ["Air Horn", "Thunder", "Train Horn"]
        );
        assert_eq!(
            std::fs::read(f.folder.join("Air Horn.wav")).unwrap(),
            std::fs::read(f.bundled.join("Air Horn.wav")).unwrap()
        );
        assert!(
            !f.folder.join("Thunder.wav").exists(),
            "a file the DJ threw away is not brought back"
        );
    }

    #[test]
    fn a_later_dub_leaves_a_dj_without_the_crate_alone() {
        let mut f = fixture();
        give_samples(&mut f.library, &f.bundled, &f.folder).unwrap();
        let id = f.library.list_crates().unwrap()[0].id;
        f.library.delete_crate(id).unwrap();
        tone(&f.bundled.join("Train Horn.wav"));

        assert!(!give_samples(&mut f.library, &f.bundled, &f.folder).unwrap());
        assert!(f.library.list_crates().unwrap().is_empty());
        assert!(!f.folder.join("Train Horn.wav").exists());
    }

    #[test]
    fn a_first_run_cut_short_is_finished_by_the_next() {
        let mut f = fixture();
        // Got as far as one file and an empty crate.
        std::fs::create_dir_all(&f.folder).unwrap();
        std::fs::copy(
            f.bundled.join("Air Horn.wav"),
            f.folder.join("Air Horn.wav"),
        )
        .unwrap();
        f.library.create_crate(SAMPLE_CRATE, None).unwrap();

        assert!(give_samples(&mut f.library, &f.bundled, &f.folder).unwrap());
        assert_eq!(f.library.list_crates().unwrap().len(), 1);
        assert_eq!(crate_titles(&f.library), ["Air Horn", "Thunder"]);
    }

    #[test]
    fn a_missing_folder_is_an_error_and_not_the_end_of_it() {
        let mut f = fixture();
        let nowhere = f.bundled.join("nowhere");
        assert!(give_samples(&mut f.library, &nowhere, &f.folder).is_err());
        assert!(give_samples(&mut f.library, &f.bundled, &f.folder).unwrap());
    }

    #[test]
    fn the_samples_dub_ships_are_all_there_and_in_order() {
        let mut f = fixture();
        let shipped =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apple/Dub/Resources/Samples");
        assert!(give_samples(&mut f.library, &shipped, &f.folder).unwrap());
        assert_eq!(
            crate_titles(&f.library),
            [
                "Ahh",
                "Fresh",
                "Scratch",
                "Ah Yeah",
                "Bass",
                "Siren Stab",
                "Siren Long",
                "Siren Riser",
                "Siren Two-Tone",
                "Siren Dive",
                "Snare Roots Splash",
                "Snare Fat Thunder",
                "Snare Rockers Fill",
                "Laser Dub",
                "Laser Battle",
            ]
        );
        assert!(f.folder.join("About these samples.txt").exists());
    }
}
