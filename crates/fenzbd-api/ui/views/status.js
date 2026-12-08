// Status view: per-server connection state, system facts, warnings.
import { api } from '../api.js';
import { h, icon, toast, fmtTime, fmtSpeed, parseUnits } from '../util.js';
import { every } from '../state.js';

export function mount(root) {
  const facts = h('div', { class: 'facts' });
  const servers = h('div', { class: 'card' });
  const warns = h('div', { class: 'card' });
  const clear = h('button', { class: 'btn sm', type: 'button', onclick: async () => { try { await api('warnings', { name: 'clear' }); } catch { /* toasted */ } loadWarn(); } }, 'Clear');
  root.append(
    h('div', { class: 'section-title' }, h('h2', null, 'System')), facts,
    h('div', { class: 'section-title' }, h('h2', null, 'Servers')), servers,
    h('div', { class: 'section-title' }, h('h2', null, 'Warnings'), h('span', { class: 'grow' }), clear), warns);

  const fact = (k, v) => h('div', { class: 'card fact' }, h('div', { class: 'k' }, k), h('div', { class: 'v' }, v ?? '—'));

  async function loadStatus(force) {
    try {
      const { status: s } = await api('fullstatus', { skip_dashboard: 1 }, { quiet: !force });
      facts.replaceChildren(...[fact('Version', s.version), fact('Uptime', s.uptime), fact('Download folder', s.downloaddir),
        fact('Complete folder', s.completedir), fact('Disk speed', s.downloaddirspeed ? `${s.downloaddirspeed} MB/s` : null),
        fact('Cache', s.cache_size ? `${s.cache_size} (${s.cache_art} articles)` : null),
        s.new_release ? fact('Update available', s.new_release) : null].filter(Boolean));
      const list = s.servers || [];
      if (!list.length) {
        servers.replaceChildren(h('div', { class: 'empty', style: 'border:0' }, h('div', { class: 'big' }, 'No servers configured'), h('a', { href: '#/config/servers' }, 'Add a news server')));
      } else {
        servers.replaceChildren(h('ul', { class: 'list' }, list.map((sv, i) => {
          const err = sv.servererror, on = sv.serveractive;
          const conns = sv.serverconnections || [];
          return h('li', { class: 'item-row', style: 'align-items:flex-start' },
            h('span', { class: 'dot ' + (err ? 'err' : on ? 'on' : 'off'), style: 'margin-top:6px', title: err ? 'Error' : on ? 'Active' : 'Idle' }),
            h('div', { class: 'grow' }, h('div', { class: 't' }, sv.servername, sv.serverssl ? h('span', { class: 'tag', style: 'margin-left:8px' }, 'SSL') : null),
              h('div', { class: 's' }, `${sv.serveractiveconn ?? 0} of ${sv.servertotalconn ?? 0} connections · ${fmtSpeed(parseUnits(sv.serverbps))}${sv.serveripaddress ? ' · ' + sv.serveripaddress : ''}`),
              err ? h('div', { class: 'failmsg', style: 'margin:6px 0 0' }, err) : null,
              conns.length ? h('div', { class: 's', style: 'margin-top:4px' }, conns.slice(0, 4).map((c) => h('div', { class: 'mono', style: 'overflow:hidden;text-overflow:ellipsis' }, `${c.nzo_name || ''} ${c.art_name ? '· ' + c.art_name : ''}`))) : null),
            err ? h('button', { class: 'btn sm', type: 'button', onclick: async () => { try { await api('status', { name: 'unblock_server', value: sv.servername }); toast('Server unblocked'); } catch { /* toasted */ } loadStatus(true); } }, 'Unblock') : null);
        })));
      }
    } catch {
      if (!servers.firstChild?.classList?.contains('failmsg') && !facts.children.length) servers.replaceChildren(h('div', { class: 'failmsg', style: 'margin:12px' }, 'Could not load status. Retrying…'));
    }
  }
  async function loadWarn() {
    try {
      const { warnings } = await api('warnings', {}, { quiet: true });
      clear.hidden = !warnings.length;
      warns.replaceChildren(warnings.length
        ? h('ul', { class: 'list' }, warnings.slice().reverse().map((w) => h('li', { class: 'warn-item' },
          h('span', { class: 'tag ' + (w.type === 'WARNING' ? 'warn' : 'bad') }, w.type),
          h('div', { style: 'flex:1;min-width:0;word-break:break-word' }, w.text), h('span', { class: 'muted', style: 'white-space:nowrap' }, fmtTime(w.time)))))
        : h('div', { class: 'empty', style: 'border:0' }, icon('check'), h('div', { class: 'big' }, 'No warnings')));
    } catch { /* quiet */ }
  }
  loadStatus(true); loadWarn();
  const stop1 = every(() => loadStatus(false), 3000), stop2 = every(loadWarn, 6000);
  return { destroy() { stop1(); stop2(); } };
}
