#!/usr/bin/env node
// Checks web/locale: every area exists in every language, with the same keys and the same {placeholders}.
// Plural values ({one, few, many, other}) count as one key; their forms may differ per language,
// but each needs "other". Exits 1 on any difference.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = process.argv[2] ? path.resolve(process.argv[2]) : path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', 'locale');
const LANGS = ['en', 'ru', 'uk'];
const PLURAL = ['zero', 'one', 'two', 'few', 'many', 'other'];
const problems = [];

const isPlural = v => v && typeof v === 'object' && !Array.isArray(v) && Object.keys(v).length > 0 &&
  Object.keys(v).every(k => PLURAL.includes(k));

function flatten(obj, prefix, out, file) {
  for (const [k, v] of Object.entries(obj)) {
    const key = prefix ? prefix + '.' + k : k;
    if (typeof v === 'string') out.set(key, v);
    else if (isPlural(v)) {
      if (typeof v.other !== 'string') problems.push(file + ': ' + key + ' has no "other" form');
      out.set(key, v);
    } else if (v && typeof v === 'object' && !Array.isArray(v)) flatten(v, key, out, file);
    else problems.push(file + ': ' + key + ' is not a string or plural object');
  }
  return out;
}

const holes = v => {
  const set = new Set();
  for (const s of typeof v === 'string' ? [v] : Object.values(v)) for (const m of String(s).matchAll(/\{(\w+)\}/g)) set.add(m[1]);
  if (typeof v !== 'string') set.delete('n');
  return [...set].sort().join(',');
};

const areas = new Set();
for (const lang of LANGS) {
  const dir = path.join(ROOT, lang);
  if (!fs.existsSync(dir)) { problems.push('missing folder locale/' + lang); continue; }
  for (const f of fs.readdirSync(dir)) if (f.endsWith('.json')) areas.add(f.slice(0, -5));
}

let total = 0;
for (const area of [...areas].sort()) {
  const maps = {};
  for (const lang of LANGS) {
    const file = path.join('locale', lang, area + '.json');
    try {
      maps[lang] = flatten(JSON.parse(fs.readFileSync(path.join(ROOT, lang, area + '.json'), 'utf8')), '', new Map(), file);
    } catch (e) {
      problems.push(file + ': ' + (e.code === 'ENOENT' ? 'missing' : e.message));
    }
  }
  if (!maps.en) continue;
  for (const [key, v] of maps.en) {
    if (!key.startsWith(area + '.')) problems.push(area + ': "' + key + '" should start with "' + area + '."');
    total++;
    for (const lang of LANGS) {
      if (lang === 'en' || !maps[lang]) continue;
      const w = maps[lang].get(key);
      if (w === undefined) problems.push(area + ': "' + key + '" is in en but not in ' + lang);
      else if (isPlural(v) !== isPlural(w)) problems.push(area + ': "' + key + '" is plural in en or ' + lang + ' only');
      else if (holes(v) !== holes(w)) problems.push(area + ': "' + key + '" placeholders differ: en {' + holes(v) + '} ' + lang + ' {' + holes(w) + '}');
    }
  }
  for (const lang of LANGS) {
    if (maps[lang]) for (const key of maps[lang].keys()) if (!maps.en.has(key)) problems.push(area + ': "' + key + '" is in ' + lang + ' but not in en');
  }
}

if (problems.length) {
  for (const p of problems) console.error('x ' + p);
  console.error(problems.length + ' problem(s)');
  process.exit(1);
}
console.log('locales ok: ' + areas.size + ' area(s), ' + total + ' key(s) in ' + LANGS.join(', '));
