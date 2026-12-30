import { h, num, clear } from "./ui";
import { changeLine, lastText } from "./watchrow";

const TAPE_KEY = "ws.tape";
const PX_PER_SEC = 60;
const MAX_SETS = 60;
const SLACK_PX = 2;

export interface TapeFeed {
  lists: { id: number; name: string; items: { symbol: string; kind: string }[] }[];
  /** Quotes the panel read for the list it shows now; nothing else is shown on the tape. */
  quotes: Record<string, any>;
  phase: string | null;
}

export interface WatchTape {
  el: HTMLElement;
  selection(): number | null;
  select(id: number | null): void;
  feed(from: object, f: TapeFeed): void;
  leave(from: object): void;
  stop(): void;
}

interface Cell {
  el: HTMLElement;
  price: HTMLElement;
  chg: HTMLElement | null;
  gap: Text;
  copy: boolean;
}

interface TapeSet {
  el: HTMLElement;
  cells: Cell[];
}

function kept(): number | null {
  const v = Number(localStorage.getItem(TAPE_KEY) ?? "");
  return Number.isInteger(v) && v > 0 ? v : null;
}

function still(): boolean {
  return typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** The node already there, given the new text, class and attributes, so a refresh keeps focus and the scroll's place. */
function morph(old: HTMLElement, fresh: HTMLElement): HTMLElement {
  if (old.tagName !== fresh.tagName) {
    old.replaceWith(fresh);
    return fresh;
  }
  for (const a of [...fresh.attributes]) if (old.getAttribute(a.name) !== a.value) old.setAttribute(a.name, a.value);
  for (const a of [...old.attributes]) if (!fresh.hasAttribute(a.name)) old.removeAttribute(a.name);
  if (old.textContent !== fresh.textContent) old.textContent = fresh.textContent;
  return old;
}

function itemNode(i: { symbol: string }, copy: boolean): Cell {
  const price = h("span", { class: "dim" }, "—");
  const el = h(
    "span",
    { class: "wt-item", role: "listitem" },
    h(
      "button",
      {
        type: "button",
        class: "wt-sym",
        tabindex: copy ? -1 : null,
        "aria-label": `Open ${i.symbol} in the chart`,
        onclick: () => window.dispatchEvent(new CustomEvent("station:symbol", { detail: i.symbol })),
      },
      i.symbol,
    ),
    " ",
    price,
  );
  return { el, price, chg: null, gap: document.createTextNode(" "), copy };
}

/** A copy is out of the tab order and of the screen reader's list, but still answers a click. */
function setNode(items: { symbol: string }[], copy: boolean): TapeSet {
  const cells = items.map((i) => itemNode(i, copy));
  const el = h(
    "div",
    { class: "wt-set", role: copy ? null : "list", "aria-label": copy ? null : "Ticker tape", "aria-hidden": copy ? "true" : null },
    ...cells.map((c) => c.el),
  );
  return { el, cells };
}

/** A copy's buttons answer a click but stay out of the tab order, as the copy is hidden from screen readers. */
function untabbed(fresh: HTMLElement, copy: boolean): HTMLElement {
  if (copy && fresh.tagName === "BUTTON") fresh.setAttribute("tabindex", "-1");
  return fresh;
}

function fill(c: Cell, i: { symbol: string }, quotes: Record<string, any>, phase: string | null) {
  const q = quotes[i.symbol];
  const shown = typeof q?.shown === "number" && Number.isFinite(q.shown);
  c.price = morph(c.price, untabbed(shown ? num(lastText(q.shown), q.src) : h("span", { class: "dim" }, "—"), c.copy));
  if (!shown) {
    c.chg?.remove();
    c.gap.remove();
    c.chg = null;
    return;
  }
  const line = untabbed(changeLine(q, phase), c.copy);
  if (c.chg) c.chg = morph(c.chg, line);
  else {
    c.chg = line;
    c.el.append(c.gap, line);
  }
}

/** Re-times the scroll so the strip stays at the place it has reached instead of jumping. */
function keepPlace(track: HTMLElement, retime: () => void) {
  const running = () => (typeof track.getAnimations === "function" ? track.getAnimations() : []);
  const reached = running().map((a) => a.effect?.getComputedTiming().progress ?? 0);
  retime();
  running().forEach((a, n) => {
    const ms = a.effect?.getComputedTiming().duration;
    if (typeof ms === "number") a.currentTime = (reached[n] ?? 0) * ms;
  });
}

/** A thin strip of one chosen watchlist: last price and change for each symbol, local time at the right. */
export function watchTape(): WatchTape {
  let chosen = kept();
  const feeds = new Map<object, TapeFeed>();
  const track = h("div", { class: "wt-track" });
  const view = h("div", { class: "wt-view" }, track);
  const time = h("time", { class: "wt-time dim" });
  const el = h("div", { class: "wtape", hidden: true }, view, time);
  let built: string | null = null;
  let sets: TapeSet[] = [];
  let travel = 0;
  const writeTime = () => {
    const now = new Date();
    time.setAttribute("datetime", now.toISOString());
    time.textContent = now.toLocaleTimeString([], { hour12: false });
  };
  const paint = () => {
    const all = [...feeds.values()];
    const list = all.flatMap((f) => f.lists).find((l) => l.id === chosen);
    el.hidden = !list?.items.length;
    if (!el.hidden) writeTime();
    if (!list?.items.length) {
      track.classList.remove("scrolling");
      built = null;
      sets = [];
      travel = 0;
      return clear(track);
    }
    const quotes: Record<string, any> = Object.assign({}, ...all.map((f) => f.quotes));
    const phase = all.find((f) => f.phase)?.phase ?? null;
    const key = `${list.id} ${list.items.map((i) => i.symbol).join(" ")}`;
    if (key !== built) {
      built = key;
      sets = [];
      travel = 0;
      clear(track);
    }
    const add = (copy: boolean) => {
      const s = setNode(list.items, copy);
      s.cells.forEach((c, n) => fill(c, list.items[n], quotes, phase));
      track.append(s.el);
      sets.push(s);
    };
    for (const s of sets) s.cells.forEach((c, n) => fill(c, list.items[n], quotes, phase));
    if (!sets.length) add(false);
    const moving = !still();
    const w = sets[0].el.getBoundingClientRect().width;
    const room = view.getBoundingClientRect().width;
    // Two halves of the same sets: the scroll moves one half, so a short list repeats until it covers the strip.
    const want = !moving ? 1 : w > 0 && room > 0 ? Math.min(MAX_SETS, Math.max(2, 2 * Math.ceil(room / w))) : 2;
    while (sets.length < want) add(true);
    while (sets.length > want) sets.pop()!.el.remove();
    const span = (sets.length / 2) * w;
    if (!moving || span <= 0) return track.classList.remove("scrolling");
    if (Math.abs(span - travel) > SLACK_PX) {
      travel = span;
      keepPlace(track, () => track.style.setProperty("--wt-secs", `${(span / PX_PER_SEC).toFixed(1)}s`));
    }
    track.classList.add("scrolling");
  };
  el.addEventListener("mouseenter", () => (el.dataset.paused = "true"));
  el.addEventListener("mouseleave", () => (el.dataset.paused = "false"));
  writeTime();
  let mounted = false;
  const timer = setInterval(() => {
    if (el.isConnected) mounted = true;
    if (mounted && !el.isConnected) return clearInterval(timer);
    if (document.hidden || el.hidden) return;
    writeTime();
  }, 1000);
  return {
    el,
    selection: () => chosen,
    select(id) {
      chosen = id && id > 0 ? id : null;
      if (chosen) localStorage.setItem(TAPE_KEY, String(chosen));
      else localStorage.removeItem(TAPE_KEY);
      paint();
    },
    feed(from, f) {
      feeds.set(from, f);
      paint();
    },
    leave(from) {
      feeds.delete(from);
      paint();
    },
    stop: () => clearInterval(timer),
  };
}

let shown: WatchTape | null = null;

/** The tape on the page now, which every watchlist panel feeds. */
export function pageTape(): WatchTape | null {
  return shown;
}

export function setPageTape(t: WatchTape | null) {
  if (shown && shown !== t) shown.stop();
  shown = t;
}
