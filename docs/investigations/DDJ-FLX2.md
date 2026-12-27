# DDJ-FLX2: what it says

Read off Daniel's own on 2026-12-26, control by control, with a voice asking for
each one. What it does in Dub: PRD §5.6. AlphaTheta's message list was not to be
had, so this is the source; the whole first walk is a test
(`crates/dub-controller/testdata/flx2-walk.txt`).

## On the Mac

- USB 2B73:004D, no driver: `AppleUSBAudio` and `AppleMIDIUSBDriver`. It also has
  an HID interface, of no use here (below).
- Sound card: **4 out, 0 in**, 44.1 / 48 kHz, 16 / 24 bit. Published latency 48
  frames, safety offset 73. Two sockets, so 1+2 master and 3+4 headphones, by
  every sign and not yet heard.
- Dub already opens it as an unknown interface and sums both decks onto 1+2.
- One MIDI port each way, "DDJ-FLX2". It says nothing on its own, so where its
  faders stand is unknown until they move. Whether it can be asked is open.

## Messages

Left deck channel 1 (`90` / `B0`), right deck channel 2 (`91` / `B1`), the middle
channel 7 (`96` / `B6`), pads channel 8 left (`97`) and 10 right (`99`). Buttons
are notes, 127 down and 0 up, and each lights up when its own note comes back with
127 (all 30, seen by Daniel). It cannot glow: on or off. Every knob and fader is 14 bit: the coarse half on
CC n, then the fine half on CC n + 32, 0…16383.

| Control | Left | Right |
|---|---|---|
| PLAY · CUE | `90 0B` · `90 0C` | `91 0B` · `91 0C` |
| BEAT SYNC · SHIFT | `90 58` · `90 3F` | `91 58` · `91 3F` |
| Headphone cue | `90 54` | `91 54` |
| Pads 1–8, first mode | `97 00`…`07` | `99 00`…`07` |
| HIGH · MID · LOW | `B0 07` · `0B` · `0F` | `B1 07` · `0B` · `0F` |
| CFX | `B6 17` | `B6 18` |
| Volume | `B0 13` | `B1 13` |
| Tempo | `B0 00` | `B1 00` |
| Jog, touched | `90 36` | `91 36` |
| Jog, turned by the top | `B0 22` | `B1 22` |
| Jog, turned by the rim | `B0 21` | `B1 21` |

In the middle: crossfader `B6 1F`, master level `B6 08`, headphone level `B6 0D`,
SMART FADER `96 01` and MASTER `96 63` (the room in the headphones).

**With SHIFT held** (a second and a third walk; SHIFT itself still says `3F`):

| Control | Left | Right |
|---|---|---|
| PLAY · CUE | `90 47` · `90 48` | `91 47` · `91 48` |
| Jog, touched | `90 67` | `91 67` |
| Jog, turned by the top (SEARCH) | `B0 29` | `B1 29` |
| Jog, turned by the rim | `B0 21`, as without | `B1 21` |
| Headphone cue | `90 08` | `91 07` |
| BEAT SYNC | `90 2A` | `91 2A` |

SHIFT and MASTER is SMART CFX, `96 00`. BEAT SYNC alone says `58` for a tap and
`5C` when it is held a little longer, so a button on it needs both.

**The pads.** SHIFT and BEAT SYNC, then pad 1–4 picks what the eight are. The unit
says which with a note of its own (`90 00` hot cue, `05` pad FX, `01` loop, `03`
sampler), and from then on the pads say other notes, so Dub never has to remember
the mode:

| Mode | Pads 1–8, on `97` / `99` | with SHIFT |
|---|---|---|
| HOT CUE | `00`…`07` | the same notes on `98` / `9A` |
| PAD FX | `10`…`17` | |
| LOOP | `60`…`67` | |
| SAMPLER | `30`…`37` | |

`9A` for the right side is taken from the left's `98` and was not pressed.
**The jog.** 65 is a step right, 63 a step left. Five turns by hand gave 2,073
steps, so **about 415 to a turn**, 0.87° each. At 33⅓ that is some 4.3 ms of
record to a step, which is coarse: a scratch needs the steps smoothed into a
speed. A message is mostly one step and comes every 2–6 ms; scratched as fast as
Daniel could it was up to 540 steps a second, now and then two in one message
(62), and a scratch out and back came to -26 steps in 1,600. The touch note says
whether a hand is on the top.

**The jogs over HID (Daniel asked, 2026-12-26): no.** The port is one nameless
64-byte pipe each way (usage page FFA0). Not one report came out of it while both
wheels, a button, a knob and a fader were worked and MIDI said all of it. Most
likely it answers only when asked the right thing, and nothing public was found
that says what; it was not written to, and is not to be guessed at. MIDI is what the FLX2 has.

## Still open

- Whether the two level knobs also turn the sound down in the box, or only say so.
  Dub does nothing with them for now.
- Asking for the position of the faders at the start. Until one is moved Dub takes
  the volumes as open and everything else as in the middle.
- The delay from a hand to the sound, and how the wheels feel under a scratch.
