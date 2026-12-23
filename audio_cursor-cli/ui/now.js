// The text being read, with a marker on the word being said, and a place to put in a new one.
import { call, ask } from './bridge.js';
import { icon } from './icons.js';
import { $, state, escape, keycaps, plural, minutes, time, toast, attempt, change, onConfig, band } from './shared.js';
import { sentenceAt } from './text.js';

const HAND = 6000;    // after scrolling by hand the text stays put this long
const LONGEST = 2_000_000;
const word = { at: -1, sentence: -1, lines: [] };
let scrolled = 0;     // when the reader last scrolled by hand
let composing = true;

export function showNow() {
  $('compose').hidden = !composing;
  $('reader').hidden = composing;
  if (composing) return;
  word.at = -1;
  follow(true);
}

export function showText(text) {
  state.text = text;
  composing = !text;
  Object.assign(word, { lines: [], at: -1, sentence: -1 });
  scrolled = 0;
  const lines = document.createDocumentFragment();
  let start = 0;
  for (const line of text.split('\n')) {
    const p = document.createElement('p');
    p.append(line);
    p.dir = 'auto';
    lines.append(p);
    word.lines.push({ start, node: p.firstChild });
    start += line.length + 1;
  }
  $('lines').replaceChildren(lines);
  $('text').scrollTo({ top: 0, behavior: 'instant' });
  $('marker').removeAttribute('data-on');
  showAbout();
  if (!$('now').hidden) showNow();
}

function showAbout() {
  const words = state.text.split(/\s+/).filter(Boolean).length;
  $('about').textContent = `${plural(words, 'word')}, ${time(minutes(state.text))}`;
}

// the line that position `at` of the text is on
function lineAt(at) {
  let low = 0, high = word.lines.length - 1;
  while (low < high) {
    const middle = (low + high + 1) >> 1;
    word.lines[middle].start <= at ? low = middle : high = middle - 1;
  }
  return word.lines[low];
}

function range(start, end) {
  const line = lineAt(start);
  if (!line?.node) return null;
  const made = new Range();
  made.setStart(line.node, Math.min(start - line.start, line.node.length));
  made.setEnd(line.node, Math.min(end - line.start, line.node.length));
  return made;
}

// The colour of the letters. WebKit repaints for a highlight that changes, not for a new one in its place.
const lights = {};
function light(name, on) {
  if (!window.Highlight) return;
  if (!lights[name]) {
    lights[name] = new Highlight();
    lights[name].priority = name === 'word' ? 1 : 0;
    CSS.highlights.set(name, lights[name]);
  }
  lights[name].clear();
  if (on) lights[name].add(on);
}

// Put the marker on the word being said, and keep it in view.
export function follow(jump = false) {
  const { start, end } = state.status;
  if (!state.text || $('now').hidden || composing || end <= start) {
    $('back').hidden = true;
    light('word');
    return $('marker').removeAttribute('data-on');
  }
  offerBack();
  if (word.at === start && !jump) return;
  word.at = start;
  const box = range(start, end)?.getClientRects()[0];
  if (!box) return;
  const inner = document.querySelector('.reading-inner').getBoundingClientRect();
  const marker = $('marker');
  marker.style.width = `${box.width + 6}px`;
  marker.style.height = `${box.height + 2}px`;
  marker.style.translate = `${box.left - inner.left - 3}px ${box.top - inner.top - 1}px`;
  marker.setAttribute('data-on', '');
  light('word', range(start, end));

  const sentence = sentenceAt(state.text, start);
  if (sentence.start !== word.sentence && window.Highlight) {
    word.sentence = sentence.start;
    light('sentence', range(sentence.start, sentence.end));
  }
  const view = $('text').getBoundingClientRect();
  const middle = box.top - view.top - view.height * 0.38;
  if (jump || (Math.abs(middle) > view.height * 0.18 && Date.now() - scrolled > HAND)) {
    $('text').scrollBy({ top: middle, behavior: jump ? 'instant' : 'auto' });
  }
}

// After scrolling away: which way the voice is, and a key to get back to it
function offerBack() {
  const view = $('text').getBoundingClientRect(), now = $('marker').getBoundingClientRect();
  const away = !scrolled ? '' : now.bottom < view.top ? '↑' : now.top > view.bottom ? '↓' : '';
  $('back').hidden = !away;
  if (away) $('back').textContent = `${away} Back to the voice`;
}

// Go on from the word that was clicked, unless the click ended a selection.
function goTo(event) {
  if (!getSelection().isCollapsed) return;
  const spot = document.caretPositionFromPoint?.(event.clientX, event.clientY);
  const at = spot ? { node: spot.offsetNode, offset: spot.offset } : (() => {
    const caret = document.caretRangeFromPoint?.(event.clientX, event.clientY);
    return caret && { node: caret.startContainer, offset: caret.startOffset };
  })();
  const line = at && word.lines.find(({ node }) => node === at.node);
  if (!line) return;
  scrolled = 0;
  attempt(call('seek', { at: line.start + at.offset }));
}

/* ── A new text ── */
function counted() {
  const { value } = $('draft');
  const words = value.split(/\s+/).filter(Boolean).length;
  $('read').disabled = !words;
  $('draft-count').textContent = words ? `${plural(words, 'word')}, ${time(minutes(value))}` : '';
}

async function takeFile(file) {
  if (!file) return;
  if (file.size > LONGEST) return toast(`${file.name} is too large: 2 MB of text is the most`, true);
  const text = await file.text();
  if (text.includes('\0') || text.startsWith('%PDF')) return toast(`${file.name} is not a text file`, true);
  location.hash = 'now';
  composing = true;
  showNow();
  $('draft').value = text;
  counted();
  $('read').focus();
}

function wireDrop() {
  const holds = (event) => event.dataTransfer?.types.includes('Files');
  let inside = 0;
  const light = (by) => { inside = by ? inside + by : 0; $('drop').toggleAttribute('data-on', inside > 0); };
  addEventListener('dragenter', (event) => { if (holds(event)) light(1); });
  addEventListener('dragleave', (event) => { if (holds(event)) light(-1); });
  addEventListener('dragover', (event) => { if (holds(event)) event.preventDefault(); });
  addEventListener('drop', (event) => {
    if (!holds(event)) return;
    event.preventDefault();
    light(0);
    takeFile(event.dataTransfer.files[0]);
  });
}

export function showAgain() {
  const { recent } = state.status;
  $('again').hidden = !recent.length;
  $('again-list').innerHTML = recent.slice(0, 3).map((text, i) => `<div class="tape" style="--band: ${band(text)}"><button class="pick" data-again="${i}"><span class="wide cut-line" dir="auto">${escape(text)}</span></button></div>`).join('');
}

export function wireNow() {
  const byHand = () => { scrolled = Date.now(); };
  for (const kind of ['wheel', 'pointerdown', 'touchmove']) $('text').addEventListener(kind, byHand, { passive: true });
  $('text').addEventListener('keydown', ({ key }) => { if (/^(Arrow(Up|Down)|Page|Home|End)/.test(key)) byHand(); });
  $('text').addEventListener('scroll', offerBack, { passive: true });
  $('back').onclick = () => { scrolled = 0; follow(true); };
  $('lines').addEventListener('click', goTo);
  $('draft').oninput = counted;
  $('draft').onkeydown = (event) => {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) { event.preventDefault(); $('composer').requestSubmit(); }
  };
  $('composer').onsubmit = async (event) => {
    event.preventDefault();
    const text = $('draft').value;
    if (text.trim() && await attempt(ask('read', { text }))) { $('draft').value = ''; counted(); }
  };
  $('pick').onclick = () => $('file').click();
  $('file').onchange = () => { takeFile($('file').files[0]); $('file').value = ''; };
  $('new').onclick = () => { composing = true; showNow(); $('draft').focus(); };
  $('copy').onclick = () => attempt(navigator.clipboard.writeText(state.text).then(() => toast('Copied')));
  $('reader').addEventListener('click', (event) => {
    const by = event.target.closest('[data-size]')?.dataset.size;
    if (by) attempt(change('text_size', (state.config.text_size + 0.1 * by).toFixed(1)));
  });
  wireDrop();
  onConfig((config) => {
    $('lines').style.setProperty('--size', config.text_size);
    $('keys').innerHTML = [['read', 'Read it, or stop'], ['pause', 'Pause, or read a new selection'], ['export', 'Save it as an MP3']]
      .filter(([key]) => config.hotkeys[key])
      .map(([key, what]) => `<div><dt>${keycaps(config.hotkeys[key])}</dt><dd>${what}</dd></div>`).join('');
    showAbout();
    counted();
    follow(true);
  });
}
