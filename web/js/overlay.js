// The chat in a page of its own, for other streaming software. The program draws it (js/stage-view.js), this page
// only shows the pictures. What is behind the page shines through.
//
// A style with CSS of the streamer's own cannot be drawn by the program. For such styles, and for the previews of
// older pages, js/overlay-page.js is loaded: the chat as a page, as in the first versions.
//
// In the address:
//   view=<id>     a source of OBS; the program knows its style
//   style=<id>    this style
//   p=twitch, nocmd=1, …   settings of the chat, for this page only
//   theme=cards&size=28, … a look in the words of the first versions, in place of the style
//   page=1        the page of the first versions, whatever the style is
//   preview=1     the same as a preview (see js/overlay-page.js)
(function () {
  'use strict';

  const WITHOUT_PICTURES = 5; // seconds until another way is tried
  const FORGET_AFTER = 10000; // ms

  const q = new URLSearchParams(location.search);
  const canvas = document.getElementById('stage');
  let view = null;

  function loadPage() {
    if (view) view.close();
    clearInterval(doubts);
    const chat = document.createElement('main');
    chat.id = 'chat';
    const sign = document.createElement('div');
    sign.id = 'offline';
    sign.className = 'chat-offline';
    sign.setAttribute('role', 'status');
    sign.hidden = true;
    canvas.replaceWith(chat, sign);
    const fonts = document.createElement('link');
    fonts.rel = 'stylesheet';
    fonts.href = '/css/fonts.css';
    document.head.appendChild(fonts);
    const css = document.createElement('link');
    css.rel = 'stylesheet';
    css.href = '/css/chat.css';
    // Nobody sees messages without their style.
    css.onload = css.onerror = () => {
      for (const name of ['i18n', 'icons', 'api', 'filters', 'chat-core', 'overlay-page']) {
        const script = document.createElement('script');
        script.src = '/js/' + name + '.js';
        script.async = false; // one after another
        document.body.appendChild(script);
      }
    };
    document.head.appendChild(css);
  }

  // The program was updated while this page stayed open. Once for every version: a page that is still an old one
  // after that would not get any newer.
  function renew(build) {
    const own = (document.querySelector('meta[name="build"]') || {}).content;
    if (!own || !build || own === build) return;
    try {
      if (sessionStorage.getItem('streamchat.renewed') === build) return;
      sessionStorage.setItem('streamchat.renewed', build);
    } catch (e) {
      return; // without a memory it could go on for ever
    }
    location.reload();
  }

  // This page has come from the program, but no picture does: somewhere on the way WebSockets do not get
  // through. The other page knows another way.
  let seconds = 0;
  let reached = false;
  const doubts = setInterval(() => {
    if (document.hidden) { seconds = 0; return; } // nothing was tried yet
    if (++seconds < WITHOUT_PICTURES) return;
    clearInterval(doubts);
    fetch('/api/app').then(answer => { if (answer.ok && !reached) loadPage(); }, () => {});
  }, 1000);

  if (q.get('preview') === '1' || q.get('page') === '1') {
    loadPage();
    return;
  }

  const options = {};
  for (const [key, value] of q) if (!['view', 'style'].includes(key)) options[key] = value;
  const style = q.get('style');
  let forget = 0;

  view = window.StageView.create(canvas, {
    kind: 'overlay',
    view: q.get('view') || (style ? 'style:' + style : undefined),
    options,
    on: {
      ready() {
        reached = true;
        clearInterval(doubts);
        clearTimeout(forget);
      },
      hello: about => renew(about.build),
      page: loadPage,
      // Viewers never see an error. A chat that stands still is not left there either.
      offline() {
        forget = setTimeout(() => { canvas.width = canvas.height = 0; }, FORGET_AFTER);
      },
    },
  });
})();
