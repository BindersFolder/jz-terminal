import {
  createChart,
  AreaSeries,
  BarSeries,
  BaselineSeries,
  CandlestickSeries,
  ColorType,
  HistogramSeries,
  LineSeries,
  LineStyle,
  type AutoscaleInfo,
  type IChartApi,
  type ISeriesApi,
  type MouseEventParams,
  type SeriesType,
  type Time,
} from "lightweight-charts";
import { volumeCandle, volumeCandles } from "./volcandles";
import { keepFullChart } from "./fullchart";
import { captureControls, quoteTrade, type ProvisionalQuoteSnapshot } from "./replay/capture";
import { get, getWithin, errorOf, currentRequestSeq, onWireClock, type Reply } from "./api";
import { h, num, clear, hint } from "./ui";
import { moomooBox } from "./moomoo";
import { say } from "./notices";
import { sessionBands } from "./sessionbands";
import { placeTip } from "./tip";
import { readCachedSymbolNews, type NewsMarkerItem } from "./news";
import {
  CANDLE_PALETTES,
  CANDLE_SPACING_PX,
  CHART_SETTINGS_STORAGE_KEY,
  buildPassiveTradeMarks,
  getChartSettingsServerMessage,
  getGlobalChartSettings,
  hasSavedGlobalChartSettings,
  isEmptyPartialSettings,
  priorOf,
  priorSection,
  readCachedPassiveDesk,
  readCachedPassiveOptionBook,
  resolveChartSettings,
  subscribeGlobalChartSettings,
  type ChartSettings,
  type PartialChartSettings,
  type VolumePlacement,
} from "./chartsettings";
import { openChartSettingsDialog, prefersReducedMotion, sessionShadingColor, type ChartSettingsDialogHandle } from "./chartsettings_ui";
import { INTRA_TIMEFRAME, TIMEFRAME } from "./drawings/model";
import { placeDrawer } from "./drawerroom";
import { drawingHosts, mountDrawings, toolsWithoutBars, type Undraw } from "./drawings/panel";
import { quoteHeader } from "./quoteHeader";
import { chartHaltLines } from "./haltlines";
import { haltBadge } from "./halts";
import { BROKER_EVENT, brokerMeta, getActiveBroker, type ActiveBroker } from "./activeBroker";
import { TONE_EVENT, toneChartBg } from "./theme";
import { loadSrOpts, onSrOpts, srZones, type SrZone } from "./srzones";
import {
  baseSizeForCustomTf,
  buildSecondBars,
  combineBackfillAndLiveTicks,
  extendSessionVwap,
  isSecondTf,
  kagi,
  lineBreak,
  mergeSecondContext,
  mergeTickBackfill,
  parseCustomTf,
  pointFigure,
  rangeBars,
  renko,
  resampleBars,
  type LiveTick,
} from "./qtseries";
import { createQtChartAddon } from "./qtcharts";
import { JZ_RANGE_PRESETS, barTimeToUtc, parseJzSpan } from "./qtdrawings";
import { balanceChartPanes, capturePaneRatios } from "./chartpanes";
import { detectInstrumentKind, getServerPhase, isUsTradingDay, tradingHoursBadge, usCloseMinute } from "./tradinghours";
import {
  aggregate,
  bollinger,
  covers,
  DAY_SPANS,
  dateOf,
  dayOf,
  ema,
  gatewayQuiet,
  heikinAshi,
  HOUR_PARTS,
  HOURS,
  INTRA_SPANS,
  inRegular,
  intraIndex,
  isIntra,
  lagMinutes,
  macd,
  mergeBars,
  minuteReadDue,
  nyParts,
  PLAN,
  priceWords,
  probed,
  rangeIndex,
  RANGES,
  readOf,
  refreshOf,
  rsi,
  schwabBarsDue,
  sessionPhaseAt,
  SIZE_NAME,
  SIZE_SECS,
  formatRelVol,
  relativeVolume,
  relVolTier,
  sma,
  rollingAvgVolPerMin,
  START_SPAN,
  START_VIEW,
  tickDue,
  volumeWords,
  wallSecWords,
  wallWords,
  whenWords,
  weekWords,
  S_DAY_SPANS,
  S_INTRA_SPANS,
  schwabRead,
  schwabSizes,
  schwabOpen,
  schwabRefresh,
  barStartFrom,
  nyWall,
  nyClock,
  dataTime,
  FRESH_S,
  oldMark,
  oldWords,
  priceTime,
  quoteMark,
  STANDS_S,
  STOPPED_S,
  quoteWords,
  pos,
  regularTrade,
  lastTrade,
  type Offers,
  type IntraSize,
  type DaySize,
  type IBar,
  type PBar,
  type Range,
  type Session,
  type Size,
  type View,
  PRIOR,
  PRIOR_KEYS,
  priorDay,
  priorMore,
  priorNext,
  priorPeriod,
  priorSoon,
  tradable,
  type PriorHeld,
  type PriorKey,
  type PriorLevel,
  type PriorMore,
  type PriorRead,
} from "./chartdata";

export const CHART_COLORS = {
  bg: "#000000",
  text: "#9a9a9a",
  grid: "#161616",
  border: "#2a2a2a",
  up: "#5fd38d",
  down: "#ff7b72",
};

export type DrawHosts = ReturnType<typeof drawingHosts>;
export { drawingHosts };

export const MINUTE_MS = 60_000;
const LATE_MIN = 3;
const LAG_READS = 5;
export const FRESH_MS = 2 * 60_000;
export const KEPT_MS = 45_000;
export const QUIET_AFTER_FAIL_MS = 5 * MINUTE_MS;
const SCHWAB_QUIET_MS = 2 * MINUTE_MS;

export type ChartType =
  | "candles"
  | "hollow"
  | "volcandles"
  | "bars"
  | "highlow"
  | "line"
  | "linemarkers"
  | "step"
  | "area"
  | "baseline"
  | "columns"
  | "heikin"
  | "renko"
  | "linebreak"
  | "rangebars"
  | "kagi"
  | "pnf";
export const TYPES: [ChartType, string][] = [
  ["candles", "Candles"],
  ["hollow", "Hollow candles"],
  ["volcandles", "Volume candles"],
  ["bars", "Bars"],
  ["highlow", "High-low"],
  ["line", "Line"],
  ["linemarkers", "Line with markers"],
  ["step", "Step line"],
  ["area", "Area"],
  ["baseline", "Baseline"],
  ["columns", "Columns"],
  ["heikin", "Heikin Ashi"],
  ["renko", "Renko"],
  ["linebreak", "Line break"],
  ["rangebars", "Range bars"],
  ["kagi", "Kagi"],
  ["pnf", "Point & figure"],
];
export type Ind = "volume" | "rvol" | "vwap" | "ema9" | "ema20" | "ema200" | "ma20" | "ma50" | "ma200" | "bb" | "rsi" | "macd" | "sessions";
export const INDS: [Ind, string][] = [
  ["volume", "Volume"],
  ["rvol", "Relative Volume (RVOL)"],
  ["vwap", "VWAP (bars inside the day)"],
  ["ema9", "EMA 9"],
  ["ema20", "EMA 20"],
  ["ema200", "EMA 200"],
  ["ma20", "MA 20"],
  ["ma50", "MA 50"],
  ["ma200", "MA 200"],
  ["bb", "Bollinger bands"],
  ["rsi", "RSI 14"],
  ["macd", "MACD"],
  ["sessions", "Session shading (bars inside the day)"],
];
export const IND_COLOR: Record<string, string> = {
  ema9: "#ffcf5c",
  ema20: "#7ee787",
  ema200: "#ff7b72",
  ma20: "#ff8ad8",
  ma50: "#d6a6ff",
  ma200: "#ffffff",
  bb: "#c8a46a",
  rsi: "#ffb000",
  rvol: "#38bdf8",
  macd: "#ff8ad8",
  signal: "#ff9e3d",
  vwap: "#5fd3ff",
};
export const IND_HELP =
  "VWAP: the day's volume-weighted average price, above = buyers in control (resets 4:00 am ET). " +
  "EMAs: moving averages, 9/20 short-term support, 200 a big daily level. " +
  "MACD: momentum, avoid buying breakouts while the 1-minute MACD is negative. " +
  "Volume: shares traded in each bar, in its own pane. " +
  "RVOL: current volume divided by normal (20-day / time-of-day when available, else 20-bar average); 2x or more in bold.";
export const AREA_COLOR = "#c8c8c8";

const TYPE_KEY = "chart.type";
const IND_KEY = "chart.ind";
const HIDDEN_INDS_KEY = "jz.chart.hiddenInds.v1";
const NEWS_HIDDEN_KEY = "chart.news.hidden";
const SR_KEY = "chart.sr";
const PRIOR_KEY = "chart.prior";
const PRIOR_NONE = { prior: undefined };
/** Candles are read each minute: a read counts as whole for this long after it. */
const PRIOR_GRACE_MS = 90_000;
/** A chart this wide has room for the prior high/low button in its line. */
const PRIOR_ROOM_PX = 820;
/** A read for the prior highs and lows that failed is made again after this long, then after twice as long each time, up to the most. */
const PRIOR_AGAIN_MS = [60_000, 900_000];
/** A session tag's width and height. */
const TAG_PX = [38, 18];
const TOOLS_KEY = "chart.tools";

const IND_SHORT: Record<Ind, string> = {
  volume: "Vol",
  rvol: "RVOL",
  vwap: "VWAP",
  ema9: "EMA 9",
  ema20: "EMA 20",
  ema200: "EMA 200",
  ma20: "MA 20",
  ma50: "MA 50",
  ma200: "MA 200",
  bb: "BB 20",
  rsi: "RSI 14",
  macd: "MACD",
  sessions: "Sessions",
};
const IND_KEYWORDS: Partial<Record<Ind, string>> = {
  volume: "current volume vol relative volume rvol shares day volume",
  rvol: "relative volume rvol current volume ratio vol spike",
};
const IND_CATEGORIES: Partial<Record<Ind, string>> = {
  volume: "volume",
  rvol: "volume",
};
const SUBPANE_INDS = new Set<Ind>(["volume", "rvol", "rsi", "macd"]);

function load<T>(key: string, ok: (v: unknown) => v is T, fallback: T): T {
  try {
    const v = JSON.parse(localStorage.getItem(key) ?? "null");
    return ok(v) ? v : fallback;
  } catch {
    return fallback;
  }
}
function save(key: string, v: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(v));
  } catch {
  }
}
const isType = (v: unknown): v is ChartType => TYPES.some(([t]) => t === v);
const isSource = (v: unknown): v is Source => v === "ibkr" || v === "schwab" || v === "webull" || v === "moomoo" || v === "alpaca";
const isInds = (v: unknown): v is Ind[] => Array.isArray(v) && v.every((x) => INDS.some(([i]) => i === x));

export interface ChartState {
  source: Source;
  range: Range;
  size: Size;
  type: ChartType;
  inds: Ind[];
  ext: boolean;
  settings?: PartialChartSettings;
}

export interface ChartView {
  /** The buttons of the line under the candles. They are in `el` already. */
  menus: HTMLElement;
  el: HTMLElement;
  /** What the source's name at the chart's foot opens says these too. */
  notes?: HTMLElement;
  /** The chart's "⋯": two of its columns for what the page around it adds, and what its button says while something is not as usual. */
  more?: { btn: HTMLElement; beside: HTMLElement; keep: HTMLElement; say(about: string, word: string): void };
  show(symbol: string): Promise<void>;
  dispose(): void;
  setPaused?(paused: boolean): void;
  source(): Source;
  symbol?(): string;
  /** The recording behind "Record" in the chart's "⋯". `hear` is told when it starts, and when it ends with when it is saved; `said` then says what came of it. */
  recorder?: { toggle(): void; on(): boolean; hear(fn: (on: boolean, saved?: Promise<void>) => void): void; said: HTMLElement };
  /** What is drawn now. */
  state(): ChartState;
  /** What to keep for this chart: the view picked, also while other bars stand in for it. */
  kept?(): ChartState;
  effectiveSettings(): ChartSettings;
  overrides(): PartialChartSettings | undefined;
  setOverrides(next: PartialChartSettings | undefined, notify?: boolean): void;
  setPassiveDesk?(desk: unknown): void;
  setPassiveOptionBook?(optionBook: unknown): void;
  setStaticQuote?(quote: unknown): void;
  setMarks(marks: PriceMark[]): void;
  onPricePick(fn: ((price: number) => void) | null): void;
  onMarkDrag(fn: ((key: string, price: number) => void) | null): void;
  onMarkDragEdge(fn: ((key: string, edge: "start" | "end" | "cut", why?: DragCut) => void) | null): void;
  endDrag(): void;
  onMarkCancel(fn: ((key: string) => void) | null): void;
  /** Lines of another owner, beside those of setMarks: neither's repaint or hooks touch the other's. */
  markLayer?(hands: MarkHands): MarkLayer;
  setSuppressStaticQuasiLines?(on: boolean): void;
  lastPrice(): ChartPrice | null;
  onPrice(fn: (() => void) | null): void;
  restDrawing(): void;
  onDrawingTool(fn: (() => void) | null): void;
  onLate(fn: ((late: Late | null) => void) | null): void;
  zoom?(factor: number): void;
  pan?(deltaBars: number): void;
  fit?(): void;
  stepTimeframe?(delta: -1 | 1): void;
  toggleExt?(): void;
}

let activeChart: ChartView | null = null;
export function getActiveChart(): ChartView | null {
  return activeChart;
}

/** The widest a candle is when a chart opens; zooming in goes on to MAX_BAR_SPACING_PX. */
const OPEN_BAR_PX = 22;
const MAX_BAR_SPACING_PX = 200;
/** Candles get narrower than this only where the span asked for needs it. */
const MIN_BAR_SPACING_PX = 0.5;
const SAID_MS = 8000;

function priceFormatFor(bars: CBar[]): { type: "price"; precision: number; minMove: number } {
  let maxPx = 0;
  for (const b of bars) {
    for (const v of [b.high, b.close, b.open, b.low]) {
      if (typeof v === "number" && Number.isFinite(v) && v > maxPx) maxPx = v;
    }
  }
  if (maxPx > 0 && maxPx < 0.01) return { type: "price", precision: 6, minMove: 0.000001 };
  if (maxPx > 0 && maxPx < 1) return { type: "price", precision: 4, minMove: 0.0001 };
  return { type: "price", precision: 2, minMove: 0.01 };
}

export interface ChartPrice {
  price: number;
  words: string;
  src: string;
  symbol: string;
}

export function quoteNamed(q: any, phase: string, s?: Session): string {
  const w = quoteWords(q, phase, s);
  const rt = w.text.split(" · ")[1] ?? "";
  if (!w.warn && rt === "REAL-TIME") return "Schwab, live";
  return `Schwab, ${rt === "NOT SAID" ? "real-time not said" : rt.toLowerCase()}`;
}

export interface Late {
  m: number;
  how: "measured" | "floor" | "assumed";
}

export function lateBoxWords(l: Late): string {
  if (l.how === "floor") return `The chart is at least ${l.m} minutes late: the live price may differ.`;
  return `The chart is about ${l.m} minutes late${l.how === "measured" ? " (measured)" : ""}: the live price may differ.`;
}

function ageWords(m: number): string {
  const n = Math.max(1, m);
  return `IBKR's last bar is ${n} minute${n === 1 ? "" : "s"} old`;
}

export function backWords(url: string | null): string {
  if (!url) return "Back on SCHWAB by itself when Schwab's status changes; asked again each minute.";
  const what = url.startsWith("/api/schwab/quote") ? "Schwab's quote has" : "Schwab's bars have";
  return `Back on SCHWAB by itself once ${what} answered twice in a row; asked again each minute.`;
}

const SAY_OLD_MS = 5_000;
function oldSaid(mark: string, sym: string, from: string): [key: string, words: string] {
  if (mark === "no price") return ["chart.no-price", `${from} sends no price for ${sym} now.`];
  if (mark === "delayed") return ["chart.delayed", `${from}'s price for ${sym} comes with a delay. It is drawn dim.`];
  if (mark.startsWith("old")) return ["chart.old-price", `${from} has sent no new price for ${sym}. The last one is drawn dim until a new one comes.`];
  return ["chart.age-unknown", `${from} does not say how old its price for ${sym} is. It is drawn dim.`];
}

/** The last price's label on the axis while that price is old. */
const OLD_COLOR = "#787b86";

export function lateLineWords(l: Late): string {
  if (l.how === "measured") return `IBKR bars, about ${l.m} minutes late (measured: ${ageWords(l.m)}).`;
  return `IBKR bars: this account's are ${l.how === "floor" ? "at least" : "about"} ${l.m} minutes late.`;
}

/** Why a drag was cut: Esc, a pointer or touch that was lost, its line gone, or the chart drawn again. */
export type DragCut = "esc" | "lost" | "gone" | "redraw";

/** What a layer hears of a drag of its own lines, as onMarkDrag and onMarkDragEdge say it. */
export interface MarkHands {
  drag(key: string, price: number): void;
  edge(key: string, edge: "start" | "end" | "cut", why?: DragCut): void;
}

export interface MarkLayer {
  set(marks: PriceMark[]): void;
  stop(): void;
}

export interface PriceMark {
  key: string;
  price: number;
  words: string;
  badge?: string;
  tone?: "blue" | "buy" | "sell" | "dim";
  kind:
    | "order"
    | "position"
    | "working"
    | "working-buy"
    | "working-sell"
    | "filled-pos"
    | "stop-loss"
    | "take-profit"
    | "trail-stop"
    | "sent"
    | "change"
    | "differs"
    | "level"
    | "halt"
    | "exit";
  drag?: boolean;
  cancel?: boolean;
  extra?: { text: string; cls: string };
  src?: string;
  /** What a drag of it does, where it is more than filling a price in. */
  dragSays?: string;
  /** Colours of its own; its line is solid. */
  look?: { line: string; back: string; text: string };
  /** Shows where a drag has got to: dashed, and never under the pointer. */
  ghost?: boolean;
  /** Its words are a sentence: they may take a second line. */
  long?: boolean;
  /** Said at the chart's edge while its price is out of sight: its name with its price, whose it is, and any state that is not calm. */
  edge?: { name: string; tag?: string; state?: string };
}

/** A finger rests on the label of a layer's line this long before it holds it, and moves less than this meanwhile: anything else is a scroll. */
const TOUCH_HOLD_MS = 250;
const TOUCH_SLOP_PX = 8;
/** A layer's line stays at its price until the pointer has gone this far: a click is not a drag. */
const DRAG_FROM_PX = 3;
/** Labels nearer than this cover each other. */
const LABEL_GAP_PX = 23;
/** A name goes no further from its line than this: any more and it reads as another price. */
const LABEL_FAR_PX = 2 * LABEL_GAP_PX;

/** Room for one line said at the chart's edge. */
const EDGE_PX = 26;
/** Kept free at a position's right for its price on the scale. */
const HELD_RIGHT_PX = 90;
/** The prices on the scale beside the lines take this much. */
const TAGS_PX = 52;

/** What a name, a note or a strip covers of the chart. */
export interface Spot {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** The height nearest to `want` at which a name covers none of `taken` and is whole in the chart; null when there is none. */
export function freeTop(want: number, { left, right }: { left: number; right: number }, tall: number, taken: Spot[], height: number): number | null {
  const beside = taken.filter((s) => s.left < right && s.right > left);
  const foot = height > 0 ? height : Infinity;
  const free = (v: number) => v >= 0 && v + tall <= foot && beside.every((s) => v >= s.bottom || v + tall <= s.top);
  const at = [want, 0, height - tall, ...beside.flatMap((s) => [s.bottom, s.top - tall])].filter(free);
  return at.length ? at.reduce((a, b) => (Math.abs(b - want) < Math.abs(a - want) ? b : a)) : null;
}

/**
 * Heights at which these labels (their lines' heights, top to bottom) cover neither each other nor the
 * `fixed` ones, moved as little as can be. They keep their order: a stop is never shown over its target.
 * Nor does one cross a `wall`, a position or the price now: a stop shown over the price reads as another
 * order. With no room for all of it they keep clear of the walls and each other, then of each other only,
 * and failing that stay at their lines. None goes above the `roof`, the foot of a halt's words, or further
 * than `far` from its line.
 */
export function labelSlots(lines: number[], fixed: number[], height: number, walls: number[] = [], roof = 0, gap = LABEL_GAP_PX, far = Math.max(LABEL_FAR_PX, 2 * gap)): number[] {
  const half = gap / 2;
  const clear = gap - 0.01;
  const top = roof + half;
  const steps = lines.flatMap((_, k) => [(k + 1) * gap, -(k + 1) * gap]);
  const may = (y: number, v: number) => Math.abs(v - y) <= far && walls.every((w) => w === y || (w < y ? v > w : v < w));
  type Way = { cost: number; at: number[] };
  for (const keep of [fixed, fixed.filter((f) => walls.includes(f)), []]) {
    const spots = [top, ...(height > 0 ? [height - half] : []), ...lines, ...keep]
      .flatMap((v) => [v, ...steps.map((d) => v + d)])
      .filter((v) => v >= top && (height <= 0 || v <= height - half) && keep.every((f) => Math.abs(f - v) >= clear))
      .sort((a, b) => a - b);
    let ways: (Way | null)[] = [];
    lines.forEach((y, i) => {
      let best: Way | null = i ? null : { cost: 0, at: [] };
      let k = 0;
      ways = spots.map((v) => {
        for (; i && k < spots.length && spots[k] <= v - clear; k++) {
          const w = ways[k];
          if (w && (!best || w.cost < best.cost)) best = w;
        }
        return best && may(y, v) ? { cost: best.cost + Math.abs(v - y), at: [...best.at, v] } : null;
      });
    });
    const least = ways.reduce<Way | null>((a, w) => (w && (!a || w.cost < a.cost) ? w : a), null);
    if (least) return least.at;
  }
  return lines;
}

export interface SchwabStatus {
  signed_in: boolean;
  stream_connected?: boolean;
  words?: string | null;
  offers: Offers;
  ext: boolean;
  offers_src: string;
  safe: boolean;
  phase: string;
  session?: Session;
  unread?: string;
}

export type Source = "ibkr" | "schwab" | "webull" | "moomoo" | "alpaca";

export interface WebullStatus {
  usable: boolean;
  offers: Offers;
  words: string;
  src: string;
}

export interface AlpacaStatus extends WebullStatus {
  configured: boolean;
  feed: string;
  stream_connected: boolean;
}

export async function alpacaStatus(): Promise<AlpacaStatus> {
  const r = await get("/api/alpaca/market/status");
  const err = errorOf(r);
  if (err) {
    return { usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: `Alpaca could not be asked: ${err}`, src: "" };
  }
  const a = r.data ?? {};
  const offers: Offers = ((a.offers ?? []) as { size: string; span: string }[]).map((o) => [o.size, o.span]);
  return {
    usable: a.usable === true,
    configured: a.configured === true,
    feed: String(a.feed ?? "iex"),
    stream_connected: a.stream_connected === true,
    offers,
    words: String(a.words ?? ""),
    src: String(a.src ?? ""),
  };
}

export async function webullStatus(): Promise<WebullStatus> {
  const r = await get("/api/webull/live/access");
  const err = errorOf(r);
  if (err) return { usable: false, offers: [], words: `Webull could not be asked: ${err}`, src: "" };
  const a = r.data?.access ?? {};
  const offers: Offers = ((r.data?.offers ?? []) as { size: string; span: string }[]).map((o) => [o.size, o.span]);
  return { usable: a.usable === true, offers, words: String(a.words ?? ""), src: String(a.src ?? "") };
}

export async function moomooStatus(): Promise<WebullStatus> {
  const r = await get("/api/moomoo/status");
  const err = errorOf(r);
  if (err) return { usable: false, offers: [], words: `Moomoo could not be asked: ${err}`, src: "" };
  const k = r.data?.key ?? {};
  const offers: Offers = ((r.data?.offers ?? []) as { size: string; span: string }[]).map((o) => [o.size, o.span]);
  const words = k.present === true ? "" : `No Moomoo key: ${(k.files ?? []).join(" and ")} go in ${String(k.dir ?? "")}`;
  return { usable: k.present === true, offers, words, src: "Moomoo's history K-line" };
}
const SOURCE_KEY = "chart.source";
const EXT_KEY = "chart.ext";
export const QUOTE_MS = { regular: 1000, around: 1500, closed: 60_000 };
export const WEBULL_QUOTE_MS = { regular: 1500, around: 3000, closed: 30_000 };
export const WEBULL_RATE_BACKOFF_MS = 15_000;
function isRateLimitedText(v: unknown): boolean {
  return typeof v === "string" && /150 market-data|too many requests|try again shortly/i.test(v);
}
const STATUS_MS = 60_000;
const QUOTE_WAIT_MS = 8000;
const REBUILD_MS = 60_000;

export async function schwabStatus(): Promise<SchwabStatus> {
  const r = await get("/api/schwab/chart");
  const err = errorOf(r);
  return err ? { signed_in: false, offers: [], ext: false, offers_src: "", safe: false, phase: "closed", unread: String(err) } : (r.data as SchwabStatus);
}

export const IBKR_LATE_MIN = 15;
export const RETRY_MS = 60_000;
export const BACK_AFTER = 2;
export const FLIP_MS = 60_000;
const defaultChartNow = () => Date.now();
const defaultChartMono = () => performance.now();
export const chartClock = { now: defaultChartNow, mono: defaultChartMono };
export const CLOCK_KEEP_MS = 5 * 60_000;
export const CLOCK_JUMP_MS = 5_000;

// Browser monotonic clocks may pause during sleep; keep pre-jump offset as fallback until next server answer.
export function serverClock(device: () => number = () => chartClock.now(), mono: () => number = () => chartClock.mono()) {
  let heard: { off: number; at: number }[] = [];
  let older: number | null = null;
  let base: number | null = null;
  let guesses: number[] = [];
  let epoch = 0;
  const recent = (at: number) => heard.filter((x) => x.at <= at && at - x.at < CLOCK_KEEP_MS);
  const offset = (at: number) => {
    const r = recent(at);
    const past = heard.filter((x) => x.at <= at).map((x) => x.off);
    if (older !== null) past.push(older);
    return r.length ? Math.max(...r.map((x) => x.off)) : past.length ? Math.max(...past) : 0;
  };
  const settle = (at: number) => {
    const b = at - mono();
    if (base !== null && Math.abs(b - base) > CLOCK_JUMP_MS) {
      guesses = [...new Set([...guesses, offset(at)])].filter((o) => o !== 0);
      heard = [];
      older = null;
      epoch++;
    }
    base = b;
  };
  return {
    hear(serverMs: number) {
      if (!Number.isFinite(serverMs)) return;
      const at = device();
      settle(at);
      guesses = [];
      const keep = recent(at);
      for (const x of heard) if (!keep.includes(x)) older = Math.max(older ?? x.off, x.off);
      heard = [...keep, { off: serverMs - at, at }];
    },
    now(): number {
      const at = device();
      settle(at);
      return at + offset(at);
    },
    all(): number[] {
      const at = device();
      settle(at);
      return [at + offset(at), ...guesses.map((o) => at + o)];
    },
    epoch(): number {
      settle(device());
      return epoch;
    },
  };
}
export const HOLD_MS = 10_000;
const TAP_PX = 6;
export const HELD_WORDS = "The chart was redrawn after 10 seconds held: what was being dragged was let go.";
export const FIRST_POINT_WORDS = "The chart was redrawn after 10 seconds waiting for the second tap: tap the first point again.";
export const QUIET_WORDS = "Schwab could not be read, and IBKR's bars are not asked for between 8:20 and 9:35 am.";

export function sourceOf(
  s: SchwabStatus | undefined,
  avail?: { webull?: WebullStatus | null; moomoo?: WebullStatus | null; alpaca?: AlpacaStatus | null },
  opts?: { avoidIbkr?: boolean; preferred?: Source | null; phase?: string | null },
): Source {
  const usable = (src: Source): boolean =>
    src === "schwab"
      ? Boolean(s?.signed_in)
      : src === "webull"
        ? Boolean(avail?.webull?.usable)
        : src === "alpaca"
          ? Boolean(avail?.alpaca?.usable)
          : src === "moomoo"
            ? Boolean(avail?.moomoo?.usable)
            : !opts?.avoidIbkr;
  if (opts?.preferred && usable(opts.preferred)) return opts.preferred;
  const saved = load<Source | null>(SOURCE_KEY, (v): v is Source | null => v === null || isSource(v), null);
  if (saved) {
    if (saved === "webull" && avail?.webull && !avail.webull.usable) {
      // Fall through if Webull was explicitly checked and is unavailable.
    } else if (saved === "moomoo" && avail?.moomoo && !avail.moomoo.usable) {
      // Fall through if Moomoo was explicitly checked and is unavailable.
    } else if (saved === "alpaca" && avail?.alpaca && !avail.alpaca.usable) {
      // Fall through if Alpaca was explicitly checked and is unavailable.
    } else if (saved === "ibkr" && opts?.avoidIbkr) {
      // Caller prefers non-IBKR feeds when available.
    } else if (saved === "schwab" && s && !s.signed_in && (avail?.webull?.usable || avail?.alpaca?.usable || avail?.moomoo?.usable)) {
      // Schwab is signed out; use another usable live/data feed before falling back.
    } else {
      return saved;
    }
  }
  if (opts?.phase === "night") {
    if (avail?.webull?.usable) return "webull";
    if (s?.signed_in) return "schwab";
  }
  if (opts?.phase === "pre" && (!avail?.alpaca?.feed || avail.alpaca.feed.toLowerCase() === "iex")) {
    if (avail?.webull?.usable) return "webull";
    if (s?.signed_in) return "schwab";
    if (avail?.moomoo?.usable) return "moomoo";
  }
  const active = getActiveBroker();
  if (active === "alpaca") {
    if (avail?.alpaca?.usable) return "alpaca";
    if (avail?.webull?.usable) return "webull";
    if (avail?.moomoo?.usable) return "moomoo";
  }
  if (active === "webull") {
    if (avail?.webull?.usable) return "webull";
    if (avail?.moomoo?.usable) return "moomoo";
    if (avail?.alpaca?.usable) return "alpaca";
  }
  if (active === "moomoo") {
    if (avail?.moomoo?.usable) return "moomoo";
    if (avail?.webull?.usable) return "webull";
    if (avail?.alpaca?.usable) return "alpaca";
  }
  if (active === "ibkr" && !opts?.avoidIbkr) return "ibkr";
  if (active === "schwab" && s?.signed_in) return "schwab";
  if (saved === "webull" && avail?.moomoo?.usable) return "moomoo";
  if (saved === "moomoo" && avail?.webull?.usable) return "webull";
  if (saved === "alpaca") {
    if (avail?.webull?.usable) return "webull";
    if (avail?.moomoo?.usable) return "moomoo";
  }
  if (s?.signed_in) return "schwab";
  if (avail?.webull?.usable) return "webull";
  if (avail?.alpaca?.usable) return "alpaca";
  if (avail?.moomoo?.usable) return "moomoo";
  return "ibkr";
}

/** Over or under its button, and inside the chart as far as it fits there. */
function placeList(list: HTMLElement, btn: HTMLElement) {
  const room = { left: 0, top: 0, right: innerWidth, bottom: innerHeight };
  list.style.maxHeight = "";
  const [at, size] = [btn.getBoundingClientRect(), list.getBoundingClientRect()];
  const p = placeTip(at, size, room);
  const cv = btn.closest(".cv")?.getBoundingClientRect() ?? room;
  const left = Math.max(cv.left + 4, Math.min(at.left + (at.width - size.width) / 2, cv.right - 4 - size.width));
  Object.assign(list.style, { left: `${Math.max(4, Math.min(left, room.right - 4 - size.width))}px`, top: `${p.top}px`, maxHeight: p.maxHeight === null ? "" : `${p.maxHeight}px` });
}

/** A button and the list it opens: `head` is always the same, the items under it are asked for on opening. */
function menu(label: string, head: Node[] = [], items: () => [string, string][] = () => [], pressed: (k: string) => boolean = () => false, onPick: (k: string) => void = () => {}) {
  const btn = h("button", { type: "button", class: "mini cmenu-btn", "aria-haspopup": "true", "aria-expanded": "false" }, label) as HTMLButtonElement;
  const own = h("div", { class: "cv-menu-items", role: "menu" });
  const list = h("div", { class: "cmenu-list cv-menu", hidden: true }, ...head, own);
  const place = () => placeList(list, api.at);
  const set = (on: boolean) => {
    if (on) {
      // One open at a time, but for the one this button is in.
      for (const l of document.querySelectorAll<HTMLElement>(".cmenu-list")) if (!l.contains(btn)) l.hidden = true;
      clear(own, ...items().map(([k, name]) => h("button", { type: "button", role: "menuitemradio", "aria-checked": String(pressed(k)), "data-k": k, onclick: () => (onPick(k), set(false)) }, name)));
    }
    list.hidden = !on;
    btn.setAttribute("aria-expanded", String(on));
    (on ? window.addEventListener : window.removeEventListener).call(window, "scroll", place, true);
    if (on) place();
  };
  btn.addEventListener("click", () => set(list.hidden));
  /** `at` is where the list opens: another button can stand in for this one. */
  const api = { el: h("div", { class: "cmenu" }, btn, list), btn, at: btn as HTMLElement, list, set, close: () => set(false), setLabel: (t: string) => (btn.textContent = t) };
  return api;
}

/** Like `clear`, but `kept` never leaves the page: a press on it is not lost, and what it opened stays open. */
const SPANS_FOR: Record<string, Range[]> = {
  "1m": ["1D", "5D", "1M"],
  "5m": ["5D", "1D", "1M"],
  "15m": ["5D", "1M", "1D"],
  "1h": ["1M", "3M", "6M", "5D"],
  "4h": ["3M", "1M", "6M", "1Y"],
  "1D": ["1Y", "6M", "3M", "5Y"],
  "1W": ["5Y", "1Y", "10Y"],
};
/** The spans to look for a candle size in, the usual first. */
const rangesFor = (tf: string): Range[] => [...(SPANS_FOR[tf] ?? []), ...RANGES];

function clearAround(box: HTMLElement, kept: HTMLElement, ...all: (Node | null)[]) {
  const kids = all.filter((k): k is Node => k !== null);
  const at = kids.indexOf(kept);
  if (at < 0 || kept.parentNode !== box) return clear(box, ...kids);
  for (const n of [...box.childNodes]) if (n !== kept) n.remove();
  kept.before(...kids.slice(0, at));
  kept.after(...kids.slice(at + 1));
}

const RANGE_WORDS: Record<Range, string> = { "1D": "1 day", "5D": "5 days", "1M": "1 month", "3M": "3 months", "6M": "6 months", YTD: "this year", "1Y": "1 year", "5Y": "5 years", "10Y": "10 years" };
const spanWords = (k: string) => (k === "ALL" ? "all" : k.startsWith("C:") ? k.slice(2) : k === "1H" ? "1 hour" : `${parseInt(k, 10)} hours`);
const SOURCE_NAME: Record<Source, string> = { schwab: "Schwab", alpaca: "Alpaca", webull: "Webull", moomoo: "Moomoo", ibkr: "IBKR" };

export interface PmLevels {
  day?: string;
  pm_volume?: number | null;
  avg_vol_20d?: number | null;
  pm_vol_pct?: number | null;
  min_pct?: number;
  valid: boolean;
  high: number | null;
  low: number | null;
}

type CBar = PBar | IBar;
interface ServerInds {
  ema9?: (number | null)[];
  ema20?: (number | null)[];
  ema200?: (number | null)[];
  macd?: (number | null)[];
  macd_signal?: (number | null)[];
  macd_hist?: (number | null)[];
}
interface VolumeStats {
  current_vol?: number | null;
  avg_vol_20d?: number | null;
  rel_vol?: number | null;
  basis?: string | null;
}
interface Held {
  span: string;
  src: string;
  adjusted: boolean;
  readAt: string;
  session?: Session;
  pmLevels?: PmLevels | null;
  volumeStats?: VolumeStats | null;
  indicators?: ServerInds;
  /** Read over more days than the view shows. */
  dayOnly?: boolean;
  /** Pre-market and after hours were asked for. */
  allHours?: boolean;
  /** Between the candles before this time and those after it, some may be missing. */
  wholeFrom?: number;
}

const SHARE_MS = { quote: 900, bars: 60_000 };
const CAPTURE_JUMP_MS = 250;
const SERVER_DATE_ROUND_MS = 1_000;
const SHARED_MAX_ENTRIES = 32;
const shared = new Map<string, { by: number; at: number; mono: number; epoch: number; seq: number; posDrift: number; p: Promise<Reply> }>();
const sharers = new Map<number, HTMLElement>();
let sharerIds = 0;
let globalDiscontinuitySeq = 0;
let globalDiscontinuityEpoch = 0;
let globalSleepEpoch = 0;
let globalLastMono = -Infinity;
let globalLastDev = NaN;
let globalMinDiff = Infinity;
let globalMaxDiff = -Infinity;
let globalPosJumpAt = -Infinity;
let globalMinDiffAt = -Infinity;
let globalPosDriftBank = 0;
let globalLegBase = 0;
let globalLegPeak = 0;
const globalPosDrift = (): number => globalPosDriftBank + (globalLegPeak - globalLegBase);
type WireClockSnap = {
  sentDrift: number;
  sentTotalDrift: number;
  recvDrift?: number;
  recvTotalDrift?: number;
  recvOrder?: number;
  recvHandled?: true;
  epoch: number;
  sleepEpoch: number;
  serverJumpEpoch: number;
  selfServerJump?: true;
};
let globalClockOrder = 0;
const nextClockOrder = (): number => ++globalClockOrder;
let globalServerJumpEpoch = 0;
let globalServerBaseMin = -Infinity;
let globalServerBaseMax = Infinity;
let globalServerRangeMax = -Infinity;
let globalServerMono = -Infinity;
let globalServerDrift = 0;
let globalServerShiftSeq = 0;
const globalTotalPosDrift = (): number => globalPosDrift() + globalServerDrift;
const globalServerExtraUpper = (): number =>
  globalServerBaseMax !== Infinity && globalServerRangeMax > globalServerBaseMax
    ? Math.max(0, globalServerRangeMax - globalServerBaseMax)
    : 0;
const snapOf = (bag: Record<string, unknown> | undefined): WireClockSnap | undefined =>
  bag && typeof bag.sentDrift === "number" ? (bag as unknown as WireClockSnap) : undefined;

function observeGlobalServerOffset(
  sentMono: number,
  receivedMono: number,
  serverNow: number,
  serverNowExact: boolean,
  realRtt: number,
  sentSeq?: number,
  canSeed = true,
  nowMono = receivedMono,
  monoRtt = receivedMono - sentMono,
  canTighten = canSeed,
): "none" | "soft" | "soft-self" | "jump-reject" | "jump-self" {
  const driftNow = globalTotalPosDrift();
  const sampleMinAdj = serverNow - receivedMono - driftNow;
  const sampleMaxAdj =
    serverNow + Math.max(0, realRtt) + (serverNowExact ? 0 : SERVER_DATE_ROUND_MS) - receivedMono - driftNow;
  if (globalServerBaseMax === Infinity || nowMono < globalServerMono) {
    if (!canSeed) return "none";
    globalServerBaseMin = sampleMinAdj;
    globalServerBaseMax = sampleMaxAdj;
    globalServerRangeMax = sampleMaxAdj;
    globalServerMono = receivedMono;
    return "none";
  }
  if (receivedMono < globalServerMono) return "none";
  if (monoRtt >= 0 && sampleMinAdj > globalServerBaseMax) {
    const excessMin = sampleMinAdj - globalServerBaseMax;
    if (excessMin > CAPTURE_JUMP_MS) {
      globalSleepEpoch++;
      globalServerJumpEpoch++;
      globalPosJumpAt = Math.max(globalPosJumpAt, receivedMono);
      globalPosDriftBank += CAPTURE_JUMP_MS + 1;
      globalServerDrift += excessMin;
      globalServerShiftSeq++;
      const selfAccept = canSeed && sentMono >= globalServerMono;
      const cutoff = selfAccept && sentSeq !== undefined ? sentSeq - 1 : currentRequestSeq();
      noteGlobalDiscontinuity(cutoff, true);
      if (selfAccept) {
        const nextMin = serverNow - receivedMono - globalTotalPosDrift();
        const nextMax =
          serverNow + Math.max(0, realRtt) + (serverNowExact ? 0 : SERVER_DATE_ROUND_MS) - receivedMono - globalTotalPosDrift();
        globalServerBaseMin = nextMin;
        globalServerBaseMax = nextMax;
        globalServerRangeMax = nextMax;
        globalServerMono = receivedMono;
        return "jump-self";
      }
      globalServerBaseMin = -Infinity;
      globalServerBaseMax = Infinity;
      globalServerRangeMax = -Infinity;
      globalServerMono = receivedMono;
      return "jump-reject";
    }
    const prevMono = globalServerMono;
    globalServerDrift += excessMin;
    globalServerShiftSeq++;
    if (canSeed) {
      const nextMax =
        serverNow + Math.max(0, realRtt) + (serverNowExact ? 0 : SERVER_DATE_ROUND_MS) - receivedMono - globalTotalPosDrift();
      globalServerBaseMin = globalServerBaseMax;
      globalServerRangeMax = Math.max(globalServerBaseMax, nextMax);
      if (receivedMono > globalServerMono) globalServerMono = receivedMono;
      return sentMono >= prevMono ? "soft-self" : "soft";
    }
    return "soft";
  }
  if (
    monoRtt >= 0 &&
    sampleMinAdj === globalServerBaseMax &&
    sampleMinAdj > globalServerBaseMin &&
    sampleMaxAdj > globalServerBaseMax &&
    canSeed &&
    canTighten &&
    serverNowExact &&
    receivedMono > globalServerMono
  ) {
    const prevMono = globalServerMono;
    const prevBaseWidth = Math.max(0, globalServerBaseMax - globalServerBaseMin);
    const boundedRangeMax = Math.min(sampleMaxAdj, globalServerBaseMax + Math.min(CAPTURE_JUMP_MS, prevBaseWidth));
    globalServerShiftSeq++;
    globalServerBaseMin = sampleMinAdj;
    globalServerRangeMax = Math.max(globalServerRangeMax, boundedRangeMax);
    globalServerMono = receivedMono;
    return sentMono >= prevMono ? "soft-self" : "soft";
  }
  if (!canSeed) return "none";
  if (canTighten) {
    if (sampleMaxAdj < globalServerBaseMax) globalServerBaseMax = sampleMaxAdj;
    if (sampleMinAdj > globalServerBaseMin) globalServerBaseMin = Math.min(sampleMinAdj, globalServerBaseMax);
    if (globalServerBaseMin > globalServerBaseMax) globalServerBaseMin = globalServerBaseMax;
    if (globalServerRangeMax === -Infinity || sampleMaxAdj < globalServerRangeMax) {
      globalServerRangeMax = Math.max(globalServerBaseMax, sampleMaxAdj);
    }
  }
  if (receivedMono > globalServerMono) globalServerMono = receivedMono;
  return "none";
}

function posDriftBetween(
  m1: number,
  d1: number,
  drift1: number | undefined,
  m2: number,
  d2: number,
  drift2: number | undefined,
): number {
  const netGap = (d2 - d1) - (m2 - m1);
  const trackedGap = drift1 !== undefined && drift2 !== undefined ? drift2 - drift1 : 0;
  return Math.min(CAPTURE_JUMP_MS, Math.max(0, netGap, trackedGap));
}

const withinPosDrift = (d1: number | undefined, d2: number | undefined): boolean =>
  d1 === undefined || d2 === undefined || Math.abs(d2 - d1) <= CAPTURE_JUMP_MS;

function noteGlobalDiscontinuity(seq = currentRequestSeq(), clearAll = true): void {
  globalDiscontinuitySeq = Math.max(globalDiscontinuitySeq, seq);
  if (clearAll) {
    globalDiscontinuityEpoch++;
    shared.clear();
  } else {
    for (const [k, v] of shared) {
      if (v.seq <= globalDiscontinuitySeq) shared.delete(k);
    }
  }
}

function observeGlobalClock(monoAt = chartClock.mono(), devAt = chartClock.now(), seqCutoff?: number): void {
  const diff = devAt - monoAt;
  if (globalLastMono === -Infinity) {
    globalLastMono = monoAt;
    globalLastDev = devAt;
    globalMinDiff = diff;
    globalMaxDiff = diff;
    globalMinDiffAt = monoAt;
    globalLegBase = diff;
    globalLegPeak = diff;
    return;
  }
  const stepMono = monoAt - globalLastMono;
  const stepGap = (devAt - globalLastDev) - stepMono;
  let jumped = false;
  let positive = false;
  if (stepMono < 0) {
    jumped = true;
    positive = true;
    globalServerBaseMin = -Infinity;
    globalServerBaseMax = Infinity;
    globalServerRangeMax = -Infinity;
    globalServerMono = -Infinity;
  } else if (
    Math.abs(stepGap) > CAPTURE_JUMP_MS ||
    diff - globalMinDiff > CAPTURE_JUMP_MS ||
    globalMaxDiff - diff > CAPTURE_JUMP_MS
  ) {
    jumped = true;
    positive = stepGap > CAPTURE_JUMP_MS || diff - globalMinDiff > CAPTURE_JUMP_MS;
  }
  globalLastMono = monoAt;
  globalLastDev = devAt;
  if (jumped) {
    const climb =
      stepMono < 0
        ? Math.max(0, globalLegPeak - globalLegBase)
        : Math.max(0, Math.max(globalLegPeak, diff) - globalLegBase);
    globalPosDriftBank += climb;
    if (positive) {
      globalSleepEpoch++;
      globalPosJumpAt = monoAt;
    }
    noteGlobalDiscontinuity(seqCutoff ?? currentRequestSeq(), true);
    globalMinDiff = diff;
    globalMaxDiff = diff;
    globalMinDiffAt = monoAt;
    globalLegBase = diff;
    globalLegPeak = diff;
  } else {
    if (diff > globalLegPeak) {
      globalLegPeak = diff;
    } else if (diff < globalLegPeak - 2) {
      globalPosDriftBank += globalLegPeak - globalLegBase;
      globalLegBase = diff;
      globalLegPeak = diff;
    }
    if (diff < globalMinDiff) {
      globalMinDiff = diff;
      globalMinDiffAt = monoAt;
    }
    if (diff > globalMaxDiff) globalMaxDiff = diff;
  }
}

onWireClock((e) => {
  const usesNativeClock = chartClock.now === defaultChartNow && chartClock.mono === defaultChartMono;
  if (e.kind === "send") {
    if (usesNativeClock && e.sentMono !== undefined && Number.isFinite(e.sentMono) && Number.isFinite(e.sentDevice)) {
      observeGlobalClock(e.sentMono, e.sentDevice, e.sentSeq - 1);
    }
    Object.assign(e.wireClock, {
      sentDrift: globalPosDrift(),
      sentTotalDrift: globalTotalPosDrift(),
      epoch: globalDiscontinuityEpoch,
      sleepEpoch: globalSleepEpoch,
      serverJumpEpoch: globalServerJumpEpoch,
    } satisfies WireClockSnap);
    return;
  }
  if (
    e.receivedMono === undefined ||
    e.receivedDevice === undefined ||
    !Number.isFinite(e.receivedMono) ||
    !Number.isFinite(e.receivedDevice)
  ) {
    return;
  }
  if (!usesNativeClock) return;
  const sentInfo = snapOf(e.wireClock);
  const hasSentMono = e.sentMono !== undefined && Number.isFinite(e.sentMono);
  const monoRtt = hasSentMono ? e.receivedMono - e.sentMono! : 0;
  const devRtt = e.receivedDevice - e.sentDevice;
  const rttBad = hasSentMono && (monoRtt < 0 || devRtt < 0 || Math.abs(devRtt - monoRtt) > CAPTURE_JUMP_MS);
  const epochBefore = globalDiscontinuityEpoch;
  const sleepBefore = globalSleepEpoch;
  observeGlobalClock(e.receivedMono, e.receivedDevice, currentRequestSeq());
  const recvOrder = nextClockOrder();
  if (rttBad) {
    if (monoRtt < 0) {
      globalServerBaseMin = -Infinity;
      globalServerBaseMax = Infinity;
      globalServerRangeMax = -Infinity;
      globalServerMono = -Infinity;
    }
    const posRtt = monoRtt < 0 || devRtt - monoRtt > CAPTURE_JUMP_MS;
    const sleepAlreadyRecorded = sentInfo !== undefined && sentInfo.sleepEpoch !== globalSleepEpoch;
    const discAlreadyRecorded = sentInfo !== undefined && sentInfo.epoch !== globalDiscontinuityEpoch;
    if (posRtt && globalSleepEpoch === sleepBefore && !sleepAlreadyRecorded) {
      globalSleepEpoch++;
      globalPosJumpAt = Math.max(globalPosJumpAt, e.receivedMono);
      globalPosDriftBank += Math.max(CAPTURE_JUMP_MS + 1, monoRtt >= 0 ? devRtt - monoRtt : 0);
      noteGlobalDiscontinuity(currentRequestSeq(), true);
    } else if (globalDiscontinuityEpoch === epochBefore && !discAlreadyRecorded) {
      noteGlobalDiscontinuity(currentRequestSeq(), true);
    }
    if (e.serverNow !== undefined && Number.isFinite(e.serverNow) && hasSentMono) {
      observeGlobalServerOffset(
        e.sentMono!,
        e.receivedMono,
        e.serverNow,
        e.serverNowExact !== false,
        Math.max(0, monoRtt, devRtt),
        e.sentSeq,
        false,
        e.receivedMono,
        monoRtt,
      );
    }
    if (sentInfo) {
      sentInfo.recvHandled = true;
      sentInfo.recvOrder = recvOrder;
    }
    return;
  }
  const inFlightPhys =
    sentInfo &&
    sentInfo.epoch === globalDiscontinuityEpoch &&
    sentInfo.sleepEpoch === globalSleepEpoch
      ? Math.max(0, globalPosDrift() - sentInfo.sentDrift)
      : Infinity;
  const inFlightBefore =
    sentInfo &&
    sentInfo.epoch === globalDiscontinuityEpoch &&
    sentInfo.sleepEpoch === globalSleepEpoch
      ? Math.max(0, globalTotalPosDrift() - sentInfo.sentTotalDrift)
      : Infinity;
  const realRtt = Math.max(
    0,
    monoRtt,
    devRtt,
    Number.isFinite(inFlightBefore) ? monoRtt + inFlightBefore : monoRtt,
  );
  if (e.serverNow !== undefined && Number.isFinite(e.serverNow) && hasSentMono) {
    const canSelfAccept = Boolean(
      sentInfo &&
        sentInfo.epoch === epochBefore &&
        sentInfo.sleepEpoch === sleepBefore &&
        sentInfo.epoch === globalDiscontinuityEpoch &&
        sentInfo.sleepEpoch === globalSleepEpoch &&
        inFlightBefore <= CAPTURE_JUMP_MS,
    );
    const canTighten = canSelfAccept && !(devRtt - monoRtt > 1 || inFlightBefore > 1);
    const srvJump = observeGlobalServerOffset(
      e.sentMono!,
      e.receivedMono,
      e.serverNow,
      e.serverNowExact !== false,
      realRtt,
      e.sentSeq,
      canSelfAccept,
      e.receivedMono,
      monoRtt,
      canTighten,
    );
    if (srvJump === "jump-self" && sentInfo) {
      sentInfo.epoch = globalDiscontinuityEpoch;
      sentInfo.sleepEpoch = globalSleepEpoch;
      sentInfo.serverJumpEpoch = globalServerJumpEpoch;
      sentInfo.sentDrift = globalPosDrift() - inFlightPhys;
      sentInfo.recvDrift = globalPosDrift();
      sentInfo.sentTotalDrift = globalTotalPosDrift() - inFlightBefore;
      sentInfo.recvTotalDrift = globalTotalPosDrift();
      sentInfo.selfServerJump = true;
    } else if (srvJump === "soft-self" && sentInfo) {
      sentInfo.sentTotalDrift = globalTotalPosDrift() - inFlightBefore;
      sentInfo.recvTotalDrift = globalTotalPosDrift();
      sentInfo.recvDrift = globalPosDrift();
    }
  }
  if (sentInfo) {
    sentInfo.recvHandled = true;
    sentInfo.recvOrder = recvOrder;
    if (sentInfo.epoch === globalDiscontinuityEpoch && sentInfo.sleepEpoch === globalSleepEpoch) {
      sentInfo.recvDrift ??= globalPosDrift();
      sentInfo.recvTotalDrift ??= globalTotalPosDrift();
    }
  }
});
const cloned = (r: Reply): Reply => ({
  status: r.status,
  data: r.data && typeof r.data === "object" ? JSON.parse(JSON.stringify(r.data)) : r.data,
  ...(r.unreadable ? { unreadable: true as const } : {}),
  ...(r.serverNow !== undefined
    ? {
        serverNow: r.serverNow,
        ...(r.serverNowExact !== undefined ? { serverNowExact: r.serverNowExact } : {}),
        receivedMono: r.receivedMono,
        receivedDevice: r.receivedDevice,
        ...(r.sentMono !== undefined ? { sentMono: r.sentMono } : {}),
        ...(r.sentDevice !== undefined ? { sentDevice: r.sentDevice } : {}),
        ...(r.sentSeq !== undefined ? { sentSeq: r.sentSeq } : {}),
        ...(r.wireClock ? { wireClock: { ...r.wireClock } } : {}),
      }
    : {}),
});

function pruneShared(nowDev: number, nowMono: number): void {
  const curDrift = globalTotalPosDrift();
  for (const [k, v] of shared) {
    const maxAge = k.startsWith("/api/schwab/quote") ? SHARE_MS.quote : SHARE_MS.bars;
    if (
      v.epoch !== globalDiscontinuityEpoch ||
      v.seq <= globalDiscontinuitySeq ||
      !sharers.get(v.by)?.isConnected ||
      nowDev - v.at < 0 ||
      nowDev - v.at >= maxAge ||
      nowMono < v.mono ||
      Math.abs((nowDev - v.at) - (nowMono - v.mono)) > CAPTURE_JUMP_MS ||
      curDrift - v.posDrift > CAPTURE_JUMP_MS
    ) {
      shared.delete(k);
    }
  }
  for (const k of shared.keys()) {
    if (shared.size <= SHARED_MAX_ENTRIES) break;
    shared.delete(k);
  }
}

export function sharedRead(url: string, by: number, within?: number): Promise<Reply> {
  const kind = url.startsWith("/api/schwab/quote") ? "quote" : url.startsWith("/api/market/bars") ? "bars" : null;
  const ask = () => (within === undefined ? get(url) : getWithin(url, within));
  if (!kind) {
    observeGlobalClock();
    return ask();
  }
  const nowDev = Date.now();
  const nowMono = chartClock.mono();
  observeGlobalClock(nowMono, nowDev);
  pruneShared(nowDev, nowMono);
  const had = shared.get(url);
  if (
    had &&
    had.epoch === globalDiscontinuityEpoch &&
    had.seq > globalDiscontinuitySeq &&
    had.by !== by &&
    sharers.get(had.by)?.isConnected &&
    nowDev - had.at >= 0 &&
    nowDev - had.at < SHARE_MS[kind] &&
    nowMono >= had.mono &&
    Math.abs((nowDev - had.at) - (nowMono - had.mono)) <= CAPTURE_JUMP_MS &&
    globalTotalPosDrift() - had.posDrift <= CAPTURE_JUMP_MS
  ) {
    return had.p.then(cloned);
  }
  const preDrift = globalTotalPosDrift();
  const p = ask();
  const reqSeq = currentRequestSeq();
  const entry = { by, at: nowDev, mono: nowMono, epoch: globalDiscontinuityEpoch, seq: reqSeq, posDrift: preDrift, p };
  shared.set(url, entry);
  pruneShared(nowDev, nowMono);
  void entry.p.then((r) => {
    const rttGap =
      r.sentMono !== undefined &&
      r.receivedMono !== undefined &&
      r.sentDevice !== undefined &&
      r.receivedDevice !== undefined &&
      (r.receivedMono - r.sentMono < 0 ||
        r.receivedDevice - r.sentDevice < 0 ||
        Math.abs((r.receivedDevice - r.sentDevice) - (r.receivedMono - r.sentMono)) > CAPTURE_JUMP_MS);
    if (errorOf(r) || r.data?.problem || rttGap || globalTotalPosDrift() - preDrift > CAPTURE_JUMP_MS) {
      if (shared.get(url) === entry) shared.delete(url);
    } else if (shared.get(url) === entry) {
      entry.at = Date.now();
      entry.mono = chartClock.mono();
    }
  });
  return entry.p.then(cloned);
}

function classifyBarSess(b: IBar): "pre" | "regular" | "post" | "night" {
  if (b.sess === "pre" || b.sess === "regular" || b.sess === "post" || b.sess === "night") return b.sess;
  const m = Math.floor(((b.time % 86400) + 86400) % 86400 / 60);
  if (m >= 4 * 60 && m < 9 * 60 + 30) return "pre";
  if (m >= 9 * 60 + 30 && m < 16 * 60) return "regular";
  if (m >= 16 * 60 && m < 20 * 60) return "post";
  return "night";
}

const SERVER_INDS = ["ema9", "ema20", "ema200", "macd"];
const askedInds = (on: Iterable<string>) => SERVER_INDS.filter((k) => new Set(on).has(k));
const barsUrl = (sym: string, r: { size: string; span: string }, on: Iterable<string> = []) => {
  const ind = askedInds(on);
  return `/api/market/bars?symbol=${encodeURIComponent(sym)}&size=${r.size}&span=${encodeURIComponent(r.span)}${ind.length ? `&ind=${ind.join(",")}` : ""}`;
};

export function chartView(
  opts: {
    schwab?: SchwabStatus;
    webull?: WebullStatus;
    moomoo?: WebullStatus;
    alpaca?: AlpacaStatus;
    avoidIbkr?: boolean;
    defaultSource?: Source | null;
    onSource?: (s: Source) => void;
    state?: Partial<ChartState>;
    onState?: (s: ChartState) => void;
    /** Inside a tile that has its own sizes, source and orders: the plain foot, without the chart's menus. */
    tile?: boolean;
    /** Nobody sees it (record.ts): it is never the chart in use, and reads its prices also while the window is covered. */
    unseen?: boolean;
    /** Where the day's figures stand open, in place of the menu behind the close. */
    dayLine?: HTMLElement;
  } = {},
): ChartView {
  let viewHandle!: ChartView;
  let status = opts.schwab;
  const clock = serverClock();
  type ClockSample = {
    seq: number;
    epoch: number;
    sleepEpoch: number;
    serverJumpEpoch: number;
    recvOrder?: number;
    posDrift: number;
    hadPosGap: boolean;
    serverExact: boolean;
    serverDrift: number;
    serverShiftSeq: number;
    serverMinMs: number;
    serverMaxMs: number;
    monoMs: number;
    deviceMs: number;
    sentMono: number;
    sentDevice: number;
  };
  let freshAnchor: ClockSample | null = null;
  let anchorSeq = 0;
  let clockRefresh: { run: Promise<boolean>; sentMono: number; sentDevice: number; clockEpoch: number; sleepEpoch: number; posDrift: number; forSave: boolean } | null = null;
  let lastClockRefreshAttempt = -Infinity;

  function setAnchor(sample: ClockSample): void {
    freshAnchor = sample;
  }

  function observeClock(monoAt = chartClock.mono(), devAt = chartClock.now()): void {
    observeGlobalClock(monoAt, devAt);
  }

  function positiveJumpSinceAnchor(monoAt = chartClock.mono(), devAt = chartClock.now()): boolean {
    observeGlobalClock(monoAt, devAt);
    if (!freshAnchor) return false;
    return (
      freshAnchor.sleepEpoch !== globalSleepEpoch ||
      freshAnchor.serverJumpEpoch !== globalServerJumpEpoch ||
      globalTotalPosDrift() - (freshAnchor.posDrift + freshAnchor.serverDrift) > CAPTURE_JUMP_MS ||
      (devAt - freshAnchor.deviceMs) - (monoAt - freshAnchor.monoMs) > CAPTURE_JUMP_MS
    );
  }
  function sameAwake(m1: number, d1: number, m2: number, d2: number, tol = CAPTURE_JUMP_MS): boolean {
    return Math.abs((d2 - d1) - (m2 - m1)) <= tol;
  }
  function revalidateProvisionalQuotes() {
    if (!freshAnchor) return;
    const buffered = provisionalCaptureQuotes.splice(0);
    for (const item of buffered) {
      if (
        item.recvEpoch !== freshAnchor.epoch ||
        item.recvSleepEpoch !== freshAnchor.sleepEpoch ||
        !withinPosDrift(item.recvPosDrift, freshAnchor.posDrift) ||
        item.recvMono > freshAnchor.monoMs ||
        (item.recvMono === freshAnchor.monoMs &&
          item.recvOrder !== undefined &&
          freshAnchor.recvOrder !== undefined &&
          item.recvOrder > freshAnchor.recvOrder) ||
        !sameAwake(item.recvMono, item.recvDevice, freshAnchor.monoMs, freshAnchor.deviceMs, CAPTURE_JUMP_MS)
      ) {
        continue;
      }
      const gap = posDriftBetween(
        item.recvMono,
        item.recvDevice,
        item.recvPosDrift,
        freshAnchor.monoMs,
        freshAnchor.deviceMs,
        freshAnchor.posDrift,
      );
      const arrMin = Math.trunc(freshAnchor.serverMinMs + (item.recvMono - freshAnchor.monoMs) - gap);
      if (
        symbol &&
        item.sym === symbol &&
        item.size === size &&
        item.feed === source &&
        item.ext === ext &&
        item.sessionHours === effectiveSessionHours()
      ) {
        if (item.applyBars) applyCaptureQuote(item.q, arrMin, arrMin);
        noteQuoteAt(item.feed, item.q, arrMin, arrMin);
      }
    }
    const now = freshNowMs();
    for (const [k, entry] of lastQuoteByFeed) {
      if (!entry.provisional) continue;
      if (entry.at > now) {
        lastQuoteByFeed.delete(k);
        if (k === `${source}:${symbol}`) {
          lastQuoteAt = undefined;
          replayView.lastQuoteAt = undefined;
        }
      } else {
        entry.provisional = false;
      }
    }
  }
  function noteFreshClock(r: Reply): boolean {
    if (
      r.serverNow === undefined ||
      r.receivedMono === undefined ||
      r.receivedDevice === undefined ||
      r.sentMono === undefined ||
      r.sentDevice === undefined
    ) {
      return false;
    }
    if (
      !Number.isFinite(r.serverNow) ||
      !Number.isFinite(r.receivedMono) ||
      !Number.isFinite(r.receivedDevice) ||
      !Number.isFinite(r.sentMono) ||
      !Number.isFinite(r.sentDevice)
    ) {
      return false;
    }
    const sentInfo = snapOf(r.wireClock);
    const alreadyHandledRecv = Boolean(sentInfo?.recvHandled);
    const nowMono = chartClock.mono();
    const nowDev = chartClock.now();
    if (r.sentSeq !== undefined && !sentInfo) {
      observeGlobalClock(nowMono, nowDev);
      return false;
    }
    const monoRtt = r.receivedMono - r.sentMono;
    const devRtt = r.receivedDevice - r.sentDevice;
    const rttBad = monoRtt < 0 || devRtt < 0 || Math.abs(devRtt - monoRtt) > CAPTURE_JUMP_MS;
    const posAfterRecvToLast =
      globalLastMono !== -Infinity &&
      r.receivedMono <= globalLastMono &&
      (globalLastDev - r.receivedDevice) - (globalLastMono - r.receivedMono) > CAPTURE_JUMP_MS;
    const posAfterRecvToNow =
      r.receivedMono <= nowMono &&
      (nowDev - r.receivedDevice) - (nowMono - r.receivedMono) > CAPTURE_JUMP_MS;
    // Reject replies spanning an OS sleep, clock jump, or negative RTT before mutating anchor state.
    if (rttBad) {
      if (!alreadyHandledRecv) {
        if (monoRtt < 0 || nowMono < globalServerMono) {
          globalServerBaseMin = -Infinity;
          globalServerBaseMax = Infinity;
          globalServerRangeMax = -Infinity;
          globalServerMono = -Infinity;
        }
        const epochBefore = globalDiscontinuityEpoch;
        const sleepBefore = globalSleepEpoch;
        if (r.receivedMono >= globalLastMono && globalLastMono !== -Infinity) {
          observeGlobalClock(r.receivedMono, r.receivedDevice, currentRequestSeq());
        }
        const posRtt = monoRtt < 0 || devRtt - monoRtt > CAPTURE_JUMP_MS;
        const sleepAlreadyRecorded = sentInfo !== undefined && sentInfo.sleepEpoch !== globalSleepEpoch;
        const discAlreadyRecorded = sentInfo !== undefined && sentInfo.epoch !== globalDiscontinuityEpoch;
        if ((posRtt || posAfterRecvToLast || posAfterRecvToNow) && globalSleepEpoch === sleepBefore && !sleepAlreadyRecorded) {
          globalSleepEpoch++;
          globalPosJumpAt = Math.max(globalPosJumpAt, r.receivedMono);
          const gapRtt = monoRtt >= 0 ? devRtt - monoRtt : 0;
          const gapToLast = posAfterRecvToLast ? (globalLastDev - r.receivedDevice) - (globalLastMono - r.receivedMono) : 0;
          const gapToNow = posAfterRecvToNow ? (nowDev - r.receivedDevice) - (nowMono - r.receivedMono) : 0;
          globalPosDriftBank += Math.max(CAPTURE_JUMP_MS + 1, gapRtt, gapToLast, gapToNow);
          noteGlobalDiscontinuity(currentRequestSeq(), true);
        } else if (globalDiscontinuityEpoch === epochBefore && !discAlreadyRecorded) {
          noteGlobalDiscontinuity(currentRequestSeq(), true);
        }
        observeGlobalServerOffset(
          r.sentMono,
          r.receivedMono,
          r.serverNow,
          r.serverNowExact !== false,
          Math.max(0, monoRtt, devRtt),
          r.sentSeq,
          false,
          nowMono,
          monoRtt,
        );
      }
      observeGlobalClock(nowMono, nowDev);
      return false;
    }
    if (r.sentSeq !== undefined && r.sentSeq <= globalDiscontinuitySeq) {
      if (!alreadyHandledRecv) {
        if (posAfterRecvToLast || posAfterRecvToNow) {
          const sleepAlreadyRecorded = sentInfo !== undefined && sentInfo.sleepEpoch !== globalSleepEpoch;
          if (!sleepAlreadyRecorded) {
            globalSleepEpoch++;
            globalPosJumpAt = Math.max(globalPosJumpAt, r.receivedMono);
            const gapToLast = posAfterRecvToLast ? (globalLastDev - r.receivedDevice) - (globalLastMono - r.receivedMono) : 0;
            const gapToNow = posAfterRecvToNow ? (nowDev - r.receivedDevice) - (nowMono - r.receivedMono) : 0;
            globalPosDriftBank += Math.max(CAPTURE_JUMP_MS + 1, gapToLast, gapToNow);
            noteGlobalDiscontinuity(currentRequestSeq(), true);
          }
        }
        observeGlobalServerOffset(
          r.sentMono,
          r.receivedMono,
          r.serverNow,
          r.serverNowExact !== false,
          Math.max(0, monoRtt, devRtt),
          r.sentSeq,
          false,
          nowMono,
          monoRtt,
        );
      }
      observeGlobalClock(nowMono, nowDev);
      return false;
    }
    if (r.sentSeq === undefined && freshAnchor && freshAnchor.sleepEpoch !== globalSleepEpoch && r.sentMono < Math.max(globalMinDiffAt, globalPosJumpAt)) {
      observeGlobalClock(nowMono, nowDev);
      return false;
    }
    if (nowMono < r.receivedMono || !sameAwake(r.receivedMono, r.receivedDevice, nowMono, nowDev, CAPTURE_JUMP_MS)) {
      observeGlobalClock(nowMono, nowDev);
      return false;
    }
    if (!alreadyHandledRecv) {
      const epochBeforeSend = globalDiscontinuityEpoch;
      const sleepBeforeSend = globalSleepEpoch;
      if (globalLastMono === -Infinity || r.sentMono > globalLastMono) {
        observeGlobalClock(r.sentMono, r.sentDevice, r.sentSeq !== undefined ? r.sentSeq - 1 : undefined);
      }
      if (r.sentSeq !== undefined && r.sentSeq <= globalDiscontinuitySeq) {
        observeGlobalClock(nowMono, nowDev);
        return false;
      }
      if (
        sentInfo &&
        sentInfo.epoch === epochBeforeSend &&
        sentInfo.sleepEpoch === sleepBeforeSend &&
        (globalDiscontinuityEpoch !== epochBeforeSend || globalSleepEpoch !== sleepBeforeSend)
      ) {
        sentInfo.epoch = globalDiscontinuityEpoch;
        sentInfo.sleepEpoch = globalSleepEpoch;
        sentInfo.sentDrift = globalPosDrift();
        sentInfo.sentTotalDrift = globalTotalPosDrift();
      }
      const epochBeforeRecv = globalDiscontinuityEpoch;
      const sleepBeforeRecv = globalSleepEpoch;
      const sentProjected = r.sentDevice + (r.receivedMono - r.sentMono);
      const staleRecvAtSameMono =
        r.receivedMono === globalLastMono &&
        ((r.receivedDevice >= sentProjected && r.receivedDevice <= globalLastDev) ||
          (r.receivedDevice <= sentProjected && r.receivedDevice >= globalLastDev));
      if (r.receivedMono > globalLastMono || (r.receivedMono === globalLastMono && !staleRecvAtSameMono)) {
        observeGlobalClock(r.receivedMono, r.receivedDevice, r.sentSeq);
      }
      if (globalDiscontinuityEpoch !== epochBeforeRecv || globalSleepEpoch !== sleepBeforeRecv) {
        observeGlobalServerOffset(
          r.sentMono,
          r.receivedMono,
          r.serverNow,
          r.serverNowExact !== false,
          Math.max(0, monoRtt, devRtt),
          r.sentSeq,
          false,
          nowMono,
          monoRtt,
        );
        observeGlobalClock(nowMono, nowDev);
        return false;
      }
      const inFlightPhys = sentInfo
        ? sentInfo.epoch === globalDiscontinuityEpoch && sentInfo.sleepEpoch === globalSleepEpoch
          ? Math.max(0, globalPosDrift() - sentInfo.sentDrift)
          : Infinity
        : 0;
      const inFlightBefore = sentInfo
        ? sentInfo.epoch === globalDiscontinuityEpoch && sentInfo.sleepEpoch === globalSleepEpoch
          ? Math.max(0, globalTotalPosDrift() - sentInfo.sentTotalDrift)
          : Infinity
        : 0;
      const canSelfAccept = Boolean(
        (sentInfo
          ? sentInfo.epoch === epochBeforeRecv &&
            sentInfo.sleepEpoch === sleepBeforeRecv &&
            sentInfo.epoch === globalDiscontinuityEpoch &&
            sentInfo.sleepEpoch === globalSleepEpoch
          : r.sentSeq === undefined &&
            epochBeforeRecv === globalDiscontinuityEpoch &&
            sleepBeforeRecv === globalSleepEpoch) &&
          inFlightBefore <= CAPTURE_JUMP_MS,
      );
      const canTighten = canSelfAccept && !(devRtt - monoRtt > 1 || inFlightBefore > 1);
      const srvRtt = Math.max(
        0,
        monoRtt,
        devRtt,
        Number.isFinite(inFlightBefore) ? monoRtt + inFlightBefore : monoRtt,
      );
      const srvJump = observeGlobalServerOffset(
        r.sentMono,
        r.receivedMono,
        r.serverNow,
        r.serverNowExact !== false,
        srvRtt,
        r.sentSeq,
        canSelfAccept,
        nowMono,
        monoRtt,
        canTighten,
      );
      if (srvJump === "jump-self" && sentInfo) {
        sentInfo.epoch = globalDiscontinuityEpoch;
        sentInfo.sleepEpoch = globalSleepEpoch;
        sentInfo.serverJumpEpoch = globalServerJumpEpoch;
        sentInfo.sentDrift = globalPosDrift() - inFlightPhys;
        sentInfo.recvDrift = globalPosDrift();
        sentInfo.sentTotalDrift = globalTotalPosDrift() - inFlightBefore;
        sentInfo.recvTotalDrift = globalTotalPosDrift();
        sentInfo.selfServerJump = true;
      } else if (srvJump === "soft-self" && sentInfo) {
        sentInfo.sentTotalDrift = globalTotalPosDrift() - inFlightBefore;
        sentInfo.recvTotalDrift = globalTotalPosDrift();
        sentInfo.recvDrift = globalPosDrift();
      }
    }
    const validSentInfo = Boolean(sentInfo && sentInfo.epoch === globalDiscontinuityEpoch && sentInfo.sleepEpoch === globalSleepEpoch);
    if (!alreadyHandledRecv && validSentInfo && sentInfo) {
      sentInfo.recvDrift ??= globalPosDrift();
      sentInfo.recvTotalDrift ??= globalTotalPosDrift();
    }
    if (alreadyHandledRecv && sentInfo && (!validSentInfo || sentInfo.recvDrift === undefined)) {
      observeGlobalClock(nowMono, nowDev);
      return false;
    }
    const anchorRecvOrder = sentInfo?.recvOrder;
    let anchorPosDrift = validSentInfo && sentInfo?.recvDrift !== undefined ? sentInfo.recvDrift : globalPosDrift();
    const inFlightPosDrift =
      validSentInfo && sentInfo && sentInfo.recvTotalDrift !== undefined
        ? Math.max(0, sentInfo.recvTotalDrift - sentInfo.sentTotalDrift)
        : 0;
    if (inFlightPosDrift > CAPTURE_JUMP_MS) {
      observeGlobalClock(nowMono, nowDev);
      return false;
    }
    observeGlobalClock(nowMono, nowDev);
    if (r.sentSeq !== undefined && r.sentSeq <= globalDiscontinuitySeq) {
      return false;
    }
    const realRttMax = Math.max(monoRtt, devRtt, monoRtt + inFlightPosDrift);
    const sampleExact = r.serverNowExact !== false;
    const sampleMin = r.serverNow;
    const sampleMax = r.serverNow + realRttMax + (sampleExact ? 0 : SERVER_DATE_ROUND_MS);
    const sampleHadPosGap = devRtt - monoRtt > 1 || inFlightPosDrift > 1;
    if (!freshAnchor) {
      setAnchor({
        seq: ++anchorSeq,
        epoch: globalDiscontinuityEpoch,
        sleepEpoch: globalSleepEpoch,
        serverJumpEpoch: globalServerJumpEpoch,
        ...(anchorRecvOrder !== undefined ? { recvOrder: anchorRecvOrder } : {}),
        posDrift: anchorPosDrift,
        hadPosGap: sampleHadPosGap,
        serverExact: sampleExact,
        serverDrift: globalServerDrift,
        serverShiftSeq: globalServerShiftSeq,
        serverMinMs: sampleMin,
        serverMaxMs: sampleMax,
        monoMs: r.receivedMono,
        deviceMs: r.receivedDevice,
        sentMono: r.sentMono,
        sentDevice: r.sentDevice,
      });
      revalidateProvisionalQuotes();
      return true;
    }
    const monoReset = nowMono < freshAnchor.monoMs;
    if (
      !monoReset &&
      (r.receivedMono < freshAnchor.monoMs ||
        (r.receivedMono === freshAnchor.monoMs &&
          anchorRecvOrder !== undefined &&
          freshAnchor.recvOrder !== undefined &&
          anchorRecvOrder < freshAnchor.recvOrder))
    ) {
      return false;
    }
    if (!monoReset && r.sentSeq === undefined && r.sentMono < Math.max(globalMinDiffAt, globalPosJumpAt) && positiveJumpSinceAnchor(nowMono, nowDev)) {
      return false;
    }
    if (r.serverNow < freshAnchor.serverMinMs - SERVER_DATE_ROUND_MS) return false;
    if (monoReset) {
      if (sampleMax < freshAnchor.serverMinMs) return false;
      setAnchor({
        seq: ++anchorSeq,
        epoch: globalDiscontinuityEpoch,
        sleepEpoch: globalSleepEpoch,
        serverJumpEpoch: globalServerJumpEpoch,
        ...(anchorRecvOrder !== undefined ? { recvOrder: anchorRecvOrder } : {}),
        posDrift: anchorPosDrift,
        hadPosGap: sampleHadPosGap,
        serverExact: sampleExact,
        serverDrift: globalServerDrift,
        serverShiftSeq: globalServerShiftSeq,
        serverMinMs: Math.max(freshAnchor.serverMinMs, sampleMin),
        serverMaxMs: Math.max(freshAnchor.serverMinMs, sampleMax),
        monoMs: r.receivedMono,
        deviceMs: r.receivedDevice,
        sentMono: r.sentMono,
        sentDevice: r.sentDevice,
      });
      return true;
    }
    const deltaMono = r.receivedMono - freshAnchor.monoMs;
    const acrossGap =
      !sameAwake(freshAnchor.monoMs, freshAnchor.deviceMs, r.receivedMono, r.receivedDevice, CAPTURE_JUMP_MS) ||
      freshAnchor.epoch !== globalDiscontinuityEpoch ||
      freshAnchor.sleepEpoch !== globalSleepEpoch ||
      freshAnchor.serverJumpEpoch !== globalServerJumpEpoch ||
      freshAnchor.serverDrift !== globalServerDrift ||
      freshAnchor.serverShiftSeq !== globalServerShiftSeq ||
      !withinPosDrift(freshAnchor.posDrift, anchorPosDrift) ||
      !withinPosDrift(freshAnchor.posDrift + freshAnchor.serverDrift, anchorPosDrift + globalServerDrift);
    const subPosGap = acrossGap
      ? 0
      : posDriftBetween(
          freshAnchor.monoMs,
          freshAnchor.deviceMs,
          freshAnchor.posDrift,
          r.receivedMono,
          r.receivedDevice,
          anchorPosDrift,
        );
    const prevMin = freshAnchor.serverMinMs + deltaMono;
    const prevMaxNoGap = freshAnchor.serverMaxMs + deltaMono;
    const prevMax = prevMaxNoGap + subPosGap;
    if (!acrossGap) {
      if (sampleMin > prevMax) {
        if (r.sentMono < freshAnchor.monoMs) return false;
        const localExcess = sampleMin - prevMax;
        if (localExcess > CAPTURE_JUMP_MS) {
          globalSleepEpoch++;
          globalServerJumpEpoch++;
          globalPosJumpAt = Math.max(globalPosJumpAt, r.receivedMono);
          globalPosDriftBank += CAPTURE_JUMP_MS + 1;
          globalServerDrift += localExcess;
          globalServerShiftSeq++;
          noteGlobalDiscontinuity(r.sentSeq !== undefined ? r.sentSeq - 1 : currentRequestSeq(), true);
          anchorPosDrift = globalPosDrift();
          const nextMin = sampleMin - r.receivedMono - globalTotalPosDrift();
          const nextMax = sampleMax - r.receivedMono - globalTotalPosDrift();
          globalServerBaseMin = nextMin;
          globalServerBaseMax = nextMax;
          globalServerRangeMax = nextMax;
          globalServerMono = r.receivedMono;
          if (sentInfo) {
            sentInfo.epoch = globalDiscontinuityEpoch;
            sentInfo.sleepEpoch = globalSleepEpoch;
            sentInfo.serverJumpEpoch = globalServerJumpEpoch;
            sentInfo.recvDrift = anchorPosDrift;
            sentInfo.recvTotalDrift = globalTotalPosDrift();
          }
        } else {
          globalServerDrift += localExcess;
          globalServerShiftSeq++;
          const nextMax = sampleMax - r.receivedMono - globalTotalPosDrift();
          if (globalServerBaseMax !== Infinity) {
            globalServerBaseMin = Math.min(
              globalServerBaseMax,
              Math.max(globalServerBaseMin, sampleMin - r.receivedMono - globalTotalPosDrift()),
            );
            globalServerRangeMax = Math.max(globalServerBaseMax, nextMax);
          }
          if (sentInfo) {
            sentInfo.recvTotalDrift = globalTotalPosDrift();
          }
        }
        setAnchor({
          seq: ++anchorSeq,
          epoch: globalDiscontinuityEpoch,
          sleepEpoch: globalSleepEpoch,
          serverJumpEpoch: globalServerJumpEpoch,
          ...(anchorRecvOrder !== undefined ? { recvOrder: anchorRecvOrder } : {}),
          posDrift: anchorPosDrift,
          hadPosGap: sampleHadPosGap,
          serverExact: sampleExact,
          serverDrift: globalServerDrift,
          serverShiftSeq: globalServerShiftSeq,
          serverMinMs: sampleMin,
          serverMaxMs: sampleMax,
          monoMs: r.receivedMono,
          deviceMs: r.receivedDevice,
          sentMono: r.sentMono,
          sentDevice: r.sentDevice,
        });
        return true;
      }
      const interMin = Math.max(prevMin, sampleMin);
      const interMaxRaw = Math.min(prevMax, sampleMax);
      if (interMin <= interMaxRaw) {
        const minPossibleStamp = prevMin - monoRtt;
        const effSampleMax =
          r.sentMono >= freshAnchor.monoMs && sampleMin < minPossibleStamp
            ? Math.max(sampleMax, minPossibleStamp + realRttMax + (sampleExact ? 0 : SERVER_DATE_ROUND_MS))
            : sampleMax;
        const interMax = Math.min(prevMax, effSampleMax);
        const tightened = interMin > prevMin || interMax < prevMaxNoGap;
        if (r.sentMono < freshAnchor.monoMs && !tightened) return false;
        const nextHadPosGap =
          sampleHadPosGap ||
          (subPosGap > 1 && interMax > prevMaxNoGap) ||
          (freshAnchor.hadPosGap && interMax > interMin && sampleMin <= prevMin && sampleMax >= prevMaxNoGap);
        setAnchor({
          seq: ++anchorSeq,
          epoch: globalDiscontinuityEpoch,
          sleepEpoch: globalSleepEpoch,
          serverJumpEpoch: globalServerJumpEpoch,
          ...(anchorRecvOrder !== undefined ? { recvOrder: anchorRecvOrder } : {}),
          posDrift: anchorPosDrift,
          hadPosGap: nextHadPosGap,
          serverExact: (interMax === effSampleMax && sampleExact) || (interMax === prevMaxNoGap && freshAnchor.serverExact) || interMin === interMax,
          serverDrift: globalServerDrift,
          serverShiftSeq: globalServerShiftSeq,
          serverMinMs: interMin,
          serverMaxMs: interMax,
          monoMs: r.receivedMono,
          deviceMs: r.receivedDevice,
          sentMono: Math.max(freshAnchor.sentMono, r.sentMono),
          sentDevice: r.sentMono >= freshAnchor.sentMono ? r.sentDevice : freshAnchor.sentDevice,
        });
        return true;
      }
      if (r.sentMono >= freshAnchor.monoMs && realRttMax <= 2_000 && prevMin - sampleMax <= SERVER_DATE_ROUND_MS) {
        setAnchor({
          seq: ++anchorSeq,
          epoch: globalDiscontinuityEpoch,
          sleepEpoch: globalSleepEpoch,
          serverJumpEpoch: globalServerJumpEpoch,
          ...(anchorRecvOrder !== undefined ? { recvOrder: anchorRecvOrder } : {}),
          posDrift: anchorPosDrift,
          hadPosGap: false,
          serverExact: freshAnchor.serverExact,
          serverDrift: globalServerDrift,
          serverShiftSeq: globalServerShiftSeq,
          serverMinMs: prevMin,
          serverMaxMs: prevMin,
          monoMs: r.receivedMono,
          deviceMs: r.receivedDevice,
          sentMono: r.sentMono,
          sentDevice: r.sentDevice,
        });
        return true;
      }
      return false;
    }
    if (r.sentMono < freshAnchor.monoMs) return false;
    if (sampleMin >= prevMin) {
      setAnchor({
        seq: ++anchorSeq,
        epoch: globalDiscontinuityEpoch,
        sleepEpoch: globalSleepEpoch,
        serverJumpEpoch: globalServerJumpEpoch,
        ...(anchorRecvOrder !== undefined ? { recvOrder: anchorRecvOrder } : {}),
        posDrift: anchorPosDrift,
        hadPosGap: sampleHadPosGap,
        serverExact: sampleExact,
        serverDrift: globalServerDrift,
        serverShiftSeq: globalServerShiftSeq,
        serverMinMs: sampleMin,
        serverMaxMs: sampleMax,
        monoMs: r.receivedMono,
        deviceMs: r.receivedDevice,
        sentMono: r.sentMono,
        sentDevice: r.sentDevice,
      });
      return true;
    }
    if (sampleMax >= prevMin) {
      const minPossibleStamp = prevMin - monoRtt;
      const effSampleMax =
        sampleMin < minPossibleStamp
          ? Math.max(sampleMax, minPossibleStamp + realRttMax + (sampleExact ? 0 : SERVER_DATE_ROUND_MS))
          : sampleMax;
      setAnchor({
        seq: ++anchorSeq,
        epoch: globalDiscontinuityEpoch,
        sleepEpoch: globalSleepEpoch,
        serverJumpEpoch: globalServerJumpEpoch,
        ...(anchorRecvOrder !== undefined ? { recvOrder: anchorRecvOrder } : {}),
        posDrift: anchorPosDrift,
        hadPosGap: sampleHadPosGap,
        serverExact: sampleExact,
        serverDrift: globalServerDrift,
        serverShiftSeq: globalServerShiftSeq,
        serverMinMs: prevMin,
        serverMaxMs: effSampleMax,
        monoMs: r.receivedMono,
        deviceMs: r.receivedDevice,
        sentMono: r.sentMono,
        sentDevice: r.sentDevice,
      });
      return true;
    }
    if (realRttMax <= 2_000 && prevMin - sampleMax <= SERVER_DATE_ROUND_MS) {
      setAnchor({
        seq: ++anchorSeq,
        epoch: globalDiscontinuityEpoch,
        sleepEpoch: globalSleepEpoch,
        serverJumpEpoch: globalServerJumpEpoch,
        ...(anchorRecvOrder !== undefined ? { recvOrder: anchorRecvOrder } : {}),
        posDrift: anchorPosDrift,
        hadPosGap: false,
        serverExact: freshAnchor.serverExact,
        serverDrift: globalServerDrift,
        serverShiftSeq: globalServerShiftSeq,
        serverMinMs: prevMin,
        serverMaxMs: prevMin,
        monoMs: r.receivedMono,
        deviceMs: r.receivedDevice,
        sentMono: r.sentMono,
        sentDevice: r.sentDevice,
      });
      return true;
    }
    return false;
  }
  function clockDisagreesAt(monoAt = chartClock.mono(), devAt = chartClock.now()): boolean {
    observeGlobalClock(monoAt, devAt);
    if (!freshAnchor) return false;
    const monoDelta = monoAt - freshAnchor.monoMs;
    return (
      monoDelta < 0 ||
      freshAnchor.epoch !== globalDiscontinuityEpoch ||
      freshAnchor.sleepEpoch !== globalSleepEpoch ||
      freshAnchor.serverJumpEpoch !== globalServerJumpEpoch ||
      globalTotalPosDrift() - (freshAnchor.posDrift + freshAnchor.serverDrift) > CAPTURE_JUMP_MS ||
      Math.abs((devAt - freshAnchor.deviceMs) - monoDelta) > CAPTURE_JUMP_MS
    );
  }
  function clockBehindPossibleAt(monoAt = chartClock.mono(), devAt = chartClock.now()): boolean {
    observeGlobalClock(monoAt, devAt);
    if (!freshAnchor) return false;
    const monoDelta = monoAt - freshAnchor.monoMs;
    return (
      monoDelta < 0 ||
      freshAnchor.sleepEpoch !== globalSleepEpoch ||
      freshAnchor.serverJumpEpoch !== globalServerJumpEpoch ||
      globalTotalPosDrift() - (freshAnchor.posDrift + freshAnchor.serverDrift) > CAPTURE_JUMP_MS ||
      (devAt - freshAnchor.deviceMs) - monoDelta > CAPTURE_JUMP_MS
    );
  }
  function clockMaxPositiveGapAt(monoAt = chartClock.mono(), devAt = chartClock.now()): number {
    observeGlobalClock(monoAt, devAt);
    if (!freshAnchor) return 0;
    const curGap = (devAt - freshAnchor.deviceMs) - (monoAt - freshAnchor.monoMs);
    const driftGap =
      freshAnchor.sleepEpoch !== globalSleepEpoch || freshAnchor.serverJumpEpoch !== globalServerJumpEpoch
        ? CAPTURE_JUMP_MS + 1
        : Math.max(0, globalTotalPosDrift() - (freshAnchor.posDrift + freshAnchor.serverDrift));
    return Math.max(0, curGap, driftGap);
  }
  function clockValidatedForCapture(monoAt = chartClock.mono(), devAt = chartClock.now()): boolean {
    observeGlobalClock(monoAt, devAt);
    return freshAnchor !== null && !clockDisagreesAt(monoAt, devAt);
  }
  function syncClock(force = false, forSave = false): Promise<boolean> {
    if (gone() && !forSave) return Promise.resolve(false);
    const nowMono = chartClock.mono();
    const nowDev = chartClock.now();
    observeGlobalClock(nowMono, nowDev);
    if (
      clockRefresh &&
      nowMono >= clockRefresh.sentMono &&
      clockRefresh.clockEpoch === globalDiscontinuityEpoch &&
      clockRefresh.sleepEpoch === globalSleepEpoch &&
      globalTotalPosDrift() - clockRefresh.posDrift <= CAPTURE_JUMP_MS &&
      sameAwake(clockRefresh.sentMono, clockRefresh.sentDevice, nowMono, nowDev, CAPTURE_JUMP_MS)
    ) {
      if (forSave) clockRefresh.forSave = true;
      return clockRefresh.run;
    }
    if (!force && nowMono >= lastClockRefreshAttempt && nowMono - lastClockRefreshAttempt < CLOCK_JUMP_MS) {
      return Promise.resolve(false);
    }
    lastClockRefreshAttempt = nowMono;
    const preDrift = globalTotalPosDrift();
    const entry = {
      run: null as unknown as Promise<boolean>,
      sentMono: nowMono,
      sentDevice: nowDev,
      clockEpoch: globalDiscontinuityEpoch,
      sleepEpoch: globalSleepEpoch,
      posDrift: preDrift,
      forSave,
    };
    const req = getWithin("/api/schwab/chart", 2000);
    entry.run = req
      .then((r) => {
        if (gone() && !entry.forSave) return false;
        const snap = snapOf(r.wireClock);
        const selfServerJumpOk = Boolean(
          snap?.selfServerJump &&
            snap.epoch === globalDiscontinuityEpoch &&
            snap.sleepEpoch === globalSleepEpoch &&
            snap.recvTotalDrift !== undefined &&
            globalTotalPosDrift() - snap.recvTotalDrift <= CAPTURE_JUMP_MS,
        );
        if (
          !selfServerJumpOk &&
          (entry.clockEpoch !== globalDiscontinuityEpoch ||
            entry.sleepEpoch !== globalSleepEpoch ||
            globalTotalPosDrift() - entry.posDrift > CAPTURE_JUMP_MS)
        ) {
          return false;
        }
        return noteFreshClock(r);
      })
      .finally(() => {
        if (clockRefresh === entry) clockRefresh = null;
      });
    clockRefresh = entry;
    return entry.run;
  }
  function freshNowAt(monoAt: number): number {
    if (!freshAnchor) return chartClock.now();
    return Math.round(freshAnchor.serverMinMs + (monoAt - freshAnchor.monoMs));
  }
  function freshNowMs(): number {
    const mono = chartClock.mono();
    const dev = chartClock.now();
    observeGlobalClock(mono, dev);
    if (!freshAnchor) return dev;
    const monoDelta = mono - freshAnchor.monoMs;
    const devDelta = dev - freshAnchor.deviceMs;
    if (
      monoDelta >= 0 &&
      Math.abs(devDelta - monoDelta) <= CAPTURE_JUMP_MS &&
      freshAnchor.epoch === globalDiscontinuityEpoch &&
      freshAnchor.sleepEpoch === globalSleepEpoch &&
      freshAnchor.serverJumpEpoch === globalServerJumpEpoch &&
      globalTotalPosDrift() - (freshAnchor.posDrift + freshAnchor.serverDrift) <= CAPTURE_JUMP_MS
    ) {
      return Math.round(freshAnchor.serverMinMs + monoDelta);
    }
    void syncClock();
    if (monoDelta >= 0) return Math.round(freshAnchor.serverMinMs + monoDelta);
    return Math.round(dev + (freshAnchor.serverMinMs - freshAnchor.deviceMs));
  }
  function heard(d: any) {
    clock.hear(Date.parse(d?.read_at_utc ?? ""));
    if (typeof d?.quote_time === "number" && typeof d?.age_s === "number") clock.hear(d.quote_time + d.age_s * 1000);
  }
  const tookOf = new WeakMap<object, number>();
  const timed = <R extends Reply>(r: R, from: number): R => {
    if (r.data && typeof r.data === "object") tookOf.set(r.data, Math.max(0, chartClock.now() - from));
    noteFreshClock(r);
    heard(r.data);
    return r;
  };
  const me = ++sharerIds;
  const ask = async (url: string) => {
    observeClock();
    const from = chartClock.now();
    return timed(await sharedRead(url, me), from);
  };
  const askWithin = async (url: string, ms: number) => {
    observeClock();
    const from = chartClock.now();
    return timed(await sharedRead(url, me, ms), from);
  };
  const given = opts.state ?? {};
  let wb: WebullStatus | null = opts.webull ?? null;
  let mm: WebullStatus | null = opts.moomoo ?? null;
  let al: AlpacaStatus | null = opts.alpaca ?? null;
  let alpacaFeed = al?.feed ?? "";
  let alpacaStreamConnected = Boolean(al?.stream_connected);
  let schwabStreamConnected = Boolean(status?.stream_connected);
  let preferredSource: Source | null = opts.defaultSource ?? null;
  const srcOpts = () => ({ avoidIbkr: opts.avoidIbkr === true, preferred: preferredSource, phase: status?.phase ?? getServerPhase() });
  let source: Source = sourceOf(status, { webull: wb, moomoo: mm, alpaca: al }, srcOpts());
  let pickedIbkr =
    source === "ibkr" &&
    (!opts.avoidIbkr || opts.defaultSource === "ibkr") &&
    Boolean(opts.defaultSource === "ibkr" || load<Source | null>(SOURCE_KEY, (v): v is Source | null => v === null || isSource(v), null) === "ibkr");
  let pickedWebull = source === "webull";
  let pickedMoomoo = source === "moomoo";
  let pickedAlpaca = source === "alpaca";
  let mmQuota = "";
  const mmBox = moomooBox(
    (symbol, last, trade_time, reply) => onMmQuote(symbol, last, trade_time, reply),
    () => livePhase(),
  );
  let pickSeq = 0;
  let fallen: { words: string; url: string | null; good: number } | null = null;
  let retryTimer: ReturnType<typeof setInterval> | null = null;
  let flipRecent: ReturnType<typeof setTimeout> | null = null;
  let flipNext: (() => void) | null = null;
  let waiting: string | null = null;
  let pressed = false;
  let heldShow: (() => void) | null = null;
  let holdTimer: ReturnType<typeof setTimeout> | null = null;
  let downAt: { x: number; y: number } | null = null;
  let firstTap: ReturnType<typeof setTimeout> | null = null;
  let heldNote: string | null = null;
  let keepTools: { tool: string | null; snap: boolean } | null = null;
  const wanted = (s: SchwabStatus | undefined): Source => {
    if (detectInstrumentKind(symbol) === "crypto") {
      if (pickedWebull && wb?.usable) return "webull";
      if (pickedAlpaca && al?.usable) return "alpaca";
      if (al?.usable) return "alpaca";
      if (wb?.usable) return "webull";
      return "alpaca";
    }
    return pickedAlpaca && al?.usable
      ? "alpaca"
      : pickedMoomoo && mm?.usable
        ? "moomoo"
        : pickedWebull && wb?.usable
          ? "webull"
          : pickedIbkr || fallen
            ? "ibkr"
            : sourceOf(s, { webull: wb, moomoo: mm, alpaca: al }, srcOpts());
  };
  const onSchwab = () => source === "schwab";
  const onWebull = () => source === "webull";
  const onMoomoo = () => source === "moomoo";
  const onAlpaca = () => source === "alpaca";
  const onIbkr = () => source === "ibkr";
  let symbol = "";
  let phase = status?.phase ?? "closed";
  let session: Session | undefined = status?.session;
  const livePhase = (): string =>
    onSchwab() ? phase : sessionPhaseAt(clock.now(), session ?? status?.session);
  const supportsExt = (src: Source = source) => src === "webull" || src === "moomoo" || src === "alpaca" || status?.ext === true;
  const hasSavedExtPref = (): boolean => {
    try {
      return localStorage.getItem(EXT_KEY) !== null;
    } catch {
      return false;
    }
  };
  const outsideRegularPhase = (p?: string | null): boolean => p === "pre" || p === "post" || p === "night";
  const isOvernightContext = (): boolean => {
    const kind = detectInstrumentKind(symbol);
    if (kind === "crypto" || kind === "future") return true;
    return livePhase() === "night";
  };
  const explicitExtGiven = typeof given.ext === "boolean";
  const initPhase = status?.phase ?? getServerPhase();
  const defaultExt = source === "webull" || source === "moomoo" || source === "alpaca" || outsideRegularPhase(initPhase);
  let ext = supportsExt(source) && (explicitExtGiven ? given.ext! : load(EXT_KEY, (v): v is boolean => typeof v === "boolean", defaultExt));
  const offers = (): Offers => (onWebull() ? (wb?.offers ?? []) : onMoomoo() ? (mm?.offers ?? []) : onAlpaca() ? (al?.offers ?? []) : (status?.offers ?? []));
  let type: ChartType = isType(given.type) ? given.type : load(TYPE_KEY, isType, "candles");
  const explicitIndsGiven = isInds(given.inds);
  let inds = new Set<Ind>(explicitIndsGiven ? given.inds! : load(IND_KEY, isInds, ["volume"] as Ind[]));
  const hiddenInds = new Set<Ind>(load(HIDDEN_INDS_KEY, isInds, []));
  let newsHidden = load(NEWS_HIDDEN_KEY, (v): v is boolean => typeof v === "boolean", false);
  const indShown = (k: Ind) => inds.has(k) && !hiddenInds.has(k);
  const saveHiddenInds = () => save(HIDDEN_INDS_KEY, [...hiddenInds]);
  let overrides: PartialChartSettings | undefined =
    given.settings && !isEmptyPartialSettings(given.settings) ? (JSON.parse(JSON.stringify(given.settings)) as PartialChartSettings) : undefined;
  const effectiveSettings = (): ChartSettings => resolveChartSettings(overrides, getGlobalChartSettings());
  const paletteOf = () => CANDLE_PALETTES[effectiveSettings().appearance.candlePreset];

  function hasSavedGlobalOrCachedSettings(): boolean {
    if (hasSavedGlobalChartSettings()) return true;
    try {
      return localStorage.getItem(CHART_SETTINGS_STORAGE_KEY) !== null;
    } catch {
      return false;
    }
  }

  function hasExplicitSessionHours(): boolean {
    return overrides?.axis?.sessionHours !== undefined || hasSavedGlobalOrCachedSettings();
  }

  function effectiveSessionHours(): "regular" | "extended" | "overnight" {
    if (overrides?.axis?.sessionHours !== undefined) return overrides.axis.sessionHours;
    const mode = effectiveSettings().axis.sessionHours;
    if (ext && mode === "regular") return isOvernightContext() ? "overnight" : "extended";
    return mode;
  }

  let lastSessionHours: "regular" | "extended" | "overnight" = "regular";
  let lastReplayExt = ext;
  function syncReplaySessionHours() {
    const next = effectiveSessionHours();
    const extChanged = ext !== lastReplayExt;
    replayView.ext = ext;
    replayView.sessionHours = next;
    replayView.shown = captureShownFromHeld();
    if (next !== lastSessionHours || extChanged) {
      lastSessionHours = next;
      lastReplayExt = ext;
      stopRecording();
    }
    return next;
  }

  function syncVolumeFromSettings(fromInit = false) {
    const ovVol = overrides?.display?.volumePlacement;
    if (ovVol !== undefined) {
      if (ovVol === "off") inds.delete("volume");
      else inds.add("volume");
      return;
    }
    if (fromInit && explicitIndsGiven) return;
    if (!fromInit || hasSavedGlobalOrCachedSettings()) {
      const gVol = getGlobalChartSettings().display.volumePlacement;
      if (gVol === "off") inds.delete("volume");
      else inds.add("volume");
    }
  }
  function syncSessionsFromSettings(fromInit = false) {
    const ovApp = overrides?.appearance;
    const hasOvShade =
      ovApp !== undefined &&
      ("preMarketShading" in ovApp || "afterHoursShading" in ovApp || "overnightShading" in ovApp);
    if (hasOvShade) {
      const effApp = effectiveSettings().appearance;
      if (effApp.preMarketShading || effApp.afterHoursShading || effApp.overnightShading) inds.add("sessions");
      else inds.delete("sessions");
      return;
    }
    if (fromInit && explicitIndsGiven) return;
    if (!fromInit || hasSavedGlobalOrCachedSettings()) {
      const gApp = getGlobalChartSettings().appearance;
      if (gApp.preMarketShading || gApp.afterHoursShading || gApp.overnightShading) inds.add("sessions");
      else if (!fromInit) inds.delete("sessions");
    }
  }
  function syncSessionHoursFromSettings(fromInit = false): boolean {
    const ovSess = overrides?.axis?.sessionHours;
    if (ovSess === undefined && (!hasSavedGlobalOrCachedSettings() || (fromInit && explicitExtGiven))) {
      return false;
    }
    const mode = ovSess ?? getGlobalChartSettings().axis.sessionHours;
    if (
      fromInit &&
      ovSess === undefined &&
      mode === "regular" &&
      !explicitExtGiven &&
      !hasSavedExtPref() &&
      outsideRegularPhase(status?.phase ?? getServerPhase())
    ) {
      const nextExt = supportsExt();
      const changed = nextExt !== ext;
      ext = nextExt;
      return changed;
    }
    const nextExt = supportsExt() && (mode === "extended" || mode === "overnight");
    const changed = nextExt !== ext;
    ext = nextExt;
    if (!fromInit && supportsExt()) save(EXT_KEY, ext);
    return changed;
  }

  syncVolumeFromSettings(true);
  syncSessionsFromSettings(true);
  syncSessionHoursFromSettings(true);

  function effectiveVolumePlacement(): VolumePlacement {
    if (!inds.has("volume")) return "off";
    const pref = effectiveSettings().display.volumePlacement;
    return pref === "overlaid" ? "overlaid" : "separate_pane";
  }

  function renderedVolumePlacement(): VolumePlacement {
    if (hiddenInds.has("volume")) return "off";
    return effectiveVolumePlacement();
  }

  const views: Record<Source, View | null> = { ibkr: null, schwab: null, webull: null, moomoo: null, alpaca: null };
  const start: View = given.range && given.size && (!given.source || given.source === source) ? { range: given.range, size: given.size } : START_VIEW;
  // The size read. Bars of another length are made from it, and customTf is that length.
  let { range, size }: View = start;
  let customTf: string | null = null;
  const madeHours = () => customTf !== null && HOURS.includes(customTf as Size);
  /** The size shown: made hours are a size like any other, a typed length goes by what it is made from. */
  const sizeNow = (): Size => (madeHours() ? (customTf as Size) : size);
  const state = (): ChartState => ({
    source,
    range,
    size: sizeNow(),
    type,
    inds: [...inds],
    ext,
    ...(overrides && !isEmptyPartialSettings(overrides) ? { settings: JSON.parse(JSON.stringify(overrides)) as PartialChartSettings } : {}),
  });
  /** The state a tile or an address keeps: the view picked, also while other bars stand in for it. */
  const kept = (): ChartState => (fellBack ? { ...state(), ...viewNow() } : !viewPicked && given.range && given.size && !canShow(start) ? { ...state(), range: given.range, size: given.size } : state());
  const told = () => opts.onState?.(kept());
  let token = 0;
  let pickToken = 0;
  let daily: PBar[] = [];
  let captureDaily: PBar[] = [];
  let dayHeld: Held | null = null;
  const intra = new Map<Size, { bars: IBar[] } & Held>();
  const captureIntra = new Map<Size, IBar[]>();
  const captureQuotes = new Map<Size, Array<{ at: number; px: number }>>();
  const latestBarSampleAt = new Map<Size, number>();
  const barSampleByBucket = new Map<Size, Map<number, number>>();
  const provisionalCaptureQuotes: Array<{
    feed: Source;
    sym: string;
    size: Size;
    ext: boolean;
    sessionHours: string | undefined;
    session: Session | undefined;
    applyBars: boolean;
    q: any;
    recvMono: number;
    recvDevice: number;
    recvPosDrift: number;
    recvEpoch: number;
    recvSleepEpoch: number;
    recvOrder?: number;
  }> = [];
  function clearCaptureIntra() {
    captureIntra.clear();
    captureQuotes.clear();
    latestBarSampleAt.clear();
    barSampleByBucket.clear();
    provisionalCaptureQuotes.length = 0;
  }
  function captureBarBucket(bars: IBar[], s: IntraSize, wall: number): number {
    for (let i = bars.length - 1; i >= 0; i--) {
      if (bars[i].time <= wall) return barStartFrom(wall, s, bars[i].time);
    }
    return barStartFrom(wall, s, bars[0]?.time);
  }
  function replayProvisionalSnapshot(): ProvisionalQuoteSnapshot[] {
    const effSh = effectiveSessionHours();
    const out: ProvisionalQuoteSnapshot[] = [];
    const cBars = isIntra(size) ? captureIntra.get(size) : undefined;
    const bMap = isIntra(size) ? barSampleByBucket.get(size) : undefined;
    for (const item of provisionalCaptureQuotes) {
      if (
        !symbol ||
        item.sym !== symbol ||
        item.size !== size ||
        item.feed !== source ||
        item.ext !== ext ||
        item.sessionHours !== effSh
      ) {
        continue;
      }
      let barWatermark: number | undefined;
      if (isIntra(size) && cBars?.length && bMap) {
        const tr = quoteTrade(item.q, size, ext, effSh, item.session ?? session);
        if (tr && Number.isFinite(tr.at)) {
          barWatermark = bMap.get(captureBarBucket(cBars, size as IntraSize, nyWall(tr.at)));
        }
      }
      out.push({
        q: JSON.parse(JSON.stringify(item.q)),
        recvMono: item.recvMono,
        recvDevice: item.recvDevice,
        recvPosDrift: item.recvPosDrift,
        recvEpoch: item.recvEpoch,
        recvSleepEpoch: item.recvSleepEpoch,
        ...(item.recvOrder !== undefined ? { recvOrder: item.recvOrder } : {}),
        applyBars: item.applyBars,
        ...(barWatermark !== undefined ? { barWatermark } : {}),
      });
    }
    return out;
  }
  const replayClockFns = () => ({
    nowMs: () => freshNowMs(),
    monoMs: () => chartClock.mono(),
    deviceMs: () => chartClock.now(),
    syncClock: () => syncClock(true, true),
    clockDisagrees: () => clockDisagreesAt(),
    clockBehindPossible: () => clockBehindPossibleAt(),
    clockMaxPositiveGap: () => clockMaxPositiveGapAt(),
    nowAtMono: (monoAt: number) => freshNowAt(monoAt),
    clockAnchor: () => (freshAnchor ? { ...freshAnchor } : null),
    clockEpochs: () => {
      observeClock();
      return {
        discontinuity: globalDiscontinuityEpoch,
        sleep: globalSleepEpoch,
        serverJump: globalServerJumpEpoch,
        posDrift: globalPosDrift(),
        serverDrift: globalServerDrift,
        serverShiftSeq: globalServerShiftSeq,
        serverExtraUpper: globalServerExtraUpper(),
        order: nextClockOrder(),
      };
    },
    provisionalQuotes: () => replayProvisionalSnapshot(),
    dailyBars: () => captureDaily.map((b) => ({ ...b })),
  });
  let shown: CBar[] = [];
  /** Candles before the ones drawn: averages are worked out from both. */
  let lead: CBar[] = [];
  /** The days before the one-day view's own day are drawn too: left of it, where few candles leave room, and for scrolling back. */
  let filled = false;
  const wallIso = (wall: number) => new Date(wall * 1000).toISOString().slice(0, 16);
  const drawingBars = () => isIntra(size)
    ? (shown as IBar[]).map((b) => ({ time: wallIso(b.time), open: b.open, high: b.high, low: b.low, close: b.close }))
    : (shown as PBar[]);
  let chart: IChartApi | null = null;
  let main: ISeriesApi<SeriesType> | null = null;
  let series: ISeriesApi<SeriesType>[] = [];
  let lines: Partial<Record<string, (number | null)[]>> = {};
  let undraw: Undraw | null = null;
  let hover: number | null = null;
  let hoverPoint: { x: number; y: number } | null = null;
  let symbolNews: NewsMarkerItem[] = [];
  let symbolNewsFor = "";
  let openNewsBarIdx: number | null = null;
  let passiveDesk: any = null;
  let passiveDeskFromParent = false;
  let passiveOptBook: any = null;
  let passiveOptBookFromParent = false;
  let staticQuote: any = null;
  let axisPriceLines: any[] = [];
  let countdownTimer: ReturnType<typeof setInterval> | null = null;
  let note = "";
  let timer: ReturnType<typeof setInterval> | null = null;
  let ticking = false;
  let started = false;
  let drawn: View & { tf: string | null } = { range, size, tf: customTf };
  let lastQuoteAt: number | undefined;
  const lastQuoteByFeed = new Map<string, { at: number; provisional: boolean }>();
  let replayView = {
    symbol,
    size,
    source,
    ext,
    shown: [] as (PBar | IBar)[],
    session: undefined as Session | undefined,
    sessionHours: effectiveSessionHours() as string | undefined,
    lastQuoteAt: undefined as number | undefined,
    ...replayClockFns(),
  };
  lastSessionHours = effectiveSessionHours();
  lastReplayExt = ext;
  /** Other bars stand in for the view picked, from a failed read until something is picked. */
  let fellBack = false;
  let viewPicked = false;
  let fellWhy = "";
  let quietUntil = 0;
  let lags: { m: number; one: boolean; at: number; slack: number; epoch: number; session?: Session }[] = [];
  let freshTimer: ReturnType<typeof setTimeout> | null = null;
  let qLoop = 0;
  let qTimer: ReturnType<typeof setTimeout> | null = null;
  let liveSse: EventSource | null = null;
  const SECOND_BACKFILL_REFRESH_MS = 6_000;
  let liveTicks: LiveTick[] = [];
  let backfillTicks: LiveTick[] = [];
  let maxBackfillMs = -Infinity;
  let backfillKey = "";
  let backfillToken = 0;
  let backfillTimer: ReturnType<typeof setTimeout> | null = null;
  let lastSecRebuildAt = 0;
  let lastQuote: any = null;
  /** The last quote, when it came, and how many seconds old it was then by its own time (null: it carries none). */
  let priceQuote: { q: any; at: number; age?: number | null } | null = null;
  const ageOf = (d: unknown) => {
    const t = dataTime(d);
    return t === null ? null : Math.max(0, (clock.now() - t) / 1000);
  };
  let ageTimer: ReturnType<typeof setInterval> | null = null;
  let disposed = false;
  const gone = () => disposed || typeof document === "undefined";
  let schwabProblem: string | null = null;
  let builtAt = 0;
  let volSeries: ISeriesApi<SeriesType> | null = null;
  let savedPaneRatios: number[] = [];
  let savedPaneHeightsPx: number[] = [];
  let builtinSeries = new Map<string, ISeriesApi<SeriesType>>();
  let daysSeries: ISeriesApi<SeriesType> | null = null;
  let sessSeries: ISeriesApi<SeriesType> | null = null;
  let sessionShadingSignature = "";
  let priceMarks: PriceMark[] = [];
  type MarkEl = { el: HTMLElement; label: HTMLElement; badge: HTMLElement; words: HTMLElement; extra: HTMLElement; tag: HTMLElement; x: HTMLButtonElement; inlineX: HTMLButtonElement; looked?: boolean; lead?: HTMLElement; /** How far right of its usual place its name stands. */ aside?: number };
  const markEls = new Map<string, MarkEl>();
  /** What stands at the chart's edge for a line out of sight, and the lines tapped there: the price scale reaches those. */
  const edgeEls = new Map<string, HTMLButtonElement>();
  const reached = new Set<string>();
  let pricePick: ((price: number) => void) | null = null;
  let markDrag: ((key: string, price: number) => void) | null = null;
  let markCancel: ((key: string) => void) | null = null;
  let dragEdge: ((key: string, edge: "start" | "end" | "cut", why?: DragCut) => void) | null = null;
  let toolHeard: (() => void) | null = null;
  let lateHeard: ((late: Late | null) => void) | null = null;
  let priceHeard: (() => void) | null = null;
  let lateTold: Late | null = null;
  let dragging: string | null = null;
  /** own: the layer whose line it is, from: where it was taken, off: how far from the line that was. */
  let dragHeld: { tag: HTMLElement; id: number; own: MarkHands | null; from: number; off: number } | null = null;
  let press: { key: string; tag: HTMLElement; id: number; x: number; y: number; timer: ReturnType<typeof setTimeout> } | null = null;
  const layers = new Set<{ marks: PriceMark[]; hands: MarkHands }>();
  let marksFrame = 0;
  const marksEl = h("div", { class: "cv-marks" });
  const passiveMarksEl = h("div", { class: "cv-passive-marks" });
  const watermarkEl = h("div", { class: "cv-watermark", hidden: true });
  const hlGroup = h("div", { class: "cv-hl-group" });
  const sessGroup = h("div", { class: "cv-sess-group" });
  const newsGroup = h("div", { class: "cv-news-group" });
  const openBarEl = h("span", { class: "cv-openbar-dot", hidden: true });
  const countdownEl = h("span", { class: "cv-countdown-tag", hidden: true });
  const floatReadEl = h("div", { class: "cv-float-read", hidden: true });
  const srGroup = h("div", { class: "cv-sr-group" });
  let srOn = load(SR_KEY, (v): v is boolean => typeof v === "boolean", false);
  let srOpts = loadSrOpts();
  let srKey = "";
  let srShown: SrZone[] = [];
  const unsubSr = onSrOpts(() => {
    srOpts = loadSrOpts();
    paintDisplayLayer();
  });
  const displayEl = h("div", { class: "cv-display-layer" }, watermarkEl, srGroup, hlGroup, sessGroup, newsGroup, openBarEl, countdownEl, floatReadEl);

  const draw = drawingHosts();
  const box = h("div", { class: "chart", role: "img", "aria-label": "Daily candles" });
  // Over the chart's top left corner, so a halt never moves what is under the chart.
  let small = false;
  const halt = haltBadge(() => symbol || "", { short: () => small, once: true });
  halt.el.classList.add("cv-halt");
  const haltLayer = markLayer({ drag() {}, edge() {} });
  const priorLayer = markLayer({ drag() {}, edge() {} });
  // Kept with the chart where the chart is kept, else on this device.
  const priorOn = new Set<PriorKey>(
    given.settings?.prior ? priorOf(given.settings.prior) : opts.onState ? [] : load(PRIOR_KEY, (v): v is PriorKey[] => Array.isArray(v) && v.every((k) => PRIOR_KEYS.includes(k)), []),
  );
  let priorTimer: ReturnType<typeof setTimeout> | null = null;
  /** Candles read for these lines alone, apart from the chart's own: one read of a kind for a stock and its source. */
  type PriorAsked = { state: "reading" | "failed" | "read"; day: string; at: number; wait: number; why: string };
  let priorExtra: { of: string; asked: Partial<Record<PriorMore, PriorAsked>>; days?: Omit<PriorRead, "to"> & { at: number }; daily?: { bars: PBar[]; at: number } } = { of: "", asked: {} };
  /** The days before are being read for the chart itself: what these lines need may come with them. */
  let filling = 0;
  const haltLines = chartHaltLines(box, () => symbol, (marks) => haltLayer.set(marks));
  const clearBox = (...kids: Parameters<typeof clear>[1][]) => clear(box, ...kids, halt.el);
  const read = h("div", { class: "cv-read" });
  const indStrip = h("div", { class: "cv-ind-strip", hidden: true });
  // What the bars are lies behind a small mark; a view that could not be read is said beside it.
  const count = h("span", {});
  const barNotes = h("span", {});
  const notesBtn = h("button", { type: "button", class: "mini cv-notes-btn", title: "About these bars", "aria-expanded": "false", hidden: true, onclick: () => openNotes(!countEl.classList.contains("open")) }) as HTMLButtonElement;
  const legend = h("span", { class: "cv-legend small" });
  const settingsLine = h("div", { class: "cv-settings-note", hidden: true });
  const notes = h("div", { class: "cv-notes" }, barNotes, legend, settingsLine);
  const countEl = h("span", { class: "cv-count dim small" }, count, notesBtn, notes);
  const openNotes = (on: boolean) => {
    countEl.classList.toggle("open", on);
    notesBtn.setAttribute("aria-expanded", String(on));
  };
  const sayBars = (words = "") => {
    clear(barNotes);
    notesBtn.hidden = true;
    clear(notesBtn);
    clear(count, words);
  };
  const rangeBtns = new Map<Range, HTMLButtonElement>();
  const ranges = h(
    "div",
    { class: "seg cv-ranges", role: "group", "aria-label": "Chart range" },
    ...RANGES.map((r) => {
      const b = h("button", { type: "button", "aria-pressed": String(r === range), onclick: () => void pickRange(r) }, r) as HTMLButtonElement;
      rangeBtns.set(r, b);
      return b;
    }),
  );
  const sizeLabel = () => customTf ?? size;
  /** In the line under the candles; the other sizes open from the "▾" after them. */
  const ROW_TFS = ["1m", "5m", "15m", "1h", "1D"];
  const MORE_TFS = ["1s", "5s", "15s", "30s", "4h", "1W"];
  const customTfInp = h("input", {
    type: "text",
    class: "cv-tf-in",
    placeholder: "90m",
    value: customTf ?? "",
    "aria-label": "Custom bar length",
    title: "Custom timeframe (e.g. 2s, 10s, 30s, 2m, 45m, 90m, 2h, 3D)",
    onkeydown: (e: Event) => {
      const ke = e as KeyboardEvent;
      ke.stopPropagation();
      if (ke.key === "Enter") {
        ke.preventDefault();
        void pickCustomTf(customTfInp.value);
      }
    },
    onchange: () => {
      if (customTfInp.value.trim()) void pickCustomTf(customTfInp.value);
    },
  }) as HTMLInputElement;
  const quickTfBtns = new Map<string, HTMLButtonElement>();
  const quickTf = (tf: string) => {
    const b = h(
      "button",
      {
        type: "button",
        class: "mini cv-tf-q",
        "aria-pressed": String((!customTf && size === tf) || customTf === tf),
        onclick: () => (sizeMenu.close(), void pickQuickTf(tf)),
      },
      tf,
    ) as HTMLButtonElement;
    quickTfBtns.set(tf, b);
    return b;
  };
  const sizeMenu = menu(
    "▾",
    [h("div", { class: "cv-menu-row" }, ...MORE_TFS.map(quickTf), customTfInp)],
    () => (Object.keys(SIZE_NAME) as Size[]).filter((s) => canShow({ range, size: s })).map((s) => [s, SIZE_NAME[s]]),
    (k) => (!customTf || madeHours()) && k === sizeNow(),
    (k) => void pickQuickTf(k),
  );
  sizeMenu.btn.title = "Other candle sizes";
  const quickTfStrip = h("div", { class: "cv-tf-strip", role: "group", "aria-label": "Candle size" }, ...ROW_TFS.map(quickTf), sizeMenu.el);
  const typeMenu = menu("", [], () => TYPES, (k) => k === type, (k) => pickType(k as ChartType));
  const paintType = () => clear(typeMenu.btn, "Candles", h("span", { class: "dim" }, type === "candles" ? "▸" : `${typeName()} ▸`));
  paintType();
  const qtAddon = createQtChartAddon(
    () => {
      if (chart) build(false);
      else paintIndStrip();
    },
    {
      items: INDS,
      isOn: (k) => inds.has(k as Ind),
      toggle: (k) => toggle(k as Ind),
      keywords: IND_KEYWORDS,
      categories: IND_CATEGORIES,
      wide: { name: "Volume candles", isOn: () => type === "volcandles", toggle: () => pickType(type === "volcandles" ? "candles" : "volcandles") },
      volumeMode: () => effectiveVolumePlacement(),
      toggleVolumeMode: () => {
        const cur = effectiveVolumePlacement();
        const next: VolumePlacement = cur === "overlaid" ? "separate_pane" : "overlaid";
        const nextDisp = { ...(overrides?.display ?? {}), volumePlacement: next };
        setOverrides({ ...(overrides ?? {}), display: nextDisp });
      },
    },
    () => paintIndStrip(),
  );
  const indMenu = qtAddon.indMenu;
  if (!opts.tile) {
    // What is on the chart, with its Hide buttons, stands at the head of the list.
    const head = indMenu.el.querySelector(".qt-modal-head")!;
    head.firstElementChild!.after(hint(IND_HELP, "the indicators"));
    head.after(indStrip);
  }
  const extBtn = h("button", { type: "button", class: "mini cv-ext", "aria-pressed": String(ext), title: "Pre-market and after-hours bars", onclick: () => toggleExt() }, "Extended hours") as HTMLButtonElement;
  function paintExtBtn() {
    const mode = effectiveSessionHours();
    const is24h = ext && mode === "overnight";
    extBtn.setAttribute("aria-pressed", String(ext));
    if (is24h) extBtn.dataset.on = "24 h";
    else delete extBtn.dataset.on;
    extBtn.title = is24h
      ? "Extended + overnight (24H) bars enabled — click for regular hours only"
      : ext
        ? "Pre-market and after-hours bars enabled — click for regular hours only"
        : "Regular hours only — click to show extended / overnight (24H) bars";
  }
  paintExtBtn();
  const srBtn = h(
    "button",
    {
      type: "button",
      class: "mini cv-sr-btn",
      "aria-pressed": String(srOn),
      title: "Support and resistance zones",
      onclick: () => {
        srOn = !srOn;
        srBtn.setAttribute("aria-pressed", String(srOn));
        save(SR_KEY, srOn);
        paintDisplayLayer();
      },
    },
    "Support lines",
  ) as HTMLButtonElement;
  const showsInd = (k: Ind, name: string) =>
    h(
      "button",
      {
        type: "button",
        class: "mini",
        "data-ind": k,
        "aria-pressed": String(indShown(k)),
        onclick: () => {
          if (!inds.has(k) || !hiddenInds.delete(k)) return toggle(k);
          saveHiddenInds();
          if (chart) build(false);
        },
      },
      name,
    );
  const indFlips = [showsInd("sessions", "Session marks"), showsInd("volume", "Volume")];
  let dialogHandle: ChartSettingsDialogHandle | null = null;
  const gearBtn = h(
    "button",
    {
      type: "button",
      class: "mini cv-gear",
      "aria-label": "Chart settings",
      title: "Chart settings",
      onclick: () => {
        closeMenus();
        dialogHandle = openChartSettingsDialog({
          symbol: () => symbol || "SPY",
          sizeLabel: () => sizeLabel(),
          priceAdjustmentSupported: () => onIbkr() && !isIntra(size),
          effective: () => {
            const eff = effectiveSettings();
            return { ...eff, axis: { ...eff.axis, sessionHours: effectiveSessionHours() } };
          },
          hasOverrides: () => Boolean(overrides && !isEmptyPartialSettings({ ...overrides, ...PRIOR_NONE })),
          applyToThisChart: (next) => setOverrides(next),
          resetThisChart: () => setOverrides(undefined),
          returnFocus: moreMenu.btn,
        });
      },
    },
    "Chart settings",
  ) as HTMLButtonElement;
  const mktBadge = tradingHoursBadge(() => symbol || "", { phase: () => livePhase() });
  const known = () => (!!status && !status.unread) || Boolean(wb?.usable) || Boolean(mm?.usable) || Boolean(al?.usable);
  let pendingJzSpanSec: number | null = null;
  const logBtn = h(
    "button",
    {
      type: "button",
      class: "mini cv-log-btn",
      "aria-pressed": String(effectiveSettings().axis.scaleMode === "logarithmic"),
      title: "Logarithmic price scale",
      onclick: () => {
        const nextMode = effectiveSettings().axis.scaleMode === "logarithmic" ? "linear" : "logarithmic";
        setOverrides({ ...(overrides ?? {}), axis: { ...(overrides?.axis ?? {}), scaleMode: nextMode } });
      },
    },
    "Log scale",
  ) as HTMLButtonElement;
  const snapBtn = h(
    "button",
    {
      type: "button",
      class: "mini cv-snap-btn",
      title: "Download chart image (PNG)",
      onclick: () => {
        if (!chart || typeof (chart as any).takeScreenshot !== "function") return;
        const canvas = (chart as any).takeScreenshot(true) as HTMLCanvasElement;
        const ctx = canvas.getContext?.("2d");
        if (ctx) {
          ctx.font = "600 14px -apple-system, Segoe UI, Roboto, sans-serif";
          ctx.fillStyle = "#e6e6e6";
          ctx.fillText(`${symbol || "CHART"} · ${sizeLabel()}`, 12, 22);
        }
        canvas.toBlob?.((blob) => {
          if (!blob) return;
          const a = document.createElement("a");
          a.href = URL.createObjectURL(blob);
          a.download = `${symbol || "chart"}-${sizeLabel()}.png`;
          a.click();
          setTimeout(() => URL.revokeObjectURL(a.href), 1000);
        });
      },
    },
    "Picture",
  ) as HTMLButtonElement;
  const csvBtn = h(
    "button",
    {
      type: "button",
      class: "mini cv-csv-btn",
      title: "Export chart data (CSV)",
      onclick: () => {
        if (!shown.length) return;
        const rows = ["time,open,high,low,close,volume"];
        for (const b of shown) {
          rows.push(`${b.time},${b.open},${b.high},${b.low},${b.close},${b.volume ?? 0}`);
        }
        const blob = new Blob([rows.join("\n")], { type: "text/csv;charset=utf-8" });
        const a = document.createElement("a");
        a.href = URL.createObjectURL(blob);
        a.download = `${symbol || "chart"}-${sizeLabel()}.csv`;
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 1000);
      },
    },
    "Data file (CSV)",
  ) as HTMLButtonElement;
  const jzRangeBtns = new Map<string, HTMLButtonElement>();
  const jzCustomInp = h("input", {
    type: "text",
    class: "cv-jz-custom",
    placeholder: "Custom",
    "aria-label": "Custom zoom span",
    title: "Any span: 90m, 36h, 10D, 2W, 3M, 1Y. Enter to apply.",
    onkeydown: (e: Event) => {
      const ke = e as KeyboardEvent;
      ke.stopPropagation();
      if (ke.key === "Escape") {
        jzCustomInp.value = "";
        jzCustomInp.blur();
        return;
      }
      if (ke.key !== "Enter") return;
      const text = jzCustomInp.value.trim();
      const span = parseJzSpan(text);
      if (!span) return sayOfView("Write it like 36h, 3D or 2W");
      // So many trading days lie within half as many days more, weekends and a holiday among them.
      const sec = typedDays(`C:${text}`) > 5 ? span * 1.5 : span;
      const autoTf =
        sec <= 2 * 3600 ? "1m" : sec <= 12 * 3600 ? "5m" : sec <= 86400 ? "15m" : sec <= 92 * 86400 ? "1h" : sec <= 183 * 86400 ? "4h" : "1D";
      void applyJzRange(`C:${text}`, sec, autoTf);
      jzCustomInp.blur();
    },
  }) as HTMLInputElement;
  function markJzRange(activeKey: string | null) {
    for (const [k, b] of jzRangeBtns) b.setAttribute("aria-pressed", String(k === activeKey));
    jzCustomInp.classList.toggle("active", Boolean(activeKey?.startsWith("C:")));
    zoomed = activeKey;
    choice = null;
    paintShow();
  }
  /** The zoom picked last, until another view is picked. */
  let zoomed: string | null = null;
  /** Less is loaded than the span picked. */
  let notAll = false;
  const allWords = () => (shown.length ? `, from ${whenWords(shown[0].time, null)}` : "");
  const paintShow = () => showMenu.setLabel(`Show ${zoomed ? spanWords(zoomed) + (zoomed === "ALL" || notAll ? allWords() : "") : RANGE_WORDS[range]} ▾`);
  /** The days typed as a zoom ("10D"): trading days, but for what trades every day. */
  const typedDays = (key: string | null) => (allNight() ? 0 : Number(/^C:(\d+)\s*d$/i.exec(key ?? "")?.[1] ?? 0));
  /** Where the last n days start, and how many of them are not loaded. */
  function daysBack(n: number): { i: number; short: number } {
    let [i, left, day] = [shown.length, n, ""];
    for (; i > 0; i--) {
      const t = shown[i - 1].time;
      const d = typeof t === "number" ? dayOf(t) : String(t);
      if (d !== day && left-- === 0) return { i, short: 0 };
      day = d;
    }
    return { i, short: Math.max(0, left) };
  }

  /** The candles in view, and where the span picked for them starts. */
  interface Seen {
    key: string;
    first: number;
    last: number;
    size: string;
    start: number | null;
  }
  /** A choice of the Show menu that is not drawn yet, with what was in view before it. */
  let choice: { was: Seen | null } | null = null;
  let spanStart: number | null = null;
  function inSight(r = viewAt()): Seen | null {
    if (!r || !shown.length || !isIntra(size)) return null;
    const time = (i: number) => Number(shown[Math.max(0, Math.min(shown.length - 1, i))].time);
    // The library gives a place back a hair off.
    return { key: zoomed ?? range, first: time(Math.ceil(r.from - 0.01)), last: time(Math.floor(r.to + 0.01)), size: sizeLabel(), start: spanStart };
  }
  /** Why another span shows the same candles; nothing when it does not. */
  function sameWords(was: Seen, now: Seen): string {
    if (was.key === now.key || was.size !== now.size || was.first !== now.first || was.last !== now.last) return "";
    const starts = [was.start, now.start].filter((t): t is number => t !== null);
    const open = Math.floor(now.first / 86400) * 86400 + 9.5 * 3600;
    // Without extended hours their trades are not known here.
    const from = Math.max(Math.min(...starts), ext || allNight() ? -Infinity : open);
    const held = Number(intra.get(size)?.bars[0]?.time);
    return starts.length && from < now.first && dayOf(held) <= dayOf(from)
      ? `Same candles: no trades between ${whenWords(from, now.last)} and ${whenWords(now.first, now.last)}`
      : `Same candles: nothing before ${whenWords(now.first, now.last)} is loaded`;
  }
  /** Lays a picked view out from candle `i` on. `start`: where its span starts; `short`: less is loaded than was asked for. */
  function lay(i: number, to: number, start: number | null = null, short = false) {
    // Half a candle at the edge would be of the time before.
    const view = { from: i || -0.5, to };
    goTo(view);
    spanStart = start;
    notAll = short;
    paintShow();
    if (!choice) return;
    const [was, now] = [choice.was, inSight(view)];
    choice = null;
    const first = whenWords(shown[i].time, null);
    sayOfView((was && now && sameWords(was, now)) || (short ? `Nothing before ${first} is loaded` : opts.tile && zoomed === "ALL" ? `All that is loaded, from ${first}` : ""));
  }

  /** Said of a choice for some seconds, in the line under the candles. */
  let said = "";
  let saidTimer: ReturnType<typeof setTimeout> | undefined;
  function sayOfView(words: string) {
    clearTimeout(saidTimer);
    said = words;
    if (words) saidTimer = setTimeout(() => sayOfView(""), SAID_MS);
    if (chart) paintCount();
  }
  function applyJzSpanZoom(sec: number) {
    if (!chart || !shown.length) return;
    const n = shown.length;
    if (!Number.isFinite(sec)) return lay(0, n + 2);
    const days = isIntra(size) || size === "1D" ? typedDays(zoomed) : 0;
    let { i, short } = daysBack(days);
    let start: number | null = null;
    if (!days) {
      const utcs = shown.map((b) => barTimeToUtc(b));
      const lastUtc = utcs[n - 1];
      if (!Number.isFinite(lastUtc)) return;
      i = 0;
      while (i < n - 1 && utcs[i] <= lastUtc - sec) i++;
      short = i === 0 && sec > 86400 ? 1 : 0;
      if (isIntra(size)) start = Number(shown[n - 1].time) - sec;
    }
    const pad = Math.max(2, Math.round((n - i) * 0.04));
    lay(i, Math.max(n - 1 + pad, i - 0.5 + fits()), start, short > 0);
  }
  /** The candles shown are longer than this. */
  const longerThan = (tf: string) => (parseCustomTf(sizeLabel())?.seconds ?? 0) > (parseCustomTf(tf)?.seconds ?? Infinity);
  /** The shortest view past the one-day one that holds this long, in candles of this length or the next ones up. */
  const viewHolding = (sec: number, tf: string) =>
    RANGES.slice(RANGES.indexOf(sec <= 5 * 86400 ? "5D" : sec <= 31 * 86400 ? "1M" : sec <= 92 * 86400 ? "3M" : sec <= 183 * 86400 ? "6M" : sec <= 366 * 86400 ? "1Y" : sec <= 5 * 366 * 86400 ? "5Y" : "10Y"))
      .filter((r) => r !== "YTD")
      .flatMap((r) => [tf as Size, "1h", "4h", "1D"].map((s) => ({ range: r, size: s }) as View))
      .find(canShow);
  function applyJzRange(key: string, sec: number, wantTf: string | null) {
    const was = inSight();
    markJzRange(key);
    choice = { was };
    pendingJzSpanSec = sec;
    const days = typedDays(key);
    const lastUtc = shown.length ? barTimeToUtc(shown[shown.length - 1]) : NaN;
    // The one-day view leaves out what this zoom reaches back to.
    const past =
      range !== "1D" ? shown.length > 0 && barTimeToUtc(shown[0]) > lastUtc - sec : days ? days > 1 : sec > 86400 || (lead.length > 0 && lastUtc - barTimeToUtc(lead[lead.length - 1]) < sec);
    const far = wantTf && past ? viewHolding(sec, wantTf) : undefined;
    if (far) {
      customTf = null;
      stopBackfillTimer();
      setView(far);
      void pick(range, size);
      return;
    }
    if (wantTf && sec <= 86400 && (!isIntra(size) || (longerThan(wantTf) && RANGES.some((r) => (sizesOf(r) as string[]).includes(wantTf))))) {
      void pickQuickTf(wantTf, true);
      return;
    }
    if (wantTf && Number.isFinite(sec) && sec > 92 * 86400 && isIntra(size)) {
      void pickQuickTf(wantTf, true);
      return;
    }
    applyJzSpanZoom(sec);
    pendingJzSpanSec = null;
  }
  const jzRangeStrip = h(
    "div",
    { class: "seg cv-jz-ranges", role: "group", "aria-label": "Quick zoom range" },
    ...JZ_RANGE_PRESETS.map(([label, sec, tf]) => {
      const b = h(
        "button",
        {
          type: "button",
          class: "mini",
          "aria-pressed": "false",
          title: label === "ALL" ? "Show all loaded bars" : `Zoom to last ${label}`,
          onclick: () => applyJzRange(label, sec, tf),
        },
        label,
      ) as HTMLButtonElement;
      jzRangeBtns.set(label, b);
      return b;
    }),
    jzCustomInp,
  );
  const showMenu = menu("", opts.tile ? [] : [h("div", { class: "cv-menu-row" }, h("span", { class: "dim" }, "Show"), ranges), h("div", { class: "cv-menu-row" }, h("span", { class: "dim" }, "Zoom to"), jzRangeStrip)]);
  if (START_VIEW.range === "1D" && START_VIEW.size === "1m" && start.range === "1D" && start.size === "1m") {
    zoomed = START_SPAN.key;
    pendingJzSpanSec = START_SPAN.sec;
    jzRangeBtns.get(START_SPAN.key)?.setAttribute("aria-pressed", "true");
  }
  paintShow();
  // The tools stand at the left once opened, also after a reload, until they are closed here again.
  let tools = opts.tile === true || load(TOOLS_KEY, (v): v is boolean => typeof v === "boolean", false);
  const drawBtn = h("button", {
    type: "button",
    class: "mini cv-draw",
    title: "Drawing tools",
    onclick: () => {
      tools = !tools;
      save(TOOLS_KEY, tools);
      if (!tools) undraw?.rest();
      paintTools();
    },
  }, "Draw ▾");
  function paintTools() {
    el.classList.toggle("no-tools", !tools);
    drawBtn.setAttribute("aria-expanded", String(tools));
    onChartBoxResized();
  }
  const priorOff = h("button", { type: "button", role: "menuitemcheckbox", "data-prior": "off", onclick: () => (pickPrior(null), priorMenu.close()) }, "Off");
  const priorBtns = PRIOR_KEYS.map((k) => {
    const says = h("span", { class: "dim" });
    return { k, says, btn: h("button", { type: "button", role: "menuitemcheckbox", "data-prior": k, onclick: () => pickPrior(k) }, h("span", {}, PRIOR[k].menu), says) as HTMLButtonElement };
  });
  const priorMenu = menu(opts.tile ? "Prior ▾" : "Prior high/low ▾", [h("div", { class: "cv-prior", role: "group", "aria-label": "Prior high/low" }, priorOff, ...priorBtns.map((x) => x.btn))], () => (paintPriorMenu(), []));
  priorMenu.el.classList.add("cv-prior-menu");
  priorMenu.btn.title =
    "Prior high/low draws two flat dashed lines, at the high and the low of the last finished minute, hour, day, week or month before the running one, all hours counted (week and month are regular hours, as in daily candles). The indicator Previous Day High/Low draws every day's own, and Support lines shade zones where the price turned: both stay as they are.";
  const column = (name: string, ...kids: Node[]) => h("div", { class: "cv-more-col", role: "group", "aria-label": name }, h("h3", {}, name), ...kids);
  const beside = column("Beside it", qtAddon.cmpBtn, qtAddon.dockBtn);
  const keepCol = column("Keep");
  let recording = false;
  let hearRecording: (on: boolean, saved?: Promise<void>) => void = () => {};
  const moreMenu = menu("⋯", [h("div", { class: "cv-more" }, column("Look", typeMenu.el, priorMenu.el, extBtn, logBtn, srBtn, ...indFlips), beside, keepCol)]);
  moreMenu.btn.setAttribute("aria-label", "Chart: more");
  // What turns something on or off leaves the list open; what opens or does something closes it, before it opens its own.
  moreMenu.list.addEventListener("click", (e) => {
    const hit = (e.target as Element).closest("button, a");
    if (hit && !hit.matches("[aria-pressed]:not(.wp-max, .cv-qt-dock), .cv-more .cmenu *, .disabled")) moreMenu.close();
  }, true);
  const oddWords = new Map<string, string>();
  const sayMore = (about: string, word: string) => {
    if (word) oddWords.set(about, word);
    else oddWords.delete(about);
    moreMenu.setLabel(["⋯", ...oddWords.values()].join(" "));
  };
  const menus = h("div", { class: "chart-menus" }, quickTfStrip, showMenu.el, indMenu.el, drawBtn, draw.btn, moreMenu.el);
  const closeMenus = () => {
    for (const m of [sizeMenu, showMenu, typeMenu, priorMenu, moreMenu, indMenu, srcMenu, figures]) m.close();
  };
  /** In the line of buttons where there is room, else behind the "⋯". */
  const placePrior = (wide: boolean) => {
    if (opts.tile || wide === (priorMenu.el.parentNode === menus)) return;
    priorMenu.close();
    if (wide) moreMenu.el.before(priorMenu.el);
    else typeMenu.el.after(priorMenu.el);
  };
  const {
    stopRecording,
    recordQuote,
    setEnabled: setCaptureEnabled,
    onSymbolChange: resetCaptureStatus,
    toggleRecording,
    said: recordingSaid,
  } = captureControls(keepCol, () => replayView, menus, (on, saved) => {
    recording = on;
    hearRecording(on, saved);
    sayMore("recording", on ? "Recording" : "");
    moreMenu.btn.classList.toggle("recording", on);
  });
  keepCol.append(snapBtn, csvBtn, gearBtn);
  function noteQuoteAt(feed: Source, q: any, now = freshNowMs(), validatedNow?: number) {
    if (!q) return;
    if (validatedNow === undefined) {
      const m = chartClock.mono();
      const d = chartClock.now();
      if (!clockValidatedForCapture(m, d)) return;
      now = freshNowAt(m);
    } else {
      now = validatedNow;
    }
    const qSym = typeof q.symbol === "string" && q.symbol ? q.symbol : symbol;
    if (!qSym || (symbol && q.symbol && q.symbol !== symbol)) return;
    const tr = quoteTrade(q, size, ext, effectiveSessionHours(), session);
    if (tr && Number.isFinite(tr.at) && tr.at <= now) {
      const k = `${feed}:${qSym}`;
      const prev = lastQuoteByFeed.get(k);
      const nextAt = Math.max(prev?.at ?? -Infinity, tr.at);
      lastQuoteByFeed.set(k, { at: nextAt, provisional: false });
      if (feed === source && qSym === symbol) {
        lastQuoteAt = nextAt;
        replayView.lastQuoteAt = nextAt;
      }
    }
  }
  function onMmQuote(sym: string, last: number, trade_time?: number, reply?: Reply) {
    if (reply) noteFreshClock(reply);
    const atMs = typeof trade_time === "number" && Number.isFinite(trade_time) ? trade_time : Date.now();
    const q = { symbol: sym, last, regular_last: last, trade_time: atMs, regular_time: atMs, regular_trade_time: atMs };
    const now = freshNowMs();
    recordQuote(q, "moomoo");
    if (sym === symbol && onMoomoo()) {
      noteQuoteAt("moomoo", q, now);
      lastQuote = q;
      priceQuote = { q, at: Date.now(), age: ageOf({ trade_time }) };
      applyQuote(q);
      syncCountdownTimer();
      paintCountdown();
      priceHeard?.();
    }
  }
  // The source's name, and one or two words beside it only while something is wrong. A press says all of it and has the other sources.
  const line = h("div", { class: "cv-src-line", hidden: true });
  const axisNoteEl = h("div", { class: "cv-axis-note", hidden: true });
  const quoteLine = h("div", { class: "cv-quote-line dim", hidden: true });
  const about = h("div", { class: "cv-src-about dim" });
  const srcMenu = menu(
    "",
    [line, axisNoteEl, quoteLine, about, ...(opts.tile ? [] : [notes, mktBadge.el])],
    () => (opts.tile || !known() ? [] : (["schwab", "alpaca", "webull", "moomoo", "ibkr"] as Source[]).map((s) => [s, SOURCE_NAME[s]])),
    (k) => k === source,
    (k) => void pickSource(k as Source),
  );
  srcMenu.btn.className = "mini cv-src-name";
  srcMenu.btn.title = "About this source";
  srcMenu.list.classList.add("cv-src-says");
  const srcMark = h("button", { type: "button", class: "mini cv-src-mark", hidden: true, onclick: () => srcMenu.set(srcMenu.list.hidden) });
  const mark = h("span", { class: "cv-src small" }, srcMenu.btn, srcMark);
  /** Beside the last price while it is old. */
  const oldPrice = h("span", { class: "qh-old" });
  const qhHost = h("div", {
    class: "qh-host",
    hidden: true,
    title: "Every figure",
    onclick: (e: Event) => {
      if (!(e.target as Element).closest("button")) qhHost.classList.toggle("open");
    },
  });
  // Every other figure of the day, from the close in the line of figures. A tile has them in a row of their own.
  const dayVolume = h("div", { class: "cv-day-volume" });
  opts.dayLine?.append(qhHost);
  const figures = menu("", opts.tile ? [] : [opts.dayLine ? null : qhHost, dayVolume].filter((x) => x !== null));
  figures.btn.title = "Every figure";
  figures.btn.classList.add("cv-figures");
  // Lies over the chart's top left corner, see-through to the mouse.
  const over = h("div", { class: "cv-over" }, read, opts.tile ? indStrip : null);
  // The phone has no foot under its chart: there the mark stands on the chart's own first line.
  if (document.documentElement.classList.contains("phone")) {
    srcMenu.at = srcMark;
    over.append(srcMark);
  }
  if (!opts.tile) clear(countEl, count, mark, srcMenu.list);
  const el = h(
    "div",
    { class: "cv" },
    opts.tile ? qhHost : null,
    mmBox.el,
    h("div", { class: "cv-body" }, draw.tools, box, over, draw.info),
    h("div", { class: "cv-foot" }, ...(opts.tile ? [ranges, jzRangeStrip, priorMenu.el, draw.btn, mark, countEl, mktBadge.el] : [menus, countEl])),
    qtAddon.dockEl,
    opts.tile ? srcMenu.list : null,
  );
  el.classList.toggle("no-tools", !tools);
  drawBtn.setAttribute("aria-expanded", String(tools));
  el.addEventListener("pointerdown", () => {
    activeChart = viewHandle;
  });

  function paintSettingsNote() {
    const msg = getChartSettingsServerMessage();
    settingsLine.hidden = !msg;
    clear(settingsLine, msg ?? "");
    if (msg) say("chart.settings-server", msg);
  }
  paintSettingsNote();

  const onDoc = (e: Event) => {
    const tgt = e.target as Element | null;
    if (!e.composedPath().some((n) => (n as Element).matches?.(".cmenu, .cv-menu, .cv-src, .cv-src-mark"))) closeMenus();
    if (!tgt?.closest?.(".draw-tools")) draw.tools.classList.remove("all");
    if (!tgt || !countEl.contains(tgt)) openNotes(false);
    if (!tgt || !qhHost.contains(tgt)) qhHost.classList.remove("open");
    if (!tgt || !indStrip.contains(tgt)) indStrip.classList.remove("open");
    if (openNewsBarIdx !== null && !tgt?.closest?.(".cv-news-pin, .cv-news-pop")) {
      openNewsBarIdx = null;
      paintDisplayLayer();
    }
  };
  const onNewsEsc = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      openNotes(false);
      const m = [typeMenu, sizeMenu, showMenu, moreMenu, srcMenu, figures].find((x) => !x.list.hidden);
      if (m?.list.contains(document.activeElement)) m.btn.focus();
      m?.close();
    }
    if (e.key === "Escape" && openNewsBarIdx !== null) {
      openNewsBarIdx = null;
      paintDisplayLayer();
    }
  };
  document.addEventListener("keydown", onNewsEsc);
  sharers.set(me, el);
  let inView = true;
  let paused = false;
  const away = () => paused || (!opts.unseen && (document.hidden || !inView));
  const seen =
    typeof IntersectionObserver === "undefined"
      ? null
      : new IntersectionObserver((es) => {
          const was = inView;
          inView = es.some((e) => e.isIntersecting);
          if (inView !== was) {
            if (inView) onVisible();
            else {
              stopCountdownTimer();
              stopPassiveRefresh();
            }
          }
        });
  seen?.observe(el);
  const onVisible = () => {
    if (away()) {
      stopCountdownTimer();
      stopPassiveRefresh();
      stopBackfillTimer();
      return;
    }
    if (clockDisagreesAt()) void syncClock(true);
    if (chart) readPassiveNow();
    if (chart) drawPrior();
    paintLine();
    syncCountdownTimer();
    paintCountdown();
    if (chart) startQuotes();
    if (chart && isSecondTf(customTf) && (onWebull() || onMoomoo())) scheduleSecondBackfillRefresh(token);
  };
  document.addEventListener("visibilitychange", onVisible);

  function sizesOf(r: Range): Size[] {
    return onIbkr() ? PLAN[r].sizes : schwabSizes(r, offers());
  }
  function wideRead(s: Size): { size: string; span: string } | null {
    if (onIbkr()) return probed(s, "5 D") ? readOf("5D", s) : null;
    return schwabRead("5D", s, offers());
  }
  /** The one-day view's made hours are read over five days where they can be: one day has too few for an average. */
  function readFor(r: Range, s: Size): { size: string; span: string } | null {
    const want = onIbkr() ? readOf(r, s) : schwabRead(r, s, offers());
    return want && r === "1D" && madeHours() ? (wideRead(s) ?? want) : want;
  }
  /** The span of the view itself, for symbols compared with it. */
  const spanShown = () => (range === "1D" && madeHours() ? "1 D" : readFor(range, size)?.span);
  function openOf(r: Range): Size | null {
    return onIbkr() ? PLAN[r].open : schwabOpen(r, offers());
  }
  function urlOf(want: { size: string; span: string }): string {
    return onIbkr() ? barsUrl(symbol, want, inds) : `${barsUrl(symbol, want, inds)}&source=${source}${ext && isIntra(want.size as Size) ? "&ext=1" : ""}`;
  }
  /** What is read for bars of this length in a range: the size itself, or for whole hours the largest one that makes them. */
  function baseIn(r: Range, tf: string): Size | null {
    const sizes = sizesOf(r);
    if (sizes.includes(tf as Size)) return tf as Size;
    const p = parseCustomTf(tf);
    if (!p || (p.unit !== "h" && p.unit !== "m") || p.seconds % 3600 !== 0) return null;
    const parts = HOUR_PARTS.filter((s) => sizes.includes(s));
    return (r === "1D" ? parts.find((s) => wideRead(s)) : undefined) ?? parts[0] ?? null;
  }
  const canShow = (v: View | null): v is View =>
    !!v && RANGES.includes(v.range) && (HOURS.includes(v.size) ? baseIn(v.range, v.size) !== null : sizesOf(v.range).includes(v.size));
  function dailyView(): View {
    const r = sizesOf("1Y").length ? "1Y" : RANGES.find((x) => sizesOf(x).length > 0)!;
    return { range: r, size: openOf(r)! };
  }
  /** The candles asked for, over another span where this source has them only there. */
  const sameSize = (): View | null => {
    const r = given.range && given.size && PLAN[start.range].sizes.includes(start.size) ? rangesFor(start.size).find((x) => canShow({ range: x, size: start.size })) : undefined;
    return r ? { range: r, size: start.size } : null;
  };
  const viewNow = (): View => [views[source], start, sameSize(), START_VIEW].find(canShow) ?? dailyView();
  const atStart = () => range === START_VIEW.range && sizeNow() === START_VIEW.size;
  /** A typed length (90m, 10s) stays over the view; made hours are part of it. */
  function setView(v: View) {
    range = v.range;
    size = baseIn(v.range, v.size) ?? v.size;
    if (customTf === null || madeHours()) customTf = size === v.size ? null : v.size;
  }
  document.addEventListener("click", onDoc);
  const leave = setInterval(() => {
    if (typeof document === "undefined") return clearInterval(leave);
    if (started && !el.isConnected) dispose();
  }, 1000);

  function typeName() {
    return TYPES.find(([t]) => t === type)?.[1] ?? "";
  }

  function enable(on: boolean) {
    setCaptureEnabled(on);
    for (const b of [sizeMenu.btn, ...quickTfBtns.values(), customTfInp, typeMenu.btn, indMenu.btn, srBtn, ...indFlips, ...rangeBtns.values()]) (b as HTMLButtonElement).disabled = !on;
    if (on && !onIbkr())
      for (const [r, b] of rangeBtns) {
        b.disabled = schwabSizes(r, offers()).length === 0;
        b.title = b.disabled ? (onWebull() ? "Not offered on Webull" : onMoomoo() ? "Not offered on Moomoo" : onAlpaca() ? "Not offered on Alpaca" : "Not offered on Schwab yet: the guide's probe (station schwab-probe) opens it") : "";
      }
    else for (const b of rangeBtns.values()) b.title = "";
    extBtn.hidden = !known() || onIbkr() || (onSchwab() && status?.ext !== true);
  }

  async function restatus() {
    if (gone() || !status || !started || away()) return;
    observeClock();
    const r = await get("/api/schwab/chart");
    if (gone()) return;
    noteFreshClock(r);
    const err = errorOf(r);
    const s: SchwabStatus = err
      ? { signed_in: false, offers: [], ext: false, offers_src: "", safe: false, phase: "closed", unread: String(err) }
      : (r.data as SchwabStatus);
    if (s.unread && !status.unread) return;
    const prevPhase = phase;
    if (typeof s.phase === "string") phase = s.phase;
    if (s.session) session = s.session;
    if (typeof s.stream_connected === "boolean") schwabStreamConnected = s.stream_connected;
    const key = (x: SchwabStatus) => JSON.stringify([x.signed_in, x.offers, x.ext, x.unread ?? null]);
    const changed = key(s) !== key(status);
    status = s;
    let extAutoFlipped = false;
    if (
      !explicitExtGiven &&
      !hasSavedExtPref() &&
      overrides?.axis?.sessionHours === undefined &&
      outsideRegularPhase(phase) &&
      !ext &&
      supportsExt()
    ) {
      ext = true;
      extAutoFlipped = true;
      syncReplaySessionHours();
    }
    paintExtBtn();
    if (!changed && !extAutoFlipped) {
      if (phase !== prevPhase) paintAxisNote();
      paintMark();
      return;
    }
    if (!supportsExt()) {
      ext = false;
      paintExtBtn();
      syncReplaySessionHours();
    }
    if (fallen && fallen.url === null) fallen = null;
    const want = wanted(s);
    if ((onSchwab() || want !== source) && symbol) void show(symbol, true);
    else if (extAutoFlipped && symbol && isIntra(size)) void pick(range, size, false);
    else {
      enable(Boolean(chart));
      if (chart) startQuotes();
    }
  }

  const quietNow = () => clock.all().some((t) => gatewayQuiet(new Date(t), status?.session ?? session));
  let statusTimer: ReturnType<typeof setInterval> | null = setInterval(() => void restatus(), STATUS_MS);

  function onCross(p: MouseEventParams<Time>) {
    if (p.point && typeof p.logical === "number" && shown.length > 0) {
      hover = Math.max(0, Math.min(shown.length - 1, Math.round(p.logical)));
      hoverPoint = { x: p.point.x, y: p.point.y };
    } else {
      hover = null;
      hoverPoint = null;
    }
    paintRead();
  }

  function stopTimer() {
    if (timer !== null) clearInterval(timer);
    timer = null;
  }

  function setTimer() {
    stopTimer();
    if (isIntra(size))
      timer = setInterval(() => {
        paintLine();
        void tick();
      }, MINUTE_MS);
  }

  function stopBackfillTimer() {
    if (backfillTimer !== null) clearTimeout(backfillTimer);
    backfillTimer = null;
  }

  function stopQuotes() {
    stopBackfillTimer();
    qLoop++;
    if (qTimer !== null) clearTimeout(qTimer);
    qTimer = null;
    if (liveSse) {
      liveSse.close();
      liveSse = null;
    }
    priceQuote = null;
    if (ageTimer !== null) clearInterval(ageTimer);
    ageTimer = null;
  }
  function ageQuote() {
    if (ageTimer === null) ageTimer = setInterval(() => {
      if (document.hidden) return;
      if (gone() || !el.isConnected || !priceQuote) return;
      priceHeard?.();
      paintSource();
    }, 1000);
  }

  function stopCountdownTimer() {
    if (countdownTimer !== null) clearInterval(countdownTimer);
    countdownTimer = null;
  }

  function inActiveSessionForCountdown(nowMs: number): boolean {
    const curSess = session ?? intra.get(size)?.session ?? status?.session;
    if (inRegular(nowMs, curSess)) return true;
    const sessMode = effectiveSessionHours();
    if (sessMode === "regular") return false;
    const n = nyParts(new Date(nowMs));
    const todayKnown = Boolean(curSess && curSess.day === n.date);
    const tradingDay = todayKnown ? curSess!.trading : n.dow >= 1 && n.dow <= 5;
    if (tradingDay && n.hm >= "04:00" && n.hm < "20:00") return true;
    if (sessMode === "overnight") {
      if (n.dow >= 0 && n.dow <= 4 && n.hm >= "20:00") return true;
      if (tradingDay && n.dow >= 1 && n.dow <= 5 && n.hm < "04:00") return true;
    }
    return false;
  }

  function formatCountdownSeconds(remSec: number, barSec: number): string {
    const s = Math.max(0, Math.floor(remSec));
    if (barSec >= 3600) {
      const hh = Math.floor(s / 3600);
      const mm = Math.floor((s % 3600) / 60);
      const ss = s % 60;
      return `${String(hh).padStart(2, "0")}:${String(mm).padStart(2, "0")}:${String(ss).padStart(2, "0")}`;
    }
    const mm = Math.floor(s / 60);
    const ss = s % 60;
    return `${String(mm).padStart(2, "0")}:${String(ss).padStart(2, "0")}`;
  }

  function paintCountdown() {
    const eff = effectiveSettings();
    if (!chart || !main || !shown.length || !isIntra(size) || !eff.axis.barCloseCountdown) {
      countdownEl.hidden = true;
      clear(countdownEl);
      return;
    }
    if (away()) return;
    const nowMs = clock.now();
    if (!inActiveSessionForCountdown(nowMs)) {
      stopCountdownTimer();
      countdownEl.hidden = true;
      clear(countdownEl);
      return;
    }
    const secTf = parseCustomTf(customTf ?? "");
    const barSec = secTf?.unit === "s" ? secTf.seconds : SIZE_SECS[sizeNow() as IntraSize];
    const wall = nyWall(nowMs);
    const lastBar = shown[shown.length - 1] as IBar;
    const curStart = secTf?.unit === "s" ? Math.floor(wall / barSec) * barSec : barStartFrom(wall, sizeNow() as IntraSize, lastBar.time);
    const remSec = Math.max(0, Math.min(barSec, curStart + barSec - wall));
    const { height } = paneMetrics();
    const yRaw = main.priceToCoordinate(lastBar.close);
    const top = Math.max(2, Math.min(height - 20, Math.round((typeof yRaw === "number" && Number.isFinite(yRaw) ? yRaw : height / 2) - 9)));
    countdownEl.style.right = "4px";
    countdownEl.style.top = `${top}px`;
    countdownEl.hidden = false;
    countdownEl.textContent = `${priceWords(lastBar.close)} · ${formatCountdownSeconds(remSec, barSec)}`;
  }

  function syncCountdownTimer() {
    const eff = effectiveSettings();
    const want = Boolean(chart && main && shown.length && isIntra(size) && eff.axis.barCloseCountdown && !away() && !gone() && inActiveSessionForCountdown(clock.now()));
    if (!want) {
      stopCountdownTimer();
      return;
    }
    if (countdownTimer === null) {
      countdownTimer = setInterval(() => {
        if (gone() || !el.isConnected) return stopCountdownTimer();
        if (document.hidden) return;
        paintCountdown();
      }, 1000);
    }
  }

  let axisMark = "";
  function paintAxisNote() {
    axisMark = "";
    if (!chart) {
      axisNoteEl.hidden = true;
      axisNoteEl.title = "";
      clear(axisNoteEl);
      return;
    }
    let msg = "";
    let tip = "";
    if (isIntra(size) && effectiveSessionHours() === "overnight") {
      const rawBars = intra.get(size)?.bars ?? [];
      if (rawBars.length > 0 && !rawBars.some((b) => classifyBarSess(b) === "night")) {
        if (onSchwab()) {
          msg = "Overnight bars unavailable from Schwab";
          tip = "Schwab historical bars stop at 20:00 ET; live EXTO quotes build forward while open on eligible symbols. Switch source to Webull for overnight bars.";
        } else if (onAlpaca()) {
          const feedLabel = (alpacaFeed || al?.feed || "iex").toLowerCase();
          msg =
            feedLabel === "iex"
              ? "Overnight bars unavailable from Alpaca (IEX stops at 20:00 ET — switch to Webull or Schwab)"
              : "Overnight bars unavailable from Alpaca";
        } else if (onWebull()) {
          msg = "Overnight bars unavailable from Webull (requires Webull Night Trading quotes API subscription)";
        } else if (onMoomoo()) {
          msg = "Overnight bars unavailable from Moomoo (stops at 20:00 ET — switch to Webull or Schwab)";
        } else {
          msg = "Overnight bars unavailable from IBKR";
        }
      }
    } else if (onIbkr() && !isIntra(size) && effectiveSettings().axis.priceAdjustment === "dividend_adjusted" && dayHeld && !dayHeld.adjusted) {
      msg = "Controlled by data source: IBKR sent as-traded daily bars.";
      axisMark = "as traded";
      say("chart.as-traded", msg);
    }
    if (msg && !axisMark) {
      axisMark = "no overnight";
      say("chart.no-overnight", msg);
    }
    axisNoteEl.hidden = !msg;
    axisNoteEl.title = tip;
    clear(axisNoteEl, msg);
    paintSource();
  }

  function clearAxisReferenceLines() {
    if (main && axisPriceLines.length > 0) {
      for (const pl of axisPriceLines) {
        if (pl) (main as any).removePriceLine?.(pl);
      }
    }
    axisPriceLines = [];
  }

  function syncAxisReferenceLines() {
    clearAxisReferenceLines();
    if (!chart || !main || !shown.length) return;
    const eff = effectiveSettings();
    const wantBidAsk = eff.axis.bidAskLines;
    const wantOpenClose = eff.axis.openPrevCloseLines;
    if (!wantBidAsk && !wantOpenClose) return;
    const pal = paletteOf();
    const q = lastQuote ?? (staticQuote && (!staticQuote.symbol || staticQuote.symbol === symbol) ? staticQuote : null);
    const addRefLine = (priceVal: number, color: string, title: string) => {
      const pl = main!.createPriceLine({
        price: priceVal,
        color,
        lineStyle: LineStyle.Dotted,
        lineWidth: 1,
        axisLabelVisible: true,
        title,
      });
      if (pl) axisPriceLines.push(pl);
    };
    if (wantBidAsk) {
      const bid = pos(q?.bid);
      const ask = pos(q?.ask);
      if (bid !== null) addRefLine(bid, pal.up, "BID");
      if (ask !== null) addRefLine(ask, pal.down, "ASK");
    }
    if (wantOpenClose) {
      let dayOpen = pos(q?.open);
      let prevClose = pos(q?.close) ?? pos(q?.prev_close) ?? pos(q?.regular_close);
      if (isIntra(size)) {
        // From the bars read: a made hour can hold the open inside it.
        const read = customTf || lead.length ? (filterHeldBars(intra.get(size)?.bars ?? [], daily) as IBar[]) : [];
        const ibars = read.length ? read : (shown as IBar[]);
        const lastDay = dayOf(ibars[ibars.length - 1].time);
        if (dayOpen === null) {
          const todayBars = ibars.filter((b) => dayOf(b.time) === lastDay);
          const firstReg = todayBars.find((b) => classifyBarSess(b) === "regular") ?? todayBars[0];
          dayOpen = pos(firstReg?.open);
        }
        if (prevClose === null) {
          const priorBars = ibars.filter((b) => dayOf(b.time) < lastDay);
          if (priorBars.length > 0) {
            const priorDay = dayOf(priorBars[priorBars.length - 1].time);
            const priorDayBars = priorBars.filter((b) => dayOf(b.time) === priorDay);
            const lastPriorReg = [...priorDayBars].reverse().find((b) => classifyBarSess(b) === "regular") ?? priorDayBars[priorDayBars.length - 1];
            prevClose = pos(lastPriorReg?.close);
          } else if (daily.length >= 2) {
            prevClose = pos(daily[daily.length - 2].close);
          }
        }
      } else {
        if (dayOpen === null) dayOpen = pos(daily[daily.length - 1]?.open ?? shown[shown.length - 1]?.open);
        if (prevClose === null) prevClose = pos(daily.length >= 2 ? daily[daily.length - 2]?.close : shown.length >= 2 ? shown[shown.length - 2]?.close : null);
      }
      if (dayOpen !== null) addRefLine(dayOpen, "#5fd3ff", "OPEN");
      if (prevClose !== null) addRefLine(prevClose, "#9a9a9a", "PREV CLOSE");
    }
  }

  function filterHeldBars(rawIntra: IBar[], rawDaily: PBar[]): CBar[] {
    if (!isIntra(size)) return aggregate(rawDaily, size as DaySize);
    const sessMode = effectiveSessionHours();
    if (sessMode === "overnight") return rawIntra;
    if (sessMode === "extended") {
      const extBars = rawIntra.filter((b) => classifyBarSess(b) !== "night");
      return extBars.length > 0 ? extBars : rawIntra;
    }
    if (hasExplicitSessionHours()) {
      const regBars = rawIntra.filter((b) => classifyBarSess(b) === "regular");
      return regBars.length > 0 ? regBars : rawIntra;
    }
    return rawIntra;
  }

  function shownFromHeld(): CBar[] {
    if (isSecondTf(customTf)) {
      const parsed = parseCustomTf(customTf!);
      if (parsed) {
        const m1 = filterHeldBars(intra.get("1m")?.bars ?? intra.get(size)?.bars ?? [], daily);
        const ticks = combineBackfillAndLiveTicks(backfillTicks, liveTicks);
        return mergeSecondContext(m1 as any, buildSecondBars(ticks, parsed.seconds), 390, {
          allowBeforeLastHist: backfillTicks.length > 0,
        }) as unknown as CBar[];
      }
    }
    const base = filterHeldBars(intra.get(size)?.bars ?? [], daily);
    const from = drawnFrom(base);
    return made(from ? base.slice(from) : base);
  }

  const made = (base: CBar[]): CBar[] => (customTf ? (resampleBars(base as any, customTf) as unknown as CBar[]) : base);

  const allNight = () => ["crypto", "future"].includes(detectInstrumentKind(symbol));

  /** Where the last day starts among these: for crypto and futures the last 24 hours, in whole candles. */
  function dayIndex(bars: IBar[]): number {
    if (!allNight()) return intraIndex(bars, "1D");
    const step = parseCustomTf(sizeLabel())!.seconds;
    const from = bars[bars.length - 1].time - 86400;
    return bars.findIndex((b) => b.time >= from - (from % step) + step);
  }

  /** The one-day view draws its last day, also when it was read over more. */
  const dayDrawn = () => range === "1D" && isIntra(size) && !isSecondTf(customTf) && (madeHours() || intra.get(size)?.dayOnly === true);

  /** Where the drawn bars start. */
  const dayFrom = (base: CBar[]) => (dayDrawn() && typeof base[0]?.time === "number" ? Math.max(0, dayIndex(base as IBar[])) : 0);
  const drawnFrom = (base: CBar[]) => (filled ? 0 : dayFrom(base));
  /** How many candles there is room for. */
  const fits = () => Math.max(0, Math.floor((box.clientWidth - 60) / OPEN_BAR_PX));

  /** The newest bar is made from a price of a later day than the last read: what traded in between is not held. */
  function unread(): boolean {
    const held = intra.get(size);
    const last = held?.bars[held.bars.length - 1];
    const at = Date.parse(held?.readAt ?? "");
    return last?.q === true && Number.isFinite(at) && dayOf(last.time) !== dayOf(nyWall(at));
  }

  /** The one-day view went on to a new day: its candles start again, so the old place in view means nothing. */
  function newDay(next: CBar[]): boolean {
    const [was, now] = [shown[0]?.time, next[0]?.time];
    return range === "1D" && !filled && !allNight() && typeof was === "number" && typeof now === "number" && dayOf(was) !== dayOf(now);
  }

  function leadFromHeld(): CBar[] {
    const base = filterHeldBars(intra.get(size)?.bars ?? [], daily);
    const from = drawnFrom(base);
    return from && !unread() ? made(base.slice(0, from)) : [];
  }

  function captureShownFromHeld(): CBar[] {
    const base = filterHeldBars(captureIntra.get(size) ?? [], captureDaily);
    const from = dayFrom(base);
    return from ? base.slice(from) : base;
  }

  /** When this symbol can trade. */
  function marketDays(): Pick<PriorHeld, "night" | "round" | "trading"> {
    const kind = detectInstrumentKind(symbol);
    const weekday = (d: string) => ![0, 6].includes(new Date(`${d}T00:00:00Z`).getUTCDay());
    return { night: effectiveSessionHours() === "overnight", round: allNight(), trading: kind === "crypto" ? () => true : kind === "future" ? weekday : isUsTradingDay };
  }

  /** What the prior highs and lows are worked out from: only candles the chart holds already. */
  function priorHeld(): PriorHeld {
    const now = clock.now();
    const late = onIbkr() ? (lateNow()?.m ?? measured() ?? 0) * 60 : 0;
    const wall = (ms: number) => (Number.isFinite(ms) ? nyWall(ms) - late : -Infinity);
    const reads = [...intra]
      .flatMap(([s, x]) => (isIntra(s) ? [[s, x] as const] : []))
      .sort(([a], [b]) => Number(b === size) - Number(a === size) || SIZE_SECS[a] - SIZE_SECS[b])
      .map(([s, held]): PriorRead => {
        const read = latestBarSampleAt.get(s) ?? Date.parse(held.readAt);
        const from = held.wholeFrom;
        return {
          secs: SIZE_SECS[s],
          bars: from === undefined ? held.bars : held.bars.filter((b) => b.time >= from),
          // The size shown is read each minute: until the next read is due nothing is missing.
          to: wall(s === size ? Math.min(now, read + PRIOR_GRACE_MS) : read),
          allHours: held.allHours === true,
          startsLate: startsLate(),
        };
      });
    const last = shown[shown.length - 1]?.time;
    // Dividend-adjusted candles and plain ones have other prices: each marks only its own.
    const adjusted = dayHeld?.adjusted === true;
    const extra = priorExtras();
    if (extra.days) {
      const more: PriorRead = { ...extra.days, to: wall(extra.days.at) };
      const own = reads.find((r) => r.secs === more.secs && r.allHours === more.allHours && r.bars.length > 0 && r.bars[0].time <= more.to);
      reads.push(more);
      // With the chart's own after them there is no gap from the first of these to now.
      if (own) reads.push({ ...more, bars: [...more.bars.filter((b) => b.time < own.bars[0].time), ...own.bars], to: Math.max(more.to, own.to) });
    }
    const [plain, dayRead] = [!(adjusted && isIntra(size)), Date.parse(dayHeld?.readAt ?? "")];
    const other = extra.daily && !(adjusted && !isIntra(size)) && !(plain && daily.length && dayRead >= extra.daily.at) ? extra.daily : null;
    return {
      now: wall(now),
      step: parseCustomTf(sizeLabel())?.seconds ?? 0,
      reads: adjusted && !isIntra(size) ? [] : reads,
      daily: other?.bars ?? (plain ? daily : []),
      dailyTo: wall(other?.at ?? dayRead),
      ...marketDays(),
      ...(typeof last === "number" ? { lastDay: dayOf(last) } : {}),
      close: usCloseMinute,
    };
  }

  function priorExtras() {
    const of = `${symbol}|${source}`;
    if (priorExtra.of !== of) priorExtra = { of, asked: {} };
    return priorExtra;
  }
  const startsLate = () => onAlpaca() && (alpacaFeed || al?.feed || "iex").toLowerCase() === "iex";

  /** The candles asked for: of the size shown where the source has five days of it, else the nearest that has. */
  function priorWant(kind: PriorMore, step: number): { size: string; span: string } | null {
    if (kind === "daily") return onIbkr() ? readOf("1Y", "1D") : ((["1Y", "6M", "3M", "1M"] as const).map((r) => schwabRead(r, "1D", offers())).find(Boolean) ?? null);
    const up = (["1m", "5m", "10m", "15m", "30m"] as const).filter((s) => !isIntra(size) || SIZE_SECS[s] > SIZE_SECS[size]);
    const sizes: Size[] = step <= 1800 && isIntra(size) ? [size, ...up] : ["30m", "15m", "10m", "5m", "1m"];
    return sizes.map(wideRead).find(Boolean) ?? null;
  }

  /** What is known of one, and what is still read for it. */
  function priorNow(held: PriorHeld, k: PriorKey): { x: PriorLevel; kind: PriorMore | null; asked?: PriorAsked; open: boolean } {
    const x = priorPeriod(held, k);
    const kind = priorMore(held, k, !onIbkr() && supportsExt() && !startsLate());
    if (!kind || !priorWant(kind, held.step)) return { x, kind: null, open: false };
    const asked = priorExtras().asked[kind];
    return { x, kind, asked, open: asked?.state !== "read" || asked.day !== priorDay(held) };
  }

  /** Reads what a ticked one lacks, one read after the other: the first may tell the next one too. */
  async function readPrior() {
    if (!chart || !priorOn.size || filling || recording || away() || gone()) return;
    const extra = priorExtras();
    if (Object.values(extra.asked).some((a) => a.state === "reading")) return;
    const held = priorHeld();
    const mono = chartClock.mono();
    const next = PRIOR_KEYS.filter((k) => priorOn.has(k))
      .map((k) => priorNow(held, k))
      .find((n) => n.open && !(n.asked?.state === "failed" && mono - n.asked.at < n.asked.wait));
    if (!next?.kind) return;
    const { kind } = next;
    const want = priorWant(kind, held.step)!;
    const failed = next.asked?.state === "failed" ? next.asked.wait * 2 : 0;
    const asked: PriorAsked = { state: "reading", day: priorDay(held), at: mono, wait: Math.min(PRIOR_AGAIN_MS[1], failed || PRIOR_AGAIN_MS[0]), why: "" };
    extra.asked[kind] = asked;
    if (!priorMenu.list.hidden) paintPriorMenu();
    const [allHours, late] = [!onIbkr() && supportsExt(), startsLate()];
    const a = await ask(onIbkr() ? barsUrl(symbol, want) : `${barsUrl(symbol, want)}&source=${source}${kind === "days" && allHours ? "&ext=1" : ""}`);
    // Another stock or source by now: this answer is of no use.
    if (gone() || priorExtras() !== extra) return;
    const err = errorOf(a) ?? a.data?.problem;
    asked.at = chartClock.mono();
    if (err || !a.data?.bars?.length) [asked.state, asked.why] = ["failed", whyNot(err)];
    else if (kind === "daily" && a.data.adjusted === true) [asked.state, asked.why] = ["failed", "the daily candles sent are adjusted for dividends"];
    else {
      asked.state = "read";
      const at = Date.parse(a.data.read_at_utc ?? "");
      if (kind === "daily") extra.daily = { bars: a.data.bars, at };
      else extra.days = { secs: SIZE_SECS[want.size as IntraSize], bars: a.data.bars, at, allHours, startsLate: late };
    }
    drawPrior();
  }

  function stopPriorTimer() {
    if (priorTimer !== null) clearTimeout(priorTimer);
    priorTimer = null;
  }

  /** The lines of what is ticked, and again by itself when a running period ends. */
  function drawPrior() {
    stopPriorTimer();
    priorMenu.btn.setAttribute("aria-pressed", String(priorOn.size > 0));
    const held = chart && priorOn.size ? priorHeld() : null;
    const marks: PriceMark[] = [];
    let [failed, lacks] = [false, false];
    if (held)
      for (const k of PRIOR_KEYS) {
        if (!priorOn.has(k)) continue;
        const { x, open, asked } = priorNow(held, k);
        if (asked?.state === "failed") failed = true;
        if (open) lacks = true;
        // Regular hours alone are not drawn while the rest of the day is on its way.
        if ("why" in x || (open && asked?.state !== "failed")) continue;
        const name = (side: string) => `Prior ${PRIOR[k].name} ${side}${x.regular ? " (regular hours)" : ""}`;
        for (const [side, price] of [["high", x.high], ["low", x.low]] as const)
          marks.push({ key: `prior-${k}-${side}`, price, words: name(side), kind: "level", edge: { name: `${name(side)} ${priceWords(price)}` } });
      }
    priorLayer.set(marks);
    if (held && !paused) priorTimer = setTimeout(drawPrior, Math.min(failed ? PRIOR_AGAIN_MS[0] : 3_600_000, Math.max(0, priorNext(held.now, priorOn) - held.now) * 1000 + 250));
    if (!priorMenu.list.hidden) paintPriorMenu();
    // After what is running now: the chart may be about to read the days before by itself.
    if (lacks) void Promise.resolve().then(readPrior);
  }

  function paintPriorMenu() {
    const held = chart ? priorHeld() : null;
    priorOff.setAttribute("aria-checked", String(!priorOn.size));
    for (const { k, btn, says } of priorBtns) {
      const { x, kind, asked, open }: ReturnType<typeof priorNow> = held ? priorNow(held, k) : { x: { why: "No candles yet" }, kind: null, open: false };
      const on = priorOn.has(k);
      const failed = on && open && asked?.state === "failed";
      btn.setAttribute("aria-checked", String(on));
      // One that is ticked can always be taken off again.
      btn.disabled = "why" in x && !on && !open && !priorSoon(x);
      btn.classList.toggle("is-grey", "why" in x && (failed || !open));
      const known = "why" in x ? "" : `${priceWords(x.high)} / ${priceWords(x.low)}${x.regular ? ", regular hours" : ""}`;
      const words =
        open && !failed
          ? on
            ? recording ? "Read once the recording ends" : "Reading…"
            : `Reads ${kind === "days" ? "earlier days" : "daily candles"} when picked`
          : failed
            ? `${known ? `${known}. The rest is not read: ` : "Not read: "}${asked!.why}`
            : known || (x as { why: string }).why;
      if (says.textContent !== words) says.textContent = words;
    }
  }

  function pickPrior(k: PriorKey | null) {
    if (k === null) priorOn.clear();
    else if (!priorOn.delete(k)) priorOn.add(k);
    if (opts.onState) {
      const next: PartialChartSettings = { ...overrides, ...PRIOR_NONE, ...priorSection(priorOn) };
      if (!next.prior) delete next.prior;
      overrides = isEmptyPartialSettings(next) ? undefined : next;
      told();
    } else save(PRIOR_KEY, [...priorOn]);
    drawPrior();
    paintPriorMenu();
  }

  function capturePaneHeights() {
    if (!chart || typeof chart.panes !== "function") return;
    const panes = chart.panes();
    const ratios = capturePaneRatios(chart as any);
    if (ratios.length > 0) savedPaneRatios = ratios;
    if (typeof (panes[0] as any)?.setStretchFactor !== "function") {
      for (let i = 1; i < panes.length; i++) {
        const hPx = (panes[i] as any)?.getHeight?.();
        if (typeof hPx === "number" && Number.isFinite(hPx) && hPx >= 40) {
          savedPaneHeightsPx[i - 1] = Math.max(40, Math.min(160, Math.round(hPx)));
        }
      }
    }
  }

  function unmount() {
    cutDrag("redraw");
    stopTimer();
    stopPriorTimer();
    priorLayer.set([]);
    stopQuotes();
    stopCountdownTimer();
    capturePaneHeights();
    lastQuote = null;
    liveTicks = [];
    backfillTicks = [];
    maxBackfillMs = -Infinity;
    backfillKey = "";
    backfillToken++;
    lastSecRebuildAt = 0;
    schwabProblem = null;
    clear(srcMenu.btn);
    clear(about);
    qhHost.hidden = true;
    clear(qhHost);
    volSeries = null;
    axisPriceLines = [];
    undraw?.();
    if (chart) {
      chart.unsubscribeCrosshairMove(onCross);
      chart.unsubscribeClick?.(onClick);
      chart.timeScale().unsubscribeVisibleLogicalRangeChange(viewMoved);
      removeSeries();
      chart.remove();
    }
    chart = null;
    asked = null;
    least = MIN_BAR_SPACING_PX;
    clearTimeout(saidTimer);
    said = "";
    main = null;
    undraw = null;
    daily = captureDaily = shown = lead = [];
    replayView.shown = [];
    dayHeld = null;
    intra.clear();
    clearCaptureIntra();
    lags = [];
    quietUntil = 0;
    hover = null;
    hoverPoint = null;
    openNewsBarIdx = null;
    clear(hlGroup);
    clear(srGroup);
    clear(sessGroup);
    clear(newsGroup);
    clear(passiveMarksEl);
    passiveMarksEl.hidden = true;
    watermarkEl.hidden = true;
    openBarEl.hidden = true;
    countdownEl.hidden = true;
    clear(countdownEl);
    axisMark = "";
    axisNoteEl.hidden = true;
    clear(axisNoteEl);
    floatReadEl.hidden = true;
    clear(read);
    clear(dayVolume);
  }

  function removeSeries() {
    if (!chart) return;
    qtAddon.clear(chart);
    for (const s of series) chart.removeSeries(s);
    series = [];
    builtinSeries.clear();
    daysSeries = null;
    sessSeries = null;
    sessionShadingSignature = "";
    main = null;
    volSeries = null;
    axisPriceLines = [];
    for (let i = chart.panes().length - 1; i > 0; i--) chart.removePane(i);
  }

  function marks() {
    for (const [k, b] of rangeBtns) b.setAttribute("aria-pressed", String(k === range));
    paintShow();
    const curLabel = sizeLabel();
    const inRow = ROW_TFS.includes(curLabel);
    sizeMenu.setLabel(inRow ? "▾" : `${curLabel} ▾`);
    sizeMenu.btn.setAttribute("aria-pressed", String(!inRow));
    for (const [tf, b] of quickTfBtns) b.setAttribute("aria-pressed", String(curLabel === tf));
    customTfInp.value = customTf && !(madeHours() && quickTfBtns.has(customTf)) ? customTf : "";
    customTfInp.classList.toggle("active", Boolean(customTf && !quickTfBtns.has(customTf)));
  }

  async function show(sym: string, auto = false) {
    if (gone()) return;
    if (auto && (pressed || firstTap !== null) && sym === symbol) {
      heldShow = () => void show(sym, true);
      if (holdTimer === null) holdTimer = setTimeout(holdOver, HOLD_MS);
      return;
    }
    heldShow = null;
    stopHold();
    keepTools = auto && sym === symbol ? (toolsNow() ?? keepTools) : null;
    backTo = auto && sym === symbol ? (viewHeld() ?? backTo) : null;
    const mine = ++token;
    pickToken++;
    started = true;
    unmount();
    if (sym !== symbol) {
      savedPaneRatios = [];
      savedPaneHeightsPx = [];
      resetCaptureStatus();
      stopRecording();
      provisionalCaptureQuotes.length = 0;
      lastQuoteAt = lastQuoteByFeed.get(`${source}:${sym}`)?.at;
      lastSessionHours = effectiveSessionHours();
      lastReplayExt = ext;
      replayView = {
        symbol: sym,
        size,
        source,
        ext,
        shown: [],
        session: undefined,
        sessionHours: lastSessionHours,
        lastQuoteAt,
        ...replayClockFns(),
      };
      pickSeq++;
      fallen = null;
      resetFlip();
      if (staticQuote && staticQuote.symbol && staticQuote.symbol !== sym) staticQuote = null;
    }
    symbol = read.dataset.symbol = sym;
    const symKind = detectInstrumentKind(sym);
    if (
      (symKind === "crypto" || symKind === "future") &&
      supportsExt() &&
      !explicitExtGiven &&
      !hasSavedExtPref() &&
      overrides?.axis?.sessionHours === undefined
    ) {
      ext = true;
    }
    paintExtBtn();
    if (!opts.unseen) activeChart = viewHandle;
    mktBadge.update(symbol, undefined, phase);
    halt.update();
    haltLines.update();
    waiting = null;
    if (!fallen) stopRetry();
    if (symKind === "crypto") {
      const [nextAl, nextWb] = await Promise.all([
        al ? Promise.resolve(al) : alpacaStatus(),
        wb ? Promise.resolve(wb) : webullStatus(),
      ]);
      if (gone() || mine !== token) return;
      al = nextAl;
      wb = nextWb;
      alpacaFeed = al.feed;
      alpacaStreamConnected = al.stream_connected;
    }
    if (pickedAlpaca && !al) {
      al = await alpacaStatus();
      if (gone() || mine !== token) return;
      alpacaFeed = al.feed;
      alpacaStreamConnected = al.stream_connected;
      if (!al.usable) {
        pickedAlpaca = false;
        if (!wb) {
          wb = await webullStatus();
          if (gone() || mine !== token) return;
        }
        if (wb.usable) pickedWebull = true;
        else {
          if (!mm) {
            mm = await moomooStatus();
            if (gone() || mine !== token) return;
          }
          if (mm.usable) pickedMoomoo = true;
        }
      }
    }
    if (pickedWebull && !wb) {
      wb = await webullStatus();
      if (gone() || mine !== token) return;
      if (!wb.usable) {
        pickedWebull = false;
        if (!mm) {
          mm = await moomooStatus();
          if (gone() || mine !== token) return;
        }
        if (mm.usable) pickedMoomoo = true;
      }
    }
    if (pickedMoomoo && !mm) {
      mm = await moomooStatus();
      if (gone() || mine !== token) return;
      if (!mm.usable) pickedMoomoo = false;
    }
    setSource(wanted(status));
    if (auto && onIbkr() && quietNow()) return holdQuiet();
    paintLine();
    mmBox.show(onMoomoo() ? symbol : null);
    if (onWebull() || onMoomoo() || onAlpaca()) return showWebull(mine);
    if (onSchwab()) return showSchwab(mine);
    setView(viewNow());
    alignCustomTfView();
    marks();
    enable(false);
    sayBars(isIntra(size) ? "Reading IBKR's bars…" : "Reading IBKR's daily bars…");
    let want = readFor(range, size) as { size: string; span: string };
    let r = await ask(barsUrl(sym, want, inds));
    if (mine !== token) return;
    const failed = (a: typeof r) => Boolean(errorOf(a) ?? a.data?.problem) || !a.data?.bars?.length;
    fell(failed(r), r);
    if (failed(r) && size !== PLAN[range].open) {
      setView({ range, size: PLAN[range].open });
      marks();
      want = readFor(range, size) as { size: string; span: string };
      r = await ask(barsUrl(sym, want, inds));
      if (mine !== token) return;
    }
    if (failed(r) && (range !== "1Y" || size !== "1D")) {
      setView({ range: "1Y", size: "1D" });
      marks();
      want = readFor(range, size) as { size: string; span: string };
      r = await ask(barsUrl(sym, want, inds));
      if (mine !== token) return;
    }
    const err = errorOf(r) ?? r.data?.problem;
    if (err || !r.data?.bars?.length) {
      clearBox(h("div", { class: "chart-empty" }, barsWords(err ? String(err) : null)));
      toolsWithoutBars(draw.tools, draw.info, "Nothing can be drawn without the chart's bars.");
      sayBars(err ? String(err) : "IBKR sent no bars for it.");
      return;
    }
    mountChart(want, r.data);
  }

  // Numeric enum values matching lightweight-charts v5 PriceScaleMode and CrosshairMode.
  const PRICE_SCALE_NORMAL = 0;
  const PRICE_SCALE_LOG = 1;
  const CROSSHAIR_NORMAL = 0;
  const CROSSHAIR_HIDDEN = 2;

  async function ensureNewsMarkersLoaded() {
    if (gone() || !symbol || !effectiveSettings().display.newsMarkers) {
      if (!effectiveSettings().display.newsMarkers) {
        openNewsBarIdx = null;
      }
      return;
    }
    if (away()) return;
    const wantSym = symbol;
    const t0 = token;
    const items = await readCachedSymbolNews(wantSym);
    if (gone() || t0 !== token || symbol !== wantSym) return;
    symbolNews = items;
    symbolNewsFor = wantSym;
    paintDisplayLayer();
  }

  async function ensurePassiveTradeDataLoaded() {
    if (gone() || !symbol || away()) return;
    const tr = effectiveSettings().trade;
    const t0 = token;
    const wantSym = symbol;
    if ((tr.costBasisLine || tr.openOrderLines) && !passiveDeskFromParent) {
      const d = await readCachedPassiveDesk();
      if (gone() || away() || t0 !== token || symbol !== wantSym) return;
      if (!passiveDeskFromParent && d) passiveDesk = d;
    }
    if (tr.optionPositions && !passiveOptBookFromParent && !away()) {
      const ob = await readCachedPassiveOptionBook();
      if (gone() || away() || t0 !== token || symbol !== wantSym) return;
      if (!passiveOptBookFromParent && ob) passiveOptBook = ob;
    }
    paintMarks();
  }

  let passiveTimer: ReturnType<typeof setInterval> | null = null;
  let newsTimer: ReturnType<typeof setInterval> | null = null;
  function stopPassiveRefresh() {
    if (passiveTimer !== null) clearInterval(passiveTimer);
    if (newsTimer !== null) clearInterval(newsTimer);
    passiveTimer = null;
    newsTimer = null;
  }
  function syncPassiveRefresh() {
    if (gone() || away() || !chart) return stopPassiveRefresh();
    const eff = effectiveSettings();
    const wantPassive =
      !!(eff.trade.costBasisLine && !passiveDeskFromParent) || !!(eff.trade.openOrderLines && !passiveDeskFromParent) || !!(eff.trade.optionPositions && !passiveOptBookFromParent);
    if (wantPassive && passiveTimer === null) passiveTimer = setInterval(() => void ensurePassiveTradeDataLoaded(), 15_000);
    if (!wantPassive && passiveTimer !== null) {
      clearInterval(passiveTimer);
      passiveTimer = null;
    }
    const wantNews = eff.display.newsMarkers;
    if (wantNews && newsTimer === null) newsTimer = setInterval(() => void ensureNewsMarkersLoaded(), 60_000);
    if (!wantNews && newsTimer !== null) {
      clearInterval(newsTimer);
      newsTimer = null;
    }
  }
  function readPassiveNow() {
    syncPassiveRefresh();
    void ensureNewsMarkersLoaded();
    void ensurePassiveTradeDataLoaded();
  }

  const chartBg = (eff: ChartSettings): string =>
    overrides?.appearance?.background !== undefined || hasSavedGlobalOrCachedSettings()
      ? eff.appearance.background
      : toneChartBg();

  function applyChartOptions() {
    if (!chart) return;
    const eff = effectiveSettings();
    const bg = chartBg(eff);
    const gMode = eff.appearance.grid;
    const vVis = gMode === "both" || gMode === "vertical";
    const hVis = gMode === "both" || gMode === "horizontal";
    chart.applyOptions?.({
      layout: {
        background: { type: ColorType.Solid, color: bg },
        textColor: CHART_COLORS.text,
        fontFamily: "IBM Plex Mono, monospace",
        fontSize: 11,
        panes: { separatorColor: CHART_COLORS.border, separatorHoverColor: "rgba(41, 98, 255, 0.35)", enableResize: true },
      },
      grid: { vertLines: { color: CHART_COLORS.grid, visible: vVis }, horzLines: { color: CHART_COLORS.grid, visible: hVis } },
      crosshair: { mode: eff.display.crosshair ? CROSSHAIR_NORMAL : CROSSHAIR_HIDDEN },
    });
    logBtn.setAttribute("aria-pressed", String(eff.axis.scaleMode === "logarithmic"));
    box.style.backgroundColor = bg === "#000000" ? "" : bg;
    over.style.setProperty("--chart", bg);
    chart.priceScale?.("right")?.applyOptions?.({
      mode: eff.axis.scaleMode === "logarithmic" ? PRICE_SCALE_LOG : PRICE_SCALE_NORMAL,
    });
    chart.timeScale().applyOptions?.({
      timeVisible: isIntra(size),
      secondsVisible: isSecondTf(customTf),
      rightOffset: 8,
      barSpacing: CANDLE_SPACING_PX[eff.display.candleSpacing],
      maxBarSpacing: MAX_BAR_SPACING_PX,
    });
  }

  function setOverrides(next: PartialChartSettings | undefined, notify = true) {
    const preserved: Record<string, unknown> = {};
    if (overrides && typeof overrides === "object") {
      for (const [k, v] of Object.entries(overrides)) {
        if (k !== "version" && k !== "display" && k !== "appearance" && k !== "trade" && k !== "axis") {
          preserved[k] = JSON.parse(JSON.stringify(v));
        }
      }
    }
    const merged: PartialChartSettings = { ...preserved };
    if (next && typeof next === "object") {
      for (const sec of ["display", "appearance", "trade", "axis"] as const) {
        const sub = next[sec];
        if (sub && typeof sub === "object" && !Array.isArray(sub) && Object.keys(sub).length > 0) {
          (merged as Record<string, unknown>)[sec] = JSON.parse(JSON.stringify(sub));
        }
      }
    }
    overrides = isEmptyPartialSettings(merged) ? undefined : merged;
    syncVolumeFromSettings(false);
    syncSessionsFromSettings(false);
    const extChanged = syncSessionHoursFromSettings(false);
    paintExtBtn();
    syncReplaySessionHours();
    if (chart) {
      applyChartOptions();
      if (extChanged && !onIbkr() && isIntra(size)) {
        stopRecording();
        intra.clear();
        clearCaptureIntra();
        stopBackfillTimer();
        backfillTicks = [];
        maxBackfillMs = -Infinity;
        backfillKey = "";
        void pick(range, size, false);
      } else {
        build(false);
      }
      readPassiveNow();
    }
    if (notify) told();
  }

  const unsubGlobalSettings = subscribeGlobalChartSettings(() => {
    if (gone()) return;
    if (started && !el.isConnected) return dispose();
    paintSettingsNote();
    syncVolumeFromSettings(false);
    syncSessionsFromSettings(false);
    const extChanged = syncSessionHoursFromSettings(false);
    paintExtBtn();
    syncReplaySessionHours();
    if (chart) {
      applyChartOptions();
      if (extChanged && !onIbkr() && isIntra(size)) {
        stopRecording();
        intra.clear();
        clearCaptureIntra();
        stopBackfillTimer();
        backfillTicks = [];
        maxBackfillMs = -Infinity;
        backfillKey = "";
        void pick(range, size, false);
      } else {
        build(false);
      }
      readPassiveNow();
    }
  });

  function mountChart(want: { size: string; span: string }, data: any) {
    clearBox();
    keep(want, data);
    const eff = effectiveSettings();
    const bg = chartBg(eff);
    const gMode = eff.appearance.grid;
    const vVis = gMode === "both" || gMode === "vertical";
    const hVis = gMode === "both" || gMode === "horizontal";
    chart = createChart(box, {
      autoSize: true,
      layout: {
        background: { type: ColorType.Solid, color: bg },
        textColor: CHART_COLORS.text,
        fontFamily: "IBM Plex Mono, monospace",
        fontSize: 11,
        panes: { separatorColor: CHART_COLORS.border, separatorHoverColor: "rgba(41, 98, 255, 0.35)", enableResize: true },
      },
      grid: {
        vertLines: { color: CHART_COLORS.grid, ...(vVis ? {} : { visible: false }) },
        horzLines: { color: CHART_COLORS.grid, ...(hVis ? {} : { visible: false }) },
      },
      rightPriceScale: { borderColor: CHART_COLORS.border, ...(eff.axis.scaleMode === "logarithmic" ? { mode: PRICE_SCALE_LOG } : {}) },
      timeScale: { borderColor: CHART_COLORS.border, rightOffset: 8, maxBarSpacing: MAX_BAR_SPACING_PX, lockVisibleTimeRangeOnResize: true },
      ...(eff.display.crosshair ? {} : { crosshair: { mode: CROSSHAIR_HIDDEN } }),
    });
    logBtn.setAttribute("aria-pressed", String(eff.axis.scaleMode === "logarithmic"));
    if (eff.axis.scaleMode === "logarithmic") {
      chart.priceScale?.("right")?.applyOptions?.({ mode: PRICE_SCALE_LOG });
    }
    box.style.backgroundColor = bg === "#000000" ? "" : bg;
    over.style.setProperty("--chart", bg);
    chart.subscribeCrosshairMove(onCross);
    chart.subscribeClick?.(onClick);
    chart.timeScale().subscribeVisibleLogicalRangeChange(viewMoved);
    if (symbolNewsFor !== symbol) {
      symbolNews = [];
      symbolNewsFor = "";
    }
    // Under the order marks, so their handles stay in reach.
    box.append(halt.el, displayEl, passiveMarksEl, marksEl);
    enable(true);
    build(true);
    if (isSecondTf(customTf)) void loadSecondBackfill(token);
    readPassiveNow();
    startQuotes();
  }

  function alignCustomTfView() {
    if (!customTf || madeHours()) return;
    const whole = baseIn(range, customTf);
    if (whole) {
      size = whole;
      return;
    }
    const base = baseSizeForCustomTf(customTf) as Size;
    const pref = isSecondTf(customTf)
      ? (["1D", "5D", ...RANGES] as Range[])
      : (["1M", "5D", "1Y", ...RANGES] as Range[]);
    if (size !== base || !sizesOf(range).includes(base)) {
      const cand = sizesOf(range).includes(base)
        ? range
        : (pref.find((r) => sizesOf(r).includes(base)) ?? range);
      if (sizesOf(cand).includes(base)) {
        range = cand;
        size = base;
      }
    }
  }

  function scheduleSecondBackfillRefresh(mineSym: number, delayMs = SECOND_BACKFILL_REFRESH_MS) {
    stopBackfillTimer();
    if (gone() || !chart || paused || mineSym !== token || !isSecondTf(customTf)) return;
    if (!onWebull() && !onMoomoo()) return;
    if (away()) return;
    backfillTimer = setTimeout(() => {
      backfillTimer = null;
      if (typeof document === "undefined" || typeof window === "undefined") return;
      void loadSecondBackfill(mineSym, true);
    }, delayMs);
  }

  async function loadSecondBackfill(mineSym: number, refresh = false) {
    if (!symbol || !isSecondTf(customTf) || gone()) return;
    if (detectInstrumentKind(symbol) === "crypto") return;
    if (!onAlpaca() && !onWebull() && !onMoomoo()) return;
    const wantKey = `${source}:${symbol}:${ext ? 1 : 0}`;
    if (!refresh && backfillKey === wantKey && backfillTicks.length > 0) {
      scheduleSecondBackfillRefresh(mineSym);
      return;
    }
    if (refresh && (away() || paused || pressed || firstTap !== null)) {
      scheduleSecondBackfillRefresh(mineSym);
      return;
    }
    const bt = ++backfillToken;
    const url = onAlpaca()
      ? `/api/alpaca/trades?symbol=${encodeURIComponent(symbol)}&mins=60`
      : onWebull()
        ? `/api/webull/ticks?symbol=${encodeURIComponent(symbol)}&count=1000${ext ? "&ext=1" : "&ext=0"}`
        : `/api/moomoo/ticks?symbol=${encodeURIComponent(symbol)}`;
    const r = await askWithin(url, QUOTE_WAIT_MS);
    if (gone() || mineSym !== token || bt !== backfillToken || !isSecondTf(customTf)) return;
    if (errorOf(r) || !Array.isArray(r.data?.ticks)) {
      const delay = onWebull() && isRateLimitedText(errorOf(r) ?? r.data?.problem) ? WEBULL_RATE_BACKOFF_MS : SECOND_BACKFILL_REFRESH_MS;
      scheduleSecondBackfillRefresh(mineSym, delay);
      return;
    }
    const rawTicks = [...r.data.ticks];
    if (onMoomoo() && rawTicks.length >= 2) {
      let firstMs = NaN;
      let lastMs = NaN;
      for (const item of rawTicks) {
        const ms = typeof item?.time_ms === "number" ? item.time_ms : NaN;
        if (Number.isFinite(ms)) {
          if (!Number.isFinite(firstMs)) firstMs = ms;
          lastMs = ms;
        }
      }
      if (Number.isFinite(firstMs) && Number.isFinite(lastMs) && firstMs > lastMs) rawTicks.reverse();
    }
    const parsed: LiveTick[] = [];
    for (const item of rawTicks) {
      const ms = typeof item?.time_ms === "number" ? item.time_ms : NaN;
      const px = pos(item?.price);
      if (!Number.isFinite(ms) || px === null) continue;
      const rawVol = item?.volume ?? item?.size;
      const vol = typeof rawVol === "number" && Number.isFinite(rawVol) && rawVol >= 0 ? rawVol : 0;
      parsed.push({ wall: nyWall(ms), utc: Math.floor(ms / 1000), ms, px, vol });
    }
    const sameKey = backfillKey === wantKey;
    const prevList = sameKey ? backfillTicks : [];
    const hadNone = !sameKey || prevList.length === 0;
    backfillKey = wantKey;
    if (!parsed.length) {
      if (!sameKey) {
        backfillTicks = [];
        maxBackfillMs = -Infinity;
      }
      scheduleSecondBackfillRefresh(mineSym);
      return;
    }
    const nextList = sameKey ? mergeTickBackfill(prevList, parsed) : parsed;
    const prevLast = prevList[prevList.length - 1];
    const nextLast = nextList[nextList.length - 1];
    const changed =
      hadNone ||
      nextList.length !== prevList.length ||
      prevList[0]?.ms !== nextList[0]?.ms ||
      prevLast?.ms !== nextLast?.ms ||
      prevLast?.px !== nextLast?.px ||
      prevLast?.vol !== nextLast?.vol;
    backfillTicks = nextList;
    let nextMax = -Infinity;
    for (const t of nextList) {
      const msVal = t.ms ?? t.wall * 1000;
      if (msVal > nextMax) nextMax = msVal;
    }
    maxBackfillMs = nextMax;
    if (Number.isFinite(maxBackfillMs)) {
      liveTicks = liveTicks.filter((t) => (t.ms ?? t.wall * 1000) > maxBackfillMs);
    }
    if (chart && main && (hadNone || (changed && !pressed && firstTap === null))) {
      if (hadNone) {
        build(true);
      } else {
        const follow = followBy(shownFromHeld().length);
        const at = hover;
        if (!refreshLiveInPlace(follow)) build(false, follow);
        if (at !== null && at < shown.length) {
          hover = at;
          paintRead();
        }
      }
    }
    scheduleSecondBackfillRefresh(mineSym);
  }

  function altNonIbkr(): Source | null {
    if (wb?.usable) return "webull";
    if (al?.usable) return "alpaca";
    if (mm?.usable) return "moomoo";
    return null;
  }

  function tryAltFromSchwab(mine: number, reason: string, url: string | null) {
    if (opts.avoidIbkr) {
      const alt = altNonIbkr();
      if (alt) {
        pickedAlpaca = alt === "alpaca";
        pickedMoomoo = alt === "moomoo";
        pickedWebull = alt === "webull";
        pickedIbkr = false;
        setSource(alt);
        return showWebull(mine);
      }
      return schwabEmpty(`${reason}. No other live bar feed is usable right now.`);
    }
    return fallBack(reason, url);
  }

  /** After the first read of a chart: whether its view could be read, and if not, why. */
  function fell(yes: boolean, r: Reply) {
    fellBack = yes;
    fellWhy = yes ? `${SIZE_NAME[sizeNow()]} bars not read: ${whyNot(errorOf(r) ?? r.data?.problem)}` : "";
  }

  const whyNot = (err: unknown) => (err ? barsWords(String(err)).replace(/^No bars: /, "") : `${{ ibkr: "IBKR", schwab: "Schwab", webull: "Webull", moomoo: "Moomoo", alpaca: "Alpaca" }[source]} sent no bars.`);

  /** Where a chart goes when the view charts open on could not be read: day bars, if that is another read. */
  function afterStart(was: { size: string; span: string }): View | null {
    if (!atStart()) return null;
    const v = dailyView();
    const to = readFor(v.range, v.size);
    return to && (to.size !== was.size || to.span !== was.span) ? v : null;
  }

  async function showSchwab(mine: number) {
    const o = offers();
    const avail = RANGES.filter((r) => schwabSizes(r, o).length > 0);
    if (!status?.signed_in) return tryAltFromSchwab(mine, status?.words ?? "Schwab is signed out: sign in on Setup", null);
    if (!avail.length) return schwabEmpty("Schwab offers no bars yet");
    setView(viewNow());
    alignCustomTfView();
    marks();
    enable(false);
    sayBars("Reading Schwab's bars…");
    let want = readFor(range, size) as { size: string; span: string };
    let r = await ask(urlOf(want));
    if (mine !== token) return;
    const failed = (a: typeof r) => Boolean(errorOf(a) ?? a.data?.problem) || !a.data?.bars?.length;
    fell(failed(r), r);
    const next = failed(r) && !r.data?.signed_out ? afterStart(want) ?? (range !== avail[0] ? { range: avail[0], size: schwabOpen(avail[0], o) as Size } : null) : null;
    if (next) {
      setView(next);
      marks();
      want = readFor(range, size) as { size: string; span: string };
      r = await ask(urlOf(want));
      if (mine !== token) return;
    }
    if (failed(r)) return tryAltFromSchwab(mine, `Schwab's bars could not be read: ${String(errorOf(r) ?? r.data?.problem ?? "Schwab sent no bars for it")}`, urlOf(want));
    mountChart(want, r.data);
  }

  async function showWebull(mine: number, triedCryptoFallback = false) {
    const o = offers();
    const avail = RANGES.filter((r) => schwabSizes(r, o).length > 0);
    const nm = onMoomoo() ? "Moomoo" : onAlpaca() ? "Alpaca" : "Webull";
    const st = onMoomoo() ? mm : onAlpaca() ? al : wb;
    if (!avail.length) return webullEmpty(st?.words || `${nm} offers no bars`);
    setView(viewNow());
    alignCustomTfView();
    marks();
    enable(false);
    sayBars(`Reading ${nm}'s bars…`);
    let want = readFor(range, size) as { size: string; span: string };
    let r = await ask(urlOf(want));
    if (mine !== token) return;
    const failed = (a: typeof r) => Boolean(errorOf(a) ?? a.data?.problem) || !a.data?.bars?.length;
    fell(failed(r), r);
    if (failed(r)) {
      if (!triedCryptoFallback && detectInstrumentKind(symbol) === "crypto") {
        if (onAlpaca() && wb?.usable) {
          setSource("webull");
          paintLine();
          return showWebull(mine, true);
        }
        if (onWebull() && al?.usable) {
          setSource("alpaca");
          paintLine();
          return showWebull(mine, true);
        }
      }
      // An error is said, never hidden behind day bars; only a symbol with no such bars goes on to them.
      const next = errorOf(r) || r.data?.problem ? null : afterStart(want);
      if (next) {
        setView(next);
        marks();
        want = readFor(range, size) as { size: string; span: string };
        r = await ask(urlOf(want));
        if (mine !== token) return;
      }
      if (failed(r)) return webullEmpty(`${nm}'s bars could not be read: ${String(errorOf(r) ?? r.data?.problem ?? `${nm} sent no bars for it`)}`);
    }
    if (onAlpaca() && typeof r.data?.feed === "string" && r.data.feed) alpacaFeed = String(r.data.feed);
    mountChart(want, r.data);
  }

  function webullEmpty(words: string) {
    const btn = (w: string, s: Source) => h("button", { type: "button", class: "mini", onclick: () => void pickSource(s) }, w);
    if (detectInstrumentKind(symbol) === "crypto") {
      const alBtn = !onAlpaca() && al?.usable ? [btn("ALPACA", "alpaca"), " "] : [];
      const wbBtn = !onWebull() && wb?.usable ? [btn("WEBULL", "webull")] : [];
      clearBox(h("div", { class: "chart-empty" }, `${words} `, ...alBtn, ...wbBtn));
      toolsWithoutBars(draw.tools, draw.info, "Nothing can be drawn without the chart's bars.");
      sayBars();
      return;
    }
    const alBtn = !onAlpaca() && al?.usable ? [btn("ALPACA", "alpaca"), " "] : [];
    const mmBtn = !onMoomoo() && mm?.usable ? [btn("MOOMOO", "moomoo"), " "] : [];
    clearBox(h("div", { class: "chart-empty" }, `${words} `, ...alBtn, ...mmBtn, btn("SCHWAB", "schwab"), " ", btn("IBKR", "ibkr")));
    toolsWithoutBars(draw.tools, draw.info, "Nothing can be drawn without the chart's bars.");
    sayBars();
  }

  function fallBack(words: string, url: string | null, tapped = false) {
    fallen = { words, url, good: 0 };
    stopRetry();
    if (url) retryTimer = setInterval(() => void retry(), RETRY_MS);
    if (tapped) return void show(symbol);
    if (!flip(() => void show(symbol, true))) {
      clearBox(h("div", { class: "chart-empty" }, `${words}. IBKR's bars within a minute: the chart changes source at most once a minute.`));
      sayBars();
    }
  }

  function toolsNow(): { tool: string | null; snap: boolean } | null {
    const btns = [...draw.tools.querySelectorAll<HTMLButtonElement>(".draw-bar button")];
    const snap = btns.find((b) => b.title === "Snap");
    if (!snap) return null;
    const tool = btns.find((b) => b !== snap && b.getAttribute("aria-pressed") === "true");
    return { tool: tool?.title ?? null, snap: snap.getAttribute("aria-pressed") === "true" };
  }

  function restoreTools() {
    const k = keepTools;
    keepTools = null;
    if (!k) return;
    const btns = [...draw.tools.querySelectorAll<HTMLButtonElement>(".draw-bar button")];
    const snap = btns.find((b) => b.title === "Snap");
    if (snap && !snap.disabled && String(k.snap) !== snap.getAttribute("aria-pressed")) snap.click();
    const tool = btns.find((b) => b !== snap && b.title === k.tool);
    if (tool && !tool.disabled && tool.getAttribute("aria-pressed") !== "true") tool.click();
  }

  function flip(go: () => void): boolean {
    if (flipRecent !== null) {
      flipNext = go;
      return false;
    }
    flipRecent = setTimeout(() => {
      flipRecent = null;
      const next = flipNext;
      flipNext = null;
      if (next) flip(next);
    }, FLIP_MS);
    go();
    return true;
  }

  function resetFlip() {
    if (flipRecent !== null) clearTimeout(flipRecent);
    flipRecent = null;
    flipNext = null;
  }

  function holdQuiet() {
    waiting = fallen?.words ?? (status?.unread ? `Schwab could not be asked whether it is signed in (${status.unread})` : (status?.words ?? "Schwab is signed out: sign in on Setup"));
    enable(false);
    clearBox(h("div", { class: "chart-empty" }, QUIET_WORDS));
    toolsWithoutBars(draw.tools, draw.info, "Nothing can be drawn without the chart's bars.");
    sayBars();
    if (retryTimer === null) retryTimer = setInterval(() => void retry(), RETRY_MS);
    paintLine();
  }

  function stopRetry() {
    if (retryTimer !== null) clearInterval(retryTimer);
    retryTimer = null;
  }

  async function retry() {
    if (away()) return;
    const f = fallen;
    if (f?.url) {
      const t0 = token;
      const r = await askWithin(f.url, QUOTE_WAIT_MS);
      if (f !== fallen || t0 !== token) return;
      const ok = !errorOf(r) && !r.data?.problem && (!f.url.startsWith("/api/market/bars") || r.data?.bars?.length > 0);
      f.good = ok ? f.good + 1 : 0;
      if (f.good >= BACK_AFTER) {
        fallen = null;
        stopRetry();
        return void flip(() => void show(symbol, true));
      }
    }
    if (waiting !== null && !quietNow()) void show(symbol, true);
  }

  function schwabEmpty(words: string) {
    clearBox(h("div", { class: "chart-empty" }, `${words} `, h("button", { type: "button", class: "mini", onclick: useIbkr }, "USE IBKR")));
    toolsWithoutBars(draw.tools, draw.info, "Nothing can be drawn without the chart's bars.");
    sayBars();
    schwabProblem = words;
    paintMark();
  }

  function useIbkr() {
    pickSeq++;
    if (!chart) return fallBack(schwabProblem ?? "Schwab sent no bars", null, true);
    fallBack(`Schwab's quote could not be read: ${schwabProblem ?? ""}`, `/api/schwab/quote?symbol=${encodeURIComponent(symbol)}`, true);
  }

  function setSource(s: Source) {
    if (s === source) return;
    if (source === "alpaca" || s === "alpaca") lastQuote = null;
    stopRecording();
    source = s;
    if (!supportsExt(s)) {
      ext = false;
    } else if (s === "webull" || s === "moomoo" || s === "alpaca") {
      if (overrides?.axis?.sessionHours !== undefined) {
        ext = overrides.axis.sessionHours === "extended" || overrides.axis.sessionHours === "overnight";
      } else if (hasSavedGlobalOrCachedSettings()) {
        const gMode = getGlobalChartSettings().axis.sessionHours;
        ext = gMode === "extended" || gMode === "overnight";
      } else if (explicitExtGiven) {
        ext = given.ext!;
      } else {
        ext = load(EXT_KEY, (v): v is boolean => typeof v === "boolean", true);
      }
    }
    paintExtBtn();
    extBtn.hidden = onIbkr() || (onSchwab() && status?.ext !== true);
    lastReplayExt = ext;
    lastSessionHours = effectiveSessionHours();
    lastQuoteAt = lastQuoteByFeed.get(`${source}:${symbol}`)?.at;
    replayView.source = source;
    replayView.ext = ext;
    replayView.sessionHours = lastSessionHours;
    replayView.lastQuoteAt = lastQuoteAt;
    opts.onSource?.(s);
    paintHeader();
    told();
  }

  async function pickSource(s: Source, optsPick: { silent?: boolean } = {}) {
    if (s !== source) stopRecording();
    if (!optsPick.silent) preferredSource = null;
    const mine = ++pickSeq;
    if (s === "alpaca") {
      const a = await alpacaStatus();
      if (gone() || mine !== pickSeq) return;
      if (!a.usable) {
        al = a;
        if (optsPick.silent) {
          const w = wb ?? (await webullStatus());
          if (gone() || mine !== pickSeq) return;
          wb = w;
          if (w.usable) {
            pickedAlpaca = false;
            pickedMoomoo = false;
            pickedWebull = true;
            pickedIbkr = false;
            if (symbol) return void show(symbol);
            return setSource("webull");
          }
          const m = mm ?? (await moomooStatus());
          if (gone() || mine !== pickSeq) return;
          mm = m;
          if (m.usable) {
            pickedAlpaca = false;
            pickedMoomoo = true;
            pickedWebull = false;
            pickedIbkr = false;
            if (symbol) return void show(symbol);
            return setSource("moomoo");
          }
          const fb: Source = status?.signed_in ? "schwab" : (altNonIbkr() ?? "ibkr");
          pickedAlpaca = fb === "alpaca";
          pickedMoomoo = fb === "moomoo";
          pickedWebull = fb === "webull";
          pickedIbkr = fb === "ibkr";
          if (symbol) return void show(symbol);
          return setSource(fb);
        }
        clear(line, `ALPACA: ${a.words || "Alpaca market data is not usable"} `, h("a", { href: "/setup?tab=brokers", "data-nav": "1" }, "Setup"));
        line.hidden = false;
        return;
      }
      al = a;
      alpacaFeed = a.feed;
      alpacaStreamConnected = a.stream_connected;
      pickedAlpaca = true;
      pickedMoomoo = false;
      pickedWebull = false;
      pickedIbkr = false;
      save(SOURCE_KEY, "alpaca");
      if (symbol) return void show(symbol);
      return setSource("alpaca");
    }
    if (s === "moomoo") {
      const m = await moomooStatus();
      if (gone() || mine !== pickSeq) return;
      if (!m.usable) {
        mm = m;
        if (optsPick.silent) {
          const w = wb ?? (await webullStatus());
          if (gone() || mine !== pickSeq) return;
          wb = w;
          if (w.usable) {
            pickedAlpaca = false;
            pickedMoomoo = false;
            pickedWebull = true;
            pickedIbkr = false;
            if (symbol) return void show(symbol);
            return setSource("webull");
          }
          const fb: Source = status?.signed_in ? "schwab" : (altNonIbkr() ?? "ibkr");
          pickedAlpaca = fb === "alpaca";
          pickedMoomoo = fb === "moomoo";
          pickedWebull = fb === "webull";
          pickedIbkr = fb === "ibkr";
          if (symbol) return void show(symbol);
          return setSource(fb);
        }
        clear(line, `MOOMOO: ${m.words || "Moomoo is not usable"} `, h("a", { href: "/setup?tab=brokers", "data-nav": "1" }, "Setup"));
        line.hidden = false;
        return;
      }
      mm = m;
      void get("/api/moomoo/quota").then((q) => {
        if (gone() || mine !== pickSeq) return;
        const hq = q.data?.history;
        mmQuota = hq ? `${hq.used} used, ${hq.available} left${hq.next_free_at ? `, next frees ${String(hq.next_free_at)}` : ""}` : "";
        paintCount();
      });
      pickedAlpaca = false;
      pickedMoomoo = true;
      pickedWebull = false;
      pickedIbkr = false;
      save(SOURCE_KEY, "moomoo");
      if (symbol) return void show(symbol);
      return setSource("moomoo");
    }
    if (s === "webull") {
      const w = await webullStatus();
      if (gone() || mine !== pickSeq) return;
      if (!w.usable) {
        wb = w;
        if (optsPick.silent) {
          const m = mm ?? (await moomooStatus());
          if (gone() || mine !== pickSeq) return;
          mm = m;
          if (m.usable) {
            pickedAlpaca = false;
            pickedMoomoo = true;
            pickedWebull = false;
            pickedIbkr = false;
            if (symbol) return void show(symbol);
            return setSource("moomoo");
          }
          const fb: Source = status?.signed_in ? "schwab" : (altNonIbkr() ?? "ibkr");
          pickedAlpaca = fb === "alpaca";
          pickedMoomoo = fb === "moomoo";
          pickedWebull = fb === "webull";
          pickedIbkr = fb === "ibkr";
          if (symbol) return void show(symbol);
          return setSource(fb);
        }
        clear(line, `WEBULL: ${w.words || "Webull access is not usable"} `, h("a", { href: "/setup?tab=brokers", "data-nav": "1" }, "Setup"));
        line.hidden = false;
        return;
      }
      wb = w;
      pickedAlpaca = false;
      pickedMoomoo = false;
      pickedWebull = true;
      pickedIbkr = false;
      save(SOURCE_KEY, "webull");
      if (symbol) return void show(symbol);
      return setSource("webull");
    }
    pickedAlpaca = false;
    pickedMoomoo = false;
    pickedWebull = false;
    pickedIbkr = s === "ibkr";
    save(SOURCE_KEY, s);
    if (s === "schwab") {
      fallen = null;
      stopRetry();
    }
    if (symbol) void show(symbol);
    else setSource(s);
  }

  const onBrokerChanged = (e: Event) => {
    if (gone() || !started) return;
    const detail = (e as CustomEvent).detail as { broker?: ActiveBroker; syncChart?: boolean } | undefined;
    if (!detail?.broker || detail.syncChart === false) return;
    const targetSrc = brokerMeta(detail.broker).chartSource;
    if (targetSrc !== source) void pickSource(targetSrc, { silent: true });
  };
  const onToneChanged = () => {
    if (gone() || !chart) return;
    applyChartOptions();
  };
  if (typeof window !== "undefined") {
    window.addEventListener(BROKER_EVENT, onBrokerChanged);
    window.addEventListener(TONE_EVENT, onToneChanged);
  }

  function toggleExt() {
    stopRecording();
    ext = !ext;
    save(EXT_KEY, ext);
    if (overrides?.axis?.sessionHours !== undefined || hasSavedGlobalOrCachedSettings()) {
      const gMode = getGlobalChartSettings().axis.sessionHours;
      const curMode = effectiveSettings().axis.sessionHours;
      const wantMode = ext ? (curMode === "overnight" || isOvernightContext() ? "overnight" : "extended") : "regular";
      const nextAxis = { ...(overrides?.axis ?? {}) };
      if (wantMode === gMode) delete nextAxis.sessionHours;
      else nextAxis.sessionHours = wantMode;
      const nextOv: PartialChartSettings = { ...(overrides ?? {}) };
      if (Object.keys(nextAxis).length > 0) nextOv.axis = nextAxis;
      else delete nextOv.axis;
      overrides = isEmptyPartialSettings(nextOv) ? undefined : nextOv;
    }
    told();
    paintExtBtn();
    syncReplaySessionHours();
    intra.clear();
    clearCaptureIntra();
    stopBackfillTimer();
    backfillTicks = [];
    maxBackfillMs = -Infinity;
    backfillKey = "";
    if (isIntra(size)) void pick(range, size, false);
  }

  function cadence(): number {
    const cur = livePhase();
    if (cur === "regular") return QUOTE_MS.regular;
    if (cur === "pre" || cur === "post" || cur === "night") return QUOTE_MS.around;
    return QUOTE_MS.closed;
  }

  function webullQuoteMs(): number {
    const cur = livePhase();
    if (cur === "regular") return WEBULL_QUOTE_MS.regular;
    if (cur === "pre" || cur === "post" || cur === "night") return WEBULL_QUOTE_MS.around;
    return WEBULL_QUOTE_MS.closed;
  }

  function startQuotes() {
    const had = priceQuote !== null;
    stopQuotes();
    if (had && chart) priceHeard?.();
    if (gone() || !chart) return;
    if (onAlpaca()) {
      const id = qLoop;
      if (detectInstrumentKind(symbol) === "crypto") {
        const runCrypto = async () => {
          qTimer = null;
          if (id !== qLoop || !chart || gone()) return;
          if (away()) return;
          await pollAlpacaQuote(id);
          if (id === qLoop && chart && !away()) qTimer = setTimeout(runCrypto, 2000);
        };
        void runCrypto();
        return;
      }
      const scheduleFallbackPoll = () => {
        const run = async () => {
          qTimer = null;
          if (id !== qLoop || !chart || gone() || liveSse) return;
          if (away()) return;
          await pollAlpacaQuote(id);
          if (id === qLoop && chart && !away() && !liveSse) qTimer = setTimeout(run, 500);
        };
        if (qTimer === null && id === qLoop && chart && !away() && !liveSse) {
          qTimer = setTimeout(run, 500);
        }
      };
      void pollAlpacaQuote(id);
      const ES = (globalThis as any).EventSource;
      if (typeof ES === "function") {
        try {
          const es: EventSource = new ES(`/api/alpaca/stream?symbol=${encodeURIComponent(symbol)}`);
          liveSse = es;
          es.addEventListener("ready", (ev: Event) => {
            if (id !== qLoop || liveSse !== es || gone() || !chart) return;
            try {
              const d = JSON.parse((ev as MessageEvent).data ?? "{}");
              if (typeof d.feed === "string" && d.feed) alpacaFeed = d.feed;
              if (typeof d.stream_connected === "boolean") alpacaStreamConnected = d.stream_connected;
              if (Array.isArray(d.recent_trades) && d.recent_trades.length) {
                for (const item of d.recent_trades) {
                  if (Array.isArray(item) && item.length >= 2) {
                    const ms = Number(item[0]);
                    const px = pos(Number(item[1]));
                    const sz = Number(item[2] ?? 0);
                    if (Number.isFinite(ms) && px !== null) recordLiveTick(ms, px, Number.isFinite(sz) && sz >= 0 ? sz : 0);
                  }
                }
                if (isSecondTf(customTf) && chart && main) build(false);
              }
              if (d.quote && pos(d.quote.last) !== null) applyAlpacaLiveData(d.quote);
              else paintMark();
            } catch {
            }
          });
          es.addEventListener("tick", (ev: Event) => {
            if (id !== qLoop || liveSse !== es || gone() || !chart) return;
            try {
              const d = JSON.parse((ev as MessageEvent).data ?? "{}");
              alpacaStreamConnected = true;
              applyAlpacaLiveData(d);
            } catch {
            }
          });
          es.onerror = () => {
            if (liveSse === es) {
              es.close();
              liveSse = null;
            }
            scheduleFallbackPoll();
          };
          return;
        } catch {
          liveSse = null;
        }
      }
      scheduleFallbackPoll();
      return;
    }
    if (onWebull()) {
      const id = qLoop;
      const run = async () => {
        qTimer = null;
        if (id !== qLoop || !chart || gone()) return;
        if (away()) return;
        const res = await pollWebullQuote(id);
        if (id === qLoop && chart && !away()) {
          qTimer = setTimeout(run, res === "rate_limited" ? WEBULL_RATE_BACKOFF_MS : webullQuoteMs());
        }
      };
      void run();
      return;
    }
    if (!(onSchwab() || status?.signed_in === true)) return;
    if (away()) return;
    const id = qLoop;
    const run = async () => {
      qTimer = null;
      if (id !== qLoop || !chart || gone() || (liveSse && livePhase() !== "night")) return;
      if (away()) return;
      await pollQuote(id);
      if (id === qLoop && chart && !away() && (!liveSse || livePhase() === "night")) qTimer = setTimeout(run, cadence());
    };
    const scheduleFallbackPoll = () => {
      if (qTimer === null && id === qLoop && chart && !away() && (!liveSse || livePhase() === "night")) {
        qTimer = setTimeout(run, cadence());
      }
    };
    const ES = (globalThis as any).EventSource;
    if (onSchwab() && typeof ES === "function") {
      void pollQuote(id);
      try {
        const es: EventSource = new ES(`/api/schwab/stream?symbol=${encodeURIComponent(symbol)}`);
        liveSse = es;
        es.addEventListener("ready", (ev: Event) => {
          if (id !== qLoop || liveSse !== es || gone() || !chart) return;
          try {
            const d = JSON.parse((ev as MessageEvent).data ?? "{}");
            if (typeof d.stream_connected === "boolean") schwabStreamConnected = d.stream_connected;
            if (Array.isArray(d.recent_trades) && d.recent_trades.length) {
              for (const item of [...d.recent_trades].reverse()) {
                const ms = Number(item?.time_ms ?? item?.trade_ms);
                const px = pos(Number(item?.price));
                const sz = Number(item?.size ?? 0);
                if (Number.isFinite(ms) && px !== null) recordLiveTick(ms, px, Number.isFinite(sz) && sz >= 0 ? sz : 0);
              }
              if (isSecondTf(customTf) && chart && main) build(false);
            }
            if (d.quote && pos(d.quote.last) !== null) applySchwabLiveData(d.quote);
            else paintMark();
          } catch {
          }
        });
        es.addEventListener("quote", (ev: Event) => {
          if (id !== qLoop || liveSse !== es || gone() || !chart) return;
          try {
            const d = JSON.parse((ev as MessageEvent).data ?? "{}");
            schwabStreamConnected = true;
            applySchwabLiveData(d);
          } catch {
          }
        });
        es.addEventListener("tick", (ev: Event) => {
          if (id !== qLoop || liveSse !== es || gone() || !chart) return;
          try {
            const d = JSON.parse((ev as MessageEvent).data ?? "{}");
            schwabStreamConnected = true;
            const ms = Number(d.time_ms ?? d.trade_ms);
            const px = pos(Number(d.price));
            const sz = Number(d.size ?? 0);
            if (Number.isFinite(ms) && px !== null) {
              const vol = Number.isFinite(sz) && sz >= 0 ? sz : 0;
              recordLiveTick(ms, px, vol);
              if (isSecondTf(customTf) && chart && main) {
                applySecondTick(ms, px, vol, pos(lastQuote?.bid), pos(lastQuote?.ask));
              }
            }
          } catch {
          }
        });
        es.addEventListener("status", (ev: Event) => {
          if (id !== qLoop || liveSse !== es || gone() || !chart) return;
          try {
            const d = JSON.parse((ev as MessageEvent).data ?? "{}");
            if (typeof d.stream_connected === "boolean") schwabStreamConnected = d.stream_connected;
            paintMark();
          } catch {
          }
        });
        es.onerror = () => {
          if (liveSse === es) {
            es.close();
            liveSse = null;
          }
          schwabStreamConnected = false;
          paintMark();
          scheduleFallbackPoll();
        };
        if (livePhase() === "night") scheduleFallbackPoll();
        return;
      } catch {
        liveSse = null;
        schwabStreamConnected = false;
      }
    }
    void run();
  }

  function applySchwabLiveData(d: Record<string, unknown>) {
    const prev = lastQuote?.symbol === symbol ? lastQuote : null;
    const lastPx = pos(d.last);
    if (lastPx === null) {
      if (prev) {
        const bidPx = pos(d.bid);
        const askPx = pos(d.ask);
        if (bidPx !== null) prev.bid = bidPx;
        if (askPx !== null) prev.ask = askPx;
        const refPx = pos(prev.last);
        if (refPx !== null) qtAddon.onPriceTick(symbol, refPx, pos(prev.bid), pos(prev.ask), livePhase());
      }
      paintMark();
      return;
    }
    const qt = typeof d.quote_time === "number" && Number.isFinite(d.quote_time) ? d.quote_time : prev?.quote_time;
    const tt = typeof d.trade_time === "number" && Number.isFinite(d.trade_time) ? d.trade_time : (prev?.trade_time ?? qt ?? Date.now());
    if (prev && typeof prev.trade_time === "number" && typeof tt === "number" && tt < prev.trade_time) {
      return;
    }
    const closePx = pos(d.close) ?? pos(prev?.close);
    const prevVol = typeof prev?.volume === "number" && Number.isFinite(prev.volume) ? prev.volume : undefined;
    const nextVol = typeof d.volume === "number" && Number.isFinite(d.volume) ? d.volume : prevVol;
    const nextRelVol =
      typeof d.rel_vol === "number" && Number.isFinite(d.rel_vol)
        ? d.rel_vol
        : nextVol !== undefined && prevVol !== undefined && prevVol > 0 && nextVol > prevVol && typeof prev?.rel_vol === "number" && Number.isFinite(prev.rel_vol)
          ? (prev.rel_vol * nextVol) / prevVol
          : prev?.rel_vol;
    const merged: Record<string, unknown> = {
      ...(prev ?? {}),
      symbol,
      last: lastPx,
      bid: pos(d.bid) ?? pos(prev?.bid),
      ask: pos(d.ask) ?? pos(prev?.ask),
      bid_size: typeof d.bid_size === "number" && Number.isFinite(d.bid_size) ? d.bid_size : prev?.bid_size,
      ask_size: typeof d.ask_size === "number" && Number.isFinite(d.ask_size) ? d.ask_size : prev?.ask_size,
      open: pos(d.open) ?? pos(prev?.open),
      high: pos(d.high) ?? pos(prev?.high),
      low: pos(d.low) ?? pos(prev?.low),
      close: closePx,
      prev_close: pos(d.prev_close) ?? closePx ?? pos(prev?.prev_close),
      volume: nextVol,
      rel_vol: nextRelVol,
      net_change: typeof d.net_change === "number" && Number.isFinite(d.net_change) ? d.net_change : prev?.net_change,
      net_pct: typeof d.net_pct === "number" && Number.isFinite(d.net_pct) ? d.net_pct : prev?.net_pct,
      change_pct: typeof d.change_pct === "number" && Number.isFinite(d.change_pct) ? d.change_pct : prev?.change_pct,
      regular_last: pos(d.regular_last) ?? pos(prev?.regular_last) ?? lastPx,
      regular_time: typeof d.regular_time === "number" && Number.isFinite(d.regular_time) ? d.regular_time : (prev?.regular_time ?? tt),
      regular_trade_time: typeof d.regular_trade_time === "number" && Number.isFinite(d.regular_trade_time) ? d.regular_trade_time : (prev?.regular_trade_time ?? tt),
      quote_time: qt ?? tt,
      trade_time: tt,
      trade_size: 0,
      age_s: typeof d.age_s === "number" && Number.isFinite(d.age_s) ? d.age_s : 0,
      realtime: true,
      stream_connected: true,
      src: String(d.src ?? "Schwab Streamer (real-time)"),
    };
    schwabProblem = null;
    lastQuote = merged;
    if (onSchwab()) {
      const now = freshNowMs();
      recordQuote(merged, "schwab");
      applyCaptureQuote(merged, now);
      noteQuoteAt("schwab", merged, now);
    }
    priceQuote = { q: merged, at: Date.now() };
    ageQuote();
    if (onSchwab()) applyQuote(merged);
    syncAxisReferenceLines();
    syncCountdownTimer();
    paintCountdown();
    priceHeard?.();
    if (hover === null && shown.length) paintRead();
    paintMark();
  }

  function applyAlpacaLiveData(d: {
    last?: unknown;
    size?: unknown;
    bid?: unknown;
    ask?: unknown;
    open?: unknown;
    high?: unknown;
    low?: unknown;
    close?: unknown;
    volume?: unknown;
    trade_ms?: unknown;
    quote_time_ms?: unknown;
    feed?: unknown;
    src?: unknown;
  }) {
    if (typeof d.feed === "string" && d.feed) alpacaFeed = d.feed;
    const feedUpper = (alpacaFeed || "iex").toUpperCase();
    const prev = lastQuote?.symbol === symbol ? lastQuote : null;
    const lastPx = pos(d.last);
    const bidPx = pos(d.bid);
    const askPx = pos(d.ask);
    if (lastPx === null) {
      if (prev && (bidPx !== null || askPx !== null)) {
        if (bidPx !== null) prev.bid = bidPx;
        if (askPx !== null) prev.ask = askPx;
        const refPx = pos(prev.last);
        if (refPx !== null) qtAddon.onPriceTick(symbol, refPx, pos(prev.bid), pos(prev.ask), livePhase());
        // A new bid or ask on the stream is of this moment: the last trade still stands.
        if (priceQuote?.q === prev) priceQuote = { q: prev, at: Date.now(), age: 0 };
      }
      paintMark();
      return;
    }
    // The trade may be older than the last bid and ask heard: the newest of them counts.
    const ages = [ageOf(d), priceQuote?.q === prev && typeof priceQuote?.age === "number" ? priceQuote.age + unheard() : null].filter((x) => x !== null);
    const age = ages.length ? Math.min(...ages) : null;
    const atMs = typeof d.trade_ms === "number" && Number.isFinite(d.trade_ms) ? d.trade_ms : Date.now();
    const normalized = {
      symbol,
      last: lastPx,
      regular_last: lastPx,
      trade_time: atMs,
      regular_time: atMs,
      regular_trade_time: atMs,
      bid: bidPx ?? pos(prev?.bid),
      ask: askPx ?? pos(prev?.ask),
      open: pos(d.open) ?? pos(prev?.open),
      high: pos(d.high) ?? pos(prev?.high),
      low: pos(d.low) ?? pos(prev?.low),
      close: pos(d.close) ?? pos(prev?.close),
      volume: typeof d.volume === "number" && Number.isFinite(d.volume) ? d.volume : prev?.volume,
      one_exchange: feedUpper !== "SIP" && feedUpper !== "CRYPTO",
      trade_size: typeof d.size === "number" && Number.isFinite(d.size) && d.size >= 0 ? d.size : 0,
      src: String(d.src ?? `Alpaca ${feedUpper}`),
    };
    lastQuote = normalized;
    if (onAlpaca()) {
      const now = freshNowMs();
      recordQuote(normalized, "alpaca");
      applyCaptureQuote(normalized, now);
      noteQuoteAt("alpaca", normalized, now);
    }
    priceQuote = { q: normalized, at: Date.now(), age };
    ageQuote();
    if (onAlpaca()) applyQuote(normalized);
    syncAxisReferenceLines();
    syncCountdownTimer();
    paintCountdown();
    priceHeard?.();
    if (hover === null && shown.length) paintRead();
    paintMark();
  }

  async function pollWebullQuote(id: number): Promise<"ok" | "rate_limited" | "other"> {
    const t0 = token;
    const isCrypto = detectInstrumentKind(symbol) === "crypto";
    const r = await askWithin(
      `/api/webull/quotes?symbols=${encodeURIComponent(symbol)}${isCrypto ? "&market=crypto" : ""}`,
      QUOTE_WAIT_MS,
    );
    if (id !== qLoop || t0 !== token) return "other";
    const err = errorOf(r) ?? r.data?.problem;
    if (err) return isRateLimitedText(err) ? "rate_limited" : "other";
    const list: any[] = Array.isArray(r.data?.quotes) ? r.data.quotes : [];
    const row = list.find((x) => String(x?.symbol ?? "").toUpperCase() === symbol) ?? list[0];
    if (!row) return "other";
    const curPhase = livePhase();
    const rawPx = isCrypto
      ? pos(row.last)
      : curPhase === "night"
        ? (pos(row.overnight_last) ?? pos(row.ext_last) ?? pos(row.last))
        : curPhase === "pre" || curPhase === "post"
          ? (pos(row.ext_last) ?? pos(row.last))
          : pos(row.last);
    if (rawPx === null) return "other";
    const bidPx = isCrypto ? pos(row.bid) : curPhase === "night" ? (pos(row.overnight_bid) ?? pos(row.bid)) : pos(row.bid);
    const askPx = isCrypto ? pos(row.ask) : curPhase === "night" ? (pos(row.overnight_ask) ?? pos(row.ask)) : pos(row.ask);
    const rawMs =
      curPhase === "night"
        ? (row.overnight_trade_ms ?? row.ext_trade_ms ?? row.quote_time_ms ?? row.last_trade_ms)
        : curPhase === "pre" || curPhase === "post"
          ? (row.ext_trade_ms ?? row.quote_time_ms ?? row.last_trade_ms)
          : (row.last_trade_ms ?? row.quote_time_ms);
    const regMs = typeof row.last_trade_ms === "number" && Number.isFinite(row.last_trade_ms) ? row.last_trade_ms : undefined;
    const atMs = typeof rawMs === "number" && Number.isFinite(rawMs) ? rawMs : Date.now();
    const normalized = {
      symbol,
      last: rawPx,
      regular_last: pos(row.last) ?? rawPx,
      trade_time: atMs,
      regular_time: regMs ?? atMs,
      regular_trade_time: regMs ?? atMs,
      bid: bidPx,
      ask: askPx,
      open: pos(row.open),
      high: pos(row.high),
      low: pos(row.low),
      close: pos(row.close),
      volume: typeof row.volume === "number" && Number.isFinite(row.volume) ? row.volume : undefined,
      src: String(row.src ?? "Webull"),
    };
    lastQuote = normalized;
    if (onWebull()) {
      const now = freshNowMs();
      recordQuote(normalized, "webull");
      applyCaptureQuote(normalized, now);
      noteQuoteAt("webull", normalized, now);
    }
    priceQuote = { q: normalized, at: Date.now(), age: ageOf(row) };
    ageQuote();
    if (onWebull()) applyQuote(normalized);
    syncAxisReferenceLines();
    syncCountdownTimer();
    paintCountdown();
    priceHeard?.();
    if (hover === null && shown.length) paintRead();
    return "ok";
  }

  async function pollAlpacaQuote(id: number) {
    const t0 = token;
    const r = await askWithin(`/api/alpaca/quotes?symbols=${encodeURIComponent(symbol)}`, QUOTE_WAIT_MS);
    if (id !== qLoop || t0 !== token) return;
    if (typeof r.data?.feed === "string" && r.data.feed) alpacaFeed = String(r.data.feed);
    if (typeof r.data?.stream_connected === "boolean") alpacaStreamConnected = r.data.stream_connected;
    const err = errorOf(r) ?? r.data?.problem;
    const list: any[] = Array.isArray(r.data?.quotes) ? r.data.quotes : [];
    const row = list.find((x) => String(x?.symbol ?? "").toUpperCase() === symbol) ?? list[0];
    if (err || !row) return paintMark();
    if (pos(row.last) === null) return paintMark();
    applyAlpacaLiveData({
      last: row.last,
      bid: row.bid,
      ask: row.ask,
      open: row.open,
      high: row.high,
      low: row.low,
      close: row.close,
      volume: row.volume,
      trade_ms: row.last_trade_ms,
      quote_time_ms: row.quote_time_ms,
      feed: r.data?.feed ?? row.feed,
      src: row.src,
    });
  }

  async function pollQuote(id: number) {
    const t0 = token;
    const r = await askWithin(`/api/schwab/quote?symbol=${encodeURIComponent(symbol)}`, QUOTE_WAIT_MS);
    if (id !== qLoop || t0 !== token) return;
    if (typeof r.data?.phase === "string") phase = r.data.phase;
    if (r.data?.session) session = r.data.session;
    const err = errorOf(r) ?? r.data?.problem;
    if (err) {
      schwabProblem = String(err);
      priceHeard?.();
      return paintMark();
    }
    schwabProblem = null;
    lastQuote = r.data;
    if (onSchwab()) {
      const now = freshNowMs();
      recordQuote(lastQuote, "schwab");
      applyCaptureQuote(lastQuote, now);
      noteQuoteAt("schwab", lastQuote, now);
    }
    priceQuote = { q: r.data, at: Date.now() };
    ageQuote();
    if (onSchwab()) applyQuote(r.data);
    syncAxisReferenceLines();
    syncCountdownTimer();
    paintCountdown();
    priceHeard?.();
    if (hover === null && shown.length) paintRead();
    paintMark();
  }

  function patchLiveBars(
    q: any,
    tr: { at: number; px: number },
    intraBars: IBar[] | undefined,
    dailyBars: PBar[],
  ): { grew: boolean; changed: boolean } {
    let grew = false;
    let changed = false;
    if (isIntra(size)) {
      const last = intraBars?.[intraBars.length - 1];
      if (intraBars && last) {
        const px = tr.px;
        const wall = nyWall(tr.at);
        const off = wall - Math.floor(tr.at / 1000);
        const b = barStartFrom(wall, size as IntraSize, last.time);
        if (b === last.time) {
          last.close = px;
          last.high = Math.max(last.high, px);
          last.low = Math.min(last.low, px);
          last.q = true;
          changed = true;
        } else if (b > last.time) {
          intraBars.push({ time: b, utc: b - off, open: px, high: px, low: px, close: px, q: true });
          grew = true;
        }
      }
      return { grew, changed };
    }
    const last = dailyBars[dailyBars.length - 1];
    const today = session?.day;
    if (last && today && nyParts(new Date(tr.at)).date === today) {
      const px = tr.px;
      const hi = pos(q.high);
      const lo = pos(q.low);
      const ranged = hi !== null && lo !== null && lo <= px && px <= hi;
      if (last.time === today) {
        last.close = px;
        last.high = Math.max(last.high, px, ranged ? hi : px);
        last.low = Math.min(last.low, px, ranged ? lo : px);
        last.q = true;
        changed = true;
      } else if (last.time < today) {
        const open = pos(q.open);
        const o = open !== null && (!ranged || (lo <= open && open <= hi)) ? open : px;
        dailyBars.push({ time: today, open: o, high: Math.max(ranged ? hi : px, px, o), low: Math.min(ranged ? lo : px, px, o), close: px, q: true, ...(typeof q.volume === "number" ? { volume: q.volume } : {}) });
        grew = true;
      }
    }
    return { grew, changed };
  }

  function applyCaptureTradeToBars(bars: IBar[], s: IntraSize, tr: { at: number; px: number }): boolean {
    const last = bars[bars.length - 1];
    if (!last) return false;
    const px = tr.px;
    const wall = nyWall(tr.at);
    const off = wall - Math.floor(tr.at / 1000);
    const b = captureBarBucket(bars, s, wall);
    if (b > last.time) {
      bars.push({ time: b, utc: b - off, open: px, high: px, low: px, close: px, q: true });
      return true;
    }
    const spanSec = SIZE_SECS[s];
    let insertAt = 0;
    for (let i = bars.length - 1; i >= 0; i--) {
      const bar = bars[i];
      if (wall >= bar.time && wall < bar.time + spanSec) {
        bar.high = Math.max(bar.high, px);
        bar.low = Math.min(bar.low, px);
        bar.close = px;
        bar.q = true;
        return true;
      }
      if (bar.time < b) {
        insertAt = i + 1;
        break;
      }
    }
    if (b < bars[0].time) return false;
    if (bars[insertAt]?.time === b) {
      const bar = bars[insertAt];
      bar.high = Math.max(bar.high, px);
      bar.low = Math.min(bar.low, px);
      bar.close = px;
      bar.q = true;
      return true;
    }
    bars.splice(insertAt, 0, { time: b, utc: b - off, open: px, high: px, low: px, close: px, q: true });
    return true;
  }

  function applyCaptureQuote(q: any, now = freshNowMs(), validatedNow?: number) {
    if (!chart || !main || typeof q?.trade_time !== "number") return;
    if (q.symbol && q.symbol !== symbol) return;
    let cutoff = now;
    if (validatedNow === undefined) {
      const m = chartClock.mono();
      const d = chartClock.now();
      if (!clockValidatedForCapture(m, d)) {
        if (freshAnchor === null) {
          if (provisionalCaptureQuotes.length >= 64) provisionalCaptureQuotes.shift();
          provisionalCaptureQuotes.push({
            feed: source,
            sym: symbol,
            size,
            ext,
            sessionHours: effectiveSessionHours(),
            session,
            applyBars: true,
            q,
            recvMono: m,
            recvDevice: d,
            recvPosDrift: globalPosDrift(),
            recvEpoch: globalDiscontinuityEpoch,
            recvSleepEpoch: globalSleepEpoch,
            recvOrder: nextClockOrder(),
          });
        }
        return;
      }
      cutoff = freshNowAt(m);
    } else {
      cutoff = validatedNow;
    }
    const tr = quoteTrade(q, size, ext, effectiveSessionHours(), session);
    if (!tr || !Number.isFinite(tr.at) || !Number.isFinite(tr.px) || tr.px <= 0 || tr.at > cutoff) return;
    const prevAt = lastQuoteByFeed.get(`${source}:${symbol}`)?.at;
    if (prevAt !== undefined && tr.at < prevAt) return;
    const captureBars = isIntra(size) ? captureIntra.get(size) : undefined;
    let qBucket: number | undefined;
    let qWatermark: number | undefined;
    if (captureBars && captureBars.length > 0) {
      qBucket = captureBarBucket(captureBars, size as IntraSize, nyWall(tr.at));
      qWatermark = barSampleByBucket.get(size)?.get(qBucket);
      if (qWatermark !== undefined && tr.at <= qWatermark) return;
    }
    let { grew, changed } = patchLiveBars(q, tr, captureBars, captureDaily);
    if (
      !grew &&
      !changed &&
      captureBars &&
      captureBars.length > 0 &&
      qBucket !== undefined &&
      qBucket >= captureBars[0].time &&
      qBucket < captureBars[captureBars.length - 1].time
    ) {
      if (applyCaptureTradeToBars(captureBars, size as IntraSize, tr)) changed = true;
    }
    if (isIntra(size) && (grew || changed)) {
      const list = captureQuotes.get(size) ?? [];
      const prev = list[list.length - 1];
      if (!prev || prev.at !== tr.at || prev.px !== tr.px) {
        list.push({ at: tr.at, px: tr.px });
        if (list.length > 2000) list.shift();
        captureQuotes.set(size, list);
      }
    }
    if (grew || changed) replayView = { ...replayView, shown: captureShownFromHeld(), session };
  }

  function recordLiveTick(atMs: number, px: number, vol = 0) {
    if (!Number.isFinite(atMs) || !Number.isFinite(px) || px <= 0) return;
    if (Number.isFinite(maxBackfillMs) && atMs <= maxBackfillMs) return;
    const wall = nyWall(atMs);
    const utc = Math.floor(atMs / 1000);
    const histBars = intra.get("1m")?.bars ?? intra.get(size)?.bars;
    const lastHist = histBars && histBars.length ? histBars[histBars.length - 1].time : undefined;
    if (lastHist !== undefined) {
      const tickDay = Math.floor((wall - 4 * 3600) / 86400);
      const histDay = Math.floor((lastHist - 4 * 3600) / 86400);
      if (tickDay < histDay || wall < lastHist - 300) return;
    }
    const v = Number.isFinite(vol) && vol >= 0 ? vol : 0;
    if (v === 0) {
      const prev = liveTicks[liveTicks.length - 1];
      if (prev && (prev.vol ?? 0) === 0 && (prev.ms ?? prev.wall * 1000) === atMs && prev.px === px) return;
    }
    liveTicks.push({ wall, utc, ms: atMs, px, vol: v });
    if (liveTicks.length > 3600) liveTicks.shift();
  }

  function updateMainSeriesPoint(b: CBar) {
    if (!main) return;
    const t = b.time as Time;
    const up = b.close >= b.open;
    const pal = paletteOf();
    if (type === "line" || type === "linemarkers" || type === "step" || type === "area" || type === "baseline") main.update({ time: t, value: b.close } as any);
    else if (type === "columns") main.update({ time: t, value: b.close, color: shown.length > 1 && b.close < shown[shown.length - 2].close ? pal.down : pal.up } as any);
    else main.update(type === "volcandles" ? volumeCandle(b, pal.up, pal.down) : ({ time: t, open: b.open, high: b.high, low: b.low, close: b.close } as any));
    if (volSeries) volSeries.update({ time: t, value: b.volume ?? 0, color: up ? pal.volUp : pal.volDown } as any);
  }

  function applySecondTick(atMs: number, px: number, vol = 0, bid?: number | null, ask?: number | null) {
    const parsed = parseCustomTf(customTf ?? "");
    if (!parsed || parsed.unit !== "s" || !chart || !main) return;
    const v = Number.isFinite(vol) && vol >= 0 ? vol : 0;
    if (v === 0 && Number.isFinite(maxBackfillMs) && atMs <= maxBackfillMs) return;
    const stepSec = parsed.seconds;
    const wall = nyWall(atMs);
    const bucket = Math.floor(wall / stepSec) * stepSec;
    const utc = Math.floor(atMs / 1000) - (wall - bucket);
    const last = shown[shown.length - 1] as IBar | undefined;
    if (last && typeof last.time === "number" && bucket < last.time) return;
    const grew = !last || last.time < bucket;
    let b: IBar;
    if (last && last.time === bucket) {
      last.close = px;
      last.high = Math.max(last.high, px);
      last.low = Math.min(last.low, px);
      last.volume = (last.volume ?? 0) + v;
      last.q = true;
      b = last;
    } else {
      b = { time: bucket, utc, open: px, high: px, low: px, close: px, volume: v, q: true };
      keepPlace();
      shown.push(b);
      laid = shown.length;
    }
    const derivedSeries = type === "heikin" || type === "highlow" || type === "renko" || type === "linebreak" || type === "rangebars" || type === "kagi" || type === "pnf";
    if (derivedSeries) {
      if (firstTap === null && !pressed && Date.now() - lastSecRebuildAt >= 2000) {
        lastSecRebuildAt = Date.now();
        const at = hover;
        build(false);
        if (at !== null && at < shown.length) {
          hover = at;
          paintRead();
        }
      }
      return;
    }
    extendSessionVwap(shown as any);
    updateMainSeriesPoint(b);
    if (isIntra(size) && inds.has("vwap")) {
      lines.vwap = (shown as IBar[]).map((x) => x.vwap ?? null);
      if (typeof b.vwap === "number" && Number.isFinite(b.vwap)) {
        builtinSeries.get("vwap")?.update({ time: b.time as Time, value: b.vwap } as any);
      }
    }
    if ((grew || Date.now() - lastSecRebuildAt >= 2000) && firstTap === null && !pressed) {
      lastSecRebuildAt = Date.now();
      syncIndicatorSeries(paletteOf(), false);
      if (symbol) {
        const span = spanShown() ?? "1 D";
        void qtAddon.sync({ chart, main, bars: shown, lead, day: filled ? firstIndex() : 0, source, range, size, tfLabel: sizeLabel(), ext, symbol, span, inPlace: true, paneHeights: savedPaneHeightsPx, paneRatios: savedPaneRatios });
      }
    }
    if (hover === null) paintRead();
    paintCount();
    paintMarks();
    if (symbol) qtAddon.onPriceTick(symbol, b.close, bid, ask, livePhase());
  }

  function applyQuote(q: any) {
    if (!chart || !main || typeof q.trade_time !== "number") return;
    const vol = typeof q.trade_size === "number" ? q.trade_size : 0;
    const curPhase = livePhase();
    const tr = isIntra(size)
      ? (ext ? (lastTrade(q) ?? regularTrade(q, session)) : regularTrade(q, session))
      : regularTrade(q, session);
    if (!tr) return;
    recordLiveTick(tr.at, tr.px, vol);
    if (isSecondTf(customTf)) {
      applySecondTick(tr.at, tr.px, vol, pos(q.bid), pos(q.ask));
      return;
    }
    const { grew, changed } = patchLiveBars(q, tr, intra.get(size)?.bars, daily);
    if (!grew && !changed) return;
    if (grew && unread()) void tick();
    const before = shown.length;
    const now = shownFromHeld();
    const derivedSeries = type === "heikin" || type === "highlow" || type === "renko" || type === "linebreak" || type === "rangebars" || type === "kagi" || type === "pnf";
    if (grew || now.length !== before || Date.now() - builtAt > REBUILD_MS || derivedSeries) {
      if (firstTap !== null || pressed) return;
      if (!grew && derivedSeries && Date.now() - builtAt < 5000) return;
      const follow = followBy(now.length);
      const at = hover;
      if (!refreshLiveInPlace(follow)) build(false, follow);
      if (at !== null && at < shown.length) {
        hover = at;
        paintRead();
      }
      return;
    }
    shown = now;
    replayView = { ...replayView, shown: captureShownFromHeld(), session };
    undraw?.syncBars(drawingBars(), daily, shown);
    const b = shown[shown.length - 1];
    updateMainSeriesPoint(b);
    if (hover === null) paintRead();
    paintCount();
    paintMarks();
    if (symbol) qtAddon.onPriceTick(symbol, b.close, pos(q.bid), pos(q.ask), curPhase);
  }

  function paintHeader() {
    // One that could not be read again keeps its last figures, dim and marked as old.
    const q = onSchwab() && lastQuote && (lastQuote.symbol === undefined || lastQuote.symbol === symbol) ? lastQuote : null;
    qhHost.hidden = !q;
    if (q) clear(qhHost, quoteHeader(q, phase));
    else clear(qhHost);
    qhHost.querySelector(".qh-last")?.after(oldPrice);
    figures.btn.disabled = (!q || !!opts.dayLine) && !dayVolume.childElementCount;
  }

  function paintMark() {
    mktBadge.update(symbol, undefined, livePhase());
    paintHeader();
    paintLine();
  }

  function paintName() {
    const [source, words] = sourceWords();
    const at = wrong() ? null : timeNow();
    const name = at ? `${source} ${at}` : source;
    if (srcMenu.btn.textContent !== name) srcMenu.btn.textContent = name;
    if (about.textContent !== words) about.textContent = words;
  }

  function sourceWords(): [string, string] {
    if (onWebull()) return ["Webull", wb?.src ?? "Webull's bars"];
    if (onMoomoo()) return ["Moomoo", mm?.src ?? "Moomoo's bars"];
    if (onAlpaca()) {
      const feed = (alpacaFeed || al?.feed || "iex").toUpperCase();
      const words =
        feed === "IEX"
          ? `${al?.src || "Alpaca IEX market data"} (about 2 to 3% of US volume, from 8:00 AM; Webull, Moomoo and Schwab have all of it from 4:00 AM)`
          : (al?.src || `Alpaca ${feed} market data`);
      return [`Alpaca ${feed}`, `${words}${alpacaStreamConnected ? ", as a live stream" : ""}`];
    }
    if (onSchwab()) return ["Schwab", (lastQuote?.src ?? "Schwab quote").replace(/, read at [^;]*/, "")];
    const src = (isIntra(size) ? intra.get(size) : dayHeld)?.src || "IBKR's bars";
    return ["IBKR", lateNow() || !started ? src : `${src}; measured on time`];
  }

  /** Seconds since the source's last quote arrived here. */
  const unheard = () => (priceQuote?.q === lastQuote ? Math.max(0, Date.now() - priceQuote!.at) / 1000 : 0);
  /** Schwab's last quote, as old as it is by now. A live stream sends one only when it changes: there a quiet stock's last quote is the one that stands. */
  function quoteNow(): any {
    if (typeof lastQuote?.age_s !== "number") return lastQuote;
    const age = lastQuote.age_s + unheard();
    return { ...lastQuote, age_s: liveSse && schwabStreamConnected && age <= STANDS_S ? 0 : age };
  }
  const noPrice = (q: any) => pos(q?.last) === null && pos(q?.regular_last) === null;
  /** The same for Alpaca, Webull and Moomoo, by the time their data carries. */
  function oldNow(): string | null {
    if (onSchwab() || onIbkr() || !priceQuote || priceQuote.q !== lastQuote) return null;
    const ph = detectInstrumentKind(symbol) === "crypto" ? "regular" : livePhase();
    // Webull and Moomoo answer every second or so with the last change there was; Alpaca's stream sends each change.
    return oldMark(priceQuote.age ?? null, unheard(), ph, stands(), liveSse || cadence() >= QUOTE_MS.closed ? Infinity : STOPPED_S);
  }
  const stands = () => (onSchwab() ? schwabStreamConnected : !onAlpaca() || alpacaStreamConnected) ? STANDS_S : FRESH_S;
  /** Outside regular hours, the time of the price in view. */
  function timeNow(): string | null {
    if (onIbkr() || !priceQuote || priceQuote.q !== lastQuote || detectInstrumentKind(symbol) === "crypto") return null;
    const age = onSchwab() ? lastQuote.age_s : priceQuote.age;
    return priceTime(typeof age === "number" ? age + unheard() : null, livePhase(), stands());
  }

  function quoteState(): string {
    const q = quoteNow();
    const source: { q?: boolean }[] = isIntra(size) ? (intra.get(size)?.bars ?? []) : daily;
    const polled = source[source.length - 1]?.q === true;
    const slowed = typeof q.slowed === "string" ? ` · SLOWED: ${q.slowed}` : "";
    return `${quoteWords(q, livePhase(), session).text}${schwabStreamConnected ? " · WS" : ""}${noPrice(q) ? " · NO PRICE" : ""}${polled ? " · BUILT FROM QUOTES" : ""}${slowed}`;
  }

  /** The first thing wrong with the source, in a word or two, and whether the price in view is old for it. */
  function wrong(): { words: string; old: boolean } | null {
    if (onSchwab() && schwabProblem) return { words: chart ? "no quote" : "no bars", old: true };
    if (waiting !== null) return { words: "waiting", old: false };
    const l = lateNow();
    if (l) return { words: `late ${l.m} min`, old: true };
    const q = onSchwab() ? quoteNow() : null;
    // Outside regular hours a quote's own age says little, but one that stopped coming does.
    const stopped = q && !schwabStreamConnected && cadence() < QUOTE_MS.closed && unheard() > STOPPED_S;
    const w = q ? (noPrice(q) ? "no price" : (quoteMark(q, livePhase()) ?? (stopped ? oldWords(unheard()) : null))) : oldNow();
    if (w) return { words: w, old: true };
    if (barsQuiet()) return { words: "bars old", old: false };
    if (axisMark) return { words: axisMark, old: false };
    return typeof q?.slowed === "string" ? { words: "slowed", old: false } : null;
  }
  const barsQuiet = () => (onSchwab() && quietUntil > Date.now() ? `Bars not read; tried again at ${nyClock(quietUntil)}` : null);

  /** Since when the price in view is old; 0 while it is not. */
  let oldFrom = 0;
  /** Main series whose price label was drawn dim, to do it once. */
  let dimmed: unknown = null;
  function paintSource() {
    if (symbol) paintName();
    const w = wrong();
    const words = w?.words ?? "";
    if (srcMark.textContent !== words) srcMark.textContent = words;
    srcMark.hidden = !w;
    const old = w?.old === true;
    oldFrom = old ? oldFrom || Date.now() : 0;
    el.classList.toggle("price-old", old);
    if (oldPrice.textContent !== (old ? words : "")) oldPrice.textContent = old ? words : "";
    if (main && (dimmed === main) !== old) {
      main.applyOptions({ priceLineColor: old ? OLD_COLOR : "" } as any);
      dimmed = old ? main : null;
    }
    // With a read that failed, the last quote's own state is no longer said.
    const q = onSchwab() && !schwabProblem && lastQuote;
    const full = [q ? `${quoteState()}.` : "", barsQuiet() ? `${barsQuiet()}.` : ""].filter(Boolean).join(" ");
    quoteLine.hidden = !full;
    if (quoteLine.textContent !== full) quoteLine.textContent = full;
    if (el.isConnected) sayWrong();
  }

  /** Once each, then in the log: the mark goes on saying it. */
  function sayWrong() {
    const here = (so: () => boolean) => ({ still: () => el.isConnected && !gone() && so() });
    if (onSchwab() && schwabProblem) {
      if (chart) say("chart.schwab-quote", "Schwab's quote could not be read. It is asked again by itself.", here(() => onSchwab() && schwabProblem !== null));
      return;
    }
    if (waiting !== null) return say("chart.schwab-quiet", QUIET_WORDS, here(() => waiting !== null));
    const l = lateNow();
    if (l && fallen) return say("chart.fell-back", `${fallen.words}. The chart shows IBKR's bars meanwhile, about ${l.m} minutes late.`, here(() => fallen !== null));
    if (l) return say("chart.ibkr-late", lateLineWords(l), here(() => lateNow() !== null));
    const w = wrong();
    // A short gap, as when the stream starts again, is marked and not said.
    if (w?.old && Date.now() - oldFrom >= SAY_OLD_MS) {
      const [key, words] = oldSaid(w.words, symbol, SOURCE_NAME[source]);
      say(key, words, here(() => !schwabProblem && wrong()?.old === true));
    }
    if (barsQuiet()) say("chart.bars-quiet", "Schwab's bars could not be read just now. The chart keeps the last ones and asks again.", here(() => barsQuiet() !== null));
  }

  function freshLeft(): number {
    const ones = size === "1m" ? lags.filter((x) => x.one) : [];
    const newest = ones[ones.length - 1];
    if (!newest || newest.epoch !== clock.epoch()) return -1;
    const now = clock.now();
    return inRegular(now, newest.session) ? FRESH_MS - (now - newest.at + newest.slack) : -1;
  }
  function measured(): number | null {
    const ones = size === "1m" ? lags.filter((x) => x.one) : [];
    return freshLeft() >= 0 ? ones[ones.length - 1].m : null;
  }

  function watchFresh() {
    if (freshTimer !== null) clearTimeout(freshTimer);
    freshTimer = null;
    const left = freshLeft();
    if (left >= 0) freshTimer = setTimeout(() => el.isConnected && paintLine(), Math.min(left + 50, 5_000));
  }

  function lateNow(): Late | null {
    if (!onIbkr() || !started || waiting !== null) return null;
    const one = measured();
    if (one !== null) return one > LATE_MIN ? { m: one, how: "measured" } : null;
    const floor = lags.length ? Math.min(...lags.map((x) => x.m)) : 0;
    return floor > IBKR_LATE_MIN ? { m: floor, how: "floor" } : { m: IBKR_LATE_MIN, how: "assumed" };
  }

  let lineSaid = "";
  function paintLine() {
    const btn = (words: string, onclick: () => void) => h("button", { type: "button", class: "mini", onclick }, words);
    const l = lateNow();
    if (l?.m !== lateTold?.m || l?.how !== lateTold?.how) {
      lateTold = l;
      lateHeard?.(l);
    }
    watchFresh();
    const onTime = l === null && onIbkr() && started ? measured() : null;
    let parts: (Node | string)[] = [];
    if (onSchwab() && schwabProblem)
      parts = [chart ? `Schwab's quote could not be read: ${schwabProblem}. Asking again; the last bar may not move. ` : `${schwabProblem} `, btn("USE IBKR", useIbkr)];
    else if (waiting !== null) {
      parts = [`${QUIET_WORDS} ${waiting}. Schwab is asked again each minute; IBKR's bars come at 9:35 if Schwab has not answered. `];
      if (status?.signed_in) parts.push(btn("SCHWAB", () => pickSource("schwab")));
    } else if (l !== null || onTime !== null) {
      const what = l ? lateLineWords(l) : `IBKR bars, measured on time: ${ageWords(onTime!)}.`;
      if (fallen) parts = [`${fallen.words}. ${what} ${backWords(fallen.url)} `, btn("SCHWAB", () => pickSource("schwab"))];
      else if (!status) parts = [what];
      else if (status.unread) parts = [`${what} Schwab could not be asked whether it is signed in (${status.unread}); asked again each minute.`];
      else if (!status.signed_in) parts = [`${what} Schwab is signed out: sign in on `, h("a", { href: "/setup", "data-nav": "1" }, "Setup"), " for real-time."];
      else parts = [`${what} Switch to SCHWAB for real-time. `, btn("SCHWAB", () => pickSource("schwab"))];
      parts.push(hint(`IBKR paper bars run ~${IBKR_LATE_MIN} min late (measured on 1m bars during NY hours). SCHWAB is real-time. Chart source does not change where orders route.`, "late bars"));
    }
    line.classList.toggle("ok", parts.length > 0 && l === null && onTime !== null);
    line.hidden = parts.length === 0;
    // Drawn again only when it says something else: a button under the pointer stays.
    const said = parts.map((p) => (typeof p === "string" ? p : p.textContent)).join("");
    if (said !== lineSaid) clear(line, ...parts);
    lineSaid = said;
    paintSource();
  }

  function keep(want: { size: string; span: string }, d: any) {
    const held: Held = { span: want.span, src: d.src ?? "", adjusted: d.adjusted === true, readAt: d.read_at_utc ?? "", session: d.session, pmLevels: d.pm_levels ?? null, volumeStats: d.volume_stats ?? null, indicators: d.indicators, dayOnly: range === "1D" && want.span !== "1 D", allHours: !onIbkr() && ext };
    if (want.size === "1d") {
      daily = d.bars;
      captureDaily = d.bars.map((b: PBar) => ({ ...b }));
      dayHeld = held;
    } else {
      intra.set(want.size as Size, { bars: d.bars, ...held });
      captureIntra.set(want.size as Size, d.bars.map((b: IBar) => ({ ...b })));
      captureQuotes.delete(want.size as Size);
      barSampleByBucket.delete(want.size as Size);
      const readAtMs = Date.parse(held.readAt);
      if (Number.isFinite(readAtMs)) {
        latestBarSampleAt.set(want.size as Size, readAtMs);
        const bMap = new Map<number, number>();
        for (const b of d.bars as IBar[]) bMap.set(b.time, readAtMs);
        barSampleByBucket.set(want.size as Size, bMap);
      } else {
        latestBarSampleAt.delete(want.size as Size);
      }
      if (onIbkr()) seeLate(want.size as Size, d.bars, held, tookOf.get(d));
    }
  }

  function seeLate(s: Size, bars: IBar[], held: Held, took = 0) {
    const last = bars[bars.length - 1];
    const at = Date.parse(held.readAt) / 1000;
    if (!isIntra(s) || !last || !Number.isFinite(at) || !minuteReadDue(new Date(at * 1000), held.session)) return;
    if (dateOf(last.time) !== nyParts(new Date(at * 1000)).date) return;
    lags = [...lags, { m: lagMinutes(last.utc, SIZE_SECS[s], at) ?? 0, one: s === "1m", at: at * 1000, slack: KEPT_MS + took, epoch: clock.epoch(), session: held.session }].slice(-LAG_READS);
  }

  function holds(): boolean {
    const want = readFor(range, size);
    if (!want) return false;
    if (want.size === "1d") return covers(dayHeld?.span, want.span, onIbkr() ? DAY_SPANS : S_DAY_SPANS);
    return covers(intra.get(size)?.span, want.span, onIbkr() ? INTRA_SPANS : S_INTRA_SPANS);
  }

  /** Where a day leaves room on the chart, the days before it are read once it is drawn, for scrolling back: five, then a month. */
  async function fillDays() {
    const held = intra.get(size);
    if (range !== "1D" || !held || recording || zoomed || isSecondTf(customTf) || shown.length >= fits()) return;
    const month = onIbkr() ? (probed(size, "1 M") ? readOf("1M", size) : null) : schwabRead("1M", size, offers());
    const order = onIbkr() ? INTRA_SPANS : S_INTRA_SPANS;
    const want = [wideRead(size), month].find((w) => w?.size === size && !covers(held.span, w.span, order));
    if (!want) return;
    const [t, p] = [token, pickToken];
    filling++;
    const a = await ask(urlOf(want));
    filling--;
    if (t !== token || p !== pickToken || !chart || recording || errorOf(a) || a.data?.problem || !a.data?.bars?.length) return void readPrior();
    keep(want, a.data);
    build(true);
  }

  /** byHand: the person picked it, so it is kept; a read made again for other reasons keeps what was picked before. */
  async function pick(r: Range, s: Size, byHand = true) {
    if (s !== drawn.size || r !== drawn.range) stopRecording();
    range = r;
    size = s;
    backTo = null;
    marks();
    stopTimer();
    const mine = ++pickToken;
    const sym = token;
    if (!holds()) {
      const undo = (why: string) => {
        ({ range, size, tf: customTf } = drawn);
        pendingJzSpanSec = null;
        markJzRange(null);
        marks();
        build(false);
        note = `Not read: ${why}`;
        paintCount();
      };
      const want = readFor(range, size);
      if (!want || (onIbkr() && want.size !== "1d" && !probed(want.size, want.span))) return undo("this source has no such bars.");
      sayBars("Reading…");
      const a = await ask(urlOf(want));
      if (sym !== token) return;
      const err = errorOf(a) ?? a.data?.problem;
      if (!err && a.data?.bars?.length) keep(want, a.data);
      if (mine !== pickToken) return;
      if (err || !a.data?.bars?.length) {
        return undo(whyNot(err));
      }
    }
    if (mine !== pickToken) return;
    if (byHand) {
      fellBack = false;
      viewPicked = true;
    }
    build(true);
  }

  async function tick() {
    if (ticking || away() || !isIntra(size) || !chart) return;
    const held = intra.get(size);
    const due = !onIbkr() ? schwabBarsDue(livePhase(), ext) : !!held && clock.all().every((t) => tickDue(new Date(t), held.session));
    if (!held || !due || Date.now() < quietUntil) return;
    const want = !onIbkr() ? schwabRefresh(size as IntraSize, offers()) : refreshOf(size as IntraSize);
    if (!want) return;
    ticking = true;
    const t0 = token;
    const p0 = pickToken;
    const s0 = size;
    try {
      let a = await ask(urlOf(want));
      if (t0 !== token || p0 !== pickToken || s0 !== size) return;
      // It begins after the last bar read: the longer read has what is between them.
      const last = held.bars.filter((b) => !b.q).pop();
      if (held.span !== want.span && last && a.data?.bars?.[0]?.time > last.time + SIZE_SECS[s0]) {
        a = await ask(urlOf({ size: want.size, span: held.span }));
        if (t0 !== token || p0 !== pickToken || s0 !== size) return;
      }
      if (errorOf(a) || a.data?.problem || !a.data?.bars?.length) {
        quietUntil = Date.now() + (!onIbkr() ? SCHWAB_QUIET_MS : QUIET_AFTER_FAIL_MS);
        paintCount();
        return;
      }
      quietUntil = 0;
      const h0 = intra.get(s0);
      if (!h0) return;
      const [first, read0] = [a.data.bars[0].time as number, latestBarSampleAt.get(s0) ?? Date.parse(h0.readAt)];
      if (last && first > last.time + SIZE_SECS[s0] && tradable(marketDays(), nyWall(read0 + PRIOR_GRACE_MS), Math.min(first, Date.parse(`${dayOf(first)}T04:00:00Z`) / 1000))) h0.wholeFrom = first;
      h0.bars = mergeBars(h0.bars, a.data.bars);
      const readAtMs = typeof a.data?.read_at_utc === "string" ? Date.parse(a.data.read_at_utc) : NaN;
      const wireMs = typeof a.serverNow === "number" && Number.isFinite(a.serverNow) ? a.serverNow : NaN;
      const barSampleAt =
        Number.isFinite(readAtMs) && Number.isFinite(wireMs)
          ? Math.min(readAtMs, wireMs)
          : Number.isFinite(readAtMs)
            ? readAtMs
            : Number.isFinite(wireMs)
              ? wireMs
              : NaN;
      const prevBarAt = latestBarSampleAt.get(s0) ?? -Infinity;
      if (!(Number.isFinite(barSampleAt) && barSampleAt < prevBarAt)) {
        const prevCapture = captureIntra.get(s0) ?? [];
        const incoming: IBar[] = a.data.bars.map((b: IBar) => ({ ...b }));
        const prevBMap = barSampleByBucket.get(s0);
        let mergedCapture = mergeBars(prevCapture, incoming);
        if (prevCapture.length > 0 && incoming.length > 0) {
          const mergedTimes = new Set(mergedCapture.map((b) => b.time));
          const preserved = prevCapture.filter(
            (b) => !mergedTimes.has(b.time) && (prevBMap?.has(b.time) || !b.q),
          );
          if (preserved.length > 0) {
            mergedCapture = [...mergedCapture, ...preserved.map((b) => ({ ...b }))].sort((x, y) => x.time - y.time);
          }
        }
        if (Number.isFinite(barSampleAt)) {
          const nextBarAt = Math.max(prevBarAt, barSampleAt);
          latestBarSampleAt.set(s0, nextBarAt);
          const bMap = prevBMap ?? new Map<number, number>();
          for (const b of incoming) {
            const prevBucket = bMap.get(b.time);
            bMap.set(b.time, prevBucket === undefined ? barSampleAt : Math.max(prevBucket, barSampleAt));
          }
          barSampleByBucket.set(s0, bMap);
          const validatedQuotes = captureQuotes.get(s0) ?? [];
          if (mergedCapture.length > 0) {
            for (const qItem of validatedQuotes) {
              const qb = captureBarBucket(mergedCapture, s0 as IntraSize, nyWall(qItem.at));
              const wm = bMap.get(qb);
              if (wm === undefined || qItem.at > wm) applyCaptureTradeToBars(mergedCapture, s0 as IntraSize, qItem);
            }
          }
          const remaining = mergedCapture.length > 0
            ? validatedQuotes.filter((qItem) => {
                const qb = captureBarBucket(mergedCapture, s0 as IntraSize, nyWall(qItem.at));
                const wm = bMap.get(qb);
                return wm === undefined || qItem.at > wm;
              })
            : validatedQuotes;
          if (remaining.length) captureQuotes.set(s0, remaining);
          else captureQuotes.delete(s0);
        }
        captureIntra.set(s0, mergedCapture);
        replayView.shown = captureShownFromHeld();
      }
      h0.indicators = h0.bars.length === a.data.bars.length && !h0.bars.some((b) => b.q) ? a.data.indicators : undefined;
      h0.readAt = a.data.read_at_utc ?? h0.readAt;
      h0.session = a.data.session ?? h0.session;
      if (a.data.pm_levels !== undefined) h0.pmLevels = a.data.pm_levels;
      if (a.data.volume_stats !== undefined) h0.volumeStats = a.data.volume_stats;
      if (onIbkr()) seeLate(s0, h0.bars, h0, tookOf.get(a.data));
      const follow = () => followBy(shownFromHeld().length);
      const at = hover;
      if (firstTap !== null || pressed) {
        if (!heldShow) {
          heldShow = () => {
            if (gone() || t0 !== token || p0 !== pickToken || s0 !== size || !chart) return;
            const by = follow();
            if (!refreshLiveInPlace(by)) build(false, by);
            if (at !== null && at < shown.length) {
              hover = at;
              paintRead();
            }
          };
        }
        if (holdTimer === null) holdTimer = setTimeout(holdOver, HOLD_MS);
        return;
      }
      const by = follow();
      if (!refreshLiveInPlace(by)) build(false, by);
      if (at !== null && at < shown.length) {
        hover = at;
        paintRead();
      }
    } finally {
      ticking = false;
    }
  }

  const quiet = { lastValueVisible: false, priceLineVisible: false, crosshairMarkerVisible: false, lineWidth: 1 } as const;

  function add(def: any, opts: any, data: any[], pane = 0): ISeriesApi<SeriesType> {
    const s = (def?.priceValueBuilder ? chart!.addCustomSeries(def, opts, pane) : chart!.addSeries(def, opts, pane)) as ISeriesApi<SeriesType>;
    s.setData(data);
    series.push(s);
    return s;
  }

  /** Where a new day starts. */
  const dayLines = () => (shown as IBar[]).flatMap((b, i) => (i > 0 && dayOf(b.time) !== dayOf(shown[i - 1].time as number) ? [{ time: b.time as Time, value: 1, color: "rgba(255,255,255,0.16)" }] : []));

  function lineData(v: (number | null)[]) {
    return shown.flatMap((b, i) => (v[i] === null ? [] : [{ time: b.time, value: v[i] as number }]));
  }

  function realLast(s: ISeriesApi<SeriesType>) {
    const last = shown[shown.length - 1];
    const pal = paletteOf();
    s.createPriceLine({ price: last.close, color: last.close >= last.open ? pal.up : pal.down, lineStyle: LineStyle.Dotted, lineWidth: 1, axisLabelVisible: true, title: "" });
  }

  function addMain(): ISeriesApi<SeriesType> {
    const pal = paletteOf();
    const { up, down } = pal;
    const pf = priceFormatFor(shown);
    const tag = { priceLineStyle: LineStyle.Dotted, priceFormat: pf };
    const ohlc = shown.map((b) => ({ time: b.time, open: b.open, high: b.high, low: b.low, close: b.close }));
    const closes = shown.map((b) => ({ time: b.time, value: b.close }));
    const candle = { upColor: up, downColor: down, borderVisible: false, wickUpColor: up, wickDownColor: down, ...tag };
    switch (type) {
      case "hollow":
        return add(CandlestickSeries, { ...candle, upColor: "rgba(0,0,0,0)", borderVisible: true, borderUpColor: up, borderDownColor: down }, ohlc);
      case "volcandles":
        return add(volumeCandles(), { ...tag }, shown.map((b) => volumeCandle(b, up, down)));
      case "bars":
        return add(BarSeries, { upColor: up, downColor: down, thinBars: false, ...tag }, ohlc);
      case "highlow": {
        const s = add(
          CandlestickSeries,
          { ...candle, lastValueVisible: false, priceLineVisible: false },
          shown.map((b) => {
            const c = b.close >= b.open ? up : down;
            return { time: b.time, open: b.high, high: b.high, low: b.low, close: b.low, color: c, borderColor: c, wickColor: c };
          }),
        );
        realLast(s);
        return s;
      }
      case "line":
        return add(LineSeries, { color: "#e6e6e6", lineWidth: 2, ...tag }, closes);
      case "linemarkers":
        return add(LineSeries, { color: "#e6e6e6", lineWidth: 2, pointMarkersVisible: true, pointMarkersRadius: 3, ...tag }, closes);
      case "step":
        return add(LineSeries, { color: "#e6e6e6", lineWidth: 2, lineType: 1 as any, ...tag }, closes);
      case "area":
        return add(AreaSeries, { lineColor: AREA_COLOR, topColor: "rgba(200,200,200,0.22)", bottomColor: "rgba(200,200,200,0)", lineWidth: 2, ...tag }, closes);
      case "baseline":
        return add(BaselineSeries, { baseValue: { type: "price", price: baseOf() }, topLineColor: up, bottomLineColor: down, topFillColor1: pal.baseTop1, topFillColor2: pal.baseTop2, bottomFillColor1: pal.baseBot1, bottomFillColor2: pal.baseBot2, ...tag }, closes);
      case "columns":
        return add(HistogramSeries, { ...tag }, shown.map((b, i) => ({ time: b.time, value: b.close, color: i && b.close < shown[i - 1].close ? down : up })));
      case "heikin": {
        const s = add(CandlestickSeries, { ...candle, lastValueVisible: false, priceLineVisible: false }, heikinAshi(shown as any) as any);
        realLast(s);
        return s;
      }
      case "renko": {
        const s = add(CandlestickSeries, { ...candle, lastValueVisible: false, priceLineVisible: false }, renko(shown as any) as any);
        realLast(s);
        return s;
      }
      case "linebreak": {
        const s = add(CandlestickSeries, { ...candle, lastValueVisible: false, priceLineVisible: false }, lineBreak(shown as any) as any);
        realLast(s);
        return s;
      }
      case "rangebars": {
        const s = add(CandlestickSeries, { ...candle, lastValueVisible: false, priceLineVisible: false }, rangeBars(shown as any) as any);
        realLast(s);
        return s;
      }
      case "kagi": {
        const pts = kagi(shown as any).map((b) => ({ time: b.time, value: b.close, color: b.color }));
        const s = add(LineSeries, { color: up, lineWidth: 2, lineType: 1 as any, lastValueVisible: false, priceLineVisible: false, priceFormat: pf }, pts);
        realLast(s);
        return s;
      }
      case "pnf": {
        const s = add(CandlestickSeries, { ...candle, lastValueVisible: false, priceLineVisible: false }, pointFigure(shown as any) as any);
        realLast(s);
        return s;
      }
      default:
        return add(CandlestickSeries, candle, ohlc);
    }
  }

  function firstIndex(): number {
    if (filled) return Math.max(0, dayIndex(shown as IBar[]));
    if (lead.length || dayDrawn()) return 0;
    return Math.max(0, isIntra(size) ? intraIndex(shown as IBar[], range) : rangeIndex(shown as PBar[], range, size as DaySize));
  }

  function baseOf(): number {
    return shown[firstIndex()]?.close ?? 0;
  }

  const withLead = () => (lead.length ? [...lead, ...shown] : shown);
  /** The part of an average that lies under the drawn candles. */
  const cut = <T>(v: T[]): T[] => (lead.length ? v.slice(lead.length) : v);

  function build(applyRange: boolean, shift = 0) {
    if (!chart) return;
    const was = applyRange ? null : viewAt();
    const keep = was && { from: was.from + shift, to: was.to + shift };
    capturePaneHeights();
    drawn = { range, size, tf: customTf };
    removeSeries();
    const inDay = isIntra(size);
    if (applyRange) filled = dayDrawn() && fits() > 0;
    const next = shownFromHeld();
    const again = newDay(next);
    shown = next;
    laid = shown.length;
    lead = leadFromHeld();
    lastQuoteAt = lastQuoteByFeed.get(`${source}:${symbol}`)?.at;
    lastSessionHours = effectiveSessionHours();
    lastReplayExt = ext;
    replayView = {
      symbol,
      size,
      source,
      ext,
      shown: captureShownFromHeld(),
      session,
      sessionHours: lastSessionHours,
      lastQuoteAt,
      ...replayClockFns(),
    };
    const eff = effectiveSettings();
    const priceIndOpts = { ...quiet, lastValueVisible: eff.axis.lastIndicatorValues, priceFormat: priceFormatFor(shown) };
    chart.timeScale().applyOptions?.({
      timeVisible: inDay,
      secondsVisible: isSecondTf(customTf),
      barSpacing: CANDLE_SPACING_PX[eff.display.candleSpacing],
      maxBarSpacing: MAX_BAR_SPACING_PX,
    });
    const all = withLead();
    const c = all.map((b) => b.close);
    main = addMain();
    if (reached.size) main.applyOptions({ autoscaleInfoProvider: scaleWith });
    lines = {};
    const srv = customTf ? undefined : inDay ? intra.get(size)?.indicators : size === "1D" ? dayHeld?.indicators : undefined;
    const useSrv = !!srv && !shown.some((b) => b.q);
    const seriesOf = (arr: (number | null)[] | undefined, fallback: () => (number | null)[]) =>
      cut(useSrv && Array.isArray(arr) && arr.length === all.length ? arr : fallback());
    if (inDay) {
      const ds = add(
        sessionBands(true),
        { priceScaleId: "days", lastValueVisible: false, priceLineVisible: false },
        dayLines(),
      );
      ds.priceScale().applyOptions({ scaleMargins: { top: 0, bottom: 0 } });
      daysSeries = ds;
    }
    if (inDay && indShown("vwap")) {
      lines.vwap = (shown as IBar[]).map((b) => b.vwap ?? null);
      builtinSeries.set("vwap", add(LineSeries, { ...priceIndOpts, color: IND_COLOR.vwap }, lineData(lines.vwap)));
    }
    if (inDay) {
      const app = eff.appearance;
      const customToggles = app.preMarketShading || app.afterHoursShading || app.overnightShading;
      const allowSessions = !hiddenInds.has("sessions");
      const showPre = allowSessions && (customToggles ? app.preMarketShading : inds.has("sessions"));
      const showPost = allowSessions && (customToggles ? app.afterHoursShading : inds.has("sessions"));
      const showNight = allowSessions && (customToggles ? app.overnightShading : inds.has("sessions"));
      if (showPre || showPost || showNight) {
        const pts = (shown as IBar[]).flatMap((b) => {
          if (!b.sess || b.sess === "regular") return [];
          const s = b.sess === "pre" || b.sess === "post" || b.sess === "night" ? b.sess : classifyBarSess(b);
          if (s === "pre" && showPre) return [{ time: b.time, value: 1, color: sessionShadingColor("pre", app.shadingStrength) }];
          if (s === "post" && showPost) return [{ time: b.time, value: 1, color: sessionShadingColor("post", app.shadingStrength) }];
          if (s === "night" && showNight) return [{ time: b.time, value: 1, color: sessionShadingColor("night", app.shadingStrength) }];
          return [];
        });
        const ss = add(sessionBands(), { priceScaleId: "sess", lastValueVisible: false, priceLineVisible: false }, pts);
        ss.priceScale().applyOptions({ scaleMargins: { top: 0, bottom: 0 } });
        sessSeries = ss;
        sessionShadingSignature = `${showPre}:${showPost}:${showNight}:${app.shadingStrength}`;
      }
    }
    if (inDay) {
      const pm = intra.get(size)?.pmLevels;
      if (pm?.valid) {
        if (typeof pm.high === "number" && Number.isFinite(pm.high)) {
          main.createPriceLine({ price: pm.high, color: "#f2c94c", lineStyle: LineStyle.Dashed, lineWidth: 1, axisLabelVisible: true, title: "PM H" });
        }
        if (typeof pm.low === "number" && Number.isFinite(pm.low)) {
          main.createPriceLine({ price: pm.low, color: "#6ec1ff", lineStyle: LineStyle.Dashed, lineWidth: 1, axisLabelVisible: true, title: "PM L" });
        }
      }
    }
    for (const [k, n] of [["ema9", 9], ["ema20", 20], ["ema200", 200]] as const) {
      if (!indShown(k)) continue;
      lines[k] = seriesOf(srv?.[k], () => ema(c, n));
      builtinSeries.set(k, add(LineSeries, { ...priceIndOpts, color: IND_COLOR[k] }, lineData(lines[k]!)));
    }
    for (const [k, n] of [["ma20", 20], ["ma50", 50], ["ma200", 200]] as const) {
      if (!indShown(k)) continue;
      lines[k] = cut(sma(c, n));
      builtinSeries.set(k, add(LineSeries, { ...priceIndOpts, color: IND_COLOR[k] }, lineData(lines[k]!)));
    }
    if (indShown("bb")) {
      const bb = bollinger(c, 20, 2);
      const b = { upper: cut(bb.upper), mid: cut(bb.mid), lower: cut(bb.lower) };
      lines.bbu = b.upper;
      lines.bbm = b.mid;
      lines.bbl = b.lower;
      const bNames = ["bbu", "bbm", "bbl"] as const;
      [b.upper, b.mid, b.lower].forEach((v, idx) =>
        builtinSeries.set(bNames[idx], add(LineSeries, { ...priceIndOpts, color: IND_COLOR.bb, lineStyle: LineStyle.Solid }, lineData(v))),
      );
    }
    const pal = paletteOf();
    const volPlacement = renderedVolumePlacement();
    let pane = 1;
    if (volPlacement !== "off") {
      const targetPane = volPlacement === "overlaid" ? 0 : pane;
      const v = add(
        HistogramSeries,
        { priceFormat: { type: "volume" }, priceScaleId: "vol", lastValueVisible: false, priceLineVisible: false },
        shown.map((b) => ({ time: b.time, value: b.volume ?? 0, color: b.close >= b.open ? pal.volUp : pal.volDown })),
        targetPane,
      );
      v.priceScale().applyOptions({ scaleMargins: volPlacement === "overlaid" ? { top: 0.8, bottom: 0 } : { top: 0.1, bottom: 0 } });
      if (volPlacement === "overlaid") {
        (v as any).setSeriesOrder?.(0);
      } else {
        pane++;
      }
      volSeries = v;
    }
    const rvolColor = (v: number | null | undefined): string => {
      const t = relVolTier(v);
      return t === "hot" ? "#34d399" : t === "warm" ? "#fbbf24" : t === "ok" ? "#38bdf8" : "rgba(148,163,184,0.45)";
    };
    const rvolHistData = (bars: CBar[], arr: (number | null)[]) =>
      bars.flatMap((b, i) => {
        const v = arr[i];
        return typeof v === "number" && Number.isFinite(v) ? [{ time: b.time, value: v, color: rvolColor(v) }] : [];
      });
    lines.rvol = cut(relativeVolume(all.map((b) => b.volume ?? NaN), 20));
    if (indShown("rvol")) {
      const rv = add(
        HistogramSeries,
        {
          priceFormat: { type: "custom", formatter: (x: number) => formatRelVol(x), minMove: 0.01 },
          lastValueVisible: true,
          priceLineVisible: false,
        },
        rvolHistData(shown, lines.rvol),
        pane,
      );
      rv.priceScale().applyOptions({ scaleMargins: { top: 0.12, bottom: 0 } });
      builtinSeries.set("rvol", rv);
      rv.createPriceLine({ price: 1, color: CHART_COLORS.border, lineStyle: LineStyle.Dotted, lineWidth: 1, axisLabelVisible: true, title: "1x" });
      rv.createPriceLine({ price: 2, color: "rgba(251,191,36,0.55)", lineStyle: LineStyle.Dotted, lineWidth: 1, axisLabelVisible: true, title: "2x" });
      pane++;
    }
    if (indShown("rsi")) {
      lines.rsi = cut(rsi(c, 14));
      const s = add(LineSeries, { ...quiet, color: IND_COLOR.rsi, lastValueVisible: true }, lineData(lines.rsi), pane);
      builtinSeries.set("rsi", s);
      for (const at of [70, 30]) s.createPriceLine({ price: at, color: CHART_COLORS.border, lineStyle: LineStyle.Dotted, lineWidth: 1, axisLabelVisible: true, title: "" });
      pane++;
    }
    if (indShown("macd")) {
      let fb: ReturnType<typeof macd> | null = null;
      const getFb = () => (fb ??= macd(c, 12, 26, 9));
      const mLine = seriesOf(srv?.macd, () => getFb().macd);
      const sLine = seriesOf(srv?.macd_signal, () => getFb().signal);
      const hLine = seriesOf(srv?.macd_hist, () => getFb().hist);
      lines.macd = mLine;
      lines.signal = sLine;
      builtinSeries.set(
        "macd_hist",
        add(HistogramSeries, { lastValueVisible: false, priceLineVisible: false }, shown.flatMap((b, i) => (hLine[i] === null ? [] : [{ time: b.time, value: hLine[i] as number, color: (hLine[i] as number) >= 0 ? pal.histUp : pal.histDown }])), pane),
      );
      builtinSeries.set("macd", add(LineSeries, { ...quiet, color: IND_COLOR.macd }, lineData(mLine), pane));
      builtinSeries.set("signal", add(LineSeries, { ...quiet, color: IND_COLOR.signal }, lineData(sLine), pane));
      pane++;
    }
    balanceChartPanes(chart as any, { savedRatios: savedPaneRatios, fallbackHeightsPx: savedPaneHeightsPx });
    box.setAttribute("aria-label", `${symbol}: ${TYPES.find(([t]) => t === type)?.[1]}, ${SIZE_NAME[sizeNow()]} bars`);
    const frame = inDay
      ? { series: main, bars: drawingBars(), daily, rawBars: shown, aggregated: false, readonly: false, levelsOnly: false, timeframe: INTRA_TIMEFRAME, barSecs: SIZE_SECS[sizeNow() as IntraSize] }
      : { series: main, bars: shown as PBar[], daily, rawBars: shown, aggregated: size !== "1D", readonly: size !== "1D", timeframe: TIMEFRAME, barSecs: 86400 };
    if (!undraw)
      undraw = mountDrawings({
        symbol,
        chart,
        series: main,
        bars: daily,
        timeframe: frame.timeframe,
        box,
        tools: draw.tools,
        info: draw.info,
        btn: draw.btn,
        onTool: (t) => {
          clearFirst();
          if (t !== "none") {
            toolHeard?.();
          }
        },
        onAlert: (info) => qtAddon.openAlert(info),
      });
    undraw.setFrame(frame);
    restoreTools();
    if (keep && !again) goTo(keep);
    else showRange();
    syncAxisReferenceLines();
    paintExtBtn();
    paintAxisNote();
    syncCountdownTimer();
    drawPrior();
    paintMarks();
    hover = null;
    hoverPoint = null;
    openNewsBarIdx = null;
    note = heldNote ?? (fellBack ? fellWhy : "");
    heldNote = null;
    paintRead();
    paintIndStrip();
    paintCount();
    paintLegend();
    if (!fellBack) views[source] = { range, size: sizeNow() };
    told();
    builtAt = Date.now();
    setTimer();
    priceHeard?.();
    if (chart && main && symbol) {
      const span = spanShown() ?? (isIntra(size) ? "1M" : "1Y");
      void qtAddon.sync({ chart, main, bars: shown, lead, day: filled ? firstIndex() : 0, source, range, size, tfLabel: sizeLabel(), ext, symbol, span, paneHeights: savedPaneHeightsPx, paneRatios: savedPaneRatios });
      if (shown.length) qtAddon.onPriceTick(symbol, shown[shown.length - 1].close, pos(lastQuote?.bid), pos(lastQuote?.ask), livePhase());
    }
    if (applyRange) void fillDays().finally(() => (backTo = null));
  }

  function syncIndicatorSeries(pal: (typeof CANDLE_PALETTES)[keyof typeof CANDLE_PALETTES], includeVwap = true) {
    const inDay = isIntra(size);
    const all = withLead();
    const c = all.map((b) => b.close);
    const srv = customTf ? undefined : inDay ? intra.get(size)?.indicators : size === "1D" ? dayHeld?.indicators : undefined;
    const useSrv = !!srv && !shown.some((b) => b.q);
    const seriesOf = (arr: (number | null)[] | undefined, fallback: () => (number | null)[]) =>
      cut(useSrv && Array.isArray(arr) && arr.length === all.length ? arr : fallback());

    if (includeVwap && inDay && indShown("vwap")) {
      lines.vwap = (shown as IBar[]).map((b) => b.vwap ?? null);
      builtinSeries.get("vwap")?.setData(lineData(lines.vwap) as any);
    }
    for (const [k, n] of [["ema9", 9], ["ema20", 20], ["ema200", 200]] as const) {
      if (!indShown(k)) continue;
      lines[k] = seriesOf(srv?.[k], () => ema(c, n));
      builtinSeries.get(k)?.setData(lineData(lines[k]!) as any);
    }
    for (const [k, n] of [["ma20", 20], ["ma50", 50], ["ma200", 200]] as const) {
      if (!indShown(k)) continue;
      lines[k] = cut(sma(c, n));
      builtinSeries.get(k)?.setData(lineData(lines[k]!) as any);
    }
    if (indShown("bb")) {
      const bb = bollinger(c, 20, 2);
      const b = { upper: cut(bb.upper), mid: cut(bb.mid), lower: cut(bb.lower) };
      lines.bbu = b.upper;
      lines.bbm = b.mid;
      lines.bbl = b.lower;
      builtinSeries.get("bbu")?.setData(lineData(b.upper) as any);
      builtinSeries.get("bbm")?.setData(lineData(b.mid) as any);
      builtinSeries.get("bbl")?.setData(lineData(b.lower) as any);
    }
    lines.rvol = cut(relativeVolume(all.map((b) => b.volume ?? NaN), 20));
    if (indShown("rvol")) {
      const rvolColor = (v: number | null | undefined): string => {
        const t = relVolTier(v);
        return t === "hot" ? "#34d399" : t === "warm" ? "#fbbf24" : t === "ok" ? "#38bdf8" : "rgba(148,163,184,0.45)";
      };
      builtinSeries.get("rvol")?.setData(
        shown.flatMap((b, i) => {
          const v = lines.rvol?.[i];
          return typeof v === "number" && Number.isFinite(v) ? [{ time: b.time as Time, value: v, color: rvolColor(v) }] : [];
        }) as any,
      );
    }
    if (indShown("rsi")) {
      lines.rsi = cut(rsi(c, 14));
      builtinSeries.get("rsi")?.setData(lineData(lines.rsi) as any);
    }
    if (indShown("macd")) {
      let fb: ReturnType<typeof macd> | null = null;
      const getFb = () => (fb ??= macd(c, 12, 26, 9));
      const mLine = seriesOf(srv?.macd, () => getFb().macd);
      const sLine = seriesOf(srv?.macd_signal, () => getFb().signal);
      const hLine = seriesOf(srv?.macd_hist, () => getFb().hist);
      lines.macd = mLine;
      lines.signal = sLine;
      builtinSeries.get("macd_hist")?.setData(
        shown.flatMap((b, i) => (hLine[i] === null ? [] : [{ time: b.time as Time, value: hLine[i] as number, color: (hLine[i] as number) >= 0 ? pal.histUp : pal.histDown }])) as any,
      );
      builtinSeries.get("macd")?.setData(lineData(mLine) as any);
      builtinSeries.get("signal")?.setData(lineData(sLine) as any);
    }
  }

  function refreshLiveInPlace(shift = 0): boolean {
    if (!chart || !main) return false;
    const derivedSeries =
      type === "heikin" ||
      type === "highlow" ||
      type === "renko" ||
      type === "linebreak" ||
      type === "rangebars" ||
      type === "kagi" ||
      type === "pnf";
    if (derivedSeries) return false;
    const inDay = isIntra(size);
    const eff = effectiveSettings();
    const volPlacement = renderedVolumePlacement();
    if (Boolean(volSeries) !== (volPlacement !== "off")) return false;
    const app = eff.appearance;
    const customToggles = app.preMarketShading || app.afterHoursShading || app.overnightShading;
    const allowSessions = !hiddenInds.has("sessions");
    const showPre = allowSessions && (customToggles ? app.preMarketShading : inds.has("sessions"));
    const showPost = allowSessions && (customToggles ? app.afterHoursShading : inds.has("sessions"));
    const showNight = allowSessions && (customToggles ? app.overnightShading : inds.has("sessions"));
    const nextSig = inDay && (showPre || showPost || showNight) ? `${showPre}:${showPost}:${showNight}:${app.shadingStrength}` : "";
    if (Boolean(sessionShadingSignature) !== Boolean(nextSig) || sessionShadingSignature !== nextSig) return false;

    const next = shownFromHeld();
    if (newDay(next)) return false;
    const was = viewAt();
    capturePaneHeights();
    shown = next;
    laid = shown.length;
    lead = leadFromHeld();
    replayView = { ...replayView, shown: captureShownFromHeld(), session };
    undraw?.syncBars(drawingBars(), daily, shown);
    chart.timeScale().applyOptions?.({ shiftVisibleRangeOnNewBar: shift > 0 });

    const pal = paletteOf();
    if (type === "line" || type === "linemarkers" || type === "step" || type === "area" || type === "baseline") {
      main.setData(shown.map((b) => ({ time: b.time as Time, value: b.close } as any)));
    } else if (type === "columns") {
      main.setData(
        shown.map((b, i) => ({
          time: b.time as Time,
          value: b.close,
          color: i && b.close < shown[i - 1].close ? pal.down : pal.up,
        } as any)),
      );
    } else if (type === "volcandles") {
      main.setData(shown.map((b) => volumeCandle(b, pal.up, pal.down)));
    } else {
      main.setData(shown.map((b) => ({ time: b.time as Time, open: b.open, high: b.high, low: b.low, close: b.close } as any)));
    }

    if (volSeries) {
      volSeries.setData(
        shown.map((b) => ({
          time: b.time as Time,
          value: b.volume ?? 0,
          color: b.close >= b.open ? pal.volUp : pal.volDown,
        } as any)),
      );
    }
    if (inDay && daysSeries) {
      daysSeries.setData(dayLines() as any);
    }
    if (inDay && sessSeries && nextSig) {
      const pts = (shown as IBar[]).flatMap((b) => {
        if (!b.sess || b.sess === "regular") return [];
        const s = b.sess === "pre" || b.sess === "post" || b.sess === "night" ? b.sess : classifyBarSess(b);
        if (s === "pre" && showPre) return [{ time: b.time, value: 1, color: sessionShadingColor("pre", app.shadingStrength) }];
        if (s === "post" && showPost) return [{ time: b.time, value: 1, color: sessionShadingColor("post", app.shadingStrength) }];
        if (s === "night" && showNight) return [{ time: b.time, value: 1, color: sessionShadingColor("night", app.shadingStrength) }];
        return [];
      });
      sessSeries.setData(pts as any);
    }

    syncIndicatorSeries(pal, true);

    if (was && shift !== 0) {
      goTo({ from: was.from + shift, to: was.to + shift });
    }
    syncAxisReferenceLines();
    paintExtBtn();
    paintAxisNote();
    syncCountdownTimer();
    drawPrior();
    paintMarks();
    if (hover === null || hover >= shown.length) {
      if (hover !== null && hover >= shown.length) {
        hover = null;
        hoverPoint = null;
      }
      paintRead();
    }
    paintCount();
    builtAt = Date.now();
    priceHeard?.();
    if (symbol) {
      const span = spanShown() ?? (isIntra(size) ? "1M" : "1Y");
      void qtAddon.sync({ chart, main, bars: shown, lead, day: filled ? firstIndex() : 0, source, range, size, tfLabel: sizeLabel(), ext, symbol, span, inPlace: true, paneHeights: savedPaneHeightsPx, paneRatios: savedPaneRatios });
      if (shown.length) qtAddon.onPriceTick(symbol, shown[shown.length - 1].close, pos(lastQuote?.bid), pos(lastQuote?.ask), livePhase());
    }
    return true;
  }

  function onClick(p: MouseEventParams<Time>) {
    if (!pricePick || !main || !p.point || (p.paneIndex ?? 0) !== 0) return;
    const v = main.coordinateToPrice(p.point.y);
    if (v !== null && Number.isFinite(v) && v > 0) pricePick(v);
  }

  function setMarks(list: PriceMark[]) {
    priceMarks = list;
    drawMarks();
  }

  /** Every line: a key two owners give is the layer's. */
  function allMarks(): PriceMark[] {
    if (!layers.size) return priceMarks;
    const own = [...layers].flatMap((l) => l.marks);
    return [...priceMarks.filter((m) => !own.some((o) => o.key === m.key)), ...own];
  }

  const handsOf = (key: string) => [...layers].find((l) => l.marks.some((m) => m.key === key))?.hands ?? null;

  function markLayer(hands: MarkHands): MarkLayer {
    const me = { marks: [] as PriceMark[], hands };
    layers.add(me);
    return {
      set(marks) {
        if (!layers.has(me)) return;
        me.marks = marks;
        drawMarks();
      },
      stop() {
        if (dragHeld?.own === hands) cutDrag("gone");
        if (layers.delete(me)) drawMarks();
      },
    };
  }

  function applyLook(x: { el: HTMLElement; label: HTMLElement; badge: HTMLElement; tag: HTMLElement; looked?: boolean }, m: PriceMark) {
    const l = m.look;
    if (!l && !x.looked) return;
    x.looked = !!l;
    const [line, label, badge, tag] = [x.el.style, x.label.style, x.badge.style, x.tag.style];
    line.borderTopColor = l?.line ?? "";
    line.borderTopStyle = l ? (m.ghost ? "dashed" : "solid") : "";
    line.borderTopWidth = l ? "2px" : "";
    line.zIndex = l ? (m.ghost ? "2" : "1") : "";
    label.borderColor = l?.line ?? "";
    label.background = l?.back ?? "";
    label.color = l?.text ?? "";
    badge.background = tag.background = l?.line ?? "";
    badge.color = tag.color = l ? "#000" : "";
    // Clear of the finger that holds the line's own label.
    label.left = m.ghost ? "auto" : "";
    label.right = m.ghost ? "64px" : "";
    label.pointerEvents = tag.pointerEvents = m.ghost ? "none" : "";
    // A long press holds the line: the phone's own menu stays away.
    for (const s of [label, tag]) s.setProperty("-webkit-touch-callout", l ? "none" : "");
  }

  function drawMarks() {
    const list = allMarks();
    for (const [k, x] of markEls)
      if (!list.some((m) => m.key === k)) {
        x.el.remove();
        markEls.delete(k);
      }
    for (const m of list) {
      let x = markEls.get(m.key);
      if (!x) {
        const badge = h("span", { class: "cv-mark-badge", hidden: true });
        const words = h("span", { class: "cv-mark-words" });
        const extra = h("span", {});
        const tag = h("span", { class: "cv-mark-tag" });
        const key = m.key;
        const xBtn = h("button", { type: "button", class: "cv-mark-x", "aria-label": "Cancel this order: asks first", title: "Cancel: asks first" }, "×") as HTMLButtonElement;
        const inlineX = h("button", { type: "button", class: "cv-mark-inline-x", hidden: true, "aria-label": "Cancel this order: asks first", title: "Cancel: asks first" }, "×") as HTMLButtonElement;
        const onCancelClick = (e: Event) => {
          e.stopPropagation();
          markCancel?.(key);
        };
        xBtn.addEventListener("click", onCancelClick);
        inlineX.addEventListener("click", onCancelClick);
        inlineX.addEventListener("pointerdown", (e) => e.stopPropagation());
        const label = h("span", { class: "cv-mark-label" }, badge, words, extra);
        x = { el: h("div", { class: `cv-mark ${m.kind}`, "data-key": m.key }, label, xBtn, tag), label, badge, words, extra, tag, x: xBtn, inlineX };
        wireDrag(x.tag, m.key);
        wireDrag(x.label, m.key);
        markEls.set(m.key, x);
        marksEl.append(x.el);
      }
      x.el.className = `cv-mark ${m.kind}${m.long ? " long" : ""}`;
      if (m.tone) x.el.dataset.tone = m.tone;
      else delete x.el.dataset.tone;
      const hasBadge = Boolean(m.badge);
      x.label.classList.toggle("pill", hasBadge);
      x.label.classList.toggle("drag", m.drag === true);
      x.badge.hidden = !hasBadge;
      x.badge.textContent = m.badge ?? "";
      x.x.hidden = hasBadge || m.cancel !== true;
      const showInlineX = hasBadge && m.cancel === true;
      x.inlineX.hidden = !showInlineX;
      if (showInlineX) {
        if (!x.inlineX.parentNode) x.label.append(x.inlineX);
      } else {
        x.inlineX.remove();
      }
      if (hasBadge && (m.kind === "filled-pos" || m.tone === "blue") && x.extra.nextSibling !== x.words) {
        x.label.insertBefore(x.extra, x.words);
      } else if ((!hasBadge || (m.kind !== "filled-pos" && m.tone !== "blue")) && x.words.nextSibling !== x.extra) {
        x.label.insertBefore(x.words, x.extra);
      }
      const price = m.price < 1 ? m.price.toFixed(4) : m.price.toFixed(2);
      // The day's high and low are one tag by the scale: the name with its price.
      x.words.textContent = m.kind === "level" ? `${m.words} ${price}` : m.words;
      if (m.src) {
        x.label.dataset.src = m.src;
        x.label.title = m.drag ? `${m.src} · ${m.dragSays ?? "Drag to move price"}` : m.src;
      } else {
        delete x.label.dataset.src;
        if (m.drag) x.label.setAttribute("title", m.dragSays ?? "Drag to move price");
        else x.label.removeAttribute("title");
      }
      x.extra.textContent = m.extra?.text ?? "";
      x.extra.className = m.extra?.cls ?? "";
      x.tag.textContent = price;
      x.tag.classList.toggle("drag", m.drag === true);
      if (m.drag) x.tag.setAttribute("title", m.dragSays ?? "Drag to change the price: nothing is sent");
      else x.tag.removeAttribute("title");
      applyLook(x, m);
    }
    paintMarks();
    // A line that went away under the pointer is no longer held: come back, it would follow a pointer that only passes.
    const held = dragging;
    if (held !== null && !list.some((m) => m.key === held && (m.drag === true || !dragHeld?.own))) cutDrag("gone");
  }

  function matchNewsToBarIndex(item: NewsMarkerItem): number {
    if (!shown.length) return -1;
    if (isIntra(size)) {
      let best = -1;
      for (let i = 0; i < shown.length; i++) {
        const bt = (shown[i] as IBar).time;
        if (dateOf(bt) !== item.nyDate) continue;
        if (bt <= item.nyWallSec) best = i;
        else if (best === -1) return i;
      }
      return best;
    }
    if (size === "1D") {
      for (let i = 0; i < shown.length; i++) {
        const d = String(shown[i].time);
        if (d === item.nyDate) return i;
        if (d > item.nyDate) {
          const gapDays = (Date.parse(`${d}T00:00:00Z`) - Date.parse(`${item.nyDate}T00:00:00Z`)) / 86_400_000;
          return gapDays <= 4 ? i : -1;
        }
      }
      return -1;
    }
    for (let i = shown.length - 1; i >= 0; i--) {
      const d = String(shown[i].time);
      if (d <= item.nyDate) return i;
    }
    return -1;
  }

  function srNow(): SrZone[] {
    if (!srOn || !shown.length) return [];
    const all = withLead();
    const key = [source, symbol, size, all.length, all[0].time, all[all.length - 1].time, srOpts.count, srOpts.lookback, srOpts.closeness].join("|");
    if (key !== srKey) {
      srKey = key;
      srShown = srZones(all, srOpts);
    }
    return srShown;
  }

  function visibleIndexBounds(): [number, number] {
    if (!shown.length) return [0, -1];
    const vr = chart?.timeScale().getVisibleLogicalRange?.() ?? null;
    if (!vr || !Number.isFinite(vr.from) || !Number.isFinite(vr.to)) {
      return [Math.max(0, Math.min(shown.length - 1, firstIndex())), shown.length - 1];
    }
    const start = Math.max(0, Math.min(shown.length - 1, Math.ceil(vr.from - 0.5)));
    const end = Math.max(start, Math.min(shown.length - 1, Math.floor(vr.to + 0.5)));
    return [start, end];
  }

  function paneMetrics(): { width: number; height: number; rightScaleW: number } {
    const c = chart as unknown as {
      priceScale?: (id: string) => { width?: () => number };
      paneSize?: (i?: number) => { width?: number; height: number };
      timeScale?: () => { width?: () => number };
    };
    const rightScaleW = c?.priceScale?.("right")?.width?.() ?? 0;
    const height = c?.paneSize?.(0)?.height ?? chart?.panes?.()?.[0]?.getHeight?.() ?? (box.clientHeight || 240);
    const rawW = c?.paneSize?.(0)?.width ?? c?.timeScale?.()?.width?.() ?? ((box.clientWidth || 560) - rightScaleW);
    const width = Math.max(120, rawW);
    return { width, height: Math.max(80, height), rightScaleW };
  }

  let tagTop = 4;
  /** Where a session's tag covers nothing: under the words at the top left, or at the foot of the candles where they reach up there. */
  function tagRow(height: number, pins: boolean) {
    const pane = displayEl.getBoundingClientRect();
    // The words change under the pointer; the tags stay where they were.
    if (hover === null) {
      const words = [over, halt.el].map((e) => e.getBoundingClientRect()).filter((r) => r.height > 0 && r.bottom > pane.top);
      tagTop = words.length ? Math.round(Math.max(...words.map((r) => r.bottom)) - pane.top) + 2 : 4;
    }
    const names = [...marksEl.querySelectorAll(".cv-mark:not([hidden]) > .cv-mark-label")].map((e) => e.getBoundingClientRect());
    const foot = renderedVolumePlacement() === "overlaid" ? null : height - (pins ? 44 : 20);
    return (i: number, x: number, xOf: (i: number) => number) => {
      const free = (y: number) => {
        for (let k = i; k < shown.length && xOf(k) < x + TAG_PX[0] + 4; k++) {
          const [top, end] = [main?.priceToCoordinate(shown[k].high), main?.priceToCoordinate(shown[k].low)];
          if (typeof top === "number" && typeof end === "number" && top < y + TAG_PX[1] && end > y) return false;
        }
        return !names.some((r) => r.left - pane.left < x + TAG_PX[0] && r.right - pane.left > x && r.top - pane.top < y + TAG_PX[1] && r.bottom - pane.top > y);
      };
      return foot !== null && foot > tagTop && !free(tagTop) && free(foot) ? foot : tagTop;
    };
  }

  function paintDisplayLayer() {
    if (!chart || !main || !shown.length) {
      clear(srGroup);
      clear(hlGroup);
      clear(sessGroup);
      clear(newsGroup);
      watermarkEl.hidden = true;
      openBarEl.hidden = true;
      countdownEl.hidden = true;
      clear(countdownEl);
      return;
    }
    const eff = effectiveSettings();
    const pal = paletteOf();
    const { width, height, rightScaleW } = paneMetrics();
    displayEl.style.right = `${rightScaleW}px`;
    displayEl.style.height = `${height}px`;
    const [visStart, visEnd] = visibleIndexBounds();
    const ts = chart.timeScale() as unknown as { logicalToCoordinate?: (l: number) => number | null };
    const xOf = (idx: number): number => {
      const raw = ts.logicalToCoordinate?.(idx);
      if (typeof raw === "number" && Number.isFinite(raw)) return raw;
      const span = Math.max(1, visEnd - visStart + 1);
      return ((idx - visStart + 0.5) / span) * width;
    };

    const showWm = eff.appearance.watermark && Boolean(symbol);
    watermarkEl.hidden = !showWm;
    if (showWm) clear(watermarkEl, `${symbol} · ${sizeNow()}`);
    else clear(watermarkEl);

    clear(srGroup);
    for (const z of srNow()) {
      const a = main.priceToCoordinate(z.hi);
      const b = main.priceToCoordinate(z.lo);
      if (a === null || b === null || !Number.isFinite(a) || !Number.isFinite(b)) continue;
      const mid = (a + b) / 2;
      const tall = Math.max(4, Math.abs(b - a));
      const top = Math.round(mid - tall / 2);
      if (top + tall < 0 || top > height) continue;
      const words = `${z.side === "R" ? "Resistance" : "Support"} ${priceWords(z.lo)}–${priceWords(z.hi)} · ${z.touches} touches`;
      const tip = top < 14 ? " sr-tip-top" : top + tall > height - 14 ? " sr-tip-bot" : "";
      srGroup.append(
        h(
          "div",
          { class: `cv-sr ${z.side === "R" ? "res" : "sup"}${tip}`, style: `top:${top}px;height:${Math.round(tall)}px;--sr-a:${(0.07 + 0.13 * z.strength).toFixed(3)}` },
          h("span", { class: "cv-sr-edge", "aria-label": words }, h("span", { class: "cv-sr-tip" }, words)),
        ),
      );
    }

    clear(hlGroup);
    if (eff.display.highLowMarks && visEnd >= visStart) {
      let hiIdx = visStart;
      let loIdx = visStart;
      for (let i = visStart + 1; i <= visEnd; i++) {
        if (shown[i].high > shown[hiIdx].high) hiIdx = i;
        if (shown[i].low < shown[loIdx].low) loIdx = i;
      }
      const hiVal = shown[hiIdx].high;
      const loVal = shown[loIdx].low;
      const hiX = Math.max(4, Math.min(width - 96, Math.round(xOf(hiIdx) - 24)));
      const loX = Math.max(4, Math.min(width - 96, Math.round(xOf(loIdx) - 24)));
      const hiYRaw = main.priceToCoordinate(hiVal);
      const loYRaw = main.priceToCoordinate(loVal);
      const hiTop = Math.max(2, Math.min(height - 22, Math.round((typeof hiYRaw === "number" && Number.isFinite(hiYRaw) ? hiYRaw : 18) - 20)));
      const loTop = Math.max(2, Math.min(height - 22, Math.round((typeof loYRaw === "number" && Number.isFinite(loYRaw) ? loYRaw : height - 24) + 4)));
      hlGroup.append(
        h("div", { class: "cv-hl-mark cv-hl-high", style: `left:${hiX}px;top:${hiTop}px;color:${pal.up}` }, `▲ H ${priceWords(hiVal)}`),
        h("div", { class: "cv-hl-mark cv-hl-low", style: `left:${loX}px;top:${loTop}px;color:${pal.down}` }, `▼ L ${priceWords(loVal)}`),
      );
    }

    clear(sessGroup);
    if (eff.display.sessionMarkers && isIntra(size) && visEnd >= visStart) {
      let lastX = -999;
      const row = tagRow(height, eff.display.newsMarkers);
      for (let i = visStart; i <= visEnd; i++) {
        const cur = classifyBarSess(shown[i] as IBar);
        const prev = i > 0 ? classifyBarSess(shown[i - 1] as IBar) : null;
        if (prev === cur) continue;
        const x = Math.round(xOf(i));
        if (x < 0 || x > width - 26 || x - lastX < 26) continue;
        lastX = x;
        const code = cur === "pre" ? "PRE" : cur === "regular" ? "REG" : cur === "post" ? "POST" : "ON";
        sessGroup.append(h("span", { class: "cv-sess-tag", "data-sess": code, style: `left:${x}px;top:${row(i, x, xOf)}px` }, code));
      }
    }

    clear(newsGroup);
    if (eff.display.newsMarkers && !newsHidden && symbolNews.length > 0 && symbolNewsFor === symbol && visEnd >= visStart) {
      const byBar = new Map<number, NewsMarkerItem[]>();
      for (const item of symbolNews) {
        const idx = matchNewsToBarIndex(item);
        if (idx < visStart || idx > visEnd) continue;
        const list = byBar.get(idx) ?? [];
        list.push(item);
        byBar.set(idx, list);
      }
      const sorted = [...byBar.entries()].sort((a, b) => a[0] - b[0]);
      const clusters: { idx: number; x: number; items: NewsMarkerItem[] }[] = [];
      for (const [idx, items] of sorted) {
        const x = Math.max(2, Math.min(width - 22, Math.round(xOf(idx) - 9)));
        const prev = clusters[clusters.length - 1];
        if (prev && Math.abs(x - prev.x) < 20) {
          prev.items.push(...items);
        } else {
          clusters.push({ idx, x, items: [...items] });
        }
      }
      for (const { idx, x, items } of clusters) {
        const isOpen = openNewsBarIdx === idx;
        const pin = h(
          "button",
          {
            type: "button",
            class: "cv-news-pin",
            "data-bar": String(idx),
            title: items.length === 1 ? `${items[0].source}: ${items[0].headline}` : `${items.length} news headlines`,
            "aria-label": `News on ${timeWords(shown[idx].time)}`,
            "aria-expanded": String(isOpen),
            style: `left:${x}px;bottom:4px`,
            onpointerdown: (e: Event) => e.stopPropagation(),
            onclick: (e: Event) => {
              e.stopPropagation();
              openNewsBarIdx = openNewsBarIdx === idx ? null : idx;
              paintDisplayLayer();
            },
          },
          items.length > 1 ? `N${items.length}` : "N",
        );
        newsGroup.append(pin);
        if (isOpen) {
          const popLeft = Math.max(6, Math.min(width - 280, x - 40));
          const pop = h(
            "div",
            {
              class: "cv-news-pop",
              role: "dialog",
              "aria-label": `News for ${symbol}`,
              style: `left:${popLeft}px;bottom:26px`,
              onpointerdown: (e: Event) => e.stopPropagation(),
              onclick: (e: Event) => e.stopPropagation(),
            },
            h(
              "div",
              { class: "cv-news-pop-head" },
              h("strong", {}, `${symbol} · ${items.length} headline${items.length === 1 ? "" : "s"}`),
              h(
                "button",
                {
                  type: "button",
                  class: "quiet mini cv-news-close",
                  "aria-label": "Close news popover",
                  onclick: () => {
                    openNewsBarIdx = null;
                    paintDisplayLayer();
                  },
                },
                "×",
              ),
            ),
            ...items.slice(0, 6).map((it) =>
              h(
                "div",
                { class: "cv-news-item" },
                h("div", { class: "cv-news-meta dim small" }, `${it.nyTimeWords} · `, it.source),
                h("div", { class: "cv-news-hl" }, it.headline),
              ),
            ),
          );
          newsGroup.append(pop);
        }
      }
    }

    const lastIdx = shown.length - 1;
    const showOpenBar = eff.appearance.liveOpenBarHighlight && lastIdx >= visStart && lastIdx <= visEnd;
    openBarEl.hidden = !showOpenBar;
    if (showOpenBar) {
      const lastBar = shown[lastIdx];
      const up = lastBar.close >= lastBar.open;
      const col = up ? pal.up : pal.down;
      const reduced = prefersReducedMotion();
      const x = Math.max(4, Math.min(width - 92, Math.round(xOf(lastIdx) - 36)));
      const yRaw = main.priceToCoordinate(lastBar.close);
      const top = Math.max(2, Math.min(height - 22, Math.round((typeof yRaw === "number" && Number.isFinite(yRaw) ? yRaw : height / 2) - 9)));
      openBarEl.className = `cv-openbar-dot${reduced ? " reduced" : ""}`;
      openBarEl.style.left = `${x}px`;
      openBarEl.style.top = `${top}px`;
      openBarEl.style.color = col;
      openBarEl.style.borderColor = col;
      openBarEl.textContent = `${up ? "▲" : "▼"} OPEN BAR`;
    }
    paintCountdown();
  }

  function orderBoxOpenOnChart(): boolean {
    if (priceMarks.length > 0 || pricePick !== null) return true;
    if (el.closest?.(".wpanel.ob-open")) return true;
    const obox = el.parentElement?.querySelector?.(".obox") as HTMLElement | null;
    if (obox && !obox.hidden) return true;
    return false;
  }

  function paintPassiveMarks(height: number, rightScaleW: number) {
    if (!chart || !main || !shown.length || orderBoxOpenOnChart()) {
      clear(passiveMarksEl);
      passiveMarksEl.hidden = true;
      return;
    }
    const eff = effectiveSettings();
    const tr = eff.trade;
    if (!tr.costBasisLine && !tr.openOrderLines && !tr.optionPositions) {
      clear(passiveMarksEl);
      passiveMarksEl.hidden = true;
      return;
    }
    const lp = lastPrice();
    const refPrice = lp && lp.symbol === symbol ? lp.price : (shown[shown.length - 1]?.close ?? null);
    const marks = buildPassiveTradeMarks({
      symbol,
      trade: tr,
      desk: passiveDesk,
      optionBook: passiveOptBook,
      refPrice,
    });
    if (!marks.length) {
      clear(passiveMarksEl);
      passiveMarksEl.hidden = true;
      return;
    }
    const pal = paletteOf();
    passiveMarksEl.style.right = `${rightScaleW}px`;
    passiveMarksEl.style.height = `${height}px`;
    passiveMarksEl.classList.toggle("right", tr.labelPlacement === "right");
    clear(passiveMarksEl);
    let visibleCount = 0;
    for (const m of marks) {
      const y = main.priceToCoordinate(m.price);
      const off = y === null || !Number.isFinite(y) || y < 0 || (height > 0 && y > height);
      if (off) continue;
      visibleCount++;
      let lineCol = "";
      let lblCol = "";
      if (m.kind === "buy") {
        lineCol = pal.up;
        lblCol = pal.up;
      } else if (m.kind === "sell") {
        lineCol = pal.down;
        lblCol = pal.down;
      } else if (m.kind === "cost") {
        lblCol = m.label.includes("▼") ? pal.down : m.label.includes("▲") ? pal.up : "#5fd3ff";
      }
      const lbl = h("span", { class: "cv-pmark-lbl", style: lblCol ? `color:${lblCol}` : undefined }, m.label);
      const row = h(
        "div",
        {
          class: `cv-pmark ${m.kind}`,
          "data-passive-key": m.key,
          style: `top:${Math.round(y)}px${lineCol ? `;border-color:${lineCol}` : ""}`,
        },
        lbl,
      );
      passiveMarksEl.append(row);
    }
    passiveMarksEl.hidden = visibleCount === 0;
  }

  const mainHeight = () => (chart as unknown as { paneSize?: (i?: number) => { height: number } }).paneSize?.(0)?.height ?? chart?.panes?.()?.[0]?.getHeight?.() ?? box.clientHeight;
  /** Where paintMarks shows no line. */
  const offPane = (y: number, height = mainHeight()) => y < 0 || (height > 0 && y > height);

  /**
   * No name covers another. First comes a halt, then what is said at the edge of orders out of sight, positions
   * and orders, halt lines, and the day's high and low: each gives way to those before it, and its line stays at
   * its price. The candle's prices keep the corner under the halt; where they are more than a line or two an
   * order's name may lie over them. A halt line or a day's high with no room near it goes without its name: both
   * prices are said beside the chart too.
   */
  function paintMarks() {
    if (!chart || !main) return;
    const c = chart as unknown as { priceScale?: (id: string) => { width?: () => number } };
    const height = mainHeight();
    const rightScaleW = c.priceScale?.("right")?.width?.() ?? 0;
    marksEl.style.right = `${rightScaleW}px`;
    marksEl.style.height = `${height}px`;
    type Named = { x: MarkEl; m: PriceMark; y: number };
    const [held, orders, halts, days]: Named[][] = [[], [], [], []];
    let out: { m: PriceMark; y: number; more?: number }[] = [];
    for (const m of allMarks()) {
      const x = markEls.get(m.key);
      if (!x) continue;
      const y = main.priceToCoordinate(m.price);
      const off = y === null || !Number.isFinite(y) || offPane(y, height);
      x.el.hidden = off;
      if (off) {
        if (m.edge && y !== null && Number.isFinite(y)) out.push({ m, y });
        continue;
      }
      x.el.style.top = `${y}px`;
      if (m.ghost) continue;
      (m.kind === "halt" ? halts : m.kind === "level" ? days : m.kind === "position" || m.kind === "filled-pos" ? held : orders).push({ x, m, y });
    }
    // Of the prior highs and lows out of sight only the nearest is said at each edge, with how many are past it.
    const nearest = [true, false].flatMap((above) => {
      const past = out.filter((o) => o.m.kind === "level" && o.y < 0 === above).sort((a, b) => Math.abs(a.y) - Math.abs(b.y));
      return past.slice(0, 1).map((o) => ({ ...o, more: past.length - 1 }));
    });
    out = [...out.filter((o) => o.m.kind !== "level"), ...nearest];
    const wide = marksEl.clientWidth;
    /** Where a name is by its line, before it gives way. */
    const home = ({ x: { el, label, aside = 0 }, m, y }: Named): Spot & { tall: number } => {
      const [tall, long] = [label.offsetHeight, label.offsetWidth];
      const top = y + el.clientTop + (m.long ? -tall / 2 : label.offsetTop - (parseFloat(label.style.marginTop) || 0));
      // A chart too narrow for the room kept at its right shows the whole of it all the same.
      const right = m.tone === "blue" || m.kind === "filled-pos" ? Math.max(0, Math.min(HELD_RIGHT_PX, wide - long - 4)) : null;
      if (right !== null && wide) label.style.right = right < HELD_RIGHT_PX ? `${right}px` : "";
      const left = right === null ? (parseFloat(el.style.left) || 0) + label.offsetLeft - aside : wide - right - long;
      return { left, right: left + long, top, bottom: top + tall, tall };
    };
    const move = ({ x: { label } }: Named, by: number) => void (label.style.marginTop = Math.round(by) ? `${Math.round(by)}px` : "");
    const spot = (e: HTMLElement, up = 0): Spot => ({ left: e.offsetLeft, right: e.offsetLeft + e.offsetWidth, top: up + e.offsetTop, bottom: up + e.offsetTop + e.offsetHeight });
    const hides = (a: Spot, b: Spot) => a.left < b.right && b.left < a.right && a.top < b.bottom - 1 && b.top < a.bottom - 1;

    el.classList.remove("cv-tight");
    const taken: Spot[] = halt.el.hidden ? [] : [spot(halt.el)];
    const under = taken.length ? taken[0].bottom + 2 : 0;
    const notes = { above: Math.max(4, under), below: 0 };
    for (const [k, e] of edgeEls)
      if (!out.some((o) => o.m.key === k)) {
        e.remove();
        edgeEls.delete(k);
      }
    const late = (o: { m: PriceMark }) => o.m.kind === "halt" || o.m.kind === "level";
    paintEdges(out.filter((o) => !late(o)), height, notes, taken);
    let roof = notes.above > 4 ? notes.above : 0;
    // Free at the right of the candle's prices: the scale, and in a wide chart the names beside it.
    const side = box.clientWidth < 640 ? 76 : 190;
    over.style.setProperty("--roof", `${roof}px`);
    over.style.setProperty("--side", `${side}px`);
    const readAt = (): Spot => {
      const top = over.offsetTop - box.offsetTop;
      return { left: 0, right: box.clientWidth - side, top, bottom: top + over.offsetHeight };
    };
    const read = readAt();
    // The lines, and the prices on the scale, stay where they are.
    const lp = lastPrice();
    const now = lp && lp.symbol === symbol ? main.priceToCoordinate(lp.price) : null;
    /** Stands the names of positions and orders below `roof`, clear of `others`: null when one would still hide another. */
    const stand = (others: Spot[], roof: number, aside: boolean, far: number, tight = false): Spot[] | null => {
      const names: Spot[] = [];
      let clear = true;
      const mids = (tight ? [] : held).map((o) => {
        const s = home(o);
        // Moved under the candle's prices, it leaves room for the orders above it: a sale is never shown below the position it is over.
        const room = others.includes(read) ? roof + LABEL_GAP_PX * (0.5 + Math.min(2, orders.filter((w) => w.y < o.y).length)) - s.tall / 2 : 0;
        const at = freeTop(Math.max(s.top, room), s, s.tall, [...others, ...names], height) ?? s.top;
        move(o, at - s.top);
        names.push({ ...s, top: at, bottom: at + s.tall });
        return at + s.tall / 2;
      });
      const rest = (tight ? [...held, ...orders] : [...orders]).sort((a, b) => a.y - b.y);
      const at = rest.map(home);
      const wideEach = Math.max(1, ...at.map((s) => s.right - s.left)) + 8;
      const cols = aside ? Math.max(1, Math.floor((wide - TAGS_PX) / wideEach)) : 1;
      const gap = tight ? Math.min((height - notes.below - roof) / rest.length - 0.1, ...at.map((s) => s.tall)) : Math.max(LABEL_GAP_PX, ...at.map((s) => s.tall + 1));
      for (let c = 0; c < cols; c++) {
        const mine = rest.map((o, i) => ({ o, s: at[i] })).filter((_, i) => i % cols === c);
        if (!mine.length) break;
        const lines = mine.map(({ s }) => s.top + s.tall / 2);
        let by: number[] = [];
        let spots: Spot[] = [];
        // Better past the price now, and then past the position, than on another name.
        clear = [now !== null && Number.isFinite(now) ? [...mids, now] : mids, mids, []].some((walls) => {
          by = labelSlots(lines, mids, height - notes.below, walls, roof, gap, far).map((mid, i) => Math.round(mid - lines[i]));
          spots = mine.map(({ s }, i) => ({ left: s.left + c * wideEach, right: s.right + c * wideEach, top: s.top + by[i], bottom: s.bottom + by[i] }));
          return spots.every((s, i) => s.top >= roof - 1 && ![...others, ...names, ...spots.slice(0, i)].some((n) => hides(s, n)));
        }) && clear;
        mine.forEach(({ o }, i) => {
          move(o, by[i]);
          if (held.includes(o)) return;
          o.x.aside = c * wideEach;
          o.x.label.style.left = c ? `${spots[i].left}px` : "";
          leadTo(o.x, o.m, by[i]);
        });
        names.push(...spots);
      }
      return clear ? names : null;
    };
    /** The last resort: small names, one under the other, and a halt in one line. */
    const tight = () => {
      el.classList.add("cv-tight");
      if (!halt.el.hidden) {
        taken[0] = spot(halt.el);
        if (roof === under) over.style.setProperty("--roof", `${(roof = taken[0].bottom + 2)}px`);
      }
      return stand(taken, roof, false, Infinity, true) ?? [...held, ...orders].map((o) => spot(o.x.label, o.y));
    };
    /** Below the candle's prices and the names of the indicators under them. */
    const below = (far: number) => stand([...taken, read], Math.max(0, read.bottom), false, far);
    // In a crowd: a little further from their lines, but not from under the pointer that holds one; then over the candle's prices, then side by side, then further still, then smaller.
    const names =
      below(LABEL_FAR_PX) ??
      (dragging === null ? below(read.bottom + LABEL_GAP_PX) : null) ??
      stand(taken, roof, false, LABEL_FAR_PX) ??
      stand(taken, roof, true, LABEL_FAR_PX) ??
      stand(taken, roof, true, Infinity) ??
      tight();
    taken.push(...names);
    for (const { x, y } of [...held, ...orders]) taken.push(...[x.tag, x.x].filter((e) => !e.hidden).map((e) => spot(e, y)));
    paintPassiveMarks(height, rightScaleW);
    for (const row of passiveMarksEl.children as Iterable<HTMLElement>) {
      const lbl = row.firstElementChild as HTMLElement;
      const s = spot(lbl, row.offsetTop);
      const at = freeTop(s.top, s, s.bottom - s.top, taken, height);
      if (at === null) continue;
      if (at !== s.top) lbl.style.marginTop = `${at - s.top}px`;
      taken.push({ ...s, top: at, bottom: at + s.bottom - s.top });
    }

    // What is by the scale stands beside the candle's prices, or below them where the chart is narrow.
    const prices = readAt();
    const beside = over.offsetLeft - box.offsetLeft + over.offsetWidth + 4;
    taken.push(prices);
    paintEdges(out.filter(late), height, notes, taken);
    for (const o of [...halts, ...days]) {
      const s = home(o);
      // Its line starts beside the candle's prices, not through them.
      o.x.el.style.left = o.y > prices.top && o.y < prices.bottom ? `${beside}px` : "";
      // On the side of its line away from the price, where it hides no candle.
      const want = now !== null && o.y > now ? o.y + 2 : o.y - s.tall - 1;
      const at = freeTop(want, s, s.tall, taken, height);
      const shown = at !== null && Math.abs(at - want) <= LABEL_FAR_PX;
      o.x.label.style.visibility = shown ? "" : "hidden";
      if (!shown) continue;
      move(o, at - s.top);
      o.x.label.classList.toggle("on-line", [...halts, ...days].some((l) => at < l.y && at + s.tall > l.y));
      taken.push({ ...s, top: at, bottom: at + s.tall });
    }
    paintDisplayLayer();
  }

  /** From a label moved off its line to that line. */
  function leadTo(x: MarkEl, m: PriceMark, by: number) {
    if (!by) return void (x.lead && (x.lead.hidden = true));
    if (!x.lead) x.el.append((x.lead = h("span", { class: "cv-mark-lead" })));
    const s = x.lead.style;
    x.lead.hidden = false;
    x.lead.className = `cv-mark-lead ${by < 0 ? "up" : "down"}`;
    s.top = `${Math.min(0, by)}px`;
    s.height = `${Math.abs(by)}px`;
    s.left = x.aside ? `${x.aside + 3}px` : "";
    s.borderColor = m.look?.line ?? "";
  }

  /** A line out of sight is said at the edge it is past, under the `notes` already there; a tap there brings its line in. */
  function paintEdges(out: { m: PriceMark; y: number; more?: number }[], height: number, notes: { above: number; below: number }, taken: Spot[]) {
    // The nearest price is the nearest to the candles.
    for (const { m, y, more } of [...out].sort((a, b) => Math.abs(b.y) - Math.abs(a.y))) {
      const where = y < 0 ? "above" : "below";
      let e = edgeEls.get(m.key);
      if (!e) {
        const key = m.key;
        e = h("button", { type: "button", class: "cv-edge", onclick: () => reach(key) }) as HTMLButtonElement;
        edgeEls.set(key, e);
        marksEl.append(e);
      }
      const halts = m.kind === "halt";
      const level = m.kind === "level";
      e.className = level ? "cv-edge level" : halts ? `cv-edge halt${m.tone ? " is-dim" : ""}` : "cv-edge";
      const words = [m.badge, halts || level ? `${where === "above" ? "↑" : "↓"} ${m.edge!.name}` : `${m.edge!.name} ${where}`, m.edge!.tag, m.edge!.state, more ? `${more} more` : null].filter(Boolean).join(" · ");
      if (e.textContent !== words) e.textContent = words;
      e.title = "Tap to bring its line into view";
      // Higher on a phone, for a finger.
      const tall = Math.max(EDGE_PX, e.offsetHeight + 4);
      const want = where === "above" ? notes.above : Math.max(0, height - notes.below - tall);
      const [left, right] = [e.offsetLeft, e.offsetLeft + e.offsetWidth];
      const top = freeTop(want, { left, right }, e.offsetHeight, taken, height) ?? want;
      notes[where] = where === "above" ? top + tall : height - top;
      taken.push({ left, right, top, bottom: top + e.offsetHeight });
      e.style.top = `${top}px`;
      e.style.borderColor = m.look?.line ?? "";
      e.style.background = m.look?.back ?? "";
      e.style.color = m.look?.text ?? "";
    }
  }

  /** The price scale takes this line in, and goes on following the candles. */
  function reach(key: string) {
    reached.add(key);
    main?.applyOptions({ autoscaleInfoProvider: scaleWith });
    main?.priceScale().applyOptions({ autoScale: true });
    paintMarks();
    paintMarksSoon();
  }
  const scaleWith = (base: () => AutoscaleInfo | null): AutoscaleInfo | null => {
    const info = base();
    const at = allMarks().filter((m) => reached.has(m.key) && m.price > 0).map((m) => m.price);
    if (!info?.priceRange || !at.length) return info;
    const { minValue, maxValue } = info.priceRange;
    return { ...info, priceRange: { minValue: Math.min(minValue, ...at), maxValue: Math.max(maxValue, ...at) } };
  };

  function paintMarksSoon() {
    if (marksFrame) return;
    if (typeof requestAnimationFrame === "undefined") return paintMarks();
    let done = false;
    const id = requestAnimationFrame(() => {
      done = true;
      marksFrame = 0;
      paintMarks();
    });
    if (!done) marksFrame = id;
  }

  /** Ends a drag as if it had not been: an interrupted touch, Esc, a redraw. Nothing it moved is kept. */
  function cutDrag(why: DragCut) {
    dropPress();
    const key = dragging;
    if (key === null) return;
    const own = dragHeld?.own ?? null;
    endDrag();
    if (own) own.edge(key, "cut", why);
    else dragEdge?.(key, "cut", why);
  }

  function endDrag() {
    const held = dragHeld;
    dragging = null;
    dragHeld = null;
    if (!held || typeof held.id !== "number") return;
    try {
      held.tag.releasePointerCapture?.(held.id);
    } catch {
      /* the pointer has gone already */
    }
  }

  function dropPress() {
    if (press) clearTimeout(press.timer);
    press = null;
  }

  const onDragEsc = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || (dragging === null && !press)) return;
    e.preventDefault();
    e.stopPropagation();
    cutDrag("esc");
  };

  function wireDrag(tag: HTMLElement, key: string) {
    /** The height the held line would be let go at. */
    const heldAt = (e: PointerEvent) => e.clientY - box.getBoundingClientRect().top - (dragHeld?.own ? dragHeld.off : 0);
    const samePointer = (e: PointerEvent, id: number | undefined) => e.pointerId === undefined || id === undefined || e.pointerId === id;
    const grab = (id: number, y: number) => {
      const own = handsOf(key);
      const m = own && allMarks().find((x) => x.key === key);
      const line = m && main ? main.priceToCoordinate(m.price) : null;
      dragging = key;
      dragHeld = { tag, id, own, from: y, off: typeof line === "number" && Number.isFinite(line) ? y - box.getBoundingClientRect().top - line : 0 };
      if (own) own.edge(key, "start");
      else dragEdge?.(key, "start");
    };
    tag.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement | null)?.closest?.("button")) return;
      if (!(markDrag || handsOf(key)) || allMarks().find((m) => m.key === key)?.drag !== true) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.button > 0) return;
      // A second finger takes no line; the same pointer down again means its last release was never seen.
      if (dragging !== null && !samePointer(e, dragHeld?.id)) return;
      if (press && !samePointer(e, press.id)) return;
      cutDrag("lost");
      tag.setPointerCapture?.(e.pointerId);
      if (e.pointerType !== "touch" || !handsOf(key)) return grab(e.pointerId, e.clientY);
      const p = {
        key,
        tag,
        id: e.pointerId,
        x: e.clientX,
        y: e.clientY,
        timer: setTimeout(() => {
          if (press !== p) return;
          press = null;
          if (allMarks().find((m) => m.key === key)?.drag === true) grab(p.id, p.y);
        }, TOUCH_HOLD_MS),
      };
      press = p;
    });
    tag.addEventListener("pointermove", (e) => {
      if (press && press.key === key && samePointer(e, press.id) && Math.hypot(e.clientX - press.x, e.clientY - press.y) > TOUCH_SLOP_PX) dropPress();
      if (dragging !== key || !main || !samePointer(e, dragHeld?.id)) return;
      // The button came up where nothing here could see it.
      if (e.pointerType === "mouse" && e.buttons === 0) return cutDrag("lost");
      const own = dragHeld?.own;
      if (!own && !markDrag) return;
      const y = heldAt(e);
      // Off the pane there is no line to see, so no price to let go at: it is back where it was.
      const still = own && (Math.abs(e.clientY - dragHeld!.from) < DRAG_FROM_PX || offPane(y));
      const v = still ? (allMarks().find((m) => m.key === key)?.price ?? null) : main.coordinateToPrice(y);
      if (v === null || !Number.isFinite(v) || v <= 0) return;
      if (own) own.drag(key, v);
      else markDrag?.(key, v);
    });
    tag.addEventListener("pointerup", (e) => {
      if (press && press.key === key && samePointer(e, press.id)) dropPress();
      if (dragging !== key || !samePointer(e, dragHeld?.id)) return;
      const own = dragHeld?.own;
      if (own && offPane(heldAt(e))) return cutDrag("lost");
      dragging = null;
      dragHeld = null;
      if (own) own.edge(key, "end");
      else dragEdge?.(key, "end");
    });
    const cut = () => {
      if (dragging === key || press?.key === key) cutDrag("lost");
    };
    tag.addEventListener("pointercancel", cut);
    tag.addEventListener("lostpointercapture", cut);
    tag.addEventListener("contextmenu", (e) => {
      if (dragging === key || press?.key === key) e.preventDefault();
    });
  }

  function lastPrice(): ChartPrice | null {
    const pq = schwabProblem ? null : priceQuote;
    const q = pq && (pq.q?.symbol === undefined || pq.q.symbol === symbol) ? { ...pq.q, age_s: typeof pq.q.age_s === "number" ? pq.q.age_s + Math.max(0, Date.now() - pq.at) / 1000 : pq.q.age_s } : null;
    const curPhase = livePhase();
    const qp = pos(q?.last) ?? pos(q?.regular_last);
    if (q && qp !== null) return { price: qp, words: quoteNamed(q, curPhase, session), src: onAlpaca() ? String(q.src ?? "Alpaca quote") : `Schwab's quote (${q.src ?? "Schwab quote"})`, symbol };
    const b = shown[shown.length - 1];
    if (!b) return null;
    const held = isIntra(size) ? intra.get(size) : dayHeld;
    const l = lateNow();
    const words = onSchwab()
      ? "Schwab bars, last bar"
      : onWebull()
        ? "Webull bars, last bar"
        : onMoomoo()
        ? "Moomoo bars, last bar"
        : onAlpaca()
        ? "Alpaca bars, last bar"
        : l
        ? `IBKR bars, ${l.how === "floor" ? "at least" : "about"} ${l.m} minutes late`
        : "IBKR bars, measured on time";
    return { price: b.close, words, src: `the chart's last bar${b.q ? ", moved by Schwab's quote" : ""} (${held?.src ?? ""})`, symbol };
  }

  function paintLegend() {
    const eff = effectiveSettings();
    const pal = paletteOf();
    const on = (["vwap", "ema9", "ema20", "ema200", "ma20", "ma50", "ma200", "bb", "macd"] as Ind[]).filter((k) => inds.has(k) && (k !== "vwap" || isIntra(size)));
    const marks = on.map((k) => h("span", { class: "lg-page", style: `color: ${IND_COLOR[k]}` }, "━"));
    const candleKey =
      eff.appearance.candlePreset !== "green_red"
        ? [
            on.length ? " · " : "",
            h("span", { class: "cv-candle-key" }, h("span", { style: `color:${pal.up}` }, "▲ UP"), " / ", h("span", { style: `color:${pal.down}` }, "▼ DOWN")),
          ]
        : [];
    clear(legend, ...(on.length ? [...marks, " this page's · ", h("span", { class: "lg-bots" }, "╌"), " the bots'"] : []), ...candleKey);
  }

  /** Candles the chart holds: `shown` can be the bars read themselves, which have grown by then. */
  let laid = 0;
  /** How far the view moves when there are `now` candles: along with the newest where that is in view, but in a one-day view new ones use the room to the right first. */
  function followBy(now: number): number {
    const view = viewAt();
    const added = now - laid;
    if (!view || view.to < laid - 1) return 0;
    return range === "1D" && !zoomed && added > 0 ? Math.max(0, Math.min(added, now - 0.5 - view.to)) : added;
  }

  /** The library moves the view itself when a candle is added. */
  function keepPlace() {
    chart?.timeScale().applyOptions?.({ shiftVisibleRangeOnNewBar: followBy(laid + 1) > 0 });
  }

  type Logical = { from: number; to: number };
  /** A view asked for and not drawn yet: the library goes there with the next frame, and until then tells the old one. */
  let asked: Logical | null = null;
  let least = MIN_BAR_SPACING_PX;
  const viewAt = (): Logical | null => asked ?? chart?.timeScale().getVisibleLogicalRange() ?? null;
  function goTo(r: Logical) {
    asked = r;
    const ts = chart!.timeScale();
    const min = Math.min(MIN_BAR_SPACING_PX, ((ts.width?.() || box.clientWidth || 1) / (r.to - r.from + 1)) / 2);
    if (min !== least) ts.applyOptions?.({ minBarSpacing: (least = min) });
    ts.setVisibleLogicalRange(r);
  }
  function viewMoved() {
    asked = null;
    paintMarksSoon();
  }

  /** Where the view was, by its first whole candle: a chart drawn again for the same symbol and view goes back there. */
  let backTo: { view: string; at: unknown; wide: number; newest: boolean } | null = null;
  /** A new day starts the one-day view again. */
  const viewKey = () => `${range} ${sizeLabel()} ${zoomed} ${range === "1D" ? dayOf(Number(shown[shown.length - 1]?.time)) : ""}`;
  function viewHeld(): typeof backTo {
    const lr = viewAt();
    if (!lr || !shown.length) return null;
    const at = shown[Math.max(0, Math.min(shown.length - 1, Math.ceil(lr.from - 0.01)))].time;
    return { view: viewKey(), at, wide: lr.to - lr.from, newest: lr.to >= shown.length - 1 };
  }

  function showRange() {
    if (!chart || !shown.length) return;
    const back = backTo?.view === viewKey() ? shown.findIndex((b) => b.time === backTo!.at) : -1;
    if (back >= 0) {
      const { wide, newest } = backTo!;
      const from = Math.max(back || -0.5, newest ? shown.length - 0.5 - wide : -0.5);
      goTo({ from, to: from + wide });
    } else if (pendingJzSpanSec !== null) {
      const sec = pendingJzSpanSec;
      pendingJzSpanSec = null;
      applyJzSpanZoom(sec);
    } else if (zoomed) {
      const preset = JZ_RANGE_PRESETS.find(([k]) => k === zoomed);
      const sec = preset ? preset[1] : zoomed.startsWith("C:") ? parseJzSpan(zoomed.slice(2)) : null;
      if (sec !== null) applyJzSpanZoom(sec);
      else {
        const i = firstIndex();
        lay(i, Math.max(shown.length, i + fits()) - 0.5);
      }
    } else {
      // The span picked and no more: few candles leave room to their right, never to days before them.
      const i = firstIndex();
      lay(i, Math.max(shown.length, i + fits()) - 0.5);
    }
    if (type === "baseline") main?.applyOptions({ baseValue: { type: "price", price: baseOf() } } as any);
  }

  function paintCount() {
    paintLine();
    const inDay = isIntra(size);
    const held = inDay ? intra.get(size) : dayHeld;
    const src = held?.src ?? "";
    const adjusted = !inDay && dayHeld?.adjusted === true;
    const words = customTf
      ? `${shown.length} ${customTf} bars (from ${inDay ? SIZE_NAME[size] : "daily"})`
      : inDay
        ? `${shown.length} ${SIZE_NAME[size]} bars`
        : size === "1D"
          ? `${shown.length} daily bars`
          : `${shown.length} ${size === "1W" ? "weekly" : "monthly"} bars from ${daily.length} daily`;
    const source: { q?: boolean }[] = inDay ? (intra.get(size)?.bars ?? []) : daily;
    const fromQuotes = onSchwab() ? source.filter((b) => b.q).length : 0;
    const about = [
      adjusted ? "Dividend-adjusted" : null,
      onSchwab() ? "Adjustment not stated" : null,
      (onWebull() || onMoomoo() || onAlpaca()) && inDay ? "As traded" : null,
      fromQuotes ? `${fromQuotes} from quotes` : null,
    ].filter((w): w is string => w !== null);
    notesBtn.hidden = false;
    clear(notesBtn, "i");
    clear(
      barNotes,
      num(words, src),
      ...about.map((w) => ` · ${w}`),
      hint(
        onAlpaca()
          ? `Alpaca ${(alpacaFeed || al?.feed || "iex").toUpperCase()} ${inDay ? "intraday bars (NY time; EXT includes pre/post/overnight)" : "split-adjusted daily bars"}. Live trades/quotes streamed on chart. Display only; bots read IBKR.`
          : onWebull()
          ? `Webull ${inDay ? "intraday bars (NY time, updated every min; EXT includes pre/post/overnight)" : "forward-adjusted daily bars"}. Display only; bots read IBKR.`
          : onMoomoo()
          ? `Moomoo ${inDay ? "intraday bars as traded (NY time; EXT includes pre/post, not overnight)" : "forward-adjusted daily bars"}. Each symbol read takes one of Moomoo's 100 history slots for 7 days${mmQuota ? ` (${mmQuota})` : ""}. Display only; bots read IBKR.`
          : onSchwab()
          ? `Schwab ${inDay ? "intraday bars (NY time, updated every min; EXT includes pre/post)" : "daily bars"}. Live bar updates from Schwab quotes (BUILT FROM QUOTES = polled, not streamed). Split/dividend adjustment unstated. Display only; bots read IBKR.`
          : inDay
          ? "IBKR intraday bars as traded (NY regular hours). Display only; drawings are made on 1D bars."
          : adjusted
            ? "IBKR dividend-adjusted daily bars (error 162 fallback). Display only."
            : "IBKR as-traded daily bars. Indicators computed locally. Display only.",
        "the chart",
      ),
    );
    clear(count, note ? h("span", { class: "bad" }, ` ${note}`) : said ? h("span", { class: "cv-said", role: "status" }, ` ${said}`) : null);
  }

  function timeWords(t: string | number): string {
    if (typeof t === "number") return `${isSecondTf(customTf) ? wallSecWords(t) : wallWords(t)} NY`;
    return size === "1W" ? weekWords(t, String(shown[shown.length - 1]?.time ?? "").slice(0, 4)) : t;
  }

  function paintRead() {
    const eff = effectiveSettings();
    const style = eff.display.readoutStyle;
    read.hidden = style === "floating_box";
    if (!shown.length) {
      floatReadEl.hidden = true;
      return clear(read);
    }
    const pal = paletteOf();
    const i = hover ?? shown.length - 1;
    const b = shown[i];
    const prev = (i > 0 ? shown[i - 1] : lead[lead.length - 1])?.close ?? null;
    const ch = prev === null ? null : b.close - prev;
    const cls = ch === null || ch === 0 ? "" : ch > 0 ? "up" : "down";
    const chStyle = eff.appearance.candlePreset !== "green_red" && ch !== null && ch !== 0 ? `color:${ch > 0 ? pal.up : pal.down}` : undefined;
    const dp = Math.abs(b.close) < 1 ? 4 : 2;
    const chText = ch === null ? null : `${ch > 0 ? "▲" : ch < 0 ? "▼" : "■"} ${Math.abs(ch).toFixed(dp)} (${Math.abs((ch / (prev as number)) * 100).toFixed(2)}%)`;
    const at = (k: string) => priceWords(lines[k]?.[i] ?? null);
    const fixed = (k: string, d: number) => {
      const v = lines[k]?.[i];
      return typeof v === "number" ? v.toFixed(d) : "—";
    };
    const named: [string, string, string][] = [];
    if (indShown("vwap") && isIntra(size)) named.push(["vwap", "VWAP", at("vwap")]);
    if (indShown("ema9")) named.push(["ema9", "EMA 9", at("ema9")]);
    if (indShown("ema20")) named.push(["ema20", "EMA 20", at("ema20")]);
    if (indShown("ema200")) named.push(["ema200", "EMA 200", at("ema200")]);
    if (indShown("ma20")) named.push(["ma20", "MA 20", at("ma20")]);
    if (indShown("ma50")) named.push(["ma50", "MA 50", at("ma50")]);
    if (indShown("ma200")) named.push(["ma200", "MA 200", at("ma200")]);
    if (indShown("bb")) named.push(["bb", "BB 20 2", `${at("bbu")} ${at("bbl")}`]);
    if (indShown("rsi")) named.push(["rsi", "RSI 14", fixed("rsi", 2)]);
    if (indShown("macd")) named.push(["macd", "MACD 12 26 9", `${fixed("macd", 3)} ${fixed("signal", 3)}`]);
    const volumeBadgeNow = (idx: number, bar: CBar): { text: string; rvol: number | null; title: string } | null => {
      const inDay = isIntra(size);
      const isLast = idx === shown.length - 1;
      const barRvol = typeof lines.rvol?.[idx] === "number" && Number.isFinite(lines.rvol[idx]) ? (lines.rvol[idx] as number) : null;
      const vs = inDay ? intra.get(size)?.volumeStats : dayHeld?.volumeStats;
      const qSame = lastQuote && (lastQuote.symbol === undefined || lastQuote.symbol === symbol) ? lastQuote : null;
      const qVol = typeof qSame?.volume === "number" && Number.isFinite(qSame.volume) && qSame.volume >= 0 ? qSame.volume : null;
      const qAvg = typeof qSame?.avg_vol_20d === "number" && Number.isFinite(qSame.avg_vol_20d) && qSame.avg_vol_20d > 0 ? qSame.avg_vol_20d : null;
      const qRel = typeof qSame?.rel_vol === "number" && Number.isFinite(qSame.rel_vol) && qSame.rel_vol >= 0 ? qSame.rel_vol : null;

      if (isLast && inDay) {
        const held = typeof vs?.current_vol === "number" && Number.isFinite(vs.current_vol) && vs.current_vol >= 0 ? vs.current_vol : null;
        // One exchange's trades are never measured against the whole market's normal.
        const part = qSame?.one_exchange === true;
        const curVol = part ? (held ?? qVol) : (qVol ?? held);
        const avg20 = qAvg ?? (typeof vs?.avg_vol_20d === "number" && Number.isFinite(vs.avg_vol_20d) && vs.avg_vol_20d > 0 ? vs.avg_vol_20d : null);
        let rvol: number | null = qRel;
        let basis = qRel !== null ? (vs?.basis ?? "quote") : "";
        if (rvol === null && typeof vs?.rel_vol === "number" && Number.isFinite(vs.rel_vol) && vs.rel_vol >= 0) {
          if (vs.basis === "by_time" && curVol !== null && typeof vs.current_vol === "number" && vs.current_vol > 0 && curVol > vs.current_vol) {
            rvol = (vs.rel_vol * curVol) / vs.current_vol;
            basis = "by_time";
          } else {
            rvol = vs.rel_vol;
            basis = vs.basis ?? "day";
          }
        }
        if (rvol === null && curVol !== null && avg20 !== null && !(part && held === null)) {
          rvol = curVol / avg20;
          basis = "day";
        }
        // A made hour still trading has only part of its volume: next to whole ones it would always read low.
        if (rvol === null && barRvol !== null && !madeHours()) {
          rvol = barRvol;
          basis = "bar20";
        }
        if (curVol === null && rvol === null) return null;
        const parts: string[] = [];
        if (curVol !== null) parts.push(`CUR ${volumeWords(curVol)}`);
        if (rvol !== null) parts.push(`RVOL ${formatRelVol(rvol)}`);
        const tipBits = [
          curVol !== null ? `Day vol: ${volumeWords(curVol)}` : "",
          avg20 !== null ? `20d avg: ${volumeWords(avg20)}` : "",
          rvol !== null ? `RVOL: ${formatRelVol(rvol)}${basis ? ` (${basis})` : ""}` : "",
        ].filter(Boolean);
        return { text: parts.join(" · "), rvol, title: tipBits.join(" · ") };
      }

      if (isLast && !inDay) {
        const avg20 = qAvg ?? (typeof vs?.avg_vol_20d === "number" && Number.isFinite(vs.avg_vol_20d) && vs.avg_vol_20d > 0 ? vs.avg_vol_20d : null);
        const rvol = barRvol ?? (typeof bar.volume === "number" && avg20 !== null ? bar.volume / avg20 : null);
        if (rvol === null) return null;
        return {
          text: `RVOL ${formatRelVol(rvol)}`,
          rvol,
          title: `Relative volume vs ${barRvol !== null ? "prior 20 bars" : `${volumeWords(avg20 ?? undefined)} 20d avg`}`,
        };
      }

      if (barRvol === null) return null;
      return {
        text: `RVOL ${formatRelVol(barRvol)}`,
        rvol: barRvol,
        title: `Bar vol ${volumeWords(bar.volume)} · RVOL ${formatRelVol(barRvol)} vs prior 20 bars`,
      };
    };
    const showVolPill = indShown("volume") || indShown("rvol") || !hiddenInds.has("volume");
    const vBadge = showVolPill ? volumeBadgeNow(i, b) : null;
    const pill = vBadge ? h("span", { class: `cv-vol-pill ind-rvol cv-rvol-${relVolTier(vBadge.rvol)}`, title: vBadge.title }, vBadge.text) : null;
    const barSecNow = customTf ? (parseCustomTf(customTf)?.seconds ?? 0) : isIntra(size) ? SIZE_SECS[size] : 0;
    const allBars = barSecNow > 0 ? withLead() : [];
    let volIdx = lead.length + i;
    while (volIdx > 0 && allBars[volIdx]?.q === true && typeof allBars[volIdx]?.volume !== "number") volIdx--;
    const avg5mVol = barSecNow > 0 ? rollingAvgVolPerMin(allBars, volIdx, barSecNow, 5) : null;
    const avg15mVol = barSecNow > 0 ? rollingAvgVolPerMin(allBars, volIdx, barSecNow, 15) : null;
    const showVolNums = indShown("volume") || !hiddenInds.has("volume");
    const figure = (k: "open" | "high" | "low" | "close") => [`${k[0].toUpperCase()} `, h("b", {}, priceWords(b[k]))];
    if (!opts.tile) {
      clear(dayVolume, pill);
      clear(figures.btn, ...figure("close"));
      figures.btn.disabled = !pill && (qhHost.hidden || !!opts.dayLine);
    }
    clearAround(
      read,
      figures.el,
      h("span", { class: "dim" }, timeWords(b.time)),
      ...(["open", "high", "low"] as const).map((k) => h("span", {}, ...figure(k))),
      opts.tile ? h("span", {}, ...figure("close")) : figures.el,
      chText === null ? null : h("span", { class: cls, style: chStyle }, chText),
      showVolNums && typeof b.volume === "number" ? h("span", {}, "Vol ", h("b", {}, volumeWords(b.volume))) : null,
      showVolNums && avg5mVol !== null ? h("span", { class: "cv-vol-avg", title: "Rolling 5-minute average volume per minute" }, "5m Avg ", h("b", {}, volumeWords(avg5mVol))) : null,
      showVolNums && avg15mVol !== null ? h("span", { class: "cv-vol-avg", title: "Rolling 15-minute average volume per minute" }, "15m Avg ", h("b", {}, volumeWords(avg15mVol))) : null,
      opts.tile ? pill : null,
      ...named.map(([k, name, v]) => h("span", { class: `ind-${k}` }, `${name} ${v}`)),
      type === "heikin" ? h("span", { class: "dim" }, "Heikin Ashi: worked-out candles, not traded prices") : null,
    );

    const showFloat = eff.display.crosshair && (style === "floating_box" || style === "both") && hover !== null && hoverPoint !== null;
    floatReadEl.hidden = !showFloat;
    if (showFloat && hoverPoint) {
      const { width, height } = paneMetrics();
      const boxW = Math.min(240, Math.max(110, width - 12));
      const boxH = 62;
      const left = Math.max(6, Math.min(Math.round(hoverPoint.x + 12), Math.max(6, width - boxW - 6)));
      const top = Math.max(6, Math.min(Math.round(hoverPoint.y + 12), Math.max(6, height - boxH - 6)));
      floatReadEl.style.left = `${left}px`;
      floatReadEl.style.top = `${top}px`;
      clear(
        floatReadEl,
        h("div", { class: "dim" }, timeWords(b.time)),
        h("div", {}, `O ${priceWords(b.open)} · H ${priceWords(b.high)} · L ${priceWords(b.low)} · C ${priceWords(b.close)}`),
        chText === null ? null : h("div", { class: cls, style: chStyle }, chText),
        showVolNums && typeof b.volume === "number" ? h("div", {}, `Vol ${volumeWords(b.volume)}${avg5mVol !== null ? ` · 5m ${volumeWords(avg5mVol)}` : ""}${avg15mVol !== null ? ` · 15m ${volumeWords(avg15mVol)}` : ""}`) : null,
        vBadge && vBadge.rvol !== null ? h("div", { class: `cv-rvol-${relVolTier(vBadge.rvol)}` }, `RVOL ${formatRelVol(vBadge.rvol)}`) : null,
      );
    }
  }

  function paintIndStrip() {
    for (const b of indFlips) b.setAttribute("aria-pressed", String(indShown(b.dataset.ind as Ind)));
    const inDay = isIntra(size);
    const activeBuiltins = INDS.map(([k]) => k).filter((k) => {
      if (!inds.has(k)) return false;
      if ((k === "vwap" || k === "sessions") && !inDay) return false;
      if (k === "volume" && effectiveVolumePlacement() === "off") return false;
      return true;
    });
    const activeQt = qtAddon.listActive();
    const showNewsChip = effectiveSettings().display.newsMarkers || symbolNews.length > 0;
    if (!activeBuiltins.length && !activeQt.length && !showNewsChip) {
      indStrip.hidden = true;
      clear(indStrip);
      indMenu.say("");
      return;
    }
    indStrip.hidden = false;
    const anyVisible = activeBuiltins.some((k) => !hiddenInds.has(k)) || activeQt.some((x) => !x.hidden) || (showNewsChip && !newsHidden);
    const out = activeBuiltins.filter((k) => hiddenInds.has(k)).length + activeQt.filter((x) => x.hidden).length + Number(showNewsChip && newsHidden);
    indMenu.say(out ? `${out} hidden` : "");
    const toggleAllBtn = h(
      "button",
      {
        type: "button",
        class: `mini cv-ind-all${anyVisible ? "" : " on"}`,
        "aria-pressed": String(!anyVisible),
        title: anyVisible ? "Hide all indicators and sub-pane rows (keeps presets)" : "Show all hidden indicators and rows",
        onclick: () => {
          const nextHide = anyVisible;
          for (const k of activeBuiltins) {
            if (nextHide) hiddenInds.add(k);
            else hiddenInds.delete(k);
          }
          saveHiddenInds();
          if (showNewsChip) {
            newsHidden = nextHide;
            save(NEWS_HIDDEN_KEY, newsHidden);
            if (nextHide) openNewsBarIdx = null;
          }
          qtAddon.setAllHidden(nextHide);
          if (chart) build(false);
          else paintIndStrip();
        },
      },
      anyVisible ? "Hide all" : "Show all",
    );

    const builtinChips = activeBuiltins.map((k) => {
      const hidden = hiddenInds.has(k);
      const isRow = SUBPANE_INDS.has(k) && (k !== "volume" || effectiveVolumePlacement() === "separate_pane");
      const dotColor = IND_COLOR[k] ?? (k === "volume" ? palColor("volUp") : "var(--dim)");
      return h(
        "span",
        { class: `cv-ind-chip${isRow ? " is-row" : ""}${hidden ? " is-hidden" : ""}`, "data-ind": k },
        h("span", { class: "cv-ind-dot", style: `background:${dotColor}`, "aria-hidden": "true" }),
        h("span", { class: "cv-ind-name" }, IND_SHORT[k]),
        isRow ? h("span", { class: "cv-ind-row-tag" }, "row") : null,
        h(
          "button",
          {
            type: "button",
            class: "mini cv-ind-eye",
            "aria-pressed": String(hidden),
            "aria-label": `${hidden ? "Show" : "Hide"} ${IND_SHORT[k]}`,
            title: `${hidden ? "Show" : "Hide"} ${IND_SHORT[k]} without removing it from presets`,
            onclick: () => {
              if (hiddenInds.has(k)) hiddenInds.delete(k);
              else hiddenInds.add(k);
              saveHiddenInds();
              if (chart) build(false);
              else paintIndStrip();
            },
          },
          hidden ? "Show" : "Hide",
        ),
      );
    });

    const qtChips = activeQt.map((inst) => {
      const hidden = Boolean(inst.hidden);
      const isRow = !inst.overlay;
      return h(
        "span",
        { class: `cv-ind-chip${isRow ? " is-row" : ""}${hidden ? " is-hidden" : ""}`, "data-qt-uid": inst.uid },
        h("span", { class: "cv-ind-dot", style: "background:var(--cyan)", "aria-hidden": "true" }),
        h("span", { class: "cv-ind-name" }, inst.name),
        isRow ? h("span", { class: "cv-ind-row-tag" }, "row") : null,
        h(
          "button",
          {
            type: "button",
            class: "mini cv-ind-eye",
            "aria-pressed": String(hidden),
            "aria-label": `${hidden ? "Show" : "Hide"} ${inst.name}`,
            title: `${hidden ? "Show" : "Hide"} ${inst.name} without removing its preset settings`,
            onclick: () => qtAddon.toggleHidden(inst.uid),
          },
          hidden ? "Show" : "Hide",
        ),
      );
    });

    const newsChip = showNewsChip
      ? h(
          "span",
          { class: `cv-ind-chip${newsHidden ? " is-hidden" : ""}`, "data-ind": "news" },
          h("span", { class: "cv-ind-dot", style: "background:#f0b90b", "aria-hidden": "true" }),
          h("span", { class: "cv-ind-name" }, "News"),
          h(
            "button",
            {
              type: "button",
              class: "mini cv-ind-eye",
              "aria-pressed": String(newsHidden),
              "aria-label": `${newsHidden ? "Show" : "Hide"} News`,
              title: `${newsHidden ? "Show" : "Hide"} news marker pins without changing presets`,
              onclick: () => {
                newsHidden = !newsHidden;
                save(NEWS_HIDDEN_KEY, newsHidden);
                if (newsHidden) openNewsBarIdx = null;
                paintDisplayLayer();
                paintIndStrip();
              },
            },
            newsHidden ? "Show" : "Hide",
          ),
        )
      : null;

    const more = h("button", { type: "button", class: "mini cv-ind-more", title: "What is on the chart", "aria-expanded": String(indStrip.classList.contains("open")), onclick: () => { more.setAttribute("aria-expanded", String(indStrip.classList.toggle("open"))); paintMarksSoon(); } }, `▾ ${builtinChips.length + qtChips.length + (newsChip ? 1 : 0)}`);
    clear(indStrip, more, toggleAllBtn, ...builtinChips, ...qtChips, newsChip);
  }

  function palColor(kind: "volUp") {
    return paletteOf()[kind];
  }

  function pickRange(r: Range) {
    const was = inSight();
    pendingJzSpanSec = null;
    markJzRange(null);
    choice = { was };
    customTf = null;
    stopBackfillTimer();
    const s = openOf(r);
    return s ? pick(r, s) : Promise.resolve();
  }

  function pickSize(s: Size) {
    pendingJzSpanSec = null;
    markJzRange(null);
    customTf = null;
    stopBackfillTimer();
    if (s !== drawn.size) stopRecording();
    return pick(range, s);
  }

  function pickQuickTf(tf: string, keepJzRange = false) {
    if (!keepJzRange) {
      pendingJzSpanSec = null;
      markJzRange(null);
    }
    if (isSecondTf(tf)) return pickCustomTf(tf);
    if ((sizesOf(range) as string[]).includes(tf)) {
      customTf = null;
      stopBackfillTimer();
      return pick(range, tf as Size);
    }
    if (!keepJzRange && baseIn(range, tf)) return pickCustomTf(tf);
    const candRanges = rangesFor(tf);
    const targetRange = candRanges.find((r) => (sizesOf(r) as string[]).includes(tf));
    if (targetRange) {
      customTf = null;
      stopBackfillTimer();
      return pick(targetRange, tf as Size);
    }
    const madeRange = candRanges.find((r) => baseIn(r, tf));
    if (madeRange) {
      customTf = tf;
      stopBackfillTimer();
      return pick(madeRange, baseIn(madeRange, tf)!);
    }
    return pickCustomTf(tf);
  }

  async function pickCustomTf(raw: string) {
    const typed = parseCustomTf(raw);
    // 60m is 1 hour, by its own name.
    const parsed = typed && parseCustomTf(HOURS.find((s) => SIZE_SECS[s as IntraSize] === typed.seconds) ?? typed.label);
    if (!parsed) return;
    if ((sizesOf(range) as string[]).includes(parsed.label)) {
      customTf = null;
      stopBackfillTimer();
      return pickSize(parsed.label as Size);
    }
    if (!isSecondTf(parsed.label)) stopBackfillTimer();
    const own = baseSizeForCustomTf(parsed.label) as Size;
    const prefRanges = isSecondTf(parsed.label)
      ? (["1D", "5D", ...RANGES] as Range[])
      : (["1M", "5D", "1Y", ...RANGES] as Range[]);
    const targetRange = baseIn(range, parsed.label) || sizesOf(range).includes(own)
      ? range
      : (prefRanges.find((r) => sizesOf(r).includes(own)) ?? prefRanges.find((r) => baseIn(r, parsed.label)) ?? range);
    const base = baseIn(targetRange, parsed.label) ?? own;
    customTf = base === parsed.label ? null : parsed.label;
    const mineSym = token;
    await pick(targetRange, base);
    if (gone() || mineSym !== token || customTf !== parsed.label || !isSecondTf(parsed.label)) return;
    await loadSecondBackfill(mineSym);
  }

  function pickType(t: ChartType) {
    type = t;
    save(TYPE_KEY, t);
    paintType();
    build(false);
    told();
  }

  function toggle(k: Ind) {
    if (inds.has(k)) inds.delete(k);
    else {
      inds.add(k);
      if (hiddenInds.delete(k)) saveHiddenInds();
    }
    if (k === "volume" && overrides?.display?.volumePlacement !== undefined) {
      const nextDisp = { ...overrides.display };
      if (!inds.has("volume")) {
        nextDisp.volumePlacement = "off";
      } else if (nextDisp.volumePlacement === "off") {
        const gVol = getGlobalChartSettings().display.volumePlacement;
        if (gVol !== "off") delete nextDisp.volumePlacement;
        else nextDisp.volumePlacement = "separate_pane";
      }
      const nextOv: PartialChartSettings = { ...overrides };
      if (Object.keys(nextDisp).length > 0) nextOv.display = nextDisp;
      else delete nextOv.display;
      overrides = isEmptyPartialSettings(nextOv) ? undefined : nextOv;
    }
    if (k === "sessions" && overrides?.appearance !== undefined) {
      const nextApp = { ...overrides.appearance };
      if (!inds.has("sessions")) {
        delete nextApp.preMarketShading;
        delete nextApp.afterHoursShading;
        delete nextApp.overnightShading;
        const gApp = getGlobalChartSettings().appearance;
        if (gApp.preMarketShading) nextApp.preMarketShading = false;
        if (gApp.afterHoursShading) nextApp.afterHoursShading = false;
        if (gApp.overnightShading) nextApp.overnightShading = false;
      } else if (nextApp.preMarketShading === false || nextApp.afterHoursShading === false || nextApp.overnightShading === false) {
        delete nextApp.preMarketShading;
        delete nextApp.afterHoursShading;
        delete nextApp.overnightShading;
      }
      const nextOv: PartialChartSettings = { ...overrides };
      if (Object.keys(nextApp).length > 0) nextOv.appearance = nextApp;
      else delete nextOv.appearance;
      overrides = isEmptyPartialSettings(nextOv) ? undefined : nextOv;
    }
    inds = new Set(INDS.map(([i]) => i).filter((i) => inds.has(i)));
    save(IND_KEY, [...inds]);
    build(false);
    told();
  }

  function setPaused(on: boolean) {
    if (disposed || paused === on) return;
    paused = on;
    if (on) {
      stopTimer();
      stopPriorTimer();
      stopQuotes();
      stopCountdownTimer();
      stopPassiveRefresh();
      stopRetry();
      if (statusTimer !== null) {
        clearInterval(statusTimer);
        statusTimer = null;
      }
      if (freshTimer !== null) {
        clearTimeout(freshTimer);
        freshTimer = null;
      }
      return;
    }
    if (statusTimer === null) statusTimer = setInterval(() => void restatus(), STATUS_MS);
    if ((fallen?.url || waiting !== null) && retryTimer === null) retryTimer = setInterval(() => void retry(), RETRY_MS);
    if (chart) {
      setTimer();
      drawPrior();
      onVisible();
      void tick();
    }
  }

  function dispose() {
    stopRecording();
    disposed = true;
    if (activeChart === viewHandle) activeChart = null;
    savedPaneRatios = [];
    savedPaneHeightsPx = [];
    mktBadge.dispose();
    halt.dispose();
    haltLines.dispose();
    qtAddon.dispose();
    mmBox.stop();
    staticQuote = null;
    stopCountdownTimer();
    stopPassiveRefresh();
    dialogHandle?.close();
    dialogHandle = null;
    unsubGlobalSettings();
    unsubSr();
    token++;
    pickToken++;
    unmount();
    clearInterval(leave);
    if (statusTimer !== null) clearInterval(statusTimer);
    statusTimer = null;
    if (freshTimer !== null) clearTimeout(freshTimer);
    freshTimer = null;
    stopRetry();
    resetFlip();
    waiting = null;
    heldShow = null;
    stopHold();
    clearFirst();
    if (typeof window !== "undefined") {
      window.removeEventListener("pointerup", letGo);
      window.removeEventListener("pointercancel", letGo);
      window.removeEventListener("blur", letGo);
      window.removeEventListener("keydown", onDragEsc, true);
      window.removeEventListener(BROKER_EVENT, onBrokerChanged);
      window.removeEventListener(TONE_EVENT, onToneChanged);
    }
    resized?.disconnect();
    overSized?.disconnect();
    footSized?.disconnect();
    if (footFrame) cancelAnimationFrame(footFrame);
    if (marksFrame && typeof cancelAnimationFrame !== "undefined") cancelAnimationFrame(marksFrame);
    if (typeof document !== "undefined") {
      document.removeEventListener("click", onDoc);
      document.removeEventListener("keydown", onNewsEsc);
      document.removeEventListener("visibilitychange", onVisible);
    }
    seen?.disconnect();
    sharers.delete(me);
    for (const [k, v] of shared) {
      if (v.by === me) shared.delete(k);
    }
  }

  box.addEventListener("wheel", paintMarksSoon, { passive: true });
  box.addEventListener("pointerup", paintMarksSoon);
  const twoTap = () =>
    (size === "1D" || isIntra(size)) &&
    !!chart &&
    ["Line", "Box", "Ray", "Extended line", "Parallel channel", "Fib retracement", "Ruler", "Long position", "Short position"].includes(
      toolsNow()?.tool ?? "",
    );
  box.addEventListener(
    "pointerdown",
    (e) => {
      pressed = true;
      downAt = twoTap() ? { x: e.clientX, y: e.clientY } : null;
    },
    { capture: true },
  );
  box.addEventListener(
    "pointerup",
    (e) => {
      const d = downAt;
      downAt = null;
      const tap = !!d && twoTap() && Math.hypot(e.clientX - d.x, e.clientY - d.y) < TAP_PX;
      if (tap && firstTap === null) firstTap = setTimeout(firstOver, HOLD_MS);
      else clearFirst();
    },
    { capture: true },
  );
  function clearFirst() {
    if (firstTap !== null) clearTimeout(firstTap);
    firstTap = null;
  }
  function stopHold() {
    if (holdTimer !== null) clearTimeout(holdTimer);
    holdTimer = null;
  }
  function goHeld() {
    const go = heldShow;
    heldShow = null;
    stopHold();
    go?.();
  }
  function letGo() {
    pressed = false;
    if (firstTap === null) goHeld();
  }
  function firstOver() {
    firstTap = null;
    if (!pressed && heldShow) {
      heldNote = FIRST_POINT_WORDS;
      goHeld();
    }
  }
  function holdOver() {
    holdTimer = null;
    if (!heldShow) return;
    heldNote = firstTap !== null ? FIRST_POINT_WORDS : dragging === null && pressed ? HELD_WORDS : null;
    pressed = false;
    clearFirst();
    goHeld();
  }
  window.addEventListener("pointerup", letGo);
  window.addEventListener("pointercancel", letGo);
  window.addEventListener("blur", letGo);
  // Before any other Esc: during a drag it means the drag.
  window.addEventListener("keydown", onDragEsc, true);
  box.addEventListener("pointermove", (e) => e.buttons && paintMarksSoon());
  /** Every drawing tool in sight without scrolling: a second column beside a short chart, and only the first few with "more" beside a very short one. */
  const fitTools = () => {
    draw.tools.classList.remove("few");
    let cols = 0;
    do draw.tools.style.setProperty("--tool-cols", String(++cols));
    while (cols < 3 && draw.tools.scrollHeight > draw.tools.clientHeight + 1);
    draw.tools.classList.toggle("few", cols > 2);
  };
  // The foot's buttons keep to one line. Aside go, in this order: the word on hidden studies, some of the room between them, the sizes not shown, and the letters get smaller.
  const FOOT_STEPS = ["cv-foot-word", "cv-foot-near", "cv-few", "cv-foot-small"];
  const inOneLine = (row: HTMLElement) => {
    const seen = [...row.children].map((c) => c.getBoundingClientRect()).filter((b) => b.width > 0 && b.height > 0);
    return Math.max(...seen.map((b) => b.top)) < Math.min(...seen.map((b) => b.bottom)) || seen.length < 2;
  };
  const fitFoot = () => {
    if (opts.tile || !box.clientWidth || el.closest(".phone-app")) return;
    const few = box.clientWidth < 600;
    const step = (n: number) => FOOT_STEPS.forEach((c, i) => el.classList.toggle(c, i < n || (c === "cv-few" && few)));
    const foot = menus.parentElement!;
    // The source's name joins them when the word alone makes the room for it.
    for (const n of [0, 1]) {
      step(n);
      if (inOneLine(foot) && inOneLine(menus)) return;
    }
    for (let n = 0; n <= FOOT_STEPS.length; n++) {
      step(n);
      if (inOneLine(menus)) return;
    }
  };
  let footFrame = 0;
  const fitFootSoon = () => {
    if (!footFrame) footFrame = requestAnimationFrame(() => ((footFrame = 0), fitFoot()));
  };
  let sized = false;
  const onChartBoxResized = () => {
    if (!sized && box.clientWidth > 0) {
      sized = true;
      // Drawn before it had a size: now it is known how many candles there is room for.
      if (chart && shown.length) build(true);
      keepFullChart(el);
    }
    paintMarksSoon();
    // The phone has its tools in a row that slides, and the readout above the chart.
    if (!el.closest(".phone-app")) {
      fitTools();
      const [narrow, short] = [box.clientWidth < 460, box.clientHeight < 260];
      if (small !== (narrow || short)) {
        small = !small;
        halt.update();
      }
      el.classList.toggle("cv-small", small);
      el.classList.toggle("cv-short", short);
      el.classList.toggle("cv-narrow", narrow);
      el.classList.toggle("cv-mid", box.clientWidth < 760);
      placePrior(box.clientWidth >= PRIOR_ROOM_PX);
      fitFoot();
      placeDrawer();
    }
    if (chart) balanceChartPanes(chart as any, { savedRatios: savedPaneRatios, fallbackHeightsPx: savedPaneHeightsPx, onlyIfViolated: true });
  };
  const resized = typeof ResizeObserver !== "undefined" ? new ResizeObserver(onChartBoxResized) : null;
  resized?.observe(box);
  resized?.observe(halt.el);
  const overSized = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => hover === null && paintMarksSoon()) : null;
  overSized?.observe(over);
  // Its words change too: another span, a study more, what is odd about the source.
  const footSized = typeof ResizeObserver !== "undefined" ? new ResizeObserver(fitFootSoon) : null;
  if (!opts.tile) for (const x of [menus, countEl]) footSized?.observe(x);

  enable(false);
  viewHandle = {
    menus,
    el,
    notes,
    more: { btn: moreMenu.btn, beside, keep: keepCol, say: sayMore },
    show,
    dispose,
    setPaused,
    source: () => source,
    state,
    kept,
    effectiveSettings,
    overrides: () => (overrides && !isEmptyPartialSettings(overrides) ? (JSON.parse(JSON.stringify(overrides)) as PartialChartSettings) : undefined),
    setOverrides,
    setPassiveDesk: (d: unknown) => {
      passiveDesk = d;
      passiveDeskFromParent = true;
      paintMarks();
    },
    setPassiveOptionBook: (ob: unknown) => {
      passiveOptBook = ob;
      passiveOptBookFromParent = true;
      paintMarks();
    },
    setStaticQuote: (q: unknown) => {
      staticQuote = q;
      const rawSrc = (q as { source?: string } | null)?.source;
      const qSrc = typeof rawSrc === "string" && rawSrc ? (rawSrc as Source) : source;
      const now = freshNowMs();
      recordQuote(q, qSrc);
      noteQuoteAt(qSrc, q, now);
      syncAxisReferenceLines();
    },
    setMarks,
    onPricePick: (fn) => {
      pricePick = fn;
      box.classList.toggle("pick-price", fn !== null);
      paintMarks();
    },
    onMarkDrag: (fn) => {
      markDrag = fn;
      if (!fn && !dragHeld?.own) dragging = null;
    },
    onMarkDragEdge: (fn) => {
      dragEdge = fn;
    },
    endDrag: () => (dragHeld?.own ? cutDrag("redraw") : endDrag()),
    markLayer,
    onMarkCancel: (fn) => {
      markCancel = fn;
    },
    lastPrice,
    onPrice: (fn) => (priceHeard = fn),
    restDrawing: () => undraw?.rest(),
    onDrawingTool: (fn) => (toolHeard = fn),
    onLate: (fn) => {
      lateHeard = fn;
      fn?.(lateTold);
    },
    zoom(factor: number) {
      if (!chart || !shown.length) return;
      const ts = chart.timeScale();
      const lr = ts.getVisibleLogicalRange();
      const from = lr?.from ?? Math.max(-0.5, shown.length - 60);
      const to = lr?.to ?? shown.length - 0.5;
      const span = Math.max(5, to - from);
      const clampedFactor = Math.max(0.2, Math.min(3, factor));
      const nextSpan = Math.max(5, Math.min(Math.max(shown.length, fits()) + 50, span * clampedFactor));
      // Room to the right of the last candle shrinks with the rest: the zoom holds on to the candle, not to the empty edge.
      const at = Math.min(to, shown.length - 0.5);
      const right = ((to - at) * nextSpan) / span;
      ts.setVisibleLogicalRange({ from: at + right - nextSpan, to: at + right });
    },
    pan(deltaBars: number) {
      if (!chart || !shown.length) return;
      const ts = chart.timeScale();
      const lr = ts.getVisibleLogicalRange();
      if (!lr) return;
      ts.setVisibleLogicalRange({ from: lr.from + deltaBars, to: lr.to + deltaBars });
    },
    fit() {
      showRange();
    },
    stepTimeframe(delta: -1 | 1) {
      const order: Size[] = ["1m", "5m", "15m", "30m", "1h", "1D", "1W", "1M"];
      const posIdx = order.indexOf(sizeNow());
      if (posIdx < 0) return;
      for (let i = posIdx + delta; i >= 0 && i < order.length; i += delta) {
        const cand = order[i];
        if (baseIn(range, cand)) {
          void pickQuickTf(cand);
          return;
        }
        const altRange = RANGES.find((r) => sizesOf(r).includes(cand));
        if (altRange) {
          customTf = null;
          void pick(altRange, cand);
          return;
        }
      }
    },
    toggleExt,
    symbol: () => symbol,
    recorder: { toggle: toggleRecording, on: () => recording, hear: (fn) => void (hearRecording = fn), said: recordingSaid },
    setSuppressStaticQuasiLines: (on: boolean) => qtAddon.setSuppressQuasiLines?.(on),
  };
  if (!opts.unseen) activeChart = viewHandle;
  return viewHandle;
}

export function barsWords(err: string | null): string {
  if (!err) return "No bars: IBKR sent none for this symbol.";
  if (err.includes("162") && err.toLowerCase().includes("different ip"))
    return "No bars: IBKR is giving this account's market data to another session (TWS or the IBKR app, logged in from another place). Log that session out, then reload the chart.";
  if (err.includes("10197")) return "No bars: another IBKR login is using this account's market data. Log it out, then reload the chart.";
  return `No bars: ${err}`;
}
