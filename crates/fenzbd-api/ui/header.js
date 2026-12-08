// Status bar: speed (with sparkline), time/size left, disk, pause + speed-limit controls.
import { api } from './api.js';
import { h, icon, menu, popover, closePop, modal, fmtLeft, fmtBytes } from './util.js';
import { state, subscribe, refreshQueue } from './state.js';

const stat = (k, cls = '') => {
  const v = h('div', { class: 'v' });
  return { el: h('div', { class: 'stat ' + cls }, h('div', { class: 'k' }, k), v), v };
};

function sparkline(vals) {
  const W = 72, H = 22, max = Math.max(...vals, 1);
  if (vals.length < 2) return '';
  const pts = vals.map((v, i) => [i / (vals.length - 1) * W, H - 2 - v / max * (H - 4)]);
  const line = pts.map((p, i) => (i ? 'L' : 'M') + p[0].toFixed(1) + ' ' + p[1].toFixed(1)).join('');
  return `${line}L${W} ${H}L0 ${H}Z|${line}`;
}

export function mountHeader(root) {
  const speed = stat('Speed', 'speed'), left = stat('Time left'), size = stat('Remaining'), disk = stat('Free space');
  const svgNS = 'http://www.w3.org/2000/svg';
  const spark = document.createElementNS(svgNS, 'svg');
  spark.setAttribute('class', 'spark'); spark.setAttribute('viewBox', '0 0 72 22'); spark.setAttribute('aria-hidden', 'true');
  const area = document.createElementNS(svgNS, 'path'); area.setAttribute('class', 'area');
  const line = document.createElementNS(svgNS, 'path');
  spark.append(area, line);
  speed.el.append(spark);

  const pauseMain = h('button', { class: 'btn', type: 'button', onclick: toggle });
  const pauseCaret = h('button', {
    class: 'btn', type: 'button', 'aria-label': 'Pause options', 'aria-haspopup': 'menu',
    onclick: () => menu(pauseCaret, [
      state.queue?.paused ? { label: 'Resume now', onClick: () => act(api('resume')) } : null,
      { heading: 'Pause for' },
      ...[5, 15, 30, 60].map((m) => ({ label: `${m} minutes`, onClick: () => act(api('config', { name: 'set_pause', value: m })) })),
      { label: 'Custom…', onClick: customPause },
      !state.queue?.paused ? { divider: true } : null,
      !state.queue?.paused ? { label: 'Pause indefinitely', onClick: () => act(api('pause')) } : null,
    ], { align: 'right' }),
  }, icon('down'));
  const limit = h('button', { class: 'btn', type: 'button', 'aria-haspopup': 'dialog', onclick: limitPopover }, icon('gauge'), h('span', { class: 'lbl' }, 'No limit'));
  root.append(speed.el, left.el, size.el, disk.el,
    h('div', { class: 'controls' }, limit, h('span', { class: 'split' }, pauseMain, pauseCaret)));

  async function act(p) { try { await p; } catch { /* toasted */ } refreshQueue(); }
  function toggle() { return act(api(state.queue?.paused ? 'resume' : 'pause')); }
  function customPause() {
    const inp = h('input', { type: 'number', min: 1, value: 20, 'aria-label': 'Minutes' });
    const go = (_, close) => { const m = parseInt(inp.value, 10); if (m > 0) { act(api('config', { name: 'set_pause', value: m })); } else return false; };
    modal('Pause for…', h('div', { class: 'field' }, h('label', null, 'Minutes'), inp), [
      { label: 'Cancel' }, { label: 'Pause', cls: 'primary', onClick: go },
    ]);
    inp.addEventListener('keydown', (e) => { if (e.key === 'Enter') inp.closest('dialog').querySelector('.btn.primary').click(); });
  }
  function limitPopover() {
    const inp = h('input', { placeholder: 'e.g. 50%, 2M, 500K', 'aria-label': 'Speed limit', value: '' });
    const apply = (v) => { closePop(); act(api('config', { name: 'speedlimit', value: v })); };
    const form = h('form', { class: 'pad', onsubmit: (e) => { e.preventDefault(); apply(inp.value.trim()); } },
      h('div', { class: 'field', style: 'margin:0 0 8px' }, h('label', null, 'Limit download speed'), inp,
        h('span', { class: 'hint' }, 'Percent of max speed, or absolute (2M, 500K).')),
      h('div', { class: 'row' }, h('button', { class: 'btn primary sm', type: 'submit' }, 'Apply'),
        h('button', { class: 'btn sm', type: 'button', onclick: () => apply('') }, 'Remove limit'),
        ...['25%', '50%', '75%'].map((p) => h('button', { class: 'btn sm ghost', type: 'button', onclick: () => apply(p) }, p))));
    popover(limit, form, { align: 'right' });
    inp.focus();
  }

  function render() {
    const q = state.queue;
    if (!q) return;
    const bps = (parseFloat(q.kbpersec) || 0) * 1024, [sv, su] = fmtBytes(bps).split(' ');
    speed.v.replaceChildren(sv, h('small', null, ` ${su}/s`));
    const s = sparkline(state.speeds).split('|');
    area.setAttribute('d', s[0] || ''); line.setAttribute('d', s[1] || '');
    left.v.textContent = fmtLeft(q.timeleft) || '—';
    size.v.textContent = q.sizeleft || '0 B';
    disk.v.textContent = q.diskspace1_norm ? q.diskspace1_norm + 'B' : (q.diskspace1 ? q.diskspace1 + ' GB' : '—');
    const abs = Number(q.speedlimit_abs) || 0, perc = Number(q.speedlimit) || 0;
    limit.querySelector('.lbl').textContent = abs ? (perc && perc < 100 ? perc + '%' : abs >= 1048576 ? (abs / 1048576).toFixed(1) + ' MB/s' : Math.round(abs / 1024) + ' KB/s') : 'No limit';
    const paused = !!q.paused;
    pauseMain.className = 'btn' + (paused ? ' paused' : '');
    const timed = paused && q.pause_int && q.pause_int !== '0';
    pauseMain.replaceChildren(icon(paused ? 'play' : 'pause'), h('span', { class: 'lbl-txt' }, paused ? (timed ? `Resume (${q.pause_int})` : 'Resume') : 'Pause'));
    pauseMain.setAttribute('aria-label', paused ? 'Resume downloading' : 'Pause downloading');
    document.title = (q.noofslots_total ? `${fmtBytes((parseFloat(q.kbpersec) || 0) * 1024)}/s · ` : '') + (paused ? 'Paused · ' : '') + 'fenzbd';
  }
  subscribe(render);
  render();
}
