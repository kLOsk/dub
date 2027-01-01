/* The audio thread: the record (any speed, both directions), its loops, what goes under the needle for a scratch, the samples, and Dub's own
   echo out, siren and DUB FX table (dub.wasm). Positions are in frames; the page is told seconds. */
const BEAT = 60 / 70, BEATS = 64, N = 128, FADE = 192;
const DROP = [8, 0];                                                     // the beat each side of the record comes in on after a change
const limit = x => { const a = Math.abs(x); if (a <= 0.7) return x; const y = Math.min(3, (a - 0.7) / 0.25); return Math.sign(x) * (0.7 + 0.25 * y * (27 + y * y) / (27 + 9 * y * y)); };

/* One frame of `s` between its samples. A tune goes round; a sample is silent before and after itself. */
function read(s, p, c) {
  const d = s.d[c], n = s.n; let a = Math.floor(p), y0, y1, y2, y3; const f = p - a;
  if (s.round) { a = ((a % n) + n) % n; y0 = d[a ? a - 1 : n - 1]; y1 = d[a]; y2 = d[a + 1 < n ? a + 1 : 0]; y3 = d[(a + 2) % n]; }
  else { if (a < -1 || a > n) return 0; y0 = d[a - 1] || 0; y1 = d[a] || 0; y2 = d[a + 1] || 0; y3 = d[a + 2] || 0; }
  return ((((y3 - y0) * 0.5 + (y1 - y2) * 1.5) * f + (y0 - 2.5 * y1 + 2 * y2 - 0.5 * y3)) * f + (y2 - y0) * 0.5) * f + y1;
}

/* What a sample is turned up by to stand beside the tune, as the app does when it loads one. */
function level(d) {
  const parts = []; let top = 0, n = sampleRate / 10 | 0;
  for (let i = 0; i + n < d.length; i += n) { let e = 0; for (let k = i; k < i + n; k++) { e += d[k] * d[k]; top = Math.max(top, Math.abs(d[k])); } parts.push(e / n); }
  parts.sort((a, b) => b - a); const loud = parts.slice(0, Math.ceil(parts.length / 2)); return Math.min(1.8, 1.25 / (top || 1), 0.32 / Math.sqrt(loud.reduce((a, b) => a + b, 0) / loud.length || 1));
}

class Dub extends AudioWorkletProcessor {
  constructor({ processorOptions: o }) {
    super();
    this.e = new WebAssembly.Instance(new WebAssembly.Module(o.bytes), {}).exports;
    this.at = { fx: this.e.start(sampleRate), deck: this.e.deck(), read: this.e.rig_reading() }; this.e.dub(o.dub); this.e.rig_beat(BEAT); this.views();
    this.beat = BEAT * sampleRate; this.songs = [null, null]; this.side = 0; this.bank = [];
    this.h = { s: null, p: o.pos * sampleRate }; this.old = { s: null, p: 0, left: 0, k: 1 };      // the needle, and where it was a moment ago
    this.under = { p: 0, on: false, g: 0 };                                                 // the tune on the other deck while a sample is scratched
    this.voices = Array.from({ length: 16 }, () => ({ s: null, k: -1, p: 0, g: 0, d: 0 }));
    this.v = o.v; this.on = o.on; this.turn = o.turn; this.hand = false; this.target = 0; this.echo = false; this.cut = -1; this.lo = 0; this.len = 0;
    this.low = new Float32Array(N); this.dc = [0, 0]; this.px = [0, 0]; this.gain = 0; this.aim = 0; this.fx = 1; this.fxAim = 1; this.loud = 1; this.n = 0; this.told = 0;
    this.q = 0; this.every = true; this.rate = 1; this.k = 1;                                  // the scratch record: where it is, whether the sound comes back each turn, its tone
    this.wipe = 0; this.calm = 1; this.round = 0;                                            // frames until the tape is wiped, what the table is turned down by, how long HOLD has gone round
    this.rigged = false; this.change = 0; this.held = 0; this.due = false;                                       // 0 plays, 1 waits for the beat, 2 echo holds, 3 next record ready
    this.port.onmessage = ({ data }) => { for (const k in data) this[`on_${k}`]?.(data[k]); };
  }
  views() { const b = this.e.memory.buffer; this.mem = b; this.d = new Float32Array(b, this.at.deck, N * 2); this.s = new Float32Array(b, this.at.fx, N * 2); this.r = new Float32Array(b, this.at.read, 7); }

  /* ---- what the page asks for */
  on_tune({ side, d }) { this.songs[side] = { d, n: Math.round(BEATS * this.beat), round: true }; if (side === this.side && this.cut < 0) this.h.s = this.songs[side]; }
  on_bank(list) { this.bank = list.map(d => ({ d: [d, d], n: d.length, round: false, g: level(d) })); }
  on_gain(g) { this.aim = g; }
  /* The tape and the springs wiped, under a short fade: nothing left in there can come back later. */
  on_clear() {
    if (this.change === 3 && this.songs[this.side]) { this.h.p = DROP[this.side] * this.beat; this.on = true; this.v = 1; }         // between two records: the next one is in
    this.finish(); this.fxAim = 0; this.wipe = sampleRate * 0.25 | 0; }
  on_on(on) { this.on = on; if (on) this.finish(); }
  on_hand(h) { this.hand = h; this.target = this.turn; }
  on_by(by) { this.target += by; }
  on_skip(secs) { if (this.cut >= 0) { this.q += secs * sampleRate; this.jump(this.spot(), this.h.s, this.rate); } else this.jump(this.h.p + secs * sampleRate); }
  on_shape([every, rate]) { this.every = every; this.rate = rate; if (this.cut >= 0) this.jump(this.spot(), this.h.s, rate); }
  on_cue(secs) {
    this.scratch(-1); this.finish(); const total = BEATS * this.beat, p = Math.floor(this.h.p / total) * total + secs * sampleRate;
    if (this.len && !(p >= this.lo - 1 && p < this.lo + this.len)) this.len = 0;
    this.jump(p); if (!this.on) { this.on = true; this.v = 1; }
  }
  /* A loop is the beats just heard: from the line nearest the press, backwards. A tie goes to the earlier line. */
  on_loop(beats) {
    if (!beats) { this.len = 0; return; } if (this.cut >= 0) return;
    const line = Math.max(Math.ceil(this.h.p / this.beat - 0.5), Math.ceil(beats));
    this.len = beats * this.beat; this.lo = (line - beats) * this.beat; this.keep();
  }
  on_length(beats) { if (this.len) { this.len = beats * this.beat; this.keep(); } }
  on_back() { this.scratch(-1); }
  on_scratch(k) { this.scratch(k === this.cut ? -1 : k); }
  on_echo(on) { this.echo = on; if (on) this.e.throw_on(Math.round(this.beat / this.speed())); else this.e.throw_off(); }
  on_dub(m) { this.e.dub(m); }
  on_press(k) { this.fxAim = 1; this.e.press(k, this.h.s && this.aim && this.cut < 0 && Math.abs(this.v) > 0.4 ? BEAT * 1000 / Math.abs(this.v) : 0); }   // the echo falls on the tune's beat while one plays
  on_up(k) { this.e.let_go(k); }
  on_sample(k) {
    this.fxAim = 1; const s = this.bank[k]; if (!s) return;
    for (const v of this.voices) if (v.s && v.k === k) v.d = -1 / FADE;
    const v = this.voices.find(v => !v.s) ?? this.voices[0]; v.s = s; v.k = k; v.p = 0; v.g = 1; v.d = 0;
  }
  on_loud(l) { this.loud = l; }
  /* The DUB FX table costs nothing until somebody has scrolled to it. */
  on_rig([name, ...values]) { this.rigged = true; this.e[`rig_${name}`](...values); if (name === 'hit') this.fxAim = 1; }
  on_change() {
    this.fxAim = 1;
    if (this.change > 1) { this.due = true; return; }
    const v = this.v; let left = 0;
    if (this.h.s && v > 0.001) { const by = this.h.p / this.beat, into = by - Math.floor(by); if (into > 0.125) left = Math.max(0, (1 - into) * this.beat / v - 0.006 * sampleRate); }
    this.e.rig_beat(BEAT / this.speed()); this.e.rig_change(Math.round(left));
  }
  /* Silence: nothing is left going round in the echo. */
  on_quiet() { this.aim = 0; this.fxAim = 0; this.e.rig_hold(0); this.finish(); this.wipe = sampleRate * 0.25 | 0; for (const v of this.voices) if (v.s) v.d = -1 / FADE; }

  /* ---- the needle */
  speed() { const v = Math.abs(this.v); return v > 0.4 ? v : 1; }
  jump(p, s = this.h.s, k = 1) { const { h, old } = this; old.s = h.s; old.p = h.p; old.k = this.k; old.left = FADE; h.p = p; h.s = s; this.k = k; }
  /* Where the needle is in the sound on the scratch record: round and round with it, or once. */
  spot() { const turn = 1.8 * sampleRate, n = this.bank[this.cut].n / this.rate, round = Math.ceil(n / turn - 1e-6) * turn, q = this.q; return (this.every ? q - Math.floor(q / round) * round : q) * this.rate; }
  keep() { const { lo, len, h } = this, p = h.p; if (p >= lo + len) this.jump(p - Math.floor((p - lo) / len) * len); else if (p < lo) this.jump(p + Math.ceil((lo - p) / len) * len); }
  scratch(k) {
    const { under } = this;
    if (k < 0) { if (this.cut >= 0) { this.cut = -1; this.jump(under.p, this.songs[this.side]); } return; }
    if (!this.bank[k]) return;
    if (this.cut < 0) { under.p = this.h.p; under.on = this.on && !this.change; under.g = 0; this.len = 0; if (this.echo) this.on_echo(false); }
    this.cut = k; this.q = 0; this.jump(0, this.bank[k], this.rate); if (!this.on) { this.on = true; this.v = 1; }
  }
  /* The next record is in: the echo dies away under it. */
  finish() { if (this.change > 1) { this.e.rig_change(0); this.change = 0; this.due = false; } }
  swap() {
    const { r } = this, now = r[0];
    if (this.change < 2) { this.change = now; if (now === 2) { this.held = 0; this.scratch(-1); this.len = 0; } }
    if (this.change < 2) return;
    this.held += N;
    if (this.change === 2 && this.held > sampleRate * 0.25) {                                // the old record is off the platter, the other side is on it
      this.side ^= 1; this.jump(DROP[this.side] * this.beat, this.songs[this.side]); this.old.left = 0; this.on = false; this.v = 0; this.change = 3;
      if (this.echo) this.on_echo(false);
    }
    if (this.due && this.change === 3 && this.songs[this.side] && this.held % this.beat < N) { this.h.p = DROP[this.side] * this.beat; this.on = true; this.v = 1; this.finish(); }
  }

  process(_, [out]) {
    if (this.mem !== this.e.memory.buffer) this.views();
    const dt = 1 / sampleRate, kHand = 1 - Math.exp(-dt / 0.004), kMotor = 1 - Math.exp(-dt / 0.11), { h, old, under, d, s } = this, tune = this.songs[this.side];
    for (let i = 0; i < N; i++) {
      this.v += this.hand ? ((this.target - this.turn) / 0.025 - this.v) * kHand : ((this.on ? 1 : 0) - this.v) * kMotor;
      this.turn += this.v * dt;
      if (this.cut >= 0) { this.q += this.v; if (!this.every) this.q = Math.max(-0.2 * sampleRate, Math.min(h.s.n / this.rate + 64, this.q)); h.p = this.spot(); }   // one that plays once waits at its end for the hand
      else { h.p += this.v; if (this.len) this.keep(); }
      const g = Math.min(1, Math.abs(this.v) * 6), was = old.left / FADE; if (old.left) { old.p += this.v * old.k; old.left--; }
      const both = this.cut >= 0 && under.on; under.g += Math.max(-1 / FADE, Math.min(1 / FADE, (both ? 1 : 0) - under.g)); this.low[i] = under.g; if (under.on) under.p += 1;
      this.gain += (this.aim - this.gain) * 0.001;
      for (let c = 0; c < 2; c++) {
        let x = h.s ? read(h.s, h.p, c) * (h.s.g ?? 1) * (1 - was) : 0; if (was && old.s) x += read(old.s, old.p, c) * (old.s.g ?? 1) * was;
        this.dc[c] = x - this.px[c] + 0.9975 * this.dc[c]; this.px[c] = x; d[i * 2 + c] = this.dc[c] * g;
      }
    }
    this.e.throw_run();
    let into = 0;
    for (let i = 0; i < N; i++) for (let c = 0; c < 2; c++) {
      let x = d[i * 2 + c]; if (this.low[i] && tune) x += read(tune, under.p - N + i + 1, c) * this.low[i] * 0.8;
      d[i * 2 + c] = x *= this.gain; into = Math.max(into, Math.abs(x));
    }
    if (this.cut < 0 && !under.g) under.on = false;
    this.e.render();
    for (const v of this.voices) if (v.s) {
      for (let i = 0; i < N && v.s; i++, v.p++) { v.g += v.d; if (v.p >= v.s.n || v.g <= 0) { v.s = null; break; } for (let c = 0; c < 2; c++) s[i * 2 + c] += v.s.d[c][v.p] * v.g * v.s.g * 0.55 * this.loud; }
    }
    if (this.rigged) { this.e.rig_run(); this.swap(); this.mind(); }
    if (this.wipe && (this.wipe = Math.max(0, this.wipe - N)) === 0) { this.e.rig_clear(); if (this.aim) this.fxAim = 1; }
    if (!this.hand && ++this.told % 16 === 0) this.e.rig_beat(BEAT / this.speed());
    for (let i = 0; i < N; i++) { this.fx += (this.fxAim - this.fx) * 0.0004; for (let c = 0; c < out.length; c++) out[c][i] = limit(d[i * 2 + c] + s[i * 2 + c] * 1.1 * this.fx * this.calm); }
    if (++this.n % 4 === 0) this.tell(into);
    return true;
  }
  /* A page has no mixer to pull the echo down on. So the table never gets louder than the tune it works on, and a loop nobody comes back to ends. */
  mind() {
    const { r } = this, wet = Math.hypot(r[2], r[3]), most = this.change > 1 ? 0.17 : 0.1, to = Math.min(1, most / (wet || 1)); this.calm += (to - this.calm) * (to < this.calm ? 0.02 : 0.003);
    this.round = r[1] && !this.change ? this.round + N : 0; if (this.round > sampleRate * 14) this.e.rig_hold(0);
    if (this.change === 3 && this.held > sampleRate * 14) this.due = true;
  }
  tell(into) {
    let playing = 0; for (const v of this.voices) if (v.s && !v.d) playing |= 1 << v.k;
    const f = sampleRate, [, held, echo, springs, a, b, round] = this.r;
    this.port.postMessage({ turn: this.turn, pos: (this.cut < 0 ? this.h.p : this.q) / f, v: this.v, on: this.on, echo: this.echo, side: this.side, cut: this.cut, lo: this.lo / f, len: this.len / f, under: tuneAt(this) / f, runs: this.cut < 0 || this.under.on, change: this.due ? 1 : this.change, held, levels: [echo, springs, into], wheels: [a, b], round, playing });
  }
}
const tuneAt = d => d.cut < 0 ? d.h.p : d.under.p;
registerProcessor('dub', Dub);
