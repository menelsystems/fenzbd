// DOM helpers, icons, toasts, dialogs, popovers, formatting.

export function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  if (props) {
    for (const [k, v] of Object.entries(props)) {
      if (v == null || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'style') el.style.cssText = v;
      else if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2).toLowerCase(), v);
      else if (k in el && k !== 'list' && k !== 'form') el[k] = v;
      else el.setAttribute(k, v === true ? '' : v);
    }
  }
  append(el, kids);
  return el;
}
export function append(el, kids) {
  for (const k of kids.flat(Infinity)) {
    if (k == null || k === false) continue;
    el.append(k instanceof Node ? k : document.createTextNode(String(k)));
  }
  return el;
}
export const $ = (sel, root = document) => root.querySelector(sel);

const ICONS = {
  pause: 'M7 4h3v16H7zM14 4h3v16h-3z', play: 'M7 4l13 8-13 8z', trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6',
  plus: 'M12 5v14M5 12h14', more: 'M5 12h.01M12 12h.01M19 12h.01', grip: 'M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01',
  down: 'M6 9l6 6 6-6', right: 'M9 6l6 6-6 6', top: 'M5 4h14M12 20V8M6 14l6-6 6 6', bottom: 'M5 20h14M12 4v12M6 10l6 6 6-6',
  download: 'M12 3v12M7 10l5 5 5-5M4 20h16', x: 'M6 6l12 12M18 6L6 18', refresh: 'M20 11a8 8 0 10-2.3 5.7M20 4v7h-7',
  search: 'M11 4a7 7 0 100 14 7 7 0 000-14zM21 21l-5-5', check: 'M5 13l4 4L19 7', clock: 'M12 3a9 9 0 100 18 9 9 0 000-18zM12 7v5l3 2',
  alert: 'M12 9v4M12 17h.01M10.3 3.9L2.4 18a2 2 0 001.7 3h15.8a2 2 0 001.7-3L13.7 3.9a2 2 0 00-3.4 0z',
  upload: 'M12 16V4M7 9l5-5 5 5M4 20h16', gauge: 'M12 14l4-5M4 18a9 9 0 1116 0', edit: 'M4 20h4L19 9l-4-4L4 16zM13 7l4 4',
  retry: 'M4 4v6h6M4.5 15a8 8 0 100-6', sort: 'M7 4v16M3 16l4 4 4-4M17 20V4M13 8l4-4 4 4',
};
export function icon(name) {
  const NS = 'http://www.w3.org/2000/svg';
  const s = document.createElementNS(NS, 'svg');
  s.setAttribute('viewBox', '0 0 24 24'); s.setAttribute('class', 'i'); s.setAttribute('aria-hidden', 'true');
  const p = document.createElementNS(NS, 'path'); p.setAttribute('d', ICONS[name] || ''); s.append(p);
  return s;
}
/** Icon-only button with accessible name. */
export function iconBtn(name, label, onclick, cls = '') {
  return h('button', { class: 'btn icon ghost ' + cls, type: 'button', title: label, 'aria-label': label, onclick }, icon(name));
}

// ---- toasts ----
export function toast(msg, kind = 'info', ms = 4500) {
  const box = document.getElementById('toasts');
  if (!box) return;
  const t = h('div', { class: 'toast ' + kind, role: kind === 'error' ? 'alert' : 'status' }, msg);
  box.append(t);
  while (box.children.length > 4) box.firstChild.remove();
  setTimeout(() => { t.classList.add('out'); setTimeout(() => t.remove(), 300); }, ms);
}

// ---- dialogs ----
export function modal(title, body, buttons = [], { onClose } = {}) {
  const dlg = h('dialog', { 'aria-label': title });
  const close = (v) => { if (dlg.open) dlg.close(); dlg._v = v; };
  const foot = h('div', { class: 'd-foot' }, buttons.map((b) => h('button', {
    class: 'btn ' + (b.cls || ''), type: 'button', onclick: async (e) => {
      if (b.onClick) { const r = await b.onClick(e, close); if (r === false) return; }
      if (!b.keepOpen) close(b.value);
    },
  }, b.label)));
  append(dlg, [h('div', { class: 'd-head' }, h('h2', null, title), h('span', { class: 'grow' }),
    iconBtn('x', 'Close', () => close())), h('div', { class: 'd-body' }, body), buttons.length ? foot : null]);
  dlg.addEventListener('close', () => { dlg.remove(); onClose?.(dlg._v); });
  document.body.append(dlg);
  dlg.showModal();
  const first = dlg.querySelector('input:not([type=file]),select,textarea');
  if (first) first.focus();
  return { el: dlg, close };
}
export function confirmDialog({ title, body, confirm = 'Confirm', danger = false, checkbox = null, checkbox2 = null }) {
  return new Promise((resolve) => {
    let cb, cb2;
    const content = [h('p', { style: 'margin:0 0 12px' }, body)];
    if (checkbox) { cb = h('input', { type: 'checkbox' }); content.push(h('label', { class: 'check' }, cb, checkbox)); }
    if (checkbox2) { cb2 = h('input', { type: 'checkbox' }); content.push(h('div', null, h('label', { class: 'check', style: 'margin-top:8px' }, cb2, checkbox2))); }
    const m = modal(title, content, [
      { label: 'Cancel', value: false },
      { label: confirm, cls: danger ? 'danger solid' : 'primary', value: true },
    ], { onClose: (v) => resolve({ ok: !!v, checked: !!cb?.checked, checked2: !!cb2?.checked }) });
    m.el.querySelector('.d-foot .btn:last-child').focus();
  });
}

// ---- popovers / menus ----
let openPop = null;
export function closePop() { if (openPop) { openPop.remove(); openPop = null; document.removeEventListener('pointerdown', outside, true); document.removeEventListener('keydown', onKey, true); } }
function outside(e) { if (openPop && !openPop.contains(e.target)) closePop(); }
function onKey(e) {
  if (!openPop) return;
  if (e.key === 'Escape') { const a = openPop._anchor; closePop(); a?.focus(); e.stopPropagation(); }
  else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    const items = [...openPop.querySelectorAll('.mi')]; if (!items.length) return;
    const i = items.indexOf(document.activeElement);
    items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length].focus(); e.preventDefault();
  }
}
export function popover(anchor, content, { align = 'left' } = {}) {
  closePop();
  const p = h('div', { class: 'pop' }, content);
  p._anchor = anchor;
  document.body.append(p);
  const r = anchor.getBoundingClientRect();
  const w = p.offsetWidth, hgt = p.offsetHeight;
  let left = align === 'right' ? r.right - w : r.left;
  left = Math.max(8, Math.min(left, innerWidth - w - 8));
  let top = r.bottom + 6;
  if (top + hgt > innerHeight - 8) top = Math.max(8, r.top - hgt - 6);
  p.style.left = left + 'px'; p.style.top = top + 'px';
  openPop = p;
  setTimeout(() => { document.addEventListener('pointerdown', outside, true); document.addEventListener('keydown', onKey, true); });
  return p;
}
/** items: {label, onClick, danger, on, heading, divider} */
export function menu(anchor, items, opts) {
  const nodes = items.filter(Boolean).map((it) => {
    if (it.divider) return h('hr');
    if (it.heading) return h('div', { class: 'mh' }, it.heading);
    return h('button', {
      class: 'mi' + (it.danger ? ' danger' : '') + (it.on ? ' on' : ''), type: 'button', role: 'menuitem',
      onclick: () => { closePop(); it.onClick?.(); },
    }, it.label, it.on ? h('span', { class: 'ck' }, icon('check')) : null);
  });
  const p = popover(anchor, nodes, opts);
  p.setAttribute('role', 'menu');
  p.querySelector('.mi.on, .mi')?.focus();
  return p;
}

// ---- formatting ----
export function fmtBytes(n) {
  n = Number(n) || 0;
  const u = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']; let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return (i < 2 ? Math.round(n) : n.toFixed(1)) + ' ' + u[i];
}
export function fmtDur(s) {
  s = Math.round(Number(s) || 0);
  if (s <= 0) return '0s';
  const d = Math.floor(s / 86400), hh = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60), ss = s % 60;
  return (d ? d + 'd ' : '') + (hh ? hh + 'h ' : '') + (m ? m + 'm ' : '') + (!d && !hh ? ss + 's' : '');
}
export function fmtTime(ts) {
  if (!ts) return '';
  const d = new Date(ts * 1000), diff = (Date.now() - d) / 1000;
  if (diff < 60) return 'just now';
  if (diff < 3600) return Math.floor(diff / 60) + ' min ago';
  if (diff < 86400) return Math.floor(diff / 3600) + ' h ago';
  return d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: diff > 86400 * 300 ? 'numeric' : undefined }) +
    ' ' + d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
}
/** "14.2 M" / "1.5 K" (SAB unit strings, no postfix) -> bytes. */
export function parseUnits(s) {
  const m = /^\s*([\d.]+)\s*([KMGTP]?)/i.exec(String(s ?? ''));
  return m ? parseFloat(m[1]) * 1024 ** ('KMGTP'.indexOf(m[2].toUpperCase()) + 1) : 0;
}
export const fmtSpeed = (bytesPerSec) => fmtBytes(bytesPerSec) + '/s';
export const fmtLeft = (t) => (!t || t === '0:00:00') ? '' : t;
export const catName = (c) => (!c || c === '*' || c === 'None') ? 'Default' : c;
export const PRIORITIES = [['Force', 2], ['High', 1], ['Normal', 0], ['Low', -1]];
export const debounce = (fn, ms) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; };
