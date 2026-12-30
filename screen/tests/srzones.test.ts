import { describe, expect, it, vi } from "vitest";
import { SR_DEFAULTS, loadSrOpts, onSrOpts, saveSrOpts, srZones, type SrBar } from "../src/srzones";

const bars = (mids: number[]): SrBar[] => mids.map((m) => ({ high: m + 0.5, low: m - 0.5, close: m }));
const steps = (from: number, to: number, by: number) => {
  const out: number[] = [];
  for (let v = from; by > 0 ? v <= to : v >= to; v += by) out.push(v);
  return out;
};

describe("S/R zones", () => {
  it("a double top makes one resistance zone", () => {
    const mids = [...steps(100, 110, 1), ...steps(109, 104, -1), 105, 106, 107, 108, 109, 110.1, ...steps(109, 98, -1)];
    const z = srZones(bars(mids));
    expect(z).toHaveLength(1);
    expect(z[0].side).toBe("R");
    expect(z[0].touches).toBe(2);
    expect(z[0].lo).toBeCloseTo(110.5);
    expect(z[0].hi).toBeCloseTo(110.6);
  });

  it("a range makes one support and one resistance", () => {
    const leg = [...steps(100, 110, 2), ...steps(108, 102, -2)];
    const mids = [...leg, ...leg, ...leg, 100, 102, 104];
    const z = srZones(bars(mids));
    expect(z.map((x) => x.side).sort()).toEqual(["R", "S"]);
    const r = z.find((x) => x.side === "R")!;
    const s = z.find((x) => x.side === "S")!;
    expect(r.lo).toBeCloseTo(110.5);
    expect(r.touches).toBe(3);
    expect(s.hi).toBeCloseTo(99.5);
    expect(s.touches).toBeGreaterThanOrEqual(2);
  });

  it("a gap leaves no zone inside it", () => {
    const low = [100, 102, 104, 102, 100, 102, 104, 102, 100, 102, 104, 102];
    const high = low.map((m) => m + 20);
    const z = srZones(bars([...low, ...high]));
    const gapLo = 104.5;
    const gapHi = 119.5;
    for (const x of z) {
      expect((x.lo + x.hi) / 2 <= gapLo || (x.lo + x.hi) / 2 >= gapHi).toBe(true);
      expect(x.hi <= gapLo || x.lo >= gapHi).toBe(true);
    }
    expect(z.some((x) => x.side === "S" && x.hi === gapLo)).toBe(true);
    expect(z.some((x) => x.side === "S" && x.lo === gapHi)).toBe(true);
    expect(z.some((x) => x.side === "R" && x.lo === 124.5)).toBe(true);
  });

  it("truncates four levels on each side to the nearest three or one", () => {
    const mids = [10, 20, 30, 40].flatMap(d => [100, 100, 100 + d, 100, 100, 100 - d, 100, 100]);
    const data = bars([...mids, ...mids, ...Array(15).fill(100)]);
    const prices = (count: number) => srZones(data, { ...SR_DEFAULTS, count }).map(z => z.lo);
    expect(prices(5)).toEqual([110.5, 120.5, 130.5, 140.5, 89.5, 79.5, 69.5, 59.5]);
    expect(prices(3)).toEqual([110.5, 120.5, 130.5, 89.5, 79.5, 69.5]);
    expect(prices(1)).toEqual([110.5, 89.5]);
  });

  it("keeps options after a failed write but respects a clear after a successful write", () => {
    localStorage.clear();
    const opts = { ...SR_DEFAULTS, count: 4 };
    const write = vi.spyOn(Storage.prototype, "setItem").mockImplementationOnce(() => { throw new Error("quota"); });
    saveSrOpts(opts);
    write.mockRestore();
    expect(localStorage.getItem("chart.sr.opts")).toBeNull();
    expect(loadSrOpts()).toEqual(opts);
    saveSrOpts(opts);
    localStorage.clear();
    expect(loadSrOpts()).toEqual(SR_DEFAULTS);
  });

  it("shows at most the count each side, nearest first, and looks back only so far", () => {
    const leg = [...steps(100, 110, 2), ...steps(108, 102, -2)];
    const mids = [...leg, ...leg, ...leg, 100, 102, 104];
    expect(srZones(bars(mids), { ...SR_DEFAULTS, count: 1 })).toHaveLength(2);
    expect(srZones(bars(mids), { ...SR_DEFAULTS, lookback: 4 })).toEqual([]);
    expect(srZones([])).toEqual([]);
  });

  it("keeps its options on this device and tells the charts", () => {
    let told = 0;
    const off = onSrOpts(() => told++);
    saveSrOpts({ count: 5, lookback: 100, closeness: 0.25 });
    expect(loadSrOpts()).toEqual({ count: 5, lookback: 100, closeness: 0.25 });
    saveSrOpts({ count: 7, lookback: 100, closeness: 0.25 });
    expect(loadSrOpts().count).toBe(5);
    off();
    saveSrOpts(SR_DEFAULTS);
    expect(told).toBe(1);
    expect(loadSrOpts()).toEqual(SR_DEFAULTS);
  });
});
