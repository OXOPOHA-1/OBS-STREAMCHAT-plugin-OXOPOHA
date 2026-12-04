// Settings section "Profanity" (id "filters"), plus FilterKit: the helpers shared by the five
// filter sections (filters, replacements, antispam, commands, mentions).
//
// FilterKit (window.FilterKit; this file loads first, the other four use it):
//   engine()            -> Promise<StreamFilters|null>  loads /js/filters.js once if the page lacks it
//   ensureCss()         links css/settings-filters.css if the shell has not
//   store(ctx, section, onChange) -> { get(), set(field, value, delayMs?), flush(), busy() }
//                       field edits of one filters section, sent as partial patches; a value typed
//                       but not yet acknowledged wins over the event stream until the engine answers
//   choices({name, items:[{v, title, hint?, art?}], value, onChange, label}) -> { el, set(v) }
//   seg({items:[{v, label}], value, onChange, label, small}) -> { el, set(v) }
//   switchRow({id, title, hint, onChange}) -> { el, input }
//   row({title, hint, control, labelFor, wide, top}) -> element
//   thumb(image, {size, faded, placeholder}) / imageButton({...}) / pickImage({title, none})
//   chipEditor({...}) a list of removable chips with an "add" field
//   newId, cleanText, cleanImage, low, setVal, keepFocus, when(ms)
//
// Filters live in ctx.filters (GET/POST /api/filters; see the design notes ("http-api", kept outside this repository) 3.2):
//   censor: { enabled, mode: image|stars|hide, image, groups: {id: {enabled, image}}, extra: [{id, word, image}], whitelist }
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (k, p) => I18n.t(k, p);
  const CSS_HREF = '/css/settings-filters.css';
  const LOCAL_IMG = /^\/img\/[0-9a-f]{16}\.(png|jpg|gif|webp)$/;

  // =====================================================================================
  // FilterKit
  // =====================================================================================
  let enginePromise = null;
  function engine() {
    if (window.StreamFilters) return Promise.resolve(window.StreamFilters);
    if (!enginePromise) {
      enginePromise = new Promise(resolve => {
        const s = document.createElement('script');
        s.src = '/js/filters.js';
        s.onload = () => resolve(window.StreamFilters || null);
        s.onerror = () => { s.remove(); enginePromise = null; resolve(null); };
        document.head.appendChild(s);
      });
    }
    return enginePromise;
  }
  engine();

  function ensureCss() {
    if (document.querySelector('link[href="' + CSS_HREF + '"]')) return;
    const l = document.createElement('link');
    l.rel = 'stylesheet';
    l.href = CSS_HREF;
    document.head.appendChild(l);
  }

  const clone = o => (o === undefined ? undefined : JSON.parse(JSON.stringify(o)));
  const low = s => String(s == null ? '' : s).toLowerCase().replace(/ё/g, 'е');
  const cleanText = (v, max) => Array.from(String(v == null ? '' : v).replace(/[\u0000-\u001f\u007f]/g, ' ')
    .replace(/\s+/g, ' ').trim()).slice(0, max || 60).join('').trim();

  function newId(prefix) {
    const b = new Uint8Array(6);
    crypto.getRandomValues(b);
    return prefix + Array.from(b, x => x.toString(16).padStart(2, '0')).join('');
  }

  // An image as the engine stores it: https or an uploaded /img/…, a short name, a source.
  function cleanImage(it, source) {
    if (!it || typeof it.url !== 'string') return null;
    let url = it.url.trim();
    if (url.startsWith('//')) url = 'https:' + url;
    if (!/^https:\/\/[^\s"'<>\\`]+$/i.test(url) && !LOCAL_IMG.test(url)) return null;
    const out = { url, name: cleanText(it.name, 60), source: source || it.source || 'url' };
    if (typeof it.id === 'string' && /^[0-9A-Za-z_-]{1,40}$/.test(it.id)) out.id = it.id;
    return out;
  }

  // Never overwrite what the person is typing.
  function setVal(input, v) {
    const s = v == null ? '' : String(v);
    if (document.activeElement === input || input.value === s) return;
    input.value = s;
  }

  // Rebuild a list without losing keyboard focus (elements carry data-fk).
  function keepFocus(box, build, fallback) {
    const a = document.activeElement;
    const inside = a && a !== document.body && box.contains(a);
    const key = inside ? a.dataset.fk : null;
    build();
    if (!inside || box.contains(document.activeElement)) return;
    const n = key && box.querySelector('[data-fk="' + CSS.escape(key) + '"]');
    if (n) n.focus();
    else if (fallback) fallback.focus();
  }

  function when(ms) {
    if (!ms) return '';
    const d = new Date(ms);
    const day = x => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
    const diff = Math.round((day(new Date()) - day(d)) / 86400000);
    if (diff === 0) return t('filters.kit.today', { time: I18n.time(ms) });
    if (diff === 1) return t('filters.kit.yesterday', { time: I18n.time(ms) });
    return I18n.dateTime(ms);
  }

  // ---------- edits of one filters section ----------
  function store(ctx, section, onChange) {
    const pending = new Map(); // field -> { value, sent }
    let timer = 0, busy = false, seq = 0;
    function get() {
      const base = clone((ctx.filters && ctx.filters[section]) || {});
      for (const [k, p] of pending) base[k] = clone(p.value);
      return base;
    }
    function set(field, value, delay) {
      pending.set(field, { value: clone(value), sent: 0 });
      if (onChange) onChange(field);
      clearTimeout(timer);
      timer = setTimeout(flush, delay || 0);
    }
    async function flush() {
      clearTimeout(timer);
      timer = 0;
      if (busy) { timer = setTimeout(flush, 150); return; }
      const n = ++seq;
      const patch = {};
      for (const [k, p] of pending) if (!p.sent) { patch[k] = p.value; p.sent = n; }
      if (!Object.keys(patch).length) return;
      busy = true;
      const r = await ctx.setFilters({ [section]: patch });
      busy = false;
      for (const [k, p] of Array.from(pending)) if (p.sent === n) pending.delete(k);
      // A refused edit (the shell has shown why) goes back to what the engine has.
      if (!(r && r.ok !== false) && onChange) onChange(null);
    }
    return { get, set, flush, busy: () => busy || pending.size > 0 };
  }

  // ---------- controls ----------
  let uid = 0;
  const nextId = p => (p || 'fx') + (++uid);

  function row(o) {
    const label = o.labelFor
      ? h('label.row-label', { for: o.labelFor }, [h('span.title', { text: o.title }), o.hint ? h('span.hint', { text: o.hint }) : null])
      : h('div.row-label', [h('span.title', { text: o.title, id: o.titleId || null }), o.hint ? h('span.hint', { text: o.hint }) : null]);
    return h('div.row' + (o.top ? '.fx-top' : '') + (o.sw ? '.st-sw' : ''), [label,
      h('div.row-control' + (o.wide ? '.wide' : ''), o.control)]);
  }

  function switchRow(o) {
    const id = o.id || nextId('fxs');
    const input = h('input.switch', { type: 'checkbox', id });
    input.addEventListener('change', () => o.onChange(input.checked));
    const hint = o.hint ? h('span.hint', { text: o.hint }) : null;
    const el = h('div.row.st-sw', [
      h('label.row-label', { for: id }, [h('span.title', { text: o.title }), hint]),
      h('div.row-control', input)]);
    return { el, input, hint };
  }

  // Radio cards: a title, a one-line effect and an optional tiny illustration. Native radios,
  // so arrows move between them.
  function choices(o) {
    const name = nextId('fxc');
    const box = h('div.fx-choices', { role: 'radiogroup', 'aria-label': o.label || null });
    const inputs = [];
    for (const it of o.items) {
      const input = h('input.sr-only', { type: 'radio', name, value: it.v });
      input.addEventListener('change', () => { if (input.checked) { set(it.v); o.onChange(it.v); } });
      inputs.push(input);
      box.appendChild(h('label.fx-choice', { dataset: { v: it.v } }, [input,
        h('span.fx-choice-body', [
          h('span.fx-choice-title', [h('span.fx-radio', { 'aria-hidden': 'true' }), h('span', { text: it.title })]),
          it.hint ? h('span.hint', { text: it.hint }) : null,
          it.art || null])]));
    }
    const set = v => { for (const i of inputs) { i.checked = i.value === v; i.parentNode.classList.toggle('on', i.checked); } };
    set(o.value);
    return { el: box, set };
  }

  // Segmented choice with radio semantics and arrow keys.
  function seg(o) {
    const box = h('div.seg' + (o.small ? '.small' : ''), { role: 'radiogroup', 'aria-label': o.label || null, 'aria-labelledby': o.labelledBy || null });
    const btns = o.items.map((it, i) => {
      const b = h('button', { type: 'button', role: 'radio', text: it.label, dataset: { v: it.v } });
      b.addEventListener('click', () => { if (b.getAttribute('aria-checked') !== 'true') { set(it.v); o.onChange(it.v); } });
      b.addEventListener('keydown', e => {
        const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
        if (!d) return;
        e.preventDefault();
        const nb = btns[(i + d + btns.length) % btns.length];
        nb.focus();
        nb.click();
      });
      box.appendChild(b);
      return b;
    });
    function set(v) {
      let any = false;
      for (const b of btns) {
        const on = b.dataset.v === v;
        any = any || on;
        b.setAttribute('aria-checked', String(on));
        b.tabIndex = on ? 0 : -1;
      }
      if (!any && btns[0]) btns[0].tabIndex = 0;
    }
    set(o.value);
    return { el: box, set };
  }

  // ---------- pictures ----------
  function thumb(image, o) {
    const opts = o || {};
    const box = h('span.fx-thumb' + (opts.size ? '.' + opts.size : '') + (opts.faded ? '.faded' : ''), { 'aria-hidden': 'true' });
    if (image && image.url) {
      const img = new Image();
      img.alt = '';
      img.decoding = 'async';
      img.onerror = () => { img.remove(); box.classList.add('broken'); box.appendChild(icon('alert', 14)); };
      img.src = Icons.pic(image.url);
      box.appendChild(img);
    } else box.appendChild(icon(opts.placeholder || 'image', opts.size === 'lg' ? 22 : 16));
    return box;
  }

  // A button showing the picture (or the fallback, faded) and a short text.
  // o: { image, fallback, empty, aria, onPick(): Promise, compact, fk }
  function imageButton(o) {
    const b = h('button.fx-imgbtn' + (o.compact ? '.compact' : ''), { type: 'button', dataset: o.fk ? { fk: o.fk } : null });
    function draw(image, fallback) {
      b.textContent = '';
      b.classList.toggle('has', !!image);
      b.appendChild(thumb(image || fallback, { faded: !image }));
      const text = image ? image.name || t('filters.kit.picture') : o.empty;
      if (!o.compact) b.appendChild(h('span.fx-imgbtn-text', { text }));
      b.setAttribute('aria-label', o.aria + ': ' + text);
      b.title = o.compact ? text : '';
    }
    draw(o.image, o.fallback);
    b.addEventListener('click', () => o.onPick());
    b.redraw = draw;
    return b;
  }

  // pickImage({title, none}) -> Promise<Image | null (the "none" button) | undefined (cancelled)>
  const PICK_TAB_KEY = 'streamchat.pickerTab';
  const TYPE_BY_EXT = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', webp: 'image/webp' };
  const is7tvLink = s => /(^|\/\/|\.)7tv\.(app|io)\//i.test(s) || /^[0-9A-HJKMNP-TV-Z]{26}$/i.test(s) || /^[0-9a-f]{24}$/i.test(s);

  function pickImage(opts) {
    const o = opts || {};
    return new Promise(resolve => {
      let result;
      let tab = 'stv';
      try { const s = localStorage.getItem(PICK_TAB_KEY); if (['stv', 'emotes', 'own'].includes(s)) tab = s; } catch (e) { /* private window */ }
      const opener = document.activeElement;
      const dlg = h('dialog.dialog.wide.fx-picker', { 'aria-labelledby': 'fxPickTitle' });
      const finish = v => { result = v; if (dlg.open) dlg.close(); };

      const close = h('button.btn.icon.ghost.small', { type: 'button', 'aria-label': t('common.closeDialog') }, icon('close', 18));
      close.addEventListener('click', () => finish(undefined));
      const head = h('div.dialog-head', [h('h2#fxPickTitle', { text: o.title || t('filters.pick.title') }), close]);

      const TABS = [['stv', 'filters.pick.tab.stv'], ['emotes', 'filters.pick.tab.emotes'], ['own', 'filters.pick.tab.own']];
      const tabs = h('div.tabs.fx-pick-tabs', { role: 'tablist', 'aria-label': t('filters.pick.from') });
      const panels = {};
      const tabBtns = TABS.map(([v, k], i) => {
        const b = h('button', { type: 'button', role: 'tab', id: 'fxTab-' + v, 'aria-controls': 'fxPanel-' + v, i18n: k });
        b.addEventListener('click', () => select(v, false));
        b.addEventListener('keydown', e => {
          let j = null;
          if (e.key === 'ArrowRight') j = (i + 1) % TABS.length;
          else if (e.key === 'ArrowLeft') j = (i + TABS.length - 1) % TABS.length;
          else if (e.key === 'Home') j = 0;
          else if (e.key === 'End') j = TABS.length - 1;
          if (j === null) return;
          e.preventDefault();
          tabBtns[j].focus();
          select(TABS[j][0], false);
        });
        tabs.appendChild(b);
        return b;
      });

      const state = (box, text, err) => { box.textContent = text || ''; box.classList.toggle('danger', !!err); };

      function grid(box, items, source) {
        box.textContent = '';
        for (const it of items) {
          const image = cleanImage(it, source);
          if (!image) continue;
          const img = new Image();
          img.alt = '';
          img.loading = 'lazy';
          img.decoding = 'async';
          img.onerror = () => img.replaceWith(icon('alert', 18));
          img.src = Icons.pic(image.url);
          const b = h('button.fx-pick-item', { type: 'button', title: image.name, 'aria-label': image.name || t('filters.kit.picture') },
            [h('span.fx-pick-img', img), h('span.fx-pick-name', { text: image.name })]);
          b.addEventListener('click', () => finish(image));
          box.appendChild(b);
        }
        return box.children.length;
      }

      // --- 7TV: search by name, or a link to one emote
      const stvQ = h('input.input', { type: 'search', id: 'fxStvQ', spellcheck: 'false', autocomplete: 'off',
        placeholder: t('filters.pick.stv.ph'), 'aria-label': t('filters.pick.stv.label') });
      const stvState = h('p.hint.fx-pick-state', { role: 'status' });
      const stvGrid = h('div.fx-pick-grid');
      let stvTimer = 0, stvSeq = 0;
      async function stvSearch() {
        const q = stvQ.value.trim();
        const n0 = ++stvSeq;
        if (!q) { stvGrid.textContent = ''; state(stvState, t('filters.pick.stv.start')); return; }
        const link = is7tvLink(q);
        if (!link && /^(https?:\/\/|www\.)/i.test(q)) { stvGrid.textContent = ''; state(stvState, t('filters.pick.stv.notLink'), true); return; }
        state(stvState, t(link ? 'filters.pick.stv.opening' : 'filters.pick.stv.searching'));
        const r = await Api.get(link ? '/api/7tv/emote?q=' + encodeURIComponent(q) : '/api/7tv/search?limit=48&q=' + encodeURIComponent(q));
        if (n0 !== stvSeq) return;
        if (!r || r.ok === false) { stvGrid.textContent = ''; state(stvState, (r && r.error) || t('common.error.generic'), true); return; }
        const n = grid(stvGrid, link ? [r.image] : r.items || [], '7tv');
        state(stvState, !n ? t('filters.pick.none') : link ? t('filters.pick.clickOne') : I18n.n('filters.pick.found', n));
      }
      stvQ.addEventListener('input', () => { clearTimeout(stvTimer); stvTimer = setTimeout(stvSearch, 350); });
      stvQ.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); clearTimeout(stvTimer); stvSearch(); } });
      panels.stv = h('section.fx-pick-panel', { role: 'tabpanel', id: 'fxPanel-stv', 'aria-labelledby': 'fxTab-stv' },
        [h('div.input-wrap', [icon('search', 16), stvQ]), stvState, stvGrid]);

      // --- emotes the engine already loaded for the channels
      const emQ = h('input.input', { type: 'search', spellcheck: 'false', autocomplete: 'off',
        placeholder: t('filters.pick.em.ph'), 'aria-label': t('filters.pick.em.label') });
      const emState = h('p.hint.fx-pick-state', { role: 'status' });
      const emGrid = h('div.fx-pick-grid');
      let emTimer = 0, emSeq = 0, emLoaded = false;
      async function emSearch() {
        const q = emQ.value.trim();
        const n0 = ++emSeq;
        state(emState, t('common.loading'));
        const r = await Api.get('/api/emotes?limit=120&q=' + encodeURIComponent(q));
        if (n0 !== emSeq) return;
        if (!r || r.ok === false) { state(emState, (r && r.error) || t('common.error.generic'), true); return; }
        emLoaded = true;
        const n = grid(emGrid, r.items || [], 'emote');
        state(emState, n ? (n >= 120 ? t('filters.pick.em.many') : q ? I18n.n('filters.pick.found', n) : t('filters.pick.clickOne'))
          : q ? t('filters.pick.em.noneQ', { q }) : t('filters.pick.em.empty'));
      }
      emQ.addEventListener('input', () => { clearTimeout(emTimer); emTimer = setTimeout(emSearch, 200); });
      panels.emotes = h('section.fx-pick-panel', { role: 'tabpanel', id: 'fxPanel-emotes', 'aria-labelledby': 'fxTab-emotes' },
        [h('div.input-wrap', [icon('search', 16), emQ]), emState, emGrid]);

      // --- own picture: a file (choose, drop, paste) or a link
      const file = h('input.sr-only', { type: 'file', accept: 'image/png,image/jpeg,image/gif,image/webp' });
      const drop = h('label.fx-drop', [file, icon('upload', 22), h('span.fx-drop-title', { i18n: 'filters.pick.own.drop' }),
        h('span.hint', { i18n: 'filters.pick.own.dropHint' })]);
      const ownState = h('p.hint.fx-pick-state', { role: 'status' });
      let uploading = false;
      async function upload(f) {
        if (!f || uploading) return;
        const ext = (String(f.name || '').match(/\.([a-z0-9]+)$/i) || [])[1];
        const type = /^image\/(png|jpeg|gif|webp)$/.test(f.type) ? f.type : TYPE_BY_EXT[String(ext || '').toLowerCase()] || f.type || '';
        if (/svg/i.test(type)) return state(ownState, t('filters.pick.own.svg'), true);
        if (!/^image\/(png|jpeg|gif|webp)$/.test(type)) return state(ownState, t('filters.pick.own.type'), true);
        if (f.size > 5 * 1024 * 1024) return state(ownState, t('filters.pick.own.big'), true);
        uploading = true;
        state(ownState, t('filters.pick.own.uploading'));
        const r = await Api.postRaw('/api/upload?name=' + encodeURIComponent(f.name || 'image'), f, type);
        uploading = false;
        file.value = '';
        if (!r || r.ok === false) return state(ownState, (r && r.error) || t('common.error.generic'), true);
        const image = cleanImage(r.image, 'upload');
        if (!image) return state(ownState, t('common.error.generic'), true);
        finish(image);
      }
      file.addEventListener('change', () => upload(file.files && file.files[0]));
      drop.addEventListener('dragover', e => { e.preventDefault(); drop.classList.add('over'); });
      drop.addEventListener('dragleave', () => drop.classList.remove('over'));
      drop.addEventListener('drop', e => { e.preventDefault(); drop.classList.remove('over'); upload(e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0]); });
      dlg.addEventListener('paste', e => {
        const f = e.clipboardData && Array.from(e.clipboardData.files || []).find(x => /^image\//.test(x.type));
        if (!f) return;
        e.preventDefault();
        if (tab !== 'own') select('own', false);
        upload(f);
      });

      const urlIn = h('input.input', { type: 'url', id: 'fxPickUrl', spellcheck: 'false', autocomplete: 'off', placeholder: 'https://…/image.png' });
      const urlBtn = h('button.btn', { type: 'button', i18n: 'filters.pick.own.use' });
      const probe = u => new Promise(res => {
        const img = new Image();
        const tm = setTimeout(() => { img.src = ''; res(false); }, 10000);
        img.onload = () => { clearTimeout(tm); res(img.naturalWidth > 0); };
        img.onerror = () => { clearTimeout(tm); res(false); };
        img.src = u;
      });
      const nameFromUrl = u => {
        try { return decodeURIComponent(new URL(u).pathname.split('/').filter(Boolean).pop() || '').replace(/\.[a-z0-9]{1,5}$/i, '').slice(0, 60) || 'image'; } catch (e) { return 'image'; }
      };
      async function useUrl() {
        const u = urlIn.value.trim();
        if (!u) { state(ownState, t('filters.pick.own.noUrl'), true); urlIn.focus(); return; }
        if (is7tvLink(u)) {
          state(ownState, t('filters.pick.stv.opening'));
          const r = await Api.get('/api/7tv/emote?q=' + encodeURIComponent(u));
          if (!r || r.ok === false) return state(ownState, (r && r.error) || t('common.error.generic'), true);
          const image = cleanImage(r.image, '7tv');
          if (image) finish(image);
          return;
        }
        if (/^http:\/\//i.test(u)) return state(ownState, t('filters.pick.own.http'), true);
        if (!/^https:\/\/[^\s"'<>\\`]+$/i.test(u) || u.length > 1000) return state(ownState, t('filters.pick.own.badUrl'), true);
        state(ownState, t('filters.pick.own.checking'));
        if (!(await probe(u))) return state(ownState, t('filters.pick.own.noImage'), true);
        finish({ url: u, name: nameFromUrl(u), source: 'url' });
      }
      urlBtn.addEventListener('click', useUrl);
      urlIn.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); useUrl(); } });
      panels.own = h('section.fx-pick-panel', { role: 'tabpanel', id: 'fxPanel-own', 'aria-labelledby': 'fxTab-own' }, [drop,
        h('div.field', [h('label', { for: 'fxPickUrl', i18n: 'filters.pick.own.url' }), h('div.st-inline-form', [urlIn, urlBtn])]),
        ownState]);

      function select(v, focus) {
        tab = v;
        tabBtns.forEach((b, i) => {
          const on = TABS[i][0] === v;
          b.setAttribute('aria-selected', String(on));
          b.tabIndex = on ? 0 : -1;
          panels[TABS[i][0]].hidden = !on;
        });
        try { localStorage.setItem(PICK_TAB_KEY, v); } catch (e) { /* ignore */ }
        if (v === 'emotes' && !emLoaded) emSearch();
        if (v === 'stv' && !stvQ.value.trim()) state(stvState, t('filters.pick.stv.start'));
        if (focus) (v === 'stv' ? stvQ : v === 'emotes' ? emQ : file).focus();
      }

      const body = h('div.dialog-body.fx-pick-body', [panels.stv, panels.emotes, panels.own]);
      const foot = h('div.dialog-foot');
      if (o.none) {
        const none = h('button.btn.ghost.fx-pick-none', { type: 'button', text: o.none });
        none.addEventListener('click', () => finish(null));
        foot.appendChild(none);
      }
      const cancel = h('button.btn', { type: 'button', i18n: 'common.cancel' });
      cancel.addEventListener('click', () => finish(undefined));
      foot.appendChild(cancel);
      dlg.append(head, tabs, body, foot);
      let downOnBackdrop = false;
      dlg.addEventListener('pointerdown', e => { downOnBackdrop = e.target === dlg; });
      dlg.addEventListener('click', e => { if (e.target === dlg && downOnBackdrop) finish(undefined); downOnBackdrop = false; });
      dlg.addEventListener('close', () => {
        dlg.remove();
        if (opener && opener.isConnected) opener.focus();
        else if (opener && opener.dataset && opener.dataset.fk) {
          const n = document.querySelector('[data-fk="' + CSS.escape(opener.dataset.fk) + '"]');
          if (n) n.focus();
        }
        resolve(result);
      });
      document.body.appendChild(dlg);
      dlg.showModal();
      select(tab, true);
    });
  }

  // ---------- chips with an "add" field ----------
  // o: { label, placeholder, empty, max, maxLen, clean(v) -> string|'', onAdd(v) -> error text|'' ,
  //      onRemove(v), removeLabel(v) }
  function chipEditor(o) {
    const id = nextId('fxchip');
    const list = h('ul.fx-chips', { 'aria-label': o.label });
    const input = h('input.input', { id, type: 'text', autocomplete: 'off', spellcheck: 'false', maxlength: String(o.maxLen || 60), placeholder: o.placeholder || '' });
    const add = h('button.btn', { type: 'button', i18n: 'common.add' });
    const err = h('p.hint.danger.fx-err', { role: 'alert' });
    function submit() {
      const parts = String(input.value).split(/[,;\n]+/).map(s => o.clean(s)).filter(Boolean);
      if (!parts.length) { input.focus(); return; }
      for (const v of parts) {
        const e = o.onAdd(v);
        if (e) { err.textContent = e; input.focus(); return; }
      }
      err.textContent = '';
      input.value = '';
      input.focus();
    }
    add.addEventListener('click', submit);
    input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); submit(); } });
    input.addEventListener('input', () => { err.textContent = ''; });
    function render(values) {
      keepFocus(list, () => {
        list.textContent = '';
        for (const v of values) {
          const x = h('button.fx-chip-x', { type: 'button', 'aria-label': o.removeLabel(v), title: t('common.remove'), dataset: { fk: 'x:' + v } }, icon('close', 14));
          x.addEventListener('click', () => o.onRemove(v));
          list.appendChild(h('li.fx-chip', [h('span', { text: v }), x]));
        }
      }, input);
      list.hidden = !values.length;
    }
    const el = h('div.fx-chip-editor', [h('div.st-inline-form', [input, add]), err, list]);
    return { el, input, render };
  }

  // ---------- the streamer's own names ----------
  // The engine sends them in `init.me` and the `me` event; until the shell hands them to sections
  // (ctx.me), they are derived from the channel lists as the engine does.
  let meCache = null;
  function setMe(list) { meCache = Array.isArray(list) ? list.filter(x => typeof x === 'string') : null; }
  function meNames(ctx) {
    if (ctx && Array.isArray(ctx.me)) return ctx.me;
    if (meCache) return meCache;
    const c = (ctx && ctx.config) || {};
    const out = [], seen = new Set();
    const add = s => { const x = String(s || '').trim().replace(/^@+/, ''); const k = x.toLowerCase(); if (x && !seen.has(k)) { seen.add(k); out.push(x); } };
    const last = s => String(s || '').trim().replace(/[?#].*$/, '').replace(/\/+$/, '').split('/').pop();
    for (const s of [].concat(c.youtube || [], c.youtubeVideos || [])) { const m = /@([\w.-]{3,30})/.exec(String(s)); if (m) add(m[1]); }
    for (const s of [].concat(c.kick || [], c.twitch || [])) add(last(s));
    return out;
  }

  // The standard names of the two chat commands, one per language (the engine answers to all of
  // them while a command has a standard name; see crates/rules/src/commands.rs). The page shows
  // the one of its own language.
  const CMD_NAMES = { add: ['!замена', '!replace', '!заміна'], remove: ['!убрать', '!remove', '!прибрати'] };
  const CMD_LANG = { ru: 0, en: 1, uk: 2 };
  const cmdStandard = (field, name) => CMD_NAMES[field].some(n => low(n) === low(name || ''));
  function cmdShown(field, name) {
    if (name && !cmdStandard(field, name)) return name;
    return CMD_NAMES[field][CMD_LANG[I18n.lang] || 0];
  }

  window.FilterKit = {
    engine, ensureCss, store, row, switchRow, choices, seg, thumb, imageButton, pickImage, chipEditor,
    newId, cleanText, cleanImage, low, setVal, keepFocus, when, clone, meNames, setMe,
    CMD_NAMES, cmdStandard, cmdShown,
  };

  // =====================================================================================
  // Section "Profanity"
  // =====================================================================================
  const EXTRA_MAX = 200;
  const SOFT = ['hui', 'pizd', 'eb', 'blya', 'slurs'];
  const TEST_KEY = 'streamchat.testText';
  let v = null; // the mounted view

  const groupsOf = () => (window.StreamFilters ? window.StreamFilters.CENSOR_GROUPS : []);
  function groupState(c, id) {
    const g = groupsOf().find(x => x.id === id) || { defaultOn: true };
    const st = (c.groups && c.groups[id]) || {};
    return { enabled: typeof st.enabled === 'boolean' ? st.enabled : g.defaultOn, image: st.image || null };
  }
  function presetOf(c) {
    const on = groupsOf().filter(g => groupState(c, g.id).enabled).map(g => g.id).sort().join();
    const want = {
      soft: SOFT.slice().sort().join(),
      normal: groupsOf().filter(g => g.defaultOn).map(g => g.id).sort().join(),
      strict: groupsOf().map(g => g.id).sort().join(),
    };
    return Object.keys(want).find(k => want[k] === on) || 'custom';
  }
  function setPreset(p) {
    const c = v.st.get();
    const groups = {};
    for (const g of groupsOf()) {
      const on = p === 'soft' ? SOFT.includes(g.id) : p === 'strict' ? true : g.defaultOn;
      groups[g.id] = { enabled: on, image: groupState(c, g.id).image };
    }
    v.st.set('groups', groups);
  }
  function setGroup(id, patch) {
    const c = v.st.get();
    const groups = FilterKit.clone(c.groups) || {};
    groups[id] = Object.assign(groupState(c, id), patch);
    v.st.set('groups', groups);
  }

  // Tiny pictures of the result for the three modes.
  function modeArt(mode) {
    const name = h('b', { text: t('filters.test.viewer') + ':' });
    let rest;
    if (mode === 'image') rest = [h('span', { text: ' ' + t('filters.censor.artText') + ' ' }), h('span.fx-art-pic', { 'aria-hidden': 'true' }, icon('smile', 14))];
    else if (mode === 'stars') rest = [h('span', { text: ' ' + t('filters.censor.artText') + ' ' }), h('span.fx-art-stars', { text: t('filters.censor.artStars') })];
    else rest = [h('span.fx-art-gone', { text: ' ' + t('filters.censor.artText') + ' …' })];
    return h('span.fx-art' + (mode === 'hide' ? '.gone' : ''), { 'aria-hidden': 'true' }, [name].concat(rest));
  }

  function buildMain() {
    const sw = FilterKit.switchRow({ id: 'fxCensorOn', title: t('filters.censor.on'), hint: t('filters.censor.onHint'),
      onChange: on => v.st.set('enabled', on) });
    v.on = sw.input;

    v.mode = FilterKit.choices({
      label: t('filters.censor.mode'),
      items: ['image', 'stars', 'hide'].map(m => ({ v: m, title: t('filters.censor.mode.' + m), hint: t('filters.censor.mode.' + m + 'Hint'), art: modeArt(m) })),
      value: 'image',
      onChange: m => v.st.set('mode', m),
    });

    v.imgBtn = FilterKit.imageButton({ empty: t('filters.censor.noImage'), aria: t('filters.censor.image'), fk: 'c-img',
      onPick: async () => {
        const img = await FilterKit.pickImage({ title: t('filters.censor.image'), none: t('filters.censor.noImageStars') });
        if (img !== undefined) v.st.set('image', img);
      } });
    v.imgHint = h('span.hint');
    v.imgRow = h('div.row.fx-top', [h('div.row-label', [h('span.title', { i18n: 'filters.censor.image' }), v.imgHint]), h('div.row-control', v.imgBtn)]);

    v.strict = FilterKit.seg({ small: true, labelledBy: 'fxStrictT', value: 'normal',
      items: ['soft', 'normal', 'strict'].map(k => ({ v: k, label: t('filters.censor.strict.' + k) })),
      onChange: setPreset });
    v.strictHint = h('span.hint');
    v.strictCustom = h('span.pill.small.accent', { i18n: 'filters.censor.strict.custom', hidden: true });
    const strictRow = h('div.row', [h('div.row-label', [h('span.title.fx-title-pill', [h('span#fxStrictT', { i18n: 'filters.censor.strict' }), v.strictCustom]), v.strictHint]),
      h('div.row-control', v.strict.el)]);

    v.groups = h('ul.fx-groups', { 'aria-labelledby': 'fxGroupsT' });
    v.groupsCount = h('span.pill.small');
    const groups = h('details.group.fx-more', [h('summary', [h('span#fxGroupsT', { i18n: 'filters.censor.groups' }), v.groupsCount]),
      h('div.group-body', [h('p.hint.fx-lead', { i18n: 'filters.censor.groupsHint' }), v.groups])]);

    const modeBox = h('div.fx-block', [h('div.fx-label', { i18n: 'filters.censor.mode' }), v.mode.el]);
    return h('div.card', [sw.el, modeBox, v.imgRow, strictRow, groups]);
  }

  function buildExtra() {
    v.extraImage = null;
    const input = h('input.input', { id: 'fxExtraWord', type: 'text', maxlength: '60', autocomplete: 'off', spellcheck: 'false',
      placeholder: t('filters.extra.ph') });
    v.extraInput = input;
    v.extraImgBtn = FilterKit.imageButton({ compact: true, empty: t('filters.kit.defaultPic'), aria: t('filters.extra.newImage'),
      onPick: async () => {
        const img = await FilterKit.pickImage({ title: t('filters.extra.newImage'), none: t('filters.kit.noneDefault') });
        if (img === undefined) return;
        v.extraImage = img;
        drawExtraBtn();
      } });
    const add = h('button.btn', { type: 'button', i18n: 'common.add' });
    v.extraErr = h('p.hint.danger.fx-err', { role: 'alert' });
    const submit = () => {
      const word = FilterKit.cleanText(input.value, 60);
      const c = v.st.get();
      const extra = c.extra || [];
      let err = '';
      if (!word || !/[\p{L}\p{N}]/u.test(word)) err = t('filters.extra.empty');
      else if (extra.some(x => FilterKit.low(x.word) === FilterKit.low(word))) err = t('filters.extra.dup', { word });
      else if (extra.length >= EXTRA_MAX) err = t('filters.extra.max', { n: EXTRA_MAX });
      v.extraErr.textContent = err;
      if (err) { input.focus(); return; }
      v.st.set('extra', extra.concat([{ id: FilterKit.newId('w_'), word, image: v.extraImage }]));
      input.value = '';
      v.extraImage = null;
      drawExtraBtn();
      input.focus();
    };
    add.addEventListener('click', submit);
    input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); submit(); } });
    input.addEventListener('input', () => { v.extraErr.textContent = ''; });
    v.extraList = h('ul.fx-chips.fx-words', { 'aria-labelledby': 'fxExtraT' });
    v.extraEmpty = h('p.hint.fx-empty-line', { i18n: 'filters.extra.none' });
    return h('div.card', [
      h('div.card-head', h('div', [h('h2#fxExtraT', { i18n: 'filters.extra.title' }), h('p.hint', { i18n: 'filters.extra.hint' })])),
      h('div.fx-add-row', [h('label.sr-only', { for: 'fxExtraWord', i18n: 'filters.extra.word' }), input, v.extraImgBtn, add]),
      v.extraErr, v.extraList, v.extraEmpty]);
  }
  function drawExtraBtn() {
    const c = v.st.get();
    v.extraImgBtn.redraw(v.extraImage, c.mode === 'image' ? c.image : null);
    v.extraImgBtn.hidden = c.mode !== 'image';
  }

  function buildWhitelist() {
    const ta = h('textarea.textarea.fx-ta', { id: 'fxWhite', rows: '2', maxlength: '2000', spellcheck: 'false',
      placeholder: t('filters.white.ph'), 'aria-describedby': 'fxWhiteH' });
    ta.addEventListener('input', () => v.st.set('whitelist', ta.value, 500));
    ta.addEventListener('blur', () => { v.st.flush(); });
    v.white = ta;
    return h('div.card', [
      h('div.card-head', h('div', [h('h2', h('label', { for: 'fxWhite', i18n: 'filters.white.title' })), h('p.hint#fxWhiteH', { i18n: 'filters.white.hint' })])),
      ta]);
  }

  function buildTest() {
    let text = t('filters.test.sample');
    try { const s = localStorage.getItem(TEST_KEY); if (s !== null) text = s; } catch (e) { /* ignore */ }
    const input = h('input.input', { id: 'fxTest', type: 'text', maxlength: '500', autocomplete: 'off', spellcheck: 'false', value: text,
      placeholder: t('filters.test.ph') });
    input.addEventListener('input', () => {
      try { localStorage.setItem(TEST_KEY, input.value); } catch (e) { /* ignore */ }
      renderTest();
    });
    v.test = input;
    v.testOut = h('div.fx-test-out', { 'aria-live': 'polite', 'aria-label': t('filters.test.result') });
    v.testNotes = h('ul.fx-notes');
    return h('div.card', [
      h('div.card-head', h('div', [h('h2', h('label', { for: 'fxTest', i18n: 'filters.test.title' })), h('p.hint', { i18n: 'filters.test.hint' })])),
      input, v.testOut, v.testNotes]);
  }

  // ---------- sync from state ----------
  const memo = {};
  const differs = (k, val) => { const s = JSON.stringify(val); if (memo[k] === s) return false; memo[k] = s; return true; };

  function sync() {
    if (!v) return;
    const c = v.st.get();
    v.on.checked = !!c.enabled;
    v.card.classList.toggle('fx-off', !c.enabled);
    v.mode.set(c.mode || 'image');
    const imageMode = (c.mode || 'image') === 'image';
    v.imgRow.hidden = !imageMode;
    v.imgBtn.redraw(c.image || null, null);
    v.imgHint.textContent = c.image ? t('filters.censor.imageHint') : t('filters.censor.imageNone');
    v.imgHint.classList.toggle('warn', !c.image);
    const p = presetOf(c);
    v.strict.set(p);
    v.strictCustom.hidden = p !== 'custom';
    v.strictHint.textContent = t('filters.censor.strict.' + p + 'Hint');
    const on = groupsOf().filter(g => groupState(c, g.id).enabled).length;
    v.groupsCount.textContent = t('filters.censor.groupsOn', { n: on, total: groupsOf().length });
    if (differs('groups', [c.groups, c.image, c.mode, I18n.lang])) renderGroups(c);
    if (differs('extra', [c.extra, c.image, c.mode])) renderExtra(c);
    drawExtraBtn();
    FilterKit.setVal(v.white, c.whitelist || '');
    renderTest();
  }

  function renderGroups(c) {
    const imageMode = c.mode === 'image';
    FilterKit.keepFocus(v.groups, () => {
      v.groups.textContent = '';
      for (const g of groupsOf()) {
        const st = groupState(c, g.id);
        const id = 'fxG-' + g.id;
        const input = h('input.switch', { type: 'checkbox', id, checked: st.enabled, 'aria-describedby': id + '-x', dataset: { fk: 'g-on:' + g.id } });
        input.addEventListener('change', () => setGroup(g.id, { enabled: input.checked }));
        const label = h('label.fx-group-text', { for: id }, [h('span.fx-group-title', { text: g.title }),
          h('span.hint.fx-group-ex#' + id + '-x', { text: g.examples.join(', ') })]);
        const li = h('li.fx-group' + (st.enabled ? '' : '.off'), [label]);
        if (imageMode) {
          li.appendChild(FilterKit.imageButton({ compact: true, image: st.image, fallback: c.image, fk: 'g-img:' + g.id,
            empty: t('filters.kit.defaultPic'), aria: t('filters.censor.groupImage', { name: g.title }),
            onPick: async () => {
              const img = await FilterKit.pickImage({ title: t('filters.censor.groupImage', { name: g.title }), none: t('filters.kit.noneDefault') });
              if (img !== undefined) setGroup(g.id, { image: img });
            } }));
        }
        li.appendChild(input);
        v.groups.appendChild(li);
      }
    });
  }

  function renderExtra(c) {
    const extra = c.extra || [];
    const imageMode = c.mode === 'image';
    FilterKit.keepFocus(v.extraList, () => {
      v.extraList.textContent = '';
      for (const w of extra) {
        const li = h('li.fx-chip');
        if (imageMode) {
          li.appendChild(FilterKit.imageButton({ compact: true, image: w.image, fallback: c.image, fk: 'x-img:' + w.id,
            empty: t('filters.kit.defaultPic'), aria: t('filters.extra.image', { word: w.word }),
            onPick: async () => {
              const img = await FilterKit.pickImage({ title: t('filters.extra.image', { word: w.word }), none: t('filters.kit.noneDefault') });
              if (img === undefined) return;
              v.st.set('extra', (v.st.get().extra || []).map(x => (x.id === w.id ? Object.assign({}, x, { image: img }) : x)));
            } }));
          li.classList.add('with-pic');
        }
        const x = h('button.fx-chip-x', { type: 'button', 'aria-label': t('filters.extra.remove', { word: w.word }), title: t('common.remove'), dataset: { fk: 'x-del:' + w.id } }, icon('close', 14));
        x.addEventListener('click', () => {
          const at = (v.st.get().extra || []).findIndex(e => e.id === w.id);
          v.st.set('extra', (v.st.get().extra || []).filter(e => e.id !== w.id));
          Api.toast(t('filters.extra.removed', { word: w.word }), { kind: 'info', action: { label: t('common.undo'), run: () => {
            if (!v) return;
            const now = v.st.get().extra || [];
            if (!now.some(e => e.id === w.id)) v.st.set('extra', now.slice(0, Math.max(0, at)).concat([w], now.slice(Math.max(0, at))));
          } } });
        });
        li.append(h('span', { text: w.word }), x);
        v.extraList.appendChild(li);
      }
    }, v.extraInput);
    v.extraList.hidden = !extra.length;
    v.extraEmpty.hidden = extra.length > 0;
  }

  // ---------- "Check a phrase", rendered by the real engine ----------
  let compiled = null, compiledOn = null, compiledKey = '';
  function renderTest() {
    const SF = window.StreamFilters;
    const out = v.testOut, notes = v.testNotes;
    out.textContent = '';
    notes.textContent = '';
    out.classList.remove('gone');
    if (!SF) { out.appendChild(h('span.hint', { i18n: 'filters.test.noEngine' })); return; }
    const f = Object.assign({}, v.ctx.filters || {}, { censor: v.st.get() });
    const key = JSON.stringify(f);
    if (key !== compiledKey) {
      compiledKey = key;
      compiled = SF.compile(f);
      compiledOn = f.censor.enabled ? compiled : SF.compile(Object.assign({}, f, { censor: Object.assign({}, f.censor, { enabled: true }) }));
    }
    const text = v.test.value;
    if (!text.trim()) { out.appendChild(h('span.hint', { i18n: 'filters.test.empty' })); return; }
    const parts = [{ t: 'text', v: text }];
    const res = SF.apply(parts, compiled);
    const body = h('span.fx-test-body');
    for (const p of res.parts) {
      if (p.t === 'emote') {
        const img = new Image();
        img.className = 'fx-emote';
        img.alt = p.orig || p.name || '';
        img.title = p.orig ? p.orig + ' → ' + (p.name || '') : p.name || '';
        img.onerror = () => img.replaceWith(document.createTextNode(p.name || p.orig || ''));
        img.src = Icons.pic(p.url);
        body.appendChild(img);
      } else if (p.censor) {
        body.appendChild(h('span.fx-censored', { text: p.v, title: p.orig || '' }));
      } else if (p.v) body.appendChild(document.createTextNode(p.v));
    }
    out.append(h('span.fx-test-name', { text: t('filters.test.viewer') }), h('span.fx-test-sep', { text: ': ' }), body);
    const note = (text2, kind) => notes.appendChild(h('li' + (kind ? '.' + kind : ''), [icon(kind === 'ok' ? 'check' : kind === 'warn' ? 'alert' : 'info', 16), h('span', { text: text2 })]));
    if (res.hide) { out.classList.add('gone'); note(t('filters.test.hidden'), 'warn'); }
    const on = SF.apply(parts, compiledOn);
    const caught = on.parts.filter(p => p.censor);
    const c = v.st.get();
    if (caught.length) {
      const list = caught.map(p => {
        const hit = SF.testCensor(p.orig, compiledOn)[0];
        const g = hit ? (hit.group === 'extra' ? t('filters.test.ownWord') : (groupsOf().find(x => x.id === hit.group) || {}).title || hit.group) : '';
        return '«' + p.orig + '»' + (g ? ' (' + g + ')' : '');
      }).join(', ');
      if (c.enabled) note(t('filters.test.caught', { list }), 'ok');
      else note(t('filters.test.caughtOff', { list }), 'warn');
    }
    const repl = res.parts.filter(p => p.rule);
    if (repl.length) note(t('filters.test.replaced', { list: repl.map(p => '«' + p.orig + '»').join(', ') }), 'ok');
    if (res.commandMatched) note(t('filters.test.command', { cmd: res.command }), 'ok');
    if (!caught.length && !repl.length && !res.hide) note(t('filters.test.clean'));
    const hl = v.ctx.filters && v.ctx.filters.highlight;
    if (hl && hl.enabled !== false && SF.highlighter) {
      let hit = false;
      try { hit = SF.highlighter(hl.words || [], meNames(v.ctx))(text); } catch (e) { hit = false; }
      if (hit) note(t(hl.overlay ? 'filters.test.mentionBoth' : 'filters.test.mention'), 'ok');
    }
  }

  Settings.register({
    id: 'filters',
    icon: 'filter',
    areas: ['filters'],
    descKey: 'filters.desc.filters',
    keywordsKey: 'filters.keywords.filters',
    mount(el, ctx) {
      FilterKit.ensureCss();
      for (const k of Object.keys(memo)) delete memo[k];
      compiledKey = '';
      v = { el, ctx };
      v.st = FilterKit.store(ctx, 'censor', () => sync());
      v.card = buildMain();
      el.append(v.card, buildExtra(), buildWhitelist(), buildTest());
      ctx.on('filters', sync);
      ctx.on('me', list => { setMe(list); renderTest(); });
      sync();
      FilterKit.engine().then(() => { if (v && v.ctx === ctx) { for (const k of Object.keys(memo)) delete memo[k]; sync(); } });
    },
    unmount() {
      if (v) v.st.flush();
      v = null;
    },
  });
})();
