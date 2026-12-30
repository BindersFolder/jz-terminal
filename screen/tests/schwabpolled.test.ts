import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, TODAY, fakeTimers, mount, reset, server, sourceSays } from "./schwabstub";

afterEach(reset);

const foot = (host: HTMLElement) => sourceSays(host).full;

describe("the last bar built from quotes", () => {
  it("is said behind the foot's mark while it is so", async () => {
    fakeTimers();
    localStorage.setItem("chart.view.schwab", JSON.stringify({ range: "1D", size: "5m" }));
    server({ quote: () => ({ symbol: "SPY", last: 602, trade_time: Date.UTC(2026, 11, 1, 15, 56), quote_time: Date.UTC(2026, 11, 1, 15, 56), age_s: 1, realtime: true, phase: "regular", session: TODAY, src: "made-up" }) });
    const { v, host } = mount(PROBED);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(foot(host)).toContain("BUILT FROM QUOTES");
    v.dispose();
  });

  it("is not said while no quote has touched the last bar", async () => {
    fakeTimers();
    localStorage.setItem("chart.view.schwab", JSON.stringify({ range: "1D", size: "5m" }));
    server({ quote: () => ({ symbol: "SPY", last: 602, trade_time: Date.UTC(2026, 11, 1, 13, 0), quote_time: Date.UTC(2026, 11, 1, 15, 56), age_s: 1, realtime: true, phase: "regular", session: TODAY, src: "made-up" }) });
    const { v, host } = mount(PROBED);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(foot(host)).toContain("REAL-TIME");
    expect(host.querySelector(".cv-quote-line")!.textContent).not.toContain("BUILT FROM QUOTES");
    v.dispose();
  });
});
