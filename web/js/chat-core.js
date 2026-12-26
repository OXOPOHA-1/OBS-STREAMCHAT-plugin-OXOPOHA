// The message list engine shared by the overlay (js/overlay.js) and the dock (js/dock.js).
//
// One global, Chat:
//   Chat.create(el, opts)       → an instance that draws a live chat into `el` (see "instance" below)
//   Chat.DEFAULTS               the default look (mirrors FIELDS in crates/core/src/look.rs)
//   Chat.normalizeLook(input)   a valid look from untrusted input (unknown keys dropped)
//   Chat.lookFromQuery(params)  look keys found in a URLSearchParams (overrides for one page)
//   Chat.samples()              three sample messages in the page language (previews, style gallery)
//   Chat.checkBuild(build, busy)  reloads the page when the engine was updated (see below);
//                               Chat.tryReload() retries a postponed reload (the dock when it goes idle)
//   Chat.pageId(prefix)         a page id kept across reloads of the same OBS source
//   Chat.scopeCss(css, scope)   custom CSS limited to one instance (used by `scopeCss: true`)
//   Chat.reporter(kind, pid)    sends page errors to the engine for diagnostic reports
//   Chat.readable(color, light) a name colour that reads on a dark (or light) background
//   Chat.pics                   the shared image waiting/retry machinery (`pic` events)
//
// How the look is applied: every look key becomes a CSS variable or a class on `el` (css/chat.css),
// so moving a slider never rebuilds rows. Rows are rebuilt only when the *set* of visible messages
// changes (platforms, events, commands, max, fade time, hidden users, filters, repeats).
//
// What keeps it fast: the DOM holds at most `max` rows; a new message with
// pictures waits for them (at most 2 s) so it never flashes empty; the dock scrolls at most once per
// frame; no layout is read while writing rows (except in the dock while it holds still, see
// "dock scrolling").
//
// Texts come from the `chat` dictionary (and `dock` for the dock's own labels, passed in by dock.js).
// Viewer text reaches the DOM only through textContent and attribute setters.
(function () {
  'use strict';

  // ---------------------------------------------------------------- look
  const PLATFORMS = ['youtube', 'twitch', 'kick'];
  // [key, kind, a, b]: int → min, max; choice → options; text → max length
  // What a kind of event does on stream (look keys evPaid, evSubs, evRaids, evOther).
  const EV_MODES = ['show', 'plain', 'hide'];
  // Where a card goes (featLayout, comboLayout): pushing the chat, a kept free place, over the chat.
  const PLACES = ['push', 'reserve', 'over'];
  const EV_GROUP = { superchat: 'evPaid', bits: 'evPaid', sub: 'evSubs', member: 'evSubs', raid: 'evRaids' };
  const FIELDS = [
    ['theme', 'choice', ['columns', 'inline', 'cards', 'bubbles']],
    ['align', 'choice', ['bottom', 'top']],
    ['gap', 'int', 0, 32], ['pad', 'int', 0, 32], ['namew', 'int', 10, 80],
    ['bgColor', 'color'], ['bg', 'int', 0, 100], ['radius', 'int', 0, 32], ['border', 'int', 0, 6], ['borderColor', 'color'],
    ['accent', 'choice', ['none', 'platform', 'user', 'custom']], ['accentColor', 'color'], ['accentSide', 'choice', ['left', 'right', 'both']],
    ['accentShape', 'choice', ['edge', 'bar']], ['accentWidth', 'int', 1, 12], ['accentRound', 'int', 0, 100],
    ['font', 'font'], ['size', 'int', 8, 80], ['weight', 'int', 100, 900], ['color', 'color'],
    ['shadow', 'int', 0, 3], ['shadowColor', 'color'], ['emote', 'int', 100, 300],
    ['nameColor', 'choice', ['user', 'platform', 'custom']], ['nameCustom', 'color'],
    ['upper', 'bool'], ['at', 'bool'], ['icons', 'bool'], ['badges', 'bool'], ['avatars', 'bool'],
    ['max', 'int', 1, 200], ['hide', 'int', 0, 3600], ['p', 'platforms'], ['nocmd', 'bool'],
    ['via', 'choice', ['mark', 'plain', 'hide']],
    ['evPaid', 'choice', EV_MODES], ['evSubs', 'choice', EV_MODES], ['evRaids', 'choice', EV_MODES], ['evOther', 'choice', EV_MODES],
    ['anim', 'choice', ['none', 'fade', 'slide', 'left', 'right', 'pop', 'fly', 'type']],
    ['animSpeed', 'choice', ['fast', 'normal', 'slow']],
    ['comboPos', 'choice', ['bottom', 'top']], ['comboLayout', 'choice', PLACES], ['comboSpace', 'int', 5, 50],
    ['comboSec', 'int', 2, 30], ['comboSize', 'int', 100, 250],
    ['comboBgColor', 'color'], ['comboBg', 'int', 0, 100], ['comboTint', 'choice', ['tiers', 'custom']], ['comboTintColor', 'color'], ['comboGlow', 'bool'],
    ['featured', 'choice', ['top', 'bottom', 'off']], ['featLayout', 'choice', PLACES], ['featSpace', 'int', 10, 60],
    ['css', 'text', 20000],
  ];
  const DEFAULTS = Object.freeze({
    theme: 'columns', align: 'bottom', gap: 4, pad: 8, radius: 8, namew: 40,
    bgColor: '#000000', bg: 60, border: 0, borderColor: '#ffffff', accent: 'none', accentColor: '#ffb020', accentSide: 'left', accentShape: 'edge', accentWidth: 4, accentRound: 100,
    font: 'Segoe UI', size: 20, weight: 700, color: '#ffffff', shadow: 2, shadowColor: '#000000', emote: 100,
    nameColor: 'user', nameCustom: '#ffffff', upper: false, at: true, icons: true, badges: true, avatars: false,
    max: 30, hide: 0, p: 'youtube,twitch,kick', nocmd: true, via: 'mark',
    evPaid: 'show', evSubs: 'show', evRaids: 'show', evOther: 'show',
    anim: 'slide', animSpeed: 'normal', comboPos: 'bottom', comboLayout: 'push', comboSpace: 15, comboSec: 6, comboSize: 140,
    comboBgColor: '#14161b', comboBg: 86, comboTint: 'tiers', comboTintColor: '#ffd23f', comboGlow: true,
    featured: 'top', featLayout: 'push', featSpace: 25, css: '',
  });
  // Global keys merged into every look by the engine: hidden users and how long
  // "show on screen" stays.
  const GLOBAL_KEYS = ['bots', 'featuredSec', 'featuredOn'];

  function cleanColor(v) {
    const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(String(v == null ? '' : v).trim());
    if (!m) return undefined;
    const x = m[1].length === 3 ? m[1].split('').map(c => c + c).join('') : m[1];
    return '#' + x.toLowerCase();
  }
  function cleanValue(field, v) {
    const kind = field[1];
    if (v === undefined || v === null) return undefined;
    switch (kind) {
      case 'bool': return v === true || v === 1 || v === '1' || v === 'true';
      case 'int': {
        const n = typeof v === 'number' ? v : typeof v === 'string' && v.trim() ? Number(v.trim()) : typeof v === 'boolean' ? Number(v) : NaN;
        return Number.isFinite(n) ? Math.round(Math.min(field[3], Math.max(field[2], n))) : undefined;
      }
      case 'choice':
        if (typeof v === 'string' && field[2].includes(v)) return v;
        if (field[0] === 'anim' && typeof v === 'boolean') return v ? 'slide' : 'none'; // looks of version 1
        return undefined;
      case 'color': return typeof v === 'string' ? cleanColor(v) : undefined;
      case 'font': {
        const s = typeof v === 'string' ? v.trim() : '';
        return /^[\p{L}\p{N} _-]{1,40}$/u.test(s) ? s : undefined;
      }
      case 'text': return typeof v === 'string' ? Array.from(v).slice(0, field[2]).join('') : undefined;
      case 'platforms': {
        if (typeof v !== 'string') return undefined;
        const asked = v.split(',').map(s => s.trim());
        return PLATFORMS.filter(p => asked.includes(p)).join(',');
      }
    }
    return undefined;
  }
  // Like look.rs sanitize(): invalid values fall back to `base`, then to the defaults.
  function normalizeLook(input, base) {
    const src = input && typeof input === 'object' ? input : {};
    const out = {};
    for (const f of FIELDS) {
      let v = cleanValue(f, src[f[0]]);
      // "events": false of older versions: every kind of event shown like any message
      if (v === undefined && EV_MODES === f[2] && src.events === false) v = 'plain';
      if (v === undefined && base) v = cleanValue(f, base[f[0]]);
      out[f[0]] = v === undefined ? DEFAULTS[f[0]] : v;
    }
    return out;
  }
  // Look keys in a page address ("?theme=cards&size=28"): only valid ones are returned. Never custom
  // CSS: any website can open this page with an address of its own making, and CSS that matches the
  // messages could report what it sees by loading pictures from that website.
  function lookFromQuery(params) {
    const out = {};
    for (const f of FIELDS) {
      if (f[0] === 'css' || !params.has(f[0])) continue;
      const v = cleanValue(f, params.get(f[0]));
      if (v !== undefined) out[f[0]] = v;
    }
    return out;
  }

  // ---------------------------------------------------------------- small helpers
  function h(tag, cls, text) {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text != null) el.textContent = text;
    return el;
  }
  // A dictionary text, or `fallback` when the dictionary is missing (the overlay must never show a key).
  function T(key, params, fallback) {
    const I = window.I18n;
    const s = I ? I.t(key, params) : key;
    if (s !== key) return s;
    let f = fallback == null ? '' : String(fallback);
    if (params) f = f.replace(/\{(\w+)\}/g, (m, k) => (params[k] != null ? String(params[k]) : m));
    return f;
  }
  const isColor = c => typeof c === 'string' && /^#[0-9a-f]{3,8}$/i.test(c);
  const nameKey = s => String(s || '').trim().toLowerCase().replace(/^@+/, '');
  // "Zalgo": dozens of combining marks on one letter draw over neighbouring messages.
  const zalgo = t => String(t || '').replace(/(\p{M}{4})\p{M}+/gu, '$1');
  const INVISIBLE = /[\s\p{Cf}\p{Default_Ignorable_Code_Point}⠀]/gu;
  const FLAG = /\p{RI}\p{RI}/u;
  const GOOGLE_PIC = /^https:\/\/(yt\d?\.ggpht\.com|[a-z0-9]+\.googleusercontent\.com|[a-z0-9]+\.gstatic\.com)\//i;
  const BADGE_ORDER = ['broadcaster', 'moderator', 'staff', 'vip', 'member', 'subscriber', 'founder', 'verified', 'og', 'gifter', 'sub_gifter', 'bot'];
  const badgeRank = b => { const i = BADGE_ORDER.indexOf(b && b.type); return i < 0 ? BADGE_ORDER.length : i; };
  const REASONS = ['deleted', 'ban', 'timeout', 'ai', 'clear'];
  function cleanReason(r) {
    if (!r || typeof r !== 'object' || !REASONS.includes(r.type)) return { type: 'deleted' };
    const n = Number(r.minutes);
    return r.type === 'timeout' && Number.isFinite(n) && n > 0 ? { type: r.type, minutes: Math.round(n) } : { type: r.type };
  }
  function cleanFeatured(f) {
    return f && typeof f === 'object'
      ? { current: f.current && typeof f.current === 'object' && f.current.id ? f.current : null, queue: Number(f.queue) || 0, until: Number(f.until) || 0 }
      : { current: null, queue: 0, until: 0 };
  }

  function hexRgb(c) {
    let x = String(c).slice(1);
    if (x.length === 3 || x.length === 4) x = x.slice(0, 3).split('').map(ch => ch + ch).join('');
    const n = parseInt(x.slice(0, 6), 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  function rgba(hex, a) {
    const c = hexRgb(hex);
    return 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',' + a + ')';
  }
  const lin = x => (x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4));
  const luminance = rgb => 0.2126 * lin(rgb[0] / 255) + 0.7152 * lin(rgb[1] / 255) + 0.0722 * lin(rgb[2] / 255);
  function toHsl(rgb) {
    const r = rgb[0] / 255, g = rgb[1] / 255, b = rgb[2] / 255;
    const max = Math.max(r, g, b), min = Math.min(r, g, b);
    let hue = 0, s = 0;
    const l = (max + min) / 2;
    if (max !== min) {
      const d = max - min;
      s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
      hue = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
      hue *= 60;
    }
    return [hue, s, l];
  }
  function fromHsl(hue, s, l) {
    const k = n => (n + hue / 30) % 12;
    const a = s * Math.min(l, 1 - l);
    const f = n => Math.round(255 * (l - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1))));
    return [f(0), f(8), f(4)];
  }
  // Too dark names (#0000FF on Twitch) are lightened for dark backgrounds; too light ones are
  // darkened for light backgrounds (the "light" style, the light dock). Cached: names repeat.
  const colorCache = new Map();
  function readable(c, light) {
    const key = c + (light ? '|l' : '|d');
    let out = colorCache.get(key);
    if (out) return out;
    const src = isColor(c) ? c : '#9ee7b7';
    const rgb = hexRgb(src);
    const lum = luminance(rgb);
    const hsl = toHsl(rgb);
    if (!light) {
      // By perceived brightness, not HSL lightness: pure blue is "medium" in HSL but nearly invisible.
      if (lum >= 0.12) out = src;
      else {
        const to = hsl[0] >= 200 && hsl[0] <= 290 ? 0.74 : 0.62;
        out = 'hsl(' + Math.round(hsl[0]) + ', ' + Math.round(Math.min(hsl[1], 0.9) * 100) + '%, ' + Math.round(Math.max(to, hsl[2]) * 100) + '%)';
      }
    } else if (lum <= 0.17) out = src;
    else {
      let l = Math.min(hsl[2], 0.6);
      const s = Math.min(hsl[1], 0.85);
      let rgb2 = fromHsl(hsl[0], s, l);
      for (let i = 0; i < 20 && luminance(rgb2) > 0.17; i++) { l -= 0.03; rgb2 = fromHsl(hsl[0], s, l); }
      out = 'rgb(' + rgb2.join(',') + ')';
    }
    if (colorCache.size > 600) colorCache.delete(colorCache.keys().next().value);
    colorCache.set(key, out);
    return out;
  }

  // Text outline by strength 0..3 in the chosen colour.
  function shadowOf(n, color) {
    const c = color || '#000000';
    switch (n) {
      case 1: return '0 0 1px ' + rgba(c, 0.9) + ', 0 1px 2px ' + rgba(c, 0.9) + ', 0 0 4px ' + rgba(c, 0.4);
      case 2: return '0 0 1px ' + c + ', 0 0 2px ' + c + ', 1px 1px 2px ' + rgba(c, 0.9) + ', -1px -1px 2px ' + rgba(c, 0.6);
      case 3: return '0 0 2px ' + c + ', 0 0 3px ' + c + ', 2px 2px 3px ' + c + ', -1px -1px 3px ' + c + ', 0 0 6px ' + rgba(c, 0.8);
      default: return 'none';
    }
  }

  // Custom CSS for an instance that shares the page with others (the style gallery): every selector
  // gets the instance's attribute in front; html, body and :root become the instance itself.
  // @media / @supports blocks are scoped inside; @keyframes / @font-face are kept as they are.
  function scopeCss(css, scope) {
    const src = String(css || '').replace(/\/\*[\s\S]*?\*\//g, '');
    let out = '';
    let i = 0;
    const n = src.length;
    const scopeSel = sel => {
      const parts = [];
      let depth = 0, start = 0;
      for (let k = 0; k <= sel.length; k++) {
        const ch = sel[k];
        if (ch === '(' || ch === '[') depth++;
        else if (ch === ')' || ch === ']') depth--;
        else if ((ch === ',' && depth === 0) || k === sel.length) {
          const one = sel.slice(start, k).trim();
          start = k + 1;
          if (!one) continue;
          const root = /^(?::root|html|body)(?=$|[\s.#:[>+~])/i.exec(one);
          parts.push(root ? scope + one.slice(root[0].length) : scope + ' ' + one);
        }
      }
      return parts.join(', ');
    };
    const block = from => {
      // index of the matching "}" for the "{" just before `from`
      let depth = 1;
      for (let k = from; k < n; k++) {
        if (src[k] === '{') depth++;
        else if (src[k] === '}' && --depth === 0) return k;
      }
      return n;
    };
    while (i < n) {
      const open = src.indexOf('{', i);
      const semi = src.indexOf(';', i);
      if (open < 0) break;
      const prelude0 = src.slice(i, semi >= 0 && semi < open ? semi : open).trim();
      if (semi >= 0 && semi < open && prelude0.charAt(0) === '@') { // @import, @charset: dropped when scoped
        i = semi + 1;
        continue;
      }
      const prelude = src.slice(i, open).trim();
      const close = block(open + 1);
      const inner = src.slice(open + 1, close);
      if (/^@(media|supports)\b/i.test(prelude)) out += prelude + ' {\n' + scopeCss(inner, scope) + '}\n';
      else if (prelude.charAt(0) === '@') out += prelude + ' {' + inner + '}\n';
      else if (prelude) out += scopeSel(prelude) + ' {' + inner + '}\n';
      i = close + 1;
    }
    return out;
  }

  // ---------------------------------------------------------------- pictures (shared by all instances)
  // Pictures go through the engine (/pic, see Icons.pic). When one is not ready yet the engine answers
  // with an error and later sends a `pic` event: the picture waits in an empty placeholder of the
  // same size (the row does not jump; after a while the own chat writes the name of an emote there)
  // and is retried with a new address (&v=…) so the browser does not reuse the "still downloading" answer. "Failed for good": emotes become their name as text,
  // badges are removed.
  const picVer = new Map();      // url → version
  const picWaiters = new Map();  // url → Set of images waiting for "ready"
  const picLast = new Map();     // url → the last answer, if it came before the image failed
  function picSrc(u) {
    const s = window.Icons ? window.Icons.pic(u) : u;
    const v = picVer.get(u);
    return v && s.indexOf('/pic?') >= 0 ? s + '&v=' + v : s;
  }
  function picWait(img, u, fallback, char) {
    img._waits = (img._waits || 0) + 1;
    const giveUp = () => {
      clearTimeout(img._waitTimer);
      const at = img._ph && img._ph.parentNode ? img._ph : img;
      img._ph = null;
      if (at.parentNode) { fallback(at); if (typeof img._shown === 'function') img._shown(); }
    };
    if ((img.getAttribute('src') || '').indexOf('/pic?') < 0 || img._waits > 4) return giveUp();
    if (!img._ph && img.parentNode) {
      const ph = document.createElement('span');
      ph.className = img.className + ' pic-wait' + (char ? ' pic-char' : '');
      if (char) ph.textContent = char;
      else if (img.alt) {
        // The own chat says what is missing (css/dock.css): a message of emotes alone would be an empty row.
        ph.dataset.name = img.alt;
        setTimeout(() => {
          if (!ph.isConnected) return;
          ph.classList.add('pic-late');
          if (typeof img._shown === 'function') img._shown();
        }, 5000);
      }
      img.replaceWith(ph);
      img._ph = ph;
    }
    const retry = () => {
      clearTimeout(img._waitTimer);
      img._ver = picVer.get(u) || 0;
      img.onload = () => {
        img.onload = null;
        img.classList.remove('pending');
        if (img._ph && img._ph.parentNode) img._ph.replaceWith(img);
        img._ph = null;
        if (typeof img._shown === 'function') img._shown();
      };
      img.src = picSrc(u);
    };
    const done = (ok, fatal) => {
      if (ok) return retry();
      if (fatal) return giveUp();
      img._waitTimer = setTimeout(retry, 12000); // network: the engine tries again in 10 s
    };
    const last = picLast.get(u);
    if (last && ((picVer.get(u) || 0) > (img._ver || 0) || (!last.ok && Date.now() - last.at < 3000))) return done(last.ok, last.fatal);
    let set = picWaiters.get(u);
    if (!set) picWaiters.set(u, (set = new Set()));
    set.add(img);
    // The engine stays silent too long (the connection was lost): give up.
    img._waitTimer = setTimeout(() => {
      set.delete(img);
      if (!set.size && picWaiters.get(u) === set) picWaiters.delete(u);
      giveUp();
    }, 180000);
    img._done = done;
  }
  function picReady(d) {
    if (!d || typeof d.u !== 'string') return;
    picVer.set(d.u, (picVer.get(d.u) || 0) + 1);
    picLast.set(d.u, { ok: !!d.ok, fatal: !!d.fatal, at: Date.now() });
    if (picLast.size > 500) picLast.delete(picLast.keys().next().value);
    if (picVer.size > 500) picVer.delete(picVer.keys().next().value);
    const set = picWaiters.get(d.u);
    picWaiters.delete(d.u);
    for (const img of set || []) { clearTimeout(img._waitTimer); if (img._done) img._done(!!d.ok, !!d.fatal); }
    // A still replacement became the real animation: update pictures already shown.
    if (d.ok && d.upgraded) for (const img of document.querySelectorAll('img[data-u]')) if (img.dataset.u === d.u) picRefresh(img);
  }
  // The picture got a new version while its message waited for its turn or stayed on screen.
  function picRefresh(img) {
    const u = img.dataset.u, v = picVer.get(u) || 0;
    const last = picLast.get(u);
    if (!u || img._ph || v <= (img._ver || 0) || !(last && last.ok)) return;
    img._ver = v;
    img.src = picSrc(u);
  }
  function makePic(cls, url, alt, title, fallback, char, shown) {
    const img = new Image();
    img.className = cls;
    img.alt = alt || '';
    if (title) img.title = title;
    img.dataset.u = url;
    img._ver = picVer.get(url) || 0;
    img._shown = shown;
    img.onerror = () => picWait(img, url, fallback, char);
    img.src = picSrc(url);
    return img;
  }

  // Platform marks and badge drawings of the own chat. It keeps hundreds of rows, and an inline SVG is a
  // whole little document of its own with a dozen objects behind it. There each kind is one picture that
  // all rows share as their background.
  const markRules = new Set();   // kinds that have their rule
  let markCss = null;
  function mark(kind, name) {
    const cls = 'mark-' + kind + '-' + String(name).replace(/[^\w-]/g, '_');
    if (!markRules.has(cls)) {
      markRules.add(cls);
      const svg = kind === 'p' ? window.Icons.platform(name, { size: 24, label: false }) : window.Icons.badge(name, { size: 24 });
      if (!markCss) markCss = document.head.appendChild(document.createElement('style'));
      markCss.sheet.insertRule('.' + cls + ' { background-image: url("data:image/svg+xml,' + encodeURIComponent(new XMLSerializer().serializeToString(svg)) + '"); }');
    }
    return h('span', 'mark ' + cls);
  }

  // Regional-indicator flags (🇷🇺) are drawn as letters on Windows: show them as pictures, like YouTube.
  function withFlags(parts) {
    const out = [];
    for (const p of parts) {
      if (p.t !== 'text' || p.censor || !FLAG.test(p.v || '')) { out.push(p); continue; }
      let last = 0;
      for (const f of p.v.matchAll(/\p{RI}\p{RI}/gu)) {
        if (f.index > last) out.push({ t: 'text', v: p.v.slice(last, f.index) });
        const code = Array.from(f[0]).map(c => c.codePointAt(0).toString(16)).join('_');
        out.push({ t: 'emote', name: f[0], char: f[0], emoji: true, url: 'https://fonts.gstatic.com/s/e/notoemoji/15.1/' + code + '/72.png' });
        last = f.index + f[0].length;
      }
      if (last < p.v.length) out.push({ t: 'text', v: p.v.slice(last) });
    }
    return out;
  }

  // ---------------------------------------------------------------- the instance
  // opts:
  //   mode: 'overlay' | 'dock'   dock: scrolls, keeps hidden/deleted/filtered rows (dimmed, with a flag)
  //   raw: bool                  dock without filters (messages as they are)
  //   max: number                dock: rows kept on screen (default 400; more while it holds still, see
  //                              "which rows the dock keeps"); the overlay uses look.max
  //   samples: bool              show Chat.samples() while there is nothing else (previews)
  //   scopeCss: bool             apply look.css to this instance only (several instances on one page)
  //   customCss: bool            apply look.css at all (default: true for the overlay, false for the dock)
  //   nameColor(color) → css    the colour of a name; without it css/chat.css chooses between readable() on something
  //                              dark and on something light
  //   flag(m, fx) → [kind, label, title] | null       dock: why a row is not on stream
  //   onAdd(m, live)             a new message entered the store (dock: mentions)
  //   onFeatured(featured)       the "show on screen" state changed
  //   onUnread(on)               dock: new messages arrived below while the person reads history
  //   onUserScroll(near)         dock: the person scrolled; near: the newest message is in view. The page
  //                              decides then whether the chat follows (scroll.stuck)
  //   onRows()                   rows were replaced or removed (dock: refresh the mentions list)
  //   onReplace(old, row)        dock: `row` takes the place of `old`; with another message when it
  //                              collects repeats (compare the data-id)
  //   onDrop(row)                dock: a row left the list because of the row limit
  //   onClear()                  "clear chat"
  let instances = 0;
  function create(el, o) {
    const opts = Object.assign({ mode: 'overlay', raw: false, samples: false, scopeCss: false }, o);
    const dock = opts.mode === 'dock';
    const customCssOn = opts.customCss != null ? !!opts.customCss : !dock;
    const raw = dock && !!opts.raw;
    const SF = window.StreamFilters;
    const uid = 'c' + (++instances);

    el.dataset.chat = uid;
    const list = h('div', 'chat-list');
    el.appendChild(list);
    let featBox = null;
    let cssEl = null;

    let look = normalizeLook({});
    let bots = new Set();
    let botsKey = null;
    let featuredSec = 15;
    let structKey = null;
    let dress = null;                // dock: puts a finished row into the style of the stream (js/dock-style.js)
    const extraClasses = new Set();

    const STORE_MAX = dock ? 500 : 300;
    const HOLD_ROWS = 1500;          // dock: rows in the list while it holds still
    const KEEP_SPECIAL = 200;        // dock: mentions, and events, kept beyond the row limit
    const store = [];
    const seen = new Set();
    const rows = new Map();          // message id → row element
    let filters = { antispam: {} };
    let filtersKey = null;
    let compiled = null;
    const fxCache = new Map();       // message id → StreamFilters.apply result
    let me = [];
    let featured = { current: null, queue: 0, until: 0 };
    let showingSamples = false;
    const early = new Set();         // dock: ids of the messages from before the history (init.kept)
    const comboHeads = new Map();    // rk → { m, row, next }: the row that collects repeats (null: it left)

    const maxRows = () => (dock ? (opts.max || 400) : look.max);
    let skipped = false;             // dock: rows were left out while it held still (see roomInHold)

    // A dock nobody can see (another panel in front of it, OBS minimised) only collects messages. The
    // rows are built once, when it is looked at again.
    let asleep = dock && document.hidden;
    let stale = false;               // the rows are not what they would be if it had been awake
    if (dock) {
      document.addEventListener('visibilitychange', () => {
        asleep = document.hidden;
        if (!asleep && stale) rerender();
      });
    }

    // ------------------------------------------------ look → classes and variables
    // How much slower or faster than normal the entrance plays.
    const animK = () => ({ fast: 0.6, normal: 1, slow: 1.7 })[look.animSpeed] || 1;
    function applyClasses() {
      const c = ['chat', 'mode-' + (dock ? 'dock' : 'overlay'), 'theme-' + (dress ? 'dressed' : look.theme), 'align-' + look.align,
        'accent-' + look.accent, 'bar-' + look.accentSide, 'bar-shape-' + look.accentShape, 'names-' + look.nameColor, 'anim-' + (dock ? 'dock' : look.anim), 'feat-' + look.featured,
        'combo-' + look.comboPos, 'combo-tint-' + look.comboTint, look.comboGlow ? 'combo-glow' : 'combo-flat', 'featl-' + look.featLayout, 'combol-' + look.comboLayout,
        'parts-' + (dock ? 'all' : parts)];
      if (look.upper) c.push('upper');
      if (!look.at) c.push('no-at');
      if (!look.icons) c.push('no-icons');
      if (!look.badges) c.push('no-badges');
      if (look.bg >= 50 && luminance(hexRgb(look.bgColor)) > 0.45) c.push('plate-light');
      if (look.bg > 0 || look.border > 0) c.push('plated');
      for (const x of extraClasses) c.push(x);
      const s = c.join(' ');
      if (el.className !== s) el.className = s;
    }
    function applyVars() {
      const st = el.style;
      const set = (k, v) => { if (st.getPropertyValue(k) !== v) st.setProperty(k, v); };
      set('--c-size', Math.round(look.size * zoom * 10) / 10 + 'px');
      set('--c-weight', String(look.weight));
      set('--c-font', "'" + look.font + "', 'Segoe UI', system-ui, sans-serif");
      set('--c-emote-scale', String(look.emote / 100));
      set('--c-anim-k', String(animK()));
      set('--c-combo', String(look.comboSize / 100));
      set('--c-combo-sec', look.comboSec + 's');
      set('--c-combo-bg', rgba(look.comboBgColor, look.comboBg / 100));
      set('--c-combo-tint', look.comboTintColor);
      set('--c-combo-tint-glow', rgba(look.comboTintColor, 0.6));
      set('--c-feat-space', look.featSpace + '%');
      set('--c-combo-space', look.comboSpace + '%');
      if (dock) return; // the dock takes colours and spacing from the interface theme (css/dock.css)
      set('--c-color', look.color);
      set('--c-shadow', shadowOf(look.shadow, look.shadowColor));
      set('--c-bg', rgba(look.bgColor, look.bg / 100));
      set('--c-feat-bg', rgba(look.bgColor, Math.max(0.86, look.bg / 100)));
      set('--c-border', look.border + 'px');
      set('--c-border-color', look.borderColor);
      set('--c-gap', look.gap + 'px');
      set('--c-pad', look.pad + 'px');
      set('--c-radius', look.radius + 'px');
      set('--c-namew', look.namew + '%');
      set('--c-name-custom', look.nameCustom);
      set('--c-accent', look.accentColor);
      set('--c-stripe', look.accentWidth + 'px');
      set('--c-bar-round', String(look.accentRound / 100));
    }
    function applyCustomCss() {
      const css = customCssOn ? look.css : '';
      if (!css) { if (cssEl) cssEl.textContent = ''; return; }
      if (!cssEl) {
        cssEl = document.createElement('style');
        cssEl.dataset.chatCss = uid;
        document.head.appendChild(cssEl);
      }
      const text = opts.scopeCss ? scopeCss(css, '[data-chat="' + uid + '"]') : css;
      if (cssEl.textContent !== text) cssEl.textContent = text;
    }
    function setHiddenUsers(str) {
      const k = String(str || '');
      if (k === botsKey) return false;
      botsKey = k;
      bots = new Set(k.split(',').map(nameKey).filter(Boolean));
      return true;
    }
    // input: a full look (plus the global keys `bots`, `featuredSec`). Applies at once; rebuilds rows
    // only when the set of visible messages changes, and says whether it did.
    let zoom = 1, parts = 'all', featuredOn = true;
    function setLook(input, quiet) {
      const src = input && typeof input === 'object' ? input : {};
      look = normalizeLook(src);
      let botsChanged = false;
      if (typeof src.bots === 'string') botsChanged = setHiddenUsers(src.bots);
      if (src.featuredSec != null && Number.isFinite(Number(src.featuredSec))) featuredSec = Number(src.featuredSec);
      // "Show on screen" can be turned off as a whole (Chat on stream).
      if (typeof src.featuredOn === 'boolean') featuredOn = src.featuredOn;
      // This chat source's own text size, in percent of the style's (set per source in OBS).
      const z = Number(src.zoom);
      zoom = Number.isFinite(z) && z > 0 ? Math.min(300, Math.max(50, z)) / 100 : 1;
      // What this source draws: the chat and its cards, the chat only, or only the cards.
      parts = ['chat', 'cards'].includes(src.parts) ? src.parts : 'all';
      applyClasses();
      applyVars();
      applyCustomCss();
      gapPx = -1;
      placesForLayout();
      const key = JSON.stringify([look.p, look.evPaid, look.evSubs, look.evRaids, look.evOther, look.via, look.avatars, look.nocmd, look.max, look.hide, dock ? '' : botsKey]);
      if (quiet) { structKey = key; return false; }
      const again = key !== structKey || (dock && botsChanged);
      if (key !== structKey) { structKey = key; rerender(); }
      else if (again) refreshAll();
      if (dock && scroll.stuck) scheduleScroll(); // larger letters or emotes: the newest stays in view
      drawFeatured();
      return again;
    }

    // ------------------------------------------------ filters, highlight
    function comboMode() {
      const as = filters.antispam || {};
      if (raw || (dock && as.comboDock !== true)) return 'off';
      // 'count': repeats leave the chat and count up in the combo place: under or above the chat
      // on stream, above the messages in the dock.
      return ['count', 'hide', 'row'].includes(as.combo) ? as.combo : 'off';
    }
    const comboWindow = () => {
      const n = Number((filters.antispam || {}).comboWindow);
      return (Number.isFinite(n) ? Math.min(600, Math.max(5, n)) : 30) * 1000;
    };
    // true when the change needs the rows rebuilt
    function setFilters(f, quiet) {
      const next = f && typeof f === 'object' ? f : {};
      const as = next.antispam && typeof next.antispam === 'object' ? next.antispam : {};
      filters = Object.assign({}, next, { antispam: as });
      const hl = next.highlight && typeof next.highlight === 'object' ? next.highlight : null;
      const hk = hl ? (dock || hl.overlay === true ? hl : { overlay: false }) : null;
      // Command names and anti-spam thresholds do not change how messages look: no rebuild for them.
      const key = JSON.stringify([next.censor, next.rules, !!as.enabled, as.dock, as.combo, as.comboWindow, as.comboDock, hk]);
      if (key === filtersKey) return false;
      filtersKey = key;
      fxCache.clear();
      compiled = null;
      if (SF && !raw) {
        try { compiled = SF.compile(next); } catch (e) { console.error('filters:', e); }
      }
      setHighlight();
      if (!quiet) rerender();
      return true;
    }
    function fx(m) {
      if (!compiled) return null;
      let r = fxCache.get(m.id);
      if (r === undefined) {
        try { r = SF.apply(m.parts, compiled); } catch (e) { console.error('filters:', e); r = null; }
        fxCache.set(m.id, r);
      }
      return r;
    }
    // Profanity in names, reply targets and event labels becomes stars (as in the text).
    function cleanName(t) {
      const s = zalgo(t);
      if (!compiled || !SF || !SF.censorName) return s;
      try { return SF.censorName(s, compiled); } catch (e) { return s; }
    }
    const spamOn = () => !!filters.antispam.enabled;

    let hlOn = false, hlFn = null, hlUsers = new Set();
    const hlCache = new Map();
    function setHighlight() {
      const hl = filters.highlight && typeof filters.highlight === 'object' ? filters.highlight : null;
      hlOn = !!hl && hl.enabled !== false && (dock || hl.overlay === true) && !!(SF && SF.highlighter);
      hlFn = null;
      hlUsers = new Set();
      hlCache.clear();
      if (hlOn) {
        try { hlFn = SF.highlighter(Array.isArray(hl.words) ? hl.words : [], me); } catch (e) { console.error('highlight:', e); }
        for (const u of Array.isArray(hl.users) ? hl.users : []) if (nameKey(u)) hlUsers.add(nameKey(u));
      }
      const c = hl && isColor(hl.color) ? hl.color : '#ffb020';
      el.style.setProperty('--c-hl', c);
      el.style.setProperty('--c-hl-bg', rgba(c, dock ? 0.14 : 0.24));
    }
    function isHl(m) {
      if (!hlOn || !m) return false;
      let r = hlCache.get(m.id);
      if (r !== undefined) return r;
      r = false;
      const badges = (m.user && m.user.badges) || [];
      if (!badges.some(b => b && b.type === 'broadcaster')) { // the streamer's own messages: never
        if (hlUsers.size && hlUsers.has(nameKey(m.user && m.user.name))) r = true;
        else if (hlFn) r = hlFn((m.parts || []).filter(p => p.t === 'text' && p.v).map(p => p.v).join(' ') + (m.reply ? ' @' + m.reply : ''));
      }
      hlCache.set(m.id, r);
      if (hlCache.size > 1500) hlCache.delete(hlCache.keys().next().value);
      return r;
    }
    function setMe(list0, quiet) {
      const next = Array.isArray(list0) ? list0.filter(x => typeof x === 'string').slice(0, 50) : [];
      if (JSON.stringify(next) === JSON.stringify(me)) return false;
      const was = quiet ? null : new Set(store.filter(isHl).map(m => m.id));
      me = next;
      setHighlight();
      if (!quiet) refreshRows(m => isHl(m) !== was.has(m.id));
      return true;
    }

    const isBot = m => bots.has(nameKey(m.user && m.user.name));

    // ------------------------------------------------ which messages are shown
    // What happens to an event (paid message, subscription, raid…): 'show' highlighted with its
    // label, 'plain' like any message, 'hide' not at all. The dock always highlights. Not an event: ''.
    function evMode(m) {
      if (!m.event) return '';
      if (dock) return 'show';
      return look[EV_GROUP[m.event.type] || 'evOther'] || 'show';
    }
    function allowed(m) {
      if (m.sample) return true;
      if (!look.p.split(',').includes(m.platform)) return false;
      const user = m.user || {};
      const badges = user.badges || [];
      if (!dock) {
        if (m.hidden) return false; // "remove from OBS"
        if (isBot(m)) return false;
        if (bots.size && badges.some(b => b && b.type === 'bot')) return false; // a bot by its platform badge (Kick)
      }
      const f = fx(m);
      const parts = m.parts || [];
      // "!command" (a "!" followed by a letter or digit; "!!! WOW" is not one). A command that a
      // replacement rule turns into a picture stays visible.
      if (look.nocmd && !m.event && parts[0] && parts[0].t === 'text' && /^\s*![\p{L}\p{N}]/u.test(parts[0].v) && !(f && f.commandMatched)) return false;
      // Messages made of invisible characters only do not take a line on stream.
      if (!dock && !m.event && !parts.some(x => x.t === 'emote') && !parts.some(x => x.v && x.v.replace(INVISIBLE, ''))) return false;
      const evm = evMode(m);
      if (evm === 'hide' || (evm === 'plain' && !parts.length)) return false;
      if (!dock && m.via && look.via === 'hide') return false; // a partner's chat in a shared session
      const spam = m.spam && spamOn();
      // The own chat shows spam pale, unless it is asked to hide it. With the ×N combo on it is
      // hidden too: the point of the combo is a chat that does not race, and pale rows would.
      if (dock) return !(spam && !raw && (filters.antispam.dock === 'hide' || filters.antispam.comboDock === true));
      // Stream: moderator commands and spam are never shown; profanity in "hide" mode hides the
      // message, except a paid event (its label stays, without the text).
      if (m.cmd || spam) return false;
      if (f && f.hide && evm !== 'show') return false;
      return true;
    }
    const expired = m => !m.sample && look.hide > 0 && Date.now() - (m.ts || 0) > look.hide * 1000;

    // ------------------------------------------------ building a row
    // feat: the "show on screen" card (profanity in "hide" mode shows as stars there).
    // The writer's picture ("avatars" chat setting). Its round place is taken at once with the
    // first letter of the name in the name's colour, so nothing moves when the picture arrives and
    // people without a picture still get one. YouTube sends the picture with the message; Twitch
    // and Kick ones are looked up by the engine on demand. The message never waits for it.
    // `instead`: a picture to show in the place of the person's own.
    function avatarOf(m, instead) {
      const user = m.user || {};
      const box = h('span', 'avatar');
      box.appendChild(h('span', 'avatar-letter', (cleanName(user.name || '').replace(/^@/, '').charAt(0) || '?').toUpperCase()));
      let src = '';
      if (instead) src = instead;
      else if (m.sample || m.test) src = ''; // samples and test messages are nobody: the letter is enough
      else if (typeof user.avatar === 'string' && /^https:\/\//i.test(user.avatar)) src = picSrc(user.avatar);
      else if (m.platform === 'twitch' && /^\d{1,20}$/.test(user.id || '')) src = '/avatar?p=twitch&id=' + user.id;
      // Kick names are Latin letters, digits, "_" and "-": anything else is a sample, not a person.
      else if (m.platform === 'kick' && /^[A-Za-z0-9_-]{1,40}$/.test(user.name || '')) src = '/avatar?p=kick&n=' + encodeURIComponent(user.name);
      if (src) {
        const img = new Image();
        img.className = 'avatar-img';
        img.alt = '';
        img.decoding = 'async';
        img.onload = () => box.classList.add('loaded');
        img.onerror = () => img.remove();
        img.src = src;
        box.appendChild(img);
      }
      return box;
    }
    function viaMark(via) {
      const name = cleanName(via.name || '');
      const s = h('span', 'via');
      s.title = name ? T('chat.via', { name }, 'From the chat of {name}') : T('chat.viaUnknown', null, 'From a partner chat');
      const letter = () => { s.textContent = (name || '?').charAt(0).toUpperCase(); s.classList.add('via-letter'); };
      if (typeof via.avatar === 'string' && /^https:\/\//i.test(via.avatar)) {
        s.appendChild(makePic('via-img', via.avatar, '', '', () => { s.textContent = ''; letter(); }, '', null));
      } else letter();
      return s;
    }
    // bare: a row that is not a part of the list and looks the same in every style (a combo card, the history).
    function render(m, feat, bare) {
      const ev = evMode(m) === 'show' ? m.event : null;
      const user = m.user || {};
      const row = h('div', 'msg platform-' + m.platform);
      if (m.action) row.classList.add('action');
      if (ev) {
        row.classList.add('event', 'ev-' + String(ev.type || 'event').replace(/[^a-z0-9_-]/gi, ''));
        if (isColor(ev.color)) row.style.setProperty('--sc', ev.color);
        row.appendChild(h('div', 'ev-label', cleanName(ev.label)));
      }
      row.dataset.id = m.id;
      row.dataset.p = m.platform;
      row.dataset.c = m.channel || '';
      if (user.id) row.dataset.u = user.id;
      if (isHl(m)) row.classList.add('hl');
      if (dock && featured.current && featured.current.id === m.id) row.classList.add('onscreen');
      if (opts.nameColor) row.style.setProperty('--uc', opts.nameColor(user.color));
      else {
        row.style.setProperty('--uc-d', readable(user.color, false));
        row.style.setProperty('--uc-l', readable(user.color, true));
      }

      const meta = h('span', 'meta');
      if (dock) meta.appendChild(h('span', 'time', window.I18n ? window.I18n.time(m.ts || Date.now()) : ''));
      if (window.Icons && PLATFORMS.includes(m.platform)) {
        const pf = h('span', 'platform-icon');
        if (dock) {
          pf.appendChild(mark('p', m.platform));
          pf.setAttribute('role', 'img');
          pf.setAttribute('aria-label', window.Icons.platformName(m.platform));
        } else pf.appendChild(window.Icons.platform(m.platform, { size: 16, label: false }));
        meta.appendChild(pf);
      }
      // A message from a partner's chat in a shared session: that channel's picture, small.
      if (m.via && (dock || look.via === 'mark')) meta.appendChild(viaMark(m.via));
      // Badges: the stream shows the two most important ones (more would eat the name column).
      let badges = (user.badges || []).filter(b => b && typeof b === 'object');
      if (!dock) badges = badges.slice().sort((a, b) => badgeRank(a) - badgeRank(b)).slice(0, 2);
      for (const b of badges) {
        const s = h('span', 'badge');
        s.dataset.type = String(b.type || '');
        if (b.title || b.type) s.title = String(b.title || b.type);
        if (typeof b.url === 'string' && /^https:\/\//i.test(b.url)) {
          s.appendChild(makePic('badge-img', b.url, '', '', () => s.remove(), '', null));
        } else {
          if (!window.Icons || !window.Icons.hasBadge(b.type)) continue;
          s.appendChild(dock ? mark('b', b.type) : window.Icons.badge(b.type, { size: 16 }));
        }
        meta.appendChild(s);
      }
      const name = String(user.name || '');
      if (look.avatars) {
        const av = avatarOf(m);
        if (av) meta.appendChild(av);
      }
      const nm = h('span', 'name');
      // YouTube names start with "@": a separate span, so the `at` setting is a CSS switch.
      if (m.platform === 'youtube' && name.charAt(0) === '@') {
        nm.appendChild(h('span', 'at', '@'));
        nm.appendChild(document.createTextNode(cleanName(name.slice(1))));
      } else nm.textContent = cleanName(name);
      if (dock) nm.title = name;
      meta.appendChild(nm);
      row.appendChild(meta);

      const text = h('span', 'text');
      text.dir = 'auto'; // right-to-left messages keep their punctuation in place
      const f = fx(m);
      const flag = dock && typeof opts.flag === 'function' ? opts.flag(m, f) : null;
      // Where the content goes: in a flagged row the content is dimmed, the flag stays bright.
      let box = text;
      if (flag) {
        row.classList.add('dim');
        if (flag[0] === 'gone') row.classList.add('gone');
        const s = h('span', 'flag flag-' + flag[0], flag[1]);
        if (flag[2]) s.title = flag[2];
        box = h('span', 'dimmed');
        text.appendChild(s);
        text.appendChild(box);
      }
      if (m.reply) box.appendChild(h('span', 'reply', '↪ @' + cleanName(m.reply)));
      let parts = f ? f.parts : m.parts || [];
      // Stream: a paid event with profanity in "hide" mode keeps only its label. The featured card
      // was chosen by the streamer: it shows the text with stars.
      if (!dock && f && f.hide && !(feat && !ev)) parts = [];
      // "Name:" — the colon only when something follows (a sub or a raid has no text). Shown by the
      // inline theme only (CSS), so switching themes needs no rebuild.
      if (parts.length || flag || m.reply) meta.appendChild(h('span', 'colon', ':'));
      // Standard emoji are drawn at emoji size; YouTube channel emoji (":_name:") and 7TV/BTTV/FFZ
      // emotes added to YouTube messages (no `emoji` flag, not a Google address) like Twitch emotes.
      const asEmoji = p => p.emoji === true || (m.platform === 'youtube' && p.emoji == null && !p.rule && !p.censor && !p.big &&
        !/^:_/.test(p.name || '') && GOOGLE_PIC.test(p.url || ''));
      if (m.platform !== 'youtube' && parts.some(p => p.t === 'text' && !p.censor && FLAG.test(p.v || ''))) parts = withFlags(parts);
      const shown = dock ? () => { if (scroll.stuck) scheduleScroll(); else rowsChanged(null); } : null;
      for (const p of parts) {
        if (p.t === 'emote') {
          if (typeof p.url !== 'string') continue;
          const cls = 'emote' + (asEmoji(p) ? ' emoji' : '') + (p.big ? ' big' : '') + (p.rule ? ' rule' : '') + (p.censor ? ' censor' : '');
          // Failed for good: a standard emoji becomes its character, an emote its name, a sticker disappears.
          const fallback = at => (p.big ? at.remove() : at.replaceWith(document.createTextNode((!p.rule && !p.censor && p.char) || p.name || '')));
          // While a standard emoji downloads, show the character itself rather than an empty space.
          const char = !p.rule && !p.censor && p.emoji && p.char ? p.char : '';
          box.appendChild(makePic(cls, p.url, p.name || '', (dock && p.orig) || p.name || '', fallback, char, shown));
        } else if (p.censor) {
          const s = h('span', 'censor', p.v);
          if (dock && p.orig) s.title = p.orig;
          box.appendChild(s);
        } else if (p.v) {
          box.appendChild(document.createTextNode(zalgo(p.v)));
        }
      }
      const visible = parts.filter(p => p.t === 'emote' || (p.v && p.v.trim()));
      if (visible.length && visible.length <= 3 && visible.every(p => p.t === 'emote' && !asEmoji(p))) row.classList.add('big-emotes');
      if (parts.length || !ev || flag) row.appendChild(text);
      if (!feat && m._count > 1) {
        row.classList.add('combo-row');
        setCount(row, m._count, false);
      }
      // The coloured stripe(s) along the side (css/chat.css, "stripe"): an element of their own,
      // straight bars inside the corners, never a shadow following the rounded edge.
      if (!dock) row.appendChild(h('span', 'bar'));
      if (dress && !bare) {
        dress(row, m, { parts, event: ev, mention: row.classList.contains('hl'),
          avatar: (pictures, n) => avatarOf(m, pictures && pictures.length ? pictures[n % pictures.length] : '') });
      }
      return row;
    }

    // "×N" on a row that collects repeats.
    function setCount(row, n, pulse) {
      let c = row._combo;
      if (!c) {
        c = h('span', 'combo');
        row._combo = c;
        const t = row.querySelector('.text');
        (t || row).appendChild(c);
      }
      c.textContent = T('chat.combo', { n: window.I18n ? window.I18n.number(n) : n }, '×{n}');
      if (pulse) {
        // Two identical animations under different names: switching restarts it without a reflow.
        const a = c.classList.contains('pulse-a');
        c.classList.toggle('pulse-a', !a);
        c.classList.toggle('pulse-b', a);
      }
    }

    // ------------------------------------------------ placing and removing rows
    function forget(row) {
      clearTimeout(row._fade);
      row._gone = true;
      const id = row.dataset.id;
      if (id && rows.get(id) === row) rows.delete(id);
      // Its repeats may still be counted, but a row that left must not be kept in memory for that.
      const head = row._rk && comboHeads.get(row._rk);
      if (head && head.row === row) head.row = null;
    }
    function setHead(m, row) {
      row._rk = m.rk;
      comboHeads.set(m.rk, { m, row, next: null });
      // One entry per distinct text: the newest ones only.
      if (comboHeads.size > 300) comboHeads.delete(comboHeads.keys().next().value);
    }
    function removeRow(row, animated) {
      forget(row);
      if (!animated) { row.remove(); return; }
      row.classList.add('deleted');
      setTimeout(() => row.remove(), 200);
    }
    function fadeOut(row) {
      if (!row.isConnected) return;
      forget(row);
      row.classList.add('out');
      setTimeout(() => row.remove(), 200);
    }
    function armFade(row, m) {
      if (!look.hide || m.sample) return;
      const age = Date.now() - (m.ts || Date.now());
      row._fade = setTimeout(() => fadeOut(row), Math.max(look.hide * 1000 - age, 800));
    }
    // ------------------------------------------------ which rows the dock keeps
    // The newest `max` messages, and beyond them the last mentions and events (donations, subs,
    // raids): a fast chat must not carry those away before the streamer looks. Such an older row
    // gets the class "past": the "all" view hides it, the views Mentions and Events show it. Past
    // rows stand before the others.
    // While the chat holds still the limit is much higher, and what is on screen is never removed:
    // when even that is full, new messages wait in the store and are drawn when the hold ends (or
    // when the person scrolls down to them).
    const isSpecial = row => row.classList.contains('hl') || row.classList.contains('event');
    function pastCount() {
      const c = list.children;
      let i = 0;
      while (i < c.length && c[i].classList.contains('past')) i++;
      return i;
    }
    function dropRow(row) {
      forget(row);
      if (rowRO && hold) rowRO.unobserve(row);
      row.remove();
      if (opts.onDrop) opts.onDrop(row);
    }
    // The oldest row leaves the newest ones: → true when it stays as a past row.
    function ageRow(row) {
      if (!isSpecial(row)) { dropRow(row); return false; }
      row.classList.add('past');
      return true;
    }
    function trimRows() {
      let at = pastCount(), aged = false;
      for (let over = list.children.length - at - maxRows(); over > 0; over--) {
        if (ageRow(list.children[at])) { at++; aged = true; }
      }
      if (!aged) return;
      let hl = 0, ev = 0;
      for (let i = at - 1; i >= 0; i--) {
        const row = list.children[i];
        const a = row.classList.contains('hl') && ++hl <= KEEP_SPECIAL;
        const b = row.classList.contains('event') && ++ev <= KEEP_SPECIAL;
        if (!a && !b) dropRow(row);
      }
    }
    // Holding still: may one more row be added below? The oldest one makes room only when it is far
    // above the view and the person is not scrolling right now.
    function roomInHold() {
      if (skipped) return false;
      const at = pastCount();
      if (list.children.length - at < HOLD_ROWS) return true;
      const old = list.children[at];
      const far = !visible(old) || old.getBoundingClientRect().bottom < list.getBoundingClientRect().top - 2 * list.clientHeight;
      if (userScrolling() || !far || old === hold.el || old === pref) { skipped = true; return false; }
      ageRow(old);
      return true;
    }

    function place(row, m, instant) {
      for (const img of row.querySelectorAll('img[data-u]')) picRefresh(img);
      if (dock) markPending(row);
      if (dock && hold && !roomInHold()) {
        forget(row);
        if (!instant && opts.onUnread) opts.onUnread(true);
        return;
      }
      // Without an entrance there is no animationend to clear the class: it would stay and make
      // every old row enter at once when the style later gets an entrance.
      // A rush of messages is shown without motion (see rushing()).
      const rush = !instant && (dock || look.anim !== 'none') && rushing();
      const moving = !dock && !instant && look.anim !== 'none' && !rush;
      if (!instant && !rush && (dock || moving)) row.classList.add('enter');
      list.appendChild(row);
      rows.set(m.id, row);
      if (dock) {
        if (stuck) movedAt = performance.now();
        if (!hold) trimRows();
      } else {
        const max = maxRows();
        while (list.children.length > max) {
          const old = list.firstElementChild;
          forget(old);
          old.remove();
        }
      }
      if (moving) {
        pushOthers(row);
        if (look.anim === 'type') typeIn(row);
      }
      armFade(row, m);
      if (dock) rowsChanged(row);
      if (dock && !instant) {
        if (scroll.stuck) scheduleScroll();
        else if (opts.onUnread) opts.onUnread(true);
      }
    }
    // The entrance animation plays once, on new rows only: turning animation on later does not
    // replay it on rows already shown.
    list.addEventListener('animationend', e => {
      const t = e.target;
      if (t && t.classList && t.classList.contains('enter')) t.classList.remove('enter');
    });

    function clearRows() {
      for (const row of list.children) { clearTimeout(row._fade); row._gone = true; }
      rows.clear();
      list.textContent = '';
    }

    // Groups repeats ("rk") into their first row; returns the rows to show, each with m._count.
    function fold(vis) {
      const mode = comboMode();
      if (mode === 'off') { for (const m of vis) m._count = 1; return vis; }
      const win = comboWindow();
      const heads = new Map();
      const out = [];
      for (const m of vis) {
        m._count = 1;
        if (m.rk && !m.event && !m.test && !m.sample && !early.has(m.id)) {
          const head = heads.get(m.rk);
          if (head && (m.ts || 0) - (head._last || head.ts || 0) < win) {
            if (mode === 'row') {
              // Keep the place of the first message, show the newest one's content.
              m._count = head._count + 1;
              out[out.indexOf(head)] = m;
              heads.set(m.rk, m);
            } else {
              // The first message stays as it was; the repeats only count.
              head._count++;
              head._last = m.ts || 0;
            }
            continue;
          }
          heads.set(m.rk, m);
        }
        out.push(m);
      }
      return out;
    }

    let waitGen = 0;
    function rerender() {
      if (asleep) { stale = true; return; }
      stale = false;
      waitGen++; // messages still waiting for their pictures are drawn by this rebuild
      const anchor = dock && !scroll.stuck ? topVisible() : null;
      const heldId = hold && hold.el ? hold.el.dataset.id : '';
      clearRows();
      comboHeads.clear();
      if (comboMode() !== 'count') endCombos(); // repeats are shown another way now
      const vis = [];
      // What the engine kept from before its history: only mentions and events, and only for their views.
      const wanted = m => !early.has(m.id) || !!m.event || isHl(m);
      for (const m of store) if (wanted(m) && allowed(m) && !expired(m)) vis.push(m);
      const all = fold(vis);
      let from = all.length;
      for (let n = maxRows(); from > 0 && n > 0; from--) if (!early.has(all[from - 1].id)) n--;
      let show = all.slice(from);
      const past = new Set();
      if (dock) {
        skipped = false;
        if (hold) {
          // Holding still: as many as may stand there, and the row on screen is one of them.
          from = Math.max(0, all.length - HOLD_ROWS);
          const at = heldId ? all.findIndex(m => m.id === heldId) : -1;
          if (at >= 0 && at - 100 < from) from = Math.max(0, at - 100);
          show = all.slice(from, from + HOLD_ROWS);
          skipped = from + HOLD_ROWS < all.length;
        }
        for (const m of specials(all.slice(0, from))) past.add(m);
        show = Array.from(past).concat(show);
      }
      showingSamples = false;
      if (!show.length && opts.samples) { show = Chat.samples(); showingSamples = true; for (const m of show) m._count = 1; }
      const frag = document.createDocumentFragment();
      for (const m of show) {
        const row = render(m);
        if (past.has(m) || early.has(m.id)) row.classList.add('past');
        for (const img of row.querySelectorAll('img[data-u]')) picRefresh(img);
        if (dock) markPending(row);
        frag.appendChild(row);
        rows.set(m.id, row);
        armFade(row, m);
        if (m.rk && comboMode() !== 'off') setHead(m, row);
      }
      list.appendChild(frag);
      if (dock && hold) {
        // Holding: the same row stays where it was (or the first visible one where it was).
        if (rowRO) for (const row of list.children) rowRO.observe(row);
        const r = heldId ? rows.get(heldId) : null;
        ownTop = list.scrollTop;
        if (r && visible(r)) { hold.el = r; keep(); } else if (anchor) { restoreScroll(anchor); if (hold) reanchor(); }
      } else if (dock) {
        if (anchor) restoreScroll(anchor);
        else toBottom();
      }
      if (featKey) drawFeatured(true);
      if (opts.onRows) opts.onRows();
    }

    // Dock: a picture still loading keeps a square place until its load event, where the row's new
    // height is corrected in the same task (see "dock scrolling"): it never reflows on its own.
    function markPending(row) {
      for (const img of row.querySelectorAll('img.emote')) if (!img.complete) img.classList.add('pending');
    }

    // Rebuild single rows (dock flags: deleted, hidden), leaving the others alone.
    function replaceRows(ids) {
      if (asleep) { stale = true; return; }
      const before = highOf(ids);
      for (const id of ids) {
        const old = rows.get(id);
        if (!old) continue;
        const m = byId(id);
        if (!m || !allowed(m)) { removeRow(old, false); continue; }
        const n = render(m);
        if (old.classList.contains('past')) {
          if (!isSpecial(n)) { dropRow(old); continue; } // no longer a mention
          n.classList.add('past');
        }
        for (const img of n.querySelectorAll('img[data-u]')) picRefresh(img);
        if (dock) markPending(n);
        if (old._fade) {
          clearTimeout(old._fade);
          n._fade = setTimeout(() => fadeOut(n), Math.max(look.hide * 1000 - (Date.now() - (m.ts || Date.now())), 800));
        }
        if (opts.onReplace) opts.onReplace(old, n);
        old.replaceWith(n);
        swapped(old, n);
        rows.set(id, n);
        const head = m.rk && comboHeads.get(m.rk);
        if (head && head.row === old) { head.row = n; n._rk = m.rk; }
      }
      if (featKey && featured.current && ids.has(featured.current.id)) drawFeatured(true);
      if (dock) rowsChanged(null);
      if (before !== highOf(ids)) othersMovedAt = performance.now();
      if (opts.onRows) opts.onRows();
    }
    // How high these rows are, while the chat holds still: another height moves the rows around them.
    const highOf = ids => (hold ? Array.from(ids, id => { const row = rows.get(id); return row ? row.offsetHeight : 0; }).join() : '');
    // A row was rebuilt in place: the held row and the observers follow it.
    function swapped(old, n) {
      if (pref === old) pref = n;
      if (!hold) return;
      if (hold.el === old) hold.el = n;
      if (rowRO) { rowRO.unobserve(old); rowRO.observe(n); }
    }
    function refreshRows(pred) {
      const ids = new Set();
      for (const m of store) if (pred(m)) ids.add(m.id);
      if (ids.size) replaceRows(ids);
    }
    function refreshAll() { replaceRows(new Set(rows.keys())); }
    function byId(id) {
      for (let i = store.length - 1; i >= 0; i--) if (store[i].id === id) return store[i];
      return null;
    }

    // ------------------------------------------------ live messages
    function ingest(m) {
      if (!m || !m.id || seen.has(m.id)) return false;
      seen.add(m.id);
      if (seen.size > 3000) { const arr = Array.from(seen); seen.clear(); arr.slice(-1500).forEach(x => seen.add(x)); }
      store.push(m);
      if (!dock) { if (store.length > STORE_MAX) fxCache.delete(store.shift().id); }
      else if (store.length >= pruneAt) prune();
      return true;
    }
    // The last mentions and events among these messages, oldest first.
    function specials(msgs) {
      const out = [];
      let hl = 0, ev = 0;
      for (let i = msgs.length - 1; i >= 0; i--) {
        const m = msgs[i];
        if (!m.event && !isHl(m) || !allowed(m)) continue;
        const a = isHl(m) && ++hl <= KEEP_SPECIAL;
        const b = !!m.event && ++ev <= KEEP_SPECIAL;
        if (a || b) out.push(m);
      }
      return out.reverse();
    }
    // The dock's store: the newest messages, every message that has a row or is about to get one (a
    // row without its message would have no menu and could not be marked as deleted), the last
    // mentions and events. Checked once in 50 messages.
    let pruneAt = STORE_MAX + 50;
    function prune() {
      const recent = store.length - (hold ? HOLD_ROWS : STORE_MAX);
      const wanted = new Set(specials(store));
      for (const slot of waiting) wanted.add(slot.m);
      const kept = store.filter((m, i) => {
        const keep = i >= recent || rows.has(m.id) || wanted.has(m);
        if (!keep) { fxCache.delete(m.id); early.delete(m.id); }
        return keep;
      });
      store.length = 0;
      for (const m of kept) store.push(m);
      pruneAt = store.length + 50;
    }

    // A new message is shown once its pictures loaded (at most 2 s): otherwise OBS flashes an empty
    // row and the emotes pop in one by one. Order is kept.
    const WAIT_PICS = 2000;
    let waitChain = Promise.resolve();
    const waiting = new Set();       // slots of the messages that wait
    function showLive(m) {
      const row = render(m);
      const mode = comboMode();
      if (mode !== 'off' && m.rk && !m.event && !m.test) setHead(m, row);
      // Avatars do not hold a message back: their place is already taken (avatarOf).
      const pending = Array.from(row.querySelectorAll('img')).filter(i => !i.complete && !i.classList.contains('avatar-img'));
      const ready = pending.length ? Promise.race([
        Promise.all(pending.map(i => new Promise(r => { i.addEventListener('load', r, { once: true }); i.addEventListener('error', r, { once: true }); }))),
        new Promise(r => setTimeout(r, WAIT_PICS)),
      ]) : null;
      const gen = waitGen;
      // What is placed when the wait ends: a repeat that arrives meanwhile takes this place
      // (one row with a counter), see add().
      const slot = { row, m };
      row._slot = slot;
      waiting.add(slot);
      waitChain = waitChain.then(() => ready).then(() => {
        const r = slot.row, sm = slot.m;
        slot.placed = true;
        waiting.delete(slot);
        // While waiting: a rebuild (it already drew this message), "clear", a moderator deletion.
        if (gen === waitGen && !r._gone && store.includes(sm) && allowed(sm) && !expired(sm)) place(r, sm, false);
        else forget(r);
      }).catch(e => console.error('message:', e));
    }

    // One row without an author: the newest repeat's content (so a 7TV picture changed during the
    // stream shows up) and the counter, in the place of the first message.
    function drawRepeat(head, m) {
      const was = head.row;
      const high = hold && was.parentNode === list ? was.offsetHeight : 0;
      const row = render(m, false);
      for (const img of row.querySelectorAll('img[data-u]')) picRefresh(img);
      if (dock) markPending(row);
      // For the page: a press meant for the row that stood here a moment ago must not count.
      row._since = performance.now();
      const slot = was._slot;
      if (slot && !slot.placed) {
        // The first message is still waiting for its pictures: this row is placed instead.
        slot.row = row;
        slot.m = m;
        row._slot = slot;
      } else {
        if (dock && opts.onReplace && was.parentNode === list) opts.onReplace(was, row);
        was.replaceWith(row);
        clearTimeout(was._fade);
        armFade(row, m);
      }
      if (dock) { swapped(was, row); rowsChanged(null); }
      if (rows.get(head.m.id) === was) { rows.delete(head.m.id); rows.set(m.id, row); }
      setCount(row, m._count, look.anim !== 'none');
      if (high && row.offsetHeight !== high) othersMovedAt = performance.now();
      setHead(m, row);
    }
    let releasing = false;           // the hold ends now: no row is kept any more
    const held = row => !!hold && !releasing && !!row && (row === hold.el || row === pref) && row.parentNode === list;
    // The rows that waited for the hold to end, or for the pointer to go to another row.
    function drawHeldRepeats() {
      for (const head of Array.from(comboHeads.values())) {
        if (!head.next || held(head.row)) continue;
        const m = head.next;
        head.next = null;
        if (!head.row || head.row.parentNode !== list || !store.includes(m)) continue;
        m._count = head.m._count;
        m._last = head.m._last;
        drawRepeat(head, m);
      }
    }

    function add(m) {
      if (!ingest(m)) return;
      if (opts.onAdd) opts.onAdd(m, true);
      if (!allowed(m) || expired(m)) return;
      if (showingSamples) { rerender(); return; }
      if (asleep) { stale = true; return; }
      const mode = comboMode();
      if (mode !== 'off' && m.rk && !m.event && !m.test) {
        const head = comboHeads.get(m.rk);
        const last = head ? head.m._last || head.m.ts || 0 : 0;
        if (head && (mode !== 'row' || (head.row && !head.row.classList.contains('past'))) && (m.ts || Date.now()) - last < comboWindow()) {
          const count = (head.m._count || 1) + 1;
          if (mode === 'row' && held(head.row)) {
            // Somebody is at this row, maybe about to press "Timeout": it stays the row of the same
            // person, only the counter goes up. The newest repeat is drawn when they are done.
            head.m._count = count;
            head.m._last = m.ts || Date.now();
            head.next = m;
            const high = head.row.offsetHeight;
            setCount(head.row, count, true);
            if (head.row.offsetHeight !== high) othersMovedAt = performance.now();
            rowsChanged(null);
          } else if (mode === 'row') {
            m._count = count;
            drawRepeat(head, m);
          } else {
            head.m._count = count;
            head.m._last = m.ts || Date.now();
            if (mode === 'count') comboHit(m, count);
          }
          return;
        }
      }
      m._count = 1;
      showLive(m);
    }

    // ------------------------------------------------ deletions, hiding, clearing
    // Selector: { id } | { platform, channel?, userId? } | a channel's chat cleared ({ all })
    function matchSel(m, d) {
      if (d.id) return m.id === d.id;
      if (m.platform !== d.platform) return false;
      if ((d.channel || d.all) && (m.channel || '') !== (d.channel || '')) return false;
      if (d.userId) return !!m.user && m.user.id === d.userId;
      return true;
    }
    function removeMatching(d) {
      for (let i = store.length - 1; i >= 0; i--) if (matchSel(store[i], d)) fxCache.delete(store.splice(i, 1)[0].id);
      for (const row of Array.from(list.children)) {
        const ds = row.dataset;
        if (matchSel({ id: ds.id, platform: ds.p, channel: ds.c, user: { id: ds.u } }, d)) removeRow(row, true);
      }
      if (opts.onRows) opts.onRows();
    }
    // Dock: a deleted message stays, struck through, with the reason. A ban or a timeout after a
    // deletion is the more useful reason.
    function markGone(d, reason) {
      if (!d || typeof d !== 'object') return;
      const r = cleanReason(reason);
      const ids = new Set();
      for (const m of store) {
        if (!matchSel(m, d)) continue;
        if (!m.deleted || (!d.id && r.type !== 'deleted')) m.deleted = r;
        ids.add(m.id);
      }
      if (ids.size) replaceRows(ids);
    }
    function del(d) {
      if (!d || typeof d !== 'object') return;
      if (dock) markGone(d, d.reason); else removeMatching(d);
    }
    function clearChannel(d) {
      if (!d || typeof d !== 'object') return;
      const sel = { platform: d.platform, channel: d.channel || '', all: true };
      if (dock) markGone(sel, d.reason || { type: 'clear' }); else removeMatching(sel);
    }
    // Ids stay in `seen`: cleared messages do not come back on reconnect.
    function clearAll() {
      waitGen++;
      store.length = 0;
      early.clear();
      pruneAt = STORE_MAX + 50;
      skipped = false;
      fxCache.clear();
      comboHeads.clear();
      endCombos();
      for (const row of Array.from(list.children)) removeRow(row, true);
      if (opts.onClear) opts.onClear();
      if (opts.samples) setTimeout(() => { if (!store.length) rerender(); }, 220);
    }
    // "Remove from OBS": { id } a message; { platform, userId | name } a person.
    function hideMatch(m, d) {
      if (d.id) return m.id === d.id;
      if (m.platform !== d.platform) return false;
      if (d.userId) return !!m.user && m.user.id === d.userId;
      return !!d.name && nameKey(m.user && m.user.name) === nameKey(d.name);
    }
    function hide(d) {
      if (!d || typeof d !== 'object') return;
      const hidden = d.hidden !== false;
      const ids = new Set();
      for (const m of store) {
        if (!hideMatch(m, d)) continue;
        if (hidden) m.hidden = true; else delete m.hidden;
        ids.add(m.id);
      }
      if (!ids.size) return;
      if (dock) { replaceRows(ids); return; } // dimmed, with a flag
      if (hidden) { for (const id of ids) { const row = rows.get(id); if (row) removeRow(row, true); } }
      else rerender(); // shown again: in their places
    }

    // ------------------------------------------------ "show on screen"
    let featKey = '', featTimer = 0;
    function setFeatured(f) {
      featured = cleanFeatured(f);
      if (dock) markOnScreen(); else drawFeatured();
      if (opts.onFeatured) opts.onFeatured(featured);
    }
    // ------------------------------------------------ the combo place ("×N" of a repeated message)
    // Overlay only. When many people send the same thing, the first one stays in the chat and the
    // repeats do not take rows: one large card under (or above) the chat shows the message and a
    // counter that punches up with every repeat, like a combo in a fighting game. A thin bar
    // runs out while nobody repeats; then the card leaves. At most two combos at once.
    //
    // The cards must not jerk the chat they push. Each card sits in a slot whose height opens and
    // closes smoothly, so the chat glides instead of jumping. A third combo takes the room of the
    // one that nobody has repeated for longest (one opens while the other closes: the chat stays
    // where it is). And while combos come one after another, the room of a card that left is kept for a few seconds, so the next
    // one appears in it without moving anything.
    const COMBO_MAX = 2;
    const COMBO_MOVE = 260;   // ms, a slot opening or closing
    const COMBO_BUSY = 3;     // this many combos started within COMBO_BUSY_MS: the chat is "busy"
    const COMBO_BUSY_MS = 20000;
    const COMBO_HOLD = 5000;  // ms an empty slot is kept while the chat is busy
    const COMBO_EASE = 'cubic-bezier(.3, 0, .2, 1)';
    let comboBox = null;
    const combos = new Map(); // rk → { card, slot, num, count, timer }
    const comboStarts = [];
    const comboTier = n => (n >= 25 ? 4 : n >= 10 ? 3 : n >= 5 ? 2 : 1);
    const comboText = count => T('chat.combo', { n: window.I18n ? window.I18n.number(count) : count }, '×{n}');
    const comboMoves = () => look.anim !== 'none' && typeof Element.prototype.animate === 'function';
    function comboBusy() {
      const now = performance.now();
      while (comboStarts.length && now - comboStarts[0] > COMBO_BUSY_MS) comboStarts.shift();
      return comboStarts.length >= COMBO_BUSY;
    }
    // Opens (from 0) or closes (to 0) a slot; `from` and `to` are heights in px.
    function slotMove(slot, from, to, then) {
      if (slot._move) { slot._move.onfinish = null; slot._move.cancel(); }
      slot._move = null;
      const done = () => { slot.classList.remove('moving'); if (then) then(); };
      if (!comboMoves() || from === to) return done();
      slot.classList.add('moving');
      // A closed slot has no height at all, so its own spacing closes with it.
      const end = px => (px ? { height: px + 'px' } : { height: '0px', paddingTop: '0px', paddingBottom: '0px' });
      // The last frame is held until the handler below has run: a closed slot must not show its
      // spacing again for the one frame before it is removed.
      const move = slot.animate([end(from), end(to)], { duration: COMBO_MOVE, easing: COMBO_EASE, fill: 'forwards' });
      slot._move = move;
      move.onfinish = () => { done(); move.cancel(); if (slot._move === move) slot._move = null; };
    }
    function slotClose(slot) {
      clearTimeout(slot._hold);
      slot._held = false;
      slotMove(slot, slot.getBoundingClientRect().height, 0, () => { slot.remove(); comboBoxGone(); });
    }
    function comboBoxGone() {
      if (comboBox && !comboBox.children.length && look.comboLayout !== 'reserve') comboBox.remove();
    }
    function comboHit(m, count) {
      comboPlace();
      let c = combos.get(m.rk);
      if (!c) {
        comboStarts.push(performance.now());
        const card = render(m, false, true);
        for (const img of card.querySelectorAll('img[data-u]')) picRefresh(img);
        card.classList.add('combo-card', 'c-in');
        const stripe = card.querySelector('.bar'); // the combo card has a look of its own: no stripe
        if (stripe) stripe.remove();
        const num = h('span', 'combo-num');
        num.textContent = comboText(count); // before the slot is measured: the counter sets the card's height
        card.appendChild(num);
        card.appendChild(h('span', 'combo-bar'));
        // The room of a card that left a moment ago is taken first: nothing moves at all.
        let slot = Array.from(comboBox.children).find(x => x._held);
        if (slot) {
          clearTimeout(slot._hold);
          slot._held = false;
          const was = slot.getBoundingClientRect().height;
          slot.textContent = '';
          slot.style.height = '';
          slot.appendChild(card);
          slotMove(slot, was, slot.getBoundingClientRect().height);
        } else {
          slot = h('div', 'combo-slot');
          slot.appendChild(card);
          comboBox.appendChild(slot);
          // More than fit: the one nobody has repeated for longest leaves at once and closes while this one opens.
          while (combos.size >= COMBO_MAX) endCombo(combos.keys().next().value, false, true);
          slotMove(slot, 0, slot.getBoundingClientRect().height);
        }
        c = { card, slot, num, count: 0, timer: 0 };
      } else combos.delete(m.rk);
      combos.set(m.rk, c); // in the order of the last repeat
      c.count = count;
      c.num.textContent = comboText(count);
      const card = c.card;
      for (let t = 1; t <= 4; t++) card.classList.toggle('t' + t, comboTier(count) === t);
      // Two identical animations under different names: switching restarts them without a reflow.
      const a = card.classList.contains('hit-a');
      card.classList.toggle('hit-a', !a);
      card.classList.toggle('hit-b', a);
      clearTimeout(c.timer);
      c.timer = setTimeout(() => endCombo(m.rk), look.comboSec * 1000);
      if (dock) comboRun(c);
    }
    // The own chat: the bar runs out without a jerk, and a repeat fills it up again as smoothly. Only its transform
    // changes, so the browser moves a picture it already has and paints nothing (web/dev/dock-cost.mjs, "combo").
    // From the script rather than from the stylesheet: it shows how much time is left, also to whom motion is switched off.
    const COMBO_FILL = 180; // ms
    function comboRun(c) {
      const bar = c.card.querySelector('.combo-bar'), long = look.comboSec * 1000, full = 1 - COMBO_FILL / long;
      const at = c.run ? new DOMMatrixReadOnly(getComputedStyle(bar).transform).a : 1;
      if (c.run) c.run.cancel();
      const wide = x => 'scaleX(' + x + ')';
      const frames = at < full ? [{ transform: wide(at), easing: 'ease-out' }, { transform: wide(full), offset: COMBO_FILL / long }] : [{ transform: wide(1) }];
      c.run = bar.animate(frames.concat({ transform: wide(0) }), { duration: long, fill: 'forwards' });
    }
    // now: without any motion (the chat is cleared). replaced: another combo takes its room.
    function endCombo(rk, now, replaced) {
      const c = combos.get(rk);
      if (!c) return;
      combos.delete(rk);
      clearTimeout(c.timer);
      const slot = c.slot;
      if (now) { clearTimeout(slot._hold); slot.remove(); comboBoxGone(); return; }
      c.card.classList.add('c-out');
      // Only a chat that the cards push can be jerked; elsewhere the room is simply given back. In the own chat the
      // cards lie over the messages: a place kept there would hide them.
      const keep = !dock && !replaced && look.comboLayout === 'push' && comboMoves() && comboBusy();
      if (!keep) return slotClose(slot);
      slot._held = true;
      slot.style.height = slot.getBoundingClientRect().height + 'px';
      setTimeout(() => { if (slot._held) slot.textContent = ''; }, COMBO_MOVE);
      slot._hold = setTimeout(() => { if (slot._held) slotClose(slot); }, COMBO_HOLD);
    }
    function comboPlace() {
      if (!comboBox) {
        comboBox = h('div', 'chat-combos');
        comboBox.addEventListener('animationend', e => {
          if (e.target.classList && e.target.classList.contains('c-in')) e.target.classList.remove('c-in');
        });
      }
      if (!comboBox.isConnected) el.appendChild(comboBox);
      return comboBox;
    }
    // A place kept free ('reserve') exists while empty too, so the chat never takes it.
    function placesForLayout() {
      if (dock) return;
      if (look.comboLayout === 'reserve') comboPlace();
      else if (comboBox && comboBox.isConnected && !comboBox.children.length) comboBox.remove();
      if (look.featLayout === 'reserve' && look.featured !== 'off' && featuredOn) {
        if (!featBox) featBox = h('div', 'chat-featured');
        if (!featBox.isConnected) el.insertBefore(featBox, list);
      } else if (featBox && featBox.isConnected && !featBox.children.length) featBox.remove();
    }
    function endCombos() {
      for (const rk of Array.from(combos.keys())) endCombo(rk, true);
      comboStarts.length = 0;
      if (comboBox) { for (const slot of Array.from(comboBox.children)) { clearTimeout(slot._hold); slot.remove(); } comboBoxGone(); }
    }

    // ------------------------------------------------ entrance: the push and the typewriter
    // The rows already shown glide to their new places instead of jumping by the new row's height.
    // 'add' composition stacks the glides of messages that come quickly one after another.
    // When messages pour in (more than RUSH a second), animating each one is work nobody can
    // follow and a weak computer cannot keep up with: they are shown at once until the chat calms.
    const RUSH = dock ? 2 : 6;
    const lately = [];
    function rushing() {
      const now = performance.now();
      while (lately.length && now - lately[0] > 1000) lately.shift();
      lately.push(now);
      return lately.length > RUSH;
    }
    let gapPx = -1; // the list's row gap, read once per look (setLook resets it)
    function pushOthers(row) {
      if (gapPx < 0) gapPx = parseFloat(getComputedStyle(list).rowGap) || 0;
      const gap = gapPx;
      // Whole pixels: a fractional shift makes thin lines (borders, stripes) shimmer as they move.
      const d = Math.round(row.offsetHeight + gap);
      if (!d) return;
      const sign = look.align === 'top' ? -1 : 1;
      const how = { duration: 320 * animK(), easing: 'cubic-bezier(.2, .8, .2, 1)', composite: 'add' };
      const frames = [{ transform: 'translateY(' + sign * d + 'px)' }, { transform: 'translateY(0)' }];
      // Only the rows that can be seen (the newest ones, up to the list's height): on a busy chat
      // the rest would be dozens of animations nobody sees.
      let room = list.clientHeight + d;
      for (let r = row.previousElementSibling; r && room > 0; r = r.previousElementSibling) {
        if (r._gone) continue;
        try { r.animate(frames, how); } catch (e) { return; } // very old engines: no glide
        room -= r.offsetHeight + gap;
      }
    }
    // The text appears letter by letter. Every letter keeps its final place (the rest is laid out
    // but invisible), so the row never changes size while it types.
    const segment = str => (window.Intl && Intl.Segmenter
      ? Array.from(new Intl.Segmenter().segment(str), x => x.segment) : Array.from(str));
    function typeIn(row) {
      const box = row.querySelector('.text');
      if (!box) return;
      const steps = [];
      const walk = node => {
        for (const c of Array.from(node.childNodes)) {
          if (c.nodeType === 3) {
            const chars = segment(c.data);
            if (!chars.length) continue;
            const shown = document.createTextNode('');
            const rest = h('span', 'ty-rest', c.data);
            c.replaceWith(shown, rest);
            chars.forEach((ch, i) => steps.push(() => {
              if (i === 0) rest.classList.add('ty-now');
              shown.data += ch;
              const r = rest.firstChild;
              if (r) r.data = r.data.slice(ch.length);
              if (i === chars.length - 1) rest.remove();
            }));
          } else if (c.nodeType === 1 && !c.classList.contains('combo')) {
            if (c.tagName === 'IMG' || c.classList.contains('pic-wait') || c.classList.contains('emote')) {
              c.classList.add('ty-h');
              steps.push(() => c.classList.remove('ty-h'));
            } else walk(c);
          }
        }
      };
      walk(box);
      if (!steps.length) return;
      const per = Math.min(2600 * animK(), Math.max(260, steps.length * 32)) / steps.length;
      const t0 = performance.now();
      let done = 0;
      const tick = () => {
        if (row._gone || !row.isConnected) return;
        const want = Math.min(steps.length, Math.ceil((performance.now() - t0) / per));
        while (done < want) steps[done++]();
        if (done < steps.length) setTimeout(tick, 16);
      };
      setTimeout(tick, 16);
    }

    function markOnScreen() {
      if (asleep) { stale = true; return; }
      const id = featured.current ? featured.current.id : '';
      for (const row of list.querySelectorAll('.msg.onscreen')) if (row.dataset.id !== id) row.classList.remove('onscreen');
      const row = id && rows.get(id);
      if (row) row.classList.add('onscreen');
    }
    function drawFeatured(force) {
      if (dock) return;
      const m = featured.current;
      const left = featured.until ? featured.until - Date.now() : Infinity;
      if (!m || look.featured === 'off' || !featuredOn || left < -1500) return hideFeatured();
      const key = m.id;
      if (!force && key === featKey && featBox && featBox.isConnected) return armFeatTimer(left);
      featKey = key;
      if (!featBox) featBox = h('div', 'chat-featured');
      if (!featBox.isConnected) el.insertBefore(featBox, list);
      for (const x of featBox.querySelectorAll('.msg.out')) x.remove();
      const card = render(m, true);
      for (const img of card.querySelectorAll('img[data-u]')) picRefresh(img);
      const old = featBox.querySelector('.msg');
      // The same message (filters or look changed): no entrance animation.
      if (old && old.dataset.id === m.id) old.replaceWith(card);
      else {
        if (old) old.remove();
        card.classList.add('enter');
        featBox.appendChild(card);
      }
      el.classList.add('has-featured');
      extraClasses.add('has-featured');
      armFeatTimer(left);
    }
    function armFeatTimer(left) {
      clearTimeout(featTimer);
      // The engine says when to remove it; if that signal is lost, remove it by time.
      if (left !== Infinity) featTimer = setTimeout(() => drawFeatured(), Math.max(0, left + 1600));
    }
    function hideFeatured() {
      clearTimeout(featTimer);
      featKey = '';
      if (!featBox || !featBox.isConnected) return;
      for (const c of featBox.querySelectorAll('.msg:not(.out)')) c.classList.add('out');
      setTimeout(() => {
        if (!featBox || featKey) return;
        featBox.textContent = '';
        if (look.featLayout !== 'reserve') featBox.remove();
        el.classList.remove('has-featured');
        extraClasses.delete('has-featured');
      }, 200);
    }

    // ------------------------------------------------ dock scrolling
    // Two states. Following (scroll.stuck): the newest message stays in view. Holding (the person
    // reads history, points at rows, has a menu open): what is on screen must not move at all.
    //
    // The browser's own scroll anchoring is not enough for that: rows have fractional heights
    // (13 px × 1.45), and when the oldest rows leave the top (the row limit) or a picture above the
    // viewport finishes loading, it corrects scrollTop in whole pixels, so every letter jumps by a
    // fraction of a pixel ("micro-jumps"). So the dock turns it off (css/dock.css: overflow-anchor:
    // none) and holds one row itself: the anchor (the row under the pointer, else the first visible
    // row) keeps its exact top. Drift is absorbed by extra room above the first row (the list's top
    // padding, kept to 1/64 px like the browser's layout units), by whole-pixel scrolling and, when
    // the list grew at the bottom, by blank room under the last row (bottom padding). Inline padding
    // on the list only: a custom property there would restyle every row. The check runs
    // right after every change of the rows and from ResizeObservers (pictures, the list's own
    // size), which fire after layout and before paint: no frame ever shows a moved row.
    // Leaving the hold: one short glide to the newest (catchUp).
    let stuck = true;
    let hold = null;            // while holding: { el, top, comp, slack, pad: [top, bottom] }
    let pref = null;            // the row the page wants held (under the pointer, selected)
    let ownTop = -1;            // the scrollTop set here last: tells our scrolling from the person's
    let userAt = -1e9, pointerDown = false;
    let personMoved = false;    // the person scrolled, the scroll event is still to come
    let movedAt = -1e9;         // when all rows last moved on the screen
    // While holding, a row that gets another height moves those around it, but never the held one. That one may have
    // moved before it was held.
    let othersMovedAt = -1e9, heldMovedAt = -1e9;
    let catching = null;
    const scroll = {
      get stuck() { return stuck; },
      set stuck(v) {
        const on = !!v;
        if (on === stuck) return;
        stuck = on;
        if (dock) { if (on) endHold(); else startHold(); }
      },
      // The row to keep still (the dock passes the row under the pointer); null: the first visible.
      anchor(row) {
        const was = pref;
        pref = row && row.parentNode === list ? row : null;
        if (!hold || !pref || (pref === hold.el && pref === was)) return;
        if (pref !== hold.el && inView(pref)) {
          keep();
          holdRow(pref);
        }
        drawHeldRepeats();
      },
      get holding() { return !!hold; },
      // The last scrolling was the engine's own (holding still, following), not the person's.
      get ours() { return list.scrollTop === ownTop; },
      // When this row last moved on the screen (performance.now()): a click right after that may have
      // been meant for another one.
      movedAt(row) { return Math.max(movedAt, hold && row === hold.el ? heldMovedAt : othersMovedAt); },
    };
    const nearBottom = () => list.scrollHeight - list.scrollTop - list.clientHeight < 40;
    const snap = v => Math.round(v * 64) / 64;
    // For a moment after the wheel, a key or a finger, scrolling is the person's. On a computer with too
    // much to do that moment has to be longer: until the page has drawn a few frames since.
    const FRAMES = 12;
    let framesLeft = 0;
    const countFrames = () => { if (--framesLeft > 0) requestAnimationFrame(countFrames); };
    const personActs = () => {
      userAt = performance.now();
      if (framesLeft <= 0) requestAnimationFrame(countFrames);
      framesLeft = FRAMES;
    };
    const userScrolling = () => {
      const since = performance.now() - userAt;
      return pointerDown || since < 600 || (framesLeft > 0 && since < 5000);
    };
    const rowRO = dock && window.ResizeObserver ? new ResizeObserver(() => keep()) : null;

    function setTop(v) {
      const was = list.scrollTop;
      list.scrollTop = v;
      ownTop = list.scrollTop;
      if (stuck && ownTop !== was) movedAt = performance.now();
    }
    function toBottom() {
      stopCatch();
      scroll.stuck = true;
      setTop(list.scrollHeight);
      if (opts.onUnread) opts.onUnread(false);
    }
    // At most once per frame: during a raid the dock would otherwise measure itself per message.
    let scrollQueued = false;
    function scheduleScroll() {
      if (scrollQueued) return;
      scrollQueued = true;
      const run = () => { if (!scrollQueued) return; scrollQueued = false; if (stuck && !catching) toBottom(); };
      requestAnimationFrame(run);
      setTimeout(run, 150); // frames may not be drawn (a hidden dock): scroll anyway
    }
    // Follow again: one short glide (180 ms) to the newest; from far away only the last screen.
    function catchUp() {
      const end = () => list.scrollHeight - list.clientHeight;
      const far = skipped ? Infinity : end() - list.scrollTop;
      scroll.stuck = true; // may trim or redraw the rows
      if (opts.onUnread) opts.onUnread(false);
      const dist = Math.min(end(), Math.max(far, end() - list.scrollTop));
      const still = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
      if (dist < 2 || still || document.hidden) { toBottom(); return; }
      stopCatch();
      // Measured from the bottom: rows that arrive or leave meanwhile do not make it stutter.
      const d0 = Math.min(dist, list.clientHeight * 1.5), t0 = performance.now();
      setTop(end() - d0);
      const c = catching = { raf: 0, timer: 0 };
      const step = now => {
        if (catching !== c) return;
        if (!stuck) { stopCatch(); return; }
        const k = Math.min(1, (now - t0) / 180);
        setTop(end() - Math.round(d0 * Math.pow(1 - k, 3)));
        if (k < 1) c.raf = requestAnimationFrame(step);
        else toBottom();
      };
      c.raf = requestAnimationFrame(step);
      c.timer = setTimeout(() => { if (catching === c && stuck) toBottom(); }, 400); // no frames (hidden)
    }
    function stopCatch() {
      if (!catching) return;
      cancelAnimationFrame(catching.raf);
      clearTimeout(catching.timer);
      catching = null;
    }

    const visible = row => !row._gone && row.offsetParent !== null;
    function firstVisible() {
      const top = list.getBoundingClientRect().top;
      for (const row of list.children) {
        if (!visible(row)) continue;
        if (row.getBoundingClientRect().bottom > top + 1) return row;
      }
      return null;
    }
    function setComp(c) {
      hold.comp = Math.max(0, snap(c));
      list.style.paddingTop = (hold.pad[0] + hold.comp) + 'px';
    }
    function setSlack(px) {
      hold.slack = px;
      list.style.paddingBottom = (hold.pad[1] + px) + 'px';
    }
    // The row in view to hold: the page's choice when it is on screen, else the first visible one.
    function inView(row) {
      if (!row || row.parentNode !== list || !visible(row)) return false;
      const r = row.getBoundingClientRect(), box = list.getBoundingClientRect();
      return r.bottom > box.top && r.top < box.bottom;
    }
    function holdRow(el) {
      if (el !== hold.el) heldMovedAt = othersMovedAt;
      hold.el = el;
      hold.top = el ? el.getBoundingClientRect().top : 0;
    }
    function reanchor() {
      holdRow(inView(pref) ? pref : firstVisible());
      ownTop = list.scrollTop;
    }
    function startHold() {
      stopCatch();
      if (hold || !list.isConnected) return;
      const cs = getComputedStyle(list);
      hold = { el: null, top: 0, comp: 0, slack: 0, pad: [parseFloat(cs.paddingTop) || 0, parseFloat(cs.paddingBottom) || 0] };
      reanchor();
      // The spacer stops pushing rows to the bottom; keep() moves the room it took into the padding.
      list.classList.add('holding');
      setComp(0);
      setSlack(0);
      keep();
      if (rowRO) for (const row of list.children) rowRO.observe(row);
    }
    function endHold() {
      if (!hold) return;
      releasing = true;
      drawHeldRepeats();
      releasing = false;
      const el = hold.el && hold.el.isConnected ? hold.el : null;
      const top0 = el ? el.getBoundingClientRect().top : 0;
      hold = null;
      if (rowRO) rowRO.disconnect();
      list.classList.remove('holding');
      list.style.paddingTop = '';
      list.style.paddingBottom = '';
      // The view stays where it was; the catch-up (or the next message) starts from there.
      if (el) setTop(list.scrollTop + Math.round(el.getBoundingClientRect().top - top0));
      // Back to the normal number of rows. Measured from the end, so the last rows do not move.
      if (skipped) { rerender(); return; }
      if (list.children.length - pastCount() <= maxRows()) return;
      const fromEnd = list.scrollHeight - list.scrollTop;
      trimRows();
      setTop(list.scrollHeight - fromEnd);
    }
    // The anchor moved by d: move it back. Exact to the layout unit, in at most a few passes.
    function keep() {
      if (!hold) return;
      if (list.scrollTop !== ownTop) {
        if (userScrolling()) { personMoved = true; reanchor(); return; }
        ownTop = list.scrollTop; // clamped by the browser: corrected below like any other move
      }
      let el = hold.el;
      if (!el || el.parentNode !== list || !visible(el)) { reanchor(); return; }
      for (let i = 0; i < 4; i++) {
        const d = snap(el.getBoundingClientRect().top - hold.top);
        if (!d) return;
        let c = hold.comp - d;
        if (c < 0) {
          // Grew above (or the view grew at the bottom): scroll down by whole pixels, with blank
          // room under the last row when the list has no more to scroll.
          const need = Math.ceil(-c);
          const room = Math.floor(list.scrollHeight - list.clientHeight - list.scrollTop);
          if (room < need) setSlack(hold.slack + need - room);
          const before = list.scrollTop;
          setTop(before + need);
          c += list.scrollTop - before;
        } else if (c >= 1 && list.scrollTop >= 1) {
          // Shrank above (old rows left): give the space back by scrolling up the same amount.
          const before = list.scrollTop;
          setTop(before - Math.min(Math.floor(c), Math.floor(before)));
          c -= before - list.scrollTop;
        }
        setComp(c);
      }
    }
    // Called by the row code after it changed the rows.
    function rowsChanged(added) {
      if (!hold) return;
      if (added && rowRO) rowRO.observe(added);
      keep();
    }
    function topVisible() {
      const top = list.getBoundingClientRect().top;
      for (const row of list.children) {
        const r = row.getBoundingClientRect();
        if (r.bottom > top + 1) return { id: row.dataset.id, off: r.top - top, fromBottom: list.scrollHeight - list.scrollTop };
      }
      return null;
    }
    function restoreScroll(a) {
      const row = rows.get(a.id);
      if (row) setTop(list.scrollTop + row.getBoundingClientRect().top - list.getBoundingClientRect().top - a.off);
      else setTop(list.scrollHeight - a.fromBottom); // that message is hidden now
      if (nearBottom()) { scroll.stuck = true; if (opts.onUnread) opts.onUnread(false); }
    }
    if (dock) {
      // Only the person's own scrolling decides "reading history"; ours (holding, following) does not.
      const mark = personActs;
      for (const t of ['wheel', 'touchmove']) list.addEventListener(t, mark, { passive: true });
      list.addEventListener('pointerdown', () => { mark(); pointerDown = true; }, { passive: true });
      for (const t of ['pointerup', 'pointercancel']) window.addEventListener(t, () => { if (pointerDown) mark(); pointerDown = false; }, { passive: true });
      // (typing in a text field does not scroll the chat)
      window.addEventListener('keydown', e => { if (!/^(INPUT|TEXTAREA|SELECT)$/.test(e.target && e.target.tagName)) mark(); });
      list.addEventListener('scroll', () => {
        const person = (list.scrollTop !== ownTop || personMoved) && userScrolling();
        personMoved = false;
        if (!person) return;
        movedAt = performance.now();
        stopCatch();
        if (hold) reanchor();
        const near = nearBottom();
        if (opts.onUserScroll) opts.onUserScroll(near); else scroll.stuck = near;
        if (stuck && opts.onUnread) opts.onUnread(false);
        // Close to the end of the rows, and more messages wait in the store: draw them.
        if (hold && skipped && list.scrollHeight - list.scrollTop - list.clientHeight < 2 * list.clientHeight) rerender();
      }, { passive: true });
      // A picture arrived: it takes its own shape now, and the held row is corrected in the same
      // task (no frame in between). Following: the newest stays in view.
      for (const t of ['load', 'error']) {
        list.addEventListener(t, e => {
          const img = e.target;
          if (img && img.classList && img.classList.contains('pending')) img.classList.remove('pending');
          if (hold) keep(); else if (stuck) scheduleScroll();
        }, true);
      }
      // The list changed size (the notice strip, "on screen now", the dock was resized): keep the
      // newest in view, or the held row where it is.
      if (window.ResizeObserver) new ResizeObserver(() => { if (stuck) scheduleScroll(); else keep(); }).observe(list);
      // The font of a style arrived: every row has another height now.
      if (document.fonts) document.fonts.addEventListener('loadingdone', () => { if (stuck) scheduleScroll(); });
    }

    // ------------------------------------------------ init (every (re)connect)
    // d: the `init` payload. o.look: the look to apply first (one rebuild instead of two).
    function init(d, o2) {
      const data = d && typeof d === 'object' ? d : {};
      if (o2 && o2.look) setLook(o2.look, true);
      setMe(data.me, true);
      setFilters(data.filters, true);
      const known = new Map(store.map(m => [m.id, m]));
      pruneAt = Infinity; // what is too much can be told only once everything is there and in order
      for (const m of Array.isArray(data.history) ? data.history : []) {
        if (!m || !m.id) continue;
        const mine = known.get(m.id);
        if (!mine) { if (ingest(m) && opts.onAdd) opts.onAdd(m, false); continue; }
        if (m.hidden) mine.hidden = true; else delete mine.hidden; // reconnected: refresh "hidden"
      }
      // Mentions, donations, subscriptions and raids from before that history. They are no news: the
      // "all" view leaves them out, Mentions and Events show those that belong there now.
      if (dock && Array.isArray(data.kept)) {
        for (const m of data.kept) {
          if (!m || !m.id || !ingest(m)) continue;
          early.add(m.id);
          if (opts.onAdd) opts.onAdd(m, false);
        }
      }
      if (dock && Array.isArray(data.deleted)) {
        const gone = new Map(data.deleted.filter(x => x && x.id).map(x => [x.id, x.reason]));
        for (const m of store) if (gone.has(m.id)) m.deleted = cleanReason(gone.get(m.id));
      }
      store.sort((a, b) => (a.ts || 0) - (b.ts || 0));
      pruneAt = STORE_MAX + 50;
      if (dock && store.length >= pruneAt) prune();
      featured = cleanFeatured(data.featured);
      rerender();
      drawFeatured(true);
      if (opts.onFeatured) opts.onFeatured(featured);
    }

    const inst = {
      el, list, store,
      get look() { return look; },
      get featured() { return featured; },
      get filters() { return filters; },
      get featuredSec() { return featuredSec; },
      get hlOn() { return hlOn; },
      scroll,
      setLook, setFilters, setMe, setHiddenUsers(s) { if (setHiddenUsers(s) && dock) refreshAll(); },
      init, add, del, clearChannel, clearAll, hide, setFeatured,
      rerender, refreshRows, refreshAll, replaceRows,
      render(m) { const r = render(m, false, true); r.classList.add('instant'); return r; },
      // For rows from now on; refreshAll() for those that are there.
      setDress(fn) { dress = fn || null; applyClasses(); },
      row: id => rows.get(id) || null,
      message: byId,
      fx, isHl, isBot, cleanName, allowed,
      toBottom, scheduleScroll, catchUp,
      toggleClass(name, on) { if (on) extraClasses.add(name); else extraClasses.delete(name); applyClasses(); },
      // Handlers for Api.events(); pages add their own (settings, status, …) on top.
      handlers() {
        return {
          init: d => init(d),
          msg: add,
          del,
          clear: clearChannel,
          'clear-all': clearAll,
          hide,
          feature: setFeatured,
          pic: picReady,
          filters: d => setFilters(d && d.filters),
          me: d => setMe(d && d.me),
        };
      },
      destroy() {
        clearRows();
        clearTimeout(featTimer);
        if (cssEl) cssEl.remove();
      },
    };
    setFilters(null, true);
    setLook({}, true);
    return inst;
  }

  // ---------------------------------------------------------------- page helpers
  // The engine sends its build id in `init`; a different one means the engine was updated while
  // this page stayed open (an OBS source, the dock): reload. `busy()` → true postpones (the dock
  // while the pointer is over it or a menu is open). At most 3 reloads in 5 minutes.
  const BUILD = (document.querySelector('meta[name="build"]') || {}).content || '';
  let reloadWanted = false, reloadTimer = 0, reloadBusy = null;
  const RELOADS = 'streamchat.reloads';
  function reloadTimes() {
    try { return JSON.parse(sessionStorage.getItem(RELOADS) || '[]'); } catch (e) { /* no storage */ }
    try { return JSON.parse((/^sc-reloads:(.*)$/.exec(window.name) || [])[1] || '[]'); } catch (e) { return []; }
  }
  function saveReloadTimes(list) {
    const s = JSON.stringify(list);
    try { sessionStorage.setItem(RELOADS, s); return; } catch (e) { /* no storage */ }
    try { window.name = 'sc-reloads:' + s; } catch (e) { /* ignore */ }
  }
  function tryReload() {
    if (!reloadWanted) return false;
    clearTimeout(reloadTimer);
    if (reloadBusy && reloadBusy()) { reloadTimer = setTimeout(tryReload, 3000); return false; }
    const now = Date.now();
    const raw0 = reloadTimes();
    const list = (Array.isArray(raw0) ? raw0 : []).filter(t => typeof t === 'number' && now - t >= 0 && now - t < 5 * 60000);
    if (list.length >= 3) { reloadWanted = false; console.error('the page did not update to the new engine (3 reloads in 5 minutes)'); return false; }
    list.push(now);
    saveReloadTimes(list);
    location.reload();
    return true;
  }
  // → true when the page is reloading (stop drawing).
  function checkBuild(build, busy) {
    if (!build || !BUILD || build === BUILD) return false;
    reloadWanted = true;
    reloadBusy = busy || null;
    return tryReload();
  }

  // Page errors and pictures that fail, for "Send report" (POST /api/client-report): once a minute
  // and 10 s after an error. Not for previews.
  function reporter(kind, pid) {
    const errors = [];
    const imgErrors = {};
    let at = 0, timer = 0;
    const soon = () => { if (!timer) timer = setTimeout(send, Math.max(0, at + 10000 - Date.now())); };
    const note = msg => { errors.push({ at: Date.now(), msg: String(msg || 'error').slice(0, 300) }); if (errors.length > 20) errors.shift(); soon(); };
    const hostOf = src => {
      try {
        const u = new URL(src, location.href);
        return (u.pathname === '/pic' ? new URL(u.searchParams.get('u') || '').host : u.host) || '?';
      } catch (e) { return '?'; }
    };
    window.addEventListener('error', e => {
      const t = e.target;
      if (t && (t.tagName === 'IMG' || t.tagName === 'LINK')) {
        const host = hostOf(t.currentSrc || t.src || t.href).slice(0, 100);
        if (host in imgErrors || Object.keys(imgErrors).length < 30) imgErrors[host] = (imgErrors[host] || 0) + 1;
        return;
      }
      if (t && t.tagName) return;
      note((e.message || 'error') + (e.filename ? ' (' + String(e.filename).split('/').pop() + ':' + (e.lineno || 0) + ')' : ''));
    }, true);
    window.addEventListener('unhandledrejection', e => note('promise: ' + ((e.reason && e.reason.message) || e.reason)));
    // Animated emotes (7TV, BTTV, gif) are the main load on OBS.
    const ANIM = /\.gif(\?|$)|cdn\.7tv\.app|cdn\.betterttv\.net|\/animated\//i;
    function send() {
      clearTimeout(timer);
      timer = 0;
      at = Date.now();
      let animated = 0;
      for (const i of document.images) if (ANIM.test(i.dataset.u || i.src || '')) animated++;
      const body = { pid, kind, page: (location.pathname + location.search).slice(0, 200), errors: errors.slice(),
        imgErrors: Object.assign({}, imgErrors), animated, w: innerWidth, h: innerHeight };
      // At most 4 KB: drop old errors first, then picture hosts.
      let s = JSON.stringify(body);
      while (s.length * 2 > 3900 && (body.errors.length || Object.keys(body.imgErrors).length)) {
        if (body.errors.length) body.errors.shift(); else delete body.imgErrors[Object.keys(body.imgErrors)[0]];
        s = JSON.stringify(body);
      }
      if (window.Api) window.Api.post('/api/client-report', body);
    }
    setTimeout(send, 5000);
    setInterval(send, 60000);
    return { note };
  }

  // A page id that survives reloads of the same OBS source (the engine ties reports to it).
  function pageId(prefix) {
    let id = '';
    try { id = sessionStorage.getItem('streamchat.pid') || ''; } catch (e) { /* no storage */ }
    if (!/^[a-z0-9]{6,24}$/.test(id)) {
      id = prefix + Math.random().toString(36).slice(2, 11);
      try { sessionStorage.setItem('streamchat.pid', id); } catch (e) { /* no storage */ }
    }
    return id;
  }

  // Three messages that show a style at a glance: a subscriber, a moderator, a paid message.
  function samples() {
    const now = Date.now();
    const t = (k, f) => T(k, null, f);
    return [
      { id: 'sample:1', sample: true, ts: now - 3000, platform: 'twitch', channel: 'sample',
        user: { name: 'Jebochka', color: '#ff7a45', badges: [{ type: 'subscriber', title: '' }] },
        parts: [{ t: 'text', v: t('chat.sample.text1', 'Hi everyone, great stream today') }] },
      { id: 'sample:2', sample: true, ts: now - 2000, platform: 'youtube', channel: 'sample',
        user: { name: 'Ярослав', color: '#5fb8ff', badges: [{ type: 'moderator', title: '' }] },
        parts: [{ t: 'text', v: t('chat.sample.text2', 'What graphics settings are you on?') }] },
      { id: 'sample:3', sample: true, ts: now - 1000, platform: 'kick', channel: 'sample',
        user: { name: 'Kaktoos_', color: '#c792ea', badges: [] },
        event: { type: 'superchat', label: t('chat.sample.event3', 'Super Chat · $5.00'), color: '#ffca28' },
        parts: [{ t: 'text', v: t('chat.sample.text3', 'Thanks for the stream, keep it up') }] },
    ];
  }

  window.Chat = {
    create,
    DEFAULTS,
    FIELDS: FIELDS.map(f => f[0]),
    GLOBAL_KEYS,
    normalizeLook,
    lookFromQuery,
    samples,
    checkBuild,
    tryReload,
    reporter,
    pageId,
    readable,
    scopeCss,
    pics: { src: picSrc, ready: picReady, refresh: picRefresh },
  };
})();
