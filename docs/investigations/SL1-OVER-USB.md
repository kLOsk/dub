# Rane SL 1 without a driver

Planned for 1.1 (Daniel, 2026-12-31: everything after the last rig round is 1.1).
Rane's driver for the SL 1 does not run on current macOS. Dub is to read and feed the
box itself; a driver for every app is not the goal.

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
| 8 | 3 in, 3 out | interrupt, a 28-byte HID report description, unread so far |

All audio endpoints are isochronous and adaptive, one packet a millisecond. The rate is
set by the usual request on the endpoint (`SET_CUR`, sampling frequency).

## What works

[`sl1-usb-probe.c`](sl1-usb-probe.c), a user-space program with no rights of its own, set
44.1 kHz and ran both inputs and both outputs (silence) together for three seconds while
the machine was compiling: 3,104 packets each way on every pair, none bad. The packets
hold 44 frames and every tenth 45, so the box runs at the Mac's USB clock. With nothing
playing the inputs read 1.1 of 32,768.

## Not known yet

- Which pair is which deck, and whether timecode comes in at a usable level.
- The latency that holds while the Mac is busy.
- What interface 8 says (the box has a switch and lights).
- Sleep, and the plug pulled while it plays.

## What it needs in Dub

`dub-audio` only knows CoreAudio devices. The SL 1 needs a second kind: its own thread
that turns USB packets into the same ring buffers, and an entry in the interface list.
