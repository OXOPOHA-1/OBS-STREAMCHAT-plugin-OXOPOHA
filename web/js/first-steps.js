// The first steps of somebody who has just installed the program: channels, a look, the chat in the scene, and what is good
// to have. Everything is saved the moment it is chosen, so leaving at any point loses nothing.
//
// FirstSteps.create({ ctx, host, finish(wrong) }) → { stop() }
//   ctx      that of a settings page
//   host     the element that covers the page
//   finish   the person is through or has skipped the rest; `wrong`: a channel cannot be read
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (key, params) => I18n.t('settings.firstRun.' + key, params);
  const STEPS = ['channels', 'look', 'scene', 'ready'];
  // The looks offered here: different from each other, good over any game. More of them on the page "Chat on stream".
  const LOOKS = ['plates', 'frost', 'capsules', 'bare', 'labels', 'mochi'];
  const LOOKS_SHOWN = 6;

  // Channels with an error the person can do something about. While YouTube itself cannot be reached, its channels fail
  // through no fault of the name.
  function wrongChannels(ctx) {
    const all = ctx.statuses;
    const noRoute = all.some(s => (s.key === 'app:route' || s.key === 'app:proxy') && s.state !== 'ok');
    return all.filter(s => s.state === 'error' && s.platform !== 'app' && !(noRoute && s.platform === 'youtube'));
  }

  function create({ ctx, host, finish }) {
    let step = 0;
    let busy = false;
    let part = null; // the open step: { el, next?() → Promise<bool>, sync?(), stop?() }
    let size = 'standard';
    let added = false;
    const fail = r => ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });

    // ---------- 1: channels ----------
    function channels() {
      const lists = window.ChannelLists.create(ctx, true);
      const file = h('input', { type: 'file', accept: '.zip,application/zip,application/x-zip-compressed', hidden: true });
      file.addEventListener('change', () => { const f = file.files && file.files[0]; file.value = ''; restore(f); });
      return {
        el: h('div.st-fr-body', [lists.el, h('div', [h('button.link', { type: 'button', text: t('restore'), on: { click: () => file.click() } }), file])]),
        focus: lists.empty ? lists.first() : null,
        next: () => lists.flush(),
        stop: () => lists.stop(),
      };
    }
    // A copy of the settings from another computer: the channels come from it. The chat still has to be added to a scene, so
    // the steps go on.
    async function restore(file) {
      if (!file || busy) return;
      if (!/\.zip$/i.test(file.name || '')) { ctx.toast(I18n.t('settings.advanced.notZip'), { kind: 'error' }); return; }
      busy = true;
      ctx.toast(I18n.t('settings.advanced.importing'), { kind: 'info', duration: 60000 });
      const r = await Api.postRaw('/api/backup/import', file, 'application/zip');
      busy = false;
      if (!r || r.ok === false) { fail(r); return; }
      await ctx.refresh();
      ctx.toast(r.warn || I18n.t('settings.advanced.imported'), { kind: r.warn ? 'info' : 'ok', duration: r.warn ? 20000 : undefined });
      if (!part) return;
      step = 1;
      draw();
    }

    // ---------- 2: a look ----------
    function look() {
      const grid = h('div.st-fr-looks', { role: 'radiogroup', 'aria-labelledby': 'frTitle' });
      const wait = [1, 2, 3, 4].map(() => h('span.skeleton.st-fr-look-wait'));
      grid.append(...wait);
      let used = '';
      const sync = () => { for (const b of grid.querySelectorAll('.st-fr-look')) b.setAttribute('aria-checked', String(b.dataset.id === used)); };
      Api.get('/api/styles').then(r => {
        if (!r || !Array.isArray(r.presets) || !grid.isConnected) return;
        const all = r.presets;
        const list = LOOKS.map(id => all.find(p => p.id === id)).filter(Boolean);
        for (const p of all) if (list.length < LOOKS_SHOWN && !list.includes(p)) list.push(p);
        used = String(r.defaultStyle || '').split('/')[0];
        grid.textContent = '';
        for (const p of list) {
          const pic = h('img', { alt: '', decoding: 'async', draggable: 'false', src: window.LookGallery.picture(p.id) });
          grid.appendChild(h('button.st-fr-look', { type: 'button', role: 'radio', dataset: { id: p.id }, on: { click: async () => {
            const before = used;
            used = p.id;
            sync();
            const a = await Api.post('/api/styles', { use: p.id, origin: ctx.pid });
            if (!a || a.ok === false) { used = before; sync(); fail(a); }
          } } }, [pic, h('span.ellipsis', { text: p.name }), icon('check', 14)]));
        }
        sync();
      });
      return { el: h('div.st-fr-body', [grid, h('p.hint', { text: t('look.more') })]) };
    }

    // ---------- 3: the chat in the scene ----------
    function scene() {
      const el = h('div.st-fr-body');
      const redraw = () => {
        const app = ctx.app || {};
        const n = Number(app.sources) || 0;
        const can = !!(app.host && app.host.can_add_source);
        const sign = [n, can, added].join();
        if (el.dataset.sign === sign) return;
        el.dataset.sign = sign;
        el.textContent = '';
        if (n) el.appendChild(h('div.notice.ok', [icon('check', 18), h('div.grow', h('span.title', { text: I18n.t(added ? 'settings.stream.added' : 'settings.firstRun.scene.there') }))]));
        if (can && n <= 1) el.appendChild(sizes(n));
        if (!can) el.appendChild(h('div.notice', [icon('info', 18), h('div.grow', h('span', { i18n: 'settings.stream.manualAdd' }))]));
        else if (!n) el.appendChild(addButton());
        el.appendChild(h('p.st-fr-tip', [icon('drag', 18), h('span', { text: t('scene.drag') })]));
        if (n) {
          const test = h('button.btn', { type: 'button' }, [icon('play', 16), h('span', { text: t('scene.test') })]);
          test.addEventListener('click', async () => { const r = await Api.post('/api/test', {}); if (!r || r.ok === false) fail(r); });
          el.appendChild(h('div.actions.start', test));
        }
        label();
      };
      return { el, sync: redraw, start: redraw };
    }
    function addButton() {
      const add = h('button.btn.primary.block.st-fr-add', { type: 'button' }, [icon('plus', 18), h('span', { i18n: 'settings.stream.add' })]);
      add.addEventListener('click', async () => {
        add.disabled = true;
        const s = Settings.CHAT_SIZES.find(x => x.v === size);
        const r = await Api.post('/api/host/add-source', { width: s.w, height: s.h });
        add.disabled = false;
        if (!r || r.ok === false) return fail(r);
        added = true;
        if (part && part.sync) part.sync();
      });
      return add;
    }
    // Before the chat is added these choose its size; with one chat in OBS they change it, so the person sees the difference
    // in the scene at once.
    function sizes(n) {
      const box = h('div.st-layouts.st-fr-sizes', { role: 'radiogroup', 'aria-labelledby': 'frSizeT' });
      for (const it of Settings.CHAT_SIZES) {
        const input = h('input', { type: 'radio', name: 'frSize', value: it.v, checked: (!n || added) && it.v === size });
        input.addEventListener('change', () => { size = it.v; if (n) resize(it); });
        const scale = 34 / Math.max(it.w, it.h);
        const shape = h('span.st-size-shape', { 'aria-hidden': 'true' });
        shape.style.width = Math.round(it.w * scale) + 'px';
        shape.style.height = Math.round(it.h * scale) + 'px';
        box.appendChild(h('label.st-layout', [input, h('span.st-layout-tile', [
          h('span.st-size-frame', shape), h('span.st-layout-name', { i18n: it.key }), h('span.st-size-px', { text: it.w + '×' + it.h })])]));
      }
      return h('div.st-fr-size', [h('p.st-layout-title#frSizeT', { i18n: 'settings.stream.size.title' }), box]);
    }
    async function resize(it) {
      const list = await Api.get('/api/chat-sources');
      const all = list && Array.isArray(list.sources) ? list.sources : [];
      if (all.length !== 1) return;
      const r = await Api.post('/api/chat-sources', { id: all[0].id, width: it.w, height: it.h });
      if (!r || r.ok === false) fail(r);
    }

    // ---------- 4: what is good to have ----------
    function ready() {
      const twitch = ((ctx.config && ctx.config.twitch) || []).length > 0;
      const sign = twitch ? window.TwitchSignIn.create(ctx) : null;
      const inputs = {};
      const line = (id, key, save) => {
        const input = h('input.switch', { type: 'checkbox', id: 'fr-' + id });
        input.addEventListener('change', async () => { const r = await ctx.setFilters(save(input.checked)); if (!r || r.ok === false) sync(); });
        inputs[id] = input;
        return h('div.row.st-sw', [h('label.row-label', { for: 'fr-' + id }, [h('span.title', { text: t(key) }), h('span.hint', { text: t(key + 'Hint') })]), h('div.row-control', input)]);
      };
      const sync = () => {
        const f = ctx.filters || {};
        inputs.censor.checked = !!(f.censor && f.censor.enabled);
        inputs.combo.checked = !!(f.antispam && f.antispam.combo && f.antispam.combo !== 'off');
      };
      const wrong = h('div.notice.warn', { hidden: true });
      const syncWrong = () => {
        const list = wrongChannels(ctx);
        wrong.hidden = !list.length;
        wrong.textContent = '';
        if (list.length) wrong.append(icon('alert', 18), h('div.grow', [h('span.title', { text: (list[0].channel || Icons.platformName(list[0].platform)) + ': ' + list[0].text }),
          h('button.link', { type: 'button', text: t('fix'), on: { click: () => { step = 0; draw(); } } })]));
      };
      const el = h('div.st-fr-body', [
        wrong,
        sign ? h('div.card.st-fr-sign', [h('div.st-chan-head', [Icons.platform('twitch', { size: 20, label: false }), h('h2', { text: t('sign') })]), sign.el]) : null,
        h('div.card.tight.st-fr-toggles', [
          line('censor', 'censor', on => ({ censor: { enabled: on } })),
          line('combo', 'combo', on => ({ antispam: { combo: on ? 'count' : 'off' } })),
        ]),
        h('ul.st-fr-tour', [
          h('li', [icon('more', 18), h('span', { text: t('tour.menu') })]),
          h('li', [icon('gear', 18), h('span', { text: t('tour.gear') })]),
        ]),
      ]);
      const all = () => { sync(); syncWrong(); };
      return { el, start: all, sync: all, stop: () => { if (sign) sign.stop(); } };
    }

    // ---------- the frame ----------
    const PARTS = { channels, look, scene, ready };
    const next = h('button.btn.primary', { type: 'button', on: { click: go } });
    // On the step with the scene the chat is to be added first; going on without it stays possible.
    function label() {
      const last = step === STEPS.length - 1;
      const first = STEPS[step] === 'scene' && !!host.querySelector('.st-fr-add');
      next.classList.toggle('primary', !first);
      next.textContent = '';
      next.append(h('span', { text: last ? t('toChat') : I18n.t('common.next') }), last ? '' : icon('chevron-right', 16));
    }
    async function go() {
      if (busy) return;
      busy = true;
      next.classList.add('busy');
      const ok = part && part.next ? await part.next() : true;
      next.classList.remove('busy');
      busy = false;
      if (!ok || !part) return;
      if (step === STEPS.length - 1) return end();
      step++;
      draw();
    }
    async function skip() {
      if (busy) return;
      if (part && part.next && !(await part.next())) return; // what is typed already counts
      end();
    }
    async function end() {
      if (busy) return;
      busy = true;
      const r = await Api.post('/api/app', { firstRunDone: true });
      busy = false;
      if (r && r.ok === false) { fail(r); return; }
      finish(wrongChannels(ctx).length > 0);
    }
    function draw() {
      if (part && part.stop) part.stop();
      const name = STEPS[step];
      part = PARTS[name]();
      const title = h('h1#frTitle', { tabIndex: -1, text: t(name + '.title') });
      host.textContent = '';
      host.appendChild(h('div.st-fr-card', { role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'frTitle' }, [
        h('div.st-fr-top', [
          h('div.st-fr-progress', { role: 'img', 'aria-label': t('step', { n: step + 1, total: STEPS.length }) }, STEPS.map((x, i) => h('i', { class: i <= step ? 'on' : '' }))),
          h('button.btn.ghost.small', { type: 'button', text: t('skip'), on: { click: skip } })]),
        h('div.st-fr-head', [title, h('p.st-fr-lead', { text: t(name + '.text') })]),
        part.el,
        h('div.st-fr-foot', [
          step ? h('button.btn.ghost', { type: 'button', i18n: 'common.back', on: { click: () => { if (!busy) { step--; draw(); } } } }) : null,
          h('span.grow'), next]),
      ]));
      host.scrollTop = 0;
      label();
      if (part.start) part.start();
      const focus = part.focus || title;
      setTimeout(() => { if (focus.isConnected) focus.focus({ preventScroll: true }); }, 0);
    }
    const sync = () => { if (part && part.sync) part.sync(); };
    for (const name of ['app', 'filters', 'status', 'sources']) ctx.on(name, sync);
    ctx.on('lang', draw);
    draw();
    return { stop() { if (part && part.stop) part.stop(); part = null; host.textContent = ''; } };
  }

  window.FirstSteps = { create };
})();
