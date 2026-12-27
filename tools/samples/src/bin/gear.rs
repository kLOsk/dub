//! The one-shots Dub comes with, played on its own gear: the held siren, the
//! dub snares and the laser, through the table's echo and springs.
//! `gear <folder>`. Daniel picked all ten by ear, 2026-12-27.
use dub_dsp::{BoxSiren, DubSnare, Laser, Pt2399, RoundTrip, SpringReverb};
use samples::{save, Failed, SR};
const B: usize = 48;
fn len(s: f32) -> usize {
    (s * SR) as usize / B * B
}
/// The DUB knob's curve, as the app has it.
fn knob(m: f32) -> (f32, f32, f32, f32, f32) {
    (
        1.0 - m * 0.35,
        200.0 + m * 800.0,
        if m > 0.0 {
            10f32.powf((-6.2 + 3.7 * m) / 20.0)
        } else {
            0.0
        },
        0.9 * m.powf(0.68),
        0.38 - m * 0.145,
    )
}
/// A siren tone held for `hold`, the knob at `m`, `bend(t)` on its speed.
fn siren(
    tone: usize,
    hold: f32,
    m: f32,
    delay_ms: f32,
    total: f32,
    bend: impl Fn(f32) -> f32,
) -> Vec<f32> {
    let (speed, _, fb, mix, filter) = knob(m);
    let mut v = BoxSiren::new(SR);
    let mut e = Pt2399::new(SR);
    e.set_delay_ms(delay_ms);
    e.snap_delay();
    e.set_feedback(fb);
    e.set_mix(mix);
    e.set_filter(filter);
    v.set_speed(speed * bend(0.0));
    v.press(tone);
    let mut out = vec![0.0; len(total) * 2];
    for (k, c) in out.chunks_mut(B * 2).enumerate() {
        let t = (k * B) as f32 / SR;
        v.set_speed(speed * bend(t));
        if t >= hold {
            v.let_go();
        }
        v.process_block(c, 2, 0);
        e.process_block(c, 2, 0);
    }
    out.chunks(2).map(|f| f[0]).collect()
}
fn snare(hits: &[(f32, usize, f32)], m: f32, total: f32) -> Vec<f32> {
    let mut out = vec![0.0; len(total)];
    for &(at, id, level) in hits {
        let mut s = DubSnare::new(SR);
        s.set_dub(m);
        s.hit(id);
        let mut b = vec![0.0; (out.len() - len(at)) * 2];
        for c in b.chunks_mut(B * 2) {
            s.process_block(c, 2, 0);
        }
        for (o, f) in out[len(at)..].iter_mut().zip(b.chunks(2)) {
            *o += f[0] * level;
        }
    }
    out
}
fn laser(
    taps: &[f32],
    every_ms: f32,
    hold: f32,
    speed: impl Fn(f32) -> f32,
    total: f32,
) -> Vec<f32> {
    let mut l = Laser::new(SR);
    let mut out = vec![0.0; len(total) * 2];
    let mut next = 0;
    for (k, c) in out.chunks_mut(B * 2).enumerate() {
        let t = (k * B) as f32 / SR;
        l.set_speed(speed(t));
        if next < taps.len() && t >= taps[next] {
            l.press(if hold > 0.0 { every_ms } else { 1.0e6 });
            next += 1;
        }
        if t >= taps[next.max(1) - 1] + hold.max(0.02) {
            l.let_go();
        }
        l.process_block(c, 2, 0);
    }
    out.chunks(2).map(|f| f[0]).collect()
}
/// Through the tape echo and a spring on each side: the table's own chain.
fn room(
    dry: Vec<f32>,
    beat: f64,
    again: f32,
    echo: f32,
    heads: [bool; 3],
    spring: f32,
    kick: f32,
) -> (Vec<f32>, Vec<f32>) {
    let mut tape = RoundTrip::new(SR);
    tape.set_beat_secs(beat);
    tape.set_heads(heads);
    tape.set_again(again);
    tape.set_wet(echo);
    tape.set_wobble(0.35);
    tape.set_feed(true);
    let mut tanks = [SpringReverb::new(SR), SpringReverb::new(SR)];
    for (t, d) in tanks.iter_mut().zip([0.86, 0.83]) {
        t.set_decay(d);
        t.set_wet(spring);
    }
    tanks[0].set_tone(0.45);
    tanks[1].set_tone(0.6);
    if kick > 0.0 {
        for t in &mut tanks {
            t.kick(kick);
        }
    }
    let (mut l, mut r) = (vec![], vec![]);
    for x in dry {
        let e = tape.tick(x, x);
        let s = x * 0.5 + e;
        l.push(x + e + tanks[0].tick(s));
        r.push(x + e + tanks[1].tick(s));
    }
    (l, r)
}
fn main() -> Result<(), Failed> {
    let out = std::env::args().nth(1).ok_or("gear <folder>")?;
    let put = |n: &str, (l, r): (Vec<f32>, Vec<f32>)| save(&format!("{out}/{n}.wav"), l, r);
    let beat = 60.0 / 140.0;
    let ms = beat as f32 * 1000.0;
    let all = [true, true, true];
    let last = [false, false, true];
    let dotted = [false, true, false];
    std::thread::scope(|s| {
        let mut jobs = vec![];
        jobs.push(s.spawn(|| {
            put(
                "Siren Stab",
                room(
                    siren(0, 0.30, 0.55, ms * 0.75, 6.0, |_| 1.0),
                    beat,
                    0.0,
                    0.0,
                    last,
                    0.22,
                    0.0,
                ),
            )
        }));
        jobs.push(s.spawn(|| {
            put(
                "Siren Long",
                room(
                    siren(1, 2.4, 0.5, ms, 8.0, |_| 1.0),
                    beat,
                    0.0,
                    0.0,
                    last,
                    0.2,
                    0.0,
                ),
            )
        }));
        jobs.push(s.spawn(|| {
            put(
                "Siren Riser",
                room(
                    siren(2, 1.7, 0.45, ms * 0.75, 7.0, |t| {
                        0.7 + 0.55 * (t / 1.7).min(1.0)
                    }),
                    beat,
                    0.0,
                    0.0,
                    last,
                    0.2,
                    0.0,
                ),
            )
        }));
        jobs.push(s.spawn(|| {
            put(
                "Siren Two-Tone",
                room(
                    siren(3, 1.2, 0.5, ms, 6.0, |_| 1.0),
                    beat,
                    0.0,
                    0.0,
                    last,
                    0.2,
                    0.0,
                ),
            )
        }));
        jobs.push(s.spawn(|| {
            put(
                "Siren Dive",
                room(
                    siren(0, 1.9, 0.6, ms * 0.75, 7.0, |t| {
                        (1.35 * 0.32f32.powf((t - 0.4).max(0.0) / 1.5)).max(0.3)
                    }),
                    beat,
                    0.0,
                    0.0,
                    last,
                    0.35,
                    0.0,
                ),
            )
        }));
        jobs.push(s.spawn(|| {
            put(
                "Snare Roots Splash",
                room(
                    snare(&[(0.0, 0, 1.0)], 0.75, 5.0),
                    beat,
                    0.45,
                    0.45,
                    dotted,
                    0.0,
                    0.0,
                ),
            )
        }));
        jobs.push(s.spawn(|| {
            put(
                "Snare Fat Thunder",
                room(
                    snare(&[(0.0, 1, 1.0)], 1.0, 7.0),
                    beat,
                    0.0,
                    0.0,
                    last,
                    0.25,
                    0.8,
                ),
            )
        }));
        jobs.push(s.spawn(|| {
            put("Snare Rockers Fill", {
                let b = beat as f32;
                room(
                    snare(
                        &[
                            (0.0, 2, 0.6),
                            (b / 4.0, 2, 0.75),
                            (b / 2.0, 2, 0.85),
                            (b, 1, 1.0),
                        ],
                        0.55,
                        7.0,
                    ),
                    beat,
                    0.55,
                    0.6,
                    dotted,
                    0.12,
                    0.0,
                )
            })
        }));
        jobs.push(s.spawn(|| {
            put(
                "Laser Dub",
                room(
                    laser(&[0.0], 0.0, 0.0, |_| 0.85, 6.0),
                    beat,
                    0.42,
                    0.7,
                    all,
                    0.3,
                    0.0,
                ),
            )
        }));
        jobs.push(s.spawn(|| {
            put(
                "Laser Battle",
                room(
                    laser(
                        &[0.0],
                        ms / 4.0 * 1.02,
                        beat as f32 * 2.0,
                        |t| 1.35 - 0.6 * (t / 0.86).min(1.0),
                        6.0,
                    ),
                    beat,
                    0.5,
                    0.55,
                    last,
                    0.25,
                    0.0,
                ),
            )
        }));
        for job in jobs {
            job.join().map_err(|_| "a render failed")??;
        }
        Ok(())
    })
}
