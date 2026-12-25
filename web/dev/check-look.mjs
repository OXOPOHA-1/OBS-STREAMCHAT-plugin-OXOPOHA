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
  const OWN = ['colors', 'fonts', 'zoom', 'box', 'arrive', 'leave', 'idle', 'shown', 'has', 'eventPlace', 'go'];
  const visit = (list, where) => {
    for (const c of list || []) {
      const at = where + ' > ' + (c.path || c.kind);
      if (c.label) words.add(c.label);
      if (c.hint) words.add(c.hint);
      for (const o of c.options || []) words.add(o[1]);
      if (typeof c.zero === 'string') words.add(c.zero);
      if (c.kind === 'group') {
        for (const path of c.on ? [c.on.path].concat(c.on.along || []) : []) if (!real.field(path)) wrong.push(at + ': no setting ' + path);
        visit(c.items, where + ' > ' + c.label);
        continue;
      }
      if (OWN.includes(c.kind)) continue;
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
  P.FIRST.forEach((card, i) => visit(card, 'first page, card ' + (i + 1)));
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
  for (const id of P.IDLE) words.add('idle.' + id);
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
    assert.ok(first(jar)[0].includes('scene.emotes.size') && !first({})[0].length, 'the emotes come first');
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
