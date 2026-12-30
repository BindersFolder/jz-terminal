import { afterEach, describe, expect, it, vi } from "vitest";
import { barEndMs, buildTimeline, chartBars, stateAt, visibleDrawings, type ReplayDetail, type ReplayExecution } from "../src/replay/engine";
import { nyWall } from "../src/chartdata";
import { captureControls } from "../src/replay/capture";
import { leftOrders } from "../src/leftorder";
import { isReplayInitialSafe, mountSafeSlots, replayCancelRefusal } from "../src/replay/shell";
import { moomooBox } from "../src/moomoo";
import { orderNotice, orderNotices, SIGNED_IN } from "../src/orderreq";
import { replayPage } from "../src/pages/replay";

const chart = vi.hoisted(() => ({ markers: vi.fn(), remove: vi.fn(), data: vi.fn(), addSeries: vi.fn() }));
vi.mock("lightweight-charts", () => ({
  ColorType: { Solid: "solid" },
  CandlestickSeries: {},
  HistogramSeries: {},
  LineSeries: {},
  createSeriesMarkers: () => ({ setMarkers: chart.markers }),
  createChart: () => ({
    remove: chart.remove,
    addSeries: (...args: any[]) => {
      chart.addSeries(...args);
      return {
        setData: chart.data,
        update() {},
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
const start = Date.parse("2026-12-04T15:00:00Z");
const iso = (offset: number) => new Date(start + offset).toISOString();
const raw = { utc: start / 1000, time: start / 1000 - 18000, open: 10, low: 9, high: 14, close: 12, volume: 100 };
const buy: ReplayExecution = {
  at: iso(0),
  broker: "Webull",
  mode: "PAPER",
  account: "…4321",
  symbol: "SPY",
  side: "BUY",
  qty: 3,
  filled_qty: 2,
  price: 10,
  limit_price: 11,
  commission: 0.2,
  order_type: "limit",
  state: "FILLED",
  session: "regular",
  strategy: null,
  src: "row",
};
function sample(): ReplayDetail {
  return {
    id: 7,
    symbol: "SPY",
    title: "Breakout",
    source: "chart",
    trade_id: 4,
    stream_safe: false,
    started_at: iso(0),
    ended_at: iso(120000),
    grade: "",
    tags: [],
    bar_size: "1m",
    capture_mode: "snapshot",
    bars: [...chartBars([raw]), { time: iso(60000), open: 12, low: 12, high: 18, close: 15, volume: 50 }],
    ticks: [],
    executions: [buy, { ...buy, at: iso(120000), broker: "Alpaca", side: "SELL", price: 14, filled_qty: 1 }],
    notes: [{ id: 1, text: "Review", price: 13, tag: "idea", bar_time: iso(120000), at_ms: start + 120000, kind: "level" }],
    drawings: [],
    news: [],
  };
}
const click = (text: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === text)!.click();
afterEach(() => {
  window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: false }));
  window.dispatchEvent(new Event("station:leave"));
  document.body.replaceChildren();
  sessionStorage.clear();
  history.replaceState(null, "", "/");
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("setup replay", () => {
  it("steps snapshots only after bar close without leaking future OHLCV or unfilled quantities", () => {
    const r = sample();
    expect(buildTimeline(r.bars, [], r.bar_size, start + 120000)).toEqual([start + 60000, start + 120000]);
    expect(stateAt(r, start).visibleBars).toEqual([]);
    expect(stateAt(r, start + 59999).visibleBars).toEqual([]);
    const a = stateAt(r, start + 60000);
    expect(a.visibleBars).toHaveLength(1);
    expect(a.visibleExecutions).toEqual([buy]);
    expect(a.visibleNotes).toHaveLength(0);
    expect(a.vwap[0]).toBeCloseTo(35 / 3);
    expect(a.shares).toBe(2);
    expect(a.unrealized).toBe(4);
    const b = stateAt(r, start + 120000);
    expect(b.realized).toBeCloseTo(3.6);
    expect(b.unrealized).toBe(5);
    expect(b.returnPct).toBeCloseTo(43);
    expect(b.avgCost).toBe(10);
    const masked = stateAt(r, start + 120000, true);
    expect(masked.realized).toBeNull();
    expect(masked.unrealized).toBeNull();
    expect(masked.visibleExecutions.every((e) => !e.account)).toBe(true);
    expect(buy.account).toBe("…4321");
  });

  it("preserves pre-REC historical bars, respects mid-bar baselines, and blocks delayed first ticks before arrival", () => {
    const r = sample();
    r.capture_mode = "live";
    r.bars = [
      { time: iso(-60000), open: 9, high: 11, low: 8, close: 10, volume: 200 },
      {
        ...r.bars[0],
        baseline: { at: iso(2000), open: 10, high: 11, low: 9.5, close: 10.5, volume: 30 },
      },
      { time: iso(60000), open: 12, high: 15, low: 11.5, close: 14, volume: 80 },
    ];
    r.ticks = [
      { at: iso(5000), price: 9.2 },
      { at: iso(10000), price: 14 },
      { at: iso(75000), price: 13 },
    ];
    expect(buildTimeline(r.bars, r.ticks, "1m", start + 120000)).toEqual([
      start,
      start + 2000,
      start + 5000,
      start + 10000,
      start + 60000,
      start + 75000,
      start + 120000,
    ]);
    // At start (bar[0] closes), bar[0] keeps full historical OHLCV, bar[1] (baseline at +2s) is hidden.
    expect(stateAt(r, start).visibleBars).toEqual([r.bars[0]]);
    // At baseline (+2s), baseline OHLCV is shown untouched.
    expect(stateAt(r, start + 2000).visibleBars[1]).toMatchObject({ open: 10, high: 11, low: 9.5, close: 10.5, volume: 30 });
    // At +5s, tick folds onto baseline without losing prior baseline high=11 / volume=30.
    expect(stateAt(r, start + 5000).visibleBars[1]).toMatchObject({ open: 10, high: 11, low: 9.2, close: 9.2, volume: 30 });
    // At +60s (15:01:00), delayed bar[2] whose first tick is at 15:01:15 (+75s) must NOT emit yet.
    expect(stateAt(r, start + 60000).visibleBars).toEqual([
      r.bars[0],
      { time: iso(0), open: 10, high: 14, low: 9, close: 12, volume: 100, baseline: r.bars[1].baseline },
    ]);
    // At +75s, bar[2] opens from the arriving tick at 13.
    expect(stateAt(r, start + 75000).visibleBars[2]).toMatchObject({ open: 13, high: 13, low: 13, close: 13, volume: 0 });
    // At +120s, finalized bar[2] appears.
    expect(stateAt(r, start + 120000).visibleBars[2]).toEqual(r.bars[2]);
  });

  it("handles daily bars with utc: null, calendar month/DST boundaries, and 04:00 NY VWAP reset", () => {
    const daily = chartBars([{ time: "2026-12-04", utc: null as any, open: 10, high: 12, low: 9, close: 11, volume: 100 }]);
    expect(daily[0].time).toBe("2026-12-04T05:00:00.000Z");

    // Non-leap Feb -> Mar 1, Leap Feb -> Mar 1, DST spring-forward (23h day) & fall-back (25h day).
    expect(new Date(barEndMs(Date.parse("2026-02-02T05:00:00Z"), "1M")).toISOString()).toBe("2026-03-01T05:00:00.000Z");
    expect(new Date(barEndMs(Date.parse("2024-02-01T05:00:00Z"), "1M")).toISOString()).toBe("2024-03-01T05:00:00.000Z");
    const springDay = barEndMs(Date.parse("2026-03-08T05:00:00Z"), "1D") - Date.parse("2026-03-08T05:00:00Z");
    expect(springDay).toBe(23 * 3600_000);
    const fallDay = barEndMs(Date.parse("2026-11-01T04:00:00Z"), "1D") - Date.parse("2026-11-01T04:00:00Z");
    expect(fallDay).toBe(25 * 3600_000);

    const r = sample();
    r.bars = [
      { time: "2026-12-04T23:00:00Z", open: 10, high: 10, low: 10, close: 10, volume: 100 }, // 18:00 NY Dec 4
      { time: "2026-12-05T09:00:00Z", open: 20, high: 20, low: 20, close: 20, volume: 100 }, // 04:00 NY Dec 5
    ];
    r.ended_at = "2026-12-05T09:01:00Z";
    const f = stateAt(r, Date.parse("2026-12-05T09:01:00Z"));
    expect(f.vwap).toEqual([10, 20]);
  });

  it("uses only elapsed closes for averages and accounts for reversals and fees", () => {
    const r = sample();
    r.bars = Array.from({ length: 21 }, (_, i) => ({ ...r.bars[0], time: iso(i * 60000), close: i + 1 }));
    r.ended_at = iso(21 * 60000);
    r.executions[1].at = iso(60000);
    r.executions[1].filled_qty = 3;
    r.executions.push({ ...buy, at: iso(70000), filled_qty: null, price: null });
    const f = stateAt(r, start + 20 * 60000);
    expect(f.ema9[8]).toBe(5);
    expect(f.ema20).toHaveLength(20);
    expect(f.ema20[19]).toBe(10.5);
    expect([f.avgCost, f.shares, f.unrealized]).toEqual([14, -1, -6]);
  });

  it("captures only on demand, gates quote sources and view drift, and locks SAVE while posting", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(start);
    const data: any[] = [];
    let releaseSave!: () => void;
    let gateSave = false;
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      expect(url).toBe("/api/replays");
      expect(init.method).toBe("POST");
      if (gateSave) await new Promise<void>((res) => (releaseSave = res));
      data.push(JSON.parse(String(init.body)));
      return Response.json({ id: 7 });
    });
    let symbol = "SPY";
    let source = "schwab";
    let ext = false;
    const c = captureControls(document.body, () => ({ symbol, size: "1m", source, ext, shown: [raw] }));
    const saveBtn = [...document.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
    expect(data).toHaveLength(0);
    gateSave = true;
    saveBtn.click();
    expect(saveBtn.disabled).toBe(true);
    saveBtn.click();
    releaseSave();
    await vi.waitFor(() => expect(document.querySelector("a")?.getAttribute("href")).toBe("/replay?id=7"));
    expect(saveBtn.disabled).toBe(false);
    expect(data).toHaveLength(1);
    expect(data[0].capture_mode).toBe("snapshot");

    gateSave = false;
    click("Record");
    // Wrong-source quote and pre-market quote when ext=false must be ignored.
    vi.setSystemTime(start + 1000);
    c.recordQuote({ trade_time: start + 1000, last: 99 }, "moomoo");
    c.recordQuote({ trade_time: Date.parse("2026-12-04T13:00:00Z"), last: 98 }, "schwab");
    for (const t of [1000, 1000, 60000]) {
      vi.setSystemTime(start + t);
      c.recordQuote({ trade_time: start + t, last: 15 }, "schwab");
    }
    symbol = "QQQ";
    c.stopRecording();
    c.stopRecording();
    await vi.waitFor(() => expect(data).toHaveLength(2));
    expect(data[1].symbol).toBe("SPY");
    expect(data[1].ticks).toHaveLength(2);
    expect(data[1].bars[1].close).toBe(15);

    // View source drift stops recording instead of mixing feeds.
    vi.setSystemTime(start);
    click("Record");
    source = "webull";
    vi.setSystemTime(start + 2000);
    c.recordQuote({ trade_time: start + 2000, last: 16 }, "webull");
    await vi.waitFor(() => expect(data).toHaveLength(3));
    expect(data[2].source).toBe("schwab");
    expect(data[2].ticks).toHaveLength(0);
  });

  it("records the existing chart quote without opening a second feed", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(start);
    const data: any[] = [];
    const fetch = vi.fn(async (url: string, init: RequestInit) => {
      if (url === "/api/replays") {
        data.push(JSON.parse(String(init.body)));
        return Response.json({ id: 7 });
      }
      return Response.json({ quote: { last: 12, data_time_ms: start + 1500 } });
    });
    vi.stubGlobal("fetch", fetch);
    const c = captureControls(document.body, () => ({ symbol: "SPY", size: "1m", source: "moomoo", ext: false, shown: [raw] }));
    const box = moomooBox((symbol, last, trade_time) => c.recordQuote({ symbol, last, trade_time }, "moomoo"));
    document.body.append(box.el);
    click("Record");
    vi.setSystemTime(start + 1500);
    box.show("SPY");
    await vi.waitFor(() => expect(box.el.textContent).toContain("12.00"));
    box.stop();
    click("Stop recording");
    expect(data[0].ticks).toEqual([{ at: iso(1500), price: 12 }]);
    expect(fetch.mock.calls.map((call) => call[0])).toEqual(["/api/moomoo/live?symbol=SPY", "/api/replays"]);
  });

  it("automatically stops at one hour and 20,000 ticks", () => {
    vi.useFakeTimers();
    vi.setSystemTime(start);
    const fetch = vi.fn(async () => Response.json({ id: 1 }));
    vi.stubGlobal("fetch", fetch);
    const c = captureControls(document.body, () => ({ symbol: "SPY", size: "1m", source: "schwab", ext: false, shown: [raw] }));
    click("Record");
    vi.advanceTimersByTime(3600000);
    expect(fetch).toHaveBeenCalledTimes(1);
    vi.setSystemTime(start);
    click("Record");
    vi.setSystemTime(start + 25000);
    for (let i = 0; i < 20001; i++) c.recordQuote({ trade_time: start + i + 1, last: 12 }, "schwab");
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("seeks, gates drawings & safe notices, masks Schwab latest_state, and keeps active player on failed switch", async () => {
    history.replaceState(null, "", "/replay?id=7");
    const r7 = sample();
    r7.executions[0] = { ...buy, state: "PLACED", latest_state: "FILLED" };
    r7.news = [{ id: 1, published_at: iso(0), source: "test", headline: "BadLink", link: "javascript:alert(1)", symbols: ["SPY"] }];
    r7.drawings = [
      {
        id: 1,
        symbol: "SPY",
        timeframe: "INTRA",
        kind: "level",
        points: [{ time: "2026-12-04 10:02", price: 14 }],
        text: "FutureLine",
        author: "jeszie",
        created_at: iso(120000),
        updated_at: iso(120000),
        watch_id: null,
        src: "user",
      },
    ];
    expect(visibleDrawings(r7.drawings, start + 60000, true)).toHaveLength(0);
    expect(visibleDrawings(r7.drawings, start + 120000, true)).toHaveLength(1);

    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url === "/api/replays/7") return Response.json(r7);
      if (url === "/api/replays/999") return new Response(JSON.stringify({ error: "Replay or note missing" }), { status: 404 });
      if (url === "/api/replays/7/notes/1" && init?.method === "POST") {
        return Response.json({ ...r7.notes[0], text: "Updated" });
      }
      if (url.startsWith("/api/replays?")) return Response.json({ replays: [{ ...r7, bar_count: 2, tick_count: 0, execution_count: 2, note_count: 1, brokers: ["Webull"], stream_safe: false }, { ...r7, id: 999, title: "Broken", bar_count: 1, tick_count: 0, execution_count: 0, note_count: 0, brokers: [], stream_safe: false }] });
      return Response.json({ ok: true });
    });

    window.dispatchEvent(new Event(SIGNED_IN));
    orderNotice("Order secret", document.createElement("span"));
    expect(orderNotices()?.textContent).toContain("Order secret");

    replayPage(document.body);
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    click("News");
    expect(document.body.textContent).toContain("BadLink");
    expect(document.querySelector('a[href^="javascript:"]')).toBeNull();

    click("Executions");
    expect(document.body.textContent).not.toContain("Alpaca");
    expect(document.body.textContent).toContain("PLACED");
    expect(document.body.textContent).not.toContain("FILLED");
    const toggle = (text: string) =>
      [...document.querySelectorAll("label")]
        .find((l) => l.textContent === text)!
        .querySelector("input")!
        .click();
    toggle("Reveal future fills");
    expect(document.body.textContent).toContain("Alpaca");
    expect(document.body.textContent).toContain("PLACED → FILLED");
    toggle("Stream-Safe");
    expect(document.body.textContent).not.toContain("4321");
    expect(document.body.textContent).not.toContain("Realized");
    expect(orderNotices()).toBeNull();
    expect(document.querySelector(".order-notices-safe")?.textContent).toContain("Stream-Safe");
    toggle("Stream-Safe");
    expect(orderNotices()?.textContent).toContain("Order secret");

    click("+1");
    click("Notes");
    expect(document.body.textContent).toContain("Review");
    // Open editor on future note then rewind -> editor must close.
    click("Edit");
    expect(document.body.textContent).toContain("Update");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft" }));
    expect(document.body.textContent).not.toContain("Review");
    expect(document.body.textContent).not.toContain("Update");

    // Failed setup switch leaves previous replay #7 intact and interactive.
    [...document.querySelectorAll("button")].find((b) => b.textContent?.includes("Broken"))!.click();
    await vi.waitFor(() => expect(document.body.textContent).toContain("Replay or note missing"));
    click("+1");
    click("Edit");
    click("Update");
    await vi.waitFor(() => expect(document.body.textContent).toContain("Updated"));

    window.dispatchEvent(new Event("station:leave"));
    expect(chart.remove).toHaveBeenCalledOnce();
  });

  it("waits for explicit Trade Log capture and saves only the requested symbol window", async () => {
    history.replaceState(null, "", "/replay?" + new URLSearchParams({ symbol: "SPY", from: iso(0), to: iso(4000), trade_id: "4" }));
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push(url);
      if (url.startsWith("/api/market/bars")) return Response.json({ bars: [{ ...raw, utc: raw.utc - 4000 }, raw] });
      if (url === "/api/replays") {
        expect(JSON.parse(String(init.body))).toMatchObject({ trade_id: 4, bars: chartBars([raw]) });
        return Response.json({ id: 7 });
      }
      return Response.json(url === "/api/replays/7" ? sample() : { replays: [] });
    });
    replayPage(document.body);
    expect(calls).toHaveLength(1);
    click("Save Setup Replay");
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    expect(calls.filter((x) => x.startsWith("/api/market/bars"))).toHaveLength(1);
  });

  it("covers shell stream-safe redaction, locked safe=1, fail-closed errors/deletes, and sidebar toggle", async () => {
    // B1 + FS4: replayCancelRefusal, isReplayInitialSafe, mountSafeSlots & leftOrders redaction without losing storage
    expect(replayCancelRefusal("/replay")).toContain("Replay is read-only");
    expect(replayCancelRefusal("/trade")).toBeNull();
    expect(isReplayInitialSafe("/replay", "?id=7")).toBe(true);
    expect(isReplayInitialSafe("/replay", "?safe=1")).toBe(true);
    expect(isReplayInitialSafe("/replay", "?symbol=SPY")).toBe(false);

    sessionStorage.setItem("ticket.left", JSON.stringify(["BUY 100 SPY"]));
    const chipsSlot = document.createElement("span");
    const moneySlot = document.createElement("div");
    const banner = leftOrders()!;
    document.body.append(chipsSlot, moneySlot, banner);
    const detach = mountSafeSlots(chipsSlot, moneySlot, false, {
      chips: () => {
        const el = document.createElement("div");
        el.textContent = "DU123";
        return el;
      },
      money: () => {
        const el = document.createElement("div");
        el.textContent = "$5000";
        return el;
      },
    });
    expect(chipsSlot.textContent).toBe("DU123");
    expect(banner.textContent).toContain("BUY 100 SPY");

    // Flipping station:stream-safe redacts both slots & leftOrders without wiping sessionStorage["ticket.left"].
    window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: true }));
    expect(chipsSlot.textContent).toBe("");
    expect(moneySlot.textContent).toBe("");
    expect(banner.textContent).toContain("Pending order notice hidden in Stream-Safe mode.");
    expect(JSON.parse(sessionStorage.getItem("ticket.left")!)).toEqual(["BUY 100 SPY"]);
    window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: false }));
    expect(banner.textContent).toContain("BUY 100 SPY");
    detach();

    // B2: ?safe=1 locks toggles, sidebar toggle works without loaded replay, DELETE & failed GET remain fail-closed.
    const safeEvents: boolean[] = [];
    const onSafe = (e: Event) => safeEvents.push(Boolean((e as CustomEvent).detail));
    window.addEventListener("station:stream-safe", onSafe);
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/replays/99") return new Response(JSON.stringify({ error: "Missing" }), { status: 404 });
      if (url === "/api/replays/7") return Response.json({ ...sample(), stream_safe: false });
      if (url === "/api/replays/7/delete") return Response.json({ deleted: true });
      if (url.startsWith("/api/replays?")) {
        return Response.json({
          replays: [{ ...sample(), id: 99, title: "ErrItem", bar_count: 1, tick_count: 0, execution_count: 0, note_count: 0, brokers: [], stream_safe: true }],
        });
      }
      return Response.json({ ok: true });
    });

    history.replaceState(null, "", "/replay?safe=1&id=7");
    replayPage(document.body);
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    const safeBoxes = [...document.querySelectorAll("label")]
      .filter((l) => l.textContent === "Stream-Safe")
      .map((l) => l.querySelector("input")!);
    expect(safeBoxes).toHaveLength(2);
    expect(safeBoxes.every((b) => b.checked && b.disabled)).toBe(true);
    expect(safeEvents.at(-1)).toBe(true);

    // Switch to ErrItem (404): must NOT emit false!
    const beforeErrCount = safeEvents.length;
    [...document.querySelectorAll("button")].find((b) => b.textContent?.includes("ErrItem"))!.click();
    await vi.waitFor(() => expect(document.body.textContent).toContain("Missing"));
    expect(safeEvents.slice(beforeErrCount).every((v) => v === true)).toBe(true);

    // Delete under ?safe=1 stays fail-closed (never emits false).
    vi.stubGlobal("confirm", () => true);
    const beforeDelCount = safeEvents.length;
    click("Delete");
    await vi.waitFor(() => expect(document.body.textContent).toContain("Select a saved setup"));
    expect(safeEvents.slice(beforeDelCount)).not.toContain(false);
    window.removeEventListener("station:stream-safe", onSafe);
  });

  it("handles timeline end/step clamping, Trade Log bounds error, incomplete warnings, and calendar end capping", async () => {
    // Gemini M1 + F6 + B3: non-final bar end capped at next bar start, endedAtMs included, updated_at hides drawings
    const r = sample();
    r.bar_size = "1h";
    r.bars = [
      { time: iso(0), open: 10, high: 12, low: 9, close: 11, volume: 100 },
      { time: iso(1_800_000), open: 11, high: 13, low: 10, close: 12, volume: 100 },
    ];
    r.ended_at = iso(1_900_000);
    expect(buildTimeline(r.bars, [], "1h", start + 1_900_000)).toEqual([start + 1_800_000, start + 1_900_000]);
    expect(stateAt(r, start + 1_800_000).visibleBars).toHaveLength(1);
    const futureDraw: ReplayDetail["drawings"][number] = {
      id: 1,
      symbol: "SPY",
      timeframe: "INTRA",
      kind: "level",
      points: [{ time: "2026-12-04 10:00", price: 10 }],
      text: "Edited",
      author: "jeszie",
      created_at: iso(0),
      updated_at: iso(90_000),
      watch_id: null,
      src: "user",
    };
    expect(visibleDrawings([futureDraw], start + 60_000, true)).toHaveLength(0);
    expect(visibleDrawings([futureDraw], start + 90_000, true)).toHaveLength(1);

    // B4 bounds_error alert + B3 off-stop step + B5 warning banner & incomplete P&L omission + live volume note
    history.replaceState(null, "", "/replay?" + new URLSearchParams({ symbol: "SPY", trade_id: "4", bounds_error: "1" }));
    const warnDetail: ReplayDetail = {
      ...sample(),
      capture_mode: "live",
      bars: [
        { time: iso(0), open: 10, high: 12, low: 9, close: 11, volume: 100 },
        { time: iso(60000), open: 11, high: 12, low: 10, close: 11.5, volume: 0 },
        { time: iso(120000), open: 11.5, high: 12, low: 11, close: 11.8, volume: 40 },
      ],
      ticks: [{ at: iso(65000), price: 11.5 }],
      executions: [
        { ...buy, at: iso(0) },
        { ...buy, at: iso(30000), side: "SELL", price: 12 },
      ],
      ended_at: iso(180000),
      warnings: ["Skipped 1 invalid Schwab execution row."],
      executions_truncated: true,
    };
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/replays/7") return Response.json(warnDetail);
      return Response.json({
        replays: [{ ...warnDetail, bar_count: 2, tick_count: 1, execution_count: 2, note_count: 0, brokers: ["Webull"] }],
      });
    });
    replayPage(document.body);
    await vi.waitFor(() => expect(document.querySelector('[role="alert"]')?.textContent).toContain("bounds"));

    // Load replay #7 -> verify persistent warning banner, omitted position/P&L, off-stop step(+1/-1), and live vol note.
    let breakoutBtn: HTMLButtonElement | undefined;
    await vi.waitFor(() => {
      breakoutBtn = [...document.querySelectorAll("button")].find((b) => b.textContent?.includes("Breakout")) as HTMLButtonElement | undefined;
      expect(breakoutBtn).toBeDefined();
    });
    breakoutBtn!.click();
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    const alerts = [...document.querySelectorAll('[role="alert"]')].map((el) => el.textContent ?? "");
    expect(alerts.some((t) => t.includes("Skipped 1 invalid Schwab execution row.") && t.includes("truncated"))).toBe(true);
    expect(document.body.textContent).toContain("Position & P&L omitted");
    expect(document.body.textContent).not.toContain("2 sh · Avg");

    // N1 + B3: from off-stop pre-stops[0] cursor (+30s), Step -1/Back 5 never advance forward, Play hits stops[0] (+60s) before stops[1] (+65s).
    click("Executions");
    const sellRow = [...document.querySelectorAll("tbody tr")][1] as HTMLElement;
    sellRow.click();
    const clockText = () => [...document.querySelectorAll(".rp-work strong")].at(-1)?.textContent ?? "";
    const preStopTime = clockText();
    expect(preStopTime).not.toBe("");
    click("Step -1");
    expect(clockText()).toBe(preStopTime);
    click("Back 5");
    expect(clockText()).toBe(preStopTime);
    vi.useFakeTimers();
    document.querySelector<HTMLSelectElement>('[aria-label="Speed"]')!.value = "1";
    click("Play");
    vi.advanceTimersByTime(30_000);
    expect(clockText()).not.toBe(preStopTime);
    expect(document.body.textContent).not.toContain("Live quote ticks omit tick volume");
    vi.advanceTimersByTime(5000);
    expect(document.body.textContent).toContain("Live quote ticks omit tick volume (volume & VWAP approximate)");
    click("Pause");
    vi.useRealTimers();
    click("Step -1");
    expect(document.body.textContent).not.toContain("Live quote ticks omit tick volume");
    // FIX SOON 3 / FS5: past close of zero-volume live bar (+120s into bar 2), volume & VWAP remain approximate.
    click("+1");
    click("+1");
    expect(document.body.textContent).toContain("Live quote ticks omit tick volume (volume & VWAP approximate)");
  });

  it("gates capture controls on enable/sessionHours/daily ext/stale quotes and preserves stop-save toast context", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(start + 15000);
    const posts: any[] = [];
    let releaseManual!: () => void;
    let blockManual = true;
    vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
      const body = JSON.parse(String(init.body));
      if (blockManual && body.capture_mode === "snapshot") await new Promise<void>((r) => (releaseManual = r));
      posts.push(body);
      return Response.json({ id: body.capture_mode === "live" ? 12 : 11, warnings: ["w1", "w2"] });
    });

    let symbol = "SPY";
    let size: "1m" | "1D" = "1m";
    let ext = true;
    let sessionHours = "extended";
    let lastQuoteAt: number | undefined = start + 10000;
    const c = captureControls(document.body, () => ({ symbol, size, source: "schwab", ext, shown: [raw], sessionHours, lastQuoteAt }));

    const saveBtn = [...document.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement;
    const recBtn = [...document.querySelectorAll("button")].find((b) => b.textContent === "Record") as HTMLButtonElement;

    // FS3: setEnabled(false) disables both SAVE & REC while keeping an active REC stoppable.
    c.setEnabled(false);
    expect(saveBtn.disabled).toBe(true);
    expect(recBtn.disabled).toBe(true);
    c.setEnabled(true);

    // F2 + F3: pre-REC stale quote (<= initialQuoteAt & <= baseline.at) ignored; newer live quote recorded.
    recBtn.click();
    c.setEnabled(false);
    expect(recBtn.disabled).toBe(false);
    c.recordQuote({ trade_time: start + 10000, last: 11 }, "schwab");
    c.recordQuote({ trade_time: start + 15000, last: 11.5 }, "schwab");
    vi.setSystemTime(start + 16000);
    c.recordQuote({ trade_time: start + 16000, last: 12.2 }, "schwab");

    // FS1: sessionHours change stops active recording cleanly.
    sessionHours = "regular";
    vi.setSystemTime(start + 17000);
    c.recordQuote({ trade_time: start + 17000, last: 12.5 }, "schwab");
    await vi.waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0].ticks).toEqual([{ at: iso(16000), price: 12.2 }]);

    // F2: !isIntra (1D) + ext=true ignores extended-hours quotes without regularTrade.
    c.setEnabled(true);
    size = "1D";
    lastQuoteAt = undefined;
    recBtn.click();
    c.recordQuote({ last: 99, trade_time: Date.parse("2026-12-04T13:00:00Z") }, "schwab");
    recBtn.click();
    await vi.waitFor(() => expect(posts).toHaveLength(2));
    await vi.waitFor(() => expect(saveBtn.disabled).toBe(false));
    expect(posts[1].ticks).toHaveLength(0);

    // F7: manual save canceled visually on onSymbolChange, while stopRecording toast retains symbol, bar_size & all warnings.
    size = "1m";
    saveBtn.click();
    await vi.waitFor(() => expect(typeof releaseManual).toBe("function"));
    recBtn.click();
    c.onSymbolChange();
    symbol = "NVDA";
    c.stopRecording();
    blockManual = false;
    releaseManual();
    await vi.waitFor(() => expect(posts).toHaveLength(4));
    const toastText = document.querySelector(".replay-toast")?.textContent ?? "";
    expect(document.querySelector(".replay-toast a")?.getAttribute("href")).toBe("/replay?id=12");
    expect(toastText).toContain("SPY 1m");
    expect(toastText).toContain("w1; w2");

    // N2: completed-bar stale-quote rejection continues after a > 24h weekend gap.
    await vi.waitFor(() => expect(saveBtn.disabled).toBe(false));
    const weekendOffset = 72 * 3600_000;
    vi.setSystemTime(start + weekendOffset);
    lastQuoteAt = undefined;
    recBtn.click();
    c.recordQuote({ trade_time: start + 1000, last: 88 }, "schwab");
    vi.setSystemTime(start + weekendOffset + 1000);
    c.recordQuote({ trade_time: start + weekendOffset + 1000, last: 21 }, "schwab");
    recBtn.click();
    await vi.waitFor(() => expect(posts).toHaveLength(5));
    expect(posts[4].ticks).toEqual([{ at: iso(weekendOffset + 1000), price: 21 }]);
  });

  it("handles R1 fail-closed privacy overrides/200 errors and FS4 unlocked empty library toggle", async () => {
    localStorage.setItem("money.account", "DU9999");
    sessionStorage.setItem("ticket.left", JSON.stringify(["BUY 10 SPY"]));
    const chipsSlot = document.createElement("span");
    const moneySlot = document.createElement("div");
    const banner = leftOrders()!;
    const noticeHost = document.createElement("div");
    const main = document.createElement("div");
    document.body.append(chipsSlot, moneySlot, banner, noticeHost, main);
    window.dispatchEvent(new Event(SIGNED_IN));
    orderNotice("Real secret notice", noticeHost);

    const detach = mountSafeSlots(chipsSlot, moneySlot, false, {
      chips: () => {
        const el = document.createElement("span");
        el.textContent = "DU9999 · $9,000";
        return el;
      },
      money: () => {
        const el = document.createElement("span");
        el.textContent = "Cash $9,000";
        return el;
      },
    });

    let releaseUnsafe!: (r: Response) => void;
    let mode: "delayUnsafe" | "html200" | "missingFlag" | "wrongId" = "delayUnsafe";
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.startsWith("/api/replays?")) {
        return Response.json({
          replays: [
            { ...sample(), id: 8, title: "UnsafeDelayed", bar_count: 2, tick_count: 0, execution_count: 0, note_count: 0, brokers: [], stream_safe: false },
            { ...sample(), id: 9, title: "Truncated200", bar_count: 2, tick_count: 0, execution_count: 0, note_count: 0, brokers: [], stream_safe: true },
            { ...sample(), id: 10, title: "BadFlag", bar_count: 2, tick_count: 0, execution_count: 0, note_count: 0, brokers: [], stream_safe: true },
          ],
        });
      }
      if (url === "/api/replays/8" && mode === "delayUnsafe") {
        return await new Promise<Response>((res) => (releaseUnsafe = res));
      }
      if (url === "/api/replays/9" && mode === "html200") {
        return new Response("<html>truncated", { status: 200 });
      }
      if (url === "/api/replays/10" && mode === "missingFlag") {
        const bad: any = { ...sample(), id: 10 };
        delete bad.stream_safe;
        return Response.json(bad);
      }
      if (url === "/api/replays/10" && mode === "wrongId") {
        return Response.json({ ...sample(), id: 777, stream_safe: false });
      }
      return Response.json({ ...sample(), id: 8, stream_safe: false });
    });

    history.replaceState(null, "", "/replay");
    replayPage(main);
    await vi.waitFor(() => expect(main.textContent).toContain("UnsafeDelayed"));

    // Unlocked empty library sidebar toggle masks & unmasks slots, orderNotice, and leftOrders.
    const sidebarSafe = main.querySelector("aside input[type=checkbox]") as HTMLInputElement;
    sidebarSafe.click();
    expect(chipsSlot.textContent).toBe("");
    expect(moneySlot.textContent).toBe("");
    expect(banner.textContent).toContain("Pending order notice hidden in Stream-Safe mode.");
    expect(orderNotices()).toBeNull();
    sidebarSafe.click();
    expect(chipsSlot.textContent).toContain("DU9999");
    expect(orderNotices()?.textContent).toContain("Real secret notice");

    // R1 (1): start loading stream_safe:false setup, then enable sidebar Stream-Safe while GET is pending.
    const clickList = (label: string) =>
      ([...main.querySelectorAll("aside button")].find((b) => b.textContent?.includes(label)) as HTMLButtonElement).click();
    clickList("UnsafeDelayed");
    await vi.waitFor(() => expect(typeof releaseUnsafe).toBe("function"));
    sidebarSafe.click();
    expect(sidebarSafe.checked).toBe(true);
    expect(chipsSlot.textContent).toBe("");
    releaseUnsafe(Response.json({ ...sample(), id: 8, stream_safe: false }));
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    expect(sidebarSafe.checked).toBe(true);
    expect(chipsSlot.textContent).toBe("");
    expect(moneySlot.textContent).toBe("");
    expect(orderNotices()).toBeNull();

    // R1 (2): unreadable HTTP 200, missing stream_safe, and mismatched ID fail closed & preserve player #8.
    mode = "html200";
    clickList("Truncated200");
    await vi.waitFor(() => expect(main.textContent).toContain("Unreadable server response"));
    expect(chipsSlot.textContent).toBe("");

    mode = "missingFlag";
    clickList("BadFlag");
    await vi.waitFor(() => expect(main.textContent).toContain("Invalid replay payload"));
    expect(chipsSlot.textContent).toBe("");

    mode = "wrongId";
    clickList("BadFlag");
    await vi.waitFor(() => expect(main.textContent).toContain("Invalid replay payload"));
    expect(chipsSlot.textContent).toBe("");
    expect((main.querySelector(".rp-work input") as HTMLInputElement).value).toBe("Breakout");

    detach();
    localStorage.clear();
  });

  it("covers R1 Trade Log POST override, mount crash fail-closed, R3 latest_limit_price reveal, and C4 edge cases", async () => {
    const safeEvents: boolean[] = [];
    const onSafe = (e: Event) => safeEvents.push(Boolean((e as CustomEvent).detail));
    window.addEventListener("station:stream-safe", onSafe);

    let releasePost!: (r: Response) => void;
    let releaseBars!: (r: Response) => void;
    let get7Fails = true;
    let postCount = 0;
    const postBodies: any[] = [];
    const r7Detail: ReplayDetail = {
      ...sample(),
      id: 7,
      stream_safe: false,
      capture_mode: "live",
      bars: [
        { time: iso(0), open: 10, high: 12, low: 9, close: 11, volume: 100 },
        { time: iso(60000), open: 11, high: 13, low: 10, close: 12, volume: 30, baseline: { at: iso(61000), open: 11, high: 11.5, low: 10.5, close: 11.2, volume: 30 } },
      ],
      ticks: [{ at: iso(65000), price: 12.1 }],
      ended_at: iso(120000),
      executions: [{ ...buy, broker: "IBKR", state: "PARTIAL FILL", limit_price: null, latest_limit_price: 101.5 }],
    };

    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url.startsWith("/api/market/bars")) {
        if (typeof releaseBars === "function") return await new Promise<Response>((res) => (releaseBars = res));
        return Response.json({ bars: [raw, { ...raw, utc: raw.utc + 60 }] });
      }
      if (url === "/api/replays" && init?.method === "POST") {
        postCount++;
        postBodies.push(JSON.parse(String(init.body)));
        return await new Promise<Response>((res) => (releasePost = res));
      }
      if (url === "/api/replays/7") {
        if (get7Fails) return new Response(JSON.stringify({ error: "Transient GET error" }), { status: 500 });
        return Response.json(r7Detail);
      }
      if (url === "/api/replays/999") return new Response(JSON.stringify({ error: "Missing 999" }), { status: 404 });
      return Response.json({
        replays: [{ ...r7Detail, id: 999, title: "Miss999", bar_count: 1, tick_count: 0, execution_count: 0, note_count: 0, brokers: [], stream_safe: true }],
      });
    });

    // Exact endpoint coverage rejects to === lastBarStart + 60_000.
    history.replaceState(null, "", "/replay?" + new URLSearchParams({ symbol: "SPY", from: iso(0), to: iso(60000), trade_id: "4" }));
    replayPage(document.body);
    let releaseTemp!: (r: Response) => void;
    releaseBars = () => {};
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.startsWith("/api/market/bars")) return Response.json({ bars: [raw] });
      if (url === "/api/replays/999") return new Response(JSON.stringify({ error: "Missing 999" }), { status: 404 });
      return Response.json({ replays: [{ ...r7Detail, id: 999, title: "Miss999", bar_count: 1, tick_count: 0, execution_count: 0, note_count: 0, brokers: [] }] });
    });
    const saveBtn = () => [...document.querySelectorAll("button")].find((b) => b.textContent === "Save Setup Replay") as HTMLButtonElement;
    saveBtn().click();
    await vi.waitFor(() => expect(document.body.textContent).toContain("Minute bars unavailable for this trade"));
    expect(saveBtn().disabled).toBe(false);

    // Competing switch during slow bars read keeps Save button enabled, then Trade Log POST + user Stream-Safe override + Reopen flow.
    document.body.replaceChildren();
    history.replaceState(null, "", "/replay?" + new URLSearchParams({ symbol: "SPY", from: iso(0), to: iso(65000), trade_id: "4" }));
    let blockBars = true;
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url.startsWith("/api/market/bars")) {
        if (blockBars) return await new Promise<Response>((res) => (releaseTemp = res));
        return Response.json({ bars: [raw, { ...raw, utc: raw.utc + 60 }] });
      }
      if (url === "/api/replays" && init?.method === "POST") {
        postCount++;
        postBodies.push(JSON.parse(String(init.body)));
        return await new Promise<Response>((res) => (releasePost = res));
      }
      if (url === "/api/replays/7") {
        if (get7Fails) return new Response(JSON.stringify({ error: "Transient GET error" }), { status: 500 });
        return Response.json(r7Detail);
      }
      if (url === "/api/replays/999") return new Response(JSON.stringify({ error: "Missing 999" }), { status: 404 });
      return Response.json({ replays: [{ ...r7Detail, id: 999, title: "Miss999", bar_count: 1, tick_count: 0, execution_count: 0, note_count: 0, brokers: [] }] });
    });
    replayPage(document.body);
    await vi.waitFor(() => expect(document.body.textContent).toContain("Miss999"));
    saveBtn().click();
    await vi.waitFor(() => expect(typeof releaseTemp).toBe("function"));
    expect(saveBtn().disabled).toBe(true);
    ([...document.querySelectorAll("aside button")].find((b) => b.textContent?.includes("Miss999")) as HTMLButtonElement).click();
    blockBars = false;
    releaseTemp(Response.json({ bars: [raw, { ...raw, utc: raw.utc + 60 }] }));
    await vi.waitFor(() => expect(saveBtn().disabled).toBe(false));
    const sidebarSafe = document.querySelector("aside input[type=checkbox]") as HTMLInputElement;
    // Failing switch to Miss999 must fail closed, so uncheck sidebar Stream-Safe before testing POST override.
    expect(sidebarSafe.checked).toBe(true);
    sidebarSafe.click();
    expect(sidebarSafe.checked).toBe(false);

    // Real Save Setup Replay POST (stream_safe sent false), user flips sidebar Safe ON mid-POST, GET 7 fails -> Reopen avoids duplicate POST!
    saveBtn().click();
    await vi.waitFor(() => expect(typeof releasePost).toBe("function"));
    expect(postBodies[0].stream_safe).toBe(false);
    expect(postBodies[0].ended_at).toBe(iso(120000));
    sidebarSafe.click();
    releasePost(Response.json({ id: 7 }));
    await vi.waitFor(() => expect(document.body.textContent).toContain("Transient GET error"));
    expect(saveBtn().disabled).toBe(false);
    const reopenBtn = [...document.querySelectorAll("button")].find((b) => b.textContent === "Reopen Saved Replay") as HTMLButtonElement;
    expect(reopenBtn.hidden).toBe(false);

    // Reopen (and clicking Save for same feed) must NOT create a duplicate POST; user Stream-Safe override holds over r7.stream_safe=false.
    get7Fails = false;
    reopenBtn.click();
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    expect(postCount).toBe(1);
    expect(sidebarSafe.checked).toBe(true);
    expect(safeEvents.at(-1)).toBe(true);

    // R3 + C5: PARTIAL FILL hides latest_limit_price until Reveal, and positive-volume baseline + price-only tick shows volNote.
    click("Executions");
    expect(document.body.textContent).toContain("PARTIAL FILL");
    expect(document.body.textContent).not.toContain("101.5");
    const reveal = [...document.querySelectorAll("label")].find((l) => l.textContent === "Reveal future fills")!.querySelector("input")!;
    reveal.click();
    expect(document.body.textContent).toContain("Latest 101.5");
    click("+1");
    click("+1");
    expect(document.body.textContent).toContain("Live quote ticks omit tick volume (volume & VWAP approximate)");

    // Mount crash fail-closed: throw in chart creation, must leave safe true and never emit false.
    chart.remove.mockImplementationOnce(() => {});
    const brokenBarsDetail: any = { ...r7Detail, id: 7, stream_safe: false };
    vi.stubGlobal("fetch", async () => Response.json(brokenBarsDetail));
    window.dispatchEvent(new Event("station:leave"));
    document.body.replaceChildren();
    safeEvents.length = 0;
    chart.markers.mockImplementationOnce(() => {
      throw new Error("chart crash");
    });
    history.replaceState(null, "", "/replay?id=7");
    replayPage(document.body);
    await vi.waitFor(() => expect(document.body.textContent).toContain("Unable to render replay."));
    expect(safeEvents.length).toBeGreaterThan(0);
    expect(safeEvents.every((v) => v === true)).toBe(true);
    window.removeEventListener("station:stream-safe", onSafe);
  });

  it("M1: rejects ahead-of-clock quote ticks before mutating OHLC and resists backward wall-clock jumps via monotonic time", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(start);
    const posts: any[] = [];
    vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
      posts.push(JSON.parse(String(init.body)));
      return Response.json({ id: 21 });
    });
    const c = captureControls(document.body, () => ({ symbol: "SPY", size: "1m", source: "schwab", ext: false, shown: [raw] }));
    click("Record");
    // Quote timestamped 5s ahead of current clock must be rejected without mutating ticks or bars.
    c.recordQuote({ trade_time: start + 5000, last: 99 }, "schwab");
    // Advance monotonic & wall time by 10s, then jump wall clock backward to +2s.
    vi.advanceTimersByTime(10000);
    vi.setSystemTime(start + 2000);
    // Quote at +9s is within recStartedAt + monoElapsed (+10s), so it is accepted, and STOP ended_at stays >= +10s.
    c.recordQuote({ trade_time: start + 9000, last: 13.5 }, "schwab");
    vi.advanceTimersByTime(2000);
    vi.setSystemTime(start - 5000);
    click("Stop recording");
    await vi.waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0].ticks).toEqual([{ at: iso(9000), price: 13.5 }]);
    expect(posts[0].bars.every((b: any) => b.high !== 99 && b.close !== 99)).toBe(true);
    expect(posts[0].ended_at).toBe(iso(12000));
  });

  it("FIX SOON 3 / FS5: retains approximate volume note past close of baseline-only live bar", async () => {
    history.replaceState(null, "", "/replay?id=7");
    const liveBaselineDetail: ReplayDetail = {
      ...sample(),
      capture_mode: "live",
      bars: [
        { time: iso(0), open: 10, high: 12, low: 9, close: 11, volume: 100 },
        { time: iso(60000), open: 11, high: 12, low: 10, close: 11.5, volume: 50, baseline: { at: iso(60000), open: 11, high: 12, low: 10, close: 11.5, volume: 50 } },
        { time: iso(120000), open: 11.5, high: 12, low: 11, close: 11.8, volume: 40 },
      ],
      ticks: [{ at: iso(65000), price: 11.6 }],
      executions: [buy],
      ended_at: iso(180000),
    };
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/replays/7") return Response.json(liveBaselineDetail);
      return Response.json({ replays: [] });
    });
    replayPage(document.body);
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    // At +60s (before tick): no approx note yet; +65s (on tick): approx note shown; +120s (after bar close): still shown.
    expect(document.body.textContent).not.toContain("Live quote ticks omit tick volume");
    click("+1");
    expect(document.body.textContent).toContain("Live quote ticks omit tick volume (volume & VWAP approximate)");
    click("+1");
    expect(document.body.textContent).toContain("Live quote ticks omit tick volume (volume & VWAP approximate)");
  });

  it("FIX SOON 1: serializes delayed metadata saves and withholds Saved until latest metaRev completes", async () => {
    history.replaceState(null, "", "/replay?id=7");
    const resolvers: Array<(r: Response) => void> = [];
    const patchGrades: string[] = [];
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url === "/api/replays/7" && (!init || !init.method || init.method === "GET")) return Response.json(sample());
      if (url === "/api/replays/7" && init?.method === "POST") {
        patchGrades.push(JSON.parse(String(init.body)).grade);
        return await new Promise<Response>((res) => resolvers.push(res));
      }
      return Response.json({ replays: [] });
    });
    replayPage(document.body);
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    const gradeSel = [...document.querySelectorAll<HTMLSelectElement>(".rp-work select")].find((s) => [...s.options].some((o) => o.value === "A"))!;
    const metaSaveBtn = () => [...document.querySelectorAll("button")].find((b) => b.textContent === "Save" || b.textContent === "Saved") as HTMLButtonElement;

    gradeSel.value = "A";
    gradeSel.dispatchEvent(new Event("change"));
    metaSaveBtn().click();
    await vi.waitFor(() => expect(patchGrades).toEqual(["A"]));

    gradeSel.value = "B";
    gradeSel.dispatchEvent(new Event("change"));
    metaSaveBtn().click();
    // Request #2 must wait for #1 rather than overlapping, and resolving #1 must not report Saved.
    expect(patchGrades).toEqual(["A"]);
    resolvers[0](Response.json({ ...sample(), grade: "A" }));
    await vi.waitFor(() => expect(patchGrades).toEqual(["A", "B"]));
    expect(metaSaveBtn().textContent).toBe("Save");
    resolvers[1](Response.json({ ...sample(), grade: "B" }));
    await vi.waitFor(() => expect(metaSaveBtn().textContent).toBe("Saved"));

    // Unsaved edit while save #3 is in flight must reset Saved -> Save and keep it Save when #3 resolves.
    gradeSel.value = "C";
    gradeSel.dispatchEvent(new Event("change"));
    metaSaveBtn().click();
    await vi.waitFor(() => expect(patchGrades).toEqual(["A", "B", "C"]));
    gradeSel.value = "D";
    gradeSel.dispatchEvent(new Event("change"));
    expect(metaSaveBtn().textContent).toBe("Save");
    resolvers[2](Response.json({ ...sample(), grade: "C" }));
    await new Promise((r) => setTimeout(r, 0));
    expect(metaSaveBtn().textContent).toBe("Save");
  });

  it("FS1 Blocker 2: drops stale queued saves on remount and station:leave, and invalidates Saved on render catch", async () => {
    // 1. Remount across same replay ID: hold A/false, queue B/false, remount #7 -> enable Stream-Safe + save C/true, release A/false.
    let stored: ReplayDetail = { ...sample(), id: 7, grade: "", stream_safe: false };
    const sent: Array<{ grade: string; stream_safe: boolean }> = [];
    let releaseFirst!: () => void;
    let firstHeld = true;
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url.startsWith("/api/replays?")) {
        return Response.json({
          replays: [{ ...stored, bar_count: 2, tick_count: 0, execution_count: 2, note_count: 1, brokers: ["Webull"] }],
        });
      }
      if (url === "/api/replays/7" && (!init || !init.method || init.method === "GET")) {
        return Response.json({ ...stored });
      }
      if (url === "/api/replays/7" && init?.method === "POST") {
        const body = JSON.parse(String(init.body));
        sent.push({ grade: body.grade, stream_safe: body.stream_safe });
        stored = { ...stored, grade: body.grade, tags: body.tags ?? [], title: body.title ?? stored.title, stream_safe: body.stream_safe };
        if (firstHeld) {
          firstHeld = false;
          await new Promise<void>((res) => (releaseFirst = res));
        }
        return Response.json({ ...stored });
      }
      return Response.json({ replays: [] });
    });

    history.replaceState(null, "", "/replay?id=7");
    replayPage(document.body);
    await vi.waitFor(() => expect(chart.markers).toHaveBeenCalled());
    const gradeSel = () => [...document.querySelectorAll<HTMLSelectElement>(".rp-work select")].find((s) => [...s.options].some((o) => o.value === "A"))!;
    const metaSaveBtn = () => [...document.querySelectorAll("button")].find((b) => b.textContent === "Save" || b.textContent === "Saved") as HTMLButtonElement;
    const playerSafe = () => [...document.querySelectorAll<HTMLLabelElement>(".rp-work label")].find((l) => l.textContent === "Stream-Safe")!.querySelector("input")!;

    gradeSel().value = "A";
    gradeSel().dispatchEvent(new Event("change"));
    metaSaveBtn().click();
    await vi.waitFor(() => expect(typeof releaseFirst).toBe("function"));

    gradeSel().value = "B";
    gradeSel().dispatchEvent(new Event("change"));
    metaSaveBtn().click();

    // Remount replay #7 while A/false is in flight and B/false is queued (mock store already applied A).
    const firstSel = gradeSel();
    ([...document.querySelectorAll("aside button")].find((b) => b.textContent?.includes("SPY")) as HTMLButtonElement).click();
    await vi.waitFor(() => expect(gradeSel()).not.toBe(firstSel));
    expect(gradeSel().value).toBe("A");
    expect(playerSafe().checked).toBe(false);

    playerSafe().click();
    gradeSel().value = "C";
    gradeSel().dispatchEvent(new Event("change"));
    metaSaveBtn().click();

    releaseFirst();
    await vi.waitFor(() => expect(metaSaveBtn().textContent).toBe("Saved"));
    expect(sent).toEqual([
      { grade: "A", stream_safe: false },
      { grade: "C", stream_safe: true },
    ]);

    // Leave & reopen by ID without ?safe=1 -> persisted Stream-Safe & grade C hold, dollar P&L masked.
    window.dispatchEvent(new Event("station:leave"));
    document.body.replaceChildren();
    history.replaceState(null, "", "/replay?id=7");
    replayPage(document.body);
    await vi.waitFor(() => expect(playerSafe().checked).toBe(true));
    expect(gradeSel().value).toBe("C");
    expect(document.body.textContent).not.toContain("Realized");

    // 2. station:leave invalidates queued B/false so releasing A/false sends nothing further.
    sent.length = 0;
    firstHeld = true;
    releaseFirst = undefined as any;
    gradeSel().value = "A";
    gradeSel().dispatchEvent(new Event("change"));
    metaSaveBtn().click();
    await vi.waitFor(() => expect(typeof releaseFirst).toBe("function"));
    gradeSel().value = "B";
    gradeSel().dispatchEvent(new Event("change"));
    metaSaveBtn().click();
    window.dispatchEvent(new Event("station:leave"));
    releaseFirst();
    await new Promise((r) => setTimeout(r, 10));
    expect(sent).toEqual([{ grade: "A", stream_safe: true }]);

    // 3. Render-failure catch on +1 marks metadata dirty so in-flight unprotected save cannot claim Saved.
    stored = { ...sample(), id: 7, grade: "", stream_safe: false };
    firstHeld = true;
    releaseFirst = undefined as any;
    document.body.replaceChildren();
    history.replaceState(null, "", "/replay?id=7");
    replayPage(document.body);
    await vi.waitFor(() => expect(playerSafe().checked).toBe(false));
    gradeSel().value = "A";
    gradeSel().dispatchEvent(new Event("change"));
    metaSaveBtn().click();
    await vi.waitFor(() => expect(typeof releaseFirst).toBe("function"));
    chart.markers.mockImplementationOnce(() => {
      throw new Error("later render fail");
    });
    click("+1");
    expect(playerSafe().checked).toBe(true);
    releaseFirst();
    await new Promise((r) => setTimeout(r, 10));
    expect(metaSaveBtn().textContent).toBe("Save");
  });

  it("FIX SOON 2: preserves savedBySource across competing failure without stale navigation and avoids duplicate POST", async () => {
    history.replaceState(null, "", "/replay?" + new URLSearchParams({ symbol: "SPY", from: iso(0), to: iso(4000), trade_id: "4" }));
    let releaseWebull!: (r: Response) => void;
    const postSources: string[] = [];
    const gets: string[] = [];
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url.startsWith("/api/market/bars")) return Response.json({ bars: [raw] });
      if (url === "/api/replays" && init?.method === "POST") {
        const body = JSON.parse(String(init.body));
        postSources.push(body.source);
        return await new Promise<Response>((res) => (releaseWebull = res));
      }
      gets.push(url);
      if (url === "/api/replays/99") return new Response(JSON.stringify({ error: "Missing 99" }), { status: 404 });
      if (url === "/api/replays/88") return Response.json({ ...sample(), id: 88, source: "webull" });
      return Response.json({
        replays: [{ ...sample(), id: 99, title: "BrokenRow", bar_count: 1, tick_count: 0, execution_count: 0, note_count: 0, brokers: [], stream_safe: true }],
      });
    });
    replayPage(document.body);
    await vi.waitFor(() => expect(document.body.textContent).toContain("BrokenRow"));
    const srcSel = [...document.querySelectorAll("select")].find((s) => [...s.options].some((o) => /webull/i.test(o.value) || /webull/i.test(o.textContent ?? ""))) as HTMLSelectElement;
    const webullOpt = [...srcSel.options].find((o) => /webull/i.test(o.value) || /webull/i.test(o.textContent ?? ""))!;
    const schwabOpt = [...srcSel.options].find((o) => /schwab/i.test(o.value) || /schwab/i.test(o.textContent ?? ""))!;
    const saveBtn = () => [...document.querySelectorAll("button")].find((b) => b.textContent === "Save Setup Replay") as HTMLButtonElement;
    const reopenBtn = () => [...document.querySelectorAll("button")].find((b) => b.textContent === "Reopen Saved Replay") as HTMLButtonElement;

    srcSel.value = webullOpt.value;
    srcSel.dispatchEvent(new Event("change"));
    saveBtn().click();
    await vi.waitFor(() => expect(typeof releaseWebull).toBe("function"));
    expect(saveBtn().disabled).toBe(true);

    // Competing sidebar load fails (increments saveSeq, returns 404, keeps capture mounted).
    ([...document.querySelectorAll("aside button")].find((b) => b.textContent?.includes("BrokenRow")) as HTMLButtonElement).click();
    await vi.waitFor(() => expect(document.body.textContent).toContain("Missing 99"));

    releaseWebull(Response.json({ id: 88 }));
    await vi.waitFor(() => expect(saveBtn().disabled).toBe(false));
    expect(gets).not.toContain("/api/replays/88");
    expect(location.search).not.toContain("id=88");
    expect(reopenBtn().hidden).toBe(false);

    srcSel.value = schwabOpt.value;
    srcSel.dispatchEvent(new Event("change"));
    expect(reopenBtn().hidden).toBe(true);

    srcSel.value = webullOpt.value;
    srcSel.dispatchEvent(new Event("change"));
    expect(reopenBtn().hidden).toBe(false);
    saveBtn().click();
    await vi.waitFor(() => expect(gets).toContain("/api/replays/88"));
    expect(postSources).toEqual(["webull"]);
  });

  it("FIX SOON 7: cleans up chart once and stays stream-safe on 3rd addSeries failure", async () => {
    const safeEvents: boolean[] = [];
    const onSafe = (e: Event) => safeEvents.push(Boolean((e as CustomEvent).detail));
    window.addEventListener("station:stream-safe", onSafe);
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/replays/7") return Response.json({ ...sample(), stream_safe: false });
      return Response.json({ replays: [] });
    });
    chart.addSeries
      .mockImplementationOnce(() => {})
      .mockImplementationOnce(() => {})
      .mockImplementationOnce(() => {
        throw new Error("3rd addSeries boom");
      });
    history.replaceState(null, "", "/replay?id=7");
    replayPage(document.body);
    await vi.waitFor(() => expect(document.body.textContent).toContain("Unable to render replay."));
    expect(chart.remove).toHaveBeenCalledOnce();
    expect(safeEvents).not.toContain(false);
    chart.addSeries.mockReset();
    window.removeEventListener("station:stream-safe", onSafe);
  });

  it("covers R2 quiet tail live capture/playback, C1 pre-REC gap/sourceless guard, and C2 extended night filter", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const preOpen = Date.parse("2026-12-04T06:00:00Z"); // 01:00 NY
    let simNow = preOpen + 5 * 60_000;
    const posts: any[] = [];
    vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
      posts.push(JSON.parse(String(init.body)));
      return Response.json({ id: 22 });
    });

    let sessionHours = "extended";
    let bars = [{ utc: preOpen / 1000, time: nyWall(preOpen) as any, open: 10, high: 11, low: 9, close: 10.5, volume: 50 }];
    const c = captureControls(document.body, () => ({
      symbol: "SPY",
      size: "1m",
      source: "schwab",
      ext: true,
      shown: bars,
      sessionHours,
      nowMs: () => simNow,
    }));

    // C1: REC starts well after barEnd with no baseline -> mismatched-source & pre-REC gap quotes rejected; post-REC accepted.
    click("Record");
    c.recordQuote({ trade_time: preOpen + 120_000, last: 9.8 }, "schwab");
    simNow += 1000;
    c.recordQuote({ trade_time: simNow, last: 9.9 }, "moomoo");
    // C2 extended: 02:00 NY & 20:01 NY ignored; 04:00 NY & 19:59 NY accepted.
    simNow = Date.parse("2026-12-04T07:00:00Z");
    c.recordQuote({ trade_time: Date.parse("2026-12-04T07:00:00Z"), last: 10.1 }, "schwab");
    simNow = Date.parse("2026-12-04T09:00:00Z");
    c.recordQuote({ trade_time: Date.parse("2026-12-04T09:00:00Z"), last: 10.2 }, "schwab");
    simNow = Date.parse("2026-12-05T00:59:00Z");
    c.recordQuote({ trade_time: Date.parse("2026-12-05T00:59:00Z"), last: 10.3 }, "schwab");
    simNow = Date.parse("2026-12-05T01:01:00Z");
    c.recordQuote({ trade_time: Date.parse("2026-12-05T01:01:00Z"), last: 10.4 }, "schwab");
    simNow = Date.parse("2026-12-05T01:05:00Z");
    click("Stop recording");
    await vi.waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0].ticks).toEqual([
      { at: "2026-12-04T09:00:00.000Z", price: 10.2 },
      { at: "2026-12-05T00:59:00.000Z", price: 10.3 },
    ]);
    // R2: quiet tail after last tick advances ended_at to STOP without fabricating gap bars.
    expect(posts[0].ended_at).toBe("2026-12-05T01:05:00.000Z");
    expect(posts[0].bars).toHaveLength(3); // 1 initial + 09:00Z + 00:59Z (no gap bars up to 01:05Z)

    // C2 overnight allows 02:00 NY & 20:01 NY, and R2 keeps exact STOP instant when 0 ticks arrive.
    sessionHours = "overnight";
    simNow = Date.parse("2026-12-04T06:00:10Z");
    click("Record");
    simNow = Date.parse("2026-12-04T07:00:00Z");
    c.recordQuote({ trade_time: Date.parse("2026-12-04T07:00:00Z"), last: 11.1 }, "schwab");
    simNow = Date.parse("2026-12-05T01:01:00Z");
    c.recordQuote({ trade_time: Date.parse("2026-12-05T01:01:00Z"), last: 11.2 }, "schwab");
    simNow = Date.parse("2026-12-05T01:06:00Z");
    click("Stop recording");
    await vi.waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1].ticks).toHaveLength(2);
    expect(posts[1].ended_at).toBe("2026-12-05T01:06:00.000Z");

    // R2 playback keeps bars unfabricated while reaching quiet-tail executions at +5m.
    const quietLive: ReplayDetail = {
      ...sample(),
      capture_mode: "live",
      bars: [chartBars([raw])[0]],
      ticks: [],
      ended_at: iso(300_000),
      executions: [{ ...buy, at: iso(180_000), price: 13 }],
    };
    const tl = buildTimeline(quietLive.bars, quietLive.ticks, "1m", start + 300_000);
    expect(tl).toEqual([start + 60_000, start + 300_000]);
    const stTail = stateAt(quietLive, start + 300_000);
    expect(stTail.visibleBars).toHaveLength(1);
    expect(stTail.visibleExecutions).toHaveLength(1);
  });
});
