import { beforeEach, describe, expect, it, vi } from "vitest";

const reply = { status: 200, data: { accounts: [] as any[], totals: [] as any[] } };
const asked: string[] = [];
vi.mock("../src/api", () => ({
  get: vi.fn(async (path: string) => {
    asked.push(path);
    return reply;
  }),
  errorOf: () => null,
}));

const said: string[][] = [];
vi.mock("../src/notices", async (real) => ({ ...(await real<typeof import("../src/notices")>()), say: (key: string, words: string) => void said.push([key, words]) }));

import { get } from "../src/api";
import { figureName, moneyMode, shortName, stripTotalWords, agedTotals, ageWords, moneyStrip, pickAccount, pickFigure, pickPnl, pnlResult, stripSees, totalWords, type Acct } from "../src/money";
import { accountCard, accountsPage, POLL_EVERY_MS, POLL_FOR_MS, sayLacks, stillReading } from "../src/pages/accounts";

function acct(over: Partial<Acct> = {}): Acct {
  return {
    key: "alpaca:paper",
    broker: "Alpaca",
    mode: "paper",
    live: false,
    label: "Alpaca …789",
    kind: "stock",
    read: true,
    read_at: "2026-12-14T15:00:00Z",
    age_s: 12,
    stale: false,
    problem: null,
    available: 4000,
    cash: 1000,
    figures: [
      { key: "equity", label: "Total Account Value", value: 1500, src: "Alpaca (equity)" },
      { key: "cash", label: "Cash", value: 1000, src: "Alpaca (cash)" },
      { key: "buying_power", label: "Buying power", value: 4000, src: "Alpaca (buying_power)" },
      { key: "options_buying_power", label: "Options BP", value: 900, src: "Alpaca (options_buying_power)" },
    ],
    pnls: [
      { key: "open", label: "Open P&L", dollars: -20, pct: -10, src: "worked out" },
      { key: "day", label: "Day's P&L", dollars: 100, pct: null, src: "equity less last_equity" },
    ],
    positions: [{ symbol: "SPY", qty: 1, avg: 400, price: 500, value: 500, pl: 100 }],
    positions_src: "Alpaca positions",
    orders: { working: 1, filled: 11, failed: 7, src: "this ticket's own orders" },
    view: "/ticket?broker=alpaca",
    note: null,
    ...over,
  };
}

beforeEach(() => {
  localStorage.clear();
  asked.length = 0;
  document.body.replaceChildren();
});

describe("the money strip picks one figure, one P&L and one account, and remembers each", () => {
  it("defaults to buying power and Open P&L, and keeps a pick only while the broker gives it", () => {
    const a = acct();
    expect(pickFigure(a, null)?.key).toBe("buying_power");
    expect(pickFigure(a, "options_buying_power")?.key).toBe("options_buying_power");
    expect(pickFigure(a, "maintenance_margin")?.key).toBe("buying_power");
    expect(pickFigure(acct({ figures: [{ key: "cash", label: "Cash", value: 5, src: "k" }] }), null)?.key).toBe("cash");
    expect(pickFigure(acct({ figures: [] }), null)).toBeNull();
    expect(pickPnl(a, null)?.key).toBe("open");
    expect(pickPnl(a, "day")?.key).toBe("day");
    expect(pickPnl(acct({ pnls: [] }), "day")).toBeNull();
  });

  it("an account picked before is shown while listed, else the first one read", () => {
    const l = [acct({ key: "x", read: false }), acct({ key: "y" }), acct({ key: "z" })];
    expect(pickAccount(l, "z")?.key).toBe("z");
    expect(pickAccount(l, "gone")?.key).toBe("y");
    expect(pickAccount([], null)).toBeNull();
  });

  it("says not read or the age, never a guess, and P&L in dollars and percent", () => {
    expect(ageWords(acct({ read: false, age_s: null }))).toBe("not read");
    expect(ageWords(acct({ age_s: 12 }))).toBe("12 s ago");
    expect(ageWords(acct({ age_s: 200, stale: true }))).toBe("stale 3 min");
    expect(pnlResult(acct().pnls[0])).toBe("−$20.00 −10.00%");
    expect(pnlResult(acct().pnls[1])).toBe("+$100.00");
  });

  it("totals say paper and LIVE apart and what they leave out", () => {
    expect(totalWords({ side: "paper", available: { value: 250, left_out: 0 } })).toBe("PAPER $250.00");
    expect(totalWords({ side: "live", available: { value: 200, left_out: 1 } })).toBe("LIVE $200.00 (1 not read)");
    expect(totalWords({ side: "live", available: { value: null, left_out: 2 } })).toBe("LIVE not read");
  });

  it("the strip reads only /api/accounts, never with read=1, and shows the remembered picks", async () => {
    reply.data = {
      accounts: [acct(), acct({ key: "webull:live:A1", broker: "Webull", mode: "live", live: true, label: "Webull Individual Margin" })],
      totals: [
        { side: "paper", available: { value: 4000, left_out: 0 } },
        { side: "live", available: { value: 4000, left_out: 0 } },
      ],
    };
    localStorage.setItem("acct.pick", "webull:live:A1");
    localStorage.setItem("acct.fig.webull:live:A1", "options_buying_power");
    localStorage.setItem("acct.pnl.webull:live:A1", "day");
    const el = moneyStrip();
    document.body.append(el);
    await vi.waitFor(() => expect(el.textContent).toContain("Options BP $900.00"));
    expect(asked).toEqual(["/api/accounts"]);
    expect(el.textContent).toContain("LIVE Webull Individual Margin");
    expect(el.textContent).toContain("Day +$100.00");
    expect(el.textContent).toContain("Filled 11");
    expect([...el.querySelectorAll(".money-total")]).toEqual([]);
    expect(el.querySelector(".money-live-read")?.textContent).toBe("LIVE READING");
    expect(el.querySelector(".money-acct .money-mode")?.classList.contains("money-real")).toBe(true);
  });

  it("the orders dropdown counts and links, and has no cancel", async () => {
    reply.data = { accounts: [acct()], totals: [] };
    const el = moneyStrip();
    document.body.append(el);
    await vi.waitFor(() => expect(el.textContent).toContain("Filled 11"));
    const btn = [...el.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Filled"))!;
    btn.click();
    const t = el.textContent ?? "";
    expect(t).toContain("Working Orders: 1");
    expect(t).toContain("Filled Today: 11");
    expect(t).toContain("Canceled & Failed: 7");
    expect(el.querySelector('a[href="/ticket?broker=alpaca"]')?.textContent).toBe("View All Orders");
    expect(t.toLowerCase()).not.toContain("cancel all");
  });

  it("a strip read answered after the Accounts page's newer read never shows over it", async () => {
    let answer: (r: any) => void = () => {};
    vi.mocked(get).mockImplementationOnce(async (path: string) => {
      asked.push(path);
      return new Promise((res) => (answer = res));
    });
    const el = moneyStrip();
    document.body.append(el);
    await vi.waitFor(() => expect(asked).toEqual(["/api/accounts"]));
    stripSees({ accounts: [acct()], totals: [] });
    expect(el.textContent).toContain("BP $4,000.00");
    const older = acct({ figures: [{ key: "buying_power", label: "Buying power", value: 111, src: "Alpaca (buying_power)" }] });
    answer({ status: 200, data: { accounts: [older], totals: [] } });
    await new Promise((r) => setTimeout(r, 0));
    expect(el.textContent).toContain("BP $4,000.00");
    expect(el.textContent).not.toContain("$111.00");
  });

  it("the account list marks a stale figure", async () => {
    reply.data = { accounts: [acct({ age_s: 200, stale: true }), acct({ key: "y", label: "Fresh one" })], totals: [] };
    const el = moneyStrip();
    document.body.append(el);
    await vi.waitFor(() => expect(el.textContent).toContain("PAPER Alpaca …789"));
    el.querySelector<HTMLButtonElement>(".money-acct")!.click();
    const rows = [...el.querySelectorAll('[role="menuitemradio"]')].map((b) => b.textContent);
    expect(rows[0]).toBe("PAPER Alpaca …789 BP $4,000.00 stale");
    expect(rows[1]?.trim()).toBe("PAPER Alpaca Fresh one BP $4,000.00");
  });
});

describe("money display", () => {
  const paper = acct({
    key: "p", broker: "Webull", label: "Webull PAPER CASH · …KYB", available: 912756.8,
    figures: [
      { key: "buying_power", label: "Buying power", value: 912756.8, src: "balance" },
      { key: "option_buying_power", label: "Options BP", value: 100000, src: "options" },
    ],
    pnls: [{ key: "open", label: "Open P&L", dollars: 8, pct: 2, worked: true, src: "lines" }],
  });
  const live = acct({ key: "l", live: true, label: "Alpaca …T63" });
  const demo = acct({ key: "d", mode: "demo", broker: "Kalshi", label: "Kalshi Demo", figures: [], available: null, read: false });
  const all = [paper, live, demo, { ...live, key: "l2" }, { ...paper, key: "hidden", hidden: true }];
  const mount = (accounts = all) => {
    const el = moneyStrip();
    document.body.append(el);
    stripSees({ accounts });
    return el;
  };
  const click = (el: HTMLElement, selector: string) => el.querySelector<HTMLElement>(selector)!.click();
  const key = (word: string) => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: word, bubbles: true }));
  const rows = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>(".money-choice")].filter(x => !x.closest("[hidden]"));

  it("uses the flag, display label and masked tail, including when the type follows the id", () => {
    expect(moneyMode(live)).toBe("LIVE");
    expect(moneyMode(acct({ mode: "live" }))).toBe("PAPER");
    for (const plan of ["401k", "403b", "457b", "529"]) {
      expect(shortName(acct({ label: "Alpaca ABC12345 " + plan }))).toBe(`Alpaca ${plan} …2345`);
    }
    expect(shortName(demo)).toBe("Kalshi");
    expect(shortName(paper)).toBe("Webull Cash …KYB");
    expect(shortName(live)).toBe("Alpaca …T63");
    expect(shortName(acct({ broker: "Schwab", label: "Schwab …314 (ROTH IRA)" }))).toBe("Schwab Roth IRA …314");
    expect(shortName(acct({ broker: "Moomoo", label: "Moomoo ABCDE1234 (MARGIN)" }))).toBe("Moomoo Margin …1234");
    const name = (key: string, label = "Other") => figureName({ key, label, value: 0, src: "" });
    expect(["option_buying_power", "options_buying_power", "day_buying_power", "daytrading_buying_power", "overnight_buying_power", "night_trading_buying_power", "regt_buying_power", "non_marginable_buying_power", "settled", "unsettled", "equity", "portfolio_value", "positions_value", "available_funds", "unknown"].map(k => name(k)))
      .toEqual(["Options BP", "Options BP", "Intraday BP", "Intraday BP", "Overnight BP", "Night trading BP", "Reg T BP", "Non-marginable BP", "Settled cash", "Unsettled cash", "Value", "Portfolio value", "Positions value", "Available funds", "Other"]);
    expect(name("cash", "Cash available")).toBe("Cash available");
    expect(name("equity", "Total assets")).toBe("Total assets");
  });

  it("selects in response order, groups only the picker and preserves disclosure through refresh", () => {
    const cross = mount();
    expect(cross.querySelector<HTMLElement>(".money-acct")!.textContent).toBe("PAPER Webull Cash …KYB");
    cross.querySelector<HTMLElement>(".money-acct")!.click();
    expect(rows(cross).map(r => r.dataset.choice)).toEqual(["p"]);
    cross.remove();

    const wbLive = { ...live, broker: "Webull", label: "Webull …T63" };
    const wbDemo = { ...demo, broker: "Webull", label: "Webull Demo" };
    const wbAll = [paper, wbLive, wbDemo, { ...wbLive, key: "l2" }, { ...paper, key: "hidden", hidden: true }];
    const el = mount(wbAll);
    const trigger = el.querySelector<HTMLElement>(".money-acct")!;
    expect(trigger.textContent).toBe("LIVE Webull …T63");
    trigger.click();
    expect(rows(el).map(r => r.dataset.choice)).toEqual(["l", "l2"]);
    expect(el.querySelector(".money-toggle")?.textContent).toBe("Show paper (2)");
    click(el, ".money-toggle");
    expect(rows(el).map(r => r.dataset.choice)).toEqual(["l", "l2", "p", "d"]);
    expect(rows(el)[3].textContent).toContain("– not read");
    expect(el.querySelector(".money-toggle")?.textContent).toBe("Hide paper (2)");
    click(el, ".money-toggle");
    stripSees({ accounts: wbAll });
    expect(document.activeElement).toBe(el.querySelector(".money-toggle"));
    expect(document.activeElement?.getAttribute("data-choice")).toBe("paper-toggle");
    el.querySelector<HTMLElement>(".money-list:not([hidden])")!.focus();
    key("ArrowUp");
    expect(document.activeElement).toBe(el.querySelector(".money-toggle"));
    expect(rows(el)).toHaveLength(2);
    expect(localStorage.length).toBe(0);
    key("Home");
    expect(document.activeElement).toBe(rows(el)[0]);
    key("ArrowDown");
    expect(document.activeElement).toBe(rows(el)[1]);
    key("End");
    expect(document.activeElement).toBe(el.querySelector(".money-toggle"));
    key("ArrowUp");
    rows(el)[1].click();
    expect(document.activeElement).toBe(trigger);
    expect(localStorage.getItem("acct.pick")).toBe("l2");
    trigger.click();
    expect(rows(el)).toHaveLength(2);
    click(el, ".money-toggle");
    stripSees({ accounts: wbAll });
    expect(rows(el)).toHaveLength(4);
    key("Escape");
    expect(document.activeElement).toBe(trigger);
    for (const a of [wbLive, paper, wbDemo]) {
      stripSees({ accounts: [a] });
      trigger.click();
      expect(rows(el)).toHaveLength(1);
      expect(el.querySelector(".money-toggle")).toBeNull();
      document.body.click();
      expect(trigger.getAttribute("aria-expanded")).toBe("false");
    }
  });

  it("previews the exact selection, compares keys, and restores saved figures after a fallback", () => {
    localStorage.setItem("acct.fig.p", "option_buying_power");
    const second = { ...paper, key: "other", available: 4000000, figures: [{ ...paper.figures[0], value: 4000000 }] };
    const el = mount([paper, second]);
    const pairs = () => [...el.querySelectorAll(".money-choice .money-pair")].map(x => x.textContent);
    expect(el.querySelector(".money-pnl")?.textContent).toBe("Open +$8.00 +2.00% ≈");
    click(el, ".money-pnl");
    expect(el.querySelector(".money-list:not([hidden])")?.textContent).toContain("Open P&L +$8.00 +2.00% ≈");
    click(el, ".money-acct");
    expect(pairs()).toEqual(["Options BP $100,000.00", "BP $912,756.80", "BP $4,000,000.00"]);
    expect(pairs()[0]).toBe(el.querySelector(".money-figure")?.textContent);
    stripSees({ accounts: [{ ...paper, available: 100000 }] });
    expect(pairs()).toEqual(["Options BP $100,000.00", "BP $100,000.00"]);
    stripSees({ accounts: [{ ...paper, available: null, figures: [{ key: "cash", label: "Cash", value: 25, src: "cash" }] }] });
    expect(pairs()).toEqual(["Cash $25.00", "BP –"]);
    stripSees({ accounts: [paper] });
    expect(pairs()[0]).toBe("Options BP $100,000.00");
    click(el, ".money-figure");
    click(el, '[data-choice="buying_power"]');
    click(el, ".money-acct");
    expect(pairs()).toEqual(["BP $912,756.80"]);
    stripSees({ accounts: [{ ...paper, hidden: true }, live] });
    expect(el.querySelector(".money-acct")?.textContent).toBe("LIVE Alpaca …T63");
    expect(el.querySelector(".money-list:not([hidden])")).toBeNull();
    expect(el.textContent).not.toContain("912,756");
  });

  it("keeps Available out of the Accounts page's shared formatter", async () => {
    const t = { side: "live", available: { value: 0, left_out: 2 }, hidden: 1 };
    expect(stripTotalWords(t)).toBe("LIVE Available $0.00 (2 not read)");
    expect(stripTotalWords({ ...t, available: {} })).toBe("LIVE Available not read");
    reply.data = { accounts: [live], totals: [t] };
    const root = document.createElement("div");
    document.body.append(root);
    accountsPage(root);
    await vi.waitFor(() => expect(root.querySelector(".money-sums")?.textContent).toBe("Available: LIVE $0.00 (2 not read)"));
  });

  it("ages the open picker and totals through failed polls, skipping hidden and detached tabs", async () => {
    vi.useFakeTimers();
    try {
      reply.data = { accounts: [{ ...live, age_s: 75 }], totals: [{ side: "live", available: { value: 1 } }] };
      const el = moneyStrip();
      document.body.append(el);
      await vi.advanceTimersByTimeAsync(0);
      click(el, ".money-acct");
      reply.data = {} as typeof reply.data;
      await vi.advanceTimersByTimeAsync(15000);
      expect(el.querySelector(".money-status")?.textContent).toBe("");
      expect(ageWords({ ...live, age_s: 75 }, 16)).toBe("stale 1 min");
      await vi.advanceTimersByTimeAsync(15000);
      expect(el.querySelector(".money-status")?.textContent).toBe("stale");
      expect(el.querySelector(".money-live-read")?.textContent).toBe("STALE");
      vi.spyOn(document, "hidden", "get").mockReturnValue(true);
      await vi.advanceTimersByTimeAsync(15000);
      el.remove();
      await vi.advanceTimersByTimeAsync(30000);
      expect(asked).toEqual(Array(3).fill("/api/accounts"));
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.restoreAllMocks();
      vi.useRealTimers();
    }
  });
});

describe("the Accounts page card", () => {
  const moves = [
    { broker: "Kalshi", how: "page", url: "/kalshi", src: "k" },
    { broker: "Alpaca", how: "site", src: "a" },
  ];

  it("names each figure's source and read time, and says to move at the broker itself", () => {
    const c = accountCard(acct(), moves);
    const b = [...c.querySelectorAll("button.sourced")].find((x) => x.textContent === "$900.00")!;
    expect(b.getAttribute("data-src")).toContain("Alpaca (options_buying_power)");
    expect(b.getAttribute("data-src")).toContain("2026-12-14T15:00:00Z");
    const move = [...c.querySelectorAll("span")].find((x) => x.textContent === "Move at Alpaca")!;
    expect(move.getAttribute("title")).toBe("a");
    expect(c.querySelector('a[target="_blank"]')).toBeNull();
    expect(c.textContent).not.toContain("Maintenance");
  });

  it("Move at opens the broker's own site in a new tab, https only, telling it nothing", () => {
    const site = [{ broker: "Alpaca", how: "site", url: "https://app.example.test/", src: "a" }];
    const a = accountCard(acct(), site).querySelector<HTMLAnchorElement>('a[target="_blank"]')!;
    expect(a.textContent).toBe("Move at Alpaca");
    expect(a.getAttribute("href")).toBe("https://app.example.test/");
    expect(a.getAttribute("rel")).toBe("noopener noreferrer");
    expect(a.hasAttribute("data-nav")).toBe(false);
    for (const url of ["http://app.example.test/", "javascript:alert(1)", "https://a b/"]) {
      const c = accountCard(acct(), [{ broker: "Alpaca", how: "site", url, src: "a" }]);
      expect(c.querySelector('a[target="_blank"]')).toBeNull();
      expect(c.textContent).toContain("Move at Alpaca");
    }
  });

  it("shows the week's and longer P&L under the day's, with their source and since when", () => {
    const week = { key: "week", label: "Week's P&L", dollars: -40, from: "2026-12-14", late: false, missing: 0, worked: true, src: "value less deposits" };
    const month = { ...week, key: "month", label: "Month's P&L", dollars: 70, from: "2026-12-10", late: true, missing: 1, worked: false };
    const c = accountCard(acct({ periods: [week, month, { ...month, key: "year", label: "Year's P&L" }] }), moves);
    const lines = [...c.querySelector(".money-periods")!.children].map((x) => x.textContent);
    expect(lines).toEqual(["Week's P&L", "−$40.00 ≈", "Month's P&L", "+$70.00 since Dec 10, 1 day missing"]);
    expect([...c.querySelectorAll(".money-periods .sourced")].map((x) => x.classList.contains("down"))).toEqual([true, false]);
    expect(c.querySelector(".money-periods .sourced")?.getAttribute("data-src")).toBe("value less deposits");
    expect(accountCard(acct(), moves).querySelector(".money-periods")).toBeNull();
  });

  it("an account that was not read is amber with its reason, not while the read is on its way, and one read and empty is quiet", () => {
    const card = (over: Partial<Acct>) => {
      const c = accountCard(acct({ positions: [], working: [], figures: [], available: null, ...over }), moves);
      const why = [...c.querySelectorAll("*")].find((e) => !e.children.length && e.textContent === "no answer");
      return [c.querySelector(".acct-bal-empty")?.className.includes("warn") ?? null, !!why?.closest(".warn")];
    };
    expect(card({ read: false, read_at: null, problem: "no answer" })).toEqual([true, true]);
    expect(card({ read: false, read_at: null, problem: "no answer", reading: true })).toEqual([false, false]);
    expect(card({ read: true, problem: "no answer" })).toEqual([null, false]);
  });

  it("shows every figure once: the worth large, cash and buying power under it, the rest after them", () => {
    const c = accountCard(acct(), moves);
    expect(c.querySelector("button.acct-bal-main")?.textContent).toBe("$1,500.00");
    const words = [...c.querySelectorAll(".acct-bal-pill")].map((x) => x.textContent);
    expect(words).toEqual(["Cash $1,000.00", "Buying power $4,000.00", "Options BP $900.00"]);
    const lines = [...c.querySelector(".money-pnls")!.children].map((x) => x.textContent);
    expect(lines).toEqual(["Open P&L", "−$20.00 −10.00%", "Day's P&L", "+$100.00"]);
    expect([...c.querySelectorAll(".money-pnls .sourced")].map((x) => x.className.match(/up|down/)?.[0])).toEqual(["down", "up"]);
  });

  it("names what is held and shows its lines on Show", () => {
    const c = accountCard(acct({ positions: [{ symbol: "QMVR", qty: 1 }, { symbol: "BRNQ", qty: 2 }] }), moves);
    const table = c.querySelector("table.dense") as HTMLElement;
    expect(c.querySelector(".money-held span")?.textContent).toBe("2 held: QMVR, BRNQ");
    expect(table.hidden).toBe(true);
    const show = c.querySelector(".money-held button") as HTMLButtonElement;
    show.click();
    expect(table.hidden).toBe(false);
    expect(show.getAttribute("aria-expanded")).toBe("true");
  });

  it("a read in trouble is amber on its card, whatever the account last held, and is said once for one that held nothing", () => {
    const bad = { problem: "timed out", read: false };
    expect(accountCard(acct(bad), moves).querySelector(".note.warn")?.textContent).toBe("timed out");
    const empty = acct({ ...bad, positions: [] });
    const c = accountCard(empty, moves);
    expect(c.querySelector(".note.warn")?.textContent).toBe("timed out");
    said.length = 0;
    sayLacks([acct(bad), empty, acct({ note: "One account holds both." }), acct({ periods: [], periods_why: "deposits not read" }), acct({ ...bad, positions: [], hidden: true })]);
    expect(said).toEqual([
      ["account.not-read", "Alpaca …789: timed out"],
      ["account.alpaca-lacks", "One account holds both."],
      ["account.periods-lacks", "Alpaca …789: No Week's P&L: deposits not read."],
    ]);
  });

  it("says ticket off: orders blocked beside the figures, which still show", () => {
    const c = accountCard(acct({ blocked: "ticket off: orders blocked" }), moves);
    const b = c.querySelector(".money-blocked")!;
    expect(b.textContent).toBe("ticket off: orders blocked");
    expect(b.nextElementSibling?.classList.contains("money-figs")).toBe(true);
    expect(accountCard(acct(), moves).querySelector(".money-blocked")).toBeNull();
  });

  it("lists the broker's working orders with their source and says why positions were not read", () => {
    const work = [
      { symbol: "SPY", side: "SELL", qty: 2, filled: 0, price: 51.5, kind: "LIMIT", status: "SUBMITTED" },
      { symbol: "QQQ", side: "BUY", qty: 3, filled: 1, price: null, kind: "MARKET", status: "PARTIAL_FILLED" },
    ];
    const src = "Webull's live working orders, GET /trading/orders/open-orders/list, as the Accounts page last read them";
    const c = accountCard(acct({ working: work, working_read: true, working_read_at: "2026-12-14T15:00:00Z", working_src: src }), moves);
    const t = c.querySelector(".money-working")!;
    expect(t.getAttribute("title")).toBe(`${src}; read 2026-12-14T15:00:00Z`);
    const rows = [...t.querySelectorAll("tr")].map((r) => [...r.children].map((x) => x.textContent));
    expect(rows[0]).toEqual(["Working", "Side", "Shares", "Price", "Status"]);
    expect(rows[1][0]).toBe("SPY");
    expect(rows[1][1]).toBe("SELL");
    expect(rows[1][4]).toBe("SUBMITTED");
    expect(rows[2][2]).toContain("filled");
    expect(rows[2][3]).toBe("MARKET");
    const none = accountCard(acct({ working: [], working_read: true, working_src: src }), moves);
    expect(none.textContent).toContain("No working orders.");
    expect(accountCard(acct(), moves).querySelector(".money-working")).toBeNull();
    const why = "positions and orders not read: ticket open, as it last read them";
    expect(accountCard(acct({ held_why: why }), moves).querySelector(".money-held-why")?.textContent).toBe(why);
  });

  it("says reading… on a card whose page-open read has not landed", () => {
    expect(accountCard(acct({ reading: true }), moves).querySelector(".money-reading")?.textContent).toBe(" · reading…");
    expect(accountCard(acct(), moves).querySelector(".money-reading")).toBeNull();
    expect(stillReading([acct(), acct({ reading: true })])).toBe(true);
    expect(stillReading([acct(), acct({ reading: false })])).toBe(false);
    expect(stillReading([acct({ periods: [], periods_why: "deposits not read" })])).toBe(true);
    expect(stillReading([acct({ periods: [], periods_why: "closed trades not counted" })])).toBe(false);
  });

  it("opening the page reads, then asks again while a card is reading and stops once none is", async () => {
    vi.useFakeTimers();
    try {
      const root = document.createElement("div");
      document.body.appendChild(root);
      reply.data.accounts = [acct(), acct({ key: "webull:live:A", reading: true })];
      asked.length = 0;
      accountsPage(root);
      await vi.advanceTimersByTimeAsync(0);
      expect(asked).toEqual(["/api/accounts?read=1"]);
      expect(root.querySelectorAll(".money-reading").length).toBe(1);
      await vi.advanceTimersByTimeAsync(POLL_EVERY_MS);
      expect(asked).toEqual(["/api/accounts?read=1", "/api/accounts"]);
      reply.data.accounts = [acct(), acct({ key: "webull:live:A", reading: false })];
      await vi.advanceTimersByTimeAsync(POLL_EVERY_MS);
      expect(asked.length).toBe(3);
      expect(root.querySelectorAll(".money-reading").length).toBe(0);
      await vi.advanceTimersByTimeAsync(POLL_EVERY_MS * 5);
      expect(asked.length).toBe(3);
      reply.data.accounts = [acct({ reading: true })];
      asked.length = 0;
      const refresh = [...root.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Refresh")!;
      refresh.disabled = false;
      refresh.click();
      await vi.advanceTimersByTimeAsync(POLL_FOR_MS + POLL_EVERY_MS * 3);
      expect(asked[0]).toBe("/api/accounts?read=1");
      expect(asked.length).toBeLessThanOrEqual(1 + POLL_FOR_MS / POLL_EVERY_MS + 1);
      const n = asked.length;
      await vi.advanceTimersByTimeAsync(POLL_EVERY_MS * 5);
      expect(asked.length).toBe(n);
      root.remove();
    } finally {
      reply.data.accounts = [];
      vi.useRealTimers();
    }
  });

  it("Kalshi links to its own Move cash; an account not read shows why and no figures", () => {
    const k = accountCard(acct({ broker: "Kalshi", key: "kalshi:demo", mode: "demo", view: "/kalshi" }), moves);
    expect(k.querySelector('a[href="/kalshi"].btn')?.textContent).toBe("Move cash");
    const off = accountCard(acct({ read: false, age_s: null, figures: [], pnls: [], positions: [], problem: "ticket off (Setup): not read" }), moves);
    expect(off.textContent).toContain("ticket off (Setup): not read");
    expect(off.textContent).toContain("not read");
    expect(off.querySelector("table")).toBeNull();
    expect(off.textContent).not.toContain("Nothing held.");
  });

  it("says Nothing held only when the positions read answered, and Alpaca only of its stock", () => {
    const empty = { positions: [] as any[], broker: "Webull" };
    expect(accountCard(acct({ ...empty, positions_read: true }), moves).textContent).toContain("Nothing held.");
    const unread = accountCard(acct({ ...empty, positions_read: false, problem: "positions: timed out" }), moves);
    expect(unread.textContent).not.toContain("Nothing held.");
    expect(unread.textContent).toContain("Positions not read.");
    const alpaca = accountCard(acct({ positions: [], positions_read: true }), moves).textContent;
    expect(alpaca).toContain("No stock positions.");
    expect(alpaca).not.toContain("Nothing held.");
  });

  it("marks each line's Value and P&L as worked out, and says the positions' own age when apart", () => {
    const c = accountCard(acct({ lines_worked: "worked out: Value is price × shares", positions_read: true, positions_age_s: 40 }), moves, 5);
    const ths = [...c.querySelectorAll("th")];
    expect(ths.map((t) => t.textContent)).toEqual(["Symbol", "Qty", "Avg cost", "Price", "Value ≈", "P&L ≈"]);
    expect(ths[4].getAttribute("title")).toBe("worked out: Value is price × shares");
    expect(c.textContent).toContain("Positions 45 s ago");
    const same = accountCard(acct({ positions_read: true, positions_age_s: 12 }), moves);
    expect(same.textContent).not.toContain("Positions 12 s ago");
  });

  it("totals count stale again as the ages move, without a new read", () => {
    const totals = [{ side: "paper", available: { value: 4000, stale: 0, left_out: 0 } }];
    const accts = [acct({ age_s: 80 })];
    expect(totalWords(agedTotals(totals, accts, 0)[0])).toBe("PAPER $4,000.00");
    expect(totalWords(agedTotals(totals, accts, 15)[0])).toBe("PAPER $4,000.00 (1 stale)");
    expect(totals[0].available.stale).toBe(0);
  });

  it("each broker's stale count in the totals moves with the ages too", () => {
    const totals = [
      {
        side: "paper",
        available: { value: 5000, stale: 0, left_out: 0 },
        by_broker: [
          { broker: "Alpaca", available: 4000, counted: 1, stale: 0, left_out: 0 },
          { broker: "Webull", available: 1000, counted: 1, stale: 0, left_out: 0 },
        ],
      },
    ];
    const accts = [acct({ age_s: 80 }), acct({ key: "webull:paper", broker: "Webull", age_s: 10, available: 1000 })];
    const aged = agedTotals(totals, accts, 15)[0];
    expect(aged.available.stale).toBe(1);
    expect(aged.by_broker.map((b: any) => b.stale)).toEqual([1, 0]);
    expect(totals[0].by_broker[0].stale).toBe(0);
  });

  it("an age keeps moving from the read, turning stale past 90 s, and a worked-out P&L says so", () => {
    expect(ageWords(acct({ age_s: 12 }), 30)).toBe("42 s ago");
    expect(ageWords(acct({ age_s: 80 }), 15)).toBe("stale 1 min");
    const w = { key: "open", label: "Open P&L", dollars: 5, pct: null, src: "worked out: x", worked: true };
    expect(pnlResult(w)).toBe("+$5.00 ≈");
    expect(totalWords({ side: "live", available: { value: 200, stale: 1, left_out: 1 } })).toBe("LIVE $200.00 (1 stale, 1 not read)");
  });

  it("View All Orders on a LIVE ticket's card says the ticket opens on paper", () => {
    const link = (a: Acct) => [...accountCard(a, moves).querySelectorAll("a")].find((x) => x.textContent === "View All Orders")!;
    expect(link(acct({ live: true, mode: "live" })).getAttribute("title")).toBe("The ticket opens on paper");
    expect(link(acct({ key: "webull:live:A1", broker: "Webull", live: true, mode: "live", view: "/ticket?broker=webull" })).getAttribute("title")).toBe("The ticket opens on paper");
    expect(link(acct()).hasAttribute("title")).toBe(false);
    expect(link(acct({ broker: "Kalshi", live: true, mode: "live", view: "/kalshi" })).hasAttribute("title")).toBe(false);
  });

  it("a Moomoo card has no View All Orders and says it is read only", () => {
    const m = [{ broker: "Moomoo", how: "site", url: "https://x.example/", src: "m" }];
    const c = accountCard(acct({ key: "moomoo:live:7634", broker: "Moomoo", live: true, mode: "live", view: "", blocked: "no Moomoo ticket yet: read only" }), m);
    const words = [...c.querySelectorAll("a")].map((x) => x.textContent);
    expect(words).not.toContain("View All Orders");
    expect(words).toContain("Move at Moomoo");
    expect(c.querySelector(".money-blocked")?.textContent).toBe("no Moomoo ticket yet: read only");
  });

  it("a LIVE account is framed in red", () => {
    const c = accountCard(acct({ live: true, mode: "live" }), moves);
    expect(c.classList.contains("money-live")).toBe(true);
    expect(c.querySelector("h3 .bad")?.textContent).toBe("LIVE");
  });
});
