export interface SrBar {
  high: number;
  low: number;
  close: number;
}

export interface SrOpts {
  count: number;
  lookback: number;
  closeness: number;
}

export interface SrZone {
  side: "R" | "S";
  lo: number;
  hi: number;
  touches: number;
  strength: number;
}

export const SR_COUNTS = [1, 2, 3, 4, 5] as const;
export const SR_LOOKBACKS = [50, 100, 200, 300, 500] as const;
export const SR_CLOSENESS = [0.25, 0.5, 0.75, 1] as const;
export const SR_DEFAULTS: SrOpts = { count: 3, lookback: 200, closeness: 0.5 };
export const SR_PIVOT = 2;
export const SR_ATR = 14;
export const SR_MIN_TOUCHES = 2;

export const SR_HELP =
  "S/R zones, from the chart's own bars at its bar size, worked out again on each new bar. " +
  "Builder defaults, not a tested rule: a swing is a bar whose high (or low) beats the 2 bars each side; " +
  "swings within the closeness (times the 14-bar ATR) of each other make one zone; a zone needs 2 touches. " +
  "The nearest zones above the last close are red, below it green, shaded darker with more touches and recent ones. " +
  "Hover a zone's right edge for its range and touches. Kept on this device and used at once.";

export function srAtr(bars: SrBar[], n = SR_ATR): number {
  if (bars.length < 2) return 0;
  const from = Math.max(1, bars.length - n);
  let sum = 0;
  for (let i = from; i < bars.length; i++) {
    const pc = bars[i - 1].close;
    sum += Math.max(bars[i].high - bars[i].low, Math.abs(bars[i].high - pc), Math.abs(bars[i].low - pc));
  }
  return sum / (bars.length - from);
}

export function srSwings(bars: SrBar[], k = SR_PIVOT): { price: number; at: number }[] {
  const out: { price: number; at: number }[] = [];
  for (let i = k; i < bars.length - k; i++) {
    let hi = true;
    let lo = true;
    for (let j = 1; j <= k; j++) {
      if (!(bars[i].high > bars[i - j].high && bars[i].high >= bars[i + j].high)) hi = false;
      if (!(bars[i].low < bars[i - j].low && bars[i].low <= bars[i + j].low)) lo = false;
    }
    if (hi) out.push({ price: bars[i].high, at: i });
    if (lo) out.push({ price: bars[i].low, at: i });
  }
  return out;
}

export function srZones(all: SrBar[], opts: SrOpts = SR_DEFAULTS): SrZone[] {
  const bars = all.slice(Math.max(0, all.length - opts.lookback)).filter((b) => Number.isFinite(b.high) && Number.isFinite(b.low) && Number.isFinite(b.close));
  if (bars.length < 2 * SR_PIVOT + 1) return [];
  const last = bars[bars.length - 1].close;
  const tol = opts.closeness * srAtr(bars);
  if (!(tol > 0)) return [];
  const pts = srSwings(bars).sort((a, b) => a.price - b.price);
  const groups: { price: number; at: number }[][] = [];
  for (const p of pts) {
    const g = groups[groups.length - 1];
    if (g && p.price - g[0].price <= tol) g.push(p);
    else groups.push([p]);
  }
  const zones = groups
    .filter((g) => g.length >= SR_MIN_TOUCHES)
    .map((g) => {
      const lo = g[0].price;
      const hi = g[g.length - 1].price;
      const recent = Math.max(...g.map((p) => p.at)) / (bars.length - 1);
      return { side: (lo + hi) / 2 > last ? "R" : "S", lo, hi, touches: g.length, score: g.length + recent } as SrZone & { score: number };
    });
  const res = zones.filter((z) => z.side === "R").sort((a, b) => a.lo - b.lo).slice(0, opts.count);
  const sup = zones.filter((z) => z.side === "S").sort((a, b) => b.hi - a.hi).slice(0, opts.count);
  const shown = [...res, ...sup];
  const top = Math.max(0, ...shown.map((z) => z.score));
  return shown.map(({ side, lo, hi, touches, score }) => ({ side, lo, hi, touches, strength: top > 0 ? score / top : 0 }));
}

const OPTS_KEY = "chart.sr.opts";
const heard = new Set<() => void>();

const isOpts = (v: unknown): v is SrOpts => {
  const o = v as Partial<SrOpts> | null;
  return (
    !!o &&
    (SR_COUNTS as readonly number[]).includes(o.count as number) &&
    (SR_LOOKBACKS as readonly number[]).includes(o.lookback as number) &&
    (SR_CLOSENESS as readonly number[]).includes(o.closeness as number)
  );
};

let held: SrOpts | null = null;
let storageFailed = false;

export function loadSrOpts(): SrOpts {
  try {
    const raw = localStorage.getItem(OPTS_KEY);
    if (raw === null && storageFailed && held) return { ...held };
    const v = JSON.parse(raw ?? "null");
    return isOpts(v) ? { ...v } : { ...SR_DEFAULTS };
  } catch {
    return { ...(held ?? SR_DEFAULTS) };
  }
}

export function saveSrOpts(next: SrOpts) {
  if (!isOpts(next)) return;
  held = { ...next };
  try {
    localStorage.setItem(OPTS_KEY, JSON.stringify(next));
    storageFailed = false;
  } catch {
    storageFailed = true;
  }
  for (const fn of heard) fn();
}

export function onSrOpts(fn: () => void): () => void {
  heard.add(fn);
  return () => heard.delete(fn);
}
