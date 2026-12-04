// End-to-end checks of the plugin inside a running OBS (a sandbox copy with obs-websocket on).
//
//   node tests/obs-e2e/e2e.mjs [--ws 4466] [--engine 4790]
//
// It creates, renames, restyles, resizes, duplicates and deletes chat sources through
// obs-websocket and the plugin's own API, and checks after each step that OBS, the plugin's list
// of chats and the overlay pages agree. It cleans up what it created. Never point it at the OBS
// you stream with.

const args = Object.fromEntries(process.argv.slice(2).join(' ').split('--').filter(Boolean).map((a) => a.trim().split(/\s+/)));
const WS = Number(args.ws || 4466);
const ENGINE = Number(args.engine || 4790);
const BASE = `http://127.0.0.1:${ENGINE}`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ---- obs-websocket v5
const ws = new WebSocket(`ws://127.0.0.1:${WS}`);
let seq = 0;
const pending = new Map();
await new Promise((resolve, reject) => {
  ws.onerror = () => reject(new Error('no obs-websocket on port ' + WS));
  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    if (m.op === 0) ws.send(JSON.stringify({ op: 1, d: { rpcVersion: 1 } }));
    else if (m.op === 2) resolve();
    else if (m.op === 7) { const r = pending.get(m.d.requestId); pending.delete(m.d.requestId); r && r(m.d); }
  };
});
async function obs(type, data = {}) {
  const id = String(++seq);
  const d = await new Promise((r) => { pending.set(id, r); ws.send(JSON.stringify({ op: 6, d: { requestType: type, requestId: id, requestData: data } })); });
  if (!d.requestStatus.result) throw new Error(`${type}: ${d.requestStatus.code} ${d.requestStatus.comment || ''}`);
  return d.responseData || {};
}

// ---- engine API
async function api(path, body) {
  const r = await fetch(BASE + path, body === undefined ? {} : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  return r.json();
}
async function chats() {
  const r = await api('/api/chat-sources');
  return Array.isArray(r) ? r : r.sources || r.list || [];
}
// The look an overlay of this source gets when it connects.
async function overlayLook(view) {
  const ctrl = new AbortController();
  const r = await fetch(`${BASE}/events?kind=overlay&pid=e2e${Math.round(Math.random() * 1e6)}&history=0&view=${encodeURIComponent(view)}`, { signal: ctrl.signal });
  const reader = r.body.getReader();
  let text = '';
  while (!text.includes('\n\n', text.indexOf('event: init'))) {
    const { value, done } = await reader.read();
    if (done) break;
    text += new TextDecoder().decode(value);
  }
  ctrl.abort();
  const data = text.split('event: init\ndata: ')[1].split('\n\n')[0];
  return JSON.parse(data).settings;
}

// ---- reporting
let failures = 0;
function check(name, ok, detail = '') {
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${ok ? '' : '  ' + detail}`);
  if (!ok) failures++;
}
async function waitFor(fn, ms = 4000) {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) { last = await fn(); if (last) return last; await sleep(200); }
  return last;
}

const created = { inputs: [], scenes: [] };
const scene = (await obs('GetCurrentProgramScene')).currentProgramSceneName;
const stylesAtStart = await api('/api/styles');
const STYLES = stylesAtStart.styles.map((s) => s.id);
// What the streamer had: the plugin's style and each existing chat's own style, put back at the end.
const chatsAtStart = await chats();

try {
  // 1. Existing chats are listed and their overlays get a look.
  const before = await chats();
  check('existing chats are listed', Array.isArray(before), JSON.stringify(before).slice(0, 200));
  for (const c of before) {
    const look = await overlayLook(c.id);
    check(`existing chat "${c.name}" has a look`, !!look && !!look.theme, JSON.stringify(look).slice(0, 120));
  }

  // 2. Added with the plugin's button (a preset size).
  let r = await api('/api/host/add-source', { width: 450, height: 700 });
  check('add with the button', r.ok !== false, JSON.stringify(r));
  const afterAdd = await waitFor(async () => { const l = await chats(); return l.length === before.length + 1 ? l : null; });
  const added = afterAdd && afterAdd.find((c) => !before.some((b) => b.id === c.id));
  check('the new chat appears in the list', !!added, JSON.stringify(afterAdd).slice(0, 300));
  if (added) {
    created.inputs.push(added.name);
    const canvas = await obs('GetVideoSettings');
    const k = canvas.baseHeight / 1080;
    check('it has the chosen size (scaled to the canvas)', Math.abs(added.width - Math.round(450 * k)) <= 1 && Math.abs(added.height - Math.round(700 * k)) <= 1, `${added.width}x${added.height} canvas ${canvas.baseWidth}x${canvas.baseHeight}`);
    check('it follows the plugin style', added.style === '', JSON.stringify(added));
  }

  // 3. Added by hand ("+" in Sources) on a second scene.
  const scene2 = 'E2E scene ' + Date.now();
  await obs('CreateScene', { sceneName: scene2 });
  created.scenes.push(scene2);
  const manual = 'E2E manual chat';
  await obs('CreateInput', { sceneName: scene2, inputName: manual, inputKind: 'stream_chat', inputSettings: {} });
  created.inputs.push(manual);
  const m = await waitFor(async () => (await chats()).find((c) => c.name === manual));
  check('a chat added by hand is listed with its scene', !!m && m.scenes.includes(scene2), JSON.stringify(m));
  check('a chat added by hand follows the plugin style', !!m && m.style === '', JSON.stringify(m));

  // 4. Renaming keeps the same id.
  if (m) {
    const renamed = manual + ' renamed';
    await obs('SetInputName', { inputName: manual, newInputName: renamed });
    created.inputs[created.inputs.indexOf(manual)] = renamed;
    const after = await waitFor(async () => (await chats()).find((c) => c.id === m.id && c.name === renamed));
    check('renaming shows the new name under the same id', !!after, JSON.stringify(await chats()).slice(0, 300));
  }

  // 5. Each chat can get its own style; the overlay follows.
  if (added && m) {
    const [s1, s2] = [STYLES.find((s) => s === 'bubbles') || STYLES[1], STYLES.find((s) => s === 'terminal') || STYLES[2]];
    await api('/api/chat-sources', { id: added.id, style: s1 });
    await api('/api/chat-sources', { id: m.id, style: s2 });
    const l1 = await waitFor(async () => { const look = await overlayLook(added.id); return look.theme === 'bubbles' ? look : null; });
    check('chat 1 shows its own style', !!l1, JSON.stringify(await overlayLook(added.id)).slice(0, 160));
    const l2 = await waitFor(async () => { const look = await overlayLook(m.id); return look.font === 'Consolas' ? look : null; });
    check('chat 2 shows its own style', !!l2, JSON.stringify(await overlayLook(m.id)).slice(0, 160));
    const inObs = await obs('GetInputSettings', { inputName: added.name });
    check('the style is saved in OBS', inObs.inputSettings.style === s1, JSON.stringify(inObs.inputSettings));

    // 6. "All chats" puts every chat on one style.
    await api('/api/chat-sources', { all: true, style: 'cards' });
    const all = await waitFor(async () => { const l = await chats(); return l.every((c) => c.style === '') ? l : null; });
    check('"all chats" makes every chat follow the plugin', !!all, JSON.stringify(await chats()).slice(0, 300));
    const both = await waitFor(async () => {
      const [a, b] = [await overlayLook(added.id), await overlayLook(m.id)];
      return a.theme === 'cards' && b.theme === 'cards' ? [a, b] : null;
    });
    const [lookA, lookB] = [await overlayLook(added.id), await overlayLook(m.id)];
    check('"all chats" changes what the overlays show', !!both, `${lookA.theme} ${lookB.theme}`);

    // 7. Size from the settings.
    await api('/api/chat-sources', { id: added.id, width: 520, height: 640 });
    const sized = await waitFor(async () => { const s = (await obs('GetInputSettings', { inputName: added.name })).inputSettings; return s.width === 520 && s.height === 640 ? s : null; });
    check('size from the settings reaches OBS', !!sized, JSON.stringify((await obs('GetInputSettings', { inputName: added.name })).inputSettings));

    // 8. Dragging the frame resizes instead of scaling.
    const { sceneItemId } = await obs('GetSceneItemId', { sceneName: scene, sourceName: added.name });
    await obs('SetSceneItemTransform', { sceneName: scene, sceneItemId, sceneItemTransform: { scaleX: 1.5, scaleY: 0.5 } });
    const conv = await waitFor(async () => {
      const t = (await obs('GetSceneItemTransform', { sceneName: scene, sceneItemId })).sceneItemTransform;
      return Math.abs(t.scaleX - 1) < 1e-6 && Math.abs(t.scaleY - 1) < 1e-6 ? t : null;
    }, 5000);
    const s = (await obs('GetInputSettings', { inputName: added.name })).inputSettings;
    check('a dragged frame becomes a new size at scale 1', !!conv && s.width === 780 && s.height === 320, `${JSON.stringify(s)} scale ok=${!!conv}`);

    // 9. Hand-edited properties show up in the list.
    await obs('SetInputSettings', { inputName: added.name, inputSettings: { width: 610, height: 610 } });
    const viaProps = await waitFor(async () => (await chats()).find((c) => c.id === added.id && c.width === 610 && c.height === 610));
    check('changes made in OBS Properties show up in the list', !!viaProps, JSON.stringify((await chats()).find((c) => c.id === added.id)));

    // 9b. Text size and what the chat shows, from the settings: OBS, the list and the overlay agree.
    await api('/api/chat-sources', { id: added.id, zoom: 150, parts: 'cards' });
    const zp = await waitFor(async () => { const s = (await obs('GetInputSettings', { inputName: added.name })).inputSettings; return s.text_zoom === 150 && s.show_parts === 'cards' ? s : null; });
    check('text size and parts reach OBS', !!zp, JSON.stringify((await obs('GetInputSettings', { inputName: added.name })).inputSettings));
    const zl = await waitFor(async () => (await chats()).find((c) => c.id === added.id && c.zoom === 150 && c.parts === 'cards'));
    check('text size and parts show in the list', !!zl, JSON.stringify((await chats()).find((c) => c.id === added.id)));
    const zo = await waitFor(async () => { const look = await overlayLook(added.id); return look.zoom === 150 && look.parts === 'cards' ? look : null; });
    check('the overlay gets its text size and parts', !!zo, JSON.stringify(await overlayLook(added.id)).slice(0, 200));
    const other = await overlayLook(m.id);
    check('the other chat keeps its own', other.zoom === 100 && other.parts === 'all', `${other.zoom} ${other.parts}`);
    await obs('SetInputSettings', { inputName: added.name, inputSettings: { text_zoom: 80, show_parts: 'chat' } });
    const zp2 = await waitFor(async () => { const look = await overlayLook(added.id); return look.zoom === 80 && look.parts === 'chat' ? look : null; });
    check('changes in OBS Properties reach the overlay', !!zp2, JSON.stringify(await overlayLook(added.id)).slice(0, 200));
    r = await api('/api/chat-sources', { id: added.id, parts: 'everything' });
    check('an unknown "parts" is refused', r.ok === false, JSON.stringify(r));

    // 10. The same chat placed in a second scene (a reference) is still one chat.
    await obs('CreateSceneItem', { sceneName: scene2, sourceName: added.name });
    const shared = await waitFor(async () => (await chats()).find((c) => c.id === added.id && c.scenes.length === 2));
    check('one chat in two scenes lists both scenes', !!shared, JSON.stringify((await chats()).find((c) => c.id === added.id)));

    // 11. Deleting removes it from the list; the rest stay.
    await obs('RemoveInput', { inputName: added.name });
    created.inputs = created.inputs.filter((n) => n !== added.name);
    const gone = await waitFor(async () => { const l = await chats(); return !l.some((c) => c.id === added.id) ? l : null; });
    check('a deleted chat leaves the list', !!gone, JSON.stringify(await chats()).slice(0, 300));
    check('the other chats stay', !!gone && gone.some((c) => c.id === m.id), '');
  }

  // 11b. The chat settings (Chat on stream) reach every chat, whatever its style; "show on
  // screen" can be turned off as a whole. The old values are put back.
  const prefsBefore = await api('/api/prefs');
  if (m) {
    const r1 = await api('/api/prefs', { chat: { max: 7, avatars: true, evSubs: 'hide' } });
    check('chat settings are saved', r1.ok !== false && r1.prefs && r1.prefs.chat.max === 7, JSON.stringify(r1).slice(0, 200));
    const cl = await waitFor(async () => { const look = await overlayLook(m.id); return look.max === 7 && look.avatars === true && look.evSubs === 'hide' ? look : null; });
    check('chat settings reach a chat with its own style', !!cl, JSON.stringify(await overlayLook(m.id)).slice(0, 200));
    const bad = await api('/api/prefs', { chat: { max: 'lots', via: 'nope' } });
    check('bad chat settings keep the old values', bad.prefs && bad.prefs.chat.max === 7 && bad.prefs.chat.via === prefsBefore.chat.via, JSON.stringify(bad.prefs && bad.prefs.chat));
    await api('/api/prefs', { featuredOn: false });
    const fo = await waitFor(async () => { const look = await overlayLook(m.id); return look.featuredOn === false ? look : null; });
    check('"show on screen" off reaches the overlays', !!fo, '');
    const fr = await api('/api/feature', { id: 'whatever' });
    check('"show on screen" off refuses to show', fr.ok === false && typeof fr.error === 'string' && fr.error.length > 10, JSON.stringify(fr));
    await api('/api/prefs', { chat: prefsBefore.chat, featuredOn: prefsBefore.featuredOn !== false });
    const back = await api('/api/prefs');
    check('chat settings are put back', JSON.stringify(back.chat) === JSON.stringify(prefsBefore.chat) && back.featuredOn === (prefsBefore.featuredOn !== false), '');
  }
  const av = await fetch(`${BASE}/avatar?p=twitch&id=12826`);
  check('a Twitch avatar is found and served', av.status === 200 && /^image\//.test(av.headers.get('content-type') || ''), `${av.status} ${av.headers.get('content-type')}`);
  const avBad = await fetch(`${BASE}/avatar?p=twitch&id=abc`);
  check('a bad avatar request is refused', avBad.status === 400, String(avBad.status));

  // 12. Errors are clean.
  r = await api('/api/chat-sources', { id: 'no-such-id', style: 'cards' });
  check('an unknown chat is refused with a message', r.ok === false && typeof r.error === 'string' && r.error.length > 0, JSON.stringify(r));
  r = await api('/api/chat-sources', { id: 'x' });
  check('an empty change is refused', r.ok === false, JSON.stringify(r));
} catch (e) {
  check('no unexpected error', false, e.stack || String(e));
} finally {
  for (const name of created.inputs) { try { await obs('RemoveInput', { inputName: name }); } catch {} }
  for (const name of created.scenes) { try { await obs('RemoveScene', { sceneName: name }); } catch {} }
  try {
    await api('/api/styles', { defaultStyle: stylesAtStart.defaultStyle });
    for (const c of chatsAtStart) await api('/api/chat-sources', { id: c.id, style: c.style, zoom: c.zoom || 100, parts: c.parts || 'all' });
    const now = await chats();
    const same = chatsAtStart.every((c) => now.some((n) => n.id === c.id && n.style === c.style));
    console.log(same ? 'the chats that were there before are as they were' : 'WARNING: could not put the chats back as they were');
  } catch (e) { console.log('WARNING: could not put the chats back: ' + e); }
  console.log(failures ? `\n${failures} FAILED` : '\nall passed');
  ws.close();
  process.exit(failures ? 1 : 0);
}
