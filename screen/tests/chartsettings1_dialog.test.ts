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

import { chartView } from "../src/chart";
import { DEFAULT_CHART_SETTINGS, cloneChartSettings, resetChartSettingsStateForTests } from "../src/chartsettings";
import { openChartSettingsDialog } from "../src/chartsettings_ui";
import { market } from "../src/pages/market";
import { singlePanel } from "../src/pages/single";
import { workspace } from "../src/pages/workspace";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

const BARS = [
  { time: "2026-06-01", open: 100, high: 104, low: 99, close: 103, volume: 12000 },
  { time: "2026-06-02", open: 103, high: 105, low: 100, close: 101, volume: 15000 },
  { time: "2026-06-03", open: 101, high: 107, low: 101, close: 106, volume: 18000 },
];

async function settle() {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
}

function installMockServer() {
  const calls: string[] = [];
  let savedSettings: any = null;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: any, init?: RequestInit) => {
      const u = typeof input === "string" ? input : input.url;
      const m = init?.method ?? "GET";
      // The page reads the halts every few seconds, whatever this dialog does.
      if (u !== "/api/halts") calls.push(`${m} ${u}`);
      if (u === "/api/chart-settings" && m === "GET") {
        return new Response(JSON.stringify({ settings: savedSettings, version: 1 }), { status: 200 });
      }
      if (u === "/api/chart-settings" && m === "POST") {
        savedSettings = JSON.parse(String(init?.body ?? "null"));
        return new Response(JSON.stringify({ settings: savedSettings, version: 1 }), { status: 200 });
      }
      if (u === "/api/layouts") return new Response(JSON.stringify({ layouts: [], marks: { starred: [], hidden: [] } }), { status: 200 });
      if (u === "/api/data-budget") return new Response(JSON.stringify({}), { status: 200 });
      if (u === "/api/schwab/chart") return new Response(JSON.stringify({ signed_in: false, offers: [], ext: false, offers_src: "", safe: true, phase: "closed" }), { status: 200 });
      if (u === "/api/watchlists") return new Response(JSON.stringify({ lists: [] }), { status: 200 });
      if (u.startsWith("/api/news")) return new Response(JSON.stringify({ items: [], sources: [] }), { status: 200 });
      if (u.startsWith("/api/claude")) return new Response(JSON.stringify({ configured: false, history: [] }), { status: 200 });
      if (u === "/api/workspace") return new Response(JSON.stringify({ books: [], orders: [], positions: [], connection: { ok: true } }), { status: 200 });
      if (u.startsWith("/api/options/book")) return new Response(JSON.stringify({ positions: [] }), { status: 200 });
      if (u.startsWith("/api/ticket/drafts")) return new Response(JSON.stringify({ drafts: [] }), { status: 200 });
      if (u.startsWith("/api/market/info")) {
        return new Response(
          JSON.stringify({
            symbol: "NVDA",
            name: "NVIDIA",
            sec_type: "STK",
            kind: "stock",
            details_src: "IBKR",
            quote: { last: 120, bid: 119.9, ask: 120.1, close: 118.5, src: "IBKR", words: "Delayed", state: "delayed" },
            brokers: { ibkr: "Interactive Brokers", kalshi: "not on Kalshi" },
            ticket: "yes",
          }),
          { status: 200 },
        );
      }
      if (u.startsWith("/api/market/bars")) {
        return new Response(JSON.stringify({ bars: BARS, src: "IBKR", read_at_utc: "2026-06-03T20:00:00Z" }), { status: 200 });
      }
      return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
    }),
  );
  return { calls, getSaved: () => savedSettings };
}

describe("Chart Settings 1 — 4-tab dialog and live SAMPLE preview", () => {
  beforeEach(() => {
    chartMock.charts.length = 0;
    localStorage.clear();
    sessionStorage.clear();
    resetChartSettingsStateForTests();
    history.replaceState(null, "", "/");
    document.body.innerHTML = "";
  });

  it("opens from ⚙ in F1 Workspace, /w/chart, and F2 Market, and closes with × and Escape", async () => {
    installMockServer();

    const wsRoot = document.createElement("div");
    document.body.append(wsRoot);
    await workspace(wsRoot);
    await settle();
    const wsGear = wsRoot.querySelector('button.cv-gear[aria-label="Chart settings"]') as HTMLButtonElement;
    expect(wsGear).not.toBeNull();
    expect(wsGear.title).toBe("Chart settings");
    wsGear.click();
    expect(document.querySelector(".cs-dialog")).not.toBeNull();
    expect(document.querySelector(".cs-preview .cat-sample")?.textContent).toBe("SAMPLE");
    (document.querySelector(".cs-close") as HTMLButtonElement).click();
    expect(document.querySelector(".cs-dialog")).toBeNull();
    wsRoot.remove();

    history.replaceState(null, "", "/w/chart?symbol=NVDA");
    const singleRoot = document.createElement("div");
    const extra = document.createElement("span");
    document.body.append(extra, singleRoot);
    await singlePanel(singleRoot, "chart", extra);
    await settle();
    const singleGear = singleRoot.querySelector('button.cv-gear[aria-label="Chart settings"]') as HTMLButtonElement;
    expect(singleGear).not.toBeNull();
    singleGear.click();
    expect(document.querySelector(".cs-dialog")).not.toBeNull();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.querySelector(".cs-dialog")).toBeNull();
    singleRoot.remove();
    extra.remove();

    history.replaceState(null, "", "/market?symbol=NVDA");
    const mktRoot = document.createElement("div");
    document.body.append(mktRoot);
    await market(mktRoot);
    await settle();
    const mktGear = mktRoot.querySelector('button.cv-gear[aria-label="Chart settings"]') as HTMLButtonElement;
    expect(mktGear).not.toBeNull();
    mktGear.click();
    expect(document.querySelector(".cs-dialog")).not.toBeNull();
    (document.querySelector(".cs-close") as HTMLButtonElement).click();
    expect(document.querySelector(".cs-dialog")).toBeNull();
    mktRoot.remove();
  });

  it("switches all 4 tabs via click and arrow keys, and updates the live SAMPLE preview with zero network requests", async () => {
    const { calls, getSaved } = installMockServer();
    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView();
    host.append(v.menus, v.el);
    await v.show("SPY");
    // The workspace of the test before ends at its next key, and its ticket with it: this chart then follows both of the broker's accounts.
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Shift", bubbles: true }));
    await settle();

    calls.length = 0;

    const gear = host.querySelector("button.cv-gear") as HTMLButtonElement;
    gear.click();
    const dlg = document.querySelector(".cs-dialog") as HTMLElement;
    expect(dlg).not.toBeNull();
    expect(calls).toEqual([]);

    const pvChart = chartMock.charts[chartMock.charts.length - 1];
    expect(pvChart.container.classList.contains("cs-pv-box")).toBe(true);

    const tabs = [...dlg.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
    expect(tabs.map((t) => t.textContent)).toEqual(["Chart Display", "Appearance", "Trade", "Axis"]);

    const hlCheck = dlg.querySelector('input[data-setting="display.highLowMarks"]') as HTMLInputElement;
    hlCheck.checked = true;
    hlCheck.dispatchEvent(new Event("change"));
    expect(dlg.querySelector(".cv-hl-high")?.textContent).toContain("▲ H");
    expect(dlg.querySelector(".cv-hl-low")?.textContent).toContain("▼ L");

    const newsCheck = dlg.querySelector('input[data-setting="display.newsMarkers"]') as HTMLInputElement;
    newsCheck.checked = true;
    newsCheck.dispatchEvent(new Event("change"));
    const samplePin = dlg.querySelector("button.cv-news-pin") as HTMLButtonElement;
    expect(samplePin).not.toBeNull();
    samplePin.click();
    expect(dlg.querySelector(".cv-news-pop")?.textContent).toContain("SEC · SAMPLE");

    for (const k of ["display.earnings", "display.dividends", "display.splits", "display.futuresSwitch"]) {
      const inp = dlg.querySelector(`input[data-setting="${k}"]`) as HTMLInputElement;
      expect(inp.disabled).toBe(true);
    }

    const tabList = dlg.querySelector('[role="tablist"]') as HTMLElement;
    tabList.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(tabs[1].getAttribute("aria-selected")).toBe("true");

    const bgSel = dlg.querySelector('select[data-setting="appearance.background"]') as HTMLSelectElement;
    bgSel.value = "#11161d";
    bgSel.dispatchEvent(new Event("change"));
    expect(pvChart.opts.layout.background.color).toBe("#11161d");

    const wmCheck = dlg.querySelector('input[data-setting="appearance.watermark"]') as HTMLInputElement;
    wmCheck.checked = true;
    wmCheck.dispatchEvent(new Event("change"));
    expect(dlg.querySelector(".cv-watermark")?.textContent).toBe("SPY · 1h");

    tabList.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(tabs[2].getAttribute("aria-selected")).toBe("true");
    expect(dlg.querySelector(".cs-trade-notice")?.textContent).toBe(
      "Display only. Open BUY/SELL or the Ticket to place, change or cancel an order.",
    );
    const costCheck = dlg.querySelector('input[data-setting="trade.costBasisLine"]') as HTMLInputElement;
    costCheck.checked = true;
    costCheck.dispatchEvent(new Event("change"));
    expect(dlg.querySelector(".cv-pmark.cost")?.textContent).toContain("AVG 161.80");

    tabList.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(tabs[3].getAttribute("aria-selected")).toBe("true");
    const scaleSel = dlg.querySelector('select[data-setting="axis.scaleMode"]') as HTMLSelectElement;
    scaleSel.value = "logarithmic";
    scaleSel.dispatchEvent(new Event("change"));
    expect(pvChart.rightScaleOpts.mode).toBe(1);

    expect(calls).toEqual([]);
    expect(v.effectiveSettings()).toEqual(DEFAULT_CHART_SETTINGS);

    const doneBtn = dlg.querySelector(".cs-btn-done") as HTMLButtonElement;
    doneBtn.click();
    expect(document.querySelector(".cs-dialog")).not.toBeNull();
    expect(dlg.querySelector(".cs-say")?.textContent).toContain("Unapplied changes");

    const resetChartBtn = dlg.querySelector(".cs-btn-reset-chart") as HTMLButtonElement;
    expect(resetChartBtn.hidden).toBe(true);
    (dlg.querySelector(".cs-btn-apply") as HTMLButtonElement).click();
    expect(calls.filter((c) => c.includes("/api/chart-settings"))).toEqual([]);
    expect(v.effectiveSettings().appearance.background).toBe("#11161d");
    expect(v.effectiveSettings().axis.scaleMode).toBe("logarithmic");
    expect(resetChartBtn.hidden).toBe(false);

    calls.length = 0;
    (dlg.querySelector(".cs-btn-save-default") as HTMLButtonElement).click();
    await settle();
    expect(calls).toEqual(["POST /api/chart-settings"]);
    expect(getSaved()?.appearance?.background).toBe("#11161d");
    expect(v.overrides()).toBeUndefined();
    expect(resetChartBtn.hidden).toBe(true);
    expect(dlg.querySelector(".cs-say")?.textContent).toContain("Saved as global default");

    calls.length = 0;
    (dlg.querySelector(".cs-btn-defaults") as HTMLButtonElement).click();
    expect(calls).toEqual([]);
    expect(pvChart.opts.layout.background.color).toBe("#000000");

    doneBtn.click();
    (dlg.querySelector(".cs-btn-discard") as HTMLButtonElement).click();
    expect(document.querySelector(".cs-dialog")).toBeNull();
    expect(pvChart.removed).toBe(true);
    v.dispose();
  });

  it("renders hostile markup in symbol and watermark strictly as plain text, never HTML", () => {
    const eff = cloneChartSettings(DEFAULT_CHART_SETTINGS);
    eff.appearance.watermark = true;
    eff.display.newsMarkers = true;
    const handle = openChartSettingsDialog({
      symbol: () => '<img src=x onerror="alert(1)"><script>window.__xss=1</script>',
      sizeLabel: () => '<b>5m</b>',
      priceAdjustmentSupported: () => false,
      effective: () => eff,
      hasOverrides: () => false,
      applyToThisChart: () => {},
      resetThisChart: () => {},
    });

    const dlg = handle.el;
    expect(dlg.querySelectorAll("img, script, b").length).toBe(5);
    expect(dlg.querySelectorAll("img, script").length).toBe(0);
    expect((window as any).__xss).toBeUndefined();
    expect(dlg.querySelector(".cv-watermark")?.textContent).toBe('<img src=x onerror="alert(1)"><script>window.__xss=1</script> · <b>5m</b>');
    expect(dlg.querySelector(".cs-pv-title")?.textContent).toContain('<img src=x onerror="alert(1)">');
    handle.close();
  });
});
