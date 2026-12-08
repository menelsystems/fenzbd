// Thin client for the SABnzbd-compatible /api. Append `?mock` to the page URL to use canned data.
import { toast } from './util.js';

const meta = document.querySelector('meta[name="fenzbd-apikey"]');
const rawKey = (meta?.content || '').trim();
export let apikey = rawKey.startsWith('{{') ? '' : rawKey;
export const setApikey = (k) => { apikey = k; };
// ?mock only works when the page was served without a real key (placeholder not substituted).
export const MOCK = rawKey.startsWith('{{') && new URLSearchParams(location.search).has('mock');
let mock = null;

export class ApiError extends Error {}

function qs(params) {
  const u = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v == null) continue;
    if (Array.isArray(v)) v.forEach((x) => u.append(k, x)); else u.append(k, typeof v === 'boolean' ? (v ? 1 : 0) : v);
  }
  return u;
}

// Read-only calls that carry no secrets may use GET.
const READS = new Set(['queue', 'history', 'get_cats', 'get_config', 'fullstatus', 'status', 'warnings', 'version', 'get_scripts']);
const isRead = (mode, name) => READS.has(mode) && (!name || name === 'show');

/**
 * Call /api. Throws ApiError (and toasts unless opts.quiet) on transport, auth or {status:false,error} failures.
 * opts.files: File[] -> multipart POST (mode=addfile).
 */
export async function api(mode, params = {}, opts = {}) {
  const all = { mode, output: 'json', apikey, ...params };
  try {
    if (MOCK) {
      mock ||= await import('./mock.js');
      return await mock.handle(all, opts.files);
    }
    const body = qs(all);
    let res;
    if (opts.files?.length) {
      const fd = new FormData();
      for (const [k, v] of body) fd.append(k, v);
      for (const f of opts.files) fd.append('nzbfile', f, f.name);
      res = await fetch('api', { method: 'POST', body: fd, signal: opts.signal });
    } else if (isRead(mode, params.name)) {
      res = await fetch('api?' + body, { signal: opts.signal, cache: 'no-store' });
    } else {
      // Mutating / secret-bearing calls: urlencoded POST body, never the query string.
      res = await fetch('api', { method: 'POST', body, signal: opts.signal, cache: 'no-store' });
    }
    if (!res.ok) {
      const t = (await res.text().catch(() => '')).trim();
      throw new ApiError(t || `HTTP ${res.status}`);
    }
    const j = await res.json();
    if (j && j.status === false && j.error) throw new ApiError(j.error);
    return j;
  } catch (e) {
    if (!opts.quiet) toast(`${mode}${params.name ? '/' + params.name : ''}: ${e.message || e}`, 'error', 7000);
    throw e instanceof ApiError ? e : new ApiError(e.message || String(e));
  }
}

/** Queue sub-command shorthand: mode=queue&name=<name>&value=<ids>... */
export const queueOp = (name, value, extra = {}) =>
  api('queue', { name, value: Array.isArray(value) ? value.join(',') : value, ...extra });
