import { h } from "./ui";
import { DAY_LINKS, symbolParam, LINKS, type Link } from "./windows";
import { RANGES, PLAN, START_VIEW, type Range, type Size } from "./chartdata";
import { decodeCompactSettings, encodeCompactSettings, partialChartSettingsProblems, type PartialChartSettings } from "./chartsettings";

export const LAYOUT_VERSION = 2;
// The server keeps its own copy of these lists and bounds (crates/web/src/layouts.rs).
export const PANEL_TYPES = ["watchlist", "books", "chart", "orders", "news", "askj", "level2", "trade", "bots", "orderentry", "quotes"] as const;
export const BUILT_IN_NAMES = ["MAIN", "READ", "DESK", "DUAL DESK", "TRADE", "DAY", "SWING", "CHARTS 2x2", "CHARTS 3x3", "WATCHLISTS", "ACCOUNT", "RESEARCH", "STOCK 1", "STOCK 2", "STOCK 3", "ORDER", "DAY TRADE", "STOCK"];
/** The layout that opens when none is named. */
export const HOME = "MAIN";
export type PanelType = (typeof PANEL_TYPES)[number];
export type AreaLink = "desk" | Link;
export const AREA_LINKS: AreaLink[] = ["desk", ...LINKS];

export const BODY_MAX = 64 * 1024;
export const CAP = 20;
export const LAYOUTS_MAX = CAP;
export const DESC_MAX = 140;
export const TRACKS_MAX = 6;
export const AREAS_MAX = 24;
export const TABS_MAX = 8;
export const PANELS_MAX = 24;
export const SCHWAB_QUOTES_MAX = 50;
export const SCHWAB_PANEL_CEILING = 75;
export const IBKR_PANEL_CEILING = 30;
export const WEBULL_PANEL_CEILING = 150;

export type PanelGroup = "QUOTE" | "TRADE" | "STOCK" | "GENERAL" | "MARKET";
export const PANEL_GROUPS: readonly PanelGroup[] = ["QUOTE", "TRADE", "STOCK", "GENERAL", "MARKET"];
export type SourceKey = "schwab" | "ibkr" | "webull_data";

export interface BrokerAvailability {
  schwabSignedIn?: boolean;
  schwabCooling?: string | null;
  ibkrConnected?: boolean;
  ibkrQuiet?: boolean;
  webullConfigured?: boolean;
  chartSource?: "alpaca" | "webull" | "moomoo" | "schwab" | "ibkr";
  watchSource?: "alpaca" | "webull" | "moomoo" | "schwab_ibkr";
}

export interface CostContext extends BrokerAvailability {
  defaultSymbol?: string;
}

export interface PanelCost {
  broker: "schwab" | "ibkr" | "webull";
  readsPerMin: number;
  dedupKey: string;
  words: string;
}

export interface AreaTab {
  id: string;
  panel: PanelType;
  link: AreaLink;
  state: Record<string, unknown>;
}

export interface Area {
  id: string;
  col: number;
  row: number;
  colSpan: number;
  rowSpan: number;
  tabs: AreaTab[];
  active: number;
  panel: PanelType;
  link: AreaLink;
  state: Record<string, unknown>;
}

export interface LayoutDoc {
  version: number;
  description?: string;
  locked?: boolean;
  cols: string[];
  rows: string[];
  areas: Area[];
}

export interface PanelEntry {
  id: PanelType;
  name: string;
  title: string;
  n: number;
  group: PanelGroup;
  description: string;
  sources: SourceKey[];
  available: (ctx?: BrokerAvailability) => { ok: boolean; needs?: string };
  cost: (state: Record<string, unknown>, ctx?: CostContext) => PanelCost[];
  minW: number;
  minH: number;
  many: boolean;
  linked: boolean;
  popPath: string | null;
  make: ((...args: any[]) => unknown) | null;
  cleanState: (s: unknown) => Record<string, unknown>;
  preview: () => HTMLElement;
}

const TYPES_OK = ["candles", "hollow", "volcandles", "bars", "highlow", "line", "area", "baseline", "columns", "heikin"];
const INDS_OK = ["volume", "rvol", "vwap", "ema9", "ema20", "ema200", "ma20", "ma50", "ma200", "bb", "rsi", "macd", "sessions"];

const INVISIBLE = /[\u0000-\u001f\u007f-\u009f​-‏‪-‮⁠-⁩﻿]/;
export const plainText = (s: string) => !INVISIBLE.test(s);
// Count Unicode code points identically to Rust's `s.chars().count()`.
export const codePoints = (s: string): number => [...s].length;
function overCodePoints(s: string, max: number): boolean {
  if (s.length <= max) return false;
  if (s.length > max * 2) return true;
  return codePoints(s) > max;
}
const hasOwn = (obj: object, k: string): boolean => Object.prototype.hasOwnProperty.call(obj, k);
const ownVal = (obj: Record<string, unknown>, k: string): unknown => (hasOwn(obj, k) ? obj[k] : undefined);
const BAD_KEYS = new Set(["__proto__", "constructor", "prototype"]);
const MAX_NEST_DEPTH = 16;
const MAX_LAYOUT_NODES = 20_000;

function guardUntrustedValue(root: unknown): string | null {
  const stack: { v: unknown; d: number }[] = [{ v: root, d: 0 }];
  let nodes = 0;
  while (stack.length > 0) {
    const { v, d } = stack.pop()!;
    if (++nodes > MAX_LAYOUT_NODES) return "it has too many nested items";
    if (!v || typeof v !== "object") continue;
    if (d > MAX_NEST_DEPTH) return "it is nested too deeply";
    if (Array.isArray(v)) {
      if (nodes + v.length > MAX_LAYOUT_NODES) return "it has too many nested items";
      for (let i = 0; i < v.length; i++) {
        const item = v[i];
        if (item && typeof item === "object") stack.push({ v: item, d: d + 1 });
        else nodes++;
      }
      continue;
    }
    const keys = Object.keys(v);
    if (nodes + keys.length > MAX_LAYOUT_NODES) return "it has too many nested items";
    for (const k of keys) {
      if (BAD_KEYS.has(k)) return "it has disallowed object keys";
      const child = (v as Record<string, unknown>)[k];
      if (child && typeof child === "object") stack.push({ v: child, d: d + 1 });
      else nodes++;
    }
  }
  return null;
}

function cleanPlainObject(raw: unknown, depth = 0): Record<string, unknown> | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw) || depth > 4) return null;
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
    if (BAD_KEYS.has(k) || !plainText(k)) continue;
    if (v === null || typeof v === "boolean") out[k] = v;
    else if (typeof v === "number" && Number.isFinite(v)) out[k] = v;
    else if (typeof v === "string" && plainText(v)) out[k] = v;
    else if (Array.isArray(v) && depth < 4) {
      out[k] = v.filter((x) => x === null || typeof x === "boolean" || (typeof x === "number" && Number.isFinite(x)) || (typeof x === "string" && plainText(x)));
    } else if (v && typeof v === "object" && !Array.isArray(v)) {
      const sub = cleanPlainObject(v, depth + 1);
      if (sub) out[k] = sub;
    }
  }
  return out;
}

export function cleanState(panel: PanelType, s: unknown): Record<string, unknown> {
  const x = (s && typeof s === "object" && !Array.isArray(s) ? s : {}) as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  if (panel === "chart") {
    const rawSym = ownVal(x, "symbol");
    const sym = symbolParam(typeof rawSym === "string" ? rawSym : null);
    if (sym) out.symbol = sym;
    const rawRange = ownVal(x, "range");
    const rawSize = ownVal(x, "size");
    if (RANGES.includes(rawRange as Range) && typeof rawSize === "string" && /^(1[DWM]|\d{1,2}[mh])$/.test(rawSize)) {
      out.range = rawRange;
      out.size = rawSize;
    }
    const rawType = ownVal(x, "type");
    if (TYPES_OK.includes(rawType as string)) out.type = rawType;
    const rawInds = ownVal(x, "inds");
    if (Array.isArray(rawInds) && rawInds.every((i) => INDS_OK.includes(i))) {
      out.inds = [...new Set(rawInds as string[])];
    }
    const rawExt = ownVal(x, "ext");
    if (typeof rawExt === "boolean") out.ext = rawExt;
    const rawSettings = ownVal(x, "settings");
    if (rawSettings && typeof rawSettings === "object" && !Array.isArray(rawSettings)) {
      if (partialChartSettingsProblems(rawSettings).length === 0) {
        const cleaned = cleanPlainObject(rawSettings);
        if (cleaned && Object.keys(cleaned).length > 0) out.settings = cleaned;
      }
    }
    const rawLock = ownVal(x, "symLock");
    const symLock = symbolParam(typeof rawLock === "string" ? rawLock : null);
    if (symLock) out.symLock = symLock;
  } else if (panel === "watchlist") {
    const rawList = ownVal(x, "list");
    if (Number.isInteger(rawList) && (rawList as number) > 0) out.list = rawList;
  } else if (panel === "news") {
    const rawFilter = ownVal(x, "filter");
    if (typeof rawFilter === "string" && /^[a-z0-9_-]{1,30}$/.test(rawFilter)) out.filter = rawFilter;
    const rawSym = ownVal(x, "symbol");
    const sym = symbolParam(typeof rawSym === "string" ? rawSym : null);
    if (sym) out.symbol = sym;
    const rawLock = ownVal(x, "symLock");
    const symLock = symbolParam(typeof rawLock === "string" ? rawLock : null);
    if (symLock) out.symLock = symLock;
  } else if (panel === "level2") {
    const rawTab = ownVal(x, "tab");
    if (rawTab === "both" || rawTab === "l2" || rawTab === "ladder" || rawTab === "tape") out.tab = rawTab;
    const rawSym = ownVal(x, "symbol");
    const sym = symbolParam(typeof rawSym === "string" ? rawSym : null);
    if (sym) out.symbol = sym;
    const rawLock = ownVal(x, "symLock");
    const symLock = symbolParam(typeof rawLock === "string" ? rawLock : null);
    if (symLock) out.symLock = symLock;
  } else if (panel === "trade") {
    const rawSym = ownVal(x, "symbol");
    const sym = symbolParam(typeof rawSym === "string" ? rawSym : null);
    if (sym) out.symbol = sym;
    const rawLock = ownVal(x, "symLock");
    const symLock = symbolParam(typeof rawLock === "string" ? rawLock : null);
    if (symLock) out.symLock = symLock;
  } else if (panel === "bots") {
    const rawMode = ownVal(x, "mode");
    if (rawMode === "live" || rawMode === "research") out.mode = rawMode;
  } else if (panel === "orderentry" || panel === "quotes") {
    const rawSym = ownVal(x, "symbol");
    const sym = symbolParam(typeof rawSym === "string" ? rawSym : null);
    if (sym) out.symbol = sym;
    const rawLock = ownVal(x, "symLock");
    const symLock = symbolParam(typeof rawLock === "string" ? rawLock : null);
    if (symLock) out.symLock = symLock;
  }
  return out;
}

export function sampleFrame(title: string, ...body: (Node | string | null)[]): HTMLElement {
  return h(
    "div",
    { class: "cat-preview", "aria-label": `${title} sample preview` },
    h("div", { class: "cat-pv-head" }, h("span", { class: "cyan" }, title), h("span", { class: "cat-sample" }, "SAMPLE")),
    h("div", { class: "cat-pv-body" }, ...body),
  );
}

function chartPreview(): HTMLElement {
  const bars: [number, number, number, number, boolean][] = [
    [42, 18, 52, 26, true],
    [28, 12, 36, 20, true],
    [22, 16, 40, 34, false],
    [34, 14, 44, 18, true],
    [20, 8, 30, 12, true],
    [14, 10, 28, 24, false],
    [24, 6, 28, 10, true],
  ];
  const candles = h(
    "div",
    { class: "cat-candles", "aria-hidden": "true" },
    ...bars.map(([o, hi, lo, c, up]) => {
      const top = Math.min(o, c);
      const bodyH = Math.max(4, Math.abs(c - o));
      return h(
        "div",
        { class: `cat-candle ${up ? "up" : "down"}` },
        h("span", { class: "cat-wick", style: `top:${hi}px;height:${Math.max(4, lo - hi)}px` }),
        h("span", { class: "cat-cbody", style: `top:${top}px;height:${bodyH}px` }),
      );
    }),
  );
  return sampleFrame(
    "CHART · SPY · 5m",
    h("div", { class: "small" }, h("span", { class: "sym" }, "SPY 598.40 "), h("span", { class: "up" }, "▲ 3.20 (0.54%)"), h("span", { class: "dim" }, " · VWAP 596.85")),
    candles,
    h("div", { class: "dim small" }, "1D · 5D · 1M · 1Y · 5Y · Candles · Volume"),
  );
}

function watchPreview(): HTMLElement {
  const rows: [string, string, string, boolean][] = [
    ["GLDM", "72.40", "▲ 0.45 0.63%", true],
    ["QQQM", "211.80", "▲ 1.90 0.91%", true],
    ["XLC", "98.15", "▼ 0.30 0.30%", false],
  ];
  return sampleFrame(
    "WATCHLIST · BOT 1",
    h(
      "table",
      { class: "dense" },
      h("thead", {}, h("tr", {}, h("th", {}, "SYMBOL"), h("th", { class: "r" }, "LAST"), h("th", { class: "r" }, "CHG"))),
      h("tbody", {}, ...rows.map(([s, p, c, up]) => h("tr", {}, h("td", { class: "sym" }, s), h("td", { class: "r num" }, p), h("td", { class: `r ${up ? "up" : "down"}` }, c)))),
    ),
  );
}

function booksPreview(): HTMLElement {
  return sampleFrame(
    "BOOKS",
    h(
      "table",
      { class: "dense" },
      h("thead", {}, h("tr", {}, h("th", {}, "BOOK"), h("th", {}, "MODE"), h("th", { class: "r" }, "VALUE"))),
      h(
        "tbody",
        {},
        h("tr", {}, h("td", { class: "sym" }, "BOT1"), h("td", { class: "cyan" }, "PAPER · AUTO"), h("td", { class: "r num" }, "$5,142.00")),
        h("tr", {}, h("td", { class: "sym" }, "ME"), h("td", { class: "cyan" }, "PAPER · MANUAL"), h("td", { class: "r num" }, "$5,000.00")),
      ),
    ),
  );
}

function ordersPreview(): HTMLElement {
  return sampleFrame(
    "ORDERS AND POSITIONS",
    h(
      "table",
      { class: "dense" },
      h("thead", {}, h("tr", {}, h("th", {}, "BOOK"), h("th", {}, "SIDE"), h("th", {}, "SYMBOL"), h("th", {}, "STATE"))),
      h(
        "tbody",
        {},
        h("tr", {}, h("td", { class: "sym" }, "ME"), h("td", { class: "up" }, "▲ BUY"), h("td", { class: "sym" }, "GLDM"), h("td", { class: "cyan" }, "WORKING")),
        h("tr", {}, h("td", { class: "sym" }, "BOT1"), h("td", { class: "down" }, "▼ SELL"), h("td", { class: "sym" }, "XLC"), h("td", { class: "dim" }, "SAVED")),
      ),
    ),
  );
}

function newsPreview(): HTMLElement {
  return sampleFrame(
    "NEWS · MY SYMBOLS",
    h("div", { class: "small" }, h("span", { class: "dim" }, "09:15 NY · "), h("span", { class: "dim" }, "SEC"), h("span", { class: "sym" }, " · GLDM"), h("div", { class: "sym" }, "Sample 8-K item headline shown as plain text")),
    h("div", { class: "small" }, h("span", { class: "dim" }, "08:40 NY · "), h("span", { class: "dim" }, "WIRE"), h("span", { class: "sym" }, " · QQQ"), h("div", { class: "sym" }, "Sample macro headline before the regular session")),
  );
}

function askjPreview(): HTMLElement {
  return sampleFrame(
    "ASKJ",
    h("div", { class: "small" }, h("span", { class: "dim" }, "YOU: "), h("span", { class: "sym" }, "scan Bot 1")),
    h("div", { class: "small violet" }, "ASKJ: Checked 5 symbols in Bot 1; GLDM holds above its 200-day line."),
  );
}

function chartCost(state: Record<string, unknown>, ctx: CostContext = {}): PanelCost[] {
  const sym = symbolParam(typeof state.symbol === "string" ? state.symbol : null) ?? ctx.defaultSymbol ?? "GLDM";
  const own = typeof state.range === "string" && RANGES.includes(state.range as Range);
  const range = own ? (state.range as Range) : START_VIEW.range;
  const size = typeof state.size === "string" ? state.size : own ? PLAN[range].open : START_VIEW.size;
  const ext = state.ext === true ? "1" : "0";
  const stSrc = typeof state.source === "string" ? state.source : null;
  const src =
    stSrc === "alpaca" || stSrc === "webull" || stSrc === "moomoo" || stSrc === "schwab" || stSrc === "ibkr"
      ? stSrc
      : (ctx.chartSource ?? (ctx.schwabSignedIn ? "schwab" : "ibkr"));
  if (src === "webull") {
    return [
      {
        broker: "webull",
        readsPerMin: 2,
        dedupKey: `webull:bars:${sym}:${range}:${size}`,
        words: `Webull bars for ${sym} ${range} (${size})`,
      },
    ];
  }
  if (src === "moomoo" || src === "alpaca") {
    return [];
  }
  if (src === "schwab" && ctx.schwabSignedIn) {
    return [
      {
        broker: "schwab",
        readsPerMin: 40,
        dedupKey: "schwab:quote-batch:0",
        words: "Schwab batched quote loop (shared across up to 50 charts)",
      },
      {
        broker: "schwab",
        readsPerMin: 3,
        dedupKey: `schwab:bars:${sym}:${range}:${size}:${ext}`,
        words: `Schwab bars & status for ${sym} ${range} (${size})`,
      },
    ];
  }
  return [
    {
      broker: "ibkr",
      readsPerMin: 3,
      dedupKey: `ibkr:bars:${sym}:${range}:${size}`,
      words: `IBKR bars for ${sym} ${range} (${size})`,
    },
  ];
}

function watchCost(state: Record<string, unknown>, ctx: CostContext = {}): PanelCost[] {
  const list = Number.isInteger(state.list) && (state.list as number) > 0 ? Number(state.list) : 0;
  if (ctx.watchSource === "moomoo" || ctx.watchSource === "alpaca") return [];
  if (ctx.watchSource === "webull") {
    return [
      {
        broker: "webull",
        readsPerMin: 4,
        dedupKey: `webull:watchlist:${list}`,
        words: "Watchlist Webull snapshot quotes (every 15 s)",
      },
    ];
  }
  if (ctx.schwabSignedIn) {
    return [
      {
        broker: "schwab",
        readsPerMin: 4,
        dedupKey: `schwab:watchlist:${list}`,
        words: "Watchlist batched Schwab quotes (every 15 s)",
      },
    ];
  }
  return [
    {
      broker: "ibkr",
      readsPerMin: 2,
      dedupKey: `ibkr:watchlist:${list}`,
      words: "Watchlist cached IBKR quotes (2 at a time)",
    },
  ];
}

export const REGISTRY: Record<PanelType, PanelEntry> = {
  watchlist: {
    id: "watchlist",
    name: "WATCHLIST",
    title: "Watchlists",
    n: 1,
    group: "GENERAL",
    description: "Symbol lists with last price and change.",
    sources: [],
    available: () => ({ ok: true }),
    cost: watchCost,
    minW: 180,
    minH: 120,
    many: true,
    linked: true,
    popPath: "/w/watchlists",
    make: null,
    cleanState: (s) => cleanState("watchlist", s),
    preview: watchPreview,
  },
  books: {
    id: "books",
    name: "BOOKS",
    title: "Books",
    n: 2,
    group: "TRADE",
    description: "Book mode, autonomy, equity and next-open intents.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 200,
    minH: 120,
    many: false,
    linked: false,
    popPath: "/w/books",
    make: null,
    cleanState: (s) => cleanState("books", s),
    preview: booksPreview,
  },
  chart: {
    id: "chart",
    name: "CHART",
    title: "Chart",
    n: 3,
    group: "QUOTE",
    description: "Candles, indicators, drawings and order box.",
    sources: [],
    available: () => ({ ok: true }),
    cost: chartCost,
    minW: 320,
    minH: 220,
    many: true,
    linked: true,
    popPath: "/w/chart",
    make: null,
    cleanState: (s) => cleanState("chart", s),
    preview: chartPreview,
  },
  orders: {
    id: "orders",
    name: "ORDERS AND POSITIONS",
    title: "Orders & Positions",
    n: 4,
    group: "TRADE",
    description: "Working/recent orders, cancel, and positions.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 280,
    minH: 120,
    many: false,
    linked: true,
    popPath: "/w/orders",
    make: null,
    cleanState: (s) => cleanState("orders", s),
    preview: ordersPreview,
  },
  news: {
    id: "news",
    name: "NEWS",
    title: "News",
    n: 5,
    group: "STOCK",
    description: "SEC filings and wire headlines.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 220,
    minH: 120,
    many: false,
    linked: true,
    popPath: "/w/news",
    make: null,
    cleanState: (s) => cleanState("news", s),
    preview: newsPreview,
  },
  askj: {
    id: "askj",
    name: "ASKJ",
    title: "ASKJ",
    n: 6,
    group: "GENERAL",
    description: "Ask Claude or run candlestick scans.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 240,
    minH: 160,
    many: false,
    linked: false,
    popPath: "/w/askj",
    make: null,
    cleanState: (s) => cleanState("askj", s),
    preview: askjPreview,
  },
  level2: {
    id: "level2",
    name: "LEVEL 2",
    title: "Level 2 & Tape",
    n: 7,
    group: "QUOTE",
    description: "Quote card, L2 order book depth, and Time & Sales tape.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 240,
    minH: 180,
    many: true,
    linked: true,
    popPath: "/w/level2",
    make: null,
    cleanState: (s) => cleanState("level2", s),
    preview: () =>
      sampleFrame(
        "LEVEL 2 · NVDA",
        h("div", { class: "small" }, h("span", { class: "up" }, "138.40 × 400"), " · ", h("span", { class: "down" }, "138.42 × 300")),
      ),
  },
  trade: {
    id: "trade",
    name: "QUICK TRADE",
    title: "Quick Trade",
    n: 8,
    group: "TRADE",
    description: "Webull-style Buy/Sell ticket synced to active broker and Level 2.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 240,
    minH: 220,
    many: true,
    linked: true,
    popPath: "/w/trade",
    make: null,
    cleanState: (s) => cleanState("trade", s),
    preview: () =>
      sampleFrame(
        "QUICK TRADE · WEBULL",
        h("div", { class: "small" }, h("span", { class: "up" }, "BUY"), " / ", h("span", { class: "down" }, "SELL"), " · Preview before Send"),
      ),
  },
  bots: {
    id: "bots",
    name: "BOT COMMAND",
    title: "Bot Command",
    n: 9,
    group: "TRADE",
    description: "Live bot steering, paper/live status, and Research backtests.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 240,
    minH: 200,
    many: false,
    linked: false,
    popPath: null,
    make: null,
    cleanState: (s) => cleanState("bots", s),
    preview: () =>
      sampleFrame(
        "BOT COMMAND",
        h("div", { class: "small" }, h("span", { class: "cyan" }, "bot1 · bot1_ai"), " · Live steer & Research"),
      ),
  },
  orderentry: {
    id: "orderentry",
    name: "ORDER ENTRY",
    title: "Order Entry",
    n: 10,
    group: "TRADE",
    description: "Webull-style horizontal order entry with bracket SL/TP, Trailing Stop, Quotes & Positions tabs.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 320,
    minH: 135,
    many: false,
    linked: true,
    popPath: null,
    make: null,
    cleanState: (s) => cleanState("orderentry", s),
    preview: () =>
      sampleFrame(
        "ORDER ENTRY · BRACKET",
        h("div", { class: "small" }, h("span", { class: "up" }, "BUY 100 LMT"), " · SL / TP / TRAIL · Preview first"),
      ),
  },
  quotes: {
    id: "quotes",
    name: "QUOTES",
    title: "Quotes",
    n: 11,
    group: "QUOTE",
    description: "Compact horizontal quote strip with day range, bid/ask, spread, volume, float & market cap.",
    sources: [],
    available: () => ({ ok: true }),
    cost: () => [],
    minW: 260,
    minH: 95,
    many: true,
    linked: true,
    popPath: null,
    make: null,
    cleanState: (s) => cleanState("quotes", s),
    preview: () =>
      sampleFrame(
        "QUOTES · NVDA",
        h("div", { class: "small" }, h("strong", {}, "148.50 "), h("span", { class: "down" }, "-6.57 (-4.24%)"), " · Vol 231.6M"),
      ),
  },
};

export function syncArea(
  a: Pick<Area, "id" | "col" | "row" | "colSpan" | "rowSpan" | "tabs"> & { active?: number; panel?: PanelType; link?: AreaLink; state?: Record<string, unknown> },
): Area {
  const active = Math.max(0, Math.min(a.tabs.length - 1, Number.isInteger(a.active) ? (a.active as number) : 0));
  const cur = a.tabs[active];
  return {
    id: a.id,
    col: a.col,
    row: a.row,
    colSpan: a.colSpan,
    rowSpan: a.rowSpan,
    tabs: a.tabs,
    active,
    panel: cur.panel,
    link: cur.link,
    state: cur.state,
  };
}

export function reconcileArea(a: Area): Area {
  if (!Array.isArray(a.tabs) || a.tabs.length === 0) {
    a.tabs = [{ id: "t1", panel: a.panel, link: a.link, state: a.state ?? {} }];
    a.active = 0;
    return a;
  }
  const idx = Math.max(0, Math.min(a.tabs.length - 1, Number.isInteger(a.active) ? a.active : 0));
  a.active = idx;
  if (a.tabs.length === 1) {
    if (a.panel && PANEL_TYPES.includes(a.panel)) a.tabs[0].panel = a.panel;
    if (a.link && AREA_LINKS.includes(a.link)) a.tabs[0].link = a.link;
    if (a.state && typeof a.state === "object") a.tabs[0].state = a.state;
  }
  a.panel = a.tabs[idx].panel;
  a.link = a.tabs[idx].link;
  a.state = a.tabs[idx].state;
  return a;
}

export function activeTabOf(a: Area): AreaTab {
  reconcileArea(a);
  return a.tabs[a.active];
}

const TRACK_RE = /^(\d{1,4}(\.\d{1,3})?)(fr|px)$/;
export function trackOk(t: unknown): t is string {
  if (typeof t !== "string") return false;
  const m = TRACK_RE.exec(t);
  if (!m) return false;
  const n = Number(m[1]);
  return m[3] === "fr" ? n > 0 && n <= 100 : n >= 40 && n <= 4000;
}

export const NAME_RE = /^[A-Za-z0-9 -]{1,30}$/;
export function isBuiltIn(name: string): boolean {
  return BUILT_IN_NAMES.some((b) => b.toLowerCase() === name.toLowerCase());
}
export function nameProblem(name: string): string | null {
  const len = codePoints(name);
  if (len < 1 || len > 30 || !NAME_RE.test(name) || name.trim() !== name) return "A name is 1 to 30 letters, digits, spaces or dashes.";
  if (isBuiltIn(name)) return `${name} is a built-in layout: pick another name.`;
  return null;
}

export type Read = { ok: true; doc: LayoutDoc; givenName?: string } | { ok: false; why: string };

export function parseLayoutJson(text: string): Read {
  if (typeof text !== "string") return { ok: false, why: "the file is not JSON" };
  if (overCodePoints(text, BODY_MAX)) return { ok: false, why: `it is over ${BODY_MAX / 1024} KB` };
  try {
    const raw: unknown = JSON.parse(text);
    const read = readLayout(raw);
    if (!read.ok) return read;
    const rawName = raw && typeof raw === "object" && !Array.isArray(raw) ? ownVal(raw as Record<string, unknown>, "name") : undefined;
    return typeof rawName === "string" ? { ...read, givenName: rawName } : read;
  } catch {
    return { ok: false, why: "the file is not JSON" };
  }
}

export function readLayout(raw: unknown): Read {
  const no = (why: string): Read => ({ ok: false, why });
  try {
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return no("it is not a layout");
    const guardWhy = guardUntrustedValue(raw);
    if (guardWhy) return no(guardWhy);
    let rawJson = "";
    try {
      rawJson = JSON.stringify(raw) ?? "";
    } catch {
      return no("it is not JSON");
    }
    if (overCodePoints(rawJson, BODY_MAX)) return no(`it is over ${BODY_MAX / 1024} KB`);
    const o = raw as Record<string, unknown>;
    const ver = ownVal(o, "version");
    if (typeof ver !== "number" || !Number.isInteger(ver)) return no("it has no version");
    if (ver > LAYOUT_VERSION) return no(`it is from a newer version (${ver})`);
    if (ver < 1) return no(`version ${ver} is not read`);
    const desc = ownVal(o, "description");
    if (desc !== undefined && (typeof desc !== "string" || overCodePoints(desc, DESC_MAX) || !plainText(desc)))
      return no(`its description is not plain text of at most ${DESC_MAX} characters`);
    const lk = ownVal(o, "locked");
    if (lk !== undefined && typeof lk !== "boolean") return no("its locked flag is not true or false");
    const rawCols = ownVal(o, "cols");
    const rawRows = ownVal(o, "rows");
    const tracks = (t: unknown) => Array.isArray(t) && t.length >= 1 && t.length <= TRACKS_MAX && t.every(trackOk);
    if (!tracks(rawCols) || !tracks(rawRows)) return no("its columns or rows are not sizes like 1fr or 250px");
    const cols = rawCols as string[];
    const rows = rawRows as string[];
    const rawAreas = ownVal(o, "areas");
    if (!Array.isArray(rawAreas) || rawAreas.length < 1 || rawAreas.length > AREAS_MAX) return no(`it has no panels, or more than ${AREAS_MAX}`);

    const taken = new Set<string>();
    const panelCounts: Record<string, number> = Object.create(null);
    let totalPanels = 0;
    const areas: Area[] = [];

    const readTabObj = (t0: unknown, label: string, ti: number): AreaTab | string => {
      if (!t0 || typeof t0 !== "object" || Array.isArray(t0)) return `${label} has a tab that is not an object`;
      const t = t0 as Record<string, unknown>;
      const rawPanel = ownVal(t, "panel");
      if (!PANEL_TYPES.includes(rawPanel as PanelType)) return `${label} is not a panel this terminal has`;
      const panel = rawPanel as PanelType;
      panelCounts[panel] = (panelCounts[panel] ?? 0) + 1;
      totalPanels++;
      const rawLink = ownVal(t, "link");
      const link = rawLink === undefined ? "desk" : rawLink;
      if (!AREA_LINKS.includes(link as AreaLink)) return `${label} has no link this terminal has`;
      const rawState = ownVal(t, "state");
      if (rawState !== undefined && (typeof rawState !== "object" || rawState === null || Array.isArray(rawState)))
        return `${label} has a state that is not read`;
      if (panel === "chart" && rawState && typeof rawState === "object") {
        const rawSettings = ownVal(rawState as Record<string, unknown>, "settings");
        if (rawSettings !== undefined && rawSettings !== null) {
          const probs = partialChartSettingsProblems(rawSettings);
          if (probs.length > 0) return `${label}: ${probs.join("; ")}`;
        }
      }
      const rawId = ownVal(t, "id");
      const id = typeof rawId === "string" && rawId.length > 0 && !overCodePoints(rawId, 16) && /^[A-Za-z0-9_-]+$/.test(rawId) ? rawId : `t${ti + 1}`;
      return { id, panel, link: link as AreaLink, state: cleanState(panel, rawState) };
    };

    for (const [i, a0] of (rawAreas as unknown[]).entries()) {
      const label = `panel ${i + 1}`;
      if (!a0 || typeof a0 !== "object" || Array.isArray(a0)) return no(`${label} is not an object`);
      const a = a0 as Record<string, unknown>;
      const int = (v: unknown, d: number) => (v === undefined ? d : Number.isInteger(v) ? (v as number) : NaN);
      const col = int(ownVal(a, "col"), NaN);
      const row = int(ownVal(a, "row"), NaN);
      const colSpan = int(ownVal(a, "colSpan"), 1);
      const rowSpan = int(ownVal(a, "rowSpan"), 1);
      if (![col, row, colSpan, rowSpan].every((v) => v >= 1) || col + colSpan - 1 > cols.length || row + rowSpan - 1 > rows.length)
        return no(`${label} sits outside the grid`);
      for (let c = col; c < col + colSpan; c++)
        for (let r = row; r < row + rowSpan; r++) {
          if (taken.has(`${c},${r}`)) return no(`${label} sits over another`);
          taken.add(`${c},${r}`);
        }

      let tabs: AreaTab[] = [];
      let active = 0;
      const rawTabs = ownVal(a, "tabs");
      if (ver === 1 && rawTabs === undefined) {
        const one = readTabObj({ id: "t1", panel: ownVal(a, "panel"), link: ownVal(a, "link"), state: ownVal(a, "state") }, label, 0);
        if (typeof one === "string") return no(one);
        tabs = [one];
        active = 0;
      } else {
        if (!Array.isArray(rawTabs) || rawTabs.length < 1 || rawTabs.length > TABS_MAX)
          return no(`${label} has no tabs, or more than ${TABS_MAX}`);
        const rawAct = ownVal(a, "active");
        const act = rawAct === undefined ? 0 : int(rawAct, NaN);
        if (!Number.isInteger(act) || act < 0 || act >= rawTabs.length) return no(`${label} has an active tab outside its tabs`);
        active = act;
        for (const [ti, rt] of rawTabs.entries()) {
          const parsed = readTabObj(rt, label, ti);
          if (typeof parsed === "string") return no(parsed);
          tabs.push(parsed);
        }
      }

      areas.push(syncArea({ id: `a${i + 1}`, col, row, colSpan, rowSpan, tabs, active }));
    }

    if (totalPanels > PANELS_MAX) return no(`it has more than ${PANELS_MAX} panels`);
    for (const [p, n] of Object.entries(panelCounts)) {
      const reg = REGISTRY[p as PanelType];
      if (!reg.many && n > 1) return no(`it has ${reg.name} more than once`);
    }

    const doc: LayoutDoc = {
      version: LAYOUT_VERSION,
      ...(typeof desc === "string" && desc ? { description: desc } : {}),
      ...(lk === true ? { locked: true } : {}),
      cols: [...cols],
      rows: [...rows],
      areas,
    };
    if (overCodePoints(JSON.stringify(doc), BODY_MAX)) {
      return no(`it is over ${BODY_MAX / 1024} KB`);
    }
    return { ok: true, doc };
  } catch {
    return no("the layout could not be read");
  }
}

export const UNREAD_WORDS = `Saved layout could not be read: showing ${HOME}`;

type AreaSeed = {
  panel: PanelType;
  col: number;
  row: number;
  colSpan: number;
  rowSpan: number;
  link: AreaLink;
  state: Record<string, unknown>;
};

const A = (panel: PanelType, col: number, row: number, o: Partial<AreaSeed> = {}): AreaSeed => ({
  panel,
  col,
  row,
  colSpan: 1,
  rowSpan: 1,
  link: "desk",
  state: {},
  ...o,
});
const view = (range: Range, size?: Size) => ({ range, size: size ?? PLAN[range].open });

function built(description: string, cols: string[], rows: string[], seeds: AreaSeed[]): LayoutDoc {
  return {
    version: LAYOUT_VERSION,
    description,
    cols,
    rows,
    areas: seeds.map((s, i) =>
      syncArea({
        id: `a${i + 1}`,
        col: s.col,
        row: s.row,
        colSpan: s.colSpan,
        rowSpan: s.rowSpan,
        tabs: [{ id: "t1", panel: s.panel, link: s.link, state: { ...s.state } }],
        active: 0,
      }),
    ),
  };
}

const stockLayout = (link: Link): LayoutDoc =>
  built("One stock: 2h 1m, daily 15m and Level 2. For a window of its own.", ["1fr"], ["1.25fr", "1fr", "0.8fr"], [
    A("chart", 1, 1, { link, state: view("1D", "1m") }),
    A("chart", 1, 2, { link, state: view("1D", "15m") }),
    A("level2", 1, 3, { link, state: { tab: "l2" } }),
  ]);

/** One stock's panels, `c` its first column: the chart over the ticket, Level 2 and the ladder. */
const stockSet = (c: number, link: AreaLink): AreaSeed[] => [
  A("chart", c, 1, { colSpan: 2, link, state: view("1D", "1m") }),
  A("trade", c, 2, { rowSpan: 2, link }),
  A("level2", c + 1, 2, { link, state: { tab: "l2" } }),
  A("level2", c + 1, 3, { link, state: { tab: "ladder" } }),
];
const SET_ROWS = ["1.16fr", "0.54fr", "0.7fr"];

export const BUILT_INS: Record<string, LayoutDoc> = {
  MAIN: built("One chart and one ticket. Everything else opens when you ask for it.", ["1fr", "312px"], ["1fr"], [A("chart", 1, 1), A("trade", 2, 1)]),
  READ: built(
    "Level 2 and the tape side by side, the symbol's news under them.",
    ["1.35fr", "1fr"],
    ["1.32fr", "1fr"],
    [A("level2", 1, 1, { state: { tab: "l2" } }), A("level2", 2, 1, { state: { tab: "tape" } }), A("news", 1, 2, { colSpan: 2 })],
  ),
  DESK: built(
    "Day Desk: watchlist left, full chart center, L2 & trade middle-right, news & ASKJ right.",
    ["235px", "2.1fr", "310px", "275px"],
    ["1fr", "1fr"],
    [
      A("watchlist", 1, 1, { rowSpan: 2 }),
      A("chart", 2, 1, { rowSpan: 2, link: "desk" }),
      A("level2", 3, 1, { link: "desk" }),
      A("trade", 3, 2, { link: "desk" }),
      A("news", 4, 1, { link: "desk" }),
      A("askj", 4, 2),
    ],
  ),
  "DUAL DESK": built(
    "Two independent synced trade setups side by side (Blue group left, Green group right).",
    ["1.4fr", "260px", "1.4fr", "260px"],
    ["1fr", "1fr"],
    [
      A("chart", 1, 1, { rowSpan: 2, link: "2" }),
      A("level2", 2, 1, { link: "2" }),
      A("trade", 2, 2, { link: "2" }),
      A("chart", 3, 1, { rowSpan: 2, link: "3" }),
      A("level2", 4, 1, { link: "3" }),
      A("trade", 4, 2, { link: "3" }),
    ],
  ),
  TRADE: built(
    "Large chart over orders, watchlist left, news right.",
    ["240px", "1fr", "320px"],
    ["1.6fr", "1fr"],
    [A("watchlist", 1, 1, { rowSpan: 2 }), A("chart", 2, 1), A("orders", 2, 2), A("news", 3, 1, { rowSpan: 2 })],
  ),
  DAY: built(
    "Single-screen Day Trader: watchlist, chart, order entry, quotes, orders, AskJ, L2 & trade.",
    ["210px", "1.45fr", "1.05fr", "310px"],
    ["2.35fr", "1.15fr", "0.75fr", "1.35fr"],
    [
      A("watchlist", 1, 1, { rowSpan: 4 }),
      A("chart", 2, 1, { colSpan: 2, state: view("1D", "1m") }),
      A("orderentry", 2, 2, { colSpan: 2 }),
      A("quotes", 2, 3),
      A("orders", 2, 4),
      A("askj", 3, 3, { rowSpan: 2 }),
      A("level2", 4, 1, { rowSpan: 2 }),
      A("trade", 4, 3, { rowSpan: 2 }),
    ],
  ),
  SWING: built(
    "Daily and weekly charts over news, watchlist left.",
    ["220px", "1fr", "1fr"],
    ["1.2fr", "1fr"],
    [A("watchlist", 1, 1, { rowSpan: 2 }), A("chart", 2, 1, { state: view("1Y", "1D") }), A("chart", 3, 1, { state: view("5Y", "1W") }), A("news", 2, 2, { colSpan: 2 })],
  ),
  "CHARTS 2x2": built(
    "Four charts (links 1, 2, 3, none) with watchlist.",
    ["200px", "1fr", "1fr"],
    ["1fr", "1fr"],
    [A("watchlist", 1, 1, { rowSpan: 2, link: "1" }), A("chart", 2, 1, { link: "1" }), A("chart", 3, 1, { link: "2" }), A("chart", 2, 2, { link: "3" }), A("chart", 3, 2, { link: "none" })],
  ),
  "CHARTS 3x3": built(
    "Nine charts in three linked rows.",
    ["1fr", "1fr", "1fr"],
    ["1fr", "1fr", "1fr"],
    [1, 2, 3].flatMap((r) => [1, 2, 3].map((c) => A("chart", c, r, { link: String(r) as Link }))),
  ),
  WATCHLISTS: built(
    "Large watchlist with chart and news on link 1.",
    ["1.3fr", "1fr"],
    ["1.2fr", "1fr"],
    [A("watchlist", 1, 1, { rowSpan: 2, link: "1" }), A("chart", 2, 1, { link: "1" }), A("news", 2, 2, { link: "1" })],
  ),
  ACCOUNT: built(
    "Books, orders and positions with one chart.",
    ["1fr", "1.4fr"],
    ["1fr", "1fr"],
    [A("books", 1, 1), A("chart", 1, 2), A("orders", 2, 1, { rowSpan: 2 })],
  ),
  RESEARCH: built(
    "Watchlist, chart, news and ASKJ side by side.",
    ["220px", "1.2fr", "1fr", "1fr"],
    ["1fr", "1fr"],
    [A("watchlist", 1, 1, { rowSpan: 2 }), A("chart", 2, 1, { rowSpan: 2 }), A("news", 3, 1, { rowSpan: 2 }), A("askj", 4, 1, { rowSpan: 2 })],
  ),
  "STOCK 1": stockLayout("1"),
  "STOCK 2": stockLayout("2"),
  "STOCK 3": stockLayout("3"),
  ORDER: built("The ticket and the price ladder, on the stock window pressed last.", ["1.2fr", "1fr"], ["1fr"], [
    A("trade", 1, 1, { link: "6" }),
    A("level2", 2, 1, { link: "6", state: { tab: "ladder" } }),
  ]),
  "DAY TRADE": built(
    "Three stocks, each a chart, a ticket, Level 2 and the ladder with one color of dot.",
    Array(6).fill("1fr"),
    SET_ROWS,
    DAY_LINKS.flatMap((l, i) => stockSet(1 + i * 2, l)),
  ),
  STOCK: built("One stock in a window of its own: chart, ticket, Level 2 and the ladder.", ["1fr", "1fr"], SET_ROWS, stockSet(1, "desk")),
};

export function copyDoc(d: LayoutDoc): LayoutDoc {
  const raw = JSON.parse(JSON.stringify(d)) as LayoutDoc;
  raw.areas = raw.areas.map((a) => reconcileArea(a));
  return raw;
}

export function structureOf(d: LayoutDoc): string {
  return JSON.stringify({
    locked: Boolean(d.locked),
    cols: d.cols,
    rows: d.rows,
    areas: d.areas.map((a) => {
      reconcileArea(a);
      return [a.col, a.row, a.colSpan, a.rowSpan, a.tabs.map((t) => [t.panel, t.link])];
    }),
  });
}

export function structureOfNoLock(d: LayoutDoc): string {
  return JSON.stringify({
    cols: d.cols,
    rows: d.rows,
    areas: d.areas.map((a) => {
      reconcileArea(a);
      return [a.col, a.row, a.colSpan, a.rowSpan, a.tabs.map((t) => [t.panel, t.link])];
    }),
  });
}

export function counts(d: LayoutDoc): { panels: number; charts: number } {
  let panels = 0;
  let charts = 0;
  for (const a of d.areas) {
    reconcileArea(a);
    for (const t of a.tabs) {
      panels++;
      if (t.panel === "chart") charts++;
    }
  }
  return { panels, charts };
}

export function totalPanels(d: LayoutDoc): number {
  return counts(d).panels;
}

export function nextAreaId(d: LayoutDoc): string {
  const used = new Set(d.areas.map((a) => a.id));
  for (let i = 1; i <= AREAS_MAX + 1; i++) {
    const id = `a${i}`;
    if (!used.has(id)) return id;
  }
  return `a${d.areas.length + 1}`;
}

export function nextTabId(a: Area): string {
  const used = new Set(a.tabs.map((t) => t.id));
  for (let i = 1; i <= TABS_MAX + 1; i++) {
    const id = `t${i}`;
    if (!used.has(id)) return id;
  }
  return `t${a.tabs.length + 1}`;
}

function mergeTrackPair(a: string, b: string): string {
  const fa = a.endsWith("fr") ? Number.parseFloat(a) : null;
  const fb = b.endsWith("fr") ? Number.parseFloat(b) : null;
  const round = (n: number) => String(Math.round(n * 1000) / 1000);
  if (fa !== null && fb !== null) return `${round(Math.min(100, Math.max(0.1, fa + fb)))}fr`;
  if (fa === null && fb === null) return `${Math.min(4000, Math.max(40, Math.round(Number.parseFloat(a) + Number.parseFloat(b))))}px`;
  return fa !== null ? a : b;
}

function collapseAxis(d: LayoutDoc, axis: "col" | "row") {
  const getTracks = () => (axis === "col" ? d.cols : d.rows);
  const pos = (a: Area) => (axis === "col" ? a.col : a.row);
  const span = (a: Area) => (axis === "col" ? a.colSpan : a.rowSpan);
  const setPos = (a: Area, v: number) => {
    if (axis === "col") a.col = v;
    else a.row = v;
  };
  const setSpan = (a: Area, v: number) => {
    if (axis === "col") a.colSpan = v;
    else a.rowSpan = v;
  };

  let changed = true;
  while (changed && getTracks().length > 1) {
    changed = false;
    const tracks = getTracks();
    for (let k = 1; k <= tracks.length; k++) {
      const coversK = d.areas.filter((a) => pos(a) <= k && pos(a) + span(a) - 1 >= k);
      if (coversK.length === 0) {
        tracks.splice(k - 1, 1);
        for (const a of d.areas) if (pos(a) > k) setPos(a, pos(a) - 1);
        changed = true;
        break;
      }
      if (k < tracks.length) {
        const coversNext = d.areas.filter((a) => pos(a) <= k + 1 && pos(a) + span(a) - 1 >= k + 1);
        if (coversK.length === coversNext.length && coversK.every((a) => coversNext.includes(a))) {
          tracks.splice(k - 1, 2, mergeTrackPair(tracks[k - 1], tracks[k]));
          for (const a of d.areas) {
            if (pos(a) > k) setPos(a, pos(a) - 1);
            else if (pos(a) <= k && pos(a) + span(a) - 1 >= k + 1) setSpan(a, span(a) - 1);
          }
          changed = true;
          break;
        }
      }
    }
  }
}

export function removeAreaFromDoc(d: LayoutDoc, areaId: string): boolean {
  if (d.areas.length <= 1) return false;
  const idx = d.areas.findIndex((a) => a.id === areaId);
  if (idx < 0) return false;
  const [gone] = d.areas.splice(idx, 1);
  const hNeighbor = d.areas.find((b) => b.row === gone.row && b.rowSpan === gone.rowSpan && (b.col + b.colSpan === gone.col || gone.col + gone.colSpan === b.col));
  if (hNeighbor) {
    if (hNeighbor.col + hNeighbor.colSpan === gone.col) hNeighbor.colSpan += gone.colSpan;
    else {
      hNeighbor.col = gone.col;
      hNeighbor.colSpan += gone.colSpan;
    }
  } else {
    const vNeighbor = d.areas.find((b) => b.col === gone.col && b.colSpan === gone.colSpan && (b.row + b.rowSpan === gone.row || gone.row + gone.rowSpan === b.row));
    if (vNeighbor) {
      if (vNeighbor.row + vNeighbor.rowSpan === gone.row) vNeighbor.rowSpan += gone.rowSpan;
      else {
        vNeighbor.row = gone.row;
        vNeighbor.rowSpan += gone.rowSpan;
      }
    }
  }
  collapseAxis(d, "col");
  collapseAxis(d, "row");
  return true;
}

export type SplitSide = "left" | "right" | "top" | "bottom";

export function splitAreaInDoc(
  d: LayoutDoc,
  targetId: string,
  side: SplitSide,
  tab: Omit<AreaTab, "id"> & { id?: string },
  targetRect?: { width: number; height: number },
): { ok: true; area: Area } | { ok: false; why: string } {
  const target = d.areas.find((a) => a.id === targetId);
  if (!target) return { ok: false, why: "Target area was not found." };
  if (d.areas.length >= AREAS_MAX) return { ok: false, why: `At most ${AREAS_MAX} areas in one layout.` };
  if (totalPanels(d) >= PANELS_MAX) return { ok: false, why: `At most ${PANELS_MAX} panels in one layout.` };

  const isCol = side === "left" || side === "right";
  const before = side === "left" || side === "top";
  reconcileArea(target);

  if (targetRect && targetRect.width > 0 && targetRect.height > 0) {
    const avail = isCol ? targetRect.width : targetRect.height;
    const tMin = Math.max(...target.tabs.map((t) => (isCol ? REGISTRY[t.panel].minW : REGISTRY[t.panel].minH)));
    const nMin = isCol ? REGISTRY[tab.panel].minW : REGISTRY[tab.panel].minH;
    if (avail < tMin + nMin) {
      return { ok: false, why: `Not enough room to split (${Math.round(avail)} px available, needs ${tMin + nMin} px).` };
    }
  }

  const span = isCol ? target.colSpan : target.rowSpan;
  const tracks = isCol ? d.cols : d.rows;
  if (span === 1 && tracks.length >= TRACKS_MAX) {
    return { ok: false, why: `At most ${TRACKS_MAX} ${isCol ? "columns" : "rows"} in one layout.` };
  }

  let newCol = target.col;
  let newRow = target.row;
  let newColSpan = target.colSpan;
  let newRowSpan = target.rowSpan;

  if (span >= 2) {
    const first = Math.floor(span / 2);
    const second = span - first;
    if (isCol) {
      if (before) {
        newCol = target.col;
        newColSpan = first;
        target.col = target.col + first;
        target.colSpan = second;
      } else {
        newCol = target.col + first;
        newColSpan = second;
        target.colSpan = first;
      }
    } else if (before) {
      newRow = target.row;
      newRowSpan = first;
      target.row = target.row + first;
      target.rowSpan = second;
    } else {
      newRow = target.row + first;
      newRowSpan = second;
      target.rowSpan = first;
    }
  } else {
    const at = isCol ? target.col : target.row;
    const cur = tracks[at - 1];
    let tA = "1fr";
    let tB = "1fr";
    if (cur.endsWith("fr")) {
      const half = Math.max(0.1, Math.round((Number.parseFloat(cur) / 2) * 1000) / 1000);
      tA = `${half}fr`;
      tB = `${half}fr`;
    } else {
      const px = Number.parseFloat(cur);
      if (px >= 160) {
        const h1 = Math.max(60, Math.floor(px / 2));
        tA = `${h1}px`;
        tB = `${Math.max(60, Math.round(px - h1))}px`;
      }
    }
    tracks.splice(at - 1, 1, tA, tB);
    for (const o of d.areas) {
      if (o === target) continue;
      const oPos = isCol ? o.col : o.row;
      const oSpan = isCol ? o.colSpan : o.rowSpan;
      if (oPos > at) {
        if (isCol) o.col++;
        else o.row++;
      } else if (oPos <= at && oPos + oSpan - 1 >= at) {
        if (isCol) o.colSpan++;
        else o.rowSpan++;
      }
    }
    if (isCol) {
      if (before) {
        newCol = at;
        target.col = at + 1;
      } else {
        target.col = at;
        newCol = at + 1;
      }
      newColSpan = 1;
      target.colSpan = 1;
    } else {
      if (before) {
        newRow = at;
        target.row = at + 1;
      } else {
        target.row = at;
        newRow = at + 1;
      }
      newRowSpan = 1;
      target.rowSpan = 1;
    }
  }

  const area = syncArea({
    id: nextAreaId(d),
    col: newCol,
    row: newRow,
    colSpan: newColSpan,
    rowSpan: newRowSpan,
    tabs: [{ id: tab.id ?? "t1", panel: tab.panel, link: tab.link, state: cleanState(tab.panel, tab.state) }],
    active: 0,
  });
  d.areas.push(area);
  return { ok: true, area };
}

export function encodeState(panel: PanelType, s: Record<string, unknown>): string | null {
  if (panel === "chart") {
    const base = [s.symbol ?? "", s.range ?? "", s.size ?? "", s.type ?? "", Array.isArray(s.inds) ? s.inds.join(",") : "", s.ext === true ? "1" : s.ext === false ? "0" : ""].join("~");
    const cs = encodeCompactSettings(s.settings as PartialChartSettings | undefined);
    const symLock = typeof s.symLock === "string" ? s.symLock : "";
    if (symLock) return `${base}~${cs}~${symLock}`;
    return cs ? `${base}~${cs}` : base;
  }
  if (panel === "watchlist") return s.list ? String(s.list) : null;
  if (panel === "news") {
    const symLock = typeof s.symLock === "string" ? s.symLock : "";
    return symLock ? `${s.filter ?? ""}~${s.symbol ?? ""}~${symLock}` : `${s.filter ?? ""}~${s.symbol ?? ""}`;
  }
  if (panel === "level2") {
    const symLock = typeof s.symLock === "string" ? s.symLock : "";
    if (symLock) return `${typeof s.tab === "string" ? s.tab : "both"}~${symLock}`;
    return typeof s.tab === "string" ? s.tab : null;
  }
  if (panel === "trade" || panel === "orderentry" || panel === "quotes") {
    const symLock = typeof s.symLock === "string" ? s.symLock : "";
    return symLock ? `~${symLock}` : null;
  }
  if (panel === "bots") return typeof s.mode === "string" ? s.mode : null;
  return null;
}

export function decodeState(panel: PanelType, v: string | null): Record<string, unknown> {
  if (!v) return {};
  const f = v.split("~");
  if (panel === "chart") {
    const [symbol, range, size, type, inds, ext, cs, symLock] = f;
    const settings = decodeCompactSettings(cs);
    return cleanState("chart", {
      symbol,
      range,
      size,
      type,
      inds: inds === undefined ? undefined : inds ? inds.split(",") : [],
      ext: ext === "1" ? true : ext === "0" ? false : undefined,
      ...(settings ? { settings } : {}),
      ...(symLock ? { symLock } : {}),
    });
  }
  if (panel === "watchlist") return cleanState("watchlist", { list: Number(v) });
  if (panel === "news") return cleanState("news", { filter: f[0], symbol: f[1], ...(f[2] ? { symLock: f[2] } : {}) });
  if (panel === "level2") return cleanState("level2", { tab: f[0], ...(f[1] ? { symLock: f[1] } : {}) });
  if (panel === "trade" || panel === "orderentry" || panel === "quotes") return cleanState(panel, { symLock: f[1] ?? f[0] });
  if (panel === "bots") return cleanState("bots", { mode: v });
  return {};
}

export function encodeArea(a: Area, activeState: Record<string, unknown>): string | null {
  reconcileArea(a);
  const tab = a.tabs[a.active];
  const st = encodeState(tab.panel, activeState);
  if (a.tabs.length <= 1) return st;
  return st ? `@${a.active}:${st}` : `@${a.active}`;
}

export function decodeArea(a: Area, v: string | null): { active: number; state: Record<string, unknown> } {
  reconcileArea(a);
  if (!v) return { active: a.active, state: {} };
  if (v.startsWith("@")) {
    const m = /^@(\d{1,2})(?::([\s\S]*))?$/.exec(v);
    if (!m) return { active: a.active, state: {} };
    const idx = Math.max(0, Math.min(a.tabs.length - 1, Number(m[1])));
    return { active: idx, state: decodeState(a.tabs[idx].panel, m[2] ?? null) };
  }
  return { active: a.active, state: decodeState(a.tabs[a.active].panel, v) };
}

const frOf = (t: string) => (t.endsWith("fr") ? Number(t.slice(0, -2)) : null);
const frSum = (tracks: string[]) => tracks.reduce((sum, t) => sum + (frOf(t) ?? 0), 0);
const frWords = (n: number) => `${Math.round(Math.max(0.001, n) * 1000) / 1000}fr`;

/** Moves the gap after track `i` by `delta` px; every other track keeps the size it has on the screen, `px`. */
export function resizeTracks(tracks: string[], px: number[], i: number, delta: number, mins: number[]): string[] {
  if (!(px[i] + px[i + 1] > 0)) return tracks;
  // One already under its smallest, as beside an open panel, can still give some.
  const least = (k: number) => (px[k] < mins[k] ? Math.min(px[k], 120) : mins[k]);
  const d = Math.min(Math.max(delta, least(i) - px[i]), px[i + 1] - least(i + 1));
  if (!d) return tracks;
  const now = px.map((x, k) => (k === i ? x + d : k === i + 1 ? x - d : x));
  const room = (sizes: number[]) => tracks.reduce((sum, t, k) => sum + (frOf(t) === null ? 0 : sizes[k]), 0);
  const before = room(px);
  const after = room(now);
  // Under 1 in all, fr tracks leave a blank strip.
  const old = frSum(tracks);
  const all = Math.max(1, old);
  return tracks.map((t, k) => {
    const fr = frOf(t);
    if (fr === null) return `${Math.max(40, Math.round(now[k]))}px`;
    if (k === i || k === i + 1) return after > 0 ? frWords((all * now[k]) / after) : t;
    return before > 0 && after > 0 ? frWords((fr * all * before) / (old * after)) : t;
  });
}

const SIZES_KEY = "ws.sizes";
const sizeSign = (d: LayoutDoc) => JSON.stringify([d.cols, d.rows]);
function keptSizes(): Record<string, { of: string; cols: string[]; rows: string[] }> {
  try {
    const v = JSON.parse(localStorage.getItem(SIZES_KEY) ?? "{}");
    return v && typeof v === "object" && !Array.isArray(v) ? v : {};
  } catch {
    return {};
  }
}
/** A layout with the sizes dragged in this browser, while it is still the one they were dragged on. */
export function withSizes(key: string, d: LayoutDoc): LayoutDoc {
  const k = keptSizes()[key];
  const good = (a: unknown, b: string[]) => Array.isArray(a) && a.length === b.length && a.every((t) => /^\d+(\.\d+)?(px|fr)$/.test(String(t)));
  return k?.of === sizeSign(d) && good(k.cols, d.cols) && good(k.rows, d.rows) ? { ...d, cols: [...k.cols], rows: [...k.rows] } : d;
}
/** Keeps the sizes `now` has for the layout `d`; its own are kept by keeping none. */
export function keepSizes(key: string, d: LayoutDoc, now: LayoutDoc): void {
  const all = keptSizes();
  delete all[key];
  if (sizeSign(now) !== sizeSign(d)) all[key] = { of: sizeSign(d), cols: now.cols, rows: now.rows };
  try {
    localStorage.setItem(SIZES_KEY, JSON.stringify(all));
  } catch {
    // Kept until the page is left.
  }
}

export function trackMins(d: LayoutDoc, axis: "col" | "row"): number[] {
  const n = axis === "col" ? d.cols.length : d.rows.length;
  const out = Array(n).fill(60);
  for (const a of d.areas) {
    reconcileArea(a);
    const span = axis === "col" ? a.colSpan : a.rowSpan;
    if (span !== 1) continue;
    const at = (axis === "col" ? a.col : a.row) - 1;
    for (const t of a.tabs) {
      const r = REGISTRY[t.panel];
      out[at] = Math.max(out[at], axis === "col" ? r.minW : r.minH);
    }
  }
  return out;
}

/** `from`: the narrowest window that has its columns; a narrower one is a single column. */
export function gridCss(d: LayoutDoc, open: Area | null = null, from = 1100): string {
  const track = (t: string) => (t.endsWith("fr") ? `minmax(0, ${t})` : t);
  // One saved with fr tracks under 1 in all fills its page again.
  const full = (tracks: string[]) => {
    const sum = frSum(tracks);
    return sum > 0 && sum < 1 ? tracks.map((t) => (frOf(t) === null ? t : frWords(frOf(t)! / sum))) : tracks;
  };
  d = { ...d, cols: full(d.cols), rows: full(d.rows) };
  const frs = d.rows.map((t) => (t.endsWith("fr") ? Number(t.slice(0, -2)) : 0));
  const sum = frs.reduce((x, y) => x + y, 0) || 1;
  const lines = [
    `.ws-grid.ws-lay { grid-template-columns: ${d.cols.map(track).join(" ")}; grid-template-rows: ${d.rows.map(track).join(" ")}; grid-template-areas: none; }`,
    ...d.areas.map((a) => `.ws-grid.ws-lay > [data-area="${a.id}"] { grid-area: ${a.row} / ${a.col} / span ${a.rowSpan} / span ${a.colSpan}; }`),
  ];
  if (open) {
    const inRow = (r: number) => r >= open.row && r < open.row + open.rowSpan;
    const rows = d.rows.map((t, i) => {
      const share = t.endsWith("fr") ? `calc((100vh - 48px) * ${(frs[i] / sum).toFixed(4)})` : t;
      return inRow(i + 1) ? `minmax(${share}, max-content)` : share;
    });
    const inCol = (c: number) => c >= open.col && c < open.col + open.colSpan;
    const each = Math.ceil(620 / open.colSpan);
    const cols = d.cols.map((t, i) => (inCol(i + 1) ? `minmax(${t.endsWith("px") ? `max(${t}, ${each}px)` : `${each}px`}, ${t.endsWith("fr") ? t : "max-content"})` : track(t)));
    lines.push(`#app.ob-open .ws-grid.ws-lay { grid-template-rows: ${rows.join(" ")}; grid-template-columns: ${cols.join(" ")}; }`);
  }
  return `@media (min-width: ${from}px) {\n${lines.map((l) => `  ${l}`).join("\n")}\n}`;
}

export interface Saved {
  name: string;
  doc: LayoutDoc | null;
  why?: string;
  description: string;
}
export interface Marks {
  starred: string[];
  hidden: string[];
}
export const NO_MARKS: Marks = { starred: [], hidden: [] };
const CACHE = "ws.layouts";

export function savedOf(rows: any[]): Saved[] {
  return (rows ?? []).map((r: any) => {
    const read = readLayout(r?.body);
    const name = String(r?.name ?? "");
    return read.ok ? { name, doc: read.doc, description: read.doc.description ?? "" } : { name, doc: null, why: read.why, description: "" };
  });
}

export function cacheLayouts(rows: any[], marks: Marks | null) {
  try {
    localStorage.setItem(CACHE, JSON.stringify({ rows, marks }));
  } catch {
  }
}

export function cachedLayouts(): { saved: Saved[]; marks: Marks | null } {
  try {
    const c = JSON.parse(localStorage.getItem(CACHE) ?? "null");
    return { saved: savedOf(Array.isArray(c?.rows) ? c.rows : []), marks: marksOf(c?.marks) };
  } catch {
    return { saved: [], marks: null };
  }
}

export function marksOf(m: any): Marks | null {
  if (!m || !Array.isArray(m.starred) || !Array.isArray(m.hidden)) return null;
  const names = (l: unknown[]) => l.filter((x): x is string => typeof x === "string");
  return { starred: names(m.starred), hidden: names(m.hidden) };
}

const has = (list: string[], name: string) => list.some((x) => x.toLowerCase() === name.toLowerCase());

export const ALWAYS_SHOWN = [HOME, "DESK"];

/** A built-in by its name, unless a layout was saved under that name before the built-in came: the saved one is meant. */
export function builtInNamed(saved: Saved[], name: string): string | null {
  const n = name.trim().toLowerCase();
  return saved.some((s) => s.name.toLowerCase() === n) ? null : (BUILT_IN_NAMES.find((b) => b.toLowerCase() === n) ?? null);
}

export function orderedNames(saved: Saved[], marks: Marks | null, shownOnly: boolean, open?: string): { name: string; builtIn: boolean; starred: boolean; shown: boolean }[] {
  const m = marks ?? NO_MARKS;
  const row = (name: string, builtIn: boolean) => {
    const always = ALWAYS_SHOWN.includes(name) || (open !== undefined && name.toLowerCase() === open.toLowerCase());
    return { name, builtIn, starred: has(m.starred, name), shown: always || !has(m.hidden, name) };
  };
  const group = (rows: ReturnType<typeof row>[]) => [...rows.filter((r) => r.starred), ...rows.filter((r) => !r.starred)];
  const all = [...group(BUILT_IN_NAMES.filter((n) => builtInNamed(saved, n)).map((n) => row(n, true))), ...group(saved.map((s) => row(s.name, false)))];
  return shownOnly ? all.filter((r) => r.shown) : all;
}

export function layoutWords(): string {
  const { saved, marks } = cachedLayouts();
  return "Layouts: " + orderedNames(saved, marks, true).map((r) => `${r.starred ? "★" : ""}${r.name}`).join(", ") + ". Type layout and a name to open one.";
}

export function findName(saved: Saved[], name: string): string | null {
  const n = name.trim().toLowerCase();
  return builtInNamed(saved, n) ?? saved.find((s) => s.name.toLowerCase() === n)?.name ?? null;
}

export interface ServerBudget {
  schwab?: {
    signed_in?: boolean;
    cooling?: string | null;
    own_limit?: number;
    ticket_reserved?: number;
    panel_ceiling?: number;
    used?: number;
    bars_used?: number;
    bars_limit?: number;
    rest_used?: number;
    rest_limit?: number;
    quote_used?: number;
    quote_room?: number;
    scanner_used?: number;
    scanner_limit?: number;
  };
  ibkr?: {
    used?: number;
    panel_ceiling?: number;
    quiet?: boolean;
  };
  webull?: {
    configured?: boolean;
    http_used?: number;
    http_limit?: number;
    panel_ceiling?: number;
    stream_connected?: boolean;
  };
  alpaca?: {
    scanner_used?: number;
    scanner_limit?: number;
  };
  webull_scanner?: {
    scanner_used?: number;
    scanner_limit?: number;
  };
  webull_copy?: {
    used?: number;
    limit?: number;
  };
}

export interface BrokerUsage {
  used: number;
  projected: number;
  serverUsed: number;
  ceiling: number;
  items: { areaId: string; panel: PanelType; words: string; readsPerMin: number; shared: boolean }[];
}

export interface WorkspaceBudget {
  schwab: BrokerUsage;
  ibkr: BrokerUsage;
  webull: BrokerUsage;
}

export function projectWorkspaceBudget(
  activePanels: { areaId: string; panel: PanelType; state: Record<string, unknown> }[],
  ctx: CostContext = {},
  srv?: ServerBudget | null,
  hidden = false,
): WorkspaceBudget {
  const mk = (ceiling: number, serverUsed: number): BrokerUsage => ({
    used: hidden ? serverUsed : serverUsed,
    projected: 0,
    serverUsed,
    ceiling,
    items: [],
  });
  const out: WorkspaceBudget = {
    schwab: mk(srv?.schwab?.panel_ceiling ?? SCHWAB_PANEL_CEILING, srv?.schwab?.used ?? 0),
    ibkr: mk(srv?.ibkr?.panel_ceiling ?? IBKR_PANEL_CEILING, srv?.ibkr?.used ?? 0),
    webull: mk(srv?.webull?.panel_ceiling ?? WEBULL_PANEL_CEILING, srv?.webull?.http_used ?? 0),
  };
  if (hidden) return out;

  const seen = new Set<string>();
  let schwabQuoteCharts = 0;
  for (const p of activePanels) {
    const rawCosts = REGISTRY[p.panel].cost(p.state, ctx);
    for (const c of rawCosts) {
      let key = c.dedupKey;
      if (key === "schwab:quote-batch:0") {
        const batchIdx = Math.floor(schwabQuoteCharts / SCHWAB_QUOTES_MAX);
        schwabQuoteCharts++;
        key = `schwab:quote-batch:${batchIdx}`;
      }
      const shared = seen.has(key);
      seen.add(key);
      const bucket = out[c.broker];
      if (!shared) bucket.projected += c.readsPerMin;
      bucket.items.push({ areaId: p.areaId, panel: p.panel, words: c.words, readsPerMin: shared ? 0 : c.readsPerMin, shared });
    }
  }
  for (const k of ["schwab", "ibkr", "webull"] as const) {
    out[k].used = Math.max(out[k].projected, out[k].serverUsed);
  }
  return out;
}

export interface ActivePanelSpec {
  areaId: string;
  panel: PanelType;
  state: Record<string, unknown>;
}

export interface BudgetRefusal {
  broker: "Schwab" | "IBKR" | "Webull";
  reason: string;
}

function collectDedupKeys(
  activePanels: { areaId: string; panel: PanelType; state: Record<string, unknown> }[],
  ctx: CostContext = {},
): Record<"schwab" | "ibkr" | "webull", Map<string, number>> {
  const out: Record<"schwab" | "ibkr" | "webull", Map<string, number>> = {
    schwab: new Map(),
    ibkr: new Map(),
    webull: new Map(),
  };
  let schwabQuoteCharts = 0;
  for (const p of activePanels) {
    const rawCosts = REGISTRY[p.panel].cost(p.state, ctx);
    for (const c of rawCosts) {
      let key = c.dedupKey;
      if (key === "schwab:quote-batch:0") {
        const batchIdx = Math.floor(schwabQuoteCharts / SCHWAB_QUOTES_MAX);
        schwabQuoteCharts++;
        key = `schwab:quote-batch:${batchIdx}`;
      }
      const m = out[c.broker];
      if (!m.has(key)) m.set(key, c.readsPerMin);
    }
  }
  return out;
}

/** Only IBKR's share stops a panel: the server paces the reads to Schwab and Webull itself and keeps the tickets' room,
 *  so past their share the page only says so ("budget full") and every panel stays. */
export function validateActivePanelsBudget(
  currentActive: ActivePanelSpec[],
  nextActive: ActivePanelSpec[],
  ctx: CostContext = {},
  srv?: ServerBudget | null,
): BudgetRefusal | null {
  const before = projectWorkspaceBudget(currentActive, ctx, srv, false);
  const after = projectWorkspaceBudget(nextActive, ctx, srv, false);
  const beforeKeys = collectDedupKeys(currentActive, ctx);
  const afterKeys = collectDedupKeys(nextActive, ctx);
  const names: Record<"schwab" | "ibkr" | "webull", "Schwab" | "IBKR" | "Webull"> = { schwab: "Schwab", ibkr: "IBKR", webull: "Webull" };
  for (const k of ["ibkr"] as const) {
    let newKeyCost = 0;
    for (const [key, cost] of afterKeys[k]) {
      if (!beforeKeys[k].has(key)) newKeyCost += cost;
    }
    if (newKeyCost <= 0) continue;
    const nextTotal = Math.max(after[k].projected, before[k].serverUsed + newKeyCost);
    if (nextTotal > after[k].ceiling) {
      return {
        broker: names[k],
        reason: `${names[k]} budget full (${nextTotal} / ${after[k].ceiling} reads/min): pause or close a panel first.`,
      };
    }
  }
  return null;
}

export function checkPanelBudgetDetail(
  activePanels: ActivePanelSpec[],
  candidate: { panel: PanelType; state: Record<string, unknown> },
  ctx: CostContext = {},
  srv?: ServerBudget | null,
): BudgetRefusal | null {
  return validateActivePanelsBudget(activePanels, [...activePanels, { areaId: "_new", ...candidate }], ctx, srv);
}

export function checkPanelBudget(
  activePanels: { areaId: string; panel: PanelType; state: Record<string, unknown> }[],
  candidate: { panel: PanelType; state: Record<string, unknown> },
  ctx: CostContext = {},
  srv?: ServerBudget | null,
): string | null {
  return checkPanelBudgetDetail(activePanels, candidate, ctx, srv)?.reason ?? null;
}

export function placeUnder(menu: HTMLElement, at: HTMLElement) {
  const r = at.getBoundingClientRect();
  const w = typeof window === "undefined" ? 1440 : window.innerWidth;
  // Over its button where there is no room under it.
  const tall = menu.offsetHeight;
  const up = typeof window !== "undefined" && r.bottom + 2 + tall > window.innerHeight && r.top > window.innerHeight - r.bottom;
  menu.style.top = `${Math.round(up ? Math.max(4, r.top - 2 - tall) : r.bottom + 2)}px`;
  menu.style.left = `${Math.max(4, Math.min(Math.round(r.left), w - 200))}px`;
}
