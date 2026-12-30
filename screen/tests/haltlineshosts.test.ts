import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../src/chart", async () => {
  const api = await import("../src/api");
  const off = { usable: false, configured: false, offers: [], words: "" };
  return {
    sharedRead: (url: string) => api.get(url),
    schwabStatus: async () => ({ signed_in: true, offers: [], ext: true, offers_src: "", safe: true, phase: "regular" }),
    webullStatus: async () => off,
    moomooStatus: async () => off,
    alpacaStatus: async () => ({ ...off, feed: "iex", stream_connected: false, src: "" }),
    chartView: () => ({ el: document.createElement("div"), menus: document.createElement("div"), show: async () => {}, dispose: () => {}, setMarks: () => {} }),
  };
});

import { setActiveBroker } from "../src/activeBroker";
import { daytradePage, KEPT } from "../src/daytrade/page";
import { emptyTile } from "../src/daytrade/tile";
import { oneTicket } from "../src/pages/oneticket";
import { quoteBody } from "../src/pages/scanner";
import { tradeView } from "../src/phone/trade";
import { quickTradePanel } from "../src/panels/quicktrade";
import { setBusFactory } from "../src/windows";
import { fillFor } from "./fill";

// The halt lines beside each ticket: an order's requests are the same to the byte with them and without, and a held Preview stands while they change.

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

type T = "ibkr paper" | "schwab live" | "alpaca paper" | "alpaca live" | "webull paper" | "webull live";
const ALL: T[] = ["ibkr paper", "schwab live", "alpaca paper", "alpaca live", "webull paper", "webull live"];

const webull = (live: boolean) => ({
  on: true, live, phase: "regular", accounts: [{ account_id: "w1", account_type: "CASH", label: "w1" }], account: { account_id: "w1", label: "w1", buying_power: 50000, cash: 50000 },
  quote: { symbol: "QQQ", bid: 11.9, ask: 12.1, price: 12 }, positions: [], positions_fresh: true, orders: [],
});
const alpaca = (live: boolean) => ({ on: true, mode: live ? "live" : "paper", phase: "regular", account: { number: "A1", masked: "…A1", key: "K", buying_power: "50000", cash: "50000" }, positions: [], positions_fresh: true, orders: [] });
const schwab = {
  signed_in: true, phase: "regular", regular: true, accounts: [{ key: "a1", masked: "…111" }], account: { key: "a1", masked: "…111", cash: 50000, buying_power: 50000 }, positions: [], positions_fresh: true, working: [], today: [], drafts: [], src: {},
  instrument: { symbol: "QQQ", shown: "QQQ", held: { long: 0, short: 0, working_sell: 0, free: 0 }, quote: { bid: 11.9, ask: 12.1, last: 12, age_s: 0, realtime: true } },
};
const IBKR = { passed: true, order_ref: "me-QQQ-BUY", value: 100, est_price: 12.5, price_src: "your limit price", est_cost: 1, est_cost_src: "c", broker: { status: "PreSubmitted", commission: 1, initial_margin_change: 0, warning: null, notices: [], src: "w" }, notices: [], book: { cash: 5000, held: 0, reduces: false, closes: false, src: "b" }, mode: "paper" };
const ON = { on: true, keys: true, working: 0, set_at: null, src: "s" };
const world = (): Record<string, any> => ({
  "/api/daytrade": { on: true },
  "/api/live": { modes: { me: { mode: "paper", src: "s" } }, login_set: true },
  "/api/webull/trading": ON, "/api/webull/live/trading": ON, "/api/alpaca/trading": ON, "/api/alpaca/live/trading": ON,
  "/api/webull/ticket": () => webull(false), "/api/webull/live/ticket": () => webull(true),
  "/api/alpaca/ticket": () => alpaca(false), "/api/alpaca/live/ticket": () => alpaca(true),
  "/api/schwab": schwab, "/api/schwab/ticket": schwab, "/api/schwab/ticket/instrument": schwab.instrument,
  "/api/schwab/quote": { last: 12, bid: 11.9, ask: 12.1, net_pct: 5, high: 13, low: 11, src: "Schwab's quotes" },
  "/api/setup/ticket-guards": { stop_required: false, no_avg_down: false, default_risk_dollars: null, default_stop_offset: null },
  "/api/setup/accounts-shown": { shown: {} },
  "/api/ticket/drafts": { drafts: [] },
  "/api/ticket/preview": IBKR,
  "/api/schwab/ticket/preview": { ok: true, preview: { confirm: "C1", what: "w", account: "…111", warns: [], rejects: [], reviews: [], alerts: [], accepts: [] }, notes: [], confirm_for: 60, src: "s" },
  ...Object.fromEntries(["webull", "webull/live", "alpaca", "alpaca/live"].flatMap((b) => [[`/api/${b}/end`, { ok: true }], [`/api/${b}/preview`, { ok: true, ref: "r1", src: "s", ...(b === "webull/live" ? { live: true } : {}), ...(b === "alpaca/live" ? { mode: "live" } : {}) }]])),
});

let sent: string[] = [];
let asks: string[] = [];
let lines: any = null;
const official = { up: "13.20", down: "10.80", src: "official", at: "2026-12-23T15:04:05Z", pct: 10, halted: false };
const stops: (() => void)[] = [];
const settle = async (n = 14) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};
/** Only the page's own repeats and its clock are moved on: its reads keep their real time. */
async function on(s: number) {
  for (let i = 0; i < s; i++) {
    vi.advanceTimersByTime(1_000);
    await settle(3);
  }
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "performance", "Date"] });
  localStorage.clear();
  localStorage.setItem("schwab.account", "a1");
  sent = [];
  asks = [];
  lines = { QQQ: official };
  const answers = world();
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const key = path.split("?")[0];
    if (key === "/api/haltlines") {
      asks.push(path);
      return new Response(JSON.stringify({ open: true, words: null, lines, none: {} }), { status: lines ? 200 : 404 });
    }
    // Made-up ids of one page or tap are not the order's.
    if (method !== "GET") sent.push(`${method} ${path} ${JSON.stringify(init.headers)} ${init.body}`.replace(/"(window|win|tab|page|tap|try|asked?_id)":"[^"]*"/g, '"$1":"…"'));
    const body = init.body ? JSON.parse(String(init.body)) : null;
    const v = answers[key];
    if (v === undefined) return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    return new Response(JSON.stringify(fillFor(method, path, typeof v === "function" ? v(body) : v, body)), { status: 200 });
  });
});
afterEach(async () => {
  stops.splice(0).forEach((f) => f());
  document.body.replaceChildren();
  await on(8);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  history.replaceState(null, "", "/");
});

const put = (el: any, value: string) => {
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
};
const button = (root: ParentNode, words: RegExp) => [...root.querySelectorAll("button")].find((b) => words.test(b.textContent?.trim() ?? "")) as HTMLButtonElement;
const field = (form: HTMLFormElement, ...names: string[]) => names.map((n) => form.elements.namedItem(n) as any).find(Boolean);
const says = (root: ParentNode, sel: string) => {
  const e = root.querySelector<HTMLElement>(sel);
  return !e || e.hidden ? "" : e.textContent;
};
const previews = () => sent.filter((c) => c.includes("/preview"));
const ends = () => sent.filter((c) => c.includes("/end"));

type Host = { root: HTMLElement; form: () => HTMLFormElement };
async function ticketPage(t: T): Promise<Host> {
  const [broker, mode] = t.split(" ");
  history.replaceState(null, "", `/ticket?broker=${broker}&symbol=QQQ`);
  const root = document.createElement("div");
  document.body.append(root);
  await oneTicket(root);
  await settle();
  if (mode === "live" && broker !== "schwab") {
    button(root, /^LIVE$/).click();
    await settle();
  }
  return { root, form: () => root.querySelector("form")! };
}
async function quickTrade(t: T): Promise<Host> {
  const [broker, mode] = t.split(" ");
  setActiveBroker(broker as any, { syncChart: false });
  const root = document.createElement("div");
  document.body.append(root);
  const qt = quickTradePanel(root, { symbol: "QQQ" });
  stops.push(() => qt.stop());
  await settle();
  if (mode === "live" && broker !== "schwab") {
    button(root, /^LIVE$/).click();
    await settle();
  }
  return { root, form: () => root.querySelector(".qt-ticket form, form")! };
}
async function fill({ form }: Host, side = "BUY") {
  const f = form();
  put(field(f, "symbol"), "QQQ");
  f.querySelector<HTMLButtonElement>('button[data-unit="shares"]')?.click();
  [...f.querySelectorAll<HTMLInputElement>('input[name="side"]')].find((r) => r.value.toUpperCase() === side)!.click();
  put(field(f, "order_type"), [...field(f, "order_type").options].map((o: any) => o.value).find((v: string) => v.toLowerCase() === "limit"));
  put(field(f, "shares", "qty", "quantity"), "100");
  put(field(f, "limit_price", "limit"), "12.50");
  await settle();
}
async function preview({ form }: Host) {
  form().dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  await settle();
}

describe.each([["the one ticket", ticketPage, ALL], ["Quick Trade", quickTrade, ALL.slice(1)]] as [string, (t: T) => Promise<Host>, T[]][])("%s", (name, open, list) => {
  const quick = name === "Quick Trade";
  it.each(list)("%s: the lines, and what a buy would lose by the lower one, on the line kept for a halt", async (t) => {
    const at = await open(t);
    await fill(at);
    await on(3);
    const line = at.root.querySelector<HTMLElement>(".hlines-at")!;
    expect(line.closest(quick ? ".qt-halt" : ".halt-line")).not.toBeNull();
    expect(line.closest("form")).toBeNull();
    // The last price is 12.00. IBKR's and Alpaca's tickets hold none, and the limit typed never stands in for it.
    const priced = /^(schwab|webull)/.test(t);
    if (quick) expect(says(at.root, ".hlines-at")).toBe("Halts 10.80 (−$170) · 13.20");
    else {
      expect(says(at.root, ".hlines-at")).toBe(priced ? "Halts at 10.80 (−10.0%) and 13.20 (+10.0%)" : "Halts at 10.80 and 13.20");
      expect(says(at.root, ".hlines-cost")).toBe("To the lower line: −$170 at 100 shares");
    }
    put(field(at.form(), "limit_price", "limit"), "10.85");
    await settle();
    expect(at.root.querySelector(".hlines-one.is-close")).toBeNull();
    // A sale is not told what a buy would lose.
    await fill(at, "SELL");
    if (quick) expect(says(at.root, ".hlines-at")).toBe(priced ? "Halts 10.80 (−10%) · 13.20 (+10%)" : "Halts 10.80 · 13.20");
    else expect(says(at.root, ".hlines-cost")).toBe("");
  });

  it.each(list)("%s: what a Preview posts is the same to the byte with the lines, without them and while they are not read", async (t) => {
    const posted: string[][] = [];
    for (const l of [{ QQQ: official }, {}, null, { QQQ: { ...official, up: "12.51", down: "12.49", halted: true } }]) {
      lines = l;
      sent = [];
      const at = await open(t);
      await on(3);
      await fill(at);
      await on(6);
      await preview(at);
      posted.push(previews());
      stops.splice(0).forEach((f) => f());
      document.body.replaceChildren();
      await on(8);
    }
    expect(posted[0]).toHaveLength(1);
    expect(posted[0][0]).toContain("QQQ");
    for (const p of posted.slice(1)) expect(p).toEqual(posted[0]);
  });

  it.each(list)("%s: a held Preview stands while the lines come, move and go", async (t) => {
    lines = {};
    const at = await open(t);
    await fill(at);
    await preview(at);
    const send = () => [...at.root.querySelectorAll("button")].filter((b) => /^(Send|Confirm)\b/i.test(b.textContent?.trim() ?? "") && !b.disabled && !b.hidden);
    const [asked, was] = [previews().length, send()];
    expect([asked, was.length], at.form().parentElement!.textContent!.slice(-400)).toEqual([1, 1]);
    for (const l of [{ QQQ: official }, { QQQ: { ...official, down: "11.90", src: "worked out" } }, {}]) {
      lines = l;
      await on(6);
    }
    expect(asks.length).toBeGreaterThan(2);
    expect([previews().length, send(), ends()]).toEqual([asked, was, []]);
  });
});

describe("a Day trade tile", () => {
  const LIVE = "/api/webull/live/preview";
  async function tile(over: any = {}) {
    localStorage.setItem(KEPT, JSON.stringify({ layout: 1, tiles: [{ ...emptyTile(), symbol: "QQQ", bucket: "webull-live", unit: "shares", type: "limit", size: "100", sizeAt: "webull-live|w1", ...over }] }));
    const root = document.createElement("div");
    document.body.append(root);
    await daytradePage(root);
    await settle(20);
    return root;
  }
  const tap = async (root: HTMLElement) => {
    (root.querySelector(".dt-buy") as HTMLButtonElement).click();
    await settle(20);
  };
  const bodies = () => sent.filter((c) => c.startsWith(`POST ${LIVE} `));

  it("has the lines and the note under BUY and SELL, on lines kept for them", async () => {
    const root = await tile();
    await on(3);
    const row = root.querySelector(".dt-order > .hlines")!;
    expect(row.previousElementSibling!.className).toBe("dt-sides");
    expect(row.closest("form")).toBeNull();
    // A limit BUY starts at the ask, 12.10.
    expect(says(root, ".hlines-at")).toBe("Halts at 10.80 (−10.0%) and 13.20 (+10.0%)");
    expect(says(root, ".hlines-cost")).toBe("To the lower line: −$130 at 100 shares");
    lines = {};
    await on(6);
    expect([root.querySelector(".dt-order > .hlines"), says(root, ".hlines-at"), says(root, ".hlines-cost")]).toEqual([row, "", ""]);
  });

  it("in dollars, the note is for the shares they come to", async () => {
    const root = await tile({ unit: "dollars", size: "500" });
    await on(3);
    expect(says(root, ".hlines-cost")).toBe("To the lower line: −$53.30 at 41 shares");
  });

  it("a tap goes through whatever the lines just did, with the same request, and what it holds stands", async () => {
    const root = await tile();
    lines = null;
    await tap(root);
    const plain = bodies();
    expect(plain).toHaveLength(1);
    document.body.replaceChildren();
    await on(3);
    sent = [];
    lines = { QQQ: official };
    const again = await tile();
    await on(3);
    lines = { QQQ: { ...official, down: "11.99" } };
    await on(5);
    await tap(again);
    expect(bodies()).toEqual(plain);
    const send = again.querySelector(".dt-send") as HTMLButtonElement;
    expect([send.hidden, send.disabled], again.querySelector(".dt-order")!.parentElement!.textContent!.slice(-300)).toEqual([false, false]);
    lines = {};
    await on(6);
    expect([send.isConnected, send.hidden, send.disabled, ends()]).toEqual([true, false, false, []]);
  });
});

describe("the phone's Trade page", () => {
  it("has them small beside the price, whole in the order sheet, and what a buy would lose there too", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    localStorage.setItem("phone.tile", JSON.stringify({ symbol: "QQQ", bucket: "webull-live", account: "", unit: "shares", type: "limit", session: "regular", size: "100", sizeAt: "webull-live|w1", chart: "15m" }));
    const root = document.createElement("main");
    document.body.append(root);
    stops.push(tradeView(root, { go() {} } as any));
    await settle(20);
    await on(3);
    expect([...root.querySelectorAll(".ph-head .hlines-at .hlines-one")].map((e) => e.textContent)).toEqual(["Halt 10.80", "Halt 13.20"]);
    (root.querySelector(".ph-buy") as HTMLButtonElement).click();
    await settle();
    await on(2);
    expect(says(root, ".dt-sheet-head .hlines-at")).toBe("Halts at 10.80 (−10.0%) and 13.20 (+10.0%)");
    expect(says(root, ".dt-sheet .dt-order > .hlines")).toBe("To the lower line: −$130 at 100 shares");
    expect(asks.every((a) => a === "/api/haltlines?symbols=QQQ")).toBe(true);
    expect(sent).toEqual([]);
  });
});

it("a scanner card has the short line under its halt", async () => {
  const card = document.createElement("div");
  document.body.append(card);
  card.append(...quoteBody({ on: true, symbol: "QQQ", in_table: true, row: { symbol: "QQQ", price: 12 }, headlines: [], news: { state: "found" }, sympathy: [] }, () => {}, document.createElement("div")));
  await on(3);
  expect(says(card, ".hlines-at")).toBe("Halts at 10.80 (−10.0%) and 13.20 (+10.0%)");
});

it("one request for every ticket and tile on a page", async () => {
  await ticketPage("webull paper");
  await quickTrade("alpaca paper");
  asks = [];
  await on(6);
  expect(new Set(asks)).toEqual(new Set(["/api/haltlines?symbols=QQQ"]));
  expect(asks.length).toBeLessThanOrEqual(2);
});
