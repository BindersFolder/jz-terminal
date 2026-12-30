import { listedPages } from "./nav";
import { detectInstrumentKind } from "./tradinghours";

export type Command =
  | { kind: "empty" }
  | { kind: "symbol"; symbol: string }
  | { kind: "page"; path: string }
  | { kind: "ticket"; side: "BUY" | "SELL"; shares: number; symbol: string }
  | { kind: "news"; symbol: string | null }
  | { kind: "scan"; target: string | null }
  | { kind: "watch"; symbol: string; cond: "above" | "below"; level: number }
  | { kind: "cancel"; target: CancelTarget }
  | { kind: "claude"; text: string }
  | { kind: "window"; path: string; symbol: string | null }
  | { kind: "layout"; name: string | null }
  | { kind: "problem"; words: string };

export type CancelWhich = "mine" | "bots" | "schwab" | "everything";
export type CancelTarget = { by: "symbol"; symbol: string } | { by: "ref"; ref: string } | { by: "all"; which: CancelWhich | null };
const WHICH: CancelWhich[] = ["mine", "bots", "schwab", "everything"];

export const WIN_WORDS: Record<string, string> = {
  chart: "/w/chart",
  watchlist: "/w/watchlists",
  watchlists: "/w/watchlists",
  books: "/w/books",
  orders: "/w/orders",
  positions: "/w/orders",
  news: "/w/news",
  askj: "/w/askj",
  claude: "/w/askj",
  market: "/market",
  options: "/options",
  ticket: "/ticket",
  kalshi: "/kalshi",
  daytrade: "/daytrade",
  holdings: "/holdings",
  accounts: "/accounts",
};
const WIN_SYMBOL = new Set(["/w/chart", "/w/news", "/market", "/options", "/ticket"]);

export function windowPath(c: { path: string; symbol: string | null }): string {
  return c.symbol ? `${c.path}?symbol=${encodeURIComponent(c.symbol)}` : c.path;
}

const PAGE_WORDS: Record<string, string> = {
  desk: "/",
  home: "/",
  askj: "/askj",
  books: "/books",
  accounts: "/accounts",
  market: "/market",
  ticket: "/ticket",
  "schwab ticket": "/schwab-ticket",
  strategies: "/strategies",
  limits: "/limits",
  logs: "/logs",
  setup: "/setup",
  fills: "/fills",
  "missed fill": "/fills",
  watches: "/watches",
  ideas: "/ideas",
  research: "/research",
  scanner: "/scanner",
};

export const SYMBOL_RE = /^(?:[A-Z][A-Z0-9.\-]{0,11}|[A-Z][A-Z0-9]{1,9}\/USD)$/;
const SYMBOL_WORD_MAX = 6;

export function parseCommand(input: string): Command {
  const text = input.replace(/\s+/g, " ").trim();
  if (!text) return { kind: "empty" };
  const lower = text.toLowerCase();
  const head = lower.split(" ");
  if (head[0] === "win" && head.length >= 2 && head.length <= 3 && WIN_WORDS[head[1]]) {
    const path = WIN_WORDS[head[1]];
    if (head.length === 2) return { kind: "window", path, symbol: null };
    const sym = head[2].toUpperCase();
    if (WIN_SYMBOL.has(path) && SYMBOL_RE.test(sym)) return { kind: "window", path, symbol: sym };
  }
  if (text === "layout") return { kind: "layout", name: null };
  if (head[0] === "layout" && head.length >= 2) return { kind: "layout", name: text.slice(7).trim() };
  if (head[0] === "news") {
    if (head.length === 1) return { kind: "news", symbol: null };
    if (head.length === 2 && SYMBOL_RE.test(head[1].toUpperCase())) return { kind: "news", symbol: head[1].toUpperCase() };
  }
  if (PAGE_WORDS[lower]) return { kind: "page", path: PAGE_WORDS[lower] };
  const page = listedPages().find((p) => p.name.toLowerCase() === lower || p.word === lower);
  if (page) return { kind: "page", path: page.path };

  const words = text.split(" ");
  const first = words[0].toLowerCase();
  if (first === "cancel") {
    const rest = words.slice(1);
    const r = rest.map((w) => w.toLowerCase());
    if (r[0] === "all" && rest.length <= 2) {
      const w = r[1] as CancelWhich | undefined;
      if (!w) return { kind: "cancel", target: { by: "all", which: null } };
      if (WHICH.includes(w)) return { kind: "cancel", target: { by: "all", which: w } };
    }
    if (r[0] === "everything" && rest.length === 1) return { kind: "cancel", target: { by: "all", which: "everything" } };
    if (rest.length === 1 && /^\d{4,20}$/.test(rest[0])) return { kind: "cancel", target: { by: "ref", ref: rest[0] } };
    if (rest.length === 1 && (rest[0].match(/-/g) ?? []).length >= 2 && /^[A-Za-z0-9_.\-]{3,80}$/.test(rest[0])) return { kind: "cancel", target: { by: "ref", ref: rest[0] } };
    if (rest.length === 1 && SYMBOL_RE.test(rest[0].toUpperCase())) return { kind: "cancel", target: { by: "symbol", symbol: rest[0].toUpperCase() } };
    return { kind: "problem", words: "Cancel what? Type cancel and a symbol (cancel SCHB), an order's reference, or cancel all." };
  }
  if ((first === "buy" || first === "sell") && words.length >= 2) {
    const rest = words.slice(1);
    const n = rest.find((w) => /^\d+$/.test(w));
    const sym = rest.find((w) => !/^\d+$/.test(w));
    if (rest.length === 2 && n && sym && SYMBOL_RE.test(sym.toUpperCase())) {
      const shares = Number(n);
      if (shares < 1) return { kind: "problem", words: "Shares: a whole number, 1 or more." };
      return { kind: "ticket", side: first === "buy" ? "BUY" : "SELL", shares, symbol: sym.toUpperCase() };
    }
    if (rest.some((w) => /^\d*\.\d+$/.test(w)))
      return { kind: "problem", words: "Whole shares only: IBKR takes whole shares for stocks and funds." };
  }
  if (first === "watch" && words.length === 4) {
    const sym = words[1].toUpperCase();
    const cond = words[2].toLowerCase();
    const level = Number(words[3].replace(/^\$/, ""));
    if (SYMBOL_RE.test(sym) && (cond === "above" || cond === "below") && Number.isFinite(level) && level > 0)
      return { kind: "watch", symbol: sym, cond, level };
  }
  if (first === "scan") {
    if (words.length === 1) return { kind: "scan", target: null };
    return { kind: "scan", target: words.slice(1).join(" ") };
  }
  const up = text.toUpperCase();
  if (words.length === 1 && ((text.length <= SYMBOL_WORD_MAX && SYMBOL_RE.test(up)) || (detectInstrumentKind(up) === "crypto" && SYMBOL_RE.test(up))))
    return { kind: "symbol", symbol: up };
  return { kind: "claude", text };
}

export function ticketPath(c: { side: string; shares?: number; symbol: string }): string {
  const q = new URLSearchParams({ symbol: c.symbol, side: c.side });
  if (c.shares) q.set("shares", String(c.shares));
  return `/ticket?${q}`;
}
