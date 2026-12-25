#!/usr/bin/env node
// Checks js/api.js without a browser: how the event stream connects, reconnects and falls back,
// and what a page is told when an answer is late. Time is simulated. Exits 1 on any difference.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

const SOURCE = fs.readFileSync(new URL('../js/api.js', import.meta.url), 'utf8');

/** api.js in a page of its own, with a clock the test turns by hand. */
function page() {
  const p = { now: 0, sockets: [], streams: [], log: [] };
  const timers = new Map();
  let id = 0;
  p.wait = ms => {
    const end = p.now + ms;
    for (;;) {
      const next = [...timers].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
      if (!next) break;
      timers.delete(next[0]);
      p.now = next[1].at;
      next[1].fn();
    }
    p.now = end;
  };
  class WebSocket {
    constructor(url) { this.url = url; p.sockets.push(this); }
    close() { this.closed = true; if (this.onclose) this.onclose(); }
  }
  class EventSource {
    constructor(url) { this.url = url; this.on = {}; p.streams.push(this); }
    addEventListener(name, fn) { this.on[name] = fn; }
    close() { this.closed = true; }
  }
  const listeners = {};
  const document = {
    baseURI: 'http://127.0.0.1:4242/dock?x=1', visibilityState: 'visible',
    addEventListener(name, fn) { listeners[name] = fn; }, removeEventListener(name) { delete listeners[name]; },
  };
  p.show = visible => { document.visibilityState = visible ? 'visible' : 'hidden'; listeners.visibilitychange(); };
  const window = {};
  vm.runInNewContext(SOURCE, {
    window, document, console, URL, URLSearchParams, WebSocket, EventSource, AbortController,
    fetch: (path, init) => p.fetch(path, init),
    setTimeout: (fn, ms) => { timers.set(++id, { fn, at: p.now + ms }); return id; },
    clearTimeout: n => timers.delete(n),
  });
  p.api = window.Api;
  p.handlers = {
    init: d => p.log.push(['init', d]), msg: d => p.log.push(['msg', d]),
    $open: () => p.log.push('open'), $close: () => p.log.push('close'),
  };
  p.took = () => JSON.parse(JSON.stringify(p.log.splice(0)));
  return p;
}
const last = list => list[list.length - 1];

const checks = {
  'events arrive over a WebSocket'() {
    const p = page();
    const stream = p.api.events({ kind: 'dock', pid: 'a b', view: '', history: 0 }, p.handlers);
    const ws = last(p.sockets);
    assert.equal(ws.url, 'ws://127.0.0.1:4242/events?kind=dock&pid=a+b&history=0');
    ws.onopen();
    ws.onmessage({ data: '{"e":"init","d":{"n":1}}' });
    ws.onmessage({ data: 'broken' });
    ws.onmessage({ data: '{"e":"other","d":1}' });
    ws.onmessage({ data: '{"e":"$close","d":1}' });
    assert.deepEqual(p.took(), ['open', ['init', { n: 1 }]]);
    stream.close();
    p.wait(60000);
    assert.equal(p.sockets.length, 1);
    assert.deepEqual(p.took(), []);
  },

  'a lost connection comes back quickly'() {
    const p = page();
    p.api.events({}, p.handlers);
    last(p.sockets).onopen();
    last(p.sockets).onclose();
    assert.deepEqual(p.took(), ['open', 'close']);
    p.wait(300);
    assert.equal(p.sockets.length, 2);
    last(p.sockets).onopen();
    assert.deepEqual(p.took(), ['open']);
  },

  'two failed WebSockets lead to the event stream, its loss back to the WebSocket'() {
    const p = page();
    p.api.events({ kind: 'dock' }, p.handlers);
    last(p.sockets).onclose();
    p.wait(300);
    last(p.sockets).onclose();
    p.wait(1000);
    assert.deepEqual([p.sockets.length, p.streams.length], [2, 1]);
    const es = last(p.streams);
    assert.equal(es.url, '/events?kind=dock');
    es.onopen();
    es.on.init({ data: '{"n":2}' });
    assert.deepEqual(p.took(), ['close', 'open', ['init', { n: 2 }]]);
    es.onerror();
    assert.ok(es.closed);
    p.wait(300);
    assert.deepEqual([p.sockets.length, p.streams.length], [3, 1]);
  },

  'while the engine is away the pauses grow to ten seconds, and "closed" is said once'() {
    const p = page();
    p.api.events({}, p.handlers);
    const at = [];
    for (let i = 0; i < 12; i++) {
      const before = p.sockets.length + p.streams.length;
      const started = p.now;
      // Every third attempt is the event stream.
      if (i % 3 === 2) last(p.streams).onerror(); else last(p.sockets).onclose();
      while (p.sockets.length + p.streams.length === before) p.wait(50);
      at.push(p.now - started);
    }
    assert.deepEqual(at.slice(0, 7), [250, 500, 1000, 2000, 4000, 8000, 10000]);
    assert.equal(at[11], 10000);
    assert.deepEqual(p.took(), ['close']);
  },

  'a WebSocket that never opens counts as a failure'() {
    const p = page();
    p.api.events({}, p.handlers);
    p.wait(10300);
    assert.ok(p.sockets[0].closed);
    assert.equal(p.sockets.length, 2);
  },

  'a hidden page lets go of its connection if it asked to'() {
    const p = page();
    p.api.events({ releaseWhenHidden: true }, p.handlers);
    last(p.sockets).onopen();
    p.show(false);
    assert.ok(last(p.sockets).closed);
    p.wait(60000);
    assert.equal(p.sockets.length, 1);
    p.show(true);
    assert.equal(p.sockets.length, 2);
    assert.deepEqual(p.took(), ['open']);
  },

  async 'a late answer is not called a lost connection'() {
    const p = page();
    p.fetch = (path, init) => new Promise((ok, no) => init.signal.addEventListener('abort', () => no(new Error('aborted'))));
    const post = p.api.post('/api/chat/send', {});
    p.wait(15000);
    const r = await post;
    assert.deepEqual([r.ok, r.late, r.offline], [false, true, undefined]);
    assert.match(r.error, /Check whether it worked/);
    p.fetch = () => Promise.reject(new Error('refused'));
    const gone = await p.api.post('/api/chat/send', {});
    assert.deepEqual([gone.ok, gone.late, gone.offline], [false, undefined, true]);
  },
};

let failed = 0;
for (const [name, run] of Object.entries(checks)) {
  try { await run(); } catch (e) { failed++; console.error('FAILED ' + name + '\n' + e.message); }
}
console.log(failed ? failed + ' check(s) failed' : 'api ok: ' + Object.keys(checks).length + ' checks');
process.exit(failed ? 1 : 0);
