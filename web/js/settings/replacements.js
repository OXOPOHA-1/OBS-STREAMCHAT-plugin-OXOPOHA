// Settings section "Replacements" (id "replacements"): words, phrases and symbols in chat that
// become a picture. Uses FilterKit from settings/filters.js.
//
// filters.rules[] = { id, kind: word|phrase|text|command, pattern, anyCase, forms, image, enabled, by, at }
// Edits go out as ruleOps ({op:'upsert', rule} | {op:'remove', id}) applied by the engine to its
// *current* list, so a rule a moderator adds from chat at the same moment is never lost. Locally,
// unacknowledged edits are re-applied on top of every list the engine sends.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (k, p) => I18n.t(k, p);
  const K = () => window.FilterKit;
  const RULES_MAX = 300;
  const PANEL_BY = 'панель'; // what the engine stores for rules added in a settings page
  let v = null;

  // Idempotent edits of one rule.
  const addRule = rule => ({ id: rule.id, fn: rules => (rules.some(r => r.id === rule.id) ? rules.map(r => (r.id === rule.id ? rule : r)) : rules.concat([rule])) });
  const patchRule = (id, fields) => ({ id, fn: rules => rules.map(r => (r.id === id ? Object.assign({}, r, fields) : r)) });
  const delRule = id => ({ id, fn: rules => rules.filter(r => r.id !== id) });

  function rulesStore(ctx, onChange) {
    let ops = [];
    let seq = 0, busy = false, timer = 0;
    const server = () => (ctx.filters && Array.isArray(ctx.filters.rules) ? ctx.filters.rules : []);
    function list() {
      let r = server().slice();
      for (const o of ops) r = o.fn(r);
      return r;
    }
    function apply(o) {
      ops.push({ id: o.id, fn: o.fn, sent: 0 });
      onChange();
      clearTimeout(timer);
      timer = setTimeout(flush, 0);
    }
    async function flush() {
      clearTimeout(timer);
      timer = 0;
      if (busy) { timer = setTimeout(flush, 150); return; }
      const unsent = ops.filter(o => !o.sent);
      if (!unsent.length) return;
      const n = ++seq;
      const now = list();
      const ids = [];
      for (const o of unsent) { o.sent = n; if (!ids.includes(o.id)) ids.push(o.id); }
      const ruleOps = ids.map(id => {
        const rule = now.find(r => r.id === id);
        return rule ? { op: 'upsert', rule } : { op: 'remove', id };
      });
      busy = true;
      const r = await ctx.setFilters({}, ruleOps);
      busy = false;
      ops = ops.filter(o => o.sent !== n);
      if (!(r && r.ok !== false)) onChange();
      if (ops.some(o => !o.sent)) flush();
    }
    return { list, apply, flush, busy: () => busy || ops.length > 0 };
  }

  const detectKind = p => {
    const SF = window.StreamFilters;
    if (SF) return SF.detectKind(p);
    const s = String(p || '').trim();
    if (s[0] === '!') return 'command';
    if (/\s/.test(s)) return 'phrase';
    if (!/\p{L}/u.test(s) && !/^\p{N}+$/u.test(s)) return 'text';
    return 'word';
  };
  const formsStem = p => (window.StreamFilters && window.StreamFilters.formsStem ? window.StreamFilters.formsStem(p) : p);
  const hasCase = p => p.toLowerCase() !== p.toUpperCase();

  // "КОТхихи" -> "КОТхихи, котхихи, коТхИхИ": what "any case" also catches.
  function variations(p) {
    const lo = p.toLowerCase();
    const mixed = Array.from(p).map((ch, i) => (i >= 2 && i % 2 === 0 ? ch.toUpperCase() : ch.toLowerCase())).join('');
    const out = [];
    for (const x of [p, lo, mixed, p.toUpperCase()]) if (!out.includes(x)) out.push(x);
    return out.slice(0, 3).join(', ');
  }

  // Same rule added again (as the engine's findSameRule): it is updated, not duplicated.
  const pkey = (s, any) => { const x = String(s == null ? '' : s).replace(/[︎️]/g, '').replace(/ё/g, 'е').replace(/Ё/g, 'Е'); return any ? x.toLowerCase() : x; };
  function findSame(rules, pattern, anyCase) {
    const exact = pkey(pattern, false), loose = pkey(pattern, true);
    return rules.find(r => !!r.anyCase === anyCase && pkey(r.pattern, false) === exact)
      || (anyCase && rules.find(r => r.anyCase && pkey(r.pattern, true) === loose))
      || rules.find(r => pkey(r.pattern, false) === exact)
      || (anyCase && rules.find(r => pkey(r.pattern, true) === loose)) || null;
  }

  function kindText(r) {
    if (r.kind === 'text' && detectKind(r.pattern) === 'word') return t('filters.rules.kind.inside');
    return t('filters.rules.kind.' + (['word', 'phrase', 'text', 'command'].includes(r.kind) ? r.kind : 'text'));
  }

  // ---------- the list ----------
  function ruleRow(r) {
    const li = h('li.fx-rule' + (r.enabled ? '' : '.off') + (v.fresh.has(r.id) ? '.fresh' : ''), { dataset: { id: r.id } });
    const img = h('button.fx-rule-img', { type: 'button', dataset: { fk: 'r-img:' + r.id },
      title: t('filters.rules.changeImage'), 'aria-label': t('filters.rules.changeImageFor', { pattern: r.pattern }) },
    K().thumb(r.image, { size: 'md' }));
    img.addEventListener('click', async () => {
      const pic = await K().pickImage({ title: t('filters.rules.imageFor', { pattern: r.pattern }) });
      if (pic) v.rs.apply(patchRule(r.id, { image: pic }));
    });

    const meta = h('div.fx-rule-meta', [h('span.fx-tag', { text: kindText(r) })]);
    if (hasCase(r.pattern) && r.kind !== 'command') {
      const tip = r.anyCase ? t('filters.rules.caseAnyTip', { pattern: r.pattern }) : t('filters.rules.caseExactTip', { list: variations(r.pattern) });
      const b = h('button.fx-tag.toggle', { type: 'button', title: tip, 'aria-label': tip, dataset: { fk: 'r-case:' + r.id } },
        [icon(r.anyCase ? 'check' : 'minus', 12), h('span', { i18n: r.anyCase ? 'filters.rules.caseAny' : 'filters.rules.caseExact' })]);
      b.classList.toggle('on', !!r.anyCase);
      b.addEventListener('click', () => v.rs.apply(patchRule(r.id, { anyCase: !r.anyCase })));
      meta.appendChild(b);
    }
    if (r.kind === 'word') {
      const stem = formsStem(r.pattern);
      const tip = r.forms ? t('filters.rules.formsOnTip', { pattern: r.pattern }) : t('filters.rules.formsOffTip', { stem });
      const b = h('button.fx-tag.toggle', { type: 'button', title: tip, 'aria-label': tip, dataset: { fk: 'r-forms:' + r.id } },
        [icon(r.forms ? 'check' : 'minus', 12), h('span', { i18n: r.forms ? 'filters.rules.formsOn' : 'filters.rules.formsOff' })]);
      b.classList.toggle('on', !!r.forms);
      b.addEventListener('click', () => v.rs.apply(patchRule(r.id, { forms: !r.forms })));
      meta.appendChild(b);
    }
    const who = !r.by || r.by === PANEL_BY ? t('filters.rules.byHere') : t('filters.rules.by', { who: r.by });
    meta.appendChild(h('span.fx-rule-by', { text: who + (r.at ? ' · ' + K().when(r.at) : '') }));

    const main = h('div.fx-rule-main', [
      h('div.fx-rule-pat', [h('span', { text: r.pattern }), r.image && r.image.name && r.image.name !== r.pattern
        ? h('span.fx-rule-to', { text: '→ ' + r.image.name }) : null]),
      meta]);

    const sw = h('input.switch', { type: 'checkbox', checked: !!r.enabled, dataset: { fk: 'r-on:' + r.id },
      'aria-label': t('filters.rules.enabledFor', { pattern: r.pattern }) });
    sw.addEventListener('change', () => v.rs.apply(patchRule(r.id, { enabled: sw.checked })));
    const del = h('button.btn.icon.ghost.small.fx-del', { type: 'button', dataset: { fk: 'r-del:' + r.id },
      title: t('common.delete'), 'aria-label': t('filters.rules.deleteFor', { pattern: r.pattern }) }, icon('trash', 16));
    del.addEventListener('click', () => {
      const copy = K().clone(r);
      v.rs.apply(delRule(r.id));
      Api.toast(t('filters.rules.deleted', { pattern: r.pattern }), { kind: 'info', action: { label: t('common.undo'), run: () => {
        if (v && !v.rs.list().some(x => x.id === copy.id)) v.rs.apply(addRule(copy));
      } } });
    });
    li.append(img, main, h('div.fx-rule-ctl', [sw, del]));
    return li;
  }

  let lastKey = '';
  function render() {
    if (!v) return;
    const rules = v.rs.list();
    v.count.textContent = t('filters.rules.count', { n: rules.length, max: RULES_MAX });
    v.count.hidden = !rules.length;
    v.searchWrap.hidden = rules.length < 6 && !v.query;
    const key = JSON.stringify([rules, v.query, Array.from(v.fresh), I18n.lang]);
    if (key !== lastKey) {
      lastKey = key;
      const q = K().low(v.query);
      const list = rules
        .filter(r => !q || K().low(r.pattern).includes(q) || K().low((r.image && r.image.name) || '').includes(q) || K().low(r.by || '').includes(q))
        .sort((a, b) => (b.at || 0) - (a.at || 0));
      const a = document.activeElement;
      const rowEl = a && v.list.contains(a) ? a.closest('.fx-rule') : null;
      const idx = rowEl ? Array.from(v.list.children).indexOf(rowEl) : -1;
      K().keepFocus(v.list, () => {
        v.list.textContent = '';
        for (const r of list) v.list.appendChild(ruleRow(r));
      });
      // Deleted from the keyboard: focus goes to the neighbour, not nowhere.
      if (idx >= 0 && !v.list.contains(document.activeElement)) {
        const near = v.list.children[Math.min(idx, v.list.children.length - 1)];
        ((near && near.querySelector('.fx-del')) || v.addBtn).focus();
      }
      v.list.hidden = !list.length;
    }
    renderEmpty(rules);
  }

  function renderEmpty(rules) {
    const box = v.empty;
    box.textContent = '';
    if (v.list.children.length) { box.hidden = true; return; }
    box.hidden = false;
    if (rules.length) {
      box.append(icon('search', 22), h('p', { text: t('filters.rules.noMatch', { q: v.query }) }));
      const add = h('button.btn', { type: 'button' }, [icon('plus', 16), h('span', { text: t('filters.rules.addThis', { q: K().cleanText(v.query, 60) }) })]);
      add.addEventListener('click', () => openAdd(K().cleanText(v.query, 60)));
      box.appendChild(add);
      return;
    }
    const c = (v.ctx.filters && v.ctx.filters.commands) || {};
    box.append(icon('image', 22), h('p.title', { i18n: 'filters.rules.emptyTitle' }),
      h('p', { text: c.enabled ? t('filters.rules.emptyCmd', { cmd: K().cmdShown('add', c.add) }) : t('filters.rules.empty') }));
  }

  // ---------- "Add a replacement" ----------
  function openAdd(prefill) {
    const dlg = h('dialog.dialog.fx-add', { 'aria-labelledby': 'fxAddTitle' });
    let image = null;
    let anyCase = true, forms = true, inside = false;
    const pat = h('input.input', { id: 'fxAddPat', type: 'text', maxlength: '60', autocomplete: 'off', spellcheck: 'false',
      placeholder: t('filters.rules.patPh'), 'aria-describedby': 'fxAddKind', value: prefill || '' });
    const kind = h('p.hint#fxAddKind');
    const imgBtn = K().imageButton({ empty: t('filters.rules.pickImage'), aria: t('filters.rules.to'), onPick: async () => {
      const pic = await K().pickImage({ title: t('filters.rules.to') });
      if (!pic) return;
      image = pic;
      imgBtn.redraw(image, null);
      err.textContent = '';
    } });
    imgBtn.id = 'fxAddImg';
    imgBtn.classList.add('big');
    const caseSeg = K().seg({ small: true, labelledBy: 'fxAddCaseT', value: 'any',
      items: [{ v: 'any', label: t('filters.rules.caseAny') }, { v: 'exact', label: t('filters.rules.caseExact') }],
      onChange: x => { anyCase = x === 'any'; update(); } });
    const caseHint = h('span.hint');
    const caseRow = h('div.row', [h('div.row-label', [h('span.title#fxAddCaseT', { i18n: 'filters.rules.case' }), caseHint]), h('div.row-control', caseSeg.el)]);
    const formsRow = K().switchRow({ title: t('filters.rules.forms'), hint: t('filters.rules.formsHint'), onChange: on => { forms = on; update(); } });
    formsRow.input.checked = true;
    const insideRow = K().switchRow({ title: t('filters.rules.inside'), hint: t('filters.rules.insideHint'), onChange: on => { inside = on; update(); } });
    const more = h('details.group.fx-more', [h('summary', { i18n: 'common.more' }), h('div.group-body', [caseRow, formsRow.el, insideRow.el])]);
    const err = h('p.hint.danger.fx-err', { role: 'alert' });
    const submit = h('button.btn.primary', { type: 'button', i18n: 'filters.rules.add' });

    function update() {
      const p = K().cleanText(pat.value, 60);
      const auto = p ? detectKind(p) : null;
      const isWord = auto === null || auto === 'word';
      const ins = isWord && inside;
      kind.textContent = !p ? t('filters.rules.kindHint')
        : auto === 'word' ? (ins ? t('filters.rules.kindInside') : forms ? t('filters.rules.kindForms', { stem: formsStem(p) }) : t('filters.rules.kindWord'))
          : t('filters.rules.kindIs.' + auto);
      formsRow.el.hidden = !isWord;
      insideRow.el.hidden = !isWord;
      formsRow.input.disabled = ins;
      const sample = p || t('filters.rules.sample');
      caseRow.hidden = !!p && !hasCase(p);
      caseHint.textContent = anyCase ? t('filters.rules.caseAnyHint', { list: variations(sample) }) : t('filters.rules.caseExactHint', { pattern: sample });
      const old = p ? findSame(v.rs.list(), p, anyCase) : null;
      submit.textContent = t(old ? 'filters.rules.update' : 'filters.rules.add');
      submit.title = old ? t('filters.rules.updateTip', { pattern: old.pattern }) : '';
    }
    pat.addEventListener('input', () => { err.textContent = ''; update(); });
    pat.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); save(); } });

    function save() {
      const p = K().cleanText(pat.value, 60);
      if (!p) { err.textContent = t('filters.rules.errPattern'); pat.focus(); return; }
      if (!image) { err.textContent = t('filters.rules.errImage'); imgBtn.focus(); return; }
      const auto = detectKind(p);
      const k = auto === 'word' && inside ? 'text' : auto;
      const f = k === 'word' && forms;
      const ac = hasCase(p) ? anyCase : false;
      const rules = v.rs.list();
      const old = findSame(rules, p, ac);
      const now = Date.now();
      if (old) {
        v.rs.apply(patchRule(old.id, { kind: k, pattern: p, anyCase: ac, forms: f, image, enabled: true, by: PANEL_BY, at: now }));
        Api.toast(t('filters.rules.updated', { pattern: p }), { kind: 'ok' });
      } else {
        if (rules.length >= RULES_MAX) { err.textContent = t('filters.rules.errMax', { n: RULES_MAX }); return; }
        v.rs.apply(addRule({ id: K().newId('r_'), kind: k, pattern: p, anyCase: ac, forms: f, image, enabled: true, by: PANEL_BY, at: now }));
        Api.toast(t('filters.rules.added', { pattern: p }), { kind: 'ok' });
      }
      dlg.close();
    }
    submit.addEventListener('click', save);

    const close = h('button.btn.icon.ghost.small', { type: 'button', 'aria-label': t('common.closeDialog') }, icon('close', 18));
    close.addEventListener('click', () => dlg.close());
    const cancel = h('button.btn.ghost', { type: 'button', i18n: 'common.cancel' });
    cancel.addEventListener('click', () => dlg.close());
    dlg.append(
      h('div.dialog-head', [h('h2#fxAddTitle', { i18n: 'filters.rules.addTitle' }), close]),
      h('div.dialog-body', [
        h('div.field', [h('label', { for: 'fxAddPat', i18n: 'filters.rules.what' }), pat, kind]),
        h('div.field', [h('label', { for: 'fxAddImg', i18n: 'filters.rules.to' }), imgBtn]),
        more, err]),
      h('div.dialog-foot', [cancel, submit]));
    dlg.addEventListener('close', () => { dlg.remove(); if (v && v.addBtn.isConnected) v.addBtn.focus(); });
    document.body.appendChild(dlg);
    update();
    dlg.showModal();
    pat.focus();
  }

  // ---------- automatic copies ----------
  async function loadBackups() {
    const box = v.bkList;
    v.bkState.textContent = t('common.loading');
    v.bkState.hidden = false;
    const r = await Api.get('/api/backup');
    if (!v) return;
    box.textContent = '';
    if (!Array.isArray(r)) { v.bkState.textContent = (r && r.error) || t('common.error.load'); return; }
    for (const b of r) box.appendChild(backupRow(b));
    box.hidden = !r.length;
    v.bkState.hidden = r.length > 0;
    v.bkState.textContent = t('filters.backup.none');
  }
  function backupRow(b) {
    const n = Number(b.rules) || 0;
    const sub = b.ok ? I18n.n('filters.backup.rules', n) + ' · ' + t(b.kind === 'filters' ? 'filters.backup.kindFilters' : 'filters.backup.kindAll')
      : t('filters.backup.bad');
    const li = h('li.list-item' + (b.ok ? '' : '.dim'), [icon('clock', 18), h('div.grow', [h('span.title', { text: K().when(b.at) }), h('span.meta', { text: sub })])]);
    if (b.ok) {
      const btn = h('button.btn.small', { type: 'button', i18n: 'filters.backup.restore', title: t('filters.backup.restoreTip') });
      btn.addEventListener('click', () => restore(b, btn));
      li.appendChild(btn);
    }
    return li;
  }
  async function restore(b, btn) {
    if (btn) btn.disabled = true;
    await v.rs.flush();
    // The engine copies the current rules first; that new copy is the undo.
    const before = await Api.get('/api/backup');
    const known = new Set(Array.isArray(before) ? before.map(x => x.name) : []);
    const r = await Api.post('/api/backup/restore', { name: b.name, part: 'filters' });
    if (btn) btn.disabled = false;
    if (!r || r.ok === false) { Api.toast((r && r.error) || t('common.error.generic'), { kind: 'error' }); return; }
    v.ctx.saved();
    let undo = null;
    const after = await Api.get('/api/backup');
    if (Array.isArray(after) && Array.isArray(before)) undo = after.find(x => x.ok && !known.has(x.name)) || null;
    Api.toast(t('filters.backup.done', { when: K().when(b.at) }), { kind: 'ok', action: undo ? { label: t('common.undo'), run: () => { if (v) restore(undo, null); } } : null });
    if (v && v.bk.open) loadBackups();
  }

  Settings.register({
    id: 'replacements',
    icon: 'image',
    areas: ['filters'],
    css: false,
    descKey: 'filters.desc.replacements',
    keywordsKey: 'filters.keywords.replacements',
    mount(el, ctx) {
      K().ensureCss();
      lastKey = '';
      v = { el, ctx, query: '', fresh: new Set() };
      v.rs = rulesStore(ctx, render);
      v.count = h('span.pill.small');
      v.addBtn = h('button.btn.primary', { type: 'button' }, [icon('plus', 16), h('span', { i18n: 'filters.rules.addBtn' })]);
      v.addBtn.addEventListener('click', () => openAdd(''));
      const search = h('input.input.small', { type: 'search', spellcheck: 'false', autocomplete: 'off',
        placeholder: t('filters.rules.search'), 'aria-label': t('filters.rules.search') });
      search.addEventListener('input', () => { v.query = search.value.trim(); v.fresh.clear(); render(); });
      v.searchWrap = h('div.input-wrap.fx-search', [icon('search', 16), search]);
      v.list = h('ul.fx-rules', { 'aria-labelledby': 'fxRulesT' });
      v.empty = h('div.empty.fx-rules-empty');
      const head = h('div.card-head.fx-rules-head', [
        h('div', [h('h2.fx-title-pill', [h('span#fxRulesT', { i18n: 'filters.rules.title' }), v.count]), h('p.hint', { i18n: 'filters.rules.hint' })]),
        v.addBtn]);
      const card = h('div.card', [head, v.searchWrap, v.list, v.empty]);

      v.bkList = h('ul.list.fx-bk', { hidden: true });
      v.bkState = h('p.hint.fx-empty-line');
      v.bk = h('details.group.fx-more.fx-bk-box', [h('summary', { i18n: 'filters.backup.title' }),
        h('div.group-body', [h('p.hint.fx-lead', { i18n: 'filters.backup.hint' }), v.bkList, v.bkState])]);
      v.bk.addEventListener('toggle', () => { if (v.bk.open) loadBackups(); });
      el.append(card, h('div.card.tight.fx-bk-card', v.bk));

      let known = new Set(v.rs.list().map(r => r.id));
      ctx.on('filters', (f, raw) => {
        // Rules that just arrived from chat get a quiet mark.
        if (raw && raw.origin !== ctx.pid) for (const r of v.rs.list()) if (!known.has(r.id)) v.fresh.add(r.id);
        known = new Set(v.rs.list().map(r => r.id));
        render();
      });
      render();
      K().engine().then(() => { if (v && v.ctx === ctx) { lastKey = ''; render(); } });
    },
    unmount() {
      if (v) v.rs.flush();
      v = null;
    },
  });
})();
