// The live picture of the chat in the style editor: what is under the mouse gets a frame with its name, a click chooses
// it, pulling moves it, its corners and the wheel make it larger or smaller. Samples keep coming as if people were
// writing; while somebody points at a part, has chosen or pulls one, the chat stands still for them.
//
// LookPicture.create(env) → { el, … }. The picture itself comes from the engine (stage-view.js). `env`:
//   spec(hit)            what can be done with a part: { name, drag: [x, y], size, pads: [x, y], radius, turn, percent }
//                        (paths of settings; percent: x and y count in percent of the picture), null = nothing
//   picked(hit)          a part was clicked, null = beside everything
//   read(path) change(values, key)   for the part that is chosen
//   field(path)          its limits
//   soft(path)           [from, to]: how far it can be pulled without looking broken, null = as far as its limits
//   removed()            Delete was pressed
//   gone()               the chosen part is nowhere any more: nothing is chosen now
//   undo(steps)
//   scene(id) height(px) pace(id)   what was chosen below the picture
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (key, params) => I18n.t('look.' + key, params);
  const clamp = (v, from, to) => Math.max(from, Math.min(to, v));
  const PULL = 4;       // px of the mouse before a click becomes a pull
  const EDGE = 4;       // px between a frame and the edge of the picture, so that its corners can be reached
  const TINY = 26;      // px: a frame smaller than this has no room for all its handles
  const SMALL = 56;     // px: in a frame smaller than this the handle for roundness needs the place of two others
  const TINY_EDGE = 12; // the same as EDGE for those: their handles stand further away
  const NAME = 22;      // px: how high the name of a part is
  const ENOUGH = 80;    // px of a text at the edge of the picture that are worth a frame
  const SLOW = 48;      // px: something smaller than this grows as slowly as if it were that large
  const LEAST = 12;     // px of a part that stay in the picture wherever it is moved
  const RELEASE = 600;  // ms the chat waits before it goes on
  const POINTING = 2500; // ms after which a mouse that lies still is not pointing at anything
  const COMES = 1200;   // ms until a sample can be seen
  const GONE = 400;     // ms after which a part that is not in the picture any more is given up

  const SCENES = [['day', { picture: 'day' }], ['night', { picture: 'night' }], ['forest', { picture: 'forest' }], ['arena', { picture: 'arena' }], ['none', { checker: true }]];
  const PACES = ['off', 'calm', 'busy', 'flood'];
  const SAY = [['message', 'message'], ['emotes', 'smile'], ['donation', 'star'], ['subscription', 'users'], ['raid', 'zap'], ['reward', 'bell'], ['combo', 'hash'], ['spotlight', 'screen'], ['storm', 'list']];

  function create(env) {
    const canvas = h('canvas.lk-canvas', { tabindex: '0', role: 'img', 'aria-label': t('stage.label') });
    const hover = h('div.lk-mark.hover', { hidden: true, 'aria-hidden': 'true' }, h('span'));
    const name = h('span');
    const corners = ['nw', 'ne', 'sw', 'se'].map(c => h('i.lk-corner.' + c, { dataset: { grip: c } }));
    const edges = ['n', 'e', 's', 'w'].map(c => h('i.lk-edge.' + c, { dataset: { grip: c } }));
    const dot = h('i.lk-radius', { dataset: { grip: 'radius' }, title: t('radius') });
    const turn = h('i.lk-turn', { dataset: { grip: 'turn' }, title: t('turn') });
    const mark = h('div.lk-mark.on', { hidden: true, 'aria-hidden': 'true' }, [name, ...edges, ...corners, dot, turn]);
    const sorry = h('p.lk-sorry', { hidden: true });
    const screen = h('div.lk-screen', [canvas, hover, mark]);
    const box = h('div.lk-stage', [screen, sorry]);

    let view = null;       // the connection to the engine
    let options = null;    // what it was opened with, kept up to date
    let scale = 1;         // px of the page for one px of the design, without the size of the chat
    let zoom = 100;
    let chosen = null;     // { hit, spec }
    let pull = null;       // what is being pulled
    let asking = false;    // one question about the place under the mouse at a time
    let mouse = null;
    let width = 0, height = 0;
    let fills = false;     // the style uses the whole picture: a part of it would show something else than the stream
    let beside = false;    // the picture stands beside the settings, with room for all of the chat
    let pace = 'calm';
    let sparse = false;    // only emotes are shown
    let held = false;      // the chat stands still
    let pointing = 0;      // the timer of a mouse that points at a part, 0 = none does
    let going = 0;         // the timer until the chat goes on
    let missing = 0;       // the timer of a chosen part that is not to be seen
    let lost = null;       // the part that was given up, in case the next change brings it back
    let choice = 0;        // counts the choices, so that an answer that comes too late is not taken for the last one

    // Few messages have emotes: where nothing else is shown, a calm chat would look like one that does not work.
    const rate = () => (sparse && pace === 'calm' ? 'busy' : pace);

    // ---------- the picture ----------
    function open(o) {
      options = Object.assign({ stream: rate() }, o);
      zoom = options.zoom || 100;
      if (view) { choose(null); view.close(); }
      unpoint();
      clearTimeout(going);
      going = 0;
      held = false;
      measure();
      view = StageView.create(canvas, Object.assign({ scale, on: {
        ready() { sorry.hidden = true; view.mark(true); if (chosen) again(chosen.hit); },
        follow: found => { if (chosen) place(found); },
        picture() { box.classList.add('ready'); },
        page() { say(t('stage.css')); },
        sorry: say,
        offline() { hover.hidden = true; mark.hidden = true; },
      } }, options));
    }
    function say(text) {
      sorry.textContent = text;
      sorry.hidden = !text;
    }
    // A column is as wide as the chat in OBS, so that lines break where they do on stream; there is room for its end only.
    // Very wide chats would become too small to read, very narrow ones too large. Whatever uses the whole picture is
    // shown whole, however small that makes it.
    function measure() {
      const r = box.getBoundingClientRect();
      const wide = (options && options.wide) || 450, tall = (options && options.tall) || 700;
      const whole = fills || beside;
      const before = [width, height];
      scale = whole ? clamp(Math.min(r.width / wide, r.height / tall), fills ? 0.02 : 0.4, 1.6) : clamp(r.width / wide, 0.5, 1.5);
      width = whole ? Math.min(r.width, Math.round(wide * scale)) : r.width;
      height = whole ? Math.min(r.height, Math.round(tall * scale)) : r.height;
      screen.style.width = whole ? width + 'px' : '';
      screen.style.height = whole ? height + 'px' : '';
      // The picture in this size comes a moment later. Until then nobody sees the last one squashed: it is cut off, or
      // stands in the corner of a larger one.
      if (width !== before[0] || height !== before[1]) canvas.style.objectFit = width * height > before[0] * before[1] ? 'contain' : 'cover';
      return scale;
    }
    function remeasure() {
      if (!view) return;
      const before = scale;
      measure();
      if (scale !== before) view.scale(scale);
    }
    const sizes = new ResizeObserver(remeasure);
    sizes.observe(box);
    const px = () => scale * zoom / 100;

    // ---------- the chat stands still while somebody is at work on it ----------
    function stand() {
      const wanted = !!(chosen || pull || pointing);
      if (wanted) {
        clearTimeout(going);
        going = 0;
        if (!held && view) { held = true; view.hold(true); showPace(); }
      } else if (held && !going) going = setTimeout(goOn, RELEASE);
    }
    function goOn() {
      clearTimeout(going);
      going = 0;
      if (!held) return;
      held = false;
      if (view) view.hold(false);
      hover.hidden = true;
      showPace();
    }
    function point() {
      clearTimeout(pointing);
      pointing = setTimeout(unpoint, POINTING);
      stand();
    }
    // The frame goes with it: what it showed would move on without it.
    function unpoint() {
      clearTimeout(pointing);
      pointing = 0;
      hover.hidden = true;
      stand();
    }

    // ---------- the frames ----------
    function put(el, around) {
      const tiny = around[2] - around[0] < TINY || around[3] - around[1] < TINY;
      // The room beside the picture and above it belongs to the frames, too.
      const [aside, above] = [(box.clientWidth - width) / 2, (box.clientHeight - height) / 2];
      const within = (v, size, more) => clamp(v, Math.max(0, EDGE - more), Math.max(EDGE, size - Math.max(0, (tiny ? TINY_EDGE : EDGE) - more)));
      const [l, r] = [around[0], around[2]].map(v => within(v, width, aside));
      const [tp, b] = [around[1], around[3]].map(v => within(v, height, above));
      const out = around[2] < 0 || around[3] < 0 || around[0] > width || around[1] > height;
      el.hidden = out;
      if (out) return;
      el.style.transform = 'translate(' + (l - 2) + 'px,' + (tp - 2) + 'px)';
      el.style.width = r - l + 4 + 'px';
      el.style.height = b - tp + 4 + 'px';
      // The name stands above, below when there is no room, or else inside.
      const up = tp + above >= NAME, down = height - b + above >= NAME;
      el.classList.toggle('below', !up && down);
      el.classList.toggle('within', !up && !down);
      el.classList.toggle('leftwards', l + el.firstChild.offsetWidth > width + aside);
      el.classList.toggle('tiny', tiny);
      el.classList.toggle('small', Math.min(r - l, b - tp) < SMALL);
    }
    function place(found) {
      clearTimeout(missing);
      missing = 0;
      if (!found || !chosen) {
        mark.hidden = true;
        if (chosen) missing = setTimeout(giveUp, GONE);
        return;
      }
      chosen.hit.around = found.around;
      put(mark, found.around);
      if (chosen.spec.radius) {
        const r = Number(env.read(chosen.spec.radius)) || 0;
        const at = clamp(r * px(), 7, Math.min(found.around[2] - found.around[0], found.around[3] - found.around[1]) / 2);
        dot.style.transform = 'translate(' + at + 'px,' + at + 'px)';
      }
    }

    // Chooses a part. `hit`: what the engine says is there; null: nothing.
    function choose(hit) {
      const spec = hit && env.spec(hit);
      choice++;
      clearTimeout(missing);
      missing = 0;
      lost = null;
      chosen = spec ? { hit, spec } : null;
      hover.hidden = true;
      if (!chosen) {
        mark.hidden = true;
        if (view) view.follow(null);
        stand();
        return;
      }
      name.textContent = spec.name;
      mark.classList.toggle('sizes', !!spec.size);
      mark.classList.toggle('pads', !!spec.pads);
      mark.classList.toggle('rounds', !!spec.radius);
      mark.classList.toggle('turns', !!spec.turn);
      mark.classList.toggle('moves', !!spec.drag);
      place(hit);
      // First which message matters, then the chat stands still: that one keeps its place.
      view.follow(hit.owner, hit.part);
      stand();
    }
    // A change has taken the chosen part away. When nobody else has one, there is nothing to stand still for.
    async function giveUp() {
      missing = 0;
      if (pull) { missing = setTimeout(giveUp, GONE); return; }
      const { hit } = chosen;
      const mine = choice;
      await again(hit);
      if (mine !== choice) return;
      choose(null);
      lost = hit;
      env.gone();
    }
    // A change may have brought it back. It is there as soon as the picture shows the change.
    function regain(tries) {
      missing = setTimeout(async () => {
        missing = 0;
        await again(lost);
        if (lost && !missing && tries > 1) regain(tries - 1);
      }, GONE);
    }
    // What was chosen may be on another message now.
    async function again(hit) {
      const mine = choice;
      const found = await api.where(hit.owner, hit.part, hit.alone) || (/^(layer|spot|combo)/.test(hit.owner) ? null : await api.where(null, hit.part, hit.alone));
      if (mine === choice && found) choose(found);
    }
    // Samples come and movements are played while the chat goes on. What was chosen is chosen again afterwards, on the
    // newest message that has it.
    function during(run) {
      if (!view) return;
      const was = chosen && chosen.hit;
      if (was) choose(null);
      unpoint();
      goOn();
      run();
      const mine = choice;
      if (was) setTimeout(() => { if (mine === choice) again(Object.assign({}, was, /^layer/.test(was.owner) ? null : { owner: null })); }, COMES);
    }

    // ---------- the mouse ----------
    const spot = e => {
      const r = canvas.getBoundingClientRect();
      return [e.clientX - r.left, e.clientY - r.top];
    };
    let inside = false; // the mouse is over the picture
    const sameHit = (a, b) => !!a && !!b && a.owner === b.owner && a.part === b.part;
    async function look() {
      if (asking || !view || pull) return;
      asking = true;
      while (mouse) {
        const at = mouse;
        mouse = null;
        const hit = await view.hit(at[0], at[1]).catch(() => null);
        if (pull) break;
        const spec = hit && env.spec(hit);
        if (!inside) break;
        if (spec) {
          // Until now it was moving: where is it now that it stands?
          if (!held && !mouse) mouse = at;
          point();
        } else unpoint();
        canvas.style.cursor = spec ? (chosen && sameHit(chosen.hit, hit) && spec.drag ? 'move' : 'pointer') : '';
        if (!spec || (chosen && sameHit(chosen.hit, hit))) { hover.hidden = true; continue; }
        hover.firstChild.textContent = spec.name;
        put(hover, hit.around);
      }
      asking = false;
    }
    canvas.addEventListener('pointermove', e => {
      if (pull) { pulled(e); return; }
      mouse = spot(e);
      inside = true;
      look();
    });
    canvas.addEventListener('pointerleave', () => { mouse = null; inside = false; unpoint(); });

    canvas.addEventListener('pointerdown', async e => {
      if (e.button || !view) return;
      canvas.setPointerCapture(e.pointerId);
      const at = spot(e);
      const mine = { kind: 'move', from: at, last: at, moved: false, start: null, id: e.pointerId };
      pull = mine;
      hover.hidden = true;
      stand();
      const hit = await view.hit(at[0], at[1]).catch(() => null);
      if (pull !== mine && !mine.up) return;
      if (!sameHit(hit, chosen && chosen.hit) || !hit) {
        env.picked(hit && env.spec(hit) ? hit : null);
      }
      if (mine.up) return;
      begin(mine);
      if (mine.moved) soon();
    });
    // The handles of the frame.
    mark.addEventListener('pointerdown', e => {
      const kind = e.target.dataset && e.target.dataset.grip;
      if (e.button || !kind || !chosen) return;
      e.preventDefault();
      e.target.setPointerCapture(e.pointerId);
      canvas.focus({ preventScroll: true });
      const at = spot(e);
      pull = { kind, from: at, last: at, moved: true, start: null, id: e.pointerId };
      begin(pull);
      stand();
    });
    mark.addEventListener('pointermove', e => { if (pull) pulled(e); });
    for (const el of [canvas, mark]) {
      el.addEventListener('pointerup', let_go);
      el.addEventListener('pointercancel', let_go);
    }
    function let_go() {
      if (!pull) return;
      if (drawing) { cancelAnimationFrame(drawing); drawing = 0; apply(pull); }
      pull.up = true;
      pull = null;
      box.classList.remove('pulling');
      stand();
    }
    // One change for a picture is enough, however often the mouse reports.
    let drawing = 0;
    function soon() {
      if (!drawing) drawing = requestAnimationFrame(() => { drawing = 0; if (pull) apply(pull); });
    }

    const number = path => { const v = path ? env.read(path) : 0; return typeof v === 'number' ? v : 0; };
    function begin(p) {
      if (!chosen) return;
      const s = chosen.spec;
      p.around = chosen.hit.around.slice();
      p.start = {
        x: s.drag ? number(s.drag[0]) : 0, y: s.drag ? number(s.drag[1]) : 0, size: number(s.size),
        padX: s.pads ? number(s.pads[0]) : 0, padY: s.pads ? number(s.pads[1]) : 0, radius: number(s.radius), turn: number(s.turn),
      };
    }
    function pulled(e) {
      const p = pull;
      p.last = spot(e);
      p.free = e.shiftKey;
      if (!p.moved && Math.hypot(p.last[0] - p.from[0], p.last[1] - p.from[1]) < PULL) return;
      p.moved = true;
      if (p.start) { box.classList.add('pulling'); soon(); }
    }
    // A value as the setting takes it: in its steps, within its limits.
    function fit(path, v) {
      const f = env.field(path);
      if (!f) return v;
      const step = f.step || 1;
      return clamp(Math.round(Math.round(v / step) * step * 100) / 100, f.min, f.max);
    }
    // A hand is quick: a size stays in its convenient range, unless it was outside of that before.
    function gently(path, v, was) {
      const [from, to] = env.soft(path) || [-Infinity, Infinity];
      return fit(path, clamp(v, Math.min(from, was), Math.max(to, was)));
    }
    function apply(p) {
      if (!chosen || !p.start) return;
      const s = chosen.spec;
      let dx = p.last[0] - p.from[0], dy = p.last[1] - p.from[1];
      const values = {};
      const [l, tp, r, b] = p.around;
      if (p.kind === 'move') {
        if (!s.drag) return;
        // Some of it stays in the picture, or nobody could take hold of it again.
        dx = clamp(dx, Math.min(0, LEAST - r), Math.max(0, width - LEAST - l));
        dy = clamp(dy, Math.min(0, LEAST - b), Math.max(0, height - LEAST - tp));
        const by = s.percent ? [dx / width * 100, dy / height * 100] : [dx / px(), dy / px()];
        let x = p.start.x + by[0], y = p.start.y + by[1];
        if (p.free) { if (Math.abs(dx) > Math.abs(dy)) y = p.start.y; else x = p.start.x; } // Shift: along one line
        if (s.percent && !p.free) { // the middle holds a little
          if (Math.abs(x - 50) < 1.5) x = 50;
          if (Math.abs(y - 50) < 1.5) y = 50;
        }
        if (s.drag[0]) values[s.drag[0]] = fit(s.drag[0], x);
        if (s.drag[1]) values[s.drag[1]] = fit(s.drag[1], y);
      } else if (p.kind === 'radius') {
        values[s.radius] = gently(s.radius, p.start.radius + (dx + dy) / 2 / px(), p.start.radius);
      } else if (p.kind === 'turn') {
        const mid = [(l + r) / 2, (tp + b) / 2];
        const angle = at => Math.atan2(at[1] - mid[1], at[0] - mid[0]) * 180 / Math.PI;
        let v = p.start.turn + angle(p.last) - angle(p.from);
        v = ((v + 180) % 360 + 360) % 360 - 180;
        if (Math.abs(v) < 2 && !p.free) v = 0;
        values[s.turn] = fit(s.turn, v);
      } else if (p.kind.length === 2) {
        if (!s.size) return;
        // From the opposite corner: twice as far away is twice as large. Something small would jump with every pixel.
        const far = [p.kind.includes('w') ? r : l, p.kind.includes('n') ? b : tp];
        const to = [p.from[0] - far[0], p.from[1] - far[1]];
        const was = Math.max(1, Math.hypot(to[0], to[1]));
        const by = (dx * to[0] + dy * to[1]) / was;
        values[s.size] = gently(s.size, p.start.size * Math.max(0, 1 + by / Math.max(was, SLOW)), p.start.size);
      } else if (s.pads) {
        const sideways = p.kind === 'e' || p.kind === 'w';
        const path = s.pads[sideways ? 0 : 1];
        const by = (sideways ? (p.kind === 'e' ? dx : -dx) : (p.kind === 's' ? dy : -dy)) / px();
        const start = sideways ? p.start.padX : p.start.padY;
        values[path] = gently(path, start + by, start);
      }
      env.change(values, 'pull ' + p.kind + ' ' + Object.keys(values).join());
    }

    // The wheel over what is chosen changes its size. Everywhere else it moves the page, as people expect.
    box.addEventListener('wheel', e => {
      if (e.ctrlKey || !chosen || !chosen.spec.size || mark.hidden) return;
      const m = mark.getBoundingClientRect();
      if (e.clientX < m.left || e.clientX > m.right || e.clientY < m.top || e.clientY > m.bottom) return;
      e.preventDefault();
      const by = e.deltaY < 0 ? 1 : -1;
      const path = chosen.spec.size;
      const v = number(path);
      const f = env.field(path) || {};
      const step = Math.max(f.step || 1, f.unit === '%' ? 5 : v >= 40 ? 2 : 1);
      env.change({ [path]: gently(path, v + by * step, v) }, 'wheel ' + path);
    }, { passive: false });

    canvas.addEventListener('keydown', e => {
      const ctrl = e.ctrlKey || e.metaKey;
      if (ctrl && (e.code === 'KeyZ' || e.code === 'KeyY')) {
        e.preventDefault();
        env.undo(e.code === 'KeyY' || e.shiftKey ? 1 : -1);
        return;
      }
      if (!chosen || ctrl || e.altKey) return;
      if (e.key === 'Escape') { e.stopPropagation(); env.picked(null); return; }
      if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); env.removed(chosen.hit); return; }
      const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
      const s = chosen.spec;
      if (!by || !s.drag) return;
      e.preventDefault();
      const values = {};
      const step = (e.shiftKey ? 10 : 1) * (s.percent ? 0.5 : 1);
      s.drag.forEach((path, i) => { if (path && by[i]) values[path] = fit(path, number(path) + by[i] * step); });
      env.change(values, 'keys ' + Object.keys(values).join());
    });

    // ---------- the bar below: what is behind the chat, and somebody writing ----------
    const scenes = SCENES.map(([id]) => h('button.lk-scene.' + id, { type: 'button', 'aria-pressed': 'false', title: t('scene.' + id), 'aria-label': t('scene.' + id),
      on: { click: () => env.scene(id) } }));
    // How busy the chat is: as many bars, or the sign for "stands still".
    const paceButton = h('button.btn.small.icon.lk-pace', { type: 'button', 'aria-haspopup': 'menu' }, [h('span.lk-bars', { 'aria-hidden': 'true' }, [h('i'), h('i'), h('i')]), icon('pause', 14)]);
    paceButton.addEventListener('click', () => Api.menu(paceButton, [{ heading: t('pace') }].concat(PACES.map(id => ({ label: t('pace.' + id), checked: id === pace, run: () => {
      env.pace(id);
      if (chosen) env.picked(null);
      goOn();
    } }))), { align: 'end', label: t('pace') }));
    function showPace() {
      paceButton.dataset.pace = held ? 'held' : pace;
      const text = held ? t('pace.held') : t('pace') + ': ' + t('pace.' + pace);
      paceButton.title = text;
      paceButton.setAttribute('aria-label', text);
    }
    showPace();
    const sayButton = h('button.btn.small.lk-say', { type: 'button', 'aria-haspopup': 'menu' }, [icon('play', 14), h('span', { text: t('say') }), icon('chevron-down', 14)]);
    sayButton.addEventListener('click', () => Api.menu(sayButton, SAY.map(([what, i]) => ({ label: t('say.' + what), icon: i, run: () => api.say(what) }))
      .concat(['-', { label: t('say.replay'), icon: 'refresh', run: () => api.replay() }]), { align: 'end', label: t('say') }));
    const bar = h('div.lk-bar', [h('div.lk-scenes', { role: 'group', 'aria-label': t('scene') }, scenes), h('span.grow'), paceButton, sayButton]);

    // Its lower edge can be pulled: more picture, or more settings.
    const grip = h('div.lk-grip', { role: 'separator', 'aria-orientation': 'horizontal', 'aria-label': t('stage.height'), title: t('stage.height'), tabindex: '0' });
    grip.addEventListener('pointerdown', e => { if (!e.button) { e.preventDefault(); grip.setPointerCapture(e.pointerId); } });
    grip.addEventListener('pointermove', e => { if (grip.hasPointerCapture(e.pointerId)) env.height(e.clientY - box.getBoundingClientRect().top); });
    grip.addEventListener('keydown', e => {
      const by = { ArrowUp: -20, ArrowDown: 20 }[e.key];
      if (by) { e.preventDefault(); env.height(height + by); }
    });

    const api = {
      el: h('div.lk-picturebox', [box, grip, bar]),
      open, choose,
      get chosen() { return chosen && chosen.hit; },
      // Where a part is, whoever shows it; null = nowhere.
      where: (owner, part, alone) => (view ? view.find(owner, part, alone).catch(() => null) : Promise.resolve(null)),
      draft(design) {
        if (view) view.draft(design);
        if (!lost) return;
        clearTimeout(missing);
        regain(5);
      },
      zoom(n) {
        if (n === zoom) return;
        zoom = n;
        if (view) view.zoom(n);
      },
      parts(v) { if (view) view.parts(v); },
      samples(set) { if (view) view.samples(set); },
      say(what) { during(() => view.say(what)); },
      replay() { during(() => view.replay()); },
      // How much of a part can be seen, from 0 to 1. The engine knows nothing of letters outside of the picture: a text
      // that ends at its edge may have more to come, and counts as whole when ENOUGH of it is there.
      seen(hit) {
        const [l, tp, r, b] = hit.around;
        const inside = (from, to, size) => Math.max(0, Math.min(to, size) - Math.max(from, 0));
        const [wide, high] = [inside(l, r, width), inside(tp, b, height)];
        const share = wide / Math.max(1, Math.min(r - l, width)) * high / Math.max(1, Math.min(b - tp, height));
        const cut = l < 1 || tp < 1 || r > width - 1 || b > height - 1;
        return cut ? share * Math.min(1, Math.max(wide, high) / ENOUGH) : share;
      },
      // Nothing new comes for a while, so that the newest message stays the newest one.
      quiet(on) { if (view) view.stream(on ? 'off' : rate()); },
      // How often samples come by themselves.
      pace(id) {
        pace = PACES.includes(id) ? id : 'calm';
        if (view) view.stream(rate());
        showPace();
      },
      sparse(on) {
        if (on === sparse) return;
        sparse = on;
        if (view) view.stream(rate());
      },
      scene(id) {
        const one = SCENES.find(s => s[0] === id) || SCENES[0];
        scenes.forEach((b, i) => b.setAttribute('aria-pressed', String(SCENES[i] === one)));
        if (view) view.behind(one[1]);
        return one[1];
      },
      height(n) { box.style.height = n + 'px'; },
      // Whether the picture stands beside the settings, and whether the style uses all of it.
      beside(on) { beside = on; api.el.classList.toggle('wide', on); remeasure(); },
      fills(on) {
        if (on === fills) return;
        fills = on;
        api.el.classList.toggle('fills', on);
        remeasure();
      },
      // The size of the chat in OBS.
      room(wide, tall) {
        if (!options || (options.wide === wide && options.tall === tall)) return;
        Object.assign(options, { wide, tall });
        remeasure();
      },
      destroy() {
        choice++;
        sizes.disconnect();
        clearTimeout(going);
        clearTimeout(pointing);
        clearTimeout(missing);
        lost = null;
        cancelAnimationFrame(drawing);
        if (view) view.close();
        view = null;
      },
    };
    return api;
  }

  window.LookPicture = { create };
})();
