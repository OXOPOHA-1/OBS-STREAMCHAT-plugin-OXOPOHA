#!/usr/bin/env node
// Draws the people and the emotes as large PNG files. pack.py makes the pictures of the plugin from these.
//
//   msedge --headless=new --remote-debugging-port=9555 --user-data-dir=<an empty folder> about:blank
//   node render.mjs --port 9555 --out <folder> [name …]
//   python pack.py <folder> <folder of the finished pictures>
//
// Node 24, no packages. Any browser made from Chromium will do. The lines above are for the first time;
// with names only these pictures are drawn, all others stay as they are.

import fs from 'node:fs';
import path from 'node:path';
import { emotes, FRAMES } from './emotes.mjs';
import { people } from './people.mjs';

/** What is drawn of an emote: more than its field of 128 x 128, because it may stick out. */
const FIELD = { x: -24, y: -24, width: 190, height: 176 };
const FACE = { x: 0, y: 0, width: 160, height: 160 };

function parseArgs(argv) {
  const o = { port: '9555', out: '', names: [] };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--port') o.port = argv[++i];
    else if (argv[i] === '--out') o.out = argv[++i];
    else o.names.push(argv[i]);
  }
  if (!o.out) throw new Error('--out <folder> is missing');
  return o;
}

/** A tab of the browser that shows one drawing at a time. */
async function openTab(port, { width, height }, scale) {
  const base = `http://127.0.0.1:${port}/json`;
  const tab = await (await fetch(base + '/new?about:blank', { method: 'PUT' })).json();
  const socket = new WebSocket(tab.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
  const waiting = new Map();
  socket.onmessage = event => {
    const answer = JSON.parse(event.data);
    const asked = waiting.get(answer.id);
    waiting.delete(answer.id);
    if (answer.error) asked?.reject(new Error(answer.error.message));
    else asked?.resolve(answer.result);
  };
  let id = 0;
  const send = (method, params = {}) => new Promise((resolve, reject) => {
    waiting.set(++id, { resolve, reject });
    socket.send(JSON.stringify({ id, method, params }));
  });
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: scale, mobile: false });
  await send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });
  return {
    async draw(svg) {
      const page = `<style>html, body { margin: 0; background: transparent } svg { display: block }</style>${svg}`;
      const drawn = 'new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))';
      const expression = `document.body.innerHTML = ${JSON.stringify(page)}; ${drawn}`;
      await send('Runtime.evaluate', { expression, awaitPromise: true });
      return Buffer.from((await send('Page.captureScreenshot', { format: 'png' })).data, 'base64');
    },
    async close() {
      socket.close();
      await fetch(`${base}/close/${tab.id}`);
    },
  };
}

const svg = (body, { x, y, width, height }) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${x} ${y} ${width} ${height}" width="${width}" height="${height}">` +
  `${body}</svg>`;

async function main() {
  const { port, out, names } = parseArgs(process.argv.slice(2));
  const wanted = name => names.length === 0 || names.includes(name);
  const save = (name, png) => fs.writeFileSync(path.join(out, name + '.png'), png);
  fs.mkdirSync(out, { recursive: true });

  const field = await openTab(port, FIELD, 7);
  for (const name of Object.keys(emotes).filter(wanted)) {
    const frames = FRAMES[name] ?? 1;
    for (let i = 0; i < frames; i++) {
      save(`${name}-${String(i).padStart(2, '0')}`, await field.draw(svg(emotes[name](i / frames), FIELD)));
    }
  }
  await field.close();

  const face = await openTab(port, FACE, 6);
  for (const name of Object.keys(people).filter(wanted)) save(name.replace('_', '-'), await face.draw(svg(people[name](), FACE)));
  await face.close();
}

await main();
