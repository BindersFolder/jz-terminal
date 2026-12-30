import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, bars, reset, server } from "./schwabstub";
import { chartView, sourceOf, type AlpacaStatus, type WebullStatus } from "../src/chart";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

const WB: WebullStatus = { usable: true, offers: [["1m", "1 D"], ["1d", "1 Y"]], words: "", src: "Webull" };
const AL: AlpacaStatus = { configured: true, usable: true, feed: "iex", stream_connected: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], words: "", src: "Alpaca" };

afterEach(() => {
  reset();
  localStorage.clear();
});

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};

describe("non-IBKR default chart sources (Daytrade)", () => {
  it("sourceOf with avoidIbkr never returns ibkr when another feed is usable, even if ibkr is saved or active", () => {
    localStorage.setItem("chart.source", JSON.stringify("ibkr"));
    localStorage.setItem("station.activeBroker", "ibkr");
    expect(sourceOf(SAFE, { webull: WB, alpaca: AL }, { avoidIbkr: true })).toBe("schwab");
    expect(sourceOf({ ...SAFE, signed_in: false }, { webull: WB, alpaca: AL }, { avoidIbkr: true })).toBe("webull");
    expect(sourceOf({ ...SAFE, signed_in: false }, { webull: { ...WB, usable: false }, alpaca: AL }, { avoidIbkr: true })).toBe("alpaca");
  });

  it("sourceOf falls back from signed-out Schwab to usable Webull even without avoidIbkr", () => {
    expect(sourceOf({ ...SAFE, signed_in: false }, { webull: WB })).toBe("webull");
  });

  it("chartView with avoidIbkr ignores saved ibkr and falls back from failed Schwab bars to Webull (never IBKR)", async () => {
    const calls = server({
      bars: (_s, u) => {
        const src = u.searchParams.get("source");
        if (src === "schwab") return { problem: "Schwab answered 500" };
        if (src === "webull") return { bars: [{ time: "2026-12-18", open: 10, high: 11, low: 9, close: 10.5, volume: 100 }], src: "Webull" };
        return undefined;
      },
    });
    localStorage.setItem("chart.source", JSON.stringify("ibkr"));
    const v = chartView({ schwab: SAFE, webull: WB, avoidIbkr: true });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    await v.show("QQQ");
    await settle();

    expect(v.source()).toBe("webull");
    expect(bars(calls).some((c) => !c.includes("source="))).toBe(false);
    expect(bars(calls).some((c) => c.includes("source=webull"))).toBe(true);
    v.dispose();
  });

  it.each(["1m", "5m"] as const)("a picked source that is signed out leaves the tile's %s bars on the source used instead", async (size) => {
    const at = Date.UTC(2026, 11, 18, 9, 30) / 1000;
    const some = [0, 1, 2].map((k) => ({ time: at + k * 300, utc: at + k * 300 + 5 * 3600, open: 10, high: 11, low: 9, close: 10.5, volume: 100 }));
    server({ bars: () => ({ bars: some, src: "Alpaca" }) });
    const al: AlpacaStatus = { ...AL, offers: [["1m", "1 D"], ["5m", "1 D"], ["5m", "5 D"], ["1d", "1 Y"]] };
    // As daytrade/tile.ts asks: the pick is the default source, and the view names none.
    const v = chartView({ schwab: { ...SAFE, signed_in: false }, alpaca: al, avoidIbkr: true, defaultSource: "schwab", state: { range: "1D", size, inds: ["volume"], ext: true } });
    document.body.append(v.menus, v.el);
    await v.show("QQQ");
    await settle();
    expect(v.source()).toBe("alpaca");
    expect(v.state()).toMatchObject({ range: "1D", size });
    v.dispose();
  });

  it("chartView respects explicit defaultSource alpaca with avoidIbkr", async () => {
    const calls = server({
      bars: (_s, u) => {
        if (u.searchParams.get("source") === "alpaca") {
          return { bars: [{ time: "2026-12-18", open: 10, high: 11, low: 9, close: 10.5, volume: 100 }], src: "Alpaca" };
        }
        return undefined;
      },
    });
    localStorage.setItem("chart.source", JSON.stringify("ibkr"));
    const v = chartView({ schwab: SAFE, alpaca: AL, avoidIbkr: true, defaultSource: "alpaca" });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    await v.show("LCU");
    await settle();

    expect(v.source()).toBe("alpaca");
    expect(bars(calls).some((c) => c.includes("source=alpaca"))).toBe(true);
    expect(bars(calls).some((c) => !c.includes("source="))).toBe(false);
    v.dispose();
  });
});
