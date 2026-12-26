#!/usr/bin/env node
// Mock engine for developing the pages in web/ without OBS (Node 24, no dependencies).
// Serves web/ with the <meta name="build"> and <meta name="lang"> tags injected and fakes the API
// of the engine in memory. Never used by the product.
//
//   node web/dev/mock-server.mjs [--port 8100] [--lang ru|en] [--scenario calm|busy|stream|empty]
//                                [--real-pics] [--ignore-stdin] [--quiet] [--engine 4985]
//
// --engine: the port of a real one, which answers what the mock cannot: the chat as the program draws it (/stage),
// pictures of styles and the list of all settings of a style.
//
// Page URL switches (read from the page address, so they also apply to its API calls):
//   ?lang=ru|en             page language                ?theme=light      host.dark = false
//   ?scenario=readme-ru|readme-en|readme-uk  the still chat of the README pictures (see README.md here)
//   ?scenario=calm|busy|empty  demo traffic              ?account=out|pending|in   Twitch account
//   ?scenario=stream        a big channel for hours: 5 messages a second, hundreds of viewers, 120 animated emotes
//   ?offline=1              the engine "cannot be reached" (API and events connections are dropped)
//   ?fail=1                 every POST answers {ok:false, error}
//   ?host=standalone        not inside OBS               ?firstrun=1       first start, no sources
//   ?chats=0|1|2|3          how many chat sources "OBS" has (default 2; the second is selected)
// A WebSocket handshake does not say which page it comes from, so served pages get a small script
// that adds their address to it.
//
// Exits on Ctrl+C or when stdin closes (unless --ignore-stdin).
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import net from 'node:net';
import { fileURLToPath } from 'node:url';
import { mockStyles } from './mock-styles.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WEB = path.resolve(HERE, '..');
const REPO = path.resolve(WEB, '..');

// ---------- arguments ----------
const argv = process.argv.slice(2);
const flag = name => argv.includes(name);
const opt = (name, def) => { const i = argv.indexOf(name); return i >= 0 && argv[i + 1] ? argv[i + 1] : def; };
const PORT = parseInt(opt('--port', '8100'), 10);
const LANGS = ['en', 'ru', 'uk'];
const DEFAULT_LANG = LANGS.includes(opt('--lang', '')) ? opt('--lang') : 'ru';
const SCENARIOS = ['calm', 'busy', 'stream', 'empty'];
const DEFAULT_SCENARIO = SCENARIOS.includes(opt('--scenario', '')) ? opt('--scenario') : 'calm';
const REAL_PICS = flag('--real-pics');
const QUIET = flag('--quiet');
const ENGINE = parseInt(opt('--engine', '0'), 10);
const VERSION = '2.0.0-dev';
const BUILD = VERSION + '-mock' + Date.now().toString(36);
const log = (...a) => { if (!QUIET) console.log(new Date().toISOString().slice(11, 19), ...a); };

// ---------- the filters, with only as many checks as the pages need (the real ones: crates/rules) ----------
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
  const s = input || {};
  const out = {
    censor: Object.assign({ enabled: false, mode: 'image', image: null, groups: {}, extra: [], whitelist: '' }, s.censor),
    rules: Array.isArray(s.rules) ? s.rules : [],
    commands: Object.assign({ enabled: true, add: '!замена', remove: '!убрать', who: 'mods' }, s.commands),
    antispam: Object.assign({ enabled: false, repeats: 2, window: 60, flood: 0, exemptMods: true, dock: 'dim' }, s.antispam),
    highlight: Object.assign({ enabled: true, words: [], users: [], overlay: false, color: '#FFB020' }, s.highlight),
  };
  Object.assign(out.antispam, cleanAntispamExtra(s.antispam));
  return out;
}
// The sections that were sent, laid over those that are there, then the changes of single rules.
function mergeFiltersV2(current, patch, ruleOps) {
  const next = Object.assign({}, current);
  for (const [key, v] of Object.entries(patch || {})) {
    if (key === 'rules') { if (Array.isArray(v)) next.rules = v; } else if (key in current && v) next[key] = Object.assign({}, current[key], v);
  }
  next.rules = next.rules.slice();
  for (const op of ruleOps || []) {
    const id = op.op === 'remove' ? op.id : op.rule && op.rule.id;
    const at = next.rules.findIndex(r => r.id === id);
    if (op.op === 'remove') { if (at >= 0) next.rules.splice(at, 1); continue; }
    const rule = Object.assign({ enabled: true, by: '', at: Date.now() }, op.rule, { id: id || 'r_' + crypto.randomBytes(6).toString('hex') });
    if (at >= 0) next.rules[at] = rule; else next.rules.push(rule);
  }
  return sanitizeFiltersV2(next);
}
const FILTERS_DEFAULTS = sanitizeFiltersV2({});

// ---------- texts the mock itself answers with ----------
const M = {
  ru: {
    fail: 'Не получилось сохранить. Это проверочная ошибка (?fail=1).',
    forbidden: 'Запрос отклонён: страница открыта не с этого компьютера.',
    noAccount: 'Чтобы писать в чат, войдите в Twitch: Настройки → Каналы.',
    onlyTwitch: 'Писать и модерировать отсюда пока можно только в Twitch.',
    noCommand: 'Нет такой команды:',
    noSend: 'Этому аккаунту нельзя писать в этот канал.',
    noMod: 'У вашего аккаунта нет прав модератора в этом канале.',
    tooLong: 'Сообщение длиннее 500 символов.',
    empty: 'Пустое сообщение.',
    badProxy: 'Не понял адрес прокси. Пример: 127.0.0.1:1080 или socks5://127.0.0.1:1080',
    gone: 'Этого сообщения в чате уже нет',
    featuredOff: 'Показ сообщений на экране выключен в настройках.',
    queueFull: 'Очередь показа заполнена: в ней уже 20 сообщений.',
    styleName: 'Дайте стилю название.',
    styleBuiltin: 'Готовые стили удалить нельзя.',
    styleLimit: 'У вас уже 50 своих стилей. Удалите ненужный.',
    styleUnknown: 'Такого стиля уже нет.',
    styleNew: 'Мой стиль',
    styleFile: 'В этом файле нет стиля Stream Chat.',
    needsEngine: 'Это умеет только настоящая программа: запустите её и добавьте --engine <порт>.',
    badImage: 'Это не картинка PNG, JPG, GIF или WebP.',
    tooBig: 'Картинка больше 5 МБ.',
    badZip: 'Это не файл с настройками Stream Chat.',
    badWhat: 'Не знаю, что открыть.',
    noAddSource: 'Добавить источник можно только в OBS.',
    no7tv: 'Не нашёл такой смайл в 7TV. Вставьте ссылку вида 7tv.app/emotes/…',
    stOk: 'Подключено', stWait: 'Ждёт начала эфира', stConn: 'Подключаюсь…', stLive: 'Идёт эфир',
    stYtOne: 'Нашёл эфир', stErr: 'Канал не найден. Проверьте ссылку.', stBad: 'Нужен @ник или ссылка, а не название канала.', stApp: 'YouTube отвечает медленно, картинки могут грузиться дольше.',
    reward: 'Награда', raid: 'Рейд · {n} зрителей', sub: 'Подписка · {n} мес.', giftSubs: 'Дарит {n} подписок',
    member: 'Новый спонсор', bits: '{n} битов', announce: 'Объявление',
  },
  en: {
    fail: "Couldn't save. This is a test error (?fail=1).",
    forbidden: 'Request refused: the page was not opened from this computer.',
    noAccount: 'Sign in to Twitch to write in chat: Settings → Channels.',
    onlyTwitch: 'Writing and moderating from here works on Twitch only for now.',
    noCommand: 'No such command:',
    noSend: "This account can't write in that channel.",
    noMod: "Your account isn't a moderator in this channel.",
    tooLong: 'The message is longer than 500 characters.',
    empty: 'The message is empty.',
    badProxy: "That proxy address doesn't look right. Example: 127.0.0.1:1080 or socks5://127.0.0.1:1080",
    gone: 'This message is no longer in the chat',
    featuredOff: 'Showing messages on screen is turned off in the settings.',
    queueFull: 'The queue is full: it already holds 20 messages.',
    styleName: 'Give the style a name.',
    styleBuiltin: 'Built-in styles cannot be deleted.',
    styleLimit: 'You already have 50 saved styles. Delete one you no longer use.',
    styleUnknown: 'This style no longer exists.',
    styleNew: 'My style',
    styleFile: 'There is no Stream Chat style in this file.',
    needsEngine: 'Only the real program can do this: start it and add --engine <port>.',
    badImage: 'This is not a PNG, JPG, GIF or WebP picture.',
    tooBig: 'The picture is larger than 5 MB.',
    badZip: "This isn't a Stream Chat settings file.",
    badWhat: "Don't know what to open.",
    noAddSource: 'Sources can only be added inside OBS.',
    no7tv: "Couldn't find that emote on 7TV. Paste a link like 7tv.app/emotes/…",
    stOk: 'Connected', stWait: 'Waiting for the stream to start', stConn: 'Connecting…', stLive: 'Live',
    stYtOne: 'Found the stream', stErr: "Channel not found. Check the link.", stBad: 'Enter the @handle or a link, not the channel title.', stApp: 'YouTube is slow right now; pictures may take longer to load.',
    reward: 'Reward', raid: 'Raid · {n} viewers', sub: 'Subscribed · {n} months', giftSubs: 'Gifted {n} subs',
    member: 'New member', bits: '{n} bits', announce: 'Announcement',
  },
  uk: {
    fail: 'Не вдалося зберегти. Це перевірочна помилка (?fail=1).',
    forbidden: 'Запит відхилено: сторінку відкрито не з цього комп’ютера.',
    noAccount: 'Щоб писати в чат, увійдіть у Twitch: Налаштування → Канали.',
    onlyTwitch: 'Писати й модерувати звідси поки можна лише в Twitch.',
    noCommand: 'Немає такої команди:',
    noSend: 'Цьому акаунту не можна писати в цей канал.',
    noMod: 'Ваш акаунт не має прав модератора в цьому каналі.',
    tooLong: 'Повідомлення довше за 500 символів.',
    empty: 'Порожнє повідомлення.',
    badProxy: 'Не вдалося розібрати адресу проксі. Приклад: 127.0.0.1:1080 або socks5://127.0.0.1:1080',
    gone: 'Цього повідомлення в чаті вже немає',
    featuredOff: 'Показ повідомлень на екрані вимкнено в налаштуваннях.',
    queueFull: 'Черга показу заповнена: у ній уже 20 повідомлень.',
    styleName: 'Дайте стилю назву.',
    styleBuiltin: 'Готові стилі видалити не можна.',
    styleLimit: 'У вас уже 50 своїх стилів. Видаліть непотрібний.',
    styleUnknown: 'Такого стилю вже немає.',
    styleNew: 'Мій стиль',
    styleFile: 'У цьому файлі немає стилю Stream Chat.',
    needsEngine: 'Це вміє лише справжня програма: запустіть її й додайте --engine <порт>.',
    badImage: 'Це не зображення PNG, JPG, GIF або WebP.',
    tooBig: 'Зображення більше за 5 МБ.',
    badZip: 'Це не файл із налаштуваннями Stream Chat.',
    badWhat: 'Невідомо, що відкрити.',
    noAddSource: 'Додати джерело можна лише в OBS.',
    no7tv: 'Такого смайла в 7TV не знайдено. Вставте посилання на зразок 7tv.app/emotes/…',
    stOk: 'Підключено', stWait: 'Чекає на початок ефіру', stConn: 'Підключаюся…', stLive: 'Іде ефір',
    stYtOne: 'Ефір знайдено', stErr: 'Канал не знайдено. Перевірте посилання.', stBad: 'Потрібен @нік або посилання, а не назва каналу.', stApp: 'YouTube відповідає повільно, зображення можуть вантажитися довше.',
    reward: 'Нагорода', raid: 'Рейд · {n} глядачів', sub: 'Підписка · {n} міс.', giftSubs: 'Дарує {n} підписок',
    member: 'Новий спонсор', bits: '{n} бітів', announce: 'Оголошення',
  },
};
const tx = (lang, key, n) => String(M[lang][key]).replace('{n}', n);

// ---------- what all chats on stream have in common (crates/core/src/look.rs) ----------
const EVENTS = ['show', 'plain', 'hide'];
const CHAT = { at: true, nocmd: true, p: 'youtube,twitch,kick', via: 'mark', evPaid: 'show', evSubs: 'show', evRaids: 'show', evOther: 'show' };
function cleanChat(input, base) {
  const out = Object.assign({}, base);
  for (const [k, v] of Object.entries(input || {})) {
    if (typeof CHAT[k] === 'boolean' && typeof v === 'boolean') out[k] = v;
    if (k === 'p' && typeof v === 'string') out.p = ['youtube', 'twitch', 'kick'].filter(x => v.split(',').includes(x)).join(',');
    if (k === 'via' && ['mark', 'plain', 'hide'].includes(v)) out.via = v;
    if (/^ev/.test(k) && k in CHAT && EVENTS.includes(v)) out[k] = v;
  }
  return out;
}

const styles = mockStyles(path.join(REPO, 'crates', 'stage', 'designs'), lang => M[lang]);

// ---------- state ----------
// The chat over the game, as /api/desk tells it. `fresh`: nobody has put the window anywhere yet.
const desk = { running: false, edit: false, zoom: 100, style: '', hidden: true, fresh: true };
const deskState = () => ({ available: true, running: desk.running, edit: desk.edit, zoom: desk.zoom, style: desk.style, hidden: desk.hidden, canHide: true });

const state = {
  langSetting: 'auto',
  firstRunDone: false,
  updateNews: true,
  sources: 1,
  chatSources: [
    { id: '0c1f6a2e-1111-4a5b-9c3d-000000000001', name: 'Stream Chat', scenes: ['Main'], width: 500, height: 1080, style: 'classic', zoom: 100, parts: 'all', selected: false },
    { id: '0c1f6a2e-2222-4a5b-9c3d-000000000002', name: 'Чат для вертикального стрима', scenes: ['Main', 'BRB'], width: 450, height: 700, style: '', zoom: 130, parts: 'all', selected: true },
    { id: '0c1f6a2e-3333-4a5b-9c3d-000000000003', name: 'Stream Chat 3', scenes: [], width: 800, height: 300, style: 'cards', zoom: 100, parts: 'cards', selected: false },
  ],
  prefs: { hiddenUsers: 'nightbot,streamelements,moobot,fossabot,wizebot,botrix,kickbot,streamlabs', featuredSec: 15, featuredOn: true, chat: Object.assign({}, CHAT), dock: {} },
  filters: sanitizeFiltersV2({ highlight: { words: ['стример'], users: [] } }),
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

// ---------- request context: switches come from the page address ----------
function ctxOf(req, url) {
  let ref = null;
  try {
    const page = req.headers.referer || url.searchParams.get('_page');
    if (page) ref = new URL(page).searchParams;
  } catch { /* none */ }
  const pick = name => url.searchParams.get(name) ?? (ref && ref.get(name)) ?? null;
  const lang0 = pick('lang');
  const lang = LANGS.includes(lang0) ? lang0 : state.langSetting !== 'auto' ? state.langSetting : DEFAULT_LANG;
  const sc = pick('scenario');
  return {
    lang,
    scenario: SCENARIOS.includes(sc) || README_SCENARIO.test(sc || '') ? sc : DEFAULT_SCENARIO,
    offline: pick('offline') === '1',
    fail: pick('fail') === '1',
    account: ['out', 'pending', 'in', 'expired'].includes(pick('account')) ? pick('account') : null,
    light: pick('theme') === 'light',
    standalone: pick('host') === 'standalone',
    firstRun: pick('firstrun') === '1',
    twice: pick('twice') === '1',
    chats: /^[0-3]$/.test(pick('chats') || '') ? Number(pick('chats')) : 2,
  };
}

function chatsFor(ctx) {
  if (ctx.standalone || ctx.firstRun) return [];
  if (ctx.twice && !state.apart) state.chatSources[0].doubled = ['Main'];
  return state.chatSources.slice(0, ctx.chats + (state.apart || 0));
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
    update: state.updateNews ? opt('--update', '') || null : null,
    updateNews: state.updateNews,
  };
}

function accountsFor() {
  const s = state.account;
  const tw = { available: true, state: s, channels: {} };
  if (s === 'in') Object.assign(tw, { login: 'streamer', name: 'Streamer', userId: '10000001',
    channels: { [README_ME[0]]: { send: true, moderate: true }, streamer: { send: true, moderate: true }, 'friend_streamer': { send: true, moderate: false } } });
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
  CatTime: 'https://cdn.7tv.app/emote/01HQ5JDRX00000D7GK7EKR9N1Z/2x.webp',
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

// The people of this chat; the last ones are here for what is hard to lay out: a very long name and one that is
// written from right to left.
const PEOPLE = [
  ['twitch', 'OXOPOHA', [B.owner]], ['twitch', 'Macksos', [B.vip, B.sub(26)]], ['twitch', 'Ice_Finger', [B.mod]],
  ['kick', 'Kaktoos_', [B.og]], ['twitch', 'Jebochka', [B.sub(14)]], ['kick', 'Ice_Finger', []],
  ['twitch', 'ileacoool', [B.sub(3), B.founder]], ['kick', 'SoyGameMaestro', [B.gifter, B.mod]], ['twitch', 'Va0ne', []],
  ['youtube', 'Валя в Астрале', [B.member]], ['youtube', 'СЕРЁЖА МИЧУРИН', [B.member, B.verified]], ['youtube', 'Ярослав', []],
  ['twitch', 'очень_длинный_ник_который_никуда_не_помещается_2024', [B.sub(1)]], ['youtube', '@محمد_الأحمد', []],
];
const LINES = [
  () => [t('Привет всем! '), emoji('wave')],
  () => [t('АХАХАХАХХАХАХАХА '), emoji('joy'), emoji('joy')],
  () => [t('@Ice_Finger наоборот, тут надо было прыгать')],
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
  () => [t('@OXOPOHA ты лучший, спасибо за стрим '), emoji('heart')],
  () => [emo('catJAM'), t(' '), emo('catJAM'), t(' музыка огонь')],
  () => [t('PogChamp '), emo('PogChamp')],
  () => [t('first time here, love the stream '), emo('peepoHappy')],
  () => [t('кто-нибудь знает, какая это игра?')],
  () => [t('W')],
  () => [t('lol '), emo('LUL'), t(' '), emo('LUL')],
  () => [t('!замена котик catJAM')],
  () => [emo('HYPERCLAP'), emo('HYPERCLAP'), emo('HYPERCLAP')],
  () => [t('слушай, а настройки графики какие стоят? у меня на такой же видеокарте всё лагает')],
  () => [emo('CatTime'), t(' пора кормить кота')],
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
    case 'superchat': return finish({ platform: 'youtube', user: { name: 'Валя в Астрале', badges: [B.member] },
      parts: [t('Спасибо за стрим! '), emoji('heart')], event: { type: 'superchat', label: 'Super Chat · 500,00 ₽', color: '#ffca28' } });
    case 'sticker': return finish({ platform: 'youtube', user: { name: 'Ярослав', badges: [] },
      parts: [{ t: 'emote', name: 'sticker', url: 'https://www.gstatic.com/youtube/img/pdg/gift/assets/silver_star_v2_320x320.png=w640-h640', big: true }],
      event: { type: 'superchat', label: 'Super Sticker · 99,00 ₽', color: '#1de9b6' } });
    case 'member': return finish({ platform: 'youtube', user: { name: 'СЕРЁЖА МИЧУРИН', badges: [B.member] }, parts: [], event: { type: 'member', label: L.member } });
    case 'sub': return finish({ platform: 'twitch', user: { name: 'Jebochka', badges: [B.sub(12)] },
      parts: [t('год с вами, лучший канал')], event: { type: 'sub', label: tx(lang, 'sub', 12) } });
    case 'gift': return finish({ platform: 'kick', user: { name: 'SoyGameMaestro', badges: [B.gifter] }, parts: [], event: { type: 'sub', label: tx(lang, 'giftSubs', 5) } });
    case 'raid': return finish({ platform: 'kick', user: { name: 'Kaktoos_', badges: [] }, parts: [], event: { type: 'raid', label: tx(lang, 'raid', 42) } });
    case 'reward': return finish({ platform: 'kick', user: { name: 'Ice_Finger', badges: [] }, parts: [t('сыграй на ножах')],
      event: { type: 'reward', label: L.reward + ' · Гидратация', color: '#75FD46' } });
    case 'bits': return finish({ platform: 'twitch', user: { name: 'Va0ne', badges: [B.sub(7)] },
      parts: [t('Cheer100 держи на кофе')], event: { type: 'bits', label: tx(lang, 'bits', 100) } });
    case 'kicks': return finish({ platform: 'kick', user: { name: 'Kaktoos_', badges: [] },
      parts: [t('на новый стул')], event: { type: 'superchat', label: 'Kicks · Rage Quit · 500' } });
    case 'announce': return finish({ platform: 'twitch', user: { name: 'OXOPOHA', badges: [B.owner] },
      parts: [t('Розыгрыш в конце стрима, не уходите')], event: { type: 'announce', label: L.announce } });
  }
  return null;
}
const EVENT_KINDS = ['superchat', 'member', 'sub', 'raid', 'reward', 'bits', 'kicks', 'gift', 'sticker', 'announce'];

function demoMessage(lang, i) {
  if (i % 9 === 4) return eventMessage(EVENT_KINDS[Math.floor(i / 9) % EVENT_KINDS.length], lang);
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
  return ordinary();
}

// The "stream" scenario: what a big channel really sends, for measuring what the pages cost.
const MOVING = Array.from({ length: 120 }, (_, i) => {
  const name = 'move' + (i + 1);
  const url = 'https://cdn.7tv.app/emote/' + crypto.createHash('sha1').update(name).digest('hex').slice(0, 26).toUpperCase() + '/2x.webp';
  NAME_BY_URL.set(url, name);
  return { t: 'emote', name, url };
});
function streamMessage(lang, i) {
  if (i % 60 === 30) return eventMessage(EVENT_KINDS[Math.floor(i / 60) % EVENT_KINDS.length], lang);
  const p = P[i % 3];
  const n = Math.floor(Math.random() * 600);
  const user = { name: (p === 'youtube' ? '@' : '') + 'viewer_' + n, badges: n % 5 === 0 ? [B.sub(n % 30)] : n % 11 === 0 ? [B.mod, B.sub(3)] : n % 7 === 0 && p === 'youtube' ? [B.member] : [] };
  const r = Math.random();
  let parts;
  if (i % 45 === 10) parts = [t('@streamer '), t('привет, ответь на вопрос номер ' + i)];
  else if (r < 0.4) { parts = []; for (let k = 0; k <= Math.floor(Math.random() * 4); k++) parts.push(Object.assign({}, pickOne(MOVING)), t(' ')); }
  else if (r < 0.55) parts = pickOne(REPEATS)();
  else parts = [...pickOne(LINES)(), t(' ' + i)];
  const m = finish({ platform: p, user, parts });
  if (i % 9 === 4) m.reply = 'viewer_' + (n + 1);
  if (i % 25 === 3) m.via = { name: 'partner' + (n % 40), avatar: 'https://yt3.ggpht.com/fixture-partner-' + (n % 40) + '=s48-c-k' };
  return m;
}

// ---------- the chat of the README pictures ----------
// The messages the program itself shows as examples, with the same people (crates/server/src/samples.rs). The chat
// stands still, so a picture can be taken again and look the same.
const README_SCENARIO = /^readme-(ru|en|uk)$/;
const README_ME = ['oxopoha', 'OXOPOHA'];
const SAMPLES = path.join(REPO, 'crates', 'server', 'samples');
const SAMPLE_PEOPLE = {
  'OXOPOHA': ['twitch', '#daa520', B.owner], 'Kaktoos_': ['twitch', '#9acd32'],
  'ileacoool': ['twitch', '#ff69b4'], 'Ice_Finger': ['twitch', '#1e90ff', B.sub(14)], 'Macksos': ['kick', '#ff9d00', B.og],
  'SoyGameMaestro': ['kick', '#ff5d5d'], 'Va0ne': ['kick', '#bc66ff'], 'Jebochka': ['kick', '#93ebe0', B.sub(3)],
  'Валя в Астрале': ['youtube', '', B.member], 'СЕРЁЖА МИЧУРИН': ['youtube', ''], 'Ярослав': ['youtube', ''],
};
function readmeHistory(say) {
  const sample = word => ({ t: 'emote', name: word, url: '/sample/' + word + '.webp' });
  const list = JSON.parse(fs.readFileSync(path.join(SAMPLES, say + '.json'), 'utf8')).chat.map(line => {
    const [platform, color, badge] = SAMPLE_PEOPLE[line.who];
    const parts = (line.says || '').split(/(\bmur[A-Z]\w+)/).filter(Boolean).map(x => (/^mur[A-Z]/.test(x) ? sample(x) : t(x)));
    const m = finish({ platform, user: { name: line.who, color, badges: badge ? [badge.type === 'member' ? { type: 'member', title: badge.title } : badge] : [] }, parts });
    return Object.assign(m, line.answers && { reply: line.answers }, line.event && { event: line.event });
  });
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
  const sc = { name, history: [], kept: [], deleted: [], featured: { current: null, queue: [], until: 0 }, featuredTimer: null, timer: null, i: 0, statuses: [] };
  const now = Date.now();
  const readme = README_SCENARIO.exec(name);
  if (readme) {
    sc.history = readmeHistory(readme[1]);
    sc.statuses = readmeStatuses(lang);
    state.scenarios.set(name, sc);
    return sc;
  }
  if (name !== 'empty') {
    const n = name === 'busy' ? 200 : 40;
    const make = { busy: busyMessage, stream: streamMessage, calm: demoMessage }[name];
    const step = name === 'busy' ? 70 : name === 'stream' ? 200 : 2500;
    for (let i = 0; i < n; i++) {
      const m = make(lang, i);
      m.ts = now - (n - i) * step;
      sc.history.push(m);
    }
    // Older than the history: what a streamer must not miss.
    if (name === 'calm') {
      sc.kept = [
        ordinary(['twitch', 'early_bird', []], [t('@streamer когда розыгрыш?')]),
        eventMessage('superchat', lang),
        eventMessage('raid', lang),
        ordinary(['youtube', '@old_friend', [B.member]], [t('Стример, передай привет Оле')]),
      ];
      sc.kept.forEach((m, i) => { m.ts = now - 3600000 + i * 300000; });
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
  // An entry with a space is no channel, on any platform.
  const bad = (p, name) => { if (/\s/.test(name)) out.push({ key: 'bad:' + p + ':' + name, platform: p, channel: name, state: 'error', text: L.stErr, detail: L.stBad, updated: now }); return /\s/.test(name); };
  for (const y of cfg.youtube) if (!bad('youtube', y)) out.push({ key: 'youtube:ch:' + y, platform: 'youtube', channel: lang === 'en' ? 'Streamer' : 'Стример', state: 'ok', text: L.stYtOne, updated: now,
    streams: [{ id: 'dQw4w9WgXcQ', title: { en: 'A first look at the new game', uk: 'Стрім: проходимо нову гру' }[lang] || 'Стрим: проходим новую игру', url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ', state: 'ok', text: L.stLive, upcoming: false }] });
  for (const v of cfg.youtubeVideos) out.push({ key: 'youtube:v:' + v, platform: 'youtube', channel: v, state: 'ok', text: L.stOk, updated: now });
  for (const c of cfg.twitch) if (!bad('twitch', c)) out.push({ key: 'twitch:' + c, platform: 'twitch', channel: c, state: 'ok', text: L.stOk, updated: now });
  for (const k of cfg.kick) if (!bad('kick', k)) out.push({ key: 'kick:' + k, platform: 'kick', channel: k, state: k === 'some-streamer' ? 'wait' : 'ok', text: k === 'some-streamer' ? L.stWait : L.stOk, updated: now });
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
  cl.wire.event(event, data);
}
function emit(event, data, filter) { for (const cl of clients) if (!filter || filter(cl)) send(cl, event, data); }
const inScenario = name => cl => cl.scenario === name;

function lookFor(cl) {
  const source = cl.view && state.chatSources.find(s => s.id === cl.view);
  const ref = cl.style || (cl.view || '').replace(/^style:/, '') || '';
  return Object.assign(styles.settings(source ? source.style : ref), state.prefs.chat,
    { bots: state.prefs.hiddenUsers, featuredSec: state.prefs.featuredSec, featuredOn: state.prefs.featuredOn });
}
function stylesChanged(origin) {
  for (const cl of clients) if (cl.kind === 'dock' || cl.kind === 'panel') send(cl, 'styles', Object.assign(styles.listing(cl.lang), { origin }));
  pushSettingsToOverlays();
}
function pushSettingsToOverlays() { for (const cl of clients) if (OBS_KINDS.includes(cl.kind)) send(cl, 'settings', { settings: lookFor(cl) }); }

// Mentions, donations, subscriptions and raids outlive the history (`init.kept`, oldest first).
const ME = ['streamer', 'Стример', 'some-streamer'];
const KEPT_EVENTS = ['superchat', 'bits', 'sub', 'member', 'raid'];
function keepOld(sc, old) {
  const words = ME.concat((state.filters.highlight || {}).words || []).map(w => String(w).toLowerCase());
  const mention = m => { const s = m.parts.map(p => (p.t === 'text' ? p.v : '')).join('').toLowerCase(); return words.some(w => w && s.includes(w)); };
  for (const m of old) if (m.event ? KEPT_EVENTS.includes(m.event.type) : mention(m)) sc.kept.push(m);
  if (sc.kept.length > 200) sc.kept.splice(0, sc.kept.length - 200);
}
function pushMessage(sc, m, opts) {
  const o = opts || {};
  if (!o.test) {
    sc.history.push(m);
    if (sc.history.length > 200) keepOld(sc, sc.history.splice(0, sc.history.length - 200));
  }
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
    if (sc.name === 'stream') {
      pushMessage(sc, streamMessage(lang, sc.i++));
      sc.timer = setTimeout(tick, 150 + Math.random() * 100);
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

// The two ways events travel: an event stream, or a WebSocket with one {"e","d"} message per event.
function streamWire(res) {
  res.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8', 'Cache-Control': 'no-cache, no-transform', Connection: 'keep-alive' });
  res.write('retry: 2000\n\n');
  const put = text => { if (!res.writableEnded) res.write(text); };
  return {
    event: (name, data) => put('event: ' + name + '\ndata: ' + JSON.stringify(data) + '\n\n'),
    ping: () => put(': ping\n\n'),
    end: () => res.end(),
  };
}

function socketFrame(opcode, payload) {
  const n = payload.length;
  const head = n < 126 ? Buffer.from([0x80 | opcode, n]) : Buffer.alloc(n < 65536 ? 4 : 10);
  if (n >= 126) {
    head[0] = 0x80 | opcode;
    if (n < 65536) { head[1] = 126; head.writeUInt16BE(n, 2); } else { head[1] = 127; head.writeBigUInt64BE(BigInt(n), 2); }
  }
  return Buffer.concat([head, payload]);
}

function socketWire(socket) {
  const put = (opcode, payload) => { if (socket.writable) socket.write(socketFrame(opcode, payload)); };
  let pending = Buffer.alloc(0);
  // Pages only send close frames and answers to pings, all of them short.
  socket.on('data', chunk => {
    pending = Buffer.concat([pending, chunk]);
    while (pending.length >= 6) {
      const n = pending[1] & 127;
      if (n > 125) return socket.destroy();
      if (pending.length < 6 + n) return;
      const opcode = pending[0] & 15;
      const mask = pending.subarray(2, 6);
      const body = Buffer.from(pending.subarray(6, 6 + n).map((b, i) => b ^ mask[i % 4]));
      pending = pending.subarray(6 + n);
      if (opcode === 8) { put(8, body); return socket.end(); }
      if (opcode === 9) put(10, body);
    }
  });
  return {
    event: (name, data) => put(1, Buffer.from(JSON.stringify({ e: name, d: data }), 'utf8')),
    ping: () => put(9, Buffer.alloc(0)),
    end: () => { put(8, Buffer.alloc(0)); socket.end(); },
  };
}

// ---------- what the engine behind this one answers (--engine) ----------
// It wants to be called by its own name.
function engineHeaders(req) {
  const own = '127.0.0.1:' + ENGINE;
  const out = Object.assign({}, req.headers, { host: own });
  if (out.origin) out.origin = 'http://' + own;
  return out;
}
function askEngine(req, res, L) {
  const gone = () => { if (!res.headersSent) json(res, 200, { ok: false, error: L.needsEngine }); };
  if (!ENGINE) return gone();
  const ask = http.request({ host: '127.0.0.1', port: ENGINE, method: req.method, path: req.url, headers: engineHeaders(req) }, answer => {
    res.writeHead(answer.statusCode, answer.headers);
    answer.pipe(res);
  });
  ask.on('error', gone);
  req.pipe(ask);
}
function passStage(req, socket, head) {
  const engine = net.connect(ENGINE, '127.0.0.1', () => {
    const lines = Object.entries(engineHeaders(req)).map(([k, v]) => k + ': ' + v);
    engine.write([req.method + ' ' + req.url + ' HTTP/1.1', ...lines, '', ''].join('\r\n'));
    engine.write(head);
    engine.pipe(socket);
    socket.pipe(engine);
  });
  engine.on('error', () => socket.destroy());
  engine.on('close', () => socket.destroy());
  socket.on('close', () => engine.destroy());
}

function handleUpgrade(req, socket, head) {
  socket.on('error', () => socket.destroy());
  const url = new URL(req.url, 'http://127.0.0.1:' + PORT);
  const ctx = ctxOf(req, url);
  const refuse = status => socket.end('HTTP/1.1 ' + status + '\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
  const origin = req.headers.origin;
  if (!ALLOWED_HOSTS.includes(String(req.headers.host || '').toLowerCase())) return refuse('403 Forbidden');
  if (origin && !ALLOWED_HOSTS.map(h => 'http://' + h).includes(origin)) return refuse('403 Forbidden');
  if (ctx.offline) return socket.destroy();
  const key = req.headers['sec-websocket-key'];
  if (url.pathname === '/stage' && ENGINE) return passStage(req, socket, head);
  if (url.pathname !== '/events' || !key) return refuse('400 Bad Request');
  const accept = crypto.createHash('sha1').update(key + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
  socket.setNoDelay(true);
  socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ' + accept + '\r\n\r\n');
  openEvents(socket, socketWire(socket), url, ctx);
}

function openEvents(peer, wire, url, ctx) {
  const kindQ = url.searchParams.get('kind');
  const kinds = ['overlay', 'fixed', 'preview', 'dock', 'panel', 'legacy', 'settings'];
  let kind = kinds.includes(kindQ) ? kindQ : url.searchParams.get('preview') === '1' ? 'preview' : 'legacy';
  if (kind === 'settings') kind = 'panel';
  const cl = { wire, kind, scenario: ctx.scenario, lang: ctx.lang, pid: (url.searchParams.get('pid') || '').slice(0, 64),
    view: url.searchParams.get('view'), style: url.searchParams.get('style') };
  if (ctx.account && ctx.account !== state.account) { state.account = ctx.account; clearTimeout(state.accountTimer); }
  const sc = scenarioOf(ctx.scenario, ctx.lang);
  const obs = OBS_KINDS.includes(kind);
  const noHistory = url.searchParams.get('history') === '0';
  let history = noHistory ? [] : sc.history.filter(m => !(obs && m.hidden));
  const init = {
    history, statuses: sc.statuses, settings: lookFor(cl), counts: counts(), filters: state.filters, modlog: [],
    build: BUILD, me: README_SCENARIO.test(sc.name) ? README_ME : ME, featured: featuredPayload(sc),
    app: appInfo(ctx), dock: state.prefs.dock, accounts: accountsFor(),
    styles: styles.listing(ctx.lang),
    chatSources: chatsFor(ctx),
  };
  if (kind === 'dock' && !noHistory) {
    init.kept = sc.kept;
    init.history = history.concat(sc.deleted.map(d => d.msg)).sort((a, b) => a.ts - b.ts);
    init.deleted = sc.deleted.map(d => ({ id: d.msg.id, reason: d.reason }));
  }
  send(cl, 'init', init);
  clients.add(cl);
  emit('clients', counts());
  startTraffic(sc, ctx.lang);
  log('events +', kind, ctx.scenario, '(' + clients.size + ' open)');
  peer.on('close', () => { clients.delete(cl); emit('clients', counts()); log('events -', kind, '(' + clients.size + ' open)'); });
}
setInterval(() => { for (const cl of clients) cl.wire.ping(); }, 15000).unref();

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

// A real animation (24 frames, 64 px), so that decoding and repainting cost what they cost with 7TV.
const MOVING_GIF = new Map();
function movingGif(u) {
  const cached = MOVING_GIF.get(u);
  if (cached) return cached;
  const seed = Math.abs(hash(u));
  const W = 64, FRAMES = 24;
  const out = [Buffer.from('GIF89a'), Buffer.from([W, 0, W, 0, 0xf6, 0, 0])]; // 128 colours
  const pal = Buffer.alloc(384);
  for (let i = 1; i < 128; i++) { pal[i * 3] = (seed >> 3) % 128 + i; pal[i * 3 + 1] = (seed >> 9) % 128 + (i * 3) % 128; pal[i * 3 + 2] = (seed >> 15) % 128 + (127 - i); }
  out.push(pal, Buffer.from([0x21, 0xff, 11]), Buffer.from('NETSCAPE2.0'), Buffer.from([3, 1, 0, 0, 0]));
  for (let f = 0; f < FRAMES; f++) {
    out.push(Buffer.from([0x21, 0xf9, 4, 9, 4, 0, 0, 0, 0x2c, 0, 0, 0, 0, W, 0, W, 0, 0, 7]));
    // LZW without compression: 8-bit codes, a clear code (128) before the code width would grow.
    const codes = [];
    const a = f / FRAMES * Math.PI * 2, cx = 32 + Math.cos(a) * 9, cy = 32 + Math.sin(a) * 9;
    for (let i = 0; i < W * W; i++) {
      if (i % 120 === 0) codes.push(128);
      const d = Math.hypot(i % W - cx, Math.floor(i / W) - cy);
      codes.push(d > 22 ? 0 : 1 + (Math.floor(d * 5 + f * 4 + seed) % 127));
    }
    codes.push(129);
    for (let i = 0; i < codes.length; i += 255) { const part = codes.slice(i, i + 255); out.push(Buffer.from([part.length, ...part])); }
    out.push(Buffer.from([0]));
  }
  out.push(Buffer.from([0x3b]));
  const gif = Buffer.concat(out);
  MOVING_GIF.set(u, gif);
  return gif;
}
const MOVING_URLS = new Set(MOVING.map(e => e.url));

// ---------- canned emote search ----------
const SEVENTV = ['peepoHappy', 'catJAM', 'KEKW', 'OMEGALUL', 'Pog', 'monkaS', 'Sadge', 'EZ', 'pepeLaugh', 'widepeepoHappy', 'PepeHands',
  'AYAYA', 'Clap', 'HYPERCLAP', 'LULW', 'POGGERS', '5Head', 'PauseChamp', 'ratJAM', 'modCheck', 'Okayge', 'Wokege', 'BOOBA', 'Aware'].map((name, i) => {
  const id = crypto.createHash('sha1').update(name).digest('hex').slice(0, 24);
  const url = 'https://cdn.7tv.app/emote/' + id + '/2x.webp';
  NAME_BY_URL.set(url, name);
  return { url, name, source: '7tv', id, animated: i % 3 === 1 };
});
const COMMANDS = ('raid unraid shoutout announce ban unban timeout untimeout clear slow slowoff followers followersoff ' +
  'subscribers subscribersoff emoteonly emoteonlyoff uniquechat uniquechatoff').split(' ');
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
      const meta = '<head>\n<meta name="build" content="' + BUILD + '">\n<meta name="lang" content="' + ctx.lang + '">\n<meta name="theme" content="' +
        esc(JSON.stringify({ host: appInfo(ctx).host, dock: state.prefs.dock })) + '">' +
        '<script>window.WebSocket=class extends WebSocket{constructor(u,p){u=new URL(u);u.searchParams.set("_page",location.href);super(u,p)}}</script>';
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
    '</ul><p><code>?lang=ru|en ?theme=light ?scenario=calm|busy|stream|empty ?account=out|pending|in ?offline=1 ?fail=1 ?host=standalone ?firstrun=1</code></p>';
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
    if (['auto', ...LANGS].includes(b.lang) && b.lang !== state.langSetting) {
      state.langSetting = b.lang;
      change.lang = b.lang === 'auto' ? DEFAULT_LANG : b.lang;
    }
    if (b.firstRunDone === true) { state.firstRunDone = true; change.firstRun = false; }
    if (b.firstRunDone === false) { state.firstRunDone = false; change.firstRun = true; } // only here: checks start it over
    if (typeof b.updateNews === 'boolean') { state.updateNews = change.updateNews = b.updateNews; change.update = b.updateNews ? opt('--update', '') || null : null; }
    if (Object.keys(change).length) emit('app', change);
    return ok({ lang: state.langSetting === 'auto' ? DEFAULT_LANG : state.langSetting });
  }
  if (p === '/api/prefs' && GET) return json(res, 200, state.prefs);
  if (p === '/api/prefs' && POST) {
    const b = await readJson(req);
    let look = false, dock = false;
    if (b.hiddenUsers !== undefined) { state.prefs.hiddenUsers = String(b.hiddenUsers).slice(0, 20000); look = true; }
    if (b.featuredSec !== undefined) {
      const n = Number(b.featuredSec);
      if (Number.isFinite(n)) { state.prefs.featuredSec = Math.round(Math.min(600, Math.max(0, n))); look = true; }
    }
    if (typeof b.featuredOn === 'boolean') { state.prefs.featuredOn = b.featuredOn; look = true; }
    if (b.chat && typeof b.chat === 'object' && !Array.isArray(b.chat)) {
      state.prefs.chat = cleanChat(b.chat, state.prefs.chat);
      look = true;
    }
    if (b.dock && typeof b.dock === 'object' && !Array.isArray(b.dock)) {
      const next = Object.assign({}, state.prefs.dock);
      for (const [k, v] of Object.entries(b.dock)) {
        if (!/^[a-z][A-Za-z0-9]{0,23}$/.test(k)) continue;
        if (typeof v === 'boolean' || (typeof v === 'number' && Number.isFinite(v)) || (typeof v === 'string' && v.length <= 200)) next[k] = v;
        else delete next[k];
      }
      if (Object.keys(next).length <= 60) { state.prefs.dock = next; dock = true; }
    }
    if (look) pushSettingsToOverlays();
    if (dock) emit('dock', { dock: state.prefs.dock, origin: b.origin });
    return ok({ prefs: state.prefs });
  }

  // --- styles ---
  if (p === '/api/styles' && GET) return json(res, 200, styles.listing(ctx.lang));
  if (p === '/api/overlay' && GET) return json(res, 200, { settings: lookFor({}) });
  if (p === '/api/styles' && POST) {
    const b = await readJson(req);
    const r = styles.change(b, ctx.lang);
    if (r.error) return fail(r.error);
    stylesChanged(b.origin);
    return ok(Object.assign(styles.listing(ctx.lang), r));
  }
  if (p === '/api/styles/design' && GET) {
    const s = styles.find(url.searchParams.get('id'), ctx.lang);
    if (!s) return fail(L.styleUnknown);
    return ok(Object.assign({ design: {} }, s, s.design ? null : { page: true }));
  }
  if (p === '/api/styles/on-stream' && GET) {
    const chats = chatsFor(ctx);
    return ok(styles.onStream(chats.find(s => s.id === url.searchParams.get('chat')) || chats[0], ctx.lang));
  }
  if (p === '/api/styles/export' && POST) {
    const s = styles.find((await readJson(req)).id, ctx.lang);
    if (!s) return fail(L.styleUnknown);
    const file = s.name.replace(/[\\/:*?"<>|]+/g, ' ').trim() + '.json';
    const folder = 'C:\\Users\\Streamer\\Documents\\Stream Chat';
    log('style written (pretend):', file);
    return ok({ file, folder, path: folder + '\\' + file, opened: true });
  }
  // Which settings a design can have, whether one is right, and what it looks like.
  if (['/api/styles/schema', '/api/styles/guide', '/api/styles/check', '/api/styles/picture'].includes(p)) return askEngine(req, res, L);
  if (p === '/api/fonts' && GET) {
    const own = ['Caveat', 'Geist Mono', 'Geologica', 'Golos Text', 'Lora', 'Monocraft', 'Nunito', 'Onest', 'Rubik', 'Sofia Sans Extra Condensed', 'Tektur', 'TikTok Sans'];
    const theirs = ['Arial', 'Bahnschrift', 'Comic Sans MS', 'Consolas', 'Georgia', 'Impact', 'Segoe UI', 'Segoe UI Variable', 'Tahoma', 'Verdana'];
    return ok({ fonts: own.concat(theirs).sort((a, b) => a.localeCompare(b)), own });
  }

  // --- config, filters ---
  if (p === '/api/config' && GET) return json(res, 200, publicConfig(cfg));
  if (p === '/api/config' && POST) {
    const b = await readJson(req);
    // As the engine does: only the lists that were sent change.
    const next = Object.assign({}, cfg);
    for (const k of ['youtube', 'youtubeVideos', 'twitch', 'kick']) if (k in b) next[k] = list(b[k]);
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
    sc.kept = [];
    sc.deleted = [];
    sc.featured = { current: null, queue: [], until: 0 };
    emit('clear-all', { at: Date.now() }, inScenario(sc.name));
    return ok();
  }
  if (p === '/api/test' && POST) {
    const b = await readJson(req);
    const msgs = [...readmeHistory(ctx.lang), eventMessage('raid', ctx.lang)].map(m => Object.assign(m, { test: true, channel: 'test' }));
    if (b.preview) {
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
      state.prefs.hiddenUsers = next.join(',').slice(0, 20000);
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
      if (!state.prefs.featuredOn) return json(res, 200, { ok: false, error: L.featuredOff, featured: featuredPayload(sc) });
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
    // Commands are done, not said (the real ones: crates/accounts/src/twitch/commands.rs).
    const cmd = /^\/(\S*)/.exec(text);
    if (cmd && cmd[1].toLowerCase() !== 'me') {
      if (!COMMANDS.includes(cmd[1].toLowerCase())) return fail(L.noCommand + ' /' + cmd[1]);
      log('command', b.channel, text);
      return ok();
    }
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
      styles: styles.all(), defaultStyle: styles.inUse() });
    if (POST) {
      await readBody(req, 200000);
      const file = 'stream-chat-settings-' + stamp + '.zip';
      log('settings archive written (pretend):', file);
      return ok({ file, folder: 'C:\\Users\\Streamer\\AppData\\Roaming\\obs-studio\\plugin_config\\obs-stream-chat\\exports', opened: !ctx.standalone });
    }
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
  if (p === '/api/chat-sources' && GET) return ok({ sources: chatsFor(ctx), defaultStyle: styles.inUse() });
  if (p === '/api/chat-sources' && POST) {
    const b = await readJson(req);
    const list = chatsFor(ctx);
    const known = ref => !ref || styles.find(ref, ctx.lang);
    if (b.all === true) {
      if (typeof b.style !== 'string' || !known(b.style)) return fail(L.styleUnknown);
      if (b.style) styles.change({ use: b.style }, ctx.lang);
      for (const src of list) src.style = '';
      stylesChanged();
    } else if ('split' in b) {
      const src = list.find(x => x.id === b.id);
      if (!src) return fail(L.styleUnknown);
      const scenes = b.split ? [b.split] : src.doubled || [];
      src.doubled = [];
      if (b.split) src.scenes = src.scenes.filter(s => s !== b.split);
      state.apart = (state.apart || 0) + 1;
      state.chatSources.splice(list.length, 0, Object.assign({}, src, { id: 'apart-' + state.apart, name: src.name + ' ' + (state.apart + 1), scenes, selected: false }));
      list.push(state.chatSources[list.length]);
    } else if ('fit' in b) {
      const src = list.find(x => x.id === b.id);
      if (!src) return fail(L.styleUnknown);
      // As much of it as a canvas of 1920 Г— 1080 has room for, and the way back.
      if (Array.isArray(b.fit)) {
        const room = Math.min(1920 / b.fit[0], 1080 / b.fit[1], 1);
        state.unfitted = { id: src.id, width: src.width, height: src.height };
        [src.width, src.height] = b.fit.map(v => Math.max(100, Math.round(v * room)));
      } else if (state.unfitted && state.unfitted.id === src.id) {
        Object.assign(src, state.unfitted);
        state.unfitted = null;
      }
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
    return ok({ sources: list, defaultStyle: styles.inUse() });
  }

  // --- host actions ---
  if (p === '/api/host/open' && POST) {
    const b = await readJson(req);
    if (!['data', 'logs', 'reports', 'exports', 'help', 'issues', 'releases', 'twitch-activate'].includes(b.what)) return fail(L.badWhat);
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
  // the chat over the game: there is no window here, but everything answers as if there were
  if (p === '/api/desk') {
    if (POST) {
      const b = await readJson(req);
      const first = !desk.running && desk.fresh;
      if (typeof b.show === 'boolean') { desk.running = b.show; desk.edit = b.show && (desk.edit || first); if (b.show) desk.fresh = false; }
      if (typeof b.edit === 'boolean' && desk.running) desk.edit = b.edit;
      if (Number.isFinite(b.zoom)) desk.zoom = Math.min(300, Math.max(50, Math.round(b.zoom)));
      if (typeof b.style === 'string') desk.style = b.style;
      if (typeof b.hidden === 'boolean') desk.hidden = b.hidden;
      emit('desk', deskState());
      log('desk:', JSON.stringify(b));
    }
    return ok(deskState());
  }
  if (p === '/api/host/show-dock' && POST) { await readBody(req, 200000); log('host: show dock'); return ok(); }

  json(res, 404, { ok: false, error: 'Not found' });
}

// ---------- server ----------
const ALLOWED_HOSTS = ['127.0.0.1:' + PORT, 'localhost:' + PORT];
async function handle(req, res) {
  // As the engine does: no other site may show a page in a frame.
  res.setHeader('Content-Security-Policy', "frame-ancestors 'self'");
  res.setHeader('X-Frame-Options', 'SAMEORIGIN');
  const url = new URL(req.url, 'http://127.0.0.1:' + PORT);
  const ctx = ctxOf(req, url);
  const host = String(req.headers.host || '').toLowerCase();
  if (!ALLOWED_HOSTS.includes(host)) return json(res, 403, { ok: false, error: M[ctx.lang].forbidden });
  // As the engine does (crates/server/src/http.rs): another site may only link to a page, and to a browser the other
  // name of this computer is another site. Emote pictures are asked for under it, by our own pages.
  const site = req.headers['sec-fetch-site'];
  if (site && site !== 'same-origin' && site !== 'none') {
    const link = req.headers['sec-fetch-mode'] === 'navigate' && !/^\/(api\/|events|stage)/.test(url.pathname);
    const from = (/^http:\/\/([^/]+)/.exec(req.headers.referer || '') || [])[1];
    if (!link && !(url.pathname === '/pic' && ALLOWED_HOSTS.includes(from))) return json(res, 403, { ok: false, error: M[ctx.lang].forbidden });
  }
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
  if (url.pathname === '/events') return openEvents(req, streamWire(res), url, ctx);
  if (/^\/sample\/[\w-]+\.webp$/.test(url.pathname)) {
    const file = path.join(SAMPLES, path.basename(url.pathname));
    if (!fs.existsSync(file)) { res.writeHead(404); return res.end(); }
    res.writeHead(200, { 'Content-Type': 'image/webp' });
    return res.end(fs.readFileSync(file));
  }
  if (url.pathname === '/pic') {
    const u = url.searchParams.get('u') || '';
    let h = '';
    try { h = /^https:\/\//i.test(u) ? new URL(u).hostname : ''; } catch { /* bad */ }
    if (!PIC_HOSTS.test(h)) { res.writeHead(400); return res.end(); }
    if (REAL_PICS && !/fixture/.test(u)) { res.writeHead(302, { Location: u }); return res.end(); }
    if (MOVING_URLS.has(u)) {
      res.writeHead(200, { 'Content-Type': 'image/gif', 'Cache-Control': 'max-age=3600', 'X-Content-Type-Options': 'nosniff' });
      return res.end(movingGif(u));
    }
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
    s.on('upgrade', handleUpgrade);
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
  for (const cl of clients) { try { cl.wire.end(); } catch { /* gone */ } }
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
