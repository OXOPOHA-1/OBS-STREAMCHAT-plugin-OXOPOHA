// Settings section "Chat on stream": a live picture of the chat stays on top; below it are the ready styles, everything
// that can be changed about the one in use, and the chats in OBS.
//
// What is changed here is a design (js/look/model.js). It is shown at once and saved a moment later; a ready style is
// never changed itself, the first change makes a copy of it that belongs to the user.
(function () {
  'use strict';
  const { h, icon } = Settings;
  const P = window.LookParts;
  const L = window.LookModel;
  const t = (key, params) => I18n.t('look.' + key, params);
  const SAVE_AFTER = 400;
  // Messages that most people want to look different, and signs for all of them.
  const USUAL = ['paid', 'subs', 'moderators', 'mentions', 'raids'];
  const RULE_ICON = { paid: 'star', events: 'star', subs: 'users', raids: 'zap', rewards: 'bell', notices: 'bell', mentions: 'message', moderators: 'shield', vips: 'star', subscribers: 'users', me: 'user', loud: 'text', words: 'hash', people: 'user' };
  const WIDE = 860; // px of this page from which the settings stand beside the picture
  // White on a light game cannot be seen: with these in the air the example has a dark one, unless somebody chose another.
  const PALE_AIR = ['snow', 'rain', 'bubbles', 'stars', 'embers', 'fireflies'];
  const LEAVING = 700; // ms: a movement of leaving that is only shown takes at least this long, or nobody would see it
  // The streamer has no name in the samples, and nobody uses the words of a rule there: messages of these people stand
  // in for those that such a rule is about.
  const STAND_IN = { people: ['OXOPOHA', 'Kaktoos_', 'Macksos', 'Va0ne', 'ileacoool', 'Jebochka'] };

  // What a design calls those parts that can be left out.
  const SHOWN_AS = { name: 'name', avatar: 'avatar', icon: 'icon', badge: 'badges', time: 'time' };

  // Kept while the page is open, and what is worth keeping longer in the browser's storage.
  const keep = { tab: 'styles', scene: 'day', sceneOwn: false, tall: 0, pace: 'calm', sheet: 'effects', part: 'name' };
  try { Object.assign(keep, JSON.parse(localStorage.getItem('look.page') || '{}')); } catch (e) { /* nothing kept */ }
  const store = () => { try { localStorage.setItem('look.page', JSON.stringify(keep)); } catch (e) { /* not possible here */ } };

  let schema = null;
  let fonts = null;
  let V = null;
  const designs = new Map(); // of ready styles, which never change
  const STEPS = 'look.steps', STEPS_KEPT = 40, CHATS_KEPT = 4;
  const steps = new Map(); // what "undo" knows, for each chat: it is still there when somebody comes back to this page
  let leaving = null; // the page is gone, but what was changed on it is still being saved

  const isOwn = ref => /^u_/.test(ref || '');
  const presetOf = ref => (V.data.presets || []).find(p => p.id === String(ref || '').split('/')[0]) || null;
  const ownOf = id => (V.data.styles || []).find(s => s.id === id) || null;

  // ---------------------------------------------------------------- which chat
  const sources = () => (V && V.sources) || [];
  const target = () => sources().find(s => s.id === V.target) || null;
  // The style of the chat that is being worked on.
  function wantedRef() {
    const s = target() || (sources().length === 1 ? sources()[0] : null);
    return (s && s.style) || V.data.defaultStyle;
  }
  function nameOf(ref) {
    const own = ownOf(ref);
    if (own) return own.name;
    const p = presetOf(ref);
    if (!p) return ref;
    const theme = (p.themes || []).find(x => p.id + '/' + x.id === ref);
    return theme ? p.name + ' · ' + theme.name : p.name;
  }

  // ---------------------------------------------------------------- reading and writing
  function take(answer) {
    if (!answer || !Array.isArray(answer.styles)) return;
    V.data = { styles: answer.styles, presets: answer.presets || V.data.presets, groups: answer.groups || V.data.groups,
      defaultStyle: answer.defaultStyle || V.data.defaultStyle };
  }
  const failed = r => V.ctx.toast((r && r.error) || I18n.t('common.error.generic'), { kind: 'error' });

  async function load() {
    const my = V;
    if (leaving) await leaving;
    if (V !== my) return;
    const [styles, list, chats] = await Promise.all([
      Api.get('/api/styles'), schema || Api.get('/api/styles/schema'), Api.get('/api/chat-sources')]);
    if (V !== my) return;
    if (!styles || !Array.isArray(styles.presets) || !list || list.ok === false) {
      V.el.textContent = '';
      V.el.appendChild(h('div.empty', [icon('palette', 24), h('p', { text: (styles && styles.error) || I18n.t('common.error.load') }),
        h('button.btn', { type: 'button', i18n: 'common.retry', on: { click: load } })]));
      return;
    }
    schema = list;
    V.M = L.create(schema);
    V.data = { styles: [], presets: [], groups: [], defaultStyle: '' };
    take(styles);
    if (chats && Array.isArray(chats.sources)) V.sources = chats.sources;
    aim();
    build();
    if (V.ctx.at === 'obs' || V.ctx.at === 'styles') keep.tab = V.ctx.at;
    await open(wantedRef());
    if (V === my && V.ctx.at) visit(V.ctx.at);
  }

  // A place somebody was sent to from another page: a tab, or a part of the chat. The way back leads there.
  function visit(place) {
    if (!V.M) return;
    V.trail = [];
    goTo(place);
  }
  function goTo(place) {
    if (V.tabs[place]) { if (keep.tab !== place) turn(place); return; }
    if (P.EFFECT_OF[place]) {
      V.view = { kind: 'all' };
      V.scope = '';
      keep.sheet = 'effects';
      V.folds = new Set([foldOf(P.EFFECT_OF[place])]);
      show(V.view);
      into();
      return;
    }
    const part = P.find(place);
    if (!part) return;
    V.scope = part.scope || '';
    show({ kind: 'part', id: place });
  }

  // The design of a ready style.
  async function readyDesign(ref) {
    if (!designs.has(ref)) {
      const r = await Api.get('/api/styles/design?id=' + encodeURIComponent(ref));
      if (!r || !r.design) return {};
      designs.set(ref, r.design);
    }
    return designs.get(ref);
  }

  // ---------- one step back ----------
  // Everything that is done here is one list of steps, whatever it changed: { table, design, zooms, worn }. `table` is the
  // style that was on the table: { id }, the same object while it is the same one, also when a ready style becomes a copy.
  // zooms: the sizes of the chats; worn: which style each of them has.
  // The only chat keeps its steps when a second one comes.
  const chatKey = () => V.target || (sources().length === 1 ? sources()[0].id : '');
  function stateNow(table, design) {
    const token = ref => (ref === table.id ? table : ref);
    return { table, design, zooms: Object.fromEntries(sources().map(s => [s.id, Number(s.zoom) || 100])),
      worn: { all: token(V.data.defaultStyle), chats: sources().map(s => [s.id, token(s.style || '')]) } };
  }
  // The design of the current step, and what the page asks about the steps.
  const past = list => ({
    list,
    get now() { return list.now.design; },
    get back() { return list.back; },
    get forth() { return list.forth; },
    get table() { return list.now.table; },
    push(design, key, time) { list.push(Object.assign({}, list.now, { design }), key, time); },
  });
  // The steps go on when the page is opened again and nobody has changed anything meanwhile.
  function resume(ref, design) {
    const list = steps.get(chatKey());
    // The program may have written the same design down in another way.
    const { table, design: last } = (list && list.now) || {};
    const fits = list && table.id === ref && (L.same(last, design) || (table.saved && table.saved.of === last && L.same(table.saved.as, design)));
    if (!fits) {
      // Changed from elsewhere: that is one more step.
      if (list && table.id === ref) list.push(stateNow(table, design), '', 0);
      else steps.set(chatKey(), L.history(stateNow({ id: ref }, design), 0));
    }
    return past(steps.get(chatKey()));
  }

  function keepSteps() {
    const chats = Array.from(steps).slice(-CHATS_KEPT).map(([chat, list]) => {
      const { states, now } = list.last(STEPS_KEPT);
      const tables = [];
      const number = x => { if (!x || x.id === undefined) return x; if (!tables.includes(x)) tables.push(x); return { table: tables.indexOf(x) }; };
      const written = states.map(s => ({ table: number(s.table), design: s.table.saved && s.table.saved.of === s.design ? s.table.saved.as : s.design, zooms: s.zooms,
        worn: { all: number(s.worn.all), chats: s.worn.chats.map(([id, x]) => [id, number(x)]) } }));
      return [chat, { tables: tables.map(x => x.id), states: written, now }];
    });
    try { localStorage.setItem(STEPS, JSON.stringify(chats)); } catch (e) { /* no room: they are kept until the page is closed */ }
  }
  try {
    for (const [chat, { tables, states, now }] of JSON.parse(localStorage.getItem(STEPS) || '[]')) {
      const own = tables.map(id => ({ id }));
      const ref = x => (x && x.table !== undefined ? own[x.table] : x);
      steps.set(chat, L.history(states.map(s => ({ table: ref(s.table), design: s.design, zooms: s.zooms, worn: { all: ref(s.worn.all), chats: s.worn.chats.map(([id, x]) => [id, ref(x)]) } })), 0, now));
    }
  } catch (e) { steps.clear(); }

  // Puts a style on the table. `how`: 'step' = as one more step that can be taken back, 'undo' = it is such a step itself.
  async function open(ref, how) {
    const my = V;
    const own = ownOf(ref);
    // Another set of colours of the same style is not another style: the page stays as it is.
    const other = V.ref === undefined || presetOf(V.ref) !== presetOf(ref) || (V.ref !== ref && isOwn(ref));
    V.ref = ref;
    V.css = !!(own && !own.design && own.look);
    const from = own ? own.from || '' : ref;
    const first = presetOf(from) ? await readyDesign(from) : {};
    if (V !== my || V.ref !== ref) return;
    // The controls on the page belong to the style before: they must not take this one for a change of theirs.
    V.drawn = [];
    V.from = from;
    V.first = first;
    V.firstKind = V.M.read(first, '', 'flow.kind');
    const design = (own && own.design) || first;
    if (how === 'step' && V.past) V.past.list.push(stateNow({ id: ref }, design), '', 0);
    else if (how !== 'undo' || !V.past) V.past = resume(ref, design);
    V.dirty = false;
    forgetRule();
    if (!V.picture) startPicture();
    else drawDraft();
    // Another style begins with its own page. It may not even have the part that was open.
    if (other || !['all', 'part'].includes(V.view.kind)) {
      V.view = { kind: 'all' };
      V.scope = '';
      V.trail = [];
      choose(null);
    }
    if (other) V.folds = new Set();
    render();
    if (!V.opened && keep.tab === 'styles') V.gallery.show();
    V.opened = true;
  }

  // A style with CSS of its own has no design: the picture then says that only a browser can show it.
  const drawDraft = () => V.picture.draft(V.css ? null : asShown(V.past.now));
  // The design as the picture has it: what only an example needs is changed in it.
  function asShown(design) {
    const { standIn } = V;
    if (standIn && V.M.items(design, 'special').some(r => r.id === standIn.id)) design = V.M.write(design, '', 'special.#' + standIn.id + '.when', standIn.when);
    const ms = V.slowly && V.M.read(design, V.scope, 'motion.leave.ms');
    return ms && ms < LEAVING ? V.M.write(design, V.scope, 'motion.leave.ms', LEAVING) : design;
  }
  // Opens the style of the chat if another one is open. Says whether it did.
  function follow() {
    if (V.stepping || V.saving || V.dirty || wantedRef() === V.ref) return false;
    open(wantedRef());
    return true;
  }

  // Gives the chat (or all of them) this style.
  async function use(ref) {
    const one = target();
    await flush();
    const my = V;
    if (!my || my.stepping || ref === my.ref) return;
    const { list } = my.past;
    list.now.worn = stateNow(list.now.table, null).worn;
    my.stepping = true;
    try { await giveStyle(one, ref); } finally { my.stepping = false; }
    if (V === my) sync();
  }
  async function giveStyle(one, ref) {
    let r;
    if (one) r = await Api.post('/api/chat-sources', { id: one.id, style: ref });
    else {
      r = await Api.post('/api/styles', { use: ref, origin: V.ctx.pid });
      if (r && r.ok !== false) {
        take(r);
        if (sources().some(s => s.style)) r = await Api.post('/api/chat-sources', { all: true, style: '' });
      }
    }
    if (!V) return;
    if (!r || r.ok === false) { failed(r); return; }
    if (Array.isArray(r.sources)) V.sources = r.sources;
    await open(ref, 'step');
  }
  // Gives every chat the style it had at this step. Says whether that worked.
  async function wear({ worn }) {
    const my = V;
    const ref = x => (x && x.id !== undefined ? x.id : x);
    if (ref(worn.all) !== V.data.defaultStyle) {
      const r = await Api.post('/api/styles', { use: ref(worn.all), origin: my.ctx.pid });
      if (V !== my) return false;
      if (!r || r.ok === false) { failed(r); return false; }
      take(r);
    }
    for (const [id, style] of worn.chats) {
      const s = sources().find(x => x.id === id);
      if (!s || (s.style || '') === ref(style)) continue;
      const r = await Api.post('/api/chat-sources', { id, style: ref(style) });
      if (V !== my) return false;
      if (!r || r.ok === false) { failed(r); return false; }
      if (Array.isArray(r.sources)) V.sources = r.sources;
    }
    return true;
  }

  // ---------- changes ----------
  // The special messages that were being changed may be gone.
  function forgetRule() {
    if (V.scope[0] === '#' && !L.get(V.M.full(V.past.now), 'special.' + V.scope)) V.scope = '';
  }
  function changeWith(next, key) {
    if (!next || next === V.past.now || V.css || V.stepping) return;
    V.past.push(next, key ? V.scope + ' ' + key : '', performance.now());
    changed();
  }
  function change(values, key) {
    changeWith(V.M.writeAll(V.past.now, V.scope, values), key);
    // The other kind of emotes than the one in the frame: that one is shown then.
    const alone = 'card.emote.alone' in values;
    if ((alone || 'card.emote.size' in values) && alone !== V.alone) { V.alone = alone; bring('emote', alone); }
    if (Object.keys(values).some(path => path.startsWith('scene.emotes.')) && V.env.read('scene.emotes.kind') !== 'none') showEmotes();
    // A counter that is being changed has to be there.
    if (V.scope === 'combo' && !(V.picture.chosen && V.picture.chosen.owner.startsWith('combo'))) act('replay', 500);
    const names = Object.keys(values);
    for (const [way, what] of [['motion.arrive.', 'replay'], ['burst.', 'replay'], ['motion.leave.', 'farewell']]) {
      if (names.some(path => path.startsWith(way))) act(what, 300);
    }
    // What happens to long messages can only be seen on long ones.
    if (names.some(path => path === 'card.maxLines' || path === 'card.shrink') && !V.long) { V.long = true; choose(null); V.picture.quiet(true); V.picture.samples('long'); }
    // Whom a rule is for has changed: perhaps the example has to be another one.
    if (names.some(path => /^special\..*\.when\./.test(path)) && V.view.kind === 'rule') { clearTimeout(V.example); V.example = setTimeout(() => showRule(true), 500); }
  }
  // How messages come and go is shown with the last step of a slider, too.
  function act(what, wait) {
    clearTimeout(V.acting);
    const go = async () => {
      const my = V, scope = V.scope;
      // A big message or a counter is not always there.
      const one = { spot: 'spotlight', combo: 'combo' }[scope];
      const rule = scope[0] === '#' && V.M.items(V.past.now, 'special').find(r => '#' + r.id === scope);
      const hit = one && await my.picture.where(scope, scope === 'combo' ? 'count' : 'text');
      if (one && !(hit && hit.owner.startsWith(scope)) && V === my) my.picture.say(one);
      else if (rule && V === my) {
        // Such a message is brought; it shows how it arrives by coming.
        my.picture.say(exampleOf(rule));
        if (what === 'farewell') V.acting = setTimeout(() => { if (V === my) leave(my); }, 900);
      } else if (V === my) { if (what === 'farewell') leave(my); else my.picture.replay(); }
    };
    // On stream a message is gone in a moment, while others come. Here everybody has the time to see it, and nothing else moves.
    function leave(my) {
      clearTimeout(my.slowed);
      my.slowly = true;
      drawDraft();
      my.picture.quiet(true);
      my.picture.farewell();
      my.slowed = setTimeout(() => {
        if (V !== my) return;
        my.slowly = false;
        drawDraft();
        if (!my.asked && my.view.kind !== 'rule') my.picture.quiet(false);
      }, 3200);
    }
    if (wait) V.acting = setTimeout(go, wait); else go();
  }
  // How emotes fly through the picture can only be seen while they do. With the last step of a slider some come.
  function showEmotes() {
    V.asked = null;
    V.picture.quiet(false);
    choose(null);
    clearTimeout(V.flying);
    V.flying = setTimeout(() => V.picture.say('emoteAlone'), 250);
  }
  function changed() {
    drawDraft();
    sync();
    V.dirty = true;
    clearTimeout(V.timer);
    V.timer = setTimeout(() => save(), SAVE_AFTER);
  }
  const SHOWN = { avatar: 'avatar', icon: 'icon', badge: 'badges', time: 'time' };
  // At the end of every menu of the right button.
  const stepItems = () => (V && V.past ? [{ label: t('undo'), icon: 'undo', disabled: !V.past.list.back, run: () => undo(-1) },
    { label: t('redo'), icon: 'redo', disabled: !V.past.list.forth, run: () => undo(1) }] : []);
  // One after another: a step to another style takes a moment.
  function undo(by) {
    const my = V;
    if (!my.past) return;
    const go = () => (V === my ? step(by) : null);
    my.undoing = my.stepping ? my.undoing.then(go) : Promise.resolve(go());
  }
  function step(by) {
    const { list } = V.past;
    if (by < 0 ? !list.back : !list.forth) return null;
    const was = list.now;
    const had = shape();
    const now = list.step(by);
    for (const s of sources()) if (was.zooms[s.id] !== now.zooms[s.id] && now.zooms[s.id]) putZoom([s], now.zooms[s.id]);
    if (now.table !== was.table) { list.step(-by); return stepAcross(by); }
    if (now.design === was.design) { sync(); return null; }
    forgetRule();
    V.settling = true;
    changed();
    V.settling = false;
    // Only what may have come or gone with it makes the page look different.
    if (shape() !== had) drawPanel();
    return null;
  }
  // What the page is made of: the parts, layers and rules this style has.
  const shape = () => JSON.stringify([V.M.items(V.past.now, 'special').map(r => [r.id, r.name, r.when]), V.M.items(V.past.now, 'scene.layers').map(l => l.id),
    V.M.items(V.past.now, 'card.decor').map(l => l.id), details()]);
  // To another style: the chats get the one back that they had.
  async function stepAcross(by) {
    const my = V;
    my.stepping = true;
    await flush();
    if (V !== my) return;
    const now = my.past.list.step(by);
    const fine = await wear(now);
    if (V !== my) return;
    if (fine) await open(now.table.id, 'undo');
    else my.past.list.step(-by);
    my.stepping = false;
    if (V !== my) return;
    // Its last change may be another one than the one of this step.
    const own = ownOf(my.ref);
    if (own && own.design && !L.same(own.design, my.past.now)) changed(); else sync();
    if (keep.tab === 'styles') my.gallery.show(true);
  }
  // Goes on to its end even when the page is left meanwhile.
  async function save(my = V) {
    while (my && my.saving) await my.saving;
    if (!my || !my.dirty) return;
    my.dirty = false;
    clearTimeout(my.timer);
    const design = my.past.now;
    // The chat whose style is on the table. The only chat in OBS may have a style of its own, too.
    const one = my.sources.find(s => s.id === my.target) || (my.sources.length === 1 && my.sources[0].style ? my.sources[0] : null);
    // A style that other chats have, too, stays as it is when only this one is being changed: it gets a copy.
    const shared = !!my.target && isOwn(my.ref) && my.sources.some(s => s !== one && (s.style || my.data.defaultStyle) === my.ref);
    const own = isOwn(my.ref) && !shared ? my.ref : '';
    const { table } = my.past;
    const give = ref => (one ? Api.post('/api/chat-sources', { id: one.id, style: ref }) : Api.post('/api/styles', { use: ref, origin: my.ctx.pid }));
    const run = async () => {
      // Every change of a ready style has been taken back: the chat has the ready one again, and the copy made for it goes.
      const mine = own && table.copy && table.copy.design === design ? my.data.styles.find(s => s.id === own) : null;
      if (mine && mine.name === table.copy.name && my.sources.every(s => s === one || s.style !== own)) {
        const back = await give(table.copy.of);
        if (back && back.ok !== false) {
          const gone = await Api.post('/api/styles', { delete: own, origin: my.ctx.pid });
          table.id = my.ref = table.copy.of;
          table.copy = null;
          if (V !== my) return;
          take(gone);
          if (Array.isArray(back.sources)) V.sources = back.sources;
          my.ctx.saved();
          sync();
          return;
        }
      }
      const r = await Api.post('/api/styles', Object.assign({ design, origin: my.ctx.pid }, own ? { id: own } : { from: my.ref }));
      if (!r || r.ok === false) {
        my.dirty = true;
        if (V === my) failed(r);
        return;
      }
      const made = (r.styles || []).find(s => s.id === r.id);
      if (made) table.saved = { of: design, as: made.design };
      if (V === my) { take(r); my.ctx.saved(); }
      if (own) return;
      // A copy was made: the chat gets that one from now on.
      table.copy = shared ? null : { of: my.ref, design: my.first, name: made ? made.name : null };
      table.id = my.ref = r.id;
      const u = await give(r.id);
      if (V !== my) return;
      if (u && Array.isArray(u.sources)) V.sources = u.sources; else take(u);
      sync();
    };
    my.saving = run().finally(() => { my.saving = null; keepSteps(); });
    await my.saving;
  }
  async function flush(my = V) {
    if (my.dirty) await save(my);
    if (my.saving) await my.saving;
  }

  // ---------------------------------------------------------------- what the controls ask for
  // What somebody has set in each of the ready ones, and what they turned off, for each chat and its style. It is still there
  // on another day.
  const KEPT = 'look.kept', KEPT_MOST = 400;
  let kept = new Map(), keeping = 0;
  try { kept = new Map(JSON.parse(localStorage.getItem(KEPT) || '[]')); } catch (e) { /* nothing kept */ }
  function keepKept() {
    clearTimeout(keeping);
    keeping = 0;
    try { localStorage.setItem(KEPT, JSON.stringify(Array.from(kept).slice(-KEPT_MOST))); } catch (e) { /* not possible here */ }
  }
  window.addEventListener('pagehide', () => { if (keeping) keepKept(); });
  function keptHere() {
    const at = key => [chatKey(), presetOf(V.from) ? presetOf(V.from).id : V.ref, V.scope, key].join(' ');
    return {
      // JSON knows no "undefined" (as it was): it is written down as null.
      get(key) { const list = kept.get(at(key)); return list && Object.fromEntries(list.map(([path, v]) => [path, v === null ? undefined : v])); },
      set(key, values) {
        kept.delete(at(key));
        if (values) kept.set(at(key), Object.entries(values).map(([path, v]) => [path, v === undefined ? null : v]));
        if (!keeping) keeping = setTimeout(keepKept, 500);
      },
    };
  }
  function envFor() {
    const field = path => V.M.field(path);
    return {
      M: { field },
      get scope() { return V.scope; },
      get scoped() { return !!V.scope; },
      read: path => V.M.read(V.past.now, V.scope, path),
      says: path => V.M.says(V.past.now, V.scope, path),
      change,
      colors: () => V.M.read(V.past.now, '', 'colors'),
      // The value without what only the messages being edited have; and how the ready style began, undefined = like that.
      usual: path => (V.scope ? V.M.read(V.past.now, '', path) : (V.M.field(path) || {}).default),
      first(path) {
        if (!V.scope) return V.M.read(V.first, '', path);
        return ownScope(V.first) && V.M.says(V.first, V.scope, path) ? V.M.read(V.first, V.scope, path) : undefined;
      },
      // Whether the ready style itself says something about these messages.
      get known() { return !V.scope || ownScope(V.first); },
      get settling() { return !!V.settling; },
      themes: setsOfColours,
      theme(one) {
        const p = presetOf(V.from);
        const now = V.M.read(V.past.now, '', 'colors');
        if (!setsOfColours().some(set => L.same(set.colors, now))) keptHere().set('colours', now);
        if (!isOwn(V.ref) && p && !one.made) { use(one.id ? p.id + '/' + one.id : p.id); return; }
        change(Object.assign(Object.fromEntries(Object.entries(one.colors).map(([k, v]) => ['colors.' + k, v])), one.values), '');
      },
      // A message that has much of this colour of the style.
      sayColor(name) { choose(null); V.picture.say({ accent: 'donation', second: 'subscription' }[name]); },
      zoom: { get: () => zoomNow(), set: setZoom },
      fonts: () => (fonts || (fonts = Api.get('/api/fonts').then(r => {
        if (!r || !Array.isArray(r.fonts)) { fonts = null; return []; }
        return r.fonts.map(name => ({ name, own: (r.own || []).includes(name) }));
      }))),
      upload,
      get kept() { return keptHere(); },
      pulled: () => (V.view.id === 'emote' && V.alone !== null ? (V.alone ? 'card.emote.alone' : 'card.emote.size') : ''),
      box: () => V.M.box(V.past.now, V.scope),
      replay: () => act('replay'),
      farewell: () => act('farewell'),
      open: id => show({ kind: 'part', id }),
      get folds() { return V.folds; },
      own: {
        list: what => (what === 'decor' ? V.M.items(V.past.now, 'card.decor') : V.M.items(V.past.now, 'scene.layers').filter(l => l.kind === what)),
        name: one => (one.kind ? layerName(one) : one.text || t('decor.item')),
        // Which of them has its settings open: it has the frame in the picture, too.
        now: () => (['layer', 'decor'].includes(V.view.kind) ? V.view.id : ''),
        open(what, one) {
          V.scope = '';
          V.view = one ? { kind: what === 'decor' ? 'decor' : 'layer', id: one.id } : { kind: 'all' };
          if (one) point(); else rest();
        },
        controls: (what, one) => (what === 'decor' ? P.decorControls('card.decor.#' + one.id)
          : P.layerControls('scene.layers.#' + one.id, one.kind).concat(P.layerMore('scene.layers.#' + one.id, one.kind))),
        remove: (what, one) => removeItem(what === 'decor' ? 'card.decor' : 'scene.layers', one.id),
        turn: (what, one, on) => changeWith(V.M.write(V.past.now, '', (what === 'decor' ? 'card.decor' : 'scene.layers') + '.#' + one.id + '.on', on), ''),
        add: addOwn,
      },
    };
  }
  const ownScope = design => V.scope[0] !== '#' || V.M.items(design, 'special').some(r => '#' + r.id === V.scope);
  // The ready sets of colours: those of the style, or those that suit any style that has none of its own.
  function setsOfColours() {
    const own = keptHere().get('colours');
    const sets = readySets();
    return own && sets.length && !sets.some(set => L.same(set.colors, own)) ? sets.concat({ id: 'mine', made: true, name: t('ready.mine'), colors: own }) : sets;
  }
  function readySets() {
    const p = presetOf(V.from);
    if (!p) return [];
    if (p.themes && p.themes.length) return [{ id: '', name: p.first || t('themes.first'), colors: p.colors }].concat(p.themes);
    const sets = P.setsFor(p.id, p.colors);
    // What one of them changes besides the four colours, the first one puts back.
    const paths = Array.from(new Set(sets.flatMap(s => Object.keys(s.values || {}))));
    const back = Object.fromEntries(paths.map(path => [path, V.M.read(V.first, '', path)]));
    return [{ id: '', made: true, name: t('themes.first'), colors: p.colors, values: back }]
      .concat(sets.map(s => ({ id: s.id, made: true, name: t('set.' + s.id), colors: s.colors, values: Object.assign({}, back, s.values) })));
  }
  async function upload(file) {
    const r = await Api.postRaw('/api/upload?name=' + encodeURIComponent(file.name || 'image'), file, file.type || 'application/octet-stream');
    if (!r || r.ok === false) { failed(r); return ''; }
    return (r.image && r.image.url) || '';
  }

  // The size of the chat belongs to the chat in OBS: with several of them, to the one chosen, or to all.
  const zoomed = () => (target() ? [target()] : sources());
  const zoomNow = () => (zoomed()[0] && Number(zoomed()[0].zoom)) || V.zoom || 100;
  function setZoom(n) {
    if (V.stepping) return;
    const sizes = () => Object.fromEntries(sources().map(s => [s.id, Number(s.zoom) || 100]));
    const { list } = V.past;
    list.now.zooms = sizes(); // it may have been changed on another page
    V.zoom = n;
    putZoom(zoomed(), n);
    list.push(Object.assign({}, list.now, { zooms: sizes() }), 'zoom ' + chatKey(), performance.now());
    sync();
  }
  const zoomTimers = new Map();
  function putZoom(chats, zoom) {
    for (const s of chats) {
      s.zoom = zoom;
      clearTimeout(zoomTimers.get(s.id));
      zoomTimers.set(s.id, setTimeout(() => Api.post('/api/chat-sources', { id: s.id, zoom }), 150));
    }
  }

  // ---------------------------------------------------------------- the picture
  // The frame around a part. Which of the two kinds of emotes it is can be seen at the settings, too.
  function choose(hit) {
    V.alone = hit && hit.part === 'emote' ? !!hit.alone : null;
    V.picture.choose(hit);
    sync();
  }
  const layerOf = owner => {
    const m = /^layer(\d+)$/.exec(owner || '');
    return m ? V.M.items(V.past.now, 'scene.layers')[Number(m[1])] || null : null;
  };
  const layerName = l => (l.kind === 'text' ? l.text || t('layer.text') : t('layer.' + l.kind));
  function specOf(hit) {
    const layer = layerOf(hit.owner);
    if (layer) {
      const at = 'scene.layers.#' + layer.id;
      return { name: layerName(layer), drag: [at + '.x', at + '.y'], size: at + (layer.kind === 'text' ? '.face.size' : '.w'), turn: at + '.turn', percent: true };
    }
    if (hit.part === 'decor') {
      const one = stickerOf();
      const at = one && 'card.decor.#' + one.id;
      return one && { name: t('decor'), drag: [at + '.x', at + '.y'], size: at + (one.image ? '.size' : '.face.size'), turn: at + '.turn' };
    }
    const part = P.hit(hit.part);
    if (!part) return null;
    const spec = { name: t('part.' + part.id), drag: part.drag, size: part.size, pads: part.pads, radius: part.radius };
    // Emotes in a message of nothing else have a size of their own.
    if (part.id === 'emote') Object.assign(spec, hit.alone ? { name: t('emoteAlone'), size: 'card.emote.alone' } : { name: t('emoteWords') });
    return spec;
  }
  // The picture does not say which of several stickers it is: the one whose page is open, or else the first.
  function stickerOf() {
    const all = V.M.items(V.past.now, 'card.decor').filter(l => l.on !== false);
    return (V.view.kind === 'decor' && all.find(l => l.id === V.view.id)) || all[0] || null;
  }
  // The rule whose look somebody means who clicks on such a message, '' = that of everybody. Donations and mentions are
  // something of their own. Any other rule, like the one for long messages, only counts where it says itself how large
  // this part is: elsewhere nobody would understand why only some messages change.
  function ownLook(hit) {
    const { size, pads } = specOf(hit);
    const rules = V.M.items(V.past.now, 'special');
    const means = id => {
      const { events = [], mention } = (rules.find(r => r.id === id) || {}).when || {};
      return events.length > 0 || mention || [size].concat(pads).some(path => path && V.M.says(V.past.now, '#' + id, path));
    };
    const id = (hit.special || []).slice().reverse().find(means);
    return id ? '#' + id : '';
  }
  // A part was clicked in the picture: its settings, and only for those messages when they have a look of their own.
  // `away`: Escape. A click beside everything only takes the frame away, the page stays.
  function picked(hit, away) {
    if (!hit) {
      choose(null);
      V.asked = null;
      if (V.view.kind !== 'rule') V.picture.quiet(false);
      return;
    }
    const layer = layerOf(hit.owner);
    const sticker = hit.part === 'decor' && !layer ? stickerOf() : null;
    V.scope = layer || sticker ? '' : hit.owner === 'spot' ? 'spot' : /^combo/.test(hit.owner) ? 'combo' : ownLook(hit);
    choose(hit);
    show(layer ? { kind: 'layer', id: layer.id } : sticker ? { kind: 'decor', id: sticker.id } : { kind: 'part', id: P.hit(hit.part).id }, { chosen: true });
  }
  // With several chats one of them is meant, the one selected in OBS first of all. All of them at once only when somebody
  // says so: a second chat that comes along must not take the changes of the first, nor the other way round.
  function aim() {
    if (target()) return;
    const list = sources();
    const one = list.find(s => s.selected) || list[0];
    V.target = list.length > 1 && !V.everyone ? one.id : null;
  }
  // The chat in OBS that the picture is about.
  const pictured = () => target() || sources()[0] || null;
  function openPicture() {
    const s = pictured();
    const [wide, tall] = roomNow();
    V.picture.open({ view: s ? s.id : undefined, wide, tall, zoom: zoomNow(), behind: V.picture.scene(sceneNow()), samples: true, live: false });
  }
  const sceneNow = () => (keep.sceneOwn ? keep.scene : V.past && !V.css && PALE_AIR.includes(V.M.read(V.past.now, '', 'scene.air.kind')) ? 'night' : 'day');
  // High enough for a few messages, until somebody has pulled it.
  function fitPicture() {
    V.picture.height(keep.tall || Math.round(Math.max(150, Math.min(260, window.innerHeight * 0.28))));
  }

  // ---------- its shape ----------
  // The size a style looks best in: what the ready one says, unless its messages have been arranged in another way.
  function bestSize() {
    const read = path => V.M.read(V.past.now, '', path);
    const p = presetOf(V.from);
    return p && p.size && V.firstKind === read('flow.kind') ? p.size : L.bestFor(read('flow.kind'), read('flow.from'));
  }
  const fills = () => !V.css && !!V.past && V.M.fillsPicture(V.past.now);
  // Without a chat in OBS there is nothing to be like.
  function roomNow() {
    const s = pictured();
    return s ? [s.width, s.height] : fills() ? bestSize() : [450, 700];
  }
  // What the shape of the chat in OBS lacks for this style: { chat, lack }, null = it is fine.
  function wrongShape() {
    if (V.css || !V.past) return null;
    const best = bestSize(), kind = V.M.read(V.past.now, '', 'flow.kind');
    for (const chat of target() ? [target()] : sources()) {
      if (chat.parts === 'cards' || (chat.style || V.data.defaultStyle) !== V.ref) continue;
      const by = (Number(chat.zoom) || 100) / 100;
      const lack = L.lacks(kind, best, [chat.width / by, chat.height / by]);
      if (lack) return { chat, lack };
    }
    return null;
  }
  // One quiet row below the picture. What was below it when it comes or goes stays where it is on the screen.
  function syncShape() {
    if (V.fitting) return;
    const fitted = V.fitted && V.fitted.ref === V.from && (target() ? [target()] : sources()).find(s => s.id === V.fitted.id);
    const wrong = fitted ? null : wrongShape();
    const chat = fitted || (wrong && wrong.chat);
    const text = !chat ? '' : t(fitted ? 'shape.fitted' : 'shape.' + wrong.lack);
    const before = V.panel.getBoundingClientRect().top;
    V.shapeBox.hidden = !chat;
    if (chat) {
      V.shapeText.textContent = sources().length > 1 ? chat.name + ': ' + text : text;
      V.shapeButton.textContent = t(fitted ? 'back' : 'shape.fit');
      V.shapeButton.onclick = () => fit(chat, !fitted);
    }
    const moved = V.panel.getBoundingClientRect().top - before;
    if (moved && V.opened && !V.wide) window.scrollBy(0, moved);
  }
  async function fit(chat, on) {
    const by = (Number(chat.zoom) || 100) / 100;
    V.shapeButton.disabled = V.fitting = true;
    const r = await Api.post('/api/chat-sources', { id: chat.id, fit: on ? bestSize().map(px => Math.round(px * by)) : null });
    if (!V) return;
    V.shapeButton.disabled = V.fitting = false;
    if (!r || r.ok === false) { failed(r); return; }
    V.fitted = on ? { id: chat.id, ref: V.from } : null;
    if (Array.isArray(r.sources)) V.sources = r.sources;
    sync();
  }
  function startPicture() {
    const env = {
      spec: specOf, picked, change,
      read: path => V.M.read(V.past.now, V.scope, path),
      field: path => V.M.field(path),
      soft: P.soft,
      undo,
      rest: stepItems,
      gone() { V.alone = null; sync(); },
      removable: hit => !!layerOf(hit.owner) || hit.part === 'decor' || !!SHOWN[hit.part],
      removed(hit) {
        const layer = layerOf(hit.owner);
        if (layer) { removeItem('scene.layers', layer.id); return; }
        const sticker = hit.part === 'decor' && stickerOf();
        if (sticker) { removeItem('card.decor', sticker.id); return; }
        const shown = SHOWN[hit.part];
        if (shown) change(window.LookControls.partsWith(env.read, shown, false), '');
        picked(null);
      },
      scene(id) { keep.scene = id; keep.sceneOwn = true; store(); V.picture.scene(id); },
      height(n) {
        keep.tall = Math.round(Math.max(90, Math.min(window.innerHeight * 0.65, n)));
        store();
        fitPicture();
      },
      pace(id) { keep.pace = id; store(); V.picture.pace(id); },
    };
    V.picture = window.LookPicture.create(env);
    V.pictureHost.prepend(V.picture.el);
    fitPicture();
    V.picture.pace(keep.pace);
    V.picture.beside(V.wide);
    V.picture.fills(fills());
    V.picture.sparse(!V.css && !P.messages(V.env.read));
    openPicture();
    drawDraft();
  }

  // ---------------------------------------------------------------- the page
  function build() {
    V.el.textContent = '';
    V.targetBox = h('div.lk-target', { hidden: true });
    V.tabs = {};
    const tabs = h('div.seg.block.lk-main-tabs', { role: 'tablist' }, ['styles', 'edit', 'obs'].map(id => (V.tabs[id] =
      h('button', { type: 'button', role: 'tab', text: t('tab.' + id), on: { click: () => turn(id) } }))));
    V.panel = h('div.lk-panel');
    V.shapeText = h('span.hint');
    V.shapeButton = h('button.btn.small', { type: 'button' });
    V.shapeBox = h('div.lk-shape-hint', { hidden: true }, [V.shapeText, V.shapeButton]);
    V.pictureHost = h('div.lk-host');
    const step = (name, by) => h('button.btn.small.lk-' + name, { type: 'button', title: t(name + '.key'), 'aria-label': t(name), on: { click: () => undo(by) } }, [icon(name, 16), h('span', { text: t(name) })]);
    V.steps = h('span.lk-steps', [step('undo', -1), step('redo', 1)]);
    V.root = h('div.lk-page', [
      h('div.lk-top', [V.targetBox, V.pictureHost, V.tabsBar = h('div.lk-tabs-bar', tabs)]),
      V.shapeBox,
      V.panel,
    ]);
    V.el.appendChild(V.root);
    // "Undo" stands in the bar on top of the page, or beside the tabs where there is none.
    const placeSteps = () => {
      // The word about the shape of the chat stands below the picture; where that stays in view it does not take its room.
      if (V.wide) V.pictureHost.appendChild(V.shapeBox); else V.root.insertBefore(V.shapeBox, V.panel);
      const bar = document.getElementById('tools');
      const to = bar && bar.offsetParent ? bar : V.tabsBar;
      if (V.steps.parentNode !== to) to.appendChild(V.steps);
      const top = V.root.firstChild;
      V.root.style.setProperty('--lk-high', top.offsetHeight + 'px');
      // Where the page begins below everything that stays in view.
      V.root.style.setProperty('--lk-under', (V.wide ? V.tabsBar.offsetHeight : top.offsetHeight + (parseFloat(getComputedStyle(top).top) || 0)) + 'px');
    };
    V.sizes = new ResizeObserver(() => {
      const wide = V.el.getBoundingClientRect().width >= WIDE;
      const same = wide === V.wide;
      V.wide = wide;
      placeSteps();
      if (same) return;
      V.root.classList.toggle('wide', wide);
      if (V.picture) V.picture.beside(wide);
    });
    V.wide = V.el.getBoundingClientRect().width >= WIDE;
    placeSteps();
    V.sizes.observe(V.el);
    V.sizes.observe(V.root.firstChild);
    V.sizes.observe(V.tabsBar);
    V.root.classList.toggle('wide', V.wide);
  }
  function turn(tab) {
    if (tab === 'edit' && V.picture && V.view.kind !== 'all') {
      // Pressed once more it leads to its first page.
      if (keep.tab === 'edit') { toAll(); return; }
      show(V.view);
      return;
    }
    // The part that is being changed has its frame in the picture only while it can be changed.
    if (tab !== 'edit' && V.picture) rest();
    keep.tab = tab;
    store();
    window.scrollTo(0, 0);
    render();
    if (tab === 'styles') V.gallery.show();
  }
  function render() {
    V.ctx.title('');
    for (const id in V.tabs) V.tabs[id].setAttribute('aria-selected', String(keep.tab === id));
    for (const id in V.tabs) V.tabs[id].setAttribute('aria-checked', String(keep.tab === id));
    drawTarget();
    drawPanel();
  }

  function drawTarget() {
    const list = sources();
    const twice = list.find(s => s.doubled && s.doubled.length);
    V.targetBox.hidden = list.length < 2 && !twice;
    V.targetBox.textContent = '';
    if (twice) V.targetBox.append(h('div.lk-twice', [h('span.hint', { text: t('obs.twice.short', { name: twice.name }) }), h('button.btn.small', { type: 'button', text: t('obs.apart'), on: { click: e => {
      e.currentTarget.disabled = true;
      Api.post('/api/chat-sources', { id: twice.id, split: '' }).then(r => { if (!V) return; if (!r || r.ok === false) failed(r); drawTarget(); });
    } } })]));
    if (list.length < 2) return;
    const now = target();
    const b = h('button.btn.small.lk-select', { type: 'button', 'aria-haspopup': 'menu' }, [h('span.ellipsis', { text: now ? now.name : t('target.all') }), icon('chevron-down', 14)]);
    const choose = async id => {
      await flush();
      if (!V) return;
      V.target = id;
      V.everyone = !id;
      openPicture();
      await open(wantedRef());
    };
    b.addEventListener('click', () => Api.menu(b, [{ label: t('target.all'), checked: !now, run: () => choose(null) }, '-']
      .concat(list.map(s => ({ label: s.name, hint: (s.scenes || []).join(', '), checked: now === s, run: () => choose(s.id) }))), { align: 'start', label: t('target') }));
    V.targetBox.append(h('span.lk-label', { text: t('target') }), b);
  }

  // Where somebody is on this page, with everything as it was left.
  const place = () => ({ tab: keep.tab, view: V.view, scope: V.scope, y: window.scrollY, folds: V.folds });
  // The picture without anything that was only there for the last page.
  function rest() {
    V.asked = null;
    clearTimeout(V.example);
    clearTimeout(V.watching);
    clearTimeout(V.slowed);
    V.standIn = null;
    V.slowly = false;
    V.picture.choose(null);
    if (V.long || V.extra) V.picture.samples('chat');
    V.long = V.extra = false;
    V.picture.quiet(false);
    drawDraft();
  }
  // Opens these settings, on the sheet they belong to. `chosen`: the part is chosen in the picture already.
  // `at`: the place this is the way back to.
  function show(view, { chosen, at } = {}) {
    // These have a sheet of their own, unless only some messages are meant.
    if (view.kind === 'part' && SHEET_OF[view.id]) {
      keep.sheet = SHEET_OF[view.id];
      view = { kind: 'all' };
    }
    const fold = view.kind === 'decor' ? 'own decor' : view.kind === 'layer' ? 'own ' + (V.M.items(V.past.now, 'scene.layers').find(l => l.id === view.id) || {}).kind : view.id === 'panel' ? foldOf('part.panel') : '';
    const sheet = sheetNow();
    const other = view.kind !== V.view.kind || view.id !== V.view.id;
    const y = keep.tab === 'edit' ? window.scrollY : 0;
    if (keep.tab === 'edit' && !at) V.trail = [];
    if (view.kind !== 'all') keep.sheet = sheetOf(view);
    if (keep.sheet === 'parts' && view.kind === 'part') keep.part = view.id;
    store();
    if (at) V.folds = at.folds; else if (fold) V.folds = new Set([fold]); else if (other) V.folds = new Set();
    V.view = view;
    if (keep.tab !== 'edit') { keep.tab = 'edit'; store(); }
    if (chosen) {
      clearTimeout(V.watching);
      if (V.standIn) { V.standIn = null; drawDraft(); }
      V.picture.quiet(false);
    } else rest();
    render();
    if (at) window.scrollTo(0, at.y); else if (fold) { settle(y); into(); } else settle(y, chosen || sheetNow() !== sheet);
    // A big message or a counter that is only an example does not stay behind.
    if (V.scope === 'spot' || V.scope === 'combo') V.extra = true;
    if (chosen) return;
    point();
  }
  // What is open gets its frame in the picture.
  function point() {
    const { view } = V;
    V.alone = null;
    if (view.kind === 'part') bring(view.id);
    else if (view.kind === 'rule') showRule();
    else if (view.kind === 'layer') seek('layer' + V.M.items(V.past.now, 'scene.layers').findIndex(l => l.id === view.id), ['layer']);
    else if (view.kind === 'decor') seek(null, ['decor']);
  }
  const foldOf = label => window.LookControls.foldKey(P.EFFECTS.find(c => c.label === label));
  // Brings the settings that are open below a tile into the window.
  function into() {
    const box = V.panel.querySelector('.lk-item.open') || V.panel.querySelector('.lk-fxbox.open');
    const bar = V.panel.querySelector('.lk-sheets');
    if (box && bar) window.scrollBy(0, box.getBoundingClientRect().top - bar.offsetHeight - (parseFloat(V.root.style.getPropertyValue('--lk-under')) || 0) - 8);
  }
  // One page back. False: this was the first one, or somebody came right here from another page.
  function back() {
    if (!V || !V.past) return false;
    const last = V.trail[V.trail.length - 1];
    if (last && (keep.tab === 'edit' || last.link)) {
      V.trail.pop();
      V.scope = last.scope;
      // It may have been taken away meanwhile.
      forgetRule();
      if (last.tab === 'edit') { show(last.view, { at: last }); return true; }
      keep.tab = last.tab;
      store();
      V.view = { kind: 'all' };
      V.scope = '';
      rest();
      render();
      window.scrollTo(0, last.y);
      return true;
    }
    return false;
  }

  // The page of a rule: nobody else writes, and a message it is about stands in the picture for as long as it is open.
  async function showRule(again) {
    const my = V, { view } = V;
    const rule = V.M.items(V.past.now, 'special').find(r => r.id === view.id);
    if (!rule) return;
    clearTimeout(V.watching);
    const current = () => V === my && V.view === view && keep.tab === 'edit';
    // Not every sample is long enough, and nobody in them is a friend of the streamer: only the event itself counts then,
    // or such people stand in.
    const events = P.eventsWithSamples(rule.when);
    V.standIn = P.hasSample(rule.when) ? null : { id: rule.id, when: events.length ? { events } : STAND_IN };
    drawDraft();
    V.picture.quiet(true);
    V.extra = true;
    const there = async () => {
      const hit = await my.picture.where(null, 'text', undefined) || await my.picture.where(null, 'all');
      return !!hit && (hit.special || []).includes(rule.id) && my.picture.seen(hit) > 0.5;
    };
    if (!again) V.picture.say(exampleOf(rule));
    // Not every sample is one, and some styles let their messages go after a while.
    (async function watch(tries) {
      if (!current()) return;
      const now = V.M.items(V.past.now, 'special').find(r => r.id === rule.id);
      const fine = my.slowly || !now || now.on === false || await there();
      if (!current()) return;
      if (!fine) my.picture.say(exampleOf(now));
      my.watching = setTimeout(() => watch(fine ? 0 : tries + 1), fine ? 1500 : tries < 8 ? 900 : 4000);
    })(0);
  }

  // What is being changed has to be seen. Without one in the picture an example of it arrives.
  function bring(id, alone) {
    const part = P.find(id);
    const apart = V.scope === 'spot' || V.scope === 'combo';
    if (!part.hit.length && !apart) { V.picture.choose(null); return; }
    const rule = V.scope[0] === '#' && V.M.items(V.past.now, 'special').find(r => '#' + r.id === V.scope);
    // What the messages do not show would not come with a sample either.
    const shown = SHOWN_AS[id];
    const say = shown && !window.LookControls.hasPart(V.env.read, shown) ? '' : V.scope === 'spot' ? 'spotlight' : V.scope === 'combo' ? 'combo' : rule ? exampleOf(rule)
      : id === 'event' ? 'donation' : id === 'reply' ? 'reply' : id !== 'emote' ? 'message' : alone === undefined ? 'emotes' : alone ? 'emoteAlone' : 'emoteWords';
    // A big message as a whole, or the counter, has no part of its own to put a frame around.
    seek(apart ? V.scope : null, part.hit.length ? part.hit : ['text'], { say, alone, rule: rule ? rule.id : '', only: !part.hit.length });
  }
  // Chooses a part in the picture, the first of these names that is there. `only`: it is enough that it can be seen.
  async function seek(owner, names, { say, alone, rule, only } = {}) {
    const my = V, view = V.view, scope = V.scope, picture = V.picture;
    const mine = V.asked = {};
    const current = () => V === my && V.asked === mine && V.view === view && V.scope === scope;
    const fine = hit => hit && (!owner || hit.owner.startsWith(owner)) && (!rule || (hit.special || []).includes(rule));
    async function look() {
      for (const name of names) {
        const hit = await picture.where(owner, name, alone);
        if (fine(hit)) return hit;
      }
      return null;
    }
    const last = 13;
    for (let i = 0; i <= last; i++) {
      const hit = await look();
      if (!current()) break;
      // One that is still on its way into the picture can be seen as a whole a moment later, unless it is slow.
      if (hit && (i === last || picture.seen(hit) > (i < 7 ? 0.9 : 0.4))) {
        choose(only ? null : hit);
        break;
      }
      if (!i) { picture.choose(null); picture.quiet(true); }
      // Something new needs a moment until it is drawn.
      if (!hit && !say && i > 4) break;
      // Not every message has one.
      if (!hit && say && i % 5 === 0) picture.say(say);
      await new Promise(done => setTimeout(done, 300));
      if (!current()) break;
    }
    // Another search that began meanwhile looks after this itself.
    if (my.asked === mine) { my.asked = null; picture.quiet(false); }
  }
  // A sample message that a rule is about. Those of people come as answers: these are written to somebody.
  function exampleOf(rule) {
    return P.SAMPLES[P.eventsWithSamples(rule.when)[0]] || 'reply';
  }

  function drawPanel() {
    V.panel.textContent = '';
    V.drawn = [];
    V.syncHead = null;
    if (keep.tab === 'styles') {
      if (!V.gallery) V.gallery = window.LookGallery.create({
        data: () => V.data, current: () => V.ref, use, menu: styleMenu, items: (own, ref) => styleItems(own, ref, true), load: () => V.file.click(), undo: () => undo(-1),
      });
      V.panel.appendChild(V.gallery.el);
      V.drawn.push(V.gallery);
    } else if (keep.tab === 'obs') {
      if (!V.chats) V.chats = window.LookSources.create({ ctx: V.ctx, get list() { return sources(); }, set list(v) { V.sources = v; follow(); }, nameOf, data: () => V.data, open: goTo });
      V.panel.appendChild(V.chats.el);
      V.drawn.push(V.chats);
    } else if (V.css) {
      V.panel.appendChild(h('div.notice', [icon('info', 18), h('div.grow', [h('span.title', { text: t('css.title') }), h('span.hint', { text: t('css.text') })])]));
    } else {
      drawEdit();
    }
    sync();
  }
  function sync() {
    for (const one of V.drawn || []) one.sync();
    if (V.syncHead) V.syncHead();
    if (V.steps && V.past) {
      V.steps.children[0].disabled = !V.past.back;
      V.steps.children[1].disabled = !V.past.forth;
    }
    if (V.picture) {
      V.picture.fills(fills());
      V.picture.sparse(!V.css && !P.messages(V.env.read));
      V.picture.room(...roomNow());
      V.picture.zoom(zoomNow());
      V.picture.scene(sceneNow());
    }
    syncShape();
  }
  const add = el => { V.panel.appendChild(el); return el; };
  // A block of settings; `title` stands above it.
  function card(controls, title, hint) {
    const list = window.LookControls.draw(controls, V.env);
    const el = add(h('section.lk-part', [title ? h('div.lk-heading', [h('h2', { text: t(title) }), hint ? h('p.hint', { text: t(hint) }) : null]) : null, list.el]));
    // Nothing of it may mean anything for the way this chat goes.
    V.drawn.push({ sync() { el.hidden = !list.sync(); } });
    return el;
  }

  // ---------- the first page ----------
  // The style and what it is like; below it its ready sets of colours. What has been changed is a copy, and people who do
  // not know that are afraid of spoiling the ready one.
  function headline() {
    const name = h('h2.ellipsis');
    const more = h('button.btn.small.icon.ghost', { type: 'button', 'aria-haspopup': 'menu', title: t('style.menu'), 'aria-label': t('style.menu'), on: { click: () => styleMenu(ownOf(V.ref), more) } }, icon('more', 16));
    const about = h('p.hint');
    V.syncHead = () => {
      name.textContent = nameOf(V.ref);
      const p = presetOf(V.from);
      about.textContent = isOwn(V.ref) && p ? t('style.own', { name: p.name }) : aboutOf(V.from);
    };
    add(h('div.lk-headline', [h('div.lk-headrow', [name, h('span.grow'), more]), about]));
  }
  function aboutOf(ref) {
    const p = presetOf(ref);
    return !p ? '' : p.about || (I18n.has('look.about.' + p.id) ? t('about.' + p.id) : '');
  }
  // Which chats a change does not reach.
  function whoChanges() {
    const one = target();
    const names = list => {
      const few = list.length > 4 ? list.slice(0, 3) : list;
      return few.map(s => s.name).join(', ') + (few.length < list.length ? ' ' + t('shared.more', { n: list.length - few.length }) : '');
    };
    const text = h('span.hint.grow');
    const box = add(h('div.lk-shared', { hidden: true }, text));
    V.drawn.push({ sync() {
      const all = sources();
      const others = one ? [] : all.filter(s => s.style && s.style !== V.ref);
      box.hidden = !others.length;
      text.textContent = others.length ? t('shared.not', { names: names(others) }) : '';
    } });
  }
  // On top the style with its colours, size and font, which stay; below them one sheet of settings at a time.
  function drawEdit() {
    headline();
    whoChanges();
    for (const list of P.HEAD) card(list);
    const now = sheetOf(V.view);
    const about = P.messages(V.env.read) ? SHEETS : SHEETS.filter(([id]) => ['effects', 'parts', 'general'].includes(id));
    V.mark = add(h('i.lk-sheets-at', { 'aria-hidden': 'true' }));
    add(h('div.lk-sheets', h('div.lk-strip', { role: 'group', 'aria-label': t('tab.edit') }, about.map(([id, picture]) => h('button', {
      type: 'button', dataset: { nav: id }, 'aria-current': id === now ? 'true' : 'false', on: { click: () => toSheet(id) },
    }, [icon(picture, 18), h('span', { text: t('sheet.' + id) })])))));
    ({ effects: drawWhole, parts: drawPart, special: drawSpecial, motion: drawMotion, general: drawGeneral })[now]();
  }
  const SHEETS = [['effects', 'snow'], ['parts', 'text'], ['special', 'star'], ['motion', 'zap'], ['general', 'sliders']];
  const SHEET_OF = { motion: 'motion', flow: 'general' };
  const sheetOf = view => (view.kind === 'layer' || view.kind === 'decor' || view.id === 'panel' ? 'effects' : view.kind === 'rule' || ['spot', 'combo'].includes(view.id) ? 'special' : view.kind === 'part' ? 'parts'
    : SHEETS.some(([id]) => id === keep.sheet) ? keep.sheet : 'effects');
  const sheetNow = () => (V.view.kind === 'all' ? keep.sheet : sheetOf(V.view));
  function toSheet(id) {
    V.scope = '';
    keep.sheet = id;
    if (id === 'special') toSpecial('combo');
    else if (id === 'parts') show({ kind: 'part', id: shownPart() });
    else show({ kind: 'all' });
  }
  // After another sheet has been drawn: the row it was chosen in stays where it is. Somebody who had read further down, or
  // comes from the picture (`top`), begins at the top of the new one.
  function settle(y, top) {
    const { panel, mark } = V;
    panel.style.minHeight = '';
    if (!mark || !mark.isConnected || keep.tab !== 'edit') { window.scrollTo(0, 0); return; }
    const under = parseFloat(V.root.style.getPropertyValue('--lk-under')) || 0;
    const from = Math.max(0, mark.getBoundingClientRect().top + window.scrollY - under);
    const to = top ? from : Math.min(y, from);
    panel.style.minHeight = Math.ceil(to + window.innerHeight - panel.getBoundingClientRect().top - window.scrollY) + 'px';
    window.scrollTo(0, to);
  }
  // Draws the settings anew, and whoever works with the keyboard stays on the same button.
  function redraw() {
    const y = window.scrollY, on = document.activeElement && document.activeElement.dataset.nav;
    drawPanel();
    settle(y);
    const again = on && V.panel.querySelector('[data-nav="' + on + '"]');
    if (again) again.focus({ preventScroll: true });
  }
  // Sheets within a sheet: [id, draw]. Only one of them is there.
  function sheets(of, list) {
    const now = list.find(([id]) => id === V.sub[of]) || list[0];
    add(h('div.seg.block.lk-sub', { role: 'group' }, list.map(([id, , word]) => h('button', {
      type: 'button', dataset: { nav: of + '.' + id }, text: t(word || 'sub.' + id), 'aria-pressed': String(id === now[0]),
      on: { click: () => { V.sub[of] = id; redraw(); } },
    }))));
    now[1]();
  }

  function drawWhole() {
    for (const list of P.WHOLE) card(list, list.heading, { effects: 'effects.hint' }[list.heading]);
  }
  function drawMotion() {
    scopeRow(P.find('motion'));
    sheets('motion', [
      ['arrive', () => card(P.ARRIVING.filter(c => !c.scoped || V.scope))],
      ['stay', () => card(P.STAYING)],
      ['leave', () => card(P.GOING)],
    ]);
  }
  function drawGeneral() {
    const { main, more } = P.find('flow');
    for (const list of P.GENERAL) card(list, list.heading, { shown: 'shown.tell' }[list.heading]);
    card(main, 'arrange');
    if (more.length) card(more);
  }

  // Counters, the big message, and messages that look different from the others. The usual ones are there to be turned on.
  function drawSpecial() {
    const all = V.M.items(V.past.now, 'special');
    const covered = id => all.some(r => P.sameWhen(r.when, P.RULES.find(x => x.id === id).when));
    const chip = (id, picture, text, on, run) => {
      const now = V.view.id === id && V.view.kind !== 'all';
      return h('button.lk-pill' + (on ? '.on' : ''), { type: 'button', dataset: { nav: 'special.' + id }, 'aria-pressed': String(now), title: text, on: { click: run } },
        [icon(picture, 16), h('span.ellipsis', { text }), on === null ? icon('plus', 14) : h('i', { title: t(on ? 'special.on' : 'special.off') })]);
    };
    const more = h('button.lk-pill', { type: 'button', 'aria-haspopup': 'menu' }, [icon('plus', 16), h('span', { text: t('special.more') })]);
    more.addEventListener('click', e => addRule(e, id => all.some(r => P.ruleKind(r.when) === id)));
    add(h('div.lk-pills', { role: 'group', 'aria-label': t('special') }, [
      chip('combo', 'hash', t('part.combo'), true, () => toSpecial('combo')),
      chip('spot', 'star', t('part.spot.short'), V.M.read(V.past.now, '', 'spot.on') !== false, () => toSpecial('spot')),
    ].concat(
      all.map(r => chip(r.id, ruleIcon(r), ruleName(r), r.on !== false, () => toSpecial(r.id))),
      USUAL.filter(id => !all.some(r => r.id === id) && !covered(id)).map(id => chip(id, RULE_ICON[id], t('rule.' + id), null, () => startRule(P.RULES.find(x => x.id === id)))),
      [more])));
    if (V.view.kind === 'rule') drawRule();
    else if (V.view.kind === 'part') drawBig(P.find(V.view.id));
    else add(h('p.hint', { text: t('special.choose') }));
  }
  function toSpecial(id) {
    const big = id === 'combo' || id === 'spot';
    V.scope = big ? id : '#' + id;
    show({ kind: big ? 'part' : 'rule', id });
  }
  // The parts of a message that this style has.
  const details = () => P.details(V.env.read, path => V.M.says(V.past.now, '', path));

  // The parts of a message: one of them is open right below. Those that are not shown are pale.
  const shownPart = () => { const ids = details(); return ids.includes(keep.part) ? keep.part : ids[0]; };
  function strip(now, run) {
    const parts = P.messages(V.env.read) ? details() : ['emote'];
    const word = id => t(I18n.has('look.strip.' + id) ? 'strip.' + id : 'part.' + id);
    const pale = id => { const has = SHOWN_AS[id]; return !!has && !window.LookControls.hasPart(V.env.read, has); };
    const buttons = parts.map(id => h('button', {
      type: 'button', dataset: { nav: 'part.' + id }, title: t('part.' + id), 'aria-label': t('part.' + id), 'aria-current': id === now ? 'true' : 'false',
      on: { click: () => run(id) },
    }, [icon(P.find(id).icon, 18), h('span', { text: word(id) })]));
    add(h('div.lk-strip.many', { role: 'group', 'aria-label': t('details') }, buttons));
    V.drawn.push({ sync() { parts.forEach((id, i) => buttons[i].classList.toggle('pale', pale(id))); } });
  }
  const toAll = () => { V.scope = ''; show({ kind: 'all' }); };

  // For whom the changes count: a choice as soon as some messages have a look of their own.
  function scopeRow(part) {
    if (part.scope || !(part.main.concat(part.more).some(c => /^(card|motion)\./.test(c.path || '') || c.items))) return;
    if (part.id === 'flow') return;
    const rules = V.M.items(V.past.now, 'special');
    const list = [['', t('scope.all')]].concat(rules.map(r => ['#' + r.id, ruleName(r)]), [['spot', t('part.spot')], ['combo', t('part.combo')]]);
    const now = list.find(x => x[0] === V.scope) || list[0];
    const b = h('button.lk-scope-to', { type: 'button', 'aria-haspopup': 'menu' }, [h('span.ellipsis', { text: now[1] }), icon('chevron-down', 14)]);
    b.addEventListener('click', () => Api.menu(b, list.map(([v, text], i) => ({ label: text, checked: v === now[0], run: () => { V.scope = v; show(V.view); } })), { align: 'start', label: t('scope') }));
    add(h('div.lk-scope' + (now[0] ? '.on' : ''), [h('span.lk-label', { text: t('scope') + ':' }), b]));
    if (now[0]) ownDots();
  }
  // What the dots in the corners of the settings mean, said once on a page that may have some.
  const ownDots = () => add(h('p.hint.lk-dots', [h('i', { 'aria-hidden': 'true' }), h('span', { text: t('own.tell') })]));
  const LETTERS = { name: 'more.letters', text: 'more.letters', frame: 'more.box', bubble: 'more.box', head: 'more.box' };
  function drawPart() {
    const part = P.find(V.view.kind === 'part' ? V.view.id : shownPart()) || P.find('text');
    strip(part.id, id => show({ kind: 'part', id }));
    scopeRow(part);
    partOf(part);
  }
  function partOf(part) {
    if (part.main.length) card(part.main);
    const more = part.more.filter(c => !c.scoped || V.scope);
    if (more.length) card(more, LETTERS[part.id]);
  }
  // The counter and the big message.
  function drawBig(part) {
    V.scope = part.scope;
    sheets(part.id, [
      ['main', () => {
        card(part.main);
        // When it shows is not a matter of the style: it is set for every chat, elsewhere.
        if (part.id === 'spot') link('clock', t('part.spot.when'), () => { const was = place(); turn('obs'); V.trail.push(Object.assign(was, { link: true })); V.chats.show('spot'); });
        else link('layers', t('part.combo.when'), () => V.ctx.go('antispam', '', 'combo'));
      }],
      part.more.length && ['look', () => card(part.more)],
      ['arrive', () => card(P.ARRIVING)],
      ['parts', partsIn],
    ].filter(Boolean));
  }
  function link(picture, text, run) {
    add(h('button.lk-line.wide', { type: 'button', on: { click: run } }, [icon(picture, 18), h('span.ellipsis', { text }), icon('chevron-right', 16)]));
  }
  // The parts again, but only for the messages that are being changed.
  function partsIn() {
    const ids = details();
    const now = ids.includes(V.sub.part) ? V.sub.part : 'text';
    strip(now, id => { V.sub.part = id; redraw(); bring(id); });
    partOf(P.find(now));
  }

  const ruleIcon = r => RULE_ICON[P.ruleKind(r.when)] || 'users';
  const ruleName = r => r.name || whom(r.when);
  // In words whom a rule is for: "Donations, with a text".
  function whom(when) {
    const kind = P.ruleKind(when), w = when || {};
    const list = (key, names) => names.map(n => t(key + '.' + n)).join(', ');
    const quoted = names => names.slice(0, 2).join(', ') + (names.length > 2 ? '…' : '');
    const words = [];
    if ((w.events || []).length) words.push(I18n.has('look.rule.' + kind) ? t('rule.' + kind) : list('events', w.events));
    if ((w.roles || []).length) words.push(!words.length && w.roles.length === 1 && I18n.has('look.rule.' + kind) ? t('rule.' + kind) : list('roles', w.roles));
    if ((w.platforms || []).length) words.push(list('platforms', w.platforms));
    if ((w.people || []).length) words.push(quoted(w.people));
    if ((w.words || []).length) words.push('«' + quoted(w.words) + '»');
    if (w.mention) words.push(t('rule.mentions'));
    if (w.loud) words.push(t('rule.loud'));
    if (w.emotes) words.push(t('rule.emotes'));
    if (w.plain) words.push(t('rule.plain'));
    if (w.letters === 1 && words.length) words.push(t('rule.withText'));
    else if (w.letters > 0) words.push(t('rule.letters', { n: w.letters }));
    if (w.lettersMax === 1 && words.length) words.push(t('rule.noText'));
    else if (w.lettersMax > 0) words.push(t('rule.lettersMax', { n: w.lettersMax }));
    return words.join(', ') || t(kind && I18n.has('look.rule.' + kind) ? 'rule.' + kind : 'rule');
  }
  function drawRule() {
    const rule = V.M.items(V.past.now, 'special').find(r => r.id === V.view.id);
    if (!rule) return;
    V.scope = '#' + rule.id;
    const more = h('button.btn.small.icon.ghost', { type: 'button', title: t('more'), 'aria-label': t('more') }, icon('more', 16));
    more.addEventListener('click', () => Api.menu(more, [
      { label: t('rule.rename'), icon: 'edit', run: async () => { const v = await askText(t('rule.rename'), ruleName(rule), 40); if (v) changeWith(V.M.write(V.past.now, '', 'special.#' + rule.id + '.name', v), ''), drawPanel(); } },
      { label: t('rule.first'), icon: 'arrow-up', run: () => changeWith(V.M.move(V.past.now, 'special', '#' + rule.id, 99), '') },
      '-',
      { label: I18n.t('common.delete'), icon: 'trash', danger: true, run: () => removeItem('special', rule.id) },
    ], { align: 'end' }));
    // For whom, before how it looks; one press leads to where that is changed.
    const text = h('span.ellipsis');
    const to = h('button.lk-scope-to', { type: 'button', title: t('when'), on: { click: () => { V.sub.rule = 'whom'; redraw(); } } }, [text, icon('chevron-right', 14)]);
    add(h('div.lk-scope.on', [h('span.lk-label', { text: t('when.short') + ':' }), to, h('span.grow'), more]));
    V.drawn.push({ sync() { const now = V.M.items(V.past.now, 'special').find(r => r.id === rule.id); if (now) text.textContent = whom(now.when); } });
    const at = 'special.#' + rule.id;
    card([{ kind: 'switch', path: at + '.on', label: 'special.use' }]);
    sheets('rule', [
      ['look', () => { ownDots(); card(P.ruleLook(V.M.box(V.past.now, V.scope))); }],
      ['arrive', () => card(P.ARRIVING)],
      ['parts', partsIn],
      ['whom', () => card(P.ruleWhen(at))],
    ]);
  }
  function startRule(r) {
    const id = V.M.freeId(V.past.now, 'special', r.id);
    const item = { id, when: r.when, card: { name: { face: { paint: 'accent' } }, frame: { wash: 'accent', washAlpha: 30 } } };
    const next = V.M.add(V.past.now, 'special', item);
    if (!next) { V.ctx.toast(t('special.full'), { kind: 'error' }); return; }
    changeWith(next, '');
    V.scope = '#' + id;
    show({ kind: 'rule', id });
  }
  const addRule = (e, have) => Api.menu(e.currentTarget, P.RULES.filter(r => !have(r.id)).map(r => ({ label: t('rule.' + r.id), icon: RULE_ICON[r.id], run: () => startRule(r) })), { align: 'end', label: t('special') });

  function removeItem(path, id) {
    changeWith(V.M.remove(V.past.now, path, '#' + id), '');
    toAll();
    V.ctx.toast(t('removed'), { kind: 'ok', action: { label: t('back'), run: () => { if (V) undo(-1); } } });
  }
  // A new picture, line of text, frame or sticker: it is seen at once, and its settings open.
  function addOwn(what) {
    const put = (path, wanted, item) => {
      const id = V.M.freeId(V.past.now, path, wanted);
      const next = V.M.add(V.past.now, path, Object.assign({ id }, item));
      if (!next) { V.ctx.toast(t('extra.full'), { kind: 'error' }); return; }
      changeWith(next, '');
      V.scope = '';
      show({ kind: path === 'card.decor' ? 'decor' : 'layer', id });
    };
    if (what === 'text') { put('scene.layers', 'text', { kind: 'text', text: t('layer.text.first'), x: 50, y: 12, above: true, face: { size: 28, weight: 700 } }); return; }
    if (what === 'frame') { put('scene.layers', 'frame', { kind: 'frame', x: 50, y: 50, w: 96, h: 96, frame: { on: true, paint: 'base', alpha: 0, border: 4, borderPaint: 'accent', borderAlpha: 100, radius: 14 } }); return; }
    if (what === 'decor') { put('card.decor', 'sign', { text: '\u2605', at: 'topRight', face: { size: 30, paint: 'accent' } }); return; }
    V.image.onchange = async () => {
      const file = V.image.files && V.image.files[0];
      V.image.value = '';
      const image = file ? await upload(file) : '';
      if (!image || !V) return;
      put('scene.layers', 'image', { kind: 'image', image, x: 50, y: 50, w: 30, above: true });
    };
    V.image.click();
  }

  // ---------- a style as a whole ----------
  function askText(title, value, max) {
    const input = h('input.input', { type: 'text', value, maxlength: String(max || 60), 'aria-label': title });
    const p = V.ctx.ask({ title, body: input, buttons: [
      { label: I18n.t('common.cancel'), value: '', kind: 'ghost' }, { label: I18n.t('common.save'), value: 'ok', kind: 'primary' }] });
    input.focus();
    input.select();
    input.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); input.closest('dialog').querySelector('.primary').click(); } });
    return p.then(v => (v === 'ok' ? input.value.trim() : ''));
  }
  async function post(body, done) {
    await flush();
    const r = await Api.post('/api/styles', Object.assign({ origin: V.ctx.pid }, body));
    if (!V) return;
    if (!r || r.ok === false) { failed(r); return; }
    take(r);
    if (done) await done(r); else render();
  }
  // The menu of a style; a ready one can only be copied and saved to a file.
  const styleMenu = (own, anchor) => Api.menu(anchor, styleItems(own, own ? own.id : V.ref), { align: 'start', label: t('style.menu') });
  function styleItems(own, ref, more) {
    return [
      more && { label: t('menu.use'), icon: 'check', disabled: V.ref === ref, run: () => use(ref) },
      own && { label: t('style.rename'), icon: 'edit', run: async () => { const name = await askText(t('style.rename'), own.name); if (name) post({ rename: { id: ref, name } }); } },
      { label: t('style.copy'), icon: 'copy', run: () => post({ copy: ref }, r => use(r.id)) },
      own && own.from && { label: t('style.reset'), icon: 'refresh', hint: nameOf(own.from), run: async () => {
        const r = await Api.get('/api/styles/design?id=' + encodeURIComponent(own.from));
        if (V && r && r.design && V.ref === ref) changeWith(r.design, ''), drawPanel();
      } },
      { label: t('style.toFile'), icon: 'download', run: () => exportStyle(ref) },
      own && '-',
      own && { label: I18n.t('common.delete'), icon: 'trash', danger: true, run: async () => {
        const ok = await V.ctx.confirm({ title: t('style.delete.title', { name: own.name }), text: t('style.delete.text'), ok: I18n.t('common.delete'), danger: true });
        // What cannot come back would make the way back stop there: it begins anew.
        if (ok) post({ delete: ref }, () => { steps.clear(); return open(wantedRef()); });
      } },
    ].filter(Boolean);
  }
  async function exportStyle(ref) {
    await flush();
    const r = await Api.post('/api/styles/export', { id: ref });
    if (!V) return;
    if (!r || r.ok === false) failed(r);
    else V.ctx.toast(r.path ? t('style.saved', { path: r.path }) : t('style.saved.plain'), { kind: 'ok' });
  }
  async function importStyle(file) {
    let data = null;
    try { data = JSON.parse(await file.text()); } catch (e) { /* not a style */ }
    if (!data) { V.ctx.toast(t('style.notOne'), { kind: 'error' }); return; }
    await post({ import: data }, async r => {
      await use(r.id);
      if (V && r.warn) V.ctx.toast(r.warn, { kind: 'info', duration: 9000 });
    });
  }

  Settings.register({
    id: 'look',
    icon: 'palette',
    areas: ['look'],
    quiet: true,
    mount(el, ctx) {
      document.body.classList.add('lk-body-page');
      V = { el, ctx, sources: Array.isArray(ctx.chatSources) ? ctx.chatSources.slice() : [], target: null, data: { styles: [], presets: [], groups: [], defaultStyle: '' },
        view: { kind: 'all' }, scope: '', alone: null, drawn: [], folds: new Set(), sub: {}, zoom: 100, trail: [], standIn: null };
      // What moves away from its button would be a menu of nothing.
      V.closeMenu = e => { const m = document.querySelector('.menu'); if (m && !m.contains(e.target)) Api.closeMenu(); };
      window.addEventListener('wheel', V.closeMenu, { passive: true });
      window.addEventListener('touchmove', V.closeMenu, { passive: true });
      V.fit = () => { if (V.picture) fitPicture(); };
      window.addEventListener('resize', V.fit);
      V.keys = e => {
        if (!(e.ctrlKey || e.metaKey) || e.altKey || e.defaultPrevented) return;
        const by = e.code === 'KeyZ' ? (e.shiftKey ? 1 : -1) : e.code === 'KeyY' ? 1 : 0;
        // A text field has steps of its own.
        if (!by || (e.target.matches && e.target.matches('textarea, [contenteditable], input:not([type=range]):not([type=checkbox])'))) return;
        e.preventDefault();
        undo(by);
      };
      window.addEventListener('keydown', V.keys);
      V.env = envFor();
      ctx.rest = stepItems;
      V.file = h('input', { type: 'file', accept: '.json,application/json', hidden: true, on: { change: () => { const f = V.file.files[0]; V.file.value = ''; if (f) importStyle(f); } } });
      V.image = h('input', { type: 'file', accept: 'image/png,image/jpeg,image/gif,image/webp', hidden: true });
      document.body.append(V.file, V.image);
      el.appendChild(h('div', [h('span.skeleton.block'), h('span.skeleton.block')]));
      ctx.on('sources', list => {
        if (!V.M || !Array.isArray(list)) return;
        V.sources = list.slice();
        const was = V.target;
        aim();
        if (V.target !== was) openPicture();
        if (!follow()) { drawTarget(); sync(); }
      });
      ctx.on('styles', (value, raw) => {
        if (!V.M || (raw && raw.origin === ctx.pid)) return;
        const before = ownOf(V.ref);
        // After a break in the connection only the list itself comes.
        take(raw || value);
        const now = ownOf(V.ref);
        // What is open stays open, with its way back, unless somebody else has changed it.
        const same = (before && before.design) === (now && now.design) || L.same(before && before.design, now && now.design);
        if (follow()) return;
        if (!same && !V.dirty && !V.saving) open(V.ref);
        else sync();
      });
      ctx.on('prefs', () => { if (V.M) sync(); });
      window.LookControls.platforms(ctx.statuses);
      ctx.on('status', all => { window.LookControls.platforms(all); if (V.M) sync(); });
      ctx.on('online', () => { if (!V) return; if (!V.M) load(); else save(); });
      load();
    },
    visit,
    back,
    unmount() {
      leaving = V.past ? flush(V).catch(() => null) : null;
      for (const timer of ['timer', 'flying', 'acting', 'slowed', 'example', 'watching']) clearTimeout(V[timer]);
      window.removeEventListener('wheel', V.closeMenu);
      window.removeEventListener('touchmove', V.closeMenu);
      window.removeEventListener('resize', V.fit);
      window.removeEventListener('keydown', V.keys);
      if (V.sizes) V.sizes.disconnect();
      if (V.steps) V.steps.remove();
      if (V.gallery) V.gallery.destroy();
      if (V.picture) V.picture.destroy();
      V.file.remove();
      V.image.remove();
      document.body.classList.remove('lk-body-page');
      V = null;
    },
  });
})();
