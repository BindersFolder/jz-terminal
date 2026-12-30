import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, days, fakeTimers, mount, reset, server } from "./schwabstub";
import { TRADE_PRICE_EVENT, setActiveBroker, setSavedAccountForBroker } from "../src/activeBroker";
import { attachChartOrders, buildQuasiMarks, emitOrderDraft, emitOrdersChanged, getLastOrderDraft } from "../src/chartOrders";
import { chartPanel } from "../src/pages/workspace";
import { loadQuasiRules, saveQuasiRules, upsertQuasiRule, type QuasiRule } from "../src/quasistops";
import { moneyStrip, stripSees } from "../src/money";
import type { SentRow } from "../src/exitapi";
import { setTicketNow } from "../src/stageorder";

let ends: (() => void)[] = [];
/** Webull's stops as its tickets list them, every account's together, and what was asked of it. */
let wbook: { paper: SentRow[]; live: SentRow[] } = { paper: [], live: [] };
let wcalls: string[] = [];
/** Rises over every test: a page keeps the newest read it has had. */
let snap = 1;
afterEach(() => {
  ends.splice(0).forEach((f) => f());
  emitOrderDraft(null);
  saveQuasiRules([]);
  document.body.append(moneyStrip());
  stripSees({ accounts: [], totals: [], shown: {} });
  setActiveBroker("webull", { syncChart: false });
  [wbook, wcalls] = [{ paper: [], live: [] }, []];
  localStorage.clear();
  reset();
});

const row = (over: Partial<SentRow> = {}): SentRow => ({
  id: 7, mode: "paper", symbol: "SCHX", status: "on", version: 3, qty: "100", entry: "35.70",
  stop: { kind: "price", value: "35.00", price: "35.00" }, target: { kind: "price", value: "37.00", price: "37.00" },
  sale: "market", no_lower: null, floor: "31.50", watch: "yes", watch_words: "Watched by your server", checked_at: "2026-12-23T15:00:00Z",
  bid: "35.60", src: "Alpaca (all exchanges)", selling: null, words: "On.", since: "2026-12-23T14:00:00Z", ...over,
});
const rule = (over: Partial<QuasiRule> = {}): QuasiRule => ({
  id: "r1", symbol: "SCHX", side: "LONG", qty: 100, entryPrice: 36, stopMode: "price", stopValue: 34, targetMode: "price", targetValue: 38,
  sessions: { regular: true, pre: true, post: true, overnight: true }, limitOffsetType: "cents", limitOffsetValue: 5, triggerSource: "last", state: "armed", createdAt: 1, updatedAt: 1, ...over,
});

const WACCTS = [{ account_id: "W1", label: "CASH · ****1111" }, { account_id: "W2", label: "CASH · ****2222" }];
async function open(broker: "alpaca" | "webull", exits: { paper?: SentRow[]; live?: SentRow[] } = {}, working: any[] = []) {
  fakeTimers();
  server();
  const book: { paper: SentRow[] | null; live: SentRow[] | null; down: boolean } = { paper: exits.paper ?? [], live: exits.live ?? [], down: false };
  const calls: { method: string; path: string; body: any }[] = [];
  const answers: any[] = [];
  const inner = globalThis.fetch;
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const wb = /^\/api\/webull(\/live)?\/ticket(?:\?(.*))?$/.exec(path);
    if (wb) {
      wcalls.push(path);
      const id = new URLSearchParams(wb[2] ?? "").get("account_id") ?? "W1";
      return new Response(JSON.stringify({ on: true, live: !!wb[1], whole: true, snap_us: ++snap, orders: [], accounts: WACCTS, account: WACCTS.find((a) => a.account_id === id), exits: wbook[wb[1] ? "live" : "paper"] }), { status: 200 });
    }
    if (path.startsWith("/api/webull/exits/")) {
      wcalls.push(path);
      return new Response(JSON.stringify(answers.shift()), { status: 200 });
    }
    if (!path.startsWith("/api/alpaca")) return inner(path, init);
    calls.push({ method: init.method ?? "GET", path, body: init.body ? JSON.parse(String(init.body)) : null });
    const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
    const mode = path === "/api/alpaca/ticket" ? "paper" : path === "/api/alpaca/live/ticket" ? "live" : null;
    if (mode && book.down) return new Response(JSON.stringify({ error: "down" }), { status: 502 });
    if (mode) return ok({ on: true, mode, whole: true, snap_us: ++snap, orders: [], exits: book[mode], ...(mode === "live" ? { exits_live_on: true } : {}) });
    return path.startsWith("/api/alpaca/exits/") ? ok(answers.shift()) : new Response(JSON.stringify({ error: "not here" }), { status: 404 });
  });
  setActiveBroker(broker, { syncChart: false });
  const { v, host } = mount(SAFE);
  await v.show("SCHX");
  await vi.advanceTimersByTimeAsync(50);
  if (working.length) {
    document.body.append(moneyStrip());
    stripSees({ accounts: [{ key: `${broker}:paper`, broker, mode: "paper", live: false, label: "Mine", kind: "stock", read: true, read_at: null, age_s: 1, stale: false, problem: null, available: 1, cash: 1, figures: [], pnls: [], positions: [], positions_read: true, positions_src: "p", working, working_read: true, orders: { working: 1, filled: 0, failed: 0, src: "o" }, view: "/", note: null }], totals: [], shown: {} });
  }
  const banner = document.createElement("div");
  document.body.append(banner);
  const co = attachChartOrders({ chart: v, getSymbol: () => "SCHX", isBusy: () => false, bannerHost: banner });
  ends.push(() => (co.stop(), v.dispose()));
  await vi.advanceTimersByTimeAsync(50);
  const line = (key: string) => host.querySelector(`.cv-mark[data-key="${key}"]`) as HTMLElement | null;
  const keys = () => [...host.querySelectorAll<HTMLElement>(".cv-mark")].map((e) => e.dataset.key!);
  const send = (key: string, type: string, price?: number) => line(key)?.querySelector(".cv-mark-label")!.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, ...(price ? { clientY: (40 - price) * 30 } : {}) }));
  const drag = (key: string, from: number, to: number, end: string) => {
    send(key, "pointerdown", from);
    send(key, "pointermove", to);
    if (end === "Escape") document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    else send(key, end, to);
    send(key, "pointerup", to);
  };
  const reads = () => calls.filter((c) => /ticket$/.test(c.path)).length;
  return { v, host, co, banner, line, keys, drag, calls, answers, book, reads };
}
const CUTS = ["pointercancel", "Escape", "lostpointercapture"];
const prices = () => {
  const heard: number[] = [];
  const f = (e: Event) => heard.push((e as CustomEvent).detail.price);
  window.addEventListener(TRADE_PRICE_EVENT, f);
  ends.push(() => window.removeEventListener(TRADE_PRICE_EVENT, f));
  return heard;
};

describe("an interrupted drag on the main chart changes nothing", () => {
  it.each(CUTS)("the draft's limit, %s: the ticket's price is never touched", async (how) => {
    const x = await open("webull");
    emitOrderDraft({ symbol: "SCHX", side: "BUY", qty: 10, orderType: "LIMIT", limitPrice: 35 });
    const heard = prices();
    x.drag("draft-limit", 35, 36, how);
    expect([heard, getLastOrderDraft()!.limitPrice]).toEqual([[], 35]);
    expect(x.line("draft-limit")!.textContent).toContain("35.00");
  });

  it("the draft's limit let go: into the ticket once, at the price it was let go at", async () => {
    const x = await open("webull");
    emitOrderDraft({ symbol: "SCHX", side: "BUY", qty: 10, orderType: "LIMIT", limitPrice: 35 });
    const heard = prices();
    x.drag("draft-limit", 35, 36, "pointerup");
    expect([heard, getLastOrderDraft()!.limitPrice]).toEqual([[36], 36]);
  });

  it.each(CUTS.flatMap((c) => [["qs-sl-r1", c], ["qs-tp-r1", c]]))("the browser's own rule %s, %s", async (key, how) => {
    const x = await open("webull");
    upsertQuasiRule(rule());
    const before = JSON.stringify(loadQuasiRules());
    x.drag(key, key.includes("sl") ? 34 : 38, 36.5, how);
    expect(JSON.stringify(loadQuasiRules())).toBe(before);
  });

  it.each(CUTS)("the browser's own trailing stop, %s", async (how) => {
    const x = await open("webull");
    upsertQuasiRule(rule({ stopMode: "trail_pct", stopValue: 5, trailHigh: 37 }));
    const before = JSON.stringify(loadQuasiRules());
    x.drag("qs-trail-r1", 35.15, 33, how);
    expect(JSON.stringify(loadQuasiRules())).toBe(before);
  });

  it.each(CUTS)("a working order, %s: no question is asked", async (how) => {
    const x = await open("webull", {}, [{ id: 41, symbol: "SCHX", side: "SELL", qty: 5, filled: 0, price: 36, kind: "LIMIT", status: "WORKING" }]);
    const key = x.keys().find((k) => k.startsWith("w-"))!;
    x.drag(key, 36, 37, how);
    expect(x.banner.textContent).toBe("");
    expect(x.line(key)!.textContent).toContain("36.00");
    x.drag(key, 36, 37, "pointerup");
    expect(x.banner.textContent).toContain("37.00");
  });

  it.each(CUTS)("the order box's own line and a working order's, %s", async (how) => {
    const desk = { books: [{ strategy: "me", mode: "paper", positions: [], working: [{ id: 41, order_ref: "me-20261202-GLDM-SELL", side: "SELL", symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4, status: "working", src: "s" }] }] };
    const posts: string[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      if (init.method === "POST") posts.push(path);
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (path.startsWith("/api/schwab/chart")) return ok(SAFE);
      if (path.startsWith("/api/market/bars")) return ok({ bars: days(22).map((b) => ({ ...b, open: 31, high: 34, low: 30, close: 32 })), src: "made-up" });
      if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
      if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
      if (path === "/api/workspace") return ok(desk);
      return new Response(JSON.stringify({ error: "no" }), { status: 404 });
    });
    const settle = async () => {
      for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
    };
    const panel = await chartPanel({ symbol: "GLDM", state: {}, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
    ends.push(() => panel.stop());
    document.body.append(panel.el);
    await panel.show("GLDM");
    await settle();
    (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    ([...document.querySelectorAll(".order-at a")].find((a) => a.textContent?.startsWith("Interactive Brokers")) as HTMLAnchorElement).click();
    await settle();
    const limit = panel.el.querySelector('input[name="limit_price"]') as HTMLInputElement;
    limit.value = "31.80";
    limit.dispatchEvent(new Event("input", { bubbles: true }));
    const drag = (key: string, from: number, to: number) => {
      const tag = panel.el.querySelector(`.cv-mark[data-key="${key}"] .cv-mark-tag`) as HTMLElement;
      const at = (p: number) => ({ bubbles: true, clientY: (40 - p) * 30 });
      tag.dispatchEvent(new MouseEvent("pointerdown", at(from)));
      tag.dispatchEvent(new MouseEvent("pointermove", at(to)));
      if (how === "Escape") document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
      else tag.dispatchEvent(new MouseEvent(how, at(to)));
      tag.dispatchEvent(new MouseEvent("pointerup", at(to)));
    };
    drag("order", 31.8, 33);
    expect(limit.value).toBe("31.80");
    drag("working-41", 33.4, 33.1);
    expect(panel.el.querySelector('input[name="new_price"]')).toBeNull();
    expect((panel.el.querySelector("aside.obox") as HTMLElement).hidden, "Esc closed the drag, not the box").toBe(false);
    const lost = "The drag was interrupted: the line is back where it was; nothing was filled in.";
    expect([...panel.el.querySelectorAll(".ob-cut")].map((e) => e.textContent)).toEqual(how === "Escape" ? [] : [lost, lost]);
    expect(posts).toEqual([]);
  });
});

describe("the server's stops on the main chart", () => {
  it("paper and LIVE rows of the shown stock, from the two ticket reads, while Alpaca is picked", async () => {
    const x = await open("alpaca", { paper: [row(), row({ id: 9, symbol: "SPY" })], live: [row({ mode: "live", id: 8 })] });
    expect(x.keys().sort()).toEqual(["xl-live-8-stop", "xl-live-8-target", "xl-paper-7-stop", "xl-paper-7-target"]);
    setActiveBroker("webull", { syncChart: false });
    expect(x.keys()).toEqual([]);
    const n = x.reads();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(x.reads(), "nothing is read for lines that are not drawn").toBe(n);
    setActiveBroker("alpaca", { syncChart: false });
    await vi.advanceTimersByTimeAsync(50);
    expect(x.keys().length).toBe(4);
    x.co.stop();
    expect(x.keys()).toEqual([]);
    const m = x.reads();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(x.reads()).toBe(m);
  });

  it("a read that fails, or comes without its list, takes no line away; an empty list does", async () => {
    const x = await open("alpaca", { paper: [row()] });
    const drawn = ["xl-paper-7-stop", "xl-paper-7-target"];
    x.book.paper = null;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(x.keys().sort()).toEqual(drawn);
    x.book.down = true;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(x.keys().sort()).toEqual(drawn);
    x.book.down = false;
    x.book.paper = [];
    await vi.advanceTimersByTimeAsync(10_000);
    expect(x.keys()).toEqual([]);
  });

  it("another broker's chart reads nothing at Alpaca's ticket", async () => {
    const x = await open("webull", { paper: [row()] });
    expect([x.keys(), x.calls]).toEqual([[], []]);
  });

  it("a drag moves it through the server and reads the ticket again; a price tick repaints without losing it", async () => {
    const x = await open("alpaca", { paper: [row()] });
    x.answers.push({ moved: true, exit: row({ version: 4, stop: { kind: "price", value: "34.00", price: "34.00" } }) });
    const n = x.reads();
    x.drag("xl-paper-7-stop", 35, 34, "pointerup");
    await vi.advanceTimersByTimeAsync(50);
    expect(x.calls.filter((c) => c.method === "POST")).toEqual([{ method: "POST", path: "/api/alpaca/exits/move", body: { id: 7, version: 3, which: "stop", price: "34.00" } }]);
    expect(x.reads()).toBe(n + 1);
    x.co.refresh();
    expect(x.line("xl-paper-7-stop")!.querySelector(".cv-mark-tag")!.textContent).toBe("34.00");
  });

  it("its question has a place of its own: a cancel's question neither takes it nor is taken by it", async () => {
    const x = await open("alpaca", { paper: [row()] }, [{ id: 41, symbol: "SCHX", side: "SELL", qty: 5, filled: 0, price: 36, kind: "LIMIT", status: "WORKING" }]);
    x.answers.push({ moved: false, why: "would_sell", words: "", exit: row({ bid: "35.55" }) });
    x.drag("xl-paper-7-stop", 35, 35.6, "pointerup");
    await vi.advanceTimersByTimeAsync(50);
    expect(x.banner.textContent).toContain("SCHX is 35.55. A stop at 35.60 sells 100 now at about 35.55. Sell now?");
    const key = x.keys().find((k) => k.startsWith("w-"))!;
    x.drag(key, 36, 37, "pointerup");
    expect(x.banner.textContent).toContain("Sell now?");
    expect(x.banner.textContent).toContain("37.00");
    ([...x.banner.querySelectorAll("button")].find((b) => b.textContent === "Keep the old stop") as HTMLButtonElement).click();
    expect(x.banner.textContent).not.toContain("Sell now?");
    expect(x.banner.textContent).toContain("37.00");
  });

  it("an order sent or cancelled on this page: the rows are read again", async () => {
    const x = await open("alpaca", { paper: [] });
    const n = x.reads();
    x.book.paper = [row()];
    emitOrdersChanged();
    await vi.advanceTimersByTimeAsync(50);
    expect(x.reads()).toBe(n + 2);
    expect(x.keys().length).toBe(2);
  });
});

describe("Webull's stops on the main chart", () => {
  const wrow = (x: Partial<SentRow> = {}) => row({ account: "W1", ...x });

  it("while Webull is picked: both modes, only the picked account's, each line with its account; Alpaca's are not read", async () => {
    wbook = { paper: [wrow(), wrow({ id: 8, account: "W2", target: null, stop: { kind: "price", value: "34.00", price: "34.00" } })], live: [wrow({ id: 9, mode: "live", target: null })] };
    const x = await open("webull", { paper: [row({ id: 70 })] });
    expect(x.keys().sort()).toEqual(["xl-webull-live-9-stop", "xl-webull-paper-7-stop", "xl-webull-paper-7-target"]);
    expect(x.line("xl-webull-paper-7-stop")!.textContent).toContain("…\u2060W1");
    expect(x.calls).toEqual([]);
    setSavedAccountForBroker("webull", "webull:paper:W2");
    await vi.advanceTimersByTimeAsync(50);
    // The LIVE ticket keeps its own first account: the one picked is a paper one.
    expect(x.keys().sort()).toEqual(["xl-webull-live-9-stop", "xl-webull-paper-8-stop"]);
    expect(wcalls).toContain("/api/webull/ticket?account_id=W2");
    setActiveBroker("alpaca", { syncChart: false });
    await vi.advanceTimersByTimeAsync(50);
    expect(x.keys().sort()).toEqual(["xl-paper-70-stop", "xl-paper-70-target"]);
    const n = wcalls.length;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(wcalls.length).toBe(n);
  });

  it("past the chart's prices, the edge names the account too", async () => {
    wbook = { paper: [], live: [wrow({ mode: "live", target: null, stop: { kind: "price", value: "28.00", price: "28.00" } })] };
    const x = await open("webull");
    expect(x.line("xl-webull-live-7-stop")!.hidden).toBe(true);
    expect([...document.querySelectorAll(".cv-edge")].map((e) => e.textContent)).toEqual([expect.stringMatching(/^LIVE · Stop 28\.00 below · …\u2060W1$/)]);
  });

  it("a drag moves it through Webull's own path", async () => {
    wbook.paper = [wrow()];
    const x = await open("webull");
    x.answers.push({ moved: true, exit: wrow({ version: 4, stop: { kind: "price", value: "34.00", price: "34.00" } }) });
    x.drag("xl-webull-paper-7-stop", 35, 34, "pointerup");
    await vi.advanceTimersByTimeAsync(50);
    expect(wcalls.filter((p) => p.includes("/exits/"))).toEqual(["/api/webull/exits/move"]);
    expect(x.calls).toEqual([]);
  });
});

describe("the chart draws the account the order ticket is on", () => {
  const me = {};
  const at = (broker: string, live: boolean, account: string | null, more = {}) => setTicketNow(me, { broker, live, account, ...more });
  const has = (key: string, avg: number, id: number) => {
    const [broker, mode] = key.split(":");
    return {
      key, broker, mode, live: mode === "live", label: key, kind: "stock", read: true, read_at: null, age_s: 1, stale: false, problem: null, available: 1, cash: 1, figures: [], pnls: [],
      positions: [{ symbol: "SCHX", qty: 10, avg, price: 36 }], positions_read: true, positions_src: "p",
      working: [{ id, symbol: "SCHX", side: "SELL", qty: 5, filled: 0, price: 36, kind: "LIMIT", status: "WORKING" }], working_read: true, orders: { working: 1, filled: 0, failed: 0, src: "o" }, view: "/", note: null,
    };
  };
  const all = (...accounts: any[]) => {
    document.body.append(moneyStrip());
    stripSees({ accounts, totals: [], shown: {} });
  };
  const marks = (x: { keys: () => string[] }) => x.keys().filter((k) => /^(pos|w)-/.test(k)).sort();
  afterEach(() => setTicketNow(me, null));

  it("Alpaca: only PAPER's position, orders and stops, then only LIVE's, and both again with no ticket open", async () => {
    const x = await open("alpaca", { paper: [row()], live: [row({ mode: "live", id: 8 })] });
    all(has("alpaca:paper", 35, 1), has("alpaca:live", 34, 2), has("webull:paper:W1", 33, 3));
    expect(marks(x)).toEqual(["pos-alpaca:live-SCHX", "pos-alpaca:paper-SCHX", "w-alpaca:live#2", "w-alpaca:paper#1"]);
    at("alpaca", false, "alpaca:paper");
    await vi.advanceTimersByTimeAsync(50);
    expect(marks(x)).toEqual(["pos-alpaca:paper-SCHX", "w-alpaca:paper#1"]);
    expect(x.keys().filter((k) => k.startsWith("xl-")).sort()).toEqual(["xl-paper-7-stop", "xl-paper-7-target"]);
    at("alpaca", true, "alpaca:live");
    await vi.advanceTimersByTimeAsync(50);
    expect(marks(x)).toEqual(["pos-alpaca:live-SCHX", "w-alpaca:live#2"]);
    expect(x.keys().filter((k) => k.startsWith("xl-")).sort()).toEqual(["xl-live-8-stop", "xl-live-8-target"]);
    setTicketNow(me, null);
    await vi.advanceTimersByTimeAsync(50);
    expect(marks(x).length).toBe(4);
  });

  it("the ticket's broker counts, whatever broker the page has picked", async () => {
    const x = await open("alpaca", { paper: [row()] });
    all(has("alpaca:paper", 35, 1), has("webull:paper:W1", 33, 3));
    at("webull", false, "webull:paper:W1");
    await vi.advanceTimersByTimeAsync(50);
    expect(marks(x)).toEqual(["pos-webull:paper:W1-SCHX", "w-webull:paper:W1#3"]);
    expect(x.keys().filter((k) => k.startsWith("xl-paper"))).toEqual([]);
  });

  it("one of two Webull accounts, its stops too; every one of that mode until the ticket has read its own", async () => {
    wbook = { paper: [row({ account: "W1", target: null }), row({ id: 8, account: "W2", target: null, stop: { kind: "price", value: "34.00", price: "34.00" } })], live: [row({ id: 9, mode: "live", account: "W1", target: null })] };
    const x = await open("webull");
    all(has("webull:paper:W1", 35, 1), has("webull:paper:W2", 34, 2), has("webull:live:W1", 33, 3));
    at("webull", false, null);
    await vi.advanceTimersByTimeAsync(50);
    expect(marks(x)).toEqual(["pos-webull:paper:W1-SCHX", "pos-webull:paper:W2-SCHX", "w-webull:paper:W1#1", "w-webull:paper:W2#2"]);
    at("webull", false, "webull:paper:W2");
    await vi.advanceTimersByTimeAsync(50);
    expect(marks(x)).toEqual(["pos-webull:paper:W2-SCHX", "w-webull:paper:W2#2"]);
    expect(x.keys().filter((k) => k.startsWith("xl-"))).toEqual(["xl-webull-paper-8-stop"]);
  });

  it("IBKR with its mode not read: nothing is left out", async () => {
    const x = await open("alpaca");
    all(has("ibkr:paper", 35, 1), has("ibkr:live", 34, 2));
    at("ibkr", false, null, { unread: true });
    await vi.advanceTimersByTimeAsync(50);
    expect(marks(x).length).toBe(4);
    at("ibkr", true, null);
    expect(marks(x)).toEqual(["pos-ibkr:live-SCHX", "w-ibkr:live#2"]);
  });
});

describe("the browser's old rule beside a server row", () => {
  it("is not drawn twice: each of stop and target only where the server has none", async () => {
    const both = await open("alpaca", { paper: [row()] });
    // Made after the chart: its price would set the target off.
    upsertQuasiRule(rule());
    expect(both.keys().filter((k) => k.startsWith("qs-"))).toEqual([]);
    setActiveBroker("webull", { syncChart: false });
    expect(both.keys().sort()).toEqual(["qs-sl-r1", "qs-tp-r1"]);
    expect(loadQuasiRules().length, "hidden, never deleted").toBe(1);
  });

  it("as another chart asks it", () => {
    upsertQuasiRule(rule());
    const keys = (r?: SentRow[]) => buildQuasiMarks("SCHX", r).map((m) => m.key);
    expect(keys()).toEqual(["qs-sl-r1", "qs-tp-r1"]);
    expect(keys([row({ target: null })])).toEqual(["qs-tp-r1"]);
    expect(keys([row({ stop: null })])).toEqual(["qs-sl-r1"]);
    expect(keys([row({ status: "ended" })])).toEqual(["qs-sl-r1", "qs-tp-r1"]);
    expect(keys([row({ symbol: "SPY" })])).toEqual(["qs-sl-r1", "qs-tp-r1"]);
  });
});
