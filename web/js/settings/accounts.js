// Settings section "Accounts": what signing in gives, the Twitch sign-in for every state of the
// Accounts object (out, pending, in, expired), and honest read-only cards for YouTube and Kick.
(function () {
  'use strict';
  const { h, icon } = Settings;
  let view = null;
  let tick = 0;

  async function call(path, body) {
    const r = await Api.post(path, body || {});
    if (!r || r.ok === false) Api.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    return r;
  }

  function busy(btn, on) {
    btn.disabled = on;
    btn.classList.toggle('busy', on);
  }

  function signInButton(labelKey) {
    const b = h('button.btn.primary', { type: 'button' }, [Icons.platform('twitch', { size: 16, label: false }), h('span', { i18n: labelKey })]);
    b.classList.add('st-tw-btn');
    b.addEventListener('click', async () => {
      busy(b, true);
      await call('/api/accounts/twitch/login');
      if (b.isConnected) busy(b, false);
    });
    return b;
  }

  // Whether the sign-in code is shown, and for which code (a new code starts hidden again).
  let shown = false;
  let shownFor = '';

  function twitchCard(acc) {
    const tw = (acc && acc.twitch) || { available: false };
    const card = h('div.card.st-acc');
    const pill = tw.state === 'in' ? h('span.pill.ok', [icon('check', 14), h('span', { i18n: 'settings.accounts.state.in' })])
      : tw.state === 'pending' ? h('span.pill.accent', [icon('clock', 14), h('span', { i18n: 'settings.accounts.state.pending' })])
      : tw.state === 'expired' ? h('span.pill.warn', [icon('alert', 14), h('span', { i18n: 'settings.accounts.state.expired' })])
      : h('span.pill', { i18n: 'settings.accounts.state.out' });
    card.appendChild(h('div.card-head.st-acc-head', [
      h('div.st-acc-title', [Icons.platform('twitch', { size: 22, label: false }), h('h2', { text: Icons.platformName('twitch') })]),
      tw.available === false ? null : pill,
    ]));

    if (tw.available === false) {
      card.appendChild(h('p.muted', { i18n: 'settings.accounts.twitchUnavailable' }));
      return card;
    }

    if (tw.state === 'pending' && tw.pending) {
      const p = tw.pending;
      card.appendChild(h('p', { i18n: 'settings.accounts.pending.text' }));
      // The code is hidden until asked for: a code read from a stream lets a viewer sign their
      // own account in here before the streamer does.
      const value = h('span.st-code-value');
      const eye = h('button.btn.small.ghost', { type: 'button' });
      const showCode = on => {
        shown = on;
        value.textContent = on ? (p.userCode || '') : String(p.userCode || '').replace(/[^-\s]/g, '•');
        value.classList.toggle('hidden', !on);
        const label = I18n.t(on ? 'settings.accounts.pending.hide' : 'settings.accounts.pending.show');
        eye.textContent = '';
        eye.title = label;
        eye.setAttribute('aria-label', label);
        eye.setAttribute('aria-pressed', on ? 'true' : 'false');
        eye.appendChild(icon(on ? 'eye-off' : 'eye', 16));
      };
      eye.addEventListener('click', () => showCode(!shown));
      showCode(shown && shownFor === p.userCode);
      shownFor = p.userCode;
      const code = h('div.st-code', [
        value,
        h('span.grow'),
        eye,
        h('button.btn.small.ghost', { type: 'button', 'aria-label': I18n.t('common.copy'), title: I18n.t('common.copy'),
          on: { click: () => copy(p.userCode) } }, icon('copy', 16)),
      ]);
      card.appendChild(code);
      card.appendChild(h('p.hint', { i18n: 'settings.accounts.pending.why' }));
      const open = h('button.btn.primary', { type: 'button' }, [icon('external', 16), h('span', { i18n: 'settings.accounts.pending.open' })]);
      open.addEventListener('click', () => call('/api/host/open', { what: 'twitch-activate' }));
      const cancel = h('button.btn.ghost', { type: 'button', i18n: 'common.cancel' });
      cancel.addEventListener('click', async () => { busy(cancel, true); await call('/api/accounts/twitch/logout'); });
      card.appendChild(h('div.actions.start.st-gap', [open, cancel]));
      // The address of the page, to open or to copy into the browser the person uses for Twitch.
      // Always the plain address, without the code.
      const PAGE = 'https://www.twitch.tv/activate';
      const page = h('button.link.st-acc-page-url', { type: 'button', text: 'twitch.tv/activate', title: I18n.t('settings.accounts.pending.open'),
        on: { click: () => call('/api/host/open', { what: 'twitch-activate' }) } });
      card.appendChild(h('div.st-acc-page', [
        h('span.hint', { i18n: 'settings.accounts.pending.page' }),
        page,
        h('button.btn.small.ghost', { type: 'button', 'aria-label': I18n.t('settings.accounts.pending.copyPage'), title: I18n.t('settings.accounts.pending.copyPage'),
          on: { click: () => copy(PAGE) } }, icon('copy', 16)),
      ]));
      const left = h('p.hint.st-acc-wait');
      card.appendChild(left);
      const update = () => {
        const ms = Number(p.expiresAt) - Date.now();
        left.textContent = ms > 0
          ? I18n.t('settings.accounts.pending.until', { time: I18n.time(p.expiresAt) })
          : I18n.t('settings.accounts.pending.expired');
      };
      update();
      clearInterval(tick);
      tick = setInterval(update, 15000);
      return card;
    }

    if (tw.state === 'in') {
      card.appendChild(h('div.st-acc-who', [
        h('span.st-avatar', { 'aria-hidden': 'true', text: String(tw.name || tw.login || '?').slice(0, 1).toUpperCase() }),
        h('div.grow', [h('span.title', { text: tw.name || tw.login || '' }),
          tw.login && tw.name && tw.login.toLowerCase() !== tw.name.toLowerCase() ? h('span.hint', { text: '@' + tw.login }) : null]),
      ]));
      const chans = Object.keys(tw.channels || {});
      if (chans.length) {
        card.appendChild(h('h3.st-sub', { i18n: 'settings.accounts.channels' }));
        const list = h('ul.list.st-acc-chans');
        for (const ch of chans) {
          const c = tw.channels[ch] || {};
          const pills = h('div.cluster.st-caps', [
            cap(c.send, 'settings.accounts.cap.send', 'settings.accounts.cap.noSend'),
            cap(c.moderate, 'settings.accounts.cap.mod', 'settings.accounts.cap.noMod'),
          ]);
          list.appendChild(h('li.list-item', [h('span.grow', h('span.title', { text: ch })), pills]));
        }
        card.appendChild(list);
        card.appendChild(h('p.hint.st-gap', { i18n: 'settings.accounts.modHint' }));
      } else {
        card.appendChild(h('p.hint', { i18n: 'settings.accounts.noChannels' }));
      }
      const out = h('button.btn.ghost', { type: 'button' }, [icon('log-out', 16), h('span', { i18n: 'settings.accounts.signOut' })]);
      out.addEventListener('click', async () => {
        const ok = await view.ctx.confirm({ title: I18n.t('settings.accounts.signOutTitle'), text: I18n.t('settings.accounts.signOutText'),
          ok: I18n.t('settings.accounts.signOut') });
        if (ok) { busy(out, true); await call('/api/accounts/twitch/logout'); }
      });
      card.appendChild(h('div.actions.start.st-gap', out));
      return card;
    }

    if (tw.state === 'expired') {
      card.appendChild(h('div.notice.warn', [icon('alert', 18), h('div.grow', h('span', { i18n: 'settings.accounts.expiredText' }))]));
      card.appendChild(h('div.actions.start.st-gap', signInButton('settings.accounts.signInAgain')));
      return card;
    }

    card.appendChild(h('p', { i18n: 'settings.accounts.outText' }));
    card.appendChild(h('div.actions.start.st-gap', signInButton('settings.accounts.signIn')));
    card.appendChild(h('p.hint.st-gap', { i18n: 'settings.accounts.privacy' }));
    return card;
  }

  function cap(on, yesKey, noKey) {
    return on ? h('span.pill.ok.small', [icon('check', 12), h('span', { i18n: yesKey })])
      : h('span.pill.small.outline', [icon('minus', 12), h('span', { i18n: noKey })]);
  }

  function readOnlyCard(p) {
    return h('div.card.st-acc', [
      h('div.card-head.st-acc-head', [
        h('div.st-acc-title', [Icons.platform(p, { size: 22, label: false }), h('h2', { text: Icons.platformName(p) })]),
        h('span.pill', [icon('eye', 14), h('span', { i18n: 'settings.accounts.readOnly' })]),
      ]),
      h('p.muted', { i18n: 'settings.accounts.readOnly.' + p }),
    ]);
  }

  async function copy(text) {
    try {
      await navigator.clipboard.writeText(String(text || ''));
      Api.toast(I18n.t('common.copied'), { kind: 'ok' });
    } catch (e) {
      Api.toast(I18n.t('settings.accounts.copyFailed'), { kind: 'info' });
    }
  }

  function render() {
    if (!view) return;
    clearInterval(tick);
    const el = view.el;
    el.textContent = '';
    const intro = h('div.card.st-benefits', [
      h('h2', { i18n: 'settings.accounts.why' }),
      h('ul.st-benefit-list', [
        h('li', [icon('send', 18), h('span', { i18n: 'settings.accounts.why.write' })]),
        h('li', [icon('reply', 18), h('span', { i18n: 'settings.accounts.why.reply' })]),
        h('li', [icon('shield', 18), h('span', { i18n: 'settings.accounts.why.mod' })]),
      ]),
      h('p.hint', { i18n: 'settings.accounts.why.note' }),
    ]);
    const acc = view.ctx.accounts || {};
    el.append(intro, twitchCard(acc), readOnlyCard('youtube'), readOnlyCard('kick'));
  }

  Settings.register({
    id: 'accounts',
    icon: 'user',
    titleKey: 'settings.nav.accounts',
    mount(el, ctx) {
      view = { el, ctx };
      ctx.on('accounts', render);
      render();
    },
    unmount() { clearInterval(tick); view = null; },
  });
})();
