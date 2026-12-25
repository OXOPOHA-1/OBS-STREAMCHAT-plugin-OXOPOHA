// The controls of the style editor. Which part has which controls is written down in parts.js; where a value comes from
// and where it goes is up to the page, through `env`:
//   M                    LookModel.create(…)
//   read(path)           what counts for the messages being edited
//   scope                whose look is edited: '' = everybody's (see model.js)
//   pulled()             path of the setting that the frame in the picture changes, where it could be one of several
//   says(path)           whether only these messages have it like this (a dot shows it, a click takes it back)
//   change(values, key)  { path: value, … }, undefined = as it was. Changes with the same key are one step of "undo"
//   colors()             { accent, second, base, text } of the style
//   themes()             ready sets of colours of the style; theme(one) takes one
//   zoom                 { get(), set(percent) }: the size of the whole chat; null = not here
//   fonts()              → Promise of [{ name, own }]
//   upload(file)         → Promise of the address of the picture, '' = did not work
//   box()                path of the box that is the background of this style, '' = none
//   replay()             lets everybody arrive once more in the picture
//   open(part)           shows another part
// LookControls.draw(list, env) → { el, sync() }: sync() after every change, wherever it came from. Nothing is drawn anew
// by it, so a slider that is being pulled stays under the mouse. It says whether there is anything to see.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const P = window.LookParts;
  const { same } = window.LookModel;
  const t = (key, params) => I18n.t('look.' + key, params);
  let ids = 0;
  const newId = () => 'lk' + ++ids;
  const clamp = (v, from, to) => Math.max(from, Math.min(to, v));

  // ---------------------------------------------------------------- numbers and their units
  const isSeconds = f => f.unit === 'ms';
  function numberText(f, c, v) {
    if (typeof v === 'string') return v;
    if (Array.isArray(v)) return v.map(x => I18n.number(x)).join('…');
    if (v === 0 && c.zero) return t(c.zero);
    if (isSeconds(f)) return I18n.number(Math.round(v / 10) / 100) + ' ' + t('unit.s');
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
  const paintName = p => (typeof p === 'string' ? (p[0] === '#' ? '' : t('ink.' + toneOf(p).name)) : p && p.fade ? t('paint.fade') : t('paint.any'));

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

  // One colour, a gradient or several to choose from. get() → the paint, set(paint).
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
    const links = h('div.lk-links', { role: 'group', 'aria-label': t('picker.links') });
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
      links.textContent = '';
      const named = toneOf(inks[at]).name;
      for (const ink of LINKED.includes(named) || HEX.test(named) ? LINKED : LINKED.concat([named])) {
        links.appendChild(h('button.lk-link', { type: 'button', 'aria-pressed': String(named === ink), on: { click: () => put(ink) } },
          [h('i', { style: 'background:' + inkCss(ink, colors) }), h('span', { text: t('ink.' + ink) })]));
      }
      // Nothing to turn in what is black or white by itself.
      tone.el.hidden = HEX.test(named);
      hueTurn.el.hidden = HEX.test(named) || /^on[A-Z]/.test(named);
      tone.sync();
      hueTurn.sync();
      field.set(plainInk(inks[at], colors));
      field.el.classList.toggle('dim', !HEX.test(inks[at]));
      if (extraOf !== kind) { extraOf = kind; drawExtra(kind); }
      if (extras) extras.sync();
    }
    el.append(tabs, stops, links, tone.el, hueTurn.el, field.el, extra);
    sync();
    return { el, sync };
  }

  // ---------------------------------------------------------------- the frame of a control
  // Label on the left, control on the right. `path` puts the dot in front of what only these messages have.
  function row(c, env, control, more) {
    const id = more && more.id;
    const name = h(id ? 'label.lk-label' : 'span.lk-label', id ? { for: id } : {}, h('span', { text: t(c.label) }));
    const back = h('button.lk-own', { type: 'button', hidden: true, title: t('own'), 'aria-label': t('own') });
    const el = h('div.lk-row' + (more && more.tall ? '.tall' : ''), [back, name, control]);
    if (c.path) {
      back.addEventListener('click', () => env.change({ [c.path]: undefined }, ''));
      name.addEventListener('dblclick', () => env.change({ [c.path]: undefined }, ''));
    }
    return { el, name, own() { back.hidden = !(c.path && env.scoped && env.says(c.path)); } };
  }

  const KIND = {
    slider(c, env, io) {
      const f = (io && io.field) || env.M.field(c.path) || { min: c.soft[0], max: c.soft[1], step: 1, unit: '' };
      const read = (io && io.read) || (() => env.read(c.path));
      const write = (io && io.write) || (v => env.change({ [c.path]: v }, c.path));
      const id = newId();
      const range = h('input', { type: 'range', id, step: String(f.step || 1) });
      const num = h('input.lk-num', { type: 'text', autocomplete: 'off', spellcheck: 'false', 'aria-label': t(c.label) });
      const r = row(c, env, h('div.lk-slide', [h('div.range', range), num]), { id });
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
        range.style.setProperty('--p', (to > from ? clamp((value - from) / (to - from), 0, 1) * 100 : 0) + '%');
        r.el.classList.toggle('formula', !plain);
        num.value = numberText(f, c, v);
        num.style.width = clamp(num.value.length * 7.2 + 18, 52, 96) + 'px';
      };
      range.addEventListener('input', () => write(Number(range.value)));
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
        write(clamp(read() + by * (f.step || 1) * (e.shiftKey ? 10 : 1), f.min, f.max));
      });
      return { el: r.el, sync };
    },

    weight(c, env) { return KIND.slider(Object.assign({ soft: [300, 900] }, c), env); },

    switch(c, env, io) {
      const id = newId();
      const read = (io && io.read) || (() => env.read(c.path));
      const write = (io && io.write) || (v => env.change({ [c.path]: v }, ''));
      const input = h('input.switch', { type: 'checkbox', id });
      const r = row(c, env, h('div.lk-end', input), { id });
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
        const r = row(c, env, h('div.lk-end', h('div.seg.small', { role: 'radiogroup', 'aria-label': t(c.label) }, buttons)));
        return { el: r.el, sync() {
          const v = read();
          buttons.forEach((b, i) => b.setAttribute('aria-checked', String(c.options[i][0] === v)));
          r.own();
        } };
      }
      const text = h('span.ellipsis');
      const button = h('button.btn.small.lk-select', { type: 'button', 'aria-haspopup': 'menu' }, [text, icon('chevron-down', 14)]);
      const r = row(c, env, h('div.lk-end', button));
      button.addEventListener('click', () => {
        const v = read();
        Api.menu(button, c.options.map(([value, key]) => ({ label: t(key), checked: value === v, run: () => write(value) })),
          { align: 'end', label: t(c.label) });
      });
      return { el: r.el, sync() {
        const now = c.options.find(o => o[0] === read());
        text.textContent = now ? t(now[1]) : '—';
        r.own();
      } };
    },

    paint(c, env, io) {
      const read = (io && io.read) || (() => env.read(c.path));
      const write = (io && io.write) || (v => env.change({ [c.path]: v }, c.path));
      const chip = h('i');
      const text = h('span');
      const button = h('button.lk-swatch', { type: 'button', 'aria-expanded': 'false', 'aria-label': t(c.label) }, [text, chip]);
      const r = row(c, env, h('div.lk-end', button));
      const box = h('div.lk-unfold', { hidden: true });
      let picker = null;
      button.addEventListener('click', () => {
        const open = box.hidden;
        box.hidden = !open;
        button.setAttribute('aria-expanded', String(open));
        if (open && !picker) { picker = paintPicker(read, write, env); box.appendChild(picker.el); } else if (open) picker.sync();
      });
      return { el: h('div', [r.el, box]), sync() {
        const p = read();
        chip.style.background = paintCss(p, env.colors());
        text.textContent = paintName(p);
        r.own();
        if (picker && !box.hidden) picker.sync();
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
      const r = row(c, env, h('div.lk-end.wide', input), { id, tall: true });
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
      const r = row(c, env, h('div.lk-end.wide', input), { id, tall: c.area });
      input.addEventListener('input', () => env.change({ [c.path]: input.value }, c.path));
      return { el: r.el, sync() {
        const v = env.read(c.path) || '';
        if (input.value !== v) input.value = v;
        r.own();
      } };
    },

    font(c, env) {
      const text = h('span.ellipsis');
      const button = h('button.btn.small.lk-select', { type: 'button', 'aria-expanded': 'false', 'aria-label': t(c.label) }, [text, icon('chevron-down', 14)]);
      const r = row(c, env, h('div.lk-end', button));
      const box = h('div.lk-unfold', { hidden: true });
      let list = null;
      button.addEventListener('click', async () => {
        const open = box.hidden;
        box.hidden = !open;
        button.setAttribute('aria-expanded', String(open));
        if (!open) return;
        if (!list) {
          list = fontList(c, env);
          box.appendChild(list.el);
        }
        list.sync();
        list.focus();
      });
      return { el: h('div', [r.el, box]), sync() {
        const v = env.read(c.path) || '';
        const name = v.split(',')[0].trim();
        text.textContent = name || t('font.usual');
        text.style.fontFamily = name ? '"' + name.replace(/["\\]/g, '') + '", var(--font)' : '';
        r.own();
        if (list && !box.hidden) list.sync();
      } };
    },

    // One font for everything that is written.
    fonts(c, env) {
      const all = ['text', 'name', 'time', 'title', 'value'].map(p => 'card.' + p + '.face.font');
      return KIND.font(Object.assign({}, c, { path: all[0] }), Object.assign({}, env, {
        change: (values, key) => env.change(Object.fromEntries(all.map(p => [p, values[all[0]]])), key),
      }));
    },

    picture(c, env) {
      const shown = h('span.lk-picture', icon('image', 18));
      const file = h('input', { type: 'file', accept: 'image/png,image/jpeg,image/gif,image/webp', hidden: true });
      const choose = h('button.btn.small', { type: 'button', on: { click: () => file.click() } }, h('span', { text: t('picture.choose') }));
      const none = h('button.btn.small.icon.ghost', { type: 'button', title: t('picture.remove'), 'aria-label': t('picture.remove'),
        on: { click: () => env.change({ [c.path]: '' }, '') } }, icon('close', 16));
      const r = row(c, env, h('div.lk-end', [shown, choose, none, file]));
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
        shown.classList.toggle('empty', !v);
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
      const r = row(c, env, h('div.lk-end', box));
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
      const r = row(c, env, h('div.lk-end', h('div.lk-place', { role: 'radiogroup', 'aria-label': t(c.label) }, buttons)));
      return { el: r.el, sync() {
        const v = env.read(c.path);
        buttons.forEach((b, i) => b.setAttribute('aria-checked', String(PLACES[i] === v)));
        r.own();
      } };
    },

    // The four colours everything else is made of, and ready sets of them.
    colors(c, env) {
      const NAMES = ['accent', 'second', 'base', 'text'];
      const ready = h('div.lk-themes', { role: 'group', 'aria-label': t('themes') });
      const el = h('div.lk-colors');
      const box = h('div.lk-unfold', { hidden: true });
      let open = '';
      const field = colorField(hex => env.change({ ['colors.' + open]: hex }, 'colors.' + open));
      box.appendChild(field.el);
      const buttons = NAMES.map(name => {
        const b = h('button.lk-main-color', { type: 'button', 'aria-expanded': 'false', on: { click: () => {
          open = open === name ? '' : name;
          sync();
        } } }, [h('i'), h('span', { text: t('ink.' + name) })]);
        el.appendChild(b);
        return b;
      });
      function sync() {
        const colors = env.colors();
        NAMES.forEach((name, i) => {
          buttons[i].firstChild.style.background = colors[name];
          buttons[i].setAttribute('aria-expanded', String(open === name));
        });
        box.hidden = !open;
        if (open) field.set(colors[open]);
        const themes = env.themes ? env.themes() : [];
        ready.hidden = themes.length < 2;
        ready.textContent = '';
        for (const one of themes) {
          const on = NAMES.every(n => String(one.colors[n]).toLowerCase() === String(colors[n]).toLowerCase());
          ready.appendChild(h('button.lk-theme', { type: 'button', title: one.name, 'aria-label': one.name, 'aria-pressed': String(on), on: { click: () => env.theme(one) } },
            h('i', { style: 'background:' + themeCss(themes, one) })));
        }
      }
      return { el: h('div.lk-block', [ready, el, box]), sync };
    },

    // The size of the whole chat: belongs to the chat in OBS, not to the style.
    zoom(c, env) {
      if (!env.zoom) return null;
      return KIND.slider(c, env, { field: { min: 50, max: 300, step: 5, unit: '%' }, read: env.zoom.get, write: env.zoom.set });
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
        const b = h('button.lk-chip', { type: 'button', dataset: { name } }, [h('span', { text: t('shown.' + name) })]);
        box.appendChild(b);
        return b;
      });
      sortable(box, () => env.change({ [path]: mix(Array.from(box.children).map(b => b.dataset.name).filter(n => parts().includes(n))) }, ''),
        b => toggle(b.dataset.name));
      // The rest of the line (what an event is called, how much) keeps its place among them.
      function mix(order) {
        const left = order.slice();
        return parts().map(n => (P.SHOWN.includes(n) ? left.shift() : n));
      }
      function toggle(name) { env.change(partsWith(env.read, name, !has(name)), ''); }
      const r = row(Object.assign({ path }, c), env, box, { tall: true });
      return { el: r.el, sync() {
        const list = parts();
        for (const b of chips) b.setAttribute('aria-pressed', String(has(b.dataset.name)));
        // In the order of the line, what is not shown at its usual place behind.
        const order = list.filter(n => P.SHOWN.includes(n)).concat(P.SHOWN.filter(n => !list.includes(n)));
        order.forEach((n, i) => { const b = chips.find(x => x.dataset.name === n); if (box.children[i] !== b) box.insertBefore(b, box.children[i] || null); });
        r.own();
      } };
    },

    has(c, env) {
      return KIND.switch(Object.assign({}, c, { path: 'card.parts' }), env,
        { read: () => hasPart(env.read, c.value), write: on => env.change(partsWith(env.read, c.value, on), '') });
    },

    // Where "Donation · 500" stands: above the message, in its line, or nowhere.
    eventPlace(c, env) {
      const options = [['above', 'eventPlace.above'], ['text', 'eventPlace.text'], ['amount', 'eventPlace.amount'], ['none', 'eventPlace.none']];
      return KIND.pick(Object.assign({ options, path: 'card.titleAt' }, c), env);
    },

    // `few`: only the first ones, and the one in use.
    arrive(c, env) { return movement(c, env, 'motion.arrive', P.ARRIVE, 'arrive', c.few); },
    leave(c, env) { return movement(c, env, 'motion.leave', P.LEAVE, 'leave'); },
    idle(c, env) {
      const now = () => { const list = env.read('motion.idle') || []; return !list.length ? 'none' : list.length === 1 ? list[0].kind : ''; };
      return tiles(Object.assign({}, c, { path: 'motion.idle', options: P.IDLE.map(v => [v, 'idle.' + v]), moving: 'idle' }), env, now,
        v => env.change({ 'motion.idle': v === 'none' ? [] : [{ kind: v }] }, ''));
    },

    // What drifts through the picture. A kind comes with its own numbers and colours; they can be changed afterwards.
    air(c, env) {
      return tiles(Object.assign({ options: P.AIR.map(([v]) => [v, 'air.' + v]) }, c), env, () => env.read(c.path), kind => {
        const values = { [c.path]: kind };
        for (const [k, v] of Object.entries(P.AIR.find(a => a[0] === kind)[1])) values['scene.air.' + k] = v;
        env.change(values, '');
      });
    },

    group(c, env) {
      const id = newId();
      const on = c.on;
      const isOn = () => {
        if (!on) return true;
        const v = env.read(on.path);
        return !(v === on.off || v === undefined || (on.off === '' && !v));
      };
      const inner = draw(c.items, env);
      const body = h('div.lk-body', { id, hidden: true }, inner.el);
      const chevron = icon('chevron-down', 16);
      const head = h('button.lk-head', { type: 'button', 'aria-expanded': 'false', 'aria-controls': id }, [h('span.ellipsis', { text: t(c.label) }), chevron]);
      const input = on ? h('input.switch', { type: 'checkbox', 'aria-label': t(c.label) }) : null;
      const unfold = open => {
        body.hidden = !open;
        head.setAttribute('aria-expanded', String(open));
        if (open) inner.sync();
      };
      head.addEventListener('click', () => unfold(body.hidden));
      let last;
      if (input) input.addEventListener('change', () => {
        if (!input.checked) last = env.read(on.path);
        // A picture has nothing to be turned on with: it opens, and the picture is chosen there.
        const value = input.checked ? (last !== undefined && last !== on.off ? last : on.on) : on.off;
        const along = input.checked ? {} : Object.fromEntries((on.along || []).map(path => [path, undefined]));
        if (value !== null) env.change(Object.assign({ [on.path]: value }, along), '');
        unfold(input.checked);
        if (value === null) sync();
      });
      function sync() {
        if (input) input.checked = isOn() || (on.on === null && !body.hidden);
        if (!body.hidden) inner.sync();
      }
      return { el: h('section.lk-group', [h('div.lk-headrow', [head, input]), body]), sync };
    },

    go(c, env) {
      const part = P.find(c.part);
      const note = h('span.lk-note.ellipsis');
      const el = h('button.lk-go', { type: 'button', on: { click: () => env.open(c.part) } },
        [icon((c.icon || part.icon), 18), h('span.ellipsis', { text: t('part.' + c.part) }), note, icon('chevron-right', 16)]);
      return { el, sync() { note.textContent = c.note ? c.note(env) : ''; } };
    },
  };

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
  const hasPart = (read, name) => beside(read, name) || (read('card.parts') || []).includes(name);
  function partsWith(read, name, on) {
    const values = { 'card.parts': withPart(read('card.parts') || [], name, on) };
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
  function tiles(c, env, read, write) {
    const set = PICTURES[c.path];
    const buttons = c.options.map(([v, key]) => {
      const picture = c.moving ? h('span.lk-moving.' + c.moving + '-' + v, { 'aria-hidden': 'true' }, [h('b'), h('b')])
        : h('span.lk-shape', { 'aria-hidden': 'true' });
      if (set && set[v]) picture.innerHTML = '<svg viewBox="0 0 44 30" width="44" height="30" fill="currentColor">' + set[v] + '</svg>'; // only from this file
      return h('button.lk-tile', { type: 'button', role: 'radio', on: { click: () => write(v) } }, [picture, h('span', { text: t(key) })]);
    });
    const r = row(c, env, h('div.lk-tiles', { role: 'radiogroup', 'aria-label': t(c.label) }, buttons), { tall: true });
    return { el: r.el, sync() {
      const v = read();
      buttons.forEach((b, i) => b.setAttribute('aria-checked', String(c.options[i][0] === v)));
      r.own();
    } };
  }

  // Ready movements. Taking one sets all it is made of; its speed can be changed afterwards and it stays the same one.
  function movement(c, env, at, list, key, few) {
    const all = Array.from(new Set([].concat(...list.map(([, values]) => Object.keys(values)))));
    const usual = k => (env.M.field(at + '.' + k) || {}).default;
    const of = values => all.reduce((o, k) => { o[at + '.' + k] = k in values ? values[k] : usual(k); return o; }, {});
    const now = () => {
      if (env.read(at + '.ms') === 0) return 'none';
      const found = list.find(([id, values]) => id !== 'none' && all.every(k => k === 'ms' || same(env.read(at + '.' + k), of(values)[at + '.' + k])));
      return found ? found[0] : '';
    };
    const first = now();
    const shown = few ? list.filter(([id], i) => i < few || id === first) : list;
    if (few && shown.length > few) shown.splice(few - 1, 1);
    return tiles(Object.assign({}, c, { path: at, options: shown.map(([id]) => [id, key + '.' + id]), moving: key }), env, now, id => {
      env.change(of(list.find(x => x[0] === id)[1]), '');
      env.replay();
    });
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
  function draw(list, env) {
    const el = h('div.lk-list');
    const drawn = [];
    for (const c of list || []) {
      const one = KIND[c.kind](c, env);
      if (!one) continue;
      drawn.push([c, one]);
      el.appendChild(one.el);
    }
    const sync = () => {
      let any = false;
      for (const [c, one] of drawn) {
        const wanted = !c.when || !!c.when(env.read, env.scope);
        one.el.hidden = !wanted;
        if (!wanted) continue;
        any = true;
        if (env.pulled) one.el.classList.toggle('pulled', !!c.path && c.path === env.pulled());
        one.sync();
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

  window.LookControls = { draw, paintCss, inkCss, themeCss, isLight, hexOf, hasPart, partsWith };
})();
