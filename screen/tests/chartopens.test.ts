import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, SAFE, bars, reset, server } from "./schwabstub";
import { chartView, type ChartState } from "../src/chart";
import { SECOND_CHART_VIEW, rollingAvgVolPerMin } from "../src/chartdata";
import { BUILT_INS } from "../src/layouts";
import { emptyTile } from "../src/daytrade/tile";

afterEach(() => {
  vi.restoreAllMocks();
  reset();
});

type Opts = NonNullable<Parameters<typeof chartView>[0]>;
type Src = ChartState["source"];

const offers: [string, string][] = [["1m", "1 D"], ["1m", "5 D"], ["5m", "1 D"], ["5m", "5 D"], ["15m", "1 D"], ["15m", "5 D"], ["30m", "1 M"], ["1d", "1 Y"]];
const broker = { usable: true, offers, words: "", src: "made-up" };
const OUT = { ...SAFE, signed_in: false };
const SETUP: Record<Src, Opts> = {
  ibkr: { schwab: OUT },
  schwab: { schwab: { ...PROBED, offers } },
  webull: { schwab: OUT, webull: broker },
  moomoo: { schwab: OUT, moomoo: broker },
  alpaca: { schwab: OUT, alpaca: { ...broker, configured: true, feed: "sip", stream_connected: false } },
};
const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};
const minutes = (n: number) => Array.from({ length: n }, (_, k) => ({ time: Date.UTC(2026, 11, 1, 10, k) / 1000, utc: Date.UTC(2026, 11, 1, 15, k) / 1000, open: 10, high: 11, low: 9, close: 10, volume: 100 }));
const answer = { bars: minutes(30), src: "made-up", read_at_utc: "2026-12-01T16:00:00Z" };

describe("an intraday chart opens on 1-minute candles and stays there", () => {
  it.each(Object.keys(SETUP) as Src[])("%s", async (source) => {
    const calls = server({ bars: () => answer });
    localStorage.setItem("chart.source", JSON.stringify(source));
    const v = chartView(SETUP[source]);
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    const range = async (r: string) => {
      [...host.querySelectorAll<HTMLButtonElement>(".cv-ranges button")].find((b) => b.textContent === r)!.click();
      await settle();
    };
    await v.show("SPY");
    await settle();
    expect(v.source()).toBe(source);
    expect(v.state()).toMatchObject({ range: "1D", size: "1m" });
    expect(host.textContent).toContain("Show 2 hours ▾");
    expect(bars(calls)[0]).toContain("size=1m&span=1%20D");
    await v.show("QQQ");
    await settle();
    expect(v.state()).toMatchObject({ range: "1D", size: "1m" });
    expect(host.textContent).toContain("Show 2 hours ▾");
    await range("5D");
    expect(v.state()).toMatchObject({ range: "5D", size: "1m" });
    expect(host.textContent).toContain("Show 5 days ▾");
    await range("1D");
    expect(v.state()).toMatchObject({ range: "1D", size: "1m" });
    expect(host.textContent).toContain("Show 1 day ▾");
  });

  it("a new Day trade tile too", () => expect(emptyTile().chart).toBe("1m"));

  it("a second chart for the same symbol opens on 1D / 15m without 2H zoom, and STOCK layouts use 2h 1m + 1D 15m", async () => {
    server({ bars: () => ({ bars: minutes(30), src: "made-up", read_at_utc: "2026-12-01T16:00:00Z" }) });
    localStorage.setItem("chart.source", JSON.stringify("schwab"));
    const v = chartView({ ...SETUP.schwab, state: { ...SECOND_CHART_VIEW } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    await v.show("SPY");
    await settle();
    expect(v.state()).toMatchObject({ range: "1D", size: "15m" });
    expect(host.textContent).toContain("Show 1 day ▾");

    for (const k of ["STOCK 1", "STOCK 2", "STOCK 3"]) {
      const charts = BUILT_INS[k].areas.filter((a) => a.panel === "chart");
      expect(charts).toHaveLength(2);
      expect(charts[0].state).toMatchObject({ range: "1D", size: "1m" });
      expect(charts[1].state).toMatchObject({ range: "1D", size: "15m" });
    }
  });

  it("shows rolling 5m and 15m average volume per minute in the chart readout", async () => {
    const seq = Array.from({ length: 20 }, (_, k) => ({
      time: Date.UTC(2026, 11, 1, 10, k) / 1000,
      utc: Date.UTC(2026, 11, 1, 15, k) / 1000,
      open: 10,
      high: 11,
      low: 9,
      close: 10,
      // Last 5 bars (k=15..19): 20_000 each -> 5m avg = 20K; earlier 10 bars (k=5..14): 5_000 each -> 15m avg = 10K
      volume: k >= 15 ? 20_000 : 5_000,
    }));
    expect(rollingAvgVolPerMin(seq, 19, 60, 5)).toBeCloseTo(20_000, 1);
    expect(rollingAvgVolPerMin(seq, 19, 60, 15)).toBeCloseTo(10_000, 1);

    server({ bars: () => ({ bars: seq, src: "made-up", read_at_utc: "2026-12-01T16:00:00Z" }) });
    localStorage.setItem("chart.source", JSON.stringify("schwab"));
    const v = chartView(SETUP.schwab);
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    await v.show("SPY");
    await settle();
    expect(host.textContent).toContain("5m Avg 20K");
    expect(host.textContent).toContain("15m Avg 10K");
  });
});
