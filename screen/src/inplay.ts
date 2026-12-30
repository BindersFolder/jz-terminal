import "./inplay.css";
import { errorOf, getWithin, post, READ_MS, type Reply } from "./api";
import { onInplayLive } from "./newsstream";
import { closePop, fillPop, openPop, popOpen } from "./pop";
import { detectInstrumentKind } from "./tradinghours";
import { h } from "./ui";

/* The stocks AskJ watches: one list for every window and the phone, kept by the program. */

export interface Listed {
  symbol: string;
  name: string | null;
  added_at: string | null;
  price: number | null;
  change_pct: number | null;
  price_at: string | null;
  /** One short sentence by the program: "You hold 40". */
  state: string;
}

export interface ListCost {
  list_usd: number | null;
  askj_usd: number | null;
  limit_usd: number | null;
  /** Why AskJ writes nothing now. */
  words_off: string | null;
}

export interface InplayView {
  max: number;
  list: Listed[];
  cost: ListCost;
}

let view: InplayView | null = null;
let symbols: string[] = [];
let err: string | null = null;
/** Counts what changed the list: an answer that began before a change is not taken. */
let turn = 0;
let reading: Promise<void> | null = null;
let following = false;
const hearing = new Set<() => void>();
const busy = new Set<string>();

/** The last good answer, the symbols by the newest word of the program, and why the newest read failed. */
export const inplayNow = () => ({ view, symbols, err });

const clean = (s: string) => s.trim().toUpperCase();
/** Only stocks are watched. */
export const canWatch = (symbol: string) => /^[A-Z]/.test(clean(symbol)) && detectInstrumentKind(symbol) === "stock";

/** Marks the AskJ buttons in `root`: also for rows that were off the page while the list changed. */
export function paintAskj(root: ParentNode = document): void {
  for (const b of root.querySelectorAll<HTMLElement>("[data-askj]")) paint(b);
}

function paint(b: HTMLElement) {
  const s = b.dataset.askj!;
  const on = symbols.includes(s);
  b.setAttribute("aria-pressed", String(on));
  b.toggleAttribute("aria-busy", busy.has(s));
  const says = on ? `AskJ watches ${s}` : `Let AskJ watch ${s}`;
  b.setAttribute("aria-label", says);
  b.title = on ? `${says}. A tap takes it off.` : says;
}

function tell() {
  paintAskj();
  for (const fn of [...hearing]) fn();
}

function heard(next: string[]) {
  if (next.join() === symbols.join()) return;
  turn++;
  symbols = next;
  tell();
}

function take(r: Reply<InplayView>) {
  view = r.data;
  symbols = r.data.list.map((x) => clean(x.symbol));
  err = null;
  tell();
}

/** What AskJ used by now, as an answer about something else said it. */
export function tookCost(cost: ListCost): void {
  if (view) view = { ...view, cost };
  tell();
}

/** Reads the list now. While one read is on its way, that one is waited for. */
export function readInplay(): Promise<void> {
  return (reading ??= (async () => {
    for (;;) {
      const at = turn;
      const r = await getWithin<InplayView>("/api/inplay", READ_MS);
      if (at !== turn) continue;
      if (r.status === 200 && Array.isArray(r.data?.list)) return take(r);
      err = errorOf(r) ?? "The list was not read";
      return tell();
    }
  })().finally(() => (reading = null)));
}

/** Once in a window: the list is read, and follows the program from then on. */
function follow() {
  if (following) return;
  following = true;
  void readInplay();
  onInplayLive((list) => (list ? heard(list.map(clean)) : void readInplay()));
}

/** Calls `fn` whenever the list changes or was read. */
export function onList(fn: () => void): () => void {
  hearing.add(fn);
  follow();
  return () => void hearing.delete(fn);
}

type Change = { do: "add" | "remove"; symbol: string } | { do: "swap"; symbol: string; out: string };

/** Null when the program did it, or what is in the way: three are watched, or its own words. */
async function change(body: Change): Promise<null | { full: string[] } | { why: string }> {
  busy.add(body.symbol);
  paintAskj();
  const mine = ++turn;
  const r = await post<InplayView & { full?: boolean }>("/api/inplay", body);
  busy.delete(body.symbol);
  if (r.status === 409 && r.data?.full) {
    const full = (r.data.list as unknown as string[]).map(clean);
    heard(full);
    paintAskj();
    return { full };
  }
  const why = errorOf(r);
  if (why || !Array.isArray(r.data?.list)) {
    paintAskj();
    return { why: why ?? "The list was not changed" };
  }
  // The list changed once more meanwhile: only a new read has all of it.
  if (mine === turn++) take(r);
  else void readInplay();
  return null;
}

export const addToList = (symbol: string) => change({ do: "add", symbol: clean(symbol) });
export const takeOffList = (symbol: string) => change({ do: "remove", symbol: clean(symbol) });
export const swapOnList = (symbol: string, out: string) => change({ do: "swap", symbol: clean(symbol), out: clean(out) });

/** The one button: a tap lets AskJ watch the stock, one more takes it off. It is as wide lit as unlit.
 *  "row" stands in a table's row, "line" beside a stock's name, "big" on the phone, "menu" in the stock's menu. */
export function askjButton(symbol: string, size: "row" | "line" | "big" | "menu"): HTMLButtonElement {
  const b = h("button", { type: "button", class: `askj-tap askj-${size}`, "data-askj": clean(symbol) }, "AskJ") as HTMLButtonElement;
  // No focus by a tap: the scanner's alerts wait while something in them has it.
  b.addEventListener("mousedown", (e) => e.preventDefault());
  b.addEventListener("keydown", (e) => (e.key === "Enter" || e.key === " ") && e.stopPropagation());
  b.addEventListener("click", async (e) => {
    e.stopPropagation();
    const s = b.dataset.askj!;
    if (busy.has(s)) return;
    const at = b.getBoundingClientRect();
    const keys = e.detail === 0;
    const no = await (symbols.includes(s) ? takeOffList(s) : addToList(s));
    if (!no) return size === "menu" ? closePop() : undefined;
    openPop(at, "full" in no ? swapLine(s, no.full) : [h("span", { class: "warn" }, no.why)], { label: "AskJ", keys, left: size === "line" });
  });
  paint(b);
  follow();
  return b;
}

/** The button follows the stock named beside it. It keeps its place, unseen, while that is no stock. */
export function askjAbout(b: HTMLElement, symbol: string): void {
  b.dataset.askj = clean(symbol);
  b.style.visibility = canWatch(symbol) ? "" : "hidden";
  paint(b);
}

const NUMBERS = ["none", "one", "two", "three", "four", "five"];

function swapLine(symbol: string, full: string[]): HTMLElement[] {
  return [
    h("span", {}, `AskJ watches ${NUMBERS[full.length] ?? full.length}. Swap out`),
    ...full.map((out) =>
      h("button", {
        type: "button",
        "aria-label": `Swap ${out} for ${symbol}`,
        onclick: async () => {
          const no = await swapOnList(symbol, out);
          if (!popOpen()) return;
          if (!no) return closePop();
          fillPop(..."full" in no ? swapLine(symbol, no.full) : [h("span", { class: "warn" }, no.why)]);
        },
      }, out),
    ),
  ];
}

/** A small sum of a day: what is under a cent is said so. */
export function smallUsd(v: number | null): string {
  if (v === null || !Number.isFinite(v)) return "not known";
  if (v <= 0) return "nothing";
  return v < 0.01 ? "under 1¢" : `$${v.toFixed(2)}`;
}
