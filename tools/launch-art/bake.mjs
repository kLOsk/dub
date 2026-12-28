// node bake.mjs [out folder]: needs Google Chrome.
import { chrome } from '../rig-art/cdp.mjs'; import fs from 'node:fs'; import path from 'node:path';
const here = path.dirname(new URL(import.meta.url).pathname);
const out = process.argv[2] ?? path.join(here, '../../apple/Dub/Resources/Launch');
const c = await chrome(800, 600, 1);
try {
  await c.nav('file://' + here + '/bake.html');
  await new Promise(r => setTimeout(r, 500));
  fs.mkdirSync(out, { recursive: true });
  for (const [name, draw, quality] of [['record', 'pressVinyl', .82], ['label', 'printLabel', .9]]) {
    const picture = await c.ev(`${draw}().toDataURL('image/webp', ${quality}).split(',')[1]`);
    const bytes = Buffer.from(picture, 'base64'); fs.writeFileSync(path.join(out, name + '.webp'), bytes);
    console.log(name, (bytes.length / 1e6).toFixed(2), 'MB');
  }
} finally { if (c.logs.length) console.log(c.logs.slice(0, 12).join('\n')); await c.close(); }
