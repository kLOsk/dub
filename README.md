<div align="center">

<img src="docs/images/banner.svg" alt="Dub: a white-label record with an orange marker, a waveform running behind it" width="100%">

<h3>Timecode vinyl for scratch DJs and sound systems.</h3>

Play your files from control vinyl, on your own turntables and your own mixer.<br>
Free and open source, for the Mac.

<a href="https://github.com/kLOsk/dub/releases/latest/download/Dub-macOS-universal.zip"><img src="docs/images/download.svg" alt="Download Dub for Mac, the latest version" width="350"></a>

[**Website**](https://dubvinyl.com) &nbsp;·&nbsp; [**Manual**](https://docs.dubvinyl.com) &nbsp;·&nbsp; [**What's new**](https://github.com/kLOsk/dub/releases/latest) &nbsp;·&nbsp; [**Hardware**](#hardware) &nbsp;·&nbsp; [**Build it**](#build-it-yourself)

[![Latest version](https://img.shields.io/github/v/release/kLOsk/dub?label=latest&color=C49157&labelColor=14161B)](https://github.com/kLOsk/dub/releases/latest)
[![macOS 13 or later](https://img.shields.io/badge/macOS-13%2B-5A8088?labelColor=14161B)](#get-dub)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-5A8088?labelColor=14161B)](#license)
[![CI](https://img.shields.io/github/actions/workflow/status/kLOsk/dub/ci.yml?branch=main&label=ci&color=6FB04A&labelColor=14161B)](https://github.com/kLOsk/dub/actions/workflows/ci.yml)

</div>

<img src="docs/images/performance.png" alt="Dub with two dub tunes in time at 70 BPM: a four-beat loop on deck A, the dub siren sounding, sample pads, and the library below" width="100%">

> [!NOTE]
> **This is Dub 1.0**, the first finished version. It has been played on turntables
> for weeks and through whole sets, on a Serato SL 3. Your gear may be different, so
> play it at home before you take it to a gig, and please [say what breaks](https://github.com/kLOsk/dub/issues).

## The part between your turntables and your mixer

- **Your mixer does the mixing.** There is no crossfader, EQ or gain on screen.
  Each deck has its own output pair, and you mix with your hands.
- **Real records play too.** Switch a deck to THRU and the record on the platter
  runs through Dub, with a live waveform, a live tempo and the echo on it.
- **The sound comes first.** Nothing on screen can hold it up, and every change
  to Dub is tested for that.
- **Your library stays yours.** Dub reads Serato, Traktor, rekordbox, Apple Music
  and Lexicon, never writes to them, and exports to rekordbox XML and M3U8.

## What it does

### Follows your hand

<img src="docs/images/strips.png" alt="Two waveform strips side by side with the phase meter between them, bar lines level, tempo and key above" width="290" align="right">

**Serato CV02** and **Traktor** control vinyl, at 33 or 45, and **MWM Phase**
without a needle. Scratches, needle drops and long rewinds all work, because
the whole track sits in memory and plays backwards exactly as it plays forwards.

Each deck listens to its record for a second or two when you start. It tells you
which one is on it, and says so when a cable is swapped or the input is too loud.

**Kicks, snares and hats have their own colours**, and the strips stretch with
the pitch fader. Two tunes in time scroll at the same speed, with their bar
lines level and the phase meter between them in green.

Every track gets a **BPM, a beat grid and a key**. If the 1 is in the wrong
place, tap the BPM on the beat where you hear it.

<br clear="right">

### Cues, loops and echo

<img src="docs/images/deck.png" alt="Deck A: Concrete Jungle at 70 BPM with eight named cues, four Quick Scratch records and a four-beat loop running" width="500" align="right">

- **8 named cues** a track, including the ones you set in Serato, Traktor or
  rekordbox.
- **Loops** from 1/8 to 16 beats, on the grid.
- **Echo out** takes the tune away and lets its next beat ring, in time with the
  tune you bring in.
- **Instant doubles** copy the playing tune to the other deck.
- **Key lock** holds the key while you move the tempo.
- **Matching** names a tune that goes with the one playing, by key and tempo.

<br clear="right">

### Quick Scratch: the deck becomes the record

<img src="docs/images/quick-scratch.png" alt="Deck B with the sample Fresh on it: a record with the sound printed round it, an orange marker, and the scratch drawn against the beat" width="500" align="right">

Four scratch records stand ready on each deck. Press one and it's under your
needle, while your tune waits. You see the sound printed round the record, your
marker on it, and your hand drawn against the beat of the other deck.

**EVERY TURN** brings the sound back to your marker each time the platter comes
round. **TONE** takes it up to an octave deeper or higher. Press the pad again
and the tune is back where it was.

<br clear="right">

### A dub siren and samples

<img src="docs/images/siren.png" alt="The dub siren with WAIL held, its tail meter and the DUB knob at 55 %" width="460" align="right">

A siren you play like the box on a sound system: hold a key and it sounds, let
go and the echo carries it. Five tones, a big dub snare, a laser, and one DUB
knob that takes it deeper, slower and further into its own echo.

Eight sample pads stand beside it. They come loaded, with "ahh", "fresh",
"ah yeah" and "bass" to scratch, and sirens, a snare and a laser off Dub's own
gear. Drop your own on top, or cut them out of your tracks in Prep.

<br clear="right">

### Plays from the keyboard or a controller

<img src="docs/images/keys.svg" alt="Dub's default keys: cues on the number row, echo out on T and Y, Quick Scratch on the home row, samples on the bottom row; left hand for deck A, right hand for deck B" width="100%">

To move a key, press **MAP**, click a control and press the key you want. A
button or a knob on a MIDI controller is learned the same way, and the first
**Traktor Kontrol X1** and the **F1** come with a map.

No turntables with you? An AlphaTheta **DDJ-FLX2** stands in for them and for the
mixer. Any other DJ controller can be taught in a picture: click a part, then move it on yours.

<img src="docs/images/controller.webp" alt="Map mode's picture of a DJ controller: two wheels, tempo faders, EQ, volumes, crossfader, PLAY and CUE, with the left wheel being learned" width="100%">

### Rips your vinyl

<img src="docs/images/rip-review.png" alt="A recorded side split into two tracks, TSOP by MFSB and Love Train by The O'Jays, ready to import" width="100%">

Drop the needle and Dub records the side. It starts with the music, stops at the
run-out and splits the tracks. Check the names, import, and you have tagged FLAC
files with BPM and key in your library. The whole side is kept, so you can split
it again later.

Dub can look the names up for you (AcoustID, MusicBrainz, Discogs). Ripping
itself never needs the network.

### Prepares your crates

<img src="docs/images/prep.png" alt="Prep: one deck with a wide waveform of Dub 420, eight cues, samples and a crate of dub and roots tunes" width="100%">

With no interface plugged in, Dub opens in **Prep**: one deck on your Mac's own
output for grids, cues and samples. The library has crates, smart crates,
ratings, colours and filters, and it finds duplicates and missing files.

### One-turntable dub

<img src="docs/images/dub-fx.webp" alt="The DUB FX table: BASS BIN filter, SEASICK phaser, THUNDER TANK spring reverb, Round Trip tape echo, the dub siren, sample pads and a red CHANGE RECORD button" width="430" align="right">

Play your records on one turntable and turn the other deck into a table of dub
gear: a stepped bass filter, a phaser, a tape echo that keeps the record's time,
a spring tank you can hit, the siren and your samples. Every switch and knob on
the picture works.

Press the red button to change the record. The echo holds the beat while you cue
the next one in your headphones. Press it again and the record is in.

It is new and off by default. Switch it on in **Preferences ▸ Alpha**, then read
[the manual page](https://docs.dubvinyl.com/dub-fx).

<br clear="right">

## Get Dub

<a href="https://github.com/kLOsk/dub/releases/latest/download/Dub-macOS-universal.zip"><img src="docs/images/download.svg" alt="Download Dub for Mac, the latest version" width="350"></a>

One app for Apple Silicon and Intel, macOS 13 or later.

1. Unzip it and drag **Dub** into **Applications**.
2. Open it. Dub is signed and checked by Apple, so it opens like any other app.
3. Allow the microphone when macOS asks. That is its name for your interface's
   inputs, where the timecode and your records come in.

<img src="docs/images/guide.png" alt="The welcome guide: two turntables and a mixer, deck A lit green because its timecode has arrived" width="460" align="right">

**A guide shows you round the first time.** It finds your interface, lights up
each turntable when its timecode arrives, and learns where your music is.

**Dub tells you when there is a new version** and installs it on a click, never
while music plays. It asks GitHub once a day and says nothing about you.

**After a crash** it shows you what a report would say, and sends it only if you
want it to.

Older versions are on the [releases page](https://github.com/kLOsk/dub/releases).

<br clear="right">

## Hardware

You need an audio interface with **at least 4 inputs and 4 outputs**, control
vinyl on each turntable, and a mixer with line inputs.

| | Role | Status |
|---|---|---|
| **Serato SL 3** | Interface | Tested, the reference rig |
| **Traktor Audio 6** | Interface | Tested |
| **Serato CV02** | Control vinyl | Tested |
| **Traktor MK1** | Control vinyl | Tested |
| **Traktor MK2** | Control vinyl; Dub reads its speed, not its position yet | Built, not yet played with a real record |
| **MWM Phase Essential** | Wireless, through its RCA outputs | Tested |
| **Traktor Kontrol X1** (first model), **F1** | Buttons, knobs and lights, straight over USB | Tested |
| **AlphaTheta DDJ-FLX2** | Stands in for turntables and mixer | Tested |
| **Other DJ controllers** | Stand in for turntables and mixer, once mapped | Built, not yet tried with a real one |
| **Other MIDI controllers** | Buttons and knobs, once mapped | Built, not yet tried with a real one |

Other class-compliant interfaces should work: pick each deck's channels in
**Preferences ▸ Audio** ([how to set one up](https://docs.dubvinyl.com/hardware#setting-up-your-interface)).
If yours is new to Dub, the guide offers to send its channels in, so the next
version knows it.

### Known gaps

- The live tempo of a THRU record can read drum'n'bass at two-thirds. Tap the BPM
  to correct it.
- There is no Windows or Linux version.

## Build it yourself

You need Xcode, stable Rust and [XcodeGen](https://github.com/yonaskolb/XcodeGen).

```bash
brew install xcodegen
git clone https://github.com/kLOsk/dub.git && cd dub
./scripts/bootstrap.sh                 # once: bindings and the Xcode project
make app APP_CONFIG=Release
open apple/build/Build/Products/Release/Dub.app
```

## Under the hood

A Rust engine, a SwiftUI and AppKit shell, and Metal waveforms drawn off the main
thread. UniFFI joins them (contract `dub_ffi::FFI_VERSION` **116**).

- **The audio thread is guarded.** It makes no allocations, locks or system
  calls. [`assert_no_alloc`](https://crates.io/crates/assert_no_alloc) checks
  that in the tests, and [`rt-audit`](tools/rt-audit) checks it in CI.
- **The timecode decoder is clean-room**, and it's tested against recordings of
  real control records.
- **The signal processing is pure Rust**: tempo, grid and key analysis, key lock,
  fingerprints and FLAC encoding, with no C libraries and no copyleft.
- **Over 2,300 Rust tests and 800 Swift tests**, with fuzzed library parsers.

<details>
<summary><b>The crates</b></summary>
<br>

| Crate | What it does |
|---|---|
| [`dub-engine`](crates/dub-engine) | The audio graph, decks and transport, THRU, real-time safety types |
| [`dub-audio`](crates/dub-audio) | CoreAudio input and output |
| [`dub-timecode`](crates/dub-timecode) | Serato CV02, Traktor MK1 and MK2 decoders |
| [`dub-dsp`](crates/dub-dsp) | Resamplers, filters, echo, siren and the DUB FX boxes |
| [`dub-stretch`](crates/dub-stretch) | Time-stretch for key lock |
| [`dub-bpm`](crates/dub-bpm) · [`dub-spectral`](crates/dub-spectral) · [`dub-peaks`](crates/dub-peaks) | Tempo and beat grid · key and spectrum · waveforms |
| [`dub-io`](crates/dub-io) · [`dub-encode`](crates/dub-encode) | Decoding · FLAC encoding and tags |
| [`dub-library`](crates/dub-library) · [`dub-fingerprint`](crates/dub-fingerprint) | The catalogue, imports and exports · duplicate detection |
| [`dub-rip`](crates/dub-rip) · [`dub-recognize`](crates/dub-recognize) | Vinyl ripping · looking up what was ripped (the only crate that uses the network) |
| [`dub-ffi`](crates/dub-ffi) · [`dub-cli`](crates/dub-cli) | Swift bindings · the `dub` command line |
| [`dub-controller`](crates/dub-controller) | What a DJ controller says, as moves of a turntable and a mixer: the DDJ-FLX2 by itself, any other once its parts are learned |
| [`dub-thru`](crates/dub-thru) | Placeholder for source detection |

The app is in [`apple/`](apple), and the parser fuzzers are in [`fuzz/`](fuzz).

</details>

<details>
<summary><b>The command line</b></summary>
<br>

```bash
cargo build --release -p dub-cli
./target/release/dub play --realtime track.mp3
./target/release/dub timecode-deck a.mp3 b.mp3 --device-profile "SL 3"
./target/release/dub scope --input-channels 3,4    # look at the timecode live
./target/release/dub rip --help                    # rip a side from the terminal
./target/release/dub export --help                 # rekordbox XML and M3U8
```

</details>

<details>
<summary><b>Everyday make targets</b></summary>
<br>

```bash
make test          # tests and clippy
make ci            # everything CI runs
make app           # build Dub.app (Debug)
make run-app       # build and open it
make rt-audit      # check the audio thread
make docs-check    # check the numbers and links in the docs
```

The rest are in the [Makefile](Makefile).

</details>

Start with [`docs/README.md`](docs/README.md) for the engineering docs. The
product spec is [`PRD.md`](docs/spec/PRD.md), the design is
[`ARCHITECTURE.md`](docs/spec/ARCHITECTURE.md), and what's being worked on now is
in [`CURRENT.md`](docs/history/CURRENT.md).

## Contributing

One person builds Dub so far, and help is welcome. Open an issue for bugs and
ideas, or a pull request against `main`. CI has to pass, and new code on the audio
path needs `assert_no_alloc` tests. Read the [PRD](docs/spec/PRD.md) first: it
says what Dub is for, and what it won't become.

## License

**MIT or Apache-2.0**, whichever suits you: [`LICENSE-MIT`](LICENSE-MIT),
[`LICENSE-APACHE`](LICENSE-APACHE). Why both, and what Dub depends on, is in
[`LICENSE-DEPENDENCIES.md`](docs/spec/LICENSE-DEPENDENCIES.md).
