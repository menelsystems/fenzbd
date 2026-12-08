// History view: search, status filter, paging, expandable details, retry / delete / purge.
import { api } from '../api.js';
import { h, icon, menu, confirmDialog, toast, fmtTime, fmtDur, catName, debounce } from '../util.js';
import { every } from '../state.js';

const PAGE = 20;

export function mount(root) {
  let page = 0, search = '', status = '', last = '', total = 0;
  const open = new Set();
  const searchIn = h('input', { type: 'search', placeholder: 'Search history', 'aria-label': 'Search history', oninput: debounce(() => { search = searchIn.value.trim(); page = 0; load(true); }, 250) });
  const seg = h('div', { class: 'seg', role: 'group', 'aria-label': 'Filter by status' },
    [['', 'All'], ['Completed', 'Completed'], ['Failed', 'Failed']].map(([v, l]) => h('button', { type: 'button', 'data-v': v, 'aria-pressed': String(v === status), onclick: () => { status = v; page = 0; seg.querySelectorAll('button').forEach((b) => b.setAttribute('aria-pressed', b.dataset.v === v)); load(true); } }, l)));
  const purge = h('button', { class: 'btn sm', type: 'button', 'aria-haspopup': 'menu', onclick: () => menu(purge, [
    { label: 'Retry all failed', onClick: async () => { try { await api('retry_all'); toast('Retrying failed jobs'); } catch { /* toasted */ } load(true); } },
    { divider: true },
    { label: 'Delete failed…', danger: true, onClick: () => purgeAll('failed', 'failed jobs') },
    { label: 'Delete completed…', danger: true, onClick: () => purgeAll('completed', 'completed jobs') },
    { label: 'Clear all history…', danger: true, onClick: () => purgeAll('all', 'the entire history') },
  ], { align: 'right' }) }, 'Purge', icon('down'));
  const toolbar = h('div', { class: 'toolbar' }, h('h2', null, 'History'), h('div', { class: 'searchbox' }, icon('search'), searchIn), seg, h('span', { class: 'grow' }), purge);
  const list = h('ul', { class: 'list card', 'aria-label': 'History' });
  const empty = h('div', { class: 'empty', hidden: true }, icon('clock'), h('div', { class: 'big' }, 'Nothing here yet'), h('div', { class: 'what' }));
  const pager = h('div', { class: 'pager' });
  const error = h('div', { class: 'empty', hidden: true, role: 'alert' }, icon('alert'), h('div', { class: 'big' }, 'Could not load history'),
    h('button', { class: 'btn', type: 'button', onclick: () => load(true) }, icon('refresh'), 'Retry'));
  root.append(toolbar, list, empty, error, pager);

  async function purgeAll(what, label) {
    const r = await confirmDialog({ title: 'Delete history?', body: `Remove ${label} from history.`, confirm: 'Delete', danger: true, checkbox: 'Also delete files on disk', checkbox2: 'Delete permanently instead of archiving (cannot be undone)' });
    if (!r.ok) return;
    try { await api('history', { name: 'delete', value: what, archive: r.checked2 ? 0 : 1, del_files: r.checked ? 1 : 0 }); } catch { /* toasted */ }
    load(true);
  }
  async function del(s) {
    const r = await confirmDialog({ title: 'Delete from history?', body: s.name, confirm: 'Delete', danger: true, checkbox: 'Also delete files on disk', checkbox2: 'Delete permanently instead of archiving (cannot be undone)' });
    if (!r.ok) return;
    try { await api('history', { name: 'delete', value: s.nzo_id, archive: r.checked2 ? 0 : 1, del_files: r.checked ? 1 : 0 }); } catch { /* toasted */ }
    load(true);
  }
  async function retry(s) {
    try { await api('retry', { value: s.nzo_id }); toast('Job re-queued'); } catch { /* toasted */ }
    load(true);
  }

  function item(s) {
    const failed = s.status === 'Failed', done = s.status === 'Completed';
    const isOpen = open.has(s.nzo_id);
    const detail = h('div', { class: 'hist-detail', hidden: !isOpen },
      s.fail_message ? h('div', { class: 'failmsg' }, s.fail_message) : null,
      h('dl', { class: 'kv' },
        h('dt', null, 'Original'), h('dd', null, s.nzb_name || s.name),
        s.storage ? [h('dt', null, 'Location'), h('dd', { class: 'mono' }, s.storage)] : null,
        h('dt', null, 'Downloaded'), h('dd', null, `${s.size}${s.download_time ? ' in ' + fmtDur(s.download_time) : ''}`),
        s.postproc_time ? [h('dt', null, 'Post-processing'), h('dd', null, fmtDur(s.postproc_time))] : null,
        s.action_line ? [h('dt', null, 'Now'), h('dd', null, s.action_line)] : null),
      ...(s.stage_log || []).map((st) => h('div', { class: 'stage' }, h('b', null, st.name), h('ul', null, (st.actions || []).map((a) => h('li', null, a))))),
      h('div', { class: 'row' },
        (failed || s.retry) ? h('button', { class: 'btn sm', type: 'button', onclick: () => retry(s) }, icon('retry'), 'Retry') : null,
        h('button', { class: 'btn sm danger', type: 'button', onclick: () => del(s) }, icon('trash'), 'Delete')));
    const head = h('button', { class: 'hist-head', type: 'button', 'aria-expanded': String(isOpen), onclick: () => {
      const o = head.getAttribute('aria-expanded') !== 'true';
      head.setAttribute('aria-expanded', o); detail.hidden = !o; o ? open.add(s.nzo_id) : open.delete(s.nzo_id);
    } },
      h('span', { class: 'chev' }, icon('right')),
      h('span', { style: 'min-width:0' }, h('div', { class: 'hist-title', title: s.name }, s.name),
        h('div', { class: 'hist-sub' }, [catName(s.category), s.fail_message && failed ? s.fail_message : s.action_line].filter(Boolean).join(' · '))),
      h('span', { class: 'tag ' + (failed ? 'bad' : done ? 'ok' : 'dl') }, s.status),
      h('span', { class: 'h-size num muted' }, s.size),
      h('span', { class: 'h-time muted', style: 'min-width:92px;text-align:right' }, fmtTime(s.completed)));
    return h('li', { class: 'hist-item' }, head, detail);
  }

  let seq = 0;
  async function load(force = false) {
    const my = ++seq;
    try {
      const r = await api('history', { start: page * PAGE, limit: PAGE, search: search || undefined, status: status || undefined }, { quiet: !force });
      if (my !== seq) return; // a newer request superseded this one
      const hist = r.history;
      if (!hist) return;
      error.hidden = true;
      const sig = JSON.stringify(hist);
      if (sig === last && !force) return;
      last = sig;
      total = hist.noofslots || 0;
      const slots = hist.slots || [];
      list.hidden = !slots.length; empty.hidden = !!slots.length;
      empty.querySelector('.what').textContent = search || status ? 'No jobs match this filter.' : 'Finished downloads will show up here.';
      list.replaceChildren(...slots.map(item));
      const from = total ? page * PAGE + 1 : 0, to = Math.min(total, (page + 1) * PAGE);
      pager.replaceChildren(h('span', { class: 'num' }, `${from}–${to} of ${total}`),
        h('button', { class: 'btn sm', type: 'button', disabled: page === 0, onclick: () => { page--; load(true); } }, 'Previous'),
        h('button', { class: 'btn sm', type: 'button', disabled: to >= total, onclick: () => { page++; load(true); } }, 'Next'));
      pager.hidden = total <= PAGE;
    } catch {
      if (my !== seq) return;
      list.hidden = true; empty.hidden = true; pager.hidden = true; error.hidden = false;
      last = '';
      return false;
    }
  }
  list.append(h('div', { class: 'skel' }));
  load(true);
  const stop = every(() => load(false), 5000);
  return { destroy: stop };
}
