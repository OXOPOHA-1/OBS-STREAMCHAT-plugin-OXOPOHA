#!/usr/bin/env node
// Dev only: can every text of the interface be read? Checks the pairs of colours the stylesheets use, 4.5:1 for
// text and 3:1 for signs (WCAG 2.1 AA): in the two themes of css/ui.css, in the other ready ones of js/theme.js, and
// in what that makes of colours somebody might choose, also of ones that do not go together at all. Letters that were
// clearly meant to be white or black there may have less right on the background, but never less than 3:1.
//   node web/dev/check-contrast.mjs [--all]     --all prints the pairs that pass too
import fs from 'node:fs';
import vm from 'node:vm';

const read = name => fs.readFileSync(new URL('../' + name, import.meta.url), 'utf8');
const page = { window: {} };
vm.createContext(page);
for (const file of ['js/colors.js', 'js/theme.js']) vm.runInContext(read(file), page, { filename: file });
const { Colors: C, Theme } = page.window;

const css = read('css/ui.css').replace(/\/\*[\s\S]*?\*\//g, '');
const block = start => {
  const at = css.indexOf(start + ' {');
  if (at < 0) throw new Error('no "' + start + '" in ui.css');
  return Object.fromEntries(Array.from(css.slice(at, css.indexOf('}', at)).matchAll(/--([\w-]+):\s*([^;]+);/g), m => [m[1], m[2].trim()]));
};
const dark = block(':root');
const light = { ...dark, ...block(':root[data-theme="light"]') };

const THEMES = { dark, light };
const bare = {}; // theme → what is enough right on its background
const add = theme => {
  const made = Theme.tokens(theme);
  bare[theme.id] = theme.meant ? 3 : 4.5;
  THEMES[theme.id] = { ...(made.light ? light : dark), ...made.tokens };
};
for (const theme of Theme.READY) if (!THEMES[theme.id]) add(theme);
// Every brightness with every kind of accent, and a text nobody could read there.
const levels = [0, 0x33, 0x66, 0x77, 0x88, 0x99, 0xcc, 0xff].map(v => v.toString(16).padStart(2, '0'));
for (const r of levels) for (const g of levels) for (const b of levels) {
  if ((parseInt(r, 16) + parseInt(g, 16) * 3 + parseInt(b, 16) * 7) % 5) continue; // a fifth of them is plenty
  const bg = '#' + r + g + b;
  for (const accent of [bg, '#8ab4f8', '#0000ff', '#ff0000']) add({ id: bg + ' ' + accent, bg, ink: bg, accent });
}

// White, black and yellow on what is neither light nor dark.
const medium = ['#2f80ed', '#5a7a9a', '#e5484d', '#e8590c', '#e64980', '#2e8b57', '#7a7a7a', '#ff0000', '#9b59b6', '#a0a0a0', '#5f5f5f', '#336633'];
for (const bg of medium) for (const ink of ['#ffffff', '#000000', '#ffee00']) for (const accent of ['#ffee00', '#ffffff', '#101010', bg]) add({ id: [bg, ink, accent].join(' '), bg, ink, accent, meant: true });

function parse(v) {
  if (v[0] === '#') return C.parse(v);
  const f = /^rgba?\(([^)]+)\)$/.exec(v);
  if (!f) throw new Error('not a colour: ' + v);
  const n = f[1].split(',').map(Number);
  return [n[0], n[1], n[2], n[3] === undefined ? 1 : n[3]];
}

// [foreground, backgrounds, least ratio]. "a/b" is the see-through colour a on b.
const PLAIN = ['bg', 'panel', 'raised', 'field'];
const soft = name => PLAIN.map(b => name + '-soft/' + b);
const PAIRS = [
  ['text', [...PLAIN, 'hover', 'hover-raised', 'border', ...soft('accent'), ...soft('ok'), ...soft('warn'), ...soft('danger')], 4.5],
  ['muted', [...PLAIN, 'hover', ...soft('accent'), ...soft('warn'), ...soft('danger')], 4.5],
  ['faint', PLAIN, 4.5],
  ['accent', [...PLAIN, ...soft('accent')], 4.5],
  ['ok', [...PLAIN, ...soft('ok')], 4.5],
  ['warn', [...PLAIN, ...soft('warn')], 4.5],
  ['danger', [...PLAIN, ...soft('danger')], 4.5],
  ['accent-text', ['accent-fill', 'accent-hover'], 4.5],
  ['accent-edge', PLAIN, 3],
  ['danger-text', ['danger', 'danger-hover'], 4.5],
  ['toast-text', ['toast-bg'], 4.5],
  ['toast-muted', ['toast-bg', 'toast-hover/toast-bg'], 4.5],
  ['toast-accent', ['toast-bg'], 4.5],
  ['toast-ok', ['toast-bg'], 3],
  ['toast-danger', ['toast-bg'], 3],
  ['yt', ['bg', 'panel', 'raised'], 3],
  ['tw', ['bg', 'panel', 'raised'], 3],
  ['kk', ['bg', 'panel', 'raised'], 3],
  ['knob', ['track'], 1.4], // the place of the knob says it too; a switch that is off may be quiet
  ['faint', ['hover'], 3],
];

const all = process.argv.includes('--all');
let bad = 0, count = 0;
for (const [theme, tokens] of Object.entries(THEMES)) {
  const colour = name => {
    if (name.includes('/')) { const [a, b] = name.split('/'); return C.over(colour(a), colour(b)); }
    if (!tokens[name]) throw new Error('no token --' + name);
    return parse(tokens[name]);
  };
  for (const [fg, bgs, enough] of PAIRS) {
    for (const bg of bgs) {
      const least = bg === 'bg' || bg.endsWith('/bg') ? Math.min(enough, bare[theme] || 4.5) : enough;
      const under = colour(bg), r = C.ratio(C.over(colour(fg), under), under);
      count++;
      if (r < least) bad++;
      if (all || r < least) console.log((r < least ? 'LOW  ' : 'ok   ') + theme.padEnd(26) + (fg + ' on ' + bg).padEnd(36) + r.toFixed(2) + ' (needs ' + least + ')');
    }
  }
}
console.log(bad ? bad + ' of ' + count + ' pairs are too faint' : 'contrast ok: ' + count + ' pairs in ' + Object.keys(THEMES).length + ' themes');
process.exit(bad ? 1 : 0);
