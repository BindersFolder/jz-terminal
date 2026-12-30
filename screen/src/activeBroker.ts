export type ActiveBroker = "webull" | "alpaca" | "schwab" | "ibkr" | "moomoo";

export interface BrokerMeta {
  id: ActiveBroker;
  name: string;
  label: string;
  canTrade: boolean;
  chartSource: "alpaca" | "webull" | "schwab" | "moomoo" | "ibkr";
}

export const ACTIVE_BROKERS: BrokerMeta[] = [
  { id: "webull", name: "WEBULL", label: "Webull", canTrade: true, chartSource: "webull" },
  { id: "alpaca", name: "ALPACA", label: "Alpaca", canTrade: true, chartSource: "alpaca" },
  { id: "schwab", name: "SCHWAB", label: "Schwab", canTrade: true, chartSource: "schwab" },
  { id: "ibkr", name: "IBKR", label: "IBKR", canTrade: true, chartSource: "ibkr" },
  { id: "moomoo", name: "MOOMOO", label: "Moomoo", canTrade: false, chartSource: "moomoo" },
];

export const ACTIVE_BROKER_KEY = "station.activeBroker";
export const LAST_TRADING_BROKER_KEY = "station.lastTradingBroker";
export const BROKER_ACCT_KEY = (b: ActiveBroker) => `station.activeAcct.${b}`;
export const BROKER_MODE_KEY = (b: "webull" | "alpaca") => `station.qt.mode.${b}`;
export const BROKER_EVENT = "station:broker";
export const ACTIVE_ACCT_EVENT = "station:active-account";
export const TRADE_PRICE_EVENT = "station:trade-price";
/** A clicked price. The ticket that hears it puts its answer in `results` before the dispatch returns. */
export interface TradePriceDetail {
  symbol?: string;
  price: number;
  side?: "bid" | "ask";
  results?: { ok: boolean; words: string }[];
}

const VALID_BROKERS = new Set<string>(ACTIVE_BROKERS.map((b) => b.id));
const listeners = new Set<(b: ActiveBroker) => void>();

export function isActiveBroker(v: unknown): v is ActiveBroker {
  return typeof v === "string" && VALID_BROKERS.has(v.toLowerCase());
}

export function brokerMeta(b: ActiveBroker): BrokerMeta {
  return ACTIVE_BROKERS.find((x) => x.id === b) ?? ACTIVE_BROKERS[0];
}

export function getActiveBroker(): ActiveBroker {
  try {
    const raw = localStorage.getItem(ACTIVE_BROKER_KEY)?.toLowerCase();
    if (isActiveBroker(raw)) return raw;
  } catch {
  }
  return "webull";
}

export function getLastTradingBroker(): "webull" | "alpaca" | "schwab" | "ibkr" {
  const cur = getActiveBroker();
  if (cur !== "moomoo") return cur;
  try {
    const raw = localStorage.getItem(LAST_TRADING_BROKER_KEY)?.toLowerCase();
    if (raw === "webull" || raw === "alpaca" || raw === "schwab" || raw === "ibkr") return raw;
  } catch {
  }
  return "webull";
}

export function setActiveBroker(b: ActiveBroker, opts: { syncChart?: boolean } = {}): void {
  const prev = getActiveBroker();
  try {
    localStorage.setItem(ACTIVE_BROKER_KEY, b);
    if (b !== "moomoo") localStorage.setItem(LAST_TRADING_BROKER_KEY, b);
    if (opts.syncChart !== false) {
      localStorage.setItem("chart.source", JSON.stringify(brokerMeta(b).chartSource));
    }
  } catch {
  }
  if (prev !== b || opts.syncChart !== false) {
    for (const fn of [...listeners]) fn(b);
    if (typeof window !== "undefined") {
      window.dispatchEvent(new CustomEvent(BROKER_EVENT, { detail: { broker: b, syncChart: opts.syncChart !== false } }));
    }
  }
}

export function onActiveBroker(fn: (b: ActiveBroker) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function getSavedAccountForBroker(b: ActiveBroker): string | null {
  try {
    return localStorage.getItem(BROKER_ACCT_KEY(b));
  } catch {
    return null;
  }
}

export function getSavedModeForBroker(b: "webull" | "alpaca"): "paper" | "live" {
  try {
    const raw = localStorage.getItem(BROKER_MODE_KEY(b))?.toLowerCase();
    if (raw === "live" || raw === "paper") return raw;
    const acct = localStorage.getItem(BROKER_ACCT_KEY(b))?.toLowerCase() ?? "";
    if (acct.startsWith(`${b}:live`)) return "live";
    if (acct.startsWith(`${b}:paper`)) return "paper";
  } catch {
  }
  return "paper";
}

export function setSavedModeForBroker(b: "webull" | "alpaca", mode: "paper" | "live"): void {
  try {
    localStorage.setItem(BROKER_MODE_KEY(b), mode);
  } catch {
  }
}

export function setSavedAccountForBroker(b: ActiveBroker, key: string): void {
  try {
    localStorage.setItem(BROKER_ACCT_KEY(b), key);
    localStorage.setItem("acct.pick", key);
    if (b === "webull" || b === "alpaca") {
      const k = key.toLowerCase();
      if (k.startsWith(`${b}:live`)) localStorage.setItem(BROKER_MODE_KEY(b), "live");
      else if (k.startsWith(`${b}:paper`)) localStorage.setItem(BROKER_MODE_KEY(b), "paper");
    }
  } catch {
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(ACTIVE_ACCT_EVENT, { detail: { broker: b, key } }));
  }
}

export function brokerMatchesAcct(b: ActiveBroker, acct: { broker: string }): boolean {
  return String(acct.broker ?? "").trim().toLowerCase() === b;
}

export function pickBrokerAccount<
  T extends { key: string; broker: string; live: boolean; read: boolean; available: number | null; hidden?: boolean },
>(accounts: T[], broker: ActiveBroker, savedKey: string | null): T | null {
  const pool = accounts.filter((a) => !a.hidden && brokerMatchesAcct(broker, a));
  if (!pool.length) return null;
  if (savedKey) {
    const exact = pool.find((a) => a.key === savedKey);
    if (exact) return exact;
  }
  return (
    pool.find((a) => a.live && a.read && typeof a.available === "number" && a.available > 0) ??
    pool.find((a) => a.live && a.read) ??
    pool.find((a) => a.live) ??
    pool.find((a) => a.read) ??
    pool[0] ??
    null
  );
}
