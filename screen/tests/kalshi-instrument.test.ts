import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import cases from "./cost-cases.json";

const drawn: { kind: string; data: any[]; lines: any[] }[] = [];
const chartFails = { on: false };
const view = { ranges: [] as { from: number; to: number }[], scroll: 0 };
vi.mock("lightweight-charts", () => ({
  ColorType: { Solid: "solid" },
  LineSeries: "line",
  CandlestickSeries: "candles",
  HistogramSeries: "histogram",
  createChart: () => ({
    addSeries: (kind: string) => {
      const s = { kind, data: [] as any[], lines: [] as any[] };
      drawn.push(s);
      return {
        createPriceLine: (o: any) => s.lines.push(o),
        setData: (d: any[]) => (s.data = d),
        update: (p: any) => {
          if (chartFails.on) throw new Error("the chart failed");
          if (s.data.length && s.data[s.data.length - 1].time === p.time) s.data[s.data.length - 1] = p;
          else s.data.push(p);
        },
      };
    },
    timeScale: () => ({
      fitContent: () => {},
      setVisibleRange: (r: any) => view.ranges.push(r),
      scrollPosition: () => view.scroll,
    }),
    remove: () => {},
  }),
}));

import { feedBars, kalshiPage, setKalshiStreamFactory, type KStreamLike } from "../src/kalshi";
import { isPick, pickOf, type Handler } from "./kpick";
import { basisPct, closesWords, depthBucket, fmtCompactUsd, fmtFundingPct, fundingCountdown, indexName, isMockPerp, nameCell, perpCategory, perpDisplay, predDisplay, probBucket, safeLink, spreadOf } from "../src/knames";
import { clock } from "../src/fmt";
import { COIN_GAP_S, coinCandles, coinLine, coinOf, K_INDS, LIVE_CAP, LIVE_KEEP, LIVE_SPAN, SIZES, strikesOf, liveTrim, mountKChart, padCoinWindow, bigCandles, liveBars, liveSeed, change, chartBars, changeWords, costLine, costs, foldLive, forgetSizes, keepSize, keptSize, periodEnd, rangesFor, livePush, nyClose, type Candle, type Size } from "../src/kview";

function answer(by: Record<string, Handler>) {
  const calls: { method: string; path: string }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    calls.push({ method: init.method ?? "GET", path });
    if (isPick(path)) {
      const out = await pickOf(by, path);
      return new Response(JSON.stringify(out), { status: "error" in out ? 502 : 200 });
    }
    const key = Object.keys(by).find((k) => path.startsWith(k));
    const v = key ? by[key] : { error: "no such endpoint" };
    const out: any = await (typeof v === "function" ? (v as (p: string) => unknown)(path) : v);
    return new Response(JSON.stringify(out), { status: !key ? 404 : out && typeof out === "object" && "error" in out ? 502 : 200 });
  });
  return calls;
}

const settle = async () => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
};

beforeEach(() => localStorage.setItem("kalshi.size.1d", "1m"));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  drawn.length = 0;
  chartFails.on = false;
  view.ranges.length = 0;
  view.scroll = 0;
  localStorage.clear();
  forgetSizes();
});

const T = "KXNBAGAME-26NOV29MIACLE-MIA";
const NOW = Math.floor(Date.now() / 1000);
const NOW_M = Math.floor(NOW / 60) * 60;
const MARKET = {
  ticker: T,
  name: "Miami at Cleveland Winner?: Miami",
  outcome: "Miami",
  no_outcome: "Cleveland",
  event_ticker: "KXNBAGAME-26NOV29MIACLE",
  close_time: new Date(Date.now() + 6 * 3600_000).toISOString(),
  open_ts: NOW - 3 * 86400,
  yes_bid: 41,
  yes_ask: 43,
  no_bid: 57,
  no_ask: 59,
  last: 42,
  volume: 48210,
  rules: ["If Miami wins, the market resolves to Yes.", "If the game is not played by Dec 13, it resolves to No."],
  site: "demo",
  src: "Kalshi Demo site, GET /markets/" + T,
  read_at: "2026-11-29T14:00:00Z",
};
const CANDLES: Candle[] = [
  { t: NOW_M - 3000, open: 38, high: 40, low: 37, close: 39 },
  { t: NOW_M - 1980, open: 39, high: 47, low: 39, close: 46 },
  { t: NOW_M - 960, open: 46, high: 46, low: 40, close: 40 },
];
const VIEW = {
  set: true,
  site: "demo",
  balance: "$1,000.00",
  positions: [{ ticker: T, name: "Miami", side: "YES", count: 5, avg_cents: 38, now_cents: 41, pl_cents: 15, exposure_cents: 190 }],
  positions_src: "Kalshi Demo site, GET /portfolio/positions",
  orders: [],
  limits: { per_order_cents: 1000, total_cents: 5000, daily_loss_cents: 2000 },
  mine: [],
  stops: [],
  read_at: "2026-11-29T14:00:00Z",
};
const BOOK = {
  ticker: T,
  site: "demo",
  src: "b",
  book: {
    yes: [41, 40, 39, 38, 37].map((p, i) => ({ price: p, size: 100 + i })),
    no: [57, 56, 55, 54, 53].map((p, i) => ({ price: p, size: 200 + i })),
  },
};
const history = (path: string) => ({ ticker: T, site: "demo", range: new URL(path, "http://x").searchParams.get("range"), basis: "last trade", candles: CANDLES, src: "h" });

const button = (root: HTMLElement, name: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement;
const box = (root: HTMLElement, l: string) => root.querySelector(`input[aria-label="${l}"]`) as HTMLInputElement;

async function opened(by: Record<string, Handler>) {
  const calls = answer({
    "/api/kalshi/prices": { quotes: {}, index: {} },
    "/api/kalshi/search": { markets: [{ ticker: T, name: "Miami at Cleveland Winner?: Miami", yes_bid: 41, yes_ask: 43 }] },
    "/api/kalshi/market": MARKET,
    "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" },
    "/api/kalshi/history": history,
    "/api/kalshi/book": BOOK,
    ...by,
    "/api/kalshi": VIEW,
  });
  const root = document.createElement("div");
  document.body.appendChild(root);
  await kalshiPage(root);
  const q = box(root, "Find a market by words or ticker");
  q.value = "miami";
  q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
  await settle();
  return { root, calls, pick: async () => (button(root, "Miami at Cleveland Winner?: Miami").click(), await settle()) };
}

describe("Kalshi instrument view", () => {
  it("a picked market shows every part, top to bottom, at phone width too", async () => {
    Object.defineProperty(window, "innerWidth", { value: 375, configurable: true });
    const { root, calls, pick } = await opened({});
    await pick();
    const text = root.textContent ?? "";
    const ticket = root.querySelector(".k-three") as HTMLElement;
    const order = [".k-kind", ".k-inst", ".k-px", ".k-chg", ".k-quote", ".k-chart", ".k-tf", ".k-book", ".k-pos", ".k-big", ".k-fields", ".k-cost"].map((s) => ticket.querySelector(s) as HTMLElement);
    for (const el of order) {
      expect(el).not.toBeNull();
      expect(el.closest("[hidden]")).toBeNull();
    }
    for (let i = 1; i < order.length; i++) expect(order[i - 1].compareDocumentPosition(order[i]) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(ticket.querySelector(".k-kind")!.textContent).toMatch(/^PREDICTION · closes \w{3} \d+:\d\d (am|pm)$/);
    expect(ticket.querySelector(".k-name")!.textContent).toBe("Miami");
    expect(ticket.querySelector(".k-sub")!.textContent).toBe("Miami at Cleveland");
    expect(ticket.querySelector(".k-px")!.textContent).toBe("42¢ yes · last trade");
    expect(ticket.querySelector(".k-chg")!.textContent).toMatch(/^▲ 3¢ since \w{3} \d+, \d+:\d\d (am|pm)$/);
    expect(ticket.querySelector(".k-chg .up")).not.toBeNull();
    expect(drawn[0].kind).toBe("line");
    expect(drawn[0].data.map((p) => p.value)).toEqual([39, 46, 40]);
    expect([...ticket.querySelectorAll(".k-tf button")].map((b) => b.textContent)).toEqual(["LIVE", "15M", "1H", "4H", "1D", "1W", "1 min", "5 min", "15 min", "30 min", "1 hr", "4 hr", "LINE", "CANDLES"]);
    expect(ticket.querySelector(".k-quote")!.textContent).toContain("YES 41¢ / 43¢");
    expect(ticket.querySelector(".k-quote")!.textContent).toContain("NO 57¢ / 59¢");
    expect(ticket.querySelector(".k-quote")!.textContent).toContain("VOL 48,210");
    expect(ticket.querySelectorAll(".k-book tbody tr")).toHaveLength(5);
    expect(ticket.querySelector(".k-book tbody tr")!.textContent).toBe("41¢10057¢200");
    expect(ticket.querySelector(".k-pos")!.textContent).toBe("You hold 5 YES · paid 38¢ avg · ▲ $0.15 now");
    expect([...ticket.querySelectorAll(".k-big button")].map((b) => b.textContent)).toEqual(["BUY YES 43¢", "BUY NO 59¢"]);
    const rules = ticket.querySelector(".k-rules") as HTMLElement;
    expect(rules.hidden).toBe(true);
    button(root, "Rules").click();
    expect(rules.hidden).toBe(false);
    expect(rules.textContent).toContain("If Miami wins, the market resolves to Yes.");
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/history"))).toHaveLength(0);
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/pick")).map((c) => c.path)).toEqual([`/api/kalshi/pick?ticker=${T}`]);
    expect(calls.some((c) => /\/api\/kalshi\/(market|event|book)\?/.test(c.path))).toBe(false);
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    expect(text).not.toContain("undefined");
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/@media \(max-width: 900px\) \{ \.k-three \{ grid-template-columns: 1fr; \} \}/);
    for (const c of [".k-quote", ".k-tf", ".k-list"]) expect(css).toMatch(new RegExp(`\\${c} \\{[^}]*(flex-wrap: wrap|auto-fit)`));
    root.remove();
  });

  it("a range is read only when tapped; LINE / CANDLES reads nothing; LIVE reads 4H's history once a pick; no history is read on a timer", async () => {
    const { root, calls, pick } = await opened({});
    await pick();
    const reads = () => calls.filter((c) => c.path.startsWith("/api/kalshi/history")).length;
    expect(reads()).toBe(0);
    button(root, "CANDLES").click();
    expect(drawn[drawn.length - 1].kind).toBe("candles");
    expect(drawn[drawn.length - 1].data[1]).toEqual({ time: NOW_M - 1980, open: 39, high: 47, low: 39, close: 46 });
    button(root, "1W").click();
    await settle();
    expect(reads()).toBe(1);
    expect(calls[calls.length - 1].path).toContain("range=1w");
    button(root, "LIVE").click();
    await settle();
    expect(reads()).toBe(2);
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/history"))[1].path).toBe(`/api/kalshi/history?ticker=${T}&range=4h&from=${MARKET.open_ts}`);
    expect(drawn[drawn.length - 1].data.map((p) => p.close)).toEqual([46, 40]);
    button(root, "LIVE").click();
    await settle();
    expect(reads()).toBe(2);
    await new Promise((r) => setTimeout(r, 50));
    expect(reads()).toBe(2);
    root.remove();
  });

  it("BUY YES and BUY NO set the ticket's side and limit; the cost line follows what is typed", async () => {
    const { root, pick } = await opened({});
    await pick();
    button(root, "BUY NO 59¢").click();
    expect(button(root, "NO").getAttribute("aria-pressed")).toBe("true");
    expect(button(root, "BUY").getAttribute("aria-pressed")).toBe("true");
    expect(box(root, "Limit ¢").value).toBe("59");
    const cost = root.querySelector(".k-cost") as HTMLElement;
    expect(cost.textContent).toBe("Cost up to $0.59 · most you can lose $0.59 · pays $1.00 if NO · before fees");
    box(root, "Count").value = "10";
    box(root, "Count").dispatchEvent(new Event("input"));
    expect(cost.textContent).toBe("Cost up to $5.90 · most you can lose $5.90 · pays $10.00 if NO · before fees");
    button(root, "BUY YES 43¢").click();
    expect(cost.textContent).toBe("Cost up to $4.30 · most you can lose $4.30 · pays $10.00 if YES · before fees");
    root.remove();
  });

  it("the cost line agrees with the Preview's figures in the table the server's test checks", () => {
    expect(cases.some((c) => c.side === "yes") && cases.some((c) => c.side === "no")).toBe(true);
    for (const c of cases as any[]) {
      const money = (x: number) => `$${(x / 100).toFixed(2)}`;
      if (c.action === "sell") {
        expect(costLine("sell", c.side, c.count, c.limit_cents, c.slippage_cents ?? null)).toBe(`Sells for at least ${money(c.sells_cents)} if it fills · before fees`);
        continue;
      }
      const k = costs(c.count, c.limit_cents, c.slippage_cents ?? null);
      expect([k.cost, k.most, k.pays]).toEqual([c.cost_cents, c.most_cents, c.pays_cents]);
      expect(costLine("buy", c.side, c.count, c.limit_cents, c.slippage_cents ?? null)).toBe(
        `Cost up to ${money(c.cost_cents)} · most you can lose ${money(c.most_cents)} · pays ${money(c.pays_cents)} if ${c.side.toUpperCase()} · before fees`,
      );
    }
    expect(costLine("buy", "yes", 1, 100, null)).toBe("");
    expect(costLine("sell", "yes", 4, 50, 2)).toBe("Sells for at least $1.92 if it fills · before fees");
  });

  it("names, outcomes and the rule that carry markup are shown as text", async () => {
    const bad = "<img src=x onerror=alert(1)>";
    const { root, pick } = await opened({
      "/api/kalshi/market": { ...MARKET, outcome: bad, rules: [bad] },
      "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: `<b>${bad}</b>`, site: "demo" },
    });
    await pick();
    expect(root.querySelector(".k-name")!.textContent).toBe(bad);
    expect(root.querySelector(".k-sub")!.textContent).toBe(`<b>${bad}</b>`);
    expect(root.querySelector(".k-rules")!.textContent).toBe(bad);
    expect(root.querySelector("img, b")).toBeNull();
    root.remove();
  });

  it("a market with no history, no book, no event title and no last trade still has its ticket", async () => {
    const bare = { ...MARKET, event_ticker: "", last: null, yes_bid: null, yes_ask: null, rules: [], name: "Bare market" };
    const { root, calls, pick } = await opened({
      "/api/kalshi/market": bare,
      "/api/kalshi/history": { ticker: T, site: "demo", basis: null, candles: [] },
      "/api/kalshi/book": { ticker: T, site: "demo", book: null },
    });
    await pick();
    expect(root.querySelector(".k-name")!.textContent).toBe("Bare market");
    expect(root.querySelector(".k-sub")).toBeNull();
    expect(root.querySelector(".k-px")!.textContent).toBe("no trade and no two-sided quote");
    expect(root.querySelector(".k-chart")!.textContent).toBe("Kalshi has no price for this market in this range.");
    expect(calls.some((c) => c.path.startsWith("/api/kalshi/event"))).toBe(false);
    expect(root.textContent).toContain("Kalshi gave no book for this market.");
    expect(button(root, "Rules").hidden).toBe(true);
    expect(button(root, "Preview").closest("[hidden]")).toBeNull();
    root.remove();
  });

  it("a history that fails says so in one line where the chart would be; the mid is said when there is no trade", async () => {
    const { root, pick } = await opened({
      "/api/kalshi/market": { ...MARKET, last: null },
      "/api/kalshi/history": { error: "Kalshi answered 500" },
    });
    await pick();
    expect(root.querySelector(".k-chart")!.textContent).toMatch(/^History not read: /);
    expect(root.querySelector(".k-px")!.textContent).toBe("42¢ yes · mid");
    expect(button(root, "Preview")).toBeTruthy();
    root.remove();
  });

  it("a late pick answer for a market no longer picked is dropped: names, history and book", async () => {
    const later: (() => void)[] = [];
    const hold = (v: unknown) => () => new Promise((r) => later.push(() => r(v)));
    const other = { ...MARKET, ticker: "KXOTHER", name: "Other market", outcome: "Other", event_ticker: "KXOEV", no_cash: true, yes_ask: 20 };
    let miami = 0;
    let others = 0;
    const { root } = await opened({
      "/api/kalshi/search": { markets: [{ ticker: T, name: "Miami at Cleveland Winner?: Miami" }, { ticker: "KXOTHER", name: "Other market" }] },
      "/api/kalshi/event": (p: string) => (p.includes("KXOEV") ? { event_ticker: "KXOEV", title: "Other event", site: "demo" } : { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" }),
      "/api/kalshi/market": (p: string) => (p.includes("KXOTHER") ? (++others === 2 ? hold(other)() : other) : ++miami === 1 ? hold({ ...MARKET, no_cash: true })() : MARKET),
      "/api/kalshi/history": (p: string) => (p.includes("KXOTHER") ? { ...history(p), ticker: "KXOTHER", candles: CANDLES.slice(0, 1) } : history(p)),
      "/api/kalshi/book": (p: string) => (p.includes("KXOTHER") ? { ...BOOK, ticker: "KXOTHER", book: { yes: [{ price: 70, size: 1 }], no: [{ price: 28, size: 1 }] } } : BOOK),
    });
    button(root, "Miami at Cleveland Winner?: Miami").click();
    await settle();
    button(root, "Other market").click();
    await settle();
    later.shift()!();
    await settle();
    expect(root.querySelector(".k-name")!.textContent).toBe("Other");
    expect(root.querySelector(".k-sub")!.textContent).toBe("Other event");
    expect(root.querySelector("section h2 .w")!.textContent).toBe("Other market");
    expect(root.querySelector(".k-quote")!.textContent).toContain("YES 41¢ / 20¢");
    expect(root.textContent).toContain("No cash on this market's exchange: move some");
    expect(box(root, "Limit ¢").value).toBe("20");
    button(root, "Other market").click();
    await settle();
    button(root, "Miami at Cleveland Winner?: Miami").click();
    await settle();
    expect(root.querySelector(".k-name")!.textContent).toBe("Miami");
    const lines = drawn[drawn.length - 1].data.length;
    while (later.length) later.shift()!();
    await settle();
    expect(root.querySelector(".k-name")!.textContent).toBe("Miami");
    expect(drawn[drawn.length - 1].data.length).toBe(lines);
    expect(root.querySelector(".k-book tbody tr")!.textContent).toBe("41¢10057¢200");
    root.remove();
  });

  it("another market picked empties the limit and the stop's prices; count and slippage stay", async () => {
    const later: (() => void)[] = [];
    const other = { ...MARKET, ticker: "KXOTHER", name: "Other market", outcome: "Other", event_ticker: "KXOEV", yes_bid: 70, yes_ask: 72 };
    let fail = false;
    const { root } = await opened({
      "/api/kalshi/search": { markets: [{ ticker: T, name: MARKET.name }, { ticker: "KXOTHER", name: "Other market" }] },
      "/api/kalshi/market": (p: string) => (!p.includes("KXOTHER") ? MARKET : fail ? { error: "Kalshi did not answer" } : new Promise((r) => later.push(() => r(other)))),
    });
    button(root, MARKET.name).click();
    await settle();
    const set = (l: string, v: string) => {
      box(root, l).value = v;
      box(root, l).dispatchEvent(new Event("input"));
    };
    set("Count", "7");
    set("Limit ¢", "40");
    set("Slippage ¢", "2");
    set("Stop ¢", "30");
    button(root, "AT MY PRICE").click();
    set("Sell no lower than ¢", "25");
    const cost = root.querySelector(".k-cost") as HTMLElement;
    expect(cost.textContent).toContain("$2.94");
    button(root, "Other market").click();
    await settle();
    expect(["Limit ¢", "Stop ¢", "Sell no lower than ¢"].map((l) => box(root, l).value)).toEqual(["", "", ""]);
    expect(cost.textContent).toBe("");
    expect(button(root, "AT MARKET").getAttribute("aria-pressed")).toBe("true");
    expect([box(root, "Count").value, box(root, "Slippage ¢").value]).toEqual(["7", "2"]);
    later.shift()!();
    await settle();
    expect(box(root, "Limit ¢").value).toBe("72");
    expect(cost.textContent).toBe("Cost up to $5.18 · most you can lose $5.18 · pays $7.00 if YES · before fees");
    button(root, MARKET.name).click();
    await settle();
    set("Limit ¢", "40");
    fail = true;
    button(root, "Other market").click();
    await settle();
    expect(box(root, "Limit ¢").value).toBe("");
    expect(cost.textContent).toBe("");
    root.remove();
  });

  it("a failed event read holds nothing: the ticket shows with the market's whole name, and the event's title when it reads", async () => {
    let fail = true;
    const { root, pick } = await opened({
      "/api/kalshi/event": () => (fail ? { error: "Kalshi answered 404" } : { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" }),
    });
    await pick();
    expect(root.querySelector(".k-name")!.textContent).toBe("Miami at Cleveland Winner?: Miami");
    expect(root.querySelector(".k-sub")).toBeNull();
    for (const s of [".k-px", ".k-quote", ".k-book tbody tr", ".k-big button"]) expect(root.querySelector(s)).not.toBeNull();
    expect(root.querySelector(".k-cost")!.textContent).not.toBe("");
    fail = false;
    await pick();
    expect(root.querySelector(".k-name")!.textContent).toBe("Miami");
    expect(root.querySelector(".k-sub")!.textContent).toBe("Miami at Cleveland");
    root.remove();
  });

  it("the close time has its year when not this year's, none is left out, and the same words are not shown twice", async () => {
    const now = Date.parse("2026-11-29T14:00:00Z");
    expect(nyClose("2026-11-30T03:00:00Z", now)).toBe("Sun 10:00 pm");
    expect(nyClose("2026-12-20T03:00:00Z", now)).toBe("Dec 19, 10:00 pm");
    expect(nyClose("2027-11-30T03:00:00Z", now)).toBe("Nov 29, 2027, 10:00 pm");
    expect(nyClose(null, now)).toBe("");
    expect(nyClose("", now)).toBe("");
    const { root, pick } = await opened({
      "/api/kalshi/market": { ...MARKET, close_time: "", outcome: "Miami at Cleveland" },
    });
    await pick();
    expect(root.querySelector(".k-kind")!.textContent).toBe("PREDICTION");
    expect([...root.querySelector(".k-inst")!.children].map((c) => c.textContent)).toEqual(["Miami at Cleveland", T]);
    root.remove();
  });

  it("a live quote with no last trade keeps the market's last trade; LIVE draws the feed's prices", async () => {
    const { root, pick } = await opened({
      "/api/kalshi/prices": () => ({ site_in_use: "demo", quotes: { [T]: { yes_bid: 44, yes_ask: 46, last: null, at: new Date().toISOString(), live: true, fresh: true } }, index: {}, read_at: new Date().toISOString() }),
    });
    await pick();
    await settle();
    expect(root.querySelector(".k-px")!.textContent).toBe("42¢ yes · last trade");
    expect(root.querySelector(".k-quote")!.textContent).toContain("YES 44¢ / 46¢");
    button(root, "LIVE").click();
    await settle();
    expect(drawn[drawn.length - 1].data.map((p) => p.value).slice(0, 3)).toEqual([46, 40, 42]);
    expect(root.querySelector(".k-chg")!.textContent).toBe("▼ 4¢ past 30 minutes");
    root.remove();
  });

  it("the ranges offered are those the market has lived through; LIVE takes one point a second", () => {
    expect(rangesFor(NOW - 3600, NOW)).toEqual(["live", "15m", "1h"]);
    expect(rangesFor(NOW - 5 * 3600, NOW)).toEqual(["live", "15m", "1h", "4h", "1d"]);
    expect(rangesFor(NOW - 2 * 86400, NOW)).toEqual(["live", "15m", "1h", "4h", "1d", "1w"]);
    expect(rangesFor(null, NOW)).toEqual(["live", "15m", "1h", "4h", "1d", "1w", "1m"]);
    const buf: Candle[] = [];
    livePush(buf, 1000_000, 40);
    livePush(buf, 1000_500, 42);
    livePush(buf, 999_000, 10);
    livePush(buf, 1002_000, 41);
    expect(buf.map((c) => [c.t, c.close, c.high])).toEqual([
      [1000, 42, 42],
      [1002, 41, 42],
    ]);
  });
});

describe("Kalshi perp view", () => {
  const PERP = { ticker: "KXETHPERP", title: "Ethereum", open: true, price: 1655.7, bid: 1655.2, ask: 1656.1, leverage: 4.9, funding: { rate: 0.0022503, next: "2026-11-29T21:00:00Z" }, volume_24h_usd: 1852144.86, open_interest: 48120, open_interest_usd: 7967230.84, next_open: null, next_close: null };
  const PERPS = {
    site: "demo",
    enabled: true,
    markets: [PERP],
    markets_total: 1,
    markets_src: "m",
    balances: null,
    positions: [{ ticker: "KXETHPERP", subaccount: 1, kind: "isolated", position: 0.05, entry: 1620, mark: 1655.7, unrealized: 1.785, margin_used: 16.5, leverage: 4.9, liquidation: 1338.4 }],
    positions_src: "p",
    read_at: "2026-11-29T14:00:00Z",
  };
  const PH = [
    { t: NOW_M - 1980, open: 1700, high: 1710, low: 1690, close: 1700 },
    { t: NOW_M - 960, open: 1700, high: 1700, low: 1650, close: 1660 },
  ];

  async function perpOpened(market: unknown) {
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/perps/market": { ...(market as object), site: "demo", src: "pm" },
      "/api/kalshi/perps/history": { ticker: "KXETHPERP", site: "demo", candles: PH, src: "ph" },
      "/api/kalshi/perps/prices": { site: "demo", markets: [PERP], read_at: "2026-11-29T14:00:05Z" },
      "/api/kalshi/perps": PERPS,
      "/api/kalshi": { ...VIEW, positions: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    button(root, "PERPS").click();
    await settle();
    button(root, "Ethereum Perpetual").click();
    await settle();
    return { root, calls, view: root.querySelector(".k-perp") as HTMLElement };
  }

  it("a perp picked shows its kind, multiplier, price and change, chart, the short list and the position, with no order button", async () => {
    const { root, calls, view } = await perpOpened(PERP);
    expect(view.hidden).toBe(false);
    expect(view.querySelector(".k-kind")!.textContent).toBe("PERP");
    expect(view.querySelector(".k-name")!.textContent).toBe("Ethereum Perpetual4.9x");
    expect(view.querySelector(".k-px")!.textContent).toBe("$1,655.70");
    expect(view.querySelector(".k-chg")!.textContent).toMatch(/^▼ 2\.61% since /);
    expect(view.querySelector(".k-chg .down")).not.toBeNull();
    expect(drawn[drawn.length - 1].data.map((p) => p.value)).toEqual([1700, 1660]);
    const list = view.querySelector(".k-list")!.textContent;
    for (const s of ["Multiplier up to 4.9x", "Hours around the clock", "24h volume $1.85M", "Funding +0.2250%", "Open interest 48,120 ($7.97M)", "Bid / ask $1,655.20 / $1,656.10"]) expect(list).toContain(s);
    expect(view.querySelector(".k-pos")!.textContent).toBe("Long 0.05 · 4.9x multiplier · entry $1,620.00 · ▲ $1.785 (10.8%) · liquidates at $1,338.40");
    expect(view.textContent).toContain("Orders for perps are not built yet.");
    const words = [...view.querySelectorAll("button")].filter((b) => !b.hasAttribute("data-src")).map((b) => b.textContent);
    expect(words).toEqual(["LIVE", "15M", "1H", "4H", "1D", "1W", "1M", "1 min", "5 min", "15 min", "30 min", "1 hr", "4 hr", "LINE", "CANDLES", ...K_INDS.map(([, w]) => w.replace(/ \(.*\)$/, "")), "?", "Order Book", "Recent Trades", "Positions (1)", "Margin & Balances", "Funding History", "Contract Specs", "?"]);
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    root.remove();
  });

  it("the panel's title names what the open tab shows: the perp picked, PERPS, or the prediction market", async () => {
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/search": { markets: [{ ticker: T, name: MARKET.name, yes_bid: 41, yes_ask: 43 }] },
      "/api/kalshi/market": MARKET,
      "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" },
      "/api/kalshi/history": history,
      "/api/kalshi/book": BOOK,
      "/api/kalshi/perps/market": { ...PERP, site: "demo", src: "pm" },
      "/api/kalshi/perps/history": { ticker: "KXETHPERP", site: "demo", candles: PH, src: "ph" },
      "/api/kalshi/perps/prices": { site: "demo", markets: [PERP], read_at: "2026-11-29T14:00:05Z" },
      "/api/kalshi/perps": PERPS,
      "/api/kalshi": { ...VIEW, positions: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    const title = () => [...root.querySelectorAll("h2")].find((x) => x.textContent!.startsWith("Ticket · "))!.textContent;
    expect(title()).toBe("Ticket · pick a market");
    const q = box(root, "Find a market by words or ticker");
    q.value = "miami";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    button(root, MARKET.name).click();
    await settle();
    expect(title()).toBe(`Ticket · ${MARKET.name}`);
    button(root, "PERPS").click();
    await settle();
    expect(title()).toBe("Ticket · PERPS");
    button(root, "Ethereum Perpetual").click();
    await settle();
    expect(title()).toBe("Ticket · Ethereum Perpetual");
    button(root, "PREDICTIONS").click();
    expect(title()).toBe(`Ticket · ${MARKET.name}`);
    button(root, "PERPS").click();
    await settle();
    expect(title()).toBe("Ticket · Ethereum Perpetual");
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    root.remove();
  });

  it("a closed perp says so beside the change, with when it opens", async () => {
    const { root, view } = await perpOpened({ ...PERP, open: false, next_open: "2026-11-29T23:00:00Z" });
    expect(view.querySelector(".k-pill")!.textContent).toBe("Closed until Sun 6:00 pm ET");
    expect(view.querySelector(".k-list")!.textContent).toContain("Hours closed until Sun 6:00 pm ET");
    root.remove();
  });
});

const { readFileSync, readdirSync } = await import(/* @vite-ignore */ "node:" + "fs");
const here = (globalThis as any).process.cwd() as string;
const CSS = readFileSync(`${here}/src/style.css`, "utf8") as string;
const laidOut = [...CSS.matchAll(/\.([\w-]+)\s*\{[^}]*display:\s*(grid|flex|inline-flex)/g)].map((m) => m[1]);

function realTables(root: HTMLElement) {
  const tables = [...root.querySelectorAll("table")];
  for (const t of tables) {
    for (const c of t.classList) expect(laidOut, `table.${c}`).not.toContain(c);
    expect(t.parentElement!.classList.contains("k-tw")).toBe(true);
    const width = (tr: Element) => [...tr.children].reduce((n, c) => n + Number(c.getAttribute("colspan") ?? 1), 0);
    const head = t.querySelector("thead tr");
    if (!head) continue;
    for (const tr of t.querySelectorAll("tbody tr")) expect(width(tr)).toBe(width(head));
  }
  return tables.length;
}

describe("Kalshi tables", () => {
  it("every table on every Kalshi view is a real table: each header over its own column, scrolled in its own box", async () => {
    expect(laidOut).toContain("grid");
    expect(CSS).toMatch(/\.k-tw \{[^}]*overflow-x: auto/);
    const view = {
      ...VIEW,
      orders: [{ order_id: "o1", ticker: T, words: "BUY YES 1 @ 1¢", left: 1 }],
    };
    const PERPS = {
      site: "demo",
      enabled: true,
      markets: [{ ticker: "KXBTCPERP", title: "Bitcoin", open: true, price: 1.2345, bid: 1.23, ask: 1.24, leverage: 10 }],
      markets_total: 1,
      balances: { settled_funds: 100, subaccounts: [{ subaccount: 64, kind: "isolated", equity: 120.5, available: 80, initial_margin: 30, maintenance_margin: 15, position_value: 300, resting_orders_margin: 0 }] },
      positions: [{ ticker: "KXBTCPERP", subaccount: 64, kind: "isolated", position: -3, entry: 1.3, mark: 1.235, unrealized: 0.195, liquidation: 1.9 }],
      read_at: "2026-11-29T14:00:00Z",
    };
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/search": { markets: [{ ticker: T, name: MARKET.name, yes_bid: 41, yes_ask: 43 }] },
      "/api/kalshi/market": MARKET,
      "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" },
      "/api/kalshi/history": history,
      "/api/kalshi/book": BOOK,
      "/api/kalshi/money": { rows: [{ kind: "deposit", amount_cents: 1000, fee_cents: 0, type: "ach", status: "done", created: 1764400000 }], src: "m" },
      "/api/kalshi/perps/prices": { site: "demo", markets: PERPS.markets, read_at: PERPS.read_at },
      "/api/kalshi/perps": PERPS,
      "/api/kalshi": view,
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    const q = box(root, "Find a market by words or ticker");
    q.value = "miami";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    button(root, MARKET.name).click();
    await settle();
    button(root, "History").click();
    await settle();
    expect(realTables(root)).toBe(5);
    button(root, "PERPS").click();
    await settle();
    expect(realTables(root)).toBe(8);
    root.remove();
  });

  it("no page of the terminal puts a grid or flex class on a table", () => {
    const files = (dir: string): string[] =>
      (readdirSync(dir, { withFileTypes: true }) as any[]).flatMap((e) => (e.isDirectory() ? files(`${dir}/${e.name}`) : e.name.endsWith(".ts") ? [`${dir}/${e.name}`] : []));
    for (const f of files(`${here}/src`)) {
      const src = readFileSync(f, "utf8") as string;
      for (const m of src.matchAll(/h\(\s*"table",\s*\{\s*class:\s*"([^"]*)"/g)) for (const c of m[1].split(/\s+/)) expect(laidOut, `${f}: table.${c}`).not.toContain(c);
    }
  });
});

describe("Kalshi ticket: what is said and what can be tapped", () => {
  it("beside the Stop field, in view and not behind the ?: a watched stop works only while the terminal is running", async () => {
    const { root, pick } = await opened({});
    await pick();
    const stopBox = box(root, "Stop ¢");
    const line = stopBox.closest(".k-fields")?.querySelector(".k-stop-note") as HTMLElement;
    expect(line.textContent).toBe("A watched stop works only while the terminal is running.");
    expect(line.hidden).toBe(false);
    expect(line.previousElementSibling).toBe(stopBox.closest("label"));
    button(root, "SELL").click();
    expect(line.hidden).toBe(true);
    expect((stopBox.closest("label") as HTMLElement).hidden).toBe(true);
    button(root, "BUY").click();
    expect(line.hidden).toBe(false);
    root.remove();
  });

  it("a side with no ask cannot be tapped: the side and the limit stay as they were", async () => {
    const { root, pick } = await opened({ "/api/kalshi/market": { ...MARKET, yes_bid: null } });
    await pick();
    const limit = box(root, "Limit ¢");
    limit.value = "40";
    const no = button(root, "BUY NO —");
    expect(no.disabled).toBe(true);
    no.click();
    expect(button(root, "YES").getAttribute("aria-pressed")).toBe("true");
    expect(limit.value).toBe("40");
    const yes = button(root, "BUY YES 43¢");
    expect(yes.disabled).toBe(false);
    yes.click();
    expect(limit.value).toBe("43");
    root.remove();
  });

  it("a drawing that fails never ends the two-second prices", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    let n = 0;
    const calls = answer({
      "/api/kalshi/prices": () => ({ site_in_use: "demo", quotes: { [T]: { yes_bid: 40 + (n % 5), yes_ask: 46, last: 45, at: new Date(Date.UTC(2026, 10, 29, 14, 0, n++)).toISOString(), live: true, fresh: true } }, index: {}, read_at: new Date().toISOString() }),
      "/api/kalshi/search": { markets: [{ ticker: T, name: MARKET.name, yes_bid: 41, yes_ask: 43 }] },
      "/api/kalshi/market": MARKET,
      "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" },
      "/api/kalshi/history": history,
      "/api/kalshi/book": BOOK,
      "/api/kalshi": VIEW,
    });
    const step = (ms: number) => vi.advanceTimersByTimeAsync(ms);
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    const q = box(root, "Find a market by words or ticker");
    q.value = "miami";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await step(0);
    button(root, MARKET.name).click();
    await step(2000);
    button(root, "LIVE").click();
    await step(2000);
    expect(drawn[drawn.length - 1].data.length).toBeGreaterThan(0);
    chartFails.on = true;
    const reads = () => calls.filter((c) => c.path.startsWith("/api/kalshi/prices")).length;
    const before = reads();
    for (let i = 0; i < 3; i++) await step(2000);
    expect(reads()).toBeGreaterThanOrEqual(before + 3);
    const last = 40 + ((n - 1) % 5);
    expect(root.querySelector(".k-quote")!.textContent).toContain(`YES ${last}¢ / 46¢`);
    expect([...root.querySelectorAll(".k-big button")].map((b) => b.textContent)).toEqual(["BUY YES 46¢", `BUY NO ${100 - last}¢`]);
    const said = [...root.querySelectorAll(".note")].filter((e) => e.textContent === "Part of this page stopped drawing; the prices go on. It is drawn again at the next pick, range or Refresh.");
    expect(said.length).toBe(1);
    chartFails.on = false;
    button(root, MARKET.name).click();
    await step(0);
    expect(root.textContent).not.toContain("Part of this page stopped drawing");
    root.remove();
  });

  it("the change says since when, when Kalshi's first candle ends well inside the range", () => {
    const now = Date.UTC(2026, 10, 29, 19, 0, 0) / 1000;
    const c = (t: number): Candle => ({ t, open: 1, high: 1, low: 1, close: 1 });
    expect(changeWords("1d", [c(now - 86400 + 600)], now)).toBe("past day");
    expect(changeWords("1d", [], now)).toBe("past day");
    expect(changeWords("live", [c(now - 10)], now)).toBe("since Nov 29, 1:59 pm");
    expect(changeWords("live", [c(now - 1800)], now)).toBe("past 30 minutes");
    expect(changeWords("live", [], now)).toBe("past 30 minutes");
    expect(changeWords("1d", [c(now - 3000)], now)).toBe("since Nov 29, 1:10 pm");
    expect(changeWords("1w", [c(now - 2 * 86400)], now)).toBe("since Nov 27, 2:00 pm");
  });

  it("the book says when it was read; its cells, the average paid and the cost line name their source", async () => {
    const { root, pick } = await opened({ "/api/kalshi/book": { ...BOOK, src: "Kalshi Demo site, GET /markets/x/orderbook", read_at: "2026-11-29T19:00:05Z" } });
    await pick();
    expect(root.querySelector('[data-k="book-at"]')!.textContent).toMatch(/^book as of \d+:\d\d:\d\d/);
    const cell = root.querySelector(".k-book tbody td button.sourced") as HTMLElement;
    expect(cell.dataset.src).toBe("Kalshi Demo site, GET /markets/x/orderbook");
    const avg = [...root.querySelectorAll(".k-pos button.sourced")].find((b) => b.textContent === "38¢") as HTMLElement;
    expect(avg.dataset.src).toBe(VIEW.positions_src);
    expect((root.querySelector(".k-cost button.sourced") as HTMLElement).dataset.src).toContain("worked out on this page");
    root.remove();
  });

  it("a market read for another site than the page shows is not drawn", async () => {
    const { root, pick } = await opened({ "/api/kalshi/market": { ...MARKET, site: "live" } });
    await pick();
    expect(root.querySelector(".k-quote")!.textContent).toBe("Read for another site than this page shows: Refresh.");
    expect(root.querySelector(".k-big button")).toBeNull();
    expect(box(root, "Limit ¢").value).toBe("");
    root.remove();
  });
});

describe("Kalshi candle sizes", () => {
  const et = (day: string, hm: string) => Date.parse(`2026-${day}T${hm}:00-05:00`) / 1000;
  const at = (iso: string) => Date.parse(iso) / 1000;
  const k = (t: number, open: number, high: number, low: number, close: number): Candle => ({ t, open, high, low, close });
  const rows = (cs: Candle[]) => cs.map((c) => [c.t, c.open, c.high, c.low, c.close]);
  const m = (hm: string) => et("11-25", hm);
  const MIN = [k(m("10:01"), 10, 12, 9, 11), k(m("10:02"), 11, 15, 11, 14), k(m("10:05"), 14, 14, 8, 9), k(m("10:06"), 9, 10, 9, 10), k(m("10:31"), 20, 22, 19, 21), k(m("11:00"), 21, 21, 18, 18), k(m("14:01"), 30, 31, 29, 30)];
  const HOUR = [k(et("11-25", "01:00"), 50, 52, 49, 51), k(et("11-25", "03:00"), 51, 55, 50, 54), k(et("11-25", "05:00"), 54, 54, 47, 48), k(et("11-26", "00:00"), 48, 49, 45, 46), k(et("11-26", "09:00"), 46, 60, 46, 58), k(et("11-30", "02:00"), 58, 58, 40, 41)];
  const DAY = [k(et("11-20", "00:00"), 60, 62, 59, 61), k(et("11-21", "00:00"), 61, 65, 60, 64), k(et("11-23", "00:00"), 64, 64, 55, 56), k(et("11-24", "00:00"), 56, 57, 50, 52), k(et("11-26", "00:00"), 52, 70, 52, 69)];

  it("each size of each range, from Kalshi's one-minute, hourly and daily candles worked by hand", () => {
    expect(rows(bigCandles(MIN, "1m"))).toEqual(rows(MIN));
    expect(rows(bigCandles(MIN, "5m"))).toEqual([[m("10:05"), 10, 15, 8, 9], [m("10:10"), 9, 10, 9, 10], [m("10:35"), 20, 22, 19, 21], [m("11:00"), 21, 21, 18, 18], [m("14:05"), 30, 31, 29, 30]]);
    expect(rows(bigCandles(MIN, "15m"))).toEqual([[m("10:15"), 10, 15, 8, 10], [m("10:45"), 20, 22, 19, 21], [m("11:00"), 21, 21, 18, 18], [m("14:15"), 30, 31, 29, 30]]);
    expect(rows(bigCandles(MIN, "30m"))).toEqual([[m("10:30"), 10, 15, 8, 10], [m("11:00"), 20, 22, 18, 18], [m("14:30"), 30, 31, 29, 30]]);
    expect(rows(bigCandles(MIN, "1h"))).toEqual([[m("11:00"), 10, 22, 8, 18], [m("15:00"), 30, 31, 29, 30]]);
    expect(rows(bigCandles(MIN, "4h"))).toEqual([[m("12:00"), 10, 22, 8, 18], [m("16:00"), 30, 31, 29, 30]]);
    expect(rows(bigCandles(HOUR, "1h"))).toEqual(rows(HOUR));
    expect(rows(bigCandles(HOUR, "4h"))).toEqual([[et("11-25", "04:00"), 50, 55, 49, 54], [et("11-25", "08:00"), 54, 54, 47, 48], [et("11-26", "00:00"), 48, 49, 45, 46], [et("11-26", "12:00"), 46, 60, 46, 58], [et("11-30", "04:00"), 58, 58, 40, 41]]);
    expect(rows(bigCandles(HOUR, "1d"))).toEqual([[et("11-26", "00:00"), 50, 55, 45, 46], [et("11-27", "00:00"), 46, 60, 46, 58], [et("12-01", "00:00"), 58, 58, 40, 41]]);
    expect(rows(bigCandles(DAY, "1d"))).toEqual(rows(DAY));
    expect(rows(bigCandles(DAY, "1w"))).toEqual([[et("11-23", "00:00"), 60, 65, 55, 56], [et("11-30", "00:00"), 56, 70, 50, 69]]);
    const utc = DAY.map((c) => ({ ...c, t: c.t - 5 * 3600 }));
    expect(rows(bigCandles(utc, "1d"))).toEqual(rows(DAY));
    expect(rows(bigCandles(utc, "1w"))).toEqual(rows(bigCandles(DAY, "1w")));
    for (const [r, src] of [["4h", MIN], ["1d", MIN], ["1w", HOUR], ["1m", DAY]] as const)
      for (const s of SIZES[r]) {
        const t = bigCandles(src, s).map((c) => c.t);
        for (let i = 1; i < t.length; i++) expect(t[i]).toBeGreaterThan(t[i - 1]);
      }
  });

  it("4-hour and day candles across the two clock changes", () => {
    const nov = [k(at("2026-11-01T05:00:00Z"), 1, 2, 1, 2), k(at("2026-11-01T06:00:00Z"), 2, 3, 2, 3), k(at("2026-11-01T07:00:00Z"), 3, 3, 1, 1), k(at("2026-11-01T09:00:00Z"), 1, 4, 1, 4), k(at("2026-11-01T10:00:00Z"), 4, 5, 4, 5)];
    expect(rows(bigCandles(nov, "4h"))).toEqual([[at("2026-11-01T09:00:00Z"), 1, 4, 1, 4], [at("2026-11-01T13:00:00Z"), 4, 5, 4, 5]]);
    expect(rows(bigCandles(nov, "1d"))).toEqual([[at("2026-11-02T05:00:00Z"), 1, 5, 1, 5]]);
    expect(periodEnd(at("2026-11-01T04:00:01Z"), "4h") - at("2026-11-01T04:00:00Z")).toBe(5 * 3600);
    expect(periodEnd(at("2026-11-01T04:00:01Z"), "1d") - at("2026-11-01T04:00:00Z")).toBe(25 * 3600);
    const mar = [k(at("2026-03-08T06:00:00Z"), 1, 2, 1, 2), k(at("2026-03-08T07:00:00Z"), 2, 6, 2, 6), k(at("2026-03-08T08:00:00Z"), 6, 6, 3, 3), k(at("2026-03-08T09:00:00Z"), 3, 3, 2, 2)];
    expect(rows(bigCandles(mar, "4h"))).toEqual([[at("2026-03-08T08:00:00Z"), 1, 6, 1, 3], [at("2026-03-08T12:00:00Z"), 3, 3, 2, 2]]);
    expect(rows(bigCandles(mar, "1d"))).toEqual([[at("2026-03-09T04:00:00Z"), 1, 6, 1, 2]]);
    expect(periodEnd(at("2026-03-08T05:00:01Z"), "4h") - at("2026-03-08T05:00:00Z")).toBe(3 * 3600);
    expect(periodEnd(at("2026-03-08T05:00:01Z"), "1d") - at("2026-03-08T05:00:00Z")).toBe(23 * 3600);
  });

  it("one candle only, and none", () => {
    const one = [k(m("10:02"), 11, 15, 11, 14)];
    for (const s of ["1m", "5m", "15m", "30m", "1h", "4h", "1d", "1w"] as Size[]) {
      const b = bigCandles(one, s);
      expect(b).toHaveLength(1);
      expect([b[0].open, b[0].high, b[0].low, b[0].close]).toEqual([11, 15, 11, 14]);
      expect(b[0].t).toBe(periodEnd(m("10:02"), s));
      expect(bigCandles([], s)).toEqual([]);
      expect(foldLive([], s, m("10:03"), 12)).toBeNull();
    }
  });

  it("the live feed moves the forming candle and starts the next; one older than the chart's last is left", () => {
    const bars = chartBars(MIN, "15m", []);
    expect(foldLive(bars, "15m", m("14:07") + 30, 33)).toEqual({ t: m("14:15"), open: 30, high: 33, low: 29, close: 33, page: true });
    expect(foldLive(bars, "15m", m("14:16") + 5, 28)).toEqual({ t: m("14:30"), open: 28, high: 28, low: 28, close: 28, page: true });
    expect(bars.slice(0, 3).some((b) => b.page)).toBe(false);
    expect(foldLive(bars, "15m", m("14:10"), 99)).toBeNull();
    expect(bars).toHaveLength(5);
    const live = [k(m("13:00"), 1, 1, 1, 1), k(m("14:03"), 32, 32, 32, 32), k(m("14:20"), 27, 27, 27, 27)];
    expect(rows(chartBars(MIN, "1h", live)).slice(-1)).toEqual([[m("15:00"), 30, 32, 27, 27]]);
    expect(rows(chartBars(MIN, "1m", live)).slice(-3)).toEqual([[m("14:01"), 30, 31, 29, 30], [m("14:03"), 32, 32, 32, 32], [m("14:20"), 27, 27, 27, 27]]);
    expect(MIN[MIN.length - 1].close).toBe(30);
  });

  it("each range offers its sizes and starts on its own; the one picked is kept per range on this device, and a refusing store changes nothing", () => {
    expect(SIZES).toEqual({ live: [], "15m": ["1m", "5m"], "1h": ["1m", "5m", "15m"], "4h": ["1m", "5m", "15m", "30m"], "1d": ["1m", "5m", "15m", "30m", "1h", "4h"], "1w": ["1h", "4h", "1d"], "1m": ["1d", "1w"] });
    localStorage.clear();
    expect((["live", "15m", "1h", "4h", "1d", "1w", "1m"] as const).map(keptSize)).toEqual([null, "1m", "5m", "5m", "15m", "1h", "1d"]);
    keepSize("1d", "1h");
    expect(localStorage.getItem("kalshi.size.1d")).toBe("1h");
    expect(keptSize("1d")).toBe("1h");
    expect(keptSize("4h")).toBe("5m");
    forgetSizes();
    expect(keptSize("1d")).toBe("1h");
    localStorage.setItem("kalshi.size.1w", "1m");
    expect(keptSize("1w")).toBe("1h");
    const set = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("refused");
    });
    const get = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("refused");
    });
    expect(() => keepSize("4h", "30m")).not.toThrow();
    expect(keptSize("4h")).toBe("30m");
    forgetSizes();
    expect(keptSize("4h")).toBe("5m");
    set.mockRestore();
    get.mockRestore();
  });

  it("the stand-in's history (600 one-minute candles for every range) shows at every size", () => {
    const now = Math.floor(Date.UTC(2026, 10, 29, 19, 7) / 1000 / 60) * 60;
    const fake = Array.from({ length: 600 }, (_, j) => {
      const i = 599 - j;
      const c = 42 + 12 * Math.sin(i / 40);
      return k(now - i * 60, Math.round(c - 1), Math.round(c + 2), Math.round(c - 2), Math.round(c));
    });
    const counts: Record<string, number> = {};
    for (const r of ["4h", "1d", "1w", "1m"] as const)
      for (const s of SIZES[r]) {
        const b = chartBars(fake, s, []);
        expect(b.length).toBeGreaterThan(0);
        counts[`${r} ${s}`] = b.length;
      }
    expect(counts["1d 1m"]).toBe(600);
    expect(counts["1d 15m"]).toBe(Math.ceil(600 / 15) + (now % 900 ? 1 : 0));
    expect(counts["1m 1w"]).toBe(1);
  });

  async function sized(candles: Candle[], by: Record<string, Handler> = {}) {
    localStorage.clear();
    const o = await opened({ "/api/kalshi/history": (p: string) => ({ ...history(p), candles }), ...by });
    await o.pick();
    return o;
  }
  const sizeButtons = (root: HTMLElement) => [...root.querySelectorAll(".k-tf .k-sz button")] as HTMLButtonElement[];

  it("1D starts on 15 min; LINE and CANDLES follow the size; a pick reads nothing and sets no timer; the change is the same at every size", async () => {
    const { root, calls } = await sized(MIN);
    expect(sizeButtons(root).map((b) => [b.textContent, b.getAttribute("aria-pressed")])).toEqual([["1 min", "false"], ["5 min", "false"], ["15 min", "true"], ["30 min", "false"], ["1 hr", "false"], ["4 hr", "false"]]);
    expect(drawn[drawn.length - 1].kind).toBe("line");
    expect(drawn[drawn.length - 1].data.map((p) => [p.time, p.value])).toEqual([[m("10:15"), 10], [m("10:45"), 21], [m("11:00"), 18], [m("14:15"), 30]]);
    const chg = root.querySelector(".k-chg")!.textContent;
    expect(chg).toMatch(/^▲ 31¢ /);
    expect(change(MIN, 42)).toBe(31);
    const set: string[] = [];
    const real = { t: globalThis.setTimeout, i: globalThis.setInterval };
    const pageOnly = (s = "") => {
      const caller = s.split("\n").slice(1).find((l) => !/\/tests\/|tinyspy|vitest/.test(l)) ?? "";
      return caller.includes("/src/") ? caller : "";
    };
    const timers = vi.spyOn(globalThis, "setTimeout").mockImplementation(((f: any, ms?: number) => (set.push(pageOnly(new Error().stack)), real.t(f, ms))) as any);
    const intervals = vi.spyOn(globalThis, "setInterval").mockImplementation(((f: any, ms?: number) => (set.push(pageOnly(new Error().stack)), real.i(f, ms))) as any);
    for (const w of ["1 min", "5 min", "30 min", "1 hr", "4 hr", "15 min"]) {
      const n = calls.length;
      set.length = 0;
      button(root, w).click();
      expect(calls.length).toBe(n);
      expect(set.filter((s) => s)).toEqual([]);
      expect(root.querySelector(".k-chg")!.textContent).toBe(chg);
      expect(button(root, w).getAttribute("aria-pressed")).toBe("true");
    }
    set.length = 0;
    button(root, "Miami at Cleveland Winner?: Miami").click();
    await settle();
    expect(set.filter((s) => s.includes("kalshi.ts")).length).toBeGreaterThan(0);
    timers.mockRestore();
    intervals.mockRestore();
    button(root, "1 hr").click();
    expect(drawn[drawn.length - 1].data.map((p) => [p.time, p.value])).toEqual([[m("11:00"), 18], [m("15:00"), 30]]);
    button(root, "CANDLES").click();
    expect(drawn[drawn.length - 1].kind).toBe("candles");
    expect(drawn[drawn.length - 1].data).toEqual([
      { time: m("11:00"), open: 10, high: 22, low: 8, close: 18 },
      { time: m("15:00"), open: 30, high: 31, low: 29, close: 30 },
    ]);
    expect(root.querySelector(".k-chg")!.textContent).toBe(chg);
    await settle();
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/history"))).toHaveLength(0);
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/pick"))).toHaveLength(2);
    expect(localStorage.getItem("kalshi.size.1d")).toBe("1h");
    button(root, "1W").click();
    await settle();
    expect(sizeButtons(root).map((b) => b.textContent)).toEqual(["1 hr", "4 hr", "1 day"]);
    expect(button(root, "1 hr").getAttribute("aria-pressed")).toBe("true");
    button(root, "1D").click();
    await settle();
    expect(button(root, "1 hr").getAttribute("aria-pressed")).toBe("true");
    expect(sizeButtons(root)).toHaveLength(6);
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/history"))).toHaveLength(2);
    button(root, "LIVE").click();
    await settle();
    expect(sizeButtons(root)).toHaveLength(0);
    root.remove();
  });

  it("no candles: the one line where the chart would be, and the sizes are off", async () => {
    const { root } = await sized([]);
    expect(root.querySelector(".k-chart")!.textContent).toBe("Kalshi has no price for this market in this range.");
    expect(sizeButtons(root)).toHaveLength(6);
    expect(sizeButtons(root).every((b) => b.disabled)).toBe(true);
    root.remove();
  });

  it("a late answer for a range no longer shown is dropped, and a size picked meanwhile draws the range shown", async () => {
    const later: (() => void)[] = [];
    const { root, calls } = await sized(MIN, {
      "/api/kalshi/history": (p: string) => (p.includes("range=1w") ? new Promise((r) => later.push(() => r({ ...history(p), candles: HOUR }))) : { ...history(p), candles: MIN }),
    });
    button(root, "1W").click();
    await settle();
    expect(sizeButtons(root).every((b) => b.disabled)).toBe(true);
    button(root, "1D").click();
    await settle();
    button(root, "30 min").click();
    later.shift()!();
    await settle();
    expect(button(root, "30 min").getAttribute("aria-pressed")).toBe("true");
    expect(drawn[drawn.length - 1].data.map((p) => p.time)).toEqual([m("10:30"), m("11:00"), m("14:30")]);
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/history"))).toHaveLength(2);
    root.remove();
  });

  it("a price from the live feed moves the forming candle, not a new one-minute sliver", async () => {
    const t0 = Date.UTC(2026, 10, 29, 14, 0, 0) / 1000;
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"], now: (t0 + 1) * 1000 });
    localStorage.clear();
    let n = 0;
    const raw = [k(t0 - 120, 40, 41, 39, 40), k(t0 - 60, 40, 42, 40, 41), k(t0, 41, 41, 38, 39)];
    answer({
      "/api/kalshi/prices": () => ({ site_in_use: "demo", quotes: { [T]: { yes_bid: 44, yes_ask: 46, last: 50 + (n % 3), at: new Date((t0 + 1 + 2 * n++) * 1000).toISOString(), live: true, fresh: true } }, index: {}, read_at: new Date().toISOString() }),
      "/api/kalshi/search": { markets: [{ ticker: T, name: MARKET.name, yes_bid: 41, yes_ask: 43 }] },
      "/api/kalshi/market": { ...MARKET, open_ts: t0 - 3 * 86400 },
      "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" },
      "/api/kalshi/history": (p: string) => ({ ...history(p), candles: raw }),
      "/api/kalshi/book": BOOK,
      "/api/kalshi": VIEW,
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    const q = box(root, "Find a market by words or ticker");
    q.value = "miami";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await vi.advanceTimersByTimeAsync(0);
    button(root, MARKET.name).click();
    await vi.advanceTimersByTimeAsync(0);
    button(root, "CANDLES").click();
    const s = drawn[drawn.length - 1];
    expect(s.data[0]).toEqual({ time: t0, open: 40, high: 42, low: 38, close: 39 });
    for (let i = 0; i < 6; i++) await vi.advanceTimersByTimeAsync(2000);
    const times = new Set(s.data.map((p) => p.time));
    expect([...times]).toEqual([t0, t0 + 900]);
    const last = s.data[s.data.length - 1];
    expect(last.time).toBe(t0 + 900);
    expect([last.high, last.low]).toEqual([52, 50]);
    expect(root.querySelector(".k-chg")!.textContent).toMatch(new RegExp(`^▲ ${last.close - 40}¢ `));
    button(root, "1 min").click();
    expect(new Set(drawn[drawn.length - 1].data.map((p) => p.time)).size).toBeGreaterThan(3);
    root.remove();
  });

  it("candles this page built after Kalshi's last are drawn as forming and said so; the next history read brings Kalshi's in their place", async () => {
    const t0 = Date.UTC(2026, 10, 29, 14, 0, 0) / 1000;
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"], now: (t0 + 1) * 1000 });
    localStorage.clear();
    let raw = [k(t0 - 120, 40, 41, 39, 40), k(t0 - 60, 40, 42, 40, 41), k(t0, 41, 41, 38, 39)];
    answer({
      "/api/kalshi/prices": () => ({ site_in_use: "demo", quotes: { [T]: { yes_bid: 44, yes_ask: 46, last: 51, at: new Date().toISOString(), live: true, fresh: true } }, index: {}, read_at: new Date().toISOString() }),
      "/api/kalshi/search": { markets: [{ ticker: T, name: MARKET.name, yes_bid: 41, yes_ask: 43 }] },
      "/api/kalshi/market": { ...MARKET, open_ts: t0 - 3 * 86400 },
      "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" },
      "/api/kalshi/history": (p: string) => ({ ...history(p), candles: raw }),
      "/api/kalshi/book": BOOK,
      "/api/kalshi": VIEW,
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    const q = box(root, "Find a market by words or ticker");
    q.value = "miami";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await vi.advanceTimersByTimeAsync(0);
    button(root, MARKET.name).click();
    await vi.advanceTimersByTimeAsync(0);
    button(root, "CANDLES").click();
    for (let i = 0; i < 3; i++) await vi.advanceTimersByTimeAsync(2000);
    const form = () => root.querySelector(".k-form")!.textContent;
    let s = drawn[drawn.length - 1];
    expect(s.data[0].color).toBeUndefined();
    const last = s.data[s.data.length - 1];
    expect([last.time, last.color]).toEqual([t0 + 900, "#9a9a9a"]);
    expect(form()).toBe("After 9:00 am: forming, from this page's reads.");
    raw = [...raw, k(t0 + 60, 39, 52, 39, 51)];
    button(root, "1D").click();
    await vi.advanceTimersByTimeAsync(0);
    s = drawn[drawn.length - 1];
    expect(s.data.every((p) => p.color === undefined)).toBe(true);
    expect(form()).toBe("");
    root.remove();
  });

  it("the row wraps at phone width", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/\.k-tf \{[^}]*flex-wrap: wrap/);
    expect(css).toMatch(/\.k-tf \.k-sz \{[^}]*flex-wrap: wrap/);
  });
});

describe("Kalshi LIVE", () => {
  const T0 = Date.UTC(2026, 10, 29, 14, 0, 0) / 1000;
  const k = (t: number, c: number): Candle => ({ t, open: c, high: c, low: c, close: c });
  const H4 = [k(T0 - 3600, 30), k(T0 - 1860, 38), k(T0 - 1200, 40), k(T0 - 60, 41)];
  const LIVE_MARKET = { ...MARKET, open_ts: T0 - 3 * 86400 };

  async function onLive(feed: (n: number) => any, by: Record<string, Handler> = {}, serverAhead = 0) {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"], now: T0 * 1000 });
    localStorage.clear();
    let n = 0;
    const calls = answer({
      "/api/kalshi/prices": () => ({ site_in_use: "demo", quotes: { [T]: feed(n++) }, index: {}, read_at: new Date(Date.now() + serverAhead).toISOString() }),
      "/api/kalshi/search": { markets: [{ ticker: T, name: MARKET.name, yes_bid: 41, yes_ask: 43 }] },
      "/api/kalshi/market": LIVE_MARKET,
      "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", site: "demo" },
      "/api/kalshi/history": (p: string) => ({ ...history(p), candles: H4 }),
      "/api/kalshi/book": BOOK,
      ...by,
      "/api/kalshi": VIEW,
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    const q = box(root, "Find a market by words or ticker");
    q.value = "miami";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await flush();
    button(root, MARKET.name).click();
    await flush();
    button(root, "LIVE").click();
    await flush();
    return { root, calls, step: (ms: number) => vi.advanceTimersByTimeAsync(ms) };
  }
  const flush = async () => {
    for (let i = 0; i < 6; i++) await vi.advanceTimersByTimeAsync(0);
  };
  const quiet = () => ({ yes_bid: 44, yes_ask: 46, last: 45, at: new Date(T0 * 1000 - 600_000).toISOString(), live: true, fresh: false });
  const fresh = () => ({ ...quiet(), at: new Date().toISOString(), fresh: true });
  const times = () => [...new Set(drawn[drawn.length - 1].data.map((p) => p.time))] as number[];

  it("prices are pushed over the stream as heard; another site's push and an older quote are dropped; the 2-second ask goes on when the stream ends", async () => {
    const streams: { url: string; on: Record<string, (ev: { data: string }) => void>; s: KStreamLike; closed: boolean }[] = [];
    setKalshiStreamFactory((url) => {
      const e: any = { url, on: {}, closed: false };
      e.s = { addEventListener: (t: string, f: any) => (e.on[t] = f), close: () => (e.closed = true), onerror: null };
      streams.push(e);
      return e.s;
    });
    try {
      const { root, calls, step } = await onLive(quiet);
      await step(2000);
      const n0 = streams.length;
      expect(n0).toBeGreaterThan(0);
      const last = streams[n0 - 1];
      expect(last.url).toContain(`/api/kalshi/stream?tickers=`);
      expect(decodeURIComponent(last.url)).toContain(T);
      await step(2000);
      expect(streams).toHaveLength(n0);
      const push = (site: string, q: any) => streams[streams.length - 1].on.prices({ data: JSON.stringify({ site, quotes: { [T]: q }, index: {}, read_at: new Date().toISOString() }) });
      const quote = () => root.querySelector(".k-quote")!.textContent;
      push("live", { yes_bid: 10, yes_ask: 12, at: new Date().toISOString(), live: true, fresh: true });
      expect(quote()).not.toContain("YES 10¢");
      push("demo", { yes_bid: 50, yes_ask: 52, at: new Date().toISOString(), live: true, fresh: true });
      expect(quote()).toContain("YES 50¢ / 52¢");
      push("demo", { yes_bid: 30, yes_ask: 32, at: new Date(Date.now() - 60_000).toISOString(), live: true, fresh: true });
      expect(quote()).toContain("YES 50¢ / 52¢");
      const asks = () => calls.filter((c) => c.path.startsWith("/api/kalshi/prices")).length;
      const before = asks();
      last.s.onerror!();
      expect(last.closed).toBe(true);
      await step(4000);
      expect(asks()).toBeGreaterThan(before);
      expect(streams).toHaveLength(n0);
      await step(10_000);
      expect(streams).toHaveLength(n0 + 1);
      root.remove();
    } finally {
      setKalshiStreamFactory(null);
    }
  });

  it("a market silent on a connection that is heard adds no point and says no fresh quote with its time", async () => {
    const { root, step } = await onLive(quiet);
    const before = times().length;
    for (let i = 0; i < 5; i++) await step(2000);
    expect(times().length).toBe(before);
    expect(root.querySelector(".k-quote")!.textContent).toContain("no fresh quote · 8:50:00 am");
    expect(root.querySelector(".k-quote")!.textContent).not.toContain("live ");
    root.remove();
  });

  it("each point is placed at the server's time of its read, not this device's", async () => {
    const { root, step } = await onLive(fresh, {}, 3600_000);
    for (let i = 0; i < 3; i++) await step(2000);
    const t = times();
    expect(t[t.length - 1]).toBeGreaterThanOrEqual(T0 + 3600);
    expect(t.filter((x) => x > T0 && x < T0 + 3600)).toHaveLength(0);
    root.remove();
  });

  it("opens on the last half hour of history, and a fresh quote moves the line to now", async () => {
    const { root, calls, step } = await onLive(fresh);
    const s = drawn[drawn.length - 1];
    expect(s.data.slice(0, 3).map((p) => [p.time, p.value])).toEqual([[T0 - 1860, 38], [T0 - 1200, 40], [T0 - 60, 41]]);
    expect(root.querySelector(".k-chg")!.textContent).toBe("▲ 7¢ past 30 minutes");
    const h = calls.filter((c) => c.path.startsWith("/api/kalshi/history"));
    expect(h.map((c) => new URL(c.path, "http://x").searchParams.get("range"))).toEqual(["4h"]);
    for (let i = 0; i < 5; i++) await step(2000);
    const t = times();
    expect(t[t.length - 1]).toBeGreaterThanOrEqual(T0 + 10);
    expect(t.filter((x) => x > T0).length).toBeGreaterThanOrEqual(5);
    expect(s.data[s.data.length - 1].value).toBe(45);
    const r = view.ranges[view.ranges.length - 1];
    expect([r.to, r.to - r.from]).toEqual([t[t.length - 1], 1800]);
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/history"))).toHaveLength(1);
    view.scroll = -40;
    const held = view.ranges.length;
    await step(2000);
    expect(view.ranges.length).toBe(held);
    view.scroll = 0;
    button(root, "LIVE").click();
    await flush();
    expect(view.ranges[view.ranges.length - 1].to).toBe(times()[times().length - 1]);
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/history"))).toHaveLength(1);
    expect([...root.querySelectorAll(".k-tf .k-sz button")]).toHaveLength(0);
    root.remove();
  });

  it("in CANDLES, one-minute candles, the forming one moved by the feed", async () => {
    const { root, step } = await onLive((n) => ({ ...fresh(), last: 45 + (n % 3) }));
    button(root, "CANDLES").click();
    for (let i = 0; i < 10; i++) await step(2000);
    const s = drawn[drawn.length - 1];
    expect(s.kind).toBe("candles");
    expect(times()).toEqual([T0 - 1860, T0 - 1200, T0 - 60, T0, T0 + 60]);
    const forming = s.data[s.data.length - 1];
    expect([forming.time, forming.high, forming.low]).toEqual([T0 + 60, 47, 45]);
    root.remove();
  });

  it("a history that fails is said in one line, as every range says it, and the feed's points still draw", async () => {
    const { root, step } = await onLive((n) => ({ ...fresh(), live: n > 3, fresh: n > 3 }), { "/api/kalshi/history": (p: string) => (p.includes("range=4h") ? { error: "Kalshi did not answer" } : { ...history(p), candles: H4 }) });
    expect(root.querySelector(".k-chart")!.textContent).toBe("History not read: Kalshi did not answer");
    for (let i = 0; i < 4; i++) await step(2000);
    expect(drawn[drawn.length - 1].data.every((p) => p.time >= T0)).toBe(true);
    expect(drawn[drawn.length - 1].data.length).toBeGreaterThan(0);
    expect(root.querySelector(".k-chg")!.textContent).toMatch(/since Nov 29, 9:00 am$/);
    expect(drawn[drawn.length - 1].data.map((p) => p.value).every((v) => v === 45)).toBe(true);
    expect(root.querySelector(".k-why")!.textContent).toBe("History not read: Kalshi did not answer");
    expect(root.querySelector(".k-why .warn")).not.toBeNull();
    button(root, "1D").click();
    await step(0);
    expect(root.querySelector(".k-why")!.textContent).toBe("");
    root.remove();
  });

  it("a failed LIVE history is still said once the feed has drawn, with the feed live from its first read", async () => {
    const { root, step } = await onLive(fresh, { "/api/kalshi/history": (p: string) => (p.includes("range=4h") ? { error: "Kalshi did not answer" } : { ...history(p), candles: H4 }) });
    for (let i = 0; i < 3; i++) await step(2000);
    expect(drawn[drawn.length - 1].data.length).toBeGreaterThan(0);
    expect(root.querySelector(".k-why")!.textContent).toBe("History not read: Kalshi did not answer");
    expect([...root.querySelectorAll(".k-why")].filter((e) => e.textContent)).toHaveLength(1);
    root.remove();
  });

  it("a feed that is not live adds nothing", async () => {
    const { root, step } = await onLive((n) => ({ ...fresh(), live: n < 3, fresh: n < 3 }));
    for (let i = 0; i < 3; i++) await step(2000);
    const n = times().length;
    for (let i = 0; i < 5; i++) await step(2000);
    expect(times().length).toBe(n);
    expect(root.querySelector(".k-quote")!.textContent).toContain("as of");
    root.remove();
  });

  it("a late history for LIVE is dropped after leaving LIVE, and for a market no longer picked", async () => {
    const later: (() => void)[] = [];
    const { root, calls } = await onLive(quiet, {
      "/api/kalshi/search": { markets: [{ ticker: T, name: MARKET.name }, { ticker: "KXOTHER", name: "Other market" }] },
      "/api/kalshi/market": (p: string) => (p.includes("KXOTHER") ? { ...LIVE_MARKET, ticker: "KXOTHER", name: "Other market" } : LIVE_MARKET),
      "/api/kalshi/history": (p: string) =>
        p.includes("range=4h") ? new Promise((r) => later.push(() => r({ ...history(p), ticker: p.includes("KXOTHER") ? "KXOTHER" : T, candles: H4 }))) : { ...history(p), candles: p.includes("KXOTHER") ? [] : H4 },
    });
    button(root, "1D").click();
    await flush();
    later.shift()!();
    await flush();
    expect(root.querySelectorAll(".k-tf .k-sz button")).toHaveLength(6);
    expect(drawn[drawn.length - 1].data.slice(0, 4).map((p) => p.time)).toEqual([T0 - 3600, T0 - 1800, T0 - 900, T0]);
    button(root, "LIVE").click();
    await flush();
    expect(calls.filter((c) => c.path.includes("range=4h"))).toHaveLength(2);
    button(root, "Other market").click();
    await flush();
    later.shift()!();
    await flush();
    expect(root.querySelector(".k-chart")!.textContent).toBe("Prices from the live feed are drawn here as they come.");
    root.remove();
  });

  it("40 minutes on, the change is still over the last half hour, with a history or without", async () => {
    const { root, step } = await onLive((n) => ({ ...fresh(), last: n < 10 ? 45 : 50 }));
    expect(root.querySelector(".k-chg")!.textContent).toBe("▲ 7¢ past 30 minutes");
    await step(40 * 60_000);
    expect(root.querySelector(".k-chg")!.textContent).toBe("= 0¢ past 30 minutes");
    root.remove();
    vi.useRealTimers();
    const none = await onLive((n) => ({ ...fresh(), last: n < 10 ? 45 : 50 }), { "/api/kalshi/history": (p: string) => (p.includes("range=4h") ? { error: "Kalshi did not answer" } : { ...history(p), candles: H4 }) });
    expect(none.root.querySelector(".k-chg")!.textContent).toMatch(/since Nov 29, 9:00 am$/);
    await none.step(40 * 60_000);
    expect(none.root.querySelector(".k-chg")!.textContent).toBe("= 0¢ past 30 minutes");
    none.root.remove();
  }, 30_000);

  it("a perp on LIVE: 4H's history once, a point at each five-second read, a late answer after leaving LIVE dropped", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"], now: T0 * 1000 });
    localStorage.clear();
    const perp = { ticker: "KXETHPERP", title: "Ethereum", open: true, price: 1650, bid: 1649, ask: 1651, leverage: 4.9, funding: null, next_open: null, next_close: null };
    const later: (() => void)[] = [];
    let n = 0;
    let hold = false;
    const ph = [k(T0 - 1860, 1600), k(T0 - 60, 1640)];
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/perps/market": { ...perp, site: "demo", src: "pm" },
      "/api/kalshi/perps/history": (p: string) => {
        const v = { ticker: "KXETHPERP", site: "demo", candles: ph, src: "ph" };
        return hold && p.includes("range=4h") ? new Promise((r) => later.push(() => r(v))) : v;
      },
      "/api/kalshi/perps/prices": () => ({ site: "demo", markets: [{ ...perp, price: 1650 + n++ }], read_at: new Date().toISOString() }),
      "/api/kalshi/perps": { site: "demo", enabled: true, markets: [perp], markets_total: 1, markets_src: "m", balances: null, positions: [], positions_src: "p", read_at: new Date().toISOString() },
      "/api/kalshi": { ...VIEW, positions: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    button(root, "PERPS").click();
    await flush();
    button(root, "Ethereum Perpetual").click();
    await flush();
    button(root, "LIVE").click();
    await flush();
    const asked = () => calls.filter((c) => c.path.startsWith("/api/kalshi/perps/history") && c.path.includes("range=4h")).length;
    expect(asked()).toBe(1);
    expect(drawn[drawn.length - 1].data.slice(0, 2).map((p) => [p.time, p.value])).toEqual([[T0 - 1860, 1600], [T0 - 60, 1640]]);
    for (let i = 0; i < 3; i++) await vi.advanceTimersByTimeAsync(5000);
    const t = times().filter((x) => x > T0 - 60);
    expect(t.length).toBeGreaterThanOrEqual(3);
    for (let i = 1; i < t.length; i++) expect(t[i] - t[i - 1]).toBe(5);
    expect(asked()).toBe(1);
    expect(root.querySelector(".k-perp .k-chg")!.textContent).toMatch(/past 30 minutes ● OPEN$/);
    hold = true;
    button(root, "Ethereum Perpetual").click();
    await flush();
    expect(asked()).toBe(2);
    button(root, "1D").click();
    await flush();
    later.shift()!();
    await flush();
    expect(root.querySelectorAll(".k-perp .k-tf .k-sz button")).toHaveLength(6);
    button(root, "LIVE").click();
    await flush();
    expect(asked()).toBe(3);
    root.remove();
  });

  it("a perp's failed LIVE history is said where the chart would be, then by the chart once the five-second prices draw", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"], now: T0 * 1000 });
    localStorage.clear();
    const perp = { ticker: "KXETHPERP", title: "Ethereum", open: true, price: 1650, bid: 1649, ask: 1651, leverage: 4.9, funding: null, next_open: null, next_close: null };
    let n = 0;
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/perps/market": { ...perp, site: "demo", src: "pm" },
      "/api/kalshi/perps/history": (p: string) => (p.includes("range=4h") ? { error: "Kalshi did not answer" } : { ticker: "KXETHPERP", site: "demo", candles: [k(T0 - 60, 1640)], src: "ph" }),
      "/api/kalshi/perps/prices": () => ({ site: "demo", markets: [{ ...perp, price: 1650 + n++ }], read_at: new Date().toISOString() }),
      "/api/kalshi/perps": { site: "demo", enabled: true, markets: [perp], markets_total: 1, markets_src: "m", balances: null, positions: [], positions_src: "p", read_at: new Date().toISOString() },
      "/api/kalshi": { ...VIEW, positions: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    button(root, "PERPS").click();
    await flush();
    button(root, "Ethereum Perpetual").click();
    await flush();
    button(root, "LIVE").click();
    await flush();
    const why = "History not read: Kalshi did not answer";
    const said = () => [(root.querySelector(".k-perp .k-chart") as HTMLElement).textContent, root.querySelector(".k-perp .k-why")!.textContent];
    expect(said()).toContain(why);
    for (let i = 0; i < 3; i++) await vi.advanceTimersByTimeAsync(5000);
    expect(drawn[drawn.length - 1].data.length).toBeGreaterThan(0);
    expect(root.querySelector(".k-perp .k-why")!.textContent).toBe(why);
    button(root, "1D").click();
    await flush();
    expect(root.querySelector(".k-perp .k-why")!.textContent).toBe("");
    root.remove();
  });

  it("the page's own path from a quote to LIVE's chart, liveQuote, holds what is drawn to the cap", async () => {
    const { root, step } = await onLive(fresh);
    for (let i = 0; i < 3700; i++) await step(2000);
    const s = drawn[drawn.length - 1];
    expect(s.data.length).toBeLessThanOrEqual(LIVE_CAP);
    expect(s.data.length).toBeGreaterThan(LIVE_KEEP);
    const t = s.data.map((p) => p.time);
    expect(t.every((x, i) => i === 0 || x > t[i - 1])).toBe(true);
    root.remove();
  }, 60_000);

  it("what LIVE draws is capped as its buffer is: a day of an open tab in LINE, three in CANDLES", () => {
    for (const candles of [false, true]) {
      const seed = liveSeed(H4, T0);
      const buf: Candle[] = [];
      const bars = liveBars(seed, buf, candles);
      const kc = mountKChart(document.createElement("div"), bars, candles, String, LIVE_SPAN);
      const series = drawn[drawn.length - 1];
      let most = 0;
      let fed = true;
      const reads = (candles ? 3 : 1) * 43_200;
      for (let i = 1; i <= reads; i++) {
        livePush(buf, (T0 + 2 * i) * 1000, 40 + (i % 7));
        fed = feedBars("live", bars, kc, buf, candles) && fed;
        most = Math.max(most, series.data.length);
      }
      expect(fed).toBe(true);
      expect(drawn[drawn.length - 1]).toBe(series);
      expect(most).toBeLessThanOrEqual(LIVE_CAP);
      expect(most).toBeGreaterThan(LIVE_KEEP);
      expect(bars.length).toBeLessThanOrEqual(LIVE_CAP);
      const t = series.data.map((p: any) => p.time);
      expect(t[t.length - 1]).toBe(candles ? periodEnd(T0 + 2 * reads, "1m") : T0 + 2 * reads);
      for (let i = 1; i < t.length; i++) expect(t[i]).toBeGreaterThan(t[i - 1]);
      expect(liveBars(seed, buf, candles).length).toBeLessThanOrEqual(LIVE_CAP);
    }
    expect(liveTrim(Array.from({ length: LIVE_CAP }, (_, i) => k(T0 + i, 1)))).toBe(false);
    const over = Array.from({ length: LIVE_CAP + 1 }, (_, i) => k(T0 + i, 1));
    expect(liveTrim(over)).toBe(true);
    expect([over.length, over[0].t]).toEqual([LIVE_KEEP, T0 + LIVE_CAP + 1 - LIVE_KEEP]);
  });

  it("the feed's points are capped; a day of an open tab does not grow them without end", () => {
    const buf: Candle[] = [];
    for (let i = 0; i < 43_200; i++) livePush(buf, (T0 + 2 * i) * 1000, 40 + (i % 7));
    expect(buf).toHaveLength(LIVE_CAP);
    expect(LIVE_CAP).toBe(3600);
    expect(buf[buf.length - 1].t).toBe(T0 + 2 * 43_199);
    expect(buf[0].t).toBe(T0 + 2 * (43_200 - LIVE_CAP));
    expect(liveSeed(H4, T0).map((c) => c.t)).toEqual([T0 - 1860, T0 - 1200, T0 - 60]);
    expect(liveSeed(H4.slice(0, 2), T0).map((c) => c.t)).toEqual([T0 - 1860]);
    expect(liveSeed([], T0)).toEqual([]);
    expect(liveBars(liveSeed(H4, T0), [k(T0 - 100, 1), k(T0 + 5, 44)], false).map((c) => c.t)).toEqual([T0 - 1860, T0 - 1200, T0 - 60, T0 + 5]);
  });
});

describe("Kalshi plain names and the regular data", () => {
  const streams: { url: string; on: Record<string, (ev: { data: string }) => void> }[] = [];
  beforeEach(() => {
    streams.length = 0;
    setKalshiStreamFactory((url) => {
      const e: any = { url, on: {} };
      streams.push(e);
      return { addEventListener: (t: string, f: any) => (e.on[t] = f), close: () => {}, onerror: null } as KStreamLike;
    });
  });
  afterEach(() => setKalshiStreamFactory(null));
  const last = () => streams[streams.length - 1];
  const RICH = { ...MARKET, yes_pays: "YES pays $1 if Miami wins", yes_bid_size: 130, yes_ask_size: 260, open_interest: 15200, previous_price: 39 };
  const TRADES = {
    ticker: T,
    site: "demo",
    rows: [
      { id: "a", ticker: T, price: 42, size: 3, taker: "yes", at_ms: Date.now() - 1000 },
      { id: "b", ticker: T, price: 41, size: 1, taker: "no", at_ms: Date.now() - 5000 },
    ],
    src: "Kalshi Demo site, GET /markets/trades?ticker=x",
  };

  it("a pick says what YES pays, the sizes, open interest, the day and the last trades, each with its source", async () => {
    const { root, pick } = await opened({
      "/api/kalshi/market": RICH,
      "/api/kalshi/pick-day": { high: 47, low: 37, volume: 900, src: "Kalshi Demo site, GET /markets/candlesticks (one-minute)" },
      "/api/kalshi/trades": TRADES,
    });
    await pick();
    expect(root.querySelector(".k-pays")!.textContent).toBe("YES pays $1 if Miami wins");
    const q = root.querySelector(".k-quote")!.textContent;
    for (const s of ["VOL 48,210", "Sizes 130 × 260", "Open interest 15,200", "Day ▲ 3¢", "High 47¢ Low 37¢", "Day volume 900"]) expect(q).toContain(s);
    const day = [...root.querySelectorAll(".k-quote button.sourced")].find((b) => b.textContent === "▲ 3¢") as HTMLElement;
    expect(day.dataset.src).toContain("less previous_price_dollars");
    expect(root.querySelector('[data-k="day-at"]')!.textContent).toMatch(/^day as of /);
    const rows = root.querySelectorAll(".k-tape tbody tr");
    expect(rows).toHaveLength(2);
    expect(rows[0].textContent).toContain("42¢");
    expect(rows[0].textContent).toContain("bought YES");
    expect((root.querySelector(".k-tape tbody td button.sourced") as HTMLElement).dataset.src).toContain("GET /markets/trades");
    root.remove();
  });

  it("Rules holds the early close, when it pays out, and the series' settlement sources as links that open apart; no other link is made", async () => {
    let terms = 0;
    const { root, pick } = await opened({
      "/api/kalshi/market": { ...MARKET, early_close: "The market closes early if the game ends.", expected_expiration_time: "2026-11-30T03:00:00Z" },
      "/api/kalshi/event": { event_ticker: MARKET.event_ticker, title: "Miami at Cleveland", series_ticker: "KXNBAGAME", site: "demo" },
      "/api/kalshi/terms": () => (terms++, { site: "demo", ticker: "KXNBAGAME", settlement_sources: [{ name: "NBA", url: "https://www.nba.com/" }, { name: "Odd", url: "javascript:alert(1)" }], contract_url: "data:text/html,x", contract_terms_url: "https://kalshi.com/t.pdf", src: "s" }),
    });
    await pick();
    expect(terms).toBe(0);
    button(root, "Rules").click();
    await settle();
    const rules = root.querySelector(".k-rules") as HTMLElement;
    expect(rules.textContent).toContain("Can close early: The market closes early if the game ends.");
    expect(rules.textContent).toMatch(/Pays out about .+ NY/);
    expect(rules.textContent).toContain("Settles from NBA · Odd");
    const links = [...rules.querySelectorAll("a")];
    expect(links.map((a) => a.getAttribute("href"))).toEqual(["https://www.nba.com/", "https://kalshi.com/t.pdf"]);
    for (const a of links) expect([a.getAttribute("target"), a.getAttribute("rel")]).toEqual(["_blank", "noopener noreferrer"]);
    button(root, "Rules").click();
    button(root, "Rules").click();
    await settle();
    expect(terms).toBe(1);
    root.remove();
  });

  it("the book goes live from the stream, says book not live after a missed change and reads it again, and the trades follow the trade channel", async () => {
    const { root, calls, pick } = await opened({ "/api/kalshi/trades": TRADES });
    await pick();
    expect(decodeURIComponent(last().url)).toContain(T);
    const push = (d: any) => last().on.prices({ data: JSON.stringify({ site: "demo", quotes: {}, index: {}, read_at: new Date().toISOString(), ...d }) });
    push({ book: { ticker: T, live: true, yes: [{ price: 44, size: 10 }], no: [{ price: 55, size: 7 }], at: new Date().toISOString(), src: "Kalshi's websocket, orderbook_delta channel" } });
    expect(root.querySelector(".k-book tbody tr")!.textContent).toBe("44¢1055¢7");
    expect(root.querySelector('[data-k="book-at"]')!.textContent).toMatch(/^book live /);
    const books = () => calls.filter((c) => c.path.startsWith("/api/kalshi/book")).length;
    const before = books();
    push({ book: { ticker: T, live: false, said: "book not live", yes: [], no: [], src: "Kalshi's websocket, orderbook_delta channel" } });
    await settle();
    expect(root.querySelector('[data-k="book-live"]')!.textContent).toBe("book not live");
    expect(books()).toBe(before + 1);
    expect(root.querySelector(".k-book tbody tr")!.textContent).toBe("41¢10057¢200");
    push({ book: { ticker: "OTHER-1", live: true, yes: [{ price: 1, size: 1 }], no: [], src: "x" } });
    expect(root.querySelector(".k-book tbody tr")!.textContent).toBe("41¢10057¢200");
    push({ trades: { ticker: T, rows: [{ id: "c", ticker: T, price: 45, size: 136, taker: "no", at_ms: Date.now() }, ...TRADES.rows], src: "Kalshi's websocket, trade channel" } });
    const rows = root.querySelectorAll(".k-tape tbody tr");
    expect(rows).toHaveLength(3);
    expect(rows[0].textContent).toContain("136");
    expect(rows[0].textContent).toContain("bought NO");
    root.remove();
  });

  it("a live book the server stops following says book not live and is read again once, as of; another site's answer changes nothing", async () => {
    const { root, calls, pick } = await opened({ "/api/kalshi/trades": TRADES });
    await pick();
    const push = (d: any) => last().on.prices({ data: JSON.stringify({ site: "demo", quotes: {}, index: {}, read_at: new Date().toISOString(), ...d }) });
    const books = () => calls.filter((c) => c.path.startsWith("/api/kalshi/book")).length;
    push({ book: { ticker: T, live: true, yes: [{ price: 44, size: 10 }], no: [{ price: 55, size: 7 }], at: new Date().toISOString(), src: "w" } });
    expect(root.querySelector('[data-k="book-at"]')!.textContent).toMatch(/^book live /);
    const before = books();
    last().on.prices({ data: JSON.stringify({ site: "live", quotes: {}, index: {}, book: null }) });
    await settle();
    expect(books()).toBe(before);
    expect(root.querySelector('[data-k="book-at"]')!.textContent).toMatch(/^book live /);
    push({ book: { ticker: "KXNEXT-1", live: false, said: "book not live", yes: [], no: [], src: "w" } });
    await settle();
    expect(root.querySelector('[data-k="book-live"]')!.textContent).toContain("book not live");
    expect(books()).toBe(before + 1);
    expect(root.querySelector('[data-k="book-at"]')!.textContent).toMatch(/^book as of /);
    for (let i = 0; i < 5; i++) push({ book: null });
    await settle();
    expect(books()).toBe(before + 1);
    root.remove();
  });

  it("the day's change moves with the live price, worked from Kalshi's price a day ago", async () => {
    const { root, pick } = await opened({ "/api/kalshi/market": RICH });
    await pick();
    const dayText = () => root.querySelector('.k-quote [data-k="day"]')!.textContent;
    expect(dayText()).toBe("Day ▲ 3¢");
    last().on.prices({ data: JSON.stringify({ site: "demo", quotes: { [T]: { yes_bid: 35, yes_ask: 37, last: 36, at: new Date().toISOString(), live: true, fresh: true } }, index: {}, read_at: new Date().toISOString() }) });
    expect(dayText()).toBe("Day ▼ 3¢");
    const src = (root.querySelector('[data-k="day"] button.sourced') as HTMLElement).dataset.src;
    expect(src).toContain("Kalshi's websocket, ticker channel");
    root.remove();
  });

  it("rows that come with a ticker only take their names from the names read; one Kalshi cannot name shows its ticker grey and says so", async () => {
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/names": { site: "demo", names: { "KXOTHER-1": { name: "Other event · Yes" }, "KXNONE-1": { name: null } }, src: "n" },
      "/api/kalshi": { ...VIEW, positions: [], orders: [{ order_id: "o1", ticker: "KXOTHER-1", words: "BUY YES 1 @ 1¢", left: 1 }, { order_id: "o2", ticker: "KXNONE-1", words: "BUY YES 1 @ 2¢", left: 1 }] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    await settle();
    const asked = calls.filter((c) => c.path.startsWith("/api/kalshi/names"));
    expect(asked).toHaveLength(1);
    expect(decodeURIComponent(asked[0].path)).toContain("KXOTHER-1,KXNONE-1");
    const cells = [...root.querySelectorAll("[data-name-for]")].map((e) => e.textContent);
    expect(cells).toEqual(["Other event · Yes KXOTHER-1", "KXNONE-1 · name not read"]);
    root.remove();
  });

  it("a perp shows its underlying and ticker, its book, trades and funding, then moves with the perps stream", async () => {
    const PERP = { ticker: "KXETHPERP", title: "Ethereum", underlying: "ETH", open: true, price: 1655.7, bid: 1655.2, ask: 1656.1, leverage: 4.9, funding: { rate: 0.0001, next: "2026-11-29T21:00:00Z" } };
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/perps/market": {
        ...PERP,
        site: "demo",
        src: "pm",
        book: { bids: [{ price: 1655.2, size: 4 }], asks: [{ price: 1656.1, size: 2 }], src: "Kalshi Demo site, GET /margin/markets/KXETHPERP/orderbook", read_at: "2026-11-29T14:00:00Z" },
        trades: { rows: [{ id: "perp-1", ticker: "KXETHPERP", price: 1655.5, size: 0.5, taker: "bid", at_ms: Date.now() - 30_000 }], src: "t" },
        funding_history: { rows: [{ at: "2026-12-12T21:00:00Z", rate: 0.00012, mark: 1650 }], src: "f" },
        day: { high: 1700, low: 1600, volume: 1200, src: "c" },
      },
      "/api/kalshi/perps/history": { ticker: "KXETHPERP", site: "demo", candles: [], src: "ph" },
      "/api/kalshi/perps/prices": { site: "demo", markets: [PERP], read_at: "2026-11-29T14:00:05Z" },
      "/api/kalshi/perps": { site: "demo", markets: [PERP], markets_total: 1, markets_src: "m", balances: null, positions: [], read_at: "2026-11-29T14:00:00Z" },
      "/api/kalshi": { ...VIEW, positions: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    button(root, "PERPS").click();
    await settle();
    button(root, "Ethereum Perpetual").click();
    await settle();
    const view = root.querySelector(".k-perp") as HTMLElement;
    expect(view.querySelector(".k-under")!.textContent).toBe("ETH perpetual · KXETHPERP");
    expect(view.querySelector(".k-book tbody tr")!.textContent).toBe("$1,655.204$1,656.102");
    expect(view.querySelector(".k-tape tbody tr")!.textContent).toContain("bought");
    expect(view.querySelector(".k-fund tbody tr")!.textContent).toContain("+0.0120%");
    expect(view.querySelector(".k-list")!.textContent).toContain("Day high / low $1,700.00 / $1,600.00");
    expect(view.querySelector(".k-list .hint-tip")!.textContent).toContain("Liquidation mark");
    await settle();
    expect(decodeURIComponent(last().url)).toContain("perps=KXETHPERP");
    last().on.perps({
      data: JSON.stringify({
        site: "demo",
        src: "Kalshi's perps websocket (ticker channel), listen only",
        quotes: { KXETHPERP: { price: 1700.5, bid: 1700, ask: 1701, bid_size: 3, ask_size: 4, settlement_mark: 1700.2, fresh: true, at: new Date().toISOString() } },
        book: { ticker: "KXETHPERP", live: true, bids: [{ price: 1700, size: 3 }], asks: [{ price: 1701, size: 4 }], at: new Date().toISOString(), src: "pws" },
        trades: { ticker: "KXETHPERP", rows: [{ id: "p2", ticker: "KXETHPERP", price: 1700.5, size: 2, taker: "ask", at_ms: Date.now() }], src: "pwt" },
      }),
    });
    expect(view.querySelector(".k-px")!.textContent).toBe("$1,700.50");
    expect(view.querySelector(".k-list")!.textContent).toContain("Mark price $1,700.20");
    expect(view.querySelector(".k-list")!.textContent).toContain("sizes 3 × 4");
    expect(view.querySelector(".k-book tbody tr")!.textContent).toBe("$1,700.003$1,701.004");
    expect(view.querySelector(".k-tape tbody tr")!.textContent).toContain("sold");
    const bookAt = () => [...view.querySelectorAll("p")].filter((p) => /^book (live|as of) /.test(p.textContent ?? ""));
    expect(bookAt().map((p) => p.className)).toEqual(["small"]);
    last().on.perps({ data: JSON.stringify({ site: "demo", quotes: {}, book: null }) });
    expect(view.querySelector(".k-book tbody tr")!.textContent).toBe("$1,700.003$1,701.004");
    expect(bookAt().map((p) => p.className)).toEqual(["stale small"]);
    expect(bookAt()[0].textContent).toMatch(/^book as of /);
    expect(view.textContent).toContain("book not live: the live feed no longer follows this perp");
    last().on.perps({ data: JSON.stringify({ site: "demo", quotes: {}, book: { ticker: "KXETHPERP", live: false, said: "book not live", bids: [], asks: [], src: "pws" } }) });
    expect(bookAt().map((p) => p.className)).toEqual(["stale small"]);
    expect(view.querySelector(".k-book tbody tr")!.textContent).toBe("$1,700.003$1,701.004");
    root.remove();
  });

  it("volume bars come from Kalshi's candles; a study is kept on this device, drawn under the price, and greyed with too few bars", async () => {
    const many: Candle[] = Array.from({ length: 30 }, (_, i) => ({ t: NOW_M - 3600 + i * 60, open: 40, high: 42, low: 39, close: 40 + (i % 3), volume: 10 + i }));
    const { root, pick } = await opened({ "/api/kalshi/history": (p: string) => ({ ...history(p), candles: many }) });
    await pick();
    const bars = drawn.find((s) => s.kind === "histogram");
    expect(bars!.data.map((d: any) => d.value)).toEqual(many.map((c) => c.volume));
    const ind = (k: string) => root.querySelector(`[data-ind="${k}"]`) as HTMLButtonElement;
    expect(ind("volume").getAttribute("aria-pressed")).toBe("true");
    expect(ind("ema9").disabled).toBe(false);
    expect(ind("ma50").disabled).toBe(true);
    expect(root.querySelector('[data-ind="vwap"], [data-ind="sessions"]')).toBeNull();
    const before = drawn.length;
    ind("ema9").click();
    expect(JSON.parse(localStorage.getItem("kalshi.ind")!)).toEqual(["volume", "ema9"]);
    const now = drawn.slice(before);
    expect(now.map((s) => s.kind)).toEqual(["histogram", "line", now[now.length - 1].kind]);
    expect(now[1].data.filter((d: any) => typeof d.value === "number")).toHaveLength(22);
    expect(now[now.length - 1].data.map((d: any) => d.value ?? d.close)).toEqual(many.map((c) => c.close));
    root.remove();
  });

  const BT = "KXBTCD-26NOV2921-T59999.99";
  const BTC_RULES = ["If the simple average of the sixty seconds of CF Benchmarks' Bitcoin Real-Time Index (BRTI) before 9 PM EST is above 59999.99, then the market resolves to Yes."];
  const BTC = { ...MARKET, ticker: BT, event_ticker: "KXBTCD-26NOV2921", floor_strike: 59999.99, strike_type: "greater", rules: BTC_RULES };
  const coin = (site = "demo") => ({ ticker: BT, site, id: "BRTI", points: [[NOW - 61, 60010.5], [NOW - 60, 60020.25]], since: NOW - 61, src: "c" });
  const PV = { ok: true, preview: { words: "BUY 1 YES resting at 43¢", opening: true, cost_cents: 43, fee_cents: 2, most_loss_cents: 45, pays_cents: 100, per_order_left_cents: 960, total_left_cents: 4960, daily_left_cents: 2000 }, src: "s" };
  const crypto = (by: Record<string, Handler> = {}) =>
    opened({
      "/api/kalshi/search": { markets: [{ ticker: BT, name: "Miami at Cleveland Winner?: Miami", yes_bid: 41, yes_ask: 43 }] },
      "/api/kalshi/market": BTC,
      "/api/kalshi/history": (p: string) => ({ ...history(p), ticker: BT }),
      "/api/kalshi/book": { ...BOOK, ticker: BT },
      "/api/kalshi/preview": PV,
      ...by,
    });

  it("a short disk is one amber line at the Preview", async () => {
    const low = "This machine's disk has 700 MB free, under 1 GB: on a full disk a Kalshi stop cannot sell.";
    let disk_note: string | null = low;
    const { root, pick } = await crypto({ "/api/kalshi/index": () => coin(), "/api/kalshi/preview": () => ({ ...PV, disk_note }) });
    await pick();
    const amber = () => [...root.querySelectorAll(".note.warn")].filter((n) => n.textContent === low).length;
    button(root, "Preview").click();
    await settle();
    expect(root.textContent).toContain("BUY 1 YES resting at 43¢");
    expect(amber()).toBe(1);
    disk_note = null;
    button(root, "Preview").click();
    await settle();
    expect(root.textContent).toContain("BUY 1 YES resting at 43¢");
    expect(amber()).toBe(0);
  });

  it("a crypto market opens on the Coin view with its strike and since when; Market and back leave the ticket and its Preview as they were", async () => {
    const { root, calls, pick } = await crypto({ "/api/kalshi/index": () => coin() });
    await pick();
    expect(calls.some((c) => c.path === `/api/kalshi/index?ticker=${encodeURIComponent(BT)}`)).toBe(true);
    expect(button(root, "Coin").getAttribute("aria-pressed")).toBe("true");
    const last = () => drawn[drawn.length - 1];
    expect(last().data.map((d: any) => d.value)).toEqual([60010.5, 60020.25]);
    const words = root.querySelector(".k-form")!.textContent!;
    expect(words).toContain("(BRTI) as this program heard it, since ");
    expect(words).toContain("strike $59,999.99");
    expect(button(root, "1D").closest("[hidden]")).toBeTruthy();
    button(root, "Preview").click();
    await settle();
    const limit = box(root, "Limit ¢").value;
    expect(root.textContent).toContain("BUY 1 YES resting at 43¢");
    const previews = calls.filter((c) => c.path.startsWith("/api/kalshi/preview")).length;
    button(root, "Market").click();
    await settle();
    expect(last().data.map((d: any) => d.value ?? d.close)).not.toContain(60010.5);
    button(root, "Coin").click();
    await settle();
    expect(last().data.map((d: any) => d.value)).toEqual([60010.5, 60020.25]);
    expect(root.textContent).toContain("BUY 1 YES resting at 43¢");
    expect(box(root, "Limit ¢").value).toBe(limit);
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/preview")).length).toBe(previews);
    expect(calls.filter((c) => c.method !== "GET" && !c.path.startsWith("/api/kalshi/preview"))).toEqual([]);
    root.remove();
  });

  it("PERPS and back leave the prediction ticket, its limit and its Preview as they were, and send nothing", async () => {
    const { root, calls, pick } = await opened({ "/api/kalshi/preview": PV });
    await pick();
    box(root, "Limit ¢").value = "43";
    button(root, "Preview").click();
    await settle();
    expect(root.textContent).toContain("BUY 1 YES resting at 43¢");
    const previews = calls.filter((c) => c.path.startsWith("/api/kalshi/preview")).length;
    button(root, "PERPS").click();
    await settle();
    expect(button(root, "Preview").closest("[hidden]")).toBeTruthy();
    button(root, "PREDICTIONS").click();
    await settle();
    expect(button(root, "Preview").closest("[hidden]")).toBeNull();
    expect(root.textContent).toContain("BUY 1 YES resting at 43¢");
    expect(box(root, "Limit ¢").value).toBe("43");
    expect(calls.filter((c) => c.path.startsWith("/api/kalshi/preview")).length).toBe(previews);
    expect(calls.filter((c) => c.method !== "GET" && !c.path.startsWith("/api/kalshi/preview"))).toEqual([]);
    root.remove();
  });

  it("a coin answer for another site, or one that lands after the view moved to Market, is not drawn; a coin that cannot be read leaves the ticket working", async () => {
    const one = await crypto({ "/api/kalshi/index": () => coin("live") });
    await one.pick();
    expect(drawn.some((s) => s.data.some((d: any) => d.value === 60010.5))).toBe(false);
    one.root.remove();
    drawn.length = 0;
    let release: () => void = () => {};
    const two = await crypto({ "/api/kalshi/index": () => new Promise((r) => (release = () => r(coin()))) });
    await two.pick();
    button(two.root, "Market").click();
    release();
    await settle();
    expect(drawn.some((s) => s.data.some((d: any) => d.value === 60010.5))).toBe(false);
    two.root.remove();
    const three = await crypto({ "/api/kalshi/index": { error: "Kalshi answered HTTP 500" } });
    await three.pick();
    expect(three.root.querySelector(".k-chart")!.textContent).toContain("Coin not read: Kalshi answered HTTP 500");
    button(three.root, "Preview").click();
    await settle();
    expect(three.root.textContent).toContain("BUY 1 YES resting at 43¢");
    three.root.remove();
  });

  it("the Coin view and its strike line come from the market's own rules: a coin's letters alone show the YES price only", async () => {
    const one = await crypto({ "/api/kalshi/index": () => coin() });
    await one.pick();
    expect(drawn[drawn.length - 1].lines.map((l) => [l.price, l.title])).toEqual([[59999.99, "strike"]]);
    one.root.remove();
    drawn.length = 0;
    const other = { ...BTC, rules: ["If Bitcoin is named the word of the year by Dec 31, the market resolves to Yes."] };
    const two = await crypto({ "/api/kalshi/market": other, "/api/kalshi/index": () => coin() });
    await two.pick();
    expect(button(two.root, "Coin")).toBeUndefined();
    expect(two.root.querySelector(".k-vs")!.textContent).toBe("");
    expect(two.calls.some((c) => c.path.startsWith("/api/kalshi/index"))).toBe(false);
    expect(two.root.querySelector(".k-form")!.textContent).not.toContain("strike");
    expect(drawn.flatMap((s) => s.lines).filter((l) => l.title !== "50¢ even")).toEqual([]);
    expect(drawn.some((s) => s.data.some((d: any) => d.value === 60010.5))).toBe(false);
    expect(drawn.some((s) => s.kind === "line" && s.data.map((d: any) => d.value).join() === "39,46,40")).toBe(true);
    expect(button(two.root, "1D").closest("[hidden]")).toBeNull();
    two.root.remove();
  });

  it("which market is a coin's: its ticker's coin, named in its rules by code or as CF Benchmarks", () => {
    const r = (ticker: string, ...rules: string[]) => coinOf({ ticker, rules });
    expect(r(BT, ...BTC_RULES)).toBe("BRTI");
    expect(r("KXETH15M-26NOV292000-00", "Settles on the CF Benchmarks index. More.")).toBe("ETHUSD_RTI");
    expect(r("KXETHD-26NOV2921-T1650", "the ETHUSD_RTI at 9 pm")).toBe("ETHUSD_RTI");
    expect(r("KXSOLD-26NOV2921", "If Solana is listed by Dec 31")).toBeNull();
    expect(r("KXXRP-26NOV2921", "XBRTIX")).toBeNull();
    expect(r("KXNBAGAME-26NOV29MIACLE-MIA", "BRTI")).toBeNull();
    expect(coinOf({ ticker: BT })).toBeNull();
    expect(coinOf(null)).toBeNull();
  });

  it("the coin line breaks where nothing was heard, says since its first point, and a live value after a gap is drawn apart", async () => {
    const pts = [[NOW - 200, 60001], [NOW - 199, 60002], [NOW - 120, 60003]];
    const { root, pick } = await crypto({ "/api/kalshi/index": () => ({ ...coin(), points: pts, since: NOW - 3600 }) });
    await pick();
    const series = () => drawn[drawn.length - 1];
    expect(series().data.map((d: any) => [d.time, d.value])).toEqual([[NOW - 200, 60001], [NOW - 199, 60002], [NOW - 198, undefined], [NOW - 120, 60003]]);
    expect(root.querySelector(".k-form")!.textContent).toContain(`since ${clock(new Date((NOW - 200) * 1000).toISOString())}`);
    const push = (at: number, value: number) => last().on.prices({ data: JSON.stringify({ site: "demo", quotes: {}, index: { BRTI: { value, at: new Date(at * 1000).toISOString(), live: true } }, read_at: new Date().toISOString() }) });
    const before = drawn.length;
    push(NOW - 115, 60004);
    expect(drawn.length).toBe(before);
    expect(series().data.at(-1)).toEqual({ time: NOW - 115, value: 60004 });
    push(NOW - 30, 60005);
    expect(drawn.length).toBe(before + 1);
    expect(series().data.slice(-3).map((d: any) => [d.time, d.value])).toEqual([[NOW - 115, 60004], [NOW - 114, undefined], [NOW - 30, 60005]]);
    root.remove();
  });

  it("coinLine leaves a gap only past its limit", () => {
    const k = (t: number, v: number): Candle => ({ t, open: v, high: v, low: v, close: v });
    expect(coinLine([k(100, 1), k(100 + COIN_GAP_S, 2)]).map((c) => c.t)).toEqual([100, 100 + COIN_GAP_S]);
    const out = coinLine([k(100, 1), k(101 + COIN_GAP_S, 2)]);
    expect(out.map((c) => [c.t, !!c.gap])).toEqual([[100, false], [101, true], [101 + COIN_GAP_S, false]]);
    expect(coinLine([])).toEqual([]);
  });

  it("the words: a countdown under an hour, names with the ticker grey, indexes by name, links only to web pages", () => {
    const now = Date.parse("2026-11-29T14:00:00Z");
    expect(closesWords("2026-11-29T14:42:30Z", now)).toBe("closes in 42 min");
    expect(closesWords("2026-11-29T14:00:20Z", now)).toBe("closes in 20 s");
    expect(closesWords("2026-11-30T03:00:00Z", now)).toBe("closes Sun 10:00 pm NY");
    expect(closesWords("2026-11-29T13:00:00Z", now)).toMatch(/^closed /);
    expect(closesWords("", now)).toBe("");
    expect(nameCell("KXA-1", "Fed in December · Cut").textContent).toBe("Fed in December · Cut KXA-1");
    expect(nameCell("KXA-1", null).textContent).toBe("KXA-1 · name not read");
    expect(nameCell("KXA-1", "KXA-1").textContent).toBe("KXA-1 · name not read");
    expect(indexName("BRTI")).toBe("Bitcoin index (BRTI)");
    expect(indexName("ZZZ")).toBe("ZZZ (name not read)");
    expect(safeLink("javascript:alert(1)", "x")).toBeNull();
    expect(safeLink(" https://kalshi.com/ ", "x")!.getAttribute("rel")).toBe("noopener noreferrer");
  });

  it("kalshi facelift helpers format funding, countdowns, sizes, basis, spreads, categories, mocks, and CSS buckets", () => {
    expect(fmtFundingPct(0.0014853955510751)).toBe("+0.1485%");
    expect(fmtFundingPct(-0.00005)).toBe("−0.0050%");
    expect(fmtFundingPct(0)).toBe("0.0000%");
    expect(fmtFundingPct(null)).toBe("—");
    const now = Date.parse("2026-12-19T20:00:00Z");
    expect(fundingCountdown("2026-12-19T23:14:00Z", now)).toBe("in 3h 14m");
    expect(fundingCountdown("2026-12-19T20:42:00Z", now)).toBe("in 42m");
    expect(fundingCountdown("2026-12-19T20:00:20Z", now)).toBe("in <1m");
    expect(fmtCompactUsd(1_850_000)).toBe("$1.85M");
    expect(fmtCompactUsd(42_300)).toBe("$42.3K");
    expect(fmtCompactUsd(128.5)).toBe("$128.50");
    expect(basisPct(101, 100)).toBeCloseTo(1, 5);
    expect(spreadOf(10, 10.5)).toEqual({ abs: 0.5, pct: (0.5 / 10.25) * 100 });
    expect(isMockPerp({ ticker: "KXMOCKPERP-TICKER-26DEC19", title: "Mock Stock Corporate Actions TICKER", leverage: 5 })).toBe(true);
    expect(isMockPerp({ ticker: "KXBTC1M-M", title: "BTC 1M", leverage: 0 })).toBe(true);
    expect(isMockPerp({ ticker: "KXBTCPERP1", title: "Bitcoin", leverage: 5 })).toBe(false);
    expect(perpCategory({ ticker: "KXETHPERP1", title: "Ethereum" })).toBe("Crypto");
    expect(perpCategory({ ticker: "KXGOLDPERP", title: "Gold" })).toBe("Metals");
    expect(perpCategory({ ticker: "KXUS500PERP1", title: "US500" })).toBe("Macro");
    expect(perpCategory({ ticker: "KXMETAPERP1", title: "METAPERP" })).toBe("Stocks");
    expect(depthBucket(50, 100)).toBe(10);
    expect(depthBucket(200, 100)).toBe(20);
    expect(probBucket(42)).toBe(8);
  });

  it("perps picker filters mocks/closed/search/categories, highlights selection, and switches dock tabs read-only", async () => {
    const mkts = [
      { ticker: "KXBTCPERP1", title: "Bitcoin", underlying: "BTC", open: true, price: 90000, leverage: 5, volume_24h_usd: 5_000_000, funding: { rate: 0.0001 } },
      { ticker: "KXGOLDPERP1", title: "Gold", underlying: "GOLD", open: false, price: 2700, leverage: 5, volume_24h_usd: 1_000_000, funding: { rate: -0.00005 } },
      { ticker: "KXMOCKPERP1", title: "Mock Stock Corporate Actions TICKER", open: true, price: 14, leverage: 5, volume_24h_usd: 500, mock: true },
      { ticker: "KXZEROLEV1", title: "Zero Lev", open: true, price: 1, leverage: 0, volume_24h_usd: 100 },
    ];
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/perps/market": { ...mkts[0], site: "demo", src: "pm", book: { bids: [{ price: 89990, size: 3 }], asks: [{ price: 90010, size: 1 }], src: "pb" }, trades: { rows: [{ id: "t1", price: 90000, size: 1, taker: "bid", at_ms: Date.now() }], src: "pt" }, funding_history: { rows: [{ at: "2026-12-19T16:00:00Z", rate: 0.0001, mark: 90000 }], src: "pf" } },
      "/api/kalshi/perps/history": { ticker: "KXBTCPERP1", site: "demo", candles: [], src: "ph" },
      "/api/kalshi/perps/prices": { site: "demo", markets: mkts, read_at: "2026-12-19T20:00:05Z" },
      "/api/kalshi/perps": { site: "demo", enabled: false, not_on: "Perps are not turned on (Demo)", markets: mkts, markets_total: 4, markets_src: "m", balances: null, positions: [], read_at: "2026-12-19T20:00:00Z" },
      "/api/kalshi": { ...VIEW, positions: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    button(root, "PERPS").click();
    await settle();
    await settle();
    // Hide mock is ON by default -> hides KXMOCKPERP1 and KXZEROLEV1
    const visTickers = () => [...root.querySelectorAll(".k-perps tr[data-perp]")].map((r) => r.getAttribute("data-perp"));
    expect(visTickers()).toEqual(["KXBTCPERP1", "KXGOLDPERP1"]);
    // Open only hides closed Gold
    button(root, "Open only").click();
    expect(visTickers()).toEqual(["KXBTCPERP1"]);
    button(root, "Open only").click();
    // Category chip filters Metals
    button(root, "Metals").click();
    expect(visTickers()).toEqual(["KXGOLDPERP1"]);
    button(root, "All").click();
    // Search narrows to Bitcoin
    const s = box(root, "Filter perps");
    s.value = "btc";
    s.dispatchEvent(new Event("input"));
    expect(visTickers()).toEqual(["KXBTCPERP1"]);
    // Pick highlights k-sel and dock switches cleanly
    button(root, "Bitcoin Perpetual").click();
    await settle();
    expect(root.querySelector('tr[data-perp="KXBTCPERP1"]')?.classList.contains("k-sel")).toBe(true);
    button(root, "Recent Trades").click();
    expect(root.querySelector(".k-tape")).not.toBeNull();
    button(root, "Funding History (1)").click();
    expect(root.querySelector(".k-fund")?.textContent).toContain("+0.0100%");
    button(root, "Contract Specs").click();
    expect(root.querySelector(".k-list")?.textContent).toContain("Multiplier up to 5.0x");
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    root.remove();
  });

  it("plain-English translators decode fractional perps, indices, single stocks, and prediction series (skipping news on sports)", () => {
    const btc = perpDisplay({ ticker: "KXBTCPERP1", title: ".0001 BTC", underlying: "BRTI", price: 4.6875 });
    expect(btc.name).toBe("Bitcoin Perpetual");
    expect(btc.unitLabel).toBe("0.0001 BTC");
    expect(btc.impliedSpot).toBeCloseTo(46875, 2);
    expect(btc.description).toContain("Bitcoin");
    expect(btc.description).toContain("$46,875.00");
    expect(btc.searchText).toContain("bitcoin");
    expect(btc.news?.filter).toBe("markets");

    const pepe = perpDisplay({ ticker: "KXKPEPEPERP1", title: "1000 kPEPE", price: 4.0653 });
    expect(pepe.name).toBe("Pepe (1,000x) Perpetual");
    expect(pepe.impliedSpot).toBeNull();

    expect(perpDisplay({ ticker: "KXUS500PERP1", title: "US500", underlying: "MQ5CT" }).name).toBe("S&P 500 Perpetual");
    expect(perpDisplay({ ticker: "KXUSTECH100PERP1", title: "USTECH100", underlying: "MQBUSTQT" }).name).toBe("Nasdaq 100 Perpetual");
    expect(perpDisplay({ ticker: "KXLLYPERP1", title: "LLYPERP" }).name).toBe("Eli Lilly Perpetual");
    expect(perpDisplay({ ticker: "KXLLYPERP1", title: "LLYPERP" }).news?.symbol).toBe("LLY");
    expect(perpDisplay({ ticker: "KXBRKBPERP1", title: "BRKBPERP", underlying: "BRK.B" }).name).toBe("Berkshire Hathaway B Perpetual");
    expect(perpDisplay({ ticker: "KXLINKPERP1", title: "1 LINK-USD", price: 7.34 }).name).toBe("Chainlink Perpetual");
    expect(perpDisplay({ ticker: "KXMOCKPERP1", title: "Mock Stock Corporate Actions TICKER", mock: true }).news).toBeNull();

    const p15 = predDisplay({ ticker: "KXBTC15M-26DEC192315-15", name: "BTC price up in next 15 mins?: Target Price: $46,458.99" });
    expect(p15.badge).toBe("Bitcoin 15-Min Up/Down");
    expect(p15.news?.filter).toBe("markets");

    const nba = predDisplay({ ticker: "KXNBAGAME-26NOV29MIACLE-MIA", event_ticker: "KXNBAGAME-26NOV29MIACLE", name: "Miami at Cleveland" });
    expect(nba.news).toBeNull();

    const fed = predDisplay({ ticker: "KXFED-26DEC-T4.25", event_ticker: "KXFED-26DEC" });
    expect(fed.badge).toBe("Federal Reserve Rate");
    expect(fed.news?.filter).toBe("fed");
  });

  it("strikesOf parses target price text fallback, mountKChart draws price lines on candlesticks, and coinCandles aggregates ticks", () => {
    expect(strikesOf({ name: "BTC price up in next 15 mins?: Target Price: $46,458.99" })).toEqual([{ price: 46458.99, title: "target" }]);
    expect(strikesOf({ outcome: "Price to beat: $97,250.50" })).toEqual([{ price: 97250.5, title: "target" }]);
    expect(strikesOf({ yes_pays: "Pays $1.00 if above $1" })).toEqual([]);
    expect(strikesOf({ floor_strike: 59999.99, name: "Target Price: $12,345" })).toEqual([{ price: 59999.99, title: "strike" }]);

    const pts: Candle[] = [
      { t: 100, open: 10, high: 10, low: 10, close: 10 },
      { t: 110, open: 14, high: 14, low: 14, close: 14 },
      { t: 114, open: 12, high: 12, low: 12, close: 12 },
      { t: 120, open: 15, high: 15, low: 15, close: 15 },
    ];
    expect(coinCandles(pts, 15)).toEqual([
      { t: 105, open: 10, high: 10, low: 10, close: 10 },
      { t: 120, open: 14, high: 14, low: 12, close: 12 },
      { t: 135, open: 15, high: 15, low: 15, close: 15 },
    ]);

    drawn.length = 0;
    const kc = mountKChart(document.createElement("div"), pts, true, String, 0, [], [{ price: 13.5, title: "target" }]);
    expect(drawn[drawn.length - 1].kind).toBe("candles");
    expect(drawn[drawn.length - 1].lines).toEqual([
      { price: 13.5, title: "target", color: "#ffb000", lineWidth: 2, lineStyle: 2, axisLabelVisible: true },
    ]);
    kc.dispose();
  });

  it("15m BTC prediction shows live target banner, Coin zoom & CANDLES with target line, local news brief, and 15M slices 4h", async () => {
    const T15 = "KXBTC15M-26DEC192315-15";
    const M15 = {
      ...MARKET,
      ticker: T15,
      event_ticker: "KXBTC15M-26DEC192315",
      name: "BTC price up in next 15 mins?: Target Price: $46,458.99",
      outcome: "Target Price: $46,458.99",
      floor_strike: null,
      cap_strike: null,
      rules: ["Settles on CF Benchmarks' Bitcoin Real-Time Index (BRTI)."],
      open_ts: NOW - 600,
    };
    const pts = Array.from({ length: 40 }, (_, i) => [NOW - 600 + i * 15, 46450 + (i % 5) * 5]);
    const hCandles = [
      { t: NOW - 3000, open: 40, high: 45, low: 39, close: 44 },
      { t: NOW - 300, open: 44, high: 48, low: 43, close: 47 },
    ];
    const { root, calls } = await opened({
      "/api/kalshi/search": { markets: [{ ticker: T15, name: M15.name, yes_bid: 50, yes_ask: 52 }] },
      "/api/kalshi/market": M15,
      "/api/kalshi/history": (p: string) => ({ ...history(p), ticker: T15, candles: hCandles }),
      "/api/kalshi/book": { ...BOOK, ticker: T15 },
      "/api/kalshi/index": { ticker: T15, site: "demo", id: "BRTI", points: pts, since: NOW - 600, src: "c" },
      "/api/news": {
        items: [
          { headline: "Bitcoin rallies past key resistance", source: "Desk", published_at: "2026-12-19T23:00:00Z", link: "https://example.com/btc" },
          { headline: "Retail sales update for Q4", source: "Desk", published_at: "2026-12-19T22:00:00Z", link: "https://example.com/ret" },
        ],
      },
    });
    button(root, M15.name).click();
    await settle();
    await settle();
    expect(root.querySelector(".k-target-bar")?.textContent).toContain("Target $46,458.99");
    expect(root.querySelector(".k-target-bar")?.textContent).toMatch(/(ABOVE|BELOW) TARGET/);
    expect(root.querySelector(".k-brief")?.textContent).toContain("Bitcoin 15-Min Up/Down");
    expect(root.querySelector(".k-news-mini")?.textContent).toContain("Bitcoin rallies past key resistance");
    expect(root.querySelector(".k-news-mini")?.textContent).not.toContain("Retail sales update for Q4");
    expect(button(root, "15M").closest("[hidden]")).toBeTruthy();

    // Switch Coin view to CANDLES + 5m zoom -> target line drawn on CandlestickSeries
    const coinBar = root.querySelector(".k-coin-bar") as HTMLElement;
    expect(coinBar.hidden).toBe(false);
    button(coinBar, "5m").click();
    button(coinBar, "CANDLES").click();
    const coinCandleSeries = drawn[drawn.length - 1];
    expect(coinCandleSeries.kind).toBe("candles");
    expect(coinCandleSeries.lines.map((l) => [l.price, l.title])).toEqual([[46458.99, "target"]]);
    expect(coinCandleSeries.data.length).toBeGreaterThan(0);

    // Market view 15M requests range=4h from backend and slices client-side to past 15 minutes
    button(root, "Market").click();
    await settle();
    expect(drawn[drawn.length - 1].lines.some((l) => l.title === "50¢ even")).toBe(true);
    button(root, "15M").click();
    await settle();
    const h15 = calls.filter((c) => c.path.startsWith("/api/kalshi/history"));
    expect(h15[h15.length - 1].path).toContain("range=4h");
    expect(drawn[drawn.length - 1].data).toHaveLength(1);
    expect(drawn[drawn.length - 1].data[0].value).toBe(47);
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    root.remove();
  });

  it("fractional perp shows plain-English brief, implied spot, ref price line, and local headlines", async () => {
    const P = { ticker: "KXBTCPERP1", title: ".0001 BTC", underlying: "BRTI", open: true, price: 4.6875, bid: 4.68, ask: 4.69, reference_price: 4.69, leverage: 5, funding: { rate: 0.0002 }, volume_24h_usd: 2_900_000 };
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/perps/market": { ...P, site: "demo", src: "pm" },
      "/api/kalshi/perps/history": { ticker: "KXBTCPERP1", site: "demo", candles: [{ t: NOW_M - 300, open: 4.6, high: 4.7, low: 4.58, close: 4.6875 }], src: "ph" },
      "/api/kalshi/perps/prices": { site: "demo", markets: [P], read_at: "2026-12-19T23:00:05Z" },
      "/api/kalshi/perps": { site: "demo", enabled: true, markets: [P], markets_total: 1, markets_src: "m", balances: null, positions: [], read_at: "2026-12-19T23:00:00Z" },
      "/api/news": { items: [{ headline: "BTC perpetual volume jumps", source: "Wire", published_at: "2026-12-19T22:55:00Z", link: "https://example.com/btcperp" }] },
      "/api/kalshi": { ...VIEW, positions: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    button(root, "PERPS").click();
    await settle();
    expect(root.querySelector('tr[data-perp="KXBTCPERP1"]')?.textContent).toContain("0.0001 BTC · KXBTCPERP1");
    button(root, "Bitcoin Perpetual").click();
    await settle();
    await settle();
    const brief = root.querySelector(".k-perp .k-brief")?.textContent ?? "";
    expect(brief).toContain("Contract unit: 0.0001 BTC");
    expect(brief).toContain("$46,875.00");
    expect(brief).toContain("Positive funding (longs pay shorts)");
    expect(brief).toContain("BTC perpetual volume jumps");
    expect(drawn[drawn.length - 1].lines.some((l) => l.title === "ref" && l.price === 4.69)).toBe(true);
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    root.remove();
  });

  it("predictions cockpit shows YES/NO split bar, click-to-fill book, quick size presets, and bottom dock", async () => {
    const { root, pick } = await opened({});
    await pick();
    expect(root.querySelector(".k-split-bar")).not.toBeNull();
    expect(root.querySelector(".k-pred-dock")).not.toBeNull();
    expect(root.querySelector(".k-pred-dock")?.textContent).toContain("Positions");
    expect(root.querySelector(".k-pred-dock")?.textContent).toContain("Working orders");
    expect(root.querySelector(".k-pred-dock")?.textContent).toContain("Limits");
    // Quick size preset sets Count
    const q10 = [...root.querySelectorAll(".k-quick-sz button")].find((b) => b.textContent === "10") as HTMLButtonElement;
    q10.click();
    expect(box(root, "Count").value).toBe("10");
    // Click NO bid price cell in book fills Limit & switches side to NO
    const noCell = root.querySelector(".k-book tbody tr td.k-b-ask.k-book-click") as HTMLElement;
    expect(noCell).not.toBeNull();
    noCell.click();
    expect(box(root, "Limit ¢").value).toBe("57");
    expect(root.querySelector(".k-cost")?.textContent).toContain("$5.70");
    root.remove();
  });

  it("authoritative contract_size overrides stale Demo titles and drives dual contract + spot pricing", async () => {
    const eth = perpDisplay({ ticker: "KXETHPERP1", title: ".01 ETH", underlying: "ETHUSD_RTI", price: 1.5634, contract_size: 0.001, underlying_multiplier: 1 });
    expect(eth.unitLabel).toBe("0.001 ETH");
    expect(eth.contractSize).toBe(0.001);
    expect(eth.spotPrice).toBeCloseTo(1563.4, 2);
    expect(eth.description).toContain("Each contract = 0.001 ETH (≈ $1,563.40 per Ethereum).");

    const asml = perpDisplay({ ticker: "KXASMLPERP1", title: "ASMLPERP", underlying: "ASML", price: 28.648, contract_size: 0.02, underlying_multiplier: 1 });
    expect(asml.unitLabel).toBe("0.02 share");
    expect(asml.spotPrice).toBeCloseTo(1432.4, 2);

    const xrp = perpDisplay({ ticker: "KXXRPPERP1", title: "10 XRP", underlying: "XRPUSD_RTI", price: 0.7816, contract_size: 1, underlying_multiplier: 1 });
    expect(xrp.unitLabel).toBe("1 XRP");
    expect(xrp.spotPrice).toBeNull();
    expect(xrp.description).toContain("1:1 spot");

    const P = { ticker: "KXETHPERP1", title: ".01 ETH", underlying: "ETHUSD_RTI", open: true, price: 1.5634, bid: 1.56, ask: 1.565, contract_size: 0.001, underlying_multiplier: 1, leverage: 3.2, funding: { rate: 0.0001 }, volume_24h_usd: 824_000 };
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/perps/market": { ...P, site: "demo", src: "pm" },
      "/api/kalshi/perps/history": { ticker: "KXETHPERP1", site: "demo", candles: [{ t: NOW_M - 300, open: 1.55, high: 1.57, low: 1.54, close: 1.5634 }], src: "ph" },
      "/api/kalshi/perps/prices": { site: "demo", markets: [P], read_at: "2026-12-19T23:00:05Z" },
      "/api/kalshi/perps": { site: "demo", enabled: true, markets: [P], markets_total: 1, markets_src: "m", balances: null, positions: [], read_at: "2026-12-19T23:00:00Z" },
      "/api/kalshi": { ...VIEW, positions: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    button(root, "PERPS").click();
    await settle();
    const row = root.querySelector('tr[data-perp="KXETHPERP1"]') as HTMLElement;
    expect(row.getAttribute("data-csize")).toBe("0.001");
    expect(row.querySelector('[data-k="spot"]')?.textContent).toBe("≈ $1,563.40");
    expect(row.textContent).toContain("0.001 ETH · KXETHPERP1");
    button(root, "Ethereum Perpetual").click();
    await settle();
    await settle();
    expect(root.querySelector(".k-perp .k-spot-equiv")?.textContent).toBe(" ≈ $1,563.40 / Ethereum");
    expect(root.querySelector(".k-kpi-strip")?.textContent).toContain("Spot Equiv$1,563.40per Ethereum (0.001 ETH)");
    expect(root.querySelector(".k-list")?.textContent).toContain("Contract size 0.001 ETH");
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    root.remove();
  });

  it("padCoinWindow gives distinct x-axis spans when fewer live ticks are buffered than the selected window", () => {
    const pts: Candle[] = [
      { t: NOW - 120, open: 47100, high: 47100, low: 47100, close: 47100 },
      { t: NOW, open: 47150, high: 47150, low: 47150, close: 47150 },
    ];
    const p5 = padCoinWindow(pts, 300, 15);
    const p15 = padCoinWindow(pts, 900, 30);
    const p30 = padCoinWindow(pts, 1800, 60);
    expect(p5[0].t).toBe(NOW - 300);
    expect(p5[0].gap).toBe(true);
    expect(p15[0].t).toBe(NOW - 900);
    expect(p30[0].t).toBe(NOW - 1800);
    expect(padCoinWindow(pts, 60, 5)).toBe(pts);
  });

  it("Coin zoom buttons produce distinct time spans with only 2m buffered, show heard badge, update in place, and default <15m market to 15M", async () => {
    const T15 = "KXBTC15M-26DEC200900-00";
    const M15 = {
      ...MARKET,
      ticker: T15,
      event_ticker: "KXBTC15M-26DEC200900",
      name: "BTC price up in next 15 mins?: Target Price: $47,131.15",
      outcome: "Target Price: $47,131.15",
      floor_strike: 47131.15,
      cap_strike: null,
      rules: ["Settles on CF Benchmarks' Bitcoin Real-Time Index (BRTI)."],
      open_ts: NOW - 300,
    };
    const pts = Array.from({ length: 13 }, (_, i) => [NOW - 120 + i * 10, 47120 + i * 4]);
    const { root } = await opened({
      "/api/kalshi/search": { markets: [{ ticker: T15, name: M15.name, yes_bid: 65, yes_ask: 66 }] },
      "/api/kalshi/market": M15,
      "/api/kalshi/history": (p: string) => ({ ...history(p), ticker: T15, candles: [{ t: NOW - 120, open: 55, high: 66, low: 54, close: 65 }] }),
      "/api/kalshi/book": { ...BOOK, ticker: T15 },
      "/api/kalshi/index": { ticker: T15, site: "demo", id: "BRTI", points: pts, since: NOW - 120, src: "c" },
    });
    button(root, M15.name).click();
    await settle();
    await settle();
    const coinBar = root.querySelector(".k-coin-bar") as HTMLElement;
    expect(coinBar.querySelector(".k-coin-heard")?.textContent).toBe("2m heard");

    const spanNow = () => {
      const d = drawn[drawn.length - 1].data;
      return d[d.length - 1].time - d[0].time;
    };
    const lineSpans: number[] = [];
    for (const label of ["1m", "5m", "15m", "30m", "All"]) {
      button(coinBar, label).click();
      lineSpans.push(spanNow());
    }
    expect(lineSpans).toEqual([60, 300, 900, 1800, 120]);

    button(coinBar, "CANDLES").click();
    const candleSpans: number[] = [];
    for (const label of ["1m", "5m", "15m", "30m"]) {
      button(coinBar, label).click();
      candleSpans.push(spanNow());
    }
    expect(candleSpans[0]).toBeLessThan(candleSpans[1]);
    expect(candleSpans[1]).toBeLessThan(candleSpans[2]);
    expect(candleSpans[2]).toBeLessThan(candleSpans[3]);

    // Live tick on 5m updates in place via kc.set without tearing down/recreating the chart
    button(coinBar, "5m").click();
    const beforeTicks = drawn.length;
    last().on.prices({
      data: JSON.stringify({
        site: "demo",
        quotes: {},
        index: { BRTI: { value: 47210, at: new Date((NOW + 10) * 1000).toISOString(), live: true } },
        read_at: new Date((NOW + 10) * 1000).toISOString(),
      }),
    });
    expect(drawn.length).toBe(beforeTicks);

    // Market view on 5-minute-old market defaults to 15M (pressed), not missing 4h
    button(root, "Market").click();
    await settle();
    expect(button(root, "15M").getAttribute("aria-pressed")).toBe("true");
    root.remove();
  });
});
