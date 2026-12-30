// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const chartMock = vi.hoisted(() => {
  const charts: any[] = [];
  function makeChart(container: HTMLElement, initOpts: any) {
    const pane = () => ({
      height: 220,
      setHeight(h: number) {
        this.height = h;
      },
      getHeight() {
        return this.height;
      },
    });
    const panes: any[] = [pane()];
    const rightScaleOpts: any = { mode: initOpts?.rightPriceScale?.mode ?? 0 };
    const tsOpts: any = {};
    const ts = {
      range: null as any,
      opts: tsOpts,
      logicalToCoordinate: (l: number) => l * 45 + 24,
      coordinateToLogical: (x: number) => (x - 24) / 45,
      width: () => 500,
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
          removePriceLine: (pl: any) => {
            const idx = priceLines.indexOf(pl);
            if (idx >= 0) priceLines.splice(idx, 1);
          },
          priceToCoordinate: (p: number) => 200 - (p - 50) * 4,
          coordinateToPrice: (y: number) => 50 + (200 - y) / 4,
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

import { chartClock, chartView, IND_COLOR, type SchwabStatus } from "../src/chart";
import { resetChartSettingsStateForTests } from "../src/chartsettings";
import { pickIn } from "./chartpick";

const wall = (y: number, mo: number, d: number, hh: number, mm: number) => Date.UTC(y, mo - 1, d, hh, mm) / 1000;

const DAILY_BARS = [
  { time: "2026-11-27", open: 50.0, high: 52.0, low: 49.5, close: 51.2, volume: 120_000 },
  { time: "2026-11-30", open: 51.6, high: 53.4, low: 51.1, close: 52.8, volume: 140_000 },
];

const MIXED_INTRA_BARS = [
  { time: wall(2026, 11, 27, 15, 55), utc: Date.UTC(2026, 10, 27, 20, 55) / 1000, open: 50.8, high: 51.3, low: 50.7, close: 51.2, volume: 9_000, vwap: 51.0, sess: "regular" },
  { time: wall(2026, 11, 30, 8, 30), utc: Date.UTC(2026, 10, 30, 13, 30) / 1000, open: 51.3, high: 51.7, low: 51.2, close: 51.5, volume: 4_000, vwap: 51.4, sess: "pre" },
  { time: wall(2026, 11, 30, 9, 30), utc: Date.UTC(2026, 10, 30, 14, 30) / 1000, open: 51.6, high: 52.4, low: 51.5, close: 52.1, volume: 22_000, vwap: 51.9, sess: "regular" },
  { time: wall(2026, 11, 30, 9, 35), utc: Date.UTC(2026, 10, 30, 14, 35) / 1000, open: 52.1, high: 53.0, low: 52.0, close: 52.8, volume: 19_000, vwap: 52.3, sess: "regular" },
  { time: wall(2026, 11, 30, 16, 5), utc: Date.UTC(2026, 10, 30, 21, 5) / 1000, open: 52.8, high: 53.1, low: 52.6, close: 52.9, volume: 5_000, vwap: 52.4, sess: "post" },
];

const OVERNIGHT_BAR = {
  time: wall(2026, 11, 30, 20, 5),
  utc: Date.UTC(2026, 11, 1, 1, 5) / 1000,
  open: 52.9,
  high: 53.2,
  low: 52.7,
  close: 53.05,
  volume: 2_500,
  vwap: 52.5,
  sess: "night",
};

const SCHWAB_PROBED: SchwabStatus = {
  signed_in: true,
  offers: [
    ["1m", "1 D"],
    ["5m", "1 D"],
    ["5m", "5 D"],
    ["1d", "1 Y"],
  ],
  ext: true,
  offers_src: "probe",
  safe: true,
  phase: "regular",
  session: { day: "2026-11-30", trading: true, close: "16:00" },
};

async function settle() {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
}

describe("Chart Settings 1 — Tab 4: Axis", () => {
  const origNow = chartClock.now;
  const origMono = chartClock.mono;

  beforeEach(() => {
    chartMock.charts.length = 0;
    localStorage.clear();
    sessionStorage.clear();
    resetChartSettingsStateForTests();
    document.body.innerHTML = "";
    Object.defineProperty(document, "hidden", { value: false, configurable: true });
    chartClock.now = origNow;
    chartClock.mono = origMono;
  });

  afterEach(() => {
    vi.useRealTimers();
    Object.defineProperty(document, "hidden", { value: false, configurable: true });
    chartClock.now = origNow;
    chartClock.mono = origMono;
  });

  it("syncs X-axis Regular / Extended / Overnight-24H with EXT and shows graceful fallback when overnight bars are unavailable", async () => {
    let includeOvernight = false;
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        calls.push(u);
        if (u.startsWith("/api/market/bars")) {
          const bars = includeOvernight ? [...MIXED_INTRA_BARS, OVERNIGHT_BAR] : MIXED_INTRA_BARS;
          return new Response(
            JSON.stringify({
              bars,
              src: "Schwab",
              read_at_utc: "2026-11-30T14:37:00Z",
              session: { day: "2026-11-30", trading: true, close: "16:00" },
            }),
            { status: 200 },
          );
        }
        if (u.startsWith("/api/schwab/quote")) {
          return new Response(
            JSON.stringify({
              symbol: "NVDA",
              last: 52.8,
              bid: 52.75,
              ask: 52.85,
              open: 51.6,
              close: 51.2,
              quote_time: Date.UTC(2026, 10, 30, 14, 37),
              age_s: 1,
              realtime: true,
              phase: "regular",
              session: { day: "2026-11-30", trading: true, close: "16:00" },
              src: "Schwab quote",
            }),
            { status: 200 },
          );
        }
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({
      schwab: SCHWAB_PROBED,
      state: { source: "schwab", range: "1D", size: "5m", ext: false },
    });
    host.append(v.menus, v.el);
    await v.show("NVDA");
    await settle();

    const extBtn = host.querySelector(".cv-ext") as HTMLButtonElement;
    expect(extBtn.getAttribute("aria-pressed")).toBe("false");

    v.setOverrides({ axis: { sessionHours: "regular" } });
    await settle();
    const chartInst = chartMock.charts.at(-1)!;
    expect(chartInst.series[0].data.length).toBe(3);

    v.setOverrides({ axis: { sessionHours: "extended" } });
    await settle();
    expect(extBtn.getAttribute("aria-pressed")).toBe("true");
    expect(calls.some((u) => u.includes("&ext=1"))).toBe(true);
    expect(chartInst.series[0].data.length).toBe(5);

    v.setOverrides({ axis: { sessionHours: "overnight" } });
    await settle();
    const axisNote = host.querySelector(".cv-axis-note") as HTMLElement;
    expect(axisNote.hidden).toBe(false);
    expect(axisNote.textContent).toBe("Overnight bars unavailable from Schwab");
    expect(chartInst.series[0].data.length).toBe(5);

    includeOvernight = true;
    extBtn.click();
    await settle();
    expect(extBtn.getAttribute("aria-pressed")).toBe("false");
    expect(v.effectiveSettings().axis.sessionHours).toBe("regular");

    v.setOverrides({ axis: { sessionHours: "overnight" } });
    await settle();
    expect(extBtn.getAttribute("aria-pressed")).toBe("true");
    expect(axisNote.hidden).toBe(true);
    expect(chartInst.series[0].data.length).toBe(6);

    v.dispose();
  });

  it("toggles Y-axis Linear vs Logarithmic scale mode and disables dividend-adjusted on unsupported sources without faking", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        if (u.startsWith("/api/market/bars")) {
          const isDaily = u.includes("size=1d");
          return new Response(
            JSON.stringify({
              bars: isDaily ? DAILY_BARS : MIXED_INTRA_BARS,
              adjusted: false,
              src: u.includes("source=schwab") ? "Schwab" : "IBKR",
              read_at_utc: "2026-11-30T14:37:00Z",
            }),
            { status: 200 },
          );
        }
        if (u.startsWith("/api/schwab/quote")) {
          return new Response(JSON.stringify({ symbol: "GLDM", last: 52.8, realtime: true, phase: "regular", quote_time: Date.UTC(2026, 10, 30, 14, 37), age_s: 1 }), { status: 200 });
        }
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1Y", size: "1D" } });
    host.append(v.menus, v.el);
    await v.show("GLDM");
    await settle();

    const c = chartMock.charts.at(-1)!;
    expect(c.rightScaleOpts.mode).toBe(0);

    v.setOverrides({ axis: { scaleMode: "logarithmic" } });
    expect(c.rightScaleOpts.mode).toBe(1);
    v.setOverrides({ axis: { scaleMode: "linear" } });
    expect(c.rightScaleOpts.mode).toBe(0);

    const gear = host.querySelector(".cv-gear") as HTMLButtonElement;
    gear.click();
    const axisTab = document.body.querySelector("#cs-tab-axis") as HTMLButtonElement;
    axisTab.click();
    const adjDaily = document.body.querySelector('select[data-setting="axis.priceAdjustment"]') as HTMLSelectElement;
    expect(adjDaily.disabled).toBe(false);
    (document.body.querySelector(".cs-close") as HTMLButtonElement).click();

    v.setOverrides({ axis: { priceAdjustment: "dividend_adjusted" } });
    const axisNote = host.querySelector(".cv-axis-note") as HTMLElement;
    expect(axisNote.hidden).toBe(false);
    expect(axisNote.textContent).toContain("Controlled by data source");
    expect(c.series[0].data.map((d: any) => d.close)).toEqual([51.2, 52.8]);

    const range1D = [...host.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === "1D") as HTMLButtonElement;
    range1D.click();
    await settle();
    gear.click();
    (document.body.querySelector("#cs-tab-axis") as HTMLButtonElement).click();
    const adjIntra = document.body.querySelector('select[data-setting="axis.priceAdjustment"]') as HTMLSelectElement;
    expect(adjIntra.disabled).toBe(true);
    expect(adjIntra.closest(".cs-row")?.textContent).toContain("Controlled by data source");
    (document.body.querySelector(".cs-close") as HTMLButtonElement).click();
    v.dispose();

    const hostSw = document.createElement("div");
    document.body.append(hostSw);
    const vSw = chartView({ schwab: SCHWAB_PROBED, state: { source: "schwab", range: "1Y", size: "1D" } });
    hostSw.append(vSw.menus, vSw.el);
    await vSw.show("GLDM");
    await settle();
    (hostSw.querySelector(".cv-gear") as HTMLButtonElement).click();
    (document.body.querySelector("#cs-tab-axis") as HTMLButtonElement).click();
    const adjSw = document.body.querySelector('select[data-setting="axis.priceAdjustment"]') as HTMLSelectElement;
    expect(adjSw.disabled).toBe(true);
    expect(adjSw.closest(".cs-row")?.textContent).toContain("Controlled by data source");
    vSw.dispose();
  });

  it("derives bar-close countdown from serverClock + SIZE_SECS, ticks while visible, pauses when hidden/closed, and hides on daily+ bars", async () => {
    vi.useFakeTimers();
    let fakeDeviceMs = Date.parse("2026-11-30T14:37:55Z");
    let fakeMonoMs = 10_000;
    chartClock.now = () => fakeDeviceMs;
    chartClock.mono = () => fakeMonoMs;

    const advanceSec = (sec: number) => {
      fakeDeviceMs += sec * 1000;
      fakeMonoMs += sec * 1000;
      vi.advanceTimersByTime(sec * 1000);
    };

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        if (u.startsWith("/api/market/bars")) {
          const isDaily = u.includes("size=1d");
          const isHour = u.includes("size=1h");
          const hourBars = [
            { time: wall(2026, 11, 30, 9, 30), utc: Date.UTC(2026, 10, 30, 14, 30) / 1000, open: 51.6, high: 53.0, low: 51.5, close: 52.8, volume: 40_000, sess: "regular" },
          ];
          return new Response(
            JSON.stringify({
              bars: isDaily ? DAILY_BARS : isHour ? hourBars : MIXED_INTRA_BARS.slice(0, 4),
              src: "IBKR",
              read_at_utc: "2026-11-30T14:38:15Z",
              session: { day: "2026-11-30", trading: true, close: "16:00" },
            }),
            { status: 200 },
          );
        }
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({
      state: {
        range: "5D",
        size: "5m",
        settings: { axis: { barCloseCountdown: true } },
      },
    });
    host.append(v.menus, v.el);
    const showP = v.show("GLDM");
    await vi.advanceTimersByTimeAsync(10);
    await showP;

    const cd = host.querySelector(".cv-countdown-tag") as HTMLElement;
    expect(cd.hidden).toBe(false);
    expect(cd.textContent).toBe("52.80 · 01:45");

    advanceSec(5);
    expect(cd.textContent).toBe("52.80 · 01:40");

    Object.defineProperty(document, "hidden", { value: true, configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    advanceSec(10);
    expect(cd.textContent).toBe("52.80 · 01:40");

    Object.defineProperty(document, "hidden", { value: false, configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(cd.textContent).toBe("52.80 · 01:30");

    pickIn(host, "size", "1 hour");
    await vi.advanceTimersByTimeAsync(10);
    expect(cd.hidden).toBe(false);
    expect(cd.textContent).toMatch(/^52\.80 · 00:\d\d:\d\d$/);

    fakeDeviceMs = Date.parse("2026-11-30T21:05:00Z");
    fakeMonoMs += 1000;
    vi.advanceTimersByTime(1000);
    expect(cd.hidden).toBe(true);

    fakeDeviceMs = Date.parse("2026-11-30T14:40:00Z");
    fakeMonoMs += 1000;
    const range1Y = [...host.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === "1Y") as HTMLButtonElement;
    range1Y.click();
    await vi.advanceTimersByTimeAsync(10);
    expect(cd.hidden).toBe(true);

    v.dispose();
  });

  it("toggles lastValueVisible on price-pane indicators and draws BID/ASK and OPEN/PREV CLOSE dotted lines with zero extra fetches", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        calls.push(u);
        if (u.startsWith("/api/market/bars")) {
          return new Response(
            JSON.stringify({
              bars: MIXED_INTRA_BARS,
              src: "IBKR",
              read_at_utc: "2026-11-30T14:37:00Z",
              session: { day: "2026-11-30", trading: true, close: "16:00" },
            }),
            { status: 200 },
          );
        }
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({
      state: {
        range: "1D",
        size: "5m",
        inds: ["volume", "vwap", "ema9", "ma20", "bb"],
      },
    });
    v.setStaticQuote?.({ symbol: "GLDM", bid: 52.74, ask: 52.86, open: 51.6, close: 51.2, src: "IBKR quote" });
    host.append(v.menus, v.el);
    await v.show("GLDM");
    await settle();

    const c = chartMock.charts.at(-1)!;
    const indLinesBefore = c.series.filter((s: any) => s.kind === "line" && s.paneIndex === 0);
    expect(indLinesBefore.length).toBeGreaterThanOrEqual(5);
    expect(indLinesBefore.every((s: any) => s.opts.lastValueVisible === false)).toBe(true);
    expect(c.series[0].priceLines).toEqual([]);

    const fetchesBefore = calls.length;

    v.setOverrides({
      axis: {
        lastIndicatorValues: true,
        bidAskLines: true,
        openPrevCloseLines: true,
      },
    });
    await settle();

    expect(calls.length).toBe(fetchesBefore);

    const indLinesAfter = c.series.filter((s: any) => s.kind === "line" && s.paneIndex === 0);
    expect(indLinesAfter.find((s: any) => s.opts.color === IND_COLOR.vwap)?.opts.lastValueVisible).toBe(true);
    expect(indLinesAfter.find((s: any) => s.opts.color === IND_COLOR.ema9)?.opts.lastValueVisible).toBe(true);
    expect(indLinesAfter.find((s: any) => s.opts.color === IND_COLOR.ma20)?.opts.lastValueVisible).toBe(true);
    expect(indLinesAfter.filter((s: any) => s.opts.color === IND_COLOR.bb).every((s: any) => s.opts.lastValueVisible === true)).toBe(true);

    const refLines = c.series[0].priceLines;
    expect(refLines.map((l: any) => [l.title, l.price, l.lineStyle, l.axisLabelVisible])).toEqual([
      ["BID", 52.74, 1, true],
      ["ASK", 52.86, 1, true],
      ["OPEN", 51.6, 1, true],
      ["PREV CLOSE", 51.2, 1, true],
    ]);

    v.setOverrides(undefined);
    await settle();
    expect(c.series[0].priceLines).toEqual([]);

    v.dispose();
  });
});
