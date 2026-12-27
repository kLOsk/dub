// Renders the table once, then every part that can change on its own, and
// keeps of each only what differs from the table: a cut-out whose colour and
// transparency put exactly that difference back. Light falling on the boxes
// round a lamp is part of the lamp's cut-out.
(async () => { try {
  const q = new URLSearchParams(location.search), OS = +q.get('s') || 2.4, S = OS * (+q.get('ss') || 2);
  for (const f of ['400 20px SignPainter', '400 20px Phosphate', '700 20px "Bradley Hand"', '900 20px Superclarendon', '700 20px Futura', '400 20px Impact']) { const c = document.createElement('canvas').getContext('2d'); c.font = f; c.fillText('x', 0, 0); }
  const w = Math.round(W2 * S), hh = Math.round(H2 * S), OW = Math.round(W2 * OS), OH = Math.round(H2 * OS);
  const mk = (a = w, b = hh) => { const c = document.createElement('canvas'); c.width = a; c.height = b; return c; };
  const painted = (f, ...a) => { const c = mk(); f(c.getContext('2d'), S, ...a); return c; };
  const cv = mk(), gl = cv.getContext('webgl2', { preserveDrawingBuffer: true, antialias: false });
  gl.getExtension('EXT_color_buffer_float'); gl.getExtension('OES_texture_float_linear');
  const names = `#define NU ${PARTS.length}\n` + PARTS.map((n, i) => `#define ${n} ${i}`).join('\n');
  const devs = Object.entries(D).map(([k, d]) => `const vec4 ${k.toUpperCase()}=vec4(${d.slice(0, 4).map(x => x.toFixed(2)).join()});const float ${k.toUpperCase()}r=${d[4].toFixed(3)};`).join('\n');
  // Lamps throw light on the boxes round them: box, place, height, strength, colour, whose.
  const orange = [1, .5, .12], red = [1, .09, .04];
  const Ls = [[...SPOTS.binLamp, 34, 260, [.25, .5, 1], 'BINON'], ['sea', 166, 20, 28, 90, orange, 'SEAON'], [...SPOTS.tankLamp, 26, 110, [.2, 1, .7], 'TANKON'],
    ['trip', 553, 118, 44, 320, orange, 'TRIPON'], ['trip', 348, 52, 48, 170, [1, .7, .35], 'TRIPON'],
    ...[0, 1, 2, 3].map(i => ['trip', 84 + 34 * i, 60, 16, 130, i ? orange : [1, .14, .06], 'HEAD' + i]), ...[0, 1, 2].map(i => ['trip', 436 + 36 * i, 34, 42, 170, orange, 'HEAD' + (i + 1)]),
    ['trip', 550, 34, 42, 150, [1, .8, .45], 'TAPLIT'], ['trip', 495, 81, 44, 420, red, 'HOLDLIT'],
    ['siren', 387, 27, 48, 1100, red, 'BEACON'], ...[0, 1, 2, 3, 4].map(i => ['siren', 40 + 56 * i, 51, 42, 420, [1, .12, .05], 'TONE' + i]),
    ['swap', 69, 64, 64, 1000, [1, .07, .03], 'SWAPLIT'], ...[0, 1, 2, 3, 4, 5, 6, 7].map(i => ['samp', 56 + 90 * (i % 4), 29 + 57 * Math.floor(i / 4), 38, 200, [.3, 1, .45], 'PAD' + i]),
    ['inp', 24, 98, 34, 100, [1, .25, .1], 'INLAMP']];
  const v = (x, n = 2) => x.map(k => k.toFixed(n)).join();
  const lights = `const int NL=${Ls.length};const vec4 LP[NL]=vec4[](${Ls.map(l => `vec4(${v([...onTable(l[0], l[1], l[2]), l[3], l[4]])})`)});const vec3 LC[NL]=vec3[](${Ls.map(l => `vec3(${v(l[5], 3)})`)});const int LG[NL]=int[](${Ls.map(l => l[6])});`;
  const sh = (t, s) => { const o = gl.createShader(t); gl.shaderSource(o, s); gl.compileShader(o); if (!gl.getShaderParameter(o, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(o)); return o; };
  const pg = id => { const p = gl.createProgram(); gl.attachShader(p, sh(gl.VERTEX_SHADER, '#version 300 es\nvoid main(){vec2 v=vec2((gl_VertexID<<1)&2,gl_VertexID&2);gl_Position=vec4(v*2.-1.,0,1);}'));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, document.getElementById(id).textContent.trim().replace('//NAMES', names).replace('//DEVS', devs).replace('//LIGHTS', lights))); gl.linkProgram(p); if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p)); return p; };
  const P1 = pg('geo'), P2 = pg('lit');
  const tex = (unit, src, fmt) => { const t = gl.createTexture(); gl.activeTexture(gl.TEXTURE0 + unit); gl.bindTexture(gl.TEXTURE_2D, t); if (src) { gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, src); } else gl.texStorage2D(gl.TEXTURE_2D, 1, fmt, w, hh);
    for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, src ? gl.LINEAR : gl.NEAREST); for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE); return t; };
  tex(3, painted(drawInk, false)); tex(4, painted(drawRelief, false)); tex(5, painted(drawInk, true)); tex(6, painted(drawRelief, true));
  const T = [tex(0, null, gl.RGBA32F), tex(1, null, gl.RGBA16F), tex(2, null, gl.RGBA16F)], fb = gl.createFramebuffer();
  gl.bindFramebuffer(gl.FRAMEBUFFER, fb); T.forEach((t, i) => gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0 + i, gl.TEXTURE_2D, t, 0));
  const both = [gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1, gl.COLOR_ATTACHMENT2]; gl.viewport(0, 0, w, hh); gl.enable(gl.SCISSOR_TEST);
  // One render: which parts are on, and the part of the table it can change ([x0, y0, x1, y1]).
  const pass = (p, on, rect, grow, set) => { gl.useProgram(p); const u = n => gl.getUniformLocation(p, n); gl.uniform1f(u('uS'), S); gl.uniform1f(u('uH'), H2); gl.uniform4f(u('uOff'), X0, Y0, W2, H2);
    gl.uniform1fv(u('u[0]'), PARTS.map(n => on[n] || 0)); set(u);
    const a = Math.max(0, Math.floor((rect[0] - X0 - grow) * S)), b = Math.min(w, Math.ceil((rect[2] - X0 + grow) * S)), c = Math.max(0, Math.floor((H2 - (rect[3] - Y0 + grow)) * S)), d = Math.min(hh, Math.ceil((H2 - (rect[1] - Y0 - grow)) * S));
    for (let y = c; y < d; y += 640) for (let x = a; x < b; x += 640) { gl.scissor(x, y, Math.min(640, b - x), Math.min(640, d - y)); gl.drawArrays(gl.TRIANGLES, 0, 3); gl.flush(); } };
  const out = mk(OW, OH), oc = out.getContext('2d', { willReadFrequently: true }); oc.imageSmoothingQuality = 'high';
  const px = r => { const x = Math.max(0, Math.floor((r[0] - X0) * OS)), y = Math.max(0, Math.floor((r[1] - Y0) * OS)); return [x, y, Math.min(OW, Math.ceil((r[2] - X0) * OS)) - x, Math.min(OH, Math.ceil((r[3] - Y0) * OS)) - y]; };
  const all = [X0, Y0, X0 + W2, Y0 + H2];
  const render = (on, rect = all, hot = false, labels = false) => { gl.bindFramebuffer(gl.FRAMEBUFFER, fb); gl.drawBuffers(both);
    pass(P1, on, rect, 45, u => { gl.uniform1i(u('uInk'), hot ? 5 : 3); gl.uniform1i(u('uRel'), labels ? 6 : 4); });
    gl.bindFramebuffer(gl.FRAMEBUFFER, null); pass(P2, on, rect, 3, u => { gl.uniform1i(u('t0'), 0); gl.uniform1i(u('t1'), 1); gl.uniform1i(u('t2'), 2); gl.uniform2f(u('uRes'), w, hh); }); gl.finish();
    const [x, y, a, b] = px(rect); oc.clearRect(x, y, a, b); oc.drawImage(cv, x * S / OS, y * S / OS, a * S / OS, b * S / OS, x, y, a, b); };
  const files = {}, cuts = {}; window.files = files;
  const save = async (name, canvas, quality) => { const b = await new Promise(r => canvas.toBlob(r, 'image/webp', quality)); const a = new Uint8Array(await b.arrayBuffer()); let s = ''; for (let i = 0; i < a.length; i += 32768) s += String.fromCharCode(...a.subarray(i, i + 32768)); files[name] = btoa(s); };
  render({}); await save('table', out, .93);
  const gerr = gl.getError(); if (gerr) throw new Error('gl ' + gerr);
  const base = oc.getImageData(0, 0, OW, OH).data;
  if (q.get('only')) { window.manifest = {}; window.done = true; return; }
  // A cut-out: `keep(x, y)` in table points says how much of it to use.
  const cut = async (name, rect, keep, whole, solid) => { const [X, Y, a, b] = px(rect), im = oc.getImageData(X, Y, a, b), d = im.data; let x0 = a, y0 = b, x1 = -1, y1 = -1;
    for (let y = 0; y < b; y++) for (let x = 0; x < a; x++) { const i = 4 * (y * a + x), j = 4 * ((y + Y) * OW + x + X), k = keep ? keep((x + X + .5) / OS + X0, (y + Y + .5) / OS + Y0) : 1; let al = whole ? 255 : 0;
      if (!whole) for (let c = 0; c < 3; c++) { const df = d[i + c] - base[j + c]; al = Math.max(al, df > 0 ? 255 * df / Math.max(1, 255 - base[j + c]) : -255 * df / Math.max(1, base[j + c])); }
      if (solid && solid((x + X + .5) / OS + X0, (y + Y + .5) / OS + Y0)) al = 255;
      if (al * k < 2.5) { d[i + 3] = 0; continue; } al = Math.min(255, Math.ceil(al));
      if (!whole) for (let c = 0; c < 3; c++) d[i + c] = Math.max(0, Math.min(255, Math.round(base[j + c] + (d[i + c] - base[j + c]) * 255 / al)));
      d[i + 3] = Math.round(al * k); if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; }
    if (x1 < 0) throw new Error(name + ' changes nothing');
    const c = mk(x1 - x0 + 1, y1 - y0 + 1); c.getContext('2d').putImageData(im, -x0, -y0, x0, y0, c.width, c.height);
    await save(name, c, .92); cuts[name] = [(X + x0) / OS + X0, (Y + y0) / OS + Y0, c.width / OS, c.height / OS].map(n => +n.toFixed(3)); };
  const about = (at, rx, ry) => [at[0] - rx, at[1] - ry, at[0] + rx, at[1] + ry], soft = (at, r, from = .55) => (x, y) => { const t = Math.min(1, Math.max(0, (1 - Math.hypot(x - at[0], y - at[1]) / r) / (1 - from))); return t * t * (3 - 2 * t); };
  const box = (k, m = 0) => { const [x, y, a, b] = D[k]; return [x - m, y - m, x + a + m, y + b + m]; };
  // Knobs, turned by a quarter of a flute at a time.
  for (let t = 1; t < 4; t++) for (const k of Object.keys(D)) { const mine = Object.entries(KNOBS).filter(e => e[1][0] === k); if (!mine.length) continue; render({ TURN: t }, box(k));
    for (const [n, [b, x, y, r]] of mine) { const at = onTable(b, x, y); await cut(`${n}.${t}`, about(at, r * .93, r * .93), soft(at, r * .93, .965), true); } }
  // Paint: the chosen step and source.
  render({}, box('bin'), true); for (let i = 0; i < 11; i++) { const a = (-140 + 28 * i) * Math.PI / 180, at = onTable('bin', 116 + Math.sin(a) * 100, 130 - Math.cos(a) * 98); await cut('step' + i, about(at, 14, 8)); }
  render({}, box('inp'), true); for (const [i, n] of ['sourceRecord', 'sourceSend', 'sourceMic'].entries()) { const [b, x, y, a, h] = KEYS[n]; await cut('hot' + i, about(onTable(b, x, y), a, h)); }
  // Things that move.
  for (let i = 1; i < 3; i++) { render({ SEL: i }, box('inp')); await cut('selector' + i, box('inp')); }
  for (const n of ['binBat', 'binPower', 'seaBat', 'tankBat', 'tripBat']) { const [b, x, y] = KEYS[n], r = about(onTable(b, x, y), 42, 42); render({ FLIP: n === 'binPower' ? 2 : 1 }, r); await cut(n, r); }
  { const [b, x, y] = KEYS.tankPaper, r = about(onTable(b, x, y), 60, 70); render({ PAPER: 1 }, r, true);
    // The springs shake behind it, so the paper itself is all there; only its shadow is a difference.
    const at = onTable(b, x, y), t = D[b][4] * Math.PI / 180 - .05, c = Math.cos(t), s = Math.sin(t);
    await cut('paper', r, null, false, (X, Y) => Math.abs((X - at[0]) * c + (Y - at[1]) * s) < 32.4 && Math.abs(-(X - at[0]) * s + (Y - at[1]) * c) < 45.4); }
  { render({}, box('samp', 4), false, true); for (let i = 0; i < 8; i++) await cut('label' + i, about(onTable(...SPOTS['label' + i]), 44, 11)); }
  for (const k of ['trip', 'siren', 'swap', 'samp']) { render({ DOWN: 1 }, box(k)); for (const [n, [b, x, y, a, h]] of Object.entries(KEYS)) if (b === k && !/Lamp|Bat/.test(n)) await cut(n + '.down', about(onTable(b, x, y), a + 12, h + 12)); }
  // Things that light, and how far their light is kept.
  const light = async (name, on, spots, r) => { const at = spots.map(s => onTable(...s)), rect = [Math.min(...at.map(p => p[0])) - r, Math.min(...at.map(p => p[1])) - r, Math.max(...at.map(p => p[0])) + r, Math.max(...at.map(p => p[1])) + r];
    render(on, rect); await cut(name + '.lit', rect, (x, y) => Math.max(...at.map(p => soft(p, r)(x, y)))); };
  await light('bin', { BINON: 1 }, [SPOTS.binLamp], 85); await light('sea', { SEAON: 1 }, [SPOTS.seaLamp], 60); await light('tank', { TANKON: 1 }, [SPOTS.tankLamp], 60);
  await light('trip', { TRIPON: 1 }, [SPOTS.tripLamp], 85); await light('meter', { TRIPON: 1 }, [['trip', 320, 60], ['trip', 348, 60], ['trip', 376, 60]], 62); await light('record', { HEAD0: 1 }, [['trip', 84, 60]], 48);
  for (let i = 0; i < 3; i++) { await light('led' + (i + 1), { ['HEAD' + (i + 1)]: 1 }, [['trip', 118 + 34 * i, 60]], 48); await light('head' + i, { ['HEAD' + (i + 1)]: 1 }, [['trip', 436 + 36 * i, 34]], 56); }
  await light('tap', { TAPLIT: 1 }, [['trip', 550, 34]], 56); await light('hold', { HOLDLIT: 1 }, [440, 468, 495, 522, 550].map(x => ['trip', x, 81]), 75);
  for (let i = 0; i < 5; i++) await light('tone' + i, { ['TONE' + i]: 1 }, [['siren', 40 + 56 * i, 51]], 75);
  await light('beacon', { BEACON: 1 }, [['siren', 387, 27]], 130); await light('change', { SWAPLIT: 1 }, [['swap', 69, 64]], 130); await light('in', { INLAMP: 1 }, [['inp', 24, 98]], 55);
  for (let i = 0; i < 8; i++) await light('pad' + i, { ['PAD' + i]: 1 }, [[...SPOTS['label' + i].slice(0, 2), 29 + 57 * Math.floor(i / 4)]].concat([-22, 22].map(o => ['samp', 56 + 90 * (i % 4) + o, 29 + 57 * Math.floor(i / 4)])), 52);
  // Where everything is, for the app: table points, and the box's own angle.
  const place = ([b, x, y, ...rest]) => [...onTable(b, x, y).map(n => +n.toFixed(2)), D[b][4], ...rest];
  const each = o => Object.fromEntries(Object.entries(o).map(([k, e]) => [k, place(e)]));
  window.manifest = { table: [W, H], extent: [X0, Y0, W2, H2], cuts, boxes: D, knobs: each(KNOBS), keys: each(KEYS), spots: each(SPOTS), tapePath: HOLD };
  window.done = true;
} catch (e) { console.log('E ' + e.stack); window.err = e.message; } })();
