//! The dub siren's bank — the keys the app offers.
//!
//! Five tones of the held, transistor-style box
//! ([`dub_dsp::BoxSiren`]) and two shots beside them: a dub snare and a
//! laser. The first bank (to 2026-12-22) was five one-shots after the
//! Rigsmith GS1, a gun-and-laser box; Daniel wanted the standard dub siren,
//! and picked this voice against it by ear. The chip's gun went the day
//! after ("blechern", tinny) for the snare, and its laser for a better one.
//!
//! The DSP crate keeps complete chip recreations (the HK628 toy IC, the
//! Benidub-style [`dub_dsp::SirenVoice`] patches, the SN76477) and each is a
//! faithful table of *that chip's* sounds. The product cut happens here: one
//! flat bank, each key naming the voice it plays on. The UI never sees a
//! unit, and firing routes by the key.

/// The laser's pace while its key is held: a quarter of a beat at 70 BPM, the
/// take it was voiced on. With a beat to match, the straight division of it
/// nearest this: a run of zaps a dotted beat apart trips over the tune.
const LASER_EVERY_MS: f32 = 214.0;
const LASER_BEATS: [f32; 3] = [0.25, 0.5, 1.0];

/// Time from one zap to the next on a deck whose beat is `beat_ms` (0 = none).
/// RT-safe.
pub(crate) fn laser_every_ms(beat_ms: f32) -> f32 {
    if beat_ms <= 0.0 {
        return LASER_EVERY_MS;
    }
    beat_ms * nearest_beats(&LASER_BEATS, LASER_EVERY_MS, beat_ms)
}

/// The snare a fresh engine plays: Fat, the one in the middle.
pub const SIREN_SNARE_DEFAULT: usize = 1;

/// Which voice a key plays on, and the program / preset index in that
/// voice's own table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SirenVoiceId {
    /// A tone of the held siren, [`dub_dsp::BoxSiren`].
    Box(usize),
    /// The [`dub_dsp::DubSnare`], whichever of its drums the DJ chose.
    Snare,
    /// The [`dub_dsp::Laser`].
    Laser,
    /// A [`dub_dsp::Hk628`] program (the GS1-style toy-chip shots).
    Hk628(usize),
    /// A Benidub-style MODE patch on the generic [`dub_dsp::SirenVoice`].
    Ds01e(usize),
    /// A [`dub_dsp::Sn76477`] preset patch.
    Sn76477(usize),
}

/// One key in the bank: the name it carries and the voice it fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SirenShot {
    /// Display name, as printed on the key.
    pub name: &'static str,
    /// The voice and the entry in its table that this key plays.
    pub voice: SirenVoiceId,
}

impl SirenShot {
    /// Whether the key sounds while it is held. The others are one-shots: a
    /// tap plays the whole of it. (The laser held fires one after another.)
    #[must_use]
    pub const fn is_held(&self) -> bool {
        matches!(self.voice, SirenVoiceId::Box(_))
    }
}

/// The bank, in key order — the index is the preset id the FFI takes and
/// the key's position on the box: the held tones, then the shots.
pub const SIREN_BANK: [SirenShot; 7] = [
    SirenShot {
        name: "Fall",
        voice: SirenVoiceId::Box(0),
    },
    SirenShot {
        name: "Wail",
        voice: SirenVoiceId::Box(1),
    },
    SirenShot {
        name: "Rise",
        voice: SirenVoiceId::Box(2),
    },
    SirenShot {
        name: "Two-Tone",
        voice: SirenVoiceId::Box(3),
    },
    SirenShot {
        name: "Pulse",
        voice: SirenVoiceId::Box(4),
    },
    SirenShot {
        name: "Snare",
        voice: SirenVoiceId::Snare,
    },
    SirenShot {
        name: "Laser",
        voice: SirenVoiceId::Laser,
    },
];

/// Number of shots in the bank.
pub const SIREN_BANK_COUNT: usize = SIREN_BANK.len();

/// Shot `id`, or `None` past the end of the bank.
#[must_use]
pub fn siren_shot(id: usize) -> Option<&'static SirenShot> {
    SIREN_BANK.get(id)
}

/// Display name of shot `id` (empty past the end of the bank).
#[must_use]
pub fn siren_shot_name(id: usize) -> &'static str {
    SIREN_BANK.get(id).map_or("", |s| s.name)
}

/// The repeats a beat-matched echo may take, in beats.
const SYNC_BEATS: [f32; 6] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0];

/// The longest echo the box holds, in ms (the DS01E's TIME knob ends here
/// too). A length on the beat past it is passed over for a shorter one.
const ECHO_MAX_MS: f32 = 1_000.0;

/// The length on the beat nearest `knob_ms`, in beats of `beat_ms` — nearest
/// as an ear hears it, by ratio. The DUB knob says how long the echo is; this
/// keeps its repeats in time. RT-safe.
#[must_use]
pub fn siren_echo_beats(knob_ms: f32, beat_ms: f32) -> f32 {
    nearest_beats(&SYNC_BEATS, knob_ms, beat_ms)
}

/// The one of `lengths` (beats, shortest first) nearest `want_ms`.
fn nearest_beats(lengths: &[f32], want_ms: f32, beat_ms: f32) -> f32 {
    let mut best = lengths[0];
    let mut off = f32::INFINITY;
    for &beats in lengths {
        let ms = beat_ms * beats;
        let ratio = (ms / want_ms).max(want_ms / ms);
        if ms <= ECHO_MAX_MS && ratio < off {
            best = beats;
            off = ratio;
        }
    }
    best
}

/// The echo's time in ms: the knob's own, or with a beat to match
/// (`beat_ms > 0`) the length on it nearest the knob's. A knob never set
/// (0) asks for one beat. RT-safe.
pub(crate) fn echo_ms(knob_ms: f32, beat_ms: f32) -> f32 {
    if beat_ms <= 0.0 {
        return knob_ms;
    }
    let want = if knob_ms > 0.0 { knob_ms } else { beat_ms };
    beat_ms * siren_echo_beats(want, beat_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the tempo and the knob, a beat-matched echo is on the beat,
    /// within the box's second, and near what the knob asked for.
    #[test]
    fn a_beat_matched_echo_is_near_the_knob_at_every_tempo() {
        for bpm in (60_u16..=180).step_by(5) {
            let beat = 60_000.0 / f32::from(bpm);
            for knob in (200_u16..=1_000).step_by(50) {
                let knob = f32::from(knob);
                let ms = echo_ms(knob, beat);
                assert!(ms <= ECHO_MAX_MS);
                assert!(SYNC_BEATS.iter().any(|b| (ms / beat - b).abs() < 1e-3));
                let ratio = (ms / knob).max(knob / ms);
                assert!(ratio <= 1.5, "{bpm} BPM, knob {knob}: {ms} ms");
            }
        }
    }

    /// Held, the laser fires on the beat, at about the pace it was voiced at.
    #[test]
    fn a_held_laser_keeps_to_the_beat() {
        assert!((laser_every_ms(0.0) - 214.0).abs() < 1e-3);
        for (bpm, beats) in [(70.0, 0.25), (90.0, 0.25), (140.0, 0.5), (174.0, 0.5)] {
            let beat = 60_000.0 / bpm;
            let every = laser_every_ms(beat) / beat;
            assert!((every - beats).abs() < 1e-3, "{every} beats at {bpm} BPM");
        }
    }

    #[test]
    fn every_shot_points_inside_its_chips_table() {
        for shot in &SIREN_BANK {
            let in_range = match shot.voice {
                SirenVoiceId::Box(i) => i < dub_dsp::BOX_PATCH_COUNT,
                SirenVoiceId::Snare => SIREN_SNARE_DEFAULT < dub_dsp::SNARE_PATCH_COUNT,
                SirenVoiceId::Laser => true,
                SirenVoiceId::Hk628(i) => i < dub_dsp::HK628_PROGRAM_COUNT,
                SirenVoiceId::Ds01e(i) => i < dub_dsp::BENIDUB_PRESET_COUNT,
                SirenVoiceId::Sn76477(i) => i < dub_dsp::SN76477_PRESET_COUNT,
            };
            assert!(in_range, "{} points past its chip's table", shot.name);
        }
    }

    #[test]
    fn the_bank_plays_the_sounds_it_names() {
        // Every name is the voice's own, so a re-ordered table would be
        // caught here.
        for shot in &SIREN_BANK {
            let own = match shot.voice {
                SirenVoiceId::Box(i) => dub_dsp::box_patch(i).name,
                // One drum of three, and the only sound of its kind.
                SirenVoiceId::Snare => "Snare",
                SirenVoiceId::Laser => "Laser",
                SirenVoiceId::Hk628(i) => dub_dsp::hk628_program_name(i),
                SirenVoiceId::Ds01e(i) => dub_dsp::benidub_preset_name(i),
                SirenVoiceId::Sn76477(i) => dub_dsp::sn76477_preset_name(i),
            };
            assert_eq!(shot.name, own);
        }
    }

    #[test]
    fn the_siren_tones_are_held_and_the_shots_are_not() {
        let held: Vec<bool> = SIREN_BANK.iter().map(SirenShot::is_held).collect();
        assert_eq!(held, [true, true, true, true, true, false, false]);
    }

    #[test]
    fn names_are_unique_and_lookups_bound() {
        let mut names: Vec<&str> = SIREN_BANK.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), SIREN_BANK_COUNT);
        assert_eq!(siren_shot_name(SIREN_BANK_COUNT), "");
        assert!(siren_shot(SIREN_BANK_COUNT).is_none());
        assert_eq!(siren_shot(6).map(|s| s.name), Some("Laser"));
    }
}
