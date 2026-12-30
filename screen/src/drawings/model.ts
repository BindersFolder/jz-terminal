import { holdingIndex } from "../chartdata";

export type Kind = "level" | "trendline" | "box" | "note";
export type Author = "jeszie" | "claude" | "scan" | "bot";

export const KINDS: Kind[] = ["level", "trendline", "box", "note"];
export const TIMEFRAME = "1D";
export const INTRA_TIMEFRAME = "INTRA";
export const TEXT_MAX = 200;
export const SNAP_PX = 8;

export interface Point {
  time: string;
  price: number;
}

export interface Drawing {
  id: number;
  symbol: string;
  timeframe: string;
  kind: Kind;
  points: Point[];
  text: string;
  author: Author;
  created_at: string;
  updated_at: string;
  watch_id: null | number | string;
  src: string;
  hidden?: boolean;
}

export interface Draft {
  kind: Kind;
  points: Point[];
  text: string;
}

export interface OverlayPoint {
  time: string;
  value: number;
}

export interface Overlay {
  name: string;
  strategy: string;
  kind: "line" | "level";
  points?: OverlayPoint[];
  price?: number;
  src: string;
}

export interface Bar {
  time: string;
  open: number;
  high: number;
  low: number;
  close: number;
}

export function pointCount(kind: Kind): number {
  return kind === "trendline" || kind === "box" ? 2 : 1;
}

export const KIND_NAME: Record<Kind, string> = { level: "Level", trendline: "Line", box: "Box", note: "Note" };

export function authorLabel(a: string): string {
  if (a === "claude") return "Claude's";
  if (a === "scan") return "scan";
  if (a === "bot") return "bot";
  return a === "jeszie" ? "yours" : a;
}

export function editable(d: Pick<Drawing, "author">): boolean {
  return d.author === "jeszie";
}

export function dateOk(s: unknown): boolean {
  if (typeof s !== "string" || !/^\d{4}-\d{2}-\d{2}$/.test(s)) return false;
  const d = new Date(s + "T00:00:00Z");
  return !Number.isNaN(d.getTime()) && d.toISOString().slice(0, 10) === s;
}

export function intraTimeOk(s: unknown): boolean {
  if (typeof s !== "string" || !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(s)) return false;
  const d = new Date(s + ":00Z");
  return !Number.isNaN(d.getTime()) && d.toISOString().slice(0, 16) === s;
}

export function timeOk(s: unknown, timeframe = TIMEFRAME): boolean {
  return timeframe === INTRA_TIMEFRAME ? intraTimeOk(s) : dateOk(s);
}

export function timeMs(s: string): number {
  if (s.length === 10) return Date.parse(s + "T00:00:00Z");
  if (s.length === 16) return Date.parse(s + ":00Z");
  return NaN;
}

export function formatPointTime(s: string): string {
  return s.replace("T", " ");
}

export function capProblem(count: number, cap: number): string | null {
  if (count >= cap) return `This symbol already has ${count} drawings, the most it can hold (${cap}). Delete one to draw another.`;
  return null;
}

export function drawingProblems(d: Draft, limit?: { count: number; cap: number }, timeframe = TIMEFRAME): string[] {
  const out: string[] = [];
  if (!KINDS.includes(d.kind)) out.push(`"${String(d.kind)}" is not a kind of drawing (level, trendline, box or note).`);
  else if (!Array.isArray(d.points) || d.points.length !== pointCount(d.kind))
    out.push(`A ${d.kind} takes ${pointCount(d.kind)} point${pointCount(d.kind) === 1 ? "" : "s"}.`);
  for (const p of Array.isArray(d.points) ? d.points : []) {
    if (typeof p?.price !== "number" || !Number.isFinite(p.price) || p.price <= 0) out.push("Each price must be a number above $0.");
    if (!timeOk(p?.time, timeframe)) {
      const expected = timeframe === INTRA_TIMEFRAME ? "a time written YYYY-MM-DDTHH:MM" : "a date written YYYY-MM-DD";
      out.push(`"${String(p?.time)}" is not ${expected}.`);
    }
  }
  if (typeof d.text !== "string") out.push("The text must be text.");
  else if ([...d.text].length > TEXT_MAX) out.push(`The text is ${[...d.text].length} characters; the most is ${TEXT_MAX}.`);
  if (limit) {
    const c = capProblem(limit.count, limit.cap);
    if (c) out.push(c);
  }
  return [...new Set(out)];
}

export function cents(p: number): number {
  return Math.round(p * 100) / 100;
}

export function snap(
  pointerPrice: number,
  pointerY: number,
  bar: Bar | null | undefined,
  priceToY: (p: number) => number | null,
  px = SNAP_PX,
): { price: number; snapped: null | "open" | "high" | "low" | "close" } {
  let best: { price: number; snapped: "open" | "high" | "low" | "close"; dist: number } | null = null;
  if (bar) {
    for (const k of ["open", "high", "low", "close"] as const) {
      const y = priceToY(bar[k]);
      if (y === null || !Number.isFinite(y)) continue;
      const dist = Math.abs(y - pointerY);
      if (dist <= px && (!best || dist < best.dist)) best = { price: bar[k], snapped: k, dist };
    }
  }
  if (best) return { price: best.price, snapped: best.snapped };
  return { price: cents(pointerPrice), snapped: null };
}

function dayNumber(s: string): number {
  return Date.parse(s + "T00:00:00Z") / 86400000;
}

export function indexOfDate(bars: Pick<Bar, "time">[], time: string): number {
  if (time.length === 16) return holdingIndex(bars, time);
  if (!bars.length) return -1;
  const t = dayNumber(time);
  if (!Number.isFinite(t)) return bars.length - 1;
  let best = 0;
  let bestDist = Infinity;
  for (let i = 0; i < bars.length; i++) {
    const dist = Math.abs(dayNumber(bars[i].time) - t);
    if (dist < bestDist) {
      best = i;
      bestDist = dist;
    }
    if (dist === 0) break;
  }
  return best;
}

export function priceAtIndex(points: Point[], bars: Pick<Bar, "time">[], index: number): number | null {
  if (points.length !== 2 || !bars.length) return null;
  const i1 = indexOfDate(bars, points[0].time);
  const i2 = indexOfDate(bars, points[1].time);
  if (i1 === i2) return points[1].price;
  return points[0].price + ((points[1].price - points[0].price) * (index - i1)) / (i2 - i1);
}

export function priceAtLatest(points: Point[], bars: Pick<Bar, "time">[]): number | null {
  return priceAtIndex(points, bars, bars.length - 1);
}

export function upsert(list: Drawing[], d: Drawing): Drawing[] {
  const i = list.findIndex((x) => x.id === d.id);
  if (i < 0) return [...list, d];
  const out = list.slice();
  out[i] = d;
  return out;
}

export function removeById(list: Drawing[], id: number): Drawing[] {
  return list.filter((x) => x.id !== id);
}

export function findById(list: Drawing[], id: number | null): Drawing | undefined {
  return id === null ? undefined : list.find((x) => x.id === id);
}

export function pricesOf(d: Pick<Drawing, "kind" | "points">, bars: Pick<Bar, "time">[]): [string, number][] {
  const p = d.points;
  if (d.kind === "level" || d.kind === "note") return p[0] ? [["at", p[0].price]] : [];
  if (d.kind === "box") {
    if (p.length < 2) return [];
    return [
      ["top", Math.max(p[0].price, p[1].price)],
      ["bottom", Math.min(p[0].price, p[1].price)],
    ];
  }
  if (p.length < 2) return [];
  const out: [string, number][] = [
    [formatPointTime(p[0].time), p[0].price],
    [formatPointTime(p[1].time), p[1].price],
  ];
  if (p[0].time.length === 16) {
    if (!bars.length) return out;
    const [a, b] = p.map((point) => timeMs(point.time));
    if (!(Math.min(a, b) >= timeMs(bars[0].time) && Math.max(a, b) <= timeMs(bars[bars.length - 1].time) + 3600_000)
        || indexOfDate(bars, p[0].time) === indexOfDate(bars, p[1].time)) return out;
  }
  const now = priceAtLatest(p, bars);
  if (now !== null && bars.length) out.push([`latest bar ${formatPointTime(bars[bars.length - 1].time)}`, cents(now)]);
  return out;
}
