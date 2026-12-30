// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");

const chartMock = vi.hoisted(() => {
  const charts: any[] = [];
  function makeChart(container: HTMLElement, initOpts: any) {
    const pane = () => ({ height: 220, setHeight(h: number) { this.height = h; }, getHeight() { return this.height; } });
    const panes: any[] = [pane()];
    const rightScaleOpts: any = { mode: 0 };
    const tsOpts: any = {};
    const crossListeners = new Set<(p: any) => void>();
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
      emitCrosshair(p: any) {
        for (const fn of crossListeners) fn(p);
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
          priceToCoordinate: (p: number) => 200 - (p - 50) * 10,
          coordinateToPrice: (y: number) => 50 + (200 - y) / 10,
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

import { chartView } from "../src/chart";
import { CANDLE_PALETTES, CANDLE_PRESETS, resetChartSettingsStateForTests } from "../src/chartsettings";
import { menuBtn, menuList } from "./chartpick";

const d0 = Date.UTC(2026, 5, 3, 0, 0, 0) / 1000;
const INTRA_BARS = [
  { time: d0 + 2 * 3600, utc: d0 + 6 * 3600, sess: "night", open: 52.0, high: 52.4, low: 51.8, close: 52.2, volume: 9_000 },
  { time: d0 + 4 * 3600 + 1800, utc: d0 + 8 * 3600 + 1800, sess: "pre", open: 52.2, high: 53.0, low: 52.1, close: 52.8, volume: 22_000 },
  { time: d0 + 9 * 3600 + 1800, utc: d0 + 13 * 3600 + 1800, sess: "regular", open: 52.8, high: 54.5, low: 52.5, close: 54.1, volume: 180_000 },
  { time: d0 + 10 * 3600, utc: d0 + 14 * 3600, sess: "regular", open: 54.1, high: 54.2, low: 53.1, close: 53.4, volume: 140_000 },
  { time: d0 + 16 * 3600 + 1800, utc: d0 + 20 * 3600 + 1800, sess: "post", open: 53.4, high: 54.8, low: 53.2, close: 54.6, volume: 40_000 },
];

describe("Chart Settings 1 — Tab 2: Appearance", () => {
  beforeEach(() => {
    chartMock.charts.length = 0;
    localStorage.clear();
    sessionStorage.clear();
    resetChartSettingsStateForTests();
    document.body.innerHTML = "";
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        if (u.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: INTRA_BARS, src: "IBKR", read_at_utc: "2026-06-03T20:00:00Z" }), { status: 200 });
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );
  });

  it("applies grid modes (both, horizontal, vertical, off), watermark text, and curated backgrounds", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1D", size: "30m" } });
    host.append(v.menus, v.el);
    await v.show("NVDA");
    const inst = chartMock.charts[0];
    const wm = host.querySelector(".cv-watermark") as HTMLElement;

    expect(wm.hidden).toBe(true);
    expect(inst.opts.layout.background.color).toBe("#000000");

    v.setOverrides({ appearance: { grid: "horizontal", watermark: true, background: "#0b0d10" } });
    expect(inst.opts.grid.horzLines.visible).toBe(true);
    expect(inst.opts.grid.vertLines.visible).toBe(false);
    expect(inst.opts.layout.background.color).toBe("#0b0d10");
    expect(wm.hidden).toBe(false);
    expect(wm.textContent).toBe("NVDA · 30m");

    v.setOverrides({ appearance: { grid: "vertical", background: "#11161d" } });
    expect(inst.opts.grid.vertLines.visible).toBe(true);
    expect(inst.opts.grid.horzLines.visible).toBe(false);
    expect(inst.opts.layout.background.color).toBe("#11161d");

    v.setOverrides({ appearance: { grid: "off" } });
    expect(inst.opts.grid.vertLines.visible).toBe(false);
    expect(inst.opts.grid.horzLines.visible).toBe(false);
    v.dispose();
  });

  it("shades pre-market, after-hours and overnight distinctly with subtle/medium strength and syncs with sessions indicator", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1D", size: "30m" } });
    host.append(v.menus, v.el);
    await v.show("NVDA");
    const inst = chartMock.charts[0];
    inst.timeScale().setVisibleLogicalRange({ from: 0, to: 4 });

    expect(inst.series.find((s: any) => s.opts.priceScaleId === "sess")).toBeUndefined();

    v.setOverrides({ appearance: { preMarketShading: true, afterHoursShading: false, overnightShading: false, shadingStrength: "subtle" } });
    expect(v.state().inds).toContain("sessions");
    let shade = inst.series.find((s: any) => s.opts.priceScaleId === "sess");
    expect(shade.data.length).toBe(1);
    expect(shade.data[0].color).toContain("0.09");

    v.setOverrides({ appearance: { preMarketShading: true, afterHoursShading: true, overnightShading: true, shadingStrength: "medium" } });
    shade = inst.series.find((s: any) => s.opts.priceScaleId === "sess");
    expect(shade.data.length).toBe(3);
    expect(shade.data[0].color).toContain("0.15");
    expect(shade.data[1].color).toContain("0.18");
    expect(shade.data[2].color).toContain("0.18");

    menuBtn(host, "ind").click();
    const sessItem = [...menuList(host, "ind").querySelectorAll("button")].find((b) => b.textContent?.startsWith("Session shading"))!;
    sessItem.click();
    expect(v.state().inds).not.toContain("sessions");
    expect(inst.series.find((s: any) => s.opts.priceScaleId === "sess")).toBeUndefined();
    v.dispose();
  });

  it("keeps arrows and words beside colours across EVERY candle colour preset (green_red, cyan_orange, white_amber)", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({
      state: {
        range: "1D",
        size: "30m",
        inds: ["volume", "ema9"],
        settings: { display: { highLowMarks: true, readoutStyle: "both" }, appearance: { liveOpenBarHighlight: true } },
      },
    });
    host.append(v.menus, v.el);
    await v.show("NVDA");
    const inst = chartMock.charts[0];
    inst.timeScale().setVisibleLogicalRange({ from: 0, to: 4 });

    for (const preset of CANDLE_PRESETS) {
      v.setOverrides({
        display: { highLowMarks: true, readoutStyle: "both" },
        appearance: { candlePreset: preset, liveOpenBarHighlight: true },
      });
      const pal = CANDLE_PALETTES[preset];
      const main = inst.series.find((s: any) => s.kind === "candles");
      expect(main.opts.upColor).toBe(pal.up);
      expect(main.opts.downColor).toBe(pal.down);

      inst.emitCrosshair({ point: { x: 110, y: 70 }, logical: 2 });
      expect(host.querySelector(".cv-read")?.textContent).toMatch(/▲ \d+\.\d{2} \(\d+\.\d{2}%\)/);
      expect(host.querySelector(".cv-float-read")?.textContent).toMatch(/▲ \d+\.\d{2} \(\d+\.\d{2}%\)/);

      inst.emitCrosshair({ point: { x: 155, y: 80 }, logical: 3 });
      expect(host.querySelector(".cv-read")?.textContent).toMatch(/▼ \d+\.\d{2} \(\d+\.\d{2}%\)/);
      expect(host.querySelector(".cv-float-read")?.textContent).toMatch(/▼ \d+\.\d{2} \(\d+\.\d{2}%\)/);

      expect(host.querySelector(".cv-hl-high")?.textContent).toMatch(/^▲ H \d+\.\d{2}$/);
      expect(host.querySelector(".cv-hl-low")?.textContent).toMatch(/^▼ L \d+\.\d{2}$/);

      expect(host.querySelector(".cv-openbar-dot")?.textContent).toMatch(/^[▲▼] OPEN BAR$/);

      if (preset !== "green_red") {
        expect(host.querySelector(".cv-legend")?.textContent).toContain("▲ UP / ▼ DOWN");
      }
    }
    v.dispose();
  });

  it("suppresses live open-bar pulse animation under prefers-reduced-motion: reduce", async () => {
    vi.stubGlobal("matchMedia", (q: string) => ({
      matches: q.includes("prefers-reduced-motion: reduce"),
      media: q,
      addEventListener() {},
      removeEventListener() {},
    }));

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({ state: { range: "1D", size: "30m", settings: { appearance: { liveOpenBarHighlight: true } } } });
    host.append(v.menus, v.el);
    await v.show("NVDA");

    const badge = host.querySelector(".cv-openbar-dot") as HTMLElement;
    expect(badge.hidden).toBe(false);
    expect(badge.classList.contains("reduced")).toBe(true);

    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toContain("@media (prefers-reduced-motion: reduce)");
    expect(css).toMatch(/\.cv-openbar-dot\s*\{\s*animation:\s*none\s*!important;\s*\}/);
    v.dispose();
  });
});
