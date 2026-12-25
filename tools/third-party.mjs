#!/usr/bin/env node
// Writes THIRD-PARTY.md (the list) and THIRD-PARTY-LICENSES.txt (the texts) from what cargo compiles into the
// plugin and the installer. Run it after every change of Cargo.lock. Node 22 or newer, no dependencies.
//
//   node tools/third-party.mjs           write both files
//   node tools/third-party.mjs --check   fail when they are not up to date
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const TARGET = 'x86_64-pc-windows-msvc';
const cargo = (...args) => execFileSync('cargo', args, { cwd: ROOT, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] });

const metadata = JSON.parse(cargo('metadata', '--format-version', '1', '--locked', '--filter-platform', TARGET));
const packages = new Map(metadata.packages.map(p => [p.name + ' ' + p.version, p]));
// Only what comes from elsewhere: our own crates have no source.
function crates(product) {
  const tree = cargo('tree', '-p', product, '--target', TARGET, '-e', 'normal', '--prefix', 'none', '--locked', '-f', '{p}');
  const names = tree.split('\n').map(line => /^(\S+) v(\S+)/.exec(line)).filter(Boolean).map(m => m[1] + ' ' + m[2]);
  return [...new Set(names)].filter(name => packages.get(name)?.source).sort();
}
const plugin = crates('streamchat-obs');
const setup = crates('streamchat-setup').filter(name => !plugin.includes(name));

const font = (name, version, file, source) => ({ name, version, licence: 'SIL Open Font License 1.1', file: `web/fonts/${file}-LICENSE.txt`, source });
const FONTS = [
  font('Caveat', '2.000', 'Caveat', 'https://github.com/googlefonts/caveat'),
  font('Geist Mono', '1.701', 'GeistMono', 'https://github.com/vercel/geist-font'),
  font('Geologica', '1.010', 'Geologica', 'https://github.com/monokromskriftforlag/geologisk'),
  font('Golos Text', '2.005', 'GolosText', 'https://github.com/googlefonts/golos-text'),
  font('Lora', '3.008', 'Lora', 'https://github.com/cyrealtype/Lora-Cyrillic'),
  font('Monocraft', '4.2.1', 'Monocraft', 'https://github.com/IdreesInc/Monocraft'),
  font('Nunito', '3.602', 'Nunito', 'https://github.com/googlefonts/nunito'),
  font('Onest', '2.001', 'Onest', 'https://github.com/googlefonts/onest'),
  font('Rubik', '2.300', 'Rubik', 'https://github.com/googlefonts/rubik'),
  // Its Cyrillic is Bulgarian unless the language says otherwise; in the file here the Russian letters are the default.
  font('Sofia Sans Extra Condensed (Cyrillic changed to the Russian shapes)', '4.101', 'SofiaSansExtraCondensed', 'https://github.com/lettersoup/Sofia-Sans'),
  font('Tektur', '1.005', 'Tektur', 'https://github.com/hyvyys/Tektur'),
  font('TikTok Sans', '4.000', 'TikTokSans', 'https://github.com/tiktok/TikTokSans'),
];

const table = list => ['| Crate | Version | Licence |', '|---|---|---|',
  ...list.map(name => { const p = packages.get(name); return `| ${p.name} | ${p.version} | ${p.license || 'see its licence file'} |`; })].join('\n');
const list = `# Third-party components

Stream Chat is licensed under the GNU GPL v3 (see [LICENSE](LICENSE) and [NOTICE](NOTICE)). It contains the
following third-party work, each under its own licence. The texts of all these licences are in
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt), which also comes with the plugin. Both files are written by
\`tools/third-party.mjs\`.

## Fonts

| Component | Version | Licence | Source |
|---|---|---|---|
${FONTS.map(f => `| ${f.name} | ${f.version} | ${f.licence} ([text](${f.file})) | ${f.source} |`).join('\n')}

## Emoji pictures

Standard emoji in chat messages are shown with Google's Noto Emoji images, loaded from
fonts.gstatic.com at run time (Apache License 2.0); they are not bundled.

## Rust libraries compiled into the plugin

${table(plugin)}

## Rust libraries compiled into the installer

\`Stream-Chat-Setup-<version>.exe\` and the uninstaller it leaves on the computer also contain these, besides the
ones listed above. The window uses the fonts of Windows; none are bundled.

${table(setup)}
`;

// ---------- the texts: every one once, with all who use it ----------
const clean = text => text.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n').replace(/[ \t]+$/gm, '').replace(/^\n+|\n+$/g, '');
const texts = new Map(); // how the words read -> { text, users }
const without = [];
function add(user, text) {
  const key = text.replace(/\s+/g, ' ');
  if (!texts.has(key)) texts.set(key, { text, users: [] });
  const { users } = texts.get(key);
  if (!users.includes(user)) users.push(user);
}
for (const f of FONTS) add(f.name + ' ' + f.version, clean(fs.readFileSync(path.join(ROOT, f.file), 'utf8')));
for (const name of [...plugin, ...setup]) {
  const p = packages.get(name), dir = path.dirname(p.manifest_path);
  const files = fs.readdirSync(dir).filter(f => /^(un)?licen[cs]e|^copying|^notice|^copyright/i.test(f) && fs.statSync(path.join(dir, f)).isFile());
  // Of several licences to choose from, the short one is enough.
  const mit = files.filter(f => /mit/i.test(f));
  if (mit.length && /\bMIT\b/.test(p.license) && !/AND/.test(p.license)) files.splice(0, files.length, ...mit);
  if (p.license_file && !files.includes(p.license_file)) files.push(p.license_file);
  for (const f of files.sort()) add(name, clean(fs.readFileSync(path.join(dir, f), 'utf8')));
  if (!files.length) without.push(p);
}
const line = '='.repeat(100);
const wrap = names => { const out = ['']; for (const n of names) { const last = out.at(-1); if (last && last.length + n.length + 2 > 98) { out[out.length - 1] += ','; out.push(n); } else out[out.length - 1] = last ? last + ', ' + n : n; } return out.join('\n'); };
const book = [`The licences of the work of others that Stream Chat contains. THIRD-PARTY.md lists that work with its versions.`,
  ...[...texts.values()].map(({ text, users }) => `${line}\n${wrap(users)}\n${line}\n\n${text}`),
  ...(without.length ? [`${line}\nThese come without a file with a licence. What they say about it themselves:\n${line}\n\n` +
    without.map(p => `${p.name} ${p.version}: ${p.license}${p.authors.length ? ', by ' + p.authors.map(a => a.replace(/\s*<.*>/, '')).join(', ') : ''}${p.repository ? ', ' + p.repository : ''}`).join('\n')] : []),
].join('\n\n\n') + '\n';

let stale = false;
for (const [file, text] of [['THIRD-PARTY.md', list], ['THIRD-PARTY-LICENSES.txt', book]]) {
  const at = path.join(ROOT, file);
  const same = fs.existsSync(at) && fs.readFileSync(at, 'utf8').replace(/\r\n/g, '\n') === text;
  if (process.argv.includes('--check')) { if (!same) { stale = true; console.error(file + ' is out of date: run node tools/third-party.mjs'); } }
  else if (!same) { fs.writeFileSync(at, text); console.log('written: ' + file); }
}
if (stale) process.exit(1);
console.log(`third party ok: ${plugin.length} crates in the plugin, ${setup.length} more in the installer, ${texts.size} texts, ${without.length} crates without one`);
