# launch-art

The record on Dub's launch screen: the vinyl and its paper label, drawn, no
third-party art.

```bash
cd tools/launch-art
node bake.mjs          # → apple/Dub/Resources/Launch, a few seconds; needs Google Chrome
```

`label.js` is the drawing. The app turns the label and adds what changes: the
orange marker, and the TEST PRESSING stamp with the version, which goes with
1.0 (`apple/Dub/About/LaunchRecordView.swift`). After a bake, run
`LaunchScreenTests` and look at the pictures.

## The app icon

The same sticker, drawn by the same code: `icon.js` prints the label with DUB
at the bottom and puts the marker and the spindle on it. Four drawings, because
the small print is a smear at 128 points and the word at 16:

```bash
scripts/generate-app-icon.sh   # → AppIcon.appiconset and AppIcon.icns
```
