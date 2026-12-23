// The settings page: made from this list, each one saved as it is changed.
import { call } from './bridge.js';
import { icon } from './icons.js';
import { change, escape, choice, keycaps } from './shared.js';

const GROUPS = [
  ['Reading', [
    { key: 'mode', name: 'Automatic mode', help: 'Read a selection by itself, without a hotkey', kind: 'switch', on: 'auto', off: 'hotkey' },
    { key: 'auto_delay_ms', name: 'Wait before reading', help: 'Automatic mode, once the selection stops changing', kind: 'number', unit: 'ms' },
    { key: 'auto_min_chars', name: 'Shortest text', help: 'Automatic mode leaves shorter ones alone', kind: 'number', unit: 'letters' },
    { key: 'markdown', name: 'Read Markdown as prose', help: 'Skip the #, * and ` signs', kind: 'switch' },
    { key: 'speak_code', name: 'Say code signs in words', help: '=== becomes “strictly equals”', kind: 'switch' },
  ]],
  ['Hotkeys', [
    { key: 'hotkeys.read', name: 'Read, or stop', kind: 'hotkey' },
    { key: 'hotkeys.pause', name: 'Pause, or read a new selection', kind: 'hotkey' },
    { key: 'hotkeys.export', name: 'Save as MP3', kind: 'hotkey' },
    { key: 'start_at_login', name: 'Start at login', help: 'So the hotkeys always work', kind: 'switch' },
  ]],
  ['This app', [
    { key: 'theme', name: 'Theme', kind: 'choice', options: [['system', 'System'], ['light', 'Light'], ['dark', 'Dark']] },
    { key: 'screen', name: 'Display', help: 'The colours of the terminal too', kind: 'choice', options: [['deck', 'Deck'], ['green', 'Green'], ['amber', 'Amber']] },
    { key: 'remember_texts', name: 'Keep the last texts', help: 'In a file on this computer, so they are still in the Library after a restart', kind: 'switch' },
    { key: 'export_dir', name: 'MP3 folder', kind: 'folder' },
  ]],
  ['Other programs', [
    { key: 'ignored_apps', name: 'Leave these alone', help: 'Password managers and other private apps', kind: 'tags' },
    { key: 'games', name: 'Games', help: 'No key is sent to them. Fullscreen windows are always left alone', kind: 'tags' },
  ]],
];
const settings = new Map();

const valueOf = (config, key) => key.split('.').reduce((at, name) => at[name], config);

function controls({ key, name, kind, unit }) {
  const id = `set-${key.replace('.', '-')}`;
  switch (kind) {
    case 'switch': return `<div class="switch"><input id="${id}" type="checkbox" role="switch"><span></span></div>`;
    case 'number': return `<label class="field short"><input id="${id}" inputmode="numeric" autocomplete="off"><span class="unit">${unit}</span></label>`;
    case 'hotkey': return `<label class="field hotkey"><input id="${id}" autocomplete="off" spellcheck="false" placeholder="Press the keys"><span class="caps" aria-hidden="true"></span></label>`;
    case 'tags': return `<label class="field tags"><input id="${id}" autocomplete="off" spellcheck="false" placeholder="Add an app"></label>`;
    case 'choice': return `<div id="${id}" class="keys-row" role="group" aria-label="${name}"></div>`;
    case 'folder': return `<label class="field"><input id="${id}" autocomplete="off" spellcheck="false"></label><button type="button" class="key square" aria-label="Open this folder" data-tip="Open">${icon('folder', 16)}</button>`;
  }
}

export function buildSettings(box) {
  const section = ([group, list]) => `<section class="frame"><h2 class="title">${group}</h2><div class="settings">${list.map((s) => `
    <div class="setting" data-key="${s.key}" data-kind="${s.kind}"><div><label for="set-${s.key.replace('.', '-')}">${s.name}</label>${s.help ? `<p class="help">${s.help}</p>` : ''}</div>
      <div class="value">${controls(s)}</div><div class="fold" role="alert"><div><p></p></div></div></div>`).join('')}</div></section>`;
  box.innerHTML = [GROUPS.slice(0, 2), GROUPS.slice(2)].map((groups) => `<div>${groups.map(section).join('')}</div>`).join('');
  for (const setting of GROUPS.flatMap(([, list]) => list)) {
    const row = box.querySelector(`[data-key="${setting.key}"]`);
    if (row) settings.set(setting.key, { ...setting, row, input: row.querySelector('input') });
  }
  for (const setting of settings.values()) wire(setting);
}

function complain({ row }, message = '') {
  if (message) row.querySelector('.fold p').textContent = message.charAt(0).toUpperCase() + message.slice(1);
  row.querySelector('.fold').classList.toggle('open', !!message);
  row.querySelector('.field')?.classList.toggle('bad', !!message);
}

async function save(setting, value) {
  try {
    await change(setting.key, value);
    complain(setting);
  } catch (error) {
    complain(setting, error.message);
  }
}

function wire(setting) {
  const { kind, input, row } = setting;
  if (kind === 'switch') input.onchange = () => save(setting, input.checked ? setting.on ?? true : setting.off ?? false);
  if (kind === 'number' || kind === 'folder') {
    input.onchange = () => save(setting, input.value.trim());
    input.onkeydown = (event) => { if (event.key === 'Enter') input.blur(); };
  }
  if (kind === 'folder') row.querySelector('button').onclick = () => call('open_folder').catch((error) => complain(setting, error.message));
  if (kind === 'hotkey') hotkey(setting);
  if (kind === 'tags') tags(setting);
}

// Press the keys, or type their names. The keys held are counted here: not every system says that Super is.
function hotkey(setting) {
  const { input } = setting;
  const names = { Control: 'Ctrl', Shift: 'Shift', Alt: 'Alt', Meta: 'Super', Super: 'Super', OS: 'Super' };
  const held = new Set();
  const done = () => { if (input.value.trim() !== setting.now) save(setting, input.value.trim()); };
  input.onkeydown = (event) => {
    if (names[event.key]) { held.add(names[event.key]); return; }
    if (event.metaKey) held.add('Super');
    if (event.ctrlKey) held.add('Ctrl');
    if (event.altKey) held.add('Alt');
    if (event.key === 'Enter') { done(); return; }
    if (![...held].some((key) => key !== 'Shift')) return; // typing
    event.preventDefault();
    const key = /^(Key|Digit)/.test(event.code) ? event.code.replace(/^(Key|Digit)/, '') : event.key.length > 1 ? event.key : event.code;
    input.value = [...['Super', 'Ctrl', 'Alt', 'Shift'].filter((name) => held.has(name)), key].join('+');
    held.clear();
    done();
    input.select();
  };
  input.onkeyup = (event) => held.delete(names[event.key]);
  input.onfocus = () => { held.clear(); input.select(); };
  input.onblur = done;
}

function tags(setting) {
  const { input, row } = setting;
  const add = () => {
    const more = input.value.split(',').map((app) => app.trim()).filter((app) => app && !setting.now.includes(app));
    input.value = '';
    if (more.length) save(setting, [...setting.now, ...more].join(','));
  };
  input.onkeydown = (event) => {
    if (event.key === 'Enter' || event.key === ',') { event.preventDefault(); add(); }
    if (event.key === 'Backspace' && !input.value && setting.now.length) save(setting, setting.now.slice(0, -1).join(','));
  };
  input.onblur = add;
  row.querySelector('.tags').addEventListener('click', (event) => {
    const button = event.target.closest('button');
    if (!button) return;
    event.preventDefault();
    save(setting, setting.now.filter((app) => app !== button.dataset.app).join(','));
  });
}

export function showSettings(config) {
  for (const setting of settings.values()) {
    const { key, kind, input, row } = setting;
    const value = valueOf(config, key);
    setting.now = value;
    if (kind === 'switch') input.checked = setting.on ? value === setting.on : value;
    if (['number', 'hotkey', 'folder'].includes(kind) && document.activeElement !== input) input.value = value;
    if (kind === 'hotkey') row.querySelector('.caps').innerHTML = value ? keycaps(value) : '';
    if (kind === 'choice') choice(row.querySelector('.keys-row'), setting.options, value, (value) => save(setting, value));
    if (kind === 'tags') {
      row.querySelectorAll('.tag').forEach((tag) => tag.remove());
      input.insertAdjacentHTML('beforebegin', value.map((app) => `<span class="tag">${escape(app)}<button type="button" data-app="${escape(app)}" aria-label="Remove ${escape(app)}">${icon('close', 12)}</button></span>`).join(''));
    }
  }
}
