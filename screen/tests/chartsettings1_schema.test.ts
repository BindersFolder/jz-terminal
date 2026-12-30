// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");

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
          priceToCoordinate: (p: number) => 300 - p * 2,
          coordinateToPrice: (y: number) => (300 - y) / 2,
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
      paneSize: () => ({ width: 500, height: 300 }),
      priceScale: (id: string) => ({
        width: () => 60,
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
      CrosshairMode: { Normal: 0, Magnet: 1, Hidden: 2 },
      PriceScaleMode: { Normal: 0, Logarithmic: 1 },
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

import {
  CHART_SETTINGS_BODY_MAX,
  CHART_SETTINGS_STORAGE_KEY,
  DEFAULT_CHART_SETTINGS,
  SERVER_UNREACHABLE_WORDS,
  chartSettingsProblems,
  cloneChartSettings,
  decodeCompactSettings,
  encodeCompactSettings,
  loadGlobalChartSettings,
  partialChartSettingsProblems,
  resetChartSettingsStateForTests,
  resolveChartSettings,
  saveGlobalChartSettings,
  type ChartSettings,
} from "../src/chartsettings";
import { chartView } from "../src/chart";
import { BUILT_INS, cleanState, decodeState, encodeState, readLayout } from "../src/layouts";
import { chartParams, chartStateOf } from "../src/windows";
import { workspace } from "../src/pages/workspace";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

const SAMPLE_BARS = [
  { time: "2026-06-01", open: 100, high: 104, low: 99, close: 103, volume: 12000 },
  { time: "2026-06-02", open: 103, high: 105, low: 100, close: 101, volume: 15000 },
  { time: "2026-06-03", open: 101, high: 107, low: 101, close: 106, volume: 18000 },
];

async function settle() {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
}

describe("Chart Settings 1 — schema, server validation parity, precedence and overrides", () => {
  beforeEach(() => {
    chartMock.charts.length = 0;
    localStorage.clear();
    sessionStorage.clear();
    resetChartSettingsStateForTests();
    history.replaceState(null, "", "/");
    document.body.innerHTML = "";
  });

  it("DEFAULT_CHART_SETTINGS reproduces today's exact chart options and leaves DESK URL untouched", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        if (u.startsWith("/api/market/bars")) {
          return new Response(JSON.stringify({ bars: SAMPLE_BARS, src: "IBKR", read_at_utc: "2026-06-03T20:00:00Z" }), { status: 200 });
        }
        if (u.startsWith("/api/drawings")) {
          return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
        }
        return new Response(JSON.stringify({ settings: null, version: 1 }), { status: 200 });
      }),
    );
    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView();
    host.append(v.menus, v.el);
    await v.show("GLDM");

    expect(v.effectiveSettings()).toEqual(DEFAULT_CHART_SETTINGS);
    expect(v.overrides()).toBeUndefined();
    expect(v.state()).toEqual({
      source: "ibkr",
      range: "1D",
      size: "1h",
      type: "candles",
      inds: ["volume"],
      ext: false,
    });
    expect(chartParams(v.state())).toEqual({
      src: null,
      range: "1D",
      size: "1h",
      type: "candles",
      ind: "volume",
      ext: "0",
      cs: null,
    });

    const created = chartMock.charts[0];
    expect(created.opts.layout.background.color).toBe("#000000");
    expect(created.rightScaleOpts.mode).toBe(0);
    const mainSeries = created.series.find((s: any) => s.kind === "candles");
    expect(mainSeries.opts.upColor).toBe("#5fd38d");
    expect(mainSeries.opts.downColor).toBe("#ff7b72");
    const volSeries = created.series.find((s: any) => s.kind === "histogram" && s.opts.priceScaleId === "vol");
    expect(volSeries.paneIndex).toBe(1);
    v.dispose();
  });

  it("validates v1 schema strictly and keeps layout partial validation in lockstep", () => {
    expect(chartSettingsProblems(DEFAULT_CHART_SETTINGS)).toEqual([]);

    const over16k = { ...cloneChartSettings(DEFAULT_CHART_SETTINGS), pad: "x".repeat(CHART_SETTINGS_BODY_MAX + 5) };
    expect(chartSettingsProblems(over16k).some((p) => p.includes("16 KB"))).toBe(true);

    const v2 = { ...cloneChartSettings(DEFAULT_CHART_SETTINGS), version: 2 as any };
    expect(chartSettingsProblems(v2).some((p) => p.includes("newer than this program reads"))).toBe(true);

    const badBg = cloneChartSettings(DEFAULT_CHART_SETTINGS);
    (badBg.appearance as any).background = "#ffffff";
    expect(chartSettingsProblems(badBg).some((p) => p.includes("allowlisted background colour"))).toBe(true);

    const badCandle = cloneChartSettings(DEFAULT_CHART_SETTINGS);
    (badCandle.appearance as any).candlePreset = "neon";
    expect(chartSettingsProblems(badCandle).some((p) => p.includes("allowlisted candle colour preset"))).toBe(true);

    const badEnum = cloneChartSettings(DEFAULT_CHART_SETTINGS);
    (badEnum.display as any).readoutStyle = "sidebar";
    expect(chartSettingsProblems(badEnum).some((p) => p.includes("top_bar, floating_box or both"))).toBe(true);

    expect(partialChartSettingsProblems({ appearance: { background: "#0b0d10" }, chartsB: { futureFlag: true } })).toEqual([]);
    expect(partialChartSettingsProblems({ appearance: { background: "#123456" } })[0]).toContain("allowlisted background colour");

    const customGlobal = cloneChartSettings(DEFAULT_CHART_SETTINGS);
    customGlobal.appearance.background = "#0b0d10";
    customGlobal.axis.scaleMode = "logarithmic";
    const resolved = resolveChartSettings({ appearance: { background: "#11161d" } }, customGlobal);
    expect(resolved.appearance.background).toBe("#11161d");
    expect(resolved.axis.scaleMode).toBe("logarithmic");

    const goodDoc = JSON.parse(JSON.stringify(BUILT_INS.DESK));
    const goodChartArea = goodDoc.areas.find((a: any) => a.panel === "chart");
    goodChartArea.tabs[0].state = { settings: { axis: { scaleMode: "logarithmic" } } };
    expect(readLayout(goodDoc).ok).toBe(true);
    expect(cleanState("chart", { settings: { axis: { scaleMode: "logarithmic" } } })).toEqual({
      settings: { axis: { scaleMode: "logarithmic" } },
    });

    const badDoc = JSON.parse(JSON.stringify(BUILT_INS.DESK));
    const badChartArea = badDoc.areas.find((a: any) => a.panel === "chart");
    badChartArea.tabs[0].state = { settings: { appearance: { background: "#999999" } } };
    const rejected = readLayout(badDoc);
    expect(rejected.ok).toBe(false);
    if (!rejected.ok) expect(rejected.why).toContain("allowlisted background colour");
  });

  it("proves chartsettings.ts touches zero order, ticket or broker symbols", () => {
    const src = readFileSync(`${(globalThis as any).process.cwd()}/src/chartsettings.ts`, "utf8");
    for (const banned of [
      "orderbox",
      "ibkrticket",
      "optionticket",
      "schwabticket",
      "oneticket",
      "cancelcells",
      "cmdcancel",
      "/api/ticket",
      "/api/live",
      "place_order",
    ]) {
      expect(src).not.toContain(banned);
    }
  });

  it("compact URL encoding round-trips on /w/chart and non-DESK layouts", () => {
    const ov = {
      display: { highLowMarks: true, volumePlacement: "overlaid" as const },
      appearance: { background: "#11161d" as const, candlePreset: "cyan_orange" as const },
      trade: { costBasisLine: true, labelPlacement: "right" as const },
      axis: { scaleMode: "logarithmic" as const },
    };
    const token = encodeCompactSettings(ov);
    expect(token).toBeTruthy();
    expect(token).not.toContain("~");
    expect(decodeCompactSettings(token)).toEqual(ov);

    const urlParams = chartParams({
      source: "ibkr",
      range: "1Y",
      size: "1D",
      type: "candles",
      inds: ["volume"],
      ext: false,
      settings: ov,
    });
    expect(urlParams.cs).toBe(token);
    const qs = new URLSearchParams();
    for (const [k, v] of Object.entries(urlParams)) if (v !== null) qs.set(k, v);
    expect(chartStateOf(qs).settings).toEqual(ov);

    const areaEnc = encodeState("chart", { symbol: "NVDA", range: "5D", size: "5m", type: "candles", inds: ["volume"], ext: false, settings: ov });
    expect(areaEnc).toContain(`~${token}`);
    expect(decodeState("chart", areaEnc).settings).toEqual(ov);
  });

  it("applies override -> server global defaults -> DEFAULT_CHART_SETTINGS and propagates global updates live", async () => {
    let serverSaved: ChartSettings | null = cloneChartSettings(DEFAULT_CHART_SETTINGS);
    serverSaved.appearance.background = "#0b0d10";
    serverSaved.appearance.candlePreset = "cyan_orange";
    serverSaved.display.volumePlacement = "overlaid";

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any, init?: RequestInit) => {
        const u = typeof input === "string" ? input : input.url;
        const method = init?.method ?? "GET";
        if (u === "/api/chart-settings" && method === "GET") {
          return new Response(JSON.stringify({ settings: serverSaved, version: 1 }), { status: 200 });
        }
        if (u === "/api/chart-settings" && method === "POST") {
          serverSaved = JSON.parse(String(init?.body ?? "null"));
          return new Response(JSON.stringify({ settings: serverSaved, version: 1 }), { status: 200 });
        }
        if (u.startsWith("/api/market/bars")) {
          return new Response(JSON.stringify({ bars: SAMPLE_BARS, src: "IBKR", read_at_utc: "2026-06-03T20:00:00Z" }), { status: 200 });
        }
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    await loadGlobalChartSettings(true);
    expect(JSON.parse(localStorage.getItem(CHART_SETTINGS_STORAGE_KEY)!).appearance.background).toBe("#0b0d10");

    const chartA = chartView();
    const hostA = document.createElement("div");
    hostA.append(chartA.menus, chartA.el);
    document.body.append(hostA);
    await chartA.show("SPY");

    const chartB = chartView({ state: { settings: { appearance: { background: "#11161d" }, axis: { scaleMode: "logarithmic" } } } });
    const hostB = document.createElement("div");
    hostB.append(chartB.menus, chartB.el);
    document.body.append(hostB);
    await chartB.show("QQQ");

    expect(chartA.effectiveSettings().appearance.background).toBe("#0b0d10");
    expect(chartA.effectiveSettings().appearance.candlePreset).toBe("cyan_orange");
    expect(chartB.effectiveSettings().appearance.background).toBe("#11161d");
    expect(chartB.effectiveSettings().appearance.candlePreset).toBe("cyan_orange");
    expect(chartB.effectiveSettings().axis.scaleMode).toBe("logarithmic");

    const instA = chartMock.charts[0];
    const instB = chartMock.charts[1];
    expect(instA.opts.layout.background.color).toBe("#0b0d10");
    expect(instB.opts.layout.background.color).toBe("#11161d");
    expect(instB.rightScaleOpts.mode).toBe(1);
    const volA = instA.series.find((s: any) => s.kind === "histogram" && s.opts.priceScaleId === "vol");
    expect(volA.paneIndex).toBe(0);
    expect(volA.scaleOpts.scaleMargins).toEqual({ top: 0.8, bottom: 0 });

    const nextGlobal = cloneChartSettings(serverSaved!);
    nextGlobal.appearance.background = "#000000";
    nextGlobal.appearance.candlePreset = "white_amber";
    const saved = await saveGlobalChartSettings(nextGlobal);
    expect(saved.ok).toBe(true);

    expect(chartA.effectiveSettings().appearance.background).toBe("#000000");
    expect(chartA.effectiveSettings().appearance.candlePreset).toBe("white_amber");
    expect(chartB.effectiveSettings().appearance.background).toBe("#11161d");
    expect(chartB.effectiveSettings().appearance.candlePreset).toBe("white_amber");

    chartB.setOverrides(undefined);
    expect(chartB.overrides()).toBeUndefined();
    expect(chartB.effectiveSettings().appearance.background).toBe("#000000");
    expect(chartB.effectiveSettings().axis.scaleMode).toBe("linear");

    chartA.dispose();
    chartB.dispose();
  });

  it("falls back to built-in defaults when server cannot be read, shows one plain line, and never overwrites saved copy", async () => {
    const cachedCopy = cloneChartSettings(DEFAULT_CHART_SETTINGS);
    cachedCopy.appearance.background = "#11161d";
    localStorage.setItem(CHART_SETTINGS_STORAGE_KEY, JSON.stringify(cachedCopy));

    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any, init?: RequestInit) => {
        const u = typeof input === "string" ? input : input.url;
        const m = init?.method ?? "GET";
        calls.push(`${m} ${u}`);
        if (u === "/api/chart-settings") {
          return new Response(JSON.stringify({ error: "database locked" }), { status: 503 });
        }
        if (u.startsWith("/api/market/bars")) {
          return new Response(JSON.stringify({ bars: SAMPLE_BARS, src: "IBKR", read_at_utc: "2026-06-03T20:00:00Z" }), { status: 200 });
        }
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const v = chartView();
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    await loadGlobalChartSettings(true);
    await v.show("GLDM");

    expect(v.effectiveSettings()).toEqual(DEFAULT_CHART_SETTINGS);
    const note = host.querySelector(".cv-settings-note") as HTMLElement;
    expect(note.hidden).toBe(false);
    expect(note.textContent).toBe(SERVER_UNREACHABLE_WORDS);
    expect(calls.filter((c) => c.startsWith("POST "))).toEqual([]);
    expect(JSON.parse(localStorage.getItem(CHART_SETTINGS_STORAGE_KEY)!).appearance.background).toBe("#11161d");
    v.dispose();
  });

  it("marks F1 workspace layout unsaved (• dot) on per-chart override change and keeps overrides on Save", async () => {
    let postedLayout: any = null;
    const savedRows: any[] = [
      {
        name: "MY DESK",
        body: JSON.parse(JSON.stringify(BUILT_INS.DESK)),
        updated_at: "2026-06-03T20:00:00Z",
      },
    ];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any, init?: RequestInit) => {
        const u = typeof input === "string" ? input : input.url;
        const m = init?.method ?? "GET";
        if (u === "/api/chart-settings") return new Response(JSON.stringify({ settings: null, version: 1 }), { status: 200 });
        if (u === "/api/layouts" && m === "GET") return new Response(JSON.stringify({ layouts: savedRows, marks: { starred: [], hidden: [] } }), { status: 200 });
        if (u === "/api/layouts" && m === "POST") {
          postedLayout = JSON.parse(String(init?.body ?? "{}"));
          savedRows[0] = { name: postedLayout.name, body: postedLayout.body, updated_at: "2026-06-03T20:01:00Z" };
          return new Response(JSON.stringify({ ok: true }), { status: 200 });
        }
        if (u === "/api/data-budget") return new Response(JSON.stringify({}), { status: 200 });
        if (u === "/api/schwab/chart") return new Response(JSON.stringify({ signed_in: false, offers: [], ext: false, offers_src: "", safe: true, phase: "closed" }), { status: 200 });
        if (u === "/api/watchlists") return new Response(JSON.stringify({ lists: [] }), { status: 200 });
        if (u.startsWith("/api/news")) return new Response(JSON.stringify({ items: [], sources: [] }), { status: 200 });
        if (u.startsWith("/api/claude")) return new Response(JSON.stringify({ configured: false, history: [] }), { status: 200 });
        if (u === "/api/workspace") return new Response(JSON.stringify({ books: [], orders: [], positions: [], connection: { ok: true } }), { status: 200 });
        if (u.startsWith("/api/options/book")) return new Response(JSON.stringify({ positions: [] }), { status: 200 });
        if (u.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: SAMPLE_BARS, src: "IBKR", read_at_utc: "2026-06-03T20:00:00Z" }), { status: 200 });
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    history.replaceState(null, "", "/?layout=MY%20DESK");
    const root = document.createElement("div");
    document.body.append(root);
    await workspace(root);
    await settle();

    const layoutName1 = root.querySelector(".ws-lname") as HTMLElement;
    expect(layoutName1.textContent).toBe("MY DESK");

    root.remove();
    const chartAreaId = BUILT_INS.DESK.areas.find((a) => a.panel === "chart")!.id;
    const ov = { axis: { scaleMode: "logarithmic" as const } };
    const csToken = encodeCompactSettings(ov);
    history.replaceState(null, "", `/?layout=MY%20DESK&${chartAreaId}=GLDM~1Y~1D~candles~volume~0~${csToken}`);
    const root2 = document.createElement("div");
    document.body.append(root2);
    await workspace(root2);
    await settle();

    const layoutName2 = root2.querySelector(".ws-lname") as HTMLElement;
    expect(layoutName2.textContent).toContain("•");

    const saveBtn = [...root2.querySelectorAll(".ws-layout button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
    expect(saveBtn).toBeTruthy();
    expect(saveBtn.hidden).toBe(false);
    saveBtn.click();
    await settle();

    expect(postedLayout).not.toBeNull();
    const savedChartArea = postedLayout.body.areas.find((a: any) => a.id === chartAreaId);
    expect(savedChartArea.tabs[0].state.settings).toEqual(ov);
    expect((root2.querySelector(".ws-lname") as HTMLElement).textContent).toBe("MY DESK");
    root2.remove();
  });
});
