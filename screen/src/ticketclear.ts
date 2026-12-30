import { say } from "./notices";
import { clear, h, note, num } from "./ui";

export interface ClearedWatermark {
  maxId: number;
  ids: string[];
}

export interface PaintOrdersOpts {
  hideFinished?: boolean;
  cleared?: ClearedWatermark | null;
  /** The order column's: each order on one line. `symbol` is the ticket's, which the lines then leave out. */
  short?: { symbol: string };
}

export interface PaintOrdersCounts {
  working: number;
  pending: number;
  rest: number;
}

/** "SELL 250 at 5.20" of the whole words; an order of another shape keeps its own. */
export function shortWords(words: string, symbol: string): string {
  const m = /^(BUY|SELL) (\S+)(?: of)? (\S+), (?:MARKET|LIMIT ([\d.,]+)), /.exec(words);
  return m ? `${m[1]} ${m[2]}${m[3] === symbol ? "" : ` ${m[3]}`} at ${m[4] ?? "market"}` : words;
}

/** A piece of an order's line; `warn` is one that is not sure: it stands in amber. */
export type OrderPart = string | { warn: string };
const plain = (parts: OrderPart[]) => parts.map((x) => (typeof x === "string" ? x : x.warn)).join("");

/** An order's words, to press for their source. */
export function orderText(src: unknown, ...parts: OrderPart[]): HTMLElement {
  const el = num(plain(parts), src as string);
  clear(el, ...parts.map((x) => (typeof x === "string" ? x : x.warn && h("span", { class: "warn" }, x.warn))));
  return el;
}

/** Sending or unclear: the order may or may not be at the broker. */
export const unsureOrder = (o: any) => o?.status === "unclear" || o?.status === "sending";

const JUST_WORKING = ["new", "accepted", "submitted", "working"];

/** A broker's state in plain words: "Pending cancel" of PENDING_CANCEL. */
function stateWords(state: string): string {
  if (/^partial(ly)?[_ ]filled$/i.test(state)) return "Partly filled";
  const words = (/^[A-Z_]+$/.test(state) ? state.toLowerCase() : state).replace(/_/g, " ");
  return words.replace(/^./, (c) => c.toUpperCase());
}

/** The state of an order that works at its broker: "Working" for each broker's own word for just that. */
export const workingState = (state: string): string => (JUST_WORKING.includes(state.toLowerCase()) ? "Working" : stateWords(state));

/** The order column's row: what the order is doing, the order, and its Cancel at the end. */
export function shortRow(cls: string, o: any, symbol: string, cell: HTMLElement | null, after: OrderPart[]): HTMLElement {
  const unsure = unsureOrder(o);
  const state = String(o.state || o.status || "");
  return h(
    "p",
    { class: `${cls} is-short`, "data-id": String(o.id), title: `${o.words} · ${state}${plain(after)}` },
    h("span", { class: unsure ? "warn" : "dim" }, o.working && !unsure ? workingState(state) : stateWords(state)),
    orderText(o.src, shortWords(String(o.words ?? ""), symbol), ...after),
    cell,
  );
}

/** What a read lacks. In the order column it stays while no Preview can be made for it, and while an order or a position shows; else it is said once. A page that says "no order" keeps it. */
export function partly(broker: string, problem: unknown, shows: boolean): HTMLElement | null {
  if (!problem) return null;
  const words = `${broker}: ${problem}`;
  if (shows) return note(words, "warn");
  say(`ticket.${broker.toLowerCase()}-partly`, words);
  return null;
}

const MAX_STRING_IDS = 200;

export function emptyCleared(): ClearedWatermark {
  return { maxId: 0, ids: [] };
}

export function loadCleared(key: string): ClearedWatermark {
  try {
    if (typeof localStorage === "undefined") return emptyCleared();
    const raw = localStorage.getItem(key);
    if (!raw) return emptyCleared();
    const parsed = JSON.parse(raw) as Partial<ClearedWatermark> | null;
    if (!parsed || typeof parsed !== "object") return emptyCleared();
    const maxId = typeof parsed.maxId === "number" && Number.isFinite(parsed.maxId) && parsed.maxId > 0 ? parsed.maxId : 0;
    const ids = Array.isArray(parsed.ids) ? parsed.ids.filter((x): x is string => typeof x === "string" && x.length > 0).slice(-MAX_STRING_IDS) : [];
    return { maxId, ids };
  } catch {
    return emptyCleared();
  }
}

export function saveCleared(key: string, wm: ClearedWatermark): void {
  try {
    if (typeof localStorage === "undefined") return;
    const clean: ClearedWatermark = {
      maxId: typeof wm.maxId === "number" && Number.isFinite(wm.maxId) && wm.maxId > 0 ? wm.maxId : 0,
      ids: Array.isArray(wm.ids) ? wm.ids.filter((x): x is string => typeof x === "string" && x.length > 0).slice(-MAX_STRING_IDS) : [],
    };
    localStorage.setItem(key, JSON.stringify(clean));
  } catch {
  }
}

export function isClearedId(rawId: unknown, wm?: ClearedWatermark | null): boolean {
  if (!wm) return false;
  const text = String(rawId ?? "").trim();
  if (!text) return false;
  const n = Number(text);
  if (Number.isFinite(n) && n > 0 && /^\d+$/.test(text)) {
    return n <= wm.maxId;
  }
  return wm.ids.includes(text);
}

export function markClearedIds(key: string, rawIds: unknown[]): ClearedWatermark {
  const cur = loadCleared(key);
  let maxId = cur.maxId;
  const idSet = new Set(cur.ids);
  for (const raw of rawIds) {
    const text = String(raw ?? "").trim();
    if (!text) continue;
    const n = Number(text);
    if (Number.isFinite(n) && n > 0 && /^\d+$/.test(text)) {
      if (n > maxId) maxId = n;
    } else {
      idSet.add(text);
    }
  }
  const next: ClearedWatermark = {
    maxId,
    ids: [...idSet].slice(-MAX_STRING_IDS),
  };
  saveCleared(key, next);
  return next;
}
