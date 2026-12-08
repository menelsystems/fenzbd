// Shared app state + queue polling (single loop, in-flight guard, backoff, stopped while hidden).
import { api } from './api.js';

export const state = { queue: null, cats: ['*'], offline: false, speeds: [] };
const subs = new Set();
export const subscribe = (fn) => { subs.add(fn); return () => subs.delete(fn); };
const emit = () => subs.forEach((f) => f(state));

let busy = false;
/** Fetch the queue once. Resolves true on success. */
export async function refreshQueue() {
  if (busy) return !state.offline;
  busy = true;
  let ok = true;
  try {
    const r = await api('queue', {}, { quiet: true, signal: AbortSignal.timeout(10000) });
    state.queue = r.queue;
    state.offline = false;
    state.speeds.push(parseFloat(r.queue.kbpersec) || 0);
    if (state.speeds.length > 40) state.speeds.shift();
  } catch { state.offline = true; ok = false; } finally { busy = false; }
  emit();
  return ok;
}
export async function loadCats() {
  try { state.cats = (await api('get_cats', {}, { quiet: true })).categories || ['*']; } catch { /* keep */ }
  emit();
}

/** Run `fn` (resolving false on failure) in one loop: no overlap, backoff to 30 s on failure, idle while hidden. */
function loopOf(fn, ms) {
  let timer = null, running = false, fails = 0, dead = false;
  const schedule = () => {
    clearTimeout(timer);
    if (dead || document.hidden) return;
    timer = setTimeout(run, fails ? Math.min(30000, ms * 2 ** fails) : ms);
  };
  async function run() {
    if (running || dead) return;
    running = true;
    try { fails = (await fn()) === false ? fails + 1 : 0; } catch { fails++; } finally { running = false; }
    schedule();
  }
  const vis = () => { clearTimeout(timer); if (!document.hidden) run(); };
  document.addEventListener('visibilitychange', vis);
  return { start: run, stop() { dead = true; clearTimeout(timer); document.removeEventListener('visibilitychange', vis); } };
}
export function startPolling(ms = 1500) { loopOf(refreshQueue, ms).start(); }

/** Run a periodic job only while the tab is visible. Returns stop(). */
export function every(fn, ms) {
  const l = loopOf(fn, ms);
  const t = setTimeout(l.start, ms);
  return () => { clearTimeout(t); l.stop(); };
}
