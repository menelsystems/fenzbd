// Queue view: keyed in-place updates (no flicker), drag-to-reorder, bulk actions.
import { api, queueOp } from '../api.js';
import { h, icon, iconBtn, menu, confirmDialog, fmtLeft, catName, PRIORITIES } from '../util.js';
import { state, subscribe, refreshQueue } from '../state.js';
import { openAdd } from './add.js';

const selected = new Set();

export function mount(root) {
  const title = h('h2', null, 'Queue');
  const selAll = h('input', { type: 'checkbox', 'aria-label': 'Select all jobs', onchange: () => {
    const ids = (state.queue?.slots || []).map((s) => s.nzo_id);
    selAll.checked ? ids.forEach((i) => selected.add(i)) : selected.clear();
    syncSel();
  } });
  const bulk = h('div', { class: 'bulk', hidden: true });
  const toolbar = h('div', { class: 'toolbar' }, h('label', { class: 'check', title: 'Select all' }, selAll), title, h('span', { class: 'grow' }),
    h('button', { class: 'btn sm', type: 'button', onclick: () => openAdd() }, icon('plus'), 'Add NZB'));
  const list = h('ul', { class: 'list card', 'aria-label': 'Download queue' });
  const empty = h('div', { class: 'empty', hidden: true }, icon('download'), h('div', { class: 'big' }, 'Queue is empty — drop an NZB anywhere'),
    h('div', { class: 'or' }, 'or'), h('button', { class: 'btn primary', style: 'margin-top:8px', type: 'button', onclick: () => openAdd() }, icon('plus'), 'Add NZB'));
  root.append(toolbar, bulk, list, empty);

  const rows = new Map();
  let dragId = null;

  async function act(p) { try { await p; } catch { /* toasted */ } await refreshQueue(); }
  const ids = () => [...selected];

  function syncSel() {
    for (const [id, el] of rows) { const on = selected.has(id); el.classList.toggle('selected', on); el._chk.checked = on; }
    const n = selected.size, total = state.queue?.slots?.length || 0;
    selAll.checked = n > 0 && n === total; selAll.indeterminate = n > 0 && n < total;
    bulk.hidden = n === 0;
    if (n) {
      bulk.replaceChildren(h('strong', null, `${n} selected`), h('span', { class: 'grow' }),
        h('button', { class: 'btn sm', type: 'button', onclick: () => act(queueOp('pause', ids())) }, icon('pause'), 'Pause'),
        h('button', { class: 'btn sm', type: 'button', onclick: () => act(queueOp('resume', ids())) }, icon('play'), 'Resume'),
        h('button', { class: 'btn sm', type: 'button', onclick: (e) => priMenu(e.currentTarget, ids()) }, 'Priority', icon('down')),
        h('button', { class: 'btn sm', type: 'button', onclick: (e) => catMenu(e.currentTarget, ids()) }, 'Category', icon('down')),
        h('button', { class: 'btn sm danger', type: 'button', onclick: () => del(ids()) }, icon('trash'), 'Delete'),
        iconBtn('x', 'Clear selection', () => { selected.clear(); syncSel(); }, 'sm'));
    }
  }
  const priMenu = (a, idl, cur) => menu(a, [{ heading: 'Priority' }, ...PRIORITIES.map(([l, v]) => ({ label: l, on: cur === l, onClick: () => act(queueOp('priority', idl, { value2: v })) }))]);
  const catMenu = (a, idl, cur) => menu(a, [{ heading: 'Category' }, ...state.cats.map((c) => ({ label: catName(c), on: catName(cur) === catName(c), onClick: () => act(api('change_cat', { value: idl.join(','), value2: c === '*' ? 'None' : c })) }))]);
  async function del(idl) {
    const r = await confirmDialog({ title: idl.length > 1 ? `Delete ${idl.length} jobs?` : 'Delete job?', body: idl.length > 1 ? 'The selected jobs will be removed from the queue.' : 'This job will be removed from the queue.', confirm: 'Delete', danger: true, checkbox: 'Also delete downloaded files' });
    if (!r.ok) return;
    idl.forEach((i) => selected.delete(i));
    await act(queueOp('delete', idl, r.checked ? { del_files: 1 } : {}));
    syncSel();
  }
  const move = (id, target) => act(api('switch', { value: id, value2: target }));  // resolves after the queue refresh

  function makeRow(s) {
    const id = s.nzo_id;
    const chk = h('input', { type: 'checkbox', onchange: () => { chk.checked ? selected.add(id) : selected.delete(id); syncSel(); } });
    const grip = h('button', { class: 'btn icon ghost sm grip', type: 'button', 'aria-label': 'Reorder (drag, or use arrow keys)', onkeydown: (e) => {
      const sl = state.queue.slots, i = sl.findIndex((x) => x.nzo_id === id);
      const j = e.key === 'ArrowUp' ? i - 1 : e.key === 'ArrowDown' ? i + 1 : -1;
      if (j < 0 || j >= sl.length) return;
      e.preventDefault();
      move(id, sl[j].nzo_id).then(() => {
        grip.focus();
        const live = document.getElementById('live');
        if (live) live.textContent = `${el._s?.filename || 'Job'} moved to position ${j + 1} of ${sl.length}`;
      });
    } }, icon('grip'));
    const name = h('div', { class: 'job-name' });
    const meta = h('div', { class: 'job-meta' });
    const fill = h('i'), bar = h('div', { class: 'bar', role: 'progressbar', 'aria-valuemin': 0, 'aria-valuemax': 100 }, fill);
    const n1 = h('span'), n2 = h('span');
    const pauseBtn = h('button', { class: 'btn icon ghost sm', type: 'button' });
    const more = iconBtn('more', 'More actions', () => {
      const cur = el._s;
      menu(more, [
        { label: 'Move to top', onClick: () => move(id, 0) },
        { label: 'Move to bottom', onClick: () => move(id, Math.max(0, (state.queue.noofslots || 1) - 1)) },
        { heading: 'Priority' }, ...PRIORITIES.map(([l, v]) => ({ label: l, on: cur.priority === l, onClick: () => act(queueOp('priority', id, { value2: v })) })),
        { heading: 'Category' }, ...state.cats.map((c) => ({ label: catName(c), on: catName(cur.cat) === catName(c), onClick: () => act(api('change_cat', { value: id, value2: c === '*' ? 'None' : c })) })),
      ], { align: 'right' });
    }, 'sm');
    const delBtn = iconBtn('trash', 'Delete job', () => del([id]), 'sm');
    const el = h('li', { class: 'job', 'data-id': id },
      h('label', { class: 'chk' }, chk), grip, h('div', { class: 'job-main' }, name, meta),
      h('div', { class: 'job-prog' }, bar, h('div', { class: 'job-nums' }, n1, n2)),
      h('div', { class: 'job-actions' }, pauseBtn, delBtn, more));
    el._chk = chk;
    // Drag only when started from the grip so text stays selectable.
    grip.addEventListener('pointerdown', () => { el.draggable = true; });
    for (const ev of ['pointerup', 'pointercancel']) grip.addEventListener(ev, () => { if (!dragId) el.draggable = false; });
    el.addEventListener('dragstart', (e) => { dragId = id; el.classList.add('dragging'); e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/x-fenzbd-job', id); });
    el.addEventListener('dragend', () => { dragId = null; el.draggable = false; el.classList.remove('dragging'); clearMarks(); });
    el.addEventListener('dragover', (e) => {
      if (!dragId || dragId === id) return;
      e.preventDefault();
      const r = el.getBoundingClientRect(), before = e.clientY < r.top + r.height / 2;
      clearMarks(); el.classList.add(before ? 'drop-before' : 'drop-after'); el._before = before;
    });
    el.addEventListener('drop', (e) => {
      if (!dragId || dragId === id) return;
      e.preventDefault(); e.stopPropagation();
      const sl = state.queue.slots, from = sl.findIndex((x) => x.nzo_id === dragId), to = sl.findIndex((x) => x.nzo_id === id);
      // `switch` places the job at the target's index.
      let idx = to + (el._before ? 0 : 1); if (from < idx) idx--;
      const mv = dragId; clearMarks();
      move(mv, idx === to ? id : idx);
    });
    el.update = (s) => {
      el._s = s;
      name.textContent = s.filename; name.title = s.filename;
      const paused = s.status === 'Paused';
      const stCls = s.status === 'Downloading' ? 'dl' : paused ? 'warn' : '';
      meta.replaceChildren(...[h('span', { class: 'tag ' + stCls }, s.status),
        h('span', null, catName(s.cat)),
        s.priority && s.priority !== 'Normal' ? h('span', { class: 'tag ' + (s.priority === 'Low' ? '' : 'warn') }, s.priority) : null,
        ...(s.labels || []).map((l) => h('span', { class: 'tag bad' }, l))].filter(Boolean));
      const pct = Number(s.percentage) || 0;
      fill.style.width = pct + '%';
      bar.className = 'bar' + (s.status === 'Downloading' ? ' active' : paused ? ' paused' : '');
      bar.setAttribute('aria-valuenow', pct); bar.setAttribute('aria-label', s.filename + ' progress');
      n1.textContent = `${s.sizeleft} left of ${s.size}`;
      n2.textContent = `${pct}%` + (fmtLeft(s.timeleft) ? ` · ${s.timeleft}` : '');
      pauseBtn.replaceChildren(icon(paused ? 'play' : 'pause'));
      pauseBtn.title = paused ? 'Resume job' : 'Pause job';
      pauseBtn.setAttribute('aria-label', pauseBtn.title);
      pauseBtn.onclick = () => act(queueOp(paused ? 'resume' : 'pause', id));
    };
    return el;
  }
  function clearMarks() { list.querySelectorAll('.drop-before,.drop-after').forEach((x) => x.classList.remove('drop-before', 'drop-after')); }
  list.addEventListener('dragover', (e) => { if (dragId) e.preventDefault(); });

  function render() {
    const q = state.queue;
    if (!q) { list.hidden = false; empty.hidden = true; list.replaceChildren(state.offline ? h('div', { class: 'failmsg', role: 'alert', style: 'margin:12px' }, 'Could not load the queue. Retrying…') : h('div', { class: 'skel' })); return; }
    const slots = q.slots || [];
    list.hidden = !slots.length; empty.hidden = !!slots.length;
    title.textContent = slots.length ? `Queue · ${q.noofslots_total ?? slots.length}` : 'Queue';
    if (list.querySelector('.skel')) list.replaceChildren();
    if (dragId) { for (const s of slots) rows.get(s.nzo_id)?.update(s); return; } // never reorder mid-drag
    const seen = new Set();
    slots.forEach((s, i) => {
      seen.add(s.nzo_id);
      let el = rows.get(s.nzo_id);
      if (!el) { el = makeRow(s); rows.set(s.nzo_id, el); }
      el.update(s);
      if (list.children[i] !== el) list.insertBefore(el, list.children[i] || null);
    });
    for (const [id, el] of rows) if (!seen.has(id)) { el.remove(); rows.delete(id); selected.delete(id); }
    syncSel();
  }
  const unsub = subscribe(render);
  render();
  return { destroy() { unsub(); rows.clear(); } };
}
