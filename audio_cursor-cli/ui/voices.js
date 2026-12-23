// Choosing a voice: the languages on the left, their voices on a shelf, and yours on the right.
import { ask } from './bridge.js';
import { icon } from './icons.js';
import { cassette } from './deck.js';
import { $, state, escape, voiceNow, choice, band, attempt, change, onConfig, fill } from './shared.js';

const PREVIEW = 'Hello! This is how I sound when I read to you.';
const ALSO = { Bangla: 'bengali', Persian: 'farsi', Filipino: 'tagalog', Burmese: 'myanmar' };
const NICKNAMES = { british: 'united kingdom', uk: 'united kingdom', american: 'united states', us: 'united states', usa: 'united states', irish: 'ireland', canadian: 'canada', australian: 'australia', indian: 'india' };
const FAVOURITES = '*', EVERY = '';
const filter = { gender: '', language: null };

const plain = (text) => text.toLowerCase().normalize('NFD').replace(/\p{M}/gu, '');

function tape(v, several) {
  return `<div class="tape" data-voice="${escape(v.id)}" style="--band: ${band(v.country)}">
    <button class="bare play" data-preview aria-label="Hear ${escape(v.name)}" data-tip="Hear it"></button>
    <button class="pick"><b class="cut-line">${escape(v.name)}</b><span class="meta">${escape(several && !v.country.includes(v.language) ? `${v.language}, ${v.country}` : v.country)} · ${v.gender}</span></button>
    <button class="bare star" data-star aria-label="Favourite">${icon('star', 16)}</button></div>`;
}

// The voices that fit what was typed, whatever their language
function fitting() {
  const words = plain($('voice-search').value).split(/\s+/).filter(Boolean);
  return state.voices.filter((v) => {
    if (filter.gender && v.gender !== filter.gender) return false;
    const about = plain(`${v.name} ${v.language} ${ALSO[v.language] ?? ''} ${v.country} ${v.gender} ${v.id}`);
    return words.every((w) => (w === 'male' ? v.gender === 'Male' : about.includes(NICKNAMES[w] ?? w)));
  });
}

export function voiceList() {
  const query = $('voice-search').value.trim();
  filter.language ??= voiceNow().language;
  const fits = fitting();
  const favourites = state.config.favorites.map((id) => fits.find((v) => v.id === id)).filter(Boolean);
  const counts = new Map();
  for (const v of fits) counts.set(v.language, (counts.get(v.language) ?? 0) + 1);
  if (![FAVOURITES, EVERY].includes(filter.language) && !counts.has(filter.language)) filter.language = EVERY;
  const { language } = filter;

  // Yours first: the voice's language, and the system's
  const names = new Intl.DisplayNames(['en'], { type: 'language' });
  const yours = [voiceNow().language, ...navigator.languages.map((l) => names.of(l.split('-')[0]))];
  const rank = (name) => (yours.includes(name) ? yours.indexOf(name) : 99);
  const rows = [[FAVOURITES, 'Favourites', favourites.length], [EVERY, 'All voices', fits.length],
    ...[...counts].sort(([a], [b]) => rank(a) - rank(b) || a.localeCompare(b)).map(([name, n]) => [name, name, n])];
  $('languages').innerHTML = rows.map(([value, name, n]) => `<button type="button" data-language="${escape(value)}" aria-pressed="${value === language}"><span class="cut-line">${escape(name)}</span><span class="unit">${n}</span></button>`).join('');

  const near = (v) => (v.country === voiceNow().country ? 0 : 1);
  const shown = language === FAVOURITES ? favourites : language === EVERY
    ? [...fits].sort((a, b) => a.language.localeCompare(b.language) || a.country.localeCompare(b.country))
    : fits.filter((v) => v.language === language).sort((a, b) => near(a) - near(b) || a.country.localeCompare(b.country));
  $('voice-title').textContent = language === FAVOURITES ? 'Favourites' : language || (query ? 'Found' : 'All voices');
  document.querySelector('.search .clear').hidden = !query;
  $('voice-list').innerHTML = shown.map((v) => tape(v, language === FAVOURITES || language === EVERY)).join('')
    || (language === FAVOURITES && !query ? '<div class="empty"><h1>No favourites yet</h1><p>The star on a voice keeps it here.</p></div>'
      : '<div class="empty"><h1>No voice found</h1><p>Nothing matches the search.</p><button class="key" data-clear>Show all of them</button></div>');
  mark();
}

// The top of a new list, or the voice in use if it is in there
export function toChosen() {
  const view = $('voice-list').parentElement, chosen = view.querySelector('[data-chosen]');
  view.scrollTop = 0;
  if (chosen) view.scrollTop = chosen.getBoundingClientRect().top - view.getBoundingClientRect().top - view.clientHeight * 0.4;
}

// Which one is chosen, starred and speaking: without drawing the list again.
export function mark() {
  const speaking = state.status.state === 'idle' ? '' : state.preview;
  for (const el of document.querySelectorAll('[data-voice]')) {
    const { voice } = el.dataset;
    const chosen = voice === state.config.voice, starred = state.config.favorites.includes(voice), speaks = voice === speaking;
    el.toggleAttribute('data-chosen', chosen);
    el.querySelector('.pick').setAttribute('aria-pressed', chosen);
    const star = el.querySelector('.star');
    star.setAttribute('aria-pressed', starred);
    star.dataset.tip = starred ? 'Remove from favourites' : 'Add to favourites';
    const play = el.querySelector('.play');
    if (play.innerHTML && el.hasAttribute('data-speaking') === speaks) continue;
    el.toggleAttribute('data-speaking', speaks);
    play.innerHTML = icon(speaks ? 'stop' : 'play', 13);
  }
}

function card() {
  const voice = voiceNow();
  $('card-tape').innerHTML = cassette(voice.name);
  $('card-about').innerHTML = [['Language', voice.language], ['Country', voice.country], ['Gender', voice.gender]].filter(([, value]) => value).map(([name, value]) => `<div><dt>${name}</dt><dd>${escape(value)}</dd></div>`).join('');
  $('card-star').setAttribute('aria-pressed', state.config.favorites.includes(voice.id));
}

function preview(voice) {
  const stop = state.preview === voice && state.status.state !== 'idle';
  state.preview = voice;
  attempt(stop ? ask('stop') : ask('read', { text: PREVIEW, voice }));
}

function star(voice) {
  const { favorites } = state.config;
  const now = favorites.includes(voice) ? favorites.filter((id) => id !== voice) : [...favorites, voice];
  const view = $('voice-list').parentElement, languages = $('languages');
  attempt(change('favorites', now.join(',')).then(() => {
    const [at, there] = [view.scrollTop, languages.scrollTop];
    voiceList();
    [view.scrollTop, languages.scrollTop] = [at, there];
  }));
}

function showGender() {
  choice($('voice-gender'), [['', 'All'], ['Female', 'Women'], ['Male', 'Men']], filter.gender, (gender) => { filter.gender = gender; showGender(); voiceList(); toChosen(); });
}

function choose(language) {
  const { scrollTop, scrollLeft } = $('languages');
  filter.language = language;
  voiceList();
  $('languages').scrollTo({ top: scrollTop, left: scrollLeft, behavior: 'instant' });
  toChosen();
}

function clear() {
  $('voice-search').value = '';
  filter.gender = '';
  filter.language = null;
  showGender();
  voiceList();
  toChosen();
}

export function wireVoices() {
  $('tune').innerHTML = [['speed', 'Speed', 0.5], ['pitch', 'Pitch', 0]].map(([key, name, min]) => `<label for="tune-${key}">${name}</label><span class="slider"><input id="tune-${key}" type="range" min="${min}" max="2" step="0.05"></span><output for="tune-${key}" class="number"></output>`).join('');
  for (const input of $('tune').querySelectorAll('input')) {
    const key = input.id.slice(5);
    const show = () => { fill(input); input.parentElement.nextElementSibling.value = `${(+input.value).toFixed(2)}×`; };
    input.oninput = show;
    input.onchange = () => attempt(change(key, input.value));
    onConfig((config) => { input.value = config[key]; show(); });
  }
  onConfig(() => { card(); mark(); });
  $('card-hear').onclick = () => preview(state.config.voice);
  $('card-star').onclick = () => star(state.config.voice);
  $('languages').onclick = (event) => {
    const button = event.target.closest('button');
    if (!button) return;
    const { language } = button.dataset;
    choose(language);
    document.querySelector(`#languages [data-language="${CSS.escape(language)}"]`)?.focus({ preventScroll: true });
  };
  $('voice-list').onclick = (event) => {
    const button = event.target.closest('button');
    if (!button) return;
    if ('clear' in button.dataset) return clear();
    const { voice } = button.closest('[data-voice]').dataset;
    if ('preview' in button.dataset) preview(voice);
    else if ('star' in button.dataset) star(voice);
    else attempt(change('voice', voice));
  };
  // A search goes through every language.
  $('voice-search').oninput = () => { filter.language = $('voice-search').value.trim() ? EVERY : null; voiceList(); toChosen(); };
  $('voice-search').onkeydown = (event) => { if (event.key === 'Escape') clear(); };
  document.querySelector('.search .clear').onclick = () => { clear(); $('voice-search').focus(); };
  showGender();
}
