//! The DUB FX table for the launch page: the app's four boxes, wired as
//! `dub-engine`'s `dub_rig.rs` wires them, which cannot build for the browser.
//!
//! ```text
//!  record ─► BASS BIN ─► SEASICK ─┬─────────────────► heard
//!                                 │ TRIM
//!  siren, samples ────────────────┼─┬───────────────► heard
//!                                 ├─┴─► Round Trip ─┬─► heard
//!                                 └───► THUNDER TANK◄┴─► heard
//! ```
use dub_dsp::{BassBin, RoundTrip, Seasick, SpringReverb};

const FADE_SECS: f32 = 0.005;
const LIMIT_KNEE: f32 = 0.8;
const LIMIT_CEILING: f32 = 0.98;

/// A straight fade between 0 and 1.
struct Ramp {
    at: f32,
    to: f32,
    step: f32,
}

impl Ramp {
    fn new(at: f32, rate: f32) -> Self {
        Self {
            at,
            to: at,
            step: 1.0 / (FADE_SECS * rate).max(1.0),
        }
    }

    fn next(&mut self) -> f32 {
        self.at += (self.to - self.at).clamp(-self.step, self.step);
        self.at
    }
}

/// Where a record swap is. The page stands in for the needle, so the app's
/// "cueing" is the page's own business.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    Playing,
    Waiting(u32),
    Holding,
}

pub struct Rig {
    pub bin: BassBin,
    pub sea: Seasick,
    pub tank: SpringReverb,
    pub tape: RoundTrip,
    tank_fed: Ramp,
    heard: Ramp,
    fed: Ramp,
    change: Change,
    trim: f32,
    tank_level: f32,
    level_glide: f32,
}

impl Rig {
    pub fn new(rate: f32) -> Self {
        Self {
            bin: BassBin::new(rate),
            sea: Seasick::new(rate),
            tank: SpringReverb::new(rate),
            tape: RoundTrip::new(rate),
            tank_fed: Ramp::new(0.0, rate),
            heard: Ramp::new(1.0, rate),
            fed: Ramp::new(1.0, rate),
            change: Change::Playing,
            trim: 1.0,
            tank_level: 0.0,
            level_glide: 1.0 - (-1.0 / (0.15 * rate)).exp(),
        }
    }

    /// Bass Bin, Seasick, Thunder Tank, Round Trip.
    pub fn switch(&mut self, of: u32, on: bool) {
        match of {
            0 => self.bin.set_in(on),
            1 => self.sea.set_in(on),
            2 => self.tank_fed.to = f32::from(u8::from(on)),
            _ => self.tape.set_feed(on),
        }
    }

    /// Clean tape, still springs, and any record swap called off.
    pub fn clear(&mut self) {
        self.tape.set_hold(false);
        self.tape.clear();
        self.tank.reset();
        self.heard.to = 1.0;
        self.fed.to = 1.0;
        self.change = Change::Playing;
    }

    pub fn trim(&mut self, db: f32) {
        self.trim = 10f32.powf(db / 20.0);
    }

    pub fn hold(&mut self, on: bool) {
        if self.change != Change::Holding {
            self.tape.set_hold(on);
        }
    }

    /// CHANGE RECORD, `frames` before the beat it is meant for. The second
    /// press lets the next record in and the loop die away under it.
    pub fn change(&mut self, frames: u32) {
        self.change = match self.change {
            Change::Playing => Change::Waiting(frames),
            Change::Waiting(_) => Change::Playing,
            Change::Holding => {
                self.tape.set_feed(false);
                self.tape.let_go();
                self.heard.to = 1.0;
                self.fed.to = 1.0;
                Change::Playing
            }
        };
    }

    /// One block: `record` and `fx` are stereo, and come back as the two
    /// mixer channels the app has.
    pub fn run(&mut self, record: &mut [f32], fx: &mut [f32]) {
        self.bin.process_block(record, 2, 0);
        self.sea.process_block(record, 2, 0);
        for (r, f) in record.chunks_exact_mut(2).zip(fx.chunks_exact_mut(2)) {
            if let Change::Waiting(left) = self.change {
                self.change = if left == 0 {
                    self.heard.to = 0.0;
                    self.fed.to = 0.0;
                    self.tape.catch_last();
                    Change::Holding
                } else {
                    Change::Waiting(left - 1)
                };
            }
            let tune = 0.5 * (r[0] + r[1]);
            let played = 0.5 * (f[0] + f[1]);
            let sent = tune * self.trim * self.fed.next() + played;
            let echo = self.tape.tick(sent, tune);
            let springs = self.tank.tick((sent + echo) * self.tank_fed.next());
            self.tank_level += (springs * springs - self.tank_level) * self.level_glide;
            let heard = self.heard.next();
            for x in r {
                *x *= heard;
            }
            for x in f {
                *x = limit(*x + echo + springs);
            }
        }
    }

    /// Change (0 plays, 1 waits for the beat, 2 holds), held, the echo's and
    /// the springs' level, the phaser's two wheels, the echo's loop.
    pub fn read(&self, to: &mut [f32; 7]) {
        #[allow(clippy::cast_possible_truncation)]
        let [a, b] = self.sea.wheels().map(|x| x as f32);
        #[allow(clippy::cast_possible_truncation)]
        let loop_secs = self.tape.loop_secs() as f32;
        let change = match self.change {
            Change::Playing => 0.0,
            Change::Waiting(_) => 1.0,
            Change::Holding => 2.0,
        };
        let held = f32::from(u8::from(self.tape.is_held()));
        *to = [
            change,
            held,
            self.tape.level(),
            self.tank_level.sqrt(),
            a,
            b,
            loop_secs,
        ];
    }
}

fn limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= LIMIT_KNEE {
        return x;
    }
    let range = LIMIT_CEILING - LIMIT_KNEE;
    let y = ((a - LIMIT_KNEE) / range).min(3.0);
    (LIMIT_KNEE + range * y * (27.0 + y * y) / (27.0 + 9.0 * y * y)).copysign(x)
}
