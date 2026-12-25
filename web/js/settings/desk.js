// Settings page "Chat over the game" (id "desk"): a see-through window with the chat, for those who play and stream on one
// screen. The engine draws it (crates/overlay); here it is opened and closed, and gets its style and text size. It is put
// in its place with the mouse, in the window itself.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (key, params) => I18n.t('settings.desk.' + key, params);
  const SMALLEST = 50, LARGEST = 300; // text size in percent, as in the engine

  // Every style there is, in groups: the user's own first, then the ready ones with their colours.
  function groupsOf(data) {
    const ready = new Map((data.groups || []).map(g => [g.id, { name: g.name, styles: [] }]));
    for (const p of data.presets || []) {
      if (!ready.has(p.group)) ready.set(p.group, { name: p.group, styles: [] });
      ready.get(p.group).styles.push({ ref: p.id, name: p.name },
        ...(p.themes || []).map(x => ({ ref: p.id + '/' + x.id, name: p.name + ' · ' + x.name })));
    }
    const own = { name: t('style.own'), styles: (data.styles || []).map(s => ({ ref: s.id, name: s.name })) };
    return [own, ...ready.values()].filter(g => g.styles.length);
  }

  Settings.register({
    id: 'desk',
    icon: 'screen',
    css: false,
    mount(el, ctx) {
      let now = null; // the window, as the engine describes it
      let styles = {};
      let timer = 0;

      const pill = h('span.pill.small');
      const what = h('p.hint', { 'aria-live': 'polite' });
      const open = h('button.btn', { type: 'button' });
      const arrange = h('button.btn', { type: 'button' });
      const style = h('select.select', { id: 'deskStyle' });
      const range = h('input', { type: 'range', id: 'deskZoom', min: SMALLEST, max: LARGEST, step: 5 });
      const percent = h('output', { for: 'deskZoom' });
      const plain = h('button.btn.small.icon.ghost', { type: 'button', title: t('zoom.reset'), 'aria-label': t('zoom.reset') }, icon('undo', 16));
      const hidden = h('input.switch', { type: 'checkbox', id: 'deskHidden' });
      const hiddenRow = h('div.row.st-sw', [
        h('label.row-label', { for: 'deskHidden' }, [h('span.title', { i18n: 'settings.desk.hidden' }), h('span.hint', { i18n: 'settings.desk.hidden.hint' })]),
        h('div.row-control', hidden)]);
      const parts = [
        h('div.card', [
          h('div.card-head', [h('h2', { i18n: 'settings.desk.window' }), pill]),
          what,
          h('div.actions.start.st-gap', [arrange, open])]),
        h('div.card', [
          h('div.row', [h('label.row-label', { for: 'deskStyle' }, h('span.title', { i18n: 'settings.desk.style' })), h('div.row-control.wide', style)]),
          h('div.row', [h('label.row-label', { for: 'deskZoom' }, h('span.title', { i18n: 'settings.desk.zoom' })), plain,
            h('div.row-control.wide', h('div.range', [range, percent]))]),
          hiddenRow]),
        h('div.notice', [icon('info', 18), h('div.grow', h('span', { i18n: 'settings.desk.full' }))]),
      ];
      const nowhere = h('div.notice', [icon('info', 18), h('div.grow', h('span', { i18n: 'settings.desk.system' }))]);

      const say = (button, name, text) => { button.textContent = ''; button.append(icon(name, 16), h('span', { text })); };
      function drawZoom(value) {
        range.value = value;
        range.style.setProperty('--p', (value - SMALLEST) / (LARGEST - SMALLEST) * 100 + '%');
        percent.textContent = value + ' %';
        plain.style.visibility = value === 100 ? 'hidden' : '';
      }
      function drawStyles() {
        if (!now || document.activeElement === style) return;
        const groups = groupsOf(styles);
        const all = [].concat(...groups.map(g => g.styles));
        const used = all.find(s => s.ref === styles.defaultStyle);
        const option = (ref, name) => h('option', { value: ref, text: name });
        style.textContent = '';
        style.append(option('', t('style.follow', { style: used ? used.name : '…' })));
        if (now.style && !all.some(s => s.ref === now.style)) style.append(option(now.style, t('style.gone')));
        for (const g of groups) style.append(h('optgroup', { label: g.name }, g.styles.map(s => option(s.ref, s.name))));
        style.value = now.style || '';
      }
      function draw() {
        nowhere.hidden = now.available;
        for (const part of parts) part.hidden = !now.available;
        const state = now.edit ? 'edit' : now.running ? 'on' : 'off';
        pill.className = 'pill small' + ({ edit: ' accent', on: ' ok' }[state] || '');
        pill.textContent = t('state.' + state);
        what.textContent = t('what.' + state);
        arrange.hidden = !now.running;
        arrange.classList.toggle('primary', now.edit);
        say(arrange, now.edit ? 'check' : 'drag', now.edit ? I18n.t('common.done') : t('move'));
        open.classList.toggle('primary', !now.running);
        say(open, now.running ? 'close' : 'screen', t(now.running ? 'hide' : 'show'));
        // Not under the finger that moves it.
        if (!timer && !range.matches(':active')) drawZoom(now.zoom || 100);
        hidden.checked = now.hidden !== false;
        hiddenRow.hidden = now.canHide === false;
        drawStyles();
      }
      function take(answer) {
        if (!answer || typeof answer.available !== 'boolean') return;
        now = answer;
        draw();
      }

      async function send(change, button) {
        if (button) button.disabled = true;
        const r = await Api.post('/api/desk', change);
        if (button) button.disabled = false;
        if (!r || r.ok === false) {
          ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
          if (now) draw();
          return false;
        }
        take(r);
        return true;
      }
      const keep = async change => { if (await send(change)) ctx.saved(); };
      open.addEventListener('click', () => send({ show: !now.running }, open));
      arrange.addEventListener('click', () => send({ edit: !now.edit }, arrange));
      style.addEventListener('change', () => keep({ style: style.value }));
      style.addEventListener('blur', drawStyles);
      hidden.addEventListener('change', () => keep({ hidden: hidden.checked }));
      // The window follows while the slider moves.
      const later = () => { timer = setTimeout(() => { timer = 0; send({ zoom: Number(range.value) }); }, 100); };
      range.addEventListener('input', () => { drawZoom(Number(range.value)); if (!timer) later(); });
      range.addEventListener('change', () => { clearTimeout(timer); timer = 0; keep({ zoom: Number(range.value) }); });
      plain.addEventListener('click', () => keep({ zoom: 100 }));

      function load() {
        Api.get('/api/desk').then(take);
        Api.get('/api/styles').then(r => { if (r && r.ok !== false) { styles = r; drawStyles(); } });
      }
      ctx.on('desk', take);
      ctx.on('styles', (value, raw) => { styles = Object.assign({}, styles, raw || value); drawStyles(); });
      ctx.on('online', load);
      nowhere.hidden = true;
      for (const part of parts) part.hidden = true;
      el.append(nowhere, ...parts);
      load();
    },
  });
})();
