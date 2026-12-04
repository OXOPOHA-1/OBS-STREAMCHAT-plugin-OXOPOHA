// Settings section "Styles" (#styles): the gallery of styles and the style editor.
// Contract: the design notes ("ui-design", kept outside this repository), "Styles: the gallery and the editor"; API: the design notes ("api-v2", kept outside this repository), "Styles".
//
// Previews are drawn by the real chat engine (js/chat-core.js + css/chat.css) inside same-origin
// srcdoc iframes ("stages"): the look applies exactly as on stream, custom CSS stays inside its
// frame, and no stage opens an event stream of its own (a page has only six connections per host,
// and the settings page already holds one). The parent feeds each stage its sample messages and
// calls the instance's setLook() directly, which is the same instant path as the overlay's
// postMessage look draft.
//
// Gallery: a card per style with a live miniature; frames are created lazily as cards scroll into
// view and at most MAX_LIVE exist at once (the least recently seen is dropped).
// Editor: a large preview with three backdrops, controls generated from the schema of
// GET /api/styles, grouped and collapsible. Every change shows at once and saves by itself
// (about ten saves a second while dragging, one at the end). The first change to a built-in style
// creates "My style: <name>" and continues there.
//
// Where a saved style came from (for "Reset") is not part of the API: it is kept per browser in
// localStorage (ORIGINS_KEY), with a fallback that recognises "My style: <built-in name>".
(function () {
  'use strict';
  const { h, icon } = Settings;

  const MAX_LIVE = 12;
  const MINI_W = 400;             // the width a miniature is drawn at before scaling down…
  const MINI_H = 240;             // …and at least this tall, so the three sample messages fit
  const STAGE_MIN_W = 480;        // the editor preview is drawn at least this wide (a typical source)
  const SAVE_EVERY = 100;         // ms between saves while dragging
  const ORIGINS_KEY = 'streamchat.styleOrigins';
  const PREFS_KEY = 'streamchat.styles.ui';
  const GROUPS = ['layout', 'background', 'stripe', 'text', 'names', 'motion', 'featured', 'combo', 'advanced'];
  // Choices shown as a grid of buttons however many there are: one click each, to try them in a row.
  const CHIP_KEYS = ['anim', 'accent'];
  const PLATFORMS = ['youtube', 'twitch', 'kick'];
  const BUNDLED_FONTS = ['Monocraft'];
  const FONTS = ['Segoe UI', 'Segoe UI Semibold', 'Segoe UI Black', 'Segoe Print', 'Arial', 'Arial Black', 'Bahnschrift',
    'Calibri', 'Cambria', 'Candara', 'Comic Sans MS', 'Consolas', 'Cascadia Code', 'Cascadia Mono', 'Constantia', 'Corbel',
    'Courier New', 'Franklin Gothic Medium', 'Gabriola', 'Georgia', 'Impact', 'Lucida Console', 'Palatino Linotype',
    'Tahoma', 'Times New Roman', 'Trebuchet MS', 'Verdana', 'Inter', 'Montserrat', 'Rubik', 'Nunito', 'Roboto',
    'Open Sans', 'Manrope', 'Onest', 'Exo 2', 'PT Sans', 'PT Mono', 'Comfortaa', 'Unbounded', 'Russo One', 'Ubuntu',
    'Fira Sans', 'JetBrains Mono', 'Press Start 2P', 'Noto Sans', 'Helvetica', 'Helvetica Neue', 'SF Pro Display', 'Menlo'];
  const SWATCHES = ['#ffffff', '#e9ecf2', '#15171c', '#000000', '#1f2430', '#7c4dff', '#5b8cff', '#2bd4c6', '#53fc18',
    '#ffca28', '#ff7a45', '#ff4e7a'];
  const HIDE_PRESETS = [0, 5, 10, 15, 20, 30, 45, 60, 120, 300, 600];
  // Fields that only matter for some looks are hidden otherwise.
  const WHEN = {
    namew: l => l.theme === 'columns',
    nameCustom: l => l.nameColor === 'custom',
    borderColor: l => Number(l.border) > 0,
    accentColor: l => l.accent === 'custom',
    accentSide: l => l.accent !== 'none',
    accentShape: l => l.accent !== 'none',
    accentWidth: l => l.accent !== 'none',
    accentRound: l => l.accent !== 'none' && l.accentShape === 'bar',
    shadowColor: l => Number(l.shadow) > 0,
    featLayout: l => l.featured !== 'off',
    featSpace: l => l.featured !== 'off' && l.featLayout === 'reserve',
    comboSpace: l => l.comboLayout === 'reserve',
    comboTintColor: l => l.comboTint === 'custom',
  };
  const CSS_CLASSES = ['msg', 'meta', 'name', 'text', 'badge', 'platform-icon', 'emote', 'reply', 'event',
    'ev-superchat', 'ev-sub', 'ev-raid', 'ev-label', 'platform-twitch', 'combo', 'chat-featured', 'chat-combos', 'chat'];
  const FONT_RX = /^[\p{L}\p{N} _-]{1,40}$/u;
  const t = (k, p) => I18n.t(k, p);
  const tt = k => (I18n.has(k) ? I18n.t(k) : '');

  // Survives remounts (a language change remounts the section).
  const keep = { sel: null, view: 'gallery', groups: null, bg: null };

  // ---------------------------------------------------------------- small helpers
  // The settings every chat shares (Chat on stream), laid over any look shown here.
  const chatShared = () => {
    const p = V && V.ctx && V.ctx.prefs;
    return Object.assign({}, p && p.chat, p && typeof p.featuredOn === 'boolean' ? { featuredOn: p.featuredOn } : null);
  };
  const featuredOff = () => !!(V && V.ctx && V.ctx.prefs && V.ctx.prefs.featuredOn === false);
  const clone = o => JSON.parse(JSON.stringify(o));
  function readStore(key, def) {
    try { const v = JSON.parse(localStorage.getItem(key) || 'null'); return v && typeof v === 'object' ? v : def; } catch (e) { return def; }
  }
  function writeStore(key, v) { try { localStorage.setItem(key, JSON.stringify(v)); } catch (e) { /* private mode */ } }
  const uiPrefs = () => readStore(PREFS_KEY, {});
  function saveUiPrefs(patch) { writeStore(PREFS_KEY, Object.assign(uiPrefs(), patch)); }

  // ---------------------------------------------------------------- sample messages
  // Emotes are small inline pictures: no network, nothing to wait for.
  const svgUrl = s => 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">' + s + '</svg>');
  const EMOTE = {
    smile: svgUrl('<circle cx="16" cy="16" r="14" fill="#ffcf3f"/><circle cx="16" cy="16" r="14" fill="none" stroke="#c98a00" stroke-width="1.5"/>' +
      '<ellipse cx="11" cy="13" rx="2" ry="3" fill="#3b2a00"/><ellipse cx="21" cy="13" rx="2" ry="3" fill="#3b2a00"/>' +
      '<path d="M9 19c2.2 4 11.8 4 14 0" fill="none" stroke="#3b2a00" stroke-width="2.4" stroke-linecap="round"/>'),
    heart: svgUrl('<path d="M16 28S3 20.2 3 11.6C3 7.4 6.2 4.5 9.8 4.5c2.6 0 4.8 1.5 6.2 3.7 1.4-2.2 3.6-3.7 6.2-3.7 3.6 0 6.8 2.9 6.8 7.1C29 20.2 16 28 16 28z" fill="#ff4e7a"/>' +
      '<path d="M8.5 9.5c.8-1.5 2.4-2.2 3.8-1.8" fill="none" stroke="#fff" stroke-opacity=".7" stroke-width="2" stroke-linecap="round"/>'),
    wow: svgUrl('<circle cx="16" cy="16" r="14" fill="#7c9bff"/><circle cx="16" cy="16" r="14" fill="none" stroke="#3b54b8" stroke-width="1.5"/>' +
      '<circle cx="10.5" cy="12.5" r="3.2" fill="#fff"/><circle cx="21.5" cy="12.5" r="3.2" fill="#fff"/><circle cx="10.5" cy="13" r="1.6" fill="#16204a"/>' +
      '<circle cx="21.5" cy="13" r="1.6" fill="#16204a"/><ellipse cx="16" cy="22" rx="3.4" ry="4" fill="#16204a"/>'),
    gg: svgUrl('<rect x="2" y="5" width="28" height="22" rx="6" fill="#2bd4c6"/><rect x="2" y="5" width="28" height="22" rx="6" fill="none" stroke="#0f8076" stroke-width="1.5"/>' +
      '<text x="16" y="21.5" font-family="Arial,sans-serif" font-size="13" font-weight="900" text-anchor="middle" fill="#063b36">GG</text>'),
  };
  const emote = (name, url) => ({ t: 'emote', name, url });
  const text = v => ({ t: 'text', v });

  function sampleMessages(rich) {
    const now = Date.now();
    const s = k => t('styles.sample.' + k);
    const all = [
      { id: 's1', platform: 'twitch', user: { name: s('name1'), color: '#ff7a45', badges: [{ type: 'subscriber' }] },
        parts: [text(s('text1') + ' '), emote('chatSmile', EMOTE.smile)] },
      { id: 's2', platform: 'youtube', user: { name: '@' + s('name2'), color: '#5fb8ff', badges: [{ type: 'moderator' }] },
        parts: [text(s('text2'))] },
      { id: 's3', platform: 'twitch', rich: true, user: { name: s('name3'), color: '#9adf6a', badges: [{ type: 'vip' }] },
        reply: s('name2'), parts: [text(s('text3'))] },
      { id: 's4', platform: 'kick', rich: true, user: { name: s('name4'), color: '#c792ea', badges: [{ type: 'og' }, { type: 'subscriber' }] },
        parts: [text(s('text4'))] },
      { id: 's5', platform: 'twitch', rich: true, user: { name: s('name5'), color: '#ff6fa8', badges: [] },
        parts: [emote('chatWow', EMOTE.wow), text(' '), emote('chatHeart', EMOTE.heart), text(' '), emote('chatGG', EMOTE.gg)] },
      { id: 's6', platform: 'youtube', rich: true, user: { name: '@' + s('name6'), color: '#7fd1ff', badges: [] },
        parts: [text(s('text6'))] },
      { id: 's7', platform: 'youtube', user: { name: '@' + s('name7'), color: '#ffca28', badges: [{ type: 'member' }] },
        event: { type: 'superchat', label: s('event7'), color: '#ffca28' }, parts: [text(s('text7'))] },
    ];
    const list = all.filter(m => rich || !m.rich);
    return list.map((m, i) => Object.assign(m, { channel: 'preview', ts: now - (list.length - i) * 1000 }));
  }
  function featuredMessage() {
    return { id: 'sf', platform: 'twitch', channel: 'preview', ts: Date.now(),
      user: { name: t('styles.sample.name1'), color: '#ff7a45', badges: [{ type: 'subscriber' }] },
      parts: [text(t('styles.sample.featured') + ' '), emote('chatHeart', EMOTE.heart)] };
  }

  // ---------------------------------------------------------------- stage: the real engine in a frame
  // Backdrops live inside the frame: the frame itself stays transparent-free and needs no
  // colour-scheme tricks.
  const STAGE_CSS = [
    'html,body{margin:0;height:100%;overflow:hidden}',
    'body{background:#14161b}',
    '#chat{height:100%}',
    // dark: a transparent-looking checkerboard, like OBS shows an empty area
    'html[data-bg="dark"] body{background:repeating-conic-gradient(#1b1e24 0 25%,#14161b 0 50%) 0 0/24px 24px}',
    // bright: a sunny, snowy scene: the hardest case for white text
    'html[data-bg="bright"] body{background:' +
      'radial-gradient(circle at 82% 16%,#fffbe6 0 7%,rgba(255,251,230,0) 16%),' +
      'radial-gradient(ellipse 60% 22% at 22% 30%,rgba(255,255,255,.95) 0 55%,rgba(255,255,255,0) 72%),' +
      'radial-gradient(ellipse 120% 40% at 30% 100%,#ffffff 0 45%,rgba(255,255,255,0) 46%),' +
      'radial-gradient(ellipse 90% 35% at 90% 100%,#eef3f8 0 50%,rgba(238,243,248,0) 51%),' +
      'linear-gradient(180deg,#a9d3ff 0%,#d8ecff 48%,#f4f8fc 66%,#e6edf4 100%)}',
    // busy: a colourful game frame with light and dark patches, stripes and a HUD
    'html[data-bg="busy"] body{background:' +
      'linear-gradient(90deg,rgba(255,64,64,.9) 0 34%,rgba(0,0,0,0) 34%) 14px calc(100% - 16px)/130px 8px no-repeat,' +
      'linear-gradient(rgba(0,0,0,.45),rgba(0,0,0,.45)) 10px calc(100% - 12px)/138px 16px no-repeat,' +
      'radial-gradient(circle at 78% 20%,#fff3b0 0 5%,rgba(255,243,176,.55) 9%,rgba(255,243,176,0) 22%),' +
      'radial-gradient(ellipse 26% 9% at 26% 24%,rgba(255,255,255,.92) 0,rgba(255,255,255,.5) 55%,rgba(255,255,255,0) 100%),' +
      'radial-gradient(ellipse 16% 6% at 52% 14%,rgba(255,255,255,.8) 0,rgba(255,255,255,0) 100%),' +
      'radial-gradient(circle at 12% 74%,#2b6a1d 0 7%,rgba(43,106,29,0) 7.5%),' +
      'radial-gradient(circle at 20% 82%,#3f9a2a 0 6%,rgba(63,154,42,0) 6.5%),' +
      'linear-gradient(118deg,rgba(0,0,0,0) 0 52%,rgba(24,20,40,.65) 52% 60%,rgba(0,0,0,0) 60%),' +
      'repeating-linear-gradient(90deg,rgba(255,255,255,.16) 0 2px,rgba(255,255,255,0) 2px 46px),' +
      'radial-gradient(ellipse 80% 30% at 60% 72%,#e8c66a 0 40%,rgba(232,198,106,0) 70%),' +
      'linear-gradient(162deg,#5fa2dc 0%,#a6d0a2 34%,#4f8a2f 50%,#9a6a3c 70%,#3a3230 100%)}',
  ].join('');
  const STAGE_DOC = '<!doctype html><html class="overlay-page" data-bg="dark"><head><meta charset="utf-8">' +
    '<link rel="stylesheet" href="/css/chat.css"><style>' + STAGE_CSS + '</style></head>' +
    '<body><main id="chat"></main><script src="/js/icons.js"></script><script src="/js/chat-core.js"></script></body></html>';

  // host: an element sized by CSS; the frame is drawn `virtualW` wide (at least) and scaled to fit.
  function makeStage(host, o) {
    const frame = document.createElement('iframe');
    frame.className = 'sty-frame';
    frame.setAttribute('aria-hidden', 'true');
    frame.setAttribute('tabindex', '-1');
    frame.setAttribute('title', '');
    frame.setAttribute('loading', 'eager');
    let win = null, chat = null, chatEl = null;
    let look = o.look || {};
    let bg = o.bg || 'dark';
    let featured = null;
    let dead = false;
    const messages = o.messages;
    const toFrame = v => win.JSON.parse(JSON.stringify(v));
    // The preview keeps its messages; the chat settings (Chat on stream) apply as on stream.
    const shownLook = () => Object.assign({}, look, chatShared(), { hide: 0 });

    function create() {
      chatEl.textContent = '';
      chat = win.Chat.create(chatEl, { mode: 'overlay' });
    }
    frame.addEventListener('load', () => {
      if (dead) return;
      win = frame.contentWindow;
      if (!win || !win.Chat) return;
      win.document.documentElement.setAttribute('data-bg', bg);
      chatEl = win.document.getElementById('chat');
      create();
      chat.init(toFrame({ history: messages(), featured: featured ? { current: featured } : null }), { look: toFrame(shownLook()) });
      frame.classList.add('ready');
      if (o.onReady) o.onReady();
    });
    frame.srcdoc = STAGE_DOC;
    host.appendChild(frame);

    function fit() {
      const w = host.clientWidth, hh = host.clientHeight;
      if (!w || !hh) return;
      // At least `virtualW` wide, and tall enough for `virtualH` (a miniature shows all its messages).
      const vw = Math.max(w, o.virtualW || w, o.virtualH ? Math.round(w * o.virtualH / hh) : 0);
      const s = w / vw;
      frame.style.width = vw + 'px';
      frame.style.height = Math.ceil(hh / s) + 'px';
      frame.style.transform = s === 1 ? '' : 'scale(' + s + ')';
    }
    fit();

    let replayTimers = [], comboTimers = [];
    return {
      frame,
      fit,
      get ready() { return !!chat; },
      setLook(l) {
        look = l || {};
        if (chat) chat.setLook(toFrame(shownLook()));
      },
      setBg(b) {
        bg = b;
        if (win) win.document.documentElement.setAttribute('data-bg', b);
      },
      setFeatured(on) {
        featured = on ? featuredMessage() : null;
        if (chat) chat.setFeatured(toFrame(featured ? { current: featured } : null));
      },
      // The "×N" combo, played out: one message that more and more people repeat. The stage
      // counts repeats like the stream does when the Spam tab's combo is on.
      demoCombo(on) {
        comboTimers.forEach(clearTimeout);
        comboTimers = [];
        if (!on || !chat) return;
        chat.setFilters(toFrame({ antispam: { combo: 'count', comboWindow: 600 } }));
        const names = ['night_owl', 'kot_v_sapogah', 'Pixel_Pirate', 'lena', 'xX_sn1per_Xx', 'graphics_nerd', 'StarDust'];
        const colors = ['#4adb8b', '#f5bb45', '#ff7a45', '#5fb8ff', '#c792ea', '#ff4e7a', '#7aa2ff'];
        const stamp = Date.now().toString(36);
        let n = 0;
        const tick = () => {
          if (!chat) return;
          n++;
          chat.add(toFrame({ id: 'combo-' + stamp + '-' + n, ts: Date.now(), platform: 'twitch', channel: 'sample',
            rk: 'demo:' + stamp, user: { name: names[n % names.length], color: colors[n % colors.length] },
            parts: [{ t: 'text', v: 'GG ' }, { t: 'emote', name: 'gg', url: EMOTE.gg }] }));
          if (n < 16) comboTimers.push(setTimeout(tick, n < 3 ? 900 : n < 9 ? 420 : 260));
        };
        tick();
      },
      // Draws the messages again, one after another, with the style's entrance.
      replay() {
        if (!chat) return;
        replayTimers.forEach(clearTimeout);
        replayTimers = [];
        chat.destroy();
        create();
        chat.setLook(toFrame(shownLook()), true);
        if (featured) chat.setFeatured(toFrame({ current: featured }));
        const list = messages();
        const stamp = Date.now().toString(36);
        list.forEach((m, i) => {
          replayTimers.push(setTimeout(() => {
            if (!chat) return;
            m.id += '-' + stamp;
            m.ts = Date.now();
            chat.add(toFrame(m));
          }, 120 + i * 260));
        });
      },
      destroy() {
        dead = true;
        replayTimers.forEach(clearTimeout);
        comboTimers.forEach(clearTimeout);
        try { if (chat) chat.destroy(); } catch (e) { /* frame gone */ }
        chat = null;
        frame.remove();
      },
    };
  }

  // ---------------------------------------------------------------- fonts
  let fontCtx = null;
  const fontCache = new Map();
  // document.fonts.check() answers true for any font it does not manage (every installed one),
  // so availability is measured: a font that changes the width of a sample text exists.
  function fontAvailable(name) {
    if (BUNDLED_FONTS.includes(name)) return true;
    if (fontCache.has(name)) return fontCache.get(name);
    if (!fontCtx) fontCtx = document.createElement('canvas').getContext('2d');
    const sample = 'mmmmmmmmmmlli1WwQ@#ЖжЯя';
    let found = false;
    for (const base of ['monospace', 'serif', 'sans-serif']) {
      fontCtx.font = '32px ' + base;
      const a = fontCtx.measureText(sample).width;
      fontCtx.font = '32px "' + name.replace(/["\\]/g, '') + '", ' + base;
      const b = fontCtx.measureText(sample).width;
      if (Math.abs(a - b) > 0.3) { found = true; break; }
    }
    fontCache.set(name, found);
    return found;
  }
  let fontList = null;
  function installedFonts() {
    if (!fontList) {
      fontList = FONTS.filter(f => fontAvailable(f)).sort((a, b) => a.localeCompare(b));
      for (const f of BUNDLED_FONTS) if (!fontList.includes(f)) fontList.push(f);
    }
    return fontList;
  }

  // ---------------------------------------------------------------- the view (one per mount)
  let V = null;

  function styleById(id) { return V.styles.find(s => s.id === id) || null; }
  const builtins = () => V.styles.filter(s => s.builtin);
  const mine = () => V.styles.filter(s => !s.builtin);
  // ---------------- the chats in OBS
  // V.sources: the host's chat sources [{id, name, scenes, width, height, style, selected}]; an
  // empty `style` follows the plugin's style (V.defaultStyle), so does one naming a deleted style.
  const chats = () => (V && V.sources) || [];
  const styleOf = src => (src.style && styleById(src.style) ? src.style : V.defaultStyle);
  const usersOf = id => chats().filter(src => styleOf(src) === id);
  const quoted = name => t('styles.quoted', { name });
  // Who uses a style, said plainly; '' when nothing does.
  function usedByText(id) {
    const all = chats();
    if (!all.length) return id === V.defaultStyle ? t('styles.usedBy.new') : '';
    const users = usersOf(id);
    if (!users.length) return '';
    if (users.length === all.length && all.length > 1) return t('styles.usedBy.all');
    return t('styles.usedBy.some', { names: users.map(src => quoted(src.name)).join(', ') });
  }
  const isUsed = id => usedByText(id) !== '';
  const field = key => V.schema.find(f => f.key === key);

  function fullLook(look) {
    const out = {};
    for (const f of V.schema) out[f.key] = look && look[f.key] !== undefined ? look[f.key] : f.default;
    return out;
  }

  // ---------------- origins (for Reset)
  function origins() { return readStore(ORIGINS_KEY, {}); }
  function setOrigin(id, o) {
    const all = origins();
    all[id] = o;
    // Forget origins of styles that no longer exist.
    if (V) for (const k of Object.keys(all)) if (!styleById(k) && k !== id) delete all[k];
    writeStore(ORIGINS_KEY, all);
  }
  // → { name, look } of the style `st` was made from, or null.
  function originOf(st) {
    if (!st || st.builtin) return null;
    const o = origins()[st.id];
    if (o && o.from) {
      const src = styleById(o.from);
      if (src) return { name: src.name, look: src.look };
    }
    if (o && o.look && typeof o.look === 'object') return { name: o.name || st.name, look: o.look };
    // Made in another browser: "My style: Neon" was made from "Neon".
    for (const b of builtins()) {
      const n = t('styles.forkName', { name: b.name });
      if (st.name === n || st.name.indexOf(n + ' ') === 0) return { name: b.name, look: b.look };
    }
    return null;
  }

  function uniqueName(base) {
    const taken = new Set(V.styles.map(s => s.name.toLowerCase()));
    const cut = s => Array.from(s).slice(0, 40).join('').trim();
    let name = cut(base);
    for (let n = 2; taken.has(name.toLowerCase()) && n < 200; n++) {
      const suffix = ' ' + n;
      name = Array.from(base).slice(0, 40 - suffix.length).join('').trim() + suffix;
    }
    return name;
  }

  // ---------------------------------------------------------------- mount
  function mount(el, ctx) {
    document.body.classList.add('sty-page');
    const p = uiPrefs();
    V = {
      ctx, el,
      schema: null, styles: [], defaultStyle: '',
      sources: Array.isArray(ctx.chatSources) ? ctx.chatSources.slice() : null,
      target: null, lastSelected: null, hd: null,
      selId: null, draft: null,
      bg: keep.bg || p.bg || 'dark',
      view: keep.view,
      open: new Set(keep.groups || p.groups || ['layout']),
      cards: new Map(), live: [],
      stage: null, controls: new Map(),
      save: { timer: 0, inflight: false, again: false, last: 0, pending: false, failed: false },
      forkNote: null,
      offs: [], timers: [],
      ro: null, io: null, miniRo: null,
      layout: '',
    };
    el.classList.add('sty-section');
    el.appendChild(h('div.sty-loading', [h('span.skeleton.block'), h('span.skeleton.block'), h('span.skeleton.short')]));
    ctx.on('styles', onStylesEvent);
    ctx.on('online', () => { if (V && !V.schema) load(); });
    // Chat settings or "show on screen" changed in Chat on stream: the preview and the groups follow.
    let featWas = featuredOff();
    ctx.on('prefs', () => {
      if (!V || !V.schema) return;
      if (featuredOff() !== featWas) { featWas = featuredOff(); renderControls(); }
      if (V.stage) V.stage.setLook(V.draft);
    });
    ctx.on('sources', list => {
      if (!V || !Array.isArray(list)) return;
      V.sources = list.slice();
      if (V.schema) { renderGallery(); renderHead(); }
    });
    if (!V.sources) loadSources();
    load();
  }

  async function load() {
    const my = V;
    const r = await Api.get('/api/styles');
    if (V !== my) return;
    if (!r || r.ok === false || !Array.isArray(r.schema) || !Array.isArray(r.styles)) {
      V.el.textContent = '';
      V.el.appendChild(h('div.empty', [icon('palette', 24), h('p', { text: (r && r.error) || t('common.error.load') }),
        h('button.btn', { type: 'button', i18n: 'common.retry', on: { click: load } })]));
      return;
    }
    V.schema = r.schema.filter(f => f && typeof f.key === 'string');
    V.styles = r.styles;
    V.defaultStyle = r.defaultStyle;
    let sel = keep.sel && styleById(keep.sel) ? keep.sel : (styleById(V.defaultStyle) ? V.defaultStyle : (V.styles[0] && V.styles[0].id));
    build();
    if (sel) select(sel, { keepView: true });
    // The style in use is where the gallery opens: no scrolling to find it.
    requestAnimationFrame(() => {
      const c = V && V.cards.get(V.defaultStyle);
      if (!c || !c.el.offsetParent) return;
      const r = c.el.getBoundingClientRect();
      if (r.top < 0 || r.bottom > innerHeight) c.el.scrollIntoView({ block: 'center' });
    });
  }

  async function loadSources() {
    const my = V;
    const r = await Api.get('/api/chat-sources');
    if (V !== my || !r || r.ok === false || !Array.isArray(r.sources)) return;
    V.sources = r.sources;
    if (V.schema) { renderGallery(); renderHead(); }
  }

  function unmount() {
    if (!V) return;
    flushSave();
    document.body.classList.remove('sty-page');
    for (const c of V.cards.values()) if (c.mini) c.mini.destroy();
    if (V.stage) V.stage.destroy();
    if (V.ro) V.ro.disconnect();
    if (V.io) V.io.disconnect();
    if (V.miniRo) V.miniRo.disconnect();
    window.removeEventListener('resize', onWinResize);
    V.timers.forEach(clearTimeout);
    keep.sel = V.selId;
    keep.view = V.view;
    keep.groups = Array.from(V.open);
    keep.bg = V.bg;
    V = null;
  }

  // ---------------------------------------------------------------- layout
  function build() {
    const el = V.el;
    el.textContent = '';
    V.root = h('div.sty');
    V.gallery = h('div.sty-gallery', { role: 'region', 'aria-label': t('styles.title') });
    V.editor = h('div.sty-editor');
    V.root.append(V.gallery, V.editor);
    el.appendChild(V.root);

    // gallery
    // The styles in use come first, in a block of their own: what is on stream is seen at once.
    V.gridUsed = h('div.sty-grid', { role: 'list' });
    V.usedHead = h('div.sty-ghead', [h('h2', { i18n: 'styles.used' })]);
    V.gridBuiltin = h('div.sty-grid', { role: 'list' });
    V.gridMine = h('div.sty-grid', { role: 'list' });
    V.mineEmpty = h('p.sty-mine-empty.hint', { i18n: 'styles.mine.empty' });
    const importBtn = h('button.btn.ghost.small', { type: 'button', on: { click: pickImport } },
      [icon('upload', 16), h('span', { i18n: 'common.import' })]);
    const newBtn = h('button.btn.small.primary', { type: 'button', on: { click: createOwn } },
      [icon('plus', 16), h('span', { i18n: 'styles.new' })]);
    V.fileInput = h('input', { type: 'file', accept: '.json,application/json', hidden: true, on: { change: onImportFile } });
    V.gallery.append(
      V.usedHead, V.gridUsed,
      h('div.sty-ghead', [h('h2', { i18n: 'styles.builtin' })]), V.gridBuiltin,
      h('div.sty-ghead', [h('h2', { i18n: 'styles.mine' }), h('div.sty-ghead-actions', [newBtn, importBtn])]), V.gridMine, V.mineEmpty, V.fileInput);

    // editor
    V.head = h('div.sty-ehead');
    V.stageBox = h('div.sty-stagebox');
    V.stageHost = h('div.sty-stage', { role: 'img', 'aria-label': t('styles.preview') });
    V.stageMsg = h('p.sty-stage-msg', { hidden: true });
    V.stageHost.appendChild(V.stageMsg);
    V.stageBox.append(stageBar(), V.stageHost);
    V.controlsBox = h('div.sty-controls');
    V.editor.append(V.head, V.stageBox, V.controlsBox);

    V.io = new IntersectionObserver(onCardsVisible, { rootMargin: '40px 0px' });
    V.miniRo = new ResizeObserver(entries => {
      for (const e of entries) {
        const c = e.target._card;
        if (c && c.mini) c.mini.fit();
      }
    });
    // Only a change of width can change the layout: opening a group of controls makes the page
    // taller, and redoing the layout for that made every open and close stutter.
    V.ro = new ResizeObserver(() => {
      const w = V && V.el ? V.el.clientWidth : 0;
      if (w === V.roWidth) return;
      V.roWidth = w;
      relayout();
    });
    V.ro.observe(V.el);
    window.addEventListener('resize', onWinResize);

    renderGallery();
    renderControls();
    relayout();
  }

  function onWinResize() { if (!V) return; stickyTop(); if (V.stage) V.stage.fit(); }

  function relayout() {
    if (!V || !V.root) return;
    const w = V.el.clientWidth;
    const mode = w >= 700 ? (w >= 1060 ? 'xwide' : 'wide') : 'narrow';
    if (mode !== V.layout) {
      V.layout = mode;
      V.root.classList.toggle('is-narrow', mode === 'narrow');
      V.root.classList.toggle('is-wide', mode !== 'narrow');
      V.root.classList.toggle('is-xwide', mode === 'xwide');
      applyView();
    }
    stickyTop();
    if (V.stage) V.stage.fit();
    fitSegs();
  }

  // The sticky preview sits under the shell's top bar when that bar is shown.
  function stickyTop() {
    const top = document.getElementById('top');
    let y = 0;
    if (top && getComputedStyle(top).display !== 'none') y = top.getBoundingClientRect().height;
    V.root.style.setProperty('--sty-top', Math.round(y) + 'px');
  }

  function applyView() {
    const narrow = V.layout === 'narrow';
    V.root.classList.toggle('show-editor', narrow && V.view === 'editor');
    V.root.classList.toggle('show-gallery', narrow && V.view !== 'editor');
    renderHead();
    if (V.stage) V.stage.fit();
  }

  function setView(view) {
    V.view = view;
    applyView();
    window.scrollTo(0, 0);
    if (view === 'gallery') {
      const c = V.cards.get(V.selId);
      if (c) setTimeout(() => { if (V) c.btn.focus({ preventScroll: false }); }, 0);
    }
  }

  // ---------------------------------------------------------------- gallery
  function renderGallery() {
    // In use: the plugin's style first, then the ones chats picked themselves.
    const used = V.styles.filter(st => isUsed(st.id))
      .sort((a, b) => (b.id === V.defaultStyle) - (a.id === V.defaultStyle));
    const usedIds = new Set(used.map(st => st.id));
    const rest = list => list.filter(st => !usedIds.has(st.id));
    const all = new Set(V.styles.map(st => st.id));
    syncGrid(V.gridUsed, used, all);
    syncGrid(V.gridBuiltin, rest(builtins()), all);
    syncGrid(V.gridMine, rest(mine()), all);
    V.usedHead.hidden = V.gridUsed.hidden = !used.length;
    V.mineEmpty.hidden = mine().length > 0;
    for (const c of V.cards.values()) updateCard(c);
  }

  // Puts the cards of `list` into `grid` in that order. A card moves only when its place
  // changes (moving a frame reloads it); a card no list wants any more is dropped.
  function syncGrid(grid, list, wantedAnywhere) {
    for (const node of Array.from(grid.children)) {
      if (!wantedAnywhere.has(node.dataset.id)) dropCard(node.dataset.id);
    }
    let prev = null;
    for (const st of list) {
      let c = V.cards.get(st.id);
      if (!c) {
        c = makeCard(st);
        V.cards.set(st.id, c);
        V.io.observe(c.el);
      }
      const at = prev ? prev.nextSibling : grid.firstChild;
      if (c.el !== at) grid.insertBefore(c.el, at);
      prev = c.el;
    }
  }

  function dropCard(id) {
    const c = V.cards.get(id);
    if (!c) return;
    if (c.mini) killMini(c);
    V.io.unobserve(c.el);
    c.el.remove();
    V.cards.delete(id);
  }

  function makeCard(st) {
    const c = { id: st.id, visible: false, seen: 0, mini: null };
    c.miniHost = h('div.sty-mini', { 'aria-hidden': 'true', dataset: { bg: V.bg } });
    c.miniHost._card = c;
    c.miniHost.addEventListener('click', () => pick(c.id));
    c.name = h('span.sty-card-name');
    c.used = h('span.pill.small.sty-card-used', [icon('check', 12), h('span', { i18n: 'styles.inObs' })]);
    c.miniHost.appendChild(c.used);
    c.btn = h('button.sty-card-btn', { type: 'button', on: { click: () => pick(c.id) } }, c.name);
    c.more = h('button.btn.icon.small.ghost.sty-card-more', { type: 'button', 'aria-haspopup': 'menu' }, icon('more', 18));
    c.more.addEventListener('click', e => { e.stopPropagation(); openMenu(c.more, c.id); });
    c.el = h('div.sty-card', { role: 'listitem', dataset: { id: st.id } }, [c.miniHost, h('div.sty-card-foot', [c.btn, c.more])]);
    return c;
  }

  function updateCard(c) {
    const st = styleById(c.id);
    if (!st) return;
    c.name.textContent = st.name;
    c.name.title = st.name;
    const usedBy = usedByText(st.id);
    c.used.hidden = !usedBy;
    c.used.title = usedBy;
    const on = st.id === V.selId;
    c.el.classList.toggle('on', on);
    c.btn.setAttribute('aria-pressed', String(on));
    c.btn.setAttribute('aria-label', st.name + (usedBy ? ' · ' + usedBy : ''));
    c.more.setAttribute('aria-label', t('styles.menu', { name: st.name }));
    c.miniHost.dataset.bg = V.bg;
    if (c.mini) c.mini.setLook(on && V.draft ? V.draft : st.look);
  }

  function onCardsVisible(entries) {
    const now = performance.now();
    for (const e of entries) {
      const c = V.cards.get(e.target.dataset.id);
      if (!c) continue;
      c.visible = e.isIntersecting;
      if (c.visible) c.seen = now;
    }
    for (const c of V.cards.values()) if (c.visible && !c.mini) wakeMini(c);
  }

  function wakeMini(c) {
    if (V.live.length >= MAX_LIVE) {
      // Drop the frame seen longest ago that is out of view.
      const old = V.live.filter(x => !x.visible).sort((a, b) => a.seen - b.seen)[0];
      if (!old) return;
      killMini(old);
    }
    const st = styleById(c.id);
    if (!st) return;
    c.mini = makeStage(c.miniHost, {
      look: st.id === V.selId && V.draft ? V.draft : st.look,
      bg: V.bg, virtualW: MINI_W, virtualH: MINI_H, messages: () => sampleMessages(false),
    });
    V.live.push(c);
    V.miniRo.observe(c.miniHost);
  }

  function killMini(c) {
    if (!c.mini) return;
    c.mini.destroy();
    c.mini = null;
    V.miniRo.unobserve(c.miniHost);
    V.live = V.live.filter(x => x !== c);
  }

  function pick(id) {
    select(id);
    if (V.layout === 'narrow') setView('editor');
  }

  // ---------------------------------------------------------------- selecting a style
  function select(id, o) {
    const st = styleById(id);
    if (!st) return;
    if (V.selId && V.selId !== id) flushSave();
    const prev = V.selId;
    V.selId = id;
    keep.sel = id;
    V.draft = fullLook(clone(st.look));
    if (prev !== id) {
      V.forkNote = null;
      // What "Undo changes" returns to: the style as it was when it was opened. `builtin`: the
      // first change makes a copy with another name, so the head keeps room for that from the start.
      V.opened = { id, look: clone(st.look), builtin: !!st.builtin };
    }
    if (!(o && o.keepView) && V.layout !== 'narrow') V.view = 'editor';
    for (const c of V.cards.values()) updateCard(c);
    const prevCard = prev && V.cards.get(prev);
    if (prevCard && prevCard.mini) { const ps = styleById(prev); if (ps) prevCard.mini.setLook(ps.look); }
    renderHead();
    syncControls();
    if (!V.stage) {
      V.stage = makeStage(V.stageHost, { look: V.draft, bg: V.bg, virtualW: STAGE_MIN_W, messages: () => sampleMessages(true),
        onReady: () => {
          if (!V) return;
          if (V.open.has('featured')) V.stage.setFeatured(true);
          if (V.open.has('combo')) V.stage.demoCombo(true);
        } });
    } else V.stage.setLook(V.draft);
    stageMessage();
    applyView();
  }

  // ---------------------------------------------------------------- editor head
  // A fixed structure that never changes height while a style is edited: the way back (narrow),
  // the name (up to two lines), one hint line, a bar with who uses the style, "Undo changes" (always
  // there, only enabled or not) and the menu, then the apply row: which chat, and a button that
  // names it. Built once; renderHead() only updates texts and states.
  function buildHead() {
    const hd = {};
    hd.back = h('button.btn.small.sty-back', { type: 'button', on: { click: () => setView('gallery') } },
      [icon('chevron-left', 16), h('span', { i18n: 'styles.all' })]);
    hd.name = h('h2.sty-ename');
    hd.sub = h('p.hint.sty-esub');
    hd.usedText = h('span.sty-used-text');
    hd.used = h('span.pill.sty-used', [icon('check', 14), hd.usedText]);
    hd.undo = h('button.btn.icon.small.sty-undo', { type: 'button', 'aria-label': t('styles.undo'), title: t('styles.undo'),
      disabled: true, on: { click: undoChanges } }, icon('undo', 18));
    hd.more = h('button.btn.icon.small.sty-emore', { type: 'button', 'aria-haspopup': 'menu' }, icon('more', 18));
    hd.more.addEventListener('click', () => { if (V.selId) openMenu(hd.more, V.selId); });
    hd.target = h('select.select.small.sty-target', { 'aria-label': t('styles.target.label'), title: t('styles.target.label') });
    hd.target.addEventListener('change', () => { V.target = hd.target.value; renderHead(); });
    hd.applyText = h('span.sty-apply-text');
    hd.apply = h('button.btn.primary.small.sty-apply-btn', { type: 'button', on: { click: applyStyle } }, [icon('screen', 16), hd.applyText]);
    V.head.textContent = '';
    V.head.append(hd.back, hd.name, hd.sub,
      h('div.sty-ebar', [hd.used, hd.undo, hd.more]),
      h('div.sty-apply', [hd.target, hd.apply]));
    V.hd = hd;
  }

  function renderHead() {
    if (!V || !V.head) return;
    const st = styleById(V.selId);
    V.head.hidden = !st;
    if (!st) return;
    if (!V.hd) buildHead();
    const hd = V.hd;
    hd.back.hidden = V.layout !== 'narrow';
    hd.name.textContent = st.name;
    hd.name.title = st.name;
    const origin = originOf(st);
    let sub = '';
    if (V.forkNote) sub = t('styles.fork.note', { name: V.forkNote });
    else if (st.builtin) sub = t('styles.sub.builtin');
    else if (origin) sub = t('styles.sub.from', { name: origin.name });
    hd.sub.textContent = sub || '\u00a0';
    hd.sub.title = sub;
    V.head.classList.toggle('reserve', !!(V.opened && V.opened.builtin));
    const usedBy = usedByText(st.id);
    hd.used.classList.toggle('ok', !!usedBy);
    hd.used.classList.toggle('outline', !usedBy);
    hd.usedText.textContent = usedBy || t('styles.usedBy.none');
    hd.used.title = usedBy || t('styles.usedBy.none');
    hd.more.setAttribute('aria-label', t('styles.menu', { name: st.name }));
    updateUndo();
    renderApply(st);
  }

  function updateUndo() {
    if (!V || !V.hd) return;
    const changed = !!(V.opened && V.opened.id === V.selId &&
      JSON.stringify(fullLook(clone(V.opened.look))) !== JSON.stringify(V.draft));
    V.hd.undo.disabled = !changed;
  }

  // ---------------- applying a style to chats
  const chatLabel = src => (src.selected ? t('styles.target.selected', { name: src.name }) : src.name);

  // Keeps the target valid: the only chat when there is one; otherwise what the person picked,
  // unless a chat was newly selected in OBS (that wins), or "All chats" when nothing fits.
  function pickTarget() {
    const all = chats();
    if (!all.length) { V.target = null; return; }
    if (all.length === 1) { V.target = all[0].id; return; }
    const sel = all.find(src => src.selected);
    const selId = sel ? sel.id : null;
    if (selId && selId !== V.lastSelected) V.target = selId;
    V.lastSelected = selId;
    if (!V.target || (V.target !== '*' && !all.some(src => src.id === V.target))) V.target = selId || '*';
  }

  function renderApply(st) {
    const hd = V.hd;
    pickTarget();
    const all = chats();
    const opts = all.length > 1 ? [{ v: '*', label: t('styles.target.all') }] : [];
    for (const src of all) opts.push({ v: src.id, label: chatLabel(src) });
    const sig = JSON.stringify(opts);
    if (hd.target.dataset.sig !== sig) {
      hd.target.textContent = '';
      for (const o of opts) hd.target.appendChild(h('option', { value: o.v, text: o.label }));
      hd.target.dataset.sig = sig;
    }
    hd.target.hidden = !all.length;
    hd.target.disabled = all.length < 2;
    if (V.target) hd.target.value = V.target;
    let text, done;
    if (!all.length) {
      done = st.id === V.defaultStyle;
      text = t(done ? 'styles.apply.newDone' : 'styles.apply.new');
    } else if (V.target === '*') {
      done = all.every(src => styleOf(src) === st.id);
      text = t(done ? 'styles.apply.allDone' : 'styles.apply.all');
    } else {
      const src = all.find(x => x.id === V.target) || all[0];
      done = styleOf(src) === st.id;
      text = t(done ? 'styles.apply.done' : 'styles.apply.to', { name: src.name });
    }
    hd.applyText.textContent = text;
    hd.apply.title = text;
    hd.apply.disabled = done;
  }

  // ---------------------------------------------------------------- preview bar
  function stageBar() {
    const seg = h('div.seg.small.sty-bgseg', { role: 'radiogroup', 'aria-label': t('styles.preview.bg') });
    const opts = ['dark', 'bright', 'busy'];
    for (const b of opts) {
      const btn = h('button', { type: 'button', role: 'radio', dataset: { v: b } },
        [h('span.sty-bgdot', { dataset: { bg: b }, 'aria-hidden': 'true' }), h('span', { i18n: 'styles.bg.' + b })]);
      btn.addEventListener('click', () => setBg(b));
      seg.appendChild(btn);
    }
    radioKeys(seg, v => setBg(v));
    V.bgSeg = seg;
    syncSeg(seg, V.bg);
    const replay = h('button.btn.icon.small.ghost', { type: 'button', 'aria-label': t('styles.replay'), title: t('styles.replay') }, icon('play', 16));
    replay.addEventListener('click', () => { if (V.stage) V.stage.replay(); });
    return h('div.sty-stagebar', [seg, h('span.grow'), replay]);
  }

  function setBg(b) {
    V.bg = b;
    keep.bg = b;
    saveUiPrefs({ bg: b });
    syncSeg(V.bgSeg, b);
    if (V.stage) V.stage.setBg(b);
    for (const c of V.cards.values()) {
      c.miniHost.dataset.bg = b;
      if (c.mini) c.mini.setBg(b);
    }
  }

  function stageMessage() {
    const look = V.draft || {};
    let msg = '';
    if (look.p !== undefined && !String(look.p || '').trim()) msg = t('styles.preview.nothing');
    V.stageMsg.textContent = msg;
    V.stageMsg.hidden = !msg;
  }

  // ---------------------------------------------------------------- controls
  function renderControls() {
    const box = V.controlsBox;
    box.textContent = '';
    V.controls.clear();
    const byGroup = new Map();
    for (const f of V.schema) {
      // Chat settings live in Chat on stream; "show on screen" can be turned off as a whole.
      if (f.group === 'chat' || (f.group === 'featured' && featuredOff())) continue;
      const g = GROUPS.includes(f.group) ? f.group : 'advanced';
      if (!byGroup.has(g)) byGroup.set(g, []);
      byGroup.get(g).push(f);
    }
    // Tabs: every group is one click away and only one is open, so nothing hides far down a
    // long page. All panels are built once; switching only shows another one.
    const order = GROUPS.concat(Array.from(byGroup.keys()).filter(g => !GROUPS.includes(g)))
      .filter(g => byGroup.get(g) && byGroup.get(g).length);
    const tabs = h('div.sty-tabs', { role: 'tablist', 'aria-label': t('styles.tabs') });
    V.tabs = new Map();
    for (const g of order) {
      const body = h('div.group-body.sty-panel', { role: 'tabpanel', id: 'sty-panel-' + g, dataset: { group: g }, hidden: true });
      for (const f of byGroup.get(g)) {
        const ctl = makeControl(f);
        if (!ctl) continue;
        V.controls.set(f.key, ctl);
        body.appendChild(ctl.row);
      }
      const label = tt('styles.tab.' + g) || tt('styles.group.' + g) || g;
      const btn = h('button.sty-tab', { type: 'button', role: 'tab', 'aria-controls': 'sty-panel-' + g, dataset: { group: g },
        title: tt('styles.group.' + g) || label, on: { click: () => setTab(g, true) } }, [icon(groupIcon(g), 16), h('span', { text: label })]);
      tabs.appendChild(btn);
      V.tabs.set(g, { btn, body });
    }
    tabs.addEventListener('keydown', e => {
      const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      if (!d) return;
      const ids = Array.from(V.tabs.keys());
      const i = ids.indexOf(V.tab);
      if (i < 0) return;
      e.preventDefault();
      setTab(ids[(i + d + ids.length) % ids.length], true);
      V.tabs.get(V.tab).btn.focus();
    });
    box.appendChild(tabs);
    for (const { body } of V.tabs.values()) box.appendChild(body);
    syncControls();
    const first = Array.from(V.open).find(g => V.tabs.has(g)) || order[0];
    if (first) setTab(first, false);
  }

  // Shows one group of controls. `byUser`: remember it for the next visit.
  function setTab(g, byUser) {
    if (!V || !V.tabs || !V.tabs.has(g)) return;
    const was = V.tab;
    V.tab = g;
    V.open = new Set([g]);
    for (const [id, x] of V.tabs) {
      const on = id === g;
      x.btn.setAttribute('aria-selected', String(on));
      x.btn.tabIndex = on ? 0 : -1;
      x.body.hidden = !on;
    }
    if (byUser) {
      keep.groups = [g];
      saveUiPrefs({ groups: keep.groups });
    }
    // The preview shows what the open group is about.
    if (V.stage && was !== g) {
      if (g === 'featured' || was === 'featured') V.stage.setFeatured(g === 'featured');
      if (g === 'combo' || was === 'combo') V.stage.demoCombo(g === 'combo');
    }
    fitSegs(V.tabs.get(g).body);
  }

  function groupIcon(g) {
    return { layout: 'layers', background: 'image', text: 'edit', names: 'user', messages: 'filter', details: 'sliders',
      motion: 'play', featured: 'star', advanced: 'hash', stripe: 'menu', combo: 'zap' }[g] || 'sliders';
  }

  function syncControls() {
    if (!V.draft) return;
    for (const [key, ctl] of V.controls) ctl.set(V.draft[key]);
    applyWhen();
  }

  function applyWhen() {
    for (const [key, ctl] of V.controls) {
      const rule = WHEN[key];
      ctl.row.hidden = !!(rule && V.draft && !rule(V.draft));
    }
  }

  const label = key => tt('styles.field.' + key) || key;
  const hintOf = key => tt('styles.hint.' + key);
  const optLabel = (key, v) => tt('styles.option.' + key + '.' + v) || String(v);
  function unitOf(suffix) {
    if (!suffix) return '';
    return tt('styles.unit.' + suffix) || suffix;
  }

  let uid = 0;
  function fieldShell(f, control, o) {
    const id = 'sty-' + f.key + '-' + (++uid);
    const row = h('div.sty-field', { dataset: { key: f.key } });
    const lab = o && o.forId === null
      ? h('span.sty-label', { id: id + '-l', text: label(f.key) })
      : h('label.sty-label', { for: id, id: id + '-l', text: label(f.key) });
    const head = h('div.sty-fhead', [lab]);
    if (o && o.aside) head.appendChild(o.aside);
    row.appendChild(head);
    const hint = hintOf(f.key);
    if (hint && o && o.hintFirst) row.appendChild(h('p.hint.sty-hint-top', { text: hint }));
    if (control) row.appendChild(control);
    if (hint && !(o && o.hintFirst)) row.appendChild(h('p.hint', { text: hint }));
    return { row, id, labelId: id + '-l' };
  }

  function makeControl(f) {
    switch (f.kind) {
      case 'bool': return boolControl(f);
      case 'int':
        if (f.key === 'hide') return hideControl(f);
        if (intOptions(f)) return choiceControl(f, intOptions(f));
        return intControl(f);
      case 'choice': return choiceControl(f, (f.options || []).slice());
      case 'color': return colorControl(f);
      case 'font': return fontControl(f);
      case 'text': return textControl(f);
      case 'platforms': return platformsControl(f);
      default: return null;
    }
  }

  // An int field whose every value has a name in the dictionary is shown as a choice.
  function intOptions(f) {
    const step = f.step || 1;
    if (f.max == null || f.min == null || (f.max - f.min) / step > 12) return null;
    const out = [];
    for (let v = f.min; v <= f.max; v += step) {
      if (!I18n.has('styles.option.' + f.key + '.' + v)) return null;
      out.push(v);
    }
    return out;
  }

  function boolControl(f) {
    const id = 'sty-' + f.key + '-' + (++uid);
    const input = h('input.switch', { type: 'checkbox', id });
    input.addEventListener('change', () => change(f.key, input.checked, true));
    const hint = hintOf(f.key);
    const row = h('div.row.sty-sw', { dataset: { key: f.key } }, [
      h('label.row-label', { for: id }, [h('span.title', { text: label(f.key) }), hint ? h('span.hint', { text: hint }) : null]),
      h('div.row-control', input)]);
    return { row, set(v) { input.checked = !!v; } };
  }

  function intControl(f) {
    const min = Number(f.min), max = Number(f.max), step = Number(f.step) || 1;
    const range = h('input', { type: 'range', min: String(min), max: String(max), step: String(step) });
    const num = h('input.input.small.sty-num-input', { type: 'number', min: String(min), max: String(max), step: String(step), inputmode: 'numeric' });
    const unit = unitOf(f.suffix);
    const aside = h('div.sty-num', [num, h('span.sty-unit', { text: unit, 'aria-hidden': 'true' })]);
    const shell = fieldShell(f, h('div.range.sty-range', range), { aside });
    num.id = shell.id;
    range.setAttribute('aria-labelledby', shell.labelId);
    const clamp = v => Math.min(max, Math.max(min, Math.round(v / step) * step));
    const paint = v => range.style.setProperty('--p', ((v - min) / (max - min || 1) * 100).toFixed(1) + '%');
    function show(v) {
      range.value = String(v);
      if (document.activeElement !== num) num.value = String(v);
      paint(v);
      range.setAttribute('aria-valuetext', v + (unit ? ' ' + unit : ''));
    }
    range.addEventListener('input', () => { const v = Number(range.value); num.value = String(v); paint(v); change(f.key, v, false); });
    range.addEventListener('change', () => change(f.key, Number(range.value), true));
    const commit = () => {
      const raw = Number(num.value);
      if (num.value === '' || !Number.isFinite(raw)) { show(V.draft[f.key]); return; }
      const v = clamp(raw);
      num.value = String(v);
      range.value = String(v);
      paint(v);
      change(f.key, v, true);
    };
    num.addEventListener('change', commit);
    num.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); commit(); } });
    num.addEventListener('blur', () => show(V.draft[f.key]));
    return { row: shell.row, set(v) { show(Number(v)); } };
  }

  function hideControl(f) {
    const sel = h('select.select.sty-select');
    const note = h('p.hint.sty-hide-note', { hidden: true, text: t('styles.preview.hideNote') });
    const shell = fieldShell(f, sel);
    shell.row.appendChild(note);
    sel.id = shell.id;
    const fill = cur => {
      note.hidden = !cur;
      const vals = HIDE_PRESETS.slice();
      if (!vals.includes(cur)) { vals.push(cur); vals.sort((a, b) => a - b); }
      sel.textContent = '';
      for (const v of vals) {
        let txt;
        if (!v) txt = t('styles.hide.never');
        else if (v % 60 === 0) txt = I18n.n('styles.hide.min', v / 60);
        else txt = I18n.n('styles.hide.sec', v);
        sel.appendChild(h('option', { value: String(v), text: txt }));
      }
      sel.value = String(cur);
    };
    sel.addEventListener('change', () => change(f.key, Number(sel.value), true));
    return { row: shell.row, set(v) { fill(Number(v) || 0); } };
  }

  // ≤ 4 options: a segmented control (stacked when it does not fit); more: a select.
  function choiceControl(f, options) {
    const numeric = options.every(v => typeof v === 'number');
    const parse = s => (numeric ? Number(s) : s);
    // Long lists, and the four event kinds (four stacked button rows would fill a narrow dock),
    // are drop-downs.
    if (CHIP_KEYS.includes(f.key)) {
      const grid = h('div.sty-chips', { role: 'radiogroup' });
      for (const v of options) {
        const b = h('button.sty-chip', { type: 'button', role: 'radio', dataset: { v: String(v) }, text: optLabel(f.key, v) });
        // A click on the chosen one plays it again (the entrance, in the preview).
        b.addEventListener('click', () => {
          if (b.getAttribute('aria-checked') === 'true' && f.key === 'anim' && V.stage) V.stage.replay();
          else change(f.key, parse(b.dataset.v), true);
        });
        grid.appendChild(b);
      }
      radioKeys(grid, v => change(f.key, parse(v), true));
      const shell = fieldShell(f, grid, { forId: null });
      grid.setAttribute('aria-labelledby', shell.labelId);
      return { row: shell.row, set(v) { syncSeg(grid, String(v)); } };
    }
    if (options.length > 4 || /^ev[A-Z]/.test(f.key)) {
      const sel = h('select.select.sty-select');
      for (const v of options) sel.appendChild(h('option', { value: String(v), text: optLabel(f.key, v) }));
      const shell = fieldShell(f, sel);
      sel.id = shell.id;
      sel.addEventListener('change', () => change(f.key, parse(sel.value), true));
      return { row: shell.row, set(v) { sel.value = String(v); } };
    }
    const seg = h('div.seg.block.sty-seg', { role: 'radiogroup' });
    for (const v of options) {
      const b = h('button', { type: 'button', role: 'radio', dataset: { v: String(v) }, text: optLabel(f.key, v) });
      b.addEventListener('click', () => change(f.key, parse(b.dataset.v), true));
      seg.appendChild(b);
    }
    radioKeys(seg, v => change(f.key, parse(v), true));
    const shell = fieldShell(f, seg, { forId: null });
    seg.setAttribute('aria-labelledby', shell.labelId);
    // A label pointing at a radiogroup: move focus to the checked option on click.
    shell.row.querySelector('.sty-label').addEventListener('click', e => {
      e.preventDefault();
      const on = seg.querySelector('[aria-checked="true"]') || seg.firstChild;
      if (on) on.focus();
    });
    return { row: shell.row, seg, set(v) { syncSeg(seg, String(v)); } };
  }

  function syncSeg(seg, v) {
    for (const b of seg.children) {
      const on = b.dataset.v === String(v);
      b.setAttribute('aria-checked', String(on));
      b.tabIndex = on ? 0 : -1;
    }
    if (!seg.querySelector('[aria-checked="true"]') && seg.firstChild) seg.firstChild.tabIndex = 0;
  }

  // Arrow keys move between the options of a radio group and choose.
  function radioKeys(seg, choose) {
    seg.addEventListener('keydown', e => {
      const keys = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };
      if (!(e.key in keys) && e.key !== 'Home' && e.key !== 'End') return;
      const items = Array.from(seg.children);
      let i = items.indexOf(document.activeElement);
      if (i < 0) return;
      e.preventDefault();
      if (e.key === 'Home') i = 0;
      else if (e.key === 'End') i = items.length - 1;
      else i = (i + keys[e.key] + items.length) % items.length;
      items[i].focus();
      choose(items[i].dataset.v);
    });
  }

  // Segmented controls that do not fit their width are stacked (a list of choices).
  // Segmented buttons that do not fit in one row are stacked. All of them are measured in one
  // pass (write, then read, then write), so the page is laid out once, not once per control.
  function fitSegs(within) {
    if (!V) return;
    const segs = [];
    for (const ctl of V.controls.values()) {
      const seg = ctl.seg;
      if (seg && (!within || within.contains(seg)) && seg.offsetParent) segs.push(seg); // hidden: measured when shown
    }
    for (const seg of segs) { seg.classList.remove('sty-stack'); seg.classList.add('sty-measure'); }
    const over = segs.map(seg => {
      let need = 6;
      for (const b of seg.children) need += b.offsetWidth + 2;
      return need + 4 * seg.children.length > seg.clientWidth;
    });
    segs.forEach((seg, i) => {
      seg.classList.remove('sty-measure');
      if (over[i]) seg.classList.add('sty-stack');
    });
  }


  function colorControl(f) {
    const input = h('input.color', { type: 'color', title: t('styles.color.pick') });
    const hex = h('span.sty-hex.mono', { 'aria-hidden': 'true' });
    const sw = h('div.sty-swatches', { role: 'group', 'aria-label': t('styles.color.swatches') });
    for (const c of SWATCHES) {
      const b = h('button.sty-swatch', { type: 'button', 'aria-label': c, title: c, dataset: { c } });
      b.style.setProperty('--sw', c);
      b.addEventListener('click', () => change(f.key, c, true));
      sw.appendChild(b);
    }
    const line = h('div.sty-colorline', [input, hex, sw]);
    const shell = fieldShell(f, line);
    input.id = shell.id;
    input.addEventListener('input', () => { hex.textContent = input.value; markSwatch(input.value); change(f.key, input.value, false); });
    input.addEventListener('change', () => change(f.key, input.value, true));
    function markSwatch(v) {
      for (const b of sw.children) b.setAttribute('aria-pressed', String(b.dataset.c === String(v).toLowerCase()));
    }
    return { row: shell.row, set(v) { const c = String(v || '#000000').toLowerCase(); input.value = c; hex.textContent = c; markSwatch(c); } };
  }

  function fontControl(f) {
    const sel = h('select.select.sty-select');
    const other = h('input.input.sty-font-input', { type: 'text', maxlength: '40', autocomplete: 'off', spellcheck: 'false',
      placeholder: t('styles.font.placeholder'), hidden: true });
    const warn = h('p.hint.warn', { hidden: true });
    const box = h('div.sty-font', [sel, other, warn]);
    const shell = fieldShell(f, box);
    sel.id = shell.id;
    other.setAttribute('aria-labelledby', shell.labelId);
    let custom = false;
    function fill(cur) {
      const list = installedFonts().slice();
      sel.textContent = '';
      for (const name of list) {
        const o = h('option', { value: name, text: BUNDLED_FONTS.includes(name) ? t('styles.font.bundled', { name }) : name });
        o.style.fontFamily = '"' + name + '"';
        sel.appendChild(o);
      }
      sel.appendChild(h('option', { value: '\u0000other', text: t('styles.font.other') }));
      if (custom || !list.includes(cur)) {
        custom = true;
        sel.value = '\u0000other';
        other.hidden = false;
        if (document.activeElement !== other) other.value = cur || '';
      } else {
        sel.value = cur;
        other.hidden = true;
      }
      checkWarn(cur);
    }
    function checkWarn(name) {
      let msg = '';
      if (custom) {
        if (!FONT_RX.test(other.value.trim())) msg = other.value.trim() ? t('styles.font.bad') : '';
        else if (!fontAvailable(name)) msg = t('styles.font.missing');
      }
      warn.textContent = msg;
      warn.hidden = !msg;
      other.setAttribute('aria-invalid', String(!!msg && !FONT_RX.test(other.value.trim())));
    }
    sel.addEventListener('change', () => {
      if (sel.value === '\u0000other') {
        custom = true;
        other.hidden = false;
        other.value = V.draft.font || '';
        other.focus();
        checkWarn(other.value);
        return;
      }
      custom = false;
      other.hidden = true;
      checkWarn(sel.value);
      change(f.key, sel.value, true);
    });
    let tmr = 0;
    other.addEventListener('input', () => {
      const v = other.value.trim();
      checkWarn(v);
      clearTimeout(tmr);
      if (!FONT_RX.test(v)) return;
      tmr = setTimeout(() => change(f.key, v, true), 350);
    });
    return { row: shell.row, set(v) { fill(String(v || '')); } };
  }

  function textControl(f) {
    const multi = f.multiline !== false;
    const max = Number(f.max) || 20000;
    const input = multi
      ? h('textarea.textarea.mono.sty-css', { rows: '7', spellcheck: 'false', autocomplete: 'off', maxlength: String(max), wrap: 'off' })
      : h('input.input', { type: 'text', maxlength: String(max), autocomplete: 'off' });
    const parts = [input];
    if (f.key === 'css') parts.push(cheatSheet(input));
    const shell = fieldShell(f, h('div.sty-text', parts), { hintFirst: multi });
    input.id = shell.id;
    let tmr = 0;
    input.addEventListener('input', () => {
      // The preview follows every keystroke; saving waits for a pause.
      if (!V || !V.draft) return;
      V.draft[f.key] = input.value;
      V.save.pending = true;
      pushPreview();
      clearTimeout(tmr);
      tmr = setTimeout(() => { if (V && V.save.pending) queueSave(true); }, 600);
    });
    input.addEventListener('blur', () => { clearTimeout(tmr); if (V && V.save.pending) queueSave(true); });
    if (multi) {
      input.addEventListener('keydown', e => {
        if (e.key !== 'Tab' || e.shiftKey || e.ctrlKey || e.altKey) return;
        // Tab indents inside the CSS box only when something was typed on this line.
        const s = input.selectionStart;
        const line = input.value.slice(input.value.lastIndexOf('\n', s - 1) + 1, s);
        if (!line.trim()) return;
        e.preventDefault();
        input.setRangeText('  ', s, input.selectionEnd, 'end');
        input.dispatchEvent(new Event('input'));
      });
    }
    return { row: shell.row, set(v) { if (document.activeElement !== input) input.value = String(v || ''); } };
  }

  function cheatSheet(input) {
    const list = h('ul.sty-classes');
    for (const cls of CSS_CLASSES) {
      const sel = '.' + cls;
      const b = h('button.code.sty-cls', { type: 'button', text: sel, 'aria-label': t('styles.css.insert', { name: sel }) });
      b.addEventListener('click', () => {
        const s = input.selectionStart, e = input.selectionEnd;
        const before = input.value.slice(0, s);
        const add = (before && !/\n$/.test(before) ? '\n' : '') + sel + ' {  }';
        input.focus();
        input.setRangeText(add, s, e, 'end');
        input.selectionStart = input.selectionEnd = s + add.length - 2;
        input.dispatchEvent(new Event('input'));
      });
      list.appendChild(h('li', [b, h('span.hint', { text: t('styles.cls.' + cls) })]));
    }
    return h('details.sty-cheat', [h('summary.link', { i18n: 'styles.css.classes' }), list]);
  }

  function platformsControl(f) {
    const box = h('div.sty-plats', { role: 'group' });
    const btns = {};
    for (const p of PLATFORMS) {
      const b = h('button.btn.small.sty-plat', { type: 'button', 'aria-pressed': 'false' },
        [Icons.platform(p, { size: 16, label: false }), h('span', { text: Icons.platformName(p) })]);
      b.addEventListener('click', () => {
        const cur = new Set(String(V.draft[f.key] || '').split(',').filter(Boolean));
        if (cur.has(p)) cur.delete(p); else cur.add(p);
        change(f.key, PLATFORMS.filter(x => cur.has(x)).join(','), true);
      });
      btns[p] = b;
      box.appendChild(b);
    }
    const shell = fieldShell(f, box, { forId: null });
    box.setAttribute('aria-labelledby', shell.labelId);
    return { row: shell.row, set(v) {
      const cur = String(v || '').split(',');
      for (const p of PLATFORMS) btns[p].setAttribute('aria-pressed', String(cur.includes(p)));
    } };
  }

  // ---------------------------------------------------------------- changes and saving
  function change(key, value, final) {
    if (!V || !V.draft) return;
    const same = V.draft[key] === value;
    V.draft[key] = value;
    const ctl = V.controls.get(key);
    if (ctl && final) ctl.set(value);
    if (!same) {
      applyWhen();
      pushPreview();
      if (key === 'p') stageMessage();
      if ((key === 'anim' || key === 'animSpeed') && V.stage) V.stage.replay();
      if (key.startsWith('combo') && V.stage && V.open.has('combo')) V.stage.demoCombo(true);
      V.save.pending = true;
      updateUndo();
    }
    if (V.save.pending) queueSave(final);
  }

  // Puts the style back as it was when it was opened (and saves that, so OBS follows).
  function undoChanges() {
    if (!V || !V.opened || V.opened.id !== V.selId) return;
    V.draft = fullLook(clone(V.opened.look));
    syncControls();
    pushPreview();
    V.save.pending = true;
    queueSave(true);
    updateUndo();
    Api.toast(t('styles.undone'), { kind: 'ok' });
  }

  function pushPreview() {
    if (V.stage) V.stage.setLook(V.draft);
    const c = V.cards.get(V.selId);
    if (c && c.mini) c.mini.setLook(V.draft);
  }

  function queueSave(final) {
    const s = V.save;
    clearTimeout(s.timer);
    if (final) { saveNow(); return; }
    const wait = Math.max(0, SAVE_EVERY - (Date.now() - s.last));
    s.timer = setTimeout(saveNow, wait);
  }

  function flushSave() {
    if (!V) return;
    clearTimeout(V.save.timer);
    if (V.save.pending) saveNow();
  }

  async function saveNow() {
    const my = V;
    if (!my) return;
    const s = my.save;
    clearTimeout(s.timer);
    if (!s.pending) return;
    if (s.inflight) { s.again = true; return; }
    const st = styleById(my.selId);
    if (!st) return;
    const look = clone(my.draft);
    s.pending = false;
    s.inflight = true;
    s.last = Date.now();
    let r;
    if (st.builtin) {
      const name = uniqueName(t('styles.forkName', { name: st.name }));
      r = await Api.post('/api/styles', { save: { id: st.id, name, look }, origin: my.ctx.pid });
      if (r && r.ok !== false && r.style && V === my) {
        setOrigin(r.style.id, { from: st.id });
        upsert(r.style);
        if (my.opened && my.opened.id === st.id) my.opened.id = r.style.id;
        // Editing a style that is on stream: the copy takes its place, so OBS follows every change.
        if (st.id === my.defaultStyle) {
          const u = await Api.post('/api/styles', { defaultStyle: r.style.id, origin: my.ctx.pid });
          if (u && u.ok !== false && V === my) my.defaultStyle = r.style.id;
        }
        for (const src of (my.sources || []).filter(x => x.style === st.id)) {
          const u = await Api.post('/api/chat-sources', { id: src.id, style: r.style.id });
          if (u && u.ok !== false && Array.isArray(u.sources) && V === my) my.sources = u.sources;
        }
        // Continue editing the new style; the draft (maybe newer than what was sent) stays.
        my.selId = r.style.id;
        keep.sel = r.style.id;
        my.forkNote = r.style.name;
        const forkedLook = my.draft;
        renderGallery();
        renderHead();
        const c = my.cards.get(st.id);
        if (c && c.mini) c.mini.setLook(st.look);
        const nc = my.cards.get(r.style.id);
        if (nc && nc.mini) nc.mini.setLook(forkedLook);
        scrollCard(r.style.id);
      }
    } else {
      r = await Api.post('/api/styles', { save: { id: st.id, name: st.name, look }, origin: my.ctx.pid });
      if (r && r.ok !== false && r.style && V === my) upsert(r.style, true);
    }
    s.inflight = false;
    if (V !== my) return;
    if (!r || r.ok === false) {
      // Keep the draft; say it once per run of failures.
      s.pending = true;
      if (!s.failed) Api.toast((r && r.error) || t('common.error.save'), { kind: 'error' });
      s.failed = true;
      s.again = false;
      return;
    }
    s.failed = false;
    my.ctx.saved();
    if (s.again || s.pending) { s.again = false; s.pending = true; queueSave(false); }
  }

  // Puts a style from a reply into the list. keepDraft: the editor keeps what is on screen.
  function upsert(style, keepDraft) {
    const i = V.styles.findIndex(s => s.id === style.id);
    const st = Object.assign({ builtin: false }, style);
    if (i >= 0) V.styles[i] = st; else V.styles.push(st);
    if (!keepDraft) return;
    const c = V.cards.get(style.id);
    if (c) updateCard(c);
  }

  // ---------------------------------------------------------------- events from the engine
  function onStylesEvent(value, raw) {
    if (!V || !V.schema || !value || !Array.isArray(value.styles)) return;
    const mineEvt = raw && raw.origin === V.ctx.pid;
    const before = styleById(V.selId);
    const beforeLook = before ? JSON.stringify(before.look) : '';
    V.styles = value.styles.slice();
    V.defaultStyle = value.defaultStyle;
    renderGallery();
    renderHead();
    const now = styleById(V.selId);
    if (!now) {
      // Removed elsewhere (or by us; then the caller selects): fall back to the style in use.
      if (!mineEvt) select(styleById(V.defaultStyle) ? V.defaultStyle : V.styles[0].id, { keepView: true });
      return;
    }
    // Someone else changed the style open here, and nothing of ours is waiting: show theirs.
    if (!mineEvt && JSON.stringify(now.look) !== beforeLook && !V.save.pending && !V.save.inflight) {
      V.draft = fullLook(clone(now.look));
      syncControls();
      pushPreview();
      stageMessage();
    }
  }

  // ---------------------------------------------------------------- actions
  function openMenu(anchor, id) {
    const st = styleById(id);
    if (!st) return;
    const origin = originOf(st);
    const items = [];
    items.push({ label: t('common.duplicate'), icon: 'copy', run: () => duplicate(id) });
    if (!st.builtin) items.push({ label: t('common.rename'), icon: 'edit', run: () => rename(id) });
    if (!st.builtin && origin) items.push({ label: t('styles.reset'), hint: t('styles.reset.hint', { name: origin.name }), icon: 'undo', run: () => reset(id) });
    items.push({ label: t('common.export'), hint: t('styles.export.hint'), icon: 'download', run: () => exportStyle(id) });
    if (!st.builtin) items.push('-', { label: t('common.delete'), icon: 'trash', danger: true, run: () => remove(id) });
    Api.menu(anchor, items, { align: 'end', label: t('styles.menu', { name: st.name }) });
  }

  function failed(r) { Api.toast((r && r.error) || t('common.error.generic'), { kind: 'error' }); }

  // "Apply": puts the selected style on the chat named on the button (see renderApply).
  async function applyStyle() {
    flushSave();
    const st = styleById(V.selId);
    if (!st) return;
    const my = V;
    const all = chats();
    let r, text;
    if (!all.length) {
      r = await Api.post('/api/styles', { defaultStyle: st.id, origin: my.ctx.pid });
      text = t('styles.applied.new', { style: st.name });
    } else if (all.length === 1 || V.target === '*') {
      r = await Api.post('/api/chat-sources', { all: true, style: st.id });
      text = all.length === 1 ? t('styles.applied.one', { style: st.name, name: all[0].name }) : t('styles.applied.all', { style: st.name });
    } else {
      const src = all.find(x => x.id === V.target);
      if (!src) return;
      r = await Api.post('/api/chat-sources', { id: src.id, style: st.id });
      text = t('styles.applied.one', { style: st.name, name: src.name });
    }
    if (V !== my) return;
    if (!r || r.ok === false) { failed(r); if (r && Array.isArray(r.sources)) V.sources = r.sources; renderHead(); return; }
    if (Array.isArray(r.sources)) V.sources = r.sources;
    if (typeof r.defaultStyle === 'string') V.defaultStyle = r.defaultStyle;
    else if (!all.length) V.defaultStyle = st.id;
    renderGallery();
    renderHead();
    V.ctx.saved();
    Api.toast(text, { kind: 'ok' });
  }

  async function createStyle(name, look, origin) {
    const r = await Api.post('/api/styles', { save: { name, look }, origin: V.ctx.pid });
    if (!V) return null;
    if (!r || r.ok === false || !r.style) { failed(r); return null; }
    if (origin) setOrigin(r.style.id, origin);
    upsert(r.style);
    renderGallery();
    return r.style;
  }

  // "Create my style": a copy of the style in use, opened in the editor straight away.
  async function createOwn() {
    flushSave();
    const base = styleById(V.defaultStyle) || V.styles[0];
    if (!base) return;
    const look = base.id === V.selId && V.draft ? clone(V.draft) : clone(base.look);
    const made = await createStyle(uniqueName(t('styles.new.name')), look, base.builtin ? { from: base.id } : { look: clone(look), name: base.name });
    if (!made || !V) return;
    select(made.id);
    if (V.layout === 'narrow') setView('editor'); else scrollCard(made.id);
    Api.toast(t('styles.new.done', { name: made.name }), { kind: 'ok' });
  }

  async function duplicate(id) {
    flushSave();
    const st = styleById(id);
    if (!st) return;
    const look = id === V.selId && V.draft ? clone(V.draft) : clone(st.look);
    const name = uniqueName(t('styles.duplicate.name', { name: st.name }));
    const made = await createStyle(name, look, st.builtin ? { from: st.id } : { look: clone(look), name: st.name });
    if (!made) return;
    select(made.id);
    scrollCard(made.id);
    Api.toast(t('styles.duplicate.done', { name: made.name }), { kind: 'ok' });
  }

  // Brings a card into view inside the gallery column only (the page itself stays put).
  function scrollCard(id) {
    const c = V.cards.get(id);
    if (!c || V.layout === 'narrow') return;
    const g = V.gallery, gr = g.getBoundingClientRect(), r = c.el.getBoundingClientRect();
    if (r.bottom > gr.bottom) g.scrollTop += r.bottom - gr.bottom + 12;
    else if (r.top < gr.top) g.scrollTop -= gr.top - r.top + 12;
  }

  async function rename(id) {
    flushSave();
    const st = styleById(id);
    if (!st) return;
    const input = h('input.input', { type: 'text', id: 'styRename', maxlength: '40', value: st.name, autocomplete: 'off', spellcheck: 'false' });
    const err = h('p.hint.danger', { hidden: true, i18n: 'styles.rename.error' });
    const body = h('div.field', [h('label', { for: 'styRename', i18n: 'styles.rename.label' }), input, err]);
    input.addEventListener('keydown', e => {
      if (e.key !== 'Enter') return;
      e.preventDefault();
      const ok = input.closest('dialog') && input.closest('dialog').querySelector('.btn.primary');
      if (ok) ok.click();
    });
    setTimeout(() => { input.focus(); input.select(); }, 0);
    const v = await V.ctx.ask({ title: t('styles.rename.title'), body, buttons: [
      { label: t('common.cancel'), value: null, kind: 'ghost' },
      { label: t('common.save'), value: 'ok', kind: 'primary' }] });
    if (v !== 'ok' || !V) return;
    const name = input.value.trim();
    if (!name || Array.from(name).length > 40) { Api.toast(t('styles.rename.error'), { kind: 'error' }); return; }
    if (name === st.name) return;
    const cur = styleById(id);
    const look = id === V.selId && V.draft ? clone(V.draft) : clone(cur.look);
    const r = await Api.post('/api/styles', { save: { id, name, look }, origin: V.ctx.pid });
    if (!V) return;
    if (!r || r.ok === false || !r.style) { failed(r); return; }
    upsert(r.style);
    if (V.forkNote && id === V.selId) V.forkNote = r.style.name;
    renderGallery();
    renderHead();
    V.ctx.saved();
  }

  async function reset(id) {
    flushSave();
    const st = styleById(id);
    const origin = originOf(st);
    if (!st || !origin) return;
    const before = id === V.selId && V.draft ? clone(V.draft) : clone(st.look);
    const ok = await putLook(id, clone(origin.look));
    if (!ok) return;
    Api.toast(t('styles.reset.done', { name: st.name }), { kind: 'ok', action: { label: t('common.undo'), run: () => putLook(id, before) } });
  }

  async function putLook(id, look) {
    const st = styleById(id);
    if (!st || !V) return false;
    const r = await Api.post('/api/styles', { save: { id, name: st.name, look }, origin: V.ctx.pid });
    if (!V) return false;
    if (!r || r.ok === false || !r.style) { failed(r); return false; }
    upsert(r.style);
    if (id === V.selId) {
      V.draft = fullLook(clone(r.style.look));
      syncControls();
      pushPreview();
      stageMessage();
    }
    renderGallery();
    V.ctx.saved();
    return true;
  }

  async function remove(id) {
    flushSave();
    const st = styleById(id);
    if (!st || st.builtin) return;
    const snapshot = { name: st.name, look: id === V.selId && V.draft ? clone(V.draft) : clone(st.look) };
    const wasUsed = id === V.defaultStyle;
    const wasSelected = id === V.selId;
    const origin = origins()[id] || null;
    const r = await Api.post('/api/styles', { remove: id, origin: V.ctx.pid });
    if (!V) return;
    if (!r || r.ok === false) { failed(r); return; }
    V.styles = V.styles.filter(s => s.id !== id);
    if (wasUsed) {
      // The engine falls back to the built-in default; the `styles` event confirms it.
      V.defaultStyle = styleById('classic') ? 'classic' : (builtins()[0] || {}).id;
    }
    if (wasSelected) {
      V.save.pending = false;
      clearTimeout(V.save.timer);
      select(styleById(V.defaultStyle) ? V.defaultStyle : V.styles[0].id, { keepView: true });
      if (V.layout === 'narrow') setView('gallery');
    }
    renderGallery();
    renderHead();
    const other = styleById(V.defaultStyle);
    const text = wasUsed && other ? t('styles.delete.doneUsed', { name: st.name, other: other.name }) : t('styles.delete.done', { name: st.name });
    Api.toast(text, { kind: 'info', duration: 8000, action: { label: t('common.undo'), run: async () => {
      if (!V) return;
      const made = await createStyle(uniqueName(snapshot.name), snapshot.look, origin);
      if (!made || !V) return;
      if (wasUsed) {
        const r2 = await Api.post('/api/styles', { defaultStyle: made.id, origin: V.ctx.pid });
        if (r2 && r2.ok !== false && V) V.defaultStyle = made.id;
      }
      if (wasSelected && V) select(made.id, { keepView: true });
      if (V) { renderGallery(); renderHead(); }
    } } });
  }

  // ---------------- export / import
  function exportStyle(id) {
    flushSave();
    const st = styleById(id);
    if (!st) return;
    const look = id === V.selId && V.draft ? V.draft : st.look;
    const data = { type: 'stream-chat-style', version: 1, name: st.name, look };
    const blob = new Blob([JSON.stringify(data, null, 2) + '\n'], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = h('a', { href: url, download: fileName(st.name) });
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
  }
  function fileName(name) {
    const base = String(name).replace(/[\\/:*?"<>|\u0000-\u001f]+/g, ' ').replace(/\s+/g, ' ').trim() || 'style';
    return base + '.json';
  }

  function pickImport() { V.fileInput.value = ''; V.fileInput.click(); }

  async function onImportFile() {
    const file = V.fileInput.files && V.fileInput.files[0];
    if (!file) return;
    const bad = () => Api.toast(t('styles.import.notStyle'), { kind: 'error' });
    if (file.size > 256 * 1024) { bad(); return; }
    let data = null;
    try { data = JSON.parse(await file.text()); } catch (e) { bad(); return; }
    const parsed = parseStyleFile(data, file.name);
    if (!parsed || !V) { bad(); return; }
    const name = uniqueName(parsed.name);
    const look = fullLook(parsed.look);
    const made = await createStyle(name, look, { look: clone(look), name });
    if (!made || !V) return;
    select(made.id);
    scrollCard(made.id);
    Api.toast(t('styles.import.done', { name: made.name }), { kind: 'ok' });
  }

  // A style file: { name, look } (our export), or a bare look. At least two known settings with
  // valid values, or it is not a style.
  function parseStyleFile(data, fname) {
    if (!data || typeof data !== 'object' || Array.isArray(data)) return null;
    const src = data.look && typeof data.look === 'object' && !Array.isArray(data.look) ? data.look : data;
    const look = {};
    let good = 0;
    for (const f of V.schema) {
      if (!(f.key in src)) continue;
      const v = validValue(f, src[f.key]);
      if (v === undefined) continue;
      look[f.key] = v;
      good++;
    }
    if (good < 2) return null;
    let name = typeof data.name === 'string' ? data.name.trim() : '';
    if (!name) name = String(fname || '').replace(/\.json$/i, '').trim();
    name = Array.from(name.replace(/[\u0000-\u001f]/g, ' ')).slice(0, 40).join('').trim() || t('styles.forkName', { name: '1' });
    return { name, look };
  }

  function validValue(f, v) {
    switch (f.kind) {
      case 'bool': return typeof v === 'boolean' ? v : undefined;
      case 'int': {
        const n = typeof v === 'number' ? v : NaN;
        if (!Number.isFinite(n)) return undefined;
        return Math.round(Math.min(Number(f.max), Math.max(Number(f.min), n)));
      }
      case 'choice': return typeof v === 'string' && (f.options || []).includes(v) ? v : undefined;
      case 'color': {
        const m = typeof v === 'string' && /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(v.trim());
        if (!m) return undefined;
        const x = m[1].toLowerCase();
        return '#' + (x.length === 3 ? x.split('').map(c => c + c).join('') : x);
      }
      case 'font': return typeof v === 'string' && FONT_RX.test(v.trim()) ? v.trim() : undefined;
      case 'text': return typeof v === 'string' ? Array.from(v).slice(0, Number(f.max) || 20000).join('') : undefined;
      case 'platforms': return typeof v === 'string' ? PLATFORMS.filter(p => v.split(',').map(s => s.trim()).includes(p)).join(',') : undefined;
      default: return undefined;
    }
  }

  Settings.register({
    id: 'styles',
    order: 40,
    icon: 'palette',
    titleKey: 'styles.title',
    descKey: 'styles.desc',
    keywordsKey: 'styles.keywords',
    areas: ['styles'],
    mount,
    unmount,
  });
})();
