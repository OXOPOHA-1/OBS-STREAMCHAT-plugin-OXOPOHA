#!/usr/bin/env node
// Films a chat as a running engine draws it, into a file without losses, for the moving pictures of the README.
//
//   node web/dev/record.mjs --engine 4986 --style orbit/white --size 840,500 --out orbit.mkv
//     [--scale 1] [--zoom 100] [--behind #5a6172|/img/…|day|night|forest|arena] [--samples chat|events|long|none]
//     [--stream calm|busy|flood] [--say "1.5:donation,4:spotlight"] [--wait 3] [--secs 8] [--fps 20]
//
// The engine runs in real time, so nothing else should keep the computer busy. Needs ffmpeg.
import { spawn } from 'node:child_process';
import { once } from 'node:events';

const option = (name, usual) => {
  const at = process.argv.indexOf('--' + name);
  return at < 0 ? usual : process.argv[at + 1];
};
const out = option('out');
const style = option('style');
if (!out || !style) {
  console.error('--style and --out are needed, see the head of this file');
  process.exit(1);
}
const engine = Number(option('engine', 4986));
const size = option('size', '450,700').split(',').map(Number);
const [wait, secs, fps] = [['wait', 3], ['secs', 8], ['fps', 20]].map(([name, usual]) => Number(option(name, usual)));
const behind = option('behind', '#5a6172');
const said = option('say', '').split(',').filter(Boolean).map(one => one.split(':'));

let [width, height] = [0, 0];
let picture = null;

// The tiles of a picture, see crates/server/src/stage_socket.rs.
function take(data) {
  const at = new DataView(data);
  const count = at.getUint16(2, true);
  const [w, h] = [at.getUint16(4, true), at.getUint16(6, true)];
  if (w !== width || h !== height) {
    [width, height] = [w, h];
    picture = Buffer.alloc(w * h * 4);
  }
  const bytes = Buffer.from(data);
  let from = 8;
  for (let i = 0; i < count; i++) {
    const [left, top, wide, high] = [0, 2, 4, 6].map(n => at.getUint16(from + n, true));
    from += 8;
    for (let y = 0; y < high; y++, from += wide * 4) bytes.copy(picture, ((top + y) * width + left) * 4, from, from + wide * 4);
  }
}

const socket = new WebSocket(`ws://127.0.0.1:${engine}/stage`);
socket.binaryType = 'arraybuffer';
const tell = message => socket.send(JSON.stringify(message));
socket.onerror = () => { console.error('The engine does not answer'); process.exit(1); };
socket.onclose = () => { console.error('The engine has ended the connection'); process.exit(1); };
socket.onmessage = event => {
  if (typeof event.data === 'string') {
    const told = JSON.parse(event.data);
    if (told.sorry) { console.error(told.sorry); process.exit(1); }
    return;
  }
  take(event.data);
  tell({ do: 'next' });
};
await once(socket, 'open');
tell({ do: 'open', view: 'style:' + style, size, scale: Number(option('scale', 1)), zoom: Number(option('zoom', 100)),
  behind: behind[0] === '#' ? { color: behind } : { picture: behind }, samples: true, live: false });
if (option('samples')) tell({ do: 'samples', set: option('samples') });
if (option('stream')) tell({ do: 'stream', rate: option('stream') });
tell({ do: 'next' });

const pause = ms => new Promise(done => setTimeout(done, ms));
await pause(wait * 1000);
if (!picture) { console.error('No picture came'); process.exit(1); }

const film = spawn('ffmpeg', ['-y', '-loglevel', 'error', '-f', 'rawvideo', '-pix_fmt', 'rgba', '-s', `${width}x${height}`, '-r', String(fps),
  '-i', '-', '-c:v', 'ffv1', '-pix_fmt', 'gbrp', out], { stdio: ['pipe', 'inherit', 'inherit'] });
const start = performance.now();
for (let i = 0; i < secs * fps; i++) {
  await pause(Math.max(0, start + i * 1000 / fps - performance.now()));
  while (said.length && Number(said[0][0]) <= i / fps) tell({ do: 'say', what: said.shift()[1] });
  if (!film.stdin.write(Buffer.from(picture))) await once(film.stdin, 'drain');
}
film.stdin.end();
await once(film, 'close');
console.log(`${out}: ${width}x${height}, ${secs} s, late by ${Math.round(performance.now() - start - secs * 1000)} ms`);
process.exit(film.exitCode);
