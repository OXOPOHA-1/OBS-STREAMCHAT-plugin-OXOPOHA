// Settings section "Chat on stream": a live picture of the chat stays on top; below it are the ready styles, everything
// that can be changed about the one in use, and the chats in OBS.
//
// What is changed here is a design (js/look/model.js). It is shown at once and saved a moment later; a ready style is
// never changed itself, the first change makes a copy of it that belongs to the user.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const P = window.LookParts;
  const L = window.LookModel;
  const t = (key, params) => I18n.t('look.' + key, params);
  const SAVE_AFTER = 400;
  const WIDE = 860; // px of this page from which the settings stand beside the picture

  // Kept while the page is open, and what is worth keeping longer in the browser's storage.
  const keep = { tab: 'styles', scene: 'day', height: 0, pace: 'calm' };
  try { Object.assign(keep, JSON.parse(localStorage.getItem('look.page') || '{}')); } catch (e) { /* nothing kept */ }
  const store = () => { try { localStorage.setItem('look.page', JSON.stringify(keep)); } catch (e) { /* not possible here */ } };

  let schema = null;
  let fonts = null;
  let V = null;
  const designs = new Map(); // of ready styles, which never change

  const isOwn = ref => /^u_/.test(ref || '');
  const presetOf = ref => (V.data.presets || []).find(p => p.id === String(ref || '').split('/')[0]) || null;
  const ownOf = id => (V.data.styles || []).find(s => s.id === id) || null;

  // ---------------------------------------------------------------- which chat
  const sources = () => (V && V.sources) || [];
  const target = () => sources().find(s => s.id === V.target) || null;
  // The style of the chat that is being worked on.
  function wantedRef() {
    const s = target() || (sources().length === 1 ? sources()[0] : null);
    return (s && s.style) || V.data.defaultStyle;
  }
  function nameOf(ref) {
    const own = ownOf(ref);
    if (own) return own.name;
    const p = presetOf(ref);
    if (!p) return ref;
    const theme = (p.themes || []).find(x => p.id + '/' + x.id === ref);
    return theme ? p.name + ' · ' + theme.name : p.name;
  }

  // ---------------------------------------------------------------- reading and writing
  function take(answer) {
    if (!answer || !Array.isArray(answer.styles)) return;
    V.data = { styles: answer.styles, presets: answer.presets || V.data.presets, groups: answer.groups || V.data.groups,
      defaultStyle: answer.defaultStyle || V.data.defaultStyle };
  }
  const failed = r => V.ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });

  async function load() {
    const my = V;
    const [styles, list, chats] = await Promise.all([
      Api.get('/api/styles'), schema || Api.get('/api/styles/schema'), Api.get('/api/chat-sources')]);
    if (V !== my) return;
    if (!styles || !Array.isArray(styles.presets) || !list || list.ok === false) {
      V.el.textContent = '';
      V.el.appendChild(h('div.empty', [icon('palette', 24), h('p', { text: (styles && styles.error) || I18n.t('common.error.load') }),
        h('button.btn', { type: 'button', i18n: 'common.retry', on: { click: load } })]));
      return;
    }
    schema = list;
    V.M = L.create(schema);
    V.data = { styles: [], presets: [], groups: [], defaultStyle: '' };
    take(styles);
    if (chats && Array.isArray(chats.sources)) V.sources = chats.sources;
    const picked = sources().find(s => s.selected);
    if (picked && sources().length > 1) V.target = picked.id;
    build();
    if (V.ctx.at === 'obs' || V.ctx.at === 'styles') keep.tab = V.ctx.at;
    await open(wantedRef());
    if (V === my && V.ctx.at) visit(V.ctx.at);
  }

  // A place somebody was sent to: a tab, or a part of the chat.
  function visit(place) {
    if (!V.M) return;
    if (V.tabs[place]) { if (keep.tab !== place) V.tabs[place].click(); return; }
    const part = P.find(place);
    if (!part) return;
    V.scope = part.scope || '';
    show({ kind: 'part', id: place });
  }

  // The design of a ready style.
  async function readyDesign(ref) {
    if (!designs.has(ref)) {
      const r = await Api.get('/api/styles/design?id=' + encodeURIComponent(ref));
      if (!r || !r.design) return {};
      designs.set(ref, r.design);
    }
    return designs.get(ref);
  }

  // Puts a style on the table.
  async function open(ref) {
    const my = V;
    const own = ownOf(ref);
    const other = V.ref !== ref;
    V.ref = ref;
    V.css = !!(own && !own.design && own.look);
    const from = own ? own.from || '' : ref;
    const first = presetOf(from) ? await readyDesign(from) : {};
    if (V !== my || V.ref !== ref) return;
    V.from = from;
    V.firstKind = V.M.read(first, '', 'flow.kind');
    V.past = L.history((own && own.design) || first, 0);
    V.dirty = false;
    forgetRule();
    if (!V.picture) startPicture();
    else drawDraft();
    // Another style begins with its own page. It may not even have the part that was open.
    if (other || !['all', 'part'].includes(V.view.kind)) {
      V.view = { kind: 'all' };
      V.scope = '';
      choose(null);
    }
    render();
    V.opened = true;
  }

  // A style with CSS of its own has no design: the picture then says that only a browser can show it.
  const drawDraft = () => V.picture.draft(V.css ? null : V.past.now);
  // Opens the style of the chat if another one is open. Says whether it did.
  function follow() {
    if (V.saving || V.dirty || wantedRef() === V.ref) return false;
    open(wantedRef());
    return true;
  }

  // Gives the chat (or all of them) this style.
  async function use(ref, quiet) {
    const before = { ref: V.data.defaultStyle, chats: sources().map(s => [s.id, s.style || '']) };
    const one = target();
    const pid = V.ctx.pid;
    await flush();
    let r;
    if (one) r = await Api.post('/api/chat-sources', { id: one.id, style: ref });
    else {
      r = await Api.post('/api/styles', { use: ref, origin: V.ctx.pid });
      if (r && r.ok !== false) {
        take(r);
        if (sources().some(s => s.style)) r = await Api.post('/api/chat-sources', { all: true, style: '' });
      }
    }
    if (!V) return;
    if (!r || r.ok === false) { failed(r); return; }
    if (Array.isArray(r.sources)) V.sources = r.sources;
    await open(ref);
    if (quiet) return;
    const { about } = presetOf(ref) || {};
    V.ctx.toast(t('style.used', { name: nameOf(ref) }) + (about ? '. ' + about : ''), { kind: 'ok', action: { label: t('back'), run: () => putBack(before, one, pid) } });
  }
  // The page may have been left meanwhile.
  async function putBack(before, one, pid) {
    if (one) await Api.post('/api/chat-sources', { id: one.id, style: (before.chats.find(c => c[0] === one.id) || [])[1] || '' });
    else {
      const r = await Api.post('/api/styles', { use: before.ref, origin: pid });
      if (V && r && r.ok !== false) take(r);
      for (const [id, style] of before.chats) if (style) await Api.post('/api/chat-sources', { id, style });
    }
    if (!V) return;
    const r = await Api.get('/api/chat-sources');
    if (!V) return;
    if (r && Array.isArray(r.sources)) V.sources = r.sources;
    await open(wantedRef());
  }

  // ---------- changes ----------
  // The special messages that were being changed may be gone.
  function forgetRule() {
    if (V.scope[0] === '#' && !L.get(V.M.full(V.past.now), 'special.' + V.scope)) V.scope = '';
  }
  function changeWith(next, key) {
    if (!next || next === V.past.now || V.css) return;
    V.past.push(next, key ? V.scope + ' ' + key : '', performance.now());
    changed();
  }
  function change(values, key) {
    changeWith(V.M.writeAll(V.past.now, V.scope, values), key);
    // The other kind of emotes than the one in the frame: that one is shown then.
    const alone = 'card.emote.alone' in values;
    if ((alone || 'card.emote.size' in values) && alone !== V.alone) { V.alone = alone; bring('emote', alone); }
    if (Object.keys(values).some(path => path.startsWith('scene.emotes.')) && V.env.read('scene.emotes.kind') !== 'none') showEmotes();
  }
  // How emotes fly through the picture can only be seen while they do. With the last step of a slider some come.
  function showEmotes() {
    V.asked = null;
    V.picture.quiet(false);
    choose(null);
    clearTimeout(V.flying);
    V.flying = setTimeout(() => V.picture.say('emoteAlone'), 250);
  }
  function changed() {
    V.picture.draft(V.past.now);
    sync();
    V.dirty = true;
    clearTimeout(V.timer);
    V.timer = setTimeout(() => save(), SAVE_AFTER);
  }
  function undo(by) {
    if (V.css || (by < 0 ? !V.past.back : !V.past.forth)) return;
    V.past.step(by);
    forgetRule();
    changed();
    // A layer or a rule may have come or gone with it.
    drawPanel();
  }
  // Goes on to its end even when the page is left meanwhile.
  async function save(my = V) {
    while (my && my.saving) await my.saving;
    if (!my || !my.dirty) return;
    my.dirty = false;
    clearTimeout(my.timer);
    const design = my.past.now;
    const own = isOwn(my.ref) ? my.ref : '';
    // The chat whose style is on the table. The only chat in OBS may have a style of its own, too.
    const one = my.sources.find(s => s.id === my.target) || (my.sources.length === 1 && my.sources[0].style ? my.sources[0] : null);
    const run = async () => {
      const r = await Api.post('/api/styles', Object.assign({ design, origin: my.ctx.pid }, own ? { id: own } : { from: my.ref }));
      if (!r || r.ok === false) {
        my.dirty = true;
        if (V === my) failed(r);
        return;
      }
      if (V === my) { take(r); my.ctx.saved(); }
      if (own) return;
      // A copy was made: the chat gets that one from now on.
      my.ref = r.id;
      const u = one ? await Api.post('/api/chat-sources', { id: one.id, style: r.id })
        : await Api.post('/api/styles', { use: r.id, origin: my.ctx.pid });
      if (V !== my) return;
      if (u && Array.isArray(u.sources)) V.sources = u.sources; else take(u);
      sync();
    };
    my.saving = run().finally(() => { my.saving = null; });
    await my.saving;
  }
  async function flush() {
    const my = V;
    if (my.dirty) await save(my);
    if (my.saving) await my.saving;
  }

  // ---------------------------------------------------------------- what the controls ask for
  function envFor() {
    const field = path => V.M.field(path);
    return {
      M: { field },
      get scope() { return V.scope; },
      get scoped() { return !!V.scope; },
      read: path => V.M.read(V.past.now, V.scope, path),
      says: path => V.M.says(V.past.now, V.scope, path),
      change,
      colors: () => V.M.read(V.past.now, '', 'colors'),
      themes: () => {
        const p = presetOf(V.from);
        return p && p.themes && p.themes.length ? [{ id: '', name: p.first || t('themes.first'), colors: p.colors }].concat(p.themes) : [];
      },
      theme(one) {
        const p = presetOf(V.from);
        if (!isOwn(V.ref) && p) { use(one.id ? p.id + '/' + one.id : p.id, true); return; }
        change(Object.fromEntries(Object.entries(one.colors).map(([k, v]) => ['colors.' + k, v])), '');
      },
      zoom: { get: () => zoomNow(), set: setZoom },
      fonts: () => (fonts || (fonts = Api.get('/api/fonts').then(r => {
        if (!r || !Array.isArray(r.fonts)) { fonts = null; return []; }
        return r.fonts.map(name => ({ name, own: (r.own || []).includes(name) }));
      }))),
      upload,
      pulled: () => (V.view.id === 'emote' && V.alone !== null ? (V.alone ? 'card.emote.alone' : 'card.emote.size') : ''),
      box: () => V.M.box(V.past.now, V.scope),
      replay: () => V.picture.replay(),
      open: id => show({ kind: 'part', id }),
    };
  }
  async function upload(file) {
    const r = await Api.postRaw('/api/upload?name=' + encodeURIComponent(file.name || 'image'), file, file.type || 'application/octet-stream');
    if (!r || r.ok === false) { failed(r); return ''; }
    return (r.image && r.image.url) || '';
  }

  // The size of the chat belongs to the chat in OBS: with several of them, to the one chosen, or to all.
  const zoomed = () => (target() ? [target()] : sources());
  const zoomNow = () => (zoomed()[0] && Number(zoomed()[0].zoom)) || V.zoom || 100;
  function setZoom(n) {
    V.zoom = n;
    for (const s of zoomed()) s.zoom = n;
    sync();
    clearTimeout(V.zoomTimer);
    const ids = zoomed().map(s => s.id);
    V.zoomTimer = setTimeout(() => { for (const id of ids) Api.post('/api/chat-sources', { id, zoom: n }); }, 150);
  }

  // ---------------------------------------------------------------- the picture
  // The frame around a part. Which of the two kinds of emotes it is can be seen at the settings, too.
  function choose(hit) {
    V.alone = hit && hit.part === 'emote' ? !!hit.alone : null;
    V.picture.choose(hit);
    sync();
  }
  const layerOf = owner => {
    const m = /^layer(\d+)$/.exec(owner || '');
    return m ? V.M.items(V.past.now, 'scene.layers')[Number(m[1])] || null : null;
  };
  const layerName = l => (l.kind === 'text' ? l.text || t('layer.text') : t('layer.' + l.kind));
  function specOf(hit) {
    const layer = layerOf(hit.owner);
    if (layer) {
      const at = 'scene.layers.#' + layer.id;
      return { name: layerName(layer), drag: [at + '.x', at + '.y'], size: at + (layer.kind === 'text' ? '.face.size' : '.w'), turn: at + '.turn', percent: true };
    }
    const part = P.hit(hit.part);
    if (!part) return null;
    const spec = { name: t('part.' + part.id), drag: part.drag, size: part.size, pads: part.pads, radius: part.radius };
    // Emotes in a message of nothing else have a size of their own.
    if (part.id === 'emote') Object.assign(spec, hit.alone ? { name: t('emoteAlone'), size: 'card.emote.alone' } : { name: t('emoteWords') });
    return spec;
  }
  // The rule whose look somebody means who clicks on such a message, '' = that of everybody. Donations and mentions are
  // something of their own. Any other rule, like the one for long messages, only counts where it says itself how large
  // this part is: elsewhere nobody would understand why only some messages change.
  function ownLook(hit) {
    const { size, pads } = specOf(hit);
    const rules = V.M.items(V.past.now, 'special');
    const means = id => {
      const { events = [], mention } = (rules.find(r => r.id === id) || {}).when || {};
      return events.length > 0 || mention || [size].concat(pads).some(path => path && V.M.says(V.past.now, '#' + id, path));
    };
    const id = (hit.special || []).slice().reverse().find(means);
    return id ? '#' + id : '';
  }
  // A part was clicked in the picture: its settings, and only for those messages when they have a look of their own.
  function picked(hit) {
    if (!hit) {
      V.picture.choose(null);
      if (V.view.kind !== 'all') { V.scope = ''; show({ kind: 'all' }, true); }
      return;
    }
    const layer = layerOf(hit.owner);
    V.scope = layer ? '' : hit.owner === 'spot' ? 'spot' : /^combo/.test(hit.owner) ? 'combo' : ownLook(hit);
    choose(hit);
    show(layer ? { kind: 'layer', id: layer.id } : { kind: 'part', id: P.hit(hit.part).id }, true);
  }
  // The chat in OBS that the picture is about.
  const pictured = () => target() || sources()[0] || null;
  function openPicture() {
    const s = pictured();
    const [wide, tall] = roomNow();
    V.picture.open({ view: s ? s.id : undefined, wide, tall, zoom: zoomNow(), behind: V.picture.scene(keep.scene), samples: true, live: false });
  }

  // ---------- its shape ----------
  // The size a style looks best in: what the ready one says, unless its messages have been arranged in another way.
  function bestSize() {
    const read = path => V.M.read(V.past.now, '', path);
    const p = presetOf(V.from);
    return p && p.size && V.firstKind === read('flow.kind') ? p.size : L.bestFor(read('flow.kind'), read('flow.from'));
  }
  const fills = () => !V.css && !!V.past && V.M.fillsPicture(V.past.now);
  // Without a chat in OBS there is nothing to be like.
  function roomNow() {
    const s = pictured();
    return s ? [s.width, s.height] : fills() ? bestSize() : [450, 700];
  }
  // What the shape of the chat in OBS lacks for this style: { chat, lack }, null = it is fine.
  function wrongShape() {
    if (V.css || !V.past) return null;
    const best = bestSize(), kind = V.M.read(V.past.now, '', 'flow.kind');
    for (const chat of target() ? [target()] : sources()) {
      if (chat.parts === 'cards' || (chat.style || V.data.defaultStyle) !== V.ref) continue;
      const by = (Number(chat.zoom) || 100) / 100;
      const lack = L.lacks(kind, best, [chat.width / by, chat.height / by]);
      if (lack) return { chat, lack };
    }
    return null;
  }
  // One quiet row below the picture. What was below it when it comes or goes stays where it is on the screen.
  function syncShape() {
    if (V.fitting) return;
    const fitted = V.fitted && V.fitted.ref === V.from && (target() ? [target()] : sources()).find(s => s.id === V.fitted.id);
    const wrong = fitted ? null : wrongShape();
    const chat = fitted || (wrong && wrong.chat);
    const text = !chat ? '' : t(fitted ? 'shape.fitted' : 'shape.' + wrong.lack);
    const before = V.panel.getBoundingClientRect().top;
    V.shapeBox.hidden = !chat;
    if (chat) {
      V.shapeText.textContent = sources().length > 1 ? chat.name + ': ' + text : text;
      V.shapeButton.textContent = t(fitted ? 'back' : 'shape.fit');
      V.shapeButton.onclick = () => fit(chat, !fitted);
    }
    const moved = V.panel.getBoundingClientRect().top - before;
    if (moved && V.opened && !V.wide) window.scrollBy(0, moved);
  }
  async function fit(chat, on) {
    const by = (Number(chat.zoom) || 100) / 100;
    V.shapeButton.disabled = V.fitting = true;
    const r = await Api.post('/api/chat-sources', { id: chat.id, fit: on ? bestSize().map(px => Math.round(px * by)) : null });
    if (!V) return;
    V.shapeButton.disabled = V.fitting = false;
    if (!r || r.ok === false) { failed(r); return; }
    V.fitted = on ? { id: chat.id, ref: V.from } : null;
    if (Array.isArray(r.sources)) V.sources = r.sources;
    sync();
  }
  function startPicture() {
    const env = {
      spec: specOf, picked, change,
      read: path => V.M.read(V.past.now, V.scope, path),
      field: path => V.M.field(path),
      soft: P.soft,
      undo,
      gone() { V.alone = null; sync(); },
      removed(hit) {
        const layer = layerOf(hit.owner);
        if (layer) { removeItem('scene.layers', layer.id); return; }
        const shown = { avatar: 'avatar', icon: 'icon', badge: 'badges', time: 'time' }[hit.part];
        if (shown) change(window.LookControls.partsWith(env.read, shown, false), '');
        picked(null);
      },
      scene(id) { keep.scene = id; store(); V.picture.scene(id); },
      height(n) {
        keep.height = Math.round(Math.max(110, Math.min(window.innerHeight * 0.65, n)));
        store();
        V.picture.height(keep.height);
      },
      pace(id) { keep.pace = id; store(); V.picture.pace(id); },
    };
    V.picture = window.LookPicture.create(env);
    V.pictureHost.prepend(V.picture.el);
    V.picture.height(keep.height || Math.round(Math.max(150, Math.min(260, window.innerHeight * 0.28))));
    V.picture.pace(keep.pace);
    V.picture.beside(V.wide);
    V.picture.fills(fills());
    openPicture();
    drawDraft();
  }

  // ---------------------------------------------------------------- the page
  function build() {
    V.el.textContent = '';
    V.targetBox = h('div.lk-target', { hidden: true });
    V.tabs = {};
    const tabs = h('div.seg.block.lk-main-tabs', { role: 'tablist' }, ['styles', 'edit', 'obs'].map(id => (V.tabs[id] =
      h('button', { type: 'button', role: 'tab', text: t('tab.' + id), on: { click: () => turn(id) } }))));
    V.panel = h('div.lk-panel');
    V.shapeText = h('span.hint');
    V.shapeButton = h('button.btn.small', { type: 'button' });
    V.shapeBox = h('div.lk-shape-hint', { hidden: true }, [V.shapeText, V.shapeButton]);
    V.pictureHost = h('div.lk-host', V.shapeBox);
    V.root = h('div.lk-page', [
      h('div.lk-top', [V.targetBox, V.pictureHost, h('div.lk-tabs-bar', tabs)]),
      V.panel,
    ]);
    V.el.appendChild(V.root);
    V.sizes = new ResizeObserver(() => {
      const wide = V.el.getBoundingClientRect().width >= WIDE;
      if (wide === V.wide) return;
      V.wide = wide;
      V.root.classList.toggle('wide', wide);
      if (V.picture) V.picture.beside(wide);
    });
    V.sizes.observe(V.el);
    V.wide = V.el.getBoundingClientRect().width >= WIDE;
    V.root.classList.toggle('wide', V.wide);
  }
  function turn(tab) {
    // The part that is being changed has its frame in the picture only while it can be changed.
    if (tab === 'edit' && V.picture && V.view.kind !== 'all') { show(V.view); return; }
    if (tab !== 'edit' && V.picture) V.picture.choose(null);
    keep.tab = tab;
    store();
    window.scrollTo(0, 0);
    render();
    if (tab === 'styles') V.gallery.show();
  }
  function render() {
    for (const id in V.tabs) V.tabs[id].setAttribute('aria-selected', String(keep.tab === id));
    for (const id in V.tabs) V.tabs[id].setAttribute('aria-checked', String(keep.tab === id));
    drawTarget();
    drawPanel();
  }

  function drawTarget() {
    const list = sources();
    V.targetBox.hidden = list.length < 2;
    V.targetBox.textContent = '';
    if (list.length < 2) return;
    const now = target();
    const b = h('button.btn.small.lk-select', { type: 'button', 'aria-haspopup': 'menu' }, [h('span.ellipsis', { text: now ? now.name : t('target.all') }), icon('chevron-down', 14)]);
    const choose = async id => {
      await flush();
      if (!V) return;
      V.target = id;
      openPicture();
      await open(wantedRef());
    };
    b.addEventListener('click', () => Api.menu(b, [{ label: t('target.all'), checked: !now, run: () => choose(null) }, '-']
      .concat(list.map(s => ({ label: s.name, hint: (s.scenes || []).join(', '), checked: now === s, run: () => choose(s.id) }))), { align: 'start', label: t('target') }));
    V.targetBox.append(h('span.lk-label', { text: t('target') }), b);
  }

  // Goes to another page of the settings. `fromPicture`: the part is chosen there already.
  function show(view, fromPicture) {
    V.view = view;
    if (keep.tab !== 'edit') { keep.tab = 'edit'; store(); }
    render();
    window.scrollTo(0, 0);
    if (fromPicture) return;
    V.alone = null;
    if (view.kind === 'part') {
      bring(view.id);
    } else if (view.kind === 'rule') {
      V.picture.choose(null);
      const rule = V.M.items(V.past.now, 'special').find(r => r.id === view.id);
      if (rule) V.picture.say(exampleOf(rule));
    } else if (view.kind === 'layer') {
      seek('layer' + V.M.items(V.past.now, 'scene.layers').findIndex(l => l.id === view.id), ['layer']);
    } else V.picture.choose(null);
  }

  // What is being changed has to be seen. Without one in the picture an example of it arrives.
  function bring(id, alone) {
    const part = P.find(id);
    const apart = V.scope === 'spot' || V.scope === 'combo';
    if (!part.hit.length && !apart) { V.picture.choose(null); return; }
    const rule = V.scope[0] === '#' && V.M.items(V.past.now, 'special').find(r => '#' + r.id === V.scope);
    // What the messages do not show would not come with a sample either.
    const shown = { name: 'name', avatar: 'avatar', icon: 'icon', badge: 'badges', time: 'time' }[id];
    const say = shown && !window.LookControls.hasPart(V.env.read, shown) ? '' : V.scope === 'spot' ? 'spotlight' : V.scope === 'combo' ? 'combo' : rule ? exampleOf(rule)
      : id === 'event' ? 'donation' : id === 'reply' ? 'reply' : id !== 'emote' ? 'message' : alone === undefined ? 'emotes' : alone ? 'emoteAlone' : 'emoteWords';
    // A big message as a whole, or the counter, has no part of its own to put a frame around.
    seek(apart ? V.scope : null, part.hit.length ? part.hit : ['text'], { say, alone, rule: rule ? rule.id : '', only: !part.hit.length });
  }
  // Chooses a part in the picture, the first of these names that is there. `only`: it is enough that it can be seen.
  async function seek(owner, names, { say, alone, rule, only } = {}) {
    const my = V, view = V.view, scope = V.scope, picture = V.picture;
    const mine = V.asked = {};
    const current = () => V === my && V.asked === mine && V.view === view && V.scope === scope;
    const fine = hit => hit && (!owner || hit.owner.startsWith(owner)) && (!rule || (hit.special || []).includes(rule));
    async function look() {
      for (const name of names) {
        const hit = await picture.where(owner, name, alone);
        if (fine(hit)) return hit;
      }
      return null;
    }
    const last = 13;
    for (let i = 0; i <= last; i++) {
      const hit = await look();
      if (!current()) break;
      // One that is still on its way into the picture can be seen as a whole a moment later, unless it is slow.
      if (hit && (i === last || picture.seen(hit) > (i < 7 ? 0.9 : 0.4))) {
        choose(only ? null : hit);
        break;
      }
      if (!i) { picture.choose(null); picture.quiet(true); }
      if (!hit && !say) break;
      // Not every message has one.
      if (!hit && i % 5 === 0) picture.say(say);
      await new Promise(done => setTimeout(done, 300));
      if (!current()) break;
    }
    // Another search that began meanwhile looks after this itself.
    if (my.asked === mine) picture.quiet(false);
  }
  // A sample message that a rule is about.
  function exampleOf(rule) {
    const known = P.RULES.find(r => r.id === rule.id);
    const event = ((rule.when || {}).events || [])[0];
    return known ? known.say : { paid: 'donation', subs: 'subscription', gifts: 'subscription', raids: 'raid', rewards: 'reward' }[event] || 'message';
  }

  function drawPanel() {
    V.panel.textContent = '';
    V.drawn = [];
    if (keep.tab === 'styles') {
      if (!V.gallery) V.gallery = window.LookGallery.create({
        data: () => V.data, current: () => V.ref, use, menu: styleMenu, load: () => V.file.click(),
      });
      V.panel.appendChild(V.gallery.el);
      V.drawn.push(V.gallery);
    } else if (keep.tab === 'obs') {
      if (!V.chats) V.chats = window.LookSources.create({ ctx: V.ctx, get list() { return sources(); }, set list(v) { V.sources = v; follow(); }, nameOf, data: () => V.data, open: visit });
      V.panel.appendChild(V.chats.el);
      V.drawn.push(V.chats);
    } else if (V.css) {
      V.panel.appendChild(h('div.notice', [icon('info', 18), h('div.grow', [h('span.title', { text: t('css.title') }), h('span.hint', { text: t('css.text') })])]));
    } else {
      ({ all: drawAll, part: drawPart, rule: drawRule, layer: drawLayer, decor: drawDecor })[V.view.kind]();
    }
    sync();
  }
  function sync() {
    for (const one of V.drawn || []) one.sync();
    if (V.syncHead) V.syncHead();
    if (V.picture) {
      V.picture.fills(fills());
      V.picture.sparse(!V.css && !P.messages(V.env.read));
      V.picture.room(...roomNow());
      V.picture.zoom(zoomNow());
    }
    syncShape();
  }
  const add = el => { V.panel.appendChild(el); return el; };
  function card(controls, more) {
    const list = window.LookControls.draw(controls, V.env);
    const el = add(h('div.card.lk-card' + (more || ''), list.el));
    // Nothing of it may mean anything for the way this chat goes.
    V.drawn.push({ sync() { el.hidden = !list.sync(); } });
    return el;
  }
  const heading = (key, hint, action) => add(h('div.lk-heading', [h('div', [h('h2', { text: t(key) }), hint ? h('p.hint', { text: t(hint) }) : null]), action || null]));

  // ---------- the first page ----------
  function headline() {
    const name = h('span.ellipsis');
    const own = h('button.btn.small.ghost.lk-name', { type: 'button', 'aria-haspopup': 'menu', on: { click: () => styleMenu(ownOf(V.ref), own) } }, [name, icon('chevron-down', 14)]);
    const back = h('button.btn.small.icon.ghost', { type: 'button', title: t('undo'), 'aria-label': t('undo'), on: { click: () => undo(-1) } }, icon('undo', 16));
    const forth = h('button.btn.small.icon.ghost.lk-redo', { type: 'button', title: t('redo'), 'aria-label': t('redo'), on: { click: () => undo(1) } }, icon('undo', 16));
    V.syncHead = () => {
      name.textContent = nameOf(V.ref);
      back.disabled = !V.past.back;
      forth.disabled = !V.past.forth;
    };
    return add(h('div.lk-headline', [own, h('span.grow'), back, forth]));
  }
  // Which chats a change does not stop at, or does not reach.
  function whoChanges() {
    const one = target();
    const names = list => {
      const few = list.length > 4 ? list.slice(0, 3) : list;
      return few.map(s => s.name).join(', ') + (few.length < list.length ? ' ' + t('shared.more', { n: list.length - few.length }) : '');
    };
    const text = h('span.hint.grow');
    const apart = h('button.btn.small', { type: 'button', i18n: 'look.shared.apart', on: { click: takeApart } });
    const box = add(h('div.lk-shared', { hidden: true }, [text, apart]));
    V.drawn.push({ sync() {
      const all = sources();
      const same = one && isOwn(V.ref) ? all.filter(s => s.id !== one.id && (s.style || V.data.defaultStyle) === V.ref) : [];
      const others = one ? [] : all.filter(s => s.style && s.style !== V.ref);
      box.hidden = !same.length && !others.length;
      apart.hidden = !same.length;
      text.textContent = same.length ? t('shared.also', { names: names(same) }) : others.length ? t('shared.not', { names: names(others) }) : '';
    } });
  }
  // This chat gets a copy of the style, the others keep the style itself.
  async function takeApart() {
    const my = V, one = target();
    await flush();
    const r = one && await Api.post('/api/styles', { copy: my.ref, origin: my.ctx.pid });
    if (!r || r.ok === false || !r.id) { if (V === my) failed(r); return; }
    const u = await Api.post('/api/chat-sources', { id: one.id, style: r.id });
    if (V !== my) return;
    take(r);
    if (!u || u.ok === false) { failed(u); return; }
    if (Array.isArray(u.sources)) V.sources = u.sources;
    await open(r.id);
  }
  function drawAll() {
    headline();
    const { about } = presetOf(V.from) || {};
    if (about) add(h('p.hint.lk-about', { text: about }));
    whoChanges();
    for (const list of P.FIRST) card(list);
    heading('details', 'details.hint');
    rows(details());
    const ofMessages = [heading('special', 'special.hint', h('button.btn.small', { type: 'button', on: { click: addRule } }, [icon('plus', 16), h('span', { i18n: 'common.add' })]))];
    const rules = V.M.items(V.past.now, 'special');
    if (rules.length) ofMessages.push(itemList(rules, 'special', r => ruleName(r), () => 'users', r => { V.scope = '#' + r.id; show({ kind: 'rule', id: r.id }); }));
    heading('extra', 'extra.hint', h('button.btn.small', { type: 'button', on: { click: addLayer } }, [icon('plus', 16), h('span', { i18n: 'common.add' })]));
    const layers = V.M.items(V.past.now, 'scene.layers');
    if (layers.length) itemList(layers, 'scene.layers', layerName, l => ({ text: 'text', image: 'image', frame: 'square' }[l.kind]), l => { V.scope = ''; show({ kind: 'layer', id: l.id }); });
    const decor = V.M.items(V.past.now, 'card.decor');
    if (decor.length) ofMessages.push(itemList(decor, 'card.decor', d => d.text || t('decor.item'), () => 'image', d => { V.scope = ''; show({ kind: 'decor', id: d.id }); }));
    V.drawn.push({ sync() { for (const el of ofMessages) el.hidden = !P.messages(V.env.read); } });
    heading('chat');
    rows(P.WHOLE);
  }
  // The parts of a message that this style has.
  const details = () => P.details(V.env.read, path => V.M.says(V.past.now, '', path));
  function rows(parts) {
    const list = window.LookControls.draw(parts.map(id => P.go(id)), Object.assign({}, V.env, { open: id => { V.scope = (P.find(id) || {}).scope || ''; show({ kind: 'part', id }); } }));
    V.drawn.push(list);
    add(h('div.card.lk-card.lk-rows', list.el));
  }
  // Rules, layers and pictures on every message: a name to open, a switch.
  function itemList(items, path, name, picture, open) {
    const box = h('div.card.lk-card.lk-rows');
    const syncs = [];
    for (const one of items) {
      const at = path + '.#' + one.id + '.on';
      const input = h('input.switch', { type: 'checkbox', 'aria-label': name(one) });
      input.addEventListener('change', () => changeWith(V.M.write(V.past.now, '', at, input.checked), ''));
      const text = h('span.ellipsis');
      box.appendChild(h('div.lk-item', [h('button.lk-go', { type: 'button', on: { click: () => open(one) } }, [icon(picture(one), 18), text, icon('chevron-right', 16)]), input]));
      syncs.push(() => {
        const now = V.M.items(V.past.now, path).find(x => x.id === one.id);
        if (!now) return;
        text.textContent = name(now);
        input.checked = now.on !== false;
      });
    }
    V.drawn.push({ sync: () => syncs.forEach(f => f()) });
    return add(box);
  }

  // ---------- the pages behind it ----------
  function subHead(title, picture, to, menu) {
    const back = h('button.btn.small.ghost.icon', { type: 'button', title: I18n.t('common.back'), 'aria-label': I18n.t('common.back'), on: { click: to } }, icon('chevron-left', 18));
    const b = h('button.btn.small.icon.ghost', { type: 'button', title: t('undo'), 'aria-label': t('undo'), on: { click: () => undo(-1) } }, icon('undo', 16));
    V.syncHead = () => { b.disabled = !V.past.back; };
    add(h('div.lk-headline', [back, icon(picture, 18), h('h2.ellipsis', { text: title }), h('span.grow'), menu || null, b]));
  }
  const toAll = () => { V.scope = ''; show({ kind: 'all' }); };

  // For whom the changes count: a choice as soon as some messages have a look of their own.
  function scopeRow(part) {
    if (part.scope || !(part.main.concat(part.more).some(c => /^(card|motion)\./.test(c.path || '') || c.items))) return;
    if (['flow', 'panel', 'screen'].includes(part.id)) return;
    const rules = V.M.items(V.past.now, 'special');
    const list = [['', t('scope.all')]].concat(rules.map(r => ['#' + r.id, ruleName(r)]), [['spot', t('part.spot')], ['combo', t('part.combo')]]);
    const now = list.find(x => x[0] === V.scope) || list[0];
    const b = h('button.btn.small.lk-select', { type: 'button', 'aria-haspopup': 'menu' }, [h('span.ellipsis', { text: now[1] }), icon('chevron-down', 14)]);
    b.addEventListener('click', () => Api.menu(b, list.map(([v, text], i) => ({ label: text, checked: v === now[0], run: () => { V.scope = v; show(V.view); } })), { align: 'end', label: t('scope') }));
    add(h('div.lk-scope' + (now[0] ? '.on' : ''), [h('span.lk-label', { text: t('scope') }), h('div.lk-end', b)]));
  }
  function drawPart() {
    const part = P.find(V.view.id) || P.find('text');
    if (part.scope) V.scope = part.scope;
    const from = V.scope[0] === '#' ? V.scope.slice(1) : '';
    subHead(t('part.' + part.id), part.icon, from ? () => show({ kind: 'rule', id: from }) : toAll);
    scopeRow(part);
    if (part.main.length) card(part.main);
    // When it shows is not a matter of the style: it is set for every chat, elsewhere.
    if (part.id === 'spot') link('clock', t('part.spot.when'), () => { turn('obs'); V.chats.show('spot'); });
    if (part.id === 'combo') link('layers', t('part.combo.when'), () => V.ctx.go('antispam', '', 'combo'));
    if (part.scope) {
      card([{ kind: 'arrive', label: 'arrive' }]);
      rowsIn(details());
    }
    const more = part.more.filter(c => !c.scoped || V.scope);
    if (more.length) card(more, '.lk-groups');
  }
  function link(picture, text, run) {
    add(h('div.card.lk-card.lk-rows', h('button.lk-go', { type: 'button', on: { click: run } }, [icon(picture, 18), h('span.ellipsis', { text }), icon('chevron-right', 16)])));
  }
  // The parts again, but only for the messages that are being changed.
  function rowsIn(parts) {
    heading('details');
    const list = window.LookControls.draw(parts.map(id => P.go(id)), Object.assign({}, V.env, { open: id => show({ kind: 'part', id }) }));
    V.drawn.push(list);
    add(h('div.card.lk-card.lk-rows', list.el));
  }

  const ruleName = r => r.name || (I18n.has('look.rule.' + r.id) ? t('rule.' + r.id) : t('rule'));
  function drawRule() {
    const rule = V.M.items(V.past.now, 'special').find(r => r.id === V.view.id);
    if (!rule) { toAll(); return; }
    V.scope = '#' + rule.id;
    const more = h('button.btn.small.icon.ghost', { type: 'button', title: t('more'), 'aria-label': t('more') }, icon('more', 16));
    more.addEventListener('click', () => Api.menu(more, [
      { label: t('rule.rename'), icon: 'edit', run: async () => { const v = await askText(t('rule.rename'), ruleName(rule), 40); if (v) changeWith(V.M.write(V.past.now, '', 'special.#' + rule.id + '.name', v), ''), drawPanel(); } },
      { label: t('rule.first'), icon: 'arrow-down', run: () => changeWith(V.M.move(V.past.now, 'special', '#' + rule.id, 99), '') },
      '-',
      { label: I18n.t('common.delete'), icon: 'trash', danger: true, run: () => removeItem('special', rule.id) },
    ], { align: 'end' }));
    subHead(ruleName(rule), 'users', toAll, more);
    card(P.ruleLook(V.M.box(V.past.now, V.scope)));
    card([{ kind: 'arrive', label: 'arrive' }].concat(P.find('motion').more.filter(c => c.scoped)));
    rowsIn(details());
    heading('when');
    card(P.ruleWhen('special.#' + rule.id));
  }
  function addRule(e) {
    const have = V.M.items(V.past.now, 'special').map(r => r.id);
    Api.menu(e.currentTarget, P.RULES.filter(r => !have.includes(r.id)).map(r => ({ label: t('rule.' + r.id), run: () => {
      const item = { id: r.id, when: r.when, card: { name: { face: { paint: 'accent' } }, frame: { wash: 'accent', washAlpha: 30 } } };
      const next = V.M.add(V.past.now, 'special', item);
      if (!next) { V.ctx.toast(t('special.full'), { kind: 'error' }); return; }
      changeWith(next, '');
      V.scope = '#' + r.id;
      show({ kind: 'rule', id: r.id });
      V.picture.say(r.say);
    } })), { align: 'end', label: t('special') });
  }

  function drawLayer() {
    const layer = V.M.items(V.past.now, 'scene.layers').find(l => l.id === V.view.id);
    if (!layer) { toAll(); return; }
    V.scope = '';
    const at = 'scene.layers.#' + layer.id;
    subHead(layerName(layer), layer.kind === 'frame' ? 'square' : layer.kind, toAll, removeButton('scene.layers', layer.id));
    card(P.layerControls(at, layer.kind));
    const more = P.layerMore(at, layer.kind);
    if (more.length) card(more, '.lk-groups');
  }
  function drawDecor() {
    const one = V.M.items(V.past.now, 'card.decor').find(l => l.id === V.view.id);
    if (!one) { toAll(); return; }
    V.scope = '';
    subHead(t('decor'), 'image', toAll, removeButton('card.decor', one.id));
    card(P.decorControls('card.decor.#' + one.id));
  }
  const removeButton = (path, id) => h('button.btn.small.icon.ghost.danger', { type: 'button', title: I18n.t('common.delete'), 'aria-label': I18n.t('common.delete'),
    on: { click: () => removeItem(path, id) } }, icon('trash', 16));
  function removeItem(path, id) {
    changeWith(V.M.remove(V.past.now, path, '#' + id), '');
    V.picture.choose(null);
    toAll();
    V.ctx.toast(t('removed'), { kind: 'ok', action: { label: t('back'), run: () => { if (V) undo(-1); } } });
  }
  function addLayer(e) {
    const put = (path, wanted, item) => {
      const id = V.M.freeId(V.past.now, path, wanted);
      const next = V.M.add(V.past.now, path, Object.assign({ id }, item));
      if (!next) { V.ctx.toast(t('extra.full'), { kind: 'error' }); return; }
      changeWith(next, '');
      V.scope = '';
      show({ kind: path === 'card.decor' ? 'decor' : 'layer', id });
    };
    const choose = done => {
      V.image.onchange = async () => {
        const file = V.image.files && V.image.files[0];
        V.image.value = '';
        const address = file ? await upload(file) : '';
        if (address && V) done(address);
      };
      V.image.click();
    };
    Api.menu(e.currentTarget, [
      { label: t('layer.image'), icon: 'image', hint: t('layer.image.hint'), run: () => choose(image => put('scene.layers', 'image', { kind: 'image', image, x: 50, y: 50, w: 30 })) },
      { label: t('layer.text'), icon: 'text', run: () => put('scene.layers', 'text', { kind: 'text', text: t('layer.text.first'), x: 50, y: 12, face: { size: 28, weight: 700 } }) },
      { label: t('layer.frame'), icon: 'square', run: () => put('scene.layers', 'frame', { kind: 'frame', x: 50, y: 50, w: 96, h: 96, frame: { alpha: 0, border: 2, radius: 14 } }) },
      '-',
      { label: t('decor.add'), icon: 'smile', hint: t('decor.hint'), run: () => choose(image => put('card.decor', 'picture', { image, size: 40, at: 'topRight' })) },
    ], { align: 'end', label: t('extra') });
  }

  // ---------- a style as a whole ----------
  function askText(title, value, max) {
    const input = h('input.input', { type: 'text', value, maxlength: String(max || 60), 'aria-label': title });
    const p = V.ctx.ask({ title, body: input, buttons: [
      { label: I18n.t('common.cancel'), value: '', kind: 'ghost' }, { label: I18n.t('common.save'), value: 'ok', kind: 'primary' }] });
    input.focus();
    input.select();
    input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); input.closest('dialog').querySelector('.primary').click(); } });
    return p.then(v => (v === 'ok' ? input.value.trim() : ''));
  }
  async function post(body, done) {
    await flush();
    const r = await Api.post('/api/styles', Object.assign({ origin: V.ctx.pid }, body));
    if (!V) return;
    if (!r || r.ok === false) { failed(r); return; }
    take(r);
    if (done) await done(r); else render();
  }
  // The menu of a style; a ready one can only be copied and saved to a file.
  function styleMenu(own, anchor) {
    const ref = own ? own.id : V.ref;
    Api.menu(anchor, [
      own && { label: t('style.rename'), icon: 'edit', run: async () => { const name = await askText(t('style.rename'), own.name); if (name) post({ rename: { id: ref, name } }); } },
      { label: t('style.copy'), icon: 'copy', run: () => post({ copy: ref }, r => use(r.id, true)) },
      own && own.from && { label: t('style.reset'), icon: 'refresh', hint: nameOf(own.from), run: async () => {
        const r = await Api.get('/api/styles/design?id=' + encodeURIComponent(own.from));
        if (V && r && r.design && V.ref === ref) changeWith(r.design, ''), drawPanel();
      } },
      { label: t('style.toFile'), icon: 'download', run: () => exportStyle(ref) },
      own && '-',
      own && { label: I18n.t('common.delete'), icon: 'trash', danger: true, run: async () => {
        const ok = await V.ctx.confirm({ title: t('style.delete.title', { name: own.name }), text: t('style.delete.text'), ok: I18n.t('common.delete'), danger: true });
        if (ok) post({ delete: ref }, () => open(wantedRef()));
      } },
    ].filter(Boolean), { align: 'start', label: t('style.menu') });
  }
  async function exportStyle(ref) {
    await flush();
    const r = await Api.post('/api/styles/export', { id: ref });
    if (!V) return;
    if (!r || r.ok === false) failed(r);
    else V.ctx.toast(r.path ? t('style.saved', { path: r.path }) : t('style.saved.plain'), { kind: 'ok' });
  }
  async function importStyle(file) {
    let data = null;
    try { data = JSON.parse(await file.text()); } catch (e) { /* not a style */ }
    if (!data) { V.ctx.toast(t('style.notOne'), { kind: 'error' }); return; }
    await post({ import: data }, async r => {
      await use(r.id, true);
      if (V && r.warn) V.ctx.toast(r.warn, { kind: 'info', duration: 9000 });
    });
  }

  Settings.register({
    id: 'look',
    icon: 'palette',
    areas: ['look'],
    quiet: true,
    mount(el, ctx) {
      document.body.classList.add('lk-body-page');
      V = { el, ctx, sources: Array.isArray(ctx.chatSources) ? ctx.chatSources.slice() : [], target: null, data: { styles: [], presets: [], groups: [], defaultStyle: '' },
        view: { kind: 'all' }, scope: '', alone: null, drawn: [], zoom: 100 };
      V.env = envFor();
      V.file = h('input', { type: 'file', accept: '.json,application/json', hidden: true, on: { change: () => { const f = V.file.files[0]; V.file.value = ''; if (f) importStyle(f); } } });
      V.image = h('input', { type: 'file', accept: 'image/png,image/jpeg,image/gif,image/webp', hidden: true });
      document.body.append(V.file, V.image);
      el.appendChild(h('div', [h('span.skeleton.block'), h('span.skeleton.block')]));
      ctx.on('sources', list => {
        if (!V.M || !Array.isArray(list)) return;
        V.sources = list.slice();
        if (V.target && !target()) V.target = null;
        if (!follow()) { drawTarget(); sync(); }
      });
      ctx.on('styles', (value, raw) => {
        if (!V.M || (raw && raw.origin === ctx.pid)) return;
        const before = ownOf(V.ref);
        // After a break in the connection only the list itself comes.
        take(raw || value);
        const now = ownOf(V.ref);
        // What is open stays open, with its way back, unless somebody else has changed it.
        const same = (before && before.design) === (now && now.design) || L.same(before && before.design, now && now.design);
        if (follow()) return;
        if (!same && !V.dirty && !V.saving) open(V.ref);
        else sync();
      });
      ctx.on('prefs', () => { if (V.M) sync(); });
      ctx.on('online', () => { if (!V) return; if (!V.M) load(); else save(); });
      load();
    },
    visit,
    unmount() {
      if (V.dirty) save();
      clearTimeout(V.timer);
      clearTimeout(V.flying);
      if (V.sizes) V.sizes.disconnect();
      if (V.picture) V.picture.destroy();
      V.file.remove();
      V.image.remove();
      document.body.classList.remove('lk-body-page');
      V = null;
    },
  });
})();
