// A style as data: reading and changing its settings by their path, the changes a rule makes for
// some messages, undo. Nothing here knows about a page; web/dev/check-look.mjs tests it in Node.
//
// A design holds only what differs from the defaults, and those come with the list of all settings
// (GET /api/styles/schema). Nothing is changed in place: every change gives a new design that
// shares the untouched parts with the old one, so that undo is a list of designs.
//
// Paths: "card.name.face.size", "scene.layers.#logo.x" (the item with this id), "motion.idle.0.power".
// Scopes: '' is every message; '#donations' the messages of the rule with this id; 'spot' the message
// on screen; 'combo' the "×N" card. They matter for paths under "card", "motion" and "burst" only; a burst
// ("confetti when it arrives") exists in scopes alone.
(function (root) {
  'use strict';

  const isObject = v => v !== null && typeof v === 'object' && !Array.isArray(v);
  const copy = v => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));
  const steps = path => (path ? path.split('.') : []);

  function same(a, b) {
    if (a === b) return true;
    if (Array.isArray(a)) return Array.isArray(b) && a.length === b.length && a.every((v, i) => same(v, b[i]));
    if (!isObject(a) || !isObject(b)) return false;
    const keys = Object.keys(a);
    return keys.length === Object.keys(b).length && keys.every(k => k in b && same(a[k], b[k]));
  }

  // Where a step leads in a list: "#id" or a number. -1: nowhere.
  const place = (list, step) => (step[0] === '#' ? list.findIndex(v => v && v.id === step.slice(1)) : Number(step));

  function get(from, path) {
    let at = from;
    for (const step of steps(path)) {
      if (at === null || typeof at !== 'object') return undefined;
      at = at[Array.isArray(at) ? place(at, step) : step];
    }
    return at;
  }

  // `from` with this value at the path. Items of lists have to be there already.
  function set(from, path, value) {
    const [step, ...rest] = Array.isArray(path) ? path : steps(path);
    if (step === undefined) return value;
    if (Array.isArray(from)) {
      const i = place(from, step);
      if (!(i >= 0 && i < from.length)) return from;
      const list = from.slice();
      list[i] = set(from[i], rest, value);
      return list;
    }
    const base = isObject(from) ? from : {};
    return Object.assign({}, base, { [step]: set(base[step], rest, value) });
  }

  // `from` without this setting, and without the objects that held nothing else.
  function drop(from, path) {
    const [step, ...rest] = Array.isArray(path) ? path : steps(path);
    if (Array.isArray(from)) {
      const i = place(from, step);
      if (!(i >= 0 && i < from.length)) return from;
      const list = from.slice();
      if (rest.length) list[i] = drop(from[i], rest);
      else list.splice(i, 1);
      return list;
    }
    if (!isObject(from) || !(step in from)) return from;
    const out = Object.assign({}, from);
    const inner = rest.length ? drop(from[step], rest) : undefined;
    if (inner === undefined || (isObject(inner) && !Object.keys(inner).length)) delete out[step];
    else out[step] = inner;
    return out;
  }

  // `over` laid over `under`; lists are taken as a whole, and so are gradients and palettes.
  function merge(under, over) {
    if (!isObject(under) || !isObject(over) || over.fade || over.any) return over === undefined ? under : over;
    const out = Object.assign({}, under);
    for (const k of Object.keys(over)) out[k] = merge(under[k], over[k]);
    return out;
  }

  // Every setting of an object: what it says itself, else what its place says, else the default.
  function filled(fields, value, usual) {
    const out = {};
    const own = isObject(value) ? value : {};
    for (const key of Object.keys(fields)) {
      const f = fields[key];
      const d = usual && usual[key] !== undefined ? usual[key] : f.default;
      const v = own[key];
      if (f.kind === 'node') out[key] = filled(f.node, v, d);
      else if (f.kind === 'many') out[key] = (Array.isArray(v) ? v : d || []).map(item => filled(f.node, item));
      else if (f.kind === 'changes') out[key] = isObject(v) ? v : d || {};
      else out[key] = v === undefined ? copy(d) : v;
    }
    return out;
  }

  // Everything the editor asks about designs, for one list of settings.
  function create(fields) {
    // The description of a setting: kind, limits, unit, default.
    function field(path) {
      if (/^burst\b/.test(path)) return field('spot.' + path);
      let at = { kind: 'node', node: fields };
      for (const step of steps(path)) {
        if (at.kind === 'many') { at = { kind: 'node', node: at.node }; continue; }
        at = at.kind === 'node' ? at.node[step] : undefined;
        if (!at) return null;
      }
      return at;
    }

    // Where messages come from has another default when they fall: nothing falls upwards by itself.
    function full(design) {
      const all = filled(fields, design);
      if (get(all, 'flow.kind') === 'fall' && get(design, 'flow.from') === undefined) all.flow.from = 'top';
      return all;
    }

    // Where the changes of a scope are kept, or '' when the path is the same for everybody.
    function home(scope, path) {
      if (!scope || !/^(card|motion|burst)\b/.test(path)) return '';
      return scope[0] === '#' ? 'special.' + scope + '.' : scope + '.';
    }

    // What a scope begins with. The counter and the big message are not simply like all others: they come and go in
    // their own way, and the counter always gets a box it can be read in (still(), combo_card() in crates/stage/src/looks.rs).
    function under(all, scope) {
      const move = scope === 'spot' || scope === 'combo' ? field('motion.arrive') : null;
      if (!move) return all;
      const plain = Object.assign(filled(move.node, {}), { scale: 90 });
      const motion = Object.assign({}, all.motion, { arrive: Object.assign({}, plain, { ms: 340, ease: 'back' }), leave: Object.assign({}, plain, { ms: 240, ease: 'smooth' }) });
      return Object.assign({}, all, { motion }, scope === 'combo' ? { card: merge(all.card, counterCard(all.card)) } : {});
    }
    function counterCard(card) {
      const f = card.frame, b = card.bubble, form = b.on && !(f.on && f.alpha >= 45) ? b : f;
      const box = f.on && f.alpha >= 45
        ? { tail: 'none', fit: 'wide', padX: b.on ? Math.max(f.padX, b.padX) : f.padX, padY: b.on ? Math.max(f.padY, b.padY) : f.padY }
        : { on: true, fit: 'wide', tail: 'none', paint: 'base', alpha: 84, radius: form.on ? form.radius : Math.max(form.radius, 8), shape: form.shape,
          padX: Math.max(form.padX, 12), padY: Math.max(form.padY, 7), soft: 0, out: 0, moreLeft: 0, moreRight: 0 };
      return { plan: 'line', parts: [], frame: Object.assign(box, { stripe: 'none' }), bubble: { on: false }, maxLines: 2, reply: false, turn: 0, jitter: 0, lines: 'start' };
    }

    // What counts for a message of this scope.
    function read(design, scope, path) {
      const all = full(design);
      const at = home(scope, path);
      const own = at ? get(all, at + path) : undefined;
      if (/^burst\b/.test(path)) return own;
      const usual = get(under(all, scope), path);
      return own === undefined ? usual : isObject(own) ? merge(usual, own) : own;
    }

    // Whether the scope itself (or, for everybody, the design) says something about it.
    const says = (design, scope, path) => get(design, home(scope, path) + path) !== undefined;

    // A list that nobody has touched is not in the design: it has to be before one of its items changes.
    function opened(design, path) {
      let out = design;
      const all = steps(path);
      for (let i = 1; i < all.length; i++) {
        const before = all.slice(0, i).join('.');
        const f = field(before);
        if (!f) break;
        if (f.kind === 'many' && get(out, before) === undefined) out = set(out, before, copy(get(full(out), before)));
      }
      return out;
    }

    // `undefined` takes a setting back to what it would be without this scope or this design.
    function write(design, scope, path, value) {
      const at = home(scope, path) + path;
      const open = opened(design, at);
      if (value === undefined) return drop(open, at);
      const without = drop(open, at);
      const inherits = home(scope, path) && !/^burst\b/.test(path);
      const usual = inherits ? get(under(full(open), scope), path) : get(full(without), at);
      return same(value, usual) ? without : set(open, at, value);
    }

    // Several settings at once: { path: value }.
    const writeAll = (design, scope, values) =>
      Object.keys(values).reduce((d, path) => write(d, scope, path, values[path]), design);

    // Items of a list ("special", "scene.layers", "card.decor", "motion.idle").
    const items = (design, path) => get(full(design), path) || [];
    function add(design, path, item) {
      const f = field(path);
      const list = get(opened(design, path + '.0'), path) || [];
      return list.length >= (f ? f.max : 0) ? null : set(design, path, list.concat([item]));
    }
    const remove = (design, path, step) => drop(opened(design, path + '.' + step), path + '.' + step);
    function move(design, path, step, by) {
      const open = opened(design, path + '.' + step);
      const list = (get(open, path) || []).slice();
      const from = place(list, step);
      const to = Math.max(0, Math.min(list.length - 1, from + by));
      if (from < 0 || from === to) return design;
      list.splice(to, 0, list.splice(from, 1)[0]);
      return set(open, path, list);
    }
    // A name nobody has yet: "picture", "picture-2"…
    function freeId(design, path, wanted) {
      const taken = new Set(items(design, path).map(v => v.id));
      let id = wanted;
      for (let n = 2; taken.has(id); n++) id = wanted + '-' + n;
      return id;
    }

    // The box that counts as "the background" of this style, by its path; '' when it has none.
    function box(design, scope) {
      const seen = path => {
        const b = read(design, scope, path);
        return !!b && b.on && (b.alpha > 0 || b.border > 0 || b.frost > 0 || !!b.image);
      };
      return ['card.frame', 'card.bubble', 'card.text.cell', 'scene.panel'].find(seen) || '';
    }

    // Whether the style makes use of the whole picture, so that a part of it would show nothing or something else.
    // A column of messages looks the same in a part.
    function fillsPicture(design) {
      const { flow, scene } = full(design);
      return flow.kind !== 'column' || (scene.panel.on && scene.keep) || scene.emotes.alone || scene.layers.some(l => l.on);
    }

    return { field, full, read, says, write, writeAll, items, add, remove, move, freeId, box, fillsPicture };
  }

  // The size an arrangement of messages looks best in, for one that no ready style has.
  const BEST = { run: [1200, 64], row: [760, 96], lanes: [1280, 460], walk: [1400, 290], free: [900, 500], orbit: [840, 500], single: [820, 200] };
  const PLACED = Object.keys(BEST);
  const bestFor = (kind, from) => (kind === 'run' && (from === 'bottom' || from === 'top') ? [520, 700] : BEST[kind] || [460, 640]);

  // What a chat of the size `have` lacks for a style that looks best in the size `best`: 'strip', 'low', 'wide' or
  // 'tall' (what it should be), '' when it is fine. Whatever has a place of its own in the picture needs its proportions,
  // or room for more; messages that lie on one another only need some room.
  function lacks(kind, best, have) {
    const [wide, high] = [0, 1].map(i => have[i] / best[i]);
    if (wide >= 0.9 && high >= 0.9) return '';
    const other = PLACED.includes(kind) && Math.max(wide / high, high / wide) > 2;
    if (!other && wide >= 0.5 && high >= 0.4) return '';
    const shape = best[0] / best[1];
    return shape >= 7 ? 'strip' : shape >= 2.2 ? 'low' : shape >= 1.2 ? 'wide' : 'tall';
  }

  // The steps back and forth. Changes of the same setting shortly after one another are one step.
  // `first` may be the steps of another day, `where` the one of them that counts.
  function history(first, at, where) {
    const TOGETHER = 900;
    const LONGEST = 200;
    let list = Array.isArray(first) ? first : [first];
    let now = where || 0;
    let what = '';
    let when = at || 0;
    return {
      get now() { return list[now]; },
      // The last ones up to the one that counts, and what can be done again after it.
      last(most) { const from = Math.max(0, Math.min(now, list.length - most)); return { states: list.slice(from, from + most), now: now - from }; },
      get back() { return now > 0; },
      get forth() { return now < list.length - 1; },
      push(design, key, time) {
        const together = !!key && key === what && time - when < TOGETHER && now > 0 && now === list.length - 1;
        what = key || '';
        when = time;
        if (together) { list[now] = design; return; }
        list = list.slice(0, now + 1).concat([design]).slice(-LONGEST);
        now = list.length - 1;
      },
      // Moves by one step and gives the design that counts now.
      step(by) {
        now = Math.max(0, Math.min(list.length - 1, now + by));
        what = '';
        return list[now];
      },
    };
  }

  root.LookModel = { create, history, get, set, drop, merge, same, copy, bestFor, lacks };
})(typeof window === 'undefined' ? globalThis : window);
