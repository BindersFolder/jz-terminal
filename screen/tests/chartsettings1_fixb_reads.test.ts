// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const chartMock = vi.hoisted(() => {
  const charts: any[] = [];
  function makeChart(container: HTMLElement, initOpts: any) {
    const pane = () => ({ height: 200, setHeight(h: number) { this.height = h; }, getHeight() { return this.height; } });
    const panes: any[] = [pane()];
    const rightScaleOpts: any = { mode: 0 };
    const tsOpts: any = {};
    const ts = {
      range: null as any,
      opts: tsOpts,
      logicalToCoordinate: (l: number) => l * 20,
      coordinateToLogical: (x: number) => x / 20,
      width: () => 480,
      subscribeVisibleLogicalRangeChange() {},
      unsubscribeVisibleLogicalRangeChange() {},
      setVisibleLogicalRange(r: any) {
        ts.range = r;
      },
      getVisibleLogicalRange: () => ts.range,
      fitContent() {},
      applyOptions: (o: any) => Object.assign(tsOpts, o),
    };
    const c: any = {
      container,
      opts: JSON.parse(JSON.stringify(initOpts ?? {})),
      rightScaleOpts,
      series: [] as any[],
      removed: false,
      panes: () => panes,
      removePane: (i: number) => panes.splice(i, 1),
      applyOptions(o: any) {
        if (o.layout) c.opts.layout = { ...c.opts.layout, ...o.layout };
        if (o.grid) c.opts.grid = { ...c.opts.grid, ...o.grid };
        if (o.crosshair) c.opts.crosshair = { ...c.opts.crosshair, ...o.crosshair };
      },
      addCustomSeries(_view: unknown, opts: any, paneIndex = 0) {
        return this.addSeries("custom", opts, paneIndex);
      },
      addSeries(kind: string, opts: any, paneIndex = 0) {
        while (panes.length <= paneIndex) panes.push(pane());
        const scaleOpts: any = {};
        const priceLines: any[] = [];
        const s: any = {
          kind,
          opts: { ...opts },
          paneIndex,
          scaleOpts,
          priceLines,
          data: [] as any[],
          setData: (d: any[]) => (s.data = d),
          update: () => {},
          applyOptions: (o: any) => Object.assign(s.opts, o),
          priceScale: () => ({ applyOptions: (o: any) => Object.assign(scaleOpts, o) }),
          createPriceLine: (pl: any) => {
            priceLines.push(pl);
            return pl;
          },
          priceToCoordinate: (p: number) => 260 - p,
          coordinateToPrice: (y: number) => 260 - y,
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
      paneSize: () => ({ width: 480, height: 260 }),
      priceScale: (id: string) => ({
        width: () => 56,
        applyOptions: (o: any) => {
          if (id === "right") Object.assign(rightScaleOpts, o);
        },
      }),
      timeScale: () => ts,
      remove() {
        c.removed = true;
      },
    };
    charts.push(c);
    return c;
  }
  return {
    charts,
    lib: {
      ColorType: { Solid: "solid" },
      LineStyle: { Solid: 0, Dotted: 1, Dashed: 2 },
      CandlestickSeries: "candles",
      BarSeries: "bars",
      LineSeries: "line",
      AreaSeries: "area",
      BaselineSeries: "baseline",
      HistogramSeries: "histogram",
      createChart: (el: HTMLElement, opts: any) => makeChart(el, opts),
    },
  };
});

vi.mock("lightweight-charts", () => chartMock.lib);

import { chartView } from "../src/chart";
import { resetChartSettingsStateForTests } from "../src/chartsettings";

const BARS = [
  { time: "2026-06-01", open: 100, high: 104, low: 99, close: 103, volume: 12000 },
  { time: "2026-06-02", open: 103, high: 105, low: 100, close: 101, volume: 15000 },
  { time: "2026-06-03", open: 101, high: 107, low: 101, close: 106, volume: 18000 },
];

async function settle() {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
}

function mockServer(hold?: { p: Promise<void> }) {
  const calls: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: any) => {
      const u = typeof input === "string" ? input : input.url;
      calls.push(u);
      if (u.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: BARS, src: "IBKR", read_at_utc: "2026-06-03T20:00:00Z" }), { status: 200 });
      if (u.startsWith("/api/news")) return new Response(JSON.stringify({ items: [] }), { status: 200 });
      if (u === "/api/workspace") {
        if (hold) await hold.p;
        return new Response(JSON.stringify({ books: [], orders: [], positions: [] }), { status: 200 });
      }
      if (false) return new Response(JSON.stringify({ books: [], orders: [], positions: [] }), { status: 200 });
      if (u.startsWith("/api/options/book")) return new Response(JSON.stringify({ positions: [] }), { status: 200 });
      return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
    }),
  );
  const n = (p: string) => calls.filter((u) => u === p || u.startsWith(p)).length;
  return { calls, news: () => n("/api/news"), desk: () => n("/api/workspace"), opt: () => n("/api/options/book") };
}

const ON = { display: { newsMarkers: true }, trade: { costBasisLine: true, openOrderLines: true, optionPositions: true } };

describe("Chart Settings 1B — passive reads gated on active, visible, unpaused", () => {
  beforeEach(() => {
    chartMock.charts.length = 0;
    localStorage.clear();
    sessionStorage.clear();
    resetChartSettingsStateForTests();
    document.body.innerHTML = "";
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("a paused chart with toggles ON makes 0 reads; unpause reads once; active refreshes on TTL; pause and dispose stop", async () => {
    const m = mockServer();
    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1Y", size: "1D", settings: ON as any } });
    host.append(v.menus, v.el);
    v.setPaused?.(true);
    await v.show("NVDA");
    await settle();
    expect([m.news(), m.desk(), m.opt()]).toEqual([0, 0, 0]);

    v.setOverrides(ON as any);
    await settle();
    await vi.advanceTimersByTimeAsync(120_000);
    expect([m.news(), m.desk(), m.opt()]).toEqual([0, 0, 0]);

    v.setPaused?.(false);
    await settle();
    expect([m.news(), m.desk(), m.opt()]).toEqual([1, 1, 1]);

    await vi.advanceTimersByTimeAsync(15_000);
    await settle();
    expect([m.desk(), m.opt()]).toEqual([2, 2]);
    expect(m.news()).toBe(1);
    await vi.advanceTimersByTimeAsync(45_000);
    await settle();
    expect(m.news()).toBe(2);

    v.setPaused?.(true);
    const before = [m.news(), m.desk(), m.opt()];
    await vi.advanceTimersByTimeAsync(180_000);
    await settle();
    expect([m.news(), m.desk(), m.opt()]).toEqual(before);

    v.setPaused?.(false);
    await settle();
    v.dispose();
    const afterDispose = [m.news(), m.desk(), m.opt()];
    await vi.advanceTimersByTimeAsync(180_000);
    await settle();
    expect([m.news(), m.desk(), m.opt()]).toEqual(afterDispose);
  });

  it("pausing during a pending workspace read sends no options read; resume reads normally", async () => {
    let release!: () => void;
    const hold = { p: new Promise<void>((r) => (release = r)) };
    const m = mockServer(hold);
    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1Y", size: "1D", settings: ON as any } });
    host.append(v.menus, v.el);
    await v.show("NVDA");
    await settle();
    expect(m.desk()).toBe(1);
    expect(m.opt()).toBe(0);

    v.setPaused?.(true);
    release();
    await settle();
    expect(m.opt()).toBe(0);

    v.setPaused?.(false);
    await settle();
    expect(m.opt()).toBe(1);
    v.dispose();
  });
});

