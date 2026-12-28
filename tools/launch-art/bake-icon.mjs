// node bake-icon.mjs <out folder>: the icon's four drawings, 1024 by 1024 each. Needs Google Chrome.
// `scripts/generate-app-icon.sh` calls it and makes the sizes the Mac wants.
import { chrome } from '../rig-art/cdp.mjs'; import fs from 'node:fs'; import path from 'node:path';
const here = path.dirname(new URL(import.meta.url).pathname), out = process.argv[2];
if (!out) { console.error('usage: node bake-icon.mjs <out folder>'); process.exit(2); }
const c = await chrome(800, 600, 1);
try {
  await c.nav('file://' + here + '/bake.html');
  await new Promise(r => setTimeout(r, 500));
  fs.mkdirSync(out, { recursive: true });
  for (const name of ['large', 'mid', 'small', 'tiny']) {
    const picture = await c.ev(`drawIcon('${name}').toDataURL('image/png').split(',')[1]`);
    fs.writeFileSync(path.join(out, name + '.png'), Buffer.from(picture, 'base64'));
  }
} finally { if (c.logs.length) console.log(c.logs.slice(0, 12).join('\n')); await c.close(); }
