#!/usr/bin/env node
// Screenshot a page with headless Microsoft Edge over the DevTools protocol (Node 24, no deps).
//
//   node shot.mjs --url <url> --out <file.png> [--width 420[,1100…]] [--height 900]
//                 [--theme dark|light] [--wait <ms | css selector>] [--eval "<js>"] [--scale 2]
//                 [--profile <dir>] [--full] [--keep-profile] [--edge <path>]
//
// Several widths ("--width 320,420,1100") give one file each: out-320.png, out-420.png, …
// Edge runs with a private profile directory (default: ".edge-profile" next to --out). Edge is
// closed after the capture, every msedge process whose command line names that profile is
// killed, and the profile is deleted (unless --keep-profile). This happens on errors too.
// Console errors and exceptions of the page are printed, so a broken page is noticed.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const EDGE_DEFAULT = 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';

function parseArgs(argv) {
  const o = { width: '420', height: '900', theme: '', wait: '', eval: '', scale: '1', full: false, keepProfile: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => { const v = argv[++i]; if (v === undefined) throw new Error('missing value for ' + a); return v; };
    if (a === '--url') o.url = next();
    else if (a === '--out') o.out = next();
    else if (a === '--width') o.width = next();
    else if (a === '--height') o.height = next();
    else if (a === '--theme') o.theme = next();
    else if (a === '--wait') o.wait = next();
    else if (a === '--eval') o.eval = next();
    else if (a === '--scale') o.scale = next();
    else if (a === '--profile') o.profile = next();
    else if (a === '--edge') o.edge = next();
    else if (a === '--full') o.full = true;
    else if (a === '--keep-profile') o.keepProfile = true;
    else if (a === '--help' || a === '-h') o.help = true;
    else throw new Error('unknown argument ' + a);
  }
  return o;
}

const sleep = ms => new Promise(r => setTimeout(r, ms));

// Kills every msedge.exe whose command line contains the profile path; repeats because Edge
// helpers relaunch themselves for a moment after their parent dies.
function killByProfile(profile) {
  const needle = profile.replace(/'/g, "''");
  // One PowerShell run: kill, wait, look again, until two quiet rounds in a row.
  const ps = "$n='" + needle + "'; $total=0; $quiet=0; for ($i=0; $i -lt 12 -and $quiet -lt 2; $i++) { " +
    "$p = @(Get-CimInstance Win32_Process -Filter \"Name='msedge.exe'\" | " +
    "Where-Object { $_.CommandLine -and $_.CommandLine.IndexOf($n, [StringComparison]::OrdinalIgnoreCase) -ge 0 }); " +
    "if ($p.Count -eq 0) { $quiet++ } else { $quiet=0; foreach ($x in $p) { try { Stop-Process -Id $x.ProcessId -Force -ErrorAction Stop; $total++ } catch {} } }; " +
    "Start-Sleep -Milliseconds 250 }; $total";
  try {
    return parseInt(execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', ps],
      { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], timeout: 30000 }).trim(), 10) || 0;
  } catch { return 0; }
}

function removeDir(dir) {
  for (let i = 0; i < 10; i++) {
    try { fs.rmSync(dir, { recursive: true, force: true }); return true; } catch { /* locked: retry */ }
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 400);
  }
  return false;
}

class Cdp {
  constructor(url) {
    this.ws = new WebSocket(url);
    this.id = 0;
    this.pending = new Map();
    this.listeners = new Map();
    this.ready = new Promise((res, rej) => {
      this.ws.addEventListener('open', res, { once: true });
      this.ws.addEventListener('error', () => rej(new Error('DevTools connection failed')), { once: true });
    });
    this.ws.addEventListener('message', ev => {
      const m = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString('utf8'));
      if (m.id && this.pending.has(m.id)) {
        const { res, rej } = this.pending.get(m.id);
        this.pending.delete(m.id);
        if (m.error) rej(new Error(m.error.message)); else res(m.result);
      } else if (m.method) {
        for (const fn of this.listeners.get(m.method) || []) fn(m.params);
      }
    });
  }
  send(method, params = {}) {
    const id = ++this.id;
    return new Promise((res, rej) => {
      this.pending.set(id, { res, rej });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  on(method, fn) {
    if (!this.listeners.has(method)) this.listeners.set(method, []);
    this.listeners.get(method).push(fn);
  }
  once(method, timeoutMs) {
    let done = false;
    const p = new Promise((res, rej) => {
      const t = setTimeout(() => { if (!done) rej(new Error('timeout waiting for ' + method)); }, timeoutMs);
      this.on(method, v => { if (!done) { done = true; clearTimeout(t); res(v); } });
    });
    p.catch(() => {}); // awaited later; never an unhandled rejection
    return p;
  }
  close() { try { this.ws.close(); } catch { /* ignore */ } }
}

async function main() {
  const o = parseArgs(process.argv.slice(2));
  if (o.help || !o.url || !o.out) {
    console.log('usage: node shot.mjs --url <url> --out <png> [--width 420[,1100]] [--height 900] [--theme dark|light] [--wait <ms|selector>] [--eval "<js>"] [--profile <dir>] [--full] [--keep-profile]');
    process.exit(o.help ? 0 : 2);
  }
  const out = path.resolve(o.out);
  const profile = path.resolve(o.profile || path.join(path.dirname(out), '.edge-profile'));
  if (/^[cC]:/.test(profile)) throw new Error('refusing to put the Edge profile on drive C: (' + profile + '); pass --profile');
  const widths = String(o.width).split(',').map(s => parseInt(s, 10)).filter(n => n > 0);
  const height = parseInt(o.height, 10) || 900;
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.mkdirSync(profile, { recursive: true });
  try { fs.unlinkSync(path.join(profile, 'DevToolsActivePort')); } catch { /* none */ }

  const edge = o.edge || process.env.EDGE || EDGE_DEFAULT;
  const args = [
    // --inprivate: a fresh profile otherwise tries to sign in to the Windows account and the
    // sync dialog cancels every navigation.
    '--headless=new', '--inprivate', '--disable-gpu', '--no-first-run', '--no-default-browser-check',
    '--user-data-dir=' + profile, '--remote-debugging-port=0', '--remote-allow-origins=*',
    '--window-size=' + widths[0] + ',' + height, '--disable-extensions', '--disable-sync',
    '--disable-background-networking', '--disable-component-update', '--disable-default-apps',
    '--no-pings', '--mute-audio',
    'about:blank',
  ];
  const proc = spawn(edge, args, { stdio: 'ignore', windowsHide: true });
  let cdp = null;
  const problems = [];
  let cleaned = false;
  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    if (cdp) cdp.close();
    try { proc.kill(); } catch { /* gone */ }
    killByProfile(profile);
    if (!o.keepProfile) removeDir(profile);
  };
  const onSignal = () => { cleanup(); process.exit(130); };
  process.on('SIGINT', onSignal);
  process.on('SIGTERM', onSignal);

  try {
    // Edge writes the port it chose into <profile>/DevToolsActivePort.
    let port = 0;
    for (let i = 0; i < 200 && !port; i++) {
      try { port = parseInt(fs.readFileSync(path.join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0], 10) || 0; } catch { /* not yet */ }
      if (!port) await sleep(100);
    }
    if (!port) throw new Error('Edge did not start (no DevToolsActivePort)');
    let target = null;
    for (let i = 0; i < 50 && !target; i++) {
      try {
        const list = await (await fetch('http://127.0.0.1:' + port + '/json/list')).json();
        target = list.find(t => t.type === 'page');
      } catch { /* not yet */ }
      if (!target) await sleep(100);
    }
    if (!target) throw new Error('no page target');
    cdp = new Cdp(target.webSocketDebuggerUrl);
    await cdp.ready;

    cdp.on('Runtime.exceptionThrown', p => problems.push('exception: ' + ((p.exceptionDetails.exception && p.exceptionDetails.exception.description) || p.exceptionDetails.text)));
    cdp.on('Runtime.consoleAPICalled', p => {
      if (p.type === 'error' || p.type === 'warning' || p.type === 'assert') {
        problems.push('console.' + p.type + ': ' + p.args.map(a => a.value !== undefined ? String(a.value) : (a.description || a.type)).join(' '));
      }
    });
    cdp.on('Log.entryAdded', p => { if (p.entry.level === 'error') problems.push('log: ' + p.entry.text + (p.entry.url ? ' (' + p.entry.url + ')' : '')); });
    // A tab behind another one counts as hidden, and a hidden dock draws nothing.
    await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    await cdp.send('Log.enable');
    if (o.theme) {
      await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: o.theme }] });
      await cdp.send('Page.addScriptToEvaluateOnNewDocument', {
        source: '(function f(){var d=document.documentElement;if(d)d.setAttribute("data-theme",' + JSON.stringify(o.theme) +
          ');else document.addEventListener("readystatechange",f,{once:true});})()',
      });
    }

    const files = [];
    for (const w of widths) {
      await cdp.send('Emulation.setDeviceMetricsOverride', { width: w, height, deviceScaleFactor: Math.min(3, Math.max(1, Number(o.scale) || 1)), mobile: false });
      const loaded = cdp.once('Page.loadEventFired', 20000);
      await cdp.send('Page.navigate', { url: o.url });
      await loaded;
      const wait = o.wait || '600';
      if (/^\d+$/.test(wait)) await sleep(parseInt(wait, 10));
      else {
        const sel = JSON.stringify(wait);
        let found = false;
        for (let i = 0; i < 100 && !found; i++) {
          const r = await cdp.send('Runtime.evaluate', { expression: '!!document.querySelector(' + sel + ')', returnByValue: true });
          found = r.result.value === true;
          if (!found) await sleep(100);
        }
        if (!found) problems.push('wait: selector not found: ' + wait);
        await sleep(250);
      }
      if (o.theme) {
        await cdp.send('Runtime.evaluate', { expression: 'document.documentElement.setAttribute("data-theme",' + JSON.stringify(o.theme) + ')' });
        await sleep(300); // let colour transitions finish
      }
      if (o.eval) {
        const r = await cdp.send('Runtime.evaluate', { expression: o.eval, awaitPromise: true, returnByValue: true, userGesture: true });
        if (r.exceptionDetails) problems.push('eval: ' + ((r.exceptionDetails.exception && r.exceptionDetails.exception.description) || r.exceptionDetails.text));
        else if (r.result && r.result.value !== undefined) console.log('eval result: ' + JSON.stringify(r.result.value));
        await sleep(350);
      }
      const shot = { format: 'png' };
      if (o.full) {
        const m = await cdp.send('Page.getLayoutMetrics');
        const size = m.cssContentSize || m.contentSize;
        shot.captureBeyondViewport = true;
        shot.clip = { x: 0, y: 0, width: w, height: Math.min(Math.ceil(size.height), 16000), scale: 1 };
      }
      const { data } = await cdp.send('Page.captureScreenshot', shot);
      const file = widths.length > 1 ? out.replace(/(\.png)?$/i, '-' + w + '.png') : out;
      fs.writeFileSync(file, Buffer.from(data, 'base64'));
      files.push(file);
    }
    try { await Promise.race([cdp.send('Browser.close'), sleep(1500)]); } catch { /* closing */ }
    for (const f of files) console.log('saved ' + f);
  } finally {
    cleanup();
    process.off('SIGINT', onSignal);
    process.off('SIGTERM', onSignal);
  }
  const unique = [...new Set(problems)];
  for (const p of unique) console.log('page: ' + p);
}

main().catch(e => { console.error('shot: ' + (e && e.message || e)); process.exit(1); });
