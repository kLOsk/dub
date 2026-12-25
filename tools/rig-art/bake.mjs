// node bake.mjs [out folder] [points → pixels] — needs Google Chrome.
import { chrome } from './cdp.mjs'; import fs from 'node:fs'; import path from 'node:path';
const here = path.dirname(new URL(import.meta.url).pathname);
const [, , out = path.join(here, '../../apple/Dub/Resources/Rig'), scale = '2.4', only = ''] = process.argv;
const c = await chrome(800, 900, 1), t0 = Date.now(); let ok = false;
try {
  await c.nav('file://' + here + `/bake.html?s=${scale}&only=${only}`);
  for (let i = 0; i < 1200 && !ok; i++) { await new Promise(r => setTimeout(r, 250)); const d = await c.ev('window.done||(window.err?"ERR "+window.err:"")').catch(() => ''); if (d === true) ok = true; else if (d) throw new Error(d); }
  if (!ok) throw new Error('timed out');
  fs.mkdirSync(out, { recursive: true });
  let bytes = 0; for (const n of await c.ev('Object.keys(files)')) { const b = Buffer.from(await c.ev(`files[${JSON.stringify(n)}]`), 'base64'); bytes += b.length; fs.writeFileSync(path.join(out, n + '.webp'), b); }
  fs.writeFileSync(path.join(out, 'rig.json'), JSON.stringify(await c.ev('manifest'), null, 1) + '\n');
  console.log(`${(bytes / 1e6).toFixed(1)} MB in ${((Date.now() - t0) / 1000).toFixed(0)} s`);
} finally { if (c.logs.length) console.log(c.logs.slice(0, 12).join('\n')); await c.close(); }
