// Thin client for the SABnzbd-compatible /api. Append `?mock` to the page URL to use canned data.
import { toast } from './util.js';

const meta = document.querySelector('meta[name="fenzbd-apikey"]');
export let apikey = (meta?.content || '').trim();
if (apikey.startsWith('{{')) apikey = '';
export const setApikey = (k) => { apikey = k; };
export const MOCK = new URLSearchParams(location.search).has('mock');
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
    const query = qs(all);
    let res;
    if (opts.files?.length) {
      const fd = new FormData();
      for (const f of opts.files) fd.append('nzbfile', f, f.name);
      res = await fetch('api?' + query, { method: 'POST', body: fd, signal: opts.signal });
    } else {
      res = await fetch('api?' + query, { signal: opts.signal, cache: 'no-store' });
    }
    if (!res.ok) {
      const t = (await res.text().catch(() => '')).trim();
      throw new ApiError(t || `HTTP ${res.status}`);
    }
    const j = await res.json();
    if (j && j.status === false && j.error) throw new ApiError(j.error);
    return j;
  } catch (e) {
    if (e.name === 'AbortError') throw e;
    if (!opts.quiet) toast(`${mode}${params.name ? '/' + params.name : ''}: ${e.message || e}`, 'error', 7000);
    throw e instanceof ApiError ? e : new ApiError(e.message || String(e));
  }
}

/** Queue sub-command shorthand: mode=queue&name=<name>&value=<ids>... */
export const queueOp = (name, value, extra = {}) =>
  api('queue', { name, value: Array.isArray(value) ? value.join(',') : value, ...extra });
