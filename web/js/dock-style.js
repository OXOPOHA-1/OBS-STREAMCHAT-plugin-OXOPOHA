// The own chat in the style of the chat on stream: a design (crates/stage/src/design) as CSS.
//
// The stream draws a design itself, letter by letter. The own chat stays a list of real rows: it scrolls, its text
// can be selected, its rows have buttons and menus. So the design is read once and turned into a few CSS classes, one
// for every kind of message it knows (a donation, a moderator, a mention…); a row gets its class, its parts in the
// order of the design, and the colours that depend on the person who wrote it.
//
// What is taken over: fonts, sizes, colours and gradients, boxes with everything on them, the picture of the writer,
// the order of what stands next to the name, the arrangement, and the rules for special messages.
// What is not: whatever makes sense only on stream (movement, tilt, decorations, one message at a time, the name only
// once for several messages in a row) and whatever would make a narrow list hard to read: letters below LEAST px,
// too little contrast (every text gets 4.5:1 on what it stands on), and boxes with more air than text. For contrast
// the glass of a box gets denser first, then its colour a little darker or lighter, and only then the letters change.
//
//   const style = DockStyle.create({ design, ground, bare, mention })
//     design   with every setting (GET /api/styles/on-stream)
//     ground   [r, g, b, 1], what the chat lies on: the background of the theme
//     bare     the contrast that is enough for letters right on it (Theme.now.bare)
//     mention  "#rrggbb", the colour of mentions
//   style.dress(row, m, o)   a row as js/chat-core.js renders it, before it is in the page.
//                            o: { parts, event, mention, avatar() }: what was written after the filters, the event
//                            if it is one, whether it mentions the streamer, and the picture of the writer
//   style.sized(el, size)    tells the chat element how large the text of messages is, in px
//   style.drop()             takes its CSS away again
(function () {
  'use strict';
  const C = window.Colors;

  const LEAST = 10.5; // px, the smallest letters
  const PLATFORMS = { youtube: [255, 0, 51, 1], twitch: [145, 70, 255, 1], kick: [83, 252, 24, 1] };
  const NOBODY = [158, 231, 183, 1]; // a name without a colour
  const NONE = [0, 0, 0, 0];

  const isObject = v => !!v && typeof v === 'object' && !Array.isArray(v);
  const isPaint = v => isObject(v) && (Array.isArray(v.fade) || Array.isArray(v.any));
  // As the engine lays a rule over a card (design/node.rs, merge): a paint is replaced as a whole.
  function merge(base, patch) {
    if (!isObject(base) || !isObject(patch) || isPaint(base) || isPaint(patch)) return patch;
    const out = Object.assign({}, base);
    for (const k of Object.keys(patch)) out[k] = k in base ? merge(base[k], patch[k]) : patch[k];
    return out;
  }
  const clamp = (v, min, max) => Math.min(max, Math.max(min, v));
  const round = v => Math.round(v * 1000) / 1000;

  // ---------------------------------------------------------------- colours (crates/stage/src/colors.rs, chat/color.rs)
  const bright = c => C.luminance(c) > 0.4;
  function until(c, way, ok) {
    let out = c;
    for (let percent = 2; percent <= 100 && !ok(C.luminance(out)); percent += 2) out = C.toned(c, way * percent);
    return out;
  }
  const onDark = c => until(c, 1, l => l >= 0.21);
  const onLight = c => until(c, -1, l => l <= 0.17);
  // White or, where white can hardly be read, a very dark tone of the same colour.
  const on = c => (C.ratio(C.WHITE, c) >= 3.6 ? C.WHITE : [c[0] * 0.08, c[1] * 0.08, c[2] * 0.08, 1]);
  // The same hue, equally bright for everybody.
  const SOFT = { dark: [0.81, 0.115], light: [0.5, 0.14], disc: [0.6, 0.12], pale: [0.93, 0.05], deep: [0.32, 0.075] };
  function soft(c, where) {
    const lab = C.toLab(c), strong = Math.hypot(lab[1], lab[2]), [light, most] = SOFT[where];
    const part = strong < 1e-6 ? 0 : Math.min(strong, most) / strong;
    return C.fromLab([light, lab[1] * part, lab[2] * part]);
  }
  function turned(c, degrees) {
    const lab = C.toLab(c), a = degrees * Math.PI / 180;
    return C.fromLab([lab[0], lab[1] * Math.cos(a) - lab[2] * Math.sin(a), lab[1] * Math.sin(a) + lab[2] * Math.cos(a)]);
  }

  // The colours that come with a message.
  const PERSONAL = ['user', 'soft', 'pale', 'deep', 'platform', 'event', 'onUser', 'onPlatform', 'onEvent'];
  function personal(name, who, light, letters) {
    const readable = c => (letters ? (light ? onLight(c) : onDark(c)) : c);
    const user = light ? onLight(who.color) : onDark(who.color);
    switch (name) {
      case 'user': return user;
      case 'soft': return soft(who.color, light ? 'light' : 'dark');
      case 'pale': case 'deep': return soft(who.color, name);
      case 'platform': return readable(who.platform);
      case 'event': return readable(who.event);
      case 'onUser': return on(user);
      case 'onPlatform': return on(who.platform);
      default: return on(who.event);
    }
  }
  const TONE = /^([a-zA-Z]+)(?:~(\d+))?(?:([+-])(\d+))?(?:\/(\d+))?$/;
  const nameOf = ink => { const m = TONE.exec(ink); return m ? m[1] : ''; };

  // ---------------------------------------------------------------- which messages are special (crates/stage/src/looks.rs)
  const ROLES = { broadcaster: 'streamer', moderator: 'moderator', vip: 'vip', subscriber: 'subscriber', member: 'subscriber', founder: 'subscriber', artist: 'artist', bot: 'bot' };
  const EVENTS = { superchat: 'paid', bits: 'paid', sub: 'subs', member: 'subs', raid: 'raids', reward: 'rewards' };
  const nameKey = s => String(s || '').trim().toLowerCase().replace(/^@+/, '');
  const INVISIBLE = /[\p{Cc}\p{Cf}\p{Zs}\p{M}\s]/gu;
  function lineOf(m, o) {
    const user = m.user || {};
    const roles = new Set((Array.isArray(user.badges) ? user.badges : []).map(b => b && ROLES[b.type]).filter(Boolean));
    if (!roles.size) roles.add('viewer');
    const written = o.parts.filter(p => p.t === 'text').map(p => p.v || '').join(' ');
    const emotes = o.parts.filter(p => p.t === 'emote');
    const upper = (written.match(/\p{Lu}/gu) || []).length, lower = (written.match(/\p{Ll}/gu) || []).length;
    return {
      platform: m.platform, roles, name: nameKey(user.name), mention: o.mention, low: written.toLowerCase(),
      event: o.event ? (o.event.gift ? 'gifts' : EVENTS[o.event.type] || 'notices') : '',
      letters: written.replace(INVISIBLE, '').length,
      emotes: emotes.length > 0 && !written.trim() && emotes.every(p => p.emoji !== true),
      loud: upper + lower >= 6 && upper * 10 >= (upper + lower) * 7,
    };
  }
  const free = c => !c || !/[\p{L}\p{N}]/u.test(c);
  function hasWord(text, word) {
    for (let at = text.indexOf(word); word && at >= 0; at = text.indexOf(word, at + 1)) if (free(text[at - 1]) && free(text[at + word.length])) return true;
    return false;
  }
  function holds(rule, line) {
    const w = rule.when;
    // A gifted subscription is a subscription, too.
    const among = w.events.includes(line.event) || line.event === 'gifts' && w.events.includes('subs');
    return rule.on
      && (!w.events.length || among)
      && (!w.roles.length || w.roles.some(r => line.roles.has(r)))
      && (!w.platforms.length || w.platforms.includes(line.platform))
      && (!w.words.length || w.words.some(x => hasWord(line.low, String(x).toLowerCase())))
      && (!w.people.length || w.people.some(x => nameKey(x) === line.name))
      && (!w.mention || line.mention && (!line.event || w.events.length > 0))
      && (!w.emotes || line.emotes)
      && line.letters >= w.letters && (!w.lettersMax || line.letters <= w.lettersMax)
      && (!w.plain || !line.event && !line.mention)
      && (!w.loud || line.loud);
  }

  // ---------------------------------------------------------------- everybody has a number (crates/stage/src/people.rs)
  // Colours of a palette and the sides of a conversation go by it, the same way as on stream.
  function hash(m) {
    const user = m.user || {};
    let out = 0xcbf29ce484222325n;
    for (const b of new TextEncoder().encode(m.platform + ':' + (user.id ? String(user.id) : '@' + nameKey(user.name)))) out = BigInt.asUintN(64, (out ^ BigInt(b)) * 0x100000001b3n);
    return Number(((out ^ (out >> 32n)) & 0xffffffffn) >> 4n);
  }
  function makePeople(looks) {
    const known = new Map();
    let lately = [];
    return m => {
      const user = m.user || {}, key = m.platform + ':' + (user.id || nameKey(user.name));
      let n = known.get(key);
      if (n === undefined) {
        // Somebody who has just written would look the same: the next number that is free.
        const own = hash(m), taken = lately.slice(-(looks - 1)).map(k => known.get(k) % looks);
        n = own;
        for (let i = 0; i < looks; i++) if (!taken.includes((own + i) % looks)) { n = own + i; break; }
        if (known.size >= 4000) for (const k of known.keys()) if (!lately.includes(k)) known.delete(k);
        known.set(key, n);
      }
      lately = lately.filter(k => k !== key).concat(key).slice(-32);
      return n;
    };
  }

  const span = (cls, text) => { const s = document.createElement('span'); s.className = cls; if (text != null) s.textContent = text; return s; };

  let made = 0;
  function create(o) {
    const { design, ground } = o;
    const uid = 'dr' + (++made);
    const sheetEl = document.head.appendChild(document.createElement('style'));
    const base = design.card.text.face.size;
    const looks = new Map();
    const rows = new Map(); // look and person → the colours of the row
    const numbers = new WeakMap();
    let written = 0;

    // The colours of a design by their names.
    const own = {};
    for (const k of ['accent', 'second', 'base', 'text']) own[k] = C.parse(design.colors[k]) || C.BLACK;
    own.onAccent = on(own.accent);
    own.onSecond = on(own.second);
    function color(ink, who, light, letters) {
      const fixed = C.parse(ink);
      if (fixed) return fixed;
      const [, name, turn, sign, much, seen] = TONE.exec(ink) || [];
      let c = own[name] || (PERSONAL.includes(name) ? personal(name, who, light, letters) : C.WHITE);
      if (turn) c = turned(c, Number(turn));
      if (much) c = C.toned(c, Number(sign + much));
      return seen ? C.seen(c, Number(seen) / 100) : c;
    }
    const inksOf = p => (isPaint(p) ? p.fade || p.any : [p]);
    // Of palettes by word or letter everything gets the first colour: a list is read, not looked at.
    const pick = (p, who) => (p.by === 'person' ? who.person : p.by === 'message' ? who.number : 0);
    // Every colour of a paint: several only for a gradient.
    const paintOf = (p, who, light, letters) => {
      const inks = isPaint(p) && p.any ? [p.any[pick(p, who) % p.any.length]] : inksOf(p);
      return inks.map(ink => color(ink, who, light, letters));
    };
    const varies = p => (isPaint(p) && p.any && (p.by === 'person' || p.by === 'message')) || inksOf(p).some(ink => PERSONAL.includes(nameOf(ink)));

    // How many different numbers of people and of messages matter for the colours.
    const palettes = { person: 2, message: 1 };
    let different = 2; // how many people look different, as the engine counts them
    (function look(v) {
      if (isPaint(v)) {
        if (!v.any || !(v.by in palettes)) return;
        palettes[v.by] = common(palettes[v.by], v.any.length);
        if (v.by === 'person') different = Math.max(different, v.any.length);
      } else if (v && typeof v === 'object') Object.values(v).forEach(look);
    })(design);
    function common(a, b) {
      let x = a, y = b;
      while (y) [x, y] = [y, x % y];
      return a / x * b;
    }
    const people = makePeople(different);
    const mention = C.parse(o.mention) || [255, 176, 32, 1];
    const SOMEBODY = { color: NOBODY, platform: PLATFORMS.twitch, event: PLATFORMS.twitch, person: 0, number: 0 };

    // ---------------------------------------------------------------- lengths
    // In pixels of the stream; --u is one of them in this list.
    const len = (n, most) => {
      const v = 'calc(' + round(n) + ' * var(--u))';
      return !n ? '0px' : most === undefined ? v : 'min(' + v + ', ' + most + 'px)';
    };
    // Letters by their size compared with the text of ordinary messages.
    const letters = (size, most) => 'max(' + LEAST + 'px, ' + round(clamp(size / base, 0.4, most)) + ' * var(--c-size))';
    const fonts = list => String(list || '').split(',').map(f => f.replace(/["'\\{};<>]/g, '').trim()).filter(Boolean)
      .concat('Segoe UI').map(f => '"' + f + '"').join(', ') + ', system-ui, sans-serif';

    // ---------------------------------------------------------------- one kind of message
    // A ground is what letters may stand on: { paints, of(who) → the colours seen there, enough: the contrast }.
    const flat = { paints: [], of: () => [ground], enough: o.bare };
    const covers = f => f.on && f.alpha + f.washAlpha > 0;
    const coats = (p, alpha, who, light, tone = 0) => paintOf(p, who, light).map(c => C.seen(tone ? C.toned(c, tone) : c, alpha / 100));
    function filled(f, under, light) {
      if (!covers(f)) return under;
      return {
        enough: 4.5,
        paints: under.paints.concat(f.alpha ? [f.paint] : [], f.washAlpha ? [f.wash] : []),
        of(who) {
          let all = under.of(who);
          for (const coat of [f.alpha && coats(f.paint, f.alpha, who, light, f.tone), f.washAlpha && coats(f.wash, f.washAlpha, who, light)]) {
            if (coat) all = [].concat(...all.map(u => coat.map(c => C.over(c, u)))).slice(0, 32);
          }
          return all;
        },
      };
    }

    // Whether these letters of the design can be read on a ground, whatever has happened and whichever colour of a
    // palette it is. Colours of people are left out: those are fitted to the ground anyway.
    const TYPICAL = [mention, [255, 202, 40, 1]].map(event => Object.assign({}, SOMEBODY, { event }))
      .concat(Array.from({ length: Math.min(24, Math.max(palettes.person, palettes.message)) }, (_, i) => Object.assign({}, SOMEBODY, { person: i, number: i })));
    const reads = (faces, on) => TYPICAL.every(who => {
      const under = on.of(who), light = bright(under[0]);
      return faces.every(f => varies(f.paint) || paintOf(f.paint, who, light, true).every(c => C.least(C.over(C.seen(c, f.alpha / 100), under[0]), under) >= on.enough));
    });
    // Glass on stream has the game behind it, here the theme shines through. Where the letters of the design could not
    // be read on that, the glass gets denser, and then its colour moves a little away from them. `fits` gets the
    // ground that comes of it; when nothing helps, the box stays as it is and the letters have to change (see face).
    function firm(f, under, light, fits) {
      if (!f.on || !f.alpha || fits(filled(f, under, light))) return f;
      const tries = [];
      for (let alpha = f.alpha + 5; alpha < 100; alpha += 5) tries.push({ alpha });
      tries.push({ alpha: 100 });
      for (let tone = 4; tone <= 24; tone += 4) tries.push({ alpha: 100, tone: -tone }, { alpha: 100, tone });
      const found = tries.map(x => Object.assign({}, f, x)).find(x => fits(filled(x, under, light)));
      return found || f;
    }
    // The letters that stand right in the frame of a card, without a box of their own.
    const nameIn = card => (covers(card.name.tag) || covers(card.name.cell) ? [] : [card.name.face]);
    const textIn = card => (covers(card.text.cell) ? [] : [card.text.face]);
    const inFrame = card => (card.plan === 'line' ? nameIn(card).concat(textIn(card))
      : (covers(card.head) ? [] : nameIn(card)).concat(covers(card.bubble) ? [] : textIn(card)));
    // One panel lies under all kinds of messages: it suits every one that it can suit at all.
    const panel = (() => {
      const f = design.scene.panel;
      const cards = [design.card].concat(design.special.filter(r => r.on).map(r => merge(design.card, r.card)));
      const suits = (card, on) => reads(inFrame(card), filled(card.frame, on, bright(on.of(SOMEBODY)[0])));
      const best = filled(Object.assign({}, f, { alpha: 100 }), flat, false);
      const able = cards.filter(card => suits(card, best));
      return firm(f, flat, false, on => able.every(card => suits(card, on)));
    })();
    const list = filled(panel, flat, false);
    const lightList = bright(list.of(SOMEBODY)[0]);

    function makeLook(card, id) {
      const cls = uid + '-' + id;
      const slots = []; // what depends on the person: who → CSS
      // Something that is painted: written down at once, or as a variable that every row brings along.
      const put = (paints, css) => {
        if (!paints.some(varies)) return css(SOMEBODY);
        slots.push(css);
        return 'var(--i' + (slots.length - 1) + ')';
      };
      const css = [];
      const rule = (sel, list) => { if (list.length) css.push('.' + cls + sel + ' { ' + list.join('; ') + ' }'); };

      const plan = card.plan;
      const oneLine = plan === 'line';
      const frameBox = firm(card.frame, list, lightList, on => reads(inFrame(card), on));
      const inside = filled(frameBox, list, lightList);
      const headBox = firm(card.head, inside, lightList, on => reads(nameIn(card), on));
      const bodyBox = firm(card.bubble, inside, lightList, on => reads(textIn(card), on));
      const frameLight = f => (f.on && f.alpha + f.washAlpha >= 50 ? bright(filled(f, flat, lightList).of(SOMEBODY)[0]) : null);
      const light = [frameLight(frameBox), frameLight(bodyBox), lightList].find(v => v !== null);

      // The background of a box and everything on it. Returns the ground for what is in it.
      function box(sel, f, under, most) {
        const out = filled(f, under, light);
        if (!f.on) return out;
        const decl = [];
        const image = (p, alpha, tone) => who => {
          const all = coats(p, alpha, who, light, tone).map(C.css);
          return 'linear-gradient(' + round((p.angle || 0) + 90) + 'deg, ' + (all.length > 1 ? all : [all[0], all[0]]).join(', ') + ')';
        };
        const one = (p, alpha, tone) => who => { const all = coats(p, alpha, who, light, tone); return C.css(all[all.length >> 1]); };
        const layers = [];
        if (f.washAlpha) layers.push(put([f.wash], image(f.wash, f.washAlpha)));
        if (/^\/img\/[\w./%-]+$/.test(f.image)) {
          // Letters have to be read on a picture nobody here has seen: the colour of the box lies over it as a veil.
          layers.push(put([f.paint], image(f.paint, 55, f.tone)));
          layers.push('url("' + f.image + '") ' + (f.imageFit === 'tile' ? 'repeat' : f.imageFit === 'cover' ? 'center / cover no-repeat' : 'center / 100% 100% no-repeat'));
        }
        if (f.alpha && isPaint(f.paint) && f.paint.fade) layers.push(put([f.paint], image(f.paint, f.alpha, f.tone)));
        if (layers.length) decl.push('background: ' + layers.join(', '));
        if (f.alpha && !(isPaint(f.paint) && f.paint.fade)) decl.push('background-color: ' + put([f.paint], one(f.paint, f.alpha, f.tone)));

        const line = f.border > 0 && f.borderAlpha > 0;
        const stripes = f.stripe === 'none' ? [] : f.stripe === 'both' ? ['left', 'right'] : [f.stripe];
        const seenStripes = stripes.filter(() => paintOf(f.stripePaint, SOMEBODY, light)[0][3] > 0);
        const visible = f.alpha > 0 || f.washAlpha > 0 || line || !!f.image;
        const corner = r => len(r, most);
        const at = { topLeft: 0, topRight: 1, bottomRight: 2, bottomLeft: 3 };
        const corners = [0, 1, 2, 3].map(() => f.radius);
        for (const c of f.sharp) corners[at[c]] = f.sharpRadius;
        if (f.shape === 'round' && visible && corners.some(Boolean)) decl.push('border-radius: ' + corners.map(corner).join(' '));
        else if (visible && f.shape === 'cut' && f.radius) {
          const r = len(f.radius, 9), far = 'calc(100% - ' + r + ')';
          decl.push('clip-path: polygon(' + [r + ' 0', far + ' 0', '100% ' + r, '100% ' + far, far + ' 100%', r + ' 100%', '0 ' + far, '0 ' + r].join(', ') + ')');
        } else if (visible && f.shape === 'slant') decl.push('clip-path: polygon(6px 0, 100% 0, calc(100% - 6px) 100%, 0 100%)');
        // Air: enough to keep letters away from the edge and from round corners, never as much as on stream.
        const wide = visible ? Math.max(f.padX, Math.min(f.radius, 24) * 0.45) : Math.min(f.padX, 8);
        const high = visible ? f.padY : Math.min(f.padY, 4);
        const side = name => 'calc(' + len(wide, 14) + (stripes.includes(name) && seenStripes.length ? ' + 3px' : '') + ')';
        decl.push('padding: ' + [len(high, 10), side('right'), len(clamp(high + f.drop, 0, 24), 12), side('left')].join(' '));

        if (line) {
          const c = one(f.borderPaint, f.borderAlpha);
          const width = 'clamp(1px, ' + round(f.border) + ' * var(--u), 3px)';
          decl.push('border: ' + (f.edge === 'double' && f.border >= 4 ? '3px double ' : width + ' solid ') + put([f.borderPaint], c));
          if (f.edge === 'bevel') {
            const tone = percent => put([f.borderPaint], who => { const all = coats(f.borderPaint, f.borderAlpha, who, light); return C.css(C.toned(all[0], percent)); });
            const [lit, shade] = [tone(55), tone(-45)];
            decl.push('border-color: ' + [lit, shade, shade, lit].join(' '));
          }
        }
        const shadows = [];
        const edges = { left: '3px 0', right: '-3px 0', top: '0 3px', bottom: '0 -3px' };
        for (const s of seenStripes) shadows.push('inset ' + edges[s] + ' 0 0 ' + put([f.stripePaint], one(f.stripePaint, 100)));
        const shadow = (s, inset) => {
          if (!s.alpha) return;
          shadows.push((inset ? 'inset ' : '') + [len(s.x), len(s.y), len(s.blur, 14), len(s.spread, 4)].join(' ') + ' ' + put([s.paint], one(s.paint, s.alpha)));
        };
        if (visible) { shadow(f.inner, true); shadow(f.shadow, false); }
        if (visible && f.glow.size && f.glow.power) shadows.push('0 0 ' + len(f.glow.size, 9) + ' ' + put([f.glow.paint], one(f.glow.paint, Math.min(80, f.glow.power))));
        if (shadows.length) decl.push('box-shadow: ' + shadows.join(', '));
        rule(sel, decl);
        if (f.tail !== 'none' && visible && f.shape === 'round') tail(sel, f, put([f.paint], one(f.paint, f.alpha, f.tone)));
        return out;
      }
      function tail(sel, f, background) {
        const size = len(f.tailSize, 8);
        const beside = { left: ['right: 100%', '100% 0, 100% 100%, 0 50%'], right: ['left: 100%', '0 0, 0 100%, 100% 50%'] }[f.tail];
        const above = f.tail.startsWith('top'), end = f.tail.endsWith('Right') ? 'right: 14px' : f.tail.endsWith('Left') ? 'left: 14px' : 'left: calc(50% - 4px)';
        const place = beside ? ['top: 8px', beside[0]] : [above ? 'bottom: 100%' : 'top: 100%', end];
        const form = beside ? beside[1] : above ? '0 100%, 100% 100%, ' + (f.tail === 'topRight' ? '100% 0' : f.tail === 'topLeft' ? '0 0' : '50% 0')
          : '0 0, 100% 0, ' + (f.tail === 'bottomRight' ? '100% 100%' : f.tail === 'bottomLeft' ? '0 100%' : '50% 100%');
        rule(sel, ['position: relative']);
        rule(sel + '::before', ['content: ""', 'position: absolute'].concat(place, ['width: ' + size, 'height: ' + size, 'background: ' + background, 'clip-path: polygon(' + form + ')']));
      }

      // Letters on a ground: font, size, colour. `plain`: one colour, whatever the design says (long texts, and
      // letters with a box of their own right behind them).
      function face(sel, f, on, most, plain) {
        const paints = [f.paint].concat(on.paints);
        const shades = who => {
          const under = on.of(who), dark = !bright(under[0]);
          return paintOf(f.paint, who, !dark, true).map(c => {
            const letter = C.over(C.seen(c, f.alpha / 100), under[0]);
            if (C.least(letter, under) >= on.enough) return letter;
            // White letters on a light theme become black ones, not the lightest grey that can be read.
            const lab = C.toLab(letter);
            return C.legible(letter, under, Math.hypot(lab[1], lab[2]) < 0.03 ? 9 : on.enough);
          });
        };
        const fade = !plain && isPaint(f.paint) && f.paint.fade;
        const decl = ['font-size: ' + letters(f.size, most), 'font-weight: ' + f.weight, 'line-height: ' + round(clamp(f.line, 112, 150) / 100)];
        if (fade) {
          decl.push('background: ' + put(paints, who => 'linear-gradient(' + round((f.paint.angle || 0) + 90) + 'deg, ' + shades(who).map(C.css).join(', ') + ')'),
            '-webkit-background-clip: text', 'background-clip: text', 'color: transparent');
        } else decl.push('color: ' + put(paints, who => { const all = shades(who); return C.css(all[all.length >> 1]); }));
        decl.push('font-family: ' + fonts(f.font || card.text.face.font));
        if (f.italic) decl.push('font-style: italic');
        if (f.upper) decl.push('text-transform: uppercase');
        if (f.spacing) decl.push('letter-spacing: ' + len(clamp(f.spacing, -2, 4)));
        if (f.width !== 100) decl.push('font-stretch: ' + round(f.width) + '%');
        const around = fade ? [] : shadowsOf(f, shades, on);
        if (around.length) decl.push('text-shadow: ' + around.join(', '));
        rule(sel, decl);
      }
      // Outline, shadow and glow of letters. Only where they set the letters off: their colour is further away from the
      // letters than from what is behind them. A black shadow around letters on a light theme would be a blot.
      function shadowsOf(f, shades, on) {
        const out = [];
        const add = (p, alpha, sizes) => {
          const paint = put([p, f.paint].concat(on.paints), who => {
            const c = paintOf(p, who, false)[0];
            return C.css(C.ratio(shades(who)[0], c) > C.ratio(on.of(who)[0], c) ? C.seen(c, alpha) : NONE);
          });
          for (const s of sizes) out.push(s + ' ' + paint);
        };
        if (f.outline >= 1) {
          const w = 'clamp(.6px, ' + round(f.outline) + ' * var(--u), 1.4px)', back = 'calc(-1 * ' + w + ')';
          add(f.outlinePaint, 1, [w + ' 0 0', back + ' 0 0', '0 ' + w + ' 0', '0 ' + back + ' 0']);
        }
        if (f.shadow.alpha) add(f.shadow.paint, f.shadow.alpha / 100, [[len(f.shadow.x), len(f.shadow.y), len(f.shadow.blur, 4)].join(' ')]);
        if (f.glow.size && f.glow.power) {
          const p = f.glow.paint;
          out.push('0 0 ' + len(f.glow.size, 7) + ' ' + put([p], who => C.css(C.seen(paintOf(p, who, light)[0], Math.min(0.8, f.glow.power / 125)))));
        }
        return out;
      }

      const beside = plan === 'side' || plan === 'over';
      const frame = box(' .box', frameBox, list, 18);
      const head = oneLine ? frame : box(' .meta', headBox, frame, 14);
      const body = oneLine ? frame : box(' .text', bodyBox, frame, 18);

      // The arrangement.
      rule(' .box', ['max-width: ' + (beside && card.avatar.out ? 'calc(' : '') + clamp(design.flow.width, 80, 100) + '%' + (beside && card.avatar.out ? ' - ' + len(card.avatar.size + card.avatar.gap, 44) + ')' : '')]
        .concat((card.frame.fit === 'wide' && card.frame.on) || (plan === 'columns' && card.nameWidth) ? ['flex: 1 1 0'] : []));
      const gap = len(card.partGap, 8);
      rule(' .meta', ['gap: ' + (card.partGap ? 'max(3px, ' + gap + ')' : '4px')]);
      if (plan === 'columns') {
        rule(' .in', ['display: flex', 'flex-wrap: wrap', 'align-items: ' + (card.nameMiddle ? 'center' : 'baseline')]);
        rule(' .meta', ['flex: 0 0 ' + (card.nameWidth ? clamp(card.nameWidth, 20, 38) + '%' : 'auto'), 'max-width: 42%', 'justify-content: flex-end', 'margin-right: ' + len(card.partGap + 4, 8)]);
        rule(' .text', ['flex: 1 1 0']);
        rule(' .above', ['flex: 0 0 100%']);
      } else if (oneLine) {
        rule(' .meta', ['display: inline-flex', 'vertical-align: top', 'max-width: 100%', 'margin-right: ' + (card.partGap ? 'max(4px, ' + gap + ')' : '4px')]);
      } else {
        rule(' .text', ['display: block'].concat(card.bodyGap > 0 ? ['margin-top: ' + len(card.bodyGap, 6)] : [])
          .concat(card.bubble.on && card.bubble.fit === 'hug' ? ['width: -webkit-fit-content', 'width: fit-content', 'max-width: 100%'] : []));
      }
      if (card.lines !== 'start' && plan !== 'columns') {
        const end = card.lines === 'end';
        rule(' .in', ['text-align: ' + (end ? 'right' : 'center')]);
        if (!oneLine) rule(' .meta', ['justify-content: ' + (end ? 'flex-end' : 'center')]);
      }

      // The parts.
      const label = (sel, l, under, most, plain) => {
        const on = box(sel, firm(l.tag, under, light, on => reads([l.face], on)), under, 14);
        const boxed = l.cell.on ? filled(l.cell, on, light) : on;
        face(sel, l.face, boxed, most, plain || l.tag.on || l.cell.on);
        if (l.tag.on) rule(sel, ['flex: none', 'max-width: 100%']);
      };
      label(' .name', card.name, head, 1.3);
      label(' .time', card.time, head, 1);
      label(' .kind', card.title, head, 1.2);
      label(' .value', card.value, head, 1.25);
      label(' .above', card.title, frame, 1.2);
      label(' .text .kind, .' + cls + ' .text .value', card.title, body, 1.2);
      label(' .text', Object.assign({}, card.text, { tag: { on: false } }), body, 1.5, true);
      const cell = card.text.cell;
      if (cell.on) {
        // A strip behind every line of the text.
        const strip = put([cell.paint], who => { const all = coats(cell.paint, cell.alpha, who, light); return C.css(all[all.length >> 1]); });
        rule(' .words', ['background: ' + strip, '-webkit-box-decoration-break: clone', 'box-decoration-break: clone', 'padding: ' + len(cell.padY, 3) + ' ' + len(cell.padX, 8), 'border-radius: ' + len(cell.radius, 8)]);
        rule(' .text', ['line-height: 1.6']);
      }
      const marks = (sel, mark) => {
        const size = round(clamp(mark.size / 100, 0.8, 1.4) * 1.08);
        rule(sel, ['width: ' + size + 'em', 'height: ' + size + 'em', 'font-size: ' + letters(card.name.face.size, 1.3)]);
        if (mark.ink === 'dot') {
          rule(sel, ['transform: scale(.5)', 'border-radius: 50%', 'background: ' + put([mark.paint], who => C.css(paintOf(mark.paint, who, light)[0]))]);
          rule(sel + ' .mark', ['display: none']);
        }
      };
      marks(' .platform-icon', card.icon);
      marks(' .badge', card.badge);

      const a = card.avatar;
      const size = beside ? 'clamp(16px, ' + round(a.size) + ' * var(--u), 36px)' : 'clamp(1.2em, ' + round(a.size) + ' * var(--u), 1.8em)';
      const shape = { circle: ['border-radius: 50%'], round: ['border-radius: 24%'], square: ['border-radius: 0'], hexagon: ['border-radius: 0', 'clip-path: polygon(50% 0, 100% 25%, 100% 75%, 50% 100%, 0 75%, 0 25%)'] };
      rule(' .avatar', ['width: ' + size, 'height: ' + size, 'background: ' + put(['user'], who => C.css(soft(who.color, 'disc')))]
        .concat(shape[a.shape], a.border ? ['box-shadow: 0 0 0 clamp(1px, ' + round(a.border) + ' * var(--u), 2px) ' + put([a.borderPaint], who => C.css(paintOf(a.borderPaint, who, light)[0]))] : [])
        .concat(beside ? ['align-self: ' + (a.low ? 'flex-end' : 'flex-start')] : [])
        .concat(beside && !a.low && !a.out && a.y > 0 ? ['margin-top: ' + len(a.y, 8)] : []));

      if (beside) rule(' .avatar-letter', ['font-size: calc(' + size + ' * .42)']);
      if (beside) rule(a.out ? '' : ' .box', ['gap: max(5px, ' + len(a.gap, 10) + ')']);

      const es = clamp(card.emote.size / 100, 1.2, 2.4), alone = clamp(card.emote.alone / 100, 1.6, 4.5);
      rule(' .emote:not(.big)', ['height: ' + es + 'em']);
      rule(' .emote.emoji', ['height: ' + round(Math.min(es * 0.78, 1.6)) + 'em']);
      rule('.big-emotes .emote:not(.big)', ['height: ' + alone + 'em']);
      if (card.replySize !== 80) rule(' .reply', ['font-size: ' + round(clamp(card.replySize, 70, 100) / 100) + 'em']);

      sheetEl.append(css.join('\n') + '\n');
      return { cls, card, slots };
    }
    function lookFor(line) {
      const held = design.special.map((r, i) => (holds(r, line) ? i : -1)).filter(i => i >= 0);
      const key = held.join();
      let look = looks.get(key);
      if (!look) looks.set(key, look = makeLook(held.reduce((card, i) => merge(card, design.special[i].card), design.card), looks.size));
      return look;
    }

    // ---------------------------------------------------------------- one row
    // Where a row stands: like on stream, except that what alternates there goes by the message here, too.
    function toEnd(card, who) {
      const { align, mirror } = design.flow;
      const stand = card.stand === 'flow' ? align : card.stand;
      const end = stand === 'end' || (stand === 'sides' && who.person % 2 === 1) || (stand === 'zigzag' && who.number % 2 === 1);
      return { center: stand === 'center', end: stand !== 'center' && end !== mirror };
    }
    function dress(row, m, ctx) {
      const line = lineOf(m, ctx);
      const look = lookFor(line), card = look.card;
      if (!numbers.has(m)) numbers.set(m, written++);
      const user = m.user || {};
      const platform = PLATFORMS[m.platform] || PLATFORMS.twitch;
      const event = (ctx.event && C.parse(ctx.event.color)) || (ctx.mention ? mention : platform);
      const who = { color: C.parse(user.color) || NOBODY, platform, event, person: people(m), number: numbers.get(m) };

      // Its colours, remembered: people write more than once.
      const key = [look.cls, user.color, m.platform, C.css(event), who.person % palettes.person, who.number % palettes.message].join();
      let vars = rows.get(key);
      if (vars === undefined) {
        vars = look.slots.map((css, i) => '--i' + i + ':' + css(who)).join(';');
        if (rows.size > 800) rows.delete(rows.keys().next().value);
        rows.set(key, vars);
      }
      if (vars) row.style.cssText += ';' + vars;

      const at = toEnd(card, who);
      row.classList.add('dressed', look.cls);
      if (at.center) row.classList.add('to-middle');
      if (at.end) row.classList.add('to-end');
      const old = row.querySelector('.ev-label'), meta = row.querySelector('.meta');
      const label = old ? old.textContent : '';
      if (old) old.remove();
      let text = row.querySelector('.text');
      const inside = span('in');
      const box = span('box');
      const parts = card.parts;
      const half = label.lastIndexOf(' · ');
      const kind = half > 0 ? label.slice(0, half) : label, value = half > 0 ? label.slice(half + 3) : '';

      // What stands next to the name, in the order of the design.
      const has = {
        icon: Array.from(meta.querySelectorAll('.platform-icon, .via')), badges: Array.from(meta.querySelectorAll('.badge')),
        name: Array.from(meta.querySelectorAll('.name')), time: Array.from(meta.querySelectorAll('.time')),
      };
      const beside = card.plan === 'side' || card.plan === 'over';
      const name = has.name[0];
      name.title += ' · ' + has.time[0].textContent;
      if (card.name.before) name.prepend(card.name.before);
      if (card.name.after) name.append(card.name.after);
      meta.textContent = '';
      let said = '';
      // Whoever moderates has to see who wrote it. The streamer's own words may do without, as in a messenger.
      const nameless = !parts.includes('name') && !line.roles.has('streamer');
      for (const part of nameless ? ['name'].concat(parts) : parts) {
        if (part === 'avatar') { if (!beside) meta.append(ctx.avatar(card.avatar.pictures, who.person)); } else if (part === 'space') meta.append(span('space'));
        else if (part === 'title') { if (label) { meta.append(span('kind', card.title.before + (parts.includes('value') ? kind : label) + card.title.after)); said += 'k'; } } else if (part === 'value') {
          if (value) meta.append(span('value', card.value.before + value + card.value.after));
          if (value || !kind) said += 'v';
        } else if (part === 'sign') { if (label) meta.append(span('kind', '★')); } else meta.append(...has[part]);
      }
      // What happened is always said somewhere.
      const titleAt = !label || said.includes('k') ? 'none' : card.titleAt === 'none' && !said ? 'above' : card.titleAt;
      if (titleAt === 'above') inside.append(span('above', card.title.before + (said.includes('v') && value ? kind : label) + card.title.after));
      if (titleAt === 'text' || titleAt === 'amount') {
        if (!text) text = span('text');
        const what = titleAt === 'amount' ? value || kind : said.includes('v') && value ? kind : label;
        text.prepend(span('kind', card.title.before + what + card.title.after), ' ');
      }
      if (meta.firstChild) inside.append(meta);
      if (text) {
        if (card.text.cell.on) {
          const words = span('words');
          words.append(...text.childNodes);
          text.append(words);
        }
        inside.append(text);
      }
      const picture = beside ? ctx.avatar(card.avatar.pictures, who.person) : null;
      if (picture && !card.avatar.out) box.append(picture);
      box.append(inside);
      if (picture && card.avatar.out) row.append(picture);
      row.append(box);
    }

    const seen = list.of(SOMEBODY);
    return {
      dress,
      sized(el, size) {
        const u = size / base;
        el.style.setProperty('--u', round(u) + 'px');
        el.style.setProperty('--row-gap', round(clamp(design.flow.gap * u / 2, 0.5, 6)) + 'px');
        el.style.setProperty('--row-pad', round(clamp(design.flow.pad * u, 6, 10)) + 'px');
        el.style.setProperty('--list', C.css(seen[seen.length >> 1]));
      },
      drop() { sheetEl.remove(); },
    };
  }

  window.DockStyle = { create };
})();
