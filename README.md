<div align="center">

<img src="docs/images/banner.svg" alt="Dub: a record turning over a scrolling waveform" width="100%">

<h3>Timecode vinyl for scratch DJs and sound systems.</h3>

Two turntables, your own mixer, and real records through the software.<br>
Free and open source, for the Mac.

[**Download for Mac**](https://github.com/kLOsk/dub/releases/latest/download/Dub-macOS-universal.zip) &nbsp;·&nbsp; [**Manual**](https://dub-3ccc829c.mintlify.site) &nbsp;·&nbsp; [**Hardware**](#hardware) &nbsp;·&nbsp; [**Build it**](#build-it-yourself)

[![Release](https://img.shields.io/github/v/release/kLOsk/dub?include_prereleases&label=release&color=C49157&labelColor=14161B)](https://github.com/kLOsk/dub/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/kLOsk/dub/ci.yml?branch=main&label=ci&color=6FB04A&labelColor=14161B)](https://github.com/kLOsk/dub/actions/workflows/ci.yml)
[![macOS 13 or later](https://img.shields.io/badge/macOS-13%2B-5A8088?labelColor=14161B)](#get-dub)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-5A8088?labelColor=14161B)](#license)

</div>

<img src="docs/images/performance.png" alt="Dub with two dub tunes in time at 70 BPM: a four-beat loop on deck A, the dub siren firing, samples, and the library below" width="100%">

> [!WARNING]
> **Dub is a release candidate.** It plays, scratches, loops and rips on real
> turntables today, and it is still being proven one session at a time. Try it at
> home before you take it to a paying gig, and please [say what breaks](https://github.com/kLOsk/dub/issues).

## The part between your turntables and your mixer

- **Your mixer does the mixing.** There is no crossfader, EQ or gain on screen.
  Each deck has its own output pair, and you mix with your hands.
- **Real records play too.** Switch a deck to THRU and the record on the platter
  runs through Dub, with a live waveform, a live tempo and the echo on it.
- **The sound comes first.** The audio thread never allocates memory, takes a
  lock or waits, and every change is tested for that.
- **Your library stays yours.** Dub reads Serato, Traktor, rekordbox, Apple Music
  and Lexicon, never writes to them, and exports to rekordbox XML and M3U8.

## What it does

### Follows your hand

<img src="docs/images/strips.png" alt="Two waveform strips side by side with the phase meter between them, bar lines level" width="290" align="right">

**Serato CV02** and **Traktor** control vinyl, read by a decoder written from
scratch. Scratches, needle drops and long rewinds all work, because the whole
track sits in memory and plays backwards exactly as it plays forwards.

Each deck calibrates to its needle in about a second, tells you which record is
on it, and shows you when a cartridge or a cable is failing.

**Kicks, snares and hats have their own colours**, and the strips stretch with
the pitch fader. Two tunes in time scroll at the same speed, with their bar
lines level and the phase meter between them in green.

Every track gets a **BPM, a beat grid and a key**. If the 1 is in the wrong
place, tap the BPM on the beat where you hear it.

<br clear="right">

### Cues, loops and scratch tools

<img src="docs/images/deck.png" alt="Deck A: Concrete Jungle at 70 BPM with eight named cues and a four-beat loop running" width="500" align="right">

- **8 named cues** a track, including the ones you set in Serato, Traktor or
  rekordbox.
- **Loops** from 1/8 to 16 beats, on the grid.
- **Quick Scratch** puts a scratch sample under the needle in one press and
  parks your tune. The deck becomes the record: the sound printed round it, your
  marker on it, and your hand drawn against the beat. Press again and the tune
  is back.
- **Instant doubles** copy the playing tune to the other deck.
- **Echo out** drops the dry sound and lets the last beat ring.
- **Key lock** holds the pitch while you move the tempo.

<br clear="right">

### A dub siren and samples

<img src="docs/images/siren.png" alt="The dub siren on the rack bar, with its tail meter and the DUB knob at 55 %" width="460" align="right">

A siren you play like the box on a sound system: hold a key and it sounds, let
go and the echo carries it. Five tones, a big dub snare, a laser, and one DUB knob that
takes it deeper, slower and further into its own echo, in time with the tune.

Beside it are eight sample pads. They come loaded, with "ahh", "fresh",
"ah yeah" and "bass" to scratch, and sirens, a snare and a laser off Dub's own gear. Drop your own on top, or cut them
out of your tracks in Prep.

<br clear="right">

### Plays from the keyboard

<img src="docs/images/keys.svg" alt="Dub's default keys: cues on the number row, echo out on T and Y, Quick Scratch on the home row, samples on the bottom row; left hand for deck A, right hand for deck B" width="100%">

To move a key, press **MAP**, click a control and press the key you want.

### Rips your vinyl

<img src="docs/images/rip-review.png" alt="A ripped record side split into two tracks, TSOP by MFSB and Love Train by The O'Jays, ready to import" width="100%">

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
ratings, colours and filters. It finds duplicates and missing files, and it
names a tune that goes with the one playing, by key and tempo.

### One-turntable dub

Play your records on one turntable and turn the other deck into a table of dub
gear: a stepped bass filter, a phaser, a tape echo that keeps the record's time,
a spring tank you can hit, the siren and your samples. Press the red button, let
the echo hold the beat, cue the next record in your headphones, press it again. It is new and off by
default: **Preferences ▸ Alpha**, then
[the manual page](https://dub-3ccc829c.mintlify.site/dub-fx).

## Get Dub

**[Download Dub for Mac](https://github.com/kLOsk/dub/releases/latest/download/Dub-macOS-universal.zip)**,
one app for Apple Silicon and Intel, macOS 13 or later.

1. Unzip it and drag **Dub** into **Applications**.
2. Open it. Dub is signed and checked by Apple, so it opens like any other app.
3. Allow the microphone when macOS asks. That is its name for your interface's
   inputs, where the timecode and your records come in.

Older versions and release notes are on the
[releases page](https://github.com/kLOsk/dub/releases).

## Hardware

You need an audio interface with **at least 4 inputs and 4 outputs**, control
vinyl on each turntable, and a mixer with line inputs.

| | Role | Status |
|---|---|---|
| **Serato SL 3** | Interface | Tested, the reference rig |
| **Traktor Audio 6** | Interface | Tested |
| **Serato CV02** | Control vinyl | Tested |
| **Traktor MK1** | Control vinyl | Tested on recordings, not yet played in the app |
| **Traktor MK2** | Control vinyl, speed only | Not yet confirmed on a real pressing |
| **MWM Phase Essential** | Wireless, through its RCA outputs | Beta, measured on the rig, not yet played in the app |
| **Traktor Kontrol X1** (first model), **F1** | Buttons, knobs and lights, straight over USB | Tested |
| **AlphaTheta DDJ-FLX2** | Stands in for turntables and mixer | Tested |
| **Other DJ controllers** | Stand in for turntables and mixer, once mapped in map mode | Built, not yet tried with a real one |
| **Other MIDI controllers** | Buttons and knobs, mapped in map mode | Built, not yet tried with a real controller |

Other class-compliant interfaces should work: pick each deck's channels in
**Preferences ▸ Audio** ([how to set one up](https://dub-3ccc829c.mintlify.site/hardware#setting-up-your-interface)).

### Known gaps

- Live tempo on a THRU record can read drum'n'bass at two-thirds. Tap the BPM to
  correct it.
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
thread. UniFFI joins them (contract `dub_ffi::FFI_VERSION` **112**).

- **The audio thread is guarded.** It makes no allocations, locks or system
  calls. [`assert_no_alloc`](https://crates.io/crates/assert_no_alloc) checks
  that in the tests, and [`rt-audit`](tools/rt-audit) checks it in CI.
- **The timecode decoder is clean-room**, and it's tested against recordings of
  real control records.
- **The signal processing is pure Rust**: tempo, grid and key analysis, key lock,
  fingerprints and FLAC encoding, with no C libraries and no copyleft.
- **Nearly 2,000 Rust tests and over 450 Swift tests**, with fuzzed library
  parsers.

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
