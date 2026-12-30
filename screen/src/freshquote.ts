import { getWithin, errorOf, type Reply } from "./api";

/** A quote older than this, by Schwab's own time, is no price: nothing is priced or sized from it. */
export const QUOTE_FRESH_MS = 6000;

/** A quote to price and size from, and when it stops being one (this browser's clock); or why there is none, with the quote itself when it is only too old (shown, never priced from). */
export type Fresh = { q: any; until: number; problem?: undefined } | { problem: string; old?: any; age?: number };

/**
 * One answer of /api/schwab/quote, asked at `asked` (this browser's clock): a price only for the symbol asked, real-time by
 * Schwab's word, dated by Schwab, and younger than QUOTE_FRESH_MS counted from when it was asked, with its whole-second age
 * taken as a second more than said.
 */
export function freshOf(r: Reply, symbol: string, asked = Date.now()): Fresh {
  const bad = errorOf(r) ?? (r.unreadable ? "unreadable" : null);
  if (bad) return { problem: bad };
  const d = r.data;
  if (!d || typeof d !== "object" || Array.isArray(d)) return { problem: "not a quote" };
  if (d.problem) return { problem: String(d.problem) };
  if (String(d.symbol ?? "").toUpperCase() !== symbol) return { problem: "a quote for another symbol" };
  if (d.realtime !== true) return { problem: d.realtime === false ? "delayed by Schwab's word" : "not said to be real-time" };
  const age = d.age_s;
  if (typeof age !== "number" || !Number.isFinite(age) || age < -5) return { problem: "Schwab gave no time for it" };
  const until = asked + QUOTE_FRESH_MS - (Math.max(0, age) + 1) * 1000;
  if (until <= Date.now()) return { problem: `${Math.round(age)} s old`, old: d, age };
  return { q: d, until };
}

/**
 * A quote read for one caller, within ms: never another caller's read on its way. broker: whose ticket
 * asks. For Alpaca the server answers, where Schwab has no price young enough, with a newer one of
 * the sources a stop is watched by; those are no price for another broker's order.
 */
export async function readFresh(symbol: string, ms: number, broker?: string): Promise<Fresh> {
  const asked = Date.now();
  const r = await getWithin(`/api/schwab/quote?symbol=${encodeURIComponent(symbol)}${broker === "alpaca" ? "&for=alpaca" : ""}`, ms);
  return freshOf(r, symbol, asked);
}

/** Still a price now. */
export const priceNow = (f: Fresh | null): any => (f && f.problem === undefined && Date.now() < f.until ? f.q : null);

/** The quote of a read made at `at`: a price now, or, read a moment ago, one that had stood under a minute. */
export function quoteOfNow(f: Fresh | null, at: number): any {
  const now = priceNow(f);
  if (now || !f || f.problem === undefined) return now;
  return f.old && typeof f.age === "number" && f.age >= -5 && f.age <= 60 && Date.now() - at < 4000 ? f.old : null;
}

/** The side's own price in a quote: the ask for a BUY, the bid for a SELL; never the last trade, which a quote's time does not date. */
export function sidePrice(q: any, side: "buy" | "sell"): number | null {
  const v = Number(side === "buy" ? q?.ask : q?.bid);
  return Number.isFinite(v) && v > 0 ? v : null;
}

/** The overnight session's length: a quote older than this is another night's. */
const NIGHT_S = 8 * 3600;

/** Alpaca's overnight bid and ask for one stock, for when no other source trades then: the newest of tonight, however long ago a quiet stock's last changed. */
export async function readNightQuote(symbol: string, ms: number): Promise<Fresh> {
  const asked = Date.now();
  const r = await getWithin(`/api/alpaca/quotes?symbols=${encodeURIComponent(symbol)}&overnight=true`, ms);
  const bad = errorOf(r) ?? (r.unreadable ? "unreadable" : null);
  if (bad) return { problem: bad };
  const list: any[] = Array.isArray(r.data?.quotes) ? r.data.quotes : [];
  const row = list.find((x) => String(x?.symbol ?? "").toUpperCase() === symbol);
  if (!row) return { problem: "Alpaca gave no overnight quote" };
  // Its last trade can be from before tonight, and a quote's time says nothing of it.
  const { last: _last, price: _price, ...q } = row;
  const at = q.quote_time_ms;
  if (typeof at !== "number" || !Number.isFinite(at)) return { problem: "Alpaca gave no time for it" };
  const age = (asked - at) / 1000;
  if (age < -5) return { problem: "Alpaca gave no time for it" };
  if (age > NIGHT_S) return { problem: "Alpaca has no quote from tonight", old: q, age };
  return { q, until: asked + 60_000 };
}
