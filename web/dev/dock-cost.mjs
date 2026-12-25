#!/usr/bin/env node
// Dev only: what the own chat (/dock) costs over time, in memory and in processor time. Starts an Edge
// of its own (so that the process belongs to this one page) and closes it at the end.
//   node web/dev/mock-server.mjs --port 8100 --ignore-stdin
//   node web/dev/dock-cost.mjs --profile <empty dir> [--url http://127.0.0.1:8100/dock?scenario=stream&debug=1]
//        [--minutes 5] [--every 30] [--eval "js run after loading"] [--hidden] [--memory] [--snapshot out.json] [--debug 9444]
// Memory is read after a forced garbage collection, except "peak", which is read before it. One line per step:
//   MB of the page's process (private bytes; peak), MB of script objects, DOM nodes, listeners, pictures in the
//   page, rows; then per second: processor time in ms (page, the graphics process), frames, style
//   recalculations and layouts.
// --memory adds the browser's own account of that process at the end.
// --snapshot writes what the heap holds at the end, largest first, and the detached DOM nodes in it.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const opt = (name, def) => { const i = process.argv.indexOf(name); return i > 0 ? process.argv[i + 1] : def; };
const URL0 = opt('--url', 'http://127.0.0.1:8100/dock?scenario=stream&debug=1');
const MINUTES = Number(opt('--minutes', '5'));
const EVERY = Number(opt('--every', '30'));
const PORT = Number(opt('--debug', '9444'));
const PROFILE = opt('--profile', '');
const EDGE = opt('--edge', 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe');
if (!PROFILE) { console.error('--profile <empty dir> is needed'); process.exit(2); }
const sleep = ms => new Promise(r => setTimeout(r, ms));
const base = 'http://127.0.0.1:' + PORT;

fs.mkdirSync(PROFILE, { recursive: true });
const edge = spawn(EDGE, ['--headless=new', '--inprivate', '--no-first-run', '--no-default-browser-check', '--disable-extensions', '--mute-audio',
  '--disable-features=msEdgeSidebarV2', '--remote-allow-origins=*', '--remote-debugging-port=' + PORT, '--user-data-dir=' + path.resolve(PROFILE),
  '--window-size=360,780', 'about:blank'], { stdio: 'ignore' });

async function connect(url) {
  const ws = new WebSocket(url);
  await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
  let id = 0;
  const wait = new Map(), on = {};
  ws.onmessage = e => {
    const m = JSON.parse(e.data);
    if (m.id && wait.has(m.id)) { const [ok, no] = wait.get(m.id); wait.delete(m.id); m.error ? no(new Error(m.error.message)) : ok(m.result); }
    else if (on[m.method]) on[m.method](m.params);
  };
  return { on, cmd: (method, params) => new Promise((ok, no) => { wait.set(++id, [ok, no]); ws.send(JSON.stringify({ id, method, params: params || {} })); }) };
}

let browser = null;
try {
  let version = null;
  for (let i = 0; i < 400 && !version; i++) { try { version = await (await fetch(base + '/json/version')).json(); } catch { await sleep(150); } }
  if (!version) throw new Error('Edge did not start');
  browser = await connect(version.webSocketDebuggerUrl);
  const tab = (await (await fetch(base + '/json')).json()).find(t => t.type === 'page');
  const page = await connect(tab.webSocketDebuggerUrl);
  const ev = async js => { const r = await page.cmd('Runtime.evaluate', { expression: js, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text); return r.result.value; };
  await page.cmd('Page.enable'); await page.cmd('Runtime.enable'); await page.cmd('Performance.enable');
  await page.cmd('Emulation.setFocusEmulationEnabled', { enabled: true }); // never "hidden" by itself
  await page.cmd('Emulation.setDeviceMetricsOverride', { width: 360, height: 780, deviceScaleFactor: 1, mobile: false });
  await page.cmd('Page.navigate', { url: URL0 });
  for (let i = 0; i < 100; i++) { if (await ev('!!(document.readyState === "complete" && document.querySelector(".chat"))')) break; await sleep(100); }
  await sleep(1500);
  if (process.argv.includes('--hidden')) await ev(`Object.defineProperty(document, 'hidden', { configurable: true, get: () => true }); Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' }); document.dispatchEvent(new Event('visibilitychange'))`);
  if (opt('--eval', '')) await ev(opt('--eval', ''));

  const processes = async () => {
    const { processInfo } = await browser.cmd('SystemInfo.getProcessInfo');
    const ids = processInfo.map(p => p.id);
    const out = execFileSync('powershell.exe', ['-NoProfile', '-Command', 'Get-Process -Id ' + ids.join(',') + ' -ErrorAction SilentlyContinue | % { "$($_.Id) $($_.PrivateMemorySize64)" }; exit 0'], { encoding: 'utf8' });
    const mb = new Map(out.trim().split(/\s*\r?\n/).map(l => l.split(' ').map(Number)));
    return processInfo.map(p => ({ id: p.id, type: p.type, cpu: p.cpuTime * 1000, mb: (mb.get(p.id) || 0) / 1048576 }));
  };
  // The page's own process is the renderer that did the most work.
  const mine = list => list.filter(p => p.type === 'renderer').sort((a, b) => b.cpu - a.cpu)[0];
  const metrics = async () => Object.fromEntries((await page.cmd('Performance.getMetrics')).metrics.map(m => [m.name, m.value]));
  // Frames the page produced: the painting process says so in the trace.
  let frames = 0, traced = null;
  page.on['Tracing.dataCollected'] = d => { for (const x of d.value) if (x.name === 'DrawFrame') frames++; };
  page.on['Tracing.tracingComplete'] = () => traced && traced();
  const count = async ms => {
    frames = 0;
    await page.cmd('Tracing.start', { traceConfig: { includedCategories: ['disabled-by-default-devtools.timeline.frame', 'devtools.timeline.frame'], excludedCategories: ['*'] }, transferMode: 'ReportEvents' });
    const p0 = await processes(), m0 = await metrics(), t0 = performance.now();
    await sleep(ms);
    const p1 = await processes(), m1 = await metrics(), s = (performance.now() - t0) / 1000;
    const done = new Promise(r => { traced = r; });
    await page.cmd('Tracing.end'); await done;
    const per = (a, b) => Math.round((b - a) / s * 10) / 10;
    const gpu = l => (l.find(p => /gpu/i.test(p.type)) || { cpu: 0 }).cpu;
    return { page: per(mine(p0).cpu, mine(p1).cpu), graphics: per(gpu(p0), gpu(p1)), frames: Math.round(frames / s * 10) / 10,
      styles: per(m0.RecalcStyleCount, m1.RecalcStyleCount), layouts: per(m0.LayoutCount, m1.LayoutCount) };
  };
  const t0 = Date.now();
  const steps = Math.max(1, Math.round(MINUTES * 60 / EVERY));
  for (let i = 0; i <= steps; i++) {
    const cost = await count(Math.min(10000, EVERY * 500));
    const peak = mine(await processes()).mb;
    await page.cmd('HeapProfiler.collectGarbage'); await sleep(300); await page.cmd('HeapProfiler.collectGarbage'); await sleep(200);
    const m = await metrics();
    const dom = await page.cmd('Memory.getDOMCounters');
    const mb = mine(await processes()).mb;
    const q = await ev('({ pics: document.images.length, rows: document.querySelectorAll(".chat-list > .msg").length, store: window.DockDebug ? DockDebug.chat.store.length : -1 })');
    console.log(((Date.now() - t0) / 1000).toFixed(0).padStart(4) + ' s', mb.toFixed(0) + ' MB (' + peak.toFixed(0) + ')', 'js ' + (m.JSHeapUsedSize / 1048576).toFixed(1), 'nodes ' + dom.nodes,
      'listeners ' + dom.jsEventListeners, 'pics ' + q.pics, 'rows ' + q.rows, 'store ' + q.store, '| per s', JSON.stringify(cost));
    const next = t0 + (i + 1) * EVERY * 1000 - Date.now();
    if (i < steps && next > 0) await sleep(next);
  }

  // Where the page's process keeps its memory, by the browser's own account (MB).
  if (process.argv.includes('--memory')) {
    const pid = mine(await processes()).id, got = {};
    browser.on['Tracing.dataCollected'] = d => {
      for (const x of d.value) {
        if (x.ph !== 'v' && x.ph !== 'V' || x.pid !== pid || !x.args.dumps || !x.args.dumps.allocators) continue;
        for (const [k, v] of Object.entries(x.args.dumps.allocators)) if (v.attrs && v.attrs.size && k.split('/').length <= 3) got[k] = parseInt(v.attrs.size.value, 16) / 1048576;
      }
    };
    const done = new Promise(r => { browser.on['Tracing.tracingComplete'] = r; });
    await browser.cmd('Tracing.start', { traceConfig: { includedCategories: ['disabled-by-default-memory-infra'], excludedCategories: ['*'], memoryDumpConfig: { triggers: [] } }, transferMode: 'ReportEvents' });
    await browser.cmd('Tracing.requestMemoryDump', { levelOfDetail: 'detailed' });
    await browser.cmd('Tracing.end'); await done;
    console.log(Object.entries(got).filter(x => x[1] >= 0.5).sort((a, b) => b[1] - a[1]).slice(0, 50).map(([k, v]) => k + ' ' + v.toFixed(1)).join('\n'));
  }
  if (opt('--snapshot', '')) {
    const parts = [];
    page.on['HeapProfiler.addHeapSnapshotChunk'] = d => parts.push(d.chunk);
    await page.cmd('HeapProfiler.takeHeapSnapshot', { reportProgress: false });
    const s = JSON.parse(parts.join(''));
    const F = s.snapshot.meta.node_fields, n = F.length, at = k => F.indexOf(k);
    const types = s.snapshot.meta.node_types[0], N = s.nodes, size = new Map(), detached = new Map();
    for (let i = 0; i < N.length; i += n) {
      const type = types[N[i + at('type')]], name = s.strings[N[i + at('name')]].slice(0, 60);
      const key = ['string', 'concatenated string', 'code', 'array', 'number', 'hidden', 'sliced string'].includes(type) ? '(' + type + ')' : type + ' ' + name;
      const a = size.get(key) || [0, 0]; a[0]++; a[1] += N[i + at('self_size')]; size.set(key, a);
      if (at('detachedness') >= 0 && N[i + at('detachedness')] === 2) detached.set(name, (detached.get(name) || 0) + 1);
    }
    const weight = v => (Array.isArray(v) ? v[1] : v);
    const top = m => Array.from(m).sort((a, b) => weight(b[1]) - weight(a[1])).slice(0, 45);
    fs.writeFileSync(opt('--snapshot', ''), JSON.stringify({ size: top(size).map(([k, v]) => k + ' x' + v[0] + ' ' + (v[1] / 1024).toFixed(0) + ' KB'), detached: top(detached) }, null, 1));
  }
} finally {
  if (browser) await Promise.race([browser.cmd('Browser.close').catch(() => {}), sleep(2000)]);
  await sleep(500);
  edge.kill();
}
process.exit(0);
