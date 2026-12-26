// A chat drawn by the program, on a canvas of a page.
//
//   const view = StageView.create(canvas, { view: 'style:cards', samples: true, on: { picture() { … } } });
//
// The pictures come through a WebSocket, GET /stage; what is said there is described in
// crates/server/src/stage_socket.rs. The canvas needs a size from CSS. It gets as many pixels as the screen
// has there, so letters are sharp at any scale of the screen. While nothing in the chat moves, nothing is sent
// or drawn. A canvas that cannot be seen gets no pictures; after a while it leaves, and comes back when
// somebody looks again. If the program is gone it waits for it.
//
// What can be said at the beginning, and changed later by the method of the same name (view.zoom(120)):
//   scale     px of the page for one px of the design (1)
//   zoom      the size of the text in percent; without it as the source has it
//   parts     'all', 'chat' or 'cards'; without it as the source has it
//   behind    { color: '#203040' }, { checker: true } or { picture: 'day' } (night, forest, arena, /img/…);
//             without it there is nothing: the page shines through
//   samples   true: sample messages stand there while nobody writes, or come one after another in a style whose
//             messages fly past. Or which: 'chat', 'events', 'long', 'none'
//   draft     a design in place of the one of the source or style
//   options   settings that count for this canvas only
//   stream    'calm', 'busy' or 'flood': samples keep coming as if people were writing; 'off': no more. Previews only
//   hold      true: the chat stands still while somebody changes the design, and what view.follow() asked for stays
//             where it is; false: life goes on. Previews only
// and only at the beginning or with view.show({ … }):
//   view      whose chat: the id of a source, 'style:<id>', or nothing for the style in use
//   live      false: nothing of the real chat, only samples
//   kind      'overlay': viewers see this page. Otherwise it is a preview; `pid` is the page it belongs to
//
// What it tells the page (`on`):
//   ready()         it is connected, now or again, or its style has no CSS any more: pictures are on their way
//   picture(about)  another picture is on the canvas: { size: [w, h], tiles, bytes, whole }
//   follow(place)   where the part is that view.follow() asked for, with every picture; null: nowhere
//   page()          the style has CSS of its own: only the page of the first versions can show that
//   offline()       there is no connection to the program
//   sorry(text)     something cannot be done, in the language of the interface
//   hello(about)    the first thing after ready(): { build } of the program
//
// Questions: view.hit(x, y) and view.find(owner, part, alone) give a promise of { owner, part, around, special, alone }
// or null, in px of the page from the corner of the canvas; `alone` is about emotes: those of messages that have
// nothing else (true), or those among words (false). view.follow(owner, part) asks for the same with every picture,
// view.follow(null) no longer. view.mark(true) says early that they will be asked: without it the first answer may be
// null.
//
// view.say(what) lets a sample message come (message, emotes, emoteWords, emoteAlone, reply, subscription, donation, raid,
// reward, combo, spotlight, storm), view.replay() lets everybody arrive once more, view.farewell() leave and come back, view.close() is the end.
(function (root) {
  'use strict';

  const FIRST_RETRY = 250;
  const MAX_RETRY = 10000;
  const FULL_RETRY = 20000; // every place is taken: somebody has to leave first
  const OPEN_TIMEOUT = 10000;
  const LEAVE_AFTER = 30000; // out of sight for this long
  const PAUSE = 12; // ms between two pictures at least: 60 in a second on most screens, never 240

  const TRY_LATER = 1013; // how the program ends a connection when it has no room for it

  function create(canvas, options) {
    const want = Object.assign({ scale: 1, live: true }, options);
    const on = want.on || {};
    const paper = canvas.getContext('2d');

    let socket = null; // the connection, or the attempt at one
    let open = false; // it can be used
    let closed = false;
    let offline = false; // the page knows that there is no connection
    let retry = 0;
    let delay = FIRST_RETRY;
    let leave = 0;

    let css = [0, 0]; // the size of the canvas in px of the page
    let pixels = [0, 0]; // and in pixels of the screen
    let sized = ''; // what the program knows about it
    let inSight = false;

    let asked = false; // the program knows that the page is ready for a picture
    let frame = 0;
    let last = 0;

    let marked = false;
    let followed = null;
    let place; // where that is on the next picture
    const questions = new Map();
    let number = 0;

    const call = (name, data) => {
      if (typeof on[name] !== 'function') return;
      try { on[name](data); } catch (e) { console.error(e); }
    };
    const send = message => { if (open) socket.send(JSON.stringify(message)); };
    const awake = () => inSight && !document.hidden && pixels[0] > 0 && pixels[1] > 0;

    // ---------- the connection ----------
    function connect() {
      clearTimeout(retry);
      retry = 0;
      if (socket || closed || !awake()) return;
      const url = new URL('/stage', document.baseURI);
      url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
      const ws = new WebSocket(url.href);
      ws.binaryType = 'arraybuffer';
      socket = ws;
      const slow = setTimeout(() => ws.close(), OPEN_TIMEOUT);
      ws.onmessage = e => {
        clearTimeout(slow);
        if (ws !== socket) return;
        if (typeof e.data !== 'string') { draw(e.data); return; }
        let told;
        try { told = JSON.parse(e.data); } catch (err) { return; }
        hear(told);
      };
      ws.onclose = e => {
        clearTimeout(slow);
        if (ws === socket) lost(e.code === TRY_LATER);
      };
    }

    function forget() {
      const ws = socket;
      socket = null;
      open = asked = false;
      place = undefined;
      for (const answer of questions.values()) answer(null);
      questions.clear();
      return ws;
    }

    function lost(full) {
      forget();
      // Whoever has just read that there is no room does not have to read that there is no connection.
      if (!offline && !full) {
        offline = true;
        call('offline');
      }
      retry = setTimeout(connect, full ? FULL_RETRY : delay);
      delay = Math.min(delay * 2, MAX_RETRY);
    }

    function hangUp() {
      const ws = forget();
      if (ws) ws.close();
    }

    // Somebody looks again, or nobody any more.
    function look() {
      if (closed) return;
      clearTimeout(leave);
      if (!awake()) leave = setTimeout(hangUp, LEAVE_AFTER);
      else if (socket) ask();
      else if (!retry) connect();
    }

    // ---------- what is said ----------
    const sizes = () => ({ size: pixels, scale: want.scale * (window.devicePixelRatio || 1) });
    function introduce() {
      const samples = want.samples;
      const size = sizes();
      sized = JSON.stringify(size);
      send(Object.assign({
        do: 'open', view: want.view, kind: want.kind, pid: want.pid, live: want.live !== false, samples: !!samples,
        zoom: want.zoom, parts: want.parts, behind: want.behind,
      }, size));
      if (want.draft) send({ do: 'draft', design: want.draft });
      if (want.options) send({ do: 'options', options: want.options });
      if (typeof samples === 'string') send({ do: 'samples', set: samples });
      if (marked) send({ do: 'mark', on: true });
      if (followed) send(Object.assign({ do: 'follow' }, followed));
      if (want.stream && want.stream !== 'off') send({ do: 'stream', rate: want.stream });
      if (want.hold) send({ do: 'hold', on: true });
      asked = true;
      send({ do: 'next' });
    }

    function hear(told) {
      if (told.hello) {
        open = true;
        offline = false;
        delay = FIRST_RETRY;
        introduce();
        call('ready');
        call('hello', told.hello);
      } else if ('hit' in told) {
        const answer = questions.get(told.n);
        questions.delete(told.n);
        if (answer) answer(inPage(told.hit));
      } else if ('follow' in told) {
        place = told.follow;
      } else if ('page' in told) {
        call(told.page ? 'page' : 'ready');
      } else if (told.sorry) {
        call('sorry', told.sorry);
      }
    }

    // ---------- pictures ----------
    // Tells the program that the page is ready for one more, when the screen is.
    function ask() {
      if (asked || frame || !open || !awake()) return;
      frame = requestAnimationFrame(now => {
        frame = 0;
        if (now - last < PAUSE) { ask(); return; }
        if (asked || !open || !awake()) return;
        last = now;
        asked = true;
        send({ do: 'next' });
      });
    }

    function draw(bytes) {
      const head = new DataView(bytes);
      const u16 = at => head.getUint16(at, true);
      if (head.getUint8(0) !== 1) return;
      const [tiles, width, height] = [u16(2), u16(4), u16(6)];
      // Another size empties the canvas. The whole picture follows in the same moment, so nobody sees that.
      if (canvas.width !== width) canvas.width = width;
      if (canvas.height !== height) canvas.height = height;
      for (let i = 0, at = 8; i < tiles; i++) {
        const [x, y, w, h] = [u16(at), u16(at + 2), u16(at + 4), u16(at + 6)];
        paper.putImageData(new ImageData(new Uint8ClampedArray(bytes, at + 8, w * h * 4), w, h), x, y);
        at += 8 + w * h * 4;
      }
      asked = false;
      call('picture', { size: [width, height], tiles, bytes: bytes.byteLength, whole: (head.getUint8(1) & 1) === 1 });
      if (place !== undefined) {
        const found = inPage(place);
        place = undefined;
        call('follow', found);
      }
      ask();
    }

    // ---------- places ----------
    // Pixels of the picture and px of the page.
    const ratio = () => [canvas.width / (css[0] || 1), canvas.height / (css[1] || 1)];
    function inPage(found) {
      if (!found) return null;
      const by = ratio();
      return Object.assign({}, found, { around: found.around.map((v, i) => v / by[i % 2]) });
    }
    function question(message) {
      if (!marked) view.mark(true);
      if (!open) return Promise.resolve(null);
      const n = ++number;
      return new Promise(answer => {
        questions.set(n, answer);
        send(Object.assign({ n }, message));
      });
    }

    // ---------- the canvas ----------
    function measured() {
      if (!open || !(pixels[0] > 0 && pixels[1] > 0)) return;
      const size = sizes();
      const now = JSON.stringify(size);
      if (now === sized) return;
      sized = now;
      send(Object.assign({ do: 'size' }, size));
    }

    function measure(entries) {
      const now = entries[entries.length - 1];
      css = [now.contentRect.width, now.contentRect.height];
      // The browser knows best on which pixels the edges come to lie. Only where the developer tools play another
      // screen it does not count the pixels of that one.
      const box = now.devicePixelContentBoxSize && now.devicePixelContentBoxSize[0];
      const exact = box ? [box.inlineSize, box.blockSize] : [];
      const by = window.devicePixelRatio || 1;
      pixels = css.map((v, i) => (Math.abs(exact[i] - v * by) <= 1 ? exact[i] : Math.round(v * by)));
      measured();
      look();
    }
    // Both sizes are watched: zooming the page can change one of them and leave the other as it is.
    const watchers = [];
    for (const box of ['content-box', 'device-pixel-content-box']) {
      const watcher = new ResizeObserver(measure);
      try {
        watcher.observe(canvas, { box });
        watchers.push(watcher);
      } catch (e) { /* a browser that does not know the pixels of its screen so well */ }
    }
    const eyes = new IntersectionObserver(entries => {
      inSight = entries[entries.length - 1].isIntersecting;
      look();
    });
    eyes.observe(canvas);
    document.addEventListener('visibilitychange', look);

    // ---------- for the page ----------
    const change = (name, message) => value => {
      want[name] = value;
      send(message(value));
    };
    const view = {
      scale(value) { want.scale = value; measured(); },
      zoom: change('zoom', zoom => ({ do: 'zoom', zoom })),
      parts: change('parts', parts => ({ do: 'parts', parts })),
      behind: change('behind', behind => ({ do: 'behind', behind })),
      samples: change('samples', set => ({ do: 'samples', set: typeof set === 'string' ? set : set ? 'chat' : 'none' })),
      draft: change('draft', design => ({ do: 'draft', design })),
      options: change('options', settings => ({ do: 'options', options: settings || {} })),
      stream: change('stream', rate => ({ do: 'stream', rate })),
      hold: change('hold', yes => ({ do: 'hold', on: !!yes })),
      // Another chat in the same place. What is not named stays as it is.
      show(changes) {
        Object.assign(want, changes);
        if (open) introduce();
      },
      say(what) { send({ do: 'say', what }); },
      replay() { send({ do: 'replay' }); },
      farewell() { send({ do: 'farewell' }); },
      mark(yes) {
        marked = !!yes;
        send({ do: 'mark', on: marked });
      },
      hit(x, y) {
        const by = ratio();
        return question({ do: 'hit', at: [x * by[0], y * by[1]] });
      },
      find: (owner, part, alone) => question({ do: 'find', owner: owner || undefined, part, alone }),
      follow(owner, part) {
        followed = part ? { owner: owner || undefined, part } : null;
        if (followed && !marked) view.mark(true);
        send(Object.assign({ do: 'follow' }, followed));
      },
      close() {
        if (closed) return;
        closed = true;
        clearTimeout(retry);
        clearTimeout(leave);
        cancelAnimationFrame(frame);
        for (const watcher of watchers) watcher.disconnect();
        eyes.disconnect();
        document.removeEventListener('visibilitychange', look);
        hangUp();
      },
      get connected() { return open; },
    };
    return view;
  }

  root.StageView = { create };
})(window);
