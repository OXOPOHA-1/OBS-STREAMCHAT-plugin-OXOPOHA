// The own chat with people who are not there: the picture above the settings of the panel (js/settings/dockprefs.js),
// drawn by the page itself (/dock?sample=1 in a frame), so it cannot differ from what the panel will look like.
//
// The settings page sends what to show, also what is being chosen at this moment and not saved yet:
//   { type: 'dock-sample', dock: prefs.dock, several }   and  { type: 'dock-sample', style: true } when a style has changed
// It gets { type: 'dock-sample-ready' } when there is somebody to send it to.
(function () {
  'use strict';

  const ME = 'Macksos';
  // [platform, name, colour, role, event, words, emote]
  const PEOPLE = [
    ['twitch', 'ileacoool', '#1e90ff', '', '', 'hello'],
    ['youtube', 'Валя в Астрале', '#ff8fab', '', '', 'game'],
    ['twitch', ME, '#ff7a45', 'broadcaster', '', 'answer'],
    ['twitch', 'SoyGameMaestro', '#b48cff', 'subscriber', 'sub', 'months'],
    ['kick', 'Ice_Finger', '#53fc18', '', '', 'mention'],
    ['twitch', 'OXOPOHA', '#ffb648', 'moderator', '', 'rules'],
    ['youtube', 'Kaktoos_', '#4adbc8', '', 'superchat', 'gift'],
    ['youtube', 'СЕРЁЖА МИЧУРИН', '#8ab4ff', '', '', 'joy', 'murWow'],
  ];

  function start(o) {
    const t = key => I18n.t('dock.sample.' + key, { name: ME });
    const at = Date.now();
    const messages = () => PEOPLE.map(([platform, name, color, role, event, words, emote], i) => ({
      id: 'sample:' + i, sample: true, ts: at - (PEOPLE.length - i) * 40000, platform, channel: 'sample',
      user: { id: String(i + 1), name, color, badges: role ? [{ type: role, title: '' }] : [] },
      event: event ? { type: event, label: t(event), color: event === 'superchat' ? '#ffca28' : undefined } : undefined,
      parts: [{ t: 'text', v: t(words) }].concat(emote ? [{ t: 'text', v: ' ' }, { t: 'emote', name: emote, url: '/sample/' + emote + '.webp' }] : []),
    }));
    document.documentElement.classList.add('dock-sample');
    o.handlers.init({ history: messages(), me: [ME], dock: Theme.first, filters: { highlight: { enabled: true, words: [], users: [] } } });
    window.addEventListener('message', e => {
      if (e.origin !== location.origin || e.source !== window.parent || !e.data || e.data.type !== 'dock-sample') return;
      // Of these people three platforms are there: whether that is so for the streamer, the settings page knows.
      if (e.data.dock) o.handlers.dock({ dock: Object.assign({ platforms: !!e.data.several }, e.data.dock) });
      if (e.data.style) o.styleChanged();
    });
    window.parent.postMessage({ type: 'dock-sample-ready' }, location.origin);
  }

  window.DockSample = { start };
})();
