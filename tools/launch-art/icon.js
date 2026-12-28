// The app icon: the launch screen's sticker on black, round, with DUB under the spindle and the orange
// marker over the edge into the white, short of the spindle (Daniel, 2026-12-28; four drawings before it,
// flat marks and gear among them, were turned down). 1024 by 1024 with the body 824 and corners of 185,
// Apple's own proportions, so it stands level with its neighbours in the Dock.
const SIDE = 1024, MID = SIDE / 2, ORANGE = '#ffb45c';
// Four drawings: print that cannot be read at a size is not on it, and below that the marker, the word and
// the spindle grow. The orange deepens as the marker gets down to a pixel or two.
const FACES = {
  large: { r: 346, label: { word: 146, turn: .158 }, marker: [32, 27, 142, ORANGE], pin: 23 },
  mid: { r: 346, label: { word: 146, bare: true }, marker: [32, 27, 142, ORANGE], pin: 23 },
  small: { r: 354, label: { word: 168, size: 138.5, bare: true }, marker: [50, 44, 118, '#ffa33a'], dot: 34 },
  tiny: { r: 362, label: { size: 0, bare: true }, marker: [66, 60, 122, '#ff9a2a'], dot: 60 },
};
const body = g => { g.beginPath(); g.roundRect(100, 100, 824, 824, 185); };
const circle = (g, r) => { g.beginPath(); g.arc(MID, MID, r, 0, 7); };
function black(g) {
  const fill = g.createLinearGradient(0, 100, 0, 924), rim = g.createLinearGradient(0, 100, 0, 924);
  fill.addColorStop(0, '#25272b'); fill.addColorStop(.5, '#131417'); fill.addColorStop(1, '#0b0c0e');
  rim.addColorStop(0, 'rgb(255 255 255 / .26)'); rim.addColorStop(.35, 'rgb(255 255 255 / .05)'); rim.addColorStop(1, 'rgb(0 0 0 / .5)');
  g.fillStyle = fill; body(g); g.fill();
  g.save(); body(g); g.clip(); g.lineWidth = 5; g.strokeStyle = rim; body(g); g.stroke(); g.restore();
}
function sticker(g, { r, label }) {
  g.save(); g.shadowColor = 'rgb(0 0 0 / .75)'; g.shadowBlur = 26; g.shadowOffsetY = 12; g.fillStyle = '#e1dfd9'; circle(g, r); g.fill(); g.restore();
  g.drawImage(printLabel(label), MID - r, MID - r, r * 2, r * 2);
}
// Tape: from the icon's top edge to `short` of the middle, with the shadow of something stuck on.
function marker(g, [top, bottom, short, ink]) {
  g.save(); body(g); g.clip(); g.shadowColor = 'rgb(40 26 8 / .5)'; g.shadowBlur = 9; g.shadowOffsetY = 3; g.fillStyle = ink;
  g.beginPath(); g.moveTo(MID - top / 2, 90); g.lineTo(MID + top / 2, 90); g.lineTo(MID + bottom / 2, MID - short); g.lineTo(MID - bottom / 2, MID - short); g.fill(); g.restore();
}
function spindle(g, { pin, dot }) {
  if (dot) { g.fillStyle = '#17140f'; circle(g, dot); g.fill(); return; }
  const steel = g.createRadialGradient(MID - pin * .35, MID - pin * .4, 0, MID, MID, pin);
  steel.addColorStop(0, '#f4f6fa'); steel.addColorStop(.35, '#aeb4bf'); steel.addColorStop(1, '#3d424c');
  g.save(); g.shadowColor = 'rgb(0 0 0 / .55)'; g.shadowBlur = pin * .5; g.shadowOffsetY = pin * .3; g.fillStyle = steel; circle(g, pin); g.fill(); g.restore();
}
function drawIcon(name) {
  const [c, g] = sheet(SIDE), face = FACES[name];
  black(g); sticker(g, face); marker(g, face.marker); spindle(g, face);
  return c;
}
