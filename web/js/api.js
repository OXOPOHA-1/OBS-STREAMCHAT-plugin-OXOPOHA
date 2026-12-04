// Talking to the engine: JSON requests, the event stream, and the shared toast and menu.
// Contract: the design notes ("ui-design", kept outside this repository), "Api". Depends on I18n (for texts) and Icons (optional).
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
    const timer = setTimeout(() => ac.abort(), timeoutMs);
    let res;
    try {
      res = await fetch(path, Object.assign({ cache: 'no-store', signal: ac.signal }, init));
    } catch (e) {
      clearTimeout(timer);
      return { ok: false, error: offlineText(), offline: true };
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
    // Place below the anchor (or above when there is no room), inside the window.
    const r = anchor.getBoundingClientRect();
    const w = el.offsetWidth, h = el.offsetHeight;
    const vw = document.documentElement.clientWidth, vh = document.documentElement.clientHeight;
    let left = o.align === 'start' ? r.left : r.right - w;
    left = Math.max(8, Math.min(left, vw - w - 8));
    let top = r.bottom + 4;
    if (top + h > vh - 8 && r.top - h - 4 >= 8) top = r.top - h - 4;
    top = Math.max(8, Math.min(top, vh - h - 8));
    el.style.left = left + 'px';
    el.style.top = top + 'px';
    anchor.setAttribute('aria-expanded', 'true');

    const outside = e => { if (!el.contains(e.target) && !anchor.contains(e.target)) api.close(false); };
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
        anchor.setAttribute('aria-expanded', 'false');
        el.remove();
        if (returnFocus && anchor.isConnected) anchor.focus();
        if (typeof o.onclose === 'function') o.onclose();
      },
    };
    openMenu = api;
    if (o.focus !== false) focusAt(0);
    return api;
  }

  // ---------- event stream ----------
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

    let es = null;
    let state = 'new'; // new | open | down
    let stopped = false;
    let timer = 0;
    let delay = 1000;

    const call = (name, data) => {
      const fn = h[name];
      if (typeof fn !== 'function') return;
      try { fn(data); } catch (e) { console.error(e); }
    };

    function down() {
      if (state !== 'down') { state = 'down'; call('$close'); }
    }

    function connect() {
      if (stopped || es) return;
      clearTimeout(timer);
      timer = 0;
      const src = new EventSource(url);
      es = src;
      for (const n of names) {
        src.addEventListener(n, e => {
          let data;
          try { data = JSON.parse(e.data); } catch (err) { return; }
          call(n, data);
        });
      }
      src.onopen = () => {
        delay = 1000;
        if (state !== 'open') { state = 'open'; call('$open'); }
      };
      src.onerror = () => {
        if (src !== es) return;
        down();
        // CLOSED means the browser gave up (bad status or type): retry ourselves, slowing down.
        if (src.readyState === 2) {
          src.close();
          es = null;
          timer = setTimeout(connect, delay);
          delay = Math.min(delay * 2, 10000);
        }
      };
    }

    function release_() {
      clearTimeout(timer);
      timer = 0;
      if (es) { es.close(); es = null; }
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

  window.Api = {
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
    menu,
    closeMenu() { if (openMenu) openMenu.close(false); },
  };
})();
