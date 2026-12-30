import { describe, expect, it, vi } from "vitest";
import {
  MAIN_MIN_SHARE,
  SUB_MAX_SHARE,
  balanceChartPanes,
  capturePaneRatios,
  computePaneShares,
  pruneEmptyTrailingPanes,
} from "../src/chartpanes";

describe("chartpanes stretch-factor sizing", () => {
  it("always keeps price pane >= 56% and every sub-pane <= 24%", () => {
    expect(computePaneShares(0)).toEqual([1]);
    expect(computePaneShares(1)).toEqual([0.8, 0.2]);
    expect(computePaneShares(2)).toEqual([0.66, 0.16, 0.18]);

    for (const n of [1, 2, 3, 4, 5, 6]) {
      const shares = computePaneShares(n);
      expect(shares).toHaveLength(n + 1);
      expect(shares[0]).toBeGreaterThanOrEqual(MAIN_MIN_SHARE - 1e-9);
      const subs = shares.slice(1);
      for (const s of subs) {
        expect(s).toBeLessThanOrEqual(SUB_MAX_SHARE + 1e-9);
        expect(s).toBeLessThan(shares[0]);
      }
      expect(subs.reduce((a, b) => a + b, 0)).toBeLessThanOrEqual(1 - MAIN_MIN_SHARE + 1e-9);
    }

    // Bloated saved ratios get clamped and scaled cleanly
    const clamped = computePaneShares(2, [0.9, 0.85]);
    expect(clamped[0]).toBeGreaterThanOrEqual(MAIN_MIN_SHARE - 1e-9);
    expect(clamped[1]).toBeLessThanOrEqual(SUB_MAX_SHARE + 1e-9);
    expect(clamped[2]).toBeLessThanOrEqual(SUB_MAX_SHARE + 1e-9);
  });

  it("balances panes using setStretchFactor even when initial heights are 0 or crushed", () => {
    const mkPane = (h: number) => ({
      h,
      stretch: 0,
      getHeight() {
        return this.h;
      },
      setStretchFactor(f: number) {
        this.stretch = f;
      },
    });
    // Fresh pane before layout has height 0; crushed pane[0] = 30 vs sub = 550
    const panes = [mkPane(30), mkPane(550), mkPane(0)];
    const shares = balanceChartPanes({ panes: () => panes });
    expect(shares[0]).toBeGreaterThanOrEqual(MAIN_MIN_SHARE - 1e-9);
    expect(panes[0].stretch).toBeCloseTo(shares[0], 5);
    expect(panes[1].stretch).toBeCloseTo(shares[1], 5);
    expect(panes[2].stretch).toBeCloseTo(shares[2], 5);
    expect(panes[1].stretch + panes[2].stretch).toBeLessThan(panes[0].stretch);

    // onlyIfViolated skips healthy panes and fixes crushed ones
    const healthy = [mkPane(400), mkPane(100)];
    balanceChartPanes({ panes: () => healthy }, { onlyIfViolated: true });
    expect(healthy[0].stretch).toBe(0);

    const crushed = [mkPane(100), mkPane(400)];
    balanceChartPanes({ panes: () => crushed }, { onlyIfViolated: true });
    expect(crushed[0].stretch).toBeGreaterThanOrEqual(0.56);
    expect(crushed[1].stretch).toBeLessThanOrEqual(0.24);
  });

  it("refuses capturing corrupted pane ratios and prunes empty QT panes", () => {
    expect(capturePaneRatios({ panes: () => [{ getHeight: () => 80 }, { getHeight: () => 500 }] })).toEqual([]);
    const healthy = capturePaneRatios({ panes: () => [{ getHeight: () => 500 }, { getHeight: () => 120 }, { getHeight: () => 180 }] });
    expect(healthy).toHaveLength(2);
    expect(healthy[0]).toBeCloseTo(0.15, 3);
    expect(healthy[1]).toBeCloseTo(0.225, 3);

    const panes = [{ getSeries: () => [{}] }, { getSeries: () => [{}] }, { getSeries: () => [] }];
    const removePane = vi.fn((i: number) => panes.splice(i, 1));
    pruneEmptyTrailingPanes({ panes: () => panes, removePane });
    expect(removePane).toHaveBeenCalledTimes(1);
    expect(removePane).toHaveBeenCalledWith(2);
    expect(panes).toHaveLength(2);
  });
});
