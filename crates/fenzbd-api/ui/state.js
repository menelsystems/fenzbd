// Shared app state + queue polling (paused while the tab is hidden).
import { api } from './api.js';

export const state = { queue: null, cats: ['*'], offline: false, speeds: [] };
const subs = new Set();
export const subscribe = (fn) => { subs.add(fn); return () => subs.delete(fn); };
const emit = () => subs.forEach((f) => f(state));

let busy = false;
export async function refreshQueue() {
  if (busy) return;
  busy = true;
  try {
    const r = await api('queue', {}, { quiet: true });
    state.queue = r.queue;
    state.offline = false;
    state.speeds.push(parseFloat(r.queue.kbpersec) || 0);
    if (state.speeds.length > 40) state.speeds.shift();
  } catch { state.offline = true; } finally { busy = false; }
  emit();
}
export async function loadCats() {
  try { state.cats = (await api('get_cats', {}, { quiet: true })).categories || ['*']; } catch { /* keep */ }
  emit();
}

let timer = null;
export function startPolling(ms = 1500) {
  const tick = async () => {
    if (!document.hidden) await refreshQueue();
    timer = setTimeout(tick, state.offline ? 4000 : ms);
  };
  document.addEventListener('visibilitychange', () => { if (!document.hidden) { clearTimeout(timer); tick(); } });
  tick();
}

/** Run a periodic job only while the tab is visible. Returns stop(). */
export function every(fn, ms) {
  let t, dead = false;
  const loop = async () => { if (dead) return; if (!document.hidden) await fn(); if (!dead) t = setTimeout(loop, ms); };
  const vis = () => { if (!document.hidden && !dead) { clearTimeout(t); loop(); } };
  document.addEventListener('visibilitychange', vis);
  t = setTimeout(loop, ms);
  return () => { dead = true; clearTimeout(t); document.removeEventListener('visibilitychange', vis); };
}
