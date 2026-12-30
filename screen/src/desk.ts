import { askApp, inMacApp } from "./keys";
import { h, type Child } from "./ui";
import { bus, DESK, DESK_KEYS, DESK_LINK, deskKey, shareSymbol, symbolParam, WINDOW_ID, windowMode, withParams, type DeskKey } from "./windows";

/*
 * The desk: Trade, which is the main window, and beside it Find, Read and Money, each in its own window.
 * The windows tell each other that they are open. In the Mac app the app tells it: there it opens, places and closes them.
 */

const DESK_BUS = "jz.desk";
/** A window that only reloads is back within this. */
const BACK_MS = 2_000;
const ANSWER_MS = 1_000;
const ASK_EVERY_MS = 20_000;
/** A window's name in the browser: by it the page finds one it opened before it was reloaded itself. */
const NAMED = "jz-desk-";

type Part = DeskKey | "trade";
const part = (): Part | null => deskKey() ?? (location.pathname === "/" && !windowMode() ? "trade" : null);

/** The other windows of this browser, by their id. */
const others = new Map<string, { part: Part; left: boolean }>();
const unanswered = new Set<string>();
/** What the Mac app says is open; null in a browser, and in an app too old to know the desk. */
let told: DeskKey[] | null = null;
/** The windows this page opened itself. */
const mine = new Map<DeskKey, Window>();
let changed = () => {};

const post = (m: object) => bus(DESK_BUS).post({ from: WINDOW_ID, ...m });
const isOpen = (k: Part) => (told && k !== "trade" ? told.includes(k) : [...others.values()].some((o) => o.part === k && !o.left));
const openParts = () => DESK_KEYS.filter(isOpen);
/** Whether Find, Read or Money is open, or the one named; also one that is just reloading. */
export const deskOpen = (k?: DeskKey) => (told ?? [...others.values()].map((o) => o.part)).some((p: Part) => (k ? p === k : p !== "trade"));

function heard(from: string, p: Part | null) {
  unanswered.delete(from);
  const was = others.get(from);
  if (p) others.set(from, { part: p, left: false });
  else if (was) {
    was.left = true;
    setTimeout(() => others.get(from) === was && others.delete(from) && changed(), BACK_MS);
  }
  changed();
}

/** Asks which windows are there. One that gives no answer is gone without having said so. */
export function askDesk() {
  for (const id of others.keys()) unanswered.add(id);
  post({ ask: true });
  setTimeout(() => {
    if (!unanswered.size) return;
    for (const id of unanswered) others.delete(id);
    unanswered.clear();
    changed();
  }, ANSWER_MS);
}

function take(open: unknown) {
  if (!Array.isArray(open)) return;
  told = DESK_KEYS.filter((k) => open.includes(k));
  changed();
}

let started = false;
/** Called with every page drawn: tells the others what this window shows now. */
export function deskHere(onChange: () => void) {
  changed = onChange;
  if (!started) start();
  post({ part: part() });
  changed();
}

function start() {
  started = true;
  bus(DESK_BUS).on((m) => {
    if (!m || m.from === WINDOW_ID || typeof m.from !== "string") return;
    if (m.ask) post({ part: part() });
    else if (m.close) deskKey() && (!m.only || m.only === deskKey()) && window.close();
    else if (m.front) m.front === deskKey() && window.focus();
    else heard(m.from, m.part === "trade" || DESK_KEYS.includes(m.part) ? m.part : null);
  });
  window.addEventListener("pagehide", () => post({ part: null }));
  window.addEventListener("pageshow", () => post({ part: part() }));
  window.addEventListener("focus", askDesk);
  setInterval(() => others.size && !document.hidden && askDesk(), ASK_EVERY_MS);
  askDesk();
  if (!inMacApp()) return;
  // The app says it again whenever one opens or closes.
  (window as any).__jztDesk = take;
  askApp({ jzt: "desk", do: "who" }, 5_000).then((v) => take(v?.open), () => {});
}

const address = (k: DeskKey, symbol: string) => {
  const u = new URL(DESK[k].href, location.origin);
  return withParams(u.pathname, u.search, { link: DESK_LINK, symbol });
};

/** Opens one window or brings it forward; false when the browser blocked it. */
function show(k: DeskKey, symbol: string): boolean {
  const open = isOpen(k);
  const had = mine.get(k);
  if (open && had && !had.closed) {
    had.focus();
    return true;
  }
  if (open && inMacApp()) return true;
  const [w, ht] = DESK[k].size;
  const step = DESK_KEYS.indexOf(k) + 1;
  const at = `popup,width=${w},height=${ht},left=${window.screenX + 60 * step},top=${window.screenY + 40 * step}`;
  // An open one keeps its page: it is only looked for by its name.
  const win = window.open(open ? "" : address(k, symbol), NAMED + k, at);
  if (!win) {
    post({ front: k });
    return open || inMacApp();
  }
  if (open && win.location.href === "about:blank") {
    // Open, but out of this page's reach: a new one takes its place.
    post({ close: true, only: k });
    win.location.replace(address(k, symbol));
  }
  mine.set(k, win);
  win.focus();
  return true;
}

/** Opens what is missing and brings the rest forward. Only in the press itself does a browser let a page open windows. */
export function openDesk(symbol: string) {
  shareSymbol(DESK_LINK, symbol);
  if (told) {
    askApp({ jzt: "desk", do: "open", pages: DESK_KEYS.map((k) => address(k, symbol)) }).catch((e) => tell(`The windows did not open: ${e.message}.`));
    return;
  }
  const blocked = DESK_KEYS.filter((k) => !show(k, symbol));
  if (!blocked.length) return tell(null);
  const buttons = blocked.map((k) => {
    const b: HTMLElement = h("button", { type: "button", onclick: () => show(k, symbol) && (b.remove(), buttons.some((x) => x.isConnected) || tell(null)) }, `Open ${DESK[k].name}`);
    return b;
  });
  tell("This browser opens one window for each press. Press these one by one:", buttons, "To get all with one press, allow pop-ups for this page.");
}

/** Closes Find, Read and Money. */
export async function closeDesk() {
  tell(null);
  if (told) return void askApp({ jzt: "desk", do: "close" }).catch((e) => tell(`The windows did not close: ${e.message}.`));
  post({ close: true });
  for (const w of mine.values()) w.close();
  mine.clear();
  if (deskKey()) return window.close();
  await new Promise((r) => setTimeout(r, ANSWER_MS / 2));
  askDesk();
  await new Promise((r) => setTimeout(r, ANSWER_MS + 100));
  const left = openParts().map((k) => DESK[k].name);
  if (left.length) tell(`Still open: ${left.join(", ")}. ${inMacApp() ? "This version of the Mac app" : "This browser"} does not let the page close ${left.length > 1 ? "them" : "it"}: close ${left.length > 1 ? "them" : "it"} by hand.`);
}

/** Words about the windows, in the page's lower corner until closed. */
function tell(words: string | null, buttons: HTMLElement[] = [], after: Child = null) {
  document.querySelector(".desk-note")?.remove();
  if (!words) return;
  const box = h("div", { class: "desk-note", role: "alert" }, h("p", {}, words), buttons.length ? h("p", { class: "desk-note-each" }, ...buttons) : null, after ? h("p", { class: "dim" }, after) : null);
  box.append(h("button", { type: "button", class: "quiet mini", "aria-label": "Close", onclick: () => box.remove() }, "×"));
  document.body.append(box);
}

/** The first two lines of the Windows menu. `trade` makes this window Trade. */
export function deskLines(symbol: () => string, trade: (symbol: string) => void, done: () => void): { els: HTMLElement[]; opening: () => void } {
  const line = (words: string, does: () => void) => h("button", { type: "button", role: "menuitem", class: "desk-line", onclick: () => (done(), does()) }, words);
  const shut = line("Close the desk", () => void closeDesk());
  const open = line("Open the desk", () => {
    const s = symbol();
    openDesk(s);
    trade(s);
  });
  open.title = "Trade in this window; Find, Read and Money each in their own";
  return {
    els: [open, shut],
    opening: () => {
      askDesk();
      shut.hidden = !deskOpen();
    },
  };
}

/** A symbol pressed in Find, Read or Money goes to the open windows, not to a new one. */
export function toDesk(path: string): boolean {
  const u = new URL(path, location.origin);
  const s = symbolParam(u.searchParams.get("symbol"));
  if (!deskKey() || u.pathname !== "/" || !s || !isOpen("trade")) return false;
  if (location.pathname === "/") window.dispatchEvent(new CustomEvent("station:symbol", { detail: s }));
  else shareSymbol(DESK_LINK, s);
  return true;
}

/* ---- While the desk is open its Trade window has no rail: the same rail opens from the JZ mark. */

let mark: HTMLElement | null = null;

export function jzMark(): HTMLElement {
  mark = h("button", { type: "button", class: "brand jz-mark", "aria-haspopup": "true", "aria-label": "JZ Terminal: pages and windows", title: "Pages and windows", onclick: () => railOut(mark?.getAttribute("aria-expanded") !== "true") }, "JZ");
  railOut(false);
  return mark;
}

export function railOut(on: boolean) {
  const app = document.getElementById("app");
  const rail = app?.querySelector<HTMLElement>("nav.rail");
  if (!app || !rail || !mark) return;
  mark.setAttribute("aria-expanded", String(on));
  app.classList.toggle("rail-out", on);
  if (!on) {
    // Pressed by key, the choice is about to go out of sight.
    if (rail.contains(document.activeElement)) mark.focus();
    return;
  }
  app.style.setProperty("--rail-top", `${Math.round(mark.closest(".top")?.getBoundingClientRect().bottom ?? 0)}px`);
  rail.querySelector<HTMLElement>("a, button")?.focus();
}

document.addEventListener("click", (e) => {
  const t = e.target as Element;
  if (!t.closest?.("nav.rail, .jz-mark") || t.closest('a, [role="menuitem"], [data-drawer]')) railOut(false);
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && document.querySelector("#app.rail-out")) railOut(false);
});
