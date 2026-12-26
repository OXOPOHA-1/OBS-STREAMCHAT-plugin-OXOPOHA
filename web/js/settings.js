// Settings page shell: one event stream for the whole page (released while the page is hidden), live copies of the
// engine's state handed to the pages as `ctx`, navigation by #<page>, a quiet "Saved" tick, an offline banner that clears
// itself, and the first steps.
//
// Six areas. From 720 px on they stand in a sidebar; in a narrower window (the dock is 300-420 px wide) the start page
// "home" leads to them and every page has a way back. The area "order" has pages of its own.
//
// Pages are js/settings/<id>.js files; a missing file is skipped. A file calls, for each page in it:
//   Settings.register({ id, icon?, titleKey?, descKey?, keywordsKey?, areas?: [...], css?: false, quiet?: true, mount(el, ctx), unmount?(), visit?(place) })
//   - areas: extra dictionary areas (locale/<lang>/<area>.json) loaded before the first mount.
//   - css: css/settings-<id>.css is linked unless `css: false`.
//   - quiet: true = the description is for lists of pages only and does not stand on the page itself.
// ctx (a fresh one per mount; its subscriptions end with the mount):
//   app, prefs, filters, config, accounts, styles, appInfo, statuses (array),
//   chatSources (array of {id, name, scenes, width, height, style, selected}, null = not known yet)  -- live getters
//   on(name, fn)       name: app | prefs | dock | filters | config | accounts | styles | status |
//                      sources | clients | modlog | me | desk | online | offline | lang | init ; fn(value, raw)
//   setFilters(patch, ruleOps?) setPrefs(patch) setConfig(patch) setApp(patch) -> Promise<result>
//                      (they show the "Saved" tick on success and an error toast on failure)
//                      setConfig(patch, {quiet:true}) leaves showing an error to the caller
//   refresh()          re-read config, prefs and /api/app (e.g. after restoring a backup)
//   loadSources()      re-read the chats in OBS
//   saved()            show the tick yourself (e.g. after a call the shell does not wrap)
//   ask({title, text, buttons:[{label, value, kind:'primary'|'danger'|''}]}) -> Promise<value|null>
//   confirm({title, text, ok, danger}) -> Promise<bool>
//   go(id, place?)     opens another page, whose "back" then returns here
//   at                 the place on the page that was asked for: '' or a name the page knows; asked for later: visit(place)
//   has(id)  h(tag, attrs?, children?)  icon(name, size?)  embedded  pid  online
(function () {
  'use strict';

  const AREAS = ['channels', 'look', 'order', 'dockprefs', 'desk', 'program'];
  const UNDER = { order: ['filters', 'replacements', 'antispam', 'commands', 'mentions', 'people'] };
  // The files, in the order in which they run.
  const FILES = ['home', 'channels', 'look', 'filters', 'replacements', 'antispam', 'commands', 'mentions', 'people',
    'dockprefs', 'desk', 'program'];
  // Pages of earlier versions, and other names for a page.
  const ALIAS = { dock: 'dockprefs', accounts: 'channels', stream: 'look/obs', styles: 'look', advanced: 'program', about: 'program' };
  const ICON = { channels: 'link', look: 'palette', order: 'shield', filters: 'filter', replacements: 'image', antispam: 'layers',
    commands: 'hash', mentions: 'at', people: 'eye-off', dockprefs: 'message', desk: 'screen', program: 'gear' };
  const wide = window.matchMedia('(min-width: 720px)');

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
  let current = null; // { id, def, el, ctx }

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
  const parentOf = id => Object.keys(UNDER).find(p => UNDER[p].includes(id)) || null;
  const under = id => (UNDER[id] || []).filter(x => defs.has(x));
  const areas = () => AREAS.filter(id => defs.has(id) || under(id).length);
  // An area of several pages has no page of its own: it opens the one that was open last.
  const openedLast = {};
  const pageOf = id => (under(id).includes(openedLast[id]) ? openedLast[id] : under(id)[0]) || id;
  // Pages a word leads to: by their names, descriptions and keywords.
  function find(query) {
    const hay = id => {
      const def = defs.get(id);
      const words = (def && def.keywordsKey) || 'settings.keywords.' + id;
      return (titleOf(id) + ' ' + descOf(id) + ' ' + (I18n.has(words) ? I18n.t(words) : '')).toLowerCase();
    };
    return [].concat(...areas().map(id => (UNDER[id] ? under(id) : [id]))).filter(id => hay(id).includes(query));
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
      if (r.warn) Api.toast(r.warn, { kind: 'info', duration: 9000 }); // a picture could not be downloaded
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
  let configRev = 0; // grows around every save, so that a slower read cannot bring back old values
  async function setConfig(patch, opts) {
    configRev++;
    const r = await Api.post('/api/config', Object.assign({}, patch));
    configRev++;
    if (r && r.ok !== false && r.config) {
      state.config = r.config;
      emit('config', state.config, r);
      showSaved();
    } else if (!(opts && opts.quiet && r && r.error && !r.offline)) reportFailure(r);
    return r;
  }

  async function loadConfig() {
    const rev = configRev;
    const cfg = await Api.get('/api/config');
    if (rev !== configRev || !cfg || cfg.offline || cfg.ok === false) return;
    // Mostly nothing moved: forms are left alone then.
    const same = JSON.stringify(cfg) === JSON.stringify(state.config);
    state.config = cfg;
    if (!same) emit('config', cfg);
  }
  // The event stream does not carry the channel lists, only their traces (names, statuses).
  // Another page may have changed them: read them again.
  let configTimer = 0;
  function configMoved() {
    clearTimeout(configTimer);
    configTimer = setTimeout(loadConfig, 400);
  }

  async function setApp(patch) {
    const r = await Api.post('/api/app', patch || {});
    if (r && r.ok !== false) {
      if (state.appInfo && patch && patch.lang) state.appInfo.langSetting = patch.lang;
      showSaved();
    } else reportFailure(r);
    return r;
  }

  // ---------- channels ----------
  const PLATFORMS = ['youtube', 'twitch', 'kick'];
  const ADDRESS = /^(@|https?:\/\/|[\w-]+(\.[\w-]+)+\/)/i;

  // Channels typed into one field: separated by commas or line breaks. Spaces separate only
  // addresses ("@one @two"). "Red Cat" stays one entry, which is then reported as wrong; cut in
  // two it could name the channels of two strangers.
  function splitChannels(text) {
    const out = [];
    for (const piece of String(text || '').split(/[,\r\n]+/)) {
      const words = piece.split(/\s+/).filter(Boolean);
      if (words.length > 1 && words.every(w => ADDRESS.test(w))) out.push(...words);
      else if (words.length) out.push(words.join(' '));
    }
    return out;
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
  function makeCtx(id, at) {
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
      loadSources,
      saved: showSaved,
      ask, confirm,
      at,
      // `back`: the place of this page that "back" returns to.
      go(to, place, back) { leading = id + (back ? '/' + back : ''); go(to, place); },
      // What the bar on top says while a page shows one of its own pages; '' = its usual name.
      title(text) { $('title').textContent = text || titleOf(id); },
      has: sid => defs.has(sid),
      h, icon,
      toast: Api.toast,
    };
    ctx._dispose = () => { offs.forEach(f => f()); offs.length = 0; };
    return ctx;
  }

  // ---------- navigation ----------
  // The address: #<page>, or #<page>/<place on it>.
  function address() {
    const raw = (location.hash || '').replace(/^#/, '').trim();
    const [id, at] = (ALIAS[raw] || raw).split('/');
    return { id, at: at || '' };
  }
  function wanted() {
    const id = pageOf(address().id);
    if (defs.has(id) && !(id === 'home' && wide.matches)) return id;
    if (!wide.matches) return 'home';
    const c = state.config || {};
    return PLATFORMS.concat('youtubeVideos').some(k => (c[k] || []).length) ? 'look' : 'channels';
  }

  function go(id, at) {
    const target = (ALIAS[id] || id) + (at ? '/' + at : '');
    if (('#' + target) === location.hash) route();
    else location.hash = target;
  }

  let cameFrom = ''; // the page whose own link led here: "back" returns to it
  let leading = ''; // the same for the page that is about to open
  function route() {
    if (steps || !ready()) return; // the first steps cover the page: nothing opens behind them
    const id = wanted();
    if (!id) return;
    const { at } = address();
    if (!current || current.id !== id) mount(id, at);
    else if (at && current.def.visit) current.def.visit(at);
  }

  function unmountCurrent() {
    if (!current) return;
    try { if (current.def.unmount) current.def.unmount(); } catch (e) { console.error(e); }
    current.ctx._dispose();
    current = null;
  }

  function mount(id, at) {
    unmountCurrent();
    [cameFrom, leading] = [leading, ''];
    const def = defs.get(id);
    const content = $('content');
    content.textContent = '';
    const head = h('div.st-head', [h('h1.st-h1', { text: titleOf(id) })]);
    const desc = def.quiet ? '' : descOf(id); // quiet: the page needs no line about itself
    if (desc) head.appendChild(h('p.st-desc', { text: desc }));
    else head.classList.add('nodesc');
    const area = parentOf(id);
    if (area) {
      openedLast[area] = id;
      content.appendChild(tabsOf(area, id));
    }
    const el = h('section.st-section', { dataset: { section: id } });
    content.append(head, el);
    const ctx = makeCtx(id, at || '');
    current = { id, def, el, ctx };
    try {
      def.mount(el, ctx);
    } catch (e) {
      console.error(e);
      el.textContent = '';
      el.appendChild(h('div.empty', [icon('alert', 24), h('p', { i18n: 'settings.sectionFailed' }),
        h('button.btn', { type: 'button', i18n: 'common.retry', on: { click: () => mount(id) } })]));
    }
    document.title = titleOf(id) + ' · ' + I18n.t('common.app.name');
    renderNav();
    renderTop();
    if (content.scrollTop) content.scrollTop = 0;
    window.scrollTo(0, 0);
  }

  // The pages of an area as tabs above the open one. In a wide window the sidebar has them.
  function tabsOf(area, now) {
    return h('nav.st-tabs', { 'aria-label': titleOf(area) }, under(area).map(id => {
      const words = 'settings.tab.' + id;
      const a = h('a', { href: '#' + id, title: titleOf(id) }, [icon(iconOf(id), 18), h('span', { text: I18n.has(words) ? I18n.t(words) : titleOf(id) })]);
      if (id === now) a.setAttribute('aria-current', 'page');
      // The keyboard stays on the tab that was pressed, and the page above the tabs does not move.
      a.addEventListener('click', e => { e.preventDefault(); go(id); route(); const again = document.querySelector('.st-tabs [aria-current]'); if (again) again.focus({ preventScroll: true }); });
      return a;
    }));
  }

  function remount() {
    if (!current) return;
    const id = current.id;
    unmountCurrent();
    mount(id);
  }

  // ---------- sidebar, the bar on top, search ----------
  let query = '';
  function navItem(id, sub) {
    const a = h('a.st-nav-item' + (sub ? '.sub' : ''), { href: '#' + id }, [sub ? null : icon(iconOf(id), 18), h('span', { text: titleOf(id) })]);
    if ((current ? current.id : wanted()) === id) a.setAttribute('aria-current', 'page');
    return a;
  }
  function renderNav() {
    const nav = $('nav');
    nav.textContent = '';
    if (query) {
      const found = find(query);
      nav.append(...(found.length ? found.map(id => navItem(id)) : [h('p.st-nav-empty.hint', { i18n: 'common.empty.noResults' })]));
      return;
    }
    for (const id of areas()) {
      nav.appendChild(navItem(id));
      const pages = under(id);
      if (pages.length) nav.appendChild(h('div.st-nav-sub', { role: 'group', 'aria-label': titleOf(id) }, pages.map(x => navItem(x, true))));
    }
  }

  // In a narrow window every page has a way back; inside the dock there is also the way to the chat.
  function renderTop() {
    const id = current ? current.id : wanted();
    $('back').hidden = wide.matches || id === 'home';
    $('title').textContent = titleOf(parentOf(id) || id);
  }
  function goBack() {
    // A page with pages of its own goes back through those first.
    if (current && current.def.back && current.def.back()) return;
    const [id, at] = (cameFrom || 'home').split('/');
    go(id, at);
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
    $('back').addEventListener('click', goBack);
    for (const b of document.querySelectorAll('.st-close')) {
      b.hidden = !embedded;
      b.addEventListener('click', toChat);
    }
    if (embedded) document.body.classList.add('st-embedded');
    // Below what can be done with a thing: what the page itself offers, and the ways out of it.
    Api.rightClicks(found => {
      const own = (current && current.ctx.rest && current.ctx.rest()) || [];
      if (found || steps) return own;
      const ways = [!$('back').hidden && { label: I18n.t('common.back'), icon: 'chevron-left', run: goBack }, embedded && { label: I18n.t('common.close'), icon: 'close', run: toChat }].filter(Boolean);
      return own.length && ways.length ? own.concat('-', ways) : own.concat(ways);
    });
    wide.addEventListener('change', () => {
      renderNav();
      renderTop();
      if (current && current.id === 'home' && wide.matches) { history.replaceState(null, '', location.pathname + location.search); route(); }
    });
    window.addEventListener('hashchange', route);
  }

  function renderChrome() {
    const back = $('back');
    back.textContent = '';
    back.appendChild(icon('chevron-left', 20));
    back.title = I18n.t('common.back');
    back.setAttribute('aria-label', I18n.t('common.back'));
    for (const b of document.querySelectorAll('.st-close')) {
      b.textContent = '';
      b.appendChild(icon('close', 18));
      b.title = I18n.t('settings.backToChat');
      b.setAttribute('aria-label', I18n.t('settings.backToChat'));
    }
    $('side').setAttribute('aria-label', I18n.t('settings.sections'));
    const v = state.app && state.app.version;
    $('ver').textContent = v ? 'v' + v : '';
    I18n.apply(document.body);
  }

  function toChat() {
    try { window.parent.postMessage({ type: 'close-settings' }, location.origin); } catch (e) { /* not framed */ }
  }

  // ---------- offline banner ----------
  let bannerTimer = 0;
  const PATIENCE = 6000; // next to a game everything starts slowly: a late first answer is no bad news yet
  const begunAt = Date.now();
  function setOnline(on) {
    state.online = on;
    clearTimeout(bannerTimer);
    if (on) {
      hideBanner('offline');
      emit('online', true);
    } else {
      // A short reconnect (e.g. OBS busy for a second) does not deserve a banner.
      bannerTimer = setTimeout(() => showBanner('offline'), state.initSeen ? 1500 : Math.max(0, begunAt + PATIENCE - Date.now()));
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
    } else if (kind === 'release') {
      const version = state.app.update;
      b.append(h('div.notice.info', { role: 'status' }, [icon('info', 18), h('div.grow', h('span', { text: I18n.t('settings.release', { version }) })),
        h('button.btn.small', { type: 'button', i18n: 'settings.release.open', on: { click: openReleases } }),
        h('button.btn.small.ghost.icon', { type: 'button', 'aria-label': I18n.t('common.close'), title: I18n.t('common.close'), on: { click: () => { Api.release.hide(version); hideBanner('release'); } } }, icon('close', 16))]));
    }
    b.hidden = false;
    if (!ready()) renderWaiting();
  }
  async function openReleases() {
    const r = await Api.post('/api/host/open', { what: 'releases' });
    if (!r || r.ok === false) Api.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
  }
  // A newer version is out. What says that something is wrong comes first.
  function releaseNews() {
    const news = state.app && Api.release.fresh(state.app.update);
    if (news && (!bannerKind || bannerKind === 'release')) showBanner('release');
    else if (!news) hideBanner('release');
  }
  function hideBanner(kind) {
    if (bannerKind !== kind) return;
    bannerKind = '';
    $('banner').hidden = true;
    $('banner').textContent = '';
    if (kind !== 'release') releaseNews();
  }

  // ---------- loading ----------
  function loadScript(src) {
    return new Promise(resolve => {
      const s = document.createElement('script');
      s.src = src;
      s.async = false; // they run in the order of FILES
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
    await Promise.all(FILES.map(id => loadScript('/js/settings/' + id + '.js')));
    const words = new Set();
    for (const [id, def] of defs) {
      (def.areas || []).forEach(a => words.add(a));
      if (def.css !== false) loadCss('/css/settings-' + id + '.css');
    }
    if (words.size) await I18n.load(Array.from(words));
    pagesIn = true;
  }

  async function fetchState() {
    const [prefs, info] = await Promise.all([Api.get('/api/prefs'), Api.get('/api/app'), loadConfig()]);
    if (prefs && !prefs.offline && prefs.ok !== false) { state.prefs = prefs; emit('prefs', prefs); }
    if (info && !info.offline && info.ok !== false) { state.appInfo = info; emit('appInfo', info); }
  }

  async function loadSources() {
    const r = await Api.get('/api/chat-sources');
    if (!r || !Array.isArray(r.sources)) return;
    state.chatSources = r.sources;
    emit('sources', r.sources, r);
  }

  let pagesIn = false; // the files of the pages have run
  const ready = () => !!(pagesIn && state.initSeen && state.config && state.prefs);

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
    Theme.set(d.dock);
    state.statuses = new Map((d.statuses || []).map(s => [s.key, s]));
    state.initSeen = true;
    Theme.host(state.app.host);
    checkBuild(d.build);
    if (!first && state.app.lang && state.app.lang !== I18n.lang) I18n.setLang(state.app.lang);
    releaseNews();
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
      if (d.host) Theme.host(state.app.host);
      if (d.lang && d.lang !== I18n.lang) I18n.setLang(d.lang);
      if (d.firstRun === false) closeFirstSteps(); // done in another window
      if ('update' in d) releaseNews();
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
      // What this page has changed it shows already ("Your chat panel" does, while a colour is still being chosen).
      if (d.origin !== PID) { Theme.set(state.prefs.dock); emit('dock', state.prefs.dock, d); emit('prefs', state.prefs, d); }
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
    status(d) {
      if (!state.statuses.has(d.key) && d.platform !== 'app') configMoved();
      state.statuses.set(d.key, d);
      emit('status', Array.from(state.statuses.values()), d);
    },
    'status-drop'(d) { configMoved(); state.statuses.delete(d.key); emit('status', Array.from(state.statuses.values()), d); },
    clients(d) { state.clients = d; emit('clients', d); },
    me(d) { configMoved(); state.me = d.me || []; emit('me', state.me); },
    modlog(d) { emit('modlog', d); },
    nav(d) {
      const to = String((d && d.to) || '');
      const m = /^settings#([\w/-]+)$/.exec(to);
      if (m) go(m[1]);
    },
    $open() { setOnline(true); },
    $close() { setOnline(false); },
  };

  // ---------- start ----------
  let started = false;
  async function start() {
    await begun; // the first event may be here before the pages and the settings are
    if (!ready()) {
      await fetchState();
      if (!ready()) { renderWaiting(); return; }
    }
    if (started) { route(); return; }
    started = true;
    renderChrome();
    renderNav();
    document.body.classList.remove('st-booting');
    if (state.app && state.app.firstRun && !embeddedSkipFirstRun()) openFirstSteps();
    route();
  }
  // The dock shows the first run itself when it embeds the page with firstrun=0.
  const embeddedSkipFirstRun = () => params.get('firstrun') === '0';

  let begun = null;
  async function boot() {
    // What does not need each other is asked for at once: next to a game and a stream every wait counts.
    const texts = I18n.load(['common', 'settings']).catch(e => console.error(e));
    begun = Promise.all([texts, loadSections(), fetchState()]);
    await texts;
    wireChrome();
    renderChrome();
    renderWaiting();
    Api.events({ kind: 'panel', history: 0, releaseWhenHidden: true }, handlers);
    // Without the engine the page still shows itself, with the banner.
    setTimeout(() => document.body.classList.remove('st-booting'), 2500);
    setTimeout(() => { if (!state.online && !bannerKind) showBanner('offline'); }, PATIENCE);
    await begun;
    renderNav();
    renderTop();
    I18n.onchange(() => {
      renderChrome();
      renderNav();
      renderTop();
      if (bannerKind) showBanner(bannerKind);
      if (current) {
        remount();
      }
      emit('lang', I18n.lang);
    });
  }

  // ---------- the first steps (js/first-steps.js): before anything else, until they are done or skipped ----------
  let steps = null; // { stop, ctx } while they cover the page
  function openFirstSteps() {
    const host = $('firstrun');
    host.hidden = false;
    $('app').setAttribute('aria-hidden', 'true');
    $('app').inert = true;
    const ctx = makeCtx('firstrun');
    steps = { ctx, stop: () => {} };
    steps.stop = window.FirstSteps.create({ ctx, host, finish }).stop;
    // Ends in the chat. With a channel that cannot be read: on the page that says why.
    function finish(wrong) {
      if (state.app) state.app.firstRun = false;
      closeFirstSteps();
      if (wrong) go('channels');
      else if (embedded) toChat();
    }
  }
  function closeFirstSteps() {
    if (!steps) return;
    steps.stop();
    steps.ctx._dispose();
    steps = null;
    $('firstrun').hidden = true;
    $('app').removeAttribute('aria-hidden');
    $('app').inert = false;
    route();
    $('content').focus({ preventScroll: true });
  }

  // Ready sizes of a chat source, in pixels of a 1920×1080 scene (the engine scales them to the scene in use).
  const CHAT_SIZES = [
    { v: 'small', w: 350, h: 500, key: 'settings.stream.size.small' },
    { v: 'standard', w: 450, h: 700, key: 'settings.stream.size.standard' },
    { v: 'tall', w: 500, h: 950, key: 'settings.stream.size.tall' },
    { v: 'wide', w: 800, h: 300, key: 'settings.stream.size.wide' },
  ];

  // ---------- public ----------
  window.Settings = {
    CHAT_SIZES,
    register,
    h,
    icon,
    go,
    splitChannels,
    // What the start page and the page "order" are made of.
    nav: { areas, under, parent: parentOf, find, title: titleOf, desc: descOf, icon: iconOf },
    get embedded() { return embedded; },
  };

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot);
  else boot();
})();
