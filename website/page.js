const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
const calm = matchMedia('(prefers-reduced-motion: reduce)');
const BEAT = 60 / 70, SECONDS = 64 * BEAT, COLS = 150, PX = COLS / BEAT, DEG = 200;      // 33 1/3 rpm is 200 degrees a second
const CUE = ['#d46fa8', '#5a8fc8', '#6fb04a', '#e08a3c', '#9b6fd1'], CUES = [0, 2, 4, 8, 12].map(bar => bar * 4 * BEAT);
const TUNES = [['Speaker Box', 'Made for this page'], ['Speaker Box Version', 'The other side']];
const SAMPLES = ['Ahh', 'Fresh', 'Ah Yeah', 'Bass', 'Siren Stab', 'Siren Dive', 'Snare Fat Thunder', 'Laser Dub'];
const LENGTHS = [0.125, 0.25, 0.5, 1, 2, 4, 8, 16];
const TURN = 1.8, TINT = ['#c9824a', '#5f8fc9', '#6fa84f', '#c9c5bb'];                       // one turn of the record in seconds; the labels' paper
const wrap = (x, n) => ((x % n) + n) % n, mid = (a, x, b) => Math.min(b, Math.max(a, x));

/* ---- the deck: the record at the top, the panel over the keyboard and the DUB FX table play the same one ---- */
const deck = { pos: 0.02, turn: 0.02, v: calm.matches ? 0 : 1, on: !calm.matches, hand: false, target: 0, echo: false, side: 0, cut: -1, lo: 0, len: 0, under: 0, change: 0, held: 0, levels: [0, 0, 0], wheels: [0, 0], round: 1, playing: 0 };
let node = null, seen = null;
const say = (m, move) => node && node.port.postMessage(m, move || []);
function step(dt) {                                                    // the same motion sound.js runs, for a page that is still silent
  for (let n = Math.max(1, Math.ceil(dt / 0.002)), h = dt / n; n--;) {
    deck.v += deck.hand ? ((deck.target - deck.turn) / 0.025 - deck.v) * (1 - Math.exp(-h / 0.004)) : ((deck.on ? 1 : 0) - deck.v) * (1 - Math.exp(-h / 0.11));
    deck.turn += deck.v * h; deck.pos += deck.v * h;
  }
  deck.under = deck.pos;
}
function follow(now) {                                                  // what the audio thread last said, carried on to this frame
  const [m, t] = seen, age = Math.min(0.06, (now - t) / 1000), side = deck.side; Object.assign(deck, m);
  deck.turn += m.v * age; deck.pos += m.v * age; if (m.cut < 0) deck.under = deck.pos; else { deck.under += m.runs ? age : 0; if (!plate.every) deck.pos = Math.min(deck.pos, waves ? waves[m.cut].secs / plate.rate : 1); }
  if (m.len && deck.pos >= m.lo + m.len) deck.pos -= m.len;
  if (m.side !== side) sizeMap();
}
const hold = on => { deck.hand = on; if (on) deck.target = deck.turn; say({ hand: on }); };
const pull = by => { deck.target += by; say({ by }); };
const start = on => { deck.on = on; say({ on }); };

const disc = $('#disc'), spin = $('#spin'); let last = 0;
const angle = el => e => { const r = el.getBoundingClientRect(); return Math.atan2(e.clientY - r.top - r.height / 2, e.clientX - r.left - r.width / 2) * 180 / Math.PI; };
const moves = e => { const c = e.getCoalescedEvents?.(); return c?.length ? c : [e]; };
function scratch(el, at, by) {
  el.addEventListener('pointerdown', e => { if (e.button) return; e.preventDefault(); el.setPointerCapture(e.pointerId); el.classList.add('held'); last = at(e); hold(true); });
  el.addEventListener('pointermove', e => { if (deck.hand) for (const p of moves(e)) { const a = at(p); pull(by(a - last)); last = a; } });
  for (const t of ['pointerup', 'pointercancel']) el.addEventListener(t, () => { if (deck.hand) { el.classList.remove('held'); hold(false); } });
}
const round = el => scratch(el, angle(el), d => (d > 180 ? d - 360 : d < -180 ? d + 360 : d) / DEG);
round(disc); const plat = $('.plat'), spin2 = $('.spin2'); round(plat);
$$('.wave').forEach(w => scratch(w, e => e.clientY, d => d / PX));                 // down is forward, as on the app's own strips
disc.addEventListener('keydown', e => { const by = { ArrowLeft: -0.25, ArrowRight: 0.25 }[e.key]; if (by) { e.preventDefault(); deck.pos += by; say({ skip: by }); } });

/* ---- waveforms: Dub's three colours, low red, middle green, high violet ------------------------- */
const smooth = (a, b, x) => { x = mid(0, (x - a) / (b - a), 1); return x * x * (3 - 2 * x); };
function hue(lo, mi, hi, pk) {
  const c = [lo, mi * 2.1, hi * 4.6], m = Math.max(...c, 1e-4), w = c.map(x => (x / m) ** 1.45);
  const L = [255, 31, 61], M = [20, 240, 56], T = [148, 92, 255], rgb = [0, 1, 2].map(i => w[0] * L[i] + w[1] * M[i] + w[2] * T[i]), top = Math.max(...rgb), b = 0.42 + 0.58 * smooth(0.04, 0.5, pk);
  return `rgb(${rgb.map(x => Math.round(x / top * 255 * b)).join(' ')})`;
}
const TILE = 1200, TALL = 128, sides = [null, null]; let waves = null;
function tile(peaks, from, n) {
  const c = document.createElement('canvas'); c.width = n; c.height = TALL * 2; const g = c.getContext('2d');
  for (let i = 0; i < n; i++) { const k = (from + i) * 4, [p, l, m, h] = [0, 1, 2, 3].map(j => peaks[k + j] / 255), y = Math.max(1, p * TALL * 0.92); g.fillStyle = hue(l, m, h, p); g.fillRect(i, TALL - y, 1, y * 2); }
  return c;
}
/* Three strips: deck A and B inside the picture of the app, as wide as it draws them (`wide`, in its own points), and the one beside the keyboard. */
const strips = [[$('.live.a'), 243, 0.147], [$('.lane canvas'), 0, 0.27], [$('.live.b'), 243, 0.147]].map(([el, wide, line]) => ({ el, g: el.getContext('2d'), w: 0, h: 0, r: 1, wide, line }));
const ro = new ResizeObserver(() => {
  for (const s of strips) { s.r = Math.min(3, devicePixelRatio || 1); s.w = s.el.clientWidth; s.h = s.el.clientHeight; s.el.width = s.w * s.r; s.el.height = s.h * s.r; if (s.wide && s.w) { const k = s.w / s.wide; s.r *= k; s.h /= k; s.w = s.wide; } }
  sizeMap(); sleeves();
});
strips.forEach(s => ro.observe(s.el));
/* Time runs down the strip and the play line sits a quarter from the top: what is coming rises towards it. Everything is drawn lying down (x is time) and the canvas is turned. */
function draw({ g, w, h, r, line }, other) {
  g.setTransform(0, r, r, 0, 0, 0); g.fillStyle = '#121214'; g.fillRect(0, 0, h, w);
  const x0 = Math.round(h * line), at = (other ?? deck.pos) * PX - x0, flags = [], tiles = sides[other === undefined ? deck.side : 1]?.tiles;
  if (deck.cut >= 0 && other === undefined) {
    const s = waves?.[deck.cut]; if (s) {
      const long = s.secs / plate.rate * PX, every = plate.every ? turns() * TURN * PX : 1e9;
      for (let n = plate.every ? Math.floor(at / every) : 0; n * every < at + h && (plate.every || !n); n++) { const x = n * every - at; g.drawImage(s.tile, x, 0, long, w); g.fillStyle = '#ffb45c'; g.fillRect(x - 1, 0, 2, w); }
    }
  }
  else if (tiles) {
    for (let t = Math.floor(at / TILE); t * TILE < at + h; t++) g.drawImage(tiles[wrap(t, tiles.length)], t * TILE - at, 0, TILE + 0.5, w);
    if (deck.len && other === undefined) { const a = deck.lo * PX - at, n = deck.len * PX; g.fillStyle = 'rgb(79 209 139 / .17)'; g.fillRect(a, 0, n, w); g.fillStyle = '#4fd18b'; g.fillRect(a, 0, 2, w); g.fillRect(a + n - 1, 0, 2, w); }
    for (let b = Math.ceil(at / COLS); b * COLS < at + h; b++) {
      const bar = wrap(b, 4) === 0, x = Math.round(b * COLS - at); g.fillStyle = bar ? '#c49157' : 'rgb(230 232 236 / .55)';
      g.fillRect(x, 0, bar ? 2 : 1, bar ? w : w * 0.14); if (!bar) g.fillRect(x, w * 0.86, 1, w * 0.14);
    }
    if (other === undefined) for (const [i, c] of CUES.entries()) for (let x = (c + Math.floor(at / PX / SECONDS) * SECONDS) * PX - at; x < h; x += SECONDS * PX) if (x > -20) { g.fillStyle = CUE[i]; g.fillRect(x, 0, 2, w); g.fillRect(x, 0, 16, 16); flags.push([i + 1, x]); }
  }
  g.fillStyle = '#f0e8d8'; g.fillRect(x0 - 1, 0, 2, w);
  for (const [y, k] of [[0, 1], [w, -1]]) { g.beginPath(); g.moveTo(x0 - 7, y); g.lineTo(x0 + 7, y); g.lineTo(x0, y + 8 * k); g.fill(); }
  g.setTransform(r, 0, 0, r, 0, 0); g.fillStyle = '#0b0c0f'; g.font = '700 11px system-ui'; for (const [n, y] of flags) g.fillText(n, 5, y + 12);
}
/* The phase meter between them: each deck's mark against the other's, late above the line and early below, green when they are together (PhaseMeter.swift). */
const meter = $('.live.ph'), mg = meter.getContext('2d'); let other = deck.pos;
function phase() {
  const k = Math.min(3, devicePixelRatio || 1) * meter.clientWidth / 68, W = Math.round(68 * k), H = Math.round(332 * k); if (!k) return; if (meter.width !== W) { meter.width = W; meter.height = H; }
  const early = wrap((deck.pos - other) / BEAT + 0.5, 1) - 0.5, on = Math.abs(early) * BEAT < 0.012; mg.setTransform(k, 0, 0, k, 0, 0);
  mg.fillStyle = '#0b0c0f'; mg.fillRect(0, 0, 68, 332); mg.beginPath(); mg.roundRect(23, 5, 22, 322, 11); mg.fillStyle = '#1b1e24'; mg.fill(); mg.strokeStyle = '#2b2f38'; mg.lineWidth = 2; mg.stroke();
  mg.fillStyle = '#2b2f38'; for (const y of [85, 246]) { mg.fillRect(15, y, 8, 2); mg.fillRect(45, y, 8, 2); }
  mg.fillStyle = '#f0e8d859'; mg.fillRect(0, 165, 68, 2); mg.fillStyle = '#f0e8d8'; mg.fillRect(11, 165, 46, 2);
  if (deck.cut < 0) for (const [x, e, c] of [[6, early, '#c49157'], [36, -early, '#5a8088']]) { mg.beginPath(); mg.roundRect(x, 161 + e * 322, 26, 10, 5); mg.fillStyle = on ? '#6fb04a' : c; mg.fill(); }
}
const get = u => fetch(u).then(r => { if (!r.ok) throw new Error(u); return r.arrayBuffer(); });
const bytes = u => get(u).catch(() => new Promise(r => setTimeout(r, 900)).then(() => get(u)));                  // one more try: a phone on the move drops things
const FILES = ['riddim', 'version'];
const look = side => bytes(`${FILES[side]}.peaks`).then(b => { const peaks = new Uint8Array(b), tiles = []; for (let t = 0; t < peaks.length / 4; t += TILE) tiles.push(tile(peaks, t, TILE)); sides[side] = { peaks, tiles }; sizeMap(); });
look(0); look(1);
const map = $('.map');
function sizeMap() {
  const c = $('canvas', map), w = c.clientWidth, h = c.clientHeight, peaks = sides[deck.side]?.peaks; if (!peaks || !w) return;
  c.width = w * 2; c.height = h * 2; const g = c.getContext('2d'), n = peaks.length / 4; g.scale(2, 2);
  const f = g.createLinearGradient(0, 0, 0, h); f.addColorStop(0, '#c49157'); f.addColorStop(1, '#806341'); g.fillStyle = f; g.beginPath(); g.moveTo(0, h);
  for (let x = 0; x <= w; x++) { const a = Math.floor(x / (w + 1) * n), b = Math.max(a + 1, Math.floor((x + 1) / (w + 1) * n)); let s = 0; for (let k = a; k < b; k++) s += peaks[k * 4]; g.lineTo(x, h - 2 - s / (b - a) / 255 * h * 1.4); }
  g.lineTo(w, h); g.fill(); CUES.forEach((t, k) => { g.fillStyle = CUE[k]; g.fillRect(t / SECONDS * w, 0, 2, h); });
}
map.addEventListener('pointerdown', e => { const r = map.getBoundingClientRect(), t = (e.clientX - r.left) / r.width * SECONDS; act(() => say({ cue: t })); });

/* ---- the samples' shapes: a row of bars on a pad, and the real thing on the strip ----------------- */
const looked = bytes('samples.peaks').then(b => {
  const n = new DataView(b).getUint16(0, true), cols = new Uint16Array(b, 2, n), all = new Uint8Array(b, 2 + n * 2); let from = 0;
  waves = [...cols].map(c => { const t = { secs: c / 350, peaks: all.subarray(from * 4, (from + c) * 4), tile: tile(all, from, c), bars: Array.from({ length: 34 }, (_, i) => { let m = 0; for (let k = Math.floor(i / 34 * c); k < (i + 1) / 34 * c; k++) m = Math.max(m, all[(from + k) * 4]); return m / 255; }) }; from += c; return t; });
  $$('.smp').forEach((el, i) => { const top = Math.max(...waves[i].bars); $('path', el).setAttribute('d', waves[i].bars.map((v, x) => { const y = Math.max(0.6, v / top * 9); return `M${x * 3 + 1} ${10 - y}V${10 + y}`; }).join('')); });
  sleeves();
});

/* ---- Quick Scratch: the deck is the record (ScratchRecord.metal) ------------------------------------
   The sound is printed round it against the clock, so it turns clockwise under the needle at the top. The marker is where it starts. */
const pic = src => Object.assign(new Image(), { src }), own = { record: pic('img/record.webp'), label: pic('img/label.webp') };   // what lies there until a sleeve is pressed
const plate = { el: $('.plate'), every: true, tone: 0, rate: 1, face: null, of: '' }, pen = { el: $('.pen canvas'), trail: [] };
const turns = () => Math.ceil(waves[deck.cut].secs / plate.rate / TURN - 1e-6);
round(plate.el);
function paper(size, c, name, secs) {
  const f = document.createElement('canvas'); f.width = f.height = size; const g = f.getContext('2d'), R = size / 2; let seed = 7; const rnd = () => (seed = seed * 16807 % 2147483647) / 2147483647;
  g.beginPath(); g.arc(R, R, R, 0, 7); g.clip(); g.fillStyle = c; g.fillRect(0, 0, size, size);
  for (let i = 0; i < size * 5; i++) { g.fillStyle = rnd() > 0.5 ? '#ffffff14' : '#2a1d0c16'; g.fillRect(rnd() * size, rnd() * size, 1 + rnd() * size / 60, 1 + rnd()); }
  const edge = g.createRadialGradient(R, R, R * 0.6, R, R, R); edge.addColorStop(0, '#0000'); edge.addColorStop(1, '#2a1d0c66'); g.fillStyle = edge; g.fillRect(0, 0, size, size);
  g.strokeStyle = '#3c301e60'; g.lineWidth = Math.max(1, size / 130); g.beginPath(); g.arc(R, R, R * 0.3, 0, 7); g.stroke(); if (!name) return f;
  g.fillStyle = '#17140f'; g.textAlign = 'center'; let px = size * 0.24; do g.font = `900 ${px}px system-ui`; while (g.measureText(name).width > size * 0.76 && (px *= 0.95)); g.fillText(name, R, R * 0.64);
  g.font = `600 ${size * 0.085}px ui-monospace, Menlo, monospace`; g.fillText(secs.toFixed(2), R * 0.42, R * 1.06);
  g.save(); g.translate(R, R * 1.55); g.rotate(-0.06); g.strokeStyle = g.fillStyle = '#7a3413'; g.lineWidth = size / 70; g.strokeRect(-size * 0.13, -size * 0.07, size * 0.26, size * 0.14); g.font = `800 ${size * 0.11}px system-ui`; g.fillText('DUB', 0, size * 0.04); g.restore(); return f;
}
/* Everything on the record that turns, with the marker up. */
function printed(size, k, rate, small) {
  const f = document.createElement('canvas'); f.width = f.height = size; const g = f.getContext('2d'), R = size / 2, s = waves[k], n = s.peaks.length / 4, top = Math.max(...s.bars); g.translate(R, R);
  for (let i = 0; i < n; i++) { const a = -i / 350 / rate / TURN * 2 * Math.PI, [pk, l, m, h] = [0, 1, 2, 3].map(j => s.peaks[i * 4 + j] / 255), reach = Math.max(0.6, pk / top * 0.255 * R); if (a < -2 * Math.PI) break; g.save(); g.rotate(a); g.fillStyle = hue(l, m, h, pk); g.fillRect(-Math.max(1, R * 0.006), -0.695 * R - reach, Math.max(2, R * 0.012), reach * 2); g.restore(); }
  const wide = R * (small ? 0.14 : 0.1); g.fillStyle = '#ffb45c'; g.beginPath(); g.moveTo(0, -R + 1.5); g.lineTo(wide, -R + 1.5 + wide * wide / R / 2); g.lineTo(wide * 0.72, -0.34 * R); g.lineTo(0, -0.34 * R); g.fill();
  g.drawImage(paper(Math.round(R * 0.72), TINT[k], small ? '' : SAMPLES[k], s.secs / rate), -0.36 * R, -0.36 * R, 0.72 * R, 0.72 * R); return f;
}
function vinyl(g, R, small) {
  g.fillStyle = '#050506'; g.beginPath(); g.arc(0, 0, R - 0.5, 0, 7); g.fill(); g.strokeStyle = '#3a3e47'; g.lineWidth = Math.max(1, R / 130); g.stroke();
  if (!small) { g.strokeStyle = '#ffffff0b'; g.lineWidth = 1; for (let r = R * 0.41; r < R * 0.97; r += R * 0.032) { g.beginPath(); g.arc(0, 0, r, 0, 7); g.stroke(); } }
  const light = g.createConicGradient(0.5, 0, 0); for (const o of [0, 0.5]) for (const [t, a] of [[0, 0], [0.05, 0.1], [0.07, 0.1], [0.13, 0]]) light.addColorStop(o + t, `rgb(255 255 255 / ${a})`); g.fillStyle = light; g.beginPath(); g.arc(0, 0, R - 1, 0, 7); g.fill();
}
/* The four in their sleeves on the pads. */
function sleeves() {
  if (!waves) return; plate.of = '';
  $$('.qs canvas').forEach((c, k) => { const g = c.getContext('2d'), R = c.width / 2; g.setTransform(1, 0, 0, 1, R, R); g.clearRect(-R, -R, R * 2, R * 2); vinyl(g, R, true); g.drawImage(printed(c.width, k, 1, true), -R, -R); g.fillStyle = '#0b0c0f'; g.beginPath(); g.arc(0, 0, 3, 0, 7); g.fill(); });
}
function yours(g, size) {
  const R = size / 2, r = R * 0.347; g.setTransform(1, 0, 0, 1, R, R); g.clearRect(-R, -R, size, size); if (!own.record.complete || !own.label.complete) return;
  g.drawImage(own.record, -R, -R, size, size); g.save(); g.rotate(deck.turn * DEG * Math.PI / 180); g.fillStyle = '#ffb45c'; g.beginPath(); g.moveTo(-R * 0.055, -R * 0.985); g.lineTo(R * 0.055, -R * 0.985); g.lineTo(R * 0.043, -r); g.lineTo(-R * 0.043, -r); g.fill(); g.drawImage(own.label, -r, -r, r * 2, r * 2); g.restore();
  g.fillStyle = '#0b0c0f'; g.beginPath(); g.arc(0, 0, R * 0.022, 0, 7); g.fill();
}
function spinPlate() {
  const c = plate.el, w = c.clientWidth, r = Math.min(3, devicePixelRatio || 1), size = Math.round(w * r), k = deck.cut; if (!w) return;
  if (c.width !== size) c.width = c.height = size; if (k < 0 || !waves) { yours(c.getContext('2d'), size); return; } const key = `${k} ${plate.tone} ${size}`; if (plate.of !== key) { plate.of = key; plate.face = printed(size, k, plate.rate); }
  const g = c.getContext('2d'), R = size / 2, at = deck.pos / TURN; g.setTransform(1, 0, 0, 1, R, R); g.clearRect(-R, -R, size, size); vinyl(g, R);
  g.save(); g.rotate(at * 2 * Math.PI); g.globalAlpha = plate.every ? (wrap(Math.round(at), turns()) ? 0.35 : 1) : 1; g.drawImage(plate.face, -R, -R); g.restore();
  g.fillStyle = '#0b0c0f'; g.beginPath(); g.arc(0, 0, R * 0.03, 0, 7); g.fill(); g.fillStyle = '#f0e8d8'; g.fillRect(-r, -R, 2 * r, R * 0.62);
  for (const [y, d] of [[-R, 1], [-R * 0.38, -1]]) { g.beginPath(); g.moveTo(-7 * r, y); g.lineTo(7 * r, y); g.lineTo(0, y + 9 * r * d); g.fill(); }
}
/* The hand, written down against the bar: across is one bar, up is a push and down a pull, thick is loud. */
function hand(s, x, body, now) {
  const long = s.secs / plate.rate, whole = plate.every ? turns() * TURN : 1e9; let t = plate.every ? wrap(deck.pos, whole) : deck.pos; if (t > (whole + long) / 2) t -= whole;
  const loud = t >= 0 && t < long ? s.bars[Math.min(33, Math.floor(t / long * 34))] / Math.max(...s.bars) : 0;
  return { x, y: body * 0.84 - mid(-0.14, t / long, 1.12) * body * 0.72, now, loud: Math.abs(deck.v) > 0.02 ? loud : 0 };
}
function write(now) {
  const c = pen.el, r = Math.min(3, devicePixelRatio || 1), w = c.clientWidth, h = c.clientHeight, s = waves?.[deck.cut]; if (!w) return; if (c.width !== Math.round(w * r)) { c.width = Math.round(w * r); c.height = Math.round(h * r); }
  const foot = 15, body = h - foot, bar = 4 * BEAT, x = wrap(s && deck.runs === false ? now / 1000 : deck.under, bar) / bar;
  pen.trail = pen.trail.filter(p => now - p.now < bar * 960); if (s) pen.trail.push(hand(s, x, body, now)); else pen.trail = [];
  const g = c.getContext('2d'); g.setTransform(r, 0, 0, r, 0, 0); g.fillStyle = '#0b0c0f'; g.fillRect(0, 0, w, h); const beat = Math.floor(x * 4); g.font = '600 10px system-ui';
  for (let b = 0; b < 4; b++) { const at = b * w / 4; if (b === beat) { g.fillStyle = b ? '#363a44' : '#c49157'; g.fillRect(at, body, w / 4, foot); } g.fillStyle = b ? '#2b2f38' : '#6c5030'; g.fillRect(at, 0, 1, body); g.fillStyle = '#1c1f26'; g.fillRect(at + w / 8, 0, 1, body); g.fillStyle = b === beat ? (b ? '#e6e8ec' : '#101216') : '#9099a3'; g.fillText(b + 1, at + 5, h - 4); }
  g.strokeStyle = '#6c5030'; g.lineWidth = 1; g.setLineDash([2, 3]); g.beginPath(); g.moveTo(0, body * 0.84); g.lineTo(w, body * 0.84); g.stroke(); g.setLineDash([]); g.lineCap = 'round';
  for (let i = 1; i < pen.trail.length; i++) { const a = pen.trail[i - 1], b = pen.trail[i]; if (b.x < a.x || b.now - a.now > 120 || Math.abs(a.y - b.y) > body * 0.5) continue; g.strokeStyle = b.loud > 0.06 ? '#ffb45c' : '#5a606b'; g.lineWidth = b.loud > 0.06 ? 1.6 + b.loud * 4.4 : 1.2; g.beginPath(); g.moveTo(a.x * w, a.y); g.lineTo(b.x * w, b.y); g.stroke(); }
  g.fillStyle = '#f0e8d8'; g.fillRect(x * w, 0, 1, body);
}
function shape(every, tone) { plate.every = every; plate.tone = mid(-12, tone, 12); plate.rate = 2 ** (plate.tone / 12); say({ shape: [every, plate.rate] }); $('#tone').textContent = `${plate.tone > 0 ? '+' : plate.tone < 0 ? '−' : ''}${Math.abs(plate.tone)}`; $('.tell i').style.setProperty('--at', `${50 + plate.tone / 24 * 100}%`); $('.every').classList.toggle('lit', every); $('.every span').textContent = every ? 'Every turn' : 'Plays once'; }
shape(true, 0);

/* ---- sound: nothing is fetched or played until somebody asks ------------------------------------ */
let ac = null, dub = 0.55, booting = null, loud = false; const tunes = [null, null], ready = [];
const sound = $('#sound'), mute = $('#mute');
const boot = () => booting ??= (async () => {
  ac = new AudioContext({ latencyHint: 'interactive' }); const wake = ac.resume();
  const [wasm] = await Promise.all([bytes('dub.wasm'), ac.audioWorklet.addModule('sound.js'), wake]);
  const n = new AudioWorkletNode(ac, 'dub', { numberOfInputs: 0, outputChannelCount: [2], processorOptions: { bytes: wasm, dub, pos: deck.pos, turn: deck.turn, v: deck.v, on: deck.on } });
  n.port.onmessage = ({ data }) => { seen = [data, performance.now()]; };
  n.connect(ac.destination); node = n; if (deck.hand) say({ hand: true }); for (const f of ready) f();
})().catch(e => { booting = null; throw e; });
const heard = async (file, n) => { const b = await ac.decodeAudioData(await bytes(file)); return Array.from({ length: n }, (_, c) => b.getChannelData(Math.min(c, b.numberOfChannels - 1)).slice()); };
const load = (side = 0) => tunes[side] ??= heard(`${FILES[side]}.m4a`, 2).then(d => say({ tune: { side, d } }, d.map(x => x.buffer))).catch(e => { tunes[side] = null; throw e; });
let banking = null;
const bank = () => banking ??= Promise.all(SAMPLES.map((_, i) => heard(`samples/${i}.${i < 4 ? 'flac' : 'm4a'}`, 1))).then(l => { const d = l.map(x => x[0]); say({ bank: d }, d.map(x => x.buffer)); }).catch(e => { banking = null; throw e; });
const flip = () => load(1);
function volume(on) { loud = on; say(on ? { gain: 0.6 } : { quiet: 1 }); sound.setAttribute('aria-pressed', on); sound.textContent = on ? 'Turn the sound off' : 'Turn the sound on'; mute.hidden = !on; }
const wake = async () => { await boot(); if (ac.state !== 'running') await ac.resume(); };
async function act(fn, el) {
  const first = !tunes[0] || el && !banking; if (!tunes[0]) sound.textContent = 'Loading'; if (first) document.body.classList.add('loading');
  try { await wake(); await load(); if (!loud) volume(true); await fn(); } catch { sound.textContent = 'No sound here'; } finally { document.body.classList.remove('loading'); }
}
mute.addEventListener('click', () => volume(false));
document.addEventListener('visibilitychange', () => { if (ac && node) document.hidden ? ac.suspend() : ac.resume(); });   // another tab in front: not a sound from here
sound.addEventListener('click', () => { if (loud) volume(false); else act(() => { if (!deck.on) start(true); }); });
$('#stop').addEventListener('click', () => start(!deck.on));

/* ---- pads and keys ------------------------------------------------------------------------------ */
let beats = 4;
const length = b => { beats = b; if (deck.len) say({ length: b }); }, near = {};
const DO = {
  cue: k => act(() => say({ cue: CUES[k] })), echo: () => act(() => say({ echo: !deck.echo })), play: () => act(() => start(!deck.on)),
  loop: () => act(() => { say({ back: 1 }); say({ loop: deck.len ? 0 : beats }); }), half: () => length(Math.max(0.125, beats / 2)), twice: () => length(Math.min(16, beats * 2)),
  turns: () => shape(!plate.every, plate.tone), deep: () => shape(plate.every, plate.tone - 1), high: () => shape(plate.every, plate.tone + 1),
  len: k => { const b = LENGTHS[k]; if (deck.len) { if (b === beats) say({ loop: 0 }); else length(b); } else { beats = b; act(() => { say({ back: 1 }); say({ loop: b }); }); } },
  scratch: k => act(async () => { await bank(); shape(true, 0); pen.trail = []; say({ scratch: k }); }, true),
};
const run = el => { const [f, k] = el.dataset.do.split(' '); const g = el.dataset.g; if (g) lesson(g); DO[f](+k); };
$$('button[data-do]').forEach(el => {
  el.addEventListener('pointerdown', e => { if (e.button) return; el.touched = true; el.classList.add('down'); run(el); });
  el.addEventListener('click', () => { if (!el.touched) run(el); el.touched = false; });
  for (const t of ['pointerup', 'pointerleave', 'pointercancel']) el.addEventListener(t, () => el.classList.remove('down'));
});
/* One thing to try at a time: its keys are lit, the others only marked. */
const lessons = $$('.lessons li'), caps = new Map($$('.key[data-code]').map(k => [k.dataset.code, k]));
function lesson(g) { lessons.forEach(l => { const on = l.dataset.g === g; l.classList.toggle('now', on); $('button', l).setAttribute('aria-expanded', on); }); caps.forEach(k => k.classList.toggle('hot', k.dataset.g === g)); }
lessons.forEach(l => $('button', l).addEventListener('click', () => lesson(l.dataset.g))); lesson('cue');
/* Keys go by where they sit, as in the app: a German Z is where this keyboard draws the Y. The caps learn their own letters. */
const io = new IntersectionObserver(l => { for (const e of l) near[e.target.id] = e.isIntersecting; }, { threshold: 0.12 });
for (const id of ['start', 'wireless', 'keys', 'scratch', 'siren', 'dubfx']) io.observe($(`#${id}`));
const letter = (code, to) => { if (caps.has(code)) $('b', caps.get(code)).textContent = to; $$(`.smp b[data-code="${code}"]`).forEach(b => { b.textContent = to; }); };
if (/^de/i.test(navigator.language)) { letter('KeyY', 'Z'); letter('KeyZ', 'Y'); }
caps.forEach(k => { k.addEventListener('pointerdown', () => { k.classList.add('down'); if (k.dataset.do) run(k); }); for (const t of ['pointerup', 'pointerleave', 'pointercancel']) k.addEventListener(t, () => k.classList.remove('down')); });
/* The sleeves' keys, and the two that shape what is on: the left hand's and the right's, as in the app. */
const SLEEVE = { KeyA: 0, KeyS: 1, KeyD: 2, KeyF: 3, KeyH: 0, KeyJ: 1, KeyK: 2, KeyL: 3 }, SHAPE = { KeyW: 'turns', KeyO: 'turns', KeyE: 'deep', KeyU: 'deep', KeyR: 'high', KeyI: 'high' };
const PADS = ['KeyZ', 'KeyX', 'KeyC', 'KeyV', 'KeyB', 'KeyN', 'KeyM', 'Comma'];
addEventListener('keydown', e => {
  const free = !e.repeat && !e.metaKey && !e.ctrlKey && !e.altKey, pad = PADS.indexOf(e.code); if (/^[a-z]$/i.test(e.key)) letter(e.code, e.key.toUpperCase());
  if (pad >= 0 && free && !near.keys && (near.siren || near.dubfx)) { sample(pad); return; }
  if (near.scratch && free && e.code in SLEEVE) { DO.scratch(SLEEVE[e.code]); return; } if (near.scratch && free && deck.cut >= 0 && SHAPE[e.code]) { DO[SHAPE[e.code]](); return; } if (near.scratch && !near.keys) return;
  const k = caps.get(e.code); if (!k || !(near.keys || loud)) return;
  k.classList.add('down'); if (k.dataset.do && free) run(k);
});
const lift = () => $$('.key.down').forEach(k => k.classList.remove('down'));
addEventListener('keyup', e => { if (/^Meta/.test(e.code)) lift(); else caps.get(e.code)?.classList.remove('down'); }); addEventListener('blur', lift);

/* ---- what mixes with what: the Matching crate's own rule (LibraryAppModel.swift) ------------------ */
const CRATE = [['Speaker Box', 'Dub', 70, 8, 'A'], ['Low Tide', 'Roots', 71, 8, 'A'], ['Tin Roof Dub', 'Dub', 69, 7, 'A'], ['Night Bus', 'Steppers', 72, 9, 'A'], ['Sunday Shoes', 'Lovers', 68, 8, 'B'], ['Wrong Floor', 'Dubstep', 140, 8, 'A'], ['Cold Store', 'Dubstep', 141, 9, 'A'], ['Long Grass', 'Roots', 74, 9, 'B'], ['Back Door', 'Hip-hop', 88, 5, 'A'], ['Two Rooms', 'Hip-hop', 86, 4, 'A'], ['Iron Gate', 'Jungle', 172, 4, 'A'], ['Fuse Wire', 'Drum & bass', 174, 5, 'A']];
const HUES = [150, 174, 198, 222, 252, 282, 312, 342, 12, 42, 72, 108], keyHue = (n, m) => { const [s, v] = m === 'A' ? [0.62, 0.72] : [0.52, 0.9], l = v * (1 - s / 2); return `hsl(${HUES[n - 1]} ${Math.round((v - l) / Math.min(l, 1 - l) * 100)}% ${Math.round(l * 100)}%)`; };
const apart = ([, , , a, m], [, , , b, n]) => { const s = Math.abs(a - b); return Math.min(s, 12 - s) + (m === n ? 0 : 1); };
const crate = $('#crate'), match = { on: 0, bpm: 3, key: 1, twice: false };
const rows = CRATE.map(([name, genre, bpm, n, m], i) => {
  const b = document.createElement('button'); b.type = 'button'; b.className = 'row'; b.style.setProperty('--k', keyHue(n, m));
  b.innerHTML = `<i></i><b>${name}</b><span>${genre.replace('&', '&amp;')}</span><span class="n">${bpm}</span><span class="k">${n}${m}</span>`; b.addEventListener('click', () => { match.on = i; matching(); }); crate.append(b); return b;
});
const NS = 'http://www.w3.org/2000/svg', segs = [];
for (const m of 'BA') for (let n = 1; n <= 12; n++) {
  const [r0, r1] = m === 'B' ? [70, 98] : [40, 68], a = (n - 3) * 30 - 14, p = (r, d) => `${(r * Math.cos(d * Math.PI / 180)).toFixed(1)} ${(r * Math.sin(d * Math.PI / 180)).toFixed(1)}`, g = document.createElementNS(NS, 'g'), c = (n - 3) * 30, t = (r0 + r1) / 2;
  g.innerHTML = `<path d="M${p(r1, a)}A${r1} ${r1} 0 0 1 ${p(r1, a + 28)}L${p(r0, a + 28)}A${r0} ${r0} 0 0 0 ${p(r0, a)}Z" fill="${keyHue(n, m)}"/><text x="${(t * Math.cos(c * Math.PI / 180)).toFixed(1)}" y="${(t * Math.sin(c * Math.PI / 180) + 3.6).toFixed(1)}">${n}${m}</text>`;
  $('#wheel').append(g); segs.push([g, n, m]);
}
function matching() {
  const now = CRATE[match.on], fits = CRATE.map((t, i) => [i, apart(now, t), Math.min(...(match.twice ? [t[2], t[2] * 2, t[2] / 2] : [t[2]]).map(b => Math.abs(b - now[2])))]);
  const ok = ([i, k, d]) => i !== match.on && k <= match.key && d <= match.bpm, by = (a, b) => a[1] - b[1] || a[2] - b[2], goes = fits.filter(ok).sort(by), rest = fits.filter(f => f[0] !== match.on && !ok(f));
  [[match.on], ...goes, ...rest].forEach(([i], at) => { rows[i].style.setProperty('--i', at); rows[i].classList.toggle('on', i === match.on); rows[i].classList.toggle('out', at > goes.length); });
  const keys = segs.map(([g, n, m]) => { const d = apart(now, [, , , n, m]); g.classList.toggle('in', d <= match.key); g.classList.toggle('on', d === 0); return [d, n, m]; }).filter(k => k[0] <= match.key).sort((a, b) => a[0] - b[0] || a[1] - b[1] || (a[2] < b[2] ? -1 : 1));
  $('#mnow').textContent = now[0]; $('#mkeys').textContent = `${keys.length > 8 ? `${keys.length} keys` : keys.map(k => k[1] + k[2]).join(' ')} · ${now[2] - match.bpm}–${now[2] + match.bpm} BPM${match.twice ? ' · ½× 2×' : ''}`;
  $('#mbpm').textContent = `± ${match.bpm} BPM`; $('#mkey').textContent = match.key ? `${match.key} step${match.key > 1 ? 's' : ''}` : 'Same key'; $('#mtwice').setAttribute('aria-checked', match.twice);
  $('#mhow').textContent = goes.length ? `${goes.length} of ${CRATE.length - 1} go with it, nearest key first.` : 'Nothing goes with it. Let it look wider.';
}
$$('[data-match]').forEach(b => b.addEventListener('click', () => { const [k, by] = b.dataset.match.split(' '); if (k === 'twice') match.twice = !match.twice; else match[k] = mid(k === 'bpm' ? 1 : 0, match[k] + +by, k === 'bpm' ? 10 : 3); matching(); }));
matching();

/* ---- samples and the siren box: hold a key, let go and the echo carries it ------------------------ */
const pads = $$('.smp');
async function sample(k) { try { await wake(); await bank(); say({ sample: k }); } catch { /* no audio here */ } }
pads.forEach((el, k) => { el.addEventListener('pointerdown', e => { if (e.button) return; el.touched = true; sample(k); }); el.addEventListener('click', () => { if (!el.touched) sample(k); el.touched = false; }); });
const knob = $('#knob'), leds = $$('#tail i'), STEPS = [[0.25, '¼'], [0.5, '½'], [0.75, '¾'], [1, '1'], [1.5, '1½'], [2, '2']]; let echoOf = '';
const press = async k => { try { await wake(); say({ press: k }); } catch { /* no audio here */ } }, letGo = k => say({ up: k });
function held(el, k, lit) {
  const down = () => { if (!el.held) { el.held = true; lit(true); press(k).then(() => { if (!el.held) letGo(k); }); } }, up = () => { if (el.held) { el.held = false; lit(false); letGo(k); } };
  el.addEventListener('pointerdown', e => { if (e.button) return; el.setPointerCapture(e.pointerId); down(); });
  for (const t of ['pointerup', 'pointercancel', 'lostpointercapture', 'blur']) el.addEventListener(t, up);
  el.addEventListener('keydown', e => { if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); if (!e.repeat) down(); } });
  el.addEventListener('keyup', e => { if (e.key === ' ' || e.key === 'Enter') up(); });
  el.addEventListener('contextmenu', e => e.preventDefault());
}
$$('.shot').forEach(el => held(el, +el.dataset.siren, on => el.classList.toggle('lit', on)));
/* The app's own readout: the length it plays, in beats while a tune gives it one, and how much of it comes back. */
function readout() {
  const ms = 200 + 800 * dub, fb = Math.round(100 * 10 ** ((-6.2 + 3.7 * dub) / 20)), beat = loud && node && deck.cut < 0 && Math.abs(deck.v) > 0.4 ? BEAT * 1000 / Math.abs(deck.v) : 0;
  const off = b => Math.max(b * beat / ms, ms / (b * beat)), fits = STEPS.filter(([b]) => b * beat <= 1000), near = beat && fits.reduce((a, b) => off(b[0]) < off(a[0]) ? b : a);
  const t = !dub ? 'DRY' : `${near ? `${near[1]} beat` : `${Math.round(ms)} ms`} · ${fb} %`; if (t !== echoOf) $('#delay').textContent = echoOf = t;
}
function turn(v) {
  dub = mid(0, v, 1); const p = Math.round(dub * 100);
  knob.style.setProperty('--a', `${-140 + dub * 280}deg`); knob.style.setProperty('--p', dub * 280 / 360); knob.setAttribute('aria-valuenow', p);
  $('#dubv').textContent = `${p} %`; leds.forEach((l, i) => l.style.setProperty('--o', i && !(dub * 11 > i - 1) ? 0 : (i ? Math.min(1, dub * 11 - i + 1) : 1) * (1 - 0.65 * i / 11))); readout(); say({ dub }); table?.dub(dub);
}
let grab = null, table = null;
knob.addEventListener('pointerdown', e => { e.preventDefault(); knob.focus({ preventScroll: true }); knob.setPointerCapture(e.pointerId); grab = [e.clientX, e.clientY, dub]; });
knob.addEventListener('pointermove', e => { if (grab) turn(grab[2] + (grab[1] - e.clientY + e.clientX - grab[0]) / 220); });
for (const t of ['pointerup', 'pointercancel']) knob.addEventListener(t, () => { grab = null; });
knob.addEventListener('keydown', e => { const d = { ArrowUp: 0.05, ArrowRight: 0.05, ArrowDown: -0.05, ArrowLeft: -0.05 }[e.key]; if (d) { e.preventDefault(); turn(dub + d); } });
turn(dub);

/* ---- the DUB FX table: its pictures and its code come when somebody scrolls that far -------------- */
new IntersectionObserver(async ([e], o) => {
  if (!e.isIntersecting) return; o.disconnect();
  const { mount } = await import('./table.js'); table = await mount($('#table'), { deck, say, act, sample, held, turn, flip, start, dub, names: SAMPLES, ready: f => { ready.push(f); if (node) f(); } });
}, { rootMargin: '900px' }).observe($('#table'));

/* ---- every frame -------------------------------------------------------------------------------- */
const clock = s => `${String(s / 60 | 0).padStart(2, '0')}:${String(s % 60 | 0).padStart(2, '0')}`, set = (el, t) => { if (el.textContent !== t) el.textContent = t; };
const speed = $('.bpm'), left = $('.left'), gone = $('.gone'), pitch = $('.pitch'), play = $('.play'), echoes = $$('[data-do^="echo"]'), title = $('.deck .name'), sub = $('.deck .sub'), what = $('.what');
const scratches = $$('[data-do^="scratch"]'), names = $$('.qs u'), loops = $$('[data-do^="loop"]'), lens = $$('[data-do^="len"]');
let told = 0, prev = performance.now(), away = 0, left_it = 0;
function frame(now) {
  const dt = Math.min(0.05, (now - prev) / 1000); prev = now;
  if (node && seen) follow(now); else step(dt);
  if (!calm.matches) other += dt;                                       // deck B just runs, as it does beside a hand on A
  if (near.start) { spin.style.transform = `rotate(${(deck.turn * DEG) % 360}deg)`; draw(strips[0]); draw(strips[2], other); phase(); }
  if (near.wireless) spin2.style.transform = `rotate(${(deck.turn * DEG) % 360}deg)`;
  if (near.keys) draw(strips[1]);
  if (near.scratch) { left_it = 0; spinPlate(); write(now); } else if (deck.cut >= 0 && (left_it += dt) > 0.6) { left_it = 0; say({ back: 1 }); }   // scrolled away: the tune is back on
  if (near.dubfx) { away = 0; table?.tick(dt); } else if (table && (away += dt) > 1.5 && away - dt <= 1.5) table.leave();
  if (now - told > 60) {
    told = now; const cut = deck.cut, p = wrap(deck.under, SECONDS); set(speed, Math.abs(deck.v) < 0.004 ? '0.0' : (deck.v * 70).toFixed(1).replace('-', '−'));
    if (near.keys) {
      set(gone, clock(p)); set(left, '−' + clock(SECONDS - p)); map.style.setProperty('--at', `${p / SECONDS * 100}%`); map.style.setProperty('--lo', `${wrap(deck.lo, SECONDS) / SECONDS * 100}%`); map.style.setProperty('--len', `${deck.len / SECONDS * 100}%`);
      set(pitch, Math.abs(deck.v) < 0.004 ? '–' : `${deck.v * 100 - 100 < -0.05 ? '−' : '+'}${Math.abs(deck.v * 100 - 100).toFixed(1)}`);
      play.classList.toggle('on', deck.on); play.setAttribute('aria-label', deck.on ? 'Stop' : 'Start'); echoes.forEach(k => k.classList.toggle('lit', deck.echo));
      const [name, by] = TUNES[deck.side]; set(title, name); set(sub, by); loops.forEach(k => k.classList.toggle('lit', deck.len > 0));
      lens.forEach((k, i) => { k.classList.toggle('set', LENGTHS[i] === beats); k.classList.toggle('lit', LENGTHS[i] === beats && deck.len > 0); });
    }
    if (near.scratch) {
      const key = `${cut} ${deck.side}`; if (what.of !== key) { what.of = key; const [name] = TUNES[deck.side], b = document.createElement('b'); b.textContent = cut < 0 ? name : SAMPLES[cut]; what.replaceChildren('On the deck: ', b, cut < 0 ? '' : `. ${name} plays on, so you have a beat.`); }
      scratches.forEach(k => k.classList.toggle('lit', +k.dataset.do.split(' ')[1] === cut)); names.forEach((n, i) => set(n, i === cut ? 'Put back' : SAMPLES[i]));
    }
    if (near.siren) pads.forEach((el, k) => el.classList.toggle('lit', !!(deck.playing >> k & 1)));
    readout();
  }
  requestAnimationFrame(frame);
}
requestAnimationFrame(frame);
