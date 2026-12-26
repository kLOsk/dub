# DDJ-FLX2: what it says

Read off Daniel's own on 2026-12-26, control by control, with a voice asking for
each one. Decided and not built yet: PRD §5.6. AlphaTheta's message list was not
to be had, so this is the source.

## On the Mac

- USB 2B73:8007, no driver: `AppleUSBAudio` and `AppleMIDIUSBDriver`. It also has
  an HID interface, not read yet (below).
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
127 (all 30, seen by Daniel). Every knob and fader is 14 bit: the coarse half on
CC n, then the fine half on CC n + 32, 0…16383.

| Control | Left | Right |
|---|---|---|
| PLAY · CUE | `90 0B` · `90 0C` | `91 0B` · `91 0C` |
| BEAT SYNC · SHIFT | `90 58` · `90 3F` | `91 58` · `91 3F` |
| Headphone cue | `90 54` | `91 54` |
| Pads 1–8, first mode | `97 00`…`07` | `99 00`…`07` |
| HIGH · MID · LOW | `B0 07` · `0B` · `0F` | `B1 07` · `0B` · `0F` |
| CFX | not caught, `B6 17` by symmetry | `B6 18` |
| Volume | not caught, `B0 13` by symmetry | `B1 13` |
| Tempo | `B0 00` | `B1 00` |
| Jog, touched | `90 36` | `91 36` |
| Jog, turned by the top | `B0 22` | `B1 22` |
| Jog, turned by the rim | `B0 21` | as the left, not tried |

In the middle: crossfader `B6 1F`, master level `B6 08`, headphone level `B6 0D`,
and two buttons, `96 01` and `96 63` (Smart Fader and master cue, which is which
to be seen).

**The jog.** 65 is a step right, 63 a step left, one step to a message, at a pace
of one every 2–6 ms. Three turns by hand gave 408, 411 and 425 steps: about 410 to
a turn, to be measured over ten. At 33⅓ that is some 4.4 ms of record to a step,
which is coarse: a scratch needs the steps smoothed into a speed. The top goes on
sending while it is let go and spins, the touch note says whether a hand is on it.

## Still open

- **The jogs over HID (Daniel asked, 2026-12-26).** What its HID port offers is
  not known: it was unplugged by the time of the question. Look at the report
  descriptor and at what comes in while a wheel turns. Finer or faster steps
  than MIDI's, sent openly: use them for the jogs and leave the rest on MIDI. If
  it is only there for a maker's unlocking, as on the DJM-250MK2, let it be.
- Whether the two level knobs also turn the sound down in the box, or only say so.
- The other pad modes, and what SHIFT changes.
- Asking for the position of the faders at the start.
