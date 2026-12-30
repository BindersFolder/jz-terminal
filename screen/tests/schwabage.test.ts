import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, fakeTimers, mount, reset, server, sourceSays } from "./schwabstub";

afterEach(reset);

const foot = (host: HTMLElement) => sourceSays(host).full;

describe("a quote's age", () => {
  it("in the session, a quote 40 s old is not called real-time", async () => {
    fakeTimers();
    const at = Date.UTC(2026, 11, 1, 15, 51, 20);
    server({ quote: () => ({ symbol: "SPY", last: 600.5, trade_time: at, quote_time: at, age_s: 40, realtime: true, phase: "regular", session: SAFE.session, src: "made-up" }) });
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(foot(host)).not.toContain("REAL-TIME");
    expect(foot(host)).toContain("OLD");
    expect(sourceSays(host).mark).toBe("old 40 s");
    v.dispose();
  });

  it("on a Saturday, Friday's last quote shows its date and the market closed, never REAL-TIME", async () => {
    fakeTimers();
    const fri = Date.UTC(2026, 10, 28, 0, 59, 58);
    const sat = { day: "2026-11-28", trading: false, close: "16:00" };
    server({ quote: () => ({ symbol: "SPY", last: 600.5, regular_last: 600, trade_time: fri, regular_time: fri, quote_time: fri, age_s: 50_000, realtime: true, phase: "closed", session: sat, src: "made-up" }) });
    const { v, host } = mount({ ...SAFE, phase: "closed", session: sat });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(foot(host)).toContain("Nov 27");
    expect(foot(host)).toContain("19:59:58");
    expect(foot(host)).not.toContain("REAL-TIME");
    v.dispose();
  });

  it("a quote read that does not come back is said, and the time last shown is not left as live", async () => {
    fakeTimers();
    server();
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(foot(host)).toContain("REAL-TIME");
    const real = globalThis.fetch;
    vi.stubGlobal("fetch", (path: string, init?: RequestInit) => (path.startsWith("/api/schwab/quote") ? new Promise(() => {}) : real(path, init)));
    await vi.advanceTimersByTimeAsync(15_000);
    expect(foot(host)).toContain("No answer");
    expect(sourceSays(host).mark).toBe("no quote");
    expect(foot(host)).not.toContain("REAL-TIME");
    v.dispose();
  });
});
