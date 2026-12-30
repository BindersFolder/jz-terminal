import { describe, expect, it } from "vitest";
import {
  aggregate,
  bollinger,
  ema,
  heikinAshi,
  holdingIndex,
  macd,
  measure,
  measureWords,
  overlayOnBars,
  rangeIndex,
  rangeStart,
  rsi,
  sma,
  weekWords,
  covers,
  dayOf,
  DAY_SPANS,
  intraIndex,
  INTRA_SPANS,
  lagMinutes,
  mergeBars,
  minuteReadDue,
  nyParts,
  PLAN,
  probed,
  RANGES,
  readOf,
  refreshOf,
  schwabBarsDue,
  wallWords,
  type PBar,
} from "../src/chartdata";
import { indexOfDate } from "../src/drawings/model";

const B = (time: string, open: number, high: number, low: number, close: number, volume?: number): PBar => ({ time, open, high, low, close, ...(volume === undefined ? {} : { volume }) });

describe("week and month bars from the daily ones", () => {
  const days = [
    B("2026-11-23", 10, 12, 9, 11, 100),
    B("2026-11-24", 11, 13, 10, 12, 200),
    B("2026-11-25", 12, 12.5, 8, 9, 300),
    B("2026-11-27", 9, 10, 8.5, 9.5, 50),
    B("2026-11-30", 9.5, 11, 9, 10.5, 10),
  ];
  it("a week with a holiday: open of the first, high and low of all, close of the last, volume summed; the forming week is a bar", () => {
    expect(aggregate(days, "1W")).toEqual([B("2026-11-23", 10, 13, 8, 9.5, 650), B("2026-11-30", 9.5, 11, 9, 10.5, 10)]);
  });
  it("a week whose Monday is a holiday is dated by its first trading day; a week across New Year is one week", () => {
    const w = aggregate([B("2026-01-16", 1, 2, 1, 2), B("2026-01-20", 2, 3, 2, 3), B("2026-01-21", 3, 4, 1, 2)], "1W");
    expect(w.map((b) => b.time)).toEqual(["2026-01-16", "2026-01-20"]);
    expect(w[1]).toEqual(B("2026-01-20", 2, 4, 1, 2));
    expect(aggregate([B("2025-12-31", 1, 2, 1, 2, 5), B("2026-01-02", 2, 5, 2, 4, 6), B("2026-01-05", 4, 4, 3, 3, 1)], "1W")).toEqual([B("2025-12-31", 1, 5, 1, 4, 11), B("2026-01-05", 4, 4, 3, 3, 1)]);
  });
  it("a month that starts mid-week is its own bar from its first trading day", () => {
    const d = [B("2026-03-30", 5, 6, 4, 5.5, 1), B("2026-03-31", 5.5, 7, 5, 6, 2), B("2026-04-01", 6, 6.5, 3, 4, 3), B("2026-04-02", 4, 5, 3.5, 4.5, 4)];
    expect(aggregate(d, "1M")).toEqual([B("2026-03-30", 5, 7, 4, 6, 3), B("2026-04-01", 6, 6.5, 3, 4.5, 7)]);
    expect(aggregate(d, "1W")).toEqual([B("2026-03-30", 5, 7, 3, 4.5, 10)]);
  });
  it("day bars are the bars as read", () => {
    expect(aggregate(days, "1D")).toBe(days);
  });
  it("a day stands on the week that holds it, not the nearest week", () => {
    const w = aggregate(days, "1W");
    expect(indexOfDate(w, "2026-11-27")).toBe(1);
    expect(holdingIndex(w, "2026-11-27")).toBe(0);
    expect(holdingIndex(w, "2026-11-30")).toBe(1);
    expect(holdingIndex(w, "2026-12-09")).toBe(1);
    expect(holdingIndex(w, "2026-01-01")).toBe(0);
  });
  it("a bot's line on week bars takes each bar's last day's value", () => {
    const w = aggregate(days, "1W");
    const pts = [
      { time: "2026-11-23", value: 1 },
      { time: "2026-11-24", value: 2 },
      { time: "2026-11-27", value: 3 },
      { time: "2026-11-30", value: 4 },
    ];
    expect(overlayOnBars(pts, w)).toEqual([
      { time: "2026-11-23", value: 3 },
      { time: "2026-11-30", value: 4 },
    ]);
  });
});

describe("Heikin Ashi, by its usual rule", () => {
  it("close the mean of four, open the middle of the last one's, high and low taking them in", () => {
    const ha = heikinAshi([B("2026-11-02", 10, 12, 9, 11), B("2026-11-03", 11, 13, 10, 12)]);
    expect(ha).toEqual([
      { time: "2026-11-02", open: 10.5, high: 12, low: 9, close: 10.5 },
      { time: "2026-11-03", open: 10.5, high: 13, low: 10, close: 11.5 },
    ]);
  });
});

describe("the indicators, as crates/strategies/src/indicators.rs works them", () => {
  it("the average: a running sum over the last n closes", () => {
    expect(sma([1, 2, 3, 4], 3)).toEqual([null, null, 2, 3]);
    const s = sma([0.1, 0.2, 0.3, 0.4], 2);
    expect(s[2]).toBe((0.1 + 0.2 + 0.3 - 0.1) / 2);
    expect(sma([1, 2], 0)).toEqual([null, null]);
  });
  it("ema seeded with the simple average", () => {
    expect(ema([1, 2, 3, 5], 3)).toEqual([null, null, 2, 3.5]);
  });
  it("RSI with Wilder's smoothing, 100 with no loss", () => {
    const r = rsi([10, 12, 11, 8, 9], 2);
    expect(r[1]).toBeNull();
    expect(r[2]).toBeCloseTo(200 / 3, 12);
    expect(r[3]).toBeCloseTo(100 - 100 / (1 + 2 / 7), 12);
    expect(r[4]).toBeCloseTo(100 - 100 / (1 + 6 / 7), 12);
    expect(rsi([1, 2, 3], 2)[2]).toBe(100);
  });
  it("Bollinger bands: the average and two population deviations", () => {
    const b = bollinger([1, 2, 3], 3, 2);
    expect(b.mid[2]).toBe(2);
    expect(b.upper[2]).toBeCloseTo(2 + 2 * Math.sqrt(2 / 3), 12);
    expect(b.lower[2]).toBeCloseTo(2 - 2 * Math.sqrt(2 / 3), 12);
    expect(b.upper[1]).toBeNull();
  });
  it("MACD: fast less slow, the signal an ema of it, the bars between", () => {
    const m = macd([1, 2, 3, 5, 8], 2, 3, 2);
    expect(m.macd[1]).toBeNull();
    expect(m.macd[2]).toBeCloseTo(0.5, 12);
    expect(m.macd[3]).toBeCloseTo(2 / 3, 12);
    expect(m.macd[4]).toBeCloseTo(35 / 36, 12);
    expect(m.signal[2]).toBeNull();
    expect(m.signal[3]).toBeCloseTo(7 / 12, 12);
    expect(m.signal[4]).toBeCloseTo(91 / 108, 12);
    expect(m.hist[4]).toBeCloseTo(14 / 108, 12);
  });
});

describe("ranges and the ruler", () => {
  it("each range counts back from the last bar", () => {
    const last = "2026-11-27";
    expect(["1M", "3M", "6M", "YTD", "1Y"].map((r) => rangeStart(r as any, last))).toEqual(["2026-10-27", "2026-08-27", "2026-05-27", "2026-01-01", "2025-11-27"]);
    expect(rangeStart("1M", "2026-03-31")).toBe("2026-02-28");
  });
  it("the first bar shown: on or after the first day, or the week that holds it", () => {
    const d = ["2026-10-23", "2026-10-26", "2026-10-28", "2026-11-27"].map((t) => B(t, 1, 1, 1, 1));
    expect(rangeIndex(d, "1M", "1D")).toBe(2);
    expect(rangeIndex(aggregate(d, "1W"), "1M", "1W")).toBe(1);
  });
  it("YTD on week and month bars starts at the first bar wholly in the year", () => {
    const d = ["2025-12-22", "2025-12-29", "2025-12-31", "2026-01-02", "2026-01-05", "2026-02-02", "2026-11-27"].map((t) => B(t, 1, 1, 1, 1));
    const w = aggregate(d, "1W");
    expect(w[rangeIndex(w, "YTD", "1W")].time).toBe("2026-01-05");
    const m = aggregate(d, "1M");
    expect(m[rangeIndex(m, "YTD", "1M")].time).toBe("2026-01-02");
    expect(d[rangeIndex(d, "YTD", "1D")].time).toBe("2026-01-02");
  });
  it("a week's bar is named by its week", () => {
    expect(weekWords("2026-11-24", "2026")).toBe("week of Nov 23");
    expect(weekWords("2026-11-23")).toBe("week of Nov 23");
    expect(weekWords("2026-01-02", "2026")).toBe("week of Dec 29, 2025");
  });
  it("the ruler: change, percent, bars and days", () => {
    const m = measure({ index: 2, time: "2026-11-02", price: 30 }, { index: 7, time: "2026-11-09", price: 33 });
    expect(m).toEqual({ change: 3, pct: 10, bars: 5, days: 7 });
    expect(measureWords(m)).toBe("▲ 3.00 (10.00%) · 5 bars · 7 days");
    expect(measureWords(measure({ index: 3, time: "2026-11-03", price: 20 }, { index: 2, time: "2026-11-02", price: 19 }))).toBe("▼ 1.00 (5.00%) · 1 bar · 1 day");
  });
});

describe("which read a pick needs", () => {
  it("every read a range or the minute can make is a pair the paper Gateway answered", () => {
    for (const r of RANGES) {
      expect(PLAN[r].sizes).toContain(PLAN[r].open);
      for (const s of PLAN[r].sizes) {
        const w = readOf(r, s);
        expect(probed(w.size, w.span), `${r} ${s}`).toBe(true);
        if (w.size !== "1d") expect(probed(refreshOf(s as any).size, refreshOf(s as any).span)).toBe(true);
      }
    }
    expect(readOf("6M", "1D")).toEqual({ size: "1d", span: "1 Y" });
    expect(readOf("YTD", "1W")).toEqual({ size: "1d", span: "1 Y" });
    expect(readOf("5Y", "1M")).toEqual({ size: "1d", span: "5 Y" });
    expect(readOf("1M", "15m")).toEqual({ size: "15m", span: "1 M" });
    expect(refreshOf("1m")).toEqual({ size: "1m", span: "1 D" });
    expect(refreshOf("10m")).toEqual({ size: "10m", span: "5 D" });
    expect(refreshOf("4h")).toEqual({ size: "4h", span: "1 M" });
    expect(probed("1d", "365 D")).toBe(false);
    expect(probed("4h", "5 D")).toBe(false);
  });
  it("what is held covers a shorter span of the same kind", () => {
    expect(covers("5 Y", "1 Y", DAY_SPANS)).toBe(true);
    expect(covers("1 Y", "5 Y", DAY_SPANS)).toBe(false);
    expect(covers("5 D", "1 D", INTRA_SPANS)).toBe(true);
    expect(covers("1 D", "5 D", INTRA_SPANS)).toBe(false);
    expect(covers(undefined, "1 D", INTRA_SPANS)).toBe(false);
  });
  it("the minute's bars replace the held ones from their first on", () => {
    const b = (time: number, close: number) => ({ time, close });
    expect(mergeBars([b(1, 1), b(2, 2), b(3, 3)], [b(3, 9), b(4, 4)])).toEqual([b(1, 1), b(2, 2), b(3, 9), b(4, 4)]);
    expect(mergeBars([b(1, 1)], [])).toEqual([b(1, 1)]);
  });
});

describe("bars inside the day", () => {
  const wall = (s: string) => Date.parse(s + "Z") / 1000;
  it("their time is New York's wall clock, shown as it is", () => {
    expect(wallWords(wall("2026-11-30T10:52:00"))).toBe("2026-11-30 10:52");
  });
  it("1D the last session, 5D the last five, 1M by the month", () => {
    const days = ["2026-11-20", "2026-11-23", "2026-11-24", "2026-11-25", "2026-11-27", "2026-11-30"];
    const bars = days.flatMap((d) => [wall(`${d}T09:30:00`), wall(`${d}T15:30:00`)]).map((time) => ({ time }));
    expect(intraIndex(bars, "1D")).toBe(10);
    expect(intraIndex(bars, "5D")).toBe(2);
    expect(intraIndex(bars, "1M")).toBe(0);
    expect(intraIndex(bars.slice(0, 2), "5D")).toBe(0);
  });
  it("the chart's day starts at 4:00 am, so the overnight session is one day", () => {
    expect(dayOf(wall("2026-12-06T21:00:00"))).toBe("2026-12-06");
    expect(dayOf(wall("2026-12-07T00:30:00"))).toBe("2026-12-06");
    expect(dayOf(wall("2026-12-07T03:59:00"))).toBe("2026-12-06");
    expect(dayOf(wall("2026-12-07T04:00:00"))).toBe("2026-12-07");
    const bars = ["2026-12-04T10:00:00", "2026-12-06T21:00:00", "2026-12-07T01:00:00", "2026-12-07T05:00:00", "2026-12-07T10:00:00"].map((t) => ({ time: wall(t) }));
    expect(intraIndex(bars, "1D")).toBe(3);
    expect(intraIndex(bars, "5D")).toBe(0);
  });
  it("how late the newest bar is, from the read's own time", () => {
    const last = Date.parse("2026-11-30T15:52:00Z") / 1000;
    expect(lagMinutes(last, 60, Date.parse("2026-11-30T16:08:00Z") / 1000)).toBe(15);
    expect(lagMinutes(last, 60, Date.parse("2026-11-30T15:53:20Z") / 1000)).toBe(null);
  });
  it("the minute's read only while New York is open and the quiet window is over", () => {
    const s = { day: "2026-11-30", trading: true, close: "16:00" };
    expect(nyParts(new Date("2026-11-30T16:08:00Z"))).toEqual({ date: "2026-11-30", hm: "11:08", dow: 1 });
    expect(minuteReadDue(new Date("2026-11-30T14:34:00Z"), s)).toBe(false);
    expect(minuteReadDue(new Date("2026-11-30T14:35:00Z"), s)).toBe(true);
    expect(minuteReadDue(new Date("2026-11-30T20:59:00Z"), s)).toBe(true);
    expect(minuteReadDue(new Date("2026-11-30T21:00:00Z"), s)).toBe(false);
    expect(minuteReadDue(new Date("2026-11-26T16:00:00Z"), { day: "2026-11-26", trading: false, close: "16:00" })).toBe(false);
    expect(minuteReadDue(new Date("2026-11-27T18:30:00Z"), { day: "2026-11-27", trading: true, close: "13:00" })).toBe(false);
    expect(minuteReadDue(new Date("2026-12-01T16:00:00Z"), s)).toBe(true);
    expect(minuteReadDue(new Date("2026-11-28T16:00:00Z"), s)).toBe(false);
    expect(minuteReadDue(new Date("2026-07-13T13:35:00Z"))).toBe(true);
    expect(minuteReadDue(new Date("2026-07-13T13:34:00Z"))).toBe(false);
  });
});

describe("the chart tick's bar refresh by phase", () => {
  it("overnight bars refresh with EXT and not without", () => {
    expect(schwabBarsDue("night", true)).toBe(true);
    expect(schwabBarsDue("night", false)).toBe(false);
    for (const p of ["pre", "post"]) {
      expect(schwabBarsDue(p, true)).toBe(true);
      expect(schwabBarsDue(p, false)).toBe(false);
    }
    expect(schwabBarsDue("regular", false)).toBe(true);
    expect(schwabBarsDue("closed", true)).toBe(false);
  });
});

it("measures intraday wall minutes and uses days across dates", () => {
  const start = { time: "2026-12-16T09:30", index: 1, price: 30 };
  for (const [time, minutes, words] of [
    ["2026-12-16T09:45", 15, "15 min"],
    ["2026-12-16T10:30", 60, "1h"],
    ["2026-12-16T11:35", 125, "2h 05m"],
    ["2026-12-17T09:30", 1440, "1 day"],
  ] as const) {
    const m = measure({ ...start, time, index: 5 }, start);
    expect(m.minutes).toBe(minutes);
    expect(measureWords(m)).toContain(`4 bars · ${words}`);
  }
});
