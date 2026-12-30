import { get, post } from "./api";
import type { HodCollapsedRow, JzEnrichment, ReversalCollapsedRow } from "./scanner/hodview";
import { bus, symbolParam, WINDOW_ID } from "./windows";

/** The program's mark on a headline about a stock held, on AskJ's list or on the scanner. */
export interface Breaking {
  symbol: string;
  /** "five": no story, but a stock that meets all five pillars. */
  why: "held" | "list" | "scanner" | "five";
  /** The program's word for it: OFFERING, MERGER… */
  kind: string;
  change?: string;
}

export interface LiveNewsItem {
  id: number;
  published_at: string;
  source: string;
  headline: string;
  link?: string | null;
  symbols: string[];
  /** False: a form, a list or a notice, no reason for a stock to move. */
  story?: boolean;
  /** The stock its card in the news ticker is on; none without one. */
  card?: string | null;
  topics: string[];
  src?: string;
  reads?: string;
  /** A press release on a stock, by the wire that carried it. */
  release?: boolean;
  breaking?: Breaking;
}

export interface EventSourceLike {
  addEventListener(type: string, listener: (ev: MessageEvent) => void): void;
  close(): void;
  onerror: ((ev: unknown) => void) | null;
  readonly readyState?: number;
}

/** What the live connection says of the scanner: a new alert row and its place in the server's run, that an alert was kept, or that some may have been missed. */
export interface ScannerSaid {
  run?: number;
  seq?: number;
  alert?: HodCollapsedRow;
  reversal?: ReversalCollapsedRow;
  jz?: JzEnrichment | null;
  kept?: boolean;
  missed?: boolean;
}

export type EventSourceFactory = (url: string) => EventSourceLike;

const DEDUPE_LEADING = new Set([
  "update",
  "updated",
  "corrected",
  "correction",
  "exclusive",
  "breaking",
  "press",
  "release",
  "news",
]);

function partStem(headline: string): string {
  const t = headline.trimEnd();
  if (!t.endsWith("-")) return t;
  const idx = t.lastIndexOf(" -");
  if (idx < 0) return t;
  const num = Number(t.slice(idx + 2, -1));
  if (Number.isInteger(num) && num >= 2) return t.slice(0, idx).trimEnd();
  return t;
}

export function normHeadline(headline: string): string {
  const words = partStem(String(headline ?? ""))
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean);
  while (words.length >= 3 && DEDUPE_LEADING.has(words[0])) words.shift();
  return words.join(" ");
}

export function utcMinute(publishedAt: unknown): string {
  const ms = Date.parse(String(publishedAt ?? ""));
  if (!Number.isFinite(ms)) return String(publishedAt ?? "").slice(0, 16);
  return new Date(ms).toISOString().slice(0, 16);
}

export function dedupeKey(item: { headline?: unknown; symbols?: unknown; published_at?: unknown }): string {
  const syms = Array.isArray(item.symbols)
    ? [...new Set(item.symbols.map((s) => String(s ?? "").trim().toUpperCase()).filter(Boolean))].sort()
    : [];
  return `${normHeadline(String(item.headline ?? ""))}|${syms.join(",")}|${utcMinute(item.published_at)}`;
}

export function sameHeadlineMinute(a: any, b: any): boolean {
  const m1 = utcMinute(a?.published_at);
  const m2 = utcMinute(b?.published_at);
  if (!m1 || m1 !== m2) return false;
  const n1 = normHeadline(String(a?.headline ?? ""));
  if (!n1 || n1 !== normHeadline(String(b?.headline ?? ""))) return false;
  const s1: string[] = Array.isArray(a?.symbols) ? a.symbols.map((s: any) => String(s).toUpperCase()).filter(Boolean) : [];
  const s2: string[] = Array.isArray(b?.symbols) ? b.symbols.map((s: any) => String(s).toUpperCase()).filter(Boolean) : [];
  if (!s1.length && !s2.length) return true;
  return s1.some((x) => s2.includes(x));
}

/** Two sources' copies of one story: MarketNewsAPI's may have another minute, but the wire's own link. */
export function sameStory(a: any, b: any): boolean {
  if (a?.source === b?.source) return false;
  return (Boolean(a?.link) && a.link === b?.link) || sameHeadlineMinute(a, b);
}

type NewsListener = (items: LiveNewsItem[]) => void;
type BreakingListener = (items: LiveNewsItem[], serverNow: number) => void;
type ScannerListener = (said: ScannerSaid) => void;
type SymbolsListener = () => void;
type VisibleListener = (on: boolean) => void;
type InplayListener = (symbols: string[] | null) => void;

let esFactory: EventSourceFactory | null = null;
let activeSource: EventSourceLike | null = null;
let openCount = 0;
let reopen: ReturnType<typeof setTimeout> | undefined;
/** The browser reconnects by itself, but not after an answer that was an error. */
const REOPEN_MS = 5000;
const CLOSED = 2;
const listeners = new Set<NewsListener>();
const breakingListeners = new Set<BreakingListener>();
const scannerListeners = new Set<ScannerListener>();
const symbolListeners = new Set<SymbolsListener>();
const visibleListeners = new Set<VisibleListener>();
const inplayListeners = new Set<InplayListener>();
const recentSeen: LiveNewsItem[] = [];
const RECENT_MAX = 300;

let mySymbols: string[] = [];
let scannerSymbols: string[] = [];
let scannerFetchedAt = 0;
let scannerInFlight: Promise<void> | null = null;

const VISIBLE_STORAGE = "news.ticker.on";
let tickerVisible = localStorage.getItem(VISIBLE_STORAGE) !== "0";

const tickerBus = bus("jz.ticker");
tickerBus.on((m) => {
  if (!m || m.from === WINDOW_ID) return;
  if (typeof m.on === "boolean") applyTickerVisible(m.on, false);
});

export function setEventSourceFactory(f: EventSourceFactory | null) {
  stopNewsStream();
  esFactory = f;
  openCount = 0;
  recentSeen.length = 0;
}

export function streamOpenCount(): number {
  return openCount;
}

export function getMySymbols(): string[] {
  return mySymbols;
}

export function setMySymbols(syms: unknown) {
  if (!Array.isArray(syms)) return;
  const next = [...new Set(syms.map((s) => String(s ?? "").trim().toUpperCase()).filter(Boolean))];
  if (next.join(",") === mySymbols.join(",")) return;
  mySymbols = next;
  symbolListeners.forEach((fn) => fn());
}

export function getScannerSymbols(): string[] {
  return scannerSymbols;
}

export function setScannerSymbols(syms: unknown) {
  if (!Array.isArray(syms)) return;
  const next = [...new Set(syms.map((s) => String(s ?? "").trim().toUpperCase()).filter(Boolean))];
  scannerFetchedAt = Date.now();
  if (next.join(",") === scannerSymbols.join(",")) return;
  scannerSymbols = next;
  symbolListeners.forEach((fn) => fn());
}

export function ensureScannerSymbols(): Promise<void> {
  if (Date.now() - scannerFetchedAt < 30_000) return Promise.resolve();
  if (scannerInFlight) return scannerInFlight;
  scannerInFlight = get("/api/scanner")
    .then((r) => {
      if (r.status === 200 && r.data) {
        const rows = [...(r.data.rows ?? []), ...(r.data.reversal_lane?.rows ?? [])];
        setScannerSymbols(rows.map((x: any) => x?.symbol));
      }
    })
    .catch(() => {})
    .finally(() => {
      scannerInFlight = null;
    });
  return scannerInFlight;
}

export function onSymbolSets(fn: SymbolsListener): () => void {
  symbolListeners.add(fn);
  return () => symbolListeners.delete(fn);
}

export function getTickerVisible(): boolean {
  return tickerVisible;
}

function applyTickerVisible(on: boolean, broadcast: boolean) {
  tickerVisible = on;
  try {
    localStorage.setItem(VISIBLE_STORAGE, on ? "1" : "0");
  } catch {
  }
  if (broadcast) tickerBus.post({ from: WINDOW_ID, on });
  visibleListeners.forEach((fn) => fn(on));
}

export function syncTickerFromStatus(statusData: any) {
  if (statusData && typeof statusData.news_ticker?.on === "boolean") {
    applyTickerVisible(statusData.news_ticker.on, false);
  }
}

export async function setTickerVisible(on: boolean, persistServer = false): Promise<any> {
  applyTickerVisible(on, true);
  if (!persistServer) return null;
  const r = await post("/api/setup/news-ticker", { on });
  if (r.status === 200 && typeof r.data?.news_ticker?.on === "boolean") {
    applyTickerVisible(r.data.news_ticker.on, true);
  }
  return r;
}

export function onTickerVisible(fn: VisibleListener): () => void {
  visibleListeners.add(fn);
  return () => visibleListeners.delete(fn);
}

function breakingOf(raw: any): Breaking | undefined {
  const symbol = symbolParam(typeof raw?.symbol === "string" ? raw.symbol : null);
  if (!symbol) return undefined;
  return { symbol, why: ["held", "list", "five"].includes(raw.why) ? raw.why : "scanner", kind: String(raw.kind ?? ""), change: /^[+-]?\d+(\.\d+)?%$/.test(raw.change) ? raw.change : undefined };
}

function normalizeItem(raw: any): LiveNewsItem | null {
  if (!raw || typeof raw !== "object") return null;
  const id = Number(raw.id);
  const headline = String(raw.headline ?? "").trim();
  const published_at = String(raw.published_at ?? "").trim();
  if (!Number.isFinite(id) || !headline || !published_at) return null;
  return {
    id,
    published_at,
    source: String(raw.source ?? ""),
    headline,
    link: typeof raw.link === "string" ? raw.link : null,
    symbols: Array.isArray(raw.symbols) ? raw.symbols.map((s: any) => String(s).toUpperCase()).filter(Boolean) : [],
    topics: Array.isArray(raw.topics) ? raw.topics.map((t: any) => String(t).toUpperCase()).filter(Boolean) : [],
    src: typeof raw.src === "string" ? raw.src : `table news_items, row id=${id}`,
    reads: typeof raw.reads === "string" ? raw.reads : undefined,
    release: raw.release === true,
    card: typeof raw.card === "string" ? raw.card : null,
    breaking: breakingOf(raw.breaking),
  };
}

function takeIn(rawList: unknown, sentAt?: unknown) {
  if (!Array.isArray(rawList)) return;
  const accepted: LiveNewsItem[] = [];
  const breaking: LiveNewsItem[] = [];
  for (const raw of rawList) {
    const item = normalizeItem(raw);
    if (!item) continue;
    const old = recentSeen.find((x) => x.id === item.id || sameStory(x, item));
    // The mark may come only with the second source's copy.
    if (item.breaking && !old?.breaking) breaking.push(item);
    if (old) {
      old.breaking ??= item.breaking;
      continue;
    }
    recentSeen.push(item);
    if (recentSeen.length > RECENT_MAX) recentSeen.shift();
    accepted.push(item);
  }
  if (accepted.length) listeners.forEach((fn) => fn(accepted));
  if (breaking.length) breakingListeners.forEach((fn) => fn(breaking, Date.parse(String(sentAt)) || Date.now()));
}

export const pushLiveItemsForTest = takeIn;

const heard = () => listeners.size + scannerListeners.size + inplayListeners.size + picksListeners.size + breakingListeners.size + focusListeners.size > 0;

export function ensureNewsStream() {
  if (activeSource || !heard()) return;
  const create: EventSourceFactory | null =
    esFactory ??
    (typeof (globalThis as any).EventSource === "function"
      ? (url: string) => new (globalThis as any).EventSource(url)
      : null);
  if (!create) return;
  let es: EventSourceLike;
  try {
    es = create("/api/news/stream");
  } catch {
    return;
  }
  openCount += 1;
  activeSource = es;
  const tellScanner = (said: ScannerSaid) => scannerListeners.forEach((fn) => fn(said));
  es.addEventListener("ready", (ev: MessageEvent) => {
    tellScanner({ missed: true });
    inplayListeners.forEach((fn) => fn(null));
    picksListeners.forEach((fn) => fn(null));
    try {
      const d = JSON.parse(String(ev.data ?? "{}"));
      if (Array.isArray(d.my_symbols)) setMySymbols(d.my_symbols);
      if (typeof d.news_ticker_on === "boolean") applyTickerVisible(d.news_ticker_on, false);
    } catch {
    }
  });
  es.addEventListener("news", (ev: MessageEvent) => {
    try {
      const d = JSON.parse(String(ev.data ?? "{}"));
      takeIn(d.items, d.at);
    } catch {
    }
  });
  es.addEventListener("ticker", (ev: MessageEvent) => {
    try {
      const d = JSON.parse(String(ev.data ?? "{}"));
      if (typeof d.on === "boolean") applyTickerVisible(d.on, false);
    } catch {
    }
  });
  es.addEventListener("scanner", (ev: MessageEvent) => {
    let said: ScannerSaid;
    try {
      said = JSON.parse(String(ev.data ?? "{}"));
    } catch {
      return;
    }
    tellScanner(said);
  });
  es.addEventListener("inplay", (ev: MessageEvent) => {
    try {
      const d = JSON.parse(String(ev.data ?? "{}"));
      if (Array.isArray(d.list)) inplayListeners.forEach((fn) => fn(d.list.map(String)));
    } catch {
    }
  });
  es.addEventListener("picks", (ev: MessageEvent) => {
    try {
      const d = JSON.parse(String(ev.data ?? "{}"));
      if (d.picks) picksListeners.forEach((fn) => fn(d.picks));
    } catch {
    }
  });
  es.addEventListener("focus", (ev: MessageEvent) => {
    try {
      const d = JSON.parse(String(ev.data ?? "{}"));
      const f = d?.focus;
      if (f && typeof f.symbol === "string" && f.symbol.trim()) {
        const payload: LiveFocusEvent = {
          symbol: f.symbol.trim().toUpperCase(),
          target: f.target === "tile" ? "tile" : "trade",
          tile: typeof f.tile === "number" ? f.tile : null,
        };
        focusListeners.forEach((fn) => fn(payload));
      }
    } catch {
    }
  });
  es.addEventListener("five", (ev: MessageEvent) => {
    try {
      const { five: d } = JSON.parse(String(ev.data ?? "{}"));
      const breaking = breakingOf({ ...d, why: "five" });
      const at = Date.parse(d.at);
      if (!breaking || !(at > 0)) return;
      const item: LiveNewsItem = { id: -at, published_at: d.at, source: "Scanner", headline: String(d.words), symbols: [breaking.symbol], topics: [], breaking };
      breakingListeners.forEach((fn) => fn([item], Date.now()));
    } catch {
    }
  });
  es.onerror = () => {
    if (es !== activeSource || es.readyState !== CLOSED) return;
    stopNewsStream();
    reopen = setTimeout(ensureNewsStream, REOPEN_MS);
  };
}

export function stopNewsStream() {
  clearTimeout(reopen);
  if (activeSource) {
    try {
      activeSource.close();
    } catch {
    }
    activeSource = null;
  }
}

export function onLiveNews(fn: NewsListener): () => void {
  listeners.add(fn);
  ensureNewsStream();
  return () => {
    listeners.delete(fn);
    stopIfAlone();
  };
}

/** Hears each breaking story once, and the program's time when it sent it. */
export function onBreakingNews(fn: BreakingListener): () => void {
  breakingListeners.add(fn);
  ensureNewsStream();
  return () => {
    breakingListeners.delete(fn);
    stopIfAlone();
  };
}

/** Hears of the scanner at once. `missed` also comes each time the connection opens. */
export function onScannerLive(fn: ScannerListener): () => void {
  scannerListeners.add(fn);
  ensureNewsStream();
  return () => {
    scannerListeners.delete(fn);
    stopIfAlone();
  };
}

export type LiveFocusEvent = { symbol: string; target: "trade" | "tile"; tile?: number | null };
type FocusListener = (ev: LiveFocusEvent) => void;
const focusListeners = new Set<FocusListener>();
/** Hears a remote symbol focus sent from another device (such as the iPhone scanner). */
export function onFocusLive(fn: FocusListener): () => void {
  focusListeners.add(fn);
  ensureNewsStream();
  return () => {
    focusListeners.delete(fn);
    stopIfAlone();
  };
}

type PicksListener = (picks: unknown) => void;
const picksListeners = new Set<PicksListener>();
/** Hears a change of the user's Day and Keep lists at once, and null each time the connection opens. */
export function onPicksLive(fn: PicksListener): () => void {
  picksListeners.add(fn);
  ensureNewsStream();
  return () => {
    picksListeners.delete(fn);
    stopIfAlone();
  };
}

/** Hears the stocks AskJ watches at once, and null each time the connection opens: a change may have been missed. */
export function onInplayLive(fn: InplayListener): () => void {
  inplayListeners.add(fn);
  ensureNewsStream();
  return () => {
    inplayListeners.delete(fn);
    stopIfAlone();
  };
}

function stopIfAlone() {
  if (!heard()) stopNewsStream();
}

if (typeof window !== "undefined") {
  window.addEventListener("station:logged-out", () => stopNewsStream());
  window.addEventListener("pagehide", () => stopNewsStream());
  window.addEventListener("pageshow", (e) => {
    if ((e as PageTransitionEvent).persisted) ensureNewsStream();
  });
}
