# guide-art

The pictures of the welcome guide: two turntables, a mixer, a crate of records, the
record on its last page, and a laptop with Dub in Prep.

They are drawn, not photographed and not downloaded: no third-party art, no maker's
mark, nothing to license. The turntable has the parts of the one most DJs know, in
their places, and the plain dark look of the app's own controller (Daniel,
2026-12-30: the first one took it "too literally").

```bash
node tools/guide-art/bake.mjs          # → apple/Dub/Resources/Guide, about 15 s; needs Google Chrome
node tools/guide-art/bake.mjs crate    # one of rig, crate, play
node tools/guide-art/bake.mjs prep screen.png
```

| File | |
|---|---|
| `rig.js` | the turntable, its arm and the mixer, each a picture of its own |
| `crate.html` | the crate, full and empty |
| `bake.mjs` | drives headless Chrome (`../rig-art/cdp.mjs`) and writes the files |

`guide.json` in the output is what the app reads: where every piece goes, in points
of the 860 × 330 a page's picture is. The arm turns in the app, the green ring lies
over a turntable that has its timecode, and every bin of the crate shows its slice of
the full or the empty one.

`prep` puts a picture of Dub's window into a laptop. Take it from a copy of Dub with a
library of invented names (`DUB_DATA_DIR`): other people's artists and titles have no
place in the app.

After a bake, run `OnboardingTests` and look at the pictures.
