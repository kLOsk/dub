//! End-to-end M26a pipeline: synthetic "side" pushed through the
//! record-tap ring → armed session → spill + envelope → manual
//! splits → commit → tagged FLACs imported, pre-analyzed, archived,
//! spill removed, retry idempotent.

use std::time::Duration;

use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::HeapRb;

use dub_rip::{RipConfig, RipSession, RipState, StopReason, TrackMeta};

const SR: u32 = 44_100;
/// Three ~8 s "tracks" — long enough to satisfy MIN_SEGMENT_SECS,
/// short enough that analysis (chromaprint + grid + key + LUFS per
/// segment) keeps the test in single-digit seconds.
const SEG_SECS: u64 = 8;

fn seg_frames() -> u64 {
    SEG_SECS * u64::from(SR)
}

/// Interleaved stereo side: three tones at distinct frequencies and
/// levels. No gaps — splits are manual in M26a.
fn synthetic_side() -> Vec<f32> {
    let frames = usize::try_from(3 * seg_frames()).unwrap();
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let seg = i / usize::try_from(seg_frames()).unwrap();
        let (freq, amp) = match seg {
            0 => (220.0_f32, 0.7_f32),
            1 => (440.0, 0.5),
            _ => (880.0, 0.3),
        };
        #[allow(clippy::cast_precision_loss)]
        let t = i as f32 / SR as f32;
        let s = amp * (std::f32::consts::TAU * freq * t).sin();
        out.push(s);
        out.push(s);
    }
    out
}

/// A click track at a fixed tempo.
///
/// Decaying noise bursts, not tones: spectral flux needs *onsets*, and
/// a steady sine has none, so [`synthetic_side`] analyses to no tempo at
/// all. This is the smallest input that yields a real beat grid.
fn click_side(bpm: f64, secs: u64) -> Vec<f32> {
    let frames = usize::try_from(secs * u64::from(SR)).unwrap();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let period = (60.0 / bpm * f64::from(SR)) as usize;
    let decay = 0.02 * SR as f32;
    let mut out = Vec::with_capacity(frames * 2);
    let mut seed = 0x1234_5678_u32;
    for i in 0..frames {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        #[allow(clippy::cast_precision_loss)]
        let noise = (seed as f32 / u32::MAX as f32).mul_add(2.0, -1.0);
        #[allow(clippy::cast_precision_loss)]
        let env = (-((i % period) as f32) / decay).exp();
        let s = noise * env * 0.8;
        out.push(s);
        out.push(s);
    }
    out
}

/// Wait until the capture worker has drained at least `at_least`
/// frames and stopped growing, then stop the session.
///
/// Replaces a fixed `sleep(5ms)` before `stop()`. The worker breaks out
/// of its loop on the stop command without draining what is left in the
/// ring, so on a loaded machine a fixed sleep truncates the recording
/// and the test fails for a reason unrelated to what it tests. This was
/// a real intermittent failure once the suite started saturating all
/// cores.
fn drain_then_stop(session: &mut RipSession, at_least: u64) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut last = u64::MAX;
    let mut settled = 0;
    while std::time::Instant::now() < deadline {
        let n = session.status().recorded_frames;
        if n >= at_least && n == last {
            settled += 1;
            if settled >= 10 {
                break;
            }
        } else {
            settled = 0;
            last = n;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    session.stop().unwrap();
}

/// Start, and wait for the worker to take it. It picks the command up on
/// its next poll; anything pushed while it is still Armed is discarded as
/// backlog beyond the pre-roll, so on a loaded machine a test that pushed
/// straight away lost the head of its side and failed for a reason that
/// had nothing to do with what it tests.
fn start_recording(session: &mut RipSession) {
    session.start().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while session.status().state != RipState::Recording {
        assert!(
            std::time::Instant::now() < deadline,
            "worker never started recording"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Wait until the worker has read everything pushed into `tx`, then
/// for a few of its 1 ms polls so the last block it took is processed.
/// For checks that something did *not* happen: a fixed sleep there
/// passes without looking if the worker is behind.
fn wait_until_read(tx: &impl Observer) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !tx.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "worker never drained the ring"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(Duration::from_millis(5));
}

#[test]
fn record_split_commit_full_pipeline() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("rip-session");
    let mut cfg = RipConfig::new(SR, session_dir.clone());
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    // ---- Capture ------------------------------------------------
    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);

    let side = synthetic_side();
    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, 3 * seg_frames());
    let status = session.wait_stopped(Duration::from_secs(10)).unwrap();

    assert_eq!(status.state, RipState::Stopped(StopReason::Manual));
    assert_eq!(status.recorded_frames, 3 * seg_frames());
    let expected_chunks = usize::try_from(3 * seg_frames()).unwrap() / 64;
    assert_eq!(session.envelope_len(), expected_chunks);
    // The envelope carries the level staircase (0.7 / 0.5 / 0.3
    // amplitude tones), which is what the M26b gap detector will
    // read. Spot-check segment RMS ordering.
    let envelope = session.envelope_from(0);
    let seg_chunks = expected_chunks / 3;
    let mean_rms = |range: std::ops::Range<usize>| {
        let n = range.len() as f32;
        envelope[range].iter().map(|c| c.rms).sum::<f32>() / n
    };
    let (a, b, c) = (
        mean_rms(0..seg_chunks),
        mean_rms(seg_chunks..2 * seg_chunks),
        mean_rms(2 * seg_chunks..3 * seg_chunks),
    );
    assert!(
        a > b && b > c,
        "envelope must track the level staircase: {a} {b} {c}"
    );
    assert!(session.spill_path().exists());

    // ---- Split + metadata ----------------------------------------
    session
        .set_splits(vec![seg_frames(), 2 * seg_frames()])
        .unwrap();
    session
        .set_track_meta(
            0,
            TrackMeta {
                title: Some("Real Rock".into()),
                artist: Some("Sound Dimension".into()),
                album: Some("Studio One Side A".into()),
                year: Some(1967),
                genre: Some("Reggae".into()),
            },
        )
        .unwrap();
    session
        .set_track_meta(
            1,
            TrackMeta {
                title: Some("Version".into()),
                ..TrackMeta::default()
            },
        )
        .unwrap();

    // ---- Commit ---------------------------------------------------
    let mut library = dub_library::Library::open_at(&dir.path().join("library.sqlite")).unwrap();
    let outcome = session.commit(&mut library).unwrap();

    assert_eq!(outcome.segments.len(), 3);
    for seg in &outcome.segments {
        assert!(
            seg.library_uuid.is_some(),
            "segment {} failed: {:?}",
            seg.index,
            seg.error
        );
        assert!(seg.file.exists(), "encoded file missing: {:?}", seg.file);
    }
    assert!(outcome.is_complete());
    assert!(outcome.spill_removed);
    assert!(!session.spill_path().exists());
    let archive = outcome.archive.clone().unwrap();
    assert!(archive.exists());

    // Filenames derive from metadata.
    assert!(outcome.segments[0]
        .file
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("Sound Dimension - Real Rock"));

    // The encoded segment decodes to exactly the segment length.
    let track = dub_io::Track::load_from_path(&outcome.segments[0].file).expect("segment decodes");
    assert_eq!(track.frames() as u64, seg_frames());

    // Manifest carries the committed uuids (crash-safe resume state).
    let manifest = session.manifest();
    assert!(manifest
        .tracks
        .iter()
        .all(|t| t.library_uuid.is_some() && t.encoded_file.is_some()));
    assert_eq!(manifest.side_archive.as_deref(), Some("side.flac"));

    // ---- Retry is idempotent --------------------------------------
    let uuids: Vec<String> = outcome
        .segments
        .iter()
        .map(|s| s.library_uuid.clone().unwrap())
        .collect();
    let again = session.commit(&mut library).unwrap();
    let uuids_again: Vec<String> = again
        .segments
        .iter()
        .map(|s| s.library_uuid.clone().unwrap())
        .collect();
    assert_eq!(uuids, uuids_again, "retry must not re-import");
}

/// A committed rip must carry its detected tempo and key **in the
/// file**, not only in Dub's catalog. A FLAC dragged into Serato,
/// Traktor or rekordbox arrives with nothing but its tags, and a rip
/// that loses its BPM on the way out is half a rip.
///
/// This asserts the plumbing — that whatever analysis found reaches the
/// metadata block. How accurate the tempo is belongs to `dub-bpm`.
#[test]
fn a_committed_track_carries_its_bpm_and_key_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = RipConfig::new(SR, dir.path().join("rip-session"));
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);

    const SECS: u64 = 10;
    let side = click_side(120.0, SECS);
    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, SECS * u64::from(SR));
    session.wait_stopped(Duration::from_secs(10)).unwrap();

    let mut library = dub_library::Library::open_at(&dir.path().join("library.sqlite")).unwrap();
    let outcome = session.commit(&mut library).unwrap();
    let seg = &outcome.segments[0];
    assert!(seg.library_uuid.is_some(), "commit failed: {:?}", seg.error);
    // The re-tag pass reports through the same non-fatal channel as
    // analysis, so a silent tagging failure would show up here.
    assert!(seg.error.is_none(), "commit reported: {:?}", seg.error);

    let tag = metaflac::Tag::read_from_path(&seg.file).expect("read committed tags");
    let bpm: f64 = tag
        .get_vorbis("BPM")
        .and_then(|mut v| v.next().map(str::to_owned))
        .expect("a click track must land a BPM tag")
        .parse()
        .expect("the BPM tag must parse as a number");
    assert!(bpm.is_finite() && bpm > 0.0, "BPM tag was {bpm}");

    // Key is allowed to come back empty on non-musical input, but if it
    // is written it must be Camelot, which is what Dub compares on.
    if let Some(key) = tag.get_vorbis("INITIALKEY").and_then(|mut v| v.next()) {
        assert!(
            dub_spectral::parse_camelot(key).is_some(),
            "INITIALKEY must be Camelot notation, got {key:?}"
        );
    }
}

#[test]
fn producer_drop_fail_safe_stops_with_captured_audio() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = RipConfig::new(SR, dir.path().join("s"));
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 16);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);

    let tone: Vec<f32> = vec![0.5; 44_100 * 2];
    let mut pushed = 0;
    while pushed < tone.len() {
        pushed += tx.push_slice(&tone[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(tx); // engine detached mid-rip

    let status = session.wait_stopped(Duration::from_secs(10)).unwrap();
    assert_eq!(status.state, RipState::Stopped(StopReason::InputLost));
    assert_eq!(status.recorded_frames, 44_100);
    assert!(session.spill_path().exists(), "salvage WAV must survive");
}

#[test]
fn splits_rejected_while_recording_and_when_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = RipConfig::new(SR, dir.path().join("s"));
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 16);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);
    assert!(
        session.set_splits(vec![1_000]).is_err(),
        "splits must be rejected while recording"
    );

    let tone: Vec<f32> = vec![0.4; 44_100 * 2 * 12];
    let mut pushed = 0;
    while pushed < tone.len() {
        pushed += tx.push_slice(&tone[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, (tone.len() / 2) as u64);
    session.wait_stopped(Duration::from_secs(10)).unwrap();

    // 12 s recording: a 1 s head segment violates MIN_SEGMENT_SECS.
    assert!(session.set_splits(vec![u64::from(SR)]).is_err());
    // A clean 6/6 split is fine.
    session.set_splits(vec![6 * u64::from(SR)]).unwrap();
}

/// M26b: the same capture path, but the side carries real inter-track
/// silence — the detector must find it through the worker-built
/// envelope, not a synthetic one.
#[test]
fn auto_split_finds_the_gaps_in_a_side() {
    use dub_rip::GapConfig;

    const TRACK_SECS: u64 = 6;
    const GAP_SECS: f64 = 1.5;

    let dir = tempfile::tempdir().unwrap();
    let mut cfg = RipConfig::new(SR, dir.path().join("s"));
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);
    assert!(
        session.auto_split(&GapConfig::default()).is_err(),
        "auto split must be rejected while recording"
    );

    // Three tones separated by groove noise 54 dB down. The noise is
    // a deterministic ±0.002 alternation so the RMS is exact.
    let mut side: Vec<f32> = Vec::new();
    let push_tone = |side: &mut Vec<f32>, secs: u64| {
        for i in 0..secs * u64::from(SR) {
            #[allow(clippy::cast_precision_loss)]
            let t = i as f32 / SR as f32;
            let s = 0.5 * (std::f32::consts::TAU * 330.0 * t).sin();
            side.push(s);
            side.push(s);
        }
    };
    let push_noise = |side: &mut Vec<f32>| {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let frames = (GAP_SECS * f64::from(SR)) as u64;
        for i in 0..frames {
            let s = if i % 2 == 0 { 0.002 } else { -0.002 };
            side.push(s);
            side.push(s);
        }
    };
    push_tone(&mut side, TRACK_SECS);
    push_noise(&mut side);
    push_tone(&mut side, TRACK_SECS);
    push_noise(&mut side);
    push_tone(&mut side, TRACK_SECS);

    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, (side.len() / 2) as u64);
    session.wait_stopped(Duration::from_secs(10)).unwrap();

    // Short tracks, so the production 30 s minimum has to come down.
    let gap_cfg = GapConfig {
        min_track_secs: 5.0,
        min_gap_secs: 1.0,
        ..GapConfig::default()
    };

    let gaps = session.detect_gaps(&gap_cfg);
    assert_eq!(gaps.len(), 2, "expected two gaps: {gaps:?}");

    let secs = |frame: u64| frame as f64 / f64::from(SR);
    for (i, gap) in gaps.iter().enumerate() {
        let expect_start = (i as f64 + 1.0) * f64::from(TRACK_SECS as u32) + i as f64 * GAP_SECS;
        assert!(
            (secs(gap.start_frame) - expect_start).abs() < 0.2,
            "gap {i} starts at {} s, expected ~{expect_start}",
            secs(gap.start_frame)
        );
        assert!(
            (secs(gap.end_frame) - (expect_start + GAP_SECS)).abs() < 0.2,
            "gap {i} ends at {} s",
            secs(gap.end_frame)
        );
        // Split sits inside the silence, a pre-roll before the music.
        assert!(gap.boundary_frame > gap.start_frame && gap.boundary_frame < gap.end_frame);
    }

    assert_eq!(session.auto_split(&gap_cfg).unwrap(), 3);
    assert_eq!(
        session.manifest().boundaries_frames,
        gaps.iter().map(|g| g.boundary_frame).collect::<Vec<_>>(),
        "auto split must install exactly the detected boundaries"
    );
    assert_eq!(session.manifest().tracks.len(), 3);
}

/// M26b: the run-out groove comes off the last track.
///
/// Auto-stop always overshoots the end of the music — it has to wait
/// out its timer, and on a real side that landed 38–101 s past the
/// last note. Markers only split, so before this the whole overshoot
/// rode along on the final track. The side now ends where the music
/// does and the groove noise behind it is dropped; `side.flac` still
/// archives the full capture, so a re-split can reach back past it.
#[test]
fn the_run_out_is_trimmed_off_the_last_track() {
    use dub_rip::GapConfig;

    const TRACK_SECS: u64 = 6;
    const RUN_OUT_SECS: u64 = 8;

    let dir = tempfile::tempdir().unwrap();
    let mut cfg = RipConfig::new(SR, dir.path().join("s"));
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 21);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);

    let mut side: Vec<f32> = Vec::new();
    let push_tone = |side: &mut Vec<f32>| {
        for i in 0..TRACK_SECS * u64::from(SR) {
            #[allow(clippy::cast_precision_loss)]
            let t = i as f32 / SR as f32;
            let s = 0.5 * (std::f32::consts::TAU * 330.0 * t).sin();
            side.push(s);
            side.push(s);
        }
    };
    // Two tracks, because a side needs some quiet inside the music
    // for the floor to be measurable at all — a lone unbroken tone
    // has no contrast and the detector declines to touch it.
    push_tone(&mut side);
    for i in 0..(f64::from(SR) * 1.5) as u64 {
        let s = if i % 2 == 0 { 0.002 } else { -0.002 };
        side.push(s);
        side.push(s);
    }
    push_tone(&mut side);
    // Groove noise 54 dB down, with a lead-out tick riding over it —
    // the tick is what used to end the run-out early.
    for i in 0..RUN_OUT_SECS * u64::from(SR) {
        let tick = i > u64::from(SR) && i < u64::from(SR) + 200;
        let s = if tick { 0.05 } else { 0.002 };
        let s = if i % 2 == 0 { s } else { -s };
        side.push(s);
        side.push(s);
    }

    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, (side.len() / 2) as u64);
    session.wait_stopped(Duration::from_secs(10)).unwrap();

    let gap_cfg = GapConfig {
        min_track_secs: 5.0,
        min_gap_secs: 1.0,
        ..GapConfig::default()
    };
    assert_eq!(
        session.auto_split(&gap_cfg).unwrap(),
        2,
        "expected the two tracks, and the run-out as neither"
    );

    let manifest = session.manifest();
    let recorded = manifest.recorded_frames;
    let end = manifest.side_end();
    assert!(end < recorded, "nothing was trimmed: {end} of {recorded}");

    let secs = |frame: u64| frame as f64 / f64::from(SR);
    let music_end = 2.0 * TRACK_SECS as f64 + 1.5;
    assert!(
        (secs(end) - music_end).abs() < 1.5,
        "side ends at {:.2} s, music ends at {music_end}",
        secs(end)
    );

    // And that is where the last segment stops.
    let ranges = dub_rip::segments(&manifest.boundaries_frames, manifest.side_start(), end);
    assert_eq!(ranges.last().unwrap().end, end);
}

/// M26b: hands-off capture. Arm, drop the needle, walk away — the
/// worker starts on the first sound and stops itself in the run-out.
#[test]
fn auto_start_fires_on_the_needle_drop_and_keeps_the_pre_roll() {
    use dub_rip::AutoCapture;

    const PRE_ROLL_SECS: f32 = 0.5;

    let dir = tempfile::tempdir().unwrap();
    let mut cfg = RipConfig::new(SR, dir.path().join("s"));
    cfg.poll_interval = Duration::from_millis(1);
    cfg.auto = AutoCapture {
        start_threshold: Some(0.05),
        pre_roll_secs: PRE_ROLL_SECS,
        silence_stop_secs: None,
        silence_drop_db: 25.0,
    };
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    // No start() call anywhere in this test — the needle does it.

    // 2 s of lead-in groove noise, well under the trigger.
    let quiet: Vec<f32> = (0..2 * u64::from(SR))
        .flat_map(|i| {
            let s = if i % 2 == 0 { 0.002 } else { -0.002 };
            [s, s]
        })
        .collect();
    let mut pushed = 0;
    while pushed < quiet.len() {
        pushed += tx.push_slice(&quiet[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    wait_until_read(&tx);
    assert_eq!(
        session.status().state,
        RipState::Armed,
        "groove noise must not trip the trigger"
    );
    assert_eq!(session.status().recorded_frames, 0);

    // The music arrives.
    let tone: Vec<f32> = (0..3 * u64::from(SR))
        .flat_map(|i| {
            #[allow(clippy::cast_precision_loss)]
            let t = i as f32 / SR as f32;
            let s = 0.5 * (std::f32::consts::TAU * 220.0 * t).sin();
            [s, s]
        })
        .collect();
    let mut pushed = 0;
    while pushed < tone.len() {
        pushed += tx.push_slice(&tone[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    // Only the tone is recorded — the armed session discards the lead-in
    // beyond its pre-roll — so that is the floor to wait for.
    drain_then_stop(&mut session, 3 * u64::from(SR));
    let status = session.wait_stopped(Duration::from_secs(10)).unwrap();

    assert_eq!(status.state, RipState::Stopped(StopReason::Manual));
    // The tone, plus the pre-roll that was already in flight when the
    // trigger fired. Without the pre-roll ring the needle drop and the
    // first transient would be gone.
    let tone_frames = 3 * u64::from(SR);
    let pre_roll_frames = (PRE_ROLL_SECS * SR as f32) as u64;
    assert!(
        status.recorded_frames > tone_frames,
        "no pre-roll: recorded {} frames for a {tone_frames}-frame tone",
        status.recorded_frames
    );
    assert!(
        status.recorded_frames <= tone_frames + pre_roll_frames + u64::from(SR) / 2,
        "pre-roll ran long: {} frames",
        status.recorded_frames
    );
}

/// What the Mac did not keep up with is marked where it happened, kept
/// with the session, and still there when the session is opened again. A
/// loss before the recording runs is nobody's.
#[test]
fn sound_that_went_missing_is_marked_where_it_did() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("s");
    let mut cfg = RipConfig::new(SR, session_dir.clone());
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();
    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    let lost = Arc::new(AtomicU64::new(7));
    session.arm_counting(rx, Arc::clone(&lost)).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    start_recording(&mut session);

    let second = vec![0.25_f32; SR as usize * 2];
    let mut frames = 0;
    let mut play = |secs: u64, session: &RipSession| {
        for _ in 0..secs {
            let mut pushed = 0;
            while pushed < second.len() {
                pushed += tx.push_slice(&second[pushed..]);
                std::thread::sleep(Duration::from_millis(1));
            }
            frames += u64::from(SR);
        }
        while session.status().recorded_frames < frames {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let lose = |n: u64| {
        lost.fetch_add(n, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(20));
    };
    play(2, &session);
    assert_eq!(session.status().dropout_frames, Vec::<u64>::new());
    // Silence put in, then the backlog skipped: one dropout to the ear.
    lose(256);
    lose(512);
    play(4, &session);
    lose(64);
    play(1, &session);
    session.stop().unwrap();
    let status = session.wait_stopped(Duration::from_secs(10)).unwrap();

    // Each 1.2 s before the count moved: where to listen from.
    let marks =
        [2.0, 6.0].map(|secs| ((secs * f64::from(SR)) as u64) - (1.2 * f64::from(SR)) as u64);
    let marks = marks.to_vec();
    assert_eq!(status.dropout_frames, marks);
    assert_eq!(session.manifest().dropout_frames, marks);
    drop(session);
    let again = RipSession::from_session_dir(session_dir).unwrap();
    assert_eq!(again.status().dropout_frames, marks);
}

#[test]
fn silence_auto_stop_fires_in_the_run_out_but_not_between_tracks() {
    use dub_rip::AutoCapture;

    let dir = tempfile::tempdir().unwrap();
    let mut cfg = RipConfig::new(SR, dir.path().join("s"));
    cfg.poll_interval = Duration::from_millis(1);
    cfg.auto = AutoCapture {
        start_threshold: None,
        pre_roll_secs: 0.0,
        // Short enough to keep the test quick; long enough that the
        // 1.5 s inter-track gap below must not trip it.
        silence_stop_secs: Some(3.0),
        silence_drop_db: 25.0,
    };
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 22);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);

    let tone = |secs: f64| -> Vec<f32> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let frames = (secs * f64::from(SR)) as u64;
        (0..frames)
            .flat_map(|i| {
                #[allow(clippy::cast_precision_loss)]
                let t = i as f32 / SR as f32;
                let s = 0.5 * (std::f32::consts::TAU * 220.0 * t).sin();
                [s, s]
            })
            .collect()
    };
    let groove = |secs: f64| -> Vec<f32> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let frames = (secs * f64::from(SR)) as u64;
        (0..frames)
            .flat_map(|i| {
                let s = if i % 2 == 0 { 0.002 } else { -0.002 };
                [s, s]
            })
            .collect()
    };

    // Track, inter-track gap, track — the gap must not stop us.
    let mut side = tone(4.0);
    side.extend(groove(1.5));
    side.extend(tone(4.0));
    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    // The whole side on disk — or the session stopped early, which is
    // the failure this checks for. A fixed sleep could look before the
    // gap had been seen.
    let side_frames = (side.len() / 2) as u64;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let st = session.status();
        let ended = matches!(st.state, RipState::Stopped(_) | RipState::Failed);
        if ended || st.recorded_frames >= side_frames {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "worker never caught up"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        session.status().state,
        RipState::Recording,
        "a 1.5 s gap must not end the side"
    );

    // Now the run-out: groove noise past the timeout.
    let run_out = groove(5.0);
    let mut pushed = 0;
    while pushed < run_out.len() {
        pushed += tx.push_slice(&run_out[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }

    let status = session.wait_stopped(Duration::from_secs(10)).unwrap();
    assert_eq!(status.state, RipState::Stopped(StopReason::Silence));
    // Everything up to the auto-stop is kept — including the run-out
    // that triggered it; trimming is the split plan's job.
    assert!(status.recorded_frames >= 9 * u64::from(SR));
}

/// M26b: the crash case. A session dies mid-side — no stop, no
/// finalize, `rip.json` still claiming zero frames — and comes back
/// with its audio, its envelope, and a working commit path.
#[test]
fn interrupted_session_recovers_from_disk_and_commits() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("rip-session");
    let mut cfg = RipConfig::new(SR, session_dir.clone());
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);
    let side = synthetic_side();
    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, 3 * seg_frames());
    session.wait_stopped(Duration::from_secs(10)).unwrap();
    let recorded = session.manifest().recorded_frames;
    drop(session);

    // Simulate the crash: the manifest never learned the length (it is
    // only synced at wait_stopped) and the WAV header was never
    // rewritten, because nothing got to finalize it.
    let manifest_path = session_dir.join("rip.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["recorded_frames"] = serde_json::json!(0);
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let spill = session_dir.join("side.raw.wav");
    let mut bytes = std::fs::read(&spill).unwrap();
    bytes[4..8].copy_from_slice(&0_u32.to_le_bytes());
    let data_at = bytes.windows(4).position(|w| w == b"data").unwrap();
    bytes[data_at + 4..data_at + 8].copy_from_slice(&0_u32.to_le_bytes());
    std::fs::write(&spill, &bytes).unwrap();

    // ---- The next launch finds it ---------------------------------
    let found = dub_rip::list_recoverable(dir.path());
    assert_eq!(found.len(), 1, "unfinished rip must be offered: {found:?}");
    assert_eq!(found[0].session_dir, session_dir);
    assert!(found[0].was_interrupted, "header was never finalized");
    assert_eq!(found[0].frames, recorded);

    // ---- and reopens it -------------------------------------------
    let mut session = RipSession::from_session_dir(session_dir.clone()).unwrap();
    let status = session.status();
    assert_eq!(status.state, RipState::Stopped(StopReason::Recovered));
    assert_eq!(status.recorded_frames, recorded);
    assert_eq!(
        session.envelope_len(),
        usize::try_from(recorded).unwrap() / 64,
        "envelope must be rebuilt from the spill"
    );

    // The plan still works, and so does the commit.
    session
        .set_splits(vec![seg_frames(), 2 * seg_frames()])
        .unwrap();
    let mut library = dub_library::Library::open_at(&dir.path().join("library.sqlite")).unwrap();
    let outcome = session.commit(&mut library).unwrap();
    assert!(
        outcome.is_complete(),
        "recovered rip must commit: {outcome:?}"
    );
    assert_eq!(outcome.segments.len(), 3);

    // Committed: the spill is gone, so it is no longer on offer.
    assert!(dub_rip::list_recoverable(dir.path()).is_empty());
}

/// M26b / R-39: the commit reports each segment as it goes. Without
/// this the UI can only flip every dot when the whole pass returns,
/// which on a six-track side is minutes of apparent stall.
#[test]
fn commit_reports_progress_per_segment() {
    use dub_rip::CommitProgress;

    let dir = tempfile::tempdir().unwrap();
    let mut cfg = RipConfig::new(SR, dir.path().join("s"));
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);
    let side = synthetic_side();
    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, 3 * seg_frames());
    session.wait_stopped(Duration::from_secs(10)).unwrap();
    session
        .set_splits(vec![seg_frames(), 2 * seg_frames()])
        .unwrap();

    let mut library = dub_library::Library::open_at(&dir.path().join("library.sqlite")).unwrap();
    let mut events = Vec::new();
    let outcome = session
        .commit_with_progress(&mut library, &mut |event| events.push(event))
        .unwrap();
    assert!(outcome.is_complete());

    // Every segment starts and finishes, in order, before the archive.
    let expected: Vec<CommitProgress> = (0..3)
        .flat_map(|index| {
            [
                CommitProgress::Started { index },
                CommitProgress::Finished {
                    index,
                    imported: true,
                },
            ]
        })
        .chain(std::iter::once(CommitProgress::ArchiveStarted))
        .collect();
    assert_eq!(events, expected, "progress stream out of order");

    // Retrying a fully committed session short-circuits before the
    // segment loop (the spill is gone by then), so it reports nothing
    // at all rather than replaying a pass that isn't happening.
    let mut retry_events = Vec::new();
    let retry = session
        .commit_with_progress(&mut library, &mut |event| retry_events.push(event))
        .unwrap();
    assert!(
        retry_events.is_empty(),
        "a no-op retry must not fake progress: {retry_events:?}"
    );
    assert_eq!(retry.segments.len(), 3, "retry still reports the segments");
}

/// M26b re-split: the case review cannot catch — the split looked
/// right, the tracks imported, and only later does a boundary turn out
/// to be wrong. `side.flac` is the whole side, so fixing it needs no
/// record and no turntable.
#[test]
fn resplit_from_archive_replaces_the_earlier_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("rip-session");
    let mut cfg = RipConfig::new(SR, session_dir.clone());
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);
    let side = synthetic_side();
    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, 3 * seg_frames());
    session.wait_stopped(Duration::from_secs(10)).unwrap();

    // First split: three tracks.
    session
        .set_splits(vec![seg_frames(), 2 * seg_frames()])
        .unwrap();
    let library_path = dir.path().join("library.sqlite");
    let mut library = dub_library::Library::open_at(&library_path).unwrap();
    let first = session.commit(&mut library).unwrap();
    assert!(first.is_complete());
    assert_eq!(first.replaced_removed, 0, "a first commit replaces nothing");
    let old_uuids: Vec<String> = first
        .segments
        .iter()
        .map(|s| s.library_uuid.clone().unwrap())
        .collect();
    assert_eq!(old_uuids.len(), 3);
    for uuid in &old_uuids {
        assert!(
            library.track_exists(uuid).unwrap(),
            "first split must be in the library"
        );
    }
    // Committed: the spill is gone and only the archive remains.
    assert!(!session.spill_path().exists());
    assert!(session_dir.join("side.flac").exists());
    drop(session);

    // ---- Re-split, from the archive alone -------------------------
    let mut session = RipSession::resplit_from_archive(session_dir.clone()).unwrap();
    assert_eq!(
        session.manifest().replaced_uuids.len(),
        3,
        "the old tracks are queued for removal, not removed yet"
    );
    for uuid in &old_uuids {
        assert!(
            library.track_exists(uuid).unwrap(),
            "nothing may be destroyed before the replacement lands"
        );
    }
    assert!(
        session.envelope_len() > 0,
        "envelope rebuilt from the archive"
    );

    // Two tracks this time, on a different boundary.
    session
        .set_splits(vec![seg_frames() + seg_frames() / 2])
        .unwrap();
    let second = session.commit(&mut library).unwrap();
    assert!(second.is_complete(), "re-split must commit: {second:?}");
    assert_eq!(second.segments.len(), 2);
    assert_eq!(second.replaced_removed, 3, "old tracks removed on success");

    let new_uuids: Vec<String> = second
        .segments
        .iter()
        .map(|s| s.library_uuid.clone().unwrap())
        .collect();
    for uuid in &new_uuids {
        assert!(library.track_exists(uuid).unwrap(), "new split is in");
    }
    for uuid in &old_uuids {
        assert!(
            !library.track_exists(uuid).unwrap(),
            "replaced track {uuid} still in the library"
        );
    }
    assert!(
        session.manifest().replaced_uuids.is_empty(),
        "the removal queue must be cleared once drained"
    );
    // The archive survives, so the side can be split again.
    assert!(session_dir.join("side.flac").exists());
}

/// A dropped segment does not reach the library — and everything
/// around it still does.
///
/// A side is not all keepers: the lead-in chatter, a run-out the
/// detector took for music, a track the DJ does not want. Before this
/// the only recourse was to re-split the whole side (2026-09-23, from
/// the rig). The audio stays in `side.flac`, so the decision is
/// reversible by re-splitting; only the plan changes.
#[test]
fn a_dropped_segment_is_not_encoded_or_imported() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("rip-session");
    let mut cfg = RipConfig::new(SR, session_dir.clone());
    cfg.poll_interval = Duration::from_millis(1);
    let mut session = RipSession::new(cfg).unwrap();

    let ring = HeapRb::<f32>::new(1 << 20);
    let (mut tx, rx) = ring.split();
    session.arm(rx).unwrap();
    start_recording(&mut session);
    let side = synthetic_side();
    let mut pushed = 0;
    while pushed < side.len() {
        pushed += tx.push_slice(&side[pushed..]);
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_then_stop(&mut session, 3 * seg_frames());
    session.wait_stopped(Duration::from_secs(10)).unwrap();

    session
        .set_splits(vec![seg_frames(), 2 * seg_frames()])
        .unwrap();
    // Drop the middle one, which is the case a trim cannot express.
    session.set_segment_dropped(1, true).unwrap();

    // The flag is in the manifest, not in memory, so a crash mid-review
    // cannot resurrect a dropped take. (Checked before the commit: a
    // committed session has no spill left to reopen.)
    {
        let reloaded = RipSession::from_session_dir(session_dir.clone()).unwrap();
        assert!(reloaded.manifest().tracks[1].dropped);
        assert!(!reloaded.manifest().tracks[0].dropped);
    }

    let mut library = dub_library::Library::open_at(&dir.path().join("library.sqlite")).unwrap();
    let outcome = session.commit(&mut library).unwrap();

    let imported: Vec<usize> = outcome
        .segments
        .iter()
        .filter(|s| s.library_uuid.is_some())
        .map(|s| s.index)
        .collect();
    assert_eq!(
        imported,
        vec![0, 2],
        "the dropped segment must not import, and its neighbours must"
    );
    assert!(
        !outcome.segments.iter().any(|s| s.index == 1),
        "a dropped segment reports no outcome at all"
    );

    // Its audio is still in the archive: dropping edits the plan, not
    // the tape, so a re-split can bring it back.
    assert!(session_dir.join("side.flac").exists());
}
