//! Dub's own sound code for the launch page: the siren box (five held tones,
//! the snare, the laser, the PT2399 echo and the DUB knob), the deck's
//! echo-out and the DUB FX table, behind C functions an `AudioWorklet` can call.
//!
//! The bank, the echo on the beat, the knob's curve and the bus limiter are
//! copied from `dub-engine` (`siren_bank.rs`, `siren_limit`) and `dub-ffi`
//! (`siren_dub_macro`), which cannot build for the browser; the sound itself
//! is `dub-dsp`, unchanged.
mod rig;

use dub_dsp::{one_pole_coeff, BoxSiren, DubSnare, EchoOut, Laser, Pt2399};
use rig::Rig;

const BLOCK: usize = 128;
const BUS_TRIM: f32 = 0.708;
const VOLUME_GLIDE_SECS: f32 = 0.005;

/// The keys after the five tones.
const SNARE: u32 = 5;
const LASER: u32 = 6;
/// Fat, the snare a fresh Dub plays.
const SNARE_DRUM: usize = 1;

const ECHO_BEATS: [f32; 6] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0];
const ECHO_MAX_MS: f32 = 1_000.0;
const LASER_BEATS: [f32; 3] = [0.25, 0.5, 1.0];
const LASER_EVERY_MS: f32 = 214.0;

struct Rack {
    rate: f32,
    tones: BoxSiren,
    tone: u32,
    snare: DubSnare,
    laser: Laser,
    echo: Pt2399,
    echo_on: bool,
    knob_ms: f32,
    beat_ms: f32,
    volume: f32,
    volume_now: f32,
    out: [f32; BLOCK * 2],
    throw: EchoOut,
    deck: [f32; BLOCK * 2],
    rig: Rig,
    reading: [f32; 7],
}

static mut RACK: Option<Rack> = None;

#[allow(static_mut_refs)]
fn unit() -> Option<&'static mut Rack> {
    // SAFETY: the worklet is single threaded and every entry point is called from it.
    unsafe { RACK.as_mut() }
}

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

impl Rack {
    fn echo_ms(&self) -> f32 {
        if self.beat_ms <= 0.0 {
            return self.knob_ms;
        }
        self.beat_ms * nearest_beats(&ECHO_BEATS, self.knob_ms, self.beat_ms)
    }
}

fn limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.6 {
        return x;
    }
    let y = ((a - 0.6) / 0.291).min(3.0);
    (0.6 + 0.291 * y * (27.0 + y * y) / (27.0 + 9.0 * y * y)).copysign(x)
}

#[no_mangle]
pub extern "C" fn start(rate: f32) -> *const f32 {
    // SAFETY: as in `unit`; the page calls this once, before anything else.
    unsafe {
        RACK = Some(Rack {
            rate,
            tones: BoxSiren::new(rate),
            tone: 0,
            snare: DubSnare::new(rate),
            laser: Laser::new(rate),
            echo: Pt2399::new(rate),
            echo_on: false,
            knob_ms: 200.0,
            beat_ms: 0.0,
            volume: 1.0,
            volume_now: 1.0,
            out: [0.0; BLOCK * 2],
            throw: EchoOut::new(rate),
            deck: [0.0; BLOCK * 2],
            rig: Rig::new(rate),
            reading: [0.0; 7],
        });
    }
    unit().map_or(std::ptr::null(), |r| r.out.as_ptr())
}

/// The DUB knob, 0..1.
#[no_mangle]
pub extern "C" fn dub(m: f32) {
    let Some(r) = unit() else { return };
    let m = m.clamp(0.0, 1.0);
    let speed = 1.0 - m * 0.35;
    let mix = 0.9 * m.powf(0.68);
    r.tones.set_speed(speed);
    r.laser.set_speed(speed);
    r.snare.set_dub(m);
    r.knob_ms = 200.0 + m * 800.0;
    let echo_ms = r.echo_ms();
    r.echo.set_delay_ms(echo_ms);
    r.echo.set_feedback(if m > 0.0 {
        10f32.powf((-6.2 + 3.7 * m) / 20.0)
    } else {
        0.0
    });
    r.echo.set_mix(mix);
    r.echo.set_filter(0.38 - m * 0.145);
    if mix > 1.0e-3 {
        r.echo_on = true;
    }
    r.volume = 10f32.powf(-2.2 * m / 20.0);
}

/// A key goes down: Fall, Wail, Rise, Two-Tone, Pulse, Snare, Laser. `beat_ms`
/// is the tune's beat for the echo to keep to, 0 while no tune is heard.
#[no_mangle]
pub extern "C" fn press(id: u32, beat_ms: f32) {
    let Some(r) = unit() else { return };
    r.beat_ms = beat_ms;
    let echo_ms = r.echo_ms();
    r.echo.set_delay_ms(echo_ms);
    if !r.echo_on {
        r.echo.snap_delay();
    }
    match id {
        SNARE => r.snare.hit(SNARE_DRUM),
        LASER => r.laser.press(if beat_ms > 0.0 {
            beat_ms * nearest_beats(&LASER_BEATS, LASER_EVERY_MS, beat_ms)
        } else {
            LASER_EVERY_MS
        }),
        tone => {
            r.tones.press(tone as usize);
            r.tone = tone;
        }
    }
}

/// The key comes up: the echo carries the tone.
#[no_mangle]
pub extern "C" fn let_go(id: u32) {
    let Some(r) = unit() else { return };
    match id {
        SNARE => {}
        LASER => r.laser.let_go(),
        tone if tone == r.tone => r.tones.let_go(),
        _ => {}
    }
}

/// Renders the next 128 frames into the buffer `start` returned (stereo, interleaved).
#[no_mangle]
pub extern "C" fn render() {
    let Some(r) = unit() else { return };
    r.out.fill(0.0);
    r.tones.process_block(&mut r.out, 2, 0);
    r.snare.process_block(&mut r.out, 2, 0);
    r.laser.process_block(&mut r.out, 2, 0);
    if r.echo_on {
        r.echo.process_block(&mut r.out, 2, 0);
        if r.echo.is_faded_out() {
            r.echo.reset();
            r.echo_on = false;
        }
    }
    let glide = 1.0 - (-1.0 / (VOLUME_GLIDE_SECS * r.rate)).exp();
    for frame in r.out.chunks_exact_mut(2) {
        r.volume_now += (r.volume - r.volume_now) * glide;
        let s = limit(frame[0] * r.volume_now * BUS_TRIM);
        frame.fill(s);
    }
}

/// Where the deck writes its 128 stereo frames before `throw_run`.
#[no_mangle]
pub extern "C" fn deck() -> *mut f32 {
    unit().map_or(std::ptr::null_mut(), |r| r.deck.as_mut_ptr())
}

/// ECHO OUT: one beat of `beat` frames, at the app's defaults.
#[no_mangle]
pub extern "C" fn throw_on(beat: usize) {
    let Some(r) = unit() else { return };
    let lp = one_pole_coeff(dub_dsp::DEFAULT_LPF_HZ, r.rate);
    r.throw.engage(beat, dub_dsp::DEFAULT_FEEDBACK, lp);
}

#[no_mangle]
pub extern "C" fn throw_off() {
    if let Some(r) = unit() {
        r.throw.release();
    }
}

#[no_mangle]
pub extern "C" fn throw_run() {
    if let Some(r) = unit() {
        r.throw.process_block(&mut r.deck, 2, 0);
    }
}

/// Which switch on the DUB FX table: Bass Bin, Seasick, Thunder Tank, Round Trip.
#[no_mangle]
pub extern "C" fn rig_switch(of: u32, on: u32) {
    if let Some(r) = unit() {
        r.rig.switch(of, on != 0);
    }
}

#[no_mangle]
pub extern "C" fn rig_bin(step: u32, tops_out: u32) {
    if let Some(r) = unit() {
        r.rig.bin.set_step(step as usize);
        r.rig.bin.set_tops_out(tops_out != 0);
    }
}

#[no_mangle]
pub extern "C" fn rig_sea(speed_hz: f32, depth: f32, again: f32, mix: f32) {
    if let Some(r) = unit() {
        r.rig.sea.set_speed(speed_hz);
        r.rig.sea.set_depth(depth);
        r.rig.sea.set_again(again);
        r.rig.sea.set_mix(mix);
    }
}

#[no_mangle]
pub extern "C" fn rig_tank(long: f32, bright: f32, wet: f32) {
    if let Some(r) = unit() {
        r.rig.tank.set_decay(0.55 + 0.41 * long.clamp(0.0, 1.0));
        r.rig.tank.set_tone(bright);
        r.rig.tank.set_wet(wet);
    }
}

#[no_mangle]
pub extern "C" fn rig_hit() {
    if let Some(r) = unit() {
        r.rig.tank.kick(1.0);
    }
}

/// `heads`: bit 0 is half a beat, bit 1 three quarters, bit 2 a whole one.
#[no_mangle]
pub extern "C" fn rig_trip(heads: u32, time: f32, again: f32, wet: f32, wobble: f32) {
    if let Some(r) = unit() {
        let up = [heads & 1 != 0, heads & 2 != 0, heads & 4 != 0];
        r.rig.tape.set_heads(up);
        r.rig.tape.set_time(time);
        r.rig.tape.set_again(again);
        r.rig.tape.set_wet(wet);
        r.rig.tape.set_wobble(wobble);
    }
}

#[no_mangle]
pub extern "C" fn rig_beat(secs: f32) {
    if let Some(r) = unit() {
        r.rig.tape.set_beat_secs(f64::from(secs));
    }
}

#[no_mangle]
pub extern "C" fn rig_clear() {
    if let Some(r) = unit() {
        r.rig.clear();
    }
}

#[no_mangle]
pub extern "C" fn rig_trim(db: f32) {
    if let Some(r) = unit() {
        r.rig.trim(db);
    }
}

#[no_mangle]
pub extern "C" fn rig_hold(on: u32) {
    if let Some(r) = unit() {
        r.rig.hold(on != 0);
    }
}

/// CHANGE RECORD, this many frames before the beat it is meant for.
#[no_mangle]
pub extern "C" fn rig_change(frames: u32) {
    if let Some(r) = unit() {
        r.rig.change(frames);
    }
}

/// The deck's buffer and the siren's through the table.
#[no_mangle]
pub extern "C" fn rig_run() {
    if let Some(r) = unit() {
        r.rig.run(&mut r.deck, &mut r.out);
        r.rig.read(&mut r.reading);
    }
}

/// What the table shows, see [`Rig::read`].
#[no_mangle]
pub extern "C" fn rig_reading() -> *const f32 {
    unit().map_or(std::ptr::null(), |r| r.reading.as_ptr())
}
