// The chats in OBS: what each of them shows, how large it is, and adding one more. The third page of "Chat on stream".
//
// LookSources.create(env) → { el, sync(), show('spot') }. `env`: ctx of the settings page, list (the chats, as GET /api/chat-sources
// gives them), nameOf(reference of a style), data() (all styles), open(part of the designer).
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (key, params) => I18n.t('look.' + key, params);
  const SIZES = Settings.CHAT_SIZES;
  const PLATFORMS = ['youtube', 'twitch', 'kick'];
  const EVENTS = ['evPaid', 'evSubs', 'evRaids', 'evOther'];
  const SPOT_MAX = 600; // seconds; the engine keeps no more (featured_sec in crates/server/src/config.rs)

  function create(env) {
    const { ctx } = env;
    const cards = new Map();
    const chats = h('div.lk-list-of-cards');
    const add = h('div.card.lk-card');
    const rest = h('div.lk-list-of-cards');
    const el = h('div.lk-panel-part', [chats, add, rest]);
    const syncs = [];
    let addOf = null;
    let spotEl = null;

    async function send(id, patch) {
      const r = await Api.post('/api/chat-sources', Object.assign({ id }, patch));
      if (r && Array.isArray(r.sources)) { env.list = r.sources; sync(); }
      if (!r || r.ok === false) ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
      else ctx.saved();
      return !!(r && r.ok !== false);
    }

    const controlEnv = (id, extra) => Object.assign({
      M: { field: () => null }, scoped: false, says: () => false, colors: () => ({}),
      read: key => { const s = env.list.find(x => x.id === id) || {}; return s[key]; },
      change: values => send(id, values),
    }, extra);

    // One chat: its style, its text, what of the chat it shows, its place on the canvas.
    function card(src) {
      const id = src.id;
      const now = () => env.list.find(x => x.id === id) || src;
      const name = h('h3.ellipsis');
      const pill = h('span.pill.accent.small', { text: t('obs.selected') });
      const scenes = h('p.hint.ellipsis');
      // The same source in several places has one name and one style there.
      const apart = h('button.btn.small', { type: 'button' }, [icon('copy', 16), h('span', { text: t('obs.apart') })]);
      const twice = h('div.lk-chat-twice', [h('p.hint'), apart]);
      apart.addEventListener('click', async () => {
        const s = now();
        const split = scene => send(id, { split: scene });
        if (s.doubled && s.doubled.length) { apart.disabled = true; await split(''); apart.disabled = false; return; }
        Api.menu(apart, [{ heading: t('obs.apart.where') }].concat(s.scenes.map(scene => ({ label: scene, run: () => split(scene) }))), { align: 'end', label: t('obs.apart') });
      });
      const styleText = h('span.ellipsis');
      const style = h('button.btn.small.lk-select', { type: 'button', 'aria-haspopup': 'menu', 'aria-label': t('obs.style') }, [styleText, icon('chevron-down', 14)]);
      style.addEventListener('click', () => {
        const d = env.data();
        const own = now().style || '';
        const one = (ref, label) => ({ label, checked: own === ref, run: () => send(id, { style: ref }) });
        const items = [one('', t('obs.style.usual', { name: env.nameOf(d.defaultStyle) }))];
        if (d.styles.length) items.push({ heading: t('gallery.mine') }, ...d.styles.map(s => one(s.id, s.name)));
        for (const g of d.groups) {
          const list = d.presets.filter(p => p.group === g.id);
          if (list.length) items.push({ heading: g.name }, ...list.map(p => one(p.id, p.name)));
        }
        Api.menu(style, items, { align: 'end', label: t('obs.style') });
      });
      let zoomTimer = 0;
      const list = window.LookControls.draw([
        { kind: 'slider', path: 'zoom', label: 'chatSize', soft: [50, 200] },
        { kind: 'pick', path: 'parts', label: 'obs.parts', options: [['all', 'obs.parts.all'], ['chat', 'obs.parts.chat'], ['cards', 'obs.parts.cards']] },
      ], controlEnv(id, {
        M: { field: () => ({ kind: 'number', min: 50, max: 300, step: 5, unit: '%' }) },
        read: key => (key === 'zoom' ? Number(now().zoom) || 100 : now().parts || 'all'),
        change: values => {
          if (values.zoom === undefined) { send(id, values); return; }
          now().zoom = values.zoom;
          list.sync();
          clearTimeout(zoomTimer);
          zoomTimer = setTimeout(() => send(id, { zoom: values.zoom }), 150);
        },
      }));
      // The size on the canvas: ready ones, or typed.
      const num = label => h('input.input.small.lk-px', { type: 'text', inputmode: 'numeric', maxlength: '4', 'aria-label': t(label), title: t(label) });
      const w = num('obs.width'), hh = num('obs.height');
      const typed = () => {
        const width = Math.round(Number(w.value)), height = Math.round(Number(hh.value));
        if (!(width >= 100 && width <= 8192 && height >= 100 && height <= 8192)) { sync(); return; }
        if (width !== now().width || height !== now().height) send(id, { width, height });
      };
      for (const input of [w, hh]) {
        input.addEventListener('change', typed);
        input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); input.blur(); } });
      }
      const ready = h('button.btn.small.icon', { type: 'button', 'aria-haspopup': 'menu', title: t('obs.ready'), 'aria-label': t('obs.ready') }, icon('chevron-down', 14));
      ready.addEventListener('click', () => Api.menu(ready, SIZES.map(s => ({ label: I18n.t(s.key), hint: s.w + ' × ' + s.h,
        checked: s.w === now().width && s.h === now().height, run: () => send(id, { width: s.w, height: s.h }) })), { align: 'end', label: t('obs.ready') }));
      const el = h('div.card.lk-card.lk-chat', [
        h('div.lk-chat-head', [icon('screen', 18), h('div.grow', [name, scenes]), pill]),
        twice,
        h('div.lk-row', [h('span.lk-label', { text: t('obs.style') }), h('div.lk-end', style)]),
        list.el,
        h('div.lk-row', [h('span.lk-label', { text: t('obs.size') }), h('div.lk-end', [w, h('span.faint', { text: '×' }), hh, ready])]),
      ]);
      return { el, sync() {
        const s = now();
        name.textContent = s.name;
        name.title = s.name;
        pill.hidden = !s.selected;
        scenes.textContent = s.scenes && s.scenes.length ? t('obs.scenes', { scenes: s.scenes.join(', ') }) : t('obs.noScene');
        const both = !!(s.doubled && s.doubled.length);
        twice.hidden = !both && !(s.scenes && s.scenes.length > 1);
        twice.firstChild.textContent = both ? t('obs.twice', { scenes: s.doubled.join(', ') }) : t('obs.shares');
        styleText.textContent = s.style ? env.nameOf(s.style) : t('obs.style.usual', { name: env.nameOf(env.data().defaultStyle) });
        list.sync();
        if (document.activeElement !== w) w.value = s.width;
        if (document.activeElement !== hh) hh.value = s.height;
      } };
    }

    // The shape of a size, as a small sheet.
    function shape(s, side) {
      const k = side / Math.max(s.w, s.h);
      return h('i', { style: 'width:' + Math.round(s.w * k) + 'px;height:' + Math.round(s.h * k) + 'px' });
    }

    function drawAdd() {
      const can = !!(ctx.app && ctx.app.host && ctx.app.host.can_add_source);
      const n = env.list.length;
      const key = can + ' ' + !n + I18n.lang;
      if (addOf === key) return;
      addOf = key;
      add.textContent = '';
      if (!can) {
        add.append(h('div.lk-chat-head', [icon('info', 18), h('div.grow', h('p.hint', { text: I18n.t('settings.stream.manualAdd') }))]));
        return;
      }
      let size = SIZES[1];
      const buttons = SIZES.map(s => h('button.lk-tile', { type: 'button', role: 'radio', on: { click: () => { size = s; mark(); } } },
        [h('span.lk-shape', shape(s, 32)), h('span', { text: I18n.t(s.key) })]));
      const mark = () => buttons.forEach((b, i) => b.setAttribute('aria-checked', String(SIZES[i] === size)));
      mark();
      const go = h('button.btn.block' + (n ? '' : '.primary'), { type: 'button' }, [icon('plus', 18), h('span', { text: t(n ? 'obs.addAnother' : 'obs.add') })]);
      go.addEventListener('click', async () => {
        go.disabled = true;
        const r = await Api.post('/api/host/add-source', { width: size.w, height: size.h });
        go.disabled = false;
        if (r && r.ok !== false) ctx.toast(I18n.t('settings.stream.added'), { kind: 'ok' });
        else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
      });
      add.append(h('h3', { text: t(n ? 'obs.addAnother.title' : 'obs.add.title') }), h('p.hint', { text: t('obs.add.hint') }),
        h('div.lk-tiles.four', { role: 'radiogroup', 'aria-label': t('obs.size') }, buttons), go);
    }

    // A message picked in the streamer's own chat stands large on stream: whether, for how long, and whose messages come
    // there by themselves.
    function spotCard() {
      const prefs = () => ctx.prefs || {};
      const auto = () => { const a = (prefs().dock || {}).autoFeature; return a && typeof a === 'object' ? a : {}; };
      const save = patch => ctx.setPrefs(patch).then(() => sync());
      const chip = (key, run) => h('button.lk-chip', { type: 'button', text: t(key), on: { click: run } });
      const row = (label, ...end) => h('div.lk-row', [h('span.lk-label', { text: t(label) }), h('div.lk-end', end)]);
      const on = h('input.switch', { type: 'checkbox', 'aria-label': t('part.spot') });
      on.addEventListener('change', () => save({ featuredOn: on.checked }));
      // So many seconds, or until it is taken off (0).
      let last = 15;
      const secs = h('input.input.small.lk-px', { type: 'text', inputmode: 'numeric', maxlength: '4', 'aria-label': t('obs.spot.secs') });
      const typed = () => {
        const n = Math.min(SPOT_MAX, Math.round(Number(secs.value)));
        if (n >= 1 && n !== Number(prefs().featuredSec)) save({ featuredSec: n });
        else sync();
      };
      secs.addEventListener('change', typed);
      secs.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); secs.blur(); } });
      const keep = chip('obs.spot.keep', () => save({ featuredSec: Number(prefs().featuredSec) === 0 ? last : 0 }));
      const unit = h('span.faint', { text: t('obs.spot.unit') });
      // Nobody has to press anything for these.
      const names = h('input.input.small', { type: 'text', maxlength: '1000', autocomplete: 'off', spellcheck: 'false', placeholder: t('obs.spot.names'), 'aria-label': t('obs.spot.names') });
      let asked = false; // the field for names is open and still empty
      const saveAuto = patch => save({ dock: { autoFeature: Object.assign({ mods: false, vips: false, users: '' }, auto(), patch) } });
      const typedNames = () => saveAuto({ users: names.value.split(/[,\n]/).map(x => x.trim().replace(/^@+/, '')).filter(Boolean).join(', ').slice(0, 1000) });
      names.addEventListener('change', typedNames);
      names.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); names.blur(); } });
      const mods = chip('obs.spot.mods', () => saveAuto({ mods: !auto().mods }));
      const vips = chip('obs.spot.vips', () => saveAuto({ vips: !auto().vips }));
      const users = chip('obs.spot.users', () => {
        asked = !(asked || auto().users);
        if (asked) { sync(); names.focus(); } else { names.value = ''; saveAuto({ users: '' }); }
      });
      const more = h('div', [
        row('obs.spot.time', secs, unit, keep),
        h('div.lk-row.tall', [h('span.lk-label', { text: t('obs.spot.auto') }), h('div.lk-chips', [mods, vips, users]), names, h('p.hint', { text: t('obs.spot.auto.hint') })]),
      ]);
      syncs.push(() => {
        const n = Number(prefs().featuredSec);
        const kept = n === 0;
        if (n > 0) last = n;
        on.checked = prefs().featuredOn !== false;
        more.hidden = !on.checked;
        keep.setAttribute('aria-pressed', String(kept));
        secs.hidden = unit.hidden = kept;
        if (document.activeElement !== secs) secs.value = String(last);
        const a = auto();
        mods.setAttribute('aria-pressed', String(!!a.mods));
        vips.setAttribute('aria-pressed', String(!!a.vips));
        users.setAttribute('aria-pressed', String(!!a.users || asked));
        names.hidden = !a.users && !asked;
        if (document.activeElement !== names) names.value = a.users || '';
      });
      const look = h('button.lk-line.wide', { type: 'button', on: { click: () => env.open('spot') } }, [icon('palette', 18), h('span.ellipsis', { text: t('obs.spot.look') }), icon('chevron-right', 16)]);
      more.appendChild(look);
      return (spotEl = h('div.card.lk-card', [row('obs.spot.on', on), more]));
    }

    // What every chat on stream shows, whatever its style.
    function drawRest() {
      const chat = () => (ctx.prefs && ctx.prefs.chat) || {};
      const save = patch => ctx.setPrefs({ chat: patch }).then(() => sync());
      const list = window.LookControls.draw([
        { kind: 'several', path: 'p', label: 'obs.platforms', options: PLATFORMS.map(p => [p, 'platforms.' + p]) },
        { kind: 'switch', path: 'nocmd', label: 'obs.commands', tell: 'obs.commands.tell' },
        { kind: 'switch', path: 'at', label: 'obs.mentions' },
        { kind: 'pick', path: 'via', label: 'obs.shared', options: [['mark', 'obs.shared.mark'], ['plain', 'obs.shared.plain'], ['hide', 'obs.shared.hide']] },
      ], controlEnv('', {
        read: key => (key === 'p' ? String(chat().p || '').split(',').filter(Boolean) : key === 'nocmd' ? !chat().nocmd : chat()[key]),
        change: values => {
          const [key] = Object.keys(values);
          const v = values[key];
          save({ [key]: key === 'p' ? v.join(',') : key === 'nocmd' ? !v : v });
        },
      }));
      syncs.push(list.sync);
      // What happens to each kind of event: one line each, and a column for each answer.
      const answers = ['show', 'plain', 'hide'];
      const lines = EVENTS.map(k => {
        const buttons = answers.map(v => h('button', { type: 'button', role: 'radio', title: t('obs.' + k) + ': ' + t('obs.ev.' + v), 'aria-label': t('obs.ev.' + v), on: { click: () => save({ [k]: v }) } }, h('i')));
        syncs.push(() => buttons.forEach((b, i) => b.setAttribute('aria-checked', String((chat()[k] || 'show') === answers[i]))));
        return h('div.lk-table-row', { role: 'radiogroup', 'aria-label': t('obs.' + k) }, [h('span', { text: t('obs.' + k) })].concat(buttons));
      });
      const events = h('div.lk-table', [h('div.lk-table-row.head', { 'aria-hidden': 'true' }, [h('span', { text: t('obs.events') })].concat(answers.map(v => h('span', { text: t('obs.ev.' + v) }))))].concat(lines));
      const test = h('button.btn.small', { type: 'button' }, [icon('test', 16), h('span', { text: I18n.t('settings.stream.test') })]);
      test.addEventListener('click', async () => {
        const r = await Api.post('/api/test', {});
        if (r && r.ok !== false) ctx.toast(I18n.t('settings.stream.testSent'), { kind: 'ok' });
        else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
      });
      const clear = h('button.btn.small.danger', { type: 'button' }, [icon('broom', 16), h('span', { text: I18n.t('settings.stream.clear') })]);
      clear.addEventListener('click', async () => {
        const ok = await ctx.confirm({ title: I18n.t('settings.stream.clearTitle'), text: I18n.t('settings.stream.clearText'), ok: I18n.t('settings.stream.clear'), danger: true });
        const r = ok ? await Api.post('/api/clear', {}) : null;
        if (r) ctx.toast(r.ok !== false ? I18n.t('settings.stream.cleared') : r.error, { kind: r.ok !== false ? 'ok' : 'error' });
      });
      // For other streaming software: the same chat under an address.
      const address = location.origin + '/overlay';
      const copy = h('button.btn.small', { type: 'button', on: { click: async () => { if (await Api.copyText(address)) ctx.toast(I18n.t('common.copied'), { kind: 'ok' }); } } }, [icon('copy', 16), h('span', { i18n: 'common.copy' })]);
      rest.append(
        h('div.lk-heading', h('div', [h('h2', { text: t('obs.shown') }), h('p.hint', { text: t('obs.shown.hint') })])),
        list.el, events,
        h('div.lk-heading', h('div', [h('h2', { text: t('part.spot') }), h('p.hint', { text: t('obs.spot.hint') })])),
        spotCard(),
        h('div.lk-buttons', [test, clear]),
        h('div.lk-heading', h('div', [h('h2', { text: t('obs.other') }), h('p.hint', { text: t('obs.other.hint') })])),
        h('div.card.lk-card', h('div.lk-row', [h('span.mono.ellipsis.grow', { text: address }), copy])));
    }

    function sync() {
      const ids = new Set(env.list.map(s => s.id));
      for (const [id, c] of cards) if (!ids.has(id)) { c.el.remove(); cards.delete(id); }
      for (const s of env.list) {
        if (!cards.has(s.id)) { const c = card(s); cards.set(s.id, c); chats.appendChild(c.el); }
        cards.get(s.id).sync();
      }
      drawAdd();
      if (!rest.firstChild) drawRest();
      for (const f of syncs) f();
    }
    return { el, sync, show() { if (spotEl) spotEl.scrollIntoView({ block: 'center' }); } };
  }

  window.LookSources = { create };
})();
