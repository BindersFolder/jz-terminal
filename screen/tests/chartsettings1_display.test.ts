// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const chartMock = vi.hoisted(() => {
  const charts: any[] = [];
  function makeChart(container: HTMLElement, initOpts: any) {
    const pane = () => ({ height: 220, setHeight(h: number) { this.height = h; }, getHeight() { return this.height; } });
    const panes: any[] = [pane()];
    const rightScaleOpts: any = { mode: 0 };
    const tsOpts: any = {};
    const rangeListeners = new Set<() => void>();
    const crossListeners = new Set<(p: any) => void>();
    const ts = {
      range: null as any,
      opts: tsOpts,
      logicalToCoordinate: (l: number) => l * 45 + 20,
      coordinateToLogical: (x: number) => (x - 20) / 45,
      width: () => 500,
      subscribeVisibleLogicalRangeChange: (fn: () => void) => rangeListeners.add(fn),
      unsubscribeVisibleLogicalRangeChange: (fn: () => void) => rangeListeners.delete(fn),
      setVisibleLogicalRange(r: any) {
        ts.range = r;
        for (const fn of rangeListeners) fn();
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
      panes: () => panes,
      removePane: (i: number) => panes.splice(i, 1),
      emitCrosshair(p: any) {
        for (const fn of crossListeners) fn(p);
      },
      emitRange(r: any) {
        ts.setVisibleLogicalRange(r);
      },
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
          priceToCoordinate: (p: number) => 200 - (p - 10) * 15,
          coordinateToPrice: (y: number) => 10 + (200 - y) / 15,
        };
        c.series.push(s);
        return s;
      },
      removeSeries(s: any) {
        c.series = c.series.filter((x: any) => x !== s);
      },
      subscribeCrosshairMove: (fn: (p: any) => void) => crossListeners.add(fn),
      unsubscribeCrosshairMove: (fn: (p: any) => void) => crossListeners.delete(fn),
      subscribeClick() {},
      unsubscribeClick() {},
      paneSize: () => ({ width: 500, height: 220 }),
      priceScale: (id: string) => ({
        width: () => 56,
        applyOptions: (o: any) => {
          if (id === "right") Object.assign(rightScaleOpts, o);
        },
      }),
      timeScale: () => ts,
      remove() {},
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

import * as srOptions from "../src/srzones";
import { chartView } from "../src/chart";
import { resetChartSettingsStateForTests } from "../src/chartsettings";
import { pickIn } from "./chartpick";

const DAILY_BARS = [
  { time: "2026-06-01", open: 12.4, high: 13.1, low: 12.1, close: 12.9, volume: 120_000 },
  { time: "2026-06-02", open: 12.9, high: 14.82, low: 12.7, close: 14.5, volume: 240_000 },
  { time: "2026-06-03", open: 14.5, high: 14.6, low: 13.2, close: 13.5, volume: 180_000 },
  { time: "2026-06-04", open: 13.5, high: 13.9, low: 12.5, close: 13.8, volume: 150_000 },
];

const d0 = Date.UTC(2026, 5, 3, 0, 0, 0) / 1000;
const INTRA_BARS = [
  { time: d0 + 2 * 3600, utc: d0 + 6 * 3600, sess: "night", open: 13.0, high: 13.2, low: 12.9, close: 13.1, volume: 8_000 },
  { time: d0 + 4 * 3600, utc: d0 + 8 * 3600, sess: "pre", open: 13.1, high: 13.5, low: 13.0, close: 13.4, volume: 20_000 },
  { time: d0 + 9 * 3600 + 1800, utc: d0 + 13 * 3600 + 1800, sess: "regular", open: 13.4, high: 14.82, low: 13.3, close: 14.6, volume: 190_000 },
  { time: d0 + 10 * 3600, utc: d0 + 14 * 3600, sess: "regular", open: 14.6, high: 14.7, low: 14.0, close: 14.2, volume: 140_000 },
  { time: d0 + 16 * 3600, utc: d0 + 20 * 3600, sess: "post", open: 14.2, high: 14.4, low: 12.1, close: 12.4, volume: 35_000 },
];

async function settle() {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
}

describe("Chart Settings 1 — Tab 1: Chart Display", () => {
  beforeEach(() => {
    chartMock.charts.length = 0;
    localStorage.clear();
    sessionStorage.clear();
    resetChartSettingsStateForTests();
    document.body.innerHTML = "";
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      cb(0);
      return 1;
    });
  });

  it("toggles crosshair visibility, switches top_bar / floating_box / both readouts, and clamps floating box inside pane", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        if (u.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: DAILY_BARS, src: "IBKR", read_at_utc: "2026-06-04T20:00:00Z" }), { status: 200 });
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1Y", size: "1D" } });
    host.append(v.menus, v.el);
    await v.show("SOFI");

    const inst = chartMock.charts[0];
    const topRead = host.querySelector(".cv-read") as HTMLElement;
    const floatRead = host.querySelector(".cv-float-read") as HTMLElement;

    inst.emitCrosshair({ point: { x: 120, y: 80 }, logical: 1 });
    expect(topRead.hidden).toBe(false);
    expect(floatRead.hidden).toBe(true);

    v.setOverrides({ display: { readoutStyle: "floating_box" } });
    inst.emitCrosshair({ point: { x: 495, y: 215 }, logical: 1 });
    expect(topRead.hidden).toBe(true);
    expect(floatRead.hidden).toBe(false);
    expect(floatRead.textContent).toContain("H 14.82");
    expect(floatRead.textContent).toContain("▲");
    const leftPx = Number.parseInt(floatRead.style.left, 10);
    const topPx = Number.parseInt(floatRead.style.top, 10);
    expect(leftPx).toBeLessThanOrEqual(500 - 240 - 6);
    expect(topPx).toBeLessThanOrEqual(220 - 62 - 6);

    v.setOverrides({ display: { readoutStyle: "both" } });
    inst.emitCrosshair({ point: { x: 100, y: 60 }, logical: 2 });
    expect(topRead.hidden).toBe(false);
    expect(floatRead.hidden).toBe(false);

    v.setOverrides({ display: { crosshair: false, readoutStyle: "both" } });
    expect(inst.opts.crosshair.mode).toBe(2);
    expect(floatRead.hidden).toBe(true);
    v.dispose();
  });

  it("applies tight / normal / wide candle spacing and updates visible-range ▲ H / ▼ L marks on pan/zoom without API calls", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        calls.push(u);
        if (u.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: DAILY_BARS, src: "IBKR", read_at_utc: "2026-06-04T20:00:00Z" }), { status: 200 });
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1Y", size: "1D", settings: { display: { candleSpacing: "tight", highLowMarks: true } } } });
    host.append(v.menus, v.el);
    await v.show("SOFI");

    const inst = chartMock.charts[0];
    expect(inst.timeScale().opts.barSpacing).toBe(4);
    expect(host.querySelector(".cv-hl-high")?.textContent).toBe("▲ H 14.82");
    expect(host.querySelector(".cv-hl-low")?.textContent).toBe("▼ L 12.10");

    v.setOverrides({ display: { candleSpacing: "wide", highLowMarks: true } });
    expect(inst.timeScale().opts.barSpacing).toBe(11);

    calls.length = 0;
    inst.emitRange({ from: 2, to: 3 });
    expect(calls).toEqual([]);
    expect(host.querySelector(".cv-hl-high")?.textContent).toBe("▲ H 14.60");
    expect(host.querySelector(".cv-hl-low")?.textContent).toBe("▼ L 12.50");
    v.dispose();
  });

  it("switches volume between separate pane, overlaid on price (bottom 20%), and off in sync with the Volume indicator", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        if (u.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: DAILY_BARS, src: "IBKR", read_at_utc: "2026-06-04T20:00:00Z" }), { status: 200 });
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1Y", size: "1D" } });
    host.append(v.menus, v.el);
    await v.show("SOFI");
    const inst = chartMock.charts[0];

    let vol = inst.series.find((s: any) => s.opts.priceScaleId === "vol");
    expect(vol.paneIndex).toBe(1);
    expect(v.state().inds).toContain("volume");

    v.setOverrides({ display: { volumePlacement: "overlaid" } });
    vol = inst.series.find((s: any) => s.opts.priceScaleId === "vol");
    expect(vol.paneIndex).toBe(0);
    expect(vol.scaleOpts.scaleMargins).toEqual({ top: 0.8, bottom: 0 });
    expect(v.state().inds).toContain("volume");

    v.setOverrides({ display: { volumePlacement: "off" } });
    expect(inst.series.find((s: any) => s.opts.priceScaleId === "vol")).toBeUndefined();
    expect(v.state().inds).not.toContain("volume");

    pickIn(host, "ind", "Volume");
    expect(v.state().inds).toContain("volume");
    expect(inst.series.find((s: any) => s.opts.priceScaleId === "vol")).toBeDefined();
    v.dispose();
  });

  it("draws intraday session boundary markers (ON, PRE, REG, POST) and cached plain-text News N markers (skipping /api/news when off)", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        calls.push(u);
        if (u.startsWith("/api/market/bars")) {
          return new Response(JSON.stringify({ bars: INTRA_BARS, src: "IBKR", read_at_utc: "2026-06-03T20:00:00Z" }), { status: 200 });
        }
        if (u.startsWith("/api/news")) {
          return new Response(
            JSON.stringify({
              items: [
                {
                  id: 99,
                  published_at: "2026-06-03T13:45:00Z",
                  source: "SEC",
                  headline: '8-K filed <img src=x onerror="window.__newsXss=1"><b>guidance raised</b>',
                },
              ],
            }),
            { status: 200 },
          );
        }
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1D", size: "30m", settings: { display: { sessionMarkers: true, newsMarkers: false } } } });
    host.append(v.menus, v.el);
    await v.show("NVDA");
    await settle();

    expect(calls.some((u) => u.startsWith("/api/news"))).toBe(false);

    // The candle of the night before the day is a scroll to the left.
    chartMock.charts.at(-1).emitRange({ from: -0.5, to: 4.5 });
    const sessCodes = [...host.querySelectorAll(".cv-sess-tag")].map((el) => el.textContent);
    expect(sessCodes).toEqual(["ON", "PRE", "REG", "POST"]);

    v.setOverrides({ display: { sessionMarkers: true, newsMarkers: true } });
    await settle();
    expect(calls.filter((u) => u.startsWith("/api/news")).length).toBe(1);

    const pin = host.querySelector("button.cv-news-pin") as HTMLButtonElement;
    expect(pin).not.toBeNull();
    expect(pin.textContent).toBe("N");
    expect(pin.getAttribute("data-bar")).toBe("2");

    pin.click();
    const pop = host.querySelector(".cv-news-pop") as HTMLElement;
    expect(pop).not.toBeNull();
    expect(pop.textContent).toContain("SEC");
    expect(pop.textContent).toContain("NY");
    expect(pop.textContent).toContain('8-K filed <img src=x onerror="window.__newsXss=1"><b>guidance raised</b>');
    expect(pop.querySelectorAll("img, b").length).toBe(0);
    expect((window as any).__newsXss).toBeUndefined();

    v.setOverrides({ display: { sessionMarkers: false, newsMarkers: true } });
    await settle();
    expect(calls.filter((u) => u.startsWith("/api/news")).length).toBe(1);

    v.dispose();
  });

  it("S/R draws zones from the chart's own bars, off at first, kept on this device, with its options in the settings menu and no reads", async () => {
    const mids = [10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 19, 18, 17, 16, 15, 16, 17, 18, 19, 20.6, 19, 18, 17, 16, 15, 14, 13, 12];
    const bars = mids.map((m, i) => ({ time: `2026-05-${String(i + 1).padStart(2, "0")}`, open: m, high: m + 0.5, low: m - 0.5, close: m, volume: 1000 }));
    const calls: { u: string; method: string }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any, init?: RequestInit) => {
        const u = typeof input === "string" ? input : input.url;
        calls.push({ u, method: init?.method ?? "GET" });
        if (u.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars, src: "IBKR", read_at_utc: "2026-05-29T20:00:00Z" }), { status: 200 });
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1Y", size: "1D" } });
    host.append(v.menus, v.el);
    await v.show("SOFI");
    await settle();

    const sr = host.querySelector("button.cv-sr-btn") as HTMLButtonElement;
    expect(sr.textContent).toBe("Support lines");
    expect(sr.getAttribute("aria-pressed")).toBe("false");
    expect(host.querySelectorAll(".cv-sr").length).toBe(0);

    calls.length = 0;
    sr.click();
    expect(sr.getAttribute("aria-pressed")).toBe("true");
    expect(localStorage.getItem("chart.sr")).toBe("true");
    const zones = [...host.querySelectorAll<HTMLElement>(".cv-sr")];
    expect(zones.map((z) => z.className)).toEqual(["cv-sr res"]);
    expect(zones[0].querySelector(".cv-sr-tip")?.textContent).toBe("Resistance 20.50–21.10 · 2 touches");
    chartMock.charts[0].emitRange({ from: 5, to: 20 });
    expect(host.querySelectorAll(".cv-sr").length).toBe(1);
    expect(calls).toEqual([]);

    const coord = vi.spyOn(chartMock.charts[0].series[0], "priceToCoordinate");
    for (const [y, edge] of [[4, "top"], [216, "bot"]] as const) {
      coord.mockReturnValue(y);
      chartMock.charts[0].emitRange({ from: 5, to: 20 });
      expect(host.querySelector(`.cv-sr.sr-tip-${edge}`)).not.toBeNull();
    }
    coord.mockRestore();

    (host.querySelector("button.cv-gear") as HTMLButtonElement).click();
    const count = document.body.querySelector('select[data-setting="sr.count"]') as HTMLSelectElement;
    expect(count.value).toBe("3");
    const close = document.body.querySelector('select[data-setting="sr.closeness"]') as HTMLSelectElement;
    close.value = "0.25";
    close.dispatchEvent(new Event("change"));
    expect(JSON.parse(localStorage.getItem("chart.sr.opts") ?? "null")).toEqual({ count: 3, lookback: 200, closeness: 0.25 });
    expect(host.querySelectorAll(".cv-sr").length).toBe(0);
    expect(calls).toEqual([]);
    srOptions.saveSrOpts(srOptions.SR_DEFAULTS);
    expect(host.querySelector(".cv-sr")).not.toBeNull();
    const loading = v.show("ABC");
    expect(host.querySelector(".cv-sr")).toBeNull();
    await loading;
    expect(host.querySelector(".cv-sr")).not.toBeNull();
    const read = vi.spyOn(srOptions, "loadSrOpts");
    v.dispose();
    expect(host.querySelector(".cv-sr")).toBeNull();
    srOptions.saveSrOpts({ ...srOptions.SR_DEFAULTS, count: 1 });
    expect(read).not.toHaveBeenCalled();
    read.mockRestore();

    const again = chartView();
    expect((again.menus.querySelector("button.cv-sr-btn") as HTMLButtonElement).getAttribute("aria-pressed")).toBe("true");
    again.dispose();
  });
});
