// Config view: general, servers, categories, plus a generic key/value editor for any section.
import { api, setApikey, apikey } from '../api.js';
import { h, icon, modal, confirmDialog, toast, catName } from '../util.js';

const TABS = [['general', 'General'], ['servers', 'Servers'], ['categories', 'Categories'], ['advanced', 'Advanced']];
const getCfg = async (section, keyword) => (await api('get_config', { section, keyword })).config || {};
const loadFail = (retry) => h('div', { class: 'empty', role: 'alert', style: 'border:0' }, icon('alert'), h('div', { class: 'big' }, 'Could not load configuration'), h('button', { class: 'btn', type: 'button', onclick: retry }, icon('refresh'), 'Retry'));
const flag = (v) => v === true || v === 1 || v === '1';

export function mount(root, sub = 'general') {
  const view = h('div');
  root.append(h('nav', { class: 'subnav', 'aria-label': 'Config sections' },
    TABS.map(([k, l]) => h('a', { href: '#/config/' + k, 'aria-current': k === sub ? 'page' : null }, l))), view);
  const fn = { general, servers, categories, advanced }[sub] || general;
  fn(view);
  return { destroy() {} };
}

/** Generic labelled form. defs: [key,label,type,{options,hint}] ; type: text|number|password|bool|select */
function form(defs, vals = {}) {
  const inputs = {};
  const el = h('div', { class: 'grid2' }, defs.map(([k, label, type = 'text', o = {}]) => {
    let inp;
    const v = vals[k];
    if (type === 'bool') inp = h('input', { type: 'checkbox', checked: flag(v) });
    else if (type === 'select') inp = h('select', null, o.options.map(([val, l]) => h('option', { value: val, selected: String(v ?? o.def ?? '') === String(val) }, l)));
    else inp = h('input', { type, value: v ?? '', placeholder: o.ph || '', autocomplete: 'off' });
    inputs[k] = { inp, type };
    return type === 'bool'
      ? h('div', { class: 'field' }, h('span', { class: 'lbl' }, label), h('label', { class: 'check' }, inp, o.hint || 'Enabled'))
      : h('div', { class: 'field' }, h('label', null, label), inp, o.hint ? h('span', { class: 'hint' }, o.hint) : null);
  }));
  const read = () => Object.fromEntries(Object.entries(inputs).map(([k, { inp, type }]) => [k, type === 'bool' ? (inp.checked ? 1 : 0) : inp.value]));
  return { el, read, inputs };
}

// ---------- General ----------
async function general(view) {
  view.append(h('div', { class: 'skel' }));
  let misc;
  try { misc = (await getCfg('misc')).misc || {}; } catch { view.replaceChildren(loadFail(() => { view.replaceChildren(); general(view); })); return; }
  const defs = [['download_dir', 'Temporary download folder'], ['complete_dir', 'Completed download folder'], ['dirscan_dir', 'Watched folder'],
    ['bandwidth_max', 'Maximum download speed', 'text', { ph: 'e.g. 20M', hint: 'Used as 100% for percentage limits. Empty = unlimited.' }],
    ['bandwidth_perc', 'Default speed limit (%)', 'number'], ['cache_limit', 'Article cache limit', 'text', { ph: '500M' }],
    ['host', 'Listen address'], ['port', 'Port', 'number'], ['username', 'Web username'], ['password', 'Web password', 'password']].filter(([k]) => k in misc);
  const f = form(defs, misc);
  const save = h('button', { class: 'btn primary', type: 'button', onclick: async () => {
    const now = f.read(); let n = 0;
    for (const [k, v] of Object.entries(now)) {
      if (String(v) === String(misc[k] ?? '')) continue;
      try { await api('set_config', { section: 'misc', keyword: k, value: v }); misc[k] = v; n++; } catch { return; }
    }
    toast(n ? `Saved ${n} setting${n > 1 ? 's' : ''}` : 'Nothing to save');
  } }, 'Save changes');

  const keyIn = h('input', { type: 'password', readOnly: true, value: apikey || misc.api_key || '', 'aria-label': 'API key', class: 'mono' });
  const show = h('button', { class: 'btn', type: 'button', onclick: () => { const t = keyIn.type === 'password'; keyIn.type = t ? 'text' : 'password'; show.textContent = t ? 'Hide' : 'Show'; } }, 'Show');
  const copy = h('button', { class: 'btn', type: 'button', onclick: async () => { try { await navigator.clipboard.writeText(keyIn.value); toast('API key copied'); } catch { keyIn.type = 'text'; keyIn.select(); } } }, 'Copy');
  const regen = h('button', { class: 'btn danger', type: 'button', onclick: async () => {
    const r = await confirmDialog({ title: 'Regenerate API key?', body: 'The old key stops working immediately. Apps like Sonarr and Radarr will need the new key.', confirm: 'Regenerate', danger: true });
    if (!r.ok) return;
    try { const j = await api('config', { name: 'set_apikey' }); setApikey(j.apikey); keyIn.value = j.apikey; toast('New API key generated'); } catch { /* toasted */ }
  } }, 'Regenerate');

  view.replaceChildren(
    h('div', { class: 'card pad' }, h('h3', { style: 'margin-bottom:12px' }, 'Folders & speed'), f.el, h('div', { class: 'row' }, save)),
    h('div', { class: 'section-title' }, h('h2', null, 'API key')),
    h('div', { class: 'card pad' }, h('div', { class: 'field' }, h('label', null, 'Used by third-party apps and this UI'), keyIn),
      h('div', { class: 'row' }, show, copy, regen)));
}

// ---------- Servers ----------
const SERVER_DEFS = [['displayname', 'Display name'], ['host', 'Host', 'text', { ph: 'news.example.com' }], ['port', 'Port', 'number'], ['connections', 'Connections', 'number'],
  ['username', 'Username'], ['password', 'Password', 'password'], ['ssl', 'SSL', 'bool', { hint: 'Encrypt the connection' }],
  ['ssl_verify', 'Certificate check', 'select', { options: [[0, 'None'], [1, 'Minimal'], [2, 'Medium'], [3, 'Strict']], def: 2 }],
  ['timeout', 'Timeout (s)', 'number'], ['retention', 'Retention (days)', 'number'], ['priority', 'Priority (0 = first)', 'number'],
  ['enable', 'Enabled', 'bool'], ['optional', 'Optional', 'bool', { hint: 'Skip temporarily on errors' }], ['notes', 'Notes']];

async function servers(view) {
  const box = h('div', { class: 'card' });
  const reload = async () => {
    let list = [];
    try { list = (await getCfg('servers')).servers || []; } catch { box.replaceChildren(loadFail(reload)); return; }
    box.replaceChildren(list.length ? h('ul', { class: 'list' }, list.map((s) => h('li', { class: 'item-row' },
      h('span', { class: 'dot ' + (flag(s.enable) ? 'on' : 'off'), title: flag(s.enable) ? 'Enabled' : 'Disabled' }),
      h('div', { class: 'grow' }, h('div', { class: 't' }, s.displayname || s.name), h('div', { class: 's' }, `${s.host}:${s.port} · ${s.connections} connections${flag(s.ssl) ? ' · SSL' : ''}`)),
      h('button', { class: 'btn sm', type: 'button', onclick: () => edit(s) }, icon('edit'), 'Edit'),
      h('button', { class: 'btn sm icon danger', type: 'button', 'aria-label': 'Delete ' + (s.displayname || s.name), onclick: async () => {
        const r = await confirmDialog({ title: 'Delete server?', body: s.displayname || s.name, confirm: 'Delete', danger: true });
        if (!r.ok) return;
        try { await api('del_config', { section: 'servers', keyword: s.name }); } catch { /* toasted */ }
        reload();
      } }, icon('trash')))))
      : h('div', { class: 'empty', style: 'border:0' }, icon('download'), h('div', { class: 'big' }, 'No news servers yet'), h('div', null, 'Add your Usenet provider to start downloading.')));
  };
  function edit(s) {
    const isNew = !s;
    s = s || { port: 563, connections: 8, ssl: 1, ssl_verify: 2, timeout: 60, enable: 1, priority: 0 };
    const f = form(SERVER_DEFS, s);
    const result = h('div');
    const testBtn = h('button', { class: 'btn', type: 'button', onclick: async (e) => {
      const v = f.read(); e.currentTarget.disabled = true; result.replaceChildren(h('div', { class: 'test-result' }, 'Testing…'));
      try {
        const r = (await api('config', { name: 'test_server', server: s.name || v.host, host: v.host, port: v.port, username: v.username, password: (s.name && /^\*+$/.test(v.password)) ? undefined : v.password, connections: v.connections, timeout: v.timeout, ssl: v.ssl, ssl_verify: v.ssl_verify })).value || {};
        result.replaceChildren(h('div', { class: 'test-result ' + (r.result ? 'ok' : 'bad') }, r.message));
      } catch { result.replaceChildren(); }
      e.currentTarget.disabled = false;
    } }, 'Test connection');
    modal(isNew ? 'Add server' : 'Edit server', [f.el, result], [
      { label: 'Cancel' },
      { label: 'Save', cls: 'primary', onClick: async () => {
        const v = f.read();
        if (!v.host) { toast('Host is required', 'error'); return false; }
        try { await api('set_config', { section: 'servers', name: s.name || v.displayname || v.host, ...v }); } catch { return false; }
        reload();
      } },
    ]).el.querySelector('.d-foot').prepend(testBtn);
    testBtn.style.marginRight = 'auto';
  }
  view.append(h('div', { class: 'toolbar' }, h('h2', null, 'News servers'), h('span', { class: 'grow' }), h('button', { class: 'btn primary sm', type: 'button', onclick: () => edit() }, icon('plus'), 'Add server')), box);
  box.append(h('div', { class: 'skel' }));
  reload();
}

// ---------- Categories ----------
const PP = [['', 'Default'], [0, 'Download only'], [1, 'Repair'], [2, 'Repair + Unpack'], [3, 'Repair + Unpack + Delete']];
const CAT_DEFS = [['name', 'Name'], ['pp', 'Post-processing', 'select', { options: PP }], ['script', 'Script', 'text', { ph: 'Default' }], ['dir', 'Folder', 'text', { hint: 'Relative to the completed folder' }],
  ['priority', 'Priority', 'select', { options: [[-100, 'Default'], [2, 'Force'], [1, 'High'], [0, 'Normal'], [-1, 'Low']], def: -100 }]];

async function categories(view) {
  const box = h('div', { class: 'card' });
  const reload = async () => {
    let list = [];
    try { list = (await getCfg('categories')).categories || []; } catch { box.replaceChildren(loadFail(reload)); return; }
    box.replaceChildren(h('ul', { class: 'list' }, list.map((c) => h('li', { class: 'item-row' },
      h('div', { class: 'grow' }, h('div', { class: 't' }, catName(c.name)), h('div', { class: 's' }, `Folder: ${c.dir || '(default)'} · ${(PP.find(([v]) => String(v) === String(c.pp)) || PP[0])[1]}`)),
      h('button', { class: 'btn sm', type: 'button', onclick: () => edit(c) }, icon('edit'), 'Edit'),
      c.name === '*' ? null : h('button', { class: 'btn sm icon danger', type: 'button', 'aria-label': 'Delete ' + c.name, onclick: async () => {
        const r = await confirmDialog({ title: 'Delete category?', body: c.name, confirm: 'Delete', danger: true });
        if (!r.ok) return;
        try { await api('del_config', { section: 'categories', keyword: c.name }); } catch { /* toasted */ }
        reload();
      } }, icon('trash'))))));
  };
  function edit(c) {
    const isNew = !c; c = c || { pp: '', priority: -100 };
    const f = form(CAT_DEFS, c);
    if (!isNew) f.inputs.name.inp.readOnly = true;
    modal(isNew ? 'Add category' : 'Edit category', f.el, [{ label: 'Cancel' }, { label: 'Save', cls: 'primary', onClick: async () => {
      const v = f.read();
      if (!v.name.trim()) { toast('Name is required', 'error'); return false; }
      try { await api('set_config', { section: 'categories', ...v }); } catch { return false; }
      reload();
    } }]);
  }
  view.append(h('div', { class: 'toolbar' }, h('h2', null, 'Categories'), h('span', { class: 'grow' }), h('button', { class: 'btn primary sm', type: 'button', onclick: () => edit() }, icon('plus'), 'Add category')), box);
  box.append(h('div', { class: 'skel' }));
  reload();
}

// ---------- Advanced: generic key/value editor ----------
function kvEditor(obj, onSave) {
  const rows = [];
  const el = h('div', { class: 'card', style: 'padding:var(--s2) 0' });
  for (const [k, v] of Object.entries(obj)) {
    if (v && typeof v === 'object' && !Array.isArray(v)) continue;
    const type = typeof v === 'boolean' ? 'bool' : typeof v === 'number' ? 'num' : 'str';
    const orig = Array.isArray(v) ? v.join(',') : v;
    const inp = type === 'bool' ? h('input', { type: 'checkbox', checked: v }) : h('input', { type: type === 'num' ? 'number' : 'text', step: 'any', value: orig ?? '' });
    const row = h('div', { class: 'kvrow' }, h('label', { for: '' }, k), inp);
    const get = () => (type === 'bool' ? inp.checked : inp.value);
    const changed = () => String(get()) !== String(orig ?? '');
    const mark = () => row.classList.toggle('changed', changed());
    inp.addEventListener('input', mark); inp.addEventListener('change', mark);
    inp.id = 'kv-' + k; row.firstChild.setAttribute('for', inp.id);
    rows.push({ k, get, changed, type });
    el.append(row);
  }
  const save = h('button', { class: 'btn primary', type: 'button', onclick: () => onSave(rows) }, 'Save changes');
  return h('div', null, el, h('div', { class: 'row', style: 'margin-top:12px' }, save));
}

async function advanced(view) {
  let all;
  view.append(h('div', { class: 'skel' }));
  try { all = (await getCfg()); } catch { view.replaceChildren(loadFail(() => { view.replaceChildren(); advanced(view); })); return; }
  const names = Object.keys(all);
  let section = sessionStorageGet('cfg-section') || (names.includes('misc') ? 'misc' : names[0]);
  if (!names.includes(section)) section = names[0];
  const sel = h('select', { 'aria-label': 'Config section', style: 'max-width:220px', onchange: () => { section = sel.value; sessionStorageSet('cfg-section', section); draw(); } },
    names.map((n) => h('option', { value: n, selected: n === section }, n)));
  const body = h('div');
  view.replaceChildren(h('div', { class: 'toolbar' }, h('h2', null, 'All settings'), h('span', { class: 'grow' }), sel),
    h('p', { class: 'muted', style: 'margin:0 0 12px' }, 'Direct access to every config key. Edited keys are highlighted; passwords shown as asterisks are left unchanged.'), body);

  async function draw() {
    body.replaceChildren(h('div', { class: 'skel' }));
    let data;
    try { data = (await getCfg(section))[section]; } catch { return; }
    if (Array.isArray(data)) {
      let idx = 0;
      const pick = h('select', { 'aria-label': 'Item', style: 'max-width:240px', onchange: () => { idx = +pick.value; drawItem(); } }, data.map((d, i) => h('option', { value: i }, d.displayname || d.name || '#' + i)));
      const slot = h('div');
      const drawItem = () => {
        const item = data[idx]; if (!item) { slot.replaceChildren(h('div', { class: 'empty' }, 'No items in this section.')); return; }
        slot.replaceChildren(kvEditor(item, async (rows) => {
          const ch = rows.filter((r) => r.changed());
          if (!ch.length) return toast('Nothing to save');
          const params = { section, name: item.name };
          for (const [k, v] of Object.entries(item)) if (!(v && typeof v === 'object' && !Array.isArray(v))) params[k] = Array.isArray(v) ? v.join(',') : v;
          for (const r of ch) params[r.k] = r.type === 'bool' ? (r.get() ? 1 : 0) : r.get();
          try { await api('set_config', params); toast('Saved'); draw(); } catch { /* toasted */ }
        }));
      };
      body.replaceChildren(data.length ? h('div', { class: 'toolbar' }, pick) : '', slot);
      drawItem();
    } else {
      body.replaceChildren(kvEditor(data || {}, async (rows) => {
        const ch = rows.filter((r) => r.changed());
        if (!ch.length) return toast('Nothing to save');
        for (const r of ch) {
          try { await api('set_config', { section, keyword: r.k, value: r.type === 'bool' ? (r.get() ? 1 : 0) : r.get() }); } catch { return; }
        }
        toast(`Saved ${ch.length} setting${ch.length > 1 ? 's' : ''}`); draw();
      }));
    }
  }
  draw();
}
function sessionStorageGet(k) { try { return sessionStorage.getItem(k); } catch { return null; } }
function sessionStorageSet(k, v) { try { sessionStorage.setItem(k, v); } catch { /* ignore */ } }
