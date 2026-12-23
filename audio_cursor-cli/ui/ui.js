// ui.js: tested helpers for the ui-design skill. Copy the file, or only the functions you need.
// In a plain <script>, remove the word "export".

// put an open panel by its trigger; call again on scroll and resize while it's open
export function place(trigger, panel, { gap = 6, edge = 8, minWidth = 180 } = {}) {
  const t = trigger.getBoundingClientRect();
  const { clientWidth: vw, clientHeight: vh } = document.documentElement;
  const scrolled = [panel, ...panel.querySelectorAll('*')].filter((e) => e.scrollTop).map((e) => [e, e.scrollTop]);
  panel.style.maxHeight = "";
  panel.style.minWidth = `${Math.max(t.width, minWidth)}px`;
  panel.style.maxWidth = `${vw - 2 * edge}px`;
  const w = panel.offsetWidth, h = panel.offsetHeight;       // offset sizes ignore the opening scale
  const below = vh - edge - t.bottom - gap, above = t.top - gap - edge;
  const up = h > below && above > below;
  const right = t.left + w > vw - edge;                      // no room: line up the right edges instead
  const left = Math.min(Math.max(right ? t.right - w : t.left, edge), vw - edge - w);
  const room = Math.max(0, up ? above : below);
  panel.style.maxHeight = `${room}px`;
  panel.style.left = `${left}px`;
  panel.style.top = up ? "auto" : `${t.bottom + gap}px`;     // pinned to the trigger's side, so it stays
  panel.style.bottom = up ? `${vh - t.top + gap}px` : "auto"; // 6px away when its list gets shorter
  panel.style.transformOrigin = `${up ? "bottom" : "top"} ${right ? "right" : "left"}`;
  scrolled.forEach(([e, y]) => { e.scrollTop = y; });        // measuring resets the list's scroll
}

// close, wait for the animation, then remove
export async function leave(el) {
  el.classList.add('leaving');
  await Promise.allSettled(el.getAnimations().map((a) => a.finished));
  if (el.classList.contains('leaving')) el.remove();
}

// .cut-lines: put the fade where the last visible line ends, even when that line is short.
// Call once per element, and again if its text changes; returns a function that stops it.
export function fitCut(el) {
  const fit = () => {
    const box = el.getBoundingClientRect(), range = document.createRange();
    range.selectNodeContents(el);
    let short = 0;
    if (el.scrollHeight > el.clientHeight + 1) {
      const seen = [...range.getClientRects()].filter((r) => r.width && (r.top + r.bottom) / 2 < box.bottom);
      const last = Math.max(...seen.map((r) => r.bottom));
      const line = seen.filter((r) => r.bottom > last - r.height / 2);
      short = getComputedStyle(el).direction === 'rtl'
        ? Math.min(...line.map((r) => r.left)) - box.left
        : box.right - Math.max(...line.map((r) => r.right));
    }
    el.style.setProperty('--short', `${Math.max(0, short)}px`);
  };
  const watch = new ResizeObserver(fit);
  watch.observe(el);
  document.fonts?.ready.then(fit);
  fit();
  return () => watch.disconnect();
}

// lets emails, domains and IDs break after @ . - _ (escape the text first)
export const breakable = (escaped) => escaped.replace(/[@._-]/g, '$&<wbr>');

// a spinner that never flashes: waits 500 ms, then stays at least 200 ms.
// const done = slowSpinner(show, hide); try { await load(); } finally { await done(); }
export function slowSpinner(show, hide, { delay = 500, min = 200 } = {}) {
  let shownAt = null;
  const timer = setTimeout(() => { shownAt = performance.now(); show(); }, delay);
  return async () => {
    clearTimeout(timer);
    if (shownAt === null) return;
    const left = min - (performance.now() - shownAt);
    if (left > 0) await new Promise((r) => setTimeout(r, left));
    hide();
  };
}

export const money = (n) => Math.abs(n) < 1000
  ? new Intl.NumberFormat("en", { style: "currency", currency: "USD" }).format(n)
  : new Intl.NumberFormat("en", { style: "currency", currency: "USD", notation: "compact",
                                   maximumFractionDigits: 1 }).format(n);
export const results = (n) => n === 0 ? "No results" : n === 1 ? "1 result" : `${n.toLocaleString()} results`;
