import { createChart, CandlestickSeries, HistogramSeries, LineSeries, ColorType, type UTCTimestamp, type Time } from "lightweight-charts";
import { TONE_EVENT, toneChartBg } from "./theme";
import { CHART_COLORS, INDS, IND_COLOR } from "./chart";
import { bollinger, ema, macd, rsi, sma } from "./chartdata";
import { centsMoney } from "./fmt";

export interface Candle {
  t: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume?: number | null;
  page?: boolean;
  gap?: boolean;
}

export const K_INDS = INDS.filter(([k]) => k !== "vwap" && k !== "sessions");
export const K_IND_HELP =
  "Volume: contracts traded in each bar, from Kalshi's candles (the live range has none). " +
  "EMA and MA: averages of the YES price over that many bars. Bollinger: the 20-bar average with 2 standard deviations either side. " +
  "RSI 14 and MACD (12, 26, 9) sit in their own panes. Greyed: too few bars, or no volume from Kalshi. " +
  "No VWAP or session shading: Kalshi trades around the clock. Volume on to start (a default).";
const IND_KEY = "kalshi.ind";
const IND_NEED: Record<string, number> = { ema9: 9, ema20: 20, ema200: 200, ma20: 20, ma50: 50, ma200: 200, bb: 20, rsi: 15, macd: 35 };
export function keptInds(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(IND_KEY) ?? "null");
    if (Array.isArray(v)) return v.filter((k) => K_INDS.some(([x]) => x === k));
  } catch {
  }
  return ["volume"];
}
export function keepInds(on: string[]) {
  try {
    localStorage.setItem(IND_KEY, JSON.stringify(on));
  } catch {
  }
}
const COINS: [string, string][] = [
  ["KXBTC", "BRTI"],
  ["KXETH", "ETHUSD_RTI"],
  ["KXSOL", "SOLUSD_RTI"],
  ["KXXRP", "XRPUSD_RTI"],
];
export const coinIndex = (ticker: string): string | null => COINS.find(([p]) => ticker.toUpperCase().startsWith(p))?.[1] ?? null;

/// The index a market settles on: its ticker's coin, and only when Kalshi's rules for it
/// name that index by its code or name CF Benchmarks (a builder default).
export function coinOf(m: { ticker?: unknown; rules?: unknown } | null | undefined): string | null {
  const id = coinIndex(String(m?.ticker ?? ""));
  if (!id) return null;
  const rules = Array.isArray(m?.rules) ? m.rules.map(String).join(" ") : "";
  const byCode = new RegExp(`(^|[^A-Za-z0-9_])${id}($|[^A-Za-z0-9_])`).test(rules);
  return byCode || /CF\s*Benchmarks/i.test(rules) ? id : null;
}

// Builder default: two heard coin values further apart than this are not joined.
export const COIN_GAP_S = 10;
export function coinLine(pts: Candle[]): Candle[] {
  const out: Candle[] = [];
  for (const p of pts) {
    const last = out[out.length - 1];
    if (last && p.t - last.t > COIN_GAP_S) out.push({ t: last.t + 1, open: NaN, high: NaN, low: NaN, close: NaN, gap: true });
    out.push(p);
  }
  return out;
}

/** Aggregate 1-second coin index points into OHLC candlesticks of `stepSecs` width. */
export function coinCandles(pts: Candle[], stepSecs: number): Candle[] {
  const step = Math.max(1, Math.floor(stepSecs));
  const out: Candle[] = [];
  for (const p of pts) {
    const v = p.close;
    if (!Number.isFinite(p.t) || !Number.isFinite(v)) continue;
    const bucket = Math.floor(p.t / step) * step + step;
    const last = out[out.length - 1];
    if (last && last.t === bucket) {
      last.high = Math.max(last.high, v);
      last.low = Math.min(last.low, v);
      last.close = v;
    } else {
      out.push({ t: bucket, open: v, high: v, low: v, close: v });
    }
  }
  return out;
}

/** Prepend blank whitespace timestamps so a zoomed coin window shows its true time span even before enough ticks arrive. */
export function padCoinWindow(bars: Candle[], windowSecs: number, stepSecs: number): Candle[] {
  if (!bars.length || windowSecs <= 0) return bars;
  const end = bars[bars.length - 1].t;
  const wantStart = end - windowSecs;
  const first = bars[0].t;
  const stride = Math.max(1, stepSecs, Math.ceil(windowSecs / 240));
  if (first <= wantStart + stride) return bars;
  const pad: Candle[] = [];
  for (let t = wantStart; t < first; t += stride) {
    pad.push({ t, open: NaN, high: NaN, low: NaN, close: NaN, gap: true });
  }
  return [...pad, ...bars];
}

export interface Strike {
  price: number;
  title: string;
  color?: string;
  width?: 1 | 2;
  style?: number;
}
const TARGET_PRICE_RE = /\b(?:target\s+price|price\s+to\s+beat|at\s+or\s+above|above|below|reference)\s*:?\s*\$?([0-9][0-9,]*(?:\.[0-9]+)?)/i;
export function strikesOf(m: { floor_strike?: unknown; cap_strike?: unknown; outcome?: unknown; yes_pays?: unknown; name?: unknown } | null | undefined): Strike[] {
  const f = typeof m?.floor_strike === "number" ? m.floor_strike : null;
  const c = typeof m?.cap_strike === "number" ? m.cap_strike : null;
  if (f !== null && c !== null) return [{ price: f, title: "floor" }, { price: c, title: "cap" }];
  if (f !== null) return [{ price: f, title: "strike" }];
  if (c !== null) return [{ price: c, title: "strike" }];
  for (const raw of [m?.outcome, m?.yes_pays, m?.name]) {
    if (typeof raw !== "string" || !raw) continue;
    const match = raw.match(TARGET_PRICE_RE);
    if (!match) continue;
    const val = Number(match[1].replace(/,/g, ""));
    // Skip binary $1 / $1.00 payout strings accidentally matched after a phrase.
    if (!Number.isFinite(val) || val <= 0 || val === 1) continue;
    return [{ price: val, title: "target" }];
  }
  return [];
}

export const coinMoney = (v: number) => `$${v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;

export function coinPush(pts: Candle[], atSecs: number, v: number): Candle | null {
  const last = pts[pts.length - 1];
  if (!Number.isFinite(atSecs) || !Number.isFinite(v) || (last && atSecs < last.t)) return null;
  const c = { t: atSecs, open: v, high: v, low: v, close: v };
  if (last && last.t === atSecs) pts[pts.length - 1] = c;
  else pts.push(c);
  if (pts.length > LIVE_KEEP) pts.splice(0, pts.length - LIVE_KEEP);
  return c;
}

export function indUsable(k: string, candles: Candle[] | null): boolean {
  const cs = candles ?? [];
  if (k === "volume") return cs.some((c) => typeof c.volume === "number");
  return cs.length >= (IND_NEED[k] ?? 1);
}

export const FORMING_COLOR = CHART_COLORS.text;

export const RANGES = ["live", "15m", "1h", "4h", "1d", "1w", "1m"] as const;
export type Range = (typeof RANGES)[number];
const SPAN: Record<Range, number> = { live: 0, "15m": 900, "1h": 3600, "4h": 4 * 3600, "1d": 86400, "1w": 7 * 86400, "1m": 30 * 86400 };
export const RANGE_WORDS: Record<Range, string> = { live: "past 30 minutes", "15m": "past 15 minutes", "1h": "past hour", "4h": "past 4 hours", "1d": "past day", "1w": "past week", "1m": "past month" };

export type Size = "1m" | "5m" | "15m" | "30m" | "1h" | "4h" | "1d" | "1w";
export const SIZES: Record<Range, Size[]> = {
  live: [],
  "15m": ["1m", "5m"],
  "1h": ["1m", "5m", "15m"],
  "4h": ["1m", "5m", "15m", "30m"],
  "1d": ["1m", "5m", "15m", "30m", "1h", "4h"],
  "1w": ["1h", "4h", "1d"],
  "1m": ["1d", "1w"],
};
const FIRST_SIZE: Record<Range, Size | null> = { live: null, "15m": "1m", "1h": "5m", "4h": "5m", "1d": "15m", "1w": "1h", "1m": "1d" };
export const SIZE_WORDS: Record<Size, string> = { "1m": "1 min", "5m": "5 min", "15m": "15 min", "30m": "30 min", "1h": "1 hr", "4h": "4 hr", "1d": "1 day", "1w": "1 wk" };
const SIZE_SECS: Record<Size, number> = { "1m": 60, "5m": 300, "15m": 900, "30m": 1800, "1h": 3600, "4h": 14400, "1d": 86400, "1w": 7 * 86400 };

const chosen = new Map<Range, Size>();
const sizeKey = (r: Range) => `kalshi.size.${r}`;
export function keptSize(r: Range): Size | null {
  const ok = (s: unknown): s is Size => SIZES[r].includes(s as Size);
  const mem = chosen.get(r);
  if (ok(mem)) return mem;
  try {
    const s = localStorage.getItem(sizeKey(r));
    if (ok(s)) return s;
  } catch {
  }
  return FIRST_SIZE[r];
}
export function keepSize(r: Range, s: Size) {
  chosen.set(r, s);
  try {
    localStorage.setItem(sizeKey(r), s);
  } catch {
  }
}
export const forgetSizes = () => chosen.clear();

const NYF = new Intl.DateTimeFormat("en-US", { timeZone: "America/New_York", hourCycle: "h23", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric" });
function nyOffset(at: number): number {
  const p: Record<string, number> = {};
  for (const x of NYF.formatToParts(new Date(at * 1000))) p[x.type] = Number(x.value);
  return Date.UTC(p.year, p.month - 1, p.day, p.hour % 24, p.minute, p.second) / 1000 - at;
}
function nyInstant(wall: number): number {
  let at = wall - nyOffset(wall);
  for (let i = 0; i < 2; i++) at = wall - nyOffset(at);
  return at;
}

export function periodEnd(at: number, size: Size): number {
  const s = at - 1;
  const p = SIZE_SECS[size];
  if (p <= 3600) return Math.floor(s / p) * p + p;
  const wall = s + nyOffset(s);
  const day = Math.floor(wall / 86400);
  const end = size === "4h" ? Math.floor(wall / p) * p + p : size === "1d" ? (day + 1) * 86400 : (day - ((day + 3) % 7) + 7) * 86400;
  return nyInstant(end);
}

export function bigCandles(candles: Candle[], size: Size): Candle[] {
  const out: Candle[] = [];
  for (const c of candles) {
    const t = periodEnd(c.t, size);
    const last = out[out.length - 1];
    if (last && last.t === t) {
      last.high = Math.max(last.high, c.high);
      last.low = Math.min(last.low, c.low);
      last.close = c.close;
      if (typeof c.volume === "number") last.volume = (last.volume ?? 0) + c.volume;
    } else out.push({ t, open: c.open, high: c.high, low: c.low, close: c.close, ...(typeof c.volume === "number" ? { volume: c.volume } : {}) });
  }
  return out;
}

export function foldLive(bars: Candle[], size: Size, at: number, v: number): Candle | null {
  const last = bars[bars.length - 1];
  if (!last) return null;
  const t = periodEnd(at, size);
  if (t < last.t) return null;
  if (t === last.t) {
    last.high = Math.max(last.high, v);
    last.low = Math.min(last.low, v);
    last.close = v;
    last.page = true;
    return last;
  }
  const c = { t, open: v, high: v, low: v, close: v, page: true };
  bars.push(c);
  return c;
}

export function formingFrom(candles: Candle[] | null, bars: Candle[] | null): number | null {
  if (!candles?.length || !bars?.some((b) => b.page)) return null;
  return candles[candles.length - 1].t;
}

export function chartBars(candles: Candle[], size: Size, live: Candle[]): Candle[] {
  const bars = bigCandles(candles, size);
  const after = candles.length ? candles[candles.length - 1].t : Infinity;
  for (const p of live) if (p.t > after) foldLive(bars, size, p.t, p.close);
  return bars;
}

export function rangesFor(openTs: number | null | undefined, nowSecs: number): Range[] {
  if (typeof openTs !== "number") return [...RANGES];
  const age = nowSecs - openTs;
  return RANGES.filter((_, i) => i < 2 || age > SPAN[RANGES[i - 1]]);
}

export function worstCents(action: string, limit: number, slip: number | null): number {
  const s = slip ?? 0;
  return action === "buy" ? Math.min(limit + s, 99) : Math.max(limit - s, 1);
}

export interface Costs {
  cost: number;
  most: number;
  pays: number;
}

export function costs(count: number, limit: number, slip: number | null): Costs {
  const p = worstCents("buy", limit, slip);
  return { cost: count * p, most: count * p, pays: count * 100 };
}

export function costLine(action: string, side: string, count: number | null, limit: number | null, slip: number | null): string {
  if (!count || !limit || Number.isNaN(count) || Number.isNaN(limit) || Number.isNaN(slip as number) || limit > 99) return "";
  if (action !== "buy") return `Sells for at least ${centsMoney(count * worstCents("sell", limit, slip))} if it fills · before fees`;
  const c = costs(count, limit, slip);
  return `Cost up to ${centsMoney(c.cost)} · most you can lose ${centsMoney(c.most)} · pays ${centsMoney(c.pays)} if ${side.toUpperCase()} · before fees`;
}

export function bigPrice(m: { last?: unknown; yes_bid?: unknown; yes_ask?: unknown }): { value: number; basis: string } | null {
  if (typeof m.last === "number") return { value: m.last, basis: "last trade" };
  if (typeof m.yes_bid === "number" && typeof m.yes_ask === "number") return { value: (m.yes_bid + m.yes_ask) / 2, basis: "mid" };
  return null;
}

export function change(candles: Candle[], now: number | null | undefined): number | null {
  if (!candles.length || typeof now !== "number") return null;
  return now - candles[0].close;
}

export function changeWords(range: Range, candles: Candle[], nowSecs: number): string {
  if (!candles.length) return RANGE_WORDS[range];
  const span = range === "live" ? LIVE_SPAN : SPAN[range];
  const late = candles[0].t - (nowSecs - span);
  return late > (range === "live" ? 120 : span / 10) ? `since ${ny(candles[0].t as Time, true)}` : RANGE_WORDS[range];
}

export const LIVE_CAP = 3600;
export function livePush(buf: Candle[], atMs: number, v: number) {
  const t = Math.floor(atMs / 1000);
  const last = buf[buf.length - 1];
  if (last && t <= last.t) {
    if (t === last.t) {
      last.close = v;
      last.high = Math.max(last.high, v);
      last.low = Math.min(last.low, v);
    }
    return;
  }
  buf.push({ t, open: last?.close ?? v, high: Math.max(v, last?.close ?? v), low: Math.min(v, last?.close ?? v), close: v });
  if (buf.length > LIVE_CAP) buf.splice(0, buf.length - LIVE_CAP);
}

export const LIVE_SPAN = 1800;
export function liveSeed(candles: Candle[], nowSecs: number): Candle[] {
  const i = candles.findIndex((c) => c.t > nowSecs - LIVE_SPAN);
  return i < 0 ? candles.slice(-1) : candles.slice(Math.max(0, i - 1));
}

export function liveBars(seed: Candle[], buf: Candle[], candles: boolean): Candle[] {
  const after = seed.length ? seed[seed.length - 1].t : -Infinity;
  const pts = buf.filter((p) => p.t > after);
  if (!candles) return [...seed, ...pts].slice(-LIVE_CAP).map((c) => ({ ...c }));
  const bars = bigCandles(seed, "1m");
  for (const p of pts) liveStep(bars, true, p);
  return bars.slice(-LIVE_CAP);
}

export const LIVE_KEEP = 3000;
export function liveTrim(bars: Candle[]): boolean {
  if (bars.length <= LIVE_CAP) return false;
  bars.splice(0, bars.length - LIVE_KEEP);
  return true;
}

export function liveStep(bars: Candle[], candles: boolean, p: Candle): Candle | null {
  const last = bars[bars.length - 1];
  if (!candles) {
    if (last && p.t < last.t) return null;
    if (last && p.t === last.t) return Object.assign(last, p);
    bars.push({ ...p });
    return bars[bars.length - 1];
  }
  if (!last) {
    const c = { t: periodEnd(p.t, "1m"), open: p.close, high: p.close, low: p.close, close: p.close };
    bars.push(c);
    return c;
  }
  const c = foldLive(bars, "1m", p.t, p.close);
  if (c) delete c.page;
  return c;
}

export function nyDay(iso: unknown): string {
  if (typeof iso !== "string" || !iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d
    .toLocaleString("en-US", { timeZone: "America/New_York", weekday: "short", hour: "numeric", minute: "2-digit" })
    .replace(" AM", " am")
    .replace(" PM", " pm");
}

export function nyClose(iso: unknown, nowMs = Date.now()): string {
  if (typeof iso !== "string" || !iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const year = (x: Date) => x.toLocaleString("en-US", { timeZone: "America/New_York", year: "numeric" });
  const soon = d.getTime() >= nowMs && d.getTime() - nowMs < 6 * 86400_000;
  return d
    .toLocaleString("en-US", {
      timeZone: "America/New_York",
      ...(soon ? { weekday: "short" } : { month: "short", day: "numeric" }),
      ...(year(d) !== year(new Date(nowMs)) ? { year: "numeric" } : {}),
      hour: "numeric",
      minute: "2-digit",
    })
    .replace(" AM", " am")
    .replace(" PM", " pm");
}

const ny = (t: Time, withDay: boolean) =>
  new Date(Number(t) * 1000)
    .toLocaleString("en-US", { timeZone: "America/New_York", ...(withDay ? { month: "short", day: "numeric" } : {}), hour: "numeric", minute: "2-digit" })
    .replace(" AM", " am")
    .replace(" PM", " pm");

const nyDate = (t: Time) => new Date(Number(t) * 1000).toLocaleString("en-US", { timeZone: "America/New_York", month: "short", day: "numeric" });

export interface KChart {
  push: (c: Candle) => void;
  set: (cs: Candle[]) => void;
  dispose: () => void;
}

type Studies = { set: (xs: Candle[]) => void };
function studies(c: ReturnType<typeof createChart>, inds: string[], candles: Candle[]): Studies {
  const time = (t: number) => t as UTCTimestamp;
  const quiet = { priceLineVisible: false, lastValueVisible: false, lineWidth: 1 as const };
  const fills: ((xs: Candle[]) => void)[] = [];
  const line = (color: string, pane: number, pick: (closes: number[]) => (number | null)[]) => {
    const s = c.addSeries(LineSeries, { ...quiet, color }, pane);
    fills.push((xs) => {
      const vs = pick(xs.map((x) => x.close));
      s.setData(xs.map((x, i) => (vs[i] === null || vs[i] === undefined ? { time: time(x.t) } : { time: time(x.t), value: vs[i] as number })));
    });
  };
  const on = inds.filter((k) => indUsable(k, candles));
  if (on.includes("volume")) {
    const s = c.addSeries(HistogramSeries, { priceScaleId: "vol", priceLineVisible: false, lastValueVisible: false, priceFormat: { type: "volume" } });
    c.priceScale?.("vol")?.applyOptions?.({ scaleMargins: { top: 0.8, bottom: 0 } });
    fills.push((xs) =>
      s.setData(xs.map((x) => (typeof x.volume === "number" ? { time: time(x.t), value: x.volume, color: x.close >= x.open ? CHART_COLORS.up : CHART_COLORS.down } : { time: time(x.t) }))),
    );
  }
  const avg: Record<string, [(cs: number[], n: number) => (number | null)[], number]> = { ema9: [ema, 9], ema20: [ema, 20], ema200: [ema, 200], ma20: [sma, 20], ma50: [sma, 50], ma200: [sma, 200] };
  for (const k of on) if (avg[k]) line(IND_COLOR[k], 0, (cs) => avg[k][0](cs, avg[k][1]));
  if (on.includes("bb")) {
    line(IND_COLOR.bb, 0, (cs) => bollinger(cs).upper);
    line(IND_COLOR.bb, 0, (cs) => bollinger(cs).lower);
  }
  let pane = 1;
  if (on.includes("rsi")) line(IND_COLOR.rsi, pane++, (cs) => rsi(cs, 14));
  if (on.includes("macd")) {
    line(IND_COLOR.macd, pane, (cs) => macd(cs).macd);
    line(IND_COLOR.signal, pane, (cs) => macd(cs).signal);
  }
  return { set: (xs) => fills.forEach((f) => f(xs)) };
}

function kChartPalette() {
  const cssVar = (name: string, fallback: string) => {
    try {
      const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
      return v || fallback;
    } catch {
      return fallback;
    }
  };
  return {
    bg: toneChartBg(),
    text: cssVar("--dim", CHART_COLORS.text),
    grid: cssVar("--stripe", CHART_COLORS.grid),
    border: cssVar("--line", CHART_COLORS.border),
    up: cssVar("--green", CHART_COLORS.up),
    down: cssVar("--red", CHART_COLORS.down),
  };
}

export function mountKChart(box: HTMLElement, candles: Candle[], candlesOn: boolean, fmt: (v: number) => string, follow = 0, inds: string[] = [], strikes: Strike[] = []): KChart {
  const pal = kChartPalette();
  const c = createChart(box, {
    autoSize: true,
    layout: { background: { type: ColorType.Solid, color: pal.bg }, textColor: pal.text, fontFamily: "IBM Plex Mono, monospace", fontSize: 10 },
    grid: { vertLines: { color: pal.grid }, horzLines: { color: pal.grid } },
    rightPriceScale: { borderColor: pal.border },
    // lightweight-charts TickMarkType 0..2 are date-level ticks; others are time-of-day.
    timeScale: { borderColor: pal.border, timeVisible: true, tickMarkFormatter: (t: Time, kind: number) => (kind < 3 ? nyDate(t) : ny(t, false)) },
    localization: { timeFormatter: (t: Time) => ny(t, true), priceFormatter: fmt },
  });
  const onTone = () => {
    const p = kChartPalette();
    c.applyOptions?.({
      layout: { background: { type: ColorType.Solid, color: p.bg }, textColor: p.text },
      grid: { vertLines: { color: p.grid }, horzLines: { color: p.grid } },
      rightPriceScale: { borderColor: p.border },
      timeScale: { borderColor: p.border },
    });
  };
  window.addEventListener(TONE_EVENT, onTone);
  const time = (t: number) => t as UTCTimestamp;
  const st = studies(c, inds, candles);
  let all: Candle[] = [];
  let push: (x: Candle) => void;
  let set: (xs: Candle[]) => void;
  if (candlesOn) {
    const s = c.addSeries(CandlestickSeries, { upColor: CHART_COLORS.up, downColor: CHART_COLORS.down, borderVisible: false, wickUpColor: CHART_COLORS.up, wickDownColor: CHART_COLORS.down });
    const one = (x: Candle) => (x.gap ? { time: time(x.t) } : { time: time(x.t), open: x.open, high: x.high, low: x.low, close: x.close, ...(x.page ? { color: FORMING_COLOR, wickColor: FORMING_COLOR, borderColor: FORMING_COLOR } : {}) });
    set = (xs) => s.setData(xs.map(one));
    push = (x) => s.update(one(x));
    for (const k of strikes) s.createPriceLine?.({ price: k.price, title: k.title, color: k.color ?? "#ffb000", lineWidth: k.width ?? 2, lineStyle: k.style ?? 2, axisLabelVisible: true });
  } else {
    const s = c.addSeries(LineSeries, { color: "#5ecbff", lineWidth: 2, priceLineVisible: false });
    const one = (x: Candle) => (x.gap ? { time: time(x.t) } : { time: time(x.t), value: x.close, ...(x.page ? { color: FORMING_COLOR } : {}) });
    set = (xs) => s.setData(xs.map(one));
    push = (x) => s.update(one(x));
    for (const k of strikes) s.createPriceLine?.({ price: k.price, title: k.title, color: k.color ?? "#ffb000", lineWidth: k.width ?? 2, lineStyle: k.style ?? 2, axisLabelVisible: true });
  }
  const setAll = (xs: Candle[]) => {
    all = xs.slice();
    set(xs);
    st.set(all);
  };
  const pushAll = (x: Candle) => {
    push(x);
    const last = all[all.length - 1];
    if (last && last.t === x.t) all[all.length - 1] = x;
    else all.push(x);
    st.set(all);
  };
  setAll(candles);
  const ts = c.timeScale();
  const toNow = (t: number) => {
    try {
      ts.setVisibleRange({ from: time(t - follow), to: time(t) });
    } catch {
      ts.fitContent();
    }
  };
  const ro =
    typeof ResizeObserver !== "undefined"
      ? new ResizeObserver(() => {
          if (follow && all.length) toNow(all[all.length - 1].t);
          else ts.fitContent?.();
        })
      : null;
  ro?.observe(box);
  if (follow && candles.length) toNow(candles[candles.length - 1].t);
  else ts.fitContent();
  return {
    push: (x) => {
      const atNow = follow > 0 && ts.scrollPosition() > -2;
      pushAll(x);
      if (atNow) toNow(x.t);
    },
    set: (xs) => {
      const atNow = follow > 0 && ts.scrollPosition() > -2;
      setAll(xs);
      if (atNow && xs.length) toNow(xs[xs.length - 1].t);
    },
    dispose: () => {
      window.removeEventListener(TONE_EVENT, onTone);
      ro?.disconnect();
      c.remove();
    },
  };
}
