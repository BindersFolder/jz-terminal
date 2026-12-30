import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { attachChartOrders } from "../src/chartOrders";
import { cancelFromCommand } from "../src/cmdcancel";
import { parseCommand } from "../src/command";
import { quickTradePanel } from "../src/panels/quicktrade";
import { orderEntryPanel } from "../src/panels/orderentry";
import { schwabTicketPage } from "../src/pages/schwabticket";
import { ordersPanel } from "../src/pages/workspace";
import { moneyStrip, stripSees } from "../src/money";
import { setActiveBroker } from "../src/activeBroker";
import { askTicket } from "../src/stageorder";
import { setServerPhase } from "../src/tradinghours";
import { fillFor } from "./fill";

// Cancels, judged by what they post: the exact order, only after a Yes.

type Mode = "paper" | "live";
/** An Accounts card's key as /api/accounts writes it. */
const cardKey = (b: string, m: Mode) => (b === "webull" ? `webull:${m}:${m === "live" ? "w9" : "w1"}` : `${b}:${m}`);
const base = (b: string, m: Mode) => `/api/${b}${m === "live" ? "/live" : ""}`;

/** A working SELL of n SPY at 12.50 in a ticket's view. */
const order = (id: number, n: number, over: any = {}) => {
  const symbol = over.symbol ?? "SPY";
  return { id, symbol, status: "sent", working: true, words: `SELL ${n} ${symbol} LIMIT 12.50`, side: "sell", qty: String(n), limit_price: "12.50", filled_qty: "0", ...over };
};
const swOrder = (id: string, n: number, over: any = {}) => ({ id, symbol: "SPY", shown: "SPY", asset: "EQUITY", instruction: "SELL", quantity: n, filled: 0, order_type: "LIMIT", price: 12.5, duration: "DAY", status: "WORKING", cancelable: true, ...over });
const work = (id: number | string | null, n: number) => ({ id, symbol: "SPY", side: "SELL", qty: n, filled: 0, price: 12.5, kind: "LIMIT", status: "WORKING" });
const view = (b: string, m: Mode, orders: any[]) => {
  const common = { on: true, phase, positions: [{ symbol: "SPY", qty: "40", free: "40", avg_cost: "10", current_price: "12" }], positions_fresh: true, orders: orders.map((o) => ({ ...o, ...(b === "alpaca" ? { mode: m } : { live: m === "live", account_id: m === "live" ? "w9" : "w1" }) })) };
  if (b === "alpaca") return { ...common, mode: m, account: { number: "A1", masked: "…A1", key: m === "live" ? "KL" : "KP", buying_power: "9000", cash: "9000" } };
  const account_id = m === "live" ? "w9" : "w1";
  return { ...common, live: m === "live", accounts: [{ account_id, account_type: "CASH", label: account_id }], account: { account_id, label: account_id, buying_power: 9000, cash: 9000 }, quote: { symbol: "SPY", bid: 11.9, ask: 12.1, price: 12 } };
};
/** With no account asked for, Schwab's ticket only says to pick one. */
const swView = (key: string | null, working: any[], today: any[] = []) => ({
  signed_in: true, phase: "regular", regular: true, accounts: [{ key: "a1", masked: "…111" }, { key: "a2", masked: "…222" }], account: key && { key, masked: key === "a1" ? "…111" : "…222", cash: 9000, buying_power: 9000 },
  ...(key ? {} : { pick: true }), positions: !key ? [] : [{ symbol: "SPY", shown: "SPY", asset: "EQUITY", long: 40, short: 0, average: 10 }], positions_fresh: true, working, today,
});
const query = (p: string, k: string) => new URL(p, "http://x").searchParams.get(k);
const ON = { on: true, keys: true, working: 1, set_at: null, src: "s" };
const DOWN = { error: "HTTP 503 from the broker" };
const TOKEN = { question: "Schwab asks: cancel it?", confirm: "tok-1" };

let calls: { method: string; path: string; body: any }[] = [];
let answers: Record<string, any> = {};
/** Each place's working orders, by path. */
let book: Record<string, any[]> = {};
let stops: (() => void)[] = [];
let phase = "regular";
/** The market's hours as the server tells them, in the ticket's read and on the clock. */
const clock = (p: string) => {
  phase = p;
  window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: p } }));
};

beforeEach(() => {
  calls = [];
  phase = "regular";
  book = { alpaca: [], "alpaca/live": [], webull: [], "webull/live": [], a1: [], a2: [], ibkr: [], options: [], kalshi: [] };
  localStorage.setItem("schwab.account", "a2");
  answers = {
    "/api/workspace": () => ({ mode: "paper", orders: book.ibkr, books: [] }),
    "/api/options/book": () => ({ mode: "paper", orders: book.options }),
    "/api/schwab/ticket": (p: string) => swView(query(p, "account"), book[query(p, "account") ?? ""] ?? []),
    "/api/schwab/ticket/instrument": { symbol: "SPY", shown: "SPY", held: { long: 40, short: 0, working_sell: 0, free: 40 }, quote: { bid: 11.9, ask: 12.1, last: 12, age_s: 0, realtime: true } },
    "/api/schwab/ticket/cancel": TOKEN,
    "/api/schwab/ticket/cancel/confirm": { cancelled: { status: "cancelled", order_id: "x", words: "Cancelled." } },
    "/api/schwab/ticket/preview": { ok: true, preview: { confirm: "C1", what: "w", account: "…222", warns: [], rejects: [], reviews: [], alerts: [], accepts: [] }, notes: [], confirm_for: 60, src: "s" },
    "/api/schwab/quote": { bid: 11.9, ask: 12.1, last: 12 },
    "/api/setup/ticket-guards": { stop_required: false, no_avg_down: false, default_risk_dollars: null, default_stop_offset: null },
    "/api/setup/accounts-shown": { shown: {} },
    "/api/kalshi/site": { site: "demo", set: true },
    "/api/kalshi": () => ({ set: true, site: "demo", positions: [], orders: book.kalshi, mine: [], stops: [], limits: {} }),
    "/api/kalshi/cancel": { ok: true, sent: { ok: true } },
    "/api/kalshi/cancel-all": (_p: string, b: any) => (b?.confirm ? { ok: true, sent: [] } : { ok: true, plan: book.kalshi.map((o) => o.words), hold: [], site: "demo", account: "K1" }),
    "/api/accounts": () => ({ accounts: [], totals: [] }),
  };
  for (const b of ["alpaca", "webull"])
    for (const m of ["paper", "live"] as Mode[]) {
      const at = base(b, m);
      Object.assign(answers, {
        [`${at}/trading`]: ON, [`${at}/end`]: { ok: true }, [`${at}/preview`]: { ok: true, ref: "r1", src: "s" },
        [`${at}/ticket`]: () => view(b, m, book[at.slice(5)]), [`${at}/cancel`]: { ok: true, words: "Cancel asked: the broker took it." },
      });
    }
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const key = path.split("?")[0];
    const v = key in answers ? answers[key] : { error: "not in this test" };
    const a = fillFor(method, path, typeof v === "function" ? await v(path, body) : v, body);
    return new Response(JSON.stringify(a), { status: !(key in answers) ? 404 : a === DOWN ? 503 : 200 });
  });
});
afterEach(() => {
  stops.splice(0).forEach((f) => f());
  vi.useRealTimers();
  document.body.append(moneyStrip());
  stripSees({ accounts: [], totals: [], shown: {} });
  vi.unstubAllGlobals();
  setServerPhase(null);
  document.body.replaceChildren();
  localStorage.clear();
  history.replaceState(null, "", "/");
});

const realTimeout = setTimeout;
const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => realTimeout(r, 0));
};
const buttons = (el: ParentNode) => [...el.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
const say = (el: ParentNode, words: RegExp) => buttons(el).find((b) => words.test(b.textContent ?? ""));
/** The button that goes ahead with what was asked. */
const yes = (el: ParentNode) => say(el, /^yes/i) ?? buttons(el).find((b) => b.matches(".primary") && b.textContent !== "Preview Order");
/** What is shown, with the names and hints on it. */
const words = (el: Element | null | undefined) => (el ? [el.textContent, ...["aria-label", "title"].flatMap((a) => [el, ...el.querySelectorAll(`[${a}]`)].map((x) => x.getAttribute(a) ?? ""))].join(" ") : "");
/** Every request that would cancel something: the brokers' first questions are not. */
const cancels = () => calls.filter((c) => c.method === "POST" && /cancel/.test(c.path) && c.path !== "/api/schwab/ticket/cancel" && !(c.path === "/api/kalshi/cancel-all" && !c.body?.confirm)).map((c) => [c.path, c.body]);

const acct = (broker: string, live: boolean, key: string, working: any[]) => ({
  key, broker, mode: live ? "live" : "paper", live, label: `Mine ${key.slice(-2)}`, kind: "stock", read: true, read_at: null, age_s: 1, stale: false, problem: null, available: 9000, cash: 9000, figures: [], pnls: [],
  positions: [], positions_read: true, positions_src: "p", working, working_read: true, orders: { working: working.length, filled: 0, failed: 0, src: "o" }, view: "/", note: null,
});
function feed(accounts: any[]) {
  if (!document.querySelector(".money-acct")) document.body.append(moneyStrip());
  answers["/api/accounts"] = { accounts, totals: [] };
  stripSees({ accounts, totals: [], shown: {} });
}

/** A chart that only keeps its marks and hands back what a tap or a drag would call. */
function chart(symbol = "SPY") {
  let marks: any[] = [];
  const on: any = {};
  const host = document.createElement("div");
  document.body.append(host);
  const c: any = {
    lastPrice: () => ({ symbol, price: 12 }), setMarks: (m: any[]) => (marks = m), setSuppressStaticQuasiLines: () => {}, onPrice: () => {},
    onMarkDrag: (f: any) => (on.drag = f), onMarkDragEdge: (f: any) => (on.edge = f), onMarkCancel: (f: any) => (on.cancel = f),
  };
  const co = attachChartOrders({ chart: c, getSymbol: () => symbol, isBusy: () => false, bannerHost: host });
  stops.push(() => co.stop());
  const mark = (n: number) => marks.find((m) => /^working/.test(m.kind) && String(m.badge).endsWith(`/${n}`));
  return { host, mark, on, stop: () => co.stop() };
}

/** The three places a row's cancel is tapped: tap(n) taps the one of n shares, area holds the question and the answer. */
const PLACES: Record<string, () => { area: HTMLElement; tap: (n: number) => void; about: (n: number) => string }> = {
  chart: () => {
    const { host, mark, on } = chart();
    return { area: host, tap: (n) => mark(n) && on.cancel(mark(n).key), about: (n) => `${host.textContent} ${mark(n)?.src ?? ""}` };
  },
  "Order Entry": () => {
    const oe = orderEntryPanel({ symbol: "SPY" });
    document.body.append(oe.el);
    stops.push(() => oe.stop());
    const row = (n: number) => [...oe.el.querySelectorAll(".oe-active-row")].find((r) => r.textContent!.includes(`/${n} `));
    return { area: oe.el, tap: (n) => row(n) && say(row(n)!, /cancel|×/i)?.click(), about: (n) => `${words(row(n))} ${words(oe.el.querySelector(".oe-msg"))}` };
  },
  Orders: () => {
    const p = ordersPanel();
    document.body.append(p.el);
    stops.push(() => p.stop?.());
    const row = (n: number) => [...p.el.querySelectorAll("tbody tr")].find((r) => r.children[4]?.textContent === String(n));
    return { area: p.el, tap: (n) => row(n) && buttons(row(n)!).find((b) => /cancel|×/i.test(b.textContent!))?.click(), about: (n) => `${words(row(n))} ${words(p.el.querySelector(".ws-told"))}` };
  },
};
async function place(name: string, broker: string) {
  setActiveBroker(broker as any, { syncChart: false });
  const p = PLACES[name]();
  await settle();
  return p;
}
const NAMES = Object.keys(PLACES);

describe("a row's cancel posts its own order and no other", () => {
  const where = [["webull", "paper"], ["webull", "live"], ["alpaca", "paper"], ["alpaca", "live"]] as [string, Mode][];
  // Two orders alike in symbol, side and price in each mode, and the same two row numbers in the other mode.
  const alike = (b: string) => {
    const name = b === "webull" ? "Webull" : "Alpaca";
    book[b] = [order(41, 3), order(42, 4)];
    book[`${b}/live`] = [order(41, 5), order(42, 6)];
    feed([acct(name, false, cardKey(b, "paper"), [work(41, 3), work(42, 4)]), acct(name, true, cardKey(b, "live"), [work(41, 5), work(42, 6)])]);
  };
  it.each(NAMES.flatMap((n) => where.map((w) => [n, ...w] as const)))("%s at %s %s: the second of two alike, after a Yes", async (name, b, m) => {
    alike(b);
    const p = await place(name, b);
    p.tap(m === "live" ? 6 : 4);
    await settle();
    expect(cancels(), "before the Yes").toEqual([]);
    yes(p.area)!.click();
    await settle();
    expect(cancels()).toEqual([[`${base(b, m)}/cancel`, { id: 42 }]]);
    expect(p.area.textContent).toContain("the broker took it");
  });

  it.each(NAMES)("%s: an order the app did not send has no cancel that posts, and says to cancel it at the broker", async (name) => {
    // The ticket has one just like it that the app did send: it is not this one.
    if (name !== "Orders") book.webull = [order(41, 9)];
    feed([acct("Webull", false, "webull:paper:w1", [work(null, 9)])]);
    const p = await place(name, "webull");
    expect(p.about(9), "setup: the row is listed").toMatch(/working/i);
    p.tap(9);
    await settle();
    yes(p.area)?.click();
    await settle();
    expect(cancels()).toEqual([]);
    expect(p.about(9)).toMatch(/cancel[^.]*(broker|webull)|(broker|webull)[^.]*cancel/i);
  });
});

describe("a Schwab cancel asks Schwab, then confirms", () => {
  const two = () => {
    book.a1 = [swOrder("7001", 3)];
    book.a2 = [swOrder("7002", 4), swOrder("7003", 5, { cancelable: false })];
    feed([acct("Schwab", true, "schwab:a1", [work("7001", 3)]), acct("Schwab", true, "schwab:a2", [work("7002", 4), work("7003", 5)])]);
  };
  const asked = () => calls.filter((c) => c.path === "/api/schwab/ticket/cancel").map((c) => ({ ...c.body, order_id: String(c.body.order_id) }));

  // Only the Orders panel lists Schwab's: /api/accounts carries no Schwab order for the chart or Order Entry.
  it("in the second account, its question first and its token on Yes", async () => {
    two();
    const p = await place("Orders", "schwab");
    p.tap(4);
    await settle();
    if (!asked().length) yes(p.area)?.click();
    await settle();
    expect(asked()).toEqual([{ account: "a2", order_id: "7002" }]);
    expect(p.area.textContent).toContain(TOKEN.question);
    expect(cancels()).toEqual([]);
    yes(p.area)!.click();
    await settle();
    const [[path, body]] = cancels();
    expect([cancels().length, path, { ...body, order_id: String(body.order_id) }]).toEqual([1, "/api/schwab/ticket/cancel/confirm", { account: "a2", order_id: "7002", confirm: "tok-1" }]);
    expect(p.area.textContent).toMatch(/cancel/i);
  });

  it.each(NAMES)("%s: a row Schwab won't cancel posts nothing", async (name) => {
    two();
    const p = await place(name, "schwab");
    p.tap(5);
    await settle();
    yes(p.area)?.click();
    await settle();
    expect([asked(), cancels()]).toEqual([[], []]);
  });
});

describe("the Orders panel and Schwab's counted reads", () => {
  const reads = () => calls.filter((c) => c.path.startsWith("/api/schwab/ticket?account=")).length;
  const timed = () => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });

  it("each account is read once a minute, and at once after an order changes", async () => {
    timed();
    await place("Orders", "schwab");
    expect(reads()).toBe(2);
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    expect(reads(), "five more minutes").toBe(12);
    window.dispatchEvent(new CustomEvent("station:orders-changed"));
    await settle();
    expect(reads()).toBe(14);
  });

  it.each(["the command bar", "the ticket"])("a cancel from %s is read back in the panel at once", async (from) => {
    timed();
    book.a2 = [swOrder("7002", 4)];
    let at: HTMLElement = document.createElement("div");
    document.body.append(at);
    if (from === "the ticket") {
      await schwabTicketPage(at);
      await settle();
    } else await cancelFromCommand(at, { by: "symbol", symbol: "SPY" });
    const p = await place("Orders", "schwab");
    expect(p.about(4)).toMatch(/SPY/);
    say(at, /^cancel/i)!.click();
    await settle();
    book.a2 = [];
    yes(at)!.click();
    await settle();
    expect(cancels()).toHaveLength(1);
    expect(p.about(4), "gone from the panel").not.toMatch(/SPY/);
  });

  it("an account that could not be read keeps its last orders, with their time", async () => {
    timed();
    book.a1 = [swOrder("7001", 3)];
    book.a2 = [swOrder("7002", 4)];
    const p = await place("Orders", "schwab");
    answers["/api/schwab/ticket"] = (q: string) => (query(q, "account") === "a2" ? { ...swView("a2", []), account: undefined, problem: "25 Schwab reads in the last minute" } : swView(query(q, "account"), []));
    await vi.advanceTimersByTimeAsync(61_000);
    expect(p.about(4)).toMatch(/SPY/);
    expect(words(p.area)).toMatch(/…222 not read.*25 Schwab reads/);
    expect(p.area.textContent).toMatch(/Schwab …222 below is as read at/);
    expect([...p.area.querySelectorAll("tbody tr")].some((r) => r.children[4]?.textContent === "3"), "a1 was read: its order ended").toBe(false);
    p.tap(4);
    await settle();
    expect(p.area.textContent).toContain(TOKEN.question);
  });
});

it("a very cheap coin's order asks when its line is dragged, and not when it is dropped where it was", async () => {
  feed([acct("Webull", false, "webull:paper:w1", [{ ...work(41, 1000), symbol: "SHIBUSD", price: 0.00001234 }])]);
  const { host, mark, on } = chart("SHIBUSD");
  await settle();
  on.drag(mark(1000).key, 0.0000123399);
  on.edge(mark(1000).key, "end");
  await settle();
  expect(host.textContent).not.toContain("Move");
  on.drag(mark(1000).key, 0.0000121);
  on.edge(mark(1000).key, "end");
  await settle();
  expect(host.textContent).toMatch(/Move SELL 1000 SHIBUSD at 0\.00001234 .* to \S*0\.0000121\b/);
  feed([acct("Webull", false, "webull:paper:w1", [{ ...work(42, 500), symbol: "SHIBUSD", price: 0.05123 }])]);
  on.drag(mark(500).key, 0.05118);
  on.edge(mark(500).key, "end");
  await settle();
  expect(host.textContent, "the price that goes in the ticket").toContain("to 0.05118?");
});

/** An answer that waits until it is let go. */
function held(value: unknown) {
  let go = () => {};
  const wait = new Promise<void>((r) => (go = r));
  return { answer: async () => (await wait, value), go };
}

describe("a question and an answer never take each other's place", () => {
  const SW_SLOW = "/api/schwab/ticket/cancel";

  it("a Schwab question that comes late does not replace the one asked after it", async () => {
    book.a2 = [swOrder("7002", 4), swOrder("7003", 5)];
    const p = await place("Orders", "schwab");
    const slow = held({ question: "Schwab asks: cancel 7002?", confirm: "tok-A" });
    answers[SW_SLOW] = (_p: string, b: any) => (String(b.order_id) === "7002" ? slow.answer() : { question: "Schwab asks: cancel 7003?", confirm: "tok-B" });
    p.tap(4);
    await settle();
    p.tap(5);
    await settle();
    slow.go();
    await settle();
    expect(p.area.textContent).toContain("cancel 7003?");
    expect(p.area.textContent).not.toContain("cancel 7002?");
    yes(p.area)!.click();
    await settle();
    expect(cancels()).toEqual([["/api/schwab/ticket/cancel/confirm", { account: "a2", order_id: "7003", confirm: "tok-B" }]]);
  });

  it("switching the broker drops a Schwab question on its way", async () => {
    book.a2 = [swOrder("7002", 4)];
    book.webull = [order(41, 9)];
    const p = await place("Orders", "schwab");
    const slow = held(TOKEN);
    answers[SW_SLOW] = slow.answer;
    p.tap(4);
    await settle();
    setActiveBroker("webull", { syncChart: false });
    await settle();
    p.tap(9);
    await settle();
    slow.go();
    await settle();
    expect(p.area.textContent).toContain("Cancel SELL 9 SPY");
    expect(p.area.textContent).not.toContain(TOKEN.question);
  });

  it.each(NAMES)("%s: the first order's answer names it and leaves the second one's question open", async (name) => {
    book.webull = [order(41, 3), order(42, 4)];
    feed([acct("Webull", false, "webull:paper:w1", [work(41, 3), work(42, 4)])]);
    const p = await place(name, "webull");
    const slow = held({ ok: true, words: "cancel asked" });
    answers["/api/webull/cancel"] = slow.answer;
    p.tap(3);
    yes(p.area)!.click();
    await settle();
    p.tap(4);
    await settle();
    slow.go();
    await settle();
    expect(p.area.textContent).toMatch(/CANCEL SELL 3 SPY at 12\.50[^?]*cancel asked/);
    expect(p.area.textContent).toContain("Cancel SELL 4 SPY at 12.50");
    expect(cancels()).toEqual([["/api/webull/cancel", { id: 41 }]]);
    yes(p.area)!.click();
    await settle();
    expect(cancels()[1]).toEqual(["/api/webull/cancel", { id: 42 }]);
  });

  it("an answer whose panel is gone is said at the edge of the window", async () => {
    book.webull = [order(41, 3)];
    feed([acct("Webull", false, "webull:paper:w1", [work(41, 3)])]);
    const p = await place("Orders", "webull");
    const slow = held({ ok: true, words: "cancel asked" });
    answers["/api/webull/cancel"] = slow.answer;
    p.tap(3);
    yes(p.area)!.click();
    await settle();
    p.area.remove();
    slow.go();
    await settle();
    expect(document.querySelector(".qs-banner-host")!.textContent).toMatch(/CANCEL SELL 3 SPY.*cancel asked/);
  });

  it("a second tap on a Schwab order being cancelled asks nothing more", async () => {
    book.a2 = [swOrder("7002", 4)];
    const p = await place("Orders", "schwab");
    p.tap(4);
    await settle();
    const slow = held({ cancelled: { status: "cancelled", order_id: "7002" } });
    answers["/api/schwab/ticket/cancel/confirm"] = slow.answer;
    yes(p.area)!.click();
    await settle();
    p.tap(4);
    await settle();
    slow.go();
    await settle();
    expect(p.area.textContent).toContain("Cancelled order 7002");
    expect(p.area.textContent).not.toContain("Reading the order");
  });

  it.each(NAMES)("%s: a refused cancel stays until its OK, a taken one makes room", async (name) => {
    book.webull = [order(41, 3), order(42, 4)];
    feed([acct("Webull", false, "webull:paper:w1", [work(41, 3), work(42, 4)])]);
    const p = await place(name, "webull");
    for (const ok of [true, false]) {
      answers["/api/webull/cancel"] = { ok, words: ok ? "cancel asked" : "Webull refused: still working." };
      p.tap(3);
      yes(p.area)!.click();
      await settle();
      p.tap(4);
      await settle();
      expect(p.area.textContent!.includes("CANCEL SELL 3 SPY")).toBe(!ok);
    }
    say(p.area, /^OK$/)!.click();
    expect(p.area.textContent).not.toContain("refused");
  });
});

describe("the Orders panel files an order by what it still can do", () => {
  const working = async () => {
    const p = await place("Orders", "webull");
    const which = p.area.querySelector(".ob-filter") as HTMLSelectElement;
    which.value = "working";
    which.dispatchEvent(new Event("change"));
    await settle();
    return p;
  };
  it("one just asked to cancel is Working, not Canceled", async () => {
    book.webull = [order(41, 3, { state: "cancel asked" })];
    expect((await working()).area.querySelector("tbody")!.textContent).toContain("CANCEL ASKED");
  });

  it("an unclear one is Working, and at Webull LIVE it has its Cancel", async () => {
    book.webull = [order(41, 3, { status: "unclear", state: "unclear", working: false })];
    book["webull/live"] = [order(41, 5, { status: "unclear", state: "unclear", working: false })];
    const p = await working();
    p.tap(3);
    await settle();
    expect(yes(p.area), "none on PAPER, whose Cancel takes no such order").toBeUndefined();
    p.tap(5);
    await settle();
    yes(p.area)!.click();
    await settle();
    expect(cancels()).toEqual([["/api/webull/live/cancel", { id: 41 }]]);
  });

  it("a read still on its way is not listed under the next broker", async () => {
    book.webull = [order(41, 3)];
    const slow = held(view("webull", "live", []));
    answers["/api/webull/live/ticket"] = slow.answer;
    const p = await place("Orders", "webull");
    setActiveBroker("moomoo", { syncChart: false });
    await settle();
    slow.go();
    await settle();
    expect(p.area.textContent).not.toMatch(/SPY|cancel it at Moomoo/);
  });

  it("one placed outside the app is listed beside the app's own, once, and one of its own just ended is not", async () => {
    book["webull/live"] = [order(41, 3), order(42, 4, { working: false, state: "CANCELLED" })];
    feed([acct("Webull", true, "webull:live:w9", [work(41, 3), { ...work(null, 4), ours: true }, { ...work(null, 9), ours: false }])]);
    const p = await working();
    const sizes = [...p.area.querySelectorAll("tbody tr")].map((r) => r.children[4]?.textContent);
    expect(sizes).toEqual(["3", "9"]);
    p.tap(9);
    await settle();
    expect(yes(p.area), "it has no row here to cancel by").toBeUndefined();
  });
});

describe("the orders of every account at once", () => {
  const all = async (d?: any) => {
    const p = ordersPanel(undefined, () => true);
    document.body.append(p.el);
    stops.push(() => p.stop?.());
    if (d) p.set(d);
    await settle();
    return p;
  };
  const lines = (el: ParentNode) => [...el.querySelectorAll("tbody tr")].map((r) => [...r.children].slice(0, 5).map((c) => c.textContent));
  const kalshi = { ...acct("Kalshi", false, "kalshi:demo", []), mode: "demo", label: "Kalshi Demo", kind: "prediction" };

  it("each says its account and PAPER or LIVE, real money first, and is cancelled by its own row", async () => {
    book.alpaca = [order(41, 3)];
    book["alpaca/live"] = [order(41, 5)];
    book["webull/live"] = [order(42, 6)];
    book.a1 = [swOrder("7001", 7)];
    book.kalshi = [{ order_id: "k-1", ticker: "KXQ", words: "BUY YES 8 @ 41¢", left: 8, ours: true, created: null }];
    feed([
      { ...acct("Alpaca", false, "alpaca:paper", [work(41, 3)]), label: "Alpaca …042" },
      { ...acct("Alpaca", true, "alpaca:live", [work(41, 5), { ...work(null, 9), ours: false }]), label: "Alpaca …001" },
      { ...acct("Webull", true, "webull:live:w9", []), label: "Webull one" },
      { ...acct("Webull", true, "webull:live:w8", []), label: "Webull two" },
      { ...acct("Schwab", true, "schwab:a1", []), label: "Schwab …111" },
      kalshi,
    ]);
    const me = { when: new Date().toISOString(), book: "me", mode: "paper", order_ref: "me-1", order_type: "LMT", side: "BUY", shares: 2, symbol: "SPY", instrument: "fund", order_kind: "limit", limit_price: 1, state: "working", src: "r" };
    const p = await all({ mode: "paper", orders: [me, { ...me, book: "trend", mode: "live", order_ref: null, shares: 1 }, { ...me, mode: undefined, when: "Monday open", state: "saved" }], books: [] });
    const seen = lines(p.el);
    expect(seen.slice(0, 5).map((r) => r[2])).toEqual(["LIVE", "LIVE", "LIVE", "LIVE", "LIVE"]);
    expect(seen.sort((a, b) => Number(a[4]) - Number(b[4]))).toEqual([
      ["SPY", "IBKR TREND", "LIVE", "Buy", "1"],
      ["SPY", "IBKR", "PAPER", "Buy", "2"],
      ["SPY", "Alpaca …042", "PAPER", "Sell", "3"],
      ["SPY", "Alpaca …001", "LIVE", "Sell", "5"],
      ["SPY", "Webull one", "LIVE", "Sell", "6"],
      ["SPY", "Schwab …111", "LIVE", "Sell", "7"],
      ["KXQ YES", "Kalshi Demo", "DEMO", "Buy", "8"],
      ["SPY", "Alpaca …001", "LIVE", "Sell", "9"],
    ]);
    const row = (n: number) => [...p.el.querySelectorAll("tbody tr")].find((r) => r.children[4]?.textContent === String(n))!;
    expect(say(row(1), /cancel/i), "a bot's").toBeUndefined();
    expect(say(row(9), /cancel/i), "one from elsewhere").toBeUndefined();
    say(row(5), /cancel/i)!.click();
    await settle();
    expect(p.el.textContent).toContain("Alpaca LIVE · REAL MONEY?");
    yes(p.el)!.click();
    await settle();
    expect(cancels()).toEqual([["/api/alpaca/live/cancel", { id: 41 }]]);
  });

  it("an account that is not named by a row, with two it could be, is not guessed", async () => {
    book["webull/live"] = [order(42, 6)];
    answers["/api/webull/live/ticket"] = () => { const v: any = view("webull", "live", book["webull/live"]); delete v.orders[0].account_id; return v; };
    feed([acct("Webull", true, "webull:live:w9", []), acct("Webull", true, "webull:live:w8", [])]);
    expect(lines((await all()).el)[0][1]).toBe("Webull");
  });

  it("lists what works and what was placed today, a rule of the browser once, and what was not read stays in view", async () => {
    const old = "2020-01-02T15:00:00Z";
    book.alpaca = [order(41, 3, { created_at: old }), order(42, 4, { created_at: old, working: false, state: "filled", filled_qty: "4" }), order(43, 5, { created_at: new Date().toISOString(), working: false, state: "filled", filled_qty: "5", filled_avg_price: "12.4" })];
    answers["/api/alpaca/live/ticket"] = DOWN;
    localStorage.setItem("jz.quasistops.v1", JSON.stringify([{ id: "q", symbol: "SPY", side: "LONG", qty: 3, entryPrice: 12, stopMode: "price", stopValue: 11, targetMode: "none", targetValue: 0, sessions: {}, state: "armed", createdAt: 1, updatedAt: 1 }]));
    feed([acct("Alpaca", false, "alpaca:paper", []), acct("Alpaca", true, "alpaca:live", [])]);
    const p = await all();
    expect(lines(p.el).map((r) => [r[1], r[2], r[4]])).toEqual([["Mine er", "PAPER", "3"], ["Quick Trade", "—", "3"], ["Mine er", "PAPER", "5"]]);
    expect(p.el.querySelectorAll("tbody tr")[2].children[6].textContent).toBe("12.40");
    expect(p.el.querySelector(".note.warn")!.textContent).toBe("Alpaca LIVE orders not read");
    expect([...(p.el.querySelector("select") as HTMLSelectElement).options].map((o) => o.text)).toEqual(["All 2", "Working 1", "Filled 1", "Canceled 0", "Partial Filled 0"]);
  });

  it("Schwab and Kalshi are asked once a minute, and again at once only after a cancel of their own", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    book.a1 = [swOrder("7001", 7)];
    feed([acct("Schwab", true, "schwab:a1", []), acct("Alpaca", false, "alpaca:paper", []), kalshi]);
    const p = await all();
    const asked = (path: string) => calls.filter((c) => c.path.startsWith(path)).length;
    const first = asked("/api/schwab/ticket?account=a1");
    for (let i = 0; i < 3; i++) {
      window.dispatchEvent(new Event("station:orders-changed"));
      await vi.advanceTimersByTimeAsync(15_000);
      await settle();
    }
    expect([asked("/api/schwab/ticket?account=a1"), asked("/api/kalshi")]).toEqual([first, 1]);
    expect(asked("/api/alpaca/ticket")).toBeGreaterThan(2);
    say(p.el.querySelector("tbody tr")!, /cancel/i)!.click();
    await settle();
    yes(p.el)!.click();
    await settle();
    expect(asked("/api/schwab/ticket?account=a1")).toBe(first + 1);
  });
});

describe("moving an order on the chart", () => {
  /** Runs the clock on while the fake answers come. */
  const run = async (ms: number) => {
    for (let t = 0; t < ms; t += 500) {
      await vi.advanceTimersByTimeAsync(500);
      await new Promise((r) => realTimeout(r, 0));
    }
  };
  const form = () => document.querySelector(".qt-ticket form") as HTMLFormElement | null;
  const at = (...names: string[]) => names.map((n) => form()?.elements.namedItem(n) as any).find(Boolean);
  const shown = () => form() && ["symbol", "side", "order_type"].map((n) => at(n).value).concat(at("qty", "quantity").value, at("limit_price", "limit").value);
  const previews = () => calls.filter((c) => c.method === "POST" && c.path.endsWith("/preview"));

  /** Quick Trade at one ticket, the chart at an order of 4 in (broker, mode), dragged to 12.80, and its go-ahead tapped. */
  async function move(broker: string, mode: Mode, ticket: Mode | null, after: () => void = () => {}, over: any = {}, unanswered = false, flipTo: Mode | null = null) {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    setActiveBroker(broker as any, { syncChart: false });
    const at2 = `${broker}${mode === "live" ? "/live" : ""}`;
    book[at2] = [order(41, 3), order(42, 4, over)];
    feed([acct(broker === "webull" ? "Webull" : "Alpaca", mode === "live", cardKey(broker, mode), [work(41, 3), work(42, 4)])]);
    const path = `${base(broker, mode)}/cancel`;
    const answer = answers[path];
    answers[path] = () => (after(), unanswered ? new Promise(() => {}) : answer);
    if (ticket) {
      const root = document.createElement("div");
      document.body.append(root);
      const qt = quickTradePanel(root, { symbol: "SPY" });
      stops.push(() => qt.stop());
      await run(1000);
      if (ticket === "live") say(root, /^LIVE$/)!.click();
      await run(1000);
    }
    const { host, mark, on, stop } = chart();
    await run(500);
    let before = shown();
    const drag = (n: number, price: number) => {
      const key = mark(n).key;
      on.drag(key, price);
      on.edge(key, "end");
    };
    drag(4, 12.8);
    await run(500);
    if (flipTo) {
      say(document.querySelector<HTMLElement>(".qt-compact")!, new RegExp(`^${flipTo}$`, "i"))!.click();
      await run(1000);
      before = shown();
      expect(() => mark(4).key, "the ticket's own account has no such order").toThrow();
    }
    (yes(host) ?? say(host, /move|cancel/i))?.click();
    await run(1000);
    await run(5000);
    return { host, before, drag, stop, words: () => `${host.textContent} ${document.querySelector(".qt-msg")?.textContent ?? ""}`, path };
  }
  const ended = (at2: string, state: string, filled: string) => () => (book[at2] = [order(41, 3), order(42, 4, { working: false, state, filled_qty: filled })]);
  const none = (words: string, before: any) => {
    expect(shown(), words).toEqual(before);
    expect(previews()).toEqual([]);
  };

  it.each([
    ["a LIVE order, and the ticket put back on PAPER before the yes", "webull", "live", "live", /live|real/i, "paper"],
    ["no Quick Trade open", "webull", "paper", null, /quick trade/i, null],
  ] as const)("%s: nothing is cancelled and why is said", async (_n, broker, mode, ticket, why, flipTo) => {
    const m = await move(broker, mode, ticket, ended(mode === "live" ? `${broker}/live` : broker, broker === "webull" ? "CANCELLED" : "canceled", "0"), {}, false, flipTo);
    expect(cancels()).toEqual([]);
    none("nothing staged", m.before);
    expect(m.words()).toMatch(why);
  });

  it.each([
    ["webull", "CANCELLED", "0", 4], ["webull", "CANCELLED", "1", 3], ["alpaca", "canceled", "1", 3],
  ] as const)("%s, ended with %s and %s filled: its exact order is cancelled, then %i are staged at the new price", async (b, state, filled, left) => {
    const m = await move(b, "paper", "paper", ended(b, state, filled));
    expect(cancels()).toEqual([[m.path, { id: 42 }]]);
    if (!previews().length) say(form()!, /^preview$/i)!.click();
    await run(1000);
    expect(previews().map((c) => c.path)).toEqual([`/api/${b}/preview`]);
    expect(previews()[0].body).toMatchObject({ symbol: "SPY", side: "sell", order_type: "limit", qty: String(left) });
    expect(Number(previews()[0].body.limit_price)).toBe(12.8);
    const seq = calls.map((c) => c.path.split("?")[0]);
    expect(seq.slice(seq.indexOf(m.path), seq.lastIndexOf(`/api/${b}/preview`)), "the ticket read after the cancel").toContain(`/api/${b}/ticket`);
  });

  // The old order's session, the market's hours at the drag and once it has ended, and the session its replacement goes in.
  const HOURS: [string | undefined, string, string, string][] = [
    [undefined, "regular", "regular", "regular"],
    ["regular", "post", "post", "regular"],
    ["extended", "pre", "pre", "extended"],
    ["extended", "post", "post", "extended"],
    ["extended", "regular", "regular", "regular"],
    ["extended", "pre", "regular", "regular"],
    ["overnight", "night", "night", "overnight"],
    ["overnight", "pre", "pre", "extended"],
    ["overnight", "night", "pre", "extended"],
    ["overnight", "regular", "regular", "regular"],
  ];
  const where = [["alpaca", "live"], ["alpaca", "paper"], ["webull", "paper"]] as [string, Mode][];
  it.each(where.flatMap(([b, m]) => HOURS.map((x) => [b, m, ...x] as const)))("%s %s, session %s, dragged in %s, ended in %s: what is left is staged for %s hours, and nothing is sent", async (b, m, session, now, then, hours) => {
    clock(now);
    const at2 = `${b}${m === "live" ? "/live" : ""}`;
    const over = ended(at2, b === "webull" ? "CANCELLED" : "canceled", "1");
    const moved = await move(b, m, m, () => (over(), then !== now && clock(then)), session ? { session } : {});
    expect(cancels()).toEqual([[moved.path, { id: 42 }]]);
    expect(at("session").value).toBe(hours);
    const old = session ?? "regular";
    if (old === hours) expect(moved.words()).not.toMatch(/The old order was for/);
    else expect(moved.words()).toContain(`The old order was for ${old} hours, which are not open now: the new one is for ${hours} hours only.`);
    say(form()!, /^preview$/i)!.click();
    await run(1000);
    expect(previews().map((c) => c.path)).toEqual([`/api/${at2}/preview`]);
    expect(previews()[0].body).toMatchObject({ symbol: "SPY", side: "sell", order_type: "limit", qty: "3" });
    expect(previews()[0].body.session || "regular").toBe(hours);
    expect(Number(previews()[0].body.limit_price)).toBe(12.8);
    expect(calls.filter((c) => /\/(arm|send)$/.test(c.path))).toEqual([]);
  });

  it("the order's own hours go with it while the market's are not known, and are said", async () => {
    const m = await move("webull", "paper", "paper", ended("webull", "CANCELLED", "0"), { session: "extended" });
    expect(at("session").value).toBe("extended");
    expect(m.words()).toMatch(/SELL 4 SPY LMT 12\.80, extended hours is in the ticket/);
  });

  it("an order that can't be read before the cancel is not cancelled", async () => {
    answers["/api/webull/ticket"] = DOWN;
    const m = await move("webull", "paper", "paper");
    expect(cancels()).toEqual([]);
    expect(m.words()).toMatch(/could not be read/);
  });

  it("one move at a time, and the next one names what it takes the place of", async () => {
    const m = await move("webull", "paper", "paper", () => {});
    m.drag(3, 13.1);
    await run(500);
    say(m.host, /cancel & refill/i)!.click();
    await run(500);
    expect(cancels(), "the second waits").toEqual([[m.path, { id: 42 }]]);
    expect(m.words()).toMatch(/another order is still being moved/i);
    book.webull = [order(41, 3), order(42, 4, { working: false, state: "CANCELLED" })];
    await run(5000);
    expect(shown()).toEqual(["SPY", "sell", "limit", "4", "12.80"]);
    m.drag(3, 13.1);
    await run(500);
    expect(m.host.textContent).toMatch(/takes the place of SELL 4 SPY LMT 12\.80/);
    expect(cancels()).toHaveLength(1);
  });

  it("goes on to its end when the chart is gone, and says how it ended", async () => {
    const m = await move("webull", "paper", "paper", () => {});
    m.stop();
    m.host.remove();
    book.webull = [order(41, 3), order(42, 4, { working: false, state: "CANCELLED" })];
    await run(5000);
    expect(shown()).toEqual(["SPY", "sell", "limit", "4", "12.80"]);
    expect(document.querySelector(".qs-banner-host")!.textContent).toMatch(/Move SELL 4 SPY at 12\.50.*cancelled.*is in the ticket/);
  });

  it("filled whole before the cancel took: nothing staged, and says it filled", async () => {
    const m = await move("webull", "paper", "paper", ended("webull", "FILLED", "4"));
    expect(cancels()).toEqual([[m.path, { id: 42 }]]);
    none("nothing staged", m.before);
    expect(m.words()).toMatch(/filled/i);
  });

  it.each([
    ["the row never stops working", () => {}],
    ["the ticket can't be read after the cancel", () => (answers["/api/webull/ticket"] = DOWN)],
  ])("%s: nothing staged, and says the old order may still be working", async (_n, after) => {
    const m = await move("webull", "paper", "paper", after);
    await run(180_000);
    expect(cancels()).toEqual([[m.path, { id: 42 }]]);
    none("nothing staged", m.before);
    expect(m.words()).toMatch(/still/i);
  });

  it("the cancel refused: nothing staged, and its answer is shown", async () => {
    answers["/api/webull/cancel"] = { ok: false, words: "Webull refused the cancel." };
    const m = await move("webull", "paper", "paper");
    await run(180_000);
    none("nothing staged", m.before);
    expect(cancels()).toEqual([[m.path, { id: 42 }]]);
    expect(m.words()).toMatch(/refused|still/i);
  });

  it("the warning stays when the waiting order's price was changed in the ticket", async () => {
    const m = await move("webull", "paper", "paper", ended("webull", "CANCELLED", "0"));
    const px = at("limit_price", "limit") as HTMLInputElement;
    px.value = "12.85";
    px.dispatchEvent(new Event("input", { bubbles: true }));
    px.dispatchEvent(new Event("change", { bubbles: true }));
    await run(1000);
    m.drag(3, 13.1);
    await run(500);
    expect(m.host.textContent).toMatch(/takes the place of SELL 4 SPY LMT 12\.85/);
  });

  it.each([
    ["it left the ticket's list", () => (book.webull = [order(41, 3)])],
    ["it filled, with no size", () => (book.webull = [order(41, 3), order(42, 4, { working: false, state: "FILLED", filled_qty: null })])],
  ])("%s: said as ended with its fills not known, and nothing staged", async (_n, after) => {
    const m = await move("webull", "paper", "paper", after);
    expect(cancels()).toEqual([[m.path, { id: 42 }]]);
    none("nothing staged", m.before);
    expect(m.words()).toMatch(/has ended, but how much of it filled could not be read/);
  });

  it.each(["/api/webull/ticket", "/api/webull/cancel"])("one request to %s that is never answered does not hold up the move", async (path) => {
    const read = answers["/api/webull/ticket"];
    let stuck = 1;
    const m = await move("webull", "paper", "paper", () => {
      book.webull = [order(41, 3), order(42, 4, { working: false, state: "CANCELLED" })];
      const slow = (then: any) => (p: string, b: any) => (stuck-- > 0 ? new Promise(() => {}) : then(p, b));
      if (path === "/api/webull/ticket") answers[path] = slow(read);
    }, {}, path === "/api/webull/cancel");
    await run(30_000);
    expect(shown()).toEqual(["SPY", "sell", "limit", "4", "12.80"]);
    expect(m.words()).toMatch(/old order is cancelled/);
  });

  it("a ticket changed during the move is left alone until Put in ticket", async () => {
    const m = await move("webull", "paper", "paper", () => {});
    const size = at("qty") as HTMLInputElement;
    size.value = "77";
    size.dispatchEvent(new Event("input", { bubbles: true }));
    await run(500);
    const typed = shown();
    book.webull = [order(41, 3), order(42, 4, { working: false, state: "CANCELLED" })];
    await run(5000);
    expect(shown()).toEqual(typed);
    expect(m.host.textContent).toMatch(/old order is cancelled\. The ticket was changed meanwhile/);
    say(m.host, /^put in ticket$/i)!.click();
    await run(500);
    expect(shown()).toEqual(["SPY", "sell", "limit", "4", "12.80"]);
  });

  it.each([["webull", "CANCELLED"], ["alpaca", "canceled"]])("%s: the account not read whole when the old order ends: its new order is named, and Put in ticket tries again", async (broker, state) => {
    const path = `/api/${broker}/ticket`;
    const whole = answers[path];
    const m = await move(broker, "paper", "paper", () => {
      answers[path] = async (p: string, b: any) => ({ ...(typeof whole === "function" ? await whole(p, b) : whole), whole: false, positions_fresh: false });
    });
    await run(8000);
    book[broker] = [order(41, 3), order(42, 4, { working: false, state })];
    await run(4000);
    expect(cancels()).toHaveLength(1);
    expect(m.host.textContent).toMatch(/old order is cancelled\. The \w+ PAPER ticket has not read its account yet.*It was to be SELL 4 SPY LMT 12\.80/);
    say(m.host, /^put in ticket$/i)!.click();
    await run(200);
    expect(m.host.textContent, "still not read").toMatch(/has not read its account yet/);
    answers[path] = whole;
    await run(20_000);
    say(m.host, /^put in ticket$/i)!.click();
    await run(20_000);
    expect(shown()).toEqual(["SPY", "sell", "limit", "4", "12.80"]);
  });

  it.each(["webull", "alpaca"])("%s: a failed read after a good one: an order waits, and its size stays once the account is read again", async (broker) => {
    const path = `/api/${broker}/ticket`;
    await move(broker, "paper", "paper");
    const good = answers[path];
    const ask = () => askTicket({ symbol: "SPY", side: "SELL", qty: 4, orderType: "limit", limitPrice: 11, stopPrice: null, runPreview: false });
    delete answers[path];
    await run(20_000);
    expect(ask()).toMatchObject({ ok: false, words: expect.stringMatching(/has not read its account yet/) });
    answers[path] = good;
    await run(20_000);
    expect(ask()).toMatchObject({ ok: true });
    await run(20_000);
    expect(shown()).toEqual(["SPY", "sell", "limit", "4", "11.00"]);
  });

  it("its end takes no other order's question or answer away", async () => {
    const m = await move("webull", "paper", "paper", () => {});
    m.drag(3, 13.1);
    await run(500);
    book.webull = [order(41, 3), order(42, 4, { working: false, state: "CANCELLED" })];
    await run(5000);
    expect(m.host.textContent).toMatch(/Move SELL 3 SPY at 12\.50/);
    expect(m.host.textContent).toMatch(/SELL 4 SPY LMT 12\.80 is in the ticket/);
  });

  describe("an order changed at the broker while its move is asked", () => {
    const asked = async () => {
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
      setActiveBroker("webull", { syncChart: false });
      const read = (working: any[], over: any = {}) => feed([{ ...acct("Webull", false, "webull:paper:w1", working), ...over }]);
      read([work(41, 3), work(42, 4)]);
      const c = chart();
      c.on.drag(c.mark(4).key, 12.8);
      c.on.edge(c.mark(4).key, "end");
      expect(c.host.textContent).toMatch(/Move SELL 4 SPY at 12\.50 .*to 12\.80\?/);
      expect(c.mark(4).words, "the price it works at, then the one asked for").toMatch(/@12\.50 → 12\.80$/);
      return { ...c, read };
    };

    it("at another price: the question and the line say that price, and the same buttons stay", async () => {
      const c = await asked();
      const button = say(c.host, /cancel & refill/i);
      c.read([work(41, 3), { ...work(42, 4), price: 12.6 }]);
      expect(c.host.textContent).toMatch(/Move SELL 4 SPY at 12\.60 .*to 12\.80\?/);
      expect(c.host.textContent).not.toMatch(/12\.50/);
      expect(c.mark(4).words).toMatch(/@12\.60 → 12\.80$/);
      expect(say(c.host, /cancel & refill/i)).toBe(button);
      say(c.host, /^reset$/i)!.click();
      expect([c.mark(4).price, c.mark(4).words]).toEqual([12.6, expect.stringMatching(/@12\.60$/)]);
      expect(c.host.textContent).toBe("");
    });

    it("at the price asked for: nothing is left to ask", async () => {
      const c = await asked();
      c.read([work(41, 3), { ...work(42, 4), price: 12.8 }]);
      expect(c.host.textContent).toBe("");
      expect(c.mark(4).words).toMatch(/@12\.80$/);
    });

    it("filled or cancelled: the question goes and says why, and nothing is cancelled", async () => {
      const c = await asked();
      c.read([work(41, 3)]);
      expect(c.host.textContent).toMatch(/no longer working/);
      expect(say(c.host, /cancel & refill/i)).toBeUndefined();
      expect(c.mark(4)).toBeUndefined();
      expect(cancels()).toEqual([]);
    });

    it("a list that was not read says nothing of the order: the question stays", async () => {
      const c = await asked();
      c.read([], { working_read: false });
      expect(c.host.textContent).toMatch(/Move SELL 4 SPY at 12\.50/);
    });
  });

  it("a dragged order goes back to its own price when its question goes", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    setActiveBroker("webull", { syncChart: false });
    feed([acct("Webull", false, "webull:paper:w1", [work(41, 3), work(42, 4)])]);
    const { mark, on } = chart();
    const drag = (n: number, price: number) => {
      const key = mark(n).key;
      on.drag(key, price);
      on.edge(key, "end");
    };
    drag(4, 12.8);
    expect(mark(4).price).toBe(12.8);
    drag(3, 13.1);
    expect([mark(4).price, mark(3).price]).toEqual([12.5, 13.1]);
    on.cancel(mark(3).key);
    expect(mark(3).price).toBe(12.5);
  });
});

describe("the typed cancel", () => {
  const ME = { when: "x", book: "me", mode: "paper", order_ref: "me-1-SCHB-BUY", order_type: "LMT", side: "BUY", shares: 5, symbol: "SCHB", limit_price: 25.1, state: "working", src: "r" };
  const accounts = (down?: string) =>
    [["Alpaca", false, "alpaca"], ["Alpaca", true, "alpaca/live"], ["Webull", false, "webull"], ["Webull", true, "webull/live"], ["Schwab", true, "a1"], ["Schwab", true, "a2"], ["Kalshi", false, "kalshi"]].map(([b, live, k]: any) => {
      const a: any = acct(b, live, `${b.toLowerCase()}:${k}`, k.length === 2 || k === "kalshi" ? [] : book[k].map((o) => ({ ...work(o.id, Number(o.qty)), symbol: o.symbol })));
      return k === down ? { ...a, read: false, working: [], working_read: false, problem: "not read" } : a;
    });
  /** What a person types, and Everything where it asks which. */
  async function type(line: string) {
    answers["/api/accounts"] ??= {};
    const host = document.createElement("div");
    document.body.append(host);
    const c: any = parseCommand(line);
    await cancelFromCommand(host, c.target);
    await settle();
    say(host, /^everything$/i)?.click();
    await settle();
    return host;
  }
  const row = (host: HTMLElement, text: string) => [...host.querySelectorAll<HTMLElement>(".cx-row")].filter((r) => words(r).includes(text)).pop();
  /** Taps through a row's own Cancel and Yes. */
  async function cancel(host: HTMLElement, text: string) {
    const r = row(host, text)!;
    expect(r, "its row").toBeTruthy();
    for (let i = 0; i < 2 && !cancels().length; i++) {
      const at = r.isConnected ? r : host;
      (say(at, /^yes/i) ?? say(at, /^cancel/i))?.click();
      await settle();
    }
  }

  it("cancel all says No working order when every place was read and none has one", async () => {
    feed(accounts());
    expect((await type("cancel all")).textContent).toMatch(/no working order/i);
  });

  it.each([
    ["Interactive Brokers", "", ["/api/workspace"], /interactive brokers|ibkr|your orders/i],
    ["options", "", ["/api/options/book"], /option/i],
    ["Alpaca PAPER", "alpaca", ["/api/alpaca/ticket"], /alpaca[^.]*paper/i],
    ["Alpaca LIVE", "alpaca/live", ["/api/alpaca/live/ticket"], /alpaca[^.]*live/i],
    ["Webull PAPER", "webull", ["/api/webull/ticket"], /webull[^.]*paper/i],
    ["Webull LIVE", "webull/live", ["/api/webull/live/ticket"], /webull[^.]*live/i],
    ["Schwab's first account", "a1", ["a1"], /schwab[^.]*(111|a1)/i],
    ["Schwab's second account", "a2", ["a2"], /schwab/i],
    ["Schwab", "a1", ["/api/schwab/ticket"], /schwab/i],
    ["Kalshi", "kalshi", ["/api/kalshi", "/api/kalshi/cancel-all"], /kalshi/i],
  ] as [string, string, string[], RegExp][])("cancel all names %s when it could not be read, and never says there is none", async (_n, key, paths, name) => {
    feed(accounts(key));
    const read = answers["/api/schwab/ticket"];
    for (const p of paths)
      if (p.startsWith("/")) answers[p] = () => DOWN;
      else answers["/api/schwab/ticket"] = (q: string) => (query(q, "account") === p ? DOWN : read(q));
    const host = await type("cancel all");
    expect(host.textContent).toMatch(name);
    expect(host.textContent).not.toMatch(/no working order/i);
  });

  it.each([
    ["a Webull LIVE order whose send was unclear", () => (book["webull/live"] = [order(14, 3, { working: false, status: "unclear" })]), "cancel SPY", /Cancel SELL 3 SPY at 12\.50 · Webull LIVE · REAL MONEY\?/],
    ["an Alpaca order whose send was unclear", () => (book.alpaca = [order(11, 3, { working: false, status: "unclear" })]), "cancel SPY", /SELL 3 SPY at 12\.50 · Alpaca PAPER: its answer was not clear.*Look at it at Alpaca/],
    ["an order the app did not send", () => feed([acct("Webull", false, "webull:paper:w1", [work(null, 9)])]), "cancel SPY", /SELL 9 SPY at 12\.50.*can't be cancelled from here: cancel it at Webull/],
    ["a Schwab order that can't be cancelled now", () => (book.a1 = [swOrder("7001", 3, { cancelable: false })]), "cancel SPY", /SELL 3 SPY at 12\.50 \(order 7001\) is working at Schwab/],
    ["a Schwab option on the stock", () => (book.a1 = [swOrder("7001", 3, { symbol: "SPY   270115C00500000", shown: "SPY 01/15/2027 500 C" })]), "cancel SPY", /SPY 01\/15\/2027 500 C/],
  ] as [string, () => void, string, RegExp][])("%s is listed, never called no working order", async (_n, set, line, what) => {
    feed(accounts());
    set();
    const host = await type(line);
    expect(host.textContent).toMatch(what);
    expect(host.textContent).not.toMatch(/no working order/i);
    expect(cancels()).toEqual([]);
  });

  it("Mine says Schwab was left out", async () => {
    feed(accounts());
    const host = document.createElement("div");
    await cancelFromCommand(host, { by: "all", which: "mine" });
    expect(host.textContent).toContain("No working order of yours outside Schwab.");
  });

  it("an answer that comes once its line is closed is said at the edge of the window", async () => {
    book.webull = [order(41, 3)];
    feed(accounts());
    const host = await type("cancel SPY");
    const slow = held({ ok: false, words: "Webull refused: still working." });
    answers["/api/webull/cancel"] = slow.answer;
    say(host, /^yes/i)!.click();
    await settle();
    say(host, /^×$/)!.click();
    slow.go();
    await settle();
    expect(document.querySelector(".qs-banner-host")!.textContent).toMatch(/SELL 3 SPY at 12\.50.*refused: still working/);
  });

  it("a Schwab read that never answers holds back no other order", async () => {
    book.webull = [order(41, 3)];
    feed(accounts());
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    answers["/api/schwab/ticket"] = () => new Promise(() => {});
    const host = document.createElement("div");
    document.body.append(host);
    void cancelFromCommand(host, (parseCommand("cancel SPY") as any).target);
    await settle();
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    expect(host.textContent).toMatch(/Cancel SELL 3 SPY at 12\.50 · Webull PAPER/);
    expect(host.textContent).toMatch(/Schwab's orders could not be read/);
  });

  it("names a size in dollars and a coin's price whole", async () => {
    book["alpaca/live"] = [order(11, 0, { qty: null, notional: "500.00", limit_price: null, side: "buy" }), order(12, 1000000, { symbol: "SHIB/USD", limit_price: "0.00001234" })];
    feed(accounts());
    const host = await type("cancel all");
    expect(host.textContent).toContain("Cancel BUY $500.00 of SPY MARKET · Alpaca LIVE");
    expect(host.textContent).toContain("Cancel SELL 1000000 SHIB/USD at 0.00001234 · Alpaca LIVE");
  });

  const everywhere = () => {
    book = {
      ibkr: [ME], options: [{ order_ref: "me-1-GLDM", underlying: "GLDM", working: true, words: "BUY 1 GLDM CALL", side: "BUY", contracts: 1, limit_price: 1 }],
      alpaca: [order(11, 3, { symbol: "AAPL" })], "alpaca/live": [order(12, 3, { symbol: "BAC" })], webull: [order(41, 3, { symbol: "CVX" }), order(42, 4, { symbol: "CVX" })], "webull/live": [order(14, 3, { symbol: "DIS" })],
      a1: [swOrder("7001", 3, { symbol: "EBAY", shown: "EBAY" })], a2: [swOrder("7002", 4, { symbol: "FDX", shown: "FDX" })], kalshi: [{ order_id: "k1", ticker: "KXTEST-1", name: "KXTEST-1", words: "BUY 5 YES KXTEST-1 at 40¢", left: 5 }],
    };
    feed(accounts());
  };

  it("cancel all lists every place's order and cancels none by itself", async () => {
    everywhere();
    const host = await type("cancel all");
    for (const s of ["SCHB", "GLDM", "AAPL", "BAC", "CVX", "DIS", "EBAY", "FDX", "KXTEST-1"]) expect(words(host)).toContain(s);
    expect(cancels()).toEqual([]);
  });

  it.each([
    ["AAPL", "AAPL", "/api/alpaca/cancel", { id: 11 }], ["BAC", "BAC", "/api/alpaca/live/cancel", { id: 12 }],
    ["CVX", "SELL 4", "/api/webull/cancel", { id: 42 }], ["DIS", "DIS", "/api/webull/live/cancel", { id: 14 }],
    ["EBAY", "EBAY", "/api/schwab/ticket/cancel/confirm", { account: "a1", order_id: "7001", confirm: "tok-1" }],
    ["FDX", "FDX", "/api/schwab/ticket/cancel/confirm", { account: "a2", order_id: "7002", confirm: "tok-1" }],
  ])("cancel %s offers only it, and its Yes posts that order", async (symbol, text, path, body) => {
    everywhere();
    const host = await type(`cancel ${symbol.toLowerCase()}`);
    for (const s of ["SCHB", "AAPL", "BAC", "CVX", "DIS", "EBAY", "FDX"]) expect(row(host, s) !== undefined, s).toBe(s === symbol);
    expect(cancels()).toEqual([]);
    await cancel(host, text);
    expect(cancels()).toEqual([[path, body]]);
  });
});
