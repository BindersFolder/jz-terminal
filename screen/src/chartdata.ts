import type { Bar, OverlayPoint } from "./drawings/model";

export interface PBar extends Bar {
  volume?: number;
  q?: boolean;
}

export interface IBar {
  time: number;
  utc: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume?: number;
  q?: boolean;
  vwap?: number | null;
  sess?: string;
}

export type DaySize = "1D" | "1W" | "1M";
export type IntraSize = "1m" | "2m" | "3m" | "5m" | "10m" | "15m" | "30m" | "1h" | "2h" | "3h" | "4h";
export type Size = DaySize | IntraSize;
export type Range = "1D" | "5D" | "1M" | "3M" | "6M" | "YTD" | "1Y" | "5Y" | "10Y";
export const RANGES: Range[] = ["1D", "5D", "1M", "3M", "6M", "YTD", "1Y", "5Y", "10Y"];
export type View = { range: Range; size: Size };
/** What a chart with no view of its own opens on. */
export const START_VIEW: Readonly<View> = { range: "1D", size: "1m" };
/** Default visible span on the default 1D / 1m chart: last 2 hours. */
export const START_SPAN: Readonly<{ key: string; sec: number }> = { key: "2H", sec: 7200 };
/** What a second chart for the same symbol opens on: full daily (1D) view on 15m candles. */
export const SECOND_CHART_VIEW: Readonly<View> = { range: "1D", size: "15m" };
/** Sizes a chart can make itself where the source has none of its own, and what they are made from. */
export const HOURS: readonly Size[] = ["1h", "2h", "3h", "4h"];
export const HOUR_PARTS: readonly Size[] = ["1h", "30m", "15m", "10m", "5m", "3m", "2m", "1m"];

export const SIZE_NAME: Record<Size, string> = {
  "1m": "1 min",
  "2m": "2 min",
  "3m": "3 min",
  "5m": "5 min",
  "10m": "10 min",
  "15m": "15 min",
  "30m": "30 min",
  "1h": "1 hour",
  "2h": "2 hours",
  "3h": "3 hours",
  "4h": "4 hours",
  "1D": "1 day",
  "1W": "1 week",
  "1M": "1 month",
};
export const SIZE_SECS: Record<IntraSize, number> = { "1m": 60, "2m": 120, "3m": 180, "5m": 300, "10m": 600, "15m": 900, "30m": 1800, "1h": 3600, "2h": 7200, "3h": 10800, "4h": 14400 };

export function isIntra(s: Size): s is IntraSize {
  return s in SIZE_SECS;
}

export const INTRA_SPANS = ["1 D", "5 D", "1 M", "3 M", "6 M"];
export const DAY_SPANS = ["1 Y", "5 Y", "10 Y"];

export const PROBED: [IntraSize | "1d", string][] = [
  ["1m", "1 D"], ["2m", "1 D"], ["3m", "1 D"], ["5m", "1 D"], ["15m", "1 D"], ["30m", "1 D"],
  ["1m", "5 D"], ["5m", "5 D"], ["10m", "5 D"], ["15m", "5 D"], ["30m", "5 D"], ["1h", "5 D"],
  ["15m", "1 M"], ["30m", "1 M"], ["1h", "1 M"], ["2h", "1 M"], ["3h", "1 M"], ["4h", "1 M"],
  ["1h", "3 M"], ["4h", "3 M"],
  ["4h", "6 M"],
  ["1d", "1 Y"], ["1d", "5 Y"], ["1d", "10 Y"],
];

export const PLAN: Record<Range, { span: string; sizes: Size[]; open: Size }> = {
  "1D": { span: "1 D", sizes: ["1m", "2m", "3m", "5m", "15m", "30m"], open: "1m" },
  "5D": { span: "5 D", sizes: ["1m", "5m", "10m", "15m", "30m", "1h"], open: "1m" },
  "1M": { span: "1 M", sizes: ["15m", "30m", "1h", "2h", "3h", "4h", "1D"], open: "30m" },
  "3M": { span: "3 M", sizes: ["1h", "4h", "1D"], open: "4h" },
  "6M": { span: "6 M", sizes: ["4h", "1D", "1W"], open: "1D" },
  YTD: { span: "1 Y", sizes: ["1D", "1W"], open: "1D" },
  "1Y": { span: "1 Y", sizes: ["1D", "1W", "1M"], open: "1D" },
  "5Y": { span: "5 Y", sizes: ["1D", "1W", "1M"], open: "1W" },
  "10Y": { span: "10 Y", sizes: ["1D", "1W", "1M"], open: "1M" },
};

export const SPLAN: Record<Range, { intra?: string; day: string[]; sizes: Size[]; open: Size }> = {
  "1D": { intra: "1 D", day: [], sizes: ["1m", "5m", "10m", "15m", "30m"], open: "1m" },
  "5D": { intra: "5 D", day: [], sizes: ["1m", "5m", "10m", "15m", "30m"], open: "1m" },
  "1M": { intra: "1 M", day: ["1 Y", "1 M"], sizes: ["15m", "30m", "1D", "1W"], open: "30m" },
  "3M": { day: ["1 Y", "3 M"], sizes: ["1D", "1W"], open: "1D" },
  "6M": { day: ["1 Y", "6 M"], sizes: ["1D", "1W"], open: "1D" },
  YTD: { day: ["1 Y"], sizes: ["1D", "1W"], open: "1D" },
  "1Y": { day: ["1 Y"], sizes: ["1D", "1W", "1M"], open: "1D" },
  "5Y": { day: ["5 Y"], sizes: ["1D", "1W", "1M"], open: "1W" },
  "10Y": { day: ["10 Y"], sizes: ["1D", "1W", "1M"], open: "1M" },
};
export const S_INTRA_SPANS = ["1 D", "5 D", "1 M"];
export const S_DAY_SPANS = ["1 M", "3 M", "6 M", "1 Y", "5 Y", "10 Y"];

export type Offers = [string, string][];

const offered = (offers: Offers, size: string, span: string) => offers.some(([z, p]) => z === size && p === span);

export function schwabRead(range: Range, size: Size, offers: Offers): { size: string; span: string } | null {
  const plan = SPLAN[range];
  if (!plan.sizes.includes(size)) return null;
  if (isIntra(size)) return plan.intra && offered(offers, size, plan.intra) ? { size, span: plan.intra } : null;
  const span = plan.day.find((s) => offered(offers, "1d", s));
  return span ? { size: "1d", span } : null;
}

export function schwabSizes(range: Range, offers: Offers): Size[] {
  return SPLAN[range].sizes.filter((s) => schwabRead(range, s, offers) !== null);
}

export function schwabOpen(range: Range, offers: Offers): Size | null {
  const sizes = schwabSizes(range, offers);
  return sizes.includes(SPLAN[range].open) ? SPLAN[range].open : (sizes[0] ?? null);
}

export function schwabRefresh(size: IntraSize, offers: Offers): { size: string; span: string } | null {
  const span = S_INTRA_SPANS.find((s) => offered(offers, size, s));
  return span ? { size, span } : null;
}

export function pos(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) && v > 0 ? v : null;
}

export function barStart(wall: number, size: IntraSize): number {
  return wall - (wall % SIZE_SECS[size]);
}

const NY_WALL_FMT = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
});
const NY_CLOCK_FMT = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
});
const NY_PARTS_FMT = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
  weekday: "short",
});

export function nyWall(ms: number): number {
  let y = 0,
    m = 0,
    d = 0,
    h = 0,
    min = 0,
    s = 0;
  for (const x of NY_WALL_FMT.formatToParts(new Date(ms))) {
    if (x.type === "year") y = Number(x.value);
    else if (x.type === "month") m = Number(x.value);
    else if (x.type === "day") d = Number(x.value);
    else if (x.type === "hour") h = Number(x.value);
    else if (x.type === "minute") min = Number(x.value);
    else if (x.type === "second") s = Number(x.value);
  }
  return Date.UTC(y, m - 1, d, h, min, s) / 1000;
}

export function barStartFrom(wall: number, size: IntraSize, anchor?: number): number {
  const s = SIZE_SECS[size];
  if (anchor !== undefined && wall >= anchor && dateOf(anchor) === dateOf(wall)) return anchor + Math.floor((wall - anchor) / s) * s;
  return wall - (wall % s);
}

export function inSession(wall: number): boolean {
  const m = Math.floor((wall % 86400) / 60);
  return m >= 9 * 60 + 30 && m < 16 * 60;
}

export function nyClock(ms: number): string {
  return NY_CLOCK_FMT.format(new Date(ms));
}

export const FRESH_S = 5;
/** On a live stream a price stands this long without a change: a quiet stock is not a broken one. The program itself ends a Schwab stream that is silent for 45 s. */
export const STANDS_S = 60;
/** Asked for every second or so: nothing for this long is a price that stopped. */
export const STOPPED_S = 10;

function ageWords(s: number): string {
  if (s < 90) return `${Math.max(0, Math.round(s))} S`;
  if (s < 5400) return `${Math.round(s / 60)} MIN`;
  return s < 172800 ? `${Math.round(s / 3600)} H` : `${Math.round(s / 86400)} DAYS`;
}

export function dayWords(d: string): string {
  const t = new Date(`${d}T12:00:00Z`);
  return `${["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][t.getUTCDay()]} ${MONTHS[t.getUTCMonth()]} ${t.getUTCDate()}`;
}

export function schwabBarsDue(phase: string, ext: boolean): boolean {
  return phase === "regular" || (ext && (phase === "pre" || phase === "post" || phase === "night"));
}

export function quoteWords(q: any, phase: string, s?: Session): { text: string; warn: boolean } {
  const age = typeof q?.age_s === "number" ? q.age_s : null;
  let rt = q?.realtime === true ? "REAL-TIME" : q?.realtime === false ? "DELAYED" : "NOT SAID";
  let warn = rt !== "REAL-TIME";
  if (phase === "regular") {
    if (rt !== "DELAYED" && (age === null || age > FRESH_S)) {
      rt = age === null ? "AGE NOT SAID" : `${ageWords(age)} OLD`;
      warn = true;
    }
  } else if (rt === "REAL-TIME") rt = phase === "pre" ? "PRE-MARKET" : phase === "post" ? "AFTER HOURS" : phase === "night" ? "OVERNIGHT" : "CLOSED";
  const qt = q?.quote_time;
  let at = "—";
  if (typeof qt === "number") {
    const d = nyParts(new Date(qt)).date;
    at = `${d !== (s?.day ?? nyParts(new Date()).date) ? `${dayWords(d)} ` : ""}${nyClock(qt)}`;
  }
  return { text: `SCHWAB · ${rt} · ${at}`, warn };
}

export const oldWords = (s: number) => `old ${ageWords(s).toLowerCase()}`;

const TIMES = ["quote_time_ms", "last_trade_ms", "ext_trade_ms", "overnight_trade_ms", "trade_ms", "data_time_ms", "quote_time", "trade_time"];
/** The newest time a source's price carries, its trade's or its quote's, in ms. Null where the source gives none. */
export function dataTime(q: any): number | null {
  const t = Math.max(0, ...TIMES.map((k) => (typeof q?.[k] === "number" && Number.isFinite(q[k]) ? q[k] : 0)));
  return t || null;
}

/**
 * "old 12 s" for a price that is really old, null for one that is not: one rule for every source and every place.
 * `age`: seconds by the time the data itself carries when it came, null where it carries none (then no guess).
 * `unheard`: seconds since it came. It may stand for `stands`; after `silent` with nothing heard it is old at any hour.
 */
export function oldMark(age: number | null, unheard: number, phase: string | null, stands: number, silent = Infinity): string | null {
  const now = age === null ? null : age + Math.max(0, unheard);
  // Outside regular hours a price's own age says little, but one that stopped coming does.
  if (phase === "regular" && now !== null && now > stands) return oldWords(now);
  return unheard > silent ? oldWords(unheard) : null;
}

/**
 * Outside regular hours a price may stand for long, so it is not marked as old: the time it carries is shown instead, "7:58 PM" or "Dec 22",
 * once it is older than it may stand. Null where the data has no time.
 */
export function priceTime(age: number | null, phase: string | null, stands: number): string | null {
  if (age === null || !phase || phase === "regular" || age <= stands) return null;
  const at = new Date(Date.now() - age * 1000);
  const day = nyParts(at).date;
  return day === nyParts(new Date()).date ? at.toLocaleTimeString("en-US", { timeZone: "America/New_York", hour: "numeric", minute: "2-digit" }) : dayWords(day).slice(4);
}

/** What is wrong with a quote, in one or two words; null for a fresh one in real time. By the same rules as quoteWords. */
export function quoteMark(q: any, phase: string): string | null {
  if (q?.realtime === false) return "delayed";
  const age = typeof q?.age_s === "number" ? q.age_s : null;
  if (phase === "regular" && age === null) return "age unknown";
  if (phase === "regular" && age !== null && age > FRESH_S) return oldWords(age);
  return q?.realtime === true ? null : "not said";
}

export function readOf(range: Range, size: Size): { size: string; span: string } {
  if (isIntra(size)) return { size, span: PLAN[range].span };
  const span = DAY_SPANS.includes(PLAN[range].span) ? PLAN[range].span : "1 Y";
  return { size: "1d", span };
}

export function refreshOf(size: IntraSize): { size: string; span: string } {
  const span = INTRA_SPANS.find((s) => PROBED.some(([z, p]) => z === size && p === s)) as string;
  return { size, span };
}

export function probed(size: string, span: string): boolean {
  return PROBED.some(([z, p]) => z === size && p === span);
}

export function covers(held: string | undefined, need: string, order: string[]): boolean {
  return held !== undefined && order.indexOf(held) >= order.indexOf(need) && order.indexOf(need) >= 0;
}

export function mergeBars<T extends { time: number; q?: boolean }>(held: T[], fresh: T[]): T[] {
  if (!fresh.length) return held;
  const from = fresh[0].time;
  const to = fresh[fresh.length - 1].time;
  return [...held.filter((b) => b.time < from), ...fresh, ...held.filter((b) => b.q === true && b.time > to)];
}

export function dateOf(wall: number): string {
  return new Date(wall * 1000).toISOString().slice(0, 10);
}

export function dayOf(wall: number): string {
  return new Date((wall - 4 * 3600) * 1000).toISOString().slice(0, 10);
}

export function wallWords(wall: number): string {
  return new Date(wall * 1000).toISOString().slice(0, 16).replace("T", " ");
}

export function wallSecWords(wall: number): string {
  return new Date(wall * 1000).toISOString().slice(0, 19).replace("T", " ");
}

export function lagMinutes(lastUtc: number, sizeSecs: number, readAtUtc: number): number | null {
  const m = Math.round((readAtUtc - (lastUtc + sizeSecs)) / 60);
  return m > 0 ? m : null;
}

export interface Session {
  day: string;
  trading: boolean;
  close: string;
}

export function nyParts(at: Date): { date: string; hm: string; dow: number } {
  let y = "",
    m = "",
    d = "",
    h = "",
    min = "",
    wd = "";
  for (const x of NY_PARTS_FMT.formatToParts(at)) {
    if (x.type === "year") y = x.value;
    else if (x.type === "month") m = x.value;
    else if (x.type === "day") d = x.value;
    else if (x.type === "hour") h = x.value;
    else if (x.type === "minute") min = x.value;
    else if (x.type === "weekday") wd = x.value;
  }
  const dow = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].indexOf(wd);
  return { date: `${y}-${m}-${d}`, hm: `${h}:${min}`, dow };
}

export function inRegular(ms: number, s?: Session): boolean {
  const n = nyParts(new Date(ms));
  if (s && s.day === n.date) return s.trading && n.hm >= "09:30" && n.hm < s.close;
  return n.dow >= 1 && n.dow <= 5 && n.hm >= "09:30" && n.hm < "16:00";
}

/** Current US equity session phase in New York wall time (pre / regular / post / night / closed). */
export function sessionPhaseAt(ms: number, s?: Session): "pre" | "regular" | "post" | "night" | "closed" {
  const n = nyParts(new Date(ms));
  const today = s && s.day === n.date;
  const trading = today ? s!.trading : n.dow >= 1 && n.dow <= 5;
  const close = today ? s!.close : "16:00";
  if (trading) {
    if (n.hm >= "04:00" && n.hm < "09:30") return "pre";
    if (n.hm >= "09:30" && n.hm < close) return "regular";
    if (n.hm >= close && n.hm < "20:00") return "post";
    if (n.hm < "04:00" || (n.hm >= "20:00" && n.dow < 5)) return "night";
    return "closed";
  }
  if (n.dow === 0 && n.hm >= "20:00") return "night";
  return "closed";
}

export interface Trade {
  px: number;
  at: number;
}

export function regularTrade(q: any, s?: Session): Trade | null {
  const t = q?.trade_time;
  const today = typeof t === "number" && (!s || nyParts(new Date(t)).date === s.day);
  const tried: [unknown, unknown][] = today ? [[q?.last, t]] : [];
  for (const [p, at] of [...tried, [q?.regular_last, q?.regular_time]]) {
    const px = pos(p);
    if (px !== null && typeof at === "number" && inRegular(at, s)) return { px, at };
  }
  return null;
}

export function lastTrade(q: any): Trade | null {
  const px = pos(q?.last);
  return px !== null && typeof q?.trade_time === "number" ? { px, at: q.trade_time } : null;
}

export const QUIET_FROM = "08:20";
export const QUIET_TO = "09:35";

export function gatewayQuiet(at: Date, s?: Session): boolean {
  const n = nyParts(at);
  const trading = s && s.day === n.date ? s.trading : n.dow >= 1 && n.dow <= 5;
  return trading && n.hm >= QUIET_FROM && n.hm < QUIET_TO;
}

export function minuteReadDue(at: Date, s?: Session): boolean {
  const n = nyParts(at);
  if (s && s.day === n.date) return s.trading && n.hm >= QUIET_TO && n.hm < s.close;
  return n.dow >= 1 && n.dow <= 5 && n.hm >= QUIET_TO && n.hm < "16:00";
}

export const AFTER_CLOSE_MIN = 17;

export function addMinutes(hm: string, m: number): string {
  const [h, mm] = hm.split(":").map(Number);
  const t = h * 60 + mm + m;
  return `${String(Math.floor(t / 60)).padStart(2, "0")}:${String(t % 60).padStart(2, "0")}`;
}

export function tickDue(at: Date, s?: Session): boolean {
  const n = nyParts(at);
  const today = s && s.day === n.date;
  const trading = today ? s.trading : n.dow >= 1 && n.dow <= 5;
  const close = today ? s.close : "16:00";
  return trading && n.hm >= QUIET_TO && n.hm < addMinutes(close, AFTER_CLOSE_MIN);
}

export function intraIndex(bars: Pick<IBar, "time">[], range: Range): number {
  if (!bars.length) return -1;
  const last = dayOf(bars[bars.length - 1].time);
  let start: string;
  if (range === "1D" || range === "5D") {
    const want = range === "1D" ? 1 : 5;
    const days: string[] = [];
    for (let i = bars.length - 1; i >= 0 && days.length <= want; i--) {
      const d = dayOf(bars[i].time);
      if (days[days.length - 1] !== d) days.push(d);
    }
    start = days[Math.min(want, days.length) - 1];
  } else start = rangeStart(range, last);
  const i = bars.findIndex((b) => dayOf(b.time) >= start);
  return i < 0 ? bars.length - 1 : i;
}

function dayNumber(s: string): number {
  return Date.parse(s + "T00:00:00Z") / 86400000;
}

function bucketOf(time: string, size: DaySize): string {
  if (size === "1M") return time.slice(0, 7);
  const n = dayNumber(time);
  const dow = (new Date(n * 86400000).getUTCDay() + 6) % 7;
  return String(n - dow);
}

export function aggregate(daily: PBar[], size: DaySize): PBar[] {
  if (size === "1D") return daily;
  const out: PBar[] = [];
  let key = "";
  for (const b of daily) {
    const k = bucketOf(b.time, size);
    const last = out[out.length - 1];
    if (last && k === key) {
      last.high = Math.max(last.high, b.high);
      last.low = Math.min(last.low, b.low);
      last.close = b.close;
      if (typeof b.volume === "number") last.volume = (last.volume ?? 0) + b.volume;
    } else {
      key = k;
      out.push({ time: b.time, open: b.open, high: b.high, low: b.low, close: b.close, ...(typeof b.volume === "number" ? { volume: b.volume } : {}) });
    }
  }
  return out;
}

export function holdingIndex(bars: Pick<Bar, "time">[], time: string): number {
  if (!bars.length) return -1;
  let lo = 0;
  let hi = bars.length - 1;
  if (time < bars[0].time) return 0;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (bars[mid].time <= time) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

export function overlayOnBars(points: OverlayPoint[], bars: Pick<Bar, "time">[]): OverlayPoint[] {
  const byBar = new Map<number, OverlayPoint>();
  for (const p of points) {
    if (typeof p.value !== "number" || p.time < bars[0]?.time) continue;
    const i = holdingIndex(bars, p.time);
    const had = byBar.get(i);
    if (i >= 0 && (!had || had.time <= p.time)) byBar.set(i, { time: p.time, value: p.value });
  }
  return [...byBar.entries()].sort((a, b) => a[0] - b[0]).map(([i, p]) => ({ time: bars[i].time, value: p.value }));
}

export function heikinAshi(bars: Bar[]): Bar[] {
  const out: Bar[] = [];
  for (let i = 0; i < bars.length; i++) {
    const b = bars[i];
    const close = (b.open + b.high + b.low + b.close) / 4;
    const open = i === 0 ? (b.open + b.close) / 2 : (out[i - 1].open + out[i - 1].close) / 2;
    out.push({ time: b.time, open, high: Math.max(b.high, open, close), low: Math.min(b.low, open, close), close });
  }
  return out;
}

// Mirrors crates/strategies/src/indicators.rs so chart values match bot calculations.
export function sma(closes: number[], n: number): (number | null)[] {
  const out: (number | null)[] = closes.map(() => null);
  if (n === 0) return out;
  let sum = 0;
  for (let i = 0; i < closes.length; i++) {
    sum += closes[i];
    if (i >= n) sum -= closes[i - n];
    if (i + 1 >= n) out[i] = sum / n;
  }
  return out;
}

export function ema(closes: number[], n: number): (number | null)[] {
  const out: (number | null)[] = closes.map(() => null);
  if (n === 0 || closes.length < n) return out;
  const alpha = 2 / (n + 1);
  let e = closes.slice(0, n).reduce((a, b) => a + b, 0) / n;
  out[n - 1] = e;
  for (let i = n; i < closes.length; i++) {
    e = alpha * closes[i] + (1 - alpha) * e;
    out[i] = e;
  }
  return out;
}

export function rsi(closes: number[], n: number): (number | null)[] {
  const out: (number | null)[] = closes.map(() => null);
  if (n === 0 || closes.length <= n) return out;
  let gain = 0;
  let loss = 0;
  for (let i = 1; i <= n; i++) {
    const d = closes[i] - closes[i - 1];
    gain += Math.max(d, 0);
    loss += Math.max(-d, 0);
  }
  gain /= n;
  loss /= n;
  const value = (g: number, l: number) => (l === 0 ? 100 : 100 - 100 / (1 + g / l));
  out[n] = value(gain, loss);
  for (let i = n + 1; i < closes.length; i++) {
    const d = closes[i] - closes[i - 1];
    gain = (gain * (n - 1) + Math.max(d, 0)) / n;
    loss = (loss * (n - 1) + Math.max(-d, 0)) / n;
    out[i] = value(gain, loss);
  }
  return out;
}

export function bollinger(closes: number[], n = 20, k = 2): { mid: (number | null)[]; upper: (number | null)[]; lower: (number | null)[] } {
  const mid = sma(closes, n);
  const upper: (number | null)[] = closes.map(() => null);
  const lower: (number | null)[] = closes.map(() => null);
  for (let i = 0; i < closes.length; i++) {
    const m = mid[i];
    if (m === null) continue;
    let v = 0;
    for (let j = i + 1 - n; j <= i; j++) v += (closes[j] - m) ** 2;
    const sd = Math.sqrt(v / n);
    upper[i] = m + k * sd;
    lower[i] = m - k * sd;
  }
  return { mid, upper, lower };
}

export function macd(closes: number[], fast = 12, slow = 26, signal = 9): { macd: (number | null)[]; signal: (number | null)[]; hist: (number | null)[] } {
  const f = ema(closes, fast);
  const s = ema(closes, slow);
  const m = closes.map((_, i) => (f[i] !== null && s[i] !== null ? (f[i] as number) - (s[i] as number) : null));
  const first = m.findIndex((x) => x !== null);
  const sig: (number | null)[] = closes.map(() => null);
  if (first >= 0) {
    const e = ema(m.slice(first) as number[], signal);
    e.forEach((x, j) => (sig[first + j] = x));
  }
  const hist = m.map((x, i) => (x !== null && sig[i] !== null ? x - (sig[i] as number) : null));
  return { macd: m, signal: sig, hist };
}

function minusMonths(time: string, k: number): string {
  const [y, m, d] = time.split("-").map(Number);
  const t = new Date(Date.UTC(y, m - 1 - k, 1));
  const days = new Date(Date.UTC(t.getUTCFullYear(), t.getUTCMonth() + 1, 0)).getUTCDate();
  t.setUTCDate(Math.min(d, days));
  return t.toISOString().slice(0, 10);
}

export function rangeStart(range: Range, last: string): string {
  if (range === "YTD") return `${last.slice(0, 4)}-01-01`;
  const months = ({ "1D": 0, "5D": 0, "1M": 1, "3M": 3, "6M": 6, "1Y": 12, "5Y": 60, "10Y": 120 } as Record<string, number>)[range];
  return minusMonths(last, months);
}

export function rangeIndex(bars: Pick<Bar, "time">[], range: Range, size: DaySize): number {
  if (!bars.length) return -1;
  const start = rangeStart(range, bars[bars.length - 1].time);
  const i = holdingIndex(bars, start);
  if (size !== "1D" && range !== "YTD") return i;
  return bars[i].time < start ? Math.min(i + 1, bars.length - 1) : i;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** A New York time or a date in plain words, without the day where that is `by`'s own; null: only the day. */
export function whenWords(time: string | number, by: number | null = Number(time)): string {
  const iso = typeof time === "number" ? new Date(time * 1000).toISOString() : time;
  const day = `${MONTHS[Number(iso.slice(5, 7)) - 1]} ${Number(iso.slice(8, 10))}`;
  if (typeof time !== "number" || by === null) return day;
  const h = Number(iso.slice(11, 13));
  const clock = `${h % 12 || 12}:${iso.slice(14, 16)} ${h < 12 ? "AM" : "PM"}`;
  return Math.floor(time / 86400) === Math.floor(by / 86400) ? clock : `${day} ${clock}`;
}

export function weekWords(time: string, thisYear?: string): string {
  const monday = new Date(Number(bucketOf(time, "1W")) * 86400000).toISOString().slice(0, 10);
  const [y, m, d] = monday.split("-");
  return `week of ${MONTHS[Number(m) - 1]} ${Number(d)}${thisYear && y !== thisYear ? `, ${y}` : ""}`;
}

export function measure(a: { index: number; time: string; price: number }, b: { index: number; time: string; price: number }) {
  const change = b.price - a.price;
  const minute = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/;
  const minutes = minute.test(a.time) && minute.test(b.time)
    ? Math.abs(Math.round((Date.parse(b.time + ":00Z") - Date.parse(a.time + ":00Z")) / 60000))
    : undefined;
  return {
    change,
    pct: a.price ? (change / a.price) * 100 : 0,
    bars: Math.abs(b.index - a.index),
    days: Math.abs(Math.round(dayNumber(b.time.slice(0, 10)) - dayNumber(a.time.slice(0, 10)))),
    ...(minutes === undefined ? {} : { minutes }),
  };
}

export function measureWords(m: ReturnType<typeof measure>): string {
  let duration = `${m.days} day${m.days === 1 ? "" : "s"}`;
  if (m.minutes !== undefined && m.days === 0) {
    const n = m.minutes;
    duration = n < 60 ? `${n} min` : n % 60 === 0 ? `${n / 60}h` : `${Math.floor(n / 60)}h ${String(n % 60).padStart(2, "0")}m`;
  }
  const arrow = m.change > 0 ? "▲" : m.change < 0 ? "▼" : "■";
  return `${arrow} ${Math.abs(m.change).toFixed(2)} (${Math.abs(m.pct).toFixed(2)}%) · ${m.bars} bar${m.bars === 1 ? "" : "s"} · ${duration}`;
}

export function volumeWords(v: number | undefined): string {
  if (typeof v !== "number" || !Number.isFinite(v)) return "—";
  const a = Math.abs(v);
  if (a >= 1e9) return `${(v / 1e9).toFixed(2)}B`;
  if (a >= 1e6) return `${(v / 1e6).toFixed(2)}M`;
  if (a >= 1e3) return `${(v / 1e3).toFixed(0)}K`;
  return String(Math.round(v));
}

export type RelVolTier = "hot" | "warm" | "ok" | "low" | "none";

export function relativeVolume(vols: readonly number[], period = 20): (number | null)[] {
  const out: (number | null)[] = vols.map(() => null);
  const p = Math.max(1, Math.floor(period));
  for (let i = 1; i < vols.length; i++) {
    const cur = vols[i];
    if (typeof cur !== "number" || !Number.isFinite(cur) || cur < 0) continue;
    let sum = 0;
    let count = 0;
    const from = Math.max(0, i - p);
    for (let j = from; j < i; j++) {
      const v = vols[j];
      if (typeof v === "number" && Number.isFinite(v) && v >= 0) {
        sum += v;
        count++;
      }
    }
    if (count > 0 && sum > 0) {
      out[i] = cur / (sum / count);
    }
  }
  return out;
}

export function relVolTier(rvol: number | null | undefined): RelVolTier {
  if (typeof rvol !== "number" || !Number.isFinite(rvol) || rvol < 0) return "none";
  if (rvol >= 5) return "hot";
  if (rvol >= 2) return "warm";
  if (rvol >= 1) return "ok";
  return "low";
}

export function formatRelVol(rvol: number | null | undefined): string {
  if (typeof rvol !== "number" || !Number.isFinite(rvol) || rvol < 0) return "—";
  if (rvol >= 100) return `${Math.round(rvol)}x`;
  if (rvol >= 10) return `${rvol.toFixed(1)}x`;
  return `${rvol.toFixed(2).replace(/\.?0+$/, "")}x`;
}

export function priceWords(p: number | null | undefined): string {
  if (typeof p !== "number" || !Number.isFinite(p)) return "—";
  return p < 1 ? p.toFixed(4) : p.toFixed(2);
}

/** The lengths a chart can mark the prior high and low of, shortest first. */
export const PRIOR_KEYS = ["m1", "m5", "m15", "h1", "d1", "w1", "mo1"] as const;
export type PriorKey = (typeof PRIOR_KEYS)[number];
export const PRIOR: Record<PriorKey, { menu: string; name: string; secs: number }> = {
  m1: { menu: "1m", name: "1m", secs: 60 },
  m5: { menu: "5m", name: "5m", secs: 300 },
  m15: { menu: "15m", name: "15m", secs: 900 },
  h1: { menu: "1h", name: "1h", secs: 3600 },
  d1: { menu: "1 day", name: "day", secs: 86400 },
  w1: { menu: "1 week", name: "week", secs: 604800 },
  mo1: { menu: "1 month", name: "month", secs: 2592000 },
};

/** One read of candles inside the day. Times are New York wall seconds. */
export interface PriorRead {
  secs: number;
  bars: IBar[];
  /** Up to here nothing that traded is missing. */
  to: number;
  /** Pre-market and after hours are in it. */
  allHours: boolean;
  /** But not from 4 AM on: the source starts later. */
  startsLate?: boolean;
}
export interface PriorHeld {
  /** The clock, less what the source is late. Nothing after it counts. */
  now: number;
  /** The length of the candles shown. */
  step: number;
  reads: PriorRead[];
  daily: PBar[];
  dailyTo: number;
  /** Overnight trading (8 PM to 4 AM) counts: only where the chart shows it. */
  night: boolean;
  /** Trades day and night: crypto and futures. */
  round: boolean;
  /** The day of the last candle shown. */
  lastDay?: string;
  trading: (date: string) => boolean;
  /** The minute regular hours end that day. */
  close: (date: string) => number;
}
/** `regular`: only regular hours are known of it. */
export type PriorLevel = { high: number; low: number; regular?: true } | { why: string };

const DAY_SECS = 86400;
const PRE_START = 4 * 3600;
const REG_START = 9.5 * 3600;
const POST_END = 20 * 3600;
const wallAt = (date: string) => Date.parse(`${date}T00:00:00Z`) / 1000;
const addDays = (date: string, n: number) => dateOf(wallAt(date) + n * DAY_SECS);
const timeOfDay = (wall: number) => wall - Math.floor(wall / DAY_SECS) * DAY_SECS;
const isNight = (b: IBar) => b.sess === "night" || (b.sess === undefined && (timeOfDay(b.time) < PRE_START || timeOfDay(b.time) >= POST_END));

/** Whether anything that counts can have traded between two times. */
export function tradable(h: Pick<PriorHeld, "round" | "night" | "trading">, a: number, b: number): boolean {
  if (b <= a) return false;
  if (h.round || !Number.isFinite(a) || b - a > 10 * DAY_SECS) return true;
  for (let d = wallAt(dateOf(a)); d < b; d += DAY_SECS) {
    const on = h.trading(dateOf(d));
    if (on && a < d + POST_END && b > d + PRE_START) return true;
    if (h.night && ((on && a < d + PRE_START) || (b > d + POST_END && h.trading(dateOf(d + DAY_SECS))))) return true;
  }
  return false;
}

function highLow(bars: { high: number; low: number }[]): { high: number; low: number } | null {
  if (!bars.length) return null;
  let [high, low] = [-Infinity, Infinity];
  for (const b of bars) {
    if (b.high > high) high = b.high;
    if (b.low < low) low = b.low;
  }
  return Number.isFinite(high) && Number.isFinite(low) ? { high, low } : null;
}

const NOT_YET = "The newest candles are not read yet";
const NONE_DONE = "No finished";
const STARTS_LATER = "The candles held start later";

/** The last finished minutes or hour with a trade in it, in the same steps as the chart's own candles. */
function priorShort(h: PriorHeld, key: PriorKey): PriorLevel {
  const { secs, name } = PRIOR[key];
  const run = Math.floor(h.now / secs) * secs;
  const from = (r: PriorRead): PriorLevel => {
    if (tradable(h, r.to, run)) return { why: NOT_YET };
    let i = r.bars.length - 1;
    while (i >= 0 && (r.bars[i].time >= run || (!h.night && !h.round && isNight(r.bars[i])))) i--;
    if (i < 0) return { why: `${NONE_DONE} ${name} in the candles held` };
    const start = Math.floor(r.bars[i].time / secs) * secs;
    const day = Math.floor(start / DAY_SECS) * DAY_SECS;
    if (!r.allHours && !h.round && (start < day + REG_START || run > day + h.close(dateOf(day)) * 60)) return { why: "No pre-market or after hours in these candles" };
    if (r.bars[0].time > start) return { why: STARTS_LATER };
    const got: IBar[] = [];
    for (; i >= 0 && r.bars[i].time >= start; i--) if (h.night || h.round || !isNight(r.bars[i])) got.push(r.bars[i]);
    return highLow(got)!;
  };
  const fits = h.reads.filter((r) => r.bars.length && secs % r.secs === 0).map(from);
  return fits.find((x) => !("why" in x)) ?? fits[0] ?? { why: h.reads.some((r) => r.bars.length) ? "Can't be made from these candles" : "No candles inside the day held" };
}

/** Regular hours alone, from the daily candles or else from finer ones, and only where all of these days are held. */
function regularHours(h: PriorHeld, first: string, last: string): { high: number; low: number } | null {
  const end = h.close(last) * 60 + wallAt(last);
  if (h.daily.length && h.daily[0].time <= first && h.dailyTo >= end) {
    const own = h.daily.filter((b) => b.time >= first && b.time <= last);
    if (!own.some((b) => b.q)) return highLow(own);
  }
  if (h.round) return null;
  for (const r of h.reads) {
    if (r.secs > 1800 || !r.bars.length || r.bars[0].time > wallAt(first) + REG_START || r.to < end) continue;
    const own = r.bars.filter((b) => {
      const d = dateOf(b.time);
      return d >= first && d <= last && (b.sess ?? "regular") === "regular" && timeOfDay(b.time) >= REG_START && timeOfDay(b.time) < h.close(d) * 60;
    });
    if (!own.some((b) => b.q)) return highLow(own);
  }
  return null;
}

const tradingDay = (h: PriorHeld, d: string) => {
  for (let n = 0; n < 10 && !h.trading(d); n++) d = addDays(d, -1);
  return d;
};
/** The last trading day begun. */
export const priorDay = (h: PriorHeld): string => tradingDay(h, h.round ? dateOf(h.now) : dayOf(h.now));

function priorLong(h: PriorHeld, key: "d1" | "w1" | "mo1"): PriorLevel {
  const back = (d: string) => tradingDay(h, d);
  // The day shown: the last trading day begun, or a later night already on the chart.
  const clock = priorDay(h);
  const day = h.lastDay && h.lastDay > clock ? h.lastDay : clock;
  let [first, last] = ["", ""];
  if (key === "d1") first = last = back(addDays(day, -1));
  else {
    const start = key === "w1" ? addDays(day, -((new Date(wallAt(day) * 1000).getUTCDay() + 6) % 7)) : `${day.slice(0, 7)}-01`;
    last = back(addDays(start, -1));
    first = key === "w1" ? addDays(start, -7) : `${addDays(start, -1).slice(0, 7)}-01`;
    while (first < last && !h.trading(first)) first = addDays(first, 1);
  }
  if (key === "d1" && !h.round) {
    for (const r of h.reads) {
      if (!r.allHours || r.startsLate || r.secs > 3600 || !r.bars.length || r.bars[0].time > wallAt(last) + PRE_START) continue;
      if (tradable(h, r.to, wallAt(last) + (h.night ? DAY_SECS + PRE_START : POST_END))) continue;
      const own = r.bars.filter((b) => dayOf(b.time) === last && (h.night || !isNight(b)));
      const hl = own.some((b) => b.q) ? null : highLow(own);
      if (hl) return hl;
    }
  }
  const reg = regularHours(h, first, last);
  if (reg) return key === "d1" && !h.round ? { ...reg, regular: true } : reg;
  if (key === "d1") return { why: h.reads.some((r) => r.bars.length && r.bars[0].time <= wallAt(last) + REG_START) || h.round ? "The candles held don't cover that day" : "The candles held start after that day" };
  return { why: h.daily.length ? `The daily candles held don't cover that ${PRIOR[key].name}` : "No daily candles held" };
}

/** The high and the low of the last finished period of a length, or why they can't be known from what is held. */
export function priorPeriod(h: PriorHeld, key: PriorKey): PriorLevel {
  if (PRIOR[key].secs < h.step) return { why: "Shorter than the candles shown" };
  return key === "d1" || key === "w1" || key === "mo1" ? priorLong(h, key) : priorShort(h, key);
}

/** Which other candles would tell it: those of the days before, or daily ones. `allDay`: the source has pre-market and after hours from 4 AM on. */
export type PriorMore = "days" | "daily";
export function priorMore(h: PriorHeld, key: PriorKey, allDay: boolean): PriorMore | null {
  if (PRIOR[key].secs < h.step) return null;
  const x = priorPeriod(h, key);
  const why = "why" in x ? x.why : null;
  if (key === "w1" || key === "mo1") return why ? "daily" : null;
  const days = allDay && !h.round;
  if (key === "d1") return why ? (days ? "days" : "daily") : days && "regular" in x ? "days" : null;
  return why && (why === STARTS_LATER || why.startsWith(NONE_DONE)) ? "days" : null;
}
/** Known as soon as the chart's own next read is in. */
export const priorSoon = (x: PriorLevel): boolean => "why" in x && x.why === NOT_YET;

/** The next time one of these can change: its running period ends. */
export function priorNext(now: number, keys: Iterable<PriorKey>): number {
  let at = Infinity;
  for (const k of keys) {
    const { secs } = PRIOR[k];
    at = Math.min(at, secs < DAY_SECS ? (Math.floor(now / secs) + 1) * secs : (Math.floor((now - PRE_START) / DAY_SECS) + 1) * DAY_SECS + PRE_START);
  }
  return at;
}

/**
 * Rolling average volume per minute over the last `windowMins` minutes ending at `bars[idx]`.
 * Works on any intraday timeframe whose bar length is <= `windowMins` minutes.
 */
export function rollingAvgVolPerMin(
  bars: readonly { time: number | string; utc?: number; volume?: number }[],
  idx: number,
  barSec: number,
  windowMins: number,
): number | null {
  const windowSec = windowMins * 60;
  if (!(barSec > 0) || barSec > windowSec || idx < 0 || idx >= bars.length) return null;
  const utcOf = (b: { time: number | string; utc?: number }): number => {
    if (typeof b.utc === "number" && Number.isFinite(b.utc)) return b.utc;
    if (typeof b.time === "number" && Number.isFinite(b.time)) return b.time;
    return NaN;
  };
  const endUtc = utcOf(bars[idx]);
  if (!Number.isFinite(endUtc)) return null;
  const cutoff = endUtc - windowSec;
  let sum = 0;
  let haveVol = false;
  let earliestUtc = endUtc;
  for (let k = idx; k >= 0; k--) {
    const t = utcOf(bars[k]);
    if (!Number.isFinite(t)) continue;
    if (t <= cutoff) break;
    if (t > endUtc) continue;
    if (t < earliestUtc) earliestUtc = t;
    const v = bars[k].volume;
    if (typeof v === "number" && Number.isFinite(v) && v >= 0) {
      sum += v;
      haveVol = true;
    }
  }
  if (!haveVol) return null;
  const firstUtc = utcOf(bars[0]);
  const availableMins = Number.isFinite(firstUtc) ? (endUtc - firstUtc + barSec) / 60 : windowMins;
  const spanMins = Math.min(windowMins, Math.max(barSec / 60, availableMins));
  return spanMins > 0 ? sum / spanMins : null;
}
