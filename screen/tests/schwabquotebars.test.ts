import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, chartNow, fakeTimers, mount, reset, server, session } from "./schwabstub";
import { mergeBars } from "../src/chartdata";

afterEach(reset);

const wall = (h: number, mi: number) => Date.UTC(2026, 11, 1, h, mi) / 1000;
const bar = (t: number, extra: object = {}) => ({ time: t, utc: t + 18000, open: 1, high: 1, low: 1, close: 1, ...extra });

describe("bars made from quotes", () => {
  it("history that does not hold them yet keeps them; history that does replaces them, once", () => {
    const held = [bar(wall(10, 45)), bar(wall(10, 50)), bar(wall(10, 55), { q: true }), bar(wall(11, 0), { q: true })];
    const behind = mergeBars(held, [bar(wall(10, 45), { volume: 9 }), bar(wall(10, 50), { volume: 9 })]);
    expect(behind.map((b: any) => b.time)).toEqual([wall(10, 45), wall(10, 50), wall(10, 55), wall(11, 0)]);
    const caught = mergeBars(held, [bar(wall(10, 50), { volume: 9 }), bar(wall(10, 55), { volume: 7 })]);
    expect(caught.map((b: any) => [b.time, b.q === true])).toEqual([
      [wall(10, 45), false],
      [wall(10, 50), false],
      [wall(10, 55), false],
      [wall(11, 0), true],
    ]);
  });

  it("the minute's read does not drop the forming bar, and the count says how many came from quotes", async () => {
    fakeTimers();
    let history = session(85, 300);
    let asked = 0;
    server({
      bars: () => ({ bars: history, src: "made-up", read_at_utc: "2026-12-01T15:56:00Z" }),
      quote: () => (asked++ ? { problem: "made-up pause", phase: "regular" } : { symbol: "SPY", last: 602, trade_time: Date.UTC(2026, 11, 1, 15, 56), quote_time: Date.UTC(2026, 11, 1, 15, 56), age_s: 1, realtime: true, phase: "regular", session: { day: "2026-12-01", trading: true, close: "16:00" }, src: "made-up" }),
    });
    const { v, host } = mount(PROBED, { range: "1D", size: "5m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const main = () => chartNow().series[0];
    expect(main().data.at(-1).time).toBe(wall(10, 55));
    expect(host.querySelector(".cv-count")?.textContent).toContain("1 from quotes");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(main().data.at(-1).time).toBe(wall(10, 55));
    history = [...session(85, 300), { time: wall(10, 55), utc: wall(10, 55) + 18000, open: 601, high: 603, low: 600, close: 602, volume: 500 }];
    await vi.advanceTimersByTimeAsync(60_000);
    const ts = main().data.map((b: any) => b.time);
    expect(ts.filter((t: number) => t === wall(10, 55)).length).toBe(1);
    expect(ts.length).toBe(18);
    expect(host.querySelector(".cv-count")?.textContent).not.toContain("from quotes");
    v.dispose();
  });
});
