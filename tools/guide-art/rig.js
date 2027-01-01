// The rig in the welcome guide: a turntable, its arm, the light that says its
// timecode arrives, and a mixer. Drawn as plainly as the rest of Dub. The
// turntable has a Technics 1200's parts in a 1200's places (platter, arm,
// START·STOP, 33/45, pitch fader, the 45 adaptor's dish) and no more of it:
// Daniel took the rest out on 2026-12-30, and it stays out.
//
// Every part is a picture of its own, so the app can drop a needle and light
// one deck. Sizes are in the drawing's own units; a turntable is 1000 wide.

export const TABLE = { w: 1000, h: 779, platter: [392, 389], ring: 363, pivot: [858, 150], rest: 9, play: 23 };
export const MIXER = { w: 560, h: 779 };
// What an arm needs round its pivot, shadow and headshell included.
export const ARM = { left: 170, right: 150, up: 180, down: 610 };

const WELL = '#06070A', PAPER = '#E1DFD9', INK = '#E6E8EC', GREEN = '#6FB04A';
const TINT = { A: '#C49157', B: '#5A8088' };

const DEFS = `<defs>
<linearGradient id="dark" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#3B3F46"/><stop offset="1" stop-color="#17191D"/></linearGradient>
<linearGradient id="panel" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2B2E35"/><stop offset="1" stop-color="#191B20"/></linearGradient>
<radialGradient id="dish" cx=".42" cy=".36" r=".7"><stop offset="0" stop-color="#E9EAEA"/><stop offset=".6" stop-color="#A5A8AA"/><stop offset="1" stop-color="#6C7075"/></radialGradient>
<radialGradient id="knob" cx=".4" cy=".3" r=".8"><stop offset="0" stop-color="#545A65"/><stop offset="1" stop-color="#14161A"/></radialGradient>
<filter id="glow" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="15"/></filter>
<filter id="drop" x="-60%" y="-30%" width="240%" height="170%"><feDropShadow dx="9" dy="13" stdDeviation="8" flood-color="#000" flood-opacity=".55"/></filter>
<filter id="low" x="-30%" y="-30%" width="170%" height="170%"><feDropShadow dx="3" dy="4" stdDeviation="3" flood-color="#000" flood-opacity=".5"/></filter>
</defs>`;

const [CX, CY] = TABLE.platter, [PX, PY] = TABLE.pivot;
const many = (n, f) => Array.from({ length: n }, (_, i) => f(i)).join('');
const cabinet = ({ w, h }) =>
  `<rect x="4" y="10" width="${w}" height="${h}" rx="16" fill="#000" opacity=".5" filter="url(#glow)"/>`
  + `<rect width="${w}" height="${h}" rx="14" fill="url(#panel)"/><rect x="1.5" y="1.5" width="${w - 3}" height="${h - 3}" rx="13" fill="none" stroke="#5A606C" stroke-width="3"/>`;

/** Everything but the arm. `vinyl` is the launch screen's record. */
export function table(deck, vinyl) {
  const ticks = many(9, i => `<path d="M${i % 4 ? 900 : 894} ${438 + i * 29.5}h${i % 4 ? 12 : 18}" stroke="#5C626C" stroke-width="2.8"/>`);
  return `${cabinet(TABLE)}
<circle cx="80" cy="80" r="42" fill="${WELL}"/><circle cx="80" cy="80" r="33" fill="url(#knob)"/><circle cx="80" cy="80" r="8" fill="${WELL}"/>
<circle cx="${CX}" cy="${CY}" r="358" fill="${WELL}"/><circle cx="${CX}" cy="${CY}" r="350" fill="#31353D"/>
<circle cx="${CX}" cy="${CY}" r="341" fill="none" stroke="#8B919B" stroke-width="7" stroke-dasharray="6.4 11.45"/>
<image href="${vinyl}" x="${CX - 328}" y="${CY - 328}" width="656" height="656"/>
<circle cx="${CX}" cy="${CY}" r="108" fill="${TINT[deck]}"/>
<text x="${CX}" y="${CY - 34}" text-anchor="middle" font-size="66" font-weight="800" fill="#14100A">${deck}</text>
<text x="${CX}" y="${CY + 66}" text-anchor="middle" font-size="22" font-weight="700" letter-spacing="2.5" fill="#14100A">TIMECODE</text>
<circle cx="${CX}" cy="${CY}" r="9" fill="#C9CDD3"/>
<rect x="18" y="668" width="92" height="92" rx="9" fill="${WELL}"/><rect x="25" y="675" width="78" height="78" rx="6" fill="url(#dark)"/><rect x="25" y="675" width="78" height="3" rx="1.5" fill="#6A707B"/>
<rect x="118" y="730" width="102" height="30" rx="7" fill="${WELL}"/><rect x="122" y="734" width="46" height="22" rx="4" fill="url(#dark)"/><rect x="170" y="734" width="46" height="22" rx="4" fill="url(#dark)"/><rect x="133" y="742.5" width="24" height="5" rx="2.5" fill="#FF5A3C"/><rect x="181" y="742.5" width="24" height="5" rx="2.5" fill="#5C626C"/>
${ticks}<rect x="942" y="424" width="12" height="264" rx="6" fill="${WELL}"/><circle cx="882" cy="556" r="6.5" fill="${GREEN}"/>
<g filter="url(#low)"><rect x="915" y="534" width="66" height="44" rx="5" fill="url(#dark)" stroke="${WELL}"/><rect x="915" y="553.5" width="66" height="5" fill="${INK}"/></g>
<circle cx="${PX}" cy="${PY}" r="106" fill="${WELL}"/><circle cx="${PX}" cy="${PY}" r="104" fill="none" stroke="#4A4F59" stroke-width="3"/><circle cx="${PX}" cy="${PY}" r="76" fill="url(#knob)"/><circle cx="${PX}" cy="${PY}" r="64" fill="none" stroke="#6A707B" stroke-width="7" stroke-dasharray="4 9.4"/>`;
}

/** Hanging straight down from its pivot at 0, 0: the app turns it. */
export function arm() {
  const tube = 'M0 -20C2 46 5 88 14 134C26 190 44 226 44 276C44 336 18 366 -8 412';
  return `<g filter="url(#drop)">
<rect x="-8" y="-90" width="16" height="70" fill="#8B919B"/><rect x="-34" y="-136" width="68" height="66" rx="8" fill="url(#dark)" stroke="${WELL}" stroke-width="2"/><rect x="-34" y="-83" width="68" height="5" fill="${INK}"/>
<path d="${tube}" fill="none" stroke="#6A707A" stroke-width="22" stroke-linecap="round"/><path d="${tube}" fill="none" stroke="#DDE0E5" stroke-width="13" stroke-linecap="round"/>
<circle r="35" fill="#8B919B"/><circle r="31" fill="#A9AEB6"/><circle r="15" fill="#23262D"/>
<g transform="translate(-8 410) rotate(29.5)"><path d="M23 62H48" stroke="#A3A8B0" stroke-width="8" stroke-linecap="round"/><rect x="-15" y="-6" width="30" height="26" rx="4" fill="#8B919B"/><path d="M-15 18H15L25 46V128Q25 135 18 135H-18Q-25 135 -25 128V46Z" fill="#23262D" stroke="${WELL}" stroke-width="3"/><rect x="-16" y="78" width="32" height="48" rx="4" fill="${PAPER}"/></g>
</g>`;
}

/** The light round the platter, with the platter itself left out of it. */
export function ring() {
  return `<mask id="round"><rect x="-200" y="-200" width="1400" height="1200" fill="#fff"/><circle cx="${CX}" cy="${CY}" r="350" fill="#000"/></mask>
<g mask="url(#round)"><circle cx="${CX}" cy="${CY}" r="366" fill="none" stroke="${GREEN}" stroke-width="22" opacity=".6" filter="url(#glow)"/><circle cx="${CX}" cy="${CY}" r="${TABLE.ring}" fill="none" stroke="${GREEN}" stroke-width="9"/></g>`;
}

/** A wireless remote on the label, beside the spindle, clear of the letter: small,
    dark and of no maker. It lies over a turntable as the ring does. */
export function remote() {
  const x = CX + 13, y = CY - 31;
  return `<g filter="url(#low)"><rect x="${x}" y="${y}" width="88" height="76" rx="24" fill="url(#dark)" stroke="${WELL}" stroke-width="2.5"/></g>
<rect x="${x + 4}" y="${y + 4}" width="80" height="68" rx="20" fill="none" stroke="#6A707B" stroke-width="2"/><rect x="${x + 28}" y="${y + 35}" width="32" height="6" rx="3" fill="${GREEN}"/>`;
}

/** The DJ's own mixer: nothing on it is Dub's, so nothing on it is named. */
export function mixer() {
  const knobs = [[132, 96, 0], [132, 206, 8], [132, 316, -22], [428, 96, 0], [428, 206, -14], [428, 316, 26]].map(([x, y, a]) =>
    `<g transform="translate(${x} ${y})"><circle r="46" fill="none" stroke="#5C626C" stroke-width="4" stroke-dasharray="3 23.3" stroke-dashoffset="2" pathLength="289"/><circle r="36" cy="4" fill="#000" opacity=".5"/><circle r="35" fill="url(#knob)"/><circle r="26" fill="none" stroke="#000" stroke-opacity=".35" stroke-width="3"/><path transform="rotate(${a})" d="M0 -12V-31" stroke="${INK}" stroke-width="6" stroke-linecap="round"/></g>`).join('');
  const faders = [132, 428].map(x =>
    `<rect x="${x - 5}" y="430" width="10" height="196" rx="5" fill="${WELL}"/>` + many(9, i => `<path d="M${x - 34} ${440 + i * 22}h14M${x + 20} ${440 + i * 22}h14" stroke="#5C626C" stroke-width="2.4"/>`)
    + `<g filter="url(#low)"><rect x="${x - 28}" y="446" width="56" height="34" rx="4" fill="url(#dark)" stroke="${WELL}"/><rect x="${x - 28}" y="461" width="56" height="4" fill="${INK}"/></g>`).join('');
  const leds = [246, 288].map(x => many(12, i => `<rect x="${x}" y="${72 + i * 24}" width="26" height="14" rx="3" fill="#33373F"/>`)).join('');
  const screws = [24, 536].map(x => [24, 755].map(y => `<circle cx="${x}" cy="${y}" r="8" fill="url(#dish)"/>`).join('')).join('');
  return `${cabinet(MIXER)}${screws}${knobs}${faders}${leds}
<rect x="164" y="695" width="232" height="10" rx="5" fill="${WELL}"/><g filter="url(#low)"><rect x="262" y="668" width="36" height="64" rx="4" fill="url(#dark)" stroke="${WELL}"/><rect x="278" y="668" width="4" height="64" fill="${INK}"/></g>`;
}

/** A part on a page of its own: `box` is left, top, width, height in its units. */
export const page = (body, [x, y, w, h], px) =>
  `<!doctype html><meta charset="utf-8"><style>html,body{margin:0;background:transparent}svg{display:block;font-family:-apple-system,"SF Pro Text",sans-serif}</style><svg width="${px}" height="${px * h / w}" viewBox="${x} ${y} ${w} ${h}">${DEFS}${body}</svg>`;
