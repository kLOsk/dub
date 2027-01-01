# Rig checklist

The hardware half of the release gate (PRD §2.2.10). CI proves the engine in
the simulator; this proves it with a needle on a record. **Every alpha cut is
signed off against this list** — any FAIL in sections 1–9 blocks the cut.

Each item is *do this → expect that*. Write PASS / FAIL / SKIP and, for a
FAIL, one line of what happened. A stall or a glitch you cannot reproduce is
still a FAIL until it is explained.

**A ticked item has passed for 1.0**, on the day and in the build its line in
`docs/rig-runs/` names, and the coach leaves it out. Whoever changes what an
item is about takes the tick off again.

## Who runs what

Every item carries one tag. The tag says who *can* run it.

| Tag | Who | Needs |
|---|---|---|
| `suite` | `make test`, on every build and before every push: a DDJ-FLX2's own messages played into the engine, and what reaches the speakers measured (`crates/dub-ffi/src/controller_tests.rs`, 2026-12-26). | Nothing. Red means no push, so a cut has it done. |
| `robot` | The agent: launches Dub, clicks and types in it, screenshots its window, reads the stall logs. | Nobody at the Mac while it runs: its clicks land on whatever app is in front. |
| `loop` | The agent, playing a recorded take into the real app through the interface and recording what comes out. | The cable loop below, and nobody at the decks. |
| `hands` | The DJ. | A needle, a platter, a plug or an ear. |

Where one item had a part for each, it is two checkboxes now.

**The cable loop (SL 3).** Two RCA pairs, with every input in the loop set
to LINE:

1. **AUX OUT → LEFT DECK IN.** The agent plays a recorded take out of the
   aux pair, and deck A hears a turntable.
2. **LEFT DECK OUT → AUX IN.** The agent records what deck A plays.

The takes are in `testdata/timecode/full/` (both control records, every
fader step from −8 to +8 %, scratching, a needle drop) and
`testdata/rip-baselines/` (a reggae 12″, a soul sampler, a dnb 12″ for THRU
and rip items). They were recorded after the SL 3's own input stage, which is
why the loop wants LINE and not PHONO.

**A loop PASS covers the app and the interface, not a cartridge on vinyl.**
It stands for the item on a cut that didn't touch the decoder or
calibration (`dub-timecode`, the deck's calibration). On a cut that did, run
sections 2–4 with needles as well.

**A suite PASS covers the engine from the platter to the speakers**: the deck
reads a control record's signal there as it does here. It does not cover a needle,
the interface, the screen, or whether it sounds good.

**The scratch library.** The agent's runs never use the DJ's library:
loading a track writes set history, and a finished rip imports into it.
Launch Dub on a folder of its own instead:

    open --env DUB_DATA_DIR="$HOME/Library/Application Support/Dub Scratch" \
        apple/build/Build/Products/Release/Dub.app

The library, its waveforms, rip sessions and the grid-calibration log then
live in that folder, and the library footer reads **SCRATCH LIBRARY**. The
first launch imports the enabled sources (Serato, Traktor, Apple Music) by
reading them, which is what the import items time. `dub import` and
`dub diagnose` follow the same variable. Launched any other way, Dub opens
the DJ's library as always. Delete the folder to start the next run from
nothing. (`DUB_DATA_DIR`, 2026-11-27.)

**Checking the loop.** Run this after cabling, with Dub closed:

    dub loopback testdata/timecode/serato-cv02-steady-nominal.flac \
        --device "SL 3" --input-channels 3,4 --record /tmp/loop-check.wav

Expect *the take came back as it went out*, at a level within a few dB of
0. Tens of dB up, or a peak pinned at 0 dBFS, means LEFT DECK IN is on
PHONO. On 2026-11-27 it came back at −0.1 dB (correlation 0.999) and
decoded like the original: locked on every window, the same position code.
Beside a running Dub the same take locked deck A (the SIGNAL panel read
LOCKED · Timecode · forward, calibrated and slid away), and a siren shot
routed to deck A arrived on AUX IN, so Dub and the player share the SL 3
both ways. Not checked yet: a track playing on a deck while the player runs.

**The agent's tools.** `make rig-drive` builds the click, drag and window
helpers (`tools/rig-drive/`); `scripts/rig/lib.sh` plays a take, logs each
press on the recording's own clock, and refuses to click unless Dub is in
front and the screen is unlocked. The measurements are `dub` commands:

- `dub loop-check` — a loop's length in beats, how exactly it replays, each
  seam against the same drum hit played straight, and the exit.
- `dub echo-check` — ECHO OUT against an untouched pass of the same take
  from the same start: when the dry muted, the repeats' levels, where the
  tune came back.
- `dub thru-check` — a THRU deck's output against what it received (one
  4-channel recording, `--input-channels 1,2,3,4`): the delay through the
  deck and any dropout.
- `dub dropout-check` — holes in a recording of a deck playing.
- `dub thru-tempo` — a recording replayed through the THRU deck's own
  tempo listener (the engine's settings, fed in step with the clock):
  what the deck's BPM would have shown each second, with `--raw` for the
  estimator's every reading underneath. A tempo seen on the rig can be
  reproduced, and fixed, at the desk.

`scripts/rig/` runs whole items: `loops.sh` (4.1), `echo-out.sh` (5.1,
5.2), `soak.sh` (3.1, 9.9).

**Order of a run.**

1. `robot`, interface unplugged, on the scratch library: section 10.
2. Plug the interface in and cable the loop.
3. `robot` and `loop`, on the scratch library: the agent works through them
   and fills its columns of the sign-off table. It puts back every
   preference and key it changed.
4. Uncable. `hands`: the DJ's session, with the coach, on the DJ's own
   library.

**The walk.** `make rig-walk` is the short way through the timecode items, about
fifteen minutes with no key to press. Dub open, both decks on TC, key lock on, a
track with a steady beat on each. A voice says what to do and moves on once it
has heard the record do it: the walk reads both decks' timecode itself, beside
Dub. Then it asks how it was, and the answer is given on a playing record,
either deck:

| | |
|---|---|
| Hold the record still, let go | Yes |
| Pull it back, let go | No |

Nothing done for a while and it says the step again, three times, then leaves it
out. What it asked goes into a run file as the coach writes one, under the items
below, and one recording of both decks (`testdata/rig-takes/<run>/walk.wav`)
has a log beside it with the second of every step and answer. An item it left out
stays open for the coach. `make rig-walk WALK='--from 9'` starts at a step, for
after a break; `WALK=--list` prints them all.

**The coach.** `make rig` reads the `hands` items aloud, one at a time, so
the list doesn't have to be followed on a screen from the decks. Do the
item, then answer with one key:

| Key | |
|---|---|
| `p` | Pass |
| `f` | Fail. It asks for one line of what happened. |
| `n` | Pass, with a line of text |
| `s` | Skip |
| `g` | Run the item's command, where it has one |
| `r` | Say it again |
| `b` | Back one item |
| `q` | Stop. Run it again and it picks up where you stopped. |

It writes the run to `docs/rig-runs/` after every answer, with the commit,
the machine and the interface filled in, and it names any stall dump that
lands while an item is up. `make rig RIG='--section 2'` runs one section,
for after a fix; `RIG=--list` prints what it would read; `RIG=--mute` shows
the items without the voice.

`make rig-short` reads only what 1.0 still waits for, about an evening: the
items with a number behind their tag, by their numbers and not by their
sections. `n` is a pass with a line of text to it, for the items that say
*note*, and `g` runs the command an item brings with it. Ticked items are left
out of both; `RIG=--all` reads them too.

Except for sections 7 and 9, each item is also recorded: every input of the
interface, from the moment the item comes up to its answer, into
`testdata/rig-takes/<run>/<item>.wav` (gitignored), and the run file names the
take beside the verdict. A lift, a stop or a scratch done once here can then be
played back through the loop cable as often as a check needs it, without hands
(`dub loopback <take> --take-channels 3,4` plays deck A's pair on the SL 3). With no
interface plugged in the coach says so and carries on; `RIG='--device NAME'`
picks one when two are plugged in.

## Before you start

- **Build:** a **Release** build — `make app APP_CONFIG=Release`. Debug hides
  real timing and once hid a Release build that did not compile at all.
  Note the commit (`git log -1 --oneline`) and the FFI number (README).
- **Rig:** the interface (SL 3 is the reference; Audio 6 for the Traktor
  items), two turntables with control vinyl, the external mixer with an aux
  send, a mic, a real record or three (a reggae, a hip-hop, a dnb 12″).
- **Watching:** stalls land in `~/Library/Logs/Dub/stall-*.txt` and on
  `log stream --predicate 'subsystem == "com.dub.app"'`. Empty the folder
  first so anything new is from this run.
- **Bindings:** Dub ships a keymap (left hand deck A, right hand deck B).
  Rebind in map mode (MAP on the status strip) before section 5 if you play
  another.

| Run | |
|---|---|
| Date | |
| Commit · FFI | |
| Machine · macOS | |
| Interface · vinyl | |
| Tester | |

---

## 1. Launch and library

- [ ] `robot` Cold launch with no library configured → the first-run experience, no crash.
- [ ] `robot` Import a large Serato library (≥ 50 k tracks if you have one) → done
      within 60 s, metadata intact, no crash.
- [ ] `robot` Import Traktor, rekordbox and iTunes one after another → no
      conflicts, no duplicates beyond what the dedupe reports.
- [ ] `robot` Launch with a deliberately corrupted Serato file in place → a clear
      error, the app carries on.
- [ ] `robot` Search, filter boxes, sort: every interaction answers
      immediately with the library at full size. (`-dubLibraryBench 1` times
      the lists; it only reads the library.)

## 2. Interface and timecode

- [ ] `loop` A recorded take into deck A on TC → it locks; the
      calibration bar shows while calibrating — also with **no track
      loaded**.
- [x] `hands` SL 3, control vinyl on inputs 1/2 and 3/4, both decks on TC →
      both lock from the records themselves.
- [x] `hands 16` SL 3 or Audio 6 with Traktor MK1 vinyl, both decks on TC →
      both lock, and the SIGNAL panel says TRAKTOR MK1.
- [x] `hands 4` Swap the left and right phono plugs of deck A's turntable,
      press CALIBRATE with the record playing → the deck plays forward and
      the SIGNAL panel says in amber that the plugs are swapped. Put them
      back, press CALIBRATE again → the amber line is gone.
- [x] `hands` Lift the needle mid-play, drop it elsewhere → re-locks, no click or
      runaway.
- [x] `hands` Stop the platter by hand, start it → the waveform keeps its zoom
      through stop and start.
- [ ] `loop` Pitch −8 → +8 % (the fader-step take) on a programmed track
      (drum machine, locked grid; a live band drifts and hides the answer)
      → the waveform stretches with the pitch the whole way (no jump, no new
      zoom at the end); BPM reads the track's BPM × the pitch.
- [x] `hands` Ride the pitch fader slowly to one end, the other, and back → the
      tempo and the waveform follow, with no jump.
- [x] `hands` Scratch hard → the waveform keeps its zoom; the deck follows the hand.
- [ ] `loop` The motions without hands: `dub timecode-gen motions.wav` (a
      lift and drop 60 s on, a hand stop, hard scratching, −8 / +8 %) into
      deck A on TC with a programmed track, Dub started with
      `DUB_DRAW_LOG=<file>` (Debug), then `dub draw-check <file>` → the deck
      holds through each lift and stop and carries on at unity; no step in
      steady play; the zoom holds through stop and scratch and follows the
      fader; the playhead traces the scratch strokes. Real vinyl's noise is
      not in it: the `hands` items above stay.
- [ ] `hands` SL 3 or Audio 6 with Traktor MK2 vinyl, both decks on TC → both
      lock, and the SIGNAL panel says TRAKTOR MK2, speed only. No release waits
      for it: there is no MK2 record here yet (Daniel, 2026-12-29).
- [x] `hands 17` MWM Phase, Phase Manager on Serato, the receiver's
      outputs into inputs 1/2 and 3/4 switched to LINE, both decks on TC, platters at 33 with the pitch
      at 0 → the SIGNAL panel says PHASE · 33, Counted, and the BPM reads the
      track's own.
- [x] `hands 18` MWM Phase: juggle, scratch and spin back for a few minutes → the
      sample is still under the sticker.
- [x] `hands 19` MWM Phase: while a deck plays, pull the receiver's USB plug (the
      remotes have no off switch), wait ten seconds, and plug it in again → note
      what the decks do in between and after.
- [x] `hands 20` MWM Phase: while a deck plays at about +3 %, pull the receiver's
      USB plug → the song goes on without a hole at +3 %, the deck is on INT and
      says PHASE LOST under the title. Plug the receiver in → the message goes and
      the deck stays on INT; TC takes it back without a jump.

## 3. Playback, waveform, phase meter

- [ ] `loop` Play a track on TC for 30 minutes with key lock on and
      occasional scratching (the takes, back to back) → no xruns, no click
      or dropout in the recorded output, no stall dumps.
- [x] `hands` Two decks beatmatched → the strips scroll at the same speed and the
      beat spacing matches; on the phase meter the late record's own mark is
      above the line, and pushing that record brings it down.
- [x] `hands` Waveforms never jump left/right while a deck plays steadily.
- [ ] `suite` Key lock at a pitched platter (−8 % and +8 %, a test tone on the
      deck) → the tone comes out at its own pitch, and at the platter's with it off.
- [ ] `suite` A track loaded onto one deck, stopped or turning → nothing is heard
      of it on the other.
- [x] `hands` Key lock at a pitched platter, on music → no warble.
- [ ] `robot` Drag the strip up → the track moves forward.
- [ ] `robot` Preferences ▸ Alpha: *Following beat grid* on.
      Load a live-band track (roots reggae, soul) → the beat lines are unevenly
      spaced. Load a drum-machine track → an even grid. Switch it off, load the
      live track again → the even grid is back.
- [x] `hands 8` Preferences ▸ Alpha: *Following beat grid* on.
      Play a few of your own live-band tracks → the lines sit on the band's
      beats through the track. Note any track where they wobble or hop.

## 4. Loops and hot cues

- [ ] `suite` Loop ¼ to 8 on both decks on timecode → no click at the
      seam, each loop its length in beats. Halved and doubled while it runs → the
      same, and the track carries on from there.
- [ ] `suite` Sixty hot cues in a row on two decks → each lands where it was set
      and stays there.
- [x] `hands` Lift the needle mid-loop, drop it → loop and lock behave.
- [ ] `robot` Set, fire and clear hot cues on both decks; reload the track → cues
      survive.
- [x] `hands` Mid-mix, from the decks: read both tempos over the strips, then
      hit a cue, a scratch and a loop on each deck by the key printed on the
      pad → nothing has to be searched for, and the numbers do not cover
      anything you want to see.
- [ ] `robot` Press W, then E twice, then R, then W, on a playing record (O, U, I
      on deck B) → it loops, halves twice, doubles, and carries on from there.
      Press R with no loop running → only the outlined length moves.

## 5. Echo Out, siren, sampler

- [ ] `suite` Echo Out 50 times in a row → no degradation; each tail decays
      cleanly; the record comes back.
- [ ] `loop` Press ECHO OUT on a beat → that beat plays, then mutes and repeats,
      the first repeat already quieter than the beat. Press again inside the
      beat → nothing is muted.
- [x] `hands` Echo Out over a tune, pressed on the beat and pressed again → the
      echo sits on the beat, and the tune comes back clean.
- [x] `hands` Echo out the running tune, then drop the next one on a repeat, at
      another tempo → the echo bends once and goes on at the new tempo, in time;
      **MASTER** moves to the new deck while the old record still turns.
- [x] `hands 5` One tune plays, start the next in the headphones and push, brake and
      scratch both → **MASTER** stays with the first. Hold the first record for
      two seconds → it moves.
- [ ] `loop` Echo Out on a THRU deck (a recorded side) → the record
      **mutes**, the echo plays out; off → the record is back. The side goes
      silent while it rings → the echo finishes before it turns itself off.
- [ ] `suite` Siren: all seven keys at six stops of the DUB knob → each sounds, and
      dies away once the key is up.
- [ ] `loop` Siren: all seven keys, the DUB knob end to end →
      level-matched, no clicks.
- [x] `hands` Siren: hold each tone and let go → it sounds exactly as long
      as the key is down, and the echo carries it. Turn DUB while holding →
      it bends deeper with no zipper.
- [x] `hands` Siren, by ear over a tune: every stop of the DUB knob sounds
      right, the repeats fall on the beat, the top is a long tail and not a
      howl (2026-12-22).
- [x] `hands 6` Hold a siren key and switch to another app → the siren stops.
- [x] `hands 7` Snare over a tune, each of the three in Preferences ▸ FX, DUB from
      DRY to full → fat, no metal in the tail, not too loud against the tune.
      Hold Laser → it fires on the beat until the key comes up.
- [ ] `suite` Samples sent to A, to B and to both → heard there and nowhere else,
      stopped at once.
- [ ] `robot` Sampler pads on both decks → fire, swap, release.
- [ ] `suite` Quick Scratch on both decks → the sample follows the hand, the
      tune plays on from the other deck in its loop and its key, held at the press or
      not; from a stopped deck it goes over stopped, and the other record starts
      it. Release gives it back where it would be by then.
- [x] `hands` A Quick Scratch pad on a playing deck, the other record standing →
      the song plays on from the other deck, which goes to INT. The same pad
      again → the song is back, and the other deck is as it was.
- [x] `hands` The same from a deck that has stood for three seconds → the song
      goes over standing still, the other deck stays on TC, and its record
      starts the song.
- [x] `hands` Instant double with a loop and key lock on → both go along.
- [x] `hands` Quick Scratch with a record → it feels right under the hand.
- [x] `hands` Quick Scratch a short word for a minute, letting the platter carry
      it round → the sound is back at the same place on the platter every turn,
      and the marker on screen moves as your hand does, with no lag you can see.
- [x] `hands` EVERY TURN off and on, TONE down and up, while scratching → no
      click, no jump.
- [ ] `robot` Every mapped key fires its control; map mode rebinds and
      unbinds.

## 6. DUB FX rig

Parked behind Preferences ▸ Alpha. Deck A plays the records, deck B is on
DUB FX: its output pair needs a mixer channel, and its input only for SEND
and MIC. Offline, `dub-engine/tests/dub_rig.rs` measures the wiring, the
record swap, clicks and bounds on every build; the ear still judges the sound.

- [ ] `suite` DUB FX on deck B, every box out → deck A comes through as it was.
      Each box in and out, all eleven clicks of BASS BIN, HIT IT!, and one record
      swap from CHANGE to CHANGE → the next record is on.
- [ ] `hands` DUB FX on deck B, every box out → deck B's channel on the mixer is
      silent.
- [ ] `hands` BASS BIN in, all eleven clicks up and down while a tune plays, then
      the same with TOP OUT → the tune itself loses its bass / its top, no zipper.
- [ ] `hands` SEASICK in, SPEED from one end to the other → the discs turn
      evenly, in time with the sweep you hear, and run down when it goes out.
- [ ] `hands` Round Trip in, ½ · ¾ · 1 → the repeats land on the tune's beat,
      with the pitch fader moved too. The echo is on deck B's fader alone.
- [ ] `hands` AGAIN into TOO MUCH → it howls, stays bounded, and comes back when
      turned down.
- [ ] `hands` HIT IT! → thunder, every time, and the springs shake behind the
      plate, not through it.
- [ ] `hands` **The record swap**: CHANGE near the end of a tune → the last beat
      holds, the record goes quiet. Fader down, needle up → a second later the
      strip says HOLDING · CUE. Drop the next record → it is in the headphones
      and nothing of it is on deck B, THUNDER TANK in as well. Try a third
      record. Fader up, CHANGE again → the held echo dies under the new tune
      and Round Trip's lamp is out. Ten times in a row, no click. Once on
      THRU, once with a track loaded while the timecode record keeps turning.
- [ ] `hands` Siren and samples → heard dry on deck B and in the echo and springs.
- [ ] `hands` SEND with the mixer's send patched in, MIC with a mic on one side of
      the pair → each reaches the boxes; the mic is in both channels.
- [ ] `suite` Deck B through DUB FX / THRU / INT / TC and round again → deck A is
      never left silent, INT starts by itself, TC takes the record back.
- [ ] `robot` Deck B back to INT / TC / THRU with a loop held → deck A is never left
      silent.

- [ ] `hands` A MIDI controller, plugged in while Dub runs. MAP on, click LOOP,
      press a pad; click a DUB FX knob, turn a knob → both caps show it, and the
      word on the pad is the right one: GATE if it lets go, LATCH if it stays in.
      MAP off → the pad loops and is lit while it does, the knob moves the
      table's without a jump.
- [x] `hands` The first X1 and the F1 as they come (no MIDI mode, Traktor
      closed) → both named in Preferences ▸ Keys. Every control prints its own
      name when mapped. A mapped button glows, is bright while on, and goes back
      when the loop is stopped with a key. F1: the pad that lights is the one
      pressed, a cue's pad has the cue's colour. A knob left alone moves nothing.
- [ ] `hands` MAP on, click a control, hold SHIFT on the controller for a few
      seconds, then press a button → the pair is mapped, not SHIFT. Then in full
      screen: MAP on, Escape → map mode is off and Dub is still full screen.
- [x] `hands` The X1 and the F1 with nothing mapped → they play by the tables in
      the manual (Map mode). Empty sample pads are dark, and so is DUB FX while no
      deck is one. SHIFT with a cue clears it. The F1's digits: the tempo in the
      header, `74.` for 174, the last minute counted down, a turned knob's place.
- [ ] `hands` Hold a siren on a pad and pull the controller's cable → the siren
      stops. Plug it back → it plays, and its lights are back.

### A DDJ-FLX2 in place of the rig (PRD §5.6)

- [ ] `suite` A mix with it, from the first record in the headphones to the second
      alone in the room; the lights of PLAY, CUE and the headphone buttons; the
      whole recorded walk over the unit; three evenings of pressing everything →
      in bounds, no allocation on the audio thread, no crash.
- [ ] `hands` Plug it in with Dub open and nothing else connected → the two decks
      come up by themselves, macOS asks nothing, both turntables lock as soon as
      PLAY is pressed. Speakers on MASTER, headphones on PHONES.
- [x] `hands` The decks with it: ▶ instead of INT · TC · THRU, no SIGNAL tabs. ▶
      starts and stops the deck like PLAY, and lights it; the wheel still scratches.
      The tempo is right as soon as it plays. Unplug it, plug in the interface →
      the switch and SIGNAL are back.
- [ ] `hands` MAP on, ⏮ beside the overview, press a button → it jumps to the
      start, playing or not.
- [ ] `hands` Debug build: Preferences ▸ Audio ▸ Sound from ▸ MacBook Pro Speakers
      while it plays → the sound moves over, decks and mixer go on working.
- [x] `hands` Scratch, nudge and stop a record on the wheels → it follows the hand,
      with no delay worth a word. Two tracks beatmatched with TEMPO alone hold.
- [ ] `hands` MASTER LEVEL and HEADPHONES LEVEL → does each turn the sound down?
      (Dub leaves both to the unit.)
- [ ] `hands` All four pad modes, with SHIFT and without → they do what the manual
      says (Hardware) and light up for it.
- [ ] `hands` Pull its cable while both decks play, plug it back → both decks are
      still loaded, and play on.
- [ ] `hands` MAP on → a controller stands in the library's place, every part with
      the FLX2's own names, and moves with the hand. Click HIGH on deck A, turn
      another knob to both ends → that one is HIGH now. MAP off → it plays that way,
      and the library is back. MAP, *Forget this controller…* → as it came.
- [ ] `hands` Any other controller, no interface connected: MAP (also from Prep),
      map both wheels, PLAY, the tempo and volume faders and the crossfader →
      each takes a few seconds and moves in the picture. MAP off → it plays; one
      turn by the top is one turn of the record.
- [ ] `hands` The interface plugged in as well → MAP shows no controller.

## 7. Vinyl rip

The loop plays a recorded side (`testdata/rip-baselines/`), whose track
count and side times are known. On the scratch library the rip, its FLACs
and its import all stay inside the scratch folder.

- [ ] `loop` PREP · REC · PERF: REC arms; the side starts → recording
      starts on the music (needle-drop auto-start); run-out → it stops.
- [x] `hands 11` REC armed, drop a real needle → recording starts on the
      music; run-out → it stops. Once per cut.
- [x] `hands 12` Look at the side you just ripped, with nothing else running
      meanwhile → no **DROPOUT** in the panel or the review.
- [ ] `hands` SL 3, while a side is recorded: open the Mac's search and type →
      if it stumbles, one **DROPOUT** for it, the sound is right again within
      five seconds, and the recording goes on.
- [ ] `loop` While recording, dragging a library track onto a deck is refused.
- [ ] `loop` Review: the tracklist splits sensibly; edit titles, artist, genre
      (suggestions from the library, a new genre accepted) → fields
      neither blink nor lose input.
- [ ] `loop` Finish → files named `Artist - Title.flac` (or `Track N.flac`),
      tagged with BPM and key, imported into the library.
- [ ] `loop` REC → PREP with a reviewed take → it is parked, and REC goes back
      to it; after a restart REC offers it while it waits for the needle.
- [ ] `loop` Recognition (needs network, and Dub's AcoustID application key
      in the repo's `.env` for a Debug build): identifies a known pressing,
      or fails quietly — the rip never depends on it.
- [ ] `hands` Rip a side and open a browser during it → a dropout, if there is
      one, is heard where it is marked.

## 8. Thru — real records

- [ ] `robot` THRU on a deck, needle up → the title reads *Waiting for the needle*,
      the clock `--:--`, INPUT `○ NO SIGNAL`; no cues, loop or scratch pads.
- [ ] `loop` A recorded side starts → it passes through the engine, the
      delay through the deck measured in milliseconds; the title reads *Live record*, the clock counts from `00:00`, both
      INPUT meters move (one dead meter = a dead channel), and the strip's
      waveform keeps building past the first ten seconds (the 2026-11-14
      bug: black after ~11 s).
- [x] `hands 9` Drop a real record → no latency you can hear against the
      needle.
- [ ] `loop` *The side so far* grows left to right against minute marks;
      the side ends → it stays drawn; the next side → it starts over.
- [x] `hands 10` Once the BPM is solid → dashed beat lines below the playhead, faint
      ones above sitting on the kicks; the TEMPO lamp flashes on the beat.
      Note if the lines sit early or late against the kicks. With the BPM
      solid the lines **hold still** — no hopping half a beat and
      back, no catching up in jumps on a live band.
- [ ] `loop` Auto-BPM: the reggae and dnb sides in THRU (no hip-hop side
      is recorded yet: that one is `hands`) → the deck's BPM
      shows a dim number, then a solid one within 15 s, on the right tempo —
      and **stays solid** through the record (it flickered solid/dim on
      2026-11-14).
      **Known:** dnb reads two-thirds of its tempo (~116 for ~175) — note it.
- [ ] `loop` Tap override: tap the deck's BPM four times on the beat → it reads
      your tempo with `TAP` under it; Round Trip follows it. Lift the
      needle, put the next record down → the tap is gone and the deck listens
      again.
- [ ] `loop` Right-click the BPM → ×2, ÷2, ×1.5 and ×⅔: the line under
      it reads `×2` etc., the number follows the tracker scaled, the beat lines
      re-space. On the dnb record ×1.5 → ~175. *Back to the heard tempo*
      clears it; the next record clears it too.

## 9. Robustness

- [ ] `suite` The interface gone and not back at the first three tries → the engine
      comes out whole, and the record carries on from where it was.
- [x] `hands 1` One deck on INT, one on TC, both playing. Pull the interface's
      USB cable → a plate says it is gone, both tracks stay on their decks.
      Plug it back → the INT deck plays on from where it stopped, the TC deck
      as soon as the needle reads. Note how many seconds it took.
- [x] `hands` The same with a quick slip: out and straight back in. The music is
      back by itself within a few seconds.
- [x] `hands 2` Pull it again while both decks play, and plug it back into another
      USB port → the same.
- [x] `hands 14` Dub closed, both decks' channels up on the mixer, not loud. Press G:
      a tone plays and the Mac stumbles, a little longer each time, four times
      (`dub stall-check --with-input --tone --ladder`) → some seconds after each
      stumble the tone stops for a moment and comes back clean, and it is never gone
      longer than 3 seconds. Note from which length it was rough before that.
- [x] `hands` A deck playing on the SL 3, then PREP and straight back to PERF,
      five times → sound within 3 s each time, never the long silence.
- [x] `hands 3` Sleep and wake the Mac with Dub running → both decks are still
      loaded and the sound comes back by itself without artefacts.
- [x] `hands 15` Quit Dub, unplug the SL 3, launch, plug it in → no long freeze; the
      decks come up.
- [ ] `loop` 60 minutes of the takes and scripted presses, then quit →
      no crash, no orphan processes (`pgrep -l Dub` is empty), no stall
      dumps.
- [x] `hands 13` After your own session, quit Dub → it closes at once, and macOS says
      nothing about a crash.

## 10. Prep mode (built-in output, no interface)

- [ ] `robot` Launch without the interface → Prep: one deck, horizontal waveform.
- [ ] `robot` Load, play, seek on the overview, set the grid (tap the BPM to set
      the 1), set cues — every control mouse-clickable.

---

## Sign-off

A dash means the section has no item with that tag. `suite` items need no column:
the cut is built from a commit whose tests are green.

| Section | Robot | Loop | Hands | Notes |
|---|---|---|---|---|
| 1 Launch and library | | — | — | |
| 2 Interface and timecode | — | | | |
| 3 Playback | | | | |
| 4 Loops and cues | | | | |
| 5 Echo, siren, sampler | | | | |
| 6 DUB FX | | — | | |
| 7 Rip | — | | | |
| 8 Thru | | | | |
| 9 Robustness | — | | | |
| 10 Prep | | — | — | |

Signed off by: ______ on ______ — alpha cut: yes / no
