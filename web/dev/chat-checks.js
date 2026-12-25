// Dev only: behaviour checks of the overlay chat, run inside web/dev/chat-lab.html.
//   node web/dev/shot.mjs --url "http://127.0.0.1:8100/dev/chat-lab.html" --out x.png --eval "$(cat web/dev/chat-checks.js)"
// Returns { failed: [...], passed: n }. Each check builds its own chat in a detached box.
(async () => {
  const wait = ms => new Promise(r => setTimeout(r, ms));
  const failed = [];
  let passed = 0;
  const check = (name, ok, detail) => { if (ok) passed++; else failed.push(name + (detail ? ' :: ' + detail : '')); };
  let n = 0;
  const msg = (text, extra) => Object.assign({ id: 'c' + (++n), ts: Date.now(), platform: 'twitch', channel: 'lab',
    user: { id: String(1000 + n), name: 'user' + n, color: '#7aa2ff' }, parts: [{ t: 'text', v: text }] }, extra || {});
  function make(look, filters) {
    const box = document.createElement('div');
    box.style.cssText = 'position:absolute;left:0;top:0;width:400px;height:500px';
    document.body.appendChild(box);
    const chat = Chat.create(box, { mode: 'overlay' });
    chat.init({ history: [] }, { look: Object.assign({ anim: 'none' }, look) });
    chat.setFilters(Object.assign({ antispam: { combo: 'count', comboWindow: 600 } }, filters));
    return { box, chat, rows: () => Array.from(box.querySelectorAll('.chat-list > .msg')), done: () => { chat.destroy && chat.destroy(); box.remove(); } };
  }

  // 1. combo: the first message stays, repeats go to the card and count
  {
    const c = make({});
    c.chat.add(msg('hello'));
    for (let i = 0; i < 6; i++) c.chat.add(msg('KEKW', { rk: 'k' }));
    await wait(80);
    const card = c.box.querySelector('.combo-card');
    check('combo: one row for the repeated text', c.rows().filter(r => r.textContent.includes('KEKW')).length === 1, String(c.rows().length));
    check('combo: card counts the repeats', !!card && /6/.test(card.querySelector('.combo-num').textContent), card && card.textContent);
    check('combo: card has no stripe and no author', !!card && !card.querySelector('.bar') && getComputedStyle(card.querySelector('.meta')).display === 'none');
    check('combo: tier 2 at six', !!card && card.classList.contains('t2'));
    c.chat.clearAll();
    await wait(30);
    check('combo: clear removes the card', !c.box.querySelector('.combo-card'));
    c.done();
  }
  // 2. combo modes row / hide / off
  for (const [mode, rows, counter] of [['row', 1, true], ['hide', 1, false], ['off', 4, false]]) {
    const c = make({}, { antispam: { combo: mode, comboWindow: 600 } });
    for (let i = 0; i < 4; i++) c.chat.add(msg('GG', { rk: 'g' }));
    await wait(60);
    check('combo mode ' + mode + ': rows', c.rows().length === rows, String(c.rows().length));
    check('combo mode ' + mode + ': counter in the row', !!c.box.querySelector('.chat-list .combo') === counter);
    check('combo mode ' + mode + ': no card', !c.box.querySelector('.combo-card'));
    c.done();
  }
  // 3. the combo card leaves after comboSec
  {
    const c = make({ comboSec: 2 });
    c.chat.add(msg('a', { rk: 'x' })); c.chat.add(msg('a', { rk: 'x' }));
    await wait(100);
    const had = !!c.box.querySelector('.combo-card');
    await wait(2500);
    check('combo: leaves after its time', had && !c.box.querySelector('.combo-card'));
    c.done();
  }
  // 4. events: highlighted, plain, hidden, per kind
  {
    const c = make({ evPaid: 'show', evSubs: 'hide', evRaids: 'plain', evOther: 'show' });
    c.chat.add(msg('thanks', { event: { type: 'superchat', label: 'Super Chat' } }));
    c.chat.add(msg('sub text', { event: { type: 'sub', label: 'Sub' } }));
    c.chat.add(msg('raid text', { event: { type: 'raid', label: 'Raid' } }));
    c.chat.add(msg('', { event: { type: 'raid', label: 'Raid' }, parts: [] }));
    c.chat.add(msg('note', { event: { type: 'announce', label: 'Announcement' } }));
    await wait(60);
    const r = c.rows();
    check('events: four rows (sub hidden, empty plain raid hidden)', r.length === 3, String(r.length));
    check('events: donation highlighted', !!r[0] && r[0].classList.contains('ev-superchat'));
    check('events: raid as a plain message', !!r[1] && !r[1].classList.contains('event') && r[1].textContent.includes('raid text'));
    check('events: other kinds follow evOther', !!r[2] && r[2].classList.contains('event'));
    c.done();
  }
  // 5. legacy "events: false" means plain for every kind
  {
    const c = make({ events: false });
    c.chat.add(msg('thanks', { event: { type: 'superchat', label: 'Super Chat' } }));
    await wait(40);
    check('events: the old single switch still works', c.rows().length === 1 && !c.rows()[0].classList.contains('event'));
    c.done();
  }
  // 6. typewriter ends with the full text and no leftovers
  {
    const c = make({ anim: 'type', animSpeed: 'fast' });
    const text = 'Привет всем, как дела? 👨‍👩‍👧 ok';
    c.chat.add(msg(text));
    await wait(120);
    const row = c.rows()[0];
    const mid = row ? row.querySelector('.text').textContent : '';
    await wait(2600);
    check('typewriter: all text laid out from the start', mid === text, mid);
    check('typewriter: finishes clean', !!row && row.querySelector('.text').textContent === text && !row.querySelector('.ty-rest, .ty-h'));
    c.done();
  }
  // 7. a rush of messages is shown without motion
  {
    const c = make({ anim: 'left' });
    for (let i = 0; i < 12; i++) c.chat.add(msg('m' + i));
    await wait(60);
    const r = c.rows();
    check('rush: all rows shown', r.length === 12, String(r.length));
    check('rush: the late ones do not animate', !r[11].classList.contains('enter') && r[0].classList.contains('enter') === true || !r[0].classList.contains('enter'));
    c.done();
  }
  // 8. turning an entrance on later does not replay old rows
  {
    const c = make({ anim: 'none' });
    for (let i = 0; i < 3; i++) c.chat.add(msg('old' + i));
    await wait(40);
    c.chat.setLook(Object.assign({}, c.chat.look, { anim: 'fly' }));
    await wait(40);
    check('entrance: old rows stay still when it is switched on', c.rows().every(r => !r.classList.contains('enter')));
    c.done();
  }
  // 9. stripe: shapes, sides, colours
  {
    const c = make({ accent: 'custom', accentColor: '#ff0000', accentSide: 'both', accentShape: 'edge', accentWidth: 6, radius: 20 });
    c.chat.add(msg('striped'));
    await wait(40);
    const bar = c.box.querySelector('.chat-list .msg > .bar');
    const cs = bar && getComputedStyle(bar);
    check('stripe edge: both borders', !!cs && cs.borderLeftWidth === '6px' && cs.borderRightWidth === '6px' && cs.borderLeftColor === 'rgb(255, 0, 0)', cs && cs.borderLeftWidth + ' ' + cs.borderLeftColor);
    check('stripe edge: nothing drawn on top or bottom', !!cs && cs.borderTopWidth === '0px' && cs.borderBottomWidth === '0px');
    c.chat.setLook(Object.assign({}, c.chat.look, { accentShape: 'bar', accentSide: 'right' }));
    await wait(40);
    const bar2 = c.box.querySelector('.chat-list .msg > .bar');
    check('stripe bar: only the right bar', getComputedStyle(bar2, '::before').display === 'none' && getComputedStyle(bar2, '::after').display !== 'none' && getComputedStyle(bar2).borderLeftWidth === '0px');
    c.chat.setLook(Object.assign({}, c.chat.look, { accent: 'none' }));
    await wait(40);
    check('stripe: none hides it', getComputedStyle(c.box.querySelector('.chat-list .msg > .bar')).display === 'none');
    c.done();
  }
  // 10. avatars: a letter at once, off by default, none for samples
  {
    const c = make({ avatars: true });
    c.chat.add(msg('hi', { platform: 'kick', user: { name: 'Очень_длинный', color: '#fff' } }));
    c.chat.add(msg('hi', { test: true }));
    await wait(40);
    const a = c.box.querySelectorAll('.chat-list .avatar');
    check('avatars: every row has its place', a.length === 2, String(a.length));
    check('avatars: no lookup for names that cannot be real, nor for tests', !a[0].querySelector('img') && !a[1].querySelector('img'));
    check('avatars: the letter', a[0].textContent === 'О', a[0].textContent);
    const d = make({});
    d.chat.add(msg('hi'));
    await wait(30);
    check('avatars: off by default', !d.box.querySelector('.avatar'));
    d.done(); c.done();
  }
  // 11. text size of one source, and what it shows
  {
    const c = make({ size: 20, zoom: 150, parts: 'cards' });
    c.chat.add(msg('x'));
    await wait(40);
    check('zoom: text size scaled', getComputedStyle(c.box).fontSize === '30px', getComputedStyle(c.box).fontSize);
    check('parts cards: messages not shown', c.rows().every(r => getComputedStyle(r).display === 'none'));
    c.done();
  }
  // 12. the spotlight can be turned off as a whole
  {
    const c = make({ featured: 'top', featuredOn: false });
    const m = msg('look at this');
    c.chat.add(m);
    c.chat.setFeatured({ current: m });
    await wait(60);
    check('spotlight off: no card', !c.box.querySelector('.chat-featured .msg'));
    c.chat.setLook(Object.assign({}, c.chat.look, { featuredOn: true }));
    c.chat.setFeatured({ current: m });
    await wait(60);
    check('spotlight on: card shown', !!c.box.querySelector('.chat-featured .msg'));
    c.done();
  }
  // 13. a kept place exists while empty
  {
    const c = make({ comboLayout: 'reserve', comboSpace: 20, featLayout: 'reserve', featSpace: 30, featured: 'top' });
    await wait(40);
    const cb = c.box.querySelector('.chat-combos'), fb = c.box.querySelector('.chat-featured');
    check('reserve: both places exist empty', !!cb && !!fb);
    check('reserve: they take their share', !!cb && Math.abs(cb.offsetHeight - 100) <= 2 && Math.abs(fb.offsetHeight - 150) <= 2, cb && cb.offsetHeight + ' ' + (fb && fb.offsetHeight));
    c.done();
  }
  // 13b. a card taller than its kept place is not cut off, at the top or at the bottom
  for (const pos of ['top', 'bottom']) {
    const c = make({ comboLayout: 'reserve', comboSpace: 5, comboPos: pos, comboSec: 30 });
    c.chat.add(msg('a long repeated message that takes two lines in a narrow chat for sure', { rk: 'tall' + pos }));
    c.chat.add(msg('a long repeated message that takes two lines in a narrow chat for sure', { rk: 'tall' + pos }));
    await wait(120);
    const box = c.box.querySelector('.chat-combos'), card = c.box.querySelector('.combo-card');
    const b = box && box.getBoundingClientRect(), k = card && card.getBoundingClientRect();
    check('reserve ' + pos + ': a tall card is whole', !!k && k.top >= b.top - .5 && k.bottom <= b.bottom + .5 && k.height > 25,
      k && (Math.round(k.top) + '..' + Math.round(k.bottom) + ' in ' + Math.round(b.top) + '..' + Math.round(b.bottom)));
    c.done();
  }
  // 14. a partner's chat: marked, plain, hidden
  {
    const c = make({ via: 'mark' });
    c.chat.add(msg('from a partner', { via: { room: '1', name: 'partner' } }));
    await wait(40);
    check('via: marked', !!c.box.querySelector('.chat-list .via'));
    c.chat.setLook(Object.assign({}, c.chat.look, { via: 'hide' }));
    await wait(40);
    check('via: hidden', c.rows().length === 0);
    c.done();
  }
  // 15. a third combo takes the room of the oldest: the chat it pushes does not move
  {
    const c = make({ anim: 'fade', comboSec: 30 });
    for (let i = 0; i < 12; i++) c.chat.add(msg('line ' + i));
    const hit = rk => { c.chat.add(msg('t' + rk, { rk })); c.chat.add(msg('t' + rk, { rk })); };
    hit('a'); await wait(40); hit('b'); await wait(600);
    const list = c.box.querySelector('.chat-list');
    const before = list.getBoundingClientRect().height;
    hit('c');
    let worst = 0;
    for (let i = 0; i < 8; i++) { await wait(45); worst = Math.max(worst, Math.abs(list.getBoundingClientRect().height - before)); }
    await wait(200);
    check('combo: a third takes the room of the oldest', c.box.querySelectorAll('.combo-card').length === 2 && c.box.querySelectorAll('.combo-slot').length === 2,
      c.box.querySelectorAll('.combo-card').length + ' cards, ' + c.box.querySelectorAll('.combo-slot').length + ' slots');
    check('combo: the chat does not move when a third comes', worst <= 2, worst + ' px');
    c.done();
  }
  // 16. a card opens and closes smoothly: the chat glides, it does not jump
  {
    const c = make({ anim: 'fade', comboSec: 2 });
    for (let i = 0; i < 12; i++) c.chat.add(msg('line ' + i));
    const list = c.box.querySelector('.chat-list');
    const full = list.getBoundingClientRect().height;
    c.chat.add(msg('one', { rk: 'q' })); c.chat.add(msg('one', { rk: 'q' }));
    await wait(100);
    const mid = list.getBoundingClientRect().height;
    await wait(400);
    const open = list.getBoundingClientRect().height;
    check('combo: the card opens gradually', mid < full && mid > open, full + ' > ' + mid + ' > ' + open);
    await wait(1700);
    const closing = list.getBoundingClientRect().height;
    await wait(500);
    check('combo: the card closes gradually and the room is given back', closing > open && closing < full && list.getBoundingClientRect().height === full && !c.box.querySelector('.chat-combos'),
      open + ' < ' + closing + ' < ' + full + ', now ' + list.getBoundingClientRect().height);
    c.done();
  }
  // 17. a busy chat: the room of a card that left is kept, the next combo appears in it
  {
    const c = make({ anim: 'fade', comboSec: 2 });
    for (let i = 0; i < 12; i++) c.chat.add(msg('line ' + i));
    const hit = rk => { c.chat.add(msg('t' + rk, { rk })); c.chat.add(msg('t' + rk, { rk })); };
    hit('a'); hit('b'); hit('c');
    await wait(700);
    const list = c.box.querySelector('.chat-list');
    const two = list.getBoundingClientRect().height;
    await wait(2000); // both cards have left
    check('busy: the cards left', c.box.querySelectorAll('.combo-card').length === 0);
    check('busy: their room is kept', c.box.querySelectorAll('.combo-slot').length === 2 && Math.abs(list.getBoundingClientRect().height - two) <= 1,
      c.box.querySelectorAll('.combo-slot').length + ' slots, ' + list.getBoundingClientRect().height + ' vs ' + two);
    hit('d');
    await wait(120);
    check('busy: the next combo appears in the kept room', c.box.querySelectorAll('.combo-slot').length === 2 && c.box.querySelectorAll('.combo-card').length === 1
      && Math.abs(list.getBoundingClientRect().height - two) <= 1, list.getBoundingClientRect().height + ' vs ' + two);
    await wait(8200); // d left (2 s), its room was kept (5 s) and closed
    check('busy: the kept room is given back when the combos stop', !c.box.querySelector('.chat-combos'), String(c.box.querySelectorAll('.combo-slot').length));
    c.done();
  }
  // 18. the own chat (dock): repeats go to a combo card above the messages when asked to
  {
    const box = document.createElement('div');
    box.style.cssText = 'position:absolute;left:0;top:0;width:360px;height:500px';
    document.body.appendChild(box);
    const chat = Chat.create(box, { mode: 'dock' });
    chat.init({ history: [] }, { look: {} });
    chat.setFilters({ antispam: { combo: 'count', comboWindow: 600, comboDock: true } });
    chat.add(msg('hello'));
    for (let i = 0; i < 4; i++) chat.add(msg('KEKW', { rk: 'dk' }));
    await wait(120);
    const rowsNow = () => box.querySelectorAll('.chat-list > .msg').length;
    const card = box.querySelector('.chat-combos .combo-card');
    check('dock combo: one row and a card', rowsNow() === 2 && !!card && /4/.test(card.querySelector('.combo-num').textContent), rowsNow() + ' rows');
    chat.setFilters({ antispam: { combo: 'count', comboWindow: 600, comboDock: false } });
    await wait(120);
    check('dock combo off: every message and no card', rowsNow() === 5 && !box.querySelector('.combo-card'), rowsNow() + ' rows');
    // spam is pale in the own chat, and hidden while the combo is on
    chat.setFilters({ antispam: { enabled: true, combo: 'count', comboWindow: 600, comboDock: false } });
    chat.add(msg('flood', { spam: 'flood' }));
    await wait(80);
    const withSpam = rowsNow();
    chat.setFilters({ antispam: { enabled: true, combo: 'count', comboWindow: 600, comboDock: true } });
    await wait(120);
    check('dock combo on: spam is not shown', withSpam === 6 && !Array.from(box.querySelectorAll('.chat-list > .msg')).some(r => r.textContent.includes('flood')), withSpam + ' rows before');
    box.remove();
  }
  // 19. the page address may change the look, but never bring CSS
  {
    const look = Chat.lookFromQuery(new URLSearchParams('theme=cards&size=28&css=body%7Bbackground%3Aurl(https%3A%2F%2Fexample.com%2F)%7D'));
    check('address: look keys, no CSS', look.theme === 'cards' && look.size === 28 && !('css' in look), JSON.stringify(look));
  }
  // 20. a replacement for a symbol smiley leaves links whole
  {
    const F = StreamFilters.compile({ rules: [{ id: '1', pattern: ':/', image: { url: 'https://example.com/a.png' } }, { id: '2', pattern: '🔥', image: { url: 'https://example.com/b.png' } }] });
    const run = v => StreamFilters.apply([{ t: 'text', v }], F).parts.map(p => (p.t === 'text' ? p.v : '[]')).join('');
    for (const [v, want] of [['look https://youtu.be/abc', 'look https://youtu.be/abc'], ['hm :/ ok', 'hm [] ok'], ['ok:/', 'ok[]'],
      [':/ https://youtu.be/abc :/', '[] https://youtu.be/abc []'], ['https://youtu.be/abc🔥', 'https://youtu.be/abc[]']]) check('replacement: ' + v, run(v) === want, run(v));
  }
  // 21. the own chat keeps mentions and events beyond its row limit, and every row keeps its message
  {
    const box = document.createElement('div');
    box.style.cssText = 'position:absolute;left:0;top:0;width:360px;height:500px';
    document.body.appendChild(box);
    const chat = Chat.create(box, { mode: 'dock', max: 50 });
    chat.init({ history: [], me: ['lab'] }, { look: {} });
    chat.setFilters({ highlight: { enabled: true, words: [] } });
    const ask = msg('@lab are you there');
    chat.add(ask);
    chat.add(msg('', { event: { type: 'raid', label: 'Raid' } }));
    for (let i = 0; i < 700; i++) { chat.add(msg('line ' + i)); if (i === 630) await wait(100); }
    await wait(200);
    const all = Array.from(box.querySelectorAll('.chat-list > .msg'));
    check('dock: the mention and the event are still there', all.length === 52 && all[0].dataset.id === ask.id && all[0].classList.contains('past') && all[1].classList.contains('past') && !all[2].classList.contains('past'), all.length + ' rows');
    check('dock: every row has its message', all.every(r => chat.message(r.dataset.id)) && chat.store.length < 620, chat.store.length + ' messages');
    chat.rerender();
    const again = Array.from(box.querySelectorAll('.chat-list > .msg'));
    check('dock: the same rows after a rebuild', again.length === 52 && again[0].dataset.id === ask.id && again[0].classList.contains('past'), again.length + ' rows');
    chat.setMe(['somebody']); // no longer a mention
    check('dock: an old row that is no mention any more leaves', !chat.row(ask.id));
    box.remove();
  }
  return { passed, failed };
})()
