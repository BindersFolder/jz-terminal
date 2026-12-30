import { beforeEach, describe, expect, it, vi } from "vitest";

const reply: { status: number; data: any } = { status: 200, data: { accounts: [], totals: [] } };
const asked: string[] = [];
const posted: { path: string; body: any }[] = [];
vi.mock("../src/api", () => ({
  get: vi.fn(async (path: string) => {
    asked.push(path);
    return reply;
  }),
  post: vi.fn(async (path: string, body: any) => {
    posted.push({ path, body });
    return { status: 200, data: { saved: true, shown: body } };
  }),
  errorOf: (r: any) => (r?.status === 200 ? null : (r?.data?.error ?? "error")),
}));

import { post } from "../src/api";
import { ACCT_LAYOUT_KEY, defaultAccountsLayout, loadAccountsLayout } from "../src/accountsLayout";
import { brokerGone, chipFields, chipOrder, hides, setShown, shownNow, shownOf, viewHidden, webullKey } from "../src/acctshown";
import { accountChips, chipField, chipName } from "../src/chips";
import { stripSees, agedTotals, moneyStrip, totalWords, type Acct } from "../src/money";
import { accountsPage } from "../src/pages/accounts";
import { accountsShownPanel, moved, rowsInOrder } from "../src/pages/acctshown";

function acct(over: Partial<Acct> = {}): Acct {
  return {
    key: "alpaca:paper",
    broker: "Alpaca",
    mode: "paper",
    live: false,
    label: "Alpaca PA3ABCDEF789",
    kind: "stock",
    read: true,
    read_at: "2026-12-14T15:00:00Z",
    age_s: 12,
    stale: false,
    problem: null,
    available: 4000,
    cash: 1000,
    figures: [{ key: "buying_power", label: "Buying power", value: 4000, src: "Alpaca (buying_power)" }],
    pnls: [
      { key: "open", label: "Open P&L", dollars: -20, pct: null, src: "worked out", worked: true },
      { key: "day", label: "Day's P&L", dollars: 100, pct: null, src: "equity less last_equity" },
    ],
    positions: [{ symbol: "SPY", qty: 1, avg: 400, price: 380, value: 380, pl: -20 }],
    positions_read: true,
    positions_src: "Alpaca positions",
    working: [{ symbol: "SPY", side: "sell", qty: 1, filled: 0, price: 390, kind: "limit", status: "new" }],
    working_read: true,
    working_src: "Alpaca open orders",
    orders: null,
    view: "/ticket?broker=alpaca",
    note: null,
    ...over,
  };
}

const webull = acct({ key: "webull:live:A1234567", broker: "Webull", mode: "live", live: true, label: "Webull MARGIN · 5ABC1234", pnls: [], positions: [], positions_read: false, working: [], working_read: false, view: "/ticket?broker=webull" });
const kalshi = acct({ key: "kalshi:demo", broker: "Kalshi", mode: "demo", label: "Kalshi Demo", figures: [{ key: "cash", label: "Cash", value: 50, src: "Kalshi (balance)" }], available: 50, view: "/kalshi" });
const tick = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  localStorage.clear();
  asked.length = 0;
  posted.length = 0;
  document.body.replaceChildren();
  setShown({});
});

describe("what is shown", () => {
  it("hides by broker or by account; a broker is gone with its last account", () => {
    const s = shownOf({ brokers: ["Kalshi"], accounts: [webull.key] });
    expect(hides(s, "Kalshi", "kalshi:demo")).toBe(true);
    expect(hides(s, "Webull", webull.key)).toBe(true);
    expect(hides(s, "Alpaca", "alpaca:paper")).toBe(false);
    expect(webullKey(true, "A1234567")).toBe(webull.key);
    expect(brokerGone(s, "Kalshi", [])).toBe(true);
    expect(brokerGone(s, "Webull", [webull, acct()])).toBe(true);
    expect(brokerGone(s, "Webull", [webull, acct({ key: "webull:live:B2", broker: "Webull" })])).toBe(false);
    expect(brokerGone(s, "Webull", [])).toBe(false);
  });

  it("a ticket's view on a hidden account is known by its broker, its mode and its account", () => {
    setShown({ accounts: ["alpaca:paper", "webull:live:W1", "schwab:S1"] });
    try {
      expect([viewHidden("alpaca", false, null), viewHidden("alpaca", true, null)]).toEqual([true, false]);
      expect([viewHidden("webull", true, { account: { account_id: "W1" } }), viewHidden("webull", false, { account: { account_id: "W1" } }), viewHidden("webull", true, null)]).toEqual([true, false, false]);
      expect([viewHidden("schwab", true, { account: { key: "S1" } }), viewHidden("schwab", true, { account: { key: "S2" } })]).toEqual([true, false]);
      expect(viewHidden("ibkr", true, null)).toBe(false);
    } finally {
      setShown({});
    }
  });

  it("chips show every field by default, the fields kept for all, or an account's own", () => {
    expect(chipFields(shownOf({}), "x")).toEqual(["bp", "open", "day", "positions", "working"]);
    const s = shownOf({ fields_off: ["day", "working"], fields_by: { "alpaca:paper": ["bp"] } });
    expect(chipFields(s, "kalshi:demo")).toEqual(["bp", "open", "positions"]);
    expect(chipFields(s, "alpaca:paper")).toEqual(["open", "day", "positions", "working"]);
  });

  it("chips follow the order kept, then the strip's, leaving out hidden accounts and chips off", () => {
    const all = [acct(), webull, kalshi, acct({ key: "alpaca:live", mode: "live", live: true })];
    expect(chipOrder(shownOf({}), all).map((a) => a.key)).toEqual(["alpaca:paper", webull.key, "kalshi:demo", "alpaca:live"]);
    const s = shownOf({ order: ["kalshi:demo", "alpaca:live"], chips_off: ["alpaca:paper"], accounts: [webull.key] });
    expect(chipOrder(s, all).map((a) => a.key)).toEqual(["kalshi:demo", "alpaca:live"]);
  });

  it("↑ and ↓ move one account a step in the whole order", () => {
    const all = [acct(), webull, kalshi];
    const s = shownOf({});
    expect(moved(s, all, "kalshi:demo", -1)).toEqual(["alpaca:paper", "kalshi:demo", webull.key]);
    expect(moved(s, all, "alpaca:paper", -1)).toEqual(["alpaca:paper", webull.key, "kalshi:demo"]);
    expect(rowsInOrder(shownOf({ order: ["kalshi:demo"] }), all).map((a) => a.key)).toEqual(["kalshi:demo", "alpaca:paper", webull.key]);
  });

  it("totals say nothing of hidden accounts and count stale only of the shown", () => {
    const t = { side: "paper", available: { value: 4000, counted: 1, stale: 0, left_out: 0 }, hidden: 2 };
    expect(totalWords(t)).toBe("PAPER $4,000.00");
    expect(totalWords({ side: "live", available: { value: null }, hidden: 1 })).toBe("LIVE not read");
    const old = acct({ age_s: 500, hidden: true });
    expect(agedTotals([t], [old], 0)[0].available.stale).toBe(0);
  });
});

describe("money panels", () => {
  it("keeps the chip balance and totals stable while paper expands and a figure changes", async () => {
    const paper = acct({ broker: "Webull", key: "p", label: "Webull CASH · …KYB", available: 912756.8, figures: [
      { key: "buying_power", label: "Buying power", value: 912756.8, src: "balance" },
      { key: "option_buying_power", label: "Options BP", value: 100000, src: "options" },
    ] });
    localStorage.setItem("acct.pick", webull.key);
    localStorage.setItem("acct.fig.p", "option_buying_power");
    reply.data = { accounts: [paper, webull], totals: [{ side: "paper", available: { value: 912756.8 } }, { side: "live", available: { value: 0 } }] };
    const chips = accountChips();
    const strip = moneyStrip();
    document.body.append(chips, strip);
    await tick();
    const balance = chips.querySelector<HTMLElement>('[data-key="p"] [data-f="bp"]')!;
    const sums = strip.querySelector(".money-sums")!;
    const before = sums.textContent;
    const click = (selector: string) => strip.querySelector<HTMLElement>(selector)!.click();
    click(".money-acct");
    click(".money-toggle");
    expect(strip.querySelector(".money-compare")?.textContent).toBe(balance.textContent);
    expect(balance.textContent).toBe("BP $912,756.80");
    expect(localStorage.getItem("acct.pick")).toBe(webull.key);
    click('[data-choice="p"]');
    expect(strip.querySelector(".money-figure")?.textContent).toBe("Options BP $100,000.00");
    click(".money-figure");
    click('[data-choice="buying_power"]');
    expect(strip.querySelector(".money-figure")?.textContent).toBe(balance.textContent);
    expect(balance.isConnected).toBe(true);
    expect(sums.textContent).toBe(before);
    click(".hint-btn");
    expect(asked).toEqual(["/api/accounts"]);
    expect(posted).toEqual([]);
    expect(localStorage.length).toBe(3);
  });

  it("retains the keyed chip, open panel, focus and both scroll offsets, then removes hidden accounts", async () => {
    const a = acct({ positions_age_s: 34, working_age_s: 42, live: true, working: [], positions: [] });
    reply.data = { accounts: [a, kalshi, webull], shown: { fields_by: { [a.key]: ["bp", "open", "day", "working", "positions"] } } };
    const chips = accountChips();
    const strip = moneyStrip();
    document.body.append(chips, strip);
    await tick();
    expect(chips.querySelectorAll(".chip-boundary")).toHaveLength(2);
    const btn = chips.querySelector<HTMLElement>(".acct-chip")!;
    btn.focus();
    for (const key of ["ArrowUp", "ArrowDown", "Home", "End"]) {
      btn.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
      expect(btn.getAttribute("aria-expanded")).toBe("false");
      expect(document.activeElement).toBe(btn);
    }
    expect(btn.textContent).toBe("LIVE Alpaca …F789");
    btn.click();
    const panel = chips.querySelector<HTMLElement>(".chip-list")!;
    expect(panel.textContent).toContain("Positions 0 · 34 s ago");
    expect(panel.textContent).toContain("Working 0 · 42 s ago");
    expect(panel.querySelector("a")?.title).toBe("The ticket opens on paper");
    panel.querySelector("a")!.focus();
    chips.scrollTop = 24;
    panel.scrollTop = 50;
    stripSees({ accounts: [{ ...a, available: 25, label: "Alpaca …XYZ", stale: true }, kalshi] });
    expect(chips.querySelector(".acct-chip")).toBe(btn);
    expect(btn.textContent).toBe("LIVE Alpaca …XYZ");
    expect(btn.classList.contains("stale")).toBe(true);
    expect(panel.hidden).toBe(false);
    expect(panel.textContent).toContain("BP $25.00");
    expect(document.activeElement).toBe(panel.querySelector("a"));
    expect([chips.scrollTop, panel.scrollTop]).toEqual([24, 50]);
    strip.querySelector<HTMLElement>(".money-acct")!.click();
    expect(panel.hidden).toBe(true);
    btn.click();
    expect(strip.querySelector(".money-list:not([hidden])")).toBeNull();
    stripSees({ accounts: [{ ...a, hidden: true }] });
    expect(panel.hidden).toBe(true);
    expect(chips.children).toHaveLength(0);
    expect(asked).toEqual(["/api/accounts"]);
    expect(posted).toEqual([]);
  });

  it("clamps a chip to both edges, flips above, repositions on scroll and stops on Escape", async () => {
    reply.data = { accounts: [{ ...kalshi, working_read: false, orders: { working: 4, src: "rows" } }] };
    const chips = accountChips();
    document.body.append(chips, moneyStrip());
    await tick();
    const btn = chips.querySelector<HTMLElement>(".acct-chip")!;
    const panel = chips.querySelector<HTMLElement>(".chip-list")!;
    const rect = vi.spyOn(btn, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 500, 100, 24));
    vi.spyOn(panel, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 300, 200));
    btn.click();
    expect(panel.style.left).toBe("8px");
    expect(panel.style.top).toBe("300px");
    expect(panel.style.maxHeight).toBe("492px");
    expect(panel.querySelector("a")?.textContent).toBe("Kalshi page");
    panel.querySelector<HTMLElement>(".hint-btn")!.click();
    expect(panel.hidden).toBe(false);
    expect(panel.textContent).toContain("Program working orders: 4");
    rect.mockReturnValue(new DOMRect(window.innerWidth - 50, 10, 100, 24));
    window.dispatchEvent(new Event("scroll"));
    expect(panel.style.left).toBe(window.innerWidth - 308 + "px");
    expect(panel.style.top).toBe("34px");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(document.activeElement).toBe(btn);
    rect.mockClear();
    window.dispatchEvent(new Event("resize"));
    expect(rect).not.toHaveBeenCalled();
    stripSees({ accounts: [acct({ broker: "Moomoo", view: "" })] });
    chips.querySelector<HTMLElement>(".acct-chip")!.click();
    expect(chips.querySelector(".chip-list a")).toBeNull();
  });

  it("uses the rail palette and immediate states, keeping checked LIVE ink independent", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    for (const token of [
      "--red: #ee5d62",
      "--red-solid: #a61e24",
      "--red-bg: #1b0a0c",
      "--red-line: #6e2228",
      "--dim: #a3a3a3",
      "--amber: #ffb000",
      "--soft: #212121",
      "--cyan: #5ecbff",
    ]) expect(css).toContain(token);
    const rules = css.slice(css.indexOf(".money-strip,"), css.indexOf(".shown-list {"));
    expect(rules).toContain("transition: none; animation: none");
    expect(rules).toContain("minmax(15ch, max-content)");
    expect(rules).toContain("min-height: 44px");
    expect(rules).toContain(".money-end .money-sums:hover { color: var(--white); }");
    const style = document.createElement("style");
    style.textContent = rules.replaceAll("var(--red)", "red").replaceAll("var(--soft)", "black").replaceAll("var(--mark)", "orange");
    document.head.append(style);
    try {
      reply.data = { accounts: [webull] };
      const strip = moneyStrip();
      document.body.append(strip);
      await tick();
      strip.querySelector<HTMLElement>(".money-acct")!.click();
      const totals = document.createElement("p");
      totals.className = "money-sums";
      document.body.append(totals);
      expect(getComputedStyle(totals).display).not.toBe("flex");
      expect(getComputedStyle(strip.querySelector(".money-end .money-sums")!).display).toBe("flex");
      const selected = strip.querySelector<HTMLElement>('[aria-checked="true"]')!;
      expect(getComputedStyle(selected).backgroundColor).toBe("rgb(0, 0, 0)");
      expect(getComputedStyle(selected.querySelector(".money-mode")!).color).toBe("rgb(255, 0, 0)");
      expect(selected.textContent).toContain("LIVE Webull Margin …1234");
    } finally {
      style.remove();
    }
  });
});

describe("the account chips", () => {
  it("name the broker, mode and account tail, and say – where nothing was read", () => {
    expect(chipName(acct())).toBe("PAPER Alpaca …F789");
    expect(chipName(webull)).toBe("LIVE Webull Margin …1234");
    expect(chipName(kalshi)).toBe("DEMO Kalshi");
    expect(chipField(webull, "open").words).toBe("Open –");
    expect(chipField(webull, "positions").words).toBe("Pos –");
    expect(chipField(webull, "working").words).toBe("Wkg –");
    expect(chipField(kalshi, "bp").words).toBe("Cash $50.00");
    expect(chipField(acct(), "open")).toMatchObject({ words: "Open −$20.00 ≈", cls: "down" });
    expect(chipField(acct(), "day")).toMatchObject({ words: "Day +$100.00", cls: "up" });
  });

  it("draw from the strip's read only, in order, LIVE in red, and list positions and working orders on a tap", async () => {
    reply.data = { accounts: [acct(), webull, kalshi], totals: [], shown: { order: [webull.key], chips_off: ["kalshi:demo"], fields_off: ["day"] } };
    const chips = accountChips();
    document.body.append(chips, moneyStrip());
    await tick();
    expect(asked).toEqual(["/api/accounts"]);
    const btns = [...chips.querySelectorAll<HTMLButtonElement>(".acct-chip")];
    expect(btns.map((b) => b.dataset.key)).toEqual([webull.key, "alpaca:paper"]);
    expect(btns[0].querySelector(".money-mode")?.classList.contains("money-real")).toBe(true);
    expect([...btns[1].querySelectorAll<HTMLElement>(".chip-f")].map((x) => x.dataset.f)).toEqual(["bp", "open", "positions", "working"]);
    btns[1].click();
    const list = chips.querySelector(".chip-list:not([hidden])") as HTMLElement;
    expect(list.textContent).toContain("SPY Qty 1 P&L −$20.00 ≈");
    expect(list.textContent).toContain("SPY sell Qty 1 Price $390.00 new");
    expect(list.querySelector("a")?.getAttribute("href")).toBe("/ticket?broker=alpaca");
    btns[1].click();
    btns[0].click();
    const w = chips.querySelector(".chip-list:not([hidden])") as HTMLElement;
    expect(w.textContent).toContain("Positions not read here");
    expect(w.textContent).toContain("Working orders not read here");
  });

  it("a stale read is marked", async () => {
    reply.data = { accounts: [acct({ age_s: 200, stale: true })], totals: [] };
    const chips = accountChips();
    document.body.append(chips, moneyStrip());
    await tick();
    expect(chips.querySelector(".acct-chip")?.classList.contains("stale")).toBe(true);
  });
});

describe("hidden accounts", () => {
  it("leave no trace on the strip, its dropdown or the Accounts page", async () => {
    reply.data = { accounts: [acct(), { ...kalshi, hidden: true }], totals: [{ side: "paper", available: { value: 4000 }, hidden: 1 }], moves: [] };
    const strip = moneyStrip();
    const root = document.createElement("div");
    document.body.append(strip, root);
    await tick();
    (strip.querySelector(".money-acct") as HTMLButtonElement).click();
    accountsPage(root);
    await tick();
    await tick();
    expect(root.querySelectorAll(".money-card").length).toBe(1);
    for (const el of [strip, root]) expect(el.textContent).not.toMatch(/Kalshi Demo|KALSHI|hidden/);
  });

  it("Hide on a card hides the account everywhere, as Setup's switch does; one hidden in this browser before is moved there", async () => {
    localStorage.setItem(ACCT_LAYOUT_KEY, JSON.stringify({ ...defaultAccountsLayout(), hiddenAccounts: [webull.key] }));
    const off = () => posted.at(-1)?.body.accounts ?? [];
    reply.data = { get accounts() { return [acct(), webull, kalshi].map((a) => ({ ...a, hidden: off().includes(a.key) })); }, get shown() { return { accounts: off() }; }, totals: [], moves: [] };
    const root = document.createElement("div");
    document.body.append(root);
    accountsPage(root);
    for (let n = 0; n < 6; n++) await tick();
    expect(posted.map((p) => [p.path, p.body.accounts])).toEqual([["/api/setup/accounts-shown", [webull.key]]]);
    expect(loadAccountsLayout().hiddenAccounts).toEqual([]);
    expect(root.querySelector(`[data-acct-key="${webull.key}"]`)).toBeNull();
    (root.querySelector(`[data-acct-key="${kalshi.key}"] button[aria-label^="Hide "]`) as HTMLButtonElement).click();
    for (let n = 0; n < 6; n++) await tick();
    expect(posted[1].body.accounts).toContain(kalshi.key);
    expect(root.querySelector(`[data-acct-key="${kalshi.key}"]`)).toBeNull();
    expect(root.textContent).not.toMatch(/hidden/i);
  });
});

describe("Setup's Accounts shown", () => {
  it("publishes the last successful change if the queued save fails", async () => {
    reply.data = { accounts: [acct(), kalshi], shown: {} };
    const panel = accountsShownPanel();
    document.body.append(panel);
    await tick();
    panel.querySelector<HTMLButtonElement>('[aria-label="Kalshi shown"]')!.click();
    vi.mocked(post).mockResolvedValueOnce({ status: 500, data: { error: "Save failed" } });
    panel.querySelector<HTMLButtonElement>('[aria-label="Alpaca shown"]')!.click();
    await tick();
    expect(panel.textContent).toContain("Save failed");
    expect(shownNow().brokers).toEqual(["Kalshi"]);
  });

  it("each switch, arrow and field box sends the whole setting, and nothing else", async () => {
    reply.data = { accounts: [acct(), webull, kalshi], totals: [], shown: {} };
    const p = accountsShownPanel();
    document.body.append(p);
    await tick();
    (p.querySelector('[aria-label="Kalshi shown"]') as HTMLButtonElement).click();
    await tick();
    expect(posted.pop()).toEqual({ path: "/api/setup/accounts-shown", body: { brokers: ["Kalshi"], accounts: [], fields_off: [], fields_by: {}, order: [], chips_off: [] } });
    expect(p.querySelector(".shown-list")!.textContent).not.toContain("Kalshi");
    (p.querySelector('[aria-label="Kalshi shown"]') as HTMLButtonElement).click();
    await tick();
    expect(posted.pop()?.body.brokers).toEqual([]);
    (p.querySelector(`[aria-label="${webull.label} chip"]`) as HTMLButtonElement).click();
    await tick();
    expect(posted.pop()?.body.chips_off).toEqual([webull.key]);
    (p.querySelector('[aria-label="Move Kalshi Demo up"]') as HTMLButtonElement).click();
    await tick();
    expect(posted.pop()?.body.order).toEqual(["alpaca:paper", "kalshi:demo", webull.key]);
    const day = [...p.querySelectorAll('[aria-label="Chip fields"] label')].find((l) => l.textContent?.includes("Day P&L"))!.querySelector("input")!;
    day.click();
    await tick();
    expect(posted.pop()?.body.fields_off).toEqual(["day"]);
    expect(posted.length).toBe(0);
    expect(p.querySelector(`.shown-row[data-key="${webull.key}"] .bad`)?.textContent).toContain("LIVE");
  });
});

describe("Schwab and Kalshi chips count this program's working orders", () => {
  it("as the strip's Working Orders does, said as this program's in the list; Alpaca and Webull stay the broker's read", async () => {
    const schwab = acct({ key: "schwab:k1", broker: "Schwab", mode: "live", live: true, label: "Schwab …222", working: [], working_read: false, orders: { working: 2, filled: 0, failed: 0, src: "table schwab_orders" }, view: "/ticket?broker=schwab" });
    expect(chipField(schwab, "working")).toMatchObject({ words: "Wkg 2" });
    expect(chipField(schwab, "working").src).toContain("Orders placed in the broker's app are not in it.");
    expect(chipField({ ...kalshi, working_read: false, orders: { working: 0, filled: 1, failed: 0, src: "table kalshi_orders" } }, "working").words).toBe("Wkg 0");
    expect(chipField({ ...webull, orders: { working: 3, filled: 0, failed: 0, src: "rows" } }, "working").words).toBe("Wkg –");
    expect(chipField(acct({ working: [], working_read: true, orders: { working: 5, filled: 0, failed: 0, src: "rows" } }), "working").words).toBe("Wkg 0");
    reply.data = { accounts: [schwab], totals: [] };
    const chips = accountChips();
    document.body.append(chips, moneyStrip());
    await tick();
    (chips.querySelector(".acct-chip") as HTMLButtonElement).click();
    const list = chips.querySelector(".chip-list:not([hidden])") as HTMLElement;
    expect(list.textContent).toContain("Program working orders: 2");
    expect(list.querySelector(".hint-tip")?.textContent).toBe("Orders placed in the broker's app are not in it.");
    expect(list.textContent).not.toContain("Working orders not read here");
  });
});

describe("the one ticket's broker tab", () => {
  it("is left out when hidden, whatever it holds, unless it is the one open", async () => {
    const { brokerTab } = await import("../src/pages/oneticket");
    const s = shownOf({ brokers: ["Schwab"] });
    const quiet = [acct({ key: "schwab:k1", broker: "Schwab", positions: [], working: [], orders: { working: 0, filled: 0, failed: 0, src: "" } })];
    expect(brokerTab(s, "schwab", "ibkr", quiet)).toBe(false);
    expect(brokerTab(s, "schwab", "schwab", quiet)).toBe(true);
    expect(brokerTab(s, "schwab", "ibkr", [{ ...quiet[0], orders: { working: 1, filled: 0, failed: 0, src: "" } }])).toBe(false);
    expect(brokerTab(s, "ibkr", "schwab", quiet)).toBe(true);
    expect(brokerTab(s, "kalshi", "ibkr", quiet)).toBe(true);
  });
});

describe("review fixes", () => {
  it("the chip list keeps P&L green or red and a problem amber, over the list's white", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    expect(css).toContain(".money-list .money-row");
    const st = document.createElement("style");
    // jsdom does not resolve var(): each variable becomes a colour of its own, so the cascade can be read.
    const names: string[] = [];
    st.textContent = css.replace(/var\(--([a-z0-9-]+)\)/g, (_: string, n: string) => {
      if (!names.includes(n)) names.push(n);
      return `rgb(${names.indexOf(n) + 1}, 0, 0)`;
    });
    document.head.append(st);
    try {
      reply.data = { accounts: [acct({ problem: "orders: timed out" })], totals: [] };
      const chips = accountChips();
      document.body.append(chips, moneyStrip());
      await tick();
      (chips.querySelector(".acct-chip") as HTMLButtonElement).click();
      const rows = [...chips.querySelectorAll<HTMLElement>(".chip-list .money-row")];
      const colour = (token: string) => `rgb(${names.indexOf(token) + 1}, 0, 0)`;
      const plain = getComputedStyle(chips.querySelector(".chip-list [data-f=bp] .money-value")!).color;
      const down = chips.querySelector(".chip-list [data-f=open] .down")!;
      const up = chips.querySelector(".chip-list [data-f=day] .up")!;
      const warn = rows.find((r) => r.textContent === "orders: timed out")!;
      expect(plain).toBe(colour("white"));
      expect(getComputedStyle(up).color).toBe(colour("green"));
      expect(getComputedStyle(down).color).toBe(colour("red"));
      expect(getComputedStyle(warn).color).toBe(colour("warn"));
    } finally {
      st.remove();
    }
  });

  it("with every account hidden the strip clears the last account's figures", async () => {
    const live = acct({ key: "alpaca:live", mode: "live", live: true, orders: { working: 1, filled: 2, failed: 0, src: "rows" } });
    reply.data = { accounts: [live], totals: [{ side: "live", accounts: 1, available: { value: 4000, stale: 0, left_out: 0 }, hidden: 0 }] };
    const strip = moneyStrip();
    document.body.append(strip);
    await tick();
    const btn = strip.querySelector(".money-acct") as HTMLButtonElement;
    expect(!!btn.querySelector(".money-real")).toBe(true);
    reply.data = {
      accounts: [{ ...live, hidden: true }],
      totals: [
        { side: "paper", accounts: 0, available: { value: null, stale: 0, left_out: 0 }, hidden: 0 },
        { side: "live", accounts: 0, available: { value: null, stale: 0, left_out: 0 }, hidden: 1 },
      ],
    };
    stripSees(reply.data);
    expect(btn.hidden).toBe(true);
    expect(!!btn.querySelector(".money-real")).toBe(false);
    const shown = [...strip.querySelectorAll<HTMLButtonElement>(".cmenu-btn")].filter((b) => b !== btn && !b.hidden);
    expect(shown).toEqual([]);
    expect(strip.querySelector(".money-age")?.textContent).toBe("");
    expect(strip.querySelector(".money-empty")?.textContent).toContain("not connected yet");
    expect(strip.querySelector(".money-sums")?.textContent).toBe("All Accounts ↗");
  });

  it("an unread chip says not read once, and an account holding something is known", async () => {
    const { chipTitle } = await import("../src/chips");
    expect(chipTitle(acct({ read: false, age_s: null }), 0)).toBe("Alpaca PA3ABCDEF789 · not read");
    expect(chipTitle(acct({ age_s: 200 }), 0)).toBe("Alpaca PA3ABCDEF789 · stale, read 3 min ago");
    const { holding } = await import("../src/money");
    reply.data = { accounts: [acct({ key: "webull:live:A1", positions: [], working: [], orders: null }), acct({ key: "webull:live:B2", positions: [], working: [], orders: { working: 1, filled: 0, failed: 0, src: "rows" } }), acct({ key: "schwab:k1" })], totals: [] };
    document.body.append(moneyStrip());
    await tick();
    expect(holding("webull:live:A1")).toBe(false);
    expect(holding("webull:live:B2")).toBe(true);
    expect(holding("schwab:k1")).toBe(true);
    expect(holding((a) => a.key.startsWith("webull:live:"))).toBe(true);
  });

  it("Setup sends one setting at a time, the newest click last", async () => {
    reply.data = { accounts: [acct(), kalshi], totals: [], shown: {} };
    const api = await import("../src/api");
    let release: () => void = () => {};
    vi.mocked(api.post).mockImplementationOnce(async (path: string, body: any) => {
      posted.push({ path, body });
      await new Promise<void>((r) => (release = r));
      return { status: 200, data: { saved: true, shown: body } };
    });
    const p = accountsShownPanel();
    document.body.append(p);
    await tick();
    (p.querySelector('[aria-label="Kalshi shown"]') as HTMLButtonElement).click();
    (p.querySelector('[aria-label="Alpaca shown"]') as HTMLButtonElement).click();
    (p.querySelector('[aria-label="Webull shown"]') as HTMLButtonElement).click();
    await tick();
    expect(posted.map((x) => x.body.brokers)).toEqual([["Kalshi"]]);
    release();
    await tick();
    await tick();
    expect(posted.map((x) => x.body.brokers)).toEqual([["Kalshi"], ["Kalshi", "Alpaca", "Webull"]]);
  });

  it("keeps dropdowns above sticky bands, prevents chip clipping, and uses dark crimson red tokens", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    for (const pale of ["#ff7b72", "#ff6b6b", "#ff5f56"]) expect(css).not.toContain(pale);

    const zIndexOf = (selector: string) => {
      const i = css.indexOf(selector);
      expect(i).toBeGreaterThan(-1);
      const block = css.slice(i, css.indexOf("}", i));
      const m = block.match(/z-index:\s*(\d+)/);
      expect(m).not.toBeNull();
      return Number(m![1]);
    };

    const zOtBand = zIndexOf(".ot-band {");
    const zCmenu = zIndexOf(".cmenu-list {");
    const zMoney = zIndexOf(".money-menu .money-list {");
    expect(zCmenu).toBeGreaterThan(zOtBand);
    expect(zMoney).toBeGreaterThan(zOtBand);

    const chipsStart = css.indexOf("\n.acct-chips {");
    expect(chipsStart).toBeGreaterThan(-1);
    const chipsBlock = css.slice(chipsStart, css.indexOf("}", chipsStart));
    expect(chipsBlock).not.toContain("max-height");

    expect(css).toContain("flex-wrap: nowrap");
    expect(css).toContain("white-space: nowrap");
    expect(css).toContain(".acct-chip .money-mode { flex: none;");
    expect(css).toContain(".acct-chip .money-name { overflow: hidden; text-overflow: ellipsis; }");
    expect(css).toContain(".acct-chips .chip-wrap, .acct-chips .chip-wrap button.acct-chip, .acct-chips .chip-wrap + .chip-boundary { max-width: none; }");
    expect(css).toContain("nav.fkeys .fkey.real { background: var(--red); color: #000;");
    expect(css).toContain("button.primary.real:hover:not(:disabled)");
    expect(css).toContain("button.real:disabled, button.primary.real:disabled");
    expect(css).toContain("button.onoff.on.real .knob { background: var(--white); }");
    expect(css).toContain(".ot.ot-live .ot-band");
    expect(css).toContain("var(--red-bg)");
    expect(css).toContain(".ot.ot-live .ot-name { color: var(--red);");
  });
});
