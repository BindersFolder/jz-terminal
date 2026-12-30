// The replay's clock: how fast time runs, and where it goes next.

import { spanAt, type Span } from "./engine";

const SPEEDS = [1, 2, 5, 10, 30, 60, 120, 300, 600, 1800, 3600, 14400, 86400, 604800];
const UNITS: [number, string][] = [[604800, "week"], [86400, "day"], [3600, "hour"], [60, "minute"], [1, "second"]];

/** The speeds for candles of this many seconds: up to one candle a second, so each can be seen forming. */
export const speedsFor = (barSecs: number) => SPEEDS.filter((s) => s <= Math.max(60, barSecs));

/** What a replay starts with: about ten seconds a candle, as in JZ Charts. */
export function usualSpeed(barSecs: number): number {
  const off = (s: number) => Math.abs(Math.log((s * 10) / barSecs));
  return speedsFor(barSecs).reduce((a, b) => (off(b) < off(a) ? b : a));
}

/** "10x · 10 seconds a second" */
export function speedWords(speed: number): string {
  if (speed === 1) return "1x · real time";
  const [secs, unit] = UNITS.find(([n]) => speed >= n && speed % n === 0)!;
  const n = speed / secs;
  return `${speed}x · ${n} ${unit}${n === 1 ? "" : "s"} a second`;
}

/** The moment `by` ms after `now`. It stops at a candle's close, and goes over a stretch without candles to the next one. */
export function forward(list: Span[], now: number, by: number, end: number): number {
  const to = now + by,
    i = spanAt(list, to);
  if (i >= 0 && to <= list[i].closeAt) return Math.min(to, end);
  if (i >= 0 && now < list[i].closeAt) return list[i].closeAt;
  return Math.min(list[i + 1]?.start ?? end, end);
}
