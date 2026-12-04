// Settings section "Channels": the channels to read, their live status, and the one explicit
// Save of the product (a typo here would cut the chat, so nothing applies until Save).
(function () {
  'use strict';
  const { h, icon } = Settings;
  const PLATFORMS = ['youtube', 'twitch', 'kick'];
  const LISTS = ['youtube', 'twitch', 'kick', 'youtubeVideos'];
  const PH = {
    youtube: 'settings.channels.ph.youtube', twitch: 'settings.channels.ph.twitch',
    kick: 'settings.channels.ph.kick', youtubeVideos: 'settings.channels.ph.videos',
  };
  const STREAMS_SHOWN = 3;

  // The draft survives a remount (language switch, reconnect) until it is saved or discarded.
  let draft = null;
  let view = null; // { el, ctx, lists: {key: HTMLElement}, statusBoxes: {...}, foot, saveBtn }

  const split = v => String(v || '').split(/[\s,]+/).map(s => s.trim()).filter(Boolean);
  function fromConfig(cfg) {
    const c = cfg || {};
    const d = {};
    for (const k of LISTS) d[k] = (c[k] || []).slice();
    return d;
  }
  function normalized(d) {
    const out = {};
    for (const k of LISTS) {
      const seen = new Set();
      out[k] = [];
      for (const v of d[k] || []) {
        for (const s of split(v)) {
          const low = s.toLowerCase();
          if (!seen.has(low)) { seen.add(low); out[k].push(s); }
        }
      }
    }
    return out;
  }
  function isDirty() {
    if (!draft || !view) return false;
    const a = normalized(draft), b = normalized(fromConfig(view.ctx.config));
    return LISTS.some(k => a[k].join('\n') !== b[k].join('\n'));
  }

  // ---------- one editable list of channels ----------
  function listEditor(key) {
    const box = h('div.st-chan-list', { dataset: { list: key } });
    function render(focusIndex) {
      box.textContent = '';
      const values = draft[key].length ? draft[key] : [''];
      values.forEach((v, i) => {
        const label = key === 'youtubeVideos' ? I18n.t('settings.channels.videos')
          : Icons.platformName(key);
        const input = h('input.input', {
          type: 'text', value: v, autocomplete: 'off', spellcheck: 'false',
          placeholder: I18n.t(PH[key]),
          'aria-label': values.length > 1 ? I18n.t('settings.channels.nth', { name: label, n: i + 1 }) : label,
        });
        if (i === 0 && key !== 'youtubeVideos') input.id = 'ch-' + key;
        input.addEventListener('input', () => { draft[key][i] = input.value; changed(); });
        input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); save(); } });
        const row = h('div.st-chan-row', input);
        if (values.length > 1 || v) {
          const rm = h('button.btn.icon.ghost', { type: 'button', 'aria-label': I18n.t('settings.channels.removeOne', { value: v || label }), title: I18n.t('common.remove') }, icon('close', 16));
          rm.addEventListener('click', () => {
            draft[key].splice(i, 1);
            render(Math.max(0, i - 1));
            changed();
          });
          row.appendChild(rm);
        }
        box.appendChild(row);
        if (focusIndex === i) setTimeout(() => input.focus(), 0);
      });
      const add = h('button.btn.ghost.small.st-chan-add', { type: 'button' }, [icon('plus', 16),
        h('span', { i18n: key === 'youtubeVideos' ? 'settings.channels.addVideo' : 'settings.channels.addMore' })]);
      add.addEventListener('click', () => {
        if (!draft[key].length) draft[key].push('');
        draft[key].push('');
        render(draft[key].length - 1);
      });
      box.appendChild(add);
    }
    box.render = render;
    render();
    return box;
  }

  // ---------- statuses ----------
  function statusClass(s) {
    return s.state === 'ok' ? 'ok' : s.state === 'error' ? 'danger' : s.state === 'connecting' ? 'muted' : 'warn';
  }
  function statusItem(s) {
    const li = h('li.st-status', [
      h('span.st-dot.' + statusClass(s), { 'aria-hidden': 'true' }),
      h('span.st-status-name.ellipsis', { text: s.channel || Icons.platformName(s.platform) }),
      h('span.st-status-text', { text: s.text || '' }),
    ]);
    const wrap = h('div.st-status-wrap', li);
    if (s.detail) wrap.appendChild(h('p.hint.st-status-detail', { text: s.detail }));
    if (Array.isArray(s.streams) && s.streams.length) {
      const ul = h('ul.st-streams');
      for (const st of s.streams.slice(0, STREAMS_SHOWN)) {
        const safe = /^https?:\/\//i.test(String(st.url || '')); // a link from the engine: web addresses only
        const a = h('a', { href: safe ? st.url : '#', target: '_blank', rel: 'noopener noreferrer', text: st.title || st.url || '' });
        const note = st.state === 'ok' ? (st.upcoming ? I18n.t('settings.channels.upcoming') : '') : st.text;
        ul.appendChild(h('li', [icon(st.upcoming ? 'clock' : 'play', 14), a, note ? h('span.hint', { text: note }) : null]));
      }
      if (s.streams.length > STREAMS_SHOWN) {
        ul.appendChild(h('li.hint', { text: I18n.n('settings.channels.moreStreams', s.streams.length - STREAMS_SHOWN) }));
      }
      wrap.appendChild(ul);
    }
    return wrap;
  }
  function groupOf(s) {
    const k = String(s.key || '');
    if (k.startsWith('youtube:v:')) return 'youtubeVideos';
    if (k === 'app:route' || k === 'app:proxy') return s.state === 'ok' ? null : 'youtube';
    if (k.startsWith('bad:')) return k.split(':')[1] || null;
    if (s.platform === 'app') return null;
    return PLATFORMS.includes(s.platform) ? s.platform : null;
  }
  function renderStatuses() {
    if (!view) return;
    const by = {};
    for (const s of view.ctx.statuses) {
      const g = groupOf(s);
      if (!g) continue;
      (by[g] = by[g] || []).push(s);
    }
    for (const key of LISTS) {
      const box = view.statusBoxes[key];
      if (!box) continue;
      box.textContent = '';
      const list = (by[key] || []).sort((a, b) => String(a.channel).localeCompare(String(b.channel)));
      for (const s of list) box.appendChild(statusItem(s));
      if (key === 'youtube' && list.some(s => s.key === 'app:route' || s.key === 'app:proxy')) {
        box.appendChild(h('button.link.st-status-more', { type: 'button', i18n: 'settings.channels.routeMore',
          on: { click: () => view.ctx.go('advanced') } }));
      }
      box.hidden = !box.firstChild;
    }
  }

  // ---------- save ----------
  function changed() {
    if (!view) return;
    const dirty = isDirty();
    view.ctx.dirty(dirty);
    view.foot.classList.toggle('dirty', dirty);
    view.unsaved.hidden = !dirty;
    view.discard.hidden = !dirty;
    view.saveBtn.disabled = !dirty;
  }

  async function save() {
    if (!view || view.saving) return false;
    if (!isDirty()) return true;
    const ctx = view.ctx;
    const lists = normalized(draft);
    view.saving = true;
    view.saveBtn.classList.add('busy');
    const r = await ctx.setConfig(lists);
    if (!view) return !!(r && r.ok !== false);
    view.saving = false;
    view.saveBtn.classList.remove('busy');
    if (!r || r.ok === false) { changed(); return false; }
    draft = fromConfig(ctx.config);
    const none = !PLATFORMS.some(p => lists[p].length) && !lists.youtubeVideos.length;
    if (r.warn) ctx.toast(I18n.t('settings.channels.savedWarn', { warn: r.warn }), { kind: 'info', duration: 9000 });
    else if (none) ctx.toast(I18n.t('settings.channels.savedNone'), { kind: 'info' });
    else ctx.toast(I18n.t('settings.channels.saved'), { kind: 'ok' });
    redraw();
    return true;
  }

  function discard() {
    draft = fromConfig(view.ctx.config);
    redraw();
  }

  function redraw() {
    if (!view) return;
    for (const k of LISTS) view.lists[k].render();
    view.empty.hidden = PLATFORMS.some(p => (view.ctx.config[p] || []).length) || (view.ctx.config.youtubeVideos || []).length > 0;
    changed();
  }

  // ---------- mount ----------
  function mount(el, ctx) {
    if (!draft) draft = fromConfig(ctx.config);
    view = { el, ctx, lists: {}, statusBoxes: {}, saving: false };

    const refresh = h('button.btn.ghost.small', { type: 'button', title: I18n.t('settings.channels.refreshHint') },
      [icon('refresh', 16), h('span', { i18n: 'settings.channels.refresh' })]);
    refresh.addEventListener('click', async () => {
      refresh.disabled = true;
      const r = await Api.post('/api/refresh', {});
      setTimeout(() => { refresh.disabled = false; }, 3000);
      if (r && r.ok !== false) ctx.toast(I18n.t('settings.channels.refreshing'), { kind: 'info' });
      else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    });

    const card = h('div.card');
    card.appendChild(h('div.card-head', h('div', [h('h2', { i18n: 'settings.channels.mine' }), h('p.hint', { i18n: 'settings.channels.mineHint' })])));
    view.empty = h('div.notice.info.st-gap', [icon('info', 18), h('div.grow', h('span', { i18n: 'settings.channels.empty' }))]);
    card.appendChild(view.empty);

    for (const p of PLATFORMS) {
      const block = h('div.st-plat');
      block.appendChild(h('label.st-plat-label', { for: 'ch-' + p }, [Icons.platform(p, { size: 18, label: false }), h('span', { text: Icons.platformName(p) })]));
      view.lists[p] = listEditor(p);
      block.appendChild(view.lists[p]);
      if (p === 'youtube') block.appendChild(h('div.st-yt-auto', [h('p.hint', { i18n: 'settings.channels.ytAuto' }), refresh]));
      view.statusBoxes[p] = h('div.st-status-list', { 'aria-live': 'polite' });
      block.appendChild(view.statusBoxes[p]);
      card.appendChild(block);
    }

    const more = h('details.group.st-more');
    more.appendChild(h('summary', [icon('sliders', 18), h('span', { i18n: 'common.more' })]));
    const body = h('div.group-body');
    body.appendChild(h('div.st-plat', [
      h('span.st-plat-label', [Icons.platform('youtube', { size: 18, label: false }), h('span', { i18n: 'settings.channels.videos' })]),
      h('p.hint', { i18n: 'settings.channels.videosHint' }),
      (view.lists.youtubeVideos = listEditor('youtubeVideos')),
      (view.statusBoxes.youtubeVideos = h('div.st-status-list', { 'aria-live': 'polite' })),
    ]));
    more.appendChild(body);
    if (draft.youtubeVideos.length) more.open = true;
    card.appendChild(more);

    view.unsaved = h('span.st-unsaved', [h('span.st-dot.warn', { 'aria-hidden': 'true' }), h('span', { i18n: 'settings.channels.unsaved' })]);
    view.discard = h('button.btn.ghost', { type: 'button', i18n: 'settings.channels.discard', on: { click: discard } });
    view.saveBtn = h('button.btn.primary', { type: 'button', on: { click: save } }, h('span', { i18n: 'common.save' }));
    view.foot = h('div.st-savebar', [view.unsaved, h('span.grow'), view.discard, view.saveBtn]);
    el.append(card, view.foot);

    ctx.on('status', renderStatuses);
    ctx.on('config', () => { if (!isDirty()) { draft = fromConfig(ctx.config); redraw(); } });
    renderStatuses();
    redraw();
  }

  function unmount() {
    if (draft && !isDirty()) draft = null;
    view = null;
  }

  Settings.register({ id: 'channels', icon: 'link', titleKey: 'settings.nav.channels', mount, unmount, save,
    discard() { draft = null; } });
})();
