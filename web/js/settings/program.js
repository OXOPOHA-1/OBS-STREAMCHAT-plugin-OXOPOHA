// Settings page "Program" (id "program"): language, 7TV, the connection to YouTube (route and manual proxy), a copy of the
// settings, diagnostics, and what this program is. Everything applies at once; text fields apply on Enter or Apply.
(function () {
  'use strict';
  const { h, icon } = Settings;
  let view = null;

  // ---------- a text field that applies on Enter / Apply, reverts on Escape ----------
  function applyField(opts) {
    const id = opts.id;
    const input = h('input.input', { id, type: 'text', autocomplete: 'off', spellcheck: 'false',
      placeholder: opts.placeholder || '', maxlength: opts.maxlength ? String(opts.maxlength) : null });
    const apply = h('button.btn', { type: 'button', i18n: 'common.apply', hidden: true });
    const err = h('p.hint.danger', { hidden: true, role: 'alert', id: id + '-err' });
    let saved = '';
    const set = v => { saved = v || ''; input.value = saved; apply.hidden = true; err.hidden = true; input.removeAttribute('aria-invalid'); };
    // The value changed elsewhere. What somebody has typed here, and why it was refused, stays.
    const refresh = v => {
      if (input.value.trim() === saved && err.hidden && document.activeElement !== input) return set(v);
      saved = v || '';
      apply.hidden = input.value.trim() === saved;
    };
    const commit = async () => {
      const v = input.value.trim();
      if (v === saved) { apply.hidden = true; return; }
      apply.disabled = true;
      const r = await opts.save(v);
      apply.disabled = false;
      if (r && r.ok !== false) { set(opts.read()); }
      else if (r && r.error) {
        err.textContent = r.error;
        err.hidden = false;
        input.setAttribute('aria-invalid', 'true');
        input.setAttribute('aria-describedby', id + '-err');
      }
    };
    input.addEventListener('input', () => { apply.hidden = input.value.trim() === saved; err.hidden = true; input.removeAttribute('aria-invalid'); });
    input.addEventListener('keydown', e => {
      if (e.key === 'Enter') { e.preventDefault(); commit(); }
      if (e.key === 'Escape' && input.value !== saved) { e.preventDefault(); set(saved); }
    });
    apply.addEventListener('click', commit);
    set(opts.read());
    const el = h('div.field', [
      h('label', { for: id, i18n: opts.labelKey }),
      h('div.st-inline-form', [input, apply]),
      err,
      opts.hintKey ? h('p.hint', { i18n: opts.hintKey }) : null,
    ]);
    return { el, refresh };
  }

  // A config save that does not show the generic error toast twice: the field shows it.
  async function saveConfig(patch) {
    const r = await view.ctx.setConfig(patch, { quiet: true });
    if (r && r.ok !== false && r.warn) view.ctx.toast(r.warn, { kind: 'info', duration: 9000 });
    return r;
  }

  // ---------- language ----------
  function langCard(ctx) {
    const sel = h('select.select.st-auto', { id: 'lang' });
    for (const v of ['auto', 'en', 'ru', 'uk']) sel.appendChild(h('option', { value: v, i18n: 'common.lang.' + v }));
    sel.value = (ctx.appInfo && ctx.appInfo.langSetting) || 'auto';
    sel.addEventListener('change', async () => {
      const r = await ctx.setApp({ lang: sel.value });
      if (!r || r.ok === false) sel.value = (ctx.appInfo && ctx.appInfo.langSetting) || 'auto';
    });
    view.langSel = sel;
    return h('div.card', h('div.row', [
      h('label.row-label', { for: 'lang' }, h('span.title', { i18n: 'settings.advanced.lang' })),
      h('div.row-control', sel)]));
  }

  // ---------- news of versions ----------
  function newsCard(ctx) {
    const sw = h('input.switch', { type: 'checkbox', id: 'update-news' });
    const sync = () => { sw.checked = !ctx.app || ctx.app.updateNews !== false; };
    sw.addEventListener('change', async () => {
      const r = await ctx.setApp({ updateNews: sw.checked });
      if (!r || r.ok === false) sync();
    });
    ctx.on('app', sync);
    sync();
    return h('div.card', h('div.row.st-row-top.st-sw', [
      h('label.row-label', { for: 'update-news' }, [h('span.title', { i18n: 'settings.news' }), h('span.hint', { i18n: 'settings.news.hint' })]),
      h('div.row-control', sw)]));
  }

  // What few people need, behind a line of its own.
  const further = (picture, key, body) => h('details.group.st-more', [h('summary', [icon(picture, 18), h('span', { i18n: key })]), h('div.group-body', body)]);

  // ---------- YouTube connection ----------
  function routeBox() {
    const box = view.route;
    box.textContent = '';
    const cfg = view.ctx.config || {};
    const usesYt = (cfg.youtube || []).length + (cfg.youtubeVideos || []).length > 0;
    const byKey = new Map(view.ctx.statuses.map(s => [s.key, s]));
    const route = byKey.get('app:route');
    const proxy = byKey.get('app:proxy');
    let kind, title, detail;
    if (!usesYt) { kind = ''; title = I18n.t('settings.advanced.route.unused'); detail = ''; }
    else if (route) {
      kind = route.state === 'ok' ? 'ok' : route.state === 'error' ? 'danger' : 'warn';
      title = route.text || '';
      detail = route.detail || '';
    } else { kind = 'ok'; title = I18n.t('settings.advanced.route.direct'); detail = I18n.t('settings.advanced.route.directHint'); }
    box.appendChild(h('div.notice' + (kind ? '.' + kind : ''), [icon(kind === 'ok' ? 'check' : kind ? 'alert' : 'info', 18),
      h('div.grow', [h('span.title', { text: title }), detail ? h('span.hint', { text: detail }) : null])]));
    if (proxy) {
      box.appendChild(h('div.notice.warn.st-gap', [icon('alert', 18),
        h('div.grow', [h('span.title', { text: proxy.text || '' }), proxy.detail ? h('span.hint', { text: proxy.detail }) : null])]));
    }
  }

  function youtubeCard(ctx) {
    const card = h('div.card');
    card.appendChild(h('div.card-head', h('div', [h('h2', { i18n: 'settings.advanced.yt' }), h('p.hint', { i18n: 'settings.advanced.ytHint' })])));
    view.route = h('div.st-route', { 'aria-live': 'polite' });
    card.appendChild(view.route);
    routeBox();
    view.proxy = applyField({
      id: 'proxy', labelKey: 'settings.advanced.proxy', hintKey: 'settings.advanced.proxyHint',
      placeholder: I18n.t('settings.advanced.proxyPh'),
      read: () => (ctx.config && ctx.config.proxy) || '',
      save: v => saveConfig({ proxy: v }),
    });
    const more = further('plug', 'settings.advanced.proxyMore', view.proxy.el);
    if (ctx.config && ctx.config.proxy) more.open = true;
    card.appendChild(more);
    return card;
  }

  // ---------- 7TV ----------
  function seventvCard(ctx) {
    const card = h('div.card');
    card.appendChild(h('div.card-head', h('div', [h('h2', { i18n: 'settings.advanced.7tv' })])));
    view.seventv = applyField({
      id: 'seventvSet', labelKey: 'settings.advanced.7tvSet', hintKey: 'settings.advanced.7tvSetHint',
      placeholder: 'https://7tv.app/emote-sets/…', maxlength: 300,
      read: () => (ctx.config && ctx.config.seventvSet) || '',
      save: v => saveConfig({ seventvSet: v }),
    });
    const sw = h('input.switch', { type: 'checkbox', id: 'seventvYoutube' });
    sw.checked = !(ctx.config && ctx.config.seventvYoutube === false);
    sw.addEventListener('change', async () => {
      const r = await ctx.setConfig({ seventvYoutube: sw.checked });
      if (!r || r.ok === false) sw.checked = !sw.checked;
    });
    view.seventvYt = sw;
    card.appendChild(h('div.row.st-row-top.st-sw', [
      h('label.row-label', { for: 'seventvYoutube' }, [h('span.title', { i18n: 'settings.advanced.7tvYt' }), h('span.hint', { i18n: 'settings.advanced.7tvYtHint' })]),
      h('div.row-control', sw)]));
    const more = further('link', 'settings.advanced.7tvMore', view.seventv.el);
    if (ctx.config && ctx.config.seventvSet) more.open = true;
    card.appendChild(more);
    return card;
  }

  // ---------- backup ----------
  function backupCard(ctx) {
    const card = h('div.card');
    card.appendChild(h('div.card-head', h('div', [h('h2', { i18n: 'settings.advanced.backup' }), h('p.hint', { i18n: 'settings.advanced.backupHint' })])));
    // The browser inside OBS saves no downloads: the engine writes the file and opens its folder.
    const exp = h('button.btn', { type: 'button' }, [icon('download', 16), h('span', { i18n: 'settings.advanced.export' })]);
    exp.addEventListener('click', async () => {
      exp.disabled = true;
      ctx.toast(I18n.t('settings.advanced.exporting'), { kind: 'info', duration: 60000 });
      const r = await Api.post('/api/backup/export', {});
      exp.disabled = false;
      if (r && r.ok !== false && r.file) {
        ctx.toast(I18n.t(r.opened ? 'settings.advanced.exported' : 'settings.advanced.exportedIn', { file: r.file, folder: r.folder }),
          { kind: 'ok', duration: 12000 });
      } else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    });
    const file = h('input', { type: 'file', accept: '.zip,application/zip,application/x-zip-compressed', hidden: true });
    const imp = h('button.btn', { type: 'button' }, [icon('upload', 16), h('span', { i18n: 'settings.advanced.import' })]);
    imp.addEventListener('click', () => file.click());
    file.addEventListener('change', async () => {
      const f = file.files && file.files[0];
      file.value = '';
      if (!f) return;
      if (!/\.zip$/i.test(f.name || '')) { ctx.toast(I18n.t('settings.advanced.notZip'), { kind: 'error' }); return; }
      const ok = await ctx.confirm({ title: I18n.t('settings.advanced.importTitle'), text: I18n.t('settings.advanced.importText', { name: f.name }),
        ok: I18n.t('settings.advanced.importOk') });
      if (!ok) return;
      imp.disabled = true;
      ctx.toast(I18n.t('settings.advanced.importing'), { kind: 'info', duration: 60000 });
      const r = await Api.postRaw('/api/backup/import', f, 'application/zip');
      imp.disabled = false;
      if (r && r.ok !== false) {
        Api.hideToast();
        if (r.warn) ctx.toast(I18n.t('settings.advanced.imported') + '. ' + r.warn, { kind: 'info', duration: 20000 });
        else ctx.toast(I18n.t('settings.advanced.imported'), { kind: 'ok' });
        await ctx.refresh();
        loadCopies();
      } else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    });
    card.appendChild(h('div.actions.start', [exp, imp, file]));

    const list = h('div.st-copies');
    const more = further('clock', 'settings.advanced.copies', [h('p.hint', { i18n: 'settings.advanced.copiesHint' }), list]);
    more.addEventListener('toggle', () => { if (more.open) loadCopies(); });
    view.copies = list;
    card.appendChild(more);
    return card;
  }

  async function loadCopies() {
    if (!view || !view.copies) return;
    const box = view.copies;
    box.textContent = '';
    box.appendChild(h('p.hint', { i18n: 'common.loading' }));
    const r = await Api.get('/api/backup');
    if (!view || view.copies !== box) return;
    box.textContent = '';
    if (!Array.isArray(r)) {
      box.appendChild(h('div.notice.danger', [icon('alert', 18), h('div.grow', h('span', { text: (r && r.error) || I18n.t('common.error.load') })),
        h('button.btn.small', { type: 'button', i18n: 'common.retry', on: { click: loadCopies } })]));
      return;
    }
    if (!r.length) { box.appendChild(h('p.muted.st-copies-empty', { i18n: 'settings.advanced.copiesEmpty' })); return; }
    const ul = h('ul.list');
    for (const c of r.slice(0, 30)) {
      const all = c.kind === 'config';
      const meta = [I18n.dateTime(c.at)];
      if (c.ok !== false && all && typeof c.channels === 'number') meta.push(I18n.n('settings.advanced.nChannels', c.channels));
      if (c.ok !== false && typeof c.rules === 'number') meta.push(I18n.n('settings.advanced.nRules', c.rules));
      const btn = h('button.btn.small', { type: 'button', i18n: 'settings.advanced.restore', disabled: c.ok === false });
      btn.addEventListener('click', () => restore(c, btn));
      ul.appendChild(h('li.list-item', [icon(all ? 'layers' : 'filter', 18),
        h('div.grow', [h('span.title', { i18n: all ? 'settings.advanced.copyAll' : 'settings.advanced.copyFilters' }),
          h('span.meta', { text: c.ok === false ? I18n.t('settings.advanced.copyBroken') : meta.join(' · ') })]),
        btn]));
    }
    box.appendChild(ul);
  }

  async function restore(c, btn) {
    const ctx = view.ctx;
    const all = c.kind === 'config';
    const ok = await ctx.confirm({
      title: I18n.t('settings.advanced.restoreTitle'),
      text: I18n.t(all ? 'settings.advanced.restoreAll' : 'settings.advanced.restoreFilters', { date: I18n.dateTime(c.at) }),
      ok: I18n.t('settings.advanced.restore'),
    });
    if (!ok) return;
    btn.disabled = true;
    const r = await Api.post('/api/backup/restore', { name: c.name, part: all ? 'all' : 'filters' });
    btn.disabled = false;
    if (r && r.ok !== false) {
      if (r.warn) ctx.toast(I18n.t('settings.advanced.restored') + '. ' + r.warn, { kind: 'info', duration: 20000 });
      else ctx.toast(I18n.t('settings.advanced.restored'), { kind: 'ok' });
      await ctx.refresh();
      loadCopies();
    } else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
  }

  // ---------- diagnostics ----------
  async function openHost(what) {
    const r = await Api.post('/api/host/open', { what });
    if (!r || r.ok === false) Api.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
  }

  // Stays on the page: the person comes back to it after looking at the file.
  function showReport(box, file) {
    box.textContent = '';
    const write = h('button.btn.small', { type: 'button', on: { click: () => openHost('issues') } },
      [icon('external', 16), h('span', { i18n: 'settings.advanced.writeDev' })]);
    box.appendChild(h('div.notice.ok.st-gap', [icon('check', 18),
      h('div.grow', [h('span.title', { text: I18n.t('settings.advanced.reported', { file }) }),
        h('span.hint', { i18n: 'settings.advanced.reportedHint' }),
        h('div.actions.start.st-gap', write)])]));
  }

  function diagCard(ctx) {
    const card = h('div.card');
    card.appendChild(h('div.card-head', h('div', [h('h2', { i18n: 'settings.advanced.diag' }), h('p.hint', { i18n: 'settings.advanced.diagHint' })])));
    const report = h('button.btn', { type: 'button' }, [icon('download', 16), h('span', { i18n: 'settings.advanced.report' })]);
    report.addEventListener('click', async () => {
      report.disabled = true;
      ctx.toast(I18n.t('settings.advanced.reporting'), { kind: 'info', duration: 30000 });
      const r = await Api.post('/api/report', {});
      report.disabled = false;
      if (r && r.ok !== false) {
        Api.hideToast();
        showReport(done, String(r.file || '').split(/[\\/]/).pop());
      } else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    });
    const folder = h('button.btn.ghost', { type: 'button' }, [icon('folder', 16), h('span', { i18n: 'settings.advanced.openData' })]);
    folder.addEventListener('click', () => openHost('data'));
    const done = h('div', { 'aria-live': 'polite' });
    card.append(h('div.actions.start', [report, folder]), done);

    const sw = h('input.switch', { type: 'checkbox', id: 'rawlog' });
    view.rawHint = h('span.hint');
    sw.addEventListener('change', async () => {
      const want = sw.checked;
      sw.disabled = true;
      const r = await Api.post('/api/rawlog', want ? { on: true } : { on: false });
      sw.disabled = false;
      if (!r || r.ok === false) {
        sw.checked = !want;
        ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
        return;
      }
      view.rawUntil = r.on ? (Number(r.until) || Date.now() + 30 * 60000) : 0;
      sw.checked = !!r.on;
      ctx.toast(I18n.t(r.on ? 'settings.advanced.rawOn' : 'settings.advanced.rawOff'), { kind: 'ok' });
      rawState();
    });
    view.raw = sw;
    view.rawMore = further('zap', 'settings.advanced.rawMore', [
      h('div.row.st-row-top.st-sw', [
        h('label.row-label', { for: 'rawlog' }, [h('span.title', { i18n: 'settings.advanced.raw' }), view.rawHint]),
        h('div.row-control', sw)]),
      h('p.hint', { i18n: 'settings.advanced.rawPrivacy' })]);
    card.appendChild(view.rawMore);
    rawState();
    if (sw.checked) view.rawMore.open = true;
    return card;
  }

  function rawState() {
    if (!view || !view.raw) return;
    const st = view.ctx.statuses.find(s => s.key === 'app:rawlog');
    if (st && !view.raw.disabled) view.raw.checked = true;
    if (!st && view.rawSeen && !view.raw.disabled) { view.raw.checked = false; view.rawUntil = 0; }
    if (st) view.rawSeen = true;
    const on = view.raw.checked;
    view.rawHint.textContent = on
      ? (view.rawUntil ? I18n.t('settings.advanced.rawUntil', { time: I18n.time(view.rawUntil) }) : I18n.t('settings.advanced.rawRunning'))
      : I18n.t('settings.advanced.rawHint');
  }

  // ---------- about ----------
  function aboutCard(ctx) {
    const app = ctx.app || {}, info = ctx.appInfo || {}, host = app.host || {};
    const fact = (key, value, mono) => h('div.row.st-sw', [h('div.row-label', h('span.title', { i18n: key })), h('div.row-control', h('span' + (mono ? '.mono' : '') + '.st-value', { text: value }))]);
    return h('div.card.st-about', [
      h('div.st-about-head', [h('span.st-logo.large', { 'aria-hidden': 'true' }), h('div', [h('h2', { i18n: 'common.app.name' }), h('p.hint', { i18n: 'settings.about.tagline' })])]),
      h('div.actions.start', [
        h('button.btn', { type: 'button', on: { click: () => openHost('help') } }, [icon('help', 16), h('span', { i18n: 'settings.about.help' })]),
        h('button.btn', { type: 'button', on: { click: () => openHost('releases') } }, [icon('external', 16), h('span', { i18n: 'settings.about.releases' })]),
      ]),
      h('div', [
        fact('settings.about.versionRow', app.version || info.version || '—'),
        host.kind === 'obs' && host.version ? fact('settings.about.obs', host.version) : null,
        info.build ? fact('settings.about.build', info.build, true) : null,
        fact('settings.about.licence', I18n.t('settings.about.licenceValue')),
      ]),
      h('p.hint', { i18n: 'settings.about.notAffiliated' }),
    ]);
  }

  Settings.register({
    id: 'program',
    icon: 'gear',
    css: false,
    mount(el, ctx) {
      view = { el, ctx, rawUntil: 0, rawSeen: false };
      el.append(langCard(ctx), seventvCard(ctx), youtubeCard(ctx), backupCard(ctx), diagCard(ctx), newsCard(ctx), aboutCard(ctx));
      ctx.on('status', () => { routeBox(); rawState(); });
      ctx.on('config', () => {
        routeBox();
        view.proxy.refresh(ctx.config.proxy);
        view.seventv.refresh(ctx.config.seventvSet);
        view.seventvYt.checked = ctx.config.seventvYoutube !== false;
      });
      ctx.on('appInfo', info => { if (info && info.langSetting) view.langSel.value = info.langSetting; });
    },
    unmount() { view = null; },
  });
})();
