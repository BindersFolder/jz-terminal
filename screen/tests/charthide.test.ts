import { afterEach, describe, expect, it, vi } from "vitest";

const lib = vi.hoisted(() => {
  const st = { charts: [] as any[] };
  const make = () => {
    const panes: any[] = [];
    const makePane = () => ({
      h: 0,
      stretch: 1,
      setHeight(h: number) {
        this.h = h;
      },
      getHeight() {
        return this.h;
      },
      setStretchFactor(f: number) {
        this.stretch = f;
      },
      getSeries() {
        return c.series.filter((s: any) => s.paneIndex === panes.indexOf(this));
      },
    });
    panes.push(makePane());
    const ts = {
      range: null as any,
      logicalToCoordinate: (l: number) => l * 50,
      coordinateToLogical: (x: number) => x / 50,
      width: () => 500,
      subscribeVisibleLogicalRangeChange() {},
      unsubscribeVisibleLogicalRangeChange() {},
      setVisibleLogicalRange(r: any) {
        ts.range = r;
      },
      getVisibleLogicalRange: () => ts.range,
      fitContent() {},
      applyOptions() {},
    };
    const c: any = {
      series: [] as any[],
      panes: () => panes,
      removePane: (i: number) => panes.splice(i, 1),
      addCustomSeries(_view: unknown, opts: any, paneIndex = 0) {
        return this.addSeries("custom", opts, paneIndex);
      },
      addSeries(kind: string, opts: any, paneIndex = 0) {
        while (panes.length <= paneIndex) panes.push(makePane());
        const s: any = {
          kind,
          opts,
          paneIndex,
          order: 0,
          data: [] as any[],
          setData: (d: any[]) => (s.data = d),
          update: () => {},
          applyOptions: (o: any) => Object.assign(s.opts, o),
          setSeriesOrder: (ord: number) => (s.order = ord),
          priceScale: () => ({ applyOptions() {} }),
          createPriceLine() {},
          priceToCoordinate: (p: number) => (40 - p) * 30,
          coordinateToPrice: (y: number) => 40 - y / 30,
        };
        c.series.push(s);
        return s;
      },
      removeSeries(s: any) {
        c.series = c.series.filter((x: any) => x !== s);
      },
      subscribeCrosshairMove() {},
      unsubscribeCrosshairMove() {},
      subscribeClick() {},
      unsubscribeClick() {},
      paneSize: () => ({ width: 500, height: 400 }),
      priceScale: () => ({ width: () => 60, applyOptions() {} }),
      timeScale: () => ts,
      remove() {},
    };
    st.charts.push(c);
    return c;
  };
  return { st, make };
});

vi.mock("lightweight-charts", () => ({
  ColorType: { Solid: "solid" },
  LineStyle: { Solid: 0, Dotted: 1, Dashed: 2 },
  CandlestickSeries: "candles",
  BarSeries: "bars",
  LineSeries: "line",
  AreaSeries: "area",
  BaselineSeries: "baseline",
  HistogramSeries: "histogram",
  createChart: () => lib.make(),
}));

import { chartView, type SchwabStatus } from "../src/chart";

const SAFE: SchwabStatus = {
  signed_in: true,
  offers: [["1m", "1 D"], ["1d", "1 Y"]],
  ext: false,
  offers_src: "test",
  safe: true,
  phase: "regular",
};

function sampleBars() {
  const open = Date.UTC(2026, 11, 18, 9, 30) / 1000;
  return Array.from({ length: 20 }, (_, i) => ({
    time: open + i * 60,
    utc: open + i * 60 + 5 * 3600,
    open: 10 + i * 0.1,
    high: 10.5 + i * 0.1,
    low: 9.8 + i * 0.1,
    close: 10.2 + i * 0.1,
    volume: 1000 + i * 10,
    vwap: 10.1 + i * 0.1,
  }));
}

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
  document.body.replaceChildren();
  lib.st.charts.length = 0;
});

describe("chart one-click hide buttons, pane ratios, and unified drawing toolbar", () => {
  it("hides and restores indicators and sub-pane rows without losing presets or QT params", async () => {
    localStorage.setItem(
      "jz.chart.qtinds.v1",
      JSON.stringify([{ uid: "m1", id: "markov", name: "Markov Regime", overlay: false, params: { lookback: 25 } }]),
    );
    const bars = sampleBars();
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (path.startsWith("/api/market/bars")) {
        return ok({ symbol: "NVDA", bars, src: "test", read_at_utc: "2026-12-18T16:00:00Z", session: { day: "2026-12-18", trading: true, close: "16:00" } });
      }
      if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
      if (path === "/api/qt/compute" && init?.method === "POST") {
        return ok({ result: { state: bars.map(() => 1) } });
      }
      return ok({});
    });

    const view = chartView({ schwab: SAFE, state: { range: "1D", size: "1m", inds: ["volume", "vwap", "rsi"] } });
    const host = document.createElement("div");
    host.append(view.menus, view.el);
    document.body.append(host);

    await view.show("NVDA");
    await new Promise((r) => setTimeout(r, 30));

    const ch = lib.st.charts.at(-1);
    expect(ch.panes()).toHaveLength(4); // 0: main, 1: volume, 2: rsi, 3: markov
    expect(ch.panes()[0].stretch).toBeGreaterThanOrEqual(0.56);
    expect(ch.panes()[1].stretch).toBeLessThanOrEqual(0.24);
    expect(ch.panes()[3].stretch).toBeLessThanOrEqual(0.24);

    // Unified JZ Charts drawing toolbar has 19 buttons and zero legacy qt-draw-bar
    expect(host.querySelectorAll(".cv-body .draw-bar button")).toHaveLength(19);
    expect(host.querySelector(".qt-draw-bar")).toBeNull();

    // Hide Volume sub-pane row with one click -> pane drops, preset stays in state().inds
    const volHide = host.querySelector<HTMLButtonElement>('[data-ind="volume"] .cv-ind-eye')!;
    expect(volHide.textContent).toBe("Hide");
    volHide.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(view.state().inds).toEqual(["volume", "vwap", "rsi"]);
    expect(host.querySelector<HTMLButtonElement>('[data-ind="volume"] .cv-ind-eye')!.textContent).toBe("Show");
    expect(ch.series.some((s: any) => s.opts?.priceScaleId === "vol")).toBe(false);

    // Restore Volume
    host.querySelector<HTMLButtonElement>('[data-ind="volume"] .cv-ind-eye')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(ch.series.some((s: any) => s.opts?.priceScaleId === "vol")).toBe(true);

    // Hide Markov QT indicator -> series removed, preset & params stay intact
    const mkHide = host.querySelector<HTMLButtonElement>('[data-qt-uid="m1"] .cv-ind-eye')!;
    mkHide.click();
    await new Promise((r) => setTimeout(r, 20));
    const storedHidden = JSON.parse(localStorage.getItem("jz.chart.qtinds.v1") ?? "[]");
    expect(storedHidden[0].hidden).toBe(true);
    expect(storedHidden[0].params).toEqual({ lookback: 25 });
    expect(ch.series.some((s: any) => s.opts?.title === "markov:state")).toBe(false);

    // Hide all -> Show all keeps presets
    host.querySelector<HTMLButtonElement>(".cv-ind-all")!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(view.state().inds).toEqual(["volume", "vwap", "rsi"]);
    expect(host.querySelector<HTMLButtonElement>(".cv-ind-all")!.textContent).toBe("Show all");

    host.querySelector<HTMLButtonElement>(".cv-ind-all")!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(ch.series.some((s: any) => s.opts?.title === "markov:state")).toBe(true);
    view.dispose();
  });
});
