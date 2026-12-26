// The controls of the style editor. Which part has which controls is written down in parts.js; where a value comes from
// and where it goes is up to the page, through `env`:
//   M                    LookModel.create(…)
//   read(path)           what counts for the messages being edited
//   scope                whose look is edited: '' = everybody's (see model.js)
//   pulled()             path of the setting that the frame in the picture changes, where it could be one of several
//   says(path)           whether only these messages have it like this (a dot shows it, a click takes it back)
//   change(values, key)  { path: value, … }, undefined = as it was. Changes with the same key are one step of "undo"
//   colors()             { accent, second, base, text } of the style
//   usual(path)          the same without what only these messages have
//   first(path)          how the ready style began, undefined = nothing special is said about these messages there;
//                        known: whether it says anything about them
//   settling             a step was taken back just now: what it has turned off closes
//   sayColor(name)       lets a message come that has much of this colour of the style
//   themes()             ready sets of colours of the style; theme(one) takes one
//   zoom                 { get(), set(percent) }: the size of the whole chat; null = not here
//   fonts()              → Promise of [{ name, own }]
//   upload(file)         → Promise of the address of the picture, '' = did not work
//   box()                path of the box that is the background of this style, '' = none
//   kept                 { get(key), set(key, values) }: numbers somebody has set and then turned off or replaced
//   replay()             lets everybody arrive once more in the picture
//   farewell()           lets everybody leave there, and come back
//   open(part)           shows another part
//   folds                a Set: which tiles are open, kept while the page is drawn anew
//   own                  pictures, words and frames of the streamer's own: { list(what), name(one), open(what, one),
//                        turn(what, one, on), add(what) }
// LookControls.draw(list, env) → { el, sync() }: sync() after every change, wherever it came from. Nothing is drawn anew
// by it, so a slider that is being pulled stays under the mouse. It says whether there is anything to see.
//
// Settings are cells, two in a row. What has settings of its own is a tile, four in a row; they open below its row.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const P = window.LookParts;
  const { same } = window.LookModel;
  const t = (key, params) => I18n.t('look.' + key, params);
  const SHOWN_ICON = { avatar: 'face', icon: 'globe', badges: 'shield', name: 'user', time: 'clock' };
  // How far the plate leans for one px of the hand, and which way.
  const PAD_X = 0.5, PAD_Y = -0.5;
  let ids = 0;
  const newId = () => 'lk' + ++ids;
  const clamp = (v, from, to) => Math.max(from, Math.min(to, v));

  // ---------------------------------------------------------------- numbers and their units
  const isSeconds = f => f.unit === 'ms';
  function numberText(f, c, v) {
    if (typeof v === 'string') return v;
    if (Array.isArray(v)) return v.map(x => I18n.number(x)).join('…');
    if (v === 0 && c.zero) return t(c.zero);
    if (isSeconds(f)) return I18n.number(Math.round(v) / 1000) + ' ' + t('unit.s');
    const n = I18n.number(Math.round(v * 100) / 100);
    return f.unit === '%' ? n + ' %' : f.unit === '°' ? n + '°' : f.unit === 's' ? n + ' ' + t('unit.s') : n;
  }
  // What was typed: a number, "10…20" for "somewhere between", or, where the setting takes one, a formula.
  function numberFrom(f, text) {
    const s = String(text).trim().replace(/−/g, '-');
    const read = x => {
      const n = parseFloat(x.replace(/\s/g, '').replace(',', '.'));
      return Number.isFinite(n) ? clamp(isSeconds(f) ? Math.round(n * 1000) : n, f.min, f.max) : undefined;
    };
    if (f.kind === 'var') {
      const two = /^(-?[\d.,]+)\s*(?:…|\.\.+)\s*(-?[\d.,]+)$/.exec(s);
      if (two) return [read(two[1]), read(two[2])];
      if (s && !/^-?[\d.,]+\s*(%|°|px)?$/.test(s)) return s.slice(0, 200);
    }
    return read(s);
  }

  // ---------------------------------------------------------------- colours
  const HEX = /^#[0-9a-f]{6}$/i;
  function hexOf(text) {
    const s = String(text || '').trim().replace(/^#?/, '#').toLowerCase();
    if (HEX.test(s)) return s;
    return /^#[0-9a-f]{3}$/.test(s) ? '#' + s.slice(1).replace(/./g, '$&$&') : '';
  }
  function toHsv(hex) {
    const [r, g, b] = [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16) / 255);
    const max = Math.max(r, g, b);
    const d = max - Math.min(r, g, b);
    const hue = !d ? 0 : max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
    return [hue * 60, max ? d / max : 0, max];
  }
  function fromHsv(hue, s, v) {
    const part = n => {
      const k = (n + hue / 60) % 6;
      return Math.round(255 * (v - v * s * Math.max(0, Math.min(k, 4 - k, 1)))).toString(16).padStart(2, '0');
    };
    return '#' + part(5) + part(3) + part(1);
  }
  const isLight = hex => {
    const [r, g, b] = [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16));
    return r * 0.299 + g * 0.587 + b * 0.114 > 150;
  };

  // Colours that come from the message, as a picture of what they mean.
  const PEOPLE = 'conic-gradient(#ff8a8a, #ffc46b, #8be28b, #6bc4ff, #c79bff, #ff8a8a)';
  const OF_MESSAGE = {
    user: PEOPLE,
    soft: PEOPLE,
    platform: 'conic-gradient(#ff4e45 0 33.3%, #a970ff 0 66.6%, #53fc18 0)',
    event: 'conic-gradient(#ffd23f 0 33.3%, #ff7ab8 0 66.6%, #5ad1ff 0)',
  };
  const PALE = 'conic-gradient(#ffd9d9, #ffe9cc, #dcf5dc, #d6ebff, #eddcff, #ffd9d9)';
  const DEEP = 'conic-gradient(#5c2626, #54401c, #265026, #1f4260, #46305e, #5c2626)';
  const LINKED = ['accent', 'second', 'base', 'text', 'user', 'soft', 'platform', 'event', 'pale', 'deep'];
  // What can be read on a colour of the style, and on one that comes with the message.
  const ON = { onAccent: 'accent', onSecond: 'second' };
  const ON_MESSAGE = ['onUser', 'onPlatform', 'onEvent'];

  // "accent-15": a colour of the style, 15 % darker; "user+20/40": lighter, and only 40 % of it; "soft~60": the next
  // colour on the wheel, 60° further.
  const TONE = /^([a-z]+)(?:~(\d{1,3}))?([+-]\d{1,3})?(?:\/(\d{1,3}))?$/i;
  function toneOf(ink) {
    const m = HEX.test(ink) ? null : TONE.exec(ink);
    return m ? { name: m[1], turn: Number(m[2] || 0), light: Number(m[3] || 0), seen: Number(m[4] || 100) } : { name: ink, turn: 0, light: 0, seen: 100 };
  }
  const toneText = ({ name, turn, light, seen }) => name + (turn ? '~' + turn : '') + (light ? (light > 0 ? '+' : '') + light : '') + (seen === 100 ? '' : '/' + seen);

  // The engine turns colours and mixes them with white and black in Oklab, so that steps look equally large in every colour.
  function toned(hex, light, turn) {
    if (!light && !turn) return hex;
    const [r, g, b] = [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16) / 255).map(v => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
    const [l, m, s] = [0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b, 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b,
      0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b].map(Math.cbrt);
    const part = Math.abs(light) / 100;
    const bright = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    const L = bright + ((light > 0 ? 1 : 0) - bright) * part;
    const green = (1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s) * (1 - part);
    const blue = (0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s) * (1 - part);
    const by = (turn || 0) * Math.PI / 180;
    const back = strong => {
      const A = (green * Math.cos(by) - blue * Math.sin(by)) * strong;
      const B = (green * Math.sin(by) + blue * Math.cos(by)) * strong;
      const [x, y, z] = [L + 0.3963377774 * A + 0.2158037573 * B, L - 0.1055613458 * A - 0.0638541728 * B, L - 0.0894841775 * A - 1.291485548 * B].map(v => v ** 3);
      return [4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z, -1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z,
        -0.0041960863 * x - 0.7034186147 * y + 1.707614701 * z];
    };
    // Not every colour of the wheel is as strong on a screen: it gets paler until it can be shown.
    let rgb = back(1);
    for (let strong = 0.95; turn && strong > 0 && rgb.some(v => v < -0.002 || v > 1.002); strong -= 0.05) rgb = back(strong);
    return '#' + rgb.map(v => {
      const c = clamp(v, 0, 1);
      return Math.round(255 * (c <= 0.0031308 ? c * 12.92 : 1.055 * c ** (1 / 2.4) - 0.055)).toString(16).padStart(2, '0');
    }).join('');
  }
  function inkCss(ink, colors) {
    if (HEX.test(ink)) return ink;
    const { name, light, turn } = toneOf(ink);
    if (OF_MESSAGE[name]) return light > 25 ? PALE : light < -25 ? DEEP : OF_MESSAGE[name];
    if (name === 'pale') return PALE;
    if (name === 'deep') return DEEP;
    if (ON_MESSAGE.includes(name)) return 'linear-gradient(135deg, #111111 50%, #ffffff 0)';
    if (ON[name]) return isLight(colors[ON[name]]) ? '#111111' : '#ffffff';
    return colors[name] ? toned(colors[name], light, turn) : '#808080';
  }
  const plainInk = (ink, colors) => { const css = inkCss(ink, colors); return HEX.test(css) ? css : '#c79bff'; };
  function paintCss(p, colors) {
    if (typeof p === 'string') return inkCss(p, colors);
    if (p && p.fade) return 'linear-gradient(' + ((p.angle || 0) + 90) + 'deg, ' + p.fade.map(i => plainInk(i, colors)).join(', ') + ')';
    if (p && p.any) {
      const step = 100 / p.any.length;
      return 'linear-gradient(90deg, ' + p.any.map((ink, i) => plainInk(ink, colors) + ' ' + step * i + '% ' + step * (i + 1) + '%').join(', ') + ')';
    }
    return '#808080';
  }
  // What is black or white is called so, wherever that comes from.
  function paintName(p, colors) {
    if (typeof p !== 'string') return p && p.fade ? t('paint.fade') : t('paint.any');
    const css = p[0] === '#' || ON[p] ? inkCss(p, colors).toLowerCase() : '';
    if (css) return /^#f{6}$/.test(css) ? t('ink.white') : css === '#000000' || css === '#111111' ? t('ink.black') : '';
    return t('ink.' + toneOf(p).name);
  }

  // A square for how strong and how light, a bar for the colour, a field for the code.
  function colorField(onPick) {
    let hue = 0, s = 0, v = 1, code = '';
    const spot = h('i');
    const square = h('div.lk-sv', { tabindex: '0', role: 'group', 'aria-label': t('picker.shade') }, spot);
    const bar = h('input.lk-hue', { type: 'range', min: '0', max: '359', step: '1', 'aria-label': t('picker.hue') });
    const field = h('input.input.small.mono.lk-hex', { type: 'text', maxlength: '9', spellcheck: 'false', autocomplete: 'off', 'aria-label': t('picker.code') });
    const paint = () => {
      square.style.setProperty('--hue', fromHsv(hue, 1, 1));
      spot.style.left = s * 100 + '%';
      spot.style.top = (1 - v) * 100 + '%';
      spot.style.background = fromHsv(hue, s, v);
      bar.value = String(Math.round(hue));
    };
    const pick = () => {
      code = fromHsv(hue, s, v);
      field.value = code;
      paint();
      onPick(code);
    };
    const at = e => {
      const r = square.getBoundingClientRect();
      s = clamp((e.clientX - r.left) / r.width, 0, 1);
      v = 1 - clamp((e.clientY - r.top) / r.height, 0, 1);
      pick();
    };
    square.addEventListener('pointerdown', e => {
      if (e.button) return;
      e.preventDefault();
      square.setPointerCapture(e.pointerId);
      square.focus({ preventScroll: true });
      at(e);
    });
    square.addEventListener('pointermove', e => { if (square.hasPointerCapture(e.pointerId)) at(e); });
    square.addEventListener('keydown', e => {
      const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[e.key];
      if (!by) return;
      e.preventDefault();
      const step = e.shiftKey ? 0.1 : 0.02;
      s = clamp(s + by[0] * step, 0, 1);
      v = clamp(v + by[1] * step, 0, 1);
      pick();
    });
    bar.addEventListener('input', () => {
      hue = Number(bar.value);
      if (s < 0.05) s = 0.75; // a grey has no colour to turn: give it one, or nothing would seem to happen
      if (v < 0.15) v = 0.85;
      pick();
    });
    field.addEventListener('input', () => {
      const hex = hexOf(field.value);
      if (!hex || hex.length > field.value.trim().replace(/^#?/, '#').length + 3) return;
      code = hex;
      [hue, s, v] = toHsv(hex);
      paint();
      onPick(hex);
    });
    field.addEventListener('blur', () => { field.value = code; });
    return {
      el: h('div.lk-color', [square, h('div.lk-color-row', [bar, field])]),
      // Shows this colour. The place on the square stays when it says the same (black and white have no hue of their own).
      set(hex) {
        if (hex === code) return;
        code = hex;
        const next = toHsv(hex);
        if (next[1] > 0 && next[2] > 0) hue = next[0];
        s = next[1];
        v = next[2];
        if (document.activeElement !== field) field.value = hex;
        paint();
      },
    };
  }

  const swatch = (css, attrs, more) => h('button.lk-dot' + (more || ''), Object.assign({ type: 'button' }, attrs), h('i', { style: 'background:' + css }));

  const MAIN = ['accent', 'second', 'base', 'text'];
  // One colour, a gradient or several to choose from. get() → the paint, set(paint). First the four colours of the style,
  // then any other, then those that come with the message. Nothing comes or goes while a colour is being pulled.
  function paintPicker(get, set, env) {
    const inksOf = p => (typeof p === 'string' ? [p] : (p && (p.fade || p.any)) || ['#ffffff']);
    const kindOf = p => (typeof p === 'string' ? 'one' : p && p.fade ? 'fade' : 'any');
    const kept = {}; // what the other tabs held, so that looking around loses nothing
    let at = 0;
    const el = h('div.lk-paint');
    const tabs = h('div.seg.block.small.lk-tabs', { role: 'radiogroup', 'aria-label': t('picker.kind') });
    const kinds = {};
    for (const k of ['one', 'fade', 'any']) {
      kinds[k] = h('button', { type: 'button', role: 'radio', text: t('paint.' + k), on: { click: () => turn(k) } });
      tabs.appendChild(kinds[k]);
    }
    const stops = h('div.lk-stops', { role: 'group', 'aria-label': t('picker.stops') });
    const main = h('div.lk-colors', { role: 'group', 'aria-label': t('picker.main') });
    const links = h('div.lk-links', { role: 'group', 'aria-label': t('picker.links') });
    let rare = ''; // a colour hardly anybody needs: it is offered where it was in use
    const field = colorField(hex => put(hex));
    // A colour of the style stays one while it gets lighter or darker: it goes along when the style changes its colours.
    const tone = KIND.slider({ kind: 'slider', label: 'tone', soft: [-60, 60], zero: 'tone.same' }, env, {
      field: { kind: 'number', min: -100, max: 100, step: 5, unit: '%' },
      read: () => toneOf(inksOf(get())[at]).light,
      write: light => put(toneText(Object.assign(toneOf(inksOf(get())[at]), { light }))),
    });
    const hueTurn = KIND.slider({ kind: 'slider', label: 'hueTurn', soft: [0, 359], zero: 'tone.same' }, env, {
      field: { kind: 'number', min: 0, max: 359, step: 5, unit: '°' },
      read: () => toneOf(inksOf(get())[at]).turn,
      write: turn => put(toneText(Object.assign(toneOf(inksOf(get())[at]), { turn: Math.round(turn) }))),
    });
    const extra = h('div');
    let extraOf = '';
    let extras = null;

    function turn(kind) {
      const p = get();
      if (kindOf(p) === kind) return;
      kept[kindOf(p)] = p;
      const first = inksOf(p)[at] || inksOf(p)[0];
      const other = first === 'accent' ? 'second' : 'accent';
      at = 0;
      set(kept[kind] || (kind === 'one' ? first : kind === 'fade' ? { fade: [first, other], angle: 0 } : { any: [first, other], by: 'message' }));
    }
    function put(ink) {
      const p = get();
      if (typeof p === 'string') { set(ink); return; }
      const list = inksOf(p).slice();
      list[at] = ink;
      set(Object.assign({}, p, p.fade ? { fade: list } : { any: list }));
    }
    function many(change) {
      const p = get();
      const list = change(inksOf(p).slice());
      set(Object.assign({}, p, p.fade ? { fade: list } : { any: list }));
    }
    // The settings of a gradient or of a choice, with the same controls as everything else.
    function drawExtra(kind) {
      extra.textContent = '';
      extras = null;
      if (kind === 'one') return;
      const sub = {
        field: path => ({
          angle: { kind: 'number', min: 0, max: 360, step: 5, unit: '°' },
          run: { kind: 'number', min: -2, max: 2, step: 0.05, unit: '' },
          over: { kind: 'pick' }, by: { kind: 'pick' },
        }[path]),
      };
      const inner = Object.assign({}, env, {
        M: sub,
        read: path => { const p = get(); return p && p[path] !== undefined ? p[path] : { angle: 0, run: 0, over: 'all', by: 'message' }[path]; },
        says: () => false,
        scoped: false,
        change: values => set(Object.assign({}, get(), values)),
      });
      const names = (key, list) => list.map(v => [v, key + '.' + v]);
      extras = draw(kind === 'fade' ? [
        { kind: 'slider', path: 'angle', label: 'angle', soft: [0, 360] },
        { kind: 'slider', path: 'run', label: 'run', soft: [-1, 1], zero: 'run.still' },
        { kind: 'pick', path: 'over', label: 'over', options: names('over', ['all', 'line', 'word', 'letter']) },
      ] : [
        { kind: 'pick', path: 'by', label: 'by', options: names('by', ['message', 'person', 'word', 'key', 'letter']) },
      ], inner);
      extra.appendChild(extras.el);
    }

    function sync() {
      const p = get();
      const colors = env.colors();
      const kind = kindOf(p);
      const inks = inksOf(p);
      at = clamp(at, 0, inks.length - 1);
      for (const k in kinds) kinds[k].setAttribute('aria-checked', String(k === kind));
      stops.hidden = kind === 'one';
      stops.textContent = '';
      if (kind !== 'one') {
        inks.forEach((ink, i) => {
          stops.appendChild(swatch(inkCss(ink, colors), { 'aria-pressed': String(i === at), 'aria-label': t('picker.stop', { n: i + 1 }),
            on: { click: () => { at = i; sync(); } } }));
        });
        if (inks.length < 6) {
          stops.appendChild(h('button.btn.small.icon.ghost', { type: 'button', title: t('picker.add'), 'aria-label': t('picker.add'),
            on: { click: () => { at = inks.length; many(list => list.concat([list[list.length - 1]])); } } }, icon('plus', 16)));
        }
        if (inks.length > 2) {
          stops.appendChild(h('button.btn.small.icon.ghost', { type: 'button', title: t('picker.remove'), 'aria-label': t('picker.remove'),
            on: { click: () => many(list => list.filter((x, i) => i !== at)) } }, icon('minus', 16)));
        }
      }
      const named = toneOf(inks[at]).name;
      if (!LINKED.includes(named) && !HEX.test(named)) rare = named;
      const link = (ink, kind) => h(kind, { type: 'button', 'aria-pressed': String(named === ink), on: { click: () => put(ink) } },
        [h('i', { style: 'background:' + inkCss(ink, colors) }), h('span', { text: t('ink.' + ink) })]);
      for (const [box, list, kind] of [[main, MAIN, 'button.lk-main-color'], [links, LINKED.filter(x => !MAIN.includes(x)).concat(rare || []), 'button.lk-link']]) {
        const held = Array.from(box.children).indexOf(document.activeElement);
        box.textContent = '';
        for (const ink of list) box.appendChild(link(ink, kind));
        if (held >= 0 && box.children[held]) box.children[held].focus({ preventScroll: true });
      }
      // Nothing to turn in what is black or white by itself, or a colour of its own.
      for (const [one, off] of [[tone, HEX.test(named)], [hueTurn, HEX.test(named) || /^on[A-Z]/.test(named)]]) {
        one.sync();
        one.el.classList.toggle('off', off);
        for (const input of one.el.querySelectorAll('input')) input.disabled = off;
      }
      field.set(plainInk(inks[at], colors));
      field.el.classList.toggle('dim', !HEX.test(inks[at]));
      if (extraOf !== kind) { extraOf = kind; drawExtra(kind); }
      if (extras) extras.sync();
    }
    el.append(tabs, stops, main, field.el, h('p.lk-paint-of', { text: t('picker.links') }), links, h('div.lk-cells', [tone.el, hueTurn.el]), extra);
    sync();
    return { el, sync };
  }

  // ---------------------------------------------------------------- the frame of a control
  // A cell with the name of a setting and what it is set to. `line`: over the whole width; `tall`: that, with the control
  // below the name. `path` puts the dot in front of what only these messages have.
  function row(c, env, control, more) {
    const o = more || {};
    const name = h(o.id ? 'label.lk-label' : 'span.lk-label', o.id ? { for: o.id } : {}, h('span', { text: t(c.label) }));
    const back = h('button.lk-own', { type: 'button', hidden: true, title: t('own'), 'aria-label': t('own') });
    const tell = c.tell ? h('p.hint.lk-tell', { text: t(c.tell) }) : null;
    const el = h('div.lk-row' + (o.tall ? '.tall' : '.lk-cell') + (o.kind ? '.' + o.kind : '') + (o.line || (tell && !o.tall) ? '.line' : ''), [back, name, control, tell]);
    if (c.bare) name.hidden = true;
    if (o.menu || c.path) Api.menuOn(el, () => (o.menu || []).concat(c.path && !o.elsewhere ? toFirst(c, env) : []));
    if (c.path) {
      back.addEventListener('click', () => env.change({ [c.path]: undefined }, ''));
      name.addEventListener('dblclick', () => env.change({ [c.path]: undefined }, ''));
    }
    return { el, name, own() { back.hidden = !(c.path && env.scoped && env.says(c.path)); } };
  }
  // The way back of one setting: to how the style has it.
  function toFirst(c, env) {
    const paths = [c.path, c.down].filter(Boolean);
    const first = path => (env.first ? env.first(path) : undefined);
    const now = path => env.read(path);
    const was = path => { const v = first(path); return v === undefined ? env.usual(path) : v; };
    const f = env.M.field(c.path);
    const v = was(c.path);
    return { label: I18n.t('common.reset'), icon: 'refresh', disabled: paths.every(path => same(plain(now(path)), plain(was(path)))),
      hint: f && typeof v === 'number' && c.kind === 'slider' ? numberText(f, c, v) : '', run: () => env.change(Object.fromEntries(paths.map(path => [path, first(path)])), '') };
  }
  // Escape closes what is open, and only that.
  function escapes(el, button, close) {
    for (const x of [el, button]) x.addEventListener('keydown', e => {
      if (e.key !== 'Escape' || e.defaultPrevented || button.getAttribute('aria-expanded') !== 'true') return;
      e.preventDefault();
      e.stopPropagation();
      close();
      button.focus({ preventScroll: true });
    });
  }
  // What is pressed stays under the mouse while something above it closes.
  function steady(el, run) {
    const before = el.getBoundingClientRect().top;
    run();
    const moved = el.getBoundingClientRect().top - before;
    if (moved) window.scrollBy(0, moved);
  }
  // A cell that opens something below its row: `make()` → { el, sync, focus }. `shelf`: where only one is open at a time.
  function unfolding(button, make, shelf) {
    const below = h('div.lk-unfold', { hidden: true });
    let one = null;
    button.setAttribute('aria-expanded', 'false');
    function turn(open) {
      below.hidden = !open;
      button.setAttribute('aria-expanded', String(open));
    }
    button.addEventListener('click', () => {
      const open = below.hidden;
      steady(button, () => {
        if (open && shelf) shelf.open(null, below);
        turn(open);
      });
      if (!open) return;
      if (!one) { one = make(); below.appendChild(one.el); } else one.sync();
      if (one.focus) one.focus();
      reveal(below, button);
    });
    escapes(below, button, () => turn(false));
    return { below, isOpen: () => button.getAttribute('aria-expanded') === 'true', close: () => turn(false), sync() { if (one && !below.hidden) one.sync(); } };
  }
  const foldKey = c => c.label + ' ' + (c.on ? c.on.path || c.on.any[0] : (c.items.find(i => i.path) || {}).path);
  // What has opened below the edge of the window is brought into it, as far as what opened it stays in sight.
  function reveal(el, from) {
    requestAnimationFrame(() => {
      if (!el.isConnected || el.hidden) return;
      const r = el.getBoundingClientRect();
      const top = document.querySelector('.lk-top');
      const under = top && top.contains(document.querySelector('.lk-stage')) ? top.getBoundingClientRect().bottom : 0;
      const by = Math.min(r.bottom - window.innerHeight + 10, from.getBoundingClientRect().top - under - 10);
      if (by > 0 && window.innerHeight - r.top < Math.min(r.height, 150)) window.scrollBy({ top: by, behavior: 'smooth' });
    });
  }

  const KIND = {
    slider(c, env, io) {
      const f = (io && io.field) || env.M.field(c.path) || { min: c.soft[0], max: c.soft[1], step: 1, unit: '' };
      const read = (io && io.read) || (() => env.read(c.path));
      const write = (io && io.write) || (v => env.change({ [c.path]: v }, c.path));
      const id = newId();
      const step = f.step || 1;
      // With Shift a slider goes by hundredths, as slowly as the hand wants.
      const tiny = f.fine || (step >= 5 ? step / 10 : 0.01);
      const tidy = v => clamp(Math.round(v * 1000) / 1000, f.min, f.max);
      const range = h('input', { type: 'range', id, step: 'any', title: t('slider.fine') });
      const num = h('input.lk-num', { type: 'text', autocomplete: 'off', spellcheck: 'false', 'aria-label': t(c.label) });
      const r = row(c, env, h('div.lk-slide', [num, h('div.range', range)]), { id, kind: 'slides', elsewhere: !!(io && (io.read || io.write)),
        menu: [{ label: t('menu.number'), icon: 'edit', run: () => num.focus() }] });
      let shown;
      const sync = () => {
        const v = read();
        r.own();
        if (v === shown || (document.activeElement === num && num.dataset.typing)) return;
        shown = v;
        const plain = typeof v === 'number';
        const middle = Array.isArray(v) ? (v[0] + v[1]) / 2 : 0;
        const value = plain ? v : middle;
        range.min = String(Math.min(c.soft[0], plain ? Math.floor(v) : c.soft[0]));
        range.max = String(Math.max(c.soft[1], plain ? Math.ceil(v) : c.soft[1]));
        range.value = String(value);
        const from = Number(range.min), to = Number(range.max);
        // One that goes both ways is filled from its middle.
        const share = x => (to > from ? clamp((x - from) / (to - from), 0, 1) * 100 : 0);
        const start = c.soft[0] < 0 && c.soft[1] > 0 ? share(0) : 0;
        range.style.setProperty('--f', Math.min(start, share(value)) + '%');
        range.style.setProperty('--p', Math.max(start, share(value)) + '%');
        r.el.classList.toggle('formula', !plain);
        num.value = numberText(f, c, v);
        num.style.width = clamp(num.value.length * 8.4 + 16, 34, 118) + 'px';
      };
      // From the first Shift until it is let go the slider follows the way of the hand, not its place: else the value would jump.
      let hold = null;
      const follow = e => {
        if (!e.shiftKey && !hold) return;
        if (!hold || hold.fine !== e.shiftKey) hold = { x: e.clientX, v: Number(range.value), fine: e.shiftKey };
        const wide = Math.max(1, range.clientWidth);
        const by = (e.clientX - hold.x) * (hold.fine ? tiny : (Number(range.max) - Number(range.min)) / wide);
        const v = hold.fine ? tidy(Math.round((hold.v + by) / tiny) * tiny) : tidy(Math.round((hold.v + by) / step) * step);
        if (e.clientX !== hold.x && v !== read()) write(v);
      };
      range.addEventListener('pointerdown', e => {
        if (e.button) return;
        hold = null;
        if (e.shiftKey) follow(e);
        const end = () => { window.removeEventListener('pointermove', follow); hold = null; shown = undefined; sync(); };
        window.addEventListener('pointermove', follow);
        window.addEventListener('pointerup', end, { once: true });
        window.addEventListener('pointercancel', end, { once: true });
      });
      range.addEventListener('input', () => {
        if (hold) { shown = undefined; sync(); return; }
        write(tidy(Math.round(Number(range.value) / step) * step));
      });
      range.addEventListener('keydown', e => {
        const by = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1, PageUp: 10, PageDown: -10 }[e.key];
        if (!by) return;
        e.preventDefault();
        write(tidy(clamp(Number(range.value) + by * (e.shiftKey ? tiny : step), Number(range.min), Number(range.max))));
      });
      num.addEventListener('focus', () => {
        const v = read();
        num.dataset.typing = '1';
        num.value = typeof v === 'number' ? String(isSeconds(f) ? v / 1000 : v) : Array.isArray(v) ? v.join('…') : String(v);
        num.select();
      });
      const typed = () => {
        if (!num.dataset.typing) return;
        delete num.dataset.typing;
        const v = numberFrom(f, num.value);
        shown = undefined;
        if (v !== undefined && !same(v, read())) write(v);
        sync();
      };
      num.addEventListener('blur', typed);
      num.addEventListener('keydown', e => {
        if (e.key === 'Enter') { e.preventDefault(); typed(); num.blur(); return; }
        if (e.key === 'Escape') { e.stopPropagation(); delete num.dataset.typing; shown = undefined; sync(); num.blur(); return; }
        const by = { ArrowUp: 1, ArrowDown: -1 }[e.key];
        if (!by || typeof read() !== 'number') return;
        e.preventDefault();
        delete num.dataset.typing;
        write(tidy(read() + by * (e.shiftKey ? tiny : step)));
      });
      return { el: r.el, sync };
    },

    weight(c, env) { return KIND.slider(Object.assign({ soft: [300, 900] }, c), env); },

    switch(c, env, io) {
      const id = newId();
      const read = (io && io.read) || (() => env.read(c.path));
      const write = (io && io.write) || (v => env.change({ [c.path]: v }, ''));
      const input = h('input.switch', { type: 'checkbox', id });
      const r = row(c, env, input, { id, kind: 'switches' });
      input.addEventListener('change', () => write(input.checked));
      return { el: r.el, sync() { input.checked = !!read(); r.own(); } };
    },

    pick(c, env, io) {
      const alike = c.same || {};
      const read = (io && io.read) || (() => { const v = env.read(c.path); return v in alike ? alike[v] : v; });
      const write = (io && io.write) || (v => env.change(Object.assign({ [c.path]: v }, c.with && c.with(v, env.read)), ''));
      if (c.tiles) return tiles(c, env, read, write);
      const short = c.options.length <= 3 && c.options.reduce((n, o) => n + t(o[1]).length, 0) <= 22;
      if (short) {
        const buttons = c.options.map(([v, key]) => h('button', { type: 'button', role: 'radio', text: t(key), on: { click: () => write(v) } }));
        const r = row(c, env, h('div.seg.small', { role: 'radiogroup', 'aria-label': t(c.label) }, buttons), { line: true, kind: 'segs' });
        return { el: r.el, sync() {
          const v = read();
          buttons.forEach((b, i) => b.setAttribute('aria-checked', String(c.options[i][0] === v)));
          r.own();
        } };
      }
      const text = h('span.ellipsis');
      const button = h('button.lk-value', { type: 'button', 'aria-haspopup': 'menu' }, [text, icon('chevron-down', 14)]);
      const r = row(c, env, button, { kind: 'opens' });
      button.addEventListener('click', () => {
        const v = read();
        Api.menu(button, c.options.map(([value, key]) => ({ label: t(key), checked: value === v, run: () => write(value) })),
          { align: 'end', label: t(c.label) });
      });
      return { el: r.el, sync() {
        const now = c.options.find(o => o[0] === read());
        text.textContent = now ? t(now[1]) : '—';
        button.setAttribute('aria-label', t(c.label) + ': ' + text.textContent);
        r.own();
      } };
    },

    paint(c, env, io, shelf) {
      const read = (io && io.read) || (() => env.read(c.path));
      const write = (io && io.write) || (v => env.change({ [c.path]: v }, c.path));
      const chip = h('i');
      const text = h('span.ellipsis');
      const button = h('button.lk-value.lk-swatch', { type: 'button' }, [text, chip]);
      const r = row(c, env, button, { kind: 'opens' });
      const fold = unfolding(button, () => paintPicker(read, write, env), shelf);
      return { el: r.el, below: fold.below, isOpen: fold.isOpen, close: fold.close, sync() {
        const p = read();
        const css = paintCss(p, env.colors());
        chip.style.background = css;
        text.textContent = paintName(p, env.colors()) || String(p).toUpperCase();
        button.setAttribute('aria-label', t(c.label) + ': ' + text.textContent);
        r.own();
        fold.sync();
      } };
    },

    // Any number of several choices.
    several(c, env) {
      const list = () => env.read(c.path) || [];
      const buttons = c.options.map(([v, key]) => h('button.lk-chip', { type: 'button', text: t(key), on: { click: () => {
        const on = !list().includes(v);
        env.change({ [c.path]: c.options.map(o => o[0]).filter(x => (x === v ? on : list().includes(x))) }, '');
      } } }));
      const r = row(c, env, h('div.lk-chips', { role: 'group', 'aria-label': t(c.label) }, buttons), { tall: true });
      return { el: r.el, sync() {
        buttons.forEach((b, i) => b.setAttribute('aria-pressed', String(list().includes(c.options[i][0]))));
        r.own();
      } };
    },

    // Words or names, one after another with commas.
    wordList(c, env) {
      const id = newId();
      const input = h('input.input.small', { type: 'text', id, maxlength: '1000', autocomplete: 'off', spellcheck: 'false', placeholder: c.hint ? t(c.hint) : '' });
      const r = row(c, env, input, { id, tall: true });
      const typed = () => input.value.split(',').map(x => x.trim()).filter(Boolean);
      input.addEventListener('input', () => env.change({ [c.path]: typed() }, c.path));
      return { el: r.el, sync() {
        const list = env.read(c.path) || [];
        if (document.activeElement !== input && !same(typed(), list)) input.value = list.join(', ');
        r.own();
      } };
    },

    words(c, env) {
      const id = newId();
      const input = h(c.area ? 'textarea.textarea.lk-area' : 'input.input.small', { id, maxlength: String(c.max || 200), autocomplete: 'off', spellcheck: 'false' });
      if (!c.area) input.type = 'text';
      const r = row(c, env, input, { id, tall: true });
      input.addEventListener('input', () => env.change({ [c.path]: input.value }, c.path));
      return { el: r.el, sync() {
        const v = env.read(c.path) || '';
        if (input.value !== v) input.value = v;
        r.own();
      } };
    },

    font(c, env, io, shelf) {
      const text = h('span.ellipsis');
      const button = h('button.lk-value', { type: 'button' }, [text, icon('chevron-down', 14)]);
      const r = row(c, env, button, { kind: 'opens' });
      const fold = unfolding(button, () => fontList(c, env), shelf);
      return { el: r.el, below: fold.below, isOpen: fold.isOpen, close: fold.close, sync() {
        const v = env.read(c.path) || '';
        const name = v.split(',')[0].trim();
        text.textContent = name || t('font.usual');
        text.style.fontFamily = name ? '"' + name.replace(/["\\]/g, '') + '", var(--font)' : '';
        button.setAttribute('aria-label', t(c.label) + ': ' + text.textContent);
        r.own();
        fold.sync();
      } };
    },

    // One font for everything that is written.
    fonts(c, env, io, shelf) {
      const all = ['text', 'name', 'time', 'title', 'value'].map(p => 'card.' + p + '.face.font');
      return KIND.font(Object.assign({}, c, { path: all[0] }), Object.assign({}, env, {
        change: (values, key) => env.change(Object.fromEntries(all.map(p => [p, values[all[0]]])), key),
      }), io, shelf);
    },

    picture(c, env) {
      const shown = h('span.lk-picture', icon('image', 18));
      const file = h('input', { type: 'file', accept: 'image/png,image/jpeg,image/gif,image/webp', hidden: true });
      const choose = h('button.btn.small', { type: 'button', on: { click: () => file.click() } }, h('span', { text: t('picture.choose') }));
      const none = h('button.btn.small.icon.ghost', { type: 'button', title: t('picture.remove'), 'aria-label': t('picture.remove'),
        on: { click: () => env.change({ [c.path]: '' }, '') } }, icon('close', 16));
      const r = row(c, env, h('div.lk-end', [shown, choose, none, file]), { line: true });
      file.addEventListener('change', async () => {
        const one = file.files && file.files[0];
        file.value = '';
        if (!one) return;
        choose.classList.add('busy');
        const address = await env.upload(one);
        choose.classList.remove('busy');
        if (address) env.change({ [c.path]: address }, '');
      });
      return { el: r.el, sync() {
        const v = env.read(c.path) || '';
        shown.style.backgroundImage = v ? 'url("' + encodeURI(v).replace(/"/g, '%22') + '")' : '';
        shown.classList.toggle('blank', !v);
        none.hidden = !v;
        r.own();
      } };
    },

    // Several pictures, each with a cross to remove it.
    pictures(c, env) {
      const most = () => (env.M.field(c.path) || {}).count || 1;
      const list = () => env.read(c.path) || [];
      const box = h('div.lk-heads');
      const file = h('input', { type: 'file', accept: 'image/png,image/jpeg,image/gif,image/webp', multiple: true, hidden: true });
      const more = h('button.lk-head-add', { type: 'button', title: t('heads.add'), 'aria-label': t('heads.add'), on: { click: () => file.click() } }, icon('plus', 18));
      const r = row(c, env, h('div', [h('p.hint', { text: t(c.hint) }), box, file]), { tall: true });
      let shown;
      const put = values => env.change({ [c.path]: values.length ? values : undefined }, '');
      file.addEventListener('change', async () => {
        const chosen = Array.from(file.files || []).slice(0, most() - list().length);
        file.value = '';
        more.classList.add('busy');
        const added = [];
        for (const one of chosen) {
          const address = await env.upload(one);
          if (address && !added.includes(address) && !list().includes(address)) added.push(address);
        }
        more.classList.remove('busy');
        if (!added.length) return;
        // They stand where the avatars are: without those there would be nothing to see.
        env.change(Object.assign(hasPart(env.read, 'avatar') ? {} : partsWith(env.read, 'avatar', true), { [c.path]: list().concat(added) }), '');
      });
      return { el: r.el, sync() {
        r.own();
        if (shown && same(shown, list())) return;
        shown = list().slice();
        box.textContent = '';
        shown.forEach((address, i) => box.appendChild(h('span.lk-one-head', { style: 'background-image:url("' + encodeURI(address).replace(/"/g, '%22') + '")' },
          h('button', { type: 'button', title: t('heads.remove'), 'aria-label': t('heads.remove') + ' ' + (i + 1), on: { click: () => put(list().filter(x => x !== address)) } }, icon('close', 12)))));
        if (shown.length < most()) box.appendChild(more);
      } };
    },

    // Which corners are the sharp ones: a small box, its corners are the buttons.
    corners(c, env) {
      const NAMES = ['topLeft', 'topRight', 'bottomLeft', 'bottomRight'];
      const box = h('div.lk-corners', { role: 'group', 'aria-label': t(c.label) });
      const buttons = NAMES.map(name => h('button.' + name, { type: 'button', 'aria-label': t('side.' + name), title: t('side.' + name), on: { click: () => {
        const list = env.read(c.path) || [];
        env.change({ [c.path]: list.includes(name) ? list.filter(x => x !== name) : NAMES.filter(x => x === name || list.includes(x)) }, '');
      } } }));
      box.append(...buttons);
      const r = row(c, env, box);
      return { el: r.el, sync() {
        const list = env.read(c.path) || [];
        buttons.forEach((b, i) => b.setAttribute('aria-pressed', String(list.includes(NAMES[i]))));
        r.own();
      } };
    },

    // One of nine places.
    place(c, env) {
      const PLACES = ['topLeft', 'top', 'topRight', 'left', 'center', 'right', 'bottomLeft', 'bottom', 'bottomRight'];
      const buttons = PLACES.map(name => h('button', { type: 'button', role: 'radio', 'aria-label': t('side.' + name), title: t('side.' + name),
        on: { click: () => env.change({ [c.path]: name }, '') } }));
      const r = row(c, env, h('div.lk-place', { role: 'radiogroup', 'aria-label': t(c.label) }, buttons), { line: true });
      return { el: r.el, sync() {
        const v = env.read(c.path);
        buttons.forEach((b, i) => b.setAttribute('aria-checked', String(PLACES[i] === v)));
        r.own();
      } };
    },

    // The four colours everything else is made of, and ready sets of them.
    colors(c, env) {
      const NAMES = MAIN;
      const ready = h('div.lk-themes', { role: 'group', 'aria-label': t('themes') });
      const el = h('div.lk-colors');
      const box = h('div.lk-unfold', { hidden: true });
      let open = '', drawn = '';
      const field = colorField(hex => env.change({ ['colors.' + open]: hex }, 'colors.' + open));
      const tell = h('p.hint');
      box.append(tell, field.el);
      const buttons = NAMES.map(name => {
        const b = h('button.lk-main-color', { type: 'button', 'aria-expanded': 'false', on: { click: () => {
          open = open === name ? '' : name;
          sync();
          if (!open) return;
          // What the colour is for is easier to see on a message that has some of it.
          if (env.sayColor && (name === 'accent' || name === 'second')) env.sayColor(name);
          reveal(box, b);
        } } }, [h('i'), h('span', { text: t('ink.' + name) })]);
        el.appendChild(b);
        escapes(box, b, () => { open = ''; sync(); });
        return b;
      });
      function sync() {
        const colors = env.colors();
        NAMES.forEach((name, i) => {
          buttons[i].firstChild.style.background = colors[name];
          buttons[i].setAttribute('aria-expanded', String(open === name));
        });
        box.hidden = !open;
        if (open) { field.set(colors[open]); tell.textContent = t('colors.' + open); }
        const themes = env.themes ? env.themes() : [];
        ready.hidden = themes.length < 2;
        const told = JSON.stringify([themes, colors]);
        if (told === drawn) return;
        drawn = told;
        const held = Array.from(ready.children).indexOf(document.activeElement);
        ready.textContent = '';
        for (const one of themes) {
          const on = NAMES.every(n => String(one.colors[n]).toLowerCase() === String(colors[n]).toLowerCase()) && !Array.from(ready.children).some(b => b.getAttribute('aria-pressed') === 'true');
          ready.appendChild(h('button.lk-theme', { type: 'button', title: one.name, 'aria-label': one.name, 'aria-pressed': String(on), on: { click: () => env.theme(one) } },
            h('i', { style: 'background:' + themeCss(themes, one) })));
        }
        if (held >= 0 && ready.children[held]) ready.children[held].focus({ preventScroll: true });
      }
      return { el: h('div.lk-block', [ready, el, box]), sync };
    },

    // The size of the whole chat: belongs to the chat in OBS, not to the style.
    zoom(c, env) {
      if (!env.zoom) return null;
      return KIND.slider(c, env, { field: { min: 50, max: 300, step: 5, fine: 1, unit: '%' }, read: env.zoom.get, write: env.zoom.set });
    },

    // A setting of the box this style has behind its messages.
    box(c, env) {
      const at = () => env.box();
      const f = env.M.field('card.frame.' + c.what);
      const r = KIND.slider(c, env, { field: f, read: () => (at() ? env.read(at() + '.' + c.what) : 0), write: v => {
        if (at()) env.change({ [at() + '.' + c.what]: v }, at() + c.what);
        else env.change({ 'card.frame.on': true, ['card.frame.' + c.what]: v }, 'card.frame.' + c.what);
      } });
      return r;
    },

    // What stands next to the name: click to have it, pull to change the order.
    shown(c, env) {
      const path = 'card.parts';
      const parts = () => env.read(path) || [];
      const box = h('div.lk-chips', { role: 'group', 'aria-label': t(c.label) });
      const has = name => hasPart(env.read, name);
      const chips = P.SHOWN.map(name => {
        const b = h('button.lk-chip.pic', { type: 'button', role: 'checkbox', dataset: { name } }, [h('i', { 'aria-hidden': 'true' }, icon('check', 12)), icon(SHOWN_ICON[name], 16), h('span', { text: t('shown.' + name) })]);
        box.appendChild(b);
        return b;
      });
      // As they stand here, so they stand in the line, those that are not shown left out.
      const standing = list => { const order = Array.from(box.children).map(b => b.dataset.name).filter(n => list.includes(n)); return list.map(n => (P.SHOWN.includes(n) ? order.shift() : n)); };
      // The rest of the line (what an event is called, how much) keeps its place among them.
      sortable(box, () => env.change({ [path]: standing(parts()) }, ''), b => toggle(b.dataset.name));
      // Nothing changes its place here when it is turned on or off.
      function toggle(name) {
        const values = partsWith(env.read, name, !has(name));
        env.change(Object.assign(values, { [path]: standing(values[path]) }), '');
      }
      const r = row(Object.assign({ path, bare: true }, c), env, box, { tall: true });
      return { el: r.el, sync() {
        const list = parts();
        for (const b of chips) {
          b.setAttribute('aria-checked', String(has(b.dataset.name)));
          b.title = pointless(env.read, b.dataset.name) ? t('visible.sole') : '';
        }
        // In the order of the line. What is not shown stays where it is.
        const order = list.filter(n => P.SHOWN.includes(n));
        const stand = Array.from(box.children).map(b => b.dataset.name).filter(n => order.includes(n));
        if (!same(order, stand)) {
          const next = order.map(name => chips.find(b => b.dataset.name === name));
          box.append(...Array.from(box.children).map(b => (order.includes(b.dataset.name) ? next.shift() : b)));
        }
        r.own();
      } };
    },

    // `told`: it says what being off means for the rest of the page.
    has(c, env) {
      const one = KIND.switch(Object.assign({}, c, { path: 'card.parts' }), env,
        { read: () => hasPart(env.read, c.value), write: on => env.change(partsWith(env.read, c.value, on), '') });
      if (!c.told) return one;
      const text = h('p.hint.lk-tell');
      one.el.classList.add('line');
      one.el.appendChild(text);
      return { el: one.el, sync() {
        one.sync();
        const yes = hasPart(env.read, c.value);
        text.textContent = t(yes ? 'visible.on' : pointless(env.read, c.value) ? 'visible.sole' : 'visible.off');
        one.el.classList.toggle('missing', !yes);
      } };
    },

    // Where "Donation · 500" stands: above the message, in its line, or nowhere.
    eventPlace(c, env) {
      const options = [['above', 'eventPlace.above'], ['text', 'eventPlace.text'], ['amount', 'eventPlace.amount'], ['none', 'eventPlace.none']];
      return KIND.pick(Object.assign({ options, path: 'card.titleAt' }, c), env);
    },

    heading(c) { return { el: h('h3.lk-sub', { text: t(c.label) }), sync() { /* only words */ } }; },

    arrive(c, env) { return movement(c, env, 'motion.arrive', P.ARRIVE, 'arrive'); },
    leave(c, env) { return movement(c, env, 'motion.leave', P.LEAVE, 'leave'); },
    // How fast a movement is, whatever it is made of: 100 % is how the style has it, or the ready one that was taken.
    pace(c, env) {
      const at = 'motion.' + c.of;
      const list = c.of === 'leave' ? P.LEAVE : P.ARRIVE;
      const usual = k => (env.M.field(at + '.' + k) || {}).default;
      const now = k => env.read(at + '.' + k);
      const first = k => { const v = env.first && env.first(at + '.' + k); return v === undefined ? env.usual(at + '.' + k) : v; };
      const letters = v => v('unit') !== 'card' && v('each') > 0;
      const base = () => {
        const kind = kindOfMove(c.of, now, usual);
        if (kindOfMove(c.of, first, usual) === kind && letters(first) === letters(now) && (letters(first) || first('ms') > 0)) return first;
        const ready = (list.find(([id]) => id === kind) || [])[1] || {};
        return k => (k in ready ? ready[k] : usual(k));
      };
      let later = 0;
      const read = () => { const b = base(), k = letters(now) && b('each') > 0 ? 'each' : 'ms'; return now(k) > 0 ? Math.round((b(k) / now(k)) * 10000) / 100 : 100; };
      const write = v => {
        const b = base(), by = k => Math.max(1, Math.round((b(k) * 10000) / v) / 100);
        env.change(Object.assign({}, b('ms') > 1 ? { [at + '.ms']: by('ms') } : null, letters(now) && b('each') > 0 ? { [at + '.each']: by('each') } : null), 'pace ' + at);
        clearTimeout(later);
        later = setTimeout(() => (c.of === 'leave' ? env.farewell() : env.replay()), 450);
      };
      const r = KIND.slider(Object.assign({ soft: [25, 300] }, c), env, { field: { min: 5, max: 1000, step: 5, fine: 1, unit: '%' }, read, write });
      Api.menuOn(r.el, () => [{ label: t('menu.number'), icon: 'edit', run: () => r.el.querySelector('.lk-num').focus() },
        { label: I18n.t('common.reset'), icon: 'refresh', hint: numberText({ unit: '%' }, c, 100), disabled: read() === 100, run: () => write(100) }]);
      return r;
    },
    idle(c, env) {
      const node = (env.M.field('motion.idle') || {}).node || {};
      const now = () => { const list = env.read('motion.idle') || []; return !list.length ? 'none' : list.length === 1 ? list[0].kind : ''; };
      return placed(Object.assign({}, c, { path: 'motion.idle', options: P.IDLE.map(([v]) => [v, 'idle.' + v]), moving: 'idle' }), env, 'idle',
        P.IDLE.map(([v, own]) => [v, { 'motion.idle': v === 'none' ? [] : [Object.assign(Object.fromEntries(Object.entries(node).map(([k, f]) => [k, f.default])), { kind: v }, own)] }]),
        { guess: now, empty: () => now() === 'none' });
    },

    // What drifts through the picture. A kind comes with its own numbers and colours; they can be changed afterwards.
    air(c, env) {
      const list = P.AIR.filter(([v]) => v !== 'none').map(([kind, own]) =>
        [kind, Object.assign({ [c.path]: kind }, Object.fromEntries(Object.entries(own).map(([k, v]) => ['scene.air.' + k, v])))]);
      return placed(Object.assign({ options: list.map(([v]) => [v, 'air.' + v]) }, c), env, 'air', list,
        { guess: () => env.read(c.path), along: ['scene.air.above', 'scene.air.withChat'] });
    },

    // Switches that go together. Each turns on and off what is its own, and comes back with the numbers it had.
    mix(c, env) {
      const usual = path => (env.M.field(path) || {}).default;
      const items = c.list.map(([id, values]) => {
        const paths = Object.keys(values);
        const main = paths.filter(path => usual(path) === 0 && values[path] !== 0);
        const word = t('ready.' + c.say + '.' + id);
        const isOn = () => main.some(path => env.read(path) !== 0);
        const key = 'mix ' + c.say + ' ' + id;
        const picture = h('span.lk-sample.as-' + c.as, { 'aria-hidden': 'true' });
        picture.innerHTML = SAMPLE[c.as](id, path => values[path] || 0, c, env.colors()); // only what is in this file
        const press = () => {
          if (!isOn()) { env.change(Object.assign({}, values, env.kept.get(key)), ''); return; }
          env.kept.set(key, Object.fromEntries(paths.map(path => [path, env.read(path)])));
          env.change(Object.fromEntries(main.map(path => [path, 0])), '');
        };
        const b = h('button.lk-ready.mix', { type: 'button', role: 'switch', title: word, on: { click: press } }, [picture, h('span.lk-word', { text: word }), h('span.lk-tick', { 'aria-hidden': 'true' }, icon('check', 12))]);
        Api.menuOn(b, () => [{ label: t(isOn() ? 'fx.off' : 'menu.on'), icon: isOn() ? 'close' : 'check', run: press },
          { label: I18n.t('common.reset'), icon: 'refresh', disabled: !isOn() || fitsNow(env, values), run: () => { env.kept.set(key, null); env.change(values, ''); } }]);
        return { b, key, values, isOn };
      });
      const changed = () => items.filter(x => x.isOn() && !fitsNow(env, x.values));
      const reset = h('button.btn.small.ghost.lk-reset', { type: 'button', on: { click: () => {
        for (const x of items) env.kept.set(x.key, null);
        env.change(Object.assign({}, ...changed().map(x => x.values)), '');
      } } }, [icon('refresh', 14), h('span', { i18n: 'common.reset' })]);
      return { el: h('div.lk-block', [h('div.lk-readys.of-3', { role: 'group', 'aria-label': t(c.say === 'fade' ? 'fade' : 'lens.old') }, items.map(x => x.b)), reset]), sync() {
        for (const x of items) x.b.setAttribute('aria-checked', String(x.isOn()));
        reset.disabled = !changed().length;
      } };
    },

    // A few results to click through: each sets all it is made of, and is a place of its own (see `places`).
    ready(c, env) {
      const list = readyList(c, env);
      const spots = places(env, placeKey(c), list);
      if (spots.at === 'mine') list.push(['mine', null, t('ready.mine')]);
      const names = {};
      const samples = list.map(([id, , name]) => {
        const picture = h('span.lk-sample.as-' + c.as, { 'aria-hidden': 'true' });
        const word = names[id] = name || t('ready.' + c.say + '.' + id);
        const b = h('button.lk-ready', { type: 'button', title: word, on: { click: () => spots.choose(id) } }, [picture, h('span.lk-word', { text: word })]);
        let drawn = '';
        Api.menuOn(b, () => [{ label: t('menu.use'), icon: 'check', disabled: spots.at === id, run: () => spots.choose(id) },
          { label: I18n.t('common.reset'), icon: 'refresh', disabled: spots.at !== id || !spots.touched, run: () => spots.reset() }]);
        return { b, sync() {
          const values = spots.held(id);
          const html = SAMPLE[c.as](id, path => (!(path in values) ? env.read(path) : values[path] !== undefined ? values[path] : env.usual(path)), c, env.colors());
          if (html !== drawn) { drawn = html; picture.innerHTML = html; } // only numbers, checked colours and what is in this file
          b.setAttribute('aria-pressed', String(spots.at === id));
        } };
      });
      const n = samples.length;
      const el = h('div.lk-readys.of-' + (n % 4 === 0 ? 4 : 3), { role: 'group', 'aria-label': t('ready') }, samples.map(x => x.b));
      const reset = resetButton(spots, id => names[id]);
      return { el: h('div.lk-block', [el, reset.el]), sync() { spots.settle(); for (const x of samples) x.sync(); reset.sync(); } };
    },

    // A plate that leans the way it is pulled.
    pad(c, env) {
      const f = env.M.field(c.path) || { min: -80, max: 80 };
      const plate = h('b', { 'aria-hidden': 'true' }, [h('i'), h('i'), h('i')]);
      const el = h('div.lk-pad', { tabindex: '0', role: 'group', 'aria-label': t(c.label) }, [plate, h('span.hint', { text: t('pad.tell') })]);
      const number = path => { const v = env.read(path); return typeof v === 'number' ? v : 0; };
      const put = (x, y) => env.change({ [c.path]: Math.round(clamp(x, -60, 60)), [c.down]: Math.round(clamp(y, -60, 60)) }, 'pad ' + c.path);
      let from = null;
      el.addEventListener('pointerdown', e => {
        if (e.button) return;
        e.preventDefault();
        el.setPointerCapture(e.pointerId);
        el.focus({ preventScroll: true });
        from = [e.clientX, e.clientY, number(c.path), number(c.down)];
      });
      el.addEventListener('pointermove', e => { if (from) put(from[2] + (e.clientX - from[0]) * PAD_X, from[3] + (e.clientY - from[1]) * PAD_Y); });
      for (const end of ['pointerup', 'pointercancel']) el.addEventListener(end, () => { from = null; });
      el.addEventListener('dblclick', () => env.change({ [c.path]: 0, [c.down]: 0, [c.turn]: 0 }, ''));
      el.addEventListener('keydown', e => {
        const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
        if (!by) return;
        e.preventDefault();
        const step = e.shiftKey ? 10 : 2;
        put(clamp(number(c.path) + by[0] * step * Math.sign(PAD_X), f.min, f.max), clamp(number(c.down) + by[1] * step * Math.sign(PAD_Y), f.min, f.max));
      });
      return { el, wide: true, sync() { plate.style.transform = tiltCss(number(c.path), number(c.down), number(c.turn), 220); } };
    },

    // A tile. Pressed while it is off it turns on and opens; the small switch in its corner turns it off again.
    group(c, env, io, shelf) {
      const id = newId();
      const on = c.on;
      const key = foldKey(c);
      const paths = !on ? [] : on.any || [on.path];
      const isOff = v => v === on.off || v === undefined || (on.off === '' && !v);
      const isOn = () => !on || paths.some(path => !isOff(env.read(path)));
      let inner = null, open = false;
      const body = h('div.lk-body', { id, hidden: true });
      const word = t(c.tile || c.label);
      const value = h('span.lk-tile-value.ellipsis');
      const press = h('button' + (c.fold ? '.lk-foldrow' : '.lk-tile.lk-fx'), { type: 'button', 'aria-expanded': 'false', 'aria-controls': id }, c.fold ? [h('span.grow', { text: word }), icon('chevron-down', 16)]
        : [glyph(c.glyph || c.label), h('span.lk-word', { text: word }), value, on ? h('span.lk-plus', { 'aria-hidden': 'true' }, icon('plus', 14)) : null]);
      const off = on && on.on !== null ? h('button.lk-off', { type: 'button', title: t('fx.off'), 'aria-label': t('fx.off') + ': ' + word }, h('i')) : null;
      const el = c.fold ? press : h('div.lk-fxbox', [press, off]);
      const first = c.items.find(i => i.kind === 'ready' || i.kind === 'mix');
      function make() {
          inner = draw(c.items, env);
          body.append(...[c.fold ? null : h('div.lk-body-head', [h('h3', { text: word }), c.tell ? h('p.hint', { text: t(c.tell) }) : null]), inner.el].filter(Boolean));
      }
      function unfold(yes) {
        open = yes;
        if (yes && !inner) make();
        body.hidden = !yes;
        press.setAttribute('aria-expanded', String(yes));
        el.classList.toggle('open', yes);
        if (env.folds) env.folds[yes ? 'add' : 'delete'](key);
        if (yes) inner.sync();
      }
      escapes(body, press, () => unfold(false));
      function turnOn() {
        const values = env.kept.get('group ' + key) || on.start || (on.any ? first.list[0][1] : on.on === null ? null : { [on.path]: on.on });
        if (values) env.change(values, '');
      }
      press.addEventListener('click', () => {
        const start = !isOn();
        const wanted = start || !open;
        // Another one closes, perhaps above this one.
        steady(press, () => {
          if (wanted && shelf) shelf.open(api);
          if (start) turnOn();
          unfold(wanted);
        });
        if (wanted) reveal(body, press);
      });
      // All of its settings as they are when it is turned on for the first time.
      const usualAll = () => {
        const item = i => [i.path, i.down, i.turn].concat(...(i.items || []).map(item)).filter(path => typeof path === 'string');
        const all = [...new Set([].concat(...c.items.map(item)))].filter(path => env.M.field(path));
        const began = on.start || (on.any ? first.list[0][1] : { [on.path]: on.on });
        return Object.assign(Object.fromEntries(all.map(path => [path, env.scoped ? undefined : (env.M.field(path) || {}).default])), began);
      };
      const resets = () => {
        if (first) {
          if (!inner) make();
          inner.sync();
          const b = body.querySelector('.lk-reset');
          return b && { label: I18n.t('common.reset'), icon: 'refresh', disabled: b.disabled, run: () => b.click() };
        }
        return { label: I18n.t('common.reset'), icon: 'refresh', disabled: fitsNow(env, usualAll()), run: () => { env.kept.set('group ' + key, null); env.change(usualAll(), ''); } };
      };
      if (!c.fold) Api.menuOn(el, () => {
        const yes = isOn();
        return [!(yes && open) && { label: t(yes ? 'menu.setup' : 'menu.on'), icon: yes ? 'sliders' : 'check', run: () => press.click() },
          yes && off && resets(), yes && off && { label: t('fx.off'), icon: 'close', run: () => off.click() }];
      });
      if (off) off.addEventListener('click', () => {
        env.kept.set('group ' + key, Object.fromEntries(paths.map(path => [path, env.read(path)])));
        env.change(Object.assign(Object.fromEntries(paths.map(path => [path, on.off])), Object.fromEntries((on.along || []).map(path => [path, undefined]))), '');
        unfold(false);
        press.focus({ preventScroll: true });
      });
      // What stands on the tile: the name of the ready one, or the setting that matters most.
      function valueNow() {
        if (first && first.kind === 'mix') {
          const isOn = values => Object.keys(values).some(path => (env.M.field(path) || {}).default === 0 && values[path] !== 0 && env.read(path) !== 0);
          return first.list.filter(([, values]) => isOn(values)).map(([id]) => t('ready.' + first.say + '.' + id)).join(', ');
        }
        if (first) {
          // The one that is chosen keeps its name when it is changed.
          const key = placeKey(first), { at } = env.kept.get(key) || {};
          const found = at && at !== 'mine' && fitsNow(env, env.kept.get(key + ' ' + at)) ? at : (first.list.find(([, values]) => fitsNow(env, values)) || [])[0];
          if (found) return t(found === 'first' ? 'ready.first' : 'ready.' + first.say + '.' + found);
        }
        const path = c.value || (on && on.path);
        if (!path) return '';
        const v = env.read(path);
        const item = c.items.find(i => i.path === path) || {};
        const option = (item.options || []).find(o => o[0] === v);
        if (option) return t(option[1]);
        if (item.kind === 'air') return t('air.' + v);
        const field = env.M.field(path);
        return field && (typeof v === 'number' || Array.isArray(v)) ? numberText(field, item, v) : '';
      }
      const api = { el, below: body, isOpen: () => open, close() { unfold(false); }, sync() {
        const yes = isOn();
        if (open && !yes && env.settling) unfold(false);
        if (!c.fold) {
          const text = yes ? valueNow() : '';
          value.textContent = text;
          value.title = text;
          el.classList.toggle('on', !!on && yes);
          el.classList.toggle('offs', !!on && !yes);
          if (off) off.hidden = !yes;
          press.setAttribute('aria-label', word + (on ? ', ' + t(yes ? 'fx.is.on' : 'fx.is.off') : '') + (text ? ', ' + text : ''));
        }
        // Turned off, the settings below say nothing about the one that was chosen.
        if (open && yes) inner.sync();
      } };
      if (env.folds && env.folds.has(key)) { if (isOn()) unfold(true); else env.folds.delete(key); }
      return api;
    },

    // Something of the streamer's own: how many there are, and below the tile each of them.
    own(c, env, io, shelf) {
      const id = newId();
      const { own } = env;
      let open = false, drawn = '';
      const body = h('div.lk-body', { id, hidden: true });
      const rows = h('div.lk-rows');
      const word = t(c.label);
      const value = h('span.lk-tile-value.ellipsis');
      const press = h('button.lk-tile.lk-fx', { type: 'button', 'aria-expanded': 'false', 'aria-controls': id }, [glyph(c.what), h('span.lk-word', { text: word }), value, h('span.lk-plus', { 'aria-hidden': 'true' }, icon('plus', 14))]);
      const el = h('div.lk-fxbox', press);
      const key = 'own ' + c.what;
      body.append(h('div.lk-body-head', [h('h3', { text: word }), h('p.hint', { text: t(c.tell) })]), rows,
        h('button.btn.small', { type: 'button', on: { click: () => own.add(c.what) } }, [icon('plus', 16), h('span', { i18n: 'common.add' })]));
      let items = [];
      function unfold(yes) {
        open = yes;
        body.hidden = !yes;
        press.setAttribute('aria-expanded', String(yes));
        el.classList.toggle('open', yes);
        if (env.folds) env.folds[yes ? 'add' : 'delete'](key);
        if (!yes) for (const x of items) x.turn(false);
      }
      press.addEventListener('click', () => {
        const list = own.list(c.what);
        if (!list.length) { own.add(c.what); return; }
        const wanted = !open;
        steady(press, () => {
          if (wanted && shelf) shelf.open(api);
          unfold(wanted);
          // The only one needs no second press.
          if (wanted && list.length === 1) items[0].turn(true);
        });
        if (wanted) { if (list.length === 1) own.open(c.what, list[0]); reveal(body, press); } else own.open(c.what, null);
      });
      escapes(body, press, () => { unfold(false); own.open(c.what, null); });
      Api.menuOn(el, () => {
        const list = own.list(c.what);
        return [!open && list.length && { label: t('menu.setup'), icon: 'sliders', run: () => press.click() }, { label: I18n.t('common.add'), icon: 'plus', run: () => own.add(c.what) },
          list.length === 1 && { label: I18n.t('common.delete'), icon: 'trash', danger: true, run: () => own.remove(c.what, list[0]) }];
      });
      // One of them, with its settings right below it.
      function item(one) {
        let inner = null;
        const under = h('div.lk-item-body', { hidden: true });
        const to = h('button.lk-line', { type: 'button', 'aria-expanded': 'false' }, [h('span.ellipsis', { text: own.name(one) }), icon('chevron-down', 16)]);
        const input = h('input.switch', { type: 'checkbox', 'aria-label': own.name(one) });
        input.checked = one.on !== false;
        input.addEventListener('change', () => own.turn(c.what, one, input.checked));
        const x = {
          id: one.id,
          el: h('div.lk-item', [h('div.lk-item-head', [to, input]), under]),
          turn(yes) {
            if (yes && !inner) {
              inner = draw(own.controls(c.what, one), env);
              under.append(inner.el, h('button.btn.small.ghost.danger', { type: 'button', on: { click: () => own.remove(c.what, one) } }, [icon('trash', 16), h('span', { i18n: 'common.delete' })]));
            }
            under.hidden = !yes;
            to.setAttribute('aria-expanded', String(yes));
            x.el.classList.toggle('open', yes);
            if (yes) inner.sync();
          },
          sync() { if (!under.hidden) inner.sync(); },
        };
        Api.menuOn(x.el.firstChild, () => [under.hidden && { label: t('menu.setup'), icon: 'sliders', run: () => to.click() },
          { label: I18n.t(input.checked ? 'common.hide' : 'common.show'), icon: input.checked ? 'eye-off' : 'eye', run: () => input.click() },
          { label: I18n.t('common.delete'), icon: 'trash', danger: true, run: () => own.remove(c.what, one) }]);
        to.addEventListener('click', () => {
          const yes = under.hidden;
          steady(to, () => { for (const other of items) other.turn(yes && other === x); });
          own.open(c.what, yes ? one : null);
          if (yes) reveal(under, to);
        });
        return x;
      }
      const api = { el, below: body, isOpen: () => open, close() { unfold(false); if (items.some(x => x.id === own.now())) own.open(c.what, null); }, sync() {
        const list = own.list(c.what);
        const seen = list.filter(one => one.on !== false).length;
        el.classList.toggle('on', seen > 0);
        el.classList.toggle('offs', !list.length);
        value.textContent = list.length ? t('own.count', { n: list.length }) : '';
        press.setAttribute('aria-label', word + ', ' + (list.length ? t('own.count', { n: list.length }) : t('fx.is.off')));
        const now = JSON.stringify(list.map(one => [one.id, own.name(one), one.on !== false]));
        if (now !== drawn) {
          // A new name or a switch: what somebody is writing in stays as it is.
          const same = items.length === list.length && list.every((one, i) => items[i].id === one.id);
          if (same) {
            list.forEach((one, i) => {
              items[i].el.querySelector('.ellipsis').textContent = own.name(one);
              items[i].el.querySelector('.lk-item-head > .switch').checked = one.on !== false;
            });
          } else {
            items = list.map(item);
            rows.replaceChildren(...items.map(x => x.el));
          }
          drawn = now;
          const id = own.now();
          for (const x of items) if (open && x.id === id) x.turn(true);
        }
        if (!list.length && open) unfold(false);
        for (const x of items) x.sync();
      } };
      if (env.folds && env.folds.has(key)) unfold(true);
      return api;
    },

    // A tile that opens another part.
    go(c, env) {
      const part = P.find(c.part);
      const el = h('button.lk-tile.lk-go', { type: 'button', on: { click: () => env.open(c.part) } },
        [h('span.lk-glyph', icon(c.icon || part.icon, 20)), h('span.lk-word', { text: t(I18n.has('look.tile.' + c.part) ? 'tile.' + c.part : 'part.' + c.part) })]);
      return { el, sync() { /* only words */ } };
    },
  };

  // What is picked from a row of ready ones is a place of its own. What is changed after that is changed in this place: it is
  // there again after a look at the others, and only "Reset" makes it what it was at first. What no ready one stands for
  // is a place, too: "mine", or the one that `guess` names.
  // list: [[id, values]]; along: more settings that belong to a place; empty(): nothing of all this is on ("none").
  const placeKey = c => 'ready ' + c.say + ' ' + c.at;
  const fitsNow = (env, values) => !!values && Object.entries(values).every(([path, v]) => (v === undefined ? !env.scoped || !env.says(path) : same(plain(env.read(path)), plain(v))));
  function places(env, key, list, more) {
    const { along = [], guess, empty } = more || {};
    const usual = Object.fromEntries(along.map(path => [path, env.scoped ? undefined : (env.M.field(path) || {}).default]));
    const began = id => { const one = list.find(x => x[0] === id); return one && one[1] ? Object.assign({}, usual, one[1]) : null; };
    const all = Array.from(new Set(list.flatMap(([, values]) => Object.keys(values || {})).concat(along)));
    const now = () => Object.fromEntries(all.map(path => [path, env.scoped && !env.says(path) ? undefined : env.read(path)]));
    const held = id => env.kept.get(key + ' ' + id) || began(id) || now();
    const isEmpty = empty || (() => fitsNow(env, began('none')));
    const told = () => (env.kept.get(key) || {}).at;
    const like = first => [first].concat(list.map(x => x[0]), 'mine').find(id => id && fitsNow(env, env.kept.get(key + ' ' + id) || began(id)));
    let last = ''; // the one before "none"
    const api = {
      at: null,
      held,
      settle() {
        const was = api.at || told();
        // A step was taken back, or the page is new: it is the one that looks like this. Else it is the same one, changed.
        const fresh = api.at === null || env.settling;
        let at = isEmpty() && began('none') ? 'none' : fresh || was === 'none' ? like(was) || (was === 'none' && last) || (guess && guess()) || (api.at === null ? 'mine' : was) : was;
        if (at === 'none' && !isEmpty()) at = 'mine';
        if (at !== 'none') { last = at; if (!fitsNow(env, held(at)) || (at === 'mine' && !env.kept.get(key + ' mine'))) env.kept.set(key + ' ' + at, now()); }
        api.at = at;
        if (told() !== at) env.kept.set(key, { at });
      },
      choose(id) {
        const values = held(id);
        api.at = id;
        env.change(values, '');
      },
      get touched() { const first = began(api.at); return !!first && api.at !== 'none' && !fitsNow(env, first); },
      reset() {
        const id = api.at;
        env.kept.set(key + ' ' + id, null);
        env.change(began(id), '');
      },
    };
    api.settle();
    return api;
  }
  // Always there, so that nothing moves when there is something to reset.
  function resetButton(spots, name) {
    const text = h('span.ellipsis');
    const el = h('button.btn.small.ghost.lk-reset', { type: 'button', on: { click: () => spots.reset() } }, [icon('refresh', 14), text]);
    return { el, sync() {
      el.disabled = !spots.touched;
      const word = spots.at !== 'mine' && spots.at !== 'none' && name(spots.at);
      text.textContent = word ? t('ready.reset', { name: word }) : I18n.t('common.reset');
    } };
  }

  // The ready ones of a control: how the style began stands before them, unless one of them is just that.
  const INKS = ['card.name.face.paint', 'card.text.face.paint', 'card.title.face.paint', 'card.value.face.paint'];
  function readyList(c, env) {
    let list = c.list;
    if (c.inks && env.scoped) {
      // A donation may have dark letters for its bright box: on another box they could not be read.
      // What stands on a colour of its own (an amount in a capsule) keeps its letters.
      const on = { accent: 'onAccent', second: 'onSecond' };
      const bare = INKS.filter(path => !env.read(path.replace('.face.paint', '.tag.on')));
      list = list.map(([id, values]) => {
        const back = Object.entries(values).find(([path]) => /\.paint$/.test(path) && !/(border|stripe|glow)/i.test(path));
        return [id, Object.assign({}, values, Object.fromEntries(bare.map(path => [path, back && on[back[1]]])))];
      });
    }
    if (!c.first || !env.first) return list;
    const paths = Array.from(new Set(list.flatMap(([, values]) => Object.keys(values))));
    const first = Object.fromEntries(paths.map(path => [path, env.first(path)]));
    const twin = ([, values]) => paths.every(path => {
      const v = path in values ? values[path] : undefined;
      return same(plain(v === undefined ? env.usual(path) : v), plain(first[path] === undefined ? env.usual(path) : first[path]));
    });
    return [['first', first, t(env.known ? 'ready.first' : 'ready.usual')]].concat(list.filter(one => !twin(one)));
  }

  // The line with this part in it, or without. A new one goes to its usual place.
  const ORDER = ['avatar', 'icon', 'badges', 'sign', 'name', 'title', 'value', 'space', 'time'];
  function withPart(list, name, on) {
    if (!on) return list.filter(n => n !== name);
    if (list.includes(name)) return list;
    const before = ORDER.slice(0, ORDER.indexOf(name));
    let at = 0;
    list.forEach((n, i) => { if (before.includes(n)) at = i + 1; });
    return list.slice(0, at).concat([name], list.slice(at));
  }

  // Whether the messages show it. A picture beside the text is part of how a message is built, not of the line.
  const beside = (read, name) => name === 'avatar' && read('card.plan') === 'side';
  // Channels of one platform at most are connected: its mark is not shown, unless somebody has turned it on.
  let sole = false;
  const pointless = (read, name) => sole && name === 'icon' && read('card.marks') !== 'always' && (read('card.parts') || []).includes('icon');
  const hasPart = (read, name) => beside(read, name) || ((read('card.parts') || []).includes(name) && !pointless(read, name));
  function partsWith(read, name, on) {
    const values = { 'card.parts': withPart(read('card.parts') || [], name, on) };
    // Whoever turns it on wants it whatever is connected.
    if (name === 'icon') values['card.marks'] = on ? 'always' : undefined;
    if (name === 'avatar' && !on && beside(read, name)) values['card.plan'] = 'stack';
    // With the name above the text the picture looks best beside both.
    else if (name === 'avatar' && on && read('card.plan') === 'stack') values['card.plan'] = 'side';
    return values;
  }

  // Things that change places by being pulled. click(el) when it was only pressed.
  function sortable(box, done, click) {
    let held = null, from = null, moved = false;
    box.addEventListener('pointerdown', e => {
      const el = e.target.closest('button');
      if (e.button || !el || el.parentNode !== box) return;
      held = el; from = [e.clientX, e.clientY]; moved = false;
    });
    box.addEventListener('pointermove', e => {
      if (!held) return;
      if (!moved && Math.hypot(e.clientX - from[0], e.clientY - from[1]) < 5) return;
      if (!moved) { moved = true; box.setPointerCapture(e.pointerId); held.classList.add('held'); }
      const over = Array.from(box.children).find(el => {
        const r = el.getBoundingClientRect();
        return el !== held && e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
      });
      if (!over) return;
      const all = Array.from(box.children);
      box.insertBefore(held, all.indexOf(held) < all.indexOf(over) ? over.nextSibling : over);
    });
    const end = e => {
      if (!held) return;
      const el = held;
      held = null;
      el.classList.remove('held');
      if (moved && e.type === 'pointerup') done();
    };
    box.addEventListener('pointerup', end);
    box.addEventListener('pointercancel', end);
    box.addEventListener('click', e => {
      const el = e.target.closest('button');
      if (moved) { moved = false; return; }
      if (el && el.parentNode === box) click(el);
    });
  }

  // ---------------------------------------------------------------- choices with a picture
  const bar = (x, y, w, o) => '<rect x="' + x + '" y="' + y + '" width="' + w + '" height="4" rx="2"' + (o ? ' opacity="' + o + '"' : '') + '/>';
  const PICTURES = {
    'flow.kind': {
      column: bar(8, 5, 22, 0.35) + bar(8, 13, 28, 0.6) + bar(8, 21, 18),
      row: bar(2, 13, 12, 0.35) + bar(17, 13, 12, 0.6) + bar(32, 13, 11),
      run: bar(2, 13, 9, 0.35) + bar(14, 13, 14, 0.6) + '<path d="M33 9.5l7 5.5-7 5.5z"/>',
      single: bar(8, 13, 28),
      lanes: bar(4, 5, 16, 0.6) + bar(22, 13, 18) + bar(9, 21, 14, 0.35),
      free: bar(4, 6, 13, 0.6) + bar(26, 10, 14) + bar(12, 21, 16, 0.35),
      fall: bar(9, 21, 14, 0.6) + '<rect x="22" y="10" width="16" height="4" rx="2" transform="rotate(18 30 12)"/>' + bar(26, 24, 12, 0.35),
      orbit: '<circle cx="22" cy="15" r="9.5" fill="none" stroke="currentColor" stroke-width="1.5" opacity=".4"/>' + bar(24, 4, 10) + bar(6, 20, 9, 0.6),
      walk: '<circle cx="14" cy="18" r="3.6"/><circle cx="31" cy="18" r="3.6" opacity=".6"/>' + bar(7, 6, 14) + '<path d="M4 26h36" stroke="currentColor" stroke-width="1.5" opacity=".4"/>',
    },
    'card.plan': {
      line: bar(4, 10, 11) + bar(17, 10, 22, 0.45) + bar(4, 18, 26, 0.45),
      stack: bar(4, 7, 14) + bar(4, 14, 34, 0.45) + bar(4, 21, 22, 0.45),
      side: '<circle cx="8" cy="11" r="4.5"/>' + bar(16, 7, 12) + bar(16, 14, 24, 0.45) + bar(16, 21, 18, 0.45),
      columns: bar(4, 7, 11) + bar(19, 7, 21, 0.45) + bar(7, 17, 8) + bar(19, 17, 17, 0.45),
      over: '<rect x="4" y="9" width="36" height="16" rx="4" opacity=".35"/>' + bar(8, 6, 15) + bar(9, 16, 24, 0.7),
    },
  };
  const at = (x, y, what, more) => '<g transform="translate(' + x + ' ' + y + ')' + (more || '') + '">' + what + '</g>';
  const line = (d, w, o) => '<path d="' + d + '" fill="none" stroke="currentColor" stroke-width="' + w + '" stroke-linecap="round"' + (o ? ' opacity="' + o + '"' : '') + '/>';
  const FLAKE = line('M0-4.5v9M-3.9-2.25l7.8 4.5M-3.9 2.25l7.8-4.5', 1.5);
  const PETAL = '<path d="M0-5c3.4 1.6 3.8 6.4 0 9.6C-3.8 1.4-3.4-3.4 0-5z"/>';
  const HEART = '<path d="M0 4.4C-6.4-.2-4.6-4.6-2.2-4.6-.9-4.6 0-3.2 0-3.2S.9-4.6 2.2-4.6C4.6-4.6 6.4-.2 0 4.4z"/>';
  const STAR = '<path d="M0-5 1.2-1.2 5 0 1.2 1.2 0 5-1.2 1.2-5 0-1.2-1.2z"/>';
  const BAT = '<path d="M0-1.5 1-3l.6 1.3C4-3.6 6.6-3 8-1c-1.7-.4-2.7.2-3 1.6C3.6-.1 2.4.5 0 3-2.4.5-3.6-.1-5 .6-5.3-.8-6.3-1.4-8-1c1.4-2 4-2.6 6.4-.7L-1-3z"/>';
  const dot = (x, y, r, o) => '<circle cx="' + x + '" cy="' + y + '" r="' + r + '"' + (o ? ' opacity="' + o + '"' : '') + '/>';
  PICTURES['scene.air.kind'] = {
    none: line('M15 15h14', 2.5, 0.5),
    snow: at(10, 9, FLAKE) + at(30, 8, FLAKE, ' scale(.7)') + at(21, 20, FLAKE, ' scale(1.15)') + at(36, 22, FLAKE, ' scale(.6)'),
    rain: line('M12 4 9 12M24 3l-3 8M36 5l-3 8M16 17l-3 8M29 16l-3 8', 1.8),
    petals: at(11, 10, PETAL, ' rotate(35)') + at(27, 8, PETAL, ' rotate(-50) scale(.8)') + at(33, 21, PETAL, ' rotate(20)') + at(18, 23, PETAL, ' rotate(80) scale(.75)'),
    leaves: at(13, 12, PETAL + line('M0 4v3.4', 1.4), ' rotate(40) scale(1.25)') + at(31, 17, PETAL + line('M0 4v3.4', 1.4), ' rotate(-35) scale(1.25)'),
    confetti: '<rect x="8" y="6" width="6" height="3.4" rx="1" transform="rotate(25 11 8)"/><rect x="24" y="5" width="6" height="3.4" rx="1" transform="rotate(-30 27 7)" opacity=".55"/>'
      + '<rect x="16" y="16" width="6" height="3.4" rx="1" transform="rotate(-15 19 18)" opacity=".75"/><rect x="32" y="15" width="6" height="3.4" rx="1" transform="rotate(40 35 17)"/>'
      + '<rect x="7" y="22" width="6" height="3.4" rx="1" transform="rotate(60 10 24)" opacity=".55"/><rect x="27" y="23" width="6" height="3.4" rx="1" transform="rotate(10 30 25)" opacity=".75"/>',
    bubbles: '<g fill="none" stroke="currentColor" stroke-width="1.5"><circle cx="12" cy="20" r="5"/><circle cx="26" cy="11" r="6.5"/><circle cx="36" cy="22" r="3.6"/></g>',
    hearts: at(12, 19, HEART) + at(26, 10, HEART, ' scale(1.3)') + at(36, 22, HEART, ' scale(.8)'),
    embers: dot(9, 23, 2.2) + dot(17, 14, 1.7, 0.8) + dot(25, 21, 2.4) + dot(29, 9, 1.4, 0.6) + dot(36, 16, 1.9, 0.8) + dot(14, 6, 1.2, 0.5),
    fireflies: dot(12, 11, 5, 0.25) + dot(12, 11, 2) + dot(31, 19, 6, 0.25) + dot(31, 19, 2.4) + dot(24, 7, 1.5, 0.7),
    stars: at(12, 11, STAR) + at(29, 19, STAR, ' scale(1.25)') + at(33, 7, STAR, ' scale(.6)') + at(18, 23, STAR, ' scale(.6)'),
    bats: at(16, 11, BAT, ' scale(1.2)') + at(32, 20, BAT, ' scale(.85)'),
  };
  const ring = (x, y, r, o) => '<circle cx="' + x + '" cy="' + y + '" r="' + r + '" fill="none" stroke="currentColor" stroke-width="1.6"' + (o ? ' opacity="' + o + '"' : '') + '/>';
  const sheet = (x, y, w, hh, o, more) => '<rect x="' + x + '" y="' + y + '" width="' + w + '" height="' + hh + '" rx="3" ' + (o ? 'opacity="' + o + '"' : '') + (more || '') + '/>';
  const EMPTY = ' fill="none" stroke="currentColor" stroke-width="1.6"';
  const SMILE = '<circle r="5.4" fill="none" stroke="currentColor" stroke-width="1.6"/><circle cx="-1.9" cy="-1.3" r="1"/><circle cx="1.9" cy="-1.3" r="1"/>' + line('M-2.4 1.6Q0 3.8 2.4 1.6', 1.4);
  const letter = more => '<text x="22" y="23" text-anchor="middle" font-size="22" font-weight="800" font-family="var(--font)" ' + (more || '') + '>A</text>';
  PICTURES['scene.emotes.kind'] = {
    rain: at(12, 9, SMILE, ' scale(.8)') + at(32, 20, SMILE, ' scale(.8)') + line('M12 18v7M32 4v7M22 5v8', 1.6, 0.5),
    rise: at(12, 11, SMILE, ' scale(.8)') + at(31, 9, SMILE, ' scale(.8)') + line('M12 27v-7M31 26v-8M21 26v-6', 1.6, 0.5),
    pop: at(22, 15, SMILE, ' scale(1.35)') + line('M9 6l3 2.4M35 6l-3 2.4M9 24l3-2.4M35 24l-3-2.4', 1.6, 0.6),
    fly: at(30, 15, SMILE) + line('M5 10h13M8 15h11M5 20h13', 1.6, 0.5),
    bounce: at(32, 10, SMILE, ' scale(.85)') + line('M4 26Q9 6 16 25Q21 13 26 17', 1.6, 0.55),
    pile: at(11, 23, SMILE, ' scale(.8)') + at(22, 23, SMILE, ' scale(.8)') + at(33, 23, SMILE, ' scale(.8)') + at(17, 13, SMILE, ' scale(.8)') + at(28, 13, SMILE, ' scale(.8)'),
  };
  PICTURES['card.avatar.shape'] = {
    circle: '<circle cx="22" cy="15" r="11"/>',
    round: '<rect x="11" y="4" width="22" height="22" rx="6"/>',
    square: '<rect x="11" y="4" width="22" height="22"/>',
    hexagon: '<path d="M22 3l10.4 6v12L22 27 11.6 21V9z"/>',
  };
  PICTURES['burst.kind'] = Object.assign({}, PICTURES['scene.air.kind'], {
    sparks: PICTURES['scene.air.kind'].embers,
    coins: ring(13, 19, 6) + ring(29, 11, 7) + line('M13 16.6v4.8M29 8v6', 1.8) + ring(37, 23, 4),
    rings: ring(22, 15, 4) + ring(22, 15, 8.5, 0.7) + ring(22, 15, 13, 0.4),
    emotes: at(12, 19, SMILE) + at(28, 10, SMILE, ' scale(1.1)') + at(36, 23, SMILE, ' scale(.6)'),
  });
  // What an effect does, on its tile.
  const TV = '<rect x="7" y="4" width="30" height="22" rx="6"' + EMPTY + '/>';
  const GLYPHS = {
    air: PICTURES['scene.air.kind'].snow,
    emoteShow: PICTURES['scene.emotes.kind'].rise,
    'lens.old': TV + line('M12 10h20M12 15h20M12 20h20', 1.5, 0.55) + line('M17 1l5 3 5-3', 1.6),
    'lens.wave': line('M5 9q5.6-5 11.3 0t11.3 0 11.3 0', 2.4) + line('M5 16q5.6-5 11.3 0t11.3 0 11.3 0', 2.4, 0.6) + line('M5 23q5.6-5 11.3 0t11.3 0', 2.4, 0.4),
    screenTilt: '<path d="M9 4.5l26 4.5v12L9 25.5z"' + EMPTY + '/>' + line('M14 11.5l13 1.6M14 17.5l9-.6', 2, 0.6),
    'lens.tone': '<circle cx="22" cy="15" r="10.5"' + EMPTY + '/><path d="M22 4.5a10.5 10.5 0 0 1 0 21z"/>',
    panel: sheet(5, 3, 34, 24, 0.35) + bar(10, 8, 15) + bar(10, 15, 22) + bar(10, 22, 12).replace('height="4"', 'height="2.5"'),
    fade: bar(8, 3, 26, 0.15) + bar(8, 10, 20, 0.4) + bar(8, 17, 28, 0.7) + bar(8, 24, 22),
    decor: sheet(6, 10, 28, 16, 0.4) + at(34, 9, STAR, ' scale(1.5)'),
    image: '<rect x="7" y="4" width="30" height="22" rx="4"' + EMPTY + '/>' + dot(16, 11, 2.4) + '<path d="M9 24l9-8 5 4 6-7 7 8v1.500a1.5 1.5 0 0 1-1.5 1.500z" opacity=".7"/>',
    text: line('M12 6h20M22 6v18M17 24h10', 2.6),
    frame: '<rect x="6" y="3" width="32" height="24" rx="4"' + EMPTY + '/><rect x="10.5" y="7.5" width="23" height="15" rx="2" fill="none" stroke="currentColor" stroke-width="1.2" opacity=".5"/>',
    around: bar(4, 13, 6, 0.45) + '<text x="22" y="22" text-anchor="middle" font-size="19" font-weight="800" font-family="var(--font)">A</text>' + bar(34, 13, 6, 0.45),
    outline: letter('fill="none" stroke="currentColor" stroke-width="1.7"'),
    shadow: '<g transform="translate(3.5 3)" opacity=".35">' + letter() + '</g>' + letter(),
    haze: '<g transform="translate(-4 -2)" opacity=".3">' + letter() + '</g><g transform="translate(4 3)" opacity=".3">' + letter() + '</g>' + letter(),
    glow: '<circle cx="22" cy="15" r="14" opacity=".16"/><circle cx="22" cy="15" r="10" opacity=".2"/>' + letter(),
    letters: '<text x="3" y="22" font-size="19" font-weight="700" font-family="var(--font)">Aa</text>' + line('M31 8v14M28 11l3-3 3 3M28 19l3 3 3-3', 1.6, 0.7),
    place: line('M22 4v22M9 15h26M19 7l3-3 3 3M19 23l3 3 3-3M12 12l-3 3 3 3M32 12l3 3-3 3', 1.8),
    border: '<rect x="7" y="5" width="30" height="20" rx="5" fill="none" stroke="currentColor" stroke-width="3"/>',
    'shadow.box': sheet(12, 10, 28, 17, 0.3) + sheet(6, 4, 28, 17),
    'haze.box': sheet(12, 10, 28, 17, 0.25) + sheet(3, 8, 28, 17, 0.25) + sheet(8, 4, 28, 17),
    'inner.box': '<rect x="6" y="4" width="32" height="22" rx="5" opacity=".7"/><rect x="11" y="9" width="22" height="12" rx="3" fill="var(--panel)" opacity=".8"/>',
    'glow.box': sheet(4, 2, 36, 26, 0.16) + sheet(7, 5, 30, 20, 0.22) + sheet(11, 8, 22, 14),
    stripe: sheet(7, 5, 30, 20, 0.35) + '<rect x="7" y="5" width="5" height="20" rx="2"/>',
    tail: '<path d="M10 4h22a5 5 0 0 1 5 5v7a5 5 0 0 1-5 5H17l-8 6 2-6.200A5 5 0 0 1 6 16V9a5 5 0 0 1 4-5z"/>',
    wash: '<path d="M8 4h28a3 3 0 0 1 3 3v16a3 3 0 0 1-3 3H8z" opacity=".25"/><path d="M8 4h8v22H8a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3z"/><path d="M16 4h8v22h-8z" opacity=".5"/>',
    shape: '<path d="M14 5h23v13l-7 7H7V12z"' + EMPTY + '/>',
    pads: '<rect x="5" y="3" width="34" height="24" rx="4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-dasharray="3 2.5" opacity=".7"/>' + sheet(13, 10, 18, 10),
    tag: sheet(7, 7, 30, 16, 0.35) + '<text x="22" y="20" text-anchor="middle" font-size="13" font-weight="700" font-family="var(--font)">Aa</text>',
    tilt: '<rect x="8" y="8" width="28" height="14" rx="3" transform="rotate(-10 22 15)"/>',
    count: '<text x="22" y="23" text-anchor="middle" font-size="19" font-weight="800" font-family="var(--font)">×5</text>',
    burst: PICTURES['scene.air.kind'].confetti,
    eventTitle: at(12, 15, STAR, ' scale(1.5)') + bar(22, 10, 16) + bar(22, 17, 11, 0.5),
    eventValue: '<text x="22" y="22" text-anchor="middle" font-size="17" font-weight="800" font-family="var(--font)">500</text>',
  };
  GLYPHS.cell = GLYPHS.tag;
  GLYPHS.picture = GLYPHS.image;
  GLYPHS.box = GLYPHS.tag;
  GLYPHS.comboFrame = GLYPHS.tag;
  const glyph = name => {
    const el = h('span.lk-glyph', { 'aria-hidden': 'true' });
    el.innerHTML = '<svg viewBox="0 0 44 30" width="40" height="27" fill="currentColor">' + (GLYPHS[name] || '') + '</svg>'; // only from this file
    return el;
  };

  // ---------- samples of what the ready ones look like ----------
  const plain = v => (typeof v === 'string' ? v.toLowerCase() : v);
  const num = v => (typeof v === 'number' ? v : Array.isArray(v) ? v[0] : 0);
  // The engine turns the picture the same way: a positive tiltY brings its right side nearer.
  const tiltCss = (y, x, turn, far) => 'perspective(' + far + 'px) rotateY(' + y + 'deg) rotateX(' + x + 'deg) rotate(' + turn + 'deg)';
  const CORNERS = ['topLeft', 'topRight', 'bottomRight', 'bottomLeft'];
  const fadeCss = (paint, colors) => { // what is see-through at one end
    if (!paint || !paint.fade) return paintCss(paint, colors);
    const one = ink => { const { seen } = toneOf(ink); return plainInk(ink, colors) + Math.round(seen * 2.55).toString(16).padStart(2, '0'); };
    return 'linear-gradient(' + ((paint.angle || 0) + 90) + 'deg,' + paint.fade.map(one).join(',') + ')';
  };
  const LENSES = {
    tape: TV + line('M8 9h28M8 12h28M8 15h28M8 18h28M8 21h28', 1, 0.6) + bar(11, 8, 12) + bar(17, 16, 14),
    broken: TV + bar(11, 8, 13) + bar(18, 13, 15) + bar(9, 18, 11, 0.7) + bar(23, 21, 10, 0.5),
    bulge: '<path d="M6 7Q22 0 38 7Q42 15 38 23Q22 30 6 23Q2 15 6 7z"' + EMPTY + '/>' + line('M12 12q10-3 20 0M12 18q10 3 20 0', 2),
    pixels: [[8, 6], [14, 6], [20, 6], [8, 12], [20, 12], [26, 12], [14, 18], [20, 18], [32, 18]].map(([x, y]) => '<rect x="' + x + '" y="' + y + '" width="6" height="6"/>').join(''),
  };
  LENSES.split = bar(9, 11, 22, 0.35) + bar(13, 15, 22) + bar(17, 19, 22, 0.35);
  LENSES.glow = '<circle cx="22" cy="15" r="5"/><circle cx="22" cy="15" r="9" opacity=".35"/><circle cx="22" cy="15" r="13" opacity=".15"/>';
  const wave = (deep, step) => [8, 15, 22].map((y, i) => {
    let d = 'M4 ' + y;
    for (let x = 4; x < 38; x += step) d += 'q' + step / 4 + ' ' + -deep + ' ' + step / 2 + ' 0t' + step / 2 + ' 0';
    return line(d, 2, [0, 0.7, 0.45][i]);
  }).join('');
  Object.assign(LENSES, { 'wave.light': wave(1.6, 18), 'wave.usual': wave(4, 18), 'wave.strong': wave(8, 18), 'wave.fast': wave(4.5, 9) });
  // Each: (id, read, control, colours of the style) → HTML.
  const SAMPLE = {
    box(id, read, c, colors) {
      const v = name => read(c.at + '.' + name);
      const text = '<b class="t"></b>';
      if (!v('on') && c.say !== 'tag') return text;
      const round = Math.min(12, num(v('radius')) * 0.6);
      const sharp = v('sharp') || [];
      const radius = CORNERS.map(k => (sharp.includes(k) ? num(v('sharpRadius')) * 0.5 : round) + 'px').join(' ');
      const shade = (name, inset) => {
        const a = num(v(name + '.alpha'));
        return a ? (inset ? 'inset ' : '') + num(v(name + '.x')) * 0.6 + 'px ' + num(v(name + '.y')) * 0.6 + 'px ' + num(v(name + '.blur')) * 0.5 + 'px ' + num(v(name + '.spread')) * 0.5 + 'px rgba(0,0,0,' + a / 100 + ')' : '';
      };
      const lit = num(v('glow.size')) ? '0 0 ' + num(v('glow.size')) * 0.6 + 'px ' + num(v('glow.size')) * 0.12 + 'px ' + plainInk(v('glow.paint'), colors) : '';
      const out = [lit, shade('shadow')].filter(Boolean).join(',');
      const cutTo = { cut: 'polygon(7px 0,100% 0,100% calc(100% - 7px),calc(100% - 7px) 100%,0 100%,0 7px)', slant: 'polygon(7px 0,100% 0,calc(100% - 7px) 100%,0 100%)' }[v('shape')];
      const wide = num(v('border'));
      const side = v('stripe');
      const thick = Math.max(2, num(v('stripeWidth')) * 0.7);
      const gap = v('stripeInset') ? '5px' : '0';
      const stripe = s => '<b style="background:' + plainInk(typeof v('stripePaint') === 'string' ? v('stripePaint') : 'accent', colors) + ';' + (s === 'left' || s === 'right' ? 'top:' + gap + ';bottom:' + gap + ';width:' + thick + 'px;' : 'left:' + gap + ';right:' + gap + ';height:' + thick + 'px;') + s + ':0"></b>';
      const tail = v('tail');
      const tailAt = { left: 'left:-3px;top:9px', right: 'right:-3px;top:9px', topLeft: 'left:7px;top:-3px', top: 'left:20px;top:-3px', topRight: 'right:7px;top:-3px', bottomLeft: 'left:7px;bottom:-3px', bottom: 'left:20px;bottom:-3px', bottomRight: 'right:7px;bottom:-3px' }[tail];
      const back = paintCss(v('paint'), colors);
      return (tailAt ? '<b class="k" style="' + tailAt + ';background:' + back + '"></b>' : '')
        + '<b class="f" style="border-radius:' + radius + (out ? ';box-shadow:' + out : '') + '"></b>'
        + '<b class="f" style="overflow:hidden;border-radius:' + radius + (cutTo ? ';clip-path:' + cutTo : '') + '">'
        + '<b class="f" style="background:' + back + ';opacity:' + num(v('alpha')) / 100 + '"></b>'
        + (num(v('washAlpha')) ? '<b class="f" style="background:' + fadeCss(v('wash'), colors) + ';opacity:' + num(v('washAlpha')) / 100 + '"></b>' : '')
        + (side && side !== 'none' ? (side === 'both' ? stripe('left') + stripe('right') : stripe(side)) : '') + '</b>'
        + (wide || shade('inner', true) ? '<b class="f" style="border-radius:' + radius + (wide ? ';border:' + Math.max(1, wide * 0.8) + 'px ' + (v('edge') === 'double' ? 'double' : v('edge') === 'bevel' ? 'outset' : 'solid') + ' ' + plainInk(v('borderPaint'), colors) + ';opacity:' + num(v('borderAlpha')) / 100 : '')
          + (shade('inner', true) ? ';box-shadow:' + shade('inner', true) : '') + '"></b>' : '')
        + text.replace('class="t"', 'class="t" style="background:' + plainInk(typeof read('card.text.face.paint') === 'string' ? read('card.text.face.paint') : 'text', colors) + '"');
    },
    face(id, read, c, colors) {
      const v = name => read(c.at + '.' + name);
      const p = v('paint');
      const run = p && p.fade ? '<linearGradient id="lk-run">' + p.fade.map((ink, i) => '<stop offset="' + i / (p.fade.length - 1) + '" stop-color="' + plainInk(ink, colors) + '"/>').join('') + '</linearGradient>' : '';
      const many = { user: ['#ff8a8a', '#6bc4ff'], soft: ['#ffb9b9', '#b3dcff'], platform: ['#ff4e45', '#a970ff'] }[p];
      const css = many ? many : [run ? 'url(#lk-run)' : plainInk(p && p.any ? p.any[0] : p, colors)];
      const shade = ['haze', 'shadow'].map(name => (num(v(name + '.alpha')) ? 'drop-shadow(' + num(v(name + '.x')) + 'px ' + num(v(name + '.y')) + 'px ' + num(v(name + '.blur')) * 0.4 + 'px rgba(0,0,0,' + num(v(name + '.alpha')) / 100 + '))' : '')).join(' ');
      const lit = num(v('glow.size')) ? ' drop-shadow(0 0 ' + num(v('glow.size')) * 0.3 + 'px ' + plainInk(v('glow.paint'), colors) + ')' : '';
      const out = num(v('outline'));
      const word = t('ready.letters');
      const style = 'font-size="21" font-family="var(--font)" font-weight="' + num(v('weight')) + '" stroke-linejoin="round" paint-order="stroke"' + (out ? ' stroke="' + plainInk(v('outlinePaint'), colors) + '" stroke-width="' + out * 1.5 + '"' : '');
      return '<svg viewBox="0 0 60 30" width="60" height="30" style="filter:' + (shade + lit || 'none') + '"><defs>' + run + '</defs>'
        + '<text x="30" y="22" text-anchor="middle" ' + style + '>' + (css[1] ? '<tspan fill="' + css[0] + '">' + word[0] + '</tspan><tspan fill="' + css[1] + '">' + word[1] + '</tspan>' : '<tspan fill="' + css[0] + '">' + word + '</tspan>') + '</text></svg>';
    },
    sign: (id, read, c, colors) => '<svg viewBox="0 0 60 30" width="60" height="30"><text x="30" y="24" text-anchor="middle" font-size="25" fill="' + plainInk(read(c.at + '.face.paint'), colors) + '">'
      + String(read(c.at + '.text')).replace(/[<&]/g, '') + '</text></svg>',
    lens(id, read, c) {
      if (c.say === 'tone') return '<b class="c" style="filter:hue-rotate(' + num(read(c.at + '.hue')) + 'deg) grayscale(' + num(read(c.at + '.gray')) / 100 + ')"></b>';
      return '<svg viewBox="0 0 44 30" width="44" height="30" fill="currentColor">' + (LENSES[c.say + '.' + id] || LENSES[id] || LENSES[c.say + '.usual']) + '</svg>';
    },
    tilt(id, read, c) {
      const mixed = num(read(c.at + '.jitter'));
      const plate = css => '<b class="p" style="transform:' + css + '"><b></b><b></b></b>';
      if (c.say === 'lean') return mixed ? '<b class="s" style="transform:rotate(' + -mixed + 'deg)"></b><b class="s" style="transform:rotate(' + mixed * 0.7 + 'deg)"></b>' : plate('rotate(' + num(read(c.at + '.turn')) * 2 + 'deg)');
      return plate(tiltCss(num(read(c.at + '.tiltY')) * 1.4, num(read(c.at + '.tiltX')) * 1.4, num(read(c.at + '.turn')), 90));
    },
    fade(id, read) {
      const [a, b, l, r] = ['Top', 'Bottom', 'Left', 'Right'].map(k => num(read('scene.fade' + k)));
      const mask = (to, x, y) => 'linear-gradient(' + to + ',transparent,#000 ' + x + '%,#000 ' + (100 - y) + '%,transparent)';
      return '<b class="m" style="-webkit-mask-image:' + (l || r ? mask('to right', l * 1.5, r * 1.5) : mask('to bottom', a * 1.5, b * 1.5)) + '"><b></b><b></b><b></b></b>';
    },
    spot(id, read) {
      const place = read('spot.at');
      const big = num(read('spot.size')) / 100;
      const x = /Left|left/.test(place) ? 'left:4px' : /Right|right/.test(place) ? 'right:4px' : 'left:50%;margin-left:' + -10 * big + 'px';
      const y = /^top/.test(place) ? 'top:4px' : /^bottom/.test(place) ? 'bottom:4px' : 'top:50%;margin-top:' + -4 * big + 'px';
      return '<b class="z"><b style="' + x + ';' + y + ';width:' + 20 * big + 'px;height:' + 8 * big + 'px"></b></b>';
    },
    combo(id, read, c, colors) {
      const on = read('card.frame.on');
      const paint = p => (typeof p === 'string' ? inkCss(p, colors) : paintCss(p, colors));
      const wide = num(read('card.frame.border'));
      return '<b class="n" style="color:' + plainInk(typeof read('combo.count.paint') === 'string' ? read('combo.count.paint') : 'accent', colors) + '">'
        + (on ? '<b class="f" style="background:' + paint(read('card.frame.paint')) + ';opacity:' + num(read('card.frame.alpha')) / 100 + ';border-radius:' + Math.min(12, num(read('card.frame.radius')) * 0.7) + 'px"></b>'
          + (wide ? '<b class="f" style="border:' + Math.max(1, wide * 0.7) + 'px solid ' + plainInk(read('card.frame.borderPaint'), colors) + ';border-radius:' + Math.min(12, num(read('card.frame.radius')) * 0.7) + 'px"></b>' : '') : '') + '<span>×5</span></b>';
    },
  };

  // A movement stands still as a drawing of it, and is played while the mouse is over it or it is the chosen one.
  const arrow = (x, y, turn) => at(x, y, '<path d="M0 5V-4M-3.5-.8 0-4.3 3.5-.8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>', ' rotate(' + turn + ')');
  const STILL = {
    'arrive.none': bar(5, 9, 16) + bar(5, 17, 32, 0.55),
    'arrive.rise': bar(3, 9, 14) + bar(3, 17, 25, 0.55) + arrow(37, 15, 0),
    'arrive.drop': bar(3, 9, 14) + bar(3, 17, 25, 0.55) + arrow(37, 15, 180),
    'arrive.slide': bar(17, 9, 13) + bar(17, 17, 25, 0.55) + arrow(7, 15, 90),
    'arrive.fade': bar(5, 4, 30, 0.15) + bar(5, 12, 30, 0.45) + bar(5, 20, 30),
    'arrive.grow': bar(17, 13, 10) + '<rect x="11" y="8" width="22" height="14" rx="4" fill="none" stroke="currentColor" stroke-width="1.3" opacity=".6"/><rect x="4" y="3" width="36" height="24" rx="6" fill="none" stroke="currentColor" stroke-width="1.3" opacity=".35"/>',
    'arrive.jelly': '<path d="M8 9q14 4 28 0 2 6 0 12-14-3-28 0-2-6 0-12z"/><path d="M10 26.5q12 2.5 24 0" fill="none" stroke="currentColor" stroke-width="1.5" opacity=".5"/>',
    'arrive.flip': '<path d="M11 6h22l5 9H6z" opacity=".5"/><rect x="6" y="17" width="32" height="7" rx="2"/>',
    'arrive.words': bar(4, 13, 9) + bar(16, 13, 13, 0.6) + bar(32, 13, 8, 0.25),
    'arrive.typed': bar(5, 13, 22) + line('M31 8v14', 2),
    'arrive.letters': [5, 11, 17, 23, 29, 35].map((x, i) => '<rect x="' + x + '" y="' + (9 + i * 1.6) + '" width="4" height="8" rx="1.5" opacity="' + (1 - i * 0.15) + '"/>').join(''),
    'leave.none': bar(5, 13, 32) + line('M12 22 32 8', 1.8),
    'leave.fade': bar(5, 4, 30) + bar(5, 12, 30, 0.45) + bar(5, 20, 30, 0.15),
    'leave.slide': bar(17, 9, 13) + bar(17, 17, 25, 0.55) + arrow(7, 15, -90),
    'leave.up': bar(3, 9, 14, 0.55) + bar(3, 17, 25) + arrow(37, 15, 0),
    'leave.shrink': '<rect x="4" y="3" width="36" height="24" rx="6" fill="none" stroke="currentColor" stroke-width="1.3" opacity=".35"/>' + bar(17, 13, 10) + arrow(9, 9, 135) + arrow(35, 21, -45),
    'leave.fall': '<g transform="rotate(18 16 16)">' + bar(5, 10, 14) + bar(5, 17, 22, 0.55) + '</g>' + arrow(37, 17, 180),
    'idle.none': bar(5, 9, 16) + bar(5, 17, 32, 0.55),
    'idle.float': bar(3, 13, 25) + arrow(36, 9, 0) + arrow(36, 21, 180),
    'idle.wave': wave(4, 18),
    'idle.swing': '<rect x="7" y="13" width="30" height="5" rx="2.5" transform="rotate(-14 22 15)" opacity=".5"/><rect x="7" y="13" width="30" height="5" rx="2.5" transform="rotate(14 22 15)"/>',
    'idle.pulse': sheet(12, 10, 20, 10) + '<rect x="6" y="5" width="32" height="20" rx="6" fill="none" stroke="currentColor" stroke-width="1.4" opacity=".5"/>',
    'idle.jelly': '<path d="M8 8q14 4 28 0 2 7 0 14-14-4-28 0-2-7 0-14z"/>',
    'idle.shake': sheet(12, 10, 20, 10) + line('M7 8v14M37 8v14M3 11v8M41 11v8', 1.6, 0.6),
    'idle.flicker': '<path d="M25 2 12 17h9l-3 11 14-16h-9z"/>',
    'idle.spin': sheet(12, 10, 20, 10) + '<path d="M6 19a17 12 0 0 1 6-13M38 11a17 12 0 0 1-6 13" fill="none" stroke="currentColor" stroke-width="1.5" opacity=".6"/>',
    'idle.glitch': bar(9, 5, 24) + bar(15, 13, 24, 0.7) + bar(5, 21, 24, 0.5),
  };
  function still(kind, id) {
    const el = h('span.lk-moving.' + kind + '-' + id, { 'aria-hidden': 'true' }, [h('b'), h('b')]);
    el.insertAdjacentHTML('afterbegin', '<svg viewBox="0 0 44 30" width="40" height="27" fill="currentColor">' + (STILL[kind + '.' + id] || '') + '</svg>'); // only from this file
    return el;
  }
  function tiles(c, env, read, write) {
    const set = PICTURES[c.path];
    const buttons = c.options.map(([v, key]) => {
      const picture = c.moving ? still(c.moving, v)
        : h('span.lk-shape', { 'aria-hidden': 'true' });
      if (set && set[v]) picture.innerHTML = '<svg viewBox="0 0 44 30" width="40" height="27" fill="currentColor">' + set[v] + '</svg>'; // only from this file
      return h('button.lk-tile', { type: 'button', role: 'radio', title: t(key), on: { click: () => write(v) } }, [picture, h('span.lk-word', { text: t(key) })]);
    });
    const r = row(c, env, h('div.lk-tiles', { role: 'radiogroup', 'aria-label': t(c.label) }, buttons), { tall: true });
    return { el: r.el, sync() {
      const v = read();
      buttons.forEach((b, i) => b.setAttribute('aria-checked', String(c.options[i][0] === v)));
      r.own();
    } };
  }

  // Tiles, each of them a place of its own.
  function placed(c, env, key, list, more) {
    const spots = places(env, key, list, more);
    const r = tiles(c, env, () => spots.at, id => { spots.choose(id); if (more.after) more.after(); });
    const reset = resetButton(spots, id => { const one = c.options.find(o => o[0] === id); return one ? t(one[1]) : ''; });
    return { el: h('div.lk-block', [r.el, reset.el]), sync() { spots.settle(); r.sync(); reset.sync(); } };
  }

  // Which of the ready movements this is like.
  function kindOfMove(key, read, usual) {
    const v = k => { const x = read(k); return x === undefined ? usual(k) : x; };
    if (key === 'arrive' && v('unit') === 'word') return 'words';
    if (key === 'arrive' && v('unit') === 'letter') return v('ms') > 60 ? 'letters' : 'typed';
    if (key === 'arrive' && Math.abs(v('flipX') || 0) > 20) return 'flip';
    const x = Math.abs(v('x') || 0), y = v('y') || 0;
    if (key === 'arrive' && v('jelly') > 0 && y > 2 && v('scale') < 100) return 'jelly';
    if (x > Math.abs(y)) return 'slide';
    if (Math.abs(y) > 2) return key === 'arrive' ? (y > 0 ? 'rise' : 'drop') : (y < 0 ? 'up' : 'fall');
    return v('scale') !== 100 && v('scale') !== undefined ? { arrive: 'grow', leave: 'shrink' }[key] : 'fade';
  }
  // Ready movements. Taking one sets all it is made of; its speed can be changed afterwards and it stays the same one.
  function movement(c, env, at, list, key) {
    const all = Array.from(new Set(P.MOVES.concat(...list.map(([, values]) => Object.keys(values)))));
    const usual = k => (env.M.field(at + '.' + k) || {}).default;
    const of = values => all.reduce((o, k) => { o[at + '.' + k] = k in values ? values[k] : usual(k); return o; }, {});
    const empty = () => !P.takesTime(env.read, at);
    // A style may move a little further or faster than the ready ones do: it is still that one that people see.
    const kindOf = () => kindOfMove(key, k => env.read(at + '.' + k), usual);
    return placed(Object.assign({}, c, { path: at, options: list.map(([id]) => [id, key + '.' + id]), moving: key }), env, key,
      list.map(([id, values]) => [id, of(values)]), { guess: kindOf, empty, after: () => (key === 'leave' ? env.farewell() : env.replay()) });
  }

  // ---------------------------------------------------------------- fonts
  function fontList(c, env) {
    const search = h('input.input.small', { type: 'search', placeholder: t('font.search'), 'aria-label': t('font.search'), autocomplete: 'off', spellcheck: 'false' });
    const box = h('div.lk-fonts', { role: 'listbox', 'aria-label': t(c.label), tabindex: '-1' });
    let fonts = null;
    let rows = [];
    // A name is shown in its own letters, but only once it is seen: some computers have hundreds.
    const seen = 'IntersectionObserver' in window ? new IntersectionObserver(list => {
      for (const x of list) if (x.isIntersecting) { x.target.style.fontFamily = '"' + x.target.dataset.font + '", var(--font)'; seen.unobserve(x.target); }
    }, { root: box, rootMargin: '80px' }) : null;
    const add = (name, text) => {
      const b = h('button', { type: 'button', role: 'option', dataset: { font: name }, on: { click: () => env.change({ [c.path]: name }, '') } }, h('span.ellipsis', { text: text || name }));
      rows.push(b);
      box.appendChild(b);
      if (seen && name) seen.observe(b);
    };
    function fill() {
      const word = search.value.trim().toLowerCase();
      box.textContent = '';
      rows = [];
      if (!fonts) { box.appendChild(h('p.hint', { text: I18n.t('common.loading') })); return; }
      const fit = fonts.filter(f => f.name.toLowerCase().includes(word));
      if (!word) add('', t('font.usual'));
      for (const own of [true, false]) {
        const part = fit.filter(f => !!f.own === own);
        if (!part.length) continue;
        box.appendChild(h('p.lk-fonts-of', { text: t(own ? 'font.own' : 'font.computer') }));
        for (const f of part) add(f.name.replace(/["\\]/g, ''));
      }
      if (!fit.length) box.appendChild(h('p.hint', { text: I18n.t('common.empty.noResults') }));
      sync();
    }
    function sync() {
      const now = String(env.read(c.path) || '').split(',')[0].trim();
      for (const b of rows) b.setAttribute('aria-selected', String(b.dataset.font === now));
    }
    search.addEventListener('input', fill);
    fill();
    env.fonts().then(list => {
      fonts = list;
      fill();
      const now = rows.find(b => b.getAttribute('aria-selected') === 'true');
      if (now) box.scrollTop = now.offsetTop - 60;
    });
    return { el: h('div.lk-fontbox', [search, box]), sync, focus() { search.focus({ preventScroll: true }); } };
  }

  // ---------------------------------------------------------------- a list of controls
  const isTile = c => c.kind === 'go' || c.kind === 'own' || c.kind === 'tile' || (c.kind === 'group' && !c.fold);
  function draw(list, env) {
    const el = h('div.lk-list');
    const boxes = [];
    let box = null;
    for (const c of list || []) {
      const tiles = isTile(c);
      if (!box || box.tiles !== tiles) {
        // Of what can be opened in one block only one is open at a time.
        const now = { el: h(tiles ? 'div.lk-set' : 'div.lk-cells'), tiles, drawn: [],
          open(one, below) { for (const [, x] of now.drawn) if (x !== one && !(below && x.below === below) && x.isOpen && x.isOpen()) x.close(); } };
        box = now;
        boxes.push(now);
        el.appendChild(now.el);
      }
      const one = KIND[c.kind](c, env, null, box);
      if (!one) continue;
      box.drawn.push([c, one]);
      box.el.append(...[one.el, one.below].filter(Boolean));
    }
    const sync = () => {
      let any = false;
      for (const b of boxes) {
        let some = false;
        for (const [c, one] of b.drawn) {
          const wanted = !c.when || !!c.when(env.read, env.scope);
          one.el.hidden = !wanted;
          if (one.below) one.below.hidden = !wanted || !one.isOpen();
          if (!wanted) continue;
          some = true;
          if (env.pulled) one.el.classList.toggle('pulled', !!c.path && c.path === env.pulled());
          one.sync();
        }
        b.el.hidden = !some;
        any = any || some;
      }
      return any;
    };
    return { el, sync };
  }

  // A set of colours as a small sign: two colours of it, those that tell it from the other sets of the same style.
  function themeCss(all, one) {
    const of = (x, name) => String((x.colors || {})[name] || '').toLowerCase();
    const kinds = name => new Set(all.map(x => of(x, name))).size;
    const best = ['accent', 'second', 'text'].sort((a, b) => kinds(b) - kinds(a))[0];
    const [a, b] = kinds('base') > 1 || kinds(best) > 1 ? ['base', best] : ['base', 'accent'];
    return 'linear-gradient(135deg, ' + (of(one, a) || '#111111') + ' 50%, ' + (of(one, b) || '#999999') + ' 50%)';
  }

  window.LookControls = { draw, foldKey, paintCss, inkCss, themeCss, isLight, hexOf, hasPart, partsWith, platforms(statuses) { sole = Icons.onePlatform(statuses); }, get sole() { return sole; } };
})();
