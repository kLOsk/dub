# Rane SL 1 without a driver

For 1.1. Rane's driver for the SL 1 does not run on current macOS, so Dub reads and feeds
the box itself. A driver for every app is not the goal.

## What the box is

Read off Daniel's box on 2027-01-01. USB `13e5:0001`, full speed, one configuration,
powered over USB. Every interface says class 255 (vendor), which is why macOS leaves it
alone, but the descriptors behind are USB Audio 1.0 with other labels:

| Interface | Endpoint | What |
| --- | --- | --- |
| 1, alt 1 | 1 out | stereo, 16 bit, 32 or 44.1 kHz |
| 2, alt 1 | 2 in | stereo, same |
| 4, alt 1 | 4 out | stereo, same |
| 5, alt 1 | 4 in | stereo, same |
| 7, alt 1 | 5 in | mono, same (the microphone by its terminal) |
| 8 | 3 in, 3 out | interrupt, 64 bytes of the maker's own: Phono and Line, below |

All audio endpoints are isochronous and adaptive, one packet a millisecond. The rate is
set by the usual request on the endpoint (`SET_CUR`, sampling frequency).

## What works

[`sl1-usb-probe.c`](sl1-usb-probe.c), a user-space program with no rights of its own, set
44.1 kHz and ran both inputs and both outputs (silence) together for three seconds while
the machine was compiling: 3,104 packets each way on every pair, none bad. The packets
hold 44 frames and every tenth 45, so the box runs at the Mac's USB clock. With nothing
playing the inputs read 1.1 of 32,768.

## How Dub does it

`crates/dub-audio/src/sl1/`, built 2027-01-01. Everything above `dub-audio` sees an
interface called "SL 1" with four channels each way and does not know the difference.

- **One real-time thread for all four streams**, woken by the Mac's clock every 2 ms:
  take in what came, render 88 frames, hand them over for 14 ms ahead. `AudioInput` and
  `AudioOutput` join the same thread, so a record through THRU finds the same fill in
  its ring every time. The engine is unchanged.
- **About 16 ms from the needle to the mixer**, against 21 ms on an SL 3 at 512 frames
  (both reckoned from the buffers, not measured with a click).
- **44.1 kHz only.** An engine for it is built at that rate (`only_sample_rate`).
- The time a block leaves comes from the stamps the kernel puts on finished packets,
  followed slowly (`BusClock`): one stamp is off by up to 0.14 ms. `GetBusFrameNumber`
  is a whole millisecond coarse.
- A timer leads, not the kernel's reports, which were seen 12 ms late. Led by them, 8 ms
  ahead was the least that held; led by the clock, 2 ms did on a quiet Mac and 3 with
  every core busy. The rest of the 14 is for the app: the engine's longest turn was 5 ms,
  at the moment a calibration ends, as a rule it is under 1, and one call into the USB
  side took up to 7. At 10 Daniel's first evening had holes.
- Nobody else can have the box meanwhile. Another Dub, or Scratch Live, is told it is in
  use.
- macOS never announces it as a sound card, so the app listens for the USB device itself
  (`UsbInterfaceWatch`).

Tried on the box, all with silence: ten seconds both ways on a quiet and on a fully busy
Mac, nothing lost; frozen for 20 and 300 ms and back by itself; killed while it played
and opened again at once.

## Phono and Line

The box has no switch for it; Scratch Live set it, one setting for both turntables. On
interface 8, `07 00` is Phono and `07 01` is Line. It answers with 64 bytes that start
`07 00` and `07 ff` in turn, within 15 ms, also while it plays. (`07 02` and `07 03` did the
same as `00` and `01`.) Dub sets it each time it opens the box, as chosen in
Preferences ▸ Audio, Phono until the DJ says otherwise (`set_sl1_phono`).

**Its Phono only amplifies, by about 35 dB. It leaves out the vinyl curve**, so a real
record through THRU was quiet and had no bass (Daniel). Dub adds the curve on Phono
(`curve.rs`), for the timecode too: everything above gets what an SL 3 brings. Measured
with a record on deck B, with and without; and the speed read off a worn control record
with key lock off got steadier, 1.9 % to 0.12 %. The box's THRU sockets carry the
turntable untouched, for the mixer's own phono input.

## How loud a record comes in

The same 57 s of the same jungle record, −11.2 LUFS through the SL 1 and −9.7 through the
SL 3: the box is 1.5 dB quieter. Another record came in at −22.7, which is the record, not
the box; Dub's songs leave at −13 to −14. An automatic level on THRU was built and taken out
the same evening: a loud record dropped in 10 dB too hot, and sides moved by 3 to 5 dB within
a second. A record goes through as it comes in, and the mixer's trim sets it (Daniel).

## The crackle of the first evening

Silence had hidden it. IOKit takes the packets of one transfer back to back, by the length
asked for. Dub laid them 184 bytes apart, the largest a packet can be, so the second of
each pair started one or two frames early, 500 times a second. The fake box of the tests
now takes them as IOKit does. Play a tone before calling an output done.

**On THRU it crackled on after that.** The box makes every tenth packet a long one and so
does Dub, but not the same ones, so a turn brought 88 frames where 89 had to be filled, or
89 for 88: a gap or a lost frame up to 200 times a second. Timecode does not mind, a record
passed through does. The input now keeps two frames back and hands on exactly what the turn
renders (`Ear::hand_on`).

**And a few more after that, on deck B only.** The kernel reports the second pair's packets
later than the first's. A turn began 0.4 ms after them, and four times a second they were
not in yet (counted on the box: 410 in 110 s). It now begins after 1 ms and waits up to one
more if it has to; none came late in 60 s, save for one stall with the Mac compiling.

Two smaller ones with the first: 88 frames were decoded as 64 and 24, and the 24 are half a wave
of the carrier (`decode_chunk` in `dub-engine`); and the reserve above.

## The graphics chip

On a MacBook Pro with two graphics chips the fast one takes 0.7 s to wake up, and for about
0.3 s of them the kernel refuses packets as too old (`0xe00002ee`, `PEG powerup` in its
log). Six wakings provoked on purpose cost 1.3 s of sound, none with the chip kept awake
(`GraphicsChipAwake`). It is not the SL 1: an SL 3 lost 0.2 s and was opened again, so the
chip is kept awake for every interface, in 1.0.1 too.

## Sleep and the plug

Tried by Daniel on 2027-01-01: the plug pulled and put back, and waking up, bring the song
back. macOS takes up to 19 s to fall asleep and a record on THRU played on until the USB
ports stopped, with a crackle. Dub now closes the interface at the first word of sleep
(`park_interface`).

## Not known yet

- **Short gaps about a minute apart** (14 to 270 ms), on the SL 1 from 22:02 to 22:31 on
  that evening. Packets were refused as with the graphics chip, but it was awake. A page in
  Chrome redraws in the same rhythm (60.7 s); that it is the cause is not shown. The SL 3 had
  none in two minutes. Wanted: half an hour of play with Chrome open and half an hour without,
  before the box is called `verified`.
- What else interface 8 can say, and the microphone. Dub leaves both alone.
