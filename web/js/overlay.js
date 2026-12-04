// The chat as viewers see it (an OBS browser source). Everything about messages lives in
// js/chat-core.js; this file only connects the page.
//
// Address (the design notes ("api-v2", kept outside this repository), "Pages"):
//   view=<id>     an OBS source; the engine knows which style it uses
//   style=<id>    use that style (other software, previews)
//   preview=1     a preview inside the settings page: shows sample messages while the chat is empty,
//                 the "no connection" sign, and accepts a look draft from its parent:
//                 parent.postMessage → window: { type: "look", look }   (same origin only)
//                 and tells the parent { type: "overlay-ready" } after the first `init`.
//   pid=<id>      preview page id (test messages for this preview only)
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
  let deskZoom = 0;
  function lookNow() {
    const base = Object.assign({}, serverLook);
    if (draft) Object.assign(base, draft);
    if (deskZoom) base.zoom = deskZoom; // the window on top of the screen has a text size of its own
    return Object.assign(base, overrides);
  }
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

  // ---------------------------------------------------------------- on top of the screen
  // desk=1: this page is shown by the "chat on top of the screen" window (crates/overlay), not by
  // an OBS source. Normally every click goes through that window. While it is being arranged
  // ("edit", switched from the settings or here), the page draws a frame with a bar to drag it by
  // and handles to resize it, and tells the window what the mouse does:
  // window.ipc.postMessage('edit:1' | 'edit:0' | 'drag' | 'resize:<n|s|e|w|ne|nw|se|sw>').
  if (q.get('desk') === '1') {
    await I18n.load(['common', 'chat']);
    const tell = m => { try { window.ipc.postMessage(m); } catch (e) { /* opened in a browser: nothing to tell */ } };
    const ui = document.createElement('div');
    ui.className = 'desk-ui';
    const bar = document.createElement('div');
    bar.className = 'desk-bar';
    const hint = document.createElement('span');
    hint.textContent = I18n.t('chat.desk.hint');
    const done = document.createElement('button');
    done.type = 'button';
    done.className = 'desk-done';
    done.textContent = I18n.t('common.done');
    bar.append(hint, done);
    ui.appendChild(bar);
    for (const dir of ['n', 's', 'e', 'w', 'ne', 'nw', 'se', 'sw']) {
      const hdl = document.createElement('div');
      hdl.className = 'desk-h desk-h-' + dir;
      hdl.addEventListener('mousedown', e => { if (e.button === 0) { e.preventDefault(); tell('resize:' + dir); } });
      ui.appendChild(hdl);
    }
    document.body.appendChild(ui);
    let editing = false;
    const setEdit = on => {
      if (on === editing) return;
      editing = on;
      document.documentElement.classList.toggle('desk-editing', on);
      tell(on ? 'edit:1' : 'edit:0');
    };
    const finish = () => Api.post('/api/desk', { edit: false }).then(r => { if (!r || r.ok === false) setEdit(false); });
    bar.addEventListener('mousedown', e => { if (e.button === 0 && e.target !== done) { e.preventDefault(); tell('drag'); } });
    done.addEventListener('click', finish);
    window.addEventListener('keydown', e => { if (editing && (e.key === 'Enter' || e.key === 'Escape')) { e.preventDefault(); finish(); } });
    // (set before Api.events below: only the handlers that exist then are subscribed)
    const follow = d => {
      if (!d) return;
      const z = Number(d.zoom);
      if (z > 0 && z !== deskZoom) { deskZoom = z; chat.setLook(lookNow()); }
      setEdit(!!d.edit);
    };
    handlers.desk = follow;
    // The engine is gone (OBS closed): nothing to arrange, clicks go through again.
    const closed = handlers.$close;
    handlers.$close = () => { setEdit(false); if (closed) closed(); };
    Api.get('/api/desk').then(follow);
  }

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
