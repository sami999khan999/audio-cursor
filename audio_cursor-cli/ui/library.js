// The texts read lately, and the MP3s that were saved.
import { call, ask } from './bridge.js';
import { icon } from './icons.js';
import { $, state, escape, plural, choice, band, attempt, minutes, time } from './shared.js';

let tab = 'texts';
let sure = 0;

const empty = (title, text) => `<div class="empty"><h1>${title}</h1><p>${text}</p></div>`;

function texts() {
  const { recent, recentLengths } = state.status;
  if (!recent.length) return empty('Nothing read yet', 'The texts you listen to are listed here, so you can hear or save them again.');
  return `${recent.map((text, i) => `<div class="tape" style="--band: ${band(text)}"><button class="pick" data-again="${i}"><span class="wide cut-line" dir="auto">${escape(text)}</span>
      <span class="meta">${plural(recentLengths[i] ?? text.length, 'letter')}, ${time(minutes(text, recentLengths[i]))}</span></button>
    <button class="bare" data-save="${i}" aria-label="Save it as an MP3" data-tip="Save as MP3">${icon('save', 16)}</button>
    <button class="bare" data-forget="${i}" aria-label="Remove it from the list" data-tip="Remove">${icon('trash', 16)}</button></div>`).join('')}
    <p class="meta note">${state.config.remember_texts ? 'Kept on this computer until you remove them.' : 'Forgotten when Audio Cursor stops. Settings can keep them.'}</p>`;
}

async function files() {
  const saved = await attempt(call('saved')) ?? [];
  if (!saved.length) return empty('No MP3s yet', 'Press Save as MP3 in the player and the file is listed here.');
  const day = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
  // 48 kbit/s, as they all are
  const length = (size) => `${Math.floor(size / 6000 / 60)}:${String(Math.floor(size / 6000) % 60).padStart(2, '0')}`;
  return saved.map(({ name, size, at }) => `<div class="tape" style="--band: ${band(name)}"><button class="pick" data-file="${escape(name)}"><span class="wide cut-line" dir="auto">${escape(name.replace(/\.mp3$/i, ''))}</span>
      <span class="meta">${at ? `${day.format(at)}, ` : ''}${length(size)}</span></button></div>`).join('');
}

export async function showLibrary() {
  choice($('library-tab'), [['texts', 'Texts'], ['files', 'MP3s']], tab, (chosen) => { tab = chosen; showLibrary(); });
  $('forget').hidden = tab !== 'texts' || !state.status.recent.length;
  $('folder').hidden = tab !== 'files';
  unsure();
  $('library-title').textContent = tab === 'texts' ? 'Read lately' : 'Saved as MP3';
  if ($('library').hidden) return;
  const html = tab === 'texts' ? texts() : await files();
  $('library-list').innerHTML = html;
}

function unsure() {
  clearTimeout(sure);
  sure = 0;
  $('forget').innerHTML = 'Clear the list';
}

export function wireLibrary() {
  $('folder').onclick = () => attempt(call('open_folder'));
  $('forget').onclick = () => {
    if (sure) { unsure(); return attempt(ask('forget')); }
    $('forget').innerHTML = 'Really clear it?';
    sure = setTimeout(unsure, 4000);
  };
  $('library-list').addEventListener('click', (event) => {
    const { forget, file } = event.target.closest('button')?.dataset ?? {};
    if (forget) attempt(ask('forget', { index: +forget }));
    if (file) attempt(call('play_saved', { name: file }));
  });
}
