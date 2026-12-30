import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { quickTradePanel } from "../src/panels/quicktrade";
import { orderEntryPanel } from "../src/panels/orderentry";
import { ordersPanel } from "../src/pages/workspace";
import { moneyStrip, stripSees } from "../src/money";
import { setActiveBroker, setSavedAccountForBroker, setSavedModeForBroker } from "../src/activeBroker";
import { evaluateQuasiRules, showQuasiAlertBanner, stageQuasiExit } from "../src/quasistops";
import { alpacaTicketPage } from "../src/pages/alpacaticket";
import { ORDER_DRAFT_EVENT, roundOrderPx } from "../src/chartOrders";
import { haltSays } from "../src/halts";
import { askTicket, setTicketNow, ticketNow, useTicket } from "../src/stageorder";
import { fillFor } from "./fill";
import { styles, wins } from "./csswins";

// Orders a helper puts in the ticket, judged by the body its Preview posts.

type T = "webull paper" | "webull live" | "alpaca paper" | "alpaca live" | "schwab live";
const ALL: T[] = ["webull paper", "webull live", "alpaca paper", "alpaca live", "schwab live"];
const PATH = Object.fromEntries(ALL.map((t) => [t, t === "schwab live" ? "/api/schwab/ticket/preview" : `/api/${t.replace(" paper", "").replace(" ", "/")}/preview`]));

const settle = async (n = 12) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

const held = (symbol: string, n: number) => ({ symbol, qty: String(n), free: String(n), avg_cost: "10", current_price: "12" });
const webull = (live: boolean, n = 5) => {
  const account_id = live ? "w9" : "w1";
  return {
    on: true, live, phase: "regular", accounts: [{ account_id, account_type: "CASH", label: account_id }],
    account: { account_id, label: account_id, buying_power: 50000, cash: 50000 },
    quote: { symbol: "SPY", bid: 11.9, ask: 12.1, price: 12 }, positions: [held("SPY", n)], positions_fresh: true, orders: [],
  };
};
const alpaca = (live: boolean, n = 5, phase = "regular") => ({
  on: true, mode: live ? "live" : "paper", phase, account: { number: "A1", masked: "…A1", key: live ? "KL" : "KP", buying_power: "50000", cash: "50000" },
  positions: [held("SPY", n)], positions_fresh: true, orders: [],
});
const schwab = (n = 5) => ({
  signed_in: true, phase: "regular", regular: true, accounts: [{ key: "a1", masked: "…111" }, { key: "a2", masked: "…222" }], account: { key: "a1", masked: "…111", cash: 50000, buying_power: 50000 },
  positions: [{ symbol: "SPY", shown: "SPY", asset: "EQUITY", long: n, short: 0, average: 10, market_value: 12 * n }], positions_fresh: true, working: [], today: [],
});
const ON = { on: true, keys: true, working: 0, set_at: null, src: "s" };
const world = (): Record<string, any> => ({
  "/api/webull/trading": ON, "/api/webull/live/trading": ON, "/api/alpaca/trading": ON, "/api/alpaca/live/trading": ON,
  "/api/webull/ticket": () => webull(false), "/api/webull/live/ticket": () => webull(true),
  "/api/alpaca/ticket": () => alpaca(false), "/api/alpaca/live/ticket": () => alpaca(true), "/api/schwab/ticket": () => schwab(),
  "/api/schwab/ticket/instrument": (p: string) => ({ symbol: ask(p), shown: ask(p), held: { long: 5, short: 0, working_sell: 0, free: 5 }, quote: { bid: 11.9, ask: 12.1, last: 12, age_s: 0, realtime: true } }),
  "/api/schwab/quote": { bid: 11.9, ask: 12.1, last: 12 },
  "/api/setup/ticket-guards": { stop_required: false, no_avg_down: false, default_risk_dollars: null, default_stop_offset: null },
  "/api/setup/accounts-shown": { shown: {} },
  ...Object.fromEntries(["webull", "webull/live", "alpaca", "alpaca/live"].map((b) => [`/api/${b}/end`, { ok: true }])),
  ...Object.fromEntries(ALL.slice(0, 4).map((t) => [PATH[t], { ok: true, ref: "r1", src: "s" }])),
  "/api/schwab/ticket/preview": { ok: true, preview: { confirm: "C1", what: "w", account: "…111", warns: [], rejects: [], reviews: [], alerts: [], accepts: [] }, notes: [], confirm_for: 60, src: "s" },
});
const ask = (p: string) => new URL(p, "http://x").searchParams.get("symbol") ?? "";

let calls: { method: string; path: string; body: any }[] = [];
let answers: Record<string, any> = {};
let stops: (() => void)[] = [];

beforeEach(() => {
  calls = [];
  answers = world();
  localStorage.setItem("schwab.account", "a1");
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const key = path.split("?")[0];
    const v = key in answers ? answers[key] : { error: "not in this test" };
    const a = fillFor(method, path, typeof v === "function" ? await v(path, body) : v, body);
    return new Response(JSON.stringify(a), { status: key in answers ? 200 : 404 });
  });
});
afterEach(() => {
  // Only a person's own tap on Send may arm, send or confirm.
  expect(calls.filter((c) => /\/(arm|send|confirm)$/.test(c.path))).toEqual([]);
  stops.splice(0).forEach((f) => f());
  document.body.append(moneyStrip());
  stripSees({ accounts: [], totals: [], shown: {} });
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  localStorage.clear();
  history.replaceState(null, "", "/");
});

const show = (el: HTMLElement) => (document.body.append(el), el);
const button = (el: ParentNode, words: string) => [...el.querySelectorAll("button")].find((b) => b.textContent?.trim().toLowerCase() === words.toLowerCase()) as HTMLButtonElement;
const form = () => document.querySelector(".qt-ticket form") as HTMLFormElement;
const field = (...names: string[]) => names.map((n) => form().elements.namedItem(n) as any).find(Boolean);
const said = (cls = ".qt-msg") => document.querySelector(cls)?.textContent ?? "";
const pill = (root: HTMLElement) => root.querySelector(".qt-mode")!.textContent;
const previews = () => calls.filter((c) => c.method === "POST" && c.path.endsWith("/preview"));
const put = (el: any, value: string) => {
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
};
const event = (name: string, detail: any) => window.dispatchEvent(new CustomEvent(name, { detail }));

/** Quick Trade open at a ticket, the way a person gets there. */
async function open(t: T, symbol = "QQQ") {
  const [broker, mode] = t.split(" ");
  setActiveBroker(broker as any, { syncChart: false });
  const root = show(document.createElement("div"));
  const qt = quickTradePanel(root, { symbol });
  stops.push(() => qt.stop());
  await settle();
  if (mode === "live" && broker !== "schwab") {
    button(root, "LIVE").click();
    await settle();
  } else if (mode === "paper" && (broker === "webull" || broker === "alpaca") && button(root, "PAPER")?.getAttribute("aria-pressed") !== "true") {
    button(root, "PAPER").click();
    await settle();
  }
  return { root, qt };
}
function feed(accounts: any[], shown: any = {}) {
  if (!document.querySelector(".money-acct")) document.body.append(moneyStrip());
  stripSees({ accounts, totals: [], shown });
}
const acct = (broker: string, live: boolean, over: any = {}) => ({
  key: `${broker.toLowerCase()}:${live ? "live" : "paper"}:${live ? "w9" : "w1"}`, broker, mode: live ? "live" : "paper", live, label: `${broker} ${live ? "REAL" : "PRACTICE"}`, kind: "stock",
  read: true, read_at: null, age_s: 1, stale: false, problem: null, available: 50000, cash: 50000, figures: [], pnls: [], positions: [], positions_read: true, positions_src: "p", working: [], working_read: true,
  orders: { working: 0, filled: 0, failed: 0, src: "o" }, view: "/", note: null, ...over,
});

const pickSide = (side: string) => ([...form().querySelectorAll<HTMLInputElement>('input[name="side"]')].find((r) => r.value.toUpperCase() === side)!.click());
/** What a person had typed before the helper came. */
function typed(side: string) {
  put(field("symbol"), "QQQ");
  pickSide(side);
  if (field("notional")) put(field("notional"), "25");
  put(field("qty", "quantity"), "7");
  put(field("limit_price", "limit"), "1.23");
}
const ticket = () => ({
  symbol: field("symbol").value, side: field("side").value, size: field("qty", "quantity").value, dollars: field("notional")?.value, unit: form().dataset.unit,
  type: field("order_type").value, price: field("limit_price", "limit").value, session: field("session")?.value, duration: field("duration")?.value,
});
/** The ask posts no Preview, leaves the ticket as it was and says why. */
async function refused(ask: () => void, why: RegExp, where?: string) {
  const before = ticket();
  ask();
  await settle();
  expect(previews()).toEqual([]);
  expect(ticket()).toEqual(before);
  expect(said(where)).toMatch(why);
}
/** The one Preview posted, as the order it asks for. */
function posted(t: T) {
  const p = previews();
  expect(p.map((c) => c.path)).toEqual([PATH[t]]);
  const b = p[0].body.ticket ?? p[0].body;
  expect([b.notional, b.percent]).toEqual([undefined, undefined]);
  return { symbol: b.symbol, side: b.side.toUpperCase(), size: Number(b.qty ?? b.quantity), type: b.order_type.toUpperCase(), price: b.limit_price ?? b.limit ? Number(b.limit_price ?? b.limit) : null, hours: b.session || "regular", tif: b.duration ?? "DAY" };
}

const LIMIT = { symbol: "SPY", side: "BUY", qty: 3, orderType: "limit", limitPrice: 11.5, stopPrice: null, tif: "DAY", session: "regular" };
const MARKET = { ...LIMIT, orderType: "market", limitPrice: null };
const wanted = (o: any) => ({ symbol: o.symbol, side: o.side, size: o.qty, type: o.orderType.toUpperCase(), price: o.limitPrice, hours: o.session, tif: o.tif });
const each = (why: RegExp, but: T[] = []) => Object.fromEntries(ALL.filter((t) => !but.includes(t)).map((t) => [t, why])) as Partial<Record<T, RegExp>>;

// An ask, and the tickets that must refuse it with what they say. Every other ticket previews exactly it.
const ASKS: [string, any, Partial<Record<T, RegExp>>][] = [
  ["a limit", LIMIT, {}],
  ["a market SELL", { ...MARKET, side: "SELL" }, {}],
  ["a market BUY", MARKET, {}],
  ["an extended limit", { ...LIMIT, session: "extended" }, { "schwab live": /hours|extended|regular/i }],
  ["an overnight limit", { ...LIMIT, session: "overnight" }, { "schwab live": /hours|overnight|regular/i }],
  ["an extended market", { ...MARKET, side: "SELL", session: "extended" }, each(/market|limit|hours/i)],
  ["a GTC limit", { ...LIMIT, tif: "GTC" }, each(/gtc|day|market/i, ["schwab live"])],
  ["a stop", { ...MARKET, side: "SELL", orderType: "stop", stopPrice: 11 }, each(/stop/i)],
  ["a trail", { ...MARKET, side: "SELL", orderType: "trail", stopPrice: 1 }, each(/trail|stop/i)],
  ["part of a share at a limit", { ...LIMIT, qty: 1.5 }, each(/market|part|fraction|whole/i)],
];
const rows = (asks = ASKS) => asks.flatMap(([name, order, no]) => ALL.map((t) => [name, t, order, no[t]] as [string, T, any, RegExp | undefined]));

describe("Quick Trade remembers the last trading mode (LIVE or PAPER)", () => {
  it.each(["webull", "alpaca"] as const)("%s: opens on saved LIVE mode and previews against the live route", async (b) => {
    const name = b === "webull" ? "Webull" : "Alpaca";
    const paper = acct(name, false, { hidden: true });
    const live = acct(name, true, { positions: [{ symbol: "SPY", qty: 8, avg: 10, price: 12 }] });
    localStorage.setItem(`station.qt.mode.${b}`, "live");
    localStorage.setItem(`station.activeAcct.${b}`, live.key);
    feed([paper, live], { accounts: [paper.key] });
    setActiveBroker(b, { syncChart: false });
    const root = show(document.createElement("div"));
    const qt = quickTradePanel(root, { symbol: "QQQ" });
    stops.push(() => qt.stop());
    feed([paper, live], { accounts: [paper.key] });
    await settle();
    expect(pill(root)).toMatch(/real|live/i);
    typed("BUY");
    button(form(), "Preview").click();
    await settle();
    expect(previews().map((c) => c.path)).toEqual([PATH[`${b} live`]]);
  });

  it("a LIVE tap lasts over a broker switch, back, and reopening Quick Trade until switched to PAPER", async () => {
    const { root, qt } = await open("webull live");
    const pick = (b: string) => (root.querySelector<HTMLElement>(`button[data-broker="${b}"]`)!.click(), settle());
    expect(pill(root)).toMatch(/real|live/i);
    await pick("alpaca");
    expect(pill(root)).toMatch(/alpaca.*paper/i);
    await pick("webull");
    expect(pill(root)).toMatch(/webull.*(real|live)/i);
    qt.stop();
    root.remove();
    // Reopening Quick Trade without clicking PAPER stays on LIVE
    const root2 = show(document.createElement("div"));
    const qt2 = quickTradePanel(root2, { symbol: "QQQ" });
    stops.push(() => qt2.stop());
    await settle();
    expect(pill(root2)).toMatch(/real|live/i);
    // Switching back to PAPER persists too
    button(root2, "PAPER").click();
    await settle();
    qt2.stop();
    root2.remove();
    const root3 = show(document.createElement("div"));
    const qt3 = quickTradePanel(root3, { symbol: "QQQ" });
    stops.push(() => qt3.stop());
    await settle();
    expect(pill(root3)).toMatch(/paper/i);
  });

  it.each([["webull", "alpaca"], ["alpaca", "webull"]] as const)("a %s ticket on PAPER stays there when an account of %s is picked, whatever another ticket was put on", async (mine, other) => {
    const { root } = await open(`${mine} paper`);
    expect(pill(root)).toMatch(/paper/i);
    // Another ticket's tap on LIVE is what the next one opens on; this one is not touched.
    setSavedModeForBroker(mine, "live");
    for (const m of ["live", "paper"]) {
      setSavedAccountForBroker(other, `${other}:${m}:X1`);
      await settle();
      expect(pill(root)).toMatch(/paper/i);
    }
    // Its own broker's LIVE account, picked by hand, does move it.
    setSavedAccountForBroker(mine, `${mine}:live:X2`);
    await settle();
    expect(pill(root)).toMatch(/real|live/i);
  });

  it("a pressed LIVE is solid red", async () => {
    const css = await styles();
    const { root } = await open("webull live");
    expect(button(root, "LIVE").getAttribute("aria-pressed")).toBe("true");
    expect([wins(css, button(root, "LIVE"), "background"), wins(css, button(root, "LIVE"), "color")]).toEqual(["var(--red-solid)", "var(--white)"]);
    expect(wins(css, button(root, "PAPER"), "background")).not.toBe("var(--red-solid)");
  });

  it.each([["webull", "being read"], ["webull", "not known"], ["alpaca", "being read"], ["alpaca", "not known"]] as const)("%s: a pressed LIVE is solid red also while its mode is %s", async (broker, how) => {
    const css = await styles();
    const { root } = await open(`${broker} paper`);
    const looks = (b: string) => ["background", "color"].map((p) => wins(css, button(root, b), p));
    // The pressed PAPER is blue.
    expect(looks("PAPER")[1]).toBe("var(--cyan)");
    let answer = (_: any) => {};
    answers[`/api/${broker}/live/trading`] = how === "being read" ? () => new Promise((r) => (answer = r)) : { error: "down" };
    button(root, "LIVE").click();
    await settle();
    expect(root.querySelector(".qt-compact")!.classList.contains("is-live")).toBe(false);
    expect(looks("LIVE")).toEqual(["var(--red-solid)", "var(--white)"]);
    // Left open, the read runs out seconds later and takes a later test's right to act away.
    answer(ON);
    await settle();
  });

  it.each([
    ["another broker", "alpaca paper", "/api/alpaca/ticket", () => alpaca(false, 9), 'button[data-broker="alpaca"]'],
    ["LIVE", "webull live", "/api/webull/live/ticket", () => webull(true, 9), ".qt-live-btn"],
  ] as const)("after a switch to %s, no size comes from the old ticket's position", async (_n, to, path, view, tap) => {
    const { root } = await open("webull paper", "SPY");
    let give = () => {};
    answers[path] = () => new Promise((r) => (give = () => r(view())));
    root.querySelector<HTMLElement>(tap)!.click();
    await settle();
    event("station:quick-sell", { fraction: 1, symbol: "SPY" });
    await settle();
    expect(ticket().size).not.toBe("5");
    expect(previews()).toEqual([]);
    answers[path] = view;
    give();
    await settle();
    calls = [];
    event("station:quick-sell", { fraction: 1, symbol: "SPY" });
    await settle();
    expect(posted(to)).toMatchObject({ side: "SELL", size: 9 });
  });
});

describe("a staged order is the order asked for, or nothing changes and why is said", () => {
  it.each(rows())("%s by event at %s", async (_name, t, order, no) => {
    await open(t);
    typed(order.side === "BUY" ? "SELL" : "BUY");
    const d: any = { ...order, runPreview: true, results: [] };
    let told: any[] = [];
    const stage = () => (event("station:orderentry-stage", d), (told = [...d.results]));
    if (no) await refused(stage, no);
    else {
      stage();
      await settle();
      expect(posted(t)).toEqual(wanted(order));
    }
    expect(told, "answered before the event returned").toEqual([{ ok: !no, words: expect.stringMatching(no ?? /\w/) }]);
  });

  const pickable = rows(ASKS.filter(([n]) => !/stop|trail/.test(n))).filter(([n, t]) => !/GTC/.test(n) || t === "schwab live");
  it.each(pickable)("%s by Order Entry's Preview Order at %s", async (_name, t, order, no) => {
    await open(t);
    typed(order.side === "BUY" ? "SELL" : "BUY");
    const oe = entry("SPY");
    enter(oe, order);
    if (no) return refused(() => button(oe, "Preview Order").click(), no, ".oe-msg");
    button(oe, "Preview Order").click();
    await settle();
    expect(posted(t)).toEqual(wanted(order));
  });

  it("dry only checks; a target that is not the ticket showing is refused; results is made when missing", async () => {
    await open("webull paper");
    typed("SELL");
    const before = ticket();
    const tell = (over: any) => {
      const d: any = { ...LIMIT, runPreview: true, ...over };
      event("station:orderentry-stage", d);
      return d.results?.map((r: any) => r.ok);
    };
    const here = { broker: "webull", live: false };
    expect(tell({ dry: true })).toEqual([true]);
    expect(tell({ dry: true, orderType: "stop", stopPrice: 11 })).toEqual([false]);
    for (const target of [{ ...here, live: true }, { ...here, broker: "alpaca" }, { ...here, account: "another" }]) expect(tell({ target })).toEqual([false]);
    await settle();
    expect(previews()).toEqual([]);
    expect(ticket()).toEqual(before);
    expect(tell({ target: here })).toEqual([true]);
    await settle();
    expect(posted("webull paper")).toEqual(wanted(LIMIT));
  });
});

const sale = (over: any = {}) => ({ symbol: "SPY", side: "SELL", qty: 4, limitPrice: 11.55, reason: "Stop", ruleId: "r1", ...over });
const rule = (qty: number): any => ({
  id: "r1", symbol: "SPY", side: "LONG", qty, entryPrice: 12, stopMode: "price", stopValue: 11.6, targetMode: "none", targetValue: 0, sessions: { regular: true, pre: true, post: true, overnight: true },
  limitOffsetType: "cents", limitOffsetValue: 5, triggerSource: "last", state: "triggered", triggerPrice: 11.6, triggerReason: "Stop", exitLimitPrice: 11.55, createdAt: 1, updatedAt: 1,
});
/** The body, pressing Preview only when the helper did not. */
async function previewed(t: T) {
  await settle();
  if (!previews().length) button(form(), "Preview").click();
  await settle();
  return posted(t);
}

describe("an app-side stop's exit", () => {
  it.each(ALL.flatMap((t) => [[t, "event"], [t, "Stage Exit tap"]] as [T, string][]))("at %s by %s", async (t, how) => {
    await open(t);
    typed("BUY");
    if (how === "event") event("jz:quasistops:stage", sale());
    else {
      showQuasiAlertBanner(rule(4));
      button(document, "Stage Exit").click();
    }
    expect(said()).toMatch(/SPY/);
    const market = t === "alpaca live";
    if (market) expect(said()).toMatch(/MARKET/);
    if (market) expect(said()).not.toMatch(/LMT/);
    expect(await previewed(t)).toEqual({ symbol: "SPY", side: "SELL", size: 4, type: market ? "MARKET" : "LIMIT", price: market ? null : 11.55, hours: "regular", tif: "DAY" });
  });

  it.each([
    ["paper", "regular", "SELL 4 SPY LMT 11.55"], ["live", "regular", "SELL 4 SPY MARKET"],
    ["paper", "post", "SELL 4 SPY LMT 11.55"], ["live", "post", "SELL 4 SPY LMT 11.55"],
  ] as const)("on Alpaca's own %s page, with no Quick Trade, in %s: %s", async (mode, phase, words) => {
    answers[`/api/alpaca${mode === "live" ? "/live" : ""}/ticket`] = () => alpaca(mode === "live", 5, phase);
    await alpacaTicketPage(show(document.createElement("div")), { mode });
    await settle();
    expect(stageQuasiExit(rule(4))).toEqual({ ok: true, words });
  });

  it("part of a share at Schwab is refused, and the tap writes nothing of its own", async () => {
    await open("schwab live");
    typed("BUY");
    showQuasiAlertBanner(rule(1.5));
    await refused(() => button(document, "Stage Exit").click(), /market|part|fraction|whole/i);
  });
});

describe.each(["alpaca paper", "alpaca live"] as T[])("part of a share held at %s", (t) => {
  const holds = (n: number, phase: string) => (answers[PATH[t].replace("preview", "ticket")] = () => alpaca(t === "alpaca live", n, phase));
  const asks: [string, () => void, number][] = [
    ["quick sell", () => event("station:quick-sell", { fraction: 1, symbol: "SPY" }), 11.9],
    ["a stop's exit", () => event("jz:quasistops:stage", sale({ qty: 9 })), 11.55],
  ];
  const outside: [string, string][] = [["pre", "extended"], ["post", "extended"], ["night", "overnight"]];

  it.each(asks.flatMap((a) => outside.map(([phase, hours]) => [a[0], phase, hours, a[1], a[2]] as const)))("%s of 5.42 in %s: 5 at a limit, %s, and what stays is said", async (_n, phase, hours, sell, price) => {
    holds(5.42, phase);
    await open(t, "SPY");
    sell();
    await settle();
    expect(said()).toContain("0.42 share stays: it can only be sold in regular hours.");
    const b = await previewed(t);
    expect(b).toMatchObject({ symbol: "SPY", side: "SELL", size: 5, type: "LIMIT", price, hours });
  });

  it.each(asks)("%s of 0.42 outside regular hours asks for nothing and says why", async (_n, sell) => {
    holds(0.42, "post");
    await open(t, "SPY");
    await refused(sell, /0\.42 share can't be sold now: outside regular hours only whole shares sell/);
  });

  it.each(asks)("%s of 5.42 in regular hours sells all of it at MARKET", async (_n, sell) => {
    holds(5.42, "regular");
    await open(t, "SPY");
    sell();
    expect(await previewed(t)).toMatchObject({ side: "SELL", size: 5.42, type: "MARKET", price: null, hours: "regular" });
  });

  it("a stop's exit with every share in a working sale asks for nothing and says so", async () => {
    answers[PATH[t].replace("preview", "ticket")] = () => ({ ...alpaca(t === "alpaca live"), positions: [{ ...held("SPY", 5), free: "0" }] });
    await open(t, "SPY");
    await refused(() => event("jz:quasistops:stage", sale()), /All your SPY is in a sale already working/);
  });

  it("a rule for 1 share with 0.42 free never asks for 1", async () => {
    holds(0.42, "regular");
    await open(t, "SPY");
    event("jz:quasistops:stage", sale({ qty: 1 }));
    expect(said()).toContain("Only 0.42 free to sell.");
    expect(await previewed(t)).toMatchObject({ size: 0.42, type: "MARKET" });
  });

  it("whole shares outside regular hours go at a limit, in the hours the ticket shows", async () => {
    holds(5, "post");
    await open(t, "SPY");
    event("jz:quasistops:stage", sale());
    expect(await previewed(t)).toEqual({ symbol: "SPY", side: "SELL", size: 4, type: "LIMIT", price: 11.55, hours: "extended", tif: "DAY" });
  });
});

describe("quick sell", () => {
  it.each(ALL.flatMap((t) => [[t, 0.5, 5, 2], [t, 1, 5, 5], [t, 0.5, 1, 1]] as [T, 0.5 | 1, number, number][]))("at %s, %f of %i is %i", async (t, fraction, have, size) => {
    Object.assign(answers, { "/api/webull/ticket": () => webull(false, have), "/api/webull/live/ticket": () => webull(true, have), "/api/alpaca/ticket": () => alpaca(false, have), "/api/alpaca/live/ticket": () => alpaca(true, have), "/api/schwab/ticket": () => schwab(have) });
    // Another account of the same broker holds more: never its size.
    if (t === "schwab live") feed([acct("Schwab", true, { key: "schwab:a2", positions: [{ symbol: "SPY", qty: 40 }] }), acct("Schwab", true, { key: "schwab:a1", positions: [{ symbol: "SPY", qty: have }] })]);
    await open(t);
    typed("BUY");
    event("station:quick-sell", { fraction, symbol: "SPY" });
    const b = await previewed(t);
    expect(b).toMatchObject({ symbol: "SPY", side: "SELL", size, hours: "regular", tif: "DAY" });
    if (b.type !== "MARKET") expect(b.price).toBeGreaterThan(0);
    if (b.type !== "MARKET" && t !== "schwab live") expect(b.price, "the bid, not what the position is valued at").toBe(11.9);
    if (t === "alpaca live") expect(b.type).toBe("MARKET");
    // Alpaca's own quote is a price for an Alpaca order only.
    if (!t.startsWith("alpaca")) expect(calls.filter((c) => c.path.includes("for=alpaca"))).toEqual([]);
  });

  describe.each(["alpaca paper", "alpaca live"] as T[])("of whole shares at %s", (t) => {
    const sell = (fraction = 1) => event("station:quick-sell", { fraction, symbol: "SPY" });
    const quotes = () => calls.filter((c) => /^\/api\/schwab\/quote.*for=alpaca/.test(c.path));
    /** The ticket on shares at a limit, in these hours. */
    async function limited(phase: string, symbol = "SPY") {
      answers[PATH[t].replace("preview", "ticket")] = () => alpaca(t === "alpaca live", 5, phase);
      await open(t, symbol);
      if (phase === "regular") {
        form().querySelector<HTMLElement>('[data-unit="shares"]')!.click();
        put(field("order_type"), "limit");
      }
      calls = [];
    }

    it.each([["regular", "regular"], ["post", "extended"]])("in %s its limit is the bid of a quote read on the tap", async (phase, hours) => {
      await limited(phase);
      answers["/api/schwab/quote"] = { bid: 11.42, ask: 11.6, last: 11.5 };
      sell();
      expect(await previewed(t)).toMatchObject({ side: "SELL", size: 5, type: "LIMIT", price: 11.42, hours });
      expect(quotes()).toHaveLength(1);
    });

    it.each([
      ["regular", { problem: "Schwab is signed out" }, /type its limit or pick MARKET, then sell again/],
      ["post", { bid: 11.42, ask: 11.6, last: 11.5, age_s: 40 }, /type its limit, then sell again/],
      ["post", { bid: 0, ask: 11.6, last: 11.5 }, /type its limit, then sell again/],
      ["night", { problem: "Schwab is signed out" }, /type its limit, then sell again/],
    ])("in %s with no fresh bid it asks for a limit, and never takes the account's own value", async (phase, quote, why) => {
      await limited(phase);
      answers["/api/schwab/quote"] = quote;
      await refused(sell, why);
    });

    it("with Schwab silent its limit is Alpaca's own bid", async () => {
      await limited("post");
      answers["/api/schwab/quote"] = (p: string) => (p.includes("&for=alpaca") ? { bid: 11.37, ask: 11.6, last: 11.5, src: "Alpaca's quotes" } : { problem: "Schwab is signed out" });
      sell();
      expect(await previewed(t)).toMatchObject({ size: 5, type: "LIMIT", price: 11.37 });
    });

    it("overnight, with Schwab's quote too old, its limit is Webull's overnight bid", async () => {
      await limited("night");
      answers["/api/schwab/quote"] = { bid: 11.9, ask: 12.1, last: 12, age_s: 20_000 };
      answers["/api/webull/quotes"] = { quotes: [{ symbol: "SPY", bid: 11.9, ask: 12.1, last: 12, overnight_bid: 11.31, overnight_ask: 11.5, overnight_last: 11.4, overnight_trade_ms: Date.now() }] };
      sell();
      expect(await previewed(t)).toMatchObject({ size: 5, type: "LIMIT", price: 11.31, hours: "overnight" });
    });

    it("a limit typed for it is used when there is no bid", async () => {
      await limited("post");
      put(field("limit_price"), "11.20");
      answers["/api/schwab/quote"] = { problem: "Schwab is signed out" };
      sell();
      expect(await previewed(t)).toMatchObject({ size: 5, type: "LIMIT", price: 11.2 });
    });

    describe("while the bid is read", () => {
      let give = () => {};
      const slow = () => {
        // The price over the ticket asks for the same quote.
        const waiting: ((q: any) => void)[] = [];
        answers["/api/schwab/quote"] = () => new Promise((r) => void waiting.push(r));
        give = () => waiting.splice(0).forEach((r) => r({ bid: 11.42, ask: 11.6, last: 11.5 }));
      };

      it("another symbol shown: nothing is staged, and it is said", async () => {
        await limited("post");
        slow();
        sell();
        put(field("symbol"), "QQQ");
        const before = ticket();
        give();
        await settle();
        expect(ticket()).toEqual(before);
        expect(previews()).toEqual([]);
        expect(said()).toMatch(/The ticket changed while the bid for SPY was read: sell again/);
      });

      it("a Preview tapped meanwhile stays, and it is said", async () => {
        await limited("post");
        slow();
        sell();
        typed("BUY");
        put(field("symbol"), "SPY");
        put(field("limit_price"), "1.23");
        pickSide("SELL");
        button(form(), "Preview").click();
        await settle();
        const before = ticket();
        give();
        await settle();
        expect(ticket()).toEqual(before);
        expect(previews().map((c) => c.body)).toEqual([expect.objectContaining({ symbol: "SPY", qty: "7", limit_price: "1.23" })]);
        expect(said()).toMatch(/The ticket changed while the bid for SPY was read: sell again/);
      });

      it("an exit staged meanwhile stays", async () => {
        await limited("post");
        slow();
        sell();
        event("jz:quasistops:stage", sale());
        give();
        await settle();
        expect(ticket()).toMatchObject({ size: "4", price: "11.55" });
        expect(previews()).toEqual([]);
      });

      it("tapped again: only the last tap goes in", async () => {
        await limited("post");
        slow();
        sell();
        const first = give;
        sell(0.5);
        await settle();
        first();
        give();
        expect(await previewed(t)).toMatchObject({ size: 2, price: 11.42 });
      });
    });
  });

  it.each([
    ["LIVE", { broker: "webull", live: true, account: "w9" }, [/live|real/i, /paper/i]],
    ["another broker", { broker: "alpaca", live: false, account: "KP" }, [/alpaca/i, /webull/i]],
    ["another account", { broker: "webull", live: false, account: "another" }, [/account/i, /account|another/i]],
  ])("from %s while the ticket is Webull PAPER is refused, naming both", async (_n, from, words) => {
    const { root } = await open("webull paper");
    typed("BUY");
    await refused(() => event("station:quick-sell", { fraction: 1, symbol: "SPY", from }), words[0]);
    expect(said()).toMatch(words[1]);
    expect(pill(root)).toMatch(/paper/i);
  });

  it.each(["Order Entry", "Orders"])("%s: the paper row's 100% previews its size; the LIVE row's is refused", async (where) => {
    const has = (n: number) => ({ positions: [{ symbol: "SPY", qty: n, avg: 10, price: 12, value: 12 * n, pl: 2 * n }] });
    feed([acct("Webull", true, has(8)), acct("Webull", false, has(5))]);
    await open("webull paper");
    const p: any = where === "Orders" ? ordersPanel() : orderEntryPanel({ symbol: "SPY" });
    show(p.el);
    stops.push(() => p.stop());
    button(p.el, "Positions").click();
    const sell = (label: string) => button([...p.el.querySelectorAll("tr")].find((r: any) => r.textContent.includes(label)) as any, "100%").click();
    typed("BUY");
    await refused(() => sell("REAL"), /live|real/i);
    sell("PRACTICE");
    expect(await previewed("webull paper")).toMatchObject({ symbol: "SPY", side: "SELL", size: 5 });
  });
});

describe("a clicked price", () => {
  it.each(ALL)("at %s", async (t) => {
    await open(t);
    typed("BUY");
    const click = () => event("station:trade-price", { symbol: "QQQ", price: 11.42 });
    if (t === "alpaca live") {
      // It opens on dollars, which go at MARKET.
      await refused(click, /dollars.*MARKET/);
      form().querySelector<HTMLElement>('[data-unit="shares"]')!.click();
      put(field("qty"), "7");
    }
    click();
    expect(await previewed(t)).toMatchObject({ symbol: "QQQ", side: "BUY", size: 7, type: "LIMIT", price: 11.42 });
  });

  it("with a dollar size changes nothing and is said", async () => {
    await open("alpaca paper");
    typed("BUY");
    form().querySelector<HTMLElement>('[data-unit="dollars"]')!.click();
    put(field("notional"), "25");
    await refused(() => event("station:trade-price", { price: 11.42 }), /dollar/i);
  });
});

describe("a size unit left picked", () => {
  const helpers: [string, string, any, number][] = [
    ["a staged order", "station:orderentry-stage", { ...LIMIT, side: "SELL", runPreview: false }, 3],
    ["a stop's exit", "jz:quasistops:stage", sale(), 4],
    ["quick sell", "station:quick-sell", { fraction: 1, symbol: "SPY" }, 5],
  ];
  const left: [T, string][] = [["webull paper", "percent"], ["alpaca paper", "percent"], ["alpaca paper", "dollars"]];
  it.each(left.flatMap(([t, u]) => helpers.map((x) => [t, u, ...x] as const)))("%s %s: %s sends shares", async (t, unit, _n, name, detail, size) => {
    localStorage.setItem(`ticket.unit.${t.replace(" ", ".")}`, unit);
    await open(t);
    form().querySelector<HTMLElement>(`[data-unit="${unit}"]`)!.click();
    if (unit === "percent") put(field("percent"), "10");
    else put(field("notional"), "25");
    event(name, { ...detail });
    expect(await previewed(t)).toMatchObject({ symbol: "SPY", side: "SELL", size });
  });
});

function entry(symbol: string) {
  const oe = orderEntryPanel({ symbol });
  stops.push(() => oe.stop());
  return show(oe.el);
}
const box = (oe: HTMLElement, label: string) => oe.querySelector(`[aria-label="${label}"]`) as any;
function enter(oe: HTMLElement, o: any) {
  put(box(oe, "Side"), o.side);
  put(box(oe, "Order Type"), o.orderType);
  put(box(oe, "Trading Hours"), o.session);
  put(box(oe, "Time in Force"), o.tif);
  put(box(oe, "Quantity"), String(o.qty));
  if (o.limitPrice) put(box(oe, "Limit Price"), String(o.limitPrice));
}
const offers = (oe: HTMLElement, label: string, value: string) => [...box(oe, label).options].some((o: any) => o.value === value && !o.disabled);

describe("Order Entry", () => {
  it.each(["webull", "alpaca", "schwab"] as const)("%s: opens on Single with nothing ticked; Stop and Trail can't be picked, GTC only at Schwab", async (b) => {
    await open(b === "schwab" ? "schwab live" : `${b} paper`);
    const oe = entry("SPY");
    expect(box(oe, "Order Strategy").value).toBe("single");
    expect([box(oe, "Enable Stop-Loss").checked, box(oe, "Enable Take-Profit").checked]).toEqual([false, false]);
    expect(["limit", "market", "stop", "trail"].filter((v) => offers(oe, "Order Type", v))).toEqual(["limit", "market"]);
    expect(offers(oe, "Time in Force", "GTC")).toBe(b === "schwab");
  });

  it("at Alpaca LIVE all three trading hours can be picked, as on PAPER", async () => {
    await open("alpaca live");
    const oe = entry("SPY");
    expect(["regular", "extended", "overnight"].filter((v) => offers(oe, "Trading Hours", v))).toEqual(["regular", "extended", "overnight"]);
  });

  it("with a stop-loss and a take-profit ticked, stages the entry and says they are not sent to the broker", async () => {
    await open("webull paper");
    const oe = entry("SPY");
    for (const l of ["Enable Stop-Loss", "Enable Take-Profit"]) if (!box(oe, l).checked) box(oe, l).click();
    enter(oe, LIMIT);
    button(oe, "Preview Order").click();
    await settle();
    expect(posted("webull paper")).toEqual(wanted(LIMIT));
    expect(said(".oe-msg")).toMatch(/stop/i);
    expect(said(".oe-msg")).toMatch(/not (sent|at the broker)|never sent|n.t sent/i);
  });

  it("with no Quick Trade open says so, and never Staged", async () => {
    const oe = entry("SPY");
    enter(oe, LIMIT);
    button(oe, "Preview Order").click();
    await settle();
    expect(said(".oe-msg")).toMatch(/quick trade/i);
    expect(said(".oe-msg")).not.toMatch(/Staged/);
  });

  it.each(["webull", "alpaca"] as const)("%s: the header follows the ticket, not the live account", async (b) => {
    const name = b === "webull" ? "Webull" : "Alpaca";
    feed([acct(name, true), acct(name, false)]);
    const { root } = await open(`${b} paper`);
    const oe = entry("SPY");
    const head = () => oe.querySelector(".oe-meta")!.textContent;
    expect(head()).toMatch(/paper/i);
    expect(head()).not.toMatch(/live/i);
    button(root, "LIVE").click();
    await settle();
    expect(head()).toMatch(/live/i);
  });
});

describe("Risk $ sizing", () => {
  const SIZED: T[] = ["webull paper", "alpaca paper", "schwab live"];
  const size = () => field("qty", "quantity").value;
  const limit = (v: string) => put(field("limit_price", "limit"), v);
  const kind = (v: string) => put(field("order_type"), [...field("order_type").options].find((o: any) => o.value.toLowerCase() === v)!.value);

  it.each(SIZED.flatMap((t) => [[t, "typed"], [t, "put in by a helper"]] as [T, string][]))("%s: a size %s stays until the risk, stop or offset is edited", async (t, how) => {
    await open(t);
    pickSide("BUY");
    limit("10");
    put(field("stop_offset"), "0.50");
    put(field("risk_dollars"), "50");
    expect(size(), "setup: the sizer sizes").toBe("100");
    if (how === "typed") put(field("qty", "quantity"), "3");
    else event("station:orderentry-stage", { ...LIMIT, runPreview: false });
    await settle();
    expect(size(), "at once").toBe("3");
    const edits: [string, () => void][] = [
      ["limit", () => limit("11.60")], ["symbol", () => (put(field("symbol"), "IWM"), limit("11.60"))], ["type", () => (kind("market"), kind("limit"))],
      ["side", () => (pickSide("SELL"), pickSide("BUY"))], ["another field", () => put(field("session", "duration"), t === "schwab live" ? "GTC" : "extended")],
    ];
    for (const [what, edit] of edits) {
      edit();
      await settle(3);
      expect(size(), `after the ${what}`).toBe("3");
    }
    for (const [what, value, sized] of [["risk_dollars", "60", "120"], ["stop_offset", "0.20", "300"], ["stop_price", "11.00", "100"]]) {
      put(field("qty", "quantity"), "3");
      put(field(what), value);
      expect(size(), `after ${what}`).toBe(sized);
    }
    put(field("qty", "quantity"), "");
    limit("11.50");
    expect(size(), "emptied, then the limit").toBe("120");
  });

  it.each(SIZED)("%s: a helper's order previews its own size with Risk $ set", async (t) => {
    await open(t);
    put(field("stop_offset"), "0.50");
    put(field("risk_dollars"), "50");
    event("station:orderentry-stage", { ...LIMIT, runPreview: true });
    await settle();
    expect(posted(t)).toEqual(wanted(LIMIT));
  });

  it.each(SIZED)("%s: a SELL is never sized", async (t) => {
    await open(t);
    pickSide("SELL");
    put(field("qty", "quantity"), "7");
    limit("10");
    put(field("stop_offset"), "0.50");
    put(field("risk_dollars"), "50");
    put(field("stop_price"), "10.25");
    limit("10.05");
    await settle(3);
    expect(size()).toBe("7");
    put(field("qty", "quantity"), "");
    limit("10.00");
    await settle(3);
    expect(size()).toBe("");
  });
});

describe("the ticket and the words stay on one order, one symbol and one account", () => {
  const sell = (over: any = {}) => event("station:quick-sell", { fraction: 1, symbol: "SPY", ...over });
  const slowly = () => {
    let go = () => {};
    const wait = new Promise<void>((r) => (go = r));
    return { wait, go: () => go() };
  };

  it("two Quick Trades: Order Entry's order goes only in the one its header names", async () => {
    await open("webull live");
    const second = await open("webull paper");
    const oe = entry("SPY");
    const head = () => oe.querySelector(".oe-meta")!.textContent;
    expect(head()).toMatch(/paper/i);
    put(oe.querySelector('[aria-label="Quantity"]'), "3");
    put(oe.querySelector('[aria-label="Limit Price"]'), "11.50");
    button(oe, "Preview Order").click();
    await settle();
    expect(previews().map((c) => c.path)).toEqual([PATH["webull paper"]]);
    expect(said(".oe-msg")).toMatch(/is in the ticket: check its Preview/);
    second.qt.stop();
    await settle();
    expect(head(), "the other one is still open").toMatch(/live/i);
  });

  it("a stop's exit never goes in a chart's own order box", () => {
    const box = show(document.createElement("div"));
    box.innerHTML = '<form class="ticket ob-form"><input name="symbol" value="AAPL" readonly><select name="order_type"><option>limit</option></select><input name="shares"><input name="limit_price"></form>';
    const answer = stageQuasiExit({ id: "r", symbol: "SPY", side: "LONG", qty: 4, entryPrice: 12, exitLimitPrice: 11.5 } as any);
    expect(answer).toMatchObject({ ok: false, words: expect.stringMatching(/no order ticket is open/i) });
    expect([...box.querySelectorAll("input")].map((i) => i.value)).toEqual(["AAPL", "", ""]);
  });

  it("another Schwab account picked: nothing is sold by the old one's shares", async () => {
    localStorage.setItem("schwab.account", "a1");
    const late = slowly();
    answers["/api/schwab/ticket"] = async (p: string) => {
      if (new URL(p, "http://x").searchParams.get("account") !== "a2") return schwab(5);
      await late.wait;
      return { ...schwab(40), account: { key: "a2", masked: "…222", cash: 1, buying_power: 1 } };
    };
    feed([acct("Schwab", true, { key: "schwab:a1" }), acct("Schwab", true, { key: "schwab:a2" })]);
    const { root } = await open("schwab live", "SPY");
    put(field("order_type"), "MARKET");
    put(root.querySelector(".sw-acct-sel"), "a2");
    await settle();
    sell({ from: { broker: "schwab", live: true, account: "schwab:a1" } });
    sell();
    await settle();
    expect(previews()).toEqual([]);
    late.go();
    await settle();
    sell({ from: { broker: "schwab", live: true, account: "schwab:a2" } });
    await settle();
    expect(previews()[0].body).toMatchObject({ account: "a2", ticket: { symbol: "SPY", quantity: 40 } });
  });

  it("a limit typed for another symbol never prices a quick sell", async () => {
    const { qt } = await open("alpaca paper");
    put(field("limit_price"), "190");
    qt.show("SPY");
    sell();
    await settle();
    expect(posted("alpaca paper")).toMatchObject({ symbol: "SPY", side: "SELL", size: 5, price: 11.9 });
  });

  it.each(["webull paper", "webull live"] as T[])("%s with no quote: a quick sell asks for a limit or MARKET, as the position's last price can be the regular close", async (t) => {
    answers[t === "webull live" ? "/api/webull/live/ticket" : "/api/webull/ticket"] = () => ({ ...webull(t === "webull live"), quote: null });
    await open(t, "SPY");
    put(field("order_type"), "limit");
    put(field("limit_price"), "");
    sell();
    await settle();
    expect(previews()).toEqual([]);
    expect(said()).toMatch(/^No live price for SPY yet: type its limit or pick MARKET, then sell again\./);
    // Either way out works: the limit typed for it, or MARKET.
    put(field("limit_price"), "11.40");
    sell();
    await settle();
    expect(previews().pop()!.body).toMatchObject({ symbol: "SPY", side: "sell", qty: "5", limit_price: "11.40" });
    put(field("order_type"), "market");
    sell();
    await settle();
    expect(previews().pop()!.body).toMatchObject({ symbol: "SPY", side: "sell", order_type: "market", qty: "5" });
  });

  it("a quick sell takes the price now, not the limit of the sale before it or one typed for an earlier order", async () => {
    let at = 12;
    answers["/api/alpaca/ticket"] = () => ({ ...alpaca(false), positions: [held("SPY", at === 12 ? 10 : 5)] });
    answers["/api/schwab/quote"] = () => ({ bid: at, ask: at + 0.1, last: at });
    const { root } = await open("alpaca paper", "SPY");
    const reread = async () => {
      for (const b of ["webull", "alpaca"]) {
        root.querySelector<HTMLElement>(`button[data-broker="${b}"]`)!.click();
        await settle();
      }
    };
    sell({ fraction: 0.5 });
    await settle();
    expect(previews().pop()!.body).toMatchObject({ qty: "5", limit_price: "12.00" });
    at = 9;
    await reread();
    put(field("limit_price"), "12");
    sell();
    await settle();
    expect(previews().pop()!.body).toMatchObject({ qty: "5", limit_price: "9.00" });
  });

  it.each([["webull live", "webull paper"], ["webull paper", "webull live"]] as [T, T][])("opened %s then %s: a stop's exit and the sell key go in the one last used, and name it", async (first, second) => {
    const one = await open(first);
    await open(second);
    const words = (t: T) => new RegExp(`in the ticket at ${t.replace(/ (\w+)/, (_, m) => ` ${m.toUpperCase()}`)}`, "i");
    event("jz:quasistops:stage", sale());
    const shown = () => [...document.querySelectorAll(".qt-msg")].map((x) => x.textContent).join(" ");
    expect(shown()).toMatch(words(second));
    one.root.querySelector<HTMLInputElement>('input[name="symbol"]')!.focus();
    event("jz:quasistops:stage", sale());
    expect(shown()).toMatch(words(first));
    sell({ symbol: undefined });
    sell();
    await settle();
    expect(new Set(previews().map((c) => c.path))).toEqual(new Set([PATH[first]]));
  });

  it("a read that comes late does not make its ticket the one in use; using it does", () => {
    const [live, paper] = [{}, {}];
    setTicketNow(live, { broker: "webull", live: true });
    setTicketNow(paper, { broker: "webull", live: false });
    setTicketNow(live, { broker: "webull", live: true, account: "webull:live:w9" });
    expect(ticketNow()!.live).toBe(false);
    useTicket(live);
    expect(ticketNow()).toMatchObject({ live: true, account: "webull:live:w9" });
    for (const t of [live, paper]) setTicketNow(t, null);
  });

  it.each([
    ["alpaca paper", "/api/alpaca/ticket", () => ({ ...alpaca(false), whole: false, positions_fresh: false })],
    ["webull paper", "/api/webull/ticket", () => ({ ...webull(false), whole: false, positions_fresh: false })],
  ] as [T, string, () => any][])("%s: an exit waits, with its banner, until the account is read whole", async (t, path, half) => {
    const whole = answers[path];
    answers[path] = half;
    const { root } = await open(t);
    showQuasiAlertBanner(rule(4));
    await refused(() => button(document, "Stage Exit").click(), /not read its account yet/, ".qs-banner-told");
    answers[path] = whole;
    for (const b of ["schwab", t.split(" ")[0]]) {
      root.querySelector<HTMLElement>(`button[data-broker="${b}"]`)!.click();
      await settle();
    }
    button(document, "Stage Exit").click();
    await settle();
    expect(field("qty").value).toBe("4");
    expect(document.querySelector(".qs-banner")).toBeNull();
  });

  it.each([["webull live", "webull paper"], ["webull paper", "webull live"]] as [T, T][])("%s and %s open: a row's sell goes in its own ticket, and the other one says nothing", async (first, second) => {
    const one = await open(first);
    const two = await open(second);
    const from = (t: T) => ({ broker: t.split(" ")[0], live: t.endsWith("live") });
    for (const [t, me, other] of [[second, two, one], [first, one, two]] as const) {
      calls = [];
      const before = other.root.querySelector(".qt-msg")!.textContent;
      sell({ from: from(t) });
      await settle();
      expect(previews().map((c) => c.path)).toEqual([PATH[t]]);
      expect(me.root.querySelector(".qt-msg")!.textContent).toMatch(/Quick Sell 100%: SELL 5 SPY/);
      expect(other.root.querySelector(".qt-msg")!.textContent).toBe(before);
    }
  });

  it("a coin worth a small part of a cent: its stop, its exit and a clicked price keep their size", async () => {
    const coin = { ...rule(1000000), symbol: "SHIB/USD", state: "armed", entryPrice: 0.000025, stopMode: "price", stopValue: 0.00002, targetMode: "none", limitOffsetType: "cents", limitOffsetValue: 5, sessions: { regular: true, pre: true, post: true, overnight: true }, exitLimitPrice: undefined };
    localStorage.setItem("jz.quasistops.v1", JSON.stringify([coin]));
    expect(evaluateQuasiRules("SHIB/USD", { last: 0.0000234 }).triggered, "still above its stop").toEqual([]);
    const [hit] = evaluateQuasiRules("SHIB/USD", { last: 0.0000199 }).triggered;
    expect(hit.exitLimitPrice).toBe(0.0000197);
    showQuasiAlertBanner(hit);
    expect(document.querySelector(".qs-banner")!.textContent).toMatch(/@ 0\.0000199 · Exit SELL 1000000 LMT 0\.0000197/);
    await open("alpaca paper", "SHIB/USD");
    const oe = entry("SHIB/USD");
    event("station:trade-price", { symbol: "SHIB/USD", price: 0.000156 });
    expect([field("limit_price").value, oe.querySelector<HTMLInputElement>('[aria-label="Limit Price"]')!.value]).toEqual(["0.000156", "0.000156"]);
    expect([roundOrderPx(0.0000234, "SHIB/USD"), roundOrderPx(0.1234, "DOGE/USD"), roundOrderPx(98765.4321, "BTC/USD")]).toEqual([0.0000234, 0.1234, 98765.43]);
  });

  it("a price set for one symbol does not go out on the next", async () => {
    const { qt } = await open("webull paper", "SPY");
    const p = orderEntryPanel({ symbol: "SPY" });
    show(p.el);
    stops.push(() => p.stop());
    const limits = () => [field("limit_price").value, p.el.querySelector<HTMLInputElement>('[aria-label="Limit Price"]')!.value];
    event("station:trade-price", { symbol: "SPY", price: 511.5 });
    expect(limits()).toEqual(["511.50", "511.50"]);
    qt.show("SPY");
    p.show("SPY");
    expect(limits()).toEqual(["511.50", "511.50"]);
    qt.show("F");
    p.show("F");
    expect(limits()).toEqual(["", ""]);
  });

  it("a clicked price goes only in a ticket on its own symbol", async () => {
    await open("webull paper", "SPY");
    form().querySelector<HTMLElement>('button[data-asset="crypto"]')!.click();
    await settle();
    const d: any = { symbol: "SPY", price: 512.34 };
    event("station:trade-price", d);
    expect(field("limit_price").value).toBe("");
    expect(d.results).toMatchObject([{ ok: false, words: expect.stringMatching(/not SPY: the price 512\.34 was not used/) }]);
  });

  it("a Schwab draft filled in the ticket names its symbol, and that one's clicks go in", async () => {
    answers["/api/schwab/ticket"] = () => ({ ...schwab(), drafts: [{ id: 3, symbol: "F", side: "BUY", quantity: 10, order_type: "LIMIT", limit_price: "9.50", duration: "DAY", words: "BUY 10 F LIMIT 9.50" }] });
    const { root, qt } = await open("schwab live", "SPY");
    button(root, "Fill ticket").click();
    await settle();
    expect(qt.currentSymbol()).toBe("F");
    event("station:trade-price", { symbol: "SPY", price: 512.34 });
    expect(field("limit").value).toBe("9.50");
    event("station:trade-price", { symbol: "F", price: 9.41 });
    expect(field("limit").value).toBe("9.41");
  });

  it.each(["webull paper", "alpaca paper", "alpaca live", "schwab live"] as T[])("%s: a new symbol empties the limit and leaves Track price on", async (t) => {
    const { root, qt } = await open(t, "SPY");
    if (t === "alpaca live") {
      form().querySelector<HTMLElement>('[data-unit="shares"]')!.click();
      put(field("order_type"), "limit");
    }
    put(field("limit_price", "limit"), "190");
    button(root, "Track price").click();
    await settle();
    expect(field("limit_price", "limit").value, "setup: a price for SPY is in the box").not.toBe("");
    qt.show("QQQ");
    expect(field("limit_price", "limit").value).toBe("");
    expect(button(root, "Track: ON")).toBeTruthy();
  });

  it("a price that followed one stock is not left for the next", async () => {
    const { root, qt } = await open("schwab live", "SPY");
    button(root, "Track price").click();
    await settle();
    expect(field("limit").value, "setup: it follows SPY").toMatch(/^1[12]\./);
    qt.show("QQQ");
    expect(field("limit").value).toBe("");
  });

  it("a MARKET order put in the ticket takes the old symbol's limit out", async () => {
    await open("webull paper", "QQQ");
    put(field("limit_price"), "230");
    event("station:orderentry-stage", { ...MARKET });
    expect(ticket()).toMatchObject({ symbol: "SPY", type: "market", price: "" });
  });

  it("a Schwab draft's limit goes when another symbol is picked", async () => {
    answers["/api/schwab/ticket"] = () => ({ ...schwab(), drafts: [{ id: 3, symbol: "F", side: "BUY", quantity: 10, order_type: "LIMIT", limit_price: "9.50", duration: "DAY", words: "BUY 10 F LIMIT 9.50" }] });
    const { root, qt } = await open("schwab live", "SPY");
    button(root, "Fill ticket").click();
    await settle();
    qt.show("SPY");
    expect(field("limit").value).toBe("");
  });

  it.each([["fails", { error: "timed out" }], ["asks which account", { signed_in: true, pick: true, accounts: [] }]])("Schwab's first read %s: a quick sell never says nothing is held", async (_n, first) => {
    answers["/api/schwab/ticket"] = () => first;
    await open("schwab live", "SPY");
    await refused(() => sell(), /has not read its account yet/);
  });

  it("Schwab not read: a quick sell says so, never that nothing is held", async () => {
    answers["/api/schwab/ticket"] = () => ({ signed_in: true, problem: "25 Schwab reads in the last minute; nothing more was sent" });
    await open("schwab live", "SPY");
    await refused(() => sell(), /could not be read just now \(25 Schwab reads/);
  });

  it.each(["armed", "paused"])("an %s stop's exit is priced by its stop now, never by a trigger before", async (state) => {
    await open("webull paper", "SPY");
    stageQuasiExit({ ...rule(4), state, entryPrice: 12, stopMode: "price", stopValue: 19.6, targetMode: "none", limitOffsetType: "cents", limitOffsetValue: 5, triggerPrice: 11.55, exitLimitPrice: 11.5 } as any);
    expect(field("limit_price").value).toBe("19.55");
  });

  it("at Schwab, shares in a working sale are not offered, and a GTC left there does not stay on an exit", async () => {
    const sale3 = (n: number) => [{ id: "7", symbol: "SPY", shown: "SPY", asset: "EQUITY", instruction: "SELL", quantity: n, filled: 0, order_type: "LIMIT", price: 20, duration: "DAY", status: "WORKING", cancelable: true }];
    answers["/api/schwab/ticket"] = () => ({ ...schwab(), working: sale3(3) });
    await open("schwab live", "SPY");
    put(field("duration"), "GTC");
    sell();
    await settle();
    expect(posted("schwab live")).toMatchObject({ side: "SELL", size: 2, tif: "DAY" });
    document.body.replaceChildren();
    calls = [];
    answers["/api/schwab/ticket"] = () => ({ ...schwab(), working: sale3(5) });
    await open("schwab live", "SPY");
    await refused(() => sell(), /in a sale already working/);
  });

  it("shares bought and sold again are not offered", async () => {
    const o = (id: number, side: string, n: string) => ({ id, account_id: "w1", live: false, symbol: "SPY", side, qty: n, filled_qty: n, status: "sent", state: "FILLED", working: false, words: `${side.toUpperCase()} ${n} SPY, MARKET, DAY, Webull paper` });
    answers["/api/webull/ticket"] = () => ({ ...webull(false), positions: [], orders: [o(3, "sell", "100"), o(2, "buy", "100")] });
    feed([acct("Webull", false, { positions: [{ symbol: "SPY", qty: 5 }], stale: true, age_s: 600 })]);
    await open("webull paper", "SPY");
    await refused(() => sell(), /no open or recent buy/i);
  });

  it("Schwab's Yes, preview counts only for the order it asked about", async () => {
    answers["/api/schwab/ticket/preview"] = (_p: string, b: any) => (b?.sure ? { ok: true, preview: { confirm: "C", what: "w", account: "…111", warns: [], rejects: [], reviews: [], alerts: [], accepts: [] }, notes: [], confirm_for: 60, src: "s" } : { ask_sure: "Are you sure?" });
    await open("schwab live", "SPY");
    put(field("quantity"), "7");
    put(field("limit"), "100");
    button(form(), "Preview").click();
    await settle();
    put(field("limit"), "900");
    button(document, "Yes, preview").click();
    await settle();
    expect(previews().map((c) => [c.body.ticket.limit, c.body.sure])).toEqual([["100", false], ["900", false]]);
    button(document, "Yes, preview").click();
    await settle();
    expect(previews().pop()!.body.sure).toBe(true);
  });

  it.each(["webull", "alpaca"])("%s: a price clicked while a Send is on its way is not used, and the ticket does not stay Held", async (b) => {
    const { qt } = await open(`${b} paper` as T, "SPY");
    put(field("qty"), "7");
    put(field("limit_price"), "11");
    button(form(), "Preview").click();
    await settle();
    const late = slowly();
    answers[`/api/${b}/send`] = async () => (await late.wait, { ok: true, words: "Sent: accepted." });
    button(form(), "Send").click();
    await settle();
    const d: any = { symbol: "SPY", price: 11.42 };
    event("station:trade-price", d);
    expect(field("limit_price").value).toBe("11");
    expect(d.results).toMatchObject([{ ok: false, words: expect.stringMatching(/in flight/) }]);
    qt.show("F");
    late.go();
    await settle();
    expect(document.querySelector(".qt-ticket")!.textContent).not.toMatch(/Held for/);
    calls = [];
  });

  it("a clicked stock price is not used while Schwab's ticket holds an option", async () => {
    await open("schwab live", "SPY");
    put(field("limit"), "2.10");
    form().querySelector<HTMLElement>(".sw-sym")!.hidden = true;
    const d: any = { symbol: "SPY", price: 512.34 };
    event("station:trade-price", d);
    expect(field("limit").value).toBe("2.10");
    expect(d.results).toMatchObject([{ ok: false, words: expect.stringMatching(/option contract/) }]);
  });

  it("a coin's limit keeps its decimals", async () => {
    await open("alpaca paper", "XRP/USD");
    event("station:orderentry-stage", { ...LIMIT, symbol: "XRP/USD", qty: 10, limitPrice: 2.3456, runPreview: true });
    await settle();
    expect(previews()[0].body).toMatchObject({ limit_price: "2.3456", qty: "10" });
  });

  it("Webull's coins wait for its CRYPTO form, and for that account to be read", async () => {
    const coin = { ...LIMIT, symbol: "XRP/USD", qty: 10, limitPrice: 2.3456, runPreview: true };
    await open("webull paper");
    await refused(() => event("station:orderentry-stage", coin), /tap CRYPTO/);
    form().querySelector<HTMLElement>('button[data-asset="crypto"]')!.click();
    await settle();
    await refused(() => event("station:orderentry-stage", coin), /not read its account/);
  });

  it("IBKR's Market on open stays that, with no price of its own", async () => {
    Object.assign(answers, { "/api/strategies": { strategies: [] }, "/api/ticket/preview": { ok: true, words: "w", src: "s" } });
    feed([acct("IBKR", false, { positions: [{ symbol: "SPY", qty: 5 }] })]);
    await open("ibkr paper" as T, "SPY");
    put(field("order_type"), "limit");
    put(field("limit_price"), "9.50");
    put(field("order_type"), "moo");
    sell();
    await settle();
    expect(said()).toMatch(/SELL 5 SPY MARKET ON OPEN/);
    expect(previews()[0].body).toMatchObject({ symbol: "SPY", side: "SELL", shares: 5, order_type: "moo" });
    expect(previews()[0].body.limit_price ?? null).toBeNull();
  });

  it("an option contract is refused, never sold as shares", async () => {
    answers["/api/schwab/ticket"] = () => ({ ...schwab(), positions: [{ symbol: "SPY   270115C00500000", shown: "SPY 500 C", asset: "OPTION", long: 2, short: 0, average: 2, market_value: 420 }] });
    await open("schwab live", "SPY");
    await refused(() => sell({ symbol: "SPY   270115C00500000" }), /no option contracts/);
  });

  it("Schwab's late Preview of the order before is not shown over the new one", async () => {
    await open("schwab live", "SPY");
    const late = slowly();
    const answer = answers["/api/schwab/ticket/preview"];
    answers["/api/schwab/ticket/preview"] = async () => (await late.wait, { ...answer, preview: { ...answer.preview, what: "BUY 7 SPY LIMIT 11" } });
    put(field("quantity"), "7");
    put(field("limit"), "11");
    button(form(), "Preview").click();
    await settle();
    event("station:orderentry-stage", { ...LIMIT, side: "SELL", runPreview: false });
    late.go();
    await settle();
    expect(document.querySelector(".qt-ticket")!.textContent).not.toContain("BUY 7 SPY LIMIT 11");
    expect(document.querySelector(".qt-ticket")!.textContent).toMatch(/changed while Schwab was reading it/);
  });

  it("shares already in a working sale, or bought in another account, are not offered", async () => {
    answers["/api/webull/ticket"] = () => ({ ...webull(false), positions: [{ ...held("SPY", 5), free: "0" }] });
    await open("webull paper", "SPY");
    await refused(() => sell(), /in a sale already working/);
    answers["/api/webull/ticket"] = () => ({
      ...webull(false), positions: [],
      orders: [{ id: 9, account_id: "w2", live: false, symbol: "SPY", side: "buy", qty: "40", filled_qty: "40", status: "sent", state: "FILLED", working: false, words: "BUY 40 SPY, MARKET, DAY, Webull paper" }],
    });
    document.body.replaceChildren();
    await open("webull paper", "SPY");
    await refused(() => sell(), /no open or recent buy/i);
  });

  it("a price clicked with no form open is answered, not kept for the next symbol", async () => {
    answers["/api/webull/ticket"] = () => ({ ...webull(false), on: false });
    answers["/api/webull/trading"] = { ...ON, on: false };
    const { root, qt } = await open("webull paper", "AAPL");
    expect(form(), "setup: no form while it is off").toBeNull();
    const d: any = { symbol: "AAPL", price: 190.12 };
    event("station:trade-price", d);
    expect(d.results).toMatchObject([{ ok: false }]);
    qt.show("F");
    root.querySelector<HTMLElement>('button[data-broker="alpaca"]')!.click();
    await settle();
    expect(field("limit_price").value).toBe("");
  });
});

describe("a trading halt on Quick Trade", () => {
  it.each(ALL)("%s: shows on its own line outside the ticket, and a held Preview stands", async (t) => {
    const at = new Date(Date.now() - 60_000).toISOString();
    answers["/api/halts"] = { as_of: new Date().toISOString(), stale: false, rows: [{ symbol: "QQQ", state: "halted", halted_at: at, resume_at: null, code: "M", reason: "volatility pause", market: "NYSE" }] };
    const { root } = await open(t);
    typed("BUY");
    const badge = root.querySelector(".qt-halt > .halt-badge") as HTMLElement;
    expect(badge.closest("form, .qt-ticket")).toBeNull();
    form().dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await settle();
    const [asked, words] = [previews().length, form().textContent];
    expect(asked).toBe(1);
    await vi.waitFor(() => expect(badge.textContent).toMatch(/^HALTED .* · no resume time$/), { timeout: 8000 });
    expect(badge.title).toMatch(/volatility pause · no resume time yet · list as of/);
    await settle();
    expect([previews().length, form().textContent]).toEqual([asked, words]);
    expect(calls.filter((c) => c.path.endsWith("/end"))).toEqual([]);
  }, 15_000);

  /** The column on SPY once the halts list was asked for and is an old one. */
  async function unreadOn(t: T) {
    answers["/api/halts"] = { as_of: new Date(Date.now() - 600_000).toISOString(), stale: true, rows: [] };
    const { root } = await open(t, "SPY");
    await vi.waitFor(() => expect(haltSays("ZZZ").text).toMatch(/^Halts not read since/), { timeout: 8000 });
    await settle();
    return { root, line: () => root.querySelector(".qt-halt > .halt-badge")!.textContent };
  }
  const flat = { positions: [] };

  it("halts not read stay beside a stock held or ordered in any account, long or short, not beside one only looked at", async () => {
    answers["/api/alpaca/ticket"] = () => ({ ...alpaca(false), ...flat });
    const { line } = await unreadOn("alpaca paper");
    const says = async (over: any) => {
      feed([acct("Alpaca", false, { key: "alpaca:paper" }), acct("Webull", true, over)]);
      await settle();
      return line();
    };
    expect(await says({})).toBe("");
    expect(await says({ positions: [{ symbol: "SPY", qty: "200", avg: "10" }] })).toBe("Halts not read");
    expect(await says({ positions: [{ symbol: "QQQ", qty: "200", avg: "10" }] })).toBe("");
    expect(await says({ positions: [{ symbol: "SPY", qty: "-200", avg: "10" }] })).toBe("Halts not read");
    expect(await says({ working: [{ id: "o1", ours: true, symbol: "SPY", side: "BUY", qty: 200, filled: 0, price: 10, kind: "LIMIT", status: "new" }] })).toBe("Halts not read");
    expect(await says({ positions: [{ symbol: "SPY", qty: "200", avg: "10" }], hidden: true })).toBe("Halts not read");
  }, 15_000);

  it.each([
    ["alpaca paper", "a short", "/api/alpaca/ticket", () => ({ ...alpaca(false), positions: [{ ...held("SPY", 5), qty: "-5", free: "0" }] }), "-5"],
    ["schwab live", "a short", "/api/schwab/ticket", () => ({ ...schwab(), positions: [{ symbol: "SPY", shown: "SPY", asset: "EQUITY", long: 0, short: 5, average: 10, market_value: -60 }] }), "-5"],
    ["alpaca paper", "positions not read", "/api/alpaca/ticket", () => ({ ...alpaca(false), ...flat, positions_fresh: false }), "not read"],
  ] as const)("%s: %s in the ticket's own account is not one only looked at", async (t, _, path, view, says) => {
    answers[path] = view;
    const { root, line } = await unreadOn(t);
    // The line is written again each second.
    await vi.waitFor(() => expect([root.querySelector(".qt-held-row b")!.textContent, line()]).toEqual([says, "Halts not read"]), { timeout: 3000 });
  }, 15_000);
});

describe("the order column", () => {
  const FOUR = ALL.slice(0, 4);
  const after = (a: Node, b: Node) => !!(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
  const strip = (root: HTMLElement) => root.querySelector(".qt-money .qt-acct") as HTMLElement;

  it.each(FOUR)("%s: Preview and Send stand under the limit and the stop, and what it says is under them", async (t) => {
    answers[PATH[t]] = {};
    const { root } = await open(t);
    typed("BUY");
    const acts = form().querySelector(".actions") as HTMLElement;
    expect(form().querySelectorAll(".actions").length).toBe(1);
    const order = [form().querySelector(".ot-sides")!, form().querySelector(".ot-units")!, field("qty"), field("limit_price"), form().querySelector(".tl")!, form().querySelector(".xr")!, acts];
    expect(order.every((x, i) => i === 0 || after(order[i - 1], x))).toBe(true);
    // What is ordered seldom is behind the line's dots, still in the form.
    for (const f of [field("order_type"), field("session"), form().querySelector(".tg-box")!]) expect(f.closest(".tl")).not.toBeNull();
    expect([...acts.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Preview", t.endsWith("live") ? "Send · LIVE" : "Send"]);
    form().dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await settle();
    const answer = form().querySelector(".wb-preview, .ap-preview") as HTMLElement;
    expect(answer.textContent).toContain("Preview not usable");
    expect(after(acts, answer) && after(answer, root.querySelector(".qt-held")!)).toBe(true);
    // A note of the panel's own is under it too, and closing it changes nothing above.
    answers["/api/alpaca/quotes"] = { error: "off" };
    button(root, "SELL 100%").click();
    await settle();
    const msg = root.querySelector(".qt-msg") as HTMLElement;
    expect(msg.textContent).not.toBe("");
    expect(after(acts, msg)).toBe(true);
    const asked = previews().length;
    msg.querySelector<HTMLElement>(".qt-msg-x")!.click();
    await settle();
    expect([msg.textContent, previews().length, form().contains(acts)]).toEqual(["", asked, true]);
  });

  const kind = () => form().querySelector(".tl-words")!.textContent;

  it.each([
    ["alpaca paper", "shares", "LIMIT · regular hours"], ["alpaca live", "dollars", "MARKET · regular hours"],
    ["webull paper", "shares", "LIMIT · regular hours"], ["webull live", "shares", "LIMIT · regular hours"], ["schwab live", undefined, "LIMIT · regular hours"],
  ] as const)("%s: starts in its own unit, and its line says the form's own type and hours", async (t, unit, words) => {
    const { root } = await open(t);
    expect([form().dataset.unit, kind()]).toEqual([unit, words]);
    expect([...root.querySelectorAll('.ot-units [aria-pressed="true"]')].map((b) => (b as HTMLElement).dataset.unit)).toEqual(unit ? [unit] : []);
  });

  it.each(ALL)("%s: the line follows whatever writes the order: a person, a helper, the unit and the hours", async (t) => {
    await open(t, "SPY");
    if (t === "alpaca live") form().querySelector<HTMLElement>('[data-unit="shares"]')!.click();
    put(field("order_type"), [...field("order_type").options].find((o: any) => /market/i.test(o.value)).value);
    expect(kind()).toBe("MARKET · regular hours");
    const ask = (order: any) => expect(askTicket(order)?.ok).toBe(true);
    ask(LIMIT);
    expect(kind()).toBe("LIMIT · regular hours");
    ask(MARKET);
    expect(kind()).toBe("MARKET · regular hours");
    if (t === "schwab live") {
      ask({ ...LIMIT, tif: "GTC" });
      return expect(kind()).toBe("LIMIT · regular hours, GTC");
    }
    ask({ ...LIMIT, session: "extended" });
    expect(kind()).toBe("LIMIT · extended hours");
    put(field("session"), "regular");
    const dollars = form().querySelector<HTMLElement>('[data-unit="dollars"]');
    if (t.startsWith("alpaca")) {
      dollars!.click();
      expect(kind()).toBe("MARKET · regular hours");
      form().querySelector<HTMLElement>('[data-unit="shares"]')!.click();
    } else expect(dollars, "Webull sizes a stock in shares only").toBeNull();
    form().querySelector<HTMLElement>('[data-asset="crypto"]')!.click();
    expect(kind()).toMatch(/^(LIMIT|MARKET) · 24\/7$/);
  });

  it("the line follows the hours that turn while the ticket is open", async () => {
    await open("alpaca paper", "SPY");
    event("station:clock", { phase: "post" });
    await settle();
    expect(kind()).toBe(`LIMIT · ${field("session").value === "extended" ? "extended" : "regular"} hours`);
  });

  it("says what is held in the ticket's account, and in one short line what others hold or have working", async () => {
    answers["/api/alpaca/quotes"] = (p: string) => ({ stream_connected: true, quotes: [{ symbol: new URL(p, "http://x").searchParams.get("symbols"), last: 12, close: 10, last_trade_ms: Date.now() }] });
    const { root } = await open("alpaca paper", "SPY");
    const text = (cls: string) => root.querySelector(cls)!.textContent;
    feed([
      acct("Alpaca", false, { key: "alpaca:paper", positions: [{ symbol: "SPY", qty: "5", avg: "10" }], pnls: [{ key: "day", name: "Day", dollars: 12.5, pct: 0.3, src: "s" }] }),
      acct("Alpaca", true, { key: "alpaca:live", positions: [{ symbol: "SPY", qty: "200", avg: "10" }] }),
      acct("Webull", false, { working: [{ symbol: "SPY", side: "sell", qty: 3, price: 12.5, kind: "limit", id: "1" }] }),
      acct("Webull", true, { positions: [{ symbol: "QQQ", qty: "9", avg: "10" }] }),
    ]);
    expect(text(".qt-day")).toMatch(/^Day\+\$12\.50/);
    expect(text(".qt-held-row")).toBe("Held5SPYat 10.00+$10.00 +20.00%");
    expect(root.querySelector<HTMLElement>(".qt-sell-of")!.hidden).toBe(true);
    expect(text(".qt-also")).toMatch(/^Also 200 in LIVE .*\+1 more$/);
    expect(root.querySelector<HTMLElement>(".qt-also")!.title).toMatch(/Also SELL 3 at 12\.50 in Webull PAPER/);
    // The number held and what the two SELL buttons sell are the same account's.
    expect(root.querySelector<HTMLElement>(".qt-sell-all")!.title).toMatch(/^Puts SELL 5 SPY/);
    button(root, "LIVE").click();
    await settle();
    expect(text(".qt-also")).toMatch(/^Also 5 in PAPER/);
  });

  const HOLDS = { positions: [{ symbol: "SPY", qty: "200", avg: "10" }] };
  const stop = (over: any = {}) => ({
    id: 7, mode: "live", symbol: "SPY", status: "on", version: 3, qty: "200", entry: "10.00", stop: { kind: "price", value: "9.60", price: "9.60" }, target: null, sale: "market", no_lower: null,
    floor: "8.64", watch: "yes", watch_words: "Watched by your server", checked_at: null, bid: "9.90", src: null, selling: null, words: "Your server watches this and sells for you.", since: new Date().toISOString(), ...over,
  });
  const NEEDS = { status: "needs_you", watch: "not_checked", watch_words: "Not watched", words: "This needs you." };
  const trouble = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>(".qt-trouble:not([hidden]) p")].map((p) => p.textContent);
  const stopReads = () => calls.filter((c) => /exits$/.test(c.path)).map((c) => c.path);

  it.each([
    ["needs you", NEEDS, "NEEDS YOU"],
    ["not checked", { watch: "not_checked", watch_words: "Not checked since 9:31 AM: no fresh price" }, "NOT CHECKED"],
    ["halted", { watch: "halted", watch_words: "Halted" }, "HALTED"],
    ["not sold", { words: "SPY is 8.10, under your floor of 8.64. Not sold." }, "NOT SOLD, under your floor"],
    ["stuck", { status: "selling", selling: { kind: "stop", qty: "200", price: "9.50" }, since: new Date(Date.now() - 180_000).toISOString() }, "NOT ALL SOLD"],
  ])("a real-money stop in trouble (%s) is said in amber while the ticket is on PAPER", async (_, over, words) => {
    answers["/api/alpaca/live/exits"] = { on: true, open: [stop(over), stop({ id: 8, symbol: "QQQ", ...NEEDS })] };
    const { root } = await open("alpaca paper", "SPY");
    feed([acct("Alpaca", false, { key: "alpaca:paper", label: "Alpaca paper" }), acct("Alpaca", true, { key: "alpaca:live", label: "Alpaca live", ...HOLDS })]);
    await settle();
    expect(trouble(root)).toEqual([`Stop 9.60 ${words} in LIVE`]);
    expect(root.querySelector(".qt-trouble p")!.classList.contains("warn")).toBe(true);
    // Its own ticket's list says it, and once; that list has no words for a sale that is only slow.
    answers["/api/alpaca/live/ticket"] = () => ({ ...alpaca(true), exits: [stop(over)] });
    button(root, "LIVE").click();
    await settle();
    expect(trouble(root)).toEqual(words === "NOT ALL SOLD" ? ["Stop 9.60 NOT ALL SOLD in LIVE"] : []);
    expect(root.querySelector(words === "NOT ALL SOLD" ? ".xl .xl-row" : ".xl .xl-warn .warn")!.textContent).toBeTruthy();
  });

  it.each(["webull paper", "schwab live", "ibkr paper"] as T[])("on %s it says the stops in trouble at Alpaca and at Webull, each with its account", async (t) => {
    answers["/api/alpaca/live/exits"] = { on: true, open: [stop(NEEDS)] };
    answers["/api/webull/live/exits"] = { on: true, open: [stop({ ...NEEDS, account: "w9" }), stop({ id: 9, account: "w8", watch: "halted" })] };
    answers["/api/alpaca/ticket"] = () => ({ ...alpaca(false), exits: [stop({ ...NEEDS, mode: "paper" })] });
    const { root } = await open(t, "SPY");
    // One held short, and one hidden on Setup, count too.
    feed([acct("Alpaca", true, { key: "alpaca:live", label: "Alpaca live", positions: [{ symbol: "SPY", qty: "-200", avg: "10" }] }), acct("Alpaca", false, { key: "alpaca:paper", label: "Alpaca paper", ...HOLDS, hidden: true }), acct("Webull", true, { ...HOLDS, label: "Webull CASH ····1119" }), acct("Webull", true, { key: "webull:live:w8", label: "Webull MARGIN ····1118" })]);
    await settle();
    expect(trouble(root).sort()).toEqual(["Stop 9.60 HALTED in Webull LIVE Margin …1118", "Stop 9.60 NEEDS YOU in Alpaca LIVE", "Stop 9.60 NEEDS YOU in Alpaca PAPER", "Stop 9.60 NEEDS YOU in Webull LIVE Cash …1119"].map((x) => (t === "webull paper" ? x.replace("Webull ", "") : x)).sort());
  });

  it.each([
    ["alpaca paper", "switched off", "/api/alpaca/ticket", () => ({ ...alpaca(false), on: false })],
    ["webull paper", "switched off", "/api/webull/ticket", () => ({ ...webull(false), on: false })],
    ["schwab live", "signed out", "/api/schwab/ticket", () => ({ signed_in: false, accounts: [], problem: "signed out" })],
    ["schwab live", "with no account picked", "/api/schwab/ticket", () => ({ ...schwab(), account: undefined, pick: true })],
    ["alpaca paper", "not read", "/api/alpaca/ticket", { error: "down" }],
    ["webull paper", "not read", "/api/webull/ticket", { error: "down" }],
    ["schwab live", "not read", "/api/schwab/ticket", { error: "down" }],
  ] as const)("%s %s: a stop in trouble elsewhere is still in view", async (t, _, path, view) => {
    answers[path] = view;
    answers["/api/alpaca/live/exits"] = { on: true, open: [stop(NEEDS)] };
    const { root } = await open(t, "SPY");
    feed([acct("Alpaca", true, { key: "alpaca:live", label: "Alpaca live", ...HOLDS })]);
    await settle();
    expect(trouble(root)).toEqual([`Stop 9.60 NEEDS YOU in ${t.startsWith("alpaca") ? "" : "Alpaca "}LIVE`]);
    expect(root.querySelector(".qt-trouble")!.closest("[hidden]")).toBeNull();
  });

  it("another account of the ticket's own broker and mode: the ticket's list says it", async () => {
    answers["/api/webull/ticket"] = () => ({ ...webull(false), exits: [stop({ ...NEEDS, mode: "paper", account: "w2" })] });
    const { root } = await open("webull paper", "SPY");
    expect(root.querySelector(".xl .xl-warn .warn")!.textContent).toContain("This needs you.");
    expect(trouble(root)).toEqual([]);
  });

  it("schwab live: a stock held long and short at once shows and sells the long side, whatever the net is", async () => {
    answers["/api/schwab/ticket"] = () => ({ ...schwab(), positions: [{ symbol: "SPY", shown: "SPY", asset: "EQUITY", long: 100, short: 40, average: 10, market_value: 720 }] });
    const { root } = await open("schwab live", "SPY");
    expect(button(root, "SELL 100%").title).toContain("SELL 100 SPY");
    expect(root.querySelector(".qt-held-row b")!.textContent).toBe("100");
  });

  it("a stop that is well adds nothing, and a PAPER place where nothing is held is not read", async () => {
    answers["/api/alpaca/live/exits"] = { on: true, open: [stop()] };
    const { root } = await open("alpaca paper", "SPY");
    const el = root.querySelector<HTMLElement>(".qt-trouble")!;
    feed([acct("Alpaca", true, { key: "alpaca:live", label: "Alpaca live" }), acct("Webull", true), acct("Webull", true, { key: "webull:live:c1", kind: "crypto", positions_read: false }), acct("Webull", false, { positions_read: false })]);
    await settle();
    expect([el.hidden, el.textContent, stopReads().sort()]).toEqual([true, "", ["/api/alpaca/live/exits", "/api/webull/live/exits"]]);
    expect(calls.filter((c) => c.path.startsWith("/api/webull/ticket"))).toEqual([]);
  });

  it("an order still working there counts as well: a fill of it may be held before the positions are read again", async () => {
    answers["/api/alpaca/live/exits"] = { on: true, open: [stop(NEEDS)] };
    const { root } = await open("alpaca paper", "SPY");
    feed([acct("Alpaca", true, { key: "alpaca:live", label: "Alpaca live", working: [{ symbol: "SPY", side: "BUY", qty: 200, filled: 0, price: 10, kind: "LIMIT", status: "new", id: "o1", ours: true }] })]);
    await settle();
    expect(trouble(root)).toEqual(["Stop 9.60 NEEDS YOU in LIVE"]);
  });

  it("a LIVE place is read also when its account lists nothing: a sale there may not have been sure", async () => {
    answers["/api/alpaca/live/exits"] = { on: true, open: [stop(NEEDS)] };
    const { root } = await open("alpaca paper", "SPY");
    feed([acct("Alpaca", true, { key: "alpaca:live", label: "Alpaca live", positions_read: true })]);
    await settle();
    expect(trouble(root)).toEqual(["Stop 9.60 NEEDS YOU in LIVE"]);
  });

  it("LIVE positions not read since the server started are not taken as nothing held", async () => {
    answers["/api/alpaca/live/exits"] = { on: true, open: [stop(NEEDS)] };
    const { root } = await open("alpaca paper", "SPY");
    feed([acct("Alpaca", true, { key: "alpaca:live", label: "Alpaca live", positions_read: false })]);
    await settle();
    expect(trouble(root)).toEqual(["Stop 9.60 NEEDS YOU in LIVE"]);
  });

  const heldSays = (root: HTMLElement) => {
    const b = root.querySelector(".qt-held-row b")!;
    return [b.textContent, b.classList.contains("warn")];
  };
  it.each(["webull paper", "webull live"] as T[])("%s: option contracts are never held shares: not shown, not sold, and a share listed after them is", async (t) => {
    const path = t === "webull live" ? "/api/webull/live/ticket" : "/api/webull/ticket";
    const live = t === "webull live";
    const contracts = { ...held("SPY", 3), asset: "other", avg_cost: "2.5" };
    const plRow = (root: HTMLElement) => [...root.querySelectorAll(".qt-held-row > :not([hidden])")].map((x) => x.textContent).join("");
    answers[path] = () => ({ ...webull(live), positions: [contracts] });
    let { root } = await open(t, "SPY");
    // The Accounts list does not say which of its rows are contracts.
    feed([acct("Webull", live, { positions: [{ symbol: "SPY", qty: 3, avg: 2.5, pl: 100 }] })]);
    await settle();
    expect(plRow(root)).toBe("Heldnone");
    button(root, "SELL 100%").click();
    await settle();
    expect(previews()).toEqual([]);
    expect(root.querySelector(".qt-msg")!.textContent).toContain("No open or recent BUY position found");
    // Not even while the positions are not fresh.
    answers[path] = () => ({ ...webull(live), positions: [contracts], positions_fresh: false });
    ({ root } = await open(t, "SPY"));
    expect(plRow(root)).toBe("Heldnot read");
    button(root, "SELL 100%").click();
    await settle();
    expect(previews()).toEqual([]);

    answers[path] = () => ({ ...webull(live), positions: [contracts, { ...held("SPY", 40), asset: "stock" }] });
    ({ root } = await open(t, "SPY"));
    expect(plRow(root)).toMatch(/^Held40at 10\.00/);
  });

  /** Webull's ticket with two stock accounts and, for the CRYPTO form, its crypto account, which is never read. */
  async function withCoins(coin: any) {
    const two = [{ account_id: "w1", account_type: "CASH", label: "w1" }, { account_id: "w2", account_type: "MARGIN", label: "w2" }];
    answers["/api/webull/ticket"] = (p: string) => ({ ...webull(false), accounts: two, ...(/crypto/.test(p) ? { crypto_account: coin } : {}) });
    const { root, qt } = await open("webull paper", "SPY");
    const day = (dollars: number) => ({ pnls: [{ key: "day", label: "Day", dollars, pct: 1, src: "d" }] });
    feed([acct("Webull", false, { label: "Webull CASH ····0001", ...day(120) }), acct("Webull", false, { key: "webull:paper:c1", label: "Webull Crypto ····00c1", kind: "crypto", read: false, positions_read: false })]);
    await settle();
    return { root, qt, name: () => root.querySelector(".qt-strip .more-btn")!.textContent!.replace(/ ▾$/, ""), rows: () => root.querySelectorAll(".qt-accts button:not([data-broker])").length, day: () => root.querySelector(".qt-day")!.textContent };
  }
  const toCoins = async (qt: any) => {
    form().querySelector<HTMLElement>('button[data-asset="crypto"]')!.click();
    await settle();
    qt.show("BTCUSD");
    await settle();
  };
  const C1 = { account_id: "c1", label: "Crypto …00c1", src: "list" };

  it("on Webull's CRYPTO form the column names the crypto account, offers no stock account and shows no other one's day", async () => {
    const { root, qt, name, rows, day } = await withCoins(C1);
    root.querySelector<HTMLElement>(".qt-strip .more-btn")!.click();
    expect([name(), rows()]).toEqual(["Webull Cash …0001", 2]);
    expect(day()).toContain("120");
    await toCoins(qt);
    expect([name(), rows(), day()]).toEqual(["Webull Crypto …00c1", 0, "Day–"]);
    form().querySelector<HTMLElement>('button[data-asset="stock"]')!.click();
    await settle();
    expect([name(), rows()]).toEqual(["Webull Cash …0001", 2]);
    expect(day()).toContain("120");
  });

  it("while Webull has not said its crypto account, no stock account stands in for it", async () => {
    const { qt, name, rows } = await withCoins(null);
    await toCoins(qt);
    expect([name(), rows()]).toEqual(["Webull", 0]);
  });

  it("a coin at Webull is never said not to be held: that account is not read, whatever the stock account's read says", async () => {
    const { root, qt } = await withCoins(C1);
    qt.show("QQQ");
    await settle();
    expect(heldSays(root)).toEqual(["none", false]);
    await toCoins(qt);
    expect(heldSays(root)).toEqual(["–", false]);
    expect(root.querySelector<HTMLElement>(".qt-held-row b")!.title).toBe("The terminal does not read what Webull's crypto account holds.");
    form().querySelector<HTMLElement>('button[data-asset="stock"]')!.click();
    qt.show("QQQ");
    await settle();
    expect([heldSays(root), root.querySelector<HTMLElement>(".qt-held-row b")!.title]).toEqual([["none", false], ""]);
  });

  it("a coin just bought at Webull shows as the last buy, not as all that is held, and SELL asks as before", async () => {
    const { root, qt } = await withCoins(C1);
    const on = answers["/api/webull/ticket"];
    const buy = { id: 7, account_id: "c1", live: false, symbol: "BTCUSD", side: "buy", qty: "0.02", filled_qty: "0.02", status: "sent", state: "FILLED", working: false, words: "BUY 0.02 BTCUSD, LIMIT 50000, DAY, Webull paper" };
    answers["/api/webull/ticket"] = (p: string) => ({ ...on(p), orders: [buy] });
    await toCoins(qt);
    expect([heldSays(root), root.querySelector(".qt-also")!.textContent]).toEqual([["–", false], "Last buy here 0.02"]);
    button(root, "SELL 100%").click();
    await settle();
    expect(previews()).toEqual([]);
    expect(root.querySelector(".qt-msg")!.textContent).toContain("does not read what Webull's crypto account holds: type the size to sell. Nothing was put in the ticket.");
  });

  const NOT_WHOLE = { positions: [], positions_fresh: false, problem: "positions: not read" };
  it.each(FOUR)("%s: an empty list says nothing is held only when the positions were read", async (t) => {
    const path = `${PATH[t].replace("/preview", "")}/ticket`;
    const on = answers[path];
    answers[path] = () => ({ ...on(), ...NOT_WHOLE });
    let { root } = await open(t);
    expect(heldSays(root)).toEqual(["not read", true]);
    // Its reason stays in view while they were never read.
    expect(root.querySelector(".qt-ticket")!.textContent).toContain("positions: not read");
    root.remove();
    answers[path] = () => ({ ...on(), positions: [] });
    ({ root } = await open(t));
    expect(heldSays(root)).toEqual(["none", false]);
    root.remove();
    answers[path] = () => ({ ...on(), ...NOT_WHOLE, on: false });
    ({ root } = await open(t));
    expect(heldSays(root)).toEqual(["–", false]);
  });

  it("Schwab with no account picked, or not read, does not say nothing is held", async () => {
    answers["/api/schwab/ticket"] = () => ({ ...schwab(), account: undefined, positions: undefined, positions_fresh: undefined, pick: true });
    let { root } = await open("schwab live");
    expect(heldSays(root)).toEqual(["not read", true]);
    root.remove();
    answers["/api/schwab/ticket"] = { error: "off" };
    ({ root } = await open("schwab live"));
    expect(heldSays(root)).toEqual(["not read", true]);
    root.remove();
    answers["/api/schwab/ticket"] = () => schwab();
    ({ root } = await open("schwab live"));
    expect(heldSays(root)).toEqual(["none", false]);
  });

  it("Schwab's accounts are in the account menu as soon as it is opened", async () => {
    localStorage.clear();
    answers["/api/schwab/ticket"] = () => ({ ...schwab(), account: undefined, pick: true });
    const { root } = await open("schwab live");
    root.querySelector<HTMLElement>(".qt-strip .more-btn")!.click();
    expect([...root.querySelectorAll(".qt-accts button")].map((b) => b.textContent)).toHaveLength(2);
  });

  it("says how much of what is held is still free to sell", async () => {
    answers["/api/alpaca/ticket"] = () => ({ ...alpaca(false), positions: [{ ...held("SPY", 5), free: "2" }] });
    const { root } = await open("alpaca paper", "SPY");
    expect(root.querySelector(".qt-also")!.textContent).toBe("2 free to sell");
    expect(root.querySelector<HTMLElement>(".qt-sell-all")!.title).toMatch(/^Puts SELL 2 SPY/);
  });

  it("with no mode read the money line says so, in amber", async () => {
    answers["/api/webull/trading"] = { error: "off" };
    const { root } = await open("webull paper");
    expect(pill(root)).toBe("MODE UNKNOWN");
    expect(root.querySelector(".qt-mode")!.classList.contains("is-unk")).toBe(true);
  });

  it.each([["paper", "PAPER"], ["live", "LIVE"]])("IBKR on %s with no sign-in to change it says so beside the link", async (mode, word) => {
    answers["/api/live"] = { login_set: false, modes: { me: { mode, src: "s" } } };
    const { root } = await open("ibkr paper" as T);
    expect(root.querySelector(".qt-modebar")!.textContent).toBe(`${word} IBKR mode`);
  });

  it.each(ALL)("%s: the account's own lines are over the ticket, the order's on its type line", async (t) => {
    const al = (live: boolean) => ({ ...alpaca(live), account: { ...alpaca(live).account, buying_power: 50000 } });
    Object.assign(answers, { "/api/alpaca/ticket": al(false), "/api/alpaca/live/ticket": al(true) });
    const { root } = await open(t);
    typed("BUY");
    expect(strip(root).hidden).toBe(false);
    expect(strip(root).textContent).toContain("Buying power$50,000");
    const est = form().querySelector(".tl .tl-est") as HTMLElement;
    expect(est.textContent).toMatch(t === "alpaca live" ? /^≈ \$25\.00$/ : /^≈ \$8\.61$/);
  });

  it("one ticket's account is never left over another's", async () => {
    let read: (v: any) => void = () => {};
    const { root } = await open("webull paper");
    expect(strip(root).textContent).toContain("Buying power$50,000");
    expect(root.querySelector(".qt-strip .more-btn")!.textContent).toContain("w1");
    answers["/api/alpaca/ticket"] = () => new Promise((r) => (read = r));
    root.querySelector<HTMLElement>('button[data-broker="alpaca"]')!.click();
    await settle();
    expect(root.querySelector(".qt-strip")!.textContent + strip(root).textContent!).not.toMatch(/w1|50,000/);
    read({ ...alpaca(false), account: { ...alpaca(false).account, buying_power: 777 } });
    await settle();
    expect(strip(root).textContent).toContain("Buying power$777");
    answers["/api/webull/ticket"] = () => ({ ...webull(false), on: false });
    root.querySelector<HTMLElement>('button[data-broker="webull"]')!.click();
    await settle();
    expect(form(), "setup: no form while it is off").toBeNull();
    expect([strip(root).hidden, strip(root).textContent]).toEqual([true, ""]);
  });

  it("a note still shows once the ticket it was in is gone", async () => {
    answers["/api/webull/ticket"] = () => ({ ...webull(false), on: false });
    const { root } = await open("webull paper");
    expect(form(), "setup: no form while it is off").toBeNull();
    event("station:trade-price", { symbol: "QQQ", price: 12 });
    await settle();
    expect(root.querySelector(".qt-msg")!.textContent).not.toBe("");
  });

  describe("by the stylesheet", () => {
    let css = "";
    beforeAll(async () => {
      const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
      css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    });
    beforeEach(() => void show(document.createElement("style")).append(css));

    it("only a halt takes the halt lines' place, never another word about halts, and the account stays", async () => {
      const { root } = await open("webull paper");
      const badge = root.querySelector(".qt-halt > .halt-badge") as HTMLElement;
      const lines = root.querySelector(".qt-halt > .hlines-at") as HTMLElement;
      lines.hidden = false;
      const place = (cls: string, hidden = false) => {
        badge.className = `halt-badge ${cls}`;
        badge.hidden = hidden;
        return getComputedStyle(lines).display === "none";
      };
      expect([place("", true), place(""), place("back"), place("on")]).toEqual([false, false, false, true]);
      expect(getComputedStyle(strip(root)).display).not.toBe("none");
    });

    it.each(ALL)("%s: only words give way to a narrow panel, never an amount, and the account's own name is over it", async (t) => {
      const al = (live: boolean) => ({ ...alpaca(live), account: { ...alpaca(live).account, buying_power: 50000, status: "ACTIVE" } });
      Object.assign(answers, { "/api/alpaca/ticket": al(false), "/api/alpaca/live/ticket": al(true) });
      const { root } = await open(t);
      for (const side of ["BUY", "SELL"]) {
        typed(side);
        const fields = [...strip(root).querySelectorAll<HTMLElement>(".field")];
        expect(fields.length).toBeGreaterThan(0);
        for (const f of fields) expect([f.children[0].textContent, getComputedStyle(f.children[1]).flexShrink]).toEqual([expect.not.stringMatching(/^Account/), "0"]);
      }
    });

    it("a warning about halts has two lines to stand on, and a long answer keeps its warnings in view", async () => {
      const { root } = await open("alpaca paper");
      const row = getComputedStyle(root.querySelector(".qt-halt")!);
      expect([row.flexWrap, getComputedStyle(root.querySelector(".qt-halt > .halt-badge")!).whiteSpace]).toEqual(["wrap", "normal"]);
      const answer = root.querySelector<HTMLElement>(".qt-answer")!;
      const line = (tag: string, cls: string) => answer.appendChild(Object.assign(document.createElement(tag), { className: cls }));
      const [words, fact, warn, bad] = [line("p", ""), line("p", "small"), line("div", "note warn"), line("div", "note bad")];
      const order = (el: HTMLElement) => Number(getComputedStyle(el).order || 0);
      expect(getComputedStyle(answer).overflowY).toBe("auto");
      expect(order(words)).toBeLessThan(order(warn));
      expect([order(warn), order(bad)]).toEqual([order(bad), order(warn)]);
      expect(order(warn)).toBeLessThan(order(fact));
    });

    it("a scrollbar that comes does not put Send where Preview was", async () => {
      await open("webull live");
      // Halves of the row, so an edge moves by half the bar's 15 px at most.
      const acts = getComputedStyle(form().querySelector(".actions")!);
      expect([acts.display, acts.gridTemplateColumns]).toEqual(["grid", "minmax(0, 1fr) minmax(0, 1fr)"]);
      expect(parseFloat(acts.gap)).toBeGreaterThan(15 / 2);
    });
  });

  describe("when its account is read again", () => {
    beforeEach(() => void vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] }));
    afterEach(() => void vi.useRealTimers());
    const viewOf = (t: T) => PATH[t].replace("/preview", "");
    const again = async (t: T, view: any) => {
      answers[t === "schwab live" ? viewOf(t) : `${viewOf(t)}/ticket`] = view;
      vi.advanceTimersByTime(30_000);
      await settle();
    };
    const was = (t: T) => answers[t === "schwab live" ? viewOf(t) : `${viewOf(t)}/ticket`];
    const off = (t: T, view: any) => again(t, () => ({ ...view(), on: false }));

    it.each(FOUR)("%s: a note said while trading was off is under Send once it is on", async (t) => {
      const on = was(t);
      const { root } = await open(t);
      await off(t, on);
      expect(form(), "setup: no form while it is off").toBeNull();
      event("station:trade-price", { symbol: "QQQ", price: 12 });
      expect(said()).not.toBe("");
      await again(t, on);
      const msg = root.querySelector(".qt-msg") as HTMLElement;
      expect(said()).not.toBe("");
      expect(after(form().querySelector(".actions")!, msg) && after(msg, root.querySelector(".qt-held")!)).toBe(true);
    });

    const alpacaFunds = () => {
      const al = (live: boolean) => ({ ...alpaca(live), account: { ...alpaca(live).account, buying_power: 50000 } });
      Object.assign(answers, { "/api/alpaca/ticket": () => al(false), "/api/alpaca/live/ticket": () => al(true) });
    };

    it.each(ALL)("%s: not read, no old figure is left in the strip or under the form, whatever changes in the form", async (t) => {
      alpacaFunds();
      const on = was(t);
      const { root } = await open(t);
      typed("BUY");
      expect(strip(root).textContent).toContain("Buying power$50,000");
      await again(t, () => {
        throw new Error("offline");
      });
      const shows = () => [strip(root).hidden, strip(root).textContent, /Buying power|Buy cap/.test(root.textContent!)];
      expect(shows()).toEqual([false, "Account not read now", false]);
      put(field("limit_price", "limit"), "2.34");
      expect(shows()).toEqual([false, "Account not read now", false]);
      await again(t, on);
      expect(strip(root).textContent).toContain("Buying power$50,000");
      expect(strip(root).textContent).not.toContain("not read now");
    });

    it.each(FOUR)("%s: with trading off, a change of market hours brings no figure back", async (t) => {
      alpacaFunds();
      const on = was(t);
      const { root } = await open(t);
      typed("BUY");
      await off(t, on);
      expect(form(), "setup: no form while it is off").toBeNull();
      expect([strip(root).hidden, strip(root).textContent]).toEqual([true, ""]);
      for (const phase of ["post", "night", "regular"]) {
        event("station:clock", { phase });
        expect([strip(root).hidden, strip(root).textContent]).toEqual([true, ""]);
      }
      await again(t, on);
      expect(strip(root).textContent).toContain("Buying power$50,000");
    });
  });
});

describe("Quick Trade shows its side and its symbol once", () => {
  it.each(ALL)("%s: a side picked in the ticket is the whole panel's", async (t) => {
    const { root } = await open(t);
    const drafts: string[] = [];
    const heard = (e: Event) => drafts.push((e as CustomEvent).detail.side);
    window.addEventListener(ORDER_DRAFT_EVENT, heard);
    stops.push(() => window.removeEventListener(ORDER_DRAFT_EVENT, heard));
    const on = () => [...root.querySelectorAll<HTMLInputElement>('input[name="side"]:checked')].map((b) => b.value.toUpperCase());
    expect(on()).toEqual(["BUY"]);
    // One pair: no other button says BUY or SELL alone.
    expect([...root.querySelectorAll("button")].filter((b) => /^(BUY|SELL)$/i.test(b.textContent!.trim()))).toEqual([]);
    pickSide("SELL");
    expect([on(), drafts.at(-1)]).toEqual([["SELL"], "SELL"]);
    pickSide("BUY");
    expect([on(), drafts.at(-1)]).toEqual([["BUY"], "BUY"]);
  });

  it.each(ALL)("%s: while another symbol is being typed, SELL 50%% and 100%% name the stock they sell", async (t) => {
    const { root } = await open(t, "SPY");
    const of = root.querySelector(".qt-sell-of") as HTMLElement;
    expect(of.hidden).toBe(true);
    const box = field("symbol");
    box.value = "QQ";
    box.dispatchEvent(new Event("input", { bubbles: true }));
    expect([of.hidden, of.textContent]).toEqual([false, "SPY"]);
    put(box, "QQQ");
    expect(of.hidden).toBe(true);
  });
});
