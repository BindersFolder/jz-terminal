// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { momentumRows, myRows, rankedRows, rowTags, scanView } from "../src/phone/scan";
import type { PhoneDo } from "../src/phone/views";

const NOW = Date.parse("2026-12-23T15:00:00Z");
const MIN = 60_000;

const alert = (symbol: string, minsAgo: number, over: any = {}, group: any = {}) => ({
  group_id: Math.round(100_000 - minsAgo * 10),
  latest: {
    id: 1,
    timestamp_ms: NOW - minsAgo * MIN,
    symbol,
    price: 5.31,
    volume: 1_200_000,
    float_shares: 3_500_000,
    relative_volume_daily: 6.2,
    relative_volume_5m_pct: 2400,
    gap_pct: 18.5,
    change_from_close_pct: 45.3,
    strategy: "low_float_high_rel_vol",
    strategy_name: "Low Float - High Rel Vol",
    matched_strategies: ["low_float_high_rel_vol"],
    news: null,
    news_freshness: "none",
    ...over,
  },
  burst_count: 1,
  burst_span_secs: 0,
  children: [],
  ...group,
});
const jz = (over: any = {}) => ({ caution: {}, collapsed: { state: "clear", flagged: false }, reverse_split: { recent_5d: false, check: false }, float: { state: "known", shares: 3.5e6, source: "SEC", as_of: "2026-12-01" }, news_lane: { lane: "none", headline: null, why: "asked SEC; no headline found" }, ...over });
const hod = (alerts: any[], jz_by_symbol: any = {}, over: any = {}) => ({ on: true, day: "2026-12-23", updated_at: new Date(Date.now()).toISOString(), alerts, jz_by_symbol, ...over });

const row = (symbol: string, over: any = {}) => ({
  symbol,
  rank: 1,
  change_pct: 38.2,
  price: 6.41,
  volume: 4.21e6,
  relvol: 8.3,
  float: { state: "known", shares: 8.1e6, as_of: "2026-12-01", source: "SEC" },
  print_at: "2026-12-23T14:59:50Z",
  print_stale: false,
  news: { state: "none_found" },
  news_lane: { lane: "none", headline: null, why: "asked SEC; no headline found" },
  score: { shown: "4 / 5", group: "one_short", checks: [] },
  missing: ["news catalyst"],
  caution: {},
  ...over,
});
const table = (rows: any[], over: any = {}) => ({ on: true, read_at: new Date(Date.now()).toISOString(), words: "on", rows, ...over });

const said = vi.hoisted((): [string, string][] => []);
vi.mock("../src/notices", async (orig) => ({ ...(await orig<object>()), say: (key: string, words: string) => void said.push([key, words]) }));
const told = (key: string) => said.filter((s) => s[0] === key).pop()?.[1];
const texts = (t: { text: string }[]) => t.map((x) => x.text);

describe("rows", () => {
  it("momentum gives one row per symbol, newest first, with each time it came up", () => {
    const rows = momentumRows(hod([alert("AAAA", 1, { price: 6 }), alert("BBBB", 2), alert("aaaa", 9, { price: 0.5 })], { AAAA: jz(), BBBB: jz() }), NOW);
    expect(rows.map((r) => r.symbol)).toEqual(["AAAA", "BBBB"]);
    expect(texts(rows[0].tags)).toEqual(["×2"]);
    expect(rows[0].price).toBe("6.00");
    expect(rows[0].pct).toBe("+45.3%");
    expect(rows[0].came).toEqual([
      { at: "9:59 am", words: "Low Float - High Rel Vol", price: "6.00" },
      { at: "9:51 am", words: "Low Float - High Rel Vol", price: "0.5000" },
    ]);
    expect(rows[0].line).toEqual(["9:59 am Low Float - High Rel Vol", "Volume 1.20M · Float 3.5M"]);
  });

  it("says a burst in the scanner's words, and leaves out a volume or float it does not know", () => {
    const [r] = momentumRows(hod([alert("AAAA", 1, { volume: 0, float_shares: null }, { burst_count: 3, burst_span_secs: 8 })], { AAAA: jz({ float: { state: "unknown" } }) }), NOW);
    expect(r.line).toEqual(["9:59 am Low Float - High Rel Vol (3 in 8 sec)", ""]);
    expect(r.facts).toContain("Float not known");
  });

  it("keeps the % of a stock that may have split, with a mark", () => {
    const split = { reverse_split: { check: true, detail: "1 for 20 on Dec 21" } };
    const m = momentumRows(hod([alert("AAAA", 1)], { AAAA: jz(split) }), NOW)[0];
    const r = rankedRows(table([row("AAAA", split)]), NOW)[0];
    const mine = myRows([{ symbol: "AAAA", kind: "stock" }], { AAAA: { shown: 5, change_pct: 900, state: "live", read_at: new Date(NOW).toISOString() } }, hod([], { AAAA: jz(split) }), NOW)[0];
    for (const x of [m, r, mine]) {
      expect(x.pct).toMatch(/^\+/);
      expect(x.tags).toContainEqual({ text: "split, check", why: "1 for 20 on Dec 21" });
    }
  });

  it("carries every caution the full page does", () => {
    const r = rankedRows(
      table([
        row("AAAA", {
          print_stale: true,
          below_floor: true,
          floor_reason: "thin: $80k today",
          low_volume: true,
          collapsed: { flagged: true, why: "down 60% in 5 days" },
          caution: {
            china_hk: { flagged: true, label: "CN/HK CAUTION", detail: "US-listed China issuer (CN)" },
            fades_after_hours: { flagged: true, label: "FADES AH", why: "faded 3 of 4 prior hit days" },
            buy_blocked: { flagged: true, label: "BUY BLOCKED", why: "liquidate-only" },
            no_overnight: { flagged: true, label: "NO OVERNIGHT" },
          },
          listing: { country: { state: "known", code: "CN", name: "China", high_risk: true }, corporate_actions: { marks: [{ code: "delisting_notice", label: "DELIST 8-K", tone: "warn", detail: "8-K item 3.01" }, { code: "spac", label: "SPAC", tone: "info" }] } },
        }),
      ]),
      NOW,
    )[0];
    expect(texts(r.tags)).toEqual(["CN/HK CAUTION", "FADES AH", "BUY BLOCKED", "NO OVERNIGHT", "CRASH BOUNCE", "DELIST 8-K", "old print", "thin: $80k today", "low volume"]);
    expect(r.old).toBe(true);
    expect(r.tags.find((t) => t.text === "BUY BLOCKED")!.why).toBe("liquidate-only");
  });

  it("still marks a recent reverse split whose % is adjusted, once", () => {
    const split = { reverse_split: { recent_5d: true, adjusted: true, check: false, detail: "1 for 20 on Dec 21" } };
    const m = momentumRows(hod([alert("AAAA", 1)], { AAAA: jz(split) }), NOW)[0];
    expect(m.tags).toContainEqual({ text: "REV SPLIT", why: "1 for 20 on Dec 21" });
    expect(m.pct).toBe("+45.3%");
    expect(texts(rowTags("AAAA", { row: { reverse_split: { recent_5d: true } } }, NOW))).toEqual(["REV SPLIT"]);
    const marks = [{ code: "reverse_split", label: "REV SPLIT", tone: "warn", detail: "8-K" }];
    expect(texts(rowTags("AAAA", { row: { ...split, listing: { corporate_actions: { marks } } } }, NOW))).toEqual(["REV SPLIT"]);
  });

  it("marks a risky country that has no caution of its own", () => {
    expect(texts(rowTags("AAAA", { row: { listing: { country: { state: "known", code: "KY", name: "Cayman Islands", high_risk: true } } } }, NOW))).toEqual(["KY"]);
  });

  it("says the warnings are not known for a stock off the scanner's list", () => {
    const r = momentumRows(hod([alert("AAAA", 1)]), NOW)[0];
    expect(texts(r.tags)).toEqual(["×1", "warnings not known"]);
    // True also while the scanner is off or its last read is old.
    expect(r.tags[1].why).toBe("AAAA was not on the scanner's list when it last read, so what it would warn about is not known.");
  });

  it("puts ranked rows in the full page's order: live, then dead, a split where it ranks", () => {
    const rows = rankedRows(table([row("DEAD", { print_stale: true }), row("SPLT", { reverse_split: { check: true } }), row("LIVE"), row("LIV2")]), NOW);
    expect(rows.map((r) => r.symbol)).toEqual(["SPLT", "LIVE", "LIV2", "DEAD"]);
    expect(rows[1].line).toEqual(["9:59 am · Meets 4 / 5", "Volume 4.21M · Float 8.1M"]);
    expect(rows[1].facts[0]).toBe("Still needs: news catalyst");
  });

  it("says why a stock has no relative volume, and what a number can only be too low against", () => {
    const facts = (more: object) => rankedRows(table([row("AAAA", { gap_pct: null, spread_usd: null, spread_pct: null, ...more })]), NOW)[0].facts.filter((f) => f.includes("elative volume"));
    expect(facts({ relvol: null, relvol_read: { why: "normal volume too small" } })).toEqual(["Relative volume unknown: normal volume too small"]);
    expect(facts({ relvol: 1.2, relvol_basis: "day", relvol_read: { why: "no candles yet" } })).toEqual(["Relative volume 1.2x", "Relative volume not counted: no candles yet"]);
    expect(facts({ relvol: 77, relvol_basis: "at_least", relvol_read: { why: null } })).toEqual(["Relative volume ≥77.0x"]);
    expect(facts({ relvol: 6 })).toEqual(["Relative volume 6.0x"]);
  });

  it("puts the day in front of a time that is not today's", () => {
    const last = (at: string, now = NOW) => myRows([{ symbol: "ABCD", kind: "stock" }], { ABCD: { shown: 5, state: "live", source: "schwab", trade_time: Date.parse(at) } }, hod([]), now)[0].line[0];
    expect(last("2026-12-23T14:45:00Z")).toBe("Last trade 9:45 am");
    expect(last("2026-12-22T14:45:00Z")).toBe("Last trade Tue 9:45 am");
    expect(last("2026-12-17T14:45:00Z")).toBe("Last trade Thu 9:45 am");
    // A week back the weekday alone would be today's.
    expect(last("2026-12-16T14:45:00Z")).toBe("Last trade Dec 16, 9:45 am");
    expect(last("2025-12-22T14:45:00Z")).toBe("Last trade Dec 22, 2025, 9:45 am");
    // The day is New York's: 11:30 pm there is already the next day in London.
    expect(last("2026-12-23T04:30:00Z", Date.parse("2026-12-23T04:40:00Z"))).toBe("Last trade 11:30 pm");
    const old = { print_stale: true, print_at: "2026-12-22T14:45:00Z" };
    expect(rowTags("ABCD", { row: old }, NOW)[0]).toEqual({ text: "old print", why: "Last trade Tue 9:45 am." });
    expect(rankedRows(table([row("ABCD", old)]), NOW)[0].line[0]).toBe("Tue 9:45 am · Meets 4 / 5");
    const m = momentumRows(hod([alert("ABCD", 24 * 60)]), NOW)[0];
    expect(m.line[0]).toBe("Tue 10:00 am Low Float - High Rel Vol");
    expect(m.came[0].at).toBe("Tue 10:00 am");
  });

  it("gives the same warnings on all three lists", () => {
    const marks = { listing: { country: { state: "known", code: "KY", name: "Cayman Islands", high_risk: true } }, print_stale: true, print_at: "2026-12-23T14:40:00Z", below_floor: true, floor_reason: "thin: $80k today", low_volume: true };
    const want = ["KY", "old print", "thin: $80k today", "low volume"];
    expect(texts(rankedRows(table([row("ABCD", marks)]), NOW)[0].tags)).toEqual(want);
    expect(texts(momentumRows(hod([alert("ABCD", 1)], { ABCD: jz(marks) }), NOW)[0].tags)).toEqual(["×1", ...want]);
    expect(texts(myRows([{ symbol: "ABCD", kind: "stock" }], {}, hod([], { ABCD: jz(marks) }), NOW)[0].tags)).toEqual(want);
  });

  it("says of a day that is over nothing that was true of that day only", () => {
    const row = jz({ caution: { china_hk: { flagged: true, label: "CN/HK CAUTION", detail: "" } }, print_stale: true, below_floor: true, floor_reason: "thin: $80k today", low_volume: true });
    const d = hod([alert("ABCD", 18 * 60 + 15)], { ABCD: row }, { on: false, day: "2026-12-22" });
    const mine = myRows([{ symbol: "ABCD", kind: "stock" }], {}, d, NOW)[0];
    expect(texts(mine.tags)).toEqual(["CN/HK CAUTION"]);
    expect(mine.line[1]).toBe("");
    expect(mine.came).toEqual([]);
    expect(texts(momentumRows(d, NOW)[0].tags)).toEqual(["×1", "CN/HK CAUTION"]);
    // The scanner's day turns at 4:00 am in New York, not at midnight.
    expect(texts(myRows([{ symbol: "ABCD", kind: "stock" }], {}, d, Date.parse("2026-12-23T08:59:00Z"))[0].tags)).toContain("×1");
  });

  it("names IBKR's price in a list that is Schwab's", () => {
    const at = new Date(NOW - 5000).toISOString();
    const quotes = { ABCD: { shown: 5, state: "live", source: "schwab" }, LMNO: { shown: 6, state: "live", read_at: at }, WXYZ: { state: "reading", words: "Reading WXYZ from IBKR…" } };
    const items = ["ABCD", "LMNO", "WXYZ"].map((symbol) => ({ symbol, kind: "stock" }));
    const tags = (schwab: boolean) => myRows(items, quotes, hod([]), NOW, schwab).map((r) => texts(r.tags));
    expect(tags(true)).toEqual([[], ["IBKR price"], []]);
    expect(tags(false)).toEqual([[], [], []]);
  });

  it("shows the newest headline with its source", () => {
    const old = { headline: "Old", source: "SEC", at: "2026-12-23T10:00:00Z" };
    const r = momentumRows(hod([alert("AAAA", 1, { news: { headline: "New", source: "Benzinga", published_at_ms: NOW - 5 * MIN } })], { AAAA: jz({ news_lane: old, catalyst: { kind: "OFFERING", ...old } }) }), NOW)[0];
    expect(r.news!.headline).toBe("New");
    expect(r.news!.from).toContain("Benzinga");
    const s = rankedRows(table([row("AAAA", { news_lane: old, catalyst: { kind: "OFFERING", ...old } })]), NOW)[0];
    expect(s.news!.from).toMatch(/^OFFERING · .* ago · SEC$/);
  });

  it("my list: no price and no trading for a future or an option, old and delayed prices said", () => {
    const iso = (s: number) => new Date(NOW - s * 1000).toISOString();
    const rows = myRows(
      [
        { symbol: "ES", kind: "future" },
        { symbol: "SPY 261223C00700000", kind: "option" },
        { symbol: "OLDD", kind: "stock" },
        { symbol: "SLOW", kind: "fund" },
        { symbol: "NEWW", kind: "stock or fund" },
        { symbol: "FINE", kind: "stock" },
      ],
      {
        ES: { shown: 9 },
        OLDD: { shown: 5, change_pct: 1, state: "live", stale: true, read_at: iso(300) },
        SLOW: { shown: 6, change_pct: -1, state: "delayed", words: "Delayed: 15 minutes", stale: false, read_at: iso(3) },
        NEWW: { state: "reading", stale: true, words: "Reading NEWW from IBKR…" },
        FINE: { shown: 7, change_pct: 2, state: "live", stale: true, read_at: iso(25) },
      },
      hod([alert("FINE", 3), alert("ES", 2)], { FINE: jz() }),
      NOW,
    );
    const by = Object.fromEntries(rows.map((r) => [r.symbol, r]));
    expect(by.ES).toMatchObject({ price: "—", came: [], shut: "Only stocks and funds open in the Trade tab.", tags: [] });
    expect(by["SPY 261223C00700000"].shut).not.toBe("");
    expect(texts(by.OLDD.tags)).toEqual(["old price"]);
    expect(by.OLDD.old).toBe(true);
    expect(texts(by.SLOW.tags)).toEqual(["delayed"]);
    expect(by.NEWW.price).toBe("—");
    expect(by.NEWW.line[0]).toBe("Reading NEWW from IBKR…");
    expect(texts(by.FINE.tags)).toEqual(["×1"]);
    expect(by.FINE.shut).toBe("");
  });
});

describe("the tab", () => {
  let root: HTMLElement;
  let end: () => void;
  let answers: Record<string, any>;
  let calls: { url: string; method: string }[];
  let to: { [K in keyof PhoneDo]: ReturnType<typeof vi.fn> };
  let hidden = false;

  const start = async () => {
    end = scanView(root, to as unknown as PhoneDo);
    await settle();
  };
  const settle = () => vi.advanceTimersByTimeAsync(0);
  const poll = () => vi.advanceTimersByTimeAsync(5000);
  const btn = (s: string) => root.querySelector<HTMLElement>(`button[data-s="${s}"]`)!;
  const shown = () => [...root.querySelectorAll<HTMLElement>("button[data-s]")].map((b) => b.dataset.s);
  const act = (a: string) => root.querySelector<HTMLElement>(`.scan-more:not([hidden]) [data-a="${a}"]`);
  const says = () => root.querySelector(".scan-says")!.textContent;
  const pick = (k: string) => root.querySelector<HTMLElement>(`[data-list="${k}"]`)!.click();
  const see = (h: boolean) => {
    hidden = h;
    document.dispatchEvent(new Event("visibilitychange"));
  };

  beforeEach(() => {
    vi.useFakeTimers({ now: NOW });
    localStorage.clear();
    said.length = 0;
    hidden = false;
    Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
    root = document.createElement("main");
    document.body.replaceChildren(root);
    to = { go: vi.fn(), trade: vi.fn(), logout: vi.fn(), full: vi.fn() };
    calls = [];
    answers = {
      "/api/scanner/hod": hod([alert("AAAA", 1), alert("BBBB", 2), alert("AAAA", 4)], { AAAA: jz(), BBBB: jz() }),
      "/api/scanner": table([row("RRRR"), row("SSSS")]),
      "/api/watchlists": { lists: [] },
      "/api/quotes": { quotes: {}, schwab: { source: "schwab" } },
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        calls.push({ url, method: init?.method ?? "GET" });
        const a = answers[url.split("?")[0]];
        if (a instanceof Promise) return a;
        if (typeof a === "number") return new Response(JSON.stringify({ error: "the store is busy" }), { status: a });
        return new Response(JSON.stringify(a), { status: 200, headers: { "x-station-now-ms": String(Date.now()) } });
      }),
    );
  });
  afterEach(() => {
    end?.();
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    vi.useRealTimers();
    vi.unstubAllGlobals();
    delete (document as any).hidden;
  });

  it("opens on momentum, one row per stock, and says when it was read", async () => {
    await start();
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    expect(btn("AAAA").textContent).toContain("×2");
    expect(root.querySelector(".scan-at")!.textContent).toBe("read 10:00:00 am");
  });

  it("shows a halt beside its stock, says it under the open row's buttons, and how new the list is", async () => {
    answers["/api/halts"] = { as_of: new Date(NOW).toISOString(), stale: false, cut: false, problem: "", src: "x", rows: [{ symbol: "AAAA", halted_at: new Date(NOW - 60_000).toISOString(), resume_at: null, code: "LUDP", reason: "volatility pause" }] };
    await start();
    btn("AAAA").click();
    const buy = act("buy")!;
    // Three reads with nothing new, then one that draws the row again.
    for (let i = 0; i < 3; i++) await poll();
    const mid = btn("AAAA").querySelector(".halt-chip");
    expect(mid?.textContent).toBe("HALT");
    answers["/api/scanner/hod"] = hod([alert("AAAA", 1), alert("BBBB", 2), alert("AAAA", 4), alert("AAAA", 5)], { AAAA: jz(), BBBB: jz() });
    await poll();
    const chip = (s: string) => btn(s).querySelector<HTMLElement>(".halt-chip")!;
    expect(chip("AAAA").textContent).toBe("HALT");
    expect(chip("BBBB").hidden).toBe(true);
    const line = root.querySelector<HTMLElement>(".scan-more:not([hidden]) .halt-row")!;
    expect(line.hidden).toBe(false);
    expect(line.textContent).toContain("volatility pause");
    expect(act("buy")).toBe(buy);
    expect(line.compareDocumentPosition(buy) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
    expect(root.textContent).toContain("Halts as of");
  });

  const halts = (rows: any[] = [], over: any = {}) => ({ as_of: new Date(NOW).toISOString(), stale: false, cut: false, problem: "", src: "x", rows, ...over });
  const underButtons = () => root.querySelector<HTMLElement>(".scan-more:not([hidden]) .scan-halt")!;
  const mineOf = (...items: any[]) => {
    answers["/api/watchlists"] = { lists: [{ id: 1, name: "One", items }] };
    pickKept("mine");
  };

  it("an open row says whether its stock is halted, or that it is not known", async () => {
    answers["/api/halts"] = halts();
    mineOf({ symbol: "ABCD", kind: "stock" }, { symbol: "LMNO.RT", kind: "stock" });
    await start();
    await vi.advanceTimersByTimeAsync(7000);
    btn("ABCD").click();
    expect(underButtons().textContent).toContain("Halted: No · list as of 10:00 AM");
    expect(underButtons().compareDocumentPosition(act("buy")!) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
    btn("LMNO.RT").click();
    expect(underButtons().textContent).toContain("Halted: not known");
  });

  it("says above the rows that the halt list is old", async () => {
    answers["/api/halts"] = halts([], { stale: true });
    await start();
    await vi.advanceTimersByTimeAsync(7000);
    const says = root.querySelector(".ph-stack > .halt-badge")!;
    expect(says.textContent).toBe("Halts not read since 10:00 AM");
    expect(says.compareDocumentPosition(root.querySelector(".scan-list")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("a future never wears the halt of a stock with the same letters", async () => {
    const halted = (symbol: string) => ({ symbol, halted_at: new Date(NOW - 60_000).toISOString(), resume_at: null, code: "T1", reason: "news pending" });
    answers["/api/halts"] = halts([halted("FGHI"), halted("ABCD")]);
    mineOf({ symbol: "FGHI", kind: "future" }, { symbol: "ABCD", kind: "stock" });
    await start();
    await vi.advanceTimersByTimeAsync(7000);
    expect(btn("ABCD").textContent).toContain("HALT");
    expect(btn("FGHI").textContent).not.toContain("HALT");
    btn("ABCD").click();
    expect(underButtons().hidden).toBe(false);
    btn("FGHI").click();
    expect(underButtons().hidden).toBe(true);
    // The same letters put on the list again, now as a stock.
    mineOf({ symbol: "FGHI", kind: "stock" });
    await vi.advanceTimersByTimeAsync(15_000);
    expect(btn("FGHI").textContent).toContain("HALT");
    expect(underButtons().hidden).toBe(false);
  });

  it("opens one row at a time and hands Chart and Buy to the Trade tab", async () => {
    await start();
    btn("AAAA").click();
    expect(root.querySelectorAll(".scan-ev")).toHaveLength(2);
    // Add and AskJ are the third and the fourth button.
    expect([...act("chart")!.parentElement!.children].map((b) => b.textContent)).toEqual(["Chart", "Buy", "Add", "AskJ"]);
    act("chart")!.click();
    act("buy")!.click();
    expect(to.trade.mock.calls).toEqual([["AAAA"], ["AAAA", "buy"]]);
    btn("BBBB").click();
    expect(root.querySelectorAll(".scan-more:not([hidden])")).toHaveLength(1);
    expect(btn("AAAA").getAttribute("aria-expanded")).toBe("false");
    btn("BBBB").click();
    expect(root.querySelectorAll(".scan-more:not([hidden])")).toHaveLength(0);
  });

  it("lists at most 12 times, then how many more", async () => {
    answers["/api/scanner/hod"] = hod(Array.from({ length: 15 }, (_, i) => alert("AAAA", i + 1)), { AAAA: jz() });
    await start();
    btn("AAAA").click();
    expect(root.querySelectorAll(".scan-ev")).toHaveLength(12);
    expect(root.querySelector(".scan-body")!.textContent).toContain("and 3 more");
    expect(btn("AAAA").textContent).toContain("×15");
  });

  it("keeps the open row, its buttons and the order through a read, and offers what is new", async () => {
    await start();
    btn("BBBB").click();
    const [b, buy] = [btn("BBBB"), act("buy")];
    answers["/api/scanner/hod"] = hod([alert("CCCC", 0), alert("BBBB", 0, { price: 9.99 }), alert("AAAA", 1)], { AAAA: jz(), BBBB: jz(), CCCC: jz() });
    await poll();
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    expect(btn("BBBB")).toBe(b);
    expect(act("buy")).toBe(buy);
    expect(b.textContent).toContain("9.99");
    const show = root.querySelector<HTMLElement>(".scan-new button")!;
    expect(show.parentElement!.hidden).toBe(false);
    expect(show.textContent).toBe("2 new · Show");
    show.click();
    expect(shown()).toEqual(["CCCC", "BBBB", "AAAA"]);
    expect(btn("BBBB")).toBe(b);
    expect(b.getAttribute("aria-expanded")).toBe("true");
    expect(show.parentElement!.hidden).toBe(true);
  });

  it("puts new rows in place by itself at the top with nothing open", async () => {
    await start();
    answers["/api/scanner/hod"] = hod([alert("CCCC", 0), alert("AAAA", 1)], { AAAA: jz(), CCCC: jz() });
    await poll();
    expect(shown()).toEqual(["CCCC", "AAAA"]);
    expect(root.querySelector<HTMLElement>(".scan-new")!.hidden).toBe(true);
  });

  it("holds the order for a reader who has scrolled, and marks a row that left", async () => {
    pickKept("ranked");
    await start();
    root.scrollTop = 200;
    answers["/api/scanner"] = table([row("TTTT"), row("SSSS")]);
    await poll();
    expect(shown()).toEqual(["RRRR", "SSSS"]);
    expect(btn("RRRR").textContent).toContain("left the list");
    expect(root.querySelector('[data-row="RRRR"]')!.classList.contains("is-old")).toBe(true);
    root.querySelector<HTMLElement>(".scan-new button")!.click();
    expect(shown()).toEqual(["TTTT", "SSSS"]);
  });

  it("draws nothing while a finger is down, and catches up after it lifts", async () => {
    await start();
    root.dispatchEvent(new Event("touchstart"));
    answers["/api/scanner/hod"] = hod([alert("CCCC", 0)], { CCCC: jz() });
    await poll();
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    root.dispatchEvent(new Event("touchend", { bubbles: true }));
    await vi.advanceTimersByTimeAsync(100);
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    await vi.advanceTimersByTimeAsync(300);
    expect(shown()).toEqual(["CCCC"]);
  });

  it("draws again once every finger is up, also when the last one lifts outside the list", async () => {
    await start();
    const tabs = document.body.appendChild(document.createElement("nav"));
    const touch = (on: HTMLElement, type: string, left: number) => on.dispatchEvent(Object.assign(new Event(type, { bubbles: true }), { touches: Array(left).fill({}) }));
    touch(root, "touchstart", 1);
    touch(tabs, "touchstart", 2);
    answers["/api/scanner/hod"] = hod([alert("CCCC", 0)], { CCCC: jz() });
    await poll();
    touch(root, "touchend", 1);
    await vi.advanceTimersByTimeAsync(400);
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    touch(tabs, "touchend", 0);
    await vi.advanceTimersByTimeAsync(400);
    expect(shown()).toEqual(["CCCC"]);
  });

  it("a failed read keeps the rows and says from when they are", async () => {
    await start();
    answers["/api/scanner/hod"] = 503;
    await poll();
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    expect(root.querySelector(".scan-at")!.textContent).toBe("old, 10:00 am");
    expect(root.querySelector(".scan-at")!.classList.contains("is-late")).toBe(true);
    expect(root.querySelector<HTMLElement>(".scan-says")!.hidden).toBe(true);
    expect(told("phone.scan-old")).toBe("Could not read the scan list just now: the store is busy. What it shows is from 10:00 am.");
    answers["/api/scanner/hod"] = hod([alert("AAAA", 1)], { AAAA: jz() });
    await poll();
    expect(root.querySelector(".scan-at")!.textContent).toMatch(/^read /);
  });

  it("names the day of what it still shows when that is not today's", async () => {
    await start();
    see(true);
    vi.setSystemTime(Date.parse("2026-12-24T14:40:00Z"));
    answers["/api/scanner/hod"] = 503;
    see(false);
    await settle();
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    expect(root.querySelector(".scan-at")!.textContent).toBe("old, Wed 10:00 am");
  });

  it("says the age of a read that is over 15 seconds old", async () => {
    answers["/api/scanner/hod"] = hod([alert("AAAA", 1)], {}, { updated_at: new Date(NOW - 40_000).toISOString() });
    await start();
    expect(root.querySelector(".scan-at")!.textContent).toBe("read 9:59:20 am · 40 sec old");
    expect(root.querySelector(".scan-at")!.classList.contains("is-late")).toBe(true);
  });

  it("goes by the program's clock when the phone's is wrong", async () => {
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      calls.push({ url, method: init?.method ?? "GET" });
      const t = Date.now() + 3_600_000;
      return new Response(JSON.stringify(hod([alert("AAAA", 1)], {}, { updated_at: new Date(t - 2000).toISOString() })), { status: 200, headers: { "x-station-now-ms": String(t) } });
    }));
    await start();
    expect(root.querySelector(".scan-at")!.textContent).toBe("read 10:59:58 am");
  });

  it("puts the open row's buttons back where they were when a line is added above them", async () => {
    await start();
    btn("AAAA").click();
    const spot = act("buy")!.parentElement!;
    // jsdom lays nothing out: each time listed is 28 px here.
    const top = () => 100 + root.querySelectorAll(".scan-ev").length * 28 - root.scrollTop;
    const box = (t: number, height: number) => ({ top: t, bottom: t + height, height }) as DOMRect;
    spot.getBoundingClientRect = () => box(top(), 44);
    root.getBoundingClientRect = () => box(0, 700);
    const was = top();
    answers["/api/scanner/hod"] = hod([alert("AAAA", 0), alert("AAAA", 1), alert("BBBB", 2), alert("AAAA", 4)], { AAAA: jz(), BBBB: jz() });
    await poll();
    expect(root.querySelectorAll(".scan-ev")).toHaveLength(3);
    expect(top()).toBe(was);
  });

  it("draws nothing while the page is still gliding", async () => {
    await start();
    answers["/api/scanner/hod"] = hod([alert("CCCC", 0)], { CCCC: jz() });
    await vi.advanceTimersByTimeAsync(4900);
    root.dispatchEvent(new Event("scroll"));
    await vi.advanceTimersByTimeAsync(200);
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    await vi.advanceTimersByTimeAsync(200);
    expect(shown()).toEqual(["CCCC"]);
  });

  it("an answer that never comes counts as a failure", async () => {
    answers["/api/scanner/hod"] = new Promise(() => {});
    await start();
    expect(says()).toBe("Reading…");
    await vi.advanceTimersByTimeAsync(10_000);
    expect(says()).toContain("Could not read it: No answer from the program in 10 s");
  });

  it("stops while hidden and reads once at once on return", async () => {
    // The halt list is read apart, and stops while hidden too.
    const own = () => calls.filter((c) => c.url !== "/api/halts");
    await start();
    const n = own().length;
    see(true);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(own()).toHaveLength(n);
    see(false);
    await settle();
    expect(own()).toHaveLength(n + 1);
    await poll();
    expect(own()).toHaveLength(n + 2);
  });

  it("does nothing after it ends, even for an answer on its way", async () => {
    let answer!: (r: Response) => void;
    answers["/api/scanner/hod"] = new Promise((r) => (answer = r));
    await start();
    const before = root.innerHTML;
    end();
    answer(new Response(JSON.stringify(hod([alert("AAAA", 1)])), { status: 200 }));
    await vi.advanceTimersByTimeAsync(60_000);
    see(false);
    await settle();
    expect(root.innerHTML).toBe(before);
    expect(calls).toHaveLength(1);
  });

  it("an answer for the list left behind is not drawn", async () => {
    let answer!: (r: Response) => void;
    answers["/api/scanner/hod"] = new Promise((r) => (answer = r));
    await start();
    pick("ranked");
    await settle();
    answer(new Response(JSON.stringify(hod([alert("AAAA", 1)])), { status: 200 }));
    await settle();
    expect(shown()).toEqual(["RRRR", "SSSS"]);
    expect(localStorage.getItem("phone.scan.list")).toBe("ranked");
  });

  it("uses the full page's words when off, outside its hours, and before the first read", async () => {
    answers["/api/scanner"] = { on: false, rows: [], words: "the scanner is off (Setup); nothing is asked" };
    pickKept("ranked");
    await start();
    expect(says()).toContain("OFF: switch on in Setup");
    [...root.querySelectorAll<HTMLElement>(".scan-says button")].find((b) => b.textContent === "Setup")!.click();
    expect(to.go).toHaveBeenCalledWith("/setup?tab=news");
    answers["/api/scanner"] = { on: true, rows: [], words: "on; the first read is under way", hours: { inside: false, words: "Outside this preset's hours (7:00 to 10:00 am ET)" } };
    await poll();
    expect(says()).toContain("Outside this preset's hours (7:00 to 10:00 am ET)");
    expect(says()).toContain("on; the first read is under way");
  });

  it("momentum says from when its warnings are while the scanner is off", async () => {
    const thin = { ABCD: jz({ low_volume: true }) };
    const off = (updated_at: string | null, day: string) => (answers["/api/scanner/hod"] = hod([alert("ABCD", 25)], thin, { on: false, updated_at, day }));
    off("2026-12-23T14:40:00Z", "2026-12-23");
    await start();
    expect(btn("ABCD").textContent).toContain("low volume");
    expect(says()).toContain("OFF: switch on in Setup");
    expect(says()).toContain("These came up before it was switched off; their warnings are from 9:40 am.");
    off("2026-12-22T20:50:00Z", "2026-12-22");
    await poll();
    expect(says()).toContain("These came up before it was switched off; their warnings are from Tue 3:50 pm.");
    // No time is made up when none is given.
    off(null, "2026-12-22");
    await poll();
    expect(says()).toContain("These came up before it was switched off.");
  });

  it("says what the scanner hides", async () => {
    answers["/api/scanner"] = table([row("RRRR")], { collapsed_hidden: 2, stale_hidden: 1, excluded_by_checklist: [{ symbol: "HIJK", line: "Chinese ADRs" }] });
    pickKept("ranked");
    await start();
    expect(root.querySelector(".scan-foot")!.textContent).toBe("Hidden: 2 crash bounce, 1 with an old print, thin volume or a wide spread, 1 by your checklist.");
  });

  it("my list: a picker for several lists, its choice kept, and no buttons for a future", async () => {
    answers["/api/watchlists"] = { lists: [{ id: 1, name: "One", items: [{ symbol: "SPY", kind: "fund" }] }, { id: 2, name: "Two", items: [{ symbol: "ES", kind: "future" }, { symbol: "QQQ", kind: "fund" }] }] };
    answers["/api/quotes"] = { quotes: { SPY: { shown: 700, change_pct: 0.5, state: "live", source: "schwab" }, QQQ: { shown: 600, change_pct: -0.5, state: "live", source: "schwab" } }, schwab: { source: "schwab" } };
    pickKept("mine");
    await start();
    expect(shown()).toEqual(["SPY"]);
    const picker = root.querySelector("select")!;
    expect(picker.hidden).toBe(false);
    picker.value = "2";
    picker.dispatchEvent(new Event("change"));
    await settle();
    expect(shown()).toEqual(["ES", "QQQ"]);
    expect(localStorage.getItem("phone.scan.watch")).toBe("2");
    expect(calls.filter((c) => c.url.startsWith("/api/quotes")).at(-1)!.url).toBe("/api/quotes?symbols=QQQ");
    btn("ES").click();
    expect(act("buy")!.parentElement!.hidden).toBe(true);
    btn("QQQ").click();
    expect(act("buy")!.parentElement!.hidden).toBe(false);
  });

  it("my list's read time is that of its oldest price", async () => {
    const iso = (s: number) => new Date(NOW - s * 1000).toISOString();
    answers["/api/watchlists"] = { lists: [{ id: 1, name: "One", items: [{ symbol: "SPY", kind: "fund" }, { symbol: "QQQ", kind: "fund" }] }] };
    answers["/api/quotes"] = { quotes: { SPY: { shown: 700, state: "live", stale: false, read_at: iso(2) }, QQQ: { shown: 600, state: "live", stale: true, read_at: iso(32) } }, schwab: null };
    pickKept("mine");
    await start();
    expect(root.querySelector(".scan-at")!.textContent).toBe("read 9:59:28 am · 32 sec old");
  });

  it("my list says so when the scanner's warnings could not be read", async () => {
    answers["/api/watchlists"] = { lists: [{ id: 1, name: "One", items: [{ symbol: "SPY", kind: "fund" }] }] };
    answers["/api/scanner/hod"] = 503;
    pickKept("mine");
    await start();
    expect(shown()).toEqual(["SPY"]);
    expect(told("phone.scan-warnings")).toContain("its warnings are not shown in My list");
  });

  it("my list says from when the scanner's part is, and claims nothing it has not looked at", async () => {
    mineOf({ symbol: "ABCD", kind: "stock" });
    const offList = "Not on the scanner's list now";
    const body = () => root.querySelector(".scan-body")!.textContent;
    const now = async (over: any) => {
      answers["/api/scanner/hod"] = typeof over === "number" ? over : hod([], {}, over);
      await vi.advanceTimersByTimeAsync(15_000);
    };
    await start();
    btn("ABCD").click();
    expect(root.querySelector<HTMLElement>(".scan-says")!.hidden).toBe(true);
    expect(body()).toContain(offList);

    await now({ updated_at: null, day: null });
    expect(told("phone.scan-warnings")).toBe("The scanner has not read the market yet, so its warnings are not shown in My list.");
    expect(body()).not.toContain(offList);
    expect(body()).toContain("Whether the scanner warns about it is not known now.");

    await now({ updated_at: new Date(NOW - 5 * MIN).toISOString() });
    expect(told("phone.scan-warnings")).toBe("The scanner last read the market 9:55 am, so its warnings in My list can be out of date.");
    expect(body()).not.toContain(offList);

    await now({ on: false, updated_at: "2026-12-22T20:50:00Z", day: "2026-12-22" });
    expect(told("phone.scan-warnings")).toBe("The scanner is off, so it gives no new warnings in My list. Those shown are from Tue 3:50 pm.");
    expect(body()).not.toContain(offList);

    await now(503);
    expect(told("phone.scan-warnings")).toContain("its warnings are not shown in My list");
    expect(body()).not.toContain(offList);
    expect(root.querySelector<HTMLElement>(".scan-says")!.hidden).toBe(true);
  });

  it("my list does not blame the scanner when it is the phone that cannot read", async () => {
    mineOf({ symbol: "ABCD", kind: "stock" });
    await start();
    answers["/api/watchlists"] = 503;
    await vi.advanceTimersByTimeAsync(90_000);
    expect(root.querySelector(".scan-at")!.textContent).toBe("old, 10:00 am");
    expect(said.filter((s) => s[0] === "phone.scan-warnings")).toEqual([]);
  });

  it("my list says which prices are not Schwab's", async () => {
    const foot = () => root.querySelector(".scan-foot")!.textContent;
    mineOf({ symbol: "ABCD", kind: "stock" }, { symbol: "LMNO", kind: "stock" });
    const [ABCD, LMNO] = [{ shown: 5, state: "live", source: "schwab" }, { shown: 6, state: "live", read_at: new Date(NOW).toISOString() }];
    answers["/api/quotes"] = { quotes: { ABCD, LMNO }, schwab: { source: "schwab" } };
    await start();
    expect(btn("LMNO").textContent).toContain("IBKR price");
    expect(foot()).toBe("Prices from Schwab, except those marked IBKR price; each can be a little older than the read time above.");
    answers["/api/quotes"] = { quotes: { ABCD, LMNO: ABCD }, schwab: { source: "schwab" } };
    await vi.advanceTimersByTimeAsync(15_000);
    expect(foot()).toBe("Prices from Schwab; each can be a little older than the read time above.");
  });

  it("a headline is text, never markup", async () => {
    const bad = '<img src=x onerror="alert(1)">';
    answers["/api/scanner/hod"] = hod([alert("AAAA", 1, { news: { headline: bad, source: "<b>x</b>", published_at_ms: NOW } })], { AAAA: jz() });
    await start();
    btn("AAAA").click();
    expect(root.querySelector("img")).toBeNull();
    expect(root.querySelector(".scan-news")!.textContent).toContain(bad);
  });

  function pickKept(k: string) {
    localStorage.setItem("phone.scan.list", k);
  }
});
