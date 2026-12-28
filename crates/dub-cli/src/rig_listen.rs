//! What a DJ's hands do to a control record, heard through the interface.
//!
//! [`Platter`] reads one turntable's timecode and says, a few milliseconds at
//! a time, how fast the record turns and whether there is anything to read.
//! `dub rig-walk` waits on it: a step is done when the record has done it.

use dub_timecode::{detect, DecodeOutput, Decoder, Detection, Format};

/// Frames per reading: the engine's own block.
pub(crate) const BLOCK: usize = 256;

/// Below this the needle is up, or the record stands still: a cartridge reads
/// speed, so both are silent. The engine's own threshold.
const SILENT: f32 = 0.01;
/// Under this confidence the signal is a thump or a hand on the arm.
const UNSURE: f32 = 0.5;
/// The hand is quicker than the ear is fussy: a stroke lasts 60 ms or more.
const HAND_SECS: f64 = 0.012;
/// How long the carrier is counted to name the record.
const LEARN_SECS: f64 = 0.4;

/// One reading of a turntable.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Reading {
    /// The stretch it covers.
    pub secs: f64,
    /// The record's speed: 1.0 at rest pitch, negative when pulled back, 0
    /// when it stands still or the needle is up.
    pub rate: f64,
    /// Where on the record the needle is, in seconds of groove, while the
    /// position code is read. Traktor MK2 has none we read.
    pub place: Option<f64>,
}

/// One turntable.
pub(crate) struct Platter {
    sample_rate: f32,
    decoder: Option<Decoder>,
    record: Option<Detection>,
    /// −1 once a record that plays turned out to run backwards: the plugs are
    /// swapped, which Dub puts right for itself and the walk has to as well.
    way: f64,
    way_known: bool,
    way_secs: f64,
    rate: f64,
    carrier: Carrier,
}

impl Platter {
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            decoder: None,
            record: None,
            way: 1.0,
            way_known: false,
            way_secs: 0.0,
            rate: 0.0,
            carrier: Carrier::default(),
        }
    }

    /// The record as a DJ names it, once it has been heard.
    pub(crate) fn record(&self) -> Option<String> {
        let found = self.record?;
        let name = match found.format {
            Format::SeratoCv02 => "Serato",
            Format::TraktorMk1 => "Traktor MK1",
            Format::TraktorMk2 => "Traktor MK2",
        };
        Some(format!("{name} at {}", found.speed.label()))
    }

    pub(crate) fn plugs_swapped(&self) -> bool {
        self.way < 0.0
    }

    /// One block of interleaved stereo.
    pub(crate) fn hear(&mut self, stereo: &[f32]) -> Reading {
        let secs = (stereo.len() / 2) as f64 / f64::from(self.sample_rate);
        let Some(decoder) = self.decoder.as_mut() else {
            self.learn(stereo, secs);
            return Reading {
                secs,
                ..Reading::default()
            };
        };
        let out = decoder.process(stereo);
        let now = if out.amplitude < SILENT || out.confidence < UNSURE {
            0.0
        } else {
            out.rate
        };
        self.find_the_way(&out, now, secs);
        self.rate += (now * self.way - self.rate) * (secs / (secs + HAND_SECS));
        Reading {
            secs,
            rate: self.rate,
            place: out
                .abs_position_frames
                .map(|frames| self.way * frames / f64::from(self.sample_rate)),
        }
    }

    fn learn(&mut self, stereo: &[f32], secs: f64) {
        let Some(hz) = self.carrier.count(stereo, secs) else {
            return;
        };
        let Some(found) = detect(hz, None) else {
            return;
        };
        let mut decoder = Decoder::with_absolute(found.format, self.sample_rate);
        decoder.set_platter_speed(found.speed);
        self.decoder = Some(decoder);
        self.record = Some(found);
    }

    /// The first half second of steady play settles which way is forward.
    fn find_the_way(&mut self, out: &DecodeOutput, rate: f64, secs: f64) {
        if self.way_known || out.confidence < 0.8 || (rate.abs() - 1.0).abs() > 0.2 {
            return;
        }
        self.way_secs += secs * rate.signum();
        if self.way_secs.abs() > 0.5 {
            self.way = self.way_secs.signum();
            self.way_known = true;
        }
    }
}

/// The carrier's frequency, by its upward crossings.
#[derive(Default)]
struct Carrier {
    secs: f64,
    crossings: u32,
    level: f32,
    under: bool,
    last_hz: Option<f64>,
}

impl Carrier {
    /// The frequency once two stretches in a row agree on it: a needle still
    /// landing or a platter still starting doesn't.
    fn count(&mut self, stereo: &[f32], secs: f64) -> Option<f64> {
        let frames = stereo.chunks_exact(2);
        let power: f32 = frames.clone().map(|f| f[0] * f[0]).sum();
        let level = (power / frames.len().max(1) as f32).sqrt();
        if level < SILENT / 2.0 {
            *self = Self::default();
            return None;
        }
        self.level = if self.level > 0.0 { self.level } else { level };
        self.level += (level - self.level) * 0.1;
        let gate = self.level * 0.4;
        for frame in frames {
            if frame[0] < -gate {
                self.under = true;
            } else if self.under && frame[0] > gate {
                self.under = false;
                self.crossings += 1;
            }
        }
        self.secs += secs;
        if self.secs < LEARN_SECS {
            return None;
        }
        let hz = f64::from(self.crossings) / self.secs;
        let agreed = self
            .last_hz
            .is_some_and(|was| (hz / was - 1.0).abs() < 0.02);
        self.last_hz = Some(hz);
        self.secs = 0.0;
        self.crossings = 0;
        agreed.then_some(hz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dub_timecode::signal::Generator;
    use std::path::Path;

    const SR: f32 = 48_000.0;

    fn turn(platter: &mut Platter, from: &mut Generator, secs: f64, rate: f64) -> Vec<Reading> {
        let level = 0.3 * rate.abs().min(1.0) as f32;
        let mut block = vec![0.0; BLOCK * 2];
        (0..(secs * f64::from(SR)) as usize / BLOCK)
            .map(|_| {
                from.render(&mut block, rate, level);
                platter.hear(&block)
            })
            .collect()
    }

    fn mean(readings: &[Reading]) -> f64 {
        readings.iter().map(|r| r.rate).sum::<f64>() / readings.len() as f64
    }

    #[test]
    fn names_the_record_and_reads_its_speed() {
        for (format, name) in [
            (Format::SeratoCv02, "Serato at 33"),
            (Format::TraktorMk1, "Traktor MK1 at 33"),
            (Format::TraktorMk2, "Traktor MK2 at 33"),
        ] {
            let (mut platter, mut record) = (Platter::new(SR), Generator::new(format, SR));
            turn(&mut platter, &mut record, 3.0, 1.0);
            assert_eq!(platter.record().as_deref(), Some(name));
            let up = turn(&mut platter, &mut record, 1.0, 1.06);
            assert!((mean(&up[60..]) - 1.06).abs() < 0.005, "{name}");
            let back = turn(&mut platter, &mut record, 1.0, -0.8);
            assert!((mean(&back[60..]) + 0.8).abs() < 0.02, "{name}");
            let still = turn(&mut platter, &mut record, 0.5, 0.0);
            assert!(still[60].rate.abs() < 0.02, "{name}");
        }
    }

    #[test]
    fn swapped_plugs_play_forward_all_the_same() {
        let (mut platter, mut record) = (Platter::new(SR), Generator::new(Format::SeratoCv02, SR));
        turn(&mut platter, &mut record, 3.0, -1.0);
        assert!(platter.plugs_swapped());
        let on = turn(&mut platter, &mut record, 0.5, -1.0);
        assert!((mean(&on) - 1.0).abs() < 0.01);
    }

    /// Real vinyl, where the recordings are (`testdata/timecode/README.md`).
    #[test]
    fn hears_a_real_hand() {
        let take = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/timecode/serato-cv02-steady-nominal.flac");
        if !take.exists() {
            eprintln!("skipped: {} is not here", take.display());
            return;
        }
        let hear = |platter: &mut Platter, name: &str| -> Vec<f64> {
            let take = take.with_file_name(name);
            let sound = dub_io::Track::load_from_path(take)
                .expect("a take")
                .samples_to_vec();
            sound
                .chunks_exact(BLOCK * 2)
                .map(|b| platter.hear(b).rate)
                .collect()
        };
        let mut platter = Platter::new(SR);
        let steady = hear(&mut platter, "serato-cv02-steady-nominal.flac");
        assert_eq!(platter.record().as_deref(), Some("Serato at 33"));
        let settled = &steady[400..];
        assert!(settled.iter().all(|r| (r - 1.0).abs() < 0.04));
        let scratch = hear(&mut platter, "serato-cv02-scratch.flac");
        let turns = scratch
            .iter()
            .filter(|r| r.abs() > 0.25)
            .map(|r| *r > 0.0)
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|w| w[0] != w[1])
            .count();
        assert!(turns >= 12, "{turns} turns of the hand");
    }
}
