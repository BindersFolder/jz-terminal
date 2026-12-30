import { describe, expect, it } from "vitest";
import {
  baseSizeForCustomTf,
  buildSecondBars,
  combineBackfillAndLiveTicks,
  extendSessionVwap,
  formatUtcDay,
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
  toEpochSec,
  type OhlcBar,
} from "../src/qtseries";

function sampleBars(count = 40): OhlcBar[] {
  const start = Date.UTC(2026, 11, 16, 14, 30, 0) / 1000;
  const out: OhlcBar[] = [];
  let px = 100;
  for (let i = 0; i < count; i++) {
    const wave = Math.sin(i * 0.45) * 1.4 + (i % 5 === 0 ? 1.8 : -0.4);
    const open = px;
    const close = Number((px + wave).toFixed(2));
    const high = Number((Math.max(open, close) + 0.6).toFixed(2));
    const low = Number((Math.min(open, close) - 0.5).toFixed(2));
    px = close;
    out.push({
      time: start + i * 60,
      open,
      high,
      low,
      close,
      volume: 1000 + i * 25,
    });
  }
  return out;
}

describe("qtseries custom timeframes & transformed series", () => {
  it("parses valid custom timeframes and rejects invalid inputs", () => {
    expect(parseCustomTf("90m")).toEqual({ n: 90, unit: "m", seconds: 5400, label: "90m" });
    expect(parseCustomTf("2h")).toEqual({ n: 2, unit: "h", seconds: 7200, label: "2h" });
    expect(parseCustomTf("3d")).toEqual({ n: 3, unit: "D", seconds: 259200, label: "3D" });
    expect(parseCustomTf("2w")).toEqual({ n: 2, unit: "W", seconds: 1209600, label: "2W" });
    expect(parseCustomTf("M")).toEqual({ n: 1, unit: "M", seconds: 2592000, label: "1M" });

    expect(parseCustomTf("")).toBeNull();
    expect(parseCustomTf("0m")).toBeNull();
    expect(parseCustomTf("2000m")).toBeNull();
    expect(parseCustomTf("5x")).toBeNull();
  });

  it("picks the coarsest matching base fetch size for a custom timeframe", () => {
    expect(baseSizeForCustomTf("2m")).toBe("1m");
    expect(baseSizeForCustomTf("10m")).toBe("5m");
    expect(baseSizeForCustomTf("90m")).toBe("15m");
    expect(baseSizeForCustomTf("4h")).toBe("1h");
    expect(baseSizeForCustomTf("3D")).toBe("1D");
  });

  it("resamples 1m bars into 5m buckets and daily date bars into 2D/1W buckets", () => {
    const start = Math.floor(Date.UTC(2026, 11, 16, 15, 0, 0) / 1000);
    const bars: OhlcBar[] = [
      { time: start, open: 10, high: 12, low: 9, close: 11, volume: 100 },
      { time: start + 60, open: 11, high: 14, low: 10, close: 13, volume: 200 },
      { time: start + 300, open: 13, high: 15, low: 12, close: 14, volume: 50 },
    ];
    const res = resampleBars(bars, "5m");
    expect(res).toHaveLength(2);
    expect(res[0]).toMatchObject({ time: start, open: 10, high: 14, low: 9, close: 13, volume: 300 });
    expect(res[1]).toMatchObject({ time: start + 300, open: 13, high: 15, low: 12, close: 14, volume: 50 });

    const daily: OhlcBar[] = [
      { time: "2026-12-14", open: 50, high: 52, low: 49, close: 51, volume: 10 },
      { time: "2026-12-15", open: 51, high: 55, low: 50, close: 54, volume: 20 },
    ];
    const weekly = resampleBars(daily, "1W");
    expect(weekly).toHaveLength(1);
    expect(weekly[0].time).toBe("2026-12-14");
    expect(weekly[0]).toMatchObject({ open: 50, high: 55, low: 49, close: 54, volume: 30 });
    expect(formatUtcDay(toEpochSec("2026-12-14"))).toBe("2026-12-14");
  });

  it("builds valid monotonic series for renko, lineBreak, rangeBars, kagi, and pointFigure", () => {
    const bars = sampleBars(45);
    for (const [name, out] of [
      ["renko", renko(bars)],
      ["lineBreak", lineBreak(bars)],
      ["rangeBars", rangeBars(bars)],
      ["kagi", kagi(bars)],
      ["pointFigure", pointFigure(bars)],
    ] as const) {
      expect(out.length, name).toBeGreaterThan(0);
      for (let i = 0; i < out.length; i++) {
        const b = out[i];
        expect(Number.isFinite(b.time), name).toBe(true);
        expect(Number.isFinite(b.open), name).toBe(true);
        expect(Number.isFinite(b.high), name).toBe(true);
        expect(Number.isFinite(b.low), name).toBe(true);
        expect(Number.isFinite(b.close), name).toBe(true);
        if (i > 0) expect(b.time, `${name} monotonic`).toBeGreaterThan(out[i - 1].time);
      }
    }
  });

  it("parses second-level timeframes (1s..300s), builds OHLCV second bars, and merges monotonically with 1m context", () => {
    expect(parseCustomTf("1s")).toEqual({ n: 1, unit: "s", seconds: 1, label: "1s" });
    expect(parseCustomTf("5s")).toEqual({ n: 5, unit: "s", seconds: 5, label: "5s" });
    expect(parseCustomTf("15s")).toEqual({ n: 15, unit: "s", seconds: 15, label: "15s" });
    expect(parseCustomTf("30s")).toEqual({ n: 30, unit: "s", seconds: 30, label: "30s" });
    expect(parseCustomTf("301s")).toBeNull();
    expect(isSecondTf("5s")).toBe(true);
    expect(isSecondTf("1m")).toBe(false);
    expect(baseSizeForCustomTf("5s")).toBe("1m");

    const baseWall = 1766064600; // 10:30:00 NY wall
    const baseUtc = baseWall + 5 * 3600;
    const secBars = buildSecondBars(
      [
        { wall: baseWall + 2, utc: baseUtc + 2, px: 100, vol: 10 },
        { wall: baseWall + 4, utc: baseUtc + 4, px: 103, vol: 15 },
        { wall: baseWall + 1, utc: baseUtc + 1, px: 99, vol: 5 },
        { wall: baseWall + 6, utc: baseUtc + 6, px: 102, vol: 20 },
      ],
      5,
    );
    expect(secBars).toHaveLength(2);
    expect(secBars[0]).toMatchObject({ time: baseWall, open: 99, high: 103, low: 99, close: 103, volume: 30, q: true });
    expect(secBars[1]).toMatchObject({ time: baseWall + 5, open: 102, high: 102, low: 102, close: 102, volume: 20, q: true });

    const mins: OhlcBar[] = [
      { time: baseWall - 120, open: 95, high: 97, low: 94, close: 96, volume: 500 },
      { time: baseWall - 60, open: 96, high: 98, low: 95, close: 97, volume: 400 },
      { time: baseWall, open: 97, high: 99, low: 97, close: 98, volume: 300 },
    ];
    const merged = mergeSecondContext(mins, secBars);
    expect(merged.map((b) => b.time)).toEqual([baseWall - 120, baseWall - 60, baseWall, baseWall + 5]);
    for (let i = 1; i < merged.length; i++) {
      expect(Number(merged[i].time)).toBeGreaterThan(Number(merged[i - 1].time));
    }
  });

  it("rejects stale prior-day ticks in mergeSecondContext, keeps up to 390 context bars, and extends VWAP across 4:00 ET reset", () => {
    // 2026-12-18 09:30 NY wall (~14:30 UTC - 5h -> represented as wall seconds here)
    const todayBase = Date.UTC(2026, 11, 18, 9, 30, 0) / 1000;
    const yesterday = todayBase - 86_400;
    const mins: OhlcBar[] = [];
    for (let i = 0; i < 410; i++) {
      mins.push({
        time: todayBase + i * 60,
        open: 10 + i * 0.01,
        high: 10.1 + i * 0.01,
        low: 9.9 + i * 0.01,
        close: 10.05 + i * 0.01,
        volume: 100,
        vwap: 10 + i * 0.008,
      });
    }
    // Without allowBeforeLastHist: stale tick from yesterday AND tick older than last minute are dropped.
    const lastMin = Number(mins[mins.length - 1].time);
    const staleSec: OhlcBar[] = [
      { time: yesterday + 30, open: 1.4, high: 1.4, low: 1.4, close: 1.4, volume: 10 },
      { time: lastMin - 60, open: 9, high: 9, low: 9, close: 9, volume: 10 },
      { time: lastMin + 30, open: 15, high: 15.2, low: 14.9, close: 15.1, volume: 200 },
    ];
    const mergedStrict = mergeSecondContext(mins, staleSec, 390, { allowBeforeLastHist: false });
    expect(mergedStrict.length).toBe(391);
    expect(mergedStrict[0].time).toBe(mins[410 - 390].time);
    expect(mergedStrict.at(-1)).toMatchObject({ time: lastMin + 30, close: 15.1 });
    // VWAP must be extended onto the live second bar instead of stopping at mins.
    expect(typeof mergedStrict.at(-1)!.vwap).toBe("number");
    expect(mergedStrict.at(-1)!.vwap!).toBeGreaterThan(10);

    // With allowBeforeLastHist: true (historical trade backfill), yesterday's bars are still rejected,
    // while same-day earlier second bars replace overlapping tail minutes safely.
    const mergedBackfill = mergeSecondContext(
      mins.slice(-20),
      [
        { time: yesterday + 100, open: 1.4, high: 1.4, low: 1.4, close: 1.4, volume: 5 },
        { time: lastMin - 30, open: 14.0, high: 14.1, low: 13.9, close: 14.05, volume: 50 },
        { time: lastMin + 5, open: 14.05, high: 14.2, low: 14.0, close: 14.15, volume: 60 },
      ],
      390,
      { allowBeforeLastHist: true },
    );
    expect(mergedBackfill.some((b) => Number(b.time) < todayBase)).toBe(false);
    expect(mergedBackfill.at(-2)!.time).toBe(lastMin - 30);
    expect(mergedBackfill.at(-1)!.time).toBe(lastMin + 5);

    // extendSessionVwap resets cumulative VWAP at 04:00 NY and preserves/re-anchors server VWAP.
    const d1Late = Date.UTC(2026, 11, 17, 19, 55, 0) / 1000;
    const d2Pre = Date.UTC(2026, 11, 18, 4, 0, 0) / 1000;
    const sessionBars: OhlcBar[] = [
      { time: d1Late, open: 100, high: 100, low: 100, close: 100, volume: 1000, vwap: 90 },
      { time: d2Pre, open: 20, high: 22, low: 18, close: 20, volume: 100 },
      { time: d2Pre + 30, open: 24, high: 24, low: 24, close: 24, volume: 100 },
    ];
    extendSessionVwap(sessionBars);
    expect(sessionBars[0].vwap).toBe(90);
    expect(sessionBars[1].vwap).toBeCloseTo(20, 6);
    expect(sessionBars[2].vwap).toBeCloseTo(22, 6);
  });

  it("orders same-second ticks by milliseconds, deduplicates tick refreshes, and avoids double-counting live ticks", () => {
    const baseWall = Date.UTC(2026, 11, 18, 13, 2, 0) / 1000;
    const baseMs = Date.UTC(2026, 11, 18, 18, 2, 0); // 13:02:00 EST

    // Out-of-order millisecond timestamps within the exact same whole second (baseWall + 1)
    const bars = buildSecondBars(
      [
        { wall: baseWall + 1, utc: baseWall + 5 * 3600 + 1, ms: baseMs + 1900, px: 3.74, vol: 40 },
        { wall: baseWall + 1, utc: baseWall + 5 * 3600 + 1, ms: baseMs + 1100, px: 3.71, vol: 10 },
        { wall: baseWall + 1, utc: baseWall + 5 * 3600 + 1, ms: baseMs + 1500, px: 3.76, vol: 20 },
      ],
      30,
    );
    expect(bars).toHaveLength(1);
    expect(bars[0]).toMatchObject({ time: baseWall, open: 3.71, high: 3.76, low: 3.71, close: 3.74, volume: 70 });

    // mergeTickBackfill preserves older same-day ticks before minIn, drops prior-day ticks, and replaces the overlap cleanly
    const prev = [
      { wall: baseWall - 86_400, utc: 1, ms: baseMs - 86_400_000, px: 2.0, vol: 500 },
      { wall: baseWall, utc: 2, ms: baseMs, px: 3.7, vol: 100 },
      { wall: baseWall + 5, utc: 3, ms: baseMs + 5000, px: 3.75, vol: 50 },
    ];
    const incoming = [
      { wall: baseWall + 5, utc: 3, ms: baseMs + 5000, px: 3.75, vol: 50 },
      { wall: baseWall + 31, utc: 4, ms: baseMs + 31_000, px: 3.8, vol: 200 },
    ];
    const merged = mergeTickBackfill(prev, incoming);
    expect(merged.map((t) => [t.ms, t.vol])).toEqual([
      [baseMs, 100],
      [baseMs + 5000, 50],
      [baseMs + 31_000, 200],
    ]);

    // combineBackfillAndLiveTicks drops live quote polls at or before max backfill ms
    const combined = combineBackfillAndLiveTicks(merged, [
      { wall: baseWall + 31, utc: 4, ms: baseMs + 31_000, px: 3.79, vol: 0 },
      { wall: baseWall + 35, utc: 5, ms: baseMs + 35_000, px: 3.82, vol: 0 },
    ]);
    expect(combined.map((t) => [t.ms, t.px, t.vol])).toEqual([
      [baseMs, 3.7, 100],
      [baseMs + 5000, 3.75, 50],
      [baseMs + 31_000, 3.8, 200],
      [baseMs + 35_000, 3.82, 0],
    ]);
  });
});
