// node bake.mjs [rig|crate|play]    → apple/Dub/Resources/Guide
// node bake.mjs prep <a picture of Dub's window in Prep>
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chrome } from '../rig-art/cdp.mjs';
import * as rig from './rig.js';

const here = path.dirname(fileURLToPath(import.meta.url)), res = path.join(here, '../../apple/Dub/Resources');
const out = path.join(res, 'Guide'), which = process.argv[2] ?? 'all', wants = name => which === 'all' || which === name;
const WIDTH = 860, HEIGHT = 330; // the guide's picture, in points
fs.mkdirSync(out, { recursive: true });

const file = path.join(out, 'guide.json');
const places = fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) : {};
const round = v => Math.round(v * 1000) / 1000;
const c = await chrome(1200, 900, 1);

async function shoot(name, html, w, h, quality) {
  const tmp = path.join(os.tmpdir(), `dub-guide-${process.pid}.html`);
  fs.writeFileSync(tmp, html);
  await c.send('Emulation.setDeviceMetricsOverride', { width: Math.ceil(w), height: Math.ceil(h), deviceScaleFactor: 1, mobile: false });
  await c.send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });
  await c.nav(`file://${tmp}`);
  await new Promise(r => setTimeout(r, 400));
  await c.ev('Promise.all([...document.images,...document.querySelectorAll("image")].map(i=>i.decode?i.decode():0)).then(()=>document.fonts.ready).then(()=>1)');
  const shot = await c.send('Page.captureScreenshot', { format: 'webp', quality, clip: { x: 0, y: 0, width: Math.ceil(w), height: Math.ceil(h), scale: 1 } });
  fs.writeFileSync(path.join(out, `${name}.webp`), Buffer.from(shot.result.data, 'base64'));
  fs.rmSync(tmp);
}

try {
  if (wants('rig')) {
    const { TABLE, MIXER, ARM } = rig, gap = 12, rigWidth = 820;
    const s = (rigWidth - 2 * gap) / (2 * TABLE.w + MIXER.w), x0 = (WIDTH - rigWidth) / 2, y0 = (HEIGHT - TABLE.h * s) / 2 - 2;
    const around = { left: 50, up: 40, right: 60, down: 70 }; // the shadow
    const vinyl = `file://${path.join(res, 'Launch/record.webp')}`;
    const xs = { a: x0, mixer: x0 + TABLE.w * s + gap, b: x0 + (TABLE.w + MIXER.w) * s + 2 * gap };
    const part = async (name, body, x, box, dense = 2) => {
      const px = box[2] * s * dense;
      await shoot(name, rig.page(body, box, px), px, px * box[3] / box[2], 90);
      return x === undefined ? undefined : [x + box[0] * s, y0 + box[1] * s, box[2] * s, box[3] * s].map(round);
    };
    const boxed = ({ w, h }) => [-around.left, -around.up, w + around.left + around.right, h + around.up + around.down];
    const [ax, ay] = TABLE.pivot;
    const deck = async (letter, x) => ({
      table: await part(`table-${letter.toLowerCase()}`, rig.table(letter, vinyl), x, boxed(TABLE)),
      pivot: [x + ax * s, y0 + ay * s].map(round),
    });
    const ringBox = boxed(TABLE);
    places.rig = {
      a: await deck('A', xs.a), b: await deck('B', xs.b),
      mixer: await part('mixer', rig.mixer(), xs.mixer, boxed(MIXER)),
      // Turned about `anchor`, which goes on the pivot.
      arm: {
        size: [(ARM.left + ARM.right) * s, (ARM.up + ARM.down) * s].map(round),
        anchor: [ARM.left / (ARM.left + ARM.right), ARM.up / (ARM.up + ARM.down)].map(round),
        rest: TABLE.rest, play: TABLE.play,
      },
    };
    await part('ring', rig.ring(), undefined, ringBox);
    await part('remote', rig.remote(), undefined, ringBox);
    await part('arm', rig.arm(), undefined, [-ARM.left, -ARM.up, ARM.left + ARM.right, ARM.up + ARM.down], 3);
  }

  if (wants('play')) {
    const at = (f, x, y, w) => `<img src="file://${path.join(res, `Launch/${f}.webp`)}" style="position:absolute;left:${x * 2}px;top:${y * 2}px;width:${w * 2}px;height:${w * 2}px">`;
    await shoot('play', `<!doctype html><style>html,body{margin:0;background:transparent;overflow:hidden}</style>${at('record', -92, -86, 520)}${at('label', 74, 80, 188)}`, 860, 660, 88);
    places.play = { size: [430, 330] };
  }

  // Only by name: it needs a picture of the app.
  if (which === 'prep') {
    const screen = path.resolve(process.argv[3]);
    await shoot('prep', `<!doctype html><style>html,body{margin:0;background:transparent;overflow:hidden}html{zoom:2}
      div{position:absolute;left:133px;top:26px;width:594px;height:420px;border-radius:14px;box-sizing:border-box;background:#06070A;border:1px solid #363A44;box-shadow:0 18px 50px rgba(0,0,0,.6)}
      img{position:absolute;left:10px;top:10px;width:572px;border-radius:4px}</style><div><img src="file://${screen}"></div>`, WIDTH * 2, HEIGHT * 2, 88);
  }

  if (wants('crate')) {
    await c.send('Emulation.setDefaultBackgroundColorOverride', {});
    await c.send('Emulation.setDeviceMetricsOverride', { width: 1200, height: 700, deviceScaleFactor: 1, mobile: false });
    for (const [name, full] of [['crate-full', '11111'], ['crate-empty', '00000']]) {
      await c.nav(`file://${here}/crate.html?n=64&full=${full}&w=${WIDTH * 2}&h=${HEIGHT * 2}`);
      for (let i = 0; ; i++) {
        await new Promise(r => setTimeout(r, 250));
        const done = await c.ev('window.done||(window.err?"ERR "+window.err:"")').catch(() => '');
        if (done === true) break;
        if (done || i > 480) throw new Error(done || 'the crate took too long');
      }
      fs.writeFileSync(path.join(out, `${name}.webp`), Buffer.from(await c.ev('window.picture'), 'base64'));
    }
    // Where each bin's plate is, for the switch the app puts on it.
    places.crate = (await c.ev('window.places')).map(p => ({ plate: [p.board[0] * WIDTH, p.board[1] * HEIGHT].map(round) }));
  }
  fs.writeFileSync(file, JSON.stringify(places, null, 2) + '\n');
  for (const f of fs.readdirSync(out)) console.log(f, fs.statSync(path.join(out, f)).size);
} finally {
  if (c.logs.length) console.log(c.logs.slice(0, 8).join('\n'));
  await c.close();
}
