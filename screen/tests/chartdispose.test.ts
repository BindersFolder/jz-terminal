import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, bars, fakeTimers, mount, quotes, reset, server } from "./schwabstub";
import { st } from "./chartlibstub";
import { pickIn } from "./chartpick";

afterEach(reset);

function holdStatus() {
  const inner = globalThis.fetch;
  let release: () => void = () => {};
  const gate = new Promise<void>((r) => (release = r));
  const asked: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    if (path.startsWith("/api/schwab/chart")) {
      asked.push(path);
      await gate;
    }
    return inner(path, init);
  });
  return { release: () => release(), asked };
}

describe("a disposed chart stays disposed", () => {
  it("a status read out at dispose that finds Schwab signed out builds nothing and reads nothing", async () => {
    fakeTimers();
    const calls = server({ status: () => ({ ...SAFE, signed_in: false, words: "Schwab is signed out" }) });
    const held = holdStatus();
    const { v } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("schwab");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(held.asked.length).toBe(1);
    const n = calls.length;
    const charts = st.charts.length;
    v.dispose();
    held.release();
    await vi.advanceTimersByTimeAsync(15_000);
    expect(calls.slice(n)).toEqual(["GET /api/schwab/chart"]);
    expect(st.charts.length).toBe(charts);
  });

  it("on IBKR's bars with Schwab signed in: the quote loop stops with the chart", async () => {
    fakeTimers();
    const calls = server();
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    pickIn(host, "source", "IBKR");
    await vi.advanceTimersByTimeAsync(3_000);
    expect(v.source()).toBe("ibkr");
    const q = quotes(calls).length;
    expect(q).toBeGreaterThan(0);
    v.dispose();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(quotes(calls).length).toBe(q);
  });

  it("a redraw held by a pointer down does not go after the chart is disposed", async () => {
    fakeTimers();
    server();
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    host.querySelector(".cv-body > .chart")!.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
    const calls = server({ status: () => ({ ...SAFE, signed_in: false, words: "Schwab is signed out" }) });
    await vi.advanceTimersByTimeAsync(60_000 + 2_000);
    expect(bars(calls)).toEqual([]);
    const charts = st.charts.length;
    v.dispose();
    await vi.advanceTimersByTimeAsync(15_000);
    window.dispatchEvent(new MouseEvent("pointerup"));
    await vi.advanceTimersByTimeAsync(50);
    expect(bars(calls)).toEqual([]);
    expect(st.charts.length).toBe(charts);
  });
});
