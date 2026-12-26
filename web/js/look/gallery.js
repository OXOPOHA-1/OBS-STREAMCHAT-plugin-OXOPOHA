// The gallery of chat styles: a picture of each, its sets of colours as dots, one click and the chat has it.
//
// LookGallery.create(env) → { el, sync(), show(gently), destroy() }. `env`:
//   data()             { styles, presets, groups } as GET /api/styles gives them
//   current()          the reference of the style in use ("cards", "cards/rose", "u_1a2b")
//   use(ref)           a style was clicked
//   menu(style, from)  opens the menu of a style of the user's own
//   create()  load()   "new from the one in use" and "from a file"
(function () {
  'use strict';
  const { h, icon } = Settings;
  const t = (key, params) => I18n.t('look.' + key, params);
  const SIZE = [280, 224];
  const base = ref => String(ref || '').split('/')[0];

  // The address of a picture. `v` changes with the style, so the browser may keep the rest for good.
  function picture(ref, v) {
    const q = new URLSearchParams({ style: ref, w: SIZE[0], h: SIZE[1], set: 'thumb', v });
    if (window.LookControls.sole) q.set('sole', '1');
    return '/api/styles/picture?' + q;
  }

  // A short sign of what a style looks like: changes when the style does.
  function sign(value) {
    const s = JSON.stringify(value) || '';
    let n = 5381;
    for (let i = 0; i < s.length; i++) n = (n * 33 ^ s.charCodeAt(i)) >>> 0;
    return n.toString(36);
  }
  const build = () => { const m = document.querySelector('meta[name="build"]'); return (m && m.getAttribute('content')) || '0'; };

  function create(env) {

    const box = h('div.lk-gallery');
    // Which group this is stays in view, and leads to all the others.
    const whereName = h('span.ellipsis'), whereCount = h('span.lk-count');
    const where = h('button.lk-where', { type: 'button', 'aria-haspopup': 'menu', title: t('gallery.groups') }, [whereName, whereCount, h('span.grow'), h('span.lk-where-all', { text: t('gallery.all') }), icon('chevron-down', 16)]);
    const bar = h('div.lk-where-bar', where);
    const el = h('div', [h('p.hint.lk-gallery-tell', { text: t('gallery.tell') }), bar, box]);
    let tiles = [];
    let sections = [];
    let drawn = '';
    let now = null;

    const toSection = s => s.el.scrollIntoView({ block: 'start' });
    where.addEventListener('click', () => Api.menu(where, sections.map(s => ({ label: s.name + (s.count ? ' · ' + s.count : ''), checked: s === now, run: () => toSection(s) })), { align: 'start', label: t('gallery.groups') }));
    let looking = 0;
    function look() {
      looking = 0;
      if (!el.isConnected || !sections.length) return;
      // The group most of the picture shows, not the one whose last row is just leaving.
      const top = bar.getBoundingClientRect().bottom, line = top + (window.innerHeight - top) * .35;
      now = sections.filter(s => s.el.getBoundingClientRect().top <= line).pop() || sections[0];
      whereName.textContent = now.name;
      whereCount.textContent = now.count || '';
    }
    const soon = () => { if (!looking) looking = requestAnimationFrame(look); };
    window.addEventListener('scroll', soon, { passive: true });

    // One style. `themes`: its sets of colours, the first one is the style itself.
    function tile(one, own) {
      const refs = [one.id].concat((one.themes || []).map(x => one.id + '/' + x.id));
      let shown = refs.includes(env.current()) ? env.current() : one.id;
      const img = h('img', { alt: '', loading: 'lazy', decoding: 'async', width: SIZE[0], height: SIZE[1], draggable: 'false' });
      const v = own ? sign(one.design || one.look) : build();
      const paint = () => {
        const src = picture(shown, v);
        if (img.getAttribute('src') !== src) img.src = src;
      };
      img.addEventListener('error', () => pic.classList.add('failed'));
      img.addEventListener('load', () => pic.classList.remove('failed'));
      const pic = h('button.lk-style-pic', { type: 'button', on: { click: () => env.use(shown) } }, [img, h('span.lk-style-on', icon('check', 14))]);
      const dots = [];
      if (refs.length > 1) {
        const all = [{ id: '', name: one.first || t('themes.first'), colors: one.colors }].concat(one.themes);
        all.forEach((x, i) => {
          dots.push(h('button.lk-theme', { type: 'button', title: x.name, 'aria-label': one.name + ', ' + x.name,
            on: { click: () => { shown = refs[i]; paint(); env.use(shown); } } },
          h('i', { style: 'background:' + window.LookControls.themeCss(all, x) })));
        });
      }
      const more = own ? h('button.btn.icon.small.ghost', { type: 'button', title: t('style.menu'), 'aria-label': t('style.menu'),
        on: { click: e => env.menu(one, e.currentTarget) } }, icon('more', 16)) : null;
      // All of the card is one thing: a press beside the picture means the picture, too.
      const el = h('div.lk-style', { role: 'listitem', on: { click: e => { if (!e.target.closest('button')) env.use(shown); } } }, [
        pic,
        h('div.lk-style-foot', [h('span.lk-style-name', { text: one.name, title: one.about || one.name }), more]),
        dots.length ? h('div.lk-themes', { role: 'group', 'aria-label': t('themes') }, dots) : null,
      ]);
      Api.menuOn(el, () => env.items(own ? one : null, shown));
      return { el, sync() {
        const now = env.current();
        const on = own ? now === one.id : base(now) === one.id;
        if (on && refs.includes(now)) shown = now;
        paint();
        el.classList.toggle('on', on);
        pic.setAttribute('aria-pressed', String(on));
        pic.setAttribute('aria-label', one.name);
        dots.forEach((d, i) => d.setAttribute('aria-pressed', String(refs[i] === now)));
      } };
    }

    function section(id, name, list, own, more) {
      const grid = h('div.lk-grid', { role: 'list', 'aria-label': name });
      const s = h('section.lk-section', { dataset: { group: id } }, [
        h('div.lk-section-head', [h('h2', { text: name }), more || null]), grid]);
      for (const one of list) {
        const x = tile(one, own);
        tiles.push(x);
        grid.appendChild(x.el);
      }
      box.appendChild(s);
      const one = { el: s, name, count: list.length };
      sections.push(one);
      return s;
    }

    function draw() {
      const { styles, presets, groups } = env.data();
      box.textContent = '';

      tiles = [];
      sections = [];
      const buttons = h('div.lk-section-actions', [
        h('button.btn.small.ghost', { type: 'button', on: { click: () => env.load() } }, [icon('upload', 16), h('span', { text: t('style.fromFile') })]),
      ]);
      // The user's own come first, as soon as there are any.
      const mine = () => section('mine', t('gallery.mine'), styles, true, buttons);
      if (styles.length) mine();
      for (const g of groups) {
        const list = presets.filter(p => p.group === g.id);
        if (list.length) section(g.id, g.name, list, false);
      }
      if (!styles.length) mine().appendChild(h('p.hint', { text: t('gallery.mine.empty') }));
    }

    return {
      el,
      sync() {
        // Another style in use only moves the mark: the tiles stay where they are.
        const { styles, presets, groups } = env.data();
        const now = sign([styles, presets, groups]) + I18n.lang;
        if (now !== drawn) { drawn = now; draw(); }
        for (const x of tiles) x.sync();
        soon();
      },
      // Brings the style in use into view; `gently`: only if it is out of it.
      show(gently) {
        const on = box.querySelector('.lk-style.on');
        if (!on) return;
        const r = on.getBoundingClientRect();
        // The beginning of the page is the better place, if it can be seen from there.
        if (r.bottom + window.scrollY < window.innerHeight) { window.scrollTo(0, 0); return; }
        if (gently && r.top > bar.getBoundingClientRect().bottom && r.bottom < window.innerHeight) return;
        on.scrollIntoView({ block: 'center' });
      },
      destroy() { window.removeEventListener('scroll', soon); cancelAnimationFrame(looking); },
    };
  }

  window.LookGallery = { create, sign, picture: ref => picture(ref, build()) };
})();
