import { errorOf, get, post, type Reply, type ViewOf } from "./api";
import type { Proof } from "./keys";

/** Stops and targets the server watches for stocks at a broker. Prices, sizes and values are decimals in text. */
export type ExitBroker = ViewOf["broker"];
export type ExitMode = "paper" | "live";
/** Where a stop is or would be: one broker's paper or LIVE, and which of its accounts where a login has several. */
export interface ExitPlace {
  broker: ExitBroker;
  mode: ExitMode;
  account?: string;
  /** The account in words, for a place picked from several. */
  name?: string;
}
export const brokerWord = (b: ExitBroker) => (b === "alpaca" ? "Alpaca" : "Webull");
export type StopKind = "pct" | "dollars" | "price" | "trail_pct" | "trail_dollars";
export type TargetKind = "pct" | "dollars" | "price";
export type ExitWhich = "stop" | "target";

export interface ExitPlan {
  stop: { kind: StopKind; value: string } | null;
  target: { kind: TargetKind; value: string } | null;
  sale: "market" | "no_lower";
  no_lower: string | null;
  floor_pct: number;
}

/** What a Preview says of its plan; on: false starts nothing. */
export interface ExitSaid {
  on: boolean;
  stop_about: string | null;
  target_about: string | null;
  floor: string | null;
  joins: number | null;
  words: string[];
}

export type ExitStatus = "waiting" | "on" | "selling" | "needs_you" | "sold" | "ended";

/** A row as the server sends it. */
export interface SentRow {
  id: number;
  mode: ExitMode;
  /** The account it is in, from a broker whose login has several. */
  account?: string;
  symbol: string;
  status: ExitStatus;
  /** Raised by every change: a change names the one it was made from. */
  version: number;
  qty: string;
  entry: string | null;
  stop: { kind: StopKind; value: string; price: string } | null;
  target: { kind: TargetKind; value: string; price: string } | null;
  sale: "market" | "no_lower";
  no_lower: string | null;
  floor: string | null;
  /** The after-hours percent as set, from a server that sends it. */
  floor_pct?: number;
  watch: "yes" | "closed" | "not_checked" | "halted";
  watch_words: string;
  checked_at: string | null;
  bid: string | null;
  src: string | null;
  selling: { kind: ExitWhich; qty: string; price: string | null } | null;
  words: string;
  since: string;
}

/** A row and whose it is: two brokers' rows may have the same number, so each is asked of its own. */
export interface ExitRow extends SentRow {
  broker: ExitBroker;
}

export interface ExitMoved {
  moved: boolean;
  why?: "version" | "would_sell" | "no_price" | "selling" | "ended";
  words?: string;
  exit: ExitRow;
}

/** An answer, or why there is none; unsure: it may have been done all the same. */
export type Got<T> = { ok: true; data: T } | { ok: false; why: string; unsure?: true };

const got = <T>(r: Reply<T>): Got<T> => {
  const why = errorOf(r);
  if (why !== null) return { ok: false, why, ...(r.status >= 400 && r.status < 500 ? {} : { unsure: true as const }) };
  return r.unreadable || !r.data ? { ok: false, why: "The answer could not be read", unsure: true } : { ok: true, data: r.data };
};

/** A reason with more said after it: the server's own words end in a full stop, the rest do not. */
export const bare = (why: string) => why.trim().replace(/\.$/, "");

/** An answer waited for this long: later than that, it is not known. */
export function within<T>(p: Promise<Got<T>>, ms = 15_000): Promise<Got<T>> {
  let t: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<Got<T>>((done) => {
    t = setTimeout(() => done({ ok: false, why: `No answer in ${Math.round(ms / 1000)} seconds`, unsure: true }), ms);
  });
  return Promise.race([p, late]).finally(() => clearTimeout(t));
}

/**
 * The server's words while a stop is under its price on one trade only: one never sells, a second does.
 * The row has no field for it, so they are known by what they say: "Only one trade at 9.70, under your
 * stop. Waiting for a second."
 */
export function secondTrade(r: ExitRow): string | null {
  if (r.status !== "on" || r.watch !== "yes") return null;
  for (const text of [r.watch_words, r.words]) {
    if (typeof text !== "string" || !/\b(?:one|second) trade\b/i.test(text)) continue;
    const says = text.split(/(?<=[.!?])\s+/).filter((s) => /\b(?:one|second) trade\b|\bwait\w*\b.*\bsecond\b/i.test(s));
    if (says.some((s) => /\bwait/i.test(s))) return says.join(" ");
  }
  return null;
}

/**
 * Why a stop or target that was reached has not sold, in short, and which of the two; null when none has.
 * The row has no field for it: it stays "on" and says so in its words ("ABCD is 17.10, under your floor
 * of 17.64. Not sold.").
 */
export function unsold(r: ExitRow): { which: ExitWhich; why: string } | null {
  if (r.status !== "on" || r.watch !== "yes" || typeof r.words !== "string") return null;
  const why = /\bunder your floor\b/i.test(r.words)
    ? "under your floor"
    : /\bno fresh price\b.*\bnothing was sent\b/i.test(r.words)
      ? "no fresh price"
      : /\bpart of a share\b/i.test(r.words)
        ? "part of a share"
        : /\bnothing is free to sell\b/i.test(r.words)
          ? "no shares are free"
          : null;
  if (why === null) return null;
  const [bid, target] = [Number(r.bid), Number(r.target?.price)];
  return { which: !r.stop || (bid > 0 && target > 0 && bid >= target) ? "target" : "stop", why };
}

/** When a closed market is watched again, from the server's own words. */
export function reopens(words: string): string | null {
  const m = /\b(?:again|until|for|opens)\s+(?:on\s+|at\s+)?((?:tomorrow\s+)?(?:(?:mon|tue|wed|thu|fri|sat|sun)[a-z]*,?\s+)?(?:\d{1,2}\s+[a-z]{3,9}\s+)?(?:at\s+)?\d{1,2}(?::\d\d)?\s?[ap]m\b)/i.exec(words);
  return m ? m[1] : null;
}

/** The shares a row is about now: those of its open sale while it sells; null where it covers none yet. */
export function rowQty(r: ExitRow): string | null {
  const q = r.status === "selling" ? (r.selling?.qty ?? r.qty) : r.qty;
  return Number(q) > 0 ? q : null;
}

/** Shared by every broker's tickets. */
const SETUP = "/api/setup/exit-preset";
const exitsAt = (b: ExitBroker) => `/api/${b}/exits`;
const liveAt = (b: ExitBroker) => `/api/${b}/live/exits`;

export const isOpen = (r: SentRow) => r.status !== "sold" && r.status !== "ended";

const isObj = (x: unknown): x is Record<string, unknown> => !!x && typeof x === "object" && !Array.isArray(x);
/** Whose a row is, set as it is read; what is no row stays as it came. */
export const ofBroker = (row: SentRow & { broker?: ExitBroker }, broker: ExitBroker): ExitRow => (isObj(row) && row.broker !== broker ? { ...row, broker } : (row as ExitRow));
/** The same in an answer: its one row, and each of its lists. */
function theirs<T>(g: Got<any>, broker: ExitBroker): Got<T> {
  if (!g.ok) return g;
  const d = { ...g.data };
  if (isObj(d.exit)) d.exit = ofBroker(d.exit as unknown as SentRow, broker);
  for (const k of ["open", "left"]) if (Array.isArray(d[k])) d[k] = d[k].map((r: SentRow) => ofBroker(r, broker));
  return { ok: true, data: d };
}

export const readPreset = async () => got(await get<{ plan: ExitPlan | null; saved_at: string | null }>(SETUP));
export const savePreset = async (plan: ExitPlan | null) => got(await post<{ plan: ExitPlan | null; saved_at: string | null }>(SETUP, { plan }));

export const previewExit = async (at: ExitPlace, symbol: string, plan: ExitPlan) =>
  got(await post<{ ref: string; exit: ExitSaid; qty: string; words: string[] }>(`${exitsAt(at.broker)}/preview`, { mode: at.mode, ...(at.account ? { account: at.account } : {}), symbol, plan }));
export const startExit = async (broker: ExitBroker, ref: string) => theirs<{ exit: ExitRow }>(got(await post(`${exitsAt(broker)}/start`, { ref })), broker);
/** A change of a row goes to its own broker, by the row itself. */
const change = async <T>(r: ExitRow, what: string, more: object = {}) => theirs<T>(got(await post(`${exitsAt(r.broker)}/${what}`, { id: r.id, version: r.version, ...more })), r.broker);
export const moveExit = (r: ExitRow, which: ExitWhich, price: string) => change<ExitMoved>(r, "move", { which, price });
export const sellNow = (r: ExitRow) => change<{ exit: ExitRow }>(r, "sell-now");
export const removeExit = (r: ExitRow, which: ExitWhich | "both") => change<{ exit: ExitRow }>(r, "remove", { which });
export const resumeExit = (r: ExitRow) => change<{ exit: ExitRow }>(r, "resume");
export const offAllExits = async (broker: ExitBroker, mode: ExitMode, ids: number[]) => theirs<{ ended: number[]; left: ExitRow[] }>(got(await post(`${exitsAt(broker)}/off-all`, { mode, ids })), broker);

type LiveExits = { on: boolean; open: ExitRow[] };
export const readLiveExits = async (broker: ExitBroker) => theirs<LiveExits>(got(await get(liveAt(broker))), broker);
export const liveExitsOn = async (broker: ExitBroker, proof: Proof) => theirs<LiveExits>(got(await post(liveAt(broker), { on: true, confirm: true, ...proof })), broker);
/** Off ends exactly the stops named. */
export const liveExitsOff = async (broker: ExitBroker, ids: number[]) => theirs<LiveExits>(got(await post(liveAt(broker), { on: false, ids })), broker);
