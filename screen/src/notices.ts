import "./notices.css";
import { getWithin, post, READ_MS, type Reply } from "./api";
import { clock, nyTime } from "./fmt";
import { pageFor } from "./nav";
import { SIGNED_IN, SIGNED_OUT } from "./orderreq";
import { TABS } from "./phone/mode";
import { clear, h } from "./ui";
import { bus, DESK, deskKey, panelOf, PANELS, WINDOW_ID } from "./windows";

/*
 * What is worth knowing once: say() shows a remark the first time and counts it in the log every time.
 * What must stay in view while it is true (LIVE, a halt, an order or a stop in trouble) is not said here.
 */

export interface SayOptions {
  /** False when the page shows it in its own way: then it only goes in the log. */
  show?: boolean;
  /** Asked when its turn comes: what has passed by then is in the log only. */
  still?: () => boolean;
}

interface Kind {
  key: string;
  words: string;
  page: string;
  times: number;
  first: number;
  last: number;
  seen: boolean;
}
interface Happening {
  key: string;
  words: string;
  page: string;
  at: number;
}
interface Due extends Happening {
  still?: () => boolean;
}

/** Said again within this, it is still the same happening. The program counts by the same time. */
export const SAME_MS = 5 * 60_000;
/** In view this long, it was seen. */
export const SEEN_S = 4;
const AWAY_S = 3;
const TURN_MS = 12_000;
/** Less room than this shows too little of a remark to read it. */
const ROOM_PX = 240;
const COVERED_MS = 15_000;
const FLUSH_MS = 10_000;
const RETRY_MS = 60_000;
const SAID_MAX = 60;
const KEYS_MAX = 500;
const SEEN_KEY = "notices.seen";
/** Breaking news: in the log below the remarks, not counted beside "Notices", never to be shown again. */
const STORY = "news.breaking.";
const isStory = (k: { key: string }) => k.key.startsWith(STORY);
const TURN_KEY = "notices.turn";

/** When each kind was last said by this page, and whether it is to be shown the next time it is said. */
const calls = new Map<string, { at: number; again: boolean }>();
let log = new Map<string, Kind>();
let opened = 0;
/** The program's list was read at least once. */
let read = false;
let readAt = 0;
let up = false;
let safe = false;

const nothing = () => ({ said: [] as Happening[], seen: {} as Record<string, boolean>, opened: undefined as number | undefined });
let told = nothing();
const news = () => told.said.length > 0 || Object.keys(told.seen).length > 0 || told.opened !== undefined;

function pageName(): string {
  const key = panelOf(location.pathname);
  if (key) return PANELS[key].name;
  const part = deskKey();
  if (part) return DESK[part].name;
  const tab = TABS.find((t) => t.path === location.pathname);
  return tab ? `Phone ${tab.name}` : pageFor(location.pathname).name;
}

/**
 * Says a remark: `key` is the kind of remark, the same whatever the symbol or the number in the words.
 * A page may call it on every repaint.
 */
export function say(key: string, words: string, o: SayOptions = {}): void {
  const at = Date.now();
  const was = calls.get(key);
  const same = was !== undefined && at - was.at < SAME_MS;
  if (was) was.at = at;
  if (same && !was.again) return;
  if (!was) {
    if (calls.size >= KEYS_MAX) calls.delete(calls.keys().next().value!);
    calls.set(key, { at, again: false });
  }
  const it: Happening = { key, words, page: pageName(), at };
  const again = was?.again === true;
  if (was) was.again = false;
  if (!same) tell(it);
  if (o.show === false && !again) mark(key, true);
  else if (!seen(key) && !due.some((d) => d.key === key) && shown?.key !== key) {
    due.push({ ...it, still: o.still });
    soon(300);
  }
  flush(FLUSH_MS);
  paint();
}

function tell(it: Happening) {
  count(it);
  told.said.push(it);
  if (told.said.length > SAID_MAX) told.said.shift();
}

/** A story the breaking line had: a line in the log, and no more. */
export function logStory(id: number | string, words: string) {
  tell({ key: STORY + id, words, page: pageName(), at: Date.now() });
  flush(FLUSH_MS);
  paint();
}

/** A key made of a kind and a name of any spelling: "news.source.sec". */
export const keyOf = (kind: string, name: unknown) => `${kind}.${String(name).toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40)}`;

function count(it: Happening) {
  const k = log.get(it.key);
  if (!k?.words) log.set(it.key, { ...it, times: 1, first: it.at, last: it.at, seen: k?.seen ?? false });
  else {
    if (Math.abs(it.at - k.last) >= SAME_MS) k.times++;
    if (it.at >= k.last) Object.assign(k, { words: it.words, page: it.page, last: it.at });
  }
}

/** This browser's own copy, for when the program does not answer. */
function kept(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(SEEN_KEY) ?? "[]");
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
}
const seen = (key: string) => log.get(key)?.seen === true || (!read && kept().includes(key));

function mark(key: string, on: boolean, mine = true) {
  const k = log.get(key);
  if (k) k.seen = on;
  const c = calls.get(key);
  if (c) c.again = !on;
  if (!mine) return;
  told.seen[key] = on;
  const all = kept().filter((x) => x !== key);
  keep(on ? [...all, key] : all);
  wire().post({ from: WINDOW_ID, key, on });
  flush(1_000);
}

function keep(keys: string[]) {
  try {
    localStorage.setItem(SEEN_KEY, JSON.stringify(keys.slice(-KEYS_MAX)));
  } catch {
    /* the program keeps it */
  }
}

/* The other windows of this browser hear at once what was seen here, and that this one is done showing. */
const wire = () => bus("jz.notices");
let hearing = false;
function hear() {
  if (hearing) return;
  hearing = true;
  wire().on((m) => {
    if (!m || m.from === WINDOW_ID) return;
    if (typeof m.key === "string") {
      if (!log.has(m.key)) void sync();
      mark(m.key, m.on === true, false);
      if (m.on === true) drop();
      if (m.on === true && shown?.key === m.key) leave();
    } else if (Array.isArray(m.kinds)) take(m);
    else if (m.free) soon(300);
    paint();
  });
}

/* ---- The program's copy */

function take(v: { kinds: Kind[]; opened: number }) {
  const before = log;
  log = new Map(v.kinds.map((k) => [k.key, { ...k }]));
  opened = Math.max(opened, v.opened ?? 0);
  read = true;
  readAt = Date.now();
  told.said.forEach(count);
  for (const [key, on] of Object.entries(told.seen)) if (log.has(key)) log.get(key)!.seen = on;
  // Asked for once more on another device.
  for (const k of log.values()) if (!k.seen && before.get(k.key)?.seen && calls.has(k.key)) calls.get(k.key)!.again = true;
  keep([...log.values()].filter((k) => k.seen).map((k) => k.key));
}

let asking: Promise<boolean> | null = null;
/** Tells the program what changed here, and has the whole list back. */
function sync(): Promise<boolean> {
  return (asking ??= trip().finally(() => (asking = null)));
}
async function trip(): Promise<boolean> {
  if (!up) return false;
  const out = told;
  const had = news();
  told = nothing();
  let late: ReturnType<typeof setTimeout> | undefined;
  const none = new Promise<Reply>((done) => (late = setTimeout(() => done({ status: 0, data: null }), READ_MS)));
  const r = await (had ? Promise.race([post("/api/notices", out), none]) : getWithin("/api/notices", READ_MS));
  clearTimeout(late);
  const ok = r.status === 200 && Array.isArray(r.data?.kinds);
  if (!ok) {
    // One too odd for the program is not sent for ever; what did not arrive is sent again.
    if (had && r.status !== 400 && r.status !== 422) {
      told = { said: [...out.said, ...told.said].slice(-SAID_MAX), seen: { ...out.seen, ...told.seen }, opened: told.opened ?? out.opened };
      flush(RETRY_MS);
    }
    return false;
  }
  take(r.data);
  if (had) wire().post({ from: WINDOW_ID, kinds: r.data.kinds, opened: r.data.opened });
  paint();
  return true;
}

let flushing: ReturnType<typeof setTimeout> | undefined;
let flushAt = Infinity;
function flush(ms: number) {
  if (!up || Date.now() + ms >= flushAt) return;
  clearTimeout(flushing);
  flushAt = Date.now() + ms;
  flushing = setTimeout(() => {
    flushAt = Infinity;
    if (news()) void sync();
  }, ms);
}

window.addEventListener("pagehide", () => {
  release();
  if (!up || !news()) return;
  const out = told;
  told = nothing();
  void fetch("/api/notices", {
    method: "POST",
    credentials: "same-origin",
    keepalive: true,
    headers: { "content-type": "application/json", "x-station": "1" },
    body: JSON.stringify(out),
  }).catch(() => {});
});

/* ---- One remark at a time, in one window */

const due: Due[] = [];
let shown: (Due & { secs: number; away: number; read: number }) | null = null;
let beat: ReturnType<typeof setInterval> | undefined;
let trying: ReturnType<typeof setTimeout> | undefined;
let turning = false;

const words = h("span", {});
const text = h("button", { type: "button", class: "notice-words", "aria-haspopup": "dialog", onclick: () => openLog() }, words);
const bar = h(
  "div",
  { class: "notice-now", role: "status", hidden: true },
  text,
  h("button", { type: "button", class: "notice-shut", "aria-label": "Close", onclick: () => (shown && mark(shown.key, true), leave()) }, "×"),
);

function drop() {
  for (let i = due.length - 1; i >= 0; i--) {
    const passed = !seen(due[i].key) && due[i].still?.() === false;
    if (!passed && !seen(due[i].key)) continue;
    // Passed before its turn: said again, it is shown then.
    const c = calls.get(due[i].key);
    if (c && passed) c.again = true;
    due.splice(i, 1);
  }
}

function soon(ms: number) {
  if (!up) return;
  clearTimeout(trying);
  trying = setTimeout(() => void next(), ms);
}

function turn(): { id: string; until: number } | null {
  try {
    return JSON.parse(localStorage.getItem(TURN_KEY) ?? "null");
  } catch {
    return null;
  }
}
/** Whether this window may show one now: no other window is showing one. */
function claim(): boolean {
  const t = turn();
  if (t && t.id !== WINDOW_ID && t.until > Date.now()) return false;
  try {
    localStorage.setItem(TURN_KEY, JSON.stringify({ id: WINDOW_ID, until: Date.now() + TURN_MS }));
  } catch {
    /* a browser that keeps nothing shows it in each window */
  }
  return true;
}
function release() {
  if (turn()?.id !== WINDOW_ID) return;
  localStorage.removeItem(TURN_KEY);
  wire().post({ from: WINDOW_ID, free: true });
}

/** The breaking line has left the place they share: a remark that waits comes now. False when none does. */
export function remarkTurn(): boolean {
  drop();
  if (!up || safe || document.hidden || !due.length || !spot()) return false;
  soon(0);
  return true;
}

const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

async function next() {
  if (!up || safe || shown || turning || document.hidden) return;
  drop();
  if (!due.length) return;
  // Too narrow a window leaves it to another one: here it stays new in the log.
  if (!spot()) return soon(COVERED_MS);
  turning = true;
  try {
    // The window being worked in goes first; two that claim at once find out by reading it back.
    if (!document.hasFocus()) await wait(1_500);
    const mine = claim();
    if (mine) await wait(100);
    if (!mine || !claim()) return soon(TURN_MS);
    // Another device may have shown it meanwhile. With no answer, this browser's own copy decides.
    await sync();
    drop();
    if (!due.length || document.hidden || !up || safe) return release();
    show(due.shift()!);
  } finally {
    turning = false;
  }
}

function show(d: Due) {
  const old = Date.now() - d.at > 60_000;
  words.textContent = old ? `${clock(new Date(d.at).toISOString())} · ${d.words}` : d.words;
  bar.hidden = false;
  shown = { ...d, secs: 0, away: 0, read: SEEN_S };
  words.style.transform = "";
  if (!place() || !inView()) return back();
  beat = setInterval(tick, 1_000);
}

const onPhone = () => bar.classList.contains("ph-bar");
/** The news ticker's words, or the empty room beside the tabs or the window's name: no button, price or order part is there. Where the breaking line stands, there is no room. */
function spot(): HTMLElement | null {
  const line = ".brk:not([hidden])";
  if (onPhone()) return document.querySelector(line) ? null : bar.parentElement;
  const spots = [".news-ticker:not([hidden]) .nt-viewport", ".notice-spot"].flatMap((s) => [...document.querySelectorAll<HTMLElement>(`#app ${s}`)]);
  return spots.find((s) => s.clientWidth >= ROOM_PX && !s.querySelector(line)) ?? null;
}
function place(): boolean {
  const at = spot();
  if (at && bar.parentElement !== at) at.append(bar);
  return at !== null;
}

/** Words longer than the room pass in parts of whole lines, a few seconds each. */
const parts = () => Math.max(1, Math.ceil((words.offsetHeight - 1) / Math.max(1, text.clientHeight)));

function inView(): boolean {
  if (document.hidden || !bar.isConnected || bar.hidden) return false;
  if (!document.elementFromPoint) return true;
  const r = bar.getBoundingClientRect();
  return bar.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)) && !(onPhone() && overButton(bar));
}

/** Buttons, boxes, and the chart's own order and position tags. */
const PRESSED = "button, input, select, textarea, .cv-mark-tag, .cv-mark-label";
/** On the phone a line lies on the page itself: over something to press it does not stay, and waits for another page. What `ground` covers does not count. */
export function overButton(line: HTMLElement, ground?: Element): boolean {
  if (!document.elementsFromPoint) return false;
  const r = line.getBoundingClientRect();
  for (let x = r.left + 4; x < r.right; x += 16)
    for (const y of [r.top + 3, r.top + r.height / 2, r.bottom - 3])
      for (const e of document.elementsFromPoint(x, y)) {
        if (e === ground) break;
        if (!line.contains(e) && e.closest(PRESSED)) return true;
      }
  return false;
}

function tick() {
  if (!shown) return;
  place();
  claim();
  if (!inView()) {
    if (++shown.away >= AWAY_S) shown.secs >= shown.read ? leave() : back();
    return;
  }
  shown.away = 0;
  shown.secs++;
  shown.read = SEEN_S * parts();
  if (shown.secs >= shown.read && !seen(shown.key)) mark(shown.key, true);
  const past = Math.min(Math.floor(shown.secs / SEEN_S), parts() - 1) * text.clientHeight;
  words.style.transform = past ? `translateY(-${past}px)` : "";
  const stays = Math.max(shown.read + 1, Math.min(16, 6 + shown.words.length / 20));
  if (shown.secs >= stays && !bar.matches(":hover") && !bar.contains(document.activeElement)) leave();
}

function off() {
  clearInterval(beat);
  shown = null;
  bar.hidden = true;
  release();
}
function leave() {
  if (!shown) return;
  off();
  // A story that waits for the same place looks every second: it comes between two remarks.
  soon(1_500);
}
/** Covered or put away before it was read: its turn comes again. */
function back() {
  if (shown) due.unshift(shown);
  off();
  soon(COVERED_MS);
}

/* ---- The log, a menu from the top bar */

const lines = h("div", { class: "notices-lines" });
const list = h(
  "div",
  { class: "cmenu-list notices-list", role: "dialog", "aria-label": "Notices", tabindex: "-1", hidden: true },
  h("div", { class: "notices-head" }, h("b", {}, "Notices"), h("button", { type: "button", "aria-label": "Close", onclick: () => shut(true) }, "×")),
  lines,
);
/** What was new when the log was opened keeps its mark while it is open. */
let sinceOpen = 0;

/** A remark about an account hidden since is not in the list. */
let gone: (words: string) => boolean = () => false;
export const leaveOut = (f: (words: string) => boolean): void => void (gone = f);
const listed = () => [...log.values()].filter((k) => k.words && !(k.key.startsWith("account.") && gone(k.words)));

const fresh = () => listed().filter((k) => !isStory(k) && k.first > opened).length;
function paint() {
  const n = fresh();
  for (const el of document.querySelectorAll(".notice-n")) {
    const t = n ? String(Math.min(n, 99)) : "";
    if (el.textContent !== t) el.textContent = t;
  }
  if (!list.hidden) draw();
}

function when(ms: number): string {
  const iso = new Date(ms).toISOString();
  const day = (t: number) => new Date(t).toLocaleDateString("en-US", { timeZone: "America/New_York" });
  const at = nyTime(iso).replace(/ NY$/, "");
  return day(ms) === day(Date.now()) ? at.slice(at.lastIndexOf(", ") + 1).trim() : at;
}

function draw() {
  const all = listed().sort((a, b) => b.last - a.last);
  const [rows, stories] = [all.filter((k) => !isStory(k)), all.filter(isStory)];
  const line = (k: Kind, small: string[], btn?: HTMLElement) =>
    h(
      "div",
      { class: k.first > sinceOpen ? "notice-line is-new" : "notice-line" },
      h("span", { class: "notice-at" }, when(k.last)),
      h("span", { class: "notice-said" }, k.words, h("small", {}, small.filter(Boolean).join(" · "))),
      btn,
    );
  const focus = (document.activeElement as HTMLElement | null)?.dataset.key;
  clear(
    lines,
    ...rows.map((k) =>
      line(
        k,
        [k.page, k.times > 1 ? `${k.times} times` : ""],
        h(
          "button",
          { type: "button", class: "mini", "data-key": k.key, "aria-pressed": String(!k.seen), onclick: () => (mark(k.key, !k.seen), drop(), draw()) },
          k.seen ? "Show again" : "Will show",
        ),
      ),
    ),
    all.length ? null : h("p", { class: "dim" }, "Nothing yet."),
    // Below the rest: one that comes while the log is open moves no button.
    stories.length ? h("b", { class: "notices-part" }, "Breaking news") : null,
    ...stories.map((k) => line(k, [])),
  );
  if (focus) [...lines.querySelectorAll<HTMLElement>("[data-key]")].find((b) => b.dataset.key === focus)?.focus();
}

const buttons = () => document.querySelectorAll<HTMLElement>(".notices-btn");

export function openLog() {
  if (!list.isConnected || !list.hidden) return;
  sinceOpen = opened;
  list.hidden = false;
  buttons().forEach((b) => b.setAttribute("aria-expanded", "true"));
  // Within the window, whatever the button's place.
  list.style.left = "";
  const over = list.getBoundingClientRect().right - (innerWidth - 8);
  if (over > 0 && !onPhone()) list.style.left = `${-over}px`;
  if (shown) mark(shown.key, true), leave();
  draw();
  list.focus({ preventScroll: true });
  told.opened = opened = Date.now();
  paint();
  void sync();
}

function shut(focus = false) {
  if (list.hidden) return;
  list.hidden = true;
  buttons().forEach((b) => b.setAttribute("aria-expanded", "false"));
  if (focus) buttons()[0]?.focus();
}

document.addEventListener(
  "keydown",
  (e) => {
    if (e.key !== "Escape" || list.hidden) return;
    e.stopPropagation();
    shut(true);
  },
  true,
);
document.addEventListener("click", (e) => {
  const at = e.target as Element;
  if (!list.hidden && at.isConnected && !list.contains(at) && !at.closest(".notices-btn, .notice-now")) shut();
});

/** How many kinds are new since the log was last opened; empty with none. */
export const noticeCount = () => h("span", { class: "notice-n" }, fresh() ? String(Math.min(fresh(), 99)) : "");

/** Room where a remark may stand when the news ticker is off. */
export const noticeSpot = () => h("span", { class: "notice-spot" });

/** The top bar's entry, and a pop-out window's: the log drops from it. */
export function noticesMenu(): HTMLElement {
  start();
  bar.classList.remove("ph-bar");
  const btn = h("button", { type: "button", class: "notices-btn", "aria-haspopup": "dialog", "aria-expanded": "false", onclick: () => (list.hidden ? openLog() : shut()) }, "Notices", noticeCount());
  return h("div", { class: "cmenu notices-menu" }, btn, list);
}

/** On the phone: the remark stands where the phone's own line does, under it; the log opens from More. */
export function phoneNotices(): HTMLElement[] {
  start();
  bar.classList.add("ph-bar");
  return [bar, list];
}

function start() {
  shut();
  hear();
  if (up) return;
  up = true;
  setTimeout(() => void sync().then(() => soon(300)), 1_500);
}

// Log out failed: the page stayed, and so does this.
window.addEventListener(SIGNED_IN, () => void (list.isConnected && start()));
window.addEventListener(SIGNED_OUT, () => {
  if (shown) back();
  up = false;
  shut();
});
window.addEventListener("station:stream-safe", (e) => {
  safe = (e as CustomEvent).detail === true;
  if (safe && shown) back();
  else if (!safe) soon(300);
});
document.addEventListener("visibilitychange", () => {
  if (document.hidden) {
    if (shown) shown.secs >= shown.read ? leave() : back();
    return;
  }
  if (up && Date.now() - readAt > RETRY_MS) void sync();
  soon(300);
});
