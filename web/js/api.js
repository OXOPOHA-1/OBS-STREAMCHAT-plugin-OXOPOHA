// Talking to the engine: JSON requests, the event stream, and the shared toast and menu.
// Depends on I18n (for texts) and Icons (optional).
(function () {
  'use strict';

  const tr = (key, fallback, params) => {
    const I = window.I18n;
    const s = I ? I.t(key, params) : key;
    return s === key ? fallback : s;
  };
  const offlineText = () => tr('common.offline', 'No connection to Stream Chat. It reconnects by itself.');

  async function request(path, init, timeoutMs) {
    const ac = new AbortController();
    let late = false;
    const timer = setTimeout(() => { late = true; ac.abort(); }, timeoutMs);
    // The connection is fine, only the answer is missing. An action may have been carried out all
    // the same, so repeating it blindly could do it twice.
    const lateReply = () => ({
      ok: false,
      late: true,
      error: init.method === 'GET'
        ? tr('common.error.generic', 'Something went wrong. Try again.')
        : tr('common.error.late', 'No answer yet. Check whether it worked before you try again.'),
    });
    let res;
    try {
      res = await fetch(path, Object.assign({ cache: 'no-store', signal: ac.signal }, init));
    } catch (e) {
      clearTimeout(timer);
      return late ? lateReply() : { ok: false, error: offlineText(), offline: true };
    }
    let data = null;
    try {
      const text = await res.text();
      data = text ? JSON.parse(text) : {};
    } catch (e) {
      data = null;
    } finally {
      clearTimeout(timer);
    }
    if (late && data === null) return lateReply();
    if (!res.ok) {
      const error = data && typeof data.error === 'string' && data.error
        ? data.error : tr('common.error.generic', 'Something went wrong. Try again.');
      return { ok: false, error, status: res.status };
    }
    if (data === null) return { ok: false, error: tr('common.error.generic', 'Something went wrong. Try again.') };
    return data;
  }

  // ---------- toast ----------
  let toastEl = null;
  let toastTimer = 0;
  let toastLeft = 0;
  let toastStarted = 0;
  const TOAST_ICON = { ok: 'check', error: 'alert', info: 'info' };

  function hideToast() {
    clearTimeout(toastTimer);
    toastTimer = 0;
    if (toastEl) toastEl.classList.remove('show');
  }

  function armToast(ms) {
    clearTimeout(toastTimer);
    toastLeft = ms;
    toastStarted = Date.now();
    toastTimer = setTimeout(hideToast, ms);
  }

  function ensureToast() {
    if (toastEl && toastEl.isConnected) return toastEl;
    toastEl = document.createElement('div');
    toastEl.className = 'toast';
    // Pause while the pointer or the keyboard is on it, so an action button can be reached.
    const pause = () => { if (toastTimer) { clearTimeout(toastTimer); toastTimer = 0; toastLeft -= Date.now() - toastStarted; } };
    const resume = () => { if (toastEl.classList.contains('show') && !toastTimer) armToast(Math.max(1500, toastLeft)); };
    toastEl.addEventListener('mouseenter', pause);
    toastEl.addEventListener('mouseleave', resume);
    toastEl.addEventListener('focusin', pause);
    toastEl.addEventListener('focusout', resume);
    document.body.appendChild(toastEl);
    return toastEl;
  }

  function toast(text, opts) {
    const o = opts || {};
    const kind = o.kind === 'error' || o.kind === 'ok' ? o.kind : 'info';
    const el = ensureToast();
    el.textContent = '';
    el.className = 'toast toast-' + kind;
    el.setAttribute('role', kind === 'error' ? 'alert' : 'status');
    el.setAttribute('aria-live', kind === 'error' ? 'assertive' : 'polite');
    if (window.Icons) el.appendChild(window.Icons.svg(TOAST_ICON[kind], { size: 18, className: 'toast-icon' }));
    const span = document.createElement('span');
    span.className = 'toast-text';
    span.textContent = String(text == null ? '' : text);
    el.appendChild(span);
    if (o.action && o.action.label) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'btn small ghost toast-action';
      b.textContent = o.action.label;
      b.addEventListener('click', () => {
        hideToast();
        try { o.action.run(); } catch (e) { console.error(e); }
      });
      el.appendChild(b);
    }
    const x = document.createElement('button');
    x.type = 'button';
    x.className = 'btn icon small ghost toast-close';
    x.setAttribute('aria-label', tr('common.close', 'Close'));
    if (window.Icons) x.appendChild(window.Icons.svg('close', { size: 16 }));
    x.addEventListener('click', hideToast);
    el.appendChild(x);
    // Restart the entrance only when the toast was hidden: replacing one in place stays calm.
    void el.offsetWidth;
    el.classList.add('show');
    armToast(o.duration || (kind === 'error' ? 7000 : 4000));
  }

  // ---------- clipboard ----------
  // The embedded browser of OBS may refuse the clipboard: then copy through a hidden field.
  async function copyText(text) {
    const s = String(text == null ? '' : text);
    try { await navigator.clipboard.writeText(s); return true; } catch (e) { /* the old way below */ }
    const back = document.activeElement;
    const ta = document.createElement('textarea');
    ta.style.cssText = 'position:fixed;opacity:0;top:0;left:0';
    ta.value = s;
    document.body.appendChild(ta);
    ta.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
    ta.remove();
    if (back && back.isConnected && back.focus) back.focus({ preventScroll: true });
    return ok;
  }

  // ---------- popup menu (keyboard navigable) ----------
  // items: [{ label, icon?, run, danger?, disabled?, checked?, hint? } | '-' | { heading }]
  let openMenu = null;

  function menu(anchor, items, opts) {
    const o = opts || {};
    if (openMenu) openMenu.close(false);
    const el = document.createElement('div');
    el.className = 'menu';
    el.setAttribute('role', 'menu');
    if (o.label) el.setAttribute('aria-label', o.label);
    const buttons = [];
    for (const it of items || []) {
      if (!it) continue;
      if (it === '-') {
        const s = document.createElement('div');
        s.className = 'menu-sep';
        s.setAttribute('role', 'separator');
        el.appendChild(s);
        continue;
      }
      if (it.heading) {
        const h = document.createElement('div');
        h.className = 'menu-label';
        h.textContent = it.heading;
        el.appendChild(h);
        continue;
      }
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'menu-item' + (it.danger ? ' danger' : '');
      b.setAttribute('role', it.checked != null ? 'menuitemcheckbox' : 'menuitem');
      if (it.checked != null) b.setAttribute('aria-checked', String(!!it.checked));
      b.tabIndex = -1;
      if (it.disabled) b.disabled = true;
      if (it.icon && window.Icons) b.appendChild(window.Icons.svg(it.icon, { size: 18 }));
      else if (it.checked != null && window.Icons) {
        const c = window.Icons.svg('check', { size: 18 });
        if (!it.checked) c.style.visibility = 'hidden';
        b.appendChild(c);
      }
      const t = document.createElement('span');
      t.className = 'menu-text';
      t.textContent = it.label;
      if (it.hint) {
        const h = document.createElement('small');
        h.textContent = it.hint;
        t.appendChild(h);
      }
      b.appendChild(t);
      b.addEventListener('click', () => {
        api.close(true);
        if (typeof it.run === 'function') {
          try { it.run(); } catch (e) { console.error(e); }
        }
      });
      el.appendChild(b);
      buttons.push(b);
    }
    const live = () => buttons.filter(b => !b.disabled);
    const focusAt = i => { const l = live(); if (l.length) l[(i + l.length) % l.length].focus(); };

    el.addEventListener('keydown', e => {
      const l = live();
      const i = l.indexOf(document.activeElement);
      if (e.key === 'ArrowDown') { e.preventDefault(); focusAt(i + 1); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); focusAt(i < 0 ? -1 : i - 1); }
      else if (e.key === 'Home') { e.preventDefault(); focusAt(0); }
      else if (e.key === 'End') { e.preventDefault(); focusAt(-1); }
      else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); api.close(true); }
      else if (e.key === 'Tab') { api.close(false); }
      else if (e.key.length === 1 && /\S/.test(e.key)) {
        const k = e.key.toLowerCase();
        const start = i + 1;
        for (let n = 0; n < l.length; n++) {
          const b = l[(start + n) % l.length];
          if ((b.textContent || '').trim().toLowerCase().startsWith(k)) { b.focus(); break; }
        }
      }
    });

    document.body.appendChild(el);
    // Place below the anchor (or above when there is no room), inside the window. `at`: where the mouse is.
    const r = o.at ? { left: o.at.x, right: o.at.x, top: o.at.y, bottom: o.at.y - 2 } : anchor.getBoundingClientRect();
    const w = el.offsetWidth, h = el.offsetHeight;
    const vw = document.documentElement.clientWidth, vh = document.documentElement.clientHeight;
    let left = o.at || o.align === 'start' ? r.left : r.right - w;
    left = Math.max(8, Math.min(left, vw - w - 8));
    let top = r.bottom + 4;
    if (top + h > vh - 8 && r.top - h - 4 >= 8) top = r.top - h - 4;
    top = Math.max(8, Math.min(top, vh - h - 8));
    el.style.left = left + 'px';
    el.style.top = top + 'px';
    if (!o.at) anchor.setAttribute('aria-expanded', 'true');

    const outside = e => { if (!el.contains(e.target) && (o.at || !anchor.contains(e.target))) api.close(false); };
    const onBlurWin = () => api.close(false);
    document.addEventListener('pointerdown', outside, true);
    window.addEventListener('blur', onBlurWin);
    window.addEventListener('resize', onBlurWin);

    const api = {
      el,
      close(returnFocus) {
        if (openMenu !== api) return;
        openMenu = null;
        document.removeEventListener('pointerdown', outside, true);
        window.removeEventListener('blur', onBlurWin);
        window.removeEventListener('resize', onBlurWin);
        if (!o.at) anchor.setAttribute('aria-expanded', 'false');
        el.remove();
        if (returnFocus && anchor.isConnected) anchor.focus({ preventScroll: true });
        if (typeof o.onclose === 'function') o.onclose();
      },
    };
    openMenu = api;
    if (o.focus !== false) focusAt(0);
    return api;
  }

  // ---------- the right mouse button ----------
  // What can be done with the thing under the mouse. The menu of the browser (back, reload, inspect) is of no use in a dock;
  // it stays only where text is typed, for the sake of "paste".
  const things = new WeakMap(); // element → () => items
  const menuOn = (el, items) => { things.set(el, items); return el; };
  const TYPED = 'textarea, [contenteditable], input:not([type=range]):not([type=checkbox]):not([type=radio]):not([type=color]):not([type=file]):not([type=button])';
  // Once for a page. `rest(found)`: what follows below the items of a thing, or stands alone where there is none.
  function rightClicks(rest) {
    document.addEventListener('contextmenu', e => {
      if (e.defaultPrevented) return;
      const from = e.target.closest ? e.target : document.body;
      if (from.closest(TYPED)) return;
      e.preventDefault();
      if (from.closest('.menu')) return;
      let list = [], anchor = null;
      const picked = getSelection();
      if (picked && !picked.isCollapsed && picked.containsNode(from, true)) {
        const text = String(picked);
        list = [{ label: window.I18n.t('common.copy'), icon: 'copy', run: () => copyText(text) }];
      }
      for (let el = from; el && !list.length; el = el.parentElement) {
        const items = things.get(el);
        list = ((items && items()) || []).filter(Boolean);
        anchor = el;
      }
      rightMenu(anchor || from, e, list, rest);
    });
  }
  function rightMenu(anchor, e, list, rest) {
    const more = ((rest && rest(list.length > 0)) || []).filter(Boolean);
    const all = list.length && more.length ? list.concat('-', more) : list.concat(more);
    if (all.length) menu(anchor, all, { at: { x: e.clientX, y: e.clientY } });
    else if (openMenu) openMenu.close(false);
  }

  // ---------- event stream ----------
  // A WebSocket carries the events. The browser allows only six ordinary connections to one
  // address, for all of its pages together, so event streams would let six chats use up everything
  // and the seventh page would stay blank. An EventSource is the way back when the WebSocket does
  // not get through.
  const FIRST_RETRY = 250;
  const MAX_RETRY = 10000;
  const OPEN_TIMEOUT = 10000;
  const SOCKET_TRIES = 2;

  function openSocket(path, names, on) {
    const url = new URL(path, document.baseURI);
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(url.href);
    const slow = setTimeout(() => ws.close(), OPEN_TIMEOUT);
    ws.onopen = () => { clearTimeout(slow); on.open(); };
    ws.onmessage = e => {
      let msg;
      try { msg = JSON.parse(e.data); } catch (err) { return; }
      if (msg && names.includes(msg.e)) on.event(msg.e, msg.d);
    };
    ws.onclose = () => { clearTimeout(slow); on.down(); };
    return () => { clearTimeout(slow); ws.close(); };
  }

  function openStream(path, names, on) {
    const es = new EventSource(path);
    for (const n of names) {
      es.addEventListener(n, e => {
        let data;
        try { data = JSON.parse(e.data); } catch (err) { return; }
        on.event(n, data);
      });
    }
    es.onopen = on.open;
    // Closed for good: the next attempt starts with the WebSocket again.
    es.onerror = () => { es.close(); on.down(); };
    return () => es.close();
  }

  function events(params, handlers) {
    const p = Object.assign({}, params);
    const release = !!p.releaseWhenHidden;
    delete p.releaseWhenHidden;
    const qs = new URLSearchParams();
    for (const k of Object.keys(p)) {
      const v = p[k];
      if (v == null || v === false || v === '') continue;
      qs.set(k, v === true ? '1' : String(v));
    }
    const url = '/events' + (qs.toString() ? '?' + qs.toString() : '');
    const h = handlers || {};
    const names = Object.keys(h).filter(n => n[0] !== '$' && typeof h[n] === 'function');

    let conn = null; // { close } of the current connection or attempt
    let state = 'new'; // new | open | down
    let stopped = false;
    let timer = 0;
    let delay = FIRST_RETRY;
    let failedSockets = 0; // attempts in a row that ended before they opened

    const call = (name, data) => {
      const fn = h[name];
      if (typeof fn !== 'function') return;
      try { fn(data); } catch (e) { console.error(e); }
    };

    function connect() {
      if (stopped || conn) return;
      clearTimeout(timer);
      timer = 0;
      const socket = failedSockets < SOCKET_TRIES;
      const me = { close: null };
      let opened = false;
      const on = {
        open() {
          if (conn !== me) return;
          opened = true;
          failedSockets = 0;
          delay = FIRST_RETRY;
          if (state !== 'open') { state = 'open'; call('$open'); }
        },
        event(name, data) { if (conn === me) call(name, data); },
        down() {
          if (conn !== me) return;
          conn = null;
          failedSockets = socket && !opened ? failedSockets + 1 : 0;
          timer = setTimeout(connect, delay);
          delay = Math.min(delay * 2, MAX_RETRY);
          if (state !== 'down') { state = 'down'; call('$close'); }
        },
      };
      conn = me;
      try { me.close = (socket ? openSocket : openStream)(url, names, on); } catch (e) { on.down(); }
    }

    function release_() {
      clearTimeout(timer);
      timer = 0;
      const c = conn;
      conn = null;
      if (c) c.close();
    }

    const onVis = () => {
      if (document.visibilityState === 'hidden') release_();
      else connect();
    };
    if (release) document.addEventListener('visibilitychange', onVis);
    if (!release || document.visibilityState !== 'hidden') connect();

    return {
      close() {
        stopped = true;
        if (release) document.removeEventListener('visibilitychange', onVis);
        release_();
      },
    };
  }

  const JSON_HEADERS = { 'Content-Type': 'application/json' };

  // The news that a version is out, until somebody closes it. Every window of the program knows that.
  const release = {
    KEY: 'streamchat.release',
    fresh(version) {
      if (!version) return '';
      try { return localStorage.getItem(this.KEY) === version ? '' : version; } catch (e) { return version; }
    },
    hide(version) { try { localStorage.setItem(this.KEY, version); } catch (e) { /* until the next start */ } },
  };

  window.Api = {
    release,
    get(path) { return request(path, { method: 'GET' }, 10000); },
    post(path, body) {
      return request(path, { method: 'POST', headers: JSON_HEADERS, body: JSON.stringify(body === undefined ? {} : body) }, 15000);
    },
    postRaw(path, body, contentType) {
      return request(path, { method: 'POST', headers: { 'Content-Type': contentType || 'application/octet-stream' }, body }, 120000);
    },
    events,
    toast,
    hideToast,
    copyText,
    menuOn,
    rightClicks,
    rightMenu,
    menu,
    closeMenu() { if (openMenu) openMenu.close(false); },
  };
})();
