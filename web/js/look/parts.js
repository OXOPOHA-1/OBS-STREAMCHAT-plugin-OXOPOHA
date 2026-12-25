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
//   group   items; on: { path, off, on, along } = a switch in its head: the value that means "off" and
//           the one it gets when it is turned on, and other settings that go back when it is turned off;
//           without `on` it is only a heading
//   shown   what stands next to the name, as switches
//   go      a row that leads to another part
// when(read, scope): whether the control means anything right now.
(function (root) {
  'use strict';

  const slider = (path, label, from, to, more) => Object.assign({ kind: 'slider', path, label, soft: [from, to] }, more);
  const toggle = (path, label, more) => Object.assign({ kind: 'switch', path, label }, more);
  const pick = (path, label, options, more) => Object.assign({ kind: 'pick', path, label, options }, more);
  const paint = (path, label) => ({ kind: 'paint', path, label: label || 'color' });
  const group = (label, on, items, more) => Object.assign({ kind: 'group', label, on, items }, more);
  const go = part => Object.assign({ kind: 'go', part }, OF_MESSAGES.includes(part) ? { when: MESSAGES } : null);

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
  const LEAVES = (read, scope) => apart(scope) || but('run', 'lanes')(read);
  const GAP = but('single', 'fall');
  const LIFE = but('run', 'lanes');
  const MAX = but('single', 'run');
  const goesUp = read => ['bottom', 'top'].includes(read('flow.from'));
  const MIRROR = read => MESSAGES(read) && (!['run', 'lanes', 'orbit'].includes(read('flow.kind')) || goesUp(read));

  // ---------------------------------------------------------------- letters
  const faceMain = at => [
    slider(at + '.size', 'size', 10, 64),
    { kind: 'weight', path: at + '.weight', label: 'weight' },
    paint(at + '.paint'),
    { kind: 'font', path: at + '.font', label: 'font' },
  ];
  const shadow = (at, label, on) => group(label, { path: at + '.alpha', off: 0, on }, [
    slider(at + '.alpha', 'strength', 0, 100),
    slider(at + '.blur', 'blur', 0, 40),
    slider(at + '.y', 'down', -20, 20),
    slider(at + '.x', 'aside', -20, 20),
    slider(at + '.spread', 'spread', 0, 12),
    paint(at + '.paint'),
  ]);
  const glow = at => group('glow', { path: at + '.size', off: 0, on: 12 }, [
    slider(at + '.size', 'size', 1, 50),
    slider(at + '.power', 'strength', 0, 200),
    paint(at + '.paint'),
  ]);
  const faceMore = at => [
    group('outline', { path: at + '.outline', off: 0, on: 2 }, [
      slider(at + '.outline', 'thickness', 0.5, 10),
      paint(at + '.outlinePaint'),
    ]),
    shadow(at + '.shadow', 'shadow', 70),
    shadow(at + '.haze', 'haze', 50),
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
  const placeMore = at => group('place', null, [
    slider(at + '.x', 'aside', -80, 80),
    slider(at + '.y', 'down', -80, 80),
    slider(at + '.turn', 'turn', -30, 30),
  ]);

  // ---------------------------------------------------------------- boxes
  const FIT = [['hug', 'fit.hug'], ['wide', 'fit.wide']];
  const boxMain = (at, more) => [
    toggle(at + '.on', 'visible'),
    paint(at + '.paint'),
    slider(at + '.alpha', 'density', 0, 100),
    slider(at + '.radius', 'radius', 0, 40),
    slider(at + '.frost', 'frost', 0, 40, { zero: 'none' }),
  ].concat(more || [pick(at + '.fit', 'fit', FIT)]);
  const boxMore = at => [
    group('border', { path: at + '.border', off: 0, on: 2 }, [
      slider(at + '.border', 'thickness', 0.5, 10),
      paint(at + '.borderPaint'),
      slider(at + '.borderAlpha', 'opacity', 0, 100),
      pick(at + '.edge', 'edge', [['plain', 'edge.plain'], ['double', 'edge.double'], ['bevel', 'edge.bevel']]),
    ]),
    shadow(at + '.shadow', 'shadow', 35),
    shadow(at + '.inner', 'inner', 30),
    glow(at + '.glow'),
    group('stripe', { path: at + '.stripe', off: 'none', on: 'left' }, [
      pick(at + '.stripe', 'side', [['left', 'side.left'], ['right', 'side.right'], ['top', 'side.top'], ['bottom', 'side.bottom'], ['both', 'side.both']]),
      slider(at + '.stripeWidth', 'thickness', 1, 16),
      paint(at + '.stripePaint'),
      toggle(at + '.stripeInset', 'stripeInset'),
    ]),
    group('tail', { path: at + '.tail', off: 'none', on: 'left' }, [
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
    group('wash', { path: at + '.washAlpha', off: 0, on: 40 }, [
      paint(at + '.wash'),
      slider(at + '.washAlpha', 'strength', 0, 100),
    ]),
    group('shape', null, [
      pick(at + '.shape', 'shape', [['round', 'shape.round'], ['cut', 'shape.cut'], ['slant', 'shape.slant']]),
      { kind: 'corners', path: at + '.sharp', label: 'corners' },
      slider(at + '.sharpRadius', 'cornersRadius', 0, 40, { when: read => (read(at + '.sharp') || []).length > 0 }),
      slider(at + '.padX', 'padX', 0, 60),
      slider(at + '.padY', 'padY', 0, 60),
      slider(at + '.moreLeft', 'moreLeft', 0, 120, { zero: 'none' }),
      slider(at + '.moreRight', 'moreRight', 0, 120, { zero: 'none' }),
      slider(at + '.drop', 'drop', -10, 10),
      slider(at + '.soft', 'soft', 0, 60, { zero: 'none' }),
    ]),
  ];
  // A box around one word or sign: the same settings, fewer of them.
  const tag = at => group('tag', { path: at + '.on', off: false, on: true }, [
    paint(at + '.paint'),
    slider(at + '.alpha', 'density', 0, 100),
    slider(at + '.radius', 'radius', 0, 40),
    slider(at + '.padX', 'padX', 0, 30),
    slider(at + '.padY', 'padY', 0, 20),
  ]);

  // ---------------------------------------------------------------- signs
  const INK = [['own', 'ink.own'], ['paint', 'ink.paint'], ['dot', 'ink.dot']];
  const markMain = (at, shown) => [
    { kind: 'has', value: shown, label: 'visible' },
    slider(at + '.size', 'size', 40, 250),
    pick(at + '.ink', 'ink', INK),
    Object.assign(paint(at + '.paint'), { when: read => read(at + '.ink') !== 'own' }),
  ];

  // ---------------------------------------------------------------- what is in the air
  // Each kind with the numbers and colours that suit it.
  const AIRY = read => read('scene.air.kind') !== 'none';
  const several = (...any) => ({ any, by: 'message' });
  const AIR = [
    ['none', {}],
    ['snow', { count: 60, size: 12, speed: 60, wind: 10, paint: '#ffffff', alpha: 90 }],
    ['rain', { count: 70, size: 16, speed: 100, wind: 12, paint: '#ffffff', alpha: 55 }],
    ['petals', { count: 30, size: 17, speed: 55, wind: 40, paint: several('#ffb7cf', '#ffd3e0', '#ff9dbf'), alpha: 95 }],
    ['leaves', { count: 24, size: 25, speed: 50, wind: 30, paint: several('#e2571e', '#f2a33a', '#b8321a', '#d98b2b'), alpha: 100 }],
    ['confetti', { count: 36, size: 12, speed: 60, wind: 5, paint: several('#ff4d6d', '#ffd23f', '#3ddc97', '#4d8dff', '#b96bff'), alpha: 100 }],
    ['bubbles', { count: 28, size: 16, speed: 60, wind: 0, paint: '#ffffff', alpha: 60 }],
    ['hearts', { count: 24, size: 18, speed: 55, wind: 0, paint: several('accent', 'second'), alpha: 90 }],
    ['embers', { count: 40, size: 6, speed: 80, wind: 15, paint: several('#ffb14a', '#ff7a2e', '#ffd98a'), alpha: 90 }],
    ['fireflies', { count: 28, size: 7, speed: 70, wind: 0, paint: 'accent', alpha: 100 }],
    ['stars', { count: 60, size: 6, speed: 70, wind: 0, paint: '#ffffff', alpha: 85 }],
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
      ['fly', 'emoteShow.fly'], ['bounce', 'emoteShow.bounce'], ['pile', 'emoteShow.pile']]),
    slider('scene.emotes.size', 'size', 24, 200),
    slider('scene.emotes.secs', 'seconds', 1, 20),
    slider('scene.emotes.max', 'emoteShow.max', 5, 150),
    toggle('scene.emotes.alone', 'emoteShow.alone'),
  ];

  const PARTS = [

    label('name', 'user', 'card.name', {
      main: faceMain('card.name.face').concat([tag('card.name.tag')]),
      more: faceMore('card.name.face').concat([
        group('around', null, [
          { kind: 'words', path: 'card.name.before', label: 'before', max: 12 },
          { kind: 'words', path: 'card.name.after', label: 'after', max: 12 },
        ]),
        placeMore('card.name'),
      ]),
    }),

    label('text', 'text', 'card.text', {
      main: faceMain('card.text.face').concat([slider('card.text.face.line', 'line', 90, 200), slider('card.maxLines', 'maxLines', 0, 6, { zero: 'maxLines.all' }),
        slider('card.shrink', 'shrink', 0, 60, { zero: 'none' })]),
      more: [
        group('cell', { path: 'card.text.cell.on', off: false, on: true }, [
          pick('card.text.cellBy', 'cellBy', [['line', 'cellBy.line'], ['word', 'cellBy.word'], ['letter', 'cellBy.letter']]),
          paint('card.text.cell.paint'),
          slider('card.text.cell.alpha', 'density', 0, 100),
          slider('card.text.cell.radius', 'radius', 0, 30),
          slider('card.text.cell.padX', 'padX', 0, 30),
          slider('card.text.cell.padY', 'padY', 0, 20),
        ]),
      ].concat(faceMore('card.text.face').map(g => (g.label !== 'letters' ? g
        : Object.assign({}, g, { items: g.items.filter(i => i.label !== 'line').concat([toggle('card.text.even', 'even')]) })))).concat([placeMore('card.text')]),
    }),

    { id: 'frame', icon: 'square', hit: ['frame'], pads: ['card.frame.padX', 'card.frame.padY'], radius: 'card.frame.radius',
      main: boxMain('card.frame'),
      more: boxMore('card.frame').concat([group('tilt', null, [
        slider('card.turn', 'turn', -20, 20),
        slider('card.jitter', 'jitter', 0, 20, { zero: 'none' }),
      ])]) },
    { id: 'bubble', icon: 'square', hit: ['bubble'], pads: ['card.bubble.padX', 'card.bubble.padY'], radius: 'card.bubble.radius',
      main: boxMain('card.bubble'), more: boxMore('card.bubble') },
    { id: 'head', icon: 'square', hit: ['head'], pads: ['card.head.padX', 'card.head.padY'], radius: 'card.head.radius',
      main: boxMain('card.head'), more: boxMore('card.head') },
    { id: 'panel', icon: 'square', hit: ['panel'], pads: ['scene.panel.padX', 'scene.panel.padY'], radius: 'scene.panel.radius',
      main: boxMain('scene.panel', [pick('scene.panel.fit', 'panelFit', [['hug', 'panelFit.hug'], ['wide', 'panelFit.wide']]), toggle('scene.keep', 'keep')]),
      more: boxMore('scene.panel').concat([group('fade', null, [
        slider('scene.fadeTop', 'side.top', 0, 60, { zero: 'none' }),
        slider('scene.fadeBottom', 'side.bottom', 0, 60, { zero: 'none' }),
        slider('scene.fadeLeft', 'side.left', 0, 60, { zero: 'none' }),
        slider('scene.fadeRight', 'side.right', 0, 60, { zero: 'none' }),
      ])]) },

    { id: 'avatar', icon: 'face', hit: ['avatar'], drag: ['card.avatar.x', 'card.avatar.y'], size: 'card.avatar.size',
      main: [
        { kind: 'has', value: 'avatar', label: 'visible' },
        slider('card.avatar.size', 'size', 16, 160),
        pick('card.avatar.shape', 'shape', [['circle', 'shape.circle'], ['round', 'shape.round'], ['square', 'shape.square'], ['hexagon', 'shape.hexagon']]),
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
      main: markMain('card.icon', 'icon').concat([tag('card.icon.tag')]), more: [placeMore('card.icon')] },
    { id: 'badge', icon: 'shield', hit: ['badge'], drag: ['card.badge.x', 'card.badge.y'], size: 'card.badge.size',
      main: markMain('card.badge', 'badges').concat([tag('card.badge.tag')]), more: [placeMore('card.badge')] },
    { id: 'emote', icon: 'smile', hit: ['emote'], drag: [null, 'card.emote.y'], size: 'card.emote.size',
      main: [
        slider('card.emote.size', 'emoteWords', 80, 400, { when: MESSAGES }),
        slider('card.emote.alone', 'emoteAlone', 100, 600, { when: MESSAGES }),
        toggle('card.emote.moving', 'emoteMoving'),
        slider('card.emote.y', 'down', -30, 30, { when: MESSAGES }),
      ], more: [
        group('emoteShow', { path: 'scene.emotes.kind', off: 'none', on: 'rise', along: ['scene.emotes.alone'] }, EMOTE_SHOW),
      ] },
    label('time', 'clock', 'card.time', {
      main: [{ kind: 'has', value: 'time', label: 'visible' }].concat(faceMain('card.time.face').slice(0, 3), [slider('card.time.face.alpha', 'opacity', 0, 100)]),
      more: [placeMore('card.time')],
    }),

    // What happened: "Super Chat", how much, and the sign for it.
    { id: 'event', icon: 'star', hit: ['title', 'value', 'sign'], drag: ['card.title.x', 'card.title.y'], size: 'card.title.face.size',
      main: [
        { kind: 'eventPlace', label: 'eventPlace' },
        { kind: 'has', value: 'sign', label: 'eventSign' },
      ],
      more: [
        group('eventTitle', null, faceMain('card.title.face').slice(0, 3).concat([
          { kind: 'words', path: 'card.title.before', label: 'before', max: 12 }, tag('card.title.tag')])),
        group('eventValue', null, faceMain('card.value.face').slice(0, 3).concat([tag('card.value.tag')])),
      ] },
    { id: 'reply', icon: 'reply', hit: ['reply'], main: [
      toggle('card.reply', 'reply'),
      slider('card.replySize', 'size', 50, 120, { when: read => read('card.reply') }),
    ], more: [] },

    { id: 'motion', icon: 'zap', hit: [], main: [
      { kind: 'arrive', label: 'arrive', when: ARRIVES },
      slider('motion.arrive.ms', 'speed', 0, 1200, { when: ARRIVES }),
      { kind: 'idle', label: 'idle' },
      { kind: 'leave', label: 'leave', when: LEAVES },
      slider('motion.leave.ms', 'leaveSpeed', 0, 1200, { when: LEAVES }),
      slider('motion.shift', 'shift', 0, 800, { when: flows('column', 'row', 'free') }),
    ], more: [
      group('arriveFine', null, [
        pick('motion.arrive.unit', 'unit', [['card', 'unit.card'], ['word', 'unit.word'], ['letter', 'unit.letter']]),
        slider('motion.arrive.each', 'each', 0, 200, { when: read => read('motion.arrive.unit') !== 'card' }),
        pick('motion.arrive.order', 'order', [['first', 'order.first'], ['last', 'order.last'], ['middle', 'order.middle'], ['edges', 'order.edges'], ['random', 'order.random']],
          { when: read => read('motion.arrive.unit') !== 'card' }),
        pick('motion.arrive.ease', 'ease', [['linear', 'ease.linear'], ['smooth', 'ease.smooth'], ['soft', 'ease.soft'], ['fast', 'ease.fast'],
          ['back', 'ease.back'], ['elastic', 'ease.elastic'], ['bounce', 'ease.bounce'], ['steps', 'ease.steps']]),
        slider('motion.arrive.x', 'aside', -300, 300),
        slider('motion.arrive.y', 'down', -300, 300),
        slider('motion.arrive.scale', 'scale', 0, 300),
        slider('motion.arrive.turn', 'turn', -180, 180),
        slider('motion.arrive.flipX', 'flipX', -180, 180),
        slider('motion.arrive.flipY', 'flipY', -180, 180),
        slider('motion.arrive.alpha', 'opacity', 0, 100),
      ], { when: ARRIVES }),
      group('burst', { path: 'burst.kind', off: 'none', on: 'confetti' }, [
        pick('burst.kind', 'burst.kind', [['confetti', 'burst.confetti'], ['hearts', 'burst.hearts'], ['stars', 'burst.stars'], ['sparks', 'burst.sparks'],
          ['coins', 'burst.coins'], ['bubbles', 'burst.bubbles'], ['rings', 'burst.rings'], ['emotes', 'burst.emotes']]),
        slider('burst.count', 'burst.count', 5, 120),
        slider('burst.size', 'size', 4, 60),
        slider('burst.power', 'strength', 20, 200),
        slider('burst.secs', 'seconds', 0.5, 5),
        paint('burst.paint'),
        toggle('burst.behind', 'burst.behind'),
      ], { scoped: true }),
    ] },

    { id: 'flow', icon: 'list', hit: [], main: [
      pick('flow.kind', 'flowKind', [['column', 'flowKind.column'], ['row', 'flowKind.row'], ['run', 'flowKind.run'], ['single', 'flowKind.single'],
        ['lanes', 'flowKind.lanes'], ['free', 'flowKind.free'], ['fall', 'flowKind.fall'], ['orbit', 'flowKind.orbit'], ['walk', 'flowKind.walk']], { tiles: true, with: (kind, read) => ({ 'flow.from': sideFor(kind, read) }) }),
    ].concat(Object.keys(FROM).map(kind => pick('flow.from', FROM[kind].label, FROM[kind].options, { same: FROM[kind].same, when: flows(kind) })), [
      pick('flow.align', 'align', ALIGN('align.start', 'align.end'), { when: read => flows('column', 'run')(read) && !sideways(read) }),
      pick('flow.align', 'align', ALIGN('side.top', 'side.bottom'), { when: sideways }),
      { kind: 'place', path: 'flow.at', label: 'at', when: flows('single') },
      toggle('flow.mirror', 'mirror', { when: MIRROR }),
      slider('flow.gap', 'gap', 0, 60, { when: GAP }),
      slider('flow.pad', 'pad', 0, 80),
      slider('flow.width', 'messageWidth', 20, 100),
      slider('flow.max', 'max', 1, 60, { when: MAX }),
      slider('flow.life', 'life', 0, 120, { zero: 'never', when: LIFE }),
      slider('flow.speed', 'speedPx', 20, 600, { when: flows('run', 'lanes', 'orbit', 'walk') }),
      slider('flow.spread', 'spreadOut', 0, 100, { when: flows('free', 'lanes', 'fall') }),
      slider('flow.bounce', 'bounce', 0, 100, { when: flows('fall') }),
      slider('flow.clear', 'clear', 0, 90, { when: flows('free') }),
      toggle('flow.whole', 'whole', { when: flows('column', 'row') }),
    ]), more: [
      group('cardPlan', null, [
        pick('card.plan', 'plan', [['line', 'plan.line'], ['stack', 'plan.stack'], ['side', 'plan.side'], ['columns', 'plan.columns'], ['over', 'plan.over']], { tiles: true }),
        slider('card.nameWidth', 'nameWidth', 0, 60, { zero: 'nameWidth.own', when: read => read('card.plan') === 'columns' }),
        toggle('card.nameMiddle', 'nameMiddle', { when: read => read('card.plan') === 'columns' }),
        slider('card.partGap', 'partGap', 0, 30),
        slider('card.bodyGap', 'bodyGap', -10, 30),
        slider('card.minHigh', 'minHigh', 0, 200, { zero: 'none' }),
        toggle('card.join', 'join'),
      ]),
    ] },

    { id: 'spot', icon: 'star', hit: [], scope: 'spot', main: [
      toggle('spot.on', 'visible'),
      { kind: 'place', path: 'spot.at', label: 'at' },
      slider('spot.size', 'size', 60, 300),
      pick('spot.room', 'room', [['push', 'room.push'], ['reserve', 'room.reserve'], ['over', 'room.over']]),
      slider('spot.space', 'space', 5, 80, { when: read => read('spot.room') === 'reserve' }),
    ], more: [] },
    { id: 'combo', icon: 'hash', hit: ['count'], scope: 'combo', size: 'combo.count.size', main: [
      { kind: 'place', path: 'combo.at', label: 'at' },
      slider('combo.size', 'size', 60, 300),
      slider('combo.secs', 'seconds', 1, 20),
      pick('combo.room', 'room', [['push', 'room.push'], ['reserve', 'room.reserve'], ['over', 'room.over']]),
      slider('combo.space', 'space', 5, 80, { when: read => read('combo.room') === 'reserve' }),
      toggle('combo.tiers', 'comboTiers'),
      toggle('combo.bar', 'comboBar'),
      slider('combo.jump', 'comboJump', 0, 100, { zero: 'none' }),
    ], more: [group('count', null, faceMain('combo.count'))] },

    // Snow, rain, petals…: something is in the air all the time.
    { id: 'air', icon: 'snow', hit: [], main: [
      { kind: 'air', path: 'scene.air.kind', label: 'air' },
      slider('scene.air.count', 'burst.count', 5, 150, { when: AIRY }),
      slider('scene.air.size', 'size', 4, 80, { when: AIRY }),
      slider('scene.air.speed', 'speedPercent', 0, 300, { when: AIRY }),
      slider('scene.air.wind', 'wind', -100, 100, { zero: 'none', when: AIRY }),
      Object.assign(paint('scene.air.paint'), { when: AIRY }),
      slider('scene.air.alpha', 'opacity', 0, 100, { when: AIRY }),
      toggle('scene.air.above', 'above', { when: AIRY }),
      toggle('scene.air.withChat', 'withChat', { when: AIRY }),
    ], more: [] },

    { id: 'screen', icon: 'screen', hit: [], main: [
      slider('scene.lens.tiltY', 'tiltY', -50, 50),
      slider('scene.lens.tiltX', 'tiltX', -50, 50),
      slider('scene.lens.turn', 'turn', -30, 30),
      slider('scene.lens.alpha', 'opacity', 0, 100),
    ], more: [
      group('lens.old', null, [
        slider('scene.lens.curve', 'lens.curve', -60, 60),
        slider('scene.lens.lines', 'lens.lines', 0, 100),
        slider('scene.lens.pixels', 'lens.pixels', 0, 12),
        slider('scene.lens.split', 'lens.split', 0, 12),
        slider('scene.lens.noise', 'lens.noise', 0, 100),
        slider('scene.lens.glitch', 'lens.glitch', 0, 100),
        slider('scene.lens.glow', 'glow', 0, 150),
      ]),
      group('lens.move', null, [
        slider('scene.lens.wave', 'lens.wave', 0, 100),
        slider('scene.lens.waveSpeed', 'speedPercent', 0, 300, { when: read => read('scene.lens.wave') > 0 }),
        slider('scene.lens.hue', 'lens.hue', -180, 180),
        slider('scene.lens.gray', 'lens.gray', 0, 100),
      ]),
    ] },
  ];

  // The first page: what most people come for, card by card.
  const FIRST = [
    EMOTE_SHOW.map(c => Object.assign({}, c, { when: EMOTES_ONLY })), [
      { kind: 'colors', label: 'colors' },
    ], [
      { kind: 'fonts', label: 'font', when: MESSAGES },
      { kind: 'zoom', label: 'chatSize', soft: [50, 200] },
      { kind: 'box', what: 'alpha', label: 'boxDensity', soft: [0, 100], when: MESSAGES },
      { kind: 'box', what: 'radius', label: 'radius', soft: [0, 40], when: MESSAGES },
      slider('flow.gap', 'gap', 0, 40, { when: GAP }),
      toggle('flow.mirror', 'mirror', { when: MIRROR }),
    ], [
      { kind: 'shown', label: 'shown', when: MESSAGES },
    ], [
      { kind: 'arrive', label: 'arrive', few: 8, when: ARRIVES },
      slider('flow.life', 'life', 0, 120, { zero: 'never', when: LIFE }),
      slider('flow.max', 'max', 1, 30, { when: MAX }),
    ],
  ];
  // Then the way to everything else.
  const DETAILS = ['name', 'text', 'frame', 'avatar', 'badge', 'icon', 'emote', 'event', 'time'];
  // The boxes behind a message. Some styles have others than the usual one, and then that one is not to be seen: it is
  // offered only as long as there is no other. has(path): whether the style itself says something about it.
  function details(read, has) {
    const own = ['bubble', 'head'].filter(id => has('card.' + id));
    const usual = read('card.frame.on') || !own.some(id => read('card.' + id + '.on'));
    return DETAILS.flatMap(id => (id === 'frame' ? (usual ? [id] : []).concat(own) : [id]));
  }
  const WHOLE = ['flow', 'motion', 'air', 'panel', 'spot', 'combo', 'screen'];
  // Those that are nowhere when only emotes move through the picture.
  const OF_MESSAGES = DETAILS.filter(id => id !== 'emote').concat('bubble', 'head', 'flow', 'motion', 'panel');

  // Something of the streamer's own beside the chat ("scene.layers") or on every message ("card.decor").
  const LAYER = at => ({ drag: [at + '.x', at + '.y'], turn: at + '.turn' });
  const layerControls = (at, kind) => (kind === 'text'
    ? [{ kind: 'words', path: at + '.text', label: 'words', max: 200, area: true }].concat(faceMain(at + '.face'))
    : kind === 'image' ? [{ kind: 'picture', path: at + '.image', label: 'picture' }, slider(at + '.w', 'widthPercent', 1, 120)]
      : [slider(at + '.w', 'widthPercent', 1, 120), slider(at + '.h', 'heightPercent', 1, 120)].concat(boxMain(at + '.frame').slice(1, 5)))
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
  const decorControls = at => [
    { kind: 'picture', path: at + '.image', label: 'picture' },
    { kind: 'words', path: at + '.text', label: 'orWords', max: 40, when: read => !read(at + '.image') },
    slider(at + '.size', 'size', 8, 200, { when: read => !!read(at + '.image') }),
    slider(at + '.face.size', 'size', 8, 100, { when: read => !read(at + '.image') }),
    { kind: 'place', path: at + '.at', label: 'at' },
    slider(at + '.x', 'aside', -100, 100),
    slider(at + '.y', 'down', -100, 100),
    slider(at + '.turn', 'turn', -180, 180),
    slider(at + '.alpha', 'opacity', 0, 100),
    toggle(at + '.behind', 'behind'),
  ];

  // ---------------------------------------------------------------- ready movements
  // Each: what it sets under "motion.arrive" (or "leave"). What it does not name goes back to the default.
  const ARRIVE = [
    ['none', { ms: 0 }],
    ['rise', { ms: 200, ease: 'fast', y: 14 }],
    ['fade', { ms: 260, ease: 'smooth', y: 0 }],
    ['slide', { ms: 220, ease: 'fast', x: -36, y: 0 }],
    ['grow', { ms: 240, ease: 'back', y: 0, scale: 70 }],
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
  const IDLE = ['none', 'float', 'wave', 'swing', 'pulse', 'jelly', 'shake', 'flicker', 'glitch'];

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
    toggle(at + '.when.plain', 'when.plain'),
    slider(at + '.when.letters', 'when.letters', 0, 200, { zero: 'when.letters.any' }),
    slider(at + '.when.lettersMax', 'when.lettersMax', 0, 200, { zero: 'when.letters.any' }),
  ];
  // What is worth changing first for some messages only (`box`: the box behind the messages of this style).
  const ruleLook = box => [
    paint((box || 'card.frame') + '.paint', 'boxColor'),
    slider((box || 'card.frame') + '.alpha', 'density', 0, 100),
    paint('card.name.face.paint', 'nameColor'),
    paint('card.text.face.paint', 'textColor'),
    slider('card.text.face.size', 'textSize', 10, 64),
    group('border', { path: (box || 'card.frame') + '.border', off: 0, on: 2 }, [
      slider((box || 'card.frame') + '.border', 'thickness', 0.5, 10),
      paint((box || 'card.frame') + '.borderPaint'),
    ]),
    glow((box || 'card.frame') + '.glow'),
  ];

  // What can stand next to the name, in the usual order.
  const SHOWN = ['avatar', 'icon', 'badges', 'name', 'time'];

  // The convenient range of a setting, as its slider has it.
  function softOf(path, list) {
    for (const c of list || PARTS.flatMap(p => p.main.concat(p.more))) {
      const found = c.kind === 'group' ? softOf(path, c.items) : c.path === path && c.soft;
      if (found) return found;
    }
    return null;
  }

  root.LookParts = {
    list: PARTS, FIRST, WHOLE, details,
    find: id => PARTS.find(p => p.id === id) || null,
    // Whether there are any messages at all, or only emotes.
    messages: read => MESSAGES(read),
    hit: name => PARTS.find(p => p.hit.includes(name)) || null,
    soft: path => softOf(path),
    layer: LAYER, layerControls, layerMore, decorControls,
    ruleWhen, ruleLook,
    ARRIVE, LEAVE, IDLE, AIR, EVENTS, ROLES, RULES, SHOWN,
    go,
  };
})(typeof window === 'undefined' ? globalThis : window);
