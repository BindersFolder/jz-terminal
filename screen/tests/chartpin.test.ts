import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, SAFE, bars, fakeTimers, mount, quotes, reset, server } from "./schwabstub";
import { chartPanel } from "../src/pages/workspace";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

afterEach(reset);

const HEAD = '{"content-type":"application/json","x-station":"1"}';

describe("the chart's requests", () => {
  it("on IBKR: the bars of a year of days, then a pick inside the day, each its own GET", async () => {
    const calls = server();
    const { v, host } = mount({ ...SAFE, signed_in: false });
    await v.show("SPY");
    (host.querySelector('.cv-ranges button:nth-child(1)') as HTMLButtonElement).click();
    await new Promise((r) => setTimeout(r, 20));
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SPY&size=1d&span=1%20Y", "GET /api/market/bars?symbol=SPY&size=1m&span=1%20D"]);
    expect(quotes(calls)).toEqual([]);
    v.dispose();
  });

  it("asks the server only for the EMA and MACD groups switched on", async () => {
    localStorage.setItem("chart.ind", JSON.stringify(["volume", "ema20", "macd", "rsi"]));
    const calls = server();
    const { v } = mount({ ...SAFE, signed_in: false });
    await v.show("SPY");
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SPY&size=1d&span=1%20Y&ind=ema20,macd"]);
    v.dispose();
  });

  it("on Schwab: the bars with source=schwab and the quote by symbol", async () => {
    fakeTimers();
    const calls = server();
    const { v } = mount(PROBED, { range: "1D", size: "5m" });
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SPY&size=5m&span=1%20D&source=schwab"]);
    expect(quotes(calls)[0]).toBe("GET /api/schwab/quote?symbol=SPY");
    v.dispose();
  });
});

describe("the order box's requests", () => {
  it("Preview and Send from the box beside an IBKR chart, byte for byte", async () => {
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      const m = init.method ?? "GET";
      calls.push(m === "GET" ? `GET ${path}` : `${m} ${path} ${init.credentials} ${JSON.stringify(init.headers)} ${init.body}`);
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (path.startsWith("/api/schwab/chart")) return ok({ ...SAFE, signed_in: false });
      if (path.startsWith("/api/market/bars")) return ok({ bars: [{ time: "2026-11-30", open: 31, high: 33, low: 30, close: 32, volume: 1 }], src: "made-up" });
      if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
      if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
      if (path === "/api/workspace") return ok({ books: [] });
      if (path === "/api/ticket/preview")
        return ok({ passed: true, order_ref: "me-20261202-GLDM-BUY", value: 95.4, est_price: 31.8, price_src: "your limit price", est_cost: 1, est_cost_src: "c", broker: { status: "PreSubmitted", commission: 1, initial_margin_change: 0, warning: null, notices: [], src: "w" }, notices: [], book: { cash: 5000, held: 0, reduces: false, closes: false, src: "b" }, mode: "paper" });
      if (path === "/api/ticket/send") return ok({ sent: true, order_ref: "me-20261202-GLDM-BUY", status: "working" });
      return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    });
    const settle = async () => {
      for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
    };
    const panel = await chartPanel({ symbol: "GLDM", state: {}, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
    document.body.append(panel.el);
    await panel.show("GLDM");
    await settle();
    (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    const form = panel.el.querySelector("form.ob-form") as HTMLFormElement;
    const set = (n: string, v: string) => {
      const i = form.elements.namedItem(n) as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
    };
    set("shares", "3");
    set("limit_price", "31.80");
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    ([...panel.el.querySelectorAll("aside.obox button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement).click();
    await settle();
    expect(calls.filter((c) => c.includes("/api/ticket/"))).toEqual([
      `POST /api/ticket/preview same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":3,"order_type":"limit","limit_price":31.8}`,
      `POST /api/ticket/send same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":3,"order_type":"limit","limit_price":31.8,"expected_mode":"paper","go_ahead":false}`,
    ]);
    panel.stop();
  });

  it("a working order's cancel and its change (dragged on the chart), byte for byte", async () => {
    const REF = "me-20261202-GLDM-SELL";
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      const m = init.method ?? "GET";
      calls.push(m === "GET" ? `GET ${path}` : `${m} ${path} ${init.credentials} ${JSON.stringify(init.headers)} ${init.body}`);
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (path.startsWith("/api/schwab/chart")) return ok({ ...SAFE, signed_in: false });
      if (path.startsWith("/api/market/bars")) return ok({ bars: [{ time: "2026-11-30", open: 31, high: 34, low: 30, close: 32, volume: 1 }], src: "made-up" });
      if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
      if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
      if (path === "/api/workspace")
        return ok({ books: [{ strategy: "me", mode: "paper", positions: [], working: [{ id: 41, order_ref: REF, side: "SELL", symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4, status: "working", src: "table orders, row id=41" }] }] });
      if (path === "/api/ticket/cancel") return ok({ done: "cancelled", words: "Cancelled." });
      if (path === "/api/ticket/change/preview") return ok({ passed: true, old: 33.4, new: 33.1, filled: 0, rest: 10, words: "SELL 10 GLDM LIMIT 33.40 -> 33.10", value: 331, est_cost: 1, broker: { commission: 1 }, notices: [] });
      if (path === "/api/ticket/change/confirm") return ok({ done: "changed", words: "Changed." });
      return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    });
    const settle = async () => {
      for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
    };
    const button = (words: string) => [...panel.el.querySelectorAll("aside.obox button")].find((b) => b.textContent === words) as HTMLButtonElement;
    const panel = await chartPanel({ symbol: "GLDM", state: {}, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
    document.body.append(panel.el);
    await panel.show("GLDM");
    await settle();
    (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    const tag = panel.el.querySelector('.cv-mark[data-key="working-41"] .cv-mark-tag') as HTMLElement;
    tag.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientY: (40 - 33.4) * 30 }));
    tag.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientY: (40 - 33.1) * 30 }));
    tag.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    await settle();
    button("Preview change").click();
    await settle();
    button("Confirm change").click();
    await settle();
    button("Cancel").click();
    await settle();
    button("Yes, cancel").click();
    await settle();
    expect(calls.filter((c) => c.includes("/api/ticket/"))).toEqual([
      `POST /api/ticket/change/preview same-origin ${HEAD} {"account":"paper","order_ref":"${REF}","new_price":33.1}`,
      `POST /api/ticket/change/confirm same-origin ${HEAD} {"account":"paper","order_ref":"${REF}","old_price":33.4,"new_price":33.1}`,
      `POST /api/ticket/cancel same-origin ${HEAD} {"account":"paper","order_ref":"${REF}"}`,
    ]);
    panel.stop();
  });
});
