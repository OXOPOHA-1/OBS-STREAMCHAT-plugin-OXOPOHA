// Signing in to Twitch, as one block for every state of it (out, waiting for Twitch, in, expired). Used by the settings
// page "Channels" and by the first steps.
//
// TwitchSignIn.create(ctx) → { el, sync() }. `ctx`: that of a settings page.
(function () {
  'use strict';
  const { h, icon } = Settings;
  // Always the plain address, without the code: a code read from a stream lets a viewer sign their own account in here
  // before the streamer does. For the same reason the code itself stays hidden until asked for.
  const PAGE = 'https://www.twitch.tv/activate';

  async function call(path, body) {
    const r = await Api.post(path, body || {});
    if (!r || r.ok === false) Api.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
    return r;
  }
  async function copy(text, failedKey) {
    const ok = await Api.copyText(text);
    Api.toast(I18n.t(ok ? 'common.copied' : failedKey), { kind: ok ? 'ok' : 'error' });
  }
  function busy(button, on) {
    button.disabled = on;
    button.classList.toggle('busy', on);
  }

  function create(ctx) {
    const el = h('div.st-sign', { 'aria-live': 'polite' });
    let drawn = '';
    let tick = 0;
    let shown = '';     // the code the person asked to see

    function signIn(key) {
      const b = h('button.btn.st-tw-btn', { type: 'button' }, [Icons.platform('twitch', { size: 16, label: false }), h('span', { i18n: key })]);
      b.addEventListener('click', async () => {
        busy(b, true);
        await call('/api/accounts/twitch/login');
        if (b.isConnected) busy(b, false);
      });
      return b;
    }
    const line = (text, button) => h('div.st-sign-line', [h('p.hint.grow', { text }), button]);

    function waiting(p) {
      const value = h('span.st-code-value');
      const eye = h('button.btn.small.icon.ghost', { type: 'button' });
      const show = on => {
        shown = on ? p.userCode : '';
        value.textContent = on ? p.userCode || '' : String(p.userCode || '').replace(/[^-\s]/g, '•');
        value.classList.toggle('hidden', !on);
        const label = I18n.t(on ? 'settings.accounts.pending.hide' : 'settings.accounts.pending.show');
        eye.textContent = '';
        eye.title = label;
        eye.setAttribute('aria-label', label);
        eye.setAttribute('aria-pressed', String(on));
        eye.appendChild(icon(on ? 'eye-off' : 'eye', 16));
      };
      eye.addEventListener('click', () => show(shown !== p.userCode));
      show(!!shown && shown === p.userCode);
      const open = h('button.btn.st-tw-btn', { type: 'button', on: { click: () => call('/api/host/open', { what: 'twitch-activate' }) } },
        [icon('external', 16), h('span', { i18n: 'settings.accounts.pending.open' })]);
      const cancel = h('button.btn.ghost', { type: 'button', i18n: 'common.cancel' });
      cancel.addEventListener('click', async () => { busy(cancel, true); await call('/api/accounts/twitch/logout'); });
      const left = h('p.hint');
      const update = () => {
        left.textContent = Number(p.expiresAt) > Date.now() ? I18n.t('settings.accounts.pending.until', { time: I18n.time(p.expiresAt) }) : I18n.t('settings.accounts.pending.expired');
      };
      update();
      tick = setInterval(update, 15000);
      return [
        h('p', { i18n: 'settings.accounts.pending.text' }),
        h('div.st-code', [value, h('span.grow'), eye,
          h('button.btn.small.icon.ghost', { type: 'button', 'aria-label': I18n.t('common.copy'), title: I18n.t('common.copy'),
            on: { click: () => copy(p.userCode, 'settings.accounts.copyFailed') } }, icon('copy', 16))]),
        h('div.st-acc-page', [
          h('button.link.st-acc-page-url', { type: 'button', text: 'twitch.tv/activate', title: I18n.t('settings.accounts.pending.open'),
            on: { click: () => call('/api/host/open', { what: 'twitch-activate' }) } }),
          h('button.btn.small.icon.ghost', { type: 'button', 'aria-label': I18n.t('settings.accounts.pending.copyPage'), title: I18n.t('settings.accounts.pending.copyPage'),
            on: { click: () => copy(PAGE, 'settings.accounts.pending.copyPageFailed') } }, icon('copy', 16))]),
        h('div.st-sign-buttons', [open, cancel]),
        left,
      ];
    }

    function signedIn(tw) {
      const name = tw.name || tw.login || '';
      const out = h('button.btn.small.ghost', { type: 'button', i18n: 'settings.accounts.signOut' });
      out.addEventListener('click', async () => {
        const ok = await ctx.confirm({ title: I18n.t('settings.accounts.signOutTitle'), text: I18n.t('settings.accounts.signOutText'), ok: I18n.t('settings.accounts.signOut') });
        if (ok) { busy(out, true); await call('/api/accounts/twitch/logout'); }
      });
      return h('div.st-sign-line', [
        h('span.st-avatar', { 'aria-hidden': 'true', text: (name || '?').slice(0, 1).toUpperCase() }),
        h('div.grow.st-sign-who', [h('span.title.ellipsis', { text: name }), h('span.hint', { i18n: 'settings.accounts.inText' })]),
        out,
      ]);
    }

    function sync() {
      const tw = (ctx.accounts && ctx.accounts.twitch) || { available: false };
      const key = JSON.stringify([tw.available, tw.state, tw.name, tw.login, tw.pending && tw.pending.userCode, I18n.lang]);
      if (key === drawn) return;
      drawn = key;
      clearInterval(tick);
      el.textContent = '';
      if (tw.available === false) el.appendChild(line(I18n.t('settings.accounts.twitchUnavailable')));
      else if (tw.state === 'pending' && tw.pending) el.append(...waiting(tw.pending));
      else if (tw.state === 'in') el.appendChild(signedIn(tw));
      else if (tw.state === 'expired') el.appendChild(line(I18n.t('settings.accounts.expiredText'), signIn('settings.accounts.signInAgain')));
      else el.appendChild(line(I18n.t('settings.accounts.outText'), signIn('settings.accounts.signIn')));
    }
    ctx.on('accounts', sync);
    sync();
    return { el, sync, stop() { clearInterval(tick); } };
  }

  // What the signed-in account may do in a channel, in words ('' when nobody is signed in).
  function mayDo(ctx, login) {
    const tw = (ctx.accounts && ctx.accounts.twitch) || {};
    if (tw.state !== 'in') return '';
    const of = Object.keys(tw.channels || {}).find(x => x.toLowerCase() === String(login).toLowerCase());
    const may = of && tw.channels[of];
    return !may ? '' : may.moderate ? I18n.t('settings.accounts.can.mod') : may.send ? I18n.t('settings.accounts.can.send') : I18n.t('settings.accounts.can.nothing');
  }

  window.TwitchSignIn = { create, mayDo };
})();
