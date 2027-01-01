# LESSONS.md — pitfalls and hard-won decisions

> Distilled from the M0→M26b build (the blow-by-blow lives in git history
> and the `SHIPPED.md` milestone index). This is the "don't repeat these
> mistakes" file: every entry cost us a debugging session or a dogfood night.
> Read it before touching the subsystem it names.

---

## Audio thread (RT-safety)

- **An interface can stay broken after one overload, and nothing in Dub shows
  it.** 2026-12-27: four skipped cycles on an SL 3 (an old kernel driver with a
  341 ms ring), then echo and crackle for good while decoder, drift and
  callback timing were all in order. The one trace is the jump in the stream's
  own sample clock, so count that and open the device again. Two traps in the
  reopening: the driver runs on for 0.39 s after the last client closes, so a
  faster reopen resets nothing; and it seems to restart its ring where it
  stopped, so the first round is reported early, the Mac runs ahead (42.7 ×
  real time, once) and drops every block until real time catches up. Compare a
  new stream's clock with real time before trusting it.
- **An SL 3 says it lost sound a second after it did.** Its driver keeps a ring of
  a third of a second (16 384 frames). When the Mac chokes, Dub is handed the
  ring's old round once more, sample for sample, and only then a gap in the time
  stamps: in the side of 2026-12-29 the repeat starts 0.9 and 1.1 s before the
  first loss was counted, and each stumble counted three or four. So a rip's mark
  is set 1.2 s back and losses within 3 s are one (`LossMarks`). To find such a
  place in a file, look for samples equal to those 16 384 frames before; silence
  there is none.
- **What moves all the time never goes on `WaveformAppModel`.** Any published
  change of it draws the whole window again, 80 to 150 ms with a real library in a
  Debug build. The pitch (2026-11), the input level (2026-09-26) and the rip's
  clock (2026-12-29) each had to be taken off it, the last after it had starved the
  recording it was counting. A clock or a meter gets an object of its own that one
  small view watches (`RipLive`), or reads the engine on its own layer. A test
  window with an empty library hides it: 10 ms there.
- **After sleep the interface is opened again, whatever the numbers say.**
  2026-12-29, SL 3: macOS resets it while waking, the stream Dub had goes on,
  the needles are read as always, and nothing comes out. Neither watch could
  see it: both streams were calling, and the hole fell into the first second of
  a stream, which is not counted. On the way down it drops out and comes back
  several times, and each reopening played a second of music into the night. So
  nothing is opened between `willSleep` and `didWake`, and always after
  (`SleepWatch`). It hid behind the measuring: `sample` holds the process for
  seconds, Dub took that for a hole and repaired itself.
- **Never drop an `Arc<Track>` or `Box<TimecodeInput>` on the audio thread.**
  Transport changes and mid-stream re-cals bounce the displaced value back
  through a *trash channel* for main-thread disposal (`pending_disposal` +
  an `AtomicU64` overflow counter; `EngineHandle::reclaim` drains it). Dropping
  on the render thread is a hidden `free()` syscall.
- **Load must never block playback.** The audio thread only needs the
  `Arc<Track>` to start — *not* peaks, *not* a beat grid. M10.5v gated playback
  on in-`load_track` beat-grid analysis; an O(N²) blowup in `SpectralFrameStream`
  turned a "~100 ms" doc-comment into multi-second stalls. Decode + peaks +
  grid all run off the load path now. PRD §6.4.
- **"Load never blocks playback" also means the DECODE.** The synchronous
  whole-file decode in `load_track` scaled with track length — measured on a
  real 70-minute 320 kbps mixtape: **11.6 s before the deck could play**
  (release build, ~363× realtime; the "~50 ms for a 4-minute MP3" doc-comment
  was off by ~13×; *measure, don't trust comments*). The fix is decode-ahead:
  decode ~4 s of head synchronously, pre-allocate the full buffer from the
  container's declared frame count, stream the tail on a `dub-decode-{idx}`
  thread behind an atomic watermark (`dub-io::SampleStore`). `Track::frame`
  clamps to the watermark, so a playhead past the frontier renders silence and
  self-heals — the engine transport needed **zero** changes because
  out-of-range-reads-silence was already `frame()`'s contract. Same mixtape
  now playable in 1.1 s (buffer-allocation-bound); 4-minute tune in ~70 ms.
  Two invariants to keep: streaming vs one-shot decode is pinned
  **byte-identical** by test, and `#![forbid(unsafe_code)]` survives because
  the streaming buffer stores f32 *bit patterns in `AtomicU32`s* (Relaxed
  element loads are plain moves on every target we ship; the Release/Acquire
  watermark orders them) — don't "optimise" it into `UnsafeCell` + raw slices.
  Consequence for offline analysis: a streaming track can't borrow `&[f32]`
  (`samples()` returns empty); tap-to-grid copies the decoded prefix
  (`samples_for_offline_analysis`), the uncached worker paths park until the
  tail lands (`FullSamples`). Container without a declared frame count / rate
  / channels falls back to the old one-shot decode transparently.
- **Never hold the library mutex across an O(track-length) pass.**
  `dub-ffi::DubLibrary` serializes everything behind one `Mutex`;
  `analyze_track` used to hold it for the whole decode + fingerprint + BPM +
  key + peaks + loudness pass (seconds to tens of seconds, at `.background`
  QoS = E-cores, stretching it further). Every deck-load lookup on the main
  actor (`active_beat_grid`, `track_normalization_gain`, `track_path`, hot
  cues, history) queued behind it — loads froze for the remaining analysis
  time of the *previous* track, which read as "loading takes forever and
  scales with track length". Fix: three-phase split (`analyze_prepare` locked
  read → `analyze_compute` **lock-free** → `analyze_commit` locked write),
  commit re-checks the grid lock (lock-is-absolute survives the unlocked
  window), analysis runs at `.utility`. Pattern to keep: any Library call
  that decodes or scans audio must take the lock only around its reads and
  writes, never around the DSP.
- **Prove RT-equivalence with byte-identical regression tests.** When you
  refactor the render path (e.g. `render` → `render_routed`), pin it with a test
  that asserts the old callers are byte-for-byte unchanged, and run the whole
  thing under `assert_no_alloc` + `make rt-audit`. A `routing[i] == None` deck
  must *not* advance its transport — mute via `set_gain(0.0)` instead.

## Timecode / control vinyl (validate on real hardware)

- **A synthetic carrier's position modulation must be shallow, or it lies
  about the rate.** The generator's unit-test depth (0.5: a 0 bit halves
  the data channel) made Dub's decoder read a steady unity carrier 0.4 %
  fast offline and the deck +0.7 % through the loop, wandering 0.2–1.7 %,
  and the waveform's zoom, which follows the pitch, breathed 0.9 % with it
  (2026-11-28). At 0.15 it reads 1.0000, −8 % and +8 % exactly and the
  position still decodes; `dub timecode-gen` defaults to that, pinned by
  `the_decoder_reads_the_default_modulation_at_its_true_rate`. Before
  blaming the decoder for a rate on generated input, decode the file
  offline at depth 0.

- **A deck's telemetry must not live only inside the decode loop.**
  `drive_timecode_inputs` `continue`d past a deck with no input before
  publishing anything, so the control mode a deck was switched to came back
  only when a needle was attached. Every deck in the DEV internal mixer has
  no input, and DUB FX (and THRU) there switched the engine and left the UI
  drawing a turntable — a bug you cannot see on the rig, where every deck
  has an input, and cannot miss on the couch. The mode code is published on
  the no-input path too now; `control_mode_is_published_for_a_deck_with_no_input`
  pins it. When a published value is *about the deck* rather than about the
  signal, publish it where the deck is, not where the signal is.
- **Lift detection took three SL3 iterations.** A single-threshold gate
  chatters on lift; confidence-only hysteresis reads a lift as a "lukewarm
  scratch transient" and burst-plays the track with the needle up. The working
  design is three layers: an **amplitude gate** (RMS kill when the carrier is
  dead), **two-edge confidence hysteresis** (engage 0.8 / disengage 0.5), and a
  **sticky-block window** for dust-tick immunity. Factor the policy into a pure
  `step_policy(DecodeOutput) → Intent` so each pathology gets its own test.
- **Carrier frequencies are silent-failure landmines.** An early M6 draft had
  Traktor MK2 at 2 kHz instead of 2500 Hz — vinyl would have played back at 80 %
  speed with no error. Validate every carrier on the actual pressing and pin a
  `..._plays_back_too_fast_by_25_percent`-style regression test. Same caution
  for channel polarity (the xwax "ch0 leads ch1 by 90° forward" convention).
- **Calibrate on every start.** A simpler, predictable mental model ("the app
  calibrates each launch, period") beats reusing a stale calibration that
  silently misbehaves — worth ~1.8 s on cold start.
- **In Timecode mode, never auto-play on load.** Calling `play()` there engages
  *user-initiated Panic-Play* (internal playback that ignores the timecode until
  paused) — the "load auto-starts internal play and the record does nothing"
  bug. Auto-play (drag-to-play / Space-load) is **Prep-mode only**.
- **Tune the decode chain in *time*, never in *blocks* — and decode at the
  design cadence regardless of the render quantum.** The Hampel window, smoother
  poles, and sticky window were tuned at 64-frame blocks; fed whole 512-frame
  CoreAudio quanta they ran 8× off the design point, and the errors were
  *directional*: the Hampel rejected genuine hand decelerations as spikes
  (replaying the stale fast push rate at every scratch turnaround) and slow
  draws under-converged — net **forward sticker drift, ~30 ms per back-and-forth
  scratch** (half a bar in 30 strokes, on stage). `TimecodeInput::drive` now
  slices every quantum into 64-frame sub-blocks, and the smoother/policy clocks
  take real `dt`. The whole pathology is pinned by an offline physics harness
  (`dub-engine/tests/scratch_drift.rs`: velocity-scaled carrier amplitude,
  zero-net-displacement stroke cycles, drift bounds per profile) — extend that
  harness first when touching the policy, smoother, or decoder gates.
- **Lag-1 phase-difference shrinks under *correlated* noise — measure the
  phase advance over a long lag instead.** The coherent `Σ s·conj(s_prev)`
  estimator is unbiased under white noise, but vinyl surface noise has lag-1
  autocorrelation ~0.8, and shrink/incoherence ≈ ρ/(1−ρ): coherence 0.999 still
  meant **−0.31 % pitch at a true 0** on a real rig (zero-crossing-counted the
  capture to prove the carrier sat at nominal — always check whether the bias
  is yours before "calibrating it away"; a measured zero-reference would have
  broken Traktor's calibrate-at-any-pitch contract). The long-lag estimator
  (16 samples for CV02, format-scaled for ambiguity) collapses ρ^L and reads
  +0.0x %; it engages inside |rate| < 1.2.
- **A threshold between two estimators is a fault waiting for the rig that
  sits on it — and the ellipse law does transfer to the long lag.** The
  long-lag path used to run uncorrected and only above a smoothed roundness
  of 0.99, on the belief that lag-1's `atan(tan/R)` correction did not carry
  over. It does, at the lag's angle: the carrier's image adds `|b|²·e^(−jLω)`
  to the sum, so `tan θ = R·tan(Lω)` and `atan2(im, R·re)` undoes it. Measured
  on Daniel's rig (2026-11-21, four 12-minute captures, truth counted off the
  carrier's unwrapped phase): Serato vinyl inside the gate read up to 0.15 %
  off toward ±8 %, differently on each deck; Traktor MK1 vinyl sat *on* the
  gate at some pitches, flapped to lag-1 (which reads ~1.8 % low on that
  pressing) and showed a steady platter 1.2 % low and jumping by 3 %. With
  the correction on the long lag and no gate: Serato within 0.06 %, Traktor
  within 0.13 %. Two things that did **not** help, so don't retry them
  blind: a quarter-cycle lag (no ellipse sensitivity on paper, but +0.3 %
  on Traktor from the weaker noise decorrelation), and reading the ellipse
  off a lagged pseudo-covariance instead of the block covariance (same
  result).
- **The long-lag sum weighs everything in the band, so read the carrier
  alone.** Traktor MK1 stayed 0.1 % low at every pitch after the ellipse fix.
  A spectrum of the capture showed why: 1.1 % of the power in data sidebands
  under the carrier, 0.4 % above, 0.4 % at the second harmonic. Each adds to
  the sum at its own angle, and lopsided they pull it. Serato has 0.1 % there
  and read true. The fix is two band-pass sections (Q 2.5) on both channels
  ahead of the long-lag sum. Three things that looked optional and are not:
  the centre **follows the carrier** (left at nominal, a pitched carrier rides
  the slope and the far-side content returns); it follows the *unfiltered*
  reading, never its own output; and the filtered sum is read only once the
  carrier has sat on the centre for 10 ms — through a brake or a scratch the
  filter trails by several percent, and its first milliseconds are its own
  ring-in. The ellipse is measured on the same filtered signal. A flat band
  wide enough for ±8 % leaves 0.08 %. The Serato captures have about a second of
  phase stepping ±2.4 rad in 512-frame steps every 38 s (a recording
  fault, found 2026-11-22: CURRENT); the filter rings on that and the
  on-centre test drops back to the unfiltered sum, which rides it.
- **A Serato lock says nothing about which way the record turns.** Side B's
  code is side A's mirrored (the taps read the other way), so side A through
  crossed cables locks, at full confidence, as side B turning backward. The
  first cut of the cable correction trusted a backward lock and left the deck
  dead for six seconds, until it slipped. Traktor's mirror is neither of its
  sides, so there a backward lock is proof. Where in the carrier's turn the
  code's bit changes names the fault (Serato 0.8 of a quarter turn, Traktor
  3.6, on every take), but a one-side-reversed record and a truly backward one
  look alike by it.
- **A mean taken once at session start has to refuse what is not
  steady — and better, take none.** The zero anchor averaged 3.6 s after
  calibration, and the SL 3's input stream steps in phase for half a second,
  a second after it opens: one deck's zero sat 0.085 % off for the session.
  Refusing unsteady slices fixed that, and the anchor itself was the bug: the
  readout went by it, the track by the position code, so a deck 0.2 % fast at
  0 said 0.0 and ran away from the other. Removed 2026-12-27: the number is
  the speed.
- **A capture that is longer than the time it took is not ground truth.**
  The Serato take above ran 0.59 % long with zero overflows, and nothing
  said so for a day; one hold's error and the on-centre gate were chased
  on what was a recorder fault. `dub capture` compares the two and warns.
- **A pitch readout is checked against counted carrier cycles, not against
  itself.** Steadiness tests passed for months while the reading was wrong by
  a pitch-dependent amount. `testdata/timecode/` now has held-pitch fixtures
  with the true pitch in the test.
- **A cartridge is a velocity sensor — gate carrier presence on
  filter-compensated amplitude.** A slow draw is doubly quiet (low velocity ×
  input high-pass attenuation at its low carrier frequency); gating on the raw
  filtered RMS paused the deck through every slow backward draw (+700 ms/cycle
  of forward drift in the harness's slow-draw profile). The decoder divides the
  measured amplitude by |H(carrier_est)| — capped, and only when |rate| is
  meaningfully nonzero so silence and stopped platters never get boosted into
  "carrier present".
- **Never judge a self-calibration's adoption gate on the scale that adoption
  itself warps.** The ±8 stop anchors originally checked "is the rate near a
  canonical stop?" on the anchor-corrected scale; each slightly-off adoption
  (e.g. a steady beatmatch hold at +7 % inside a generous ±1.5 % band) shifted
  the window for the next one — an unbounded ratchet that walked a healthy
  deck's stops to +12/−14 displayed, and once the true stop fell outside the
  shifted window the session could never self-correct. The fixed point: judge
  the gate on a reference the adoption cannot move (here the zero-corrected
  scale, whose own anchor carries an independent ±0.4 % guard), keep the band
  tight, and reject dwells whose tracker slid (a ride) or whose head hadn't
  settled. Found because the replay harness on the deck-B capture did *not*
  reproduce the field report — the discrepancy between capture and rig is what
  pointed at usage-dependent state (anchor learning), not decode.
- **The displayed rate MUST equal the played rate.** Two tracks pitched to the
  same BPM ran at visibly different speeds because the deck-header BPM went
  through the ±8-canonical anchor *warp* (`AnchorMap::apply`, a piecewise-linear
  display map) while the audio used the zero-anchor only (`apply_playback`).
  Same input, two outputs — the header lied. Fix: the header reads the audible
  rate (xwax/Mixxx parity), and the entire ±8 anchor-warp subsystem was deleted
  (~176 LOC) — it was a display-only transform with no audio counterpart, so it
  could only ever diverge. A "stabilised" readout that isn't the thing you hear
  is a bug, not a feature.
- **Nothing a TC deck learns may learn from a THRU or DUB FX input.** Music
  decodes as a clean timecode lock often enough to teach whatever listens.
  It started the auto-calibration (2026-11-11: back on TC, SETTLING PITCH
  47 %), then, once that was gated, settled the pitch readout's wobble fit
  (2026-11-27: PITCH −100.76 % and Calibrating 80 % with a silent input,
  80 % being the fit's four fifths of the progress). Gate on the deck's
  mode, not on the decoder's lock: the decoder cannot tell a record from a
  control record. Hold rather than reset, so a THRU visit costs TC nothing.

- **A phasor decoder needs a second opinion on speed, and inertia on
  direction (first set, 2026-11-28).** Both failures read wrong at full
  confidence. A stylus in a fast back stroke delivers the channels 25°
  apart for 10–20 ms, and an overloaded input (a spin back past ~5.3× on
  the SL 3) delivers them in phase: the phasor's speed collapses, a
  long-lag estimate lands a whole turn out, and above ~5.9× the signal no
  longer says which way it turns at all. Each channel's own zero
  crossings stay right through both (xwax and Serato read speed from
  them). So: unwrap the fine estimate onto the turn the coarse one names;
  let the crossings overrule the phasor where they disagree; and through
  poor blocks let a fast platter keep the direction it had — but only
  where a carrier is present (a stopped record's noise reads ±20× at 0.1
  coherence, and holding *that* broke the juggle tests by 109 ms), and
  only for blocks that are poor (held regardless, one bad block turned a
  whole spin back round).
- **A set recording beats every synthetic stroke.** `dub capture` of the
  interface's inputs during a set, then `dub take-scan` / `take-cut` /
  `deck-replay`: 252 real cue and scratch bursts through the real engine
  in two minutes, before and after a change. None of the three decoder
  failures above had shown on a generated carrier or a ten-second rig
  take. Measure a moment only where the position code is held, and take
  whole-turn jumps out first (deck A skipped 190 times).
- **A heal that is inaudible while a tune plays is too slow while a hand
  scratches.** 1 % could not keep up with ~6 ms a turnaround, and the
  error sat there at the drop. Under the hand the cap is a share of the
  record's own motion (so a held record never creeps). Before speeding a
  heal up, check what it heals *toward*: the position read a cycle low
  going backward, which 1 % never showed.
- **A readout filter that adapts while the DJ is pitching writes what it
  learned back onto the readout.** The LMS wobble tracker adapted through
  fader moves and showed ±0.15 % of wobble for seconds on a record
  sitting within 0.02 %. Measure the wobble a whole turn at a time and
  keep a turn only if its mean agrees with the last one: no feedback
  loop, nothing to un-learn. And re-measure a filter stack when the thing
  under it changes: this one was 1,000 lines guarding against a decoder
  that had been fixed.

- **A reconnected turntable is a needle drop, and the drift monitor has to be
  told** (2026-12-24). The record turns on while the interface is gone. Without
  `note_remap` even half a second of silence reads as position lost in a
  scratch, and the track slides after the record. Gaps over 3 s happen to hide
  it, so a test with one long gap passes without the fix.
- **An output UID that no longer resolves opens the Mac's own speakers**
  (2026-12-24). `open_output_audio_unit` falls back to the name, then to the
  default device. Anything that opens the DJ's interface passes the name too:
  then it is that interface or an error.

## BPM / beat grid

- **A tempo search is sure and slow; where the beats land is fast and
  fine. Show the second, anchored on the first (2026-11-29).** The live
  tracker's autocorrelation over a minute of onsets decides *which*
  tempo and should keep deciding it, but it answers a fader move with
  the minute's average (128 → 131 read 128.5 after 11 s). A beat
  follower's phase trail gives the same tempo from a slope: ±0.05 BPM
  over 12 s. Two things bit on the way: a follower's state is in the
  terms of the period it was given, so a moving period needs the trail
  re-expressed (shift back beside the beat, then tilt) or the beats jump;
  and a follower folded at a tempo 2 % off loses its beat, so fold at
  the tempo last heard — which feeds nothing back, because what is heard
  is where the beats landed, not what was given. Test onsets must carry
  sub-hop timing (energy shared between two hops): clicks on whole hops
  wobble ±5 ms a beat, which no record does.

- **Which octave a tempo is counted in is not in the audio — so don't guess
  it, take it from outside.** 70 or 140, 87 or 174: both repeat in the audio
  and no threshold separates them. For five months a tempo prior over 60–200
  BPM plus nine genre-specific rejection rules tried anyway, each rule fitted
  to the handful of songs that prompted it, and the 94-song corpus they were
  fitted on read 11 misses — "solved, bar a learned tracker". Scored on
  2026-11-19 against 1,758 grids the operator had locked in Traktor they got
  **62 %**, and most misses were not octaves at all: a reggae rule
  (`skank_doubletime_rejected`) ran on every song without a house tag, threw
  out the true 118–160 candidate whenever the half tempo scored a hair
  higher, the prior then threw out the half, and 128 read as 85.3. The same
  detector with **no rules and one octave per genre family** (`TempoOctave`;
  the DJ's tempo range for songs with no telling genre — what Traktor, Serato
  and rekordbox do) gets **96 %**. Two lessons beyond the fix: a rule added
  for one genre must be scoped to it, and a corpus the rules were tuned on
  cannot grade them — eight of its "expected" tempos were the old detector's
  own four-thirds mistakes. Grade tempo work with
  `tests/traktor_grid_corpus.rs` (the operator's Traktor lock = right; no
  lock = the song drifts; the marker says nothing about the 1).
- **The windowed-energy picker stays.** The `2P > P` overshoot is a
  `Σ 1/(N−kP)` artifact; no fixed tie-tolerance is robust across 2–60 s ODF
  lengths, which is why candidates are scored by window sums, not peak
  heights.
- **Honesty contract.** The estimator returns `confidence = 0` for silence or a
  single click and `Err(TooShort)` for sub-2-beat input — callers must be able
  to tell "no detection" from "unanalyzable." Never fabricate a tempo.
- **Watch the CD rate.** 128 BPM @ 44.1 kHz reported half-tempo until the
  fractional-step autocorrelation search landed; beat periods are almost never
  integer multiples of the ODF interval. 44.1 kHz tracks on a 48 kHz engine are
  the fixture that catches sample-rate-dependent bugs (same-SR fixtures hide
  them — see waveform drift below).
- **The library's active grid is the single source of truth.** On load the
  engine *adopts* `track_beatgrids(is_active=1)` via the `LibraryBeatGrid`
  param instead of re-running `analyze_beat_grid`. This killed ±0.02 BPM
  cross-deck drift and a ~100–400 ms per-load analysis cost. Two readers
  computing "the same" grid independently will drift.
- **Snap the grid to the feature the user SEES, not the spectral-flux ODF.**
  DJs set grids by eye against the rendered waveform: the kick is the burst
  whose amplitude shoots up, and the "1" belongs on that rising edge. So the
  grid snap (`kick_leading_edge_secs` / `broadband_amp_envelope`) targets the
  **broadband-amplitude leading edge** — exactly what's drawn — not the
  onset-detector peak (mid-attack, jitters ±17–44 ms between sub-peaks) nor the
  amplitude *peak* (the old forward-only shift sat tens of ms late on slow
  sub-bass kicks). Validated: a crisp kick locks within ~2 ms of the hand-set
  grid, invariant to where in the bar you tap. Soft/ramping kicks with no clean
  edge fall back to verbatim (the user's eye wins). Used by all three paths:
  auto (`shift_grid_to_kick_edge`), set-the-1, and 3+ tap.
- **A tap on a playing deck says which beat, not where.** A hand tapping
  along lands tens of milliseconds from the beat. Until 2026-11-19 a playing
  tap took the stopped-deck path: latch onto the loudest rise within 60 ms and
  hang the whole grid on that one hit, or on the raw tap when no hit was
  clean — and in the tap log every retried session ended more than 20 ms from
  the attempt before. Now the tap picks the beat (and the 1) and the whole
  song places the lines (`fit_grid_at_playing_tap`): same lines wherever and
  however roughly you tap. The stopped deck keeps the exact spot, because
  there the DJ parked the playhead on what they see.
- **Taps are a hint, never the measurement — and they are in the track's
  time, not the clock's.** A DJ tapping along is tens of ms out per tap and
  several percent out on the tempo (the operator: 118–121 on a 129 song).
  Tap tempo therefore asks the song: its own tempo within ±12 % of the
  tapped one, its lines in the phase the taps point at
  (`analyze_beat_grid_from_taps`). The ±3 % fit it replaced could only
  confirm a tap that was already right. And the tempo comes from the taps'
  **playhead positions**: one of the track's beats passes per tap whatever
  the pitch. For five months it came from the wall-clock tap rate, on the
  strength of a test that had the DJ tapping the track's native tempo while
  hearing it 8 % slow — a model of something nobody does. The wall-clock
  rate is the sounding tempo and belongs in the preview only.
- **Where the beat is, as against the off-beat, is not in any whole-song
  statistic we could find.** Tried on 1,487 locked Traktor grids
  (2026-11-19): kick-band onsets, onsets in several bands at once, visual
  kick edges, kick/snare alternation between consecutive lines. None
  separates grids on the beat from grids half a beat out — off-beat bass
  is as low, as wide and as regular as a kick. What does: **where the song
  starts.** In four of five half-out grids the song's first sound fell
  half a beat from the lines — which is how Traktor anchors its grid.
  `move_off_the_off_beat` moves a grid half a beat when the first sound
  says so *and* the off-beat is the louder; either alone breaks more than
  it fixes.
- **A tap means the hit it is BY — nearest, not strongest — and "hit" is
  what jumps out of the waveform, not what the onset function counts.**
  The first playing-deck tap took the strongest run of onsets within a
  third of a beat. On *Hey Ya* the operator's taps, 20 ms ahead of the
  hit, sent the grid 215 ms away to a guitar strum (more onsets than the
  beat); with "nearest run of onsets" it went to a hi-hat a sixteenth
  early. Onsets count everything that starts. The run a DJ taps to is
  where the **level jumps** beat after beat (`hit_by_the_tap`), weighed
  against its distance from the tap in milliseconds
  (`run_by_the_tap`: an 80 ms bell, 30 ms late because taps read early).
  Replayed from his log in `tests/hey_ya_playing_tap.rs`.
- **A line on each hit is not the tempo.** The followed chain lets a beat
  sit up to a tenth of a beat early or late for almost nothing, which is
  right for drawing lines on what a drummer played and useless for reading
  how fast he is going: over four bars it read a drum machine as moving
  1–2 %. Before reading meaning into a statistic, read it on a group where
  the answer is known — here, tracks locked in Traktor at Dub's own tempo,
  which read the same "spread" as the unlocked ones.
- **A tracker that can prefer the off-beat will go there.** With one tooth
  a beat, the pulse slid half a beat through breakdowns wherever the
  off-beat was louder afterwards — about 2.2 % of tempo, on house tracks.
  A tooth every half beat makes the two score alike; decide which is the
  beat once, outside the search.
- **The stretcher makes the tracker's test data.** Bend a steady record by
  a known tempo curve and the truth for every beat is the curve itself.
- **The drift warning is a measurement with scatter; set its limit against
  grids known to be good, and read the drift with a median.** The ⚠ fired
  at 3 ms/min on a least-squares slope through "the strongest onset by
  each line". On *Hey Ya* that read 5.6 for a grid Daniel called perfect
  (real drift ≈ 4: the Serato tempo is rounded to two decimals). On 1,767
  grids he locked in Traktor it marked **28 %**. Raising the limit alone
  does not rescue it — the slope is dragged by strums and hats that come
  and go with the arrangement, so it both invents drift and under-reads
  real drift. The median over pairs of hits ≥ 20 s apart
  (`drift_ms_per_min`) with a limit of 8 (`GridQuality::drifts`) marks
  7.0 % of the locked grids and catches 92.3 % of a 12 ms/min drift. Two
  in three of the locked grids still marked drift by the waveform too:
  they are real, and he mixed on them. Dub marks 4.7 % of its own grids:
  with least squares it marked only tempos it had rounded to a whole
  number, because the fit that sets a tempo minimises that slope; the
  median is not what the fit minimises, so it can disagree with it.
  Since 2026-12-31 the reading is **used instead of shown**: the tempo moves
  by it (`without_the_drift`), 58 of 74 marked grids came nearer to Traktor's,
  10 went further off, and the ⚠ is gone.
- **When the app can name the error and its size, let it make the
  correction.** The drift ⚠ said "slightly off, re-analyse" for six weeks, and
  re-analysing gave the same grid. Correct only what was read, though: laying
  the lines anew by the mean of the hits at the same time put a one-drop 70 ms
  off its skank; the tempo turns about the middle of the song and the lines stay.
- **A record's tempo is never a whole number.** Songs made at 93, 98 and 113
  came off Daniel's turntable at 93.012, 98.015 and 113.007. Rounding is for
  files, and hits that scatter by 28 ms hide the difference from an RMS test.
- **"Set the 1" RE-ANCHORS the whole grid, it does not rotate `bar_phase`.**
  A 1–2 tap on the deck-header BPM re-phases every beat onto the tapped kick
  (`relatch_grid_at_downbeat_tap`), keeping BPM bit-exact. Pure rotation
  (`bar_phase_from_tap`, "nearest analysed beat") can only pick an existing beat
  up to ½ a beat away, so it can NEVER correct a sub-beat-off auto grid — and it
  silently regressed once when `set_bar_phase` was reverted to rotate-only while
  a test only exercised the dub-bpm fn, not the FFI. Stopped/prep taps land
  verbatim; playing taps already read the audible timeline — the playhead is paired with CoreAudio's output `mHostTime` (M11d.6), so there is no separate upstream latency correction (the measured-latency query was removed).
- **The "1" is the first measurable beat (dance music).** For ~95 % of dance
  music the downbeat is simply the first audible beat at the track start (every
  hand-set grid is `bar_phase 0`). `apply_downbeat_refinement` picks the first
  grid beat clearing 10 % of the track-max amplitude; the backbeat (snare/bass) refinement
  rule is only the FALLBACK for the 5 % (reggae roll-ups, vocal/talk intros).
  backbeat-as-primary moved the 1 a beat late on borderline tracks (Oppidan,
  conf 0.067). Use a PLAIN amplitude probe here, not the sharp
  `kick_leading_edge_secs` — the edge detector skips a soft opening hit and
  locks onto the first *loud* kick a beat later (wrong bar position).
- **Tap-tempo integer-snap trusts the human on poor-onset tracks.**
  `IntegerSnapPolicy::TAP` widens the tolerance to 0.25 BPM and accepts the
  nearest integer *unconditionally* when `kept_fraction < 0.6` — a sparse fit
  can't resolve sub-integer BPM and a ≤0.25 snap can't be an octave error, so
  the tapped integer wins (Apocalypse: 174.8/174.9/175.10 → 175.0 regardless of
  where you tap). `AUTO` stays strict so a clean fit at a genuine fractional
  tempo (Chase & Status 174.98) is preserved. Don't loosen AUTO.
- **A needle landing in a loud side is one huge onset; skip it.** On the rig
  the landing's spectral flux was 57 against a p99.9 of 9.5 for the music
  around it. The live THRU tracker normalises the autocorrelation by its
  zero lag, so that one value flattened confidence under the 0.20 a dim
  tempo needs for as long as it sat in the 60 s window: no BPM for 42 s
  after a record change (rig 8.7, 2026-11-27). A tap was blamed first; it
  only happened to come before. `LiveStreamConfig::settle_secs` (0.5 s)
  now drops the first half second after the needle lands. Synthetic beds
  (noise, multisines) did not reproduce it, and neither did a clean
  digital cut into the same record: the interface makes the landing one
  sharper step. `testdata/rip-baselines/thru-needle-drop-c.flac` is the
  real one, and `dub thru-tempo` replays any recording through the live
  listener.
- **Weigh a tempo rule on every candidate table, not on the record that
  prompted it.** Two rig misreads (a reggae intro at 98.5 for 131, a dnb
  side at 116.6) looked like one 3:2 problem. The reggae intro's onsets
  really pulse at 98.7: a triplet figure with no beat in it until the
  drums. The dnb's snares repeat every 0.512 s: two beats of a 173 tune
  heard 35 % fast, which is what a 33 played at 45 gives, or an odd
  three-beat pattern at 175. No onset rule fixes either. Exporting every locked Traktor song's
  table (`DUB_BPM_CANDIDATES_OUT`) and simulating rules on it found what
  does generalise: in a near-tie inside the three-two family, the beat
  whose quarters, halves, doubles and bars repeat most wins. Read the way
  a THRU deck reads (no genre), three-two readings fell 54 → 21 of 1,747
  and 70 → 34 on songs' first 20 s. Features that include the third
  harmonic made it worse: it is exactly what makes the rival score.
- **What a load can show now must not wait for what it finds out later.** The
  library's grid takes microseconds to lay and came one to two seconds after the
  waveform: `followed_grid(&grid, &track, full_samples.get(), …)` waited for the
  whole decode to fill an argument, wanted or not, and the grid was installed
  only after the answer. Install what is known, then refine it, and only over
  what you put there yourself (`LoadDesk::lay`): the DJ may have been faster.
- **A streaming track's length is a guess until it is decoded.** An MP3 without a
  Xing header has none, and symphonia works it out from the first frames: 206 of
  913 songs were off, by a frame or by twenty seconds. Do not turn away a cached
  result, or end a grid, by `Track::frames()` before `is_fully_decoded()`. Nor is a
  Xing header proof: 57 songs had one from before the file grew. Its size field
  tells (right to 5 kB, or 11 to 890 kB out).

## Waveform rendering (Metal)

- **Sample-rate mismatch is the recurring footgun.** Peak chunks are cadenced
  in **track** frames; the renderer once indexed them in **engine** frames with
  an integer-rounded `samplesPerPeakChunk` → 0.49 %/chunk drift compounding to
  ~1.17 s of visual lag over 240 s. Invisible on same-SR test fixtures. Keep the
  conversion exact and test cross-SR. (See also the M5.2 HAL sample-rate-match
  invariant in `ARCHITECTURE.md`.)
  **It came back through the colours (found 2026-12-27).** The shape was fixed
  that time and the colour lookup beside it kept the rounding, with a comment
  saying the error stays imperceptible: a 44.1 kHz song on a 48 kHz interface
  (an SL 3, so nearly every song) read its colours 0.54 % too far along, 1.3 s
  late after four minutes, and since brightness is read there too, music after
  a stop was painted black. Every colour tuned by eye until then was judged on
  it. Two streams off one signal are related by a *ratio of chunks* (8), never
  by way of a sample rate; and when one consumer of a wrong unit is fixed, look
  for the others.
- **Colour thresholds need the programme level taken out first.** Fixed offsets
  on log-loudness bands turned a record mastered 12 dB lower grey on 40 % of
  its strip. `dub_peaks::colour_gain` measures the level, the shader adds it in
  the log domain. Same for a quiet passage inside a song: lift the bands alike
  until the strongest clears its threshold, and never let anything that sounds
  fall under a floor brightness. Daniel: "quiet sections didn't show".
- **Place a column by the middle of its audio, on one scale.** Two regions, each
  spread over its own whole number of columns, put music to come 3 ms early
  against its own grid lines and made it hop at the play line. `StripAxis` is
  the one mapping now, for the waveform and everything drawn over it.
- **Render off the main thread.** `MTKView` hops every `draw(_:)` back to the
  main runloop, so any SwiftUI body re-eval or library FFI stalls the next
  vsync ("tap a folder, the waveform jumps"). The fix: a `CAMetalLayer`-backed
  `NSView` + a dedicated per-deck `CVDisplayLink` render thread, appearance
  state behind an `OSAllocatedUnfairLock` snapshot, and a lock-free playhead
  read (`position_snapshot` atomics, no `Mutex<EngineState>`). Grid + envelope
  must share one playhead source or they wobble apart;
  `WAVEFORM-JITTER-CAPTURE.md` has the `os_signpost` runbook (`make trace-grid`).
- **"Venetian blind" stripes = no MSAA + sub-pixel quads + per-chunk min/max
  jitter.** Smooth with a `[1,2,1]/4` temporal kernel in the vertex stage — but
  keep the honest `clipping`/`silence` flags reading the *raw* centre chunk, so
  smoothing never touches the depth-of-information surface.
- **Don't chase richness with a post-processing ladder.** M10.8 deleted an
  entire stack (HDR target, separable bloom, ACES tonemap, a runtime
  `WaveformTuning` knob panel, onset-brightness, kick-tint, …) that was paying
  for problems it created and collapsing dense music into yellow soup. A single
  Serato-parity pass with calibrated band biases won. If the operator needs a
  knob to make the waveform readable, the default is wrong.
- **`NSHostingController.sizingOptions` defaults pin SwiftUI's intrinsic size**
  onto AppKit Auto Layout — the cause of the full-screen "black frame around a
  1440×900 island." Set `sizingOptions = []` and drop `preferredContentSize`.
- **A windowed renderer must never call an "extend-to-end" FFI.** The scrolling
  waveform ingests a bounded playhead-centred window per frame, but
  `peaks_extend(start)` returned `[start, peaks_len)` — the *whole tail*. On a
  90-minute mix that's ~3.7 M chunks (~44 MB) allocated + serialised + marshalled
  *every frame* near the start (the dedupe gate passes each frame during
  playback), shrinking to nothing near the end → "jittery at the start, smooth at
  the end." The computed `count` budget existed but was silently dropped on the
  copy, and the single-wrap ring memcpy *overran* once the tail exceeded
  `chunkCapacity` (~25 min). Fix: thread `max_chunks` through `peaks_extend` /
  `band_peaks_extend` (`0` = to-end for the one-shot overview strip; the renderer
  passes its budget). Lesson: if a symptom scales with *remaining* track length,
  suspect per-frame work proportional to "to the end," not the grid math.

## Key detection

- **Score it against keys a DJ trusts, on songs it has not learnt from.** The
  first detector passed all its tests, on chords made of sines, and named
  Traktor's key for 17 % of a real library: energy weighting made a track
  whatever its loudest kick was tuned to, and a third of all songs came out
  D minor (2026-12-26). A bassline and a kick under the test chords would have
  shown it.
- **A prior is worth what the evidence is.** Five in six of the songs are in
  minor, so the learnt tables lean to minor; added once whatever the song, the
  lean decided every sparse one. It counts per register that has notes.
- **Evenness of the twelve notes does not tell noise from a song**: noise 0.11
  to 0.19, songs from 0.13. Confidence does what can be done.

## DSP / FX (dub siren, echo-out, vintage chips)

- **Macros resolve to coefficients OFF the audio thread — never in
  `apply_command`.** A "super-knob" (siren DUB macro, BASS BIN, spring
  damping, PT2399 filter) that maps one value to many filter coefficients tempts
  a `powf` / `sin` / `exp` in the setter — but `apply_command` runs on the audio
  thread, so a transcendental there is a hard RT violation. The pattern: bake a
  **LUT indexed by the knob** at `new()` (e.g. `macro_g: [f32; 65]`,
  `filter_lut`, `macro_damp`) and have the RT-side `set_macro(m)` do a table
  lookup + lerp. ms→samples is a plain multiply; keep it that way. Enforced by
  the `*_render_is_alloc_free` tests under `assert_no_alloc`.
- **The dub siren is an INSTRUMENT, not a rack effect — render it LAST.** It's a
  self-contained box (voice + its *own* PT2399 echo + volume) summed onto the
  bus *after* the deck echo-out and the FX rack, so it survives regardless of
  their state (echo-out mutes the deck dry to 100 % wet; a siren rendered before
  it would get swallowed). It's purely **additive** (`out[..] += s`), unlike
  `EchoOut` which rewrites in place — pinned by an "additive contract" test that
  pre-fills the buffer and asserts the original survives. This render-order flip
  was the one behavioural gotcha when wiring it.
- **Chip pitch and timing are coupled — model the clock, not the knob.** The GS1
  (`Hk628`) `set_speed` scales pitch *and* step duration together, chip-clock
  style: slower = lower + longer. When the DUB macro rises it therefore *deepens*
  the siren (pitch couples **down**), which is what fixed the "macros too
  high-pitched" dogfood note — don't decouple them back into an independent
  "rate" knob.
- **A square reads far louder than a sine at equal amplitude** (RMS, not peak).
  Level-match by ear / integrated LUFS per waveform, not by peak — the Benidub
  "Square" preset needed its volume dropped to ~0.22 to sit with the sine tones,
  and every siren/FX output is trimmed to the −14 LUFS track target
  (`hk628::OUTPUT_GAIN`).
- **Cut the bank at the product layer, not in the chip tables.** When the
  siren went from nineteen sounds on three switchable units to five shots,
  the temptation was to delete programs from `hk628.rs` / `siren.rs` /
  `sn76477.rs`. Those tables are the chip recreations (the HK623 twin indexes
  into the HK628's by position), so the cut lives in `dub-engine`'s
  `SIREN_BANK` — five entries that each name a chip and an index — and the
  UI never sees a unit. Swapping a shot is a one-line bank edit; the DSP
  tests and `dump_wavs` keep covering every program.
- **Ask which box before modelling one.** The first siren was three careful
  chip recreations of the wrong instrument: the Rigsmith GS1 is a lickshot
  box, and the siren a dub DJ means is the held analogue one (NJD SE-1,
  Benidub, NS1). Reading the makers' pages settled in minutes what tuning
  the chips never could, and a bench page with both side by side got the
  decision in one listen (2026-12-22). The same pages showed the DS01E's
  echo is an FV-1 DSP; our comments had said PT2399.
- **A sweep belongs in octaves.** The old Sine swept ±280 Hz whatever its
  base, so the DUB knob, which lowers the base, sent the bottom of the sweep
  to 45 Hz. In octaves the shape survives any pitch.
- **"Sounds of metal" is a measurable thing.** Average the spectra of a couple
  of dozen noise hits through a reverb: noise smooths out, a ring stays put.
  An ideal room is uneven by about 5 dB (peaks to 11); the first spring tank
  read 12.5 and 29. Its five all-passes of 5 to 13 ms were a resonant box,
  not a spring. A real one needs around a hundred short all-passes *inside*
  the loop and a loop that wanders (Välimäki, Parker, Abel 2010). Vary the
  noise properly between hits: with overlapping noise the measure itself
  invents 4 dB (2026-12-23).
- **A decaying filter with nothing going in runs into denormals.** Two thirds
  of the new spring's cost was its input filter chewing on silence; a tickle
  of 1e-20 at the input took it from 2 % of a core to 0.6 %.
- **A held key needs three ways to end**: its key-up, matched by the
  physical key and handled before every other guard; the app losing the
  keyboard (the key-up goes to someone else); and the control leaving the
  screen under the finger. And one voice needs an owner — the last press
  has it, and an older key's release is not its to act on.
- **On the DUB FX deck the instruments render BEFORE the boxes.** The
  siren-last rule above is for a music deck, where the siren must survive the
  chain on the music. A deck on DUB FX *is* the chain, and the siren going
  into the tape is the point of it.
  `the_siren_goes_into_the_echo_and_stays_heard` holds it.
- **A held loop is copied, not re-recorded.** HOLD as "feedback just under one"
  still filters and squeezes every pass: after ten seconds of a record swap the
  held beat was a dull hum. `RoundTrip` copies whole samples from the head to
  the tape while it holds, and works out the tone filter's peak so the loop's
  edge of running away is one place on the knob, not a different one per tempo.
- **The mute of a record swap ends with the old record, not with the swap.** The
  first build kept the channel silent until the second press, so the DJ could
  not cue the next record in the headphones (Daniel, 2026-12-25); and the
  springs went on hearing the channel after its mute, needle and all. What the
  room hears and what the boxes are fed are two gates. The old record is off
  when its level has been 36 dB under the tune for a second: measured on the
  three rip baselines, breakdowns included.
- **Constructors run on the window's thread.** The engine is built while the app
  opens. A box that measured its own filter there (2.6 million sines, twice)
  held the first window up for 0.3 s and nothing but the app's stall log said
  so (2026-12-24). What a constructor needs has a formula or a table.
- **Every switch and every knob on the audio path glides; measure across the
  join.** The rack's IN/OUT, the Space Echo's selector and nine knobs were
  all taken in one sample, and every one clicked or zippered by measure
  (2026-11-28; the check lives on in `dub-engine/tests/dub_rig.rs`): a switch
  fades over 5 ms
  and a knob glides (`dub-dsp/src/glide.rs`), with setters snapping until
  audio has run so the unit tests' first samples stay exact. A unit coming
  back in from out starts clean (reset): frozen, the Space Echo replayed
  its tape and the spring kept a KICK pressed while it was out. The first
  version of the click test measured the window *after* each switch and
  found nothing: a step lives between the last sample before and the first
  after, so the window must hold both (`run_across`).
- **Emulate the real unit's control surface, don't invent knobs.** Expert mode
  mirrors the physical box (DS01E = MODE / PITCH / RATE / TRIGGER + PT2399
  TIME / FEEDBACK / ECHO VOLUME / FILTER / ECHO CUT). Confirm the real layout
  from the manufacturer's manual before shipping the UI — the in-app controls
  are a contract with the muscle memory of someone who owns the hardware.

## FFI / UniFFI (Rust ↔ Swift)

- **Proc-macros, not UDL** — the Rust signature *is* the exposed surface, so
  there's no `.udl` to drift out of sync.
- **A new Swift file that references an FFI type needs `import DubCore`.** The
  siren build broke with "cannot find type 'SirenUnit' in scope" because
  `PerformancePadsView.swift` imported only AppKit / SwiftUI. Generated enums /
  records live in the `DubCore` module — import it in every file that names one.
- **Regenerate bindings whenever the FFI surface changes.** A new file under
  `apple/Dub/` needs `xcodegen generate` (the `project.pbxproj` only
  regenerates when `project.yml` changes). A changed `lib.rs` needs the
  xcframework rebuilt (`make app` triggers it when Rust sources are newer);
  stale generated bindings misalign record fields and decode garbage/nil.
- **The FFI is audio-thread-non-affecting by construction** — every method
  reads `PeakBuffer` atomics or runs once at attach. Swift never reaches into
  the IO proc. Keep it that way.
- **Never hold `DubEngine.state` across a device open.** Opening the SL 3
  takes seconds; the start functions used to hold the state lock for all
  of it, so every screen getter (`sampleRate`, `peaksLen`, `thruTempo` …)
  waited on it from the main thread — the engine-start freeze, three stall
  dumps in one rig run (2026-11-27). Moving the *call* to `deviceQueue` did
  not help, because the getters still queued behind the lock. Opens now run
  under `start_gate` only (`DubEngine::install_session`) and the state lock
  is taken just to install the running session; `stop_thru` takes the gate
  first, so a stop that overtakes a start stops what it opened. Lock
  order: gate, then state. And open a device from Swift through
  `startOnDeviceQueue`, never on the main thread — the rip's REC did, for
  232 ms in `AudioDeviceStart`.

## USB controllers

- **`IOUSBHost` does not keep a request's buffer alive.** `enqueueIORequest`
  takes an `NSMutableData` and lets macOS write into it later; one made for a
  single request is freed first, and the write lands in somebody else's memory.
  The crash then shows up anywhere (here in an array being released), and only
  in every other run. Buffers belong to the link, not to the request. Found by
  running the real X1 with lights changing on every report (2026-12-26): no
  made-up report could have shown it.

## Library / SwiftUI

- **A text field taking focus can cost the whole window: password AutoFill
  walks it.** macOS's `NSAutoFillHeuristicController` asks every focused
  text field for its next key view; with no explicit loop AppKit computes
  one visually over the entire window, SwiftUI hosting view and all —
  ~150–200 ms in Dub's main window, on a third of clicks into a field
  (2026-11-28). It is AppKit's, so making a field AppKit instead of
  SwiftUI does not help. Dub registers `NSAutoFillHeuristicControllerEnabled
  = false` at launch (no login to fill). Read the stall dump to the
  bottom before blaming SwiftUI: the top frames were all SwiftUI graph
  work, the cause was ten frames down.

- **Anything that can stand in a deck's place reports `DeckColumnHeightKey`.**
  The Performance deck region is cut to the taller column's reported
  height; a pane that reports nothing is simply not counted. The DUB FX
  rack (561 pt) did not report, so beside a THRU deck A the region was cut
  to 392 pt; the `HStack` grew to the rack and, centred by default, put
  deck A 85 pt down with its foot cut off (rig, 2026-11-27). The deck row
  is top-aligned now, so an overflow cuts the tall pane's foot rather than
  moving its neighbour. Check a new pane with `fittingSize` in
  `PerformanceLayoutTests`: a snapshot forces its frame and looks fine.

- **Something that turns is not drawn at the angle the engine last said.** The
  engine publishes once a block, and Dub takes the interface's own block size,
  often 512 frames: 10.7 ms against a picture every 16.7. Seasick's discs drawn
  straight from it moved 0.64–1.28 of an even step (2026-12-25). `RigDisc` runs
  at the speed set and is only drawn *towards* the engine's angle: within 6 %.

- **A number that moves while a record plays must never be `@Published`.**
  `deckA` / `deckB` publish on any change, and a live pitch or input level
  changes on every poll — so every view observing the model (overview,
  library, column) rebuilt 30×/s and the window re-laid out each time: 30 %
  of the main thread, and a late pass costs the Metal strips a frame (they
  wait in `nextDrawable` for the compositor). Store only what a reader can
  see (`heldPitch`: 0.1 % steps) and draw the moving digits on a layer
  (`LayerReadout`). Same for per-frame drawing: a `Canvas` in a 60 Hz
  `TimelineView` re-renders its whole frame into a RenderBox surface every
  tick — the full-height phase meter alone had the main thread 57 % asleep
  in `wait_for_allocations`. Draw the still part once; move a layer.
  Measure with `sample` while *both* decks play — a probe that fires on
  loading measures the library, not the set.
- **A looping decoration is Core Animation's job, not a `TimelineView`'s.**
  A dash phase, an opacity, a rotation on a loop is one `CABasicAnimation`
  the render server runs with zero app work. The FX rack's four were 60 Hz
  `TimelineView`s costing a third of a core while units were in (1 003 ms
  of main thread per 3 s → 21 ms). Keep a static (`motion: false`) path for
  snapshots so the baselines still hold the look.
- **Build Release now and then.** It did not compile for weeks — an import
  inside `#if DEBUG` that only the release branch needed — and nothing
  noticed, because every build was Debug.
- **Deck state is not on the model's `objectWillChange` any more.** It lives
  on `DeckStore`s (`App/ModelStores.swift`). A view that reads `model.deckA`
  must observe the store, or it shows the deck as it was at its last
  unrelated rebuild — and SwiftUI skips a child whose inputs look unchanged,
  so being *inside* a rebuilt parent is not enough (the overview observes its
  own store). The library's on-deck markers had only ever refreshed by
  accident, riding every deck publish.
- **Region-level observation went stale on the rig (2026-09-26).** Wrapping
  the surface's deck regions in `DeckScope` passed its own test, yet on the
  rig the surface stopped updating: a DUB FX switch appeared seconds late,
  rack knobs did nothing visible, play/pause looked stuck — with the main
  thread idle, the audio thread healthy and the GPU at 16 %. The engine got
  every click; the screen was not told. `PerformanceView` now observes the
  three stores itself (the library and root still do not). Lesson: when "the
  UI is slow" comes with an idle main thread, suspect a view that is not
  observing what it shows, before suspecting cost.
  The cause, found the same day: `DeckScope` held a `content` closure
  that captured the parent view *as it was when the scope was built*. A
  deck change re-ran that closure with the parent's old values, and the
  parent's own `@State` (the rack bar's fold) never reached the scope —
  SwiftUI cannot compare a closure and treated the scope as unchanged.
  **Never observe through a wrapper view holding a content closure;**
  observe in the view whose body reads the state.

- **Be optimistic about reachability — don't cry wolf.** `isTrackReachable`
  flags a row only when a volume probe *positively* returned `false`. The
  reachability cache is populated one runloop tick *after* rows render, so a
  pessimistic "unknown → unreachable" default flashed the red ⚠ on every healthy
  track (M11d.8 fix). Genuinely unmounted volumes still flag.
- **Glyphs key off track id, not URL comparison.** Path normalisation is
  bug-prone and resolving every visible row's URL per render is slow. The
  loaded-deck badge and history use `loadedLibraryTrackId` / a published
  `selectedLibraryTrackId` companion to `browserSelection` (avoids an FFI
  round-trip per Space-press). Clear them on *every* load so they never lie.
- **Caches that multiple views want live on the model**, not in a `View`'s
  `@State` — one published source of truth (`volumeReachability` on
  `WaveformAppModel`). Recompute per list-refresh, never per-frame.
- **Column sort is a safe-listed enum.** `TrackSortKey::sql_column()` is the
  *only* place a column name reaches SQL — user input never does. Adding a
  column = one enum variant each side.
- **Never delete metadata when a file goes missing** (PRD §8.5.5). `relocate`
  inserts a fresh `track_files` row; the old one stays on record.
  `last_checked_at` is nullable on purpose so a never-scanned row sorts
  "due first" honestly instead of being back-stamped to a lie.
- **Match on fingerprint + duration, never filename-fallback.** Filename
  matching aliases two different mixes of `Track 01.mp3`. Predicate: Chromaprint
  similarity ≥ 0.98 **and** |Δduration| < 200 ms (same axis as M11b auto-merge).
- **Two sheets can't present at once.** Re-opening onboarding from Preferences
  dismisses Preferences, then presents onboarding on the next runloop tick.
- **A reused `NSTableView` cell is only reconfigured when the row set or
  `contentRevision` moves.** `LibraryTable.updateNSView` refills the rows
  on an id-list change or a `tracksContentRevision` bump — nothing else. So any
  state that changes how a cell *draws* without changing which rows exist has
  to bump that revision, or it lands on the header and nowhere else. The
  Camelot ↔ musical key toggle did exactly that: the header relabelled to
  `KEY (♪)` and every row underneath kept showing `7B` / `6A`, because
  `rowState(for:)` was producing the right value and nothing asked for it
  again. One line beside the other handlers
  (`.onChange(of: keyNotationMode) { _ in tracksContentRevision &+= 1 }`).
  The same trap waits for any future display-mode toggle — a duration format,
  a second rating style.
- **A unit test on a menu builder cannot see this class of bug.** It proves the
  item fires its closure, not that the closure's effect reaches the screen.
  `LibraryColumnMenuTests` was green through the whole notation bug. Launch the
  app and look.
- **A test-only replica of a production view goes stale silently.** The row
  snapshots hosted a SwiftUI `LibraryRowView` that composed the same cells as
  the real table — and kept passing while the real row drifted (it still
  carried `DubSpacing.lg` outer padding the `NSTableView` doesn't have, and
  could never cover the selection-fill-under-tint ordering, which is the
  detail most likely to break). Snapshot the production assembly —
  `LibraryTintedRowView` + `LibraryHostingCellView` — not a stand-in.

- **SwiftUI layout cost is about *layout passes*, not expensive views.**
  Performance idled at 42 % CPU with no track loaded — in Release as well as
  Debug. Removing any one block of the deck column (cue rows, loop, source
  switch, identity) each dropped it by roughly what that block contained,
  which is the signature of a layout being computed over and over rather than
  of one costly view. The cause: the column was `maxWidth: .infinity` beside a
  strip with `layoutPriority(1)` and a width cap, so every pass *searched* for
  the split. Pinning the width took 46 % → 19 %; resolving it once from a
  single `GeometryReader` over the deck row took it to 2.9 %, which is what
  Prep costs with the same cue rows in it. **Prep never showed the problem
  because its rack sits in a fixed-height bar of fixed-width columns — nothing
  to negotiate.** If a SwiftUI surface is inexplicably hot, look for flexible
  frames negotiating with priorities before you look at any view.
- **`ViewThatFits` builds every candidate.** Nesting two — a vertical scroll
  fallback around the column, a horizontal column-count ladder inside
  `CueRowBank` — meant four full builds of eight cue rows per layout pass, per
  deck, and inside a column whose width was itself being negotiated the
  measurement never settled. The main thread pinned a core with the app idle
  and `CueRowBank.grid` was the top frame in the sample. One is affordable;
  nesting them is not.
- **A `Timer.publish` stored as a `let` on a View is rebuilt on every render.**
  Four views had one. A stored property is re-created each time SwiftUI
  recreates the struct, so each render scheduled a fresh run-loop timer and
  re-subscribed `onReceive` — dozens a second, main thread, `.common` mode.
  `@State` creates it once per view lifetime.
- **The window lays out on every display cycle, and the cost scales with view
  count.** With the signal drawer open, neither the readout rate (5 Hz vs
  0.25 Hz), the background translucency, nor the trace rate (20 Hz vs 8 Hz)
  moved the number materially. The profile shows AppKit walking the NSView
  tree every cycle (`_findAnySubviewNeedingAutoLayoutEngine`) because the
  window flushes with the display link — whether or not anything changed.
  Shut, the same passes cost 1.8 %; open, the panel adds enough tree to make
  them 15 %. The lever for a hot surface is *how much view exists*, not how
  often it updates.
- **Profile before theorising.** The 42 % was blamed on stale processes, on
  timers, and on the Metal renderer in turn — each a plausible story, each
  wrong. A four-second `sample` named the frame immediately, and the
  block-by-block bisect (a launch argument per section) turned the rest into
  arithmetic. `-dubForceMode perf|prep` and `-signalOpen` exist so that
  measurement does not need a human to click anything.

- **`reloadData()` is not a refresh.** It takes every row view off the
  table and re-adds it, and with a SwiftUI host in each cell that is
  hundreds of hosts leaving and re-entering the window: half a second of
  main thread per click on a playlist, after data that took 30 ms to
  fetch. Cells configured by value can be refilled where they stand
  (`noteNumberOfRowsChanged` + `enumerateAvailableRowViews`). The timing
  log said the wait was not in the fetch; the watchdog's stack said where
  it was. Both were needed — "it feels slow" pointed at the database.
- **When the time is inside SwiftUI, a profile names nothing; leave
  parts out and subtract.** After the fix above a click still took 670 ms
  and the stacks all ended in `NSHostingView.layout` → AttributeGraph,
  with no frame of ours and no usable symbol. What found it was a bench
  the app runs on itself (`-dubLibraryBench 1`, `LibraryBench`): the same
  nine lists, once as it is and once with each part of the browser left
  out. The differences were additive to within a few ms and named three
  causes nobody had guessed in the right order — the *folded* filter bar
  (290 ms), the cells' hosts (170), the sidebar (90).
- **A view kept alive while hidden is still fed.** The filter bar's boxes
  were kept at zero height so that opening it was instant, and so every
  list that arrived rebuilt five invisible boxes. If a hidden view is
  kept for a fast return, give it nothing to do while it is hidden.
- **Rows built by a function of the parent view are all rebuilt when the
  parent's state moves.** `sidebarRow(…)` returning `some View` is not a
  view SwiftUI can skip: closures make it incomparable, so a hundred rows
  were diffed for a change to an unrelated `@State`. A row that is its
  own `Equatable` struct, used with `.equatable()`, is skipped — provided
  everything its closures capture is in the comparison, or a kept closure
  acts on the wrong row.
- **A SwiftUI host per table cell costs about a third of a millisecond
  per update, whatever it shows.** Switching off the hosts' size
  reporting (`sizingOptions = []`) moved the cost from the constraint
  pass to layout and made it larger. The fix is fewer hosts: text columns
  drawn by `NSTextField`, and a host left alone when it already shows the
  value (most rows have no stars, no colour, no badge). Not
  `usesSingleLineMode` on those labels — it sets 18 pt text 4 pt high.
- **The even grid's tempo is not the tempo a band keeps.** *Mary Jane*
  never moves — its pulse is a straight line at 93.0 BPM — but one tempo
  fitted to the whole record came out 92.5, the even grid walked half a
  beat off by the end, and the hit chain, held to that period, jumped
  half a beat from section to section. It looked like a band drifting.
  Anything that pulls a record "to its tempo" has to take the tempo from
  the band's own beats (the middle gap), or it slows a steady record.
- **`@AppStorage` saves at once and shows late: use `@Stored`.** In Dub's
  window a value changed through `@AppStorage` was written with the click,
  and the view was not built again until something else moved it: a fold of
  the sidebar showed nothing for over a second, four clicks in eight, with
  the main thread idle, and the next click landed on the row that had been
  there before (2026-12-26; the waveform's zoom had it on 2026-11-20 and was
  cured on its own). The list timings and the watchdog were both clean,
  because nothing was busy: a wait with nothing running is a missing
  redraw. What showed it was real clicks in front of the user's own
  library, and the time until the *pixels* changed. A copy in the
  background proves nothing, since SwiftUI does not redraw there.
- **`sorted(using: KeyPathComparator)` is slow.** 113 ms for 2,183
  titles against 15 for `localizedStandardCompare` on the same strings,
  same order. For the usual sort — one text column — take the keys out
  once and sort indices.
- **A change to one row must cost one row.** `applyAnalysisUpdate`
  patched its row and then called the same `recomputeSortedTracks()` a
  whole new listing uses — a sort of the view with string collation and an
  equality check of the result against the old array. Unnoticed on a
  short list; on 2,600 rows, with several results per load and a Debug
  build, four-second freezes. The watchdog's stack named it at once
  (`~/Library/Logs/Dub/stall-*.txt`): read that before guessing — the
  report was "beachballs while skipping through the track", and neither
  the seek nor the stretcher that had changed that day was in it.
- **An `NSComboBox` with no items still opens on its arrow — as nothing.**
  The empty list is invisible, and the next click anywhere in the window
  goes to closing it: PREP did nothing, and the run notes blamed the
  field's focus (rig, 2026-11-27). The tell was the field's text still
  selected after the "lost" click. `RipGenreComboBox` turns the arrow of
  an empty list into the start of an edit.
- **A search field searches what the DJ is looking at.** The collection-
  only search carried a comment that node-scoped search was "not wired
  here", and with most of a library living in other apps' nodes that
  read as search being broken.
- **A drawer over a pane is an `.overlay`, and its width hangs on
  something that stays.** The SIGNAL drawer (2026-11-26) was a sibling in
  the deck pane's `ZStack`, so an open panel taller than the pane
  stretched the deck row and pushed the other deck 32 pt down; an
  `.overlay` is offered the pane's size and cannot change it. And its
  fixed width sat on `Group { if showing { … } }.frame(width:)`: a
  `Group`'s modifiers go to its children, so with no child there was no
  width, and the shut offset threw the tab off the screen. Hang it on
  `Color.clear` and put the content in its overlay.

- **Try the first start, not only the next one.** An empty data folder
  (`DUB_DATA_DIR`) showed a 22 s hang that no start with a filled library has:
  only there is an import long enough to get in the way (2026-12-27). A library
  read on the main thread waits for whatever import is running, however small
  the read is.

## Vinyl rip (M26)

- **A committed side has no spill, and a re-split has no plan: guard on
  what is on disk.** After a commit the session folder holds `side.flac`
  and the imported FLACs, not `side.raw.wav`; re-split clears the plan
  and queues the old tracks in `replaced_uuids`. Recognition read only
  the spill (Identify failed on every re-split) and Discard's guard read
  only the plan (it would have deleted a rip the library still plays,
  2026-11-28). Read the side through `read_side`; leaving a re-split
  restores the manifest it opened from (`abandon_resplit`) and deletes
  nothing.

- **The record tap must be wired at Thru-attach time.** The `AudioInput`
  consumer is take-once and re-attaching a `ThruSource` displaces the one
  that's playing — so `start_thru_for_rip` requests the tap up front and
  `create_rip_session` claims it later. Don't try to bolt a tap onto a
  running Thru source.
- **flacenc 0.5.1 writes files symphonia rejects** unless you force
  `set_block_sizes(bs, bs)` after encoding: it shrinks StreamInfo
  `min_block_size` to the short final frame, which makes decoders classify
  the stream as variable-blocksize (libFLAC keeps min == max; the spec
  exempts the last frame). Worked around in `dub-encode`; re-check on any
  flacenc upgrade.
- **The device classifier deliberately hides the built-in mic** (and every
  non-DJ input). Anything that must record outside DJ gear needs the raw
  HAL list (`DubEngine::list_raw_input_devices`) — added for the
  DEBUG-only rip dogfood fallback; production pickers stay
  classifier-filtered. A mono mic records duplicated to both slots via a
  `[0, 0]` channel map (CoreAudio allows duplicate map entries).
- **Capture spills to disk, not RAM.** A crash 24 minutes into a one-take
  rip must not lose audio (the WAV survives for salvage), and a 25-min
  side would pin ~576 MB while the engine may hold a loaded deck. The
  envelope is fed from the *recorded* samples so chunk ↔ frame alignment
  is exact — the deck's live `PeakStream` starts at Thru attach and can't
  give that.
- **Cancel must refuse once anything imported.** The encoded FLACs live
  inside the session dir and the library references them by path;
  `remove_dir_all` on discard would orphan the imported tracks. Commit is
  idempotent — retry is the recovery path.

- **A WAV header is a promise the writer only keeps at `finalize()`.** `hound`
  writes the RIFF and `data` sizes when the writer is finalized, so a crash,
  force-quit or pulled cable leaves the audio on disk under a header claiming
  zero. Any reader that trusts it throws the side away. `dub-rip/salvage.rs`
  takes the *format* from the header and the *length* from the file, and that
  same rule caught a latent bug in the commit path, which had been trusting
  `hound`'s iterator and would have encoded silence from a recovered rip.
- **Library identity is (volume, relative path), so re-encoding to the same
  path reuses the track row.** The M26b re-split hit this: the "new" tracks came
  back with the *old* UUIDs, and the replacement step then deleted the tracks it
  had just imported. Segments now carry a split generation
  (`01 Track (v2).flac`). The same trap would have dragged the previous split's
  hot cues and play history onto audio with different boundaries.
- **When a commit replaces data, order the destruction last.** New segments
  import first; the earlier split's tracks leave the library only once the
  commit is complete. A failure part-way leaves the operator with the old split
  rather than with neither.
- **Detection thresholds get measured, not guessed.** Vinyl gates cannot be
  tuned from first principles — run-out noise on a played-out 45 sits above any
  fixed gate worth setting. `dub rip-tune` replays a recorded side through the
  *real* detector and the *real* silence gate, so one trip to the rig becomes a
  baseline every later change is measured against, per the standing rule about
  reproducing offline before the turntable.
- **One record is not a measurement.** Every M26b gate was fitted to a single
  reggae 12", and both of the next two sides broke it. A quiet-mastered soul
  sampler yielded 1 of its 9 gaps; a drum'n'bass 45 grew a phantom second track
  out of its run-out and never auto-stopped at all. Three sides that disagree
  pin a constant; one side only pins that side. The margin now sits at the
  centre of a plateau (20.4–22 dB) where all three come out exactly right, and
  each is a named regression test.
- **Never draw a threshold from how loud the record was cut.** The first cut
  capped the gap line at `music − 18 dB` as a safety net against splitting a dub
  breakdown. That cap binds whenever contrast is under ~38 dB — most records —
  so the net was silently the operative rule, and it tracked *mastering* rather
  than the pressing's noise: on a quiet side it put the line 5 dB under every
  gap on the record. The line is drawn from the noise floor; the breakdown case
  is handled by *refusing* a side whose floor sits too close to its music
  (`min_contrast_db`), which is the same idea stated honestly.
- **Peak is the statistic a click owns.** The run-out auto-stop judged quiet on
  block peak against a peak-hold reference, and a run-out groove is made of
  clicks: on a 45 it never fired across 93 s of locked groove. RMS fixed it.
  The gap detector had already learned this one level down (its cells are
  medians of chunk RMS) — the lesson didn't transfer until a second record
  forced it.
- **A lone tick will stretch any span bounded by "outermost sample above a
  line".** One pop 4 s into a run-out ended the run-out as far as a bare
  threshold could tell, and one knock on the lifted-needle tail stretched the
  needle-down span to the end of the capture and dropped the floor estimate
  12 dB into preamp hiss. Both spans are now bounded by *sustained* signal — a
  majority vote over ~1 s — and the same helper serves both.
- **The head and the tail of a side need opposite statistics.** A run-out is a
  sustained *level* drop, so the end of the side is found on a median of chunk
  RMS — peak is useless there, because a run-out groove is made of the clicks
  peak reports. A first track fades in *out of* the lead-in groove: measured on
  three sides its median sits at groove level for 5–10 s after the music is
  plainly audible, while its peaks jump 12–15 dB on the first note. Trimming the
  head with the tail's detector would have cut 9 s off a reggae side's opening.
  One detector cannot serve both ends.
- **The needle drop is the loudest thing in the lead-in**, so any centred vote
  looking for "sustained signal" picks it. It is separated by looking *forward*
  instead: a drop is one to three seconds of peaks that fall back to groove
  level, music that has started stays up. Forward also lands the onset *at* the
  first note rather than half a window after it, which is the difference between
  trimming the lead-in and trimming the tune.
- **A wrapper that reimplements its callee loses whatever the callee later
  gains.** `DubRipSession::auto_split` ran `detect_gaps` + `set_splits` itself
  rather than calling `RipSession::auto_split`, so when the latter became the
  only writer of the side trim, the trim shipped working from the CLI and dead
  in the app — and every test passed, because they all counted boundaries and
  none looked past the last one. Delegate, or assert on what delegation was for.
- **Markers split; they do not bound the ends.** Auto-stop always overshoots
  (it has to wait out its timer: 38–101 s past the music on real sides), so
  before M26b's follow-up the entire overshoot rode along on the last track with
  no way to trim it. The detector now ends the side at the last music and
  discards the rest. That is safe *only* because `side.flac` archives the whole
  capture and re-split can reach back past the trim — a trim without a lossless
  archive behind it would be data loss.

### Recognition: name the track, don't gate on the album (M26c)

- **A rip is often one song, not a side.** The first design made a
  side-level *release vote* the gate: each segment's candidate recordings
  were asked which releases contained them, and only tracks on the
  winning release got named. The constraint is real — a side is one
  release in one order — but as a **precondition** it was wrong. Measured
  against a real Philadelphia International sampler it named 2 of 10
  while AcoustID had confidently identified 6, because MusicBrainz models
  each compilation appearance as its own recording entity, so the votes
  never converge. Naming now comes straight off the AcoustID match
  (title + artist arrive with it), the release is opt-in enrichment, and
  a regression test pins the compilation case so it cannot be re-gated.
- **Naming needs no MusicBrainz at all**, which is the other half of the
  win: 10 requests instead of 25, no one-request-a-second throttle, and
  no exposure to MusicBrainz's 503s on the path that matters.
- **Stub tests cannot find integration bugs, and two hid here.** A bad
  AcoustID key arrives as **HTTP 400** with the explanation in the body,
  not as the 200-with-`status:"error"` the code assumed, so the friendly
  "invalid API key" path was dead and the operator saw a raw
  `http 400: {…}`. And MusicBrainz's 503 killed a 10-track side *after*
  all ten AcoustID lookups were spent. Both were invisible to a stub
  answering 200 and obvious within one real request. `StubHttp::failing`
  now exists so a status and its body travel together in tests.
- **The tie-break has a limit worth knowing.** AcoustID scores the audio,
  not the sleeve, so pressings of one recording tie exactly. A consensus
  on the side's artist separates them only when the *artist credits*
  differ; a Japanese "TSOP" still credited to MFSB ties all the way down.
  The review panel is where a human corrects that.
- **BPM and key were already computed and going nowhere.** `commit.rs`
  has pre-analysed every segment since M26a, but the results landed only
  in the SQLite catalog — `dub-encode` wrote no `BPM` and no
  `INITIALKEY`, so a FLAC dragged into Serato or Traktor arrived with
  neither. Analysis cannot move before the encode (it needs the imported
  track's id), so commit writes tags, imports, analyses, then writes tags
  a second time; `write_tags` already had replace semantics, so the
  second pass costs one metadata rewrite and no audio.

## Looping / key lock (M13)

- **A "still owed" note in the spec is a claim about the code, and it rots.**
  Timecode-correct looping was listed as an open v1 ship gate in four documents
  while the engine had implemented *and* acceptance-tested it — the arbitration
  landed inside an unrelated squashed commit and nobody went back to the docs.
  Two hours of the milestone went into re-deriving what was already there.
  Before building against a status line, grep for the thing it says is missing.
- **Verify a bug report by measuring, not by reading.** The obvious reading of
  the loop seam said the reverse wrap had no crossfade and would click. It does
  not: the crossfade window sits exactly where a backwards wrap lands and the
  blend is symmetric in time, so the seam is continuous in both directions —
  which a ramp probe showed immediately (both directions read identically). The
  fix would have been real code solving nothing.
- **A lit button is not an engaged effect — and a mode the engine refuses must
  say so.** Key lock shipped at M14 for internal playback only: the engine
  declined to engage whenever the timecode advance drove the deck, which is
  every deck on a turntable. The pill lit, the engine state sat at bypass, and
  the voices rode the fader — found on the rig, months later. Any condition in
  an engage decision that excludes a whole source (timecode, thru) is a
  product decision; put it in the PRD next to the feature, not only in a
  `&&`. And a drift test must fail without the fix: the first one here passed
  with the correction deleted, because a symmetric wobble averages out and the
  tolerance sat just above the drift. Bias the input the way the rig does.

- **A stretcher's search reach is a pitch floor.** WSOLA with a ±10 ms
  search can jump at most 20 ms, one turn of a 50 Hz wave. Below that it
  finds no place to jump to, slides its window a little every hop, and the
  note comes out at the platter's pitch: 41 Hz, a bass guitar's low E, sat
  133 cents sharp at +8 % while the rest of the tune held. A dip-and-wobble
  test saw nothing (the note was steady, only wrong), and M14's sub-bass
  signal was 55 Hz, just above the floor. Test the lowest note the music
  has, and measure its pitch, not only its level.
- **"Latency" a stretcher reports gets thrown away at engage.** WSOLA
  reported its window as latency though its first frame out is its first
  frame in; the deck discarded that much at every engage and a locked deck
  played ~10 ms ahead of its playhead, waveform and phase meter for two
  months. Record needed *ahead* is not delay. Pin it with a click through
  the deck, locked against unlocked.
- **Pitching a record and pitching it back is two filters.** Key lock ran
  the deck's straight-line interpolation at the platter's rate and then the
  stretcher's at the inverse: −5 dB at 12–16 kHz. Ask the stretcher for a
  length and feed it the record at its own speed; at a matching sample rate
  that is no interpolation at all.
- **A control in front of a buffer acts late, and the lateness stays.** Key
  lock held the pitch by the speed it *fed* the stretcher, which holds a
  sixth of a second of record. Every start left the sound up to 48 ms behind
  the playhead for good, because what was queued had been counted at a speed
  it was no longer played at. Put the control behind the buffer, and when a
  rate changes, settle what is still in the buffer at the difference. Steady
  play and slow fader rides never showed it: test a start from nought.
- **A straight line between samples is a filter, and not a small one.** It
  looked harmless because it is exact at 48 kHz and 0 %, the case every test
  signal used, while nearly every real file is at 44.1. Test a deck with the
  sample rates people have.
- **Several changes in one command are one change to the ear.** Each used to
  start its own fade from the state the last one had just set, which nobody
  had heard, so only the final one was smooth. The fade starts from what was
  last rendered, whatever happens before the next sample.
- **Two bands joined apart cancel where they overlap.** The splice
  stretcher split bass from the rest with a gentle filter, so 80–300 Hz
  was in both, played a few milliseconds apart whenever the halves read
  different places: 0.3–1.7 dB gone below 170 Hz. Every test signal was a
  pure tone, and a pure tone's joins are whole waves, so the halves stayed
  in step and the tests read 0.0. Daniel heard it ("the old had more
  bass") from two files. Test with something that does not repeat —
  noise — and compare band levels on real records against the untouched
  record, not only against the last version. The fix was a steep split
  placed above the bass's notes; where the split falls matters as much as
  how steep it is.
- **Measure a stretcher by what happens to hits.** Crest factor (M14's
  transient number) cannot tell a doubled or misplaced hit from a clean
  one. Find each hit's shape in the output: where it landed against the
  tempo, how much of it arrived, whether a second copy sits beside it —
  and discount hits the record itself plays twice.
- **The stretcher's output is not the raw read at the playhead.** Every
  way out of key lock — switching it off, a loop switching steadying off,
  a jump's declick — cut from the stretcher's stream to a raw read in one
  sample, and on a deck pitched off the record that stepped 12–88× a
  normal sample (Daniel heard it engaging a reverse loop, 2026-11-22). The
  way in always crossfaded; the way out never did, and every key-lock test
  measured steady playback. Leaving the stretcher is now `Disengaging`,
  the mirror of `Engaging`, and a declick that starts while engaged takes
  its old side from the stretcher (`prev_stretched`). Any new transition
  out of a stretched path needs the same: measure the step *across* it.
- **Sticker drift was the bit slicer, not the heal.** The LFSR lock is what
  keeps a sample on the record, and it was missing exactly when the DJ
  moves the record: the slicer's unselected rail re-learned a level change
  over ~330 cycles, and a cartridge's level follows the record's speed, so
  every push, catch and release left the threshold stranded. Ten seconds of
  real scratching locked zero times on a clean carrier; a release took
  400 ms to relock against 50 ms in steady play; short juggle phrases never
  relocked at all, and the error stacked pass on pass (2026-11-24,
  `tests/sticker_drift.rs`). A faster heal changed nothing — there was no
  lock to heal from. The slicer cuts against a 12-cycle running mean now,
  and acquisition runs backward too, so a spin back to the sticker locks.
  Reading the level per unit speed (a cycle's length cancels the
  cartridge's speed-following level) locked a little more in the scratch
  but is a model of the signal, and a Control CD's level does not follow
  its speed — the running mean assumes nothing. Two other findings from the same audit: Traktor MK1
  had no absolute decode at all although xwax's defs locked 97–99 % of the
  real captures first time, and the heal compared the groove at a block's
  end with the playhead at its start (`advance_position_frames` only
  queues). Tried and worse, so don't retry blind: counting the carrier's
  own unwrapped phase as the position (25–50 ms off over the same scratch,
  at any gate or DC-block setting) — noise at the turnarounds slips half
  cycles faster than the rate integral loses motion.
- **The app read every control record as Serato at 33⅓.** The decoder took
  a format, the CLI passed `--format`, and the app never did — the docs said
  Traktor MK1 was tested, which it was, on captures, offline (2026-11-24, found
  probing MWM Phase). Calibration now names the record and speed; there is no
  setting. Two traps on the way: **45 rpm is not a rescale of the output** —
  the decoder's long-lag estimator and carrier band-pass switch off above
  rate 1.2, so a 45 platter read as 1.35 fell to the lag-1 path and its
  −0.3 % vinyl bias; the decoder's own unity has to move
  (`Decoder::set_platter_speed`). And **a decision made once on the audio
  thread still runs there**: `detect` collected its candidates into a `Vec`,
  which only the allocation test caught. Testing it, the synthetic position
  code at depth 0.4 biased the read rate +0.2–0.5 % at either speed (0.02 %
  at 0.15), so a test that checks a rate needs the shallower depth. (Real
  records don't do this: over the first set the rate read within 0.008 % of
  how far the position code went, at every pitch, 2026-12-27.)
- **A position code that jumps while the carrier doesn't is not always the
  decoder.** A Traktor take read as MK1 relocking 0.35 s off, twice, in
  steady play (2026-11-24). The tell that it was the audio: the record's
  carrier and the other deck's (Phase) broke at the same instants, to the
  millisecond — the input stream had dropped buffers while a release build
  ran beside the capture, and the same take opened with the SL 3's
  start-up repeats. Live, a drop is harmless (the deck holds its speed
  through the gap and the code comes back where the playhead is); replayed
  from the file, it reads as drift. **Never run a build during a rig
  capture**, and check a take for simultaneous breaks before blaming a
  decoder (`stream_faults` in `tests/phase_drift.rs`). `dub capture`
  reports ring overflow and a clock that delivers more audio than time,
  but it cannot see buffers CoreAudio drops before its callback.

- **A harness that absorbs faults can manufacture accuracy.** The Phase
  harness took each stream fault out by re-zeroing the count against the
  record's code. On the Traktor take that happened 143 times (160 before
  the detector was gated on a strong carrier: at a scratch turnaround both
  decks sink into noise together and read as a break), so the count was
  pulled back to the truth every few hundred milliseconds and printed
  "within 1.2 ms" — quoted in the PRD, the manual and to Daniel before it
  was caught (2026-11-24). Any correction a harness applies to the measured
  quantity has to be counted and shown beside the result; a take with
  faults inside the measured stretch measures nothing
  (`warn_late_faults`).

## Build + test hygiene

- **A bloated `target/debug/deps/` makes the whole suite 30x slower.** Process
  exec from a directory holding 178 000 files costs **562 ms**; from a normal
  one, 7 ms — and it scales with sibling count (1k → 7 ms, 5k → 15 ms,
  20k → 41 ms). nextest runs one process per test, so 1401 tests x 555 ms was
  ~780 s of pure overhead, which *was* the entire workspace suite time.
  `cargo clean` took it from **789 s to 26 s** (dub-dsp: 51.9 s → 0.25 s), and
  CPU utilisation from 4 % to 930 %. Artifacts accumulate silently — this build
  tree had files going back four months and 43 GB on a volume with 10 GB free.
  **Check `ls target/debug/deps | wc -l` before theorising about slow tests.**
  The first diagnosis here was "sleep-bound DSP tests", reasoned from the low
  CPU reading; the low CPU was real and the conclusion was wrong.

- **Making the suite fast exposed a flake that idleness had been hiding.**
  `auto_start_fires_on_the_needle_drop_and_keeps_the_pre_roll` slept a fixed
  10 ms for the capture worker to drain, then stopped the session — and the
  worker breaks out of its loop on stop *without* draining what is left in the
  ring, so a starved worker meant a truncated recording and a failure with
  nothing to do with what the test tests. It never fired while the suite was
  exec-bound and the CPU sat idle; it started firing the moment all 16 cores
  were busy. Six sites shared the pattern; they now wait for the frame count
  to reach a floor and settle (`drain_then_stop`). **A fixed sleep waiting for
  another thread is a flake that has not happened yet.**

- **A snapshot test with no pixel tolerance fails on anti-aliasing.** Eight
  baselines were carried as "stale — the views moved through M11d / M14 / M15 /
  M16"; measured, two of them differed by **310 bytes out of 1.25 MB** (0.025 %,
  max delta 16/255) and were visually identical. Every suite now compares by
  what the eye can tell (`PixelDiff.view()`). Diagnose an image failure by *measuring the
  diff*, not by assuming the view changed — and re-record view by view, because
  the six that really had changed hid a test asserting a distinction the code
  had deliberately dropped (`SourceControlView.overridden`) and a frame too
  narrow for its own content.
- **A test that crashes is a picture that differs, and it starts Dub again.**
  On the Intel Mac's GPU, swift-snapshot-testing's perceptual compare
  segfaults inside Metal Performance Shaders (`ThresholdImageProcessorKernel`)
  as soon as two pictures are not the same bytes. xcodebuild starts the app
  again and goes on, so a run after a changed view opened Dub full screen in
  front of the DJ a dozen times, and never said which picture had moved. Since
  2026-12-28 every suite compares on the CPU (`PixelDiff.view()`: the same
  just-noticeable difference, CIE 1994) and under test the app opens no window
  and takes no focus (`DubAppDelegate`). Don't call the library's own
  `.image(perceptualPrecision:)`. A log with "Restarting after" is a crash to
  read, not noise.
- **An untracked regression gate is not a gate.** The baselines were gitignored
  for months, so no review ever saw them and nobody noticed eight were wrong.
  They are tracked now; `project.yml` excludes them from the DubTests
  *resources* phase so deleting one to re-record does not break the build.

- **A synthetic carrier cannot reproduce the bug that cost a rig session.**
  Every timecode test fed the decoder a generated sine pair until real captures
  landed in `testdata/timecode/`. Vinyl surface noise is *correlated* (lag-1
  ≈ 0.8) and that is precisely what shrank the lag-1 phase estimator into a
  −0.31 % pitch bias at a true zero; white synthetic noise reads a clean 1.0
  either way. The fixture now decodes at −0.034 % and the test fails past
  0.15 %, verified by injecting ±0.3 %. **When a bug is only findable on the
  rig, the fix is a captured fixture, not a better generator.**

- **Nothing may allocate while a thread you suspended is suspended.** The
  debug watchdog stops the main thread to walk its stack; it then `append`ed
  the first program counter to an empty array. One time in a few the suspend
  landed inside `malloc` with the zone lock held, the append waited for that
  lock, the `thread_resume` in a `defer` never ran, and every thread in the
  process queued up behind the same lock — an app frozen at 0 % CPU with no
  crash report (2026-09-16, after a long idle following a DUB FX session).
  The first read of the `sample` was "heap corruption, malloc spinning in
  `tiny_free_list_add_ptr`", which the CPU figure disproved: a spinning
  thread pins a core, a suspended one shows the same stack at 0 %. The ASan
  build that followed could not reproduce it because it is a timing race, not
  a memory bug. Between `thread_suspend` and `thread_resume` there may be a
  syscall and raw reads, nothing else; the buffer is allocated before, the
  slice built after (`MainThreadHandle.backtrace`). **When a hang shows one
  thread "running" inside a non-blocking function at 0 % CPU, ask who
  suspended it before asking who corrupted the heap.**

- **A waveform's axis is the room's clock, not the track's.** The renderer
  laid columns out in peak chunks — 64 samples *of the track* — so the picture
  silently carried two scale errors: the platter's pitch never entered it (an
  88 BPM record pitched to 92 drew its beats 4.5 % wider than a 92 BPM record
  beside it, aligned at the playhead and diverging away from it), and the
  file's sample rate did (48 kHz drew 8.8 % wider than 44.1 kHz at the same
  BPM). Neither is visible on one deck, which is why both survived to the rig:
  they are only wrong *relative to the other strip*, and the whole beatmatching
  story — two strips moving as one, PRD §9.4 — depends on that relation. When a
  view exists to be compared against another view, test the comparison, not the
  view.
  - Two corollaries. **Scale by the settled pitch, never the live rate**: the
    smoothed rate runs past ±100 % under a hand, so the picture would zoom on
    every scratch (the BPM readout has the same rule, for the same reason).
    And **when an integer and a float both carry a scale, derive one from the
    other**: chunks-per-column must be a whole number and pixels-per-column
    need not be, so rounding them independently left the zoomed-out rungs 6 %
    off — pick the integer, divide for the float, and the product is exact.

- **A `TimelineView` tick is a whole-window layout pass.** Two small clocks —
  the overview's playhead at 4 Hz and the elapsed / remaining digits at 2 Hz —
  each re-evaluated a tiny subtree, and each tick still made AppKit run
  `NSWindow.layoutIfNeeded → _layoutViewTree` over the entire SwiftUI graph:
  ~15 ms on the i9, six times a second, and the only Dub code in 630 samples of
  it was the two tickers. The Metal strips render off-main, but they wait in
  `CAMetalLayer.nextDrawable()` for the compositor, and a late main-thread
  commit makes the compositor late — so the layout passes surfaced as dropped
  frames in the strip, worst in rip review where the window is biggest
  (2026-09-23). Both are Core Animation layers now (`LayerTickers.swift`),
  moved by their own timers and never laid out. Measured in review, same
  preview, 8 s: window layout 574 → 9 samples, `nextDrawable` wait
  1072 → 8, render thread busy halved. `LiveDeckTimeText`'s old comment
  claimed its swap "does not propagate up" — true of SwiftUI's graph, false of
  AppKit's window layout, which is where the time went. **Anything that
  changes on a clock rather than on an event does not belong in the SwiftUI
  graph of a window that also hosts a Metal view**; and profile the main
  thread when a Metal view stutters, not the render thread.

- **On a dual-GPU Mac, render on the GPU that drives the display.** The
  waveform pins the integrated GPU so macOS never switches GPUs at launch (a
  2.6–8.6 s main-thread freeze). Right for the built-in screen, wrong for any
  external one on a MacBook Pro 16, whose external ports are wired to the
  discrete GPU: every frame was copied across GPUs and the strip spent 98 % of
  its time in `nextDrawable`. The rule that keeps both: start on the low-power
  GPU, then follow `CGDirectDisplayCopyCurrentMetalDevice` for the window's
  display, which returns the GPU *already* driving it and so can never be the
  one that triggers a switch. And a `CVDisplayLink` created with
  `CreateWithActiveCGDisplays` targets the main display: a link recreated on
  every Play must be told the window's display every time, not only on the
  screen-change notification, which usually arrives while it is stopped
  (2026-09-23).

- **Copy what changed, not what is visible.** The waveform re-fetched its
  whole 8 192-chunk window across the FFI whenever the playhead crossed a
  chunk; for the colour bands that was ~87 s of data a frame to gain one new
  chunk, and it was 79 % of the render thread. A chunk never changes within
  one source (a new source bumps the generation), so a buffer only needs what
  it does not hold: `PeakRingCoverage` tracks it per triple-buffer slot and the
  render thread went from 805 samples busy to 20. The trap in a delta scheme
  is never speed — it is a slot credited with a chunk it no longer holds,
  which draws stale waveform and raises nothing. So coverage is capped at the
  ring's capacity, dropped on any short fetch, and pinned by a frame-by-frame
  play-through test.

- **Two views drawing "the deck header" is one view too many.** The live BPM
  (grid × pitch) was computed on `DeckHeader` — which only **Prep** renders.
  Performance draws `DeckColumn`, whose `DeckColumnHeader.init` copied the raw
  grid BPM across. So the surface with the turntables on it showed the
  unpitched number, on a readout PRD §9.4 tells the DJ to beatmatch by, and it
  took a rig session to notice (2026-09-22). Derivations belong on the *state*
  (`DeckHeaderState.liveBpm`), not on whichever view happened to need them
  first. The same session added a control to `DeckHeader` and watched it not
  appear on the rig, for the same reason.

- **An unmounted view is worse than a missing feature.** `KeyLockControlView`
  existed, looked finished, and was referenced by nothing, so M14 key lock had
  no way to reach it — while the engine side, the FFI and the telemetry all
  worked. Nothing failed: not the build, not the tests, not a review. It was
  found by a DJ asking "we don't have a key lock button :)". **Grep for a new
  view's own name before calling it shipped**, and when a control is deleted or
  replaced, delete it rather than leaving it for later.

## Product invariants (don't relitigate without sign-off)

- **The beatmatch aid is Traktor's phase meter, and the strips do the
  tempo.** Four rounds: a dot trail, then Stillpoint — role inference, a
  workflow FSM, honesty gates, a growing green lock line, a pitch coach —
  and Daniel's verdict was "to be honest it sucks … Traktor's phase meter
  is simply the easiest." Cleverer than the standard lost to the standard
  every time it was tried. **Late = above the line** (2026-12-28): it ran
  with the strips, late below, from 2026-12-23, and Daniel turned it back
  once each deck had its own mark; the reasoning from the strips' direction
  lost to the hands, so don't argue it round again. **One mark per deck, never one for "the other deck"**: it was the
  deck's that is not the master, the master was the deck started last, and
  Daniel could "never really judge" which way to push until each hand had its
  own (2026-12-28). Do not add motion-nulling, coaching or
  role-inference back into the gutter. `PhaseMeter.swift`; the Stillpoint
  sub-spec stays in `docs/investigations/` as history.

- **No software mixer / EQ / crossfader, ever** (v1 & v2). The hardware mixer is
  the product; Dub routes per-deck audio + FX only. Signed-off exception,
  not built yet: an unseen one while a DDJ-FLX2 is plugged in (PRD §5.6).
- **No device / channel picker.** Audio mode is hardware-derived (interface →
  Performance, none → Track Preparation; hot-plug switches live). The dev-only
  overrides are `#if DEBUG`. Surfaces that explain audio should *show* the
  auto-detected state, not offer a choice. **One signed-off exception (M26):**
  with "Vinyl recording" enabled and a DJ interface present, a PREP / PERF
  switch overrides auto-detect so the DJ rig can digitize records in Prep
  mode (PRD §5.2.7); the override clears when the interface unplugs.
  **It lasts one session.** It was saved, and since unplugging only cleared
  it while Dub ran, the last REC or PREP press brought the next launch up in
  Prep at the turntables (2026-11-27). A choice the DJ made under a
  condition must not outlive the session it was made in: a launch follows
  the hardware.
- **Whole tracks decode to RAM; forward/backward playback is byte-symmetric.**
  No per-block disk streaming. Instant rewind/backspin depends on this.
- **The dep graph is fully permissive — keep it that way.** The old GPLv3
  workspace declaration was a *reservation* for Rubber Band, nothing more;
  M14 shipped pure-Rust WSOLA instead, so the dependency never landed and
  nothing ever forced the licence. M7.5 (aubio), M11b (chromaprint) and M26
  (MP3/LAME) each routed around a copyleft FFI for the same reason. That
  accumulated discipline is what made the **relicense to MIT OR Apache-2.0**
  available at all — a single GPL dep taken casually anywhere along the way
  would have closed the door. Check every new dependency's license and prefer
  pure-Rust (why `dub-bpm`, `dub-fingerprint`, `dub-stretch` and `dub-encode`
  are pure-Rust).
- **Relicensing has a closing window.** It needs every copyright holder's
  agreement, so it is a one-line change while a project is single-author and a
  CLA problem the moment it is not. Dub moved to MIT / Apache-2.0 while that
  window was open; if it ever needs moving again, the same clock applies.

## Memory

- **A block has to end where the next one begins.** A timecode deck played each
  block at the speed decoded at its end and was then put where the record had
  really got to. "Far below one frame", said the comment, and at the turn of a
  scratch it was up to 70: a click at every block's edge, on real vinyl too
  (−50 dB under a steady record, −45 under a scratch; Daniel heard it on the
  FLX2, 2026-12-26). The raw read now goes the distance the record went, evenly
  (`raw_increment` in `Deck::render_into`). Look for clicks block by block,
  against the first sample of the block, before blaming the decoder or the
  wheel: two causes were guessed first and neither was it.
- **Passing every reference through a queue fills the queue.** The audio
  thread may not free a track, so each reference it was done with went to a
  32-place trash the main thread emptied on the next load. A start or a stop
  is done with one too, though the track plays on; after 32 the rest were
  forgotten on purpose and the track could never be freed. Drop in place what
  cannot be the last reference, and empty the queue from something that runs
  all the time.
- **An encoder's output is not saved until it has been read back.** `flacenc`
  wrote loud sides damaged and reported success, and the recording was
  deleted on the strength of that. `dub-encode` now decodes every file and
  compares every sample before anyone may throw the original away.

## Process

- **A held key repeats, and a switch flips with it.** macOS sends the key again
  every 30–90 ms once it has been down for a moment. Nothing filtered that until
  2026-12-25, so a finger resting on ECHO OUT switched it on and off, and one on
  the tap key counted beats. `DubAction.repeatsWhileHeld` decides, false unless
  the action walks a list; a new action needs no thought to be safe.
- **One regression test per pathology**, not one per feature. The lift state
  machine, the MK2 mis-routing, the octave cases, the SR-drift — each is a named
  test that would catch the specific class again.
- **Snapshot tests exist now — keep new views value-struct-driven.** The
  `snap(_:width:height:named:)` harness (`PhaseMeterTests`,
  `PerformanceSnapshotTests`, `RipSnapshotTests`) closed the old "they
  don't exist" gap (UI-BACKLOG C-31): views that take plain state structs
  (no FFI) snapshot for free. The UI regressions each round (footer pill,
  locked-grid BPM colour, stale multi-select label) are exactly the class
  they catch.
- **A value read at the moment something breaks is a value of the breaking.** INT
  took a deck over at its rate of that instant. With the record turning that is its
  pitch; after a needle came off it is wherever the smoothing stood when the carrier
  went, 0.03 to 0.90 of it, and everything over 0.5 was believed. The rescue for a
  broken needle played the song on 15 % slow (found 2026-12-31 while testing a
  pulled Phase plug). The test for it had switched over with the record still
  turning. Take what was held while things were in order, and test the rescue with
  the thing it is for. And with everything ▶ sends: the app sends the switch and
  then a second command, which read the same broken value again and undid the first
  fix, while its test sent the switch alone and passed.
- **The decoder's confidence says the wave is round, not that it is the record's.** Hum is
  a fine sine: confidence 0.99 at a wrong speed (2026-12-31). A rule for "the signal is
  broken" built on it is silent in exactly those cases. Try a detector on the fault it is
  for before counting its false alarms.
- **A whole evening can be played without hands** (`dub-ffi/src/controller_tests.rs`,
  2026-12-26): a DDJ-FLX2's messages go into the engine the app uses, and what
  reaches the speakers is measured. Put a new feature in it. Its first run found a
  deck on INT playing at speed 0 beside a record that stood still, which nobody had
  met by hand. Four things it takes for faults and that are not: a track loaded onto
  a platter that turns starts a second before its beginning; a deck switched to INT
  starts by itself; on timecode a loop wanders by less than a sample against the
  record, so compare its rounds by the best lag, not sample for sample; and pitch is
  measured by how far the phase moves, not by crossings.
- **A controller made of software finds what a test of its parts cannot**
  (2026-12-29). A CoreMIDI source with a name is a controller to a Debug Dub
  (`MidiPort.isBox`), so a test copy can be mapped, played, unplugged and forgotten
  with nobody at the decks. With every test green it still found seven faults, all
  between the parts: menus that came one click late because their view was not told
  the session had opened, a ring whose endless pulse outlived it, faders that sprang
  back to the middle after their lesson, one of them told the wrong end, decks
  emptied by *Forget*, a word cut off at both ends on a knob, and keys typed into
  the search, which has the cursor from the start and keeps it behind the picture.
- **Local event monitors have no order.** Two `NSEvent.addLocalMonitorForEvents`
  for the same key are called whichever way round macOS likes, and it differs
  from launch to launch: a test that listened "behind" Dub's failed one run in
  three. Where two could want a key, one asks the other (`QuitGuard.asking`,
  `RipSplitKeyCapture.Coordinator.owns`); a test asks the listener itself
  (`KeyEventMonitorHost.Listener.hear`).
- **A Swift test runs on the DJ's own settings.** The test bundle is hosted in
  Dub, so `UserDefaults.standard` is the real `com.klos.dub`. On 2026-12-26 a new
  test called `DubKeymapStore.shared.reset()` and wiped Daniel's own keys; only a
  changed snapshot gave it away, and a Time Machine snapshot brought them back.
  The key map's shared store is its own suite under test now
  (`testATestCannotReachTheDjsMap`). Anything else that writes a setting needs a
  `UserDefaults(suiteName:)` of its own, passed in.
- **Never assert on how much wall-clock work a thread got.** The publish-state
  soak (`deck.rs`) read for 300 ms and then asserted it had managed >20 samples.
  That measures the scheduler, not the code: on a loaded CI runner it starved
  below the floor and failed a rip PR that touched nothing near it. Bound
  concurrency soaks by **iteration count**; keep wall-clock deadlines for
  wait-until-condition loops, where they are an upper bound (`dub-ffi/src/rip.rs`
  does it right).
- **The Rust toolchain is pinned to an exact version, on purpose.** CI runs
  clippy with `-D warnings`, so a floating `stable` makes every Rust release a
  potential red build on untouched code — and a dev on an older stable can't
  reproduce it locally. That is exactly how M26a's PR went red: CI moved to
  1.98 while local sat on 1.95, and three new lints fired in `dub-spectral`.
  The version lives in `rust-toolchain.toml` **and** `.github/workflows/ci.yml`
  (`dtolnay/rust-toolchain@master` with an explicit `toolchain:`); bumping it is
  its own PR, where fixing the new lint set is the whole point of the diff.
