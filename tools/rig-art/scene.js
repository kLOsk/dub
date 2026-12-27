// The DUB FX rig: where every box and every part of it is, and what is painted
// on them. Points on a table of 605 x 872; a box is [x, y, width, height,
// degrees it was put down askew].
const W = 605, H = 872;
// What is rendered: the table runs on past the picture, for a window of
// another shape.
const X0 = -30, Y0 = -90, W2 = 665, H2 = 1052;
const D = {
  bin:  [12, 56, 232, 286, -0.7],
  sea:  [260, 48, 332, 152, 0.8],
  tank: [254, 214, 340, 126, -0.5],
  trip: [12, 356, 580, 222, 0.25],
  inp:  [16, 594, 132, 124, 1.4],
  siren:[164, 592, 428, 128, -0.5],
  swap: [12, 734, 138, 128, -1.2],
  samp: [166, 736, 426, 126, 0.5],
};
const STEPS = ['70','110','160','240','360','540','800','1.2k','1.8k','3.5k','7.5k'];
// Knobs: box, centre, radius.
const KNOBS = {
  binStep: ['bin', 116, 130, 74],
  seaSpeed: ['sea', 136, 33, 13], seaDepth: ['sea', 196, 33, 13], seaAgain: ['sea', 136, 80, 13], seaMix: ['sea', 196, 80, 13],
  tankLong: ['tank', 236, 28, 11.5], tankBright: ['tank', 236, 63, 11.5], tankWet: ['tank', 236, 98, 11.5],
  tripTime: ['trip', 316, 146, 28], tripAgain: ['trip', 396, 146, 28], tripWet: ['trip', 466, 146, 18], tripWobble: ['trip', 512, 146, 18],
  trim: ['inp', 100, 95, 10.5], sirenDub: ['siren', 387, 85, 25], padsLoud: ['samp', 397, 38, 13],
};
// Everything else a finger lands on: box, centre, half width, half height.
const KEYS = {
  // Every effect box goes on and off at a switch, and the lamp over it only
  // shows which (Daniel, 2026-12-27: two had a switch, two a lamp to press).
  binPower: ['bin', 211, 247, 14, 20], binBat: ['bin', 158, 246, 14, 22],
  seaBat: ['sea', 166, 60, 13, 18],
  tankBat: ['tank', 314, 72, 13, 18], tankPaper: ['tank', 112, 48, 34, 47],
  tripBat: ['trip', 553, 158, 14, 20],
  head0: ['trip', 436, 34, 15, 15], head1: ['trip', 472, 34, 15, 15], head2: ['trip', 508, 34, 15, 15],
  tap: ['trip', 550, 34, 19, 15], hold: ['trip', 495, 81, 74, 12],
  sourceRecord: ['inp', 27, 36, 25, 11], sourceSend: ['inp', 66, 29, 16, 8], sourceMic: ['inp', 103, 40, 18, 9], selector: ['inp', 60, 74, 27, 27],
  tone0: ['siren', 40, 51, 21, 21], tone1: ['siren', 96, 51, 21, 21], tone2: ['siren', 152, 51, 21, 21], tone3: ['siren', 208, 51, 21, 21], tone4: ['siren', 264, 51, 21, 21],
  snare: ['siren', 322, 32, 13, 13], laser: ['siren', 322, 85, 13, 13],
  change: ['swap', 69, 64, 33, 33],
};
for (let i = 0; i < 8; i++) KEYS['pad' + i] = ['samp', 56 + 90 * (i % 4), 29 + 57 * Math.floor(i / 4), 39, 16];
// Lamps that only light: box, centre.
const SPOTS = { binLamp: ['bin', 211, 208], seaLamp: ['sea', 166, 18], tankLamp: ['tank', 314, 32], tripLamp: ['trip', 553, 118], inLamp: ['inp', 24, 98], beacon: ['siren', 387, 27], needle: ['trip', 348, 95], wheelA: ['sea', 62, 62], wheelB: ['sea', 270, 62],
  springs: ['tank', 112, 49], tape: ['trip', 0, 0], led0: ['trip', 84, 60], led1: ['trip', 118, 60], led2: ['trip', 152, 60], led3: ['trip', 186, 60] };
for (let i = 0; i < 8; i++) SPOTS['label' + i] = ['samp', 56 + 90 * (i % 4), 55.5 + 57 * Math.floor(i / 4)];
// What the shader can switch: one number each. FLIP 1 throws the switches
// over, 2 the Bass Bin's own power switch, which stands beside another.
const PARTS = ['TURN', 'FLIP', 'PAPER', 'DOWN', 'SEL', 'BINON', 'SEAON', 'TANKON', 'TRIPON', 'HEAD0', 'HEAD1', 'HEAD2', 'HEAD3', 'TAPLIT', 'HOLDLIT', 'INLAMP',
  'TONE0', 'TONE1', 'TONE2', 'TONE3', 'TONE4', 'BEACON', 'SWAPLIT', 'PAD0', 'PAD1', 'PAD2', 'PAD3', 'PAD4', 'PAD5', 'PAD6', 'PAD7'];
// A point on a box, on the table.
function onTable(k, x, y) {
  const [dx, dy, w, h, r] = D[k], a = r * Math.PI / 180, u = x - w / 2, v = y - h / 2;
  return [dx + w / 2 + u * Math.cos(a) - v * Math.sin(a), dy + h / 2 + u * Math.sin(a) + v * Math.cos(a)];
}
const HOLD = 'M44 40 L232 40 C258 40 258 72 236 74 C214 76 214 96 234 98 C256 101 250 124 226 122 C200 120 202 84 180 84 C158 84 162 122 138 122 C114 122 118 84 96 84 C74 84 80 122 56 120 C30 118 30 96 46 92 C62 88 56 70 42 70 C22 68 22 40 44 40 Z';

function inDev(c, d, S, f) {
  const [x, y, w, h, r] = d;
  c.save(); c.scale(S, S); c.translate(x - X0 + w / 2, y - Y0 + h / 2); c.rotate(r * Math.PI / 180); c.translate(-w / 2, -h / 2);
  f(c, w, h); c.restore();
}
function txt(c, s, x, y, font, col, o = {}) {
  c.save(); c.font = font; c.fillStyle = col; c.textAlign = o.a || 'center'; c.textBaseline = 'middle';
  if (o.ls) c.letterSpacing = o.ls + 'px';
  if (o.r) { c.translate(x, y); c.rotate(o.r); x = 0; y = 0; }
  if (o.sx) { c.translate(x, y); c.scale(o.sx, 1); x = 0; y = 0; }
  if (o.stroke) { c.strokeStyle = o.stroke; c.lineWidth = o.lw || 2; c.lineJoin = 'round'; c.strokeText(s, x, y); }
  c.fillText(s, x, y); c.restore();
}
const CREAM = '#e9dcba', INK = '#1c1712';
const caps = (px, w = 700) => `${w} ${px}px "Futura","Avenir Next"`;

function ticks(c, x, y, r0, r1, n, a0, a1, col, lw = 1) {
  c.strokeStyle = col; c.lineWidth = lw;
  for (let i = 0; i < n; i++) {
    const a = (a0 + (a1 - a0) * i / (n - 1)) * Math.PI / 180;
    c.beginPath(); c.moveTo(x + Math.sin(a) * r0, y - Math.cos(a) * r0); c.lineTo(x + Math.sin(a) * r1, y - Math.cos(a) * r1); c.stroke();
  }
}
function arcScale(c, x, y, r, a0, a1, col, lw) {
  c.strokeStyle = col; c.lineWidth = lw; c.beginPath();
  c.arc(x, y, r, (a0 - 90) * Math.PI / 180, (a1 - 90) * Math.PI / 180); c.stroke();
}

// ---- everything printed or painted on the boxes; `hot` paints every choice as the
// chosen one, and the writing on the paper that is stuck over the springs
function drawInk(c, S, hot) {
  inDev(c, D.bin, S, (c, w, h) => {
    ticks(c, 116, 130, 77.5, 83.5, 11, -140, 140, '#f0ead8', 1.6);
    STEPS.forEach((s, i) => { const a = (-140 + 28 * i) * Math.PI / 180;
      txt(c, s, 116 + Math.sin(a) * 100, 130 - Math.cos(a) * 98, caps(11), hot ? '#ffd27a' : '#f0ead8'); });
    txt(c, 'BASS BIN', 72, 247.5, '700 15.5px "Futura"', '#efe9da', { ls: 1 });
    txt(c, 'BASS OUT', 158, 222, caps(8.2), '#f0ead8', { ls: .5 });
    txt(c, 'TOP OUT', 158, 270, caps(8.2), '#f0ead8', { ls: .5 });
  });
  inDev(c, D.sea, S, (c, w, h) => {
    [['SPEED', 136, 55.5], ['DEPTH', 196, 55.5], ['AGAIN', 136, 102.5], ['MIX', 196, 102.5]].forEach(([s, x, y]) => txt(c, s, x, y, caps(8.5), '#fbf1d6', { ls: .6 }));
    [[136, 33], [196, 33], [136, 80], [196, 80]].forEach(([x, y]) => ticks(c, x, y, 15.5, 18.5, 11, -140, 140, '#fbf1d6', .9));
    const F = '900 25px "Superclarendon","Rockwell"', word = [...'SEASICK']; c.font = F;
    const ws = word.map(ch => c.measureText(ch).width + 4); let x = 166 - ws.reduce((a, b) => a + b) / 2;
    word.forEach((ch, i) => { txt(c, ch, x + ws[i] / 2, 126.5 + Math.sin(i * 1.15 + .4) * 3, F, '#fbf1d6', { r: Math.cos(i * 1.15 + .4) * .11 }); x += ws[i]; });
  });
  inDev(c, D.tank, S, (c, w, h) => {
    txt(c, 'THUNDER TANK', 114, 109, '400 25px "Phosphate"', '#120e0b', { ls: 2 });
    if (hot) txt(c, 'HIT', 111, 35, '400 33px "SignPainter"', '#b8241a', { r: -.05 });
    if (hot) txt(c, 'IT!', 113, 60, '400 33px "SignPainter"', '#b8241a', { r: -.05 });
    [['LONG', 28], ['BRIGHT', 63], ['WET', 98]].forEach(([s, y]) => { txt(c, s, 272, y, caps(7.4), '#14100c', { ls: .1 }); ticks(c, 236, y, 14, 17, 9, -140, 140, '#241d18', .9); });
  });
  inDev(c, D.trip, S, (c, w, h) => {
    txt(c, 'Round Trip', 110, 188, '400 53px "SignPainter"', '#f1e2b6', { r: -.035, stroke: '#8f2a17', lw: 5 });
    txt(c, 'TAPE ECHO', 240, 203, caps(8.5), '#f1e2b6', { ls: 1 });
    // VU face
    c.save(); c.translate(348, 92);
    const vr = 50, D2R = Math.PI / 180;
    c.strokeStyle = '#2b2119'; c.lineWidth = 1.2; c.beginPath(); c.arc(0, 0, vr, (-90 - 48) * D2R, (-90 + 22) * D2R); c.stroke();
    c.strokeStyle = '#b3251b'; c.lineWidth = 4; c.beginPath(); c.arc(0, 0, vr + 1.5, (-90 + 22) * D2R, (-90 + 48) * D2R); c.stroke();
    [['20', -48], ['10', -28], ['5', -6], ['0', 21], ['3', 46]].forEach(([s, a]) => { const r = a * D2R, col = a > 20 ? '#b3251b' : '#2b2119'; c.strokeStyle = col; c.lineWidth = 1.2;
      c.beginPath(); c.moveTo(Math.sin(r) * (vr - 3), -Math.cos(r) * (vr - 3)); c.lineTo(Math.sin(r) * (vr + 4), -Math.cos(r) * (vr + 4)); c.stroke(); txt(c, s, Math.sin(r) * (vr + 9), -Math.cos(r) * (vr + 9.5), caps(7.5), col); });
    txt(c, 'IRIE', 0, -30, caps(9), '#2b2119', { ls: 1.5 }); c.restore();
    // keys
    [['½', 436], ['¾', 472], ['1', 508]].forEach(([s, x]) => txt(c, s, x, 34, caps(15), INK));
    txt(c, 'BEAT', 472, 60, caps(8.5), CREAM, { ls: 1.2 });
    txt(c, 'TAP', 550, 34, caps(10), INK, { ls: .5 }); txt(c, 'HOLD', 496, 81, caps(12), INK, { ls: 3 });
    // knobs
    [[316, 'TIME'], [396, 'AGAIN']].forEach(([x, s]) => { ticks(c, x, 146, 31, 35.5, 11, -140, 140, CREAM, 1.2); txt(c, s, x - (x > 390 ? 9 : 0), 194, caps(10), CREAM, { ls: 1.2 }); });
    arcScale(c, 396, 146, 38.5, 92, 140, '#ff4a32', 3.2); txt(c, 'TOO MUCH', 440, 194, caps(7.5), '#ff6a50', { ls: .3, r: 0 });
    [[466, 'WET'], [512, 'WOBBLE']].forEach(([x, s]) => { ticks(c, x, 146, 20.5, 24, 11, -140, 140, CREAM, 1); txt(c, s, x, 178, caps(9), CREAM, { ls: .8 }); });
    txt(c, 'leave it dirty', 500, 207, '700 13px "Bradley Hand"', '#2a241c', { r: -.02 });
  });
  inDev(c, D.inp, S, (c, w, h) => {
    txt(c, 'WHAT GOES IN', 66, 13, caps(8.5), CREAM, { ls: 1 });
    const src = hot ? '#ffd27a' : CREAM; txt(c, 'RECORD', 27, 36, caps(9), src, { ls: .3 }); txt(c, 'SEND', 66, 29, caps(9), src, { ls: .3 }); txt(c, 'MIC', 103, 40, caps(9), src, { ls: .3 });
    txt(c, 'TRIM', 100, 116, caps(7.8), CREAM, { ls: .5 }); ticks(c, 100, 95, 13, 15.5, 9, -140, 140, CREAM, .8);
  });
  inDev(c, D.siren, S, (c, w, h) => {
    const P = [
      p => { p.moveTo(-9, -6); p.quadraticCurveTo(-5, 5, 1, 6); p.moveTo(1, -6); p.quadraticCurveTo(4, 5, 10, 6); },
      p => { p.moveTo(-10, 6); p.quadraticCurveTo(-5, -16, 0, 4); p.quadraticCurveTo(5, -16, 10, 6); },
      p => { p.moveTo(-10, 6); p.quadraticCurveTo(-4, 5, 0, -6); p.lineTo(0, 6); p.quadraticCurveTo(6, 5, 10, -6); },
      p => { p.moveTo(-10, 5); p.lineTo(-5, 5); p.lineTo(-5, -5); p.lineTo(0, -5); p.lineTo(0, 5); p.lineTo(5, 5); p.lineTo(5, -5); p.lineTo(10, -5); },
      p => { p.moveTo(-10, 0); p.lineTo(-5, 0); p.moveTo(-2.5, 0); p.lineTo(2.5, 0); p.moveTo(5, 0); p.lineTo(10, 0); }];
    ['FALL', 'WAIL', 'RISE', 'TWO-TONE', 'PULSE'].forEach((s, i) => { const x = 40 + 56 * i;
      c.save(); c.translate(x, 17); c.strokeStyle = '#ffe9c4'; c.lineWidth = 1.8; c.lineCap = 'round'; c.lineJoin = 'round'; c.beginPath(); P[i](c); c.stroke(); c.restore();
      txt(c, s, x, 84, caps(8.5), '#ffe9c4', { ls: .4 }); });
    txt(c, 'DUB SIREN', 152, 108, '400 29px "Phosphate"', '#ffe9c4', { ls: 6 });
    txt(c, 'SNARE', 322, 55, caps(8.5), '#ffe9c4', { ls: .4 }); txt(c, 'LASER', 322, 108, caps(8.5), '#ffe9c4', { ls: .4 });
    ticks(c, 387, 85, 29, 33, 11, -140, 140, '#ffe9c4', 1.2); txt(c, 'DUB', 387, 119, caps(9.5), '#ffe9c4', { ls: 2 });
  });
  inDev(c, D.swap, S, (c, w, h) => {
    c.save(); c.beginPath(); c.roundRect(7, 6, w - 14, 10, 1.5); c.roundRect(7, h - 16, w - 14, 10, 1.5); c.clip();
    c.fillStyle = '#17150f'; c.fillRect(0, 0, w, h); c.fillStyle = '#d99a14';
    for (let x = -30; x < w + 30; x += 15) for (const y of [4, h - 18]) { c.beginPath(); c.moveTo(x + 14, y); c.lineTo(x + 21.5, y); c.lineTo(x + 7.5, y + 14); c.lineTo(x, y + 14); c.fill(); }
    c.restore();
    txt(c, 'CHANGE', w / 2, 24.5, '400 14.5px "Impact"', '#17150f', { ls: 2.2 }); txt(c, 'RECORD', w / 2, 104.5, '400 14.5px "Impact"', '#17150f', { ls: 2.2 });
  });
  inDev(c, D.samp, S, (c, w, h) => {
    txt(c, 'LOUD', 397, 62, caps(8), '#cfc7b4', { ls: .8 }); ticks(c, 397, 38, 15, 18, 9, -140, 140, '#cfc7b4', .9);
    txt(c, 'BITS &', 397, 86, '400 17px "SignPainter"', '#e8b64c'); txt(c, 'BOBS', 397, 102, '400 17px "SignPainter"', '#e8b64c');
  });
}

// ---- small raised things that are easier drawn than computed: tape, labels. R = 0..3pt, G = which.
function drawRelief(c, S, labels) {
  c.fillStyle = '#000'; c.fillRect(0, 0, W2 * S, H2 * S);
  inDev(c, D.trip, S, c => { c.translate(4, 4); c.strokeStyle = 'rgb(255,60,0)'; c.lineWidth = 3.1; c.lineJoin = 'round'; c.stroke(new Path2D(HOLD)); });
  const strip = (c, x, y, w, h, r) => { c.save(); c.translate(x + w / 2, y + h / 2); c.rotate(r); c.beginPath(); c.moveTo(-w / 2, -h / 2);
    c.lineTo(w / 2, -h / 2); for (let i = 0; i <= 6; i++) c.lineTo(w / 2 + (i % 2 ? 1.4 : -.6), -h / 2 + h * i / 6); c.lineTo(-w / 2, h / 2);
    for (let i = 6; i >= 0; i--) c.lineTo(-w / 2 + (i % 2 ? 1.4 : -.6), -h / 2 + h * i / 6); c.fill(); c.restore(); };
  c.fillStyle = 'rgb(40,160,0)';
  inDev(c, D.trip, S, c => strip(c, 452, 197, 96, 19, -.02));
  if (labels) inDev(c, D.samp, S, c => { for (let i = 0; i < 8; i++) strip(c, 15 + 90 * (i % 4) + 2, 12 + 57 * Math.floor(i / 4) + 36, 78, 14.5, (i % 3 - 1) * .015); });
}
