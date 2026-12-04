#!/usr/bin/env node
// Mock engine for developing the pages in web/ without OBS (Node 24, no dependencies).
// Serves web/ with the <meta name="build"> and <meta name="lang"> tags injected and fakes the API
// of the design notes ("api-v2", kept outside this repository) in memory. Never used by the product.
//
//   node web/dev/mock-server.mjs [--port 8100] [--lang ru|en] [--scenario calm|busy|empty]
//                                [--real-pics] [--ignore-stdin] [--quiet]
//
// Page URL switches (read from the page address, so they also apply to its API calls):
//   ?lang=ru|en             page language                ?theme=light      host.dark = false
//   ?scenario=readme-ru|readme-en|readme-uk  the still chat of the README pictures (see README.md here)
//   ?scenario=calm|busy|empty  demo traffic              ?account=out|pending|in   Twitch account
//   ?offline=1              the engine "cannot be reached" (API and events connections are dropped)
//   ?fail=1                 every POST answers {ok:false, error}
//   ?host=standalone        not inside OBS               ?firstrun=1       first start, no sources
//   ?chats=0|1|2|3          how many chat sources "OBS" has (default 2; the second is selected)
// Exits on Ctrl+C or when stdin closes (unless --ignore-stdin).
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WEB = path.resolve(HERE, '..');
const REPO = path.resolve(WEB, '..');
const NODE_APP = path.resolve(REPO, '..');

// ---------- arguments ----------
const argv = process.argv.slice(2);
const flag = name => argv.includes(name);
const opt = (name, def) => { const i = argv.indexOf(name); return i >= 0 && argv[i + 1] ? argv[i + 1] : def; };
const PORT = parseInt(opt('--port', '8100'), 10);
if (PORT >= 4777 && PORT <= 4780) { console.error('Ports 4777-4780 belong to the real app. Use 8100-8199.'); process.exit(2); }
const DEFAULT_LANG = opt('--lang', 'ru') === 'en' ? 'en' : 'ru';
const DEFAULT_SCENARIO = ['calm', 'busy', 'empty'].includes(opt('--scenario', '')) ? opt('--scenario') : 'calm';
const REAL_PICS = flag('--real-pics');
const QUIET = flag('--quiet');
const VERSION = '2.0.0-dev';
const BUILD = VERSION + '-mock' + Date.now().toString(36);
const log = (...a) => { if (!QUIET) console.log(new Date().toISOString().slice(11, 19), ...a); };

// ---------- reference code from the Node app (read only), with fallbacks ----------
async function tryImport(file) {
  try { return fs.existsSync(file) ? await import(pathToFileURL(file).href) : null; } catch (e) { log('could not load', file, e.message); return null; }
}
const filtersMod = await tryImport(path.join(NODE_APP, 'server', 'filtersSettings.js'));
const testdataMod = await tryImport(path.join(NODE_APP, 'server', 'testdata.js'));

const ANTISPAM_EXTRA = { combo: 'count', comboWindow: 30, comboDock: false };
function cleanAntispamExtra(src, base) {
  const s = src && typeof src === 'object' ? src : {};
  const b = Object.assign({}, ANTISPAM_EXTRA, base);
  const n = Number(s.comboWindow);
  return {
    combo: ['off', 'count', 'hide', 'row'].includes(s.combo) ? s.combo : b.combo,
    comboWindow: s.comboWindow != null && s.comboWindow !== '' && Number.isFinite(n) ? Math.round(Math.min(600, Math.max(5, n))) : b.comboWindow,
    comboDock: s.comboDock === undefined ? b.comboDock : (s.comboDock === true || s.comboDock === 1 || s.comboDock === '1' || s.comboDock === 'true'),
  };
}
function sanitizeFiltersV2(input) {
  const base = filtersMod ? filtersMod.sanitizeFilters(input) : fallbackFilters(input);
  base.antispam = Object.assign(base.antispam, cleanAntispamExtra(input && input.antispam));
  return base;
}
function mergeFiltersV2(current, patch, ruleOps) {
  const merged = filtersMod ? filtersMod.mergeFilters(current, patch, ruleOps) : fallbackFilters(Object.assign({}, current, patch));
  merged.antispam = Object.assign(merged.antispam,
    cleanAntispamExtra(Object.assign({}, current.antispam, patch && patch.antispam), current.antispam));
  return merged;
}
function fallbackFilters(input) {
  const d = { censor: { enabled: false, mode: 'image', image: null, groups: {}, extra: [], whitelist: '' }, rules: [],
    commands: { enabled: true, add: '!замена', remove: '!убрать', who: 'mods' },
    antispam: { enabled: false, repeats: 2, window: 60, flood: 0, exemptMods: true, dock: 'dim' },
    highlight: { enabled: true, words: [], users: [], overlay: false, color: '#FFB020' } };
  const s = input || {};
  return { censor: Object.assign(d.censor, s.censor), rules: Array.isArray(s.rules) ? s.rules : [],
    commands: Object.assign(d.commands, s.commands), antispam: Object.assign(d.antispam, s.antispam),
    highlight: Object.assign(d.highlight, s.highlight) };
}
const FILTERS_DEFAULTS = sanitizeFiltersV2({});

// ---------- texts the mock itself answers with ----------
const M = {
  ru: {
    fail: 'Не получилось сохранить. Это проверочная ошибка (?fail=1).',
    forbidden: 'Запрос отклонён: страница открыта не с этого компьютера.',
    noAccount: 'Чтобы писать в чат, войдите в Twitch в разделе «Аккаунты».',
    onlyTwitch: 'Писать и модерировать отсюда пока можно только в Twitch.',
    noSend: 'Этому аккаунту нельзя писать в этот канал.',
    noMod: 'У вашего аккаунта нет прав модератора в этом канале.',
    tooLong: 'Сообщение длиннее 500 символов.',
    empty: 'Пустое сообщение.',
    badProxy: 'Не понял адрес прокси. Пример: 127.0.0.1:1080 или socks5://127.0.0.1:1080',
    gone: 'Этого сообщения в чате уже нет',
    featuredOff: 'Показ сообщения на экране выключен в стиле.',
    queueFull: 'Очередь показа заполнена: в ней уже 20 сообщений.',
    styleName: 'Название стиля — от 1 до 40 символов.',
    styleBuiltin: 'Встроенный стиль нельзя удалить.',
    styleLimit: 'Можно сохранить не больше 50 своих стилей.',
    styleUnknown: 'Такого стиля нет.',
    badImage: 'Это не картинка PNG, JPG, GIF или WebP.',
    tooBig: 'Картинка больше 5 МБ.',
    badZip: 'Это не файл с настройками Stream Chat.',
    badWhat: 'Не знаю, что открыть.',
    noAddSource: 'Добавить источник можно только в OBS.',
    no7tv: 'Не нашёл такой смайл в 7TV. Вставьте ссылку вида 7tv.app/emotes/…',
    stOk: 'Подключено', stWait: 'Ждёт начала эфира', stConn: 'Подключаюсь…', stLive: 'Идёт эфир',
    stYtOne: 'Нашёл эфир', stErr: 'Канал не найден. Проверьте ссылку.', stApp: 'YouTube отвечает медленно, картинки могут грузиться дольше.',
    styles: { classic: 'Классика', inline: 'Поверх игры', cards: 'Карточки', bubbles: 'Пузыри', minimal: 'Минимум',
      neon: 'Неон', light: 'Светлый', terminal: 'Терминал', compact: 'Компактный', pixel: 'Пиксели', big: 'Крупный' },
    reward: 'Награда', raid: 'Рейд · {n} зрителей', sub: 'Подписка · {n} мес.', giftSubs: 'Дарит {n} подписок',
    member: 'Новый спонсор', bits: '{n} битов', announce: 'Объявление',
  },
  en: {
    fail: "Couldn't save. This is a test error (?fail=1).",
    forbidden: 'Request refused: the page was not opened from this computer.',
    noAccount: 'Sign in to Twitch under Accounts to write in chat.',
    onlyTwitch: 'Writing and moderating from here works on Twitch only for now.',
    noSend: "This account can't write in that channel.",
    noMod: "Your account isn't a moderator in this channel.",
    tooLong: 'The message is longer than 500 characters.',
    empty: 'The message is empty.',
    badProxy: "That proxy address doesn't look right. Example: 127.0.0.1:1080 or socks5://127.0.0.1:1080",
    gone: 'This message is no longer in the chat',
    featuredOff: '"Show on screen" is turned off in this style.',
    queueFull: 'The queue is full: it already holds 20 messages.',
    styleName: 'A style name is 1 to 40 characters long.',
    styleBuiltin: "Built-in styles can't be deleted.",
    styleLimit: 'You can keep up to 50 styles of your own.',
    styleUnknown: 'There is no such style.',
    badImage: 'This is not a PNG, JPG, GIF or WebP picture.',
    tooBig: 'The picture is larger than 5 MB.',
    badZip: "This isn't a Stream Chat settings file.",
    badWhat: "Don't know what to open.",
    noAddSource: 'Sources can only be added inside OBS.',
    no7tv: "Couldn't find that emote on 7TV. Paste a link like 7tv.app/emotes/…",
    stOk: 'Connected', stWait: 'Waiting for the stream to start', stConn: 'Connecting…', stLive: 'Live',
    stYtOne: 'Found the stream', stErr: "Channel not found. Check the link.", stApp: 'YouTube is slow right now; pictures may take longer to load.',
    styles: { classic: 'Classic', inline: 'Over the game', cards: 'Cards', bubbles: 'Bubbles', minimal: 'Minimal',
      neon: 'Neon', light: 'Light', terminal: 'Terminal', compact: 'Compact', pixel: 'Pixel', big: 'Big' },
    reward: 'Reward', raid: 'Raid · {n} viewers', sub: 'Subscribed · {n} months', giftSubs: 'Gifted {n} subs',
    member: 'New member', bits: '{n} bits', announce: 'Announcement',
  },
};
const tx = (lang, key, n) => String(M[lang][key]).replace('{n}', n);

// ---------- looks and styles (transcribed from crates/core/src/look.rs) ----------
const int = (min, max, step, suffix) => ({ kind: 'int', min, max, step, suffix });
const choice = options => ({ kind: 'choice', options });
const F = (key, kind, group, def) => Object.assign({ key, group, default: def }, kind);
const SCHEMA = [
  F('theme', choice(['columns', 'inline', 'cards', 'bubbles']), 'layout', 'columns'),
  F('align', choice(['bottom', 'top']), 'layout', 'bottom'),
  F('gap', int(0, 32, 1, 'px'), 'layout', 4),
  F('pad', int(0, 32, 1, 'px'), 'layout', 8),
  F('namew', int(10, 80, 1, '%'), 'layout', 40),
  F('bgColor', { kind: 'color' }, 'background', '#000000'),
  F('bg', int(0, 100, 1, '%'), 'background', 60),
  F('radius', int(0, 32, 1, 'px'), 'background', 8),
  F('border', int(0, 6, 1, 'px'), 'background', 0),
  F('borderColor', { kind: 'color' }, 'background', '#ffffff'),
  F('accent', choice(['none', 'platform', 'user', 'custom']), 'stripe', 'none'),
  F('accentColor', { kind: 'color' }, 'stripe', '#ffb020'),
  F('accentSide', choice(['left', 'right', 'both']), 'stripe', 'left'),
  F('accentShape', choice(['edge', 'bar']), 'stripe', 'edge'),
  F('accentWidth', int(1, 12, 1, 'px'), 'stripe', 4),
  F('accentRound', int(0, 100, 5, '%'), 'stripe', 100),
  F('font', { kind: 'font' }, 'text', 'Segoe UI'),
  F('size', int(8, 80, 1, 'px'), 'text', 20),
  F('weight', int(100, 900, 100, ''), 'text', 700),
  F('color', { kind: 'color' }, 'text', '#ffffff'),
  F('shadow', int(0, 3, 1, ''), 'text', 2),
  F('shadowColor', { kind: 'color' }, 'text', '#000000'),
  F('emote', int(100, 300, 10, '%'), 'text', 100),
  F('nameColor', choice(['user', 'platform', 'custom']), 'names', 'user'),
  F('nameCustom', { kind: 'color' }, 'names', '#ffffff'),
  F('upper', { kind: 'bool' }, 'names', false),
  F('at', { kind: 'bool' }, 'chat', true),
  F('icons', { kind: 'bool' }, 'chat', true),
  F('badges', { kind: 'bool' }, 'chat', true),
  F('avatars', { kind: 'bool' }, 'chat', false),
  F('max', int(1, 200, 1, ''), 'chat', 30),
  F('hide', int(0, 3600, 1, 's'), 'chat', 0),
  F('p', { kind: 'platforms' }, 'chat', 'youtube,twitch,kick'),
  F('nocmd', { kind: 'bool' }, 'chat', true),
  F('via', choice(['mark', 'plain', 'hide']), 'chat', 'mark'),
  ...['evPaid', 'evSubs', 'evRaids', 'evOther'].map(k => F(k, choice(['show', 'plain', 'hide']), 'chat', 'show')),
  F('anim', choice(['none', 'fade', 'slide', 'left', 'right', 'pop', 'fly', 'type']), 'motion', 'slide'),
  F('animSpeed', choice(['fast', 'normal', 'slow']), 'motion', 'normal'),
  F('featured', choice(['top', 'bottom', 'off']), 'featured', 'top'),
  F('featLayout', choice(['push', 'reserve', 'over']), 'featured', 'push'),
  F('featSpace', int(10, 60, 1, '%'), 'featured', 25),
  F('comboPos', choice(['bottom', 'top']), 'combo', 'bottom'),
  F('comboLayout', choice(['push', 'reserve', 'over']), 'combo', 'push'),
  F('comboSpace', int(5, 50, 1, '%'), 'combo', 15),
  F('comboSec', int(2, 30, 1, 's'), 'combo', 6),
  F('comboSize', int(100, 250, 10, '%'), 'combo', 140),
  F('comboBgColor', { kind: 'color' }, 'combo', '#14161b'),
  F('comboBg', int(0, 100, 1, '%'), 'combo', 86),
  F('comboTint', choice(['tiers', 'custom']), 'combo', 'tiers'),
  F('comboTintColor', { kind: 'color' }, 'combo', '#ffd23f'),
  F('comboGlow', { kind: 'bool' }, 'combo', true),
  F('css', { kind: 'text', max: 20000, multiline: true }, 'advanced', ''),
];

function cleanValue(f, v) {
  switch (f.kind) {
    case 'bool': return v === undefined || v === null ? undefined : v === true || v === 1 || v === '1' || v === 'true';
    case 'int': {
      const n = typeof v === 'number' ? v : typeof v === 'string' && v.trim() ? Number(v) : typeof v === 'boolean' ? Number(v) : NaN;
      return Number.isFinite(n) ? Math.round(Math.min(f.max, Math.max(f.min, n))) : undefined;
    }
    case 'choice':
      if (typeof v === 'string' && f.options.includes(v)) return v;
      if (typeof v === 'boolean' && f.key === 'anim') return v ? 'slide' : 'none';
      return undefined;
    case 'color': {
      const m = typeof v === 'string' && /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(v.trim());
      if (!m) return undefined;
      const h = m[1].toLowerCase();
      return '#' + (h.length === 3 ? h.split('').map(c => c + c).join('') : h);
    }
    case 'font': return typeof v === 'string' && /^[\p{L}\p{N} _-]{1,40}$/u.test(v.trim()) ? v.trim() : undefined;
    case 'text': return typeof v === 'string' ? [...v].slice(0, f.max).join('') : undefined;
    case 'platforms': return typeof v === 'string'
      ? ['youtube', 'twitch', 'kick'].filter(p => v.split(',').map(s => s.trim()).includes(p)).join(',') : undefined;
  }
  return undefined;
}
function sanitizeLook(input, base) {
  const out = {};
  for (const f of SCHEMA) {
    let v = input && typeof input === 'object' ? cleanValue(f, input[f.key]) : undefined;
    if (v === undefined && base) v = cleanValue(f, base[f.key]);
    out[f.key] = v === undefined ? f.default : v;
  }
  return out;
}
const BUILTIN = [
  ['classic', {}],
  ['inline', { theme: 'inline', bg: 0, shadow: 3, pad: 2, gap: 2 }],
  ['cards', { theme: 'cards', bg: 78, bgColor: '#14161b', radius: 12, pad: 10, gap: 8, accent: 'platform', shadow: 0, weight: 600 }],
  ['bubbles', { theme: 'bubbles', bg: 88, bgColor: '#1f2430', radius: 18, pad: 10, gap: 8, shadow: 0, weight: 600, anim: 'pop' }],
  ['minimal', { theme: 'inline', bg: 0, shadow: 1, weight: 600, size: 18, icons: false, badges: false, pad: 2, gap: 4, anim: 'fade' }],
  ['neon', { theme: 'cards', bg: 82, bgColor: '#0b0b14', border: 2, borderColor: '#7c4dff', radius: 10, pad: 10, gap: 8, shadow: 0, upper: true, weight: 700,
    css: '.msg { box-shadow: 0 0 12px rgba(124, 77, 255, .55); }\n.name { text-shadow: 0 0 8px currentColor; }' }],
  ['light', { theme: 'cards', bg: 94, bgColor: '#ffffff', color: '#15171c', shadow: 0, radius: 12, pad: 10, gap: 8, weight: 600, accent: 'platform' }],
  ['terminal', { theme: 'inline', font: 'Consolas', color: '#7dfc8a', bg: 78, bgColor: '#000000', radius: 0, pad: 6, gap: 0, shadow: 0, weight: 400,
    nameColor: 'custom', nameCustom: '#7dfc8a', badges: false, icons: false, anim: 'none' }],
  ['compact', { size: 16, gap: 0, pad: 4, radius: 0, bg: 50, namew: 34, weight: 600 }],
  ['pixel', { theme: 'inline', font: 'Monocraft', size: 20, weight: 400, bg: 45, bgColor: '#000000', radius: 0, pad: 4, gap: 0, shadow: 0, anim: 'none',
    css: '.msg { text-shadow: 0.1em 0.1em 0 #3f3f3f; }' }],
  ['big', { theme: 'bubbles', size: 30, weight: 800, bg: 85, bgColor: '#101218', radius: 20, pad: 14, gap: 10, shadow: 0, max: 12 }],
].map(([id, look]) => ({ id, look: sanitizeLook(look) }));

// ---------- state ----------
const state = {
  langSetting: 'auto',
  firstRunDone: false,
  sources: 1,
  chatSources: [
    { id: '0c1f6a2e-1111-4a5b-9c3d-000000000001', name: 'Stream Chat', scenes: ['Main'], width: 500, height: 1080, style: 'classic', zoom: 100, parts: 'all', selected: false },
    { id: '0c1f6a2e-2222-4a5b-9c3d-000000000002', name: 'Чат для вертикального стрима', scenes: ['Main', 'BRB'], width: 450, height: 700, style: '', zoom: 130, parts: 'all', selected: true },
    { id: '0c1f6a2e-3333-4a5b-9c3d-000000000003', name: 'Stream Chat 3', scenes: [], width: 800, height: 300, style: 'cards', zoom: 100, parts: 'cards', selected: false },
  ],
  prefs: { hiddenUsers: 'nightbot,streamelements,moobot,fossabot,wizebot,botrix,kickbot,streamlabs', featuredSec: 15, featuredOn: true, chat: null, dock: {} },
  filters: sanitizeFiltersV2({ highlight: { words: ['стример'], users: [] } }),
  userStyles: [],
  defaultStyle: 'classic',
  account: 'in',
  accountTimer: null,
  uploads: new Map(),
  configs: new Map(),
  scenarios: new Map(),
};
const defaultConfig = scenario => scenario === 'empty'
  ? { youtube: [], youtubeVideos: [], twitch: [], kick: [], proxy: '', seventvSet: '', seventvYoutube: true }
  : { youtube: ['https://www.youtube.com/@streamer'], youtubeVideos: [], twitch: ['streamer'], kick: ['some-streamer'], proxy: '', seventvSet: '', seventvYoutube: true };
const configOf = sc => { if (!state.configs.has(sc)) state.configs.set(sc, defaultConfig(sc)); return state.configs.get(sc); };

function stylesFor(lang) {
  return [
    ...BUILTIN.map(s => ({ id: s.id, name: M[lang].styles[s.id], builtin: true, look: s.look })),
    ...state.userStyles.map(s => ({ id: s.id, name: s.name, builtin: false, look: s.look })),
  ];
}
const findStyle = id => BUILTIN.find(s => s.id === id) || state.userStyles.find(s => s.id === id);

// ---------- request context: switches come from the page address ----------
function ctxOf(req, url) {
  let ref = null;
  try { if (req.headers.referer) ref = new URL(req.headers.referer).searchParams; } catch { /* none */ }
  const pick = name => url.searchParams.get(name) ?? (ref && ref.get(name)) ?? null;
  const lang0 = pick('lang');
  const lang = lang0 === 'en' || lang0 === 'ru' ? lang0 : state.langSetting !== 'auto' ? state.langSetting : DEFAULT_LANG;
  const sc = pick('scenario');
  return {
    lang,
    scenario: ['calm', 'busy', 'empty'].includes(sc) || README_SCENARIO.test(sc || '') ? sc : DEFAULT_SCENARIO,
    offline: pick('offline') === '1',
    fail: pick('fail') === '1',
    account: ['out', 'pending', 'in', 'expired'].includes(pick('account')) ? pick('account') : null,
    light: pick('theme') === 'light',
    standalone: pick('host') === 'standalone',
    firstRun: pick('firstrun') === '1',
    chats: /^[0-3]$/.test(pick('chats') || '') ? Number(pick('chats')) : 2,
  };
}

// The settings every chat shares (look.rs group "chat"), seeded from the default style.
function chatPrefs() {
  if (!state.prefs.chat) {
    const st = findStyle(state.defaultStyle) || BUILTIN[0];
    state.prefs.chat = Object.fromEntries(SCHEMA.filter(f => f.group === 'chat').map(f => [f.key, st.look[f.key]]));
  }
  return state.prefs.chat;
}

function chatsFor(ctx) {
  if (ctx.standalone || ctx.firstRun) return [];
  return state.chatSources.slice(0, ctx.chats);
}

function appInfo(ctx) {
  return {
    version: VERSION,
    lang: ctx.lang,
    host: ctx.standalone
      ? { kind: 'standalone', version: VERSION, dark: !ctx.light, can_add_source: false, has_dock: false }
      : { kind: 'obs', version: '30.2.3', dark: !ctx.light, can_add_source: true, has_dock: true },
    firstRun: ctx.firstRun && !state.firstRunDone,
    sources: ctx.firstRun ? 0 : state.sources,
  };
}

function accountsFor() {
  const s = state.account;
  const tw = { available: true, state: s, channels: {} };
  if (s === 'in') Object.assign(tw, { login: 'streamer', name: 'Streamer', userId: '10000001',
    channels: { streamer: { send: true, moderate: true }, 'friend_streamer': { send: true, moderate: false } } });
  if (s === 'pending') tw.pending = { userCode: 'WDJB-MJHT', verifyUrl: 'https://www.twitch.tv/activate', expiresAt: Date.now() + 30 * 60000 };
  return { twitch: tw, youtube: { available: false }, kick: { available: false } };
}

// ---------- demo messages ----------
const E = {
  joy: ['https://fonts.gstatic.com/s/e/notoemoji/15.1/1f602/72.png', ':face_with_tears_of_joy:', '😂'],
  fire: ['https://fonts.gstatic.com/s/e/notoemoji/15.1/1f525/72.png', ':fire:', '🔥'],
  heart: ['https://fonts.gstatic.com/s/e/notoemoji/15.1/2764/72.png', ':red_heart:', '❤'],
  wave: ['https://fonts.gstatic.com/s/e/notoemoji/15.1/1f44b/72.png', ':waving_hand:', '👋'],
  clap: ['https://fonts.gstatic.com/s/e/notoemoji/15.1/1f44f/72.png', ':clapping_hands:', '👏'],
};
const EMOTES = {
  KEKW: 'https://files.kick.com/emotes/37226/fullsize',
  HYPERCLAP: 'https://files.kick.com/emotes/4148074/fullsize',
  Kappa: 'https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0',
  LUL: 'https://static-cdn.jtvnw.net/emoticons/v2/425618/default/dark/2.0',
  PogChamp: 'https://static-cdn.jtvnw.net/emoticons/v2/305954156/default/dark/2.0',
  catJAM: 'https://cdn.7tv.app/emote/01F6MQ33FG000FFJ97ZB8MWV52/2x.webp',
  peepoHappy: 'https://cdn.7tv.app/emote/01GCW60HF80003A7ECGBKF859Y/2x.webp',
  OMEGALUL: 'https://cdn.7tv.app/emote/01F00Z3A9G0007E4VV006YKSK9/2x.webp',
  ':_shioriLaugh:': 'https://yt3.ggpht.com/fixture-shiori-laugh=w48-h48-c-k-nd',
  // 7TV emotes of the README pictures.
  KEKW7: 'https://cdn.7tv.app/emote/01F61B1440000991F7SWQNMVX7/2x.webp',
  catAsk: 'https://cdn.7tv.app/emote/01HDJKRTF00000ZC4XYEEBH35A/2x.webp',
  catClap: 'https://cdn.7tv.app/emote/01FB7W06AR0004RQA2VEYFG2EA/2x.webp',
  CatTime: 'https://cdn.7tv.app/emote/01HQ5JDRX00000D7GK7EKR9N1Z/2x.webp',
  HUH: 'https://cdn.7tv.app/emote/01FKKW7C1G0008TM5NY9QEFEDW/2x.webp',
  CoolCat: 'https://static-cdn.jtvnw.net/emoticons/v2/58127/default/dark/2.0',
};
const NAME_BY_URL = new Map(Object.entries(EMOTES).map(([n, u]) => [u, n]));
const t = v => ({ t: 'text', v });
const emo = name => { NAME_BY_URL.set(EMOTES[name], name); return { t: 'emote', name, url: EMOTES[name] }; };
const emoji = k => ({ t: 'emote', name: E[k][1], url: E[k][0], emoji: true, char: E[k][2] });

function nameColor(name) {
  let h = 0;
  for (const c of String(name)) h = (h * 31 + c.codePointAt(0)) >>> 0;
  const hue = h % 360, s = 0.62, l = 0.68;
  const f = n => { const k = (n + hue / 30) % 12; const a = s * Math.min(l, 1 - l); return Math.round(255 * (l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1)))); };
  return '#' + [f(0), f(8), f(4)].map(x => x.toString(16).padStart(2, '0')).join('');
}

const B = {
  mod: { type: 'moderator', title: 'Модератор' }, vip: { type: 'vip', title: 'VIP' },
  sub: m => ({ type: 'subscriber', title: 'Подписчик · ' + m + ' мес.' }), og: { type: 'og', title: 'OG' },
  member: { type: 'member', title: 'Спонсор (1 год)', url: 'https://yt3.ggpht.com/fixture-member-badge=s32-c-k' },
  owner: { type: 'broadcaster', title: 'Стример' }, verified: { type: 'verified', title: 'Подтверждённый' },
  bot: { type: 'bot', title: 'Бот' }, founder: { type: 'founder', title: 'Основатель' }, gifter: { type: 'gifter', title: 'Дарит подписки' },
};

const CHANNEL = { youtube: 'Стример', twitch: 'streamer', kick: 'some-streamer' };
const P = ['youtube', 'twitch', 'kick'];
const pickOne = a => a[Math.floor(Math.random() * a.length)];

// Hand-written viewers: long names, RTL, emoji in names, badges of every kind.
const PEOPLE = [
  ['youtube', '@Котейкин-з8472', []], ['youtube', '@vladimirkruglov1987', [B.member]], ['twitch', 'omerta3061', [B.sub(14)]],
  ['kick', 'fleygik', [B.og]], ['youtube', '@ШАРИК_ОРБИЗ', [B.mod]], ['twitch', 'KappaKan', [B.vip]],
  ['twitch', 'очень_длинный_ник_который_никуда_не_помещается_2024', [B.sub(3), B.founder]],
  ['youtube', '@محمد_الأحمد', []], ['kick', '✨StarDust✨', [B.gifter]], ['twitch', 'Nightbot', [B.bot, B.mod]],
  ['youtube', '@lena.plays', [B.member, B.verified]], ['kick', 'viewer270', [B.mod, { type: 'subscriber', title: 'Подписчик · 15 мес.', url: 'https://files.kick.com/channel_subscriber_badges/1/original' }]],
  ['twitch', 'Pixel_Pirate', []], ['youtube', '@mike_from_ohio', []], ['twitch', 'Анна_Смирнова', [B.sub(1)]],
  ['kick', 'xX_sn1per_Xx', []], ['youtube', '@שירה_כהן', []], ['twitch', 'graphics_nerd', [B.vip, B.sub(26)]],
];
const LINES = [
  () => [t('Привет всем! '), emoji('wave')],
  () => [t('АХАХАХАХХАХАХАХА '), emoji('joy'), emoji('joy')],
  () => [t('@viewer_2007 наоборот, стример её замутил')],
  () => [emo('KEKW'), t(' '), emo('KEKW'), t(' '), emo('KEKW')],
  () => [t('gg wp, это было мощно')],
  () => [t('ахахах '), emo('Kappa')],
  () => [t('Стример, а когда следующий стрим?')],
  () => [t('мне кажется, надо было идти налево, там же был сундук')],
  () => [t('مرحبا بالجميع، كيف حالكم اليوم؟')],
  () => [t('שלום לכולם, איזה סטרים מעולה')],
  () => [t('Ааааааааааааааааааааааааааааааааааааааааааааааааааааааааааааааааааа')],
  () => [t('ссылка на сборку: https://example.com/builds/2026/december/very-long-path-that-keeps-going-and-going')],
  () => [t('🔥🔥🔥 вот это поворот 😂')],
  () => [t('@streamer ты лучший, спасибо за стрим '), emoji('heart')],
  () => [emo('catJAM'), t(' '), emo('catJAM'), t(' музыка огонь')],
  () => [t('PogChamp '), emo('PogChamp')],
  () => [t('first time here, love the stream '), emo('peepoHappy')],
  () => [t('кто-нибудь знает, какая это игра?')],
  () => [t('W')],
  () => [t('lol '), emo('LUL'), t(' '), emo('LUL')],
  () => [t('!замена котик catJAM')],
  () => [emo('HYPERCLAP'), emo('HYPERCLAP'), emo('HYPERCLAP')],
  () => [t('слушай, а настройки графики какие стоят? у меня на такой же видеокарте всё лагает')],
  () => [emo(':_shioriLaugh:'), t(' so cute')],
];
const REPEATS = [() => [t('+')], () => [t('GG')], () => [t('ахахахах')], () => [emo('KEKW')], () => [t('W')], () => [emo('OMEGALUL'), t(' '), emo('OMEGALUL')], () => [t('LUL LUL')]];

let seq = 0;
const nextId = p => (p === 'youtube' ? 'yt:mock' : p === 'twitch' ? 'tw:mock-' : 'kk:mock-') + Date.now().toString(36) + (++seq).toString(36);

// Same text after normalising case, repeated letters, spacing and punctuation; emotes by name.
function rkOf(parts) {
  const s = parts.map(p => (p.t === 'text' ? p.v : ' ' + p.name + ' ')).join('').toLowerCase()
    .replace(/(.)\1+/gu, '$1').replace(/[\s\p{P}\p{S}]+/gu, '');
  if (!s) return undefined;
  let h = 0x811c9dc5;
  for (const c of s) { h ^= c.codePointAt(0); h = Math.imul(h, 0x01000193) >>> 0; }
  return h.toString(36);
}

function finish(m) {
  m.id = m.id || nextId(m.platform);
  m.channel = m.channel || CHANNEL[m.platform];
  m.user.color = m.user.color || nameColor(m.user.name);
  m.user.badges = m.user.badges || [];
  if (m.platform !== 'youtube' && m.user.id === undefined) m.user.id = String(1000 + (Math.abs(hash(m.user.name)) % 90000));
  if (m.platform === 'youtube' && m.user.id === undefined) m.user.id = 'UCmock' + Math.abs(hash(m.user.name)).toString(36).padEnd(18, 'x');
  if (m.platform === 'twitch' && m.action === undefined) m.action = false;
  const isCmd = m.parts.length && m.parts[0].t === 'text' && m.parts[0].v.startsWith('!');
  if (isCmd) m.cmd = true;
  if (!m.event && !m.test && !isCmd) { const rk = rkOf(m.parts); if (rk) m.rk = rk; }
  m.ts = m.ts || Date.now();
  return m;
}
function hash(s) { let h = 0; for (const c of String(s)) h = (h * 33 + c.codePointAt(0)) | 0; return h; }

function ordinary(person, parts) {
  const [platform, name, badges] = person || pickOne(PEOPLE);
  return finish({ platform, user: { name, badges }, parts: parts || pickOne(LINES)() });
}

function eventMessage(kind, lang) {
  const L = M[lang];
  switch (kind) {
    case 'superchat': return finish({ platform: 'youtube', user: { name: '@donater_2000', badges: [B.member] },
      parts: [t('Спасибо за стрим! '), emoji('heart')], event: { type: 'superchat', label: 'Super Chat · 500,00 ₽', color: '#ffca28' } });
    case 'sticker': return finish({ platform: 'youtube', user: { name: '@sticker_fan', badges: [] },
      parts: [{ t: 'emote', name: 'sticker', url: 'https://www.gstatic.com/youtube/img/pdg/gift/assets/silver_star_v2_320x320.png=w640-h640', big: true }],
      event: { type: 'superchat', label: 'Super Sticker · 99,00 ₽', color: '#1de9b6' } });
    case 'member': return finish({ platform: 'youtube', user: { name: '@new_member_42', badges: [B.member] }, parts: [], event: { type: 'member', label: L.member } });
    case 'sub': return finish({ platform: 'twitch', user: { name: 'loyal_viewer', badges: [B.sub(12)] },
      parts: [t('год с вами, лучший канал')], event: { type: 'sub', label: tx(lang, 'sub', 12) } });
    case 'gift': return finish({ platform: 'kick', user: { name: 'generous_guy', badges: [B.gifter] }, parts: [], event: { type: 'sub', label: tx(lang, 'giftSubs', 5) } });
    case 'raid': return finish({ platform: 'kick', user: { name: 'raider_boss', badges: [] }, parts: [], event: { type: 'raid', label: tx(lang, 'raid', 42) } });
    case 'reward': return finish({ platform: 'kick', user: { name: 'viewer334', badges: [] }, parts: [t('сыграй на ножах')],
      event: { type: 'reward', label: L.reward + ' · OREJON', color: '#75FD46' } });
    case 'bits': return finish({ platform: 'twitch', user: { name: 'cheer_master', badges: [B.sub(7)] },
      parts: [t('Cheer100 держи на кофе')], event: { type: 'bits', label: tx(lang, 'bits', 100) } });
    case 'kicks': return finish({ platform: 'kick', user: { name: 'viewer308', badges: [] },
      parts: [t('No queremos escuchar al wilo')], event: { type: 'superchat', label: 'Kicks · Rage Quit · 500' } });
    case 'announce': return finish({ platform: 'twitch', user: { name: 'Streamer', badges: [B.owner] },
      parts: [t('Розыгрыш в конце стрима, не уходите')], event: { type: 'announce', label: L.announce } });
  }
  return null;
}
const EVENT_KINDS = ['superchat', 'member', 'sub', 'raid', 'reward', 'bits', 'kicks', 'gift', 'sticker', 'announce'];

// Recorded chat (tests/fixtures), parsed just enough for demo traffic.
function loadFixtures() {
  const out = [];
  const dir = path.join(REPO, 'tests', 'fixtures');
  try {
    for (const line of fs.readFileSync(path.join(dir, 'kick-frames.jsonl'), 'utf8').split('\n')) {
      if (!line.trim()) continue;
      const f = JSON.parse(line);
      if (!/ChatMessageEvent$/.test(f.event)) continue;
      const d = JSON.parse(f.data);
      const parts = [];
      const re = /\[emote:(\d+):([^\]]+)\]/g;
      let last = 0, m;
      while ((m = re.exec(d.content || ''))) {
        if (m.index > last) parts.push(t(d.content.slice(last, m.index)));
        parts.push({ t: 'emote', name: m[2], url: 'https://files.kick.com/emotes/' + m[1] + '/fullsize' });
        NAME_BY_URL.set('https://files.kick.com/emotes/' + m[1] + '/fullsize', m[2]);
        last = re.lastIndex;
      }
      if (last < (d.content || '').length) parts.push(t(d.content.slice(last)));
      const badges = ((d.sender.identity || {}).badges || []).map(b => ({ type: b.type === 'sub_gifter' ? 'gifter' : b.type, title: b.text || b.type }));
      const msg = { platform: 'kick', user: { id: String(d.sender.id), name: String(d.sender.username).replace(/^@/, ''), color: (d.sender.identity || {}).color, badges }, parts };
      if (d.type === 'reply' && d.metadata && d.metadata.original_sender) msg.reply = d.metadata.original_sender.username;
      if (parts.length) out.push(msg);
    }
  } catch (e) { log('kick fixtures skipped:', e.message); }
  try {
    for (const line of fs.readFileSync(path.join(dir, 'youtube-shiori.jsonl'), 'utf8').split('\n')) {
      if (!line.trim()) continue;
      const acts = JSON.parse(line).continuationContents.liveChatContinuation.actions || [];
      for (const a of acts) {
        const r = a.addChatItemAction && a.addChatItemAction.item && a.addChatItemAction.item.liveChatTextMessageRenderer;
        if (!r) continue;
        const parts = [];
        for (const run of (r.message && r.message.runs) || []) {
          if (run.text) parts.push(t(run.text));
          else if (run.emoji) {
            const th = run.emoji.image.thumbnails;
            const custom = !!run.emoji.isCustomEmoji;
            const p = { t: 'emote', name: run.emoji.shortcuts ? run.emoji.shortcuts[0] : run.emoji.emojiId, url: th[th.length - 1].url, emoji: !custom };
            if (!custom && !run.emoji.emojiId.includes('/')) p.char = run.emoji.emojiId;
            parts.push(p);
          }
        }
        const badges = [];
        for (const b of r.authorBadges || []) {
          const br = b.liveChatAuthorBadgeRenderer;
          if (br.customThumbnail) badges.push({ type: 'member', title: br.tooltip, url: br.customThumbnail.thumbnails[0].url });
          else if (br.icon && br.icon.iconType === 'MODERATOR') badges.push({ type: 'moderator', title: 'Модератор' });
          else if (br.icon && br.icon.iconType === 'VERIFIED') badges.push({ type: 'verified', title: 'Подтверждённый' });
          else if (br.icon && br.icon.iconType === 'OWNER') badges.push({ type: 'broadcaster', title: 'Стример' });
        }
        if (parts.length) out.push({ platform: 'youtube', user: { id: r.authorExternalChannelId, name: r.authorName ? r.authorName.simpleText : '@viewer', badges }, parts });
      }
    }
  } catch (e) { log('youtube fixtures skipped:', e.message); }
  return out;
}
const RECORDED = loadFixtures();
const recorded = () => {
  const r = pickOne(RECORDED);
  return finish(JSON.parse(JSON.stringify(Object.assign({}, r, { id: undefined }))));
};

function demoMessage(lang, i) {
  if (i % 9 === 4) return eventMessage(EVENT_KINDS[Math.floor(i / 9) % EVENT_KINDS.length], lang);
  if (RECORDED.length && i % 3 === 1) return recorded();
  const m = ordinary();
  if (i % 11 === 7) m.reply = pickOne(PEOPLE)[1].replace(/^@/, '');
  if (m.platform === 'twitch' && i % 13 === 5) m.action = true;
  return m;
}

function busyMessage(lang, i) {
  const r = Math.random();
  if (i % 40 === 20) return eventMessage(pickOne(EVENT_KINDS), lang);
  if (r < 0.3) {
    const name = pickOne(['KEKW', 'catJAM', 'OMEGALUL', 'HYPERCLAP', 'LUL']);
    const n = 4 + Math.floor(Math.random() * 12);
    const parts = [];
    for (let k = 0; k < n; k++) { if (k) parts.push(t(' ')); parts.push(emo(name)); }
    return ordinary(null, parts);
  }
  if (r < 0.65) return ordinary(null, pickOne(REPEATS)());
  if (RECORDED.length && r < 0.85) return recorded();
  return ordinary();
}

// ---------- the chat of the README pictures ----------
// A short, hand-written talk in Russian, English and Ukrainian with the same people and emotes.
// It stands still (no traffic), so a picture can be taken again and look the same.
const README_SCENARIO = /^readme-(ru|en|uk)$/;
const README_ME = ['oxopoha', 'OXOPOHA'];
const README_PEOPLE = {
  ox: ['twitch', 'OXOPOHA', [B.owner]], mk: ['twitch', 'Macksos', [B.vip]], ice: ['twitch', 'Ice_Finger', [B.mod]],
  jb: ['twitch', 'Jebochka', [B.sub(14)]], il: ['twitch', 'ileacoool', []], va: ['twitch', 'Va0ne', [B.sub(3)]],
  ka: ['kick', 'Kaktoos_', [B.og]], sa: ['kick', 'sasemp_', []], sg: ['kick', 'SoyGameMaestro', [B.gifter]],
  vl: ['youtube', 'Валя в Астрале', [B.member]], se: ['youtube', 'СЕРЁЖА МИЧУРИН', []], ya: ['youtube', 'Ярослав', []],
};
const README_TEXT = {
  ru: { hi: 'Всем привет! Только зашёл, что пропустил? ', tries: '@Ярослав третий заход на босса, пока 0:2', roll: 'ПЕРЕКАТ! ПЕРЕКАТ ДЕЛАЙ!',
    pit: 'он опять в ту же яму ', music: ' музыка на боссе — огонь', build: 'чат, а какой у него билд?', strength: 'через силу, щит вообще не берёт',
    tea: 'Чай заварила, сижу болею ', paid: 'Super Chat · 200,00 ₽', believe: 'да сейчас с первого раза, я верю ', yes: 'ЕСТЬ!!! ', gg: 'GG ',
    nice: 'КРАСАВЧИК ', next: '@OXOPOHA а дальше что, на второго босса?', thanks: 'Чат, вы лучшие. Ещё один босс — и перерыв на чай' },
  en: { hi: 'Hi everyone! Just got here, what did I miss? ', tries: '@Ярослав third try on the boss, 0:2 so far', roll: 'ROLL! JUST ROLL!',
    pit: 'he fell into the same pit again ', music: ' this boss music is fire', build: 'chat, what build is he running?', strength: 'pure strength, he never takes a shield',
    tea: 'Made some tea, cheering for you ', paid: 'Super Chat · $5.00', believe: 'this is the run, I believe ', yes: 'YES!!! ', gg: 'GG ',
    nice: 'WHAT A FIGHT ', next: "@OXOPOHA so what's next, the second boss?", thanks: "Chat, you're the best. One more boss, then a tea break" },
  uk: { hi: 'Всім привіт! Щойно зайшов, що я пропустив? ', tries: '@Ярослав третя спроба на босі, поки 0:2', roll: 'ПЕРЕКАТ! РОБИ ПЕРЕКАТ!',
    pit: 'він знову в ту саму яму ', music: ' музика на босі — вогонь', build: 'чат, а який у нього білд?', strength: 'через силу, щит взагалі не бере',
    tea: 'Заварила чай, сиджу вболіваю ', paid: 'Super Chat · 100,00 ₴', believe: 'та зараз із першого разу, я вірю ', yes: 'Є!!! ', gg: 'GG ',
    nice: 'КРАСЕНЬ ', next: '@OXOPOHA а далі що, на другого боса?', thanks: 'Чат, ви найкращі. Ще один бос — і перерва на чай' },
};
function readmeHistory(say, lang) {
  const T = README_TEXT[say], P = README_PEOPLE;
  const line = (who, parts, extra) => Object.assign(finish({ platform: P[who][0], user: { name: P[who][1], badges: P[who][2] }, parts }), extra);
  const list = [
    line('ya', [t(T.hi), emoji('wave')]),
    line('ka', [t(T.tries)]),
    line('se', [t(T.roll)]),
    line('sa', [t(T.pit), emo('KEKW7'), t(' '), emo('HUH')]),
    line('jb', [emo('CoolCat'), t(T.music)]),
    line('va', [t(T.build)]),
    line('il', [t(T.strength)], { reply: 'Va0ne' }),
    line('vl', [t(T.tea), emoji('heart')], { event: { type: 'superchat', label: T.paid, color: '#ffca28' } }),
    line('mk', [t(T.believe), emo('catAsk')]),
    line('ice', [t(T.yes), emo('PogChamp')]),
    line('sg', [t(T.gg), emo('catClap')]),
    line('ka', [], { event: { type: 'sub', label: tx(lang, 'giftSubs', 5) } }),
    line('se', [t(T.nice), emo('CatTime')]),
    line('ya', [t(T.next)]),
    line('ox', [t(T.thanks)]),
  ];
  // The latest message is a few seconds old; the ones before it came 5 to 15 seconds apart.
  let ts = Date.now() - 4000;
  for (let i = list.length - 1; i >= 0; i--) { list[i].ts = ts; delete list[i].rk; ts -= 5000 + ((i * 7) % 11) * 1000; }
  return list;
}
function readmeStatuses(lang) {
  const L = M[lang], now = Date.now();
  return ['youtube', 'twitch', 'kick'].map(p => ({ key: p + ':oxopoha', platform: p, channel: 'OXOPOHA', state: 'ok', text: L.stOk, updated: now }));
}

// Per scenario: history, deleted ring, featured state and a traffic timer while someone listens.
function scenarioOf(name, lang) {
  if (state.scenarios.has(name)) return state.scenarios.get(name);
  const sc = { name, history: [], deleted: [], featured: { current: null, queue: [], until: 0 }, featuredTimer: null, timer: null, i: 0, statuses: [] };
  const now = Date.now();
  const readme = README_SCENARIO.exec(name);
  if (readme) {
    sc.history = readmeHistory(readme[1], lang);
    sc.statuses = readmeStatuses(lang);
    state.scenarios.set(name, sc);
    return sc;
  }
  if (name !== 'empty') {
    const n = name === 'busy' ? 200 : 40;
    for (let i = 0; i < n; i++) {
      const m = name === 'busy' ? busyMessage(lang, i) : demoMessage(lang, i);
      m.ts = now - (n - i) * (name === 'busy' ? 70 : 2500);
      sc.history.push(m);
    }
    if (name === 'calm') {
      // Two messages hidden from OBS and two removed by moderators (the dock shows them dimmed).
      sc.history[n - 6].hidden = true;
      const spam = ordinary(['twitch', 'spam_bot_9000', []], [t('FREE FOLLOWERS at example.com/free !!!')]);
      spam.ts = now - 9000; spam.spam = 'repeat';
      sc.history.push(spam);
      const del1 = ordinary(['kick', 'rude_guy', []], [t('сообщение, которое удалил модератор')]);
      del1.ts = now - 30000;
      const del2 = ordinary(['twitch', 'banned_troll', []], [t('и это тоже, автора забанили')]);
      del2.ts = now - 20000;
      sc.deleted.push({ msg: del1, reason: { type: 'deleted' } }, { msg: del2, reason: { type: 'ban' } });
      sc.history.sort((a, b) => a.ts - b.ts);
    }
    sc.i = n;
  }
  sc.statuses = statusesFor(configOf(name), lang);
  state.scenarios.set(name, sc);
  return sc;
}

function statusesFor(cfg, lang) {
  const L = M[lang];
  const out = [];
  const now = Date.now();
  for (const y of cfg.youtube) out.push({ key: 'youtube:ch:' + y, platform: 'youtube', channel: 'Стример', state: 'ok', text: L.stYtOne, updated: now,
    streams: [{ id: 'dQw4w9WgXcQ', title: 'Стрим: проходим новую игру', url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ', state: 'ok', text: L.stLive, upcoming: false }] });
  for (const v of cfg.youtubeVideos) out.push({ key: 'youtube:v:' + v, platform: 'youtube', channel: v, state: 'ok', text: L.stOk, updated: now });
  for (const c of cfg.twitch) out.push({ key: 'twitch:' + c, platform: 'twitch', channel: c, state: 'ok', text: L.stOk, updated: now });
  for (const k of cfg.kick) out.push({ key: 'kick:' + k, platform: 'kick', channel: k, state: k === 'some-streamer' ? 'wait' : 'ok', text: k === 'some-streamer' ? L.stWait : L.stOk, updated: now });
  return out;
}

// ---------- event stream ----------
const clients = new Set();
const OBS_KINDS = ['overlay', 'fixed', 'legacy', 'preview'];

function counts() {
  const c = { overlay: 0, fixed: 0, preview: 0, dock: 0, panel: 0, legacy: 0 };
  for (const cl of clients) c[cl.kind] = (c[cl.kind] || 0) + 1;
  return c;
}
function send(cl, event, data) {
  if (cl.res.writableEnded) return;
  cl.res.write('event: ' + event + '\ndata: ' + JSON.stringify(data) + '\n\n');
}
function emit(event, data, filter) { for (const cl of clients) if (!filter || filter(cl)) send(cl, event, data); }
const inScenario = name => cl => cl.scenario === name;

function lookFor(cl) {
  // The README pictures: the "cards" look with larger emotes, unless the address names a style.
  const readme = README_SCENARIO.test(cl.scenario || '');
  const st = (cl.style && findStyle(cl.style)) || (readme && findStyle('cards')) || (cl.view && findStyle(cl.view)) || findStyle(state.defaultStyle) || BUILTIN[0];
  return Object.assign({}, st.look, readme ? { emote: 160 } : null, chatPrefs(), { bots: state.prefs.hiddenUsers, featuredSec: state.prefs.featuredSec, featuredOn: state.prefs.featuredOn });
}
function pushSettingsToOverlays() { for (const cl of clients) if (OBS_KINDS.includes(cl.kind)) send(cl, 'settings', { settings: lookFor(cl) }); }

function pushMessage(sc, m, opts) {
  const o = opts || {};
  if (!o.test) { sc.history.push(m); if (sc.history.length > 200) sc.history.splice(0, sc.history.length - 200); }
  for (const cl of clients) {
    if (cl.scenario !== sc.name) continue;
    if (o.previewOnly && (cl.kind !== 'preview' || (o.pid && cl.pid !== o.pid))) continue;
    if (m.hidden && OBS_KINDS.includes(cl.kind)) continue;
    send(cl, 'msg', m);
  }
}

function startTraffic(sc, lang) {
  if (sc.timer || sc.name === 'empty' || README_SCENARIO.test(sc.name)) return;
  const tick = () => {
    if (![...clients].some(inScenario(sc.name))) { sc.timer = null; return; }
    if (sc.name === 'busy') {
      for (let k = 0; k < 3; k++) pushMessage(sc, busyMessage(lang, sc.i++));
      sc.timer = setTimeout(tick, 200);
      return;
    }
    const i = sc.i++;
    pushMessage(sc, demoMessage(lang, i));
    // Now and then a moderator removes a message, a person is hidden, or a status changes.
    if (i % 17 === 0 && sc.history.length > 5) {
      const victim = sc.history[sc.history.length - 3];
      emit('del', { id: victim.id, reason: { type: 'deleted' } }, inScenario(sc.name));
      sc.deleted.push({ msg: victim, reason: { type: 'deleted' } });
      sc.history = sc.history.filter(m => m !== victim);
    }
    sc.timer = setTimeout(tick, 2000 + Math.random() * 1000);
  };
  sc.timer = setTimeout(tick, sc.name === 'busy' ? 200 : 1500);
}

function featuredPayload(sc) {
  const cur = sc.featured.current ? Object.assign({}, sc.featured.current) : null;
  if (cur) delete cur.hidden;
  return { current: cur, queue: sc.featured.queue.length, until: sc.featured.until };
}
function setFeatured(sc, msg) {
  clearTimeout(sc.featuredTimer);
  sc.featured.current = msg;
  sc.featured.until = msg && state.prefs.featuredSec ? Date.now() + state.prefs.featuredSec * 1000 : 0;
  if (msg && state.prefs.featuredSec) {
    sc.featuredTimer = setTimeout(() => setFeatured(sc, sc.featured.queue.shift() || null), state.prefs.featuredSec * 1000);
  }
  emit('feature', featuredPayload(sc), inScenario(sc.name));
}

function openEvents(req, res, url, ctx) {
  const kindQ = url.searchParams.get('kind');
  const kinds = ['overlay', 'fixed', 'preview', 'dock', 'panel', 'legacy', 'settings'];
  let kind = kinds.includes(kindQ) ? kindQ : url.searchParams.get('preview') === '1' ? 'preview' : 'legacy';
  if (kind === 'settings') kind = 'panel';
  const cl = { res, kind, scenario: ctx.scenario, lang: ctx.lang, pid: (url.searchParams.get('pid') || '').slice(0, 64),
    view: url.searchParams.get('view'), style: url.searchParams.get('style') };
  if (ctx.account && ctx.account !== state.account) { state.account = ctx.account; clearTimeout(state.accountTimer); }
  const sc = scenarioOf(ctx.scenario, ctx.lang);
  res.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8', 'Cache-Control': 'no-cache, no-transform', Connection: 'keep-alive' });
  res.write('retry: 2000\n\n');
  const obs = OBS_KINDS.includes(kind);
  const noHistory = url.searchParams.get('history') === '0';
  let history = noHistory ? [] : sc.history.filter(m => !(obs && m.hidden));
  const init = {
    history, statuses: sc.statuses, settings: lookFor(cl), counts: counts(), filters: state.filters, modlog: [],
    build: BUILD, me: README_SCENARIO.test(sc.name) ? README_ME : ['streamer', 'Стример', 'some-streamer'], featured: featuredPayload(sc),
    app: appInfo(ctx), dock: state.prefs.dock, accounts: accountsFor(),
    styles: { styles: stylesFor(ctx.lang), defaultStyle: state.defaultStyle },
    chatSources: chatsFor(ctx),
  };
  if (kind === 'dock' && !noHistory) {
    init.history = history.concat(sc.deleted.map(d => d.msg)).sort((a, b) => a.ts - b.ts);
    init.deleted = sc.deleted.map(d => ({ id: d.msg.id, reason: d.reason }));
  }
  send(cl, 'init', init);
  clients.add(cl);
  emit('clients', counts());
  startTraffic(sc, ctx.lang);
  log('events +', kind, ctx.scenario, '(' + clients.size + ' open)');
  req.on('close', () => { clients.delete(cl); emit('clients', counts()); log('events -', kind, '(' + clients.size + ' open)'); });
}
setInterval(() => { for (const cl of clients) if (!cl.res.writableEnded) cl.res.write(': ping\n\n'); }, 15000).unref();

// ---------- pictures ----------
const PIC_HOSTS = /^(yt\d?\.ggpht\.com|yt\d?\.googleusercontent\.com|lh\d\.googleusercontent\.com|i\d?\.ytimg\.com|fonts\.gstatic\.com|www\.gstatic\.com|cdn\.7tv\.app|cdn\.betterttv\.net|cdn\.frankerfacez\.com|static-cdn\.jtvnw\.net|files\.kick\.com)$/i;
const esc = s => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
function placeholderSvg(u) {
  const emojiM = /notoemoji\/[\d.]+\/([0-9a-f_]+)\//i.exec(u);
  if (emojiM) {
    const ch = emojiM[1].split('_').map(h => String.fromCodePoint(parseInt(h, 16))).join('');
    return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 72 72" width="72" height="72"><text x="36" y="58" text-anchor="middle" font-size="58" font-family="Segoe UI Emoji,Noto Color Emoji,sans-serif">' + esc(ch) + '</text></svg>';
  }
  if (/badge|=s32/.test(u)) {
    return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="32" height="32"><rect width="16" height="16" rx="4" fill="#2ba640"/><path fill="#fff" d="m8 2.8 1.6 3.3 3.6.5-2.6 2.5.6 3.6L8 11l-3.2 1.7.6-3.6-2.6-2.5 3.6-.5z"/></svg>';
  }
  const name = NAME_BY_URL.get(u) || decodeURIComponent(u.split('/').filter(Boolean).slice(-2, -1)[0] || 'E');
  const hue = Math.abs(hash(name)) % 360;
  const big = /gift|sticker|=w640/.test(u);
  const letters = esc(name.replace(/[^\p{L}\p{N}]/gu, '').slice(0, big ? 4 : 2) || '?');
  return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 56 56" width="112" height="112"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">' +
    '<stop offset="0" stop-color="hsl(' + hue + ',70%,62%)"/><stop offset="1" stop-color="hsl(' + ((hue + 40) % 360) + ',65%,45%)"/></linearGradient></defs>' +
    '<rect x="2" y="2" width="52" height="52" rx="14" fill="url(#g)"/><text x="28" y="' + (big ? 33 : 36) + '" text-anchor="middle" font-family="Segoe UI,Arial,sans-serif" font-weight="800" font-size="' + (big ? 13 : 20) + '" fill="#fff">' + letters + '</text></svg>';
}

// ---------- canned emote search ----------
const SEVENTV = ['peepoHappy', 'catJAM', 'KEKW', 'OMEGALUL', 'Pog', 'monkaS', 'Sadge', 'EZ', 'pepeLaugh', 'widepeepoHappy', 'PepeHands',
  'AYAYA', 'Clap', 'HYPERCLAP', 'LULW', 'POGGERS', '5Head', 'PauseChamp', 'ratJAM', 'modCheck', 'Okayge', 'Wokege', 'BOOBA', 'Aware'].map((name, i) => {
  const id = crypto.createHash('sha1').update(name).digest('hex').slice(0, 24);
  const url = 'https://cdn.7tv.app/emote/' + id + '/2x.webp';
  NAME_BY_URL.set(url, name);
  return { url, name, source: '7tv', id, animated: i % 3 === 1 };
});
const CHANNEL_EMOTES = Object.entries(EMOTES).map(([name, url]) => ({ url, name, source: 'emote' }));

// ---------- tiny zip writer (stored entries) for the backup export ----------
const CRC = new Uint32Array(256).map((_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
const crc32 = buf => { let c = 0xffffffff; for (const b of buf) c = CRC[(c ^ b) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
function zip(files) {
  const locals = [], centrals = [];
  let offset = 0;
  for (const [name, data] of files) {
    const n = Buffer.from(name, 'utf8');
    const crc = crc32(data);
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0); lh.writeUInt16LE(20, 4); lh.writeUInt16LE(0x0800, 6); lh.writeUInt16LE(0, 8);
    lh.writeUInt32LE(crc, 14); lh.writeUInt32LE(data.length, 18); lh.writeUInt32LE(data.length, 22); lh.writeUInt16LE(n.length, 26);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0); ch.writeUInt16LE(20, 4); ch.writeUInt16LE(20, 6); ch.writeUInt16LE(0x0800, 8);
    ch.writeUInt32LE(crc, 16); ch.writeUInt32LE(data.length, 20); ch.writeUInt32LE(data.length, 24); ch.writeUInt16LE(n.length, 28);
    ch.writeUInt32LE(offset, 42);
    locals.push(lh, n, data);
    centrals.push(ch, n);
    offset += 30 + n.length + data.length;
  }
  const cd = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(files.length, 8); end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, end]);
}

// ---------- HTTP helpers ----------
function json(res, code, obj) {
  res.writeHead(code, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
  res.end(JSON.stringify(obj));
}
function readBody(req, max) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let size = 0;
    req.on('data', c => { size += c.length; if (size > max) { reject(new Error('too big')); req.destroy(); } else chunks.push(c); });
    req.on('end', () => resolve(Buffer.concat(chunks)));
    req.on('error', reject);
  });
}
async function readJson(req) {
  const b = await readBody(req, 2000000);
  const s = b.toString('utf8');
  return s.trim() ? JSON.parse(s) : {};
}
const list = v => (Array.isArray(v) ? v : typeof v === 'string' ? v.split(/[\n,]+/) : []).map(x => (typeof x === 'string' || typeof x === 'number' ? String(x) : '').trim()).filter(Boolean).slice(0, 30);
const maskProxy = p => String(p || '').replace(/\/\/([^:@/]+):([^@/]+)@/, '//$1:***@').replace(/^([^:@/]+):([^@/]+)@/, '$1:***@');
function publicConfig(cfg) {
  return { youtube: cfg.youtube, youtubeVideos: cfg.youtubeVideos, twitch: cfg.twitch, kick: cfg.kick, proxy: maskProxy(cfg.proxy),
    port: PORT, version: VERSION, seventvSet: cfg.seventvSet, seventvYoutube: cfg.seventvYoutube };
}
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8', '.json': 'application/json; charset=utf-8', '.svg': 'image/svg+xml', '.png': 'image/png',
  '.jpg': 'image/jpeg', '.gif': 'image/gif', '.webp': 'image/webp', '.ico': 'image/x-icon', '.md': 'text/plain; charset=utf-8' };
const PAGES = { '/overlay': 'overlay.html', '/dock': 'dock.html', '/settings': 'settings.html', '/styleguide': 'dev/styleguide.html' };

function serveStatic(req, res, url, ctx) {
  let rel = PAGES[url.pathname] || decodeURIComponent(url.pathname).replace(/^\/+/, '');
  if (!rel) return serveIndex(res);
  const file = path.resolve(WEB, rel);
  if (!file.startsWith(WEB + path.sep)) { res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' }); return res.end('Not found'); }
  fs.readFile(file, (err, data) => {
    if (err) { res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' }); return res.end('Not found: ' + rel); }
    const ext = path.extname(file).toLowerCase();
    if (ext === '.html') {
      const meta = '<head>\n<meta name="build" content="' + BUILD + '">\n<meta name="lang" content="' + ctx.lang + '">';
      data = Buffer.from(data.toString('utf8').replace('<head>', meta), 'utf8');
    }
    res.writeHead(200, { 'Content-Type': MIME[ext] || 'application/octet-stream', 'Cache-Control': 'no-cache' });
    res.end(data);
  });
}

function serveIndex(res) {
  const link = (href, text) => '<li><a href="' + href + '">' + esc(text) + '</a></li>';
  const html = '<!doctype html><meta charset="utf-8"><title>Stream Chat mock</title>' +
    '<style>body{font:14px/1.6 system-ui,sans-serif;margin:32px;background:#15171c;color:#e9ecf2}a{color:#7aa2ff}code{color:#9aa2b1}</style>' +
    '<h1>Stream Chat mock engine</h1><ul>' +
    link('/dock', '/dock') + link('/dock?scenario=busy', '/dock?scenario=busy') + link('/dock?scenario=empty&account=out', '/dock?scenario=empty&account=out') +
    link('/settings', '/settings') + link('/settings?lang=en&theme=light', '/settings?lang=en&theme=light') +
    link('/overlay', '/overlay') + link('/overlay?style=cards', '/overlay?style=cards') + link('/dock?offline=1', '/dock?offline=1') +
    link('/dev/styleguide.html', 'style guide') + link('/dev/styleguide.html?lang=en&theme=light', 'style guide (en, light)') +
    '</ul><p><code>?lang=ru|en ?theme=light ?scenario=calm|busy|empty ?account=out|pending|in ?offline=1 ?fail=1 ?host=standalone ?firstrun=1</code></p>';
  res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' });
  res.end(html);
}

// ---------- API ----------
async function api(req, res, url, ctx) {
  const p = url.pathname;
  const L = M[ctx.lang];
  const sc = scenarioOf(ctx.scenario, ctx.lang);
  const cfg = configOf(ctx.scenario);
  const GET = req.method === 'GET', POST = req.method === 'POST';
  const ok = (extra) => json(res, 200, Object.assign({ ok: true }, extra));
  const fail = error => json(res, 200, { ok: false, error });
  if (POST && ctx.fail && p.startsWith('/api/')) { await readBody(req, 50000000).catch(() => null); return fail(L.fail); }

  // --- app, prefs ---
  if (p === '/api/app' && GET) {
    return json(res, 200, Object.assign(appInfo(ctx), { build: BUILD, langSetting: state.langSetting, port: PORT, counts: counts() }));
  }
  if (p === '/api/app' && POST) {
    const b = await readJson(req);
    const change = {};
    if (['auto', 'ru', 'en'].includes(b.lang) && b.lang !== state.langSetting) {
      state.langSetting = b.lang;
      change.lang = b.lang === 'auto' ? DEFAULT_LANG : b.lang;
    }
    if (b.firstRunDone === true) { state.firstRunDone = true; change.firstRun = false; }
    if (Object.keys(change).length) emit('app', change);
    return ok({ lang: state.langSetting === 'auto' ? DEFAULT_LANG : state.langSetting });
  }
  if (p === '/api/prefs' && GET) { chatPrefs(); return json(res, 200, state.prefs); }
  if (p === '/api/prefs' && POST) {
    const b = await readJson(req);
    let look = false, dock = false;
    if (b.hiddenUsers !== undefined) { state.prefs.hiddenUsers = String(b.hiddenUsers).slice(0, 1000); look = true; }
    if (b.featuredSec !== undefined) {
      const n = Number(b.featuredSec);
      if (Number.isFinite(n)) { state.prefs.featuredSec = Math.round(Math.min(600, Math.max(0, n))); look = true; }
    }
    if (typeof b.featuredOn === 'boolean') { state.prefs.featuredOn = b.featuredOn; look = true; }
    if (b.chat && typeof b.chat === 'object' && !Array.isArray(b.chat)) {
      const merged = sanitizeLook(Object.assign({}, chatPrefs(), b.chat), chatPrefs());
      state.prefs.chat = Object.fromEntries(SCHEMA.filter(f => f.group === 'chat').map(f => [f.key, merged[f.key]]));
      look = true;
    }
    if (b.dock && typeof b.dock === 'object' && !Array.isArray(b.dock)) {
      const next = Object.assign({}, state.prefs.dock);
      for (const [k, v] of Object.entries(b.dock)) {
        if (!/^[a-z][A-Za-z0-9]{0,23}$/.test(k)) continue;
        if (typeof v === 'boolean' || (typeof v === 'number' && Number.isFinite(v)) || (typeof v === 'string' && v.length <= 200)) next[k] = v;
      }
      if (Object.keys(next).length <= 40) { state.prefs.dock = next; dock = true; }
    }
    if (look) pushSettingsToOverlays();
    if (dock) emit('dock', { dock: state.prefs.dock, origin: b.origin });
    return ok({ prefs: state.prefs });
  }

  // --- styles ---
  if (p === '/api/styles' && GET) return json(res, 200, { styles: stylesFor(ctx.lang), defaultStyle: state.defaultStyle, schema: SCHEMA });
  if (p === '/api/overlay' && GET) return json(res, 200, { settings: findStyle(state.defaultStyle).look });
  if (p === '/api/styles' && POST) {
    const b = await readJson(req);
    const after = () => {
      for (const cl of clients) if (cl.kind === 'dock' || cl.kind === 'panel') send(cl, 'styles', { styles: stylesFor(cl.lang), defaultStyle: state.defaultStyle, origin: b.origin });
      pushSettingsToOverlays();
    };
    if (b.save) {
      const name = String(b.save.name || '').trim();
      if (!name || [...name].length > 40) return fail(L.styleName);
      const existing = state.userStyles.find(s => s.id === b.save.id);
      if (existing) {
        existing.name = name;
        existing.look = sanitizeLook(b.save.look, existing.look);
        after();
        return ok({ style: Object.assign({ builtin: false }, existing) });
      }
      if (state.userStyles.length >= 50) return fail(L.styleLimit);
      const base = (b.save.id && findStyle(b.save.id)) || findStyle(state.defaultStyle);
      const st = { id: 'u_' + crypto.randomBytes(4).toString('hex'), name, look: sanitizeLook(b.save.look, base.look) };
      state.userStyles.push(st);
      after();
      return ok({ style: Object.assign({ builtin: false }, st) });
    }
    if (b.remove !== undefined) {
      if (BUILTIN.some(s => s.id === b.remove)) return fail(L.styleBuiltin);
      const i = state.userStyles.findIndex(s => s.id === b.remove);
      if (i < 0) return fail(L.styleUnknown);
      state.userStyles.splice(i, 1);
      if (state.defaultStyle === b.remove) state.defaultStyle = 'classic';
      after();
      return ok();
    }
    if (b.defaultStyle !== undefined) {
      if (!findStyle(b.defaultStyle)) return fail(L.styleUnknown);
      state.defaultStyle = b.defaultStyle;
      after();
      return ok();
    }
    return json(res, 400, { ok: false, error: 'save, remove or defaultStyle expected' });
  }

  // --- config, filters ---
  if (p === '/api/config' && GET) return json(res, 200, publicConfig(cfg));
  if (p === '/api/config' && POST) {
    const b = await readJson(req);
    const next = Object.assign({}, cfg, { youtube: list(b.youtube), youtubeVideos: list(b.youtubeVideos), twitch: list(b.twitch), kick: list(b.kick) });
    if (typeof b.proxy === 'string') {
      const pr = b.proxy.trim();
      if (pr.includes('***')) { /* the masked value came back: keep the stored one */ }
      else if (pr && !/^((https?|socks5h?):\/\/)?([^\s:@/]+(:[^\s@/]*)?@)?[\w.-]+:\d{1,5}\/?$/i.test(pr)) return fail(L.badProxy);
      else next.proxy = pr;
    }
    if (typeof b.seventvSet === 'string') next.seventvSet = b.seventvSet.replace(/[\u0000-\u001f]/g, '').trim().slice(0, 300);
    if (b.seventvYoutube !== undefined) next.seventvYoutube = !(b.seventvYoutube === false || b.seventvYoutube === 0 || b.seventvYoutube === '0' || b.seventvYoutube === 'false');
    state.configs.set(ctx.scenario, next);
    // Statuses: drop removed channels, show new ones connecting, then connected.
    const fresh = statusesFor(next, ctx.lang);
    for (const s of sc.statuses) if (!fresh.some(f => f.key === s.key)) emit('status-drop', { key: s.key }, inScenario(sc.name));
    sc.statuses = fresh;
    for (const s of fresh) emit('status', Object.assign({}, s, { state: 'connecting', text: L.stConn }), inScenario(sc.name));
    setTimeout(() => { for (const s of sc.statuses) emit('status', s, inScenario(sc.name)); }, 1200);
    return ok({ restarting: false, checkingRoute: false, config: publicConfig(next) });
  }
  if (p === '/api/filters' && GET) return json(res, 200, { filters: state.filters, defaults: FILTERS_DEFAULTS });
  if (p === '/api/filters' && POST) {
    const b = await readJson(req);
    state.filters = mergeFiltersV2(state.filters, b.filters, b.ruleOps);
    emit('filters', { filters: state.filters, origin: b.origin });
    return ok({ filters: state.filters });
  }

  // --- chat actions ---
  if (p === '/api/refresh' && POST) {
    await readBody(req, 200000);
    for (const s of sc.statuses) emit('status', Object.assign({}, s, { state: 'connecting', text: L.stConn, updated: Date.now() }), inScenario(sc.name));
    setTimeout(() => { for (const s of sc.statuses) emit('status', Object.assign({}, s, { updated: Date.now() }), inScenario(sc.name)); }, 1500);
    return ok();
  }
  if (p === '/api/clear' && POST) {
    await readBody(req, 200000);
    sc.history = [];
    sc.deleted = [];
    sc.featured = { current: null, queue: [], until: 0 };
    emit('clear-all', { at: Date.now() }, inScenario(sc.name));
    return ok();
  }
  if (p === '/api/test' && POST) {
    const b = await readJson(req);
    const msgs = testdataMod ? testdataMod.testMessages() : [eventMessage('superchat', ctx.lang), ordinary()].map(m => Object.assign(m, { test: true, channel: 'test' }));
    if (b.preview) {
      if (testdataMod) msgs.push(Object.assign(testdataMod.filtersDemoMessage(), { id: 'demo:filters:' + Date.now() }));
      msgs.forEach(m => pushMessage(sc, m, { test: true, previewOnly: true, pid: b.pid }));
      return ok({ previews: [...clients].filter(c => c.kind === 'preview').length });
    }
    msgs.forEach((m, i) => setTimeout(() => pushMessage(sc, Object.assign(m, { ts: Date.now() }), { test: true }), i * 450));
    return ok();
  }
  if (p === '/api/hide' && POST) {
    const b = await readJson(req);
    const hidden = !b.undo;
    if (b.id) {
      const m = sc.history.find(x => x.id === b.id);
      if (!m) return fail(L.gone);
      if (hidden) m.hidden = true; else delete m.hidden;
      emit('hide', { id: b.id, hidden }, inScenario(sc.name));
      return ok({ id: b.id, hidden, count: 1 });
    }
    const sel = { platform: b.platform, scope: b.scope === 'forever' ? 'forever' : 'session' };
    if (b.userId) sel.userId = String(b.userId).slice(0, 120);
    if (b.name) sel.name = String(b.name).slice(0, 100);
    let count = 0;
    for (const m of sc.history) {
      if (m.platform === b.platform && ((sel.userId && m.user.id === sel.userId) || (sel.name && m.user.name === sel.name))) {
        if (hidden) m.hidden = true; else delete m.hidden;
        count++;
      }
    }
    if (sel.scope === 'forever' && sel.name) {
      const names = state.prefs.hiddenUsers.split(',').map(s => s.trim()).filter(Boolean);
      const low = sel.name.replace(/^@/, '').toLowerCase();
      const next = hidden ? [...new Set([...names, low])] : names.filter(n => n !== low);
      state.prefs.hiddenUsers = next.join(',').slice(0, 1000);
      pushSettingsToOverlays();
    }
    emit('hide', Object.assign({}, sel, { hidden }), inScenario(sc.name));
    return ok(Object.assign({}, sel, { hidden, count }));
  }
  if (p === '/api/feature' && POST) {
    const b = await readJson(req);
    if (b.clear) setFeatured(sc, null);
    else if (b.next) setFeatured(sc, sc.featured.queue.shift() || null);
    else {
      const look = findStyle(state.defaultStyle).look;
      if (look.featured === 'off') return json(res, 200, { ok: false, error: L.featuredOff, featured: featuredPayload(sc) });
      const m = sc.history.find(x => x.id === b.id);
      if (!m) return json(res, 200, { ok: false, error: L.gone, featured: featuredPayload(sc) });
      if (b.queue && sc.featured.current) {
        if (sc.featured.queue.length >= 20) return json(res, 200, { ok: false, error: L.queueFull, featured: featuredPayload(sc) });
        sc.featured.queue.push(m);
        emit('feature', featuredPayload(sc), inScenario(sc.name));
        return json(res, 200, { ok: true, queued: true, featured: featuredPayload(sc) });
      }
      setFeatured(sc, m);
    }
    return json(res, 200, { ok: true, featured: featuredPayload(sc) });
  }

  // --- accounts, acting in chat ---
  if (p === '/api/accounts' && GET) return json(res, 200, accountsFor());
  if (p === '/api/accounts/twitch/login' && POST) {
    await readBody(req, 200000);
    state.account = 'pending';
    emit('accounts', accountsFor());
    clearTimeout(state.accountTimer);
    state.accountTimer = setTimeout(() => { state.account = 'in'; emit('accounts', accountsFor()); log('account: signed in (simulated)'); }, 8000);
    return ok({ pending: accountsFor().twitch.pending });
  }
  if (p === '/api/accounts/twitch/logout' && POST) {
    await readBody(req, 200000);
    clearTimeout(state.accountTimer);
    state.account = 'out';
    emit('accounts', accountsFor());
    return ok();
  }
  if (p === '/api/chat/send' && POST) {
    const b = await readJson(req);
    if (b.platform !== 'twitch') return fail(L.onlyTwitch);
    if (state.account !== 'in') return fail(L.noAccount);
    const ch = accountsFor().twitch.channels[b.channel];
    if (!ch || !ch.send) return fail(L.noSend);
    const text = String(b.text || '').trim();
    if (!text) return fail(L.empty);
    if ([...text].length > 500) return fail(L.tooLong);
    const replyTo = b.replyTo ? sc.history.find(m => m.id === b.replyTo) : null;
    const m = finish({ platform: 'twitch', channel: b.channel, user: { id: '10000001', name: 'Streamer', color: '#5b8cff', badges: [B.owner] }, parts: [t(text)] });
    if (replyTo) m.reply = replyTo.user.name.replace(/^@/, '');
    setTimeout(() => pushMessage(sc, m), 250);
    return ok();
  }
  if (p === '/api/chat/mod' && POST) {
    const b = await readJson(req);
    if (b.platform !== 'twitch') return fail(L.onlyTwitch);
    if (state.account !== 'in') return fail(L.noAccount);
    const ch = accountsFor().twitch.channels[b.channel];
    if (!ch || !ch.moderate) return fail(L.noMod);
    const where = inScenario(sc.name);
    if (b.action === 'delete') {
      const m = sc.history.find(x => x.id === b.id);
      if (!m) return fail(L.gone);
      sc.deleted.push({ msg: m, reason: { type: 'deleted' } });
      emit('del', { id: b.id, reason: { type: 'deleted' } }, where);
    } else if (b.action === 'timeout' || b.action === 'ban') {
      const seconds = Math.min(1209600, Math.max(1, Number(b.seconds) || 600));
      const reason = b.action === 'ban' ? { type: 'ban' } : { type: 'timeout', minutes: Math.ceil(seconds / 60) };
      emit('del', { platform: 'twitch', channel: b.channel, userId: b.userId, reason }, where);
    } else if (b.action !== 'unban') return json(res, 400, { ok: false, error: 'unknown action' });
    log('mod', b.action, b.channel, b.userName || b.userId || b.id);
    return ok();
  }

  // --- emotes, uploads ---
  if (p === '/api/7tv/search' && GET) {
    const q = (url.searchParams.get('q') || '').trim().toLowerCase().slice(0, 100);
    const limit = Math.min(48, Math.max(1, parseInt(url.searchParams.get('limit'), 10) || 24));
    await new Promise(r => setTimeout(r, 350));
    return ok({ items: SEVENTV.filter(e => !q || e.name.toLowerCase().includes(q)).slice(0, limit) });
  }
  if (p === '/api/7tv/emote' && GET) {
    const q = url.searchParams.get('q') || '';
    const m = /(?:emotes\/)?([0-9a-z]{24,26})\b/i.exec(q);
    const hit = m && (SEVENTV.find(e => e.id === m[1]) || SEVENTV[1]);
    if (!hit) return fail(L.no7tv);
    return ok({ image: { url: hit.url, name: hit.name, source: '7tv', id: hit.id }, animated: hit.animated });
  }
  if (p === '/api/emotes' && GET) {
    const q = (url.searchParams.get('q') || '').trim().toLowerCase();
    const limit = Math.min(120, Math.max(1, parseInt(url.searchParams.get('limit'), 10) || 60));
    return ok({ items: CHANNEL_EMOTES.filter(e => !q || e.name.toLowerCase().includes(q)).slice(0, limit) });
  }
  if (p === '/api/upload' && POST) {
    let buf;
    try { buf = await readBody(req, 5 * 1024 * 1024); } catch { return fail(L.tooBig); }
    const sig = buf.subarray(0, 12);
    const ext = sig[0] === 0x89 && sig[1] === 0x50 ? 'png' : sig[0] === 0xff && sig[1] === 0xd8 ? 'jpg'
      : sig.toString('latin1', 0, 3) === 'GIF' ? 'gif' : sig.toString('latin1', 0, 4) === 'RIFF' && sig.toString('latin1', 8, 12) === 'WEBP' ? 'webp' : '';
    if (!ext) return fail(L.badImage);
    const id = crypto.createHash('sha1').update(buf).digest('hex').slice(0, 16) + '.' + ext;
    state.uploads.set(id, buf);
    const name = (url.searchParams.get('name') || 'image').replace(/[\u0000-\u001f]/g, ' ').slice(0, 60);
    return ok({ image: { url: '/img/' + id, name, source: 'upload' } });
  }

  // --- backups, diagnostics ---
  if (p === '/api/backup' && GET) return json(res, 200, []);
  if (p === '/api/backup/restore' && POST) { await readBody(req, 200000); return ok({ part: 'filters', at: new Date().toLocaleString(ctx.lang), filters: state.filters }); }
  if (p === '/api/backup/export' && (GET || POST)) {
    const stamp = new Date().toISOString().slice(0, 16).replace(/[-:T]/g, '');
    const conf = Object.assign({}, cfg, { proxy: cfg.proxy.includes('@') ? '' : cfg.proxy, filters: state.filters, prefs: state.prefs,
      styles: state.userStyles, defaultStyle: state.defaultStyle });
    const body = zip([['config.json', Buffer.from(JSON.stringify(conf, null, 2) + '\n', 'utf8')]]);
    res.writeHead(200, { 'Content-Type': 'application/zip', 'Content-Disposition': 'attachment; filename="stream-chat-settings-' + stamp + '.zip"', 'Cache-Control': 'no-store' });
    return res.end(body);
  }
  if (p === '/api/backup/import' && POST) {
    const buf = await readBody(req, 300 * 1024 * 1024);
    if (buf.length < 22 || buf.readUInt32LE(0) !== 0x04034b50) return fail(L.badZip);
    log('backup import:', buf.length, 'bytes (not applied by the mock)');
    return ok({ images: 0 });
  }
  if (p === '/api/report' && POST) {
    await readBody(req, 200000);
    const file = 'C:\\Users\\Streamer\\AppData\\Roaming\\obs-studio\\plugin_config\\obs-stream-chat\\reports\\stream-chat-report-' + Date.now() + '.txt';
    log('report written (pretend):', file);
    return ok({ file });
  }
  if (p === '/api/report' && GET) {
    res.writeHead(200, { 'Content-Type': 'text/plain; charset=utf-8', 'Content-Disposition': 'attachment; filename="stream-chat-report.txt"' });
    return res.end('Stream Chat ' + VERSION + ' (mock)\r\nThis is a pretend diagnostic report.\r\n');
  }
  if ((p === '/api/client-report' || p === '/api/rawlog') && POST) { await readBody(req, 200000); return ok({ on: false }); }

  // --- chat sources ---
  if (p === '/api/chat-sources' && GET) return ok({ sources: chatsFor(ctx), defaultStyle: state.defaultStyle });
  if (p === '/api/chat-sources' && POST) {
    const b = await readJson(req);
    const list = chatsFor(ctx);
    const known = id => !id || findStyle(id);
    if (b.all === true) {
      if (!b.style || !findStyle(b.style)) return fail(L.styleUnknown);
      state.defaultStyle = b.style;
      for (const src of list) src.style = '';
      for (const cl of clients) if (cl.kind === 'dock' || cl.kind === 'panel') send(cl, 'styles', { styles: stylesFor(cl.lang), defaultStyle: state.defaultStyle });
    } else {
      const src = list.find(x => x.id === b.id);
      if (!src) return fail(L.styleUnknown);
      if (typeof b.style === 'string') { if (!known(b.style)) return fail(L.styleUnknown); src.style = b.style; }
      const side = v => Math.min(8192, Math.max(100, Math.round(Number(v))));
      if (b.width !== undefined) src.width = side(b.width);
      if (b.height !== undefined) src.height = side(b.height);
      if (b.zoom !== undefined) src.zoom = Math.min(300, Math.max(50, Math.round(Number(b.zoom)) || 100));
      if (['all', 'chat', 'cards'].includes(b.parts)) src.parts = b.parts;
    }
    emit('sources', { sources: list });
    log('host: chat sources changed');
    return ok({ sources: list, defaultStyle: state.defaultStyle });
  }

  // --- host actions ---
  if (p === '/api/host/open' && POST) {
    const b = await readJson(req);
    if (!['data', 'logs', 'reports', 'help', 'releases', 'twitch-activate'].includes(b.what)) return fail(L.badWhat);
    log('host: open', b.what);
    return ok();
  }
  if (p === '/api/host/add-source' && POST) {
    await readBody(req, 200000);
    if (ctx.standalone) return fail(L.noAddSource);
    state.sources++;
    emit('app', { sources: state.sources });
    log('host: add source (now ' + state.sources + ')');
    return ok();
  }
  // the chat window on top of the screen: not offered by the mock
  if (p === '/api/desk') { if (POST) await readBody(req, 200000); return ok({ available: false, running: false, edit: false, zoom: 100 }); }
  if (p === '/api/host/show-dock' && POST) { await readBody(req, 200000); log('host: show dock'); return ok(); }

  json(res, 404, { ok: false, error: 'Not found' });
}

// ---------- server ----------
const ALLOWED_HOSTS = ['127.0.0.1:' + PORT, 'localhost:' + PORT];
async function handle(req, res) {
  const url = new URL(req.url, 'http://127.0.0.1:' + PORT);
  const ctx = ctxOf(req, url);
  const host = String(req.headers.host || '').toLowerCase();
  if (!ALLOWED_HOSTS.includes(host)) return json(res, 403, { ok: false, error: M[ctx.lang].forbidden });
  const engine = url.pathname === '/events' || url.pathname.startsWith('/api/') || url.pathname === '/pic' || url.pathname.startsWith('/img/');
  if (engine && ctx.offline) { req.socket.destroy(); return; }
  if (req.method === 'POST') {
    const ct = String(req.headers['content-type'] || '').split(';')[0].trim().toLowerCase();
    const okType = ct === 'application/json' ||
      (url.pathname === '/api/upload' && ct.startsWith('image/')) ||
      (url.pathname === '/api/backup/import' && (ct === 'application/zip' || ct === 'application/x-zip-compressed'));
    const origin = req.headers.origin;
    if (!okType || (origin && !ALLOWED_HOSTS.map(h => 'http://' + h).includes(origin))) {
      return json(res, 403, { ok: false, error: M[ctx.lang].forbidden });
    }
  } else if (req.method !== 'GET') {
    res.writeHead(404); return res.end();
  }
  if (url.pathname === '/favicon.ico') { res.writeHead(204); return res.end(); }
  if (url.pathname === '/events') return openEvents(req, res, url, ctx);
  if (url.pathname === '/pic') {
    const u = url.searchParams.get('u') || '';
    let h = '';
    try { h = /^https:\/\//i.test(u) ? new URL(u).hostname : ''; } catch { /* bad */ }
    if (!PIC_HOSTS.test(h)) { res.writeHead(400); return res.end(); }
    if (REAL_PICS && !/fixture/.test(u)) { res.writeHead(302, { Location: u }); return res.end(); }
    res.writeHead(200, { 'Content-Type': 'image/svg+xml', 'Cache-Control': 'max-age=3600', 'X-Content-Type-Options': 'nosniff' });
    return res.end(placeholderSvg(u));
  }
  const img = /^\/img\/([0-9a-f]{16}\.(png|jpg|gif|webp))$/.exec(url.pathname);
  if (img) {
    const buf = state.uploads.get(img[1]);
    if (!buf) { res.writeHead(404); return res.end(); }
    res.writeHead(200, { 'Content-Type': MIME['.' + img[2]], 'Cache-Control': 'max-age=86400', 'X-Content-Type-Options': 'nosniff' });
    return res.end(buf);
  }
  if (url.pathname.startsWith('/api/')) {
    try { return await api(req, res, url, ctx); } catch (e) { return json(res, 400, { ok: false, error: e.message }); }
  }
  return serveStatic(req, res, url, ctx);
}

const servers = [];
function listen(hostname) {
  return new Promise(resolve => {
    const s = http.createServer((req, res) => { handle(req, res).catch(e => { try { json(res, 500, { ok: false, error: e.message }); } catch { /* gone */ } }); });
    s.on('error', e => { if (hostname === '127.0.0.1') { console.error('Cannot listen on ' + hostname + ':' + PORT + ': ' + e.message); process.exit(1); } resolve(null); });
    s.listen(PORT, hostname, () => { servers.push(s); resolve(s); });
  });
}
await listen('127.0.0.1');
await listen('::1'); // so that "localhost" (the second host name used for pictures) answers quickly
console.log('Stream Chat mock engine listening on http://127.0.0.1:' + PORT + '/  (lang ' + DEFAULT_LANG + ', scenario ' + DEFAULT_SCENARIO + ')');
console.log('Pages: /dock  /settings  /overlay  /dev/styleguide.html    Stop: Ctrl+C');

let stopping = false;
function shutdown(why) {
  if (stopping) return;
  stopping = true;
  log('stopping (' + why + ')');
  for (const cl of clients) { try { cl.res.end(); } catch { /* gone */ } }
  for (const s of servers) { s.close(); if (s.closeAllConnections) s.closeAllConnections(); }
  setTimeout(() => process.exit(0), 300).unref();
}
process.on('SIGINT', () => shutdown('Ctrl+C'));
process.on('SIGTERM', () => shutdown('SIGTERM'));
process.on('SIGBREAK', () => shutdown('Ctrl+Break'));
if (!flag('--ignore-stdin')) {
  process.stdin.on('end', () => shutdown('stdin closed'));
  process.stdin.on('close', () => shutdown('stdin closed'));
  process.stdin.on('error', () => shutdown('stdin error'));
  process.stdin.resume();
}
