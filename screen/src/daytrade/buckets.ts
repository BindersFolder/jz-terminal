import { getWithin, ViewFeed, readAtOf, FRESH_MS, READ_MS } from "../api";
import { switchAnswer, switchRead } from "../orderreq";
import { UNREADABLE_ACCOUNT, type SizeUnit } from "../pages/alpacaticket";
import { webullName } from "../webullname";

export type BucketId = "alpaca-paper" | "alpaca-live" | "webull-paper" | "webull-live";
export type Broker = "alpaca" | "webull";
export type OrderType = "limit" | "market";

export interface Bucket {
  id: BucketId;
  name: string;
  broker: Broker;
  live: boolean;
  /** The ticket's own routes: preview, arm, send, cancel. */
  api: string;
  view: string;
  switchPath: string;
  /** Where the ticket's own page lists this account's orders. */
  page: string;
  /** What that ticket takes, in the order its buttons stand: the same in every account. */
  units: SizeUnit[];
  /** The one a tile starts on in this account. */
  starts: SizeUnit;
  types: OrderType[];
  sessions: boolean;
  /** The query word its view takes for a sub-account. */
  accountParam: string | null;
}

export const BUCKETS: Bucket[] = [
  { id: "alpaca-paper", name: "Alpaca paper", broker: "alpaca", live: false, api: "/api/alpaca", view: "/api/alpaca/ticket", switchPath: "/api/alpaca/trading", page: "/ticket?broker=alpaca", units: ["shares", "dollars", "percent"], starts: "shares", types: ["limit", "market"], sessions: true, accountParam: null },
  { id: "alpaca-live", name: "Alpaca LIVE", broker: "alpaca", live: true, api: "/api/alpaca/live", view: "/api/alpaca/live/ticket", switchPath: "/api/alpaca/live/trading", page: "/ticket?broker=alpaca", units: ["shares", "dollars", "percent"], starts: "dollars", types: ["limit", "market"], sessions: true, accountParam: null },
  { id: "webull-paper", name: "Webull paper", broker: "webull", live: false, api: "/api/webull", view: "/api/webull/ticket", switchPath: "/api/webull/trading", page: "/ticket?broker=webull", units: ["shares", "dollars", "percent"], starts: "shares", types: ["limit", "market"], sessions: true, accountParam: "account_id" },
  { id: "webull-live", name: "Webull LIVE", broker: "webull", live: true, api: "/api/webull/live", view: "/api/webull/live/ticket", switchPath: "/api/webull/live/trading", page: "/ticket?broker=webull", units: ["shares", "dollars", "percent"], starts: "shares", types: ["limit", "market"], sessions: true, accountParam: "account_id" },
];

export const bucketOf = (id: string | null | undefined): Bucket | null => BUCKETS.find((b) => b.id === id) ?? null;

export const UNIT_WORD: Record<SizeUnit, string> = { shares: "Shares", dollars: "$", percent: "%" };

export const UNIT_SAYS: Record<SizeUnit, string> = {
  shares: "Size in shares",
  dollars: "Size in dollars",
  percent: "BUY: % of buying power. SELL: % of the shares free to sell. The exact size shows in the Preview.",
};

/** The whole shares a dollar amount comes to at a price, rounded down; null without both. */
export function sharesFor(dollars: string, price: number): number | null {
  const cents = /^\d{1,9}(\.\d{1,2})?$/.test(dollars.trim()) ? Math.round(Number(dollars) * 100) : 0;
  const px = Number.isFinite(price) ? Math.round(price * 10_000) : 0;
  return cents > 0 && px > 0 ? Math.floor((cents * 100) / px) : null;
}

/** The buckets whose ticket is switched on, each read once; unread: those whose switch could not be read; sure is false when any could not. Each switch read is told the moment it comes. */
export async function openBuckets(): Promise<{ open: BucketId[]; sure: boolean; unread: BucketId[] }> {
  const on = await Promise.all(
    BUCKETS.map((b) =>
      getWithin(b.switchPath, READ_MS).then((r) => {
        const s = switchAnswer(r);
        switchRead(b.broker, b.live, s);
        return s;
      }),
    ),
  );
  return {
    open: BUCKETS.filter((_, i) => on[i] === true).map((b) => b.id),
    sure: on.every((x) => x !== null),
    unread: BUCKETS.filter((_, i) => on[i] === null).map((b) => b.id),
  };
}

export const VIEW_MS = 10_000;
export { FRESH_MS, readAtOf };

/** at: when the view given was heard here, in ms; null with none. */
type Heard = (v: any, err: string | null, at: number | null) => void;
interface Reader {
  url: string;
  b: Bucket;
  account: string;
  fns: Set<Heard>;
  timer: ReturnType<typeof setInterval> | null;
  feed: ViewFeed;
}
const readers = new Map<string, Reader>();
/** The last read of each account that named it: kept while the page is open, so a tile made again still has it. read_at: the ticket's own time, or null; heard: when it came here. */
const goods = new Map<string, { v: any; at: number | null; heard: number }>();

export function viewUrl(b: Bucket, account: string): string {
  return account && b.accountParam ? `${b.view}?${b.accountParam}=${encodeURIComponent(account)}` : b.view;
}

/** A page opened anew starts with no last reads. */
export const forgetReads = () => goods.clear();

/** The last read that named this account, if one came while the page was open. */
export const lastGoodOf = (b: Bucket, account: string): any => goods.get(viewUrl(b, account))?.v ?? null;
/** When that read was made: the ticket's read_at (read) or, with none, when it came here (heard); null with no read. */
export function lastGoodAt(b: Bucket, account: string): { at: number; read: boolean } | null {
  const g = goods.get(viewUrl(b, account));
  if (!g) return null;
  return g.at !== null ? { at: g.at, read: true } : { at: g.heard, read: false };
}

/** A view to act on: on, its positions fresh, and (Webull) its balance read. */
export function actable(b: Bucket, v: any): boolean {
  return !!v && v.on === true && v.positions_fresh === true && (b.broker !== "webull" || typeof v.account?.buying_power === "number");
}

/** Heard from a feed: a good view replaces the kept last read; a view that says its ticket is off is a switch read as off, told to every owner at that ticket and mode. */
function heardFrom(r: Reader) {
  const f = r.feed;
  if (readers.get(r.url) !== r) return;
  if (f.err === null && f.view) {
    if (resolvedOf(r.b, f.view, r.account) !== null) goods.set(r.url, { v: f.view, at: readAtOf(f.view), heard: f.at ?? Date.now() });
    if (f.view.on === false) switchRead(r.b.broker, r.b.live, false);
  }
  for (const fn of [...r.fns]) fn(f.view, f.err, f.at);
}

/** One read every 10 seconds per account, shared by every tile that shows it; one read at a time, each within its deadline. */
export function follow(b: Bucket, account: string, fn: Heard): () => void {
  const url = viewUrl(b, account);
  let r = readers.get(url);
  if (!r) {
    const made: Reader = { url, b, account, fns: new Set(), timer: null, feed: null as unknown as ViewFeed };
    made.feed = new ViewFeed({ broker: b.broker, live: b.live }, () => url, () => heardFrom(made));
    // The rows kept from an earlier feed of this account are newer than anything its first answers may bring back.
    made.feed.floor(goods.get(url)?.v);
    readers.set(url, made);
    r = made;
  }
  const me = r;
  me.fns.add(fn);
  if (me.feed.view || me.feed.err) fn(me.feed.view, me.feed.err, me.feed.at);
  if (!me.timer) {
    me.timer = setInterval(() => void me.feed.read(), VIEW_MS);
    void me.feed.read();
  }
  return () => {
    me.fns.delete(fn);
    if (me.fns.size) return;
    if (me.timer) clearInterval(me.timer);
    me.feed.stop();
    readers.delete(url);
  };
}

export function readNow(b: Bucket, account: string) {
  void readers.get(viewUrl(b, account))?.feed.read();
}

/** The read of this account gives the right to act now: whole, on, newer than the last one taken, within FRESH_MS of its broker read, and its switch not lost since. */
export const freshOf = (b: Bucket, account: string): boolean => !!readers.get(viewUrl(b, account))?.feed.fresh;

/** Monotonic freshness lapse count for this account's feed (-1 when not followed). */
export const lapsesOf = (b: Bucket, account: string): number => readers.get(viewUrl(b, account))?.feed.freshLapses ?? -1;

/** The last read of this account, read whole and not failed since, still offers a Cancel of this order. */
export function cancelOffered(b: Bucket, account: string, id: string): boolean {
  const f = readers.get(viewUrl(b, account))?.feed;
  if (!f || f.err !== null || !f.view || !Array.isArray(f.view.orders)) return false;
  return f.view.orders.some((o: any) => String(o.id) === id && (o.working === true || (b.broker === "webull" && b.live && o.status === "unclear")));
}

/** A switch at this ticket and mode was read as off or not read: no read of it gives the right to act until one asked after now comes back whole. */
export function switchLost(broker: Broker, live: boolean) {
  for (const r of readers.values()) if (r.b.broker === broker && r.b.live === live) r.feed.revoke();
}

export interface Held {
  qty: number;
  free: number;
  /** The free quantity as the ticket wrote it, so no digit is lost or rounded up. */
  freeText: string;
  avg: number | null;
  price: number | null;
  src: string;
}

export interface Working {
  id: string;
  side: "buy" | "sell";
  price: number | null;
  words: string;
  src: string;
  /** Sending or unclear: it may be at the broker; the ticket's own state. */
  pending: string | null;
  /** Offered a Cancel exactly where the ticket page offers one. */
  cancel: boolean;
  /** The account read now is the one it was opened in (this); its kept key is not the one read now (other: the service started again since, or another account); or none was kept with it (unknown: an Alpaca exit or an older row). */
  acct: "this" | "other" | "unknown";
}

/** Alpaca keeps the key of the account an opening order was checked in; the view's key is the account read now, under keys made since the service last started. */
function rowAcct(b: Bucket, v: any, o: any): Working["acct"] {
  if (b.broker !== "alpaca") return "this";
  const key = typeof o.account_key === "string" && o.account_key ? o.account_key : null;
  if (key === null) return "unknown";
  return key === v?.account?.key ? "this" : "other";
}

const n = (x: unknown): number | null => {
  const v = typeof x === "string" ? Number(x) : typeof x === "number" ? x : NaN;
  return Number.isFinite(v) ? v : null;
};

export function heldOf(_b: Bucket, v: any, symbol: string): Held | null {
  if (!v || !symbol) return null;
  const p = ((Array.isArray(v.positions) ? v.positions : []) as any[]).find((x) => String(x.symbol ?? "").toUpperCase() === symbol);
  const qty = n(p?.qty) ?? 0;
  if (!p || !(qty > 0)) return null;
  const free = n(p.free) ?? 0;
  return { qty, free, freeText: typeof p.free === "string" && free > 0 ? p.free.trim() : String(free), avg: n(p.avg_cost), price: n(p.current_price), src: String(p.src ?? "") };
}

const PENDING = ["sending", "unclear"];

/** The tile's own account's orders for the symbol: working ones, and sending or unclear ones with their state; null account: none. */
export function workingOf(b: Bucket, v: any, symbol: string, account: string | null): Working[] {
  if (!v || !symbol || account === null) return [];
  return ((Array.isArray(v.orders) ? v.orders : []) as any[])
    .filter((o) => (o.working || PENDING.includes(o.status)) && String(o.symbol ?? "").toUpperCase() === symbol)
    .filter((o) => b.broker !== "webull" || String(o.account_id ?? "") === account)
    .map((o): Working => {
      const acct = rowAcct(b, v, o);
      return {
        id: String(o.id),
        side: String(o.side ?? "").toLowerCase() === "sell" ? "sell" : "buy",
        price: n(o.limit_price),
        words: String(o.words ?? ""),
        src: String(o.src ?? ""),
        pending: o.working ? null : acct === "other" && o.status === "unclear" ? UNREADABLE_ACCOUNT : String(o.state || o.status),
        cancel: o.status !== "sending" && (!!o.working || (b.broker === "webull" && b.live && o.status === "unclear")),
        acct,
      };
    });
}

export interface SubAccount {
  key: string;
  words: string;
}

/** The sub-accounts a ticket's view lists, when it lets one be picked. */
export function subAccounts(b: Bucket, v: any): { list: SubAccount[]; chosen: string; pick: boolean } {
  if (!v || b.broker !== "webull") return { list: [], chosen: "", pick: false };
  const list = ((Array.isArray(v.accounts) ? v.accounts : []) as any[]).map((a) => ({ key: String(a.account_id), words: webullName(v, a.account_id) }));
  return { list, chosen: String(v.account?.account_id ?? ""), pick: !!v.picker };
}

/** The account the view was read for, when it is the one asked for; else null (not read yet, not read now, or another). Alpaca's is its mode's one account, named by the key the ticket gives it. */
export function resolvedOf(b: Bucket, v: any, asked: string): string | null {
  if (!v || typeof v !== "object" || !v.account || typeof v.account !== "object") return null;
  if (b.broker === "alpaca") return typeof v.account.key === "string" && v.account.key.trim() ? v.account.key.trim() : null;
  const id = String(v.account.account_id ?? "");
  if (!id || (asked && id !== asked)) return null;
  return id;
}

/** The shown account, as the ticket's own banner names it. */
export function maskedOf(v: any): string {
  return String(v?.account?.masked ?? v?.account?.label ?? "");
}
