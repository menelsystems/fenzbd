// Canned, stateful responses shaped per docs/spec/api.md. Used only with `?mock`.
const GiB = 1073741824, MiB = 1048576;
const units = (b, p = 'B') => { const u = ['', 'K', 'M', 'G', 'T']; let i = 0; while (b >= 1024 && i < 4) { b /= 1024; i++; } return i ? `${b.toFixed(i > 1 ? 1 : 0)} ${u[i]}${p}` : `${Math.round(b)} ${p}`; };
const now = () => Math.floor(Date.now() / 1000);
const PRI = { 2: 'Force', 1: 'High', 0: 'Normal', '-1': 'Low', '-100': 'Normal' };

let paused = false, pauseUntil = 0, limitAbs = 0, seq = 10, apikey = 'a1b2c3d4e5f60718293a4b5c6d7e8f90';
const mk = (name, mb, cat, pri = 0, done = 0, status = 'Queued') => ({ nzo_id: 'SABnzbd_nzo_' + (seq++).toString(36).padStart(8, 'x'), filename: name, cat, pri, mb, done, status, labels: [] });
let jobs = [
  mk('Ubuntu.24.04.Desktop.amd64.iso', 5800, 'software', 0, 0.62, 'Downloading'),
  mk('Some.Show.S02E05.1080p.WEB-DL.DDP5.1.H.264-GRP', 3400, 'tv', 1, 0.18, 'Downloading'),
  mk('A.Movie.2023.2160p.UHD.BluRay.x265-FOO', 21800, 'movies', 0, 0, 'Queued'),
  mk('Album.Name-2024-FLAC-WEB', 480, 'music', -1, 0, 'Paused'),
  mk('Long.Running.Documentary.Series.Complete.720p', 12400, '*', 0, 0, 'Queued'),
];
jobs[3].labels = ['ENCRYPTED'];
const mkHist = (i) => {
  const failed = i % 5 === 2, bytes = Math.round((200 + (i * 937) % 9000) * MiB);
  return {
    completed: now() - i * 5400 - 120, name: `Release.Number.${i + 1}.1080p.WEB-DL-GRP`, nzb_name: `Release.Number.${i + 1}.nzb`, category: ['tv', 'movies', '*'][i % 3], pp: 'D', script: 'None',
    report: '', url: '', status: failed ? 'Failed' : 'Completed', nzo_id: 'SABnzbd_nzo_hist' + i, storage: failed ? '' : `/data/complete/${['tv', 'movies', ''][i % 3]}/Release.Number.${i + 1}`, path: '', script_line: '',
    download_time: 120 + i * 31, postproc_time: 12 + i, downloaded: bytes, fail_message: failed ? 'Aborted, cannot be completed - https://sabnzbd.org/not-complete' : '', url_info: '', bytes, md5sum: '', password: '', duplicate_key: null, archive: false,
    time_added: now() - i * 5400 - 900, size: units(bytes), action_line: '', loaded: false, retry: failed,
    stage_log: [{ name: 'Download', actions: [`Downloaded in ${2 + i} minutes at an average of 18.2 MB/s`, 'Age: 3d'] }, { name: 'Servers', actions: ['eweka=412 MB'] },
      ...(failed ? [] : [{ name: 'Repair', actions: ['[Release.Number] Quick Check OK'] }, { name: 'Unpack', actions: ['[Release.Number] Unpacked 3 files/folders in 4 seconds'] }])],
  };
};
let history = Array.from({ length: 47 }, (_, i) => mkHist(i));
let warnings = [{ type: 'WARNING', text: 'Server news.example.com:563 timed out, retrying in 30 seconds', time: now() - 300, origin: 'downloader' }, { type: 'ERROR', text: 'Failed to unpack Release.Number.3: wrong password', time: now() - 3600, origin: 'newsunpack' }];
let cats = [
  { name: '*', order: 0, pp: '3', script: 'None', dir: '', newzbin: '', priority: -100 }, { name: 'movies', order: 1, pp: '', script: 'Default', dir: 'movies', newzbin: '', priority: -100 },
  { name: 'tv', order: 2, pp: '', script: 'Default', dir: 'tv', newzbin: '', priority: -100 }, { name: 'music', order: 3, pp: '2', script: 'Default', dir: 'music', newzbin: '', priority: -1 },
  { name: 'software', order: 4, pp: '', script: 'Default', dir: 'software', newzbin: '', priority: -100 },
];
let servers = [
  { name: 'news.example.com', displayname: 'Primary', host: 'news.example.com', port: 563, timeout: 60, username: 'user', password: '**********', connections: 20, ssl: 1, ssl_verify: 2, enable: 1, required: 0, optional: 0, retention: 3000, priority: 0, notes: '' },
  { name: 'backup.example.net', displayname: 'Backup (block)', host: 'backup.example.net', port: 119, timeout: 60, username: '', password: '', connections: 5, ssl: 0, ssl_verify: 0, enable: 0, required: 0, optional: 1, retention: 0, priority: 1, notes: 'fill account' },
];
const misc = { download_dir: '/data/incomplete', complete_dir: '/data/complete', dirscan_dir: '', bandwidth_max: '', bandwidth_perc: 0, cache_limit: '500M', host: '127.0.0.1', port: 8080, username: '', password: '', api_key: apikey, language: 'en', auto_browser: false, history_retention: '' };

function speedBps() { return paused ? 0 : 14.2 * MiB + Math.sin(Date.now() / 3000) * 3 * MiB; }
function tick() {
  if (pauseUntil && Date.now() > pauseUntil) { paused = false; pauseUntil = 0; }
  const bps = speedBps(), act = jobs.filter((j) => j.status === 'Downloading' || (j.pri === 2 && j.status !== 'Paused'));
  for (const j of act) { j.done = Math.min(1, j.done + (bps / Math.max(1, act.length) * 1.5) / (j.mb * MiB)); }
  for (const j of jobs.filter((x) => x.done >= 1)) { jobs.splice(jobs.indexOf(j), 1); history.unshift({ ...mkHist(0), name: j.filename, nzo_id: j.nzo_id, category: j.cat, completed: now() }); }
  // first non-paused queued job starts when none are downloading
  if (!jobs.some((j) => j.status === 'Downloading')) { const n = jobs.find((j) => j.status === 'Queued'); if (n) n.status = 'Downloading'; }
}
setInterval(tick, 1500);

function slot(j, i, leftBefore) {
  const bps = speedBps(), left = j.mb * MiB * (1 - j.done);
  const st = paused && j.status === 'Downloading' ? 'Queued' : j.status;
  return {
    index: i, nzo_id: j.nzo_id, unpackopts: '3', priority: PRI[j.pri] ?? 0, script: 'None', filename: j.filename, labels: j.labels, password: '', cat: j.cat,
    mbleft: (left / MiB).toFixed(2), mb: j.mb.toFixed(2), size: units(j.mb * MiB), sizeleft: units(left), percentage: String(Math.floor(j.done * 100)), mbmissing: '0.00', direct_unpack: null,
    status: st === 'Downloading' ? 'Downloading' : st, timeleft: st === 'Downloading' && bps ? fmtT((left + leftBefore) / bps) : '0:00:00', avg_age: '3d', time_added: now() - 4000,
  };
}
const fmtT = (s) => { s = Math.round(s); const h = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60); return `${h}:${String(m).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`; };

function queue() {
  const bps = speedBps(); let before = 0;
  const slots = jobs.map((j, i) => { const s = slot(j, i, before); before += j.mb * MiB * (1 - j.done); return s; });
  const left = jobs.filter((j) => j.status !== 'Paused').reduce((a, j) => a + j.mb * MiB * (1 - j.done), 0);
  const remain = pauseUntil ? Math.max(0, Math.round((pauseUntil - Date.now()) / 1000)) : 0;
  return {
    version: '4.5.0', paused, pause_int: pauseUntil ? `${Math.floor(remain / 60)}:${String(remain % 60).padStart(2, '0')}` : '0', paused_all: false,
    diskspace1: '412.30', diskspace2: '1210.80', diskspace1_norm: units(412.3 * GiB, ''), diskspace2_norm: units(1210.8 * GiB, ''), diskspacetotal1: '931.00', diskspacetotal2: '1862.00',
    speedlimit: limitAbs ? '50' : '0', speedlimit_abs: String(limitAbs), have_warnings: String(warnings.length), finishaction: null, quota: '0 B', have_quota: false, left_quota: '0 B',
    cache_art: '12', cache_size: '1.2 MB', kbpersec: (bps / 1024).toFixed(2), speed: units(bps, ''), mbleft: (left / MiB).toFixed(2), mb: '0', sizeleft: units(left), size: units(left),
    noofslots_total: jobs.filter((j) => j.status !== 'Paused').length, status: paused ? 'Paused' : bps ? 'Downloading' : 'Idle', timeleft: !paused && bps && left ? fmtT(left / bps) : '0:00:00',
    noofslots: jobs.length, start: 0, limit: 0, finish: 0, slots,
  };
}
const ids = (v) => String(v || '').split(',').filter(Boolean);
const ok = { status: true };
const delay = (v) => new Promise((r) => setTimeout(() => r(v), 60));
const sect = (n) => (n === 'servers' ? servers : n === 'categories' ? cats : n === 'misc' ? misc : null);

export async function handle(q, files) {
  const { mode, name, value, value2 } = q;
  switch (mode) {
    case 'queue': {
      if (name === 'delete') { const all = value === 'all' ? jobs.map((j) => j.nzo_id) : ids(value); jobs = jobs.filter((j) => !all.includes(j.nzo_id)); return delay({ status: true, nzo_ids: all }); }
      if (name === 'pause' || name === 'resume') { ids(value).forEach((i) => { const j = jobs.find((x) => x.nzo_id === i); if (j) j.status = name === 'pause' ? 'Paused' : 'Queued'; }); return delay({ status: true, nzo_ids: ids(value) }); }
      if (name === 'priority') { ids(value).forEach((i) => { const j = jobs.find((x) => x.nzo_id === i); if (j) j.pri = +value2; }); return delay({ position: 0 }); }
      if (name === 'purge') { jobs = []; return delay({ status: true, nzo_ids: [] }); }
      return { queue: queue() };
    }
    case 'switch': {
      const from = jobs.findIndex((j) => j.nzo_id === value); if (from < 0) return { result: { position: -1, priority: 0 } };
      const [j] = jobs.splice(from, 1); let to = /^\d+$/.test(value2) ? +value2 : jobs.findIndex((x) => x.nzo_id === value2);
      if (to < 0) to = 0;
      jobs.splice(to, 0, j); return delay({ result: { position: to, priority: j.pri } });
    }
    case 'change_cat': ids(value).forEach((i) => { const j = jobs.find((x) => x.nzo_id === i); if (j) j.cat = value2; }); return delay(ok);
    case 'pause': paused = true; pauseUntil = 0; return ok;
    case 'resume': paused = false; pauseUntil = 0; return ok;
    case 'config':
      if (name === 'set_pause') { const m = +value; paused = m > 0; pauseUntil = m > 0 ? Date.now() + m * 60000 : 0; return ok; }
      if (name === 'speedlimit') { limitAbs = value ? (/%/.test(value) ? 10 * MiB * parseInt(value, 10) / 100 : parseFloat(value) * (/M/i.test(value) ? MiB : /K/i.test(value) ? 1024 : 1)) : 0; return ok; }
      if (name === 'set_apikey') { apikey = Array.from({ length: 32 }, () => '0123456789abcdef'[Math.random() * 16 | 0]).join(''); misc.api_key = apikey; return { apikey }; }
      if (name === 'test_server') { await new Promise((r) => setTimeout(r, 700)); return q.host ? { value: { result: !/bad/.test(q.host), message: /bad/.test(q.host) ? 'Timed out' : 'Connection Successful!' } } : { value: { result: false, message: 'The hostname is not set.' } }; }
      return { status: false, error: 'not implemented' };
    case 'get_cats': return { categories: cats.map((c) => c.name) };
    case 'get_scripts': return { scripts: ['None'] };
    case 'addurl': case 'addfile': {
      const n = mode === 'addurl' ? (q.nzbname || q.name.split('/').pop()) : (q.nzbname || files[0].name.replace(/\.nzb$/, ''));
      const j = mk(n, 700 + Math.random() * 4000, q.cat || '*', q.priority === undefined ? 0 : +q.priority); jobs.push(j); return delay({ status: true, nzo_ids: [j.nzo_id] });
    }
    case 'history': {
      if (name === 'delete') { const v = q.value; history = history.filter((h) => !(v === 'all' || (v === 'failed' && h.status === 'Failed') || (v === 'completed' && h.status === 'Completed') || ids(v).includes(h.nzo_id))); return delay(ok); }
      let l = history; const s = (q.search || '').toLowerCase();
      if (s) l = l.filter((h) => h.name.toLowerCase().includes(s)); if (q.status) l = l.filter((h) => q.status.split(',').includes(h.status));
      const start = +q.start || 0, limit = +q.limit || 10;
      return { history: { total_size: '48.2 G', month_size: '48.2 G', week_size: '12.3 G', day_size: '1.8 G', slots: l.slice(start, start + limit), ppslots: 0, noofslots: l.length, last_history_update: 1, version: '4.5.0' } };
    }
    case 'retry': { const h = history.find((x) => x.nzo_id === value); if (!h) return { status: false, error: 'item does not exist' }; history = history.filter((x) => x !== h); const j = mk(h.name, 900, h.category); jobs.push(j); return delay({ status: true, nzo_id: j.nzo_id }); }
    case 'retry_all': history.filter((h) => h.status === 'Failed').forEach((h) => { history = history.filter((x) => x !== h); jobs.push(mk(h.name, 900, h.category)); }); return delay({ status: [] });
    case 'warnings': if (name === 'clear') { warnings = []; return ok; } return { warnings };
    case 'fullstatus': case 'status':
      if (name === 'unblock_server') return ok;
      return { status: {
        ...queue(), version: '4.5.0', uptime: '3h', downloaddir: '/data/incomplete', completedir: '/data/complete', downloaddirspeed: 812, completedirspeed: 640, new_release: '',
        servers: [{ servername: 'news.example.com', serveractive: !paused, serveractiveconn: paused ? 0 : 18, servertotalconn: 20, serverconnections: [{ thrdnum: 1, art_name: 'part12of40.rar', nzf_name: 'x', nzo_name: jobs[0]?.filename || '' }], serverssl: true, serveripaddress: '203.0.113.7', serverwarning: '', servererror: '', serverpriority: 0, serveroptional: false, serverbps: '14.2 M' },
          { servername: 'backup.example.net', serveractive: false, serveractiveconn: 0, servertotalconn: 5, serverconnections: [], serverssl: false, serveripaddress: null, serverwarning: '', servererror: 'Authentication failed', serverpriority: 1, serveroptional: true, serverbps: '0' }] } };
    case 'get_config': {
      const { section, keyword } = q;
      if (!section) return { config: { misc, servers, categories, rss: [], sorters: [], indexers: [], logging: { log_level: 1, max_log_size: 5242880 } } };
      if (section === 'logging') return { config: { logging: { log_level: 1, max_log_size: 5242880 } } };
      const d = sect(section) ?? (section === 'rss' || section === 'sorters' || section === 'indexers' ? [] : null);
      if (d === null) return { config: {} };
      if (keyword && !Array.isArray(d)) return { config: { [section]: { [keyword]: d[keyword] } } };
      return { config: { [section]: d } };
    }
    case 'set_config': {
      const d = sect(q.section); if (!d) return { status: false, error: 'Config item does not exist' };
      const { mode: _m, output: _o, apikey: _a, section, keyword, value: val, ...rest } = q;
      if (Array.isArray(d)) {
        const key = rest.name; let it = d.find((x) => x.name === key);
        if (!it) { it = {}; d.push(it); } for (const [k, v] of Object.entries(rest)) it[k] = /^-?\d+$/.test(v) && typeof it[k] === 'number' ? +v : v;
        return delay({ config: { [section]: [it] } });
      }
      d[keyword] = typeof d[keyword] === 'number' ? +val : val; return delay({ config: { [section]: { [keyword]: d[keyword] } } });
    }
    case 'del_config': { const d = sect(q.section); if (Array.isArray(d)) { const i = d.findIndex((x) => x.name === q.keyword); if (i >= 0) d.splice(i, 1); return delay(ok); } return { status: false, error: 'not implemented' }; }
    case 'version': return { version: '4.5.0' };
    default: return { status: false, error: 'not implemented' };
  }
}
