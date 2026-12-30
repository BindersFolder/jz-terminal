import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, chartNow, fakeTimers, mount, reset, server, session } from "./schwabstub";

afterEach(reset);

const wall = (y: number, mo: number, d: number, h: number, mi: number) => Date.UTC(y, mo, d, h, mi) / 1000;

describe("a quote's bar", () => {
  it("bars stamped off the clock's multiples: the next bar keeps their grid, no stray bar", async () => {
    fakeTimers();
    server({
      bars: () => ({ bars: session(80, 600, wall(2026, 11, 1, 9, 31)), src: "made-up", read_at_utc: "2026-12-01T15:52:00Z" }),
      quote: () => ({ symbol: "SPY", last: 602, trade_time: Date.UTC(2026, 11, 1, 15, 52), quote_time: Date.UTC(2026, 11, 1, 15, 52), age_s: 1, realtime: true, phase: "regular", session: { day: "2026-12-01", trading: true, close: "16:00" }, src: "made-up" }),
    });
    const { v } = mount(PROBED, { range: "1D", size: "10m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const times = chartNow().series[0].data.map((b: any) => b.time);
    expect(times.at(-2)).toBe(wall(2026, 11, 1, 10, 41));
    expect(times.at(-1)).toBe(wall(2026, 11, 1, 10, 51));
    v.dispose();
  });

  it("the first session after the clocks change: the trade's own offset, not the last bar's", async () => {
    fakeTimers();
    const monday = { day: "2026-11-02", trading: true, close: "16:00" };
    server({
      bars: () => ({ bars: session(390, 300, wall(2026, 9, 30, 9, 30), 4), src: "made-up", read_at_utc: "2026-11-02T14:37:00Z" }),
      quote: () => ({ symbol: "SPY", last: 603, trade_time: Date.UTC(2026, 10, 2, 14, 37), quote_time: Date.UTC(2026, 10, 2, 14, 37), age_s: 1, realtime: true, phase: "regular", session: monday, src: "made-up" }),
    });
    const { v } = mount({ ...PROBED, session: monday }, { range: "1D", size: "5m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const last = chartNow().series[0].data.at(-1);
    expect(last.time).toBe(wall(2026, 10, 2, 9, 35));
    expect(last.close).toBe(603);
    v.dispose();
  });
});
