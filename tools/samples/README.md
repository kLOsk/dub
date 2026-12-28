# samples

The sounds Dub comes with: eight on the pads of a DJ who has none, all of them
in a **Dub Samples** crate. And one tune, **Speaker Box**, in the collection.

```bash
python3 tools/samples/make.py [<the folder with the voice's takes>]
# → apple/Dub/Resources/Samples and /Tunes
```

## What may go in

- **Daniel has heard it and picked it.** The first set (27 sounds: public
  domain, CC0 and synthesised) was built from pictures and measurements,
  listened to a day later, and thrown out whole.
- **It is ours, or its terms allow passing the file on.** Dub distributes what
  is in here, from a public repository. The famous "ahh", "fresh", "ah yeah"
  and "bass" are bits of records somebody owns, "royalty-free" packs usually
  allow use in music and not that, and the Mac's voices are licensed for
  private use.

## What is in

| Samples | Made by | |
|---|---|---|
| Siren ×5, Snare ×3, Laser ×2 | `src/bin/gear.rs` | Dub's own siren, snares and laser (`dub-dsp`), through the DUB FX table's echo and springs |
| Ahh | `src/bin/breath.rs` | Daniel's voice, 2026-12-27, said again by breath |
| Fresh, Scratch | `src/bin/word.rs` | the same, by a score of its own (`scores/`) |
| Ah Yeah, Bass | `src/bin/shout.rs` | Daniel's voice, cut at its cycles and sung to another tune |

Speaker Box is `src/bin/speaker_box.rs`: a riddim of our own, every note and
drum in that one file, through Dub's own echo and spring. Daniel picked it on
the launch page (2026-12-28), which plays its sixteen bars as a loop; as a tune
they go round twice and the echo rings out.

The words are shaped after the classic ones as far as measuring goes (how long,
which vowel when, how the pitch runs) and contain no sound of them. The scores
are written by hand from those measurements; Scratch has no original. The takes
are Daniel's and not in the repo.

`src/bin/clicks.rs` listens for crackle, and `make.py` writes nothing it finds
some in. What made the first words crackle: cycles of the voice laid side by
side that did not fit each other (`shout` now lines each one up with the one
before), and a drive that folded the tops of the "sh" (`word`'s `drive`).

It is a project of its own and not in the workspace: only its files ship.
