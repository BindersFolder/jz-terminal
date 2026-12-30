import { errorOf, get, post } from "./api";
import { askjButton, canWatch } from "./inplay";
import { inOrder, noteOf, onKept, putOn, roleOfList, setNote, takeOff, whereIs, WORD, type Where } from "./picks";
import { listedPages } from "./nav";
import { closePop, fillPop, openPop, popOpen } from "./pop";
import { h } from "./ui";

/* What can be done with a stock, one word each: behind a right-click on it anywhere, and behind a row's "⋯". */

/** Asks the page to show a stock's chart on Trade. */
export const OPEN = "station:open-stock";

/** Record stands in the menu where the window can record. */
interface Recorder {
  now(): string | null;
  tap(symbol: string): void;
}
let recorder: Recorder | null = null;
export const recordBy = (r: Recorder | null) => void (recorder = r);

interface About {
  symbol: string;
  price?: () => number | null;
  /** The user's list the row stands on. */
  list?: number;
}

const about = new WeakMap<Element, About>();

/** A right-click anywhere in `el` is about this stock. */
export function stockAt<T extends HTMLElement>(el: T, symbol: string, price?: (() => number | null) | number | null, list?: number): T {
  if (!canWatch(symbol)) {
    about.delete(el);
    el.removeAttribute("data-stock");
    return el;
  }
  about.set(el, { symbol: symbol.trim().toUpperCase(), price: typeof price === "function" ? price : () => price ?? null, list });
  el.dataset.stock = symbol;
  return el;
}

const NAMED = ".sym, .hod-sym, .wt-sym, .ip-sym, .qt-sym, .nt-sym";
const listed = new WeakMap<Element, string[]>();
/** The stocks under the pointer: a row's or a chart's, or a name that stands alone; a headline's may be several. */
function under(t: Element): About[] {
  const row = t.closest("[data-stock]");
  const name = t.closest(NAMED)?.textContent?.trim() ?? "";
  // A name inside a chart or a row of something else is the nearer one.
  if (/^[A-Z]{1,5}([.-][A-Z]{1,2})?$/.test(name) && canWatch(name) && row?.getAttribute("data-stock") !== name) return [{ symbol: name }];
  const a = row && about.get(row);
  if (a) return [a];
  const more = t.closest("li, tr")?.querySelector(".askj-more");
  return ((more && listed.get(more)) ?? []).map((symbol) => ({ symbol }));
}

const own = (t: Element) => t.closest("input, textarea, select, [contenteditable=true], .askj-pop");

function onRightClick(e: MouseEvent) {
  const t = e.target instanceof Element ? e.target : null;
  if (!t || e.defaultPrevented || own(t) || document.documentElement.classList.contains("phone")) return;
  // Marked words are to be copied.
  const marked = window.getSelection?.();
  if (marked && !marked.isCollapsed && marked.containsNode(t, true)) return;
  const a = under(t);
  if (!a.length) return;
  e.preventDefault();
  const keys = e.clientX === 0 && e.clientY === 0;
  openFor(keys ? t.getBoundingClientRect() : new DOMRect(e.clientX, e.clientY, 0, 0), a, keys);
}

let listening = false;
/** Once in a window. */
export function rightClicks(): void {
  if (listening) return;
  listening = true;
  document.addEventListener("contextmenu", onRightClick);
}

const HELP: Record<string, string> = {
  Add: "Day list, two trading days",
  Keep: "Stays until you remove it",
  Open: "Its chart on Trade",
  Tile: "On Day trade",
  Record: "Its live prices, for Replay",
  Move: "To another list",
  Remove: "Off the list",
  Set: "A price alert",
  Note: "Shown on your lists",
  AskJ: "AskJ watches it",
};

/** A done thing closes the box; what went wrong stands in it. */
async function end(run: Promise<string | null>) {
  const why = await run;
  if (!popOpen()) return;
  if (why) fillPop(h("span", { class: "warn sm-why" }, why));
  else closePop();
}

/** One stock's menu, or which stock first. */
function openFor(at: DOMRect, of: About[], keys: boolean, by: HTMLElement | null = null) {
  const pick = () => of.map((a) => h("button", { type: "button", class: "sm-item", onclick: () => fillPop(...words(a, false)) }, a.symbol));
  openPop(at, of.length === 1 ? words(of[0], false) : pick(), { label: of.map((a) => a.symbol).join(", "), look: "stock-menu", keys, by });
}

function words(a: About, help: boolean): HTMLElement[] {
  const s = a.symbol;
  const price = a.price?.() ?? null;
  const on = whereIs(s);
  // The list it stands on: the one it was opened on, or Day or Keep.
  const own = a.list !== undefined && !roleOfList(a.list) ? a.list : null;
  const phone = document.documentElement.classList.contains("phone");
  const item = (word: string, run: () => void, o: { lit?: boolean; off?: boolean; more?: boolean } = {}) =>
    h(
      "button",
      { type: "button", class: "sm-item", disabled: o.off === true, "aria-pressed": o.lit === undefined ? null : String(o.lit), "aria-haspopup": o.more ? "true" : null, onclick: run },
      h("span", {}, word),
      help ? h("small", {}, HELP[word]) : null,
    );
  const askj = askjButton(s, "menu");
  if (help) askj.append(h("small", {}, HELP.AskJ));
  return [
    h(
      "div",
      { class: "sm-head" },
      h("b", {}, s),
      h("button", { type: "button", class: "sm-help", "aria-label": "What each word does", "aria-pressed": String(help), onclick: () => fillPop(...words(a, !help)) }, "?"),
    ),
    item("Add", () => void end(on === "day" ? takeOff(s) : putOn(s, "day", price)), { lit: on === "day" }),
    item("Keep", () => void end(on === "keep" ? Promise.resolve(null) : putOn(s, "keep", price)), { lit: on === "keep" }),
    ...(phone ? [] : [item("Open", () => (closePop(), window.dispatchEvent(new CustomEvent(OPEN, { detail: s }))))]),
    ...(!phone && listedPages().some((p) => p.path === "/daytrade") ? [item("Tile", () => void tiles(s), { more: true })] : []),
    ...(recorder && location.pathname !== "/replay" ? [item("Record", () => (closePop(), recorder!.tap(s)), { lit: recorder.now() === s })] : []),
    item("Move", () => void move(a, own), { more: true }),
    item("Remove", () => void end(takeOff(s, own)), { off: own === null && !on }),
    item("Set", () => alertAt(s, price), { more: true }),
    item("Note", () => note(s), { more: true }),
    askj,
  ];
}

const head = (text: string) => h("div", { class: "sm-head" }, h("b", {}, text));

async function move(a: About, from: number | null) {
  const s = a.symbol;
  const r = await get("/api/watchlists");
  if (!popOpen()) return;
  const why = errorOf(r);
  if (why) return fillPop(h("span", { class: "warn sm-why" }, why));
  const lists = inOrder((r.data?.lists ?? []) as any[]);
  const on = whereIs(s);
  const to = (where: Where) => void end(putOn(s, where, a.price?.() ?? null, from));
  const line = (words: string, where: Where) => h("button", { type: "button", class: "sm-item", onclick: () => to(where) }, words);
  const fresh = h("input", { type: "text", maxlength: "40", placeholder: "New list", "aria-label": "Name of a new list", autocomplete: "off" }) as HTMLInputElement;
  const make = h("form", { class: "sm-form" }, fresh, h("button", { type: "submit" }, "Move"));
  make.addEventListener("submit", async (e) => {
    e.preventDefault();
    const name = fresh.value.trim();
    if (!name) return fresh.focus();
    const made = await post("/api/watchlists", { name });
    const no = errorOf(made);
    if (no) return fillPop(h("span", { class: "warn sm-why" }, no));
    to(Number(made.data.id));
  });
  fillPop(
    head(`Move ${s}`),
    ...(["day", "keep"] as const).filter((k) => k !== on || from !== null).map((k) => line(WORD[k], k)),
    // The scanner's own days are its record: nothing is moved onto them.
    ...lists.filter((l) => !l.role && l.id !== from).map((l) => line(String(l.name), Number(l.id))),
    make,
  );
}

/** Which of Day trade's tiles gets the stock. */
async function tiles(s: string) {
  const { sendToTile } = await import("./daytrade/page");
  const { DAY_LINKS, lastLinkSymbol } = await import("./windows");
  if (!popOpen()) return;
  fillPop(
    head(`Tile for ${s}`),
    ...DAY_LINKS.map((l, n) => h("button", { type: "button", class: "sm-item", onclick: () => (sendToTile(s, n), closePop()) }, `${n + 1} ${lastLinkSymbol(l) ?? ""}`.trim())),
  );
}

function alertAt(s: string, price: number | null) {
  const at = h("input", { type: "number", step: "any", min: "0", inputmode: "decimal", "aria-label": `Price for ${s}`, value: price === null ? null : String(price) }) as HTMLInputElement;
  const set = async (cond: "above" | "below") => {
    const level = Number(at.value);
    if (!(level > 0)) return at.focus();
    const r = await post("/api/watches", { kind: "price", symbol: s, cond, level });
    if (!popOpen()) return;
    const why = errorOf(r);
    fillPop(h("span", { class: `sm-why${why ? " warn" : ""}` }, why ?? `Set: ${s} ${cond} ${at.value}`));
    if (!why) setTimeout(() => done.isConnected || closeIf(s), 1600);
  };
  const done = h("div", { class: "sm-form" }, at, ...(["above", "below"] as const).map((c) => h("button", { type: "button", onclick: () => void set(c) }, c === "above" ? "Above" : "Below")));
  fillPop(head(`Alert for ${s}`), done);
  at.focus();
  at.select();
}

/** Only the box that still says it: another may have been opened since. */
const closeIf = (s: string) => document.querySelector(".stock-menu > .sm-why:only-child")?.textContent?.startsWith(`Set: ${s} `) && closePop();

function note(s: string) {
  const text = h("input", { type: "text", maxlength: "200", placeholder: "Note", "aria-label": `Note on ${s}`, autocomplete: "off", value: noteOf(s) }) as HTMLInputElement;
  const form = h("form", { class: "sm-form" }, text, h("button", { type: "submit" }, "Save"));
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    void end(setNote(s, text.value));
  });
  fillPop(head(`Note on ${s}`), form);
  text.focus();
}

/** A row's "⋯": the menu of its stock. A row about several asks which one first. Null when it is about none. */
export function rowMore(...of: string[]): HTMLButtonElement | null {
  const stocks = [...new Set(of.map((s) => s.trim().toUpperCase()))].filter(canWatch);
  if (!stocks.length) return null;
  const b = h("button", { type: "button", class: "mini askj-more", title: "More", "aria-label": `${stocks.join(", ")}: more`, "aria-haspopup": "true" }, "⋯") as HTMLButtonElement;
  b.addEventListener("mousedown", (e) => e.preventDefault());
  b.addEventListener("keydown", (e) => (e.key === "Enter" || e.key === " ") && e.stopPropagation());
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    if (popOpen(b)) return closePop();
    // On a row that says its price, that price is the one kept.
    const row = b.closest("[data-stock]");
    const own = row && about.get(row);
    openFor(b.getBoundingClientRect(), own && own.symbol === stocks[0] ? [own] : stocks.map((symbol) => ({ symbol })), e.detail === 0, b);
  });
  listed.set(b, stocks);
  return b;
}

onKept((at, keys, b, why) => {
  if (why) return openPop(at, [h("span", { class: "warn sm-why" }, why)], { label: "Not done", keys });
  if (popOpen(b)) return closePop();
  openFor(at, [{ symbol: b.dataset.pick! }], keys, b);
});
