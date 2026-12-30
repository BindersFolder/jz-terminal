import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, SAFE, chartNow, bars, days, fakeTimers, mount, pinClock, reset, server } from "./schwabstub";
import { chartClock, chartView, IND_COLOR, type ChartState } from "../src/chart";
import { bollinger, ema, macd, rsi, sma } from "../src/chartdata";
import { resampleBars, type OhlcBar } from "../src/qtseries";
import { srZones } from "../src/srzones";
import { chartPanel } from "../src/pages/workspace";
import { evaluateAlertRules, loadQtAlerts, renderAlertsTab, upsertQtAlert } from "../src/qtalerts";
import { menuBtn, menuList, sizeOn, type ChartMenu } from "./chartpick";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

// The one-day view of 1-hour candles is read over five days, drawn for one.

afterEach(() => {
  vi.restoreAllMocks();
  reset();
});

type Opts = NonNullable<Parameters<typeof chartView>[0]>;
type Src = ChartState["source"];
type Half = { time: number; utc: number; open: number; high: number; low: number; close: number; volume: number; vwap: number };

const offers: [string, string][] = [["1m", "1 D"], ["5m", "1 D"], ["15m", "1 D"], ["30m", "1 D"], ["5m", "5 D"], ["15m", "5 D"], ["30m", "5 D"], ["1d", "1 Y"], ["1d", "5 Y"]];
const alpacaOffers: [string, string][] = [["1m", "1 D"], ["1m", "5 D"], ["5m", "1 D"], ["5m", "5 D"], ["15m", "5 D"], ["1d", "1 Y"], ["1d", "5 Y"]];
const broker = { usable: true, offers, words: "", src: "made-up" };
const OUT = { ...SAFE, signed_in: false };
const SETUP: Record<Src, Opts> = {
  ibkr: { schwab: OUT },
  schwab: { schwab: { ...PROBED, offers: [["1m", "1 D"], ["5m", "1 D"], ["10m", "1 D"], ["10m", "5 D"], ["1d", "1 Y"]] } },
  webull: { schwab: OUT, webull: broker },
  moomoo: { schwab: OUT, moomoo: broker },
  alpaca: { schwab: OUT, alpaca: { ...broker, offers: alpacaOffers, configured: true, feed: "sip", stream_connected: false } },
};
const FIRST: Record<Src, string> = { ibkr: "30m/5 D", schwab: "10m/5 D", webull: "30m/5 D", moomoo: "30m/5 D", alpaca: "5m/5 D" };
const SOURCES = Object.keys(SETUP) as Src[];
const TOLD_BY: Src[] = ["webull", "moomoo", "alpaca"];

const settle = async () => {
  for (let i = 0; i < 14; i++) await new Promise((r) => setTimeout(r, 0));
};

const DAYS = [Date.UTC(2026, 10, 24), Date.UTC(2026, 10, 25), Date.UTC(2026, 10, 27), Date.UTC(2026, 10, 30), Date.UTC(2026, 11, 1)].map((ms) => ms / 1000);
const TODAY = DAYS[4];
const at = (h: number, m = 0, day = TODAY) => day + h * 3600 + m * 60;
/** Bars of one size: four whole sessions, and today up to 11:00. VWAP starts again each day at 100, 200, … */
function week(step: number, n = 5, until = at(11)): Half[] {
  const out: Half[] = [];
  DAYS.slice(5 - n).forEach((day, d) => {
    for (let t = at(9, 30, day), k = 0; t < Math.min(at(16, 0, day), day === TODAY ? until : Infinity); t += step, k++) {
      const open = 50 + 5 * Math.sin(out.length / 3) + d;
      out.push({ time: t, utc: t + 5 * 3600, open, high: open + 1, low: open - 1, close: open + 0.5 * Math.cos(out.length), volume: 100 + k, vwap: 100 * (d + 1 + 5 - n) + k });
    }
  });
  return out;
}
const SECS: Record<string, number> = { "1m": 60, "5m": 300, "10m": 600, "15m": 900, "30m": 1800 };
const answer = (b: unknown[], more: object = {}) => ({ bars: b, src: "made-up", read_at_utc: "2026-12-01T16:00:00Z", ...more });
const feed = (s: string, u: URL) => (s === "1d" ? answer(days(40)) : answer(week(SECS[s], u.searchParams.get("span") === "1 D" ? 1 : 5)));
/** The closes of the hours made from them. */
const hourCloses = (b: Half[]) => [...b.reduce((m, x) => m.set(Math.floor(x.time / 3600), x.close), new Map<number, number>()).values()];

async function open(source: Src, more: Partial<Opts> = {}, symbol = "SPY") {
  localStorage.setItem("chart.source", JSON.stringify(source));
  const v = chartView({ ...SETUP[source], ...more });
  const host = document.createElement("div");
  host.append(v.menus, v.el);
  document.body.append(host);
  await v.show(symbol);
  await settle();
  return { v, host };
}
/** What a tile keeps of a chart. */
const keeps = (v: ReturnType<typeof chartView>) => v.kept?.() ?? v.state();
const reads = (calls: string[]) =>
  bars(calls).map((c) => {
    const q = new URL(c.split(" ")[1], "http://x").searchParams;
    return `${q.get("symbol")} ${q.get("size")}/${q.get("span")}`;
  });
const main = () => chartNow().series.find((s: any) => s.kind === "candles");
const times = () => main().data.map((b: any) => b.time);
const view = () => chartNow().timeScale().range;
const lines = (color: string) => chartNow().series.filter((s: any) => s.kind === "line" && s.opts.color === color);
const last2 = (v: (number | null)[]) => v.slice(-2).map((x) => +x!.toFixed(6));
const drawn = (s: any) => [s.data.map((p: any) => p.time), s.data.map((p: any) => +p.value.toFixed(6))];
const buttons = (host: ParentNode, sel: string) => [...host.querySelectorAll<HTMLButtonElement>(`${sel} button`)];
const press = async (b: HTMLButtonElement | undefined) => {
  b!.click();
  await settle();
};
const quick = (host: Element, tf: string) => [...host.querySelectorAll<HTMLButtonElement>(".cv-tf-q")].find((b) => b.textContent === tf);
const zoom = (host: Element, k: string) => buttons(host, ".cv-jz-ranges").find((b) => b.textContent === k);
const range = (host: Element, k: string) => buttons(host, ".cv-ranges").find((b) => b.textContent === k);
/** The rows of a menu: what each says, and whether it is ticked. */
async function rows(host: Element, m: ChartMenu) {
  await press(menuBtn(host, m));
  return [...menuList(host, m).querySelectorAll<HTMLButtonElement>("button[data-k]")];
}
const INDS = ["volume", "vwap", "ema9", "ema20", "bb", "rsi", "macd"];

describe("one day of 1-hour candles, read over five", () => {
  for (const source of SOURCES)
    it(`${source}: only today is drawn and in view, and the averages run over the days before it`, async () => {
      localStorage.setItem("chart.ind", JSON.stringify(INDS));
      const calls = server({ bars: feed });
      const { v } = await open(source);
      expect(reads(calls)).toEqual([`SPY ${FIRST[source]}`]);
      expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
      const today = [at(9), at(10)];
      expect(times()).toEqual(today);
      expect(view()).toEqual({ from: -0.5, to: 1.5 });
      const c = hourCloses(week(SECS[FIRST[source].split("/")[0]]));
      expect(c).toHaveLength(30);
      expect(drawn(lines(IND_COLOR.ema9)[0])).toEqual([today, last2(ema(c, 9))]);
      expect(drawn(lines(IND_COLOR.ema20)[0])).toEqual([today, last2(ema(c, 20))]);
      expect(drawn(lines(IND_COLOR.rsi)[0])).toEqual([today, last2(rsi(c, 14))]);
      expect(drawn(lines(IND_COLOR.macd)[0])).toEqual([today, last2(macd(c, 12, 26, 9).macd)]);
      const b = bollinger(c, 20, 2);
      expect(lines(IND_COLOR.bb).map(drawn)).toEqual([b.upper, b.mid, b.lower].map((x) => [today, last2(x)]));
      expect(lines(IND_COLOR.vwap)[0].data.map((p: any) => p.time)).toEqual(today);
      expect(lines(IND_COLOR.vwap)[0].data.every((p: any) => p.value >= 500)).toBe(true);
      v.dispose();
    });

  it("a source with no five-day read of that size keeps the day's own", async () => {
    const calls = server({ bars: feed });
    const { v } = await open("webull", { webull: { ...broker, offers: [["5m", "1 D"], ["30m", "1 D"], ["1d", "1 Y"]] } });
    expect(reads(calls)).toEqual(["SPY 30m/1 D"]);
    expect(times()).toEqual([at(9), at(10)]);
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    v.dispose();
  });

  it("30m from there is drawn from what is held, today only; 5D shows every day", async () => {
    const calls = server({ bars: feed });
    const { v, host } = await open("webull");
    calls.length = 0;
    v.stepTimeframe!(-1);
    await settle();
    expect(reads(calls)).toEqual([]);
    expect(v.state()).toMatchObject({ range: "1D", size: "30m" });
    expect(times()).toEqual([at(9, 30), at(10), at(10, 30)]);
    await press(quick(host, "1h"));
    await press(range(host, "5D"));
    await press(quick(host, "1h"));
    expect(v.state()).toMatchObject({ range: "5D", size: "1h" });
    expect(times()).toHaveLength(30);
    v.dispose();
  });

  it("a refresh adds the new hour in view; a new day starts the view again", async () => {
    fakeTimers();
    let now = week(1800);
    server({ bars: (s) => (s === "30m" ? answer(now) : undefined) });
    const { v } = mount({ ...PROBED, offers: [["30m", "1 D"], ["30m", "5 D"], ["1d", "1 Y"]] }, { range: "1D", size: "1h" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(times()).toEqual([at(9), at(10)]);
    now = week(1800, 1, at(11, 30));
    await vi.advanceTimersByTimeAsync(130_000);
    expect(times()).toEqual([at(9), at(10), at(11)]);
    expect(view()).toEqual({ from: 0.5, to: 2.5 });
    now = [{ ...now[0], time: at(9, 30) + 86400, utc: at(14, 30) + 86400 }];
    await vi.advanceTimersByTimeAsync(130_000);
    expect(times()).toEqual([at(9) + 86400]);
    expect(view()).toEqual({ from: -0.5, to: 0.5 });
    v.dispose();
  });

  it("a live price moves this hour's candle and its average; a new candle comes only with the next hour", async () => {
    fakeTimers();
    localStorage.setItem("chart.ind", JSON.stringify(["volume", "ema9"]));
    const utc = (h: number, m: number) => Date.UTC(2026, 11, 1, h + 5, m);
    const held = week(1800, 5, at(10, 30));
    let [trade, last] = [utc(10, 8), 50];
    server({
      bars: (s) => (s === "30m" ? answer(held) : undefined),
      quote: () => ({ symbol: "SPY", last, trade_time: trade, quote_time: trade, realtime: true, phase: "regular", src: "made-up" }),
    });
    const { v } = mount({ ...PROBED, offers: [["30m", "1 D"], ["30m", "5 D"], ["1d", "1 Y"]] }, { range: "1D", size: "1h" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const say = async (h: number, m: number, px: number) => {
      main().updates.length = 0;
      [trade, last] = [utc(h, m), px];
      await vi.advanceTimersByTimeAsync(1000);
      const moved = main().updates.at(-1) ?? main().data.at(-1);
      return [times(), moved.time, moved.close];
    };
    expect(times()).toEqual([at(9), at(10)]);
    expect(await say(10, 20, 58)).toEqual([[at(9), at(10)], at(10), 58]);
    expect(await say(11, 2, 59)).toEqual([[at(9), at(10), at(11)], at(11), 59]);
    const c = hourCloses(held);
    expect(+lines(IND_COLOR.ema9)[0].data.at(-1).value.toFixed(6)).toBe(+ema([...c.slice(0, -1), 58, 59], 9).at(-1)!.toFixed(6));
    expect(view()).toEqual({ from: 0.5, to: 2.5 });
    v.dispose();
  });

  it("OPEN is the 9:30 price and PREV CLOSE the last regular close of the day before", async () => {
    server({ bars: feed });
    const { v } = await open("webull");
    const said: [string, number][] = [];
    const add = chartNow().addSeries;
    chartNow().addSeries = (...a: any[]) => Object.assign(add(...a), { createPriceLine: (o: any) => said.push([o.title, o.price]) });
    main().createPriceLine = (o: any) => said.push([o.title, o.price]);
    v.setOverrides({ axis: { openPrevCloseLines: true } });
    await settle();
    const all = week(1800);
    expect(said.slice(-2)).toEqual([["OPEN", all.find((b) => b.time === at(9, 30))!.open], ["PREV CLOSE", all.filter((b) => b.time < TODAY).at(-1)!.close]]);
    v.dispose();
  });

  it("a compared symbol starts at 0% this morning, also when its bars reach further back", async () => {
    localStorage.setItem("jz.chart.compare.v1", JSON.stringify(["QQQ"]));
    const calls = server({ bars: (s, u) => (u.searchParams.get("symbol") === "QQQ" ? answer(week(1800)) : feed(s, u)) });
    const { v } = await open("webull");
    expect(reads(calls)).toEqual(["SPY 30m/5 D", "QQQ 30m/1 D"]);
    const cmp = chartNow().series.find((s: any) => s.opts.priceScaleId === "compare");
    expect(cmp.data.map((p: any) => p.time)).toEqual([at(9), at(10)]);
    expect(cmp.data[0].value).toBe(0);
    v.dispose();
  });

  it("added indicators get the earlier hours too, are drawn for today, and their VWAP starts again today", async () => {
    localStorage.setItem("jz.qtcustom.v1", JSON.stringify([{ id: "custom:a", name: "made-up", overlay: true, code: "return { avg: h.sma(bars.map((b) => b.close), 20), v: h.vwap(bars) };", updatedAt: 1 }]));
    localStorage.setItem("jz.chart.qtinds.v1", JSON.stringify([{ uid: "a", id: "custom:a", name: "made-up", overlay: true, params: {} }, { uid: "b", id: "wma", name: "WMA", overlay: true, params: {} }]));
    server({ bars: feed });
    const base = globalThis.fetch;
    let sent = 0;
    vi.stubGlobal("fetch", async (p: string, init?: RequestInit) => {
      if (p !== "/api/qt/compute") return base(p, init);
      const b = JSON.parse(String(init!.body)).bars;
      sent = b.length;
      return new Response(JSON.stringify({ result: { value: b.map((_: unknown, i: number) => i) } }), { status: 200 });
    });
    const { v } = await open("webull");
    const today = [at(9), at(10)];
    const of = (t: string) => chartNow().series.find((s: any) => s.opts.title === t);
    expect(sent).toBe(30);
    expect(chartNow().series.some((s: any) => JSON.stringify(s.data.map((p: any) => p.value)) === "[28,29]")).toBe(true);
    expect(drawn(of("made-up:avg"))).toEqual([today, last2(sma(hourCloses(week(1800)), 20))]);
    const h = main().data[0];
    expect(of("made-up:v").data[0].value).toBeCloseTo((h.high + h.low + h.close) / 3, 6);
    v.dispose();
  });

  for (const px of [0, 1000])
    it(`what Save keeps for a replay is today's bars as read, ${px ? "also with the days before drawn" : "drawn alone"}`, async () => {
      vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(px);
      const now = Date.UTC(2026, 11, 1, 16, 0, 30);
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      vi.setSystemTime(now);
      vi.spyOn(performance, "now").mockImplementation(() => 10_000);
      chartClock.now = () => Date.now();
      chartClock.mono = () => performance.now();
      server({ bars: feed });
      const base = globalThis.fetch;
      const posts: any[] = [];
      const headers = { "content-type": "application/json", "x-station-now-ms": String(now) };
      vi.stubGlobal("fetch", async (p: string, init?: RequestInit) => {
        if (p === "/api/replays" && init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return new Response(JSON.stringify({ id: 1 }), { status: 200, headers });
        }
        const r = await base(p, init);
        return new Response(await r.text(), { status: r.status, headers });
      });
      localStorage.setItem("chart.source", JSON.stringify("ibkr"));
      const v = chartView(SETUP.ibkr);
      const host = document.createElement("div");
      host.append(v.menus, v.el);
      document.body.append(host);
      await v.show("SPY");
      for (let i = 0; i < 40; i++) await Promise.resolve();
      expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
      [...host.querySelectorAll("button")].find((b) => b.textContent === "Save")!.click();
      for (let i = 0; i < 80 && !posts.length; i++) await Promise.resolve();
      expect(host.querySelector(".replay-toast")?.textContent).not.toContain("out of sync");
      expect(posts).toHaveLength(1);
      expect(posts[0].bars.map((b: any) => b.time)).toEqual(["2026-12-01T14:30:00.000Z", "2026-12-01T15:00:00.000Z", "2026-12-01T15:30:00.000Z"]);
      v.dispose();
    });
});

const rule = (id: string, left: any, op: any, rightValue: number) =>
  upsertQtAlert({ id, symbol: "SPY", scope: "symbol", tf: "1h", conditions: [{ left, op, right: "value", rightValue }], match: "all", trigger: "once", message: id, webhook: "", state: "armed", createdAt: 1, updatedAt: 1 });
const fired = () => loadQtAlerts().filter((r) => r.state === "triggered").map((r) => r.id).sort();

describe("alerts on the view a chart opens on", () => {
  it("those on averages and RSI fire", async () => {
    for (const id of ["ema9", "ema21", "sma20", "rsi14", "bb_upper"]) rule(id, id, ">", 1);
    server({ bars: feed });
    const { v } = await open("webull");
    expect(fired()).toEqual(["bb_upper", "ema21", "ema9", "rsi14", "sma20"]);
    v.dispose();
  });

  it("with one candle so far, a price alert is checked", async () => {
    rule("up", "close", "crossesAbove", 105);
    rule("over", "close", ">", 105);
    rule("not yet", "close", "crossesAbove", 107);
    rule("already over", "close", "crossesAbove", 99);
    const one = { time: at(9, 30), utc: at(14, 30), open: 100, high: 106.5, low: 99.5, close: 106, volume: 10 };
    server({ bars: (s) => (s === "30m" ? answer([one]) : undefined) });
    const { v } = await open("webull");
    expect(times()).toEqual([at(9)]);
    expect(fired()).toEqual(["over", "up"]);
    v.dispose();
  });

  it("the VWAP of an alert is today's", () => {
    const b = [...Array.from({ length: 5 }, (_, i) => [i, 10]), ...Array.from({ length: 5 }, (_, i) => [10 + i, 100])].map(([t, p]) => ({ time: t * 3600, open: p, high: p, low: p, close: p, volume: 10 }));
    rule("vwap", "vwap", ">", 99);
    expect(evaluateAlertRules("SPY", b as any)).toHaveLength(0);
    expect(evaluateAlertRules("SPY", b as any, undefined, 5)).toHaveLength(1);
  });

  it("yesterday's close is held against yesterday's VWAP", () => {
    const bar = (day: number, h: number, open: number, high: number, low: number, close: number) => ({ time: DAYS[day] + h * 3600, open, high, low, close, volume: 10 });
    // Three days at 10 and one at 20, so the VWAP of all four is far under yesterday's own.
    const held = (last: number) => [...[10, 10, 10, 20].flatMap((p, d) => [bar(d, 14, p, p, p, p), bar(d, 15, p, p, p, d === 3 ? last : p)]), bar(4, 9, 14, 16, 13, 13)];
    upsertQtAlert({ id: "x", symbol: "SPY", scope: "symbol", tf: "1h", conditions: [{ left: "close", op: "crossesBelow", right: "vwap" }], match: "all", trigger: "once", message: "", webhook: "", state: "armed", createdAt: 1, updatedAt: 1 });
    expect(evaluateAlertRules("SPY", held(19), undefined, 8)).toHaveLength(0);
    expect(evaluateAlertRules("SPY", held(21), undefined, 8)).toHaveLength(1);
  });

  it("a rule on an average made for day candles waits for them; a price against a number does not", async () => {
    const on = (id: string, tf: string, left: any, right: any = "value") =>
      upsertQtAlert({ id, symbol: "SPY", scope: "symbol", tf, conditions: [{ left, op: ">", right, rightValue: 1 }], match: "all", trigger: "once", message: "", webhook: "", state: "armed", createdAt: 1, updatedAt: 1 });
    for (const x of ["ema9", "rsi14", "vwap", "bb_upper", "volume"]) on(`day ${x}`, "1D", x);
    on("day price", "1D", "close");
    on("hour", "1h", "ema9");
    on("60 minutes", "60m", "ema9");
    server({ bars: feed });
    const { v, host } = await open("webull");
    expect(fired()).toEqual(["60 minutes", "day price", "hour"]);
    await press(range(host, "1Y"));
    expect(fired()).toEqual(["60 minutes", "day bb_upper", "day ema9", "day price", "day rsi14", "day volume", "day vwap", "hour"]);
    v.dispose();
  });

  it("the list says which rules wait for their own candles", () => {
    rule("price", "close", ">", 1);
    rule("average", "ema9", ">", 1);
    const host = document.createElement("div");
    renderAlertsTab(host, { getSymbol: () => "SPY", getTf: () => "1h", getLastPrice: () => 1 });
    expect([...host.querySelectorAll(".qs-row")].map((r) => r.textContent!.includes("checked only on 1h candles"))).toEqual([true, false]);
  });

  it("after a night asleep the end of yesterday is read before an average is judged", async () => {
    fakeTimers();
    let ms = Date.now();
    vi.spyOn(Date, "now").mockImplementation(() => ms);
    localStorage.setItem("chart.ind", JSON.stringify(["ema9"]));
    // 100 until yesterday 14:00, where the screen went to sleep; 50 from there on.
    const all = week(1800).map((b) => ({ ...b, ...(b.time < at(14, 0, DAYS[3]) ? { open: 100, high: 100, low: 100, close: 100 } : { open: 50, high: 50, low: 50, close: 50 }) }));
    const slept = all.filter((b) => b.time < at(14, 0, DAYS[3]));
    let awake = false;
    let down = false;
    const quoteAt = () => (awake ? Date.UTC(2026, 11, 1, 16, 0) : Date.UTC(2026, 10, 30, 18, 50));
    const calls = server({
      bars: (s, u) => (s !== "30m" ? undefined : !awake ? answer(slept, { read_at_utc: "2026-11-30T19:00:00Z" }) : down ? answer([], { problem: "made-up refusal" }) : answer(u.searchParams.get("span") === "1 D" ? all.filter((b) => b.time >= TODAY) : all)),
      quote: () => ({ symbol: "SPY", last: awake ? 50 : 100, trade_time: quoteAt(), quote_time: quoteAt(), realtime: true, phase: "regular", session: { day: awake ? "2026-12-01" : "2026-11-30", trading: true, close: "16:00" }, src: "made-up" }),
    });
    const { v } = mount({ ...PROBED, session: { day: "2026-11-30", trading: true, close: "16:00" }, offers: [["30m", "1 D"], ["30m", "5 D"], ["1d", "1 Y"]] }, { range: "1D", size: "1h" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(times().at(-1)).toBe(at(13, 0, DAYS[3]));
    rule("false", "ema9", ">", 85);
    calls.length = 0;
    [awake, down] = [true, true];
    await vi.advanceTimersByTimeAsync(1000);
    expect(times()).toEqual([at(11)]);
    expect(fired()).toEqual([]);
    down = false;
    ms += 200_000;
    await vi.advanceTimersByTimeAsync(70_000);
    expect([...new Set(reads(calls))]).toEqual(["SPY 30m/1 D", "SPY 30m/5 D"]);
    expect(reads(calls).filter((r) => r.endsWith("5 D"))).toHaveLength(1);
    expect(times()).toEqual([at(9), at(10), at(11)]);
    expect(lines(IND_COLOR.ema9)[0].data[1].value).toBeCloseTo(ema(hourCloses(all), 9).at(-1)!, 6);
    expect(fired()).toEqual([]);
    v.dispose();
  });
});

describe("day bars standing in for a view that was not read", () => {
  const some = (bad: Set<string>, why?: string) => (s: string, u: URL) => (s !== "1d" && bad.has(u.searchParams.get("symbol")!) ? answer([], why ? { problem: why } : {}) : feed(s, u));
  for (const source of SOURCES)
    it(`${source}: are never what is kept: an indicator picked in between, two such symbols, then a good one`, async () => {
      const told: ChartState[] = [];
      server({ bars: some(new Set(["AAA", "BBB"])) });
      const { v, host } = await open(source, { onState: (s) => told.push(s) }, "AAA");
      expect(v.state()).toMatchObject({ range: "1Y", size: "1D" });
      expect(keeps(v)).toMatchObject({ range: "1D", size: "1h" });
      await press((await rows(host, "ind")).find((b) => b.dataset.k === "ema200"));
      expect(v.state()).toMatchObject({ range: "1Y", size: "1D" });
      expect(told.length).toBeGreaterThan(0);
      await v.show("BBB");
      await settle();
      expect(v.state()).toMatchObject({ range: "1Y", size: "1D" });
      await v.show("SPY");
      await settle();
      expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
      expect([...new Set(told.map((s) => `${s.range}/${s.size}`))]).toEqual(["1D/1h"]);
      v.dispose();
    });

  it("a view picked over them is kept; one that cannot be read is not", async () => {
    const told: ChartState[] = [];
    server({ bars: some(new Set(["AAA"])) });
    const { v, host } = await open("webull", { onState: (s) => told.push(s) }, "AAA");
    await press(range(host, "5D"));
    expect(v.state()).toMatchObject({ range: "1Y", size: "1D" });
    expect(keeps(v)).toMatchObject({ range: "1D", size: "1h" });
    await press(range(host, "6M"));
    expect(keeps(v)).toMatchObject({ range: "6M", size: "1D" });
    expect(told.at(-1)).toMatchObject({ range: "6M", size: "1D" });
    await v.show("SPY");
    await settle();
    expect(v.state()).toMatchObject({ range: "6M", size: "1D" });
    v.dispose();
  });

  it("a chart type picked over them is told, with the view that was picked", async () => {
    const told: ChartState[] = [];
    server({ bars: some(new Set(["AAA"])) });
    const { v, host } = await open("webull", { onState: (s) => told.push(s) }, "AAA");
    await press((await rows(host, "type")).find((b) => b.dataset.k === "line"));
    expect(told.at(-1)).toMatchObject({ type: "line", range: "1D", size: "1h" });
    v.dispose();
  });

  it("a tile is told and keeps 1D of 1h, while its line says what is drawn", async () => {
    server({ bars: some(new Set(["AAA", "BBB"])), status: () => SETUP.schwab.schwab });
    const told: string[] = [];
    const c = await chartPanel({ symbol: "AAA", state: { source: "schwab" }, kindOf: () => "", onNews: () => {}, onState: (sym: string, s: ChartState) => told.push(`${sym} ${s.range}/${s.size}`) } as any);
    document.body.append(c.el);
    for (const sym of ["AAA", "BBB"]) {
      await c.show(sym);
      await settle();
      expect(c.state()).toMatchObject({ range: "1D", size: "1h" });
      expect([sizeOn(c.el), c.el.textContent]).toEqual(["1D", expect.stringContaining("Show 1 year ▾")]);
    }
    await c.show("SPY");
    await settle();
    expect(c.state()).toMatchObject({ range: "1D", size: "1h" });
    expect([sizeOn(c.el), c.el.textContent]).toEqual(["1h", expect.stringContaining("Show 1 day ▾")]);
    expect(told.filter((t) => !t.endsWith(" 1D/1h"))).toEqual([]);
    c.stop();
  });

  for (const source of TOLD_BY)
    it(`${source}: a read error is said, with no day bars over it`, async () => {
      const calls = server({ bars: some(new Set(["SPY"]), "made-up refusal") });
      const { v, host } = await open(source);
      expect(reads(calls)).toEqual([`SPY ${FIRST[source]}`]);
      expect(host.textContent).toContain("bars could not be read: made-up refusal");
      v.dispose();
    });

  for (const source of ["ibkr", "schwab"] as const)
    it(`${source}: day bars are drawn and the note says why, also after an indicator is picked`, async () => {
      server({ bars: some(new Set(["SPY"]), "made-up refusal") });
      const { v, host } = await open(source);
      expect(v.state()).toMatchObject({ range: "1Y", size: "1D" });
      expect(host.textContent).toContain("1 hour bars not read: made-up refusal");
      await press((await rows(host, "ind")).find((b) => b.dataset.k === "ema200"));
      expect(host.textContent).toContain("1 hour bars not read: made-up refusal");
      await press(range(host, "6M"));
      expect(host.textContent).not.toContain("made-up refusal");
      v.dispose();
    });
});

describe("where a day's candles leave room", () => {
  const wide = (px: number) => vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(px);
  const room = (px: number) => Math.floor((px - 60) / 22);

  it("one day stands alone: the room is to its right, and the days before it are there for scrolling back", async () => {
    wide(500);
    localStorage.setItem("chart.ind", JSON.stringify(INDS));
    server({ bars: feed });
    const { v, host } = await open("webull");
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    expect(times()).toHaveLength(30);
    expect(view()).toEqual({ from: 28, to: 27.5 + room(500) });
    expect(host.textContent).toContain("Show 1 day ▾");
    // Zooming in makes these few candles wider than they opened, and holds on to the last one.
    const where = () => (29.5 - view().from) / (view().to - view().from);
    const [was, span] = [where(), view().to - view().from];
    v.zoom!(0.5);
    expect(view().to - view().from).toBeCloseTo(span / 2);
    expect(where()).toBeCloseTo(was);
    v.zoom!(2);
    expect(view().from).toBeCloseTo(28);
    const days = chartNow().series.find((s: any) => s.opts.priceScaleId === "days");
    expect(days.data.map((d: any) => d.time)).toEqual(DAYS.slice(1).map((d) => at(9, 0, d)));
    expect(sizeOn(host)).toBe("1h");
    v.dispose();
  });

  it("a day that fills the chart by itself starts at its left edge, with the days before for scrolling back", async () => {
    wide(82);
    server({ bars: feed });
    const { v, host } = await open("webull");
    expect(room(82)).toBe(1);
    expect(times()).toHaveLength(30);
    expect(view()).toEqual({ from: 28, to: 29.5 });
    expect(host.textContent).toContain("Show 1 day ▾");
    v.dispose();
  });

  it("a size read as one day is drawn first, then read again with the days before it", async () => {
    wide(1000);
    const calls = server({ bars: feed });
    const { v, host } = await open("webull");
    calls.length = 0;
    await press(quick(host, "15m"));
    expect(reads(calls)).toEqual(["SPY 15m/1 D", "SPY 15m/5 D"]);
    expect(times().length).toBeGreaterThan(room(1000));
    expect(v.state()).toMatchObject({ range: "1D", size: "15m" });
    calls.length = 0;
    await press(quick(host, "1m"));
    expect(reads(calls)).toEqual(["SPY 1m/1 D"]);
    v.dispose();
  });

  it("a very wide chart that five days do not fill reads a month, once", async () => {
    wide(2200);
    const calls = server({ bars: feed });
    const { v } = await open("ibkr");
    expect(reads(calls).filter((r) => r.startsWith("SPY 30m"))).toEqual(["SPY 30m/5 D", "SPY 30m/1 M"]);
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    v.dispose();
  });
});

describe("the menus and zooms on that view", () => {
  for (const source of SOURCES)
    it(`${source}: the size menu lists the hours, ticks 1 hour, and a pick from it works`, async () => {
      server({ bars: feed });
      const { v, host } = await open(source);
      const list = await rows(host, "size");
      expect(list.filter((b) => b.getAttribute("aria-checked") === "true").map((b) => b.dataset.k)).toEqual(["1h"]);
      expect(list.map((b) => b.dataset.k)).toEqual(expect.arrayContaining(["1m", "5m", "1h", "4h"]));
      await press(list.find((b) => b.dataset.k === "4h"));
      expect(v.state()).toMatchObject({ range: "1D", size: "4h" });
      expect((await rows(host, "size")).filter((b) => b.getAttribute("aria-checked") === "true").map((b) => b.dataset.k)).toEqual(["4h"]);
      v.dispose();
    });

  it("a typed 90m ticks no size", async () => {
    server({ bars: feed });
    const { v, host } = await open("webull");
    const inp = host.querySelector("input.cv-tf-in") as HTMLInputElement;
    inp.value = "90m";
    inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect((await rows(host, "size")).filter((b) => b.getAttribute("aria-checked") === "true")).toEqual([]);
    v.dispose();
  });

  for (const [k, tf, n] of [["1H", "1m", 60], ["2H", "1m", 90], ["4H", "5m", 18]] as const)
    it(`quick zoom ${k} goes to ${tf} and shows that time`, async () => {
      server({ bars: feed });
      const { v, host } = await open("webull");
      await press(zoom(host, k));
      expect(v.state()).toMatchObject({ range: "1D", size: tf });
      const r = view();
      expect(times().length - Math.max(0, r.from)).toBe(n);
      expect(r.to).toBeGreaterThan(times().length - 1);
      expect(zoom(host, k)!.getAttribute("aria-pressed")).toBe("true");
      v.dispose();
    });

  it("another size picked after a quick zoom shows the whole day, no zoom lit", async () => {
    server({ bars: feed });
    const { v, host } = await open("webull");
    for (const pick of [async () => press(quick(host, "5m")), async () => press((await rows(host, "size")).find((b) => b.dataset.k === "5m"))]) {
      await press(quick(host, "1h"));
      await press(zoom(host, "1H"));
      expect(zoom(host, "1H")!.getAttribute("aria-pressed")).toBe("true");
      await pick();
      expect(v.state()).toMatchObject({ range: "1D", size: "5m" });
      expect(zoom(host, "1H")!.getAttribute("aria-pressed")).toBe("false");
      expect(view()).toEqual({ from: -0.5, to: times().length - 0.5 });
    }
    v.dispose();
  });

  it("a quick zoom whose bars cannot be read leaves the chart, and no zoom, as they were", async () => {
    server({ bars: (s, u) => (s === "1m" ? answer([], { problem: "made-up refusal" }) : feed(s, u)) });
    const { v, host } = await open("webull");
    await press(zoom(host, "1H"));
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    expect(zoom(host, "1H")!.getAttribute("aria-pressed")).toBe("false");
    expect(host.textContent).toContain("Not read: made-up refusal");
    v.dispose();
  });

  it("a trendline begun on the 9:00 candle stays after 5m is pressed, begun half an hour left of the open", async () => {
    server({ bars: feed });
    const base = globalThis.fetch;
    const line = (id: number, a: string, b: string) => ({ id, symbol: "SPY", timeframe: "INTRA", kind: "trendline", points: [{ time: a, price: 30 }, { time: b, price: 31 }], text: "", author: "jeszie", created_at: "2026-12-01T15:00:00Z", updated_at: "2026-12-01T15:00:00Z", watch_id: null, src: "made-up" });
    vi.stubGlobal("fetch", async (p: string, init?: RequestInit) =>
      p.startsWith("/api/drawings?") ? new Response(JSON.stringify({ symbol: "SPY", drawings: [line(1, "2026-12-01T09:00", "2026-12-01T10:00"), line(2, "2026-11-30T15:00", "2026-12-01T10:00")], overlays: [], cap: 100, total: 2, src: "made-up" }), { status: 200 }) : base(p, init),
    );
    const { v, host } = await open("webull");
    await new Promise((r) => setTimeout(r, 60));
    const hit = (id: number) => host.querySelector(`line.hit[data-id="${id}"]`);
    expect(hit(1)?.getAttribute("x1")).toBe("0");
    await press(quick(host, "5m"));
    await new Promise((r) => setTimeout(r, 60));
    expect(times()[0]).toBe(at(9, 30));
    expect([hit(1)?.getAttribute("x1"), hit(1)?.getAttribute("x2")]).toEqual(["-300", "300"]);
    expect(hit(2)).toBeNull();
    // 12 bars from 30 to 31, the newest bar 23 bars from the start.
    expect([...host.querySelectorAll('[data-id="1"] .d-price')].map((e) => e.textContent)).toContain("latest $31.92");
    v.dispose();
  });

  it("a trendline begun on a 4h candle stays on the hours and on 5m", async () => {
    server({ bars: (s, u) => (s === "1d" ? answer(days(40)) : answer(week(SECS[s], u.searchParams.get("span") === "1 D" ? 1 : 5, at(13)))) });
    const base = globalThis.fetch;
    const line = { id: 1, symbol: "SPY", timeframe: "INTRA", kind: "trendline", points: [{ time: "2026-12-01T08:00", price: 30 }, { time: "2026-12-01T12:00", price: 31 }], text: "", author: "jeszie", created_at: "2026-12-01T15:00:00Z", updated_at: "2026-12-01T15:00:00Z", watch_id: null, src: "made-up" };
    vi.stubGlobal("fetch", async (p: string, init?: RequestInit) =>
      p.startsWith("/api/drawings?") ? new Response(JSON.stringify({ symbol: "SPY", drawings: [line], overlays: [], cap: 100, total: 1, src: "made-up" }), { status: 200 }) : base(p, init),
    );
    const { v, host } = await open("webull");
    const hit = async () => {
      await new Promise((r) => setTimeout(r, 60));
      const l = host.querySelector('line.hit[data-id="1"]');
      return l && [l.getAttribute("x1"), l.getAttribute("x2")];
    };
    // 50 px a candle: 08:00 is one before 09:00, and 18 before 09:30.
    expect([times()[0], await hit()]).toEqual([at(9), ["-50", "150"]]);
    await press(quick(host, "4h"));
    expect([times()[0], await hit()]).toEqual([at(8), ["0", "50"]]);
    await press(quick(host, "5m"));
    expect([times()[0], await hit()]).toEqual([at(9, 30), ["-900", "1500"]]);
    v.dispose();
  });
});

/** Types into a box and presses Enter. */
const type = async (host: Element, sel: string, words: string) => {
  const inp = host.querySelector(sel) as HTMLInputElement;
  inp.value = words;
  inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  await settle();
};
const readout = (host: Element) => host.querySelector(".cv-read")!.textContent!;

describe("what the days before today are held for", () => {
  it("S/R zones come from all candles held, not from today's two", async () => {
    server({ bars: feed });
    const { v, host } = await open("webull");
    main().priceToCoordinate = () => 100;
    (host.querySelector("button.cv-sr-btn") as HTMLButtonElement).click();
    const all = resampleBars(week(1800), "1h");
    expect(srZones(all.slice(-2))).toHaveLength(0);
    expect(srZones(all).length).toBeGreaterThan(0);
    expect(host.querySelectorAll(".cv-sr")).toHaveLength(srZones(all).length);
    v.dispose();
  });

  it("the first candle's change is against the last one of the day before", async () => {
    const b = week(1800, 5, at(10));
    server({ bars: (s) => (s === "30m" ? answer(b) : undefined) });
    const { v, host } = await open("webull");
    expect(times()).toEqual([at(9)]);
    const [was, now] = [b.at(-2)!.close, b.at(-1)!.close];
    expect(readout(host)).toContain(`${now > was ? "▲" : "▼"} ${Math.abs(now - was).toFixed(2)} (${Math.abs((100 * (now - was)) / was).toFixed(2)}%)`);
    v.dispose();
  });

  it("the hour still trading is not rated by its own volume against whole hours", async () => {
    server({ bars: (s, u) => ({ ...feed(s, u), volume_stats: { current_vol: 5_000_000 } }) });
    const { v, host } = await open("webull");
    expect(host.querySelector(".cv-vol-pill")?.textContent).toMatch(/^CUR 5(\.0+)?M$/);
    v.dispose();
  });

  it("a new hour with no volume read yet says none, not 0", async () => {
    fakeTimers();
    const utc = (h: number, m: number) => Date.UTC(2026, 11, 1, h + 5, m);
    let trade = utc(10, 50);
    server({
      bars: (s) => (s === "30m" ? answer(week(1800)) : undefined),
      quote: () => ({ symbol: "SPY", last: 52, trade_time: trade, quote_time: trade, realtime: true, phase: "regular", src: "made-up" }),
    });
    const { v, host } = mount({ ...PROBED, offers: [["30m", "1 D"], ["30m", "5 D"], ["1d", "1 Y"]] }, { range: "1D", size: "1h" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(readout(host)).toContain("Vol 203");
    trade = utc(11, 0);
    await vi.advanceTimersByTimeAsync(1000);
    expect(times()).toEqual([at(9), at(10), at(11)]);
    expect(readout(host)).not.toMatch(/Vol 0|RVOL 0/);
    v.dispose();
  });

  it("a made candle has no volume while no part has one, and is regular once any part is", () => {
    const b = (m: number, more: Partial<OhlcBar>): OhlcBar => ({ time: at(9, m), open: 1, high: 1, low: 1, close: 1, ...more });
    expect(resampleBars([b(0, {}), b(30, {})], "1h")[0].volume).toBeUndefined();
    expect(resampleBars([b(0, { volume: 5 }), b(30, {})], "1h")[0].volume).toBe(5);
    expect(resampleBars([b(0, {}), b(30, { volume: 5 })], "1h")[0].volume).toBe(5);
    expect(resampleBars([b(0, { sess: "pre" }), b(30, { sess: "regular" })], "1h")[0].sess).toBe("regular");
    expect(resampleBars([b(0, { sess: "pre" }), b(5, { sess: "pre" })], "1h")[0].sess).toBe("pre");
    expect(resampleBars([{ ...b(0, { sess: "regular" }), time: at(15, 30) }, { ...b(0, { sess: "after" }), time: at(16) }], "4h").map((x) => x.sess)).toEqual(["regular", "after"]);
  });

  it("a typed 60m is 1 hour", async () => {
    localStorage.setItem("chart.ind", JSON.stringify(["ema9"]));
    server({ bars: feed });
    const { v, host } = await open("ibkr", { state: { range: "1D", size: "30m" } });
    await type(host, "input.cv-tf-in", "60m");
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    expect(times()).toEqual([at(9), at(10)]);
    expect(lines(IND_COLOR.ema9)[0].data).toHaveLength(2);
    v.dispose();
  });
});

describe("symbols that trade through the night", () => {
  // Bars around the clock up to 05:10.
  const all = (step: number, hours: number) => {
    const n = (hours * 3600) / step;
    const last = at(5, 9) - (at(5, 9) % step);
    return Array.from({ length: n }, (_, i) => last - step * (n - 1 - i)).map((t, i) => ({ time: t, utc: t + 5 * 3600, open: 50, high: 51, low: 49, close: 50 + Math.sin(i), volume: 10 }));
  };
  const round = (s: string, u: URL) => (s === "1d" ? answer(days(40)) : answer(all(SECS[s], u.searchParams.get("span") === "1 D" ? 24 : 120), { read_at_utc: "2026-12-01T10:10:00Z" }));

  for (const [source, symbol] of [["alpaca", "BTC/USD"], ["webull", "/ESZ6"]] as [Src, string][])
    it(`${symbol}: the one-day view is the last 24 hours, whole, and 12H shows twelve`, async () => {
      pinClock(Date.UTC(2026, 11, 1, 10, 10));
      server({ bars: round });
      const { v, host } = await open(source, {}, symbol);
      expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
      expect(times()).toEqual(Array.from({ length: 24 }, (_, i) => at(5) - 3600 * (23 - i)));
      expect(view()).toEqual({ from: -0.5, to: 23.5 });
      await press(zoom(host, "12H"));
      expect(v.state()).toMatchObject({ range: "1D", size: "5m" });
      expect(times()).toHaveLength(288);
      expect(times().length - view().from).toBe(144);
      v.dispose();
    });

  it("a source with one day of them shows all of it", async () => {
    pinClock(Date.UTC(2026, 11, 1, 10, 10));
    server({ bars: round });
    const { v } = await open("webull", { webull: { ...broker, offers: [["30m", "1 D"], ["1d", "1 Y"]] } }, "/ESZ6");
    expect(times()).toHaveLength(24);
    expect(view()).toEqual({ from: -0.5, to: 23.5 });
    v.dispose();
  });

  it("time moves the day along: it does not start the view again", async () => {
    fakeTimers();
    let read = all(1800, 120);
    const trade = Date.UTC(2026, 11, 1, 10, 5);
    server({
      bars: (s) => (s === "30m" ? answer(read) : undefined),
      quote: () => ({ symbol: "/ESZ6", last: 50, trade_time: trade, quote_time: trade, realtime: true, phase: "pre", src: "made-up" }),
    });
    const { v } = mount({ ...PROBED, ext: true, offers: [["30m", "1 D"], ["30m", "5 D"], ["1d", "1 Y"]] }, { range: "1D", size: "1h" });
    await v.show("/ESZ6");
    await vi.advanceTimersByTimeAsync(50);
    expect([times()[0], times().at(-1), times().length]).toEqual([at(6) - 86400, at(5), 24]);
    chartNow().timeScale().setVisibleLogicalRange({ from: 11.5, to: 23.5 });
    // 23 hours on, the oldest candle is past 04:00, where a stock's day starts.
    read = read.map((b) => ({ ...b, time: b.time + 86400 - 3600, utc: b.utc + 86400 - 3600 })).slice(-48);
    await vi.advanceTimersByTimeAsync(130_000);
    expect([times()[0], times().at(-1), times().length]).toEqual([at(5), at(4) + 86400, 24]);
    expect(view()).toEqual({ from: 11.5, to: 23.5 });
    v.dispose();
  });
});

describe("a quick zoom longer than the day shown", () => {
  const long = (s: string, u: URL) => (s === "1d" ? answer(days(200)) : answer(week(SECS[s] ?? 3600, u.searchParams.get("span") === "1 D" ? 1 : 5)));
  for (const source of SOURCES)
    for (const [typed, ranges, first] of [["3D", ["5D"], DAYS[2]], ["5D", ["5D"], DAYS[0]], ["2W", ["1M", "3M"], TODAY - 14 * 86400], ["3M", ["3M"], TODAY - 90 * 86400]] as const)
      it(`${source}: ${typed} goes to a view that holds it, days being trading days`, async () => {
        server({ bars: long });
        const { v, host } = await open(source);
        await type(host, ".cv-jz-custom", typed);
        expect(ranges as readonly string[]).toContain(v.state().range);
        const all = times().map((t: any) => (typeof t === "number" ? t : Date.parse(t) / 1000));
        expect(all[0]).toBeLessThan(TODAY);
        const from = all[Math.ceil(view().from)];
        expect(from).toBeGreaterThanOrEqual(first);
        expect(from).toBeLessThan(typed.endsWith("D") ? first + 86400 : TODAY);
        expect(host.querySelector(".cv-jz-custom")!.classList.contains("active")).toBe(true);
        v.dispose();
      });

  it("12H before the open shows last evening too; with nothing traded in that time it stays on the day", async () => {
    pinClock(Date.UTC(2026, 11, 1, 10, 10));
    const night = (step: number, n: number) => DAYS.slice(5 - n).flatMap((d) => Array.from({ length: (16 * 3600) / step }, (_, i) => at(4, 0, d) + i * step)).filter((t) => t < at(5, 10)).map((t) => ({ time: t, utc: t + 5 * 3600, open: 50, high: 51, low: 49, close: 50, volume: 10 }));
    server({ bars: (s, u) => (s === "1d" ? answer(days(40)) : answer(night(SECS[s], u.searchParams.get("span") === "1 D" ? 1 : 5))) });
    const { v, host } = await open("alpaca", { ext: true } as Partial<Opts>);
    expect(times()).toEqual([at(4), at(5)]);
    await press(zoom(host, "12H"));
    expect(v.state()).toMatchObject({ range: "5D", size: "5m" });
    expect(times()[Math.ceil(view().from)]).toBe(at(17, 10, DAYS[3]));
    v.dispose();
    pinClock(Date.UTC(2026, 11, 1, 16, 0));
    server({ bars: feed });
    const b = await open("webull");
    await press(zoom(b.host, "12H"));
    expect(b.v.state()).toMatchObject({ range: "1D", size: "5m" });
    b.v.dispose();
  });
});

describe("new candles in a one-day view with room to the right", () => {
  const wide = (px: number) => vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(px);
  const OFFERS: [string, string][] = [["1m", "1 D"], ["5m", "1 D"], ["15m", "1 D"], ["30m", "1 D"], ["5m", "5 D"], ["15m", "5 D"], ["30m", "5 D"], ["1d", "1 Y"]];
  const until = async (ms: number) => vi.advanceTimersByTimeAsync(ms);

  for (const [size, step] of [["5m", 300], ["15m", 900], ["1h", 1800]] as const)
    it(`${size}: they use the room and the view stays; once it is full it moves on`, async () => {
      fakeTimers();
      wide(60 + 22 * 20);
      const secs = size === "1h" ? 3600 : step;
      const until0 = at(9, 30) + 2 * secs;
      let now = week(step, 5, until0);
      server({ bars: (s) => (s === "1d" ? answer(days(40)) : SECS[s] === step ? answer(now) : undefined), quote: () => ({ error: "none" }) });
      const { v } = mount({ ...PROBED, offers: OFFERS }, { range: "1D", size });
      await v.show("SPY");
      await until(50);
      const first = view();
      const n = times().length;
      expect(first.to - n).toBeGreaterThan(3);
      now = week(step, 5, until0 + 2 * secs);
      await until(130_000);
      expect(times()).toHaveLength(n + 2);
      expect(view()).toEqual(first);
      // The newest candle has the last place, then the view moves on.
      chartNow().timeScale().setVisibleLogicalRange({ from: first.from, to: n + 1.5 });
      now = week(step, 5, until0 + 3 * secs);
      await until(130_000);
      expect(times()).toHaveLength(n + 3);
      expect(view()).toEqual({ from: first.from + 1, to: n + 2.5 });
      v.dispose();
    });

  it("a live price that starts a candle leaves the view too", async () => {
    fakeTimers();
    wide(1000);
    const utc = (h: number, m: number) => Date.UTC(2026, 11, 1, h + 5, m);
    let trade = utc(10, 28);
    server({
      bars: (s) => (s === "5m" ? answer(week(300, 5, at(10, 30))) : s === "1d" ? answer(days(40)) : undefined),
      quote: () => ({ symbol: "SPY", last: 50, trade_time: trade, quote_time: trade, realtime: true, phase: "regular", src: "made-up" }),
    });
    const { v } = mount({ ...PROBED, offers: OFFERS }, { range: "1D", size: "5m" });
    await v.show("SPY");
    await until(50);
    const [first, n] = [view(), times().length];
    trade = utc(10, 31);
    await until(1000);
    expect(times()).toHaveLength(n + 1);
    expect(view()).toEqual(first);
    v.dispose();
  });

  it("a connection made again leaves the view where the person put it", async () => {
    fakeTimers();
    wide(1000);
    let more = OFFERS;
    server({ bars: feed, status: () => ({ ...PROBED, offers: more }) });
    const { v } = mount({ ...PROBED, offers: OFFERS }, { range: "1D", size: "5m" });
    await v.show("SPY");
    await until(50);
    const was = chartNow();
    const from = times().length - 12;
    chartNow().timeScale().setVisibleLogicalRange({ from, to: from + 20 });
    more = [...OFFERS, ["1d", "5 Y"]];
    await until(61_000);
    expect(chartNow()).not.toBe(was);
    expect(view()).toEqual({ from: times().length - 12, to: times().length + 8 });
    v.dispose();
  });

  it("a candle that comes before a picked zoom is drawn does not undo the zoom", async () => {
    fakeTimers();
    wide(1000);
    const utc = (h: number, m: number) => Date.UTC(2026, 11, 1, h + 5, m);
    let trade = utc(10, 58);
    server({
      bars: feed,
      quote: () => ({ symbol: "SPY", last: 50, trade_time: trade, quote_time: trade, realtime: true, phase: "regular", src: "made-up" }),
    });
    const { v, host } = mount({ ...PROBED, offers: OFFERS }, { range: "1D", size: "1m" });
    await v.show("SPY");
    await until(50);
    const ts = chartNow().timeScale();
    const old = view();
    // The library tells the view drawn last until the next frame, and says when it has gone to the one asked for.
    ts.getVisibleLogicalRange = () => old;
    ts.moved.clear();
    zoom(host, "1H")!.click();
    const zoomedTo = view();
    expect(zoomedTo.to - zoomedTo.from).toBeLessThan(old.to - old.from);
    const n = times().length;
    trade = utc(11, 0);
    await until(1000);
    const by = times().length - n;
    expect(by).toBeGreaterThan(0);
    expect(view()).toEqual({ from: zoomedTo.from + by, to: zoomedTo.to + by });
    v.dispose();
  });
});

describe("the Show menu says what it shows", () => {
  const said = (host: Element) => host.querySelector(".cv-said")?.textContent?.trim() ?? "";
  /** A thin stock: a few minutes traded today between 9:49 and 10:43, and the days before it whole. */
  const thin = (s: string, u: URL) => {
    if (s === "1d") return answer(days(200));
    const step = SECS[s];
    const minutes = [589, 590, 601, 611, 620, 630, 641, 643].map((m) => TODAY + m * 60);
    const today = [...new Set(minutes.map((t) => t - (t % step)))].map((t) => ({ time: t, utc: t + 5 * 3600, open: 3, high: 4, low: 2, close: 3, volume: 9 }));
    return answer(u.searchParams.get("span") === "1 D" ? today : [...week(step).filter((b) => b.time < TODAY), ...today]);
  };

  it("the same candles as before: it says why, and other candles say nothing", async () => {
    server({ bars: thin });
    const { v, host } = await open("webull", { state: { range: "1D", size: "1m", ext: true } });
    await press(zoom(host, "1H"));
    const [first, last] = [times()[Math.ceil(view().from)], times().at(-1)];
    expect([first, last]).toEqual([at(9, 49), at(10, 43)]);
    await press(zoom(host, "2H"));
    expect(said(host)).toBe("Same candles: no trades between 8:43 AM and 9:49 AM");
    // The library works a place out again from pixels.
    const { from, to } = view();
    chartNow().timeScale().setVisibleLogicalRange({ from: from + 1e-7, to: to - 1e-7 });
    await press(zoom(host, "4H"));
    expect(said(host)).toBe("Same candles: no trades between 6:43 AM and 9:49 AM");
    await press(range(host, "5D"));
    expect(said(host)).toBe("");
    await type(host, ".cv-jz-custom", "3D");
    expect(said(host)).toBe("");
    v.dispose();
  });

  // From candles too long for the span it goes to shorter ones; every press changes the picture or says why not.
  for (const source of ["webull", "alpaca"] as const)
    for (const from of ["1h", "15m", "5m", "1D"] as const)
      for (const [name, bars] of [["thin", thin], ["busy", feed]] as const)
        it(`${source}, ${name}, from ${from} candles: each of "Zoom to" does something to see`, async () => {
          const wrong: string[] = [];
          const picture = (v: ReturnType<typeof chartView>) => JSON.stringify([v.state().size, times()[Math.max(0, Math.ceil(view().from))], view().to - view().from > times().length ? "room" : view(), times().length]);
          for (const alone of [true, false]) {
            let held: Awaited<ReturnType<typeof open>> | null = null;
            for (const [k, words] of [["1H", "1 hour"], ["2H", "2 hours"], ["4H", "4 hours"], ["12H", "12 hours"], ["ALL", "all, from"]] as const) {
              if (alone || !held) {
                held?.v.dispose();
                server({ bars });
                held = await open(source, { state: { range: from === "1D" ? "1Y" : "1D", size: from, ext: true } });
              }
              const { v, host } = held;
              const was = picture(v);
              await press(zoom(host, k));
              const size = v.state().size;
              const longest = { "1H": "1m", "2H": "1m", "4H": "5m", "12H": "5m", ALL: "1D" }[k];
              if (SECS[size] > (SECS[longest] ?? Infinity) || (longest !== "1D" && !(size in SECS))) wrong.push(`${k} ${alone} is in ${size} candles`);
              if (sizeOn(host) !== size) wrong.push(`${k} ${alone} lights ${sizeOn(host)}, not ${size}`);
              if (!host.textContent!.includes(`Show ${words}`)) wrong.push(`${k} ${alone} has another label`);
              if (picture(v) === was && !said(host)) wrong.push(`${k} ${alone} changes nothing and says nothing`);
            }
            held?.v.dispose();
          }
          expect(wrong).toEqual([]);
        });

  it("words about a view of several days name the day", async () => {
    server({ bars: feed });
    const { v, host } = await open("webull", { state: { range: "5D", size: "5m", ext: true } });
    await press(zoom(host, "ALL"));
    expect(said(host)).toMatch(/^Same candles: nothing before [A-Z][a-z]{2} \d+ \d+:\d\d [AP]M is loaded$/);
    v.dispose();
  });

  it("the label of a span that is not all loaded says from when on it is", async () => {
    server({ bars: feed });
    const { v, host } = await open("webull", { state: { range: "1D", size: "1m", ext: true } });
    await type(host, ".cv-jz-custom", "90D");
    expect(host.textContent).toMatch(/Show 90D, from [A-Z][a-z]{2} \d+ ▾/);
    await press(zoom(host, "1H"));
    expect(host.textContent).toContain("Show 1 hour ▾");
    v.dispose();
  });

  it("without extended hours it does not speak for the time before the open", async () => {
    server({ bars: thin });
    const { v, host } = await open("webull", { state: { range: "1D", size: "1m", ext: false } });
    await press(zoom(host, "1H"));
    await press(zoom(host, "2H"));
    expect(said(host)).toBe("Same candles: no trades between 9:30 AM and 9:49 AM");
    v.dispose();
  });

  it("the words go after some seconds", async () => {
    fakeTimers();
    server({ bars: thin, quote: () => ({ error: "none" }) });
    const { v, host } = mount({ ...PROBED, ext: true, offers: [["1m", "1 D"], ["5m", "1 D"], ["1d", "1 Y"]] }, { range: "1D", size: "1m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    zoom(host, "1H")!.click();
    zoom(host, "2H")!.click();
    await vi.advanceTimersByTimeAsync(50);
    expect(said(host)).toContain("Same candles");
    await vi.advanceTimersByTimeAsync(9000);
    expect(said(host)).toBe("");
    v.dispose();
  });

  it("a span it cannot read says how to write one", async () => {
    server({ bars: feed });
    const { v, host } = await open("webull");
    const was = view();
    await type(host, ".cv-jz-custom", "nonsense");
    expect(said(host)).toBe("Write it like 36h, 3D or 2W");
    expect(view()).toEqual(was);
    v.dispose();
  });

  for (const [typed, want] of [["10D", ["1M", "3M"]], ["2W", ["1M", "3M"]], ["3M", ["3M"]]] as const)
    it(`${typed} typed in a five-day view reads what it needs`, async () => {
      server({ bars: (s: string) => (s === "1d" ? answer(days(200)) : answer(week(SECS[s] ?? 3600))) });
      const { v, host } = await open("webull");
      await press(range(host, "5D"));
      expect(v.state().range).toBe("5D");
      await type(host, ".cv-jz-custom", typed);
      expect(want as readonly string[]).toContain(v.state().range);
      const all = times().map((t: any) => (typeof t === "number" ? t : Date.parse(t) / 1000));
      const from = all[Math.ceil(view().from)];
      expect(from).toBeLessThan(DAYS[0]);
      if (typed === "10D") expect(all.filter((t: number) => t >= from)).toHaveLength(10);
      v.dispose();
    });

  it("five days are five days at any size, from a whole candle on, however narrow", async () => {
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(2200);
    const month = (s: string, u: URL) => (s === "1d" ? answer(days(200)) : answer([...week(SECS[s]).map((b) => ({ ...b, time: b.time - 14 * 86400, utc: b.utc - 14 * 86400 })), ...week(SECS[s])].filter(() => u.searchParams.get("span") !== "1 D")));
    server({ bars: month });
    const { v, host } = await open("webull", { webull: { ...broker, offers: [...offers, ["1m", "5 D"]] } });
    for (const size of ["4h", "1m"]) {
      await press(range(host, "5D"));
      await press((await rows(host, "size")).find((b) => b.dataset.k === size));
      expect(v.state()).toMatchObject({ range: "5D", size });
      const first = view().from === -0.5 ? 0 : view().from;
      expect(Number.isInteger(first)).toBe(true);
      expect(Math.floor(times()[first] / 86400) * 86400).toBe(DAYS[0]);
      const wide = chartNow().timeScale().width() / (view().to - view().from + 1);
      expect(chartNow().timeScale().least).toBeLessThan(wide);
      expect(chartNow().timeScale().least).toBeLessThanOrEqual(0.5);
    }
    v.dispose();
  });

  it("All says from when", async () => {
    server({ bars: feed });
    const { v, host } = await open("webull");
    await press(range(host, "5D"));
    await press(zoom(host, "ALL"));
    expect(host.textContent).toContain("Show all, from Nov 24");
    v.dispose();
  });
});
