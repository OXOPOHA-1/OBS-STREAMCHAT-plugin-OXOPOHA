# web/: the pages of Stream Chat

Three pages, embedded into the plugin and shown inside OBS:

| Page | Where it shows | Script |
|---|---|---|
| `overlay.html` (`/overlay`) | the chat on stream, for streaming software other than OBS | `js/overlay.js`; for styles with their own CSS `js/overlay-page.js` |
| `dock.html` (`/dock`) | the streamer's own chat (an OBS dock); settings open over it | `js/dock.js` |
| `settings.html` (`/settings`) | all settings; the dock embeds it with `?embedded=1` | `js/settings.js` + `js/settings/<section>.js` |

Plain HTML, CSS and JavaScript: no framework, no build step, nothing loaded from the internet.
Scripts are classic `<script src>` tags in dependency order, one global per file.

## Organisation

```
css/ui.css        design system: tokens and components (.btn, .switch, .seg, .card, .row, .menu, .toast…)
css/chat.css      how messages look, overlay and dock (stable classes listed at the top)
css/dock.css  css/settings.css  css/settings-filters.css  css/settings-look.css
js/i18n.js        I18n: dictionaries, plurals, data-i18n attributes, dates
js/api.js         Api: every request and the event stream, toasts, menus
js/icons.js       Icons: inline SVG icons and platform marks
js/filters.js     StreamFilters: profanity and replacement matching (shared with the engine's rules)
js/chat-core.js   Chat: the message list engine used by the dock and by styles with their own CSS
js/stage-view.js  StageView: a chat drawn by the program, on a canvas of any page (previews, the overlay)
js/look/          the designer of chat looks: its parts, controls, gallery and moving picture
js/settings/      one file per settings section, each calls Settings.register({...})
locale/<lang>/<area>.json   areas: common, chat, dock, settings, filters, look (ru, uk and en, same keys)
fonts/            Monocraft (the "Pixel" style), SIL Open Font License
dev/              mock engine, screenshot tool, style guide, dictionary check; never embedded
```

## Contracts

In short:

- **Text.** Every visible string comes from `I18n.t` / `I18n.n` or a `data-i18n*` attribute.
  One key per whole sentence; Russian and English files have identical keys
  (`node web/dev/check-locales.mjs` checks keys and `{placeholders}`).
- **Requests.** Only through `Api.get` / `Api.post` / `Api.postRaw` / `Api.events`. They never
  throw: the caller shows `r.error`, and `r.offline` means the engine cannot be reached.
  Pages keep working while the engine is away and recover by themselves when it returns.
- **Settings sections** render into their own element, subscribe with `ctx.on` (removed
  automatically when the section closes) and clear their own timers in `unmount`.
- **Viewer text** (names, messages, titles of streams) reaches the DOM only through `textContent`
  or attribute setters. `innerHTML` is used once, for the constant icon markup in `icons.js`.
- **Calm.** No animation longer than 180 ms, none that loops; lists and caches are bounded.

## Compatibility rule

OBS 30 embeds **Chromium 103**. Everything here must work there: no CSS nesting, `:has()`,
container queries, `color-mix()`, `@layer`, `text-wrap`, subgrid, individual `translate`/`scale`
properties or media-query range syntax; no JavaScript newer than ES2022 (no `findLast`,
`toSorted`, `Object.groupBy`, `Promise.withResolvers`, Popover API). `scrollbar-width` is ignored
there, so pair it with `::-webkit-scrollbar` rules. Pages must also work at 280 px width and with
OBS in the background (timers are throttled: never rely on their accuracy).

## Running against the mock engine

```
node web/dev/mock-server.mjs --port 8100
```

Open `http://127.0.0.1:8100/` for links to every page. Switches in the page address:
`?lang=ru|uk|en`, `?theme=light`, `?scenario=calm|busy|empty`, `?account=out|pending|in`,
`?offline=1`, `?fail=1`, `?host=standalone`, `?firstrun=1`; the overlay also takes `?style=<id>`
and any look key. Use ports 8100-8199 (4777-4780 belong to the real app).

Screenshots with headless Edge: `node web/dev/shot.mjs --url "<url>" --out <file.png> --width 320,420,1100`
(see `dev/README.md`). Edge is newer than Chromium 103 and will not warn about new features:
check them by hand.
