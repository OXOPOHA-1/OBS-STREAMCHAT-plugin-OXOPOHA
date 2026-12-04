// Settings section "Your chat" (id "dockprefs"): how the streamer's own chat panel looks.
//
// Dock preferences live in prefs.dock (GET/POST /api/prefs, shallow-merged; the `dock` event
// carries changes). Keys owned by this section; the dock page reads them, a missing key means
// the default:
//   fontSize  number 11..20, default 13   text size of messages, px
//   time      boolean, default true       show the time of each message
//   compact   boolean, default false      tighter rows (less padding, name and text on one line)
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
  const DEFAULTS = { fontSize: 13, time: true, compact: false, events: true, deleted: true,
    qbFeature: true, qbReply: false, qbDelete: false, qbTimeout: true, qbTimeoutSec: 600, qbBan: true, qbHistory: false,
    featureKeep: false, showFeatured: true };
  const QB = [['qbFeature', 'screen'], ['qbReply', 'reply'], ['qbDelete', 'trash'], ['qbTimeout', 'clock'], ['qbBan', 'ban'], ['qbHistory', 'message']];
  const TIMEOUTS = [60, 300, 600, 1800, 3600, 86400];
  const SIZE_MIN = 11, SIZE_MAX = 20;
  let view = null;

  const val = (dock, k) => (dock && typeof dock[k] === typeof DEFAULTS[k] ? dock[k] : DEFAULTS[k]);

  function switchRow(key, titleKey, hintKey) {
    const id = 'dock-' + key;
    const input = h('input.switch', { type: 'checkbox', id });
    input.addEventListener('change', async () => {
      const r = await view.ctx.setPrefs({ dock: { [key]: input.checked } });
      if (!r || r.ok === false) sync();
    });
    view.inputs[key] = input;
    return h('div.row.st-sw', [
      h('label.row-label', { for: id }, [h('span.title', { i18n: titleKey }), hintKey ? h('span.hint', { i18n: hintKey }) : null]),
      h('div.row-control', input)]);
  }

  function sizeRow() {
    const id = 'dock-fontSize';
    const range = h('input', { type: 'range', id, min: String(SIZE_MIN), max: String(SIZE_MAX), step: '1' });
    const out = h('output', { for: id });
    const wrap = h('div.range', [range, out]);
    let timer = 0;
    const paint = () => {
      const v = Number(range.value);
      range.style.setProperty('--p', ((v - SIZE_MIN) / (SIZE_MAX - SIZE_MIN) * 100) + '%');
      out.textContent = I18n.t('settings.dock.px', { n: v });
      view.sample.style.fontSize = v + 'px';
    };
    range.addEventListener('input', () => {
      paint();
      clearTimeout(timer);
      timer = setTimeout(() => commitSize(range), 250);
    });
    range.addEventListener('change', () => { clearTimeout(timer); commitSize(range); });
    view.inputs.fontSize = range;
    view.paintSize = paint;
    return h('div.row', [
      h('label.row-label', { for: id }, [h('span.title', { i18n: 'settings.dock.fontSize' })]),
      h('div.row-control.wide', wrap)]);
  }
  async function commitSize(range) {
    const v = Number(range.value);
    if (val(view.ctx.prefs && view.ctx.prefs.dock, 'fontSize') === v) return;
    const r = await view.ctx.setPrefs({ dock: { fontSize: v } });
    if (!r || r.ok === false) sync();
  }

  function repeatsRow() {
    const seg = h('div.seg.small', { role: 'radiogroup', 'aria-labelledby': 'dockRepeatsT' });
    const opts = [['all', 'settings.dock.repeats.all'], ['same', 'settings.dock.repeats.same']];
    for (const [v, k] of opts) {
      const b = h('button', { type: 'button', role: 'radio', dataset: { v }, i18n: k });
      b.addEventListener('click', async () => {
        const r = await view.ctx.setFilters({ antispam: { comboDock: v === 'same' } });
        if (!r || r.ok === false) sync();
        else sync();
      });
      seg.appendChild(b);
    }
    view.repeats = seg;
    view.repeatsHint = h('span.hint');
    return h('div.row', [
      h('div.row-label', [h('span.title#dockRepeatsT', { i18n: 'settings.dock.repeats' }), view.repeatsHint]),
      h('div.row-control', seg)]);
  }

  async function save(patch) {
    const r = await view.ctx.setPrefs({ dock: patch });
    if (!r || r.ok === false) sync();
  }

  // Buttons on a message: checkboxes in the order they appear, the timeout with its length.
  function quickCard() {
    const list = h('div.stack.tight');
    for (const [k, ic] of QB) {
      const id = 'dock-' + k;
      const input = h('input', { type: 'checkbox', id });
      input.addEventListener('change', () => save({ [k]: input.checked }));
      view.inputs[k] = input;
      const label = h('label.check', { for: id }, [input, icon(ic, 16), h('span', { i18n: 'settings.dock.q.' + k.slice(2).toLowerCase() })]);
      if (k !== 'qbTimeout') { list.appendChild(label); continue; }
      const sel = h('select.select.small.st-auto', { id: 'dock-qbTimeoutSec', 'aria-label': I18n.t('settings.dock.q.timeoutFor') });
      for (const sec of TIMEOUTS) sel.appendChild(h('option', { value: String(sec), i18n: 'settings.dock.dur.' + sec }));
      sel.addEventListener('change', () => save({ qbTimeoutSec: Number(sel.value) }));
      view.inputs.qbTimeoutSec = sel;
      list.appendChild(h('div.st-inline-form', [label, sel]));
    }
    list.appendChild(h('label.check', [h('input', { type: 'checkbox', checked: true, disabled: true }), icon('more', 16), h('span', { i18n: 'settings.dock.q.more' })]));
    return h('div.card', [
      h('div.card-head', h('div', [h('h2', { i18n: 'settings.dock.quick' }), h('p.hint', { i18n: 'settings.dock.quickHint' })])),
      list]);
  }

  // "Show on screen" (its time, the quick button's choice, what goes there by itself) is set in
  // Chat on stream, where the whole feature can be turned off.

  function sync() {
    if (!view) return;
    const dock = (view.ctx.prefs && view.ctx.prefs.dock) || {};
    for (const k of ['time', 'compact', 'events', 'deleted', 'showFeatured']) view.inputs[k].checked = !!val(dock, k);
    for (const [k] of QB) view.inputs[k].checked = !!val(dock, k);
    const sec = TIMEOUTS.includes(dock.qbTimeoutSec) ? dock.qbTimeoutSec : DEFAULTS.qbTimeoutSec;
    view.inputs.qbTimeoutSec.value = String(sec);
    view.inputs.qbTimeoutSec.disabled = !val(dock, 'qbTimeout');
    // Turned off in Chat on stream: its quick button is gone too.
    view.inputs.qbFeature.closest('label').hidden = !!(view.ctx.prefs && view.ctx.prefs.featuredOn === false);
    view.inputs.fontSize.value = String(Math.min(SIZE_MAX, Math.max(SIZE_MIN, val(dock, 'fontSize'))));
    view.paintSize();
    const a = (view.ctx.filters && view.ctx.filters.antispam) || {};
    const same = !!a.comboDock;
    for (const b of view.repeats.children) b.setAttribute('aria-checked', String((b.dataset.v === 'same') === same));
    const combo = a.combo || 'off';
    view.repeatsHint.textContent = I18n.t('settings.dock.repeats.stream.' + (['count', 'row', 'hide'].includes(combo) ? combo : 'off'));
    view.sample.classList.toggle('compact', !!val(dock, 'compact'));
    view.sampleTime.forEach(t => { t.hidden = !val(dock, 'time'); });
  }

  // A small static sample so the size and density can be judged without opening the dock.
  function sample() {
    const times = [];
    const row = (name, color, textKey, mins) => {
      const t = h('span.st-sample-time', { text: I18n.time(Date.now() - mins * 60000) });
      times.push(t);
      return h('div.st-sample-row', [t, h('span.st-sample-name', { text: name, style: 'color:' + color }), h('span', { i18n: textKey })]);
    };
    const box = h('div.st-sample', { 'aria-hidden': 'true' }, [
      row('streamfan', '#7aa2ff', 'settings.dock.sample1', 2),
      row('night_owl', '#4adb8b', 'settings.dock.sample2', 1),
      row('Streamer', '#f5bb45', 'settings.dock.sample3', 0),
    ]);
    view.sampleTime = times;
    return box;
  }

  Settings.register({
    id: 'dockprefs',
    icon: 'message',
    titleKey: 'settings.nav.dockprefs',
    mount(el, ctx) {
      view = { el, ctx, inputs: {} };
      view.sample = sample();
      const look = h('div.card', [
        h('div.card-head', h('div', [h('h2', { i18n: 'settings.dock.look' })])),
        view.sample,
        sizeRow(),
        switchRow('time', 'settings.dock.time'),
        switchRow('compact', 'settings.dock.compact', 'settings.dock.compactHint'),
      ]);
      const what = h('div.card', [
        h('div.card-head', h('div', [h('h2', { i18n: 'settings.dock.what' })])),
        switchRow('events', 'settings.dock.events', 'settings.dock.eventsHint'),
        switchRow('deleted', 'settings.dock.deleted', 'settings.dock.deletedHint'),
        switchRow('showFeatured', 'settings.dock.showFeatured', 'settings.dock.showFeaturedHint'),
        repeatsRow(),
      ]);
      const quiet = h('div.notice', [icon('bell', 18), h('div.grow', [h('span.title', { i18n: 'settings.dock.sound' }), h('span.hint', { i18n: 'settings.dock.soundHint' })])]);
      el.append(look, what, quickCard(), quiet);
      ctx.on('dock', sync);
      ctx.on('prefs', sync);
      ctx.on('filters', sync);
      sync();
    },
    unmount() { view = null; },
  });
})();
