// Settings section "About": version, what the plugin does, help and releases, licence.
(function () {
  'use strict';
  const { h, icon } = Settings;

  function openHost(what, ctx) {
    return async () => {
      const r = await Api.post('/api/host/open', { what });
      if (!r || r.ok === false) ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    };
  }

  Settings.register({
    id: 'about',
    icon: 'info',
    titleKey: 'settings.nav.about',
    mount(el, ctx) {
      const app = ctx.app || {};
      const info = ctx.appInfo || {};
      const host = app.host || {};
      const version = app.version || info.version || '';
      const hero = h('div.card.st-about', [
        h('div.st-about-head', [
          h('span.st-logo.large', { 'aria-hidden': 'true' }),
          h('div', [h('h2', { i18n: 'common.app.name' }),
            h('p.hint', { i18n: 'settings.about.tagline' })]),
        ]),
        h('p', { i18n: 'settings.about.what1' }),
        h('p.muted', { i18n: 'settings.about.what2' }),
        h('div.actions.start', [
          h('button.btn', { type: 'button', on: { click: openHost('help', ctx) } }, [icon('help', 16), h('span', { i18n: 'settings.about.help' })]),
          h('button.btn', { type: 'button', on: { click: openHost('releases', ctx) } }, [icon('external', 16), h('span', { i18n: 'settings.about.releases' })]),
        ]),
      ]);
      const facts = h('div.card', [
        row('settings.about.versionRow', version || '—'),
        host.kind === 'obs' && host.version ? row('settings.about.obs', host.version) : null,
        info.build ? row('settings.about.build', info.build, true) : null,
        row('settings.about.licence', I18n.t('settings.about.licenceValue')),
      ]);
      const note = h('p.hint.st-about-note', { i18n: 'settings.about.notAffiliated' });
      el.append(hero, facts, note);
    },
  });

  function row(labelKey, value, mono) {
    return Settings.h('div.row.st-sw', [
      Settings.h('div.row-label', Settings.h('span.title', { i18n: labelKey })),
      Settings.h('div.row-control', Settings.h('span' + (mono ? '.mono' : '') + '.st-value', { text: value })),
    ]);
  }
})();
