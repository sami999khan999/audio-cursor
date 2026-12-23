// The main window. It only shows and asks; the background process does the work.
import { call, ask, onStatus } from './bridge.js';
import { icon, drawIcons } from './icons.js';
import { place } from './ui.js';
import { $, state, escape, toast, saveMp3, showSaving, attempt, change, onConfig, showConfig, voiceNow, fill, minutes } from './shared.js';
import { cassette, showTime, showLevels } from './deck.js';
import { wireNow, showNow, showText, showAgain, follow } from './now.js';
import { wireVoices, voiceList, mark, toChosen } from './voices.js';
import { wireLibrary, showLibrary } from './library.js';
import { buildSettings, showSettings } from './settings.js';

const PAGES = ['now', 'voices', 'library', 'settings'];
let lost = false;
let seeking = false;
let loud = 1; // the volume to go back to

function showPage() {
  const page = PAGES.includes(location.hash.slice(1)) ? location.hash.slice(1) : 'now';
  for (const name of PAGES) $(name).hidden = lost || name !== page;
  $('lost').hidden = !lost;
  $('player').hidden = lost;
  document.querySelector('.machine').dataset.page = page;
  for (const link of document.querySelectorAll('.tabs a')) {
    const here = link.hash === `#${page}`;
    here ? link.setAttribute('aria-current', 'page') : link.removeAttribute('aria-current');
  }
  if (page === 'now') { showNow(); showLevels(state.status.levels, state.status.state === 'playing'); }
  if (page === 'library') showLibrary();
}

function showPlayer(config) {
  window.setTheme(config.theme);
  document.documentElement.dataset.screen = config.screen;
  const voice = voiceNow();
  $('voice-now').innerHTML = cassette(voice.name);
  $('voice-now').setAttribute('aria-label', `Voice: ${voice.name}. Change it`);
  $('volume').value = config.volume;
  $('speed').value = config.speed;
  showSound();
  $('mute').textContent = config.volume ? 'Vol' : 'Muted';
  $('mute').toggleAttribute('data-off', !config.volume);
  $('mute').setAttribute('aria-label', config.volume ? 'Mute' : 'Unmute');
  if (config.volume) loud = config.volume;
}

function showSound() {
  fill($('volume'));
  fill($('speed'));
  $('volume-now').value = `${Math.round($('volume').value * 100)}%`;
  $('speed-now').value = `${(+$('speed').value).toFixed(2)}×`;
}

/* ── What the background process says ── */
function hear(status) {
  if (!status.connected) {
    if (!lost) { lost = true; showPage(); }
    $('state').textContent = 'Not running';
    document.querySelector('.machine').dataset.state = 'lost';
    return;
  }
  const before = state.status;
  state.status = status;
  if (lost) { lost = false; showPage(); }
  if (typeof status.text === 'string') showText(status.text);
  if (JSON.stringify(status.recent) !== JSON.stringify(before.recent)) { showAgain(); showLibrary(); }
  if (status.noticeId !== before.noticeId && before.noticeId !== undefined && status.notice) {
    if (status.exported === before.exported) toast(status.notice, true);
    else showLibrary();
  }
  showSaving(status, before);
  const active = status.state !== 'idle';
  if (status.state !== before.state || !$('toggle').innerHTML) {
    const playing = status.state === 'playing' || status.state === 'loading';
    if (!active) state.preview = '';
    $('toggle').innerHTML = `${icon(playing ? 'pause' : 'play', 14)}${playing ? 'Pause' : 'Play'}`;
    $('toggle').toggleAttribute('data-down', playing);
    $('toggle').setAttribute('aria-label', playing ? 'Pause' : status.state === 'paused' ? 'Resume' : 'Read again');
    mark();
  }
  const names = { idle: 'Ready', loading: 'Getting speech', playing: 'Reading', paused: 'Paused' };
  $('state').textContent = $('glass-state').textContent = names[status.state] ?? status.state;
  document.querySelector('.machine').dataset.state = status.state;
  showLevels(status.levels, status.state === 'playing');
  for (const name of ['previous', 'next', 'stop']) document.querySelector(`[data-do="${name}"]`).disabled = !active;
  $('toggle').disabled = !active && !state.text;
  $('save').disabled = !status.recent.length;
  $('seek').disabled = !state.text;
  if (!seeking) showProgress(active ? status.progress : 0, active);
  const problem = [status.hotkeys, status.automatic].filter(Boolean).join('. ');
  $('keys-problem').hidden = !problem;
  $('keys-problem').textContent = problem;
  follow();
}

function showProgress(share, active) {
  $('seek').value = share * 1000;
  $('seek').setAttribute('aria-valuetext', `${Math.round(share * 100)}%`);
  fill($('seek'));
  $('done').textContent = active ? `${Math.round(share * 100)}%` : '';
  document.querySelector('#voice-now .cassette')?.style.setProperty('--left', 1 - share);
  showTime(state.text ? minutes(state.text, state.text.length * (1 - share)) * 60 : null);
}

/* ── What the user does ── */
function wirePlayer() {
  $('seek').oninput = () => { seeking = true; showProgress($('seek').value / 1000, true); };
  $('seek').onchange = async () => {
    await attempt(call('seek', { at: Math.floor(($('seek').value / 1000) * state.text.length) }));
    seeking = false;
  };
  $('volume').oninput = $('speed').oninput = showSound;
  $('speed').onchange = () => attempt(change('speed', $('speed').value));
  $('volume').onchange = () => attempt(change('volume', $('volume').value));
  $('mute').onclick = () => attempt(change('volume', state.config.volume ? 0 : loud));
  $('save').onclick = () => saveMp3(0);
  // The keys go back to the page once a slider has been let go of.
  addEventListener('pointerup', ({ target }) => { if (target.type === 'range') target.blur(); });
  $('voice-now').onclick = () => { location.hash = 'voices'; };
  $('start').onclick = async () => {
    $('start').disabled = true;
    try { await call('start'); } catch (error) { $('lost-why').textContent = error.message; }
    $('start').disabled = false;
  };
  document.addEventListener('click', (event) => {
    const { do: action, again, save } = event.target.closest('button')?.dataset ?? {};
    if (action) attempt(ask(action));
    if (again) attempt(ask('read_recent', { index: +again }).then(() => { location.hash = 'now'; }));
    if (save) saveMp3(+save);
  });
  document.addEventListener('keydown', (event) => {
    if (event.target.closest('button, input, textarea, a') || event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.key === '/' ) { event.preventDefault(); location.hash = 'voices'; setTimeout(() => $('voice-search').focus()); }
    const action = { ' ': 'toggle', ArrowRight: 'next', ArrowLeft: 'previous', Escape: 'stop' }[event.key];
    if (!action || $(`${action === 'toggle' ? 'toggle' : 'seek'}`).disabled) return;
    event.preventDefault();
    attempt(ask(action));
  });
}

function wireTips() {
  // WebKit doesn't do this for a field that is under the edge of its list.
  document.addEventListener('focusin', ({ target }) => {
    if (target.matches(':focus-visible')) (target.closest('.setting, .tape') ?? target).scrollIntoView({ block: 'nearest' });
  });
  const tip = $('tip');
  const show = (event) => {
    const on = event.target.closest?.('[data-tip]');
    if (!on || (event.type === 'focusin' && !on.matches(':focus-visible'))) return;
    tip.textContent = on.dataset.tip;
    tip.showPopover();
    place(on, tip, { minWidth: 0 });
  };
  const hide = (event) => { if (event.target.closest?.('[data-tip]') || event.key === 'Escape') tip.hidePopover(); };
  for (const kind of ['pointerover', 'focusin']) document.addEventListener(kind, show);
  for (const kind of ['pointerout', 'focusout', 'click', 'keydown']) document.addEventListener(kind, hide);
}

drawIcons();
const start = await call('init');
Object.assign(state, start);
$('version').textContent = `Version ${start.version}`;
buildSettings($('settings-list'));
onConfig(showPlayer);
wireNow();
wireVoices();
onConfig(showSettings);
wireLibrary();
wirePlayer();
wireTips();
showConfig();
voiceList();
addEventListener('hashchange', () => { showPage(); if (location.hash === '#voices') toChosen(); });
addEventListener('resize', showPage);
showPage();
onStatus(hear);
document.fonts.ready.then(() => { showPage(); toChosen(); });
if (!location.hash) $('draft').focus();
call('ready');
