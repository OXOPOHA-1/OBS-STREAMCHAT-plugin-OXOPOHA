// Translations. Contract: the design notes ("ui-design", kept outside this repository), "I18n".
// Dictionaries live in /locale/<lang>/<area>.json; keys are dotted and start with the area
// ("dock.send"). A value is a string with {name} placeholders, or a plural object
// { one, few, many, other } used through I18n.n().
(function () {
  'use strict';

  const LANGS = ['ru', 'en'];
  const PLURAL = ['zero', 'one', 'two', 'few', 'many', 'other'];

  function normalize(v) {
    const s = String(v || '').trim().toLowerCase();
    if (s.startsWith('ru')) return 'ru';
    if (s.startsWith('en')) return 'en';
    return '';
  }

  function detect() {
    const meta = document.querySelector('meta[name="lang"]');
    const fromMeta = normalize(meta && meta.getAttribute('content'));
    if (fromMeta) return fromMeta;
    let fromUrl = '';
    try { fromUrl = normalize(new URLSearchParams(location.search).get('lang')); } catch (e) { /* ignore */ }
    if (fromUrl) return fromUrl;
    return normalize(navigator.language) === 'ru' ? 'ru' : 'en';
  }

  const isPlural = v => v && typeof v === 'object' && !Array.isArray(v) &&
    typeof v.other === 'string' && Object.keys(v).every(k => PLURAL.includes(k));

  // Accepts flat files ({"dock.send": "…"}) and nested ones ({"dock": {"send": "…"}}).
  function flatten(obj, prefix, out) {
    for (const k of Object.keys(obj || {})) {
      const v = obj[k];
      const key = prefix ? prefix + '.' + k : k;
      if (typeof v === 'string' || isPlural(v)) out[key] = v;
      else if (v && typeof v === 'object' && !Array.isArray(v)) flatten(v, key, out);
    }
    return out;
  }

  async function fetchArea(lang, area) {
    try {
      const r = await fetch('/locale/' + lang + '/' + area + '.json', { cache: 'no-cache' });
      if (!r.ok) return {};
      return flatten(await r.json(), '', {});
    } catch (e) {
      return {};
    }
  }

  let lang = detect();
  const areas = new Set();
  let dict = Object.create(null);
  const listeners = new Set();
  let pluralRules = null;
  let numberFmt = null;
  const fmtCache = new Map();

  function resetFormatters() {
    pluralRules = new Intl.PluralRules(lang);
    numberFmt = new Intl.NumberFormat(lang);
    fmtCache.clear();
  }
  resetFormatters();
  document.documentElement.lang = lang;

  async function loadInto(target, list) {
    const jobs = [];
    for (const area of list) {
      jobs.push(fetchArea('en', area));
      jobs.push(lang === 'en' ? Promise.resolve({}) : fetchArea(lang, area));
    }
    const parts = await Promise.all(jobs);
    for (let i = 0; i < parts.length; i += 2) Object.assign(target, parts[i], parts[i + 1]);
  }

  function fill(text, params) {
    if (!params) return text;
    return text.replace(/\{(\w+)\}/g, (m, name) =>
      Object.prototype.hasOwnProperty.call(params, name) && params[name] != null ? String(params[name]) : m);
  }

  function dateFmt(opts) {
    const id = JSON.stringify(opts);
    let f = fmtCache.get(id);
    if (!f) { f = new Intl.DateTimeFormat(lang, opts); fmtCache.set(id, f); }
    return f;
  }

  const I18n = {
    get lang() { return lang; },
    langs: LANGS.slice(),

    // Fetches the areas (in the page language plus English as fallback). Safe to call again
    // with more areas later.
    async load(list) {
      const want = (Array.isArray(list) ? list : [list]).filter(a => a && !areas.has(a));
      want.forEach(a => areas.add(a));
      if (want.length) await loadInto(dict, want);
    },

    has(key) { return Object.prototype.hasOwnProperty.call(dict, key); },

    t(key, params) {
      const v = dict[key];
      if (v == null) return key;
      return fill(typeof v === 'string' ? v : v.other, params);
    },

    n(key, count, params) {
      const v = dict[key];
      const num = Number(count) || 0;
      const p = Object.assign({}, params, { n: numberFmt.format(num) });
      if (v == null) return key;
      if (typeof v === 'string') return fill(v, p);
      const form = v[pluralRules.select(num)];
      return fill(typeof form === 'string' ? form : v.other, p);
    },

    // Fills data-i18n (text), data-i18n-title, data-i18n-placeholder and data-i18n-aria.
    apply(root) {
      const base = root || document;
      const sel = '[data-i18n],[data-i18n-title],[data-i18n-placeholder],[data-i18n-aria]';
      const nodes = Array.from(base.querySelectorAll(sel));
      if (base.nodeType === 1 && base.matches(sel)) nodes.unshift(base);
      for (const el of nodes) {
        const d = el.dataset;
        if (d.i18n) el.textContent = I18n.t(d.i18n);
        if (d.i18nTitle) el.title = I18n.t(d.i18nTitle);
        if (d.i18nPlaceholder) el.placeholder = I18n.t(d.i18nPlaceholder);
        if (d.i18nAria) el.setAttribute('aria-label', I18n.t(d.i18nAria));
      }
    },

    onchange(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },

    // Switches the page language: reloads every loaded area, re-applies, notifies.
    async setLang(next) {
      const want = normalize(next);
      if (!want || want === lang) return;
      lang = want;
      resetFormatters();
      const fresh = Object.create(null);
      await loadInto(fresh, Array.from(areas));
      dict = fresh;
      document.documentElement.lang = lang;
      I18n.apply();
      for (const fn of Array.from(listeners)) {
        try { fn(lang); } catch (e) { console.error(e); }
      }
    },

    time(ms) { return dateFmt({ hour: '2-digit', minute: '2-digit' }).format(new Date(ms)); },
    dateTime(ms) {
      return dateFmt({ day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' })
        .format(new Date(ms));
    },
    number(v) { return numberFmt.format(v); },
  };

  window.I18n = I18n;
})();
