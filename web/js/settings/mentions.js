// Settings section "Mentions" (id "mentions"): messages addressed to the streamer stand out in the
// dock and gather in its mentions panel. Uses FilterKit from settings/filters.js.
//
// filters.highlight = { enabled, words: string[] (≤100), users: string[] (≤100), overlay: bool, color: "#rrggbb" }
// The streamer's own names come from the engine (`me`), read-only here.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (k, p) => I18n.t(k, p);
  const K = () => window.FilterKit;
  const LIST_MAX = 100;
  const SWATCHES = [['#FFB020', 'orange'], ['#FF6B6B', 'red'], ['#4ADB8B', 'green'], ['#5B8CFF', 'blue'], ['#C084FC', 'purple'], ['#F472B6', 'pink']];
  let v = null;

  const hex = c => (/^#[0-9a-f]{6}$/i.test(c) ? c : /^#[0-9a-f]{3}$/i.test(c) ? '#' + Array.from(c.slice(1)).map(x => x + x).join('') : '#FFB020');
  function rgba(c, a) {
    const x = hex(c);
    return 'rgba(' + parseInt(x.slice(1, 3), 16) + ',' + parseInt(x.slice(3, 5), 16) + ',' + parseInt(x.slice(5, 7), 16) + ',' + a + ')';
  }

  function listEditor(field, o) {
    return K().chipEditor({
      label: o.label,
      placeholder: o.placeholder,
      maxLen: 60,
      clean: s => {
        let x = K().cleanText(s, 60);
        x = x.replace(/^@+/, '').trim();
        return /[\p{L}\p{N}]/u.test(x) ? x : '';
      },
      onAdd: x => {
        const list = v.st.get()[field] || [];
        if (list.some(y => K().low(y) === K().low(x))) return t('filters.hl.dup', { word: x });
        if (list.length >= LIST_MAX) return t('filters.hl.max', { n: LIST_MAX });
        v.st.set(field, list.concat([x]));
        return '';
      },
      onRemove: x => v.st.set(field, (v.st.get()[field] || []).filter(y => y !== x)),
      removeLabel: x => t('filters.hl.removeOne', { word: x }),
    });
  }

  function renderMe() {
    const names = K().meNames(v.ctx);
    const key = JSON.stringify([names, I18n.lang]);
    if (v.meKey === key) return;
    v.meKey = key;
    v.me.textContent = '';
    for (const n of names) v.me.appendChild(h('li.fx-chip.locked', [icon('user', 14), h('span', { text: n })]));
    v.me.hidden = !names.length;
    v.meHint.textContent = '';
    if (names.length) v.meHint.textContent = t('filters.hl.meHint');
    else {
      v.meHint.append(h('span.warn', { i18n: 'filters.hl.meNone' }), ' ');
      const go = h('button.link', { type: 'button', i18n: 'filters.hl.meGo' });
      go.addEventListener('click', () => v.ctx.go('channels'));
      v.meHint.appendChild(go);
    }
  }

  function sync() {
    if (!v) return;
    const hl = v.st.get();
    v.on.input.checked = hl.enabled !== false;
    v.rest.hidden = hl.enabled === false;
    v.words.render(hl.words || []);
    v.users.render(hl.users || []);
    v.overlay.input.checked = !!hl.overlay;
    const c = hex(hl.color);
    if (document.activeElement !== v.color) v.color.value = c.toLowerCase();
    for (const b of v.swatches.children) b.setAttribute('aria-pressed', String(b.dataset.c.toLowerCase() === c.toLowerCase()));
    v.sample.style.setProperty('--fx-hl', c);
    v.sample.style.setProperty('--fx-hl-bg', rgba(c, 0.16));
    renderMe();
  }

  Settings.register({
    id: 'mentions',
    icon: 'at',
    areas: ['filters'],
    css: false,
    descKey: 'filters.desc.mentions',
    keywordsKey: 'filters.keywords.mentions',
    mount(el, ctx) {
      K().ensureCss();
      v = { el, ctx };
      v.st = K().store(ctx, 'highlight', () => sync());

      v.on = K().switchRow({ id: 'fxHlOn', title: t('filters.hl.on'), hint: t('filters.hl.onHint'), onChange: on => v.st.set('enabled', on) });

      // A sample row as the dock draws a mention.
      const who = h('b', { text: 'night_owl' });
      const paintWho = () => { who.style.color = Theme.name('#4adb8b'); };
      paintWho();
      v.dropTheme = Theme.onchange(paintWho);
      v.sample = h('div.fx-hl-sample', { 'aria-hidden': 'true' }, [
        h('span.fx-hl-time', { text: I18n.time(Date.now()) }),
        who,
        h('span', { text: ' ' + t('filters.hl.sampleText', { name: (K().meNames(ctx)[0] || 'Streamer') }) })]);

      v.me = h('ul.fx-chips', { 'aria-labelledby': 'fxMeT' });
      v.meHint = h('p.hint');
      const meBlock = h('div.fx-block', [h('div.fx-label#fxMeT', { i18n: 'filters.hl.me' }), v.me, v.meHint]);

      v.words = listEditor('words', { label: t('filters.hl.words'), placeholder: t('filters.hl.wordsPh') });
      v.users = listEditor('users', { label: t('filters.hl.users'), placeholder: t('filters.hl.usersPh') });
      v.words.input.id = 'fxHlWords';
      v.users.input.id = 'fxHlUsers';
      const wordsBlock = h('div.fx-block', [h('label.fx-label', { for: 'fxHlWords', i18n: 'filters.hl.words' }),
        h('p.hint.fx-lead', { i18n: 'filters.hl.wordsHint' }), v.words.el]);
      const usersBlock = h('div.fx-block', [h('label.fx-label', { for: 'fxHlUsers', i18n: 'filters.hl.users' }),
        h('p.hint.fx-lead', { i18n: 'filters.hl.usersHint' }), v.users.el]);

      v.overlay = K().switchRow({ id: 'fxHlOverlay', title: t('filters.hl.overlay'), hint: t('filters.hl.overlayHint'), onChange: on => v.st.set('overlay', on) });

      v.color = h('input.color', { type: 'color', id: 'fxHlColor' });
      v.color.addEventListener('input', () => v.st.set('color', v.color.value.toUpperCase(), 250));
      v.swatches = h('div.fx-swatches', { role: 'group', 'aria-label': t('filters.hl.swatches') });
      for (const [c, name] of SWATCHES) {
        const label = t('filters.hl.color.' + name);
        const b = h('button.fx-swatch', { type: 'button', style: 'background:' + c, dataset: { c }, 'aria-label': label, title: label });
        b.addEventListener('click', () => v.st.set('color', c));
        v.swatches.appendChild(b);
      }
      const colorRow = K().row({ title: t('filters.hl.color'), labelFor: 'fxHlColor', control: [v.swatches, v.color] });

      v.rest = h('div', [v.sample, meBlock, wordsBlock, usersBlock, colorRow, v.overlay.el]);
      el.append(h('div.card', [v.on.el, v.rest]));

      ctx.on('filters', sync);
      ctx.on('me', list => { K().setMe(list); renderMe(); });
      ctx.on('config', renderMe);
      sync();
    },
    unmount() {
      if (v) { v.st.flush(); v.dropTheme(); }
      v = null;
    },
  });
})();
