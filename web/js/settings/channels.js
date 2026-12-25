// Settings page "Channels" (id "channels"): a card per platform with the channels that are read, how each of them is
// doing, a field for one more, and signing in where that is possible. The first steps show the same lists in a short form.
//
// Every channel is saved by itself when it is added or removed, so there is nothing to forget to save. The list that is
// sent is always made from the engine's newest one: another page may have changed it meanwhile.
//
// ChannelLists.create(ctx, short) → { el, sync(), flush() → Promise<bool>, stop() }
//   short    only the platforms with their channels and fields
//   flush()  adds what is typed and not added yet; false: that did not work
(function () {
  'use strict';
  const { h, icon } = Settings;
  const PLATFORMS = ['youtube', 'twitch', 'kick'];
  const VIDEOS = 'youtubeVideos';
  const STREAMS_SHOWN = 3;
  const t = (key, params) => I18n.t('settings.channels.' + key, params);
  const low = s => String(s || '').toLowerCase();

  const platformOf = key => (key === VIDEOS ? 'youtube' : key);
  const isRoute = s => s.key === 'app:route' || s.key === 'app:proxy';
  const kindOf = s => (!s || s.state === 'connecting' ? '' : s.state === 'ok' ? 'ok' : s.state === 'error' ? 'danger' : 'warn');

  // What was typed, without the parts of an address that say nothing.
  const brief = typed => String(typed).replace(/^https?:\/\/(www\.|m\.)?/i, '').replace(/^(youtube\.com|twitch\.tv|kick\.com)\//i, '').replace(/\/$/, '') || String(typed);
  // The last part of what was typed: a name, "@name", a channel or broadcast id.
  function tail(typed) {
    const text = String(typed || '').trim().replace(/[?#].*$/, m => { const v = /[?&]v=([\w-]{11})/.exec(m); return v ? '/' + v[1] : ''; });
    const parts = text.split('/').filter(Boolean);
    const last = parts[parts.length - 1] || '';
    return low(/^(live|streams|videos|featured|about)$/i.test(last) && parts.length > 1 ? parts[parts.length - 2] : last);
  }
  // How a channel is doing: the engine names its states after what it understood from the typed text.
  function stateOf(list, key, typed) {
    const p = platformOf(key);
    const mine = list.filter(s => s.platform === p && !isRoute(s));
    const name = tail(typed);
    const bare = name.replace(/^@/, '');
    const ends = [':' + name, '/' + name, ':' + bare, '/@' + bare, ':' + bare.replace(/_/g, '-')];
    return mine.find(s => s.key === 'bad:' + p + ':' + typed) || mine.find(s => { const k = low(s.key); return ends.some(e => k.endsWith(e)); }) || null;
  }

  function create(ctx, short) {
    const syncs = [];
    const lists = [];
    let over = false;
    let sign = null;
    const have = key => (ctx.config && ctx.config[key]) || [];

    async function change(key, make, said) {
      const fresh = await Api.get('/api/config');
      const now = fresh && Array.isArray(fresh[key]) ? fresh[key] : have(key);
      const r = await ctx.setConfig({ [key]: make(now.slice()) });
      if (!r || r.ok === false) return false;
      if (r.warn) ctx.toast(r.warn, { kind: 'info', duration: 9000 });
      else if (said) said(now);
      return true;
    }
    function remove(key, typed) {
      return change(key, list => list.filter(x => x !== typed), before => ctx.toast(t('removed', { value: brief(typed) }), { kind: 'ok',
        action: { label: t('back'), run: () => change(key, () => before) } }));
    }

    // ---------- one channel ----------
    function row(key, typed) {
      const name = h('span.st-chan-name.ellipsis', { title: typed });
      const text = h('span.st-chan-state');
      const dot = h('span.st-dot', { 'aria-hidden': 'true' });
      const more = h('div.st-chan-more');
      const off = h('button.btn.icon.small.ghost', { type: 'button', title: I18n.t('common.remove'), 'aria-label': t('removeOne', { value: brief(typed) }), on: { click: () => remove(key, typed) } }, icon('close', 16));
      const el = h('li.st-chan', [h('div.st-chan-row', [dot, h('div.grow.st-chan-text', [name, text]), off]), more]);
      let drawn = '';
      return { el, sync() {
        const s = stateOf(ctx.statuses, key, typed);
        const may = !short && key === 'twitch' && s && s.state !== 'error' ? window.TwitchSignIn.mayDo(ctx, tail(typed)) : '';
        const now = JSON.stringify([s, may, I18n.lang]);
        if (now === drawn) return;
        drawn = now;
        dot.className = 'st-dot ' + kindOf(s);
        name.textContent = (s && s.channel) || brief(typed);
        text.textContent = [s ? s.text : I18n.t('common.state.connecting'), may].filter(Boolean).join(' · ');
        text.classList.toggle('danger', kindOf(s) === 'danger');
        more.textContent = '';
        if (s && s.detail) more.appendChild(h('p.hint', { text: s.detail }));
        const streams = (s && s.streams) || [];
        for (const one of streams.slice(0, STREAMS_SHOWN)) {
          const safe = /^https?:\/\//i.test(String(one.url || '')); // a link from the engine: web addresses only
          const note = one.state === 'ok' ? (one.upcoming ? t('upcoming') : '') : one.text;
          more.appendChild(h('div.st-chan-stream', [icon(one.upcoming ? 'clock' : 'play', 14),
            h('a.ellipsis', { href: safe ? one.url : '#', target: '_blank', rel: 'noopener noreferrer', text: one.title || one.url || '' }), note ? h('span.hint', { text: note }) : null]));
        }
        if (streams.length > STREAMS_SHOWN) more.appendChild(h('p.hint', { text: I18n.n('settings.channels.moreStreams', streams.length - STREAMS_SHOWN) }));
        more.hidden = !more.firstChild;
      } };
    }

    // ---------- the channels of one list and the field for one more ----------
    function list(key, words) {
      const rows = new Map();
      const box = h('ul.st-chans');
      const label = t(words.add);
      const input = h('input.input', { type: 'text', name: key, autocomplete: 'off', spellcheck: 'false', placeholder: t(words.placeholder),
        'aria-label': Icons.platformName(platformOf(key)) + ': ' + label });
      const add = h('button.btn', { type: 'submit', i18n: 'common.add' });
      const form = h('form.st-inline-form', [input, add]);
      const open = h('button.btn.small.ghost.st-chan-add', { type: 'button', on: { click: () => { asked = true; sync(); input.focus(); } } }, [icon('plus', 16), h('span', { text: label })]);
      let asked = false;
      let saving = null;
      function send() {
        const typed = Settings.splitChannels(input.value);
        if (saving) return saving;
        if (!typed.length) return Promise.resolve(true);
        add.classList.add('busy');
        saving = change(key, now => {
          const there = new Set(now.map(low));
          return now.concat(typed.filter(x => !there.has(low(x)) && there.add(low(x))));
        }).then(ok => {
          saving = null;
          add.classList.remove('busy');
          if (ok && !over) { input.value = ''; asked = false; sync(); }
          return ok;
        });
        return saving;
      }
      form.addEventListener('submit', e => { e.preventDefault(); send(); });
      // Typed and gone on to something else: the channel was meant to be added.
      input.addEventListener('blur', e => {
        if (form.contains(e.relatedTarget)) return;
        if (input.value.trim()) send();
        else if (asked) { asked = false; sync(); }
      });
      const paint = () => add.classList.toggle('primary', !!input.value.trim());
      input.addEventListener('input', paint);
      function sync() {
        const now = have(key);
        for (const [typed, r] of rows) if (!now.includes(typed)) { r.el.remove(); rows.delete(typed); }
        for (const typed of now) if (!rows.has(typed)) { const r = row(key, typed); rows.set(typed, r); box.appendChild(r.el); }
        for (const r of rows.values()) r.sync();
        box.hidden = !now.length;
        form.hidden = !!now.length && !asked && !input.value;
        open.hidden = !form.hidden;
        paint();
      }
      const it = { el: h('div.st-chan-list', [box, form, open]), sync, send, input, get empty() { return !have(key).length; } };
      lists.push(it);
      syncs.push(sync);
      return it;
    }

    // ---------- a platform ----------
    function card(p) {
      const channels = list(p, { add: 'addMore', placeholder: 'ph.' + p });
      if (short) return h('div.st-chan-short', { role: 'group', 'aria-label': Icons.platformName(p) }, [Icons.platform(p, { size: 24, label: false }), channels.el]);
      const foot = p === 'youtube' ? youtubeFoot(channels) : [];
      if (p === 'twitch') { sign = window.TwitchSignIn.create(ctx); foot.push(sign.el); }
      return h('section.card.st-chan-card', { 'aria-label': Icons.platformName(p) }, [
        h('div.st-chan-head', [Icons.platform(p, { size: 22, label: false }), h('h2.grow', { text: Icons.platformName(p) }), p === 'youtube' ? findNow(channels) : null]),
        channels.el,
        ...foot,
      ]);
    }
    // Looks for a stream at once instead of at the next check.
    function findNow(channels) {
      const find = h('button.btn.small.ghost', { type: 'button', title: t('refreshHint') }, [icon('refresh', 16), h('span', { text: t('refresh') })]);
      find.addEventListener('click', async () => {
        find.disabled = true;
        const r = await Api.post('/api/refresh', {});
        setTimeout(() => { find.disabled = false; }, 3000);
        if (r && r.ok !== false) ctx.toast(t('refreshing'), { kind: 'info' });
        else ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });
      });
      syncs.push(() => { find.hidden = channels.empty; });
      return find;
    }
    function youtubeFoot(channels) {
      // The way to YouTube, when it is not a straight one.
      const route = h('div.notice.warn', { hidden: true });
      const auto = h('p.hint', { text: t('ytAuto') });
      // Broadcasts nobody can find: those shown only to people with the link.
      const videos = list(VIDEOS, { add: 'addVideo', placeholder: 'ph.videos' });
      const more = h('details.group.st-more', [h('summary', h('span', { text: t('videos') })), h('div.group-body', [h('p.hint', { text: t('videosHint') }), videos.el])]);
      more.open = have(VIDEOS).length > 0;
      syncs.push(() => {
        const s = ctx.statuses.find(x => isRoute(x) && x.state !== 'ok');
        route.hidden = !s || channels.empty;
        route.textContent = '';
        if (s) route.append(icon('alert', 18), h('div.grow', [h('span.title', { text: s.text }), s.detail ? h('span.hint', { text: s.detail }) : null,
          h('button.link', { type: 'button', text: t('routeMore'), on: { click: () => ctx.go('program') } })]));
        auto.hidden = channels.empty || ctx.statuses.some(x => x.platform === 'youtube' && !isRoute(x) && x.state === 'ok');
        more.hidden = channels.empty && videos.empty;
      });
      return [route, auto, more];
    }

    const el = h(short ? 'div.st-chan-shorts' : 'div.st-chan-cards', PLATFORMS.map(card));
    const sync = () => { if (!over) syncs.forEach(f => f()); };
    for (const name of ['status', 'config', 'accounts']) ctx.on(name, sync);
    sync();
    return {
      el, sync,
      get empty() { return lists.every(x => x.empty); },
      first: () => lists[0].input,
      async flush() { for (const x of lists) if (!(await x.send())) return false; return true; },
      stop() { over = true; if (sign) sign.stop(); },
    };
  }

  window.ChannelLists = { create };

  let page = null;
  Settings.register({
    id: 'channels',
    icon: 'link',
    css: false,
    mount(el, ctx) {
      page = create(ctx, false);
      el.append(page.el, h('p.hint.st-chan-only', [icon('info', 16), h('span', { text: t('only') })]));
      if (page.empty && !ctx.embedded) page.first().focus(); // the first one to fill in is ready to be typed into
    },
    unmount() { if (page) page.stop(); page = null; },
  });
})();
