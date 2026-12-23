// What every page of the main window uses.
import { call } from './bridge.js';
import { icon } from './icons.js';
import { leave } from './ui.js';

export const $ = (id) => document.getElementById(id);

// status: the last thing the background process said
export const state = { config: null, voices: [], status: { state: 'idle', recent: [], recentLengths: [], levels: [] }, text: '', preview: '', windows: false };

export const escape = (text) => text.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
export const plural = (n, one) => `${n.toLocaleString()} ${one}${n === 1 ? '' : 's'}`;
const keyName = (key) => (state.windows && key === 'Super' ? 'Win' : key);
export const keycaps = (keys) => keys.split('+').map((key) => `<kbd>${escape(keyName(key.trim()))}</kbd>`).join('');

/* ── Toasts ── */
export function toast(message, bad = false) {
  const text = message.charAt(0).toUpperCase() + message.slice(1);
  for (const old of $('toasts').children) if (old.dataset.text === text) leave(old);
  const item = document.createElement('li');
  item.className = 'item';
  item.dataset.text = text;
  item.setAttribute('role', bad ? 'alert' : 'status');
  item.innerHTML = `<div><div class="toast" ${bad ? 'data-bad' : ''}>${icon(bad ? 'alert' : 'check')}<p>${escape(text)}</p>
    <button class="bare" aria-label="Dismiss">${icon('close', 14)}</button></div></div>`;
  $('toasts').append(item);
  let timer;
  const wait = () => { timer = setTimeout(() => leave(item), bad ? 8000 : 5000); };
  item.addEventListener('pointerenter', () => clearTimeout(timer));
  item.addEventListener('pointerleave', wait);
  item.querySelector('button').onclick = () => leave(item);
  wait();
}

/* ── Saving an MP3: one card, from the press to the finished file ── */
const LINGER = 12000;
let card, putAway = false, bye;

function saveCard() {
  if (card?.isConnected) { card.classList.remove('leaving'); return card; }
  card = document.createElement('li');
  card.className = 'item';
  card.innerHTML = `<div><div class="toast" role="status"><i class="lamp"></i>
    <div class="grow"><b></b><p class="meta cut-line" dir="auto"></p></div><span class="percent meta"></span>
    <button class="bare" data-hide aria-label="Hide">${icon('close', 14)}</button>
    <div class="save-done"><button class="key main" data-play>${icon('play', 13)}Play</button><button class="key" data-folder>Open the folder</button></div>
    <div class="progress"><span></span></div></div></div>`;
  card.querySelector('[data-hide]').onclick = () => { putAway = true; leave(card); };
  card.querySelector('[data-play]').onclick = () => attempt(call('play_saved', { name: card.dataset.file }));
  card.querySelector('[data-folder]').onclick = () => attempt(call('open_folder'));
  $('toasts').append(card);
  return card;
}

function fillCard(step, title, about) {
  const box = saveCard();
  box.dataset.step = step;
  box.querySelector('b').textContent = title;
  box.querySelector('p').textContent = about;
}

const plainName = (file) => file.replace(/\.mp3$/i, '');

// From the press on, before anything has come back.
export async function saveMp3(index) {
  if (state.status.export) { putAway = false; return showSaving(state.status, state.status); }
  putAway = false;
  clearTimeout(bye);
  fillCard('wait', 'Saving MP3', 'Getting the speech');
  showShare(null);
  try { await call('ask', { action: 'export_recent', index }); } catch (error) { leave(card); showShare(); toast(error.message, true); }
}

// share: how much is done, null for no telling, nothing if nothing is being saved
function showShare(share) {
  const button = $('save');
  button.toggleAttribute('data-busy', share !== undefined);
  button.toggleAttribute('data-down', share !== undefined);
  button.style.setProperty('--done', share ?? 0);
  button.querySelector('.save-text').textContent = share === undefined ? 'Save MP3' : share ? `Saving ${Math.round(share * 100)}%` : 'Saving…';
  if (!card) return;
  card.querySelector('.progress').style.setProperty('--done', share ?? 0);
  card.querySelector('.percent').textContent = share ? `${Math.round(share * 100)}%` : '';
}

export function showSaving(status, before) {
  if (status.export) {
    const [done, total] = status.export;
    if (!before.export) { putAway = false; clearTimeout(bye); }
    if (!putAway) fillCard(done ? 'some' : 'wait', 'Saving MP3', status.exportName ? plainName(status.exportName) : 'Getting the selected text');
    showShare(done ? done / total : null);
  } else if (before.exported !== undefined && status.exported !== before.exported) {
    showShare();
    const { exportName: name, exportProblem: problem } = status;
    const failed = problem && !problem.includes('missing');
    fillCard(failed ? 'failed' : 'done', failed ? 'The MP3 could not be saved' : problem ? 'Saved, with parts missing' : 'Saved', problem || plainName(name));
    card.dataset.file = name;
    clearTimeout(bye);
    bye = setTimeout(() => leave(card), LINGER);
  } else if (before.export) {
    showShare();
    if (card) leave(card); // there was nothing to save
  }
}

// Do something, and say so if it fails.
export async function attempt(promise) {
  try { return await promise; } catch (error) { toast(error.message, true); }
}

/* ── Settings ── */
const hearers = new Set();
export const onConfig = (hear) => hearers.add(hear);
export const showConfig = () => { for (const hear of hearers) hear(state.config); };

export async function change(key, value) {
  state.config = await call('set', { key, value: String(value) });
  showConfig();
}

/* ── Parts ── */
export const voiceNow = () => state.voices.find((v) => v.id === state.config.voice)
  ?? { id: state.config.voice, name: state.config.voice, language: '', country: '', gender: '' };

// A row of keys, one of which is down
export function choice(box, options, chosen, choose) {
  if (box.childElementCount !== options.length) {
    box.innerHTML = options.map(([value, label]) => `<button type="button" class="key" data-value="${value}">${label}</button>`).join('');
    box.onclick = (event) => {
      const button = event.target.closest('button');
      if (button) choose(button.dataset.value);
    };
  }
  for (const button of box.children) button.setAttribute('aria-pressed', button.dataset.value === chosen);
}

// One cassette on the shelf. The colour of its band goes with what it is.
export const BANDS = ['--accent', '--third', '--second'];
export const band = (name) => { let hash = 0; for (const c of name) hash = (hash * 31 + c.charCodeAt(0)) >>> 0; return `var(${BANDS[hash % 3]})`; };

export function fill(input) {
  input.parentElement.style.setProperty('--pct', `${((input.value - input.min) / (input.max - input.min)) * 100}%`);
}

// Letters a voice says in a second, near enough to tell minutes.
export function minutes(text, length = text.length) {
  const dense = /[\u3040-\u30ff\u3400-\u9fff\uac00-\ud7af]/.test(text);
  return length / (dense ? 5 : 15) / (state.config?.speed ?? 1) / 60;
}

export const time = (min) => (min < 1 ? 'under a minute' : `about ${Math.round(min)} min`);
