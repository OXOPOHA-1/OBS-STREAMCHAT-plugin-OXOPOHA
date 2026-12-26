// Inline SVG icons: platform marks, badge icons, the interface set, and the image proxy helper.
// Every function returns a fresh SVGElement; markup below is constant (never viewer text).
(function () {
  'use strict';

  const NS = 'http://www.w3.org/2000/svg';

  // ---------- platform marks (brand colours, used small) ----------
  const PLATFORM = {
    youtube: '<rect x="1" y="4.5" width="22" height="15" rx="4.5" fill="#FF0033"/><path d="M9.8 8.6v6.8l5.9-3.4z" fill="#fff"/>',
    twitch: '<path fill="#9146FF" d="M4.3 1 2 5.3v15.4h5.1V24h2.9l3.3-3.3h4.5L22 14.5V1z"/><path fill="#fff" d="M20 13.5l-2.9 2.9h-4.6l-3.3 3.3v-3.3H5.3V3H20z"/><path fill="#9146FF" d="M15.2 6.4h1.9v5.5h-1.9zm-5 0h1.9v5.5h-1.9z"/>',
    kick: '<rect width="24" height="24" rx="5" fill="#53FC18"/><path fill="#000" d="M5 4h4v4h2V6h2V4h6v5h-2v2h-2v2h2v2h2v5h-6v-2h-2v-2H9v4H5z"/>',
  };
  const PLATFORM_NAME = { youtube: 'YouTube', twitch: 'Twitch', kick: 'Kick' };

  // ---------- badges: [plate colour, 16×16 glyph] ----------
  const STAR = '<path fill="#fff" d="m8 2.8 1.6 3.3 3.6.5-2.6 2.5.6 3.6L8 11l-3.2 1.7.6-3.6-2.6-2.5 3.6-.5z"/>';
  const BADGE = {
    broadcaster: ['#E91916', '<rect x="3" y="5" width="7" height="6" rx="1.2" fill="#fff"/><path d="M10.4 7.3 13 5.8v4.4l-2.6-1.5z" fill="#fff"/>'],
    moderator: ['#00AD03', '<path fill="#fff" d="M12.5 2.5 13.5 3.5 8 9l1.2 1.2-1 1L7 10l-2.8 2.8-1-1L6 9 4.8 7.8l1-1L7 8z"/>'],
    vip: ['#E005B9', '<path fill="#fff" d="M5 4h6l2.5 3L8 13 2.5 7z"/>'],
    subscriber: ['#8205B4', STAR],
    member: ['#2BA640', STAR],
    founder: ['#E8A317', STAR],
    verified: ['#3B82F6', '<path d="m4.5 8.3 2.4 2.4 4.6-5" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>'],
    staff: ['#374151', '<text x="8" y="11.6" text-anchor="middle" font-size="10" font-weight="800" font-family="Arial,sans-serif" fill="#fff">S</text>'],
    og: ['#F59E0B', '<text x="8" y="11" text-anchor="middle" font-size="7" font-weight="900" font-family="Arial,sans-serif" fill="#fff">OG</text>'],
    bot: ['#6B7280', '<rect x="3.5" y="5.5" width="9" height="7" rx="1.6" fill="#fff"/><circle cx="6.3" cy="9" r="1.1" fill="#6B7280"/><circle cx="9.7" cy="9" r="1.1" fill="#6B7280"/><path d="M8 2.5v3" stroke="#fff" stroke-width="1.3"/>'],
    gifter: ['#EC4899', '<rect x="3.5" y="7.5" width="9" height="5.5" rx=".8" fill="#fff"/><rect x="3" y="5" width="10" height="2.6" rx=".6" fill="#fff"/><path d="M7.3 5h1.4v8H7.3z" fill="#EC4899"/>'],
  };

  // ---------- interface set: 24-unit grid, drawn as strokes in currentColor ----------
  // A gear with eight teeth, generated so that it stays symmetric.
  function gear() {
    const R = 9.3, r = 6.9, c = 12;
    const pt = (rad, deg) => {
      const a = (deg - 90) * Math.PI / 180;
      return (c + rad * Math.cos(a)).toFixed(2) + ' ' + (c + rad * Math.sin(a)).toFixed(2);
    };
    let d = '';
    for (let i = 0; i < 8; i++) {
      const a = i * 45;
      d += (i ? 'L' : 'M') + pt(r, a - 15) + 'L' + pt(R, a - 9) + 'A' + R + ' ' + R + ' 0 0 1 ' + pt(R, a + 9) +
        'L' + pt(r, a + 15) + 'A' + r + ' ' + r + ' 0 0 1 ' + pt(r, a + 30);
    }
    return '<path d="' + d + 'Z"/><circle cx="12" cy="12" r="2.8"/>';
  }
  const dot = (x, y) => '<circle cx="' + x + '" cy="' + y + '" r="1.1" fill="currentColor" stroke="none"/>';

  const UI = {
    gear: gear(),
    close: '<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>',
    check: '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
    plus: '<path d="M12 5v14M5 12h14"/>',
    minus: '<path d="M5 12h14"/>',
    search: '<circle cx="11" cy="11" r="6.5"/><path d="M16 16l4 4"/>',
    send: '<path d="M20.5 3.5 3.5 10.6l7 2.9 2.9 7z"/><path d="M20.5 3.5l-10 10"/>',
    reply: '<path d="M9.5 14.5 4.5 9.5l5-5"/><path d="M4.5 9.5h9a6.5 6.5 0 0 1 6.5 6.5v3"/>',
    trash: '<path d="M4 7h16M9.5 7V4.5h5V7M6 7l1 12.5a1 1 0 0 0 1 .9h8a1 1 0 0 0 1-.9L18 7M10 11v5.5M14 11v5.5"/>',
    ban: '<circle cx="12" cy="12" r="8.5"/><path d="M6 6l12 12"/>',
    clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
    eye: '<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="2.8"/>',
    'eye-off': '<path d="M4 4l16 16"/><path d="M10 5.7a9 9 0 0 1 2-.2c6 0 9.5 6.5 9.5 6.5a16 16 0 0 1-2.6 3.5M6.6 7.1C4 8.9 2.5 12 2.5 12s3.5 6.5 9.5 6.5a9 9 0 0 0 4.6-1.2"/><path d="M10 10a2.8 2.8 0 0 0 4 4"/>',
    star: '<path d="M12 3.5l2.6 5.4 5.9.8-4.3 4.1 1 5.9L12 16.9l-5.2 2.8 1-5.9-4.3-4.1 5.9-.8z"/>',
    screen: '<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M8.5 20h7M12 16.5V20"/><path d="M12 7.6l1.1 2.2 2.4.3-1.75 1.7.4 2.4L12 13.1l-2.15 1.1.4-2.4L8.5 10.1l2.4-.3z"/>',
    pin: '<path d="M9 3.5h6M10 3.5v5.5l-3 3V14h10v-2l-3-3V3.5M12 14v6.5"/>',
    refresh: '<path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3"/><path d="M19.5 4.5V9H15"/>',
    more: dot(5.5, 12) + dot(12, 12) + dot(18.5, 12),
    'more-v': dot(12, 5.5) + dot(12, 12) + dot(12, 18.5),
    'chevron-down': '<path d="M6.5 9.5l5.5 5.5 5.5-5.5"/>',
    'chevron-up': '<path d="M6.5 14.5 12 9l5.5 5.5"/>',
    'chevron-left': '<path d="M14.5 6.5 9 12l5.5 5.5"/>',
    'chevron-right': '<path d="M9.5 6.5 15 12l-5.5 5.5"/>',
    external: '<path d="M14 4h6v6M20 4l-8.5 8.5"/><path d="M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10"/>',
    copy: '<rect x="8.5" y="8.5" width="11.5" height="11.5" rx="2"/><path d="M15.5 8.5V5.5a1.5 1.5 0 0 0-1.5-1.5H5.5A1.5 1.5 0 0 0 4 5.5V14a1.5 1.5 0 0 0 1.5 1.5h3"/>',
    download: '<path d="M12 4v11M7 10.5l5 5 5-5M5 20h14"/>',
    upload: '<path d="M12 15.5v-11M7 9l5-5 5 5M5 20h14"/>',
    alert: '<path d="M10.3 4.3 2.9 17.2A2 2 0 0 0 4.6 20.2h14.8a2 2 0 0 0 1.7-3L13.7 4.3a2 2 0 0 0-3.4 0z"/><path d="M12 9.5v4"/>' + dot(12, 16.8),
    info: '<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5.5"/>' + dot(12, 7.8),
    help: '<circle cx="12" cy="12" r="8.5"/><path d="M9.6 9.4a2.5 2.5 0 0 1 4.8.9c0 1.7-2.4 2.2-2.4 3.7"/>' + dot(12, 16.9),
    user: '<circle cx="12" cy="8.5" r="4"/><path d="M4.5 20.5a7.5 7.5 0 0 1 15 0"/>',
    users: '<circle cx="9" cy="8.5" r="3.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0"/><path d="M15.5 5.2a3.5 3.5 0 0 1 0 6.6M18 14a6.5 6.5 0 0 1 3.5 6"/>',
    palette: '<path d="M12 3.5a8.5 8.5 0 0 0 0 17c1 0 1.7-.7 1.7-1.6 0-.5-.2-.9-.5-1.2a1.7 1.7 0 0 1 1.3-2.9h2a4 4 0 0 0 4-4c0-4.1-3.8-7.3-8.5-7.3z"/>' + dot(7.8, 11.5) + dot(9.8, 7.6) + dot(14.2, 7.6),
    filter: '<path d="M4 5h16l-6.2 7.4v5.8L10.2 20v-7.6z"/>',
    shield: '<path d="M12 3.5 19 6v5.6c0 4.3-2.9 7.6-7 8.9-4.1-1.3-7-4.6-7-8.9V6z"/>',
    message: '<path d="M6 4.5h12a2 2 0 0 1 2 2v8.5a2 2 0 0 1-2 2H9.5L5 20.5v-4H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2z"/>',
    at: '<circle cx="12" cy="12" r="3.8"/><path d="M15.8 8.5v4.8a2.6 2.6 0 0 0 5.2 0V12a9 9 0 1 0-3.6 7.2"/>',
    sliders: '<path d="M4 7h8.5M16.5 7H20M4 17h3.5M11.5 17H20"/><circle cx="14.5" cy="7" r="2"/><circle cx="9.5" cy="17" r="2"/>',
    play: '<path d="M7.5 5v14l11-7z"/>',
    pause: '<path d="M8.5 5v14M15.5 5v14"/>',
    test: '<path d="M9 3.5h6M10 3.5v5.8l-5 8.4A1.8 1.8 0 0 0 6.6 20.5h10.8a1.8 1.8 0 0 0 1.6-2.8l-5-8.4V3.5"/><path d="M7.4 15h9.2"/>',
    broom: '<path d="M20 4l-6.6 6.6"/><path d="M10.2 9.2l4.6 4.6-1.4 1.4c-1.6 1.6-4.2 3.6-8.9 4.8 1.2-4.7 3.2-7.3 4.8-8.9z"/><path d="M8.5 16.5l-2-2"/>',
    link: '<path d="M10 14a4 4 0 0 0 5.66 0l3.17-3.17a4 4 0 0 0-5.66-5.66l-1.06 1.06"/><path d="M14 10a4 4 0 0 0-5.66 0l-3.17 3.17a4 4 0 0 0 5.66 5.66l1.06-1.06"/>',
    drag: dot(9, 6) + dot(15, 6) + dot(9, 12) + dot(15, 12) + dot(9, 18) + dot(15, 18),
    edit: '<path d="M15.2 4.8a2.1 2.1 0 0 1 3 3L8 18l-4 1 1-4z"/><path d="M13.5 6.5l3 3"/>',
    undo: '<path d="M9 13.5 4.5 9 9 4.5"/><path d="M4.5 9h10a5.5 5.5 0 0 1 0 11H11"/>',
    redo: '<path d="M15 13.5 19.5 9 15 4.5"/><path d="M19.5 9h-10a5.5 5.5 0 0 0 0 11H13"/>',
    image: '<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><circle cx="9" cy="10" r="1.6"/><path d="M20.5 15.5 16 11l-9 8.5"/>',
    folder: '<path d="M3.5 7a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>',
    globe: '<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.3 2.4 3.4 5.2 3.4 8.5s-1.1 6.1-3.4 8.5c-2.3-2.4-3.4-5.2-3.4-8.5S9.7 5.9 12 3.5z"/>',
    snow: '<path d="M12 3v18M4.2 7.5l15.6 9M4.2 16.5l15.6-9M9.6 4.4 12 6.8l2.4-2.4M9.6 19.6l2.4-2.4 2.4 2.4M4 10.9l3.3-.9-.9-3.3M20 13.1l-3.3.9.9 3.3M4 13.1l3.3.9-.9 3.3M20 10.9l-3.3-.9.9-3.3"/>',
    sun: '<circle cx="12" cy="12" r="3.8"/><path d="M12 3v1.8M12 19.2V21M3 12h1.8M19.2 12H21M5.6 5.6l1.3 1.3M17.1 17.1l1.3 1.3M5.6 18.4l1.3-1.3M17.1 6.9l1.3-1.3"/>',
    moon: '<path d="M19.5 14.5A8 8 0 0 1 9.5 4.5a8 8 0 1 0 10 10z"/>',
    lock: '<rect x="5" y="10.5" width="14" height="10" rx="2"/><path d="M8.5 10.5V7.5a3.5 3.5 0 0 1 7 0v3"/>',
    'log-out': '<path d="M14.5 4.5h3a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2h-3"/><path d="M10 16.5 5.5 12 10 7.5M5.5 12h10"/>',
    'arrow-down': '<path d="M12 4.5v15M6.5 14l5.5 5.5 5.5-5.5"/>',
    'arrow-up': '<path d="M12 19.5v-15M6.5 10 12 4.5 17.5 10"/>',
    menu: '<path d="M4 6.5h16M4 12h16M4 17.5h16"/>',
    bell: '<path d="M6 10a6 6 0 0 1 12 0c0 4.5 1.8 6 1.8 6H4.2S6 14.5 6 10z"/><path d="M10 19.5a2.2 2.2 0 0 0 4 0"/>',
    plug: '<path d="M9 3.5v4M15 3.5v4M6.5 7.5h11V11a5.5 5.5 0 0 1-11 0z"/><path d="M12 16.5v4"/>',
    hash: '<path d="M9.5 3.5 8 20.5M16 3.5l-1.5 17M4.5 9h16M3.5 15h16"/>',
    keyboard: '<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6.5 10h.01M10 10h.01M14 10h.01M17.5 10h.01M8 14h8"/>',
    layers: '<path d="M12 3.5 21 8l-9 4.5L3 8z"/><path d="M3 12.5l9 4.5 9-4.5M3 16.5 12 21l9-4.5"/>',
    smile: '<circle cx="12" cy="12" r="8.5"/><path d="M8.5 14.2a4.5 4.5 0 0 0 7 0"/>' + dot(9.2, 9.8) + dot(14.8, 9.8),
    zap: '<path d="M13 3 5 13.5h6.5L11 21l8-10.5h-6.5z"/>',
    text: '<path d="M5 7.5V5h14v2.5M12 5v14M9.5 19h5"/>',
    square: '<rect x="3.5" y="6" width="17" height="12" rx="3"/>',
    face: '<circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="10" r="2.7"/><path d="M6.6 18.4a6 6 0 0 1 10.8 0"/>',
    list: '<path d="M8.5 6.5H20M8.5 12H20M8.5 17.5H20"/>' + dot(4.6, 6.5) + dot(4.6, 12) + dot(4.6, 17.5),
  };
  const ALIAS = { settings: 'gear', feature: 'star', x: 'close', delete: 'trash', mention: 'at', mentions: 'at',
    clear: 'broom', timeout: 'clock', more_h: 'more', chat: 'message', moderation: 'shield' };

  function make(viewBox, size, inner) {
    const svg = document.createElementNS(NS, 'svg');
    svg.setAttribute('viewBox', viewBox);
    svg.setAttribute('width', String(size));
    svg.setAttribute('height', String(size));
    svg.setAttribute('aria-hidden', 'true');
    svg.setAttribute('focusable', 'false');
    svg.innerHTML = inner; // constant markup from this file only
    return svg;
  }

  function label(svg, text) {
    if (!text) return svg;
    svg.removeAttribute('aria-hidden');
    svg.setAttribute('role', 'img');
    svg.setAttribute('aria-label', text);
    return svg;
  }

  // ---------- image proxy (/pic) ----------
  // Emote, badge and emoji pictures are fetched through the engine: it reaches YouTube by its own
  // route, retries and caches them on disk. The address uses the *other* loopback name
  // (localhost <-> 127.0.0.1): a browser opens at most 6 connections per host name, and slow
  // picture downloads must not take the connections the page itself needs (events, settings).
  const PIC_HOSTS = /^(yt\d?\.ggpht\.com|yt\d?\.googleusercontent\.com|lh\d\.googleusercontent\.com|i\d?\.ytimg\.com|fonts\.gstatic\.com|www\.gstatic\.com|cdn\.7tv\.app|cdn\.betterttv\.net|cdn\.frankerfacez\.com|static-cdn\.jtvnw\.net|files\.kick\.com)$/i;
  const other = { localhost: '127.0.0.1', '127.0.0.1': 'localhost' }[location.hostname];
  const picBase = /^https?:$/.test(location.protocol)
    ? location.protocol + '//' + (other ? other + (location.port ? ':' + location.port : '') : location.host) : '';
  // The overlay and the dock wait for the "picture ready" event; other pages ask the engine to
  // hold the answer until the download is done.
  const hold = /^\/(overlay|dock)\/?$/.test(location.pathname) ? '' : '&hold=1';

  // How many platforms the connected channels are on (init.statuses). An address that is no channel ("bad:…") does not
  // count, nor does the program itself ("app:…").
  const platformsOf = statuses => new Set((statuses || []).filter(s => s && PLATFORM[s.platform] && !/^(app|bad):/.test(s.key)).map(s => s.platform)).size;

  const Icons = {
    // Interface icon. opts: { size = 20, stroke = 1.75 (in pixels at that size), label }
    svg(name, opts) {
      const o = opts || {};
      const size = o.size || 20;
      const key = UI[name] ? name : ALIAS[name];
      const svg = make('0 0 24 24', size, key ? UI[key] : '');
      svg.setAttribute('class', 'icon' + (o.className ? ' ' + o.className : ''));
      svg.setAttribute('fill', 'none');
      svg.setAttribute('stroke', 'currentColor');
      svg.setAttribute('stroke-width', ((o.stroke || 1.75) * 24 / size).toFixed(2));
      svg.setAttribute('stroke-linecap', 'round');
      svg.setAttribute('stroke-linejoin', 'round');
      if (!key) console.warn('Icons: unknown icon', name);
      return label(svg, o.label);
    },
    has(name) { return !!(UI[name] || ALIAS[name]); },
    get names() { return Object.keys(UI); },

    // Platform mark: 'youtube' | 'twitch' | 'kick'. opts: { size = 16, label = true }
    platform(p, opts) {
      const o = opts || {};
      const svg = make('0 0 24 24', o.size || 16, PLATFORM[p] || '');
      svg.setAttribute('class', 'pmark pmark-' + p);
      return label(svg, o.label === false ? '' : (typeof o.label === 'string' ? o.label : PLATFORM_NAME[p]));
    },
    platformName(p) { return PLATFORM_NAME[p] || String(p || ''); },
    // Only with channels of more than one platform a mark says where a message is from.
    severalPlatforms: statuses => platformsOf(statuses) > 1,
    onePlatform: statuses => platformsOf(statuses) <= 1,

    // Badge icon by badge.type; null when there is no drawing for it. opts: { size = 16, label }
    badge(type, opts) {
      const b = BADGE[type];
      if (!b) return null;
      const o = opts || {};
      const svg = make('0 0 16 16', o.size || 16, '<rect width="16" height="16" rx="3.5" fill="' + b[0] + '"/>' + b[1]);
      svg.setAttribute('class', 'bmark bmark-' + type);
      return label(svg, o.label);
    },
    hasBadge(type) { return !!BADGE[type]; },
    badgeTypes: Object.keys(BADGE),

    // Rewrites an emote/badge/emoji URL to the engine's image proxy; local addresses pass through.
    // Other servers are never asked (they would learn the streamer's address): '' fires the image's
    // error event, so the text is shown until the engine has downloaded the picture.
    pic(u) {
      let host = '';
      try { host = /^https:\/\//i.test(u || '') ? new URL(u).hostname : ''; } catch (e) { /* ignore */ }
      if (!picBase) return u;
      if (PIC_HOSTS.test(host)) return picBase + '/pic?u=' + encodeURIComponent(u) + hold;
      return /^\s*([a-z][a-z0-9+.-]*:)?[\\/]{2}/i.test(u || '') ? '' : u;
    },
  };

  window.Icons = Icons;
})();
