import { afterEach, describe, expect, it, vi } from "vitest";

const lib = vi.hoisted(() => {
  const st = { charts: [] as any[] };
  const make = () => {
    const pane = () => ({
      height: 200,
      setHeight(h: number) {
        this.height = h;
      },
      getHeight() {
        return this.height;
      },
    });
    const panes: any[] = [pane()];
    const ts = {
      range: null as any,
      opts: [] as any[],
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
      applyOptions(o: any) {
        ts.opts.push(o);
      },
    };
    const c: any = {
      series: [] as any[],
      removePaneCount: 0,
      panes: () => panes,
      removePane: (i: number) => {
        c.removePaneCount++;
        panes.splice(i, 1);
      },
      addCustomSeries(_view: unknown, opts: any, paneIndex = 0) {
        return this.addSeries("custom", opts, paneIndex);
      },
      addSeries(kind: string, opts: any, paneIndex = 0) {
        while (panes.length <= paneIndex) panes.push(pane());
        const s: any = {
          kind,
          opts,
          paneIndex,
          order: 0,
          data: [] as any[],
          updates: [] as any[],
          setData: (d: any[]) => (s.data = d),
          update: (d: any) => s.updates.push(d),
          applyOptions: (o: any) => Object.assign(s.opts, o),
          setSeriesOrder: (ord: number) => {
            s.order = ord;
          },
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

import { chartView, sourceOf, type SchwabStatus } from "../src/chart";
import { setServerPhase } from "../src/tradinghours";
import { schwabRead, schwabSizes, schwabOpen, barStart, inSession, sessionPhaseAt } from "../src/chartdata";
import { menuBtn, pickIn } from "./chartpick";

function session(minutes: number, step: number) {
  const open = Date.UTC(2026, 11, 1, 9, 30) / 1000;
  const out: any[] = [];
  for (let k = 0; k * step < minutes * 60; k++) {
    const wall = open + k * step;
    out.push({ time: wall, utc: wall + 5 * 3600, open: 600, high: 601, low: 599, close: 600 + (k % 3) * 0.1, volume: 100 + k });
  }
  return out;
}

function days(n: number) {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 10, 30); out.length < n; t -= 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.unshift({ time: d.toISOString().slice(0, 10), open: 600, high: 602, low: 598, close: 601, volume: 1000 });
  }
  return out;
}

const TODAY = { day: "2026-12-01", trading: true, close: "16:00" };
const SAFE: SchwabStatus = { signed_in: true, offers: [["1d", "1 M"]], ext: false, offers_src: "the safe set", safe: true, phase: "regular" };
const PROBED: SchwabStatus = { ...SAFE, offers: [["1m", "1 D"], ["5m", "1 D"], ["5m", "5 D"], ["30m", "1 M"], ["1d", "1 M"], ["1d", "1 Y"]], safe: false, offers_src: "logs/schwab/probe-2026-12-01.json" };

function server(opts: { quote?: () => any; bars?: (size: string) => any } = {}) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    let body: any = { error: "no such endpoint" };
    let status = 404;
    if (path.startsWith("/api/market/bars")) {
      const u = new URL(path, "http://x");
      const size = u.searchParams.get("size") ?? "1d";
      body = opts.bars?.(size) ?? { bars: size === "1d" ? days(22) : session(85, 300), src: `made-up ${size}`, read_at_utc: "2026-12-01T15:56:00Z", source: u.searchParams.get("source") ?? "ibkr" };
      status = 200;
    } else if (path.startsWith("/api/schwab/quote")) {
      body = opts.quote?.() ?? { symbol: "SPY", last: 600.5, regular_last: 600.5, trade_time: Date.UTC(2026, 11, 1, 15, 52), quote_time: Date.UTC(2026, 11, 1, 15, 52, 3), age_s: 1, realtime: true, phase: "regular", session: TODAY, src: "made-up quote" };
      status = 200;
    } else if (path.startsWith("/api/drawings?")) {
      body = { drawings: [], overlays: [], cap: 100, src: "table drawings" };
      status = 200;
    }
    return new Response(JSON.stringify(body), { status });
  });
  return calls;
}

function mount(status?: SchwabStatus, view: { range: string; size: string } = { range: "1Y", size: "1D" }) {
  const v = chartView({ schwab: status, state: view as object });
  const host = document.createElement("div");
  host.append(v.menus, v.el);
  document.body.append(host);
  return { v, host };
}

const chartNow = () => lib.st.charts[lib.st.charts.length - 1];
const bars = (calls: string[]) => calls.filter((c) => c.includes("/api/market/bars"));
const quotes = (calls: string[]) => calls.filter((c) => c.includes("/api/schwab/quote"));

afterEach(() => {
  setServerPhase(null);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  lib.st.charts.length = 0;
  localStorage.clear();
  delete (document as any).hidden;
});

describe("which source", () => {
  it("Schwab when signed in, IBKR when not or when there is no status; respects persisted pick", () => {
    localStorage.setItem("station.activeBroker", "schwab");
    expect(sourceOf(undefined)).toBe("ibkr");
    expect(sourceOf(SAFE)).toBe("schwab");
    expect(sourceOf({ ...SAFE, signed_in: false })).toBe("ibkr");
    localStorage.setItem("chart.source", JSON.stringify("ibkr"));
    expect(sourceOf(SAFE)).toBe("ibkr");
    expect(localStorage.getItem("chart.source")).toBe(JSON.stringify("ibkr"));
  });

  it("falls back from unusable Webull to usable Moomoo when Webull/Alpaca is active before falling back to Schwab", () => {
    const wbOff = { usable: false, configured: false, offers: [], words: "needs token", src: "" };
    const mmOn = { usable: true, configured: true, offers: [], words: "", src: "" };
    localStorage.setItem("station.activeBroker", "webull");
    expect(sourceOf(SAFE, { webull: wbOff, moomoo: mmOn })).toBe("moomoo");
    localStorage.setItem("chart.source", JSON.stringify("webull"));
    expect(sourceOf(SAFE, { webull: wbOff, moomoo: mmOn })).toBe("moomoo");
    localStorage.setItem("station.activeBroker", "alpaca");
    expect(sourceOf(SAFE, { webull: wbOff, moomoo: mmOn })).toBe("moomoo");
    localStorage.setItem("chart.source", JSON.stringify("schwab"));
    expect(sourceOf(SAFE, { webull: wbOff, moomoo: mmOn })).toBe("schwab");
    expect(sourceOf(SAFE, { webull: wbOff, moomoo: wbOff })).toBe("schwab");
  });

  it("only what Schwab answered is offered: before a probe a month of day bars, as day and week bars", () => {
    expect(schwabSizes("1M", SAFE.offers)).toEqual(["1D", "1W"]);
    expect(schwabOpen("1M", SAFE.offers)).toBe("1D");
    for (const r of ["1D", "5D", "3M", "6M", "YTD", "1Y", "5Y", "10Y"] as const) expect(schwabSizes(r, SAFE.offers)).toEqual([]);
    expect(schwabRead("1M", "1D", PROBED.offers)).toEqual({ size: "1d", span: "1 Y" });
    expect(schwabRead("1D", "5m", PROBED.offers)).toEqual({ size: "5m", span: "1 D" });
    expect(schwabRead("1D", "10m", PROBED.offers)).toBeNull();
    expect(schwabOpen("1M", PROBED.offers)).toBe("30m");
    expect(barStart(Date.UTC(2026, 11, 1, 10, 52) / 1000, "5m")).toBe(Date.UTC(2026, 11, 1, 10, 50) / 1000);
    expect(inSession(Date.UTC(2026, 11, 1, 9, 29) / 1000)).toBe(false);
    expect(inSession(Date.UTC(2026, 11, 1, 15, 59) / 1000)).toBe(true);
  });
});

describe("the chart on Schwab", () => {
  it("before a probe it opens on a month of day bars, asks Schwab, and the other ranges are off", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    const calls = server();
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SPY&size=1d&span=1%20M&source=schwab"]);
    const off = [...host.querySelectorAll(".cv-ranges button")].filter((b) => (b as HTMLButtonElement).disabled).map((b) => b.textContent);
    expect(off).toEqual(["1D", "5D", "3M", "6M", "YTD", "1Y", "5Y", "10Y"]);
    expect(host.querySelector(".cv-src-name")?.textContent).toBe("Schwab");
    expect(host.querySelector(".cv-src")?.textContent).toBe("Schwab");
    expect(host.querySelector(".cv-quote-line")?.textContent).toContain("SCHWAB · REAL-TIME · 10:52:03");
    v.dispose();
  });

  it("the last bar moves with the quote about once a second while New York is open, and a new bar starts in its turn", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    let trade = Date.UTC(2026, 11, 1, 15, 52);
    let last = 600.5;
    const calls = server({ quote: () => ({ symbol: "SPY", last, trade_time: trade, quote_time: trade, realtime: true, phase: "regular", src: "made-up" }) });
    const { v } = mount(PROBED, { range: "1D", size: "5m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SPY&size=5m&span=1%20D&source=schwab"]);
    const main = () => chartNow().series[0];
    const n0 = main().data.length;
    expect(main().updates.at(-1)).toMatchObject({ close: 600.5 });
    last = 601.75;
    await vi.advanceTimersByTimeAsync(1000);
    expect(main().updates.at(-1)).toMatchObject({ close: 601.75, high: 601.75 });
    expect(main().data.length).toBe(n0);
    trade = Date.UTC(2026, 11, 1, 15, 56);
    await vi.advanceTimersByTimeAsync(1000);
    expect(main().data.length).toBe(n0 + 1);
    expect(main().data.at(-1)).toMatchObject({ open: 601.75, close: 601.75 });
    const q = quotes(calls).length;
    expect(q).toBeGreaterThanOrEqual(3);
    expect(q).toBeLessThanOrEqual(4);
    v.dispose();
    await vi.advanceTimersByTimeAsync(5000);
    expect(quotes(calls).length).toBe(q);
  });

  it("no quote is asked while the tab is hidden, and slower when New York is closed", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    const calls = server({ quote: () => ({ symbol: "SPY", last: 600, regular_last: 600, trade_time: Date.UTC(2026, 11, 1, 21, 0), quote_time: Date.UTC(2026, 11, 1, 21, 0), realtime: true, phase: "closed", src: "made-up" }) });
    const { v } = mount({ ...SAFE, phase: "closed" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(10_000);
    expect(quotes(calls).length).toBe(1);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(quotes(calls).length).toBe(2);
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    await vi.advanceTimersByTimeAsync(180_000);
    expect(quotes(calls).length).toBe(2);
    v.dispose();
  });

  it("signed out: it opens on IBKR without wiping persisted pick", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.UTC(2026, 11, 1, 15, 52));
    const calls = server();
    localStorage.setItem("chart.source", JSON.stringify("schwab"));
    const m = mount({ ...SAFE, signed_in: false, words: "Schwab is signed out: sign in on Setup" });
    await m.v.show("SPY");
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SPY&size=1d&span=1%20Y"]);
    expect(m.v.source()).toBe("ibkr");
    expect(localStorage.getItem("chart.source")).toBe(JSON.stringify("schwab"));
    m.v.dispose();
  });

  it("a quote that fails is said in one line, and the chart stays", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    server({ quote: () => ({ problem: "Schwab answered 429: Too Many Requests", signed_out: false, phase: "regular" }) });
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(host.querySelector(".cv-src-line")?.textContent).toContain("Schwab answered 429");
    expect(host.querySelector(".cv-src-mark")?.textContent).toBe("no quote");
    expect(chartNow().series.length).toBeGreaterThan(0);
    v.dispose();
  });

  it("a zero from Schwab is no price: today's day bar never opens or lows at 0, and a zero last moves nothing", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    let last = 600.5;
    const trade = Date.UTC(2026, 11, 1, 15, 52);
    server({ quote: () => ({ symbol: "SPY", last, regular_last: last, open: 0, high: 0, low: 0, trade_time: trade, regular_time: trade, quote_time: trade, realtime: true, phase: "regular", session: TODAY, src: "made-up" }) });
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const main = () => chartNow().series[0];
    const today = main().data.at(-1);
    expect(today.time).toBe("2026-12-01");
    expect(today.open).toBeGreaterThan(0);
    expect(today.low).toBeGreaterThan(0);
    const n = main().updates.length;
    last = 0;
    await vi.advanceTimersByTimeAsync(1000);
    for (const u of main().updates.slice(n)) expect(u.close).toBeGreaterThan(0);
    expect(main().data.at(-1).close).toBe(600.5);
    expect(host.querySelector(".cv-src-mark")?.textContent).toBe("no price");
    v.dispose();
  });

  it("the last session's day bar is never moved by a trade outside its session, and today's starts with today's first regular trade", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    let q: any = { symbol: "THIN", last: 640, trade_time: Date.UTC(2026, 10, 30, 22, 30), regular_last: 601.2, regular_time: Date.UTC(2026, 10, 30, 20, 59, 59), quote_time: Date.UTC(2026, 11, 1, 15, 52), high: 645, low: 590, open: 0, realtime: true, phase: "regular", session: TODAY, src: "made-up" };
    server({ quote: () => q });
    const { v } = mount(SAFE);
    await v.show("THIN");
    await vi.advanceTimersByTimeAsync(3000);
    const main = () => chartNow().series[0];
    expect(main().data.at(-1)).toEqual({ time: "2026-11-30", open: 600, high: 602, low: 598, close: 601 });
    expect(main().data.length).toBe(22);
    expect(main().updates).toEqual([]);
    q = { ...q, last: 655, trade_time: Date.UTC(2026, 11, 1, 13, 0) };
    await vi.advanceTimersByTimeAsync(2000);
    expect(main().data.length).toBe(22);
    expect(main().updates).toEqual([]);
    q = { ...q, last: 603, trade_time: Date.UTC(2026, 11, 1, 15, 53), open: 603, high: 603, low: 603 };
    await vi.advanceTimersByTimeAsync(1000);
    expect(main().data.at(-1)).toMatchObject({ time: "2026-12-01", open: 603, high: 603, low: 603, close: 603 });
    expect(main().data.at(-2)).toEqual({ time: "2026-11-30", open: 600, high: 602, low: 598, close: 601 });
    v.dispose();
  });

  it("picking IBKR in the source menu reads IBKR and persists on this device", async () => {
    const calls = server();
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    pickIn(host, "source", "IBKR");
    await new Promise((r) => setTimeout(r, 20));
    expect(localStorage.getItem("chart.source")).toBe(JSON.stringify("ibkr"));
    expect(bars(calls).at(-1)).toBe("GET /api/market/bars?symbol=SPY&size=1d&span=1%20Y");
    v.dispose();
  });

  it("WEBULL picked, then IBKR before Webull's status came back: the late status changes nothing", async () => {
    const calls = server();
    const base = globalThis.fetch;
    let release: () => void = () => {};
    const late = new Promise<void>((r) => (release = r));
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      if (!path.startsWith("/api/webull/live/access")) return base(path, init);
      calls.push(`GET ${path}`);
      await late;
      return new Response(JSON.stringify({ access: { usable: true, words: "Access until Dec 21, 2026.", src: "x" }, offers: [{ size: "1d", span: "1 Y" }] }), { status: 200 });
    });
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    pickIn(host, "source", "Webull");
    await new Promise((r) => setTimeout(r, 5));
    pickIn(host, "source", "IBKR");
    await new Promise((r) => setTimeout(r, 20));
    expect(host.querySelector(".cv-src-name")?.textContent).toBe("IBKR");
    release();
    await new Promise((r) => setTimeout(r, 20));
    expect(bars(calls).some((c) => c.includes("source=webull"))).toBe(false);
    expect(bars(calls).at(-1)).toBe("GET /api/market/bars?symbol=SPY&size=1d&span=1%20Y");
    expect(host.querySelector(".cv-src-name")?.textContent).toBe("IBKR");
    v.dispose();
  });

  it("WEBULL picked, then another symbol before Webull's status came back: the new symbol stays on Schwab", async () => {
    const calls = server();
    const base = globalThis.fetch;
    let release: () => void = () => {};
    const late = new Promise<void>((r) => (release = r));
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      if (!path.startsWith("/api/webull/live/access")) return base(path, init);
      calls.push(`GET ${path}`);
      await late;
      return new Response(JSON.stringify({ access: { usable: true, words: "Access until Dec 21, 2026.", src: "x" }, offers: [{ size: "1d", span: "1 Y" }] }), { status: 200 });
    });
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    pickIn(host, "source", "Webull");
    await new Promise((r) => setTimeout(r, 5));
    await v.show("QQQ");
    await new Promise((r) => setTimeout(r, 20));
    release();
    await new Promise((r) => setTimeout(r, 20));
    expect(bars(calls).some((c) => c.includes("source=webull"))).toBe(false);
    expect(host.querySelector(".cv-src-name")?.textContent).toBe("Schwab");
    v.dispose();
  });
});

describe("Webull and Moomoo extended hours", () => {
  const WB = { usable: true, offers: [["1m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "" };
  const MM = { usable: true, offers: [["1m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "" };

  function mountWith(opts: Parameters<typeof chartView>[0]) {
    const v = chartView(opts);
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    return { v, host };
  }

  it("defaults Webull EXT to true with .cv-ext visible even when Schwab ext is false", async () => {
    localStorage.setItem("station.activeBroker", "webull");
    const calls = server();
    const { v, host } = mountWith({ schwab: { ...SAFE, ext: false }, webull: WB, state: { range: "1D", size: "1m" } });
    await v.show("WIMI");
    await new Promise((r) => setTimeout(r, 20));
    const extBtn = host.querySelector(".cv-ext") as HTMLButtonElement;
    expect(extBtn).toBeTruthy();
    expect(extBtn.hidden).toBe(false);
    expect(extBtn.getAttribute("aria-pressed")).toBe("true");
    expect(v.state().ext).toBe(true);
    expect(bars(calls).at(-1)).toBe("GET /api/market/bars?symbol=WIMI&size=1m&span=1%20D&source=webull&ext=1");
    v.dispose();
  });

  it("honors explicit chart.ext=false or state.ext=false on Webull, and clicking EXT turns on &ext=1", async () => {
    localStorage.setItem("station.activeBroker", "webull");
    localStorage.setItem("chart.ext", "false");
    const calls1 = server();
    const m1 = mountWith({ schwab: { ...SAFE, ext: false }, webull: WB, state: { range: "1D", size: "1m" } });
    await m1.v.show("WIMI");
    await new Promise((r) => setTimeout(r, 20));
    const extBtn1 = m1.host.querySelector(".cv-ext") as HTMLButtonElement;
    expect(extBtn1.hidden).toBe(false);
    expect(extBtn1.getAttribute("aria-pressed")).toBe("false");
    expect(m1.v.state().ext).toBe(false);
    expect(bars(calls1).at(-1)).toBe("GET /api/market/bars?symbol=WIMI&size=1m&span=1%20D&source=webull");
    extBtn1.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(extBtn1.getAttribute("aria-pressed")).toBe("true");
    expect(m1.v.state().ext).toBe(true);
    expect(bars(calls1).at(-1)).toBe("GET /api/market/bars?symbol=WIMI&size=1m&span=1%20D&source=webull&ext=1");
    m1.v.dispose();

    localStorage.clear();
    localStorage.setItem("station.activeBroker", "webull");
    const calls2 = server();
    const m2 = mountWith({ schwab: { ...SAFE, ext: false }, webull: WB, state: { range: "1D", size: "1m", ext: false } });
    await m2.v.show("WIMI");
    await new Promise((r) => setTimeout(r, 20));
    const extBtn2 = m2.host.querySelector(".cv-ext") as HTMLButtonElement;
    expect(extBtn2.getAttribute("aria-pressed")).toBe("false");
    expect(bars(calls2).at(-1)).toBe("GET /api/market/bars?symbol=WIMI&size=1m&span=1%20D&source=webull");
    extBtn2.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(extBtn2.getAttribute("aria-pressed")).toBe("true");
    expect(bars(calls2).at(-1)).toBe("GET /api/market/bars?symbol=WIMI&size=1m&span=1%20D&source=webull&ext=1");
    m2.v.dispose();
  });

  it("keeps explicit state.ext=true on Webull and Moomoo when Schwab is signed out with ext=false", async () => {
    localStorage.setItem("station.activeBroker", "webull");
    const wbCalls = server();
    const mWb = mountWith({ schwab: { ...SAFE, signed_in: false, ext: false }, webull: WB, state: { range: "1D", size: "1m", ext: true } });
    await mWb.v.show("WIMI");
    await new Promise((r) => setTimeout(r, 20));
    expect(mWb.v.state().ext).toBe(true);
    expect(bars(wbCalls).at(-1)).toBe("GET /api/market/bars?symbol=WIMI&size=1m&span=1%20D&source=webull&ext=1");
    mWb.v.dispose();

    localStorage.clear();
    localStorage.setItem("station.activeBroker", "moomoo");
    const mmCalls = server();
    const mMm = mountWith({ schwab: { ...SAFE, signed_in: false, ext: false }, moomoo: MM, state: { range: "1D", size: "1m", ext: true } });
    await mMm.v.show("WIMI");
    await new Promise((r) => setTimeout(r, 20));
    expect(mMm.v.state().ext).toBe(true);
    expect((mMm.host.querySelector(".cv-ext") as HTMLButtonElement).getAttribute("aria-pressed")).toBe("true");
    expect(bars(mmCalls).at(-1)).toBe("GET /api/market/bars?symbol=WIMI&size=1m&span=1%20D&source=moomoo&ext=1");
    mMm.v.dispose();
  });

  it("does not clear Webull EXT when Schwab restatus polls ext=false", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    localStorage.setItem("station.activeBroker", "webull");
    server();
    const base = globalThis.fetch;
    let statusPolls = 0;
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      if (path === "/api/schwab/chart") {
        statusPolls++;
        return new Response(JSON.stringify({ ...SAFE, ext: false }), { status: 200 });
      }
      return base(path, init);
    });
    const { v, host } = mountWith({ schwab: { ...SAFE, ext: true }, webull: WB, state: { range: "1D", size: "1m" } });
    await v.show("WIMI");
    await vi.advanceTimersByTimeAsync(50);
    const extBtn = host.querySelector(".cv-ext") as HTMLButtonElement;
    expect(extBtn.getAttribute("aria-pressed")).toBe("true");
    expect(v.state().ext).toBe(true);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(statusPolls).toBeGreaterThanOrEqual(1);
    expect(extBtn.getAttribute("aria-pressed")).toBe("true");
    expect(v.state().ext).toBe(true);
    v.dispose();
  });
});

describe("Alpaca extended hours and live quotes", () => {
  const AL = {
    usable: true,
    configured: true,
    feed: "sip",
    stream_connected: true,
    offers: [["1m", "1 D"], ["5m", "1 D"], ["1d", "1 Y"]] as [string, string][],
    words: "",
    src: "Alpaca SIP",
  };

  it("measures the day's volume against its normal only when both are of the whole market", async () => {
    localStorage.setItem("station.activeBroker", "alpaca");
    const badge = async (feed: string, stats: object) => {
      vi.stubGlobal("fetch", async (path: string) => {
        const body = path.startsWith("/api/market/bars")
          ? { bars: session(85, 300), src: "Alpaca bars", feed, read_at_utc: "2026-12-01T15:52:00Z", source: "alpaca", volume_stats: stats }
          : path.startsWith("/api/alpaca/quotes")
            ? { feed, stream_connected: true, quotes: [{ symbol: "NVDA", last: 600, close: 599, volume: 40_000, last_trade_ms: Date.UTC(2026, 11, 1, 15, 52), source: "alpaca", feed }] }
            : { drawings: [], overlays: [], cap: 100 };
        return new Response(JSON.stringify(body), { status: 200 });
      });
      const v = chartView({ schwab: { ...SAFE, ext: false }, alpaca: { ...AL, feed }, state: { range: "1D", size: "5m" } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      await v.show("NVDA");
      await vi.waitFor(() => expect(host.querySelector(".cv-vol-pill")!.textContent).toContain("CUR"));
      const title = host.querySelector(".cv-vol-pill")!.getAttribute("title")!;
      v.dispose();
      return title;
    };
    const stats = { current_vol: null, avg_vol_20d: 8_000, rel_vol: null, basis: "day" };
    expect(await badge("sip", stats)).toContain("RVOL: 5x (day)");
    expect(await badge("iex", stats)).not.toContain("(day)");
    expect(await badge("iex", { current_vol: 24_000_000, avg_vol_20d: 8_000_000, rel_vol: 3, basis: "day" })).toMatch(/Day vol: 24.00M.*RVOL: 3x \(day\)/);
  });

  it("requests source=alpaca&ext=1, shows ALPACA · SIP · LIVE, and polls /api/alpaca/quotes without calling Schwab", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    localStorage.setItem("station.activeBroker", "alpaca");
    const calls: string[] = [];
    let last = 600.8;
    const trade = Date.UTC(2026, 11, 1, 15, 52);
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      calls.push(`${init.method ?? "GET"} ${path}`);
      if (path.startsWith("/api/market/bars")) {
        return new Response(
          JSON.stringify({
            bars: session(85, 300),
            src: "Alpaca SIP bars",
            feed: "sip",
            read_at_utc: "2026-12-01T15:52:00Z",
            source: "alpaca",
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/alpaca/quotes")) {
        return new Response(
          JSON.stringify({
            feed: "sip",
            stream_connected: true,
            quotes: [
              {
                symbol: "NVDA",
                last,
                bid: last - 0.05,
                ask: last + 0.05,
                open: 598,
                high: last + 0.2,
                low: 597,
                close: 599,
                volume: 10_000,
                last_trade_ms: trade,
                source: "alpaca",
                feed: "sip",
                src: "Alpaca SIP stream",
              },
            ],
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/drawings?")) {
        return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "table drawings" }), { status: 200 });
      }
      return new Response(JSON.stringify({ error: "unexpected" }), { status: 404 });
    });

    const v = chartView({ schwab: { ...SAFE, ext: false }, alpaca: AL, state: { range: "1D", size: "5m" } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);

    await v.show("NVDA");
    await vi.advanceTimersByTimeAsync(50);

    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=NVDA&size=5m&span=1%20D&source=alpaca&ext=1"]);
    const extBtn = host.querySelector(".cv-ext") as HTMLButtonElement;
    expect(extBtn.hidden).toBe(false);
    expect(extBtn.getAttribute("aria-pressed")).toBe("true");
    expect(host.querySelector(".cv-src")?.textContent).toBe("Alpaca SIP");
    expect(host.querySelector(".cv-src-about")?.textContent).toContain("as a live stream");
    expect(quotes(calls)).toEqual([]);

    const alpacaQuotes = () => calls.filter((c) => c.includes("/api/alpaca/quotes?symbols=NVDA"));
    expect(alpacaQuotes().length).toBeGreaterThanOrEqual(1);
    const main = () => chartNow().series[0];
    expect(main().updates.at(-1)).toMatchObject({ close: 600.8 });

    last = 602.4;
    await vi.advanceTimersByTimeAsync(1500);
    expect(main().updates.at(-1)).toMatchObject({ close: 602.4, high: 602.4 });
    expect(quotes(calls)).toEqual([]);

    const nQuotesBeforeDispose = alpacaQuotes().length;
    v.dispose();
    await vi.advanceTimersByTimeAsync(5000);
    expect(alpacaQuotes().length).toBe(nQuotesBeforeDispose);
  });

  it("streams real-time SSE ticks from /api/alpaca/stream into second candles (5s) and closes EventSource on dispose", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    localStorage.setItem("station.activeBroker", "alpaca");
    const sources: FakeES[] = [];
    class FakeES {
      url: string;
      listeners = new Map<string, ((e: Event) => void)[]>();
      onerror: ((e: Event) => void) | null = null;
      closed = false;
      constructor(url: string) {
        this.url = url;
        sources.push(this);
      }
      addEventListener(kind: string, fn: (e: Event) => void) {
        const list = this.listeners.get(kind) ?? [];
        list.push(fn);
        this.listeners.set(kind, list);
      }
      emit(kind: string, data: unknown) {
        const ev = { data: JSON.stringify(data) } as MessageEvent;
        for (const fn of this.listeners.get(kind) ?? []) fn(ev);
      }
      close() {
        this.closed = true;
      }
    }
    vi.stubGlobal("EventSource", FakeES);
    const barEnd = Date.UTC(2026, 11, 1, 15, 52, 0);
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/market/bars")) {
        return new Response(
          JSON.stringify({
            bars: session(85, 300),
            src: "Alpaca SIP bars",
            feed: "sip",
            read_at_utc: "2026-12-01T15:52:00Z",
            source: "alpaca",
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/alpaca/quotes")) {
        return new Response(
          JSON.stringify({ feed: "sip", stream_connected: true, quotes: [] }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/drawings?")) {
        return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "table drawings" }), { status: 200 });
      }
      return new Response(JSON.stringify({ error: "unexpected" }), { status: 404 });
    });

    const v = chartView({ schwab: { ...SAFE, ext: false }, alpaca: AL, state: { range: "1D", size: "1m" } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);

    await v.show("NVDA");
    await vi.advanceTimersByTimeAsync(50);
    expect(sources).toHaveLength(1);
    expect(sources[0].url).toBe("/api/alpaca/stream?symbol=NVDA");

    // Pick 5s second-level timeframe
    const btn5s = [...host.querySelectorAll<HTMLButtonElement>(".cv-tf-strip .cv-tf-q")].find((b) => b.textContent === "5s")!;
    btn5s.click();
    await vi.advanceTimersByTimeAsync(50);
    expect(chartNow().timeScale().opts.at(-1)).toMatchObject({ secondsVisible: true });

    const es = sources.at(-1)!;
    es.emit("ready", { ok: true, symbol: "NVDA", feed: "sip", stream_connected: true, recent_trades: [] });
    es.emit("tick", { symbol: "NVDA", last: 601.25, size: 10, trade_ms: barEnd + 62_000, feed: "sip" });
    es.emit("tick", { symbol: "NVDA", last: 601.9, size: 5, trade_ms: barEnd + 63_000, feed: "sip" });

    const lastUpdate = chartNow().series[0].updates.at(-1);
    expect(lastUpdate).toMatchObject({ open: 601.25, high: 601.9, low: 601.25, close: 601.9 });

    v.dispose();
    expect(sources.every((s) => s.closed)).toBe(true);
  });

  it("streams real-time Schwab SSE quotes and ticks from /api/schwab/stream with WS badge, fallback poll, and clean close", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    localStorage.setItem("station.activeBroker", "schwab");
    const sources: FakeES[] = [];
    class FakeES {
      url: string;
      listeners = new Map<string, ((e: Event) => void)[]>();
      onerror: ((e: Event) => void) | null = null;
      closed = false;
      constructor(url: string) {
        this.url = url;
        sources.push(this);
      }
      addEventListener(kind: string, fn: (e: Event) => void) {
        const list = this.listeners.get(kind) ?? [];
        list.push(fn);
        this.listeners.set(kind, list);
      }
      emit(kind: string, data: unknown) {
        const ev = { data: JSON.stringify(data) } as MessageEvent;
        for (const fn of this.listeners.get(kind) ?? []) fn(ev);
      }
      close() {
        this.closed = true;
      }
    }
    vi.stubGlobal("EventSource", FakeES);
    let quotePolls = 0;
    const barEnd = Date.UTC(2026, 11, 1, 15, 52, 0);
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/market/bars")) {
        return new Response(
          JSON.stringify({
            symbol: "SPY",
            size: "1m",
            span: "1 D",
            intraday: true,
            bars: session(85, 300),
            src: "Schwab price history",
            read_at_utc: "2026-12-01T15:52:00Z",
            source: "schwab",
            phase: "regular",
            session: { day: "2026-12-01", trading: true, open: "09:30", close: "16:00" },
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/schwab/quote")) {
        quotePolls++;
        return new Response(
          JSON.stringify({
            symbol: "SPY",
            last: 601.0,
            bid: 600.99,
            ask: 601.01,
            close: 600.0,
            prev_close: 600.0,
            quote_time: barEnd,
            trade_time: barEnd,
            age_s: 1,
            realtime: true,
            phase: "regular",
            src: "Schwab REST",
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/drawings?")) {
        return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "table drawings" }), { status: 200 });
      }
      return new Response(JSON.stringify({ error: "unexpected" }), { status: 404 });
    });

    const v = chartView({ schwab: { ...PROBED, ext: false }, state: { range: "1D", size: "1m" } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);

    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(sources).toHaveLength(1);
    expect(sources[0].url).toBe("/api/schwab/stream?symbol=SPY");
    const initialPolls = quotePolls;

    // Select 5s timeframe and stream live Schwab quote + tick events.
    const btn5s = [...host.querySelectorAll<HTMLButtonElement>(".cv-tf-strip .cv-tf-q")].find((b) => b.textContent === "5s")!;
    btn5s.click();
    await vi.advanceTimersByTimeAsync(50);

    const es = sources.at(-1)!;
    es.emit("ready", { ok: true, symbol: "SPY", signed_in: true, stream_connected: true, recent_trades: [] });
    es.emit("quote", {
      symbol: "SPY",
      last: 601.5,
      bid: 601.49,
      ask: 601.5,
      close: 600.0,
      prev_close: 600.0,
      quote_time: barEnd + 61_000,
      trade_time: barEnd + 61_000,
      age_s: 0,
      realtime: true,
      src: "Schwab Streamer (real-time)",
    });
    es.emit("tick", {
      time: Math.floor((barEnd + 62_000) / 1000) - 5 * 3600,
      time_ms: barEnd + 62_000,
      price: 601.8,
      size: 25,
      side: "BUY",
    });

    expect(host.querySelector(".cv-quote-line")?.textContent).toContain(" · WS");
    const lastUpdate = chartNow().series[0].updates.at(-1);
    expect(lastUpdate).toMatchObject({ high: 601.8, close: 601.8 });

    // No repeated REST polling while SSE is connected.
    await vi.advanceTimersByTimeAsync(4000);
    expect(quotePolls).toBe(initialPolls);

    // On SSE error, closes stream and falls back to REST poll.
    es.onerror?.(new Event("error"));
    expect(es.closed).toBe(true);
    await vi.advanceTimersByTimeAsync(2000);
    expect(quotePolls).toBeGreaterThan(initialPolls);

    v.dispose();
    expect(sources.every((s) => s.closed)).toBe(true);
  });

  it("keeps lower Volume and RSI panes firm without removePane when a new live bar opens, and supports Overlay (behind) volume z-order", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    localStorage.setItem("station.activeBroker", "alpaca");
    const initBars = session(85, 300); // ends at 10:50 NY
    let quoteLast = 601.5;
    let quoteMs = Date.UTC(2026, 11, 1, 15, 55, 10); // 10:55:10 NY -> opens a brand-new 5m bar (grew=true)
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/market/bars")) {
        return new Response(JSON.stringify({ bars: initBars, src: "Alpaca SIP bars", feed: "sip", read_at_utc: "2026-12-01T15:52:00Z", source: "alpaca" }), { status: 200 });
      }
      if (path.startsWith("/api/alpaca/quotes")) {
        return new Response(
          JSON.stringify({
            feed: "sip",
            stream_connected: true,
            quotes: [{ symbol: "NVDA", last: quoteLast, last_trade_ms: quoteMs, source: "alpaca", feed: "sip" }],
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/drawings?")) {
        return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "table drawings" }), { status: 200 });
      }
      return new Response(JSON.stringify({ error: "unexpected" }), { status: 404 });
    });

    const v = chartView({ schwab: { ...SAFE, ext: false }, alpaca: AL, state: { range: "1D", size: "5m", inds: ["volume", "rsi"] } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);

    await v.show("NVDA");
    await vi.advanceTimersByTimeAsync(50);

    const ch = chartNow();
    expect(ch.panes()).toHaveLength(3); // 0: candles, 1: volume, 2: RSI
    ch.panes()[2].setHeight(140);
    ch.removePaneCount = 0;

    // Trigger another quote poll in the new 10:55 bucket & verify no pane teardown
    quoteLast = 603.2;
    quoteMs = Date.UTC(2026, 11, 1, 16, 0, 5); // 11:00:05 NY -> opens yet another 5m bar!
    await vi.advanceTimersByTimeAsync(600);

    expect(ch.removePaneCount).toBe(0);
    expect(ch.panes()[2].getHeight()).toBe(140);
    expect(ch.series[0].data.at(-1)).toMatchObject({ close: 603.2 });

    // Switch Volume to Overlay (behind) directly from the Indicators menu
    menuBtn(host, "ind").click();
    const volToggle = document.querySelector<HTMLButtonElement>("body > .qt-ind-studio .qt-vol-mode")!;
    expect(volToggle.textContent).toBe("Separate pane");
    volToggle.click();

    const chAfter = chartNow();
    const vol = chAfter.series.find((s: any) => s.opts.priceScaleId === "vol");
    expect(vol.paneIndex).toBe(0);
    expect(vol.order).toBe(0);

    v.dispose();
  });

  it("classifies NY session phases via sessionPhaseAt and keeps 30s on 1m base across symbol/source switches", async () => {
    const s = { day: "2026-12-01", trading: true, close: "16:00" };
    // Dec 1, 2026 is EST (UTC-5)
    expect(sessionPhaseAt(Date.UTC(2026, 11, 1, 13, 0), s)).toBe("pre"); // 08:00 ET
    expect(sessionPhaseAt(Date.UTC(2026, 11, 1, 15, 0), s)).toBe("regular"); // 10:00 ET
    expect(sessionPhaseAt(Date.UTC(2026, 11, 1, 22, 30), s)).toBe("post"); // 17:30 ET
    expect(sessionPhaseAt(Date.UTC(2026, 11, 2, 2, 0), s)).toBe("night"); // 21:00 ET Tue
    expect(sessionPhaseAt(Date.UTC(2026, 11, 5, 15, 0), s)).toBe("closed"); // Saturday

    localStorage.setItem("station.activeBroker", "alpaca");
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (path: string) => {
      calls.push(path);
      if (path.startsWith("/api/market/bars")) {
        return new Response(
          JSON.stringify({ bars: session(90, 60), src: "bars", feed: "sip", read_at_utc: "2026-12-01T15:59:00Z", source: "alpaca" }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/alpaca/quotes")) return new Response(JSON.stringify({ feed: "sip", quotes: [] }), { status: 200 });
      if (path.startsWith("/api/alpaca/trades")) return new Response(JSON.stringify({ symbol: "NVDA", feed: "sip", ticks: [] }), { status: 200 });
      if (path.startsWith("/api/webull/live/access")) {
        return new Response(
          JSON.stringify({ access: { usable: true, words: "", src: "wb" }, offers: [{ size: "1m", span: "1 D" }, { size: "1d", span: "1 Y" }] }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/webull/quotes")) return new Response(JSON.stringify({ quotes: [] }), { status: 200 });
      if (path.startsWith("/api/webull/ticks")) return new Response(JSON.stringify({ ticks: [] }), { status: 200 });
      if (path.startsWith("/api/drawings?")) return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "d" }), { status: 200 });
      return new Response(JSON.stringify({}), { status: 200 });
    });

    const wb = { usable: true, offers: [["1m", "1 D"], ["5m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "" };
    const v = chartView({ schwab: { ...SAFE, ext: false }, alpaca: AL, webull: wb, state: { range: "1D", size: "5m" } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);

    await v.show("NVDA");
    // Switch to 30s custom second timeframe -> must request 1m base (not 5m)
    const btn30s = [...host.querySelectorAll<HTMLButtonElement>(".cv-tf-strip .cv-tf-q")].find((b) => b.textContent === "30s")!;
    btn30s.click();
    await new Promise((r) => setTimeout(r, 30));
    expect(bars(calls).at(-1)).toContain("size=1m");
    expect(bars(calls).at(-1)).not.toContain("size=5m");

    // Switching symbol while on 30s stays on 1m (never regresses to 5m)
    await v.show("AAPL");
    await new Promise((r) => setTimeout(r, 30));
    expect(bars(calls).at(-1)).toBe("/api/market/bars?symbol=AAPL&size=1m&span=1%20D&source=alpaca&ext=1");

    // Switching source to Webull while on 30s stays on 1m
    pickIn(host, "source", "Webull");
    await new Promise((r) => setTimeout(r, 30));
    expect(bars(calls).at(-1)).toBe("/api/market/bars?symbol=AAPL&size=1m&span=1%20D&source=webull&ext=1");
    v.dispose();
  });

  it("ignores stale prior-day Webull last_trade_ms ticks and uses ext_trade_ms during extended hours", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.UTC(2026, 11, 1, 21, 30, 5)); // 2026-12-01 16:30:05 NY ("post")
    localStorage.setItem("station.activeBroker", "webull");
    const initBars = session(90, 60); // 2026-12-01 09:30..10:59 NY
    const yesterdayMs = Date.UTC(2026, 10, 30, 20, 0, 0); // 2026-11-30 15:00 NY
    let useFreshExt = false;
    let quotePolls = 0;
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/market/bars")) {
        return new Response(JSON.stringify({ bars: initBars, src: "Webull 1m", read_at_utc: "2026-12-01T21:30:05Z", source: "webull" }), { status: 200 });
      }
      if (path.startsWith("/api/webull/ticks")) {
        return new Response(JSON.stringify({ symbol: "WIMI", ticks: [] }), { status: 200 });
      }
      if (path.startsWith("/api/webull/quotes")) {
        quotePolls++;
        if (!useFreshExt) {
          // Stale yesterday last_trade_ms paired with ext_last -> must NOT wipe today's bars!
          return new Response(
            JSON.stringify({
              quotes: [
                {
                  symbol: "WIMI",
                  last: 1.4,
                  ext_last: 2.48,
                  last_trade_ms: yesterdayMs,
                  quote_time_ms: yesterdayMs,
                  source: "webull",
                },
              ],
            }),
            { status: 200 },
          );
        }
        // Valid today ext_trade_ms -> updates today's 30s live candle safely!
        return new Response(
          JSON.stringify({
            quotes: [
              {
                symbol: "WIMI",
                last: 1.4,
                ext_last: 602.5,
                last_trade_ms: yesterdayMs,
                ext_trade_ms: Date.UTC(2026, 11, 1, 21, 30, 5), // 16:30:05 NY
                source: "webull",
              },
            ],
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/drawings?")) {
        return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "d" }), { status: 200 });
      }
      return new Response(JSON.stringify({ error: "unexpected" }), { status: 404 });
    });

    const wb = { usable: true, offers: [["1m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "" };
    const v = chartView({ schwab: { ...SAFE, signed_in: false, ext: false }, webull: wb, state: { range: "1D", size: "1m" } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);

    await v.show("WIMI");
    const btn30s = [...host.querySelectorAll<HTMLButtonElement>(".cv-tf-strip .cv-tf-q")].find((b) => b.textContent === "30s")!;
    btn30s.click();
    await vi.advanceTimersByTimeAsync(100);

    // Webull quotes with yesterday's timestamp: today's 90 bars must stay intact & no 2.48 candle!
    const ch = chartNow();
    expect(ch.series[0].data.length).toBeGreaterThanOrEqual(80);
    expect(ch.series[0].data.some((b: any) => b.close === 2.48)).toBe(false);

    // Enable fresh today's ext_trade_ms and advance past the 3000ms around-hours cadence
    const pollsBefore = quotePolls;
    useFreshExt = true;
    await vi.advanceTimersByTimeAsync(3_100);
    expect(quotePolls).toBeGreaterThan(pollsBefore);
    expect(ch.series[0].updates.at(-1)).toMatchObject({ close: 602.5 });
    expect(ch.series[0].data.length).toBeGreaterThanOrEqual(80);
    v.dispose();
  });

  it("backs off Webull quote polling for 15s when the 150 req/min limit is reported", async () => {
    vi.useFakeTimers();
    const tBase = Date.UTC(2026, 11, 1, 15, 59, 0); // 10:59:00 NY (regular)
    vi.setSystemTime(tBase + 5_000);
    localStorage.setItem("station.activeBroker", "webull");
    const initBars = session(90, 60);
    let quotePolls = 0;

    try {
      vi.stubGlobal("fetch", async (path: string) => {
        if (path.startsWith("/api/market/bars")) {
          return new Response(
            JSON.stringify({ bars: initBars, src: "Webull 1m", read_at_utc: new Date(tBase + 5_000).toISOString(), source: "webull" }),
            { status: 200 },
          );
        }
        if (path.startsWith("/api/webull/quotes")) {
          quotePolls++;
          return new Response(
            JSON.stringify({
              quotes: [],
              problem: "not asked: 150 market-data requests to Webull within 60 seconds already; nothing more was asked, try again shortly",
            }),
            { status: 200 },
          );
        }
        if (path.startsWith("/api/drawings?")) {
          return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "d" }), { status: 200 });
        }
        return new Response(JSON.stringify({}), { status: 200 });
      });

      const wb = { usable: true, offers: [["1m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "" };
      const v = chartView({ schwab: { ...SAFE, signed_in: false, ext: false }, webull: wb, state: { range: "1D", size: "1m" } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);

      await v.show("SEGG");
      await vi.advanceTimersByTimeAsync(100);
      expect(quotePolls).toBe(1);

      await vi.advanceTimersByTimeAsync(5_000);
      expect(quotePolls).toBe(1);

      await vi.advanceTimersByTimeAsync(10_100);
      expect(quotePolls).toBe(2);

      v.dispose();
    } finally {
      vi.useRealTimers();
    }
  });

  it("backfills historical second candles from Alpaca, Webull, and Moomoo (reading volume ?? size) with continuous VWAP", async () => {
    const initBars = session(90, 60).map((b, i) => ({ ...b, vwap: 600 + i * 0.001 }));
    const tBase = Date.UTC(2026, 11, 1, 15, 58, 0); // 10:58:00 NY
    const calls: string[] = [];

    // 1) Alpaca backfill (/api/alpaca/trades) + VWAP continuity
    localStorage.setItem("station.activeBroker", "alpaca");
    vi.stubGlobal("fetch", async (path: string) => {
      calls.push(path);
      if (path.startsWith("/api/market/bars")) {
        return new Response(JSON.stringify({ bars: initBars, src: "bars", feed: "sip", read_at_utc: "2026-12-01T15:59:00Z", source: "alpaca" }), { status: 200 });
      }
      if (path.startsWith("/api/alpaca/trades")) {
        return new Response(
          JSON.stringify({
            symbol: "NVDA",
            feed: "sip",
            ticks: [
              { time_ms: tBase + 5_000, price: 601.0, volume: 100 },
              { time_ms: tBase + 35_000, price: 602.0, volume: 150 },
              { time_ms: tBase + 65_000, price: 603.0, volume: 200 },
            ],
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/alpaca/quotes")) return new Response(JSON.stringify({ feed: "sip", quotes: [] }), { status: 200 });
      if (path.startsWith("/api/webull/live/access")) {
        return new Response(
          JSON.stringify({ access: { usable: true, words: "", src: "wb" }, offers: [{ size: "1m", span: "1 D" }, { size: "1d", span: "1 Y" }] }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/webull/ticks")) {
        return new Response(
          JSON.stringify({
            symbol: "NVDA",
            ticks: [
              { time_ms: tBase + 10_000, price: 601.5, volume: 40 },
              { time_ms: tBase + 40_000, price: 602.5, volume: 60 },
            ],
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/webull/quotes")) return new Response(JSON.stringify({ quotes: [] }), { status: 200 });
      if (path.startsWith("/api/moomoo/status")) {
        return new Response(
          JSON.stringify({ key: { present: true, dir: "/k", files: [] }, offers: [{ size: "1m", span: "1 D" }, { size: "1d", span: "1 Y" }] }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/moomoo/quota")) return new Response(JSON.stringify({ history: { used: 1, available: 99 } }), { status: 200 });
      if (path.startsWith("/api/moomoo/ticks")) {
        return new Response(
          JSON.stringify({
            ticks: [
              { time_ms: tBase + 12_000, price: 601.8, size: 75 },
              { time_ms: tBase + 42_000, price: 602.8, size: 90 },
            ],
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/moomoo/live")) return new Response(JSON.stringify({ connected: true, quote: null }), { status: 200 });
      if (path.startsWith("/api/drawings?")) return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "d" }), { status: 200 });
      return new Response(JSON.stringify({}), { status: 200 });
    });

    const wb = { usable: true, offers: [["1m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "" };
    const mm = { usable: true, offers: [["1m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "" };
    const v = chartView({ schwab: { ...SAFE, ext: false }, alpaca: AL, webull: wb, moomoo: mm, state: { range: "1D", size: "1m", inds: ["volume", "vwap"] } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);

    await v.show("NVDA");
    const btn30s = [...host.querySelectorAll<HTMLButtonElement>(".cv-tf-strip .cv-tf-q")].find((b) => b.textContent === "30s")!;
    btn30s.click();
    await new Promise((r) => setTimeout(r, 40));

    expect(calls.some((p) => p.startsWith("/api/alpaca/trades?symbol=NVDA"))).toBe(true);
    let ch = chartNow();
    // Main candles include multiple second bars (601, 602, 603) and VWAP extends through the final bar
    expect(ch.series[0].data.slice(-3).map((b: any) => b.close)).toEqual([601, 602, 603]);
    const vwapSeries = ch.series.find((s: any) => s.opts?.color === "#5fd3ff");
    expect(vwapSeries.data.length).toBe(ch.series[0].data.length);

    // 2) Switch to Webull -> calls /api/webull/ticks
    pickIn(host, "source", "Webull");
    await new Promise((r) => setTimeout(r, 40));
    expect(calls.some((p) => p.startsWith("/api/webull/ticks?symbol=NVDA"))).toBe(true);
    ch = chartNow();
    expect(ch.series[0].data.slice(-2).map((b: any) => b.close)).toEqual([601.5, 602.5]);

    // 3) Switch to Moomoo -> calls /api/moomoo/ticks and reads `size` into volume
    pickIn(host, "source", "Moomoo");
    await new Promise((r) => setTimeout(r, 40));
    expect(calls.some((p) => p.startsWith("/api/moomoo/ticks?symbol=NVDA"))).toBe(true);
    ch = chartNow();
    expect(ch.series[0].data.slice(-2).map((b: any) => b.close)).toEqual([601.8, 602.8]);
    const volSeries = ch.series.find((s: any) => s.opts?.priceScaleId === "vol");
    expect(volSeries.data.slice(-2).map((b: any) => b.value)).toEqual([75, 90]);
    v.dispose();
  });

  it("refreshes Webull 30s ticks periodically, preserves ms open/close order, and ignores stale quote snapshots", async () => {
    vi.useFakeTimers();
    const tBase = Date.UTC(2026, 11, 1, 15, 59, 0); // 10:59:00 NY
    vi.setSystemTime(tBase + 5_000);
    localStorage.setItem("station.activeBroker", "webull");
    const initBars = session(90, 60);
    let tickCalls = 0;
    let quoteMs = tBase + 500;
    let quotePx = 599.0;

    try {
      vi.stubGlobal("fetch", async (path: string) => {
        if (path.startsWith("/api/market/bars")) {
          return new Response(
            JSON.stringify({ bars: initBars, src: "Webull 1m", read_at_utc: new Date(tBase + 5_000).toISOString(), source: "webull" }),
            { status: 200 },
          );
        }
        if (path.startsWith("/api/webull/ticks")) {
          tickCalls++;
          if (tickCalls === 1) {
            return new Response(
              JSON.stringify({
                symbol: "NVDA",
                ticks: [
                  { time_ms: tBase + 100, price: 601.0, volume: 40 },
                  { time_ms: tBase + 900, price: 601.5, volume: 60 },
                ],
              }),
              { status: 200 },
            );
          }
          return new Response(
            JSON.stringify({
              symbol: "NVDA",
              ticks: [
                { time_ms: tBase + 900, price: 601.5, volume: 60 },
                { time_ms: tBase + 31_000, price: 602.1, volume: 50 },
                { time_ms: tBase + 35_000, price: 602.4, volume: 80 },
              ],
            }),
            { status: 200 },
          );
        }
        if (path.startsWith("/api/webull/quotes")) {
          return new Response(
            JSON.stringify({
              quotes: [{ symbol: "NVDA", last: quotePx, last_trade_ms: quoteMs, quote_time_ms: quoteMs, source: "webull" }],
            }),
            { status: 200 },
          );
        }
        if (path.startsWith("/api/drawings?")) {
          return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "d" }), { status: 200 });
        }
        return new Response(JSON.stringify({}), { status: 200 });
      });

      const wb = { usable: true, offers: [["1m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "" };
      const v = chartView({ schwab: { ...SAFE, signed_in: false, ext: false }, webull: wb, state: { range: "1D", size: "1m", inds: ["volume"] } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);

      await v.show("NVDA");
      const btn30s = [...host.querySelectorAll<HTMLButtonElement>(".cv-tf-strip .cv-tf-q")].find((b) => b.textContent === "30s")!;
      btn30s.click();
      await vi.advanceTimersByTimeAsync(100);

      expect(tickCalls).toBe(1);
      let ch = chartNow();
      expect(ch.series[0].data.at(-1)).toMatchObject({ open: 601.0, close: 601.5 });
      let vol = ch.series.find((s: any) => s.opts?.priceScaleId === "vol");
      expect(vol.data.at(-1).value).toBe(100);

      // Advance so quote snapshot advances into 10:59:30 (Vol 0 interim bar; regular cadence is 1500ms)
      quoteMs = tBase + 35_000;
      quotePx = 602.0;
      await vi.advanceTimersByTimeAsync(1_600);
      ch = chartNow();
      expect(ch.series[0].updates.at(-1)).toMatchObject({ close: 602.0 });

      // Advance past SECOND_BACKFILL_REFRESH_MS (6s) so ticks refresh replaces Vol 0 interim with real trades + volume
      await vi.advanceTimersByTimeAsync(6_000);
      expect(tickCalls).toBeGreaterThanOrEqual(2);
      ch = chartNow();
      expect(ch.series[0].data.at(-2)).toMatchObject({ open: 601.0, close: 601.5 });
      expect(ch.series[0].data.at(-1)).toMatchObject({ open: 602.1, high: 602.4, low: 602.1, close: 602.4 });
      vol = ch.series.find((s: any) => s.opts?.priceScaleId === "vol");
      expect(vol.data.at(-2).value).toBe(100);
      expect(vol.data.at(-1).value).toBe(130);

      v.dispose();
    } finally {
      vi.useRealTimers();
    }
  });

  it("caps sparse barSpacing at 22px and uses 4-decimal priceFormat for sub-$1 tickers vs 2-decimal for >= $1", async () => {
    localStorage.setItem("station.activeBroker", "schwab");
    const t0 = Math.floor(Date.UTC(2026, 11, 18, 16, 30, 0) / 1000) - 5 * 3600;
    let curSym = "SBFMW";
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/market/bars")) {
        const isPenny = curSym === "SBFMW";
        const bar = isPenny
          ? { time: t0, utc: t0 + 5 * 3600, open: 0.0299, high: 0.0468, low: 0.0299, close: 0.0468, volume: 350 }
          : { time: t0, utc: t0 + 5 * 3600, open: 10.0, high: 10.5, low: 9.8, close: 10.2, volume: 1200 };
        return new Response(
          JSON.stringify({
            symbol: curSym,
            size: "1m",
            span: "1 D",
            intraday: true,
            bars: [bar],
            src: "Schwab price history",
            read_at_utc: "2026-12-18T16:31:00Z",
            source: "schwab",
            phase: "regular",
            session: TODAY,
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/schwab/quote")) {
        return new Response(JSON.stringify({ symbol: curSym, last: curSym === "SBFMW" ? 0.0468 : 10.2, quote_time: (t0 + 5 * 3600) * 1000, age_s: 1, realtime: true, phase: "regular" }), { status: 200 });
      }
      if (path.startsWith("/api/drawings?")) {
        return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "table drawings" }), { status: 200 });
      }
      return new Response(JSON.stringify({ error: "unexpected" }), { status: 404 });
    });

    const v = chartView({ schwab: { ...PROBED, ext: false }, state: { range: "1D", size: "1m", inds: ["volume", "vwap"] } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);

    await v.show("SBFMW");
    await new Promise((r) => setTimeout(r, 20));
    let ch = chartNow();
    expect(ch.timeScale().opts.at(-1)).toMatchObject({ maxBarSpacing: 200 });
    expect(ch.series[0].opts.priceFormat).toEqual({ type: "price", precision: 4, minMove: 0.0001 });
    const vwapSeries = ch.series.find((s: any) => s.opts?.color === "#4fc3f7" || (s.opts?.priceFormat?.precision === 4 && s !== ch.series[0]));
    expect(vwapSeries?.opts.priceFormat).toEqual({ type: "price", precision: 4, minMove: 0.0001 });

    curSym = "AAPL";
    await v.show("AAPL");
    await new Promise((r) => setTimeout(r, 20));
    ch = chartNow();
    expect(ch.timeScale().opts.at(-1)).toMatchObject({ maxBarSpacing: 200 });
    expect(ch.series[0].opts.priceFormat).toEqual({ type: "price", precision: 2, minMove: 0.01 });

    v.dispose();
  });
});

describe("night/overnight session-aware chart defaults and feed notes", () => {
  const WB_ON = { usable: true, offers: [["1m", "1 D"], ["5m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "Webull" };
  const MM_ON = { usable: true, offers: [["1m", "1 D"], ["5m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "Moomoo" };
  const AL_IEX = { configured: true, usable: true, feed: "iex", stream_connected: false, offers: [["1m", "1 D"], ["5m", "1 D"], ["1d", "1 Y"]] as [string, string][], words: "", src: "Alpaca IEX" };

  it("sourceOf prefers webull -> schwab over alpaca/moomoo during night phase when no source is pinned", () => {
    localStorage.setItem("station.activeBroker", "alpaca");
    expect(sourceOf(SAFE, { webull: WB_ON, moomoo: MM_ON, alpaca: AL_IEX }, { phase: "night" })).toBe("webull");
    expect(sourceOf(SAFE, { webull: { ...WB_ON, usable: false }, moomoo: MM_ON, alpaca: AL_IEX }, { phase: "night" })).toBe("schwab");
    // Pre-market with Alpaca IEX (opens 08:00 ET) also prefers Webull -> Schwab, while SIP stays on Alpaca.
    expect(sourceOf(SAFE, { webull: WB_ON, moomoo: MM_ON, alpaca: AL_IEX }, { phase: "pre" })).toBe("webull");
    expect(sourceOf(SAFE, { webull: { ...WB_ON, usable: false }, moomoo: MM_ON, alpaca: AL_IEX }, { phase: "pre" })).toBe("schwab");
    expect(sourceOf(SAFE, { webull: WB_ON, moomoo: MM_ON, alpaca: { ...AL_IEX, feed: "sip" } }, { phase: "pre" })).toBe("alpaca");
    // Regular phase still respects activeBroker.
    expect(sourceOf(SAFE, { webull: WB_ON, moomoo: MM_ON, alpaca: AL_IEX }, { phase: "regular" })).toBe("alpaca");
    // Saved SOURCE_KEY still wins.
    localStorage.setItem("chart.source", JSON.stringify("alpaca"));
    expect(sourceOf(SAFE, { webull: WB_ON, moomoo: MM_ON, alpaca: AL_IEX }, { phase: "night" })).toBe("alpaca");
  });

  it("defaults Schwab ext to true during night/pre when no chart.ext is saved, preserves overnight bars with 24H button, and shows feed-specific overnight notes", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.UTC(2026, 11, 7, 3, 5));
    const friReg = { time: Math.floor(Date.UTC(2026, 11, 4, 15, 30) / 1000), open: 10, high: 11, low: 9.8, close: 10.5, volume: 1000 };
    const sunNight = { time: Math.floor(Date.UTC(2026, 11, 7, 3, 0) / 1000), open: 10.6, high: 10.8, low: 10.4, close: 10.7, volume: 500 };

    // 1. Schwab with ext: true capability during night defaults EXT on as "24H".
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/market/bars")) {
        return new Response(
          JSON.stringify({
            symbol: "SPY",
            size: "5m",
            span: "1 D",
            intraday: true,
            bars: [friReg, sunNight],
            src: "Schwab",
            read_at_utc: "2026-12-07T03:05:00Z",
            source: "schwab",
            phase: "night",
            session: { day: "2026-12-06", trading: false, close: "16:00" },
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/schwab/quote")) {
        return new Response(
          JSON.stringify({ symbol: "SPY", last: 10.75, regular_last: 10.5, trade_time: Date.UTC(2026, 11, 7, 3, 4), quote_time: Date.UTC(2026, 11, 7, 3, 4), age_s: 1, realtime: true, phase: "night", session: { day: "2026-12-06", trading: false, close: "16:00" }, src: "Schwab" }),
          { status: 200 },
        );
      }
      return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
    });

    const mSch = chartView({ schwab: { ...PROBED, ext: true, phase: "night" }, state: { range: "1D", size: "5m" } });
    const hSch = document.createElement("div");
    hSch.append(mSch.menus, mSch.el);
    document.body.append(hSch);
    await mSch.show("SPY");
    await new Promise((r) => setTimeout(r, 20));
    const btnSch = hSch.querySelector(".cv-ext") as HTMLButtonElement;
    expect(btnSch.getAttribute("aria-pressed")).toBe("true");
    expect(btnSch.dataset.on).toBe("24 h");
    expect(chartNow().series[0].data.length).toBe(2);
    mSch.dispose();
    document.body.replaceChildren();

    // 2. Alpaca IEX / Webull / Moomoo with only regular bars during night show clear feed-specific axis notes.
    for (const [label, opts, wantNote] of [
      [
        "alpaca",
        { schwab: { ...PROBED, signed_in: false, phase: "night" }, alpaca: AL_IEX, defaultSource: "alpaca" as const },
        "Overnight bars unavailable from Alpaca (IEX stops at 20:00 ET — switch to Webull or Schwab)",
      ],
      [
        "webull",
        { schwab: { ...PROBED, signed_in: false, phase: "night" }, webull: WB_ON, defaultSource: "webull" as const },
        "Overnight bars unavailable from Webull (requires Webull Night Trading quotes API subscription)",
      ],
      [
        "moomoo",
        { schwab: { ...PROBED, signed_in: false, phase: "night" }, moomoo: MM_ON, defaultSource: "moomoo" as const },
        "Overnight bars unavailable from Moomoo (stops at 20:00 ET — switch to Webull or Schwab)",
      ],
    ] as const) {
      setServerPhase("night");
      vi.stubGlobal("fetch", async (path: string) => {
        if (path.startsWith("/api/market/bars")) {
          return new Response(
            JSON.stringify({
              symbol: "FBLG",
              size: "5m",
              span: "1 D",
              intraday: true,
              bars: [friReg],
              src: label,
              read_at_utc: "2026-12-07T03:05:00Z",
              source: label,
            }),
            { status: 200 },
          );
        }
        return new Response(JSON.stringify({ drawings: [], quotes: [] }), { status: 200 });
      });
      const v = chartView({ ...opts, state: { range: "1D", size: "5m" } });
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      await v.show("FBLG");
      await new Promise((r) => setTimeout(r, 20));
      const axisNote = host.querySelector(".cv-axis-note") as HTMLElement;
      expect(axisNote.hidden).toBe(false);
      expect(axisNote.textContent).toBe(wantNote);
      v.dispose();
      document.body.replaceChildren();
    }
  });

  it("builds live overnight candles from Schwab REST quotes during night phase and ignores older Friday SSE snapshots", async () => {
    vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    vi.setSystemTime(Date.UTC(2026, 11, 7, 3, 5));
    const friReg = { time: Math.floor(Date.UTC(2026, 11, 4, 15, 30) / 1000), open: 727, high: 729, low: 726, close: 728.41, volume: 1000 };
    const listeners = new Map<string, ((ev: MessageEvent) => void)[]>();
    class FakeES {
      close = vi.fn();
      onerror: (() => void) | null = null;
      constructor(public url: string) {}
      addEventListener(type: string, fn: (ev: MessageEvent) => void) {
        listeners.set(type, [...(listeners.get(type) ?? []), fn]);
      }
    }
    vi.stubGlobal("EventSource", FakeES);
    let quotePolls = 0;
    let lastPx = 728.59;
    let tradeMs = Date.UTC(2026, 11, 7, 3, 4);
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/market/bars")) {
        return new Response(
          JSON.stringify({
            symbol: "SPY",
            size: "5m",
            span: "1 D",
            intraday: true,
            bars: [friReg],
            src: "Schwab",
            read_at_utc: "2026-12-07T03:05:00Z",
            source: "schwab",
            phase: "night",
            session: { day: "2026-12-06", trading: false, close: "16:00" },
          }),
          { status: 200 },
        );
      }
      if (path.startsWith("/api/schwab/quote")) {
        quotePolls++;
        return new Response(
          JSON.stringify({
            symbol: "SPY",
            last: lastPx,
            bid: lastPx - 0.02,
            ask: lastPx + 0.02,
            regular_last: 727.39,
            trade_time: tradeMs,
            quote_time: tradeMs,
            age_s: 1,
            realtime: true,
            phase: "night",
            session: { day: "2026-12-06", trading: false, close: "16:00" },
            src: "Schwab",
          }),
          { status: 200 },
        );
      }
      return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
    });

    const v = chartView({ schwab: { ...PROBED, ext: true, phase: "night" }, state: { range: "1D", size: "5m" } });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);

    expect(quotePolls).toBeGreaterThanOrEqual(1);
    const ch = chartNow();
    expect(ch.series[0].data.length).toBe(2);
    expect(ch.series[0].data.at(-1)).toMatchObject({ close: 728.59 });

    // A stale Friday SSE ready quote must NOT overwrite the newer Sunday night quote.
    for (const fn of listeners.get("ready") ?? []) {
      fn(
        new MessageEvent("ready", {
          data: JSON.stringify({
            stream_connected: true,
            quote: {
              symbol: "SPY",
              last: 728.41,
              regular_last: 727.39,
              trade_time: Date.UTC(2026, 11, 4, 20, 0),
              quote_time: Date.UTC(2026, 11, 4, 20, 0),
            },
          }),
        }),
      );
    }
    await vi.advanceTimersByTimeAsync(20);
    expect(host.querySelector(".cv-src-mark")?.textContent).not.toBe("no price");
    expect(chartNow().series[0].data.at(-1)).toMatchObject({ close: 728.59 });

    // Even with SSE connected, night phase continues REST polling so live extended quotes tick in.
    const beforePolls = quotePolls;
    lastPx = 728.75;
    tradeMs = Date.UTC(2026, 11, 7, 3, 6);
    await vi.advanceTimersByTimeAsync(3500);
    expect(quotePolls).toBeGreaterThan(beforePolls);
    const lastBar = chartNow().series[0].updates.at(-1) ?? chartNow().series[0].data.at(-1);
    expect(lastBar).toMatchObject({ close: 728.75 });
    v.dispose();
  });
});
