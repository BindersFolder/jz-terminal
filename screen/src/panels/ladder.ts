import { h } from "../ui";
import type { BookLevel } from "./level2";

/** One price of the ladder, with all venues' shares there added up. */
export interface Rung {
  price: number;
  bid: number;
  ask: number;
}

/** Rows shown on each side of the spread. */
export const RUNGS = 20;
/** A spread wider than this many steps is one empty row, not a row for each step. */
const GAP_MAX = 6;

/** Prices in whole steps, so 407.1 + 0.01 is never 407.11000000000001. */
const per = (price: number) => (price < 1 ? 10_000 : 100);

function added(levels: BookLevel[], unit: number): Map<number, number> {
  const out = new Map<number, number>();
  for (const l of levels) {
    if (!(l.price > 0) || !(l.size > 0)) continue;
    const k = Math.round(l.price * unit);
    out.set(k, (out.get(k) ?? 0) + l.size);
  }
  return out;
}

/** The book by price, highest first. Null stands for a wide spread. A price without orders between two others is a row too. */
export function ladderRungs(bids: BookLevel[], asks: BookLevel[], each = RUNGS): (Rung | null)[] {
  const first = Math.max(0, ...bids.map((b) => b.price)) || Math.min(...asks.map((a) => a.price));
  if (!Number.isFinite(first) || first <= 0) return [];
  const unit = per(first);
  const b = added(bids, unit);
  const a = added(asks, unit);
  const bestBid = b.size ? Math.max(...b.keys()) : null;
  const bestAsk = a.size ? Math.min(...a.keys()) : null;
  const lowest = b.size ? Math.min(...b.keys()) : Infinity;
  const highest = a.size ? Math.max(...a.keys()) : -Infinity;
  const rung = (k: number): Rung => ({ price: k / unit, bid: b.get(k) ?? 0, ask: a.get(k) ?? 0 });
  const out: (Rung | null)[] = [];
  // A crossed or locked book has both sides on the same rows.
  const crossed = bestBid !== null && bestAsk !== null && bestBid >= bestAsk;
  const top = crossed ? Math.max(bestBid!, bestAsk!) : bestAsk;
  if (top !== null) for (let k = Math.min(highest, top + each - 1); k >= top; k--) out.push(rung(k));
  if (crossed) for (let k = top! - 1; k > bestBid!; k--) out.push(rung(k));
  else if (bestBid !== null && bestAsk !== null) {
    if (bestAsk - bestBid - 1 > GAP_MAX) out.push(null);
    else for (let k = bestAsk - 1; k > bestBid; k--) out.push(rung(k));
  }
  if (bestBid !== null) for (let k = crossed ? top! - 1 : bestBid; k >= Math.max(lowest, bestBid - each + 1); k--) out.push(rung(k));
  return out;
}

/** Where a ladder stands between two updates: its prices keep their place, and the market moves through them. */
export interface LadderView {
  unit: number;
  /** The highest price shown, in steps. */
  top: number;
  rows: number;
  last: number | null;
  way: "up" | "down" | null;
  sizes: Map<number, [bid: number, ask: number]>;
}
export const newLadder = (): LadderView => ({ unit: 0, top: 0, rows: 0, last: null, way: null, sizes: new Map() });

/** The market this near an end brings the ladder back to its middle. */
const EDGE = 4;
export const LADDER_ROWS = 28;

/** The same prices as before while the market is among them. `hold`: a pointer is on it, so it moves only once the market has left it. Null: the spread is too wide for this. */
export function steadyRungs(bids: BookLevel[], asks: BookLevel[], view: LadderView, rows = LADDER_ROWS, hold = false): Rung[] | null {
  if (!bids.length || !asks.length) return null;
  const unit = per(Math.max(...bids.map((b) => b.price)));
  const b = added(bids, unit);
  const a = added(asks, unit);
  if (!b.size || !a.size) return null;
  const bid = Math.max(...b.keys());
  const ask = Math.min(...a.keys());
  if (Math.abs(ask - bid) > rows - 2 * EDGE - 2) return null;
  const low = Math.min(bid, ask);
  const high = Math.max(bid, ask);
  const edge = hold ? 0 : EDGE;
  if (view.unit !== unit || view.rows !== rows || high > view.top - edge || low < view.top - rows + 1 + edge) {
    view.unit = unit;
    view.rows = rows;
    view.top = Math.round((low + high) / 2) + Math.floor(rows / 2);
  }
  return Array.from({ length: rows }, (_, n) => view.top - n)
    .filter((k) => k > 0)
    .map((k) => ({ price: k / unit, bid: b.get(k) ?? 0, ask: a.get(k) ?? 0 }));
}

const words = (n: number) => (n ? Math.round(n).toLocaleString("en-US") : "");

/** Buyers left, prices in the middle, sellers right. A click on a price puts it in the ticket and sends nothing. */
export function ladderTable(
  bids: BookLevel[],
  asks: BookLevel[],
  last: number | null,
  px: (v: number) => string,
  pick: (price: number, side: "bid" | "ask") => void,
  view: LadderView = newLadder(),
  rows = LADDER_ROWS,
  hold = false,
): HTMLElement {
  const before = view.sizes;
  const rungs: (Rung | null)[] = steadyRungs(bids, asks, view, rows, hold) ?? ladderRungs(bids, asks, Math.ceil(rows / 2));
  if (last !== null) {
    if (view.last !== null && last !== view.last) view.way = last > view.last ? "up" : "down";
    view.last = last;
  }
  const key = (price: number) => Math.round(price * 10_000);
  view.sizes = new Map(rungs.flatMap((r) => (r ? [[key(r.price), [r.bid, r.ask]] as [number, [number, number]]] : [])));
  const moved = (r: Rung, at: 0 | 1) => {
    const was = before.get(key(r.price));
    return !!was && was[at] !== (at ? r.ask : r.bid);
  };
  const most = Math.max(1, ...rungs.map((r) => (r ? Math.max(r.bid, r.ask) : 0)));
  const at = last === null ? null : px(last);
  const side = (n: number, cls: "bid" | "ask", changed: boolean) =>
    h(
      "td",
      { class: `lad-${cls}${changed ? " is-new" : ""}` },
      n ? h("span", { class: "lad-bar", style: `width:${Math.round((n / most) * 100)}%`, "aria-hidden": "true" }) : null,
      h("span", { class: "lad-n" }, words(n)),
    );
  return h(
    "table",
    { class: "lad", "aria-label": "Price ladder" },
    h("thead", {}, h("tr", {}, h("th", {}, "Bid"), h("th", {}, "Price"), h("th", {}, "Ask"))),
    h(
      "tbody",
      {},
      ...rungs.map((r) =>
        r === null
          ? h("tr", { class: "lad-gap", "aria-hidden": "true" }, h("td", { colspan: "3" }))
          : h(
              "tr",
              { class: px(r.price) === at ? `is-last${view.way ? ` is-${view.way}` : ""}` : null },
              side(r.bid, "bid", moved(r, 0)),
              h("td", { class: "lad-px" }, h("button", { type: "button", class: "l2-px-btn", title: `Set limit to ${px(r.price)}`, onclick: () => pick(r.price, r.ask ? "ask" : "bid") }, px(r.price))),
              side(r.ask, "ask", moved(r, 1)),
            ),
      ),
    ),
  );
}
