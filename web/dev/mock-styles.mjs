// Styles as the engine has them (crates/server/src/styles.rs), for mock-server.mjs. The ready ones are read from
// crates/stage/designs each time, so a change to a file is there after a reload; those of the user live in memory.
// Designs are taken as they come: only the engine knows what may stand in one.
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

// As in crates/stage/src/presets.rs.
const GROUPS = [
  ['simple', 'Simple', 'Простые', 'Прості'], ['cards', 'Cards', 'Карточки', 'Картки'], ['bubbles', 'Bubbles', 'Пузыри', 'Бульбашки'], ['glass', 'Glass', 'Стекло', 'Скло'],
  ['show', 'On air', 'Для эфира', 'Для ефіру'], ['season', 'Seasons and weather', 'Сезоны и погода', 'Сезони й погода'], ['cute', 'Cute', 'Милые', 'Милі'],
  ['fun', 'Fun', 'С фантазией', 'З фантазією'], ['first', 'Earlier', 'Прежние', 'Попередні'],
];
const COLORS = { accent: '#ffd23f', second: '#9146ff', base: '#000000', text: '#ffffff' };
const MOST = 50;
const isObject = v => !!v && typeof v === 'object' && !Array.isArray(v);
const isPaint = v => isObject(v) && (!!v.fade || !!v.any);
// A design with every setting it leaves as it is. A test of crates/server keeps the file as the engine has them.
const USUAL = JSON.parse(fs.readFileSync(new URL('usual-design.json', import.meta.url), 'utf8'));
// A rule for special messages that says nothing yet.
const RULE = Object.assign({}, USUAL.special[0], { name: '', card: {}, when: Object.assign({}, USUAL.special[0].when, { events: [] }) });

function merge(base, patch) {
  const out = Object.assign({}, base);
  for (const [k, v] of Object.entries(patch || {})) out[k] = isObject(v) && isObject(out[k]) && !isPaint(v) && !isPaint(out[k]) ? merge(out[k], v) : v;
  return out;
}

// texts(lang): { styleNew, styleName, styleLimit, styleBuiltin, styleUnknown, styleFile }
export function mockStyles(folder, texts) {
  const own = [];
  let used = 'classic';

  // Without colours of its own a preset is shown in its first theme.
  function inFirst(p) {
    if (p.design.colors || !(p.themes || []).length) return p;
    const [first, ...themes] = p.themes;
    return Object.assign({}, p, { first: first.name, themes, design: merge(merge(p.design, { colors: first.colors }), first.changes) });
  }
  function presets() {
    const place = p => GROUPS.findIndex(g => g[0] === p.group);
    return fs.readdirSync(folder).filter(f => f.endsWith('.json')).map(f => inFirst(JSON.parse(fs.readFileSync(path.join(folder, f), 'utf8'))))
      .sort((a, b) => place(a) - place(b) || (a.order ?? 1e6) - (b.order ?? 1e6) || (a.id < b.id ? -1 : 1));
  }
  // { id, name, from, design | look }, or nothing.
  function find(ref, lang) {
    const mine = own.find(s => s.id === ref);
    if (mine) return mine;
    const [id, theme] = String(ref || '').split('/');
    const p = presets().find(x => x.id === id);
    if (!p) return null;
    const t = (p.themes || []).find(x => x.id === theme);
    const design = t ? merge(merge(p.design, { colors: t.colors }), t.changes) : p.design;
    return { id: t ? id + '/' + t.id : id, name: p.name[lang] + (t ? ' · ' + t.name[lang] : ''), from: t ? id + '/' + t.id : id, design };
  }
  const findOrUsed = ref => find(ref, 'en') || find(used, 'en') || find(presets()[0].id, 'en');

  function listing(lang) {
    const all = presets();
    return {
      styles: own.map(s => Object.assign({}, s)),
      presets: all.map(p => ({ id: p.id, group: p.group, name: p.name[lang], about: p.about && p.about[lang], size: p.size,
        colors: merge(COLORS, p.design.colors), first: p.first && p.first[lang],
        themes: (p.themes || []).map(t => ({ id: t.id, name: t.name[lang], colors: t.colors })) })),
      groups: GROUPS.filter(g => all.some(p => p.group === g[0])).map(g => ({ id: g[0], name: g[{ en: 1, ru: 2, uk: 3 }[lang]] })),
      defaultStyle: used,
    };
  }

  function freeName(wanted, lang) {
    const taken = new Set([...own.map(s => s.name), ...presets().map(p => p.name[lang])]);
    if (!taken.has(wanted)) return wanted;
    const base = wanted.replace(/ \d+$/, '');
    for (let n = 2; ; n++) if (!taken.has(base + ' ' + n)) return base + ' ' + n;
  }
  function add(style) {
    if (own.length >= MOST) return null;
    own.push(Object.assign({}, style, { id: 'u_' + crypto.randomBytes(5).toString('hex') }));
    return own.at(-1).id;
  }

  // What POST /api/styles does. Answers { id } or { error }.
  function change(b, lang) {
    const L = texts(lang);
    const made = id => (id ? { id } : { error: L.styleLimit });
    const nameOf = v => [...String(v).replace(/[\u0000-\u001f]/g, ' ').trim()].slice(0, 40).join('');
    if (b.use !== undefined) {
      const s = find(b.use, lang);
      if (!s) return { error: L.styleUnknown };
      used = s.id;
      return { id: used };
    }
    if (b.copy !== undefined) {
      const s = find(b.copy, lang);
      return s ? made(add(Object.assign({}, s, { name: freeName(s.name, lang) }))) : { error: L.styleUnknown };
    }
    if (b.rename !== undefined) {
      const s = own.find(x => x.id === (b.rename || {}).id), name = nameOf((b.rename || {}).name || '');
      if (!s || !name) return { error: s ? L.styleName : L.styleUnknown };
      s.name = name;
      return { id: s.id };
    }
    if (b.delete !== undefined) {
      const at = own.findIndex(x => x.id === b.delete);
      if (at < 0) return { error: find(b.delete, lang) ? L.styleBuiltin : L.styleUnknown };
      const [gone] = own.splice(at, 1);
      if (used === gone.id) used = find(gone.from, lang) ? gone.from : 'classic';
      return { id: gone.id };
    }
    const file = isObject(b.import) ? b.import : null;
    const body = file || b;
    if (!isObject(body.design) && !isObject(body.look)) return { error: L.styleFile };
    const content = isObject(body.design) ? { design: body.design } : { look: body.look };
    const mine = !file && own.find(x => x.id === b.id);
    if (mine) {
      delete mine.look;
      Object.assign(mine, content, b.from ? { from: b.from } : null, b.name ? { name: nameOf(b.name) } : null);
      return { id: mine.id };
    }
    const from = find(b.from || (file ? file.from : b.id), lang);
    const name = nameOf(body.name || '') || (from && find(String(from.from || '').split('/')[0], lang) || { name: L.styleNew }).name;
    return made(add(Object.assign({ name: file || !body.name ? freeName(name, lang) : name, from: from ? from.from : undefined }, content)));
  }

  function filled(design) {
    const full = merge(USUAL, design);
    return Object.assign(full, { special: full.special.map(rule => merge(RULE, rule)) });
  }
  // What the chat of a source looks like, for the own chat.
  function onStream(source, lang) {
    const s = find(source && source.style, lang) || find(used, lang);
    return Object.assign({ chat: source ? source.id : '', style: s.id, name: s.name }, s.design ? { design: filled(s.design) } : { page: true });
  }

  return { listing, find, change, onStream, inUse: () => used, all: () => own,
    // What a chat with this style is told, without what all chats have in common.
    settings: ref => { const s = findOrUsed(ref); return s.design ? { design: s.design } : Object.assign({}, s.look); } };
}
