import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, chartNow, fakeTimers, mount, reset, server, session } from "./schwabstub";

afterEach(reset);

const wall = (y: number, mo: number, d: number, h: number, mi: number) => Date.UTC(y, mo, d, h, mi) / 1000;

describe("the regular close is put at its own time", () => {
  it("EXT on, after 8 pm: the last after-hours bar takes the last trade, never the 4 pm price", async () => {
    fakeTimers();
    localStorage.setItem("chart.ext", "true");
    server({
      bars: () => ({ bars: session(630, 300), src: "made-up", read_at_utc: "2026-12-02T01:00:00Z" }),
      quote: () => ({ symbol: "SPY", last: 605, trade_time: Date.UTC(2026, 11, 2, 0, 59), regular_last: 600, regular_time: Date.UTC(2026, 11, 1, 20, 59, 59), quote_time: Date.UTC(2026, 11, 2, 0, 59), age_s: 60, realtime: true, phase: "closed", session: { day: "2026-12-01", trading: true, close: "16:00" }, src: "made-up" }),
    });
    const { v } = mount({ ...PROBED, ext: true, phase: "closed" }, { range: "1D", size: "5m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const main = chartNow().series[0];
    expect(main.data.at(-1).time).toBe(wall(2026, 11, 1, 19, 55));
    const moved = main.updates.at(-1) ?? main.data.at(-1);
    expect(moved.time).toBe(wall(2026, 11, 1, 19, 55));
    expect(moved.close).toBe(605);
    v.dispose();
  });

  it("an early-close day: an after-hours quote after 1 pm makes no bar and moves the last one only by the session's own last trade", async () => {
    fakeTimers();
    const half = { day: "2026-11-27", trading: true, close: "13:00" };
    server({
      bars: () => ({ bars: session(210, 300, wall(2026, 10, 27, 9, 30)), src: "made-up", read_at_utc: "2026-11-27T18:40:00Z" }),
      quote: () => ({ symbol: "SPY", last: 599, trade_time: Date.UTC(2026, 10, 27, 18, 30), regular_last: 600.25, regular_time: Date.UTC(2026, 10, 27, 17, 59, 59), quote_time: Date.UTC(2026, 10, 27, 18, 30), age_s: 1, realtime: true, phase: "post", session: half, src: "made-up" }),
    });
    const { v } = mount({ ...PROBED, phase: "post", session: half }, { range: "1D", size: "5m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const main = chartNow().series[0];
    expect(main.data.length).toBe(42);
    expect(main.data.at(-1).time).toBe(wall(2026, 10, 27, 12, 55));
    expect(main.updates.at(-1)).toMatchObject({ time: wall(2026, 10, 27, 12, 55), close: 600.25 });
    v.dispose();
  });

  it("the day after an early close, that day's after-hours trade is still not a regular one", async () => {
    fakeTimers();
    const sat = { day: "2026-11-28", trading: false, close: "16:00" };
    server({
      bars: () => ({ bars: session(210, 300, wall(2026, 10, 27, 9, 30)), src: "made-up", read_at_utc: "2026-11-28T15:00:00Z" }),
      quote: () => ({ symbol: "SPY", last: 599, trade_time: Date.UTC(2026, 10, 27, 19, 10), regular_last: 600.25, regular_time: Date.UTC(2026, 10, 27, 17, 59, 59), quote_time: Date.UTC(2026, 10, 27, 19, 10), age_s: 70_000, realtime: true, phase: "closed", session: sat, src: "made-up" }),
    });
    const { v } = mount({ ...PROBED, phase: "closed", session: sat }, { range: "1D", size: "5m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const main = chartNow().series[0];
    expect(main.data.length).toBe(42);
    expect(main.updates.at(-1)).toMatchObject({ time: wall(2026, 10, 27, 12, 55), close: 600.25 });
    v.dispose();
  });
});
