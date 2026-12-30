import { getWithin, post, errorOf } from "../api";
import { alpacaStatus, chartView, moomooStatus, schwabStatus, webullStatus, type ChartState, type ChartView } from "../chart";
import { linkControl, linkParam, setParams, symbolParam } from "../windows";
import { fromTop } from "./fromtop";
import { clear, fold, h, note } from "../ui";
import { haltLinesFor } from "../haltlines";
import { haltChip, haltList } from "../halts";
import { askjButton } from "../inplay";
import { addButton } from "../picks";
import { recordAbout, recordDot } from "../record";
import { rowMore, stockAt } from "../stockmenu";
import { say } from "../notices";
import { onScannerLive } from "../newsstream";
import { atMost, CHIME_MS, healthLight, hearLight, LiveRows, newAlerts } from "./live";
import { PATTERN_CHOICES, patternBotView, type PatternBotView } from "../patternbot";

type HodChartSize = "10s" | "1m" | "5m" | "15m" | "1h" | "1D";

function hodChartState(sz: HodChartSize): Partial<ChartState> {
  const map: Record<HodChartSize, { size: ChartState["size"]; range: ChartState["range"] }> = {
    "10s": { size: "10s" as ChartState["size"], range: "1D" },
    "1m": { size: "1m", range: "1D" },
    "5m": { size: "5m", range: "5D" },
    "15m": { size: "15m", range: "1M" },
    "1h": { size: "1h", range: "1M" },
    "1D": { size: "1D", range: "1Y" },
  };
  const pick = map[sz] ?? map["5m"];
  return { size: pick.size, range: pick.range, inds: ["volume", "vwap", "sessions"], ext: true };
}

export type HodWorkspaceTab = "dashboard" | "momentum" | "reversal" | "ranked" | "paperbot" | "classic";
export type HodStreamMode = "consolidated" | "unique";

export interface HodAlertEvent {
  id: number;
  timestamp_ms: number;
  symbol: string;
  price: number;
  volume: number;
  float_shares: number | null;
  /** Null while it is not known. */
  relative_volume_daily: number | null;
  relative_volume_5m_pct: number | null;
  gap_pct: number;
  change_from_close_pct: number;
  short_interest?: number | null;
  strategy: string;
  strategy_name: string;
  row_color: string;
  matched_strategies: string[];
  news?: { headline: string; published_at_ms: number; source: string } | null;
  news_freshness: "none" | "breaking" | "same_day";
}

export interface HodCollapsedRow {
  group_id: number;
  latest: HodAlertEvent;
  burst_count: number;
  burst_span_secs: number;
  is_group_update?: boolean;
  children: HodAlertEvent[];
  /** One row per symbol: every time it came up, newest first. */
  pops?: HodCollapsedRow[];
}

export interface ReversalAlertEvent {
  id: number;
  timestamp_ms: number;
  symbol: string;
  event: "new_high" | "new_low";
  event_label: string;
  price: number;
  rsi_2m: number | null;
  consec_1m: number;
  consec_5m: number;
  volume: number;
  float_shares: number | null;
  short_interest: number | null;
  relative_volume_daily: number | null;
  relative_volume_5m_pct: number | null;
  change_from_close_pct: number;
  strategy: string;
  strategy_name: string;
  row_color: string;
  news?: { headline: string; published_at_ms: number; source: string } | null;
  news_freshness: "none" | "breaking" | "same_day";
}

export interface ReversalCollapsedRow {
  group_id: number;
  latest: ReversalAlertEvent;
  burst_count: number;
  burst_span_secs: number;
  is_group_update?: boolean;
  children: ReversalAlertEvent[];
}

export interface JzEnrichment {
  symbol: string;
  score?: { met?: number; total?: number };
  missing?: string[];
  setup?: {
    macd?: { state?: string; label?: string };
    vwap?: { state?: string; label?: string };
    retest?: { state?: string; held?: boolean; label?: string | null };
  };
  caution?: {
    china_hk?: { flagged?: boolean; label?: string | null };
    fades_after_hours?: { flagged?: boolean; label?: string | null };
    buy_blocked?: { flagged?: boolean; label?: string | null };
  };
  reverse_split?: { recent_5d?: boolean; check?: boolean };
  news_lane?: { lane?: string; label?: string; headline?: string | null; source?: string | null; hours?: number | null };
  catalyst?: { kind?: string; label?: string } | null;
  float?: { state?: string; shares?: number | null };
  is_former_momo?: boolean;
  below_floor?: boolean;
}

export const HOD_STRATEGIES: { kind: string; short: string; name: string; color: string }[] = [
  { kind: "low_float_high_rel_vol", short: "LF High RVOL", name: "Low Float - High Rel Vol", color: "#23FF0A" },
  { kind: "low_float_med_rel_vol", short: "LF Med RVOL", name: "Low Float - Med Rel Vol", color: "#7DFF6B" },
  { kind: "low_float_high_rel_vol_over20", short: "LF $20+", name: "Low Float - High Rel Vol - Price $20+", color: "#00E676" },
  { kind: "low_float_volatility_hunter", short: "Vol Hunter", name: "Low Float Volatility Hunter", color: "#B2FF59" },
  { kind: "medium_float_high_rel_vol_under20", short: "MF <$20", name: "Medium Float - High Rel Vol - Price under $20", color: "#4FC3F7" },
  { kind: "medium_float_high_rel_vol_over20", short: "MF High $20+", name: "Medium Float - High Rel Vol - Price $20+", color: "#87D6F0" },
  { kind: "medium_float_med_rel_vol_over20", short: "MF Med $20+", name: "Medium Float - Med Rel Vol - Price $20+", color: "#B5E7F7" },
  { kind: "squeeze_up5_in5_min", short: "+5%/5m", name: "Squeeze Alert - Up 5% in 5min", color: "#FFF0BC" },
  { kind: "squeeze_up10_in10_min", short: "+10%/10m", name: "Squeeze Alert - Up 10% in 10min", color: "#00F9FF" },
  { kind: "squeeze52_wk_breakout", short: "52wk High", name: "Squeeze Alert - 52wk Breakout", color: "#FFD54F" },
  { kind: "former_momo_stock", short: "Former Momo", name: "Former Momo Stock", color: "#03FFBE" },
];

const STRATEGY_BY_NAME = new Map<string, (typeof HOD_STRATEGIES)[number]>(
  HOD_STRATEGIES.flatMap((s) => [
    [s.kind, s],
    [s.short.toLowerCase(), s],
    [s.name.toLowerCase(), s],
  ]),
);

export const COL_WIDTHS_KEY = "sc.hod.colwidths";
export const HOD_LAYOUT_KEY = "sc.hod.layout.v1";
export const HOD_VIEW_KEY = "sc.hod.view";
/** New alerts come live; this ask is for the rest of the page, and for when the live connection is down. */
const POLL_MS = 5000;
const POLL_WAIT_MS = 10_000;
const PAINT_MS = 250;
/** A press held longer than this no longer keeps the rows still. */
const PRESS_MS = 5000;
/** After a press lifts its click still has to land. */
const CLICK_MS = 50;
/** Times shown when a symbol's list is opened, before "Show all". */
const POPS_SHOWN = 10;

export interface HodPanelLayout {
  id: string;
  kind: "momentum" | "ranked";
  scanner?: string;
  /** Twelfths of the page, to a tenth. */
  cols: number;
  /** The width and height while a chart beside leaves the lists too little room for the usual places, once dragged there. */
  beside?: number;
  besideH?: number;
  rows: 1 | 2;
  heightPx: number;
  collapsed?: boolean;
}

type HodListSize = Pick<HodPanelLayout, "cols" | "heightPx" | "beside" | "besideH">;

export interface HodLayoutState {
  locked: boolean;
  dashPanels: HodPanelLayout[];
  /** A width was dragged: the usual widths no longer adapt to the window. */
  sized?: true;
  rankedOrder: string[];
  rankedSizes: Record<string, HodListSize>;
  rankedCollapsed: Record<string, boolean>;
  /** The picked stock's chart: where it stands by the lists, and its size once dragged. */
  chartSide: ChartSide;
  drawerWidthPx: number | null;
  chartHeightPx: number | null;
}

const CHART_SIDES = ["right", "left", "top", "bottom"] as const;
export type ChartSide = (typeof CHART_SIDES)[number];
const CHART_MIN_W = 300;
const CHART_MIN_H = 160;
/** What the lists keep beside a chart, and the width from which there is room for both. */
const LISTS_MIN_W = 320;
const BESIDE_MIN_W = 760;
/** Two small lists still fit beside each other. */
const TWO_LISTS_W = 600;
/** The bar between them. */
const SPLIT_W = 10;

/** As far as a list may be dragged: a tall monitor stood on its end. */
const TALLEST = 4000;
/** The heights nobody chose: such lists fill the window, and are never lower than this. */
const MAIN_H = 560;
const HALF_H = 276;
/** The grid's columns, ten to a twelfth of the page, so that an edge follows the pointer. */
const TRACKS = 120;
const LEAST_TRACKS = 30;
const CARD_GAP = 12;

function clampInt(raw: unknown, min: number, max: number, fallback: number): number {
  const n = typeof raw === "number" ? raw : Number(raw);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(min, Math.min(max, Math.round(n)));
}

function clampCols(raw: unknown, fallback: number): number {
  return clampInt(typeof raw === "number" ? raw * 10 : Number.NaN, LEAST_TRACKS, TRACKS, fallback * 10) / 10;
}

/** What was dragged beside a chart, if anything. */
const besideOf = (p: { beside?: unknown; besideH?: unknown }): Pick<HodPanelLayout, "beside" | "besideH"> => ({
  ...(p.beside ? { beside: clampCols(p.beside, 6) } : {}),
  ...(p.besideH ? { besideH: clampInt(p.besideH, 180, TALLEST, HALF_H) } : {}),
});
const sizeOf = (p: HodListSize): HodListSize => ({ cols: p.cols, heightPx: p.heightPx, ...besideOf(p) });

/** The chart's box in a page this wide and a window this high: as dragged, else half the page and wider than it is tall. */
export function chartBoxOf(state: Pick<HodLayoutState, "chartSide" | "drawerWidthPx" | "chartHeightPx">, pageW: number, windowH: number): { side: ChartSide; w: number; h: number; lists: number } {
  const across = state.chartSide === "top" || state.chartSide === "bottom";
  const beside = !across && pageW >= BESIDE_MIN_W;
  const side = across || beside ? state.chartSide : state.chartSide === "left" ? "top" : "bottom";
  const w = beside ? Math.round(Math.max(CHART_MIN_W, Math.min(state.drawerWidthPx ?? pageW / 2, pageW - LISTS_MIN_W - SPLIT_W))) : pageW;
  const auto = beside ? Math.min(w * 0.6, windowH - 320) : windowH * 0.34;
  const h = Math.round(Math.max(CHART_MIN_H, Math.min(state.chartHeightPx ?? Math.max(240, auto), windowH - 160)));
  return { side, w, h, lists: beside ? pageW - w - SPLIT_W : pageW };
}

export function defaultHodLayout(): HodLayoutState {
  return {
    locked: true,
    dashPanels: [
      { id: "momentum", kind: "momentum", cols: 8, rows: 2, heightPx: MAIN_H },
      { id: "ranked-1", kind: "ranked", scanner: "five_pillars", cols: 4, rows: 1, heightPx: HALF_H },
      { id: "ranked-2", kind: "ranked", scanner: "top_gainers", cols: 4, rows: 1, heightPx: HALF_H },
    ],
    rankedOrder: [],
    rankedSizes: {},
    rankedCollapsed: {},
    chartSide: "right",
    drawerWidthPx: null,
    chartHeightPx: null,
  };
}

export function loadHodLayout(): HodLayoutState {
  const base = defaultHodLayout();
  try {
    const rawText = localStorage.getItem(HOD_LAYOUT_KEY);
    if (!rawText) return base;
    // One list had another key in layouts saved before.
    const raw = JSON.parse(rawText.replaceAll('"ross_five_pillars"', '"five_pillars"'));
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return base;

    const locked = typeof raw.locked === "boolean" ? raw.locked : true;
    const chartSide = CHART_SIDES.find((x) => x === raw.chartSide) ?? base.chartSide;
    const dragged = (v: unknown, min: number) => (typeof v === "number" && Number.isFinite(v) ? clampInt(v, min, TALLEST, min) : null);
    // 480 was every chart's width before anyone could choose.
    const drawerWidthPx = raw.drawerWidthPx === 480 ? null : dragged(raw.drawerWidthPx, CHART_MIN_W);
    const chartHeightPx = dragged(raw.chartHeightPx, CHART_MIN_H);

    const seenIds = new Set<string>();
    const dashPanels: HodPanelLayout[] = [];
    if (Array.isArray(raw.dashPanels)) {
      for (const item of raw.dashPanels) {
        if (!item || typeof item !== "object") continue;
        const id = typeof item.id === "string" ? item.id.trim() : "";
        if (!id || seenIds.has(id)) continue;
        const kind: "momentum" | "ranked" = item.kind === "momentum" ? "momentum" : "ranked";
        seenIds.add(id);
        const cols = clampCols(item.cols, kind === "momentum" ? 8 : 4);
        const heightPx = clampInt(item.heightPx, 180, TALLEST, kind === "momentum" ? MAIN_H : HALF_H);
        const rows: 1 | 2 = item.rows === 2 && cols < 12 ? 2 : 1;
        const panel: HodPanelLayout = { id, kind, cols, rows, heightPx, ...besideOf(item) };
        if (item.collapsed === true) panel.collapsed = true;
        if (kind === "ranked") {
          panel.scanner = typeof item.scanner === "string" && item.scanner.trim() ? item.scanner.trim() : "top_gainers";
        }
        dashPanels.push(panel);
      }
    }
    if (!dashPanels.some((p) => p.kind === "momentum")) {
      const mom = base.dashPanels[0];
      if (!seenIds.has(mom.id)) dashPanels.unshift(mom);
      else dashPanels.unshift({ ...mom, id: "momentum-main" });
    }
    if (!dashPanels.length) dashPanels.push(...base.dashPanels);

    const seenOrder = new Set<string>();
    const rankedOrder: string[] = [];
    if (Array.isArray(raw.rankedOrder)) {
      for (const k of raw.rankedOrder) {
        const s = typeof k === "string" ? k.trim() : "";
        if (s && !seenOrder.has(s)) {
          seenOrder.add(s);
          rankedOrder.push(s);
        }
      }
    }

    const rankedSizes: Record<string, HodListSize> = {};
    if (raw.rankedSizes && typeof raw.rankedSizes === "object" && !Array.isArray(raw.rankedSizes)) {
      for (const [k, v] of Object.entries(raw.rankedSizes)) {
        if (!k || !v || typeof v !== "object") continue;
        const sz = v as { cols?: unknown; heightPx?: unknown; beside?: unknown; besideH?: unknown };
        rankedSizes[k] = {
          cols: clampCols(sz.cols, 4),
          heightPx: clampInt(sz.heightPx, 180, TALLEST, 320),
          ...besideOf(sz),
        };
      }
    }

    const rankedCollapsed: Record<string, boolean> = {};
    if (raw.rankedCollapsed && typeof raw.rankedCollapsed === "object" && !Array.isArray(raw.rankedCollapsed)) {
      for (const [k, v] of Object.entries(raw.rankedCollapsed)) {
        if (k && v === true) rankedCollapsed[k] = true;
      }
    }

    return { locked, dashPanels, ...(raw.sized === true ? { sized: true as const } : {}), rankedOrder, rankedSizes, rankedCollapsed, chartSide, drawerWidthPx, chartHeightPx };
  } catch {
    return base;
  }
}

export function saveHodLayout(state: HodLayoutState): void {
  try {
    localStorage.setItem(HOD_LAYOUT_KEY, JSON.stringify(state));
  } catch {
  }
}

export function moveHodItem<T>(
  list: readonly T[],
  fromIdx: number,
  toIdx: number,
  position: "before" | "after" = "before",
): T[] {
  const copy = [...list];
  if (
    fromIdx < 0 ||
    fromIdx >= copy.length ||
    toIdx < 0 ||
    toIdx >= copy.length ||
    fromIdx === toIdx
  ) {
    return copy;
  }
  const [item] = copy.splice(fromIdx, 1);
  const adj = fromIdx < toIdx ? toIdx - 1 : toIdx;
  const insertAt = Math.max(0, Math.min(copy.length, position === "after" ? adj + 1 : adj));
  copy.splice(insertAt, 0, item);
  return copy;
}

export function orderedRankedMetas<T extends { kind: string }>(
  metas: readonly T[],
  savedOrder: readonly string[],
): T[] {
  const byKind = new Map<string, T>();
  for (const m of metas) byKind.set(m.kind, m);
  const out: T[] = [];
  const used = new Set<string>();
  for (const kind of savedOrder) {
    const m = byKind.get(kind);
    if (m && !used.has(kind)) {
      used.add(kind);
      out.push(m);
    }
  }
  for (const m of metas) {
    if (!used.has(m.kind)) {
      used.add(m.kind);
      out.push(m);
    }
  }
  return out;
}

export function resizeHodPanel(
  panel: HodPanelLayout,
  next: { cols?: number; beside?: number; besideH?: number; rows?: number; heightPx?: number },
): HodPanelLayout {
  const cols = clampCols(next.cols ?? panel.cols, panel.cols);
  const heightPx = clampInt(next.heightPx ?? panel.heightPx, 180, TALLEST, panel.heightPx);
  const rows: 1 | 2 = cols === 12 ? 1 : next.rows === 2 ? 2 : next.rows === 1 ? 1 : panel.rows;
  return { ...panel, cols, rows, heightPx, ...besideOf(next) };
}

/** From here a number is strong and stands in bold: % up, times the usual volume, % of it in five minutes. A float is strong up to its number. */
const STRONG = { chg: 50, rvol: 10, rvol5m: 2000, float: 5_000_000 };

export function strong(kind: keyof typeof STRONG, v: number | null | undefined): string {
  if (typeof v !== "number" || !Number.isFinite(v)) return "";
  return (kind === "float" ? v <= STRONG.float : v >= STRONG[kind]) ? " strong" : "";
}

const timesCell = (v: number | null | undefined) => (typeof v === "number" ? `${v.toFixed(1)}x` : "—");
const pctWords = (v: number | null | undefined) => (typeof v === "number" ? `${Math.round(v)}%` : "—");
const pctCell = (v: number) => h("td", { class: `r nowrap ${v > 0 ? "up" : v < 0 ? "down" : ""}${strong("chg", v)}` }, `${v >= 0 ? "+" : ""}${v.toFixed(1)}%`);

/** Collapse same-symbol alerts arriving within `windowSecs` seconds into burst groups (newest first). */
export function collapseBursts(events: HodAlertEvent[], windowSecs = 6): HodCollapsedRow[] {
  const ordered = [...events].sort((a, b) => a.timestamp_ms - b.timestamp_ms);
  const windowMs = Math.max(0, windowSecs) * 1000;
  const activeBySym = new Map<string, HodCollapsedRow & { firstMs: number; lastMs: number }>();
  const groups: (HodCollapsedRow & { firstMs: number; lastMs: number })[] = [];

  for (const ev of ordered) {
    const sym = ev.symbol.toUpperCase();
    const cur = activeBySym.get(sym);
    if (cur && ev.timestamp_ms - cur.lastMs <= windowMs) {
      cur.lastMs = ev.timestamp_ms;
      cur.children.unshift(ev);
      const merged = new Set([...cur.latest.matched_strategies, ...(ev.matched_strategies.length ? ev.matched_strategies : [ev.strategy])]);
      cur.latest = {
        ...ev,
        matched_strategies: [...merged],
      };
      cur.burst_count = cur.children.length;
      cur.burst_span_secs = Math.max(1, Math.floor((cur.lastMs - cur.firstMs) / 1000));
    } else {
      const strategies = ev.matched_strategies.length ? ev.matched_strategies : [ev.strategy];
      const next: HodCollapsedRow & { firstMs: number; lastMs: number } = {
        group_id: ev.id,
        latest: { ...ev, matched_strategies: [...strategies] },
        burst_count: 1,
        burst_span_secs: 0,
        children: [ev],
        firstMs: ev.timestamp_ms,
        lastMs: ev.timestamp_ms,
      };
      activeBySym.set(sym, next);
      groups.push(next);
    }
  }

  return groups
    .sort((a, b) => b.lastMs - a.lastMs || b.group_id - a.group_id)
    .map(({ firstMs: _f, lastMs: _l, ...rest }) => rest);
}

/** Every alert as it came, or one row per symbol that keeps each time it came up in `pops`. */
export function applyHodViewMode(rows: HodCollapsedRow[], mode: HodStreamMode): HodCollapsedRow[] {
  if (mode === "consolidated") return rows;
  const newestFirst = (a: HodCollapsedRow, b: HodCollapsedRow) => b.latest.timestamp_ms - a.latest.timestamp_ms || b.group_id - a.group_id;
  const bySym = new Map<string, HodCollapsedRow[]>();
  for (const r of rows) {
    const sym = r.latest.symbol.toUpperCase();
    const list = bySym.get(sym);
    if (list) list.push(r);
    else bySym.set(sym, [r]);
  }
  return [...bySym.values()]
    .map((list) => {
      const pops = list.sort(newestFirst);
      return {
        ...pops[0],
        burst_count: pops.reduce((n, p) => n + p.burst_count, 0),
        children: pops.flatMap((p) => p.children),
        pops,
      };
    })
    .sort(newestFirst);
}

function splitCsvLine(line: string): string[] {
  const out: string[] = [];
  let cur = "";
  let inQ = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (inQ) {
      if (ch === '"' && line[i + 1] === '"') {
        cur += '"';
        i++;
      } else if (ch === '"') {
        inQ = false;
      } else {
        cur += ch;
      }
    } else if (ch === '"') {
      inQ = true;
    } else if (ch === ",") {
      out.push(cur);
      cur = "";
    } else {
      cur += ch;
    }
  }
  out.push(cur);
  return out;
}

/** Parse either exported JZ HOD CSV or Day Trade Dash CSV exports for client-side replay. */
export function parseHodCsv(csvText: string): HodAlertEvent[] {
  const lines = csvText.split(/\r?\n/).filter((l) => l.trim().length > 0);
  if (lines.length < 2) return [];
  const header = splitCsvLine(lines[0]).map((h) => h.trim().toLowerCase());
  const idx = (names: string[]) => header.findIndex((h) => names.some((n) => h === n || h.includes(n)));

  const cSym = idx(["symbol", "ticker"]);
  const cPrice = idx(["price", "last"]);
  const cVol = idx(["volume", "vol"]);
  const cFloat = idx(["float_shares", "float"]);
  const cRvol = idx(["relative_volume_daily", "rel vol (daily)", "relvol", "daily_rvol"]);
  const cRvol5 = idx(["relative_volume_5m_pct", "rel vol (5 min)", "rvol_5m"]);
  const cGap = idx(["gap_pct", "gap"]);
  const cChg = idx(["change_from_close_pct", "change from close", "change_pct", "chg"]);
  const cStrat = idx(["strategy", "strategies"]);
  const cMatched = idx(["matched_strategies"]);
  const cTs = idx(["timestamp_ms", "time_et", "time"]);
  const cNews = idx(["headline", "news"]);
  const cFresh = idx(["news_freshness"]);
  if (cSym < 0) return [];

  const numAt = (cols: string[], i: number): number => {
    if (i < 0 || i >= cols.length) return 0;
    const raw = cols[i].replace(/[,%$x+]/gi, "").trim();
    if (!raw) return 0;
    const upper = raw.toUpperCase();
    const mult = upper.endsWith("B") ? 1e9 : upper.endsWith("M") ? 1e6 : upper.endsWith("K") ? 1e3 : 1;
    const n = Number(upper.replace(/[BMK]$/, ""));
    return Number.isFinite(n) ? n * mult : 0;
  };

  const baseDay = Date.now();
  const events: HodAlertEvent[] = [];
  for (let rowIdx = 1; rowIdx < lines.length; rowIdx++) {
    const cols = splitCsvLine(lines[rowIdx]);
    const sym = (cols[cSym] ?? "").trim().toUpperCase();
    if (!sym || !/^[A-Z0-9.\-]{1,12}$/.test(sym)) continue;
    const stratRaw = (cols[cStrat] ?? "").trim();
    const foundStrat = STRATEGY_BY_NAME.get(stratRaw.toLowerCase()) ?? HOD_STRATEGIES[0];
    const matchedRaw = cMatched >= 0 ? (cols[cMatched] ?? "").split("|").map((x) => x.trim()).filter(Boolean) : [];
    const matched = matchedRaw.length
      ? matchedRaw.map((m) => STRATEGY_BY_NAME.get(m.toLowerCase())?.kind ?? m)
      : [foundStrat.kind];

    let tsMs = baseDay + rowIdx * 1000;
    if (cTs >= 0) {
      const rawTs = (cols[cTs] ?? "").trim();
      const n = Number(rawTs);
      if (Number.isFinite(n) && n > 1_000_000_000_000) tsMs = n;
      else {
        const m = /(\d{1,2}):(\d{2}):(\d{2})/.exec(rawTs);
        if (m) tsMs = baseDay + (Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3])) * 1000;
      }
    }

    const floatVal = cFloat >= 0 ? numAt(cols, cFloat) : 0;
    const headline = cNews >= 0 ? (cols[cNews] ?? "").trim() : "";
    const freshRaw = cFresh >= 0 ? (cols[cFresh] ?? "").trim().toLowerCase() : "";
    const news_freshness: "none" | "breaking" | "same_day" =
      freshRaw === "breaking" ? "breaking" : freshRaw === "same_day" || headline ? "same_day" : "none";

    events.push({
      id: rowIdx,
      timestamp_ms: tsMs,
      symbol: sym,
      price: numAt(cols, cPrice),
      volume: Math.round(numAt(cols, cVol)),
      float_shares: floatVal > 0 ? Math.round(floatVal) : null,
      relative_volume_daily: cols[cRvol]?.trim() ? numAt(cols, cRvol) : null,
      relative_volume_5m_pct: cols[cRvol5]?.trim() ? numAt(cols, cRvol5) : null,
      gap_pct: numAt(cols, cGap),
      change_from_close_pct: numAt(cols, cChg),
      strategy: foundStrat.kind,
      strategy_name: stratRaw || foundStrat.name,
      row_color: foundStrat.color,
      matched_strategies: matched,
      news: headline ? { headline, published_at_ms: tsMs, source: "CSV" } : null,
      news_freshness,
    });
  }
  return events;
}

export function mergeJzEnrichment(sym: string, map: Record<string, JzEnrichment> | undefined): JzEnrichment | null {
  return map?.[sym.toUpperCase()] ?? null;
}

export function hasActiveCaution(jz: JzEnrichment | null): boolean {
  if (!jz) return false;
  return Boolean(
    jz.caution?.china_hk?.flagged ||
      jz.caution?.fades_after_hours?.flagged ||
      jz.caution?.buy_blocked?.flagged ||
      jz.reverse_split?.recent_5d ||
      jz.reverse_split?.check,
  );
}

const fmtFloat = (f: number | null | undefined) => {
  if (typeof f !== "number" || !Number.isFinite(f) || f <= 0) return "Check Filings";
  if (f >= 1e9) return `${(f / 1e9).toFixed(2)}B`;
  if (f >= 1e6) return `${(f / 1e6).toFixed(1)}M`;
  if (f >= 1e3) return `${(f / 1e3).toFixed(0)}K`;
  return String(Math.round(f));
};

const fmtVol = (v: number | null | undefined) => {
  if (typeof v !== "number" || !Number.isFinite(v) || v <= 0) return "—";
  if (v >= 1e6) return `${(v / 1e6).toFixed(2)}M`;
  if (v >= 1e3) return `${(v / 1e3).toFixed(0)}K`;
  return String(Math.round(v));
};

const fmtEt = (ms: number) => {
  try {
    return new Date(ms).toLocaleTimeString("en-US", { timeZone: "America/New_York", hour12: true });
  } catch {
    return new Date(ms).toTimeString().slice(0, 8);
  }
};

function playHodChime() {
  try {
    const AudioCtx = window.AudioContext || (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return;
    const ctx = new AudioCtx();
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "triangle";
    osc.frequency.setValueAtTime(740, ctx.currentTime);
    osc.frequency.exponentialRampToValueAtTime(1046, ctx.currentTime + 0.08);
    gain.gain.setValueAtTime(0.06, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.14);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.15);
    setTimeout(() => void ctx.close(), 300);
  } catch {
  }
}

export function hodScannerView(
  root: HTMLElement,
  opts: {
    initialSymbol?: string;
    onOpenClassic: (sym?: string) => void;
    onTabChange?: (tab: HodWorkspaceTab) => void;
    /** The Find window: one list at a time under one row, and what is used less in the window's own "⋯". */
    find?: { more: (...parts: HTMLElement[]) => void; picked: (symbol: string) => void };
  },
) {
  const find = opts.find;
  let tab: HodWorkspaceTab = find ? "momentum" : "dashboard";
  /** The ranked list Find shows in place of the alerts. */
  let findList = "";
  let streamMode: HodStreamMode = localStorage.getItem(HOD_VIEW_KEY) === "consolidated" ? "consolidated" : "unique";
  let soundOn = localStorage.getItem("sc.hod.sound") !== "0";
  const enabledStrats = new Set<string>(HOD_STRATEGIES.map((s) => s.kind));
  let filterFivePillars = false;
  let filterFreshNews = false;
  let filterHideCautions = false;
  let filterVolSurge = false;
  let filterPattern = "off";
  let filterPatternTf: "both" | "1m" | "5m" = "both";
  let pbView: PatternBotView | null = null;
  let sortCol = "time";
  let sortAsc = false;
  let layout: HodLayoutState = loadHodLayout();
  let nextRankedSeq =
    1 +
    Math.max(
      2,
      ...layout.dashPanels.map((p) => {
        const m = /^ranked-(\d+)$/.exec(p.id);
        return m ? Number(m[1]) : 0;
      }),
    );
  let selectedSym = (opts.initialSymbol ?? "").trim().toUpperCase();
  let inspectSize: HodChartSize = "5m";
  let inspectView: ChartView | null = null;
  const inspectRec = recordDot("");
  let inspectChartFor = "";
  let inspectChartSize: HodChartSize = "5m";
  let expandedGroups = new Set<number>();
  let expandedRevGroups = new Set<number>();
  const expandedSyms = new Set<string>();
  const fullSyms = new Set<string>();
  let stopped = false;
  let isInteracting = false;
  let pendingPollRender = false;
  let pollInFlight = false;
  let pollSeq = 0;
  let pressedAt = 0;
  let lastDrawerKey = "";
  let activeCleanup: (() => void) | null = null;

  let data: any = null;
  let replayEvents: HodAlertEvent[] | null = null;
  let replayIdx = 0;
  let replayPlaying = false;
  let replayTimer: number | undefined;
  let pollTimer: number | undefined;

  let colWidths: Record<string, number> = {};
  try {
    colWidths = JSON.parse(localStorage.getItem(COL_WIDTHS_KEY) ?? "{}") ?? {};
  } catch {
    colWidths = {};
  }

  const replayHost = h("div", { class: "hod-replay", hidden: true });
  const bodyHost = h("div", { class: "hod-body" });
  const drawerHost = h("aside", { class: "hod-drawer", hidden: !selectedSym });
  const msgHost = h("div", { class: "hod-msg" });
  const chartContainer = h("div", { class: "hod-drawer-chart" });
  const layoutEl = h("div", { class: "hod-layout" }, bodyHost, find ? null : sizer("hod-split", "drawerWidthPx", (dx, _dy, from) => from.w + (layout.chartSide === "left" ? dx : -dx)), drawerHost);
  const chartFoot = find ? null : sizer("hod-chart-foot", "chartHeightPx", (_dx, dy, from) => from.h + dy);
  const halts = haltList(root);
  const initLink = typeof location !== "undefined" ? linkParam(new URLSearchParams(location.search).get("link"), find ? "1" : "none") : "none";
  const light = healthLight();
  const count = h("span", {});
  /** Why the last read failed, until one lands. */
  let failed: string | null = null;
  const liveRows = new LiveRows();
  const anyNew = newAlerts();
  const chime = atMost(CHIME_MS, () => {
    if (soundOn && root.isConnected) playHodChime();
  });
  const repaint = atMost(PAINT_MS, showRows);
  const linkCtl = linkControl({
    initial: initLink,
    onSymbol: (s) => {
      if (!stopped) openSymbol(s, false);
    },
    onChange: (v) => {
      if (!find) return;
      setParams({ link: v });
      odd();
      renderDrawer();
    },
  });

  /* The rows over the lists. Their buttons stay in the page, so that a "⋯" stays open while several are pressed. */
  const button = (onclick: () => void, ...words: (Node | string)[]) => h("button", { type: "button", class: "mini", onclick }, ...words) as HTMLButtonElement;
  const lit = (b: HTMLElement, on: boolean) => {
    b.classList.toggle("on", on);
    b.setAttribute("aria-pressed", String(on));
  };
  const redraw = () => {
    paintBars();
    renderBody();
  };

  const tabBtn = (id: HodWorkspaceTab, words: string, spare = "") =>
    button(
      () => {
        tab = id;
        findList = "";
        opts.onTabChange?.(id);
        paintBars();
        if (id === "classic") opts.onOpenClassic(selectedSym || undefined);
        else renderBody();
      },
      words,
      ...(spare ? [h("span", { class: "hod-spare" }, spare)] : []),
    );
  const tabs = {
    dashboard: tabBtn("dashboard", "Dashboard", " (3-Panel)"),
    momentum: tabBtn("momentum", "HOD Momentum"),
    reversal: tabBtn("reversal", "Reversal"),
    ranked: tabBtn("ranked", "14 Ranked", " Scanners"),
    paperbot: tabBtn("paperbot", "Paper Bot"),
    classic: tabBtn("classic", "JZ 5-Pillars", " & Tools"),
  };

  const modeBtn = (mode: HodStreamMode, words: string, title: string) => {
    const b = button(() => {
      streamMode = mode;
      localStorage.setItem(HOD_VIEW_KEY, mode);
      redraw();
    }, words);
    b.title = title;
    return b;
  };
  const modes = {
    unique: modeBtn("unique", "One per symbol", "Each symbol once, with how many times it came up"),
    consolidated: modeBtn("consolidated", "Every alert", "A new row each time a symbol comes up"),
  };

  const soundBtn = button(() => {
    soundOn = !soundOn;
    localStorage.setItem("sc.hod.sound", soundOn ? "1" : "0");
    if (soundOn) playHodChime();
    paintBars();
  });

  const lockBtn = button(() => {
    layout.locked = !layout.locked;
    saveHodLayout(layout);
    syncShellLayout();
    redraw();
  });
  const rankedCount = () => layout.dashPanels.filter((p) => p.kind === "ranked").length;
  const addBtn = button(() => {
    if (rankedCount() >= 6) return;
    const metas: { kind: string }[] = data?.ranked_meta ?? [];
    const used = new Set(layout.dashPanels.filter((p) => p.kind === "ranked").map((p) => p.scanner));
    const nextKind = metas.find((m) => !used.has(m.kind))?.kind ?? "top_gainers";
    layout.dashPanels.push({ id: `ranked-${nextRankedSeq++}`, kind: "ranked", scanner: nextKind, cols: 4, rows: 1, heightPx: HALF_H });
    saveHodLayout(layout);
    redraw();
  }, "+ Add Scanner");
  const resetBtn = button(() => {
    layout = { ...defaultHodLayout(), locked: false };
    nextRankedSeq = 3;
    saveHodLayout(layout);
    syncShellLayout();
    redraw();
  }, "Reset Layout");

  const fileInput = h("input", { type: "file", accept: ".csv,text/csv", hidden: true }) as HTMLInputElement;
  fileInput.addEventListener("change", async () => {
    const f = fileInput.files?.[0];
    if (!f) return;
    const parsed = parseHodCsv(await f.text());
    if (!parsed.length) return clear(msgHost, note("Could not parse CSV rows.", "bad"));
    replayEvents = parsed;
    replayIdx = Math.min(25, parsed.length);
    replayPlaying = false;
    window.clearInterval(replayTimer);
    clear(msgHost, note(`Loaded ${parsed.length} rows from ${f.name} for client replay.`, "info"));
    light.hold({ short: "Replay", words: "A saved file, not live" });
    renderReplayBar();
    renderBody();
  });
  const csv = [
    h("a", { class: "button mini", href: "/api/scanner/hod/export.csv", download: "hod-alerts.csv" }, "Save CSV"),
    button(() => fileInput.click(), "Replay CSV"),
    fileInput,
  ];

  const stratBtns = new Map(
    HOD_STRATEGIES.map((s) => {
      const b = button(
        () => {
          if (!enabledStrats.delete(s.kind)) enabledStrats.add(s.kind);
          redraw();
        },
        h("span", { class: "hod-dot", style: `background:${s.color}` }),
        s.short,
      );
      b.classList.add("hod-strat-pill");
      b.title = s.name;
      return [s.kind, b] as const;
    }),
  );
  const allBtn = button(() => {
    if (enabledStrats.size === HOD_STRATEGIES.length) enabledStrats.clear();
    else for (const s of HOD_STRATEGIES) enabledStrats.add(s.kind);
    redraw();
  });
  const fiveBtn = button(() => ((filterFivePillars = !filterFivePillars), redraw()), "5P 5/5 Only");
  const newsBtn = button(() => ((filterFreshNews = !filterFreshNews), redraw()), "Fresh News");
  const cautionBtn = button(() => ((filterHideCautions = !filterHideCautions), redraw()), "Hide Cautions");
  const surgeBtn = button(() => ((filterVolSurge = !filterVolSurge), redraw()), "2:1 Vol");
  const rankedBtns = h("span", { class: "hod-lists" });
  const rankedName = (kind: string): string => (data?.ranked_meta ?? []).find((m: { kind: string }) => m.kind === kind)?.name ?? kind;
  const stratSays = () => (enabledStrats.size < HOD_STRATEGIES.length ? `${enabledStrats.size} of ${HOD_STRATEGIES.length} on` : "");
  const said = (...words: (string | false)[]) => words.filter(Boolean).join(", ") || null;
  /** What Find's own "⋯" says is not as usual. */
  let odd: () => unknown = () => {};

  function paintBars() {
    const metas: { kind: string }[] = find ? (data?.ranked_meta ?? []) : [];
    if (rankedBtns.childElementCount !== metas.length) {
      clear(
        rankedBtns,
        ...metas.map((m) =>
          button(() => {
            tab = "momentum";
            findList = m.kind;
            redraw();
          }, rankedName(m.kind)),
        ),
      );
    }
    metas.forEach((m, i) => lit(rankedBtns.children[i] as HTMLElement, findList === m.kind));
    for (const [id, b] of Object.entries(tabs)) lit(b, tab === id && !findList);
    for (const [id, b] of Object.entries(modes)) lit(b, streamMode === id);
    lit(soundBtn, soundOn);
    clear(soundBtn, soundOn ? "🔔 Sound ON" : "🔕 Muted");
    lockBtn.className = `mini hod-lock-btn ${layout.locked ? "locked" : "unlocked"}`;
    lockBtn.setAttribute("aria-pressed", String(!layout.locked));
    lockBtn.title = layout.locked ? "Move and resize the lists" : "Keep the lists as they are now";
    clear(lockBtn, layout.locked ? "Arrange" : "Done");
    addBtn.hidden = layout.locked || tab !== "dashboard";
    (addBtn as HTMLButtonElement).disabled = rankedCount() >= 6;
    resetBtn.hidden = layout.locked || (tab !== "dashboard" && tab !== "ranked");
    clear(allBtn, enabledStrats.size === HOD_STRATEGIES.length ? "All 11 Strats" : "Enable All");
    for (const [kind, b] of stratBtns) lit(b, enabledStrats.has(kind));
    lit(fiveBtn, filterFivePillars);
    lit(newsBtn, filterFreshNews);
    lit(cautionBtn, filterHideCautions);
    lit(surgeBtn, filterVolSurge);
    odd();
  }
  paintBars();

  const viewSeg = h("span", { class: "seg" }, modes.unique, modes.consolidated);
  const patSel = h(
    "select",
    {
      class: "mini",
      "aria-label": "Candlestick pattern filter",
      onchange: (e: Event) => {
        filterPattern = (e.target as HTMLSelectElement).value;
        redraw();
      },
    },
    h("option", { value: "off" }, "Pattern: Off"),
    h("option", { value: "any" }, "Pattern: Any"),
    ...PATTERN_CHOICES.map((p) => h("option", { value: p.key }, `Pattern: ${p.short}`)),
  ) as HTMLSelectElement;
  const patTfSel = h(
    "select",
    {
      class: "mini",
      "aria-label": "Pattern timeframe",
      onchange: (e: Event) => {
        filterPatternTf = (e.target as HTMLSelectElement).value as "both" | "1m" | "5m";
        redraw();
      },
    },
    h("option", { value: "both" }, "1m+5m"),
    h("option", { value: "5m" }, "5m"),
    h("option", { value: "1m" }, "1m"),
  ) as HTMLSelectElement;
  const bars = find ? findBar(find.more) : scannerBars();

  function scannerBars(): HTMLElement[] {
    const more = fold([linkCtl.wrap, ...csv], "Scanner", () => said(linkCtl.link() !== "none" && `Link ${linkCtl.link()}`));
    const strats = fold([...stratBtns.values()], "Strategies", () => stratSays() || null);
    return [
      h("div", { class: "hod-nav" }, h("div", { class: "hod-bar-left" }, h("span", { class: "seg" }, ...Object.values(tabs)), viewSeg), h("div", { class: "hod-bar-right" }, light.el, addBtn, resetBtn, lockBtn, soundBtn, more.el)),
      h("div", { class: "hod-filters" }, h("div", { class: "hod-bar-left" }, allBtn, strats.el, h("span", { class: "hod-gap" }), fiveBtn, newsBtn, cautionBtn, surgeBtn, patSel, patTfSel), h("div", { class: "hod-bar-right dim small" }, count, halts.el)),
    ];
  }

  function findBar(more: (...parts: HTMLElement[]) => void): HTMLElement[] {
    const lists = fold([tabs.momentum, tabs.reversal, rankedBtns, h("a", { href: "/scanner?tab=classic", "data-nav": "1", class: "button mini" }, "JZ 5-Pillars")], "Lists", undefined, () => rankedName(findList) || (tab === "reversal" ? "Reversal" : "Alerts"));
    lists.el.addEventListener("click", (e) => rankedBtns.parentElement!.contains(e.target as Node) && lists.close());
    const strats = fold([allBtn, ...stratBtns.values(), fiveBtn, newsBtn, cautionBtn], "Strategies", () => said(stratSays(), filterFivePillars && "5P 5/5", filterFreshNews && "Fresh News", filterHideCautions && "No cautions"), () => "Strategies");
    const tools = h("span", { class: "win-tools" }, viewSeg, soundBtn, ...csv, linkCtl.wrap, count);
    odd = () => (tools.dataset.odd = said(!soundOn && "Muted", linkCtl.link() === "none" && "Not linked") ?? "");
    odd();
    more(tools);
    return [h("div", { class: "hod-nav" }, h("div", { class: "hod-bar-left" }, lists.el, light.el), h("div", { class: "hod-bar-right dim small" }, halts.el, strats.el))];
  }

  const shellEl = h("div", { class: `hod-shell${find ? " hod-find panel" : ""}` }, ...bars, replayHost, msgHost, layoutEl);
  fromTop(shellEl, bodyHost, "--hod-top");

  function syncShellLayout() {
    shellEl.classList.toggle("is-unlocked", !layout.locked);
    placeChart();
  }

  /** The chart's place and size, and whether the lists beside it still fit side by side. */
  function placeChart() {
    const pageW = layoutEl.clientWidth;
    const open = !drawerHost.hidden;
    const box = chartBoxOf(layout, pageW || 1200, window.innerHeight || 900);
    layoutEl.dataset.chart = !open ? "" : find ? "right" : box.side;
    if (find) return;
    layoutEl.style.setProperty("--hod-drawer-w", `${box.w}px`);
    layoutEl.style.setProperty("--hod-chart-h", `${box.h}px`);
    if (!pageW) return;
    const lists = open ? box.lists : pageW;
    bodyHost.classList.toggle("is-narrow", lists < BESIDE_MIN_W);
    bodyHost.classList.toggle("is-slim", lists < TWO_LISTS_W);
  }
  let placedFor = 0;
  const pageSizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => {
    // A scroll bar that comes or goes is no new width.
    if (Math.abs(layoutEl.clientWidth - placedFor) <= 20) return;
    placedFor = layoutEl.clientWidth;
    placeChart();
  });
  pageSizes?.observe(layoutEl);
  // Lists over the chart leave it its room in the window.
  const chartSizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => layoutEl.style.setProperty("--hod-chart-box", `${drawerHost.offsetHeight + 8}px`));
  chartSizes?.observe(drawerHost);
  window.addEventListener("resize", placeChart);

  /** Follows a press until it is let go. Escape, or a press the window loses, puts things back. */
  function drag(ev: Event, move: (m: PointerEvent) => void, end: (done: boolean) => void) {
    const e = ev as PointerEvent;
    if (e.button) return;
    e.preventDefault();
    isInteracting = true;
    const cleanup = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", lost);
      window.removeEventListener("keydown", key);
      isInteracting = false;
      if (activeCleanup === cleanup) activeCleanup = null;
    };
    const finish = (done: boolean) => {
      cleanup();
      end(done);
      if (pendingPollRender && canRenderPollNow()) {
        pendingPollRender = false;
        renderBody();
      }
    };
    const up = () => finish(true);
    const lost = () => finish(false);
    const key = (k: KeyboardEvent) => k.key === "Escape" && finish(false);
    activeCleanup = cleanup;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", lost);
    window.addEventListener("keydown", key);
  }

  /** A bar that sizes the chart: `to` gives the new size from how far it was dragged. */
  function sizer(cls: string, what: "drawerWidthPx" | "chartHeightPx", to: (dx: number, dy: number, from: { w: number; h: number }) => number): HTMLElement {
    const el = h("div", { class: cls, title: "Drag to resize the chart (double-click to reset)" });
    el.addEventListener("dblclick", () => {
      layout[what] = null;
      saveHodLayout(layout);
      placeChart();
    });
    el.addEventListener("pointerdown", (ev) => {
      const before = layout[what];
      const from = chartBoxOf(layout, layoutEl.clientWidth || 1200, window.innerHeight || 900);
      el.classList.add("on");
      drag(
        ev,
        (m) => {
          layout[what] = Math.max(what === "drawerWidthPx" ? CHART_MIN_W : CHART_MIN_H, Math.round(to(m.clientX - ev.clientX, m.clientY - ev.clientY, from)));
          placeChart();
        },
        (done) => {
          el.classList.remove("on");
          if (!done) layout[what] = before;
          else if (layout[what] !== before) saveHodLayout(layout);
          placeChart();
        },
      );
    });
    return el;
  }

  /** The chart, taken by its head to a side of the lists. */
  function moveChart(ev: PointerEvent, words: string) {
    if (find || (ev.target as Element).closest("button, a, input, select")) return;
    let side: ChartSide | null = null;
    let ghost: HTMLElement | null = null;
    drag(
      ev,
      (m) => {
        if (!ghost) {
          if (Math.hypot(m.clientX - ev.clientX, m.clientY - ev.clientY) <= 5) return;
          document.body.append((ghost = h("div", { class: "hod-drag-ghost" }, words)));
        }
        ghost.style.left = `${m.clientX + 12}px`;
        ghost.style.top = `${m.clientY + 12}px`;
        const r = layoutEl.getBoundingClientRect();
        const top = Math.max(0, r.top);
        const x = (m.clientX - r.left) / (r.width || 1);
        const y = (m.clientY - top) / (Math.min(window.innerHeight, r.bottom) - top || 1);
        side = ([["left", x], ["right", 1 - x], ["top", y], ["bottom", 1 - y]] as [ChartSide, number][]).sort((a, b) => a[1] - b[1])[0][0];
        layoutEl.dataset.drop = side;
      },
      (done) => {
        ghost?.remove();
        delete layoutEl.dataset.drop;
        if (!done || !side || side === layout.chartSide) return;
        layout.chartSide = side;
        saveHodLayout(layout);
        placeChart();
      },
    );
  }

  function canRenderPollNow(): boolean {
    if (isInteracting || Date.now() - pressedAt < PRESS_MS) return false;
    const active = document.activeElement;
    if (active instanceof HTMLSelectElement && bodyHost.contains(active)) return false;
    return true;
  }

  syncShellLayout();
  clear(root, shellEl);

  function renderReplayBar() {
    if (!replayEvents) {
      replayHost.hidden = true;
      return clear(replayHost);
    }
    replayHost.hidden = false;
    const total = replayEvents.length;
    const slider = h("input", {
      type: "range",
      min: "1",
      max: String(total),
      value: String(replayIdx),
      oninput: (e: Event) => {
        replayIdx = Number((e.target as HTMLInputElement).value);
        renderBody();
      },
    }) as HTMLInputElement;
    clear(
      replayHost,
      h("strong", { class: "warn small" }, `CSV REPLAY · ${replayIdx}/${total}`),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            replayPlaying = !replayPlaying;
            window.clearInterval(replayTimer);
            if (replayPlaying) {
              replayTimer = window.setInterval(() => {
                if (!replayEvents || replayIdx >= replayEvents.length) {
                  replayPlaying = false;
                  window.clearInterval(replayTimer);
                  renderReplayBar();
                  return;
                }
                replayIdx++;
                renderReplayBar();
                renderBody();
              }, 250);
            }
            renderReplayBar();
          },
        },
        replayPlaying ? "Pause" : "Play",
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            if (replayIdx < total) replayIdx++;
            renderReplayBar();
            renderBody();
          },
        },
        "Step +1",
      ),
      slider,
      h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            replayEvents = null;
            replayPlaying = false;
            window.clearInterval(replayTimer);
            light.hold(null);
            renderReplayBar();
            renderBody();
            void poll(true);
          },
        },
        "Exit Replay",
      ),
    );
  }

  function patternsFor(sym: string): any[] {
    const raw: any[] = data?.patterns_by_symbol?.[sym.toUpperCase()] ?? [];
    if (filterPatternTf === "both") return raw;
    return raw.filter((p) => p.timeframe === filterPatternTf);
  }
  function passesPatternFilter(sym: string): boolean {
    if (filterPattern === "off") return true;
    const list = patternsFor(sym);
    if (filterPattern === "any") return list.length > 0;
    return list.some((p) => p.key === filterPattern);
  }
  function patternChip(sym: string): HTMLElement | null {
    const hit = patternsFor(sym)[0];
    if (!hit) return null;
    return h(
      "span",
      {
        class: `hod-pill ${hit.bullish ? "p-good" : "p-danger"}`,
        title: `${hit.timeframe} ${hit.label}`,
        style: "margin-left:4px",
      },
      `${hit.timeframe} ${hit.short_label}`,
    );
  }
  function surgeMetaFor(sym: string, row?: any): { surge: boolean; ratio: number | null } {
    const jz: any = data?.jz_by_symbol?.[sym.toUpperCase()];
    const surge = row?.vol_surge_2x === true || jz?.vol_surge_2x === true;
    const ratio =
      typeof row?.vol_ratio_5m_15m === "number"
        ? row.vol_ratio_5m_15m
        : typeof jz?.vol_ratio_5m_15m === "number"
          ? jz.vol_ratio_5m_15m
          : null;
    return { surge, ratio };
  }
  function surgeChip(sym: string, row?: any): HTMLElement | null {
    const m = surgeMetaFor(sym, row);
    if (!m.surge) return null;
    const lbl = m.ratio != null ? `${m.ratio.toFixed(1)}x VOL` : "2x VOL";
    return h(
      "span",
      {
        class: "hod-pill p-good",
        title: `5m/15m volume average ratio ${m.ratio != null ? m.ratio.toFixed(2) : ">=2"}x (10am+ catalyst)`,
        style: "margin-left:4px",
      },
      lbl,
    );
  }

  function activeRows(): HodCollapsedRow[] {
    const baseRows: HodCollapsedRow[] = replayEvents
      ? collapseBursts(replayEvents.slice(0, replayIdx), 6)
      : (data?.alerts ?? []);
    const jzMap: Record<string, JzEnrichment> | undefined = data?.jz_by_symbol;
    const filtered = baseRows.filter((row) => {
      const matched = row.latest.matched_strategies?.length ? row.latest.matched_strategies : [row.latest.strategy];
      if (!matched.some((m) => enabledStrats.has(m))) return false;
      const jz = mergeJzEnrichment(row.latest.symbol, jzMap);
      if (filterFivePillars && (jz?.score?.met ?? 0) < 5) return false;
      if (filterFreshNews && row.latest.news_freshness === "none" && jz?.news_lane?.lane !== "fresh") return false;
      if (filterHideCautions && hasActiveCaution(jz)) return false;
      if (!passesPatternFilter(row.latest.symbol)) return false;
      if (filterVolSurge && !surgeMetaFor(row.latest.symbol).surge) return false;
      return true;
    });
    const shaped = applyHodViewMode(filtered, streamMode);
    const unknownLast = sortAsc ? Number.MAX_VALUE : -Number.MAX_VALUE;
    const valOf = (r: HodCollapsedRow): number => {
      const ev = r.latest;
      const jz = mergeJzEnrichment(ev.symbol, jzMap);
      switch (sortCol) {
        case "price":
          return ev.price;
        case "vol":
          return ev.volume;
        case "float":
          return ev.float_shares ?? Number.MAX_SAFE_INTEGER;
        case "rvol":
          return ev.relative_volume_daily ?? unknownLast;
        case "rvol5m":
          return ev.relative_volume_5m_pct ?? unknownLast;
        case "gap":
          return ev.gap_pct;
        case "chg":
          return ev.change_from_close_pct;
        case "fivep":
          return jz?.score?.met ?? -1;
        default:
          return ev.timestamp_ms;
      }
    };
    return [...shaped].sort((a, b) => (sortAsc ? valOf(a) - valOf(b) : valOf(b) - valOf(a)));
  }

  function thCol(id: string, label: string, right = false): HTMLElement {
    const w = colWidths[id];
    const arrow = sortCol === id ? (sortAsc ? " ▲" : " ▼") : "";
    const handle = h("span", {
      class: "hod-col-resizer",
      title: "Drag to resize column (double-click to reset)",
      ondblclick: (e: Event) => {
        e.stopPropagation();
        delete colWidths[id];
        localStorage.setItem(COL_WIDTHS_KEY, JSON.stringify(colWidths));
        renderBody();
      },
      onpointerdown: (ev: Event) => {
        const e = ev as PointerEvent;
        e.stopPropagation();
        const th = (e.currentTarget as HTMLElement).parentElement as HTMLElement | null;
        if (!th) return;
        const startX = e.clientX;
        const startW = th.getBoundingClientRect().width || 80;
        const onMove = (me: PointerEvent) => {
          const next = Math.max(44, Math.min(420, Math.round(startW + (me.clientX - startX))));
          colWidths[id] = next;
          th.style.width = `${next}px`;
        };
        const onUp = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
          localStorage.setItem(COL_WIDTHS_KEY, JSON.stringify(colWidths));
        };
        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
      },
    });
    return h(
      "th",
      {
        class: `hod-th${right ? " r" : ""}`,
        style: w ? `width:${w}px;min-width:${w}px` : undefined,
        onclick: () => {
          if (sortCol === id) sortAsc = !sortAsc;
          else {
            sortCol = id;
            sortAsc = false;
          }
          renderBody();
        },
      },
      label + arrow,
      handle,
    );
  }

  function jzBadgesCell(sym: string, jz: JzEnrichment | null): HTMLElement {
    if (!jz) return h("td", { class: "dim small" }, "—");
    const met = jz.score?.met ?? 0;
    const fiveBadge = h(
      "span",
      {
        class: `hod-pill ${met >= 5 ? "p-good" : met >= 4 ? "p-near" : "p-dim"}`,
        title: (jz.missing ?? []).length ? `Missing: ${(jz.missing ?? []).join(", ")}` : `${sym} passes all 5 Pillars`,
      },
      `5P ${met}/5`,
    );
    const macdState = jz.setup?.macd?.state;
    const macdBadge =
      macdState === "green"
        ? h("span", { class: "hod-pill" }, "MACD+")
        : macdState === "red"
          ? h("span", { class: "hod-pill p-bad" }, "MACD-")
          : null;
    const vwapState = jz.setup?.vwap?.state;
    const vwapBadge =
      vwapState === "above"
        ? h("span", { class: "hod-pill" }, ">VWAP")
        : vwapState === "below"
          ? h("span", { class: "hod-pill p-warn" }, "<VWAP")
          : null;
    const retest = jz.setup?.retest?.held ? h("span", { class: "hod-pill p-cyan" }, jz.setup.retest.label ?? "Retest") : null;
    const cautions: HTMLElement[] = [];
    if (jz.caution?.china_hk?.flagged) cautions.push(h("span", { class: "hod-pill p-danger" }, "CN/HK"));
    if (jz.caution?.fades_after_hours?.flagged) cautions.push(h("span", { class: "hod-pill p-danger" }, "FADES AH"));
    if (jz.caution?.buy_blocked?.flagged) cautions.push(h("span", { class: "hod-pill p-danger" }, "BLOCKED"));
    if (jz.reverse_split?.recent_5d || jz.reverse_split?.check) cautions.push(h("span", { class: "hod-pill p-warn" }, "SPLIT"));
    return h("td", { class: "hod-jz-cell" }, fiveBadge, macdBadge, vwapBadge, retest, ...cautions);
  }

  const burstText = (r: HodCollapsedRow) => `${r.burst_count} in ${Math.max(1, r.burst_span_secs)}s`;
  const priceDp = (price: number) => (price < 1 ? 4 : 2);
  const shownPrice = (price: number) => price.toFixed(priceDp(price));

  /** One time a symbol came up, with its price move since the line below it. */
  function popRow(p: HodCollapsedRow, before: HodCollapsedRow | undefined): HTMLElement {
    const ev = p.latest;
    const strat = STRATEGY_BY_NAME.get(ev.strategy) ?? HOD_STRATEGIES[0];
    const matched = ev.matched_strategies ?? [];
    let move: HTMLElement | null = null;
    if (before) {
      const was = before.latest.price;
      const dp = Math.max(priceDp(ev.price), priceDp(was));
      const diff = Number((Number(shownPrice(ev.price)) - Number(shownPrice(was))).toFixed(dp));
      move = h(
        "span",
        { class: diff > 0 ? "up" : diff < 0 ? "down" : "dim", title: "Change from the line below" },
        `${diff > 0 ? "+" : diff < 0 ? "−" : ""}${Math.abs(diff).toFixed(dp)}`,
      );
    }
    // Nothing here is wider than in the symbol's own row: opening it moves no column.
    return h(
      "tr",
      { class: "hod-child-row hod-pop-row small", style: `border-left: 3px solid ${ev.row_color || strat.color}`, onclick: () => openSymbol(ev.symbol) },
      h("td", { class: "dim nowrap" }, `↳ ${fmtEt(ev.timestamp_ms)}`),
      h(
        "td",
        { class: "dim nowrap" },
        p.burst_count > 1
          ? h("span", { class: "hod-burst-text", title: p.children.map((c) => `${fmtEt(c.timestamp_ms)}  ${shownPrice(c.price)}`).join("\n") }, burstText(p))
          : null,
      ),
      h("td", { class: "r nowrap" }, shownPrice(ev.price)),
      h("td", { class: "r nowrap" }, `${ev.change_from_close_pct >= 0 ? "+" : ""}${ev.change_from_close_pct.toFixed(1)}%`),
      h("td", { class: "r nowrap" }, timesCell(ev.relative_volume_daily)),
      h("td", { class: "r nowrap" }, pctWords(ev.relative_volume_5m_pct)),
      h("td", {}),
      h("td", { class: "r nowrap" }, fmtVol(ev.volume)),
      h("td", { colSpan: "2", class: "dim nowrap" }, move, before ? ` since ${fmtEt(before.latest.timestamp_ms)}` : null),
      h("td", { class: "r nowrap" }, fmtVol(ev.short_interest)),
      h(
        "td",
        { class: "dim nowrap" },
        matched.length > 1 ? h("span", { class: "hod-confl", title: matched.map((m) => STRATEGY_BY_NAME.get(m)?.name ?? m).join(", ") }, `${matched.length}x`) : null,
        strat.short,
      ),
    );
  }

  function renderMomentumTable(): HTMLElement {
    const rows = activeRows();
    const jzMap: Record<string, JzEnrichment> | undefined = data?.jz_by_symbol;
    if (!rows.length) {
      return h(
        "div",
        { class: "hod-empty dim small" },
        failed && !data
          ? `Alerts could not be read: ${failed}. Asked again in a few seconds.`
          : data?.on === false
          ? "Scanner engine is switched OFF in Setup. Enable it or load a Replay CSV to test."
          : "Waiting for High-of-Day momentum triggers from the scanner feed…",
      );
    }

    const someHidden = filterFreshNews || enabledStrats.size < HOD_STRATEGIES.length;
    const trs: HTMLElement[] = [];
    for (const row of rows.slice(0, 150)) {
      const ev = row.latest;
      const jz = mergeJzEnrichment(ev.symbol, jzMap);
      const symKey = ev.symbol.toUpperCase();
      const pops = row.pops && row.pops.length > 1 ? row.pops : null;
      const isExp = row.pops ? expandedSyms.has(symKey) : expandedGroups.has(row.group_id);
      const toggle = (e: Event) => {
        e.stopPropagation();
        if (row.pops) {
          if (!expandedSyms.delete(symKey)) expandedSyms.add(symKey);
          fullSyms.delete(symKey);
        } else if (!expandedGroups.delete(row.group_id)) expandedGroups.add(row.group_id);
        renderBody();
      };
      const toggleKey = row.pops ? symKey : `#${row.group_id}`;
      const matched = ev.matched_strategies?.length ? ev.matched_strategies : [ev.strategy];
      const stratMeta = STRATEGY_BY_NAME.get(ev.strategy) ?? HOD_STRATEGIES[0];
      const newsRing =
        ev.news_freshness === "breaking"
          ? "ring-breaking"
          : ev.news_freshness === "same_day" || jz?.news_lane?.lane === "fresh"
            ? "ring-sameday"
            : "";

      const burstBtn =
        !pops && row.burst_count > 1
          ? h(
              "button",
              {
                type: "button",
                class: "mini hod-burst-btn",
                "data-hod-toggle": toggleKey,
                "aria-expanded": String(isExp),
                onclick: toggle,
              },
              `${burstText(row)} ${isExp ? "▴" : "▾"}`,
            )
          : pops && pops[0].burst_count > 1
            ? h("span", { class: "hod-burst-text", title: "Alerts in its newest burst" }, ` ${burstText(pops[0])}`)
            : null;
      const popsBtn = pops
        ? h(
            "button",
            {
              type: "button",
              class: "mini hod-burst-btn hod-pops-btn",
              "data-hod-toggle": toggleKey,
              "aria-expanded": String(isExp),
              "aria-label": `${ev.symbol} came up ${pops.length} times`,
              title: `Came up ${pops.length} times since ${fmtEt(pops[pops.length - 1].latest.timestamp_ms)}${someHidden ? ", counting only what your filters show" : ""}. ${isExp ? "Hide" : "Show"} each one.`,
              onclick: toggle,
            },
            `×${pops.length} ${isExp ? "▴" : "▾"}`,
          )
        : null;

      const tr = h(
          "tr",
          {
            class: `hod-row${selectedSym === ev.symbol ? " sel" : ""}`,
            style: `border-left: 3px solid ${ev.row_color || stratMeta.color}`,
            onclick: () => openSymbol(ev.symbol),
          },
          h("td", { class: "dim small nowrap" }, fmtEt(ev.timestamp_ms), burstBtn),
          h(
            "td",
            { class: "nowrap" },
            h("strong", { class: `sym ${newsRing}`, title: ev.news?.headline ?? jz?.news_lane?.headline ?? "" }, ev.symbol),
            addButton(ev.symbol, "row", () => ev.price),
            askjButton(ev.symbol, "row"),
            haltChip(ev.symbol),
            patternChip(ev.symbol),
            surgeChip(ev.symbol),
            ev.news_freshness === "breaking"
              ? h("span", { class: "hod-pill p-danger", title: ev.news?.headline ?? "Breaking news" }, "BRK")
              : jz?.news_lane?.lane === "fresh"
                ? h("span", { class: "hod-pill p-cyan", title: jz.news_lane.headline ?? "Fresh news" }, "NEWS")
                : null,
            popsBtn,
          ),
          h("td", { class: "r nowrap" }, ev.price.toFixed(ev.price < 1 ? 4 : 2)),
          pctCell(ev.change_from_close_pct),
          h("td", { class: `r nowrap${strong("rvol", ev.relative_volume_daily)}` }, timesCell(ev.relative_volume_daily)),
          h("td", { class: `r nowrap${strong("rvol5m", ev.relative_volume_5m_pct)}` }, pctWords(ev.relative_volume_5m_pct)),
          h("td", { class: `r nowrap${strong("float", ev.float_shares)}` }, fmtFloat(ev.float_shares)),
          h("td", { class: "r nowrap" }, fmtVol(ev.volume)),
          h("td", { class: "r nowrap" }, `${ev.gap_pct >= 0 ? "+" : ""}${ev.gap_pct.toFixed(1)}%`),
          jzBadgesCell(ev.symbol, jz),
          h("td", { class: "r nowrap" }, fmtVol(ev.short_interest)),
          h(
            "td",
            { class: "small nowrap" },
            matched.length > 1 ? h("span", { class: "hod-confl", title: matched.map((m) => STRATEGY_BY_NAME.get(m)?.name ?? m).join(", ") }, `${matched.length}x`) : null,
            stratMeta.short,
          ),
        );
      trs.push(stockAt(tr, ev.symbol, ev.price));

      if (isExp && pops) {
        const shown = fullSyms.has(symKey) ? pops : pops.slice(0, POPS_SHOWN);
        shown.forEach((p, i) => trs.push(stockAt(popRow(p, pops[i + 1]), ev.symbol, ev.price)));
        if (pops.length > shown.length) {
          trs.push(
            h(
              "tr",
              { class: "hod-child-row small" },
              h(
                "td",
                { colSpan: "12" },
                h(
                  "button",
                  {
                    type: "button",
                    class: "mini hod-pops-all",
                    onclick: () => {
                      fullSyms.add(symKey);
                      renderBody();
                    },
                  },
                  `Show all ${pops.length}`,
                ),
              ),
            ),
          );
        }
      } else if (isExp && row.children.length > 1) {
        for (const ch of row.children.slice(1)) {
          const cm = STRATEGY_BY_NAME.get(ch.strategy) ?? stratMeta;
          trs.push(
            h(
              "tr",
              { class: "hod-child-row dim small" },
              h("td", {}, `↳ ${fmtEt(ch.timestamp_ms)}`),
              h("td", {}, ch.symbol),
              h("td", { class: "r" }, ch.price.toFixed(ch.price < 1 ? 4 : 2)),
              h("td", { class: "r" }, `${ch.change_from_close_pct >= 0 ? "+" : ""}${ch.change_from_close_pct.toFixed(1)}%`),
              h("td", { class: "r" }, timesCell(ch.relative_volume_daily)),
              h("td", { class: "r" }, pctWords(ch.relative_volume_5m_pct)),
              h("td", { colSpan: "5" }),
              h("td", {}, cm.short),
            ),
          );
        }
      }
    }

    return h(
      "div",
      { class: "scroll" },
      h(
        "table",
        { class: "dense hod-table" },
        h(
          "thead",
          {},
          h(
            "tr",
            {},
            thCol("time", "TIME"),
            h("th", {}, "SYM"),
            thCol("price", "PRICE", true),
            thCol("chg", "CHG%", true),
            thCol("rvol", "RVOL", true),
            thCol("rvol5m", "5m RVOL", true),
            thCol("float", "FLOAT", true),
            thCol("vol", "VOL", true),
            thCol("gap", "GAP%", true),
            thCol("fivep", find ? "SETUP / CAUTIONS" : "PILLARS / SETUP"),
            h("th", { class: "r" }, "SHORT INT"),
            h("th", {}, "STRATEGY"),
          ),
        ),
        h("tbody", {}, ...trs),
      ),
    );
  }

  function renderReversalTable(): HTMLElement {
    const rows: ReversalCollapsedRow[] = data?.reversals ?? [];
    const jzMap: Record<string, JzEnrichment> | undefined = data?.jz_by_symbol;
    if (!rows.length) {
      return h(
        "div",
        { class: "hod-empty dim small" },
        failed && !data
          ? `Reversals could not be read: ${failed}. Asked again in a few seconds.`
          : data?.on === false
            ? "Scanner engine is switched OFF in Setup."
            : "Waiting for overextended New High or oversold New Low reversal alerts…",
      );
    }

    const fmtConsec = (n: number) =>
      h(
        "td",
        { class: `r nowrap ${n > 0 ? "up" : n < 0 ? "down" : "dim"}${Math.abs(n) >= 5 ? " strong" : ""}` },
        n > 0 ? `+${n}` : String(n),
      );

    const trs: HTMLElement[] = [];
    for (const row of rows) {
      const ev = row.latest;
      const jz = mergeJzEnrichment(ev.symbol, jzMap);
      const newsRing =
        ev.news_freshness === "breaking"
          ? "ring-breaking"
          : ev.news_freshness === "same_day" || jz?.news_lane?.lane === "fresh"
            ? "ring-sameday"
            : "";
      const isExp = expandedRevGroups.has(row.group_id);
      const burstBtn =
        row.burst_count > 1
          ? h(
              "button",
              {
                type: "button",
                class: "mini hod-burst-btn",
                "aria-expanded": String(isExp),
                onclick: (e: Event) => {
                  e.stopPropagation();
                  if (!expandedRevGroups.delete(row.group_id)) expandedRevGroups.add(row.group_id);
                  renderBody();
                },
              },
              `(${row.burst_count} in ${Math.max(1, row.burst_span_secs)}s) ${isExp ? "▴" : "▾"}`,
            )
          : null;
      const isHigh = ev.event === "new_high";
      const rsiClass =
        typeof ev.rsi_2m === "number"
          ? ev.rsi_2m >= 80
            ? "up strong"
            : ev.rsi_2m <= 20
              ? "down strong"
              : ""
          : "dim";

      const tr = h(
        "tr",
        {
          class: `hod-row${selectedSym === ev.symbol ? " sel" : ""}`,
          style: `border-left: 3px solid ${ev.row_color || "#4B8FCD"}`,
          onclick: () => openSymbol(ev.symbol),
        },
        h("td", { class: "dim small nowrap" }, fmtEt(ev.timestamp_ms), burstBtn),
        h(
          "td",
          { class: "nowrap" },
          h("span", { class: `hod-pill ${isHigh ? "p-good" : "p-danger"}` }, ev.event_label || (isHigh ? "New High" : "New Low")),
        ),
        h(
          "td",
          { class: "nowrap" },
          h("strong", { class: `sym ${newsRing}`, title: ev.news?.headline ?? jz?.news_lane?.headline ?? "" }, ev.symbol),
          addButton(ev.symbol, "row", () => ev.price),
          askjButton(ev.symbol, "row"),
          haltChip(ev.symbol),
        ),
        h("td", { class: "r nowrap" }, ev.price.toFixed(ev.price < 1 ? 4 : 2)),
        h("td", { class: `r nowrap ${rsiClass}` }, typeof ev.rsi_2m === "number" ? ev.rsi_2m.toFixed(1) : "—"),
        fmtConsec(ev.consec_1m),
        fmtConsec(ev.consec_5m),
        h("td", { class: "r nowrap" }, fmtVol(ev.volume)),
        h("td", { class: `r nowrap${strong("rvol", ev.relative_volume_daily)}` }, timesCell(ev.relative_volume_daily)),
        h("td", { class: `r nowrap${strong("rvol5m", ev.relative_volume_5m_pct)}` }, pctWords(ev.relative_volume_5m_pct)),
        h("td", { class: "r nowrap" }, fmtVol(ev.short_interest)),
        h("td", { class: "small nowrap" }, ev.strategy_name),
      );
      trs.push(stockAt(tr, ev.symbol, ev.price));

      if (isExp && row.children.length > 1) {
        for (const ch of row.children.slice(1)) {
          trs.push(
            h(
              "tr",
              { class: "hod-child-row dim small" },
              h("td", {}, `↳ ${fmtEt(ch.timestamp_ms)}`),
              h("td", {}, ch.event_label),
              h("td", {}, ch.symbol),
              h("td", { class: "r" }, ch.price.toFixed(ch.price < 1 ? 4 : 2)),
              h("td", { class: "r" }, typeof ch.rsi_2m === "number" ? ch.rsi_2m.toFixed(1) : "—"),
              h("td", { class: "r" }, ch.consec_1m > 0 ? `+${ch.consec_1m}` : String(ch.consec_1m)),
              h("td", { class: "r" }, ch.consec_5m > 0 ? `+${ch.consec_5m}` : String(ch.consec_5m)),
              h("td", { colSpan: "4" }),
              h("td", {}, ch.strategy_name),
            ),
          );
        }
      }
    }

    return h(
      "div",
      { class: "scroll" },
      h(
        "table",
        { class: "dense hod-table" },
        h(
          "thead",
          {},
          h(
            "tr",
            {},
            h("th", {}, "TIME"),
            h("th", {}, "EVENT"),
            h("th", {}, "SYM"),
            h("th", { class: "r" }, "PRICE"),
            h("th", { class: "r" }, "RSI 2m"),
            h("th", { class: "r" }, "1m"),
            h("th", { class: "r" }, "5m"),
            h("th", { class: "r" }, "VOL"),
            h("th", { class: "r" }, "RVOL"),
            h("th", { class: "r" }, "5m RVOL"),
            h("th", { class: "r" }, "SHORT INT"),
            h("th", {}, "STRATEGY"),
          ),
        ),
        h("tbody", {}, ...trs),
      ),
    );
  }

  function attachCardDrag(
    headEl: HTMLElement,
    cardEl: HTMLElement,
    gridEl: HTMLElement,
    sourceId: string,
    label: string,
    onCommitReorder: (fromId: string, toId: string, pos: "before" | "after") => void,
  ) {
    headEl.addEventListener("pointerdown", (ev: Event) => {
      if (layout.locked) return;
      const e = ev as PointerEvent;
      if (e.button && e.button !== 0) return;
      const tgt = e.target as HTMLElement | null;
      if (tgt?.closest?.("button, select, option, input, a")) return;

      const startX = e.clientX;
      const startY = e.clientY;
      let dragging = false;
      let ghost: HTMLElement | null = null;
      let dropTarget: { id: string; pos: "before" | "after" } | null = null;

      const clearHighlights = () => {
        for (const el of gridEl.querySelectorAll(".hod-card")) {
          el.classList.remove("hod-drop-before", "hod-drop-after");
        }
      };

      const cleanup = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onCancel);
        window.removeEventListener("keydown", onKey);
        ghost?.remove();
        ghost = null;
        cardEl.classList.remove("hod-card-dragging");
        clearHighlights();
        isInteracting = false;
        if (activeCleanup === cleanup) activeCleanup = null;
      };

      const onMove = (me: PointerEvent) => {
        if (!dragging) {
          if (Math.hypot(me.clientX - startX, me.clientY - startY) <= 5) return;
          dragging = true;
          isInteracting = true;
          activeCleanup = cleanup;
          cardEl.classList.add("hod-card-dragging");
          ghost = h("div", { class: "hod-drag-ghost" }, label);
          document.body.append(ghost);
        }
        if (ghost) {
          ghost.style.left = `${me.clientX + 12}px`;
          ghost.style.top = `${me.clientY + 12}px`;
        }
        clearHighlights();
        dropTarget = null;
        const srcRect = cardEl.getBoundingClientRect();
        const cards = [...gridEl.querySelectorAll<HTMLElement>(".hod-card[data-hod-panel-id]")];
        for (const sib of cards) {
          const sibId = sib.dataset.hodPanelId;
          if (!sibId || sibId === sourceId) continue;
          const r = sib.getBoundingClientRect();
          if (me.clientX >= r.left && me.clientX <= r.right && me.clientY >= r.top && me.clientY <= r.bottom) {
            const sameColumn = Math.abs((srcRect.left + srcRect.right) / 2 - (r.left + r.right) / 2) < Math.min(srcRect.width, r.width) * 0.5;
            const pos: "before" | "after" = sameColumn
              ? me.clientY < (r.top + r.bottom) / 2 ? "before" : "after"
              : me.clientX < (r.left + r.right) / 2 ? "before" : "after";
            sib.classList.add(pos === "before" ? "hod-drop-before" : "hod-drop-after");
            dropTarget = { id: sibId, pos };
            break;
          }
        }
      };

      const finish = (commit: boolean) => {
        const target = dropTarget;
        const wasDragging = dragging;
        cleanup();
        if (commit && wasDragging && target) {
          onCommitReorder(sourceId, target.id, target.pos);
          return;
        }
        if (pendingPollRender && canRenderPollNow()) {
          pendingPollRender = false;
          renderBody();
        }
      };

      const onUp = () => finish(true);
      const onCancel = () => finish(false);
      const onKey = (ke: KeyboardEvent) => {
        if (ke.key === "Escape") finish(false);
      };

      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onCancel);
      window.addEventListener("keydown", onKey);
    });
  }

  function applyCardGridStyle(cardEl: HTMLElement, p: HodPanelLayout) {
    const st = cardEl.style;
    st.gridColumn = `span ${Math.round(p.cols * 10)}`;
    if (p.beside) st.setProperty("--hod-beside", String(Math.round(p.beside * 10)));
    if (p.besideH) st.setProperty("--hod-beside-h", `${p.besideH}px`);
    cardEl.classList.toggle("is-collapsed", Boolean(p.collapsed));
    st.maxHeight = "";
    st.alignSelf = "";
    if (p.collapsed) {
      st.gridRow = "span 1";
      st.height = "auto";
      st.minHeight = "0";
      return;
    }
    st.gridRow = `span ${p.rows}`;
    if (p.rows === 2 && p.heightPx === MAIN_H) {
      // As high as the window leaves, its rows scrolling in it, until it is given a height.
      const whole = `max(var(--hod-least, ${MAIN_H}px), var(--hod-main, var(--hod-left, 0px)))`;
      st.height = "100%";
      st.minHeight = whole;
      st.maxHeight = whole;
      return;
    }
    st.height = p.rows === 1 && p.heightPx === HALF_H ? `max(var(--hod-least-half, ${HALF_H}px), var(--hod-half, calc((var(--hod-left, 0px) - 12px) / 2)))` : `${p.heightPx}px`;
    st.minHeight = "180px";
    if (p.rows === 2) st.alignSelf = "start";
  }

  /** A card is sized by its edges. Its right edge moves with every card that ends there, and the ones beside give or take the room. */
  function attachCardResize(cardEl: HTMLElement, gridEl: HTMLElement, panelOf: (id: string) => HodPanelLayout | undefined, keep: (next: HodPanelLayout[]) => void) {
    const startResize = (mode: "e" | "s" | "se") => (ev: Event) => {
      const e = ev as PointerEvent;
      if (e.button) return;
      e.stopPropagation();
      e.preventDefault();
      const narrow = bodyHost.classList.contains("is-narrow");
      const g = gridEl.getBoundingClientRect();
      const step = (g.width || 1200) / TRACKS;
      const at = (x: number) => Math.round((x - g.left) / step);
      const cards = [...gridEl.children].flatMap((c) => {
        const el = c as HTMLElement;
        const panel = panelOf(el.dataset.hodPanelId ?? "");
        if (!panel) return [];
        const { top, bottom, left, right } = el.getBoundingClientRect();
        return [{ el, panel, top, bottom, from: at(left), to: at(right + CARD_GAP) }];
      });
      const me = cards.find((c) => c.el === cardEl);
      if (!me) return;
      isInteracting = true;
      type Card = (typeof cards)[number];
      const meets = (a: Card, b: Card) => a.top < b.bottom - 1 && b.top < a.bottom - 1;
      let ends: Card[] = [me];
      let starts: Card[] = [];
      for (let n = 0; n < cards.length; n++) {
        starts = cards.filter((c) => c.from === me.to && ends.some((x) => meets(x, c)));
        ends = cards.filter((c) => c === me || (c.to === me.to && starts.some((x) => meets(x, c))));
      }
      const spare = (list: Card[]) => Math.min(...list.map((c) => Math.max(0, c.to - c.from - LEAST_TRACKS)));
      const most = starts.length ? spare(starts) : Math.max(0, TRACKS - me.to);
      const startH = me.bottom - me.top || me.panel.heightPx;
      let next: HodPanelLayout[] = [];

      const cleanup = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onCancel);
        isInteracting = false;
        if (activeCleanup === cleanup) activeCleanup = null;
      };
      activeCleanup = cleanup;

      const onMove = (m: PointerEvent) => {
        const dx = mode === "s" ? 0 : Math.max(-spare(ends), Math.min(most, Math.round((m.clientX - e.clientX) / step)));
        const dy = mode === "e" ? 0 : Math.round(m.clientY - e.clientY);
        if (!next.length && !dx && !dy) return;
        // From the first move every card keeps the width it has on the screen, which the window may have set.
        if (dx && !narrow) gridEl.classList.add("is-sized");
        const sized = gridEl.classList.contains("is-sized");
        next = cards.map((c) => {
          const by = ends.includes(c) ? dx : starts.includes(c) ? -dx : 0;
          const cols = (c.to - c.from + by) / 10;
          const width = narrow ? (by ? { beside: cols } : {}) : sized && mode !== "s" ? { cols } : {};
          const p = resizeHodPanel(c.panel, { ...width, ...(c === me && dy ? { [narrow ? "besideH" : "heightPx"]: startH + dy } : {}) });
          applyCardGridStyle(c.el, p);
          return p;
        });
      };
      const finish = (commit: boolean) => {
        cleanup();
        if (commit && next.length) {
          keep(next);
          saveHodLayout(layout);
        }
        if (next.length || (pendingPollRender && canRenderPollNow())) {
          pendingPollRender = false;
          renderBody();
        }
      };
      const onUp = () => finish(true);
      const onCancel = () => finish(false);

      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onCancel);
    };

    cardEl.append(
      h("div", { class: "hod-resize-e", title: "Drag right edge to resize width", onpointerdown: startResize("e") }),
      h("div", { class: "hod-resize-s", title: "Drag bottom edge to resize height", onpointerdown: startResize("s") }),
      h("div", { class: "hod-resize-se", title: "Drag corner to resize width & height", onpointerdown: startResize("se") }),
    );
  }

  function renderPanelTools(optsTools: {
    idx: number;
    total: number;
    panel: HodPanelLayout;
    allowRowToggle: boolean;
    onMove: (delta: -1 | 1) => void;
    onCycleWidth: () => void;
    onToggleRows?: () => void;
    onRemove?: () => void;
  }): HTMLElement {
    const { idx, total, panel, allowRowToggle, onMove, onCycleWidth, onToggleRows, onRemove } = optsTools;
    return h(
      "span",
      { class: "hod-card-tools" },
      h(
        "button",
        {
          type: "button",
          class: "mini",
          "aria-label": "Move scanner earlier",
          title: "Move earlier",
          disabled: idx === 0,
          onclick: (e: Event) => (e.stopPropagation(), onMove(-1)),
        },
        "←",
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          "aria-label": "Move scanner later",
          title: "Move later",
          disabled: idx >= total - 1,
          onclick: (e: Event) => (e.stopPropagation(), onMove(1)),
        },
        "→",
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          title: "Cycle width (or drag right edge)",
          onclick: (e: Event) => (e.stopPropagation(), onCycleWidth()),
        },
        `${Math.round(panel.cols)}/12`,
      ),
      allowRowToggle && panel.cols <= 9 && onToggleRows
        ? h(
            "button",
            {
              type: "button",
              class: `mini${panel.rows === 2 ? " on" : ""}`,
              title: "Toggle 1-row / 2-row height",
              onclick: (e: Event) => (e.stopPropagation(), onToggleRows()),
            },
            `${panel.rows}R`,
          )
        : null,
      onRemove
        ? h(
            "button",
            {
              type: "button",
              class: "mini",
              "aria-label": "Remove scanner",
              title: "Remove scanner",
              onclick: (e: Event) => (e.stopPropagation(), onRemove()),
            },
            "×",
          )
        : null,
    );
  }

  const prevRankByKind = new Map<string, Map<string, number>>();
  const curRankByKind = new Map<string, Map<string, number>>();
  let rankDataRef: unknown = null;

  function syncRankMoves() {
    if (!data || data === rankDataRef) return;
    rankDataRef = data;
    const sc = data.scanners ?? {};
    for (const [kind, list] of Object.entries(sc)) {
      if (!Array.isArray(list)) continue;
      const prev = curRankByKind.get(kind);
      if (prev) prevRankByKind.set(kind, prev);
      const next = new Map<string, number>();
      list.forEach((r: any, i: number) => {
        const sym = String(r?.symbol ?? "");
        if (sym) next.set(sym, i);
      });
      curRankByKind.set(kind, next);
    }
  }

  const fmtUsdVol = (v: number | null | undefined) =>
    typeof v === "number" && Number.isFinite(v) && v > 0 ? `$${fmtVol(v)}` : "—";

  function renderRankedTable(rows: any[], kindKey = ""): HTMLElement {
    syncRankMoves();
    const jzMap: Record<string, JzEnrichment> | undefined = data?.jz_by_symbol;
    if (!rows.length) {
      return h("p", { class: "dim small", style: "padding:6px 8px" }, "No matching symbols yet.");
    }
    const isCont = kindKey === "continuation";
    const isFive = kindKey === "five_pillars";
    const prevMap = prevRankByKind.get(kindKey);
    const headCells: HTMLElement[] = [
      h("th", {}, "SYM"),
      h("th", { class: "r" }, "PX"),
      ...(isCont ? [h("th", { class: "r" }, "2W%")] : []),
      h("th", { class: "r" }, "CHG%"),
      h("th", { class: "r" }, "RVOL"),
      h("th", { class: "r" }, "5m RVOL"),
      h("th", { class: "r" }, "VOL"),
      h("th", { class: "r" }, "FLOAT"),
      h("th", { class: "r" }, "SHORT INT"),
      h("th", { class: "r" }, "$VOL"),
      h("th", { class: "r" }, "GAP%"),
      ...(isFive ? [h("th", { class: "r" }, "RANGE%")] : []),
      h("th", {}, "5P"),
    ];
    return h(
      "table",
      { class: "dense" },
      h("thead", {}, h("tr", {}, ...headCells)),
      h(
        "tbody",
        {},
        ...rows.filter((r) => passesPatternFilter(String(r.symbol ?? '')) && (!filterVolSurge || surgeMetaFor(String(r.symbol ?? ''), r).surge)).slice(0, 100).map((r, idx) => {
          const sym = String(r.symbol ?? "");
          const jz = mergeJzEnrichment(sym, jzMap);
          const met = jz?.score?.met;
          const prevIdx = prevMap?.get(sym);
          const moveEl =
            prevIdx !== undefined && prevIdx !== idx
              ? h("span", { class: prevIdx > idx ? "up small" : "down small", style: "margin-right:3px" }, prevIdx > idx ? "▲" : "▼")
              : null;
          const newsRing =
            r.news_freshness === "breaking"
              ? "ring-breaking"
              : r.news_freshness === "same_day" || jz?.news_lane?.lane === "fresh"
                ? "ring-sameday"
                : "";
          const flt = typeof r.float_shares === "number" ? r.float_shares : jz?.float?.shares;
          const gap = typeof r.gap_pct === "number" && Number.isFinite(r.gap_pct) ? r.gap_pct : null;
          const rangePct = typeof r.pos_in_range_pct === "number" && Number.isFinite(r.pos_in_range_pct) ? r.pos_in_range_pct : null;
          const cells: HTMLElement[] = [
            h(
              "td",
              { class: "nowrap" },
              moveEl,
              h("strong", { class: `sym${newsRing ? ` ${newsRing}` : ""}` }, sym),
              rowMore(sym),
              haltChip(sym),
              patternChip(sym),
              surgeChip(sym, r),
            ),
            h("td", { class: "r nowrap" }, Number(r.price ?? 0).toFixed(Number(r.price ?? 0) < 1 ? 4 : 2)),
            ...(isCont ? [pctCell(Number(r.moving_2w_pct ?? 0))] : []),
            pctCell(Number(r.change_from_close_pct ?? 0)),
            h("td", { class: `r nowrap${strong("rvol", r.relative_volume_daily)}` }, timesCell(r.relative_volume_daily)),
            h("td", { class: `r nowrap${strong("rvol5m", r.relative_volume_5m_pct)}` }, pctWords(r.relative_volume_5m_pct)),
            h("td", { class: "r nowrap" }, fmtVol(r.volume)),
            h("td", { class: "r nowrap" }, fmtVol(flt)),
            h("td", { class: "r nowrap" }, fmtVol(r.short_interest)),
            h("td", { class: "r nowrap" }, fmtUsdVol(r.dollar_volume)),
            h("td", { class: `r nowrap ${gap !== null && gap > 0 ? "up" : gap !== null && gap < 0 ? "down" : ""}` }, gap !== null ? `${gap >= 0 ? "+" : ""}${gap.toFixed(1)}%` : "—"),
            ...(isFive ? [h("td", { class: "r nowrap" }, rangePct !== null ? `${Math.round(rangePct)}%` : "—")] : []),
            h("td", { class: "small nowrap" }, typeof met === "number" ? `${met}/5` : "—"),
          ];
          const row = h(
            "tr",
            { class: `hod-row${selectedSym === sym ? " sel" : ""}`, onclick: () => openSymbol(sym) },
            ...cells,
          );
          return stockAt(row, sym, Number(r.price) || null);
        }),
      ),
    );
  }

  function streamCount(rows: HodCollapsedRow[]): string {
    if (streamMode === "consolidated") return `${rows.length} rows`;
    const times = rows.reduce((n, r) => n + (r.pops?.length ?? 1), 0);
    return `${rows.length} symbol${rows.length === 1 ? "" : "s"} · ${times} alert${times === 1 ? "" : "s"}`;
  }

  function buildDashCard(
    p: HodPanelLayout,
    idx: number,
    gridEl: HTMLElement,
    allIds: string[],
  ): HTMLElement {
    const baseMetas: { kind: string; name: string; primary_metric: string }[] = data?.ranked_meta ?? [];
    const metas = [...baseMetas, { kind: "reversal", name: "Reversal (Live)", primary_metric: "RSI 2m / 5m Streak" }];
    const kindKey = p.scanner ?? "top_gainers";
    const meta = metas.find((m) => m.kind === kindKey) ?? { kind: kindKey, name: kindKey, primary_metric: "Change %" };
    const isRev = !p.kind || p.kind === "ranked" ? kindKey === "reversal" : false;
    const rows: any[] = isRev ? (data?.reversals ?? []) : (data?.scanners?.[kindKey] ?? []);
    const isMom = p.kind === "momentum";
    const momRows = isMom ? activeRows() : [];

    const optionMetas = metas.some((m) => m.kind === kindKey) ? metas : [{ kind: kindKey, name: kindKey, primary_metric: "" }, ...metas];
    const sel = !isMom
      ? h(
          "select",
          {
            "aria-label": "Ranked scanner selector",
            onchange: (e: Event) => {
              p.scanner = (e.target as HTMLSelectElement).value;
              saveHodLayout(layout);
              pendingPollRender = false;
              renderBody();
            },
            onblur: () => {
              if (pendingPollRender && canRenderPollNow()) {
                pendingPollRender = false;
                renderBody();
              }
            },
          },
          ...optionMetas.map((m) => h("option", { value: m.kind, selected: m.kind === kindKey }, m.name)),
        )
      : null;

    const hideBtn = h(
      "button",
      {
        type: "button",
        class: `mini hod-hide-btn${p.collapsed ? " on" : ""}`,
        "aria-pressed": String(Boolean(p.collapsed)),
        title: p.collapsed ? "Show scanner rows" : "Hide scanner rows (keeps layout and preset)",
        onclick: (e: Event) => {
          e.stopPropagation();
          p.collapsed = !p.collapsed;
          saveHodLayout(layout);
          renderBody();
        },
      },
      p.collapsed ? "Show" : "Hide",
    );

    const headEl = h(
      "div",
      { class: "hod-card-head" },
      !layout.locked ? h("span", { class: "hod-grip", "aria-hidden": "true" }, "⋮⋮") : null,
      isMom ? h("strong", { class: "hod-card-title" }, "HOD MOMENTUM STREAM") : sel,
      h("span", { class: "dim small nowrap" }, isMom ? streamCount(momRows) : `${rows.length} rows`),
      !layout.locked
        ? h(
            "span",
            { class: "hod-card-tools" },
            hideBtn,
            ...renderPanelTools({
              idx,
              total: layout.dashPanels.length,
              panel: p,
              allowRowToggle: true,
              onMove: (delta) => {
                layout.dashPanels = moveHodItem(layout.dashPanels, idx, idx + delta, delta < 0 ? "before" : "after");
                saveHodLayout(layout);
                renderBody();
              },
              onCycleWidth: () => {
                const steps = [4, 6, 8, 12];
                const nextCols = steps.find((w) => w > p.cols) ?? steps[0];
                layout.dashPanels[idx] = resizeHodPanel(p, { cols: nextCols });
                saveHodLayout(layout);
                renderBody();
              },
              onToggleRows: () => {
                layout.dashPanels[idx] = resizeHodPanel(p, { rows: p.rows === 2 ? 1 : 2 });
                saveHodLayout(layout);
                renderBody();
              },
              onRemove:
                p.kind === "ranked"
                  ? () => {
                      layout.dashPanels = layout.dashPanels.filter((x) => x.id !== p.id);
                      saveHodLayout(layout);
                      redraw();
                    }
                  : undefined,
            }).childNodes,
          )
        : h("span", { class: "hod-card-tools" }, hideBtn),
    );

    const content = isMom ? renderMomentumTable() : isRev ? renderReversalTable() : renderRankedTable(rows, kindKey);
    const bodyWrap = content.classList.contains("scroll") ? content : h("div", { class: "scroll" }, content);
    const cardEl = h(
      "div",
      {
        class: `panel hod-card ${isMom ? "hod-dash-main" : "hod-rank-card"}`,
        "data-hod-panel-id": p.id,
      },
      headEl,
      bodyWrap,
    );
    applyCardGridStyle(cardEl, p);

    if (!layout.locked) {
      attachCardDrag(headEl, cardEl, gridEl, p.id, isMom ? "HOD MOMENTUM STREAM" : meta.name, (fromId, toId, pos) => {
        const fromIdx = allIds.indexOf(fromId);
        const toIdx = allIds.indexOf(toId);
        if (fromIdx < 0 || toIdx < 0) return;
        layout.dashPanels = moveHodItem(layout.dashPanels, fromIdx, toIdx, pos);
        saveHodLayout(layout);
        renderBody();
      });
    }
    attachCardResize(cardEl, gridEl, (id) => layout.dashPanels.find((x) => x.id === id), (next) => {
      if (gridEl.classList.contains("is-sized")) layout.sized = true;
      layout.dashPanels = layout.dashPanels.map((x) => next.find((n) => n.id === x.id) ?? x);
    });
    return cardEl;
  }

  function renderBody() {
    if (tab !== "paperbot" && pbView) {
      pbView.stop();
      pbView = null;
    }
    if (tab === "classic") return;

    const focused = document.activeElement;
    const focusKey = focused instanceof HTMLElement && bodyHost.contains(focused) ? focused.dataset.hodToggle : undefined;
    const savedScroll = new Map<string, { top: number; left: number }>();
    for (const card of bodyHost.querySelectorAll<HTMLElement>("[data-hod-panel-id]")) {
      const id = card.dataset.hodPanelId;
      const sc = card.querySelector<HTMLElement>(".scroll");
      if (id && sc) savedScroll.set(id, { top: sc.scrollTop, left: sc.scrollLeft });
    }

    if (find) {
      const table = findList ? renderRankedTable(data?.scanners?.[findList] ?? [], findList) : tab === "reversal" ? renderReversalTable() : renderMomentumTable();
      clear(bodyHost, h("div", { class: "hod-card", "data-hod-panel-id": findList || "momentum" }, table.classList.contains("scroll") ? table : h("div", { class: "scroll" }, table)));
    } else if (tab === "momentum") {
      const momTable = renderMomentumTable();
      const wrap = momTable.classList.contains("scroll") ? momTable : h("div", { class: "scroll" }, momTable);
      clear(
        bodyHost,
        h(
          "div",
          { class: "panel hod-card hod-dash-main", "data-hod-panel-id": "momentum-solo" },
          h("div", { class: "hod-card-head" }, h("strong", { class: "hod-card-title" }, "HOD MOMENTUM STREAM")),
          wrap,
        ),
      );
    } else if (tab === "reversal") {
      const revTable = renderReversalTable();
      const wrap = revTable.classList.contains("scroll") ? revTable : h("div", { class: "scroll" }, revTable);
      const revRows: ReversalCollapsedRow[] = data?.reversals ?? [];
      clear(
        bodyHost,
        h(
          "div",
          { class: "panel hod-card hod-dash-main", "data-hod-panel-id": "reversal-solo" },
          h(
            "div",
            { class: "hod-card-head" },
            h("strong", { class: "hod-card-title" }, "REVERSAL STREAM"),
            h("span", { class: "dim small nowrap" }, `${revRows.length} rows`),
          ),
          wrap,
        ),
      );
    } else if (tab === "paperbot") {
      if (!pbView || !bodyHost.querySelector(".pb-wrap")) {
        pbView?.stop();
        clear(bodyHost);
        const pbHost = h("div", { class: "hod-pb-host", "data-hod-panel-id": "paperbot-solo" });
        bodyHost.append(pbHost);
        pbView = patternBotView(pbHost, (sym) => openSymbol(sym));
      }
      return;
    } else if (tab === "ranked") {
      const metas = orderedRankedMetas<{ kind: string; name: string; primary_metric: string }>(data?.ranked_meta ?? [], layout.rankedOrder);
      const gridEl = h("div", { class: "hod-ranked-grid" });
      const allIds = metas.map((m) => m.kind);
      const panelFor = (kind: string): HodPanelLayout => ({
        id: kind,
        kind: "ranked",
        scanner: kind,
        rows: 1,
        ...(layout.rankedSizes[kind] ?? { cols: 4, heightPx: 320 }),
        ...(layout.rankedCollapsed[kind] ? { collapsed: true } : {}),
      });
      const cards = metas.map((m, idx) => {
        const isCollapsed = Boolean(layout.rankedCollapsed[m.kind]);
        const panel = panelFor(m.kind);
        const rows: any[] = data?.scanners?.[m.kind] ?? [];
        const hideBtn = h(
          "button",
          {
            type: "button",
            class: `mini hod-hide-btn${isCollapsed ? " on" : ""}`,
            "aria-pressed": String(isCollapsed),
            title: isCollapsed ? "Show scanner rows" : "Hide scanner rows (keeps layout and preset)",
            onclick: (e: Event) => {
              e.stopPropagation();
              if (layout.rankedCollapsed[m.kind]) delete layout.rankedCollapsed[m.kind];
              else layout.rankedCollapsed[m.kind] = true;
              saveHodLayout(layout);
              renderBody();
            },
          },
          isCollapsed ? "Show" : "Hide",
        );
        const headEl = h(
          "div",
          { class: "hod-card-head" },
          !layout.locked ? h("span", { class: "hod-grip", "aria-hidden": "true" }, "⋮⋮") : null,
          h("strong", { class: "hod-card-title", title: m.name }, m.name),
          h("span", { class: "dim small nowrap" }, `${rows.length} rows`),
          !layout.locked
            ? h(
                "span",
                { class: "hod-card-tools" },
                hideBtn,
                ...renderPanelTools({
                  idx,
                  total: metas.length,
                  panel,
                  allowRowToggle: false,
                  onMove: (delta) => {
                    const baseOrder = layout.rankedOrder.length ? orderedRankedMetas(metas, layout.rankedOrder).map((x) => x.kind) : allIds;
                    layout.rankedOrder = moveHodItem(baseOrder, idx, idx + delta, delta < 0 ? "before" : "after");
                    saveHodLayout(layout);
                    renderBody();
                  },
                  onCycleWidth: () => {
                    const steps = [4, 6, 8, 12];
                    const nextCols = steps.find((w) => w > panel.cols) ?? steps[0];
                    const next = resizeHodPanel(panel, { cols: nextCols });
                    layout.rankedSizes[m.kind] = sizeOf(next);
                    saveHodLayout(layout);
                    renderBody();
                  },
                }).childNodes,
              )
            : h("span", { class: "hod-card-tools" }, hideBtn),
        );
        const cardEl = h(
          "div",
          { class: "panel hod-card hod-rank-card", "data-hod-panel-id": m.kind },
          headEl,
          h("div", { class: "scroll" }, renderRankedTable(rows, m.kind)),
        );
        applyCardGridStyle(cardEl, panel);
        if (!layout.locked) {
          attachCardDrag(headEl, cardEl, gridEl, m.kind, m.name, (fromId, toId, pos) => {
            const baseOrder = orderedRankedMetas(metas, layout.rankedOrder).map((x) => x.kind);
            const fromIdx = baseOrder.indexOf(fromId);
            const toIdx = baseOrder.indexOf(toId);
            if (fromIdx < 0 || toIdx < 0) return;
            layout.rankedOrder = moveHodItem(baseOrder, fromIdx, toIdx, pos);
            saveHodLayout(layout);
            renderBody();
          });
        }
        attachCardResize(cardEl, gridEl, (id) => (allIds.includes(id) ? panelFor(id) : undefined), (next) => {
          for (const n of next) layout.rankedSizes[n.id] = sizeOf(n);
        });
        return cardEl;
      });
      gridEl.append(...cards);
      clear(bodyHost, gridEl);
    } else {
      const gridEl = h("div", { class: `hod-dash-grid${layout.sized ? " is-sized" : ""}` });
      const allIds = layout.dashPanels.map((p) => p.id);
      const cards = layout.dashPanels.map((p, idx) => buildDashCard(p, idx, gridEl, allIds));
      gridEl.append(...cards);
      clear(bodyHost, gridEl);
    }

    for (const card of bodyHost.querySelectorAll<HTMLElement>("[data-hod-panel-id]")) {
      const id = card.dataset.hodPanelId;
      const prev = id ? savedScroll.get(id) : undefined;
      const sc = card.querySelector<HTMLElement>(".scroll");
      if (prev && sc) {
        sc.scrollTop = prev.top;
        sc.scrollLeft = prev.left;
      }
    }
    if (focusKey) [...bodyHost.querySelectorAll<HTMLElement>("[data-hod-toggle]")].find((b) => b.dataset.hodToggle === focusKey)?.focus({ preventScroll: true });
  }

  async function ensureDrawerChart(sym: string) {
    if (!sym || stopped || drawerHost.hidden) return;
    if (!inspectView || inspectChartSize !== inspectSize) {
      pbView?.stop();
    pbView = null;
    inspectView?.dispose();
      inspectChartSize = inspectSize;
      const [schwab, webull, moomoo, alpaca] = await Promise.all([
        schwabStatus(),
        typeof webullStatus === "function" ? webullStatus() : Promise.resolve(undefined),
        typeof moomooStatus === "function" ? moomooStatus() : Promise.resolve(undefined),
        typeof alpacaStatus === "function" ? alpacaStatus() : Promise.resolve(undefined),
      ]);
      if (stopped) return;
      inspectView = chartView({
        schwab,
        webull,
        moomoo,
        alpaca,
        state: hodChartState(inspectSize),
      });
      inspectView.menus.append(inspectRec);
      clear(chartContainer, inspectView.menus, inspectView.el);
      inspectChartFor = "";
    }
    if (inspectChartFor !== sym) {
      inspectChartFor = sym;
      recordAbout(inspectRec, sym);
      await inspectView.show(sym);
    }
  }

  function openSymbol(sym: string, shareLink = true) {
    const clean = symbolParam(sym) ?? sym.trim().toUpperCase();
    if (!clean) return;
    selectedSym = clean;
    lastDrawerKey = "";
    if (shareLink) linkCtl.share(clean);
    find?.picked(clean);
    renderDrawer();
    renderBody();
  }

  function renderDrawer() {
    // Find shows the picked symbol in the windows linked with it.
    if (!selectedSym || (find && linkCtl.link() !== "none")) {
      drawerHost.hidden = true;
      lastDrawerKey = "";
      placeChart();
      return;
    }
    drawerHost.hidden = false;
    const sym = selectedSym;
    stockAt(drawerHost, sym, () => inspectView?.lastPrice?.()?.price ?? null);
    const jz = mergeJzEnrichment(selectedSym, data?.jz_by_symbol);
    lastDrawerKey = JSON.stringify([selectedSym, inspectSize, jz ?? null]);
    const floatIn = h("input", { type: "number", step: "0.1", min: "0", placeholder: "M shares", class: "th" }) as HTMLInputElement;
    const floatMsg = h("span", { class: "small" });
    const sizeBtns = (["10s", "1m", "5m", "15m", "1h", "1D"] as HodChartSize[]).map((sz) =>
      h(
        "button",
        {
          type: "button",
          class: `mini${inspectSize === sz ? " on" : ""}`,
          onclick: () => {
            inspectSize = sz;
            lastDrawerKey = "";
            renderDrawer();
          },
        },
        sz,
      ),
    );

    const headRow = h(
      "div",
      { class: "hod-drawer-head", title: find ? null : "Drag to move the chart", onpointerdown: (ev: Event) => moveChart(ev as PointerEvent, `${sym} chart`) },
      find ? null : h("span", { class: "hod-grip", "aria-hidden": "true" }, "⋮⋮"),
      h("strong", { class: "sym" }, selectedSym),
      addButton(selectedSym, "line", () => inspectView?.lastPrice?.()?.price ?? null),
      h("span", { class: "seg" }, ...sizeBtns),
      h("a", { class: "button mini primary", href: `/?symbol=${encodeURIComponent(selectedSym)}`, "data-nav": "1" }, "Open in Day Desk ↗"),
      h("button", { type: "button", class: "mini", onclick: () => opts.onOpenClassic(selectedSym) }, "JZ Checklist"),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            selectedSym = "";
            lastDrawerKey = "";
            drawerHost.hidden = true;
            placeChart();
            inspectView?.dispose();
            inspectView = null;
          },
        },
        "×",
      ),
    );

    const facts = h(
      "div",
      { class: "hod-drawer-facts small" },
      haltLinesFor(sym, () => {
        const p = inspectView?.lastPrice?.();
        return p?.symbol === sym ? p.price : null;
      }),
      h("div", {}, "5 Pillars: ", h("strong", {}, `${jz?.score?.met ?? "—"}/5`)),
      jz?.missing?.length ? h("div", { class: "dim" }, `Missing: ${jz.missing.join(", ")}`) : null,
      jz?.news_lane?.headline ? h("div", {}, `News (${jz.news_lane.lane ?? "—"}): ${jz.news_lane.headline}`) : null,
      h(
        "div",
        { class: "row" },
        h("span", { class: "dim" }, "Float"),
        floatIn,
        h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: async () => {
              const r = await post("/api/scanner/float", { symbol: selectedSym, shares: Math.round(Number(floatIn.value) * 1e6) });
              const err = errorOf(r);
              clear(floatMsg, err ? note(err, "bad") : note("Saved", "good"));
              void poll(true);
            },
          },
          "Set M",
        ),
        floatMsg,
      ),
    );

    clear(drawerHost, headRow, chartContainer, chartFoot, facts);
    placeChart();
    void ensureDrawerChart(selectedSym);
  }

  const asleep = () => stopped || document.hidden || replayEvents !== null || tab === "classic";

  function showRows() {
    pendingPollRender = !canRenderPollNow();
    if (!pendingPollRender) renderBody();
  }

  /** What is in `data` changed: sound, count, then rows. */
  function changed() {
    if (anyNew(data)) chime.ask();
    if (find) paintBars();
    count.textContent = data?.stats ? `${data.stats.tracked_symbols ?? 0} syms · ${data.stats.alert_rows ?? 0} alerts` : "";
    repaint.ask();
  }

  /** `now`: in place of an ask on its way, which may be older than what was missed. */
  async function poll(now = false) {
    if (asleep() || (pollInFlight && !now)) return;
    pollInFlight = true;
    const seq = ++pollSeq;
    try {
      const r = await getWithin("/api/scanner/hod", POLL_WAIT_MS);
      if (stopped || seq !== pollSeq) return;
      failed = errorOf(r);
      light.fail(failed && `Alerts not read: ${failed}`);
      if (failed && !data) return renderBody();
      if (failed) return say("scanner.alerts-read", `The scanner's alerts could not be read, so new ones may be missing: ${failed}`, { still: () => failed !== null });
      clear(msgHost);
      data = r.data;
      hearLight(data);
      const missed = liveRows.land(data);
      changed();
      if (missed) void poll(true);
      if (selectedSym && !isInteracting && !drawerHost.contains(document.activeElement)) {
        const nextKey = JSON.stringify([
          selectedSym,
          inspectSize,
          mergeJzEnrichment(selectedSym, data?.jz_by_symbol) ?? null,
        ]);
        if (nextKey !== lastDrawerKey) renderDrawer();
      }
    } finally {
      if (seq === pollSeq) pollInFlight = false;
    }
  }

  const offLive = onScannerLive((said) => {
    if (said.kept || asleep() || !root.isConnected) return;
    const missed = said.missed || liveRows.take(data, said);
    if (said.alert && data) changed();
    if (missed) void poll(true);
  });
  const onVisible = () => void poll(true);
  const onPress = () => {
    pressedAt = Date.now();
  };
  const onLift = () => {
    if (!pressedAt) return;
    window.setTimeout(() => {
      pressedAt = 0;
      if (pendingPollRender && !stopped) showRows();
    }, CLICK_MS);
  };
  document.addEventListener("visibilitychange", onVisible);
  bodyHost.addEventListener("pointerdown", onPress);
  window.addEventListener("pointerup", onLift);
  window.addEventListener("pointercancel", onLift);

  renderReplayBar();
  renderBody();
  if (selectedSym) renderDrawer();
  void poll();

  pollTimer = window.setInterval(() => {
    if (!root.isConnected) {
      stop();
      return;
    }
    void poll();
  }, POLL_MS);

  function stop() {
    stopped = true;
    linkCtl.stop();
    halts.dispose();
    offLive();
    light.stop();
    chime.stop();
    repaint.stop();
    document.removeEventListener("visibilitychange", onVisible);
    window.removeEventListener("pointerup", onLift);
    window.removeEventListener("pointercancel", onLift);
    window.removeEventListener("resize", placeChart);
    pageSizes?.disconnect();
    chartSizes?.disconnect();
    activeCleanup?.();
    activeCleanup = null;
    window.clearInterval(pollTimer);
    window.clearInterval(replayTimer);
    inspectView?.dispose();
    inspectView = null;
  }

  return {
    stop,
    setTab(t: HodWorkspaceTab) {
      const back = tab === "classic" && t !== "classic";
      tab = find && t !== "classic" ? "momentum" : t;
      paintBars();
      if (t !== "classic") renderBody();
      if (back) void poll(true);
    },
    selectSymbol(sym: string) {
      openSymbol(sym);
    },
  };
}
