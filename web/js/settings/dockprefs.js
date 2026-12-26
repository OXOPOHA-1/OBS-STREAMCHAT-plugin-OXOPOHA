// Settings section "Your chat" (id "dockprefs"): how the streamer's own chat panel looks.
//
// Dock preferences live in prefs.dock (GET/POST /api/prefs, shallow-merged; the `dock` event
// carries changes). Keys owned by this section; the dock page reads them, a missing key means
// the default:
//   look      string, default ""          "stream": messages look like the chat on stream (js/dock-style.js)
//   lookChat  string, default ""          which chat on stream, by its source id; "": the first one
//   theme, bg, ink, accent                the colours of the whole panel, see js/theme.js
//   fontSize  number 11..20, default 13   text size of messages, px
//   With the ordinary look only:
//   font      string, default ""          a font of this computer
//   compact   boolean, default true       the text begins right after the name; false: the name stands above it
//   airy      boolean, default false      with the name above: more room between messages
//   rows      string, default ""          "line" or "shade": what sets messages apart
//   time, badges  boolean, default true   what stands next to the name
//   platforms false or 'always', default missing    the mark of the platform; missing (or true, from beta.4): while channels of more than one are connected
//   avatars   boolean, default false      the same
//   oneColor  boolean, default false      names in the accent colour instead of everybody's own
//   emotes    number 100..200, default 100   size of emotes in percent
//
//   events    boolean, default true       show donations, subscriptions, raids and other events
//   deleted   boolean, default true       keep messages removed by moderators, crossed out
//                                         (false: they disappear like on stream)
//   quick buttons on a message (hover), fixed order; moderation ones only where the
//   signed-in account may moderate:
//   qbFeature  boolean, default true      show on screen
//   qbReply    boolean, default false     reply
//   qbDelete   boolean, default false     delete the message
//   qbTimeout  boolean, default true      timeout, for qbTimeoutSec
//   qbTimeoutSec number, default 600      one of 60, 300, 600, 1800, 3600, 86400
//   qbBan      boolean, default true      ban (asks inline: "Ban?" for 3 s)
//   qbHistory  boolean, default false     the person's message history
//   qbMore     boolean, default true      "⋯", the menu with everything (the right mouse button opens it, too)
//   featureKeep boolean, default false    "show on screen" from the quick button stays until taken
//                                         off (false: for featuredSec seconds, see Chat on stream)
//   autoFeature object {mods: bool, vips: bool, users: "a, b"}, default all off: messages that
//                                         the engine queues for the screen by itself (never events
//                                         or commands); validated by config::clean_dock
// Repeated messages in the dock are not a dock key: they follow filters.antispam.comboDock
// (true = the dock does what the stream does with repeats, false = the dock shows every message).
(function () {
  'use strict';
  const { h, icon } = Settings;
  const DEFAULTS = { fontSize: 13, emotes: 100, time: true, compact: true, airy: false, events: true, deleted: true,
    badges: true, avatars: false, oneColor: false, look: '', lookChat: '', font: '', rows: '',
    qbFeature: true, qbReply: false, qbDelete: false, qbTimeout: true, qbTimeoutSec: 600, qbBan: true, qbHistory: false, qbMore: true,
    featureKeep: false, showFeatured: true };
  // Everything that "Back to the original look" takes back.
  const LOOK_KEYS = ['theme', 'bg', 'ink', 'accent', 'look', 'lookChat', 'fontSize', 'font', 'compact', 'airy', 'rows', 'time',
    'platforms', 'badges', 'avatars', 'oneColor', 'emotes'];
  const COLORS = ['bg', 'ink', 'accent'];
  const QB = [['qbFeature', 'screen'], ['qbReply', 'reply'], ['qbDelete', 'trash'], ['qbTimeout', 'clock'], ['qbBan', 'ban'], ['qbHistory', 'message'], ['qbMore', 'more']];
  const TIMEOUTS = [60, 300, 600, 1800, 3600, 86400];
  const t = (key, vars) => I18n.t('settings.dock.' + key, vars);
  let view = null;

  const val = (dock, k) => (dock && typeof dock[k] === typeof DEFAULTS[k] ? dock[k] : DEFAULTS[k]);

  // ---------- saving ----------
  // What is being chosen shows at once, in the sample and in the colours of this page; the engine is told when the
  // hand rests. Until it has answered, `pending` lies over what it knows.
  let pending = {};
  let timer = 0;
  function dockNow() {
    const dock = Object.assign({}, view && view.ctx.prefs && view.ctx.prefs.dock, pending);
    for (const k of Object.keys(dock)) if (dock[k] === null) delete dock[k];
    return dock;
  }
  function change(patch, later) {
    Object.assign(pending, patch);
    sync();
    clearTimeout(timer);
    if (later) timer = setTimeout(flush, 300);
    else flush();
  }
  async function flush() {
    clearTimeout(timer);
    const sent = pending, ctx = view && view.ctx;
    if (!ctx || !Object.keys(sent).length) return;
    await ctx.setPrefs({ dock: Object.assign({}, sent) });
    // What was changed again in the meantime stays pending.
    for (const k of Object.keys(sent)) if (pending[k] === sent[k]) delete pending[k];
    sync();
  }

  // ---------- rows ----------
  const row = (title, hint, control, o = {}) => h('div.row' + (o.nowrap ? '.st-sw' : ''), [
    h(o.for ? 'label.row-label' : 'div.row-label', { for: o.for || null }, [
      h('span.title', { id: o.titleId || null, i18n: 'settings.dock.' + title }), hint ? h('span.hint', { i18n: 'settings.dock.' + hint }) : null]),
    h('div.row-control' + (o.wide ? '.wide' : ''), control)]);

  function switchRow(key, title, hint) {
    const id = 'dock-' + key;
    const input = h('input.switch', { type: 'checkbox', id, dataset: { part: key } });
    input.addEventListener('change', () => change({ [key]: input.checked }));
    view.sync.push(dock => { input.checked = val(dock, key); });
    return row(title, hint, input, { for: id, nowrap: true });
  }
  function rangeRow(key, title, min, max, step, unit) {
    const id = 'dock-' + key;
    const range = h('input', { type: 'range', id, min: String(min), max: String(max), step: String(step), dataset: { part: key } });
    const out = h('output', { for: id });
    range.addEventListener('input', () => change({ [key]: Number(range.value) }, true));
    range.addEventListener('change', flush);
    view.sync.push(dock => {
      const v = Math.min(max, Math.max(min, val(dock, key)));
      range.value = String(v);
      range.style.setProperty('--p', ((v - min) / (max - min) * 100) + '%');
      out.textContent = t(unit, { n: v });
    });
    return row(title, '', h('div.range', [range, out]), { for: id, wide: true });
  }
  // items: [value, name][]; read(dock) → value, write(value) → what is saved.
  function segRow(id, title, items, read, write, part) {
    const seg = window.FilterKit.seg({ small: true, labelledBy: id, value: items[0][0],
      items: items.map(([v, name]) => ({ v, label: t(name) })), onChange: v => change(write(v)) });
    view.sync.push(dock => seg.set(read(dock)));
    if (part) seg.el.dataset.part = part;
    return row(title, '', seg.el, { titleId: id });
  }

  // ---------- the panel as it will look ----------
  // The page of the panel itself, with people who are not there (js/dock-sample.js). It gets the theme that is on here,
  // also when that is only what OBS or the system looks like.
  // A click on a part of it leads to the setting of that part, as in the designer of the chat on stream. The page in
  // the frame knows nothing of that: a pane over it finds what lies under the pointer.
  const PARTS = [['.time', 'time', 'time'], ['.platform-icon', 'platforms', 'platforms'], ['.badge', 'badges', 'badges'], ['.avatar', 'avatars', 'avatars'],
    ['.emote', 'emotes', 'emotes'], ['.name', 'density', 'name'], ['.ev-label', 'events', 'events'], ['.text', 'fontSize', 'fontSize']];
  function sample() {
    const frame = h('iframe.st-dock-sample', { src: '/dock?sample=1', tabIndex: -1, 'aria-hidden': 'true', title: t('sample') });
    view.show = more => {
      if (frame.contentWindow) frame.contentWindow.postMessage(Object.assign({ type: 'dock-sample' }, more), location.origin);
    };
    const wear = dock => view.show({ dock: Object.assign({}, dock, { theme: Theme.now.id }), several: severalNow() });
    view.heard = e => {
      if (e.source === frame.contentWindow && e.origin === location.origin && e.data && e.data.type === 'dock-sample-ready') wear(dockNow());
    };
    window.addEventListener('message', view.heard);
    view.sync.push(wear);

    const mark = h('div.st-dock-mark', { hidden: true }, h('span'));
    const pane = h('div.st-dock-pane', { 'aria-hidden': 'true' }, mark);
    // [what it is, its box] at this place, or null.
    const under = e => {
      const at = pane.getBoundingClientRect(), page = frame.contentDocument;
      let el = page && page.elementFromPoint(e.clientX - at.left, e.clientY - at.top);
      for (; el && el !== page.body; el = el.parentElement) {
        const part = PARTS.find(x => el.matches('.msg ' + x[0]));
        if (part) return [part, el.getBoundingClientRect()];
      }
      return null;
    };
    const point = e => {
      const hit = under(e);
      mark.hidden = !hit;
      pane.style.cursor = hit ? 'pointer' : '';
      if (!hit) return;
      const [part, box] = hit;
      mark.firstChild.textContent = t('part.' + part[2]);
      mark.classList.toggle('low', box.top < 24);
      mark.classList.toggle('left', box.left > pane.clientWidth / 2);
      Object.assign(mark.style, { left: box.left - 3 + 'px', top: box.top - 2 + 'px', width: box.width + 6 + 'px', height: box.height + 4 + 'px' });
    };
    pane.addEventListener('pointermove', point);
    pane.addEventListener('pointerleave', () => { mark.hidden = true; });
    pane.addEventListener('click', e => { const hit = under(e); if (hit) lead(hit[0][1]); });
    view.sync.push(dock => { mark.hidden = true; pane.hidden = val(dock, 'look') === 'stream'; });
    return h('div.st-dock-stage', [frame, pane]);
  }
  // The setting of that part comes into sight and is ready for the keyboard.
  function lead(key) {
    const control = view.el.querySelector('[data-part="' + key + '"]');
    if (!control) return;
    const row = control.closest('.row, .st-bit');
    row.scrollIntoView({ block: 'center', behavior: 'smooth' });
    control.focus({ preventScroll: true });
    for (const el of view.el.querySelectorAll('.st-lit')) el.classList.remove('st-lit');
    void row.offsetWidth; // the same one once more: it lights up again
    row.classList.add('st-lit');
  }
  const severalNow = () => Icons.severalPlatforms(view.ctx.statuses);

  // ---------- ordinary or like on stream ----------
  function looks() {
    const box = h('div.st-looks', { role: 'radiogroup', 'aria-label': t('message') });
    for (const [v, name] of [['', 'usual'], ['stream', 'stream']]) {
      const input = h('input', { type: 'radio', name: 'dockLook', value: v });
      input.addEventListener('change', () => change({ look: v || null }));
      view.sync.push(dock => { input.checked = val(dock, 'look') === v; });
      box.append(h('label.st-look', [input, h('span.st-look-face', [
        h('span.title', { i18n: 'settings.dock.look.' + name }), h('span.hint', { i18n: 'settings.dock.look.' + name + 'Hint' })])]));
    }
    return box;
  }
  // Which chat it looks like, and what to know about its style.
  function streamInfo() {
    const select = h('select.select', { id: 'dock-lookChat' });
    select.addEventListener('change', () => change({ lookChat: select.value || null }));
    const chats = row('lookChat', '', select, { for: 'dock-lookChat', wide: true });
    const note = h('p.hint.st-dock-note', { 'aria-live': 'polite' });
    let asked = null, answer = null;
    async function ask(id) {
      asked = id;
      const r = await Api.get('/api/styles/on-stream?chat=' + encodeURIComponent(id));
      // Without an answer the question stays asked until the styles or the chats change, or the connection is back.
      if (asked !== id || !view || !r || r.ok === false) return;
      answer = r;
      sync();
    }
    view.styleChanged = () => { asked = null; view.show({ style: true }); sync(); };
    view.sync.push(dock => {
      const on = val(dock, 'look') === 'stream';
      const list = view.ctx.chatSources || [], chosen = val(dock, 'lookChat');
      chats.hidden = !on || list.length < 2;
      select.replaceChildren(...list.map(s => h('option', { value: s.id, text: s.name })));
      select.value = list.some(s => s.id === chosen) ? chosen : (list[0] || {}).id || '';
      note.hidden = !on || !answer;
      if (on && asked !== chosen) ask(chosen);
      if (on && answer) note.textContent = t(answer.page ? 'stream.page' : 'stream.style', { name: answer.name });
    });
    return [chats, note];
  }

  // ---------- colours ----------
  function colors() {
    const themes = h('div.st-themes', { role: 'radiogroup', 'aria-label': t('theme') });
    for (const one of Theme.READY) {
      const input = h('input', { type: 'radio', name: 'dockTheme', value: one.id });
      input.addEventListener('change', () => change({ theme: one.id, bg: null, ink: null, accent: null }));
      // A click on the theme that is chosen already takes own colours back, too.
      input.addEventListener('click', () => { if (Theme.now.own) input.dispatchEvent(new Event('change')); });
      view.sync.push(() => { input.checked = Theme.now.id === one.id && !Theme.now.own; });
      const face = h('span.st-theme-face', { 'aria-hidden': 'true' }, ['Aa', h('span.st-theme-dot', { style: 'background:' + one.accent })]);
      face.style.background = one.bg;
      face.style.color = one.ink;
      themes.append(h('label.st-theme', [input, face, h('span.st-theme-name', { i18n: 'settings.dock.theme.' + one.id })]));
    }
    const own = h('div.st-own-colors');
    for (const k of COLORS) {
      const input = h('input.color', { type: 'color', id: 'dock-' + k });
      input.addEventListener('input', () => change({ [k]: input.value }, true));
      input.addEventListener('change', flush);
      view.sync.push(() => { if (input.value !== Theme.now[k]) input.value = Theme.now[k]; });
      own.append(h('label', { for: 'dock-' + k }, [input, h('span', { i18n: 'settings.dock.color.' + k })]));
    }
    const moved = h('p.hint.st-dock-note', { 'aria-live': 'polite' });
    const movedAccent = h('p.hint.st-dock-note', { i18n: 'settings.dock.color.movedAccent', 'aria-live': 'polite' });
    view.sync.push(() => {
      moved.hidden = !Theme.now.moved;
      if (Theme.now.moved) moved.textContent = t('color.moved.' + Theme.now.moved);
      movedAccent.hidden = !Theme.now.movedAccent;
    });
    return [themes, own, moved, movedAccent];
  }

  // ---------- the text ----------
  function fontRow() {
    const select = h('select.select', { id: 'dock-font' });
    let names = [];
    select.addEventListener('change', () => change({ font: select.value || null }));
    const fill = dock => {
      const chosen = val(dock, 'font');
      const all = !chosen || names.includes(chosen) ? names : [chosen].concat(names);
      if (select.options.length !== all.length + 1) select.replaceChildren(h('option', { value: '', i18n: 'settings.dock.font.usual' }), ...all.map(n => h('option', { value: n, text: n })));
      select.value = chosen;
    };
    view.sync.push(fill);
    Api.get('/api/fonts').then(r => {
      if (!view || !r || !Array.isArray(r.fonts)) return;
      names = r.fonts;
      fill(dockNow());
    });
    return row('font', '', select, { for: 'dock-font', wide: true });
  }
  // What stands next to the name: a tick for each, with what it looks like.
  function bits() {
    const box = h('div.st-bits', { role: 'group', 'aria-label': t('bits') });
    const bit = (key, face, read, write) => {
      const input = h('input', { type: 'checkbox', id: 'dock-' + key, dataset: { part: key } });
      input.addEventListener('change', () => change({ [key]: write(input.checked) }));
      view.sync.push(dock => { input.checked = read(dock); });
      box.append(h('label.check.st-bit', { for: 'dock-' + key }, [input, h('span.st-bit-face', { 'aria-hidden': 'true' }, face), h('span', { i18n: 'settings.dock.' + key })]));
    };
    const plain = key => [dock => val(dock, key), on => on];
    bit('time', h('span.st-bit-time', { text: '18:50' }), ...plain('time'));
    bit('badges', Icons.badge('moderator', { size: 16 }), ...plain('badges'));
    // Nobody has chosen: the mark is there while there are several platforms. Choosing just that means the same again.
    const mark = h('span');
    bit('platforms', mark, dock => (dock.platforms === 'always' || (dock.platforms !== false && severalNow())), on => (on === severalNow() ? null : on && 'always'));
    bit('avatars', icon('user', 16), ...plain('avatars'));
    const hint = h('p.hint', { i18n: 'settings.dock.platformsHint' });
    view.sync.push(dock => {
      const one = view.ctx.statuses.find(s => ['twitch', 'youtube', 'kick'].includes(s.platform));
      const now = one ? one.platform : 'twitch';
      if (mark.dataset.p !== now) { mark.dataset.p = now; mark.replaceChildren(Icons.platform(now, { size: 16, label: false })); }
      hint.hidden = severalNow() || dock.platforms === false || dock.platforms === 'always';
    });
    return h('div.st-bits-row', [h('div.title', { i18n: 'settings.dock.bits' }), box, hint]);
  }
  // Everything about a message, first what is changed most often. The style of the stream has its own answer to it.
  function messageRows() {
    return [
      segRow('dockDensityT', 'density', [['compact', 'density.compact'], ['usual', 'density.usual'], ['airy', 'density.airy']],
        dock => (val(dock, 'compact') ? 'compact' : val(dock, 'airy') ? 'airy' : 'usual'),
        v => ({ compact: v === 'compact', airy: v === 'airy' || null }), 'density'),
      bits(),
      switchRow('oneColor', 'oneColor'),
      rangeRow('emotes', 'emotes', 100, 200, 10, 'percent'),
      segRow('dockRowsT', 'rows', [['', 'rows.none'], ['line', 'rows.line'], ['shade', 'rows.shade']], dock => val(dock, 'rows'), v => ({ rows: v || null })),
      fontRow()];
  }

  // ---------- back to the original ----------
  function resetButton() {
    const button = h('button.btn', { type: 'button', i18n: 'settings.dock.reset' });
    button.addEventListener('click', () => {
      const before = dockNow();
      change(Object.fromEntries(LOOK_KEYS.map(k => [k, null])));
      const back = Object.fromEntries(LOOK_KEYS.filter(k => before[k] !== undefined).map(k => [k, before[k]]));
      Api.toast(t('reset.done'), { kind: 'ok', action: { label: t('reset.undo'), run: () => { if (view) change(back); } } });
    });
    view.sync.push(dock => { button.disabled = !LOOK_KEYS.some(k => dock[k] !== undefined && dock[k] !== DEFAULTS[k]); });
    return h('div.st-dock-reset', button);
  }

  function repeatsRow() {
    const seg = window.FilterKit.seg({ small: true, labelledBy: 'dockRepeatsT', value: 'all',
      items: [{ v: 'all', label: t('repeats.all') }, { v: 'same', label: t('repeats.same') }],
      onChange: async v => { await view.ctx.setFilters({ antispam: { comboDock: v === 'same' } }); sync(); } });
    view.repeats = seg;
    view.repeatsHint = h('span.hint');
    return h('div.row', [
      h('div.row-label', [h('span.title#dockRepeatsT', { i18n: 'settings.dock.repeats' }), view.repeatsHint]),
      h('div.row-control', seg.el)]);
  }

  // Buttons on a message: checkboxes in the order they appear, the timeout with its length.
  function quickCard() {
    const list = h('div.stack.tight');
    for (const [k, ic] of QB) {
      const id = 'dock-' + k;
      const input = h('input', { type: 'checkbox', id });
      input.addEventListener('change', () => change({ [k]: input.checked }));
      view.inputs[k] = input;
      const label = h('label.check', { for: id }, [input, icon(ic, 16), h('span', { i18n: 'settings.dock.q.' + k.slice(2).toLowerCase() })]);
      if (k === 'qbFeature') {
        const how = h('select.select.small.st-auto', { id: 'dock-featureKeep', 'aria-label': t('featureFor') }, [h('option', { value: '' }), h('option', { value: '1', i18n: 'settings.dock.featureFor.keep' })]);
        how.addEventListener('change', () => change({ featureKeep: how.value === '1' }));
        view.inputs.featureKeep = how;
        list.appendChild(h('div.st-inline-form', [label, how]));
        continue;
      }
      if (k !== 'qbTimeout') { list.appendChild(label); continue; }
      const sel = h('select.select.small.st-auto', { id: 'dock-qbTimeoutSec', 'aria-label': t('q.timeoutFor') });
      for (const sec of TIMEOUTS) sel.appendChild(h('option', { value: String(sec), i18n: 'settings.dock.dur.' + sec }));
      sel.addEventListener('change', () => change({ qbTimeoutSec: Number(sel.value) }));
      view.inputs.qbTimeoutSec = sel;
      list.appendChild(h('div.st-inline-form', [label, sel]));
    }
    return h('div.card', [
      h('div.card-head', h('div', [h('h2', { i18n: 'settings.dock.quick' }), h('p.hint', { i18n: 'settings.dock.quickHint' })])),
      list]);
  }

  // How long a spotlighted message stays, and whose come by themselves, is set in "Chat on stream", where the whole
  // feature can be turned off too.

  let wearing = false; // the theme changes because of us
  function sync() {
    if (!view) return;
    const dock = dockNow();
    wearing = true;
    Theme.set(dock);
    wearing = false;
    for (const fn of view.sync) fn(dock);
    for (const [k] of QB) view.inputs[k].checked = val(dock, k);
    const sec = TIMEOUTS.includes(dock.qbTimeoutSec) ? dock.qbTimeoutSec : DEFAULTS.qbTimeoutSec;
    view.inputs.qbTimeoutSec.value = String(sec);
    view.inputs.qbTimeoutSec.disabled = !val(dock, 'qbTimeout');
    // Turned off in Chat on stream: its quick button is gone too.
    view.inputs.qbFeature.closest('div').hidden = !!(view.ctx.prefs && view.ctx.prefs.featuredOn === false);
    const secs = Number(view.ctx.prefs && view.ctx.prefs.featuredSec);
    const how = view.inputs.featureKeep;
    how.options[0].textContent = secs === 0 ? t('featureFor.usual') : t('featureFor.timed', { n: secs || 15 });
    how.value = dock.featureKeep === true ? '1' : '';
    how.disabled = !val(dock, 'qbFeature');
    const a = (view.ctx.filters && view.ctx.filters.antispam) || {};
    view.repeats.set(a.comboDock ? 'same' : 'all');
    const combo = ['count', 'row', 'hide'].includes(a.combo) ? a.combo : 'off';
    view.repeatsHint.textContent = t('repeats.stream.' + combo);
  }

  const card = (title, children) => h('div.card', [h('div.card-head', h('div', [h('h2', { i18n: 'settings.dock.' + title })])), ...children]);

  Settings.register({
    id: 'dockprefs',
    icon: 'message',
    css: false,
    titleKey: 'settings.nav.dockprefs',
    mount(el, ctx) {
      view = { el, ctx, inputs: {}, sync: [] };
      const picture = sample(), own = h('div', messageRows());
      view.sync.push(dock => { own.hidden = val(dock, 'look') === 'stream'; });
      el.append(
        picture,
        card('message', [looks(), ...streamInfo(), rangeRow('fontSize', 'fontSize', 11, 20, 1, 'px'), own]),
        card('theme', [...colors(), resetButton()]),
        card('what', [
          switchRow('events', 'events'),
          switchRow('deleted', 'deleted', 'deletedHint'),
          switchRow('showFeatured', 'showFeatured', 'showFeaturedHint'),
          repeatsRow()]),
        quickCard());
      for (const name of ['dock', 'prefs', 'filters', 'lang', 'status']) ctx.on(name, sync);
      for (const name of ['styles', 'sources']) ctx.on(name, view.styleChanged);
      view.dropTheme = Theme.onchange(() => { if (!wearing) sync(); }); // OBS itself has another theme now
      if (!Array.isArray(ctx.chatSources)) ctx.loadSources();
      sync();
    },
    unmount() {
      flush();
      window.removeEventListener('message', view.heard);
      view.dropTheme();
      view = null;
    },
  });
})();
