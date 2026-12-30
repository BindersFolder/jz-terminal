import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { replayPage } from "../src/pages/replay";
import { nyWall } from "../src/chartdata";
import { forward, speedsFor, speedWords, usualSpeed } from "../src/replay/clock";
import { spans, stateAt, type ReplayBar, type ReplayDetail } from "../src/replay/engine";
import { Inside } from "../src/replay/inside";
import { guessSeconds, stepsOf } from "../src/replay/minute-path";

const chart = vi.hoisted(() => ({ series: [] as { rows: any[] }[], sets: 0, views: 0 }));
vi.mock("lightweight-charts", () => ({
  ColorType: { Solid: "solid" },
  CandlestickSeries: {},
  HistogramSeries: {},
  LineSeries: {},
  createSeriesMarkers: () => ({ setMarkers() {} }),
  createChart: () => ({
    remove() {},
    addSeries: () => {
      const s = { rows: [] as any[] };
      chart.series.push(s);
      return {
        setData: (rows: any[]) => void ((s.rows = [...rows]), chart.sets++),
        update: (row: any) => {
          const last = s.rows.at(-1);
          if (last && row.time < last.time) throw new Error("Cannot update oldest data");
          if (last?.time === row.time) s.rows.pop();
          s.rows.push(row);
        },
        priceScale: () => ({ applyOptions() {} }),
        createPriceLine: () => ({}),
        removePriceLine() {},
        priceToCoordinate: (p: number) => 100 - p,
        coordinateToPrice: (y: number) => 100 - y,
      };
    },
    timeScale: () => ({
      width: () => 500,
      subscribeVisibleLogicalRangeChange() {},
      unsubscribeVisibleLogicalRangeChange() {},
      setVisibleLogicalRange: () => void chart.views++,
    }),
  }),
}));

const MIN = 60_000;
const iso = (ms: number) => new Date(ms).toISOString();
/** June 14, 2022: 16:45 to 16:59 New York, then 18:00 to 18:14, the next futures day. */
const EVE = Date.parse("2022-06-14T20:45:00Z");
const TIMES = Array.from({ length: 30 }, (_, i) => EVE + (i < 15 ? i : i + 60) * MIN);
const NQ = { id: "NQ", tick: 0.25, decimals: 2 };
const minute = (i: number) => {
  const p = 11_500 + ((i * 7) % 11) - 5;
  return { time: TIMES[i] / 1000, open: p, high: p + 3.25, low: p - 2.5, close: p + ((i % 3) - 1) * 1.25, volume: 100 + i };
};
/** The recorded seconds: not the ones the guess makes for this market, and none in every seventh. */
const SECONDS = TIMES.flatMap((_, i) => guessSeconds({ ...NQ, id: "ES" }, minute(i)).filter((_, k) => k % 7 !== 3));
const row = (b: { time: number; open: number; high: number; low: number; close: number; volume: number }) => [b.time, b.open, b.high, b.low, b.close, b.volume];

function detail(over: Partial<ReplayDetail> = {}): ReplayDetail {
  return {
    id: 9,
    symbol: "NQ-FUT",
    title: "NQ",
    source: "Price history",
    trade_id: null,
    stream_safe: false,
    started_at: iso(EVE),
    ended_at: iso(TIMES[29] + MIN),
    grade: "",
    tags: [],
    bar_size: "1m",
    capture_mode: "snapshot",
    bars: TIMES.map((t, i) => ({ ...minute(i), time: iso(t) })),
    ticks: [],
    executions: [],
    notes: [],
    drawings: [],
    news: [],
    ...over,
  };
}
const stock = (over: Partial<ReplayDetail> = {}) => detail({ symbol: "GRTW", source: "chart", ...over });

let saved: ReplayDetail;
let library: { 1: number[][] | null; 60: number[][] | null };
let asked: string[];
beforeEach(() => {
  saved = detail();
  library = { 1: SECONDS.map(row), 60: TIMES.map((_, i) => row(minute(i))) };
  asked = [];
  vi.stubGlobal("fetch", async (url: string) => {
    const q = new URL(url, "http://x").searchParams;
    if (q.has("market")) {
      asked.push(url);
      const step = Number(q.get("step")) as 1 | 60,
        rows = library[step];
      if (step === 60 && !rows) return new Response(JSON.stringify({ error: "gone" }), { status: 400 });
      return Response.json({ step, recorded: !!rows, bars: (rows ?? []).filter(([t]) => t >= Number(q.get("from")) && t < Number(q.get("to"))) });
    }
    return Response.json(url === "/api/replays/9" ? saved : url === "/api/replays/history" ? { markets: [], bar_sizes: [] } : { replays: [] });
  });
});
afterEach(() => {
  window.dispatchEvent(new Event("station:leave"));
  document.body.replaceChildren();
  sessionStorage.clear();
  history.replaceState(null, "", "/");
  chart.series.length = 0;
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** The last candle of `r` at `ms`, once what it needs has arrived. */
async function at(r: ReplayDetail, ms: number, inside = new Inside(r)) {
  const list = spans(r);
  await Promise.all(list.map((s) => inside.load(s, ms)));
  return { state: stateAt(r, ms, false, inside.candle), inside, list };
}
const last = async (r: ReplayDetail, ms: number) => (await at(r, ms)).state.visibleBars.at(-1);
const sumOf = (rows: { open: number; high: number; low: number; close: number; volume: number }[]) => ({
  open: rows[0].open,
  high: Math.max(...rows.map((x) => x.high)),
  low: Math.min(...rows.map((x) => x.low)),
  close: rows.at(-1)!.close,
  volume: rows.reduce((a, x) => a + x.volume, 0),
});

describe("the guess inside a candle", () => {
  it("is the one JZ Charts makes", () => {
    const s = guessSeconds(NQ, { time: 1655213400, open: 11500, high: 11512.5, low: 11493.25, close: 11504.75, volume: 1234 });
    expect(s.map((x) => x.close)).toEqual([
      11498.75, 11497.25, 11497.25, 11498, 11496.5, 11495.25, 11493.75, 11493.75, 11493.25, 11494.5, 11496.75, 11498.25, 11499, 11498.25, 11500.25, 11500, 11499, 11500.75, 11500.5, 11500.5, 11501, 11500,
      11501, 11502.75, 11503, 11504.5, 11504.5, 11506.75, 11507.5, 11508.5, 11510.75, 11511.75, 11512.5, 11512.5, 11512.5, 11511.75, 11510.75, 11511, 11510.5, 11509.5, 11511, 11511, 11510.75, 11511.5,
      11510.25, 11510, 11509, 11507.75, 11506, 11507.25, 11506.75, 11507.5, 11505.5, 11504.25, 11504.5, 11505.25, 11506.25, 11505.25, 11505, 11504.75,
    ]);
    expect(s.map((x) => x.volume)).toEqual([
      13, 10, 11, 21, 13, 16, 19, 34, 16, 32, 10, 20, 30, 30, 29, 10, 10, 8, 18, 27, 23, 19, 21, 25, 15, 23, 28, 32, 33, 31, 9, 15, 11, 20, 10, 30, 33, 33, 32, 24, 9, 16, 33, 34, 15, 33, 14, 14, 29, 22, 18, 12,
      9, 15, 21, 10, 12, 25, 25, 24,
    ]);
    const z = guessSeconds({ id: "ZN", tick: 0.015625, decimals: 6 }, { time: 1655213460, open: 118, high: 118.0625, low: 117.984375, close: 118.015625, volume: 77 });
    expect(z.slice(38, 60).map((x) => x.close)).toEqual([
      118.03125, 118.03125, 118.03125, 118.046875, 118.046875, 118.046875, 118.046875, 118.046875, 118.0625, 118.0625, 118.0625, 118.0625, 118.0625, 118.0625, 118.046875, 118.046875, 118.046875, 118.046875,
      118.03125, 118.03125, 118.015625, 118.015625,
    ]);
  });

  it("keeps the open, high, low, close and volume of a candle of any length", () => {
    for (const n of [1, 2, 3, 4, 7, 23, 60, 300, 3600])
      for (let i = 0; i < 60; i++) {
        const open = 1.2345 + (i % 7) / 1e4;
        const bar = { time: 1655213400 + 60 * i, open, high: 1.2362, low: 1.2331, close: 1.2331 + (i % 31) / 1e4, volume: 977 + i };
        const s = guessSeconds(stepsOf("GRTW", [bar]), bar, n);
        expect(s).toHaveLength(n);
        expect(sumOf(s)).toEqual({ open: bar.open, high: bar.high, low: bar.low, close: bar.close, volume: bar.volume });
        expect(s.every((x) => x.volume >= 0)).toBe(true);
      }
  });

  it("reads a market's price step from its candles", () => {
    expect(stepsOf("NQ", detail().bars)).toEqual(NQ);
    const zn = [118, 118.015625, 118.046875].map((p) => ({ open: p, high: p, low: p, close: p }));
    expect(stepsOf("ZN", zn)).toEqual({ id: "ZN", tick: 0.015625, decimals: 6 });
    expect(stepsOf("X", [{ open: 5, high: 5, low: 5, close: 5 }])).toEqual({ id: "X", tick: 0.01, decimals: 2 });
  });
});

describe("a candle while it forms", () => {
  const T = TIMES[4];
  it("stands at second 0, 17, 59 and the end as the recorded seconds did", async () => {
    const real = SECONDS.filter((s) => s.time >= T / 1000 && s.time < T / 1000 + 60);
    expect((await at(detail(), T)).state.visibleBars).toHaveLength(4);
    for (const k of [17, 59]) expect(await last(detail(), T + k * 1000)).toEqual({ time: iso(T), ...sumOf(real.filter((s) => s.time < T / 1000 + k)) });
    // Second 17 is only known once it is over.
    expect(await last(detail(), T + 17_999)).toEqual(await last(detail(), T + 17_000));
    expect(await last(detail(), T + MIN)).toEqual({ ...minute(4), time: iso(T) });
  });

  it("uses the guess, and says so, where no seconds were recorded", async () => {
    const path = guessSeconds(NQ, minute(4));
    library[1] = null;
    for (const r of [detail(), stock()])
      for (const k of [17, 59]) {
        const { state, inside, list } = await at(r, T + k * 1000);
        const own = r.symbol === "GRTW" ? guessSeconds({ ...NQ, id: "GRTW" }, minute(4)) : path;
        expect(state.visibleBars.at(-1)).toEqual({ time: iso(T), ...sumOf(own.slice(0, k)) });
        expect(inside.guess(list[4], T + k * 1000)).toBe("minute");
      }
    library[1] = SECONDS.map(row);
    const real = await at(detail(), T + 17_000);
    expect(real.inside.guess(real.list[4], T + 17_000)).toBe("");
  });

  it("puts trades recorded with REC before both", async () => {
    const bar: ReplayBar = { ...minute(4), time: iso(T), baseline: { at: iso(T + 20_000), open: 11_494, high: 11_495, low: 11_493.5, close: 11_494.5, volume: 40 } };
    const r = stock({ bars: [bar], ticks: [{ at: iso(T + 30_250), price: 11_496 }, { at: iso(T + 40_000), price: 11_493 }], started_at: iso(T), ended_at: iso(T + MIN) });
    // Before REC began: a guess that ends where REC found the candle.
    const early = await at(r, T + 10_000);
    expect(early.inside.guess(early.list[0], T + 10_000)).toBe("minute");
    const e = early.state.visibleBars[0];
    expect(e.open).toBe(11_494);
    expect(e.high).toBeLessThanOrEqual(11_495);
    expect(e.volume).toBeLessThan(40);
    expect(await last(r, T + 20_000)).toMatchObject({ open: 11_494, high: 11_495, low: 11_493.5, close: 11_494.5, volume: 40 });
    const live = await at(r, T + 30_250);
    expect(live.state.visibleBars[0]).toMatchObject({ high: 11_496, low: 11_493.5, close: 11_496 });
    expect(live.inside.guess(live.list[0], T + 30_250)).toBe("");
    expect((await last(r, T + 40_000))!).toMatchObject({ low: 11_493, close: 11_493, volume: 40 + Math.floor(((bar.volume - 40) * 9_750) / 29_750) });
    // No quote yet since REC began: the volume stays where REC found it.
    expect(await last(r, T + 30_000)).toMatchObject({ close: 11_494.5, volume: 40 });
    expect(await last(r, T + MIN)).toBe(bar);
  });

  it("builds a larger candle from the minutes under it, and guesses it whole where there are none", async () => {
    const five = (i: number) => ({ time: iso(TIMES[i]), ...sumOf([0, 1, 2, 3, 4].map((k) => minute(i + k))) });
    const r = detail({ bar_size: "5m", bars: [five(0), five(5)] });
    const real = SECONDS.filter((s) => s.time >= TIMES[7] / 1000 && s.time < TIMES[7] / 1000 + 30);
    expect(await last(r, TIMES[7] + 30_000)).toEqual({ time: iso(TIMES[5]), ...sumOf([minute(5), minute(6), ...real]) });
    library[1] = null;
    const guess = guessSeconds(NQ, minute(7)).slice(0, 30);
    expect(await last(r, TIMES[7] + 30_000)).toEqual({ time: iso(TIMES[5]), ...sumOf([minute(5), minute(6), ...guess]) });
    library[60] = null;
    for (const x of [r, { ...r, symbol: "GRTW", source: "chart" }]) {
      const none = await at(x, TIMES[7] + 30_000);
      expect(none.inside.guess(none.list[1], TIMES[7] + 30_000)).toBe("candle");
      const b = none.state.visibleBars[1];
      expect(b.high).toBeLessThanOrEqual(five(5).high);
      expect(b.low).toBeGreaterThanOrEqual(five(5).low);
      expect(b.volume).toBeLessThan(five(5).volume);
    }
  });

  it("knows a daily candle of futures began at 18:00 the evening before", async () => {
    const day = (d: string, from: number, to: number) => ({ time: `${d}T04:00:00.000Z`, ...sumOf(TIMES.map((_, i) => minute(i)).slice(from, to)) });
    const r = detail({ bar_size: "1D", bars: [day("2022-06-14", 0, 15), day("2022-06-15", 15, 30)], started_at: "2022-06-14T04:00:00.000Z", ended_at: "2022-06-16T04:00:00.000Z" });
    expect(await last(r, Date.parse("2022-06-14T20:47:00Z"))).toMatchObject(sumOf([minute(0), minute(1)]));
    // The evening of the 14th belongs to the 15th, whose candle starts at midnight.
    expect(await last(r, Date.parse("2022-06-14T23:00:00Z"))).toMatchObject(sumOf(TIMES.slice(0, 15).map((_, i) => minute(i))));
    expect(await last(r, Date.parse("2022-06-15T04:01:00Z"))).toMatchObject(sumOf(TIMES.slice(15).map((_, i) => minute(i + 15))));
  });

  it("shows nothing of what comes later", async () => {
    const ms = TIMES[5] + 23_000;
    const other = (b: number[]) => (b[0] * 1000 >= ms ? [b[0], 1, 2, 0.5, 1.5, 9e6] : b);
    const later = (r: ReplayDetail) => ({ ...r, bars: r.bars.map((b, i) => (i >= 5 && !b.baseline ? { ...b, high: 9e5, low: 1, close: 7, volume: 9e6 } : b)) });
    const a = (await at(detail(), ms)).state;
    library = { 1: SECONDS.map(row).map(other), 60: null };
    expect((await at(later(detail()), ms)).state).toEqual(a);
    const ticks = Array.from({ length: 50 }, (_, k) => ({ at: iso(TIMES[5] + k * 1000), price: 11_500 + (k % 9), volume: 2 }));
    const cut = ticks.map((t) => (Date.parse(t.at) > ms ? { ...t, price: 3, volume: 9e6 } : t));
    expect((await at(later(stock({ ticks: cut })), ms)).state).toEqual((await at(stock({ ticks }), ms)).state);
  });
});

describe("the clock", () => {
  it("says what a speed means and offers those at which a candle can be seen forming", () => {
    expect([1, 10, 60, 120, 3600, 14400, 86400].map(speedWords)).toEqual([
      "1x · real time",
      "10x · 10 seconds a second",
      "60x · 1 minute a second",
      "120x · 2 minutes a second",
      "3600x · 1 hour a second",
      "14400x · 4 hours a second",
      "86400x · 1 day a second",
    ]);
    expect(speedsFor(60)).toEqual([1, 2, 5, 10, 30, 60]);
    expect(speedsFor(300).at(-1)).toBe(300);
    expect([60, 300, 3600, 86400].map(usualSpeed)).toEqual([5, 30, 300, 14400]);
  });

  it("stops at a close and goes over a stretch without candles", () => {
    const list = spans(detail()),
      shut = TIMES[14] + MIN,
      end = TIMES[29] + MIN;
    expect(forward(list, TIMES[3], 700, end)).toBe(TIMES[3] + 700);
    expect(forward(list, TIMES[3] + 59_900, 200, end)).toBe(TIMES[4] + 100);
    expect(forward(list, shut - 100, 1000, end)).toBe(shut);
    expect(forward(list, shut, 1000, end)).toBe(TIMES[15]);
    expect(forward(list, shut + 5 * MIN, 1000, end)).toBe(TIMES[15]);
    expect(forward(list, end - 100, 1000, end)).toBe(end);
  });
});

describe("a replay that plays", () => {
  const by = <T extends HTMLElement>(label: string) => document.querySelector<T>(`[aria-label="${label}"]`)!;
  const click = (text: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === text)!.click();
  const tick = (label: string) => [...document.querySelectorAll("label")].find((l) => l.textContent === label)!.querySelector("input")!.click();
  const clock = () => [...document.querySelectorAll(".rp-work strong")].at(-1)!.textContent!;
  const word = () => {
    const g = document.querySelector<HTMLElement>(".rp-guess")!;
    return g.hidden ? "" : g.textContent;
  };
  async function open(speed = "10") {
    chart.series.length = 0;
    history.replaceState(null, "", "/replay?id=9");
    replayPage(document.body);
    await vi.waitFor(() => expect(chart.series.length).toBe(5));
    vi.useFakeTimers();
    tick("EMA9");
    tick("EMA20");
    by<HTMLSelectElement>("Speed").value = speed;
  }
  const opened = (i: number, over: Partial<ReplayDetail> = {}) => {
    const r = detail(over);
    r.bars[i] = { ...r.bars[i], start_at: iso(TIMES[i]) };
    return r;
  };
  const drawn = () => chart.series.map((s) => s.rows.map(({ time, open, high, low, close, volume, value, color }) => ({ time, open, high, low, close, volume, value, color })));
  /** What a full draw at `ms` would put on the chart. */
  async function fresh(r: ReplayDetail, ms: number, inside: Inside) {
    const { state: f } = await at(r, ms, inside);
    const time = f.visibleBars.map((b) => nyWall(Date.parse(b.time)));
    const line = (v: (number | null)[]) => v.flatMap((value, i) => (value === null ? [] : [{ time: time[i], value }]));
    const none = { open: undefined, high: undefined, low: undefined, close: undefined, volume: undefined, value: undefined, color: undefined };
    return [
      f.visibleBars.map((b, i) => ({ time: time[i], open: b.open, high: b.high, low: b.low, close: b.close, volume: b.volume })),
      f.visibleBars.map((b, i) => ({ time: time[i], value: b.volume, color: b.close >= b.open ? "#287e70" : "#a34b55" })),
      ...[f.vwap, f.ema9, f.ema20].map(line),
    ].map((rows) => rows.map((x) => ({ ...none, ...x })));
  }

  for (const kind of ["recorded seconds", "a guess"])
    it(`draws, frame by frame from ${kind}, just what a full draw would, across the daily break`, async () => {
      if (kind === "a guess") library[1] = null;
      saved = opened(13);
      await open();
      const list = spans(saved),
        end = TIMES[29] + MIN,
        inside = new Inside(saved);
      let ms = TIMES[13];
      expect(drawn()[0]).toHaveLength(13);
      const sets = chart.sets;
      click("Play");
      // The first frame only fetches.
      await vi.advanceTimersByTimeAsync(100);
      expect(drawn()[0]).toHaveLength(13);
      let due = 1000,
        jumps = 0;
      for (let k = 0; k < 520; k++) {
        await vi.advanceTimersByTimeAsync(100);
        due += 1000;
        const to = forward(list, ms, due, end);
        due = 0;
        if (to === TIMES[15]) jumps++;
        ms = to;
        if (k % 7 === 0 || ms % MIN < 2000) expect(drawn(), `${k}: ${iso(ms)}`).toEqual(await fresh(saved, ms, inside));
        if (ms % MIN > 2000) expect(word()).toBe(kind === "a guess" ? "estimated inside the minute" : "");
      }
      expect(jumps).toBe(1);
      expect(ms).toBeGreaterThan(TIMES[21]);
      // Not one of those frames drew the whole chart again.
      expect(chart.sets).toBe(sets);
    });

  it("draws a REC replay, frame by frame, just what a full draw would, and marks what is estimated", async () => {
    // Four candles from before REC, then REC 20 seconds into the fifth, with a quote every 3.3 seconds and no sizes.
    const from = TIMES[4] + 20_000,
      till = TIMES[8] + MIN;
    const ticks = Array.from({ length: 84 }, (_, k) => ({ at: iso(from + 2_100 + k * 3_300), price: 11_500 + ((k * 5) % 13) / 4 })).filter((t) => Date.parse(t.at) < till);
    const bars = detail().bars.slice(0, 9).map((b, i) => {
      if (i < 4) return b;
      const own = ticks.filter((t) => Date.parse(t.at) >= TIMES[i] && Date.parse(t.at) < TIMES[i] + MIN).map((t) => t.price);
      const base = { at: iso(from), open: 11_500, high: 11_501, low: 11_499, close: 11_500.5, volume: 40 };
      const first = i === 4 ? base : { open: own[0], high: own[0], low: own[0] };
      return { time: b.time, open: first.open, high: Math.max(first.high, ...own), low: Math.min(first.low, ...own), close: own.at(-1)!, volume: b.volume, ...(i === 4 ? { baseline: base } : {}) };
    });
    saved = stock({ capture_mode: "live", bars, ticks, ended_at: iso(till) });
    await open("10");
    const inside = new Inside(saved),
      closes = new Set<number>();
    click("Play");
    for (let ms = TIMES[1] + 1000; ms < till; ms += 1000) {
      await vi.advanceTimersByTimeAsync(100);
      expect(drawn(), iso(ms)).toEqual(await fresh(saved, ms, inside));
      if (ms % MIN === 0) continue;
      expect(word(), iso(ms)).toBe(ms < from ? "estimated inside the minute" : "");
      const bar = chart.series[0].rows.at(-1);
      const quoted = ticks.some((t) => Date.parse(t.at) >= ms - (ms % MIN) && Date.parse(t.at) <= ms);
      if (quoted) expect(document.querySelector(".rp-info")!.textContent).toContain("volume & VWAP approximate");
      else if (ms >= from && ms < TIMES[5]) expect(bar.volume).toBe(40);
      if (ms > TIMES[6] && ms < TIMES[7]) closes.add(bar.close);
    }
    expect(closes.size).toBeGreaterThan(10);
  });

  it("moves in real seconds times the speed, stops halfway through a candle, and steps from there", async () => {
    saved = stock({ ended_at: iso(TIMES[14] + MIN), bars: detail().bars.slice(0, 15) });
    await open("1");
    expect(clock()).toContain("4:46:00 PM");
    click("Play");
    await vi.advanceTimersByTimeAsync(17_000);
    expect(clock()).toContain("4:46:17 PM");
    const path = guessSeconds({ ...NQ, id: "GRTW" }, minute(1));
    expect(chart.series[0].rows.at(-1)).toMatchObject(sumOf(path.slice(0, 17)));
    by<HTMLSelectElement>("Speed").value = "30";
    await vi.advanceTimersByTimeAsync(1000);
    expect(clock()).toContain("4:46:47 PM");
    click("Pause");
    expect(word()).toBe("estimated inside the minute");
    await vi.advanceTimersByTimeAsync(5000);
    expect(clock()).toContain("4:46:47 PM");
    expect(chart.series[0].rows.at(-1)).toMatchObject(sumOf(path.slice(0, 47)));
    click("+1");
    expect(clock()).toContain("4:47:00 PM");
    expect(chart.series[0].rows).toHaveLength(2);
    expect(chart.series[0].rows.at(-1)).toMatchObject({ close: minute(1).close, volume: minute(1).volume });
    expect(word()).toBe("");
    by<HTMLSelectElement>("Speed").value = "60";
    click("Play");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(clock()).toContain("5:00:00 PM");
    expect([...document.querySelectorAll("button")].some((b) => b.textContent === "Play")).toBe(true);
    expect(asked).toEqual([]);
  });

  it("plays the same twice, and shows nothing of what comes later on the way", async () => {
    const note = (at_ms: number, text: string) => ({ id: at_ms, at_ms, text, price: 11_500, tag: "", kind: "note", bar_time: iso(at_ms) }) as const;
    const run = async (r: ReplayDetail) => {
      saved = r;
      await open();
      const seen: string[] = [];
      click("Play");
      for (let k = 0; k < 130; k++) {
        await vi.advanceTimersByTimeAsync(100);
        seen.push(JSON.stringify(drawn()) + document.querySelector(".rp-work")!.textContent);
      }
      window.dispatchEvent(new Event("station:leave"));
      document.body.replaceChildren();
      vi.useRealTimers();
      return seen;
    };
    const r = () => opened(4, { notes: [note(TIMES[5] + 30_500, "mine")] });
    const a = await run(r());
    expect(new Set(a).size).toBeGreaterThan(120);
    expect(a.findIndex((x) => x.includes("mine"))).toBe(90);
    expect(await run(r())).toEqual(a);
    // Everything after 16:51:10, the last moment shown, is another story.
    const cut = TIMES[6] + 10_000;
    library[1] = library[1]!.map((b) => (b[0] * 1000 >= cut ? [b[0], 1, 2, 0.5, 1.5, 9e6] : b));
    const other = r();
    other.bars = other.bars.map((b, i) => (i >= 6 ? { ...b, open: 2, high: 9e5, low: 1, close: 7, volume: 9e6 } : b));
    other.notes.push(note(cut + 5000, "later"));
    expect(await run(other)).toEqual(a);
  });
});
