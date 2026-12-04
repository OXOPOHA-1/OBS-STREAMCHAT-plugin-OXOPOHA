# web/dev: helpers for working on the pages (never embedded)

1. Mock engine: `node web/dev/mock-server.mjs --port 8100` (Node 24, ports 8100-8199), then open `http://127.0.0.1:8100/` for links; page switches: `?lang=ru|en&theme=light&scenario=calm|busy|empty&account=out|pending|in&offline=1&fail=1&host=standalone&firstrun=1`. It stops on Ctrl+C or when stdin closes (`--ignore-stdin` to keep it running in the background).
2. Screenshot: `node web/dev/shot.mjs --url "http://127.0.0.1:8100/dock?scenario=busy" --out D:\shots\dock.png --width 320,420,1100 --theme light [--wait 800|"#selector"] [--eval "js"] [--full] [--profile D:\scratch\edge]`; it prints page errors, closes Edge, kills every msedge of its profile and deletes the profile.
3. Style guide: `http://127.0.0.1:8100/dev/styleguide.html` shows every `css/ui.css` component, the icons and the plural forms, with theme and language switches.
4. Dictionaries: `node web/dev/check-locales.mjs` fails when en and ru differ in keys or `{placeholders}`.
5. Edge must run `--inprivate` (shot.mjs does): a fresh profile otherwise opens the sync sign-in dialog, which cancels every navigation.
