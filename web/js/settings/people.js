// Settings page "Hidden people" (id "people"): whose messages never get on stream, bots first of all. The streamer's own
// chat goes on showing them. Stored as one line of names with commas (prefs.hiddenUsers); names may hold spaces.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const MAX = 20000; // characters; the engine keeps no more (HIDDEN_MAX in crates/server/src/config.rs)
  const names = text => String(text || '').split(/[,\r\n]+/).map(x => x.trim().replace(/^@+/, '')).filter(Boolean);

  Settings.register({
    id: 'people',
    icon: 'eye-off',
    css: false,
    mount(el, ctx) {
      const saved = () => names(ctx.prefs && ctx.prefs.hiddenUsers);
      const chips = h('ul.st-chips', { 'aria-label': I18n.t('settings.nav.people') });
      const input = h('input.input', { type: 'text', autocomplete: 'off', spellcheck: 'false', placeholder: I18n.t('settings.people.placeholder'), 'aria-label': I18n.t('settings.people.placeholder') });
      const add = h('button.btn', { type: 'button', i18n: 'common.add' });
      const wrong = h('p.hint.danger', { hidden: true, role: 'alert' });
      let drawn = null;

      function draw() {
        const list = saved();
        if (drawn === list.join()) return;
        drawn = list.join();
        chips.textContent = '';
        for (const name of list) {
          const off = h('button.st-chip-x', { type: 'button', 'aria-label': I18n.t('settings.people.remove', { name }), title: I18n.t('common.remove') }, icon('close', 14));
          off.addEventListener('click', () => save(saved().filter(x => x !== name)));
          chips.appendChild(h('li.st-chip', [h('span', { text: name }), off]));
        }
        chips.hidden = !list.length;
      }
      async function save(list) {
        const text = list.join(',');
        wrong.hidden = text.length <= MAX;
        wrong.textContent = I18n.t('settings.people.tooMany');
        if (text.length > MAX) return false;
        const r = await ctx.setPrefs({ hiddenUsers: text });
        draw();
        return !!(r && r.ok !== false);
      }
      async function addTyped() {
        const list = saved();
        const have = new Set(list.map(x => x.toLowerCase()));
        const fresh = names(input.value).filter(x => !have.has(x.toLowerCase()) && have.add(x.toLowerCase()));
        input.focus();
        if (!fresh.length || await save(list.concat(fresh))) input.value = '';
      }
      add.addEventListener('click', addTyped);
      input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); addTyped(); } });

      el.appendChild(h('div.card', [h('div.st-inline-form', [input, add]), wrong, chips]));
      ctx.on('prefs', draw);
      draw();
    },
  });
})();
