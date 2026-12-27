//! Daniel's taps on *Bam Bam*, 2026-12-26: "the grid jumps to it quickly and
//! then jumps back again". A live band, so its grid follows it. The lines
//! were on the off-beat: the three taps, eight beats apart, are all half a
//! beat from them, and Dub followed the band back to where it had been.
//!
//! Local audio; without the file the test says so and passes.

use dub_bpm::{follow_grid, half_a_beat_over, line_by_tap, uniform_beats, BeatGrid, TappedLine};
use dub_io::Track;

/// Under the home folder; the test is skipped where it is not.
const BAM_BAM: &str = "Desktop/Musik/Reggae/Sister Nancy - Bam Bam.mp3";
const BPM: f64 = 83.284_260_003_919_8;
const TAPS: [f64; 3] = [49.509, 55.269, 61.083];

#[test]
fn three_taps_on_the_same_one_name_the_same_one() {
    let song = std::path::Path::new(&std::env::var("HOME").unwrap_or_default()).join(BAM_BAM);
    if !song.exists() {
        eprintln!("skip bam_bam_tap: no {BAM_BAM}");
        return;
    }
    let track = Track::load_from_path(&song).expect("decode");
    let mut even = BeatGrid::none();
    even.bpm = BPM;
    even.confidence = 1.0;
    even.beats_per_bar = 4;
    even.beats = uniform_beats(BPM, 0.175_6, track.duration_seconds());
    let (rate, channels) = (track.sample_rate(), track.channels());
    let band = follow_grid(track.samples(), rate, channels, &even).expect("a live band");
    let by_the_taps = |beats: &[f64]| {
        TAPS.map(|tap| {
            let by = line_by_tap(beats, tap, true).expect("a line");
            let (line, at, off) = (by.line, by.at_secs, by.off_beats);
            println!("tap {tap:.3}: line {line} at {at:.3} s, {off:+.2} beats off");
            by
        })
    };
    // Dub had the lines on the off-beat, and every tap says so.
    let found = by_the_taps(&band.beats);
    assert!(found.iter().all(TappedLine::is_between_lines));
    let over = half_a_beat_over(track.samples(), rate, channels, &band.beats);
    let put_right = by_the_taps(&over);
    assert!(put_right.iter().all(|by| by.off_beats.abs() < 0.2));
    let ones = put_right.map(|by| by.line.rem_euclid(4));
    assert_eq!([ones[0]; 3], ones);
}
