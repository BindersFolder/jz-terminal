export interface OhlcBar {
  time: number | string;
  utc?: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume?: number;
  q?: boolean;
  vwap?: number | null;
  sess?: string;
}

export interface ParsedTf {
  n: number;
  unit: "s" | "m" | "h" | "D" | "W" | "M";
  seconds: number;
  label: string;
}

const UNIT_SEC: Record<ParsedTf["unit"], number> = {
  s: 1,
  m: 60,
  h: 3600,
  D: 86400,
  W: 604800,
  M: 2592000,
};

export function toEpochSec(t: number | string): number {
  if (typeof t === "number") return Number.isFinite(t) ? t : NaN;
  const s = String(t).trim();
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s);
  if (!m) return NaN;
  return Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])) / 1000;
}

export function formatUtcDay(sec: number): string {
  const d = new Date(sec * 1000);
  const y = d.getUTCFullYear();
  const mo = String(d.getUTCMonth() + 1).padStart(2, "0");
  const da = String(d.getUTCDate()).padStart(2, "0");
  return `${y}-${mo}-${da}`;
}

export function parseCustomTf(tf: string): ParsedTf | null {
  const raw = String(tf ?? "").trim();
  const m = /^(\d+)?([sSmMhHdDwW])$/.exec(raw);
  if (!m) return null;
  const n = Number(m[1] || 1);
  if (!Number.isInteger(n) || n < 1) return null;
  const uRaw = m[2];
  let unit: ParsedTf["unit"];
  if (uRaw === "s" || uRaw === "S") {
    if (n > 300) return null;
    unit = "s";
  } else {
    if (n > 1440) return null;
    if (uRaw === "m") unit = "m";
    else if (uRaw === "h" || uRaw === "H") unit = "h";
    else if (uRaw === "d" || uRaw === "D") unit = "D";
    else if (uRaw === "w" || uRaw === "W") unit = "W";
    else unit = "M";
  }
  return {
    n,
    unit,
    seconds: n * UNIT_SEC[unit],
    label: `${n}${unit}`,
  };
}

export function isSecondTf(tf: string | null | undefined): boolean {
  return parseCustomTf(tf ?? "")?.unit === "s";
}

export function baseSizeForCustomTf(tf: string): "1m" | "5m" | "15m" | "1h" | "1D" {
  const p = parseCustomTf(tf);
  if (!p) return "1m";
  if (p.unit === "s") return "1m";
  if (p.unit === "D" || p.unit === "W" || p.unit === "M") return "1D";
  if (p.seconds % 3600 === 0) return "1h";
  if (p.seconds % 900 === 0) return "15m";
  if (p.seconds % 300 === 0) return "5m";
  return "1m";
}

function bucketStartSec(sec: number, p: ParsedTf): number {
  if (p.unit === "M") {
    const d = new Date(sec * 1000);
    const months = d.getUTCFullYear() * 12 + d.getUTCMonth();
    const start = months - (months % p.n);
    return Date.UTC(Math.floor(start / 12), start % 12, 1) / 1000;
  }
  if (p.unit === "W") {
    const day = Math.floor(sec / 86400);
    const monday = day - ((day + 3) % 7);
    const week = Math.floor(monday / 7);
    return (monday - (week % p.n) * 7) * 86400;
  }
  const size = p.seconds;
  return Math.floor(sec / size) * size;
}

export function resampleBars<T extends OhlcBar>(bars: readonly T[], tf: string): T[] {
  const p = parseCustomTf(tf);
  if (!p || !bars.length) return [...bars];
  const isDayOut = p.unit === "D" || p.unit === "W" || p.unit === "M";
  const out: T[] = [];
  let cur: (T & { _bucket: number }) | null = null;
  for (const b of bars) {
    const sec = toEpochSec(b.time);
    if (!Number.isFinite(sec)) continue;
    const start = bucketStartSec(sec, p);
    if (!cur || cur._bucket !== start) {
      const nextTime: number | string = isDayOut ? formatUtcDay(start) : start;
      cur = {
        ...b,
        time: nextTime,
        ...(typeof b.utc === "number" ? { utc: typeof b.time === "number" ? start - (b.time - b.utc) : start } : {}),
        _bucket: start,
      };
      out.push(cur);
    } else {
      cur.high = Math.max(cur.high, b.high);
      cur.low = Math.min(cur.low, b.low);
      cur.close = b.close;
      // No volume while no part has one: it is not known yet, not 0.
      if (typeof b.volume === "number") cur.volume = (cur.volume ?? 0) + b.volume;
      if (b.sess === "regular") cur.sess = b.sess;
      if (b.vwap !== undefined) cur.vwap = b.vwap;
      if (b.q) cur.q = true;
    }
  }
  for (const item of out) delete (item as { _bucket?: number })._bucket;
  return out;
}

export interface LiveTick {
  wall: number;
  utc: number;
  ms?: number;
  px: number;
  vol?: number;
}

function tickKeyMs(t: LiveTick): number {
  return typeof t.ms === "number" && Number.isFinite(t.ms) ? t.ms : t.wall * 1000;
}

export function buildSecondBars(ticks: readonly LiveTick[], stepSec: number): OhlcBar[] {
  const step = Math.max(1, Math.floor(stepSec));
  const valid = ticks
    .filter((t) => Number.isFinite(t.wall) && Number.isFinite(t.utc) && Number.isFinite(t.px) && t.px > 0)
    .map((t, idx) => ({ t, idx, key: tickKeyMs(t) }))
    .sort((a, b) => (a.key !== b.key ? a.key - b.key : a.idx - b.idx));
  const out: OhlcBar[] = [];
  let cur: OhlcBar | null = null;
  for (const { t } of valid) {
    const bucket = Math.floor(t.wall / step) * step;
    const utc = t.utc - (t.wall - bucket);
    const v = typeof t.vol === "number" && Number.isFinite(t.vol) && t.vol >= 0 ? t.vol : 0;
    if (!cur || (cur.time as number) !== bucket) {
      cur = {
        time: bucket,
        utc,
        open: t.px,
        high: t.px,
        low: t.px,
        close: t.px,
        volume: v,
        q: true,
      };
      out.push(cur);
    } else {
      cur.high = Math.max(cur.high, t.px);
      cur.low = Math.min(cur.low, t.px);
      cur.close = t.px;
      cur.volume = (cur.volume ?? 0) + v;
      cur.q = true;
    }
  }
  return out;
}

/**
 * Merge an incoming chronological tick backfill batch with prior ticks, keeping older same-day
 * ticks strictly before the incoming window while avoiding overlapping duplicate volume.
 */
export function mergeTickBackfill(
  prev: readonly LiveTick[],
  incoming: readonly LiveTick[],
  maxTicks = 15_000,
): LiveTick[] {
  if (!incoming.length) return [...prev];
  let minIn = Infinity;
  let maxWall = -Infinity;
  for (const t of incoming) {
    const k = tickKeyMs(t);
    if (k < minIn) minIn = k;
    if (t.wall > maxWall) maxWall = t.wall;
  }
  const latestDay = sessionDay(maxWall);
  const older = prev.filter((t) => tickKeyMs(t) < minIn && sessionDay(t.wall) >= latestDay);
  const combined = [...older, ...incoming];
  return combined.length > maxTicks ? combined.slice(-maxTicks) : combined;
}

/**
 * Combine historical/refreshed tick backfill with subsequent live ticks without double-counting
 * any timestamp already covered by backfill.
 */
export function combineBackfillAndLiveTicks(
  backfill: readonly LiveTick[],
  live: readonly LiveTick[],
): LiveTick[] {
  if (!backfill.length) return [...live];
  let maxBf = -Infinity;
  for (const t of backfill) {
    const k = tickKeyMs(t);
    if (k > maxBf) maxBf = k;
  }
  return [...backfill, ...live.filter((t) => tickKeyMs(t) > maxBf)];
}

function sessionDay(sec: number): number {
  return Math.floor((sec - 4 * 3600) / 86400);
}

/**
 * Fill missing session VWAP values (4:00 AM ET reset) across bars, re-anchoring
 * cumulative PV to server-supplied VWAP whenever present so live/backfilled second
 * candles continue seamlessly without discontinuity.
 */
export function extendSessionVwap(bars: OhlcBar[]): void {
  let curDay = -Infinity;
  let cumPV = 0;
  let cumV = 0;
  let lastVwap: number | undefined;
  for (const b of bars) {
    const sec = toEpochSec(b.time);
    if (!Number.isFinite(sec)) continue;
    const day = sessionDay(sec);
    if (day !== curDay) {
      curDay = day;
      cumPV = 0;
      cumV = 0;
      lastVwap = undefined;
    }
    const vol = typeof b.volume === "number" && Number.isFinite(b.volume) && b.volume > 0 ? b.volume : 0;
    cumV += vol;
    if (typeof b.vwap === "number" && Number.isFinite(b.vwap)) {
      lastVwap = b.vwap;
      if (cumV > 0) cumPV = b.vwap * cumV;
      continue;
    }
    const typ = (b.high + b.low + b.close) / 3;
    if (vol > 0 && cumV > 0 && Number.isFinite(typ)) {
      cumPV += typ * vol;
      lastVwap = cumPV / cumV;
    } else if (lastVwap === undefined && Number.isFinite(typ)) {
      lastVwap = typ;
    }
    if (lastVwap !== undefined && Number.isFinite(lastVwap)) {
      b.vwap = lastVwap;
    }
  }
}

export function mergeSecondContext<T extends OhlcBar>(
  minuteBars: readonly T[],
  secBars: readonly OhlcBar[],
  maxContext = 390,
  opts: { allowBeforeLastHist?: boolean } = {},
): OhlcBar[] {
  const numMinutes = minuteBars.filter((b) => typeof b.time === "number" && Number.isFinite(b.time));
  const lastHist = numMinutes.length ? Number(numMinutes[numMinutes.length - 1].time) : -Infinity;
  const validSec = secBars.filter((b) => typeof b.time === "number" && Number.isFinite(b.time));
  let cleanSec = validSec;
  if (Number.isFinite(lastHist)) {
    if (opts.allowBeforeLastHist) {
      const lastDay = sessionDay(lastHist);
      cleanSec = validSec.filter((b) => sessionDay(Number(b.time)) >= lastDay);
    } else {
      cleanSec = validSec.filter((b) => Number(b.time) >= lastHist);
    }
  }
  if (!cleanSec.length) {
    const out = numMinutes.slice(-maxContext).map((b) => ({ ...b }));
    extendSessionVwap(out);
    return out;
  }
  const firstSec = Number(cleanSec[0].time);
  const ctx = numMinutes
    .filter((b) => (b.time as number) < firstSec)
    .slice(-maxContext)
    .map((b) => ({ ...b }));
  const out = [...ctx, ...cleanSec];
  extendSessionVwap(out);
  return out;
}

export interface TransformedBar {
  time: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume?: number;
  color?: string;
}

function recentAtr(bars: readonly OhlcBar[], n = 14): number {
  const k = Math.min(n, bars.length - 1);
  if (k < 1) return bars[0] ? Math.max(bars[0].close * 0.01, 0.01) : 1;
  let s = 0;
  for (let i = bars.length - k; i < bars.length; i++) {
    const p = bars[i - 1];
    const b = bars[i];
    s += Math.max(b.high - b.low, Math.abs(b.high - p.close), Math.abs(b.low - p.close));
  }
  const avg = s / k;
  return avg > 0 ? avg : Math.max(bars[bars.length - 1].close * 0.01, 0.01);
}

function normalizeOhlc(bars: readonly OhlcBar[]): { time: number; open: number; high: number; low: number; close: number; volume: number }[] {
  const out: { time: number; open: number; high: number; low: number; close: number; volume: number }[] = [];
  let lastT = -Infinity;
  for (const b of bars) {
    const t = toEpochSec(b.time);
    if (!Number.isFinite(t) || !Number.isFinite(b.open) || !Number.isFinite(b.high) || !Number.isFinite(b.low) || !Number.isFinite(b.close)) continue;
    const time = Math.max(t, lastT + 1);
    lastT = time;
    out.push({ time, open: b.open, high: b.high, low: b.low, close: b.close, volume: b.volume ?? 0 });
  }
  return out;
}

function fallbackFromNormalized(norm: ReturnType<typeof normalizeOhlc>): TransformedBar[] {
  return norm.map((b) => ({ time: b.time, open: b.open, high: b.high, low: b.low, close: b.close, volume: b.volume }));
}

export function renko(bars: readonly OhlcBar[], boxSize = 0): TransformedBar[] {
  const norm = normalizeOhlc(bars);
  if (norm.length < 2) return fallbackFromNormalized(norm);
  const box = boxSize > 0 ? boxSize : recentAtr(norm);
  const out: TransformedBar[] = [];
  let base = norm[0].close;
  let lastTime = -Infinity;
  const push = (t: number, open: number, close: number) => {
    const time = Math.max(t, lastTime + 1);
    lastTime = time;
    out.push({ time, open, close, high: Math.max(open, close), low: Math.min(open, close) });
  };
  let dir = 0;
  for (const b of norm) {
    let guard = 0;
    while (guard++ < 500) {
      if (b.close >= base + box * (dir === -1 ? 2 : 1)) {
        const open = dir === -1 ? base + box : base;
        push(b.time, open, open + box);
        base = open + box;
        dir = 1;
      } else if (b.close <= base - box * (dir === 1 ? 2 : 1)) {
        const open = dir === 1 ? base - box : base;
        push(b.time, open, open - box);
        base = open - box;
        dir = -1;
      } else {
        break;
      }
    }
  }
  return out.length ? out : fallbackFromNormalized(norm);
}

export function lineBreak(bars: readonly OhlcBar[], lines = 3): TransformedBar[] {
  const norm = normalizeOhlc(bars);
  if (norm.length < 2) return fallbackFromNormalized(norm);
  const out: TransformedBar[] = [];
  let lastTime = -Infinity;
  for (const b of norm) {
    if (!out.length) {
      out.push({ time: b.time, open: b.open, close: b.close, high: Math.max(b.open, b.close), low: Math.min(b.open, b.close) });
      lastTime = b.time;
      continue;
    }
    const recent = out.slice(-lines);
    const hi = Math.max(...recent.map((x) => x.high));
    const lo = Math.min(...recent.map((x) => x.low));
    const last = out[out.length - 1];
    const up = last.close > last.open;
    let brick: { open: number; close: number } | null = null;
    if (b.close > (up ? last.close : hi)) brick = { open: up ? last.close : last.open, close: b.close };
    else if (b.close < (up ? lo : last.close)) brick = { open: up ? last.open : last.close, close: b.close };
    if (brick) {
      const time = Math.max(b.time, lastTime + 1);
      lastTime = time;
      out.push({ time, open: brick.open, close: brick.close, high: Math.max(brick.open, brick.close), low: Math.min(brick.open, brick.close) });
    }
  }
  return out.length ? out : fallbackFromNormalized(norm);
}

export function rangeBars(bars: readonly OhlcBar[], range = 0): TransformedBar[] {
  const norm = normalizeOhlc(bars);
  if (norm.length < 2) return fallbackFromNormalized(norm);
  const r = range > 0 ? range : recentAtr(norm);
  const out: TransformedBar[] = [];
  let lastTime = -Infinity;
  const stamp = (t: number) => (lastTime = Math.max(t, lastTime + 1));
  type RangeCur = { time: number; open: number; high: number; low: number; close: number; volume: number };
  let cur: RangeCur | null = null;
  const emit = () => {
    if (!cur) return;
    out.push({ ...cur, time: stamp(cur.time) });
  };
  const addVol = (v: number) => {
    if (cur) cur.volume += v;
  };
  const feed = (price: number, time: number) => {
    if (!cur) {
      cur = { time, open: price, high: price, low: price, close: price, volume: 0 };
      return;
    }
    let guard = 0;
    while (guard++ < 500) {
      if (price > cur.high && price - cur.low >= r) {
        const top: number = cur.low + r;
        cur.high = top;
        cur.close = top;
        emit();
        cur = { time, open: top, high: top, low: top, close: top, volume: 0 };
      } else if (price < cur.low && cur.high - price >= r) {
        const bot: number = cur.high - r;
        cur.low = bot;
        cur.close = bot;
        emit();
        cur = { time, open: bot, high: bot, low: bot, close: bot, volume: 0 };
      } else {
        cur.high = Math.max(cur.high, price);
        cur.low = Math.min(cur.low, price);
        cur.close = price;
        return;
      }
    }
  };
  for (const b of norm) {
    const path = b.close >= b.open ? [b.open, b.low, b.high, b.close] : [b.open, b.high, b.low, b.close];
    for (const p of path) feed(p, b.time);
    addVol(b.volume);
  }
  emit();
  return out.length ? out : fallbackFromNormalized(norm);
}

export function kagi(bars: readonly OhlcBar[], reversal = 0): TransformedBar[] {
  const norm = normalizeOhlc(bars);
  if (norm.length < 2) return fallbackFromNormalized(norm);
  const rev = reversal > 0 ? reversal : recentAtr(norm);
  let lastTime = -Infinity;
  const stamp = (t: number) => (lastTime = Math.max(t, lastTime + 1));
  const pts: { time: number; value: number; yang: boolean }[] = [];
  let dir = 0;
  let extreme = norm[0].close;
  let extremeTime = norm[0].time;
  let yang = true;
  let lastHigh = Infinity;
  let lastLow = -Infinity;
  const push = (time: number, v: number) => pts.push({ time: stamp(time), value: v, yang });
  push(norm[0].time, norm[0].close);
  for (const b of norm.slice(1)) {
    const c = b.close;
    if (dir >= 0 && c > extreme) {
      extreme = c;
      extremeTime = b.time;
      if (dir === 0) dir = 1;
      if (c > lastHigh) yang = true;
      continue;
    }
    if (dir <= 0 && c < extreme) {
      extreme = c;
      extremeTime = b.time;
      if (dir === 0) dir = -1;
      if (c < lastLow) yang = false;
      continue;
    }
    if (dir === 1 && extreme - c >= rev) {
      push(extremeTime, extreme);
      lastHigh = extreme;
      dir = -1;
      extreme = c;
      extremeTime = b.time;
      if (c < lastLow) yang = false;
    } else if (dir === -1 && c - extreme >= rev) {
      push(extremeTime, extreme);
      lastLow = extreme;
      dir = 1;
      extreme = c;
      extremeTime = b.time;
      if (c > lastHigh) yang = true;
    }
  }
  push(extremeTime, extreme);
  return pts.map((p) => ({
    time: p.time,
    open: p.value,
    high: p.value,
    low: p.value,
    close: p.value,
    color: p.yang ? "#089981" : "#f23645",
  }));
}

export function pointFigure(bars: readonly OhlcBar[], box = 0, reversal = 3): TransformedBar[] {
  const norm = normalizeOhlc(bars);
  if (norm.length < 2) return fallbackFromNormalized(norm);
  const bSize = box > 0 ? box : recentAtr(norm);
  let lastTime = -Infinity;
  const stamp = (t: number) => (lastTime = Math.max(t, lastTime + 1));
  const fl = (v: number) => Math.floor(v / bSize + 1e-9) * bSize;
  const ce = (v: number) => Math.ceil(v / bSize - 1e-9) * bSize;
  const cols: { dir: 1 | -1; lo: number; hi: number; time: number }[] = [];
  const base = fl(norm[0].close);
  let col: { dir: 1 | -1; lo: number; hi: number; time: number } | null = null;
  for (const b of norm) {
    const c = b.close;
    if (!col) {
      if (c >= base + bSize) col = { dir: 1, lo: base, hi: fl(c), time: b.time };
      else if (c <= base - bSize) col = { dir: -1, hi: base, lo: ce(c), time: b.time };
      continue;
    }
    if (col.dir === 1) {
      if (c >= col.hi + bSize) col.hi = fl(c);
      else if (c <= col.hi - reversal * bSize) {
        cols.push(col);
        col = { dir: -1, hi: col.hi - bSize, lo: ce(c), time: b.time };
      }
    } else if (c <= col.lo - bSize) {
      col.lo = ce(c);
    } else if (c >= col.lo + reversal * bSize) {
      cols.push(col);
      col = { dir: 1, lo: col.lo + bSize, hi: fl(c), time: b.time };
    }
  }
  if (col) cols.push(col);
  if (!cols.length) return fallbackFromNormalized(norm);
  return cols.map((k) => ({
    time: stamp(k.time),
    open: k.dir === 1 ? k.lo : k.hi,
    close: k.dir === 1 ? k.hi : k.lo,
    high: k.hi,
    low: k.lo,
  }));
}
