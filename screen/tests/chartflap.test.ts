import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, bars, fakeTimers, mount, reset, server } from "./schwabstub";
import { st } from "./chartlibstub";

afterEach(reset);

function schwabBy(ok: (n: number) => boolean) {
  let n = 0;
  return server({
    bars: (_s, u) => {
      if (u.searchParams.get("source") !== "schwab") return undefined;
      n++;
      return ok(n) ? undefined : { problem: "Schwab answered 500" };
    },
  });
}
const schwabReads = (calls: string[]) => bars(calls).filter((c) => c.includes("source=schwab")).length;

describe("the fall-back does not flap", () => {
  it("Schwab failing every other minute for ten minutes: the chart stays on IBKR, drawn once", async () => {
    fakeTimers();
    const calls = schwabBy((n) => n % 2 === 0);
    const { v } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("ibkr");
    expect(st.charts.length).toBe(1);
    for (let m = 1; m <= 10; m++) {
      await vi.advanceTimersByTimeAsync(60_000);
      expect(v.source()).toBe("ibkr");
    }
    expect(schwabReads(calls)).toBe(11);
    expect(st.charts.length).toBe(1);
    v.dispose();
  });

  it("one good answer is not enough; two in a row bring SCHWAB back", async () => {
    fakeTimers();
    schwabBy((n) => n !== 1 && n !== 3);
    const { v } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    for (const want of ["ibkr", "ibkr", "ibkr", "schwab"]) {
      await vi.advanceTimersByTimeAsync(60_000);
      expect(v.source()).toBe(want);
    }
    v.dispose();
  });

  it("back on SCHWAB and its bars fail at once: IBKR again only a minute after the switch back, said meanwhile", async () => {
    fakeTimers();
    schwabBy((n) => n !== 1 && n !== 4);
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(st.charts.length).toBe(1);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(st.charts.length).toBe(1);
    expect(host.querySelector(".chart-empty")?.textContent).toBe(
      "Schwab's bars could not be read: Schwab answered 500. IBKR's bars within a minute: the chart changes source at most once a minute.",
    );
    await vi.advanceTimersByTimeAsync(30_000);
    expect(st.charts.length).toBe(1);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(v.source()).toBe("ibkr");
    expect(st.charts.length).toBe(2);
    v.dispose();
  });

  it("a chart taken away leaves no retry or switch waiting", async () => {
    fakeTimers();
    const calls = schwabBy(() => false);
    const { v } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    v.dispose();
    const before = calls.length;
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    expect(calls.length).toBe(before);
  });
});
