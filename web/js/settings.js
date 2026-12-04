// Settings page shell. Contract: the design notes ("ui-design", kept outside this repository), "Settings sections".
//
// One event stream for the whole page (released while the page is hidden), live copies of the
// engine state handed to sections as `ctx`, navigation by #<section>, a sidebar at 720 px and
// wider and a compact section picker below that (the page also lives inside a 300-420 px dock),
// a quiet "Saved" tick, an offline banner that clears itself, and the first-run flow.
//
// Sections are js/settings/<id>.js files loaded in SECTIONS order; a missing file is skipped.
// A section file calls:
//   Settings.register({ id, order?, icon?, titleKey?, descKey?, keywordsKey?, areas?: [...],
//                       css?: false, mount(el, ctx), unmount?() })
//   - areas: extra dictionary areas (locale/<lang>/<area>.json) loaded before the first mount.
//   - css: css/settings-<id>.css is linked unless `css: false`.
// ctx (a fresh one per mount; its subscriptions end with the mount):
//   app, prefs, filters, config, accounts, styles, appInfo, statuses (array),
//   chatSources (array of {id, name, scenes, width, height, style, selected})  -- live getters
//   on(name, fn)       name: app | prefs | dock | filters | config | accounts | styles | status |
//                      sources | clients | modlog | me | online | offline | lang | init ; fn(value, raw)
//   setFilters(patch, ruleOps?) setPrefs(patch) setConfig(patch) setApp(patch) -> Promise<result>
//                      (they show the "Saved" tick on success and an error toast on failure)
//                      setConfig(patch, {quiet:true}) leaves showing an error to the caller
//   refresh()          re-read config, prefs and /api/app (e.g. after restoring a backup)
//   saved()            show the tick yourself (e.g. after a call the shell does not wrap)
//   dirty(bool)        the section holds unsaved input: navigation asks first
//   ask({title, text, buttons:[{label, value, kind:'primary'|'danger'|''}]}) -> Promise<value|null>
//   confirm({title, text, ok, danger}) -> Promise<bool>
//   go(id)  has(id)  h(tag, attrs?, children?)  icon(name, size?)  embedded  pid  online
(function () {
  'use strict';

  const SECTIONS = ['channels', 'accounts', 'stream', 'styles', 'filters', 'replacements', 'antispam',
    'commands', 'mentions', 'dockprefs', 'advanced', 'about'];
  const GROUPS = [
    { key: 'settings.group.connect', ids: ['channels', 'accounts'] },
    { key: 'settings.group.stream', ids: ['stream', 'styles'] },
    { key: 'settings.group.filters', ids: ['filters', 'replacements', 'antispam', 'commands', 'mentions'] },
    { key: 'settings.group.app', ids: ['dockprefs', 'advanced', 'about'] },
  ];
  const ALIAS = { dock: 'dockprefs' };
  const ICON = { channels: 'link', accounts: 'user', stream: 'screen', styles: 'palette', filters: 'filter',
    replacements: 'image', antispam: 'shield', commands: 'hash', mentions: 'at', dockprefs: 'message',
    advanced: 'sliders', about: 'info' };
  const WIDE = 720;

  const params = new URLSearchParams(location.search);
  const embedded = params.get('embedded') === '1';
  const PID = 'st' + Math.random().toString(36).slice(2, 10);
  const $ = id => document.getElementById(id);

  // ---------- DOM helper (text only through textContent / attributes) ----------
  const PROPS = { checked: 1, value: 1, disabled: 1, hidden: 1, selected: 1, indeterminate: 1, tabIndex: 1, open: 1 };
  function h(tag, attrs, children) {
    if (attrs != null && (typeof attrs !== 'object' || Array.isArray(attrs) || attrs instanceof Node)) {
      children = attrs;
      attrs = null;
    }
    const m = /^[a-z0-9-]+/i.exec(tag);
    const el = document.createElement(m ? m[0] : 'div');
    tag.replace(/([.#])([\w-]+)/g, (s, k, v) => { if (k === '.') el.classList.add(v); else el.id = v; return s; });
    if (attrs) {
      for (const k of Object.keys(attrs)) {
        const v = attrs[k];
        if (v == null || v === false) continue;
        if (k === 'text') el.textContent = String(v);
        else if (k === 'i18n') el.textContent = I18n.t(v);
        else if (k === 'on') { for (const ev of Object.keys(v)) el.addEventListener(ev, v[ev]); }
        else if (k === 'dataset') Object.assign(el.dataset, v);
        else if (k === 'class') el.className += (el.className ? ' ' : '') + v;
        else if (PROPS[k]) el[k] = v;
        else el.setAttribute(k, v === true ? '' : String(v));
      }
    }
    append(el, children);
    return el;
  }
  function append(el, c) {
    if (c == null || c === false) return;
    if (Array.isArray(c)) { for (const x of c) append(el, x); return; }
    el.appendChild(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  const icon = (name, size) => Icons.svg(name, { size: size || 18 });

  // ---------- state shared with sections ----------
  const state = {
    app: null, prefs: null, filters: null, config: null, accounts: null, styles: null, appInfo: null,
    statuses: new Map(), clients: null, me: [], build: '', chatSources: null,
    online: false, initSeen: false,
  };
  const bus = new Map();
  function emit(name, value, raw) {
    const set = bus.get(name);
    if (!set) return;
    for (const fn of Array.from(set)) {
      try { fn(value, raw); } catch (e) { console.error(e); }
    }
  }
  function listen(name, fn) {
    if (!bus.has(name)) bus.set(name, new Set());
    bus.get(name).add(fn);
    return () => { const s = bus.get(name); if (s) s.delete(fn); };
  }

  // ---------- registry ----------
  const defs = new Map();
  let current = null; // { id, def, el, ctx, dirty }

  function register(def) {
    if (!def || typeof def.id !== 'string' || typeof def.mount !== 'function') {
      console.warn('Settings.register: id and mount are required', def);
      return;
    }
    defs.set(def.id, def);
  }

  function titleOf(id) {
    const def = defs.get(id);
    if (def && def.titleKey && I18n.has(def.titleKey)) return I18n.t(def.titleKey);
    return I18n.t('settings.nav.' + id);
  }
  function descOf(id) {
    const def = defs.get(id);
    if (def && def.descKey && I18n.has(def.descKey)) return I18n.t(def.descKey);
    const k = 'settings.desc.' + id;
    return I18n.has(k) ? I18n.t(k) : '';
  }
  function iconOf(id) {
    const def = defs.get(id);
    const name = def && def.icon && Icons.has(def.icon) ? def.icon : ICON[id] || 'gear';
    return name;
  }
  function available() {
    return SECTIONS.filter(id => defs.has(id));
  }

  // ---------- saving, with the quiet tick ----------
  let savedTimer = 0;
  function showSaved() {
    const el = $('saved');
    el.textContent = '';
    el.appendChild(icon('check', 16));
    el.appendChild(document.createTextNode(I18n.t('common.saved')));
    el.classList.add('show');
    clearTimeout(savedTimer);
    savedTimer = setTimeout(() => el.classList.remove('show'), 1800);
  }

  function reportFailure(r) {
    Api.toast(r && r.error ? r.error : I18n.t('common.error.save'), { kind: 'error' });
  }

  async function setFilters(patch, ruleOps) {
    const body = { filters: patch || {}, origin: PID };
    if (ruleOps && ruleOps.length) body.ruleOps = ruleOps;
    const r = await Api.post('/api/filters', body);
    if (r && r.ok !== false && r.filters) {
      state.filters = r.filters;
      emit('filters', state.filters, { origin: PID });
      showSaved();
    } else reportFailure(r);
    return r;
  }

  async function setPrefs(patch) {
    const r = await Api.post('/api/prefs', Object.assign({}, patch, { origin: PID }));
    if (r && r.ok !== false && r.prefs) {
      state.prefs = r.prefs;
      emit('prefs', state.prefs, { origin: PID });
      if (patch && patch.dock) emit('dock', state.prefs.dock, { origin: PID });
      showSaved();
    } else reportFailure(r);
    return r;
  }

  // Sends only what changed: the engine keeps every list that is not in the request, so a stale
  // copy of the channels in this page can never overwrite newer ones.
  async function setConfig(patch, opts) {
    const r = await Api.post('/api/config', Object.assign({}, patch));
    if (r && r.ok !== false && r.config) {
      state.config = r.config;
      emit('config', state.config, r);
      showSaved();
    } else if (!(opts && opts.quiet && r && r.error && !r.offline)) reportFailure(r);
    return r;
  }

  async function setApp(patch) {
    const r = await Api.post('/api/app', patch || {});
    if (r && r.ok !== false) {
      if (state.appInfo && patch && patch.lang) state.appInfo.langSetting = patch.lang;
      showSaved();
    } else reportFailure(r);
    return r;
  }

  // ---------- dialogs ----------
  function ask(opts) {
    const o = opts || {};
    return new Promise(resolve => {
      const dlg = h('dialog.dialog', { 'aria-labelledby': 'dlgTitle' });
      const close = h('button.btn.icon.ghost.small', { type: 'button', 'aria-label': I18n.t('common.closeDialog') }, icon('close', 18));
      const head = h('div.dialog-head', [h('h2#dlgTitle', { text: o.title || I18n.t('common.confirm.title') }), close]);
      const body = h('div.dialog-body', o.text ? h('p', { text: o.text }) : null);
      if (o.body) append(body, o.body);
      const foot = h('div.dialog-foot');
      let result = null;
      let focusBtn = null;
      for (const b of o.buttons || []) {
        const btn = h('button.btn', { type: 'button', text: b.label });
        if (b.kind === 'primary') btn.classList.add('primary');
        if (b.kind === 'danger') btn.classList.add('primary', 'danger');
        if (b.kind === 'ghost') btn.classList.add('ghost');
        btn.addEventListener('click', () => { result = b.value; dlg.close(); });
        foot.appendChild(btn);
        if (b.focus) focusBtn = btn;
      }
      close.addEventListener('click', () => dlg.close());
      dlg.append(head, body, foot);
      dlg.addEventListener('close', () => { dlg.remove(); resolve(result); });
      document.body.appendChild(dlg);
      dlg.showModal();
      (focusBtn || foot.lastElementChild || close).focus();
    });
  }
  function confirm(o) {
    return ask({
      title: o.title, text: o.text, body: o.body,
      buttons: [
        { label: o.cancel || I18n.t('common.cancel'), value: false, kind: 'ghost', focus: !!o.danger },
        { label: o.ok || I18n.t('common.apply'), value: true, kind: o.danger ? 'danger' : 'primary', focus: !o.danger },
      ],
    }).then(v => v === true);
  }

  // ---------- ctx ----------
  function makeCtx(id) {
    const offs = [];
    const ctx = {
      get app() { return state.app; },
      get prefs() { return state.prefs; },
      get filters() { return state.filters; },
      get config() { return state.config; },
      get accounts() { return state.accounts; },
      get styles() { return state.styles; },
      get appInfo() { return state.appInfo; },
      get statuses() { return Array.from(state.statuses.values()); },
      get chatSources() { return state.chatSources; },
      get online() { return state.online; },
      embedded,
      pid: PID,
      on(name, fn) { const off = listen(name, fn); offs.push(off); return off; },
      setFilters, setPrefs, setConfig, setApp,
      refresh: fetchState,
      saved: showSaved,
      dirty(flag) { if (current && current.id === id) current.dirty = !!flag; },
      ask, confirm,
      go,
      has: sid => defs.has(sid),
      h, icon,
      toast: Api.toast,
    };
    ctx._dispose = () => { offs.forEach(f => f()); offs.length = 0; };
    return ctx;
  }

  // ---------- navigation ----------
  function wanted() {
    const raw = decodeURIComponent((location.hash || '').replace(/^#/, '')).trim();
    const id = ALIAS[raw] || raw;
    const list = available();
    return list.includes(id) ? id : list[0];
  }

  function go(id) {
    const target = ALIAS[id] || id;
    if (('#' + target) === location.hash) route();
    else location.hash = target;
  }

  let routing = false;
  async function route() {
    if (routing || !ready()) return;
    const id = wanted();
    if (!id) return;
    if (current && current.id === id) return;
    if (current && current.dirty) {
      routing = true;
      const ok = await leaveDirty();
      routing = false;
      if (!ok) {
        history.replaceState(null, '', '#' + current.id);
        renderNav();
        return;
      }
    }
    mount(id);
  }

  // Asks what to do with unsaved input. Resolves true when it is fine to leave.
  async function leaveDirty() {
    const def = current && current.def;
    const v = await ask({
      title: I18n.t('settings.unsaved.title'),
      text: I18n.t('settings.unsaved.text'),
      buttons: [
        { label: I18n.t('settings.unsaved.discard'), value: 'discard', kind: 'ghost' },
        { label: I18n.t('common.cancel'), value: null, kind: '' },
        { label: I18n.t('common.save'), value: 'save', kind: 'primary', focus: true },
      ],
    });
    if (v === 'discard') {
      current.dirty = false;
      try { if (def && def.discard) def.discard(); } catch (e) { console.error(e); }
      return true;
    }
    if (v === 'save' && def && typeof def.save === 'function') {
      const ok = await def.save();
      if (ok) current.dirty = false;
      return !!ok;
    }
    return false;
  }

  function unmountCurrent() {
    if (!current) return;
    try { if (current.def.unmount) current.def.unmount(); } catch (e) { console.error(e); }
    current.ctx._dispose();
    current = null;
  }

  function mount(id) {
    unmountCurrent();
    const def = defs.get(id);
    const content = $('content');
    content.textContent = '';
    const head = h('div.st-head', [h('h1.st-h1', { text: titleOf(id) })]);
    const desc = descOf(id);
    if (desc) head.appendChild(h('p.st-desc', { text: desc }));
    else head.classList.add('nodesc');
    const el = h('section.st-section', { dataset: { section: id } });
    content.append(head, el);
    const ctx = makeCtx(id);
    current = { id, def, el, ctx, dirty: false };
    try {
      def.mount(el, ctx);
    } catch (e) {
      console.error(e);
      el.textContent = '';
      el.appendChild(h('div.empty', [icon('alert', 24), h('p', { i18n: 'settings.sectionFailed' }),
        h('button.btn', { type: 'button', i18n: 'common.retry', on: { click: () => mount(id) } })]));
    }
    $('title').textContent = titleOf(id);
    document.title = titleOf(id) + ' · ' + I18n.t('common.app.name');
    renderNav();
    renderPicker();
    if (content.scrollTop) content.scrollTop = 0;
    window.scrollTo(0, 0);
  }

  function remount() {
    if (!current) return;
    const id = current.id;
    unmountCurrent();
    mount(id);
  }

  // ---------- sidebar, picker, search ----------
  let query = '';
  function matches(id) {
    if (!query) return true;
    const def = defs.get(id);
    let hay = titleOf(id) + ' ' + descOf(id);
    const kk = (def && def.keywordsKey) || 'settings.keywords.' + id;
    if (I18n.has(kk)) hay += ' ' + I18n.t(kk);
    return hay.toLowerCase().includes(query);
  }

  function renderNav() {
    const nav = $('nav');
    nav.textContent = '';
    let shown = 0;
    for (const g of GROUPS) {
      const ids = g.ids.filter(id => defs.has(id) && matches(id));
      if (!ids.length) continue;
      const list = h('div.st-nav-group', { role: 'group', 'aria-label': I18n.t(g.key) },
        [h('div.st-nav-label', { text: I18n.t(g.key), 'aria-hidden': 'true' })]);
      for (const id of ids) {
        const a = h('a.st-nav-item', { href: '#' + id }, [icon(iconOf(id), 18), h('span', { text: titleOf(id) })]);
        if ((current ? current.id : wanted()) === id) a.setAttribute('aria-current', 'page');
        list.appendChild(a);
        shown++;
      }
      nav.appendChild(list);
    }
    if (!shown) nav.appendChild(h('p.st-nav-empty.hint', { i18n: 'common.empty.noResults' }));
  }

  function renderPicker() {
    const p = $('picker');
    p.textContent = '';
    const id = current ? current.id : wanted();
    p.hidden = !id;
    if (!id) return;
    p.append(icon(iconOf(id), 18), h('span.st-picker-text', { text: titleOf(id) }), icon('chevron-down', 16));
    p.setAttribute('aria-label', I18n.t('settings.picker', { section: titleOf(id) }));
  }

  function openPicker() {
    const items = [];
    for (const g of GROUPS) {
      const ids = g.ids.filter(id => defs.has(id));
      if (!ids.length) continue;
      items.push({ heading: I18n.t(g.key) });
      for (const id of ids) {
        items.push({ label: titleOf(id), icon: iconOf(id), run: () => go(id) });
      }
    }
    const m = Api.menu($('picker'), items, { align: 'start', label: I18n.t('settings.sections'), focus: false });
    // Mark and focus the open section.
    const cur = current ? titleOf(current.id) : '';
    let focusEl = null;
    for (const b of m.el.querySelectorAll('.menu-item')) {
      if (b.textContent === cur) { b.classList.add('st-current'); b.setAttribute('aria-current', 'page'); focusEl = b; }
    }
    const f = focusEl || m.el.querySelector('.menu-item');
    if (f) f.focus();
  }

  function wireChrome() {
    $('searchIcon').replaceWith(icon('search', 16));
    $('search').addEventListener('input', e => {
      query = e.target.value.trim().toLowerCase();
      renderNav();
    });
    $('search').addEventListener('keydown', e => {
      if (e.key === 'Escape' && e.target.value) { e.preventDefault(); e.target.value = ''; query = ''; renderNav(); }
      if (e.key === 'Enter') {
        const first = $('nav').querySelector('.st-nav-item');
        if (first) { e.preventDefault(); location.hash = first.getAttribute('href'); }
      }
    });
    $('picker').addEventListener('click', openPicker);
    if (embedded) {
      const back = $('back');
      back.hidden = false;
      document.body.classList.add('st-embedded');
      back.addEventListener('click', closeEmbedded);
    }
    window.addEventListener('hashchange', route);
    window.addEventListener('beforeunload', e => {
      if (current && current.dirty) { e.preventDefault(); e.returnValue = ''; }
    });
  }

  function renderChrome() {
    const back = $('back');
    back.textContent = '';
    back.append(icon('chevron-left', 18), h('span', { i18n: 'settings.backToChat' }));
    $('side').setAttribute('aria-label', I18n.t('settings.sections'));
    const v = state.app && state.app.version;
    $('ver').textContent = v ? 'v' + v : '';
    I18n.apply(document.body);
  }

  async function closeEmbedded() {
    if (current && current.dirty && !(await leaveDirty())) return;
    try { window.parent.postMessage({ type: 'close-settings' }, location.origin); } catch (e) { /* not framed */ }
  }

  // ---------- theme ----------
  function applyTheme() {
    const host = state.app && state.app.host;
    let light;
    if (host && host.kind === 'obs' && typeof host.dark === 'boolean') light = !host.dark;
    else if (!host && /OBS\//.test(navigator.userAgent)) light = false; // inside OBS: dark until told
    else light = !!(window.matchMedia && matchMedia('(prefers-color-scheme: light)').matches);
    if (light) document.documentElement.setAttribute('data-theme', 'light');
    else document.documentElement.removeAttribute('data-theme');
  }

  // ---------- offline banner ----------
  let bannerTimer = 0;
  function setOnline(on) {
    state.online = on;
    clearTimeout(bannerTimer);
    if (on) {
      hideBanner('offline');
      emit('online', true);
    } else {
      // A short reconnect (e.g. OBS busy for a second) does not deserve a banner.
      if (!state.initSeen) {
        document.body.classList.remove('st-booting');
        showBanner('offline');
      } else bannerTimer = setTimeout(() => showBanner('offline'), 1500);
      emit('offline', false);
    }
  }

  let bannerKind = '';
  function showBanner(kind) {
    const b = $('banner');
    b.textContent = '';
    bannerKind = kind;
    if (kind === 'offline') {
      b.append(h('div.notice.warn', { role: 'alert' }, [icon('alert', 18), h('div.grow', [
        h('span.title', { i18n: 'common.offline' }),
        h('span.hint', { i18n: 'settings.offlineHint' })])]));
    } else if (kind === 'update') {
      b.append(h('div.notice.info', [icon('info', 18), h('div.grow', h('span', { i18n: 'common.newVersion' })),
        h('button.btn.small', { type: 'button', i18n: 'common.reload', on: { click: () => location.reload() } })]));
    }
    b.hidden = false;
    if (!ready()) renderWaiting();
  }
  function hideBanner(kind) {
    if (bannerKind !== kind) return;
    bannerKind = '';
    $('banner').hidden = true;
    $('banner').textContent = '';
  }

  // ---------- loading ----------
  function loadScript(src) {
    return new Promise(resolve => {
      const s = document.createElement('script');
      s.src = src;
      s.async = false; // keep SECTIONS order of execution
      s.onload = () => resolve(true);
      s.onerror = () => { s.remove(); resolve(false); };
      document.body.appendChild(s);
    });
  }
  function loadCss(href) {
    const l = document.createElement('link');
    l.rel = 'stylesheet';
    l.href = href;
    l.onerror = () => l.remove();
    document.head.appendChild(l);
  }

  async function loadSections() {
    await Promise.all(SECTIONS.map(id => loadScript('/js/settings/' + id + '.js')));
    const areas = new Set();
    for (const id of SECTIONS) {
      const def = defs.get(id);
      if (!def) continue;
      (def.areas || []).forEach(a => areas.add(a));
      if (def.css !== false && !['channels', 'accounts', 'stream', 'dockprefs', 'advanced', 'about'].includes(id)) {
        loadCss('/css/settings-' + id + '.css');
      }
    }
    if (areas.size) await I18n.load(Array.from(areas));
  }

  async function fetchState() {
    const [cfg, prefs, info] = await Promise.all([Api.get('/api/config'), Api.get('/api/prefs'), Api.get('/api/app')]);
    if (cfg && !cfg.offline && cfg.ok !== false) { state.config = cfg; emit('config', cfg); }
    if (prefs && !prefs.offline && prefs.ok !== false) { state.prefs = prefs; emit('prefs', prefs); }
    if (info && !info.offline && info.ok !== false) { state.appInfo = info; emit('appInfo', info); }
  }

  const ready = () => !!(state.initSeen && state.config && state.prefs);

  function renderWaiting() {
    if (current) return;
    const content = $('content');
    content.textContent = '';
    const msg = state.online || !bannerKind ? 'common.loading' : 'settings.waiting';
    content.appendChild(h('div.st-wait', [
      h('span.skeleton.short'), h('span.skeleton.block'), h('span.skeleton.block'),
      h('p.hint', { i18n: msg }),
    ]));
  }

  // ---------- events ----------
  function onInit(d) {
    const first = !state.initSeen;
    state.app = d.app || state.app || {};
    state.accounts = d.accounts || state.accounts;
    state.filters = d.filters || state.filters;
    state.clients = d.counts || state.clients;
    state.me = d.me || state.me;
    if (d.styles) state.styles = d.styles;
    if (Array.isArray(d.chatSources)) state.chatSources = d.chatSources;
    if (d.dock && state.prefs) state.prefs.dock = d.dock;
    state.statuses = new Map((d.statuses || []).map(s => [s.key, s]));
    state.initSeen = true;
    applyTheme();
    checkBuild(d.build);
    if (!first && state.app.lang && state.app.lang !== I18n.lang) I18n.setLang(state.app.lang);
    if (first) {
      start();
    } else {
      // Reconnected: refresh what the stream does not carry, then tell the open section.
      fetchState().then(() => {
        emit('init', d);
        for (const n of ['app', 'accounts', 'filters', 'styles', 'clients']) emit(n, state[n === 'clients' ? 'clients' : n]);
        if (state.chatSources) emit('sources', state.chatSources);
        emit('status', Array.from(state.statuses.values()));
        if (!current) start();
      });
    }
  }

  function checkBuild(build) {
    const meta = document.querySelector('meta[name="build"]');
    const mine = meta && meta.getAttribute('content');
    if (build && mine && build !== mine) showBanner('update');
  }

  const handlers = {
    init: onInit,
    app(d) {
      state.app = Object.assign({}, state.app, d);
      if (d.host) applyTheme();
      if (d.lang && d.lang !== I18n.lang) I18n.setLang(d.lang);
      if (d.firstRun === false) closeFirstRun();
      emit('app', state.app, d);
    },
    accounts(d) { state.accounts = d; emit('accounts', d); },
    filters(d) {
      if (!d || !d.filters) return;
      state.filters = d.filters;
      if (d.origin !== PID) emit('filters', d.filters, d);
    },
    sources(d) {
      if (!d || !Array.isArray(d.sources)) return;
      state.chatSources = d.sources;
      emit('sources', d.sources, d);
    },
    // The chat window on top of the screen was shown, closed or switched to arranging.
    desk(d) { if (d && typeof d === 'object') emit('desk', d); },
    styles(d) { state.styles = { styles: d.styles, defaultStyle: d.defaultStyle }; emit('styles', state.styles, d); },
    dock(d) {
      if (!state.prefs) return;
      state.prefs.dock = d.dock || {};
      if (d.origin !== PID) { emit('dock', state.prefs.dock, d); emit('prefs', state.prefs, d); }
    },
    settings(d) {
      const s = d && d.settings;
      if (!s || !state.prefs) return;
      let changed = false;
      if (typeof s.bots === 'string' && s.bots !== state.prefs.hiddenUsers) { state.prefs.hiddenUsers = s.bots; changed = true; }
      if (typeof s.featuredSec === 'number' && s.featuredSec !== state.prefs.featuredSec) { state.prefs.featuredSec = s.featuredSec; changed = true; }
      if (typeof s.featuredOn === 'boolean' && s.featuredOn !== state.prefs.featuredOn) { state.prefs.featuredOn = s.featuredOn; changed = true; }
      // The chat settings (Chat on stream) arrive inside every look.
      const chat = state.prefs.chat;
      if (chat && typeof chat === 'object') {
        for (const k of Object.keys(chat)) {
          if (s[k] !== undefined && s[k] !== chat[k]) { chat[k] = s[k]; changed = true; }
        }
      }
      if (changed) emit('prefs', state.prefs, d);
    },
    status(d) { state.statuses.set(d.key, d); emit('status', Array.from(state.statuses.values()), d); },
    'status-drop'(d) { state.statuses.delete(d.key); emit('status', Array.from(state.statuses.values()), d); },
    clients(d) { state.clients = d; emit('clients', d); },
    me(d) { state.me = d.me || []; emit('me', state.me); },
    modlog(d) { emit('modlog', d); },
    nav(d) {
      const to = String((d && d.to) || '');
      const m = /^settings#([\w-]+)$/.exec(to);
      if (m) go(m[1]);
    },
    $open() { setOnline(true); },
    $close() { setOnline(false); },
  };

  // ---------- start ----------
  let started = false;
  async function start() {
    if (!ready()) {
      // init arrived before /api/config answered (or the engine went away): wait a bit.
      await fetchState();
      if (!ready()) { renderWaiting(); return; }
    }
    if (started) { route(); return; }
    started = true;
    renderChrome();
    renderNav();
    document.body.classList.remove('st-booting');
    if (state.app && state.app.firstRun && !embeddedSkipFirstRun()) openFirstRun();
    route();
  }
  // The dock shows the first run itself when it embeds the page with firstrun=0.
  const embeddedSkipFirstRun = () => params.get('firstrun') === '0';

  async function boot() {
    applyTheme();
    try { await I18n.load(['common', 'settings']); } catch (e) { console.error(e); }
    wireChrome();
    renderChrome();
    renderWaiting();
    await loadSections();
    renderNav();
    renderPicker();
    await fetchState();
    Api.events({ kind: 'panel', history: 0, releaseWhenHidden: true }, handlers);
    // Without the engine the page still shows itself, with the banner.
    setTimeout(() => {
      document.body.classList.remove('st-booting');
      if (!state.online && !bannerKind) showBanner('offline');
    }, 2500);
    I18n.onchange(() => {
      renderChrome();
      renderNav();
      renderPicker();
      if (bannerKind) showBanner(bannerKind);
      if (current) {
        $('title').textContent = titleOf(current.id);
        // Keep typed input: the channels section keeps its draft across remounts.
        remount();
      }
      if (frState) renderFirstRun();
      emit('lang', I18n.lang);
    });
  }

  // =====================================================================================
  // First run: three steps before anything else. Skip or Done ends it for good.
  // =====================================================================================
  let frState = null; // { step, inputs: {youtube, twitch, kick}, saving }

  // Ready sizes of a chat source, in pixels of a 1920×1080 scene (the engine scales them to the scene in use).
  const CHAT_SIZES = [
    { v: 'small', w: 350, h: 500, key: 'settings.stream.size.small' },
    { v: 'standard', w: 450, h: 700, key: 'settings.stream.size.standard' },
    { v: 'tall', w: 500, h: 950, key: 'settings.stream.size.tall' },
    { v: 'wide', w: 800, h: 300, key: 'settings.stream.size.wide' },
  ];
  const frSize = () => CHAT_SIZES.find(x => x.v === frState.size) || CHAT_SIZES[1];

  // Size tiles of step 2. Before the chat is added they choose its size; with one chat in OBS
  // they resize it, so the person sees the difference on the scene at once.
  function frSizes(n) {
    const box = h('div.st-layouts.st-fr-sizes', { role: 'radiogroup', 'aria-labelledby': 'frSizeT' });
    for (const it of CHAT_SIZES) {
      const input = h('input', { type: 'radio', name: 'frSize', value: it.v, checked: (!n || frState.added) && it.v === frState.size });
      input.addEventListener('change', () => { frState.size = it.v; if (n) frResize(it); });
      const scale = 34 / Math.max(it.w, it.h);
      const shape = h('span.st-size-shape', { 'aria-hidden': 'true' });
      shape.style.width = Math.round(it.w * scale) + 'px';
      shape.style.height = Math.round(it.h * scale) + 'px';
      box.appendChild(h('label.st-layout', [input, h('span.st-layout-tile', [
        h('span.st-size-frame', shape),
        h('span.st-layout-name', { i18n: it.key }),
        h('span.st-size-px', { text: it.w + '×' + it.h }),
      ])]));
    }
    return h('div.st-fr-size', [h('p.st-layout-title#frSizeT', { i18n: 'settings.stream.size.title' }), box]);
  }

  async function frResize(it) {
    const list = await Api.get('/api/chat-sources');
    const all = list && Array.isArray(list.sources) ? list.sources : [];
    if (all.length !== 1) return;
    const r = await Api.post('/api/chat-sources', { id: all[0].id, width: it.w, height: it.h });
    if (r && r.ok !== false) Api.toast(I18n.t('settings.stream.chats.sized', { name: all[0].name, w: it.w, h: it.h }), { kind: 'ok' });
    else Api.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
  }

  function openFirstRun() {
    frState = { step: 0, draft: null, saving: false, added: false, size: 'standard' };
    const cfg = state.config || {};
    frState.draft = {
      youtube: (cfg.youtube || []).join(', '),
      twitch: (cfg.twitch || []).join(', '),
      kick: (cfg.kick || []).join(', '),
    };
    $('firstrun').hidden = false;
    $('app').setAttribute('aria-hidden', 'true');
    $('app').inert = true;
    renderFirstRun();
    frOffs.push(listen('status', () => { if (frState && frState.step === 0) renderFrStatuses(); }));
    frOffs.push(listen('app', () => { if (frState && frState.step === 1) renderFirstRun(); }));
    frOffs.push(listen('filters', () => { if (frState && frState.step === 2) syncFrToggles(); }));
  }
  const frOffs = [];

  function closeFirstRun() {
    if (!frState) return;
    frState = null;
    frOffs.forEach(f => f());
    frOffs.length = 0;
    const fr = $('firstrun');
    fr.hidden = true;
    fr.textContent = '';
    $('app').removeAttribute('aria-hidden');
    $('app').inert = false;
    if (current) remount();
    const c = $('content');
    if (c) c.focus({ preventScroll: true });
  }

  async function finishFirstRun() {
    const r = await Api.post('/api/app', { firstRunDone: true });
    if (r && r.ok === false) { Api.toast(r.error || I18n.t('common.error.save'), { kind: 'error' }); return; }
    if (state.app) state.app.firstRun = false;
    closeFirstRun();
  }

  const splitList = s => String(s || '').split(/[\s,]+/).map(x => x.trim()).filter(Boolean);

  function frDraftFromInputs() {
    const fr = $('firstrun');
    for (const p of ['youtube', 'twitch', 'kick']) {
      const inp = fr.querySelector('input[name="' + p + '"]');
      if (inp) frState.draft[p] = inp.value;
    }
  }

  function frChanged() {
    const cfg = state.config || {};
    return ['youtube', 'twitch', 'kick'].some(p => splitList(frState.draft[p]).join('\n') !== (cfg[p] || []).join('\n'));
  }

  async function frNext() {
    if (!frState || frState.saving) return;
    if (frState.step === 0) {
      frDraftFromInputs();
      if (frChanged()) {
        frState.saving = true;
        renderFirstRun();
        const r = await setConfig({
          youtube: splitList(frState.draft.youtube), twitch: splitList(frState.draft.twitch), kick: splitList(frState.draft.kick),
        });
        if (!frState) return;
        frState.saving = false;
        if (!r || r.ok === false) { renderFirstRun(); return; }
        // "Save and next" does both: one press, no second one on the same step.
      }
    }
    if (frState.step < 2) { frState.step++; renderFirstRun(); }
    else finishFirstRun();
  }

  function frBack() {
    if (!frState || frState.step === 0) return;
    frState.step--;
    renderFirstRun();
  }

  function renderFrStatuses() {
    const box = document.getElementById('frStatuses');
    if (!box) return;
    box.textContent = '';
    const list = Array.from(state.statuses.values()).filter(s => s.platform !== 'app');
    for (const s of list) {
      const st = s.state === 'ok' ? 'ok' : s.state === 'error' ? 'danger' : 'warn';
      box.appendChild(h('li.st-status', [
        h('span.st-dot.' + st, { 'aria-hidden': 'true' }),
        Icons.platform(s.platform, { size: 16 }),
        h('span.st-status-name.ellipsis', { text: s.channel || Icons.platformName(s.platform) }),
        h('span.st-status-text', { text: s.text || '' }),
      ]));
    }
    box.hidden = !list.length;
  }

  function syncFrToggles() {
    const f = state.filters || {};
    const a = document.getElementById('frCensor');
    const b = document.getElementById('frCombo');
    if (a) a.checked = !!(f.censor && f.censor.enabled);
    if (b) b.checked = !!(f.antispam && f.antispam.combo && f.antispam.combo !== 'off');
  }

  function renderFirstRun() {
    const fr = $('firstrun');
    if (!frState) return;
    if (frState.step === 0 && fr.querySelector('input[name="youtube"]')) frDraftFromInputs();
    fr.textContent = '';
    const step = frState.step;
    const dots = h('ol.st-fr-dots', { 'aria-hidden': 'true' },
      [0, 1, 2].map(i => h('li', { class: i < step ? 'done' : i === step ? 'on' : '' })));
    const counter = h('span.st-fr-step', { text: I18n.t('settings.firstRun.step', { n: step + 1, total: 3 }) });
    const skip = h('button.btn.ghost.small', { type: 'button', i18n: 'settings.firstRun.skip', on: { click: finishFirstRun } });
    const top = h('div.st-fr-top', [h('div.st-fr-progress', [dots, counter]), skip]);
    const body = h('div.st-fr-body');
    const app = state.app || {};
    const host = app.host || {};

    if (step === 0) {
      body.append(h('h1#frTitle', { i18n: 'settings.firstRun.s1.title' }), h('p.st-fr-lead', { i18n: 'settings.firstRun.s1.text' }));
      const fields = h('div.st-fr-fields');
      const ph = { youtube: 'settings.channels.ph.youtube', twitch: 'settings.channels.ph.twitch', kick: 'settings.channels.ph.kick' };
      for (const p of ['youtube', 'twitch', 'kick']) {
        const id = 'fr-' + p;
        const input = h('input.input', { id, name: p, type: 'text', autocomplete: 'off', spellcheck: 'false',
          placeholder: I18n.t(ph[p]), value: frState.draft[p] || '',
          on: { keydown: e => { if (e.key === 'Enter') { e.preventDefault(); frNext(); } } } });
        fields.appendChild(h('div.field', [
          h('label.st-plat-label', { for: id }, [Icons.platform(p, { size: 16, label: false }), h('span', { text: Icons.platformName(p) })]),
          input]));
      }
      body.appendChild(fields);
      body.appendChild(h('p.hint', { i18n: 'settings.channels.ytAuto' }));
      body.appendChild(h('ul#frStatuses.st-status-list', { hidden: true }));
    } else if (step === 1) {
      body.append(h('h1#frTitle', { i18n: 'settings.firstRun.s2.title' }), h('p.st-fr-lead', { i18n: 'settings.firstRun.s2.text' }));
      const n = Number(app.sources) || 0;
      if (host.can_add_source) {
        if (n <= 1) body.appendChild(frSizes(n));
        // One primary button: "Add" while there is no chat source yet, "Next" afterwards.
        const add = h('button.btn.block.st-fr-add' + (n ? '' : '.primary'), { type: 'button' }, [icon('plus', 18), h('span', { i18n: 'settings.stream.add' })]);
        add.addEventListener('click', async () => {
          add.disabled = true;
          const sz = frSize();
          const r = await Api.post('/api/host/add-source', { width: sz.w, height: sz.h });
          add.disabled = false;
          if (r && r.ok !== false) { frState.added = true; Api.toast(I18n.t('settings.stream.added'), { kind: 'ok' }); renderFirstRun(); }
          else Api.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
        });
        body.appendChild(add);
      } else {
        body.appendChild(h('div.notice', [icon('info', 18), h('div.grow', h('span', { i18n: 'settings.stream.manualAdd' }))]));
      }
      body.appendChild(h('p.st-fr-count', [icon(n ? 'check' : 'screen', 16),
        h('span', { text: n ? I18n.n('settings.stream.sources', n) : I18n.t('settings.stream.noSources') })]));
      if (n) body.lastChild.classList.add('ok');
      const test = h('button.btn.ghost.small', { type: 'button' }, [icon('test', 16), h('span', { i18n: 'settings.stream.test' })]);
      test.addEventListener('click', async () => {
        const r = await Api.post('/api/test', {});
        if (r && r.ok !== false) Api.toast(I18n.t('settings.stream.testSent'), { kind: 'ok' });
        else Api.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
      });
      body.appendChild(h('div.st-fr-row', [test, h('span.hint', { i18n: 'settings.firstRun.s2.testHint' })]));
    } else {
      body.append(h('h1#frTitle', { i18n: 'settings.firstRun.s3.title' }), h('p.st-fr-lead', { i18n: 'settings.firstRun.s3.text' }));
      const tour = h('ul.st-fr-tour', [
        h('li', [icon('message', 18), h('span', { i18n: 'settings.firstRun.s3.read' })]),
        h('li', [icon('more', 18), h('span', { i18n: 'settings.firstRun.s3.menu' })]),
        h('li', [icon('gear', 18), h('span', { i18n: 'settings.firstRun.s3.gear' })]),
      ]);
      body.appendChild(tour);
      const toggles = h('div.card.tight.st-fr-toggles');
      const mk = (id, titleKey, hintKey, onChange) => {
        const input = h('input.switch', { type: 'checkbox', id });
        input.addEventListener('change', () => onChange(input));
        return h('div.row.st-sw', [h('label.row-label', { for: id }, [h('span.title', { i18n: titleKey }), h('span.hint', { i18n: hintKey })]),
          h('div.row-control', input)]);
      };
      toggles.append(
        mk('frCensor', 'settings.firstRun.censor', 'settings.firstRun.censorHint', async input => {
          const r = await setFilters({ censor: { enabled: input.checked } });
          if (!r || r.ok === false) syncFrToggles();
        }),
        mk('frCombo', 'settings.firstRun.combo', 'settings.firstRun.comboHint', async input => {
          const r = await setFilters({ antispam: { combo: input.checked ? 'count' : 'off' } });
          if (!r || r.ok === false) syncFrToggles();
        }));
      body.appendChild(toggles);
    }

    const foot = h('div.st-fr-foot');
    if (step > 0) foot.appendChild(h('button.btn.ghost', { type: 'button', i18n: 'common.back', on: { click: frBack } }));
    foot.appendChild(h('span.grow'));
    let nextKey = step === 2 ? 'common.done' : 'common.next';
    if (step === 0 && frChanged()) nextKey = 'settings.firstRun.saveNext';
    const addFirst = step === 1 && host.can_add_source && !(Number(app.sources) > 0);
    const next = h('button.btn' + (addFirst ? '' : '.primary'), { type: 'button', on: { click: frNext } });
    if (frState.saving) { next.classList.add('busy'); next.append(h('span.spinner'), h('span', { i18n: 'common.saving' })); }
    else append(next, [h('span', { i18n: nextKey }), step < 2 ? icon('chevron-right', 16) : null]);
    foot.appendChild(next);

    const card = h('div.st-fr-card', { role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'frTitle' }, [top, body, foot]);
    fr.appendChild(card);
    if (step === 0) {
      renderFrStatuses();
      // The button label follows the inputs: "Save and continue" once something changed.
      for (const inp of fr.querySelectorAll('input[name]')) {
        inp.addEventListener('input', () => {
          frDraftFromInputs();
          const label = next.querySelector('span');
          if (label && !frState.saving) label.textContent = I18n.t(frChanged() ? 'settings.firstRun.saveNext' : 'common.next');
        });
      }
    }
    if (step === 2) syncFrToggles();
    // Focus moves to the step's heading (a screen reader reads it; no ring on a button).
    const title = fr.querySelector('#frTitle');
    if (title) title.tabIndex = -1;
    const focus = step === 0 ? fr.querySelector('input[name="youtube"]') : title;
    if (focus && !frState.saving) setTimeout(() => focus.focus({ preventScroll: true }), 0);
  }

  // ---------- public ----------
  window.Settings = {
    CHAT_SIZES,
    register,
    h,
    icon,
    go,
    get embedded() { return embedded; },
    sections: SECTIONS.slice(),
  };

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot);
  else boot();
})();
