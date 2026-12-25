// The chat as a page: the way of the first versions, for styles with CSS of the streamer's own, and for
// previews that send their changes with postMessage. js/overlay.js loads it when it is needed. Everything about
// messages lives in js/chat-core.js; this file only connects the page.
//
// In the address:
//   view=<id>     a source of OBS; the program knows its style
//   style=<id>    this style
//   preview=1     a preview inside the settings page: shows sample messages while the chat is empty,
//                 the "no connection" sign, and accepts a look draft from its parent:
//                 parent.postMessage → window: { type: "look", look }   (same origin only)
//                 and tells the parent { type: "overlay-ready" } after the first `init`.
//   pid=<id>      preview page id (test messages for this preview only)
//   page=1        this page is wanted whatever the style is
//   any look key  (theme=cards&size=28…) overrides the style for this page only.
(async function () {
  'use strict';

  const q = new URLSearchParams(location.search);
  const preview = q.get('preview') === '1';
  const overrides = Chat.lookFromQuery(q);

  await I18n.load(preview ? ['common', 'chat'] : ['chat']);

  const offline = document.getElementById('offline');
  const chat = Chat.create(document.getElementById('chat'), { mode: 'overlay', samples: preview });

  // The look: the style's look from the engine (with the global keys), a draft from the style
  // editor (previews), then the overrides from the address.
  let serverLook = {};
  let draft = null;
  const lookNow = () => Object.assign({}, serverLook, draft, overrides);
  chat.setLook(lookNow(), true);
  if (preview) chat.rerender(); // sample messages right away, before the engine answers

  const pid = preview ? (q.get('pid') || '').slice(0, 64) : Chat.pageId('o');
  const handlers = chat.handlers();
  let readySent = false;
  handlers.init = d => {
    // The engine was updated and this page is old: reload (and draw nothing more).
    if (Chat.checkBuild(d && d.build)) return;
    if (d && d.settings && typeof d.settings === 'object') serverLook = d.settings;
    offline.hidden = true;
    chat.init(d, { look: lookNow() });
    if (preview && !readySent && window.parent !== window) {
      readySent = true;
      window.parent.postMessage({ type: 'overlay-ready' }, location.origin);
    }
  };
  // This page's own look changed (its style, the style's contents, or a global key).
  handlers.settings = d => {
    if (!d || !d.settings || typeof d.settings !== 'object') return;
    serverLook = d.settings;
    // Without CSS the program draws the chat itself: from the beginning, please.
    const drawn = serverLook.design || !String(serverLook.css || '').trim();
    if (drawn && !preview && q.get('page') !== '1') { location.reload(); return; }
    chat.setLook(lookNow());
  };
  // The interface language changed: only the sample messages and the "×N" text depend on it.
  handlers.app = d => { if (d && d.lang) I18n.setLang(d.lang).then(() => chat.rerender()); };
  handlers.$open = () => { offline.hidden = true; };
  handlers.$close = () => {
    if (!preview) return; // nothing on stream: viewers must never see an error sign
    offline.textContent = I18n.t('common.offline');
    offline.hidden = false;
  };

  Api.events({
    kind: preview ? 'preview' : 'overlay',
    view: q.get('view') || '',
    style: q.get('style') || '',
    pid,
  }, handlers);

  if (preview) {
    // A look draft from the style editor: applied at once, never saved. Later `settings` events
    // only refresh the global keys while a draft is in use.
    window.addEventListener('message', e => {
      if (e.origin !== location.origin || e.source !== window.parent) return;
      const d = e.data;
      if (!d || d.type !== 'look' || !d.look || typeof d.look !== 'object') return;
      draft = d.look;
      chat.setLook(lookNow());
    });
  } else {
    Chat.reporter('overlay', pid);
  }
})();
