// The machine at the bottom: its cassette, its display and its level lights.
import { $, escape } from './shared.js';

/* ── A cassette ── */
export const cassette = (name) => `<span class="cassette" aria-hidden="true"><span class="sleeve"><span class="side">A</span><span class="name cut-line">${escape(name)}</span></span>
  <span class="window"><span class="reel"><i></i></span><span class="reel second"><i></i></span></span><span class="foot"></span></span>`;

/* ── Digits of seven bars: top, the upper two, the middle, the lower two, the bottom ── */
const BARS = ['6,0 34,0 28,7 12,7', '4,3 11,9 11,29 4,34 1,31 1,6', '36,3 39,6 39,31 36,34 29,29 29,9', '6,36 11,32 29,32 34,36 29,40 11,40', '4,38 11,43 11,63 4,69 1,66 1,41', '36,38 39,41 39,66 36,69 29,63 29,43', '12,65 28,65 34,72 6,72'];
const LIT = { 0: '1110111', 1: '0010010', 2: '1011101', 3: '1011011', 4: '0111010', 5: '1101011', 6: '1101111', 7: '1010010', 8: '1111111', 9: '1111011', '-': '0001000' };
let shown = '';

export function showTime(seconds) {
  const whole = Math.max(0, Math.ceil(seconds ?? 0));
  const [hours, minutes] = [Math.floor(whole / 3600), Math.floor(whole / 60)];
  const two = (n) => String(n).padStart(2, '0');
  const text = seconds === null ? '--:--' : hours ? `${hours}:${two(minutes % 60)}:${two(whole % 60)}` : `${two(minutes)}:${two(whole % 60)}`;
  if (text === shown) return;
  shown = text;
  let x = 0;
  const parts = [...text].map((c) => {
    const at = x;
    x += c === ':' ? 18 : 48;
    if (c === ':') return `<path ${seconds === null ? 'class="off"' : ''} d="M${at + 2} 20h8v8h-8zM${at + 2} 46h8v8h-8z"/>`;
    return BARS.map((points, i) => `<polygon transform="translate(${at})" points="${points}" ${LIT[c][i] === '1' && seconds !== null ? '' : 'class="off"'}/>`).join('');
  });
  $('clock').setAttribute('viewBox', `0 0 ${x - 8} 72`);
  $('clock').setAttribute('preserveAspectRatio', 'xMinYMid meet');
  $('clock').setAttribute('aria-label', seconds === null ? 'Nothing to read' : `${text} left`);
  $('clock').innerHTML = parts.join('');
}

/* ── One bar of lights for each moment, the latest on the right ── */
export function showLevels(levels, playing) {
  const meter = $('meter');
  if (!meter.clientWidth) return;
  const bars = Math.max(8, Math.floor(meter.clientWidth / 18));
  while (meter.childElementCount < bars) meter.append(document.createElement('i'));
  while (meter.childElementCount > bars) meter.lastChild.remove();
  for (let i = 0; i < bars; i++) {
    const level = playing ? levels[levels.length - bars + i] ?? 0 : 0;
    const lit = String(Math.min(10, Math.round(level * 18)));
    const bar = meter.children[i];
    if (bar.dataset.lit !== lit) { bar.dataset.lit = lit; bar.style.setProperty('--l', lit); }
  }
}
