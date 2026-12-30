import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Acct } from "../src/money";
import type { Period } from "../src/periods";

type Answer = { status: number; data: any };
let answer: (path: string) => Answer | Promise<Answer>;
const asked: string[] = [];
const posted: string[] = [];
vi.mock("../src/api", () => {
  const send = async (path: string) => {
    posted.push(path);
    return { status: 200, data: {} };
  };
  return {
    get: vi.fn(async (path: string) => {
      asked.push(path);
      return answer(path);
    }),
    post: send,
    put: send,
    del: send,
    errorOf: (r: Answer) => (r.status === 200 ? null : (r.data?.error ?? `HTTP ${r.status}`)),
    onWireClock: () => () => {},
  };
});

const NOW = Date.parse("2026-12-23T15:00:00Z");
const PLAIN = "/api/accounts";
const OPEN = "/api/accounts?read=1";

function acct(over: Partial<Acct> = {}): Acct {
  const age = over.age_s === undefined ? 4 : over.age_s;
  return {
    key: "alpaca:live",
    broker: "Alpaca",
    mode: "live",
    live: true,
    label: "Alpaca …789",
    kind: "stock",
    read: true,
    read_at: new Date(NOW - (age ?? 0) * 1000).toISOString(),
    age_s: age,
    stale: false,
    problem: null,
    available: 4000,
    cash: 1000,
    figures: [{ key: "equity", label: "Total Account Value", value: 1500, src: "x" }],
    pnls: [{ key: "day", label: "Day's P&L", dollars: 100, pct: null, src: "x" }],
    positions: [],
    positions_read: true,
    positions_age_s: age,
    positions_src: "long stock positions only (coins and shorts not listed)",
    working: [],
    working_read: true,
    working_age_s: age,
    held_why: null,
    orders: { working: 0, filled: 0, failed: 0, src: "" },
    view: "",
    note: null,
    blocked: null,
    ...over,
  };
}
/** A line as the server gives it. `per`: the shares one unit stands for, null where the broker does not say; `price` is then the value of one unit. */
const held = (symbol: string, qty: number, avg: number | null, price: number | null, per: number | null = 1) => ({
  symbol,
  qty,
  avg,
  price: per === null ? null : price,
  value: price === null ? null : qty * price * (per ?? 1),
  cost: avg === null || per === null ? null : avg * qty * per,
  pl: avg === null || price === null || per === null ? null : Math.round((price - avg) * qty * per * 100) / 100,
});
const gives = (...accounts: Acct[]) => (answer = () => ({ status: 200, data: { accounts, totals: [] } }));

let hidden = false;
let ends: (() => void)[] = [];
const to = { go: vi.fn(), trade: vi.fn(), logout: vi.fn(), full: vi.fn() };
const settle = () => vi.advanceTimersByTimeAsync(0);

async function open(which: "accounts" | "more" = "accounts") {
  const root = document.createElement("main");
  root.className = `ph-page ph-${which}`;
  document.body.replaceChildren(root);
  const view = which === "accounts" ? (await import("../src/phone/accounts")).accountsView : (await import("../src/phone/more")).moreView;
  const end = view(root, to);
  ends.push(end);
  await settle();
  return { root, end };
}
const cards = (root: Element) => [...root.querySelectorAll<HTMLElement>(".ph-acct")];
const text = (root: Element, sel: string) => root.querySelector(sel)?.textContent ?? "";
const show = (v: boolean) => {
  hidden = !v;
  document.dispatchEvent(new Event("visibilitychange"));
};

beforeEach(() => {
  vi.resetModules();
  vi.useFakeTimers({ now: NOW });
  localStorage.clear();
  sessionStorage.clear();
  asked.length = posted.length = 0;
  hidden = false;
  ends = [];
  for (const f of Object.values(to)) f.mockReset();
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
});
afterEach(() => {
  for (const end of ends) end();
  document.body.replaceChildren();
  vi.useRealTimers();
});

describe("real money", () => {
  const PL = ".ph-day .ph-gap";
  const plOf = (c: Element) => [...c.querySelectorAll(".ph-row")].find((r) => r.firstElementChild?.textContent === "Day's P&L")?.lastElementChild?.textContent;

  it("the big number is what the accounts are worth, never what was lost, and the loss is named", async () => {
    gives(
      acct({ key: "f", broker: "Webull", label: "MARGIN · …0001", figures: [{ key: "equity", label: "", value: 0, src: "" }], pnls: [] }),
      acct({ key: "w", broker: "Webull", label: "MARGIN · …0002", figures: [{ key: "equity", label: "", value: 729.87, src: "" }], pnls: [{ key: "open", label: "", dollars: 16.63, pct: null, src: "" }, { key: "day", label: "", dollars: -134.67, pct: null, src: "" }] }),
    );
    const { root } = await open();
    expect(text(root, ".ph-total")).toMatch(/^LIVE · REAL MONEY\$729\.87in 2 live accountsDay's P&L−\$134\.67/);
    expect(text(root, ".ph-sum")).toBe("$729.87");
    expect(root.querySelector(".ph-sum")!.className).not.toMatch(/up|down/);
    expect(root.querySelector(PL)!.classList.contains("down")).toBe(true);
    expect(text(root, ".ph-total")).toContain("Webull's Day's P&L is its own figure.");
    expect(cards(root).map(plOf)).toEqual(["not given", "−$134.67"]);
    expect(cards(root)[1].textContent).toContain("Account value$729.87Day's P&L−$134.67Open P&L+$16.63Can buy with");
  });

  it("adds live accounts only, and names the live ones it leaves out", async () => {
    gives(
      acct({ key: "p", mode: "paper", live: false, pnls: [{ key: "day", label: "", dollars: 9000, pct: null, src: "" }] }),
      acct({ key: "a", pnls: [{ key: "day", label: "", dollars: -90, pct: null, src: "" }] }),
      acct({ key: "w", broker: "Webull", label: "MARGIN · …4321", pnls: [{ key: "day", label: "", dollars: 30.5, pct: null, src: "" }] }),
      acct({ key: "s", broker: "Schwab", label: "Schwab …222", figures: [], pnls: [] }),
      acct({ key: "m", broker: "Moomoo", label: "Moomoo …555", read: false, read_at: null, age_s: null, figures: [], pnls: [] }),
      acct({ key: "h", hidden: true, pnls: [{ key: "day", label: "", dollars: 5000, pct: null, src: "" }] }),
    );
    const { root } = await open();
    expect(text(root, ".ph-sum")).toBe("$3,000.00");
    expect(text(root, PL)).toBe("−$59.50");
    const words = text(root, ".ph-total");
    expect(words).toContain("in 2 of 4 live accounts");
    expect(words).toContain("No value from Schwab …222, Moomoo …555.");
    expect(words).toContain("Schwab …222 (no day figure)");
    expect(words).toContain("Moomoo …555 (not read)");
    expect(cards(root)).toHaveLength(5);
    expect(root.textContent).not.toContain("hidden");
    expect(cards(root).map((c) => text(c, ".ph-tag"))).toEqual(["LIVE", "LIVE", "LIVE", "LIVE", "PAPER"]);
  });

  it("gives no number when no live account gave one", async () => {
    gives(acct({ pnls: [] }), acct({ key: "p", mode: "paper", live: false }));
    const { root } = await open();
    expect(text(root, PL)).toBe("No figure");
    gives(acct({ mode: "paper", live: false }));
    const none = (await open()).root;
    expect(text(none, ".ph-sum")).toBe("No live account");
    expect(none.querySelector(PL)).toBeNull();
  });

  it("marks what is worked out here, and says what it counts at each broker", async () => {
    const day = (dollars: number, worked: boolean): Acct["pnls"] => [{ key: "day", label: "", dollars, pct: null, src: "", worked }];
    const webull = acct({ key: "w", broker: "Webull", label: "CASH · …4321", pnls: day(30, false) });
    gives(acct({ key: "a", pnls: day(5000, true) }), webull);
    const first = (await open()).root;
    expect(text(first, PL)).toBe("+$5,030.00 ≈");
    expect(cards(first).map(plOf)).toEqual(["+$5,000.00 ≈", "+$30.00"]);
    expect(text(first, ".ph-total")).toContain("Day's P&L ≈ is worked out here. Alpaca: change in account value, deposits included.");
    expect(text(first, ".ph-total")).not.toContain("Schwab");

    gives(webull, acct({ key: "s", broker: "Schwab", label: "Schwab …222", pnls: day(-4, true) }));
    const second = (await open()).root;
    expect(text(second, PL)).toBe("+$26.00 ≈");
    expect(text(second, ".ph-total")).toContain("Day's P&L ≈ is worked out here. Schwab: the positions it lists now.");

    gives(webull);
    const third = (await open()).root;
    expect(text(third, PL)).toBe("+$30.00");
    expect(text(third, ".ph-stack")).not.toContain("≈");
  });

  it("dims an Open P&L worked out from old positions and says how old, and says what it is", async () => {
    const pnls = (worked: boolean): Acct["pnls"] => [{ key: "open", label: "", dollars: 120, pct: null, src: "", worked }];
    const openOf = (c: Element) => [...c.querySelectorAll(".ph-row")].find((r) => r.firstElementChild?.textContent === "Open P&L")!.lastElementChild!;
    const what = "Open P&L ≈ is worked out here: price less average cost, times what is held.";
    gives(acct({ key: "a", age_s: 20, positions_age_s: 2400, pnls: pnls(true) }), acct({ key: "b", age_s: 20, positions_age_s: 20, pnls: pnls(true) }), acct({ key: "w", broker: "Webull", label: "CASH · …4321", age_s: 20, positions_age_s: 2400, pnls: pnls(false) }));
    const [old, now, own] = cards((await open()).root);
    expect(openOf(old).textContent).toBe("+$120.00 ≈, 40 min ago");
    expect(openOf(old).className).toBe("ph-gap ph-dim");
    expect(openOf(now).textContent).toBe("+$120.00 ≈");
    expect(openOf(now).className).toContain("up");
    expect(old.textContent).toContain(what);
    // Webull gives its own, read with the money.
    expect(openOf(own).textContent).toBe("+$120.00");
    expect(own.textContent).not.toContain(what);
  });

  it("does not say a broker gave no value before any was read", async () => {
    gives(acct({ key: "a", read: false, reading: true, figures: [], pnls: [] }));
    expect(text((await open()).root, ".ph-sum")).toBe("Not read yet");
    gives(acct({ key: "s", broker: "Schwab", label: "Schwab …222", figures: [], pnls: [] }), acct({ key: "a", read: false, reading: true, figures: [], pnls: [] }));
    expect(text((await open()).root, ".ph-sum")).toBe("Not read yet");
    gives(acct({ key: "a", figures: [], pnls: [] }));
    expect(text((await open()).root, ".ph-sum")).toBe("No value given");
  });

  it("says what a paper account's worked out figure counts on its own card, not under real money", async () => {
    const day = (dollars: number, worked: boolean): Acct["pnls"] => [{ key: "day", label: "", dollars, pct: null, src: "", worked }];
    const webull = acct({ key: "w", broker: "Webull", label: "CASH · …4321", pnls: day(30, false) });
    const paper = (over: Partial<Acct> = {}) => acct({ key: "p", label: "Alpaca …111", mode: "paper", live: false, pnls: day(900, true), ...over });
    const says = "Day's P&L ≈ is worked out here. Alpaca: change in account value, deposits included.";
    gives(webull, paper());
    const { root } = await open();
    expect(text(root, PL)).toBe("+$30.00");
    expect(text(root, ".ph-total")).not.toMatch(/≈|Alpaca/);
    const [real, own] = cards(root);
    expect(real.textContent).not.toContain("≈");
    expect(plOf(own)).toBe("+$900.00 ≈");
    expect(own.textContent).toContain(says);

    // A live one's words stay under the sum it is in, and are said once.
    gives(acct({ key: "a", pnls: day(5000, true) }), paper());
    const both = (await open()).root;
    expect(text(both, ".ph-total")).toContain(says);
    expect(cards(both).map((c) => c.textContent!.includes(says))).toEqual([false, true]);

    // No figure with the mark, no words for it.
    gives(webull, paper({ age_s: 60 * 60 * 15 }));
    expect(text((await open()).root, ".ph-stack")).not.toContain("≈");
  });

  const period = (key: string, dollars: number, from: string, over: Partial<Period> = {}): Period => ({ key, label: `${key[0].toUpperCase()}${key.slice(1)}'s P&L`, dollars, from, late: false, missing: 0, worked: false, src: "", ...over });
  const rowsOf = (el: Element) => [...el.querySelectorAll(".ph-span")].map((r) => [...r.children].map((c) => c.textContent).join(" "));

  it("on the first day shows the week alone, since that day, under Day's P&L", async () => {
    const late = { late: true };
    gives(acct({ broker: "Webull", label: "CASH · …4321", periods: ["week", "month", "year"].map((k) => period(k, 123.45, "2026-12-23", late)) }));
    const { root } = await open();
    const row = "Week's P&L +$123.45 since Dec 23";
    expect(rowsOf(root.querySelector(".ph-total")!)).toEqual([row]);
    expect(rowsOf(cards(root)[0])).toEqual([row]);
    expect(text(root, ".ph-total")).toMatch(/Day's P&L\+\$100\.00.*Week's P&L\+\$123\.45since Dec 23Available/);
    expect(cards(root)[0].textContent).toContain("Day's P&L+$100.00Week's P&L+$123.45since Dec 23Can buy with");
  });

  it("before the open says that today is not in Webull's yet", async () => {
    gives(acct({ broker: "Webull", label: "CASH · …4321", periods: [period("week", 100, "2026-12-21", { waits: true })] }));
    const { root } = await open();
    const row = "Week's P&L +$100.00 today counts from 9:30";
    expect(rowsOf(root.querySelector(".ph-total")!)).toEqual([row]);
    expect(rowsOf(cards(root)[0])).toEqual([row]);
  });

  it("adds up the live accounts that have a period, says what each lacks, and names the rest", async () => {
    const worked = { worked: true, late: true };
    gives(
      acct({ key: "a", periods: [period("week", 40, "2026-12-21", { worked: true }), period("month", 70, "2026-12-14", worked), period("year", 70, "2026-12-14", worked)] }),
      acct({ key: "w", broker: "Webull", label: "CASH · …4321", periods: [period("week", -50, "2026-12-21", { missing: 1 }), period("month", -90, "2026-12-10", { late: true, missing: 2 }), period("year", -90, "2026-12-10", { late: true, missing: 2 })] }),
      acct({ key: "s", broker: "Schwab", label: "Schwab …222", periods: [], periods_why: "closed trades not counted" }),
      acct({ key: "p", mode: "paper", live: false, label: "Alpaca …111", periods: [period("week", 9000, "2026-12-21", { worked: true })] }),
    );
    const { root } = await open();
    const total = root.querySelector(".ph-total")!;
    expect(rowsOf(total)).toEqual(["Week's P&L −$10.00 ≈", "Month's P&L −$20.00 ≈"]);
    expect(total.textContent).toContain("Week's P&L: Webull Cash …4321 1 day missing.");
    expect(total.textContent).toContain("Month's P&L: Alpaca …789 since Dec 14; Webull Cash …4321 since Dec 10, 2 days missing.");
    expect(total.textContent).toContain("Alpaca deposits and withdrawals are not in Week's P&L, Month's P&L.");
    expect(total.textContent).toContain("Not in Week's P&L, Month's P&L: Schwab …222 (closed trades not counted).");
    const [, webull, schwab, paper] = cards(root);
    expect(rowsOf(webull)).toEqual(["Week's P&L −$50.00 1 day missing", "Month's P&L −$90.00 since Dec 10, 2 days missing"]);
    expect(schwab.textContent).toContain("No Week's P&L: closed trades not counted.");
    expect(rowsOf(paper)).toEqual(["Week's P&L +$9,000.00 ≈"]);
    expect(paper.textContent).toContain("Alpaca deposits and withdrawals are not in Week's P&L.");
  });

  it("gives no figure, and says why, while Alpaca's deposits are not read", async () => {
    gives(acct({ periods: [], periods_why: "deposits not read" }));
    const { root } = await open();
    expect(text(root, ".ph-total .ph-why")).toContain("No Week's P&L: Alpaca …789 (deposits not read).");
    expect(cards(root)[0].textContent).toContain("No Week's P&L: deposits not read.");
    expect(rowsOf(root)).toEqual([]);
  });

  it("leaves a card that counts in no sum out of the total, as the program's own total does", async () => {
    const keyless = { ...acct({ key: "m", broker: "Moomoo", label: "Moomoo", read: false, read_at: null, age_s: null, figures: [], pnls: [], problem: "no live trade key yet" }), uncounted: true };
    gives(acct(), keyless);
    const { root } = await open();
    expect(text(root, ".ph-total")).toContain("$1,500.00in 1 live account");
    expect(text(root, ".ph-total")).not.toContain("Moomoo");
    expect(cards(root)[1].textContent).toContain("no live trade key yet");
  });

  it("has real money and paper apart, each with its own sum to buy with", async () => {
    gives(acct({ key: "p", mode: "paper", live: false, available: 900 }), acct({ key: "a", available: 100 }), acct({ key: "w", broker: "Webull", label: "CASH · …4321", available: 50 }));
    const { root } = await open();
    const heads = [...root.querySelectorAll(".ph-total")];
    expect(heads.map((x) => x.querySelector("b")!.textContent)).toEqual(["LIVE · REAL MONEY", "PAPER · DEMO"]);
    expect(heads.map((x) => text(x, ".ph-avail"))).toEqual(["Available$150.00", "Available$900.00"]);
    expect([...root.querySelectorAll(".ph-total, .ph-acct")].map((x) => (x.classList.contains("ph-acct") ? text(x, ".ph-tag") : "side"))).toEqual(["side", "LIVE", "LIVE", "side", "PAPER"]);
  });

  it("what a figure counts is behind a ?, which stays open while the page reads again", async () => {
    gives(acct({ note: "One account holds both." }));
    const { root } = await open();
    const notes = root.querySelector<HTMLDetailsElement>(".ph-acct .ph-why")!;
    expect(notes.open).toBe(false);
    expect(notes.textContent).toMatch(/^\?One account holds both\./);
    notes.open = true;
    gives(acct({ note: "One account holds both.", available: 7 }));
    await vi.advanceTimersByTimeAsync(60_000);
    expect(root.querySelector<HTMLDetailsElement>(".ph-acct .ph-why")).toBe(notes);
    expect(notes.open).toBe(true);
  });

  it("an account never read is amber only while it holds something", async () => {
    const off = { read: false, read_at: null, age_s: null, figures: [], pnls: [], problem: "sign in at the broker" };
    gives(acct({ key: "m", broker: "Moomoo", label: "Moomoo", ...off }), acct({ key: "s", broker: "Schwab", label: "Schwab …222", ...off, positions: [held("ZLTX", 5, 4, 5)] }));
    const { root } = await open();
    expect(cards(root).map((c) => c.querySelectorAll(".ph-warn").length)).toEqual([0, 2]);
    expect(cards(root)[0].textContent).toContain("sign in at the broker");
  });

  it("leaves out a figure last read on an earlier New York day, and says an old one is old", async () => {
    gives(acct({ key: "y", label: "Alpaca …111", age_s: 60 * 60 * 15 }), acct({ key: "o", label: "Alpaca …222", age_s: 300, pnls: [{ key: "day", label: "", dollars: 7, pct: null, src: "" }] }));
    const { root } = await open();
    expect(text(root, PL)).toBe("+$7.00");
    expect(text(root, ".ph-total")).toContain("Alpaca …111 (last read on an earlier day)");
    expect(text(root, ".ph-total")).toContain("Alpaca …222, read 5 min ago");
    expect(plOf(cards(root)[0])).toBe("last read on an earlier day");
  });
});

describe("a card says what was read and what was not", () => {
  it("never puts cash in the account value's place, and never says nothing is held when it was not read", async () => {
    gives(
      acct({ key: "s", broker: "Schwab", label: "Schwab …222", figures: [{ key: "cash", label: "Cash", value: 90, src: "" }], available: 5000, cash: 90, working_read: false, orders: { working: 1, filled: 0, failed: 0, src: "" } }),
      acct({ key: "w", broker: "Webull", label: "CASH · …9876", positions_read: false, working_read: false, orders: null, held_why: "positions and orders: read by the ticket only" }),
    );
    const { root } = await open();
    const [s, w] = cards(root);
    expect(s.textContent).toContain("Account valuenot given");
    expect(s.textContent).toContain("Can buy with$5,000.00");
    expect(s.textContent).toContain("1 working order from this program");
    expect(w.textContent).toContain("Positions not read");
    expect(w.textContent).toContain("Working orders not read");
    expect(w.textContent).toContain("read by the ticket only");
    expect(w.textContent).not.toContain("Nothing held");
    expect(w.textContent).not.toContain("No working orders");
  });

  it("gives positions and orders their own age", async () => {
    gives(acct({ broker: "Webull", label: "CASH · …1", positions: [held("ABCD", 5, 4, 5)], positions_age_s: 7200, working_age_s: 7200 }));
    const { root } = await open();
    expect(root.textContent).toContain("read 4 s ago");
    expect(root.textContent).toContain("Positions are old: read 2 h ago");
    expect(root.textContent).toContain("Orders are old: read 2 h ago");
    expect(root.querySelector(".ph-pos")!.classList.contains("is-old")).toBe(true);
  });

  it("turns old while it is looked at", async () => {
    gives(acct());
    const { root } = await open();
    expect(cards(root)[0].classList.contains("is-old")).toBe(false);
    answer = () => ({ status: 503, data: { error: "busy" } });
    await vi.advanceTimersByTimeAsync(95_000);
    expect(cards(root)[0].classList.contains("is-old")).toBe(true);
    expect(cards(root)[0].textContent).toContain("old: read 1 min ago");
    expect(text(root, "[role=status]")).toMatch(/Could not read the accounts just now: .* What follows is from 1 min ago\./);
  });

  it("shows an outside word as words, and no account key", async () => {
    gives(acct({ key: "webull:live:SECRET99", problem: "<img src=x onerror=alert(1)>", positions: [held("<b>X</b>", 1, 1, 1)] }));
    const { root } = await open();
    expect(root.querySelector("img")).toBeNull();
    expect(root.textContent).toContain("<img src=x onerror=alert(1)>");
    expect(root.querySelector(".ph-stack")!.outerHTML).not.toContain("SECRET99");
  });
});

describe("positions and working orders", () => {
  it("opens the Trade tab from a stock row only", async () => {
    const bad = ["SPY   261218C00600000", "/ESH27", "MESH7", "BRK/B", "brk.b"];
    gives(acct({ broker: "Schwab", positions: [held("ABCD", 500, 4.3, 4.12), held("BRK.B", 2, 400, 410), ...bad.map((s) => held(s, 1, 2, 200))] }), acct({ key: "k", broker: "Kalshi", kind: "prediction", positions: [held("KXGOLD yes", 1, 0.4, 0.5), held("GOLD", 1, 0.4, 0.5)] }));
    const { root } = await open();
    const rows = [...root.querySelectorAll<HTMLElement>(".ph-pos")];
    expect(rows).toHaveLength(9);
    expect(rows.filter((r) => r.tagName === "BUTTON").map((r) => r.dataset.sym)).toEqual(["ABCD", "BRK.B"]);
    for (const r of rows) r.click();
    expect(to.trade.mock.calls).toEqual([["ABCD"], ["BRK.B"]]);
    expect(rows[0].textContent).toContain("ABCD 500 at $4.30");
    expect(rows[0].textContent).toContain("−$90.00");
    expect(rows[0].textContent).toContain("−4.19%");
  });

  it("gives an option's profit as the server counted it, and says so where the broker gives too little", async () => {
    gives(acct({ positions: [held("PQRS261218C00600000", 2, 6.05, 5.34, 100), held("PQRS261218P00600000", 2, 6.45, 645, null), held("ABCD", -100, 200, 210), held("LMNO", 10, null, 12), held("WXYZ", 10, 3, null)] }));
    const { root } = await open();
    const [option, unknown, short, noAvg, noPrice] = [...root.querySelectorAll<HTMLElement>(".ph-pos")].map((r) => r.textContent!);
    expect(option).toContain("now $5.34");
    expect(option).toContain("−$142.00");
    expect(option).toContain("−11.74%");
    expect(option).not.toContain("no profit given");
    expect(unknown).toContain("worth $1,290.00, no profit given for this");
    expect(unknown).not.toMatch(/%|now /);
    expect(short).toContain("short 100 at $200.00");
    expect(short).toContain("−$1,000.00");
    expect(short).toContain("−5.00%");
    expect(noAvg).toContain("average not given");
    expect(noAvg).not.toContain("%");
    expect(noPrice).toContain("no price given");
    for (const stock of [short, noAvg, noPrice]) expect(stock).not.toContain("no profit given");
  });

  it("says that a holding gives no profit, whatever its symbol looks like, when its price is not per share", async () => {
    gives(acct({ broker: "Schwab", positions: [held("912ABCD12", 10_000, 98.5, 0.99, null), held("WXYZ", 500, 1, 1, null)] }));
    const { root } = await open();
    const [bill, fund] = [...root.querySelectorAll<HTMLElement>(".ph-pos")].map((r) => r.textContent!);
    expect(bill).toContain("worth $9,900.00, no profit given for this");
    expect(fund).toContain("worth $500.00, no profit given for this");
    for (const r of [bill, fund]) expect(r).not.toMatch(/%|now |[+−]/);
  });

  it("lists working orders as words, with nothing to press", async () => {
    const o = { symbol: "ABCD", side: "SELL", qty: 500, filled: 100, price: 4.6, kind: "LIMIT", status: "PARTIAL_FILLED", id: 7, ours: true };
    gives(acct({ working: [o, { ...o, id: null, ours: false, kind: "stop", price: null, filled: 0, status: "new" }] }));
    const { root } = await open();
    const card = cards(root)[0];
    expect(card.textContent).toContain("Cancel in Trade");
    expect(card.textContent).toContain("Sell 500 ABCD, limit $4.60");
    expect(card.textContent).toContain("partial filled, 100 filled");
    expect(card.textContent).toContain("Sell 500 ABCD, stop, price not given");
    expect(card.textContent).toContain("cancel it at the broker");
    expect(card.querySelectorAll("button")).toHaveLength(0);
    expect(posted).toEqual([]);
  });
});

describe("how often it asks", () => {
  it("asks the brokers once on open, then only the kept readings", async () => {
    gives(acct());
    await open();
    expect(asked.filter((p) => p === OPEN)).toHaveLength(1);
    const plain = asked.length;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(asked.filter((p) => p === OPEN)).toHaveLength(1);
    expect(asked.length - plain).toBe(4);
  });

  it("does not ask the brokers again when the tab is opened again within 30 s, and Refresh waits as long", async () => {
    gives(acct());
    const first = await open();
    first.end();
    await vi.advanceTimersByTimeAsync(10_000);
    const { root } = await open();
    expect(asked.filter((p) => p === OPEN)).toHaveLength(1);
    const again = root.querySelector<HTMLButtonElement>(".ph-again")!;
    expect(again.disabled).toBe(true);
    await vi.advanceTimersByTimeAsync(25_000);
    expect(again.disabled).toBe(false);
    again.click();
    await settle();
    expect(asked.filter((p) => p === OPEN)).toHaveLength(2);
    expect(again.disabled).toBe(true);
  });

  it("asks every 2 s while a broker is being read, and stops when it landed or after 2 min", async () => {
    gives(acct({ reading: true }));
    await open();
    asked.length = 0;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(asked.length).toBe(5);
    gives(acct());
    await vi.advanceTimersByTimeAsync(2_000);
    asked.length = 0;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(asked.length).toBeLessThanOrEqual(1);
    gives(acct({ reading: true }));
    await vi.advanceTimersByTimeAsync(120_000);
    asked.length = 0;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(asked.length).toBe(2);
  });

  it("asks nothing while the page is out of sight, and once on return", async () => {
    gives(acct({ reading: true }));
    await open();
    show(false);
    asked.length = 0;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(asked).toEqual([]);
    show(true);
    await settle();
    expect(asked).toEqual([PLAIN]);
  });

  it("stops everything when its view ends, a read on its way too", async () => {
    let land!: (a: Answer) => void;
    answer = (p) => (p === OPEN ? new Promise<Answer>((r) => (land = r)) : { status: 200, data: { accounts: [acct()], totals: [] } });
    const { root, end } = await open();
    end();
    const was = root.innerHTML;
    root.remove();
    land({ status: 200, data: { accounts: [], totals: [] } });
    await vi.advanceTimersByTimeAsync(16_000);
    asked.length = 0;
    show(false);
    show(true);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(asked).toEqual([]);
    expect(root.innerHTML).toBe(was);
  });

  it("asks nothing after its end, though the page it drew is still up", async () => {
    gives(acct({ reading: true }));
    const { root, end } = await open();
    await vi.advanceTimersByTimeAsync(5_000);
    end();
    asked.length = 0;
    expect(root.isConnected).toBe(true);
    await vi.advanceTimersByTimeAsync(120_000);
    show(false);
    show(true);
    await settle();
    expect(asked).toEqual([]);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("uses the frame's strip when there is one", async () => {
    gives(acct());
    const { moneyStrip } = await import("../src/money");
    const root = document.createElement("main");
    document.body.replaceChildren(moneyStrip(), root);
    ends.push((await import("../src/phone/accounts")).accountsView(root, to));
    await settle();
    expect(document.querySelectorAll(".money-strip")).toHaveLength(1);
    expect(cards(root)).toHaveLength(1);
  });

  it("hands nothing to the frame's strip from a read that lands after its end", async () => {
    let land!: (a: Answer) => void;
    answer = (p) => (p === OPEN ? new Promise<Answer>((r) => (land = r)) : { status: 200, data: { accounts: [acct()], totals: [] } });
    const { moneyStrip, onAccounts } = await import("../src/money");
    const root = document.createElement("main");
    document.body.replaceChildren(moneyStrip(), root);
    const end = (await import("../src/phone/accounts")).accountsView(root, to);
    await settle();
    const heard = vi.fn();
    const stop = onAccounts(heard);
    end();
    heard.mockClear();
    land({ status: 200, data: { accounts: [], totals: [] } });
    await settle();
    expect(heard).not.toHaveBeenCalled();
    stop();
  });

  it("says a first read that failed, in place of any number", async () => {
    answer = () => ({ status: 503, data: { error: "The program is busy" } });
    const { root } = await open();
    expect(text(root, "[role=status]")).toBe("Could not read the accounts just now: The program is busy.");
    expect(root.querySelector(".ph-sum")).toBeNull();
    gives(acct());
    await vi.advanceTimersByTimeAsync(15_000);
    expect(root.querySelector<HTMLElement>("[role=status]")!.hidden).toBe(true);
    expect(cards(root)).toHaveLength(1);
  });
});

describe("rows stay put", () => {
  it("draws nothing new while a finger is down or its tap can still land, then catches up", async () => {
    gives(acct({ positions: [held("ABCD", 1, 1, 2)] }));
    const { root } = await open();
    const row = root.querySelector<HTMLElement>(".ph-pos")!;
    row.dispatchEvent(new Event("touchstart", { bubbles: true }));
    gives(acct({ positions: [held("ZZZZ", 1, 1, 2), held("ABCD", 1, 1, 2)] }));
    await vi.advanceTimersByTimeAsync(15_000);
    expect(row.dataset.sym).toBe("ABCD");
    window.dispatchEvent(new Event("touchend"));
    await vi.advanceTimersByTimeAsync(100);
    row.click();
    expect(to.trade).toHaveBeenLastCalledWith("ABCD");
    await vi.advanceTimersByTimeAsync(300);
    expect([...root.querySelectorAll<HTMLElement>(".ph-pos")].map((r) => r.dataset.sym)).toEqual(["ZZZZ", "ABCD"]);
  });

  it("still tells the age under a finger, and draws again when the lift was lost to another app", async () => {
    gives(acct({ positions: [held("ABCD", 1, 1, 2)] }));
    const { root } = await open();
    const row = root.querySelector<HTMLElement>(".ph-pos")!;
    row.dispatchEvent(new Event("touchstart", { bubbles: true }));
    answer = () => ({ status: 503, data: { error: "busy" } });
    await vi.advanceTimersByTimeAsync(30_000);
    expect(text(root, ".ph-top")).toContain("checked 30 s ago");
    expect(row.dataset.sym).toBe("ABCD");
    gives(acct({ positions: [held("ZZZZ", 1, 1, 2)] }));
    show(false);
    show(true);
    await settle();
    expect(root.querySelector<HTMLElement>(".ph-pos")!.dataset.sym).toBe("ZZZZ");
  });

  it("keeps the same elements when only a number changed", async () => {
    gives(acct({ positions: [held("ABCD", 1, 1, 2)] }));
    const { root } = await open();
    const row = root.querySelector(".ph-pos");
    gives(acct({ positions: [held("ABCD", 1, 1, 3)] }));
    await vi.advanceTimersByTimeAsync(15_000);
    expect(root.querySelector(".ph-pos")).toBe(row);
    expect(row!.textContent).toContain("+$2.00");
  });
});

describe("More", () => {
  const rows = (root: Element) => [...root.querySelectorAll<HTMLButtonElement>("button")];

  it("lists the full layout's pages that have no tab, the bots' last", async () => {
    const { root } = await open("more");
    expect([...root.querySelectorAll(".ph-link b")].map((b) => b.textContent)).toEqual(["Options", "Ticket", "Market", "In play", "Bots", "News", "Watches", "Ideas", "Kalshi", "Replay", "Research", "Logs", "Limits", "Books", "Setup", "Strategies", "Missed fill", "Notices", "Full layout"]);
    expect([...root.querySelectorAll(".ph-link .ph-dim")].every((s) => s.textContent!.length > 5)).toBe(true);
    rows(root)[0].click();
    expect(to.go).toHaveBeenCalledWith("/options");
    rows(root).find((b) => b.textContent!.startsWith("Full layout"))!.click();
    expect(to.full).toHaveBeenCalledOnce();
  });

  it("leaves no page of the full layout unlisted without a reason", async () => {
    const { PAGES } = await import("../src/nav");
    const { phonePath } = await import("../src/phone/mode");
    const { root } = await open("more");
    const names = [...root.querySelectorAll(".ph-link b")].map((b) => b.textContent);
    expect(PAGES.filter((p) => !phonePath(p.path).startsWith("/phone") && !names.includes(p.name)).map((p) => p.path)).toEqual([]);
  });

  it("logs out at the second tap within 4 s only", async () => {
    const { root, end } = await open("more");
    const out = rows(root).at(-1)!;
    out.click();
    expect(out.textContent).toBe("Tap again to log out");
    await vi.advanceTimersByTimeAsync(4_000);
    expect(out.textContent).toBe("Log out");
    out.click();
    expect(to.logout).not.toHaveBeenCalled();
    out.click();
    expect(to.logout).toHaveBeenCalledOnce();
    out.click();
    end();
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("the styles stay inside the phone layout", () => {
  it.each(["accounts.css", "askj.css"])("%s", async (file) => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/phone/${file}`, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const selectors = [...css.matchAll(/([^{}]+)\{/g)].flatMap((m) => m[1].trim().split(/,(?![^(]*\))/));
    expect(selectors.length).toBeGreaterThan(10);
    for (const s of selectors) expect(s.trim()).toMatch(file === "askj.css" ? /^\.phone-app \.ph-askj\b/ : /^\.phone-app /);
  });
});
