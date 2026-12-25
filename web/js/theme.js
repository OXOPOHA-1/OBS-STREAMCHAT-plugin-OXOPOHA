// The colours of the interface: a ready theme or own colours, for the own chat panel and the settings.
//
// Loaded in the <head>, before the first paint: the engine writes what was chosen into <meta name="theme">
// ({host: {kind, dark}, dock: {theme, bg, ink, accent, look, lookChat}}, crates/server/src/http.rs), so a panel never
// opens in other colours than it stays in.
//
// Preferences (prefs.dock):
//   theme   one of the ids below; missing: dark or light, whichever OBS itself is
//   bg      "#rrggbb", instead of the background of the theme
//   ink     the same for texts
//   accent  the same for buttons, links and what is switched on
//
// The dark and the light theme are the tokens in css/ui.css. For everything else the tokens are worked out here
// from the three colours: surfaces are the background a little lighter or darker, and every text is moved towards
// white or black until it can be read on everything it is used on (4.5:1, web/dev/check-contrast.mjs).
//
// What was chosen counts first. White letters on a medium blue stay white (3:1 is enough there): the surfaces get
// darker instead. And the accent has two tokens: --accent-fill is the chosen colour itself, for buttons, switches and
// counters, with --accent-text on it and --accent-edge around it; --accent is for letters, signs and frames, and so is
// a tone of it that can be seen.
//
//   Theme.READY            [{id, bg, ink, accent}]
//   Theme.set(prefs.dock)  Theme.host(app.host)
//   Theme.now              {id, own, bg, ink, accent}: the theme and its colours; own: some of them were chosen;
//                          moved: the chosen text could not be read and is "lighter" or "darker" now or, when it is
//                          a wholly different one, "light" or "dark"; movedAccent: letters have another accent;
//                          bare: the contrast that is enough for letters right on the background
//   Theme.name(color)      the colour of a person's name on this background
//   Theme.onchange(fn)
//   Theme.first            the preferences the page came with
(function () {
  'use strict';
  const C = window.Colors;

  const READY = [
    { id: 'dark', bg: '#0c0c0d', ink: '#eeeef0', accent: '#a3e635' },
    { id: 'black', bg: '#000000', ink: '#f2f2f4', accent: '#e4e4e8' },
    { id: 'graphite', bg: '#26272b', ink: '#ececf0', accent: '#f2bc73' },
    { id: 'blue', bg: '#0f1a2b', ink: '#e4ecf7', accent: '#70b5fc' },
    { id: 'violet', bg: '#1a1429', ink: '#ece6f8', accent: '#b69cff' },
    { id: 'green', bg: '#10201a', ink: '#e2f0e8', accent: '#5fd6a0' },
    { id: 'beige', bg: '#f3eadb', ink: '#33291c', accent: '#824c12' },
    { id: 'light', bg: '#f3f3f4', ink: '#19191b', accent: '#456f0d' },
  ];
  // Signs keep their colours in every theme and are only made readable: as in css/ui.css, on dark and on light.
  const SIGNS = {
    dark: { ok: '#3dd68c', warn: '#f5b94a', danger: '#f2747e', yt: '#ff4e45', tw: '#a970ff', kk: '#53fc18' },
    light: { ok: '#0f7145', warn: '#8e5a00', danger: '#bf2424', yt: '#f5362d', tw: '#9146ff', kk: '#289e00' },
  };

  // A little more than has to be: colours are rounded on their way into the page.
  const ENOUGH = 4.56;
  const HARDLY = 3.06; // the least for letters somebody has chosen, and for signs
  // places: [{ on, enough }], a colour and the contrast that letters need there.
  const readable = (color, places) => C.legible(color, places.map(p => p.on), places.map(p => p.enough));
  // Whether anybody would see that these are two colours.
  const differ = (a, b) => { const x = C.toLab(C.parse(a)), y = C.toLab(C.parse(b)); return Math.hypot(x[0] - y[0], x[1] - y[1], x[2] - y[2]) > 0.03; };
  const isGrey = c => { const lab = C.toLab(c); return Math.hypot(lab[1], lab[2]) < 0.03; };

  // Dark letters or light ones? Whatever reads better, unless a text was clearly meant to be the other kind and can
  // still be read.
  function wantsDark(bg, ink) {
    const better = C.ratio(bg, C.BLACK) > C.ratio(bg, C.WHITE);
    if (!ink || C.ratio(ink, bg) < 2) return better;
    const dark = C.luminance(ink) < C.luminance(bg);
    return C.ratio(bg, dark ? C.BLACK : C.WHITE) >= HARDLY ? dark : better;
  }

  // Everything css/ui.css has a colour for: { tokens: { name: colour }, light, bare, names }.
  //   light  dark letters on light surfaces
  //   bare   the contrast that is enough right on the background
  //   names  the places where names stand
  function tokens(theme) {
    const bg = C.parse(theme.bg), wish = C.parse(theme.ink), fill = C.parse(theme.accent);
    const light = wantsDark(bg, wish);
    const end = light ? C.BLACK : C.WHITE;
    // Not even black or white gets the full contrast on the background: the letters stay because they were chosen.
    const kept = C.ratio(bg, end) < ENOUGH;
    const bare = kept ? HARDLY : ENOUGH;
    // Surfaces differ from the background by a step. Where that would leave too little contrast (a background of
    // medium brightness), they go the other way, away from the colour of the texts.
    const far = C.ratio(C.step(bg, light ? -0.075 : 0.18), end) >= 7;
    const steps = light
      ? (far ? { panel: 0.035, raised: -0.013, hover: -0.045, hoverRaised: -0.07, border: -0.082, borderSoft: -0.038, field: 0.035 }
        : { panel: 0.04, raised: 0.075, hover: 0.11, hoverRaised: 0.14, border: 0.13, borderSoft: 0.075, field: 0.05 })
      : (far ? { panel: 0.047, raised: 0.1, hover: 0.145, hoverRaised: 0.185, border: 0.15, borderSoft: 0.1, field: 0.014 }
        : { panel: -0.045, raised: -0.09, hover: -0.13, hoverRaised: -0.16, border: -0.14, borderSoft: -0.09, field: -0.06 });
    const s = {};
    // Next to black the same step is hardly seen: surfaces start from almost black.
    const lift = light ? 0 : Math.max(0, 0.13 - C.toLab(bg)[0]);
    // Letters that are only just readable on the background need surfaces where there is room for quieter ones, too.
    let away = 0;
    while (kept && Math.abs(away) < 0.5 && C.ratio(C.step(bg, steps.panel + away), end) < 5.6) away += light ? 0.01 : -0.01;
    for (const k of Object.keys(steps)) s[k] = C.step(bg, steps[k] + away + (k === 'field' ? 0 : lift));
    const place = on => ({ on, enough: on === bg ? bare : ENOUGH });
    const plain = [bg, s.panel, s.raised, s.field].map(place);
    const hover = place(s.hover);
    const areas = plain.concat([hover, place(s.hoverRaised), place(s.border)]);
    const signs = SIGNS[light ? 'light' : 'dark'];

    // A colour as it can be read, and the faint tint that it is written on.
    function pair(color, share) {
      let c = readable(color, plain), part = share;
      const tints = () => plain.map(p => ({ on: C.over(C.seen(color, part), p.on), enough: p.enough }));
      const reads = letter => tints().every(p => C.ratio(letter, p.on) >= p.enough);
      for (let i = 0; i < 40 && !reads(c); i++) {
        // With little room for letters, less tint comes before another tone.
        const fainter = kept && part > 0.06;
        if (!fainter) c = readable(c, tints());
        if (fainter || i > 4) part *= 0.8;
      }
      // Whatever else is written on it can be black or white at most.
      while (part > 0.01 && !reads(end)) part *= 0.8;
      return { c, soft: C.seen(color, part), tints: tints() };
    }
    const accent = pair(fill, 0.13);
    const ok = pair(C.parse(signs.ok), 0.13), warn = pair(C.parse(signs.warn), 0.14), danger = pair(C.parse(signs.danger), light ? 0.09 : 0.14);
    const tinted = [].concat(accent.tints, ok.tints, warn.tints, danger.tints);
    // White letters on a light background become black ones, not the lightest grey that can be read.
    let ink = readable(wish, areas.concat(tinted));
    if (ink !== wish && isGrey(wish)) ink = C.legible(wish, areas.concat(tinted).map(p => p.on), 9);
    const quiet = part => C.mix(ink, bg, part);
    const muted = readable(quiet(0.33), plain.concat([hover], tinted));
    const faint = readable(quiet(0.42), plain.concat([hover]));

    // Letters on a filled button, and the button under the pointer: away from the colour of the letters.
    function filled(c) {
      const dark = C.ratio(c, C.BLACK) >= C.ratio(c, C.WHITE);
      const over = C.step(c, dark ? 0.045 : -0.05);
      return { hover: over, letters: readable(dark ? C.toned(c, -90) : C.WHITE, [c, over].map(place)) };
    }
    const button = filled(fill), alarm = filled(danger.c);
    // A yellow button on white is hardly seen: it gets an outline.
    const edge = C.least(fill, plain.map(p => p.on)) >= HARDLY ? fill : accent.c;

    // Messages that pop up are dark on a light theme and a step lighter on a dark one.
    const lab = C.toLab(bg);
    const toast = light ? C.fromLab([0.26, lab[1] * 0.6, lab[2] * 0.6]) : C.step(bg, far ? 0.135 + lift : -0.2);
    const onToast = v => C.hex(readable(C.parse(v), [toast, C.over([255, 255, 255, 0.1], toast)].map(place)));
    const sign = v => C.hex(C.legible(C.parse(v), plain.map(p => p.on), 3.05));
    const set = {
      bg, panel: s.panel, raised: s.raised, hover: s.hover, 'hover-raised': s.hoverRaised, border: s.border, 'border-soft': s.borderSoft, field: s.field,
      text: ink, muted, faint,
      accent: accent.c, 'accent-soft': accent.soft, 'accent-line': C.seen(accent.c, 0.45),
      'accent-fill': fill, 'accent-hover': button.hover, 'accent-text': button.letters, 'accent-edge': edge,
      ok: ok.c, warn: warn.c, danger: danger.c, 'ok-soft': ok.soft, 'warn-soft': warn.soft, 'danger-soft': danger.soft,
      'danger-hover': alarm.hover, 'danger-text': alarm.letters,
      track: C.fromLab([Math.min(0.82, lab[0] + (light ? -0.15 : 0.2)), lab[1], lab[2]]),
      scroll: C.seen(muted, 0.28), 'scroll-hover': C.seen(muted, 0.48),
      'toast-bg': toast, skeleton: s.raised,
    };
    const out = { light, bare, names: plain.slice(0, 2), tokens: {} };
    for (const k of Object.keys(set)) out.tokens[k] = C.css(set[k]);
    for (const k of ['yt', 'tw', 'kk']) out.tokens[k] = sign(signs[k]);
    Object.assign(out.tokens, { 'toast-text': onToast('#f2f2f4'), 'toast-muted': onToast('#c4c4c9'), 'toast-accent': onToast(theme.accent),
      'toast-ok': onToast('#4adb8b'), 'toast-danger': onToast('#ff8080') });
    out.tokens.chev = 'url("data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="' + C.hex(muted) +
      '" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M6.5 9.5l5.5 5.5 5.5-5.5"/></svg>') + '")';
    return out;
  }

  const Theme = window.Theme = { READY, tokens };
  if (typeof document === 'undefined') return; // web/dev/check-contrast.mjs wants only the colours

  const root = document.documentElement;
  // In a frame of ours (the settings in the panel, the sample in the settings) the browser would answer with the theme
  // of the page around it, whatever the system is. So the outermost page is asked.
  function outermost() {
    let page = window;
    try { while (page.parent !== page && page.parent.Theme) page = page.parent; } catch (e) { /* somebody else's page */ }
    return page;
  }
  const system = outermost().matchMedia('(prefers-color-scheme: light)');
  let host = null, chosen = {}, names = new Map(), places = [], shown = '';
  const listeners = new Set();
  let set = []; // the tokens written on the page

  // OBS says what it looks like; a page in a browser goes by the system. Inside OBS it is dark until told.
  function hostIsLight() {
    if (host && host.kind === 'obs') return host.dark === false;
    if (!host && /OBS\//.test(navigator.userAgent)) return false;
    return system.matches;
  }
  function apply() {
    const ready = READY.find(x => x.id === chosen.theme) || READY.find(x => x.id === (hostIsLight() ? 'light' : 'dark'));
    const own = ['bg', 'ink', 'accent'].filter(k => C.parse(chosen[k]));
    const theme = Object.assign({}, ready);
    for (const k of own) theme[k] = chosen[k].toLowerCase();
    // A text that was not chosen follows a background that was: dark letters on a light one.
    const bg = C.parse(theme.bg), dark = wantsDark(bg);
    if (!own.includes('ink') && dark !== wantsDark(C.parse(ready.bg))) theme.ink = READY.find(x => x.id === (dark ? 'light' : 'dark')).ink;
    const key = JSON.stringify(theme) + own;
    if (key === shown) return;
    shown = key;
    names = new Map();
    const css = !own.length && (ready.id === 'dark' || ready.id === 'light'); // those are in css/ui.css
    const all = tokens(theme), made = css ? {} : all.tokens;
    places = all.names;
    if (all.light) root.dataset.theme = 'light'; else delete root.dataset.theme;
    for (const k of set) if (!(k in made)) root.style.removeProperty('--' + k);
    set = Object.keys(made);
    for (const k of set) root.style.setProperty('--' + k, made[k]);
    root.style.backgroundColor = theme.bg; // there before the stylesheets are
    let moved = '';
    if (own.includes('ink') && differ(all.tokens.text, theme.ink)) {
      const [text, wish] = [all.tokens.text, theme.ink].map(C.parse), far = C.ratio(text, wish) >= 7;
      moved = C.luminance(text) < C.luminance(wish) ? (far ? 'dark' : 'darker') : far ? 'light' : 'lighter';
    }
    Theme.now = Object.assign(theme, { own: own.length > 0, light: all.light, bare: all.bare, moved,
      movedAccent: own.includes('accent') && differ(all.tokens.accent, theme.accent) });
    for (const fn of listeners) fn(Theme.now);
  }

  Theme.set = dock => { chosen = dock && typeof dock === 'object' ? dock : {}; apply(); };
  Theme.host = h => { if (h && typeof h === 'object') { host = h; apply(); } };
  Theme.onchange = fn => { listeners.add(fn); return () => listeners.delete(fn); };
  // Names stand on the background and, in "on screen", on a surface. They repeat all the time: remembered.
  Theme.name = color => {
    let out = names.get(color);
    if (!out) {
      out = C.hex(readable(C.parse(color) || [158, 231, 183, 1], places));
      if (names.size > 600) names.delete(names.keys().next().value);
      names.set(color, out);
    }
    return out;
  };
  system.addEventListener('change', apply);
  // The outermost page would go on calling a frame that is gone.
  if (window.parent !== window) window.addEventListener('pagehide', () => system.removeEventListener('change', apply));

  let first = {};
  try { first = JSON.parse((document.querySelector('meta[name="theme"]') || {}).content || '{}'); } catch (e) { /* the page is as OBS is */ }
  host = first.host || null;
  Theme.first = first.dock || {};
  Theme.set(Theme.first);
})();
