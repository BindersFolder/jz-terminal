import { dayOf, ema, isIntra, nyParts, nyWall, SIZE_SECS, type IBar, type PBar } from "../chartdata";

export interface ReplayBarBaseline {
  at: string;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
}
export interface ReplayBar {
  time: string;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
  baseline?: ReplayBarBaseline;
  start_at?: string;
}
export interface ReplayTick {
  at: string;
  price: number;
  volume?: number;
}
export interface ReplayExecution {
  broker: string;
  mode: "PAPER" | "LIVE";
  account: string;
  symbol: string;
  side: "BUY" | "SELL";
  order_type: string;
  qty: number;
  filled_qty: number | null;
  price: number | null;
  limit_price: number | null;
  latest_limit_price?: number | null;
  session: string;
  state: string;
  latest_state?: string | null;
  commission: number | null;
  strategy: string | null;
  at: string;
  src: string;
}
export interface ReplayNote {
  id: number;
  at_ms: number;
  bar_time: string;
  price: number | null;
  kind: "level" | "note";
  tag: string;
  text: string;
}
export type ReplayDrawing = import("../drawings/model").Drawing;
interface Setup {
  id: number;
  symbol: string;
  title: string;
  source: string;
  bar_size: string;
  capture_mode: "snapshot" | "live";
  started_at: string;
  ended_at: string;
  grade: string;
  tags: string[];
  stream_safe: boolean;
  trade_id: number | null;
}
export interface ReplaySummary extends Setup {
  brokers: string[];
  note_count: number;
  execution_count: number;
  bar_count: number;
  tick_count: number;
}
export interface ReplayDetail extends Setup {
  bars: ReplayBar[];
  ticks: ReplayTick[];
  executions: ReplayExecution[];
  notes: ReplayNote[];
  drawings: ReplayDrawing[];
  news: { id: number; published_at: string; source: string; headline: string; link: string | null; symbols: string[] }[];
  warnings?: string[];
  executions_truncated?: boolean;
}
export interface ReplayFrameState {
  visibleBars: ReplayBar[];
  visibleExecutions: ReplayExecution[];
  visibleNotes: ReplayNote[];
  ema9: (number | null)[];
  ema20: (number | null)[];
  vwap: (number | null)[];
  shares: number;
  avgCost: number;
  invested: number;
  realized: number | null;
  unrealized: number | null;
  returnPct: number | null;
}

export const isHistory = (r: ReplayDetail) => r.source === "Price history";

/** The moment a price history replay opens at, or null for a setup that opens at its first candle. */
export function opensAt(r: ReplayDetail): number | null {
  const ms = Date.parse(r.bars.find((b) => b.start_at)?.start_at ?? "");
  return Number.isFinite(ms) ? ms : null;
}

/** Decimals for a replay's prices: two, or as many as recorded futures prices use (ZN six, 6E five). */
export function priceDigits(r: ReplayDetail): number {
  if (!isHistory(r)) return 2;
  const used = (p: number) => String(p).split(".")[1]?.length ?? 0;
  return r.bars.reduce((n, b) => Math.max(n, used(b.open), used(b.high), used(b.low), used(b.close)), 2);
}

export function nyWallToUtcMs(wallSec: number): number {
  let ms = wallSec * 1000;
  ms += (wallSec - nyWall(ms)) * 1000;
  ms += (wallSec - nyWall(ms)) * 1000;
  return ms;
}

export function chartBars(rows: (IBar | PBar)[]): ReplayBar[] {
  return rows.slice(-5000).map((b) => {
    let ms: number;
    if ("utc" in b && typeof b.utc === "number" && Number.isFinite(b.utc)) ms = b.utc * 1000;
    else if (typeof b.time === "number" && Number.isFinite(b.time)) ms = nyWallToUtcMs(b.time);
    else ms = nyWallToUtcMs(Date.parse(`${String(b.time).slice(0, 10)}T00:00:00Z`) / 1000);
    return { time: new Date(ms).toISOString(), open: b.open, high: b.high, low: b.low, close: b.close, volume: b.volume ?? 0 };
  });
}

export function intervalMs(size: string) {
  return parseInt(size) * ({ m: 60_000, h: 3600_000, D: 86400_000, W: 604800_000, M: 2592000_000 }[size.slice(-1)] ?? 60_000);
}

export function barEndMs(startMs: number, size: string): number {
  if (isIntra(size as any)) return startMs + SIZE_SECS[size as keyof typeof SIZE_SECS] * 1000;
  const { date, dow } = nyParts(new Date(startMs));
  const [y, m, d] = date.split("-").map(Number);
  if (size === "1D") return nyWallToUtcMs(Date.UTC(y, m - 1, d + 1, 0, 0, 0) / 1000);
  if (size === "1W") {
    const daysToNextMon = dow === 0 ? 1 : 8 - dow;
    return nyWallToUtcMs(Date.UTC(y, m - 1, d + daysToNextMon, 0, 0, 0) / 1000);
  }
  if (size === "1M") return nyWallToUtcMs(Date.UTC(y, m, 1, 0, 0, 0) / 1000);
  return startMs + intervalMs(size);
}

export function buildTimeline(bars: ReplayBar[], ticks: ReplayTick[], barSize = "1m", endedAtMs?: number): number[] {
  const cap =
    endedAtMs !== undefined && Number.isFinite(endedAtMs)
      ? endedAtMs
      : Math.max(
          ...bars.map((b) => barEndMs(Date.parse(b.time), barSize)),
          ...ticks.map((t) => Date.parse(t.at)),
          0,
        );
  const stops = new Set<number>();
  let ti = 0;
  for (let i = 0; i < bars.length; i++) {
    const b = bars[i];
    const start = Date.parse(b.time);
    const natEnd = barEndMs(start, barSize);
    const end = i + 1 < bars.length ? Math.min(natEnd, Date.parse(bars[i + 1].time)) : natEnd;
    const closeAt = Math.min(end, cap);
    while (ti < ticks.length && Date.parse(ticks[ti].at) < start) ti++;
    const hasTicks = ti < ticks.length && Date.parse(ticks[ti].at) < end;
    while (ti < ticks.length && Date.parse(ticks[ti].at) < end) ti++;
    if (b.baseline) {
      stops.add(Date.parse(b.baseline.at));
      if (end <= cap) stops.add(end);
    } else if (!hasTicks) {
      stops.add(closeAt);
    } else if (end <= cap) {
      stops.add(end);
    }
  }
  for (const t of ticks) stops.add(Date.parse(t.at));
  if (endedAtMs !== undefined && Number.isFinite(endedAtMs)) stops.add(endedAtMs);
  if (!stops.size) stops.add(cap);
  return [...stops].filter(Number.isFinite).sort((a, b) => a - b);
}

/** One candle's place in time: it shows whole from `closeAt`, and `at` holds the times of the trades recorded in it. */
export interface Span {
  bar: ReplayBar;
  start: number;
  end: number;
  closeAt: number;
  ticks: ReplayTick[];
  at: number[];
}
/** What had traded of `bar`, a candle that reaches its own close at `to`, by `ms`: null when nothing had. */
export type InsideCandle = (s: Span, bar: ReplayBar, to: number, ms: number) => ReplayBar | null;

export function spans(r: ReplayDetail): Span[] {
  const parsedEnd = Date.parse(r.ended_at);
  const endedAt = Number.isFinite(parsedEnd) ? parsedEnd : Infinity;
  const starts = r.bars.map((b) => Date.parse(b.time)),
    times = r.ticks.map((t) => Date.parse(t.at));
  let ti = 0;
  return r.bars.map((bar, i) => {
    const start = starts[i];
    const natEnd = barEndMs(start, r.bar_size);
    const end = i + 1 < starts.length ? Math.min(natEnd, starts[i + 1]) : natEnd;
    while (ti < times.length && times[ti] < start) ti++;
    const first = ti;
    while (ti < times.length && times[ti] < end) ti++;
    return { bar, start, end, closeAt: Math.min(end, endedAt), ticks: r.ticks.slice(first, ti), at: times.slice(first, ti) };
  });
}

/** The last candle that had started by `ms`, or -1. */
export function spanAt(list: Span[], ms: number): number {
  let lo = 0,
    hi = list.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (list[mid].start <= ms) lo = mid + 1;
    else hi = mid;
  }
  return lo - 1;
}

/** Candle `s` as it stood at `ms`: null before it traded. Without `inside`, only recorded trades move it before its close. */
export function candleAt(s: Span, ms: number, inside?: InsideCandle): ReplayBar | null {
  const { bar: b, start, end, closeAt, ticks, at } = s;
  if (!b.baseline && !ticks.length) return ms >= closeAt ? b : inside && ms > start ? inside(s, b, closeAt, ms) : null;
  const from = b.baseline ? Date.parse(b.baseline.at) : at[0];
  const { open, high, low, close, volume } = b.baseline ?? { open: ticks[0].price, high: ticks[0].price, low: ticks[0].price, close: ticks[0].price, volume: 0 };
  const cur: ReplayBar = { ...b, open, high, low, close, volume };
  if (ms < from) return b.baseline && inside && ms > start ? inside(s, cur, from, ms) : null;
  if (ms >= end && end === closeAt) return b;
  for (let i = 0; i < ticks.length && at[i] <= ms; i++) {
    if (b.baseline && at[i] <= from) continue;
    const { price, volume: size } = ticks[i];
    cur.close = price;
    cur.high = Math.max(cur.high, price);
    cur.low = Math.min(cur.low, price);
    cur.volume += size ?? 0;
  }
  // Quotes carry no size: from the first one on, the rest of the candle's volume comes in evenly and the page says it is approximate.
  const quoted = at.find((t) => !b.baseline || t > from);
  if (inside && quoted !== undefined && ms > quoted && end === closeAt && b.volume > volume && !ticks.some((t) => t.volume))
    cur.volume += Math.floor(((b.volume - volume) * (ms - quoted)) / (end - quoted));
  return cur;
}

function drawingPointMs(raw: string): number | null {
  const s = raw.trim();
  if (/^\d{4}-\d{2}-\d{2}$/.test(s)) return nyWallToUtcMs(Date.parse(`${s}T00:00:00Z`) / 1000);
  const m = /^(\d{4}-\d{2}-\d{2})[ T](\d{2}:\d{2})(?::(\d{2}))?$/.exec(s);
  if (m) return nyWallToUtcMs(Date.parse(`${m[1]}T${m[2]}:${m[3] ?? "00"}Z`) / 1000);
  const parsed = Date.parse(s);
  return Number.isFinite(parsed) ? parsed : null;
}

export function visibleDrawings(drawings: ReplayDrawing[], cursorMs: number, intra: boolean): ReplayDrawing[] {
  return drawings.filter((d) => {
    if (d.hidden) return false;
    if (d.timeframe !== (intra ? "INTRA" : "1D") && d.kind !== "level") return false;
    if (d.created_at) {
      const createdAt = Date.parse(d.created_at);
      if (Number.isFinite(createdAt) && createdAt > cursorMs) return false;
    }
    if (d.updated_at) {
      const updatedAt = Date.parse(d.updated_at);
      if (Number.isFinite(updatedAt) && updatedAt > cursorMs) return false;
    }
    return d.points.every((p) => {
      const pm = drawingPointMs(p.time);
      return pm === null || pm <= cursorMs;
    });
  });
}

/** When something other than the candle comes into view: a fill, a headline, a drawing. Notes change, so they are not here. */
export function moments(r: ReplayDetail): number[] {
  return [
    ...r.executions.map((e) => Date.parse(e.at)),
    ...r.news.map((n) => Date.parse(n.published_at)),
    ...r.drawings.flatMap((d) => [d.created_at, d.updated_at, ...d.points.map((p) => p.time)].map((t) => (t ? drawingPointMs(t) : null) ?? NaN)),
  ]
    .filter(Number.isFinite)
    .sort((a, b) => a - b);
}

/** The futures day of a New York wall clock second: it turns at 18:00. */
const futuresDay = (wall: number) => new Date((wall + 6 * 3600) * 1000).toISOString().slice(0, 10);

/** The day VWAP starts again with: the futures day for price history, else the trading day. */
const vwapDayOf = (r: ReplayDetail) => {
  const turn = isHistory(r) ? futuresDay : dayOf;
  return (b: ReplayBar) => turn(nyWall(Date.parse(b.time)));
};
const typical = (b: ReplayBar) => (b.high + b.low + b.close) / 3;

/**
 * VWAP, EMA 9 and EMA 20 of candle `k` standing as `now`, with every candle before it finished: what `stateAt` gives
 * for its last candle, without going over all of them again.
 */
export function runningLines(r: ReplayDetail): (k: number, now: ReplayBar) => [number | null, number | null, number | null] {
  const closes = r.bars.map((b) => b.close),
    days = r.bars.map(vwapDayOf(r));
  const dollars: number[] = [],
    volume: number[] = [];
  r.bars.forEach((b, i) => {
    const same = i > 0 && days[i] === days[i - 1];
    dollars.push((same ? dollars[i - 1] : 0) + typical(b) * b.volume);
    volume.push((same ? volume[i - 1] : 0) + b.volume);
  });
  const average = (n: number) => {
    const done = ema(closes, n),
      seed = closes.slice(0, n - 1).reduce((a, b) => a + b, 0),
      alpha = 2 / (n + 1);
    return (k: number, close: number) => (k < n - 1 ? null : k === n - 1 ? (seed + close) / n : alpha * close + (1 - alpha) * done[k - 1]!);
  };
  const nine = average(9),
    twenty = average(20);
  return (k, now) => {
    const same = k > 0 && days[k] === days[k - 1];
    const v = (same ? volume[k - 1] : 0) + now.volume;
    return [v ? ((same ? dollars[k - 1] : 0) + typical(now) * now.volume) / v : null, nine(k, now.close), twenty(k, now.close)];
  };
}

export function stateAt(r: ReplayDetail, cursorMs: number, streamSafe = false, inside?: InsideCandle, list = spans(r)): ReplayFrameState {
  const visibleBars = list.flatMap((s) => candleAt(s, cursorMs, inside) ?? []);
  const closes = visibleBars.map((b) => b.close);
  let dollars = 0,
    volume = 0,
    vwapDay = "";
  const dayFor = vwapDayOf(r);
  const vwap = visibleBars.map((b) => {
    const day = dayFor(b);
    if (day !== vwapDay) {
      vwapDay = day;
      dollars = 0;
      volume = 0;
    }
    volume += b.volume;
    dollars += typical(b) * b.volume;
    return volume ? dollars / volume : null;
  });
  const visibleExecutions = r.executions.filter((e) => Date.parse(e.at) <= cursorMs);
  const visibleNotes = r.notes.filter((n) => n.at_ms <= cursorMs);
  let shares = 0,
    avgCost = 0,
    realized = 0,
    invested = 0;
  for (const e of visibleExecutions) {
    if (!e.price || !e.filled_qty) continue;
    const delta = (e.side === "BUY" ? 1 : -1) * e.filled_qty;
    const closing = shares * delta < 0 ? Math.min(Math.abs(shares), e.filled_qty) : 0;
    const opening = e.filled_qty - closing;
    realized += closing * (e.price - avgCost) * Math.sign(shares) - (e.commission ?? 0);
    invested += opening * e.price;
    shares += delta;
    if (Math.abs(shares) < 1e-9) shares = avgCost = 0;
    else if (opening) avgCost += ((e.price - avgCost) * opening) / Math.abs(shares);
  }
  const unrealized = ((closes.at(-1) ?? avgCost) - avgCost) * shares;
  return {
    visibleBars,
    visibleNotes,
    visibleExecutions: streamSafe ? visibleExecutions.map((e) => ({ ...e, account: "" })) : visibleExecutions,
    ema9: ema(closes, 9),
    ema20: ema(closes, 20),
    vwap,
    shares,
    avgCost,
    invested,
    realized: streamSafe ? null : realized,
    unrealized: streamSafe ? null : unrealized,
    returnPct: invested ? (100 * (realized + unrealized)) / invested : null,
  };
}
