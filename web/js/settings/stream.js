// Settings section "Chat on stream": the chat sources in OBS, test messages, clearing the chat,
// people never shown on stream, and how long "Show on screen" stays.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const FEATURED_MAX = 600; // seconds a spotlight may last (the engine's own limit)
  const HIDDEN_MAX = 1000;
  // Sizes of a new chat source, in pixels of a 1920×1080 scene (POST /api/host/add-source
  // { width, height }); the engine scales them to the scene in use. "custom" takes typed values.
  const SIZES = Settings.CHAT_SIZES.concat([{ v: 'custom', key: 'settings.stream.size.custom' }]);
  let size = 'standard';
  const custom = { w: 450, h: 700 };
  let view = null;

  const names = s => String(s || '').split(',').map(x => x.trim()).filter(Boolean);

  // Size tiles: the box shows the proportion; "custom" opens two number fields.
  function sizePicker() {
    const box = h('div.st-layouts', { role: 'radiogroup', 'aria-labelledby': 'stSizeT' });
    const fields = h('div.st-size-fields');
    const num = (key, label) => {
      const input = h('input.input', { type: 'number', min: 100, max: 8192, step: 10, value: custom[key], 'aria-label': I18n.t(label) });
      input.addEventListener('input', () => { const n = Math.round(Number(input.value)); if (n >= 100 && n <= 8192) custom[key] = n; });
      return h('label.st-size-field', [h('span', { i18n: label }), input, h('span.hint', { text: 'px' })]);
    };
    fields.append(num('w', 'settings.stream.size.width'), h('span.st-size-x', { text: '×' }), num('h', 'settings.stream.size.height'));
    fields.hidden = size !== 'custom';
    for (const it of SIZES) {
      const input = h('input', { type: 'radio', name: 'stSize', value: it.v, checked: it.v === size,
        on: { change: () => { size = it.v; fields.hidden = size !== 'custom'; } } });
      const w = it.w || custom.w, hh = it.h || custom.h;
      const scale = 36 / Math.max(w, hh);
      const shape = h('span.st-size-shape', { 'aria-hidden': 'true' });
      shape.style.width = Math.max(8, Math.round(w * scale)) + 'px';
      shape.style.height = Math.max(8, Math.round(hh * scale)) + 'px';
      if (it.v === 'custom') shape.classList.add('custom');
      box.appendChild(h('label.st-layout', [input, h('span.st-layout-tile', [
        h('span.st-size-frame', shape),
        h('span.st-layout-name', { i18n: it.key }),
        it.w ? h('span.st-size-px', { text: it.w + '×' + it.h }) : null,
      ])]));
    }
    return h('div.st-gap', [h('p.st-layout-title#stSizeT', { i18n: 'settings.stream.size.title' }), box, fields]);
  }

  function chosenSize() {
    const it = SIZES.find(x => x.v === size);
    return it && it.w ? { width: it.w, height: it.h } : { width: custom.w, height: custom.h };
  }

  // ---------- the chats already in OBS ----------
  // ctx.chatSources: [{id, name, scenes, width, height, style, zoom, parts, selected}] (style '' = follows the
  // plugin). Cards are keyed by source id and updated in place, so a field being typed in keeps
  // its value and focus while the list refreshes.
  const PRESETS = SIZES.filter(x => x.w);
  const chats = () => view.chats || [];
  const quoted = name => I18n.t('settings.stream.quoted', { name });

  function stylesInfo() {
    const st = view.ctx.styles || {};
    return { list: Array.isArray(st.styles) ? st.styles : [], def: st.defaultStyle || '' };
  }

  async function changeChat(src, patch, okText) {
    const r = await Api.post('/api/chat-sources', Object.assign({ id: src.id }, patch));
    if (!view) return false;
    if (r && Array.isArray(r.sources)) { view.chats = r.sources; renderChats(); }
    if (r && r.ok !== false) { view.ctx.toast(okText, { kind: 'ok' }); view.ctx.saved(); return true; }
    view.ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    return false;
  }

  function chatCard(src) {
    const c = { id: src.id };
    c.name = h('h3.st-chat-name');
    c.sel = h('span.pill.accent.small.st-chat-sel', [icon('check', 12), h('span', { i18n: 'settings.stream.chats.selected' })]);
    c.scenes = h('p.hint.st-chat-scenes');
    const uid = 'stc' + Math.random().toString(36).slice(2, 8);
    c.style = h('select.select.st-chat-style', { id: uid + 's' });
    c.style.addEventListener('change', () => {
      const cur = chats().find(x => x.id === c.id);
      if (!cur) return;
      const value = c.style.value;
      const info = stylesInfo();
      const st = info.list.find(x => x.id === value);
      const text = value ? I18n.t('settings.stream.chats.styleSet', { style: st ? st.name : value, name: cur.name })
        : I18n.t('settings.stream.chats.styleFollow', { name: cur.name });
      changeChat(cur, { style: value }, text);
    });
    const num = (key, label) => {
      const input = h('input.input.st-chat-num', { type: 'number', min: 100, max: 8192, step: 10, 'aria-label': I18n.t(label), title: I18n.t(label) });
      input.addEventListener('input', () => { c.dirty = true; });
      input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); applySize(); } });
      return input;
    };
    c.w = num('w', 'settings.stream.size.width');
    c.h = num('h', 'settings.stream.size.height');
    const applyBtn = h('button.btn.small.st-chat-apply', { type: 'button', title: I18n.t('settings.stream.chats.apply'),
      'aria-label': I18n.t('settings.stream.chats.apply'), on: { click: () => applySize() } },
    [icon('check', 16), h('span', { i18n: 'settings.stream.chats.apply' })]);
    async function applySize(w, hh) {
      const cur = chats().find(x => x.id === c.id);
      if (!cur) return;
      const width = Math.round(Number(w || c.w.value)), height = Math.round(Number(hh || c.h.value));
      if (!(width >= 100 && width <= 8192 && height >= 100 && height <= 8192)) {
        view.ctx.toast(I18n.t('settings.stream.chats.badSize'), { kind: 'error' });
        return;
      }
      c.dirty = false;
      await changeChat(cur, { width, height }, I18n.t('settings.stream.chats.sized', { name: cur.name, w: width, h: height }));
    }
    // Ready sizes as compact chips: the size is the label, the name is the tooltip.
    const presets = h('div.st-chat-presets', PRESETS.map(p => {
      const label = I18n.t('settings.stream.chats.preset', { name: I18n.t(p.key), w: p.w, h: p.h });
      return h('button.btn.small.ghost.st-chat-preset', { type: 'button', title: label, 'aria-label': label,
        on: { click: () => { c.w.value = p.w; c.h.value = p.h; applySize(p.w, p.h); } } },
      [h('span.st-chat-shape', { 'aria-hidden': 'true', style: 'width:' + Math.round(14 * p.w / Math.max(p.w, p.h)) + 'px;height:' + Math.round(14 * p.h / Math.max(p.w, p.h)) + 'px' }),
        h('span', { text: p.w + '×' + p.h })]);
    }));
    // Text size: the slider changes the chat in OBS while it moves; letting go confirms.
    c.zoom = h('input.st-chat-zoom', { type: 'range', min: 50, max: 300, step: 5, id: uid + 'z' });
    c.zoomOut = h('output.st-chat-zoomv', { for: uid + 'z' });
    let zoomTimer = 0;
    const sendZoom = quiet => {
      const cur = chats().find(x => x.id === c.id);
      if (!cur) return;
      const zoom = Number(c.zoom.value);
      if (quiet) { Api.post('/api/chat-sources', { id: cur.id, zoom }); return; }
      changeChat(cur, { zoom }, I18n.t('settings.stream.chats.zoomSet', { name: cur.name, n: zoom }));
    };
    c.zoom.addEventListener('input', () => {
      c.zoomOut.textContent = c.zoom.value + ' %';
      c.zoomReset.classList.toggle('is-off', Number(c.zoom.value) === 100);
      clearTimeout(zoomTimer);
      zoomTimer = setTimeout(() => sendZoom(true), 120);
    });
    c.zoom.addEventListener('change', () => { clearTimeout(zoomTimer); sendZoom(false); });
    c.zoomReset = h('button.btn.small.ghost.icon-only.st-chat-zoom0', { type: 'button',
      title: I18n.t('settings.stream.chats.zoomReset'), 'aria-label': I18n.t('settings.stream.chats.zoomReset'),
      on: { click: () => { c.zoom.value = 100; c.zoomOut.textContent = '100 %'; sendZoom(false); } } }, [icon('undo', 14)]);
    // What it shows: the chat with its cards, the chat only, the cards only.
    c.parts = h('select.select.st-chat-style', { id: uid + 'p' });
    for (const v of ['all', 'chat', 'cards']) c.parts.appendChild(h('option', { value: v, text: I18n.t('settings.stream.chats.parts.' + v) }));
    c.parts.addEventListener('change', () => {
      const cur = chats().find(x => x.id === c.id);
      if (!cur) return;
      changeChat(cur, { parts: c.parts.value }, I18n.t('settings.stream.chats.partsSet', {
        name: cur.name, what: I18n.t('settings.stream.chats.parts.' + c.parts.value) }));
    });
    c.el = h('li.st-chat', [
      h('div.st-chat-head', [icon('screen', 18), c.name, c.sel]),
      c.scenes,
      h('div.st-chat-row', [h('label.st-chat-label', { for: uid + 's', i18n: 'settings.stream.chats.style' }), c.style]),
      h('div.st-chat-row', [h('label.st-chat-label', { for: uid + 'z', i18n: 'settings.stream.chats.zoom' }),
        h('div.st-chat-zoomrow', [c.zoom, c.zoomOut, c.zoomReset])]),
      h('div.st-chat-row', [h('label.st-chat-label', { for: uid + 'p', i18n: 'settings.stream.chats.parts' }), c.parts]),
      h('div.st-chat-row', [h('span.st-chat-label', { i18n: 'settings.stream.chats.size' }),
        h('div.st-chat-size', [c.w, h('span.st-size-x', { text: '×' }), c.h, applyBtn])]),
      presets,
    ]);
    return c;
  }

  function updateChatCard(c, src) {
    c.name.textContent = src.name;
    c.name.title = src.name;
    c.sel.hidden = !src.selected;
    c.el.classList.toggle('on', !!src.selected);
    c.scenes.textContent = src.scenes && src.scenes.length
      ? I18n.t('settings.stream.chats.scenes', { scenes: src.scenes.map(quoted).join(', ') })
      : I18n.t('settings.stream.chats.noScene');
    const info = stylesInfo();
    const def = info.list.find(x => x.id === info.def);
    const opts = [{ v: '', label: I18n.t('settings.stream.chats.follow', { style: def ? def.name : '' }) }]
      .concat(info.list.map(x => ({ v: x.id, label: x.name })));
    if (src.style && !info.list.some(x => x.id === src.style)) opts.push({ v: src.style, label: I18n.t('settings.stream.chats.missing') });
    const sig = JSON.stringify(opts);
    if (c.style.dataset.sig !== sig) {
      c.style.textContent = '';
      for (const o of opts) c.style.appendChild(h('option', { value: o.v, text: o.label }));
      c.style.dataset.sig = sig;
    }
    if (document.activeElement !== c.style) c.style.value = src.style || '';
    if (document.activeElement !== c.zoom) {
      const z = Number(src.zoom) || 100;
      c.zoom.value = z;
      c.zoomOut.textContent = z + ' %';
    }
    c.zoomReset.classList.toggle('is-off', (Number(c.zoom.value) || 100) === 100);
    if (document.activeElement !== c.parts) c.parts.value = ['chat', 'cards'].includes(src.parts) ? src.parts : 'all';
    if (!c.dirty && document.activeElement !== c.w && document.activeElement !== c.h) {
      c.w.value = src.width;
      c.h.value = src.height;
    }
  }

  function renderChats() {
    if (!view || !view.chatList) return;
    const list = chats();
    const keepIds = new Set(list.map(x => x.id));
    for (const [id, c] of view.chatCards) if (!keepIds.has(id)) { c.el.remove(); view.chatCards.delete(id); }
    let prev = null;
    for (const src of list) {
      let c = view.chatCards.get(src.id);
      if (!c) { c = chatCard(src); view.chatCards.set(src.id, c); }
      const want = prev ? prev.el.nextSibling : view.chatList.firstChild;
      if (c.el !== want) view.chatList.insertBefore(c.el, want);
      updateChatCard(c, src);
      prev = c;
    }
    const n = list.length;
    view.chatList.hidden = !n;
    view.noChats.hidden = !!n || !view.loaded;
    if (view.addBox) {
      // With chats in OBS, adding one more is a secondary action, folded away.
      view.addBox.classList.toggle('folded', n > 0);
      view.addSummary.hidden = !n;
      if (!n) view.addBox.open = true;
      else if (!view.lastCount) view.addBox.open = false;
      view.lastCount = n;
      view.addBtn.classList.toggle('primary', !n);
    }
  }

  async function loadChats() {
    const my = view;
    const r = await Api.get('/api/chat-sources');
    if (view !== my) return;
    view.loaded = true;
    if (r && r.ok !== false && Array.isArray(r.sources)) view.chats = r.sources;
    renderChats();
  }

  function sourceCard(ctx) {
    const app = ctx.app || {};
    const host = app.host || {};
    const card = h('div.card');
    card.appendChild(h('div.card-head', h('div', [h('h2', { i18n: 'settings.stream.chats.title' }), h('p.hint', { i18n: 'settings.stream.chats.hint' })])));
    view.chatCards = new Map();
    view.chats = Array.isArray(ctx.chatSources) ? ctx.chatSources.slice() : null;
    view.loaded = !!view.chats;
    view.chatList = h('ul.st-chats', { 'aria-label': I18n.t('settings.stream.chats.title') });
    view.noChats = h('p.st-sources', [icon('screen', 18), h('span', { i18n: 'settings.stream.noSources' })]);
    card.append(view.chatList, view.noChats);
    if (host.can_add_source) {
      const add = h('button.btn.primary', { type: 'button' }, [icon('plus', 18), h('span', { i18n: 'settings.stream.add' })]);
      add.addEventListener('click', async () => {
        add.disabled = true;
        const r = await Api.post('/api/host/add-source', chosenSize());
        add.disabled = false;
        if (r && r.ok !== false) ctx.toast(I18n.t('settings.stream.added'), { kind: 'ok' });
        else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
      });
      view.addBtn = add;
      view.addSummary = h('summary.st-add-summary', [icon('plus', 16), h('span', { i18n: 'settings.stream.addAnother' })]);
      view.addBox = h('details.st-add', [view.addSummary,
        h('div.st-add-body', [sizePicker(), h('div.actions.start.st-gap', add), h('p.hint.st-layout-hint', { i18n: 'settings.stream.size.hint' })])]);
      card.appendChild(view.addBox);
    } else {
      card.appendChild(h('div.notice.st-gap', [icon('info', 18), h('div.grow', h('span', { i18n: 'settings.stream.manualAdd' }))]));
    }
    const look = h('div.st-pointer', [icon('palette', 18), h('div.grow', [
      h('span', { i18n: 'settings.stream.lookText' }),
      h('span.hint', { i18n: 'settings.stream.propsText' }),
    ])]);
    const toStyles = h('button.btn.small', { type: 'button', on: { click: () => ctx.go('styles') } },
      [h('span', { i18n: 'settings.stream.openStyles' }), icon('chevron-right', 14)]);
    if (ctx.has('styles')) look.appendChild(toStyles);
    card.appendChild(look);
    renderChats();
    if (!view.chats) loadChats();
    return card;
  }

  function actionsCard(ctx) {
    const card = h('div.card');
    card.appendChild(h('div.card-head', h('div', h('h2', { i18n: 'settings.stream.check' }))));
    const test = h('button.btn', { type: 'button' }, [icon('test', 16), h('span', { i18n: 'settings.stream.test' })]);
    test.addEventListener('click', async () => {
      test.disabled = true;
      const r = await Api.post('/api/test', {});
      setTimeout(() => { test.disabled = false; }, 1500);
      if (r && r.ok !== false) ctx.toast(I18n.t('settings.stream.testSent'), { kind: 'ok' });
      else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    });
    const clear = h('button.btn.danger', { type: 'button' }, [icon('broom', 16), h('span', { i18n: 'settings.stream.clear' })]);
    clear.addEventListener('click', async () => {
      const ok = await ctx.confirm({ title: I18n.t('settings.stream.clearTitle'), text: I18n.t('settings.stream.clearText'),
        ok: I18n.t('settings.stream.clear'), danger: true });
      if (!ok) return;
      const r = await Api.post('/api/clear', {});
      if (r && r.ok !== false) ctx.toast(I18n.t('settings.stream.cleared'), { kind: 'ok' });
      else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    });
    card.append(
      h('div.row', [h('div.row-label', [h('span.title', { i18n: 'settings.stream.testTitle' }), h('span.hint', { i18n: 'settings.stream.testHint' })]),
        h('div.row-control', test)]),
      h('div.row', [h('div.row-label', [h('span.title', { i18n: 'settings.stream.clearRow' }), h('span.hint', { i18n: 'settings.stream.clearHint' })]),
        h('div.row-control', clear)]));
    return card;
  }

  // ---------- hidden people ----------
  function hiddenCard(ctx) {
    const card = h('div.card');
    card.appendChild(h('div.card-head', h('div', [h('h2', { i18n: 'settings.stream.hidden' }), h('p.hint', { i18n: 'settings.stream.hiddenHint' })])));
    const chips = h('ul.st-chips', { 'aria-label': I18n.t('settings.stream.hidden') });
    const input = h('input.input', { type: 'text', id: 'hiddenAdd', autocomplete: 'off', spellcheck: 'false',
      placeholder: I18n.t('settings.stream.hiddenPh'), 'aria-label': I18n.t('settings.stream.hiddenAdd') });
    const add = h('button.btn', { type: 'button' }, [icon('plus', 16), h('span', { i18n: 'common.add' })]);
    const form = h('div.st-inline-form', [input, add]);
    const err = h('p.hint.danger', { hidden: true, role: 'alert' });

    function render() {
      chips.textContent = '';
      const list = names(ctx.prefs && ctx.prefs.hiddenUsers);
      for (const n of list) {
        const rm = h('button.st-chip-x', { type: 'button', 'aria-label': I18n.t('settings.stream.hiddenRemove', { name: n }), title: I18n.t('common.remove') }, icon('close', 14));
        rm.addEventListener('click', () => commit(list.filter(x => x !== n), null));
        chips.appendChild(h('li.st-chip', [h('span', { text: n }), rm]));
      }
      if (!list.length) chips.appendChild(h('li.hint', { i18n: 'settings.stream.hiddenEmpty' }));
    }
    async function commit(list, after) {
      const value = list.join(',');
      if (value.length > HIDDEN_MAX) { err.textContent = I18n.t('settings.stream.hiddenTooLong'); err.hidden = false; return; }
      err.hidden = true;
      const r = await ctx.setPrefs({ hiddenUsers: value });
      if (r && r.ok !== false) { render(); if (after) after(); }
    }
    function addNow() {
      const fresh = input.value.split(/[\s,]+/).map(x => x.replace(/^@/, '').trim().toLowerCase()).filter(Boolean);
      if (!fresh.length) { input.focus(); return; }
      const list = names(ctx.prefs && ctx.prefs.hiddenUsers);
      const low = list.map(x => x.toLowerCase());
      for (const f of fresh) if (!low.includes(f)) list.push(f);
      commit(list, () => { input.value = ''; input.focus(); });
    }
    add.addEventListener('click', addNow);
    input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); addNow(); } });
    view.renderHidden = render;
    render();
    card.append(chips, form, err);
    return card;
  }

  // ---------- show on screen ----------
  // ---------------------------------------------------------------- what every chat shows
  // Shared by every chat in OBS whatever its style (prefs.chat; crates/core/src/look.rs, group
  // "chat"). Saved per field; the engine answers with the whole set.
  const HIDE_AFTER = [0, 5, 10, 15, 20, 30, 45, 60, 120, 300, 600];
  const EV_KEYS = ['evPaid', 'evSubs', 'evRaids', 'evOther'];
  function chatSettingsCard(ctx) {
    const ctl = {};
    const cur = () => (view && view.ctx.prefs && view.ctx.prefs.chat) || {};
    const save = (key, value) => ctx.setPrefs({ chat: { [key]: value } }).then(r => { if (!r || r.ok === false) sync(); });
    const label = (key, forId) => h(forId ? 'label.row-label' : 'div.row-label', forId ? { for: forId } : {}, [
      h('span.title', { text: I18n.t('styles.field.' + key) }),
      I18n.has('styles.hint.' + key) && I18n.t('styles.hint.' + key) ? h('span.hint', { text: I18n.t('styles.hint.' + key) }) : null]);
    const switchRow = key => {
      const id = 'chat-' + key;
      const input = h('input.switch', { type: 'checkbox', id });
      input.addEventListener('change', () => save(key, input.checked));
      ctl[key] = { set: v => { input.checked = !!v; } };
      return h('div.row.st-sw', [label(key, id), h('div.row-control', input)]);
    };
    const selectRow = (key, options, text) => {
      const id = 'chat-' + key;
      const sel = h('select.select.st-auto', { id });
      for (const v of options) sel.appendChild(h('option', { value: String(v), text: text(v) }));
      sel.addEventListener('change', () => save(key, typeof options[0] === 'number' ? Number(sel.value) : sel.value));
      ctl[key] = { set: v => { if (document.activeElement !== sel) sel.value = String(v); } };
      return h('div.row', [label(key, id), h('div.row-control', sel)]);
    };
    // Platforms: three toggles.
    const plats = h('div.sty-plats', { role: 'group', 'aria-label': I18n.t('styles.field.p') });
    const platBtns = {};
    for (const p of ['youtube', 'twitch', 'kick']) {
      const b = h('button.btn.small.sty-plat', { type: 'button', 'aria-pressed': 'false' },
        [Icons.platform(p, { size: 16, label: false }), h('span', { text: Icons.platformName(p) })]);
      b.addEventListener('click', () => {
        const on = new Set(String(cur().p || '').split(',').filter(Boolean));
        if (on.has(p)) on.delete(p); else on.add(p);
        save('p', ['youtube', 'twitch', 'kick'].filter(x => on.has(x)).join(','));
      });
      platBtns[p] = b;
      plats.appendChild(b);
    }
    ctl.p = { set: v => { const on = String(v || '').split(','); for (const p in platBtns) platBtns[p].setAttribute('aria-pressed', String(on.includes(p))); } };
    // The most messages on screen: a number.
    const max = h('input.input.st-num', { type: 'number', id: 'chat-max', min: 1, max: 200, step: 1 });
    max.addEventListener('change', () => {
      const n = Math.round(Number(max.value));
      if (n >= 1 && n <= 200) save('max', n); else sync();
    });
    ctl.max = { set: v => { if (document.activeElement !== max) max.value = String(v); } };
    const opt = (key, v) => I18n.t('styles.option.' + key + '.' + v);
    const hideText = v => (!v ? I18n.t('styles.hide.never') : v % 60 === 0 ? I18n.n('styles.hide.min', v / 60) : I18n.n('styles.hide.sec', v));
    const sub = key => h('h3.st-sub', { i18n: 'settings.stream.chat.' + key });
    const card = h('div.card', [
      h('div.card-head', h('div', [h('h2', { i18n: 'settings.stream.chat.title' }), h('p.hint', { i18n: 'settings.stream.chat.hint' })])),
      sub('messages'),
      h('div.row', [label('p'), h('div.row-control', plats)]),
      h('div.row', [label('max', 'chat-max'), h('div.row-control', max)]),
      selectRow('hide', HIDE_AFTER, hideText),
      switchRow('nocmd'),
      selectRow('via', ['mark', 'plain', 'hide'], v => opt('via', v)),
      sub('events'),
      evMatrix(),
      sub('names'),
      switchRow('avatars'),
      switchRow('icons'),
      switchRow('badges'),
      switchRow('at'),
    ]);
    // Donations, subs, raids, the rest: one row each, the three choices as columns, so the whole
    // set reads at a glance and takes one click per change.
    function evMatrix() {
      const modes = ['show', 'plain', 'hide'];
      const grid = h('div.st-evm', { role: 'table', 'aria-label': I18n.t('settings.stream.chat.events') });
      grid.appendChild(h('div.st-evm-row.st-evm-head', { role: 'row' }, [h('span', { role: 'columnheader' }),
        ...modes.map(m => h('span.st-evm-col', { role: 'columnheader', text: I18n.t('settings.stream.chat.ev.' + m) }))]));
      for (const key of EV_KEYS) {
        const name = 'chat-' + key;
        const radios = modes.map(m => {
          const r = h('input.st-evm-radio', { type: 'radio', name, value: m,
            'aria-label': I18n.t('styles.field.' + key) + ': ' + I18n.t('settings.stream.chat.ev.' + m) });
          r.addEventListener('change', () => { if (r.checked) save(key, m); });
          return r;
        });
        const hint = I18n.t('styles.hint.' + key);
        grid.appendChild(h('div.st-evm-row', { role: 'row', title: hint || null }, [
          h('span.st-evm-name', { role: 'rowheader', text: I18n.t('styles.field.' + key) }),
          ...radios.map(r => h('span.st-evm-cell', { role: 'cell' }, r))]));
        ctl[key] = { set: v => { for (const r of radios) r.checked = r.value === v; } };
      }
      return grid;
    }
    function sync() {
      const c = cur();
      for (const k in ctl) if (c[k] !== undefined) ctl[k].set(c[k]);
    }
    view.syncChat = sync;
    sync();
    return card;
  }

  // ---------------------------------------------------------------- on top of the screen
  // The chat in a transparent window over the game (a small program of its own, started and
  // stopped by the engine: GET/POST /api/desk → {available, running, edit}; the `desk` event).
  function deskCard(ctx) {
    let st = { available: false, running: false, edit: false, zoom: 100 };
    const pill = h('span.pill.small');
    const show = h('button.btn.primary', { type: 'button' });
    const move = h('button.btn', { type: 'button' });
    const missing = h('div.notice', [icon('info', 18), h('div.grow', h('span', { i18n: 'settings.desk.missing' }))]);
    const act = async (body, btn) => {
      btn.disabled = true;
      const r = await Api.post('/api/desk', body);
      btn.disabled = false;
      if (r && r.ok !== false) apply(r);
      else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    };
    show.addEventListener('click', () => act({ show: !st.running }, show));
    move.addEventListener('click', () => act({ edit: !st.edit }, move));
    // The text size of that window alone, 50..300 %: applied at once, also while it is shown.
    const zoom = h('input.st-chat-zoom', { type: 'range', min: 50, max: 300, step: 5, id: 'deskZoom' });
    const zoomOut = h('output.st-chat-zoomv', { for: 'deskZoom' });
    const zoomReset = h('button.btn.small.ghost.icon-only.st-chat-zoom0', { type: 'button',
      title: I18n.t('settings.stream.chats.zoomReset'), 'aria-label': I18n.t('settings.stream.chats.zoomReset') }, [icon('undo', 14)]);
    let zoomTimer = 0;
    const paintZoom = () => { zoomOut.textContent = zoom.value + ' %'; zoomReset.classList.toggle('is-off', Number(zoom.value) === 100); };
    const sendZoom = () => Api.post('/api/desk', { zoom: Number(zoom.value) });
    zoom.addEventListener('input', () => { paintZoom(); clearTimeout(zoomTimer); zoomTimer = setTimeout(sendZoom, 120); });
    zoom.addEventListener('change', () => { clearTimeout(zoomTimer); sendZoom().then(r => { if (r && r.ok !== false) ctx.saved(); }); });
    zoomReset.addEventListener('click', () => { zoom.value = 100; paintZoom(); sendZoom().then(r => { if (r && r.ok !== false) ctx.saved(); }); });
    const zoomRow = h('div.st-desk-zoom', [h('label.st-chat-label', { for: 'deskZoom', i18n: 'settings.stream.chats.zoom' }), h('div.st-chat-zoomrow', [zoom, zoomOut, zoomReset])]);
    function apply(d) {
      st = { available: !!d.available, running: !!d.running, edit: !!d.edit, zoom: Number(d.zoom) || st.zoom };
      zoomRow.hidden = !st.available;
      if (document.activeElement !== zoom) { zoom.value = String(st.zoom); paintZoom(); }
      missing.hidden = st.available;
      show.hidden = !st.available;
      move.hidden = !st.available || !st.running;
      pill.hidden = !st.running;
      pill.className = 'pill small ' + (st.edit ? 'accent' : 'ok');
      pill.textContent = I18n.t(st.edit ? 'settings.desk.state.edit' : 'settings.desk.state.on');
      show.classList.toggle('primary', !st.running);
      show.textContent = '';
      show.append(icon(st.running ? 'close' : 'screen', 16), h('span', { text: I18n.t(st.running ? 'settings.desk.hide' : 'settings.desk.show') }));
      move.classList.toggle('primary', st.edit);
      move.textContent = '';
      move.append(icon(st.edit ? 'check' : 'drag', 16), h('span', { text: I18n.t(st.edit ? 'common.done' : 'settings.desk.move') }));
    }
    apply(st);
    Api.get('/api/desk').then(r => { if (view && r && r.ok !== false) apply(r); });
    ctx.on('desk', d => { if (view) apply(d); });
    return h('div.card', [
      h('div.card-head', [h('div', [h('h2', { i18n: 'settings.desk.title' }), h('p.hint', { i18n: 'settings.desk.hint' })]), pill]),
      missing,
      h('div.actions.start.st-gap', [show, move]),
      zoomRow,
      h('p.hint.st-gap', { i18n: 'settings.desk.notes' }),
    ]);
  }

  // ---------------------------------------------------------------- show on screen
  // One place for the whole feature: on or off, how long, what the dock's button does, and what
  // goes on screen by itself. Off: the dock shows nothing of it and the stream draws no card.
  function featuredCard(ctx) {
    const prefs = () => (view && view.ctx.prefs) || {};
    const dock = () => prefs().dock || {};
    // On or off, both written out: a lone switch next to "On" did not say which state it was in.
    const onSeg = h('div.seg.small', { role: 'radiogroup', 'aria-labelledby': 'featOnT' });
    for (const v of ['on', 'off']) {
      const b = h('button', { type: 'button', role: 'radio', dataset: { v }, text: I18n.t('settings.stream.feat.' + v) });
      b.addEventListener('click', async () => {
        const r = await ctx.setPrefs({ featuredOn: v === 'on' });
        if (!r || r.ok === false) sync();
      });
      onSeg.appendChild(b);
    }
    // How long: for a number of seconds typed by hand, or until taken off (stored as 0).
    let lastSec = 15;
    const saveSec = async n => {
      const r = await ctx.setPrefs({ featuredSec: n });
      if (!r || r.ok === false) sync();
    };
    const timeSeg = h('div.seg.small', { role: 'radiogroup', 'aria-labelledby': 'featSecT' });
    for (const v of ['timed', 'keep']) {
      const b = h('button', { type: 'button', role: 'radio', dataset: { v },
        text: I18n.t(v === 'keep' ? 'settings.stream.untilRemoved' : 'settings.stream.featTime.timed') });
      b.addEventListener('click', () => saveSec(v === 'keep' ? 0 : lastSec));
      timeSeg.appendChild(b);
    }
    const sec = h('input.input.st-feat-sec', { type: 'number', id: 'featuredSec', min: '1', max: String(FEATURED_MAX), step: '1', inputmode: 'numeric',
      'aria-label': I18n.t('settings.stream.featTime.aria') });
    const typed = () => {
      const n = Math.round(Number(sec.value));
      if (!(n >= 1)) return sync(); // empty or nonsense: back to what is saved
      const fit = Math.min(FEATURED_MAX, n);
      sec.value = String(fit);
      if (fit !== Number(prefs().featuredSec)) saveSec(fit);
    };
    sec.addEventListener('change', typed);
    sec.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); sec.blur(); } });
    const secBox = h('label.st-feat-secbox', [sec, h('span.hint', { i18n: 'settings.stream.featTime.unit' })]);
    // The dock's quick button: for the time above, or until taken off.
    const keep = h('div.seg.small', { role: 'radiogroup', 'aria-labelledby': 'featKeepT' });
    for (const v of ['timed', 'keep']) {
      const b = h('button', { type: 'button', role: 'radio', dataset: { v } });
      b.addEventListener('click', () => ctx.setPrefs({ dock: { featureKeep: v === 'keep' } }).then(sync));
      keep.appendChild(b);
    }
    // By itself: moderators, VIPs, named people.
    const auto = h('div.stack.tight');
    const inputs = {};
    const users = h('input.input', { type: 'text', id: 'feat-autoUsers', maxlength: '1000', autocomplete: 'off', spellcheck: 'false', style: 'width: 100%',
      placeholder: I18n.t('settings.dock.auto.usersPh'), 'aria-label': I18n.t('settings.dock.auto.users') });
    const saveAuto = () => {
      const list = users.value.split(/[,\n]/).map(x => x.trim().replace(/^@+/, '')).filter(Boolean).join(', ').slice(0, 1000);
      return ctx.setPrefs({ dock: { autoFeature: { mods: inputs.mods.checked, vips: inputs.vips.checked, users: inputs.users.checked ? list : '' } } });
    };
    users.addEventListener('change', saveAuto);
    users.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); saveAuto(); } });
    for (const k of ['mods', 'vips', 'users']) {
      const id = 'feat-auto-' + k;
      const input = h('input', { type: 'checkbox', id });
      input.addEventListener('change', () => {
        if (k === 'users') { users.disabled = !input.checked; if (input.checked) users.focus(); }
        saveAuto();
      });
      inputs[k] = input;
      auto.appendChild(h('label.check', { for: id }, [input, h('span', { i18n: 'settings.dock.auto.' + k })]));
    }
    auto.appendChild(users);
    const rest = h('div', [
      h('div.row', [
        h('div.row-label', [h('span.title#featSecT', { i18n: 'settings.stream.featured' }), h('span.hint', { i18n: 'settings.stream.featuredHint' })]),
        h('div.row-control', h('div.st-feat-time', [timeSeg, secBox]))]),
      h('div.row', [
        h('div.row-label', [h('span.title#featKeepT', { i18n: 'settings.dock.featureFor' }), h('span.hint', { i18n: 'settings.dock.featureForHint' })]),
        h('div.row-control', keep)]),
      h('div.row', [
        h('div.row-label', [h('span.title', { i18n: 'settings.dock.auto' }), h('span.hint', { i18n: 'settings.dock.autoHint' })]),
        h('div.row-control.wide', auto)]),
      h('p.hint.st-feat-look', { i18n: 'settings.stream.feat.look' }),
    ]);
    const card = h('div.card', [
      h('div.card-head', h('div', [h('h2', { i18n: 'settings.stream.feat.title' }), h('p.hint', { i18n: 'settings.stream.feat.hint' })])),
      h('div.row', [
        h('div.row-label', [h('span.title#featOnT', { i18n: 'settings.stream.feat.state' })]),
        h('div.row-control', onSeg)]),
      rest,
    ]);
    function sync() {
      if (!view) return;
      const p = prefs();
      const isOn = p.featuredOn !== false;
      for (const b of onSeg.children) b.setAttribute('aria-checked', String((b.dataset.v === 'on') === isOn));
      rest.hidden = !isOn;
      const cur = Number(p.featuredSec);
      const timed = !(cur === 0);
      if (Number.isFinite(cur) && cur > 0) lastSec = cur;
      for (const b of timeSeg.children) b.setAttribute('aria-checked', String((b.dataset.v === 'timed') === timed));
      secBox.hidden = !timed;
      if (document.activeElement !== sec) sec.value = String(lastSec);
      const d = dock();
      const n = Number.isFinite(cur) && cur > 0 ? cur : 15;
      for (const b of keep.children) {
        b.textContent = b.dataset.v === 'keep' ? I18n.t('settings.dock.featureFor.keep') : I18n.t('settings.dock.featureFor.timed', { n });
        b.setAttribute('aria-checked', String((b.dataset.v === 'keep') === (d.featureKeep === true)));
      }
      const a = d.autoFeature && typeof d.autoFeature === 'object' ? d.autoFeature : {};
      inputs.mods.checked = a.mods === true;
      inputs.vips.checked = a.vips === true;
      if (document.activeElement !== users) {
        inputs.users.checked = !!a.users || (inputs.users.checked && !users.value.trim());
        if (a.users) users.value = a.users;
      }
      users.disabled = !inputs.users.checked;
    }
    view.syncFeatured = sync;
    sync();
    return card;
  }

  Settings.register({
    id: 'stream',
    icon: 'screen',
    areas: ['styles'],
    titleKey: 'settings.nav.stream',
    mount(el, ctx) {
      view = { el, ctx };
      el.append(sourceCard(ctx), deskCard(ctx), chatSettingsCard(ctx), featuredCard(ctx), actionsCard(ctx), hiddenCard(ctx));
      ctx.on('sources', list => { if (view && Array.isArray(list)) { view.chats = list.slice(); view.loaded = true; renderChats(); } });
      ctx.on('styles', () => renderChats());
      ctx.on('prefs', () => {
        if (view.renderHidden) view.renderHidden();
        if (view.syncFeatured) view.syncFeatured();
        if (view.syncChat) view.syncChat();
      });
    },
    unmount() { view = null; },
  });
})();
