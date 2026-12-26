// The dock: the streamer's own chat inside OBS. Messages are drawn by js/chat-core.js (mode "dock");
// this file adds everything only the streamer sees.
//
// Parts (each a section below):
//   top bar       one status dot per platform (click: a popover with the channels in words and
//                 "Find the stream now"), Test, the "more" menu (clear, raw view, report), the gear
//   notice strip  one line when something needs attention (offline, a channel problem, the chat
//                 source missing from the scene, live without a broadcast found, no channels)
//   views         All / Mentions / Events: filters of the same list, each with an unread counter;
//                 the last mentions and events stay however fast the chat is (js/chat-core.js)
//   rows          a quick bar on hover or focus (the buttons chosen in Settings → Your chat, "⋯"
//                 always) and the row menu (right click, Shift+F10, the menu key, long press, "⋯"):
//                 a compact context menu with submenus. Reply and moderation first (only when the
//                 signed-in account may moderate that channel), then message history, show on
//                 screen, hide from stream. Every action answers with a toast.
//   history       one person's messages (what the dock still has) in a panel over the chat
//   scrolling     follows the newest; holds perfectly still while the person scrolls up, points at
//                 rows or has a menu open (js/chat-core.js); "New messages (N)" glides back. The quick
//                 bar is put on a row only by a real movement of the pointer, never by a row that
//                 moved under it, so its buttons always act on the person they were shown for
//   hidden        a dock nobody sees only keeps what arrives and draws it once when it is shown
//   on screen     the featured message with time left and the queue
//   composer      when an account can write to a connected channel; else a quiet sign-in line. A text
//                 that did not get through goes back into the field with its channel; when another one
//                 was begun there, or when it may have arrived after all, it waits behind a button
//   settings      /settings?embedded=1 as a full-panel layer; the chat keeps running underneath
//
// Address: raw=1 shows messages as written (no profanity filter, no replacements); sample=1 is the picture in the
// settings of this panel: only the messages, of people who are not there (js/dock-sample.js).
// Dock preferences: prefs.dock (init.dock, the "dock" event); keys documented in js/settings/dockprefs.js:
//   look ("": the ordinary one, "stream": like the chat on stream, js/dock-style.js)  lookChat (which chat)
//   theme, bg, ink, accent: the colours of the whole panel (js/theme.js)
//   fontSize 11..20 (13)  font ("")  compact (true)  airy (false)  rows ("", "line", "shade")
//   platforms (false: never, 'always'; anything else: while channels of more than one platform are connected)  time, badges (true)  avatars, oneColor (false)  emotes 100..200 (100)
//   events (true)  deleted (true)
//   quick bar: qbFeature (true) qbReply (false) qbDelete (false) qbTimeout (true) qbTimeoutSec (600)
//              qbBan (true) qbHistory (false) qbMore (true)   featureKeep (false: "show on screen" is timed)
//   autoFeature {mods, vips, users} is the engine's (crates/server/src/engine.rs)
(async function () {
  'use strict';

  const q = new URLSearchParams(location.search);
  const raw = q.get('raw') === '1';
  const root = document.documentElement;
  const t = (k, p) => I18n.t(k, p);
  const tn = (k, c, p) => I18n.n(k, c, p);

  await I18n.load(['common', 'chat', 'dock']);
  I18n.apply();

  const PLAT = ['youtube', 'twitch', 'kick'];
  const pname = p => Icons.platformName(p);
  const $ = id => document.getElementById(id);
  function h(tag, cls, text) {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text != null) el.textContent = text;
    return el;
  }
  const icon = (name, size) => Icons.svg(name, { size: size || 18 });
  function iconBtn(name, key, cls) {
    const b = h('button', 'btn ghost icon small' + (cls ? ' ' + cls : ''));
    b.type = 'button';
    b.dataset.i18nTitle = key;
    b.dataset.i18nAria = key;
    b.appendChild(icon(name));
    I18n.apply(b);
    return b;
  }
  const short = (s, max) => { const a = Array.from(String(s || '')); const m = max || 24; return a.length > m ? a.slice(0, m - 1).join('') + '…' : a.join(''); };
  const who = m => short(chat.cleanName((m && m.user && m.user.name) || '')) || t('common.unknownUser');
  const plainText = m => (m && m.parts || []).map(p => (p.t === 'text' ? p.v : p.name || '')).join('').replace(/\s+/g, ' ').trim();
  const later = (fn, ms) => setTimeout(fn, ms || 0);
  // Nobody sees a hidden dock: messages, counters and states are kept, nothing is drawn. Everything is
  // drawn at once when it is shown again (see "connection"). Every draw function asks this first.
  let undrawn = false;
  const unseenPage = () => document.hidden && (undrawn = true);

  // ---------------------------------------------------------------- state
  let online = false;      // the event stream is open
  let ready = false;       // the first init arrived
  let app = {};            // init.app + "app" events: host, sources, firstRun, streaming
  let accounts = {};       // init.accounts + "accounts" events
  let styleLook = {};      // the default style's look: hidden users, "show on screen" on/off
  const statuses = new Map();
  const badSince = new Map();
  const FLAP = 4000;       // a short "reconnecting" is not worth a notice

  // ---------------------------------------------------------------- preferences
  const PREF_DEFAULTS = { fontSize: 13, emotes: 100, time: true, compact: true, airy: false, events: true, deleted: true,
    badges: true, avatars: false, oneColor: false, look: '', lookChat: '', font: '', rows: '',
    qbFeature: true, qbReply: false, qbDelete: false, qbTimeout: true, qbTimeoutSec: 600, qbBan: true, qbHistory: false, qbMore: true,
    featureKeep: false, showFeatured: true };
  const TIMEOUTS = [60, 300, 600, 1800, 3600, 86400];
  let prefs = Object.assign({}, PREF_DEFAULTS);
  function setPrefs(d) {
    const src = d && typeof d === 'object' ? d : {};
    prefs = Object.assign({}, PREF_DEFAULTS);
    for (const k of Object.keys(PREF_DEFAULTS)) if (typeof PREF_DEFAULTS[k] !== 'number' && typeof src[k] === typeof PREF_DEFAULTS[k]) prefs[k] = src[k];
    const number = (k, min, max) => { const n = Number(src[k]); if (Number.isFinite(n) && src[k] != null) prefs[k] = Math.round(Math.min(max, Math.max(min, n))); };
    number('fontSize', 11, 20);
    number('emotes', 100, 200);
    // null: when there are several. Up to beta.4 the switch wrote "true" for the default of that time.
    prefs.platforms = src.platforms === false ? false : src.platforms === 'always' ? true : null;
    if (TIMEOUTS.includes(src.qbTimeoutSec)) prefs.qbTimeoutSec = src.qbTimeoutSec;
  }
  // The dock's look: colours and spacing come from the interface theme (css/dock.css). Roomy rows
  // put the name above the text ("cards"); compact rows are one line ("inline").
  // In the style of the stream the style decides about all of that but the size.
  // With channels of one platform only, its mark on every message says nothing.
  let several = false;
  function countPlatforms() {
    const now = Icons.severalPlatforms(Array.from(statuses.values()));
    if (now === several) return;
    several = now;
    if (prefs.platforms === null) applyPrefs(false);
  }
  const dockLook = () => {
    const own = !dressed;
    return {
      theme: prefs.compact ? 'inline' : 'cards', size: prefs.fontSize, weight: 400, font: (own && prefs.font) || 'Segoe UI',
      icons: !own || (prefs.platforms === null ? several : prefs.platforms), badges: !own || prefs.badges, avatars: own && prefs.avatars,
      emote: own ? prefs.emotes : 100, nameColor: own && prefs.oneColor ? 'custom' : 'user',
      at: true, nocmd: false, events: prefs.events, hide: 0, anim: 'fade', featured: 'off', p: PLAT.join(','),
    };
  };
  // recolour: the rows have other colours now, whatever else has changed. They are built once in any case.
  function applyPrefs(quiet, recolour) {
    const again = dressUp() || recolour;
    const own = !dressed;
    chat.toggleClass('no-time', own && !prefs.time);
    chat.toggleClass('compact', own && prefs.compact);
    chat.toggleClass('airy', own && prefs.airy && !prefs.compact);
    chat.toggleClass('rows-line', own && prefs.rows === 'line');
    chat.toggleClass('rows-shade', own && prefs.rows === 'shade');
    chat.toggleClass('own-font', own && !!prefs.font);
    chat.toggleClass('no-deleted', !prefs.deleted);
    const rebuilt = chat.setLook(dockLook(), quiet);
    if (again && !rebuilt && !quiet) chat.refreshAll();
    if (toolsRow()) placeTools(toolsRow(), true);
    if (!prefs.events && view === 'events') setView('all');
    drawViews();
    drawFeatTop();
    updateEmpty();
  }

  // ---------------------------------------------------------------- the style of the chat on stream
  // Its design comes from the engine and is turned into CSS once (js/dock-style.js). A style with CSS of its own has no
  // design: the panel looks ordinary then, and its settings say why.
  let onStream = null;     // what the engine says about the chosen chat: { chat, style, design | page }
  let onStreamFor = null;  // which chat that was asked for; null: ask again
  let dressed = null;      // { key, style }: the design as it is shown now
  let styleAsked = 0;
  const wantsStream = () => prefs.look === 'stream' && !raw;
  async function loadStyle() {
    if (!wantsStream()) { onStreamFor = null; return; }
    const ask = ++styleAsked, chatId = prefs.lookChat;
    const r = await Api.get('/api/styles/on-stream?chat=' + encodeURIComponent(chatId));
    if (ask !== styleAsked || !r || r.ok === false) return; // a newer question, or no answer: it stays as it is
    onStream = r;
    onStreamFor = chatId;
    applyPrefs(false);
  }
  // Styles are saved with every move of a slider somewhere: a few of these at once are one question.
  let styleTimer = 0;
  const styleSoon = () => { clearTimeout(styleTimer); styleTimer = setTimeout(loadStyle, 120); };
  // Puts the style on or takes it off. True when the rows have to be built again.
  function dressUp() {
    if (wantsStream() && onStreamFor !== prefs.lookChat) loadStyle();
    const design = wantsStream() && onStream ? onStream.design : null;
    const hl = (chat.filters && chat.filters.highlight) || {};
    const key = design ? JSON.stringify([design, Theme.now.bg, Theme.now.bare, hl.color]) : '';
    if (key === (dressed ? dressed.key : '')) {
      if (dressed) dressed.style.sized(chatEl, prefs.fontSize);
      return false;
    }
    if (dressed) dressed.style.drop();
    dressed = null;
    if (design) {
      dressed = { key, style: DockStyle.create({ design, ground: Colors.parse(Theme.now.bg), bare: Theme.now.bare, mention: hl.color }) };
      dressed.style.sized(chatEl, prefs.fontSize);
    }
    chat.setDress(dressed && dressed.style.dress);
    return true;
  }
  // Another theme: other colours for names, and for whatever is written on the background.
  Theme.onchange(() => { applyPrefs(false, true); drawOnscreen(); histSoon(); });

  // ---------------------------------------------------------------- flags: why a row is not on stream
  function flagOf(m, f) {
    if (m.deleted) {
      const type = ['deleted', 'ban', 'timeout', 'ai', 'clear'].includes(m.deleted.type) ? m.deleted.type : 'deleted';
      const label = type === 'timeout' && m.deleted.minutes ? tn('dock.flag.timeoutN', m.deleted.minutes) : t('dock.flag.' + type);
      return ['gone', label, t('dock.flag.' + type + 'Hint')];
    }
    if (m.hidden) return ['hidden', t('dock.flag.hidden'), t('dock.flag.hiddenHint')];
    if (chat.isBot(m)) return ['hidden', t('dock.flag.hiddenForever'), t('dock.flag.hiddenForeverHint')];
    if (m.cmd) return ['cmd', t('dock.flag.cmd'), t('dock.flag.cmdHint')];
    if (m.spam && chat.filters.antispam.enabled) {
      return m.spam === 'flood' ? ['flood', t('dock.flag.flood'), t('dock.flag.floodHint')] : ['repeat', t('dock.flag.repeat'), t('dock.flag.repeatHint')];
    }
    if (f && f.hide) return ['censor', t('dock.flag.censor'), t('dock.flag.censorHint')];
    return null;
  }

  // ---------------------------------------------------------------- the chat
  const chatEl = $('chat');
  const jump = $('jump');
  const chat = Chat.create(chatEl, {
    mode: 'dock',
    raw,
    max: 400,
    nameColor: Theme.name,
    flag: flagOf,
    onAdd: (m, live) => { onAdd(m, live); if (histFor && sameUser(m, histFor)) histSoon(); },
    onFeatured: () => { drawOnscreen(); drawFeatTop(); },
    onUnread: on => setUnread(on),
    // The person scrolled: away from the newest message they read, back at it the chat follows.
    onUserScroll: near => { follow = near; syncStuck(); if (near) setUnread(false); },
    onRows: () => { relink(); updateEmptySoon(); if (histFor) histSoon(); },
    onReplace: (old, n) => {
      decorate(n);
      n.classList.toggle('odd', old.classList.contains('odd'));
      // The buttons are for one message: they do not pass to another person's.
      if (tools.parentNode === old) { if (n.dataset.id === old.dataset.id) placeTools(n); else dropTools(); }
      if (selRow === old) markSel(n);
    },
    onDrop: row => { if (row === selRow || row === tools.parentNode) later(relink); },
    onClear: () => { closeMenus(); clearSel(); dropTools(); follow = true; release(); setUnread(false); resetCounters(); updateEmptySoon(); if (histFor) histSoon(); },
  });
  // The spotlighted message as the viewers see it, above this chat: showing nothing but that card. It stands above
  // the combo cards, so it does not move when they come and go. The program draws it, as on stream. For a style with
  // CSS of its own, or while the program does not answer, a second, tiny chat shows it.
  const featTopEl = $('feat-view');
  const featChat = Chat.create(featTopEl, { mode: 'overlay' });
  featChat.init({ history: [] }, { look: {} });
  const CARD_PATIENCE = 2000; // ms until the card has to be there
  const CARD_HIGHEST = 320; // px, as in dock.css
  let card = null; // the card by the program: { el, view, look, id, high, timer }
  let cardFailed = 0; // when that did not work
  // The style is made for a 1080p scene; here its text is a little larger than the dock's own.
  const cardZoom = size => Math.max(50, Math.min(300, Math.round(100 * prefs.fontSize * 1.15 / size)));
  function featTopLook() {
    const size = Number(styleLook.size) > 0 ? Number(styleLook.size) : 26;
    return Object.assign({}, styleLook, { parts: 'cards', featured: 'top', featLayout: 'push', comboLayout: 'push', featuredOn: true, zoom: cardZoom(size) });
  }
  function dropCard() {
    if (!card) return;
    clearTimeout(card.timer);
    card.view.close();
    card.el.remove();
    card = null;
  }
  function noCard() {
    cardFailed = Date.now();
    dropCard();
    drawFeatTop();
  }
  function drawCard(id) {
    const design = styleLook.design;
    const text = design.card && design.card.text && design.card.text.face && design.card.text.face.size;
    const zoom = cardZoom((text || 20) * ((design.spot && design.spot.size) || 140) / 100);
    const look = JSON.stringify([design, zoom]);
    if (card && card.look !== look) dropCard();
    if (!card) {
      const canvas = h('canvas');
      const el = h('div', 'feat-card');
      el.appendChild(canvas);
      featTopEl.appendChild(el);
      const my = card = { el, look, id: '', high: 0, timer: later(() => { if (card === my && !my.high) noCard(); }, CARD_PATIENCE) };
      const fail = () => { if (card === my) noCard(); };
      my.view = StageView.create(canvas, { kind: 'preview', live: true, samples: false, parts: 'spot', zoom,
        // Only the card, at the top, whatever else the style has around the chat.
        draft: Object.assign({}, design, { scene: {}, spot: Object.assign({}, design.spot, { at: 'top', room: 'over' }) }),
        on: { page: fail, offline: fail, sorry: fail,
          follow(place) {
            // The chat below makes room once: a card on its way in must not push it about.
            const high = place ? Math.min(CARD_HIGHEST, Math.ceil(place.around[3]) + 6) : 0;
            if (high <= my.high) return;
            my.high = high;
            el.style.height = high + 'px';
          } } });
      my.view.follow('spot', 'all');
    }
    if (card.id !== id) { card.id = id; card.high = 0; }
  }
  function drawFeatTop() {
    if (unseenPage()) return;
    const f = chat.featured;
    const on = prefs.showFeatured && featureOn() && !styleWithoutCard() && !!f.current;
    const drawn = on && !!styleLook.design && !!window.StageView && Date.now() - cardFailed > 60000;
    featTopEl.hidden = !on;
    if (drawn) drawCard(f.current.id); else dropCard();
    if (on && !drawn) featChat.setLook(featTopLook());
    featChat.setFeatured(on && !drawn ? f : { current: null });
  }
  const list = chat.list;
  list.tabIndex = 0;
  // A listbox, so that a screen reader reads the message chosen with the arrows
  // (aria-activedescendant); new messages are read from a log of their own (sayNew).
  list.setAttribute('role', 'listbox');
  list.setAttribute('aria-label', t('dock.chat.aria'));
  const spoken = h('div', 'sr-only');
  spoken.setAttribute('role', 'log');
  spoken.setAttribute('aria-live', 'polite');
  chatEl.parentNode.appendChild(spoken);
  let toSay = [], sayTimer = 0;
  // A fast chat cannot be read aloud: the last three messages, at most once in 2 seconds.
  function sayNew(m) {
    if (document.hidden) return;
    toSay.push(m);
    if (toSay.length > 3) toSay.shift();
    if (sayTimer) return;
    sayTimer = later(() => {
      sayTimer = 0;
      if (!document.hidden) for (const x of toSay) spoken.appendChild(h('p', null, who(x) + ': ' + [x.event && x.event.label, plainText(x)].filter(Boolean).join(' ')));
      toSay = [];
      while (spoken.children.length > 6) spoken.firstElementChild.remove();
    }, 2000);
  }
  setPrefs(null);
  chat.setLook(dockLook(), true);

  // Replies read "↳ name" (the engine writes "↪ @name"); rewritten as rows arrive.
  let rowIds = 0;
  function decorate(row) {
    if (!row.id) {
      row.id = 'row-' + (++rowIds);
      row.setAttribute('role', 'option');
      row.setAttribute('aria-selected', 'false');
      row.classList.toggle('odd', rowIds % 2 === 1); // for "every other row shaded"
    }
    const r = row.querySelector('.reply');
    if (!r || r.textContent.charAt(0) !== '↪') return;
    const name = r.textContent.replace(/^↪\s*@?/, '');
    r.textContent = '↳ ';
    r.appendChild(h('bdi', null, name));
  }
  new MutationObserver(recs => {
    for (const rec of recs) for (const n of rec.addedNodes) if (n.nodeType === 1 && n.classList.contains('msg')) decorate(n);
    updateEmptySoon();
  }).observe(list, { childList: true });

  // ---------------------------------------------------------------- views: All / Mentions / Events
  let view = 'all';
  const unread = { mentions: 0, events: 0 };
  const viewsEl = $('views');
  const inView = (m, v) => (v === 'mentions' ? chat.isHl(m) : v === 'events' ? !!(m.event && prefs.events) : true);
  // The chips are updated in place, never rebuilt: a chip keeps its focus, and a press on it is not
  // lost when a counter changes between press and release. The counters sit on the corner of a chip
  // (css/dock.css), so they never push the others aside.
  function drawViews() {
    if (unseenPage()) return;
    const as = (chat.filters && chat.filters.antispam) || {};
    // Nothing to filter yet (no channels, never connected): no chips.
    const any = ready && (hasChannels() || hasRows());
    const chip = (key, on, title) => {
      let b = Array.from(viewsEl.children).find(x => x.dataset.key === key);
      if (!on) { if (b) b.remove(); return null; }
      if (!b) {
        b = h('button', 'chip');
        b.type = 'button';
        b.dataset.key = key;
        // In the order of the calls below.
        const order = ['all', 'mentions', 'events', 'gap', 'feat', 'combo'];
        viewsEl.insertBefore(b, Array.from(viewsEl.children).find(x => order.indexOf(x.dataset.key) > order.indexOf(key)) || null);
      }
      if (title) b.title = title;
      return b;
    };
    for (const v of ['all', 'mentions', 'events']) {
      const b = chip(v, any && (v !== 'events' || prefs.events), v === 'all' ? '' : t('dock.view.' + v + 'Hint'));
      if (!b) continue;
      if (!b.firstChild) { b.dataset.view = v; b.appendChild(h('span')); }
      const name = t('dock.view.' + v);
      if (b.firstChild.textContent !== name) b.firstChild.textContent = name;
      b.setAttribute('aria-pressed', String(view === v));
      const c = view === v ? 0 : unread[v] || 0;
      const text = c > 99 ? '99+' : String(c);
      let s = b.querySelector('.count');
      if (!c) { if (s) s.remove(); continue; }
      if (!s) b.appendChild(s = h('span', 'count'));
      if (s.textContent !== text) s.textContent = text;
      s.setAttribute('aria-label', tn('dock.view.unread', c));
    }
    // Two switches at the end of the row, for what stands above the messages.
    const gap = Array.from(viewsEl.children).find(x => x.dataset.key === 'gap');
    if (!any) { if (gap) gap.remove(); } else if (!gap) {
      const g = h('span', 'views-gap');
      g.dataset.key = 'gap';
      viewsEl.appendChild(g);
    }
    const option = (key, on, pressed, title, fill) => {
      const b = chip(key, any && on, title);
      if (!b) return;
      if (!b.firstChild) { b.dataset.opt = key; b.classList.add('chip-opt', 'chip-' + key); fill(b); }
      b.setAttribute('aria-pressed', String(pressed));
      b.setAttribute('aria-label', title);
    };
    // The spotlighted message: shown above the chat or not (the spotlight itself is not touched).
    option('feat', featureOn(), prefs.showFeatured, t(prefs.showFeatured ? 'dock.feat.on' : 'dock.feat.off'), b => b.appendChild(icon('screen', 14)));
    // Repeats as a combo ×N above the messages, like on stream: one press on or off. Shown when
    // the stream folds repeats at all (Settings → Spam).
    const on = as.comboDock === true;
    option('combo', ['count', 'row', 'hide'].includes(as.combo), on, t(on ? 'dock.combo.on' : 'dock.combo.off'), b => b.appendChild(h('span', null, '×N')));
  }
  async function toggleCombo() {
    const as = (chat.filters && chat.filters.antispam) || {};
    const r = await Api.post('/api/filters', { filters: { antispam: { comboDock: as.comboDock !== true } } });
    if (r && r.ok === false) Api.toast(r.error || t('common.error.generic'), { kind: 'error' });
  }
  async function toggleShowFeatured() {
    const r = await Api.post('/api/prefs', { dock: { showFeatured: !prefs.showFeatured } });
    if (r && r.ok === false) Api.toast(r.error || t('common.error.generic'), { kind: 'error' });
  }
  function setView(v) {
    if (v === view) return;
    view = v;
    if (unread[v]) unread[v] = 0;
    chat.toggleClass('view-mentions', v === 'mentions');
    chat.toggleClass('view-events', v === 'events');
    clearSel();
    drawViews();
    follow = true;
    syncStuck();
    chat.toBottom();
    updateEmpty();
  }
  viewsEl.addEventListener('click', e => {
    const b = e.target.closest('.chip');
    if (!b) return;
    if (b.dataset.opt === 'combo') toggleCombo();
    else if (b.dataset.opt === 'feat') toggleShowFeatured();
    else setView(b.dataset.view);
  });
  function resetCounters() { unread.mentions = 0; unread.events = 0; drawViews(); }

  // Up to when everything is known: the newest message, or the last time the whole chat was sent.
  let newestTs = 0, initAt = 0, knownTs = 0;
  function onAdd(m, live) {
    const ts = m.ts || 0;
    newestTs = Math.max(newestTs, ts);
    if (live && unsent.length) gotThrough(m);
    // Hidden here (spam, a command): nothing to count, the views would not show it either. From the
    // history only what was missed while the connection was down counts.
    if (!ready || (!live && ts <= knownTs) || !chat.allowed(m)) return;
    let changed = false;
    if (view !== 'mentions' && chat.isHl(m)) { unread.mentions++; changed = true; }
    if (view !== 'events' && m.event && prefs.events) { unread.events++; changed = true; }
    if (changed) drawViews();
    if (!live || !inView(m, view)) return;
    sayNew(m);
    // Holding still (reading, pointing at a row, a menu): count what arrives below.
    syncStuck();
    if (!chat.scroll.stuck) unseen++;
  }

  // ---------------------------------------------------------------- scrolling
  // follow: the person wants the newest in view (false: they scrolled up to read). The list holds
  // still while they read, while they point at rows (chat-core keeps the row under the pointer
  // exactly in place), while a menu is open and while a row is selected with the keyboard. When
  // the chat follows, a pointer that rests lets it go on after a while: 4 s over the messages,
  // longer over the buttons of a row (someone who makes up their mind there must not lose them).
  // The buttons are taken away first, so nobody else's come under the pointer. Following again
  // is one short glide to the newest.
  const REST = 4000, REST_ON_BUTTON = 30000;
  // Rows that moved so shortly before a press: the press may have been meant for another row.
  const JUST_MOVED = 400;
  let follow = true;
  let hoverHold = false, hoverTimer = 0;
  let menuOpen = false;
  let selRow = null;
  let unseen = 0;
  let unreadOn = false;
  let pressing = false;
  const held = () => hoverHold || menuOpen || !!selRow;
  function syncStuck() { chat.scroll.stuck = follow && !held(); }
  function release() {
    if (!follow || held()) { syncStuck(); return; }
    dropTools();
    chat.catchUp();
  }
  function rest(ms) {
    clearTimeout(hoverTimer);
    hoverTimer = setTimeout(() => {
      if (pressing) { rest(REST); return; }
      hoverHold = false;
      tools.classList.remove('at');
      if (!held()) release();
    }, ms);
  }
  list.addEventListener('pointerdown', () => { pressing = true; }, { passive: true });
  for (const ev of ['pointerup', 'pointercancel']) window.addEventListener(ev, () => { pressing = false; }, { passive: true });
  // Rows moving under a resting pointer make mouse events too: only a new position counts.
  let atX = -1, atY = -1;
  list.addEventListener('mousemove', e => {
    if (e.clientX === atX && e.clientY === atY) return;
    atX = e.clientX;
    atY = e.clientY;
    hoverHold = true;
    rest(tools.contains(e.target) ? REST_ON_BUTTON : REST);
    const row = e.target.closest && e.target.closest('.msg');
    if (row && row.parentNode === list && !menuOpen) {
      if (selRow && selRow !== row) clearSel(true);
      if (!selRow) chat.scroll.anchor(row);
      if (!leaving(row) && tools.parentNode !== row) placeTools(row);
    }
    // By the pointer's own movement, not by :hover: that one is lost for a frame when something
    // opens above the chat, and the buttons would blink under the pointer.
    tools.classList.toggle('at', !!row && tools.parentNode === row);
    syncStuck();
  });
  list.addEventListener('mouseleave', () => {
    clearTimeout(hoverTimer);
    tools.classList.remove('at');
    hoverHold = false;
    atX = atY = -1;
    if (held()) return;
    dropTools();
    release();
  });
  function setUnread(on) {
    if (!on) unseen = 0;
    unreadOn = !!on;
    drawJump();
  }
  function drawJump() {
    if (unseenPage()) return;
    const show = unreadOn && (unseen > 0 || !follow);
    jump.hidden = !show;
    if (!show) return;
    // The number changes with every message: only the text, or a press on the button would be lost.
    if (!jump.firstChild) jump.append(h('span'), icon('arrow-down', 16));
    jump.firstChild.textContent = unseen ? tn('dock.jumpN', unseen) : t('dock.jump');
  }
  jump.addEventListener('click', () => {
    follow = true;
    hoverHold = false;
    clearSel();
    release();
  });

  // ---------------------------------------------------------------- statuses, top bar
  const pfEl = $('pf');
  const pop = $('pf-pop');
  let popFor = '';
  const isApp = s => s.key.indexOf('app:') === 0;
  function setStatusRow(s, initial) {
    if (!s || typeof s.key !== 'string') return;
    const was = statuses.get(s.key);
    statuses.set(s.key, s);
    const bad = x => x && x.state === 'error';
    if (!bad(s)) badSince.delete(s.key);
    else if (!bad(was) || !badSince.has(s.key)) badSince.set(s.key, initial && s.updated ? Math.min(Date.now(), s.updated) : Date.now());
  }
  const channelStatuses = p => Array.from(statuses.values()).filter(s => s.platform === p && !isApp(s));
  const hasChannels = () => Array.from(statuses.values()).some(s => PLAT.includes(s.platform) && !isApp(s));
  function stateOf(rows) {
    if (rows.some(s => s.state === 'ok' && s.key.indexOf('bad:') !== 0)) return 'ok';
    if (rows.some(s => s.state === 'error')) return 'error';
    if (rows.some(s => s.state === 'wait')) return 'wait';
    return 'connecting';
  }
  // A channel's id for sending: the login (Twitch) or slug (Kick) from the status key.
  const chanOf = s => (s.platform === 'youtube' ? String(s.channel || '') : s.key.split(':').slice(1).join(':').toLowerCase());

  function drawStatus() {
    if (unseenPage()) return;
    const focused = document.activeElement && pfEl.contains(document.activeElement) ? document.activeElement.dataset.p : '';
    pfEl.textContent = '';
    for (const p of PLAT) {
      const rows = channelStatuses(p);
      if (!rows.length) continue;
      const st = stateOf(rows);
      const b = h('button', 'pf-btn st-' + st);
      b.type = 'button';
      b.dataset.p = p;
      b.setAttribute('aria-haspopup', 'dialog');
      b.setAttribute('aria-expanded', String(popFor === p && !pop.hidden));
      const label = t('dock.status.pfLabel', { platform: pname(p), state: t('common.state.' + st) });
      b.setAttribute('aria-label', label);
      b.title = label;
      b.appendChild(Icons.platform(p, { size: 16, label: false }));
      b.appendChild(h('span', 'pf-dot'));
      pfEl.appendChild(b);
      if (focused === p) b.focus({ preventScroll: true });
    }
    // Offline: the last known states, greyed out (the notice says why).
    pfEl.classList.toggle('stale', !online);
    if (!pop.hidden && popFor) fillPop(popFor);
  }

  function fillPop(p) {
    const rows = channelStatuses(p);
    if (!rows.length) { closePop(); return; }
    pop.textContent = '';
    pop.setAttribute('aria-label', pname(p));
    const head = h('div', 'pop-head');
    head.appendChild(Icons.platform(p, { size: 18, label: false }));
    head.appendChild(h('span', 'pop-title', pname(p)));
    pop.appendChild(head);
    for (const s of rows) {
      const it = h('div', 'pop-ch st-' + (s.state || 'connecting'));
      const line = h('div', 'pop-line');
      line.appendChild(h('span', 'pop-dot'));
      line.appendChild(h('span', 'pop-name', s.channel || pname(p)));
      it.appendChild(line);
      if (s.text) it.appendChild(h('div', 'pop-text', s.text));
      if (s.detail) it.appendChild(h('div', 'pop-detail', s.detail));
      for (const st of Array.isArray(s.streams) ? s.streams : []) {
        const sl = h('div', 'pop-stream');
        sl.appendChild(h('span', 'pop-stream-title', st.title || ''));
        if (st.text) sl.appendChild(h('span', 'pop-stream-state', st.text));
        it.appendChild(sl);
      }
      pop.appendChild(it);
    }
    const acts = h('div', 'pop-actions');
    const find = h('button', 'btn small');
    find.type = 'button';
    find.appendChild(icon('refresh', 16));
    find.appendChild(h('span', null, t('dock.status.refresh')));
    find.addEventListener('click', () => { closePop(true); refreshNow(); });
    const edit = h('button', 'btn ghost small', t('dock.status.edit'));
    edit.type = 'button';
    edit.addEventListener('click', () => { closePop(false); openSettings('channels'); });
    acts.append(find, edit);
    pop.appendChild(acts);
  }
  function openPop(p, anchor) {
    popFor = p;
    fillPop(p);
    pop.hidden = false;
    const r = anchor.getBoundingClientRect();
    const vw = root.clientWidth;
    const w = pop.offsetWidth;
    pop.style.left = Math.max(8, Math.min(r.left - 4, vw - w - 8)) + 'px';
    pop.style.top = (r.bottom + 6) + 'px';
    for (const b of pfEl.querySelectorAll('.pf-btn')) b.setAttribute('aria-expanded', String(b.dataset.p === p));
  }
  function closePop(focusBack) {
    if (pop.hidden) return;
    const p = popFor;
    pop.hidden = true;
    popFor = '';
    for (const b of pfEl.querySelectorAll('.pf-btn')) b.setAttribute('aria-expanded', 'false');
    if (focusBack) { const b = pfEl.querySelector('[data-p="' + p + '"]'); if (b) b.focus(); }
  }
  pfEl.addEventListener('click', e => {
    const b = e.target.closest('.pf-btn');
    if (!b) return;
    if (!pop.hidden && popFor === b.dataset.p) closePop(false); else openPop(b.dataset.p, b);
  });
  // Keyboard focus opens the details too (a pointer click is handled above).
  pfEl.addEventListener('focusin', e => {
    const b = e.target.closest('.pf-btn');
    if (b && b.matches(':focus-visible') && popFor !== b.dataset.p) openPop(b.dataset.p, b);
  });
  pfEl.addEventListener('focusout', e => { if (!pop.contains(e.relatedTarget) && !pfEl.contains(e.relatedTarget)) closePop(false); });
  pop.addEventListener('focusout', e => { if (!pop.contains(e.relatedTarget) && !pfEl.contains(e.relatedTarget)) closePop(false); });
  document.addEventListener('pointerdown', e => { if (!pop.hidden && !pop.contains(e.target) && !pfEl.contains(e.target)) closePop(false); }, true);
  window.addEventListener('resize', () => closePop(false));
  pop.addEventListener('keydown', e => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closePop(true); } });
  pfEl.addEventListener('keydown', e => {
    if (e.key === 'Escape' && !pop.hidden) { e.preventDefault(); e.stopPropagation(); closePop(false); }
    if (e.key === 'ArrowDown' && !pop.hidden) { const f = pop.querySelector('button'); if (f) { e.preventDefault(); f.focus(); } }
  });

  function call(path, body, okText) {
    return Api.post(path, body).then(r => {
      if (!r || r.ok === false) Api.toast((r && r.error) || t('common.error.generic'), { kind: 'error' });
      else if (okText) Api.toast(okText, { kind: 'ok' });
      return r;
    });
  }
  function refreshNow() { return call('/api/refresh', {}, t('dock.toast.refresh')); }

  // Actions: more (test, clear, raw view, report) and settings
  // The chat window on top of the screen: {available, running, edit} from the engine.
  let desk = { available: false, running: false, edit: false };
  const btnMore = $('btn-more'), btnSettings = $('btn-settings');
  btnMore.appendChild(icon('more'));
  btnSettings.appendChild(icon('gear'));
  if (raw) $('raw').hidden = false;
  // Viewers see the test and the clearing: ask first (one tap on the toast).
  const askTest = () => {
    Api.toast(t('dock.confirm.test'), { duration: 8000, action: { label: t('dock.confirm.testGo'), run: () => call('/api/test', {}, t('dock.toast.testSent')) } });
  };
  btnMore.addEventListener('click', () => openMenu(btnMore, moreItems(), { label: t('dock.btn.more') }));
  const moreItems = () => {
    const rawUrl = () => { const u = new URLSearchParams(location.search); if (raw) u.delete('raw'); else u.set('raw', '1'); const s = u.toString(); return location.pathname + (s ? '?' + s : ''); };
    // The chat on top of the screen (a window of its own, see Settings → Chat on stream): shown,
    // arranged and taken off right from here.
    const deskItems = !desk.available ? [] : desk.running
      ? [{ label: t(desk.edit ? 'dock.more.deskDone' : 'dock.more.deskMove'), icon: desk.edit ? 'check' : 'drag', run: () => call('/api/desk', { edit: !desk.edit }) },
        { label: t('dock.more.deskHide'), icon: 'close', run: () => call('/api/desk', { show: false }) }, '-']
      : [{ label: t('dock.more.deskShow'), icon: 'screen', hint: t('dock.more.deskHint'), run: () => call('/api/desk', { show: true }) }, '-'];
    return deskItems.concat([
      { label: t('dock.more.looks'), icon: 'sliders', hint: t('dock.more.looksHint'), run: () => openSettings('dockprefs') },
      { label: t('dock.btn.test'), icon: 'test', hint: t('dock.btn.testHint'), run: askTest },
      { label: t('dock.more.clear'), icon: 'broom', hint: t('dock.more.clearHint'), run: () => {
        Api.toast(t('dock.confirm.clear'), { duration: 8000, action: { label: t('dock.confirm.clearGo'), run: () => call('/api/clear', {}, t('dock.toast.cleared')) } });
      } },
      { label: t('dock.more.raw'), checked: raw, hint: t('dock.more.rawHint'), run: () => { location.href = rawUrl(); } },
      '-',
      { label: t('dock.more.report'), icon: 'download', hint: t('dock.more.reportHint'), run: sendReport },
    ]);
  };
  btnSettings.addEventListener('click', () => openSettings(''));
  function sendReport() {
    Api.toast(t('dock.toast.reportBusy'), { duration: 60000 });
    return Api.post('/api/report', {}).then(r => {
      if (r && r.ok !== false) Api.toast(t('dock.toast.report', { file: String(r.file || '').split(/[\\/]/).pop() }), { kind: 'ok', duration: 12000 });
      else Api.toast((r && r.error) || t('dock.toast.reportFail'), { kind: 'error' });
    });
  }

  // ---------------------------------------------------------------- notice strip
  // One line, one action, the most important problem first. Dismissed notices stay away until
  // their text changes.
  const noticeEl = $('notice');
  const dismissed = new Set();
  let noticeKey = '';
  let noticeTimer = 0;
  function notices() {
    const out = [];
    const now = Date.now();
    let next = Infinity;
    if (!online && ready && hasRows()) out.push({ key: 'offline', kind: 'danger', icon: 'plug', text: t('common.offline') });
    if (!online) return { out, next };
    if (ready && !hasChannels() && hasRows()) {
      out.push({ key: 'nochannels', kind: 'info', icon: 'plug', text: t('dock.notice.noChannels'), action: [t('dock.notice.setup'), () => openSettings('channels')], close: true });
    }
    // Problems with channels: errors that last longer than a few seconds.
    const errs = [];
    for (const s of statuses.values()) {
      if (isApp(s) || s.state !== 'error') continue;
      const wait = (badSince.get(s.key) || now) + FLAP - now;
      if (wait <= 0) errs.push(s); else next = Math.min(next, wait);
    }
    for (const s of errs) {
      const p = PLAT.includes(s.platform) ? s.platform : '';
      const whoText = p ? (s.channel || pname(p)) : (s.channel || t('common.app.name'));
      out.push({ key: 'st:' + s.key + ':' + s.text, kind: 'danger', icon: 'alert', p, text: t('dock.notice.problem', { who: whoText, text: s.text || '' }),
        title: s.detail || '', action: p ? [t('dock.notice.details'), () => { const b = pfEl.querySelector('[data-p="' + p + '"]'); if (b) openPop(p, b); }] : null, close: true });
    }
    // Live, but no broadcast was found (needs app.streaming from the host).
    if (app.streaming === true && hasChannels()) {
      const rows = PLAT.reduce((a, p) => a.concat(channelStatuses(p)), []);
      if (!rows.some(s => s.state === 'ok')) {
        out.push({ key: 'notlive', kind: 'warn', icon: 'alert', text: t('dock.notice.notLive'), action: [t('dock.notice.findNow'), refreshNow], close: true });
      }
    }
    for (const s of statuses.values()) {
      if (!isApp(s) || (s.key === 'app:route' && s.state === 'ok') || !s.text) continue;
      out.push({ key: 'app:' + s.key + ':' + s.text, kind: s.state === 'error' ? 'danger' : 'warn', icon: 'info', text: s.text, title: s.detail || '', close: true });
    }
    const host = app.host || {};
    if (host.kind === 'obs' && app.sources === 0 && hasChannels()) {
      out.push(host.can_add_source
        ? { key: 'nosource', kind: 'info', icon: 'layers', text: t('dock.notice.noSource'), action: [t('dock.notice.addSource'), addSource], close: true }
        : { key: 'nosource', kind: 'info', icon: 'layers', text: t('dock.notice.noSourceManual'), close: true });
    }
    return { out, next };
  }
  function drawNotice() {
    clearTimeout(noticeTimer);
    if (unseenPage()) return;
    const { out, next } = notices();
    if (next < Infinity) noticeTimer = setTimeout(drawNotice, next + 50);
    const n = out.find(x => !dismissed.has(x.key));
    if (!n) {
      if (noticeKey) { noticeKey = ''; noticeEl.classList.remove('show'); later(() => { if (!noticeKey) noticeEl.textContent = ''; }, 200); }
      return;
    }
    const sameKey = n.key === noticeKey;
    noticeKey = n.key;
    const box = h('div', 'notice-box ' + n.kind);
    // A channel's problem carries the platform mark (its name is said to screen readers).
    box.appendChild(n.p ? Icons.platform(n.p, { size: 16 }) : icon(n.icon, 16));
    const tx = h('span', 'notice-text', n.text);
    tx.title = n.title ? n.text + '\n' + n.title : n.text;
    box.appendChild(tx);
    if (n.action) {
      const b = h('button', 'btn small notice-act', n.action[0]);
      b.type = 'button';
      b.addEventListener('click', n.action[1]);
      box.appendChild(b);
    }
    if (n.close) {
      const x = iconBtn('close', 'common.dismiss', 'notice-x');
      x.addEventListener('click', () => { dismissed.add(n.key); drawNotice(); });
      box.appendChild(x);
    }
    const focused = noticeEl.contains(document.activeElement);
    noticeEl.textContent = '';
    noticeEl.appendChild(box);
    if (!noticeEl.classList.contains('show')) noticeEl.classList.add('show');
    if (focused && sameKey) { const f = noticeEl.querySelector('button'); if (f) f.focus(); }
  }
  function addSource() {
    return Api.post('/api/host/add-source', {}).then(r => {
      if (!r || r.ok === false) return Api.toast((r && r.error) || t('common.error.generic'), { kind: 'error' });
      Api.toast(t('dock.toast.sourceAdded'), { kind: 'ok' });
    });
  }

  // ---------------------------------------------------------------- empty states
  const emptyEl = $('empty');
  let emptyKey = null; // what is shown now; null: draw it again in any case
  let emptyQueued = false;
  function hasRows(v) {
    const vv = v || 'all';
    const base = '.msg:not(.out):not(.deleted)' + (vv === 'all' ? ':not(.past)' : '') + (prefs.deleted ? '' : ':not(.gone)');
    return !!list.querySelector(vv === 'mentions' ? base + '.hl' : vv === 'events' ? base + '.event' : base);
  }
  // OBS starts slowly next to a game: "does not answer" is said only when the first answer is really late.
  const PATIENCE = 6000;
  const patience = Date.now() + PATIENCE;
  setTimeout(() => updateEmpty(), PATIENCE + 50);
  function updateEmptySoon() {
    if (emptyQueued || unseenPage()) return;
    emptyQueued = true;
    later(() => { emptyQueued = false; updateEmpty(); }, 60);
  }
  function updateEmpty() {
    if (unseenPage()) return;
    let st = null;
    if (!ready) st = !online && patience < Date.now() ? 'offline' : 'loading';
    else if (!hasRows() && !online) st = 'offline';
    else if (!hasChannels() && !hasRows()) st = 'nochannels';
    else if (view !== 'all' && !hasRows(view)) st = view === 'mentions' ? (chat.hlOn ? 'mentions' : 'mentionsOff') : 'events';
    else if (!hasRows()) st = 'waiting';
    const key = st ? st + '|' + I18n.lang : '';
    // The notice strip may repeat what the empty state says: keep them in step.
    if (key === emptyKey) return;
    emptyKey = key;
    drawViews();
    emptyEl.hidden = !st;
    emptyEl.classList.toggle('wait', st === 'loading');
    emptyEl.textContent = '';
    if (!st) return;
    if (st === 'loading') {
      for (let i = 0; i < 6; i++) emptyEl.appendChild(h('span', 'dock-wait-row')).append(h('i', 'skeleton'), h('i', 'skeleton'));
      return;
    }
    const add = (ic, title, text, btn) => {
      const box = h('div', 'empty');
      box.appendChild(icon(ic, 22));
      if (title) box.appendChild(h('p', 'title', title));
      if (text) box.appendChild(h('p', null, text));
      if (btn) {
        const b = h('button', 'btn ' + (btn[2] || ''), btn[0]);
        b.type = 'button';
        b.addEventListener('click', btn[1]);
        box.appendChild(b);
      }
      emptyEl.appendChild(box);
    };
    if (st === 'offline') add('plug', t('dock.empty.offline.title'), t('dock.empty.offline.text'));
    else if (st === 'nochannels') add('message', t('dock.empty.noChannels.title'), t('dock.empty.noChannels.text'), [t('dock.empty.noChannels.btn'), () => openSettings('channels'), 'primary']);
    else if (st === 'waiting') add('message', t('dock.empty.waiting.title'), t('dock.empty.waiting.text'));
    else if (st === 'mentions') add('at', '', t('dock.empty.mentions'));
    else if (st === 'mentionsOff') add('at', '', t('dock.empty.mentionsOff'), [t('dock.empty.mentionsSettings'), () => openSettings('mentions')]);
    else if (st === 'events') add('star', '', t('dock.empty.events'));
    drawNotice();
  }

  // ---------------------------------------------------------------- accounts: who may write and moderate
  const accOf = p => { const a = accounts && accounts[p]; return a && typeof a === 'object' ? a : null; };
  const rights = (p, ch) => {
    const a = accOf(p);
    if (!a || a.state !== 'in' || !a.channels || typeof a.channels !== 'object') return null;
    const r = a.channels[String(ch || '').toLowerCase()] || a.channels[ch];
    return r && typeof r === 'object' ? r : null;
  };
  const canSend = (p, ch) => { const r = rights(p, ch); return !!(r && r.send); };
  const canMod = (p, ch) => { const r = rights(p, ch); return !!(r && r.moderate); };
  // Connected channels this account can write to.
  function targets() {
    const out = [];
    const seen = new Set();
    for (const s of statuses.values()) {
      if (isApp(s) || !PLAT.includes(s.platform) || s.key.indexOf('bad:') === 0) continue;
      const ch = chanOf(s);
      const k = s.platform + ':' + ch;
      if (!ch || seen.has(k) || !canSend(s.platform, ch)) continue;
      seen.add(k);
      out.push({ p: s.platform, ch, label: s.channel || ch });
    }
    return out;
  }

  // ---------------------------------------------------------------- row toolbar and menus
  // The quick bar on a row (hover, focus): the buttons chosen in Settings → Your chat (fixed order,
  // moderation ones only where the account may moderate) and "⋯" for the full menu, which the right
  // mouse button opens as well. Ban asks
  // inline: the button turns into a red "Ban?" for 3 s and needs a second click.
  const QB = [['qbFeature', 'screen'], ['qbReply', 'reply'], ['qbDelete', 'trash'], ['qbTimeout', 'clock'], ['qbBan', 'ban'], ['qbHistory', 'message']];
  const tools = h('div', 'row-tools');
  tools.setAttribute('role', 'toolbar');
  const qb = {};
  for (const [k, ic] of QB) { qb[k] = h('button', 'btn ghost icon small'); qb[k].type = 'button'; qb[k].dataset.qb = k; qb[k].appendChild(icon(ic, 16)); }
  const toolMore = iconBtn('more', 'dock.tools.more');
  toolMore.setAttribute('aria-haspopup', 'menu');
  for (const [k] of QB) tools.appendChild(qb[k]);
  tools.appendChild(toolMore);
  const toolFeature = qb.qbFeature, toolBan = qb.qbBan;
  function labelBtn(b, text) { b.title = text; b.setAttribute('aria-label', text); }

  const leaving = el => el.classList.contains('out') || el.classList.contains('deleted');
  const shown = el => el && el.parentNode === list && !leaving(el) && el.offsetParent !== null;
  const rowMsg = row => (row && row.dataset ? chat.message(row.dataset.id) : null);
  const toolsRow = () => (tools.parentNode && tools.parentNode.parentNode === list ? tools.parentNode : null);

  // People and rights
  const nameKey = s => String(s || '').trim().toLowerCase().replace(/^@+/, '');
  const sameUser = (a, b) => !!(a && b && a.user && b.user && a.platform === b.platform &&
    (a.user.id && b.user.id ? String(a.user.id) === String(b.user.id) : !!nameKey(a.user.name) && nameKey(a.user.name) === nameKey(b.user.name)));
  const userSel = m => (m && m.user && (m.user.id || m.user.name)
    ? Object.assign({ platform: m.platform }, m.user.id ? { userId: String(m.user.id) } : {}, m.user.name ? { name: String(m.user.name) } : {}) : null);
  const modOk = m => !!m && !m.test && !m.sample && canMod(m.platform, m.channel);
  const hasId = m => !!(m && m.user && m.user.id);
  // Was this person banned or timed out in this channel, as far as the dock knows (from the reasons on
  // their messages)? Then "Unban" is offered as well. "Ban" always is: nothing tells the dock that
  // a ban was lifted.
  const punished = m => chat.store.some(x => x.deleted && (x.deleted.type === 'ban' || x.deleted.type === 'timeout') &&
    x.channel === m.channel && sameUser(x, m));
  function canReply(m) { return !!m && !m.deleted && !m.event && !m.test && composerOn && canSend(m.platform, m.channel); }
  // "For 15 s": the time set in Chat on stream (15 when that is "until removed").
  const featSec = () => { const n = Number(styleLook.featuredSec); return Number.isFinite(n) && n > 0 ? Math.round(n) : 15; };
  const featDefault = () => (prefs.featureKeep ? 0 : featSec());
  const featureOn = () => styleLook.featuredOn !== false;
  // The style in use has this card switched off, so viewers would see nothing.
  const styleWithoutCard = () => styleLook.featured === 'off' || !!(styleLook.design && styleLook.design.spot && styleLook.design.spot.on === false);

  // The quick bar's buttons for this message (texts too: the timeout length is a preference). While
  // it stays with the same message no button comes or goes (the others would slide under the
  // pointer): one that is not possible any more is greyed out. fresh: build it anew all the same.
  const isFeatured = m => { const f = chat.featured; return !!(f.current && f.current.id === m.id); };
  function placeTools(row, fresh) {
    if (!row || !row.dataset || !row.dataset.id) return;
    const m = chat.message(row.dataset.id);
    if (!m) return;
    const prev = tools.parentNode;
    const same = !fresh && !!prev && tools.dataset.id === m.id;
    if (prev && prev !== row) prev.classList.remove('has-tools');
    if (!same) disarmBan();
    tools.dataset.id = m.id;
    const mod = modOk(m) && hasId(m);
    const onNow = isFeatured(m);
    const show = (b, can, text) => {
      if (!same) b.hidden = !can;
      b.setAttribute('aria-disabled', String(!can));
      if (!(banArm && banArm.btn === b)) labelBtn(b, text);
    };
    show(toolFeature, prefs.qbFeature && !m.deleted && featureOn() && !styleWithoutCard(),
      t(onNow ? 'dock.tools.unfeature' : prefs.featureKeep ? 'dock.tools.featureKeep' : 'dock.tools.featureFor', { n: featSec() }));
    toolFeature.classList.toggle('on', onNow);
    show(qb.qbReply, prefs.qbReply && canReply(m), t('dock.tools.reply'));
    show(qb.qbDelete, prefs.qbDelete && modOk(m) && !m.deleted && !m.event, t('dock.mod.delete'));
    show(qb.qbTimeout, prefs.qbTimeout && mod, t('dock.tools.timeout', { time: duration(prefs.qbTimeoutSec) }));
    show(toolBan, prefs.qbBan && mod, t('dock.tools.ban', { name: who(m) }));
    show(qb.qbHistory, prefs.qbHistory && !!userSel(m), t('dock.menu.history'));
    show(toolMore, prefs.qbMore, t('dock.tools.more'));
    tools.classList.toggle('none', !tools.querySelector('.btn:not([hidden])'));
    tools.setAttribute('aria-label', t('dock.tools.aria', { name: who(m) }));
    row.classList.add('has-tools');
    if (tools.parentNode !== row) row.appendChild(tools);
  }
  function dropTools() {
    const row = tools.parentNode;
    if (!row) return;
    disarmBan();
    // The focus stays in the chat, not lost with the button that had it.
    if (tools.contains(document.activeElement)) list.focus({ preventScroll: true });
    row.classList.remove('has-tools');
    tools.classList.remove('at');
    tools.remove();
  }
  // Rows were rebuilt or left: the selection and the quick bar move to the new row of the same
  // message, or end (a selection of a row that is gone would hold the chat still for good).
  function relink() {
    if (selRow && selRow.parentNode !== list) {
      const n = chat.row(selRow.dataset.id);
      if (n && shown(n)) { decorate(n); markSel(n); } else clearSel();
    }
    if (tools.parentNode && !toolsRow()) {
      const n = chat.row(tools.dataset.id);
      if (n && shown(n) && held()) placeTools(n); else dropTools();
    }
  }
  // What was under the pointer when the button went down. The click counts only for the same
  // message, and not when the rows moved a moment before (it was aimed at another one).
  let press = null;
  tools.addEventListener('pointerdown', () => {
    const m = rowMsg(toolsRow());
    press = m && { id: m.id, featured: isFeatured(m), moved: performance.now() - Math.max(chat.scroll.movedAt(toolsRow()), toolsRow()._since || 0) < JUST_MOVED };
  }, true);
  tools.addEventListener('click', e => {
    const b = e.target.closest && e.target.closest('button');
    const m = rowMsg(toolsRow());
    const p = e.detail ? press : null; // 0: the keyboard
    press = null;
    if (!b || !m || b.getAttribute('aria-disabled') === 'true') return;
    const k = b.dataset.qb;
    if (p && (p.id !== m.id || (p.moved && ['qbFeature', 'qbDelete', 'qbTimeout', 'qbBan'].includes(k)))) return;
    if (b === toolMore) {
      e.stopPropagation();
      if (menuOpen) { closeMenus(); return; }
      openRowMenu(toolsRow(), { el: toolMore });
    } else if (k === 'qbFeature') {
      if (isFeatured(m)) unfeature();
      else if (!(p && p.featured)) feature(m, false, featDefault()); // (its time ran out during the press: done)
    } else if (k === 'qbReply') startReply(m);
    else if (k === 'qbDelete') moderate('delete', m);
    else if (k === 'qbTimeout') moderate('timeout', m, prefs.qbTimeoutSec);
    else if (k === 'qbBan') confirmBan(toolBan, m, () => { if (toolsRow()) placeTools(toolsRow()); });
    else if (k === 'qbHistory') openHistory(m);
    // Done here: the chat need not wait for the pointer much longer.
    if (hoverHold && !(banArm && banArm.btn === b)) rest(REST);
  });

  // Ban, the inline way: first click arms ("Ban?", red, 3 s), the second one bans.
  let banArm = null; // { btn, timer, done }
  function confirmBan(btn, m, after) {
    if (banArm && banArm.btn === btn) { disarmBan(); moderate('ban', m).then(after); return; }
    disarmBan();
    const label = t('dock.tools.banConfirm', { name: who(m) });
    btn.classList.add('confirm');
    btn._kids = Array.from(btn.childNodes);
    btn.textContent = '';
    btn.appendChild(h('span', 'qb-confirm', t('dock.tools.banAsk')));
    labelBtn(btn, label);
    const bar = btn.closest('.row-tools');
    if (bar) bar.classList.add('armed');
    banArm = { btn, bar, timer: setTimeout(disarmBan, 3000) };
  }
  function disarmBan() {
    if (!banArm) return;
    const { btn, bar, timer } = banArm;
    banArm = null;
    clearTimeout(timer);
    btn.classList.remove('confirm');
    btn.textContent = '';
    for (const k of btn._kids || []) btn.appendChild(k);
    if (bar) bar.classList.remove('armed');
    if (btn === toolBan) { const m = rowMsg(toolsRow()); if (m) labelBtn(btn, t('dock.tools.ban', { name: who(m) })); }
    else if (btn._label) labelBtn(btn, btn._label);
  }

  // Keyboard: arrows move through the rows, Tab reaches the row's toolbar, Enter or Shift+F10 opens
  // its menu, Esc goes back to following the chat.
  function visibleRows() { return Array.from(list.children).filter(shown); }
  function markSel(row) {
    if (selRow && selRow !== row) { selRow.classList.remove('sel'); selRow.setAttribute('aria-selected', 'false'); }
    selRow = row;
    if (!row) { list.removeAttribute('aria-activedescendant'); return; }
    row.classList.add('sel');
    row.setAttribute('aria-selected', 'true');
    list.setAttribute('aria-activedescendant', row.id);
  }
  function select(row) {
    if (!row) return;
    markSel(row);
    chat.scroll.anchor(row);
    syncStuck();
    placeTools(row);
    row.scrollIntoView({ block: 'nearest' });
  }
  function clearSel(keepTools) {
    if (!selRow) return;
    markSel(null);
    if (!keepTools) dropTools();
    if (!held()) release();
  }
  list.addEventListener('keydown', e => {
    if (e.target !== list) return;
    const rows = visibleRows();
    if (!rows.length) return;
    const i = selRow ? rows.indexOf(selRow) : -1;
    let next = null;
    if (e.key === 'ArrowUp') next = rows[i < 0 ? rows.length - 1 : Math.max(0, i - 1)];
    else if (e.key === 'ArrowDown') next = i < 0 ? rows[rows.length - 1] : rows[i + 1] || null;
    else if (e.key === 'Home') next = rows[0];
    else if (e.key === 'End') next = rows[rows.length - 1];
    else if (e.key === 'Enter' && selRow) { e.preventDefault(); placeTools(selRow); openRowMenu(selRow, { el: selRow, keyboard: true }); return; }
    else if (e.key === 'Escape' && selRow) { e.preventDefault(); clearSel(); follow = true; release(); return; }
    else return;
    e.preventDefault();
    if (next) select(next);
    else if (e.key === 'ArrowDown') { clearSel(); follow = true; release(); }
  });
  document.addEventListener('focusin', e => { if (selRow && !list.contains(e.target) && !menuOpen && !(e.target.closest && e.target.closest('.menu'))) clearSel(); });
  document.addEventListener('mousemove', () => { if (selRow && !menuOpen && document.activeElement !== list && !list.contains(document.activeElement)) clearSel(true); }, { passive: true });

  // The row for Shift+F10 without a selection: the one with the toolbar if visible, else the lowest.
  function kbRow() {
    if (selRow && shown(selRow)) return selRow;
    const box = list.getBoundingClientRect();
    const seen = el => { const r = el.getBoundingClientRect(); return r.bottom > box.top + 4 && r.top < box.bottom - 4; };
    const cur = toolsRow();
    if (cur && shown(cur) && seen(cur)) return cur;
    for (let el = list.lastElementChild; el; el = el.previousElementSibling) if (shown(el) && seen(el)) return el;
    return null;
  }
  window.addEventListener('keydown', e => {
    if (menuOpen || settingsOpen() || histOpen()) return;
    if (e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) {
      const a = document.activeElement;
      if (a && a !== document.body && a !== root && !list.contains(a)) return;
      const row = kbRow();
      if (row) { e.preventDefault(); placeTools(row); openRowMenu(row, { el: row, keyboard: true }); }
    }
  });
  // Right click on a message: the menu at the pointer. With text selected in it: the browser's menu (copy).
  document.addEventListener('contextmenu', e => {
    const row = e.target && e.target.closest ? e.target.closest('.msg') : null;
    if (!row || row.parentNode !== list || leaving(row)) return;
    const sel = getSelection();
    if (sel && !sel.isCollapsed && row.contains(sel.anchorNode)) return;
    e.preventDefault();
    closeMenus();
    placeTools(row);
    openRowMenu(row, { x: e.clientX, y: e.clientY });
  });
  // Elsewhere: the same as "⋯".
  Api.rightClicks(found => (found ? [] : moreItems()));
  // Long press (touch screens).
  let pressTimer = 0, pressAt = null;
  list.addEventListener('pointerdown', e => {
    if (e.pointerType !== 'touch') return;
    const row = e.target.closest && e.target.closest('.msg');
    if (!row || row.parentNode !== list) return;
    pressAt = [e.clientX, e.clientY];
    clearTimeout(pressTimer);
    pressTimer = setTimeout(() => { placeTools(row); openRowMenu(row, { x: pressAt[0], y: pressAt[1] }); }, 550);
  });
  const cancelPress = e => { if (e && e.type === 'pointermove' && pressAt && Math.hypot(e.clientX - pressAt[0], e.clientY - pressAt[1]) < 10) return; clearTimeout(pressTimer); pressAt = null; };
  for (const ev of ['pointerup', 'pointercancel', 'pointermove']) list.addEventListener(ev, cancelPress, { passive: true });
  // Scrolling by the person closes the menu; the chat's own scrolling does not.
  list.addEventListener('wheel', () => { tools.classList.remove('at'); closeMenus(); }, { passive: true });

  // Every Api menu of the dock (top bar, composer): the chat holds still while it is open.
  function openMenu(anchor, items, opts) {
    menuOpen = true;
    syncStuck();
    anchor.classList.add('on');
    const api = Api.menu(anchor, items, Object.assign({}, opts, {
      onclose: () => {
        anchor.classList.remove('on');
        menuGone();
      },
    }));
    return api;
  }
  // A menu closed: the chat follows again once no menu is left (a submenu may open right after).
  function menuGone() {
    later(() => {
      if (document.querySelector('.menu') || (tmo && tmo.open)) return;
      menuOpen = false;
      if (!held()) release();
      Chat.tryReload();
    });
  }
  function closeMenus() { Api.closeMenu(); cmClose(false); }

  // ---------------------------------------------------------------- the compact context menu
  // Like a native context menu: 13 px, 28 px rows, submenus (▸). Mouse: a submenu opens on
  // hover (after a short pause) or click. Keyboard: arrows, Home/End, the first letter; → or
  // Enter opens a submenu, ← or Esc closes it, Esc closes the menu, Tab leaves it. A submenu that
  // fits on neither side of a narrow dock opens below its item, over the menu.
  // items: { label, icon?, run?, sub?: items, danger?, disabled?, title?, note? } | '-' | { heading, platform? }
  let cm = null; // { menus: [el…], anchor, onclose, back }
  function cmBuild(items, level) {
    const el = h('div', 'menu cmenu');
    el.setAttribute('role', 'menu');
    el._level = level;
    const btns = [];
    // No separator first, last or twice in a row.
    const clean = [];
    for (const it of items) {
      if (!it) continue;
      if (it === '-' && (!clean.length || clean[clean.length - 1] === '-')) continue;
      clean.push(it);
    }
    while (clean[clean.length - 1] === '-') clean.pop();
    const icons = clean.some(it => it.icon);
    for (const it of clean) {
      if (it === '-') { const s = h('div', 'menu-sep'); s.setAttribute('role', 'separator'); el.appendChild(s); continue; }
      if (it.heading) {
        const hd = h('div', 'cm-head');
        if (it.platform) hd.appendChild(Icons.platform(it.platform, { size: 14 }));
        hd.appendChild(h('span', 'cm-head-text', it.heading));
        el.appendChild(hd);
        continue;
      }
      const b = h('button', 'menu-item' + (it.danger ? ' danger' : '') + (it.note ? ' cm-note' : ''));
      b.type = 'button';
      b.tabIndex = -1;
      b.setAttribute('role', 'menuitem');
      if (it.disabled) b.disabled = true;
      if (icons) b.appendChild(it.icon ? icon(it.icon, 16) : h('span', 'cm-ic'));
      b.appendChild(h('span', 'menu-text', it.label));
      if (it.title) b.title = it.title;
      if (it.sub) {
        b.setAttribute('aria-haspopup', 'menu');
        b.setAttribute('aria-expanded', 'false');
        const ch = icon('chevron-right', 14);
        ch.classList.add('cm-arrow');
        b.appendChild(ch);
      }
      b._item = it;
      b.addEventListener('click', () => cmActivate(b, true));
      b.addEventListener('mouseenter', () => {
        if (!b.disabled) b.focus({ preventScroll: true });
        cmHoverTo(b);
      });
      btns.push(b);
      el.appendChild(b);
    }
    el._btns = btns;
    el.addEventListener('mouseenter', () => { clearTimeout(cmTimer); });
    el.addEventListener('keydown', e => cmKey(e, el));
    return el;
  }
  let cmTimer = 0;
  function cmHoverTo(b) {
    clearTimeout(cmTimer);
    const level = b.parentNode._level;
    const open = cm && cm.menus[level + 1];
    if (open && open._from === b) return;
    cmTimer = setTimeout(() => {
      if (!cm || !b.isConnected) return;
      if (b._item.sub && !b.disabled) cmOpenSub(b, false);
      else cmCloseFrom(level + 1);
    }, b._item.sub ? 140 : 260);
  }
  function cmActivate(b, viaClick) {
    const it = b._item;
    if (!it || b.disabled) return;
    if (it.sub) { clearTimeout(cmTimer); cmOpenSub(b, !viaClick || !cm.menus[b.parentNode._level + 1]); return; }
    cmClose(!viaClick);
    if (typeof it.run === 'function') { try { it.run(); } catch (err) { console.error(err); } }
  }
  function cmLive(el) { return el._btns.filter(x => !x.disabled); }
  function cmFocus(el, i) { const l = cmLive(el); if (l.length) l[(i + l.length) % l.length].focus({ preventScroll: true }); }
  function cmKey(e, el) {
    const l = cmLive(el);
    const i = l.indexOf(document.activeElement);
    const k = e.key;
    let done = true;
    if (k === 'ArrowDown') cmFocus(el, i + 1);
    else if (k === 'ArrowUp') cmFocus(el, i < 0 ? -1 : i - 1);
    else if (k === 'Home') cmFocus(el, 0);
    else if (k === 'End') cmFocus(el, -1);
    else if (k === 'ArrowRight') { const b = l[i]; if (b && b._item.sub) cmOpenSub(b, true); }
    else if (k === 'ArrowLeft' || k === 'Escape') {
      if (el._level > 0) { const from = el._from; cmCloseFrom(el._level); if (from) from.focus({ preventScroll: true }); }
      else if (k === 'Escape') cmClose(true);
    } else if (k === 'Enter' || k === ' ') { const b = l[i]; if (b) cmActivate(b, false); }
    else if (k === 'Tab') { cmClose(false); done = false; }
    else if (k.length === 1 && /\S/.test(k)) {
      const ch = k.toLowerCase();
      for (let n = 1; n <= l.length; n++) {
        const b = l[(i + n) % l.length];
        if ((b.textContent || '').trim().toLowerCase().startsWith(ch)) { b.focus({ preventScroll: true }); break; }
      }
    } else done = false;
    if (done) { e.preventDefault(); e.stopPropagation(); }
  }
  // Inside the window; `at` is a point ({x, y}) or an element ({el}).
  function cmPlace(el, at) {
    const vw = root.clientWidth, vh = root.clientHeight;
    const w = el.offsetWidth, hh = el.offsetHeight;
    let left, top;
    if (at.el) {
      const r = at.el.getBoundingClientRect();
      left = at.keyboard ? r.left + 12 : r.right - w;
      top = at.keyboard ? r.top + Math.min(r.height, 24) : r.bottom + 2;
      if (top + hh > vh - 8 && r.top - hh - 2 >= 8) top = r.top - hh - 2;
    } else {
      left = at.x + 1;
      top = at.y + 1;
      if (left + w > vw - 8) left = at.x - w - 1;
      if (top + hh > vh - 8) top = at.y - hh - 1;
    }
    el.style.left = Math.max(8, Math.min(left, vw - w - 8)) + 'px';
    el.style.top = Math.max(8, Math.min(top, vh - hh - 8)) + 'px';
  }
  function cmOpenSub(b, focusFirst) {
    const parent = b.parentNode;
    const level = parent._level;
    const cur = cm.menus[level + 1];
    if (cur && cur._from === b) { if (focusFirst) cmFocus(cur, 0); return; }
    cmCloseFrom(level + 1);
    const sub = cmBuild(b._item.sub, level + 1);
    sub._from = b;
    sub.classList.add('cm-sub');
    sub.setAttribute('aria-label', b._item.label);
    document.body.appendChild(sub);
    cm.menus.push(sub);
    b.setAttribute('aria-expanded', 'true');
    const vw = root.clientWidth, vh = root.clientHeight;
    const pr = parent.getBoundingClientRect(), r = b.getBoundingClientRect();
    const w = sub.offsetWidth, hh = sub.offsetHeight;
    let left, top = r.top - 5;
    if (pr.right - 3 + w <= vw - 8) left = pr.right - 3;
    else if (pr.left + 3 - w >= 8) left = pr.left + 3 - w;
    else { left = Math.min(pr.left + 28, vw - w - 8); top = r.bottom - 2; } // narrow: below the item
    sub.style.left = Math.max(8, left) + 'px';
    sub.style.top = Math.max(8, Math.min(top, vh - hh - 8)) + 'px';
    if (focusFirst) cmFocus(sub, 0);
  }
  function cmCloseFrom(level) {
    if (!cm) return;
    while (cm.menus.length > Math.max(1, level)) {
      const el = cm.menus.pop();
      if (el._from) el._from.setAttribute('aria-expanded', 'false');
      el.remove();
    }
  }
  function cmOutside(e) {
    if (!cm) return;
    if (cm.menus.some(m => m.contains(e.target))) return;
    if (cm.anchor && cm.anchor.contains && cm.anchor.contains(e.target) && cm.anchor !== selRow) return;
    cmClose(false);
  }
  const cmBlur = () => cmClose(false);
  // opts: { label, at: {x, y} | {el, keyboard?}, anchor?: element marked "on" while open, onclose? }
  function cmOpen(items, opts) {
    closeMenus();
    menuOpen = true;
    syncStuck();
    const el = cmBuild(items, 0);
    if (opts.label) el.setAttribute('aria-label', opts.label);
    document.body.appendChild(el);
    cm = { menus: [el], anchor: opts.anchor || null, onclose: opts.onclose, back: document.activeElement };
    if (cm.anchor) { cm.anchor.classList.add('on'); cm.anchor.setAttribute('aria-expanded', 'true'); }
    cmPlace(el, opts.at);
    document.addEventListener('pointerdown', cmOutside, true);
    window.addEventListener('blur', cmBlur);
    window.addEventListener('resize', cmBlur);
    cmFocus(el, 0);
    return el;
  }
  function cmClose(returnFocus) {
    if (!cm) return;
    const c = cm;
    cm = null;
    clearTimeout(cmTimer);
    for (const el of c.menus) el.remove();
    document.removeEventListener('pointerdown', cmOutside, true);
    window.removeEventListener('blur', cmBlur);
    window.removeEventListener('resize', cmBlur);
    if (c.anchor) { c.anchor.classList.remove('on'); c.anchor.setAttribute('aria-expanded', 'false'); }
    if (returnFocus && c.back && c.back.isConnected && c.back !== document.body) { try { c.back.focus({ preventScroll: true }); } catch (e) { /* gone */ } }
    if (typeof c.onclose === 'function') c.onclose();
    menuGone();
  }

  // ---------------------------------------------------------------- what can be done with a message
  function timeoutItems(m) {
    const out = [[60, 'dock.mod.t60'], [600, 'dock.mod.t600'], [3600, 'dock.mod.t3600'], [86400, 'dock.mod.t86400']]
      .map(([s, k]) => ({ label: t(k), run: () => moderate('timeout', m, s) }));
    out.push('-', { label: t('dock.mod.custom'), run: () => customTimeout(m) });
    return out;
  }
  function featureItems(m) {
    const f = chat.featured;
    if (m.deleted) return [];
    if (!featureOn()) return []; // turned off in Chat on stream: the feature is gone from the dock
    if (styleWithoutCard()) return [{ label: t('dock.menu.featureOff'), icon: 'screen', disabled: true, title: t('dock.menu.featureOffHint') }];
    if (f.current && f.current.id === m.id) return [{ label: t('dock.menu.unfeature'), icon: 'screen', run: unfeature }];
    // Profanity in "hide" mode: not in the chat on stream, but the card shows it with stars.
    const fx = chat.fx(m);
    const title = t(!m.event && fx && fx.hide ? 'dock.menu.featureStars' : 'dock.menu.featureHint');
    const sub = [
      { label: t('dock.menu.featureUntil'), run: () => feature(m, false, 0) },
      { label: t('dock.menu.featureFor', { n: featSec() }), run: () => feature(m, false, featSec()) },
    ];
    if (f.current) sub.push({ label: f.queue ? tn('dock.menu.queueN', f.queue) : t('dock.menu.queue'), run: () => feature(m, true, featDefault()) });
    return [{ label: t('dock.menu.feature'), icon: 'screen', title, sub }];
  }
  // authorOnly: the history panel (the per-message choices are in each message's menu).
  function hideItems(m, authorOnly) {
    const user = userSel(m);
    const bot = chat.isBot(m);
    const sub = [];
    if (authorOnly) { /* nothing per message */ } else if (m.hidden) sub.push({ label: t('dock.menu.unhide'), run: () => hide({ id: m.id }, true) });
    else if (!m.deleted && !bot) sub.push({ label: t('dock.menu.hide'), run: () => hide({ id: m.id }) });
    if (user) {
      if (m.hidden || bot) {
        sub.push({ label: t('dock.menu.unhideAuthor'), title: bot ? t('dock.menu.unhideForeverHint') : '',
          run: () => hide(Object.assign({}, user, { scope: bot ? 'forever' : 'session' }), true) });
      } else {
        sub.push({ label: t('dock.menu.hideSession'), title: t('dock.menu.hideSessionHint'), run: () => hide(Object.assign({}, user, { scope: 'session' })) });
        sub.push({ label: t('dock.menu.hideForever'), title: t('dock.menu.hideForeverHint'), run: () => hide(Object.assign({}, user, { scope: 'forever' })) });
      }
    }
    if (!sub.length) return [];
    return [{ label: t(m.hidden || bot ? 'dock.menu.hiddenFromStream' : 'dock.menu.hideFromStream'), icon: m.hidden || bot ? 'eye' : 'eye-off', sub }];
  }
  // Without the rights: one quiet line that says how to get them (opens Accounts).
  function rightsNote(m) {
    const a = accOf(m.platform);
    if (m.test || m.sample || !a || !a.available) return null;
    return { label: t(a.state === 'in' ? 'dock.menu.notMod' : 'dock.menu.signIn'), icon: 'user', note: true, run: () => openSettings('accounts') };
  }

  // The row menu: reply and moderation first, then history, the screen, the stream.
  function openRowMenu(row, at) {
    const m = rowMsg(row);
    if (!m) return;
    const items = [{ heading: who(m), platform: m.platform }];
    if (canReply(m)) items.push({ label: t('dock.menu.reply'), icon: 'reply', run: () => startReply(m) });
    if (modOk(m)) {
      if (!m.deleted && !m.event) items.push({ label: t('dock.mod.delete'), icon: 'trash', run: () => moderate('delete', m) });
      if (hasId(m)) {
        items.push({ label: t('dock.mod.timeout'), icon: 'clock', sub: timeoutItems(m) });
        items.push({ label: t('dock.mod.ban'), icon: 'ban', danger: true, title: t('dock.mod.banHint'), run: () => moderate('ban', m) });
        if (punished(m)) items.push({ label: t('dock.mod.unban'), icon: 'undo', run: () => moderate('unban', m) });
      }
    } else {
      const note = rightsNote(m);
      if (note) items.push(note);
    }
    if (userSel(m)) items.push('-', { label: t('dock.menu.history'), icon: 'message', run: () => openHistory(m) });
    items.push('-');
    items.push.apply(items, featureItems(m));
    items.push('-');
    items.push.apply(items, hideItems(m));
    const bar = toolsRow() === row ? tools : null;
    if (bar) bar.classList.add('on');
    row.classList.add('menu-row');
    cmOpen(items, {
      label: t('dock.tools.aria', { name: who(m) }),
      at: at && at.el === toolMore ? { el: toolMore } : at,
      anchor: at && at.el === toolMore ? toolMore : null,
      onclose: () => { row.classList.remove('menu-row'); if (bar) bar.classList.remove('on'); },
    });
  }

  const tmo = $('tmo');
  let tmoMsg = null;
  function customTimeout(m) {
    tmoMsg = m;
    $('tmo-title').textContent = t('dock.mod.timeoutFor', { name: who(m) });
    menuOpen = true;
    syncStuck();
    tmo.showModal();
    $('tmo-n').select();
  }
  $('tmo-cancel').addEventListener('click', () => tmo.close());
  tmo.addEventListener('close', () => menuGone());
  $('tmo-form').addEventListener('submit', e => {
    e.preventDefault();
    const n = Math.round(Number($('tmo-n').value));
    if (!Number.isFinite(n) || n < 1) { $('tmo-n').setAttribute('aria-invalid', 'true'); return; }
    $('tmo-n').removeAttribute('aria-invalid');
    const secs = Math.min(1209600, n * Number($('tmo-unit').value));
    tmo.close();
    if (tmoMsg) moderate('timeout', tmoMsg, secs);
  });

  // "10 minutes", "1 hour", "14 days"
  function duration(s) {
    if (s % 86400 === 0) return tn('dock.n.days', s / 86400);
    if (s % 3600 === 0) return tn('dock.n.hours', s / 3600);
    if (s % 60 === 0) return tn('common.n.minutes', s / 60);
    return tn('common.n.seconds', s);
  }
  function moderate(action, m, seconds) {
    const body = { action, platform: m.platform, channel: m.channel };
    if (action === 'delete') body.id = m.id;
    else {
      if (m.user && m.user.id) body.userId = String(m.user.id);
      if (m.user && m.user.name) body.userName = String(m.user.name);
    }
    if (action === 'timeout') body.seconds = seconds;
    const name = who(m);
    return Api.post('/api/chat/mod', body).then(r => {
      // No answer in time: it may have worked, so it is not called a failure and can be repeated.
      if (r && r.late) return Api.toast(t('dock.mod.late'), { duration: 15000, action: { label: t('common.retry'), run: () => moderate(action, m, seconds) } });
      if (!r || r.ok === false) return Api.toast((r && r.error) || t('common.error.generic'), { kind: 'error' });
      const undo = { label: t('common.undo'), run: () => moderate('unban', m) };
      if (action === 'delete') Api.toast(t('dock.mod.deleted'), { kind: 'ok' });
      else if (action === 'timeout') Api.toast(t('dock.mod.timedOut', { name, time: duration(seconds) }), { kind: 'ok', duration: 9000, action: undo });
      else if (action === 'ban') Api.toast(t('dock.mod.banned', { name }), { kind: 'ok', duration: 9000, action: undo });
      else Api.toast(t('dock.mod.unbanned', { name }), { kind: 'ok' });
    });
  }

  function hide(sel, undo) {
    return Api.post('/api/hide', undo ? Object.assign({}, sel, { undo: true }) : sel).then(r => {
      if (!r || r.ok === false) return Api.toast((r && r.error) || t('common.error.generic'), { kind: 'error' });
      if (undo) return Api.toast(r.warn || t('dock.toast.unhidden'), { kind: 'ok' });
      const name = short(chat.cleanName(sel.name || '')) || t('common.unknownUser');
      const what = sel.id ? t('dock.toast.hiddenMsg') : sel.scope === 'forever' ? t('dock.toast.hiddenForever', { name }) : t('dock.toast.hiddenSession', { name });
      Api.toast(r.warn || what, { kind: 'ok', duration: 9000, action: { label: t('common.undo'), run: () => hide(sel, true) } });
    });
  }
  // sec: how long it stays (0 = until taken off); the engine's own setting when left out.
  function feature(m, queue, sec) {
    const body = { id: m.id };
    if (queue) body.queue = true;
    if (Number.isFinite(sec)) body.sec = sec;
    return Api.post('/api/feature', body).then(r => {
      if (!r || r.ok === false) return Api.toast((r && r.error) || t('common.error.generic'), { kind: 'error' });
      const warn = typeof r.warn === 'string' && r.warn ? r.warn : '';
      if (r.queued) return Api.toast(warn || tn('dock.toast.queued', (r.featured && r.featured.queue) || 1), { kind: 'ok', duration: warn ? 12000 : 0 });
      Api.toast(warn || t('dock.toast.featured'), { kind: 'ok', duration: warn ? 12000 : 0, action: { label: t('common.undo'), run: () => unfeature(true) } });
    });
  }
  function unfeature(quiet) {
    const cur = chat.featured.current;
    return Api.post('/api/feature', { clear: true }).then(r => {
      if (!r || r.ok === false) return Api.toast((r && r.error) || t('common.error.generic'), { kind: 'error' });
      if (quiet === true) return Api.hideToast();
      Api.toast(t('dock.toast.offscreen'), cur ? { kind: 'ok', action: { label: t('common.undo'), run: () => feature(cur, false, featDefault()) } } : { kind: 'ok' });
    });
  }

  // ---------------------------------------------------------------- message history of one person
  // A panel over the chat (the chat keeps running underneath): everything this person wrote that
  // the dock still has, newest first, with the time; deleted ones struck through. Quick actions on
  // top. Esc or the back button closes it.
  const histEl = $('history');
  let histFor = null;     // a message of that person
  let histBack = null;
  let histQueued = false;
  const histOpen = () => !histEl.hidden;
  // What lies under a full panel is not painted: its animated pictures would go on moving there.
  // (Once the panel's entrance, which lets it shine through, is over.)
  function cover(el, still) { later(() => { if (still()) el.style.visibility = 'hidden'; }, 250); }
  function uncover(el) { el.style.visibility = ''; }
  function openHistory(m) {
    if (!userSel(m)) return;
    closeMenus();
    if (!histOpen()) histBack = document.activeElement;
    histFor = m;
    drawHistory(true);
    histEl.hidden = false;
    cover(chatEl, histOpen);
    const b = histEl.querySelector('.hist-back');
    if (b) b.focus({ preventScroll: true });
  }
  function closeHistory() {
    if (!histOpen()) return;
    disarmBan();
    histEl.hidden = true;
    uncover(chatEl);
    histEl.textContent = '';
    histFor = hist = null;
    const f = histBack && histBack.isConnected && histBack !== document.body ? histBack : list;
    histBack = null;
    try { f.focus({ preventScroll: true }); } catch (e) { /* gone */ }
  }
  function histSoon() {
    if (!histOpen() || histQueued || unseenPage()) return;
    histQueued = true;
    later(() => { histQueued = false; if (histOpen()) drawHistory(false); }, 120);
  }
  // The panel is built once per person; later messages only change its texts and its list. Its
  // buttons stay the same elements: a press is not lost and "Ban?" is not taken back when the
  // person writes again meanwhile, which is exactly what a flooder does.
  let hist = null; // the parts that change
  function buildHistory(m0) {
    histEl.textContent = '';
    const P = hist = { m: m0, lang: I18n.lang };
    const head = h('div', 'hist-head');
    const back = iconBtn('chevron-left', 'dock.history.back', 'hist-back');
    back.addEventListener('click', closeHistory);
    head.appendChild(back);
    const title = h('div', 'hist-title');
    const line = h('div', 'hist-name');
    line.appendChild(Icons.platform(m0.platform, { size: 14 }));
    line.appendChild(P.name = h('span'));
    title.appendChild(line);
    title.appendChild(P.count = h('div', 'hist-count'));
    head.appendChild(title);
    histEl.appendChild(head);

    // Quick actions: timeout, ban (inline confirm), hide from stream; or how to get the rights.
    // They are for the person and the channel the panel was opened from.
    P.acts = h('div', 'hist-acts');
    const act = (ic, text, cls, menu, run) => {
      const b = h('button', 'btn small' + (cls ? ' ' + cls : ''));
      b.type = 'button';
      b.appendChild(icon(ic, 16));
      b.appendChild(h('span', null, text));
      if (menu) {
        b.setAttribute('aria-haspopup', 'menu');
        b.appendChild(icon('chevron-down', 14));
      }
      b.addEventListener('click', () => { if (menu && menuOpen) closeMenus(); else run(b); });
      P.acts.appendChild(b);
      return b;
    };
    P.timeout = act('clock', t('dock.mod.timeout'), '', true, b => cmOpen(timeoutItems(m0), { at: { el: b }, anchor: b, label: t('dock.mod.timeoutFor', { name: who(P.m) }) }));
    P.ban = act('ban', t('dock.mod.ban'), 'danger', false, b => confirmBan(b, m0, histSoon));
    P.note = h('button', 'link hist-note');
    P.note.type = 'button';
    P.note.appendChild(icon('user', 16));
    P.note.appendChild(h('span'));
    P.note.addEventListener('click', () => openSettings('accounts'));
    P.acts.appendChild(P.note);
    P.hide = act('eye-off', '', '', true, b => { const it = hideItems(P.m, true)[0]; if (it) cmOpen(it.sub, { at: { el: b }, anchor: b, label: it.label }); });
    // Last, because it comes and goes: the others keep their places.
    P.unban = act('undo', t('dock.mod.unban'), '', false, () => moderate('unban', m0).then(histSoon));
    histEl.appendChild(P.acts);

    P.box = h('div', 'hist-list');
    P.box.tabIndex = 0;
    P.box.setAttribute('role', 'list');
    histEl.appendChild(P.box);
  }
  function drawHistory(fresh) {
    const m0 = histFor;
    if (fresh || !hist || hist.lang !== I18n.lang) { disarmBan(); buildHistory(m0); fresh = true; }
    const P = hist;
    // The newest message of this person (its flags and name are the current ones).
    const mine = chat.store.filter(x => sameUser(x, m0));
    const m = P.m = mine.length ? mine[mine.length - 1] : m0;
    histEl.setAttribute('aria-label', t('dock.history.aria', { name: who(m) }));
    P.name.textContent = who(m);
    P.name.style.color = Theme.name(m.user && m.user.color);
    P.count.textContent = tn('dock.history.count', mine.length);

    const mod = modOk(m0) && hasId(m0);
    P.timeout.hidden = P.ban.hidden = !mod;
    P.ban._label = t('dock.tools.ban', { name: who(m) });
    if (!(banArm && banArm.btn === P.ban)) labelBtn(P.ban, P.ban._label);
    P.unban.hidden = !mod || !punished(m0);
    const note = mod ? null : rightsNote(m0);
    P.note.hidden = !note;
    if (note) P.note.lastChild.textContent = note.label;
    const hi = hideItems(m, true)[0];
    P.hide.hidden = !hi;
    if (hi) {
      P.hide.children[1].textContent = hi.label;
      if (P.hideIcon !== hi.icon) { P.hideIcon = hi.icon; P.hide.replaceChild(icon(hi.icon, 16), P.hide.firstChild); }
    }
    P.acts.hidden = !Array.from(P.acts.children).some(b => !b.hidden);

    // The messages, rendered by the chat engine in a compact one-line style, newest first.
    const keepTop = fresh ? 0 : P.box.scrollTop;
    const keepH = fresh ? 0 : P.box.scrollHeight;
    const look = h('div', 'chat mode-dock theme-inline compact names-user accent-none anim-none hist-chat');
    for (const v of ['--c-size', '--c-weight', '--c-font', '--c-emote-scale', '--c-hl', '--c-hl-bg']) {
      const x = chatEl.style.getPropertyValue(v);
      if (x) look.style.setProperty(v, x);
    }
    for (let i = mine.length - 1; i >= 0; i--) {
      const row = chat.render(mine[i]);
      row.setAttribute('role', 'listitem');
      row.id = 'hist-' + i;
      decorate(row);
      look.appendChild(row);
    }
    if (!mine.length) look.appendChild(h('p', 'hist-empty', t('dock.history.empty')));
    P.box.textContent = '';
    P.box.appendChild(look);
    // New messages arrive on top: the part being read stays where it is.
    P.box.scrollTop = keepTop > 0 ? keepTop + (P.box.scrollHeight - keepH) : 0;
  }
  histEl.addEventListener('keydown', e => {
    if (e.key === 'Escape' && !menuOpen && !e.defaultPrevented) { e.preventDefault(); e.stopPropagation(); closeHistory(); }
  });

  // ---------------------------------------------------------------- on screen now
  const osEl = $('onscreen');
  let osTimer = 0;
  let os = null; // its parts
  function drawOnscreen() {
    clearTimeout(osTimer);
    if (unseenPage()) return;
    const f = chat.featured;
    const m = f.current;
    if (toolsRow()) placeTools(toolsRow());
    if (!m) {
      if (!osEl.hidden) { osEl.classList.remove('show'); later(() => { if (!chat.featured.current) { osEl.hidden = true; syncFoot(); } }, 180); }
      return;
    }
    // Built once, then only its texts change: it is drawn every second while the time runs, and a
    // press on a button that was replaced meanwhile would be lost.
    if (!os) {
      os = {};
      const ic = h('span', 'os-icon');
      ic.appendChild(icon('screen', 16));
      const body = h('div', 'os-body');
      const top = h('div', 'os-top');
      top.append(os.label = h('span', 'os-label'), os.left = h('span', 'os-meta'), os.queue = h('span', 'os-meta'));
      os.line = h('div', 'os-line');
      os.line.append(os.name = h('span', 'os-name'), os.text = h('span', 'os-text'));
      body.append(top, os.line);
      os.next = iconBtn('play', 'dock.onscreen.next');
      os.remove = iconBtn('close', 'dock.onscreen.remove');
      // The message that was there when the button went down: if the next one took its place before
      // the release, that one stays.
      let id = '';
      osEl.addEventListener('pointerdown', () => { const c = chat.featured.current; id = c ? c.id : ''; }, true);
      const same = e => { const c = chat.featured.current; return !!c && (!e.detail || c.id === id); };
      os.next.addEventListener('click', e => { if (same(e)) call('/api/feature', { next: true }); });
      os.remove.addEventListener('click', e => { if (same(e)) unfeature(); });
      osEl.append(ic, body, os.next, os.remove);
    }
    const set = (el, text) => { if (el.textContent !== text) el.textContent = text; };
    const left = f.until ? Math.max(0, Math.ceil((f.until - Date.now()) / 1000)) : -1;
    set(os.label, t('dock.onscreen.label'));
    set(os.left, left >= 0 ? t('dock.onscreen.sec', { n: left }) : t('dock.onscreen.untilRemoved'));
    set(os.queue, f.queue ? tn('dock.onscreen.queue', f.queue) : '');
    os.queue.hidden = os.next.hidden = !f.queue;
    const txt = plainText(m) || (m.event && m.event.label) || '';
    set(os.name, who(m));
    os.name.style.color = Theme.name(m.user && m.user.color);
    set(os.text, txt);
    os.line.title = who(m) + (txt ? ': ' + txt : '');
    if (osEl.hidden) { osEl.hidden = false; syncFoot(); void osEl.offsetWidth; }
    osEl.classList.add('show');
    if (left > 0) osTimer = setTimeout(drawOnscreen, 1000 - ((f.until - Date.now()) % 1000 || 0) + 30);
  }

  // ---------------------------------------------------------------- composer
  const composer = $('composer');
  const field = $('cmp-text');
  const sendBtn = $('cmp-send');
  const chanBtn = $('cmp-channel');
  const errEl = $('cmp-error');
  const countEl = $('cmp-count');
  const underEl = $('cmp-under');
  const replyChip = $('reply-chip');
  const signinEl = $('signin');
  const LIMIT = 500;
  let composerOn = false;
  let target = null;       // { p, ch, label }
  let chosen = '';         // the channel the person picked ("p:ch")
  let replyTo = null;      // the message being answered
  let sending = false;
  let unsent = [];         // { text, p, ch, label, reply, late }: see drawUnsent
  sendBtn.appendChild(icon('send', 16));
  $('reply-cancel').appendChild(icon('close', 16));
  const smileBtn = h('button', 'btn ghost icon small cmp-smile');
  smileBtn.type = 'button';
  smileBtn.dataset.i18nTitle = smileBtn.dataset.i18nAria = 'dock.emoji.title';
  smileBtn.setAttribute('aria-haspopup', 'dialog');
  smileBtn.setAttribute('aria-expanded', 'false');
  smileBtn.appendChild(icon('smile', 18));
  I18n.apply(smileBtn);
  sendBtn.before(smileBtn);

  // ---- suggestions for commands, as on the platform's own page
  // The commands the engine understands for a platform: name, argument hint ("<" needed, "[" may be left out),
  // and "own" for those that only work in one's own channel (the others need the right to moderate).
  const COMMANDS = {
    twitch: [['raid', '<nick>', 'own'], ['unraid', '', 'own'], ['shoutout', '<nick>'], ['announce', '<text>'],
      ['ban', '<nick> [reason]'], ['unban', '<nick>'], ['timeout', '<nick> [time] [reason]'], ['untimeout', '<nick>'],
      ['clear', ''], ['slow', '[seconds]'], ['slowoff', ''], ['followers', '[minutes]'], ['followersoff', ''],
      ['subscribers', ''], ['subscribersoff', ''], ['emoteonly', ''], ['emoteonlyoff', ''], ['uniquechat', ''], ['uniquechatoff', '']],
  };
  const sugEl = h('div', 'cmp-pop cmp-sug');
  sugEl.id = 'cmp-sug';
  sugEl.setAttribute('role', 'listbox');
  sugEl.hidden = true;
  composer.appendChild(sugEl);
  field.setAttribute('aria-controls', sugEl.id);
  field.setAttribute('aria-autocomplete', 'list');
  let sug = [];          // the commands in the list
  let sugAt = -1;        // the chosen one; -1: the list only reminds how the command is written
  let sugShut = false;   // closed with Escape, until the text is no command any more
  let sugDrawn = '';
  const argHint = arg => arg.replace(/[a-z]+/g, w => t('dock.cmd.arg.' + w));
  function commands() {
    const a = target && accOf(target.p);
    const own = !!a && String(a.login || '').toLowerCase() === target.ch;
    return ((target && COMMANDS[target.p]) || []).filter(c => (c[2] ? own : canMod(target.p, target.ch)));
  }
  function drawSuggest() {
    const v = field.value;
    if (v[0] !== '/') sugShut = false;
    const m = /^\/(\S*)(\s?)/.exec(v);
    let found = [];
    if (m && !sugShut && composerOn && !field.disabled && document.activeElement === field) {
      const word = m[1].toLowerCase();
      found = commands().filter(c => (m[2] ? c[0] === word : c[0].startsWith(word)));
    }
    const key = found.length ? (m[2] || '') + m[1].toLowerCase() + '|' + found.map(c => c[0]).join() : '';
    if (key === sugDrawn) return;
    sugDrawn = key;
    sug = found;
    sugEl.hidden = !found.length;
    sugEl.textContent = '';
    if (!found.length) { field.removeAttribute('aria-activedescendant'); return; }
    sugEl.setAttribute('aria-label', t('dock.cmd.list'));
    found.forEach((c, i) => {
      const row = h('div', 'cmp-cmd');
      row.id = 'cmp-cmd-' + c[0];
      row.setAttribute('role', 'option');
      const name = h('span', 'cmp-cmd-name', '/' + c[0]);
      if (c[1]) name.append(' ', h('span', 'cmp-cmd-arg', argHint(c[1])));
      row.append(name, h('span', 'cmp-cmd-text', t('dock.cmd.' + c[0])));
      // Not on entering: a list that appears under a resting pointer must not take the choice.
      row.addEventListener('mousemove', () => { if (sugAt >= 0 && sugAt !== i) pick(i); });
      row.addEventListener('click', () => { putCommand(c); field.focus(); });
      sugEl.appendChild(row);
    });
    sugEl.style.maxHeight = Math.max(80, Math.min(320, composer.getBoundingClientRect().top - 48)) + 'px';
    pick(m[2] ? -1 : Math.max(0, found.findIndex(c => c[0] === m[1].toLowerCase())));
  }
  function pick(i) {
    sugAt = i;
    Array.from(sugEl.children).forEach((row, n) => row.setAttribute('aria-selected', n === i ? 'true' : 'false'));
    const row = sugEl.children[i];
    if (!row) { field.removeAttribute('aria-activedescendant'); return; }
    field.setAttribute('aria-activedescendant', row.id);
    // Only the list scrolls, never the page around it.
    if (row.offsetTop < sugEl.scrollTop) sugEl.scrollTop = row.offsetTop - 4;
    else if (row.offsetTop + row.offsetHeight > sugEl.scrollTop + sugEl.clientHeight) sugEl.scrollTop = row.offsetTop + row.offsetHeight - sugEl.clientHeight + 4;
  }
  const commandText = c => '/' + c[0] + (c[1] ? ' ' : '');
  function putCommand(c) {
    field.value = commandText(c);
    field.setSelectionRange(field.value.length, field.value.length);
    setError('');
    grow();
    drawCount();
  }
  // The keys the list takes from the field; true: this one is used up.
  function suggestKey(e) {
    if (sugEl.hidden || e.isComposing || e.ctrlKey || e.altKey || e.metaKey) return false;
    if (e.key === 'Escape') { sugShut = true; drawSuggest(); e.stopPropagation(); }
    else if (sugAt < 0 || e.shiftKey) return false;
    else if (e.key === 'ArrowDown') pick((sugAt + 1) % sug.length);
    else if (e.key === 'ArrowUp') pick((sugAt + sug.length - 1) % sug.length);
    else if (e.key === 'Enter' || e.key === 'Tab') {
      const c = sug[sugAt];
      // Written out in full and complete as it is: Enter sends, Tab leaves the field once there is nothing to add.
      if (e.key === 'Enter' && field.value.toLowerCase() === '/' + c[0] && c[1][0] !== '<') return false;
      if (e.key === 'Tab' && field.value === commandText(c)) return false;
      putCommand(c);
    } else return false;
    e.preventDefault();
    return true;
  }
  field.addEventListener('focus', () => drawSuggest());
  field.addEventListener('blur', () => drawSuggest());
  // A press in the list leaves the focus in the field.
  sugEl.addEventListener('mousedown', e => e.preventDefault());

  // ---- the panel with the channel's emotes and common emoji
  const EMOJI = [
    ['faces', '😀 😄 😁 😆 😅 🤣 😂 🙂 😉 😊 😇 🥰 😍 😘 😋 😜 🤪 🤔 🤨 😐 🙄 😏 😬 😴 🤯 😎 🥳 😢 😭 😡 😱 💀'],
    ['hands', '👍 👎 👌 ✌ 🤞 🤟 🤘 👋 👏 🙌 🙏 💪 🤝 👀 🤷 🤦'],
    ['hearts', '❤ 🧡 💛 💚 💙 💜 🖤 💔'],
    ['things', '🔥 ✨ ⭐ 🎉 🎊 🎁 🏆 🥇 🎮 🎲 🎯 🎵 🎤 🎬 📺 💻 ☕ 🍕 🍔 🍿 🍺 🚀 💯 ✅'],
  ];
  const pickEl = h('div', 'cmp-pop cmp-pick');
  pickEl.id = 'cmp-pick';
  pickEl.setAttribute('role', 'dialog');
  pickEl.hidden = true;
  composer.appendChild(pickEl);
  smileBtn.setAttribute('aria-controls', pickEl.id);
  let emoteList = null;  // where the channel's emotes are drawn
  let emoteAsk = 0;      // only the answer to the last question counts
  let emoteTimer = 0;
  let pickTop = 0;
  function cell(label, content, text, spaced) {
    const b = h('button', 'cmp-emoji');
    b.type = 'button';
    b.title = label;
    b.setAttribute('aria-label', label);
    b.append(content);
    b.addEventListener('click', e => {
      insert(text, spaced);
      if (e.detail) field.focus(); // by mouse: writing goes on; by keyboard: the choosing does
    });
    return b;
  }
  function insert(text, spaced) {
    const v = field.value, from = field.selectionStart, to = field.selectionEnd;
    let add = text;
    if (spaced) add = (from && !/\s/.test(v[from - 1]) ? ' ' : '') + text + (/\s/.test(v[to] || '') ? '' : ' ');
    field.setRangeText(add, from, to, 'end');
    // Behind the space after an emote: the next thing chosen must not stick to its name.
    if (spaced && !/\s$/.test(add)) field.setSelectionRange(field.selectionStart + 1, field.selectionStart + 1);
    setError('');
    grow();
    drawCount();
  }
  function emoteCell(e) {
    const img = h('img');
    img.alt = '';
    img.loading = 'lazy';
    const src = Icons.pic(e.url);
    img.addEventListener('error', () => img.replaceWith(h('span', 'cmp-emoji-name', e.name)));
    // Unlike the chat this panel does not draw again when a picture arrives: the answer waits for it.
    img.src = src.includes('/pic?u=') ? src + '&hold=1' : src;
    return cell(e.name, img, e.name, true);
  }
  function loadEmotes(q) {
    const ask = ++emoteAsk;
    return Api.get('/api/emotes?q=' + encodeURIComponent(q) + '&limit=120').then(r => {
      if (ask !== emoteAsk || pickEl.hidden) return false;
      const items = (r && r.ok !== false && r.items) || null;
      emoteList.textContent = '';
      emoteList.className = items && items.length ? 'cmp-grid' : 'cmp-note';
      if (!items) emoteList.textContent = t('dock.emoji.failed');
      else if (!items.length) emoteList.textContent = t(q ? 'dock.emoji.none' : 'dock.emoji.empty');
      else emoteList.append(...items.map(emoteCell));
      return true;
    });
  }
  function openPick() {
    closeMenus();
    pickEl.textContent = '';
    pickEl.setAttribute('aria-label', t('dock.emoji.title'));
    const search = h('input', 'input small cmp-find');
    search.type = 'search';
    search.placeholder = t('dock.emoji.search');
    search.setAttribute('aria-label', search.placeholder);
    search.addEventListener('input', () => { clearTimeout(emoteTimer); emoteTimer = later(() => loadEmotes(search.value.trim()), 150); });
    const body = h('div', 'cmp-pick-body');
    const head = key => h('h3', 'cmp-pick-head', t('dock.emoji.' + key));
    emoteList = h('div', 'cmp-note', t('common.loading'));
    emoteList.setAttribute('aria-live', 'polite');
    body.append(head('channel'), emoteList);
    pickEl.append(search, body);
    pickEl.hidden = false;
    smileBtn.setAttribute('aria-expanded', 'true');
    pickTop = 0;
    placePick();
    search.focus();
    // The emoji come with the first answer: nothing under the pointer is pushed away by the emotes afterwards.
    let shown = false;
    const emoji = () => {
      if (shown || body.parentNode !== pickEl) return;
      shown = true;
      for (const [key, list0] of EMOJI) {
        const grid = h('div', 'cmp-grid');
        grid.append(...list0.split(' ').map(c => cell(c, c, c, false)));
        body.append(head(key), grid);
      }
    };
    loadEmotes('').then(emoji);
    later(emoji, 600);
  }
  // Its upper edge stays where it opened; a field that grows takes the room from below, so nothing in it moves.
  function placePick() {
    if (pickEl.hidden) return;
    const edge = composer.getBoundingClientRect().top;
    if (!pickTop) pickTop = Math.max(44, edge - 344);
    pickEl.style.top = pickTop + 'px';
    pickEl.style.bottom = (innerHeight - edge - 2) + 'px';
  }
  function closePick(refocus) {
    if (pickEl.hidden) return;
    clearTimeout(emoteTimer);
    pickEl.hidden = true;
    pickEl.textContent = '';
    smileBtn.setAttribute('aria-expanded', 'false');
    if (refocus) field.focus();
  }
  new ResizeObserver(placePick).observe(composer);
  window.addEventListener('resize', () => { pickTop = 0; placePick(); });
  smileBtn.addEventListener('click', () => { if (pickEl.hidden) openPick(); else closePick(true); });
  pickEl.addEventListener('mousedown', e => { if (e.target.closest('button')) e.preventDefault(); });
  pickEl.addEventListener('keydown', e => {
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closePick(true); }
    else if (e.key === 'Enter' && e.target.matches('input')) e.preventDefault(); // it would send the message
  });
  // A press in the composer keeps it open: the caret is put where the next one belongs.
  document.addEventListener('pointerdown', e => { if (!pickEl.hidden && !composer.contains(e.target)) closePick(false); }, true);

  function drawComposer() {
    if (unseenPage()) return;
    const list0 = targets();
    composerOn = list0.length > 0;
    composer.hidden = !composerOn;
    // Signed out (or the sign-in expired) while a platform that allows it is connected.
    let line = '';
    if (!composerOn) {
      for (const p of PLAT) {
        const a = accOf(p);
        if (!a || !a.available || !channelStatuses(p).length) continue;
        line = a.state === 'expired' ? 'dock.signin.expired' : a.state === 'pending' ? 'dock.signin.pending' : a.state === 'in' ? '' : 'dock.signin.out';
        if (line) break;
      }
    }
    signinEl.hidden = !line;
    signinEl.textContent = '';
    if (line) {
      const b = h('button', 'link signin-link');
      b.type = 'button';
      b.appendChild(icon('user', 16));
      b.appendChild(h('span', null, t(line)));
      b.addEventListener('click', () => openSettings('accounts'));
      signinEl.appendChild(b);
    }
    syncFoot();
    if (!composerOn) { target = null; if (replyTo) cancelReply(); closePick(false); drawSuggest(); return; }
    target = list0.find(x => x.p + ':' + x.ch === chosen) ||
      list0.find(x => { const a = accOf(x.p); return a && a.login && String(a.login).toLowerCase() === x.ch; }) || list0[0];
    chanBtn.hidden = list0.length < 2;
    chanBtn.textContent = '';
    chanBtn.appendChild(Icons.platform(target.p, { size: 14, label: false }));
    chanBtn.appendChild(h('span', 'cmp-ch-name', target.label));
    chanBtn.appendChild(icon('chevron-down', 14));
    const cl = t('dock.composer.channel', { channel: pname(target.p) + ' · ' + target.label });
    chanBtn.title = cl;
    chanBtn.setAttribute('aria-label', cl);
    // Beside the channel's button the field is narrow, and the button names the channel already.
    field.placeholder = !online ? t('dock.composer.offline') : list0.length > 1 ? t('dock.composer.message') : t('dock.composer.placeholder', { channel: target.label });
    field.setAttribute('aria-label', t('dock.composer.placeholder', { channel: target.label }));
    field.disabled = !online;
    smileBtn.disabled = !online;
    if (!online) closePick(false);
    if (replyTo && !canReply(replyTo)) cancelReply();
    drawUnsent();
    drawCount();
  }
  chanBtn.addEventListener('click', () => {
    const items = targets().map(x => ({ label: x.label, hint: pname(x.p), checked: !!target && x.p === target.p && x.ch === target.ch,
      run: () => { chosen = x.p + ':' + x.ch; if (replyTo && (replyTo.platform !== x.p || replyTo.channel !== x.ch)) cancelReply(); drawComposer(); field.focus(); } }));
    items.unshift({ heading: t('dock.composer.channelMenu') });
    openMenu(chanBtn, items, { label: t('dock.composer.channelMenu'), align: 'start' });
  });
  // OBS closes this page with the dock or with itself: what was being written is there again afterwards.
  const DRAFT = 'streamchat.draft';
  const DRAFT_KEPT = 12 * 3600 * 1000; // ms
  let draftKept = '';
  function keepDraft() {
    const text = field.value.trim() ? field.value : '';
    if (text === draftKept) return;
    draftKept = text;
    try {
      if (text) localStorage.setItem(DRAFT, JSON.stringify({ text, to: chosen || (target ? target.p + ':' + target.ch : ''), at: Date.now() }));
      else localStorage.removeItem(DRAFT);
    } catch (e) { /* no storage */ }
  }
  try {
    const kept = JSON.parse(localStorage.getItem(DRAFT) || 'null');
    if (kept && typeof kept.text === 'string' && Date.now() - kept.at < DRAFT_KEPT) {
      field.value = draftKept = kept.text;
      chosen = String(kept.to || '');
      later(grow);
    }
  } catch (e) { /* nothing kept */ }
  function drawCount() {
    keepDraft();
    const len = Array.from(field.value).length;
    const over = len > LIMIT;
    countEl.textContent = len >= LIMIT - 100 ? (over ? tn('dock.composer.over', len - LIMIT) : tn('dock.composer.left', LIMIT - len)) : '';
    countEl.classList.toggle('over', over);
    underEl.hidden = !countEl.textContent && !errEl.textContent;
    const empty = !field.value.trim();
    sendBtn.disabled = empty || over || sending || !online;
    sendBtn.classList.toggle('primary', !empty && !over && online);
    drawSuggest();
  }
  function grow() {
    field.style.height = 'auto';
    // An empty field stays one line: a long placeholder is cut short instead of making it taller.
    field.style.height = field.value ? Math.min(field.scrollHeight, 120) + 'px' : '';
  }
  field.addEventListener('input', () => { if (errEl.textContent) setError(''); drawCount(); grow(); });
  field.addEventListener('keydown', e => {
    if (suggestKey(e)) return;
    if (e.key === 'Escape' && !pickEl.hidden) { e.preventDefault(); e.stopPropagation(); closePick(false); }
    else if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send(); }
    else if (e.key === 'Escape' && replyTo) { e.preventDefault(); cancelReply(); }
  });
  composer.addEventListener('submit', e => { e.preventDefault(); send(); });
  function setError(text) {
    errEl.textContent = text || '';
    underEl.hidden = !countEl.textContent && !errEl.textContent;
    field.setAttribute('aria-invalid', text ? 'true' : 'false');
  }
  function send() {
    const text = field.value.trim();
    if (!text || !target || sending || !online || Array.from(text).length > LIMIT) return;
    sending = true;
    closePick(false);
    drawCount();
    const body = { platform: target.p, channel: target.ch, text };
    const answered = replyTo;
    if (answered) body.replyTo = answered.id;
    // The field is free at once: what is typed while the platform answers is the next message.
    field.value = '';
    setError('');
    cancelReply();
    grow();
    drawCount();
    follow = true;
    release();
    const u = { text, p: target.p, ch: target.ch, label: target.label, reply: answered };
    Api.post('/api/chat/send', body).then(r => {
      sending = false;
      if (r && r.late) {
        // It may have arrived: nothing goes back into the field by itself (Enter would send it twice).
        u.late = true;
        unsent.push(u);
        setError(t('dock.composer.late'));
      } else if (!r || r.ok === false) {
        const here = !!target && target.p === u.p && target.ch === u.ch;
        const began = !!field.value.trim() || !!replyTo; // the next message was begun meanwhile
        if (!began && canSend(u.p, u.ch)) putBack(u);
        else if (began && here && !replyTo) {
          const rest0 = field.value, at = field.selectionStart, to = field.selectionEnd;
          field.value = text + ' ' + rest0;
          field.setSelectionRange(text.length + 1 + at, text.length + 1 + to);
          if (answered && canReply(answered)) showReply(answered);
          grow();
        } else unsent.push(u); // for another channel: neither text may end up in the other one's
        setError((r && r.error) || t('common.error.generic'));
      }
      drawUnsent();
      drawCount();
    });
  }
  // Texts that did not get through and are not in the field: one press puts the last one back with its
  // channel and its reply. What is in the field then waits here in its place.
  const unsentEl = h('div', 'cmp-unsent');
  unsentEl.hidden = true;
  underEl.after(unsentEl);
  function putBack(u) {
    cancelReply();
    chosen = u.p + ':' + u.ch;
    if (u.reply && canReply(u.reply)) showReply(u.reply); else drawComposer();
    field.value = u.text;
    field.setSelectionRange(u.text.length, u.text.length);
    grow();
    drawCount();
  }
  // The newest one whose channel can be written to right now.
  const lastUnsent = () => { for (let i = unsent.length - 1; i >= 0; i--) if (canSend(unsent[i].p, unsent[i].ch)) return unsent[i]; return null; };
  const forget = u => { unsent = unsent.filter(x => x !== u); };
  function drawUnsent() {
    if (unsent.length > 5) unsent.shift();
    const u = lastUnsent();
    unsentEl.hidden = !u;
    if (unsentEl._for === u) return;
    unsentEl._for = u;
    unsentEl.textContent = '';
    if (!u) return;
    const b = h('button', 'link');
    b.type = 'button';
    b.append(icon('undo', 14), h('span', null, t('dock.composer.putBack', { text: u.text })));
    b.title = t('dock.composer.putBackHint', { channel: pname(u.p) + ' · ' + u.label });
    b.addEventListener('click', () => {
      forget(u);
      if (field.value.trim() && target) unsent.push({ text: field.value.trim(), p: target.p, ch: target.ch, label: target.label, reply: replyTo });
      setError('');
      putBack(u);
      drawUnsent();
      field.focus();
    });
    const x = iconBtn('close', 'common.dismiss');
    x.addEventListener('click', () => { forget(u); setError(''); drawUnsent(); field.focus(); });
    unsentEl.append(b, x);
  }
  // A message without an answer turned up in the chat: it did arrive.
  function gotThrough(m) {
    const a = accOf(m.platform);
    if (!a || !a.login || nameKey(m.user && m.user.name) !== nameKey(a.login)) return;
    const u = unsent.find(x => x.late && x.p === m.platform && x.ch === String(m.channel || '').toLowerCase() && plainText(m) === x.text.replace(/\s+/g, ' '));
    if (!u) return;
    forget(u);
    if (errEl.textContent === t('dock.composer.late')) setError('');
    drawUnsent();
  }
  function startReply(m) {
    if (!canReply(m)) return;
    showReply(m);
    field.focus();
  }
  function showReply(m) {
    replyTo = m;
    chosen = m.platform + ':' + String(m.channel || '').toLowerCase();
    drawComposer();
    replyChip.hidden = false;
    const tx = replyChip.querySelector('.rc-text');
    tx.textContent = t('dock.composer.replyTo', { name: who(m) });
    tx.title = plainText(m);
  }
  function cancelReply() {
    replyTo = null;
    replyChip.hidden = true;
  }
  $('reply-cancel').addEventListener('click', () => { cancelReply(); field.focus(); });

  // ---------------------------------------------------------------- settings layer
  // The settings page in an iframe over the whole panel; the chat keeps running underneath. It
  // closes with its own "back to chat" control (a "close-settings" message) or Esc.
  const layer = $('settings');
  const appEl = $('app');
  let frame = null;
  let dropTimer = 0;
  let returnFocus = null;
  const settingsOpen = () => !layer.hidden;
  function settingsUrl(section) {
    const u = new URLSearchParams(location.search);
    u.delete('raw');
    u.set('embedded', '1');
    return '/settings?' + u.toString() + (section ? '#' + section : '');
  }
  function openSettings(section) {
    const sec = /^[a-z][a-z0-9-]{0,30}$/.test(section || '') ? section : '';
    clearTimeout(dropTimer);
    closePop(false);
    closeMenus();
    if (!settingsOpen()) returnFocus = document.activeElement;
    if (!frame) {
      frame = document.createElement('iframe');
      frame.className = 'settings-frame';
      frame.title = t('dock.btn.settings');
      frame.src = settingsUrl(sec);
      frame.addEventListener('load', hookFrame);
      layer.appendChild(frame);
    } else if (sec) {
      try { frame.contentWindow.location.hash = sec; } catch (e) { frame.src = settingsUrl(sec); }
    }
    layer.hidden = false;
    cover(appEl, settingsOpen);
    appEl.inert = true;
    appEl.setAttribute('aria-hidden', 'true');
    try { frame.contentWindow.focus(); } catch (e) { /* not ready */ }
  }
  function closeSettings() {
    if (!settingsOpen()) return;
    layer.hidden = true;
    uncover(appEl);
    appEl.inert = false;
    appEl.removeAttribute('aria-hidden');
    const f = returnFocus && returnFocus.isConnected && returnFocus !== document.body ? returnFocus : btnSettings;
    returnFocus = null;
    try { f.focus(); } catch (e) { /* gone */ }
    // Kept for a quick return; released after a while.
    dropTimer = setTimeout(() => { if (!settingsOpen() && frame) { frame.remove(); frame = null; } }, 180000);
  }
  // Esc inside the settings page: the same as its back control,
  // unless the page used Esc itself (a menu, a dialog, the search field, the first run).
  function hookFrame() {
    let w;
    try { w = frame.contentWindow; w.document; } catch (e) { return; }
    if (settingsOpen()) { try { w.focus(); } catch (e) { /* ignore */ } }
    w.addEventListener('keydown', e => {
      if (e.key !== 'Escape' || e.defaultPrevented) return;
      const d = w.document;
      const fr = d.getElementById('firstrun');
      if (d.querySelector('dialog[open], .menu') || (fr && !fr.hidden)) return;
      // One page back, and from the first one to the chat.
      const way = [d.getElementById('back'), d.getElementById('close')].find(b => b && !b.hidden);
      if (way) { e.preventDefault(); way.click(); }
    });
  }
  window.addEventListener('message', e => {
    if (e.origin !== location.origin || !frame || e.source !== frame.contentWindow) return;
    if (e.data && e.data.type === 'close-settings') closeSettings();
  });
  // Pages the dock may open (the engine's "nav" event): a fixed form.
  function openPlace(to) {
    const m = /^settings(?:#([a-z][a-z0-9-]{0,30}(?:\/[a-z][a-z0-9-]{0,30})?))?$/.exec(String(to || ''));
    if (m) openSettings(m[1] || '');
  }

  // Esc: the topmost layer of the dock itself.
  window.addEventListener('keydown', e => {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    if (settingsOpen()) { e.preventDefault(); closeSettings(); return; }
    if (!pickEl.hidden) { e.preventDefault(); closePick(true); return; }
    if (histOpen() && !menuOpen) { e.preventDefault(); closeHistory(); return; }
    if (replyTo && document.activeElement !== field) { cancelReply(); }
  });

  // ---------------------------------------------------------------- connection
  // Reload for a new engine only when the dock is idle: pointer away, no menu, no toast, no settings.
  const busy = () => root.matches(':hover') || menuOpen || settingsOpen() || !!field.value || unsent.length > 0 || !!document.querySelector('.toast.show');
  root.addEventListener('mouseleave', () => Chat.tryReload());

  // A newer version is out: a dot on the button of the settings, which say more.
  function drawRelease() {
    const version = Api.release.fresh(app.update);
    btnSettings.classList.toggle('news', !!version);
    btnSettings.title = version ? t('dock.btn.settings.news', { version }) : t('dock.btn.settings');
    btnSettings.setAttribute('aria-label', btnSettings.title);
  }
  window.addEventListener('storage', e => { if (e.key === Api.release.KEY) drawRelease(); });
  function setApp(d) {
    if (!d || typeof d !== 'object') return;
    for (const k of ['host', 'sources', 'firstRun', 'streaming', 'lang', 'update']) if (k in d) app[k] = d[k];
    if ('update' in d) drawRelease();
    if (d.host && typeof d.host === 'object' && typeof d.host.streaming === 'boolean') app.streaming = d.host.streaming;
    if (d.host) Theme.host(d.host);
  }

  // The foot (and its top border) only when it holds something.
  const footEl = document.querySelector('.dock-foot');
  function syncFoot() { footEl.hidden = osEl.hidden && composer.hidden && signinEl.hidden; }

  function drawAll() {
    drawStatus();
    drawViews();
    drawComposer();
    drawOnscreen();
    emptyKey = null;
    updateEmpty();
    drawNotice();
    drawJump();
  }

  document.addEventListener('visibilitychange', () => {
    if (document.hidden || !undrawn) return;
    undrawn = false;
    drawAll();
    drawFeatTop();
    histSoon();
  });

  const handlers = chat.handlers();
  handlers.init = d => {
    if (Chat.checkBuild(d && d.build, busy)) return;
    online = true;
    setApp(d.app);
    several = Icons.severalPlatforms(d.statuses);
    setPrefs(d.dock);
    Theme.set(d.dock);
    applyPrefs(true);
    styleSoon(); // it may have changed while there was no connection
    styleLook = d.settings && typeof d.settings === 'object' ? d.settings : {};
    accounts = d.accounts && typeof d.accounts === 'object' ? d.accounts : {};
    statuses.clear();
    badSince.clear();
    for (const s of Array.isArray(d.statuses) ? d.statuses : []) setStatusRow(s, true);
    chat.setHiddenUsers(styleLook.bots);
    knownTs = Math.max(newestTs, initAt);
    initAt = Date.now();
    chat.init(d, { look: dockLook() });
    featChat.setFilters(d.filters);
    Api.get('/api/desk').then(r => { if (r && r.ok !== false) handlers.desk(r); });
    // After a reconnection someone may be reading back: their place is kept.
    if (!ready) follow = true;
    ready = true;
    release();
    drawAll();
  };
  handlers.settings = d => {
    if (!d || !d.settings || typeof d.settings !== 'object') return;
    styleLook = d.settings;
    styleSoon();
    chat.setHiddenUsers(styleLook.bots); // "hidden for good" flags of those names
    drawViews();
    drawFeatTop();
  };
  handlers.styles = handlers.sources = styleSoon;
  handlers.filters = d => {
    featChat.setFilters(d && d.filters);
    if (!chat.setFilters(d && d.filters)) return;
    if (dressUp()) chat.refreshAll(); // the colour of mentions is a part of some styles
    drawViews();
    updateEmptySoon();
  };
  handlers.me = d => { chat.setMe(d && d.me); };
  handlers.status = s => { setStatusRow(s, false); countPlatforms(); drawStatus(); drawNotice(); drawComposer(); updateEmptySoon(); };
  handlers['status-drop'] = d => { const k = d && d.key; statuses.delete(k); badSince.delete(k); countPlatforms(); drawStatus(); drawNotice(); drawComposer(); updateEmptySoon(); };
  handlers.dock = d => { setPrefs(d && d.dock); Theme.set(d && d.dock); applyPrefs(false); };
  handlers.accounts = d => { if (d && typeof d === 'object') { accounts = d; drawComposer(); if (toolsRow()) placeTools(toolsRow(), true); histSoon(); } };
  handlers.app = d => {
    if (!d) return;
    setApp(d);
    if (d.lang) { I18n.setLang(d.lang); drawRelease(); }
    drawNotice();
  };
  handlers.desk = d => { if (d && typeof d === 'object') desk = { available: !!d.available, running: !!d.running, edit: !!d.edit }; };
  handlers.nav = d => openPlace(d && d.to);
  handlers.$open = () => { online = true; drawStatus(); drawComposer(); updateEmpty(); drawNotice(); };
  handlers.$close = () => { online = false; drawStatus(); drawComposer(); emptyKey = null; updateEmpty(); drawNotice(); };
  // A new language: times, flags and titles are redrawn in it.
  I18n.onchange(() => {
    list.setAttribute('aria-label', t('dock.chat.aria'));
    if (frame) frame.title = t('dock.btn.settings');
    chat.refreshAll();
    drawAll();
  });

  // The first messages come in the style they stay in. The engine is next door and answers within a few milliseconds;
  // if it does not, messages are more important than their style.
  setPrefs(Theme.first);
  await Promise.race([loadStyle(), new Promise(r => setTimeout(r, 700))]);
  applyPrefs(true);
  if (q.get('sample') === '1') { DockSample.start({ handlers, styleChanged: styleSoon }); return; }
  drawAll();
  Api.events({ kind: 'dock', pid: Chat.pageId('d') }, handlers);
  Chat.reporter('dock', Chat.pageId('d'));
  // Development only (web/dev): the mock cannot send every event; ?debug=1 lets a test feed them.
  if (q.get('debug') === '1') window.DockDebug = { handlers, chat };
})();
