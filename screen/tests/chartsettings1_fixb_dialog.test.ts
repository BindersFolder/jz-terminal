// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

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

import { DEFAULT_CHART_SETTINGS, cloneChartSettings } from "../src/chartsettings";
import { openChartSettingsDialog } from "../src/chartsettings_ui";
import { haltLinesOn } from "../src/haltlines";

describe("Chart Settings 1B — one Chart Settings dialog at a time", () => {
  beforeEach(() => {
    chartMock.charts.length = 0;
    document.body.innerHTML = "";
  });

  it("opening twice closes the first fully: one backdrop, one keydown listener, old preview disposed", () => {
    const add = vi.spyOn(window, "addEventListener");
    const rem = vi.spyOn(window, "removeEventListener");
    const ctx = () => ({
      symbol: () => "SPY",
      sizeLabel: () => "5m",
      priceAdjustmentSupported: () => false,
      effective: () => cloneChartSettings(DEFAULT_CHART_SETTINGS),
      hasOverrides: () => false,
      applyToThisChart: () => {},
      resetThisChart: () => {},
    });
    const live = () => add.mock.calls.filter((c) => c[0] === "keydown").length - rem.mock.calls.filter((c) => c[0] === "keydown").length;
    const a = openChartSettingsDialog(ctx());
    const pvA = chartMock.charts[chartMock.charts.length - 1];
    const b = openChartSettingsDialog(ctx());
    expect(document.querySelectorAll(".cs-back").length).toBe(1);
    expect(document.body.contains(a.el)).toBe(false);
    expect(pvA.removed).toBe(true);
    expect(live()).toBe(1);
    b.close();
    expect(live()).toBe(0);
    expect(document.querySelectorAll(".cs-back").length).toBe(0);
    a.close();
    add.mockRestore();
    rem.mockRestore();
  });

  it("has one switch for the halt lines, on until it is put off, applied at once", () => {
    localStorage.clear();
    const applied = vi.fn();
    const dlg = openChartSettingsDialog({
      symbol: () => "SPY",
      sizeLabel: () => "5m",
      priceAdjustmentSupported: () => false,
      effective: () => cloneChartSettings(DEFAULT_CHART_SETTINGS),
      hasOverrides: () => false,
      applyToThisChart: applied,
      resetThisChart: () => {},
    });
    const box = dlg.el.querySelector<HTMLInputElement>("[data-setting=haltlines]")!;
    expect([box.checked, box.closest("label")!.textContent]).toEqual([true, expect.stringContaining("Halt lines")]);
    box.click();
    expect([haltLinesOn(), applied.mock.calls.length]).toEqual([false, 0]);
    dlg.close();
    localStorage.clear();
  });
});
