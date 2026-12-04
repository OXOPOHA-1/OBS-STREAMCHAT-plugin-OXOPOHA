// Settings section "Spam" (id "antispam"). Uses FilterKit from settings/filters.js.
//
// filters.antispam = {
//   combo: count|row|hide|off (count: the ×N combo card of the overlay; row: one row with ×N), comboWindow: 5..600 s, comboDock: bool      repeats by *different* people (api-v2.md)
//   enabled, repeats: 1..20, window: 5..3600 s, flood: 0|2..50 per 10 s, exemptMods, dock: dim|hide
// }                                                                    one person's repeats and flood
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (k, p) => I18n.t(k, p);
  const K = () => window.FilterKit;
  let v = null;

  function dur(s) {
    if (s >= 60 && s % 60 === 0) return I18n.n('common.n.minutes', s / 60);
    return I18n.n('common.n.seconds', s);
  }

  // "in 1 minute" / "за 1 минуту": the accusative differs from the option labels in Russian.
  function durFor(s) {
    if (s >= 60 && s % 60 === 0) return I18n.n('filters.spam.forMin', s / 60);
    return I18n.n('filters.spam.forSec', s);
  }

  // A select of round values; an unusual stored value is kept as an extra option.
  function durSelect(id, values, onChange) {
    const sel = h('select.select.fx-dur', { id });
    sel.addEventListener('change', () => onChange(Number(sel.value)));
    sel.fill = cur => {
      const list = values.slice();
      if (cur && !list.includes(cur)) list.push(cur);
      list.sort((a, b) => a - b);
      const key = list.join() + I18n.lang;
      if (sel.dataset.key !== key) {
        sel.dataset.key = key;
        sel.textContent = '';
        for (const x of list) sel.appendChild(h('option', { value: String(x), text: dur(x) }));
      }
      sel.value = String(cur);
    };
    return sel;
  }

  // − [n] + ; typing is committed on Enter or leaving the field.
  function stepper(o) {
    const input = h('input.input.fx-step-in', { id: o.id, type: 'number', inputmode: 'numeric', min: String(o.min), max: String(o.max), step: '1' });
    const minus = h('button.btn.icon.small', { type: 'button', tabIndex: -1, 'aria-label': t('filters.spam.less') }, icon('minus', 16));
    const plus = h('button.btn.icon.small', { type: 'button', tabIndex: -1, 'aria-label': t('filters.spam.more') }, icon('plus', 16));
    const fix = n => { n = Math.round(n); if (!Number.isFinite(n)) return null; n = Math.min(o.max, Math.max(o.min, n)); return o.fix ? o.fix(n) : n; };
    let timer = 0;
    const commit = n => { input.value = String(n); clearTimeout(timer); timer = setTimeout(() => o.onChange(n), 300); };
    const step = d => {
      let n = (Number(input.value) || 0) + d;
      if (n === o.skip) n += d;
      n = fix(n);
      if (n !== null) commit(n);
    };
    minus.addEventListener('click', () => step(-1));
    plus.addEventListener('click', () => step(1));
    input.addEventListener('change', () => {
      const n = input.value === '' ? null : fix(Number(input.value));
      if (n === null) { input.value = String(o.get()); return; }
      input.value = String(n);
      if (n !== o.get()) o.onChange(n);
    });
    const el = h('div.fx-step', [minus, input, plus]);
    return { el, input, set: n => K().setVal(input, n) };
  }

  // The tiny picture of what a choice does.
  function art(kind) {
    const line = (name, color, extra) => h('span.fx-art-line', [h('b', { text: name, style: 'color:' + color }), h('span', { text: ' KEKW' }), extra || null]);
    let rows;
    if (kind === 'off') rows = [line('anna', '#7aa2ff'), line('night_owl', '#4adb8b'), line('kot', '#f5bb45')];
    else if (kind === 'row') rows = [line('anna', '#7aa2ff', h('span.fx-art-combo', { text: '×3' }))];
    else if (kind === 'count') rows = [line('anna', '#7aa2ff'), h('span.fx-art-line.fx-art-burst', [h('span', { text: 'KEKW' }), h('b.fx-art-combo', { text: '×12' })])];
    else rows = [line('anna', '#7aa2ff')];
    return h('span.fx-art.fx-art-chat', { 'aria-hidden': 'true' }, rows);
  }

  function sync() {
    if (!v) return;
    const a = v.st.get();
    const combo = ['count', 'row', 'hide'].includes(a.combo) ? a.combo : 'off';
    v.combo.set(combo);
    v.comboWin.fill(Number(a.comboWindow) || 30);
    v.comboDock.input.checked = !!a.comboDock;
    v.comboRest.classList.toggle('fx-dim', combo === 'off');

    v.on.input.checked = !!a.enabled;
    v.personRest.classList.toggle('fx-dim', !a.enabled);
    v.repeats.set(a.repeats);
    v.window.fill(Number(a.window) || 60);
    v.flood.set(a.flood);
    v.floodHint.textContent = a.flood ? t('filters.spam.floodHint', { n: a.flood }) : t('filters.spam.floodOff');
    v.repeatsHint.textContent = t('filters.spam.repeatsHint', { n: a.repeats, time: durFor(a.window) });
    v.mods.input.checked = !!a.exemptMods;
    v.dock.set(a.dock === 'hide' ? 'hide' : 'dim');
  }

  Settings.register({
    id: 'antispam',
    icon: 'shield',
    areas: ['filters'],
    css: false,
    descKey: 'filters.desc.antispam',
    keywordsKey: 'filters.keywords.antispam',
    mount(el, ctx) {
      K().ensureCss();
      v = { el, ctx };
      v.st = K().store(ctx, 'antispam', () => sync());

      // --- repeats by different people
      v.combo = K().choices({
        label: t('filters.spam.combo'),
        items: ['count', 'row', 'hide', 'off'].map(k => ({ v: k, title: t('filters.spam.combo.' + k), hint: t('filters.spam.combo.' + k + 'Hint'), art: art(k) })),
        value: 'off',
        onChange: k => v.st.set('combo', k),
      });
      v.comboWin = durSelect('fxComboWin', [10, 20, 30, 60, 120, 300, 600], n => v.st.set('comboWindow', n));
      v.comboDock = K().switchRow({ id: 'fxComboDock', title: t('filters.spam.comboDock'), hint: t('filters.spam.comboDockHint'),
        onChange: on => v.st.set('comboDock', on) });
      v.comboRest = h('div', [
        K().row({ title: t('filters.spam.comboWindow'), hint: t('filters.spam.comboWindowHint'), labelFor: 'fxComboWin', control: v.comboWin }),
        v.comboDock.el]);
      const comboCard = h('div.card', [
        h('div.card-head', h('div', [h('h2', { i18n: 'filters.spam.combo' }), h('p.hint', { i18n: 'filters.spam.comboHint' })])),
        v.combo.el, v.comboRest]);

      // --- one person
      v.on = K().switchRow({ id: 'fxSpamOn', title: t('filters.spam.on'), hint: t('filters.spam.onHint'), onChange: on => v.st.set('enabled', on) });
      v.repeats = stepper({ id: 'fxRepeats', min: 1, max: 20, get: () => v.st.get().repeats, onChange: n => v.st.set('repeats', n) });
      v.repeatsHint = h('span.hint');
      v.window = durSelect('fxWindow', [10, 30, 60, 120, 300, 600, 1800, 3600], n => v.st.set('window', n));
      v.flood = stepper({ id: 'fxFlood', min: 0, max: 50, skip: 1, fix: n => (n === 1 ? 2 : n), get: () => v.st.get().flood, onChange: n => v.st.set('flood', n) });
      v.floodHint = h('span.hint');
      v.mods = K().switchRow({ id: 'fxMods', title: t('filters.spam.mods'), onChange: on => v.st.set('exemptMods', on) });
      v.dock = K().seg({ small: true, labelledBy: 'fxSpamDockT', value: 'dim',
        items: [{ v: 'dim', label: t('filters.spam.dock.dim') }, { v: 'hide', label: t('filters.spam.dock.hide') }],
        onChange: x => v.st.set('dock', x) });
      v.personRest = h('div.fx-rest', [
        h('div.row', [h('label.row-label', { for: 'fxRepeats' }, [h('span.title', { i18n: 'filters.spam.repeats' }), v.repeatsHint]), h('div.row-control', v.repeats.el)]),
        K().row({ title: t('filters.spam.window'), labelFor: 'fxWindow', control: v.window }),
        h('div.row', [h('label.row-label', { for: 'fxFlood' }, [h('span.title', { i18n: 'filters.spam.flood' }), v.floodHint]), h('div.row-control', v.flood.el)]),
        v.mods.el,
        h('div.row', [h('div.row-label', [h('span.title#fxSpamDockT', { i18n: 'filters.spam.dock' }), h('span.hint', { i18n: 'filters.spam.dockHint' })]),
          h('div.row-control', v.dock.el)]),
      ]);
      const personCard = h('div.card', [
        h('div.card-head', h('div', [h('h2', { i18n: 'filters.spam.person' })])),
        v.on.el, v.personRest]);

      el.append(comboCard, personCard);
      ctx.on('filters', sync);
      sync();
    },
    unmount() {
      if (v) v.st.flush();
      v = null;
    },
  });
})();
