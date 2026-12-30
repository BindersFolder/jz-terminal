import { afterEach, describe, expect, it, vi } from "vitest";
import { attachTicketGuards, avgDownCheck, bannerText, resolveStop, sizeShares } from "../src/ticketguard";
import { alpacaTicketPage } from "../src/pages/alpacaticket";
import { webullTicketPage } from "../src/pages/webullticket";
import { schwabTicketPage } from "../src/pages/schwabticket";
import { fillFor } from "./fill";
import { windowId } from "../src/orderreq";

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

function server(answers: Record<string, any>) {
  const calls: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const key = Object.keys(answers)
      .filter((k) => path === k || path.startsWith(`${k}?`))
      .sort((a, b) => b.length - a.length)[0];
    const v = key ? answers[key] : { error: "not mocked" };
    const a = fillFor(method, path, typeof v === "function" ? await v(path, body) : v, body);
    return new Response(JSON.stringify(a), { status: key ? 200 : 404 });
  });
  return calls;
}

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  localStorage.clear();
  history.replaceState(null, "", "/");
});

describe("ticket guard pure rules", () => {
  it("sizes shares on the right side only, handling IEEE-754 floats", () => {
    expect(sizeShares("BUY", 100, 100, 99.8)).toBe(500);
    expect(sizeShares("BUY", 100, 50, 49.7)).toBe(333);
    expect(sizeShares("SELL", 100, 100, 100.2)).toBe(500);
    expect(sizeShares("BUY", 0, 100, 99)).toBeNull();
    expect(sizeShares("BUY", 100, 100, 100)).toBeNull();
    expect(sizeShares("BUY", 100, 100, 101)).toBeNull();
    expect(sizeShares("SELL", 100, 100, 100)).toBeNull();
    expect(sizeShares("SELL", 100, 100, 99)).toBeNull();
  });

  it("derives blank stop from limit +- offset and keeps typed stop as-is", () => {
    expect(resolveStop({ side: "BUY", limitPrice: 100, typedStop: "", offset: 0.2 })).toEqual({ stop: "99.80", derived: true });
    expect(resolveStop({ side: "SELL", limitPrice: 100, typedStop: "", offset: 0.2 })).toEqual({ stop: "100.20", derived: true });
    expect(resolveStop({ side: "BUY", limitPrice: 100, typedStop: "98.50", offset: 0.2 })).toEqual({ stop: "98.50", derived: false });
    expect(resolveStop({ side: "BUY", limitPrice: 0, typedStop: "", offset: 0.2 })).toBeNull();
  });

  it("checks averaging down when fresh, and reports unchecked when stale or missing cost", () => {
    const pos = [{ symbol: "SPY", qty: "5", avg_cost: 100, current_price: 99 }];
    expect(avgDownCheck({ side: "BUY", symbol: "SPY", positions: pos, fresh: true, quote: { symbol: "SPY", last: 99 } }).status).toBe("blocked");
    expect(avgDownCheck({ side: "SELL", symbol: "SPY", positions: pos, fresh: true }).status).toBe("ok");
    expect(avgDownCheck({ side: "BUY", symbol: "SPY", positions: pos, fresh: false }).text).toContain("unchecked");
    expect(avgDownCheck({ side: "BUY", symbol: "SPY", positions: [{ symbol: "SPY", qty: "5" }], fresh: true }).text).toContain("unchecked");
  });

  const MAYBE = "May be refused: averaging down (9.80 < avg 10.00). Preview checks live price";

  it("goes by the form's own price of this moment: a quote read a while ago calls nothing blocked", () => {
    const check = (live: number | null, last: number) =>
      avgDownCheck({ side: "BUY", symbol: "ABCD", positions: [{ symbol: "ABCD", qty: "10", avg_cost: 10, current_price: last }], fresh: true, quote: { symbol: "ABCD", last }, live });
    expect(check(10.2, 9.8)).toEqual({ status: "ok", text: "" });
    expect(check(9.7, 10.4)).toEqual({ status: "blocked", text: "Blocked: averaging down (price 9.70 < avg 10.00)" });
    expect(check(null, 9.8)).toEqual({ status: "unchecked", text: MAYBE });
    expect(check(null, 10.4)).toEqual({ status: "ok", text: "" });
  });

  it("a Webull position goes by the ticket's own quote, as its Preview does; its own price only warns", () => {
    const at = (current_price: number | null) => [
      { symbol: "ABCD", qty: "10", free: "10", avg_cost: 10, current_price, src: "Webull's LIVE positions less its working sells" },
    ];
    const check = (px: number | null, quote?: any, symbol = "ABCD") => avgDownCheck({ side: "BUY", symbol, positions: at(px), fresh: true, quote });
    const ok = { status: "ok", text: "" };
    const blocked = { status: "blocked", text: "Blocked: averaging down (price 9.70 < avg 10.00)" };
    expect(check(9.8, { symbol: "ABCD", last: 10.2, price: "9.90" })).toEqual(ok);
    expect(check(9.8, { symbol: "ABCD", last: null, ask: 10.3, price: "10.30" })).toEqual(ok);
    expect(check(10.2, { symbol: "ABCD", last: 9.7, price: "10.30" })).toEqual(blocked);
    expect(check(null, { symbol: "ABCD", last: 9.7 })).toEqual(blocked);
    // No quote, one with only a close, or another symbol's: the position's price is all there is.
    for (const q of [undefined, null, { symbol: "ABCD", last: null, ask: null, price: "9.70" }, { symbol: "WXYZ", last: 10.2 }]) expect(check(9.8, q)).toEqual({ status: "unchecked", text: MAYBE });
    expect(check(10.2)).toEqual(ok);
    expect(check(null)).toEqual({ status: "unchecked", text: "No avg down: unchecked (price/cost unavailable)" });
    expect(check(9.8, null, "WXYZ")).toEqual(ok);
  });

  it("a Schwab position goes by its own value, as Schwab's Preview does, whatever the quote", () => {
    const check = (market_value: number, last: number) =>
      avgDownCheck({ side: "BUY", symbol: "ABCD", positions: [{ symbol: "ABCD", long: 10, average: 10, market_value }], fresh: true, quote: { symbol: "ABCD", last }, byValue: true });
    expect(check(98, 10.2)).toEqual({ status: "blocked", text: "Blocked: averaging down (price 9.80 < avg 10.00)" });
    expect(check(102, 9.7)).toEqual({ status: "ok", text: "" });
  });

  it("formats account banner text for PAPER and LIVE", () => {
    expect(bannerText("alpaca", false, "…042")).toBe("ALPACA · PAPER · …042");
    expect(bannerText("schwab", true, "…222")).toBe("SCHWAB · LIVE · REAL MONEY · …222");
  });
});

describe("ticket guard integrations across Alpaca, Webull, Schwab", () => {
  it("Alpaca sizes shares from Risk $ and derived offset, keeps manual override, and stays sticky per broker", async () => {
    const calls = server({
      "/api/setup/ticket-guards": { stop_required: true, no_avg_down: true, default_risk_dollars: null, default_stop_offset: "0.20" },
      "/api/alpaca/ticket": {
        on: true,
        mode: "paper",
        account: { number: "PA1042", masked: "…042", key: "KP", buying_power: 10000, cash: 10000 },
        positions: [{ symbol: "SPY", qty: "5", free: "5", avg_cost: 110, current_price: 100 }],
        positions_fresh: true,
        risk_status: "2/5 trades · loss 120/300 · cooldown 3m",
        orders: [],
      },
      "/api/alpaca/preview": { ok: true, ref: "r1", words: "ok", facts: [], src: "s" },
    });
    const box = document.createElement("div");
    document.body.append(box);
    await alpacaTicketPage(box);
    await settle();

    expect(box.querySelector(".tg-banner")?.textContent).toBe("ALPACA · PAPER · …042");
    expect(box.querySelector(".tg-banner")?.classList.contains("tg-live")).toBe(false);
    expect(box.querySelector(".tg-risk-status")?.textContent).toBe(
      "2/5 trades · loss 120/300 · cooldown 3m",
    );

    const form = box.querySelector("form.ap-form") as HTMLFormElement;
    const sym = form.elements.namedItem("symbol") as HTMLInputElement;
    const risk = form.elements.namedItem("risk_dollars") as HTMLInputElement;
    const lim = form.elements.namedItem("limit_price") as HTMLInputElement;
    const qty = form.elements.namedItem("qty") as HTMLInputElement;
    sym.value = "SPY";
    sym.dispatchEvent(new Event("input", { bubbles: true }));
    // Alpaca's view gives no quote: the price is the position's own.
    expect(box.querySelector(".tg-status .warn")?.textContent).toBe("May be refused: averaging down (100.00 < avg 110.00). Preview checks live price");

    risk.value = "100";
    risk.dispatchEvent(new Event("input", { bubbles: true }));
    lim.value = "100.00";
    lim.dispatchEvent(new Event("input", { bubbles: true }));
    expect(qty.value).toBe("500");
    // This window's own, and the last set in any window, which a new window starts from.
    expect(localStorage.getItem(`tg.risk.alpaca.${windowId()}.f3.alpaca.paper.KP`)).toBe("100");
    expect(localStorage.getItem("tg.risk.alpaca.last.f3.alpaca.paper.KP")).toBe("100");
    expect(localStorage.getItem("tg.risk.alpaca")).toBeNull();
    expect(Array.from({ length: localStorage.length }, (_, i) => localStorage.key(i) ?? "").some((k) => k.startsWith("tg.risk.webull"))).toBe(false);

    const stop = form.elements.namedItem("stop_price") as HTMLInputElement;
    stop.value = "101.00";
    stop.dispatchEvent(new Event("input", { bubbles: true }));
    expect(box.querySelector(".tg-status")?.textContent).toContain("stop on wrong side");
    stop.value = "";
    stop.dispatchEvent(new Event("input", { bubbles: true }));

    qty.value = "12";
    qty.dispatchEvent(new Event("input", { bubbles: true }));
    qty.dispatchEvent(new Event("change", { bubbles: true }));
    expect(qty.value).toBe("12");

    form.requestSubmit();
    await settle();
    expect(calls.find((c) => c.path === "/api/alpaca/preview")?.body).toMatchObject({ qty: "12", stop_price: "99.80" });
  });

  it("Webull LIVE banner is red and shows unchecked when stale; a stale view sizes nothing and previews nothing", async () => {
    const calls = server({
      "/api/setup/ticket-guards": { stop_required: true, no_avg_down: true, default_risk_dollars: "50", default_stop_offset: "0.20" },
      "/api/webull/live/ticket": {
        on: true,
        live: true,
        account: { account_id: "w1", label: "CASH · ****9999", buying_power: 5000, cash: 5000 },
        accounts: [{ account_id: "w1", account_type: "CASH", label: "CASH · ****9999" }],
        quote: { symbol: "QQQ", ask: 200.0, price: 200.0 },
        positions: [],
        positions_fresh: false,
        orders: [],
      },
      "/api/webull/live/preview": { ok: true, live: true, ref: "rw", words: "ok", facts: [], src: "s" },
    });
    const box = document.createElement("div");
    document.body.append(box);
    await webullTicketPage(box, { mode: "live" });
    await settle();

    const banner = box.querySelector(".tg-banner")!;
    expect(banner.classList.contains("tg-live")).toBe(true);
    expect(banner.textContent).toBe("WEBULL · LIVE · REAL MONEY · CASH · ****9999 (…\u2060w1)");
    expect(box.textContent).toContain("unchecked");

    const form = box.querySelector("form.wb-form") as HTMLFormElement;
    const lim = form.elements.namedItem("limit_price") as HTMLInputElement;
    lim.value = "200.00";
    lim.dispatchEvent(new Event("input", { bubbles: true }));
    expect((form.elements.namedItem("qty") as HTMLInputElement).value).toBe("");

    form.requestSubmit();
    await settle();
    expect(calls.find((c) => c.path === "/api/webull/live/preview")).toBeUndefined();
  });

  it("Webull: the ticket's own quote says whether a buy averages down, and Preview can be tapped whatever it says", async () => {
    const view: any = {
      on: true,
      live: true,
      account: { account_id: "w1", label: "CASH · ****9999", buying_power: 5000, cash: 5000 },
      accounts: [{ account_id: "w1", account_type: "CASH", label: "CASH · ****9999" }],
      positions: [{ symbol: "ABCD", qty: "10", free: "10", avg_cost: 10, current_price: 9.8 }],
      positions_fresh: true,
      orders: [],
    };
    const said = async (quote: any) => {
      document.body.replaceChildren();
      server({ "/api/setup/ticket-guards": { stop_required: false, no_avg_down: true, default_risk_dollars: null, default_stop_offset: null }, "/api/webull/live/ticket": { ...view, quote } });
      const box = document.createElement("div");
      document.body.append(box);
      await webullTicketPage(box, { mode: "live" });
      const sym = box.querySelector('form.wb-form input[name="symbol"]') as HTMLInputElement;
      sym.value = "ABCD";
      sym.dispatchEvent(new Event("input", { bubbles: true }));
      sym.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
      const preview = [...box.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Preview") as HTMLButtonElement;
      expect(preview.disabled).toBe(false);
      return box.querySelector(".tg-status")!;
    };
    expect((await said({ symbol: "ABCD", bid: 10.1, ask: 10.3, last: 10.2, price: "10.30" })).textContent).not.toMatch(/averaging|refused/i);
    // The view's quote can be a minute old: without the form's own fresh one it only warns.
    const old = await said({ symbol: "ABCD", bid: 9.6, ask: 9.8, last: 9.7, price: "9.80" });
    expect(old.querySelector(".bad")).toBeNull();
    expect(old.querySelector(".warn")?.textContent).toBe("May be refused: averaging down (9.70 < avg 10.00). Preview checks live price");
    const alone = await said(null);
    expect(alone.querySelector(".bad")).toBeNull();
    expect(alone.querySelector(".warn")?.textContent).toBe("May be refused: averaging down (9.80 < avg 10.00). Preview checks live price");
  });

  it("Schwab's ticket goes by the position's own value: its Preview refuses by that, not by the quote", () => {
    server({ "/api/setup/ticket-guards": { error: "not here" } });
    const form = document.createElement("form");
    const input = (name: string, value = "") => Object.assign(document.createElement("input"), { name, value });
    const sym = input("symbol", "ABCD");
    const qty = input("quantity");
    const limit = input("limit");
    form.append(sym, qty, limit);
    document.body.append(form);
    const tg = attachTicketGuards({ broker: "schwab", live: true, form, sym, qty, limit, getSide: () => "BUY", getType: () => "MARKET" });
    form.append(tg.box);
    tg.setView({ positions: [{ symbol: "ABCD", long: 10, average: 10, market_value: 98 }], positions_fresh: true, quote: { symbol: "ABCD", last: 10.2 } });
    expect(tg.box.querySelector(".tg-status .bad")?.textContent).toBe("Blocked: averaging down (price 9.80 < avg 10.00)");
  });

  it("a MARKET buy's stop box does not promise an auto stop", async () => {
    server({
      "/api/setup/ticket-guards": { stop_required: true, no_avg_down: true, default_risk_dollars: null, default_stop_offset: "0.20" },
      "/api/alpaca/live/ticket": { on: true, mode: "live", account: { masked: "…042", key: "KL" }, positions: [], positions_fresh: true, orders: [] },
    });
    const box = document.createElement("div");
    document.body.append(box);
    await alpacaTicketPage(box, { mode: "live" });
    await settle();
    const stop = box.querySelector('input[name="stop_price"]') as HTMLInputElement;
    expect(stop.placeholder).toBe("Type a stop (auto needs a limit)");
  });

  it("shows unchecked rules on the ticket risk status line", async () => {
    server({
      "/api/setup/ticket-guards": {
        stop_required: true,
        no_avg_down: true,
        default_risk_dollars: null,
        default_stop_offset: "0.20",
      },
      "/api/alpaca/ticket": {
        on: true,
        mode: "paper",
        account: { number: "PA1042", masked: "…042", key: "KP" },
        positions: [],
        positions_fresh: true,
        risk_status: "stale: unchecked · cooldown: unchecked · giveback: unchecked · three strikes: unchecked · Morning check not done · Buys closed until 09:45",
        orders: [],
      },
    });
    const box = document.createElement("div");
    document.body.append(box);
    await alpacaTicketPage(box);
    await settle();
    expect(box.querySelector(".tg-risk-status")?.textContent).toBe(
      "stale: unchecked · cooldown: unchecked · giveback: unchecked · three strikes: unchecked · Morning check not done · Buys closed until 09:45",
    );
  });

  it("Schwab sends stop_price on stock preview/confirm and hides/omits guards on options", async () => {
    const calls = server({
      "/api/setup/ticket-guards": { stop_required: true, no_avg_down: true, default_risk_dollars: null, default_stop_offset: "0.20" },
      "/api/schwab/ticket": {
        account: { key: "a1", masked: "…222", cash: 10000, buying_power: 10000 },
        accounts: [{ key: "a1", masked: "…222" }],
        positions: [],
        positions_fresh: true,
        working: [],
        today: [],
      },
      "/api/schwab/ticket/preview": {
        ok: true,
        preview: { confirm: "C9", what: "BUY 1 SPY", account: "…222", terminal_value: 400, order_value: 400, commission: 0, fees: 0, warns: [], rejects: [], reviews: [], alerts: [], accepts: [] },
      },
      "/api/schwab/ticket/confirm": { ok: true, placed: { status: "placed", order_id: "55" } },
    });

    localStorage.setItem("schwab.account", "a1");
    history.replaceState(null, "", "/schwab-ticket?symbol=SPY");
    const root = document.createElement("div");
    document.body.append(root);
    await schwabTicketPage(root);
    await settle();

    expect(root.querySelector(".tg-banner.tg-live")?.textContent).toBe("SCHWAB · LIVE · REAL MONEY · …222");
    const lim = root.querySelector('input[name="limit"]') as HTMLInputElement;
    lim.value = "400.00";
    lim.dispatchEvent(new Event("input", { bubbles: true }));
    (root.querySelector("form.sw-form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await settle();
    expect(calls.find((c) => c.path === "/api/schwab/ticket/preview")?.body?.stop_price).toBe("399.80");

    const confirmBtn = [...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm at SCHWAB ·")) as HTMLButtonElement;
    confirmBtn.click();
    await settle();
    expect(calls.find((c) => c.path === "/api/schwab/ticket/confirm")?.body?.stop_price).toBe("399.80");

    document.body.replaceChildren();
    history.replaceState(null, "", "/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    const optRoot = document.createElement("div");
    document.body.append(optRoot);
    await schwabTicketPage(optRoot);
    await settle();
    expect((optRoot.querySelector(".tg-box") as HTMLElement).hidden).toBe(true);
  });
});

describe("another account for the sizer", () => {
  function sizer() {
    server({ "/api/setup/ticket-guards": { error: "not here" } });
    const form = document.createElement("form");
    const input = (name: string) => Object.assign(document.createElement("input"), { name });
    const sym = input("symbol");
    const qty = input("qty");
    const limit = input("limit_price");
    form.append(sym, qty, limit);
    document.body.append(form);
    let scope = "a";
    const tg = attachTicketGuards({ broker: "alpaca", live: false, form, sym, qty, limit, getSide: () => "BUY", getType: () => "LIMIT", follow: true, scope: () => scope });
    form.append(tg.box);
    const set = (el: HTMLInputElement, v: string) => {
      el.value = v;
      el.dispatchEvent(new Event("input", { bubbles: true }));
    };
    const risk = tg.box.querySelector('[aria-label="Risk dollars"]') as HTMLInputElement;
    const stop = form.querySelector('input[name="stop_price"]') as HTMLInputElement;
    return { tg, qty, limit, risk, stop, set, to: (s: string) => (scope = s) };
  }

  it("a stop cleared with typed shares is not a new size; Risk $ kept there sizes a new count", () => {
    const s = sizer();
    s.set(s.limit, "10");
    s.set(s.stop, "9");
    s.set(s.qty, "7");
    s.to("b");
    expect(s.tg.rescope()).toBe(false);
    expect(s.qty.value).toBe("7");
    expect(s.stop.value).toBe("");
    localStorage.setItem("tg.risk.alpaca.c", "10");
    localStorage.setItem("tg.offset.alpaca.c", "1");
    s.to("c");
    s.set(s.qty, "");
    expect(s.tg.rescope()).toBe(true);
    expect(s.qty.value).toBe("10");
  });
});

describe("a window's sizer start is its own", () => {
  it("started from the defaults, a Risk $ set later in another window does not reach it", async () => {
    server({ "/api/setup/ticket-guards": { stop_required: false, no_avg_down: false, default_risk_dollars: "50", default_stop_offset: "0.20" } });
    const form = document.createElement("form");
    const input = (name: string) => Object.assign(document.createElement("input"), { name });
    const sym = input("symbol");
    const qty = input("qty");
    const limit = input("limit_price");
    form.append(sym, qty, limit);
    document.body.append(form);
    const tg = attachTicketGuards({ broker: "alpaca", live: false, form, sym, qty, limit, getSide: () => "BUY", getType: () => "LIMIT", follow: true, scope: () => "a", lastScope: () => "a" });
    form.append(tg.box);
    await settle();
    const risk = tg.box.querySelector('[aria-label="Risk dollars"]') as HTMLInputElement;
    expect(risk.value).toBe("50");
    expect(localStorage.getItem("tg.risk.alpaca.a")).toBe("50");
    localStorage.setItem("tg.risk.alpaca.last.a", "200");
    localStorage.setItem("tg.offset.alpaca.last.a", "1");
    tg.rescope();
    expect(risk.value).toBe("50");
    expect((tg.box.querySelector('input[name="stop_offset"]') as HTMLInputElement).value).toBe("0.20");
  });
});
