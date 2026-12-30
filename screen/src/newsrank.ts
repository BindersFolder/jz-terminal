import { getMySymbols, getScannerSymbols, type LiveNewsItem } from "./newsstream";
import { whereIs } from "./picks";
import { lastLinkSymbol, STOCK_LINKS } from "./windows";

/** What a headline is to its reader: it stands out, it is a bit brighter, or it is one of the rest. It hides none and reaches no order. */
export type Rank = "hot" | "warm" | "rest";

const KEY = "news.taste.v1";
const DAY = 86_400_000;
/** A stock opened counts for this many days, less each day. */
const FADES = 14;
/** Before this many of a kind have come by, nothing is said of it. */
const ENOUGH = 20;
const KEPT = 300;

interface Taste {
  /** The last time a headline of the stock was opened, and how often. */
  stocks: Record<string, [n: number, at: number]>;
  kinds: Record<string, [opened: number, seen: number]>;
}

function taste(): Taste {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (v && typeof v.stocks === "object" && typeof v.kinds === "object" && v.stocks && v.kinds) return v;
  } catch {
    // kept in this browser only
  }
  return { stocks: {}, kinds: {} };
}

function keep(t: Taste) {
  const newest = Object.entries(t.stocks).sort((a, b) => b[1][1] - a[1][1]).slice(0, KEPT);
  try {
    localStorage.setItem(KEY, JSON.stringify({ stocks: Object.fromEntries(newest), kinds: t.kinds }));
  } catch {
    // kept in this browser only
  }
}

export const kindOf = (i: LiveNewsItem): string => i.breaking?.kind || (i.release ? "RELEASE" : (i.topics[0] ?? "OTHER"));

export function sawHeadline(i: LiveNewsItem) {
  const t = taste();
  const k = (t.kinds[kindOf(i)] ??= [0, 0]);
  k[1]++;
  keep(t);
}

export function openedHeadline(i: LiveNewsItem, now = Date.now()) {
  const t = taste();
  (t.kinds[kindOf(i)] ??= [0, 0])[0]++;
  if (i.card) t.stocks[i.card] = [(t.stocks[i.card]?.[0] ?? 0) + 1, now];
  keep(t);
}

export function newsScore(i: LiveNewsItem, price: number | null = null, now = Date.now()): number {
  const s = i.card ?? "";
  if (!s) return 0;
  const t = taste();
  const shown = STOCK_LINKS.some((l) => lastLinkSymbol(l) === s);
  const listed = whereIs(s) !== null;
  let n = 0;
  if (shown) n += 4;
  if (listed) n += 3;
  if (i.breaking?.why === "five") n += 4;
  else if (i.breaking?.why === "list") n += 3;
  else if (getScannerSymbols().includes(s)) n += 2;
  // One that is only held is a swing: nothing for it here.
  else if (i.breaking?.why !== "held" && getMySymbols().includes(s)) n += 1;
  if (price !== null && price >= 2 && price <= 20) n += 1;
  const own = t.stocks[s];
  if (own) n += Math.min(2, own[0]) * Math.max(0, 1 - (now - own[1]) / (FADES * DAY));
  const kind = t.kinds[kindOf(i)];
  if (kind && kind[1] >= ENOUGH) n += kind[0] / kind[1] >= 0.1 ? 1 : kind[0] / kind[1] < 0.02 ? -1 : 0;
  return n;
}

export const rankOf = (score: number): Rank => (score >= 4 ? "hot" : score >= 2 ? "warm" : "rest");
