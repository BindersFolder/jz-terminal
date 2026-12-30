import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, chartNow, bars as barCalls, fakeTimers, pinClock, reset, server } from "./schwabstub";
import { chartClock, chartView, type ChartState } from "../src/chart";
import { PRIOR_KEYS, priorDay, priorMore, priorNext, priorPeriod, type IBar, type PBar, type PriorHeld, type PriorRead } from "../src/chartdata";
import { cleanPartialChartSettings, decodeCompactSettings, encodeCompactSettings, isEmptyPartialSettings } from "../src/chartsettings";
import { cleanState, decodeState, encodeState } from "../src/layouts";
import { isUsTradingDay, usCloseMinute } from "../src/tradinghours";
import { chartParams, chartStateOf } from "../src/windows";

const at = (day: string, hm: string) => Date.parse(`${day}T${hm}:00Z`) / 1000;
const bar = (day: string, hm: string, high: number, low = high - 1, more: Partial<IBar> = {}): IBar => ({ time: at(day, hm), utc: at(day, hm) + 5 * 3600, open: low, high, low, close: high, ...more });
const d = (time: string, high: number, low = high - 1, more: Partial<PBar> = {}): PBar => ({ time, open: low, high, low, close: high, ...more });
const read = (now: number, bars: IBar[], more: Partial<PriorRead> = {}): PriorRead => ({ secs: 60, bars, to: now, allHours: true, ...more });
const held = (day: string, hm: string, bars: IBar[], more: Partial<PriorHeld> = {}, r: Partial<PriorRead> = {}): PriorHeld => {
  const now = at(day, hm);
  return { now, step: 60, reads: bars.length ? [read(now, bars, r)] : [], daily: [], dailyTo: now, night: false, round: false, trading: isUsTradingDay, close: usCloseMinute, ...more };
};
const TUE = "2026-12-22", WED = "2026-12-23", THU = "2026-12-24", SUN = "2026-12-27", MON = "2026-12-28"; // Dec 24 closes at 1 PM, Dec 25 is a holiday
const why = (x: ReturnType<typeof priorPeriod>) => ("why" in x ? x.why : null);

describe("the prior minutes and hour", () => {
  const morning = [bar(WED, "09:50", 9), bar(WED, "10:00", 5), bar(WED, "10:03", 7, 2), bar(WED, "10:05", 50, 1), bar(WED, "10:07", 60, 0.5)];

  it("is the last finished one, and neither the running one nor anything later counts", () => {
    expect(priorPeriod(held(WED, "10:07", morning), "m5")).toEqual({ high: 7, low: 2 });
    expect(priorPeriod(held(WED, "10:04", morning), "m5")).toEqual({ high: 9, low: 8 });
  });

  it("passes over minutes in which nothing traded, also a night and a weekend", () => {
    expect(priorPeriod(held(WED, "10:59", morning.slice(0, 3)), "m5")).toEqual({ high: 7, low: 2 });
    expect(priorPeriod(held(MON, "04:01", [bar(THU, "16:10", 8), bar(THU, "16:31", 6)]), "m15")).toEqual({ high: 6, low: 5 });
  });

  it("is not told from a read that stopped before it ended", () => {
    const old = { to: at(WED, "09:52") };
    expect(why(priorPeriod(held(WED, "10:07", morning.slice(0, 1), {}, old), "m5"))).toBe("The newest candles are not read yet");
    // A fresh read of the size shown is taken before an old one, and an old one is never used in its place.
    const five = read(at(WED, "10:07"), [bar(WED, "09:55", 3), bar(WED, "10:00", 4), bar(WED, "10:05", 9)], { secs: 300 });
    const h = held(WED, "10:07", [], { step: 300, reads: [five, read(0, morning.slice(0, 1), old)] });
    expect(priorPeriod(h, "m5")).toEqual({ high: 4, low: 3 });
    expect(why(priorPeriod(h, "m1"))).toBe("Shorter than the candles shown");
  });

  it("is not told where the candles held begin inside it, or can't make it", () => {
    expect(why(priorPeriod(held(WED, "10:07", morning.slice(2)), "m5"))).toBe("The candles held start later");
    expect(priorPeriod(held(WED, "10:07", morning.slice(1)), "m5")).toEqual({ high: 7, low: 2 });
    const ten = held(WED, "10:07", morning, { step: 600 }, { secs: 600 });
    expect(why(priorPeriod(ten, "m15"))).toBe("Can't be made from these candles");
  });

  it("counts all hours: without pre-market and after hours it is told only inside regular ones", () => {
    const b = [bar(WED, "09:30", 4), bar(WED, "10:10", 6), bar(WED, "15:59", 8)];
    const no = { allHours: false };
    expect(why(priorPeriod(held(WED, "10:05", b.slice(0, 1), {}, no), "h1"))).toContain("No pre-market");
    expect(priorPeriod(held(WED, "11:05", b.slice(0, 2), {}, no), "h1")).toEqual({ high: 6, low: 5 });
    expect(priorPeriod(held(WED, "16:00", b, {}, no), "m1")).toEqual({ high: 8, low: 7 });
    expect(why(priorPeriod(held(WED, "16:05", b, {}, no), "m1"))).toContain("No pre-market");
    // At 1 PM on a short day.
    expect(why(priorPeriod(held(THU, "13:10", [bar(THU, "12:00", 5), bar(THU, "12:59", 5)], {}, no), "m5"))).toContain("No pre-market");
  });

  it("leaves out the overnight session unless the chart shows it", () => {
    const b = [bar(WED, "19:58", 5), bar(WED, "21:00", 9)];
    expect(priorPeriod(held(WED, "22:00", b), "m1")).toEqual({ high: 5, low: 4 });
    expect(priorPeriod(held(WED, "22:00", b, { night: true }), "m1")).toEqual({ high: 9, low: 8 });
  });
});

describe("the prior day", () => {
  const days = [bar(TUE, "15:00", 2), bar(WED, "04:10", 11), bar(WED, "10:00", 5), bar(WED, "19:59", 6, 1), bar(THU, "08:00", 7), bar(THU, "12:59", 8), bar(THU, "16:59", 9, 3)];

  it("is the trading day before the one shown, all hours, over a holiday, a weekend and before 4 AM", () => {
    const wed = { high: 11, low: 1 };
    const thu = { high: 9, low: 3 };
    for (const [day, hm] of [[THU, "04:00"], [THU, "12:00"], ["2026-12-25", "12:00"], ["2026-12-26", "12:00"], [SUN, "21:00"], [MON, "03:59"]])
      expect([day, hm, priorPeriod(held(day, hm, days), "d1")]).toEqual([day, hm, wed]);
    for (const [day, hm] of [[MON, "04:00"], [MON, "11:00"], ["2026-12-29", "03:00"]]) expect([day, hm, priorPeriod(held(day, hm, days), "d1")]).toEqual([day, hm, thu]);
  });

  it("is Thursday once Sunday night's trades are on the chart", () => {
    const b = [...days, bar(SUN, "20:05", 20, 19, { sess: "night" })];
    expect(priorPeriod(held(SUN, "21:00", b, { night: true, lastDay: SUN }), "d1")).toEqual({ high: 9, low: 3 });
  });

  it("is not told from a first day that may be cut short, from quotes, or from a read made before it ended", () => {
    const no = "The candles held don't cover that day";
    // From 4:10 AM on it still has all of the regular hours; from 10:00 AM on it has neither.
    expect(priorPeriod(held(THU, "12:00", days.slice(1)), "d1")).toEqual({ high: 5, low: 4, regular: true });
    expect(why(priorPeriod(held(THU, "12:00", days.slice(2)), "d1"))).toBe("The candles held start after that day");
    // Alpaca's IEX feed starts at 8 AM.
    expect(priorPeriod(held(THU, "12:00", days, {}, { startsLate: true }), "d1")).toEqual({ high: 5, low: 4, regular: true });
    expect(why(priorPeriod(held(THU, "12:00", days.map((b) => (b.high === 5 ? { ...b, q: true } : b))), "d1"))).toBe(no);
    expect(why(priorPeriod(held(THU, "12:00", days, {}, { to: at(WED, "15:00") }), "d1"))).toBe(no);
  });

  it("falls back on regular hours and says so", () => {
    const daily = [d(TUE, 3), d(WED, 6, 2), d(THU, 8)];
    expect(priorPeriod(held(THU, "12:00", [], { daily }), "d1")).toEqual({ high: 6, low: 2, regular: true });
    expect(priorPeriod(held(THU, "12:00", days, {}, { allHours: false }), "d1")).toEqual({ high: 5, low: 4, regular: true });
    // Read while that day still ran, or made of quotes.
    expect(why(priorPeriod(held(THU, "12:00", [], { daily, dailyTo: at(WED, "15:00") }), "d1"))).not.toBeNull();
    expect(why(priorPeriod(held(THU, "12:00", [], { daily: [daily[0], { ...daily[1], q: true }] }), "d1"))).not.toBeNull();
  });
});

describe("the prior week and month", () => {
  const daily = ["2026-10-30", "2026-11-02", "2026-11-27", "2026-11-30", "2026-12-01", "2026-12-14", "2026-12-18", "2026-12-21", THU].map((t, i) => d(t, 10 + i));
  it("are the calendar's, from the daily candles", () => {
    expect(priorPeriod(held(WED, "12:00", [], { daily }), "w1")).toEqual({ high: 16, low: 14 });
    expect(priorPeriod(held(MON, "04:00", [], { daily }), "w1")).toEqual({ high: 18, low: 16 });
    expect(priorPeriod(held(WED, "12:00", [], { daily }), "mo1")).toEqual({ high: 13, low: 10 });
    expect(why(priorPeriod(held(WED, "12:00", [], { daily: daily.slice(2) }), "mo1"))).toBe("The daily candles held don't cover that month");
    expect(why(priorPeriod(held(WED, "12:00", []), "w1"))).toBe("No daily candles held");
  });
  it("the week also from finer candles that cover it, regular hours as in the daily ones", () => {
    const b = [bar("2026-12-11", "15:00", 1), bar("2026-12-14", "08:00", 99), bar("2026-12-14", "10:00", 5), bar("2026-12-18", "15:55", 7, 2), bar("2026-12-18", "17:00", 88), bar(WED, "10:00", 50)];
    expect(priorPeriod(held(WED, "12:00", b), "w1")).toEqual({ high: 7, low: 2 });
  });
  it("are told on longer candles, and shorter ones are not", () => {
    const h = held(WED, "12:00", [], { daily, step: 604800 });
    expect(why(priorPeriod(h, "d1"))).toBe("Shorter than the candles shown");
    expect(priorPeriod(h, "w1")).toEqual({ high: 16, low: 14 });
  });
});

it("changes when a running period ends", () => {
  expect(priorNext(at(WED, "10:07"), ["m5", "h1", "d1"])).toBe(at(WED, "10:10"));
  expect(priorNext(at(WED, "10:07"), ["d1"])).toBe(at(THU, "04:00"));
  expect(priorNext(at(WED, "03:59"), ["w1"])).toBe(at(WED, "04:00"));
});

describe("kept with the chart's settings", () => {
  const settings = { display: { crosshair: true }, prior: { h1: true, d1: true } };
  it("goes through an address, a layout and the cleaning unchanged", () => {
    const cs = encodeCompactSettings(settings);
    expect(cs).toMatch(/^[\w.#-]+$/);
    expect(decodeCompactSettings(cs)).toEqual(settings);
    expect(cleanPartialChartSettings(settings)).toEqual(settings);
    expect(decodeCompactSettings(encodeCompactSettings({ prior: Object.fromEntries(PRIOR_KEYS.map((k) => [k, true])) }))?.prior).toEqual(Object.fromEntries(PRIOR_KEYS.map((k) => [k, true])));
    const s: ChartState = { source: "schwab", range: "1D", size: "5m", type: "candles", inds: [], ext: true, settings };
    const q = new URLSearchParams(Object.entries(chartParams(s)).filter((x): x is [string, string] => x[1] !== null));
    expect(chartStateOf(q).settings).toEqual(settings);
    const layout = cleanState("chart", { symbol: "SPY", range: "1D", size: "5m", settings });
    expect(layout.settings).toEqual(settings);
    expect(decodeState("chart", encodeState("chart", layout)).settings).toEqual(settings);
  });
  it("made-up words in it are dropped, and none is nothing", () => {
    expect(cleanPartialChartSettings({ prior: { d1: "yes", x: true, w1: true } })).toEqual({ prior: { w1: true } });
    expect(cleanPartialChartSettings({ prior: {} })).toBeUndefined();
    expect(decodeCompactSettings("pr.zz")).toBeUndefined();
    expect(isEmptyPartialSettings({ prior: undefined })).toBe(true);
  });
});

describe("what else has to be read", () => {
  const today = [bar(THU, "04:00", 7), bar(THU, "09:59", 8)];
  const all = [bar(TUE, "15:00", 2), bar(WED, "04:10", 11), bar(WED, "19:59", 6, 1), ...today];

  it("is nothing for what is held, and nothing for what is shorter than the candles shown", () => {
    const h = held(THU, "10:07", all);
    for (const k of ["m1", "m5", "h1", "d1"] as const) expect([k, priorMore(h, k, true)]).toEqual([k, null]);
    expect(priorMore(held(THU, "10:07", [], { step: 86400 }), "h1", true)).toBeNull();
  });

  it("is earlier days for a day and for minutes early in the morning, and daily candles for a week and a month", () => {
    const h = held(THU, "10:07", today);
    expect(priorMore(h, "d1", true)).toBe("days");
    expect(priorMore(h, "w1", true)).toBe("daily");
    expect(priorMore(h, "mo1", true)).toBe("daily");
    expect(priorMore(held(THU, "04:20", [bar(THU, "04:10", 7)]), "h1", true)).toBe("days");
  });

  it("is daily candles for a day where the source has no pre-market from 4 AM on, or trades day and night", () => {
    expect(priorMore(held(THU, "10:07", today), "d1", false)).toBe("daily");
    expect(priorMore(held(THU, "10:07", today, { round: true }), "d1", true)).toBe("daily");
  });

  it("is earlier days where only the regular hours of a day are known and more can be", () => {
    const h = held(THU, "10:07", today, { daily: [d(TUE, 3), d(WED, 6)] });
    expect(priorPeriod(h, "d1")).toEqual({ high: 6, low: 5, regular: true });
    expect([priorMore(h, "d1", true), priorMore(h, "d1", false)]).toEqual(["days", null]);
  });

  it("is not asked for newer candles: the chart reads those itself", () => {
    expect(priorMore(held(THU, "10:07", all, {}, { to: at(THU, "09:30") }), "m5", true)).toBeNull();
  });

  it("counts by trading days", () => {
    for (const [day, hm, is] of [[THU, "03:59", WED], [THU, "04:00", THU], ["2026-12-26", "12:00", THU], [MON, "03:59", THU], [MON, "04:00", MON]]) expect([day, hm, priorDay(held(day, hm, []))]).toEqual([day, hm, is]);
  });
});

describe("the chart's own menu", () => {
  const ends: (() => void)[] = [];
  afterEach(() => {
    ends.splice(0).forEach((f) => f());
    vi.restoreAllMocks();
    reset();
  });
  // Tuesday Dec 1 2026, 11:00 in New York.
  const T = "2026-12-01", W = "2026-12-02", M = "2026-11-30", F = "2026-11-27";
  const OPEN = Date.UTC(2026, 11, 1, 16, 0);
  const week = (up = 0): IBar[] => [bar(F, "12:00", 33 + up), bar(M, "05:00", 36 + up), bar(M, "15:00", 32 + up, 31), bar(T, "09:00", 34 + up), bar(T, "10:00", 35 + up, 33), bar(T, "10:50", 34 + up), bar(T, "10:55", 34.5 + up)];
  type Opts = NonNullable<Parameters<typeof chartView>[0]>;
  async function open(more: Partial<Opts> = {}, state: object = {}, symbol = "SPY") {
    fakeTimers();
    const calls = server({
      bars: (s, u) => ({ bars: s === "1d" ? [d(F, 33), d(M, 32.5)] : week(u.searchParams.get("symbol") === "QQQ" ? 2 : 0), src: "made-up", read_at_utc: new Date(chartClock.now()).toISOString() }),
      quote: () => ({ symbol, last: null, regular_last: null, age_s: 1, realtime: true, phase: "regular", src: "made-up quote" }),
    });
    const v = chartView({ schwab: { ...PROBED, ext: true }, state: { range: "5D", size: "5m", ext: true, ...state }, ...more } as Opts);
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    ends.push(() => v.dispose());
    await v.show(symbol);
    await vi.advanceTimersByTimeAsync(50);
    const btn = () => host.querySelector<HTMLButtonElement>(".cv-prior-menu > button")!;
    const row = (k: string) => host.querySelector<HTMLButtonElement>(`[data-prior="${k}"]`)!;
    const lines = () => [...host.querySelectorAll<HTMLElement>('.cv-mark[data-key^="prior-"] .cv-mark-words')].map((e) => e.textContent).sort();
    return { v, host, calls, btn, row, lines };
  }

  it("draws nothing until one is ticked, and asks the source for nothing more", async () => {
    const c = await open();
    expect(c.lines()).toEqual([]);
    const asked = barCalls(c.calls).length;
    c.btn().click();
    c.row("d1").click();
    c.row("h1").click();
    expect(c.lines()).toEqual(["Prior 1h high 35.00", "Prior 1h low 33.00", "Prior day high 36.00", "Prior day low 31.00"]);
    expect(c.row("d1").textContent).toContain("36.00 / 31.00");
    expect(c.row("off").closest<HTMLElement>(".cmenu-list")!.hidden).toBe(false);
    expect(barCalls(c.calls).length).toBe(asked);
    expect(chartNow().series[0].opts.autoscaleInfoProvider).toBeUndefined();
    c.row("off").click();
    expect(c.lines()).toEqual([]);
    expect(c.row("off").closest<HTMLElement>(".cmenu-list")!.hidden).toBe(true);
  });

  it("greys out what can't be known, with the reason in sight, and a ticked one can be taken off", async () => {
    const c = await open({}, { settings: { prior: { m1: true } } });
    c.btn().click();
    expect([c.row("w1").disabled, c.row("w1").textContent]).toEqual([false, "1 weekReads daily candles when picked"]);
    expect(c.lines()).toEqual([]);
    expect([c.row("m1").disabled, c.row("m1").textContent]).toEqual([false, "1mShorter than the candles shown"]);
    c.row("m1").click();
    expect(c.row("m1").disabled).toBe(true);
  });

  it("moves on by itself when a period ends, and follows the stock", async () => {
    const c = await open();
    c.btn().click();
    c.row("m5").click();
    expect(c.lines()).toEqual(["Prior 5m high 34.50", "Prior 5m low 33.50"]);
    c.row("m5").click();
    c.row("h1").click();
    pinClock(OPEN + 60 * 60_000);
    await vi.advanceTimersByTimeAsync(3_601_000);
    // 11:00 to 12:00 had no trade: the hour before it stands.
    expect(c.lines()).toEqual(["Prior 1h high 35.00", "Prior 1h low 33.00"]);
    pinClock(OPEN);
    await c.v.show("QQQ");
    await vi.advanceTimersByTimeAsync(50);
    expect(c.lines()).toEqual(["Prior 1h high 37.00", "Prior 1h low 33.00"]);
  });

  it("at the turn of a period shows the one just finished", async () => {
    pinClock(OPEN - 60_000);
    const c = await open();
    c.btn().click();
    c.row("h1").click();
    expect(c.lines()).toEqual(["Prior 1h high 34.00", "Prior 1h low 33.00"]);
    pinClock(OPEN + 500);
    await vi.advanceTimersByTimeAsync(60_500);
    expect(c.lines()).toEqual(["Prior 1h high 35.00", "Prior 1h low 33.00"]);
  });

  it("is kept in the chart's state where that is kept, and no Reset takes it", async () => {
    let state: ChartState | null = null;
    const c = await open({ onState: (s) => (state = s) });
    c.btn().click();
    c.row("d1").click();
    expect(state!.settings).toEqual({ prior: { d1: true } });
    expect(localStorage.getItem("chart.prior")).toBeNull();
    c.v.setOverrides({ display: { crosshair: false } });
    c.v.setOverrides(undefined);
    expect(state!.settings).toEqual({ prior: { d1: true } });
    expect(c.lines()).toEqual(["Prior day high 36.00", "Prior day low 31.00"]);
    c.row("d1").click();
    expect(state!.settings).toBeUndefined();
  });

  it("is kept on this device elsewhere, as in a tile, where it stands in the line under the chart", async () => {
    const c = await open({ tile: true });
    expect(c.btn().closest(".cv-foot")).not.toBeNull();
    c.btn().click();
    c.row("d1").click();
    expect(JSON.parse(localStorage.getItem("chart.prior")!)).toEqual(["d1"]);
    c.v.dispose();
    const again = await open({ tile: true });
    expect(again.lines()).toEqual(["Prior day high 36.00", "Prior day low 31.00"]);
  });

  it("stands behind the ⋯ where the chart is narrow, after the candle types", async () => {
    const c = await open();
    const look = c.host.querySelector(".cv-more")!;
    expect(look.contains(c.btn())).toBe(true);
    expect(look.querySelector(".cmenu")!.classList.contains("cv-prior-menu")).toBe(false);
    expect(c.btn().title).toContain("Previous Day High/Low");
  });

  it("where the source has no pre-market or after hours it says that only regular hours are in it", async () => {
    const c = await open({ schwab: { ...PROBED, ext: false } }, { ext: false, settings: { prior: { d1: true, h1: true } } });
    expect(c.lines()).toEqual(["Prior 1h high 35.00", "Prior 1h low 33.00", "Prior day high (regular hours) 32.00", "Prior day low (regular hours) 31.00"]);
  });

  /** A chart of one day's 5-minute candles left open: what each read answers, and which fail. */
  async function leftOpen(day: string, hm: string, prior: object, first: IBar[], quotes = true) {
    const now = (d: string, t: string) => pinClock((at(d, t) + 5 * 3600) * 1000);
    now(day, hm);
    fakeTimers();
    const s = { bars: first, fail: false, asked: 0 };
    server({
      bars: () => (s.asked++, s.fail ? { problem: "made-up failure" } : { bars: s.bars, src: "made-up", read_at_utc: new Date(chartClock.now()).toISOString() }),
      quote: () => !quotes ? { problem: "made-up failure" } : ({ symbol: "SPY", last: 34, regular_last: 34, trade_time: chartClock.now(), quote_time: chartClock.now(), age_s: 1, realtime: true, phase: "regular", src: "made-up quote" }),
    });
    const status = { ...PROBED, ext: true, offers: [["5m", "1 D"]], session: { day, trading: true, close: "16:00" } };
    const v = chartView({ schwab: status, state: { range: "1D", size: "5m", ext: true, settings: { prior } } } as Opts);
    document.body.append(v.menus, v.el);
    ends.push(() => v.dispose());
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const lines = () => [...document.querySelectorAll('.cv-mark[data-key^="prior-"] .cv-mark-words')].map((e) => e.textContent).sort();
    const says = (k: string) => (document.querySelector<HTMLButtonElement>(".cv-prior-menu > button")!.click(), document.querySelector(`[data-prior="${k}"]`)!.textContent);
    return { s, now, lines, says };
  }

  it("a day read only in part, then the next one: nothing is told of the first", async () => {
    const c = await leftOpen(M, "17:00", { d1: true }, [bar(M, "04:00", 36), bar(M, "15:55", 35)]);
    c.now(T, "10:00");
    c.s.bars = [bar(T, "04:00", 33), bar(T, "09:55", 34)];
    const asked = c.s.asked;
    await vi.advanceTimersByTimeAsync(61_000);
    expect(c.s.asked).toBeGreaterThan(asked);
    expect(c.lines()).toEqual([]);
    expect(c.says("d1")).toContain("start after that day");
  });

  it("a day read to its end, then the next one: it is told", async () => {
    const c = await leftOpen(M, "19:59", { d1: true }, [bar(M, "04:00", 36), bar(M, "15:55", 35)], false);
    c.now(T, "10:00");
    c.s.bars = [bar(T, "04:00", 33), bar(T, "09:55", 34)];
    await vi.advanceTimersByTimeAsync(61_000);
    expect(c.lines()).toEqual(["Prior day high 36.00", "Prior day low 34.00"]);
  });

  it("an hour without a read is not bridged by a quote", async () => {
    const c = await leftOpen(T, "10:00", { m5: true }, [bar(T, "09:50", 36), bar(T, "09:55", 35)]);
    expect(c.lines()).toEqual(["Prior 5m high 35.00", "Prior 5m low 34.00"]);
    c.s.fail = true;
    c.now(T, "11:02");
    await vi.advanceTimersByTimeAsync(310_000);
    expect(c.lines()).toEqual([]);
    expect(c.says("m5")).toContain("not read yet");
  });

  it("after 8 PM the last candles of the evening stand", async () => {
    const c = await leftOpen(T, "19:59", { m5: true }, [bar(T, "19:45", 36), bar(T, "19:50", 35)], false);
    c.s.fail = true;
    c.now(T, "22:00");
    await vi.advanceTimersByTimeAsync(310_000);
    expect(c.lines()).toEqual(["Prior 5m high 35.00", "Prior 5m low 34.00"]);
  });

  it("goes by the minutes a late source has reached, not by the clock", async () => {
    fakeTimers();
    server({ bars: () => ({ bars: ["10:35", "10:40", "10:45"].map((m, i) => bar(T, m, 31 + i)), src: "made-up", read_at_utc: new Date(chartClock.now()).toISOString() }) });
    localStorage.setItem("chart.source", '"ibkr"');
    const v = chartView({ schwab: { ...PROBED, signed_in: false }, state: { source: "ibkr", range: "1D", size: "5m", settings: { prior: { m5: true } } } } as Opts);
    document.body.append(v.menus, v.el);
    ends.push(() => v.dispose());
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    // 11:00 on the clock and 15 minutes late: the candle of 10:45 is only beginning.
    expect([...document.querySelectorAll('.cv-mark[data-key="prior-m5-high"] .cv-mark-words')].map((e) => e.textContent)).toEqual(["Prior 5m high 32.00"]);
  });

  it("one out of sight is said at the edge, the nearest alone, and a tap brings it in", async () => {
    const c = await busy(["d1", "w1", "mo1"]);
    await c.later(1);
    const edges = () => [...document.querySelectorAll(".cv-edge.level")].map((e) => e.textContent);
    const hidden = [...document.querySelectorAll<HTMLElement>('.cv-mark[data-key^="prior-"]')].filter((e) => e.hidden);
    expect(hidden.length).toBeGreaterThan(1);
    expect(edges().length).toBeGreaterThan(0);
    expect(edges().length).toBeLessThanOrEqual(2);
    expect(edges().every((w) => /^[↑↓] Prior (day|week|month) (high|low) \d+\.\d\d( · \d more)?$/.test(w ?? ""))).toBe(true);
    c.v.setMarks([]);
    document.querySelector<HTMLButtonElement>('[data-prior="off"]')!.click();
    expect(edges()).toEqual([]);
  });

  it("moves no order's label", async () => {
    const c = await open();
    c.v.setMarks([{ key: "s", price: 36.05, words: "Stop", kind: "exit", look: { line: "red", back: "black", text: "red" } }]);
    const stop = () => (c.host.querySelector('.cv-mark[data-key="s"] .cv-mark-label') as HTMLElement).style.marginTop;
    const was = stop();
    c.btn().click();
    c.row("d1").click();
    expect(c.lines().length).toBe(2);
    expect(stop()).toBe(was);
  });

  /** A 1-minute chart of one day whose stock trades each minute: the days before are not on it. */
  const OFFERS = [["1m", "1 D"], ["1m", "5 D"], ["5m", "5 D"], ["1d", "1 Y"]];
  async function busy(prior: object | null, more: { offers?: string[][]; state?: object } = {}) {
    pinClock(OPEN);
    fakeTimers();
    const s = { fail: "" };
    const reads: string[] = [];
    const calls = server({
      bars: (size, u) => {
        const [span, sym] = [u.searchParams.get("span"), u.searchParams.get("symbol")];
        const own = size === "1m" && span === "1 D";
        if (!own) reads.push(`${sym} ${size} ${span}${u.searchParams.get("ext") ? " ext" : ""}`);
        if (!own && s.fail) return { problem: s.fail };
        const up = sym === "QQQ" ? 10 : 0;
        const wall = chartClock.now() / 1000 - 5 * 3600;
        const days = [bar(F, "10:00", 30 + up), bar(M, "04:00", 36 + up), bar(M, "19:59", 32 + up, 31 + up), bar(T, "04:00", 33 + up), bar(T, "10:58", 34 + up), bar(T, "10:59", 34.5 + up), bar(T, "15:00", 38 + up), bar(W, "04:00", 35 + up), bar(W, "10:59", 35 + up)].filter((b) => b.time <= wall);
        const today = days.filter((b) => b.time >= at(wall < at(W, "04:00") ? T : W, "04:00"));
        const daily = [d("2026-09-30", 60), d("2026-10-01", 50 + up), d("2026-10-30", 41 + up), d("2026-11-02", 45 + up), d("2026-11-23", 39 + up), d(F, 30 + up), d(M, 32 + up)];
        return { bars: size === "1d" ? daily : own ? today : days, src: "made-up", read_at_utc: new Date(chartClock.now()).toISOString() };
      },
      quote: () => ({ problem: "made-up failure" }),
    });
    const status = { ...PROBED, ext: true, offers: more.offers ?? OFFERS, session: { day: T, trading: true, close: "16:00" } };
    if (prior) localStorage.setItem("chart.prior", JSON.stringify(prior));
    const v = chartView({ schwab: status, tile: true, state: { range: "1D", size: "1m", ext: true, ...more.state } } as Opts);
    document.body.append(v.menus, v.el);
    ends.push(() => v.dispose());
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const lines = () => [...document.querySelectorAll('.cv-mark[data-key^="prior-"] .cv-mark-words')].map((e) => e.textContent).sort();
    const row = (k: string) => document.querySelector<HTMLButtonElement>(`[data-prior="${k}"]`)!;
    const btn = () => document.querySelector<HTMLButtonElement>(".cv-prior-menu > button")!;
    const later = async (min: number) => {
      for (let i = 0; i < min; i++) {
        pinClock(chartClock.now() + 60_000);
        await vi.advanceTimersByTimeAsync(60_000);
      }
    };
    return { v, s, reads, calls, lines, row, btn, later };
  }
  const DAY = ["Prior day high 36.00", "Prior day low 31.00"];

  it("a chart opened with a day ticked reads the days before once, by itself, and stays as it is", async () => {
    const c = await busy(["d1"]);
    expect(c.lines()).toEqual(DAY);
    expect(c.reads).toEqual(["SPY 1m 5 D ext"]);
    expect(chartNow().series[0].data).toHaveLength(3);
    expect(document.querySelector('.cv-ranges [aria-pressed="true"]')?.textContent).toBe("1D");
    await c.later(12);
    expect(c.lines()).toEqual(DAY);
    expect(c.reads).toHaveLength(1);
  });

  it("a week and a month share one read of daily candles", async () => {
    const c = await busy(["w1", "mo1"]);
    expect(c.lines()).toEqual(["Prior month high 45.00", "Prior month low 29.00", "Prior week high 39.00", "Prior week low 29.00"]);
    expect(c.reads).toEqual(["SPY 1d 1 Y"]);
    await c.later(3);
    expect(c.reads).toHaveLength(1);
  });

  it("nothing is read for one that is not ticked; it can be picked, and then says that it reads", async () => {
    const c = await busy(null);
    c.btn().click();
    await c.later(2);
    expect(c.reads).toEqual([]);
    expect(["d1", "w1", "mo1"].map((k) => [c.row(k).disabled, c.row(k).textContent])).toEqual([[false, "1 dayReads earlier days when picked"], [false, "1 weekReads daily candles when picked"], [false, "1 monthReads daily candles when picked"]]);
    c.row("d1").click();
    expect(c.row("d1").textContent).toBe("1 dayReading…");
    expect(c.lines()).toEqual([]);
    await vi.advanceTimersByTimeAsync(50);
    expect(c.row("d1").textContent).toContain("36.00 / 31.00");
    expect(c.lines()).toEqual(DAY);
    c.row("d1").click();
    c.row("d1").click();
    await vi.advanceTimersByTimeAsync(50);
    expect(c.reads).toEqual(["SPY 1m 5 D ext"]);
  });

  it("a read that failed says so and why, and is made again no sooner than a minute later", async () => {
    const c = await busy(null);
    c.s.fail = "No bars: made-up failure";
    c.btn().click();
    c.row("d1").click();
    await vi.advanceTimersByTimeAsync(50);
    expect(c.row("d1").textContent).toContain("Not read: ");
    expect(c.row("d1").textContent).toContain("made-up failure");
    expect(c.lines()).toEqual([]);
    c.row("d1").click();
    c.row("d1").click();
    await vi.advanceTimersByTimeAsync(50_000);
    expect(c.reads).toHaveLength(1);
    c.s.fail = "";
    await c.later(2);
    expect(c.reads).toHaveLength(2);
    expect(c.lines()).toEqual(DAY);
  });

  it("another stock has its own read, and never the first one's lines", async () => {
    const c = await busy(["d1"]);
    await c.v.show("QQQ");
    await vi.advanceTimersByTimeAsync(50);
    expect(c.lines()).toEqual(["Prior day high 46.00", "Prior day low 41.00"]);
    expect(c.reads).toEqual(["SPY 1m 5 D ext", "QQQ 1m 5 D ext"]);
  });

  it("all hours count on a chart that shows regular hours alone", async () => {
    const c = await busy(["d1"], { state: { ext: false } });
    expect(c.lines()).toEqual(DAY);
    expect(c.reads).toEqual(["SPY 1m 5 D ext"]);
  });

  it("where the source has no such candles it stays grey, with the reason", async () => {
    const c = await busy(["w1"], { offers: [["1m", "1 D"]] });
    c.btn().click();
    expect(c.reads).toEqual([]);
    expect(c.row("w1").textContent).toContain("No daily candles held");
    expect([c.row("mo1").disabled, c.row("d1").disabled]).toEqual([true, true]);
  });

  it("IBKR has regular hours alone: a day, a week and a month come from one read of daily candles, and the line says so", async () => {
    localStorage.setItem("chart.source", '"ibkr"');
    const c = await busy(["d1", "mo1"], { state: { source: "ibkr" } });
    expect(c.reads).toEqual(["SPY 1d 1 Y"]);
    expect(c.lines()).toEqual(["Prior day high (regular hours) 32.00", "Prior day low (regular hours) 31.00", "Prior month high 45.00", "Prior month low 29.00"]);
  });

  it("a day slept through is read once on the next", async () => {
    const c = await busy(["d1"]);
    pinClock(OPEN + 24 * 3600_000);
    await c.later(5);
    expect(c.reads).toEqual(["SPY 1m 5 D ext", "SPY 1m 5 D ext"]);
    expect(c.lines()).toEqual(["Prior day high 38.00", "Prior day low 32.00"]);
  });

  // The made-up scale: a price of 40 is the top, and a dollar is 30 px. The candles have 300 px.
  const tags = async (high: number) => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      const tall = this.matches(".cv-over") ? 40 : 0;
      return { x: 0, y: 0, left: 0, right: tall ? 200 : 0, top: 0, bottom: tall, width: tall ? 200 : 0, height: tall, toJSON() {} } as DOMRect;
    });
    fakeTimers();
    server({ bars: () => ({ bars: [bar(T, "09:20", high, 35), bar(T, "09:25", high, 35), bar(T, "09:30", 36, 35), bar(T, "09:35", 36, 35)], src: "made-up", read_at_utc: new Date(chartClock.now()).toISOString() }) });
    const v = chartView({ schwab: { ...PROBED, ext: true }, state: { range: "1D", size: "5m", ext: true, settings: { display: { sessionMarkers: true } } } } as Opts);
    document.body.append(v.menus, v.el);
    ends.push(() => v.dispose());
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    return [...document.querySelectorAll<HTMLElement>(".cv-sess-tag")].map((e) => `${e.textContent} ${e.style.top}`);
  };
  it("PRE and REG stand under the words at the top left", async () => expect(await tags(36)).toEqual(["PRE 42px", "REG 42px"]));
  it("and at the foot of the candles where those reach up there", async () => expect(await tags(38.4)).toEqual(["PRE 280px", "REG 42px"]));
});
