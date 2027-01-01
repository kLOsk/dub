// node pictures.mjs → ../img/{sleeve,phase-label,phase-receiver}.webp, from sleeve.html and phase.html; needs Google Chrome and a checkout of Dub with tools/rig-art.
import fs from 'node:fs'; import path from 'node:path'; import { fileURLToPath } from 'node:url';
const here = path.dirname(fileURLToPath(import.meta.url)), { chrome } = await import(process.env.DUB_CDP ?? path.join(here, '../../tools/rig-art/cdp.mjs')), c = await chrome(1200, 1500, 1);
const shoot = async (file, ...parts) => { await c.nav(`file://${here}/${file}`); await new Promise(r => setTimeout(r, 1200)); for (const [name, x, y, width, height] of parts) { const shot = await c.send('Page.captureScreenshot', { format: 'webp', quality: 84, captureBeyondViewport: true, clip: { x, y, width, height, scale: 1 } }); fs.writeFileSync(path.join(here, `../img/${name}.webp`), Buffer.from(shot.result.data, 'base64')); } };
try {
  await c.send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });
  await shoot('sleeve.html', ['sleeve', 0, 0, 1200, 1170]); await shoot('phase.html', ['phase-label', 40, 40, 520, 520], ['phase-receiver', 0, 620, 552, 860]);
} finally { await c.close(); }
