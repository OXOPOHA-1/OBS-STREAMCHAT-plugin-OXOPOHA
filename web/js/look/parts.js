// The parts of a chat a person can click on, and which settings of each are worth showing: a few at
// once, the rest behind switches ("Shadow", "Outline"…) that open when they are turned on.
// Only data: names of settings (paths as in model.js), kinds of controls and keys of texts
// (locale/*/look.json). controls.js draws them.
//
// A control: { kind, path, label, … }; at the bottom of this file they are put together for rules and layers.
//   slider  soft: [from, to] (the convenient range; typing goes as far as the setting allows),
//           zero: text for 0
//   switch  ·  font  ·  weight  ·  paint  ·  words  ·  wordList  ·  several  ·  picture  ·  corners  ·  place
//   pick    options: [[value, key of its name, icon?]…], tiles: large ones with pictures
//           same: { value: another } = values that mean the same as another one here;
//           with(value, read): what else changes when this one is chosen
//   pictures  a list of pictures, each of them small, with a cross to remove it
//   ready   list: [[id, { path: value }]…]: a few results to click through, drawn as small pictures; say: whose names
//           they have (ready.<say>.<id>) at: where its settings are, as: what they are pictures of ('face', 'box', 'lens', 'tilt', 'fade', 'combo', 'spot', 'sign')
//           undefined = as the messages have it that nothing special is said about; first: how the style began stands
//           before them; inks: for some messages only, the letters get a colour that can be read on each
//   pad     a plate that is tilted by pulling it: path for sideways, down for up and down, turn
//   group   a tile with a picture of the effect (glyph); its items open below it.
//           on: { path, off, on, along } = it can be off: the value that means "off" and the one it gets when it is
//           turned on, and other settings that go back when it is turned off; { any: […], off } = off when all of these
//           are; start: { path: value } it begins with instead, so that it can be seen. Without `on` it only opens.
//           value: path of what stands on the tile; tell: a line that says what it does; fold: a row instead of a tile
//   own     a tile for pictures, words and frames of the streamer's own (what: image, text, frame, decor)
//   heading  only a few words above what follows
//   shown   what stands next to the name, as switches
//   go      a tile that leads to another part
// tell (any control): a line below its name. when(read, scope): whether the control means anything right now.
(function (root) {
  'use strict';

  const slider = (path, label, from, to, more) => Object.assign({ kind: 'slider', path, label, soft: [from, to] }, more);
  const toggle = (path, label, more) => Object.assign({ kind: 'switch', path, label }, more);
  const pick = (path, label, options, more) => Object.assign({ kind: 'pick', path, label, options }, more);
  const paint = (path, label) => ({ kind: 'paint', path, label: label || 'color' });
  const group = (label, on, items, more) => Object.assign({ kind: 'group', label, on, items }, more);
  const heading = label => ({ kind: 'heading', label });
  const ready = (say, as, at, list, more) => Object.assign({ kind: 'ready', say, as, at, list: list.map(([id, values]) =>
    [id, Object.fromEntries(Object.entries(values).map(([k, v]) => [at && k[0] !== '/' ? at + '.' + k : k.replace('/', ''), v]))]) }, more);
  // Switches: any of them can be on together, each has settings of its own. The first page of a tilt is a choice, that of an
  // old TV is not.
  const mix = (...args) => Object.assign(ready(...args), { kind: 'mix' });
  // Each of them says something about everything that one of the others changes: only one of them is the chosen one, and
  // nothing of the last one is left.
  const alike = list => {
    const all = Array.from(new Set(list.flatMap(([, values]) => Object.keys(values))));
    return list.map(([id, values]) => [id, Object.fromEntries(all.map(k => [k, values[k]]))]);
  };
  const go = part => ({ kind: 'go', part, when: (read, scope) => !OF_MESSAGES.includes(part) || MESSAGES(read, scope) });

  // ---------------------------------------------------------------- what counts for which arrangement
  // Emotes may move through the picture without any messages: then nothing that is about messages does anything.
  const EMOTES_ONLY = read => read('scene.emotes.kind') !== 'none' && read('scene.emotes.alone');
  // The big message and the counter stand where they are told to, whatever the others do.
  const apart = scope => scope === 'spot' || scope === 'combo';
  const MESSAGES = (read, scope) => apart(scope) || !EMOTES_ONLY(read);
  const flows = (...kinds) => read => MESSAGES(read) && kinds.includes(read('flow.kind'));
  const but = (...kinds) => read => MESSAGES(read) && !kinds.includes(read('flow.kind'));
  // Messages that fly in from outside of the picture are not seen while they appear, and nobody sees them leave when they
  // fly out again.
  const ARRIVES = (read, scope) => apart(scope) || but('run', 'lanes', 'fall')(read);
  const BOXED = read => read('card.frame.on');
  const LEAVES = (read, scope) => apart(scope) || but('run', 'lanes')(read);
  const GAP = but('single', 'fall');
  const LIFE = but('run', 'lanes');
  const MAX = but('single', 'run');
  const goesUp = read => ['bottom', 'top'].includes(read('flow.from'));
  const MIRROR = read => MESSAGES(read) && (!['run', 'lanes', 'orbit'].includes(read('flow.kind')) || goesUp(read));

  // ---------------------------------------------------------------- letters
  // Shadows to begin with: of letters, and of a box.
  const one = (alpha, blur, x, y, spread) => ({ alpha, blur, x, y, spread: spread || 0, paint: '#000000' });
  const SHADOWS = {
    shadow: [[['soft', one(75, 6, 0, 2)], ['hard', one(100, 0, 2, 2)], ['deep', one(80, 3, 0, 6)], ['around', one(90, 10, 0, 0, 3)]],
      [['soft', one(50, 14, 0, 5)], ['hard', one(70, 0, 5, 5)], ['deep', one(65, 24, 0, 12)], ['around', one(75, 18, 0, 0, 2)]]],
    haze: [[['around', one(70, 12, 0, 0, 2)], ['deep', one(70, 6, 0, 8)], ['hard', one(80, 0, 4, 4)]],
      [['around', one(70, 12, 0, 0, 2)], ['deep', one(70, 6, 0, 8)], ['hard', one(80, 0, 4, 4)]]],
    inner: [[['soft', one(55, 12, 0, 0, 2)]],
      [['soft', one(55, 14, 0, 0, 2)], ['top', one(65, 8, 0, 6)], ['bottom', one(65, 8, 0, -6)], ['hard', one(60, 0, 0, -4)]]],
  };
  const inside = (name, values) => Object.fromEntries(Object.entries(values).map(([k, v]) => [name + '.' + k, v]));
  const faceMain = at => [
    slider(at + '.size', 'size', 10, 64),
    { kind: 'weight', path: at + '.weight', label: 'weight' },
    paint(at + '.paint'),
    { kind: 'font', path: at + '.font', label: 'font' },
  ];
  // `box`: of a message; else of letters.
  const shadow = (at, label, box) => group(label, { path: at + '.alpha', off: 0, on: 50, start: inside(at, SHADOWS[label][box ? 1 : 0][0][1]) }, [
    ready('shadow', box ? 'box' : 'face', at.replace(/\.\w+$/, ''), SHADOWS[label][box ? 1 : 0].map(([id, v]) => [id, inside(at.split('.').pop(), v)])),
    slider(at + '.alpha', 'strength', 0, 100),
    slider(at + '.blur', 'blur', 0, 40),
    slider(at + '.y', 'down', -20, 20),
    slider(at + '.x', 'aside', -20, 20),
    slider(at + '.spread', 'spread', 0, 12),
    paint(at + '.paint'),
  ], { glyph: label + (box ? '.box' : ''), tile: box ? label + '.box' : label });
  const glow = (at, box) => group('glow', { path: at + '.size', off: 0, on: 14 }, [
    ready('glow', box ? 'box' : 'face', at.replace(/\.\w+$/, ''), [
      ['tight', { 'glow.size': 6, 'glow.power': 140, 'glow.paint': 'user' }],
      ['wide', { 'glow.size': 24, 'glow.power': 130, 'glow.paint': 'user' }],
      ['accent', { 'glow.size': 14, 'glow.power': 150, 'glow.paint': 'accent' }],
      ['second', { 'glow.size': 14, 'glow.power': 150, 'glow.paint': 'second' }]]),
    slider(at + '.size', 'size', 1, 50),
    slider(at + '.power', 'strength', 0, 200),
    paint(at + '.paint'),
  ], { glyph: box ? 'glow.box' : 'glow' });
  const faceMore = at => [
    group('outline', { path: at + '.outline', off: 0, on: 2 }, [
      ready('outline', 'face', at, [['thin', { outline: 1, outlinePaint: '#000000' }], ['usual', { outline: 2.5, outlinePaint: '#000000' }], ['thick', { outline: 5, outlinePaint: '#000000' }],
        ['accent', { outline: 2.5, outlinePaint: 'accent' }], ['second', { outline: 2.5, outlinePaint: 'second' }], ['white', { outline: 2.5, outlinePaint: '#ffffff' }]]),
      slider(at + '.outline', 'thickness', 0.5, 10),
      paint(at + '.outlinePaint'),
    ]),
    shadow(at + '.shadow', 'shadow'),
    shadow(at + '.haze', 'haze'),
    glow(at + '.glow'),
    group('letters', null, [
      slider(at + '.alpha', 'opacity', 0, 100),
      slider(at + '.spacing', 'spacing', -2, 12),
      slider(at + '.line', 'line', 90, 200),
      slider(at + '.width', 'width', 75, 125),
      slider(at + '.bend', 'bend', -60, 60),
      toggle(at + '.upper', 'upper'),
      toggle(at + '.italic', 'italic'),
    ]),
  ];
  const aroundMore = at => group('around', null, [
    { kind: 'words', path: at + '.before', label: 'before', max: 12 },
    { kind: 'words', path: at + '.after', label: 'after', max: 12 },
  ]);
  const placeMore = at => group('place', null, [
    slider(at + '.x', 'aside', -80, 80),
    slider(at + '.y', 'down', -80, 80),
    slider(at + '.turn', 'turn', -30, 30),
  ]);

  // ---------------------------------------------------------------- boxes
  const FIT = [['hug', 'fit.hug'], ['wide', 'fit.wide']];
  // Boxes to begin with.
  const BOXES = [
    ['dark', { on: true, paint: 'base', alpha: 62, radius: 8, frost: 0, border: 0 }],
    ['solid', { on: true, paint: 'base', alpha: 100, radius: 12, frost: 0, border: 0 }],
    ['glass', { on: true, paint: '#ffffff', alpha: 18, radius: 14, frost: 18, border: 1, borderPaint: '#ffffff', borderAlpha: 35, edge: 'plain' }],
    ['frame', { on: true, paint: 'base', alpha: 45, radius: 10, frost: 0, border: 2, borderPaint: 'accent', borderAlpha: 100, edge: 'plain' }],
    ['colour', { on: true, paint: 'second', alpha: 92, radius: 14, frost: 0, border: 0 }],
    ['none', { on: false }],
  ];
  const boxMain = (at, more) => [
    ready('box', 'box', at, BOXES, { first: true, inks: at === 'card.frame' }),
    toggle(at + '.on', 'visible'),
    paint(at + '.paint'),
    slider(at + '.alpha', 'density', 0, 100),
    slider(at + '.radius', 'radius', 0, 40),
    slider(at + '.frost', 'frost', 0, 40, { zero: 'none' }),
  ].concat(more || [pick(at + '.fit', 'fit', FIT, { tell: 'fit.tell' })]);
  const boxMore = at => [
    group('border', { path: at + '.border', off: 0, on: 2 }, [
      ready('border', 'box', at, [['thin', { border: 1, borderPaint: 'text', borderAlpha: 45, edge: 'plain' }], ['accent', { border: 2.5, borderPaint: 'accent', borderAlpha: 100, edge: 'plain' }],
        ['user', { border: 2.5, borderPaint: 'user', borderAlpha: 100, edge: 'plain' }], ['double', { border: 5, borderPaint: 'accent', borderAlpha: 100, edge: 'double' }],
        ['bevel', { border: 4, borderPaint: 'second', borderAlpha: 100, edge: 'bevel' }]]),
      slider(at + '.border', 'thickness', 0.5, 10),
      paint(at + '.borderPaint'),
      slider(at + '.borderAlpha', 'opacity', 0, 100),
      pick(at + '.edge', 'edge', [['plain', 'edge.plain'], ['double', 'edge.double'], ['bevel', 'edge.bevel']]),
    ]),
    shadow(at + '.shadow', 'shadow', true),
    shadow(at + '.inner', 'inner', true),
    glow(at + '.glow', true),
    group('stripe', { path: at + '.stripe', off: 'none', on: 'left' }, [
      ready('stripe', 'box', at, [['left', { stripe: 'left', stripeWidth: 4, stripeInset: false }], ['short', { stripe: 'left', stripeWidth: 5, stripeInset: true }],
        ['top', { stripe: 'top', stripeWidth: 3, stripeInset: false }], ['bottom', { stripe: 'bottom', stripeWidth: 3, stripeInset: false }], ['both', { stripe: 'both', stripeWidth: 4, stripeInset: false }]]),
      pick(at + '.stripe', 'side', [['left', 'side.left'], ['right', 'side.right'], ['top', 'side.top'], ['bottom', 'side.bottom'], ['both', 'side.both']]),
      slider(at + '.stripeWidth', 'thickness', 1, 16),
      paint(at + '.stripePaint'),
      toggle(at + '.stripeInset', 'stripeInset'),
    ]),
    group('tail', { path: at + '.tail', off: 'none', on: 'left' }, [
      ready('tail', 'box', at, [['left', { tail: 'left', tailSize: 12 }], ['bottomLeft', { tail: 'bottomLeft', tailSize: 14 }], ['bottomRight', { tail: 'bottomRight', tailSize: 14 }], ['topLeft', { tail: 'topLeft', tailSize: 14 }]]),
      pick(at + '.tail', 'side', [['left', 'side.left'], ['right', 'side.right'], ['topLeft', 'side.topLeft'], ['top', 'side.top'],
        ['topRight', 'side.topRight'], ['bottomLeft', 'side.bottomLeft'], ['bottom', 'side.bottom'], ['bottomRight', 'side.bottomRight']]),
      slider(at + '.tailSize', 'size', 6, 40),
    ]),
    group('picture', { path: at + '.image', off: '', on: null }, [
      { kind: 'picture', path: at + '.image', label: 'picture' },
      pick(at + '.imageFit', 'pictureFit', [['cover', 'pictureFit.cover'], ['stretch', 'pictureFit.stretch'], ['tile', 'pictureFit.tile'], ['frame', 'pictureFit.frame']]),
      slider(at + '.imageAlpha', 'opacity', 0, 100),
      slider(at + '.imageEdge', 'pictureEdge', 1, 80, { when: read => read(at + '.imageFit') === 'frame' }),
    ]),
    group('wash', { path: at + '.washAlpha', off: 0, on: 60 }, [
      ready('wash', 'box', at, [['accent', { wash: { fade: ['accent', 'accent/0'], angle: 0 }, washAlpha: 70 }], ['second', { wash: { fade: ['second', 'second/0'], angle: 0 }, washAlpha: 80 }],
        ['user', { wash: { fade: ['user', 'user/0'], angle: 0 }, washAlpha: 55 }], ['bottom', { wash: { fade: ['accent/0', 'accent'], angle: 90 }, washAlpha: 70 }]]),
      paint(at + '.wash'),
      slider(at + '.washAlpha', 'strength', 0, 100),
    ]),
    group('shape', null, [
      ready('shape', 'box', at, [['round', { shape: 'round', radius: 12, sharp: [] }], ['square', { shape: 'round', radius: 0, sharp: [] }], ['pill', { shape: 'round', radius: 40, sharp: [] }],
        ['bubble', { shape: 'round', radius: 16, sharp: ['bottomLeft'], sharpRadius: 3 }], ['cut', { shape: 'cut', radius: 10, sharp: [] }], ['slant', { shape: 'slant', radius: 10, sharp: [] }]]),
      pick(at + '.shape', 'shape', [['round', 'shape.round'], ['cut', 'shape.cut'], ['slant', 'shape.slant']]),
      { kind: 'corners', path: at + '.sharp', label: 'corners' },
      slider(at + '.sharpRadius', 'cornersRadius', 0, 40, { when: read => (read(at + '.sharp') || []).length > 0 }),
      slider(at + '.soft', 'soft', 0, 60, { zero: 'none' }),
    ]),
    group('pads', null, [
      slider(at + '.padX', 'padX', 0, 60),
      slider(at + '.padY', 'padY', 0, 60),
      slider(at + '.moreLeft', 'moreLeft', 0, 120, { zero: 'none' }),
      slider(at + '.moreRight', 'moreRight', 0, 120, { zero: 'none' }),
      slider(at + '.drop', 'drop', -10, 10),
      slider(at + '.out', 'out', 0, 60, { zero: 'none', tell: 'out.tell' }),
    ]),
  ];
  // A box around one word or sign: the same settings, fewer of them.
  const rim = at => [
    slider(at + '.border', 'border', 0, 8, { zero: 'none' }),
    Object.assign(paint(at + '.borderPaint', 'borderColor'), { when: read => read(at + '.border') > 0 }),
    slider(at + '.borderAlpha', 'borderAlpha', 0, 100, { when: read => read(at + '.border') > 0 }),
    slider(at + '.shadow.alpha', 'shadow', 0, 100, { zero: 'none' }),
    slider(at + '.shadow.blur', 'shadowBlur', 0, 30, { when: read => read(at + '.shadow.alpha') > 0 }),
    slider(at + '.shadow.y', 'shadowDown', -15, 15, { when: read => read(at + '.shadow.alpha') > 0 }),
    Object.assign(paint(at + '.shadow.paint', 'shadowColor'), { when: read => read(at + '.shadow.alpha') > 0 }),
    slider(at + '.glow.size', 'glow', 0, 40, { zero: 'none' }),
    Object.assign(paint(at + '.glow.paint', 'glowColor'), { when: read => read(at + '.glow.size') > 0 }),
    slider(at + '.frost', 'frost', 0, 40, { zero: 'none' }),
    pick(at + '.shape', 'shape', [['round', 'shape.round'], ['cut', 'shape.cut'], ['slant', 'shape.slant']]),
  ];
  const tag = at => group('tag', { path: at + '.on', off: false, on: true, start: inside(at, { on: true, paint: 'base', alpha: 85, radius: 8 }) }, [
    ready('tag', 'box', at, [['dark', { on: true, paint: 'base', alpha: 85, radius: 8 }], ['pill', { on: true, paint: 'base', alpha: 85, radius: 40 }], ['accent', { on: true, paint: 'accent', alpha: 100, radius: 8 }],
      ['second', { on: true, paint: 'second', alpha: 100, radius: 8 }], ['light', { on: true, paint: '#ffffff', alpha: 100, radius: 8 }]]),
    paint(at + '.paint'),
    slider(at + '.alpha', 'density', 0, 100),
    slider(at + '.radius', 'radius', 0, 40),
    slider(at + '.padX', 'padX', 0, 30),
    slider(at + '.padY', 'padY', 0, 20),
    slider(at + '.out', 'out', 0, 40, { zero: 'none' }),
  ].concat(rim(at)));

  // ---------------------------------------------------------------- signs
  const INK = [['own', 'ink.own'], ['paint', 'ink.paint'], ['dot', 'ink.dot']];
  // Whether there is such a thing on the messages at all: whatever is set below it does nothing without that.
  const HAS = value => ({ kind: 'has', value, label: 'visible', told: true });
  const markMain = (at, shown) => [
    HAS(shown),
    slider(at + '.size', 'size', 40, 250),
    pick(at + '.ink', 'ink', INK),
    Object.assign(paint(at + '.paint'), { when: read => read(at + '.ink') !== 'own' }),
  ];

  // ---------------------------------------------------------------- what is in the air
  // Each kind with the numbers and colours that suit it.
  const several = (...any) => ({ any, by: 'message' });
  const AIR = [
    ['none', {}],
    ['snow', { count: 90, size: 15, speed: 60, wind: 10, paint: '#ffffff', alpha: 100 }],
    ['rain', { count: 110, size: 20, speed: 100, wind: 12, paint: '#ffffff', alpha: 75 }],
    ['petals', { count: 30, size: 17, speed: 55, wind: 40, paint: several('#ffb7cf', '#ffd3e0', '#ff9dbf'), alpha: 95 }],
    ['leaves', { count: 24, size: 25, speed: 50, wind: 30, paint: several('#e2571e', '#f2a33a', '#b8321a', '#d98b2b'), alpha: 100 }],
    ['confetti', { count: 36, size: 12, speed: 60, wind: 5, paint: several('#ff4d6d', '#ffd23f', '#3ddc97', '#4d8dff', '#b96bff'), alpha: 100 }],
    ['bubbles', { count: 34, size: 20, speed: 60, wind: 0, paint: '#ffffff', alpha: 80 }],
    ['hearts', { count: 24, size: 18, speed: 55, wind: 0, paint: several('accent', 'second'), alpha: 90 }],
    ['embers', { count: 60, size: 8, speed: 80, wind: 15, paint: several('#ffb14a', '#ff7a2e', '#ffd98a'), alpha: 100 }],
    ['fireflies', { count: 34, size: 9, speed: 70, wind: 0, paint: 'accent', alpha: 100 }],
    ['stars', { count: 80, size: 18, speed: 70, wind: 0, paint: '#ffffff', alpha: 100 }],
    ['bats', { count: 10, size: 38, speed: 60, wind: 20, paint: 'base', alpha: 100 }],
  ];

  // ---------------------------------------------------------------- the parts
  // hit: the names the engine has for what was clicked. drag: what moves when it is dragged with
  // the mouse. size: what changes when a corner is pulled or the wheel is turned over it.
  // pads, radius: the same for the edges and corners of a box.
  const label = (id, icon, at, more) => Object.assign({
    id, icon, hit: [id], drag: [at + '.x', at + '.y'], size: at + '.face.size',
  }, more);

  // Where new messages come from, in the words that fit how they go.
  const side = name => [name, 'side.' + name];
  const FROM = {
    column: { label: 'flowFrom', options: ['bottom', 'top'].map(side), same: { left: 'bottom', right: 'bottom' } },
    row: { label: 'flowFrom', options: ['right', 'left'].map(side), same: { bottom: 'right', top: 'right' } },
    run: { label: 'flowFrom.side', options: ['right', 'left', 'bottom', 'top'].map(side) },
    lanes: { label: 'flowFrom.side', options: ['right', 'left', 'bottom', 'top'].map(side) },
    fall: { label: 'flowFrom.side', options: [side('top'), ['bottom', 'flowFrom.fountain'], side('left'), side('right')] },
    orbit: { label: 'flowFrom.start', options: ['top', 'right', 'bottom', 'left'].map(side) },
    walk: { label: 'flowFrom.edge', options: ['bottom', 'top'].map(side), same: { left: 'bottom', right: 'bottom' } },
  };
  // Another arrangement begins on the side that is usual for it, unless it goes sideways like the one before.
  function sideFor(kind, read) {
    const now = read('flow.from');
    if (kind === 'row' || kind === 'run' || kind === 'lanes') return now === 'left' && flows('row', 'run', 'lanes')(read) ? 'left' : 'right';
    return kind === 'orbit' ? 'top' : undefined;
  }
  const ALIGN = (start, end) => [['start', start], ['center', 'align.center'], ['end', end], ['zigzag', 'align.zigzag'], ['sides', 'align.sides']];
  const sideways = read => flows('row')(read) || (flows('run')(read) && !goesUp(read));

  // Emotes that move through the whole picture.
  const EMOTE_SHOW = [
    pick('scene.emotes.kind', 'emoteShow.kind', [['rain', 'emoteShow.rain'], ['rise', 'emoteShow.rise'], ['pop', 'emoteShow.pop'],
      ['fly', 'emoteShow.fly'], ['bounce', 'emoteShow.bounce'], ['pile', 'emoteShow.pile']], { tiles: true, bare: true }),
    slider('scene.emotes.size', 'size', 24, 200),
    slider('scene.emotes.secs', 'seconds', 1, 20),
    slider('scene.emotes.max', 'emoteShow.max', 5, 150),
    slider('scene.emotes.alpha', 'opacity', 0, 100),
    toggle('scene.emotes.turn', 'emoteShow.turn'),
    toggle('scene.emotes.alone', 'emoteShow.alone'),
  ];
  const emoteShow = group('emoteShow', { path: 'scene.emotes.kind', off: 'none', on: 'rise', along: ['scene.emotes.alone'] }, EMOTE_SHOW, { tell: 'emoteShow.tell', tile: 'emoteShow.tile' });

  // ---------------------------------------------------------------- what the whole chat can do
  // Every one is a tile on the first page. Pressed for the first time it begins with what can be seen at once.
  const LENS = 'scene.lens';
  const OLD = ['curve', 'lines', 'pixels', 'split', 'noise', 'glitch', 'glow'];
  const lens = names => names.map(k => LENS + '.' + k);
  const airOf = kind => Object.fromEntries([['scene.air.kind', kind]].concat(Object.entries(AIR.find(a => a[0] === kind)[1]).map(([k, v]) => ['scene.air.' + k, v])));
  const FADES = ['Top', 'Bottom', 'Left', 'Right'].map(k => 'scene.fade' + k);
  const fade = group('fade', { any: FADES, off: 0 }, [
    mix('fade', 'fade', 'scene', [['top', { fadeTop: 35 }], ['bottom', { fadeBottom: 35 }], ['sides', { fadeLeft: 25, fadeRight: 25 }]]),
    slider('scene.fadeTop', 'side.top', 0, 60, { zero: 'none' }),
    slider('scene.fadeBottom', 'side.bottom', 0, 60, { zero: 'none' }),
    slider('scene.fadeLeft', 'side.left', 0, 60, { zero: 'none' }),
    slider('scene.fadeRight', 'side.right', 0, 60, { zero: 'none' }),
  ], { tell: 'fade.tell', when: MESSAGES });
  const STICKERS = { kind: 'own', what: 'decor', path: 'card.decor', label: 'decor', tell: 'decor.tell', when: MESSAGES };
  const TORN = read => read('scene.lens.glitch') > 0;
  const EFFECTS = [
    // Snow, rain, petals…: something is in the air all the time.
    group('air', { path: 'scene.air.kind', off: 'none', on: 'snow', start: airOf('snow') }, [
      { kind: 'air', path: 'scene.air.kind', label: 'air', bare: true },
      slider('scene.air.count', 'burst.count', 5, 150),
      slider('scene.air.size', 'size', 4, 80),
      slider('scene.air.speed', 'speedPercent', 0, 300),
      slider('scene.air.wind', 'wind', -100, 100, { zero: 'none' }),
      paint('scene.air.paint'),
      slider('scene.air.alpha', 'opacity', 0, 100),
      toggle('scene.air.above', 'above'),
      toggle('scene.air.withChat', 'withChat'),
    ], { tell: 'air.tell', tile: 'air.tile' }),
    emoteShow,
    STICKERS,
    group('lens.old', { any: lens(OLD), off: 0 }, [
      mix('old', 'lens', LENS, [['tape', { lines: 40, noise: 25 }], ['broken', { glitch: 60, glitchShare: 15, glitchSpeed: 100, glitchPause: 0, glitchTime: 0.5 }],
        ['bulge', { curve: 45 }], ['pixels', { pixels: 4 }], ['split', { split: 4 }], ['glow', { glow: 50 }]]),
      slider('scene.lens.lines', 'lens.lines', 0, 100, { zero: 'none' }),
      slider('scene.lens.noise', 'lens.noise', 0, 100, { zero: 'none' }),
      slider('scene.lens.glitch', 'lens.glitch', 0, 100, { zero: 'none' }),
      slider('scene.lens.glitchPause', 'lens.glitchPause', 0, 30, { zero: 'lens.glitchPause.none', when: TORN }),
      slider('scene.lens.glitchTime', 'lens.glitchTime', 0.1, 5, { when: read => TORN(read) && read('scene.lens.glitchPause') > 0 }),
      slider('scene.lens.glitchSpeed', 'lens.glitchSpeed', 5, 200, { when: TORN }),
      slider('scene.lens.glitchShare', 'lens.glitchShare', 1, 100, { when: TORN }),
      slider('scene.lens.curve', 'lens.curve', -60, 60, { zero: 'none' }),
      slider('scene.lens.pixels', 'lens.pixels', 0, 12, { zero: 'none' }),
      slider('scene.lens.split', 'lens.split', 0, 12, { zero: 'none' }),
      slider('scene.lens.glow', 'glow', 0, 150, { zero: 'none' }),
    ], { tell: 'lens.old.tell' }),
    group('lens.wave', { path: 'scene.lens.wave', off: 0, on: 35 }, [
      ready('wave', 'lens', LENS, [['light', { wave: 15, waveSpeed: 60 }], ['usual', { wave: 35, waveSpeed: 100 }], ['strong', { wave: 80, waveSpeed: 100 }], ['fast', { wave: 40, waveSpeed: 260 }]]),
      slider('scene.lens.wave', 'strength', 0, 100),
      slider('scene.lens.waveSpeed', 'speedPercent', 0, 300),
    ], { tell: 'lens.wave.tell' }),
    group('screenTilt', { any: lens(['tiltY', 'tiltX', 'turn']), off: 0 }, [
      ready('tilt', 'tilt', LENS, [['left', { tiltY: -28, tiltX: 0, turn: 0 }], ['right', { tiltY: 28, tiltX: 0, turn: 0 }], ['back', { tiltY: 0, tiltX: 32, turn: 0 }],
        ['forward', { tiltY: 0, tiltX: -32, turn: 0 }], ['corner', { tiltY: 24, tiltX: 14, turn: -4 }], ['turned', { tiltY: 0, tiltX: 0, turn: -8 }]]),
      { kind: 'pad', path: LENS + '.tiltY', down: LENS + '.tiltX', turn: LENS + '.turn', label: 'tiltPad' },
      slider('scene.lens.tiltY', 'tiltY', -50, 50),
      slider('scene.lens.tiltX', 'tiltX', -50, 50),
      slider('scene.lens.turn', 'turn', -30, 30),
    ], { tell: 'screenTilt.tell' }),
    { kind: 'own', what: 'image', path: 'scene.layers', label: 'layer.image', tell: 'layer.image.tell' },
    { kind: 'own', what: 'text', path: 'scene.layers', label: 'layer.text', tell: 'layer.text.tell' },
    group('part.panel', { path: 'scene.panel.on', off: false, on: true, start: inside('scene.panel', { on: true, paint: 'base', alpha: 62, radius: 14 }) }, [
      ready('box', 'box', 'scene.panel', BOXES.slice(0, -1)),
      paint('scene.panel.paint'),
      slider('scene.panel.alpha', 'density', 0, 100),
      slider('scene.panel.radius', 'radius', 0, 40),
      slider('scene.panel.frost', 'frost', 0, 40, { zero: 'none' }),
      toggle('scene.keep', 'keep'),
      pick('scene.panel.fit', 'panelFit', [['hug', 'panelFit.hug'], ['wide', 'panelFit.wide']]),
      ...boxMore('scene.panel'),
    ], { tell: 'panel.tell', glyph: 'panel', value: 'scene.panel.alpha', when: MESSAGES }),
    fade,
    group('lens.tone', { any: lens(['hue', 'gray']), off: 0 }, [
      ready('tone', 'lens', LENS, [['gray', { hue: 0, gray: 100 }], ['pale', { hue: 0, gray: 55 }], ['shifted', { hue: 60, gray: 0 }], ['other', { hue: 180, gray: 0 }], ['back', { hue: -60, gray: 0 }]]),
      slider('scene.lens.hue', 'lens.hue', -180, 180),
      slider('scene.lens.gray', 'lens.gray', 0, 100, { zero: 'none' }),
    ], { tell: 'lens.tone.tell' }),
    { kind: 'own', what: 'frame', path: 'scene.layers', label: 'layer.frame', tell: 'layer.frame.tell' },
  ];
  // The tile of the first page that has what an older address asked for.
  const EFFECT_OF = { air: 'air', screen: 'screenTilt' };

  const ROOM = [['push', 'room.push'], ['reserve', 'room.reserve'], ['over', 'room.over']];
  const COMBOS = alike([
    ['bare', { '/combo.count.paint': 'accent', '/card.frame.on': false }],
    ['dark', { '/combo.count.paint': 'accent', '/card.frame.on': true, '/card.frame.paint': 'base', '/card.frame.alpha': 88, '/card.frame.radius': 12, '/card.frame.border': 0 }],
    ['pill', { '/combo.count.paint': 'onAccent', '/card.frame.on': true, '/card.frame.paint': 'accent', '/card.frame.alpha': 100, '/card.frame.radius': 40, '/card.frame.border': 0 }],
    ['second', { '/combo.count.paint': 'onSecond', '/card.frame.on': true, '/card.frame.paint': 'second', '/card.frame.alpha': 100, '/card.frame.radius': 10, '/card.frame.border': 0 }],
    ['frame', { '/combo.count.paint': 'accent', '/card.frame.on': true, '/card.frame.paint': 'base', '/card.frame.alpha': 70, '/card.frame.radius': 6, '/card.frame.border': 2.5, '/card.frame.borderPaint': 'accent' }],
  ]);

  // Whether a movement takes any time at all: letters that come one after another do, even when each is there at once.
  const takesTime = (read, at) => read(at + '.ms') > 0 || (read(at + '.unit') !== 'card' && read(at + '.each') > 0);
  const EASES = [['linear', 'ease.linear'], ['smooth', 'ease.smooth'], ['soft', 'ease.soft'], ['fast', 'ease.fast'],
    ['back', 'ease.back'], ['elastic', 'ease.elastic'], ['bounce', 'ease.bounce'], ['steps', 'ease.steps']];
  const UNITS = [['card', 'unit.card'], ['word', 'unit.word'], ['letter', 'unit.letter']];
  const WHATS = [['all', 'what.all'], ['name', 'what.name'], ['text', 'what.text']];
  // Everything a movement is made of.
  const fineMove = (which, label, when) => {
    const at = 'motion.' + which, apiece = read => read(at + '.unit') !== 'card';
    return group(label, null, [
      slider(at + '.ms', 'speed', 0, 1200),
      pick(at + '.unit', 'unit', UNITS),
      pick(at + '.what', 'what', WHATS, { when: apiece }),
      slider(at + '.each', 'each', 0, 200, { when: apiece }),
      pick(at + '.order', 'order', [['first', 'order.first'], ['last', 'order.last'], ['middle', 'order.middle'], ['edges', 'order.edges'], ['random', 'order.random']], { when: apiece }),
      pick(at + '.ease', 'ease', EASES),
      slider(at + '.x', 'aside', -300, 300),
      slider(at + '.y', 'down', -300, 300),
      slider(at + '.scale', 'scale', 0, 300),
      slider(at + '.turn', 'turn', -180, 180),
      slider(at + '.flipX', 'flipX', -180, 180),
      slider(at + '.flipY', 'flipY', -180, 180),
      slider(at + '.skew', 'skew', -60, 60),
      slider(at + '.alpha', 'opacity', 0, 100),
    ], { when, fold: true });
  };
  // What messages do while they stand: the first of these movements is the one that is set here.
  const IDLES = 'motion.idle.0.';
  const IDLING = read => (read('motion.idle') || []).length > 0;
  // The same group, but one of its settings stands somewhere else already.
  function without(name) { return g => (g.label === 'letters' ? Object.assign({}, g, { items: g.items.filter(i => i.label !== name) }) : g); }
  const PARTS = [

    label('name', 'user', 'card.name', {
      main: [ready('name', 'face', 'card.name.face', [['user', { paint: 'user' }], ['soft', { paint: 'soft' }], ['platform', { paint: 'platform' }], ['accent', { paint: 'accent' }], ['text', { paint: 'text' }],
        ['fade', { paint: { fade: ['accent', 'second'], angle: 0 } }]], { first: true }), HAS('name')].concat(faceMain('card.name.face')),
      more: [tag('card.name.tag')].concat(faceMore('card.name.face'), [
        aroundMore('card.name'),
        placeMore('card.name'),
      ]),
    }),

    label('text', 'text', 'card.text', {
      main: [ready('text', 'face', 'card.text.face', [['usual', { paint: 'text', weight: 600 }], ['bold', { paint: 'text', weight: 800 }], ['thin', { paint: 'text', weight: 400 }], ['accent', { paint: 'accent', weight: 600 }],
        ['user', { paint: 'user', weight: 600 }]], { first: true })].concat(faceMain('card.text.face'), [slider('card.text.face.line', 'line', 90, 200), slider('card.maxLines', 'maxLines', 0, 6, { zero: 'maxLines.all' }),
        slider('card.shrink', 'shrink', 0, 60, { zero: 'none', tell: 'shrink.tell' }),
        pick('card.lines', 'lines', [['start', 'align.start'], ['center', 'align.center'], ['end', 'align.end']])]),
      more: [
        group('cell', { path: 'card.text.cell.on', off: false, on: true }, [
          ready('tag', 'box', 'card.text.cell', [['dark', { on: true, paint: 'base', alpha: 70, radius: 6 }], ['solid', { on: true, paint: 'base', alpha: 100, radius: 0 }], ['accent', { on: true, paint: 'accent', alpha: 100, radius: 6 }],
            ['light', { on: true, paint: '#ffffff', alpha: 100, radius: 6 }]]),
          pick('card.text.cellBy', 'cellBy', [['line', 'cellBy.line'], ['word', 'cellBy.word'], ['letter', 'cellBy.letter']]),
          paint('card.text.cell.paint'),
          slider('card.text.cell.alpha', 'density', 0, 100),
          slider('card.text.cell.radius', 'radius', 0, 30),
          slider('card.text.cell.padX', 'padX', 0, 30),
          slider('card.text.cell.padY', 'padY', 0, 20),
        ].concat(rim('card.text.cell'))),
      ].concat(faceMore('card.text.face').map(g => (g.label !== 'letters' ? g
        : Object.assign({}, g, { items: g.items.filter(i => i.label !== 'line').concat([toggle('card.text.even', 'even')]) })))).concat([placeMore('card.text')]),
    }),

    { id: 'frame', icon: 'square', hit: ['frame'], pads: ['card.frame.padX', 'card.frame.padY'], radius: 'card.frame.radius',
      main: boxMain('card.frame').concat([pick('card.stand', 'stand', [['flow', 'stand.flow'], ['start', 'align.start'], ['center', 'align.center'], ['end', 'align.end']],
        { when: flows('column') })]),
      more: boxMore('card.frame').concat([group('tilt', null, [
        ready('lean', 'tilt', 'card', [['straight', { turn: 0, jitter: 0 }], ['left', { turn: -4, jitter: 0 }], ['right', { turn: 4, jitter: 0 }], ['mixed', { turn: 0, jitter: 6 }]]),
        slider('card.turn', 'turn', -20, 20),
        slider('card.jitter', 'jitter', 0, 20, { zero: 'none' }),
      ])]) },
    { id: 'bubble', icon: 'square', hit: ['bubble'], pads: ['card.bubble.padX', 'card.bubble.padY'], radius: 'card.bubble.radius',
      main: boxMain('card.bubble'), more: boxMore('card.bubble') },
    { id: 'head', icon: 'square', hit: ['head'], pads: ['card.head.padX', 'card.head.padY'], radius: 'card.head.radius',
      main: boxMain('card.head'), more: boxMore('card.head') },
    { id: 'panel', icon: 'square', hit: ['panel'], pads: ['scene.panel.padX', 'scene.panel.padY'], radius: 'scene.panel.radius',
      main: boxMain('scene.panel', [pick('scene.panel.fit', 'panelFit', [['hug', 'panelFit.hug'], ['wide', 'panelFit.wide']]), toggle('scene.keep', 'keep')]),
      more: boxMore('scene.panel').concat([fade]) },

    { id: 'avatar', icon: 'face', hit: ['avatar'], drag: ['card.avatar.x', 'card.avatar.y'], size: 'card.avatar.size',
      main: [
        HAS('avatar'),
        slider('card.avatar.size', 'size', 16, 160),
        pick('card.avatar.shape', 'shape', [['circle', 'shape.circle'], ['round', 'shape.round'], ['square', 'shape.square'], ['hexagon', 'shape.hexagon']], { tiles: true, bare: true }),
        slider('card.avatar.gap', 'avatarGap', 0, 40),
        toggle('card.avatar.out', 'avatarOut', { when: read => read('card.plan') === 'side' }),
        toggle('card.avatar.low', 'avatarLow', { when: read => read('card.plan') === 'side' }),
        toggle('card.avatar.tall', 'avatarTall', { when: read => read('card.plan') === 'side' }),
        { kind: 'pictures', path: 'card.avatar.pictures', label: 'heads', hint: 'heads.hint' },
      ],
      more: [
        group('border', { path: 'card.avatar.border', off: 0, on: 2 }, [
          slider('card.avatar.border', 'thickness', 0.5, 10),
          paint('card.avatar.borderPaint'),
        ]),
        placeMore('card.avatar'),
      ] },

    { id: 'icon', icon: 'globe', hit: ['icon'], drag: ['card.icon.x', 'card.icon.y'], size: 'card.icon.size',
      main: markMain('card.icon', 'icon'), more: [tag('card.icon.tag'), placeMore('card.icon')] },
    { id: 'badge', icon: 'shield', hit: ['badge'], drag: ['card.badge.x', 'card.badge.y'], size: 'card.badge.size',
      main: markMain('card.badge', 'badges'), more: [tag('card.badge.tag'), placeMore('card.badge')] },
    { id: 'emote', icon: 'smile', hit: ['emote'], drag: [null, 'card.emote.y'], size: 'card.emote.size',
      main: [
        slider('card.emote.size', 'emoteWords', 80, 400, { when: MESSAGES }),
        slider('card.emote.alone', 'emoteAlone', 100, 600, { when: MESSAGES }),
        toggle('card.emote.moving', 'emoteMoving'),
        slider('card.emote.y', 'down', -30, 30, { when: MESSAGES }),
      ], more: [emoteShow] },
    label('time', 'clock', 'card.time', {
      main: [HAS('time')].concat(faceMain('card.time.face'), [slider('card.time.face.alpha', 'opacity', 0, 100)]),
      more: [tag('card.time.tag')].concat(faceMore('card.time.face').map(without('opacity')), [aroundMore('card.time'), placeMore('card.time')]),
    }),

    // What happened: "Super Chat", how much, and the sign for it.
    { id: 'event', icon: 'star', hit: ['title', 'value', 'sign'], drag: ['card.title.x', 'card.title.y'], size: 'card.title.face.size',
      main: [
        { kind: 'eventPlace', label: 'eventPlace' },
        { kind: 'has', value: 'sign', label: 'eventSign' },
      ],
      more: [
        ...[['eventTitle', 'card.title'], ['eventValue', 'card.value']].map(([word, at]) => group(word, null,
          faceMain(at + '.face').concat([tag(at + '.tag')], faceMore(at + '.face'), [aroundMore(at), placeMore(at)]))),
        group('eventDrawing', null, markMain('card.sign', 'sign').slice(1).concat([tag('card.sign.tag'), placeMore('card.sign')])),
      ] },
    { id: 'reply', icon: 'reply', hit: ['reply'], main: [
      toggle('card.reply', 'reply'),
      slider('card.replySize', 'size', 50, 120, { when: read => read('card.reply') }),
    ], more: [] },

    { id: 'motion', icon: 'zap', hit: [], main: [
      { kind: 'arrive', label: 'arrive', when: ARRIVES },
      { kind: 'pace', of: 'arrive', label: 'speedPercent', when: read => ARRIVES(read) && takesTime(read, 'motion.arrive') },
      slider('motion.arrive.jelly', 'jelly', 0, 60, { zero: 'none', tell: 'jelly.tell', when: (read, scope) => ARRIVES(read, scope) && read('motion.arrive.ms') > 0 }),
      { kind: 'idle', label: 'idle' },
      slider(IDLES + 'power', 'strength', 5, 150, { when: read => IDLING(read) && read(IDLES + 'kind') !== 'spin' }),
      slider(IDLES + 'speed', 'speedPercent', 10, 300, { when: IDLING }),
      pick(IDLES + 'unit', 'unit', UNITS, { when: IDLING }),
      pick(IDLES + 'what', 'what', WHATS, { when: read => IDLING(read) && read(IDLES + 'unit') !== 'card' }),
      slider(IDLES + 'phase', 'phase', 0, 50, { zero: 'phase.none', when: read => IDLING(read) && read(IDLES + 'unit') !== 'card' }),
      slider(IDLES + 'secs', 'idleSecs', 0, 30, { zero: 'idleSecs.always', when: IDLING }),
      { kind: 'leave', label: 'leave', when: LEAVES },
      { kind: 'pace', of: 'leave', label: 'speedPercent', when: read => LEAVES(read) && takesTime(read, 'motion.leave') },
      slider('motion.shift', 'shift', 0, 800, { tell: 'shift.tell', when: flows('column', 'row', 'free') }),
      pick('motion.shiftEase', 'shiftEase', EASES, { when: read => flows('column', 'row', 'free')(read) && read('motion.shift') > 0 }),
    ], more: [
      fineMove('arrive', 'arriveFine', ARRIVES),
      group('burst', { path: 'burst.kind', off: 'none', on: 'confetti' }, [
        pick('burst.kind', 'burst.kind', [['confetti', 'burst.confetti'], ['hearts', 'burst.hearts'], ['stars', 'burst.stars'], ['sparks', 'burst.sparks'],
          ['coins', 'burst.coins'], ['bubbles', 'burst.bubbles'], ['rings', 'burst.rings'], ['emotes', 'burst.emotes']], { tiles: true, bare: true }),
        slider('burst.count', 'burst.count', 5, 120),
        slider('burst.size', 'size', 4, 60),
        slider('burst.power', 'strength', 20, 200),
        slider('burst.secs', 'seconds', 0.5, 5),
        paint('burst.paint'),
        toggle('burst.behind', 'burst.behind'),
      ], { scoped: true, tell: 'burst.tell' }),
      fineMove('leave', 'leaveFine', LEAVES),
    ] },

    { id: 'flow', icon: 'list', hit: [], main: [
      pick('flow.kind', 'flowKind', [['column', 'flowKind.column'], ['row', 'flowKind.row'], ['run', 'flowKind.run'], ['single', 'flowKind.single'],
        ['lanes', 'flowKind.lanes'], ['free', 'flowKind.free'], ['fall', 'flowKind.fall'], ['orbit', 'flowKind.orbit'], ['walk', 'flowKind.walk']], { tiles: true, bare: true, with: (kind, read) => ({ 'flow.from': sideFor(kind, read) }) }),
    ].concat(Object.keys(FROM).map(kind => pick('flow.from', FROM[kind].label, FROM[kind].options, { same: FROM[kind].same, when: flows(kind) })), [
      pick('flow.align', 'align', ALIGN('align.start', 'align.end'), { when: read => flows('column', 'run')(read) && !sideways(read) }),
      pick('flow.align', 'align', ALIGN('side.top', 'side.bottom'), { when: sideways }),
      { kind: 'place', path: 'flow.at', label: 'at', when: flows('single') },
      toggle('flow.mirror', 'mirror', { when: MIRROR }),
      slider('flow.gap', 'gap', 0, 60, { when: GAP }),
      slider('flow.pad', 'pad', 0, 80),
      slider('flow.width', 'messageWidth', 20, 100, { tell: 'messageWidth.tell' }),
      slider('flow.max', 'max', 1, 60, { tell: 'max.tell', when: MAX }),
      slider('flow.life', 'life', 0, 120, { zero: 'never', tell: 'life.tell', when: LIFE }),
      slider('flow.speed', 'speedPx', 20, 600, { when: flows('run', 'lanes', 'orbit', 'walk') }),
      slider('flow.spread', 'spreadOut', 0, 100, { when: flows('free', 'lanes', 'fall') }),
      slider('flow.bounce', 'bounce', 0, 100, { when: flows('fall') }),
      slider('flow.clear', 'clear', 0, 90, { when: flows('free') }),
      toggle('flow.whole', 'whole', { when: flows('column', 'row') }),
    ]), more: [
      heading('cardPlan'),
      pick('card.plan', 'plan', [['line', 'plan.line'], ['stack', 'plan.stack'], ['side', 'plan.side'], ['columns', 'plan.columns'], ['over', 'plan.over']], { tiles: true, bare: true }),
      slider('card.nameWidth', 'nameWidth', 0, 60, { zero: 'nameWidth.own', when: read => read('card.plan') === 'columns' }),
      toggle('card.nameMiddle', 'nameMiddle', { when: read => read('card.plan') === 'columns' }),
      slider('card.partGap', 'partGap', 0, 30),
      slider('card.bodyGap', 'bodyGap', -10, 30),
      slider('card.minHigh', 'minHigh', 0, 200, { zero: 'none' }),
      toggle('card.join', 'join', { tell: 'join.tell' }),
    ] },

    { id: 'spot', icon: 'star', hit: [], scope: 'spot', main: [
      ready('spot', 'spot', '', [['top', { '/spot.at': 'top', '/spot.size': 140 }], ['large', { '/spot.at': 'center', '/spot.size': 200 }], ['title', { '/spot.at': 'bottomLeft', '/spot.size': 150 }], ['bottom', { '/spot.at': 'bottom', '/spot.size': 140 }]]),
      { kind: 'place', path: 'spot.at', label: 'at' },
      toggle('spot.on', 'visible'),
      slider('spot.size', 'size', 60, 300, { tell: 'apartSize.tell' }),
      pick('spot.room', 'room', ROOM, { tell: 'room.tell' }),
      slider('spot.space', 'space', 5, 80, { when: read => read('spot.room') === 'reserve' }),
    ], more: [] },
    { id: 'combo', icon: 'hash', hit: ['count'], scope: 'combo', size: 'combo.count.size', main: [
      ready('combo', 'combo', '', COMBOS, { first: true }),
      paint('combo.count.paint', 'comboColor'),
      slider('combo.size', 'size', 60, 300, { tell: 'apartSize.tell' }),
      { kind: 'place', path: 'combo.at', label: 'at' },
      slider('combo.secs', 'comboSecs', 1, 20),
      slider('combo.jump', 'comboJump', 0, 100, { zero: 'none' }),
      toggle('combo.tiers', 'comboTiers'),
      toggle('combo.bar', 'comboBar'),
      pick('combo.room', 'room', ROOM, { tell: 'room.tell' }),
      slider('combo.space', 'space', 5, 80, { when: read => read('combo.room') === 'reserve' }),
    ], more: [
      group('count', null, faceMain('combo.count').filter(c => c.kind !== 'paint'), { value: 'combo.count.size' }),
      group('comboFrame', { path: 'card.frame.on', off: false, on: true }, [
        paint('card.frame.paint', 'comboBox'),
        slider('card.frame.alpha', 'density', 0, 100),
        slider('card.frame.radius', 'radius', 0, 40),
        slider('card.frame.padX', 'padX', 0, 60),
        slider('card.frame.padY', 'padY', 0, 60),
      ], { value: 'card.frame.alpha', glyph: 'box' }),
    ].concat(boxMore('card.frame').filter(g => ['border', 'shadow', 'glow'].includes(g.label)).map(g => Object.assign({}, g, { when: BOXED })),
      faceMore('combo.count').map(g => (['glow', 'shadow'].includes(g.label) ? Object.assign({}, g, { tile: g.label + '.count' }) : g))) },
  ];

  // The first page: what most people come for, block by block. `name`: the words above it.
  const block = (name, list) => Object.assign(list, { heading: name });
  // What stands on top of the settings, whatever is chosen below it.
  const HEAD = [
    block('', [
      { kind: 'colors', label: 'colors' },
    ]),
    block('', [
      { kind: 'zoom', label: 'chatSize', soft: [50, 200] },
      { kind: 'fonts', label: 'font', when: MESSAGES },
    ]),
  ];
  // The sheet for the whole chat.
  const WHOLE = [
    block('emoteShow', EMOTE_SHOW.map(c => Object.assign({}, c, { when: EMOTES_ONLY }))),
    block('effects', EFFECTS),
  ];
  // The sheet for what all messages have together; where they stand follows below it.
  const GENERAL = [
    block('', [
      { kind: 'box', what: 'alpha', label: 'boxDensity', soft: [0, 100], when: MESSAGES },
      { kind: 'box', what: 'radius', label: 'radius', soft: [0, 40], when: MESSAGES },
      slider(LENS + '.alpha', 'chatOpacity', 0, 100),
    ]),
    block('shown', [
      { kind: 'shown', label: 'shown', when: MESSAGES },
      { kind: 'has', value: 'space', label: 'timeRight', when: read => MESSAGES(read) && (read('card.parts') || []).includes('time') },
    ]),
  ];
  const FIRST = [...HEAD, ...WHOLE, ...GENERAL];
  // How messages come, stay and go: three small sheets.
  const [ARRIVING, STAYING, GOING] = (({ main, more }) => {
    const comes = c => c.kind === 'arrive' || c.of === 'arrive' || /^motion\.arrive\./.test(c.path || '');
    const stands = c => c.kind === 'idle' || (c.path || '').startsWith(IDLES);
    const goes = c => c.label === 'leaveFine';
    return [main.filter(comes).concat(more.filter(c => !goes(c))), main.filter(stands), main.filter(c => !comes(c) && !stands(c))
      .concat([slider('flow.life', 'life', 0, 120, { zero: 'never', tell: 'life.tell', when: LIFE })], more.filter(goes))];
  })(PARTS.find(p => p.id === 'motion'));
  // Then the way to everything else.
  const DETAILS = ['name', 'text', 'frame', 'avatar', 'badge', 'icon', 'emote', 'event', 'time', 'reply'];
  // The boxes behind a message. Some styles have others than the usual one, and then that one is not to be seen: it is
  // offered only as long as there is no other. has(path): whether the style itself says something about it.
  function details(read, has) {
    const own = ['bubble', 'head'].filter(id => has('card.' + id));
    const usual = read('card.frame.on') || !own.some(id => read('card.' + id + '.on'));
    return DETAILS.flatMap(id => (id === 'frame' ? (usual ? [id] : []).concat(own) : [id]));
  }
  // Those that are nowhere when only emotes move through the picture.
  const OF_MESSAGES = DETAILS.filter(id => id !== 'emote').concat('bubble', 'head', 'flow', 'motion', 'panel', 'spot', 'combo');

  // Frames to begin with: of these the border is what matters.
  const edgeOf = (border, borderPaint, more) => Object.assign({ on: true, paint: 'base', alpha: 0, radius: 14, border, borderPaint, borderAlpha: 100, edge: 'plain', 'glow.size': 0 }, more);
  const FRAMES = alike([
    ['usual', edgeOf(4, 'accent')],
    ['thin', edgeOf(1.5, 'text', { borderAlpha: 70 })],
    ['double', edgeOf(6, 'accent', { edge: 'double' })],
    ['bevel', edgeOf(7, 'second', { edge: 'bevel', radius: 0 })],
    ['glow', edgeOf(3, 'accent', { 'glow.size': 20, 'glow.power': 150, 'glow.paint': 'accent' })],
    ['filled', edgeOf(3, 'accent', { alpha: 45 })],
  ]);

  // Something of the streamer's own beside the chat ("scene.layers") or on every message ("card.decor").
  const LAYER = at => ({ drag: [at + '.x', at + '.y'], turn: at + '.turn' });
  const layerControls = (at, kind) => (kind === 'text'
    ? [{ kind: 'words', path: at + '.text', label: 'words', max: 200, area: true }].concat(faceMain(at + '.face'))
    : kind === 'image' ? [{ kind: 'picture', path: at + '.image', label: 'picture' }, slider(at + '.w', 'widthPercent', 1, 120)]
      : [ready('frame', 'box', at + '.frame', FRAMES), slider(at + '.w', 'widthPercent', 1, 120), slider(at + '.h', 'heightPercent', 1, 120)]
        .concat(boxMain(at + '.frame').slice(2, 6)))
    .concat([
      slider(at + '.x', 'fromLeft', 0, 100),
      slider(at + '.y', 'fromTop', 0, 100),
      slider(at + '.turn', 'turn', -45, 45),
      slider(at + '.alpha', 'opacity', 0, 100),
      toggle(at + '.above', 'above'),
      toggle(at + '.withChat', 'withChat'),
    ]);
  const layerMore = (at, kind) => (kind === 'text' ? faceMore(at + '.face').concat([tag(at + '.frame')])
    : kind === 'frame' ? boxMore(at + '.frame') : []);
  // Signs to begin with: a sticker can be seen before a picture has been found for it.
  const sign = (text, inks) => ({ text, image: '', 'face.paint': inks });
  const SIGNS = [['star', sign('\u2605', 'accent')], ['heart', sign('\u2665', '#ff5c7a')], ['flower', sign('\u273f', '#ff9dc4')],
    ['note', sign('\u266a', 'second')], ['sun', sign('\u2600', '#ffb52e')], ['snowflake', sign('\u2744', '#a9dcff')]];
  const decorControls = at => [
    ready('sign', 'sign', at, SIGNS),
    { kind: 'picture', path: at + '.image', label: 'picture' },
    { kind: 'words', path: at + '.text', label: 'orWords', max: 40, when: read => !read(at + '.image') },
    slider(at + '.size', 'size', 8, 200, { when: read => !!read(at + '.image') }),
    ...faceMain(at + '.face').map(c => (c.label === 'size' ? slider(at + '.face.size', 'size', 8, 100) : c)).map(c => Object.assign(c, { when: read => !read(at + '.image') })),
    { kind: 'place', path: at + '.at', label: 'at' },
    slider(at + '.x', 'aside', -100, 100),
    slider(at + '.y', 'down', -100, 100),
    slider(at + '.turn', 'turn', -180, 180),
    slider(at + '.alpha', 'opacity', 0, 100),
    toggle(at + '.behind', 'behind'),
    ...faceMore(at + '.face').map(g => Object.assign(without('opacity')(g), { when: read => !read(at + '.image') })),
  ];

  // ---------------------------------------------------------------- ready movements
  // Each: what it sets under "motion.arrive" (or "leave"). What it does not name goes back to the default.
  // MOVES: what a style may have set besides. It would spoil the ready ones: letters that are seen from the start
  // cannot be typed.
  const MOVES = ['alpha', 'x', 'y', 'scale', 'turn', 'flipX', 'flipY', 'skew', 'unit', 'each', 'what', 'order', 'ease'];
  const ARRIVE = [
    ['none', { ms: 0 }],
    ['rise', { ms: 200, ease: 'fast', y: 14 }],
    ['fade', { ms: 260, ease: 'smooth', y: 0 }],
    ['slide', { ms: 220, ease: 'fast', x: -36, y: 0 }],
    ['grow', { ms: 240, ease: 'back', y: 0, scale: 70 }],
    ['jelly', { ms: 280, ease: 'back', y: 38, scale: 78, alpha: 100, jelly: 20 }],
    ['drop', { ms: 260, ease: 'fast', y: -22 }],
    ['flip', { ms: 320, ease: 'fast', y: 0, flipX: -80 }],
    ['words', { ms: 220, ease: 'back', y: 0, unit: 'word', each: 55, scale: 60 }],
    ['typed', { ms: 1, ease: 'linear', y: 0, unit: 'letter', what: 'text', each: 24 }],
    ['letters', { ms: 260, ease: 'back', y: 12, unit: 'letter', each: 14 }],
  ];
  const LEAVE = [
    ['none', { ms: 0 }],
    ['fade', { ms: 220, ease: 'smooth' }],
    ['slide', { ms: 220, ease: 'fast', x: -48 }],
    ['up', { ms: 220, ease: 'fast', y: -24 }],
    ['shrink', { ms: 220, ease: 'fast', scale: 60 }],
    ['fall', { ms: 520, ease: 'soft', y: 120, turn: 14 }],
  ];
  // What a message does while it stands, with what suits it to begin with.
  const IDLE = [['none'], ['float', { unit: 'card', power: 60 }], ['wave', {}], ['swing', { unit: 'card' }], ['pulse', { unit: 'card' }], ['jelly', { unit: 'card', power: 30 }],
    ['shake', {}], ['flicker', {}], ['glitch', {}], ['spin', {}]];

  // ---------------------------------------------------------------- whom a rule is for
  const EVENTS = ['paid', 'subs', 'gifts', 'raids', 'rewards', 'notices'];
  const ROLES = ['streamer', 'moderator', 'vip', 'subscriber', 'artist', 'viewer'];
  // Ready ones for "Another look for…". `say`: the sample that shows it.
  const RULES = [
    { id: 'paid', when: { events: ['paid'] }, say: 'donation' },
    { id: 'subs', when: { events: ['subs', 'gifts'] }, say: 'subscription' },
    { id: 'raids', when: { events: ['raids'] }, say: 'raid' },
    { id: 'rewards', when: { events: ['rewards'] }, say: 'reward' },
    { id: 'mentions', when: { mention: true }, say: 'message' },
    { id: 'moderators', when: { roles: ['moderator'] }, say: 'message' },
    { id: 'vips', when: { roles: ['vip'] }, say: 'message' },
    { id: 'subscribers', when: { roles: ['subscriber'] }, say: 'message' },
    { id: 'me', when: { roles: ['streamer'] }, say: 'message' },
    { id: 'loud', when: { loud: true }, say: 'message' },
    { id: 'words', when: { words: [] }, say: 'message' },
    { id: 'people', when: { people: [] }, say: 'message' },
  ];

  const names = (key, list) => list.map(v => [v, key + '.' + v]);
  // Whom a rule is for; `at` is the way to it ("special.#paid"). Everything filled in has to be true, of the names in one
  // list one is enough.
  const ruleWhen = at => [
    { kind: 'several', path: at + '.when.events', label: 'when.events', options: names('events', EVENTS) },
    { kind: 'several', path: at + '.when.roles', label: 'when.roles', options: names('roles', ROLES) },
    { kind: 'several', path: at + '.when.platforms', label: 'when.platforms', options: names('platforms', ['youtube', 'twitch', 'kick']) },
    { kind: 'wordList', path: at + '.when.words', label: 'when.words', hint: 'when.words.hint' },
    { kind: 'wordList', path: at + '.when.people', label: 'when.people', hint: 'when.people.hint' },
    toggle(at + '.when.mention', 'when.mention'),
    toggle(at + '.when.loud', 'when.loud'),
    toggle(at + '.when.emotes', 'when.emotes'),
    toggle(at + '.when.plain', 'when.plain'),
    slider(at + '.when.letters', 'when.letters', 0, 200, { zero: 'when.letters.any' }),
    slider(at + '.when.lettersMax', 'when.lettersMax', 0, 200, { zero: 'when.letters.any' }),
  ];
  // What is worth changing first for some messages only (`box`: the box behind the messages of this style).
  const ruleLook = box => [
    ready('rule', 'box', box || 'card.frame', alike([['accent', { on: true, paint: 'accent', alpha: 100, border: 0, 'glow.size': 0, washAlpha: 0 }], ['second', { on: true, paint: 'second', alpha: 100, border: 0, 'glow.size': 0, washAlpha: 0 }],
      ['frame', { on: true, border: 2.5, borderPaint: 'accent', borderAlpha: 100, 'glow.size': 0, washAlpha: 0 }], ['glow', { on: true, border: 0, 'glow.size': 16, 'glow.power': 150, 'glow.paint': 'accent', washAlpha: 0 }],
      ['wash', { on: true, border: 0, 'glow.size': 0, wash: { fade: ['accent', 'accent/0'], angle: 0 }, washAlpha: 70 }]]), { first: true, inks: true }),
    paint((box || 'card.frame') + '.paint', 'boxColor'),
    slider((box || 'card.frame') + '.alpha', 'density', 0, 100),
    paint('card.name.face.paint', 'nameColor'),
    paint('card.text.face.paint', 'textColor'),
    slider('card.text.face.size', 'textSize', 10, 64),
    group('border', { path: (box || 'card.frame') + '.border', off: 0, on: 2 }, [
      slider((box || 'card.frame') + '.border', 'thickness', 0.5, 10),
      paint((box || 'card.frame') + '.borderPaint'),
    ]),
    glow((box || 'card.frame') + '.glow', true),
  ];

  // What a rule asks for, without all that it leaves open.
  const asks = when => Object.fromEntries(Object.entries(when || {}).filter(([, v]) => (Array.isArray(v) ? v.length > 0 : !!v)));
  const only = (list, ...names) => !!list && list.length === names.length && names.every(n => list.includes(n));
  // Which of the ready rules this one is like, whatever it is called: by it a rule gets its name and its sign. '' = none.
  function ruleKind(when) {
    const { events, roles, mention, loud, words, people } = asks(when);
    if (events) {
      if (EVENTS.every(e => events.includes(e))) return 'events';
      if (EVENTS.every(e => e === 'paid' || events.includes(e))) return 'others';
      return only(events, 'subs') || only(events, 'subs', 'gifts') ? 'subs' : events.length === 1 ? events[0] : '';
    }
    if (roles) return roles.length === 1 ? { moderator: 'moderators', vip: 'vips', subscriber: 'subscribers', streamer: 'me' }[roles[0]] || '' : '';
    return mention ? 'mentions' : loud ? 'loud' : words ? 'words' : people ? 'people' : '';
  }
  // Whether a rule speaks for the messages that a ready one is about, perhaps for others as well.
  function sameWhen(when, ready) {
    const mine = asks(when);
    return Object.entries(ready).every(([k, v]) => (Array.isArray(v) ? (mine[k] || []).length > 0 && v.every(x => mine[k].includes(x)) : mine[k] === v));
  }
  // The samples that show an event.
  const SAMPLES = { paid: 'donation', subs: 'subscription', gifts: 'subscription', raids: 'raid', rewards: 'reward' };
  const eventsWithSamples = when => (asks(when).events || []).filter(e => SAMPLES[e]);
  // Whether a sample is one that this rule is about, just as it is.
  const hasSample = when => { const w = asks(when); return eventsWithSamples(when).length > 0 && Object.keys(w).every(k => k === 'events' || (k === 'letters' && w.letters < 5)); };

  // ---------------------------------------------------------------- colours for styles that have only their own
  const set = (id, accent, second, base, text, values) => ({ id, colors: { accent, second, base, text }, values });
  const DARK_SETS = [
    set('pink', '#ff8fb8', '#b76bff', '#4a1531', '#ffdfeb'),
    set('sea', '#5cc8ff', '#3d7bff', '#0c3150', '#d8f0ff'),
    set('forest', '#8ee07a', '#2fa36b', '#143d25', '#e0fbdc'),
    set('fire', '#ffb04d', '#ff5a3d', '#4a1d0e', '#ffe9d2'),
    set('violet', '#cbaaff', '#7b5cff', '#2d1c5e', '#ece2ff'),
  ];
  const LIGHT_SETS = [
    set('pink', '#c2255c', '#7048e8', '#ffe3ee', '#3a1024'),
    set('sea', '#1264a8', '#0b7285', '#dcf0ff', '#0b2540'),
    set('forest', '#23713b', '#5c7a10', '#e2f6e0', '#12301a'),
    set('fire', '#b83a0a', '#a65b00', '#ffecd9', '#3b1a08'),
    set('violet', '#6741d9', '#a61e8f', '#ece4ff', '#22134d'),
  ];
  // Styles that have some of their colours in other places, too.
  const inked = list => list.map(s => Object.assign({}, s, { values: { 'card.name.face.paint': s.colors.accent } }));
  const neon = list => list.map(s => Object.assign({}, s, { values: { 'card.frame.borderPaint': s.colors.accent, 'card.frame.glow.paint': s.colors.accent, 'combo.count.paint': s.colors.accent, 'combo.count.glow.paint': s.colors.accent } }));
  const SETS = {
    neon: neon([set('pink', '#ff4fa3', '#ff9d5c', '#1a0713', '#ffe3f1'), set('sea', '#29c7ff', '#3d7bff', '#06131f', '#dcf5ff'), set('forest', '#3dff8b', '#c6ff4d', '#06170d', '#e2ffec'),
      set('fire', '#ff7a2e', '#ffd23f', '#1a0b04', '#ffeeda'), set('ruby', '#ff4343', '#ff8fb8', '#1a0505', '#ffe3e3')]),
    terminal: inked([set('amber', '#ffb84d', '#ff7a2e', '#120b00', '#ffc66e'), set('sea', '#6fd3ff', '#3d7bff', '#00101a', '#a5e2ff'), set('pink', '#ff8fb8', '#b76bff', '#16040c', '#ffb3d0'),
      set('paper', '#ffffff', '#9aa4b2', '#0c0e11', '#d8dde3')]),
    // Without a box there is little else that could take on a colour.
    inline: inked(DARK_SETS),
    minimal: inked(DARK_SETS),
    light: LIGHT_SETS.map(s => Object.assign({}, s, { values: { 'combo.count.paint': s.colors.accent } })),
  };
  const bright = hex => [1, 3, 5].reduce((n, i, k) => n + parseInt(String(hex).slice(i, i + 2), 16) * [0.299, 0.587, 0.114][k], 0);
  const setsFor = (id, colors) => SETS[id] || (bright((colors || {}).base) > 150 ? LIGHT_SETS : DARK_SETS);

  // What can stand next to the name, in the usual order.
  const SHOWN = ['avatar', 'icon', 'badges', 'name', 'time'];

  // The convenient range of a setting, as its slider has it.
  function softOf(path, list) {
    for (const c of list || PARTS.flatMap(p => p.main.concat(p.more)).concat(EFFECTS)) {
      const found = c.kind === 'group' ? softOf(path, c.items) : c.path === path && c.soft;
      if (found) return found;
    }
    return null;
  }

  root.LookParts = {
    list: PARTS, FIRST, HEAD, WHOLE, GENERAL, ARRIVING, STAYING, GOING, EFFECTS, EFFECT_OF, details,
    find: id => PARTS.find(p => p.id === id) || null,
    // Whether there are any messages at all, or only emotes.
    messages: read => MESSAGES(read),
    hit: name => PARTS.find(p => p.hit.includes(name)) || null,
    soft: path => softOf(path),
    layer: LAYER, layerControls, layerMore, decorControls,
    ruleWhen, ruleLook,
    ARRIVE, LEAVE, MOVES, takesTime, IDLE, AIR, EVENTS, ROLES, RULES, SHOWN, SAMPLES,
    ruleKind, sameWhen, hasSample, eventsWithSamples, setsFor,
    go,
  };
})(typeof window === 'undefined' ? globalThis : window);
