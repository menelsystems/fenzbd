// "Add NZB" dialog: files (picker / drag&drop) or URLs, with category / priority / pp options.
import { api } from '../api.js';
import { h, icon, modal, toast, fmtBytes, catName } from '../util.js';
import { state, refreshQueue } from '../state.js';

let current = null;

export function openAdd(initialFiles = []) {
  if (current) { current.addFiles(initialFiles); return; }
  let files = [...initialFiles];
  let tab = 'file';
  const list = h('ul', { class: 'filelist' });
  const picker = h('input', { type: 'file', multiple: true, accept: '.nzb,.gz,.bz2,.zip,.rar,.7z', hidden: true, onchange: () => { addFiles([...picker.files]); picker.value = ''; } });
  const pickBox = h('div', { class: 'pick', tabIndex: 0, role: 'button', onclick: () => picker.click(), onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); picker.click(); } } },
    icon('upload'), h('div', null, 'Drop NZB files here, or click to choose'));
  const urls = h('textarea', { placeholder: 'https://indexer.example/getnzb/abc.nzb\nOne URL per line', rows: 4, 'aria-label': 'NZB URLs' });
  const fileSec = h('div', { role: 'tabpanel', id: 'add-p-file', 'aria-labelledby': 'add-t-file' }, pickBox, picker, list);
  const urlSec = h('div', { class: 'field', role: 'tabpanel', id: 'add-p-url', 'aria-labelledby': 'add-t-url' }, urls);
  const name = h('input', { placeholder: 'Optional, single job only', 'aria-label': 'Job name' });
  const cat = h('select', { 'aria-label': 'Category' }, state.cats.map((c) => h('option', { value: c === '*' ? '' : c }, catName(c))));
  const pri = h('select', { 'aria-label': 'Priority' }, [['Default', ''], ['Force', 2], ['High', 1], ['Normal', 0], ['Low', -1], ['Paused', -2]].map(([l, v]) => h('option', { value: v }, l)));
  const pp = h('select', { 'aria-label': 'Post-processing' }, [['Default', ''], ['Download only', 0], ['Repair', 1], ['Repair + Unpack', 2], ['Repair + Unpack + Delete', 3]].map(([l, v]) => h('option', { value: v }, l)));
  const pass = h('input', { placeholder: 'Optional', 'aria-label': 'Password' });

  const tabs = h('div', { class: 'seg', role: 'tablist', style: 'margin-bottom:12px' },
    ['file', 'url'].map((t) => h('button', { type: 'button', role: 'tab', id: 'add-t-' + t, 'aria-controls': 'add-p-' + t, 'data-t': t, onclick: () => setTab(t) }, t === 'file' ? 'Files' : 'URL')));
  function setTab(t) {
    tab = t;
    tabs.querySelectorAll('button').forEach((b) => b.setAttribute('aria-selected', String(b.dataset.t === t)));
    fileSec.hidden = t !== 'file'; urlSec.hidden = t !== 'url';
    if (t === 'url') urls.focus();
  }
  function renderFiles() {
    list.replaceChildren(...files.map((f, i) => h('li', null, icon('download'), h('span', { class: 'n' }, f.name), h('span', { class: 'muted num' }, fmtBytes(f.size)),
      h('button', { class: 'btn icon sm ghost', type: 'button', 'aria-label': 'Remove ' + f.name, onclick: () => { files.splice(i, 1); renderFiles(); } }, icon('x')))));
  }
  function addFiles(fs) { files.push(...fs); setTab('file'); renderFiles(); }

  const body = [tabs, fileSec, urlSec,
    h('div', { class: 'grid2' },
      h('div', { class: 'field' }, h('label', null, 'Category'), cat),
      h('div', { class: 'field' }, h('label', null, 'Priority'), pri),
      h('div', { class: 'field' }, h('label', null, 'Post-processing'), pp),
      h('div', { class: 'field' }, h('label', null, 'Password'), pass)),
    h('div', { class: 'field' }, h('label', null, 'Name'), name)];

  const m = modal('Add NZB', body, [
    { label: 'Cancel' },
    {
      label: 'Add to queue', cls: 'primary', onClick: async (e) => {
        const targets = tab === 'file' ? files : urls.value.split(/\s*\n\s*/).map((s) => s.trim()).filter(Boolean);
        if (!targets.length) { toast(tab === 'file' ? 'Choose at least one file.' : 'Enter at least one URL.', 'error'); return false; }
        const btn = e.currentTarget; btn.disabled = true;
        const common = { cat: cat.value || undefined, priority: pri.value || undefined, pp: pp.value || undefined, password: pass.value || undefined, nzbname: targets.length === 1 ? (name.value || undefined) : undefined };
        let ok = 0;
        for (const t of targets) {
          try {
            const r = typeof t === 'string' ? await api('addurl', { name: t, ...common }) : await api('addfile', common, { files: [t] });
            if (r.status === false) toast(`Could not add ${typeof t === 'string' ? t : t.name}`, 'error'); else ok++;
          } catch { /* toasted */ }
        }
        btn.disabled = false;
        refreshQueue();
        if (ok) { toast(`Added ${ok} job${ok > 1 ? 's' : ''}`); return true; }
        return false;
      },
    },
  ], { onClose: () => { current = null; } });
  current = { addFiles };
  // Enter in the URL box with ctrl/cmd submits.
  urls.addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) m.el.querySelector('.btn.primary').click(); });
  setTab('file');
  renderFiles();
  if (!initialFiles.length) setTimeout(() => pickBox.focus());
}
