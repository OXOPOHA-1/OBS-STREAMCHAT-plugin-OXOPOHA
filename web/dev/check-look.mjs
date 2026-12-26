// Checks js/look/model.js and js/look/parts.js, no browser needed:
//   node web/dev/check-look.mjs [schema.json]
// With the engine's list of settings (GET /api/styles/schema, saved to a file) it also checks that every control of
// parts.js leads to a setting that is there, within its limits, and that all of them have a name in every language.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import '../js/look/model.js';
import '../js/look/parts.js';

const { create, history, get, set, drop, merge, same, bestFor, lacks } = globalThis.LookModel;
const num = (d, min = 0, max = 100) => ({ kind: 'number', min, max, step: 1, unit: 'px', default: d });
const face = { size: num(20), weight: num(600), paint: { kind: 'paint', default: 'text' } };
const box = { on: { kind: 'flag', default: true }, alpha: num(60), border: num(0), frost: num(0), image: { kind: 'words', default: '' } };
const card = {
  frame: { kind: 'node', node: box, default: { on: true, alpha: 60, border: 0, frost: 0, image: '' } },
  bubble: { kind: 'node', node: box, default: { on: false, alpha: 60, border: 0, frost: 0, image: '' } },
  name: { kind: 'node', node: { face: { kind: 'node', node: face, default: { size: 20, weight: 700, paint: 'user' } } },
    default: { face: { size: 20, weight: 700, paint: 'user' } } },
  text: { kind: 'node', node: { face: { kind: 'node', node: face, default: { size: 20, weight: 600, paint: 'text' } },
    cell: { kind: 'node', node: box, default: { on: false, alpha: 60, border: 0, frost: 0, image: '' } } }, default: {} },
};
const idle = { kind: { kind: 'pick', options: ['wave', 'float'], default: 'wave' }, power: num(40) };
const motion = { shift: num(220, 0, 3000), idle: { kind: 'many', max: 4, node: idle, default: [] } };
const burst = { kind: { kind: 'pick', options: ['none', 'stars'], default: 'none' }, count: num(40) };
const rule = { id: { kind: 'words', default: '' }, on: { kind: 'flag', default: true },
  when: { kind: 'node', node: { events: { kind: 'several', options: ['paid'], default: [] } }, default: { events: [] } },
  card: { kind: 'changes' }, motion: { kind: 'changes' }, burst: { kind: 'node', node: burst, default: {} } };
const usualRules = [{ id: 'events', on: true, when: { events: ['paid'] }, card: { frame: { alpha: 90 } }, motion: {} }];
const M = create({
  flow: { kind: 'node', node: { gap: num(4) }, default: { gap: 4 } },
  card: { kind: 'node', node: card, default: {} },
  motion: { kind: 'node', node: motion, default: { shift: 220, idle: [] } },
  special: { kind: 'many', max: 3, node: rule, default: usualRules },
  spot: { kind: 'node', node: { size: num(140, 50, 500), card: { kind: 'changes' }, motion: { kind: 'changes' }, burst: { kind: 'node', node: burst, default: {} } },
    default: { size: 140, card: {}, motion: {} } },
  scene: { kind: 'node', node: { panel: { kind: 'node', node: box, default: { on: false, alpha: 60, border: 0, frost: 0, image: '' } },
    layers: { kind: 'many', max: 2, node: { id: { kind: 'words', default: '' }, x: num(50) }, default: [] } }, default: {} },
});

const checks = {
  'paths lead into objects and lists'() {
    const o = { a: { b: 1 }, list: [{ id: 'one', x: 1 }, { id: 'two', x: 2 }] };
    assert.equal(get(o, 'a.b'), 1);
    assert.equal(get(o, 'list.#two.x'), 2);
    assert.equal(get(o, 'list.1.x'), 2);
    assert.equal(get(o, 'list.#three.x'), undefined);
    assert.equal(get(o, 'a.b.c.d'), undefined);
  },
  'a change leaves the old one as it was'() {
    const o = { a: { b: 1, c: 2 }, other: { d: 3 } };
    const p = set(o, 'a.b', 5);
    assert.deepEqual([o.a.b, p.a.b, p.a.c], [1, 5, 2]);
    assert.equal(p.other, o.other);
    assert.deepEqual(set({}, 'x.y', 1), { x: { y: 1 } });
    assert.equal(set([{ id: 'one' }], '#two.x', 1).length, 1);
  },
  'what is taken out leaves nothing empty behind'() {
    assert.deepEqual(drop({ a: { b: { c: 1 } }, d: 2 }, 'a.b.c'), { d: 2 });
    assert.deepEqual(drop({ a: { b: 1, c: 2 } }, 'a.b'), { a: { c: 2 } });
    assert.deepEqual(drop({ a: 1 }, 'b.c'), { a: 1 });
  },
  'lists are laid over as a whole'() {
    assert.deepEqual(merge({ a: [1, 2], b: { c: 1, d: 2 } }, { a: [3], b: { d: 4 } }), { a: [3], b: { c: 1, d: 4 } });
    assert.ok(same({ a: [1, { b: 2 }] }, { a: [1, { b: 2 }] }));
    assert.ok(!same({ a: 1 }, { a: 1, b: undefined }));
  },
  'defaults of a place count before those of its type'() {
    assert.equal(M.read({}, '', 'card.name.face.weight'), 700);
    assert.equal(M.read({}, '', 'card.text.face.weight'), 600);
    assert.equal(M.read({ card: { name: { face: { size: 40 } } } }, '', 'card.name.face.weight'), 700);
  },
  'only what differs is written'() {
    const d = M.write({}, '', 'card.name.face.size', 30);
    assert.deepEqual(d, { card: { name: { face: { size: 30 } } } });
    assert.deepEqual(M.write(d, '', 'card.name.face.size', 20), {});
    assert.deepEqual(M.write(d, '', 'card.name.face.size', undefined), {});
  },
  'a rule keeps its own changes'() {
    let d = M.write({}, '#events', 'card.name.face.size', 28);
    assert.equal(M.read(d, '#events', 'card.name.face.size'), 28);
    assert.equal(M.read(d, '', 'card.name.face.size'), 20);
    assert.equal(M.read(d, '#events', 'card.frame.alpha'), 90, 'the usual rules are still there');
    assert.ok(M.says(d, '#events', 'card.name.face.size') && !M.says(d, '', 'card.name.face.size'));
    d = M.write(d, '', 'card.name.face.size', 28);
    assert.equal(M.read(M.write(d, '#events', 'card.name.face.size', 28), '#events', 'card.name.face.size'), 28);
    assert.equal(get(M.write(d, '#events', 'card.name.face.size', 28), 'special.#events.card.name'), undefined, 'the same as everybody');
    assert.equal(M.read(d, '#nobody', 'card.name.face.size'), 28);
  },
  'settings that are not about messages know no scope'() {
    const d = M.write({}, '#events', 'flow.gap', 9);
    assert.deepEqual(d, { flow: { gap: 9 } });
    assert.equal(M.read(d, 'spot', 'flow.gap'), 9);
    assert.deepEqual(M.write({}, 'spot', 'card.frame.alpha', 10), { spot: { card: { frame: { alpha: 10 } } } });
  },
  'a burst belongs to a scope, everybody has none'() {
    assert.equal(M.read({}, '', 'burst.kind'), undefined);
    assert.equal(M.read({}, '#events', 'burst.kind'), 'none');
    const d = M.write({}, 'spot', 'burst.kind', 'stars');
    assert.deepEqual(d, { spot: { burst: { kind: 'stars' } } });
    assert.equal(M.read(d, 'spot', 'burst.kind'), 'stars');
    assert.deepEqual(M.write(d, 'spot', 'burst.kind', 'none'), {});
    assert.equal(M.field('burst.count').default, 40);
  },
  'items come, go and change places'() {
    let d = M.add({}, 'scene.layers', { id: 'logo', x: 10 });
    d = M.add(d, 'scene.layers', { id: M.freeId(d, 'scene.layers', 'logo') });
    assert.deepEqual(M.items(d, 'scene.layers').map(l => [l.id, l.x]), [['logo', 10], ['logo-2', 50]]);
    assert.equal(M.add(d, 'scene.layers', { id: 'third' }), null, 'no more than there may be');
    d = M.write(d, '', 'scene.layers.#logo-2.x', 70);
    assert.equal(M.read(d, '', 'scene.layers.#logo-2.x'), 70);
    d = M.move(d, 'scene.layers', '#logo-2', -1);
    assert.deepEqual(d.scene.layers.map(l => l.id), ['logo-2', 'logo']);
    assert.deepEqual(M.remove(d, 'scene.layers', '#logo').scene.layers, [{ id: 'logo-2', x: 70 }]);
    assert.equal(M.remove({}, 'special', '#events').special.length, 0, 'also one that was there from the beginning');
    const waves = M.write(M.add({}, 'motion.idle', { kind: 'float' }), '', 'motion.idle.0.power', 55);
    assert.deepEqual(waves.motion.idle, [{ kind: 'float', power: 55 }]);
  },
  'the background is whatever box can be seen'() {
    assert.equal(M.box({}, ''), 'card.frame');
    const off = { card: { frame: { on: false } } };
    assert.equal(M.box(off, ''), '');
    assert.equal(M.box(merge(off, { card: { text: { cell: { on: true } } } }), ''), 'card.text.cell');
    assert.equal(M.box(merge(off, { scene: { panel: { on: true } } }), ''), 'scene.panel');
  },
  'one drag is one step back'() {
    const h = history('a', 0);
    h.push('b', 'size', 1000);
    h.push('c', 'size', 1300);
    h.push('d', 'size', 1700);
    h.push('e', 'gap', 1800);
    assert.deepEqual([h.now, h.back, h.forth], ['e', true, false]);
    assert.deepEqual([h.step(-1), h.step(-1), h.step(-1), h.back], ['d', 'a', 'a', false]);
    assert.equal(h.step(1), 'd');
    h.push('f', 'size', 1900);
    assert.deepEqual([h.now, h.forth, h.step(-1)], ['f', false, 'd']);
  },
  'a chat in OBS is told what shape it lacks, and only when it matters'() {
    assert.deepEqual([bestFor('run', 'right'), bestFor('run', 'top'), bestFor('column')], [[1200, 64], [520, 700], [460, 640]]);
    // A usual tall chat for styles that are made for something else.
    const tall = [450, 700];
    assert.equal(lacks('run', bestFor('run', 'right'), tall), 'strip');
    assert.equal(lacks('lanes', bestFor('lanes'), tall), 'low');
    assert.equal(lacks('orbit', bestFor('orbit'), tall), 'wide');
    assert.equal(lacks('column', bestFor('column'), [1200, 60]), 'tall');
    assert.equal(lacks('column', bestFor('column'), tall), '');
    // What was fitted, and whatever has more room than needed, is fine.
    for (const kind of ['run', 'row', 'lanes', 'walk', 'free', 'orbit', 'single', 'fall', 'column']) {
      const [w, h] = bestFor(kind);
      assert.equal(lacks(kind, [w, h], [w, h]), '', kind);
      assert.equal(lacks(kind, [w, h], [w * 2, h * 2]), '', kind);
    }
  },
  'a setting is described by its path'() {
    assert.equal(M.field('card.name.face.size').max, 100);
    assert.equal(M.field('scene.layers.#logo.x').default, 50);
    assert.equal(M.field('scene.layers').max, 2);
    assert.equal(M.field('card.nothing.here'), null);
  },
};

// ---------- the controls against the real list of settings ----------
const file = process.argv[2];
if (file) {
  const P = globalThis.LookParts;
  const real = create(JSON.parse(readFileSync(file, 'utf8')));
  const wrong = [];
  const words = new Set(['shape.strip', 'shape.low', 'shape.wide', 'shape.tall', 'shape.fit', 'shape.fitted',
    'pace', 'pace.off', 'pace.calm', 'pace.busy', 'pace.flood', 'pace.held', 'heads.add', 'heads.remove']);
  // Settings that are drawn by a control of their own, without a path.
  const OWN = ['colors', 'fonts', 'zoom', 'box', 'arrive', 'leave', 'pace', 'idle', 'shown', 'has', 'eventPlace', 'go', 'heading'];
  // Whether a value may stand at a path; undefined: as the style has it.
  const fits = (path, v, at) => {
    const f = real.field(path);
    if (!f) wrong.push(at + ': no setting ' + path);
    else if (v !== undefined && f.kind === 'number' && (typeof v !== 'number' || v < f.min || v > f.max)) wrong.push(at + ': ' + path + ' cannot be ' + v);
    else if (v !== undefined && f.kind === 'pick' && !f.options.includes(v)) wrong.push(at + ': ' + path + ' cannot be ' + v);
    else if (v !== undefined && f.kind === 'flag' && typeof v !== 'boolean') wrong.push(at + ': ' + path + ' is a flag');
  };
  const visit = (list, where) => {
    for (const c of list || []) {
      const at = where + ' > ' + (c.path || c.kind);
      if (c.label) words.add(c.label);
      if (c.hint) words.add(c.hint);
      if (c.tell) words.add(c.tell);
      if (c.tile && c.kind === 'group') words.add(c.tile);
      for (const o of c.options || []) words.add(o[1]);
      if (typeof c.zero === 'string') words.add(c.zero);
      if (c.kind === 'group') {
        const on = c.on || {};
        for (const path of c.on ? (on.any || [on.path]).concat(on.along || []) : []) if (!path || !real.field(path)) wrong.push(at + ': no setting ' + path);
        if (on.path) { fits(on.path, on.off, at); if (on.on !== null) fits(on.path, on.on, at); }
        for (const [path, v] of Object.entries(on.start || {})) fits(path, v, at);
        if (c.value && !real.field(c.value)) wrong.push(at + ': no setting ' + c.value);
        // What is turned on by one press begins with something to be seen.
        const first = (c.items || []).find(i => i.kind === 'ready' || i.kind === 'mix');
        if (on.any && !first) wrong.push(at + ': nothing to begin with');
        visit(c.items, where + ' > ' + c.label);
        continue;
      }
      if (OWN.includes(c.kind)) continue;
      if (c.kind === 'ready' || c.kind === 'mix') {
        if (c.list.length < 1) wrong.push(at + ': empty');
        for (const [id, values] of c.list) {
          words.add('ready.' + c.say + '.' + id);
          for (const [path, v] of Object.entries(values)) fits(path, v, at + ' ' + id);
        }
        continue;
      }
      if (c.kind === 'more') { if (!P.find(c.part)) wrong.push(at + ': no part ' + c.part); continue; }
      if (c.kind === 'pad') for (const path of [c.down, c.turn]) if (!real.field(path)) wrong.push(at + ': no setting ' + path);
      const f = real.field(c.path);
      if (!f) { wrong.push(at + ': there is no such setting'); continue; }
      if (c.kind === 'slider') {
        if (f.kind !== 'number' && f.kind !== 'var') wrong.push(at + ': is a ' + f.kind);
        else if (f.kind === 'number' && (c.soft[0] < f.min || c.soft[1] > f.max)) wrong.push(at + ': ' + c.soft + ' is outside of ' + f.min + '..' + f.max);
      }
      if (c.kind === 'switch' && f.kind !== 'flag') wrong.push(at + ': is a ' + f.kind);
      if (c.kind === 'paint' && f.kind !== 'paint' && f.kind !== 'color') wrong.push(at + ': is a ' + f.kind);
      if ((c.kind === 'wordList' || c.kind === 'pictures') && f.kind !== 'wordList') wrong.push(at + ': is a ' + f.kind);
      if (c.kind === 'several' && f.kind !== 'several') wrong.push(at + ': is a ' + f.kind);
      if (c.kind === 'pick' || c.kind === 'several') {
        const missing = c.options.map(o => o[0]).filter(o => !(f.options || []).includes(o));
        if (missing.length) wrong.push(at + ': unknown ' + missing.join(', '));
        // A value that no button stands for has to say which one it is like.
        const strange = Object.entries(c.same || {}).filter(([from, to]) => !f.options.includes(from) || !c.options.some(o => o[0] === to));
        if (strange.length) wrong.push(at + ': strange ' + strange.join(', '));
      }
    }
  };
  P.FIRST.forEach((card, i) => { if (card.heading) words.add(card.heading); visit(card, 'first page, card ' + (i + 1)); });
  visit(P.ARRIVING, 'arriving');
  visit(P.STAYING, 'staying');
  visit(P.GOING, 'going');
  for (const part of P.list) { words.add('part.' + part.id); visit(part.main, part.id); visit(part.more, part.id); }
  for (const kind of ['text', 'image', 'frame']) {
    visit(P.layerControls('scene.layers.0', kind), 'layer ' + kind);
    visit(P.layerMore('scene.layers.0', kind), 'layer ' + kind);
  }
  visit(P.decorControls('card.decor.0'), 'decor');
  visit(P.ruleWhen('special.0'), 'rule');
  visit(P.ruleLook(''), 'rule');
  for (const [id] of P.ARRIVE) words.add('arrive.' + id);
  for (const [id] of P.LEAVE) words.add('leave.' + id);
  for (const [id] of P.IDLE) words.add('idle.' + id);
  for (const id of P.EVENTS) words.add('events.' + id);
  for (const id of P.ROLES) words.add('roles.' + id);
  for (const r of P.RULES) words.add('rule.' + r.id);
  for (const id of P.SHOWN) words.add('shown.' + id);
  const ready = { ARRIVE: 'arrive', LEAVE: 'leave' };
  for (const [list, at] of Object.entries(ready)) {
    for (const [id, values] of P[list]) {
      for (const k of Object.keys(values)) if (!real.field('motion.' + at + '.' + k)) wrong.push(list + ' ' + id + ': no ' + k);
    }
  }
  // Nothing a ready style is made of may be out of reach: whatever is seen in one can be had in any other.
  checks['whatever a ready style has can be set by hand'] = () => {
    const plain = path => path.replace(/^special\.#\.(?=card|motion|burst)/, '').replace(/^(spot|combo)\.(?=card|motion|burst)/, '');
    const any = path => plain(path.replace(/\.\d+(?=\.|$)/g, '.#'));
    const there = new Set(), choices = new Map();
    const choice = (path, list) => choices.set(path, (choices.get(path) || new Set()).union(new Set(list)));
    const walk = list => {
      for (const c of list || []) {
        if (c.kind === 'group') {
          for (const path of c.on ? (c.on.any || [c.on.path]).concat(c.on.along || []) : []) there.add(any(path));
          if (c.on && c.on.path) choice(any(c.on.path), [c.on.off]);
          walk(c.items);
        } else if (c.kind !== 'ready' && c.kind !== 'mix') {
          for (const path of [c.path, c.down, c.turn]) if (path) there.add(any(path));
          if (c.kind === 'pick' || c.kind === 'several') choice(any(c.path), c.options.map(o => o[0]).concat(Object.keys(c.same || {})));
        }
      }
    };
    for (const card of P.FIRST) walk(card);
    for (const list of [P.ARRIVING, P.STAYING, P.GOING, P.EFFECTS, P.ruleWhen('special.0'), P.ruleLook(''), P.decorControls('card.decor.0')]) walk(list);
    for (const part of P.list) { walk(part.main); walk(part.more); }
    for (const kind of ['text', 'image', 'frame']) { walk(P.layerControls('scene.layers.0', kind)); walk(P.layerMore('scene.layers.0', kind)); }
    choice('motion.idle.#.kind', P.IDLE.map(([id]) => id));
    choice('scene.air.kind', P.AIR.map(([id]) => id));
    // These have controls that are drawn on their own, or are not for people.
    const known = /^(v|colors\..*|card\.(parts|titleAt)|.*\.tag\.fit|motion\.idle\.#\.kind|(scene\.layers|card\.decor|special)\.#\.(id|on|name|kind))$/;
    const missing = new Set();
    const look = (v, path, style) => {
      const f = path && real.field(plain(path).replace(/#/g, '0'));
      if (Array.isArray(v) && v.length && v.every(x => x && typeof x === 'object')) { v.forEach(x => look(x, path + '.#', style)); return; }
      if (v && typeof v === 'object' && !Array.isArray(v) && !(f && f.kind === 'paint')) { for (const k of Object.keys(v)) look(v[k], path ? path + '.' + k : k, style); return; }
      const at = plain(path);
      if (!known.test(at) && !there.has(at)) missing.add(at + ' (' + style + ')');
      const list = choices.get(at);
      if (list && typeof v === 'string' && !list.has(v)) missing.add(at + ' = ' + v + ' (' + style + ')');
    };
    const designs = new URL('../../crates/stage/designs/', import.meta.url);
    for (const name of readdirSync(designs).filter(n => n.endsWith('.json'))) {
      const style = JSON.parse(readFileSync(new URL(name, designs), 'utf8'));
      look(style.design, '', style.id);
    }
    assert.deepEqual([...missing], []);
  };
  // The settings that are offered for a design, by path.
  const offered = (list, design, scope = '') => {
    const read = path => real.read(design, scope, path);
    return list.filter(c => !c.when || c.when(read, scope)).map(c => c.path || c.kind);
  };
  const flow = P.find('flow').main;
  const KINDS = real.field('flow.kind').options;
  // Which arrangement does something with a setting (crates/stage/src/flow).
  const USES = {
    'flow.from': ['column', 'row', 'run', 'lanes', 'fall', 'orbit', 'walk'], 'flow.align': ['column', 'row', 'run'], 'flow.at': ['single'],
    'flow.gap': ['column', 'row', 'run', 'lanes', 'free', 'orbit', 'walk'], 'flow.max': ['column', 'row', 'lanes', 'free', 'fall', 'orbit', 'walk'],
    'flow.life': ['column', 'row', 'single', 'free', 'fall', 'orbit', 'walk'], 'flow.speed': ['run', 'lanes', 'orbit', 'walk'],
    'flow.spread': ['free', 'lanes', 'fall'], 'flow.bounce': ['fall'], 'flow.clear': ['free'], 'flow.whole': ['column', 'row'],
  };
  checks['only what does something is offered, and once'] = () => {
    for (const kind of KINDS) {
      for (const from of real.field('flow.from').options) {
        const paths = offered(flow, { flow: { kind, from } });
        for (const [path, kinds] of Object.entries(USES)) {
          assert.equal(paths.filter(p => p === path).length, kinds.includes(kind) ? 1 : 0, kind + ' from ' + from + ': ' + path);
        }
      }
    }
  };
  checks['every side a message can come from has its button'] = () => {
    for (const c of flow.filter(c => c.path === 'flow.from')) {
      for (const from of real.field('flow.from').options) assert.ok(c.options.some(o => o[0] === from) || (c.same || {})[from], c.label + ' ' + from);
    }
  };
  checks['messages fall from above unless told otherwise'] = () => {
    assert.equal(real.read({ flow: { kind: 'fall' } }, '', 'flow.from'), 'top');
    assert.equal(real.read({}, '', 'flow.from'), 'bottom');
    // The fountain is the usual side of everything else: it has to be written all the same.
    const fountain = real.write({ flow: { kind: 'fall' } }, '', 'flow.from', 'bottom');
    assert.deepEqual(fountain, { flow: { kind: 'fall', from: 'bottom' } });
    assert.equal(real.read(fountain, '', 'flow.from'), 'bottom');
    const { with: along } = flow.find(c => c.path === 'flow.kind');
    assert.deepEqual(along('fall', path => real.read({ flow: { kind: 'column', from: 'bottom' } }, '', path)), { 'flow.from': undefined });
  };
  checks['without messages nothing about messages is offered'] = () => {
    const jar = { scene: { emotes: { kind: 'pile', alone: true } } };
    const first = design => P.FIRST.map(card => offered(card, design));
    assert.ok(P.WHOLE.map(card => offered(card, jar))[0].includes('scene.emotes.size') && !P.WHOLE.map(card => offered(card, {}))[0].length, 'the emotes come first');
    assert.ok(!first(jar).flat().some(path => /^(flow\.|fonts|box|shown|arrive)/.test(path)), first(jar).flat().join());
    assert.ok(P.messages(path => real.read({}, '', path)) && !P.messages(path => real.read(jar, '', path)));
  };
  checks['styles that live in the whole picture are shown whole'] = () => {
    for (const kind of KINDS) assert.equal(real.fillsPicture({ flow: { kind } }), kind !== 'column', kind);
    assert.ok(real.fillsPicture({ scene: { layers: [{ id: 'one' }] } }));
    assert.ok(!real.fillsPicture({ scene: { panel: { on: true }, keep: false } }) && real.fillsPicture({ scene: { panel: { on: true }, keep: true } }));
    assert.ok(real.fillsPicture({ scene: { emotes: { kind: 'pile', alone: true } } }));
  };
  checks['emotes have a size in words and one alone'] = () => {
    assert.deepEqual(offered(P.find('emote').main, {}).slice(0, 2), ['card.emote.size', 'card.emote.alone']);
    assert.equal(P.soft('card.emote.alone').length, 2);
  };
  checks['the list has the boxes a style has'] = () => {
    const boxes = design => P.details(path => real.read(design, '', path), path => real.says(design, '', path)).filter(id => ['frame', 'bubble', 'head'].includes(id));
    assert.deepEqual(boxes({}), ['frame']);
    assert.deepEqual(boxes({ card: { frame: { on: false } } }), ['frame'], 'a style without any box can get one');
    assert.deepEqual(boxes({ card: { frame: { on: false }, bubble: { on: true } } }), ['bubble']);
    assert.deepEqual(boxes({ card: { bubble: { on: true }, head: { on: true } } }), ['frame', 'bubble', 'head']);
    assert.deepEqual(boxes({ card: { frame: { on: false }, bubble: { on: false } } }), ['frame', 'bubble'], 'one that was switched off can be switched on again');
  };
  checks['what the whole chat can do is on the first page, each once'] = () => {
    const paths = P.EFFECTS.flatMap(c => (c.kind === 'group' ? c.on.any || [c.on.path] : [c.path + (c.what || '')]));
    assert.equal(new Set(paths).size, paths.length);
    for (const at of ['scene.air.kind', 'scene.emotes.kind', 'scene.lens.curve', 'scene.lens.wave', 'scene.lens.tiltY', 'scene.panel.on', 'scene.fadeTop',
      'card.decordecor', 'scene.layersimage', 'scene.layerstext', 'scene.layersframe']) assert.ok(paths.includes(at), at);
    assert.ok(P.FIRST.includes(P.FIRST.find(card => P.EFFECTS.every(e => card.includes(e)))));
  };
  checks['heads of one\'s own are a list of pictures'] = () => {
    const heads = P.find('avatar').main.concat(P.find('avatar').more).find(c => c.path === 'card.avatar.pictures');
    assert.equal(heads && heads.kind, 'pictures');
    assert.equal(real.field('card.avatar.pictures').max, 300);
    assert.deepEqual(real.read({}, '', 'card.avatar.pictures'), []);
  };
  checks['every control leads to a setting'] = () => assert.deepEqual(wrong, []);
  const locales = join(dirname(fileURLToPath(import.meta.url)), '..', 'locale');
  for (const lang of readdirSync(locales)) {
    checks['every control has a name: ' + lang] = () => {
      const texts = JSON.parse(readFileSync(join(locales, lang, 'look.json'), 'utf8'));
      assert.deepEqual([...words].filter(w => !(('look.' + w) in texts)), []);
    };
  }
}

let failed = 0;
for (const [name, check] of Object.entries(checks)) {
  try { check(); console.log('ok      ' + name); } catch (e) { failed++; console.log('FAILED  ' + name + '\n' + e.message); }
}
console.log(failed ? failed + ' failed' : Object.keys(checks).length + ' passed');
process.exit(failed ? 1 : 0);
