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
//   compact   boolean, default false      tighter rows (less padding, name and text on one line)
//   airy      boolean, default false      more room between messages
//   rows      string, default ""          "line" or "shade": what sets messages apart
//   time, platforms, badges  boolean, default true     what stands next to the name
//   avatars   boolean, default false      the same
//   oneColor  boolean, default false      names in the accent colour instead of everybody's own
//   emotes    number 100..200, default 100   size of emotes in percent
//
//   events    boolean, default true       show donations, subscriptions, raids and other events
//   deleted   boolean, default true       keep messages removed by moderators, crossed out
//                                         (false: they disappear like on stream)
//   quick buttons on a message (hover), fixed order, "⋯" always; moderation ones only where the
//   signed-in account may moderate:
//   qbFeature  boolean, default true      show on screen
//   qbReply    boolean, default false     reply
//   qbDelete   boolean, default false     delete the message
//   qbTimeout  boolean, default true      timeout, for qbTimeoutSec
//   qbTimeoutSec number, default 600      one of 60, 300, 600, 1800, 3600, 86400
//   qbBan      boolean, default true      ban (asks inline: "Ban?" for 3 s)
//   qbHistory  boolean, default false     the person's message history
//   featureKeep boolean, default false    "show on screen" from the quick button stays until taken
//                                         off (false: for featuredSec seconds, see Chat on stream)
//   autoFeature object {mods: bool, vips: bool, users: "a, b"}, default all off: messages that
//                                         the engine queues for the screen by itself (never events
//                                         or commands); validated by config::clean_dock
// Repeated messages in the dock are not a dock key: they follow filters.antispam.comboDock
// (true = the dock does what the stream does with repeats, false = the dock shows every message).
// Sound: the dock makes none, by design; there is deliberately no key for it.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const DEFAULTS = { fontSize: 13, emotes: 100, time: true, compact: false, airy: false, events: true, deleted: true,
    platforms: true, badges: true, avatars: false, oneColor: false, look: '', lookChat: '', font: '', rows: '',
    qbFeature: true, qbReply: false, qbDelete: false, qbTimeout: true, qbTimeoutSec: 600, qbBan: true, qbHistory: false,
    featureKeep: false, showFeatured: true };
  // Everything that "Back to the original look" takes back.
  const LOOK_KEYS = ['theme', 'bg', 'ink', 'accent', 'look', 'lookChat', 'fontSize', 'font', 'compact', 'airy', 'rows', 'time',
    'platforms', 'badges', 'avatars', 'oneColor', 'emotes'];
  const COLORS = ['bg', 'ink', 'accent'];
  const QB = [['qbFeature', 'screen'], ['qbReply', 'reply'], ['qbDelete', 'trash'], ['qbTimeout', 'clock'], ['qbBan', 'ban'], ['qbHistory', 'message']];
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
    const input = h('input.switch', { type: 'checkbox', id });
    input.addEventListener('change', () => change({ [key]: input.checked }));
    view.sync.push(dock => { input.checked = val(dock, key); });
    return row(title, hint, input, { for: id, nowrap: true });
  }
  function rangeRow(key, title, min, max, step, unit) {
    const id = 'dock-' + key;
    const range = h('input', { type: 'range', id, min: String(min), max: String(max), step: String(step) });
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
  function segRow(id, title, items, read, write) {
    const seg = window.FilterKit.seg({ small: true, labelledBy: id, value: items[0][0],
      items: items.map(([v, name]) => ({ v, label: t(name) })), onChange: v => change(write(v)) });
    view.sync.push(dock => seg.set(read(dock)));
    return row(title, '', seg.el, { titleId: id });
  }

  // ---------- the panel as it will look ----------
  // The page of the panel itself, with people who are not there (js/dock-sample.js). It gets the theme that is on here,
  // also when that is only what OBS or the system looks like.
  function sample() {
    const frame = h('iframe.st-dock-sample', { src: '/dock?sample=1', tabIndex: -1, inert: '', 'aria-hidden': 'true', title: t('sample') });
    view.show = more => {
      if (frame.contentWindow) frame.contentWindow.postMessage(Object.assign({ type: 'dock-sample' }, more), location.origin);
    };
    const wear = dock => view.show({ dock: Object.assign({}, dock, { theme: Theme.now.id }) });
    view.heard = e => {
      if (e.source === frame.contentWindow && e.origin === location.origin && e.data && e.data.type === 'dock-sample-ready') wear(dockNow());
    };
    window.addEventListener('message', view.heard);
    view.sync.push(wear);
    return frame;
  }

  // ---------- ordinary or like on stream ----------
  function looks() {
    const box = h('div.st-looks', { role: 'radiogroup', 'aria-label': t('look') });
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
    return [h('h3.st-dock-h', { i18n: 'settings.dock.theme' }), themes, own, moved, movedAccent];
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
  function textRows() {
    const more = h('details.group.st-more', [h('summary', h('span', { i18n: 'settings.dock.more' })), h('div.group-body', [
      switchRow('avatars', 'avatars'),
      switchRow('badges', 'badges'),
      switchRow('platforms', 'platforms'),
      switchRow('time', 'time'),
      switchRow('oneColor', 'oneColor'),
      rangeRow('emotes', 'emotes', 100, 200, 10, 'percent'),
      segRow('dockRowsT', 'rows', [['', 'rows.none'], ['line', 'rows.line'], ['shade', 'rows.shade']], dock => val(dock, 'rows'), v => ({ rows: v || null })),
    ])]);
    // The style of the stream has its own answer to all of these.
    const usual = h('div', [
      fontRow(),
      segRow('dockDensityT', 'density', [['compact', 'density.compact'], ['usual', 'density.usual'], ['airy', 'density.airy']],
        dock => (val(dock, 'compact') ? 'compact' : val(dock, 'airy') ? 'airy' : 'usual'),
        v => ({ compact: v === 'compact', airy: v === 'airy' || null })),
      more]);
    view.sync.push(dock => { usual.hidden = val(dock, 'look') === 'stream'; });
    return [rangeRow('fontSize', 'fontSize', 11, 20, 1, 'px'), usual];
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
    list.appendChild(h('label.check', [h('input', { type: 'checkbox', checked: true, disabled: true }), icon('more', 16), h('span', { i18n: 'settings.dock.q.more' })]));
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
      const picture = sample();
      el.append(
        picture,
        card('look', [looks(), ...streamInfo(), ...colors()]),
        card('text', [...textRows(), resetButton()]),
        card('what', [
          switchRow('events', 'events'),
          switchRow('deleted', 'deleted', 'deletedHint'),
          switchRow('showFeatured', 'showFeatured', 'showFeaturedHint'),
          repeatsRow()]),
        quickCard());
      for (const name of ['dock', 'prefs', 'filters', 'lang']) ctx.on(name, sync);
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
