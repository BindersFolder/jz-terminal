import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, SAFE, chartNow, bars, days, fakeTimers, mount, reset, server, session } from "./schwabstub";
import { chartView, IND_COLOR, type ChartState } from "../src/chart";
import { ema } from "../src/chartdata";
import { chartParams, chartStateOf } from "../src/windows";
import { sizeOn } from "./chartpick";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

afterEach(() => {
  vi.restoreAllMocks();
  reset();
});

type Opts = NonNullable<Parameters<typeof chartView>[0]>;
type Src = ChartState["source"];

const offers: [string, string][] = [["1m", "1 D"], ["5m", "1 D"], ["15m", "1 D"], ["30m", "1 D"], ["5m", "5 D"], ["15m", "5 D"], ["30m", "5 D"], ["1d", "1 Y"], ["1d", "5 Y"]];
const alpacaOffers: [string, string][] = [["1m", "1 D"], ["1m", "5 D"], ["5m", "1 D"], ["5m", "5 D"], ["15m", "5 D"], ["1d", "1 Y"], ["1d", "5 Y"]];
/** What each source is asked for when a chart opens: the largest of its sizes that makes an hour, over five days so averages have enough candles. */
const FIRST: Record<Src, string> = { ibkr: "30m/5 D", schwab: "10m/5 D", webull: "30m/5 D", moomoo: "30m/5 D", alpaca: "5m/5 D" };
const broker = { usable: true, offers, words: "", src: "made-up" };
const OUT = { ...SAFE, signed_in: false };
const SETUP: Record<Src, Opts> = {
  ibkr: { schwab: OUT },
  schwab: { schwab: { ...PROBED, offers: [...PROBED.offers, ["10m", "5 D"]] } },
  webull: { schwab: OUT, webull: broker },
  moomoo: { schwab: OUT, moomoo: broker },
  alpaca: { schwab: OUT, alpaca: { ...broker, offers: alpacaOffers, configured: true, feed: "sip", stream_connected: false } },
};
const SOURCES = Object.keys(SETUP) as Src[];

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};

async function open(source: Src, state?: object, symbol = "SPY") {
  localStorage.setItem("chart.source", JSON.stringify(source));
  const v = chartView({ ...SETUP[source], ...(state ? { state: state as Opts["state"] } : {}) });
  const host = document.createElement("div");
  host.append(v.menus, v.el);
  document.body.append(host);
  await v.show(symbol);
  await settle();
  expect(v.source()).toBe(source);
  return { v, host };
}

const reads = (calls: string[]) =>
  bars(calls).map((c) => {
    const q = new URL(c.split(" ")[1], "http://x").searchParams;
    return `${q.get("symbol")} ${q.get("size")}/${q.get("span")}`;
  });
const button = (host: Element, at: string, text: string) => [...host.querySelectorAll<HTMLButtonElement>(`${at} button`)].find((b) => b.textContent === text)!;
const range = (host: Element) => button(host, ".cv-ranges", "1D").parentElement!.querySelector("[aria-pressed=true]")?.textContent;
const quick = (host: Element, tf: string) => [...host.querySelectorAll<HTMLButtonElement>("button[aria-pressed]")].find((b) => b.textContent === tf && !b.closest(".cv-ranges"))!;
const press = async (b: HTMLButtonElement) => {
  b.click();
  await settle();
};
const typed = (host: Element) => host.querySelector("input.cv-tf-in") as HTMLInputElement;
const type = async (host: Element, tf: string) => {
  typed(host).value = tf;
  typed(host).dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  await settle();
};

const at = (h: number, m = 0) => Date.UTC(2026, 11, 1, h, m) / 1000;
/** Half-hours with prices of their own: the k-th opens at 10+k, up 0.9, down 0.5, closes up 0.4, 100 x (k+1) shares. */
function halves(from: number, n: number) {
  return Array.from({ length: n }, (_, k) => ({ time: from + k * 1800, utc: from + k * 1800 + 5 * 3600, open: 10 + k, high: 10.9 + k, low: 9.5 + k, close: 10.4 + k, volume: 100 * (k + 1) }));
}
const answer = (b: unknown[]) => ({ bars: b, src: "made-up", read_at_utc: "2026-12-01T16:00:00Z" });
const candles = () => chartNow().series.find((s: any) => s.kind === "candles").data.map((b: any) => [b.time, b.open, b.high, b.low, +b.close.toFixed(2)]);
const volumes = () => chartNow().series.find((s: any) => s.opts.priceScaleId === "vol").data.map((b: any) => [b.time, b.value]);

describe("what a chart opens on", () => {
  for (const source of SOURCES)
    it(`${source}: one day of 1-hour bars, in one read`, async () => {
      const calls = server();
      const { v, host } = await open(source);
      expect(reads(calls)).toEqual([`SPY ${FIRST[source]}`]);
      expect(v.state()).toMatchObject({ source, range: "1D", size: "1h" });
      expect(range(host)).toBe("1D");
      expect(sizeOn(host)).toBe("1h");
      expect(quick(host, "1h").getAttribute("aria-pressed")).toBe("true");
      v.dispose();
    });

  it("the last view an older version left on this device is not used, and none is left", async () => {
    const keys = ["chart.view", "chart.view.schwab", "chart.view.webull", "chart.view.moomoo", "chart.view.alpaca"];
    const old = JSON.stringify({ range: "5D", size: "5m" });
    for (const source of SOURCES) {
      for (const k of keys) localStorage.setItem(k, old);
      server();
      const { v, host } = await open(source);
      expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
      await press(button(host, ".cv-ranges", "1Y"));
      expect(v.state().range).toBe("1Y");
      expect(keys.map((k) => localStorage.getItem(k))).toEqual(keys.map(() => old));
      v.dispose();
    }
  });

  it("a store this device refuses changes nothing", async () => {
    const calls = server();
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("refused");
    });
    const v = chartView(SETUP.ibkr);
    document.body.append(v.el);
    await v.show("SPY");
    await settle();
    expect(reads(calls)).toEqual(["SPY 30m/5 D"]);
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    v.dispose();
  });

  it("a view given to it wins; one that is no view at all does not", async () => {
    for (const source of SOURCES) {
      let calls = server();
      const own = await open(source, { range: "5D", size: "5m" });
      expect(reads(calls)).toEqual(["SPY 5m/5 D"]);
      expect(own.v.state()).toMatchObject({ range: "5D", size: "5m" });
      own.v.dispose();
      calls = server();
      const bad = await open(source, { range: "5D", size: "1M" });
      expect(bad.v.state()).toMatchObject({ range: "1D", size: "1h" });
      bad.v.dispose();
    }
  });
});

describe("hour bars where the source has none", () => {
  it("the 1h button on Webull keeps the day and draws hours made from half-hours", async () => {
    const calls = server({ bars: (s) => (s === "30m" ? answer(halves(at(9, 30), 5)) : undefined) });
    const { v, host } = await open("webull", { range: "1D", size: "5m" });
    calls.length = 0;
    await press(quick(host, "1h"));
    expect(reads(calls)).toEqual(["SPY 30m/5 D"]);
    expect(range(host)).toBe("1D");
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    expect(candles()).toEqual([
      [at(9), 10, 10.9, 9.5, 10.4],
      [at(10), 11, 12.9, 10.5, 12.4],
      [at(11), 13, 14.9, 12.5, 14.4],
    ]);
    expect(volumes()).toEqual([[at(9), 100], [at(10), 500], [at(11), 900]]);
    v.dispose();
  });

  it("with extended hours: the hour before the open is made the same way", async () => {
    localStorage.setItem("chart.ext", "true");
    server({ bars: (s) => (s === "30m" ? answer(halves(at(8), 6)) : undefined) });
    const { v } = await open("webull");
    expect(v.state()).toMatchObject({ range: "1D", size: "1h", ext: true });
    expect(candles()).toEqual([
      [at(8), 10, 11.9, 9.5, 11.4],
      [at(9), 12, 13.9, 11.5, 13.4],
      [at(10), 14, 15.9, 13.5, 15.4],
    ]);
    expect(volumes().map((x: number[]) => x[1])).toEqual([300, 700, 1100]);
    v.dispose();
  });

  for (const source of SOURCES.filter((s) => s !== "ibkr"))
    it(`${source}: the 4h button and a typed 2h or 3h are made too, each said as itself`, async () => {
      server();
      const { v, host } = await open(source);
      for (const tf of ["2h", "3h", "4h"]) {
        await (tf === "4h" ? press(quick(host, tf)) : type(host, tf));
        expect(v.state()).toMatchObject({ range: "1D", size: tf });
        expect(sizeOn(host)).toBe(`${tf}`);
        const t = candles().map((c: number[]) => c[0]);
        expect(t.length).toBeGreaterThan(0);
        expect(t.every((x: number) => x % (Number(tf[0]) * 3600) === 0)).toBe(true);
      }
      v.dispose();
    });

  it("a 1h that cannot be read puts back the chart and its label", async () => {
    server({ bars: (s) => (s === "30m" ? { problem: "made-up refusal" } : undefined) });
    const { v, host } = await open("webull", { range: "1D", size: "5m" });
    await press(quick(host, "1h"));
    expect(v.state()).toMatchObject({ range: "1D", size: "5m" });
    expect(sizeOn(host)).toBe("5m");
    expect(host.textContent).toContain("Not read: made-up refusal");
    v.dispose();
  });

  for (const [base, step] of [["10m", 10], ["30m", 30]] as const)
    it(`a live price moves the hour it is in, made from ${base} bars; a new candle only at the next hour`, async () => {
      fakeTimers();
      const utc = (h: number, m: number) => Date.UTC(2026, 11, 1, h + 5, m);
      let trade = utc(10, 8);
      let last = 600.5;
      server({
        bars: (s) => (s === base ? answer(session(40, step * 60)) : undefined),
        quote: () => ({ symbol: "SPY", last, trade_time: trade, quote_time: trade, realtime: true, phase: "regular", src: "made-up" }),
      });
      const { v } = mount({ ...PROBED, offers: [[base, "1 D"], ["1d", "1 Y"]] }, { range: "1D", size: "1h" });
      await v.show("SPY");
      await vi.advanceTimersByTimeAsync(50);
      const main = () => chartNow().series[0];
      const say = async (h: number, m: number, px: number) => {
        trade = utc(h, m);
        last = px;
        await vi.advanceTimersByTimeAsync(1000);
        const drawn = main().data.map((b: any) => ({ ...b }));
        const moved = main().updates.at(-1);
        if (moved && moved.time === drawn.at(-1).time) drawn[drawn.length - 1] = { ...moved };
        return [drawn.length, drawn.at(-1).time, drawn.at(-1).high, drawn.at(-1).low, drawn.at(-1).close];
      };
      expect(main().data.map((b: any) => b.time)).toEqual([at(9), at(10)]);
      expect(await say(10, 9, 602)).toEqual([2, at(10), 602, 599, 602]);
      main().updates.length = 0;
      expect(await say(10, 35, 598)).toEqual([2, at(10), 602, 598, 598]);
      main().updates.length = 0;
      expect(await say(11, 2, 603)).toEqual([3, at(11), 603, 603, 603]);
      v.dispose();
    });

  it("averages are worked out from the hours drawn, never the ones read for the smaller bars; VWAP is the hour's last", async () => {
    localStorage.setItem("chart.ext", "true");
    localStorage.setItem("chart.ind", JSON.stringify(["volume", "ema9", "vwap"]));
    const line = (k: "ema9" | "vwap") => chartNow().series.find((s: any) => s.kind === "line" && s.opts.color === IND_COLOR[k]).data.map((b: any) => b.value);
    const all = halves(at(4), 24).map((b, k) => ({ ...b, vwap: 50 + k }));
    for (const half of [all, all.filter((_, k) => k % 2 === 0)]) {
      server({ bars: (s) => (s === "30m" ? { ...answer(half), indicators: { ema9: half.map(() => 999) } } : undefined) });
      const { v } = await open("webull");
      const closes = candles().map((c: number[]) => c[4]);
      expect(closes.length).toBe(12);
      const own = ema(closes, 9).filter((x): x is number => x !== null);
      expect(line("ema9").map((x: number) => +x.toFixed(6))).toEqual(own.map((x) => +x.toFixed(6)));
      expect(line("vwap")).toEqual(half.length === 24 ? Array.from({ length: 12 }, (_, h) => 51 + 2 * h) : Array.from({ length: 12 }, (_, h) => 50 + 2 * h));
      v.dispose();
    }
  });

  it("one step down from 1h is 30m, and one step up again is 1h", async () => {
    server();
    const { v } = await open("webull");
    v.stepTimeframe!(-1);
    await settle();
    expect(v.state()).toMatchObject({ range: "1D", size: "30m" });
    v.stepTimeframe!(1);
    await settle();
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    v.dispose();
  });
});

describe("the pick stays", () => {
  it("another symbol opens on the pick, hours included", async () => {
    for (const source of SOURCES.filter((s) => s !== "schwab")) {
      const calls = server();
      const { v, host } = await open(source);
      await press(button(host, ".cv-ranges", "5D"));
      await press(quick(host, "5m"));
      expect(v.state()).toMatchObject({ range: "5D", size: "5m" });
      calls.length = 0;
      await v.show("QQQ");
      await settle();
      expect(reads(calls)).toEqual(["QQQ 5m/5 D"]);
      await press(quick(host, "1h"));
      calls.length = 0;
      await v.show("NVDA");
      await settle();
      expect(reads(calls)).toEqual([`NVDA ${source === "ibkr" ? "1h" : source === "alpaca" ? "15m" : "30m"}/5 D`]);
      expect(v.state()).toMatchObject({ range: "5D", size: "1h" });
      v.dispose();
    }
  });

  it("a typed length (90m) stays over the view as before", async () => {
    server();
    const { v, host } = await open("webull");
    await type(host, "90m");
    expect(sizeOn(host)).toBe("90m");
    await v.show("QQQ");
    await settle();
    expect(sizeOn(host)).toBe("90m");
    expect(typed(host).value).toBe("90m");
    v.dispose();
  });

  it("through the address of a window: a reload or a pop-out opens on the same bars", async () => {
    for (const source of SOURCES) {
      server();
      const one = await open(source);
      const kept = chartStateOf(new URLSearchParams(Object.entries(chartParams(one.v.state())).filter((e): e is [string, string] => e[1] !== null)));
      expect(kept).toMatchObject({ range: "1D", size: "1h" });
      one.v.dispose();
      const calls = server();
      const two = await open(source, kept);
      expect(reads(calls)).toEqual([`SPY ${FIRST[source]}`]);
      expect(two.v.state()).toMatchObject({ range: "1D", size: "1h" });
      two.v.dispose();
    }
  });
});

describe("no bars for the day", () => {
  const FALL: Record<Src, string[]> = {
    ibkr: ["SPY 30m/5 D", "SPY 1m/1 D", "SPY 1d/1 Y"],
    schwab: ["SPY 10m/5 D", "SPY 1d/1 Y"],
    webull: ["SPY 30m/5 D", "SPY 1d/1 Y"],
    moomoo: ["SPY 30m/5 D", "SPY 1d/1 Y"],
    alpaca: ["SPY 5m/5 D", "SPY 1d/1 Y"],
  };
  for (const source of SOURCES)
    it(`${source}: a year of day bars is shown, and the next symbol opens on 1-hour bars again`, async () => {
      let empty = true;
      const calls = server({ bars: (s) => (s === "1d" ? answer(days(40)) : answer(empty ? [] : session(120, 600))) });
      const { v, host } = await open(source);
      expect(reads(calls)).toEqual(FALL[source]);
      expect(range(host)).toBe("1Y");
      expect(sizeOn(host)).toBe("1D");
      expect(candles().length).toBeGreaterThanOrEqual(40);
      empty = false;
      calls.length = 0;
      await v.show("QQQ");
      await settle();
      expect(reads(calls)).toEqual([`QQQ ${FIRST[source]}`]);
      expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
      v.dispose();
    });

  it("nothing at all to read still says so, and a day view the person chose is not swapped", async () => {
    let calls = server({ bars: () => answer([]) });
    const none = await open("webull");
    expect(reads(calls)).toEqual(["SPY 30m/5 D", "SPY 1d/1 Y"]);
    expect(none.host.textContent).toContain("Webull's bars could not be read");
    none.v.dispose();
    calls = server({ bars: () => answer([]) });
    const own = await open("webull", { range: "5D", size: "5m" });
    expect(reads(calls)).toEqual(["SPY 5m/5 D"]);
    own.v.dispose();
  });
});
