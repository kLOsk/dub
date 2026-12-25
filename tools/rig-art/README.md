# rig-art

The pictures of the DUB FX table: the wood, the seven boxes, their knobs,
switches, lamps and buttons in every state.

They are drawn, not photographed and not downloaded. `scene.js` describes each
box as a height map, a colour map and a gloss map, and one light falls on all of
them, so a knob baked today sits in the same light as the box it lands on. No
third-party art, no maker's mark, nothing to license.

```bash
cd tools/rig-art
node bake.mjs          # → apple/Dub/Resources/Rig, about 15 s; needs Google Chrome
```

`bake.mjs [out folder] [pixels per point] [table]` — the app ships 2.4 pixels a
point; any third word bakes the bare table alone, for a quick look.

| File | |
|---|---|
| `scene.js` | the table: sizes, colours, materials, where everything sits |
| `bake.html`, `bake.js` | render the pieces and cut them out |
| `bake.mjs`, `cdp.mjs` | drive headless Chrome and write the files |

`rig.json` in the output is what the app reads: the table's size in points and
the place of every piece. Move a knob in `scene.js` and it moves in the app, its
click area with it. Text that changes (sample names, keys, the needle, the
tape) is drawn by the app (`apple/Dub/Rig/RigBoard.swift`).

After a bake, run `RigTableSnapshotTests` and look at the two pictures.
