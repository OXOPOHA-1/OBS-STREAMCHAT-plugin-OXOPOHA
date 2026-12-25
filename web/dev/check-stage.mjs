#!/usr/bin/env node
// Checks js/stage-view.js without a browser and without an engine: what it says and when, what it draws, and what
// it does when nobody looks or nobody answers. Time is simulated. Exits 1 on any difference.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

const SOURCE = fs.readFileSync(new URL('../js/stage-view.js', import.meta.url), 'utf8');

/** stage-view.js in a page with one canvas, and a clock the test turns by hand. */
function page({ dpr = 1, hertz = 60 } = {}) {
  const p = { now: 0, sockets: [], log: [], drawn: [] };
  const timers = new Map();
  let id = 0;
  const later = (fn, at) => { timers.set(++id, { fn, at }); return id; };
  p.wait = ms => {
    const end = p.now + ms;
    for (;;) {
      const next = [...timers].filter(([, t]) => t.at <= end + 1e-6).sort((a, b) => a[1].at - b[1].at)[0];
      if (!next) break;
      timers.delete(next[0]);
      p.now = next[1].at;
      next[1].fn(p.now);
    }
    p.now = end;
  };
  class WebSocket {
    constructor(url) { this.url = url; this.said = []; p.sockets.push(this); }
    send(text) { this.said.push(JSON.parse(text)); }
    close() { this.closed = true; if (this.onclose) this.onclose({ code: 1005 }); }
    tell(message) { this.onmessage({ data: typeof message === 'string' ? message : JSON.stringify(message) }); }
    lose(code = 1006) { this.onclose({ code }); }
  }
  const canvas = {
    size: [300, 150],
    get width() { return this.size[0]; }, set width(v) { this.size[0] = v; p.drawn.push('width ' + v); },
    get height() { return this.size[1]; }, set height(v) { this.size[1] = v; p.drawn.push('height ' + v); },
    getContext: () => ({ putImageData: (d, x, y) => p.drawn.push([x, y, d.width, d.height, Array.from(d.data.slice(0, 4))]) }),
  };
  class ImageData { constructor(data, width, height) { Object.assign(this, { data, width, height }); } }
  const watchers = [];
  class ResizeObserver { constructor(fn) { this.fn = fn; } observe() { watchers.push(this); } disconnect() { this.gone = true; } }
  const eyes = [];
  class IntersectionObserver { constructor(fn) { this.fn = fn; } observe() { eyes.push(this); } disconnect() { this.gone = true; } }
  const listeners = {};
  const document = {
    baseURI: 'http://127.0.0.1:4242/settings', hidden: false,
    addEventListener(name, fn) { listeners[name] = fn; }, removeEventListener(name) { delete listeners[name]; },
  };
  const window = { devicePixelRatio: dpr };
  vm.runInNewContext(SOURCE, {
    window, document, console, URL, WebSocket, ImageData, ResizeObserver, IntersectionObserver, DataView, Uint8ClampedArray,
    setTimeout: (fn, ms) => later(fn, p.now + ms), clearTimeout: n => timers.delete(n),
    requestAnimationFrame: fn => later(fn, (Math.floor(p.now * hertz / 1000 + 1e-6) + 1) * 1000 / hertz), cancelAnimationFrame: n => timers.delete(n),
  });
  p.later = (ms, fn) => later(fn, p.now + ms);
  p.size = (w, h, ratio = window.devicePixelRatio) => {
    window.devicePixelRatio = ratio;
    const exact = p.exact || { inlineSize: Math.round(w * ratio), blockSize: Math.round(h * ratio) };
    for (const o of watchers) if (!o.gone) o.fn([{ contentRect: { width: w, height: h }, devicePixelContentBoxSize: [exact] }]);
  };
  p.see = seen => { for (const o of eyes) if (!o.gone) o.fn([{ isIntersecting: seen }]); };
  p.show = shown => { document.hidden = !shown; if (listeners.visibilitychange) listeners.visibilitychange(); };
  const on = {};
  for (const name of ['ready', 'picture', 'follow', 'page', 'offline', 'sorry', 'hello']) on[name] = about => p.log.push(about === undefined ? name : [name, about]);
  p.open = (options, w = 350, h = 200) => {
    p.view = window.StageView.create(canvas, Object.assign({ on }, options));
    p.size(w, h);
    p.see(true);
    return p.view;
  };
  /** Connected, and the first picture is there. */
  p.connect = (options, w, h) => {
    p.open(options, w, h);
    p.ws.tell({ hello: { build: 'x' } });
    return p.view;
  };
  Object.defineProperty(p, 'ws', { get: () => p.sockets[p.sockets.length - 1] });
  p.canvas = canvas;
  p.said = () => p.ws.said.splice(0);
  p.took = () => JSON.parse(JSON.stringify(p.log.splice(0)));
  p.paper = () => JSON.parse(JSON.stringify(p.drawn.splice(0)));
  return p;
}

/** A picture as the engine sends it; every tile is of one colour. */
function picture([width, height], tiles, flags = 0) {
  const bytes = new Uint8Array(8 + tiles.reduce((sum, t) => sum + 8 + t[2] * t[3] * 4, 0));
  const head = new DataView(bytes.buffer);
  head.setUint8(0, 1);
  head.setUint8(1, flags);
  [tiles.length, width, height].forEach((v, i) => head.setUint16(2 + i * 2, v, true));
  let at = 8;
  for (const [x, y, w, h, colour] of tiles) {
    [x, y, w, h].forEach((v, i) => head.setUint16(at + i * 2, v, true));
    for (let i = 0; i < w * h; i++) bytes.set(colour, at + 8 + i * 4);
    at += 8 + w * h * 4;
  }
  return bytes.buffer;
}
const whole = (w, h) => picture([w, h], [[0, 0, w, h, [1, 2, 3, 255]]], 1);
const names = list => list.map(m => m.do);

const checks = {
  'it says what it wants, and then that it is ready'() {
    const p = page({ dpr: 1.25 });
    p.open({ view: 'style:cards', zoom: 120, parts: 'chat', behind: { picture: 'day' }, samples: 'events', live: false, draft: { v: 1 }, options: { p: 'kick' }, scale: 0.8 }, 350.4, 200);
    assert.equal(p.ws.url, 'ws://127.0.0.1:4242/stage');
    assert.deepEqual(p.said(), []);
    p.ws.tell({ hello: { build: 'b1' } });
    const said = p.said();
    assert.deepEqual(names(said), ['open', 'draft', 'options', 'samples', 'next']);
    assert.deepEqual(said[0], { do: 'open', view: 'style:cards', live: false, samples: true, zoom: 120, parts: 'chat', behind: { picture: 'day' }, size: [438, 250], scale: 1 });
    assert.deepEqual([said[1].design, said[2].options, said[3].set], [{ v: 1 }, { p: 'kick' }, 'events']);
    assert.deepEqual(p.took(), ['ready', ['hello', { build: 'b1' }]]);
  },

  'a picture is drawn at once, and the next one asked for with the screen'() {
    const p = page();
    p.connect({}, 40, 20);
    p.said();
    p.wait(3);
    p.ws.onmessage({ data: whole(40, 20) });
    // The size and the picture change in the same moment.
    assert.deepEqual(p.paper(), ['width 40', 'height 20', [0, 0, 40, 20, [1, 2, 3, 255]]]);
    assert.deepEqual(p.said(), []);
    p.wait(17);
    assert.deepEqual(p.said(), [{ do: 'next' }]);
    // Nothing new in the chat: nothing is said and nothing is drawn.
    p.wait(5000);
    assert.deepEqual([p.said(), p.paper()], [[], []]);
    p.ws.onmessage({ data: picture([40, 20], [[32, 0, 8, 20, [9, 9, 9, 255]], [0, 0, 32, 1, [7, 7, 7, 255]]]) });
    assert.deepEqual(p.paper(), [[32, 0, 8, 20, [9, 9, 9, 255]], [0, 0, 32, 1, [7, 7, 7, 255]]]);
    assert.deepEqual(p.took().slice(2).map(e => e[1]), [{ size: [40, 20], tiles: 1, bytes: 3216, whole: true }, { size: [40, 20], tiles: 2, bytes: 792, whole: false }]);
  },

  'fast screens do not make the chat faster'() {
    for (const [hertz, most] of [[60, 61], [75, 76], [120, 61], [144, 73], [240, 81]]) {
      const p = page({ hertz });
      p.connect({}, 40, 20);
      p.said();
      let pictures = 0;
      p.ws.send = () => { pictures++; p.later(1, () => p.ws.onmessage({ data: whole(40, 20) })); };
      p.ws.onmessage({ data: whole(40, 20) });
      p.wait(1000);
      assert.ok(pictures <= most && pictures > most - 5, hertz + ' Hz: ' + pictures);
    }
  },

  'nobody looks: nothing is asked for, and after a while it leaves'() {
    const p = page();
    p.connect({}, 40, 20);
    p.said();
    p.show(false);
    p.ws.onmessage({ data: whole(40, 20) });
    p.wait(1000);
    assert.deepEqual(p.said(), []);
    p.show(true);
    p.wait(20);
    assert.deepEqual(names(p.said()), ['next']);
    // Scrolled away.
    p.took();
    p.see(false);
    p.wait(29000);
    assert.ok(!p.ws.closed);
    p.wait(2000);
    assert.ok(p.ws.closed);
    p.wait(100000);
    assert.equal(p.sockets.length, 1);
    p.see(true);
    assert.equal(p.sockets.length, 2);
    p.ws.tell({ hello: {} });
    // The page is not told that anything was missing.
    assert.deepEqual(p.took(), ['ready', ['hello', {}]]);
  },

  'it does not connect before there is anything to see'() {
    const p = page();
    p.open({}, 0, 0);
    p.wait(60000);
    assert.equal(p.sockets.length, 0);
    p.size(100, 100);
    assert.equal(p.sockets.length, 1);
  },

  'after a loss it comes back and says everything again'() {
    const p = page();
    p.connect({ view: 'a', samples: true });
    p.view.zoom(150);
    p.view.draft({ v: 2 });
    p.view.samples('long');
    p.view.mark(true);
    p.view.follow('m1', 'name');
    p.view.behind({ checker: true });
    assert.deepEqual(names(p.said()), ['open', 'next', 'zoom', 'draft', 'samples', 'mark', 'follow', 'behind']);
    p.took();
    p.ws.lose();
    const at = [];
    for (let i = 0; i < 8; i++) {
      const [before, began] = [p.sockets.length, p.now];
      while (p.sockets.length === before) p.wait(50);
      at.push(p.now - began);
      p.ws.lose();
    }
    assert.deepEqual(at, [250, 500, 1000, 2000, 4000, 8000, 10000, 10000]);
    assert.deepEqual(p.took(), ['offline']);
    p.wait(10000);
    p.ws.tell({ hello: {} });
    const said = p.said();
    assert.deepEqual(names(said), ['open', 'draft', 'samples', 'mark', 'follow', 'next']);
    assert.deepEqual([said[0].zoom, said[0].behind, said[1].design, said[2].set, said[4].owner], [150, { checker: true }, { v: 2 }, 'long', 'm1']);
    assert.deepEqual(p.took()[0], 'ready');
    p.ws.lose();
    p.wait(260);
    assert.equal(p.sockets.length, 11, 'the first try comes quickly again');
  },

  'where there is no room it comes back later and says why'() {
    const p = page();
    p.connect({});
    p.took();
    p.ws.tell({ sorry: 'too many' });
    p.ws.lose(1013);
    assert.deepEqual(p.took(), [['sorry', 'too many']]);
    p.wait(19900);
    assert.equal(p.sockets.length, 1);
    p.wait(200);
    assert.equal(p.sockets.length, 2);
    p.ws.lose();
    assert.deepEqual(p.took(), ['offline']);
  },

  'a connection that says nothing counts as none'() {
    const p = page();
    p.open({});
    p.wait(10300);
    assert.ok(p.sockets[0].closed);
    assert.equal(p.sockets.length, 2);
  },

  async 'places are told in px of the page'() {
    const p = page({ dpr: 2 });
    p.connect({}, 100, 50);
    p.ws.onmessage({ data: whole(200, 100) });
    p.said();
    const hit = p.view.hit(10, 20);
    assert.deepEqual(p.said(), [{ do: 'mark', on: true }, { n: 1, do: 'hit', at: [20, 40] }]);
    const found = p.view.find(null, 'name');
    assert.deepEqual(p.said(), [{ n: 2, do: 'find', part: 'name' }]);
    p.ws.tell({ n: 2, hit: null });
    p.ws.tell({ n: 1, hit: { owner: 'm1', part: 'text', around: [20, 30, 40, 50], special: ['x'] } });
    assert.deepEqual(JSON.parse(JSON.stringify(await hit)), { owner: 'm1', part: 'text', around: [10, 15, 20, 25], special: ['x'] });
    assert.equal(await found, null);
    // Nobody answers any more.
    const lost = p.view.hit(1, 1);
    p.ws.lose();
    assert.equal(await lost, null);
    assert.equal(await p.view.hit(1, 1), null);
  },

  'what is followed comes with its picture'() {
    const p = page({ dpr: 2 });
    p.connect({}, 100, 50);
    p.ws.onmessage({ data: whole(200, 100) });
    p.view.follow('spot', 'text');
    assert.deepEqual(p.said().slice(-2), [{ do: 'mark', on: true }, { do: 'follow', owner: 'spot', part: 'text' }]);
    p.took();
    p.ws.tell({ follow: { owner: 'spot', part: 'text', around: [0, 0, 20, 10], special: [] } });
    assert.deepEqual(p.took(), []);
    p.ws.onmessage({ data: whole(200, 100) });
    assert.deepEqual(p.took().map(e => e[0]), ['picture', 'follow']);
    p.ws.tell({ follow: null });
    p.ws.onmessage({ data: whole(200, 100) });
    assert.deepEqual(p.took()[1], ['follow', null]);
    p.view.follow(null);
    assert.deepEqual(p.said().slice(-1), [{ do: 'follow' }]);
  },

  'samples keep coming and the chat stands still, also after a loss'() {
    const p = page();
    p.connect({ stream: 'calm' }, 100, 50);
    const said = p.said();
    assert.deepEqual(said.filter(m => m.do === 'stream'), [{ do: 'stream', rate: 'calm' }]);
    assert.ok(!names(said).includes('hold'), 'it stands still only when it is told to');
    p.view.hold(true);
    p.view.stream('busy');
    assert.deepEqual(p.said(), [{ do: 'hold', on: true }, { do: 'stream', rate: 'busy' }]);
    p.ws.lose();
    p.wait(1000);
    p.ws.tell({ hello: { build: 'x' } });
    const again = p.said();
    assert.deepEqual(again.filter(m => m.do === 'stream' || m.do === 'hold'), [{ do: 'stream', rate: 'busy' }, { do: 'hold', on: true }]);
    p.view.hold(false);
    p.view.stream('off');
    assert.deepEqual(p.said(), [{ do: 'hold', on: false }, { do: 'stream', rate: 'off' }]);
    p.ws.lose();
    p.wait(1000);
    p.ws.tell({ hello: { build: 'x' } });
    assert.ok(!names(p.said()).some(name => name === 'stream' || name === 'hold'));
  },

  async 'an emote says whether it stands alone, and can be looked for so'() {
    const p = page();
    p.connect({}, 100, 50);
    p.ws.onmessage({ data: whole(100, 50) });
    p.said();
    const alone = p.view.find(null, 'emote', true);
    const inWords = p.view.find(null, 'emote', false);
    const asked = p.said().filter(m => m.do === 'find');
    assert.deepEqual(asked.map(m => m.alone), [true, false]);
    p.ws.tell({ n: asked[0].n, hit: { owner: 'm1', part: 'emote', around: [0, 0, 9, 9], special: [], alone: true } });
    p.ws.tell({ n: asked[1].n, hit: { owner: 'm2', part: 'emote', around: [0, 0, 9, 9], special: [] } });
    assert.deepEqual([(await alone).alone, !!(await inWords).alone], [true, false]);
  },

  'another size is said once, and zooming the page is another scale'() {
    const p = page();
    p.connect({}, 100, 50);
    p.said();
    p.size(120, 50);
    assert.deepEqual(p.said(), [{ do: 'size', size: [120, 50], scale: 1 }]);
    p.size(120, 50);
    p.size(0, 0);
    assert.deepEqual(p.said(), []);
    p.size(100, 50, 1.2);
    assert.deepEqual(p.said(), [{ do: 'size', size: [120, 60], scale: 1.2 }]);
    p.view.scale(2);
    assert.deepEqual(p.said(), [{ do: 'size', size: [120, 60], scale: 2.4 }]);
    // The canvas itself waits for the picture.
    assert.deepEqual(p.paper(), []);
  },

  'every pixel of the screen is one of the picture'() {
    const p = page({ dpr: 1.25 });
    p.connect({}, 101, 50);
    p.said();
    // Where the edges lie is up to the browser: 101 px are 126.25 pixels.
    p.exact = { inlineSize: 127, blockSize: 62 };
    p.size(101, 50);
    assert.deepEqual(p.said(), [{ do: 'size', size: [127, 62], scale: 1.25 }]);
    // Developer tools that play another screen: the browser counts the pixels of the real one.
    p.exact = { inlineSize: 101, blockSize: 50 };
    p.size(101, 50, 2);
    assert.deepEqual(p.said(), [{ do: 'size', size: [202, 100], scale: 2 }]);
  },

  'a style for the other page, and one that can be drawn again'() {
    const p = page();
    p.connect({});
    p.took();
    p.ws.tell({ page: true });
    p.ws.tell({ page: false });
    p.ws.tell('broken');
    p.ws.tell({ something: 'new' });
    assert.deepEqual(p.took(), ['page', 'ready']);
  },

  'another chat in the same place'() {
    const p = page();
    p.connect({ view: 'a', zoom: 90 });
    p.said();
    p.view.show({ view: 'b' });
    const said = p.said();
    assert.deepEqual([names(said), said[0].view, said[0].zoom], [['open', 'next'], 'b', 90]);
  },

  'after the end there is nothing'() {
    const p = page();
    p.connect({});
    p.took();
    p.view.close();
    assert.ok(p.ws.closed);
    p.size(500, 500);
    p.see(true);
    p.show(true);
    p.view.zoom(100);
    p.wait(100000);
    assert.equal(p.sockets.length, 1);
    assert.deepEqual(p.took(), []);
  },
};

let failed = 0;
for (const [name, run] of Object.entries(checks)) {
  try { await run(); } catch (e) { failed++; console.error('FAILED ' + name + '\n' + e.stack.split('\n').slice(0, 12).join('\n')); }
}
console.log(failed ? failed + ' check(s) failed' : 'stage ok: ' + Object.keys(checks).length + ' checks');
process.exit(failed ? 1 : 0);
