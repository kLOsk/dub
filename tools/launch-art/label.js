// The launch screen's record and its paper label, drawn: the white label
// Daniel picked on 2026-12-28. Measured in points of a 1440 by 900 window; the
// app turns the label, draws the marker and stamps the version on it
// (`apple/Dub/About/LaunchRecordView.swift`, which has the same numbers).
const R = 690, LAB = 238, SCALE = 2, TAU = Math.PI * 2;
const SANS = '-apple-system, BlinkMacSystemFont, "SF Pro Display", "Helvetica Neue", Arial, sans-serif';
const sheet = (w, h = w) => { const c = document.createElement('canvas'); c.width = w; c.height = h; return [c, c.getContext('2d')]; };
const dice = seed => () => (seed = seed * 16807 % 2147483647) / 2147483647;
const spaced = (g, text, x, y, by) => { g.letterSpacing = by + 'px'; g.fillText(text, x, y); g.letterSpacing = '0px'; };
function pressVinyl() {
  const [c, g] = sheet(R * 2 * SCALE), rnd = dice(77); g.scale(SCALE, SCALE); g.translate(R, R);
  g.fillStyle = '#060607'; g.beginPath(); g.arc(0, 0, R, 0, 7); g.fill();
  const gaps = [LAB + 34, 372, 497, 604, R - 13];
  for (let r = LAB + 6; r < R - 3; r += 1.55) {
    const near = Math.min(...gaps.map(x => Math.abs(x - r))); if (near < 2.6) continue;
    g.strokeStyle = `rgb(255 255 255 / ${.028 + rnd() * .042})`; g.lineWidth = .7; g.beginPath(); g.arc(0, 0, r, 0, 7); g.stroke();
  }
  const shine = g.createConicGradient(-.62, 0, 0); for (const [a, o] of [[0, 0], [.035, .05], [.07, .17], [.105, .05], [.14, 0], [.5, 0], [.535, .05], [.57, .15], [.605, .05], [.64, 0], [1, 0]]) shine.addColorStop(a, `rgb(236 240 255 / ${o})`);
  g.fillStyle = shine; g.beginPath(); g.arc(0, 0, R - 2, 0, 7); g.fill();
  g.strokeStyle = '#3a3e47'; g.lineWidth = 1.4; g.beginPath(); g.arc(0, 0, R - .7, 0, 7); g.stroke();
  g.strokeStyle = 'rgb(0 0 0 / .8)'; g.lineWidth = 7; g.beginPath(); g.arc(0, 0, LAB + 3, 0, 7); g.stroke();
  return c;
}
// The label as it is on the launch screen; the app icon (`icon.js`) prints the same one with other
// places for its words. `word` and `size`: DUB's baseline and height; `turn`: where the small print
// starts, from twelve; `bare`: without the print that is too small to read.
function printLabel({ word = -58, size = 122, turn = -.02, bare = false } = {}) {
  const N = 1280, r = N / 2, u = r / LAB, rnd = dice(911), centred = () => { const [c, g] = sheet(N); g.translate(r, r); return [c, g]; };
  const [c, g] = centred(); g.fillStyle = '#e1dfd9'; g.fillRect(-r, -r, N, N);
  for (let i = 0; i < 70; i++) { const x = (rnd() - .5) * N, y = (rnd() - .5) * N, q = 60 + rnd() * 230, b = g.createRadialGradient(x, y, 0, x, y, q); b.addColorStop(0, i % 2 ? 'rgb(96 78 52 / .10)' : 'rgb(255 255 255 / .22)'); b.addColorStop(1, 'rgb(128 118 100 / 0)'); g.fillStyle = b; g.fillRect(x - q, y - q, q * 2, q * 2); }
  const px = g.getImageData(0, 0, N, N), d = px.data; for (let y = 0; y < N; y += 3) for (let x = 0; x < N; x += 3) { const n = (rnd() - .5) * 30; for (let v = 0; v < 3 && y + v < N; v++) for (let w = 0; w < 3 && x + w < N; w++) { const o = ((y + v) * N + x + w) * 4; d[o] += n; d[o + 1] += n; d[o + 2] += n; } } g.putImageData(px, 0, 0);
  g.lineCap = 'round'; for (let i = 0; i < 420; i++) { const x = (rnd() - .5) * N, y = (rnd() - .5) * N, a = rnd() * 7, l = 10 + rnd() * 34; g.strokeStyle = i % 3 ? 'rgb(86 72 50 / .17)' : 'rgb(255 255 255 / .45)'; g.lineWidth = 1.6; g.beginPath(); g.moveTo(x, y); g.quadraticCurveTo(x + Math.cos(a) * l, y + Math.sin(a) * l, x + Math.cos(a + .7) * l * 1.6, y + Math.sin(a + .7) * l * 1.6); g.stroke(); }
  const edge = g.createRadialGradient(0, 0, r * .74, 0, 0, r); edge.addColorStop(0, 'rgb(70 56 36 / 0)'); edge.addColorStop(1, 'rgb(70 56 36 / .32)'); g.fillStyle = edge; g.fillRect(-r, -r, N, N);
  const ring = (at, w, ink) => { g.strokeStyle = ink; g.lineWidth = w; g.beginPath(); g.arc(0, 0, at * r, 0, 7); g.stroke(); };
  ring(.31, 7, 'rgb(60 48 30 / .24)'); ring(.32, 5, 'rgb(255 255 255 / .55)');
  for (let i = 0; i < 40; i++) { const a = rnd() * 7, q = (.075 + rnd() * .16) * r; g.strokeStyle = `rgb(70 60 46 / ${.10 + rnd() * .22})`; g.lineWidth = 2 + rnd() * 3; g.beginPath(); g.arc((rnd() - .5) * 26, (rnd() - .5) * 26, q, a, a + .3 + rnd()); g.stroke(); }
  const [ic, i] = centred(); i.scale(u, u); i.textAlign = 'center'; i.fillStyle = '#17140f';
  i.font = `800 ${size}px ${SANS}`; if (size) spaced(i, 'DUB', size * 3 / 122, word, size * 6 / 122);
  i.font = `700 15px ${SANS}`; if (!bare) { spaced(i, 'SIDE A', -143, 5, 1); spaced(i, '33⅓ RPM', 143, 5, 1); }
  const rim = 'TIMECODE VINYL FOR SCRATCH DJS AND SOUND SYSTEMS   ·   FREE AND OPEN SOURCE   ·   MADE FOR THE MAC   ·   '; i.font = `600 11.5px ${SANS}`;
  const wide = [...rim].map(x => i.measureText(x).width), sum = wide.reduce((a, b) => a + b, 0), gap = (TAU * 217 - sum) / wide.length; let at = -Math.PI * .5 + turn;
  if (!bare) [...rim].forEach((x, n) => { const w = wide[n] + gap; at += w / 2 / 217; i.save(); i.rotate(at + Math.PI / 2); i.fillText(x, 0, -213); i.restore(); at += w / 2 / 217; });
  i.setTransform(1, 0, 0, 1, r, r); i.globalCompositeOperation = 'destination-out'; for (let n = 0; n < 5200; n++) { i.globalAlpha = .2 + rnd() * .55; i.beginPath(); i.arc((rnd() - .5) * N, (rnd() - .5) * N, .8 + rnd() * 2.3, 0, 7); i.fill(); }
  g.globalCompositeOperation = 'multiply'; g.drawImage(ic, -r, -r); g.globalCompositeOperation = 'destination-in'; g.fillStyle = '#000'; g.beginPath(); g.arc(0, 0, r - 1, 0, 7); g.fill();
  return c;
}
