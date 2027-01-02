# Current state

> **Read this first.** `SHIPPED.md` says what is done; this says what is *in
> flight*, what is blocked, and what to pick up next. Keep it short — a page
> that grows stops being read, and an unread status page is how
> `docs/html/` drifted ten milestones before anyone noticed.
>
> Last updated: 2027-01-01 (1.0.0 released). Everything shipped up to alpha.2, and
> the rig rounds before it, moved to `SHIPPED.md` on 2026-11-15.

## Where the branch is

**1.0.0** (tag `v1.0.0`, 2027-01-01, on Daniel's word; notes in
`docs/releases/v1.0.0.md`) is the release everybody gets: signed, checked by
Apple, `releases/latest`, the README's button and the updater all point at it, and
`main` carries the same commit, so the manual is this version's. The candidate
before it was 1.0.0-rc.1 (2026-12-28). What comes next is 1.1. `make dist` builds
a universal Release `Dub.app`, signs it, has Apple check it and zips it with
`ditto` into one file, `dist/Dub-macOS-universal.zip` (`ADHOC=1` leaves Apple out;
one zip since 2027-01-01, Daniel asked why there were two: button, manual and updater
ask for that name, GitHub shows its SHA-256). Version lives in two
places, kept in step by hand: `[workspace.package] version` and
`CFBundleShortVersionString` in `apple/project.yml`. The rig checklist is
**not** signed off: of 70 `hands` items 45 are ticked and 25 open. `make rig-short`
reads what is left of the round for a main release. Traktor MK2 holds nothing up (Daniel,
2026-12-29): no record of it here yet, and README and manual say so. The record
does carry its position, unlike what these docs said until 2026-12-30 ("no public
position code"): Mixxx has described it, a 110-bit code at one bit per cycle
(https://mixxx.org/news/2025-08-27-dvs-internals-pt3/). Dub reads speed only until
we have a side recorded to work it out from. On 2026-12-31 Daniel played all of the
short round (`docs/rig-runs/2026-12-31-1349-d98db65-played.md`): the clean rip, the
following grid, MK1 on both decks, and MWM Phase, which is **out of beta** since:
no switch and no Beta page, a deck that names Phase counts. The round is
done since 2027-01-01, with the item it brought itself (`hands 20`): **PHASE LOST**, on
Daniel's ask. That made it 1.0.0, with a download button and pictures of today's app in README
and manual.
**Traktor Audio 10** (2027-01-01, for 1.1, played by Daniel the same day, "all working"): in the list with
deck A on 3+4 and deck B on 5+6 (A and B on the box), Direct Thru and Phono in
Preferences for all four of its channels, A to D.
Measured with silence out: 10 in and 10 out together for 7 s at 44.1, 48 and 96 kHz,
blocks of 64 and 512, no gap. A box with early firmware (release 0.31) starts as
`17cc:1020`, every interface class 255, and macOS gives it no sound device; one vendor
request (0xAF, value 1) and a USB restart bring it back as `17cc:1021`, a plain USB Audio
2.0 card. Linux sends that at every plug-in, and the box forgets it without power. Dub does not
send it (Daniel: the box is only a test device). README, manual and website name the
Audio 10 once 1.1 is out: 1.0 does not know it.

Phase is silent while its platter stands, so silence says nothing; a hand takes the
carrier down through every speed and a cut is there from one sample to the next
(`dub-engine/src/connection.rs`: from half speed to a twentieth within 3 ms, silent
for 0.25 s after; no false alarm in 558 s of recorded juggling). Since the same evening
the deck then goes to **INT by itself** without a hole, and back to TC only by hand
(Daniel): the cut is known within 3 ms, so the song plays on from there and the mode
follows after 0.25 s. TC pressed with Phase still gone comes back to INT. Said under the
title and in the SIGNAL panel. Two things found on the way:
**INT took over at the wrong speed when the signal went away** (0.9, 0.84 or 0.6 of the
song's, whatever the smoothing had reached). The rule now (`rate_without_the_record`,
Daniel's): beside a turning record, or when Phase went dead, the pitch the header shows;
with the needle up, the song's own tempo. And **one calibration in four named Phase a Serato record**
(Phase puts 57 ms of bits into its level every 4.97 s; the worst fifth of the second
is left out now). New from that evening too: an input that is cut off says **TOO
LOUD**, and the welcome guide knows Phase.
**Recordings are where a DJ looks for them** (Daniel, the same evening: "whcih crate is
the old recoridng in"): **Real Records** lists the recorded tracks, the latest side
first, and SIDES in its caption line holds the old list for splitting again, now by
name; a side that was never imported is offered by **REC** while it waits for the
needle, and no longer by Prep.
**The drift ⚠ is gone and the drift with it** (Daniel on the ripped side, the same evening):
rounding to a whole number made the grids of vinyl recordings slide, so the analysis moves
the tempo by the drift it reads (`without_the_drift`, PRD-BEATS §5.3). Songs analysed before
keep their grid until they are re-analysed. The other ⚠, for a grid that disagrees with
Dub's reading, is no longer on **locked** grids (2027-01-01; 50 of Daniel's 67 were).
**The SL 1 plays without a driver** (1.1, built 2027-01-01): Dub talks to it over USB itself
and lists it like any interface, see [`SL1-OVER-USB.md`](../investigations/SL1-OVER-USB.md).
Daniel played on it the same evening: decks the right way round, scratching, key lock. Found
and mended with them: a constant crackle, Phono switched off, and real records with no bass
(Dub adds the vinyl curve the box leaves out; Phono and Line are in Preferences ▸ Audio),
and two more crackles on THRU. THRU, the plug pulled, sleep and waking are played and fine.
Open: short gaps about a minute apart, perhaps a page in Chrome, so half an hour with and
without it before the box is `verified`. README, manual and website name it once 1.1 is out.

**Light is in 1.1, Kingston comes when DUB FX leaves alpha** (Daniel, 2027-01-01; M27).

**On every interface, and in 1.0.1 as well** (out since the same night):
a record on THRU was as much quieter as the auto-gain had turned down the song last on that
deck, and now comes through as it is (an automatic level was tried and taken out, Daniel);
and the fast graphics chip of a two-chip MacBook Pro silenced USB while it woke up, and is
kept awake while an interface is open. In 1.1 only: Dub closes the interface when the Mac
goes to sleep.
**Found with the released 1.0** (Daniel, 2027-01-02): it finds 1.0.1 by itself, about 24 s
after opening, and says so in the top bar (A NEW DUB IS HERE). Daniel overlooked that line, so
in 1.1 the update window opens by itself: once for each version, right after the start, only
with both decks empty. The real update from 1.0 to 1.0.1 worked. The About window still said
"Pre-alpha · Phase A", in 1.0.1 too; the line is gone in 1.1.

**Interference is not answered by INT, and that is 1.1** (Daniel asked, the same evening:
"when the signal breaks like too much interference it should switch to int itself"). The
obvious sign, loud but unreadable, was tried both ways. Against false alarms it holds: in
the 5.3 locked hours of the first set nothing unreadable came straight out of steady play
for longer than 0.21 s. But it does not see the faults it is for. Mixed into a real take:
mains hum at or above the signal, a dead channel and a contact that opens 5 to 60 times a
second all keep a confidence of 0.99, or drop out for 0.11 s at most, while the speed read
is wrong (the song ran at 0.45 to 0.9 of its speed, with white noise at 0.3 at more than
twice). Only noise far over the signal stays unreadable. What would have to be judged is a
speed no hand makes, and that needs a take of a real broken needle or cable first. Until
then the DJ presses INT, which keeps the pitch shown at that moment.
Pushing is a deliberate act: `.githooks/pre-push` runs fmt-check + clippy +
docs-check + the Rust suite + the Swift snapshot suite first, and that last
gate is local-only because GitHub CI has no macOS app job.

**In alpha.3, since alpha.2** (none of it on the rig yet):

- **The signal panel speaks the DJ's language (FFI 85, 2026-11-15; canvas
  *Dub Signal Panel*).** It printed the decoder's own numbers (CONFIDENCE,
  AMPLITUDE); it now says one state — locked / weak / no lock / no signal /
  no input — with one line of what to check, and levels in dB
  (`SignalStatus`, pure, `SignalStatusTests`). A timecode deck's input is
  metered now, not only THRU and DUB FX, and `deck_scope` hands the panel
  the last block of raw input for its scope: the carrier's circle, squashed
  by a weak channel.
- **Each deck's output, metered (FFI 86, 2026-11-15; canvas *Dub Output
  Meters*).** The stage question "the fader is up, why is nothing coming
  out?" — most often ECHO OUT left on after its tail died, the record still
  playing under it. The engine meters each deck's output pair after
  everything (track, echo out, rack, the siren and samples routed to it,
  master gain): `DeckTelemetry.output_peak` / `output_routed`. Two slim
  meters stand in the gutter under the phase meter (`OutputMeter.swift`):
  24 × 2 dB from −48 dBFS, an echo tail in violet, and **ECHO OUT** /
  **NO OUTPUT** written up an empty meter when it is empty for a reason.
  No master meter (Dub never mixes) and no gain readout (auto gain sets
  it). The meters poll the engine on their own 30 Hz timer, not through
  the model — a level never sits still.
- **The top bar:** the clock and battery sit in its centre; an error stays
  up 10 s, not 5 (Daniel: gone before a DJ mid-mix looked up).
- **The DUB dial draws from a typed function** — the universal Release
  build timed out type-checking it inside its `Canvas` closure.
- **The stage rescue (P-33, P-34 folded in).** INT latches and TC picks
  the deck up where INT has it — both already true in the engine, now
  pinned by tests. New: ↻ Recalibrate on INT, so a new needle or record is
  calibrated while the set plays on, and a lamp in the TC segment while
  INT plays — amber measuring, green ready to hand back.
- **The DJ routes an interface Dub does not know (FFI 87; canvas *Dub
  Audio Routing*).** `devices.toml` knows two boxes and only the SL 3 is
  played on; any other fell to one deck on inputs 1+2 and a summed
  output. Preferences ▸ Audio now shows the interface and each deck's
  pair in and out — read-only for a known box (KNOWN · TESTED), pickers
  for any other, one deck or two, a meter and a word on each input
  (timecode / music / nothing), TEST for a quarter second of 1 kHz on a
  deck's pair, and a clash message when two decks share a pair (the
  last routing that worked stays). Saved per interface name
  (`AudioRoutingStore`), handed to the engine before every start
  (`set_routing_override`, which also wins in `performance_routing_for`).
  Applying reconnects the interface and empties the decks, so it is
  locked while a deck plays. An unknown interface nobody has routed gets
  one quiet notice pointing at the tab.
- **A sample pad says when its file is gone (2026-11-16).** A SAMPLES
  tile or Quick Scratch pad whose file is missing or unreadable wears a
  red **MISSING** / **UNREADABLE** badge (it read as still loading); Quick Scratch refuses it rather than parking
  the tune for silence. **Rename…** on either pad's right-click names
  the slot (`SampleSlot.name`, persisted; a new file drops the name).
- **C-30, the poll's Swift-side allocations, have a baseline**
  (`PollAllocationTests`, numbers on C-30 in `UI-BACKLOG.md`).
- **The DJ manual** (2026-11-16): `site/`, a Mintlify site published from
  `main` at https://docs.dubvinyl.com. Writing rules in
  `site/AGENTS.md`; UI words are copied from `apple/Dub/`, so a renamed
  label means a manual edit in the same change.

**In rc.1, since alpha.5:**

- **Sound that repairs itself (FFI 110, 2026-12-27; built with no
  SL 3 plugged in, so nothing of it is heard yet).** The Mac was too busy for
  about a quarter second of sound, and the SL 3 came out of it broken for
  good: echo, crackle, robot voices, with everything Dub can measure in order.
  Closing and opening the interface cured it, and then it was silent for 15 s.
  Four things: a loaded song is held in memory so macOS cannot move it to disk
  (`Track::keep_in_memory`, a quarter of the Mac's memory at most; the likely
  cause of the hole, not proven). Output and input count the frames the
  interface played without us (`AudioHeartbeat.lost_secs`). From 50 ms in one
  go Dub opens the interface again by itself, once the Mac has been calm for a
  second (`SoundHoleWatch`), and stays closed for a second first, because the
  SL 3's driver runs on for 0.39 s. Only for a driver of the old kernel kind
  (`OldAudioDriver`); the rest find back by themselves and the hole is logged. And a fresh opening is checked against real
  time and repeated if it runs away (`in_step`), which is what the 15 s were.
  The track goes on from where it stopped, so the sticker is off by the gap.
  `dub stall-check` makes the hole on purpose; for 280 ms of it
  the built-in output counts 283, and is back 1.1 s after closing. Owed: the two items in
  section 9 of the rig checklist, which also settle the 50 ms.
- **The waveform's colours are the song's (FFI 109, 2026-12-27; not on the rig
  yet).** They slid off the shape whenever song and interface ran at different
  rates, depended on how loud a record was mastered, and a quiet part came out
  black or grey. Fixed at the root: colours are counted in the track's own
  chunks, `peaks_colour_gain` takes the mastering level out, and quiet music
  keeps its colours, a floor brightness and a little more height (0.05 of full
  scale draws as 0.10; the loud end is as before). One axis for strip, grid,
  cues and loop (`StripAxis`), so nothing hops at the play line. A strip taller
  than 1365 px at 0.25× is fetched whole, and a mouse drag moves the music
  exactly as far as the pointer. Colour constants were *not* retuned: Daniel
  looks first. `quietGrey` is gone with the reason for it.
- **The FLX2's crossfader cuts** (2026-12-27, Daniel: "never transition"). It
  had a ramp over the last 5 % at each end, 23 ms of fade under their own hand;
  now a channel is open or shut, with a gap between the two so a resting fader
  does not flutter. Cuts are placed to the sample at the hand's time plus the
  wheels' look-back (9 ms at 256 frames), where they used to land on the next
  block, and two inside one block swallowed each other.
- **Quick Scratch: the deck is the record (FFI 111, 2026-12-28; not on the rig
  yet).** While a sample is on, the deck's upper part is the record being
  scratched, with the hand written down against the tune's bar, and EVERY TURN
  and TONE where the loop stands (PRD §7.2). The *record* comes round, not a
  loop: a loop switches the sticker-keeping off. Two preferences, both on; off
  is the deck as it was. The pads are records in their sleeves always, the
  sticker in one of the track colours if the DJ wants (right-click), 44 pt
  high, so the column is 424 pt. Drawn first as a page Daniel scratched on.
  Next at the rig: turn the marker to where the sticker on the vinyl is.
  Its shaders are compiled off the main thread: a first launch once stood still
  for 31 s in macOS's compiler, which only a real test copy shows, never a test.
- **Quick Scratch takes the tune over as it is, and on a controller too**
  (2026-12-28, Daniel; after rc.1, not in it). Its loop and its deck's key lock go
  along to the other deck and come back (`ParkedTrack`, `HostPark`; the app's half
  is `TuneCrossing.swift`). Daniel: "the song is not playing on deck b" on the
  FLX2. Two reasons, both found by listening to deck B in `controller_tests.rs`,
  which had it turned down: a hand resting on the wheel at the press stood the
  deck still, so the tune was parked, and a deck whose track had run out with ▶
  still lit counted as busy (turntables too). A loop just set no longer loses its
  lit length to a poll that came before the engine had it.
  Since 2026-12-29 the tune goes over whenever the other deck is not playing
  (Daniel): playing if it plays, a record held for the scratch included (`Turning`),
  and standing if it stands, with the other deck left on TC. On the FLX2 it is on
  the other deck's own platter, so ▶, wheel and fader there have it.
  An **instant double** lands in the first deck's loop with its key lock too
  (2026-12-29); the deck has its own lock back with the next track.
- **The rig evening of 2026-12-29: 16 items passed, 3 of the short list are left**
  (`docs/rig-runs/2026-12-29-*`): a side ripped without a dropout (7.3), the
  following grid on live-band tracks (3.9), and Traktor MK1 vinyl in the app (2.3). `make rig-walk WALK=--open` read them
  with no keyboard; its take holds both decks for all 17 steps. Found and fixed:
  no sound after sleep (`SleepWatch`, LESSONS). Found and open: the screen stands
  still for 0.25 to 0.5 s at a Quick Scratch press and an Instant Double, once
  0.9 s, all in a Debug build — measure a Release build first. Not ours: the SL 3
  crackles for a few milliseconds whenever it starts up (Daniel).
- **REC reworked after the first side ripped that evening (FFI 113, 2026-12-29;
  not on the rig yet).** The side stumbled twice and what was heard stayed broken.
  The running clock was published on the big model, so the whole window was drawn
  again ten times a second, 80 to 150 ms each in a Debug build: it lives in
  `RipLive` now, which only the recording panel watches. A stumble opens an SL 3
  again in REC too, with the side still running (`reconnect_rip`, about two
  seconds of the record lost, in the track that is spoilt already). One stumble is
  one mark, just before the damage. And by Daniel's wish the hot cues and samples
  make room for `RipRecordPanel` (time, level in dB, STOP, for reading at two
  metres), and the strip runs in from its right edge while recording, without a play
  line. (It stopped at a quarter on the rig on 2026-12-31: a strip is built from
  what its view last said, and the line's place was not in that list.) From the
  same side, five faults in the review (Daniel, 2026-12-31): PREP and back to REC
  showed an empty recording where the side had been (it was on disk; REC goes back
  to it now, and **Record next side** arms for another), album and genre stayed
  empty (they come with the names now, FFI 114, and the "Also identify the pressing"
  switch is gone), the first track had no name on the overview, Use had the text
  cursor, Import a stray arrow. And a deck on STEADY read the band's own tempo for
  a moment after a jump. All built and tested, the lookup on that very side (4 of 4,
  *Black Sunday*, 1993), not seen by Daniel yet. Samples no
  longer say UNREADABLE when the interface closes while they load.
- **Preferences and the first-run guide gone through (2026-12-30; not on the rig
  yet).** Daniel found pages slow and the keys one long list. Every page is a file
  of its own now and draws only the rows in sight (Library 0.36 s to 0.11 s, Keys
  0.28 s to 0.20 s, a Debug build); settings nobody needed are gone, the switch for
  the alpha is on the Alpha page. Keys reads in sections (`KeySection`), deck A and
  B side by side, and any cap there can be clicked and mapped. The guide asked a
  controller's DJ to drop a needle, told Prep about the decks, let macOS ask for
  the microphone before it said why, and an app switched on in it was not read
  until the next start: all four fixed (`OnboardingRig`).
- **The welcome guide has pictures, and an unknown interface can be sent in
  (2026-12-30, Daniel; not on the rig yet).** Drawn first and gone over three times
  (canvas *Dub setup wizard*): four steps, two turntables that drop their needle and
  light up when timecode arrives, a crate with a bin for every app, a Mac keyboard
  with the map as it stands. Its words are values (`GuideRig`, `GuideMusic`, …) and
  tested; the pictures come out of `tools/guide-art`. On a box nobody has tried the
  first step sets the channels, and once a control record has been recognised on
  both decks Dub offers to send the map to its makers (`Interfaces/`, PRD §2.2.7),
  over the crash reports' way and as anonymous. No unknown box has been on it: the
  SL 3 is the only one here.
- **Any controller stands in for the rig, mapped in a picture (FFI 112,
  2026-12-29; after rc.1, not in it; no real one but the FLX2 has been on it).**
  Daniel noticed that wheels, faders, crossfader, PLAY and CUE had nothing to
  click. MAP now puts a plain controller in the library's place, never beside an
  interface (PRD §5.6, drawn first and approved). The FLX2 became a map like any
  other (`dub-controller/src/map.rs`), the engine takes a wheel of any number of
  steps and any pair of outputs, and `lesson.rs` finds out from the hand what a
  control is. In the app: `Controller/`, with `StandIns` (who plays, of all that is
  plugged in) and `ControllerSound` (where).
- **The siren's tones sweep on the beat** (2026-12-28, Daniel; the laser and the
  echo already did). Counted from the press, like the laser; PRD §6.3.
- **Speaker Box comes with Dub** (2026-12-28): the launch page's tune, rendered
  by `tools/samples`, taken into the collection once and analysed
  (`give_tunes`). Its kick
  was cut off 0.34 s in and ticked after every beat; the page's copy
  (`riddim.rs`) still does.
- **One mark per deck on the phase meter** (2026-12-28; not on the rig yet).
  Daniel could "never really judge" whether to push or to hold. The one mark
  was the deck's that is not the master, and the master is the deck started
  last, so for a record just brought in it read the wrong way round. Now each
  deck has its own mark on its own side, like a seesaw; both green within
  15 ms, faint while only one record turns. Still one beat long, and late is
  above the line again (both Daniel, after playing with it).
- **A track's lines come with its waveform** (2026-12-28, Daniel: "shouldn't it
  show as fast as the waveform?"). They waited for the whole song to be decoded
  and then for the band to be followed, 0.9–2 s; ten of their songs now show both
  55–132 ms after the load (Release). A quarter of the library, 206 of 913 songs,
  are MP3s that only guess their length: their saved waveform never fitted and
  was drawn again at every load; it is used now and checked afterwards.
  PRD-BEATS §4.5. One that does not fit is replaced now, not drawn again at
  every load.
- **MP3s play to their end** (2026-12-28). A deck had 5 % + 2 s of room beyond the
  length a file gives, and three of Daniel's 913 lost 3 to 10 s of music. A
  length is believed only when the file's Xing header is there and its size still
  fits (`header_agrees`); any other MP3 is counted first, about 6 ms. Over the
  906 MP3s: none is cut, 328 are counted.
- **A library in another place keeps its waveforms beside it** (2026-12-28).
  They are named by row id, and `cargo test` wrote its own over songs 1 to 5 of
  Daniel's; those are drawn again and saved at their next load.
- **A selected split on the rip page keeps ⇧← and ⇧→** (2026-12-28): the surface
  loads a deck on them, and macOS asks two key listeners in no fixed order, so
  about one start in three it could have won. The surface asks first now.
- **A controller's SHIFT is only ever a modifier, and Escape leaves MAP mode**
  (2026-12-28, Daniel; not tried on the controllers yet). Their own map had the
  FLX2's left SHIFT on deck B's ⏮: a SHIFT is held first, so it was the first
  thing a waiting control heard. PRD §5.6.
- **The running deck stays the master, and the echo goes over to the next
  tune's tempo** (2026-12-28, both Daniel after Traktor; echo heard: "excellent"). Master:
  `MasterRule` (PRD §6.1.4), was the deck started last, so a siren went out on
  the channel in the headphones. It passes on after two seconds' standstill or at
  once with an echo out. Echo: the app sends `echo_follow` again, with a tempo
  and never a grid; `EchoOut` counts the beats on from the last repeat.
- **Instant doubles play on the FLX2** (2026-12-28, Daniel): the copy's record
  turns from the first block (`StandIn::double`), at the first deck's tempo and
  within 0.03 ms of it. SHIFT + PLAY makes one, SHIFT + headphones is key lock.
- **The app icon is the launch screen's sticker** (2026-12-28): round, DUB at
  the bottom, the marker into the white and short of the spindle. Drawn by the
  launch screen's own code (`tools/launch-art/icon.js`), the same at
  every size since 2026-12-29 (Daniel); `scripts/generate-app-icon.sh` writes them.
- **The launch screen is a white label** (2026-12-28, one of four drawn for
  Daniel): the Quick Scratch record up close, let go at three o'clock once the
  window is full screen, at twelve 1.66 s later, 0.6 s of rest, then the decks.
  Daniel's pace; all of it stands in `LaunchTurn`. macOS shows a *still* of a
  window while it goes full screen, so anything moving before
  `didEnterFullScreen` freezes, jumps back and jumps ahead: only a film of a
  start from the Finder shows it. After a Dub that never closed (a crash) none
  of this is waited for. TEST PRESSING is stamped on every version before 1.0.
- **Wrong cables play, and a rip says what it missed (FFI 101, 2026-12-24;
  review items 10 to 12, same branch, not on the rig yet).** *Cables:* left and
  right swapped, or one side reversed, turned the carrier backward and the deck
  never started. Calibration now corrects it (`dub-timecode/src/wiring.rs`,
  `TimecodeInput::check_wiring`) and the SIGNAL panel says what is wrong,
  because THRU goes past the correction. *Rips:* lost sound is counted
  (`AudioInput::lost_frames`, `ThruSource::with_loss_count`) and marked in the
  bar, the review and `rip.json`. *rekordbox:* the 1 lands on the right beat.
- **The interface can go, and the library can come back (FFI 100, 2026-12-24;
  review items 8 and 9, same branch, not on the rig yet).** *Interface:* a lost
  one used to empty both decks. The engine is now handed back by the output it
  played on (`AudioOutput::into_engine` / `restart`) and put on the next
  connection (`reconnect_performance`), so tracks, loops, cues and calibration
  stay; the app shows a plate over the decks meanwhile (`InterfaceWatch.swift`).
  With empty decks it still drops to Prep. *Library:* copies in `Backups/`
  beside it (`dub-library/src/backup.rs`), a way back in Preferences ▸ Library
  and when the library will not open, and "Remove missing" no longer takes the
  tracks of a drive that is only unplugged.
- **After an evening's playing on it (Daniel, 2026-12-23; same branch, built
  2026-12-24, not seen by them yet).** The night's build was good; five things.
  - *The overview darkens behind the playhead* (`PlayedShade`): a layer
    between the bars and the hot cues, resized on the playhead's own clock.
  - *The phase meter runs the other way*: late below the line, early above,
    the side the other deck's beat line is on.
  - *A track let go over the library was imported.* The row drags as its
    file's URL and the library takes files, so Dub scanned a track it had.
    Rows are marked now and the library turns them away (`LibraryDrop`).
  - *The SIGNAL tab stands above the overview*, not beside jump-to-start.
  - *The siren was too loud.* Levelled 3 dB under the tracks, dry, on one
    channel; Daniel plays it at DUB 74 % on A+B. The echo added about 2 dB, and
    A+B leaves on two channels, 6 dB more with both faders up. On a small
    speaker the tracks lose 2.3 dB of bass and the siren nothing. Now the
    knob takes off what its echo adds and A+B is 3 dB down on each deck:
    4.6 dB quieter as they play it. The sampler on A+B still adds up the
    same way; not asked for.

- **The readout rebuilt, and the whole set measured (2026-12-21; same
  branch, not seen on the rig).** Daniel asked for a review
  of what had been fixed. The first set's recording was run end to end
  through the real engine for both decks (3.6 h, about 3,000 whole turns a
  deck) instead of in short stretches; `dub deck-replay` does a deck in
  about a minute with the stretches run side by side.
  - *What deck A does.* Separate bumps of its speed, about 0.45 s wide and
    ±0.27 %, both ways, each worth 0.85 ms of record. It does them at 0,
    +0.9 and −2.7 % alike, and deck B sits calm at 0, so it is **not the
    pitch centre**; nor is it a place on the record, nor one frequency.
    Restless turns are 18 % when Daniel's hands are off deck B and 4 % when
    they are on it, in 14 of 15 ten-minute blocks. The same deck jumped a
    groove 192 times under the hand where deck B did 6, for as much hand
    time, and its needle reads 1.7 dB quieter. Something physical at deck A
    (needle, arm, weight, the table being leaned on): **not known which**.
  - *The readout* is one rule for every deck: a median over the last second
    (`Span`, `display_rate.rs`), which outvotes a bump instead of averaging
    it in, and the 0.1 s pole for a hand — past 0.4 %, or while the median
    itself travels. Tenths-digit changes a minute on steady play, whole
    set, deck A / deck B: direct (2026-11-29) 79 / 22, per-deck average
    (2026-12-06) 68 / 22, now 31 / 12. A 0.2 % nudge shows after 0.55 s
    (0.2 s direct, on deck B), 0.5 % and over after 0.2 s.
  - *The digit on screen* was rounded plainly and turned over at every
    rounding edge. `SteadyTenths` holds it 0.03 past the edge, and takes
    the nearest tenth after 2 s, so a rest at +0.03 still ends on +0.0:
    19 / 7 a minute with both (the shipped engine code over the whole set;
    the 2026-12-06 build 68 / 24 by the same count).
  - *Key lock on a run-down* recovered by the block, so twice as slowly at
    512 frames as at 256. By time now (1.8 s, what 256 frames gave).
  - *An interface whose sample rate another app changes* (FFI 97,
    `audio_rate_change`): the detector of 2026-12-04 was never asked. The
    app asks once a second and says so on the banner with the cure (Audio
    MIDI Setup). It does not re-open the audio: that empties both decks.
    Not tried on a device.
  - *Sticker drift, whole set.* In steady play within 1.4 ms for 99.9 % of
    the time on both decks. At 721 releases: 0.3 ms off at the median, 7 ms
    at the 99th percentile, back inside 1 ms within 0.5 s for nine in ten.
    Position code read in 99.7 % of steady play, 13–15 % under the hand.
  - *BPM detection, scored again on the 1,768 songs locked in Traktor*
    (nothing changed in it): tempo 97.4 %; of the 46 misses 27 are an
    octave, 12 a three-two or four-three. Lines within 25 ms on 86.8 %,
    58 songs half a beat off. A THRU deck, with no genre to go by, 91.9 %
    from mid-song and 87.3 % from the first 20 s. The 1 is still unscored:
    Traktor is no reference for it.
  Rig checks: the digits against Traktor's on both decks; deck A for two
  minutes with nobody at the table, then two minutes leaning on it; deck
  A's needle weight, and its headshell swapped with deck B's — does the
  skipping move with it.

- **Daniel's notes on the 2026-12-05 build, fixed 2026-12-06 (same branch,
  Release build made, not seen on the rig).**
  - *The pitch / BPM readout:* a one-turn average for every deck, then one
    that switched on for a restless deck only. **Both gone again** — see
    the 2026-12-21 entry above; the conclusions drawn here from sixteen
    short stretches (deck A's trouble tied to the pitch centre, the
    average untouched on deck B) did not survive the whole recording.
  - *"The lead-in graphic is fixed, I can't move the playhead over it" and
    "the grid does not extend before and after the song".* One cause: the
    2026-12-04 pin of the published playhead to `[0, track_len]`. The
    strip sat at 0:00 while the record ran through the lead-in and stopped
    dead at the end, so neither the groove nor the carried-on grid ever
    scrolled. The playhead is published where the needle is again
    (`deck.rs`; test `the_published_playhead_follows_the_record_off_both_
    ends`).
  - *"The ghost waveform after the song ends and before it starts is still
    there."* The strip's peak ring is not cleared between sources
    (`reset()` stopped zeroing it for speed), and the empty groove either
    side of a track was drawn by reading ring slots *assumed* zero — which
    held the last track's peaks, or THRU's, or, far enough past the end,
    the same track's start. This is what "the waveform running even though
    the song was past the end" (2026-12-05) meant. The shader now takes
    the track's own range (`WaveformUniforms.firstGlobalChunk` /
    `peaksLen`) and draws every column outside it as silence, whatever the
    slot holds. Tracks longer than the ring (~25 min) get the full lead-in
    and run-out too; they used to collapse at the edges.
  - *"With the grid lines next to each other the phase meter line is not
    on the play line."* The meter read its phase off the model's `bpm` and
    `gridAnchorSecs`, and the anchor is taken once at load: any grid moved
    since (the 1 set again, a tempo tapped, a grid installed) left the
    marker off by the move. It now reads the grid's own beats — the lines
    the strip draws — for every grid (`PhaseMeterInputs.gridBeats`), and
    outside the grid the same carried-on spacing the strip draws. **Not
    confirmed as his case**: if the marker is still off on a track whose
    grid was never touched, it is something else.
  - *"With a search open, clicking a playlist doesn't open it."* It did
    open, narrowed to the search and with the matches from elsewhere under
    it, so it looked like the same search. Picking a list (click, keyboard,
    favourite slot) now ends the search (`LibraryView.openList`).
  - *"The platter spindle brake still causes the waveform to stretch"* —
    built 2026-12-22 (Open, item 4). The mirrored deck layout "is actually
    not good" (his words) was reworked 2026-12-25 (Next up, item 3).
  To see on the rig: wind a record back before the 1 and watch the groove
  and grid scroll; let a track run out; set the 1 on one deck and check
  the meter against the lines; the BPM digits against Traktor's.

- **The strip either side of the music, 2026-12-05 (branch
  `feat/rig-coach-and-by-ear-fixes`, not seen on the rig).**
  Daniel's asks after the office run, all four built:
  - *The grid carries on past the music.* The playing strip drew a track's
    beat grid only between its first and last beat; it now continues at the
    grid's average spacing through the empty groove before the start and
    after the end, with the bar phase running on (a Euclidean modulo — `%`
    on the negative indices before the first beat would have dropped every
    extended bar line). Dimmer than the track's own lines (downbeats 0.5,
    ticks 0.4), since nothing plays on them. `WaveformRenderer
    .forEachExtendedBeat`.
  - *Lead-in 2 s → 1 s.* `LOAD_LEAD_SECS` (dub-engine): a track loaded
    onto a turning record now starts one second before its start.
  - *A run-in groove in the lead-in.* Of three treatments drawn up (count-in
    arrow, faint wordmark, groove), Daniel picked the groove: faint diagonal
    hatch over the strip before the track's first frame, fixed to the record
    so it scrolls with it. Drawn in the beat-grid pass with a new angled
    primitive (`appendDiagonalStrip`; the fragment shader's analytic edge
    holds at any angle). Spacing 28 px, alpha 0.14 — by eye against the
    mock; a rig call.
  - *Jump to start.* A ⏮ button at the left of each deck column's overview,
    seeking to 0:00 (`OverviewJumpToStart`) — scrubbing to the very start
    was fiddly. Beside the overview, not in it: the overview's click-to-seek
    maps its whole width, and Prep's rip markers share that geometry. Not on
    a THRU deck (no track start) and not in Prep.
  To see on the rig: load onto a turning record and watch the groove and
  grid into the 1; the run-out past the end; the ⏮ on both decks.

- **Second office run, 2026-12-04 — the audio fell behind and never
  recovered (branch `feat/rig-coach-and-by-ear-fixes`, not
  back on the rig yet).** Daniel opened a web browser while Dub was
  running; the audio stalled and then lagged the visuals by seconds, THRU
  included, until he quit and relaunched. Root cause confirmed in code:
  `ThruSource::render_into` popped exactly one block per block and never
  drained a backlog, so a render-thread stall (the browser's CPU spike) left
  the input ring's banked samples as *permanent* latency — only a restart
  (which empties the ring) cleared it. Fixes, all TDD + `make ci` (1986
  tests), none heard on the rig yet:
  - **Thru/timecode stall resync.** `ThruSource` now skips the oldest excess
    when the ring fill passes a small target (`THRU_RESYNC_TARGET_BLOCKS`),
    and the timecode drain does the same past `TC_RESYNC_CEILING_FRAMES`
    (re-anchoring to the record's current position). The fill is paced by
    the device clock, not record speed, so the skip never fires in normal
    play — the drift suites (block-by-block feed) are unchanged.
  - **Device sample-rate-drift detector** (`AudioOutput/AudioInput::
    sample_rate_drifted`, pure `rate_drifted` tested): catches the one case
    the resync can't — another app renegotiating a shared device's rate,
    which mis-clocks the stream. A plain property read, no HAL callback.
    *Deliberately deferred as untestable-offline FFI:* a `ProcessorOverload`
    *callback* listener and auto-reopen (the resync + existing
    `overflow_count` already cover self-heal and glitch observability).
  - ~~**Waveform stops at the end of the track.**~~ *Taken out again
    2026-12-06 (below): the published playhead was pinned to
    `[0, track_len]`, on a misreading of "the waveform running even though
    the song was past the end". That was stale peaks drawn beyond the
    track; the pin froze the strip at 0:00 through the lead-in.*
  - **Key lock lets go on a run-down** (`kl_rundown` weight + `KL_RUNDOWN_
    GAIN`/`DECAY`). A motor-off/brake fills the weight and eases the hold
    toward the platter's own pitch across the full-hold zone, so it sounds
    like a record stopping, not the stretcher granulating (the "robot
    voice"); a slow fader ride stays below threshold and keeps holding.
    **The gain/decay are a by-ear call — needs Daniel's ears on the rig.**

- **Browser adjustments (2026-11-20, Daniel; uncommitted, built; he
  found the text size and its letter spacing right; library snapshot
  baselines NOT re-recorded).** The
  waveform zoom starts at 0.5× and is remembered
  (`dub.waveformZoomIndex`). The browser's text size is a setting,
  Preferences ▸ Library ▸ Text size, 12–24 pt, default 18 with 31 pt rows
  (was a fixed 14 / 28, "much smaller than in Traktor" — whose 14 and 21
  are not points). A click on a folder in another app's library lists
  every track under it (`imported_crate_tracks` walks down); only the
  arrow folds. No row-height setting and no shortcut for the size: the
  one setting is enough (Daniel, 2026-11-20).

- **Interfaces: a map set by hand can be sent in (2026-11-20, Daniel:
  "save the soundcards i connect so we can adapt them as preconfigured";
  uncommitted, built, not tried on an interface).** Dub already kept a
  hand-set routing per interface (FFI 87). New: Preferences ▸ Audio has
  **Copy map**, which puts the routing on the clipboard as a
  `devices.toml` entry; and an interface Dub knows only by an untested
  guess (the Traktor Audio 6) is no longer locked — the guess is where
  the pickers start. The Traktor Audio 6 went in as verified on
  2026-11-21 (decks on 3+4 and 5+6, read from the routing Daniel saved
  and played). **The DJM-250MK2 went in unverified on 2026-11-28**,
  before Daniel's first set on it: Pioneer's driver presents it as a
  Virtual device (8 in / 8 out), which the transport rule skips, so with
  the mixer plugged in Dub offered no interface at all. Its
  `devices.toml` entry lets it in, decks on 1+2 and 3+4 as Daniel set it
  up (`the_djm_250mk2_is_let_in_despite_its_virtual_transport`). The
  entry alone was not enough: `has_external_audio_interface`, which
  decides whether PERF is possible, skipped every non-external transport
  before reading the registry, so the app stayed in Prep on the built-in
  output with PERF greyed out. It now skips only built-in devices and
  applies the same rule as the device list (seen returning true with the
  mixer plugged in). Also seen: with the mixer's USB send not set to the
  phono control signal, inputs 1–4 are digital silence. Same day: Preferences ▸
  Audio sets the TA6's own Direct Thru and Phono switches per deck
  (`TraktorAudioBox`; NI's control panel is 32-bit and no longer runs).
  Read path tried on Daniel's box; the write is his to try.

- **The sticker holds (2026-11-24, uncommitted, not on the rig).** Daniel:
  juggling, the samples should stay where they sit on the record, and a
  skip must not move the track — "the whole point of relative mode".
  Audited with `dub-engine/tests/sticker_drift.rs` (his deck A scratch
  capture and Traktor take through the engine, plus a synthetic juggle on
  both vinyls). Found and fixed: the LFSR slicer re-learned a level change
  over 330 cycles, so the lock never came during a scratch (0 locks in
  10 s; out 22 ms behind) and short juggle phrases stacked to −64 ms;
  acquisition was forward-only, so a spin back never locked; Traktor MK1
  had no absolute decode at all (+1.2 ms a pass, unbounded) — xwax's defs
  lock 96.7 / 99.2 % of his 12-minute takes, LUTs shared across decks
  (32 MB a side); the heal's 4 ms deadband left the sticker up to 4 ms off
  (now a 0.5 s exponential pull, still capped at 1 %); a skip inside a
  scratch was healed toward the skipped groove for minutes (now whole-turn
  jumps move the anchor); the heal read the playhead a block early. Now:
  the real scratch comes out 0.3 ms off (median), juggles land within a
  millisecond on a typical pass, 4 ms at worst. **Not done:** a juggling
  capture on the rig, both vinyls; the relative path still under-reads a
  fast spin's travel ~0.7 % (the rate smoother's lag), which an unlocked
  spin back carries to the release; a dust tick still slows the deck for
  a moment (~3 ms, healed within a second). Until the entry below, the app
  read Serato vinyl only (every path attached `TimecodeInputConfig::default()`,
  hardwired to `SeratoCv02`), so the Traktor half reached the app only with it.

- **Calibration names the record (2026-11-24, uncommitted, not on the rig).**
  Daniel: detect the vinyl at calibration, 33 and 45 both, no runtime
  switching, and show each deck's result. Each TC deck now builds a decoder
  per format at attach (LUTs shared, 64 MB for Traktor) and, while
  calibrating, names Serato / Traktor MK1 / MK2 at 33⅓ or 45 from a second of
  steady carrier plus which position code locked (`dub_timecode::detect`,
  `TimecodeInput::probe_vinyl`), then swaps that decoder in with its speed
  set. Whitening, the zero anchor and the wobble fit wait for the name. At 45
  the decoder reads 1.35× as unity (long-lag and band-pass where they were
  tuned); positions are track time, the skip rule's turn is 1.333 s, the
  wobble fit stays in groove time. The SIGNAL panel has a VINYL row (`SERATO ·
  33`, then *Position · the sticker holds* or *Speed only · no sticker hold*)
  and the calibration bar says `CALIBRATING · TRAKTOR MK1 · 45`. The PRD's
  Preferences RPM override is dropped (§5.4.1). FFI 96. Tests: all six records
  and speeds named and playing at unity through `drive()`, MK1 at 45 −6 %
  told from MK2 at 33⅓ by its code, same-record recalibration untouched,
  detection allocation-free (it wasn't: `detect` collected a `Vec`), an engine
  test of MK1 at 45 +2 % moving the track 1.02 s a second. **Not done:** the
  rig — Phase into the SL3 on line (as recorded, it should read `TRAKTOR MK2 ·
  33 · Speed only`), then Traktor vinyl at 33 and 45; a 33↔45 switch mid-set
  plays 35 % off until CALIBRATE, as agreed.

- **Phase measured against the record under it (2026-11-24).** Daniel
  remembered Phase on Traktor as "it worked but it was always off". The
  Phase remote on a control record, the needle on it into deck A, the
  receiver into deck B, recorded together (`tests/phase_drift.rs`; the
  takes are in `testdata/timecode/full/`, not in git). Neither mode sends a
  position code (Serato mode: a flat 1 kHz; Traktor mode: a flat 2.5 kHz).
  Phase is the record's motion **8 ms late** (Serato mode, correlation
  0.9998) or **10 ms** (Traktor mode, 0.998). **Serato mode reads 0.56 %
  fast**, 5.6 ms of drift a second, beyond the zero anchor's ±0.4 % guard;
  Traktor mode reads true. **Phase's own count**, its tone's cycles counted:
  in the clean Serato-mode take, its 0.56 % taken out, it came back within
  3 ms of the record after 229 s of juggling and backspins, while the
  engine adding up speed lost 66 ms more. So "always off" was the speed
  error plus the software adding up speed, not Phase's sensing.
  **Corrected the same day:** the Traktor-mode take broke 143 times in the
  input stream (a build ran beside it; the fault detector, now gated on a
  strong carrier, had also fired at scratch turnarounds), and each break
  re-zeroed the count against the record — its "±2 ms" and "1.2 ms" were
  the harness, not Phase; the harness now flags faults inside the measured
  stretch. **The clean Traktor-mode take (2026-11-25,**
  `phase-vs-traktor-1125-traktor-mode-4ch.wav`, nothing else running, faults
  only in the first 2 s): 11 ms late (0.993), speed true to 0.01 %, the
  count within 7 ms over the last 105 s of steady play, but two minutes of
  juggling moved it +80 ms (+91 at the end; the engine adding up speed
  ended −16). The gain sits where the record's code goes unread (stops,
  turnarounds, hand on the record); Phase never passed 5×, so the 2.5 kHz
  carrier didn't run out of room. Unsettled: Phase in Traktor mode, or the
  remote, loose on the label (no magnet yet) and knocked once in the take,
  shifting at hard stops. Daniel: the remote was as loose in the Serato-mode
  take, which held. **So Serato mode it is (2026-11-25, uncommitted):** a
  deck that names Phase on a Serato carrier reads it 0.564 % slower
  (`Decoder::set_carrier_scale`, `PHASE_SERATO_MODE_FAST`). On the Serato
  take the engine's count now ends −1.9 ms after 229 s of juggling (it was
  +510), and the panel asks Traktor-mode Phase for *Set Phase Manager to
  Serato*. The 1.00564 was fitted on that same take, so a second
  Serato-mode take, out of sample, is owed. **Built the same day (uncommitted, not on
  the rig): Preferences ▸ Beta ▸ Count Phase's signal** (a new Beta tab,
  setup steps beside the switch; `site/hardware.mdx#mwm-phase-beta`).
  Calibration names a flat, codeless carrier **PHASE** (level spread under
  0.3 %), and with the switch on the decoder counts its cycles on the raw
  input (counted after the 120 Hz high-pass it lost a third of a cycle at
  every pass through zero) and the engine drives the deck from the count's
  deltas. Synthetic juggle: within 0.2 ms of the sticker over 16 passes,
  against 12–15 ms adding up speed. Calibration names Phase in
  Serato mode PHASE with no code (`real_records_are_named_at_calibration`,
  an excerpt of the take's deck B), though a bare `Decoder::with_absolute`
  left running on that tone reports locks at confidence ≥ 0.9 now and
  then: not chased. **Counting real vinyl** (Daniel asked; measured, not
  built): against the record's own code, −3 / −21 ms over 310 s of steady
  play with fader moves (adding up speed +37 / +85) and +36 ms over the
  juggling take (+106). About three times better than speed for MK2, but
  it loses whole cycles to dust ticks (deck A's error moves in exact
  1.0 ms steps) and more at stops, so no sticker hold; a tick filter would
  need an MK2 recording, which we don't have. FFI 96 (`set_phase_counting`,
  `DeckTelemetry.vinyl_synthetic` / `vinyl_counted`). **Not done:** played
  in the app; a flat battery or lost radio link untested. The Traktor take first looked like the
  MK1 decoder relocking 0.35 s off; it was the input stream dropping audio
  while a build ran beside the capture (both decks' carriers broke at the
  same instants), and the harness now takes such faults out.
- **The SIGNAL drawer opens for calibration (Daniel, 2026-11-25,
  uncommitted, not on the rig).** A TC deck's first calibration of the
  session opens its drawer by itself; once calibrated and LOCKED for 1.5 s
  it slides away to its tab. It stays while something wants fixing (no
  input, a weak side, Phase uncounted or in Traktor mode; MK2's speed only
  asks nothing), never opens by itself again that session, and the DJ's
  click or × ends all of it (`SignalDrawer`, held by the model so Prep
  doesn't reset it). The bar that covered the track overview while a deck
  measured is gone; the panel's calibration line has the bar and the
  percent beside **CALIBRATE**, a refusal fills it red, and a closed tab
  fills as the deck measures. The drawer now slides as one piece on an
  offset (it was a width animated from zero, re-laid out every frame) and
  its content leaves the tree once it has slid away. Prep's header line
  stays: there is no drawer there. First try in the app (2026-11-26) found
  two layout bugs, both fixed with a layout test each: shut, the tab slid
  off the screen (the panel's width hung on a `Group`, which went with its
  content); and open, the panel needed 490 pt of a 438 pt deck pane, so it
  stretched its deck row and pushed the other deck down. The drawer is an
  `.overlay` on the pane now, and the scope gives way when the pane is
  short. Swift suite green (426 + 2).

- **A launch page (Daniel, 2026-11-26, a draft), on branch `feat/website`
  since 2026-11-28** (one commit on `9d88a4b`, not pushed): it grows there
  and merges into main to launch, because `pages.yml` deploys from main.
  `website/`:
  one hand-written page (`index.html`, `style.css`, no build step, no kit)
  for DJs and the press. The first draft followed the taste skill and read
  as a SaaS page; Daniel kept the look and had the words, pictures and
  structure redone around who it is for: bring your rig and your crates,
  then turntablists (the sticker holds), sound systems (siren, Echo Out,
  THRU) and collectors (rip), the mixer stance, an honest status, download,
  press. Dub's own colours, real screenshots, the SIGNAL panel, THRU deck
  and siren as live HTML. Marked placeholders stand where the film, a
  juggle clip, a rig photo, Daniel's story, the press kit and a contact go.
  Deploys by `.github/workflows/pages.yml` for `website/**` only; `ci.yml`
  ignores `website/**`. Before launch: the placeholders, Pages switched on,
  a domain (canonical, absolute og:image), self-hosted fonts instead of
  Google Fonts, Impressum and Datenschutz, and the notarized build.

- **The deck header, mirrored and draggable (Daniel, 2026-11-26,
  uncommitted).** The readout row is one mirror: deck A's labels hang right
  and its key lock sits *before* the key, deck B's hang left with the lock
  after, so the key is as far from its lock on both (snapshot
  `readouts-both-decks`). The whole header, switch row to title, is the
  instant-double drag handle now, not the title and artist text alone, and
  it carries the library's `♪ Artist — Title` chip: the drag lies *behind*
  the header, so the switch, BPM's tap pad, STEADY and the key lock keep
  their presses (a drag source on the block made the lock inert,
  2026-09-22). Not tried with a mouse yet.

- **Phase on TC (2026-11-24, probe only).** Daniel's MWM Phase Essential,
  Phase Manager set to Serato, into the SL3 on line: both decks give a clean
  2.5 kHz quadrature sine (−9.4 dBFS, constant amplitude, so no position
  code). `decode-timecode --format traktor-mk2` reads +1.0002 at confidence
  1.0; as Serato it reads 2.5×. Captures:
  `testdata/timecode/full/phase-serato-1124-deck{A-line,B-probe}.wav`. On
  phono the receiver clips flat. Also found and fixed in `dub levels` /
  `dub capture`: `--channels 6` read only inputs 1–2, three times over, and
  kept a third of the frames — unmapped, the input unit fills the device's
  first stream only, so more than a pair now gets the identity channel map
  (not yet re-run on the SL 3; `--input-channels N,M` always worked). And a
  capture run in the background stopped at 0 frames, its empty stdin taken
  for Enter; end of input no longer stops it.

- **Turntable pitch read true (2026-11-21, uncommitted).** Daniel beatmatches
  by lining up the numbers, and found Traktor's steadier and truer at ±8 %.
  Measured on four captures of his rig against counted carrier cycles, then
  fixed in the decoder: the long-lag estimator gets the ellipse correction
  and the roundness gate is gone, and near playing speed the carrier is read
  through a band-pass that follows it (LESSONS, timecode). Serato vinyl and
  Traktor MK1 now both within 0.06 % across the fader on both decks (Serato
  was 0.15 %, Traktor 1.2 % with 3 % jumps). A value that rounds to zero prints `+0.0` (`PitchText`):
  the sign flipped on a resting platter. **Nudges, measured on the same captures:** a 0.1–0.35 % nudge was
  half shown 0.9 s after the platter. The display filter's noise band and
  confirm time are halved and its steady pole slowed to 2.0 s
  (`display_rate.rs`): half shown at 0.45 s, within 0.05 % at 0.2 s (was
  1.05 s), for the same digit flicker on a still fader. **Not done:** the left deck reading about 0.05 % high
  at the zero click on Serato vinyl, and Daniel's
  own check on the rig. **`dub capture` (2026-11-22):** it opened N
  channels and read the first pair, so `--input-channels 3,4,5,6` gave a
  four-channel header over stereo data and `--channels 6` could not be
  closed; it and `dub levels` now read every channel, through a 10 s
  ring. The four captures above were therefore made by two `dub capture`
  processes at once, and the **Serato take is faulty**: 722.08 s of
  audio in 717.83 s (+0.59 %, no overflow counted), with the carrier
  jumping phase in 512-frame steps for about a second every 38 s on both
  decks. The Traktor take beside it is 718.933 s in 718.927 s. Capture
  now warns when the two disagree by 0.1 %. **Fresh Serato take, one process,
  both decks (2026-11-22, `sl3-serato-1122-0844-*`):** 324.299 s in
  324.297 s. Bare decoder +0.004…+0.043 % on both decks; shown pitch
  with the first 3 s skipped −0.015…+0.055 % left, ±0.023 % right. The
  same 512-frame phase steps are there for 0.1 s at stream start and
  again at 1.05–1.7 s, on both decks, with audio repeated 16384 frames
  later — below our code (SL 3 driver or HAL). Replayed from the first sample the zero anchor
  averaged that glitch in and the left deck read 0.08 % low all take.
  **Fixed:** the zero capture is judged in 0.1 s slices and starts over
  when two differ by 0.2 % (`ZERO_ANCHOR_STEADY`), giving up after 15 s;
  same replay now −0.03…+0.04 % left, ±0.025 % right. Not tried in the
  app. Left at −5…−8 % reads 0.05 % above the rest: not chased.

- **Re-analyze gives Dub's grid (2026-11-22, uncommitted, FFI 94, not
  tried in the app).** *My Boo* (Ghost Town DJs): Traktor's 130.09
  slides 49 ms over the track; Daniel unlocked and re-analysed, Dub
  measured 130.07, stored it and kept showing Traktor's, because an
  imported grid outranked `auto` even unlocked. Re-analyze and Reset
  grid now go through `reanalyze_track`, whose grid takes the slot on
  an unlocked track; an unchanged import no longer takes it back
  (PRD-BEATS §4 table). Not done: his track still has the tap grid at
  130.09 active until he re-analyses it; a change of app order
  re-picks unlocked tracks.

- **The DJ's word on following, and an app's library hidden
  (2026-11-22, uncommitted, FFI 94, schema v13, built, not tried in the
  app).** *Beat grid ▸ Automatic / Follow the band / Even grid* on the
  library row's right-click and the deck BPM's, while the following grid
  is on and the grid unlocked (`tracks.grid_follow`,
  `follow_grid_always`, `set_deck_grid_follow`; PRD-BEATS). The drift
  mark now reads "The grid's tempo is slightly off … Re-analyze to
  correct it, or Lock grid to accept" (*My Boo* read as a case for
  following and was a tempo 0.018 BPM out). Right-click an app in the
  sidebar ▸ Hide … Library: its grids, keys and cues stay in use, its
  node and playlists go, and search leaves out tracks reachable only
  through it; Preferences ▸ Library ▸ Show in sidebar undoes it
  (Daniel: "i use itunes and want traktor beatgrids"). Not done: the
  FOLLOW / STEADY labels and icons on the deck are as they were; Swift
  tests and snapshots not run (the drift sentence and both BPM menus
  changed).

- **Search finds the record wherever it is (2026-11-22, uncommitted,
  FFI 94, built, not looked at in the app).** Daniel: "i think i want
  everywhere not just the current playlist". The search still narrows
  the list on screen, in its order; under a divider come the matches
  from the rest of the library (`search_anywhere`), and a line under
  the search field counts both ("3 in this list · 12 elsewhere").
  Traktor does this with Enter; here it needs no key. A column sort
  sorts within each group; crate drag-reorder is off while searching.
  No snapshot of the divider yet.

- **Loudness for tracks analysed before there was one (2026-11-22,
  uncommitted, FFI 94, not tried in the app).** Analysis runs once per
  track and measured no loudness before 2026-06-10: 31 tracks in
  Daniel's library were analysed, had none, and played at unity on
  every load; 14 carry a set-the-1 grid and 5 a lock, so Re-analyze was
  no cure. A deck load now measures the loudness alone for such a track
  (`loudness_prepare` / `measure_loudness` / `loudness_commit`,
  `backfill_track_loudness`), grid and lock untouched; the gain applies
  from the next load. "Night Shift - Bonanza" (2026-06-22, no loudness,
  no waveform) is unexplained and will be measured the same way.

- **The following grid on the band's pulse, and a STEADY switch
  (2026-11-20, Daniel: "tempo tracker i need to judge. please wire it in.
  i would want to try the transition way"; uncommitted, built, FFI 93,
  none of it heard or seen in the app yet).** Both are behind
  Preferences ▸ Alpha ▸ Following beat grid. The followed grid's lines
  are the pulse (`band_pulse`), with the hit chain deciding whether a
  track is followed and which side of the beat the lines are on; unlocked
  tracks are followed afresh at every load. **STEADY**, beside LOCK on a
  deck whose grid follows, holds the record to the band's own middle
  tempo while it is on (`dub_engine::steady`, `set_deck_steady`): the
  transition switch. Details and what is open in PRD-BEATS, "Wired in"
  and "Steadying". For Daniel to judge: whether the lines sit right
  (known weak: whole sections half a beat off on some tracks), and
  whether steadying sounds right and helps a mix. Not done: a key for
  STEADY in the key map; snapshot baselines for the deck row.

- **A click on a playlist: 670 ms → 150 ms (2026-11-20, Daniel:
  "Traktor clicking of the library is instant … can we get there?";
  uncommitted, built, measured with `LibraryBench` in a Release build on
  his library; library snapshot baselines NOT re-recorded and they will
  differ).** Median from the pick to the main thread at rest, over lists
  that fill the screen; the 2,183-track Apple Music node went 900 → 245.
  The library itself answered in 10–30 ms throughout, so all of it was
  the app:
  - `reloadData()` took every row view, a SwiftUI host per column, off
    the table and back: half a second. The table refills the rows it
    holds (`Coordinator.refillRows`).
  - The **folded filter bar** was kept current out of sight — five boxes
    given new rows and widths for every list: 290 ms. Folded, the boxes
    hold nothing (`boxFacets`); opening the bar fills them. Open, the bar
    costs about 70 ms a click.
  - The **sidebar's rows** were rebuilt and compared on every change to
    `LibraryView`'s state: 90 ms. Each is now a `SidebarNodeRow`,
    `Equatable`, skipped unless its own values moved.
  - The **cells**: 170 ms for some 340 SwiftUI hosts. A column that is a
    line of text is drawn by AppKit (`LibraryTextCellView` from
    `LibraryCellText`); BPM, rating, colour and the gutter stay SwiftUI
    and are skipped when they already show the value.
  - The **sort** went through `KeyPathComparator`: 175 ms for 2,183
    titles, 22 comparing the strings (`sortedByText`).
  Each list logs its phases (`category == "list"`), now from the pick
  and with the redraw split by phase. `open Dub.app --args
  -dubLibraryBench 1` clicks through nine lists by itself. What is left
  of the 150: ~35 ms before the rows land (the pick's own pass through
  the window), ~17 fetch, ~100 for SwiftUI's update, layout and drawing.
  Not done: the pick still fires on mouse-up (`onTapGesture`), which is
  a finger's 60–100 ms that Traktor's mouse-down does not spend; the
  filter bar when open; the 105 ms fetch of a 2,183-row list.

- **Four things from the 2026-11-19 session (Daniel; uncommitted, built,
  none tried in the app; Swift tests passed 2026-11-28).** The right
  deck's **LOCK** lit in its deck tint, teal, beside amber controls — it
  takes `DubColor.controlAccent` like every other control. **Quick
  Scratch** now drops an engaged echo-out, on its deck and on the deck the
  tune doubles to. The **phase meter** read every grid as one tempo and one
  anchor, so on a followed track the marker wandered with the band; it
  now reads the grid's own beats (`PhaseMeterInputs.followedBeats`,
  fetched once per grid generation). **Echo out keeps the master's time**
  when the other deck is the master and playing
  (`WaveformAppModel.echoOutTempo`).

- **Search looks in the list on screen (FFI 92, 2026-11-19, Daniel: with
  the Apple Music node selected, "searching for any song gives me 0
  results"; uncommitted, not checked on the rig).** Search went to the
  collection whatever was selected, and 2,540 of his 2,654 tracks are in
  other apps' libraries only. Now All Tracks searches the collection as
  before and every other list is narrowed to its rows the search matches
  (`DubLibrary::search_track_ids`), keeping the list's own order.
- **One analysis result no longer re-sorts the library list (2026-11-19,
  Daniel: "a lot of beachballs" while skipping through tracks;
  uncommitted, not checked on the rig).** The stall log had the main
  thread in `sortedRows` and `LibraryTrack.==` for 4.3 s and 3.7 s: each
  result re-sorted the whole view and compared it with the old one, and a
  load fires several. The changed row is now overwritten in place, or
  moved by a binary search when what it is sorted or filtered by changed
  (`LibraryView.repositionRow`). The Swift snapshot suite passed 2026-11-28.

- **The tempo a band keeps can be read (2026-11-19, Daniel: quantize the
  tracks whose tempo "is simply drifting", leave megamixes and real tempo
  changes in follow mode; uncommitted, a library function only — the app
  does not call it yet).** The followed beats could not carry that
  decision: on tracks locked in Traktor *and* at Dub's tempo they read a
  four-bar tempo spread of 2.6 %, the same as on unlocked ones. `band_pulse`
  (`dub-bpm/src/pulse.rs`) reads the tempo bar by bar instead, all bars
  chosen together. `tests/follow_corpus.rs` is its benchmark: locked
  Traktor tracks as they are, and bent ±1 % by the new stretcher. Outside
  the first and last 20 s, 91 % of steady tracks never read more than
  0.5 % off (follow's chain: 31 %) and 87 % of drifting ones (27 %).
  Over the library (2,547 tracks, body of each): Traktor-locked tracks
  swing 0.19 % at the median, unlocked 1.94 %. **Not done:** which of beat
  and off-beat the pulse sits on is a guess (more onset wins); a rule for
  "one tempo that wanders" against "changes tempo" (bands move 1–2 %
  within a few bars, so slowness is not the test — a held step is);
  follow mode still draws the old chain; nothing is stretched.

- **Key lock has a new stretcher (2026-11-19, Daniel: steadying a band's
  tempo "first needs a good key lock"; uncommitted, not on the rig, not
  judged by ear yet).** Measuring the M14 WSOLA found four faults: sub notes
  under 48 Hz followed the platter (133 cents sharp at +8 %), drum hits
  wandered up to 11 ms with some doubled, the record lost 5 dB at 12–16 kHz
  because the deck interpolated it twice, and a locked deck played ~10 ms
  ahead of its own playhead. `SpliceStretcher` replaces it in the deck: the
  record copied untouched, joined before hits and where it repeats, bass and
  the rest apart (PRD §6.1.1 has the table). No FFI change. `WsolaStretcher`
  stays for `dub stretch-bench` only — delete it once the new one has been
  heard on the rig. Listening pairs were rendered for Daniel (reggae,
  dubstep, dnb, funk at ±6 %); he heard less bass in the new one, most on
  the dnb track, and it measured 0.3–1.7 dB short below 170 Hz — fixed the
  same day with a steep bass split at 150 Hz (now within 0.2 dB on those
  four), not yet re-heard. Next on this path: straightening a
  variable-tempo track to its grid, which should render offline through
  this same stretcher, one ratio per beat, so the result scratches and
  reverses like any other track.

- **Tempo is read inside one octave; the rule pile is gone (FFI 91,
  2026-11-19, Daniel: "the quality of analysis is pretty poor").** Scored
  against his 1,758 locked Traktor grids the detector got 62.4 % of tempos:
  a reggae rule threw the right tempo away on every untagged
  four-on-the-floor song (128 → 85.3), dubstep was told to prefer 70, and
  a prior penalised anything under 95. All of it is removed. A song is now
  read in its genre family's octave (`OctaveProfile::tempo_octave`: reggae
  and dub 60–120, hip-hop 68–136, dancehall 75–150, house / garage / grime
  / dubstep 88–176, drum & bass 100–200), else in the DJ's **tempo range**
  (Preferences ▸ Library ▸ Tempo, 78–156 to start; `library_settings`, no
  schema change). **96.3 %** on the same songs; the 94-song fixture set
  reads 4 known misses, its expectations corrected from Traktor (eight
  were the old detector's own four-thirds). `tests/traktor_grid_corpus.rs`
  is the benchmark, path-gated on a manifest written from the library.
  Songs already analysed keep their grid until re-analysed. Account:
  `BPM-DETECTOR-V2-INVESTIGATION.md` §8; contract: PRD-BEATS §6.0.
  Thru decks don't follow the tempo range yet.
- **Grids on the off-beat are moved onto the beat (2026-11-19, Daniel:
  "the grid sits on the actual beat and not half a beat off").**
  `move_off_the_off_beat`: when the song's first sound falls half a beat
  from the lines and the off-beat is the louder, the grid moves half a
  beat. Against the locked Traktor grids: 105 → 58 half a beat out, lines
  within 25 ms 84.7 % → 87.0 %. Whole-song cues (kick band, several bands
  at once, kick edges, kick/snare alternation) were measured first and
  separate nothing. About 30 of the 58 left are songs where Traktor's own
  lines sit off the low end.
- **A tap on a playing deck picks the beat; the song places the lines
  (FFI 91, 2026-11-19, Daniel).** `setBarPhase(playing:)`. Playing: the
  tap says which beat is the 1 and which run of hits is the beat, and
  `fit_grid_at_playing_tap` fits the whole song — the same lines however
  early, late or far along the tap fell, and the way to put an off-beat
  grid right. Stopped: unchanged, the exact kick under the playhead. It
  used to hang the grid on the loudest hit within 60 ms of a tap made by
  ear. **To check on the rig:** tap the 1 on a playing deck, a few times,
  on a locked-quality house track and on a reggae one. **Corrected the
  same day** (Daniel, on *Hey Ya*: "it always jumps to the next half
  beat"): it took the strongest run of onsets in reach and landed 215 ms
  from the tap, on the strums. It now takes the hit the tap is *by*, and
  a hit is where the waveform's level jumps, not what the onset function
  counts; his two logged taps replay to 20 and 26 ms from the tap
  (`tests/hey_ya_playing_tap.rs`).
- **The drift warning starts at 8 ms a minute (2026-11-19, Daniel on
  *Hey Ya*: "it says may drift over a long mix but i find the grid
  perfect").** It fired at 3, on a reading too scattered for that: 28 %
  of the grids he locked in Traktor would have carried it. The drift is
  now read as a median over pairs of hits and marked from 8
  (`GridQuality::drifts`; PRD-BEATS §5.3): 7.0 % of locked grids, 92.3 %
  of a 12 ms/min drift. Stored readings are the old kind until a song is
  re-analysed or its 1 is set again; *Hey Ya*'s stored 5.6 is under the
  new limit either way. The Swift snapshot suite passed 2026-11-28 with
  the baselines unchanged (the fixtures that draw the mark moved from 5
  to 12 so the pictures would not change).
- **Tap tempo: the taps are a hint (FFI 91, 2026-11-19, Daniel: "the dj
  always taps wrong, he's never as accurate as the transients").** 3+ taps
  on a playing deck now tell Dub roughly how fast and roughly where; the
  track's own tempo is found within ±12 % of the tapped one and the whole
  track places the lines (`analyze_beat_grid_from_taps`;
  `installBeatGridFromTaps`). His logged 118–121 on a 129 song committed
  121; it now gives 129. Simulated on the 1,767 locked songs (tempo 8 %
  out, tap 35 ms late): 94.3 % come back within 0.05 BPM of Traktor,
  85.9 % with their lines within 25 ms. The tempo is read from the taps'
  playhead positions, so the pitch no longer comes into it — the
  wall-clock rate it used was the sounding tempo, right only at zero
  pitch. A track with no tempo of its own keeps the tapped one.
  **To check on the rig:** tap a track Dub read wrong, roughly, with the
  pitch well off zero.

- **Window dots in full screen (2026-11-18, Daniel).** With the menu bar
  kept away, macOS's window buttons go too, so `WindowDots` puts three at
  the left of the status strip, Serato-style, in full screen only
  (`FullScreenState`, set by the window delegate): left → the quit page,
  middle (minimise) disabled, right → window mode. Dub greys at rest,
  macOS red / green with glyphs on hover; the disabled one stays grey.

- **⌘Q asks first (2026-11-18, Daniel).** `QuitGuard`: ⌘Q, the Dock's Quit
  and the window's close button cover the surface with a full-window
  "Quit Dub?" page (after Serato's); only a click on Quit quits (no key,
  Daniel: a stray ⏎ must not end a set), Esc goes back to the decks, and every other key is swallowed so nothing fires behind it.
  Logout / restart / shutdown (a quit event with `kAEQuitReason`) and the
  XCTest host are never held up.

- **Full screen keeps the menu bar away (2026-11-18, Daniel).** Like
  Serato's: `window(_:willUseFullScreenPresentationOptions:)` returns
  `.hideMenuBar` + `.hideDock` instead of the auto-hide pair, so the
  pointer at the screen edge reveals nothing. Preferences ▸ Decks ▸
  Screen, on by default (`dub.fullScreenHidesMenuBar`); toggling it while
  full screen applies at once via `NSApp.presentationOptions`.

- **Serato 4 / 5's library (2026-11-18, Daniel).** New `serato_sqlite.rs`
  reads a copy of `~/Library/Application Support/Serato/Library/master.sqlite`
  (never Serato's own file): tracks of the `Serato Library` space through the
  Serato 3 per-track path (so grids, cues and loops still come from GEOB),
  and the crate tree in Serato's order, smart crates skipped. `import_serato`
  takes the file or a folder holding it; discovery picks whichever of
  `database V2` / `master.sqlite` Serato wrote last. No FFI or schema change.

- **Apple Music, choosable and reloadable (2026-11-18, Daniel).** Preferences ▸
  Library ▸ Apple Music has **Choose…** / **Default** (`dub.itunesLibraryPath`;
  nil = the default discovery), and the sidebar's Import ▸ iTunes
  Library.xml… picks the followed library too while the source is on.
  Read at launch and on the Apple Music node's right-click **Reload Apple
  Music Library** only; a background file watch was built and taken out
  again (Daniel: less pressure on the app). The import now retires
  `itunes` metadata rows for tracks the XML no longer lists
  (`imported_at = 0`; the per-source list and count skip them), so the
  node shows the current library, not every library ever read. A track
  on an offline drive is never retired; no schema bump, no FFI change.
- **Libraries from another Mac (2026-11-18, Daniel).** An XML from an old
  account names `/Users/dj/…`; Daniel's 2,186 tracks were 0 found as
  written. `dub-library/src/relocate.rs`: a missing `/Users/<name>/rest`
  is retried as `$HOME/rest` and taken only if that file exists. Every
  absolute-path importer (iTunes, Traktor, rekordbox, Serato 4) and
  Serato 3's volume-relative `pfil` go through it. His real XML: 2,184
  found, 2 genuinely absent.
- **Apple Music tracks: genre, BPM, comment (2026-11-18, Daniel).** SOSA UK
  "The Wave" (Apple Music: House, 132) analysed at 88: the octave profile
  read the genre from the `id3` row only, and a track read from Apple
  Music has none, so it fell to Default. `track_id3_genre` now takes the
  file's tag first, else any library's (`dub diagnose --profile house`:
  132 at 0.84 vs 88 at 0.73). The BPM column shows a DJ library's BPM
  (`sr`/`rb`/`tr`/`it`, never `i3`) until there is an active grid, and
  the iTunes reader now keeps `Comments` and `Track Number`. Tracks
  already analysed wrongly need Re-analyze; nothing reruns on its own.
  The deck header's key also fills in when the first analysis lands on a
  track already loaded (`showKeyOnLoadedDecks`), not only on the next load.
- **Traktor's grid and cues from inside the file (schema v12, 2026-11-18,
  Daniel).** Traktor writes a `TRAKTOR4` ID3 frame into every file it
  plays; 2,167 of Daniel's 2,171 MP3s carry one while the collection
  itself stayed on another Mac. `dub-library/src/traktor_tag.rs` reads it
  (format in LIBRARY-FORMATS.md) on Apple Music and folder imports, once
  per file version (`track_files.tags_read_mtime`): 2,156 grids and 287
  cues from his XML, ~20 s the first time, ~4 s a reload. Found on the
  way: Traktor's MP3 timeline is one frame (26 ms) later than Dub's on
  files with an encoder header frame, and the NML import had the same
  offset; `mp3_frames.rs` now corrects both (median vs his taps +27.4 ms
  → +1.4 ms). No FFI change. Open: a fuzz target for the frame parser.
  Serato's GEOBs ride the same pass (1,642 of his files): Serato's MP3
  timeline is the header frame *minus* the 529-sample decoder delay, which
  the Serato library import had never corrected either; corrected grids
  agree with Traktor's to −3.4 ms median over 1,456 files (was +11.4 /
  −16.9). A Serato library already imported moves on its next import.
  Grid locks come along (Traktor `LOCK` / `SYNC/LOCK`, Serato `BPMLOCK`;
  PRD-BEATS §4.4): Dub locks when that grid arrives or changes and is the
  active one, and a lock over an imported grid no longer blocks the first
  analysis. Serato is written before Traktor so Traktor's lock can't pin
  Serato's grid. His library: 390 tracks arrive locked (Traktor locked
  ~1,775, but Serato's unlocked grid outranks it on most).
- **Which app comes first (FFI 90, schema v12; 2026-11-18, Daniel).**
  Preferences ▸ Library orders Serato / rekordbox / Traktor
  (`Library::import_order`, kept in `library_settings`); the order ranks
  grids, keys and pad cues and the rekordbox export's cue set (was the
  fixed `CUE_SOURCE_ORDER`, now gone). Setting it re-picks every track
  whose active grid / key is an app's, skipping locked grids; a grid its
  app locked (`track_beatgrids.source_locked`) brings the lock when it
  takes over. user_tap / user keys / mixedinkey still outrank every app.
- **The ⚠ compares the grid in use with Dub's analysis (2026-11-18,
  Daniel: "a lot of imported and analysed grid disagree").** It compared
  every pair of grids, so with Serato and Traktor both read from the
  files 509 tracks lit up where the two apps disagreed with each other —
  a fraction of a beat on old hip-hop / breaks, either app the wrong one
  (16 sampled against `dub diagnose`). Now: active app grid vs `auto`
  only, never on a set-the-1 grid (PRD §8.3's wording). Live library:
  9 of 14 analysed tracks flagged, all genuine (Dub's pre-genre-fix 88s
  and two ¼-beat splits).
- **An app switched off counts for nothing (FFI 90; 2026-11-18, Daniel:
  "Serato disabled, the node still shows").** Preferences ▸ Library's
  switches now reach the library (`set_disabled_sources`, kept in
  `library_settings`): the node hides, the app's grids / keys / pad cues
  never take the slot (`SourcePrefs::grid_rank` → `None`), every track is
  re-picked (a locked one too when its active grid was that app's; the
  lock then follows the new grid's `source_locked`), and its metadata
  drops out of the row joins. Data stays stored: on again is instant.

- **The Matching smart crate (2026-11-17, Daniel).** Lists what mixes
  with the playing track (master deck, else any playing deck; kept when
  the decks stop): Camelot distance ≤ N steps (relative major/minor = 1)
  and BPM within ±X, nearest key then nearest tempo first. `CamelotKey`
  reads Camelot, musical and Open Key spellings. Window in Preferences ▸
  Library ▸ Matching (`MatchWindow`, defaults 1 step / ±3 BPM; Daniel
  asked for both to be prefs), plus two switches, both off by default:
  half / double time, and match the pitched tempo (track BPM × the
  deck's pitch, held until it moves 0.5 BPM so platter wobble doesn't
  rescan the library every poll; a lift keeps the last value). Scans the whole library off the main
  thread, only when the reference or window changes.
- **The loop row is mappable.** Each ladder length (`loop.size.<deck>.<n>`,
  pressing the running length exits, as the button does) and ÷2 / ×2
  (`loop.halve/double.<deck>`), per deck, no default keys.

**In alpha.5** (alpha.4 never went out; not on the rig yet):

- **Serato's ⌘ keys (2026-11-17, Daniel, from Serato's shortcut page).**
  Serato's "control" is ⌘ on a Mac, so instant doubles are `⌘⇧←`/`⌘⇧→`
  (were `⌃⇧`, which also fought macOS's Spaces), and `⌘⇧` + a cue key
  clears it as `⇧` does. Folders moved to `⌘←`/`⌘→`; plain `←`/`→` stay
  free (Daniel maps echo out there). The left-hand / right-hand letter
  keys stay ("I prefer the left right mode"); no default for key lock or
  INT play.

**Also in alpha.5, since alpha.3** (not on the rig yet):

- **A default keymap (2026-11-17, Daniel).** Replaces "no default keymap"
  (2026-09-15). Left hand deck A, right hand deck B: cues `1–5`/`6–0`
  (new per-deck `deckCue`; the master-deck `hotCue` stays for maps made
  before), tap `Q`/`P`, loop off `W`/`O`, echo `T`/`Y`, Quick Scratch
  `ASDF`/`HJKL`, samples `ZXCVBNM,`, load `⇧←`/`⇧→`, double onto a deck
  `⌃⇧←`/`⌃⇧→`, tracks `↑`/`↓`, `⌘F` search, sidebar `⌘⇧↑↓` and folders
  `⌘⇧←→` (new `sidebar` / `folder` actions). Space loads into the
  *empty* deck. A key now carries ⇧ ⌃ ⌥ as well as ⌘; an unclaimed ⇧/⌥
  falls back to the plain key as an argument. Tap the grid merged into
  Tap the BPM (Daniel): ⇧Q / ⌥Q halve / double deck A's track tempo, the
  BPM menu's ½ / 2×; the `grid.tap.*` ids parse to nothing. A key the DJ bound beats a
  default; `⌘,` can't be taken. To check on the rig: ⌃⇧ arrows vs
  macOS's Spaces shortcuts.

- **Welcome guide reworked (2026-11-17, Daniel).** Three stale pages
  (it said audio needs no setup; it offered only a folder import) became
  a setup checklist over the live rig: your rig (interface → Performance,
  none → Prep; one line of principles) · audio (the microphone permission
  before macOS asks; routing ready for a known box, `AudioRoutingSection`
  embedded for an unknown one) · signal check (a light per deck, green
  once timecode arrives — `DeckSignalCheck`) · music (Traktor / Serato /
  rekordbox / Apple Music found on this Mac, read-only; or a folder) ·
  keys (MAP and Preferences ▸ Keys; *bound now* read from the keymap, so
  default keys added later show up by themselves) · ready (INT · TC ·
  THRU, calibrate, the manual). Audio and signal appear in Performance
  only. A new interface does not reopen it (Daniel).

- **Keys for actions with no button (2026-11-17, Daniel).** Preferences ▸
  Keys maps what map mode cannot click (`DubKeymap.buttonless`): load
  into A / B / the deck not playing, instant doubles, Tap the grid **per
  deck** (was the master's — "per deck", Daniel; refused on a locked
  grid; merged into Tap the BPM later that day), loop off per deck, jump to search, next / previous track. Click
  the cap, press the key — the same store and capture as MAP. A browse
  key that types nothing (arrow, F-key) still fires from the search
  field and leaves it, so search → ↓ → Space needs no mouse. The tab now
  explains ⇧ / ⌥ as modifiers and ⌘ as part of the key. Closes the
  "unreachable actions" item. The old `grid.tap` id parses to nothing;
  nothing could bind it.

- **Tap the BPM, on every deck (2026-11-16, Daniel).** The Performance
  column's track BPM is the Prep header's tap pad now — 1–2 taps set the
  1, 3+ re-take the tempo, a locked grid takes none and wears a padlock,
  and its right-click has 2× / ½ / Reset to auto / Lock grid. On THRU the
  first tap of a run is the record's 1: the renderer snaps it to the
  nearest followed beat (`PredictedBeats.snap`), rolls it forward look by
  look (`roll`, so the follower's drift never adds up) and draws a solid
  bar line every fourth beat. A THRU tempo takes three taps now, not
  two — two would turn a double-tap on the 1 into a tempo; the Space
  Echo's TAP still takes two. One mappable action for both,
  `.tapTempo(side)` ("Tap the BPM A"), id unchanged so old maps keep
  working.
- **"↝ usually:" is back where it was designed to be (2026-11-16,
  Daniel).** The M11d-history hint lived in the Prep header's
  remaining-only time row — a layout Prep never uses — so after the
  Performance column replaced the header band it showed nowhere. It now
  sits in the deck column's time row, between elapsed and remaining
  (title · artist, truncating first; click reveals it in the library),
  and is gone from Prep. **Preferences ▸ Decks ▸ Show what you usually
  play next**, on by default (`dub.historyHintEnabled`).
- **The loop row stays put under a press (2026-11-16, Daniel: "the
  clicked loop button moves to the right").** It re-centred on the
  engaged length, so pressing 1 slid the row to 1/4 · 1/2 · 1 · 2. Now a
  visible length engages where it is; only ÷2 / ×2 past an end moves the
  window, by one, and it stays there (`LoopEngine.window`).
- **The library sidebar folds (2026-11-16, Daniel).** Every section
  heading folds its section; imported sources fold as before; folders
  inside a source (Apple Music playlist folders, Traktor folders) fold
  too and **start folded**; an empty folder's row folds on a click.
  All of it persists (`SidebarFolding`, `librarySidebarFolding`), folders
  keyed by source + name path so a rescan keeps them.
- **One ⚠ in the BPM column, never two (2026-11-16, Daniel).** A grid
  disagreement and a drift warning drew two near-identical triangles side
  by side. Now one mark, amber for a disagreement and orange for drift
  alone, its tooltip listing each (`LibraryCellFormat.bpmIssues`); the
  padlock stays its own glyph.
- **Imported hot cues on the pads (FFI 88, schema v10; 2026-11-16,
  Daniel).** Serato / rekordbox / Traktor cues were imported but the pads
  showed user cues only. Now the pads show the DJ's own cues, else one
  import's set in the beat-grid order (Serato > rekordbox > Traktor —
  `Library::pad_cues`), and the HOTCUE heading says **FROM TRAKTOR**.
  The first set / clear / label on such a track copies that set to
  `user` rows and records it in `track_cue_takeover`, so edits land on
  what the DJ sees and a re-import never overrides them. The rekordbox
  export now picks its cue source by the same order (it took the source
  with the most cues). **Preferences ▸ Library** explains the order.
  To check on the rig: Traktor cue positions against Dub's decode on
  MP3s (encoder-delay handling can differ between apps).
- **The following grid is saved (FFI 89, schema v11; 2026-11-16,
  Daniel).** It was recomputed on every load and never kept, so the
  library could not show it and a lock could not keep it. Now the deck
  saves the band-followed beats to `track_tempo_maps` with the even grid
  they came from; a load reuses them while that grid stands and always on
  a locked track. A moving grid's BPM is `DubColor.gridMoving` (cyan) in
  the library and on the deck, and its padlock too once locked — moving,
  accepted. A grid edit on a following deck follows the band again
  instead of flattening it (`DubEngine::refollow`), and tap / nudge saves
  write the even grid's anchor and phase (`BeatGrid.even_*`), not the
  band's first beat. `kind` leaves room for time-stretched tracks, which
  will get their own colour.

**The faults of the 2026-12-23 review, second half (2026-12-26, FFI 108,
schema 14; none of it on the rig yet).** Keys (PRD §8.3.2: 17 → 57 % Traktor's
key; about 900 old ones renewed while nothing plays); mono files 3 dB too
loud; MP3s with no length cut short; a tapped 1 overwritten by a running
analysis; loops missing from the rekordbox export; the screen going to sleep;
a jump of the needle leaves the music where it is (PRD §5.4.3); a limiter on
each deck's way out; Echo Out's laps and a loop let go in its join without a
click; a hum on THRU is no record; an interface left at a big buffer is asked
for 512 frames. **Left of that list:** file names in another Unicode form,
the pitch readout at 96 / 192 kHz, the window waiting while audio stops, beat
lines waiting for the whole file, m4a cues from Traktor (needs such a file),
both channels inverted (needs such an interface).

**The pitch shown is the true speed (Daniel, 2026-12-27; PRD §5.4.5, not on
the rig yet).** The zero anchor is gone (`anchor.rs` deleted): a deck that
turns fast with its fader at 0 says so. Checked on half of the first set, both
decks, 592 steady stretches of four turns: the number shown against how far
the position code went is off by 0.008 % (A) and 0.003 % (B), the same at
every pitch. At 0 deck A really runs +0.075 %, deck B +0.009 %.

**How much filtering is left between needle and ear / screen (Daniel's
question, 2026-12-27; measured by switching each stage off on the first
set).** Sound, LOCK off: there was none. The deck went the distance the
position code went in each buffer, so the needle's own noise was in the speed:
a 1 kHz tone carried 0.10 % of flutter over 8 Hz on both decks (0.000 with
LOCK on). Since then, on Daniel's yes, `dub-engine/src/follow.rs` eases the
playhead onto the code: 0.02 %, never more than 0.25 ms from the record,
scratching included (PRD §5.4.3; not on the rig yet, to be judged by ear on
long held notes). Two dust pops in ten seconds of `steady-nominal` still make
the deck lurch for 5 ms; on the first set it is three in ten minutes, so they
are left. Reading the place inside a
carrier cycle off the phase instead of a counter: 0.10 -> 0.09 %, not worth it.
The numbers: `RateSmoother`'s 67 ms pole and the median of five are both
earning their keep. Pole off = 20–70 ms sooner, 6 -> 10 (B) and 37 -> 49 (A)
changes of the BPM's tenth a minute; median off = 21 ms sooner, 8 -> 13 wild
readings in 27 min. Without a position code (Traktor MK2, Phase uncounted)
the deck plays a whole buffer at its last chunk's speed; summing the chunks
without the pole halved the error under the hand (1.2 -> 0.5 ms, only ten
stretches): worth doing before MK2 is called good.

**Before v1.0, by Daniel's decision (2026-12-26):** updates (M23) and crash
reports (M25), PRD §12. **Crash reports are built and reach Sentry (2026-12-27,
`apple/Dub/Crash/`)**: organisation `dub-w0`, project `dub`, kept in the EU, the
address in `DubCrashReportsTo` in `apple/project.yml`. Tried with a Dub crashed
on purpose, from the crash to the page at Sentry: the functions arrive readable
and need no symbol upload. Sentry reads a town from the connection even with "do
not store IP addresses" on; a scrubbing rule on `$user.geo` in the project's
settings drops it, so a new project needs that rule too. A Debug build sends
only where `DUB_CRASH_REPORTS_TO` says. Sentry's own kit is deliberately not in
Dub: it sends by itself. Daniel applied for the open-source plan on 2026-12-27.

**Updates are built (2026-12-27, `apple/Dub/Updates/`), and need the
certificate.** Dub asks GitHub for the newest release 20 s after it starts and
once a day after that, never while there is music; a line in the status strip
leads to a page with the notes, **Download** and **Install and restart**. The new
app is unpacked beside the old one, has to carry the same team's Developer ID as
the running Dub (`AppSeal`) and the version GitHub named, then the two change
places in one rename and the old one goes to the Trash. A Dub without our
signature only leads to the download page, so **the first signed release still has
to be fetched by hand**. The certificate and the `dub-notary` profile are there since
2026-12-28: a full `make dist` was signed, notarized and stapled, and passed
`AppSeal`'s requirement. rc.1 is the first release with it. A Debug build asks by itself only at the address in
`DUB_UPDATES_FROM`, and there takes an app signed by nobody: that is how the whole
way was tried without a release (click to new Dub 1.2 s, the old one in the
Trash). The trial found what no test had: the new Dub was in place and the old
one stayed, because AppKit drops a quit without a word while a page is open over
the window (`QuitGuard.letGo`).

**DUB FX: one switch per box (2026-12-27, Daniel).** Bass Bin and Thunder Tank
went on at a press on their lamp, Seasick and Round Trip at a switch or the
lamp. All four have a switch with the lamp over it now, and a lamp only shows.

**A first start hung for 22 s (found and fixed 2026-12-27).** The samples Dub
comes with were laid in beside the first read of the DJ's other libraries,
and the crate list was then read on the main thread, which waited for the
whole import: one connection, one lock (`DubLibrary.inner`). Now 0.26 s at
most. Still open: whatever a DJ changes in the library during a first import
(a new crate, a track added to one) waits for it on the main thread.

## Waiting on the rig

**Confirmed by Daniel on the rig, 2026-11-15:** the SL3 plug-in freeze is
gone; the following beat grid works; the output meters look right; THRU
appears to work.

Built and tested, not yet tried on hardware:

- **Audio routing:** the SL 3 shows read-only with TEST on both decks;
  an unknown interface (borrow one) routes from the tab and starts two
  decks on the pairs picked.
- **The stage rescue:** INT, swap or fix the needle, ↻ under INT, wait
  for the green lamp, TC — the beat must not move.
- **The signal panel** (FFI 85), and whether a spent ECHO OUT reads
  **ECHO OUT** on the meter while the record plays on.
- **The siren's DSP fixes**, and two calls left for Daniel's ear: HK628
  release 10 → 25 ms, some harmonics on the pure-sine Sine.
- **The model split** (`ModelStores.swift`) and the **rip-review fixes**
  of 2026-09-24/25 (load refusal, the footer, the sleeve tracklist).

## Owed before v1: validate on the rig

`LESSONS.md` is explicit that timecode and vinyl behaviour are confirmed on
hardware.

0. ~~Timecode decode against real vinyl~~ — **done**: `testdata/timecode/`
   holds three SL 3 excerpts driving `real_vinyl_tests.rs`. Still uncovered
   there: a stalled platter, a mid-play lift, pitch extremes, and *both*
   Traktor formats. See that README.
1. **Loops under a real needle.** Loops, scratching and pitching behave on
   the rig (2026-09-22). Not tried: lifting the needle mid-loop, re-locking
   after a lift, key lock at a pitched platter.
2. **A rip end to end through the app.** Every gate is fitted against the
   three captures in `testdata/rip-baselines/` and replayed offline with
   `dub rip-tune`. The trim brackets, the Real Records node and re-split
   have never been driven on the rig with a record on the platter.

**The checklist is split by who can run it (2026-11-27, uncommitted).**
`RIG-CHECKLIST.md` tags every item `robot` (the agent drives the app),
`loop` (the agent plays a recorded take through the SL 3: AUX OUT → LEFT
DECK IN, LEFT DECK OUT → AUX IN) or `hands` (Daniel): 16 · 24 · 28. Nothing
has been run that way yet. ① **`DUB_DATA_DIR`** is the scratch library
(2026-11-27): set, the library, its waveform sidecars, rip sessions and the
grid-calibration log all live in that folder (`dub_library::paths`,
`DubDataDir.swift`), and the library footer reads SCRATCH LIBRARY. The
sidecars are why it is one folder and not just another database: they are
named by the database's row ids, so a second database in the default cache
would overwrite the first one's waveforms. Launched on it, the real
`library.sqlite` stayed untouched. ② `dub loopback` is built: a take out of
one pair of the interface sample for sample, another pair recorded, the
device's rate and buffer never changed (`AudioOutput::start_with_source`,
which shares `open_configured_output` with the engine's path). On
the SL 3 the same day, cabled AUX OUT → LEFT DECK IN → (deck A) → AUX IN:
a 10 s Serato take came back at −0.1 dB, correlation 0.999, and decoded as
the original; beside a running Dub it locked deck A, and a siren shot
routed to deck A arrived on AUX IN. No `loop` item has been run yet. It
reports where the take sits in the recording and at what level, not the
round-trip delay: the two streams start a few milliseconds apart and
nothing ties them to one clock yet, so a THRU latency figure needs the
callbacks' timestamps first.

**First `loop` results (2026-11-27, Debug build, scratch library):** 2.1, 2.6,
4.1, 0.10 and 5.1 pass, in `docs/rig-runs/2026-11-27-1430-9d88a4b-loop.md`.
The checks are `dub loop-check` / `dub echo-check` (`rig_check.rs`, tested on
synthetic loops and echoes), the drivers `make rig-drive` +
`scripts/rig/lib.sh`. Lessons from getting them wrong first: decode a take
before calling it steady (`testdata/timecode/README.md` maps the steady
stretches), time presses from the recording's start (`dub loopback` prints
it), and check for the lock screen — macOS reports Dub frontmost under it.

**Loop run (2026-11-27): 21 pass, 2 fail, 7.7 postponed** after a rerun on
the fixed build (`docs/rig-runs/2026-11-27-1430-9d88a4b-loop.md`, Debug
build, uncommitted). Fixed and rerun on the rig:
- **Engine-start freeze**: the start functions held `DubEngine.state` across
  the device open, so every screen getter waited seconds. Opens now run under
  `start_gate` only (`install_session`); no lock stall in the rerun.
- **REC opened the interface on the main thread**: now `startOnDeviceQueue`,
  shared with Performance.
- **The rip's pass-through played on the aux pair (1–2)** and fed back on the
  loop cabling; it now plays on deck A's outputs like THRU (Daniel: "same as
  thru"). 7.1 / 7.4 / 7.5 / 0.12 pass: auto-start, run-out stop and the split
  match `dub rip-tune` on the same side.
- **8.7, no tempo after a record change**: the needle landing in a loud side
  is one onset ~6× any in the music and held confidence down for up to a
  minute; the live listener now skips 0.5 s after the needle
  (`settle_secs`). 3 s to a tempo on the rig, was nothing for 38 s.

Fixed after the rerun, tested, seen in the app 2026-11-28:
- **The rip's Import froze Dub for 21.8 s**: `status` read the side's bounds
  through the session lock the encode holds. `status` / `segments` now answer
  from what was frozen at Import.
- **…and it no longer holds the library for the encode (2026-11-28).** The
  commit takes the library only to import a track, open and close its
  analysis, and remove a replaced one (`dub_rip::LibraryAccess`; the FFI's
  `SharedLibrary` locks per call). Encoding, tagging, analysing and the
  side archive run with the library free, so the browser reads it
  between tracks. `the_review_and_the_library_answer_while_a_commit_encodes`
  holds the library and requires a FLAC to appear; the old worker encoded
  nothing.

Open from it:
- **8.6**: the reggae intro reads 98.5 until the drums (~43 s; offline too):
  its onsets are a triplet figure with no beat in them, and no onset rule
  reads 131 out of it. The dnb side is set aside: Daniel is recording a
  better one (its snares repeat every 0.512 s — two beats of a 173 tune
  heard 35 % fast, as a 33 played at 45 would be, or a three-beat pattern
  at 175).
- **The SL 3 got stuck at the 2026-11-28 launch.** The rebuilt app's five
  tries at the input all failed (`'stop'`) behind the microphone prompt, and
  afterwards even `dub capture` hung; a replug cleared it and Dub connected
  by itself. What stuck it is open (the old build had quit with its engine
  running). Run file, "Rerun 2026-11-28". **Narrowed the same afternoon:**
  Dub opens the input only through `ensureInputPermission`, and a rebuilt
  app behind the prompt at 14:29 sat idle — `.notDetermined`, waiting on
  `requestAccess`, no device open (stack sample: main thread in its run
  loop, no HAL threads). So the morning's five tries must have come with
  macOS reporting `.authorized` (the grant of an earlier build) while the
  real access raised a new prompt and failed with `'stop'`. Which of those
  two states a rebuild lands in, and whether the failed starts are what
  stick the SL 3, is still open; a stable signing identity (Apple
  Development) would end both.
- **THRU decks read in 78–156** (the DJ's default octave) since 2026-11-19;
  Daniel's "80–160 if it helps" is already the case. What was left was the
  three-two family inside the octave, which Daniel wants gone ("the crowd
  doesn't mind pressing 2x … avoid the 1.5x"). **Built 2026-11-28:** near
  ties in that family are settled on the beat's duple hierarchy
  (`settle_three_two`). Read as a THRU deck reads, three-two readings of
  1,769 locked Traktor songs fell 54 → 21 (a minute in) and 70 → 34 (first
  20 s); the library's own analysis went 96.3 % → 97.4 % on tempo with
  placement and taps unchanged. Investigation §8.11. Not on the rig yet.
- **0.4**: SYNC follows deck A, tap included (Repeat at ¾ beat every time),
  but with deck B on DUB FX the deck row is cut short: deck A drops ~95 pt
  and loses TEMPO and ECHO OUT, the rack is cut below its knobs, so the
  `♩ A · <bpm>` line cannot be seen. Alpha. **Fixed 2026-11-28:** the
  deck region is cut to the columns' reported
  height and the rack reported none, so the region shrank to deck A's THRU
  column (392 pt) while the rack needs 561; the row grew to the rack and,
  centred, put deck A (561 − 392) / 2 ≈ 85 pt down. The rack reports its
  height now (`FxRackColumn`, `DeckColumnHeightKey`), the deck row is
  top-aligned, and the units sit 2 pt apart instead of 6 so the rack fits
  a 1440 × 900 window over the library's floor (`PerformanceLayoutTests`,
  two new tests, red before). The seven FX snapshots were re-recorded:
  the same units, closer. **Rerun on the rig 2026-11-28: PASS** (run file,
  "0.4 again"). Left from it: after a tap the echo's line read `♩ A ·
  133.1` beside the deck's `BPM · TAP 132.9` — SYNC moves only past a
  0.3 % change (`syncFxEcho`, for pitch rides) and the tap was 0.15 %.
  **Fixed the same day and seen in the app:** the DJ's own acts (a tap on
  the deck's BPM, ×2 / ½, back to the tracker, TAP on the unit) land
  exactly; the poll keeps the threshold (`FxRackControls.syncMovesRepeat`,
  `FxEchoSyncTests`). On the rig at 16:40, four taps → deck `BPM · TAP
  132.6`, echo `♩ A · 132.6` (run file, "7.7 and the echo line"). While the
  tracker settles by less than 0.3 % the line can still trail the deck's
  number (133.6 against 133.4 there).

Small ones from it, fixed 2026-11-28 and all four seen in the app the same
day (the empty-list arrow on an empty scratch library, every library source
off for that launch through the command line, with the unfinished rip of
2026-11-27 reopened from the banner: the arrow put the caret in the field,
no list opened, and one click on PREP went to Prep):
- **A genre typed on one rip row is offered on the others** before the
  library has it (`RipReviewPanelState.genres(for:)`; never the row's own,
  so the list does not move under the letters being typed).
- **Done lets go of deck A**, as Discard and PREP already did: after an
  import it held `side.raw`, a file the commit had replaced. The auto-close
  waits while the side is playing.
- **THRU and DUB FX no longer teach the pitch readout** (`dub-engine`,
  `the_pitch_readout_never_learns_a_thru_or_fx_input`): music decoded as a
  clean lock settled the wobble fit, so back on TC a silent deck read PITCH
  −100.76 % and Calibrating 80 %. What TC learned is held across a THRU visit.
- **The "PREP only ends the edit" click was an empty genre list**: the
  arrow of an `NSComboBox` with no items opens an invisible list that eats
  the next click. With nothing to list, the arrow now starts the edit.

**`make rig` reads the `hands` items aloud** (`dub rig-coach`, 2026-11-27):
one key per item at the decks, the run written to `docs/rig-runs/` after
every answer, stall dumps named on the item they landed in, an unfinished
run picked up. It parses the checklist, and a test fails if an item there
loses its tag. Driven through a pseudo-terminal here; not yet used in a
real session. **It records each item (2026-11-28):** `make rig` passes
`--record`, and the coach runs `dub capture` of every input of the
interface (6 on the SL 3) from the moment an item comes up to its answer,
into `testdata/rig-takes/<run>/<item>.wav` (gitignored), the take named in
the run file beside the verdict (`· take: …`). A child process, stopped
with a line on its stdin as Enter stops a capture and killed after 5 s if
it hangs. `dub loopback --take-channels 3,4` plays deck A's pair of such a
take back through the loop cable. Seen on the SL 3 through a
pseudo-terminal: two takes, 6 channels, no overflow. This is what turns
the one recorded hands session into `loop` items.

**`make rig-short`: one evening in place of the whole list (2026-12-28).** A
ticked item (`[x]`) is left out by the coach, a number behind the tag puts an item
into the short run at that place, and `(`dub …`)` in an item is run by the G key
(`stall-check --ladder`: four stumbles in about a minute). Driven through a
pseudo-terminal and the four stumbles on the built-in output; G on an SL 3 not yet.
Sections 7 and 9 are no longer recorded: a second program on the interface would
decide how it comes back.

**`make rig-walk`: the timecode items with no key to press (2026-12-28).** First run on the SL 3 the same day: all 23 steps in 12 minutes,
nothing failed (`docs/rig-runs/2026-12-28-1435-1de96df-hands.md`). `dub rig-walk` speaks 23 steps and
moves on when the records have done them: `rig_listen.rs` reads both decks'
timecode beside Dub (names the vinyl, follows swapped plugs), `rig_walk.rs`
holds the steps and the answers given on the platter (held still = yes, one
pull back = no; a scratch or a lifted needle is neither). A record that just
plays on is never a yes. Results land on the checklist's own items in the
same run file; one 4-channel take of the whole walk with a log of seconds.
Tested with generated carriers for all 23 steps and against two ten-minute
stretches of the set of 2026-11-28 (`--take`). A quick stop is a third of a second, so 0.2 s held
counts as yes. Section 0 of the checklist
is gone: HOLD, the Space Echo and the rack bar no longer exist, what was
left moved to sections 3, 5 and 9.

**A launch with an interface opens Performance again (2026-11-27,
uncommitted).** The PREP / REC override was saved in `dub.modeOverride` and
won at the next launch, so Dub opened in Prep with the SL 3 plugged in after
any rip or PREP visit. It lasts one session now, and the old key is removed
at launch. Reproduced and fixed in the app: `prep` saved, SL 3 plugged in →
the old build opened PREP, the new one PERF. Also fixed: the signal panel's
title read SIGNAL · DECK DECK A. While macOS's microphone prompt is up
(every rebuilt Debug app asks again), both decks read ENGINE STOPPED ·
open Preferences to pick an input, which points the wrong way. **Fixed
2026-11-28 and seen in the app:** the strip and both idle decks read
WAITING FOR MICROPHONE ACCESS, and deck A says to click Allow
(`awaitingInputPermission`, `MicrophoneWaitTests`).

**The DUB FX rack's by-ear items, measured offline (2026-11-28,
uncommitted).** `dub-engine/tests/fx_by_ear.rs` drives the channel the way
the app does (a send on deck A's pair, the deck on DUB FX, the command
handle) and measures what rig section 6 listened for: a click is a corner
sharper than the unit's own steady sound (never under a −60 dBFS step), a
zipper the same on a knob dragged at a drag's ~60 values a second. It
found, all red first, all fixed:
- **Every unit clicked on IN/OUT**: the rack switched in one sample (the
  Big Knob by 0.29 on a 0.25 send). A switch now fades over 5 ms
  (`RACK_FADE_SECS`, smoothstep).
- **The Space Echo replayed its tape** when switched back in (0.22 of the
  0.25 send, 8 s after the send stopped), and **a KICK pressed with the
  spring out thundered** the next time it went in. A unit coming in from
  out now starts clean (reset), as the siren's echo already did.
- **The selector clicked** (0.39): heads, the feedback tap and the onboard
  reverb now fade over 5 ms when it turns (`SELECTOR_FADE_SECS`).
- **Nine knobs zippered** (4–134× their held sound; Big Knob Q worst, then
  Intensity, whose steps were written onto the tape): echo volume,
  intensity, the onboard reverb, wow/flutter, spring wet and decay, phaser
  mix, depth and feedback now glide (`dub-dsp/src/glide.rs`, 4 ms).
Already clean: the Repeat sweep, the Big Knob's detents at Q 8, the KICK
every time. **For the ear, not changed:** a RUNAWAY settles after ~40 s at
1.0 (Long), 1.5 (Triple) and 1.9 (Triple + reverb) at the default echo
volume — bounded, but past full scale, so the interface clips it; Q 8 on a
detent near a note is up to +18 dB (the filter's own gain); and a KICK sits
about 28 dB under the send at the default wet. The app is not rebuilt with
these yet (a rebuild asks for the microphone again).

**Signing that keeps the microphone grant, wired, waiting on the
certificate (2026-11-28, uncommitted).** Every ad-hoc rebuild is a new app
to macOS, so the microphone prompt came back after each `make app` and
each Swift test run (three times this afternoon). `make app` and `make
snapshot` now sign with "Apple Development" when that certificate is in
the keychain and `DUB_TEAM_ID` is in `.env` (`.env.example` explains it),
and print which way they signed; without either they stay ad hoc, as
today. Checked with `make -n` both ways (the signed branch with a stand-in
identity, not built); not yet built signed, since no Apple Development
certificate exists here. Needs Daniel: Xcode ▸ Settings ▸ Accounts ▸ Manage
Certificates ▸ + Apple Development, then the team ID into `.env`. The
release path (`dist`) is unchanged: it re-signs with the Developer ID.

**The turntable motions through the loop, measured (2026-11-28,
uncommitted).** `dub timecode-gen` renders rig section 2's motions as
timecode (a lift and drop 60 s on, a hand stop, strokes at three times
unity, −8 / +8 %), and a Debug Dub started with `DUB_DRAW_LOG=<file>`
writes one line per drawn frame (`DrawLog.swift`) that `dub draw-check`
reads back. Saxon on deck A, TC, the file twice through the SL 3 loop:
- The deck holds through each lift and stop (the strip stops within a
  frame and stops drawing) and carries on at unity; nothing runs on.
- Steady play, at unity and held at −8 / +8 %: no step (worst 0.22 ms of
  track time unexplained), beat lines within 0.18 px, zoom within
  ±0.02 %.
- The zoom holds through both stops and both scratches, and glides to the
  fader's −8 / +8 % with a short lag, as `effectiveTimeAxisZoom` intends.
- The playhead traces the scratch strokes (±191 ms of groove) within 12 ms
  RMS, 22 ms at worst: the decoder's few ms of latency at three times
  unity.
The first run used the generator's test modulation depth and read the
deck +0.7 % fast, its zoom breathing 0.9 %; that was the signal, not Dub
(LESSONS, Timecode). Covers the `hands` items 2.4, 2.5 and 2.7 for how Dub
reacts; real vinyl's noise still needs the recorded session.

**The 150 ms stall on a click into a rip review field: macOS's password
AutoFill (2026-11-28, uncommitted, measured in the app).** Every click
into a title, artist or album field that took focus could freeze the
window ~150–200 ms (12 stall dumps filling one side's rows on 2026-11-27).
The dumps: `NSAutoFillHeuristicController
_showPasswordAutoFillIfNecessaryForView` asks the field for its
`nextValidKeyView`, and with no explicit key loop AppKit computes one
visually across the whole window, SwiftUI's view graph included. Not
SwiftUI focus (an AppKit field stalled the same way) and not a view body
(`DUB_PRINT_CHANGES`, below, showed none re-running). Dub registers
`NSAutoFillHeuristicControllerEnabled = false` at launch
(`DubAppDelegate.main`; registered, never written): clicks into the
review's text fields went from 2 of 4, 2 of 9 and 3 of 12 stalling to 0
of 18. Dub has no login for AutoFill to fill. **Debug aid kept:**
`DUB_PRINT_CHANGES=1` makes MainView, PerformanceView and the rip review
print what re-ran their body (`DebugTrace`, `_printChanges`); launch the
binary under `script -q -F out.txt …` to see it live.

**ECHO OUT no longer follows the master's grid (2026-11-28, uncommitted,
built into the Release for that night's set).** Daniel: "the echo out
follow the grid needs to go". The repeats keep the time they were thrown
at; the app no longer sends `echo_follow` (the 2026-11-22 glide onto the
master's beat), so the engine holds the delay. The tempo taken at the
press and the capture of the next beat are unchanged. The follow path
in the engine and FFI is left in place, unused.

**The standard dub siren (FFI 98, 2026-12-22, not heard in the
app or on the rig yet).** Daniel: the shots "sound quite different" from a
Benidub or a Rigsmith. They were modelled on the Rigsmith GS1, a gun-and-laser
box. The siren is now the held one (`dub-dsp/src/box_siren.rs`, five tones),
picked by ear from a listening bench against the old bank; it is within about
1 % of the take Daniel heard. Rifle Gun and Laser stay as lickshots; Alarm, Sine
and Siren left the bank.
- **Held**: a key sounds until it comes up, on the keyboard and the mouse;
  losing the app's focus lets go (`DeckLetGoSiren`, `KeyEventMonitorHost`).
  Key ids are positions, so a key mapped to the old first shot now plays Fall.
- **DUB is the only modifier** (Daniel), live while held: `siren_dub_macro`,
  anchored at 55 %.
- **The echo keeps to the beat, on by default** (it was an off-by-default
  preference of one beat): the nearest of ¼ to 2 beats to the knob's time.
- Left over: `SirenExpertPanel` and `set_siren_voice` can be deleted (F-37
  dropped). `docs/images/siren.png`, the performance pictures, the manual's
  and the website's siren (its own DSP copy) still show the old box.

**A dub snare and a new laser on the siren, and a real spring (FFI 99,
2026-12-23, heard on the listening bench, not on the rig yet).**
Rifle Gun was tinny and is gone. In its place a big dub snare
(`dub-dsp/src/dub_snare.rs`): Daniel liked all three, so Preferences ▸ FX picks
Roots, Fat (default) or Heavy, and plays the pick if no deck is running. The
laser (`laser.rs`) falls all the way and keeps firing on the beat while held.
- **The spring reverb is rebuilt** (`spring.rs`) from the published model of
  real tanks (Välimäki, Parker, Abel 2010); the old one was a small resonant
  box, up to 29 dB out on fixed notes in its tail. Same controls. The snare
  uses it, and so do the parked rack's Spring and Space Echo, not heard there.
- Space Echo, Big Knob and phaser are still the old DSP; only the parked rack
  uses them, and Daniel wants that whole section redone later.
- Key ids are positions, so a key mapped to Rifle Gun now plays the snare.

**The siren 3 dB quieter (2026-11-28, uncommitted, same Release).**
Daniel: "dub siren needs to be slightly quieter". One trim on the siren
bus, before the volume knob and the limiter (`SIREN_BUS_TRIM`, −3 dB): the
five shots now sit at −17 LUFS, 3 dB under the tracks, still matched to
each other (`siren_bank_shots_are_level_matched`, target moved with it).

## Open

- **The first set (2026-11-28, SL 3, 3 h 37 min, both decks) — worked:
  "no dropouts no sound issues" — and what its recording showed
  (2026-11-29, not committed, not heard on the rig yet).** The six inputs
  were recorded (`testdata/rig-takes/gig-2026-11-28/inputs.wav`, 15 GB,
  gitignored); `dub take-scan` maps it, `dub take-cut` lifts a stretch,
  `dub deck-replay` runs stretches through the real engine and writes
  what the deck did block by block. Every cue and scratch burst (252)
  and ten minutes of steady play with eleven fader moves were replayed.
  All numbers below are from that replay.
  - **Sticker: cueing and scratch-dropping "doesn't feel tight" (his
    biggest issue). Fixed in four places.** How far the track sat from
    the record in the 1.5 s after the last stroke of a burst, median /
    90th centile: deck A **63 ms / 559 ms → 0.3 / 1.3**, deck B 2.5 /
    101 → 0.2 / 1.2.
    1. *The decoder turned a back stroke round.* For 10–20 ms as a back
       stroke passes ~1.5× the stylus delivers the two channels 25°
       apart where 90° belong; lag-1 shrinks, the long-lag estimator was
       chosen, and past ±1.5× that one has wrapped: −1.52 read +1.48 at
       full confidence, ~63 ms a stroke. The long lag is now unwrapped
       onto the turn lag-1 names.
    2. *An overloaded input lost a spin back.* Past ~5.3× the SL 3's
       input pins one channel at full scale and the two arrive all but in
       phase (0.95 alike): the phasor read −3, 0, even forward, 60–700 ms
       gone per spin. A zero-crossing count now referees the phasor's
       speed, and through blocks that cannot say which way they turn
       (squashed flat or incoherent, with a carrier present) a fast
       platter keeps its direction, coasting up to 20 ms where a block
       gives no speed either.
    3. *The heal was 1 % whatever the hand did.* Each turnaround costs
       the relative path ~6 ms either way; at 1 % a burst walked 18–65 ms
       off and the tune dropped there. Outside a fader's speeds (0.5–1.5×)
       the heal now takes up to a fifth of the record's own motion with a
       40 ms time constant; inside them it is the 1 % it was.
    4. *Going backward the position read a carrier cycle low* (1 ms), and
       *a three-turn skid on a hard spin back* was past the two-turn skip
       limit, so 43 ms beside it stayed in the tune (twice in the set).
       Fixed; the limit is four turns.
    Still there: two bursts where the needle was moved without a lift
    (879 ms, 170 ms: re-anchored, as designed), and a spin back at 8×
    with 4,659 clipped samples (−197 ms).
  - **Deck A's needle skipped a groove 190 times in the set, deck B 4.**
    139 of them one turn back, during back-cueing. Dub kept the sticker
    through every one of one or two turns. Worth a look at deck A's
    tracking force / anti-skate / stylus.
  - **PITCH / BPM "filtering is still too strong … start from scratch".
    Rebuilt** (`display_rate.rs`, 1,067 lines → ~560 with its tests).
    He was right that it was built around a decoder that is gone: on
    deck B the record sat within ±0.02 % after a fader move while the old
    wobble tracker, having adapted through the move, wrote ±0.15 % onto
    the readout for seconds. Now: each whole turn is measured and its
    wobble kept only when the turn's mean agrees with the turn before,
    then a 5-block median, a 0.1 s pole and a 0.05 % dead band the value
    leaves outright. A fader move is half shown 85 ms after the record
    (171 before), 224 at worst (661); a 0.1 % nudge is on the readout in
    0.3 s (it eased in over 2 s). The cost: the tenths digit turns over
    38 times a minute on those takes where it was 24.
  - **A stopped record's PITCH blinked −95.5 %** (item 3 below): rumble
    and hum under a stopped needle decode as a carrier at a twentieth of
    the speed. The readout reads only a fader's speeds (0.5–1.5×) and
    holds what the fader last said. **And the deck no longer starts on
    it** (same day, not committed): replayed, a stopped deck B started
    and stopped 1,150 times in 30 s; a carrier now has to turn once (a
    millisecond of groove one way) before a deck starts, and both decks'
    stopped stretches start 0 times. What the carrier travelled meanwhile
    is handed to the deck, so `scratch_drift` B is where it was (+1.13
    ms a cycle).
  - **Key lock with the motor off: "robot voice"** (item 6 below).
    Fixed offline, not committed: the stretcher held the pitch down to a
    tenth of the speed. It now holds in full at 0.75–1.33×, glides to the
    platter's pitch by half speed (or double), and is bypassed beyond.
    To hear on the rig: motor off and the stop button with LOCK lit.
  - **A track loaded onto a turning record starts 2 s before its start**
    (Daniel, 2026-11-29; not committed, not seen in the app). On TC,
    driven, at a fader's speed; a stopped record loads at the start. To
    see on the rig: the strip during the lead, and the time readout
    below zero.
  - **Key lock is kept across launches, per deck** (Daniel, 2026-11-29;
    not committed, not tried in the app). `dub.keyLock.a` / `.b`, pushed
    into every freshly started engine (`syncKeyLock`) — which also
    mends an engine restarted mid-session coming up unlocked under a lit
    LOCK.

- **The timecode BPM jumps where a real record's reads steady (Daniel,
  2026-12-05): readout rebuilt 2026-12-21 on the whole set (top of this
  file). Deck A's cause is still open — physical, not the pitch centre.**
  Measured on the first set's recording (`dub deck-replay`, steady play,
  both decks, 1800–3600 s), nothing built.
  - *The platter is steady, as he said.* Averaged over one turn, deck B's
    rate holds to 0.007 % (sd), deck A's to 0.023 %.
  - *Inside a turn the groove is not.* Both control records swing ±0.17 %
    once a turn (off-centre); the readout already takes that out. Deck A
    also surges ±0.3–0.4 % for 0.3–0.5 s at a time, not repeating from
    turn to turn, throughout the set — alone, with deck B's needle up, as
    much as in a mix. Deck B does not.
  - *The decoder reads true.* Each stereo channel's carrier, timed by its
    zero crossings alone, shows the same surges. They are in the signal:
    that deck, arm, cartridge or control record. Swap the two control
    records between the decks to find which.
  - *So the two readouts differ by what they average, not by what they
    assume.* THRU shows the tempo the beats arrived at over 12 s; TC shows
    the rate over 0.1 s, made direct on his word on 2026-11-29. Deck B:
    0–6 changes of the tenths digit a minute at 128 BPM. Deck A: 78–154,
    ±0.4 BPM.
  - *Mixxx:* no averaging of its own — the decoded pitch goes to playback
    and to the display as it is (a quarter-turn ring average is computed
    and never used). The smoothing is in xwax's pitch filter: an
    alpha-beta tracker of ~20 ms, and a newer Kalman filter with a
    "stable" mode that assumes a platter at constant speed and a "scratch"
    mode it switches to when the signal contradicts that.
  - *Options, simulated on the same takes with fader moves written in.*
    The mean over one whole turn, with a move over 0.6 % followed at once:
    deck A 11–19 changes a minute, deck B 0; a fine move (0.1–0.3 %) is
    half shown after 1.1–1.7 s where it is 0.2 s now. Two turns: 9–13, and
    1.9–2.5 s. A threshold scaled to each deck's own unrest (direct on a
    calm deck, averaged on a restless one) only halved deck A's — its
    unrest comes in bursts.

- **DJM-250MK2 as the interface: sends no timecode without Pioneer's
  handshake. Not built, and not to be built without Pioneer (2026-12-05).**
  Daniel chose "check what it needs, then build — stop if it needs Pioneer's
  secrets". Checked on the rig again (firmware 1.07): USB 1–4 still read
  −100 dB flat; USB 5/6 carry a live −92 dB floor, so only the timecode
  routing is withheld. The one prose description reachable says the fix
  sends and receives messages, *computes a hash* and keeps a keep-alive
  going. Pioneer's documented CDJ handshake (swiftb0y's `CDJHidProtocol`,
  a Mixxx contributor) is a challenge-response whose reply mixes in a
  per-manufacturer secret hardcoded in device firmware, presumed by its
  author to exist for licensing; its device table lists the DJM250MK2, with
  values marked as taken from the rekordbox binary. So the unlock is a
  licensing gate keyed on Pioneer's secret — the line held with MWM's Phase
  key. Not confirmed for the 250MK2 itself: lore.kernel.org (403), the
  djm-fix host (gone) and the ALSA pipermail (bot wall) would not load; the
  January 2021 marc.info pages were not read through. Left: ask Pioneer /
  AlphaTheta for DVS partner access, or leave it. *Daniel asked again
  2026-12-26: same answer. The door to knock on is AlphaTheta's certification
  program (`pioneerdj.com/en/landing/alphatheta-certified`), which lists
  Traktor Pro 3's DVS on their mixers.*
  What is known, from the rig and two write-ups by others:
  - *Seen on the rig, 2026-11-28.* Pioneer's macOS driver shows 8 in /
    8 out and Dub lists the mixer (entry in `devices.toml`, unverified).
    With the Setting Utility's MIXER INPUT on USB 1/2 → CH1 and
    USB 3/4 → CH2, the capture channels still read digital silence: the
    MIXER OUTPUT rows for the control tone were greyed out, i.e. the
    mixer was not sending it. The set was played on the SL 3.
  - *`djm-fix` (František Kučera, GPLv3) — the 250MK2 itself.* The
    mixer keeps its USB capture silent until the DJ software performs a
    proprietary exchange over MIDI SysEx and then repeats a keep-alive
    about every 200 ms; rekordbox and Traktor do it, which is why they
    get timecode and nothing else does. Read as a description only: it
    is GPL, so none of its code can come into Dub (MIT OR Apache-2.0).
  - *`nm2107/Pioneer-DJM-850-driver-reverse-engineering` (Nicolas Mure,
    MIT; captures from February 2021; added 2026-11-29 on Daniel's
    pointer).* The **DJM-850**, a generation older, watched over USB
    with Wireshark while Mixxx ran DVS in a Windows VM on Pioneer's own
    driver. What it establishes for that mixer: audio is on a
    vendor-specific interface, not USB Audio Class (isochronous IN on
    endpoint 0x86 for what the mixer sends, OUT on 0x05 for what it is
    sent); four stereo pairs each way in one 24-byte frame of signed
    24-bit little-endian samples, a packet a millisecond; the sample
    rate is set by one control request before the streams start
    (`0x22`, request 1, value `0x0100`, index `0x0086`, three bytes of
    rate: 44.1 / 48 / 96 kHz); MIDI is a separate bulk endpoint (0x87),
    on which the idle mixer sends a lone `F8` over and over. **It
    documents no handshake, challenge or keep-alive at all** — on the
    850, Mixxx got timecode through Pioneer's driver with nothing more
    than the rate request. It does not cover the 250MK2; its own README
    points to Kučera's work for that one.
  - *What the second source changes: nothing about the decision, two
    things about the picture.* The unlock is specific to the newer
    mixers (250MK2 / 450 / 750), not something every DJM needs, so a
    DJM-850 or 900NXS-class mixer may simply work with Dub as it does
    with Mixxx — untested, and worth a try if one turns up. And on
    macOS the transport is not our problem: Pioneer's driver already
    hands CoreAudio the eight channels. The only missing piece is the
    exchange over the mixer's MIDI port, which is the part that is
    Pioneer's secret.
  - *The options as they stand.* (1) Ask Pioneer DJ (AlphaTheta) for
    DVS partner access: the clean way, slow, may be refused. (2) Build
    the exchange from the published description: works today, depends
    on a protocol Pioneer never published and can change in firmware,
    and is the kind of thing a vendor objects to — the same line we
    held with MWM's Phase key. (3) Leave it: the 250MK2 stays a mixer
    for Dub, with an SL 3 / Traktor Audio beside it.

- **From Daniel before the 2026-11-28 set on the big system — fix after,
  not before:**
  1. **Scratch-ins and cueing a song are "still pretty bad".** *Measured
     and fixed offline 2026-11-29, see above; to be heard on the rig.*
  2. **A track is marked played too early.** He saw it after about 15 s.
     `PlayedTally` counts 30 s of *playing* added up, and cueing — the
     platter worked back and forth in the headphones — counts as playing,
     so a few cue passes mark a track played before it is ever in the
     mix. It wants a rule that tells cueing from playing out.
  3. **A stopped record's PITCH blinks −95.5 %, goes away and comes back.**
     A deck on TC with the platter stopped; "quite annoying". *Fixed
     offline 2026-11-29, both halves (above); to be seen on the rig.*
  4. **Braking a deck at the spindle to beatmatch: the track stretches
     but the beat lines don't line up.** He slows a deck for a moment by
     holding the spindle. The strip's zoom should follow the fader, not
     the hand (`effectiveTimeAxisZoom`), so a brake should not stretch it
     at all; and the lines must stay on the waveform's beats whatever the
     zoom does. Measure it before fixing: add a brake (a second or so a
     few percent slow) to `dub timecode-gen`, run it through the loop with
     `DUB_DRAW_LOG`, and see whether the zoom moves and whether the lines
     and the waveform move together.
     **Left as it is (Daniel, 2026-11-29).** Measured on the set: the
     strip's scale follows the platter live below 40 %/s
     (`PlatterAxisFollower`, his own ask of 2026-09-23), and a spindle
     brake is 10–30 %/s, so all 20 brakes in the recording rescaled the
     picture (median 2.3 %, worst 17 %). No speed limit tells a brake
     from a fader; "the pitch held for most of the last 4 s" kept 17 of
     20 still but shows a real fader move ~2 s late, and a ±8 % band
     does nothing (16 of 20 brakes never leave it). He chose the live
     follow: the phase meter does not use the strip's scale and is the
     tool for a brake. Not a bug to reopen without him.
     **Reopened by him 2026-12-21 and rebuilt 2026-12-22 on his word (not
     committed, not seen on the rig).** He matches the phase by eye while
     braking. A brake of 3 % for 2 s moves the beat 60 ms, and the stretch
     alone moved a line 2 s ahead another 60 ms the same way, then took it
     back on release: the correction looked bigger than it was. The new
     `PlatterAxisFollower` follows the platter while it changes slower than
     3 %/s (0.3 s behind); on anything quicker it holds the scale until the
     speed is back, or has sat within ±0.35 % for a second, then glides. A
     finger does not hold a speed that still; a fader does.
     The Swift code itself run over the whole set, both decks (23 hand
     nudges, 31 fader moves; needle-up stretches and spin backs taken out),
     60 / 120 frames a second: the picture moves 0.2 % at the median and
     2.4 / 2.5 % at worst (2.7 and 16.0 before), under 1 % on 21 / 20 of 23
     (7 before); a fader move shows 0.6 / 0.5 s late, 1.6 / 1.3 s at the
     90th percentile (0.1 before). In 182 min of steady play it was never
     left more than 0.5 % off for longer than 0.2 s. A fast −8 → +8 sweep
     holds, then glides in within 2 s of stopping. A drag held very evenly
     for over a second is still followed (the 2.5 %). The constants are
     fitted on the same set they are scored on.
  5. **Two records on THRU, beatmatched by ear, read 129 and 127 (~22:17
     in the set).** *Reproduced from the recording 2026-11-29
     (`dub thru-tempo --raw`): the estimator's own one-a-second readings
     had deck A ridden from 129.9 down to 129.1 and deck B from 126.8 up
     to 129.1 — equal at 22:17:30, each steady to 0.05–0.3 BPM — while
     the readout stayed on what each had locked at, 129.8 and 126.9.
     The measurement is there; the lock threw it away.*
     **Built 2026-11-29 on Daniel's word ("0.1 bpm and show the drift",
     beat lines matter), not committed, not seen in the app.** Locked,
     the readout is now the tempo the beats arrive at over the last 12 s
     (`dub_bpm::HeardTempo`, a second beat follower fed the tracker's
     tempo; wired in `DubEngine::thru_tempo`, no FFI change), and the
     tracker's own figure where the beats cannot be followed — that
     figure follows too now (median of the last five confirming
     readings), slowly: it averages a minute. Replayed (`dub thru-tempo
     --raw`): deck B untouched reads 129.17–129.27 for four minutes
     where it showed 126.9; a generated 128 → 131 reads 130.9 after
     11 s (the tracker alone: 128.5). The strip's beat follower is
     carried across a tempo change without moving its beats (the soul
     sampler's forecast jumped 123 ms when its tempo went 113.1 → 114.2;
     now 6 ms). **Open in it:** a hand on the record leans the number up
     to 0.5 BPM for 12 s (deck A while he nudged it read 128.6–129.6);
     two cures tried and dropped, in `phase.rs`.
     **A tap picks the multiple (Daniel, same day):** "tapping doesn't
     really work reliably", so with a reading on the deck three taps
     choose ×2 / ½ / ×1.5 / ⅔ / ×3 / ⅓ of the measured tempo (nearest,
     within 12 %; near the reading itself clears it) and the readout
     stays the measured tempo times that, following the record. With no
     reading, or a tap near no multiple, the tap is the tempo as tapped,
     as before, and that one still stands still.
     `WaveformAppModel.thruScale(forTap:heard:)`, `ThruTempoTests`. Once a THRU tempo locks, it ignores any estimate less
     than 4 BPM away (`REJECT_TOLERANCE_BPM`, held 6 updates), there to
     stop wobble, so a pitch ride of a couple of BPM never shows and
     each deck keeps the tempo it first heard. A THRU reading has to
     follow the platter's pitch rides without wobbling. Check against the
     set's recording at 22:17.
  6. **Key lock with the turntable's motor switched off gives a robot
     voice** (Daniel, 2026-11-29). *Fixed offline the same day (above);
     to be heard on the rig. What follows is the note as taken.* A platter running down under key lock:
     the stretcher holds the pitch while the record slows to nothing, and
     what comes out is the stretcher, not a record stopping. A motor-off
     stop should sound like one — the pitch falling with the platter.
     To look at first: the scratch bypass (`a_scratch_bypasses_timecode_key_lock`)
     goes by how fast the rate changes, and a run-down is slow enough to
     stay under it; and how far below the fader's range the stretcher is
     allowed to keep working at all. Reproduce offline with a run-down
     added to `dub timecode-gen` before touching the rig.

- **THRU: a record's first minute — cueing, and locks that come late
  (measured 2026-11-29, nothing built; asked by Daniel: "once a record
  is on users start cueing. how does this confuse the bpm detection?").**
  The set's 17 real records that played 75 s or more, replayed
  (`dub thru-tempo` over the THRU hour of each deck): the first lock came
  a median 32 s (deck A) and 42 s (deck B) after the needle, 92–96 s at
  worst, **within the 15 s of §2.2.10 #10 on 6 of 14**; the first lock
  was more than 1 BPM from where it settled on 5 of 14 (one locked 98.7
  for a 127.9); three records never locked (81 s, 138 s, 364 s). While
  he cues, the tentative number is anywhere from 80 to 151, and the
  cueing stays in the tracker's 60 s of onsets: on the one record tried
  with its 9 s of cueing left out the first steady reading was 124.2
  against 128.1 with it (settled 122.9). Cueing is not all of it: on
  that record confidence sat at 0.2–0.25 for half a minute either way,
  against the 0.4 a lock needs. **Three ideas tried on the recording the same day (throwaway
  probes, nothing kept):**
  1. *Tell backward play from the audio* (a hit played backward swells
     and stops dead). Forward stretches of the 20 records against the
     same stretches reversed: the steepest falls against the steepest
     rises of the level, per window, separates them only in the mean —
     at a threshold 1 % of forward play crosses, 20–45 % of backward
     seconds are caught (deck A), 62–67 % at best with a 3 s window
     (deck B); each hit's rise time against its fall time separates
     nothing. A cue stroke is a fraction of a second each way. **Not
     usable.**
  2. *Start the search over when its readings settle.* Locked within
     15 s on 8 of 20 against 7; first locks no truer. **No gain.**
  3. *Let the beats confirm the tempo* (a `HeardTempo` given the
     tracker's estimate of the moment, locked or not; a reading as soon
     as a beat has been followed for six seconds). A first reading at
     15 s for 93, 37 for 78, 29 for 56, 24 for 121, and a reading on
     four of the five records that never locked; no more first readings
     off their settled value than today. **Built the same day on
     Daniel's word (not committed, not seen in the app):**
     `HeardTempo::look(…, sure)` takes the tracker's guess as well as
     its lock; `thru_tempo` shows a beat-confirmed tempo solid. Replayed
     over the 20 records (`dub thru-tempo --raw` from each needle): a
     solid reading within 15 s on 10 against the search's 7; none within
     130 s on 1 against 5; 93 s → 16, 78 → 38, 56 → 30, 94 → 46,
     121 → 25. **Open in it:** on 9 of the 20 the reading went dim again
     once or more in the first two minutes (beats lost for more than the
     8 s hold while the search still had no lock) — better than dim
     throughout, still a flicker to look at on the rig. The comparison
     is rough: the synchronous replay and the stream replay disagree on
     when the same record first locks (5 s against 42 s on one), so lock
     timing sits on a threshold's edge.
  And a correction to the table above: several "first locks off where
  it settled" are the record's own tempo at the time — 119.2 for a
  record that settled at 129.5 is the fader at −8 % when the needle
  went down, 110.5 for 118.9 is −7 % — which the old readout then never
  followed, and the new one does in twelve seconds.

- **No waveform while recording a rip.** `hasSource` includes
  `ripCapturing` and `deckAEnabled` is just `isRunning`, so the strip should
  mount. Either the Thru-for-rip peaks tap is not feeding deck 0's stream or
  the mount is starved; retest starvation first — the `RipEnvelopeTiler` fix
  removed a large main-thread load that was running the whole time.
  **2026-11-28 on the loop: the strip drew the waveform while recording**
  (screenshot 15 s in). Close it after one session with a real needle.
- **Space Echo HOLD / SYNC / TAP on the rig:** the aux send is patched into
  5/6 (deck B's pair) but nothing arrives there. Looks like the mixer side.
- **dnb on THRU reads 116.6 (⅔ of ~175)**, live and offline — the next
  tempo-detector job.
- **The control record's end zone (P-32):** INT when the needle runs into
  it. The end zone is a locked groove, so the absolute position repeats —
  jumping back one revolution (~1.8 s at 33⅓) each turn while the platter
  runs at speed — which a lift never does. Needs a capture of the SL 3
  running into the end zone first.
- **Serato 4/5 library: unverified edges.** Read since 2026-11-18
  (`serato_sqlite.rs`, see the entry above and `LIBRARY-FORMATS.md`), checked
  against Serato DJ Pro 4.0.7 on the dev Mac (3 tracks, grids + keys from
  GEOB, 1 crate). Still to see: a Serato 5 library, a library on an
  external drive (`location.path` non-empty), and Lexicon's Serato 5 grid
  tag. A Serato 4/5 smart crate is skipped, not evaluated.
- **Following grid: a half-beat jump across a breakdown (parked,
  2026-11-21).** The tracker picks which half of the beat is the kick once
  for the whole track, so a record that comes out of a break half a beat
  shifted (*Bam Bam*, Dj Turk Disco Remix) has its lines right on one side
  only. The fix is to choose again after a beatless stretch, and only
  there; it belongs with the tracker handling beatless stretches, and has
  to be checked against the Traktor-locked corpus because a second choice
  is a second chance to land on a reggae offbeat. STEADY is not affected.
- **DUB FX (parked behind Alpha):** building the rack pane costs ~120 ms;
  if the switch still bites, keep the built rack alive when switching back.
  Next ideas there: a low-pass side on the Big Knob.

## Next up (Daniel, 2026-12-23, in this order)

1. **Check key lock again: is everything good with it?** The splice stretcher
   has been in the deck since 2026-11-19 and has never been judged by ear on
   the rig. To answer:
   - the measurements again, on the code as it is now (`stretch_quality.rs`,
     `dub stretch-bench --input` on real reggae, dubstep, dnb and funk): pitch
     down to the sub, where hits land, top end, bass (short 0.3 to 1.7 dB once,
     fixed the same day, not re-heard), clicks, cost;
   - everything a hand does to a locked deck, through the engine: nudge, fader
     ride, scratch, reverse, loops, hot cues, LOCK on and off mid-play, the
     run-down (its gain and decay are waiting for Daniel's ears), echo out;
   - then Daniel's ears, and with a yes `WsolaStretcher` can go.
   **Measured 2026-12-23**, with a review of the rest of the sound and the
   foundation: `docs/investigations/REVIEW-2026-12-23.md`. Key lock holds, but
   after a start from the button the sound stays about 48 ms behind the
   playhead. Twelve things to fix first are ranked there, the FLAC encoder that
   damages loud rips at the top. **All twelve fixed 2026-12-24** (not on
   the rig yet): rips read back before the recording goes, key lock's pitch
   set behind the stretcher, a proper reader between samples, tracks given
   back, cues out of a loop, A+B samples, Quick Scratch clicks and THRU. Daniel's
   three decisions are open.
2. **Redo the whole DUB FX section, sound and visuals. Built 2026-12-24, not
   heard on the rig yet** (FFI 102). Daniel approved the drawn rig, then asked
   for it built and the old section removed. One turntable plays, the other deck
   is a table of gear, and the effects work on the record inside Dub; no
   mixer send needed. New sound (`bass_bin.rs`, `seasick.rs`,
   `round_trip.rs`, the wiring and the record swap in `dub_rig.rs`), new
   surface (`apple/Dub/Rig/`), pictures drawn by `tools/rig-art`. What it does
   is PRD §6.3; what is open is F-38; what to listen for is RIG-CHECKLIST §6.
   CHANGE follows how Daniel swaps records (2026-12-25): the record's channel
   opens again when the old one is off, so the next is cued in the headphones
   while the echo holds. Same day, on their eye: Seasick's discs were cut
   straight at the rim and turned in uneven steps; both fixed. And on the same
   eye: the scuffed wood and the cables are gone, the boxes stand on a black mat
   that runs out into the app's surface, and the springs no longer show through
   the HIT IT! plate when it is hit. Next on it: a MIDI controller for the knobs.

3. **The deck layout, reworked. Built 2026-12-25, not on the rig yet.** Daniel
   approved it drawn (private canvas *Dub deck layout*), doubting only the
   key-lock icon, which became a worded KEY LOCK button in the deck. No more
   mirror: both columns read the same way round. Tempo, key and pitch moved
   over the strips (`DeckTempoHeader`). Pads show key and name, cue pads in the
   cue's colour, and light on a hit. Quick Scratch has its own row; the loop row
   shows all eight lengths with a LOOP button. New default keys: `W`/`O` start
   as well as end a loop, `E R` / `U I` halve and double it. Prep splits evenly
   between cues and samples. PRD §9.5 has the whole of it. "usually next:" ran
   over the MASTER chip and is replaced by a track from the Matching crate,
   beside the artist (`MatchSuggestion`); `DubLibrary.played_into` has no caller
   in the app any more. The crate looks through the imported libraries too now,
   not only what Dub has played before (on Daniel's library 2 289 tracks instead
   of 385); the scan is off the main thread but holds the library for its two
   reads, 55 ms there, so on a 30 000-track library measure it first. A quick
   slot now lights and unfolds its playlist in the sidebar. (It did
   not in Daniel's app at first: Apple Music is read again at launch and every
   playlist gets a new id, which the slots kept no track of; they do now, and so
   does the playlist on screen.) KEY LOCK stays in
   the top row: over the output meters there is no room for it and STEADY.

4. **MIDI in map mode. Built 2026-12-26, no real controller has touched it.**
   PRD §5.6. Click a control under MAP, press a button or turn a knob; DUB FX
   knobs and the siren's DUB map too. Dub works out gate or latch from when the
   "off" comes (1.5 s), endless knobs from their repeated steps, and lights
   each mapped button by sending its own message back. `apple/Dub/Midi/`:
   `MidiPort` is CoreMIDI, `MidiDesk` ties it together, the rest is plain logic
   under `MidiTests`. Keys and MIDI now go through one door,
   `ActionDispatch.swift`. Tested against a controller made of software: joins,
   plays, lights up, leaves. Still to find out on a real one: whether its lights
   answer.
   *Daniel's are a Traktor Kontrol X1 (which model is open) and an F1.* From NI's
   Controller Editor 2.8.2 manual, on this Mac: both speak MIDI only after
   SHIFT+HOTCUE (X1), SHIFT+both load (MK2) or SHIFT+BROWSE (F1), through NI's
   background helper. The factory button mode is Toggle, whose state also
   follows what is sent back, so its light needs no setting; Gate needs *LED
   On: For MIDI In*. Dub was fitted to that the same day: a button that says off
   twice with no on between is a latch, a latch that lights itself for a
   one-shot is put out again, browse knobs that count 0–127 walk the list, and
   "… Input" / "… Output" are one controller. All from the manual, none of it
   tried on the hardware.
   *Both read straight off USB, asked by Daniel and built the same day.* `Kontrol.swift` turns their reports into the events MIDI
   would have sent, `KontrolLayout.swift` says what is where (from
   `Opa-/x1-mk1-usb2midi`, `cabl`, `openAV-Ctlra` and `node-traktor-f1`, all
   permissive; never Mixxx), `KontrolHid` is the F1's port and `KontrolUsb` the
   X1's, which is not HID. *Daniel's X1 on the Mac the same day (Sonoma, Intel):*
   it comes up with no configuration set and Dub sets it; it then reports about
   310 times a second unasked, 24 bytes, first byte 04 or 07; its knobs at rest
   tremble by 1–3 of 4096 (`Kontrol.tremble` is 12). The first version crashed in
   8 of 8 stressed runs: `IOUSBHost` does not hold on to the buffer of a request
   under way, so a buffer made for one request is freed while macOS still writes
   into it. The three buffers now live as long as the link; 8 of 8 clean. Every one of
   its 46 controls was then worked by hand against a lit button or a spoken
   name: names, lights and directions all right. *Daniel's
   F1, the same way:* 38 of 38, pads in reading order; it is a plain HID device
   beside anything else that reads it, and speaks only when something moves, so
   Dub asks it for its state on arrival (a first press was lost without that).
   The pads' colours are right (Daniel).
   Open: both through a set. Only one of each kind is taken.
   *Both come with a map (Daniel asked, same day):* `KontrolMap.swift`, X1 = the
   decks, F1 = everything that is not a record, both DUB FX with one box to a
   row / column. It is a layer by control under the DJ's own map
   (`DubKeymapStore.MidiMap`: `own` over it, `off` = no longer Dub's to give),
   there only while the controller is plugged in. SHIFT is ⇧. A control whose
   action could do nothing now is dark (`isThere`). *The F1's two digits*
   (`KontrolDigits.swift`; bytes from `cabl` and `node-traktor-f1`, which
   agree): tempo of the master deck, the last 59 s counted down, the knob in
   hand for 1.2 s. Digits and both maps are right (Daniel).

5. **The DDJ-FLX2 in place of turntables and mixer, and an evening that plays
   itself. Built 2026-12-26, played for a few minutes by Daniel** (FFI 103). It was to
   come after the release; Daniel turned that round the same day, because a
   controller's messages can be made up, and most of what they were asked to test
   by hand can then test itself. PRD §5.6 has what it does,
   `docs/investigations/DDJ-FLX2.md` what the unit says.
   `dub-engine`: `jog.rs` (steps into speed), `platter.rs` (a turntable that
   writes Serato's signal), `desk.rs` (the mixer), `stand_in.rs` (all of it on the
   audio thread). `dub-controller/src/flx2.rs` reads the unit,
   `dub-ffi/src/controller.rs` is the session, `apple/Dub/Midi/Flx2.swift` the
   buttons that are Dub's. *Found by it on the first run, and fixed:* a deck
   switched to INT beside a record that stands still played at speed 0; it now
   starts at 1 unless the platter was turning at a playing speed. Open: how it
   feels, whether the two level knobs work in the box itself, and the latency.

6. **The built-in samples: out, and fifteen new ones in (2026-12-27).** Daniel on
   the first 27: "pretty much all trash especially the ahh and scratch". They
   were made and never heard. The new ones went to their ears first: ten
   one-shots off Dub's own siren, snares and laser ("all great i think") and
   five words in their own voice (Ahh, Fresh, Scratch, Ah Yeah, Bass; the
   closest version of each), shaped like the classic ones as far as measuring
   goes (`tools/samples`). Their question "can you check for crackles" found
   some in Bass and Ah Yeah (cycles that did not fit the one before) and a
   gritty "sh" in Fresh and Scratch; fixed before they went in, and
   `tools/samples/src/bin/clicks.rs` checks every render now.
7. **Samples cut in Prep. Built 2026-12-26 (FFI 105) on Daniel's ask, not
   played with yet** (PRD §7.1). Open for their hands: is the piece it begins with
   the one they meant, is a beat's pull on an edge right at 6 points, and is
   it easy enough to find a spot by ear, or does it want to snap to the start
   of a sound as well as to the beat.
8. **The sidebar answers a click, and knobs jump. Built 2026-12-26, not tried
   by Daniel yet.** "Opening a library like dub crates is unbelievably slow":
   a fold was saved and not drawn, `@AppStorage`'s doing. Every kept setting
   is `@Stored` now and the tree is lazy: on Daniel's library, clicks that took
   over a second or showed nothing take 0.04 to 0.1 s. A mapped knob or fader
   takes over with its first move, no catching up (Daniel, from Native
   Instruments; PRD §5.6).
9. **What Daniel missed after first playing on the FLX2. Built 2026-12-26 (FFI
   106), not tried by them yet.** Jump to start is mappable (`toStart`); with the
   FLX2 a deck shows ▶ (its PLAY) instead of INT · TC · THRU and no SIGNAL tabs
   (`ControllerDeckSwitch`); the Debug menus are down to two (`DebugRig`,
   `DebugSection`), and the FLX2 can be heard on the Mac's speakers
   (`render_the_room`: one pair gets the room, the headphones are dropped). *Found
   in their session and fixed:* the FLX2's decks were calibrated like a needle, so
   the first 3 s after PLAY read 0.00 %. BPM and pitch are read off the fader,
   not out of the signal (`the_tempo_is_where_the_fader_is`; they lagged a second). *The stalls in that log* (0.2 to 0.5 s)
   were Preferences opening, closing and changing tabs, the first plugging in and
   going full screen; none while mixing or loading. They hold up clicks and digits,
   not the strips or the sound, which have threads of their own. MAP rebuilt every
   control it covers and takes 0.14 to 0.27 s now, from 0.3 to 0.75 s. Preferences
   is left: 0.2 s of its 0.35 s is macOS sliding the sheet (`NSWindowResizeTime`
   does not change that on macOS 14).

10. **After the first scratches on the FLX2. Built 2026-12-26 (FFI 107), not
   tried by Daniel yet.** The crackle was every deck's and not the FLX2's: a
   block ended up to 70 frames from where the next began (LESSONS). On the
   recordings of real records the noise went from −50 to −93 dB under a steady
   one and from −45 to −74 under a scratch (`tests/vinyl_sound.rs`,
   `the_wheel_does_not_crackle`); searching has a longer fade. A tap on a
   following grid stays (PRD-BEATS ▸ *Setting the 1 on it*). HOLD is off the
   decks' echo, DUB FX is on deck B only, FX2 on the X1 is key lock and PAD FX 8
   on the FLX2 echo out. KEY LOCK is the key over the strip and STEADY a wave
   beside the BPM (Daniel agreed to the drawing); Preferences ▸ Decks shows both.

Also waiting: new README, manual and website pictures (they still show the old
deck layout and siren box).

## Next milestone

**M18 — Polish + Alpha.** M17 was the last feature milestone; what remains
before trusted-DJ hands is polish, carrying real deferred work:

- **The deferred M16 fine-tuning**: the new siren by ear on a big system
  (F-36).
- Calibration UX, preferences, dark-mode polish, and the manual rig
  checklist.

Post-1.0: **M29 — editing tags in the library** (PRD §12.2; agreed with Daniel
2026-12-30): the DJ's own layer first, then into the file, then taking over a whole
source, after which Dub writes into its files too. Draw the panel before building.

Post-1.0: **M27 — UI themes** (PRD §12.2). Until then, keep every colour
in `DubColor`.

## Known gaps worth naming

- **P-40** — the FFI position extrapolator does not wrap into the loop region,
  so the UI playhead reads about a block past `loop_out`. Sub-frame normally.
- **R-41** — the deck pane shows its idle placeholder during a rip capture;
  only the overview band renders live signal.
- **R-43** — ripping is Prep-only by design; Performance-mode ripping is
  deliberately deferred.
- **Same-artist pressing tie-break** (M26c, a limitation). A foreign-language
  pressing credited to the same artist ties with the domestic one; only bites
  "identify the pressing", naming is unaffected. A research task.
- **The AcoustID key for test runs lives in the repo's `.env`** (gitignored;
  `.env.example` is the tracked template), 2026-11-28, Daniel: better than
  Preferences. `DUB_ACOUSTID_KEY` is Dub's *application* key (lookups send
  it as `client`), not the account page's API key, which submits
  fingerprints in a person's name. `dub recognize` reads `--key`, then the
  environment, then `.env`; a Debug app reads the environment, then `.env`
  (`DevEnvironment.swift`, the file found from the checkout it was built
  from), and a key typed in Preferences wins. A Release build never reads
  `.env`. Checked the same day with no key in the environment: `dub
  recognize` on `rip-baseline-b` named 6 of 10 (MFSB, The O'Jays ×2,
  Billy Paul, The Three Degrees, The Trammps; MFSB under a Japanese
  release's title), the reggae 12" 0 of 4. **Seen in the app 2026-11-28:
  7.7 PASS** (run file, "7.7 and the echo line"): a loop rip of the soul
  sampler's first two tracks, Identify named both in under 10 s, Use all
  and Import wrote `Artist - Title.flac`. Two fixes from it, **seen in the
  app at 17:21**: Use all left the Title and Artist fields blank while the
  track map had the names (the row re-seeded from the segment as it was
  *before* the change — macOS 13's `onChange` runs the old closure; the
  seed now carries the names, `RipRowSeed`), and the SIDE label squeezed
  to "SI…" beside Use all. Left open: MFSB came in under the Japanese
  release's title (the M26c foreign-pressing tie, PRD §5.2.7), and no
  MusicBrainz recording ID reaches the tags although `dub-encode` writes
  one when given it.
  **Two more from checking that fix on a re-split (16:59), both fixed and
  seen in the app at 17:21** (Identify named 2 of 2 on the re-split, Use
  all filled the fields, and Discard left the folder's four files and a
  byte-identical `rip.json`): Identify on a rip reopened with Re-split
  failed with "side spill unreadable" — recognition read only the spill,
  which a commit replaces with `side.flac`; it now reads the side the way
  the commit does (`dub_rip::read_side`). And **Discard side… on a
  re-split would have deleted the whole rip** — `side.flac` and the
  imported FLACs the library still plays: re-split clears the plan, and
  the discard guard looked only at the plan's imported tracks (found
  reading the code; not clicked). Leaving a re-split now puts the rip
  back as it was (`RipSession::abandon_resplit`,
  `discarding_a_resplit_keeps_the_committed_rip`, red without it), and a
  side with tracks queued for replacement is never deleted. On a
  re-split the button now reads **Leave re-split**, one click with no
  "really?" (Daniel; `RipReviewPanelState.leaveTitle`, snapshot
  `test_ripReviewPanel_resplit`).
  Whether Dub should ship its application key built in, so DJs
  never see the field, is Daniel's call and open. Without any key every
  lookup returns `MissingCredential` on purpose.

## Keeping this file honest

Update it in the same change that ships a milestone or opens a gap — the same
rule as `SHIPPED.md`. If a section here is longer than a screen, it belongs in
`UI-BACKLOG.md` or the PRD, and this file should link to it instead.
