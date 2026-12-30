import { get, post, errorOf } from "./api";

/** Which brokers and accounts the screen hides, and how the top bar's chips are drawn. Display only. */
export interface Shown {
  brokers: string[];
  accounts: string[];
  fields_off: string[];
  fields_by: Record<string, string[]>;
  order: string[];
  chips_off: string[];
}

export const CHIP_FIELDS = ["bp", "open", "day", "positions", "working"] as const;
export type ChipField = (typeof CHIP_FIELDS)[number];
export const FIELD_WORDS: Record<ChipField, string> = {
  bp: "Buying power",
  open: "Open P&L",
  day: "Day P&L",
  positions: "Positions",
  working: "Working orders",
};
export const BROKERS = ["Alpaca", "Webull", "Moomoo", "Schwab", "Kalshi"];

const list = (x: unknown): string[] => (Array.isArray(x) ? x.filter((v): v is string => typeof v === "string") : []);

export function shownOf(x: any): Shown {
  const by: Record<string, string[]> = {};
  if (x?.fields_by && typeof x.fields_by === "object") for (const [k, v] of Object.entries(x.fields_by)) by[k] = list(v);
  return { brokers: list(x?.brokers), accounts: list(x?.accounts), fields_off: list(x?.fields_off), fields_by: by, order: list(x?.order), chips_off: list(x?.chips_off) };
}

let now: Shown = shownOf(null);
let known = false;
const fns = new Set<(s: Shown) => void>();

export const shownNow = (): Shown => now;

/** A newer answer of the program's: every picker and chip listening draws again. */
export function setShown(x: any) {
  const next = shownOf(x);
  const same = known && JSON.stringify(next) === JSON.stringify(now);
  now = next;
  known = true;
  if (!same) for (const f of [...fns]) f(now);
}

export function onShown(f: (s: Shown) => void): () => void {
  fns.add(f);
  return () => fns.delete(f);
}

let asking: Promise<void> | null = null;
/** Read once where nothing has told it yet; never waits on a ticket. */
export function loadShown(): Promise<void> {
  if (known) return Promise.resolve();
  asking ??= get("/api/setup/accounts-shown")
    .then((r) => {
      if (!errorOf(r) && r.data?.shown) setShown(r.data.shown);
    })
    .finally(() => (asking = null));
  return asking;
}

export function hides(s: Shown, broker: string, key: string): boolean {
  return s.brokers.includes(broker) || s.accounts.includes(key);
}

/** Every account a broker has here is hidden, or the broker is. */
export function brokerGone(s: Shown, broker: string, accts: { key: string; broker: string }[] | null): boolean {
  if (s.brokers.includes(broker)) return true;
  const own = (accts ?? []).filter((a) => a.broker === broker);
  return own.length > 0 && own.every((a) => s.accounts.includes(a.key));
}

/** Hides these accounts as Setup's switch does. What is wrong, or null once saved. */
export async function hideAccounts(keys: string[]): Promise<string | null> {
  const r = await get("/api/setup/accounts-shown");
  const e = errorOf(r);
  if (e) return e;
  const s = shownOf(r.data?.shown);
  const w = await post("/api/setup/accounts-shown", { ...s, accounts: [...new Set([...s.accounts, ...keys])] });
  const no = errorOf(w);
  if (!no) setShown(w.data?.shown);
  return no;
}

export function chipFields(s: Shown, key: string): ChipField[] {
  const off = s.fields_by[key] ?? s.fields_off;
  return CHIP_FIELDS.filter((f) => !off.includes(f));
}

/** The chips' accounts: the shown ones whose chip is on, in the order kept, the rest in the strip's order. */
export function chipOrder<T extends { key: string; broker: string }>(s: Shown, accts: T[]): T[] {
  const on = accts.filter((a) => !hides(s, a.broker, a.key) && !s.chips_off.includes(a.key));
  const at = (k: string) => {
    const i = s.order.indexOf(k);
    return i < 0 ? s.order.length : i;
  };
  return on.map((a, i) => ({ a, i })).sort((x, y) => at(x.a.key) - at(y.a.key) || x.i - y.i).map((x) => x.a);
}

/** The key the Accounts page and the strip give a Webull account. */
export const webullKey = (live: boolean, id: string) => `webull:${live ? "live" : "paper"}:${id}`;

/** The account a ticket's view was read for is hidden: its heading does not name it. */
export function viewHidden(broker: string, live: boolean, view: any): boolean {
  const a = view?.account;
  if (broker === "alpaca") return hides(now, "Alpaca", `alpaca:${live ? "live" : "paper"}`);
  if (broker === "webull") return hides(now, "Webull", webullKey(live, String(a?.account_id ?? "")));
  if (broker === "schwab") return hides(now, "Schwab", `schwab:${a?.key ?? ""}`);
  return false;
}
