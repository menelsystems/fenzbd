// Entry point: hash router, nav, global drag & drop, polling.
import { h, icon, $, closePop } from './util.js';
import { state, subscribe, startPolling, loadCats } from './state.js';
import { mountHeader } from './header.js';
import { openAdd } from './views/add.js';
import { MOCK } from './api.js';

const ROUTES = {
  queue: () => import('./views/queue.js'),
  history: () => import('./views/history.js'),
  status: () => import('./views/status.js'),
  config: () => import('./views/config.js'),
};
const LABELS = { queue: 'Queue', history: 'History', status: 'Status', config: 'Config' };

const view = $('#view');
const nav = $('#nav');
let current = null, token = 0;

function parse() {
  const [r, sub] = location.hash.replace(/^#\/?/, '').split('/');
  return [ROUTES[r] ? r : 'queue', sub];
}

async function route() {
  const [name, sub] = parse();
  const my = ++token;
  closePop();
  current?.destroy?.();
  current = null;
  view.replaceChildren();
  renderNav(name);
  const mod = await ROUTES[name]();
  if (my !== token) return;
  current = mod.mount(view, sub);
  document.title = LABELS[name] + ' · fenzbd';
  if (!document.activeElement || document.activeElement === document.body) view.focus({ preventScroll: true });
}

function renderNav(active) {
  const n = state.queue?.noofslots_total;
  nav.replaceChildren(...Object.keys(LABELS).map((k) => h('a', { href: '#/' + k, 'aria-current': k === active ? 'page' : null },
    LABELS[k], k === 'queue' && n ? h('span', { class: 'count' }, n) : null)));
}

$('#add-btn').append(icon('plus'), h('span', { class: 'lbl-txt' }, 'Add NZB'));
$('#add-btn').setAttribute('aria-label', 'Add NZB');
$('#add-btn').addEventListener('click', () => openAdd());
mountHeader($('#statusbar'));

subscribe((s) => {
  $('#banner').hidden = !s.offline;
  const badge = nav.querySelector('a[href="#/queue"] .count'), n = s.queue?.noofslots_total;
  if (badge && n) badge.textContent = n; else if (!!badge !== !!n) renderNav(parse()[0]);
});

// Drag & drop NZB files anywhere on the page.
const veil = $('#dropveil');
let depth = 0;
const hasFiles = (e) => [...(e.dataTransfer?.types || [])].includes('Files');
addEventListener('dragenter', (e) => { if (hasFiles(e)) { depth++; veil.hidden = false; } });
addEventListener('dragleave', (e) => { if (hasFiles(e) && --depth <= 0) { depth = 0; veil.hidden = true; } });
addEventListener('dragover', (e) => { if (hasFiles(e)) e.preventDefault(); });
addEventListener('drop', (e) => {
  depth = 0; veil.hidden = true;
  if (!hasFiles(e)) return;
  e.preventDefault();
  const files = [...e.dataTransfer.files];
  if (files.length) openAdd(files);
});

addEventListener('hashchange', route);
if (MOCK) document.title = '[mock] fenzbd';
loadCats();
startPolling();
route();
