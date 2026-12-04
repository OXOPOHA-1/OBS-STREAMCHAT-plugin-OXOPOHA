// Settings section "Mod commands" (id "commands"): moderators add and remove replacements from
// chat. Uses FilterKit from settings/filters.js.
//
// filters.commands = { enabled, add: "!замена", remove: "!убрать", who: mods|owner }
// The journal comes from the `modlog` event ({at, platform, user, ok, text}); entries from before
// this page opened come from ctx.modlog when the shell provides it.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (k, p) => I18n.t(k, p);
  const K = () => window.FilterKit;
  const EX_LINK = 'https://7tv.app/emotes/01GBFAYKGR000FWWN7MDZZ8XQN';
  const LOG_MAX = 50;
  const journal = []; // kept for the life of the page
  let v = null;

  async function copyText(text) {
    try { await navigator.clipboard.writeText(text); return true; } catch (e) { /* OBS may refuse */ }
    const ta = h('textarea', { style: 'position:fixed;opacity:0;top:0;left:0' });
    ta.value = text;
    document.body.appendChild(ta);
    ta.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
    ta.remove();
    return ok;
  }

  function problem(val, field) {
    if (!val) return t('filters.cmd.err.empty');
    if (val[0] !== '!') return t('filters.cmd.err.bang');
    if (/\s/.test(val)) return t('filters.cmd.err.space');
    const n = Array.from(val).length;
    if (n < 2 || n > 30) return t('filters.cmd.err.length');
    const other = v.st.get()[field === 'add' ? 'remove' : 'add'];
    if (K().low(val) === K().low(other)) return t('filters.cmd.err.same');
    return '';
  }

  function nameInput(field) {
    const input = h('input.input.mono', { id: 'fxCmd-' + field, type: 'text', maxlength: '30', spellcheck: 'false', autocomplete: 'off', 'aria-describedby': 'fxCmdErr' });
    const check = final => {
      let val = input.value.trim();
      // Forgot the "!": add it.
      if (final && val && val[0] !== '!' && !/\s/.test(val)) { val = '!' + val; input.value = val; }
      const err = problem(val, field);
      if (err && final) {
        input.value = K().cmdShown(field, v.st.get()[field]);
        input.removeAttribute('aria-invalid');
        v.err.textContent = '';
        Api.toast(t('filters.cmd.notSaved', { why: err }), { kind: 'error' });
        return;
      }
      if (err) input.setAttribute('aria-invalid', 'true'); else input.removeAttribute('aria-invalid');
      v.err.textContent = err;
      // The standard name shown in the page's language is the same setting as the stored one.
      if (!err && val !== v.st.get()[field] && val !== K().cmdShown(field, v.st.get()[field])) v.st.set(field, val, 500);
    };
    input.addEventListener('input', () => check(false));
    input.addEventListener('change', () => check(true));
    return input;
  }

  function renderExamples(stored) {
    const c = { add: K().cmdShown('add', stored.add), remove: K().cmdShown('remove', stored.remove), who: stored.who };
    const word = t('filters.cmd.sampleWord');
    const ex = [
      [c.add + ' ' + word + ' ' + EX_LINK, t('filters.cmd.ex.add', { word })],
      [c.add + ' ' + t('filters.cmd.exactWord') + ' ' + word + ' ' + EX_LINK, t('filters.cmd.ex.exact')],
      [c.add + ' ' + t('filters.cmd.sampleWord2') + ' KEKW', t('filters.cmd.ex.byName')],
      [c.remove + ' ' + word, t('filters.cmd.ex.remove')],
    ];
    v.exTitle.textContent = t(c.who === 'owner' ? 'filters.cmd.howOwner' : 'filters.cmd.howMods');
    v.examples.textContent = '';
    for (const [code, text] of ex) {
      const b = h('button.btn.icon.ghost.small', { type: 'button', title: t('common.copy'), 'aria-label': t('filters.cmd.copy', { code }) }, icon('copy', 16));
      b.addEventListener('click', async () => {
        const ok = await copyText(code);
        Api.toast(ok ? t('filters.cmd.copied') : t('filters.cmd.copyFailed'), { kind: ok ? 'ok' : 'error' });
      });
      v.examples.appendChild(h('li.fx-ex', [h('div.fx-ex-line', [h('code.fx-code', { text: code }), b]), h('span.hint', { text })]));
    }
  }

  function renderLog() {
    if (!v) return;
    const ol = v.log;
    ol.textContent = '';
    for (const e of journal.slice().reverse()) {
      const at = e.at || Date.now();
      ol.appendChild(h('li.fx-log' + (e.ok ? '.ok' : '.fail'), [
        h('time', { text: I18n.time(at), datetime: new Date(at).toISOString() }),
        Icons.platform(e.platform, { size: 14 }),
        h('span.fx-log-text', { text: String(e.text || '') }),
        e.ok ? null : h('span.pill.small.danger', { i18n: 'filters.cmd.failed' })]));
    }
    ol.hidden = !journal.length;
    v.logEmpty.hidden = journal.length > 0;
  }

  let lastEx = '';
  function sync() {
    if (!v) return;
    const c = v.st.get();
    v.on.input.checked = !!c.enabled;
    v.rest.classList.toggle('fx-dim', !c.enabled);
    if (!v.add.getAttribute('aria-invalid')) K().setVal(v.add, K().cmdShown('add', c.add));
    if (!v.remove.getAttribute('aria-invalid')) K().setVal(v.remove, K().cmdShown('remove', c.remove));
    // Which names work besides the ones shown: only for a command that still has a standard name.
    const also = ['add', 'remove'].filter(f => K().cmdStandard(f, c[f])).map(f => K().CMD_NAMES[f].map(n => n.replace('!', '!⁠')).join(', '));
    v.langs.hidden = !also.length;
    v.langs.textContent = also.length ? t('filters.cmd.langs', { names: also.join(' · ') }) : '';
    v.who.set(c.who === 'owner' ? 'owner' : 'mods');
    const key = JSON.stringify([c.add, c.remove, c.who, I18n.lang]);
    if (key !== lastEx) { lastEx = key; renderExamples(c); }
  }

  Settings.register({
    id: 'commands',
    icon: 'hash',
    areas: ['filters'],
    css: false,
    descKey: 'filters.desc.commands',
    keywordsKey: 'filters.keywords.commands',
    mount(el, ctx) {
      K().ensureCss();
      lastEx = '';
      v = { el, ctx };
      v.st = K().store(ctx, 'commands', () => sync());
      if (Array.isArray(ctx.modlog) && !journal.length) journal.push(...ctx.modlog.slice(-LOG_MAX));

      v.on = K().switchRow({ id: 'fxCmdOn', title: t('filters.cmd.on'), hint: t('filters.cmd.onHint'), onChange: on => v.st.set('enabled', on) });
      v.add = nameInput('add');
      v.remove = nameInput('remove');
      v.err = h('p.hint.danger.fx-err#fxCmdErr', { role: 'alert' });
      v.who = K().seg({ small: true, labelledBy: 'fxWhoT', value: 'mods',
        items: [{ v: 'mods', label: t('filters.cmd.who.mods') }, { v: 'owner', label: t('filters.cmd.who.owner') }],
        onChange: x => v.st.set('who', x) });
      v.langs = h('p.hint.fx-cmd-langs');
      v.exTitle = h('h3.fx-sub');
      v.examples = h('ul.fx-examples');
      v.rest = h('div', [
        h('div.fx-names', [
          h('div.field', [h('label', { for: 'fxCmd-add', i18n: 'filters.cmd.add' }), v.add]),
          h('div.field', [h('label', { for: 'fxCmd-remove', i18n: 'filters.cmd.remove' }), v.remove])]),
        v.err,
        v.langs,
        h('div.row', [h('div.row-label', [h('span.title#fxWhoT', { i18n: 'filters.cmd.who' })]), h('div.row-control', v.who.el)]),
      ]);
      const main = h('div.card', [v.on.el, v.rest]);
      const how = h('div.card', [v.exTitle, v.examples]);

      v.log = h('ol.fx-logs', { 'aria-labelledby': 'fxLogT' });
      v.logEmpty = h('p.hint.fx-empty-line', { i18n: 'filters.cmd.logEmpty' });
      const log = h('div.card', [h('div.card-head', h('div', [h('h2#fxLogT', { i18n: 'filters.cmd.log' })])), v.log, v.logEmpty]);

      el.append(main, how, log);
      ctx.on('filters', sync);
      ctx.on('modlog', e => {
        if (!e || typeof e !== 'object') return;
        journal.push(e);
        while (journal.length > LOG_MAX) journal.shift();
        renderLog();
      });
      sync();
      renderLog();
    },
    unmount() {
      if (v) v.st.flush();
      v = null;
    },
  });
})();
