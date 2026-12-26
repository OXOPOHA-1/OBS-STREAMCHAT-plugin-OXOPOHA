#!/usr/bin/env node
// Dev only: behaviour checks of the own chat (/dock) with real mouse and keyboard events over the
// DevTools protocol. Needs the mock engine and a browser with an open debug port:
//   node web/dev/mock-server.mjs --port 8100 --scenario empty --ignore-stdin
//   msedge --headless=new --remote-debugging-port=9333 --user-data-dir=<empty dir> --inprivate about:blank
//   node web/dev/dock-checks.mjs [--url http://127.0.0.1:8100] [--debug 9333] [--only <part of a name>]
//     [--part 1/3]     every third check, to run the rest side by side (each with a mock engine and a browser of its own)
//     [--style <id>]   everything once more with messages in that style, as on stream
// Messages are fed through window.DockDebug (?debug=1), requests are recorded instead of sent.
const opt = (name, def) => { const i = process.argv.indexOf(name); return i > 0 ? process.argv[i + 1] : def; };
const URL0 = opt('--url', 'http://127.0.0.1:8100');
const DEBUG = 'http://127.0.0.1:' + opt('--debug', '9333');
const ONLY = opt('--only', '');
const [PART, PARTS] = opt('--part', '1/1').split('/').map(Number);
const STYLE = opt('--style', '');
const DOCK = JSON.stringify(Object.assign({ showFeatured: false }, STYLE ? { look: 'stream' } : null));
const sleep = ms => new Promise(r => setTimeout(r, ms));
const failed = [];
let passed = 0;
let count = 0;
const check = (name, ok, detail) => { if (ok) passed++; else failed.push(name + (detail === undefined ? '' : ' :: ' + detail)); };

// Runs in the page: helpers for the checks.
const LAB = `(() => {
  const D = DockDebug, list = D.chat.list;
  let n = 0;
  const L = window.L = {
    posts: [], delay: 0, answer: {}, list,
    msg(text, x) {
      n++;
      const o = Object.assign({ id: 'x' + n, ts: Date.now(), platform: 'twitch', channel: 'lab',
        user: { id: String(1000 + n), name: 'user' + n, color: '#7aa2ff', badges: [] }, parts: [{ t: 'text', v: text || 'message number ' + n }] }, x || {});
      D.handlers.msg(o);
      return o.id;
    },
    fill(k, x) { for (let i = 0; i < k; i++) L.msg('', x); },
    row: id => D.chat.row(id),
    top: id => { const r = D.chat.row(id); return r ? r.getBoundingClientRect().top : null; },
    fromEnd: () => Math.round(list.scrollHeight - list.scrollTop - list.clientHeight),
    at(x, y) { const e = document.elementFromPoint(x, y); const r = e && e.closest('.msg'); return r ? r.dataset.id : ''; },
    // the centre of an element
    mid(sel) { const e = typeof sel === 'string' ? document.querySelector(sel) : sel; if (!e) return null; const r = e.getBoundingClientRect(); return r.width ? [r.left + r.width / 2, r.top + r.height / 2] : null; },
    // The greatest movement of an element on any painted frame while fn runs (0: not one pixel).
    // Looked at right after each frame: the page corrects its rows before the browser paints.
    async still(el, fn, ms) {
      const get = typeof el === 'string' ? () => L.row(el) : () => el;
      const at = () => { const e = get(); if (!e || !e.isConnected) return [1e6, 1e6]; const r = e.getBoundingClientRect(); return [r.left, r.top]; };
      const p0 = at(); let worst = 0, run = true;
      const ch = new MessageChannel();
      const look = () => { const p = at(); worst = Math.max(worst, Math.abs(p[0] - p0[0]), Math.abs(p[1] - p0[1])); };
      ch.port1.onmessage = look;
      const frame = () => { ch.port2.postMessage(0); if (run) requestAnimationFrame(frame); };
      requestAnimationFrame(frame);
      await fn();
      await new Promise(r => setTimeout(r, ms || 100));
      run = false; look();
      return worst;
    },
  };
  Api.post = (path, body) => { if (path !== '/api/client-report') L.posts.push({ path, body }); return new Promise(r => setTimeout(() => r(L.answer[path] || { ok: true }), L.delay)); };
  D.handlers.status({ key: 'twitch:lab', platform: 'twitch', channel: 'lab', state: 'ok', text: 'ok', updated: Date.now() });
  D.handlers.accounts({ twitch: { state: 'in', available: true, login: 'lab', channels: { lab: { send: true, moderate: true } } } });
  D.handlers.me({ me: ['lab'] });
  D.handlers.dock({ dock: ${DOCK} });
})()`;

// The engine, as another page would talk to it.
const post = async (path, body) => (await fetch(URL0 + path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })).json();
const CHAT = (await (await fetch(URL0 + '/api/chat-sources')).json()).sources[0];
const wear = style => post('/api/chat-sources', { id: CHAT.id, style });
if (STYLE) await wear(STYLE);

async function page(o) {
  const w = (o && o.w) || 360, h = (o && o.h) || 700;
  const t = await (await fetch(DEBUG + '/json/new?about:blank', { method: 'PUT' })).json();
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
  let id = 0;
  const wait = new Map();
  ws.onmessage = e => {
    const m = JSON.parse(e.data);
    if (m.id && wait.has(m.id)) { const [ok, no] = wait.get(m.id); wait.delete(m.id); m.error ? no(new Error(m.error.message)) : ok(m.result); }
    if (m.method === 'Runtime.exceptionThrown') check('no exception in the page', false, m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text);
  };
  const cmd = (method, params) => new Promise((ok, no) => { wait.set(++id, [ok, no]); ws.send(JSON.stringify({ id, method, params: params || {} })); });
  const ev = async js => {
    const r = await cmd('Runtime.evaluate', { expression: js, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(js.slice(0, 80) + ': ' + (r.exceptionDetails.exception?.description || r.exceptionDetails.text));
    return r.result.value;
  };
  await cmd('Page.enable'); await cmd('Runtime.enable'); await cmd('Page.bringToFront');
  await cmd('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile: false });
  await cmd('Emulation.setFocusEmulationEnabled', { enabled: true });
  // What an earlier check wrote and did not send is kept for the next dock.
  await cmd('Page.addScriptToEvaluateOnNewDocument', { source: `if (!sessionStorage.draftGone) { localStorage.removeItem('streamchat.draft'); sessionStorage.draftGone = 1; }` });
  await cmd('Page.navigate', { url: URL0 + '/dock?scenario=empty&debug=1&lang=' + ((o && o.lang) || 'en') + ((o && o.more) || '') });
  for (let i = 0; i < 1000; i++) { if (await ev('!!(window.DockDebug && document.readyState === "complete")')) break; await sleep(60); }
  await sleep(400);
  await ev(LAB);
  if (STYLE) await sleep(300);
  const mouse = (type, x, y, more) => cmd('Input.dispatchMouseEvent', Object.assign({ type, x, y, button: 'none' }, more));
  // The centre of an element, once it is visible.
  const mid = async sel => {
    for (let i = 0; i < 40; i++) { const at = await ev('L.mid(' + JSON.stringify(sel) + ')'); if (at) return at; await sleep(25); }
    throw new Error('not visible: ' + sel + ' ' + await ev('JSON.stringify([document.visibilityState, !!document.querySelector(".row-tools"), document.querySelectorAll(".msg:hover").length])'));
  };
  const p = {
    ev, cmd, mid,
    move: (x, y) => mouse('mouseMoved', x, y),
    down: (x, y) => mouse('mousePressed', x, y, { button: 'left', buttons: 1, clickCount: 1 }),
    up: (x, y) => mouse('mouseReleased', x, y, { button: 'left', clickCount: 1 }),
    async click(x, y, hold) { await p.down(x, y); await sleep(hold || 30); await p.up(x, y); },
    async clickOn(sel, hold) { const at = await mid(sel); await p.move(...at); await p.click(at[0], at[1], hold); },
    wheel: (x, y, dy) => mouse('mouseWheel', x, y, { deltaX: 0, deltaY: dy }),
    async key(key, code) { const k = { key, code: key, windowsVirtualKeyCode: code }; await cmd('Input.dispatchKeyEvent', Object.assign({ type: 'rawKeyDown' }, k)); await cmd('Input.dispatchKeyEvent', Object.assign({ type: 'keyUp' }, k)); },
    text: t2 => cmd('Input.insertText', { text: t2 }),
    async close() { ws.close(); await fetch(DEBUG + '/json/close/' + t.id); },
  };
  return p;
}
async function test(name, o, fn) {
  if (ONLY && !name.includes(ONLY)) return;
  if (count++ % PARTS !== PART - 1) return;
  const p = await page(o);
  try { await fn(p, (what, ok, detail) => check(name + ': ' + what, ok, detail)); } catch (e) { check(name + ': ran to the end', false, e.message); }
  await p.close();
}

// The engine gives pictures only to our own pages: what a real page asks for, it has to get.
await test('pictures of emotes', null, async (p, ok) => {
  const pic = "'https://cdn.7tv.app/emote/01FCY771D800007PQ2DF3GDTN6/2x.webp'";
  await p.ev(`L.a = L.msg('', { parts: [{ t: 'emote', name: 'catHappy', url: ${pic} }] })`);
  const there = '(i => !!i && i.complete && i.naturalWidth > 0 && i.getBoundingClientRect().height > 10)(L.row(L.a) && L.row(L.a).querySelector("img.emote"))';
  for (let i = 0; i < 60 && !await p.ev(there); i++) await sleep(50);
  ok('an emote is seen', await p.ev(there), await p.ev('L.row(L.a).innerHTML.slice(-300)'));
  // Asked for, and no answer about it ever comes.
  await p.ev(`Icons.pic = () => '/pic?u=nothing'; L.b = L.msg('', { parts: [{ t: 'emote', name: 'catLate', url: ${pic} + '#late' }] })`);
  for (let i = 0; i < 60 && !await p.ev('!!L.row(L.b) && !!L.row(L.b).querySelector(".pic-wait")'); i++) await sleep(50);
  const h = await p.ev('L.row(L.b).offsetHeight');
  ok('its place is kept', await p.ev('!!L.row(L.b).querySelector(".pic-wait")') && h === await p.ev('L.row(L.a).offsetHeight'), h);
  await sleep(5200);
  ok('then its name is there', await p.ev('getComputedStyle(L.row(L.b).querySelector(".pic-late"), "::before").content') === '"catLate"');
  ok('and nothing has moved', await p.ev('L.row(L.b).offsetHeight') === h && await p.ev('L.fromEnd()') < 2, await p.ev('L.row(L.b).offsetHeight'));
});

// The page is stuck for longer than scrolling usually takes: it is still the person who scrolled.
await test('a slow computer', null, async (p, ok) => {
  await p.ev('L.fill(80)'); await sleep(400);
  await p.ev(`L.list.addEventListener('wheel', () => { const t = performance.now(); while (performance.now() - t < 900); }, { passive: true })`);
  await p.move(180, 400);
  await p.wheel(180, 400, -700); await sleep(1500);
  const far = await p.ev('L.fromEnd()');
  ok('scrolled up', far > 200, far);
  await sleep(4500);
  ok('stays there', await p.ev('L.fromEnd()') === far, await p.ev('L.fromEnd()'));
});
await test('reading back', null, async (p, ok) => {
  await p.ev('L.fill(80)'); await sleep(400);
  ok('follows at the start', await p.ev('L.fromEnd()') < 2, await p.ev('L.fromEnd()'));
  await p.move(180, 400);
  for (let i = 0; i < 4; i++) { await p.wheel(180, 400, -250); await sleep(60); }
  await sleep(500);
  const far = await p.ev('L.fromEnd()');
  ok('scrolled up', far > 500, far);
  const id = await p.ev('L.at(180, 300)');
  ok('stays when nobody writes', await p.ev(`L.still('${id}', async () => {}, 5500)`) === 0);
  await p.move(180, 5); await sleep(300);
  const moved = await p.ev(`L.still('${id}', async () => { for (let i = 0; i < 40; i++) { L.fill(50); await new Promise(r => setTimeout(r, 16)); } }, 300)`);
  ok('2000 messages move nothing', moved === 0, moved);
  ok('the button counts them', /2,?000/.test(await p.ev('document.getElementById("jump").textContent')), await p.ev('document.getElementById("jump").textContent'));
  ok('the row on screen still has its message', await p.ev(`!!DockDebug.chat.message('${id}')`));
  const again = await p.ev(`L.still('${id}', async () => DockDebug.handlers.init({ history: [], me: ['lab'], dock: ${DOCK}, statuses: [{ key: 'twitch:lab', platform: 'twitch', channel: 'lab', state: 'ok', text: 'ok' }] }), 300)`);
  ok('a reconnection does not either', again === 0 && !await p.ev('DockDebug.chat.scroll.stuck'), again);
  const rows = await p.ev('L.list.children.length');
  ok('the list has a limit', rows <= 1500, rows);
  await p.clickOn('#jump'); await sleep(700);
  const end = await p.ev('({ d: L.fromEnd(), n: L.list.children.length, last: L.list.lastElementChild.dataset.id, store: DockDebug.chat.store.length })');
  ok('the button goes to the newest', end.d < 2 && end.last === 'x2080', JSON.stringify(end));
  ok('back to the normal number of rows', end.n === 400, end.n);
  await p.ev('L.fill(120)'); await sleep(300);
  ok('and follows again', await p.ev('L.fromEnd()') < 2);
  ok('the store shrinks too', await p.ev('DockDebug.chat.store.length') < 560, await p.ev('DockDebug.chat.store.length'));
});

await test('reading back, then scrolling down', null, async (p, ok) => {
  await p.ev('L.fill(60)'); await sleep(300);
  await p.move(180, 400);
  for (let i = 0; i < 3; i++) { await p.wheel(180, 400, -250); await sleep(60); }
  await sleep(500);
  await p.ev('L.fill(1700)'); await sleep(300);
  ok('new messages wait at the limit', await p.ev('L.list.lastElementChild.dataset.id') !== 'x1760');
  // Near the end of the rows the waiting ones are drawn.
  await p.ev('L.list.scrollTop = L.list.scrollHeight - L.list.clientHeight - 900'); await p.wheel(180, 400, 100); await sleep(500);
  ok('the waiting ones appear before the end is reached', await p.ev('L.list.lastElementChild.dataset.id') === 'x1760' && await p.ev('L.fromEnd()') > 40,
    await p.ev('L.list.lastElementChild.dataset.id + " " + L.fromEnd()'));
  const seq = await p.ev('(() => { const a = Array.from(L.list.children).map(r => +r.dataset.id.slice(1)); return a.every((x, i) => !i || x === a[i - 1] + 1); })()');
  ok('without a gap', seq);
});

await test('reading back with the keyboard', null, async (p, ok) => {
  await p.ev('L.fill(80); L.list.focus()'); await sleep(300);
  await p.key('PageUp', 33); await sleep(600); await p.key('PageUp', 33); await sleep(1300);
  const a = await p.ev('L.fromEnd()');
  const id = await p.ev('L.at(180, 300)');
  ok('PageUp stays', a > 500 && await p.ev(`L.still('${id}', async () => L.fill(3), 300)`) === 0, a);
  await p.key('End', 35); await sleep(300);
  await p.key('Escape', 27); await sleep(500);
  ok('End and Esc: follows again', await p.ev('L.fromEnd()') < 2, await p.ev('L.fromEnd()'));
});

await test('selected row', null, async (p, ok) => {
  await p.ev('L.fill(30); L.list.focus()'); await sleep(300);
  await p.key('ArrowUp', 38); await p.key('ArrowUp', 38); await sleep(100);
  const id = await p.ev('L.list.querySelector(".msg.sel").dataset.id');
  ok('read aloud by its id', await p.ev('L.list.getAttribute("role") === "listbox" && L.list.getAttribute("aria-activedescendant") === L.list.querySelector(".msg.sel").id && L.list.querySelector(".msg.sel").getAttribute("aria-selected") === "true"'));
  ok('430 messages do not take it away', await p.ev(`L.still('${id}', async () => L.fill(430), 300)`) === 0 && await p.ev(`L.row('${id}').classList.contains('sel')`));
  await p.ev('DockDebug.chat.rerender()'); await sleep(100);
  ok('it survives a rebuild of the rows', await p.ev(`L.row('${id}').classList.contains('sel') && !!L.row('${id}').querySelector('.row-tools')`));
  // The selected row leaves the list: the selection ends and the chat goes on.
  await p.ev(`DockDebug.handlers.dock({ dock: ${DOCK} }); DockDebug.chat.setLook(Object.assign({}, DockDebug.chat.look, { p: 'youtube' }))`); await sleep(100);
  ok('a removed row does not hold the chat', await p.ev('!L.list.hasAttribute("aria-activedescendant") && DockDebug.chat.scroll.stuck'));
});

await test('buttons of a row', null, async (p, ok) => {
  await p.ev('L.fill(60)'); await sleep(700);
  await p.move(150, 400); await sleep(50);
  const id = await p.ev('L.at(150, 400)');
  await p.move(...await p.mid('.row-tools [data-qb="qbTimeout"]'));
  const b = await p.mid('.row-tools [data-qb="qbTimeout"]');
  // 6 s over the button with a fast chat, a deletion, a notice strip and new counters.
  const moved = await p.ev(`L.still(document.querySelector('.row-tools [data-qb="qbTimeout"]'), async () => {
    for (let i = 0; i < 60; i++) {
      L.fill(3); L.msg('@lab hello'); L.msg('', { event: { type: 'raid', label: 'Raid' } });
      if (i === 20) DockDebug.handlers.del({ id: '${id}', reason: { type: 'timeout', minutes: 10 } });
      if (i === 30) DockDebug.handlers.app({ streaming: true, host: { kind: 'obs', dark: true, can_add_source: true }, sources: 0 });
      if (i === 40) DockDebug.handlers.feature({ current: DockDebug.chat.message('${id}'), queue: 1, until: Date.now() + 9000 });
      await new Promise(r => setTimeout(r, 100));
    }
  })`);
  ok('the button under the pointer does not move', moved === 0, moved);
  await p.click(...b); await sleep(100);
  const post = await p.ev('L.posts.find(x => x.path === "/api/chat/mod")');
  ok('and acts on the person it was shown for', !!post && post.body.userId === String(1000 + +id.slice(1)), JSON.stringify(post) + ' ' + id);
  // Done: 4 s later the chat goes on, the bar is gone, and a click there does nothing.
  await p.ev('L.posts.length = 0');
  await sleep(4600);
  ok('then the chat goes on', await p.ev('L.fromEnd()') < 2 && !await p.ev('document.querySelector(".row-tools")'), await p.ev('L.fromEnd()'));
  for (let i = 0; i < 5; i++) { await p.ev('L.msg()'); await sleep(200); await p.click(...b); }
  ok('no buttons of others under a resting pointer', !await p.ev('document.querySelector(".row-tools")') && await p.ev('L.posts.length') === 0, await p.ev('JSON.stringify(L.posts)'));
  // A small movement brings the bar of the row under the pointer now; a click at once is ignored, a later one counts.
  await p.ev('L.msg()'); await sleep(60);
  await p.move(b[0] + 1, b[1]);
  const under = await p.mid('.row-tools [data-qb="qbTimeout"]').catch(() => null);
  if (under) {
    await p.move(...under); await p.click(...under, 10); await sleep(50);
    ok('a click right after the rows moved is ignored', await p.ev('L.posts.length') === 0, await p.ev('JSON.stringify(L.posts) + (performance.now() - DockDebug.chat.scroll.movedAt(L.list.lastElementChild))'));
    await sleep(500); await p.click(...under); await sleep(50);
    ok('a deliberate one counts', await p.ev('L.posts.length') === 1);
  } else ok('the bar comes back with a movement', false);
});

await test('every button of a row can be switched off', null, async (p, ok) => {
  await p.ev(`L.fill(20); L.buttons = o => DockDebug.handlers.dock({ dock: Object.assign({ showFeatured: false }, o) });
    L.bar = () => { const e = document.querySelector('.row-tools'); return e && e.getClientRects().length ? Array.from(e.querySelectorAll('.btn')).filter(b => b.getClientRects().length).length : 0; }`); await sleep(500);
  await p.move(150, 400); await sleep(100);
  const all = await p.ev('L.bar()');
  await p.ev('L.buttons({ qbMore: false })'); await sleep(50);
  ok('all actions, too', all > 1 && await p.ev('L.bar()') === all - 1, all + ' ' + await p.ev('L.bar()'));
  await p.ev('L.buttons({ qbMore: false, qbFeature: false, qbTimeout: false, qbBan: false })'); await sleep(50);
  ok('without any there is no empty frame', await p.ev('L.bar()') === 0 && !!await p.ev('document.querySelector(".row-tools.none")'));
  for (const type of ['mousePressed', 'mouseReleased']) await p.cmd('Input.dispatchMouseEvent', { type, x: 150, y: 400, button: 'right', clickCount: 1 });
  await sleep(150);
  ok('the right mouse button still opens the menu', await p.ev('!!document.querySelector(".cmenu") && document.querySelector(".cmenu").getClientRects().length > 0'));
});

await test('resting pointer', null, async (p, ok) => {
  await p.ev('L.fill(60)'); await sleep(700);
  await p.move(100, 400);
  const id = await p.ev('L.at(100, 400)');
  ok('holds for 3 s', await p.ev(`L.still('${id}', async () => { for (let i = 0; i < 10; i++) { L.fill(2); await new Promise(r => setTimeout(r, 300)); } }, 50)`) === 0);
  await sleep(1500);
  ok('then follows', await p.ev('L.fromEnd()') < 2, await p.ev('L.fromEnd()'));
});

await test('press on one row, release on another', null, async (p, ok) => {
  await p.ev('L.fill(60)'); await sleep(700);
  await p.move(100, 300);
  const a = await p.mid('.row-tools [data-qb="qbTimeout"]');
  await p.move(...a); await p.down(...a);
  await p.move(a[0], a[1] + 60);
  const c = await p.mid('.row-tools [data-qb="qbTimeout"]');
  await p.move(...c); await p.up(...c); await sleep(60);
  ok('nobody is punished', await p.ev('L.posts.length') === 0, await p.ev('JSON.stringify(L.posts)'));
});

await test('mentions and events', null, async (p, ok) => {
  await p.ev(`for (let i = 0; i < 3; i++) L.msg('@lab are you there ' + i); L.msg('thanks', { event: { type: 'superchat', label: 'Super Chat' } }); L.fill(1500)`); await sleep(400);
  await p.ev(`DockDebug.handlers.filters({ filters: { antispam: { enabled: true, dock: 'hide' }, highlight: { enabled: true, words: [] } } })`); await sleep(100);
  await p.ev(`for (let i = 0; i < 30; i++) L.msg('@lab spam', { spam: 'flood' })`); await sleep(200);
  const count = await p.ev(`document.querySelector('[data-view="mentions"] .count').textContent`);
  ok('hidden spam is not counted', count === '3', count);
  ok('not in the "all" view', await p.ev(`Array.from(L.list.querySelectorAll('.msg.past')).every(r => r.offsetParent === null)`) && await p.ev(`L.list.querySelectorAll('.msg.past').length`) === 4);
  await p.clickOn('[data-view="mentions"]'); await sleep(200);
  ok('all three are there', await p.ev(`Array.from(L.list.children).filter(r => r.offsetParent).length`) === 3);
  await p.ev(`L.menuOk = L.list.querySelector('.msg.hl').dataset.id`);
  await p.clickOn('[data-view="events"]'); await sleep(200);
  ok('and the donation', await p.ev(`Array.from(L.list.children).filter(r => r.offsetParent).map(r => r.textContent).join()`).then(x => /Super Chat/.test(x)));
  await p.ev(`for (let i = 0; i < 250; i++) L.msg('@lab ' + i); L.fill(700)`); await sleep(300);
  ok('no more than 200 older ones', await p.ev(`L.list.querySelectorAll('.msg.past.hl').length`) === 200, await p.ev(`L.list.querySelectorAll('.msg.past.hl').length`));
  ok('they are first', await p.ev(`(() => { const a = Array.from(L.list.children).map(r => r.classList.contains('past')); return a.lastIndexOf(true) < a.indexOf(false); })()`));
});

await test('hidden spam', null, async (p, ok) => {
  await p.ev(`DockDebug.handlers.filters({ filters: { antispam: { enabled: true, dock: 'hide' } } }); for (let i = 0; i < 500; i++) { L.msg(); for (let k = 0; k < 4; k++) L.msg('buy', { spam: 'flood' }); }`); await sleep(300);
  const r = await p.ev(`(() => { const rows = Array.from(L.list.children); return { rows: rows.length, dead: rows.filter(x => !DockDebug.chat.message(x.dataset.id)).length, store: DockDebug.chat.store.length }; })()`);
  ok('every row has its message', r.rows === 400 && r.dead === 0, JSON.stringify(r));
  ok('the store has a limit', r.store < 1500, r.store);
  await p.ev('DockDebug.chat.refreshAll()');
  ok('a refresh keeps the rows', await p.ev('L.list.children.length') === 400);
});

await test('writing', null, async (p, ok) => {
  await p.ev('L.fill(10); L.delay = 600; document.getElementById("cmp-text").focus()');
  await p.text('first message'); await p.key('Enter', 13); await p.text('and the second'); await sleep(900);
  ok('what is typed meanwhile stays', await p.ev('document.getElementById("cmp-text").value') === 'and the second', await p.ev('document.getElementById("cmp-text").value'));
  ok('the first was sent', await p.ev('L.posts[0].body.text') === 'first message');
  await p.ev('L.answer["/api/chat/send"] = { ok: false, error: "no" }');
  await p.key('Enter', 13); await p.text('third'); await sleep(900);
  ok('a failed text comes back in front', await p.ev('document.getElementById("cmp-text").value') === 'and the second third' && await p.ev('document.getElementById("cmp-text").selectionStart') === 20,
    await p.ev('document.getElementById("cmp-text").value'));
  ok('with the error', await p.ev('document.getElementById("cmp-error").textContent') === 'no');
});

await test('ban again', null, async (p, ok) => {
  await p.ev(`L.fill(3); L.who = { id: '77', name: 'rude', badges: [] }; L.a = L.msg('bad', { user: L.who }); DockDebug.handlers.del({ platform: 'twitch', channel: 'lab', userId: '77', reason: { type: 'ban' } }); L.b = L.msg('bad again', { user: L.who }); L.c = L.msg('elsewhere', { user: L.who, channel: 'other' })`); await sleep(500);
  const at = await p.ev('L.mid(L.row(L.b))');
  await p.move(...at);
  ok('the quick bar offers Ban', !!await p.ev(`L.mid('.row-tools [data-qb="qbBan"]')`));
  await p.cmd('Input.dispatchMouseEvent', { type: 'mousePressed', x: at[0], y: at[1], button: 'right', clickCount: 1 });
  await p.cmd('Input.dispatchMouseEvent', { type: 'mouseReleased', x: at[0], y: at[1], button: 'right', clickCount: 1 }); await sleep(100);
  const items = await p.ev(`Array.from(document.querySelectorAll('.cmenu .menu-text')).map(x => x.textContent).join('|')`);
  ok('the menu has Ban and Unban', /Ban\|/.test(items) && /Unban/.test(items), items);
});

await test('history of a flooder', null, async (p, ok) => {
  await p.ev(`L.fill(20); L.who = { id: '99', name: 'flooder', badges: [] }; L.a = L.msg('spam', { user: L.who })`); await sleep(500);
  await p.move(...await p.ev('L.mid(L.row(L.a))'));
  await p.clickOn('.row-tools [aria-haspopup]'); await sleep(100);
  await p.ev(`Array.from(document.querySelectorAll('.cmenu .menu-item')).find(b => /history/i.test(b.textContent)).id = 'to-hist'`);
  await p.clickOn('#to-hist'); await sleep(200);
  await p.clickOn('.hist-acts .danger'); await sleep(100);
  ok('Ban asks first', await p.ev(`!!document.querySelector('.hist-acts .confirm')`));
  for (let i = 0; i < 3; i++) { await p.ev(`L.msg('spam ' + ${i}, { user: L.who })`); await sleep(250); }
  ok('new messages do not take the question back', await p.ev(`!!document.querySelector('.hist-acts .confirm')`));
  ok('the list is up to date', await p.ev(`document.querySelectorAll('.hist-list .msg').length`) === 4);
  const at = await p.ev(`L.mid('.hist-acts .confirm')`);
  await p.down(...at); await p.ev(`L.msg('spam while pressing', { user: L.who })`); await sleep(200); await p.up(...at); await sleep(100);
  const post = await p.ev('L.posts.find(x => x.path === "/api/chat/mod")');
  ok('the second click bans', !!post && post.body.action === 'ban' && post.body.userId === '99', JSON.stringify(post));
});

await test('spotlight bar', null, async (p, ok) => {
  await p.ev(`L.fill(5); L.a = L.msg('look'); L.b = L.msg('next'); L.feat = (id, q) => DockDebug.handlers.feature({ current: DockDebug.chat.message(id), queue: q, until: Date.now() + 60000 }); L.feat(L.a, 1)`); await sleep(400);
  const at = await p.ev(`L.mid('#onscreen > .btn:last-child')`);
  for (let i = 0; i < 8; i++) { await p.move(...at); await p.down(...at); await sleep(300); await p.up(...at); }
  await sleep(50);
  const n = await p.ev('L.posts.filter(x => x.path === "/api/feature").length');
  ok('no click is lost while the time runs', n === 8, n);
  await p.ev('L.posts.length = 0');
  await p.down(...at); await p.ev('L.feat(L.b, 0)'); await sleep(50); await p.up(...at); await sleep(50);
  ok('the next message is not taken off by a click meant for the last one', await p.ev('L.posts.length') === 0);
});

await test('view chips', null, async (p, ok) => {
  await p.ev(`L.fill(5); document.querySelector('[data-view="events"]').focus()`);
  const x0 = await p.ev(`L.mid('[data-view="events"]')[0]`);
  await p.ev(`L.msg('@lab hi'); L.msg('', { event: { type: 'raid', label: 'Raid' } })`); await sleep(100);
  ok('the focus stays', await p.ev(`document.activeElement.dataset.view`) === 'events');
  ok('a counter moves nothing', await p.ev(`L.mid('[data-view="events"]')[0]`) === x0);
  const at = await p.ev(`L.mid('[data-view="mentions"]')`);
  await p.move(...at); await p.down(...at); await p.ev(`L.msg('@lab hi again')`); await sleep(60); await p.up(...at); await sleep(60);
  ok('a click counts while the counter changes', await p.ev(`document.querySelector('[data-view="mentions"]').getAttribute('aria-pressed')`) === 'true');
});

// Repeats folded into one row ("row" with the switch for the own chat on).
const FOLD = `DockDebug.handlers.filters({ filters: { antispam: { enabled: true, combo: 'row', comboDock: true, comboWindow: 600 } } })`;
await test('repeats folded into one row', null, async (p, ok) => {
  await p.ev(`${FOLD}; L.fill(20); L.say = (id, name) => L.msg('LOL', { rk: 'lol', user: { id, name, badges: [] } }); L.a = L.say('A', 'Anna')`); await sleep(600);
  const at = await p.ev('L.mid(L.row(L.a))');
  await p.move(...at);
  const b = await p.mid('.row-tools [data-qb="qbTimeout"]');
  await p.move(...b);
  await p.ev(`L.b = L.say('B', 'Bob'); L.say('C', 'Clara')`); await sleep(500);
  ok('the row under the pointer stays the row of the same person', await p.ev('!!L.row(L.a) && !L.row(L.b) && L.row(L.a).contains(document.querySelector(".row-tools"))'));
  ok('and counts', /3/.test(await p.ev('L.row(L.a).querySelector(".combo").textContent')), await p.ev('L.row(L.a).textContent'));
  await p.move(b[0] + 1, b[1]); await p.click(b[0] + 1, b[1]); await sleep(60);
  const post = await p.ev('L.posts.find(x => x.path === "/api/chat/mod")');
  ok('a click acts on the person it was shown for', !!post && post.body.userId === 'A', JSON.stringify(post));
  await p.move(180, 5); await sleep(300);
  const last = await p.ev('L.list.lastElementChild.textContent + "|" + L.list.lastElementChild.dataset.u + "|" + L.list.querySelectorAll(".msg").length');
  ok('afterwards the newest repeat is shown, with the counter', /3\|C\|21$/.test(last), last);
});

await test('a repeat replaces another row', null, async (p, ok) => {
  await p.ev(`${FOLD}; L.fill(20); L.say = (id, name) => L.msg('LOL', { rk: 'lol', user: { id, name, badges: [] } }); L.a = L.say('A', 'Anna'); L.last = L.msg('the last one')`); await sleep(600);
  await p.move(...await p.ev('L.mid(L.row(L.last))')); await sleep(500); // the pointer holds the row below
  // Where a style leaves the name out of repeats, the new row is lower and the ones above it come down.
  const at = await p.ev('L.mid(L.row(L.a))');
  await p.ev(`L.b = L.say('B', 'Bob')`);
  await p.move(...at);
  const b = await p.mid('.row-tools [data-qb="qbTimeout"]');
  await p.move(...b); await p.click(...b, 10); await sleep(50);
  ok('a click at once is ignored', await p.ev('L.posts.length') === 0, await p.ev('JSON.stringify(L.posts)'));
  await sleep(500); await p.click(...b); await sleep(50);
  ok('a deliberate one counts, for the person who is there now', await p.ev('L.posts.length === 1 && L.posts[0].body.userId === L.list.querySelector(".has-tools").dataset.u'), await p.ev('JSON.stringify(L.posts)'));
});

await test('a neighbour gets another height', null, async (p, ok) => {
  await p.ev(`${FOLD}; L.fill(20); L.a = L.msg('LOL', { rk: 'lol' }); L.b = L.msg('the one under the pointer'); L.fill(3)`); await sleep(600);
  await p.move(...await p.ev('L.mid(L.row(L.b))')); await sleep(500);
  const b = await p.mid('.row-tools [data-qb="qbTimeout"]');
  await p.move(...b); await p.ev(`L.msg('LOL '.repeat(60), { rk: 'lol' })`);
  await p.click(...b, 10); await sleep(50);
  ok('the held row stood still: a click on it counts at once', await p.ev('L.posts.length === 1 && L.posts[0].body.userId === L.row(L.b).dataset.u'), await p.ev('JSON.stringify(L.posts)'));
});

await test('a selected row that collects repeats', null, async (p, ok) => {
  await p.ev(`${FOLD}; L.fill(20); L.say = () => L.msg('LOL', { rk: 'lol' }); L.a = L.say(); L.list.focus()`); await sleep(500);
  await p.key('ArrowUp', 38); await sleep(80);
  ok('selected', await p.ev('L.row(L.a).classList.contains("sel")'));
  await p.ev('L.say(); L.fill(30)'); await sleep(300);
  ok('stays selected, with its buttons', await p.ev('!!L.row(L.a) && L.row(L.a).classList.contains("sel") && !!L.row(L.a).querySelector(".row-tools")'));
  await p.key('Escape', 27); await sleep(500);
  ok('Esc: follows again', await p.ev('L.fromEnd() < 2 && DockDebug.chat.scroll.stuck'), await p.ev('L.fromEnd()'));
  // A selected row whose row is drawn anew takes the selection along.
  await p.key('ArrowUp', 38);
  for (let i = 0; i < 30; i++) await p.key('ArrowUp', 38);
  await sleep(60);
  const sel = await p.ev('L.list.querySelector(".msg.sel").dataset.id');
  await p.ev(`DockDebug.handlers.hide({ id: '${sel}' }); L.fill(5)`); await sleep(100);
  ok('nothing holds the chat without a selected row', await p.ev('DockDebug.chat.scroll.stuck || !!L.list.querySelector(".msg.sel")'));
});

await test('a text that was not sent', null, async (p, ok) => {
  const value = () => p.ev('document.getElementById("cmp-text").value');
  const where = () => p.ev('document.querySelector("#cmp-channel .cmp-ch-name").textContent');
  const pick = async name => { await p.clickOn('#cmp-channel'); await sleep(80); await p.ev(`Array.from(document.querySelectorAll('.menu .menu-item')).find(b => b.textContent.startsWith('${name}')).click()`); await sleep(80); };
  await p.ev(`DockDebug.handlers.status({ key: 'twitch:two', platform: 'twitch', channel: 'two', state: 'ok', text: 'ok', updated: Date.now() });
    DockDebug.handlers.accounts({ twitch: { state: 'in', available: true, login: 'lab', channels: { lab: { send: true, moderate: true }, two: { send: true, moderate: true } } } });
    L.fill(10); L.answer['/api/chat/send'] = { ok: false, error: 'no' }; document.getElementById('cmp-text').focus()`);
  await p.text('for A'); await p.ev('L.delay = 2500'); await p.key('Enter', 13); await pick('two'); await sleep(2800);
  ok('it comes back with its channel', await value() === 'for A' && await where() === 'lab', await value() + ' | ' + await where());
  // Meanwhile something was begun for another channel, and the failed text was a reply.
  await p.ev(`document.getElementById('cmp-text').value = ''; L.q = L.msg('question')`); await sleep(400);
  await p.move(...await p.ev('L.mid(L.row(L.q))'));
  await p.clickOn('.row-tools [aria-haspopup]'); await sleep(100);
  await p.ev(`Array.from(document.querySelectorAll('.cmenu .menu-item')).find(b => /^Reply/.test(b.textContent)).click()`); await sleep(60);
  await p.text('answer to lab'); await p.key('Enter', 13); await pick('two'); await p.text('text for two'); await sleep(2800);
  ok('a newer text for another channel stays', await value() === 'text for two' && await where() === 'two' && await p.ev('document.getElementById("reply-chip").hidden'), await value() + ' | ' + await where());
  ok('the failed one is offered', await p.ev('document.querySelector(".cmp-unsent").textContent.includes("answer to lab") && !document.querySelector(".cmp-unsent").hidden'));
  ok('inside the panel', await p.ev('document.querySelector(".cmp-unsent > .btn").getBoundingClientRect().right <= innerWidth'));
  await p.clickOn('.cmp-unsent .link'); await sleep(80);
  ok('one press: the text, its channel and its reply', await value() === 'answer to lab' && await where() === 'lab' && !await p.ev('document.getElementById("reply-chip").hidden'), await value());
  ok('and the newer one waits instead', await p.ev('document.querySelector(".cmp-unsent").textContent.includes("text for two")'));
  await p.clickOn('.cmp-unsent .link'); await sleep(80);
  ok('and back', await value() === 'text for two' && await where() === 'two');
  await p.clickOn('.cmp-unsent > .btn'); await sleep(50);
  ok('it can be dismissed', await p.ev('document.querySelector(".cmp-unsent").hidden'));
});

await test('a text that was being written', null, async (p, ok) => {
  const value = () => p.ev('document.getElementById("cmp-text").value');
  const again = async () => {
    await sleep(150);
    await p.ev('window.old = 1; location.reload()');
    for (let i = 0; i < 100; i++) { await sleep(60); if (await p.ev('!window.old && !!window.DockDebug && document.readyState === "complete"').catch(() => false)) break; }
    await sleep(300);
  };
  await p.ev(`document.getElementById('cmp-text').focus()`);
  await p.text('half a tho');
  await again();
  ok('is there after the dock was closed', await value() === 'half a tho', await value());
  await p.ev(`(() => { const f = document.getElementById('cmp-text'); f.value = ''; f.dispatchEvent(new Event('input')); })()`);
  await again();
  ok('and gone once it was deleted', await value() === '', await value());
});

await test('no answer in time', null, async (p, ok) => {
  const value = () => p.ev('document.getElementById("cmp-text").value');
  await p.ev(`L.fill(10); L.answer['/api/chat/send'] = { ok: false, late: true, error: 'late' }; document.getElementById('cmp-text').focus()`);
  await p.text('hello there'); await p.key('Enter', 13); await sleep(200);
  ok('the text is not put back as if it had failed', await value() === '', await value());
  ok('it is one click away', await p.ev('document.querySelector(".cmp-unsent").textContent.includes("hello there")') && /may be there/.test(await p.ev('document.getElementById("cmp-error").textContent')));
  await p.ev(`L.msg('hello there', { user: { id: '1', name: 'Lab', badges: [] } })`); await sleep(80);
  ok('it goes away when the message turns up in the chat', await p.ev('document.querySelector(".cmp-unsent").hidden && !document.getElementById("cmp-error").textContent'));
  await p.text('second'); await p.key('Enter', 13); await sleep(200);
  await p.clickOn('.cmp-unsent .link'); await sleep(50);
  ok('the click puts it back', await value() === 'second', await value());
  await p.ev(`L.answer['/api/chat/mod'] = { ok: false, late: true, error: 'late' }; L.fill(1)`); await sleep(500);
  const id = await p.ev('L.list.lastElementChild.dataset.id');
  await p.move(...await p.ev(`L.mid(L.row('${id}'))`)); await sleep(500);
  await p.clickOn('.row-tools [data-qb="qbTimeout"]'); await sleep(100);
  ok('moderation: not called an error, with "Try again"', await p.ev('!document.querySelector(".toast-error") && !!document.querySelector(".toast.show .toast-action")'));
  await p.ev('L.posts.length = 0'); await p.clickOn('.toast .toast-action'); await sleep(60);
  ok('which repeats the same action', await p.ev('L.posts.length === 1 && L.posts[0].body.action === "timeout"'), await p.ev('JSON.stringify(L.posts)'));
});

await test('messages from before the history', null, async (p, ok) => {
  await p.ev(`L.old = (id, ago, x) => Object.assign({ id, ts: Date.now() - ago * 60000, platform: 'twitch', channel: 'lab', user: { id: 'u' + id, name: 'n' + id, badges: [] }, parts: [{ t: 'text', v: 'text ' + id }] }, x || {});
    L.at = t => ({ parts: [{ t: 'text', v: '@lab ' + t }] });
    L.init = x => DockDebug.handlers.init(Object.assign({ history: [L.old('h1', 5), L.old('h2', 4, L.at('in the history')), L.old('k2', 50, L.at('twice'))], kept: [L.old('k1', 60, L.at('older')), L.old('k2', 50, L.at('twice')), L.old('k3', 40), L.old('k4', 30, { event: { type: 'raid', label: 'Raid' } })],
      me: ['lab'], filters: { highlight: { enabled: true, words: [] } }, dock: ${DOCK}, statuses: [{ key: 'twitch:lab', platform: 'twitch', channel: 'lab', state: 'ok', text: 'ok' }] }, x)); L.init();
    L.shown = () => Array.from(L.list.children).filter(r => r.offsetParent).map(r => r.dataset.id).join()`); await sleep(200);
  ok('not among the messages', await p.ev('L.shown()') === 'k2,h1,h2', await p.ev('L.shown()'));
  ok('not counted as news', !await p.ev('document.querySelector(".views .count")'), await p.ev('document.querySelector(".views").textContent'));
  await p.clickOn('[data-view="mentions"]'); await sleep(100);
  ok('Mentions: only mentions, once each, in order', await p.ev('L.shown()') === 'k1,k2,h2', await p.ev('L.shown()'));
  await p.clickOn('[data-view="events"]'); await sleep(100);
  ok('Events', await p.ev('L.shown()') === 'k4', await p.ev('L.shown()'));
  await p.clickOn('[data-view="all"]'); await p.ev('L.fill(500)'); await sleep(300);
  ok('they stay when the chat goes on', await p.ev('!!L.row("k1") && !!L.row("k4") && L.row("k1").classList.contains("past")'));
  // The connection was down for a while: what was missed counts, what was known does not.
  await p.ev(`L.init({ kept: [L.old('k1', 60, L.at('older')), L.old('k4', 30, { event: { type: 'raid', label: 'Raid' } }), L.old('k5', -1, L.at('missed')), L.old('k6', -1, { event: { type: 'sub', label: 'Sub' } })], history: [L.old('h9', -2, L.at('missed too'))] })`); await sleep(200);
  const counts = await p.ev(`['mentions', 'events'].map(v => (document.querySelector('[data-view="' + v + '"] .count') || {}).textContent).join()`);
  ok('missed ones are counted, once', counts === '2,1', counts);
  await p.ev('L.init({ kept: [L.old("k5", -1, L.at("missed"))], history: [] })'); await sleep(100);
  await p.ev(`L.init({ history: Array.from({ length: 200 }, (_, i) => L.old('f' + i, -3 - i / 1000)), kept: Array.from({ length: 400 }, (_, i) => L.old('g' + i, 900 - i, i % 2 ? L.at('g') : { event: { type: 'sub', label: 'Sub' } })) })`); await sleep(300);
  ok('many of them do not push the history out', await p.ev(`L.list.querySelectorAll('[data-id^="f"]').length === 200 && L.list.querySelectorAll('[data-id^="g"].past').length === L.list.querySelectorAll('[data-id^="g"]').length`), await p.ev(`L.list.querySelectorAll('[data-id^="f"]').length`));
  ok('and not again', await p.ev(`document.querySelector('[data-view="mentions"] .count').textContent`) === '2' && await p.ev(`L.list.querySelectorAll('[data-id="k5"]').length`) === 1);
});

await test('the bar of a combo', null, async (p, ok) => {
  await p.ev(`DockDebug.handlers.filters({ filters: { antispam: { enabled: true, combo: 'count', comboDock: true, comboWindow: 600 } } });
    L.fill(5); L.msg('LOL', { rk: 'lol' }); L.msg('LOL', { rk: 'lol' });
    // [ms, share of the full width] of every frame for a while
    L.bar = ms => new Promise(done => { const seen = [], now = () => document.timeline.currentTime, from = now(); (function look() {
      const bar = document.querySelector('.combo-card .combo-bar'), t = now() - from;
      if (bar) seen.push([t, new DOMMatrix(getComputedStyle(bar).transform).a]);
      if (t < ms && bar) requestAnimationFrame(look); else done(seen);
    })(); })`); await sleep(900);
  ok('it is there', await p.ev('!!document.querySelector(".combo-card .combo-bar")'));
  ok('nothing else goes on moving', await p.ev('document.getAnimations().length') === 1, await p.ev('document.getAnimations().map(a => a.animationName || "script").join()'));
  // Where it is on every frame, compared with the straight way from full to empty in 6 seconds.
  const run = await p.ev('L.bar(1500)'), [t0, x0] = run[0];
  const off = Math.max(...run.map(([t, x]) => Math.abs(x0 - (t - t0) / 6000 - x)));
  ok('it runs out without a jerk', run.length > 20 && off < 0.01, run.length + ' frames, off by ' + off);
  const again = await p.ev('L.msg("LOL", { rk: "lol" }); L.bar(500)');
  ok('a repeat fills it up, without a jump back', again[0][1] < 0.8 && Math.max(...again.map(x => x[1])) > 0.95 && again.at(-1)[1] < 0.95, JSON.stringify([again[0], again.at(-1)]));
  ok('one at a time', await p.ev('document.querySelector(".combo-card .combo-bar").getAnimations().length') === 1);
  await sleep(5000);
  ok('it is there to the end', (await p.ev('L.bar(1)'))[0]?.[1] < 0.15);
  await sleep(1100);
  ok('and then the card leaves', !await p.ev('document.querySelector(".combo-card")'));
  ok('with nothing left behind', await p.ev('document.getAnimations().length') === 0);
});

await test('combos one after another', null, async (p, ok) => {
  await p.ev(`DockDebug.handlers.filters({ filters: { antispam: { enabled: true, combo: 'count', comboDock: true, comboWindow: 600 } } });
    L.fill(30); L.hit = text => { L.msg(text, { rk: text }); L.msg(text, { rk: text }); };
    L.cards = () => Array.from(document.querySelectorAll('.combo-card:not(.c-out) .text')).map(x => x.textContent).join();
    L.hit('one')`); await sleep(400);
  await p.ev('L.hit("two")'); await sleep(400);
  await p.ev('L.msg("one", { rk: "one" })'); await sleep(200);
  await p.ev('L.hit("three")');
  ok('the one still repeated stays', await p.ev('L.cards()') === 'one,three', await p.ev('L.cards()'));
  // The first of two leaves: the other one glides to its place and stays there.
  await sleep(1500); await p.ev('L.msg("three", { rk: "three" })');
  const seen = await p.ev(`new Promise(done => { const seen = [], from = performance.now(); (function look() {
    const cards = document.querySelectorAll('.combo-card'), c = cards[cards.length - 1];
    if (c && performance.now() - from < 5600) { seen.push(Math.round(c.getBoundingClientRect().top * 10) / 10); requestAnimationFrame(look); } else done(seen);
  })(); })`);
  ok('a card only ever goes up', seen[0] - seen.at(-1) > 20 && seen.every((y, i) => !i || y <= seen[i - 1]), seen.filter((y, i) => y !== seen[i - 1]).join());
  await sleep(1600);
  ok('no empty place is left over the messages', !await p.ev('document.querySelector(".chat-combos")'), await p.ev('(document.querySelector(".chat-combos") || {}).outerHTML'));
});

await test('what lies under the settings is not painted', null, async (p, ok) => {
  await p.ev('L.fill(5)'); await p.clickOn('#btn-settings'); await sleep(1500);
  const shown = () => p.ev('getComputedStyle(DockDebug.chat.list).visibility');
  // On a busy computer the page of the settings takes longer.
  for (let i = 0; i < 40 && !await p.ev(`(() => { const f = document.querySelector('iframe.settings-frame'); return !!f && f.contentWindow.location.origin === location.origin && f.contentDocument.readyState === 'complete'; })()`); i++) await sleep(250);
  ok('hidden under the settings', await shown() === 'hidden', await shown());
  await p.ev(`document.querySelector('iframe.settings-frame').contentWindow.eval('parent.postMessage({ type: "close-settings" }, location.origin)')`); await sleep(600);
  ok('and back', await p.ev('document.getElementById("settings").hidden') && await shown() === 'visible', await shown());
});

await test('a dock nobody sees', null, async (p, ok) => {
  await p.ev(`L.hide = on => { Object.defineProperty(document, 'hidden', { configurable: true, get: () => on }); document.dispatchEvent(new Event('visibilitychange')); };
    L.fill(50); L.gone = L.msg('will be deleted')`); await sleep(1500);
  await p.ev(`L.hide(true); L.n = []; new MutationObserver(r => { for (const x of r) L.n.push(x.type + ' ' + x.target.nodeName + '.' + x.target.className + ' ' + x.attributeName); }).observe(document.body, { childList: true, subtree: true, attributes: true, characterData: true })`);
  await p.ev(`(async () => { for (let i = 0; i < 40; i++) { L.fill(5); L.msg('@lab hello'); DockDebug.handlers.status({ key: 'twitch:lab', platform: 'twitch', channel: 'lab', state: i % 2 ? 'ok' : 'error', text: 'x' + i, updated: Date.now() }); await new Promise(r => setTimeout(r, 20)); }
    DockDebug.handlers.del({ id: L.gone, reason: { type: 'ban' } }); DockDebug.handlers.feature({ current: DockDebug.chat.message(L.gone), queue: 0, until: Date.now() + 60000 }); })()`);
  await sleep(1500);
  ok('nothing is drawn', await p.ev('L.n.length') === 0, await p.ev('L.n.slice(0, 5).join("; ")'));
  ok('the messages are kept', await p.ev('DockDebug.chat.store.length') === 291, await p.ev('DockDebug.chat.store.length'));
  await p.ev('L.hide(false)'); await sleep(300);
  ok('shown again: everything is there, at the newest', await p.ev('L.list.children.length === 291 && L.fromEnd() < 2'), await p.ev('L.list.children.length + " " + L.fromEnd()'));
  ok('with its counters, states and marks', await p.ev(`document.querySelector('[data-view="mentions"] .count').textContent === '40' && L.row(L.gone).classList.contains('gone') && !document.getElementById('onscreen').hidden && !!document.querySelector('.pf-btn.st-ok')`));
  // Reading back when it was hidden: the place is kept.
  await p.move(180, 400);
  for (let i = 0; i < 4; i++) { await p.wheel(180, 400, -250); await sleep(60); }
  await p.move(180, 5); await sleep(600);
  const id = await p.ev('L.at(180, 300)');
  const moved = await p.ev(`L.still('${id}', async () => { L.hide(true); L.fill(300); await new Promise(r => setTimeout(r, 200)); L.hide(false); }, 200)`);
  ok('a place in the history is kept', moved < 1, moved);
});

for (const lang of ['ru', 'en']) {
  for (const w of [280, 350]) {
    await test('chips at ' + w + ' ' + lang, { w, lang }, async (p, ok) => {
      await p.ev(`DockDebug.handlers.filters({ filters: { antispam: { combo: 'count' } } }); for (let i = 0; i < 120; i++) { L.msg('@lab hi'); L.msg('', { event: { type: 'raid', label: 'Raid' } }); }`); await sleep(200);
      const r = await p.ev(`Array.from(document.querySelectorAll('.views .chip')).map(b => [b.dataset.key, Math.round(b.getBoundingClientRect().right), Math.round(b.getBoundingClientRect().top)])`);
      ok('every chip is inside, in one row', r.length === 5 && r.every(x => x[1] <= w && x[2] === r[0][2]), JSON.stringify(r));
    });
  }
}

// ---------- how the panel looks (js/theme.js, js/dock-style.js, js/settings/dockprefs.js)
await test('colours', null, async (p, ok) => {
  await p.ev(`for (const c of ['#ffffff', '#000000', '#1e90ff', '#ffe100', '#7a1010', '#808080']) L.msg('hi', { user: { id: c, name: c, color: c, badges: [] } });
    L.rgb = s => s.match(/[\\d.]+/g).slice(0, 3).map(Number).concat(1);
    L.names = () => Math.min(...Array.from(L.list.querySelectorAll('.name'), e => Colors.ratio(L.rgb(getComputedStyle(e).color), Colors.parse(Theme.now.bg))));
    L.wear = dock => DockDebug.handlers.dock({ dock: Object.assign({ showFeatured: false }, dock) });
    L.token = k => getComputedStyle(document.documentElement).getPropertyValue('--' + k).trim()`);
  for (const id of await p.ev('Theme.READY.map(t => t.id)')) {
    await p.ev(`L.wear({ theme: '${id}' })`);
    const r = await p.ev(`(() => { const t = Theme.READY.find(x => x.id === '${id}'); return [L.token('bg') === t.bg, L.token('accent') === t.accent, Colors.hex(L.rgb(getComputedStyle(document.documentElement).backgroundColor)) === t.bg, L.names()]; })()`);
    ok(id + ' is on', r[0] && r[1] && r[2], JSON.stringify(r));
    ok('names can be read on ' + id, r[3] >= 4.5, r[3]);
  }
  await p.ev(`L.wear({ theme: 'blue', bg: '#777777', ink: '#7a7a7a', accent: '#ff00aa' })`);
  ok('a text nobody could read is corrected', await p.ev('Theme.now.moved === "darker" && Colors.ratio(Colors.parse(L.token("text")), Colors.parse("#777777")) >= 4.5'), await p.ev('L.token("text")'));
  await p.ev(`L.wear({ bg: '#2f80ed', ink: '#ffffff', accent: '#ffee00' })`);
  ok('white letters on a medium blue stay white', await p.ev('L.token("text") === "#ffffff" && !Theme.now.light && !Theme.now.moved'), await p.ev('L.token("text")'));
  ok('and can be read everywhere else', await p.ev('["panel", "raised", "hover", "field"].every(k => Colors.ratio(Colors.WHITE, Colors.parse(L.token(k))) >= 4.5)'));
  await p.ev(`L.wear({ bg: '#a0a0a0', ink: '#ffffff' })`);
  ok('where they cannot be read they turn dark, and that is said', await p.ev('Theme.now.light && Theme.now.moved === "dark"'), await p.ev('Theme.now.moved'));
  await p.ev(`L.wear({ theme: 'light', accent: '#ffee00' })`);
  ok('a yellow accent stays yellow where it is a surface', await p.ev('L.token("accent-fill") === "#ffee00" && Theme.now.movedAccent && Colors.ratio(Colors.parse(L.token("accent")), Colors.parse(L.token("bg"))) >= 4.5'), await p.ev('L.token("accent")'));
  await p.ev(`L.wear({ bg: '#ffffff' })`);
  ok('a light background alone brings dark letters', await p.ev('L.token("text") === "#19191b" && !Theme.now.moved && Colors.ratio(Colors.parse(L.token("text")), Colors.WHITE) > Colors.ratio(Colors.parse(L.token("muted")), Colors.WHITE) + 5'), await p.ev('L.token("text") + L.token("muted")'));
  await p.ev('L.fill(60)'); await sleep(200);
  ok('the scrollbar has its colours', await p.ev('getComputedStyle(L.list).scrollbarWidth !== "thin"'));
  await p.ev('L.wear({})');
  ok('without a choice everything is as it was', await p.ev('L.token("bg") === "#202020" && L.token("accent") === "#8ab4f8"'), await p.ev('L.token("bg") + L.token("accent")'));
  await post('/api/prefs', { dock: { theme: 'violet' } });
  const again = await page();
  ok('a new page has the theme before it draws', await again.ev('Theme.first.theme === "violet" && document.head.querySelector("meta[name=theme]").compareDocumentPosition(document.body) === 4'));
  await again.close();
  await post('/api/prefs', { dock: { theme: null } });
});

await test('own rows', null, async (p, ok) => {
  await p.ev(`L.wear = dock => DockDebug.handlers.dock({ dock: Object.assign({ showFeatured: false }, dock) });
    for (let i = 0; i < 6; i++) L.msg('row ' + i, { user: { id: 'u' + i, name: 'user' + i, color: '#ff0000', badges: [{ type: 'moderator', title: 'Mod' }] } });
    L.seen = sel => Array.from(L.list.querySelectorAll(sel)).filter(e => e.getClientRects().length).length;
    L.high = () => L.list.lastElementChild.getBoundingClientRect().height`);
  await p.ev('L.wear({})');
  ok('the text begins right after the name', await p.ev('L.list.lastElementChild.querySelector(".text").getClientRects()[0].top < L.list.lastElementChild.querySelector(".name").getBoundingClientRect().bottom - 4'));
  const tight = await p.ev('L.high()');
  ok('no pictures of people at first', await p.ev('L.seen(".avatar") === 0 && L.seen(".badge") === 6'));
  // The mark of the platform: only while there are several, unless somebody wants it otherwise.
  const marks = () => p.ev('L.seen(".platform-icon")');
  const kick = { key: 'kick:lab', platform: 'kick', channel: 'lab', state: 'ok', text: 'ok', updated: 1 };
  const send = (what, o) => p.ev(`DockDebug.handlers['${what}'](${JSON.stringify(o)})`);
  ok('one platform: no marks', await marks() === 0, await marks());
  await send('status', { ...kick, key: 'bad:kick:?', state: 'error' });
  ok('an address that is no channel changes nothing', await marks() === 0, await marks());
  await send('status', kick);
  ok('a second platform brings them', await marks() === 6, await marks());
  await p.ev('L.wear({ platforms: false })');
  ok('unless they are switched off', await marks() === 0, await marks());
  await send('status-drop', { key: 'kick:lab' });
  await p.ev('L.wear({ platforms: true })');
  ok('"true" from beta.4 is the default of that time', await marks() === 0, await marks());
  await p.ev('L.wear({ platforms: "always" })');
  ok('or always wanted', await marks() === 6, await marks());
  await p.ev('L.wear({})');
  ok('one platform again: they are gone', await marks() === 0, await marks());
  await p.ev('L.wear({ avatars: true, badges: false, platforms: false })');
  ok('pictures instead of badges and marks', await p.ev('L.seen(".avatar") === 6 && L.seen(".badge") === 0 && L.seen(".platform-icon") === 0'));
  await p.ev('L.wear({ compact: false, airy: true })'); const airy = await p.ev('L.high()');
  await p.ev('L.wear({ compact: false })'); const usual = await p.ev('L.high()');
  ok('three densities', airy > usual && usual > tight, [airy, usual, tight].join());
  await p.ev('L.wear({ oneColor: true, accent: "#00ccff" })');
  ok('all names in the accent colour', await p.ev('getComputedStyle(L.list.querySelector(".name")).color') === await p.ev('(() => { const e = document.createElement("i"); e.style.color = "var(--accent)"; document.body.append(e); return getComputedStyle(e).color; })()'));
  await p.ev('L.wear({ rows: "shade" })');
  const grounds = 'new Set(Array.from(L.list.children, e => getComputedStyle(e).backgroundColor))';
  ok('every other row is shaded', await p.ev(grounds + '.size') === 2);
  await p.ev('L.wear({ font: "Georgia", fontSize: 18 })');
  ok('its own font and size', await p.ev('(s => s.fontFamily.includes("Georgia") && s.fontSize === "18px")(getComputedStyle(L.list.querySelector(".text")))'));
  await p.ev('L.wear({})');
  ok('and back', await p.ev('L.high()') === tight);
});

for (const style of ['plates', 'messenger', 'neon', 'terminal', 'classic', 'gravity', 'light', 'novel', 'sides']) {
  await test('like on stream: ' + style, { w: 340 }, async (p, ok) => {
    await wear(style);
    await p.ev(`DockDebug.handlers.filters({ filters: { antispam: { enabled: true, combo: 'count', comboDock: true, comboWindow: 600 }, highlight: { enabled: true, words: [], users: [] } } }); DockDebug.handlers.dock({ dock: { showFeatured: false, look: 'stream' } })`); await sleep(400);
    await p.ev(`L.fill(12); L.a = L.msg('hello from a viewer'); L.b = L.msg('for the new microphone', { event: { type: 'superchat', label: 'Super Chat · $10' } });
      L.c = L.msg('@lab are you there'); L.d = L.msg('', { parts: [{ t: 'emote', id: '1', name: 'Kappa', url: '/favicon.ico', src: 'twitch' }] });
      L.e = L.msg('x'.repeat(300), { user: { id: 'long', name: 'A'.repeat(60), color: '#00ff00', badges: [] } }); L.f = L.msg('gone soon')`); await sleep(200);
    ok('every row wears it', await p.ev('Array.from(L.list.children).every(r => r.classList.contains("dressed"))'));
    ok('name and words are there', await p.ev('/user\\d+/i.test(L.row(L.a).textContent) && L.row(L.a).textContent.includes("hello from a viewer")'), await p.ev('L.row(L.a).textContent'));
    ok('what happened is said once', await p.ev('L.row(L.b).textContent.split("$10").length === 2'), await p.ev('L.row(L.b).textContent'));
    const marked = 'L.row(L.c).classList.contains("hl") && getComputedStyle(L.row(L.c)).boxShadow !== "none"';
    for (let i = 0; i < 40 && !await p.ev(marked); i++) await sleep(50);
    ok('a mention is marked', await p.ev(marked), await p.ev('L.row(L.c).className + " " + getComputedStyle(L.row(L.c)).boxShadow'));
    ok('nothing sticks out', await p.ev('L.list.scrollWidth <= L.list.clientWidth && Array.from(L.list.querySelectorAll(".box, .box *")).every(e => e.getBoundingClientRect().right <= L.list.getBoundingClientRect().right + .5)'));
    ok('letters are large enough', await p.ev('Array.from(L.list.querySelectorAll(".name, .text, .kind, .value, .above, .time")).every(e => parseFloat(getComputedStyle(e).fontSize) >= 10.5)'));
    ok('words can be selected', await p.ev('(() => { const s = getSelection(); s.selectAllChildren(L.row(L.a).querySelector(".text")); const t = s.toString(); s.removeAllRanges(); return t.includes("hello from a viewer"); })()'));
    const at = await p.ev('L.mid(L.row(L.a))'); let moved = 0;
    moved = await Promise.all([p.ev('L.still(L.a, async () => {}, 500)'), p.move(...at)]).then(r => r[0]);
    ok('the pointer moves nothing', moved === 0, moved);
    ok('the quick buttons come', !!(await p.mid('.row-tools button')));
    await p.move(170, 5);
    await p.ev('DockDebug.handlers.del({ id: L.f, reason: { type: "delete" } })'); await sleep(60);
    ok('a deleted one is crossed out', await p.ev('getComputedStyle(L.row(L.f).querySelector(".dimmed") || L.row(L.f).querySelector(".text")).textDecorationLine.includes("line-through")'));
    await p.ev('L.msg("LOL", { rk: "lol" }); L.msg("LOL", { rk: "lol" })'); await sleep(200);
    ok('repeats have their bar', await p.ev('!!document.querySelector(".combo-card .combo-bar") && !document.querySelector(".combo-card.dressed")'));
  });
}
await test('like on stream: changes', null, async (p, ok) => {
  await wear('plates');
  await p.ev('DockDebug.handlers.dock({ dock: { showFeatured: false, look: "stream" } }); L.fill(30); L.look = () => L.list.lastElementChild.className'); await sleep(500);
  const before = await p.ev('L.look()');
  await wear('neon'); await sleep(700);
  ok('another style of the chat is taken over by itself', await p.ev('L.look()') !== before, before);
  ok('and it still follows', await p.ev('L.fromEnd()') < 2);
  ok('nothing of the old one stays', await p.ev('Array.from(document.querySelectorAll("head > style")).filter(s => s.textContent.includes(".dr")).length') === 1);
  const made = await post('/api/styles', { name: 'CSS', look: { css: '.msg { color: red }' } });
  await wear(made.id); await sleep(700);
  ok('a page of its own cannot be copied: the ordinary look', await p.ev('!document.querySelector(".dressed") && L.list.children.length === 30'), made.id);
  await wear(''); await post('/api/styles', { delete: made.id });
  await p.ev('DockDebug.handlers.dock({ dock: { showFeatured: false } })'); await sleep(200);
  ok('back to the ordinary look', await p.ev('!document.querySelector(".dressed") && !DockDebug.chat.list.closest(".theme-dressed")'));
});

await test('like on stream: glass on a light theme', null, async (p, ok) => {
  await wear('frost');
  await p.ev(`DockDebug.handlers.dock({ dock: { showFeatured: false, look: 'stream', theme: 'light' } }); L.fill(30);
    L.b = L.msg('for the new microphone', { event: { type: 'sub', label: 'Sub' } }); L.c = L.msg('@lab are you there')`); await sleep(500);
  const white = 'getComputedStyle(r.querySelector(".text")).color === "rgb(255, 255, 255)"';
  ok('gets denser, and its letters stay white', await p.ev(`Array.from(L.list.children).every(r => ${white})`));
  const built = await p.ev(`(async () => { let n = 0; const o = new MutationObserver(list => { for (const r of list) n += r.addedNodes.length; }); o.observe(L.list, { childList: true });
    DockDebug.handlers.dock({ dock: { showFeatured: false, look: 'stream', theme: 'beige' } }); await new Promise(r => setTimeout(r, 200)); o.disconnect(); return n; })()`);
  ok('another theme builds every row once', built === await p.ev('L.list.children.length'), built);
  await wear('');
});

// Outside OBS the theme goes by the system, and a frame would take the page around it for the system.
await test('the theme in a frame', { more: '&host=standalone' }, async (p, ok) => {
  await p.cmd('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] });
  await post('/api/prefs', { dock: { bg: '#ffffff' } }); await sleep(300);
  await p.clickOn('#btn-settings');
  const inside = js => p.ev(`document.querySelector('iframe.settings-frame').contentWindow.eval(${JSON.stringify(js)})`);
  for (let i = 0; i < 100 && !await inside('!!window.Settings && document.readyState === "complete"').catch(() => false); i++) await sleep(60);
  await inside('location.hash = "#dockprefs"');
  for (let i = 0; i < 100 && !await inside('document.querySelector(".st-dock-sample").contentDocument.querySelectorAll(".msg").length === 8').catch(() => false); i++) await sleep(60);
  const text = 'Theme.now.id + getComputedStyle(document.documentElement).getPropertyValue("--text").trim()';
  const all = [await p.ev(text), await inside(text), await inside(`document.querySelector(".st-dock-sample").contentWindow.eval('${text}')`)];
  ok('is the same in the panel, in its settings and in the sample', new Set(all).size === 1 && all[0].startsWith('dark'), all.join());
  await post('/api/prefs', { dock: { bg: null } });
});

await test('its settings', { w: 340, h: 900 }, async (p, ok) => {
  await p.clickOn('#btn-settings');
  const inside = js => p.ev(`document.querySelector('iframe.settings-frame').contentWindow.eval(${JSON.stringify(js)})`);
  const until = async js => { for (let i = 0; i < 100; i++) { if (await inside(js).catch(() => false)) return true; await sleep(60); } return false; };
  await until('!!window.Settings && document.readyState === "complete"');
  await inside('location.hash = "#dockprefs"');
  ok('the sample is drawn', await until('(f => !!f && f.contentDocument.querySelectorAll(".msg").length === 8)(document.querySelector(".st-dock-sample"))'));
  ok('nothing is cut off', await inside('document.documentElement.scrollWidth <= innerWidth'));
  const emote = '.st-dock-sample").contentDocument.querySelector(".emote").getBoundingClientRect()';
  await until(`document.querySelector("${emote}.height > 5`);
  const small = await inside(`document.querySelector("${emote}.height`);
  await inside('(r => { r.value = 200; r.dispatchEvent(new Event("input")); r.dispatchEvent(new Event("change")); })(document.getElementById("dock-emotes"))'); await sleep(500);
  ok('larger emotes show in the sample, whole', await inside(`(e => e.height > ${small} * 1.8 && e.bottom <= document.querySelector(".st-dock-sample").clientHeight)(document.querySelector("${emote})`), small);
  await inside('document.querySelector("input[value=beige]").click()'); await sleep(500);
  const bg = 'Theme.now.bg === "#f3eadb"';
  ok('a theme is on at once: here, in the sample, in the panel', await inside(bg) && await inside(`document.querySelector(".st-dock-sample").contentWindow.eval('${bg}')`) && await p.ev(bg));
  // No answer about the style: asked once, and again only when something has changed.
  await inside('Api.asked = 0; Api.realGet = Api.get; Api.get = path => (path.includes("on-stream") ? (Api.asked++, Promise.resolve({ ok: false, error: "no" })) : Api.realGet(path))');
  await inside('document.querySelector("input[name=dockLook][value=stream]").click()'); await sleep(600);
  ok('a question without an answer is not repeated', await inside('Api.asked === 1'), await inside('Api.asked'));
  await inside('Api.get = Api.realGet'); await wear('plates');
  ok('the sample looks like the stream', await until('document.querySelector(".st-dock-sample").contentDocument.querySelectorAll(".msg.dressed").length === 8'));
  await inside('document.querySelector(".st-dock-reset button").click()'); await sleep(500);
  ok('and all of it is taken back', await inside('Theme.now.bg === "#202020" && document.querySelector("input[name=dockLook][value=\\"\\"]").checked') && await p.ev('Theme.now.bg === "#202020"'));
  const kept = (await (await fetch(URL0 + '/api/prefs')).json()).dock;
  ok('nothing of it is kept', !('theme' in kept) && !('look' in kept), JSON.stringify(kept));
});

console.log(JSON.stringify({ passed, failed }, null, 1));
process.exit(failed.length ? 1 : 0);
