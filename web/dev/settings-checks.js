// Dev only: behaviour checks of the settings, the first run and the channels page above all, run inside the dock page of
// the mock engine at the width of a dock:
//   node web/dev/shot.mjs --url "http://127.0.0.1:8100/dock?scenario=empty&firstrun=1&lang=en" --width 350 --out x.png --eval "$(cat web/dev/settings-checks.js)"
// Returns { failed: [...], passed: n, skipped: [...] }. It starts the mock over by itself (scenario "empty"). The checks of
// the picture in "Chat on stream" need a mock with a real engine behind it (--engine <port>), they are skipped without.
(async () => {
  const wait = ms => new Promise(r => setTimeout(r, ms));
  const until = async (fn, ms) => { for (let t = 0; t < (ms || 15000); t += 50) { try { const v = fn(); if (v) return v; } catch (e) { /* not there yet */ } await wait(50); } return null; };
  const failed = [], skipped = [];
  let passed = 0;
  const check = (name, ok, detail) => { if (ok) passed++; else failed.push(name + (detail ? ' :: ' + detail : '')); };
  const post = (path, body) => fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }).then(r => r.json());
  const config = () => fetch('/api/config').then(r => r.json());

  const frame = () => document.querySelector('iframe.settings-frame');
  const $ = sel => frame().contentDocument.querySelector(sel);
  const text = sel => { const el = $(sel); return el ? el.textContent : ''; };
  const doc = () => frame().contentDocument, win = () => frame().contentWindow;
  const field = name => $('#firstrun input[name="' + name + '"], [data-section="channels"] input[name="' + name + '"]');
  const type = (el, value) => { el.focus(); el.value = value; el.dispatchEvent(new (win().Event)('input', { bubbles: true })); };
  const enter = el => el.form.requestSubmit();
  const next = () => $('.st-fr-foot > .btn:last-child').click();
  const step = () => doc().querySelectorAll('.st-fr-progress i.on').length;
  const at = n => until(() => step() === n && !$('.st-fr-foot .busy'), 5000);
  const layerOpen = () => !document.getElementById('settings').hidden;
  const rows = () => Array.from(doc().querySelectorAll('.st-chan')).map(li => li.querySelector('.st-chan-name').textContent);
  const go = async (id, sel) => { win().location.hash = id; return until(() => $('[data-section="' + id + '"] ' + sel)); };
  const arrow = el => { el.focus(); el.dispatchEvent(new (win().KeyboardEvent)('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true })); };
  const toast = () => text('.toast.show .toast-text');

  // The settings page in the dock, new. `how`: switches of the mock, and where to begin.
  function open(how) {
    if (frame()) frame().remove();
    const f = document.createElement('iframe');
    f.className = 'settings-frame';
    f.src = '/settings?scenario=empty&embedded=1&lang=' + (document.documentElement.lang || 'en') + how;
    const layer = document.getElementById('settings');
    layer.hidden = false;
    layer.appendChild(f);
    return f;
  }
  // Every part starts as a new user: no channels, the first steps ahead, a fresh settings page.
  async function fresh() {
    if (frame()) frame().remove();
    await post('/api/config', { youtube: [], youtubeVideos: [], twitch: [], kick: [] });
    await post('/api/app', { firstRunDone: false });
    await wait(1400); // the mock's statuses settle
    const f = open('&firstrun=1');
    await until(() => field('twitch'));
    return f;
  }

  async function picture() {
    const CHATS = '/api/chat-sources?firstrun=0&chats=1';
    const chat = (await fetch(CHATS).then(r => r.json())).sources[0];
    const said = [];
    const last = name => said.filter(m => m.do === name).pop() || {};
    const word = key => win().I18n.t('look.' + key);
    // The button of a part, on the sheet "Parts".
    const toPart = id => {
      const found = $('.lk-strip.many [data-nav="part.' + id + '"]');
      if (!found) { const sheet = $('.lk-sheets [data-nav="parts"]'); if (sheet && sheet.offsetParent) sheet.click(); }
      return found;
    };
    const tab = i => doc().querySelectorAll('.lk-main-tabs button')[i].click();
    const design = async () => (await until(() => last('draft').design)) || {};
    // Opens the page with one chat in OBS that has this style and size.
    async function show(style, width, height) {
      // The page before saves what was changed last while it goes away: that must not come after the new style.
      if (frame()) { frame().remove(); await wait(900); }
      await post(CHATS, { id: chat.id, style, width, height, zoom: 100 });
      localStorage.removeItem('look.page');
      open('&firstrun=0&chats=1');
      await until(() => $('[data-section]'));
      said.length = 0;
      const send = win().WebSocket.prototype.send;
      win().WebSocket.prototype.send = function (text) { try { said.push(JSON.parse(text)); } catch (e) { /* not for the engine */ } return send.call(this, text); };
      win().Element.prototype.setPointerCapture = () => {}; // there is no real mouse here
      await go('look', '[role=tab]');
      return until(() => $('.lk-stage.ready'), 6000);
    }
    const mouse = (el, type, x, y) => el.dispatchEvent(new (win().PointerEvent)(type, { bubbles: true, cancelable: true, button: 0, buttons: 1, pointerId: 1, clientX: x, clientY: y }));
    if (!await show('cards', 450, 700)) { skipped.push('the picture of the chat: no engine'); return; }

    // It goes on by itself, at the pace somebody wants.
    check('picture: samples come by themselves', !!(await until(() => last('stream').rate === 'calm')), JSON.stringify(last('stream')));
    $('.lk-pace').click();
    const paces = await until(() => { const l = doc().querySelectorAll('.menu .menu-item'); return l.length === 4 && l; });
    check('picture: four paces', !!paces);
    paces[2].click();
    check('picture: another pace', !!(await until(() => last('stream').rate === 'busy')));

    // A part is chosen: the chat stands still, its frame fits, a corner changes the setting that is meant.
    tab(1);
    const emote = await until(() => toPart('emote'));
    emote.click();
    check('picture: a chosen part has its frame', !!(await until(() => !$('.lk-mark.on').hidden, 9000)));
    check('picture: the chat stands still for it', last('hold').on === true);
    const alone = last('find').alone === true;
    const marked = await until(() => $('.lk-row.pulled .lk-label'));
    check('picture: the page says which emotes', !!marked && marked.textContent === text('.lk-mark.on > span'), text('.lk-mark.on > span'));
    const corner = $('.lk-corner.se'), r = corner.getBoundingClientRect(), c = $('.lk-canvas').getBoundingClientRect(), m = $('.lk-mark.on').getBoundingClientRect();
    check('picture: the frame is in the picture', m.left >= c.left - 6 && m.right <= c.right + 6 && m.top >= c.top - 6 && m.bottom <= c.bottom + 6);
    mouse(corner, 'pointerdown', r.left + 4, r.top + 4);
    for (let i = 1; i <= 6; i++) mouse(corner, 'pointermove', r.left + 4 + i * 3, r.top + 4 + i * 2);
    mouse(corner, 'pointerup', r.left + 22, r.top + 16);
    await wait(200);
    const sizes = ((await design()).card || {}).emote || {};
    check('picture: a corner changes the size of those', ('alone' in sizes || 'size' in sizes) && !(alone && 'size' in sizes), JSON.stringify(sizes));
    check('picture: and it still stands still', last('hold').on === true);
    const canvas = $('.lk-canvas');
    canvas.focus();
    canvas.dispatchEvent(new (win().KeyboardEvent)('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    check('picture: it goes on when nothing is chosen', !!(await until(() => last('hold').on === false, 4000)));

    // Each size of emotes brings one of its kind into the picture.
    const slider = async key => {
      const row = await until(() => Array.from(doc().querySelectorAll('.lk-panel .lk-row')).find(x => x.offsetParent && x.querySelector('input[type=range]') && x.querySelector('.lk-label').textContent === word(key)));
      const range = row.querySelector('input[type=range]');
      range.value = Number(range.value) + 5;
      range.dispatchEvent(new (win().Event)('input', { bubbles: true }));
      range.dispatchEvent(new (win().Event)('change', { bubbles: true }));
    };
    (await until(() => toPart('emote'))).click();
    for (const [key, only] of [['emoteWords', false], ['emoteAlone', true]]) {
      await slider(key);
      check('emotes: ' + key + ' looks for its own kind', !!(await until(() => last('find').alone === only, 3000)), JSON.stringify(last('find')));
      check('emotes: ' + key + ' brings one', !!(await until(() => !$('.lk-mark.on').hidden && text('.lk-mark.on > span') === word(key), 9000)), JSON.stringify(last('say')));
    }

    // A chosen part that is switched off is nowhere: the chat goes on, and with the part its frame is back.
    await show('plates', 450, 700);
    tab(1);
    (await until(() => toPart('avatar'))).click();
    check('gone: a part to switch off', !!(await until(() => last('hold').on === true && !$('.lk-mark.on').hidden, 9000)));
    $('.lk-panel input[type=checkbox]').click();
    check('gone: the chat goes on', !!(await until(() => last('hold').on === false && $('.lk-mark.on').hidden, 4000)));
    $('.lk-panel input[type=checkbox]').click();
    check('gone: the frame is back with the part', !!(await until(() => last('hold').on === true && !$('.lk-mark.on').hidden, 4000)));

    // Another style begins with its first page.
    const popups = (await fetch('/api/styles').then(r => r.json())).presets.find(x => x.id === 'popups').name;
    tab(0);
    (await until(() => Array.from(doc().querySelectorAll('.lk-style')).find(x => x.querySelector('.lk-style-foot').textContent.trim() === popups))).querySelector('.lk-style-pic').click();
    await wait(500);
    tab(1);
    check('another style: its first page', !!(await until(() => toPart('name'), 3000)));
    await show('cards', 450, 700);
    tab(1);

    // Heads of one's own.
    tab(1);
    (await until(() => toPart('avatar'))).click();
    const file = await until(() => $('.lk-heads') && $('.lk-heads').parentElement.querySelector('input[type=file]'));
    const png = Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='), x => x.charCodeAt(0));
    const files = new (win().DataTransfer)();
    files.items.add(new (win().File)([png], 'head.png', { type: 'image/png' }));
    file.files = files.files;
    file.dispatchEvent(new (win().Event)('change'));
    check('heads: one is added', !!(await until(() => $('.lk-one-head'), 5000)), toast());
    const avatar = async () => ((await design()).card || {}).avatar || {};
    await wait(200);
    check('heads: the engine knows', ((await avatar()).pictures || []).length === 1);
    $('.lk-one-head button').click();
    check('heads: and it goes again', !!(await until(() => !$('.lk-one-head'), 3000)));

    // A style that lives in the whole picture can be seen whole, and its chat gets the right shape and the old one back.
    await show('danmaku', 450, 700);
    const shape = await until(() => $('.lk-shape-hint').offsetParent && $('.lk-shape-hint .btn'));
    // Too small to be read as a whole, it begins with a part of it, larger; one press shows all of it.
    const wholeOf = () => { const c = $('.lk-canvas').getBoundingClientRect(), s = $('.lk-stage').getBoundingClientRect(); return c.width <= s.width + 1 && c.height <= s.height + 1; };
    check('whole: it begins with a part that can be read', !!(await until(() => $('.lk-whole').offsetParent && !wholeOf(), 3000)));
    $('.lk-whole').click();
    await until(wholeOf, 3000);
    const pic = $('.lk-canvas').getBoundingClientRect(), stage = $('.lk-stage').getBoundingClientRect();
    check('whole: in the shape of the chat in OBS', Math.abs(pic.width / pic.height - 450 / 700) < 0.02, pic.width + 'x' + pic.height);
    check('whole: nothing is cut off', pic.width <= stage.width + 1 && pic.height <= stage.height + 1);
    check('shape: it is offered', !!shape);
    const size = async () => { const s = (await fetch(CHATS).then(x => x.json())).sources[0]; return s.width + 'x' + s.height; };
    if (shape) {
      shape.click();
      check('shape: one press fits the chat', !!(await until(() => $('.lk-canvas').getBoundingClientRect().width > pic.width * 1.5, 4000)) && (await size()) !== '450x700', await size());
      await wait(300);
      $('.lk-shape-hint .btn').click();
      await wait(600);
      check('shape: and one more gives the old size back', (await size()) === '450x700', await size());
    }
    await show('cards', 450, 700);
    check('shape: nothing of it where the chat is fine', $('.lk-shape-hint').hidden);

    // Only emotes: they come first, and nothing about messages is there.
    await show('emote-rain', 450, 700);
    tab(1);
    await until(() => $('.lk-panel .lk-row'));
    const labels = Array.from(doc().querySelectorAll('.lk-panel .lk-row, .lk-panel .lk-go')).filter(x => x.offsetParent).map(x => (x.querySelector('.lk-label') || x).textContent);
    check('emotes only: enough of them come by themselves', last('stream').rate === 'busy', JSON.stringify(last('stream')));
    check('emotes only: nothing about messages', labels.length > 0 && !['font', 'boxDensity', 'part.name', 'part.text'].some(key => labels.includes(word(key))), labels.join('|'));
    check('no sideways scrolling', doc().documentElement.scrollWidth <= win().innerWidth);
    localStorage.removeItem('look.page');
    await post(CHATS, { id: chat.id, style: chat.style || '', width: chat.width, height: chat.height, zoom: chat.zoom });
  }

  try {
  // 1. the whole way through the dock's own button: a nick, a look, the scene, the end; the channel is kept
  {
    await post('/api/config', { youtube: [], youtubeVideos: [], twitch: [], kick: [] });
    await post('/api/app', { firstRunDone: false });
    const begin = await until(() => document.querySelector('#empty .btn.primary'));
    check('steps: the empty dock offers them', !!begin);
    if (!begin) throw new Error('no first steps');
    begin.click();
    await until(() => field('twitch'));
    check('steps: nothing opens behind them', !$('[data-section]'), text('#content'));
    type(field('twitch'), 'mystreamer');
    next();
    check('steps: on to the second', !!(await at(2)));
    check('steps: the channel is saved on the way', (await config()).twitch.join() === 'mystreamer');
    const looks = await until(() => { const l = doc().querySelectorAll('.st-fr-look'); return l.length ? l : null; });
    check('steps: looks to choose from', !!looks && looks.length >= 4, looks && looks.length);
    const other = Array.from(looks).find(b => b.getAttribute('aria-checked') !== 'true');
    other.click();
    check('steps: one press takes a look', !!(await until(() => other.getAttribute('aria-checked') === 'true', 3000)));
    check('steps: and it is the one new chats get', !!(await until(async () => (await fetch('/api/styles').then(r => r.json())).defaultStyle === other.dataset.id, 3000)));
    next(); check('steps: on to the scene', !!(await at(3)));
    next(); check('steps: on to the last', !!(await at(4)));
    next();
    check('steps: the end is the chat', !!(await until(() => !layerOpen())));

    document.getElementById('btn-settings').click();
    await go('channels', '.st-chan');
    check('channels: the page shows the nick', rows().join() === 'mystreamer', rows().join());
    const esc = () => win().dispatchEvent(new (win().KeyboardEvent)('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    esc();
    check('back: Esc leads to the first page', !!(await until(() => $('[data-section="home"]'), 3000)) && layerOpen());
    esc();
    check('back: and from there to the chat, without questions', !!(await until(() => !layerOpen(), 3000)) && !$('dialog[open]'));
    check('channels: the nick is still saved', (await config()).twitch.join() === 'mystreamer');
  }

  // 2. a channel is saved by itself, together with what another page saved meanwhile
  {
    document.getElementById('btn-settings').click();
    await go('channels', '.st-chan');
    type(field('kick'), 'mykick');
    await post('/api/config', { twitch: ['mystreamer', 'second'] }); // another page
    check('channels: a list follows', !!(await until(() => rows().includes('second'))));
    check('channels: what is being typed stays', field('kick').value === 'mykick');
    await post('/api/config', { kick: ['theirs'] });
    enter(field('kick'));
    await until(() => rows().includes('mykick'));
    check('channels: added to the newest list', (await config()).kick.join() === 'theirs,mykick', (await config()).kick.join());

    const cross = Array.from(doc().querySelectorAll('.st-chan')).find(li => li.textContent.includes('second')).querySelector('button');
    cross.click();
    await until(() => !rows().includes('second'));
    check('channels: one press removes', (await config()).twitch.join() === 'mystreamer');
    const back = await until(() => $('.toast.show button'));
    if (back) back.click();
    check('channels: and one brings it back', !!back && !!(await until(() => rows().includes('second'), 4000)));

    // one name with a space is one entry; addresses may be separated by spaces and commas
    type(field('youtube'), 'Red Cat');
    enter(field('youtube'));
    check('names: the page says that a title is wrong', !!(await until(() => $('.st-chan .st-dot.danger'))));
    check('names: a title is not cut in two', (await config()).youtube.join('|') === 'Red Cat', (await config()).youtube.join('|'));
    $('.st-chan-list .st-chan-add').click();
    type(field('youtube'), '@one https://youtube.com/@two, @three');
    field('youtube').blur(); // gone on to something else: it was meant to be added
    await until(() => rows().includes('@three'));
    check('names: several addresses at once, and leaving the field adds them', (await config()).youtube.join('|') === 'Red Cat|@one|https://youtube.com/@two|@three', (await config()).youtube.join('|'));
  }

  // 3. "Skip" keeps what was typed
  {
    await fresh();
    type(field('twitch'), 'skipper');
    $('.st-fr-top > .btn').click();
    await until(() => $('#firstrun').hidden);
    check('skip: the typed channel is saved', (await config()).twitch.join() === 'skipper');
  }

  // 4. a wrong name: seen on the last step, one press leads back; and the end is where it can be corrected
  {
    await fresh();
    type(field('youtube'), 'Red Cat');
    next(); await at(2); next(); await at(3); next(); await at(4);
    const fix = await until(() => $('.st-fr-body .notice.warn .link'), 4000);
    check('wrong name: said on the last step', !!fix);
    if (fix) fix.click();
    check('wrong name: one press back to it', !!(await at(1)) && rows().join() === 'Red Cat', rows().join());
    next(); await at(2); next(); await at(3); next(); await at(4); next();
    await until(() => $('#firstrun').hidden);
    check('wrong name: ends on the channels page', !!(await until(() => $('[data-section="channels"] .st-dot.danger'))));
  }

  // 5. a copy of the settings brings the channels, so the steps go on
  {
    const f = await fresh();
    const input = $('#firstrun input[type="file"]');
    const w = f.contentWindow;
    let sent = '';
    w.Api.postRaw = async (path, file) => {
      sent = path + ' ' + file.name;
      await post('/api/config', { twitch: ['restored'] });
      return { ok: true, images: 0 };
    };
    const pick = new w.DataTransfer();
    pick.items.add(new w.File(['x'], 'copy.zip'));
    input.files = pick.files;
    input.dispatchEvent(new w.Event('change'));
    check('copy: loaded from step 1, on to step 2', !!(await at(2)) && sent === '/api/backup/import copy.zip', sent);
    $('.st-fr-foot > .btn').click();
    check('copy: its channel is on the list', !!(await until(() => step() === 1 && rows().join() === 'restored')), rows().join());
    $('.st-fr-top > .btn').click();
    await until(() => $('#firstrun').hidden);
  }

  // 6. the other pages: every one opens, choices by keyboard, names instead of codes, the clipboard
  {
    for (const [id, sel] of Object.entries({ filters: '#fxTest', replacements: 'button', antispam: '#fxSpamOn', commands: 'input', people: '*',
      desk: '*', dockprefs: '[role="radiogroup"]', mentions: '.fx-swatch', program: '#proxy', look: '.lk-gallery .lk-style' })) {
      check('page opens: ' + id, !!(await go(id, sel)));
      check('page fits: ' + id, doc().documentElement.scrollWidth <= win().innerWidth, doc().documentElement.scrollWidth);
    }
    for (const [old, now] of Object.entries({ accounts: 'channels', stream: 'look', styles: 'look', advanced: 'program', about: 'program', dock: 'dockprefs' })) {
      win().location.hash = old;
      check('an old address still works: ' + old, !!(await until(() => $('[data-section="' + now + '"]'), 3000)));
    }

    win().location.hash = 'order';
    check('the filters open on one of their tabs', !!(await until(() => ['filters', 'replacements', 'antispam', 'commands', 'mentions', 'people'].some(id => $('[data-section="' + id + '"]')), 3000)));

    const rep = await go('dockprefs', '[aria-labelledby="dockRepeatsT"]');
    if (rep) {
      const tabs = Array.from(rep.children).filter(b => b.tabIndex === 0);
      check('choice: one tab stop, on the chosen one', tabs.length === 1 && tabs[0].getAttribute('aria-checked') === 'true');
      const was = tabs[0].textContent;
      arrow(tabs[0]);
      check('choice: an arrow chooses', !!(await until(() => rep.querySelector('[aria-checked="true"]').textContent !== was, 2000)));
    } else check('choice: the repeats row is there', false);

    await go('mentions', '.fx-swatch');
    check('colours: named', Array.from(doc().querySelectorAll('.fx-swatch')).every(b => !/#/.test(b.getAttribute('aria-label') + b.title)));

    // a browser that refuses the clipboard: the old way is tried, and its failure is told
    win().navigator.clipboard.writeText = () => Promise.reject(new Error('refused'));
    let tried = 0;
    doc().execCommand = () => { tried++; return true; };
    check('copy: the second way', await win().Api.copyText('abc') === true && tried === 1 && !$('textarea[style*="fixed"]'));
    doc().execCommand = () => false;
    check('copy: says when nothing worked', await win().Api.copyText('abc') === false);
  }

  // 7. what somebody typed on the page "Program" survives news about the channels
  {
    await go('program', '#seventvSet');
    const apply = sel => $(sel).parentElement.querySelector('.btn');
    type($('#seventvSet'), 'https://7tv.app/emote-sets/typed');
    $('#seventvSet').blur();
    type($('#proxy'), 'not a proxy');
    const send = win().Api.post;
    win().Api.post = (path, body) => path === '/api/config' ? Promise.resolve({ ok: false, error: 'refused' }) : send(path, body);
    apply('#proxy').click();
    await until(() => $('#proxy').getAttribute('aria-invalid') === 'true');
    win().Api.post = send;
    $('#proxy').blur();
    await post('/api/config', { kick: ['someone'], seventvSet: 'other-set' }); // another page
    await wait(2500);
    check('program: typed text stays when the settings move elsewhere', $('#seventvSet').value === 'https://7tv.app/emote-sets/typed' && !apply('#seventvSet').hidden, $('#seventvSet').value);
    check('program: a refused text stays with its reason', $('#proxy').value === 'not a proxy' && !$('#proxy-err').hidden && !apply('#proxy').hidden);
    type($('#seventvSet'), 'other-set');
    check('program: and the new saved value is known', apply('#seventvSet').hidden);
    $('#seventvSet').blur();
    await post('/api/config', { kick: [], seventvSet: 'third-set' });
    check('program: an untouched field follows', !!(await until(() => $('#seventvSet').value === 'third-set', 5000)), $('#seventvSet').value);
  }

  // 8. looks: a style and its colours by one press, a file that is no style, a style from a file, back again
  {
    await go('look', '[role=tab]');
    Array.from(doc().querySelectorAll('[data-section="look"] [role=tab]'))[0].click(); // it opens where it was left
    check('looks: the gallery is there', !!(await until(() => $('.lk-gallery .lk-style.on'))));
    const styles = () => fetch('/api/styles').then(r => r.json());
    const tile = Array.from(doc().querySelectorAll('.lk-style:not(.on)')).find(x => x.querySelectorAll('.lk-theme').length > 2);
    const name = tile.querySelector('.lk-style-foot span').textContent;
    tile.querySelector('.lk-style-pic').click();
    check('looks: one press uses a style', !!(await until(() => tile.classList.contains('on'), 4000)), name);
    const dot = tile.querySelectorAll('.lk-theme')[2];
    dot.click();
    check('looks: one press uses other colours', !!(await until(() => dot.getAttribute('aria-pressed') === 'true', 4000)));
    const load = body => {
      const f = Array.from(doc().querySelectorAll('body > input[type=file]')).find(x => /json/.test(x.accept)), d = new (win().DataTransfer)();
      d.items.add(new (win().File)([body], 'x.json'));
      f.files = d.files;
      f.dispatchEvent(new (win().Event)('change'));
    };
    const before = (await styles()).styles.length;
    load('no style at all');
    check('file: says that it is no style', !!(await until(() => toast(), 3000)));
    check('file: nothing was added', (await styles()).styles.length === before);
    await until(() => !$('.toast.show'), 9000);
    load(JSON.stringify({ name: 'From a file', design: { colors: { accent: '#ff8800' } } }));
    check('file: a style is added and used', !!(await until(() => Array.from(doc().querySelectorAll('[data-group="mine"] .lk-style.on')).some(x => /From a file/.test(x.textContent)), 5000)), toast());
    for (const s of (await styles()).styles) if (/^From a file/.test(s.name)) await post('/api/styles', { delete: s.id });
  }

  // 9. the picture of the chat on stream: it goes on by itself and stands still for whoever works on it
  await picture();
  } catch (e) { failed.push('stopped: ' + (e.stack || e)); }
  if (frame()) frame().remove();
  document.getElementById('settings').hidden = true;
  return { passed, failed, skipped };
})()
