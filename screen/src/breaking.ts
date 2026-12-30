import "./breaking.css";
import { ensureNewsStream, onBreakingNews, type LiveNewsItem } from "./newsstream";
import { logStory, overButton, remarkTurn } from "./notices";
import { SIGNED_IN, SIGNED_OUT } from "./orderreq";
import { ringFive } from "./sounds";
import { setOdd } from "./topmore";
import { clear, h } from "./ui";

/*
 * Breaking news on a stock held, on AskJ's list or on the scanner, for a minute: in the empty part of the top bar, on the phone over the page's title.
 * It lies over that part and takes no room: nothing moves for it. Every one goes in the Notices log.
 * A stock that meets all five pillars stands there the same way, with a soft sound. Its switch is its chip on the scanner.
 */

export interface BreakingDo {
  chart(item: LiveNewsItem): void;
  story(item: LiveNewsItem): void;
  news(): void;
}

const STAYS_MS = 60_000;
const OLD_MS = 15 * 60_000;
/** How long the pointer or the focus keeps it after the last move or key on it. */
const HOLD_MS = 60_000;
/** Time for a waiting remark to come before the next story. */
const GAP_MS = 5_000;
/** Fewer letters of a headline do not say what happened: its kind stands there instead. */
const LETTERS_LEAST = 30;
const KINDS = new Map([["OFFERING", "offering"], ["MERGER", "merger"], ["FDA", "FDA"], ["EARNINGS", "earnings"], ["CONTRACT", "contract"]]);
const KEY = "news.breaking.on";
const isOn = () => localStorage.getItem(KEY) !== "0";
const isFive = (i: LiveNewsItem) => i.breaking!.why === "five";

/** `born`: when it was published, by this computer's clock. `batch`: which push brought it. */
interface Came {
  item: LiveNewsItem;
  born: number;
  batch: number;
  /** Held, on AskJ's list, or with all five pillars. */
  held: boolean;
  seen: boolean;
}
/** Those that came since the line was last empty. */
let run: Came[] = [];
let batch = 0;
let now: Came | null = null;
let until = 0;
/** No story before this: a remark has the place. */
let gap = 0;
/** When the pointer last moved, or a key was pressed, on the story shown. */
let touched = 0;
let beat: ReturnType<typeof setInterval> | undefined;
let off: (() => void) | null = null;
let act: BreakingDo;

const symbol = h("b", {});
const change = h("span", {});
const who = h("button", { type: "button", class: "brk-symbol", onclick: () => now && act.chart(now.item) }, symbol, change);
const headline = h("span", { class: "brk-words" });
const brief = h("span", { class: "brk-brief" });
const story = h("button", { type: "button", class: "brk-story", onclick: () => now && (isFive(now.item) ? act.chart : act.story)(now.item) }, headline, brief);
const at = h("span", { class: "brk-at" });
const from = h("span", { class: "brk-from" });
const age = h("span", {});
const more = h("button", { type: "button", class: "brk-more", onclick: () => act.news() });
const line = h(
  "div",
  // A press on it leaves the focus where it was, in an order's box perhaps.
  { class: "brk", hidden: true, onmousedown: (e: Event) => e.preventDefault() },
  who,
  story,
  h("div", { class: "brk-by" }, h("div", {}, at, from), h("div", {}, age, more)),
  h("button", { type: "button", class: "brk-shut", "aria-label": "Close the breaking news", onclick: () => shut() }, "×"),
);
line.addEventListener("pointermove", (e) => {
  // The line come under a pointer at rest is no move.
  if (e.movementX || e.movementY) touched = Date.now();
});
for (const used of ["focusin", "keydown"]) line.addEventListener(used, () => (touched = Date.now()));
const told = h("span", { class: "sr", role: "status" });
const room = h("div", { class: "brk-room" }, told, line);

const WIRES = { prnewswire: "PR Newswire", globenewswire: "GlobeNewswire", businesswire: "Business Wire", accesswire: "Accesswire", accessnewswire: "ACCESS Newswire", newsfilecorp: "Newsfile", benzinga: "Benzinga" };
/** They post a release up to hours after the wire, with a time of their own: the age is that of their post. */
const LATE: Record<string, string> = { ALPACA: "Alpaca posted", FINNHUB: "Finnhub posted" };
/** Who published it, by its link: the source is often the service that passed it on. */
function publisher(i: LiveNewsItem): string {
  if (LATE[i.source]) return LATE[i.source];
  const where = `${i.link ?? ""} ${i.source}`.toLowerCase();
  return Object.entries(WIRES).find(([k]) => where.includes(k))?.[1] ?? i.source;
}

/** `serverNow`: the program's clock when it sent them. */
function take(items: LiveNewsItem[], serverNow: number) {
  batch++;
  for (const item of items) {
    const age = serverNow - Date.parse(item.published_at);
    if (!(age <= OLD_MS)) continue;
    const b = item.breaking!;
    // The program masks a long number in a key.
    logStory(isFive(item) ? `five-${b.symbol.toLowerCase()}-${item.published_at.slice(5, 10)}` : item.id, `${[b.symbol, b.change].filter(Boolean).join(" ")}: ${item.headline} (${publisher(item)})`);
    if (isFive(item)) ringFive(`${b.symbol} ${item.published_at}`);
    if ((isOn() || isFive(item)) && room.isConnected) run.push({ item, born: Date.now() - age, batch, held: b.why !== "scanner", seen: false });
  }
  if (!run.length) return;
  beat ??= setInterval(tick, 1_000);
  tick();
}

const newer = (a: Came, b: Came) => (a.born - b.born || a.batch - b.batch) > 0;
/** Whether `a` takes the place of `b` at once: a stock held or on AskJ's list goes before one on the scanner, then the newer one. */
const before = (a: Came, b: Came) => (a.held === b.held ? newer(a, b) : a.held);
/** Those whose turn comes: each on a stock held or listed; on the scanner's, one older than what was shown is only counted. */
const waiting = () => run.filter((c) => !c.seen && (c.held || !run.some((x) => x.seen && !x.held && !newer(c, x))));

/** The pointer or the keyboard's focus is on it, and moved there within the minute. A finger that has left still counts as a pointer there. */
const held = () => Date.now() - touched < HOLD_MS && (line.contains(document.activeElement) || (line.matches(":hover") && !window.matchMedia?.("(hover: none)")?.matches));
/** A notice in the same place goes first: it has its own × there. */
const noticeThere = () => document.querySelector(":is(.notice-spot > .notice-now, .notice-now.ph-bar):not([hidden])") !== null;

function tick() {
  run = run.filter((c) => c === now || Date.now() - c.born <= OLD_MS);
  const n = waiting().sort((a, b) => (before(b, a) ? 1 : -1))[0];
  if (now && !held() && (Date.now() >= until || (n && before(n, now)))) leave();
  if (!now) {
    if (!n) return end();
    if (noticeThere() || Date.now() < gap) return;
    draw(n);
  }
  if (!now) return;
  const mins = Math.floor((Date.now() - now.born) / 60_000);
  from.textContent = `${now.item.release ? "Press release, " : ""}${publisher(now.item)},`;
  age.textContent = mins < 1 ? "just now" : `${mins} min`;
  more.textContent = run.length > 1 ? `${run.length - 1} more` : "";
  place();
}

function draw(c: Came) {
  now = c;
  c.seen = true;
  until = Date.now() + STAYS_MS;
  touched = 0;
  const { item } = c;
  const b = item.breaking!;
  clear(at, new Date(item.published_at).toLocaleTimeString("en-US", { timeZone: "America/New_York", hour: "numeric", minute: "2-digit", second: "2-digit" }));
  clear(symbol, b.symbol);
  who.title = `${b.symbol} in the chart`;
  clear(change, b.change);
  change.className = /[1-9]/.test(b.change ?? "") ? (b.change!.startsWith("-") ? "down" : "up") : "";
  age.className = LATE[item.source] ? "brk-late" : "";
  clear(headline, item.headline);
  const kind = KINDS.get(b.kind);
  if (isFive(item)) clear(brief, "5/5", h("span", {}, " pillars"));
  else clear(brief, kind, kind ? h("span", {}, " news") : "news");
  story.style.setProperty("--letters", String(item.headline.length));
  story.title = item.headline;
  story.setAttribute("aria-label", item.headline);
  clear(told, `${isFive(item) ? "" : "Breaking news, "}${[b.symbol, b.change].filter(Boolean).join(" ")}: ${item.headline}, ${publisher(item)}`);
  line.hidden = false;
}

/** The place is free: for a remark that waits, then for the next story. */
function leave() {
  now = null;
  line.hidden = true;
  clear(told);
  gap = remarkTurn() ? Date.now() + GAP_MS : 0;
}
/** Closed by hand, with those counted beside it: one that waits comes. */
function shut() {
  run = waiting();
  leave();
  tick();
}
function end() {
  clearInterval(beat);
  beat = undefined;
  run = [];
  if (now) leave();
}

/** On the phone: the widest part of the title's row with nothing to press in it. The Trade tab has no title: at the chart's foot, over the volume, between the chart maker's mark and the price scale. */
function onPhone() {
  const page = document.getElementById("page")!;
  const trade = page.classList.contains("ph-trade");
  const row = document.querySelector(trade ? ".ph-tile .dt-chart" : ".ph-back, #page .ph-row:has(> h1), #page .askj-hero, #page h1");
  if (!row) return void (room.style.visibility = "hidden");
  const r = row.getBoundingClientRect();
  const pressed = trade ? [] : [...row.querySelectorAll("button, a, input, .is-late")].map((e) => e.getBoundingClientRect()).filter((b) => b.width);
  let [left, right, free] = [0, 0, trade ? r.left + 48 : r.left];
  for (const b of [...pressed.sort((a, b) => a.left - b.left), { left: trade ? r.right - 62 : r.right + 4, right: r.right }]) {
    if (b.left - 4 - free > right - left) [left, right] = [free, b.left - 4];
    free = Math.max(free, b.right + 4);
  }
  for (const high of [44, 36]) {
    const top = trade ? r.bottom - 34 - high : r.top + (r.height - high) / 2;
    Object.assign(room.style, { left: `${left}px`, width: `${right - left}px`, top: `${top}px`, height: `${high}px` });
    // Scrolled away with its title, or over something to press: it waits.
    const waits = (page.contains(row) && top < page.getBoundingClientRect().top - 1) || overButton(line, row);
    room.style.visibility = waits ? "hidden" : "";
    if (!waits) return;
  }
}

/** With less room, or a headline that would be cut, the time goes first, then the source. Then small letters bring the source back until it goes again. Where too few letters of the headline would be left, the symbol, its change and the kind of news stand, on two rows or three; with less room yet, nothing. */
function place() {
  if (!now || !room.isConnected) return;
  if (room.closest(".phone-app")) onPhone();
  for (let less = 0; less <= 7; less++) {
    line.dataset.less = String(less);
    const { scrollHeight: whole, clientHeight: part } = headline;
    // From the third way on the headline has all the room there is; from the fifth on it is not there.
    const least = less < 3 ? Infinity : less < 5 ? LETTERS_LEAST : 0;
    const enough = whole <= part + 6 || (now.item.headline.length * part) / whole >= least;
    if (line.scrollWidth <= line.clientWidth && enough) return;
  }
}
if (typeof ResizeObserver !== "undefined") new ResizeObserver(place).observe(room);
window.addEventListener("resize", place);
window.addEventListener("scroll", () => room.closest(".phone-app") && place(), true);

/** The line, for the bar or the phone page just drawn: one still in its minute goes on there. */
export function breakingLine(does: BreakingDo): HTMLElement {
  act = does;
  room.removeAttribute("style");
  listen();
  return room;
}

function listen() {
  off ??= onBreakingNews(take);
  ensureNewsStream();
}
// Log out failed: the page stayed, and so does this.
window.addEventListener(SIGNED_IN, () => room.isConnected && listen());
window.addEventListener(SIGNED_OUT, () => {
  off?.();
  off = null;
  end();
});

let paintSwitch = () => {};
// Switched in another window of this browser.
window.addEventListener("storage", (e) => {
  if (e.key !== KEY) return;
  if (!isOn()) end();
  paintSwitch();
});

/** Behind the "⋯" of News: hides the line on this screen and brings it back. The log has them either way. */
export function breakingSwitch(): HTMLElement {
  const btn = h("button", {
    type: "button",
    class: "mini",
    onclick: () => {
      localStorage.setItem(KEY, isOn() ? "0" : "1");
      if (!isOn()) end();
      paintSwitch();
    },
  });
  paintSwitch = () => {
    btn.textContent = isOn() ? "Hide the breaking line" : "Show the breaking line";
    setOdd(btn, isOn() ? null : "breaking line hidden");
  };
  paintSwitch();
  return btn;
}
