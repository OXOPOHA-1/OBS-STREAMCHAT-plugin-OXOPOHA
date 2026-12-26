// The start page of the settings in a narrow window (id "home"): six areas, each with a line that says how it is doing,
// and a search over all pages. In a wide window the sidebar does the work of the start page.
(function () {
  'use strict';
  const { h, icon, nav } = Settings;
  const t = I18n.t;
  const PLATFORMS = ['youtube', 'twitch', 'kick'];
  const upper = s => s.slice(0, 1).toUpperCase() + s.slice(1);

  // How a page is doing: { text, kind } (kind: '', ok, warn, danger). Without one its description is shown.
  const STATE = {
    channels(ctx) {
      const c = ctx.config || {};
      const have = PLATFORMS.filter(p => (c[p] || []).length || (p === 'youtube' && (c.youtubeVideos || []).length));
      if (!have.length) return { text: t('settings.state.channels.none'), kind: 'warn' };
      const wrong = ctx.statuses.find(s => s.state === 'error' && PLATFORMS.includes(s.platform));
      if (wrong) return { text: (wrong.channel || Icons.platformName(wrong.platform)) + ': ' + wrong.text, kind: 'danger' };
      return { text: have.map(p => Icons.platformName(p)).join(' · '), kind: ctx.statuses.some(s => s.state === 'ok' && have.includes(s.platform)) ? 'ok' : '' };
    },
    look(ctx) {
      const list = ctx.chatSources;
      if (!Array.isArray(list)) return null;
      if (!list.length) return { text: t('settings.state.look.none'), kind: 'warn' };
      if (list.length > 1) return { text: I18n.n('settings.state.look.many', list.length), kind: 'ok' };
      const scenes = list[0].scenes || [];
      return scenes.length ? { text: t('settings.state.look.scene', { scene: scenes.join(', ') }), kind: 'ok' } : { text: t('settings.state.look.nowhere'), kind: 'warn' };
    },
    order(ctx) {
      const f = ctx.filters || {};
      const on = [];
      if (f.censor && f.censor.enabled) on.push(t('settings.state.order.censor'));
      if (f.antispam && f.antispam.combo && f.antispam.combo !== 'off') on.push(t('settings.state.order.combo'));
      if (f.antispam && f.antispam.enabled) on.push(t('settings.state.order.spam'));
      if ((f.rules || []).length) on.push(I18n.n('settings.state.replacements', f.rules.length));
      return { text: on.length ? upper(on.join(', ')) : t('settings.state.order.none'), kind: '' };
    },
    desk(ctx, more) {
      return more.desk && more.desk.running ? { text: t('settings.state.desk.on'), kind: 'ok' } : null;
    },
  };

  // Rows that lead to pages. `path`: with the area a page belongs to, for what the search found.
  function rows(ids, ctx, path) {
    const box = h('div.st-areas');
    const syncs = ids.map(id => {
      const dot = h('span.st-dot', { 'aria-hidden': 'true' });
      const line = h('span.st-area-state');
      const under = path && nav.parent(id);
      box.appendChild(h('a.st-area', { href: '#' + id }, [
        h('span.st-area-icon', { 'aria-hidden': 'true' }, icon(nav.icon(id), 20)),
        h('span.st-area-text', [h('span.st-area-title.ellipsis', { text: nav.title(id) }), h('span.st-area-line', [dot, line])]),
        icon('chevron-right', 18),
      ]));
      return more => {
        const s = under ? { text: nav.title(under), kind: '' } : (STATE[id] && STATE[id](ctx, more)) || { text: nav.desc(id), kind: '' };
        line.textContent = s.text;
        dot.className = 'st-dot' + (s.kind ? '.' + s.kind : '').replace('.', ' ');
        dot.hidden = !s.kind;
      };
    });
    return { el: box, sync: more => syncs.forEach(f => f(more)) };
  }

  const NEWS = ['config', 'status', 'filters', 'prefs', 'sources', 'appInfo'];
  function follow(ctx, draw) {
    for (const name of NEWS) ctx.on(name, draw);
  }

  Settings.register({
    id: 'home',
    icon: 'gear',
    css: false,
    quiet: true,
    mount(el, ctx) {
      const more = { desk: null };
      let list = null;
      const search = h('input.input', { type: 'search', autocomplete: 'off', spellcheck: 'false', placeholder: t('common.searchPlaceholder'), 'aria-label': t('common.search') });
      const host = h('div');
      const sync = () => { if (list) list.sync(more); };
      const draw = () => {
        const query = search.value.trim().toLowerCase();
        const ids = query ? nav.find(query) : nav.areas();
        host.textContent = '';
        list = ids.length ? rows(ids, ctx, !!query) : null;
        host.appendChild(list ? list.el : h('p.st-nav-empty.hint', { i18n: 'common.empty.noResults' }));
        sync();
      };
      search.addEventListener('input', draw);
      search.addEventListener('keydown', e => {
        const first = host.querySelector('.st-area');
        if (e.key === 'Enter' && first && search.value.trim()) { e.preventDefault(); location.hash = first.getAttribute('href'); }
        if (e.key === 'Escape' && search.value) { e.preventDefault(); e.stopPropagation(); search.value = ''; draw(); }
      });
      el.append(h('div.input-wrap.st-home-search', [icon('search', 16), search]), host);
      draw();
      follow(ctx, sync);
      ctx.on('desk', d => { more.desk = d; sync(); });
      Api.get('/api/desk').then(r => { if (r && r.ok !== false && !r.offline) { more.desk = r; sync(); } });
      if (!Array.isArray(ctx.chatSources)) ctx.loadSources();
    },
  });
})();
