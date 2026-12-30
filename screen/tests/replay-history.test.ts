import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { opensAt, priceDigits, stateAt, type ReplayBar, type ReplayDetail } from "../src/replay/engine";
import { replayPage } from "../src/pages/replay";

const chart = vi.hoisted(() => ({ data: vi.fn(), addSeries: vi.fn() }));
vi.mock("lightweight-charts", () => ({
  ColorType: { Solid: "solid" },
  CandlestickSeries: { candles: true },
  HistogramSeries: {},
  LineSeries: {},
  createSeriesMarkers: () => ({ setMarkers() {} }),
  createChart: () => ({
    remove() {},
    addSeries: (...args: any[]) => {
      chart.addSeries(...args);
      let shown: any[] = [];
      return {
        setData: (rows: any[]) => chart.data(args[0], (shown = rows)),
        update: (row: any) => chart.data(args[0], (shown = [...shown.filter((b) => b.time !== row.time), row])),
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
      setVisibleLogicalRange() {},
    }),
  }),
}));

const OPEN = Date.parse("2022-06-14T13:30:00Z");
const SECRET = "11987.75";
/** Six one-minute candles, 9:27 to 9:32 New York; those from 9:30 on hold a price nothing earlier has. */
const bars = (tick = 0.25): ReplayBar[] =>
  [-3, -2, -1, 0, 1, 2].map((m) => {
    const p = m < 0 ? 11500 + m * tick : Number(SECRET);
    return { time: new Date(OPEN + m * 60_000).toISOString(), open: p, high: p, low: p, close: p, volume: 5, ...(m === 0 ? { start_at: new Date(OPEN).toISOString() } : {}) };
  });
const detail = (over: Partial<ReplayDetail> = {}): ReplayDetail => ({
  id: 9,
  symbol: "NQ-FUT",
  title: "NQ June 14, 2022, 9:30 am",
  source: "Price history",
  trade_id: null,
  stream_safe: false,
  started_at: bars()[0].time,
  ended_at: new Date(OPEN + 180_000).toISOString(),
  grade: "",
  tags: [],
  bar_size: "1m",
  capture_mode: "snapshot",
  bars: bars(),
  ticks: [],
  executions: [],
  notes: [],
  drawings: [],
  news: [],
  ...over,
});
const LIST = {
  markets: [
    { id: "NQ", name: "Nasdaq 100 futures", first: "2022-06-13", last: "2022-06-15", sessions: ["2022-06-13", "2022-06-14", "2022-06-15"], rolls: [{ session: "2022-06-13", from: "NQM2", to: "NQU2" }] },
    { id: "ZN", name: "10-year note futures", first: "2022-06-13", last: "2022-06-14", sessions: ["2022-06-13", "2022-06-14"], rolls: [] },
  ],
  bar_sizes: ["1m", "5m", "1h", "1D"],
  refused: [],
};

let posts: { url: string; body: any }[];
let library: unknown;
let saved: ReplayDetail;
let refusal: string | null;
beforeEach(() => {
  posts = [];
  library = LIST;
  saved = detail();
  refusal = null;
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    if (init?.method === "POST") {
      posts.push({ url, body: JSON.parse(String(init.body)) });
      return refusal ? new Response(JSON.stringify({ error: refusal }), { status: 400 }) : Response.json({ id: 9, warnings: [] });
    }
    if (url === "/api/replays/history") return Response.json(library);
    if (url === "/api/replays/9") return Response.json(saved);
    return Response.json({
      replays: posts.length ? [{ ...saved, bars: undefined, bar_count: 6, tick_count: 0, execution_count: 0, note_count: 0, brokers: [] }] : [],
    });
  });
});
afterEach(() => {
  window.dispatchEvent(new Event("station:leave"));
  document.body.replaceChildren();
  sessionStorage.clear();
  history.replaceState(null, "", "/");
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

const by = <T extends HTMLElement>(label: string) => document.querySelector<T>(`[aria-label="${label}"]`)!;
const btn = (text: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === text)!;
const panel = () => document.querySelector(".rp-history")!;
const candles = () => chart.data.mock.calls.filter(([kind]) => kind.candles).map(([, rows]) => rows as ReplayBar[]);
const clock = () => [...document.querySelectorAll(".rp-work strong")].map((s) => s.textContent).join(" ");
async function open(search = "") {
  history.replaceState(null, "", "/replay" + search);
  replayPage(document.body);
  await vi.waitFor(() => expect(panel().lastElementChild!.childElementCount).toBeGreaterThan(0));
}
function set(label: string, value: string) {
  const el = by<HTMLInputElement>(label);
  el.value = value;
  el.dispatchEvent(new Event("change"));
}

describe("price history replays", () => {
  it("saves what is chosen and opens paused at the start with no later price drawn or listed", async () => {
    await open();
    expect(by<HTMLInputElement>("Start time, New York").value).toBe("09:30");
    set("Session date", "2022-06-14");
    expect(posts).toEqual([]);
    btn("Create Replay").click();
    btn("Create Replay").click();
    await vi.waitFor(() => expect(candles().length).toBeGreaterThan(0));
    expect(posts).toEqual([{ url: "/api/replays/history", body: { market: "NQ", session: "2022-06-14", start: "09:30", bar_size: "1m", stream_safe: false } }]);

    await vi.waitFor(() => expect(document.querySelector("aside")!.textContent).toContain("NQ June 14, 2022, 9:30 am"));
    for (const rows of candles()) expect(rows.map((b) => b.close)).toEqual([11499.25, 11499.5, 11499.75]);
    for (const [, rows] of chart.data.mock.calls) expect(rows.length).toBeLessThanOrEqual(3);
    expect(clock()).toContain("Jun 14, 9:30:00 AM NY");
    expect([...document.querySelectorAll(".rp-work .row")][0].children[1].textContent).toBe("1m");
    expect([...document.querySelectorAll(".rp-work .row")][0].children[2].textContent).toBe("Price history");
    expect(btn("Play")).toBeTruthy();
    for (const tab of ["Executions", "News", "Notes"]) {
      btn(tab).click();
      expect(document.body.innerHTML).not.toContain(SECRET);
    }

    btn("+1").click();
    expect(candles().at(-1)!.map((b) => b.close).at(-1)).toBe(Number(SECRET));
    expect(candles().at(-1)).toHaveLength(4);
  });

  it("opens at the start again from the list or a link, and Play at the end goes back there", async () => {
    history.replaceState(null, "", "/replay?id=9");
    replayPage(document.body);
    await vi.waitFor(() => expect(candles().length).toBeGreaterThan(0));
    expect(candles()[0]).toHaveLength(3);
    vi.useFakeTimers();
    const slider = by<HTMLInputElement>("Replay timeline");
    slider.value = slider.max;
    slider.oninput!(new Event("input"));
    expect(candles().at(-1)).toHaveLength(6);
    btn("Play").click();
    expect(candles().at(-1)).toHaveLength(3);
    await vi.advanceTimersByTimeAsync(1000);
    expect(candles().at(-1)).toHaveLength(4);
  });

  it("keeps back a candle that is still open at the start, even when it is the first", async () => {
    const day = (d: string, close: number, start_at?: string): ReplayBar => ({ time: `${d}T04:00:00.000Z`, open: close, high: close, low: close, close, volume: 1, ...(start_at ? { start_at } : {}) });
    const at = new Date(OPEN).toISOString();
    saved = detail({ bar_size: "1D", started_at: "2022-06-13T04:00:00.000Z", ended_at: "2022-06-15T04:00:00.000Z", bars: [day("2022-06-13", 1), day("2022-06-14", 2, at)] });
    history.replaceState(null, "", "/replay?id=9");
    replayPage(document.body);
    await vi.waitFor(() => expect(candles().length).toBeGreaterThan(0));
    for (const rows of candles()) expect(rows.map((b) => b.close)).toEqual([1]);
    expect(clock()).toContain("Jun 14, 9:30:00 AM NY");

    window.dispatchEvent(new Event("station:leave"));
    vi.clearAllMocks();
    saved = detail({ bar_size: "1D", started_at: "2022-06-14T04:00:00.000Z", ended_at: "2022-06-15T04:00:00.000Z", bars: [day("2022-06-14", 2, at)] });
    replayPage(document.body);
    await vi.waitFor(() => expect(candles().length).toBeGreaterThan(0));
    for (const rows of candles()) expect(rows).toEqual([]);
    btn("+1").click();
    expect(candles().at(-1)).toHaveLength(1);
  });

  it("shows the decimals a market trades in and leaves stock replays at two", async () => {
    const at = (p: number): ReplayDetail => detail({ bars: [{ ...bars()[0], open: 118, high: p, low: 118, close: 118 }] });
    expect(priceDigits(at(118.015625))).toBe(6);
    expect(priceDigits(at(1.04325))).toBe(5);
    expect(priceDigits(at(118.5))).toBe(2);
    expect(priceDigits({ ...at(118.015625), source: "chart" })).toBe(2);
    expect(opensAt(detail())).toBe(OPEN);
    expect(opensAt(detail({ bars: [bars()[0]] }))).toBeNull();

    const note = { id: 1, text: "Low", price: 118.015625, tag: "", bar_time: null, at_ms: OPEN - 60_000, kind: "level" } as any;
    saved = detail({ symbol: "ZN-FUT", bars: bars(1 / 64), notes: [note] });
    history.replaceState(null, "", "/replay?id=9");
    replayPage(document.body);
    await vi.waitFor(() => expect(document.body.textContent).toContain("118.015625"));
    expect(chart.addSeries.mock.calls[0][1]).toEqual({ priceFormat: { type: "price", precision: 6, minMove: 0.000001 } });

    window.dispatchEvent(new Event("station:leave"));
    vi.clearAllMocks();
    saved = detail({ source: "chart", bars: bars(1 / 64), notes: [note] });
    replayPage(document.body);
    await vi.waitFor(() => expect(document.body.textContent).toContain("118.02"));
    expect(chart.addSeries.mock.calls[0][1]).toEqual({});
  });

  it("restarts VWAP at the 18:00 New York open, and at 04:00 as before for a stock replay", () => {
    const flat = (time: string, p: number): ReplayBar => ({ time, open: p, high: p, low: p, close: p, volume: 100 });
    const at = (source: string, bars: ReplayBar[], bar_size = "1h") => {
      const ended_at = new Date(Date.parse(bars.at(-1)!.time) + 40 * 86400_000).toISOString();
      return stateAt(detail({ source, bars, bar_size, ended_at }), Date.parse(ended_at)).vwap;
    };
    // 16:00, 18:00, 23:00, 03:00, 04:00 and 09:00 New York, across one evening open, in summer and in winter.
    for (const [eve, day, utc] of [["2022-06-14", "2022-06-15", 4], ["2022-12-14", "2022-12-15", 5]] as const) {
      const hour = (d: string, ny: number) => new Date(Date.parse(`${d}T00:00:00Z`) + (ny + utc) * 3600_000).toISOString();
      const night = [flat(hour(eve, 16), 10), flat(hour(eve, 18), 20), flat(hour(eve, 23), 30), flat(hour(day, 3), 40), flat(hour(day, 4), 50), flat(hour(day, 9), 60)];
      expect(at("Price history", night)).toEqual([10, 20, 25, 30, 35, 40]);
      for (const source of ["chart", "schwab", ""]) expect(at(source, night)).toEqual([10, 15, 20, 25, 50, 55]);
    }
    // Friday's last hour and Sunday's open; then daily candles, each its own day.
    expect(at("Price history", [flat("2022-06-17T20:00:00Z", 10), flat("2022-06-19T22:00:00Z", 20)])).toEqual([10, 20]);
    expect(at("Price history", [flat("2022-06-14T04:00:00Z", 10), flat("2022-06-15T04:00:00Z", 20)], "1D")).toEqual([10, 20]);
  });

  it("fills the panel from a link and saves only on the button", async () => {
    await open("?history=ZN&session=2022-06-13&start=18:05&size=5m");
    expect(by<HTMLSelectElement>("Market").value).toBe("ZN");
    expect(by<HTMLInputElement>("Session date").value).toBe("2022-06-13");
    expect(by<HTMLInputElement>("Start time, New York").value).toBe("18:05");
    expect(by<HTMLSelectElement>("Candle size").value).toBe("5m");
    await new Promise((r) => setTimeout(r, 20));
    expect(posts).toEqual([]);
    expect(candles()).toEqual([]);
    btn("Create Replay").click();
    await vi.waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0].body).toMatchObject({ market: "ZN", session: "2022-06-13", start: "18:05", bar_size: "5m" });
  });

  it("names what a link asks for that is not there, and keeps the default", async () => {
    await open("?history=NQ&session=2024-09-03&start=17:30&size=1s");
    expect(panel().textContent).toContain("Not in the price history: session 2024-09-03, start 17:30, size 1s");
    expect(by<HTMLInputElement>("Session date").value).toBe("2022-06-15");
    expect(by<HTMLInputElement>("Start time, New York").value).toBe("09:30");
    expect(by<HTMLSelectElement>("Candle size").value).toBe("1m");
    expect(posts).toEqual([]);
  });

  it("says when the contract changes, and stops a day or time that did not trade", async () => {
    await open();
    expect(panel().textContent).not.toContain("contract changes");
    set("Session date", "2022-06-13");
    expect(panel().textContent).toContain("The contract changes in this session (NQM2 to NQU2)");
    expect(btn("Create Replay").disabled).toBe(false);
    set("Session date", "2022-06-11");
    expect(panel().textContent).toContain("No NQ session on that date.");
    expect(btn("Create Replay").disabled).toBe(true);
    set("Session date", "2022-06-14");
    set("Start time, New York", "17:15");
    expect(btn("Create Replay").disabled).toBe(true);
    set("Start time, New York", "");
    expect(btn("Create Replay").disabled).toBe(true);
    set("Start time, New York", "18:00");
    expect(btn("Create Replay").disabled).toBe(false);
  });

  it("says so in one line with no price history, and shows a refusal beside the button", async () => {
    library = { markets: [], bar_sizes: ["1m"], refused: [] };
    await open("?history=NQ");
    expect(panel().textContent).toContain("No price history found on this machine.");
    expect(btn("Create Replay")).toBeUndefined();

    window.dispatchEvent(new Event("station:leave"));
    library = LIST;
    refusal = "No recorded prices after that time";
    await open();
    btn("Create Replay").click();
    await vi.waitFor(() => expect(panel().textContent).toContain(refusal!));
    expect(btn("Create Replay").disabled).toBe(false);
    expect(candles()).toEqual([]);
  });
});
