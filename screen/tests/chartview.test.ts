import { afterEach, describe, expect, it, vi } from "vitest";

const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");

const lib = vi.hoisted(() => {
  const st = { charts: [] as any[], live: new Set<any>() };
  const make = () => {
    const pane = () => ({ setHeight() {}, getHeight: () => 200 });
    const panes: any[] = [pane()];
    const ts: any = {
      range: null as any,
      logicalToCoordinate: (l: number) => l * 50,
      coordinateToLogical: (x: number) => x / 50,
      width: () => 500,
      moved: new Set<(r: any) => void>(),
      subscribeVisibleLogicalRangeChange: (f: any) => ts.moved.add(f),
      unsubscribeVisibleLogicalRangeChange() {},
      setVisibleLogicalRange(r: any) {
        ts.range = r;
        ts.moved.forEach((f: any) => f(r));
      },
      getVisibleLogicalRange: () => ts.range,
      fitContent() {},
    };
    const c: any = {
      series: [] as any[],
      removed: false,
      cross: null as any,
      panes: () => panes,
      removePane: (i: number) => panes.splice(i, 1),
      addCustomSeries(_view: unknown, opts: any, paneIndex = 0) {
        return this.addSeries("custom", opts, paneIndex);
      },
      addSeries(kind: string, opts: any, paneIndex = 0) {
        while (panes.length <= paneIndex) panes.push(pane());
        const s: any = {
          kind,
          opts,
          pane: paneIndex,
          data: [] as any[],
          lines: [] as any[],
          setData: (d: any[]) => (s.data = d),
          update: (d: any) => {
            const i = s.data.findIndex((x: any) => x.time === d.time);
            if (i >= 0) s.data[i] = d;
            else s.data.push(d);
          },
          applyOptions: (o: any) => Object.assign(s.opts, o),
          priceScale: () => ({ applyOptions() {} }),
          createPriceLine: (o: any) => s.lines.push(o),
          priceToCoordinate: (p: number) => (40 - p) * 30,
          coordinateToPrice: (y: number) => 40 - y / 30,
        };
        c.series.push(s);
        st.live.add(s);
        return s;
      },
      removeSeries(s: any) {
        c.series = c.series.filter((x: any) => x !== s);
        st.live.delete(s);
      },
      subscribeCrosshairMove: (f: any) => (c.cross = f),
      unsubscribeCrosshairMove: (f: any) => c.cross === f && (c.cross = null),
      timeScale: () => ts,
      remove: () => (c.removed = true),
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

import { chartView, TYPES, INDS, AREA_COLOR, IND_COLOR, IND_HELP } from "../src/chart";
import { WEEK_WORDS } from "../src/drawings/panel";
import { buildTimeline, stateAt } from "../src/replay/engine";
import { menuBtn, menuList, pickIn, sizeOn } from "./chartpick";

function weekdays(): { time: string; open: number; high: number; low: number; close: number; volume: number }[] {
  const out: { time: string; open: number; high: number; low: number; close: number; volume: number }[] = [];
  for (let t = Date.UTC(2026, 9, 26); t <= Date.UTC(2026, 11, 4); t += 86400000) {
    const d = new Date(t);
    const s = d.toISOString().slice(0, 10);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6 || s === "2026-11-26") continue;
    const i = out.length;
    out.push({ time: s, open: 30 + (i % 3) * 0.1, high: 32, low: 29, close: 31 - (i % 2) * 0.5, volume: 1000 + i });
  }
  return out;
}

const STEP: Record<string, number> = { "1m": 60, "2m": 120, "3m": 180, "5m": 300, "10m": 600, "15m": 900, "30m": 1800, "1h": 3600, "2h": 7200, "3h": 10800, "4h": 14400 };

function session(day: string, minutes: number, step: number) {
  const [y, m, d] = day.split("-").map(Number);
  const open = Date.UTC(y, m - 1, d, 9, 30) / 1000;
  const out: any[] = [];
  for (let k = 0; k * step < minutes * 60; k++) {
    const wall = open + k * step;
    out.push({ time: wall, utc: wall + 5 * 3600, open: 30, high: 31, low: 29, close: 30 + (k % 3) * 0.1, volume: 100 + k });
  }
  return out;
}
const twoDays = (size: string) => [...session("2026-11-27", 390, STEP[size]), ...session("2026-11-30", 83, STEP[size])];

function server(
  opts: {
    bars?: any[];
    drawings?: any[];
    overlays?: any[];
    delay?: (path: string) => Promise<void>;
    indicators?: any;
    intra?: (size: string, span: string) => any;
    pmLevels?: (size: string, span: string) => any;
    adjusted?: boolean;
    readAt?: string;
    problem?: (size: string) => string | null;
  } = {},
) {
  const calls: string[] = [];
  let next = 50;
  const drawings = [...(opts.drawings ?? [])];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    // One shared read for every halt badge on the page (halts.test.ts), not the chart's own.
    if (path === "/api/halts") return new Response(JSON.stringify({ as_of: new Date().toISOString(), stale: false, rows: [] }), { status: 200 });
    calls.push(`${init.method ?? "GET"} ${path}`);
    await opts.delay?.(path);
    let body: any = { error: "no such endpoint" };
    let status = 404;
    if (path.startsWith("/api/market/bars")) {
      const u = new URL(path, "http://x");
      const sym = u.searchParams.get("symbol");
      const size = u.searchParams.get("size") ?? "1d";
      const span = u.searchParams.get("span") ?? "";
      const session = { day: "2026-11-30", trading: true, close: "16:00" };
      const problem = opts.problem?.(size);
      if (problem) body = { symbol: sym, bars: [], problem };
      else if (size === "1d") body = { symbol: sym, bars: opts.bars ?? weekdays(), indicators: opts.indicators, src: `IBKR daily bars for ${sym}`, adjusted: opts.adjusted === true, read_at_utc: opts.readAt ?? "2026-11-30T16:08:00Z", session };
      else body = { symbol: sym, bars: opts.intra?.(size, span) ?? twoDays(size), indicators: opts.indicators, pm_levels: opts.pmLevels?.(size, span) ?? null, src: `IBKR ${size} bars for ${sym}, ${span}`, read_at_utc: opts.readAt ?? "2026-11-30T16:08:00Z", session };
      status = 200;
    } else if (path.startsWith("/api/drawings?")) {
      const tf = new URL(path, "http://x").searchParams.get("timeframe");
      const visible = drawings.filter((d) => d.timeframe === tf || (tf === "INTRA" && d.timeframe === "1D" && d.kind === "level"));
      body = { drawings: visible, total: drawings.length, overlays: opts.overlays ?? [], cap: 100, src: "table drawings" };
      status = 200;
    } else if (path === "/api/drawings") {
      const b = JSON.parse(String(init.body));
      const d = { id: next++, symbol: b.symbol, timeframe: b.timeframe, kind: b.kind, points: b.points, text: b.text, author: "jeszie", created_at: "", updated_at: "", watch_id: null, src: "table drawings" };
      drawings.push(d);
      body = { drawing: d };
      status = 200;
    }
    return new Response(JSON.stringify(body), { status });
  });
  return calls;
}

const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 40));
};

/** The view the tests here open on; the ones of the start itself call chartView. */
const DAYS: { range: string; size: string } = { range: "1Y", size: "1D" };
let opensOn = DAYS;
function openChart(opts: Parameters<typeof chartView>[0] = {}) {
  return chartView({ ...opts, state: { ...(opensOn as object), ...opts.state } });
}

function mount(opts?: Parameters<typeof chartView>[0]) {
  const v = openChart(opts);
  const host = document.createElement("div");
  host.append(v.menus, v.el);
  document.body.append(host);
  return { v, host };
}

const tool = (host: HTMLElement, name: string) => [...host.querySelectorAll(".draw-bar button")].find((b) => b.textContent === name) as HTMLButtonElement;
const chartNow = () => lib.st.charts[lib.st.charts.length - 1];
const mainOf = () => chartNow().series[0];

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  lib.st.charts.length = 0;
  lib.st.live.clear();
  localStorage.clear();
  opensOn = DAYS;
});

describe("a trading halt on the chart", () => {
  it("shows over the chart, stays through a redraw, follows the symbol, and ends with the chart", async () => {
    server();
    const bars = globalThis.fetch;
    const at = new Date(Date.now() - 60_000).toISOString();
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) =>
      path === "/api/halts"
        ? new Response(JSON.stringify({ as_of: new Date().toISOString(), stale: false, rows: [{ symbol: "ABCD", state: "halted", halted_at: at, resume_at: null, code: "LUDP", reason: "volatility pause", market: "NASDAQ" }] }), { status: 200 })
        : bars(path, init),
    );
    const { v, host } = mount();
    await v.show("ABCD");
    const said = () => host.querySelector(".chart .halt-badge")!.textContent;
    await vi.waitFor(() => expect(said()).toMatch(/^HALTED .* · volatility pause · no resume time yet · list as of .* [AP]M$/), { timeout: 8000 });
    // Before the order marks, so it lies under them.
    const kids = [...host.querySelector(".chart")!.children].map((e) => e.className.split(" ")[0]);
    expect(kids.indexOf("halt-badge")).toBeLessThan(kids.indexOf("cv-marks"));
    pickIn(host, "size", "1 week");
    await settle();
    expect(host.querySelectorAll(".chart .halt-badge")).toHaveLength(1);
    expect(said()).toContain("HALTED");
    await v.show("GLDM");
    await settle();
    expect(said()).toBe("");
    v.dispose();
  }, 15_000);
});

describe("the chart reads its bars once", () => {
  it("one bars request (a year of day bars, asked in years) and one drawings request per mount; a pick inside them makes no other", async () => {
    const calls = server();
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    expect(calls).toEqual(["GET /api/market/bars?symbol=GLDM&size=1d&span=1%20Y", "GET /api/drawings?symbol=GLDM&timeframe=1D"]);
    expect([...host.querySelectorAll(".cv-ranges button")].map((b) => b.textContent)).toEqual(["1D", "5D", "1M", "3M", "6M", "YTD", "1Y", "5Y", "10Y"]);
    for (const r of ["6M", "YTD", "1Y"]) [...host.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === r)!.dispatchEvent(new MouseEvent("click"));
    await settle();
    for (const s of ["1 week", "1 month", "1 day"]) pickIn(host, "size", s);
    for (const [, name] of TYPES) pickIn(host, "type", name);
    for (const [, name] of INDS) pickIn(host, "ind", name);
    for (const [, name] of INDS) pickIn(host, "ind", name);
    tool(host, "Ruler").click();
    const layer = host.querySelector(".draw-layer") as HTMLElement;
    const PE: any = (globalThis as any).PointerEvent ?? MouseEvent;
    layer.dispatchEvent(new PE("pointerdown", { clientX: 50, clientY: 300, bubbles: true }));
    layer.dispatchEvent(new PE("pointermove", { clientX: 250, clientY: 240, bubbles: true }));
    layer.dispatchEvent(new PE("pointerup", { clientX: 250, clientY: 240, bubbles: true }));
    await settle();
    expect(host.querySelector(".ruler-label")?.textContent).toContain("4 bars");
    expect(calls.length).toBe(2);
    v.dispose();
  });

  it("the range in use is filled and sets the view; 1Y at first", async () => {
    const bars = aYear();
    server({ bars });
    const { v, host } = mount();
    await v.show("GLDM");
    const pressed = () => [...host.querySelectorAll(".cv-ranges button[aria-pressed=true]")].map((b) => b.textContent);
    expect(pressed()).toEqual(["1Y"]);
    ([...host.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === "6M") as HTMLButtonElement).click();
    await settle();
    expect(pressed()).toEqual(["6M"]);
    const i = bars.findIndex((b) => b.time >= "2026-05-27");
    expect(chartNow().timeScale().range).toEqual({ from: i, to: 259.5 });
    v.dispose();
  });

  it("a symbol picked while the bars are on their way drops the late answer", async () => {
    let release: () => void = () => {};
    const slow = new Promise<void>((r) => (release = r));
    const calls = server({ delay: (p) => (p.includes("symbol=SLOW") ? slow : Promise.resolve()) });
    const { v, host } = mount();
    const first = v.show("SLOW");
    await v.show("QQQ");
    release();
    await first;
    await settle();
    expect(lib.st.charts.length).toBe(1);
    expect(host.querySelector(".cv-count")?.textContent).toContain("29 daily bars");
    expect(host.querySelector(".chart")?.getAttribute("aria-label")).toContain("QQQ");
    expect(calls.filter((c) => c.includes("/api/drawings")).every((c) => c.includes("QQQ"))).toBe(true);
    v.dispose();
  });
});

function aYear() {
  const out: { time: string; open: number; high: number; low: number; close: number; volume: number }[] = [];
  for (let t = Date.UTC(2026, 10, 27); out.length < 260; t -= 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.unshift({ time: d.toISOString().slice(0, 10), open: 30, high: 32, low: 29, close: 30 + (out.length % 5) * 0.2, volume: 1000 });
  }
  return out;
}

describe("a year of day bars", () => {
  it("1Y shows them all, YTD from the year's first bar", async () => {
    const bars = aYear();
    expect(bars[0].time).toBe("2025-12-01");
    server({ bars });
    const { v, host } = mount();
    await v.show("GLDM");
    expect(chartNow().timeScale().range).toEqual({ from: -0.5, to: 259.5 });
    ([...host.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === "YTD") as HTMLButtonElement).click();
    const jan = bars.findIndex((b) => b.time >= "2026-01-01");
    expect(bars[jan].time).toBe("2026-01-01");
    expect(chartNow().timeScale().range).toEqual({ from: jan, to: 259.5 });
    v.dispose();
  });

  it("every indicator on 52 week bars and 12 month bars: drawn where it has its bars, a dash where it has none", async () => {
    server({ bars: aYear() });
    const { v, host } = mount();
    await v.show("GLDM");
    for (const [k, name] of INDS) if (k !== "volume" && k !== "vwap" && k !== "sessions") pickIn(host, "ind", name);
    const said = (k: string) => host.querySelector(`.cv-read .ind-${k}`)!.textContent;
    const lineOf = (n: number) => chartNow().series.filter((s: any) => s.kind === "line")[n].data.length;
    pickIn(host, "size", "1 week");
    expect(host.querySelector(".cv-count")?.textContent).toContain("52 weekly bars");
    expect(said("ema9")).toMatch(/^EMA 9 \d+\.\d\d$/);
    expect(said("ema20")).toMatch(/^EMA 20 \d+\.\d\d$/);
    expect(said("ema200")).toBe("EMA 200 —");
    expect(said("ma200")).toBe("MA 200 —");
    expect(said("ma50")).toMatch(/^MA 50 \d+\.\d\d$/);
    expect(said("rsi")).toMatch(/^RSI 14 \d+\.\d\d$/);
    expect(said("macd")).toMatch(/^MACD 12 26 9 -?\d+\.\d{3} -?\d+\.\d{3}$/);
    expect([lineOf(0), lineOf(1), lineOf(2), lineOf(3), lineOf(4), lineOf(5)]).toEqual([44, 33, 0, 33, 3, 0]);
    pickIn(host, "size", "1 month");
    expect(host.querySelector(".cv-count")?.textContent).toContain("12 monthly bars");
    expect(said("ema9")).toMatch(/^EMA 9 \d+\.\d\d$/);
    expect(said("ema20")).toBe("EMA 20 —");
    expect(said("ema200")).toBe("EMA 200 —");
    expect(said("ma20")).toBe("MA 20 —");
    expect(said("ma50")).toBe("MA 50 —");
    expect(said("ma200")).toBe("MA 200 —");
    expect(said("bb")).toBe("BB 20 2 — —");
    expect(said("rsi")).toBe("RSI 14 —");
    expect(said("macd")).toBe("MACD 12 26 9 — —");
    expect(chartNow().series.filter((s: any) => s.kind === "line").map((s: any) => s.data.length)).toEqual([4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    chartNow().cross({ point: { x: 0, y: 0 }, logical: 0 });
    expect(said("ema9")).toBe("EMA 9 —");
    expect(said("ma20")).toBe("MA 20 —");
    v.dispose();
  });
});

describe("current and relative volume readout and searchable RVOL indicator", () => {
  it("shows CUR and RVOL pill by default on intraday bars, tiers warm/hot, and falls back to 20-bar RVOL on daily", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    const dayPill = host.querySelector(".cv-vol-pill");
    expect(dayPill).not.toBeNull();
    expect(dayPill!.textContent).toMatch(/^RVOL \d/);
    expect(dayPill!.classList.contains("cv-rvol-ok")).toBe(true);
    v.dispose();

    const makeIntraFetch = (volumeStats: any) => async (path: string) => {
      if (path.startsWith("/api/market/bars")) {
        return new Response(
          JSON.stringify({
            symbol: "NVDA",
            size: "1m",
            span: "1 D",
            intraday: true,
            bars: session("2026-11-30", 30, 60),
            volume_stats: volumeStats,
            src: "test",
            read_at_utc: "2026-11-30T15:00:00Z",
            session: { day: "2026-11-30", trading: true, close: "16:00" },
          }),
          { status: 200 },
        );
      }
      return new Response(JSON.stringify({ drawings: [], total: 0, overlays: [], cap: 100 }), { status: 200 });
    };

    vi.stubGlobal("fetch", makeIntraFetch({ current_vol: 14_200_000, avg_vol_20d: 3_736_842, rel_vol: 3.8, basis: "by_time" }));
    const warm = mount({ state: { range: "1D", size: "1m" } });
    await warm.v.show("NVDA");
    const wp = warm.host.querySelector(".cv-vol-pill")!;
    expect(wp.textContent).toBe("CUR 14.20M · RVOL 3.8x");
    expect(wp.classList.contains("cv-rvol-warm")).toBe(true);
    warm.v.dispose();

    vi.stubGlobal("fetch", makeIntraFetch({ current_vol: 25_000_000, avg_vol_20d: 4_000_000, rel_vol: 6.25, basis: "day" }));
    const hot = mount({ state: { range: "1D", size: "1m" } });
    await hot.v.show("NVDA");
    const hp = hot.host.querySelector(".cv-vol-pill")!;
    expect(hp.textContent).toBe("CUR 25.00M · RVOL 6.25x");
    expect(hp.classList.contains("cv-rvol-hot")).toBe(true);
    hot.v.dispose();
  });

  it("finds Volume and Relative Volume (RVOL) via search keywords and VOLUME category, and toggles RVOL sub-pane cleanly", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    menuBtn(host, "ind").click();
    const studio = menuList(host, "ind");
    const input = studio.querySelector<HTMLInputElement>(".qt-modal-filter input")!;
    const names = () => [...studio.querySelectorAll(".qt-ind-pick")].map((b) => b.textContent);

    for (const q of ["relative", "rvol", "current volume"]) {
      input.value = q;
      input.dispatchEvent(new Event("input"));
      expect(names(), q).toContain("Relative Volume (RVOL)");
    }

    input.value = "";
    input.dispatchEvent(new Event("input"));
    const volTab = [...studio.querySelectorAll<HTMLButtonElement>(".qt-cat-bar button")].find((b) => b.textContent === "VOLUME")!;
    volTab.click();
    expect(names()).toContain("Volume");
    expect(names()).toContain("Relative Volume (RVOL)");

    const rvolBtn = [...studio.querySelectorAll<HTMLButtonElement>(".qt-ind-pick")].find((b) => b.textContent === "Relative Volume (RVOL)")!;
    rvolBtn.click();
    expect(chartNow().panes().length).toBe(3);
    const rvSeries = chartNow().series.find((s: any) => s.pane === 2);
    expect(rvSeries?.kind).toBe("histogram");
    expect(rvSeries?.lines.map((l: any) => l.price)).toEqual([1, 2]);
    expect(rvSeries?.lines.map((l: any) => l.title)).toEqual(["1x", "2x"]);

    rvolBtn.click();
    expect(chartNow().panes().length).toBe(2);
    v.dispose();
    expect(lib.st.live.size).toBe(0);
  });
});

describe("the readout", () => {
  it("O H L C, the change and its percent, the volume and each indicator on, for the bar under the crosshair, else the last", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    const read = () => host.querySelector(".cv-read")!.textContent;
    expect(read()).toContain("C 31.00");
    expect(read()).toContain("▲ 0.50 (1.64%)");
    expect(host.querySelector(".cv-read .up")).not.toBeNull();
    expect(read()).toContain("Vol 1K");
    chartNow().cross({ point: { x: 50, y: 10 }, logical: 1 });
    expect(read()).toContain("2026-10-27");
    expect(read()).toContain("▼ 0.50 (1.61%)");
    chartNow().cross({ logical: undefined, point: undefined });
    expect(read()).toContain("2026-12-04");
    pickIn(host, "ind", "MA 20");
    expect(host.querySelector(".cv-read .ind-ma20")?.textContent).toMatch(/^MA 20 \d+\.\d\d$/);
    v.dispose();
  });

  it("Heikin Ashi says its candles are worked out, and reads the real bar", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    pickIn(host, "type", "Heikin Ashi");
    const read = host.querySelector(".cv-read")!.textContent!;
    expect(read).toContain("not traded prices");
    expect(read).toContain("O 30.10");
    expect(read).toContain("C 31.00");
    expect(mainOf().opts.lastValueVisible).toBe(false);
    expect(mainOf().lines[0].price).toBe(31);
    expect(localStorage.getItem("chart.type")).toBe('"heikin"');
    v.dispose();
  });
});

describe("types and indicators mount and unmount without a leak", () => {
  it("each type and every indicator: what is drawn, and dispose removes every series and pane", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    const kinds: Record<string, string> = {
      candles: "candles",
      hollow: "candles",
      volcandles: "custom",
      bars: "bars",
      highlow: "candles",
      line: "line",
      linemarkers: "line",
      step: "line",
      area: "area",
      baseline: "baseline",
      columns: "histogram",
      heikin: "candles",
      renko: "candles",
      linebreak: "candles",
      rangebars: "candles",
      kagi: "line",
      pnf: "candles",
    };
    for (const [t, name] of TYPES) {
      pickIn(host, "type", name);
      expect(mainOf().kind, t).toBe(kinds[t]);
      expect(chartNow().series.length).toBe(2);
      expect(chartNow().panes().length).toBe(2);
      expect(chartNow().series[1].pane).toBe(1);
      expect(lib.st.live.size).toBe(2);
    }
    pickIn(host, "type", "Candles");
    for (const [k, name] of INDS) if (k !== "volume" && k !== "vwap" && k !== "sessions") pickIn(host, "ind", name);
    expect(chartNow().series.length).toBe(16);
    expect(chartNow().panes().length).toBe(5);
    expect(chartNow().series.filter((s: any) => s.pane === 1).map((s: any) => s.kind)).toEqual(["histogram"]);
    expect(chartNow().series.filter((s: any) => s.pane === 2).map((s: any) => s.kind)).toEqual(["histogram"]);
    expect(chartNow().series.filter((s: any) => s.pane === 3).map((s: any) => s.kind)).toEqual(["line"]);
    expect(chartNow().series.filter((s: any) => s.pane === 4).map((s: any) => s.kind)).toEqual(["histogram", "line", "line"]);
    expect(JSON.parse(localStorage.getItem("chart.ind")!)).toEqual(["volume", "rvol", "ema9", "ema20", "ema200", "ma20", "ma50", "ma200", "bb", "rsi", "macd"]);
    pickIn(host, "ind", "RSI 14");
    expect(chartNow().panes().length).toBe(4);
    pickIn(host, "ind", "Volume");
    expect(chartNow().panes().length).toBe(3);
    v.dispose();
    expect(lib.st.live.size).toBe(0);
    expect(chartNow().panes().length).toBe(1);
    expect(chartNow().removed).toBe(true);
    expect(chartNow().cross).toBeNull();
    expect(host.querySelector(".draw-layer")).toBeNull();
  });

  it("the indicators menu stays open between switches; with Volume, RSI or MACD on, the drawings stay in the price's pane", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    const layer = host.querySelector(".draw-layer") as HTMLElement;
    expect(layer.style.height).toBe("200px");
    menuBtn(host, "ind").click();
    const list = menuList(host, "ind");
    const volBtn = [...list.querySelectorAll("button")].find((b) => b.textContent === "Volume") as HTMLButtonElement;
    const rsiBtn = [...list.querySelectorAll("button")].find((b) => b.textContent === "RSI 14") as HTMLButtonElement;
    volBtn.click();
    expect(list.hidden).toBe(false);
    expect(volBtn.getAttribute("aria-checked")).toBe("false");
    await settle();
    expect(layer.style.height).toBe("");
    rsiBtn.click();
    expect(list.hidden).toBe(false);
    expect(rsiBtn.getAttribute("aria-checked")).toBe("true");
    await settle();
    expect(layer.style.height).toBe("200px");
    rsiBtn.click();
    await settle();
    expect(layer.style.height).toBe("");
    document.body.click();
    expect(list.hidden).toBe(true);
    v.dispose();
  });

  it("the picks are kept on this device, and a refused store changes nothing", async () => {
    server();
    localStorage.setItem("chart.type", '"area"');
    localStorage.setItem("chart.ind", '["ma50"]');
    let { v, host } = mount();
    await v.show("GLDM");
    expect(mainOf().kind).toBe("area");
    expect(chartNow().series.length).toBe(2);
    expect(host.querySelector(".cv-read .ind-ma50")).not.toBeNull();
    v.dispose();
    localStorage.setItem("chart.type", "not json");
    const setItem = Storage.prototype.setItem;
    Storage.prototype.setItem = () => {
      throw new Error("refused");
    };
    try {
      ({ v, host } = mount());
      await v.show("GLDM");
      expect(mainOf().kind).toBe("candles");
      pickIn(host, "type", "Line");
      expect(mainOf().kind).toBe("line");
    } finally {
      Storage.prototype.setItem = setItem;
    }
    v.dispose();
  });
});

describe("drawings on the other views", () => {
  const level = { id: 7, symbol: "GLDM", timeframe: "1D", kind: "level", points: [{ time: "2026-11-27", price: 31 }], text: "", author: "jeszie", created_at: "", updated_at: "", watch_id: null, src: "table drawings, row id=7" };
  const line = { ...level, id: 8, kind: "trendline", points: [{ time: "2026-11-27", price: 30 }, { time: "2026-12-02", price: 31 }], src: "table drawings, row id=8" };

  it("the readout and the indicators lie over the chart, and what the bars are opens from the source's name", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    const over = host.querySelector(".cv-body > .cv-over") as HTMLElement;
    expect(over.querySelector(".cv-read")?.textContent).toContain("O ");
    const btn = menuBtn(host, "source");
    const box = menuList(host, "source");
    expect([btn.textContent, box.hidden]).toEqual(["IBKR", true]);
    btn.click();
    expect([box.hidden, btn.getAttribute("aria-expanded")]).toEqual([false, "true"]);
    expect(box.contains(v.notes!)).toBe(true);
    expect(v.notes?.textContent).toContain("daily bars");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(box.hidden).toBe(true);
    v.dispose();
  });

  it("on week and month bars every drawing shows, each point on the bar that holds its day, and the tools are off", async () => {
    const calls = server({ drawings: [level, line] });
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    pickIn(host, "size", "1 week");
    await settle();
    expect(host.querySelector(".draw-info")?.textContent).toContain(WEEK_WORDS);
    const off = [...host.querySelectorAll(".draw-bar button")].filter((b) => (b as HTMLButtonElement).disabled).map((b) => b.textContent);
    expect(off).toEqual(["Line", "Level", "Box", "Note", "Delete"]);
    expect(tool(host, "Crosshair").disabled).toBe(false);
    expect(tool(host, "Ruler").disabled).toBe(false);
    for (const name of ["Ray", "Extended line", "Horizontal ray", "Vertical line", "Parallel channel", "Fib retracement", "Long position", "Short position", "Snap"]) {
      expect(tool(host, name).disabled, name).toBe(false);
    }
    const seg = host.querySelector(".draw-svg line.shape:not(.ext)") as Element;
    const lines = [...host.querySelectorAll(".draw-svg line.shape")].map((l) => [l.getAttribute("x1"), l.getAttribute("x2")]);
    expect(seg).not.toBeNull();
    expect(lines).toContainEqual(["200", "250"]);
    const layer = host.querySelector(".draw-layer") as HTMLElement;
    const PE: any = (globalThis as any).PointerEvent ?? MouseEvent;
    layer.dispatchEvent(new PE("pointerdown", { clientX: 100, clientY: 240, bubbles: true }));
    await settle();
    expect(calls.filter((c) => c.startsWith("POST")).length).toBe(0);
    pickIn(host, "size", "1 month");
    await settle();
    expect(host.querySelector(".draw-info")?.textContent).toContain(WEEK_WORDS);
    pickIn(host, "size", "1 day");
    await settle();
    expect(host.querySelector(".draw-info")?.textContent).not.toContain(WEEK_WORDS);
    expect(tool(host, "Level").disabled).toBe(false);
    v.dispose();
  });

  it("the list lies over the chart and opens from its count; what went wrong shows by itself, and what the greyed tools say does not", async () => {
    server({ drawings: [level, line] });
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    const info = host.querySelector(".cv-body > .draw-info") as HTMLElement;
    const count = host.querySelector(".draw-count") as HTMLButtonElement;
    expect(count.textContent).toBe("✎ 2");
    expect(info.classList.contains("open")).toBe(false);
    count.click();
    expect([info.classList.contains("open"), count.getAttribute("aria-expanded")]).toEqual([true, "true"]);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect([info.classList.contains("open"), count.getAttribute("aria-expanded")]).toEqual([false, "false"]);

    vi.stubGlobal("fetch", async () => ({ status: 500, json: async () => ({ error: "The store is read-only." }) }));
    (host.querySelector(".draw-items button") as HTMLElement).click();
    tool(host, "Delete").click();
    await settle();
    const msg = info.querySelector(".draw-msg") as HTMLElement;
    expect([msg.classList.contains("quiet"), msg.querySelector(".note")?.textContent]).toEqual([false, "The store is read-only."]);
    (msg.querySelector("button") as HTMLElement).click();
    expect(msg.childNodes.length).toBe(0);

    server();
    pickIn(host, "size", "1 week");
    await settle();
    expect(msg.classList.contains("quiet")).toBe(true);
    expect(tool(host, "Level").title).toBe(WEEK_WORDS);
    v.dispose();
  });

  it("the bots' lines on week bars take each bar's last day's value", async () => {
    const days = weekdays();
    server({ overlays: [{ name: "QQQ 200-day average", strategy: "bot1", kind: "line", points: days.map((b, i) => ({ time: b.time, value: i })), src: "table bot1_signals" }] });
    const { v, host } = mount();
    await v.show("QQQ");
    await settle();
    pickIn(host, "size", "1 week");
    await settle();
    const pts = (host.querySelector(".draw-svg polyline.overlay") as Element).getAttribute("points")!.split(" ");
    expect(pts.length).toBe(6);
    expect(pts[4]).toBe("200,510");
    expect(pts[5]).toBe("250,360");
    v.dispose();
  });

  it("on Heikin Ashi a point snaps to the real bar's prices, never the worked-out ones", async () => {
    const calls = server();
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    pickIn(host, "type", "Heikin Ashi");
    tool(host, "Level").click();
    const layer = host.querySelector(".draw-layer") as HTMLElement;
    const PE: any = (globalThis as any).PointerEvent ?? MouseEvent;
    layer.dispatchEvent(new PE("pointerdown", { clientX: 100, clientY: 272, bubbles: true }));
    await settle();
    expect(calls).toContain("POST /api/drawings");
    expect(host.querySelector(".draw-info")?.textContent).toContain("$31.00");
    v.dispose();
  });
});

describe("with no bars", () => {
  it("every tool and menu is off, and the chart says why, without an error", async () => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ bars: [], problem: "daily bars: [162] Trading TWS session is connected from a different IP address" }), { status: 200 }));
    const { v, host } = mount();
    await v.show("NOBARS");
    expect(host.querySelector(".chart-empty")?.textContent).toContain("another session");
    const all = [...host.querySelectorAll<HTMLButtonElement>(".draw-bar button, .cv-ranges button"), ...(["size", "type", "ind"] as const).map((m) => menuBtn(host, m))];
    expect(all.length).toBe(19 + 9 + 3);
    expect(all.every((b) => b.disabled)).toBe(true);
    expect(lib.st.charts.length).toBe(0);
    v.dispose();
  });
});

describe("at phone width", () => {
  it("every part is there, and the tool column lies down as a row that wraps", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    for (const sel of [".chart-menus", ".cv-read", ".cv-body .draw-bar", ".cv-body .chart", ".cv-ranges", ".cv-count", ".draw-info"]) expect(host.querySelector(sel), sel).not.toBeNull();
    for (const b of host.querySelectorAll(".draw-bar button")) {
      expect(b.querySelector("svg")).not.toBeNull();
      expect(b.querySelector(".sr")?.textContent).toBeTruthy();
      expect(b.getAttribute("title")).toBeTruthy();
    }
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    const block = css.slice(css.indexOf("/* The chart: the line under the candles"));
    expect(block.length).toBeGreaterThan(100);
    const phone = block.slice(block.indexOf("@media (max-width: 760px)"));
    expect(phone).toMatch(/\.cv-body \{ flex-direction: column; \}/);
    expect(phone).toMatch(/\.cv-body \.draw-bar \{ flex-direction: row; flex-wrap: wrap; \}/);
    expect(block).toMatch(/\.chart-menus \{[^}]*flex-wrap: wrap/);
    expect(block).toMatch(/\.cv-read \{[^}]*flex-wrap: wrap/);
    expect(block).toMatch(/\.cv-foot \{[^}]*flex-wrap: wrap/);
    expect(block).toMatch(/\.cv \{[^}]*min-width: 0/);
    v.dispose();
  });
});

const rangeBtn = (host: HTMLElement, r: string) => [...host.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === r) as HTMLButtonElement;
const bars = (calls: string[]) => calls.filter((c) => c.includes("/api/market/bars")).map((c) => c.replace("GET /api/market/bars?symbol=GLDM&", ""));
const sizeNames = (host: HTMLElement) => {
  menuBtn(host, "size").click();
  const names = [...menuList(host, "size").querySelectorAll("[data-k]")].map((b) => b.textContent);
  menuBtn(host, "size").click();
  return names;
};

describe("bars inside the day and the longer ranges", () => {
  it("a pick that needs another read makes one and says Reading…; a pick inside what is held makes none", async () => {
    let release: () => void = () => {};
    let hold = false;
    const calls = server({ delay: () => (hold ? new Promise<void>((r) => (release = r)) : Promise.resolve()) });
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    expect(bars(calls)).toEqual(["size=1d&span=1%20Y"]);
    hold = true;
    rangeBtn(host, "5Y").click();
    await settle();
    expect(host.querySelector(".cv-count")?.firstChild?.textContent).toBe("Reading…");
    hold = false;
    release();
    await settle();
    expect(bars(calls)).toEqual(["size=1d&span=1%20Y", "size=1d&span=5%20Y"]);
    expect(sizeOn(host)).toBe("1W");
    for (const r of ["1Y", "YTD", "6M"]) rangeBtn(host, r).click();
    await settle();
    expect(bars(calls).length).toBe(2);
    rangeBtn(host, "1D").click();
    await settle();
    expect(sizeOn(host)).toBe("1m");
    pickIn(host, "size", "5 min");
    await settle();
    rangeBtn(host, "5D").click();
    await settle();
    rangeBtn(host, "1D").click();
    await settle();
    for (const [, name] of TYPES) pickIn(host, "type", name);
    for (const [, name] of INDS) pickIn(host, "ind", name);
    await settle();
    expect(bars(calls)).toEqual(["size=1d&span=1%20Y", "size=1d&span=5%20Y", "size=1m&span=1%20D", "size=5m&span=1%20D", "size=1m&span=5%20D"]);
    rangeBtn(host, "10Y").click();
    await settle();
    rangeBtn(host, "5Y").click();
    await settle();
    expect(bars(calls).slice(5)).toEqual(["size=1d&span=10%20Y&ind=ema9,ema20,ema200,macd"]);
    v.dispose();
  });

  it("each range offers only the sizes the paper Gateway answered, and opens on one that fills it", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    const seen: Record<string, [string | null, (string | null)[]]> = {};
    for (const r of ["1D", "5D", "1M", "3M", "6M", "YTD", "1Y", "5Y", "10Y"]) {
      rangeBtn(host, r).click();
      await settle();
      seen[r] = [sizeOn(host)!, sizeNames(host)];
    }
    expect(seen).toEqual({
      "1D": ["1m", ["1 min", "2 min", "3 min", "5 min", "15 min", "30 min", "1 hour", "2 hours", "3 hours", "4 hours"]],
      "5D": ["1m", ["1 min", "5 min", "10 min", "15 min", "30 min", "1 hour", "2 hours", "3 hours", "4 hours"]],
      "1M": ["30m", ["15 min", "30 min", "1 hour", "2 hours", "3 hours", "4 hours", "1 day"]],
      "3M": ["4h", ["1 hour", "2 hours", "3 hours", "4 hours", "1 day"]],
      "6M": ["1D", ["4 hours", "1 day", "1 week"]],
      YTD: ["1D", ["1 day", "1 week"]],
      "1Y": ["1D", ["1 day", "1 week", "1 month"]],
      "5Y": ["1W", ["1 day", "1 week", "1 month"]],
      "10Y": ["1M", ["1 day", "1 week", "1 month"]],
    });
    v.dispose();
  });

  it("the program's VWAP and session columns are drawn on bars inside the day and nothing on daily bars", async () => {
    server({ intra: (size) => twoDays(size).map((b: any, i: number) => ({ ...b, vwap: i < 3 ? null : 100 + i, sess: i < 5 ? "pre" : "regular" })) });
    const { v, host } = mount();
    await v.show("GLDM");
    pickIn(host, "ind", "VWAP (bars inside the day)");
    pickIn(host, "ind", "Session shading (bars inside the day)");
    expect(chartNow().series.some((s: any) => s.opts.color === "#5fd3ff")).toBe(false);
    expect(chartNow().series.some((s: any) => s.opts.priceScaleId === "sess")).toBe(false);
    rangeBtn(host, "1D").click();
    await settle();
    const line = chartNow().series.find((s: any) => s.opts.color === "#5fd3ff");
    expect(line.data.length).toBe(473 - 3);
    expect(line.data[0].value).toBe(103);
    const shade = chartNow().series.find((s: any) => s.opts.priceScaleId === "sess");
    expect(shade.data.length).toBe(5);
    v.dispose();
  });

  it("New York time in the readout, each new day marked, volume and every indicator at any size, a dash where short", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    for (const [k, name] of INDS) if (k !== "volume" && k !== "vwap" && k !== "sessions") pickIn(host, "ind", name);
    rangeBtn(host, "1D").click();
    await settle();
    const read = () => host.querySelector(".cv-read")!.textContent!;
    expect(read()).toContain("2026-11-30 10:52 NY");
    expect(host.querySelector(".cv-count")?.textContent).toContain("473 1 min bars");
    expect(chartNow().timeScale().range).toEqual({ from: 390, to: 472.5 });
    const marks = chartNow().series.find((s: any) => s.opts.priceScaleId === "days");
    expect(marks.data).toEqual([expect.objectContaining({ time: Date.UTC(2026, 10, 30, 9, 30) / 1000 })]);
    expect(read()).toMatch(/Vol \d/);
    expect(read()).toMatch(/MA 200 \d+\.\d\d/);
    pickIn(host, "size", "30 min");
    await settle();
    expect(read()).toContain("2026-11-30 10:30 NY");
    expect(host.querySelector(".cv-read .ind-ma50")?.textContent).toBe("MA 50 —");
    expect(host.querySelector(".cv-read .ind-ma200")?.textContent).toBe("MA 200 —");
    expect(host.querySelector(".cv-read .ind-rsi")?.textContent).toMatch(/^RSI 14 \d+\.\d\d$/);
    chartNow().cross({ point: { x: 0, y: 0 }, logical: 0 });
    expect(read()).toContain("2026-11-27 09:30 NY");
    v.dispose();
  });

  it("shares intraday drawings across sizes alongside daily levels and measures minutes", async () => {
    const level = { id: 7, symbol: "GLDM", timeframe: "1D", kind: "level", points: [{ time: "2026-11-27", price: 30 }], text: "", author: "jeszie", created_at: "", updated_at: "", watch_id: null, src: "table drawings, row id=7" };
    const line = { ...level, id: 8, kind: "trendline", points: [{ time: "2026-11-20", price: 30 }, { time: "2026-11-27", price: 31 }], src: "table drawings, row id=8" };
    const calls = server({ drawings: [level, line], overlays: [{ name: "QQQ 200-day average", strategy: "bot1", kind: "line", points: weekdays().map((b, i) => ({ time: b.time, value: i })), src: "table bot1_signals" }] });
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    expect(host.querySelectorAll(".draw-svg line.shape:not(.ext)").length).toBe(2);
    rangeBtn(host, "5D").click();
    await settle();
    expect(host.querySelectorAll(".draw-svg line.shape").length).toBe(1);
    expect(host.querySelector(".draw-svg polyline.overlay")).toBeNull();
    expect(host.querySelector(".draw-info")?.textContent).not.toContain(WEEK_WORDS);
    expect(WEEK_WORDS).toBe("Drawings are made on 1 day or intraday bars.");
    expect(calls).toContain("GET /api/drawings?symbol=GLDM&timeframe=INTRA");
    for (const name of ["Line", "Level", "Box", "Note", "Crosshair", "Snap", "Long position", "Fib retracement"]) expect(tool(host, name).disabled).toBe(false);
    tool(host, "Ruler").click();
    const layer = host.querySelector(".draw-layer") as HTMLElement;
    const PE: any = (globalThis as any).PointerEvent ?? MouseEvent;
    layer.dispatchEvent(new PE("pointerdown", { clientX: 50, clientY: 300, bubbles: true }));
    layer.dispatchEvent(new PE("pointermove", { clientX: 250, clientY: 240, bubbles: true }));
    layer.dispatchEvent(new PE("pointerup", { clientX: 250, clientY: 240, bubbles: true }));
    await settle();
    expect(host.querySelector(".ruler-label")?.textContent).toContain("4 bars");
    expect(calls.filter((c) => c.startsWith("POST")).length).toBe(0);
    expect(host.querySelector(".ruler-label")?.textContent).toContain("4 min");
    const posted: any[] = [];
    const fetch = globalThis.fetch;
    vi.stubGlobal("fetch", (path: string, init: RequestInit) => {
      if (path === "/api/drawings") posted.push(JSON.parse(String(init.body)));
      return fetch(path, init);
    });
    for (const name of ["Level", "Line"]) {
      tool(host, name).click();
      layer.dispatchEvent(new PE("pointerdown", { clientX: 50, clientY: 300, bubbles: true }));
      layer.dispatchEvent(new PE("pointermove", { clientX: 450, clientY: 240, bubbles: true }));
      layer.dispatchEvent(new PE("pointerup", { clientX: 450, clientY: 240, bubbles: true }));
      await settle();
    }
    expect(posted.map((d) => d.kind)).toEqual(["level", "trendline"]);
    for (const d of posted) {
      expect(d.timeframe).toBe("INTRA");
      for (const point of d.points) expect(point.time).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/);
    }
    pickIn(host, "size", "30 min");
    await settle();
    expect(host.querySelectorAll(".draw-svg line.shape:not(.ext)")).toHaveLength(3);
    rangeBtn(host, "1Y").click();
    await settle();
    expect(calls.filter((c) => c.endsWith("timeframe=1D"))).toHaveLength(2);
    expect(tool(host, "Level").disabled).toBe(false);
    v.dispose();
  });

  it("when IBKR's newest bar is behind the read while New York is open, the source's mark says how late, from the gap measured", async () => {
    server({ readAt: "2026-11-30T16:08:00Z" });
    const { v, host } = mount();
    await v.show("GLDM");
    rangeBtn(host, "1D").click();
    await settle();
    expect(host.querySelector(".cv-src-line")?.firstChild?.textContent).toBe("IBKR bars, about 15 minutes late (measured: IBKR's last bar is 15 minutes old).");
    expect(host.querySelector(".cv-src-mark")?.textContent).toBe("late 15 min");
    v.dispose();
    server({ readAt: "2026-11-30T21:30:00Z" });
    const b = mount();
    await b.v.show("GLDM");
    rangeBtn(b.host, "1D").click();
    await settle();
    expect(b.host.querySelector(".cv-src-line")?.firstChild?.textContent).toBe("IBKR bars: this account's are about 15 minutes late.");
    b.v.dispose();
  });

  it("before today's first bar the newest is the last session's: no late line from it", async () => {
    server({ readAt: "2026-11-30T14:40:00Z", intra: (size) => session("2026-11-27", 390, STEP[size]) });
    const { v, host } = mount();
    await v.show("GLDM");
    rangeBtn(host, "1D").click();
    await settle();
    expect(host.querySelector(".cv-src-line")?.firstChild?.textContent).toBe("IBKR bars: this account's are about 15 minutes late.");
    v.dispose();
  });

  it("on longer bars nothing is measured: the line keeps this account's 15 minutes; 1-minute bars measure it", async () => {
    server({ readAt: "2026-11-30T16:08:00Z" });
    const { v, host } = mount();
    await v.show("GLDM");
    const line = () => host.querySelector(".cv-src-line")?.firstChild?.textContent ?? null;
    rangeBtn(host, "3M").click();
    await settle();
    expect(line()).toBe("IBKR bars: this account's are about 15 minutes late.");
    rangeBtn(host, "1M").click();
    await settle();
    expect(line()).toBe("IBKR bars: this account's are about 15 minutes late.");
    rangeBtn(host, "1D").click();
    await settle();
    expect(line()).toBe("IBKR bars, about 15 minutes late (measured: IBKR's last bar is 15 minutes old).");
    rangeBtn(host, "3M").click();
    await settle();
    expect(line()).toBe("IBKR bars: this account's are about 15 minutes late.");
    v.dispose();
  });

  it("a refusal inside the day is said, nothing more is asked, and the view stays", async () => {
    const calls = server({ problem: (s) => (s === "1d" ? null : "IBKR refused these bars with error 162: another session holds this account's market data, or IBKR's limit on history reads was reached. Nothing more was asked.") });
    const { v, host } = mount();
    await v.show("GLDM");
    rangeBtn(host, "1D").click();
    await settle();
    expect(bars(calls).length).toBe(2);
    expect(host.querySelector(".cv-count")?.textContent).toContain("Not read: IBKR refused these bars with error 162");
    expect([...host.querySelectorAll(".cv-ranges button[aria-pressed=true]")].map((b) => b.textContent)).toEqual(["1Y"]);
    expect(host.querySelector(".cv-count")?.textContent).toContain("daily bars");
    v.dispose();
  });

  it("dividend-adjusted day bars are named on the chart and behind its ?", async () => {
    server({ adjusted: true });
    const { v, host } = mount();
    await v.show("GLDM");
    const c = host.querySelector(".cv-count")!;
    expect(c.textContent).toContain("Dividend-adjusted");
    expect(c.querySelector(".cv-notes .hint-tip")?.textContent ?? c.textContent).toContain("IBKR dividend-adjusted daily bars");
    expect(c.textContent).not.toContain("daily bars as traded");
    v.dispose();
  });
});

describe("the once-a-minute read", () => {
  afterEach(() => {
    vi.useRealTimers();
    delete (document as any).hidden;
  });

  it("runs while bars inside the day show, the tab is visible and New York is open; stops on a range or symbol change; never doubles", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-11-30T16:08:00Z"));
    const calls = server();
    const { v, host } = mount();
    await v.show("GLDM");
    const minute = async (n = 1) => {
      for (let i = 0; i < n; i++) {
        vi.advanceTimersByTime(60_000);
        await settle();
      }
    };
    await minute(2);
    expect(bars(calls).length).toBe(1);
    rangeBtn(host, "1D").click();
    await settle();
    expect(bars(calls).length).toBe(2);
    await minute();
    expect(bars(calls).slice(2)).toEqual(["size=1m&span=1%20D"]);
    await minute();
    expect(bars(calls).length).toBe(4);
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    await minute(2);
    expect(bars(calls).length).toBe(4);
    delete (document as any).hidden;
    rangeBtn(host, "5D").click();
    await settle();
    expect(bars(calls).length).toBe(5);
    await minute();
    expect(bars(calls).slice(5)).toEqual(["size=1m&span=1%20D"]);
    for (let i = 0; i < 3; i++) {
      rangeBtn(host, "1D").click();
      await settle();
      rangeBtn(host, "5D").click();
      await settle();
    }
    const before = bars(calls).length;
    await minute();
    expect(bars(calls).length).toBe(before + 1);
    rangeBtn(host, "1Y").click();
    await settle();
    await minute(3);
    expect(bars(calls).length).toBe(before + 1);
    rangeBtn(host, "1D").click();
    await settle();
    const n = bars(calls).length;
    vi.setSystemTime(new Date("2026-11-30T14:20:00Z"));
    await minute(2);
    vi.setSystemTime(new Date("2026-11-30T21:30:00Z"));
    await minute(2);
    expect(bars(calls).length).toBe(n);
    vi.setSystemTime(new Date("2026-11-30T16:30:00Z"));
    await v.show("GLDM");
    const m = bars(calls).length;
    await minute(2);
    expect(bars(calls).length).toBe(m + 2);
    rangeBtn(host, "1Y").click();
    await settle();
    await v.show("GLDM");
    const k = bars(calls).length;
    await minute(2);
    expect(bars(calls).length).toBe(k);
    v.dispose();
  });

  it("the minute's new bar comes into view at the right edge; a view dragged back and the crosshair's bar stay", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-11-30T16:08:00Z"));
    let monday = 83;
    server({ intra: (size, span) => (span === "1 D" ? session("2026-11-30", monday++, STEP[size]) : twoDays(size)) });
    const { v, host } = mount();
    await v.show("GLDM");
    rangeBtn(host, "5D").click();
    pickIn(host, "size", "1 min");
    await settle();
    expect(host.querySelector(".cv-count")?.textContent).toContain("473 1 min bars");
    const range = () => chartNow().timeScale().range;
    const to0 = range().to;
    expect(to0).toBe(472.5);
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(range().to).toBe(472.5);
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(host.querySelector(".cv-count")?.textContent).toContain("474 1 min bars");
    expect(range().to).toBe(473.5);
    expect(host.querySelector(".cv-read")!.textContent).toContain("2026-11-30 10:53 NY");
    chartNow().timeScale().setVisibleLogicalRange({ from: 50, to: 150 });
    chartNow().cross({ point: { x: 1, y: 1 }, logical: 100 });
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(host.querySelector(".cv-count")?.textContent).toContain("475 1 min bars");
    expect(range()).toEqual({ from: 50, to: 150 });
    expect(host.querySelector(".cv-read")!.textContent).toContain("2026-11-27 11:10 NY");
    v.dispose();
  });

  it("goes on past the close until the day's last bars are read, then stops", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-11-30T21:05:00Z"));
    const calls = server({ readAt: "2026-11-30T21:05:00Z" });
    const { v, host } = mount();
    await v.show("GLDM");
    rangeBtn(host, "1D").click();
    await settle();
    const n = bars(calls).length;
    for (let i = 0; i < 2; i++) {
      vi.advanceTimersByTime(60_000);
      await settle();
    }
    expect(bars(calls).length).toBe(n + 2);
    vi.setSystemTime(new Date("2026-11-30T21:17:00Z"));
    for (let i = 0; i < 3; i++) {
      vi.advanceTimersByTime(60_000);
      await settle();
    }
    expect(bars(calls).length).toBe(n + 2);
    v.dispose();
  });

  it("a minute read that fails is not asked again for five minutes", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-11-30T16:08:00Z"));
    let read = 0;
    const calls = server({ intra: (size) => (read++ === 0 ? twoDays(size) : []) });
    const { v, host } = mount();
    await v.show("GLDM");
    rangeBtn(host, "1D").click();
    await settle();
    const n = bars(calls).length;
    for (let i = 0; i < 5; i++) {
      vi.advanceTimersByTime(60_000);
      await settle();
    }
    expect(bars(calls).length).toBe(n + 1);
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(bars(calls).length).toBe(n + 2);
    v.dispose();
  });

  it("leaving the page takes the chart, its listeners and its timers with it", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const calls = server();
    const remove = vi.spyOn(document, "removeEventListener");
    const { v, host } = mount();
    await v.show("GLDM");
    rangeBtn(host, "1D").click();
    await settle();
    host.remove();
    vi.advanceTimersByTime(1000);
    expect(chartNow().removed).toBe(true);
    expect(lib.st.live.size).toBe(0);
    expect(remove.mock.calls.some(([t]) => t === "click")).toBe(true);
    expect(remove.mock.calls.some(([t]) => t === "keydown")).toBe(true);
    const n = calls.length;
    vi.advanceTimersByTime(180_000);
    await settle();
    expect(calls.length).toBe(n);
    remove.mockRestore();
    v.dispose();
  });
});

describe("the range and size picked on a chart", () => {
  it("another symbol opens on the last range and size picked, in one read", async () => {
    const calls = server();
    const { v, host } = mount();
    await v.show("GLDM");
    rangeBtn(host, "5D").click();
    await settle();
    pickIn(host, "size", "15 min");
    await settle();
    expect(v.state()).toMatchObject({ range: "5D", size: "15m" });
    expect(localStorage.getItem("chart.view")).toBeNull();
    const before = bars(calls).length;
    await v.show("SPY");
    await settle();
    expect(bars(calls).slice(before)).toEqual(["GET /api/market/bars?symbol=SPY&size=15m&span=5%20D"]);
    expect(sizeOn(host)).toBe("15m");
    expect([...host.querySelectorAll(".cv-ranges button[aria-pressed=true]")].map((b) => b.textContent)).toEqual(["5D"]);
    rangeBtn(host, "1Y").click();
    await settle();
    expect(bars(calls).slice(before)).toEqual(["GET /api/market/bars?symbol=SPY&size=15m&span=5%20D", "GET /api/market/bars?symbol=SPY&size=1d&span=1%20Y"]);
    v.dispose();
  });

  it("a symbol the picked size cannot serve opens on the range's own size, and the next one tries the pick again", async () => {
    opensOn = { range: "5D", size: "15m" };
    const calls = server({ problem: (s) => (s === "15m" ? "IBKR sent no 15 min bars" : null) });
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    expect(bars(calls)).toEqual(["size=15m&span=5%20D", "size=1m&span=5%20D"]);
    expect(sizeOn(host)).toBe("1m");
    calls.length = 0;
    await v.show("SPY");
    await settle();
    expect(bars(calls)[0]).toBe("GET /api/market/bars?symbol=SPY&size=15m&span=5%20D");
    v.dispose();
  });

  it("when no size inside the day reads, the symbol opens on a year of day bars and the chart works", async () => {
    opensOn = { range: "1D", size: "5m" };
    const calls = server({ problem: (s) => (s === "1d" ? null : "Not read: error 162") });
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    expect(bars(calls)).toEqual(["size=5m&span=1%20D", "size=1m&span=1%20D", "size=1d&span=1%20Y"]);
    expect([...host.querySelectorAll(".cv-ranges button[aria-pressed=true]")].map((b) => b.textContent)).toEqual(["1Y"]);
    expect(rangeBtn(host, "5Y").disabled).toBe(false);
    rangeBtn(host, "5Y").click();
    await settle();
    expect(v.state()).toMatchObject({ range: "5Y", size: "1W" });
    v.dispose();
  });
});

describe("the page's lines and the bots'", () => {
  it("the page's lines are solid in their own colours, never the bots' dashed cyan, and the legend says which is which", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    expect(host.querySelector(".cv-legend")?.textContent).toBe("");
    for (const name of ["MA 20", "MA 50", "MA 200", "Bollinger bands", "MACD"]) pickIn(host, "ind", name);
    await settle();
    const lines = chartNow().series.filter((s: any) => s.kind === "line");
    expect(lines.length).toBe(8);
    for (const s of lines) {
      expect(s.opts.lineStyle ?? 0).toBe(0);
      expect(String(s.opts.color).toLowerCase()).not.toBe("#5ecbff");
    }
    expect(host.querySelector(".cv-legend")?.textContent).toBe("━━━━━ this page's · ╌ the bots'");
    const marks = [...host.querySelectorAll(".cv-legend .lg-page")].map((m) => (m as HTMLElement).style.color);
    expect(marks.length).toBe(5);
    expect(new Set(marks).size).toBe(4);
    expect(marks.every((c) => c !== "")).toBe(true);
    v.dispose();
  });

  it("the Area type is drawn in grey, never the bots' cyan", async () => {
    localStorage.setItem("chart.type", '"area"');
    server();
    const { v } = mount();
    await v.show("GLDM");
    await settle();
    const main = chartNow().series.find((s: any) => s.kind === "area");
    expect(String(main.opts.lineColor).toLowerCase()).toBe(AREA_COLOR);
    expect(String(main.opts.lineColor).toLowerCase()).not.toBe("#5ecbff");
    localStorage.removeItem("chart.type");
    v.dispose();
  });

  it("a week's bar is named by its week in the readout", async () => {
    server();
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    pickIn(host, "size", "1 week");
    await settle();
    expect(host.querySelector(".cv-read span")?.textContent).toBe("week of Nov 30");
    v.dispose();
  });

  it("pre-market high and low levels draw on intraday charts only when valid", async () => {
    let valid = true;
    server({
      pmLevels: () =>
        valid
          ? { day: "2026-11-30", pm_volume: 150000, avg_vol_20d: 1000000, pm_vol_pct: 15, min_pct: 10, valid: true, high: 33.4, low: 29.8 }
          : { day: "2026-11-30", pm_volume: 50000, avg_vol_20d: 1000000, pm_vol_pct: 5, min_pct: 10, valid: false, high: null, low: null },
    });
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    expect(mainOf().lines.filter((l: any) => l.title === "PM H" || l.title === "PM L")).toEqual([]);
    rangeBtn(host, "1D").click();
    await settle();
    const drawn = mainOf().lines.filter((l: any) => l.title === "PM H" || l.title === "PM L");
    expect(drawn.map((l: any) => [l.title, l.price])).toEqual([
      ["PM H", 33.4],
      ["PM L", 29.8],
    ]);
    valid = false;
    pickIn(host, "size", "5 min");
    await settle();
    expect(mainOf().lines.filter((l: any) => l.title === "PM H" || l.title === "PM L")).toEqual([]);
    v.dispose();
  });
});

describe("indicator-set: VWAP, EMA 9/20/200, MACD 12/26/9, Volume pane and help popover", () => {
  it("draws Rust server indicators directly, puts Volume and MACD in separate panes, toggles each independently, and shows the help popover", async () => {
    const intraBars = twoDays("1m").map((b: any, i: number) => ({ ...b, vwap: 42.5 + i * 0.01, sess: i < 5 ? "pre" : "regular" }));
    const n = intraBars.length;
    const rustInds = {
      ema9: intraBars.map((_: any, i: number) => (i < 8 ? null : 51.25)),
      ema20: intraBars.map((_: any, i: number) => (i < 19 ? null : 52.5)),
      ema200: intraBars.map((_: any, i: number) => (i < 199 ? null : 53.75)),
      macd: intraBars.map((_: any, i: number) => (i < 25 ? null : -0.125)),
      macd_signal: intraBars.map((_: any, i: number) => (i < 33 ? null : -0.05)),
      macd_hist: intraBars.map((_: any, i: number) => (i < 33 ? null : -0.075)),
    };
    opensOn = { range: "1D", size: "1m" };
    server({ intra: () => intraBars, indicators: rustInds });
    const { v, host } = mount();
    await v.show("ABCD");
    await settle();

    expect(chartNow().panes().length).toBe(2);
    expect(chartNow().series.filter((s: any) => s.pane === 1 && s.opts.priceScaleId === "vol").length).toBe(1);
    pickIn(host, "ind", "Volume");
    expect(chartNow().panes().length).toBe(1);
    pickIn(host, "ind", "Volume");
    expect(chartNow().panes().length).toBe(2);

    for (const name of ["VWAP (bars inside the day)", "EMA 9", "EMA 20", "EMA 200", "MACD"]) pickIn(host, "ind", name);
    expect(chartNow().panes().length).toBe(3);

    const byColor = (col: string) => chartNow().series.find((s: any) => s.kind === "line" && s.opts.color === col);
    expect(byColor(IND_COLOR.vwap).data.length).toBe(n);
    expect(byColor(IND_COLOR.ema9).data[0].value).toBe(51.25);
    expect(byColor(IND_COLOR.ema20).data[0].value).toBe(52.5);
    expect(byColor(IND_COLOR.ema200).data[0].value).toBe(53.75);

    const macdPane = chartNow().series.filter((s: any) => s.pane === 2);
    expect(macdPane.map((s: any) => s.kind)).toEqual(["histogram", "line", "line"]);
    expect(macdPane[0].data.at(-1).value).toBe(-0.075);
    expect(macdPane[1].data.at(-1).value).toBe(-0.125);
    expect(macdPane[2].data.at(-1).value).toBe(-0.05);

    const read = host.querySelector(".cv-read")!.textContent!;
    expect(read).toContain("VWAP ");
    expect(read).toContain("EMA 9 51.25");
    expect(read).toContain("EMA 20 52.50");
    expect(read).toContain("EMA 200 53.75");
    expect(read).toContain("MACD 12 26 9 -0.125 -0.050");

    pickIn(host, "ind", "EMA 20");
    expect(byColor(IND_COLOR.ema20)).toBeUndefined();
    expect(byColor(IND_COLOR.ema9)).toBeDefined();
    expect(byColor(IND_COLOR.ema200)).toBeDefined();

    const helpBtn = host.querySelector(".chart-menus .hint-btn") as HTMLButtonElement;
    const helpTip = host.querySelector(".chart-menus .hint-tip") as HTMLElement;
    expect(helpBtn).not.toBeNull();
    helpBtn.click();
    expect(helpBtn.getAttribute("aria-expanded")).toBe("true");
    expect(helpTip.textContent).toBe(IND_HELP);
    expect(helpTip.textContent).toContain("VWAP: the day's volume-weighted average price, above = buyers in control");
    expect(helpTip.textContent).toContain("resets 4:00 am ET");
    expect(helpTip.textContent).toContain("EMAs: moving averages, 9/20 short-term support, 200 a big daily level");
    expect(helpTip.textContent).toContain("MACD: momentum, avoid buying breakouts while the 1-minute MACD is negative");
    v.dispose();
  });
});

describe("replay capture integration", () => {
  it("stops live REC immediately on extended <-> overnight sessionHours switches and preserves monotonic per-feed static quote timestamps", async () => {
    const intraBars = twoDays("1m");
    const lastBarMs = (intraBars.at(-1)!.utc as number) * 1000;
    const replayPosts: any[] = [];
    opensOn = { range: "1D", size: "1m" };
    server({ intra: () => intraBars });
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url === "/api/replays" && init?.method === "POST") {
        replayPosts.push(JSON.parse(String(init.body)));
        return Response.json({ id: 55 });
      }
      const res = await baseFetch(url, init);
      const txt = await res.text();
      const hdrs = new Headers(res.headers);
      if (!hdrs.has("x-station-now-ms")) hdrs.set("x-station-now-ms", String(Date.now()));
      return new Response(txt, { status: res.status, headers: hdrs });
    });

    vi.useFakeTimers({ toFake: ["Date"] });
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => Date.now());
    try {
      vi.setSystemTime(lastBarMs + 5_000);
      const { v, host } = mount();
      // C1: static quote before show() uses the chart's active source and monotonically initializes per-feed cache.
      v.setStaticQuote?.({ symbol: "ABCD", last: 10, trade_time: lastBarMs + 4_000 });
      await v.show("ABCD");
      await settle();

      v.setOverrides({ axis: { sessionHours: "extended" } });
      await settle();
      const recBtn = [...host.querySelectorAll("button")].find((b) => b.textContent === "Record") as HTMLButtonElement;
      recBtn.click();
      expect(recBtn.textContent).toBe("Stop recording");

      // C2: switching extended -> overnight stops active REC immediately without needing another quote.
      v.setOverrides({ axis: { sessionHours: "overnight" } });
      await vi.waitFor(() => expect(replayPosts).toHaveLength(1));
      expect(recBtn.textContent).toBe("Record");

      // Stale static quote (same feed or older <= lastBarMs + 4_000) after show must NOT record on second REC.
      recBtn.click();
      v.setStaticQuote?.({ symbol: "ABCD", last: 11, trade_time: lastBarMs + 3_000 });
      v.setStaticQuote?.({ symbol: "ABCD", source: v.source(), last: 12, trade_time: lastBarMs + 4_000 });
      recBtn.click();
      await vi.waitFor(() => expect(replayPosts).toHaveLength(2));
      expect(replayPosts[1].ticks).toEqual([]);

      // C1: valid non-future pre-REC quote at 302_000 deduplicates <= 302_000 after show(), while accepting newer 306_000 on REC #3.
      vi.setSystemTime(lastBarMs + 302_000);
      v.setStaticQuote?.({ symbol: "ABCD", source: v.source(), last: 10.2, trade_time: lastBarMs + 302_000 });
      v.setStaticQuote?.({ symbol: "ABCD", source: v.source(), last: 9.5, trade_time: lastBarMs + 250_000 });
      v.setStaticQuote?.({ symbol: "ABCD", source: "moomoo", last: 15.0, trade_time: lastBarMs + 999_000 });
      vi.setSystemTime(lastBarMs + 303_000);
      recBtn.click();
      vi.setSystemTime(lastBarMs + 306_000);
      v.setStaticQuote?.({ symbol: "ABCD", last: 10.5, trade_time: lastBarMs + 180_000 });
      v.setStaticQuote?.({ symbol: "ABCD", source: "moomoo", last: 10.8, trade_time: lastBarMs + 305_000 });
      v.setStaticQuote?.({ symbol: "ABCD", last: 10.9, trade_time: lastBarMs + 301_000 });
      v.setStaticQuote?.({ symbol: "ABCD", last: 11.1, trade_time: lastBarMs + 306_000 });
      recBtn.click();
      await vi.waitFor(() => expect(replayPosts).toHaveLength(3));
      expect(replayPosts[2].ticks).toEqual([{ at: new Date(lastBarMs + 306_000).toISOString(), price: 11.1 }]);
      v.dispose();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
    }
  });

  it("M1: cached 5-minute-old read_at_utc & browser sharedRead reuse never pull REC/STOP backward or accept ahead-of-clock ticks", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z"); // 10:05:00 NY
    const staleReadAt = new Date(tBase - 5 * 60_000).toISOString(); // 10:00:00 NY (5m old cached bars!)
    let monoMs = 10_000;
    let curServerMs = tBase;
    const dayBars = aYear().map((b: any) => ({ ...b }));
    dayBars[dayBars.length - 1] = { time: "2026-12-04", utc: Date.parse("2026-12-04T05:00:00Z") / 1000, open: 20, high: 22, low: 19, close: 21, volume: 1000 };
    const intraBars = twoDays("1m");
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["Date"] });
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
    try {
      vi.setSystemTime(tBase);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 91 });
        }
        if (url.startsWith("/api/market/bars")) {
          const isIntraReq = url.includes("size=1m");
          return new Response(
            JSON.stringify({
              bars: isIntraReq ? intraBars : dayBars,
              source: "ibkr",
              read_at_utc: staleReadAt,
            }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(curServerMs) } },
          );
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        return Response.json({ levels: null });
      });

      const v1 = openChart();
      const host1 = document.createElement("div");
      host1.append(v1.menus, v1.el);
      document.body.append(host1);
      await v1.show("M1CACHE");
      await settle();

      // Advance both device and monotonic clock cleanly: REC at 10:05:05, STOP at 10:05:35.
      monoMs += 5_000;
      vi.setSystemTime(tBase + 5_000);
      const rec1 = [...host1.querySelectorAll("button")].find((b) => b.textContent === "Record") as HTMLButtonElement;
      rec1.click();

      // Ahead-of-clock quote (10:06:00) and stale delayed pre-REC quote (10:02:00) must be ignored without changing OHLC or ended_at!
      v1.setStaticQuote?.({ symbol: "M1CACHE", last: 99, trade_time: tBase - 3 * 60_000 });
      v1.setStaticQuote?.({ symbol: "M1CACHE", last: 88, trade_time: tBase + 60_000 });

      monoMs += 30_000;
      vi.setSystemTime(tBase + 35_000);
      rec1.click(); // STOP at 10:05:35
      await vi.waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0].ticks).toEqual([]);
      expect(posts[0].bars.at(-1).baseline.at).toBe("2026-12-04T15:05:05.000Z");
      expect(posts[0].ended_at).toBe("2026-12-04T15:05:35.000Z");

      // Second chart mounts 30s later hitting sharedRead browser cache (`tBase + 35s`): must NOT reset clock back to `tBase`!
      const v2 = openChart();
      const host2 = document.createElement("div");
      host2.append(v2.menus, v2.el);
      document.body.append(host2);
      await v2.show("M1CACHE");
      await settle();
      monoMs += 5_000;
      vi.setSystemTime(tBase + 40_000);
      const rec2 = [...host2.querySelectorAll("button")].find((b) => b.textContent === "Record") as HTMLButtonElement;
      rec2.click();
      monoMs += 10_000;
      vi.setSystemTime(tBase + 50_000);
      rec2.click();
      await vi.waitFor(() => expect(posts).toHaveLength(2));
      expect(posts[1].ended_at).toBe("2026-12-04T15:05:50.000Z");

      v1.dispose();
      v2.dispose();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
    }
  });

  it("Blocker 1: Schwab polling ahead-of-clock quote (future bar & same-bar future time) never leaks into next REC baseline or quote cache", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z"); // 10:05:00 NY
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBar = { time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    for (const badAt of [Date.parse("2026-12-04T15:06:00.000Z"), Date.parse("2026-12-04T15:05:30.000Z")]) {
      let curServerMs = tBase;
      let monoMs = 10_000;
      let curQuote = { symbol: "SPY", last: 21, regular_last: 21, trade_time: tBase, phase: "regular", session: daySess };
      const posts: any[] = [];
      opensOn = { range: "1D", size: "1m" };
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
      try {
        vi.setSystemTime(tBase);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 92 }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/market/bars")) {
            return new Response(JSON.stringify({ bars: [{ ...baseBar }], source: "schwab", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/schwab/quote")) {
            return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show("SPY");
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        // 15:05:05 REC #1 -> 15:05:06 delivers bad quote (price 88 at badAt) -> 15:05:08 STOP #1
        curServerMs = tBase + 5_000;
        monoMs += 5_000;
        vi.setSystemTime(curServerMs);
        recBtn().click();
        curQuote = { symbol: "SPY", last: 88, regular_last: 88, trade_time: badAt, phase: "regular", session: daySess };
        curServerMs = tBase + 6_000;
        monoMs += 1_000;
        await vi.advanceTimersByTimeAsync(1_000);
        curQuote = { symbol: "SPY", last: 21, regular_last: 21, trade_time: tBase, phase: "regular", session: daySess };
        curServerMs = tBase + 8_000;
        monoMs += 2_000;
        await vi.advanceTimersByTimeAsync(2_000);
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(posts[0].ticks).toEqual([]);
        expect(posts[0].bars).toHaveLength(1);
        expect(posts[0].ended_at).toBe("2026-12-04T15:05:08.000Z");

        // 15:05:10 REC #2 -> 15:05:12 valid quote (price 23 at 15:05:12) -> 15:05:15 STOP #2
        curServerMs = tBase + 10_000;
        monoMs += 2_000;
        await vi.advanceTimersByTimeAsync(2_000);
        recBtn().click();
        curServerMs = tBase + 11_000;
        monoMs += 1_000;
        await vi.advanceTimersByTimeAsync(1_000);
        curQuote = { symbol: "SPY", last: 23, regular_last: 23, trade_time: tBase + 12_000, phase: "regular", session: daySess };
        curServerMs = tBase + 12_000;
        monoMs += 1_000;
        await vi.advanceTimersByTimeAsync(1_000);
        curServerMs = tBase + 15_000;
        monoMs += 3_000;
        await vi.advanceTimersByTimeAsync(3_000);
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 2; i++) await Promise.resolve();
        expect(posts).toHaveLength(2);
        expect(posts[1].bars).toHaveLength(1);
        expect(posts[1].bars[0].baseline).toMatchObject({ high: 22, close: 21 });
        expect(posts[1].ticks).toEqual([{ at: "2026-12-04T15:05:12.000Z", price: 23 }]);
        expect(posts[1].ended_at).toBe("2026-12-04T15:05:15.000Z");
        v.dispose();
        host.remove();
        localStorage.clear();
        opensOn = DAYS;
      } finally {
        monoSpy.mockRestore();
        vi.useRealTimers();
      }
    }
  });

  it("Blocker 3 & restatus ext sync: guards rollback across REC #2, handles sleep and forward jumps, and stops REC when status drops ext despite override", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    let curServerMs: number | null = tBase;
    let monoMs = 10_000;
    let statusExt = true;
    const dayBars = aYear().map((b: any) => ({ ...b }));
    dayBars[dayBars.length - 1] = { time: "2026-12-04", utc: Date.parse("2026-12-04T05:00:00Z") / 1000, open: 20, high: 22, low: 19, close: 21, volume: 1000 };
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
    try {
      vi.setSystemTime(tBase);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 93 });
        }
        if (url === "/api/schwab/chart") {
          if (curServerMs === null) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          return new Response(
            JSON.stringify({ signed_in: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: statusExt, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(curServerMs) } },
          );
        }
        const hdrs: Record<string, string> =
          curServerMs === null
            ? { "content-type": "application/json" }
            : { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
        if (url.startsWith("/api/market/bars")) {
          return new Response(JSON.stringify({ bars: dayBars, source: "ibkr", session: daySess }), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
        return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
      });

      const v = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: true, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      await v.show("RBSPY");
      await vi.advanceTimersByTimeAsync(100);
      const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

      // 1. -60s rollback with offline station (/api/schwab/chart 500): REC #1 (+5..+17) and REC #2 (+20..+30) stay anchored forward!
      monoMs = 15_000;
      vi.setSystemTime(tBase + 5_000);
      recBtn().click();
      curServerMs = null; // offline during rollback
      monoMs = 25_000;
      vi.setSystemTime(tBase + 15_000 - 60_000);
      monoMs = 27_000;
      vi.setSystemTime(tBase + 17_000 - 60_000);
      recBtn().click();
      for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
      expect(posts).toHaveLength(1);
      expect(posts[0].ended_at).toBe("2026-12-04T15:05:17.000Z");

      monoMs = 30_000;
      vi.setSystemTime(tBase + 20_000 - 60_000);
      recBtn().click();
      monoMs = 35_000;
      vi.setSystemTime(tBase + 25_000 - 60_000);
      v.setStaticQuote?.({ symbol: "RBSPY", last: 22.5, trade_time: tBase + 25_000 });
      monoMs = 40_000;
      vi.setSystemTime(tBase + 30_000 - 60_000);
      recBtn().click();
      for (let i = 0; i < 40 && posts.length < 2; i++) await Promise.resolve();
      expect(posts).toHaveLength(2);
      expect(posts[1].bars.at(-1).baseline.at).toBe("2026-12-04T15:05:20.000Z");
      expect(posts[1].ticks).toEqual([{ at: "2026-12-04T15:05:25.000Z", price: 22.5 }]);
      expect(posts[1].ended_at).toBe("2026-12-04T15:05:30.000Z");

      // 2. +30s sleep gap (mono paused at 45_000 while server & Date advance +30s) on active STOP AND before new REC.
      curServerMs = tBase + 35_000;
      monoMs = 45_000;
      vi.setSystemTime(curServerMs);
      v.dispose();
      // Remount clean IBKR chart synced at 15:05:35, test active STOP across sleep and pre-REC sleep.
      const vSleep = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: true, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const hostSleep = document.createElement("div");
      hostSleep.append(vSleep.menus, vSleep.el);
      document.body.append(hostSleep);
      await vSleep.show("SLPSPY");
      await vi.advanceTimersByTimeAsync(100);
      const recSleep = () => [...hostSleep.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
      recSleep().click(); // REC at 15:05:35 (mono = 45_000)
      curServerMs = tBase + 65_000;
      vi.setSystemTime(tBase + 65_000); // sleep 30s with mono STILL 45_000!
      recSleep().click(); // STOP reconciles via syncClock -> 15:06:05
      for (let i = 0; i < 40 && posts.length < 3; i++) await Promise.resolve();
      expect(posts).toHaveLength(3);
      expect(posts[2].ended_at).toBe("2026-12-04T15:06:05.000Z");

      // Sleep another 30s BEFORE REC -> baseline/start reconcile to 15:06:35.
      curServerMs = tBase + 95_000;
      vi.setSystemTime(tBase + 95_000); // mono STILL 45_000
      recSleep().click();
      await vi.advanceTimersByTimeAsync(50);
      curServerMs = tBase + 100_000;
      monoMs = 50_000;
      vi.setSystemTime(tBase + 100_000);
      vSleep.setStaticQuote?.({ symbol: "SLPSPY", last: 24, trade_time: tBase + 97_000 });
      recSleep().click();
      for (let i = 0; i < 40 && posts.length < 4; i++) await Promise.resolve();
      expect(posts).toHaveLength(4);
      expect(posts[3].bars.at(-1).baseline.at).toBe("2026-12-04T15:06:35.000Z");
      expect(posts[3].ticks).toEqual([{ at: "2026-12-04T15:06:37.000Z", price: 24 }]);
      expect(posts[3].ended_at).toBe("2026-12-04T15:06:40.000Z");

      // 3. Large +5m forward device jump while true station time only moves +5s: reject ahead-of-true-clock quote, keep exact STOP.
      curServerMs = tBase + 105_000;
      monoMs = 55_000;
      vi.setSystemTime(tBase + 105_000 + 300_000); // +5m OS clock jump!
      recSleep().click();
      await vi.advanceTimersByTimeAsync(50);
      vSleep.setStaticQuote?.({ symbol: "SLPSPY", last: 99, trade_time: tBase + 105_000 + 250_000 }); // ahead of true 15:06:45!
      curServerMs = tBase + 110_000;
      monoMs = 60_000;
      vi.setSystemTime(tBase + 110_000 + 300_000);
      vSleep.setStaticQuote?.({ symbol: "SLPSPY", last: 25, trade_time: tBase + 108_000 });
      recSleep().click();
      for (let i = 0; i < 40 && posts.length < 5; i++) await Promise.resolve();
      expect(posts).toHaveLength(5);
      expect(posts[4].ticks).toEqual([{ at: "2026-12-04T15:06:48.000Z", price: 25 }]);
      expect(posts[4].ended_at).toBe("2026-12-04T15:06:50.000Z");

      // 4. restatus ext=false with explicit axis.sessionHours="extended" override stops active REC immediately on status refresh.
      vSleep.setOverrides({ axis: { sessionHours: "extended" } });
      await vi.advanceTimersByTimeAsync(50);
      recSleep().click();
      expect(recSleep().textContent).toBe("Stop recording");
      statusExt = false;
      curServerMs += 60_000;
      monoMs += 60_000;
      await vi.advanceTimersByTimeAsync(60_000); // STATUS_MS fires restatus()
      for (let i = 0; i < 40 && posts.length < 6; i++) await Promise.resolve();
      expect(posts).toHaveLength(6);
      expect(recSleep().textContent).toBe("Record");

      vSleep.dispose();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
    }
  });

  it("M1-R5: tick() refreshes captureIntra for IBKR SAVE/REC and Schwab volume backfill without leaking ahead-of-clock applyQuote", async () => {
    const t05 = Date.parse("2026-12-04T15:05:00.000Z"); // 10:05 NY
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const bar05 = { time: Date.UTC(2026, 11, 4, 10, 5) / 1000, utc: t05 / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const bar06 = { time: Date.UTC(2026, 11, 4, 10, 6) / 1000, utc: (t05 + 60_000) / 1000, open: 21, high: 22.5, low: 20.5, close: 22, volume: 200 };

    // Part A: IBKR 1m chart adds bar06 via 60s tick() -> both SAVE and REC include 15:06 bar.
    opensOn = { range: "1D", size: "1m" };
    let curServerMs = t05 + 30_000;
    let monoMs = 10_000;
    let ibkrBars = [{ ...bar05 }];
    const ibkrPosts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
    try {
      vi.setSystemTime(curServerMs);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        const hdrs = { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
        if (url === "/api/replays" && init?.method === "POST") {
          ibkrPosts.push(JSON.parse(String(init.body)));
          return new Response(JSON.stringify({ id: 94 }), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/market/bars")) {
          return new Response(JSON.stringify({ bars: ibkrBars, source: "ibkr", read_at_utc: new Date(curServerMs).toISOString(), session: daySess }), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
        return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
      });
      const v = openChart();
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      await v.show("TICKIBKR");
      for (let i = 0; i < 20; i++) await Promise.resolve();
      const btn = (txt: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === txt) as HTMLButtonElement;

      btn("Save").click();
      for (let i = 0; i < 40 && ibkrPosts.length < 1; i++) await Promise.resolve();
      expect(ibkrPosts).toHaveLength(1);
      expect(ibkrPosts[0].bars).toHaveLength(1);
      expect(ibkrPosts[0].ended_at).toBe("2026-12-04T15:05:30.000Z");

      // Advance 60s -> tick() merges bar06 into intra AND captureIntra.
      ibkrBars = [{ ...bar05 }, { ...bar06 }];
      curServerMs += 60_000;
      monoMs += 60_000;
      await vi.advanceTimersByTimeAsync(60_000);

      btn("Save").click();
      for (let i = 0; i < 40 && ibkrPosts.length < 2; i++) await Promise.resolve();
      expect(ibkrPosts).toHaveLength(2);
      expect(ibkrPosts[1].bars.map((b: any) => b.time)).toEqual(["2026-12-04T15:05:00.000Z", "2026-12-04T15:06:00.000Z"]);
      expect(ibkrPosts[1].bars[1].volume).toBe(200);
      expect(ibkrPosts[1].ended_at).toBe("2026-12-04T15:06:30.000Z");

      btn("Record").click();
      curServerMs += 5_000;
      monoMs += 5_000;
      await vi.advanceTimersByTimeAsync(5_000);
      btn("Stop recording").click();
      for (let i = 0; i < 40 && ibkrPosts.length < 3; i++) await Promise.resolve();
      expect(ibkrPosts).toHaveLength(3);
      expect(ibkrPosts[2].bars).toHaveLength(2);
      expect(ibkrPosts[2].bars[1].baseline.at).toBe("2026-12-04T15:06:30.000Z");
      v.dispose();
      host.remove();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }

    // Part B: Schwab 1m quote-built 15:06 bar (volume 0) + ahead-of-clock 15:07 poll, then tick() backfills 15:06 volume=500 -> SAVE stays clean.
    opensOn = { range: "1D", size: "1m" };
    curServerMs = t05 + 65_000; // 15:06:05
    monoMs = 20_000;
    let schwabBars = [{ ...bar05 }];
    let pollIdx = 0;
    const schwabPosts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
    try {
      vi.setSystemTime(curServerMs);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        const hdrs = { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
        if (url === "/api/replays" && init?.method === "POST") {
          schwabPosts.push(JSON.parse(String(init.body)));
          return new Response(JSON.stringify({ id: 95 }), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/market/bars")) {
          return new Response(JSON.stringify({ bars: schwabBars, source: "schwab", session: daySess }), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/schwab/quote")) {
          pollIdx++;
          const q =
            pollIdx === 1
              ? { symbol: "SCHTICK", last: 21.1, regular_last: 21.1, trade_time: t05 + 65_000, phase: "regular", session: daySess }
              : pollIdx === 2
                ? { symbol: "SCHTICK", last: 99, regular_last: 99, trade_time: t05 + 120_000, phase: "regular", session: daySess }
                : { symbol: "SCHTICK", last: 21.2, regular_last: 21.2, trade_time: t05 + 65_000, phase: "regular", session: daySess };
          return new Response(JSON.stringify(q), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
        return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
      });
      const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      await v.show("SCHTICK");
      await vi.advanceTimersByTimeAsync(100);
      // 15:06:06 poll #2 delivers ahead-of-clock 15:07 @ 99 -> must stay out of captureIntra.
      curServerMs += 1_000;
      monoMs += 1_000;
      await vi.advanceTimersByTimeAsync(1_000);
      // Advance 60s -> tick() backfills 15:06 official volume 500 without pulling in display 15:07 @ 99.
      schwabBars = [{ ...bar05 }, { ...bar06, volume: 500, high: 21.5, close: 21.2 }];
      curServerMs += 60_000;
      monoMs += 60_000;
      await vi.advanceTimersByTimeAsync(60_000);
      ([...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement).click();
      await vi.waitFor(() => expect(schwabPosts).toHaveLength(1));
      expect(schwabPosts[0].bars.map((b: any) => b.time)).toEqual(["2026-12-04T15:05:00.000Z", "2026-12-04T15:06:00.000Z"]);
      expect(schwabPosts[0].bars[1]).toMatchObject({ high: 21.5, close: 21.2, volume: 500 });
      v.dispose();
      host.remove();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Codex Finding 1: delayed restatus response never pulls freshAnchor backward into an already-recorded trade (no price lookahead)", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const bar05 = { time: Date.UTC(2026, 11, 4, 10, 5) / 1000, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    opensOn = { range: "1D", size: "1m" };
    let curServerMs = tBase - 59_000; // 15:04:01 so 60s STATUS_MS fires at 15:05:01
    let monoMs = 10_000;
    let curQuote = { symbol: "SPY", last: 21, regular_last: 21, trade_time: tBase, phase: "regular", session: daySess };
    let releaseDelayedStatus!: (r: Response) => void;
    let holdNextStatus = false;
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
    let v: ReturnType<typeof chartView> | null = null;
    let host: HTMLDivElement | null = null;
    try {
      vi.setSystemTime(curServerMs);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        const hdrs = { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return new Response(JSON.stringify({ id: 96 }), { status: 200, headers: hdrs });
        }
        if (url === "/api/schwab/chart") {
          if (holdNextStatus) {
            holdNextStatus = false;
            return await new Promise<Response>((res) => (releaseDelayedStatus = res));
          }
          return new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "schwab", session: daySess }), { status: 200, headers: hdrs });
        if (url.startsWith("/api/schwab/quote")) return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
        if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
        return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
      });

      v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      await v.show("SPY");
      for (let i = 0; i < 40; i++) await Promise.resolve();
      const recBtn = () => [...host!.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

      // 15:05:01 STATUS_MS triggers restatus() and fetch stalls before resolving with 15:05:01 header!
      holdNextStatus = true;
      curServerMs = tBase + 1_000;
      monoMs += 60_000;
      await vi.advanceTimersByTimeAsync(60_000);
      for (let i = 0; i < 40 && typeof releaseDelayedStatus !== "function"; i++) await Promise.resolve();
      expect(typeof releaseDelayedStatus).toBe("function");

      // 15:05:05 REC #1 -> 15:05:06 trade 31 @ 15:05:06 -> 15:05:08 STOP #1
      curServerMs = tBase + 5_000;
      monoMs += 4_000;
      await vi.advanceTimersByTimeAsync(4_000);
      recBtn().click();
      curQuote = { symbol: "SPY", last: 31, regular_last: 31, trade_time: tBase + 6_000, phase: "regular", session: daySess };
      curServerMs = tBase + 6_000;
      monoMs += 1_000;
      await vi.advanceTimersByTimeAsync(1_000);
      curQuote = { symbol: "SPY", last: 21, regular_last: 21, trade_time: tBase + 6_000, phase: "regular", session: daySess };
      curServerMs = tBase + 8_000;
      monoMs += 2_000;
      await vi.advanceTimersByTimeAsync(2_000);
      recBtn().click();
      for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
      expect(posts).toHaveLength(1);

      // 15:05:09 delayed status arrives with 15:05:01 header -> must NOT regress freshAnchor!
      curServerMs = tBase + 9_000;
      monoMs += 1_000;
      await vi.advanceTimersByTimeAsync(1_000);
      releaseDelayedStatus(
        new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 1_000) },
        }),
      );
      await Promise.resolve();

      // 15:05:10 REC #2 -> 15:05:12 trade 23 @ 15:05:12 -> 15:05:15 STOP #2
      curServerMs = tBase + 10_000;
      monoMs += 1_000;
      await vi.advanceTimersByTimeAsync(1_000);
      recBtn().click();
      curQuote = { symbol: "SPY", last: 23, regular_last: 23, trade_time: tBase + 12_000, phase: "regular", session: daySess };
      curServerMs = tBase + 12_000;
      monoMs += 2_000;
      await vi.advanceTimersByTimeAsync(2_000);
      curServerMs = tBase + 15_000;
      monoMs += 3_000;
      await vi.advanceTimersByTimeAsync(3_000);
      recBtn().click();
      for (let i = 0; i < 40 && posts.length < 2; i++) await Promise.resolve();
      expect(posts).toHaveLength(2);
      expect(posts[1].bars[0].baseline.at).toBe("2026-12-04T15:05:10.000Z");
      expect(posts[1].ticks).toEqual([{ at: "2026-12-04T15:05:12.000Z", price: 23 }]);
      expect(posts[1].ended_at).toBe("2026-12-04T15:05:15.000Z");
      const tl = buildTimeline(posts[1].bars, posts[1].ticks, posts[1].bar_size, Date.parse(posts[1].ended_at));
      expect(tl).not.toContain(Date.parse("2026-12-04T15:05:02.000Z"));
      const detail = {
        ...posts[1],
        id: 96,
        title: "",
        trade_id: null,
        stream_safe: false,
        grade: "",
        tags: [],
        capture_mode: "live" as const,
        executions: [],
        notes: [],
        drawings: [],
        news: [],
      };
      expect(stateAt(detail, tl[0]).visibleBars[0].time).toBe("2026-12-04T15:05:00.000Z");
    } finally {
      v?.dispose();
      host?.remove();
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Codex Finding 2 & 3 & provisional static quotes: reconciles post-sleep quotes/failures, Moomoo live, dispose() end, and fast-device static quotes", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const bar05 = { time: Date.UTC(2026, 11, 4, 10, 5) / 1000, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };

    // 2a & 2b: Post-sleep Schwab REC (held clock GET) reconciles against racing quote header (both 15:05:25 rejected & 15:05:36 accepted).
    for (const [raceAt, racePx, keepRace] of [
      [tBase + 25_000, 89, false],
      [tBase + 36_000, 24, true],
    ] as const) {
      opensOn = { range: "1D", size: "1m" };
      let curServerMs = tBase;
      let monoMs = 10_000;
      let curQuote: any = { symbol: "SPY", last: 21, regular_last: 21, trade_time: tBase, phase: "regular", session: daySess };
      let holdClock = false;
      let releaseClock!: (r: Response) => void;
      const posts: any[] = [];
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
      try {
        vi.setSystemTime(curServerMs);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 97 }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            if (holdClock) {
              holdClock = false;
              return await new Promise<Response>((res) => (releaseClock = res));
            }
            return new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "schwab", session: daySess }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/schwab/quote")) return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show("SPY");
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        // +5s awake, then 30s sleep (mono paused at 15_000, Date & server advance +30s -> 15:05:35).
        curServerMs = tBase + 5_000;
        monoMs = 15_000;
        await vi.advanceTimersByTimeAsync(5_000);
        curServerMs = tBase + 35_000;
        vi.setSystemTime(curServerMs);
        holdClock = true;
        releaseClock = undefined as any;
        recBtn().click();
        for (let i = 0; i < 40 && typeof releaseClock !== "function"; i++) await Promise.resolve();
        expect(typeof releaseClock).toBe("function");

        // 15:05:36 racing quote poll (x-station-now-ms: 15:05:36) arrives BEFORE clock GET releases at 15:05:36.5!
        curQuote = { symbol: "SPY", last: racePx, regular_last: racePx, trade_time: raceAt, phase: "regular", session: daySess };
        curServerMs = tBase + 36_000;
        monoMs = 16_000;
        await vi.advanceTimersByTimeAsync(1_000);

        curServerMs = tBase + 36_500;
        monoMs = 16_500;
        await vi.advanceTimersByTimeAsync(500);
        releaseClock(
          new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 35_000) },
          }),
        );
        await Promise.resolve();

        curQuote = { symbol: "SPY", last: 23, regular_last: 23, trade_time: tBase + 37_000, phase: "regular", session: daySess };
        curServerMs = tBase + 37_000;
        monoMs = 17_000;
        await vi.advanceTimersByTimeAsync(500);

        curServerMs = tBase + 40_000;
        monoMs = 20_000;
        await vi.advanceTimersByTimeAsync(3_000);
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(posts[0].bars[0].baseline.at).toBe("2026-12-04T15:05:35.000Z");
        expect(posts[0].ended_at).toBe("2026-12-04T15:05:40.000Z");
        if (keepRace) {
          expect(posts[0].bars[0].baseline.high).toBe(22);
          expect(posts[0].ticks).toEqual([
            { at: "2026-12-04T15:05:36.000Z", price: 24 },
            { at: "2026-12-04T15:05:37.000Z", price: 23 },
          ]);
        } else {
          expect(posts[0].bars[0].baseline.high).toBe(22);
          expect(posts[0].bars[0].high).toBe(23);
          expect(posts[0].ticks).toEqual([{ at: "2026-12-04T15:05:37.000Z", price: 23 }]);
        }
        v.dispose();
        host.remove();
      } finally {
        monoSpy.mockRestore();
        vi.useRealTimers();
        localStorage.clear();
        opensOn = DAYS;
      }
    }

    // 2c & 3: IBKR daily — failed REC clock GET recovered by STOP clock GET, dual failure fails closed, and dispose() post-sleep matches manual STOP!
    const dayBars = aYear().map((b: any) => ({ ...b }));
    dayBars[dayBars.length - 1] = { time: "2026-12-04", utc: Date.parse("2026-12-04T05:00:00Z") / 1000, open: 20, high: 22, low: 19, close: 21, volume: 1000 };
    {
      let curServerMs = tBase;
      let monoMs = 10_000;
      let clockFail = false;
      const posts: any[] = [];
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
      try {
        vi.setSystemTime(tBase);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 98 }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            if (clockFail) return new Response(JSON.stringify({ error: "clock fail" }), { status: 500 });
            return new Response(JSON.stringify({ signed_in: false, offers: [["1d", "1 Y"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: dayBars, source: "ibkr", session: daySess }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        const v1 = openChart();
        const h1 = document.createElement("div");
        h1.append(v1.menus, v1.el);
        document.body.append(h1);
        await v1.show("C2C");
        await vi.advanceTimersByTimeAsync(100);
        const rec1 = () => [...h1.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        // Fail clock GET at REC (post-sleep 15:05:35), recover at STOP (15:05:40).
        curServerMs = tBase + 5_000;
        monoMs = 15_000;
        await vi.advanceTimersByTimeAsync(5_000);
        curServerMs = tBase + 35_000;
        vi.setSystemTime(curServerMs);
        clockFail = true;
        rec1().click();
        await Promise.resolve();
        clockFail = false;
        curServerMs = tBase + 40_000;
        monoMs = 20_000;
        await vi.advanceTimersByTimeAsync(5_000);
        rec1().click();
        for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(posts[0].bars.at(-1).baseline.at).toBe("2026-12-04T15:05:35.000Z");
        expect(posts[0].ended_at).toBe("2026-12-04T15:05:40.000Z");

        // Dual failure (both REC & STOP fail under sleep disagreement): fails closed without corrupt POST.
        curServerMs = tBase + 70_000;
        vi.setSystemTime(curServerMs);
        clockFail = true;
        rec1().click();
        await Promise.resolve();
        rec1().click();
        await vi.advanceTimersByTimeAsync(50);
        expect(posts).toHaveLength(1);
        expect(h1.textContent).toContain("Clock out of sync");
        clockFail = false;
        v1.dispose();
        h1.remove();

        // Finding 3: dispose() after 30s sleep preserves exact 15:05:37 end identically to manual STOP!
        curServerMs = tBase;
        monoMs = 10_000;
        vi.setSystemTime(curServerMs);
        const vDisp = openChart();
        const hDisp = document.createElement("div");
        hDisp.append(vDisp.menus, vDisp.el);
        document.body.append(hDisp);
        await vDisp.show("DISP");
        await vi.advanceTimersByTimeAsync(100);
        const recDisp = [...hDisp.querySelectorAll("button")].find((b) => b.textContent === "Record") as HTMLButtonElement;
        curServerMs = tBase + 5_000;
        monoMs = 15_000;
        await vi.advanceTimersByTimeAsync(5_000);
        recDisp.click();
        curServerMs = tBase + 35_000;
        vi.setSystemTime(curServerMs);
        curServerMs = tBase + 37_000;
        monoMs = 17_000;
        await vi.advanceTimersByTimeAsync(2_000);
        vDisp.dispose();
        for (let i = 0; i < 40 && posts.length < 2; i++) await Promise.resolve();
        expect(posts).toHaveLength(2);
        expect(posts[1].ended_at).toBe("2026-12-04T15:05:37.000Z");
        hDisp.remove();
      } finally {
        monoSpy.mockRestore();
        vi.useRealTimers();
      }
    }

    // 2d: Moomoo live reply at 15:05:36 during held REC clock GET + provisional staticQuote with 5m-fast device before show().
    {
      opensOn = { range: "1D", size: "1m" };
      const startDev = tBase + 300_000; // 5m fast OS clock BEFORE show()
      let sleepOffsetMs = 0;
      const monoNow = () => 10_000 + (Date.now() - startDev) - sleepOffsetMs;
      const trueSrv = () => tBase + (Date.now() - startDev);
      let holdClock = false;
      let releaseClock!: (r: Response) => void;
      let mmTradeAt = tBase;
      let mmLast = 21;
      const posts: any[] = [];
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
      let v: ReturnType<typeof chartView> | null = null;
      let host: HTMLDivElement | null = null;
      try {
        vi.setSystemTime(startDev);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(trueSrv()) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 99 }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            if (holdClock) {
              holdClock = false;
              return await new Promise<Response>((res) => (releaseClock = res));
            }
            return new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/moomoo/status")) return new Response(JSON.stringify({ key: { present: true }, offers: [{ size: "1m", span: "1 D" }] }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/moomoo/quota")) return new Response(JSON.stringify({ history: { used: 1, available: 99 } }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/moomoo/live")) return new Response(JSON.stringify({ quote: { last: mmLast, data_time_ms: mmTradeAt } }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "moomoo", session: daySess }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        // Provisional future static quote under 5m-fast device before show() must be evicted once show() anchors!
        v.setStaticQuote?.({ symbol: "MM", source: "moomoo", last: 99, trade_time: tBase + 30_000 });
        await v.show("MM");
        await vi.advanceTimersByTimeAsync(100);
        pickIn(host, "source", "Moomoo");
        await vi.advanceTimersByTimeAsync(100);
        expect(v.source()).toBe("moomoo");
        const recBtn = () => [...host!.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        // Verify provisional 15:05:30 static quote was evicted on anchor: REC 15:05:10 accepts valid 15:05:12 static quote!
        await vi.advanceTimersByTimeAsync(9_800); // trueSrv = tBase + 10_000
        recBtn().click();
        await vi.advanceTimersByTimeAsync(2_000); // trueSrv = tBase + 12_000
        v.setStaticQuote?.({ symbol: "MM", source: "moomoo", last: 25, trade_time: tBase + 12_000 });
        await vi.advanceTimersByTimeAsync(3_000); // trueSrv = tBase + 15_000
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(posts[0].ticks).toEqual([{ at: "2026-12-04T15:05:12.000Z", price: 25 }]);

        // Now test Moomoo live sleep race (2d): 30s sleep from 15:05:15 -> 15:05:45 REC -> 15:05:46 Moomoo live @ 24!
        sleepOffsetMs += 30_000;
        vi.setSystemTime(Date.now() + 30_000); // trueSrv = tBase + 45_000 (mono frozen)
        holdClock = true;
        releaseClock = undefined as any;
        recBtn().click();
        for (let i = 0; i < 40 && typeof releaseClock !== "function"; i++) await Promise.resolve();
        expect(typeof releaseClock).toBe("function");

        mmTradeAt = tBase + 46_000;
        mmLast = 24;
        await vi.advanceTimersByTimeAsync(1_000); // trueSrv = tBase + 46_000 (mono +1s)
        releaseClock(
          new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 45_000) },
          }),
        );
        await Promise.resolve();
        await vi.advanceTimersByTimeAsync(4_000); // trueSrv = tBase + 50_000
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 2; i++) await Promise.resolve();
        expect(posts).toHaveLength(2);
        expect(posts[1].bars[0].baseline.at).toBe("2026-12-04T15:05:45.000Z");
        expect(posts[1].ticks).toEqual([{ at: "2026-12-04T15:05:46.000Z", price: 24 }]);
        expect(posts[1].ended_at).toBe("2026-12-04T15:05:50.000Z");
      } finally {
        v?.dispose();
        host?.remove();
        monoSpy.mockRestore();
        vi.useRealTimers();
        localStorage.clear();
        opensOn = DAYS;
      }
    }
  });

  it("Round-7 (Codex Finding 1 + Gemini M1-R6): sleep-crossing restatus/bars/poll/syncClock replies never erase sleep disagreement or inject pre-REC trades", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const bar05 = { time: Date.UTC(2026, 11, 4, 10, 5) / 1000, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };

    // Part A: Pre-sleep restatus (+5.000) resolves after 30s sleep at +35.600 (600ms low-RTT offset) -> must NOT clear clockBehindPossible!
    {
      opensOn = { range: "1D", size: "1m" };
      let curServerMs = tBase - 55_000;
      const baseDate = curServerMs;
      let devShiftMs = 0;
      const monoNow = () => 10_000 + (Date.now() - baseDate) - devShiftMs;
      const jumpClock = (nextDateMs: number, monoDeltaMs: number) => {
        const prevMono = monoNow();
        vi.setSystemTime(nextDateMs);
        devShiftMs = (nextDateMs - baseDate) - (prevMono + monoDeltaMs - 10_000);
      };
      let holdStatus = false;
      let releaseStatus!: (r: Response) => void;
      let holdQuote = false;
      const quoteReleases: Array<(r: Response) => void> = [];
      let curQuote: any = { symbol: "SPY", last: 21, regular_last: 21, trade_time: tBase, phase: "regular", session: daySess };
      let statusGets = 0;
      const posts: any[] = [];
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
      let v: ReturnType<typeof chartView> | null = null;
      let host: HTMLDivElement | null = null;
      try {
        vi.setSystemTime(curServerMs);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(Date.now()) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 201 }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            statusGets++;
            if (holdStatus) {
              holdStatus = false;
              return await new Promise<Response>((res) => (releaseStatus = res));
            }
            return new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "schwab", read_at_utc: new Date(Date.now()).toISOString(), session: daySess }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/schwab/quote")) {
            if (holdQuote) {
              return await new Promise<Response>((res) => quoteReleases.push(res));
            }
            return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show("SPY");
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host!.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        // Run awake up to +5s where STATUS_MS fires restatus() and stalls; also gate next quote polls until +37.
        curServerMs = tBase + 4_000;
        await vi.advanceTimersByTimeAsync(58_900);
        holdStatus = true;
        curServerMs = tBase + 5_000;
        await vi.advanceTimersByTimeAsync(1_000);
        for (let i = 0; i < 20 && typeof releaseStatus !== "function"; i++) await Promise.resolve();
        expect(typeof releaseStatus).toBe("function");
        holdQuote = true;

        // 30s sleep -> wake at +35.600 (+600ms mono), release stale +5.000 restatus.
        curServerMs = tBase + 35_600;
        jumpClock(curServerMs, 600);
        releaseStatus(
          new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 5_000) },
          }),
        );
        for (let i = 0; i < 10; i++) await Promise.resolve();

        // Click REC at +36.200 -> syncClock() MUST fire (sleep disagreement was preserved!).
        curServerMs = tBase + 36_200;
        jumpClock(curServerMs, 600);
        const statusBeforeRec = statusGets;
        recBtn().click();
        for (let i = 0; i < 20 && statusGets < statusBeforeRec + 1; i++) await Promise.resolve();
        expect(statusGets).toBe(statusBeforeRec + 1);

        // Release held +37 poll carrying pre-REC +25 @ 89, then +38 @ 23, STOP +40.
        holdQuote = false;
        curServerMs = tBase + 37_000;
        jumpClock(curServerMs, 800);
        curQuote = { symbol: "SPY", last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess };
        const rq = quoteReleases.shift();
        rq?.(new Response(JSON.stringify(curQuote), { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(Date.now()) } }));
        for (let i = 0; i < 20; i++) await Promise.resolve();

        curQuote = { symbol: "SPY", last: 23, regular_last: 23, trade_time: tBase + 38_000, phase: "regular", session: daySess };
        curServerMs = tBase + 38_000;
        await vi.advanceTimersByTimeAsync(1_000);

        curServerMs = tBase + 40_000;
        await vi.advanceTimersByTimeAsync(2_000);
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);

        expect(posts[0].bars[0].baseline.at).toBe("2026-12-04T15:05:36.200Z");
        expect(posts[0].ticks).toEqual([{ at: "2026-12-04T15:05:38.000Z", price: 23 }]);
        expect(posts[0].bars[0].high).toBe(23);
        expect(posts[0].ended_at).toBe("2026-12-04T15:05:40.000Z");
        const tl = buildTimeline(posts[0].bars, posts[0].ticks, posts[0].bar_size, Date.parse(posts[0].ended_at));
        expect(tl).toEqual([tBase + 36_200, tBase + 38_000, tBase + 40_000]);
        const detail = { ...posts[0], id: 201, title: "", trade_id: null, stream_safe: false, grade: "", tags: [], capture_mode: "live" as const, executions: [], notes: [], drawings: [], news: [] };
        expect(tl.map((at) => stateAt(detail, at).visibleBars[0].high)).toEqual([22, 23, 23]);
      } finally {
        v?.dispose();
        host?.remove();
        monoSpy.mockRestore();
        vi.useRealTimers();
        localStorage.clear();
        opensOn = DAYS;
      }
    }

    // Part B (Gemini M1-R6 0ms ordinary branch): IBKR 1m pre-sleep restatus (+5.050) resolves at +35.050 -> REC +35.100..+40.000 not shifted 30s back!
    {
      opensOn = { range: "1D", size: "1m" };
      let curServerMs = tBase - 55_000;
      const baseDate = curServerMs;
      let devShiftMs = 0;
      const monoNow = () => 10_000 + (Date.now() - baseDate) - devShiftMs;
      const jumpClock = (nextDateMs: number, monoDeltaMs: number) => {
        const prevMono = monoNow();
        vi.setSystemTime(nextDateMs);
        devShiftMs = (nextDateMs - baseDate) - (prevMono + monoDeltaMs - 10_000);
      };
      let holdStatus = false;
      let releaseStatus!: (r: Response) => void;
      const posts: any[] = [];
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
      let v: ReturnType<typeof chartView> | null = null;
      let host: HTMLDivElement | null = null;
      try {
        vi.setSystemTime(curServerMs);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(Date.now()) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 202 }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            if (holdStatus) {
              holdStatus = false;
              return await new Promise<Response>((res) => (releaseStatus = res));
            }
            return new Response(JSON.stringify({ signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "ibkr", read_at_utc: new Date(Date.now()).toISOString(), session: daySess }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        v = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show("IBKR6");
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host!.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        curServerMs = tBase + 4_000;
        await vi.advanceTimersByTimeAsync(58_900);
        holdStatus = true;
        curServerMs = tBase + 5_000;
        await vi.advanceTimersByTimeAsync(1_000);
        for (let i = 0; i < 20 && typeof releaseStatus !== "function"; i++) await Promise.resolve();
        expect(typeof releaseStatus).toBe("function");

        curServerMs = tBase + 35_050;
        jumpClock(curServerMs, 50);
        releaseStatus(
          new Response(JSON.stringify({ signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 5_050) },
          }),
        );
        for (let i = 0; i < 10; i++) await Promise.resolve();

        curServerMs = tBase + 35_100;
        jumpClock(curServerMs, 50);
        recBtn().click();
        await Promise.resolve();
        curServerMs = tBase + 40_000;
        await vi.advanceTimersByTimeAsync(4_900);
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(posts[0].bars[0].baseline.at).toBe("2026-12-04T15:05:35.100Z");
        expect(posts[0].ended_at).toBe("2026-12-04T15:05:40.000Z");
      } finally {
        v?.dispose();
        host?.remove();
        monoSpy.mockRestore();
        vi.useRealTimers();
        localStorage.clear();
        opensOn = DAYS;
      }
    }

    // Part C & D: Sleep-crossing bars/poll (both sides of REC) and pre-sleep visibilitychange syncClock superseded on REC!
    {
      opensOn = { range: "1D", size: "1m" };
      let curServerMs = tBase - 55_000;
      const baseDate = curServerMs;
      let devShiftMs = 0;
      const monoNow = () => 10_000 + (Date.now() - baseDate) - devShiftMs;
      const jumpClock = (nextDateMs: number, monoDeltaMs: number) => {
        const prevMono = monoNow();
        vi.setSystemTime(nextDateMs);
        devShiftMs = (nextDateMs - baseDate) - (prevMono + monoDeltaMs - 10_000);
      };
      let holdBars = false;
      let releaseBars!: (r: Response) => void;
      let holdQuote = false;
      const quoteReleases: Array<(r: Response) => void> = [];
      let holdClock = false;
      const clockReleases: Array<(r: Response) => void> = [];
      let curQuote: any = { symbol: "SPY", last: 21, regular_last: 21, trade_time: tBase, phase: "regular", session: daySess };
      const posts: any[] = [];
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
      let v: ReturnType<typeof chartView> | null = null;
      let host: HTMLDivElement | null = null;
      try {
        vi.setSystemTime(curServerMs);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(Date.now()) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 203 }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            if (holdClock) return await new Promise<Response>((res) => clockReleases.push(res));
            return new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/market/bars")) {
            if (holdBars) {
              holdBars = false;
              return await new Promise<Response>((res) => (releaseBars = res));
            }
            return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "schwab", read_at_utc: new Date(Date.now()).toISOString(), session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/schwab/quote")) {
            if (holdQuote) return await new Promise<Response>((res) => quoteReleases.push(res));
            return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show("SPY");
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host!.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        // C1: Held +5 bars refresh & +5 poll held across 30s sleep; bars resolves at +35.050.
        curServerMs = tBase + 4_000;
        await vi.advanceTimersByTimeAsync(58_900);
        holdBars = true;
        holdQuote = true;
        curServerMs = tBase + 5_000;
        await vi.advanceTimersByTimeAsync(1_000);
        for (let i = 0; i < 20 && (typeof releaseBars !== "function" || quoteReleases.length < 1); i++) await Promise.resolve();
        expect(typeof releaseBars).toBe("function");
        expect(quoteReleases).toHaveLength(1);

        curServerMs = tBase + 35_050;
        jumpClock(curServerMs, 50);
        releaseBars(
          new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "schwab", read_at_utc: new Date(tBase + 5_050).toISOString(), session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 5_050) },
          }),
        );
        for (let i = 0; i < 10; i++) await Promise.resolve();

        // Now trigger visibilitychange + second sleep before REC, then supersede pre-sleep syncClock on REC!
        holdClock = true;
        document.dispatchEvent(new Event("visibilitychange"));
        for (let i = 0; i < 20 && clockReleases.length < 1; i++) await Promise.resolve();
        expect(clockReleases).toHaveLength(1);
        curServerMs = tBase + 42_000;
        jumpClock(curServerMs, 950);
        recBtn().click();
        for (let i = 0; i < 20 && clockReleases.length < 2; i++) await Promise.resolve();
        expect(clockReleases).toHaveLength(2); // Superseded #1 with #2!

        // Opposite ordering: pre-sleep poll cannot clear recStartedUncertain while REC clock GET #2 is held!
        for (const rPrePoll of quoteReleases.splice(0)) {
          rPrePoll(
            new Response(JSON.stringify({ symbol: "SPY", last: 77, regular_last: 77, trade_time: tBase + 5_000, phase: "regular", session: daySess }), {
              status: 200,
              headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 5_000) },
            }),
          );
        }
        for (let i = 0; i < 10; i++) await Promise.resolve();

        // Deliver pre-sleep syncClock #1 (+35) then fresh syncClock #2 (+42.5).
        curServerMs = tBase + 42_500;
        jumpClock(curServerMs, 500);
        clockReleases[0](
          new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 35_050) },
          }),
        );
        clockReleases[1](
          new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 42_500) },
          }),
        );
        holdClock = false;
        holdQuote = false;
        for (let i = 0; i < 10; i++) await Promise.resolve();

        curQuote = { symbol: "SPY", last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess };
        curServerMs = tBase + 43_000;
        await vi.advanceTimersByTimeAsync(500);
        curQuote = { symbol: "SPY", last: 23, regular_last: 23, trade_time: tBase + 44_000, phase: "regular", session: daySess };
        curServerMs = tBase + 44_000;
        await vi.advanceTimersByTimeAsync(1_000);
        curServerMs = tBase + 46_000;
        await vi.advanceTimersByTimeAsync(2_000);
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(posts[0].bars[0].baseline.at).toBe("2026-12-04T15:05:42.000Z");
        expect(posts[0].ticks).toEqual([{ at: "2026-12-04T15:05:44.000Z", price: 23 }]);
        expect(posts[0].bars[0].high).toBe(23);
        expect(posts[0].ended_at).toBe("2026-12-04T15:05:46.000Z");
      } finally {
        v?.dispose();
        host?.remove();
        monoSpy.mockRestore();
        vi.useRealTimers();
        localStorage.clear();
        opensOn = DAYS;
      }
    }
  });

  it("Round-7 (Codex Finding 2): tightens delayed REC bounds, fails closed on straddle/dual-fail+rollback/second sleep", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const bar05 = { time: Date.UTC(2026, 11, 4, 10, 5) / 1000, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };

    // 2A & 2B: Delayed REC GET (1.5s RTT, x-station-now-ms=+35 resolving at +36.5) -> narrowed by +37 poll, or fails closed if straddled + STOP GET fails!
    for (const failStopStraddle of [false, true]) {
      opensOn = { range: "1D", size: "1m" };
      const baseDate = tBase;
      let devShiftMs = 0;
      const monoNow = () => 10_000 + (Date.now() - baseDate) - devShiftMs;
      const jumpClock = (nextDateMs: number, monoDeltaMs: number) => {
        const prevMono = monoNow();
        vi.setSystemTime(nextDateMs);
        devShiftMs = (nextDateMs - baseDate) - (prevMono + monoDeltaMs - 10_000);
      };
      let holdClock = false;
      let clockFail = false;
      let releaseClock!: (r: Response) => void;
      let curQuote: any = { symbol: "SPY", last: 21, regular_last: 21, trade_time: tBase, phase: "regular", session: daySess };
      const posts: any[] = [];
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
      let v: ReturnType<typeof chartView> | null = null;
      let host: HTMLDivElement | null = null;
      try {
        vi.setSystemTime(tBase);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(Date.now()) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 204 }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            if (clockFail) return new Response(JSON.stringify({ error: "clock fail" }), { status: 500 });
            if (holdClock) {
              holdClock = false;
              return await new Promise<Response>((res) => (releaseClock = res));
            }
            return new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "schwab", read_at_utc: new Date(Date.now()).toISOString(), session: daySess }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/schwab/quote")) return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show("SPY");
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host!.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        // Awake +5s, then 30s sleep -> REC at +35 (hold REC GET for 1.5s without advancing quote interval yet).
        await vi.advanceTimersByTimeAsync(4_900);
        jumpClock(tBase + 35_000, 0);
        holdClock = true;
        recBtn().click();
        for (let i = 0; i < 20 && typeof releaseClock !== "function"; i++) await Promise.resolve();
        expect(typeof releaseClock).toBe("function");

        // Resolve REC GET after 1.5s RTT (+36.5) stamped +35.000 -> [min=+33.5, max=+35.0].
        jumpClock(tBase + 36_500, 1_500);
        releaseClock(
          new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 35_000) },
          }),
        );
        for (let i = 0; i < 10; i++) await Promise.resolve();

        if (!failStopStraddle) {
          // 2A: Fresh +37.5 poll tightens interval to exact +35.000, rejecting +34 @ 89!
          curQuote = { symbol: "SPY", last: 89, regular_last: 89, trade_time: tBase + 34_000, phase: "regular", session: daySess };
          await vi.advanceTimersByTimeAsync(1_000);
          curQuote = { symbol: "SPY", last: 23, regular_last: 23, trade_time: tBase + 38_000, phase: "regular", session: daySess };
          await vi.advanceTimersByTimeAsync(1_000);
          await vi.advanceTimersByTimeAsync(1_500);
          recBtn().click();
          for (let i = 0; i < 40; i++) await Promise.resolve();
          expect(posts).toHaveLength(1);
          expect(posts[0].bars[0].baseline.at).toBe("2026-12-04T15:05:35.000Z");
          expect(posts[0].ticks).toEqual([{ at: "2026-12-04T15:05:38.000Z", price: 23 }]);
          expect(posts[0].bars[0].high).toBe(23);
          expect(posts[0].ended_at).toBe("2026-12-04T15:05:40.000Z");
        } else {
          // 2B: Straddling static +34 @ 89 queued before narrowing + STOP syncClock fails -> must fail closed!
          v.setStaticQuote?.({ symbol: "SPY", source: "schwab", last: 89, trade_time: tBase + 34_000 });
          clockFail = true;
          jumpClock(tBase + 40_000, 3_500);
          recBtn().click();
          for (let i = 0; i < 40; i++) await Promise.resolve();
          expect(host.textContent).toContain("Clock out of sync");
          expect(posts).toHaveLength(0);
        }
      } finally {
        v?.dispose();
        host?.remove();
        monoSpy.mockRestore();
        vi.useRealTimers();
        localStorage.clear();
        opensOn = DAYS;
      }
    }

    // 2C & 2D: IBKR 1m dual-fail + device rollback AND second 30s sleep before recovery both fail closed!
    {
      opensOn = { range: "1D", size: "1m" };
      let curServerMs = tBase;
      const baseDate = tBase;
      let devShiftMs = 0;
      const monoNow = () => 10_000 + (Date.now() - baseDate) - devShiftMs;
      const jumpClock = (nextDateMs: number, monoDeltaMs: number) => {
        const prevMono = monoNow();
        vi.setSystemTime(nextDateMs);
        devShiftMs = (nextDateMs - baseDate) - (prevMono + monoDeltaMs - 10_000);
      };
      let clockFail = false;
      const posts: any[] = [];
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
      let v: ReturnType<typeof chartView> | null = null;
      let host: HTMLDivElement | null = null;
      try {
        vi.setSystemTime(curServerMs);
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          const hdrs = { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ id: 205 }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            if (clockFail) return new Response(JSON.stringify({ error: "clock fail" }), { status: 500 });
            return new Response(JSON.stringify({ signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "ibkr", read_at_utc: new Date(curServerMs).toISOString(), session: daySess }), { status: 200, headers: hdrs });
          if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
          return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
        });

        v = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show("IBKR2C");
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host!.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

        // 2C: Sleep +5 -> +35, fail REC GET, device rolls back to +6 at +36, STOP GET also fails -> fail closed!
        curServerMs = tBase + 5_000;
        await vi.advanceTimersByTimeAsync(4_900);
        curServerMs = tBase + 35_000;
        jumpClock(curServerMs, 0);
        clockFail = true;
        recBtn().click();
        await Promise.resolve();
        curServerMs = tBase + 36_000;
        jumpClock(tBase + 6_000, 1_000); // Device rollback to match old anchor!
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(host.textContent).toContain("Clock out of sync");
        expect(posts).toHaveLength(0);

        // 2D: Second 30s sleep between failed REC and STOP recovery -> queued pre- & post-sleep static quotes fail closed!
        clockFail = false;
        curServerMs = tBase + 37_000;
        jumpClock(curServerMs, 1_000);
        // Re-anchor cleanly first with SAVE/status, then sleep #1 (+37 -> +67), fail REC at +67.
        curServerMs = tBase + 67_000;
        jumpClock(curServerMs, 0);
        clockFail = true;
        recBtn().click();
        await Promise.resolve();
        // Awake +68: queue +68 @ 24 & +98 @ 98, then sleep #2 (+68 -> +98), recover clock at +100 STOP -> must NOT backdate across sleep #2!
        curServerMs = tBase + 68_000;
        jumpClock(curServerMs, 1_000);
        v.setStaticQuote?.({ symbol: "IBKR2C", source: "ibkr", last: 24, trade_time: tBase + 68_000 });
        v.setStaticQuote?.({ symbol: "IBKR2C", source: "ibkr", last: 98, trade_time: tBase + 98_000 });
        curServerMs = tBase + 98_000;
        jumpClock(curServerMs, 0);
        clockFail = false;
        curServerMs = tBase + 100_000;
        jumpClock(curServerMs, 2_000);
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(host.textContent).toContain("Clock out of sync");
        expect(posts).toHaveLength(0);
      } finally {
        v?.dispose();
        host?.remove();
        monoSpy.mockRestore();
        vi.useRealTimers();
        localStorage.clear();
        opensOn = DAYS;
      }
    }
  });

  it("Round-7 (Codex Finding 3 & DOM teardown): fails closed on failed STOP/SAVE refresh after certain REC without detached DOM mutations", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const bar05 = { time: Date.UTC(2026, 11, 4, 10, 5) / 1000, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };

    let curServerMs = tBase;
    let monoMs = 10_000;
    let clockFail = false;
    let holdClock = false;
    let releaseClock!: (r: Response) => void;
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
    try {
      vi.setSystemTime(curServerMs);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        const hdrs = { "content-type": "application/json", "x-station-now-ms": String(curServerMs) };
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return new Response(JSON.stringify({ id: 206 }), { status: 200, headers: hdrs });
        }
        if (url === "/api/schwab/chart") {
          if (clockFail) return new Response(JSON.stringify({ error: "clock fail" }), { status: 500 });
          if (holdClock) {
            holdClock = false;
            return await new Promise<Response>((res) => (releaseClock = res));
          }
          return new Response(JSON.stringify({ signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: [{ ...bar05 }], source: "ibkr", read_at_utc: new Date(curServerMs).toISOString(), session: daySess }), { status: 200, headers: hdrs });
        if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
        return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
      });

      const runIbkr = async (sym: string) => {
        opensOn = { range: "1D", size: "1m" };
        const v = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(100);
        const btn = (txt: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === txt) as HTMLButtonElement;
        return { v, host, btn };
      };

      // 3A & 3C: Certain REC at +5, 30s sleep -> awake +2s (+37): STOP HTTP 500 fails closed; active-candle SAVE HTTP 500 fails closed while HTTP 200 saves +37!
      const a = await runIbkr("STOP1");
      curServerMs = tBase + 5_000;
      monoMs = 15_000;
      vi.setSystemTime(curServerMs);
      a.btn("Record").click();
      curServerMs = tBase + 35_000;
      vi.setSystemTime(curServerMs);
      curServerMs = tBase + 37_000;
      monoMs = 17_000;
      vi.setSystemTime(curServerMs);
      clockFail = true;
      a.btn("Stop recording").click();
      for (let i = 0; i < 40 && !a.host.textContent?.includes("Clock out of sync"); i++) await Promise.resolve();
      expect(a.host.textContent).toContain("Clock out of sync");
      expect(posts).toHaveLength(0);

      // Active-candle SAVE under HTTP 500 fails closed; under HTTP 200 +38 header saves exact +37!
      a.btn("Save").click();
      await vi.advanceTimersByTimeAsync(50);
      expect(posts).toHaveLength(0);
      expect(a.host.textContent).toContain("Clock out of sync");
      clockFail = false;
      holdClock = true;
      releaseClock = undefined as any;
      a.btn("Save").click();
      for (let i = 0; i < 40 && typeof releaseClock !== "function"; i++) await Promise.resolve();
      expect(typeof releaseClock).toBe("function");
      curServerMs = tBase + 38_000;
      monoMs = 18_000;
      vi.setSystemTime(curServerMs);
      releaseClock(
        new Response(JSON.stringify({ signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 38_000) },
        }),
      );
      for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
      expect(posts).toHaveLength(1);
      expect(posts[0].ended_at).toBe("2026-12-04T15:05:37.000Z");
      a.v.dispose();
      a.host.remove();

      // 3B: Detached host dispose() after 30s sleep: HTTP 500 fails closed AND HTTP 200 saves +37, both with ZERO post-dispose async DOM mutations!
      curServerMs = tBase;
      monoMs = 10_000;
      vi.setSystemTime(curServerMs);
      const bFail = await runIbkr("DISPFAIL");
      curServerMs = tBase + 5_000;
      monoMs = 15_000;
      vi.setSystemTime(curServerMs);
      bFail.btn("Record").click();
      curServerMs = tBase + 35_000;
      vi.setSystemTime(curServerMs);
      curServerMs = tBase + 37_000;
      monoMs = 17_000;
      vi.setSystemTime(curServerMs);
      holdClock = true;
      releaseClock = undefined as any;
      bFail.host.remove();
      bFail.v.dispose();
      for (let i = 0; i < 40 && typeof releaseClock !== "function"; i++) await Promise.resolve();
      expect(typeof releaseClock).toBe("function");
      const mutationsFail: MutationRecord[] = [];
      const obsFail = new MutationObserver((recs) => mutationsFail.push(...recs));
      obsFail.observe(bFail.host, { attributes: true, childList: true, subtree: true, characterData: true });
      releaseClock(new Response(JSON.stringify({ error: "clock fail" }), { status: 500 }));
      await vi.advanceTimersByTimeAsync(100);
      expect(posts).toHaveLength(1);
      expect(mutationsFail).toHaveLength(0);
      obsFail.disconnect();

      clockFail = false;
      holdClock = false;
      curServerMs = tBase;
      monoMs = 10_000;
      vi.setSystemTime(curServerMs);
      const bOk = await runIbkr("DISPOK");
      curServerMs = tBase + 5_000;
      monoMs = 15_000;
      vi.setSystemTime(curServerMs);
      bOk.btn("Record").click();
      curServerMs = tBase + 35_000;
      vi.setSystemTime(curServerMs);
      curServerMs = tBase + 37_000;
      monoMs = 17_000;
      vi.setSystemTime(curServerMs);
      holdClock = true;
      releaseClock = undefined as any;
      document.dispatchEvent(new Event("visibilitychange"));
      for (let i = 0; i < 40 && typeof releaseClock !== "function"; i++) await Promise.resolve();
      expect(typeof releaseClock).toBe("function");
      bOk.host.remove();
      bOk.v.dispose();
      const mutationsOk: MutationRecord[] = [];
      const obsOk = new MutationObserver((recs) => mutationsOk.push(...recs));
      obsOk.observe(bOk.host, { attributes: true, childList: true, subtree: true, characterData: true });
      curServerMs = tBase + 38_000;
      monoMs = 18_000;
      vi.setSystemTime(curServerMs);
      releaseClock(
        new Response(JSON.stringify({ signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 38_000) },
        }),
      );
      for (let i = 0; i < 40 && posts.length < 2; i++) await Promise.resolve();
      expect(posts).toHaveLength(2);
      expect(posts[1].ended_at).toBe("2026-12-04T15:05:37.000Z");
      await vi.advanceTimersByTimeAsync(50);
      expect(mutationsOk).toHaveLength(0);
      obsOk.disconnect();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-7 (Codex Finding 4): delayed or cached minute bar response preserves newer validated Schwab quotes without blocking authoritative fresher bars", async () => {
    const t05 = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const bar05Base = { time: Date.UTC(2026, 11, 4, 10, 5) / 1000, utc: t05 / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const bar06 = { time: Date.UTC(2026, 11, 4, 10, 6) / 1000, utc: (t05 + 60_000) / 1000, open: 24, high: 24.5, low: 23.5, close: 24, volume: 300 };

    opensOn = { range: "1D", size: "1m" };
    const tStart = t05 - 59_000; // tick() #1 fires at t05 + 1_000
    let holdTick = false;
    let releaseTick!: (r: Response) => void;
    let barsReply = { bars: [{ ...bar05Base }], readAt: tStart, wireAt: tStart };
    let barsGets = 0;
    let curQuote: any = { symbol: "SPY", last: 21, regular_last: 21, trade_time: t05, phase: "regular", session: daySess };
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => 10_000 + (Date.now() - tStart));
    try {
      vi.setSystemTime(tStart);
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        const hdrs = { "content-type": "application/json", "x-station-now-ms": String(Date.now()) };
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return new Response(JSON.stringify({ id: 207 }), { status: 200, headers: hdrs });
        }
        if (url === "/api/schwab/chart") return new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), { status: 200, headers: hdrs });
        if (url.startsWith("/api/market/bars")) {
          barsGets++;
          if (holdTick) {
            holdTick = false;
            return await new Promise<Response>((res) => (releaseTick = res));
          }
          return new Response(JSON.stringify({ bars: barsReply.bars, source: "schwab", read_at_utc: new Date(barsReply.readAt).toISOString(), session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(barsReply.wireAt) },
          });
        }
        if (url.startsWith("/api/schwab/quote")) return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
        if (url.startsWith("/api/drawings")) return new Response(JSON.stringify({ drawings: [] }), { status: 200, headers: hdrs });
        return new Response(JSON.stringify({ levels: null }), { status: 200, headers: hdrs });
      });

      const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      await v.show("SPY");
      await vi.advanceTimersByTimeAsync(100);
      const btn = (txt: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === txt) as HTMLButtonElement;

      // Trigger +1 tick() and hold it across +6 trade at 31!
      await vi.advanceTimersByTimeAsync(58_900);
      holdTick = true;
      await vi.advanceTimersByTimeAsync(1_000);
      await vi.waitFor(() => expect(typeof releaseTick).toBe("function"));

      // REC #1 +5 -> +6 @ 31 -> +8 STOP #1
      await vi.advanceTimersByTimeAsync(4_000);
      btn("Record").click();
      curQuote = { symbol: "SPY", last: 31, regular_last: 31, trade_time: t05 + 6_000, phase: "regular", session: daySess };
      await vi.advanceTimersByTimeAsync(1_000);
      await vi.advanceTimersByTimeAsync(2_000);
      btn("Stop recording").click();
      await vi.waitFor(() => expect(posts).toHaveLength(1));

      // At +9 release stale +1 bar (high 22, close 21, volume 150) -> SAVE at +9.2 & REC #2 at +9.5!
      await vi.advanceTimersByTimeAsync(1_000);
      releaseTick(
        new Response(
          JSON.stringify({
            bars: [{ ...bar05Base, volume: 150 }],
            source: "schwab",
            read_at_utc: new Date(t05 + 1_000).toISOString(),
            session: daySess,
          }),
          { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(t05 + 1_000) } },
        ),
      );
      await vi.advanceTimersByTimeAsync(200);
      await vi.waitFor(() => expect(host.textContent).toContain("Vol 150"));
      const saveAt = Date.now();
      btn("Save").click();
      await vi.waitFor(() => expect(posts).toHaveLength(2));
      expect(posts[1].bars[0]).toMatchObject({ high: 31, close: 31, volume: 150 });
      expect(posts[1].ended_at).toBe(new Date(saveAt).toISOString());

      await vi.advanceTimersByTimeAsync(300);
      btn("Record").click();
      await vi.advanceTimersByTimeAsync(500); // Repeats +6 @ 31 quote cleanly ignored
      curQuote = { symbol: "SPY", last: 23, regular_last: 23, trade_time: t05 + 12_000, phase: "regular", session: daySess };
      await vi.advanceTimersByTimeAsync(2_000);
      await vi.advanceTimersByTimeAsync(3_000);
      btn("Stop recording").click();
      await vi.waitFor(() => expect(posts).toHaveLength(3));
      expect(posts[2].bars[0].baseline).toMatchObject({ high: 31, close: 31, volume: 150 });
      expect(posts[2].bars[0]).toMatchObject({ high: 31, close: 23, volume: 150 });
      expect(posts[2].ticks).toEqual([{ at: "2026-12-04T15:05:12.000Z", price: 23 }]);

      // Ahead-of-clock quote 99 never enters capture; fresh +70s bar IS authoritative; cached older +1s bar after +70s is ignored!
      curQuote = { symbol: "SPY", last: 99, regular_last: 99, trade_time: t05 + 59_000, phase: "regular", session: daySess };
      await vi.advanceTimersByTimeAsync(1_000);

      curQuote = { symbol: "SPY", last: 21, regular_last: 21, trade_time: t05 + 15_000, phase: "regular", session: daySess };
      const gets2 = barsGets;
      barsReply = {
        bars: [{ ...bar05Base, high: 25, close: 24, volume: 200 }, { ...bar06 }],
        readAt: t05 + 70_000,
        wireAt: t05 + 70_000,
      };
      await vi.advanceTimersByTimeAsync(55_000);
      await vi.waitFor(() => expect(barsGets).toBeGreaterThan(gets2));
      await vi.waitFor(() => expect(host.textContent).toContain("Vol 300"));
      btn("Save").click();
      await vi.waitFor(() => expect(posts).toHaveLength(4));
      expect(posts[3].bars[0]).toMatchObject({ high: 25, close: 24, volume: 200 });
      expect(posts[3].bars[1].volume).toBe(300);

      // Subsequent cached older +1 bar arriving with newer wire header must NOT overwrite +70s authoritative bars!
      const gets3 = barsGets;
      barsReply = {
        bars: [{ ...bar05Base, volume: 150 }],
        readAt: t05 + 1_000,
        wireAt: t05 + 135_000,
      };
      await vi.advanceTimersByTimeAsync(65_000);
      await vi.waitFor(() => expect(barsGets).toBeGreaterThan(gets3));
      for (let i = 0; i < 10; i++) await Promise.resolve();
      btn("Save").click();
      await vi.waitFor(() => expect(posts).toHaveLength(5));
      expect(posts[4].bars).toHaveLength(2);
      expect(posts[4].bars[0]).toMatchObject({ high: 25, close: 24, volume: 200 });
      expect(posts[4].bars[1].volume).toBe(300);

      v.dispose();
      host.remove();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-8 (M1-R7): allows healthy 20 ms RTT on Schwab REC + offline STOP, and adopts tight +37.001 poll across 1 ms quantization drift", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z"); // 10:05:00 NY
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBar = { time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let baseMono = 10_000;
    const baseDate = tBase;
    let curRttMs = 20;
    let headerDriftMs = 0;
    let quoteWithClock = true;
    let offline = false;
    let symName = "M1HEAL";
    let curQuote = { symbol: symName, last: 21, regular_last: 21, trade_time: tBase + 1_000, phase: "regular", session: daySess };
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => baseMono + (Date.now() - baseDate));
    try {
      vi.setSystemTime(tBase);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 95 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url.startsWith("/api/market/bars") || url === "/api/schwab/chart" || url.startsWith("/api/schwab/quote")) {
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          const sentAt = Date.now();
          if (url.startsWith("/api/market/bars") || url === "/api/schwab/chart" || quoteWithClock) {
            vi.setSystemTime(sentAt + curRttMs);
          }
          const arrivalAt = Date.now();
          const serverNow =
            url.startsWith("/api/market/bars") && curRttMs >= 1_000
              ? sentAt
              : curRttMs >= 1_000
                ? sentAt
                : arrivalAt - Math.trunc(curRttMs / 2) + headerDriftMs;
          const hdrs: Record<string, string> = { "content-type": "application/json" };
          if (!url.startsWith("/api/schwab/quote") || quoteWithClock) {
            hdrs["x-station-now-ms"] = String(serverNow);
          }
          if (url.startsWith("/api/market/bars")) {
            return new Response(JSON.stringify({ bars: [{ ...baseBar }], source: "schwab", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            return new Response(
              JSON.stringify({ signed_in: true, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
              { status: 200, headers: hdrs },
            );
          }
          return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
        }
        return Response.json({ levels: null });
      });

      // Part A: Symmetric 20 ms RTT healthy Schwab recording + offline STOP succeeds cleanly.
      const v1 = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const host1 = document.createElement("div");
      host1.append(v1.menus, v1.el);
      document.body.append(host1);
      await v1.show("M1HEAL");
      await vi.advanceTimersByTimeAsync(100);
      const recBtn1 = () => [...host1.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

      await vi.advanceTimersByTimeAsync(5_000);
      const rec1At = Date.now();
      recBtn1().click();
      expect(recBtn1().textContent).toBe("Stop recording");
      curQuote = { symbol: "M1HEAL", last: 21, regular_last: 21, trade_time: tBase + 1_000, phase: "regular", session: daySess };
      await vi.advanceTimersByTimeAsync(2_000);
      curQuote = { symbol: "M1HEAL", last: 88, regular_last: 88, trade_time: rec1At - 5, phase: "regular", session: daySess };
      await vi.advanceTimersByTimeAsync(2_000);
      curQuote = { symbol: "M1HEAL", last: 24, regular_last: 24, trade_time: rec1At + 1_500, phase: "regular", session: daySess };
      await vi.advanceTimersByTimeAsync(3_000);
      offline = true;
      const stop1At = Date.now();
      recBtn1().click();
      await vi.waitFor(() => expect(posts).toHaveLength(1));
      expect(host1.querySelector(".replay-toast")?.textContent ?? "").not.toContain("Clock out of sync");
      expect(posts[0].ticks).toEqual([{ at: new Date(rec1At + 1_500).toISOString(), price: 24 }]);
      expect(Date.parse(posts[0].ended_at)).toBeGreaterThanOrEqual(stop1At - 20);
      v1.dispose();
      host1.remove();

      // Part B: 1.5s delayed REC GET + repeated initialQuoteAt + post-REC trade + tight 20 ms poll at +37.001s with +1 ms quantization drift -> offline STOP succeeds.
      offline = false;
      symName = "M1DRFT";
      const tBase2 = Date.parse("2026-12-04T15:08:00.000Z");
      const baseBar2 = { time: Date.UTC(2026, 11, 4, 10, 8) / 1000, utc: tBase2 / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
      vi.setSystemTime(tBase2);
      baseMono += 100_000;
      const baseDate2 = tBase2;
      monoSpy.mockImplementation(() => baseMono + (Date.now() - baseDate2));
      curRttMs = 1_500;
      headerDriftMs = 0;
      quoteWithClock = false;
      curQuote = { symbol: "M1DRFT", last: 21, regular_last: 21, trade_time: tBase2 + 500, phase: "regular", session: daySess };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 97 });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url.startsWith("/api/market/bars") || url === "/api/schwab/chart" || url.startsWith("/api/schwab/quote")) {
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          const sentAt = Date.now();
          if (url.startsWith("/api/market/bars") || quoteWithClock) {
            vi.setSystemTime(sentAt + curRttMs);
          }
          const arrivalAt = Date.now();
          const hdrs: Record<string, string> = { "content-type": "application/json" };
          if (url.startsWith("/api/market/bars")) {
            hdrs["x-station-now-ms"] = String(sentAt); // 1.5s wide anchor: [sentAt, sentAt + 1500]
            return new Response(JSON.stringify({ bars: [{ ...baseBar2 }], source: "schwab", session: daySess }), { status: 200, headers: hdrs });
          }
          if (url === "/api/schwab/chart") {
            hdrs["x-station-now-ms"] = String(arrivalAt + headerDriftMs);
            return new Response(
              JSON.stringify({ signed_in: true, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
              { status: 200, headers: hdrs },
            );
          }
          if (quoteWithClock) {
            // Top of original +1500ms interval at arrivalAt (= prevMax when sentAt+1500 was base) + headerDriftMs (+1 ms quantization drift).
            hdrs["x-station-now-ms"] = String(arrivalAt + headerDriftMs);
          }
          return new Response(JSON.stringify(curQuote), { status: 200, headers: hdrs });
        }
        return Response.json({ levels: null });
      });

      const v2 = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const host2 = document.createElement("div");
      host2.append(v2.menus, v2.el);
      document.body.append(host2);
      await v2.show("M1DRFT");
      await vi.advanceTimersByTimeAsync(100); // runs initial quote at tBase2 + 500 -> initialQuoteAt
      const recBtn2 = () => [...host2.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;

      const rec2At = Date.now();
      recBtn2().click();
      expect(recBtn2().textContent).toBe("Stop recording");
      // Repeated initialQuoteAt, straddling pre-REC quote inside (min, max], and post-REC trade while recReversible is true
      await vi.advanceTimersByTimeAsync(2_000);
      curQuote = { symbol: "M1DRFT", last: 89, regular_last: 89, trade_time: rec2At - 500, phase: "regular", session: daySess };
      await vi.advanceTimersByTimeAsync(2_000);
      curQuote = { symbol: "M1DRFT", last: 25, regular_last: 25, trade_time: rec2At + 3_000, phase: "regular", session: daySess };
      await vi.advanceTimersByTimeAsync(3_000);
      // Reach +37.001s past REC, then enable 20 ms tight poll with +1 ms quantization drift beyond prevMax
      await vi.advanceTimersByTimeAsync(30_001);
      curRttMs = 20;
      headerDriftMs = 1;
      quoteWithClock = true;
      await vi.advanceTimersByTimeAsync(2_500);
      offline = true;
      recBtn2().click();
      await vi.waitFor(() => expect(posts).toHaveLength(2));
      expect(host2.querySelector(".replay-toast")?.textContent ?? "").not.toContain("Clock out of sync");
      expect(posts[1].ticks).toEqual([{ at: new Date(rec2At + 3_000).toISOString(), price: 25 }]);
      v2.dispose();
      host2.remove();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-8 (M2-R7): detects offline 30s backward rollback before REC + 30s OS sleep during REC across responsive STOP, offline STOP, post-sleep fresh poll, and active-candle SAVE", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z"); // active 1m candle [15:05:00, 15:06:00)
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBar = { time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const baseMono = 10_000;
    const baseDate = tBase;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let offline = false;
    const monoNow = () => baseMono + (Date.now() - baseDate) - devShiftMs;
    const trueServerNow = () => baseDate + (Date.now() - baseDate) - devShiftMs + sleepServerMs;
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const rollbackDevice = (deltaMs: number) => {
      devShiftMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    const sleepOS = (deltaMs: number) => {
      devShiftMs += deltaMs;
      sleepServerMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    try {
      vi.setSystemTime(tBase);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 98 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          return new Response(
            JSON.stringify({ signed_in: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
          );
        }
        if (url.startsWith("/api/market/bars")) {
          const hdrs: Record<string, string> = offline
            ? { "content-type": "application/json" }
            : { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) };
          return new Response(JSON.stringify({ bars: [{ ...baseBar }], source: "ibkr", session: daySess }), { status: 200, headers: hdrs });
        }
        return Response.json({ levels: null });
      });

      const mountM2 = async (sym: string) => {
        const v = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        return { v, host, recBtn, saveBtn };
      };

      // 1. Responsive STOP after offline 30s backward rollback before REC + 30s OS sleep during REC.
      {
        const { v, host, recBtn } = await mountM2("M2RESP");
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        rollbackDevice(-30_000); // offline 30s backward rollback before REC
        recBtn().click();
        await vi.advanceTimersByTimeAsync(1_000);
        sleepOS(30_000); // 30s sleep cancels rollback relative to initial anchor
        offline = false;
        const expectedStop = trueServerNow();
        recBtn().click(); // responsive STOP syncs true server time
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(Date.parse(posts[0].ended_at)).toBe(expectedStop);
        v.dispose();
        host.remove();
      }

      // 2. Offline STOP fails closed after offline 30s rollback + 30s sleep.
      {
        const { v, host, recBtn } = await mountM2("M2FAIL");
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        rollbackDevice(-30_000);
        recBtn().click();
        await vi.advanceTimersByTimeAsync(1_000);
        sleepOS(30_000);
        recBtn().click(); // offline STOP must fail closed
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(host.querySelector(".replay-toast")?.textContent).toContain("Clock out of sync");
        expect(posts).toHaveLength(1);
        v.dispose();
        host.remove();
      }

      // 3. Post-sleep fresh poll before offline STOP succeeds with synced server time.
      {
        offline = false;
        const { v, host, recBtn } = await mountM2("M2POLL");
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        rollbackDevice(-30_000);
        recBtn().click();
        await vi.advanceTimersByTimeAsync(1_000);
        sleepOS(30_000);
        // Come back online for post-sleep poll triggered via visibilitychange (detects positiveJumpSinceAnchor), then go offline before STOP.
        offline = false;
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(100);
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        const expectedStop = trueServerNow();
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(2);
        expect(Date.parse(posts[1].ended_at)).toBe(expectedStop);
        v.dispose();
        host.remove();
      }

      // 4. Active-candle SAVE fails closed offline after observed -30s rollback + 30s sleep, then succeeds once online.
      {
        const candleStart = tBase + 120_000; // fresh active 1m candle [15:07:00, 15:08:00)
        devShiftMs = Date.now() - candleStart; // trueServerNow() = candleStart + sleepServerMs
        sleepServerMs = 0;
        baseBar.time = Date.UTC(2026, 11, 4, 10, 7) / 1000;
        baseBar.utc = candleStart / 1000;
        offline = false;
        const { v, host, saveBtn } = await mountM2("M2SAVE");
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        rollbackDevice(-30_000);
        document.dispatchEvent(new Event("visibilitychange")); // observes rolled-back clock while offline
        await vi.advanceTimersByTimeAsync(100);
        sleepOS(30_000);
        saveBtn().click(); // offline active-candle SAVE must fail closed
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(host.querySelector(".replay-toast")?.textContent).toContain("Clock out of sync");
        expect(posts).toHaveLength(2);
        // Come back online and click SAVE: syncClock updates anchor -> saves true active-candle timestamp.
        offline = false;
        const expectedSave = trueServerNow();
        saveBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(3);
        expect(posts[2].capture_mode).toBe("snapshot");
        expect(Date.parse(posts[2].ended_at)).toBe(expectedSave);
        expect(expectedSave).toBeLessThan(candleStart + 60_000);
        v.dispose();
        host.remove();
      }
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-9 (M1-R8): preserves freshly synced finalAnchor when offline rollback + matching sleep occur during REC", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBar = { time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const baseMono = 10_000;
    const baseDate = tBase;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let offline = false;
    let chartRttMs = 0;
    let midRttObserve = false;
    const monoNow = () => baseMono + (Date.now() - baseDate) - devShiftMs;
    const trueServerNow = () => baseDate + (Date.now() - baseDate) - devShiftMs + sleepServerMs;
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const rollbackDevice = (deltaMs: number) => {
      devShiftMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    const sleepOS = (deltaMs: number) => {
      devShiftMs += deltaMs;
      sleepServerMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    try {
      vi.setSystemTime(tBase);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 101 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          const sentAt = Date.now();
          let stampedNow = trueServerNow();
          if (chartRttMs > 0) {
            await Promise.resolve();
            vi.setSystemTime(sentAt + Math.trunc(chartRttMs / 2));
            if (midRttObserve) document.dispatchEvent(new Event("visibilitychange"));
            stampedNow = trueServerNow();
            vi.setSystemTime(sentAt + chartRttMs);
          }
          return new Response(
            JSON.stringify({ signed_in: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(stampedNow) } },
          );
        }
        if (url.startsWith("/api/market/bars")) {
          const hdrs: Record<string, string> = offline
            ? { "content-type": "application/json" }
            : { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) };
          return new Response(JSON.stringify({ bars: [{ ...baseBar }], source: "ibkr", session: daySess }), { status: 200, headers: hdrs });
        }
        return Response.json({ levels: null });
      });

      const mountM1R8 = async (sym: string) => {
        const v = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        return { v, host, recBtn, saveBtn };
      };

      // (a) Healthy REC -> observed offline -30s rollback during REC -> +30s sleep during REC -> responsive STOP with 20 ms RTT & mid-RTT observation.
      {
        const { v, host, recBtn } = await mountM1R8("M1R8A");
        await vi.advanceTimersByTimeAsync(1_000);
        recBtn().click(); // healthy REC start
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        rollbackDevice(-30_000);
        document.dispatchEvent(new Event("visibilitychange")); // observes rollback during REC
        await vi.advanceTimersByTimeAsync(100);
        await vi.advanceTimersByTimeAsync(1_000);
        sleepOS(30_000); // sleep cancels rollback relative to recStarted
        document.dispatchEvent(new Event("visibilitychange")); // latches sawPositiveJump offline
        await vi.advanceTimersByTimeAsync(100);
        offline = false;
        chartRttMs = 20;
        midRttObserve = true;
        const expectedStop = trueServerNow();
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
        await vi.waitFor(() => expect(posts).toHaveLength(1));
        const got = Date.parse(posts[0].ended_at);
        expect(got).toBeGreaterThanOrEqual(expectedStop - 20);
        expect(got).toBeLessThanOrEqual(expectedStop + 20);
        v.dispose();
        host.remove();
      }

      // (b) Healthy REC -> offline -30s rollback during REC -> +30s sleep during REC -> post-sleep poll -> offline STOP.
      {
        chartRttMs = 0;
        midRttObserve = false;
        offline = false;
        const { v, host, recBtn } = await mountM1R8("M1R8B");
        await vi.advanceTimersByTimeAsync(1_000);
        recBtn().click();
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        rollbackDevice(-30_000);
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(100);
        await vi.advanceTimersByTimeAsync(1_000);
        sleepOS(30_000);
        // Post-sleep online poll via visibilitychange updates freshAnchor before STOP goes offline.
        offline = false;
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(100);
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        const expectedStop = trueServerNow();
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 2; i++) await Promise.resolve();
        await vi.waitFor(() => expect(posts).toHaveLength(2));
        expect(Date.parse(posts[1].ended_at)).toBe(expectedStop);
        v.dispose();
        host.remove();
      }
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-9 (M2-R8): latches sawPositiveJump across sleep then offline rollback and blocks same-ms pre-rollback syncClock reuse via clockEpoch", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBar = { time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const baseMono = 10_000;
    const baseDate = tBase;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let offline = false;
    let chartCalls = 0;
    let schwabSignedIn = false;
    let curQuote = { symbol: "M2R8", last: 21, regular_last: 21, trade_time: tBase + 100, phase: "regular", session: daySess };
    let releaseFirstSync: () => void = () => {};
    let holdNextChartSync = false;
    const monoNow = () => baseMono + (Date.now() - baseDate) - devShiftMs;
    const trueServerNow = () => baseDate + (Date.now() - baseDate) - devShiftMs + sleepServerMs;
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const rollbackDevice = (deltaMs: number) => {
      devShiftMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    const sleepOS = (deltaMs: number) => {
      devShiftMs += deltaMs;
      sleepServerMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    try {
      vi.setSystemTime(tBase);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 105 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          chartCalls++;
          if (holdNextChartSync) {
            holdNextChartSync = false;
            const staleNow = trueServerNow();
            await new Promise<void>((res) => {
              releaseFirstSync = res;
            });
            return new Response(
              JSON.stringify({ signed_in: schwabSignedIn, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
              { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(staleNow) } },
            );
          }
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          return new Response(
            JSON.stringify({ signed_in: schwabSignedIn, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
          );
        }
        if (url.startsWith("/api/schwab/quote")) {
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          return new Response(JSON.stringify(curQuote), { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } });
        }
        if (url.startsWith("/api/market/bars")) {
          const hdrs: Record<string, string> = offline
            ? { "content-type": "application/json" }
            : { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) };
          return new Response(
            JSON.stringify({ bars: [{ ...baseBar }], source: schwabSignedIn ? "schwab" : "ibkr", session: daySess }),
            { status: 200, headers: hdrs },
          );
        }
        return Response.json({ levels: null });
      });

      const mountM2R8 = async (sym: string, signedIn = false) => {
        schwabSignedIn = signedIn;
        const v = openChart({ schwab: { signed_in: signedIn, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        return { v, host, recBtn, saveBtn };
      };

      // (a) During REC: offline +30s sleep observed -> offline -30s rollback -> responsive STOP syncs true post-sleep server time.
      {
        const { v, host, recBtn } = await mountM2R8("M2R8A");
        await vi.advanceTimersByTimeAsync(1_000);
        recBtn().click();
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        sleepOS(30_000);
        document.dispatchEvent(new Event("visibilitychange")); // observes +30s sleep while offline
        await vi.advanceTimersByTimeAsync(100);
        rollbackDevice(-30_000); // offline -30s rollback zeroes instantaneous clockGap
        offline = false;
        const callsBefore = chartCalls;
        const expectedStop = trueServerNow();
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 1; i++) await Promise.resolve();
        await vi.waitFor(() => expect(posts).toHaveLength(1));
        expect(chartCalls).toBeGreaterThan(callsBefore);
        expect(Date.parse(posts[0].ended_at)).toBe(expectedStop);
        v.dispose();
        host.remove();
      }

      // (b) During REC: offline +30s sleep observed -> offline -30s rollback -> offline STOP fails closed.
      {
        offline = false;
        const { v, host, recBtn } = await mountM2R8("M2R8B");
        await vi.advanceTimersByTimeAsync(1_000);
        recBtn().click();
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        sleepOS(30_000);
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(100);
        rollbackDevice(-30_000);
        recBtn().click();
        await vi.waitFor(() => expect(host.querySelector(".replay-toast")?.textContent).toContain("Clock out of sync"));
        expect(posts).toHaveLength(1);
        v.dispose();
        host.remove();
      }

      // (c) Before online REC: offline +30s sleep observed -> offline -30s rollback -> online REC reconciles baseline_at forward & rejects 12s pre-REC quote.
      {
        offline = false;
        devShiftMs = Date.now() - tBase;
        sleepServerMs = 0;
        vi.setSystemTime(tBase);
        curQuote = { symbol: "M2R8C", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const { v, host, recBtn } = await mountM2R8("M2R8C", true);
        offline = true;
        await vi.advanceTimersByTimeAsync(1_000);
        sleepOS(30_000);
        document.dispatchEvent(new Event("visibilitychange")); // observes +30s sleep while offline -> sawPositiveJump = true
        await vi.advanceTimersByTimeAsync(100);
        rollbackDevice(-30_000); // offline -30s rollback
        offline = false;
        const preRecQuoteAt = trueServerNow() - 12_000;
        curQuote = { symbol: "M2R8C", last: 99, regular_last: 99, trade_time: preRecQuoteAt, phase: "regular", session: daySess };
        const trueRecAt = trueServerNow();
        recBtn().click(); // must mark uncertain via sawPositiveJump and reconcile to trueRecAt
        await vi.advanceTimersByTimeAsync(2_000); // delivers pre-REC quote (last 99 @ -12s) -> must NOT enter ticks
        curQuote = { symbol: "M2R8C", last: 26, regular_last: 26, trade_time: trueRecAt + 2_500, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(3_000);
        recBtn().click();
        for (let i = 0; i < 40 && posts.length < 2; i++) await Promise.resolve();
        await vi.waitFor(() => expect(posts).toHaveLength(2));
        expect(Date.parse(posts[1].bars.at(-1).baseline.at)).toBe(trueRecAt);
        expect(posts[1].ticks).toEqual([{ at: new Date(trueRecAt + 2_500).toISOString(), price: 26 }]);
        v.dispose();
        host.remove();
      }

      // (d) Same-ms pre-rollback syncClock is NOT reused or accepted via clockEpoch after same-ms rollback + sleep.
      {
        offline = false;
        devShiftMs = Date.now() - tBase;
        sleepServerMs = 0;
        vi.setSystemTime(tBase);
        const { v, host, recBtn } = await mountM2R8("M2R8D", false);
        await vi.advanceTimersByTimeAsync(1_000);
        recBtn().click(); // healthy REC start
        await vi.advanceTimersByTimeAsync(1_000);
        // Kick off syncClock #1 at same monoNow (from minor clockDisagrees +6s, wait held on Promise)
        rollbackDevice(+6_000);
        holdNextChartSync = true;
        document.dispatchEvent(new Event("visibilitychange")); // starts clockRefresh #1 at exact current monoNow
        // In the EXACT SAME monoNow tick: rollback -30s (so minDevMinusMonoAt === sentMono), observe, then sleep +30s
        rollbackDevice(-30_000);
        document.dispatchEvent(new Event("visibilitychange")); // minDevMinusMono drops & clockJumpEpoch increments at same monoNow
        sleepOS(30_000);
        releaseFirstSync(); // resolve held stale pre-rollback/pre-sleep syncClock #1
        await Promise.resolve();
        const callsBeforeStop = chartCalls;
        const expectedStop = trueServerNow();
        recBtn().click(); // STOP must NOT reuse same-ms clockRefresh #1; must issue fresh syncClock and use trueServerNow
        for (let i = 0; i < 40 && posts.length < 3; i++) await Promise.resolve();
        await vi.waitFor(() => expect(posts).toHaveLength(3));
        expect(chartCalls).toBeGreaterThan(callsBeforeStop);
        expect(Date.parse(posts[2].ended_at)).toBe(expectedStop);
        v.dispose();
        host.remove();
      }
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-10 (Codex F1): ordinary status, bars, and Schwab quote polls (including discarded generation poll) never erase observed jump latch", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBar = { time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const bar04 = { time: Date.UTC(2026, 11, 4, 10, 4) / 1000, utc: (tBase - 60_000) / 1000, open: 19, high: 20, low: 18, close: 20, volume: 90 };
    let barsList: any[] = [{ ...baseBar }];
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let baseMono = 10_000;
    const baseDate = tBase;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let offline = false;
    let omitShowClock = false;
    let schwabSignedIn = true;
    let holdNextQuote = false;
    let holdNextBars = false;
    let releaseHeldQuote: () => void = () => {};
    let releaseHeldBars: () => void = () => {};
    let curQuote = { symbol: "CF1", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
    const monoNow = () => baseMono + (Date.now() - baseDate) - devShiftMs;
    const trueServerNow = () => baseDate + (Date.now() - baseDate) - devShiftMs + sleepServerMs;
    const resetSim = (at = tBase) => {
      baseMono += 100_000;
      vi.setSystemTime(at);
      devShiftMs = 0;
      sleepServerMs = 0;
    };
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const shiftDevice = (deltaMs: number) => {
      devShiftMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    const sleepOS = (deltaMs: number) => {
      devShiftMs += deltaMs;
      sleepServerMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    try {
      vi.setSystemTime(tBase);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 120 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          return new Response(
            JSON.stringify({ signed_in: schwabSignedIn, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
          );
        }
        if (url.startsWith("/api/schwab/quote")) {
          if (holdNextQuote) {
            holdNextQuote = false;
            const stamped = trueServerNow();
            await new Promise<void>((r) => (releaseHeldQuote = r));
            // Keep matching device/mono elapsed RTT on arrival: only wire timing matches, ordering must still reject.
            const arrivalStamped = stamped;
            return new Response(JSON.stringify(curQuote), {
              status: 200,
              headers: { "content-type": "application/json", "x-station-now-ms": String(arrivalStamped) },
            });
          }
          if (offline && !omitShowClock) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          const hdrs: Record<string, string> = { "content-type": "application/json" };
          if (!omitShowClock) hdrs["x-station-now-ms"] = String(trueServerNow());
          return new Response(JSON.stringify(curQuote), {
            status: 200,
            headers: hdrs,
          });
        }
        if (url.startsWith("/api/market/bars")) {
          if (holdNextBars) {
            holdNextBars = false;
            const stamped = trueServerNow();
            await new Promise<void>((r) => (releaseHeldBars = r));
            return new Response(
              JSON.stringify({ bars: barsList.map((b) => ({ ...b })), source: schwabSignedIn ? "schwab" : "ibkr", session: daySess }),
              { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(stamped) } },
            );
          }
          if (offline && !omitShowClock) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          const hdrs: Record<string, string> = { "content-type": "application/json" };
          if (!omitShowClock) hdrs["x-station-now-ms"] = String(trueServerNow());
          return new Response(
            JSON.stringify({ bars: barsList.map((b) => ({ ...b })), source: schwabSignedIn ? "schwab" : "ibkr", session: daySess }),
            { status: 200, headers: hdrs },
          );
        }
        return Response.json({ levels: null });
      });

      const mountCF1 = async (sym: string, signedIn = true) => {
        schwabSignedIn = signedIn;
        const v = openChart({ schwab: { signed_in: signedIn, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        return { v, host, recBtn, saveBtn };
      };

      // (a) Non-equal clock readings: forward jump observed -> held poll sent -> rollback observed -> sleep -> release poll before wake -> REC excludes pre-REC trade.
      {
        const { v, host, recBtn } = await mountCF1("CF1A", true);
        offline = true;
        await vi.advanceTimersByTimeAsync(2_000);
        shiftDevice(+30_000); // 2/2/32
        document.dispatchEvent(new Event("visibilitychange")); // observes forward jump offline
        await vi.advanceTimersByTimeAsync(100);
        holdNextQuote = true; // quote poll sent at 3/3/33
        await vi.advanceTimersByTimeAsync(1_000);
        await vi.advanceTimersByTimeAsync(1_000);
        shiftDevice(-30_000); // 4/4/4 rollback observed offline
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(100);
        sleepOS(30_000); // 34/4/34
        await vi.advanceTimersByTimeAsync(1_000); // 35/5/35
        releaseHeldQuote(); // release held poll BEFORE wake visibilitychange; RTT = ~2s, dev==mono RTT
        for (let i = 0; i < 10; i++) await Promise.resolve();
        offline = false;
        await vi.advanceTimersByTimeAsync(1_000); // 36/6/36
        const recAt = trueServerNow();
        curQuote = { symbol: "CF1A", last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess };
        recBtn().click();
        await vi.advanceTimersByTimeAsync(2_000);
        curQuote = { symbol: "CF1A", last: 23, regular_last: 23, trade_time: tBase + 38_500, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(2_000);
        const stopAt = trueServerNow();
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(Date.parse(posts[0].bars.at(-1).baseline.at)).toBe(recAt);
        expect(posts[0].ticks).toEqual([{ at: new Date(tBase + 38_500).toISOString(), price: 23 }]);
        expect(Date.parse(posts[0].ended_at)).toBe(stopAt);
        v.dispose();
        host.remove();
      }

      // (b) Discarded generation poll (v.show triggers generation increment before poll resolves) still cannot reset jump latch.
      {
        offline = false;
        resetSim();
        curQuote = { symbol: "CF1B", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const { v, host, recBtn, saveBtn } = await mountCF1("CF1B", true);
        offline = true;
        holdNextQuote = true;
        await vi.advanceTimersByTimeAsync(1_200); // sends held quote poll
        shiftDevice(+30_000);
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(100);
        shiftDevice(-30_000);
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(100);
        sleepOS(30_000);
        curQuote = { symbol: "CF1B2", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        omitShowClock = true;
        const showP = v.show("CF1B2"); // changes token before held poll resolves!
        releaseHeldQuote();
        await showP;
        await vi.advanceTimersByTimeAsync(100);
        omitShowClock = false;
        // Discarded poll must not have cleared the discontinuity: offline SAVE must still fail closed.
        saveBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(host.querySelector(".replay-toast")?.textContent).toContain("Clock out of sync");
        expect(posts).toHaveLength(1);
        offline = false;
        const recAt = trueServerNow();
        curQuote = { symbol: "CF1B2", last: 89, regular_last: 89, trade_time: recAt - 10_000, phase: "regular", session: daySess };
        recBtn().click();
        await vi.advanceTimersByTimeAsync(2_000);
        curQuote = { symbol: "CF1B2", last: 24, regular_last: 24, trade_time: recAt + 2_500, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(2_000);
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(2);
        expect(Date.parse(posts[1].bars.at(-1).baseline.at)).toBe(recAt);
        expect(posts[1].ticks).toEqual([{ at: new Date(recAt + 2_500).toISOString(), price: 24 }]);
        v.dispose();
        host.remove();
      }

      // (c) Same-ms send/wake/rollback variant on held minute bars tick() request.
      {
        offline = false;
        resetSim(tBase - 55_000);
        barsList = [{ ...bar04 }];
        const { v, host, recBtn, saveBtn } = await mountCF1("CF1C", false);
        barsList = [{ ...bar04 }, { ...baseBar }];
        holdNextBars = true;
        await vi.advanceTimersByTimeAsync(60_000); // fires tick() at 15:05:05.100Z -> /api/market/bars held at same mono
        offline = true;
        sleepOS(30_000); // 15:05:35.100Z inside active baseBar [15:05:00, 15:06:00)
        document.dispatchEvent(new Event("visibilitychange")); // same-ms wake observed -> bumps discontinuitySeq
        shiftDevice(-30_000);
        releaseHeldBars(); // held bars released -> bars update while stale clock header is rejected by sentSeq <= discontinuitySeq
        for (let i = 0; i < 40; i++) await Promise.resolve();
        // Verify rejected tick() header did not clear discontinuity: offline active-candle SAVE must still fail closed.
        saveBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(host.querySelector(".replay-toast")?.textContent).toContain("Clock out of sync");
        expect(posts).toHaveLength(2);
        offline = false;
        await vi.advanceTimersByTimeAsync(500);
        const recAt = trueServerNow();
        recBtn().click();
        v.setStaticQuote?.({ symbol: "CF1C", last: 89, trade_time: recAt - 10_000 });
        await vi.advanceTimersByTimeAsync(1_000);
        v.setStaticQuote?.({ symbol: "CF1C", last: 27, trade_time: recAt + 500 });
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(3);
        expect(Date.parse(posts[2].bars.at(-1).baseline.at)).toBe(recAt);
        expect(posts[2].ticks).toEqual([{ at: new Date(recAt + 500).toISOString(), price: 27 }]);
        v.dispose();
        host.remove();
      }
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-10 (Codex F2): rejected first bars anchor across -15s/0/+15s offsets keeps REC reversible and fails closed on missing-anchor offline SAVE", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBar = { time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let baseMono = 10_000;
    const baseDate = tBase;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let offline = false;
    let sleepDuringFirstBars = true;
    let holdInitialPoll = false;
    let releaseInitialPoll: () => void = () => {};
    let curQuote = { symbol: "CF2", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
    const monoNow = () => baseMono + (Date.now() - baseDate) - devShiftMs;
    const trueServerNow = () => baseDate + (Date.now() - baseDate) - devShiftMs + sleepServerMs;
    const resetSim = (at = tBase, off = 0) => {
      baseMono += 100_000;
      vi.setSystemTime(at + off);
      devShiftMs = off;
      sleepServerMs = 0;
    };
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const sleepOS = (deltaMs: number) => {
      devShiftMs += deltaMs;
      sleepServerMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    try {
      for (const [idx, devOffset] of ([-15_000, 0, +15_000] as const).entries()) {
        resetSim(tBase, devOffset);
        offline = false;
        sleepDuringFirstBars = true;
        holdInitialPoll = true;
        curQuote = { symbol: `CF2_${idx}`, last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        opensOn = { range: "1D", size: "1m" };
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return Response.json({ id: 130 + posts.length });
          }
          if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
          if (url === "/api/schwab/chart") {
            if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
            return new Response(
              JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
              { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
            );
          }
          if (url.startsWith("/api/market/bars")) {
            const stamped = trueServerNow();
            if (sleepDuringFirstBars) {
              sleepDuringFirstBars = false;
              sleepOS(30_000); // spans 30s suspend -> wire check rejects first anchor!
            }
            return new Response(
              JSON.stringify({ bars: [{ ...baseBar }], source: "schwab", session: daySess }),
              { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(stamped) } },
            );
          }
          if (url.startsWith("/api/schwab/quote")) {
            if (holdInitialPoll) {
              holdInitialPoll = false;
              await new Promise<void>((r) => (releaseInitialPoll = r));
            }
            return new Response(JSON.stringify(curQuote), {
              status: 200,
              headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) },
            });
          }
          return Response.json({ levels: null });
        });

        const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(`CF2_${idx}`);
        await vi.advanceTimersByTimeAsync(50);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        const recAt = trueServerNow();
        recBtn().click(); // missing anchor -> must start uncertain & reversible and trigger syncClock!
        releaseInitialPoll();
        await vi.advanceTimersByTimeAsync(1_000);
        curQuote = { symbol: `CF2_${idx}`, last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(1_000);
        curQuote = { symbol: `CF2_${idx}`, last: 23, regular_last: 23, trade_time: tBase + 34_000, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(3_950);
        const stopAt = trueServerNow();
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(idx + 1);
        expect(Date.parse(posts[idx].bars.at(-1).baseline.at)).toBe(recAt);
        expect(posts[idx].ticks).toEqual([{ at: new Date(tBase + 34_000).toISOString(), price: 23 }]);
        expect(Date.parse(posts[idx].ended_at)).toBe(stopAt);
        v.dispose();
        host.remove();
      }

      // Active-candle SAVE with rejected first anchor: fails closed offline, succeeds online.
      resetSim(tBase, 0);
      offline = true;
      sleepDuringFirstBars = true;
      const vSave = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"], ["1d", "1 Y"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const hSave = document.createElement("div");
      hSave.append(vSave.menus, vSave.el);
      document.body.append(hSave);
      await vSave.show("CF2SAVE");
      await vi.advanceTimersByTimeAsync(100);
      const saveBtn = [...hSave.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
      saveBtn.click();
      for (let i = 0; i < 40; i++) await Promise.resolve();
      expect(hSave.querySelector(".replay-toast")?.textContent).toContain("Clock out of sync");
      expect(posts).toHaveLength(3);
      offline = false;
      const expectedSave = trueServerNow();
      saveBtn.click();
      for (let i = 0; i < 40; i++) await Promise.resolve();
      expect(posts).toHaveLength(4);
      expect(Date.parse(posts[3].ended_at)).toBe(expectedSave);
      vSave.dispose();
      hSave.remove();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-10 (Codex F3): valid post-sleep poll before -30s/-20s rollback preserves exact +33 STOP on manual STOP and detached dispose()", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBar = { time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 };
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let baseMono = 10_000;
    const baseDate = tBase;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let offline = false;
    let curQuote = { symbol: "CF3", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
    const monoNow = () => baseMono + (Date.now() - baseDate) - devShiftMs;
    const trueServerNow = () => baseDate + (Date.now() - baseDate) - devShiftMs + sleepServerMs;
    const resetSim = () => {
      baseMono += 100_000;
      vi.setSystemTime(tBase);
      devShiftMs = 0;
      sleepServerMs = 0;
    };
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const shiftDevice = (deltaMs: number) => {
      devShiftMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    const sleepOS = (deltaMs: number) => {
      devShiftMs += deltaMs;
      sleepServerMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    try {
      for (const [idx, mode] of (["manual30", "manual20", "dispose30"] as const).entries()) {
        resetSim();
        offline = false;
        const sym = `CF3_${idx}`;
        curQuote = { symbol: sym, last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        opensOn = { range: "1D", size: "1m" };
        vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
          if (url === "/api/replays" && init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return Response.json({ id: 140 + posts.length });
          }
          if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
          if (url === "/api/schwab/chart") {
            if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
            return new Response(
              JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
              { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
            );
          }
          if (url.startsWith("/api/schwab/quote")) {
            if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
            return new Response(JSON.stringify(curQuote), {
              status: 200,
              headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) },
            });
          }
          if (url.startsWith("/api/market/bars")) {
            return new Response(JSON.stringify({ bars: [{ ...baseBar }], source: "schwab", session: daySess }), {
              status: 200,
              headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) },
            });
          }
          return Response.json({ levels: null });
        });

        const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        await vi.advanceTimersByTimeAsync(900); // +1s
        recBtn().click();
        sleepOS(30_000); // +31s
        await vi.advanceTimersByTimeAsync(1_000); // +32s normal Schwab poll succeeds with +32!
        shiftDevice(mode === "manual20" ? -20_000 : -30_000);
        offline = true; // STOP clock GET fails!
        await vi.advanceTimersByTimeAsync(1_000); // +33s
        const expectedStop = trueServerNow();
        if (mode === "dispose30") {
          host.remove();
          v.dispose();
        } else {
          recBtn().click();
        }
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(idx + 1);
        expect(Date.parse(posts[idx].ended_at)).toBe(expectedStop);
        if (mode !== "dispose30") {
          v.dispose();
          host.remove();
        }
      }
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Round-10 (Codex F4, F5, F6, F7 & sharedRead cleanup): blocks second-sleep projection, catches >250ms suspends, isolates RTT floor on STOP, ignores stale duplicate quotes, and prunes shared cache on dispose", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    let curBars: any[] = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
    const posts: any[] = [];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let baseMono = 10_000;
    const baseDate = tBase;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let offline = false;
    let rttMs = 0;
    let barFetchCount = 0;
    let chartGets = 0;
    let schwabSignedIn = true;
    let curQuote = { symbol: "CF", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
    const monoNow = () => baseMono + (Date.now() - baseDate) - devShiftMs;
    const trueServerNow = () => baseDate + (Date.now() - baseDate) - devShiftMs + sleepServerMs;
    const resetSim = () => {
      baseMono += 100_000;
      vi.setSystemTime(tBase);
      devShiftMs = 0;
      sleepServerMs = 0;
    };
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const shiftDevice = (deltaMs: number) => {
      devShiftMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    const sleepOS = (deltaMs: number) => {
      devShiftMs += deltaMs;
      sleepServerMs += deltaMs;
      vi.setSystemTime(Date.now() + deltaMs);
    };
    try {
      vi.setSystemTime(tBase);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 150 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          chartGets++;
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          return new Response(
            JSON.stringify({ signed_in: schwabSignedIn, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
          );
        }
        if (url.startsWith("/api/schwab/quote") || url.startsWith("/api/market/bars")) {
          if (url.startsWith("/api/market/bars")) barFetchCount++;
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          let serverStamp = trueServerNow();
          if (rttMs > 0) {
            await Promise.resolve();
            const start = Date.now();
            vi.setSystemTime(start + Math.trunc(rttMs / 2));
            serverStamp = trueServerNow();
            vi.setSystemTime(start + rttMs);
          }
          const body = url.startsWith("/api/schwab/quote")
            ? curQuote
            : { bars: curBars.map((b) => ({ ...b })), source: schwabSignedIn ? "schwab" : "ibkr", session: daySess, read_at_utc: new Date(serverStamp).toISOString() };
          return new Response(JSON.stringify(body), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(serverStamp) },
          });
        }
        return Response.json({ levels: null });
      });

      const mountCF = async (sym: string, signedIn = true) => {
        schwabSignedIn = signedIn;
        const v = openChart({ schwab: { signed_in: signedIn, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(100);
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        return { v, host, recBtn, saveBtn };
      };

      // Codex F4: unresolved REC across 15s sleep -> offline -15s rollback -> 2nd 15s sleep -> matching-offset poll fails closed instead of projecting forward.
      {
        const { v, host, recBtn } = await mountCF("CF4", true);
        sleepOS(15_000);
        offline = true;
        await vi.advanceTimersByTimeAsync(5_000); // 20/5/20
        recBtn().click(); // uncertain REC
        await vi.advanceTimersByTimeAsync(1_000); // 21/6/21
        shiftDevice(-15_000); // 21/6/6
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(100);
        sleepOS(15_000); // 36/6/21
        offline = false;
        curQuote = { symbol: "CF4", last: 24, regular_last: 24, trade_time: tBase + 21_000, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(1_000); // 37/7/22 fresh poll delivers +21@24
        curQuote = { symbol: "CF4", last: 23, regular_last: 23, trade_time: tBase + 38_000, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(3_000); // 40/10/25
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(host.querySelector(".replay-toast")?.textContent).toContain("Clock out of sync");
        expect(posts).toHaveLength(0);
        v.dispose();
        host.remove();
      }

      // Codex F5: 250 ms jump stays clean (no refresh), whereas 4s and 5s suspends refresh REC and reject +7@88 / +8@88.
      {
        resetSim();
        offline = false;
        curQuote = { symbol: "CF5_250", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const { v, host, recBtn } = await mountCF("CF5_250", false);
        const getsBefore = chartGets;
        sleepOS(250);
        recBtn().click();
        expect(chartGets).toBe(getsBefore);
        await vi.advanceTimersByTimeAsync(500);
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        v.dispose();
        host.remove();

        for (const [sIdx, gapMs] of ([251, 4_000, 5_000] as const).entries()) {
          resetSim();
          offline = false;
          const sym = `CF5_${gapMs}`;
          curQuote = { symbol: sym, last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
          const c = await mountCF(sym, true);
          await vi.advanceTimersByTimeAsync(4_900); // +5s
          sleepOS(gapMs); // 5.251s, 9s, or 10s
          const recAt = trueServerNow();
          curQuote = { symbol: sym, last: 88, regular_last: 88, trade_time: recAt - 100, phase: "regular", session: daySess };
          c.recBtn().click();
          await vi.advanceTimersByTimeAsync(2_000);
          curQuote = { symbol: sym, last: 23, regular_last: 23, trade_time: recAt + 2_500, phase: "regular", session: daySess };
          await vi.advanceTimersByTimeAsync(2_000);
          c.recBtn().click();
          const wantLen = 2 + sIdx;
          for (let i = 0; i < 40; i++) await Promise.resolve();
          expect(posts).toHaveLength(wantLen);
          expect(Date.parse(posts[wantLen - 1].bars.at(-1).baseline.at)).toBe(recAt);
          expect(posts[wantLen - 1].ticks).toEqual([{ at: new Date(recAt + 2_500).toISOString(), price: 23 }]);
          c.v.dispose();
          c.host.remove();
        }
      }

      // Codex F6: 200 ms symmetric RTT on REC followed by tight 10 ms poll (+6.005) does not authorize future +6.090@97 on STOP at +6.050.
      {
        resetSim();
        offline = false;
        rttMs = 200;
        curQuote = { symbol: "CF6", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const { v, host, recBtn } = await mountCF("CF6", true);
        await vi.advanceTimersByTimeAsync(4_900); // ~+5s
        recBtn().click(); // recStartBounds = [rec-100, rec+100], recStartedAt = rec+100
        rttMs = 10;
        const aheadAt = trueServerNow() + 1_090;
        curQuote = { symbol: "CF6", last: 97, regular_last: 97, trade_time: aheadAt, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(1_000); // tight 10ms poll updates anchor below recStartedAt + elapsed
        await vi.advanceTimersByTimeAsync(40);
        const stopAt = trueServerNow();
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(5);
        expect(posts[4].ticks).toEqual([]);
        expect(posts[4].bars[0].high).toBe(22);
        expect(Date.parse(posts[4].ended_at)).toBe(stopAt - 5);
        rttMs = 0;
        v.dispose();
        host.remove();
      }

      // Codex F7 + sharedRead cleanup on dispose: repeated older quote after bar correction never overwrites captureIntra; disposed chart drops sharedRead entry.
      {
        resetSim();
        offline = false;
        const wallNext = Date.UTC(2026, 11, 4, 10, 6) / 1000;
        curBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
        curQuote = { symbol: "CF7", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const { v, host, saveBtn, recBtn } = await mountCF("CF7", true);
        await vi.advanceTimersByTimeAsync(5_900); // +6s
        curQuote = { symbol: "CF7", last: 31, regular_last: 31, trade_time: tBase + 6_000, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(1_000); // delivers +6@31
        curBars = [
          { time: wall, utc: tBase / 1000, open: 20, high: 25, low: 19, close: 24, volume: 200 },
          { time: wallNext, utc: tBase / 1000 + 60, open: 24, high: 25, low: 24, close: 24, volume: 200 },
        ];
        await vi.advanceTimersByTimeAsync(60_000); // tick() delivers correcting 10:05 bar 25/24/200 + 10:06 bar
        await vi.advanceTimersByTimeAsync(1_000); // repeats identical +6@31 from curQuote
        saveBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(6);
        expect(posts[5].bars[0]).toMatchObject({ high: 25, close: 24, volume: 200 });

        recBtn().click();
        await vi.advanceTimersByTimeAsync(1_000);
        recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(7);
        expect(posts[6].bars.at(-1).baseline).toMatchObject({ high: 25, close: 24, volume: 200 });

        curQuote = { symbol: "CF7", last: 26, regular_last: 26, trade_time: trueServerNow() + 500, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(1_500);
        saveBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(8);
        expect(posts[7].bars.at(-1)).toMatchObject({ high: 26, close: 26, volume: 200 });

        // sharedRead cleanup: disposing owner must remove its cached bars entry so next chart reads fresh.
        const countBeforeV2 = barFetchCount;
        v.dispose();
        host.remove();
        const vFresh = await mountCF("CF7", true);
        expect(barFetchCount).toBeGreaterThan(countBeforeV2);
        vFresh.v.dispose();
        vFresh.host.remove();
      }
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });
});

describe("what the chart never does", () => {
  it("chart.ts and the data file ask for nothing but the bars, Schwab's status and its quote, Webull's access, Moomoo's status and quota, and send nothing", () => {
    const root: string = (globalThis as any).process.cwd();
    for (const f of ["src/chart.ts", "src/chartdata.ts"]) {
      const s = readFileSync(`${root}/${f}`, "utf8") as string;
      expect(s).not.toMatch(/\bpost\(/);
      const paths = [...s.matchAll(/["'`](\/api\/[^"'`?]*)/g)].map((x) => x[1]);
      expect(paths.every((p) => ["/api/market/bars", "/api/schwab/chart", "/api/schwab/quote", "/api/schwab/stream", "/api/webull/live/access", "/api/webull/quotes", "/api/webull/ticks", "/api/moomoo/status", "/api/moomoo/quota", "/api/moomoo/ticks", "/api/moomoo/stream", "/api/alpaca/market/status", "/api/alpaca/quotes", "/api/alpaca/trades", "/api/alpaca/stream"].includes(p))).toBe(true);
    }
  });
});

it("ends a chart recording on symbol change and saves the original chart exactly once", async () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(Date.parse("2026-12-04T16:59:00Z"));
  const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => Date.now());
  try {
    const calls = server();
    const { v, host } = mount();
    await v.show("GLDM");
    await settle();
    const original = globalThis.fetch;
    const saved: any[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      if (path !== "/api/replays") {
        const res = await original(path, init);
        const txt = await res.text();
        const hdrs = new Headers(res.headers);
        if (!hdrs.has("x-station-now-ms")) hdrs.set("x-station-now-ms", String(Date.now()));
        return new Response(txt, { status: res.status, headers: hdrs });
      }
      expect(init.method).toBe("POST");
      saved.push(JSON.parse(String(init.body)));
      return Response.json({ id: 17 });
    });
    host.querySelector<HTMLButtonElement>('[title="Record live ticks"]')!.click();
    vi.setSystemTime(Date.parse("2026-12-04T17:00:00Z"));
    v.setStaticQuote?.({ symbol: "GLDM", trade_time: Date.parse("2026-12-04T17:00:00Z"), last: 33 });
    expect(calls.some(c => c.includes("/replays"))).toBe(false);
    expect(saved).toHaveLength(0);
    await v.show("SPY");
    await settle();
    expect(saved).toHaveLength(1);
    expect(saved[0]).toMatchObject({ symbol: "GLDM", capture_mode: "live", ticks: [{ at: "2026-12-04T17:00:00.000Z", price: 33 }] });
    expect(host.querySelector(".replay-toast a")?.getAttribute("href")).toBe("/replay?id=17");
    v.dispose();
    expect(saved).toHaveLength(1);
  } finally {
    monoSpy.mockRestore();
    vi.useRealTimers();
  }
});

describe("Round-11 replay timing and capture fixes", () => {
  it("Codex F1: Chart A discontinuity invalidates shared cache and timing for immediately mounted Chart B while uninterrupted reuse remains", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let baseMono = 50_000;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let offlineChart = false;
    let offlineQuote = false;
    let barFetches = 0;
    let holdQuoteB = false;
    let releaseQuoteB!: (r: Response) => void;
    let holdBarsOnce = false;
    let releaseBarsOnce!: (r: Response) => void;
    let holdChartOnce = false;
    let releaseChartOnce!: (r: Response) => void;
    const posts: any[] = [];
    const monoNow = () => baseMono + (Date.now() - tBase) - devShiftMs;
    const trueServerNow = () => tBase + (Date.now() - tBase) - devShiftMs + sleepServerMs;
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const sleepOS = (ms: number) => {
      devShiftMs += ms;
      sleepServerMs += ms;
      vi.setSystemTime(Date.now() + ms);
    };
    const shiftDevice = (ms: number) => {
      devShiftMs += ms;
      vi.setSystemTime(Date.now() + ms);
    };
    const resetF1 = () => {
      baseMono += 100_000;
      devShiftMs = 0;
      sleepServerMs = 0;
      offlineChart = false;
      offlineQuote = false;
      holdQuoteB = false;
      holdBarsOnce = false;
      holdChartOnce = false;
      vi.setSystemTime(tBase);
    };
    try {
      vi.setSystemTime(tBase);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 300 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          if (holdChartOnce) {
            holdChartOnce = false;
            return await new Promise<Response>((res) => (releaseChartOnce = res));
          }
          if (offlineChart) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          return new Response(
            JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
          );
        }
        if (url.startsWith("/api/market/bars")) {
          barFetches++;
          if (holdBarsOnce) {
            holdBarsOnce = false;
            return await new Promise<Response>((res) => (releaseBarsOnce = res));
          }
          return new Response(
            JSON.stringify({ bars: baseBars.map((b) => ({ ...b })), source: "schwab", session: daySess, read_at_utc: new Date(trueServerNow()).toISOString() }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
          );
        }
        if (url.startsWith("/api/schwab/quote")) {
          if (offlineQuote) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          if (holdQuoteB) {
            holdQuoteB = false;
            return await new Promise<Response>((res) => (releaseQuoteB = res));
          }
          const symMatch = /[?&]symbol=([^&]+)/.exec(url);
          const qSym = symMatch ? decodeURIComponent(symMatch[1]) : "R11A";
          return new Response(
            JSON.stringify({ symbol: qSym, last: 21, regular_last: 21, trade_time: trueServerNow() - 50, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerNow()) } },
          );
        }
        return Response.json({ levels: null });
      });

      const mount1 = async (sym: string) => {
        const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(10);
        const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        return { v, host, saveBtn, recBtn };
      };

      const a = await mount1("R11A");
      const barsAfterA = barFetches;
      sleepOS(30_000);
      vi.setSystemTime(Date.now() + 5_000); // 35/5/35 -> true +35s
      offlineChart = true;
      a.saveBtn().click();
      for (let i = 0; i < 30; i++) await Promise.resolve();
      shiftDevice(-30_000);
      vi.setSystemTime(Date.now() + 500); // 35.5/5.5/5.5 -> true +35.5s
      a.saveBtn().click();
      for (let i = 0; i < 30; i++) await Promise.resolve();
      expect(posts).toHaveLength(0);

      // Immediately mount B while A stays connected and offlineChart clears -> B must refetch fresh and not reuse A's invalidated timing.
      offlineChart = false;
      holdQuoteB = true;
      const vB = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const hostB = document.createElement("div");
      hostB.append(vB.menus, vB.el);
      document.body.append(hostB);
      await vB.show("R11A");
      await vi.advanceTimersByTimeAsync(10);
      expect(barFetches).toBeGreaterThan(barsAfterA);

      const recB = () => [...hostB.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
      vi.setSystemTime(Date.now() + 500); // true +36.020s
      const recBAt = trueServerNow();
      recB().click();
      vi.setSystemTime(Date.now() + 1_000); // true +37.020s
      releaseQuoteB(
        new Response(
          JSON.stringify({ symbol: "R11A", last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess }),
          { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 36_500) } },
        ),
      );
      await Promise.resolve();
      a.v.dispose();
      a.host.remove();
      await vi.advanceTimersByTimeAsync(1_000); // true +38.020s
      // Deliver valid +38s@23 on B's next poll via stop after advance
      await vi.advanceTimersByTimeAsync(2_000); // true +40.020s
      recB().click();
      for (let i = 0; i < 40; i++) await Promise.resolve();
      expect(posts).toHaveLength(1);
      expect(posts[0].bars[0].baseline.at).toBe(new Date(recBAt).toISOString());
      expect(posts[0].ticks.every((tk: any) => Date.parse(tk.at) >= recBAt)).toBe(true);
      expect(posts[0].bars[0].high).toBe(22);
      vB.dispose();
      hostB.remove();

      // In-flight sharedRead clone: Chart A stays connected and observes sleep+rollback while Chart B's shared bars GET is in flight.
      {
        resetF1();
        holdBarsOnce = true;
        const v1 = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const h1 = document.createElement("div");
        h1.append(v1.menus, v1.el);
        document.body.append(h1);
        const p1 = v1.show("R11IF");
        for (let i = 0; i < 20 && typeof releaseBarsOnce !== "function"; i++) await Promise.resolve();
        expect(typeof releaseBarsOnce).toBe("function");

        const v2 = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const h2 = document.createElement("div");
        h2.append(v2.menus, v2.el);
        document.body.append(h2);
        const p2 = v2.show("R11IF"); // joins v1's in-flight sharedRead promise

        const preJumpStamp = trueServerNow();
        sleepOS(30_000);
        document.dispatchEvent(new Event("visibilitychange"));
        shiftDevice(-30_000);
        document.dispatchEvent(new Event("visibilitychange"));
        releaseBarsOnce(
          new Response(
            JSON.stringify({ bars: baseBars.map((b) => ({ ...b })), source: "schwab", session: daySess, read_at_utc: new Date(preJumpStamp).toISOString() }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(preJumpStamp) } },
          ),
        );
        offlineChart = true;
        offlineQuote = true;
        await Promise.all([p1, p2]);
        await vi.advanceTimersByTimeAsync(10);
        const rec2 = () => [...h2.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        const save2 = () => [...h2.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        const postsBefore = posts.length;
        save2().click();
        for (let i = 0; i < 20; i++) await Promise.resolve();
        expect(posts.length).toBe(postsBefore); // B must reject stale in-flight sharedRead timing!
        expect(h2.querySelector(".replay-toast")?.textContent).toContain("Clock out of sync");

        offlineChart = false;
        offlineQuote = false;
        const trueRec2 = trueServerNow();
        rec2().click();
        for (let i = 0; i < 20; i++) await Promise.resolve();
        await vi.advanceTimersByTimeAsync(1_000);
        rec2().click();
        for (let i = 0; i < 30; i++) await Promise.resolve();
        expect(posts.length).toBe(postsBefore + 1);
        expect(posts.at(-1).bars[0].baseline.at).toBe(new Date(trueRec2).toISOString());
        v1.dispose();
        h1.remove();
        v2.dispose();
        h2.remove();
      }

      // Sibling visibilitychange after Chart B has already started a fresh post-sleep syncClock must NOT clobber Chart B's syncClock.
      {
        resetF1();
        const cA = await mount1("R11SA");
        const cB = await mount1("R11SB");
        sleepOS(30_000); // neither has observed yet
        holdChartOnce = true;
        const recTrueB = trueServerNow();
        cB.recBtn().click(); // B observes global jump once, then sends fresh post-sleep syncClock (held)
        for (let i = 0; i < 20 && typeof releaseChartOnce !== "function"; i++) await Promise.resolve();
        expect(typeof releaseChartOnce).toBe("function");
        document.dispatchEvent(new Event("visibilitychange")); // A's late observer runs while B's syncClock is in flight!
        releaseChartOnce(
          new Response(
            JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(recTrueB) } },
          ),
        );
        for (let i = 0; i < 30; i++) await Promise.resolve();
        await vi.advanceTimersByTimeAsync(1_000);
        const postsBefore = posts.length;
        cB.recBtn().click();
        for (let i = 0; i < 30; i++) await Promise.resolve();
        expect(posts.length).toBe(postsBefore + 1);
        expect(posts.at(-1).bars[0].baseline.at).toBe(new Date(recTrueB).toISOString());
        cA.v.dispose();
        cA.host.remove();
        cB.v.dispose();
        cB.host.remove();
      }

      // Uninterrupted charts still share cached bars cleanly.
      resetF1();
      const beforeU = barFetches;
      const u1 = await mount1("R11U");
      const afterU1 = barFetches;
      const u2 = await mount1("R11U");
      expect(afterU1).toBe(beforeU + 1);
      expect(barFetches).toBe(afterU1);
      u1.v.dispose();
      u1.host.remove();
      u2.v.dispose();
      u2.host.remove();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Codex F2: rejected initial quote under fast device never contaminates baseline or initialQuoteAt before first anchor", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    const baseBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let monoMs = 10_000;
    let trueServerMs = tBase;
    let holdBars = true;
    let releaseBars!: (r: Response) => void;
    let quoteN = 0;
    let holdFirstQuote = true;
    let releaseFirstQuote!: (r: Response) => void;
    const posts: any[] = [];
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(() => monoMs);
    try {
      vi.setSystemTime(tBase + 15_000); // device 15s fast
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 310 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          return new Response(
            JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerMs) } },
          );
        }
        if (url.startsWith("/api/market/bars")) {
          if (holdBars) {
            holdBars = false;
            return await new Promise<Response>((res) => (releaseBars = res));
          }
          return new Response(JSON.stringify({ bars: baseBars.map((b) => ({ ...b })), source: "schwab", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerMs) },
          });
        }
        if (url.startsWith("/api/schwab/quote")) {
          quoteN++;
          if (quoteN === 1 && holdFirstQuote) {
            holdFirstQuote = false;
            return await new Promise<Response>((res) => (releaseFirstQuote = res));
          }
          return new Response(
            JSON.stringify({ symbol: "CF2", last: 23, regular_last: 23, trade_time: tBase + 17_000, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(trueServerMs) } },
          );
        }
        return Response.json({ levels: null });
      });

      const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      const showP = v.show("CF2");
      await vi.waitFor(() => expect(typeof releaseBars).toBe("function"));
      // Sleep +15s while bars load -> wire RTT fails, leaving freshAnchor === null.
      trueServerMs += 15_000;
      vi.setSystemTime(Date.now() + 15_000);
      releaseBars(
        new Response(JSON.stringify({ bars: baseBars.map((b) => ({ ...b })), source: "schwab", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase) },
        }),
      );
      await showP;
      await vi.waitFor(() => expect(typeof releaseFirstQuote).toBe("function"));
      // Sleep +1s while first quote is in flight -> also rejected; carries ahead-of-clock +25s@99!
      trueServerMs += 1_000;
      vi.setSystemTime(Date.now() + 1_000);
      releaseFirstQuote(
        new Response(
          JSON.stringify({ symbol: "CF2", last: 99, regular_last: 99, trade_time: tBase + 25_000, phase: "regular", session: daySess }),
          { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 15_000) } },
        ),
      );
      for (let i = 0; i < 20; i++) await Promise.resolve();

      // Snapshot SAVE after valid exact REC sync must NOT carry high=99.
      const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
      const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
      monoMs += 500;
      trueServerMs += 500; // true +16.5s
      vi.setSystemTime(Date.now() + 500);
      recBtn().click(); // triggers exact syncClock at +16.5s
      for (let i = 0; i < 20; i++) await Promise.resolve();
      monoMs += 500;
      trueServerMs += 500; // true +17.0s
      vi.setSystemTime(Date.now() + 500);
      await vi.advanceTimersByTimeAsync(2_000); // delivers +17s@23
      monoMs += 500;
      trueServerMs += 500;
      vi.setSystemTime(Date.now() + 500);
      recBtn().click();
      for (let i = 0; i < 40; i++) await Promise.resolve();
      expect(posts).toHaveLength(1);
      expect(posts[0].bars).toHaveLength(1);
      expect(posts[0].bars[0].baseline).toMatchObject({ at: new Date(tBase + 16_500).toISOString(), high: 22, close: 21 });
      expect(posts[0].ticks).toEqual([{ at: new Date(tBase + 17_000).toISOString(), price: 23 }]);
      saveBtn().click();
      for (let i = 0; i < 40; i++) await Promise.resolve();
      expect(posts).toHaveLength(2);
      expect(posts[1].bars[0].high).toBe(23);
      v.dispose();
      host.remove();
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Codex F3, F4, F5, F6 & Gemini M1-R10, M2-R10, L1-R10", async () => {
    const tBase = Date.parse("2026-12-04T15:05:00.000Z");
    const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
    const wall = Date.UTC(2026, 11, 4, 10, 5) / 1000;
    let curBars: any[] = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
    let curQuote: any = { symbol: "R11", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let baseMono = 20_000;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let rttMs = 0;
    let chartRttMs = 0;
    let offline = false;
    let rejectFirstBars = false;
    let holdChartOnce = false;
    let releaseChart!: (r: Response) => void;
    let holdQuoteOnce = false;
    let releaseQuote!: (r: Response) => void;
    let chartGets = 0;
    const posts: any[] = [];
    const monoNow = () => baseMono + (Date.now() - tBase) - devShiftMs;
    const trueServerNow = () => tBase + (Date.now() - tBase) - devShiftMs + sleepServerMs;
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const resetSim = () => {
      baseMono += 200_000;
      vi.setSystemTime(tBase);
      devShiftMs = 0;
      sleepServerMs = 0;
      rttMs = 0;
      chartRttMs = 0;
      offline = false;
      rejectFirstBars = false;
      holdChartOnce = false;
      holdQuoteOnce = false;
    };
    const sleepOS = (ms: number) => {
      devShiftMs += ms;
      sleepServerMs += ms;
      vi.setSystemTime(Date.now() + ms);
    };
    const shiftDev = (ms: number) => {
      devShiftMs += ms;
      vi.setSystemTime(Date.now() + ms);
    };
    try {
      vi.setSystemTime(tBase);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 400 + posts.length });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          chartGets++;
          if (holdChartOnce) {
            holdChartOnce = false;
            return await new Promise<Response>((res) => (releaseChart = res));
          }
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          let serverStamp = trueServerNow();
          if (chartRttMs > 0) {
            await Promise.resolve();
            const s0 = Date.now();
            vi.setSystemTime(s0 + Math.trunc(chartRttMs / 2));
            serverStamp = trueServerNow();
            vi.setSystemTime(s0 + chartRttMs);
          }
          return new Response(
            JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(serverStamp) } },
          );
        }
        if (url.startsWith("/api/market/bars") || url.startsWith("/api/schwab/quote")) {
          if (url.startsWith("/api/schwab/quote") && holdQuoteOnce) {
            holdQuoteOnce = false;
            return await new Promise<Response>((res) => (releaseQuote = res));
          }
          if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
          let serverStamp = trueServerNow();
          if (rttMs > 0) {
            await Promise.resolve();
            const s0 = Date.now();
            vi.setSystemTime(s0 + Math.trunc(rttMs / 2));
            serverStamp = trueServerNow();
            vi.setSystemTime(s0 + rttMs);
          }
          const body = url.startsWith("/api/schwab/quote")
            ? curQuote
            : { bars: curBars.map((b) => ({ ...b })), source: "schwab", session: daySess, read_at_utc: new Date(serverStamp).toISOString() };
          const hdrs: Record<string, string> = { "content-type": "application/json" };
          if (!rejectFirstBars || url.startsWith("/api/schwab/quote")) hdrs["x-station-now-ms"] = String(serverStamp);
          return new Response(JSON.stringify(body), { status: 200, headers: hdrs });
        }
        return Response.json({ levels: null });
      });

      const mountR11 = async (sym: string) => {
        const v = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const host = document.createElement("div");
        host.append(v.menus, v.el);
        document.body.append(host);
        await v.show(sym);
        await vi.advanceTimersByTimeAsync(10);
        const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        return { v, host, saveBtn, recBtn };
      };

      // 1) Codex F3: queued quote uses arr.min + stopCap, excluding +6.299@97 when parallel 200ms status returns at +6.200 STOP, plus post-sleep static quote case.
      {
        resetSim();
        rttMs = 600;
        const c = await mountR11("R11Q");
        rttMs = 0;
        await vi.advanceTimersByTimeAsync(3_790); // advance cleanly to +5.000s
        c.recBtn().click();
        holdQuoteOnce = true;
        await vi.advanceTimersByTimeAsync(1_000); // fires quote poll at +6.000s (QUOTE_MS.regular = 1000)
        for (let i = 0; i < 20 && typeof releaseQuote !== "function"; i++) await Promise.resolve();
        expect(typeof releaseQuote).toBe("function");
        const qSentAt = trueServerNow();
        await vi.advanceTimersByTimeAsync(199); // +6.199s
        releaseQuote(
          new Response(JSON.stringify({ symbol: "R11Q", last: 97, regular_last: 97, trade_time: qSentAt + 299, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(qSentAt) },
          }),
        );
        await vi.advanceTimersByTimeAsync(1); // +6.200s
        chartRttMs = 200;
        c.recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts).toHaveLength(1);
        expect(posts[0].ticks).toEqual([]);
        expect(posts[0].bars[0].high).toBe(22);
        c.v.dispose();
        c.host.remove();

        // Post-sleep static quote queued during 200ms REC refresh cannot extend STOP with +35.299@97.
        resetSim();
        curBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
        const cs = await mountR11("R11QS");
        sleepOS(35_000); // true +35.010s
        const sqRecAt = trueServerNow();
        holdChartOnce = true;
        cs.recBtn().click();
        for (let i = 0; i < 20 && typeof releaseChart !== "function"; i++) await Promise.resolve();
        expect(typeof releaseChart).toBe("function");
        cs.v.setStaticQuote?.({ symbol: "R11QS", last: 97, regular_last: 97, trade_time: sqRecAt + 299 });
        await vi.advanceTimersByTimeAsync(190); // +35.200s
        releaseChart(
          new Response(
            JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
            { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(sqRecAt + 100) } },
          ),
        );
        for (let i = 0; i < 20; i++) await Promise.resolve();
        const postsBeforeSq = posts.length;
        cs.recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts.length).toBe(postsBeforeSq + 1);
        expect(posts.at(-1).ticks).toEqual([]);
        expect(posts.at(-1).bars[0].high).toBe(22);
        expect(Date.parse(posts.at(-1).ended_at)).toBe(sqRecAt + 100);
        cs.v.dispose();
        cs.host.remove();
      }

      // 2) Codex F4: symmetric 200ms and 250ms initial RTT tighten cleanly on exact poll to recAt REC / recAt+50 STOP, plus fast symbol switch, disposal, and no-poll fast stop.
      for (const initRtt of [200, 250]) {
        resetSim();
        rttMs = initRtt;
        curQuote = { symbol: `R11E${initRtt}`, last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const c = await mountR11(`R11E${initRtt}`);
        await vi.advanceTimersByTimeAsync(970); // before first 1_000ms quote timer while initial RTT width still applies
        rttMs = 0;
        const recAt = trueServerNow();
        c.recBtn().click();
        await vi.advanceTimersByTimeAsync(40); // fires exact 0ms-RTT quote poll
        for (let i = 0; i < 20; i++) await Promise.resolve();
        await vi.advanceTimersByTimeAsync(10);
        c.recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const p = posts.at(-1);
        expect(p.bars[0].baseline.at).toBe(new Date(recAt).toISOString());
        expect(p.ended_at).toBe(new Date(recAt + 50).toISOString());
        c.v.dispose();
        c.host.remove();
      }
      {
        resetSim();
        rttMs = 200;
        curQuote = { symbol: "R11ESYM", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const cSym = await mountR11("R11ESYM");
        await vi.advanceTimersByTimeAsync(970);
        rttMs = 0;
        const recSymAt = trueServerNow();
        cSym.recBtn().click();
        await vi.advanceTimersByTimeAsync(40);
        for (let i = 0; i < 20; i++) await Promise.resolve();
        await vi.advanceTimersByTimeAsync(5);
        await cSym.v.show("R11ENEXT");
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const pSym = posts.at(-1);
        expect(pSym.symbol).toBe("R11ESYM");
        expect(pSym.bars[0].baseline.at).toBe(new Date(recSymAt).toISOString());
        expect(pSym.ended_at).toBe(new Date(recSymAt + 45).toISOString());
        cSym.v.dispose();
        cSym.host.remove();

        resetSim();
        rttMs = 200;
        curQuote = { symbol: "R11EDISP", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const cDisp = await mountR11("R11EDISP");
        await vi.advanceTimersByTimeAsync(970);
        rttMs = 0;
        const recDispAt = trueServerNow();
        cDisp.recBtn().click();
        await vi.advanceTimersByTimeAsync(40);
        for (let i = 0; i < 20; i++) await Promise.resolve();
        await vi.advanceTimersByTimeAsync(10);
        cDisp.v.dispose();
        cDisp.host.remove();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const pDisp = posts.at(-1);
        expect(pDisp.symbol).toBe("R11EDISP");
        expect(pDisp.bars[0].baseline.at).toBe(new Date(recDispAt).toISOString());
        expect(pDisp.ended_at).toBe(new Date(recDispAt + 50).toISOString());

        resetSim();
        rttMs = 200;
        curQuote = { symbol: "R11ENO", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const cNoPoll = await mountR11("R11ENO");
        rttMs = 0;
        const recNoAt = trueServerNow();
        cNoPoll.recBtn().click();
        await vi.advanceTimersByTimeAsync(50); // no poll fired before fast STOP
        cNoPoll.recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const pNoPoll = posts.at(-1);
        expect(Date.parse(pNoPoll.bars[0].baseline.at)).toBeLessThanOrEqual(Date.parse(pNoPoll.ended_at));
        expect(Date.parse(pNoPoll.ended_at)).toBeLessThan(recNoAt);
        cNoPoll.v.dispose();
        cNoPoll.host.remove();
      }

      // 3) Codex F5: bars refresh correcting [10:05] with no [10:06] bar lets subsequent unseen +68@29 create [10:06] bar, REC mode, and initial load at +70s.
      {
        resetSim();
        curBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
        curQuote = { symbol: "R11B", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const c = await mountR11("R11B");
        await vi.advanceTimersByTimeAsync(5_990); // +6.000s without drifting Date past builtAt
        curQuote = { symbol: "R11B", last: 31, regular_last: 31, trade_time: tBase + 6_000, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(2_000); // delivers +6s@31 -> +8.000s
        curBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 25, low: 19, close: 24, volume: 200 }]; // corrects 10:05 only!
        await vi.advanceTimersByTimeAsync(61_000); // tick() delivers 10:05 correction at +60.000s; now +69.000s
        curQuote = { symbol: "R11B", last: 29, regular_last: 29, trade_time: tBase + 68_000, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(1_500); // delivers unseen +68s@29 -> must create 10:06 bar!
        c.saveBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const saved = posts.at(-1);
        expect(saved.bars).toHaveLength(2);
        expect(saved.bars[0]).toMatchObject({ high: 25, close: 24, volume: 200 });
        expect(saved.bars[1]).toMatchObject({ time: new Date(tBase + 60_000).toISOString(), close: 29 });

        const postsBeforeRec = posts.length;
        c.recBtn().click();
        await vi.advanceTimersByTimeAsync(1_000);
        c.recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts.length).toBe(postsBeforeRec + 1);
        const recSaved = posts.at(-1);
        expect(recSaved.bars).toHaveLength(2);
        expect(recSaved.bars[0]).toMatchObject({ high: 25, close: 24, volume: 200 });
        expect(recSaved.bars[1].baseline).toMatchObject({ close: 29 });
        c.v.dispose();
        c.host.remove();

        // Initial load at +70s returning only [10:05] followed by +69s@29 quote creates [10:06] bar.
        resetSim();
        vi.setSystemTime(tBase + 70_000);
        curBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 25, low: 19, close: 24, volume: 200 }];
        curQuote = { symbol: "R11B_INIT", last: 24, regular_last: 24, trade_time: tBase + 50, phase: "regular", session: daySess };
        const ci = await mountR11("R11B_INIT");
        curQuote = { symbol: "R11B_INIT", last: 29, regular_last: 29, trade_time: tBase + 69_000, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(1_500);
        ci.saveBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const savedInit = posts.at(-1);
        expect(savedInit.bars).toHaveLength(2);
        expect(savedInit.bars[0]).toMatchObject({ high: 25, close: 24, volume: 200 });
        expect(savedInit.bars[1]).toMatchObject({ time: new Date(tBase + 60_000).toISOString(), close: 29 });
        ci.v.dispose();
        ci.host.remove();
      }

      // 4) Codex F6: 100/249/250ms real sleeps issue 0 extra refreshes and exclude rec-50ms pre-REC trade, plus 200ms initial RTT + 150ms sleep + 200ms poll.
      for (const gapMs of [100, 249, 250]) {
        resetSim();
        curBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
        curQuote = { symbol: `R11G_${gapMs}`, last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const c = await mountR11(`R11G_${gapMs}`);
        const getsBefore = chartGets;
        await vi.advanceTimersByTimeAsync(4_990);
        sleepOS(gapMs);
        const recTrue = trueServerNow();
        c.recBtn().click();
        expect(chartGets).toBe(getsBefore); // 0 extra chart GETs!
        curQuote = { symbol: `R11G_${gapMs}`, last: 88, regular_last: 88, trade_time: recTrue - 50, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(2_000); // poll delivers pre-REC -50ms@88
        expect(chartGets).toBe(getsBefore);
        curQuote = { symbol: `R11G_${gapMs}`, last: 23, regular_last: 23, trade_time: trueServerNow() + 100, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(2_000);
        c.recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const p = posts.at(-1);
        expect(p.bars[0].high).toBe(23);
        expect(p.ticks.every((tk: any) => tk.price !== 88)).toBe(true);
        c.v.dispose();
        c.host.remove();
      }
      {
        resetSim();
        rttMs = 200;
        curBars = [{ time: wall, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 }];
        curQuote = { symbol: "R11G_SUB", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess };
        const c = await mountR11("R11G_SUB");
        sleepOS(150); // sub-threshold sleep <= 250ms while next poll also has 200ms RTT
        await vi.advanceTimersByTimeAsync(1_000);
        rttMs = 0;
        await vi.advanceTimersByTimeAsync(3_000);
        const recTrue = trueServerNow();
        c.recBtn().click();
        curQuote = { symbol: "R11G_SUB", last: 88, regular_last: 88, trade_time: recTrue - 50, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(2_000);
        c.recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const p = posts.at(-1);
        expect(p.ticks).toEqual([]);
        expect(p.bars[0].high).toBe(22);
        c.v.dispose();
        c.host.remove();
      }

      // 5) Gemini M1-R10: sleep < RTT + matching rollback keeps acrossGap = true and excludes pre-REC trade.
      {
        resetSim();
        rttMs = 1_000;
        const c = await mountR11("R11M1");
        rttMs = 0;
        sleepOS(900);
        offline = true;
        await vi.advanceTimersByTimeAsync(2_000); // observe sleep
        shiftDev(-900);
        await vi.advanceTimersByTimeAsync(2_000); // observe matching rollback
        offline = false;
        chartRttMs = 1_000;
        c.saveBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        chartRttMs = 0;
        const recTrue = trueServerNow();
        c.recBtn().click(); // true rec at recTrue -> acrossGap = true kept full [sampleMin, sampleMax] so recReversible = true!
        curQuote = { symbol: "R11M1", last: 89, regular_last: 89, trade_time: recTrue - 450, phase: "regular", session: daySess };
        await vi.advanceTimersByTimeAsync(1_500);
        c.recBtn().click();
        for (let i = 0; i < 40; i++) await Promise.resolve();
        const p = posts.at(-1);
        expect(p.ticks).toEqual([]);
        expect(p.bars[0].high).toBe(22);
        c.v.dispose();
        c.host.remove();
      }

      // 6) Gemini M2-R10 Path A & Path B: active 1m SAVE fail closed across sleep inside syncClock.
      {
        resetSim();
        const c = await mountR11("R11M2");
        sleepOS(10_000); // +10s active 1m bar
        holdChartOnce = true;
        const postsBefore = posts.length;
        c.saveBtn().click(); // starts syncClock (held)
        await vi.waitFor(() => expect(typeof releaseChart).toBe("function"));
        sleepOS(50_000); // second sleep during syncClock!
        offline = false;
        await vi.advanceTimersByTimeAsync(2_000); // normal Schwab poll sets post-sleep anchor (+63s)
        releaseChart(new Response(JSON.stringify({ error: "timeout" }), { status: 500 }));
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts.length).toBe(postsBefore); // MUST fail closed!
        c.v.dispose();
        c.host.remove();

        // Path B: rollback then sleep + matching rollback during syncClock
        resetSim();
        const c2 = await mountR11("R11M2B");
        shiftDev(-30_000);
        holdChartOnce = true;
        const postsBefore2 = posts.length;
        c2.saveBtn().click();
        await vi.waitFor(() => expect(typeof releaseChart).toBe("function"));
        sleepOS(60_000);
        document.dispatchEvent(new Event("visibilitychange"));
        await Promise.resolve();
        shiftDev(-60_000);
        await vi.advanceTimersByTimeAsync(2_000); // fresh poll in sleepEpoch 1
        releaseChart(new Response(JSON.stringify({ error: "timeout" }), { status: 500 }));
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(posts.length).toBe(postsBefore2); // MUST fail closed!
        c2.v.dispose();
        c2.host.remove();
      }

      // 7) Gemini L1-R10: freshAnchor === null + in-flight clockRefresh spanning sleep + rollback does not get reused by concurrent SAVE.
      {
        resetSim();
        rejectFirstBars = true;
        const vL = openChart({ schwab: { signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
        const hostL = document.createElement("div");
        hostL.append(vL.menus, vL.el);
        document.body.append(hostL);
        await vL.show("R11L1");
        await vi.advanceTimersByTimeAsync(10);
        rejectFirstBars = false;
        const saveL = () => [...hostL.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
        const recL = () => [...hostL.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
        holdChartOnce = true;
        recL().click(); // starts in-flight clockRefresh with freshAnchor === null (REC keeps SAVE enabled!)
        for (let i = 0; i < 20 && typeof releaseChart !== "function"; i++) await Promise.resolve();
        expect(typeof releaseChart).toBe("function");
        const getsMid = chartGets;
        sleepOS(10_000);
        document.dispatchEvent(new Event("visibilitychange"));
        shiftDev(-10_000);
        document.dispatchEvent(new Event("visibilitychange"));
        const postsBefore = posts.length;
        saveL().click(); // active snapshot SAVE must issue fresh chart GET instead of reusing stale clockRefresh
        for (let i = 0; i < 40; i++) await Promise.resolve();
        expect(chartGets).toBeGreaterThan(getsMid);
        expect(posts.length).toBe(postsBefore + 1);
        releaseChart(new Response(JSON.stringify({ error: "late" }), { status: 500 }));
        for (let i = 0; i < 20; i++) await Promise.resolve();
        recL().click();
        for (let i = 0; i < 20; i++) await Promise.resolve();
        vL.dispose();
        hostL.remove();
      }
    } finally {
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });
});

describe("Round-12 replay timing and capture fixes", () => {
  const tBase = Date.parse("2026-12-04T15:05:00.000Z"); // 10:05 NY
  const daySess = { day: "2026-12-04", trading: true, close: "16:00" };
  const wall05 = Date.UTC(2026, 11, 4, 10, 5) / 1000;
  const wall06 = Date.UTC(2026, 11, 4, 10, 6) / 1000;
  const wall07 = Date.UTC(2026, 11, 4, 10, 7) / 1000;
  const wall09 = Date.UTC(2026, 11, 4, 10, 9) / 1000;
  const makeBar05 = () => ({ time: wall05, utc: tBase / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 });
  const drain = async (n = 40, until?: () => boolean) => {
    for (let i = 0; i < n && (!until || !until()); i++) await Promise.resolve();
  };

  function makeHarness(startMs = tBase) {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    let baseMono = 20_000;
    let devShiftMs = 0;
    let sleepServerMs = 0;
    let rttMs = 0;
    let chartRttMs = 0;
    let offline = false;
    let rejectFirstBars = false;
    let holdChartOnce = false;
    let releaseChart!: (r: Response) => void;
    let holdBarsOnce = false;
    let releaseBars!: (r: Response) => void;
    let holdQuoteOnce = false;
    let releaseQuote!: (r: Response) => void;
    let chartGets = 0;
    const barsGets = new Map<string, number>();
    const mounted: Array<{ v: ReturnType<typeof chartView>; host: HTMLElement }> = [];
    let curBars: any[] = [makeBar05()];
    let curQuoteBySym = new Map<string, any>();
    const posts: any[] = [];
    const monoNow = () => baseMono + (Date.now() - startMs) - devShiftMs;
    const trueServerNow = () => startMs + (Date.now() - startMs) - devShiftMs + sleepServerMs;
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    const resetSim = () => {
      baseMono += 500_000;
      vi.setSystemTime(startMs);
      devShiftMs = 0;
      sleepServerMs = 0;
      rttMs = 0;
      chartRttMs = 0;
      offline = false;
      rejectFirstBars = false;
      holdChartOnce = false;
      releaseChart = undefined as any;
      holdBarsOnce = false;
      releaseBars = undefined as any;
      holdQuoteOnce = false;
      releaseQuote = undefined as any;
      chartGets = 0;
      barsGets.clear();
      curBars = [makeBar05()];
      curQuoteBySym.clear();
    };
    const sleepOS = (ms: number) => {
      devShiftMs += ms;
      sleepServerMs += ms;
      vi.setSystemTime(Date.now() + ms);
    };
    const shiftDev = (ms: number) => {
      devShiftMs += ms;
      vi.setSystemTime(Date.now() + ms);
    };
    vi.setSystemTime(startMs);
    opensOn = { range: "1D", size: "1m" };
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url === "/api/replays" && init?.method === "POST") {
        posts.push(JSON.parse(String(init.body)));
        return Response.json({ id: 500 + posts.length });
      }
      if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
      if (url === "/api/schwab/chart") {
        chartGets++;
        if (holdChartOnce) {
          holdChartOnce = false;
          return await new Promise<Response>((res) => (releaseChart = res));
        }
        if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
        let serverStamp = trueServerNow();
        if (chartRttMs > 0) {
          await Promise.resolve();
          const s0 = Date.now();
          vi.setSystemTime(s0 + Math.trunc(chartRttMs / 2));
          serverStamp = trueServerNow();
          vi.setSystemTime(s0 + chartRttMs);
        }
        return new Response(
          JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
          { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(serverStamp) } },
        );
      }
      if (url.startsWith("/api/market/bars") || url.startsWith("/api/schwab/quote")) {
        const u = new URL(url, "http://localhost");
        const sym = u.searchParams.get("symbol") ?? "SPY";
        if (url.startsWith("/api/market/bars")) {
          barsGets.set(sym, (barsGets.get(sym) ?? 0) + 1);
          if (holdBarsOnce) {
            holdBarsOnce = false;
            return await new Promise<Response>((res) => (releaseBars = res));
          }
        }
        if (url.startsWith("/api/schwab/quote") && holdQuoteOnce) {
          holdQuoteOnce = false;
          return await new Promise<Response>((res) => (releaseQuote = res));
        }
        if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
        let serverStamp = trueServerNow();
        if (rttMs > 0) {
          await Promise.resolve();
          const s0 = Date.now();
          vi.setSystemTime(s0 + Math.trunc(rttMs / 2));
          serverStamp = trueServerNow();
          vi.setSystemTime(s0 + rttMs);
        }
        const q = curQuoteBySym.get(sym) ?? { symbol: sym, last: 21, regular_last: 21, trade_time: startMs + 50, phase: "regular", session: daySess };
        const body = url.startsWith("/api/schwab/quote")
          ? q
          : { bars: curBars.map((b) => ({ ...b })), source: "schwab", session: daySess, read_at_utc: new Date(serverStamp).toISOString() };
        const hdrs: Record<string, string> = { "content-type": "application/json" };
        if (!rejectFirstBars || url.startsWith("/api/schwab/quote")) hdrs["x-station-now-ms"] = String(serverStamp);
        return new Response(JSON.stringify(body), { status: 200, headers: hdrs });
      }
      return Response.json({ levels: null });
    });
    const mountRaw = async (sym: string, signedIn = true, preShowAdvanceMs = 0) => {
      const v = openChart({ schwab: { signed_in: signedIn, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      mounted.push({ v, host });
      if (preShowAdvanceMs > 0) await vi.advanceTimersByTimeAsync(preShowAdvanceMs);
      const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
      const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
      return { v, host, saveBtn, recBtn, showP: v.show(sym) };
    };
    const mount = async (sym: string, signedIn = true, preShowAdvanceMs = 0) => {
      const raw = await mountRaw(sym, signedIn, preShowAdvanceMs);
      await raw.showP;
      await vi.advanceTimersByTimeAsync(10);
      await drain(20);
      return { v: raw.v, host: raw.host, saveBtn: raw.saveBtn, recBtn: raw.recBtn };
    };
    return {
      get offline() {
        return offline;
      },
      set offline(v: boolean) {
        offline = v;
      },
      get rejectFirstBars() {
        return rejectFirstBars;
      },
      set rejectFirstBars(v: boolean) {
        rejectFirstBars = v;
      },
      get holdChartOnce() {
        return holdChartOnce;
      },
      set holdChartOnce(v: boolean) {
        holdChartOnce = v;
      },
      get releaseChart() {
        return releaseChart;
      },
      set releaseChart(v: (r: Response) => void) {
        releaseChart = v;
      },
      get holdBarsOnce() {
        return holdBarsOnce;
      },
      set holdBarsOnce(v: boolean) {
        holdBarsOnce = v;
      },
      get releaseBars() {
        return releaseBars;
      },
      set releaseBars(v: (r: Response) => void) {
        releaseBars = v;
      },
      get holdQuoteOnce() {
        return holdQuoteOnce;
      },
      set holdQuoteOnce(v: boolean) {
        holdQuoteOnce = v;
      },
      get releaseQuote() {
        return releaseQuote;
      },
      set releaseQuote(v: (r: Response) => void) {
        releaseQuote = v;
      },
      get rttMs() {
        return rttMs;
      },
      set rttMs(v: number) {
        rttMs = v;
      },
      get chartRttMs() {
        return chartRttMs;
      },
      set chartRttMs(v: number) {
        chartRttMs = v;
      },
      get chartGets() {
        return chartGets;
      },
      get curBars() {
        return curBars;
      },
      set curBars(v: any[]) {
        curBars = v;
      },
      curQuoteBySym,
      barsGets,
      posts,
      trueServerNow,
      sleepOS,
      shiftDev,
      resetSim,
      mountRaw,
      mount,
      cleanup() {
        for (const item of mounted.splice(0)) {
          try {
            item.v.dispose();
          } catch {}
          try {
            item.host.remove();
          } catch {}
        }
        monoSpy.mockRestore();
        vi.useRealTimers();
        localStorage.clear();
        opensOn = DAYS;
      },
    };
  }

  it("Codex F1 & Gemini M1-R11: sibling invalidation across sleep+rollback, offline STOP, quiet IBKR, held refresh, and sub-threshold hysteresis", async () => {
    const h = makeHarness();
    try {
      // Path 1: Connected sibling B mounted at +0 rejects pre-REC +25@89 and anchors at +36 after A observes +30s sleep and -30s rollback offline.
      const a = await h.mount("R12A1");
      const b = await h.mount("R12B1");
      await vi.advanceTimersByTimeAsync(4_980); // 5/5/5 (two mounts advanced 20ms total)
      h.sleepOS(30_000); // 35/5/35
      h.offline = true;
      a.saveBtn().click();
      await drain(40, () => !a.saveBtn().disabled);
      await vi.advanceTimersByTimeAsync(500);
      h.shiftDev(-30_000); // 35.5/5.5/5.5
      a.saveBtn().click();
      await drain(40, () => !a.saveBtn().disabled);
      expect(h.posts).toHaveLength(0);

      h.offline = false;
      await vi.advanceTimersByTimeAsync(500); // 36/6/6
      b.recBtn().click();
      h.curQuoteBySym.set("R12B1", { symbol: "R12B1", last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000); // 37/7/7 poll with pre-REC +25@89
      h.curQuoteBySym.set("R12B1", { symbol: "R12B1", last: 23, regular_last: 23, trade_time: tBase + 38_000, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000); // 38/8/8 poll with +38@23
      await vi.advanceTimersByTimeAsync(2_000); // 40/10/10
      b.recBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "R12B1") && !b.saveBtn().disabled);
      const bPost = h.posts.find((p) => p.symbol === "R12B1");
      expect(bPost.bars[0].baseline.at).toBe(new Date(tBase + 36_000).toISOString());
      expect(bPost.ticks).toEqual([{ at: new Date(tBase + 38_000).toISOString(), price: 23 }]);
      expect(bPost.bars[0].high).toBe(23);
      expect(bPost.ended_at).toBe(new Date(tBase + 40_000).toISOString());
      a.v.dispose();
      a.host.remove();
      b.v.dispose();
      b.host.remove();

      // Path 2: Already-mounted active REC on sibling B fails closed on offline STOP after A observes sleep+rollback, then recovers online.
      h.resetSim();
      const a2 = await h.mount("R12A2");
      const b2 = await h.mount("R12B2");
      await vi.advanceTimersByTimeAsync(2_000);
      b2.recBtn().click();
      expect(b2.recBtn().textContent).toBe("Stop recording");
      h.offline = true;
      h.sleepOS(30_000);
      a2.saveBtn().click();
      await drain(40, () => !a2.saveBtn().disabled);
      h.shiftDev(-30_000);
      a2.saveBtn().click();
      await drain(40, () => !a2.saveBtn().disabled);
      b2.recBtn().click(); // STOP offline -> resets button immediately and fails closed in saveSetup
      await drain(40, () => !b2.saveBtn().disabled);
      expect(h.posts.filter((p) => p.symbol === "R12B2")).toHaveLength(0);
      expect(b2.recBtn().textContent).toBe("Record");
      expect(b2.host.textContent).toContain("Clock out of sync");

      h.offline = false;
      await vi.advanceTimersByTimeAsync(1_000);
      b2.recBtn().click();
      await vi.advanceTimersByTimeAsync(1_000);
      const b2StopAt = h.trueServerNow();
      b2.recBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "R12B2") && !b2.saveBtn().disabled);
      expect(h.posts.find((p) => p.symbol === "R12B2").ended_at).toBe(new Date(b2StopAt).toISOString());
      a2.v.dispose();
      a2.host.remove();
      b2.v.dispose();
      b2.host.remove();

      // Path 3: Quiet IBKR sibling B offline SAVE and REC->STOP fail closed after A sees sleep+rollback, then recover online.
      h.resetSim();
      const sa = await h.mount("R12SA");
      const ib = await h.mount("R12IB", false);
      await vi.advanceTimersByTimeAsync(5_000);
      h.sleepOS(30_000);
      sa.saveBtn().click();
      await drain(40, () => !sa.saveBtn().disabled);
      h.shiftDev(-30_000);
      sa.saveBtn().click();
      await drain(40, () => !sa.saveBtn().disabled);

      h.offline = true;
      const postsBeforeIb = h.posts.length;
      ib.saveBtn().click();
      await drain(40, () => !ib.saveBtn().disabled);
      expect(h.posts.length).toBe(postsBeforeIb);
      expect(ib.host.textContent).toContain("Clock out of sync");
      ib.recBtn().click();
      await vi.advanceTimersByTimeAsync(1_000);
      ib.recBtn().click();
      await drain(40, () => !ib.saveBtn().disabled);
      expect(h.posts.length).toBe(postsBeforeIb);
      expect(ib.host.textContent).toContain("Clock out of sync");

      h.offline = false;
      const ibSaveAt = h.trueServerNow();
      ib.saveBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "R12IB") && !ib.saveBtn().disabled);
      expect(h.posts.at(-1).ended_at).toBe(new Date(ibSaveAt).toISOString());
      ib.recBtn().click();
      await drain(10);
      await vi.advanceTimersByTimeAsync(3_000);
      const ibStopAt = h.trueServerNow();
      ib.recBtn().click();
      await drain(40, () => h.posts.filter((p) => p.symbol === "R12IB").length === 2 && !ib.saveBtn().disabled);
      expect(h.posts.at(-1).ended_at).toBe(new Date(ibStopAt).toISOString());
      sa.v.dispose();
      sa.host.remove();
      ib.v.dispose();
      ib.host.remove();

      // Path 4a & 4b (Codex F1 held SAVE and held STOP on B): wait across A's +50s sleep + -50s rollback, give B an exact poll, then fail held GET -> zero POSTs.
      for (const liveHold of [false, true]) {
        h.resetSim();
        const ha = await h.mount("R12HA");
        const hb = await h.mount("R12HB");
        await vi.advanceTimersByTimeAsync(990); // 1/1/1
        if (liveHold) hb.recBtn().click();
        await vi.advanceTimersByTimeAsync(1_000); // 2/2/2
        h.sleepOS(10_000); // 12/2/12
        h.holdChartOnce = true;
        h.releaseChart = undefined as any;
        if (liveHold) hb.recBtn().click();
        else hb.saveBtn().click();
        await drain(40, () => typeof h.releaseChart === "function");
        expect(typeof h.releaseChart).toBe("function");
        const relB = h.releaseChart;
        h.releaseChart = undefined as any;

        h.sleepOS(50_000); // 62/2/62
        h.offline = true;
        await vi.advanceTimersByTimeAsync(500); // 62.5/2.5/62.5
        ha.saveBtn().click();
        await drain(40, () => !ha.saveBtn().disabled);
        h.shiftDev(-50_000);
        await vi.advanceTimersByTimeAsync(100); // 62.6/2.6/12.6
        ha.saveBtn().click();
        await drain(40, () => !ha.saveBtn().disabled);

        h.offline = false;
        await vi.advanceTimersByTimeAsync(400); // 63/3/13 -> B exact poll
        await drain(20);
        relB(new Response(JSON.stringify({ error: "fail" }), { status: 500 }));
        await drain(40, () => !hb.saveBtn().disabled);
        expect(h.posts.filter((p) => p.symbol === "R12HB")).toHaveLength(0);
        expect(hb.host.textContent).toContain("Clock out of sync");
        ha.v.dispose();
        ha.host.remove();
        hb.v.dispose();
        hb.host.remove();
      }

      // Path 5: Sub-threshold OS drift hysteresis (+180ms sleep -> -180ms rollback -> +180ms sleep on A) invalidates sibling B without a single >250ms jump.
      h.resetSim();
      const ya = await h.mount("R12YA");
      const yb = await h.mount("R12YB");
      await vi.advanceTimersByTimeAsync(990);
      h.sleepOS(180);
      ya.saveBtn().click();
      await drain(40, () => h.posts.filter((p) => p.symbol === "R12YA").length === 1 && !ya.saveBtn().disabled);
      h.shiftDev(-180);
      ya.saveBtn().click();
      await drain(40, () => h.posts.filter((p) => p.symbol === "R12YA").length === 2 && !ya.saveBtn().disabled);
      h.sleepOS(180);
      ya.saveBtn().click();
      await drain(40, () => h.posts.filter((p) => p.symbol === "R12YA").length === 3 && !ya.saveBtn().disabled);

      h.offline = true;
      yb.saveBtn().click();
      await drain(40, () => !yb.saveBtn().disabled);
      expect(h.posts.filter((p) => p.symbol === "R12YB")).toHaveLength(0);
      expect(yb.host.textContent).toContain("Clock out of sync");
      ya.v.dispose();
      ya.host.remove();
      yb.v.dispose();
      yb.host.remove();
    } finally {
      h.cleanup();
    }
  });

  it("Gemini M2-R11: held earlier reply spanning sleep+rollback evicts higher-seq shared cache entries when receivedMono >= and < globalLastMono", async () => {
    // 2a: r1.receivedMono >= globalLastMono (STATUS_MS starts r1 cleanly before any sleep)
    const h = makeHarness(tBase - 60_000);
    try {
      const a = await h.mount("R12M2A");
      await vi.advanceTimersByTimeAsync((tBase - 10) - h.trueServerNow());
      h.holdChartOnce = true;
      h.releaseChart = undefined as any;
      await vi.advanceTimersByTimeAsync(10); // tBase: STATUS_MS fires restatus() -> r1 (seq S1)
      await drain(20, () => typeof h.releaseChart === "function");
      expect(typeof h.releaseChart).toBe("function");

      await vi.advanceTimersByTimeAsync(1_000);
      const b = await h.mount("R12SH"); // r2 (seq S2 > S1) caches R12SH in shared at high=22
      const getsAfterB = h.barsGets.get("R12SH") ?? 0;
      expect(getsAfterB).toBe(1);

      h.sleepOS(50_000); // spans sleep so r1 devRtt - monoRtt = 50_000 > 250 with r1.receivedMono >= globalLastMono
      h.curBars = [{ ...makeBar05(), high: 33 }];
      h.releaseChart(
        new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase) },
        }),
      );
      await drain(40);
      h.shiftDev(-50_000);
      await vi.advanceTimersByTimeAsync(200);
      const c = await h.mount("R12SH");
      expect(h.barsGets.get("R12SH") ?? 0).toBeGreaterThan(getsAfterB);
      c.saveBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "R12SH") && !c.saveBtn().disabled);
      expect(h.posts.at(-1).bars[0].high).toBe(33);
      a.v.dispose();
      a.host.remove();
      b.v.dispose();
      b.host.remove();
      c.v.dispose();
      c.host.remove();
    } finally {
      h.cleanup();
    }

    // 2b: r1.receivedMono < globalLastMono (r2 caches R12M2SH at high=22 before sleep; r1 headers capture receivedMono/receivedDevice spanning +50s sleep while res.json() awaits rollback + intervening mount)
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const start2b = tBase - 60_000;
    let curDevShift = 0;
    let curSleepMs = 0;
    let baseMono = 30_000;
    const monoNow = () => baseMono + (Date.now() - start2b) - curDevShift;
    const trueSrv2b = () => start2b + (Date.now() - start2b) - curDevShift + curSleepMs;
    const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
    let releaseR1Fetch!: (r: any) => void;
    let releaseR1Body!: (v: any) => void;
    let holdFirstChart = false;
    let barsCalls = 0;
    let barsHigh = 22;
    const posts: any[] = [];
    const mountedViews: Array<{ v: ReturnType<typeof chartView>; h: HTMLElement }> = [];
    try {
      vi.setSystemTime(start2b);
      opensOn = { range: "1D", size: "1m" };
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        const hdrs = { "content-type": "application/json", "x-station-now-ms": String(trueSrv2b()) };
        if (url === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return Response.json({ id: 510 });
        }
        if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
        if (url === "/api/schwab/chart") {
          if (holdFirstChart) {
            holdFirstChart = false;
            return await new Promise((res) => (releaseR1Fetch = res));
          }
          return new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
            status: 200,
            headers: hdrs,
          });
        }
        if (url.startsWith("/api/market/bars")) {
          barsCalls++;
          return new Response(JSON.stringify({ bars: [{ ...makeBar05(), high: barsHigh }], source: "schwab", session: daySess }), { status: 200, headers: hdrs });
        }
        if (url.startsWith("/api/schwab/quote")) {
          return new Response(JSON.stringify({ symbol: "R12M2B", last: 21, regular_last: 21, trade_time: start2b + 50, phase: "regular", session: daySess }), {
            status: 200,
            headers: hdrs,
          });
        }
        return Response.json({ levels: null });
      });
      const vA = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const hA = document.createElement("div");
      hA.append(vA.menus, vA.el);
      document.body.append(hA);
      mountedViews.push({ v: vA, h: hA });
      await vA.show("R12M2B");
      await drain(20);

      await vi.advanceTimersByTimeAsync(59_990);
      holdFirstChart = true;
      await vi.advanceTimersByTimeAsync(10); // STATUS_MS fires restatus() cleanly -> r1 (seq S1) at mono=90_000, Date=tBase
      await drain(20, () => typeof releaseR1Fetch === "function");
      expect(typeof releaseR1Fetch).toBe("function");

      // Mount Chart B BEFORE sleep so r2 (seq S2 > S1) caches R12M2SH in shared with high=22.
      const vB = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const hB = document.createElement("div");
      hB.append(vB.menus, vB.el);
      document.body.append(hB);
      mountedViews.push({ v: vB, h: hB });
      await vB.show("R12M2SH");
      await drain(20);
      const callsAfterB = barsCalls;

      // OS sleeps +50s; r1 HTTP headers arrive (receivedMono=90_000, receivedDevice=tBase+50_000), json() waits for releaseR1Body.
      curDevShift += 50_000;
      curSleepMs += 50_000;
      vi.setSystemTime(Date.now() + 50_000);
      releaseR1Fetch({
        ok: true,
        status: 200,
        headers: new Headers({ "content-type": "application/json", "x-station-now-ms": String(tBase) }),
        json: () => new Promise<any>((res) => (releaseR1Body = res)),
      });
      await drain(10, () => typeof releaseR1Body === "function");
      expect(typeof releaseR1Body).toBe("function");

      // Rollback -50s, advance +1s mono/dev, and mount intervening Chart D so globalLastMono = 91_000 > r1.receivedMono.
      curDevShift -= 50_000;
      vi.setSystemTime(Date.now() - 50_000 + 1_000);
      const vD = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const hD = document.createElement("div");
      hD.append(vD.menus, vD.el);
      document.body.append(hD);
      mountedViews.push({ v: vD, h: hD });
      await vD.show("R12M2OBS");
      await drain(20);
      const callsBeforeC = barsCalls;

      // Finish r1 json(), set fresh server high=44, and mount vC ("R12M2SH") -> must refetch instead of reusing pre-sleep r2!
      barsHigh = 44;
      releaseR1Body({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess });
      await drain(40);

      await vi.advanceTimersByTimeAsync(200);
      const vC = openChart({ schwab: { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess } });
      const hC = document.createElement("div");
      hC.append(vC.menus, vC.el);
      document.body.append(hC);
      mountedViews.push({ v: vC, h: hC });
      await vC.show("R12M2SH");
      await drain(20);
      expect(callsAfterB).toBeGreaterThan(0);
      expect(barsCalls).toBeGreaterThan(callsBeforeC);
      ([...hC.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement).click();
      await drain(40, () => posts.length > 0);
      expect(posts[0].bars[0].high).toBe(44);
    } finally {
      for (const m of mountedViews.splice(0)) {
        try {
          m.v.dispose();
        } catch {}
        try {
          m.h.remove();
        } catch {}
      }
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    }
  });

  it("Codex F2: crossing quote/status over 100/249/250ms sleep before & after REC and pre-poll setStaticQuote exclude pre-REC print with zero extra clock GETs", async () => {
    for (const gapMs of [100, 249, 250]) {
      for (const afterRec of [false, true]) {
        for (const viaStatus of [false, true]) {
          // For status crossing, mount at tBase - 55_000 and advance 500ms before show() so STATUS_MS fires at +5_000 while quote timer stays at +5_500.
          const h = makeHarness(viaStatus ? tBase - 55_000 : tBase);
          try {
            const sym = `R12F2_${gapMs}_${afterRec ? "after" : "before"}_${viaStatus ? "st" : "qt"}`;
            const c = await h.mount(sym, true, viaStatus ? 500 : 0);
            await vi.advanceTimersByTimeAsync((tBase + 4_990) - h.trueServerNow());
            if (viaStatus) {
              h.holdChartOnce = true;
              h.releaseChart = undefined as any;
              await vi.advanceTimersByTimeAsync(10); // tBase + 5_000 fires STATUS_MS restatus()
              await drain(20, () => typeof h.releaseChart === "function");
              expect(typeof h.releaseChart).toBe("function");
            } else {
              h.holdQuoteOnce = true;
              h.releaseQuote = undefined as any;
              await vi.advanceTimersByTimeAsync(10); // tBase + 5_000 fires quote GET
              await drain(20, () => typeof h.releaseQuote === "function");
              expect(typeof h.releaseQuote).toBe("function");
            }
            const sentStamp = tBase + 4_995;
            const tradeOffset = gapMs === 250 ? 5_200 : 5_000 + gapMs - 50; // 50ms before true REC at 5_000 + gapMs
            h.sleepOS(gapMs); // in-flight sub-threshold sleep (100 / 249 / 250 ms)
            if (afterRec) c.recBtn().click();
            await vi.advanceTimersByTimeAsync(afterRec ? 10 : 0);
            const getsAfterSleep = h.chartGets;
            if (viaStatus) {
              h.releaseChart(
                new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
                  status: 200,
                  headers: { "content-type": "application/json", "x-station-now-ms": String(sentStamp) },
                }),
              );
            } else {
              h.releaseQuote(
                new Response(JSON.stringify({ symbol: sym, last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess }), {
                  status: 200,
                  headers: { "content-type": "application/json", "x-station-now-ms": String(sentStamp) },
                }),
              );
            }
            await drain(20);
            if (!afterRec) c.recBtn().click();
            expect(h.chartGets).toBe(getsAfterSleep);

            h.curQuoteBySym.set(sym, { symbol: sym, last: 88, regular_last: 88, trade_time: tBase + tradeOffset, phase: "regular", session: daySess });
            await vi.advanceTimersByTimeAsync(1_500); // exact poll fires by +6.5s/+6.75s
            h.curQuoteBySym.set(sym, { symbol: sym, last: 23, regular_last: 23, trade_time: tBase + 7_250, phase: "regular", session: daySess });
            await vi.advanceTimersByTimeAsync(1_000); // exact poll with +7.250@23
            await vi.advanceTimersByTimeAsync(1_000); // +8.5s+
            const stopAt = h.trueServerNow();
            c.recBtn().click();
            await drain(40, () => h.posts.some((p) => p.symbol === sym) && !c.saveBtn().disabled);
            const p = h.posts.find((x) => x.symbol === sym);
            expect(p.ticks).toEqual([{ at: new Date(tBase + 7_250).toISOString(), price: 23 }]);
            expect(p.bars[0].high).toBe(23);
            expect(p.ended_at).toBe(new Date(stopAt).toISOString());
          } finally {
            h.cleanup();
          }
        }
      }
    }

    // Route 2: sleep +250ms just before REC, call setStaticQuote with unchanged +0 quote before first exact poll -> zero extra clock GETs & excludes +5.200@88.
    const h = makeHarness();
    try {
      const s = await h.mount("R12F2S");
      await vi.advanceTimersByTimeAsync(4_990); // +5.000s
      h.sleepOS(250); // 5.250/5.000/5.250
      const getsBeforeRec = h.chartGets;
      s.recBtn().click();
      await vi.advanceTimersByTimeAsync(100); // +5.350s
      s.v.setStaticQuote?.({ symbol: "R12F2S", last: 21, regular_last: 21, trade_time: tBase + 50 });
      await drain(20);
      expect(h.chartGets).toBe(getsBeforeRec); // zero extra clock GETs
      h.curQuoteBySym.set("R12F2S", { symbol: "R12F2S", last: 88, regular_last: 88, trade_time: tBase + 5_200, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(900); // +6.250s exact poll
      s.recBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "R12F2S") && !s.saveBtn().disabled);
      const ps = h.posts.find((p) => p.symbol === "R12F2S");
      expect(ps.ticks).toEqual([]);
      expect(ps.bars[0].high).toBe(22);
    } finally {
      h.cleanup();
    }
  });

  it("Codex F3: 600ms RTT + 100ms sleep (3A), rejected first bars + 100ms sleep + exact status (3B), and SAVE/STOP/dispose held refresh + 200/250ms sleep ending at +59.900 (3C)", async () => {
    // 3A: 600ms initial RTT + REC +5 + held quote (600ms RTT) with receipt+100ms@97 + 100ms sleep + STATUS_MS exact restatus -> excludes 97.
    const h3a = makeHarness(tBase - 53_800);
    try {
      h3a.rttMs = 600;
      const a = await h3a.mount("R12F3A");
      h3a.rttMs = 0;
      await vi.advanceTimersByTimeAsync((tBase + 5_000) - h3a.trueServerNow());
      expect(h3a.trueServerNow()).toBe(tBase + 5_000);
      a.recBtn().click();
      h3a.holdQuoteOnce = true;
      h3a.releaseQuote = undefined as any;
      for (let i = 0; i < 10 && typeof h3a.releaseQuote !== "function"; i++) await vi.advanceTimersByTimeAsync(200);
      await drain(20, () => typeof h3a.releaseQuote === "function");
      expect(typeof h3a.releaseQuote).toBe("function");
      const qSentAt = h3a.trueServerNow();
      await vi.advanceTimersByTimeAsync(600); // 600ms quote RTT
      h3a.releaseQuote(
        new Response(JSON.stringify({ symbol: "R12F3A", last: 97, regular_last: 97, trade_time: qSentAt + 700, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(qSentAt + 300) },
        }),
      );
      await drain(10);
      h3a.sleepOS(100); // post-receipt 100ms sleep
      await vi.advanceTimersByTimeAsync(200); // fires STATUS_MS exact restatus across post-receipt sleep
      await vi.advanceTimersByTimeAsync(1_000);
      a.recBtn().click();
      await drain(40, () => h3a.posts.some((p) => p.symbol === "R12F3A") && !a.saveBtn().disabled);
      const pa = h3a.posts.find((p) => p.symbol === "R12F3A");
      expect(pa.ticks).toEqual([]);
      expect(pa.bars[0].high).toBe(22);
    } finally {
      h3a.cleanup();
    }

    const h = makeHarness();
    try {

      // 3B: Device 15s fast, rejected initial bars (0/0/15 -> +0 at 15/0/30) and rejected first quote (15/0/30 -> +15 at 16/0/31 with +16.050@99),
      // then +100ms sleep and exact status at 16.600/0.500/31.600 -> both SAVE and REC exclude +16.050@99 (keep 22/21).
      h.resetSim();
      h.shiftDev(15_000); // 0/0/15
      h.holdBarsOnce = true;
      const rawB = await h.mountRaw("R12F3B", true);
      await drain(20, () => typeof h.releaseBars === "function");
      h.sleepOS(15_000); // 15/0/30
      h.holdQuoteOnce = true;
      h.releaseBars(
        new Response(JSON.stringify({ bars: [makeBar05()], source: "schwab", session: daySess, read_at_utc: new Date(tBase).toISOString() }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase) },
        }),
      );
      await rawB.showP;
      await drain(20, () => typeof h.releaseQuote === "function");
      h.sleepOS(1_000); // 16/0/31
      h.releaseQuote(
        new Response(JSON.stringify({ symbol: "R12F3B", last: 99, regular_last: 99, trade_time: tBase + 16_050, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 15_000) },
        }),
      );
      await drain(40);
      h.sleepOS(100); // 16.100/0/31.100
      await vi.advanceTimersByTimeAsync(500); // 16.600/0.500/31.600 exact status via visibilitychange
      document.dispatchEvent(new Event("visibilitychange"));
      await drain(20);
      rawB.saveBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "R12F3B") && !rawB.saveBtn().disabled);
      const pbSave = h.posts.find((p) => p.symbol === "R12F3B");
      expect(pbSave.bars[0].high).toBe(22);
      expect(pbSave.bars[0].close).toBe(21);
      rawB.recBtn().click();
      await vi.advanceTimersByTimeAsync(500);
      rawB.recBtn().click();
      await drain(40, () => h.posts.filter((p) => p.symbol === "R12F3B").length === 2 && !rawB.saveBtn().disabled);
      const pbRec = h.posts.filter((p) => p.symbol === "R12F3B").at(-1);
      expect(pbRec.bars[0].baseline.high).toBe(22);
      expect(pbRec.bars[0].high).toBe(22);
      expect(pbRec.ticks).toEqual([]);
      rawB.v.dispose();
      rawB.host.remove();

      // 3C: SAVE, STOP, and dispose holding refresh across 200/250ms sleep crossing 15:06:00 still end cleanly at 15:05:59.900Z.
      for (const mode of ["save", "stop", "dispose"] as const) {
        for (const sleepMs of [200, 250]) {
          h.resetSim();
          const sym = `R12F3C_${mode}_${sleepMs}`;
          const c = await h.mount(sym, false); // starts at +10ms
          if (mode !== "save") {
            await vi.advanceTimersByTimeAsync(5_000);
            c.recBtn().click();
            await drain(10);
            await vi.advanceTimersByTimeAsync(44_890); // 49.900s awake
          } else {
            await vi.advanceTimersByTimeAsync(49_890); // 49.900s awake
          }
          h.sleepOS(10_000); // 59.900/49.900/59.900 forces syncClock refresh on click
          expect(h.trueServerNow()).toBe(tBase + 59_900);
          h.holdChartOnce = true;
          h.releaseChart = undefined as any;
          if (mode === "save") c.saveBtn().click();
          else if (mode === "stop") c.recBtn().click();
          else c.v.dispose();
          await drain(20, () => typeof h.releaseChart === "function");
          expect(typeof h.releaseChart).toBe("function");
          h.sleepOS(sleepMs); // crosses 15:06:00 boundary to +60.100 or +60.150
          await vi.advanceTimersByTimeAsync(10);
          h.releaseChart(
            new Response(JSON.stringify({ signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
              status: 200,
              headers: { "content-type": "application/json", "x-station-now-ms": String(h.trueServerNow()) },
            }),
          );
          await drain(40, () => h.posts.some((p) => p.symbol === sym));
          const pc = h.posts.find((p) => p.symbol === sym);
          expect(pc.ended_at).toBe("2026-12-04T15:05:59.900Z");
          expect(pc.bars).toHaveLength(1);
          if (mode !== "dispose") c.v.dispose();
          c.host.remove();
        }
      }
    } finally {
      h.cleanup();
    }
  });

  it("Codex F4: valid pre-anchor provisional quote +14.900@31 recovers into first SAVE, second SAVE, REC baseline, and STOP without leaking payload keys", async () => {
    const h = makeHarness();
    try {
      // Case 1: First SAVE & Second SAVE recover buffered +14.900@31 from rejected first Schwab quote.
      h.shiftDev(15_000); // 0/0/15
      h.holdBarsOnce = true;
      const c = await h.mountRaw("R12F4", true);
      await drain(20, () => typeof h.releaseBars === "function");
      h.sleepOS(15_000); // 15/0/30
      h.holdQuoteOnce = true;
      h.releaseBars(
        new Response(JSON.stringify({ bars: [makeBar05()], source: "schwab", session: daySess, read_at_utc: new Date(tBase).toISOString() }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase) },
        }),
      );
      await c.showP;
      await drain(20, () => typeof h.releaseQuote === "function");
      h.sleepOS(1_000); // 16/0/31
      h.releaseQuote(
        new Response(JSON.stringify({ symbol: "R12F4", last: 31, regular_last: 31, trade_time: tBase + 14_900, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 15_000) },
        }),
      );
      await vi.advanceTimersByTimeAsync(500); // +16.500s exact

      c.saveBtn().click();
      await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
      expect(h.posts[0].bars[0].high).toBe(31);
      expect(h.posts[0].bars[0].close).toBe(31);
      expect(h.posts[0].ended_at).toBe("2026-12-04T15:05:16.500Z");
      expect(Object.keys(h.posts[0]).sort()).toEqual(["bar_size", "bars", "capture_mode", "ended_at", "source", "started_at", "symbol", "ticks"]);

      c.saveBtn().click();
      await drain(40, () => h.posts.length >= 2 && !c.saveBtn().disabled);
      expect(h.posts[1].bars[0].high).toBe(31);
      expect(h.posts[1].bars[0].close).toBe(31);
      c.v.dispose();
      c.host.remove();

      // Case 2: Separate chart REC at +16.500 recovers +14.900@31 baseline, keeps +17@23 tick, STOP at +17.500.
      h.resetSim();
      h.shiftDev(15_000);
      h.holdBarsOnce = true;
      const c2 = await h.mountRaw("R12F4B", true);
      await drain(20, () => typeof h.releaseBars === "function");
      h.sleepOS(15_000);
      h.holdQuoteOnce = true;
      h.releaseBars(
        new Response(JSON.stringify({ bars: [makeBar05()], source: "schwab", session: daySess, read_at_utc: new Date(tBase).toISOString() }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase) },
        }),
      );
      await c2.showP;
      await drain(20, () => typeof h.releaseQuote === "function");
      h.sleepOS(1_000);
      h.releaseQuote(
        new Response(JSON.stringify({ symbol: "R12F4B", last: 31, regular_last: 31, trade_time: tBase + 14_900, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 15_000) },
        }),
      );
      await vi.advanceTimersByTimeAsync(500); // +16.500s
      c2.recBtn().click();
      h.curQuoteBySym.set("R12F4B", { symbol: "R12F4B", last: 23, regular_last: 23, trade_time: tBase + 17_000, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000); // +17.500s
      c2.recBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "R12F4B") && !c2.saveBtn().disabled);
      const pf4 = h.posts.find((p) => p.symbol === "R12F4B");
      expect(pf4.bars[0].baseline.high).toBe(31);
      expect(pf4.bars[0].baseline.close).toBe(31);
      expect(pf4.bars[0].high).toBe(31);
      expect(pf4.ticks).toEqual([{ at: "2026-12-04T15:05:17.000Z", price: 23 }]);
      expect(pf4.ended_at).toBe("2026-12-04T15:05:17.500Z");

      // Case 3: Held STOP syncClock (triggered by prior sleepOS) excludes post-click +19.100@95 arriving while refresh waits.
      h.sleepOS(500); // +18.000s
      c2.recBtn().click();
      await drain(20);
      await vi.advanceTimersByTimeAsync(500); // +18.500s
      h.sleepOS(500); // +19.000s -> sleep gap forces STOP syncClock
      const stopAt3 = h.trueServerNow();
      h.holdChartOnce = true;
      h.releaseChart = undefined as any;
      c2.recBtn().click();
      await drain(20, () => typeof h.releaseChart === "function");
      expect(typeof h.releaseChart).toBe("function");
      c2.v.setStaticQuote?.({ symbol: "R12F4B", last: 95, regular_last: 95, trade_time: tBase + 19_100 });
      await vi.advanceTimersByTimeAsync(200);
      h.releaseChart(
        new Response(JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(h.trueServerNow()) },
        }),
      );
      await drain(40, () => h.posts.filter((p) => p.symbol === "R12F4B").length === 2 && !c2.saveBtn().disabled);
      const pf4c = h.posts.filter((p) => p.symbol === "R12F4B").at(-1);
      expect(pf4c.bars[0].high).toBe(31);
      expect(pf4c.ticks).toEqual([]);
      expect(pf4c.ended_at).toBe(new Date(stopAt3).toISOString());
      c2.v.dispose();
      c2.host.remove();
    } finally {
      h.cleanup();
    }
  });

  it("Codex F5: preserves omitted interior minute candles across refresh, repeated SAVE, and REC while accepting explicit corrections without synthesizing empty gaps", async () => {
    const h = makeHarness();
    try {
      await vi.advanceTimersByTimeAsync(9_000); // mount at +9s so 60s ticks land cleanly at +69s, +129s, +189s, +249s
      const c = await h.mount("R12F5");
      const bar05Corrected = { time: wall05, utc: tBase / 1000, open: 20, high: 25, low: 19, close: 21, volume: 100 };
      const bar07 = { time: wall07, utc: (tBase + 120_000) / 1000, open: 22, high: 24, low: 21, close: 23, volume: 150 };
      const bar06Explicit = { time: wall06, utc: (tBase + 60_000) / 1000, open: 27, high: 28, low: 26, close: 28, volume: 220 };
      const bar09 = { time: wall09, utc: (tBase + 240_000) / 1000, open: 25, high: 26, low: 24, close: 25.5, volume: 110 };

      // Advance to +68s -> quote poll records +68@29 into minute 15:06.
      await vi.advanceTimersByTimeAsync(58_990); // +68.000s
      h.curQuoteBySym.set("R12F5", { symbol: "R12F5", last: 29, regular_last: 29, trade_time: tBase + 68_000, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(500);

      // Update server bars for +129s tick: returns [bar05Corrected, bar07] OMITTING interior 15:06.
      h.curBars = [bar05Corrected, bar07];
      await vi.advanceTimersByTimeAsync(60_510); // +129.010s (tick fires at +129.000s)
      await drain(20);

      // 1) Immediate SAVE retains sorted [15:05(high 25), 15:06(high 29), 15:07].
      c.saveBtn().click();
      await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
      expect(h.posts[0].bars.map((b: any) => b.time)).toEqual(["2026-12-04T15:05:00.000Z", "2026-12-04T15:06:00.000Z", "2026-12-04T15:07:00.000Z"]);
      expect(h.posts[0].bars[0].high).toBe(25);
      expect(h.posts[0].bars[1].high).toBe(29);

      // 2) Repeated +68@29 quote + SAVE still keeps sorted [15:05, 15:06(29), 15:07].
      c.v.setStaticQuote?.({ symbol: "R12F5", last: 29, regular_last: 29, trade_time: tBase + 68_000 });
      c.saveBtn().click();
      await drain(40, () => h.posts.length >= 2 && !c.saveBtn().disabled);
      expect(h.posts[1].bars.map((b: any) => b.time)).toEqual(["2026-12-04T15:05:00.000Z", "2026-12-04T15:06:00.000Z", "2026-12-04T15:07:00.000Z"]);
      expect(h.posts[1].bars[1].high).toBe(29);

      // 3) New REC + STOP still keeps sorted [15:05, 15:06(29), 15:07].
      c.recBtn().click();
      await vi.advanceTimersByTimeAsync(2_000); // +131.010s
      c.recBtn().click();
      await drain(40, () => h.posts.length >= 3 && !c.saveBtn().disabled);
      expect(h.posts[2].bars.map((b: any) => b.time)).toEqual(["2026-12-04T15:05:00.000Z", "2026-12-04T15:06:00.000Z", "2026-12-04T15:07:00.000Z"]);
      expect(h.posts[2].bars[1].high).toBe(29);

      // 4) Explicit 15:06 server correction (close/high 28) AND gap to 15:09 (omitting 15:08 with no trade) replaces 15:06 without synthesizing 15:08.
      h.curQuoteBySym.set("R12F5", { symbol: "R12F5", last: 25.5, regular_last: 25.5, trade_time: tBase + 245_000, phase: "regular", session: daySess });
      h.curBars = [bar05Corrected, bar06Explicit, bar07, bar09];
      await vi.advanceTimersByTimeAsync(118_000); // +249.010s (tick fires at +249.000s)
      await drain(20);
      c.saveBtn().click();
      await drain(40, () => h.posts.length >= 4 && !c.saveBtn().disabled);
      expect(h.posts[3].bars.map((b: any) => b.time)).toEqual([
        "2026-12-04T15:05:00.000Z",
        "2026-12-04T15:06:00.000Z",
        "2026-12-04T15:07:00.000Z",
        "2026-12-04T15:09:00.000Z",
      ]);
      expect(h.posts[3].bars[1].high).toBe(28);
      expect(h.posts[3].bars[1].close).toBe(28);
      c.v.dispose();
      c.host.remove();
    } finally {
      h.cleanup();
    }
  });
});

const r13Base = Date.parse("2026-12-04T15:05:00.000Z"); // 10:05 NY
const r13DaySess = { day: "2026-12-04", trading: true, close: "16:00" };
const r13Wall05 = Date.UTC(2026, 11, 4, 10, 5) / 1000;
const r13Wall06 = Date.UTC(2026, 11, 4, 10, 6) / 1000;
const r13Wall07 = Date.UTC(2026, 11, 4, 10, 7) / 1000;
const r13Wall09 = Date.UTC(2026, 11, 4, 10, 9) / 1000;
const makeR13Bar05 = () => ({ time: r13Wall05, utc: r13Base / 1000, open: 20, high: 22, low: 19, close: 21, volume: 100 });
const r13AsDetail = (p: any) => ({
  ...p,
  id: 1,
  title: "",
  grade: "A",
  tags: [],
  stream_safe: true,
  trade_id: null,
  executions: [],
  notes: [],
  drawings: [],
  news: [],
});
const r13Drain = async (n = 40, until?: () => boolean) => {
  for (let i = 0; i < n && (!until || !until()); i++) await Promise.resolve();
};

function makeDeferredJson(payload: any, stamp?: number) {
  let release!: () => void;
  let bodyPending = false;
  const res = {
    ok: true,
    status: 200,
    headers: new Headers({
      "content-type": "application/json",
      ...(stamp !== undefined ? { "x-station-now-ms": String(stamp) } : {}),
    }),
    json: () => {
      bodyPending = true;
      return new Promise<any>((resolve) => {
        release = () => resolve(payload);
      });
    },
  } as unknown as Response;
  return {
    res,
    isBodyPending: () => bodyPending,
    release: () => release(),
  };
}

function makeR13Harness(startMs = r13Base, cfg: { offers?: [string, string][]; session?: { day: string; trading: boolean; close: string } } = {}) {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
  let baseMono = 20_000;
  let devShiftMs = 0;
  let sleepServerMs = 0;
  let rttMs = 0;
  let rttMode: "midpoint" | "send" | "receipt" = "midpoint";
  let chartRttMs: number | null = null;
  let quoteRttMs: number | null = null;
  let offline = false;
  let rejectFirstBars = false;
  let rejectQuoteHeader = false;
  let useDateHeader = false;
  const omitHeaderSyms = new Set<string>();
  let holdChartFetch = false;
  let holdBarsFetch = false;
  let holdQuoteFetch = false;
  const holdQuoteSyms = new Set<string>();
  const failQuoteSyms = new Set<string>();
  const chartFetches: Array<(r: Response) => void> = [];
  const barsFetches: Array<(r: Response) => void> = [];
  const quoteFetches: Array<{ sym: string; resolve: (r: Response) => void }> = [];
  let chartGets = 0;
  const barsGets = new Map<string, number>();
  const quoteGets = new Map<string, number>();
  const mounted: Array<{ v: ReturnType<typeof chartView>; host: HTMLElement }> = [];
  let curBars: any[] = [makeR13Bar05()];
  let curSession = cfg.session ?? r13DaySess;
  const offers = cfg.offers ?? [["1m", "1 D"]];
  const curQuoteBySym = new Map<string, any>();
  const posts: any[] = [];
  const monoNow = () => baseMono + (Date.now() - startMs) - devShiftMs;
  const trueServerNow = () => startMs + (Date.now() - startMs) - devShiftMs + sleepServerMs;
  const monoSpy = vi.spyOn(performance, "now").mockImplementation(monoNow);
  const sleepOS = (ms: number) => {
    devShiftMs += ms;
    sleepServerMs += ms;
    vi.setSystemTime(Date.now() + ms);
  };
  const shiftDev = (ms: number) => {
    devShiftMs += ms;
    vi.setSystemTime(Date.now() + ms);
  };
  const shiftServer = (ms: number) => {
    sleepServerMs += ms;
  };
  const clockHeaders = (stamp: number, omit = false): Record<string, string> => {
    const h: Record<string, string> = { "content-type": "application/json" };
    if (!omit) {
      if (useDateHeader) h.date = new Date(Math.floor(stamp / 1000) * 1000).toUTCString();
      else h["x-station-now-ms"] = String(stamp);
    }
    return h;
  };
  const applySimulatedRtt = async (effRtt: number): Promise<number> => {
    let stamp = trueServerNow();
    if (effRtt > 0) {
      await Promise.resolve();
      const s0 = Date.now();
      if (rttMode === "send") stamp = trueServerNow();
      else if (rttMode === "midpoint") {
        vi.setSystemTime(s0 + Math.trunc(effRtt / 2));
        stamp = trueServerNow();
      }
      vi.setSystemTime(s0 + effRtt);
      if (rttMode === "receipt") stamp = trueServerNow();
    }
    return stamp;
  };
  vi.setSystemTime(startMs);
  opensOn = { range: "1D", size: "1m" };
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    if (url === "/api/replays" && init?.method === "POST") {
      posts.push(JSON.parse(String(init.body)));
      return Response.json({ id: 700 + posts.length });
    }
    if (url.startsWith("/api/drawings")) return Response.json({ drawings: [] });
    if (url === "/api/schwab/chart") {
      chartGets++;
      if (holdChartFetch) {
        return await new Promise<Response>((res) => chartFetches.push(res));
      }
      if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
      const stamp = await applySimulatedRtt(chartRttMs ?? rttMs);
      return new Response(
        JSON.stringify({ signed_in: true, offers, ext: false, offers_src: "test", safe: false, phase: "regular", session: curSession }),
        { status: 200, headers: clockHeaders(stamp, false) },
      );
    }
    if (url.startsWith("/api/market/bars") || url.startsWith("/api/schwab/quote")) {
      const u = new URL(url, "http://localhost");
      const sym = u.searchParams.get("symbol") ?? "SPY";
      if (url.startsWith("/api/market/bars")) {
        barsGets.set(sym, (barsGets.get(sym) ?? 0) + 1);
        if (holdBarsFetch) {
          return await new Promise<Response>((res) => barsFetches.push(res));
        }
      }
      if (url.startsWith("/api/schwab/quote")) {
        quoteGets.set(sym, (quoteGets.get(sym) ?? 0) + 1);
        if (holdQuoteSyms.has(sym) || (holdQuoteFetch && holdQuoteSyms.size === 0)) {
          return await new Promise<Response>((res) => quoteFetches.push({ sym, resolve: res }));
        }
        if (failQuoteSyms.has(sym)) return new Response(JSON.stringify({ error: "quote failed" }), { status: 500 });
      }
      if (offline) return new Response(JSON.stringify({ error: "offline" }), { status: 500 });
      const stamp = await applySimulatedRtt(url.startsWith("/api/schwab/quote") ? (quoteRttMs ?? rttMs) : rttMs);
      const q = curQuoteBySym.get(sym) ?? { symbol: sym, last: 21, regular_last: 21, trade_time: r13Base + 50, phase: "regular", session: curSession };
      const body = url.startsWith("/api/schwab/quote")
        ? q
        : { bars: curBars.map((b) => ({ ...b })), source: "schwab", session: curSession, read_at_utc: new Date(stamp).toISOString() };
      const omitHdr = omitHeaderSyms.has(sym) || (url.startsWith("/api/market/bars") ? rejectFirstBars : rejectQuoteHeader);
      return new Response(JSON.stringify(body), { status: 200, headers: clockHeaders(stamp, omitHdr) });
    }
    return Response.json({ levels: null });
  });

  const mountRaw = async (sym: string, signedIn = true, offersOverride: [string, string][] = offers) => {
    const v = openChart({ schwab: { signed_in: signedIn, offers: offersOverride, ext: false, offers_src: "test", safe: false, phase: "regular", session: curSession } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    mounted.push({ v, host });
    const saveBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
    const recBtn = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Record" || b.textContent === "Stop recording") as HTMLButtonElement;
    return { v, host, saveBtn, recBtn, showP: v.show(sym) };
  };
  const mount = async (sym: string, signedIn = true, offersOverride?: [string, string][]) => {
    const raw = await mountRaw(sym, signedIn, offersOverride);
    await raw.showP;
    await vi.advanceTimersByTimeAsync(10);
    await r13Drain(20);
    return { v: raw.v, host: raw.host, saveBtn: raw.saveBtn, recBtn: raw.recBtn };
  };
  return {
    get offline() {
      return offline;
    },
    set offline(v: boolean) {
      offline = v;
    },
    get rttMs() {
      return rttMs;
    },
    set rttMs(v: number) {
      rttMs = v;
    },
    get rttMode() {
      return rttMode;
    },
    set rttMode(v: "midpoint" | "send" | "receipt") {
      rttMode = v;
    },
    get chartRttMs() {
      return chartRttMs;
    },
    set chartRttMs(v: number | null) {
      chartRttMs = v;
    },
    get quoteRttMs() {
      return quoteRttMs;
    },
    set quoteRttMs(v: number | null) {
      quoteRttMs = v;
    },
    get rejectFirstBars() {
      return rejectFirstBars;
    },
    set rejectFirstBars(v: boolean) {
      rejectFirstBars = v;
    },
    get rejectQuoteHeader() {
      return rejectQuoteHeader;
    },
    set rejectQuoteHeader(v: boolean) {
      rejectQuoteHeader = v;
    },
    get useDateHeader() {
      return useDateHeader;
    },
    set useDateHeader(v: boolean) {
      useDateHeader = v;
    },
    get holdChartFetch() {
      return holdChartFetch;
    },
    set holdChartFetch(v: boolean) {
      holdChartFetch = v;
    },
    get holdBarsFetch() {
      return holdBarsFetch;
    },
    set holdBarsFetch(v: boolean) {
      holdBarsFetch = v;
    },
    get holdQuoteFetch() {
      return holdQuoteFetch;
    },
    set holdQuoteFetch(v: boolean) {
      holdQuoteFetch = v;
    },
    get curBars() {
      return curBars;
    },
    set curBars(v: any[]) {
      curBars = v;
    },
    get curSession() {
      return curSession;
    },
    set curSession(v: { day: string; trading: boolean; close: string }) {
      curSession = v;
    },
    get chartGets() {
      return chartGets;
    },
    chartFetches,
    barsFetches,
    quoteFetches,
    holdQuoteSyms,
    failQuoteSyms,
    omitHeaderSyms,
    curQuoteBySym,
    barsGets,
    quoteGets,
    posts,
    trueServerNow,
    sleepOS,
    shiftDev,
    shiftServer,
    mountRaw,
    mount,
    cleanup() {
      for (const item of mounted.splice(0)) {
        try {
          item.v.dispose();
        } catch {}
        try {
          item.host.remove();
        } catch {}
      }
      monoSpy.mockRestore();
      vi.useRealTimers();
      localStorage.clear();
      opensOn = DAYS;
    },
  };
}

describe("Round-13 replay timing and capture fixes", () => {
  const tBase = r13Base;
  const daySess = r13DaySess;
  const wall05 = r13Wall05;
  const wall06 = r13Wall06;
  const wall07 = r13Wall07;
  const wall09 = r13Wall09;
  const asDetail = r13AsDetail;
  const drain = r13Drain;

  it("Codex F1: header receipt prevents negative rollback step from hiding earlier 30s sleep while JSON is pending across status/quote GETs and preserves backward-only control", async () => {
    const cases: Array<{ viaQuote: boolean; negResidualMs: number; bodyBeforeRollback: boolean }> = [
      { viaQuote: false, negResidualMs: -300, bodyBeforeRollback: false },
      { viaQuote: false, negResidualMs: -260, bodyBeforeRollback: false },
      { viaQuote: false, negResidualMs: -260, bodyBeforeRollback: true },
      { viaQuote: true, negResidualMs: -300, bodyBeforeRollback: false },
      { viaQuote: true, negResidualMs: -260, bodyBeforeRollback: true },
    ];
    for (const { viaQuote, negResidualMs, bodyBeforeRollback } of cases) {
      const h = makeR13Harness(viaQuote ? tBase : tBase - 60_000);
      try {
        if (!viaQuote) await vi.advanceTimersByTimeAsync(1_000); // A STATUS_MS fires at tBase + 1_000
        const a = await h.mount("R13F1A");
        await vi.advanceTimersByTimeAsync(190); // B STATUS_MS at tBase + 1_200
        const b = await h.mount("R13F1B");
        await vi.advanceTimersByTimeAsync((tBase + 980) - Date.now());
        if (viaQuote) h.holdQuoteFetch = true;
        else h.holdChartFetch = true;
        await vi.advanceTimersByTimeAsync(30); // +1.010s: A sends status or quote GET at +1.000s
        await drain(20, () => (viaQuote ? h.quoteFetches.some((x) => x.sym === "R13F1A") : h.chartFetches.length > 0));
        const aResolve = viaQuote ? h.quoteFetches.find((x) => x.sym === "R13F1A")!.resolve : h.chartFetches.shift()!;
        h.holdQuoteFetch = false;
        h.holdChartFetch = false;

        await vi.advanceTimersByTimeAsync(90); // +1.100s
        h.sleepOS(30_000); // 31.100 / 1.100 / 31.100
        const dA = makeDeferredJson(
          viaQuote
            ? { symbol: "R13F1A", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess }
            : { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess },
          tBase + 1_050,
        );
        aResolve(dA.res);
        await drain(10, () => dA.isBodyPending());
        expect(dA.isBodyPending()).toBe(true);

        if (bodyBeforeRollback) {
          dA.release();
          await drain(20);
        }

        h.shiftDev(-30_000 + negResidualMs); // negative residual just beyond 250ms (-300ms / -260ms)
        h.holdChartFetch = !viaQuote;
        h.offline = viaQuote;
        await vi.advanceTimersByTimeAsync(110); // +1.210s mono: B's intervening GET fires and observes rollback while A body is pending
        await drain(20);

        if (!bodyBeforeRollback) {
          dA.release();
          await drain(20);
        }

        // Complete or resolve B's held status GET as offline failure so B's subsequent REC relies on A's bumped sleepEpoch.
        while (h.chartFetches.length > 0) {
          h.chartFetches.shift()!(new Response(JSON.stringify({ error: "offline" }), { status: 500 }));
        }
        h.holdChartFetch = false;
        h.offline = false;
        await vi.advanceTimersByTimeAsync(4_790); // +36.000s server / +6.000s mono
        const recAt = h.trueServerNow();
        expect(recAt).toBe(tBase + 36_000);
        b.recBtn().click();
        await drain(20);

        h.curQuoteBySym.set("R13F1B", { symbol: "R13F1B", last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_000); // +37s: pre-REC +25@89
        h.curQuoteBySym.set("R13F1B", { symbol: "R13F1B", last: 23, regular_last: 23, trade_time: tBase + 38_000, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_000); // +38s: valid +38@23
        await vi.advanceTimersByTimeAsync(2_000); // +40s
        b.recBtn().click();
        await drain(40, () => h.posts.some((p) => p.symbol === "R13F1B") && !b.saveBtn().disabled);

        const p = h.posts.find((x) => x.symbol === "R13F1B");
        expect(p.bars[0].baseline.at).toBe(new Date(tBase + 36_000).toISOString());
        expect(p.ticks).toEqual([{ at: new Date(tBase + 38_000).toISOString(), price: 23 }]);
        expect(p.bars[0].high).toBe(23);
        expect(p.ended_at).toBe(new Date(tBase + 40_000).toISOString());

        const stops = buildTimeline(p.bars, p.ticks, p.bar_size, Date.parse(p.ended_at));
        for (const s of stops) {
          const st = stateAt(asDetail(p), s, true);
          expect(st.visibleBars[0].high).toBeLessThanOrEqual(23);
        }
        a.v.dispose();
        b.v.dispose();
      } finally {
        h.cleanup();
      }
    }

    // Backward-only offline control (-260ms and -30s) still succeeds offline.
    for (const backMs of [-260, -30_000]) {
      const h = makeR13Harness(tBase);
      try {
        const c = await h.mount("R13F1BK");
        await vi.advanceTimersByTimeAsync(2_000);
        h.shiftDev(backMs);
        h.offline = true;
        c.saveBtn().click();
        await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
        expect(h.posts).toHaveLength(1);
        expect(h.posts[0].ended_at).toBe(new Date(h.trueServerNow()).toISOString());
      } finally {
        h.cleanup();
      }
    }
  }, 20_000);

  it("Codex F2: header receipt preserves <=250ms sleep across delayed JSON + rollback + second observer in REC, 600ms RTT, rejected init, and +59.9s SAVE/STOP/dispose", async () => {
    // Part A: 100/200/249/250ms sleep on A's status/quote with delayed JSON past rollback & B's net-0 GET -> 0 extra GETs and excludes pre-REC @89.
    for (const gapMs of [100, 200, 249, 250]) {
      const h = makeR13Harness(tBase - 60_000);
      try {
        await vi.advanceTimersByTimeAsync(1_000); // -59_000
        const a = await h.mount("R13F2A");
        await vi.advanceTimersByTimeAsync(190); // -58_800
        const b = await h.mount("R13F2B");
        await vi.advanceTimersByTimeAsync((tBase + 980) - Date.now());
        h.holdChartFetch = true;
        await vi.advanceTimersByTimeAsync(30); // +1.010s: A status GET at +1.000s
        await drain(20, () => h.chartFetches.length > 0);
        const aResolve = h.chartFetches.shift()!;
        h.holdChartFetch = false;

        await vi.advanceTimersByTimeAsync(90); // +1.100s
        h.sleepOS(gapMs); // 1.100+gap / 1.100 / 1.100+gap
        const dA = makeDeferredJson(
          { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess },
          tBase + 1_050,
        );
        aResolve(dA.res);
        await drain(10, () => dA.isBodyPending());

        h.shiftDev(-gapMs); // 1.100+gap / 1.100 / 1.100
        await vi.advanceTimersByTimeAsync(100); // 1.200+gap / 1.200 / 1.200 -> B STATUS_MS observes net-0
        await drain(20);
        dA.release();
        await drain(20);

        await vi.advanceTimersByTimeAsync(4_800); // 6.000+gap / 6.000 / 6.000
        const recTrue = h.trueServerNow();
        const getsBefore = h.chartGets;
        b.recBtn().click();
        expect(h.chartGets).toBe(getsBefore); // zero extra syncClock GETs!

        h.curQuoteBySym.set("R13F2B", { symbol: "R13F2B", last: 89, regular_last: 89, trade_time: recTrue - 50, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_200);
        const validAt = recTrue + 1_500;
        h.curQuoteBySym.set("R13F2B", { symbol: "R13F2B", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(2_000);
        const stopAt = h.trueServerNow();
        b.recBtn().click();
        await drain(40, () => h.posts.some((p) => p.symbol === "R13F2B") && !b.saveBtn().disabled);
        const pb = h.posts.find((p) => p.symbol === "R13F2B");
        expect(pb.ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
        expect(pb.bars[0].high).toBe(23);
        expect(pb.ended_at).toBe(new Date(stopAt).toISOString());
        a.v.dispose();
      } finally {
        h.cleanup();
      }
    }

    // Part B: 600ms initial RTT, REC +5, +6.299@97 at +6.199, 100ms sleep delayed body + rollback -> excludes 97 (high=22, ticks=[]).
    const hB = makeR13Harness(tBase - 60_000);
    try {
      await vi.advanceTimersByTimeAsync(6_199); // tBase - 53_801
      const aCreated = Date.now();
      const a = await hB.mount("R13F2_6A");
      await vi.advanceTimersByTimeAsync(tBase - 53_700 - Date.now());
      const tBeforeB = Date.now();
      hB.rttMs = 600;
      const b = await hB.mount("R13F2_6B");
      hB.rttMs = 0;
      const rttShiftMs = 1_200; // bars (600ms) + initial quote (600ms) shifted Date.now() without advancing fake-timer ticks
      const aStatAt = aCreated + 60_000 + rttShiftMs;
      const bStatAt = tBeforeB + 60_000 + rttShiftMs;
      const futureAt = aStatAt + 100;

      await vi.advanceTimersByTimeAsync((tBase + 5_000) - Date.now());
      b.recBtn().click();
      await vi.advanceTimersByTimeAsync((aStatAt - 1) - Date.now());
      hB.holdChartFetch = true;
      await vi.advanceTimersByTimeAsync(1); // aStatAt -> A's STATUS_MS fires & is held
      expect(Date.now()).toBe(aStatAt);
      b.v.setStaticQuote?.({ symbol: "R13F2_6B", last: 97, regular_last: 97, trade_time: futureAt });
      await drain(20, () => hB.chartFetches.length > 0);
      const aRes6 = hB.chartFetches.shift()!;
      hB.holdChartFetch = false;

      hB.sleepOS(100);
      const d6 = makeDeferredJson(
        { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess },
        aStatAt,
      );
      aRes6(d6.res);
      await drain(10, () => d6.isBodyPending());

      hB.shiftDev(-100);
      await vi.advanceTimersByTimeAsync(Math.max(1, bStatAt - Date.now())); // B STATUS_MS completes cleanly
      await drain(20);
      d6.release();
      await drain(20);
      await vi.advanceTimersByTimeAsync(1_000);
      b.recBtn().click();
      await drain(40, () => hB.posts.some((p) => p.symbol === "R13F2_6B") && !b.saveBtn().disabled);
      const p6 = hB.posts.find((p) => p.symbol === "R13F2_6B");
      expect(p6.ticks).toEqual([]);
      expect(p6.bars[0].high).toBe(22);
      a.v.dispose();
    } finally {
      hB.cleanup();
    }

    // Part C: Rejected initial bars & quote, +16.050@99 received +16, 100ms sleep delayed body + rollback -> SAVE keeps 22/21.
    const hC = makeR13Harness(tBase - 60_000);
    try {
      await vi.advanceTimersByTimeAsync(16_000); // tBase - 44_000 -> A STATUS_MS at tBase + 16_000
      const a = await hC.mount("R13F2_CA");
      const c = await hC.mount("R13F2_CC"); // C STATUS_MS shortly after A
      await vi.advanceTimersByTimeAsync((tBase - 1) - Date.now());
      hC.omitHeaderSyms.add("R13F2_CB");
      hC.curQuoteBySym.set("R13F2_CB", { symbol: "R13F2_CB", last: 21, regular_last: 21, trade_time: tBase - 50, phase: "regular", session: daySess });
      const b = await hC.mount("R13F2_CB");

      await vi.advanceTimersByTimeAsync((tBase + 15_999) - Date.now());
      hC.holdChartFetch = true;
      await vi.advanceTimersByTimeAsync(1); // +16.000s A STATUS_MS
      await drain(20, () => hC.chartFetches.length > 0);
      const aResC = hC.chartFetches.shift()!;
      hC.holdChartFetch = false;

      // Deliver +16.050@99 at +16.000 (while B is unanchored), then 100ms sleep -> headers -> rollback -> C status -> finish A body -> SAVE.
      b.v.setStaticQuote?.({ symbol: "R13F2_CB", last: 99, regular_last: 99, trade_time: tBase + 16_050 });
      hC.sleepOS(100);
      const dC = makeDeferredJson(
        { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess },
        tBase + 16_000,
      );
      aResC(dC.res);
      await drain(10, () => dC.isBodyPending());
      hC.shiftDev(-100);
      await vi.advanceTimersByTimeAsync(15); // C STATUS_MS exact clock
      await drain(20);
      dC.release();
      await drain(20);
      b.saveBtn().click();
      await drain(40, () => hC.posts.some((p) => p.symbol === "R13F2_CB") && !b.saveBtn().disabled);
      const pc = hC.posts.find((p) => p.symbol === "R13F2_CB");
      expect(pc.bars[0].high).toBe(22);
      expect(pc.bars[0].close).toBe(21);
      a.v.dispose();
      c.v.dispose();
    } finally {
      hC.cleanup();
    }

    // Part D: Held SAVE/STOP/dispose at +59.900 + A's delayed-body quote across 200/250ms sleep + rollback -> all end at +59.900Z.
    for (const mode of ["save", "stop", "dispose"] as const) {
      for (const sleepMs of [200, 250]) {
        const hD = makeR13Harness(tBase - 10_090);
        try {
          const a = await hD.mount("R13F2_DA", true); // A pollQuote/STATUS_MS at +49.910s after tBase
          const d = await hD.mount("R13F2_DD", true); // D STATUS_MS at +49.920s after tBase
          await vi.advanceTimersByTimeAsync(tBase - Date.now());
          const b = await hD.mount(`R13F2_D_${mode}_${sleepMs}`, false);
          if (mode !== "save") {
            await vi.advanceTimersByTimeAsync(5_000);
            b.recBtn().click();
            await drain(10);
            await vi.advanceTimersByTimeAsync(44_890); // 49.900s awake
          } else {
            await vi.advanceTimersByTimeAsync(49_890); // 49.900s awake
          }
          hD.sleepOS(10_000); // 59.900 / 49.900 / 59.900
          expect(hD.trueServerNow()).toBe(tBase + 59_900);
          hD.holdQuoteFetch = true;
          hD.holdChartFetch = true;
          let mutations: MutationRecord[] = [];
          const obs = new MutationObserver((recs) => mutations.push(...recs));
          if (mode === "save") b.saveBtn().click();
          else if (mode === "stop") b.recBtn().click();
          else {
            b.host.remove();
            b.v.dispose();
            obs.observe(b.host, { attributes: true, childList: true, subtree: true, characterData: true });
          }
          await drain(20, () => hD.chartFetches.length > 0);
          const bSync = hD.chartFetches.shift()!;
          await vi.advanceTimersByTimeAsync(10); // mono 49.910 -> A's quote poll fires & is held
          await drain(20, () => hD.quoteFetches.some((x) => x.sym === "R13F2_DA"));
          const aQ = hD.quoteFetches.find((x) => x.sym === "R13F2_DA")!;
          hD.holdQuoteFetch = false;
          hD.sleepOS(sleepMs);
          const dQ = makeDeferredJson(
            { symbol: "R13F2_DA", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess },
            tBase + 59_902,
          );
          aQ.resolve(dQ.res);
          await drain(10, () => dQ.isBodyPending());

          hD.shiftDev(-sleepMs);
          hD.holdChartFetch = false;
          await vi.advanceTimersByTimeAsync(15); // mono 49.925 -> D's STATUS_MS completes cleanly!
          await drain(20);
          dQ.release();
          await drain(20);
          bSync(
            new Response(
              JSON.stringify({ signed_in: false, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
              { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(hD.trueServerNow()) } },
            ),
          );
          while (hD.chartFetches.length > 0) {
            hD.chartFetches.shift()!(
              new Response(
                JSON.stringify({ signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess }),
                { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(hD.trueServerNow()) } },
              ),
            );
          }
          await drain(40, () => hD.posts.length >= 1);
          expect(hD.posts[0].ended_at).toBe("2026-12-04T15:05:59.900Z");
          expect(mutations).toHaveLength(0);
          obs.disconnect();
          a.v.dispose();
          d.v.dispose();
        } finally {
          hD.cleanup();
        }
      }
    }
  }, 20_000);

  it("Gemini M1-R12: interleaved sub-threshold sleeps + backward rollbacks invalidate siblings without exceeding 250ms per jump", async () => {
    // Part A: Minimal 400ms single-chart (+200ms sleep -> -300ms rollback -> +200ms sleep).
    const hA = makeR13Harness(tBase);
    try {
      const a = await hA.mount("R13M1S");
      hA.offline = true;
      hA.sleepOS(200);
      await vi.advanceTimersByTimeAsync(1_000); // poll observes diff +200 without re-anchoring
      hA.shiftDev(-300);
      await vi.advanceTimersByTimeAsync(1_000); // poll observes -300ms jump (bank retains +200ms)
      hA.sleepOS(200); // +200ms more -> total drift 400ms > 250ms -> withinPosDrift fails!
      hA.offline = false;
      const getsBefore = hA.chartGets;
      const recTrue = hA.trueServerNow();
      a.recBtn().click();
      await drain(20);
      expect(hA.chartGets).toBeGreaterThan(getsBefore); // triggered syncClock!

      hA.curQuoteBySym.set("R13M1S", { symbol: "R13M1S", last: 89, regular_last: 89, trade_time: recTrue - 100, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      hA.curQuoteBySym.set("R13M1S", { symbol: "R13M1S", last: 23, regular_last: 23, trade_time: recTrue + 400, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      a.recBtn().click();
      await drain(40, () => hA.posts.length >= 1 && !a.saveBtn().disabled);
      const pa = hA.posts[0];
      expect(pa.bars[0].baseline.at).toBe(new Date(recTrue).toISOString());
      expect(pa.ticks).toEqual([{ at: new Date(recTrue + 400).toISOString(), price: 23 }]);
      expect(pa.bars[0].high).toBe(23);
    } finally {
      hA.cleanup();
    }

    // Part B: Pure network/UI multi-cycle (+2.2s across 10 cycles of +200/-300 + final +200) -> offline active STOP & SAVE fail closed, online REC rejects pre-REC @89.
    const hB = makeR13Harness(tBase);
    try {
      const a = await hB.mount("R13M1MA");
      const b = await hB.mount("R13M1MB");
      await vi.advanceTimersByTimeAsync(500);
      b.recBtn().click(); // active REC at +0.5s
      expect(b.recBtn().textContent).toBe("Stop recording");

      hB.offline = true;
      for (let i = 0; i < 10; i++) {
        hB.sleepOS(200);
        await vi.advanceTimersByTimeAsync(1_000); // poll observes +200ms sleep
        hB.shiftDev(-300);
        await vi.advanceTimersByTimeAsync(1_000); // poll observes -300ms rollback (bank retains +200ms)
      }
      hB.sleepOS(200); // total +2.200s sleep across rollbacks!

      // Active-REC offline STOP fails closed (0 POSTs).
      b.recBtn().click();
      await drain(40, () => !b.saveBtn().disabled);
      expect(hB.posts).toHaveLength(0);
      expect(b.host.textContent).toContain("Clock out of sync");

      // Offline SAVE fails closed (0 POSTs).
      b.saveBtn().click();
      await drain(40, () => !b.saveBtn().disabled);
      expect(hB.posts).toHaveLength(0);

      // Station online: REC syncs clock, commits true +3.700s+ baseline, excludes +2.000@89, retains +4.500@23 in Stream-Safe playback.
      hB.offline = false;
      const recTrue = hB.trueServerNow();
      const getsBeforeOnlineRec = hB.chartGets;
      b.recBtn().click();
      await drain(20);
      expect(hB.chartGets).toBeGreaterThan(getsBeforeOnlineRec);
      hB.curQuoteBySym.set("R13M1MB", { symbol: "R13M1MB", last: 89, regular_last: 89, trade_time: recTrue - 1_200, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      const validAt = recTrue + 1_300;
      hB.curQuoteBySym.set("R13M1MB", { symbol: "R13M1MB", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_500);
      b.recBtn().click();
      await drain(40, () => hB.posts.length >= 1 && !b.saveBtn().disabled);
      const pb = hB.posts[0];
      expect(pb.bars[0].baseline.at).toBe(new Date(recTrue).toISOString());
      expect(pb.ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
      expect(pb.bars[0].high).toBe(23);
      const stops = buildTimeline(pb.bars, pb.ticks, pb.bar_size, Date.parse(pb.ended_at));
      for (const s of stops) {
        expect(stateAt(asDetail(pb), s, true).visibleBars[0].high).toBeLessThanOrEqual(23);
      }
      a.v.dispose();
    } finally {
      hB.cleanup();
    }

    // Part C: In-flight shared quote spanning +180/-180/+180 (360ms cumulative drift) is evicted from shared and rejected by noteFreshClock.
    const hC = makeR13Harness(tBase);
    try {
      const a = await hC.mount("R13M1C");
      const obs = await hC.mount("R13M1COBS");
      hC.holdQuoteSyms.add("R13M1C");
      await vi.advanceTimersByTimeAsync(1_050); // A's R13M1C quote GET is in flight while obs keeps polling freely
      await drain(20, () => hC.quoteFetches.some((x) => x.sym === "R13M1C"));
      const qA = hC.quoteFetches.find((x) => x.sym === "R13M1C")!;
      hC.holdQuoteSyms.clear();
      hC.rejectQuoteHeader = true;

      hC.sleepOS(180);
      await vi.advanceTimersByTimeAsync(1_000);
      hC.shiftDev(-180);
      await vi.advanceTimersByTimeAsync(1_000);
      hC.sleepOS(180); // 360ms cumulative positive drift while qA is in flight

      // Resolve in-flight shared reply with pre-sleep stamp -> must be evicted from shared & rejected by noteFreshClock.
      hC.offline = true;
      qA.resolve(
        new Response(
          JSON.stringify({ symbol: "R13M1C", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess }),
          { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(tBase + 1_000) } },
        ),
      );
      await drain(20);
      hC.offline = false;
      hC.rejectQuoteHeader = false;
      const b = await hC.mount("R13M1C"); // same symbol: must NOT reuse evicted in-flight shared reply!
      await vi.advanceTimersByTimeAsync(100);
      const getsBeforeRec = hC.chartGets;
      const recTrue = hC.trueServerNow();
      a.recBtn().click();
      await drain(20);
      expect(hC.chartGets).toBeGreaterThan(getsBeforeRec);
      hC.curQuoteBySym.set("R13M1C", { symbol: "R13M1C", last: 89, regular_last: 89, trade_time: recTrue - 100, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      hC.curQuoteBySym.set("R13M1C", { symbol: "R13M1C", last: 23, regular_last: 23, trade_time: recTrue + 400, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      a.recBtn().click();
      await drain(40, () => hC.posts.length >= 1 && !a.saveBtn().disabled);
      expect(hC.posts[0].ticks).toEqual([{ at: new Date(recTrue + 400).toISOString(), price: 23 }]);
      expect(hC.posts[0].bars[0].high).toBe(23);
      b.v.dispose();
      obs.v.dispose();
    } finally {
      hC.cleanup();
    }
  });

  it("Gemini M2-R12: held devRtt<0 reply spanning -30s rollback + +30s sleep bumps sleepEpoch and blocks sibling stale offline STOP/SAVE and pre-REC lookahead", async () => {
    const h = makeR13Harness(tBase);
    try {
      h.shiftDev(30_000); // 0/0/30
      const a = await h.mount("R13M2A");
      const b = await h.mount("R13M2B");
      await vi.advanceTimersByTimeAsync(200); // 0.2/0.2/30.2
      b.recBtn().click();
      expect(b.recBtn().textContent).toBe("Stop recording");

      h.holdQuoteSyms.add("R13M2A");
      await vi.advanceTimersByTimeAsync(1_000); // A quote r1 sent at dev=+30.2s while B continues polling freely
      await drain(20, () => h.quoteFetches.some((x) => x.sym === "R13M2A"));
      const r1Resolve = h.quoteFetches.find((x) => x.sym === "R13M2A")!.resolve;
      h.holdQuoteSyms.clear();

      // Rollback -30s BEFORE r1 headers arrive (devRtt < 0), hold r1 res.json().
      h.shiftDev(-30_000);
      await vi.advanceTimersByTimeAsync(300);
      const dR1 = makeDeferredJson(
        { symbol: "R13M2A", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess },
        tBase + 200,
      );
      r1Resolve(dR1.res);
      await drain(10, () => dR1.isBodyPending());

      // +30s sleep offline; third chart C mounts & observes (globalLastMono > r1.receivedMono).
      h.sleepOS(30_000);
      h.offline = true;
      await vi.advanceTimersByTimeAsync(100);
      const c = await h.mount("R13M2C");
      dR1.release();
      await drain(20);

      await vi.advanceTimersByTimeAsync(400);
      // Sibling B active-REC offline STOP fails closed (0 POSTs).
      b.recBtn().click();
      await drain(40, () => !b.saveBtn().disabled);
      expect(h.posts).toHaveLength(0);
      expect(b.host.textContent).toContain("Clock out of sync");

      // Offline SAVE fails closed (0 POSTs).
      b.saveBtn().click();
      await drain(40, () => !b.saveBtn().disabled);
      expect(h.posts).toHaveLength(0);

      // Station online -> REC reconciles true baseline, excludes pre-REC +25@89, keeps +33@23 in Stream-Safe playback.
      h.offline = false;
      const recTrue = h.trueServerNow();
      b.recBtn().click();
      await drain(20);
      h.curQuoteBySym.set("R13M2B", { symbol: "R13M2B", last: 89, regular_last: 89, trade_time: recTrue - 6_000, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      const validAt = recTrue + 2_000;
      h.curQuoteBySym.set("R13M2B", { symbol: "R13M2B", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(2_500);
      b.recBtn().click();
      await drain(40, () => h.posts.length >= 1 && !b.saveBtn().disabled);
      const pb = h.posts[0];
      expect(pb.bars[0].baseline.at).toBe(new Date(recTrue).toISOString());
      expect(pb.ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
      expect(pb.bars[0].high).toBe(23);
      const stops = buildTimeline(pb.bars, pb.ticks, pb.bar_size, Date.parse(pb.ended_at));
      for (const s of stops) {
        expect(stateAt(asDetail(pb), s, true).visibleBars[0].high).toBeLessThanOrEqual(23);
      }
      a.v.dispose();
      c.v.dispose();
    } finally {
      h.cleanup();
    }
  });

  it("Codex F3: weekly (1W) and monthly (1M) charts patch daily constituents without duplicate calendar buckets across SAVE parity, REC, and week/month/year transitions", async () => {
    const mountProvisionalDaily = async (
      h: ReturnType<typeof makeR13Harness>,
      sym: string,
      baseMs: number,
      barSize: "1D" | "1W" | "1M",
      bars: any[],
      q: any,
    ) => {
      opensOn = { range: "1Y", size: barSize };
      h.curBars = bars;
      h.curQuoteBySym.set(sym, q);
      h.shiftDev(15_000);
      h.holdBarsFetch = true;
      const c = await h.mountRaw(sym, true);
      await drain(20, () => h.barsFetches.length > 0);
      h.holdBarsFetch = false;
      h.sleepOS(15_000);
      h.holdQuoteFetch = true;
      h.barsFetches.shift()!(
        new Response(
          JSON.stringify({
            bars: bars.map((b) => ({ ...b })),
            source: "schwab",
            session: h.curSession,
            read_at_utc: new Date(baseMs).toISOString(),
          }),
          { status: 200, headers: { "content-type": "application/json", "x-station-now-ms": String(baseMs) } },
        ),
      );
      await c.showP;
      await drain(20, () => h.quoteFetches.some((x) => x.sym === sym));
      h.holdQuoteFetch = false;
      h.sleepOS(1_000);
      h.quoteFetches.find((x) => x.sym === sym)!.resolve(
        new Response(JSON.stringify(q), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(baseMs + 15_000) },
        }),
      );
      h.quoteFetches.length = 0;
      await vi.advanceTimersByTimeAsync(500);
      await drain(20);
      return c;
    };

    const decDaily4 = [
      { time: "2026-12-01", open: 20, high: 22, low: 19, close: 21, volume: 100 },
      { time: "2026-12-02", open: 20, high: 22, low: 19, close: 21, volume: 100 },
      { time: "2026-12-03", open: 20, high: 22, low: 19, close: 21, volume: 100 },
      { time: "2026-12-04", open: 20, high: 22, low: 19, close: 21, volume: 100 },
    ];
    for (const barSize of ["1W", "1M"] as const) {
      // First SAVE == Second SAVE: 1 bar (Dec 1, high/close 31, vol 400), exact 8 keys (no origDaily).
      const h = makeR13Harness(tBase, { offers: [["1d", "1 Y"], ["1m", "1 D"]] });
      try {
        const c = await mountProvisionalDaily(h, "R13F3S", tBase, barSize, decDaily4, {
          symbol: "R13F3S",
          last: 31,
          regular_last: 31,
          trade_time: tBase + 14_900,
          phase: "regular",
          session: daySess,
        });

        c.saveBtn().click();
        await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
        c.saveBtn().click();
        await drain(40, () => h.posts.length >= 2 && !c.saveBtn().disabled);

        expect(Object.keys(h.posts[0]).sort()).toEqual(["bar_size", "bars", "capture_mode", "ended_at", "source", "started_at", "symbol", "ticks"]);
        for (const p of [h.posts[0], h.posts[1]]) {
          expect(p.bars).toHaveLength(1);
          expect(p.bars[0]).toMatchObject({ time: "2026-12-01T05:00:00.000Z", open: 20, high: 31, low: 19, close: 31, volume: 400 });
        }
      } finally {
        h.cleanup();
      }

      // Separate REC +16.500 + live tick +17@23 + STOP at +17.500 -> 1 bar (Dec 1, baseline high/close 31, final close 23, vol 400).
      const hRec = makeR13Harness(tBase, { offers: [["1d", "1 Y"], ["1m", "1 D"]] });
      try {
        const c = await mountProvisionalDaily(hRec, "R13F3R", tBase, barSize, decDaily4, {
          symbol: "R13F3R",
          last: 31,
          regular_last: 31,
          trade_time: tBase + 14_900,
          phase: "regular",
          session: daySess,
        });

        c.recBtn().click();
        hRec.curQuoteBySym.set("R13F3R", { symbol: "R13F3R", last: 23, regular_last: 23, trade_time: tBase + 17_000, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_000);
        c.recBtn().click();
        await drain(40, () => hRec.posts.length >= 1 && !c.saveBtn().disabled);
        const pr = hRec.posts[0];
        expect(pr.bars).toHaveLength(1);
        expect(pr.bars[0]).toMatchObject({
          time: "2026-12-01T05:00:00.000Z",
          open: 20,
          high: 31,
          low: 19,
          close: 23,
          volume: 400,
        });
        expect(pr.bars[0].baseline).toMatchObject({ high: 31, close: 31, volume: 400 });
        expect(pr.ticks).toEqual([{ at: "2026-12-04T15:05:17.000Z", price: 23 }]);
      } finally {
        hRec.cleanup();
      }
    }

    // 1D control updates Dec 4 cleanly.
    const h1d = makeR13Harness(tBase, { offers: [["1d", "1 Y"], ["1m", "1 D"]] });
    try {
      const c = await mountProvisionalDaily(h1d, "R13F3D", tBase, "1D", decDaily4, {
        symbol: "R13F3D",
        last: 31,
        regular_last: 31,
        trade_time: tBase + 14_900,
        phase: "regular",
        session: daySess,
      });
      c.saveBtn().click();
      await drain(40, () => h1d.posts.length >= 1 && !c.saveBtn().disabled);
      expect(h1d.posts[0].bars).toHaveLength(4);
      expect(h1d.posts[0].bars[3]).toMatchObject({ time: "2026-12-04T05:00:00.000Z", high: 31, close: 31, volume: 100 });
    } finally {
      h1d.cleanup();
    }

    // Week, mid-week month, and year transitions emit strictly increasing NY calendar buckets.
    const transitions = [
      {
        label: "week-boundary-Dec7",
        startIso: "2026-12-07T15:05:00.000Z",
        sess: { day: "2026-12-07", trading: true, close: "16:00" },
        daily: decDaily4,
        wTimes: ["2026-12-01T05:00:00.000Z", "2026-12-07T05:00:00.000Z"],
        mTimes: ["2026-12-01T05:00:00.000Z"],
      },
      {
        label: "midweek-month-Nov30-Dec1",
        startIso: "2026-12-01T15:05:00.000Z",
        sess: { day: "2026-12-01", trading: true, close: "16:00" },
        daily: [{ time: "2026-11-30", open: 20, high: 22, low: 19, close: 21, volume: 100 }],
        wTimes: ["2026-11-30T05:00:00.000Z"],
        mTimes: ["2026-11-30T05:00:00.000Z", "2026-12-01T05:00:00.000Z"],
      },
      {
        label: "year-boundary-Dec28-Jan4",
        startIso: "2027-01-04T15:05:00.000Z",
        sess: { day: "2027-01-04", trading: true, close: "16:00" },
        daily: [
          { time: "2026-12-28", open: 20, high: 22, low: 19, close: 21, volume: 100 },
          { time: "2026-12-31", open: 20, high: 22, low: 19, close: 21, volume: 100 },
        ],
        wTimes: ["2026-12-28T05:00:00.000Z", "2027-01-04T05:00:00.000Z"],
        mTimes: ["2026-12-28T05:00:00.000Z", "2027-01-04T05:00:00.000Z"],
      },
    ];
    for (const tr of transitions) {
      for (const barSize of ["1W", "1M"] as const) {
        const sMs = Date.parse(tr.startIso);
        const hT = makeR13Harness(sMs, { offers: [["1d", "1 Y"], ["1m", "1 D"]], session: tr.sess });
        try {
          const c = await mountProvisionalDaily(hT, "R13F3T", sMs, barSize, tr.daily, {
            symbol: "R13F3T",
            last: 31,
            regular_last: 31,
            trade_time: sMs + 14_900,
            volume: 50,
            phase: "regular",
            session: tr.sess,
          });
          c.saveBtn().click();
          await drain(40, () => hT.posts.length >= 1 && !c.saveBtn().disabled);
          expect(hT.posts[0].bars.map((b: any) => b.time), `${tr.label} ${barSize}`).toEqual(barSize === "1W" ? tr.wTimes : tr.mTimes);
          expect(hT.posts[0].bars.at(-1).close).toBe(31);
        } finally {
          hT.cleanup();
        }
      }
    }
  });

  it("Codex F4: corrected interior minute candle survives subsequent omitting refresh without fabricating gaps while newer corrections supersede", async () => {
    const h = makeR13Harness(tBase);
    try {
      await vi.advanceTimersByTimeAsync(9_000); // mount at +9s -> ticks at +69, +129, +189, +249, +309, +369
      const c = await h.mount("R13F4");
      const bar05Corrected = { time: wall05, utc: tBase / 1000, open: 20, high: 25, low: 19, close: 21, volume: 100 };
      const bar07 = { time: wall07, utc: (tBase + 120_000) / 1000, open: 22, high: 24, low: 21, close: 23, volume: 150 };
      const bar06Explicit = { time: wall06, utc: (tBase + 60_000) / 1000, open: 27, high: 28, low: 26, close: 28, volume: 220 };
      const bar06Updated = { time: wall06, utc: (tBase + 60_000) / 1000, open: 27, high: 30, low: 26, close: 30, volume: 250 };
      const bar09 = { time: wall09, utc: (tBase + 240_000) / 1000, open: 25, high: 26, low: 24, close: 25.5, volume: 110 };

      // 1) +70s: deliver +68@29 quote; +129s omitting refresh retains +60 from quote.
      await vi.advanceTimersByTimeAsync(58_990); // +68s
      h.curQuoteBySym.set("R13F4", { symbol: "R13F4", last: 29, regular_last: 29, trade_time: tBase + 68_000, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(2_000); // +70s
      h.curBars = [bar05Corrected, bar07];
      await vi.advanceTimersByTimeAsync(59_010); // +129s tick
      await drain(20);

      // 2) +249s: explicit correction [+0, +60(27/28/26/28/220), +120, +240] wins with no +180.
      h.curQuoteBySym.set("R13F4", { symbol: "R13F4", last: 25.5, regular_last: 25.5, trade_time: tBase + 245_000, phase: "regular", session: daySess });
      h.curBars = [bar05Corrected, bar06Explicit, bar07, bar09];
      await vi.advanceTimersByTimeAsync(120_000); // +249s tick
      await drain(20);

      // 3) +309s: omitting refresh [+0, +120, +240] MUST retain corrected +60 (27/28/26/28/220) and NOT fabricate +180.
      h.curBars = [bar05Corrected, bar07, bar09];
      await vi.advanceTimersByTimeAsync(60_000); // +309s tick
      await drain(20);

      c.saveBtn().click();
      await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
      expect(h.posts[0].bars.map((b: any) => b.time)).toEqual([
        "2026-12-04T15:05:00.000Z",
        "2026-12-04T15:06:00.000Z",
        "2026-12-04T15:07:00.000Z",
        "2026-12-04T15:09:00.000Z",
      ]);
      expect(h.posts[0].bars[1]).toMatchObject({ open: 27, high: 28, low: 26, close: 28, volume: 220 });

      // Repeat stale +68@29 quote -> SAVE still keeps corrected +60 (27/28/26/28/220).
      c.v.setStaticQuote?.({ symbol: "R13F4", last: 29, regular_last: 29, trade_time: tBase + 68_000 });
      c.saveBtn().click();
      await drain(40, () => h.posts.length >= 2 && !c.saveBtn().disabled);
      expect(h.posts[1].bars[1]).toMatchObject({ open: 27, high: 28, low: 26, close: 28, volume: 220 });

      // REC -> +310s STOP also keeps corrected +60 without fabricating +180.
      c.recBtn().click();
      await vi.advanceTimersByTimeAsync(1_000); // +310s
      c.recBtn().click();
      await drain(40, () => h.posts.length >= 3 && !c.saveBtn().disabled);
      expect(h.posts[2].bars.map((b: any) => b.time)).toEqual([
        "2026-12-04T15:05:00.000Z",
        "2026-12-04T15:06:00.000Z",
        "2026-12-04T15:07:00.000Z",
        "2026-12-04T15:09:00.000Z",
      ]);
      expect(h.posts[2].bars[1]).toMatchObject({ open: 27, high: 28, low: 26, close: 28, volume: 220 });

      // Subsequent +369s explicit correction supersedes +60 to 30/250.
      h.curBars = [bar05Corrected, bar06Updated, bar07, bar09];
      await vi.advanceTimersByTimeAsync(62_000); // next 60s tick
      await drain(20);
      c.saveBtn().click();
      await drain(40, () => h.posts.length >= 4 && !c.saveBtn().disabled);
      expect(h.posts[3].bars[1]).toMatchObject({ open: 27, high: 30, low: 26, close: 30, volume: 250 });
    } finally {
      h.cleanup();
    }
  });
});

describe("Round-14 replay timing and capture fixes", () => {
  const tBase = r13Base;
  const daySess = r13DaySess;
  const wall06 = r13Wall06;
  const wall07 = r13Wall07;
  const makeBar05 = makeR13Bar05;
  const asDetail = r13AsDetail;
  const drain = r13Drain;

  it("Codex F1: equal-monotonic receipt order prevents delayed pre-sleep quote from moving REC backward while preserving opposite click-before-sleep and 1ms orders", async () => {
    // 1) Pre-sleep quote headers at 5.000/5.000/5.000 (held JSON) -> 100/200/250ms frozen-mono sleep -> REC -> release JSON at +5.210/5.010 -> excludes (click-50ms)@89.
    for (const sleepMs of [100, 200, 250]) {
      for (const monoAdvanceBeforeRec of [0, 1]) {
        const h = makeR13Harness(tBase - 10);
        try {
          const c = await h.mount("R14F1A");
          await vi.advanceTimersByTimeAsync(tBase + 4_980 - Date.now());
          h.holdQuoteSyms.add("R14F1A");
          await vi.advanceTimersByTimeAsync(10); // +4.990s: quote GET sent
          await drain(20, () => h.quoteFetches.some((x) => x.sym === "R14F1A"));
          const qRes = h.quoteFetches.find((x) => x.sym === "R14F1A")!.resolve;
          h.holdQuoteSyms.clear();

          await vi.advanceTimersByTimeAsync(10); // +5.000s / +5.000s / +5.000s: deliver headers, hold JSON
          const dQ = makeDeferredJson(
            { symbol: "R14F1A", last: 21, regular_last: 21, trade_time: tBase + 4_900, phase: "regular", session: daySess },
            tBase + 4_995,
          );
          qRes(dQ.res);
          await drain(10, () => dQ.isBodyPending());

          h.sleepOS(sleepMs);
          if (monoAdvanceBeforeRec > 0) await vi.advanceTimersByTimeAsync(monoAdvanceBeforeRec);
          const clickAt = h.trueServerNow();
          expect(clickAt).toBe(tBase + 5_000 + sleepMs + monoAdvanceBeforeRec);
          c.recBtn().click();

          await vi.advanceTimersByTimeAsync(10); // +0.010s mono later: finish delayed pre-sleep quote JSON
          dQ.release();
          await drain(20);

          // Deliver pre-REC (click - 50ms)@89 on exact +6.2s poll, then valid +7.2s@23, STOP at +8.2s.
          h.curQuoteBySym.set("R14F1A", { symbol: "R14F1A", last: 89, regular_last: 89, trade_time: clickAt - 50, phase: "regular", session: daySess });
          await vi.advanceTimersByTimeAsync(1_000);
          h.curQuoteBySym.set("R14F1A", { symbol: "R14F1A", last: 23, regular_last: 23, trade_time: tBase + 7_200, phase: "regular", session: daySess });
          await vi.advanceTimersByTimeAsync(1_000);
          await vi.advanceTimersByTimeAsync(1_000);
          c.recBtn().click();
          await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);

          const p = h.posts[0];
          expect(p.bars[0].baseline.at).toBe(new Date(clickAt).toISOString());
          expect(p.ticks).toEqual([{ at: new Date(tBase + 7_200).toISOString(), price: 23 }]);
          expect(p.bars[0].high).toBe(23);
          for (const s of buildTimeline(p.bars, p.ticks, p.bar_size, Date.parse(p.ended_at))) {
            expect(stateAt(asDetail(p), s, true).visibleBars[0].high).toBeLessThanOrEqual(23);
          }
        } finally {
          h.cleanup();
        }
      }
    }

    // 2) Opposite equal-monotonic order: REC at 5.000/5.000/5.000 BEFORE 200ms frozen-mono sleep + quote headers at 5.200/5.000/5.200 -> keeps +5.000 baseline.
    const hOpp = makeR13Harness(tBase - 10);
    try {
      const c = await hOpp.mount("R14F1OPP");
      await vi.advanceTimersByTimeAsync(tBase + 4_980 - Date.now());
      hOpp.holdQuoteSyms.add("R14F1OPP");
      await vi.advanceTimersByTimeAsync(10); // +4.990s: quote in flight
      await drain(20, () => hOpp.quoteFetches.some((x) => x.sym === "R14F1OPP"));
      const qRes = hOpp.quoteFetches.find((x) => x.sym === "R14F1OPP")!.resolve;
      hOpp.holdQuoteSyms.clear();

      await vi.advanceTimersByTimeAsync(10); // +5.000s / +5.000s / +5.000s: click REC FIRST!
      c.recBtn().click();
      hOpp.sleepOS(200); // 5.200 / 5.000 / 5.200: quote headers arrive AFTER click at equal monotonic 5.000s
      const dOpp = makeDeferredJson(
        { symbol: "R14F1OPP", last: 21, regular_last: 21, trade_time: tBase + 4_950, phase: "regular", session: daySess },
        tBase + 5_200,
      );
      qRes(dOpp.res);
      await drain(10, () => dOpp.isBodyPending());
      await vi.advanceTimersByTimeAsync(10);
      dOpp.release();
      await drain(20);

      hOpp.curQuoteBySym.set("R14F1OPP", { symbol: "R14F1OPP", last: 23, regular_last: 23, trade_time: tBase + 5_050, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_200);
      c.recBtn().click();
      await drain(40, () => hOpp.posts.length >= 1 && !c.saveBtn().disabled);
      const po = hOpp.posts[0];
      expect(po.bars[0].baseline.at).toBe(new Date(tBase + 5_000).toISOString());
      expect(po.ticks).toEqual([{ at: new Date(tBase + 5_050).toISOString(), price: 23 }]);
      expect(po.bars[0].high).toBe(23);
    } finally {
      hOpp.cleanup();
    }
  }, 20_000);

  it("Codex F2: per-reply timing snapshot survives >=256 intervening requests across 2.2s and single-pair rollbacks in REC, active STOP, and SAVE", async () => {
    const driveSiblingPolls = async (h: ReturnType<typeof makeR13Harness>, totalPolls: number, sleepPairs: number) => {
      let sentPairs = 0;
      const rounds = Math.ceil(totalPolls / 6);
      for (let r = 0; r < rounds; r++) {
        if (sentPairs < sleepPairs) h.sleepOS(200);
        await vi.advanceTimersByTimeAsync(500); // first half of siblings poll (3 polls)
        if (sentPairs < sleepPairs) {
          h.shiftDev(-200);
          sentPairs++;
        }
        await vi.advanceTimersByTimeAsync(500); // second half of siblings poll (3 polls)
      }
    };

    for (const [count, sleepPairs] of [
      [255, 11],
      [256, 11],
      [270, 11],
      [256, 1],
    ] as const) {
      // Case 1: Online REC excludes pre-REC @89 and keeps valid @23 in Stream-Safe playback.
      const h = makeR13Harness(tBase - 59_000);
      try {
        await vi.advanceTimersByTimeAsync(50);
        const target = await h.mount("R14F2T");
        // Stagger 3 siblings on +100ms phase and 3 on +600ms phase so each 500ms step splits pairs cleanly.
        const sibs: Array<{ v: ReturnType<typeof chartView>; host: HTMLElement }> = [];
        for (let i = 0; i < 3; i++) sibs.push(await h.mount(`R14F2S${i}`));
        await vi.advanceTimersByTimeAsync(500);
        for (let i = 3; i < 6; i++) sibs.push(await h.mount(`R14F2S${i}`));

        await vi.advanceTimersByTimeAsync(tBase + 950 - Date.now());
        h.holdChartFetch = true;
        await vi.advanceTimersByTimeAsync(100); // target STATUS_MS fires at +1.000s (mono = tBase + 1_000)
        await drain(20, () => h.chartFetches.length > 0);
        const tgtStatus = h.chartFetches.shift()!;
        h.holdChartFetch = false;

        h.omitHeaderSyms.add("R14F2T"); // keep target without a newer clock anchor during sibling traffic
        h.failQuoteSyms.add("R14F2T"); // keep background pollQuote from firing freshNowMs()->syncClock() before REC
        const dStat = makeDeferredJson(
          { signed_in: true, offers: [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess },
          tBase + 1_005,
        );
        tgtStatus(dStat.res);
        await drain(10, () => dStat.isBodyPending());

        const qBefore = [...h.quoteGets.entries()].reduce((acc, [k, n]) => acc + (k.startsWith("R14F2S") ? n : 0), 0);
        await driveSiblingPolls(h, count, sleepPairs);
        const qAfter = [...h.quoteGets.entries()].reduce((acc, [k, n]) => acc + (k.startsWith("R14F2S") ? n : 0), 0);
        expect(qAfter - qBefore).toBeGreaterThanOrEqual(count);

        dStat.release();
        await drain(20);
        await vi.advanceTimersByTimeAsync(200);
        h.failQuoteSyms.delete("R14F2T");
        h.omitHeaderSyms.delete("R14F2T");
        // Freeze current quotes on exact trueServerNow before REC.
        const recAt = h.trueServerNow();
        const getsBefore = h.chartGets;
        target.recBtn().click();
        await drain(20);
        if (sleepPairs > 1) expect(h.chartGets).toBeGreaterThan(getsBefore);
        else expect(h.chartGets).toBe(getsBefore);

        h.curQuoteBySym.set("R14F2T", { symbol: "R14F2T", last: 89, regular_last: 89, trade_time: recAt - 50, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_200);
        const validAt = h.trueServerNow();
        h.curQuoteBySym.set("R14F2T", { symbol: "R14F2T", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_200);
        target.recBtn().click();
        await drain(40, () => h.posts.some((p) => p.symbol === "R14F2T") && !target.saveBtn().disabled);

        const pt = h.posts.find((p) => p.symbol === "R14F2T");
        expect(pt.bars[0].baseline.at).toBe(new Date(recAt).toISOString());
        expect(pt.ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
        expect(pt.bars[0].high).toBe(23);
        for (const s of buildTimeline(pt.bars, pt.ticks, pt.bar_size, Date.parse(pt.ended_at))) {
          expect(stateAt(asDetail(pt), s, true).visibleBars[0].high).toBeLessThanOrEqual(23);
        }
        for (const s of sibs) s.v.dispose();
      } finally {
        h.cleanup();
      }
    }

    // Case 2: 256+ sibling polls + 2.2s drift fails closed on offline active-REC STOP and offline SAVE (including quiet IBKR).
    for (const ibkr of [false, true]) {
      const hOff = makeR13Harness(tBase - 59_000);
      try {
        await vi.advanceTimersByTimeAsync(50);
        const target = await hOff.mount("R14F2OFF", !ibkr, ibkr ? [] : undefined);
        const sibs: Array<{ v: ReturnType<typeof chartView>; host: HTMLElement }> = [];
        for (let i = 0; i < 3; i++) sibs.push(await hOff.mount(`R14F2OS${i}`, true));
        await vi.advanceTimersByTimeAsync(500);
        for (let i = 3; i < 6; i++) sibs.push(await hOff.mount(`R14F2OS${i}`, true));
        if (!ibkr) target.recBtn().click();

        await vi.advanceTimersByTimeAsync(tBase + 950 - Date.now());
        hOff.holdChartFetch = true;
        await vi.advanceTimersByTimeAsync(100);
        await drain(20, () => hOff.chartFetches.length > 0);
        const tgtStatus = hOff.chartFetches.shift()!;
        hOff.holdChartFetch = false;

        hOff.omitHeaderSyms.add("R14F2OFF");
        hOff.failQuoteSyms.add("R14F2OFF");
        const dStat = makeDeferredJson(
          { signed_in: !ibkr, offers: ibkr ? [] : [["1m", "1 D"]], ext: false, offers_src: "test", safe: false, phase: "regular", session: daySess },
          tBase + 1_005,
        );
        tgtStatus(dStat.res);
        await drain(10, () => dStat.isBodyPending());
        const qOffBefore = [...hOff.quoteGets.entries()].reduce((acc, [k, n]) => acc + (k.startsWith("R14F2OS") ? n : 0), 0);
        await driveSiblingPolls(hOff, 260, 11);
        const qOffAfter = [...hOff.quoteGets.entries()].reduce((acc, [k, n]) => acc + (k.startsWith("R14F2OS") ? n : 0), 0);
        expect(qOffAfter - qOffBefore).toBeGreaterThanOrEqual(260);
        dStat.release();
        await drain(20);

        hOff.failQuoteSyms.delete("R14F2OFF");
        hOff.offline = true;
        if (!ibkr) {
          target.recBtn().click();
          await drain(40, () => !target.saveBtn().disabled);
          expect(hOff.posts).toHaveLength(0);
          expect(target.host.textContent).toContain("Clock out of sync");
        }
        target.saveBtn().click();
        await drain(40, () => !target.saveBtn().disabled);
        expect(hOff.posts).toHaveLength(0);
        expect(target.host.textContent).toContain("Clock out of sync");
        for (const s of sibs) s.v.dispose();
      } finally {
        hOff.cleanup();
      }
    }
  }, 60_000);

  it("Codex F3: strictly newer trade updates a preserved omitted interior minute across both delayed-JSON and eager-JSON refresh orderings", async () => {
    const bar05 = makeBar05();
    const bar06 = { time: wall06, utc: (tBase + 60_000) / 1000, open: 27, high: 28, low: 26, close: 28, volume: 220 };
    const bar120 = { time: wall07, utc: (tBase + 120_000) / 1000, open: 22, high: 24, low: 21, close: 23, volume: 150 };
    const bar06Corrected = { time: wall06, utc: (tBase + 60_000) / 1000, open: 27, high: 32, low: 26, close: 32, volume: 320 };

    for (const delayJsonAcrossRefresh of [true, false]) {
      const h = makeR13Harness(tBase);
      try {
        h.curBars = [bar05, bar06];
        h.curQuoteBySym.set("R14F3", { symbol: "R14F3", last: 28, regular_last: 28, trade_time: tBase + 60_050, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(60_970); // mount at +60.970s: 1s quote at +119.970s, 60s tick at +120.970s
        const c = await h.mount("R14F3");

        await vi.advanceTimersByTimeAsync(tBase + 119_960 - Date.now());
        h.holdQuoteSyms.add("R14F3");
        await vi.advanceTimersByTimeAsync(10); // +119.970s: quote GET sent
        await drain(20, () => h.quoteFetches.some((x) => x.sym === "R14F3"));
        const qRes = h.quoteFetches.find((x) => x.sym === "R14F3")!.resolve;
        h.holdQuoteSyms.clear();

        await vi.advanceTimersByTimeAsync(20); // +119.990s: headers arrive for +119.975@31
        const dQ = makeDeferredJson(
          { symbol: "R14F3", last: 31, regular_last: 31, trade_time: tBase + 119_975, phase: "regular", session: daySess },
          tBase + 119_980,
        );
        qRes(dQ.res);
        await drain(10, () => dQ.isBodyPending());

        if (!delayJsonAcrossRefresh) {
          dQ.release();
          await drain(20);
        }

        // +120.970s tick refreshes with [bar05, bar120], omitting +60. Keep quote at +119.975@31 so the +120.970s poll does not emit an even newer trade.
        h.curQuoteBySym.set("R14F3", { symbol: "R14F3", last: 31, regular_last: 31, trade_time: tBase + 119_975, phase: "regular", session: daySess });
        h.curBars = [bar05, bar120];
        await vi.advanceTimersByTimeAsync(1_010); // +121.000s (tick ran at +120.970s)
        await drain(20);

        if (delayJsonAcrossRefresh) {
          dQ.release();
          await drain(20);
        }

        // Immediate SAVE -> preserves +60 with open 27, high 31, low 26, close 31, volume 220.
        c.saveBtn().click();
        await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
        expect(h.posts[0].bars.map((b: any) => b.time)).toEqual([
          "2026-12-04T15:05:00.000Z",
          "2026-12-04T15:06:00.000Z",
          "2026-12-04T15:07:00.000Z",
        ]);
        expect(h.posts[0].bars[1]).toMatchObject({ open: 27, high: 31, low: 26, close: 31, volume: 220 });

        // Repeat quote & stale +60.050@99 -> SAVE still keeps 27/31/26/31/220.
        c.v.setStaticQuote?.({ symbol: "R14F3", last: 99, regular_last: 99, trade_time: tBase + 60_050 });
        c.v.setStaticQuote?.({ symbol: "R14F3", last: 31, regular_last: 31, trade_time: tBase + 119_975 });
        c.saveBtn().click();
        await drain(40, () => h.posts.length >= 2 && !c.saveBtn().disabled);
        expect(h.posts[1].bars[1]).toMatchObject({ open: 27, high: 31, low: 26, close: 31, volume: 220 });

        // REC -> +122.2s STOP keeps 27/31/26/31/220.
        c.recBtn().click();
        await vi.advanceTimersByTimeAsync(1_200);
        c.recBtn().click();
        await drain(40, () => h.posts.length >= 3 && !c.saveBtn().disabled);
        expect(h.posts[2].bars[1]).toMatchObject({ open: 27, high: 31, low: 26, close: 31, volume: 220 });

        // +180.970s explicit correction replaces +60 to 32/320 cleanly.
        h.curBars = [bar05, bar06Corrected, bar120];
        await vi.advanceTimersByTimeAsync(60_000);
        await drain(20);
        c.saveBtn().click();
        await drain(40, () => h.posts.length >= 4 && !c.saveBtn().disabled);
        expect(h.posts[3].bars[1]).toMatchObject({ open: 27, high: 32, low: 26, close: 32, volume: 320 });
      } finally {
        h.cleanup();
      }
    }
  }, 20_000);

  it("Gemini M1-R13: forward x-station-now-ms jump with net-zero dev-mono invalidates siblings, evicts shared bars, and fails closed on single-chart REC while Date->exact keeps 0 GETs", async () => {
    // Part A: Two-chart (QQQ observes +30s jump, SPY untouched) + shared bars eviction + newly mounted observer.
    const h = makeR13Harness(tBase);
    try {
      const a = await h.mount("QQQ");
      await vi.advanceTimersByTimeAsync(490);
      const b = await h.mount("SPY"); // B polls at +500ms, A polls at +1000ms
      b.recBtn().click();
      expect(b.recBtn().textContent).toBe("Stop recording");

      h.shiftServer(30_000); // station jumps +30s with net-zero dev - mono!
      await vi.advanceTimersByTimeAsync(500); // +1.000s: A polls +31.0s before B's +1.5s poll!
      await drain(20);

      // B offline active-REC STOP & offline SAVE fail closed (0 POSTs).
      h.offline = true;
      b.recBtn().click();
      await drain(40, () => !b.saveBtn().disabled);
      expect(h.posts).toHaveLength(0);
      expect(b.host.textContent).toContain("Clock out of sync");

      b.saveBtn().click();
      await drain(40, () => !b.saveBtn().disabled);
      expect(h.posts).toHaveLength(0);

      // Shared SPY bars evicted -> fresh mount SPY fetches bars a 2nd time with updated high 44!
      h.offline = false;
      h.curBars = [{ ...makeBar05(), high: 44 }];
      const cSpy = await h.mount("SPY");
      expect(h.barsGets.get("SPY")).toBe(2);
      cSpy.saveBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "SPY") && !cSpy.saveBtn().disabled);
      expect(h.posts.at(-1).bars[0].high).toBe(44);
      expect(Object.keys(h.posts.at(-1)).sort()).toEqual(["bar_size", "bars", "capture_mode", "ended_at", "source", "started_at", "symbol", "ticks"]);
      h.posts.length = 0;

      // Online REC on B syncs clock, commits true +31.1s+ baseline, excludes +25.0@89, keeps +33.1@23 in Stream-Safe playback.
      h.omitHeaderSyms.add("SPY"); // ensure B's own poll hasn't refreshed B prematurely until REC clicks
      const getsBeforeRec = h.chartGets;
      const recTrue = h.trueServerNow();
      h.omitHeaderSyms.delete("SPY");
      b.recBtn().click();
      await drain(20);
      expect(h.chartGets).toBeGreaterThan(getsBeforeRec);
      h.curQuoteBySym.set("SPY", { symbol: "SPY", last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      const validAt = recTrue + 2_000;
      h.curQuoteBySym.set("SPY", { symbol: "SPY", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_500);
      b.recBtn().click();
      await drain(40, () => h.posts.some((p) => p.symbol === "SPY") && !b.saveBtn().disabled);
      const pb = h.posts.find((p) => p.symbol === "SPY");
      expect(pb.bars[0].baseline.at).toBe(new Date(recTrue).toISOString());
      expect(pb.ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
      expect(pb.bars[0].high).toBe(23);
      expect(Object.keys(pb).sort()).toEqual(["bar_size", "bars", "capture_mode", "ended_at", "source", "started_at", "symbol", "ticks"]);
      for (const s of buildTimeline(pb.bars, pb.ticks, pb.bar_size, Date.parse(pb.ended_at))) {
        expect(stateAt(asDetail(pb), s, true).visibleBars[0].high).toBeLessThanOrEqual(23);
      }
      a.v.dispose();
      cSpy.v.dispose();
    } finally {
      h.cleanup();
    }

    // Part B: Single-chart unobserved +30s jump -> REC before any poll -> poll at +32.1s detects jump -> STOP fails closed (0 POSTs).
    const hSingle = makeR13Harness(tBase);
    try {
      const s = await hSingle.mount("R14M1S");
      await vi.advanceTimersByTimeAsync(1_100);
      hSingle.shiftServer(30_000);
      s.recBtn().click();
      hSingle.curQuoteBySym.set("R14M1S", { symbol: "R14M1S", last: 89, regular_last: 89, trade_time: tBase + 25_000, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      hSingle.curQuoteBySym.set("R14M1S", { symbol: "R14M1S", last: 23, regular_last: 23, trade_time: hSingle.trueServerNow() + 500, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      s.recBtn().click();
      await drain(40, () => !s.saveBtn().disabled);
      expect(hSingle.posts).toHaveLength(0);
      expect(s.host.textContent).toContain("Clock out of sync");
    } finally {
      hSingle.cleanup();
    }

    // Part C: Date fallback header transitioning to exact x-station-now-ms issues 0 extra GETs and succeeds cleanly.
    const hDate = makeR13Harness(tBase + 950);
    try {
      hDate.useDateHeader = true;
      const d = await hDate.mount("R14DATE");
      await vi.advanceTimersByTimeAsync(1_000);
      hDate.useDateHeader = false;
      await vi.advanceTimersByTimeAsync(1_000);
      const getsBefore = hDate.chartGets;
      const recAt = hDate.trueServerNow();
      d.recBtn().click();
      expect(hDate.chartGets).toBe(getsBefore);
      hDate.curQuoteBySym.set("R14DATE", { symbol: "R14DATE", last: 23, regular_last: 23, trade_time: recAt + 500, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_000);
      d.recBtn().click();
      await drain(40, () => hDate.posts.length >= 1 && !d.saveBtn().disabled);
      expect(hDate.posts[0].ticks).toEqual([{ at: new Date(recAt + 500).toISOString(), price: 23 }]);
    } finally {
      hDate.cleanup();
    }
  }, 20_000);
});

describe("Round-15 replay timing and capture fixes", () => {
  const tBase = r13Base;
  const daySess = r13DaySess;
  const drain = r13Drain;
  const asDetail = r13AsDetail;

  it("Codex F1: second sleep or device step after unobserved +30s jump before REC never hides jump from first post-REC poll, while explained sleeps pass", async () => {
    // 1) Sweep second sleep [0, 250, 251, 300, 1000, 30000] + device-only +300ms across RTT [0, 20, 100]ms -> all fail closed.
    for (const rttMs of [0, 20, 100]) {
      for (const secondStep of [0, 250, 251, 300, 1_000, 30_000]) {
        const h = makeR13Harness(tBase);
        try {
          h.rttMs = rttMs;
          const c = await h.mount("R15F1A");
          await vi.advanceTimersByTimeAsync(1_050);
          await drain(20);

          h.shiftServer(30_000); // unobserved +30s station-only advance before REC
          const recAt = h.trueServerNow();
          c.recBtn().click();
          await vi.advanceTimersByTimeAsync(50);
          if (secondStep > 0) h.sleepOS(secondStep);

          h.curQuoteBySym.set("R15F1A", { symbol: "R15F1A", last: 89, regular_last: 89, trade_time: recAt - 500, phase: "regular", session: daySess });
          await vi.advanceTimersByTimeAsync(1_050);
          await drain(20);

          h.curQuoteBySym.set("R15F1A", { symbol: "R15F1A", last: 23, regular_last: 23, trade_time: h.trueServerNow(), phase: "regular", session: daySess });
          await vi.advanceTimersByTimeAsync(1_050);
          await drain(20);

          c.recBtn().click();
          await drain(40, () => !c.saveBtn().disabled);
          expect(h.posts).toHaveLength(0);
          expect(c.host.textContent).toContain("Clock out of sync");
        } finally {
          h.cleanup();
        }
      }
    }

    // 2) Device-only +300ms correction after +30s jump before post-REC poll also fails closed.
    {
      const h = makeR13Harness(tBase);
      try {
        const c = await h.mount("R15F1DEV");
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        h.shiftServer(30_000);
        const recAt = h.trueServerNow();
        c.recBtn().click();
        h.shiftDev(300);
        h.curQuoteBySym.set("R15F1DEV", { symbol: "R15F1DEV", last: 89, regular_last: 89, trade_time: recAt - 500, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        h.curQuoteBySym.set("R15F1DEV", { symbol: "R15F1DEV", last: 23, regular_last: 23, trade_time: h.trueServerNow(), phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        c.recBtn().click();
        await drain(40, () => !c.saveBtn().disabled);
        expect(h.posts).toHaveLength(0);
        expect(c.host.textContent).toContain("Clock out of sync");
      } finally {
        h.cleanup();
      }
    }

    // 3) Order swaps: visible sleep before +30s jump, or second sleep after first post-REC poll -> both fail closed.
    for (const swapKind of ["sleep-before-jump", "sleep-after-first-poll"] as const) {
      const h = makeR13Harness(tBase);
      try {
        const c = await h.mount("R15F1SWAP");
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        if (swapKind === "sleep-before-jump") h.sleepOS(300);
        h.shiftServer(30_000);
        const recAt = h.trueServerNow();
        c.recBtn().click();
        h.curQuoteBySym.set("R15F1SWAP", { symbol: "R15F1SWAP", last: 89, regular_last: 89, trade_time: recAt - 500, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        if (swapKind === "sleep-after-first-poll") h.sleepOS(300);
        h.curQuoteBySym.set("R15F1SWAP", { symbol: "R15F1SWAP", last: 23, regular_last: 23, trade_time: h.trueServerNow(), phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        c.recBtn().click();
        await drain(40, () => !c.saveBtn().disabled);
        expect(h.posts).toHaveLength(0);
        expect(c.host.textContent).toContain("Clock out of sync");
      } finally {
        h.cleanup();
      }
    }

    // 4) Control: normal, fully explained sleep (300ms and 30_000ms) during recording followed by a good poll succeeds with exact ended_at.
    for (const gapMs of [300, 30_000]) {
      const h = makeR13Harness(tBase);
      try {
        const c = await h.mount("R15F1OK");
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        const recAt = h.trueServerNow();
        c.recBtn().click();
        await vi.advanceTimersByTimeAsync(100);
        h.sleepOS(gapMs);
        const validAt = h.trueServerNow();
        h.curQuoteBySym.set("R15F1OK", { symbol: "R15F1OK", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        const expectedEnd = h.trueServerNow();
        c.recBtn().click();
        await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
        expect(h.posts).toHaveLength(1);
        expect(Date.parse(h.posts[0].bars[0].baseline.at)).toBe(recAt);
        expect(h.posts[0].ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
        expect(Date.parse(h.posts[0].ended_at)).toBe(expectedEnd);
      } finally {
        h.cleanup();
      }
    }
  }, 60_000);

  it("Codex F2: propagates sub-threshold station-only advances into REC bounds for sibling-first and single-chart across RTTs while keeping 0 extra GETs", async () => {
    // 1) Sibling-first & single-chart sub-threshold exact station-only steps [100, 200, 249, 250]ms across RTT [0, 20, 100]ms.
    for (const rttMs of [0, 20, 100]) {
      for (const stepMs of [100, 200, 249, 250]) {
        for (const mode of ["sibling-first", "target-first"] as const) {
          const h = makeR13Harness(tBase);
          try {
            h.rttMs = rttMs;
            const sib = mode === "sibling-first" ? await h.mount("R15QQQ") : null;
            if (mode === "sibling-first") await vi.advanceTimersByTimeAsync(400);
            const spy = await h.mount("R15SPY");
            await vi.advanceTimersByTimeAsync(1_100 + rttMs);
            await drain(20);

            h.shiftServer(stepMs);
            if (mode === "sibling-first") {
              const qBefore = h.quoteGets.get("R15QQQ") ?? 0;
              const sBefore = h.quoteGets.get("R15SPY") ?? 0;
              for (let i = 0; i < 20 && (h.quoteGets.get("R15QQQ") ?? 0) === qBefore; i++) {
                await vi.advanceTimersByTimeAsync(100);
                await drain(10);
              }
              expect(h.quoteGets.get("R15QQQ") ?? 0).toBeGreaterThan(qBefore);
              expect(h.quoteGets.get("R15SPY") ?? 0).toBe(sBefore);
            }

            const getsBeforeRec = h.chartGets;
            const clickAt = h.trueServerNow();
            spy.recBtn().click();
            expect(h.chartGets).toBe(getsBeforeRec); // <= 250ms keeps 0 extra syncClock GETs

            const earlyOffset = rttMs === 100 ? 20 : 50;
            h.curQuoteBySym.set("R15SPY", { symbol: "R15SPY", last: 89, regular_last: 89, trade_time: clickAt - earlyOffset, phase: "regular", session: daySess });
            await vi.advanceTimersByTimeAsync(1_100 + rttMs);
            await drain(20);

            const validAt = h.trueServerNow() + 100;
            h.curQuoteBySym.set("R15SPY", { symbol: "R15SPY", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
            await vi.advanceTimersByTimeAsync(1_100 + rttMs);
            await drain(20);

            spy.recBtn().click();
            await drain(40, () => h.posts.some((p) => p.symbol === "R15SPY") && !spy.saveBtn().disabled);
            const p = h.posts.find((x) => x.symbol === "R15SPY");
            expect(p.ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
            expect(p.bars[0].high).toBe(23);
            expect(Date.parse(p.bars[0].baseline.at)).toBeGreaterThanOrEqual(clickAt);
            for (const s of buildTimeline(p.bars, p.ticks, p.bar_size, Date.parse(p.ended_at))) {
              expect(stateAt(asDetail(p), s, true).visibleBars[0].high).toBeLessThanOrEqual(23);
            }
            sib?.v.dispose();
          } finally {
            h.cleanup();
          }
        }
      }
    }

    // 2) 251ms sibling-first triggers 1 syncClock refresh on REC and recovers exact baseline; cumulative +200 visible + +200 station invalidates sibling!
    for (const variant of ["251ms", "200-plus-200"] as const) {
      const h = makeR13Harness(tBase);
      try {
        const a = await h.mount("R15VA");
        await vi.advanceTimersByTimeAsync(400);
        const b = await h.mount("R15VB");
        await vi.advanceTimersByTimeAsync(1_100);
        await drain(20);

        h.failQuoteSyms.add("R15VB");
        if (variant === "200-plus-200") {
          h.sleepOS(200);
          const qA1 = h.quoteGets.get("R15VA") ?? 0;
          for (let i = 0; i < 20 && (h.quoteGets.get("R15VA") ?? 0) === qA1; i++) {
            await vi.advanceTimersByTimeAsync(100);
            await drain(10);
          }
        }
        h.shiftServer(variant === "251ms" ? 251 : 200);
        const qA2 = h.quoteGets.get("R15VA") ?? 0;
        for (let i = 0; i < 20 && (h.quoteGets.get("R15VA") ?? 0) === qA2; i++) {
          await vi.advanceTimersByTimeAsync(100);
          await drain(10);
        }
        h.failQuoteSyms.delete("R15VB");

        const getsBefore = h.chartGets;
        const recAt = h.trueServerNow();
        b.recBtn().click();
        await drain(20);
        expect(h.chartGets).toBe(getsBefore + 1);

        h.curQuoteBySym.set("R15VB", { symbol: "R15VB", last: 89, regular_last: 89, trade_time: recAt - 50, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        const validAt = h.trueServerNow();
        h.curQuoteBySym.set("R15VB", { symbol: "R15VB", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        b.recBtn().click();
        await drain(40, () => h.posts.some((p) => p.symbol === "R15VB") && !b.saveBtn().disabled);
        const pb = h.posts.find((p) => p.symbol === "R15VB");
        expect(Date.parse(pb.bars[0].baseline.at)).toBe(recAt);
        expect(pb.ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
        expect(pb.bars[0].high).toBe(23);
        a.v.dispose();
      } finally {
        h.cleanup();
      }
    }

    // 3) Control: explained visible small sleeps [100, 200, 249, 250]ms keep 0 extra GETs and exclude pre-REC print.
    for (const visGap of [100, 200, 249, 250]) {
      const h = makeR13Harness(tBase);
      try {
        const c = await h.mount("R15VIS");
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        h.sleepOS(visGap);
        const getsBefore = h.chartGets;
        const clickAt = h.trueServerNow();
        c.recBtn().click();
        expect(h.chartGets).toBe(getsBefore);
        h.curQuoteBySym.set("R15VIS", { symbol: "R15VIS", last: 89, regular_last: 89, trade_time: clickAt - 50, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        const validAt = h.trueServerNow();
        h.curQuoteBySym.set("R15VIS", { symbol: "R15VIS", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);
        c.recBtn().click();
        await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
        expect(h.posts[0].ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
        expect(h.posts[0].bars[0].high).toBe(23);
      } finally {
        h.cleanup();
      }
    }
  }, 60_000);

  it("Codex F3 & Gemini M1-R14: Date fallback models 1s interval so Date->exact never admits early trades or triggers false jumps", async () => {
    // 1) Codex F3 early-trade control across sub-second fractions [100, 200, 250]ms and RTTs [0, 20, 100]ms.
    for (const rttMs of [0, 20, 100]) {
      for (const fracMs of [100, 200, 250]) {
        const h = makeR13Harness(tBase);
        try {
          h.rttMs = rttMs;
          h.useDateHeader = true;
          const c = await h.mount("R15DATE1");
          // Align clock to tBase + 1_000 + fracMs so Date header floors cleanly while actual time is +fracMs.
          const targetRecMono = tBase + 1_000 + fracMs;
          const remWait = targetRecMono - h.trueServerNow();
          if (remWait > 150) await vi.advanceTimersByTimeAsync(remWait - 100);
          await drain(20);
          const curRem = targetRecMono - h.trueServerNow();
          if (curRem > 0) await vi.advanceTimersByTimeAsync(curRem);

          const getsBefore = h.chartGets;
          const clickAt = h.trueServerNow();
          c.recBtn().click();
          expect(h.chartGets).toBe(getsBefore);

          h.useDateHeader = false;
          h.curQuoteBySym.set("R15DATE1", { symbol: "R15DATE1", last: 89, regular_last: 89, trade_time: clickAt - 50, phase: "regular", session: daySess });
          await vi.advanceTimersByTimeAsync(1_100 + rttMs);
          await drain(20);

          const validAt = h.trueServerNow();
          h.curQuoteBySym.set("R15DATE1", { symbol: "R15DATE1", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
          await vi.advanceTimersByTimeAsync(1_100 + rttMs);
          await drain(20);

          c.recBtn().click();
          await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
          expect(h.posts[0].ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
          expect(h.posts[0].bars[0].high).toBe(23);
          expect(Date.parse(h.posts[0].bars[0].baseline.at)).toBeGreaterThanOrEqual(clickAt);
          expect(Object.keys(h.posts[0]).sort()).toEqual(["bar_size", "bars", "capture_mode", "ended_at", "source", "started_at", "symbol", "ticks"]);
        } finally {
          h.cleanup();
        }
      }
    }

    // 2) Gemini M1-R14: single-chart active REC->STOP spanning Date->exact across [251, 500, 950, 999]ms succeeds with 0 extra GETs.
    for (const fracMs of [251, 500, 950, 999]) {
      const h = makeR13Harness(tBase + fracMs - 10);
      try {
        h.useDateHeader = true;
        const c = await h.mount("R15DACT");
        await vi.advanceTimersByTimeAsync(1_050);
        await drain(20);

        const getsBefore = h.chartGets;
        const recAt = h.trueServerNow();
        c.recBtn().click();
        expect(h.chartGets).toBe(getsBefore);

        h.useDateHeader = false;
        const validAt = h.trueServerNow() + 1_100;
        h.curQuoteBySym.set("R15DACT", { symbol: "R15DACT", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(2_000);
        await drain(20);
        expect(h.chartGets).toBe(getsBefore);

        c.recBtn().click();
        await drain(40, () => h.posts.length >= 1 && !c.saveBtn().disabled);
        expect(h.posts).toHaveLength(1);
        expect(Date.parse(h.posts[0].bars[0].baseline.at)).toBe(recAt);
        expect(h.posts[0].ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
      } finally {
        h.cleanup();
      }
    }

    // 3) Gemini M1-R14: Two-chart (QQQ + SPY) Date->exact at +.950s retains shared SPY bars, keeps 0 extra GETs, allows SPY offline SAVE/STOP, then still catches genuine +30s jump.
    const hSib = makeR13Harness(tBase + 950 - 10);
    try {
      hSib.useDateHeader = true;
      const qqq = await hSib.mount("QQQ");
      await vi.advanceTimersByTimeAsync(400);
      const spy = await hSib.mount("SPY");
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      spy.recBtn().click();
      expect(spy.recBtn().textContent).toBe("Stop recording");

      // Switch to exact header on QQQ's poll while SPY has not yet received exact header.
      hSib.useDateHeader = false;
      const qBefore = hSib.quoteGets.get("QQQ") ?? 0;
      const sBefore = hSib.quoteGets.get("SPY") ?? 0;
      for (let i = 0; i < 20 && (hSib.quoteGets.get("QQQ") ?? 0) === qBefore; i++) {
        await vi.advanceTimersByTimeAsync(100);
        await drain(10);
      }
      expect(hSib.quoteGets.get("QQQ") ?? 0).toBeGreaterThan(qBefore);
      expect(hSib.quoteGets.get("SPY") ?? 0).toBe(sBefore);

      // Shared SPY bars must NOT be evicted -> new mount SPY reuses shared cache (barsGets === 1).
      const spy2 = await hSib.mount("SPY");
      expect(hSib.barsGets.get("SPY")).toBe(1);

      // SPY online REC keeps 0 extra syncClock GETs; offline STOP & offline SAVE both succeed cleanly!
      hSib.offline = true;
      spy.recBtn().click();
      await drain(40, () => hSib.posts.length >= 1 && !spy.saveBtn().disabled);
      expect(hSib.posts).toHaveLength(1);

      spy.saveBtn().click();
      await drain(40, () => hSib.posts.length >= 2 && !spy.saveBtn().disabled);
      expect(hSib.posts).toHaveLength(2);

      // Genuine +30s forward server jump afterward STILL invalidates sibling and blocks offline SAVE!
      hSib.offline = false;
      hSib.holdQuoteSyms.add("SPY"); // keep spy/spy2 untouched until QQQ observes the +30s jump
      hSib.shiftServer(30_000);
      const q3 = hSib.quoteGets.get("QQQ") ?? 0;
      for (let i = 0; i < 20 && (hSib.quoteGets.get("QQQ") ?? 0) === q3; i++) {
        await vi.advanceTimersByTimeAsync(100);
        await drain(10);
      }
      hSib.offline = true;
      hSib.holdQuoteSyms.clear();
      spy2.saveBtn().click();
      await drain(40, () => !spy2.saveBtn().disabled);
      expect(hSib.posts).toHaveLength(2);
      expect(spy2.host.textContent).toContain("Clock out of sync");

      qqq.v.dispose();
    } finally {
      hSib.cleanup();
    }
  }, 60_000);
});

describe("Round-16 normal-use regression fixes", () => {
  const tBase = r13Base;
  const daySess = r13DaySess;
  const asDetail = r13AsDetail;
  const drain = r13Drain;

  it("Codex F1: reconcileStart preserves previously accepted trades across later receipt-stamped polls, small shifts, and stale-header recovery", async () => {
    // 1) 20ms RTT send-stamped init & pre/post-REC polls -> accepted 39 -> receipt-stamped poll -> midpoint poll -> keeps all 3 trades [39, 30, 23].
    const h = makeR13Harness(tBase);
    try {
      h.rttMs = 20;
      h.rttMode = "send";
      const spy = await h.mount("R16F1A");
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      const recClickAt = h.trueServerNow();
      const getsAtRec = h.chartGets;
      spy.recBtn().click();
      await drain(20);

      // Accepted trade at +500ms after REC for price 39
      const t1At = recClickAt + 500;
      h.curQuoteBySym.set("R16F1A", { symbol: "R16F1A", last: 39, regular_last: 39, trade_time: t1At, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      // Switch to receipt-stamped response (other valid endpoint of 20ms RTT) with trade at 30
      h.rttMode = "receipt";
      const t2At = t1At + 1_100;
      h.curQuoteBySym.set("R16F1A", { symbol: "R16F1A", last: 30, regular_last: 30, trade_time: t2At, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      // Return to midpoint stamp with trade at 23
      h.rttMode = "midpoint";
      const t3At = t2At + 1_100;
      h.curQuoteBySym.set("R16F1A", { symbol: "R16F1A", last: 23, regular_last: 23, trade_time: t3At, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      spy.recBtn().click();
      await drain(40, () => h.posts.length >= 1 && !spy.saveBtn().disabled);
      expect(h.chartGets).toBe(getsAtRec);
      const p = h.posts[0];
      expect(Date.parse(p.bars[0].baseline.at)).toBeGreaterThanOrEqual(recClickAt);
      expect(Date.parse(p.bars[0].baseline.at)).toBeLessThanOrEqual(recClickAt + 20);
      expect(p.ticks).toEqual([
        { at: new Date(t1At).toISOString(), price: 39 },
        { at: new Date(t2At).toISOString(), price: 30 },
        { at: new Date(t3At).toISOString(), price: 23 },
      ]);
      expect(p.bars[0].high).toBe(39);
      const frames = buildTimeline(p.bars, p.ticks, p.bar_size, Date.parse(p.ended_at));
      expect(Math.max(...frames.map((s) => stateAt(asDetail(p), s, true).visibleBars[0].high))).toBe(39);
    } finally {
      h.cleanup();
    }

    // 2) Midpoint +20ms / +200ms later shifts (20/100ms RTT) & 0ms RTT sealed REC with +200ms shift / 1ms stale-header recovery keep [39, 30, 23].
    for (const cfg of [
      { rttMs: 20, shift: 200 },
      { rttMs: 100, shift: 200 },
      { rttMs: 0, shift: 200 },
      { rttMs: 0, shift: -1 },
    ]) {
      const h2 = makeR13Harness(tBase);
      try {
        h2.rttMs = cfg.rttMs;
        h2.rttMode = "midpoint";
        const spy = await h2.mount("R16F1B");
        await vi.advanceTimersByTimeAsync(1_100);
        await drain(20);

        const recClickAt = h2.trueServerNow();
        const getsAtRec = h2.chartGets;
        spy.recBtn().click();
        await drain(20);

        const t1At = recClickAt + 500;
        h2.curQuoteBySym.set("R16F1B", { symbol: "R16F1B", last: 39, regular_last: 39, trade_time: t1At, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_100);
        await drain(20);

        const t2At = t1At + 1_100;
        h2.curQuoteBySym.set("R16F1B", { symbol: "R16F1B", last: 30, regular_last: 30, trade_time: t2At, phase: "regular", session: daySess });
        if (cfg.shift > 0) {
          h2.shiftServer(cfg.shift);
          await vi.advanceTimersByTimeAsync(1_100);
          await drain(20);
        } else {
          // 1ms stale exact stamp on Poll 3, then recovered exact time on Poll 4
          h2.holdQuoteSyms.add("R16F1B");
          await vi.advanceTimersByTimeAsync(1_100);
          await drain(20, () => h2.quoteFetches.some((x) => x.sym === "R16F1B"));
          const qStale = h2.quoteFetches.pop()!;
          h2.holdQuoteSyms.clear();
          qStale.resolve(
            new Response(JSON.stringify({ symbol: "R16F1B", last: 30, regular_last: 30, trade_time: t2At, phase: "regular", session: daySess }), {
              status: 200,
              headers: { "content-type": "application/json", "x-station-now-ms": String(h2.trueServerNow() - 1) },
            }),
          );
          await drain(20);
        }

        const t3At = t2At + 1_100;
        h2.curQuoteBySym.set("R16F1B", { symbol: "R16F1B", last: 23, regular_last: 23, trade_time: t3At, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_100);
        await drain(20);

        spy.recBtn().click();
        await drain(40, () => h2.posts.length >= 1 && !spy.saveBtn().disabled);
        expect(h2.chartGets).toBe(getsAtRec);
        const p = h2.posts[0];
        if (cfg.rttMs === 0) expect(Date.parse(p.bars[0].baseline.at)).toBe(recClickAt);
        expect(p.ticks).toEqual([
          { at: new Date(t1At).toISOString(), price: 39 },
          { at: new Date(t2At).toISOString(), price: 30 },
          { at: new Date(t3At).toISOString(), price: 23 },
        ]);
        expect(p.bars[0].high).toBe(39);
      } finally {
        h2.cleanup();
      }
    }
  }, 60_000);

  it("Gemini M1-R15: slow response-stamped upstream quote/chart RTT after fast 0ms anchor or 10ms init + tiny slew never widens REC or kills STOP", async () => {
    // 1) Localhost 0ms init -> response-stamped quote/chart RTT [150, 250, 300, 500]ms (online & offline STOP, 1 & 2 charts).
    for (const cfg of [
      { quoteRtt: 150, chartRtt: null as number | null, offlineStop: false, twoCharts: false },
      { quoteRtt: 250, chartRtt: null as number | null, offlineStop: false, twoCharts: false },
      { quoteRtt: 300, chartRtt: 300, offlineStop: false, twoCharts: true },
      { quoteRtt: 500, chartRtt: null as number | null, offlineStop: true, twoCharts: false },
    ]) {
      const h = makeR13Harness(tBase);
      try {
        const qqq = cfg.twoCharts ? await h.mount("R16M1Q") : null;
        if (cfg.twoCharts) await vi.advanceTimersByTimeAsync(200);
        const spy = await h.mount("R16M1S");

        // Now simulate zero-jump variable-RTT response-time x-station-now-ms on quote & chart
        h.rttMode = "receipt";
        h.quoteRttMs = cfg.quoteRtt;
        h.chartRttMs = cfg.chartRtt;
        await vi.advanceTimersByTimeAsync(1_100);
        await drain(20);

        const getsAtRec = h.chartGets;
        const recAt = h.trueServerNow();
        spy.recBtn().click();
        await drain(20);
        expect(h.chartGets).toBe(getsAtRec);

        const validAt = recAt + 150;
        h.curQuoteBySym.set("R16M1S", { symbol: "R16M1S", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_100);
        await drain(20);

        if (cfg.offlineStop) h.offline = true;
        spy.recBtn().click();
        await drain(40, () => h.posts.length >= 1 && !spy.saveBtn().disabled);
        expect(h.posts).toHaveLength(1);
        expect(h.chartGets).toBe(getsAtRec);
        const p = h.posts[0];
        expect(Date.parse(p.bars[0].baseline.at)).toBe(recAt);
        expect(p.ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
        expect(p.bars[0].high).toBe(23);
        qqq?.v.dispose();
      } finally {
        h.cleanup();
      }
    }

    // 2) 10ms receipt init + tiny +10ms NTP slew -> 300ms response-stamped quote keeps online REC -> STOP green (bounded by prevBaseWidth).
    const hSlew = makeR13Harness(tBase);
    try {
      hSlew.rttMode = "receipt";
      hSlew.rttMs = 10;
      const spy = await hSlew.mount("R16M1SLW");
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      hSlew.shiftServer(10);
      hSlew.quoteRttMs = 300;
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      const getsAtRec = hSlew.chartGets;
      const recAt = hSlew.trueServerNow();
      spy.recBtn().click();
      await drain(20);
      expect(hSlew.chartGets).toBe(getsAtRec);

      const validAt = recAt + 350;
      hSlew.curQuoteBySym.set("R16M1SLW", { symbol: "R16M1SLW", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      spy.recBtn().click();
      await drain(40, () => hSlew.posts.length >= 1 && !spy.saveBtn().disabled);
      expect(hSlew.posts).toHaveLength(1);
      expect(hSlew.chartGets).toBe(getsAtRec);
      expect(hSlew.posts[0].ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);
    } finally {
      hSlew.cleanup();
    }
  }, 60_000);

  it("Gemini M2-R15: overlapping in-flight requests across sub-threshold station shifts never amplify globalServerDrift or break REC/SAVE/shared", async () => {
    // 1) +130ms / +200ms single station shift with 10ms overlapping SPY quote -> shared cache retained, online REC & offline SAVE/STOP succeed.
    for (const shiftMs of [130, 200]) {
      const h = makeR13Harness(tBase);
      try {
        const qqq = await h.mount("R16M2Q");
        await vi.advanceTimersByTimeAsync(200);
        const spy = await h.mount("R16M2S");
        await vi.advanceTimersByTimeAsync(1_100);
        await drain(20);

        // Hold SPY's quote before shift, advance station by shiftMs, let QQQ observe it, then finish SPY 10ms later
        h.holdQuoteSyms.add("R16M2S");
        for (let i = 0; i < 20 && !h.quoteFetches.some((x) => x.sym === "R16M2S"); i++) {
          await vi.advanceTimersByTimeAsync(100);
          await drain(10);
        }
        const spyOverlap = h.quoteFetches.find((x) => x.sym === "R16M2S")!;
        const preShiftStamp = h.trueServerNow();

        h.shiftServer(shiftMs);
        const qBefore = h.quoteGets.get("R16M2Q") ?? 0;
        for (let i = 0; i < 20 && (h.quoteGets.get("R16M2Q") ?? 0) === qBefore; i++) {
          await vi.advanceTimersByTimeAsync(100);
          await drain(10);
        }
        expect(h.quoteGets.get("R16M2Q") ?? 0).toBeGreaterThan(qBefore);

        await vi.advanceTimersByTimeAsync(10);
        h.holdQuoteSyms.clear();
        spyOverlap.resolve(
          new Response(JSON.stringify({ symbol: "R16M2S", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess }), {
            status: 200,
            headers: { "content-type": "application/json", "x-station-now-ms": String(preShiftStamp) },
          }),
        );
        await drain(20);

        // Subsequent zero-jump QQQ poll must NOT phantom-double server drift
        const qAfter = h.quoteGets.get("R16M2Q") ?? 0;
        for (let i = 0; i < 20 && (h.quoteGets.get("R16M2Q") ?? 0) === qAfter; i++) {
          await vi.advanceTimersByTimeAsync(100);
          await drain(10);
        }

        // Shared SPY bars must NOT be evicted
        const spy2 = await h.mount("R16M2S");
        expect(h.barsGets.get("R16M2S")).toBe(1);

        // Online SPY REC -> STOP saves valid trade with 0 extra GETs
        const getsAtRec = h.chartGets;
        spy.recBtn().click();
        await drain(20);
        const validAt = h.trueServerNow() + 100;
        h.curQuoteBySym.set("R16M2S", { symbol: "R16M2S", last: 23, regular_last: 23, trade_time: validAt, phase: "regular", session: daySess });
        await vi.advanceTimersByTimeAsync(1_100);
        await drain(20);
        spy.recBtn().click();
        await drain(40, () => h.posts.length >= 1 && !spy.saveBtn().disabled);
        expect(h.posts).toHaveLength(1);
        expect(h.chartGets).toBe(getsAtRec);
        expect(h.posts[0].ticks).toEqual([{ at: new Date(validAt).toISOString(), price: 23 }]);

        // Offline SAVE on sibling also succeeds
        h.offline = true;
        qqq.saveBtn().click();
        await drain(40, () => h.posts.length >= 2 && !qqq.saveBtn().disabled);
        expect(h.posts).toHaveLength(2);
        spy2.v.dispose();
        qqq.v.dispose();
      } finally {
        h.cleanup();
      }
    }

    // 2) Two overlapping requests across a +90ms shift must NOT quadruple drift to 360ms > 250ms
    const hTwo = makeR13Harness(tBase);
    try {
      const qqq = await hTwo.mount("R16M22Q");
      await vi.advanceTimersByTimeAsync(200);
      const spy = await hTwo.mount("R16M22S");
      await vi.advanceTimersByTimeAsync(200);
      const aapl = await hTwo.mount("R16M22A");
      await vi.advanceTimersByTimeAsync(1_100);
      await drain(20);

      hTwo.holdQuoteSyms.add("R16M22S");
      hTwo.holdQuoteSyms.add("R16M22A");
      for (let i = 0; i < 20 && (!hTwo.quoteFetches.some((x) => x.sym === "R16M22S") || !hTwo.quoteFetches.some((x) => x.sym === "R16M22A")); i++) {
        await vi.advanceTimersByTimeAsync(100);
        await drain(10);
      }
      const spyOv = hTwo.quoteFetches.find((x) => x.sym === "R16M22S")!;
      const aaplOv = hTwo.quoteFetches.find((x) => x.sym === "R16M22A")!;
      const preStamp = hTwo.trueServerNow();

      hTwo.shiftServer(90);
      const q1 = hTwo.quoteGets.get("R16M22Q") ?? 0;
      for (let i = 0; i < 20 && (hTwo.quoteGets.get("R16M22Q") ?? 0) === q1; i++) {
        await vi.advanceTimersByTimeAsync(100);
        await drain(10);
      }
      hTwo.holdQuoteSyms.clear();

      await vi.advanceTimersByTimeAsync(10);
      spyOv.resolve(
        new Response(JSON.stringify({ symbol: "R16M22S", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(preStamp) },
        }),
      );
      await drain(20);

      const q2 = hTwo.quoteGets.get("R16M22Q") ?? 0;
      for (let i = 0; i < 20 && (hTwo.quoteGets.get("R16M22Q") ?? 0) === q2; i++) {
        await vi.advanceTimersByTimeAsync(100);
        await drain(10);
      }

      await vi.advanceTimersByTimeAsync(10);
      aaplOv.resolve(
        new Response(JSON.stringify({ symbol: "R16M22A", last: 21, regular_last: 21, trade_time: tBase + 50, phase: "regular", session: daySess }), {
          status: 200,
          headers: { "content-type": "application/json", "x-station-now-ms": String(preStamp) },
        }),
      );
      await drain(20);

      const q3 = hTwo.quoteGets.get("R16M22Q") ?? 0;
      for (let i = 0; i < 20 && (hTwo.quoteGets.get("R16M22Q") ?? 0) === q3; i++) {
        await vi.advanceTimersByTimeAsync(100);
        await drain(10);
      }

      hTwo.offline = true;
      qqq.saveBtn().click();
      await drain(40, () => hTwo.posts.length >= 1 && !qqq.saveBtn().disabled);
      expect(hTwo.posts).toHaveLength(1);
      spy.v.dispose();
      aapl.v.dispose();
    } finally {
      hTwo.cleanup();
    }
  }, 60_000);
});
