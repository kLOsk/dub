/* The DUB FX table, drawn from the app's own pictures (apple/Dub/Rig/RigBoard.swift is what this follows). Everything is in the table's points,
   605 by 872; one transform fits it to the page. Lit and pressed parts are cut-outs laid over the picture. */
const NS = 'http://www.w3.org/2000/svg', KNOBS = {
  binStep: ['Bass Bin: where it cuts', 0.3], seaSpeed: ['Seasick: speed', 0.29], seaDepth: ['Seasick: depth', 0.65], seaAgain: ['Seasick: again', 0.6], seaMix: ['Seasick: mix', 0.5],
  tankLong: ['Thunder Tank: long', 0.6], tankBright: ['Thunder Tank: bright', 0.5], tankWet: ['Thunder Tank: wet', 0.55],
  tripTime: ['Round Trip: time', 0.5], tripAgain: ['Round Trip: again', 0.5], tripWet: ['Round Trip: wet', 0.7], tripWobble: ['Round Trip: wobble', 0.3], trim: ['What goes in: trim', 0.5], sirenDub: ['Dub siren: dub', 0.55], padsLoud: ['Samples: loud', 0.75],
};
const BOXES = ['binPower', 'seaBat', 'tankBat', 'tripBat'], SWEEP = 140, STEPS = ['70', '110', '160', '240', '360', '540', '800', '1.2k', '1.8k', '3.5k', '7.5k'];
const NAMES = { binPower: 'Bass Bin on or off', binBat: 'Bass out or top out', seaBat: 'Seasick on or off', tankBat: 'Thunder Tank on or off', tankPaper: 'Hit the springs', tripBat: 'Round Trip on or off', head0: 'Echo on the half beat', head1: 'Echo on three quarters of a beat', head2: 'Echo on the beat', tap: 'Tap the tempo', hold: 'Hold the echo', change: 'Change record', snare: 'Snare', laser: 'Laser', tone0: 'Fall', tone1: 'Wail', tone2: 'Rise', tone3: 'Two-tone', tone4: 'Pulse', sourceSend: 'What goes in: send', sourceMic: 'What goes in: mic' };
const el = (tag, at, css) => { const e = document.createElementNS(NS, tag); for (const k in at) e.setAttribute(k, at[k]); if (css) e.style.cssText = css; return e; };
const mid = (a, x, b) => Math.min(b, Math.max(a, x)), deg = r => r * 180 / Math.PI;

/* One wheel's two arms: a hypnotist's disc, wound by hand. */
function spiral(way) {
  const rim = 43.5, wound = Math.PI * 3.4, widest = 1.4, at = (r, a) => `${(r * Math.cos(a)).toFixed(2)} ${(r * Math.sin(a)).toFixed(2)}`;
  return [0, Math.PI].map(from => {
    const out = [], back = [];
    for (let i = 0; i <= 90; i++) { const t = i / 90, r = 3 + t * (rim - 3), a = from + way * t * wound; out.push(at(r, a)); back.push(at(r, a + way * (0.95 + (widest - 0.95) * t))); }
    const along = Array.from({ length: 23 }, (_, i) => at(rim, from + way * (wound + widest * (i + 1) / 24)));
    return `M${[...out, ...along, ...back.reverse()].join('L')}Z`;
  }).join('');
}

export async function mount(host, api) {
  const art = await fetch('table/table.json').then(r => r.json()), [W, H] = art.table, [ex, ey, ew, eh] = art.extent, { deck, say } = api;
  const root = host.appendChild(document.createElement('div')); root.className = 'parts-of'; root.style.cssText = `width:${W}px;height:${H}px`;
  let k = 1; const fit = () => { k = host.clientWidth / W; root.style.transform = `scale(${k})`; }; new ResizeObserver(fit).observe(host); fit();
  const v = Object.fromEntries(Object.entries(KNOBS).map(([n, [, at]]) => [n, at])), on = [false, false, false, false], heads = [false, true, false]; v.sirenDub = api.dub; let topsOut = false;

  /* ---- what lies on what: wheels, springs and tape; cut-outs; pointers, needle, glass and words */
  const under = root.appendChild(el('svg', { viewBox: `0 0 ${W} ${H}`, width: W, height: H })), wheels = ['wheelA', 'wheelB'].map((n, i) => {
    const [x, y] = art.spots[n], g = under.appendChild(el('g', { transform: `translate(${x} ${y})` })), arms = g.appendChild(el('path', { d: spiral(i ? -1 : 1), fill: i ? 'rgb(124 36 21 / .94)' : 'rgb(22 50 58 / .94)' }));
    g.append(el('circle', { r: 5.2, fill: '#b9b2a4', stroke: '#4d473d', 'stroke-width': 0.8 })); return { arms, at: 0, v: 0 };
  });
  const [tx, ty, tt] = art.spots.tape, tape = under.appendChild(el('g', { transform: `translate(${tx} ${ty}) rotate(${tt}) translate(4 4)` })), way = tape.appendChild(el('path', { d: art.tapePath, fill: 'none' })), long = way.getTotalLength();
  const splices = [0, 1, 2].map(i => tape.appendChild(el('path', { d: `M0 0H${i ? 5 : 7}`, 'stroke-linecap': 'round', 'stroke-width': i ? 2 : 3.4, stroke: i ? 'rgb(232 184 120 / .55)' : 'rgb(255 245 219 / .95)' })));
  const [sx, sy] = art.spots.springs, springs = [-23.7, 0.4, 25.4].map(dy => {
    const s = document.createElement('i'), x = sx - 98, y = sy + dy - 11; s.style.cssText = `left:${x}px;top:${y}px;width:196px;height:22px;background:url(table/table.webp) ${ex - x}px ${ey - y}px / ${ew}px ${eh}px`; s.hidden = true; root.append(s); return s;
  });
  const cuts = {}, order = n => n.endsWith('.down') ? 1 : n.endsWith('.lit') ? 2 : 0;
  for (const n of Object.keys(art.cuts).filter(n => !/^(selector|hot[12])/.test(n)).sort((a, b) => order(a) - order(b))) {
    const [x, y, w, h] = art.cuts[n], i = new Image(); i.src = `table/${n}.webp`; i.alt = ''; i.draggable = false; i.style.cssText = `left:${x}px;top:${y}px;width:${w}px;height:${h}px`; i.hidden = true; cuts[n] = i; root.append(i);
  }
  const show = (n, yes) => { if (cuts[n] && cuts[n].hidden === yes) cuts[n].hidden = !yes; };
  const over = root.appendChild(el('svg', { viewBox: `0 0 ${W} ${H}`, width: W, height: H })), pointers = {};
  for (const n in KNOBS) {
    const [x, y, , r] = art.knobs[n], cream = /^sea/.test(n); over.append(el('g', { transform: `translate(${x} ${y})` }));
    pointers[n] = over.lastChild.appendChild(el('path', { d: `M0 ${-r * (cream ? 0.12 : 0.63)}V${-r * 0.86}`, stroke: cream ? '#211c1a' : '#f2ede0', 'stroke-width': Math.max(1.6, r * 0.07), 'stroke-linecap': 'round' }));
  }
  const [nx, ny, nt] = art.spots.needle, dial = over.appendChild(el('svg', { x: nx - 56, y: ny - 69, width: 112, height: 68, viewBox: '0 0 112 68', overflow: 'hidden' })), needles = [[2.5, 2.4, 'rgb(91 74 48 / .45)'], [0, 1.7, '#1b1613']].map(([d, w, c]) => dial.appendChild(el('g', { transform: `translate(${56 + d} ${69 + d}) rotate(${nt})` })).appendChild(el('path', { d: 'M0 0V-54', stroke: c, 'stroke-width': w })));
  dial.append(el('circle', { cx: 56, cy: 69, r: 6, fill: '#1b1613' }));
  const glass = over.appendChild(el('g', { transform: `translate(${tx} ${ty}) rotate(${tt})`, fill: '#fff' }));
  for (const [d, o] of [['M292 26H350L306 94H292Z', 0.1], ['M20 22H116L46 144H20Z', 0.045], ['M138 22H164L94 144H68Z', 0.035]]) glass.append(el('path', { d, 'fill-opacity': o }));
  const write = (words, [x, y, t], cls, most) => { const e = over.appendChild(el('text', { transform: `translate(${x} ${y}) rotate(${t})`, class: cls, 'text-anchor': 'middle', dy: '.34em' })); e.textContent = words; const w = e.getComputedTextLength(); if (w > most) e.style.fontSize = `${13.5 * Math.max(0.68, most / w)}px`; return e; };
  api.names.forEach((n, i) => { show(`label${i}`, true); write(n, art.spots[`label${i}`], 'hand', 76); });
  const letters = 'ZXCVBNM,'.split('').map((c, i) => write(c, art.keys[`pad${i}`], 'pk', 60));
  show('paper', true); show('hot0', true);

  /* ---- what it tells the sound */
  const time = () => { const t = v.tripTime * 2 - 1; return Math.abs(t) < 0.05 ? 0 : t; }, rig = (...m) => say({ rig: m });
  /* In Dub AGAIN goes on until the tape feeds itself and howls, with a mixer there to catch it. Here it stops short of that, and the repeats go soon after the switch. */
  const again = () => on[3] ? v.tripAgain <= 0.6 ? v.tripAgain : 0.6 + (v.tripAgain - 0.6) * 0.25 : Math.min(v.tripAgain, 0.3);
  const TELL = {
    bin: () => rig('bin', Math.round(v.binStep * 10), topsOut ? 1 : 0), sea: () => rig('sea', 0.05 * 160 ** v.seaSpeed, v.seaDepth, v.seaAgain, v.seaMix), tank: () => rig('tank', v.tankLong, v.tankBright, v.tankWet),
    trip: () => rig('trip', heads.reduce((n, h, i) => n | (h ? 1 << i : 0), 0), time(), again(), v.tripWet, v.tripWobble), trim: () => rig('trim', (v.trim * 2 - 1) * 12), pads: () => say({ loud: (v.padsLoud / 0.75) ** 2 }), siren: () => api.turn(v.sirenDub),
  };
  const box = i => rig('switch', i, on[i] ? 1 : 0);
  api.ready(() => { for (const n of ['bin', 'sea', 'tank', 'trip', 'trim', 'pads']) TELL[n](); on.forEach((_, i) => box(i)); });

  /* ---- hands */
  const said = document.querySelector('#said'), help = said.innerHTML, tell = t => { if (told !== t) { told = t; if (t) said.textContent = t; else said.innerHTML = help; } }; let told = '', hint = '', kick = 0, tapped = 0; const sirens = new Set();
  const sliders = {};
  function put(n) {
    const a = (v[n] * 2 - 1) * SWEEP, [, , , r] = art.knobs[n], flutes = Math.floor(mid(12, r * 0.55, 30)), phase = ((Math.round(-a / (360 / flutes) * 4) % 4) + 4) % 4;
    pointers[n].setAttribute('transform', `rotate(${a})`); for (let i = 1; i < 4; i++) show(`${n}.${i}`, i === phase);
    if (n === 'binStep') for (let i = 0; i < 11; i++) show(`step${i}`, i === Math.round(v.binStep * 10));
    sliders[n]?.setAttribute('aria-valuenow', Math.round(v[n] * 100)); if (n === 'binStep') sliders[n]?.setAttribute('aria-valuetext', `${STEPS[Math.round(v.binStep * 10)].replace('k', ' k')}${v.binStep > 0.65 ? 'Hz' : ' Hz'}`);
  }
  function set(n, x, quiet) { x = mid(0, x, 1); if (n === 'binStep') x = Math.round(x * 10) / 10; if (n === 'tripTime' && Math.abs(x - 0.5) < 0.025) x = 0.5; if (x === v[n]) return; v[n] = x; put(n); if (!quiet) TELL[/^(bin|sea|tank|trip|trim|pads|siren)/.exec(n)[0]](); }
  function lamps() {
    BOXES.forEach((n, i) => show(n, on[i])); show('binBat', topsOut); ['bin.lit', 'sea.lit', 'tank.lit', 'trip.lit'].forEach((n, i) => show(n, on[i])); show('meter.lit', on[3]); show('record.lit', on[3] && !deck.held); show('hold.lit', !!deck.held);
    heads.forEach((h, i) => { show(`head${i}.lit`, h && on[3]); show(`led${i + 1}.lit`, h && on[3]); });
  }
  const power = (i, to = !on[i]) => { if (on[i] === to) return; on[i] = to; if (i === 3) TELL.trip(); box(i); lamps(); };
  const off = () => { const busy = on.some(Boolean) || deck.held || deck.change; on.fill(false); TELL.trip(); on.forEach((_, i) => box(i)); rig('hold', 0); lamps(); return busy; };
  /* Whatever is touched plays the tune: a table with nothing going through it is a picture. */
  const play = fn => api.act(async () => { const idle = !deck.on && deck.change < 2; if (idle) api.start(true); await fn?.(idle); });
  const hit = () => { kick = 1; api.act(() => { power(2, true); rig('hit'); }); };
  const change = () => play(async idle => {
    if (idle) { hint = 'The tune has to be playing. Give it a few beats, then press again.'; return; }
    hint = ''; if (!deck.change && deck.cut >= 0) say({ scratch: -1 }); say({ change: 1 }); await api.flip();
  });
  const PRESS = {
    binPower: () => play(() => power(0)), binBat: () => { topsOut = !topsOut; TELL.bin(); lamps(); }, seaBat: () => play(() => power(1)), tankBat: () => play(() => power(2)), tripBat: () => play(() => power(3)), tankPaper: hit, change,
    hold: () => play(() => { if (!on[3]) { hint = 'Switch the Round Trip on first: HOLD keeps what is on its tape.'; return; } rig('hold', deck.held ? 0 : 1); }), tap: () => { tapped = 1; hint = 'This tune’s tempo is known. TAP is for a record Dub can’t count.'; },
    sourceSend: () => { hint = 'Here the tune goes in. In Dub it can also be a send from your mixer.'; }, sourceMic: () => { hint = 'Here the tune goes in. In Dub it can also be a microphone.'; },
  };
  for (const i of [0, 1, 2]) PRESS[`head${i}`] = () => { if (heads[i] && heads.filter(Boolean).length === 1) return; heads[i] = !heads[i]; TELL.trip(); lamps(); };
  for (const n in KNOBS) {
    const [x, y, , r] = art.knobs[n], reach = Math.max(r + 3, 17), s = document.createElement('div'); let grab = null; sliders[n] = s;
    s.className = 'turn'; s.tabIndex = 0; for (const [a, b] of [['role', 'slider'], ['aria-label', KNOBS[n][0]], ['aria-valuemin', 0], ['aria-valuemax', 100]]) s.setAttribute(a, b);
    s.style.cssText = `left:${x - reach}px;top:${y - reach}px;width:${reach * 2}px;height:${reach * 2}px`;
    s.addEventListener('pointerdown', e => { if (e.button) return; e.preventDefault(); s.focus({ preventScroll: true }); s.setPointerCapture(e.pointerId); grab = [e.clientY - e.clientX, v[n]]; });
    s.addEventListener('pointermove', e => { if (grab) set(n, grab[1] + (grab[0] - e.clientY + e.clientX) / k / (n === 'binStep' ? 200 : 130)); });
    for (const t of ['pointerup', 'pointercancel']) s.addEventListener(t, () => { grab = null; });
    s.addEventListener('keydown', e => { const d = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1 }[e.key]; if (d) { e.preventDefault(); set(n, v[n] + d * (n === 'binStep' ? 0.1 : 0.05)); } });
    put(n); root.append(s);
  }
  for (const n in art.keys) {
    if (n === 'selector' || n === 'sourceRecord') continue;
    const [x, y, t, w, h] = art.keys[n], b = document.createElement('button'), pad = /^pad(\d)/.exec(n)?.[1], tone = /^tone(\d)/.exec(n)?.[1] ?? { snare: 5, laser: 6 }[n]; b.type = 'button'; b.className = 'touch'; b.setAttribute('aria-label', pad ? api.names[pad] : NAMES[n]);
    b.style.cssText = `left:${x - w}px;top:${y - h}px;width:${w * 2}px;height:${h * 2}px;transform:rotate(${t}deg);border-radius:${w === h ? '50%' : '4px'}`; root.append(b);
    if (tone !== undefined) { api.held(b, +tone, yes => { sirens[yes ? 'add' : 'delete'](n); show(`${n}.down`, yes); show(`${n}.lit`, yes); if (yes) hint = on[3] || on[2] ? '' : 'The siren runs into the tape echo and the springs too. Switch one on.'; }); continue; }
    const go = pad ? () => api.sample(+pad) : PRESS[n];
    b.addEventListener('pointerdown', e => { if (e.button) return; b.touched = true; show(`${n}.down`, true); go(); }); b.addEventListener('click', () => { if (!b.touched) go(); b.touched = false; });
    for (const e of ['pointerup', 'pointerleave', 'pointercancel']) b.addEventListener(e, () => show(`${n}.down`, false));
  }
  document.querySelectorAll('[data-rig]').forEach(b => b.addEventListener('click', () => ({
    echo: () => play(() => { const to = !on[3]; power(3, to); if (to) { set('tripAgain', 0.62); set('tripWet', 0.8); } }), bass: () => play(() => power(0)), hit, change, off: () => { off(); say({ clear: 1 }); hint = ''; },
  })[b.dataset.rig]()));
  lamps(); host.classList.add('live');

  /* ---- what moves by itself */
  let needle = 0, shake = 0, run = 0, at = 0, now = 0, wasHeld = -1;
  return {
    /* Nobody is at the table any more: it doesn't play on by itself. */
    leave() { if (off() && deck.change) say({ clear: 1 }); },
    dub(x) { if (Math.abs(v.sirenDub - x) > 1e-6) { v.sirenDub = x; put('sirenDub'); } },
    tick(dt) {
      now += dt; const [echo, spring, input] = deck.levels, ease = s => 1 - Math.exp(-dt / s);
      needle += (mid(0, echo / 0.2 * 0.71, 1.06) - needle) * ease(0.07); needles.forEach(n => n.setAttribute('transform', `rotate(${(-46 + 92 * needle).toFixed(2)})`));
      wheels.forEach((w, i) => { const hz = on[1] ? 0.05 * 160 ** v.seaSpeed * (i ? -0.618 : 1) : 0; w.v += (hz - w.v) * ease(0.2); w.at = (w.at + w.v * dt) % 1; w.arms.setAttribute('transform', `rotate(${(w.at * 360).toFixed(1)})`); });
      kick *= Math.exp(-dt / 0.35); shake = Math.max(kick, Math.min(spring * 5, 1)); const quiet = shake < 0.015;
      springs.forEach((s, i) => { s.hidden = quiet; if (!quiet) { const p = now * (83 + 9 * i) + i * 2.1; s.style.backgroundPosition = `${ex - sx + 98 + 0.9 * shake * Math.sin(p * 0.71)}px ${ey - sy - [-23.7, 0.4, 25.4][i] + 11 + 2.4 * shake * Math.sin(p)}px`; } });
      cuts.paper.style.transform = quiet ? '' : `rotate(${(0.02 * shake * Math.sin(now * 71)).toFixed(4)}rad) scale(${1 - kick * 0.03})`;
      run += ((on[3] ? 95 / mid(0.35, deck.round || 1, 2.5) : 0) - run) * ease(0.25); at = (at + run * dt) % long;
      splices.forEach((s, i) => { const d = (at + i * long / 3) % long, a = way.getPointAtLength(d), b = way.getPointAtLength((d + 5) % long); s.setAttribute('transform', `translate(${a.x.toFixed(1)} ${a.y.toFixed(1)}) rotate(${deg(Math.atan2(b.y - a.y, b.x - a.x)).toFixed(1)})`); });
      tapped = Math.max(0, tapped - dt / 0.18); show('tap.lit', tapped > 0); cuts['tap.lit'].style.opacity = tapped;
      show('beacon.lit', sirens.size > 0); cuts['beacon.lit'].style.opacity = 0.5 + 0.5 * Math.cos(now * 2 * Math.PI * 2.2);
      const c = deck.change; show('change.lit', c > 0); cuts['change.lit'].style.opacity = c === 1 && deck.held ? 1 : c === 1 ? 0.5 + 0.5 * Math.sin(now * 8 * Math.PI) : c === 3 ? 0.65 + 0.35 * Math.cos(now * 1.6 * Math.PI) : 1;
      const lamp = mid(0, input * 3, 1); show('in.lit', lamp >= 0.02); cuts['in.lit'].style.opacity = Math.sqrt(lamp);
      for (let i = 0; i < 8; i++) { const yes = !!(deck.playing >> i & 1); show(`pad${i}.lit`, yes); letters[i].classList.toggle('dark', yes); }
      if (wasHeld !== deck.held) { wasHeld = deck.held; lamps(); }
      if (c) hint = '';
      tell(c === 1 ? deck.held ? 'Here it comes.' : 'On the next beat.' : c === 2 ? 'The echo holds the last beat.' : c === 3 ? 'The echo holds the room and the other side is on. Press it again to let it in, or it comes in by itself.' : hint);
      document.querySelectorAll('[data-rig]').forEach(b => { const n = b.dataset.rig, lit = n === 'echo' ? on[3] : n === 'bass' ? on[0] : n === 'change' ? c > 0 : false; b.classList.toggle('lit', lit); });
    },
  };
}
