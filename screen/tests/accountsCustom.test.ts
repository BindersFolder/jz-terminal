import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const reply = { status: 200, data: { accounts: [] as any[], totals: [] as any[], moves: [] as any[] } };
const asked: string[] = [];
vi.mock("../src/api", () => ({
  get: vi.fn(async (path: string) => {
    asked.push(path);
    return reply;
  }),
  errorOf: () => null,
}));

import {
  ACCT_LAYOUT_KEY,
  UNGROUPED_ID,
  addSection,
  aggregateHoldings,
  assignAccountToSection,
  buildGroupedSections,
  defaultAccountsLayout,
  deleteSection,
  filterAccounts,
  groupByBrokerPreset,
  isZeroAccount,
  loadAccountsLayout,
  moveAccountBefore,
  moveSection,
  renameSection,
  reorderAccountInSection,
  resetAccountsLayout,
  saveAccountsLayout,
  toggleSectionCollapsed,
  toggleSectionHidden,
} from "../src/accountsLayout";
import { accountsPage } from "../src/pages/accounts";
import type { Acct } from "../src/money";

function acct(over: Partial<Acct> = {}): Acct {
  return {
    key: "alpaca:paper",
    broker: "Alpaca",
    mode: "paper",
    live: false,
    label: "Alpaca Paper",
    kind: "stock",
    read: true,
    read_at: "2026-12-18T15:00:00Z",
    age_s: 5,
    stale: false,
    problem: null,
    available: 1000,
    cash: 1000,
    figures: [{ key: "buying_power", label: "Buying power", value: 1000, src: "Alpaca" }],
    pnls: [],
    positions: [],
    positions_read: true,
    positions_src: "Alpaca positions",
    working: [],
    working_read: true,
    working_src: "Alpaca orders",
    orders: { working: 0, filled: 0, failed: 0, src: "table orders" },
    view: "/ticket?broker=alpaca",
    note: null,
    ...over,
  };
}

const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};

beforeEach(() => {
  localStorage.clear();
  asked.length = 0;
  reply.data = { accounts: [], totals: [], moves: [] };
});

afterEach(() => {
  document.body.replaceChildren();
});

describe("accountsLayout pure helpers", () => {
  it("supports custom header CRUD, reordering, collapse, hide, account assignment, and drag-drop", () => {
    let p = defaultAccountsLayout();
    p = addSection(p, "Active Day");
    p = addSection(p, "Swing & Long");
    expect(p.sections.map((s) => s.title)).toEqual(["Active Day", "Swing & Long"]);

    p = renameSection(p, "sec-1", "Scalp Desk");
    p = renameSection(p, UNGROUPED_ID, "Archive");
    expect(p.sections[0].title).toBe("Scalp Desk");
    expect(p.ungroupedTitle).toBe("Archive");

    p = assignAccountToSection(p, "schwab:live", "sec-1");
    p = assignAccountToSection(p, "alpaca:paper", "sec-1");
    p = assignAccountToSection(p, "webull:live", "sec-1");
    p = reorderAccountInSection(p, "sec-1", "webull:live", -1);
    expect(p.sections[0].accountKeys).toEqual(["schwab:live", "webull:live", "alpaca:paper"]);

    p = moveAccountBefore(p, "alpaca:paper", "schwab:live", "sec-1");
    expect(p.sections[0].accountKeys).toEqual(["alpaca:paper", "schwab:live", "webull:live"]);

    p = moveSection(p, "sec-2", -1);
    expect(p.sections.map((s) => s.id)).toEqual(["sec-2", "sec-1"]);

    p = toggleSectionCollapsed(p, "sec-1");
    p = toggleSectionHidden(p, "sec-2");
    expect(p.sections[1].collapsed).toBe(true);
    expect(p.sections[0].hidden).toBe(true);

    saveAccountsLayout(p);
    const loaded = loadAccountsLayout();
    expect(loaded).toEqual(p);
    expect(localStorage.getItem(ACCT_LAYOUT_KEY)).toBeTruthy();

    p = deleteSection(p, "sec-1");
    expect(p.sections.map((s) => s.id)).toEqual(["sec-2"]);
    expect(p.ungroupedOrder).toEqual(["alpaca:paper", "schwab:live", "webull:live"]);

    const reset = resetAccountsLayout();
    expect(reset.sections).toEqual([]);
    expect(localStorage.getItem(ACCT_LAYOUT_KEY)).toBeNull();
  });

  it("groupByBrokerPreset groups distinct brokers, and Hide $0 preserves accounts with positions or working orders", () => {
    const a1 = acct({ key: "s1", broker: "Schwab", live: true, available: 500 });
    const a2 = acct({ key: "w0", broker: "Webull", live: true, available: 0, cash: 0, figures: [{ key: "cash", label: "Cash", value: 0, src: "w" }] });
    const a3 = acct({
      key: "a0pos",
      broker: "Alpaca",
      available: 0,
      cash: 0,
      figures: [{ key: "cash", label: "Cash", value: 0, src: "a" }],
      positions: [{ symbol: "GLD", qty: 2, avg: 200, price: 210, value: 420, pl: 20 }],
    });

    expect(isZeroAccount(a2)).toBe(true);
    expect(isZeroAccount(a3)).toBe(false);

    let p = groupByBrokerPreset(defaultAccountsLayout(), [a1, a2, a3]);
    expect(p.sections.map((s) => s.title)).toEqual(["Schwab", "Webull", "Alpaca"]);
    p = { ...p, hideZero: true };
    const vis = filterAccounts([a1, a2, a3], p);
    expect(vis.map((x) => x.key)).toEqual(["s1", "a0pos"]);

    const g = buildGroupedSections([a1, a2, a3], { ...p, sections: p.sections.map((s, i) => (i === 0 ? { ...s, hidden: true } : s)) });
    expect(g.sections.some((s) => s.title === "Schwab")).toBe(false);
  });

  it("aggregates LIVE and PAPER holdings totals cleanly without inventing missing prices", () => {
    const agg = aggregateHoldings([
      acct({
        key: "schwab:live",
        broker: "Schwab",
        live: true,
        mode: "live",
        positions: [
          { symbol: "GLD", qty: 2, avg: 200, price: 210, value: 420, pl: 20 },
          { symbol: "NOPX", qty: 1, avg: null, price: null, value: null, pl: null },
        ],
        working: [{ symbol: "SPY", side: "BUY", qty: 1, filled: 0, price: 500, kind: "LIMIT", status: "WORKING" }],
      }),
      acct({
        key: "alpaca:paper",
        broker: "Alpaca",
        live: false,
        mode: "paper",
        positions: [{ symbol: "AAPL", qty: 10, avg: 100, price: 95, value: 950, pl: -50 }],
      }),
    ]);
    expect(agg.positions).toHaveLength(3);
    expect(agg.working).toHaveLength(1);
    expect(agg.live).toMatchObject({ positions: 2, working: 1, value: 420, pl: 20, unpriced: 1 });
    expect(agg.live.plPct).toBeCloseTo(5);
    expect(agg.paper).toMatchObject({ positions: 1, working: 0, value: 950, pl: -50, unpriced: 0 });
    expect(agg.paper.plPct).toBeCloseTo(-5);
  });

  it("counts an option's contracts as the server does, and never works out what it left empty", () => {
    const base = { mode: "live", live: true, label: "A", positions_src: "x", working: [] };
    const agg = aggregateHoldings([
      {
        ...base,
        key: "a",
        broker: "Alpaca",
        positions: [{ symbol: "ABCD270115C00010000", qty: 2, avg: 6.05, price: 5.34, value: 1068, cost: 1210, pl: -142 }],
      },
      {
        ...base,
        key: "w",
        broker: "Webull",
        positions: [{ symbol: "WXYZ270115C00010000", qty: 1, avg: 2, price: null, value: 150, cost: null, pl: null }],
      },
    ] as any);
    expect(agg.positions[0].plPct).toBeCloseTo(-11.74, 2);
    expect(agg.positions[1].pl).toBeNull();
    expect(agg.positions[1].plPct).toBeNull();
    expect(agg.live.value).toBe(1218);
    expect(agg.live.pl).toBe(-142);
    expect(agg.live.plPct).toBeCloseTo(-11.74, 2);
    expect(agg.live.unpriced).toBe(1);
  });

  it("leaves a profit the server could not tell empty even beside an average and a price", () => {
    const agg = aggregateHoldings([
      { key: "s", broker: "Schwab", mode: "live", live: true, label: "S", positions: [{ symbol: "PQRS", qty: 1, avg: 2, price: 150, value: 150, cost: null, pl: null }] },
    ] as any);
    expect(agg.positions[0].pl).toBeNull();
    expect(agg.live.pl).toBeNull();
  });
});

describe("merged Accounts & Holdings page UI", () => {
  it("renders ONE concise ? help button, unified Holdings without extra fetches, and filters by broker & Hide $0", async () => {
    const schwab = acct({
      key: "schwab:live",
      broker: "Schwab",
      label: "Schwab Cash",
      live: true,
      mode: "live",
      available: 5000,
      positions: [{ symbol: "GLD", qty: 5, avg: 200, price: 210, value: 1050, pl: 50 }],
    });
    const wbZero = acct({
      key: "webull:live:0",
      broker: "Webull",
      label: "Webull Empty",
      live: true,
      mode: "live",
      available: 0,
      cash: 0,
      figures: [{ key: "cash", label: "Cash", value: 0, src: "Webull" }],
    });
    const alpaca = acct({
      key: "alpaca:paper",
      broker: "Alpaca",
      label: "Alpaca Paper",
      live: false,
      mode: "paper",
      available: 10000,
      positions: [{ symbol: "NVDA", qty: 2, avg: 100, price: 110, value: 220, pl: 20 }],
    });
    reply.data = { accounts: [schwab, wbZero, alpaca], totals: [], moves: [] };

    const root = document.createElement("div");
    document.body.append(root);
    accountsPage(root);
    await settle();

    // Only one ? button on heading (no duplicate ? ?)
    expect(root.querySelectorAll(".acct-head h1 .hint-btn")).toHaveLength(1);
    const tipText = root.querySelector(".acct-head h1 .hint-tip")?.textContent ?? "";
    expect(tipText.length).toBeLessThan(800);

    // No extra fetch calls on initial mount
    expect(asked).toEqual(["/api/accounts?read=1"]);

    // Unified Holdings table shows cross-broker positions
    const posText = root.querySelector(".acct-holdings")?.textContent ?? "";
    expect(posText).toContain("GLD");
    expect(posText).toContain("NVDA");

    // Filter to Schwab only
    const schwabChip = [...root.querySelectorAll(".acct-toolbar button")].find((b) => b.textContent?.startsWith("Schwab (")) as HTMLButtonElement;
    schwabChip.click();
    expect(root.querySelectorAll(".money-card")).toHaveLength(1);
    expect(root.querySelector(".acct-holdings")?.textContent).toContain("GLD");
    expect(root.querySelector(".acct-holdings")?.textContent).not.toContain("NVDA");

    // Reset broker filter and toggle Hide $0
    const allChip = [...root.querySelectorAll(".acct-toolbar button")].find((b) => b.textContent?.startsWith("All (")) as HTMLButtonElement;
    allChip.click();
    expect(root.querySelectorAll(".money-card")).toHaveLength(3);
    const hideZeroBtn = [...root.querySelectorAll(".acct-toolbar button")].find((b) => b.textContent === "Hide $0") as HTMLButtonElement;
    hideZeroBtn.click();
    expect(root.querySelectorAll(".money-card")).toHaveLength(2);
    expect(root.textContent).not.toContain("Webull Empty");
  });

  it("creates a custom header, moves a card into it, hides/unhides, and persists across remount", async () => {
    const a1 = acct({ key: "schwab:live", broker: "Schwab", label: "Schwab Main", live: true, mode: "live" });
    const a2 = acct({ key: "alpaca:paper", broker: "Alpaca", label: "Alpaca Paper" });
    reply.data = { accounts: [a1, a2], totals: [], moves: [] };

    const root = document.createElement("div");
    document.body.append(root);
    accountsPage(root);
    await settle();

    // Add custom header
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "+ Add Header") as HTMLButtonElement).click();
    const form = root.querySelector(".acct-add-form") as HTMLFormElement;
    const inp = form.querySelector("input") as HTMLInputElement;
    inp.value = "My Core Accounts";
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    expect(root.textContent).toContain("My Core Accounts");

    // Enable Organize mode and move Schwab card to "My Core Accounts"
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Organize") as HTMLButtonElement).click();
    const sel = root.querySelector('select[aria-label="Move Schwab Main to header"]') as HTMLSelectElement;
    sel.value = "sec-1";
    sel.dispatchEvent(new Event("change"));

    const sec1 = root.querySelector('[data-sec-id="sec-1"]')!;
    expect(sec1.querySelectorAll(".money-card")).toHaveLength(1);
    expect(sec1.textContent).toContain("Schwab Main");

    // A hidden header is gone, and stands by name alone in Organize, where it comes back.
    (root.querySelector('button[aria-label="Hide header My Core Accounts"]') as HTMLButtonElement).click();
    expect(root.querySelector('[data-sec-id="sec-1"]')?.classList.contains("is-hidden")).toBe(true);
    expect(root.querySelectorAll('[data-sec-id="sec-1"] .money-card')).toHaveLength(0);
    (root.querySelector('button[aria-label="Unhide header My Core Accounts"]') as HTMLButtonElement).click();
    expect(root.querySelector('[data-sec-id="sec-1"]')?.classList.contains("is-hidden")).toBe(false);

    // Remount and confirm custom header & assignment persisted
    root.remove();
    const root2 = document.createElement("div");
    document.body.append(root2);
    accountsPage(root2, { initialView: "holdings" });
    await settle();
    expect((root2.querySelector(".acct-views button[aria-pressed='true']") as HTMLElement).textContent).toBe("Holdings");
    expect(root2.querySelector(".money-cards")).toBeNull();
    expect(loadAccountsLayout().sections[0].title).toBe("My Core Accounts");
    expect(loadAccountsLayout().sections[0].accountKeys).toEqual(["schwab:live"]);
  });

  it("puts real money on one side and paper on the other, each with its own sum, inside the user's own headers and order", async () => {
    const live = (n: number, over: Partial<Acct> = {}) => acct({ key: `schwab:live:${n}`, broker: "Schwab", label: `Schwab ${n}`, live: true, mode: "live", available: 100 * n, ...over });
    const unread = live(3, { read: false, available: null, cash: null, figures: [], age_s: null, problem: "not read yet" });
    reply.data = { accounts: [acct(), live(1), live(2), unread, acct({ key: "kalshi:demo", broker: "Kalshi", label: "Kalshi Demo", mode: "demo", available: 50 })], totals: [], moves: [] };
    let p = addSection(defaultAccountsLayout(), "Mine");
    for (const k of ["schwab:live:2", "alpaca:paper", "schwab:live:1"]) p = assignAccountToSection(p, k, "sec-1");
    saveAccountsLayout({ ...p, organize: true });

    const root = document.createElement("div");
    document.body.append(root);
    accountsPage(root);
    await settle();
    const sides = () => [...root.querySelectorAll(".acct-sec")].map((s) => [...s.querySelectorAll(".acct-side")].map((x) => [x.querySelector(".acct-side-head")!.textContent, ...[...x.querySelectorAll(".money-card")].map((c) => c.getAttribute("data-acct-key"))]));
    expect(sides()).toEqual([
      [
        ["LIVE · REAL MONEY2 accounts · available $300.00", "schwab:live:2", "schwab:live:1"],
        ["PAPER · DEMO1 account · available $1,000.00", "alpaca:paper"],
      ],
      [
        ["LIVE · REAL MONEY1 account · not read", "schwab:live:3"],
        ["PAPER · DEMO1 account · available $50.00", "kalshi:demo"],
      ],
    ]);
    // Moved past its neighbour on its own side, not past a paper account between them.
    (root.querySelector('button[aria-label="Move Schwab 1 earlier"]') as HTMLButtonElement).click();
    expect(sides()[0][0].slice(1)).toEqual(["schwab:live:1", "schwab:live:2"]);
    expect((root.querySelector('button[aria-label="Move Schwab 1 earlier"]') as HTMLButtonElement).disabled).toBe(true);
    expect(loadAccountsLayout().sections[0].accountKeys).toEqual(["schwab:live:1", "schwab:live:2", "alpaca:paper"]);
  });

  it("keeps a card's holdings shown and the layout's menu open when the figures are read again", async () => {
    reply.data = { accounts: [acct({ positions: [{ symbol: "GLD", qty: 1 }] })], totals: [], moves: [] };
    const root = document.createElement("div");
    document.body.append(root);
    accountsPage(root);
    await settle();
    const show = () => root.querySelector(".money-held button") as HTMLButtonElement;
    show().click();
    (root.querySelector(".acct-toolbar .more-btn") as HTMLButtonElement).click();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Compact") as HTMLButtonElement).click();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Compact") as HTMLButtonElement).click();
    expect(show().getAttribute("aria-expanded")).toBe("true");
    expect((root.querySelector(".money-card table") as HTMLElement).hidden).toBe(false);
    expect(root.querySelector(".acct-toolbar .fold")!.classList.contains("more")).toBe(true);
  });

  it("lists real money first in Holdings, and marks one whose last read failed", async () => {
    const held = [{ symbol: "GLD", qty: 1, avg: 1, price: 1, value: 1, pl: 0 }];
    reply.data = { accounts: [acct({ positions: held }), acct({ key: "s", broker: "Schwab", label: "Schwab Main", live: true, mode: "live", positions: held, problem: "timed out" })], totals: [], moves: [] };
    const root = document.createElement("div");
    document.body.append(root);
    accountsPage(root);
    await settle();
    const rows = [...root.querySelectorAll(".acct-pos-table tbody tr")].map((r) => [...r.children].slice(1, 3).map((x) => x.textContent));
    expect(rows).toEqual([["Schwab Main not read now", "LIVE"], ["Alpaca Paper", "PAPER"]]);
    expect(root.querySelector(".acct-pos-table .warn")?.textContent).toBe(" not read now");
  });

  it("keeps the account balance hero visible with companion figures even in Compact mode", async () => {
    const wb = acct({
      key: "webull:live:cj2",
      broker: "Webull",
      label: "Webull Margin …CJ2",
      live: true,
      mode: "live",
      available: 836.62,
      cash: 250.0,
      figures: [
        { key: "equity", label: "Total Account Value", value: 1240.5, src: "Webull equity" },
        { key: "cash", label: "Cash", value: 250.0, src: "Webull cash" },
        { key: "buying_power", label: "Buying power", value: 836.62, src: "Webull bp" },
      ],
    });
    reply.data = { accounts: [wb], totals: [], moves: [] };

    const root = document.createElement("div");
    document.body.append(root);
    accountsPage(root);
    await settle();

    const hero = root.querySelector(".acct-bal-hero")!;
    expect(hero.textContent).toContain("Total Account Value");
    expect(hero.textContent).toContain("$1,240.50");
    expect(hero.textContent).toContain("Cash");
    expect(hero.textContent).toContain("$250.00");
    expect(hero.textContent).toContain("Buying power");
    expect(hero.textContent).toContain("$836.62");

    const compactBtn = [...root.querySelectorAll(".acct-toolbar button")].find((b) => b.textContent === "Compact") as HTMLButtonElement;
    compactBtn.click();
    const card = root.querySelector(".money-card")!;
    expect(card.classList.contains("acct-compact")).toBe(true);
    expect(card.querySelector(".acct-bal-hero")?.textContent).toContain("$1,240.50");
    expect(card.querySelector(".acct-bal-hero")?.textContent).toContain("$836.62");
  });
});
