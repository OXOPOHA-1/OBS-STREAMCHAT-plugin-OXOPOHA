#!/usr/bin/env node
// For web/dev/stage.html: serves web/dev, web/js and web/css from the disk and passes everything else on to a
// running engine, WebSockets too. The engine itself serves nothing from web/dev and talks only to its own pages.
//
//   node web/dev/stage-server.mjs [--port 4984] [--engine 4985]     then http://127.0.0.1:4984/dev/stage.html
import http from 'node:http';
import net from 'node:net';
import { readFile } from 'node:fs/promises';
import { dirname, extname, join, normalize, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const option = (name, usual) => {
  const at = process.argv.indexOf('--' + name);
  return at < 0 ? usual : Number(process.argv[at + 1]);
};
const PORT = option('port', 4984);
const ENGINE = option('engine', 4985);
const WEB = join(dirname(fileURLToPath(import.meta.url)), '..');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.json': 'application/json' };

// The engine wants to be called by its own name.
function headersFor(raw) {
  const out = [];
  for (let i = 0; i < raw.length; i += 2) {
    const name = raw[i].toLowerCase();
    const value = name === 'host' ? `127.0.0.1:${ENGINE}` : name === 'origin' ? `http://127.0.0.1:${ENGINE}` : raw[i + 1];
    out.push([raw[i], value]);
  }
  return out;
}

const server = http.createServer(async (req, res) => {
  const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  if (/^\/(dev|js|css)\//.test(path)) {
    const file = normalize(join(WEB, path));
    try {
      if (!file.startsWith(WEB + sep)) throw new Error('outside');
      const bytes = await readFile(file);
      res.writeHead(200, { 'Content-Type': (TYPES[extname(file)] || 'application/octet-stream') + '; charset=utf-8', 'Cache-Control': 'no-store' });
      res.end(bytes);
    } catch {
      res.writeHead(404).end('Not found');
    }
    return;
  }
  const on = http.request({ host: '127.0.0.1', port: ENGINE, method: req.method, path: req.url, headers: headersFor(req.rawHeaders).flat() }, answer => {
    res.writeHead(answer.statusCode, answer.rawHeaders);
    answer.pipe(res);
  });
  on.on('error', () => { if (!res.headersSent) res.writeHead(502); res.end('The engine does not answer'); });
  req.pipe(on);
});

server.on('upgrade', (req, page, head) => {
  const engine = net.connect(ENGINE, '127.0.0.1', () => {
    const lines = headersFor(req.rawHeaders).map(([name, value]) => `${name}: ${value}`);
    engine.write([`${req.method} ${req.url} HTTP/1.1`, ...lines, '', ''].join('\r\n'));
    engine.write(head);
    engine.pipe(page);
    page.pipe(engine);
  });
  const end = () => { engine.destroy(); page.destroy(); };
  for (const side of [engine, page]) side.on('error', end).on('close', end);
});

server.listen(PORT, '127.0.0.1', () => console.log(`http://127.0.0.1:${PORT}/dev/stage.html (engine on ${ENGINE})`));
