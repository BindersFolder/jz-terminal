import "./picks.css";
import { errorOf, getWithin, post, READ_MS, type Reply } from "./api";
import { canWatch } from "./inplay";
import { onPicksLive } from "./newsstream";
import { h } from "./ui";

/* The user's own two lists, kept by the program for every window and the phone. Day: a stock drops off after two
 * trading days. Keep: it stays. A stock is on one of them at most. */

export type Role = "day" | "keep";
/** Where a stock goes: one of the two, or a watchlist by its number. */
export type Where = Role | number;

interface View {
  day: { id: number | null; symbols: string[] };
  keep: { id: number | null; symbols: string[] };
  notes: Record<string, string>;
}

const NONE: View = { day: { id: null, symbols: [] }, keep: { id: null, symbols: [] }, notes: {} };
let view = NONE;
/** Counts the answers taken: a read that began before a change is not. */
let turn = 0;
let reading: Promise<void> | null = null;
let following = false;
const hearing = new Set<() => void>();
const busy = new Set<string>();

const clean = (s: string) => s.trim().toUpperCase();

export const WORD: Record<Role, string> = { day: "Day", keep: "Keep" };
export function whereIs(symbol: string): Role | null {
  const s = clean(symbol);
  return view.day.symbols.includes(s) ? "day" : view.keep.symbols.includes(s) ? "keep" : null;
}
export const noteOf = (symbol: string): string => view.notes[clean(symbol)] ?? "";
export const roleOfList = (id: number): Role | null => (id === view.day.id ? "day" : id === view.keep.id ? "keep" : null);

/** Day and Keep first, then the user's own lists, the scanner's days last. */
export function inOrder<T extends { role?: string | null }>(lists: T[]): T[] {
  const rank = (l: T) => ({ day: 0, keep: 1, scanner: 3 })[l.role ?? ""] ?? 2;
  return [...lists].sort((a, b) => rank(a) - rank(b));
}

function paint(b: HTMLElement) {
  const s = b.dataset.pick!;
  const on = whereIs(s);
  b.setAttribute("aria-pressed", String(on !== null));
  b.toggleAttribute("aria-busy", busy.has(s));
  // The word says which list it is on: Add, Day or Keep, and all three are as wide.
  const word = on ? WORD[on] : "Add";
  if (b.textContent !== word) b.textContent = word;
  b.title = on === "day" ? `${s} is on your Day list. A tap takes it off.` : on === "keep" ? `${s} is on your Keep list.` : `Add ${s} to your Day list`;
  b.setAttribute("aria-label", b.title);
}

function paintAll() {
  for (const b of document.querySelectorAll<HTMLElement>(".pick-tap[data-pick]")) paint(b);
}

function take(v: View) {
  turn++;
  view = v;
  paintAll();
  for (const fn of [...hearing]) fn();
}

const good = (v: any): v is View => Array.isArray(v?.day?.symbols) && Array.isArray(v?.keep?.symbols) && typeof v?.notes === "object";

function read(): Promise<void> {
  return (reading ??= (async () => {
    const at = turn;
    const r = await getWithin<View>("/api/picks", READ_MS);
    if (at === turn && r.status === 200 && good(r.data)) take(r.data);
  })().finally(() => (reading = null)));
}

/** Once in a window: the lists are read, and follow the program from then on. */
function follow() {
  if (following) return;
  following = true;
  void read();
  onPicksLive((v) => (v && good(v) ? take(v) : void read()));
}

/** Calls `fn` whenever a list or a note changed, in this window or another. */
export function onPicks(fn: () => void): () => void {
  hearing.add(fn);
  follow();
  return () => void hearing.delete(fn);
}

/** Null when the program did it, or its words why not. */
async function change(symbol: string, body: object): Promise<string | null> {
  const s = clean(symbol);
  busy.add(s);
  paintAll();
  const r: Reply<View> = await post<View>("/api/picks", { ...body, symbol: s });
  busy.delete(s);
  const why = errorOf(r) ?? (good(r.data) ? null : "The list was not changed");
  if (why) paintAll();
  else take(r.data);
  return why;
}

/** `from`: the user's list it leaves. Day and Keep it leaves by itself. */
export const putOn = (symbol: string, to: Where, price: number | null = null, from: number | null = null) => change(symbol, { do: "put", to, price, from });
export const takeOff = (symbol: string, from: number | null = null) => change(symbol, { do: "remove", from });
export const setNote = (symbol: string, text: string) => change(symbol, { do: "note", text });

type Kept = (at: DOMRect, keys: boolean, b: HTMLElement, why: string | null) => void;
let more: Kept = () => {};
/** What a tap opens when the button alone cannot do it: the stock is on Keep, or the program said no. */
export function onKept(fn: Kept) {
  more = fn;
}

/** The one button: a tap puts the stock on the Day list, one more takes it off. A stock on Keep never leaves by a tap: its menu opens.
 *  "row" stands in a table's row, "line" in a chart's line of buttons, "big" on the phone. */
export function addButton(symbol: string, size: "row" | "line" | "big", price: () => number | null = () => null): HTMLButtonElement {
  const b = h("button", { type: "button", class: `askj-tap pick-tap pick-${size}`, "data-pick": clean(symbol) }) as HTMLButtonElement;
  // No focus by a tap: the scanner's alerts wait while something in them has it.
  b.addEventListener("mousedown", (e) => e.preventDefault());
  b.addEventListener("keydown", (e) => (e.key === "Enter" || e.key === " ") && e.stopPropagation());
  b.addEventListener("click", async (e) => {
    e.stopPropagation();
    const s = b.dataset.pick!;
    if (busy.has(s) || !canWatch(s)) return;
    const [at, keys, on] = [b.getBoundingClientRect(), e.detail === 0, whereIs(s)];
    if (on === "keep") return more(at, keys, b, null);
    const why = await (on ? takeOff(s) : putOn(s, "day", price()));
    if (why) more(at, keys, b, why);
  });
  addAbout(b, symbol);
  follow();
  return b;
}

/** The button follows the stock shown. It keeps its place, unseen, while that is no stock. */
export function addAbout(b: HTMLElement, symbol: string): void {
  b.dataset.pick = clean(symbol);
  b.style.visibility = canWatch(symbol) ? "" : "hidden";
  paint(b);
}
