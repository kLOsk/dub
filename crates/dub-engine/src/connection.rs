//! Whether MWM Phase is still sending.
//!
//! Its signal is silent while the platter stands, so silence alone says
//! nothing. How it got there does: a hand takes a record down through every
//! speed on the way, a receiver without power is gone between two samples.
//! In 480 s of hard juggling (2026-11-24 and -25) no hand took the carrier
//! from half speed to a twentieth in under 6 ms, and all 14 stops that ended
//! in silence had been under 3 % of playing speed for 20 ms before it.
//!
//! The receiver runs off any USB power, so what macOS sees on its ports
//! would only answer for some rigs. This hears a pulled plug, a pulled
//! cable and a dead receiver alike.

/// Speeds as a share of the platter's own: a record that was playing…
const PLAYING: f64 = 0.5;
/// …and one that stands, or sends nothing.
const STILL: f64 = 0.05;
/// Faster from one to the other than any hand.
const CUT_SECS: f64 = 0.003;
/// A radio gap shorter than this is over before anybody could read about it.
const SILENT_SECS: f64 = 0.25;
/// Carrier this long is Phase again, not the click of a plug going in.
const BACK_SECS: f64 = 0.02;
/// No platter: the count was started over.
const JUMP: f64 = 50.0;

/// Fed the counted carrier of a deck that reads Phase. RT-safe: scalars.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Connection {
    /// The count at the end of the last chunk, in frames at playing speed.
    count: Option<f64>,
    /// Since the last chunk at playing speed.
    since_playing: Option<f64>,
    still_secs: f64,
    /// This stillness began from one moment to the next.
    cut: bool,
    moving_secs: f64,
    lost: bool,
}

impl Connection {
    /// Whether the signal went away while the record was playing, and has
    /// not come back.
    pub(crate) fn lost(self) -> bool {
        self.lost
    }

    /// Whether the signal went from one moment to the next and is not back
    /// yet: known within [`CUT_SECS`], long before anybody could call it
    /// lost, so the song does not have to stop for it.
    pub(crate) fn gone(self) -> bool {
        self.lost || (self.cut && (self.still_secs > 0.0 || self.moving_secs < BACK_SECS))
    }

    /// One chunk of `frames` frames, `secs` long, with the `count` at its
    /// end; `None` on a deck that is not counting.
    pub(crate) fn feed(&mut self, count: Option<f64>, frames: f64, secs: f64) {
        let Some(now) = count else {
            *self = Self::default();
            return;
        };
        let Some(before) = self.count.replace(now) else {
            return;
        };
        let speed = ((now - before) / frames).abs();
        if speed > JUMP {
            *self = Self {
                count: Some(now),
                ..Self::default()
            };
            return;
        }
        if speed <= STILL {
            // A crackle on the way out does not make a hand of it.
            if self.still_secs == 0.0 && !self.gone() {
                self.cut = self.since_playing.is_some_and(|secs| secs <= CUT_SECS);
            }
            self.still_secs += secs;
            self.moving_secs = 0.0;
            self.lost |= self.cut && self.still_secs >= SILENT_SECS;
        } else {
            self.still_secs = 0.0;
            self.moving_secs += secs;
            self.lost &= self.moving_secs < BACK_SECS;
        }
        if speed >= PLAYING {
            self.since_playing = Some(0.0);
        } else if let Some(since) = self.since_playing.as_mut() {
            *since += secs;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAMES: f64 = 64.0;
    const SECS: f64 = FRAMES / 48_000.0;

    struct Rig {
        watch: Connection,
        count: f64,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                watch: Connection::default(),
                count: 0.0,
            }
        }

        fn chunk(&mut self, speed: f64) -> &mut Self {
            self.count += speed * FRAMES;
            self.watch.feed(Some(self.count), FRAMES, SECS);
            self
        }

        fn run(&mut self, speed: f64, secs: f64) -> &mut Self {
            let mut t = 0.0;
            while t < secs {
                self.chunk(speed);
                t += SECS;
            }
            self
        }

        /// From `from` to a stand in `secs`, evenly.
        fn stop(&mut self, from: f64, secs: f64) -> &mut Self {
            let mut t = 0.0;
            while t < secs {
                self.chunk(from * (1.0 - t / secs));
                t += SECS;
            }
            self
        }
    }

    #[test]
    fn a_plug_pulled_while_the_record_plays_is_a_lost_connection() {
        for speed in [1.0, 0.62, 1.35, -1.0, 4.0] {
            let mut rig = Rig::new();
            rig.run(speed, 1.0);
            assert!(!rig.watch.gone());
            rig.chunk(0.0);
            assert!(rig.watch.gone(), "{speed}: at once");
            rig.run(0.0, 0.2);
            assert!(!rig.watch.lost(), "{speed}: a gap in the radio");
            rig.run(0.0, 0.1);
            assert!(rig.watch.lost(), "{speed}");
            rig.run(0.0, 20.0);
            assert!(rig.watch.lost(), "{speed}: for as long as it is gone");
        }
        // Cut in the middle of a chunk.
        let mut rig = Rig::new();
        rig.run(1.0, 1.0).chunk(0.3).run(0.0, 0.3);
        assert!(rig.watch.lost());
    }

    #[test]
    fn it_is_there_again_when_the_carrier_is() {
        let mut rig = Rig::new();
        rig.run(1.0, 1.0).run(0.0, 1.0);
        rig.chunk(0.4).chunk(2.0).run(0.0, 0.5);
        assert!(rig.watch.lost(), "the click of the plug going in");
        assert!(rig.watch.gone());
        rig.run(1.0, 0.05);
        assert!(!rig.watch.lost() && !rig.watch.gone());
        rig.run(0.0, 0.3);
        assert!(rig.watch.lost(), "and lost a second time");
    }

    #[test]
    fn a_crackle_on_the_way_out_changes_nothing() {
        let mut rig = Rig::new();
        rig.run(1.0, 1.0).run(0.0, 0.1).chunk(0.4).chunk(2.0);
        assert!(rig.watch.gone());
        rig.run(0.0, 0.2);
        assert!(rig.watch.gone() && !rig.watch.lost());
        rig.run(0.0, 0.1);
        assert!(rig.watch.lost());
    }

    /// Six milliseconds from half speed is the hardest stop there is on
    /// record, and that one never came to rest.
    #[test]
    fn a_hand_on_the_record_is_not_one() {
        for ms in [12.0, 20.0, 100.0, 2000.0] {
            for speed in [1.0, -1.0, 3.0] {
                let mut rig = Rig::new();
                let secs = ms / 1000.0 * f64::max(1.0, speed);
                rig.run(speed, 1.0).stop(speed, secs).run(0.0, 5.0);
                assert!(!rig.watch.lost(), "{speed} to a stand in {secs} s");
                assert!(!rig.watch.gone(), "{speed} to a stand in {secs} s");
            }
        }
    }

    #[test]
    fn a_record_that_never_played_is_not_one() {
        let mut rig = Rig::new();
        rig.run(0.0, 5.0);
        assert!(!rig.watch.lost());
        rig.run(0.2, 1.0).run(0.0, 5.0);
        assert!(!rig.watch.lost(), "pushed slowly by hand");
    }

    /// Calibration starts the count over, also with the platter standing.
    #[test]
    fn a_count_that_starts_over_is_not_one() {
        let mut rig = Rig::new();
        rig.run(1.0, 5.0).stop(1.0, 0.1).run(0.0, 1.0);
        rig.count = 0.0;
        rig.run(0.0, 1.0);
        assert!(!rig.watch.lost());
        rig.run(1.0, 1.0).run(0.0, 1.0);
        assert!(rig.watch.lost());
        rig.watch.feed(None, FRAMES, SECS);
        assert!(!rig.watch.lost(), "another record was named");
    }
}
