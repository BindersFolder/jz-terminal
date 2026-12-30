import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let answers: Record<string, any> = {};
let asked: string[] = [];
vi.mock("../src/api", async (real) => ({
  ...(await real<typeof import("../src/api")>()),
  get: vi.fn(async (path: string) => {
    asked.push(path);
    const data = answers[path.split("?")[0]];
    return data ? { status: 200, data } : { status: 503, data: { error: "no answer" } };
  }),
}));
vi.mock("../src/notices", async (real) => ({ ...(await real<typeof import("../src/notices")>()), say: () => {} }));

import { setBusFactory } from "../src/windows";
import { ACCT_LAYOUT_KEY, defaultAccountsLayout } from "../src/accountsLayout";
import { moneyPage } from "../src/pages/moneywindow";

const acct = (key: string, label: string, o: any = {}) => {
  const [broker, mode] = key.split(":");
  const figures = o.value === undefined ? [] : [{ key: "equity", label: "Value", value: o.value, src: "made up" }, { key: "buying_power", label: "Buying power", value: o.value * 2, src: "made up" }];
  return {
    key, broker: broker[0].toUpperCase() + broker.slice(1), mode, live: mode === "live", label, kind: "stock", read: true, read_at: "2026-12-01T15:00:00Z", age_s: 5, stale: false, problem: null, blocked: null,
    available: o.value ?? null, cash: null, figures, pnls: [{ key: "open", label: "Open P&L", dollars: 5, pct: 1, src: "made up" }], positions: [], positions_read: true, positions_age_s: 5, positions_src: "made up", working: [], working_read: true, hidden: false, ...o,
  };
};
const held = (symbol: string) => ({ symbol, qty: 10, avg: 4, price: 5, value: 50, cost: 40, pl: 10 });
const settle = () => vi.advanceTimersByTimeAsync(1);

let more: HTMLElement;
async function open(accounts: any[]) {
  answers = { "/api/accounts": { accounts, totals: [], moves: [] }, "/api/workspace": { mode: "paper", orders: [], books: [] }, "/api/halts": { as_of: new Date().toISOString(), rows: [], cut: false, stale: false, problem: "" } };
  const root = document.createElement("main");
  more = document.createElement("div");
  document.body.append(root, more);
  moneyPage(root, { more: (...p) => more.append(...p) });
  await settle();
  await settle();
  return root;
}
const part = (root: HTMLElement, title: string) => [...root.querySelectorAll<HTMLElement>(".money-part")].find((p) => p.querySelector("h2")!.textContent === title)!;
const rows = (el: HTMLElement) => [...el.querySelectorAll("tbody tr")].map((r) => [...r.children].map((c) => c.textContent));
const choose = (label: string, value: string) => {
  const s = more.querySelector(`[aria-label="${label}"]`) as HTMLSelectElement;
  s.value = value;
  s.dispatchEvent(new Event("change", { bubbles: true }));
};

let shared: any[] = [];
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
  localStorage.clear();
  asked = [];
  shared = [];
  setBusFactory(() => ({ post: (m: any) => void shared.push(m), on: () => () => {} }));
});
afterEach(async () => {
  document.body.textContent = "";
  await vi.advanceTimersByTimeAsync(60_000);
  vi.useRealTimers();
  setBusFactory(null);
});

describe("the Money window", () => {
  it("real money first; an account with nothing in it is one press away, and the count says how many were not read", async () => {
    const root = await open([
      acct("alpaca:paper", "Alpaca …042", { value: 100 }),
      acct("webull:paper:1", "Webull", { value: 0 }),
      acct("moomoo:live", "Moomoo", { read: false, problem: "not read yet", age_s: null }),
      acct("alpaca:live", "Alpaca …001", { value: 50 }),
    ]);
    const a = part(root, "Accounts");
    expect(rows(a).map((r) => r.slice(0, 5))).toEqual([["Alpaca …001", "LIVE", "$100.00", "$50.00", "+$5.00 +1.00%"], ["Alpaca …042", "PAPER", "$200.00", "$100.00", "+$5.00 +1.00%"]]);
    const press = a.querySelector("button[aria-expanded]") as HTMLButtonElement;
    expect(press.textContent).toBe("2 more, 1 not read ▾");
    press.click();
    expect(rows(a)).toHaveLength(4);
    press.click();
    expect(rows(a)).toHaveLength(2);
  });

  it("says in amber when an account answered without a balance, whatever it held", async () => {
    const blank = { read: false, figures: [], available: null };
    const root = await open([acct("schwab:live", "Schwab …123", { ...blank, positions: [held("ZLTX")] }), acct("webull:live", "Webull", blank)]);
    part(root, "Accounts").querySelector<HTMLButtonElement>("button[aria-expanded]")!.click();
    const marks = [...part(root, "Accounts").querySelectorAll("tbody tr")].map((r) => [r.firstElementChild!.textContent, !!r.querySelector(".warn")]);
    expect(marks).toEqual([["Schwab …123 balance not read", true], ["Webull balance not read", true]]);
  });

  it("an account that could not be read and holds something stays in view, its old figures marked amber", async () => {
    const root = await open([acct("alpaca:paper", "Alpaca …042", { value: 100 }), acct("schwab:x", "Schwab …123", { mode: "live", live: true, problem: "no answer", age_s: 400, positions: [held("ZLTX")] })]);
    expect(rows(part(root, "Accounts"))[0][0]).toBe("Schwab …123 stale 6 min");
    expect(part(root, "Accounts").querySelector("tbody .warn")!.textContent).toContain("stale");
    expect(rows(part(root, "Holdings"))[0].slice(0, 3)).toEqual(["ZLTX ", "Schwab …123 stale 6 min", "LIVE"]);
  });

  it("a holding's press shows it in the other windows and opens its actions", async () => {
    const root = await open([acct("alpaca:paper", "Alpaca …042", { value: 100, positions: [held("QMVR")] })]);
    const h = part(root, "Holdings");
    (h.querySelector("button.sym") as HTMLElement).click();
    expect(shared).toContainEqual(expect.objectContaining({ link: "1", symbol: "QMVR" }));
    expect([...h.querySelectorAll(".money-under a")].map((a) => a.getAttribute("href"))).toEqual(["/?symbol=QMVR", "/ticket?symbol=QMVR"]);
    (h.querySelector("button.sym") as HTMLElement).click();
    expect(h.querySelector(".money-under")).toBeNull();
  });

  it("a filter is for all three tables, and the \"⋯\" says so; what is hidden is not there", async () => {
    localStorage.setItem(ACCT_LAYOUT_KEY, JSON.stringify({ ...defaultAccountsLayout(), modeFilter: "paper" }));
    const root = await open([acct("alpaca:paper", "Alpaca …042", { value: 100, positions: [held("QMVR")] }), acct("alpaca:live", "Alpaca …001", { value: 50, positions: [held("ZLTX")] }), acct("webull:paper:1", "Webull", { value: 9, hidden: true })]);
    const odd = () => more.querySelector<HTMLElement>("[data-odd]")!.dataset.odd;
    expect(rows(part(root, "Accounts")), "the page's own filter is not this window's").toHaveLength(2);
    expect(odd()).toBe("");
    expect(root.textContent).not.toMatch(/hidden|Webull/i);
    choose("PAPER or LIVE", "live");
    expect(rows(part(root, "Accounts")).map((r) => r[0])).toEqual(["Alpaca …001"]);
    expect(rows(part(root, "Holdings")).map((r) => r[0])).toEqual(["ZLTX "]);
    expect(odd()).toBe("LIVE only");
  });

  it("asks its own read once, then the kept readings, and stops when its page goes", async () => {
    const root = await open([acct("alpaca:paper", "Alpaca …042", { value: 100 })]);
    const accounts = () => asked.filter((p) => p.startsWith("/api/accounts"));
    expect(accounts()).toEqual(["/api/accounts?read=1"]);
    await vi.advanceTimersByTimeAsync(30_500);
    expect(accounts()).toEqual(["/api/accounts?read=1", "/api/accounts", "/api/accounts"]);
    expect(asked.filter((p) => p.startsWith("/api/alpaca/ticket")).length, "the orders come without the money strip").toBeGreaterThan(0);
    root.remove();
    await vi.advanceTimersByTimeAsync(20_000);
    const n = asked.length;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(asked.slice(n)).toEqual([]);
  });
});
