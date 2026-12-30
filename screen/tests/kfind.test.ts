import { afterEach, describe, expect, it, vi } from "vitest";

const drawn: { data: any[]; lines: any[] }[] = [];
vi.mock("lightweight-charts", () => ({
  ColorType: { Solid: "solid" },
  LineSeries: "line",
  CandlestickSeries: "candles",
  HistogramSeries: "histogram",
  createChart: () => ({
    addSeries: () => {
      const s = { data: [] as any[], lines: [] as any[] };
      drawn.push(s);
      return { setData: (d: any[]) => (s.data = d), update: () => {}, createPriceLine: (o: any) => s.lines.push(o) };
    },
    timeScale: () => ({ fitContent: () => {} }),
    remove: () => {},
  }),
}));

import { kalshiPage } from "../src/kalshi";
import { RECENT_KEY, STARS_KEY, WATCH_KEY, isStrikeChain, narrowed, readKept, seriesOf, soonest, switchesFor, type Series } from "../src/kfind";

import { isPick, pickOf, type Handler } from "./kpick";

function answer(by: Record<string, Handler>) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string) => {
    calls.push(path);
    if (isPick(path)) {
      const out = await pickOf(by, path);
      return new Response(JSON.stringify(out), { status: out && typeof out === "object" && "error" in out ? 502 : 200 });
    }
    const key = Object.keys(by).find((k) => path.startsWith(k));
    const v = key ? by[key] : { error: "no such endpoint" };
    const out: any = await (typeof v === "function" ? (v as (p: string) => unknown)(path) : v);
    return new Response(JSON.stringify(out), { status: !key ? 404 : out && typeof out === "object" && "error" in out ? 502 : 200 });
  });
  return calls;
}

const settle = async () => {
  for (let i = 0; i < 8; i++) await (vi.isFakeTimers() ? vi.advanceTimersByTimeAsync(0) : new Promise((r) => setTimeout(r, 0)));
};

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  drawn.length = 0;
  localStorage.clear();
  document.body.innerHTML = "";
});

const SRC = "Kalshi Demo site, ";
const NOW = Date.now();
const soon = (mins: number) => new Date(NOW + mins * 60_000).toISOString();
const S = (ticker: string, title: string, frequency: string, every: string, tags: string[], category = "Crypto") => ({ ticker, title, frequency, every, tags, category, volume: 1, recurring: ["fifteen_min", "hourly", "daily"].includes(frequency) });
const CRYPTO = [
  S("KXBTC15M", "Bitcoin price up down", "fifteen_min", "15 min", ["BTC", "15 min"]),
  S("KXETH15M", "ETH 15M price up down", "fifteen_min", "15 min", ["ETH", "15 min"]),
  S("KXBTCD", "Bitcoin price Above/below", "hourly", "hourly", ["Crypto", "Hourly", "Bitcoin"]),
  S("KXETHD", "Ethereum price Above/below", "hourly", "hourly", ["Crypto", "Hourly", "Ethereum"]),
  S("KXBTCMAX150", "Bitcoin above 150k this year", "annual", "yearly", ["BTC"]),
  S("KXSOLMON", "Solana <b>monthly</b>", "monthly", "monthly", ["SOL"]),
];
const GOLD15 = S("KXGOLD15M", "Gold 15-minute", "fifteen_min", "15 min", ["Metals"], "Commodities");
const GOLDD = S("KXGOLDD", "Gold Daily", "daily", "daily", ["Gold", "Metals"], "Commodities");
const market = (ticker: string, event: string, outcome: string, closes: number, bid = 37, ask = 38) => ({
  ticker,
  event_ticker: event,
  name: `${outcome}`,
  outcome,
  status: "active",
  yes_bid: bid,
  yes_ask: ask,
  last: bid,
  volume: 660,
  volume_24h: 660,
  close_time: soon(closes),
  exchange_index: 0,
  no_cash: false,
});
const fifteen = (series: string, title: string) => ({
  site: "demo",
  series_ticker: series,
  series: [...CRYPTO, GOLD15].find((s) => s.ticker === series),
  events: [{ event_ticker: `${series}-26NOV292000`, title, sub_title: "Nov 29 - 7:45PM EST to 8:00PM EST", more: 0, markets: [market(`${series}-26NOV292000-00`, `${series}-26NOV292000`, "Target Price: $59,962.57", 10)] }],
  cursor: "",
  src: `${SRC}GET /events?status=open&series_ticker=${series}&with_nested_markets=true`,
});
const MARKETS: Record<string, unknown> = {
  KXBTC15M: fifteen("KXBTC15M", "BTC 15 min · $59,962.57 target"),
  KXETH15M: fifteen("KXETH15M", "ETH 15 min · $1,655.40 target"),
  KXGOLD15M: fifteen("KXGOLD15M", "Gold 15 min · $3,679.55 target"),
  KXBTCD: {
    site: "demo",
    series: CRYPTO[2],
    events: [
      { event_ticker: "KXBTCD-26NOV2921", title: "BTC price today at 9pm EST?", sub_title: "On Nov 29, 2026 at 9pm EST", more: 158, markets: [market("KXBTCD-26NOV2921-T59999.99", "KXBTCD-26NOV2921", "$60,000 or above", 70, 44, 46), market("KXBTCD-26NOV2921-T60249.99", "KXBTCD-26NOV2921", "$60,250 or above", 70, 30, 32)] },
    ],
    cursor: "",
    src: `${SRC}GET /events?status=open&series_ticker=KXBTCD&with_nested_markets=true`,
  },
  KXGOLDD: { site: "demo", series: GOLDD, events: [], cursor: "", src: "s" },
};
const seriesOfMarkets = (path: string) => MARKETS[new URL(path, "http://x").searchParams.get("series") ?? ""] ?? { error: "Kalshi answered HTTP 404" };
const SEARCH: Record<string, any> = {
  gold: [GOLD15, GOLDD],
  "btc 15": [CRYPTO[0]],
  "bitcoin 15 min": [CRYPTO[0]],
  KXGOLD15M: [GOLD15],
  eth: [CRYPTO[1], CRYPTO[3]],
};
const search = (path: string) => {
  const q = new URL(path, "http://x").searchParams.get("q") ?? "";
  return {
    site: "demo",
    series: SEARCH[q] ?? [],
    series_count: (SEARCH[q] ?? []).length,
    series_src: `${SRC}GET /series?category=… for each category of GET /search/tags_by_categories, kept an hour`,
    markets: q === "miami" ? [{ ticker: "KXNBAGAME-26NOV29MIACLE-MIA", name: "Miami at Cleveland Winner?: Miami", yes_bid: 41, yes_ask: 43 }] : [],
    looked: "Looked at the 5,000 newest of Kalshi's open markets; any older one is not looked at.",
    src: `${SRC}GET /markets (open markets, newest first, matched by words here)`,
  };
};
const picked = (path: string) => {
  const t = new URL(path, "http://x").searchParams.get("ticker") ?? "";
  const all = Object.values(MARKETS).flatMap((m: any) => m.events.flatMap((e: any) => e.markets));
  const m = all.find((x: any) => x.ticker === t) ?? { ticker: t, name: t, event_ticker: "", status: "active", close_time: soon(60) };
  return { ...m, no_bid: 62, no_ask: 63, rules: [], site: "demo", src: `${SRC}GET /markets/${t}`, read_at: "2026-11-29T14:00:00Z" };
};
const VIEW = { set: true, site: "demo", balance: "$1,000.00", positions: [], orders: [], limits: { per_order_cents: 1000, total_cents: 5000, daily_loss_cents: 2000 }, mine: [], stops: [], read_at: "2026-11-29T14:00:00Z" };
const BASE: Record<string, Handler> = {
  "/api/kalshi/prices": { quotes: {}, index: {} },
  "/api/kalshi/finder/categories": {
    site: "demo",
    categories: [
      { name: "AI", tags: [] },
      { name: "Commodities", tags: ["Metals", "Gold"] },
      { name: "Crypto", tags: ["BTC", "15 min", "Hourly", "ETH", "SOL"] },
    ],
    src: `${SRC}GET /search/tags_by_categories, in Kalshi's order, kept an hour`,
  },
  "/api/kalshi/finder/series": (path: string) => {
    const c = new URL(path, "http://x").searchParams.get("category");
    return { site: "demo", category: c, series: c === "Crypto" ? CRYPTO : c === "Commodities" ? [GOLD15, GOLDD] : [], by_tags: false, src: `${SRC}GET /series?category=${c}&include_volume=true, kept an hour` };
  },
  "/api/kalshi/finder/markets": seriesOfMarkets,
  "/api/kalshi/search": search,
  "/api/kalshi/market": picked,
  "/api/kalshi/event": { error: "no title" },
  "/api/kalshi/history": { ticker: "", site: "demo", basis: null, candles: [] },
  "/api/kalshi/book": { site: "demo", book: null },
};

async function opened(by: Record<string, Handler> = {}) {
  const { "/api/kalshi": view = VIEW, ...rest } = by;
  const calls = answer({ ...BASE, ...rest, "/api/kalshi": view });
  const root = document.createElement("div");
  document.body.appendChild(root);
  await kalshiPage(root);
  await settle();
  const panel = () => root.querySelector(".kf")!.closest("section") as HTMLElement;
  const tap = async (name: string, within: HTMLElement = panel()) => {
    const b = [...within.querySelectorAll("button")].find((x) => x.textContent === name) as HTMLButtonElement | undefined;
    if (!b) throw new Error(`no button ${name}: ${within.textContent}`);
    b.click();
    await settle();
  };
  const box = root.querySelector('input[aria-label="Find a market by words or ticker"]') as HTMLInputElement;
  const type = async (q: string) => {
    box.value = q;
    box.dispatchEvent(new Event("input"));
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
  };
  const crumb = () => panel().querySelector(".kf-crumb")!.textContent;
  const reads = (start: string) => calls.filter((c) => c.startsWith(start));
  return { root, calls, panel, tap, type, box, crumb, reads };
}

describe("Kalshi market finder", () => {
  it("browses a category, its switches and a series' open markets, with a crumb that goes back", async () => {
    const { panel, tap, crumb, reads } = await opened();
    expect([...panel().querySelectorAll(".kf-row:not(.kf-chips) > button")].map((b) => b.textContent)).toEqual(["AI", "Commodities", "Crypto"]);
    expect(panel().querySelector(".kf-row .hint-tip")!.textContent).toContain("GET /search/tags_by_categories");
    await tap("Crypto");
    expect(crumb()).toBe("All › Crypto");
    const switches = [...panel().querySelectorAll(".kf-row:not(.kf-chips) > button")].map((b) => b.textContent);
    expect(switches).toEqual(["15 min", "hourly", "monthly", "yearly", "BTC", "ETH", "SOL"]);
    expect(panel().querySelectorAll(".kf-s")).toHaveLength(6);
    await tap("15 min");
    expect(crumb()).toBe("All › Crypto › 15 min");
    expect([...panel().querySelectorAll(".kf-s .kf-name")].map((b) => b.textContent)).toEqual(["Bitcoin price up down", "ETH 15M price up down"]);
    const before = reads("/api/kalshi/finder").length;
    const narrow = panel().querySelector('input[aria-label="Narrow the list"]') as HTMLInputElement;
    narrow.value = "eth";
    narrow.dispatchEvent(new Event("input"));
    expect([...panel().querySelectorAll(".kf-s .kf-name")].map((b) => b.textContent)).toEqual(["ETH 15M price up down"]);
    expect(reads("/api/kalshi/finder").length).toBe(before);
    await tap("ETH 15M price up down");
    expect(crumb()).toBe("All › Crypto › 15 min › ETH 15M price up down");
    expect(panel().textContent).toContain("ETH 15 min · $1,655.40 target");
    expect(panel().textContent).toContain("Nov 29 - 7:45PM EST to 8:00PM EST");
    const row = panel().querySelector("tr[data-ticker='KXETH15M-26NOV292000-00']") as HTMLElement;
    expect(row.textContent).toBe("☆Target Price: $59,962.57Ethereum 15-Min Up/Down · closes in 9 min · KXETH15M-26NOV292000-0037¢—660");
    await tap("15 min", panel().querySelector(".kf-crumb") as HTMLElement);
    expect(crumb()).toBe("All › Crypto › 15 min");
    await tap("All", panel().querySelector(".kf-crumb") as HTMLElement);
    expect(crumb()).toBe("");
    await tap("Crypto");
    await tap("Bitcoin price Above/below");
    expect(panel().textContent).toContain("2 of 160 shown: the most traded");
  });

  it("gold, btc 15, bitcoin 15 min, KXGOLD15M and eth each reach an open 15-minute market in two taps", async () => {
    for (const [q, series, title] of [
      ["gold", "KXGOLD15M", "Gold 15-minute"],
      ["btc 15", "KXBTC15M", "Bitcoin price up down"],
      ["bitcoin 15 min", "KXBTC15M", "Bitcoin price up down"],
      ["KXGOLD15M", "KXGOLD15M", "Gold 15-minute"],
      ["eth", "KXETH15M", "ETH 15M price up down"],
    ]) {
      const { panel, tap, type, calls } = await opened();
      await type(q);
      expect(panel().querySelector(".kf-s .kf-name")!.textContent).toBe(title);
      await tap(title);
      await tap("Target Price: $59,962.57");
      expect(calls.filter((c) => c.startsWith("/api/kalshi/pick?")).pop()).toBe(`/api/kalshi/pick?ticker=${series}-26NOV292000-00`);
      document.body.innerHTML = "";
    }
  });

  it("the search lists series first, then markets, and says how much of Kalshi it looked at", async () => {
    const { panel, type, tap, calls } = await opened();
    await type("miami");
    expect(panel().textContent).toContain("Looked at the 5,000 newest of Kalshi's open markets; any older one is not looked at.");
    await tap("Miami at Cleveland Winner?: Miami");
    expect(calls).toContain("/api/kalshi/pick?ticker=KXNBAGAME-26NOV29MIACLE-MIA");
    await type("gold");
    const text = panel().textContent ?? "";
    expect(text.indexOf("Series")).toBeLessThan(text.indexOf("Markets"));
  });

  it("a pick from the finder asks for and fills the ticket exactly as a search pick does", async () => {
    const T = "KXGOLD15M-26NOV292000-00";
    const one = await opened({ "/api/kalshi/search": { site: "demo", markets: [{ ticker: T, name: "Target Price: $59,962.57", yes_bid: 37, yes_ask: 38 }] } });
    const limit = (root: HTMLElement) => (root.querySelector('input[aria-label="Limit ¢"]') as HTMLInputElement).value;
    const stop = (root: HTMLElement) => (root.querySelector('input[aria-label="Stop ¢"]') as HTMLInputElement).value;
    await one.type("anything");
    const mark = one.calls.length;
    await one.tap("Target Price: $59,962.57");
    const bySearch = one.calls.slice(mark).filter((c) => !c.startsWith("/api/kalshi/prices"));
    const ticket1 = [limit(one.root), stop(one.root), one.root.querySelector(".k-kind")!.textContent, one.root.querySelector(".k-quote")!.textContent];
    document.body.innerHTML = "";
    const two = await opened();
    await two.tap("Commodities");
    await two.tap("Gold 15-minute");
    const mark2 = two.calls.length;
    await two.tap("Target Price: $59,962.57");
    const byFinder = two.calls.slice(mark2).filter((c) => !c.startsWith("/api/kalshi/prices"));
    expect(byFinder).toEqual(bySearch);
    expect(byFinder[0]).toBe(`/api/kalshi/pick?ticker=${T}`);
    expect([limit(two.root), stop(two.root), two.root.querySelector(".k-kind")!.textContent, two.root.querySelector(".k-quote")!.textContent]).toEqual(ticket1);
  });

  it("names with markup are shown as text, never as HTML", async () => {
    const bad = `<img src=x onerror="alert(1)">`;
    const { panel, tap, root } = await opened({
      "/api/kalshi/finder/categories": { site: "demo", categories: [{ name: `Crypto${bad}`, tags: [`<i>tag</i>`] }], src: "s" },
      "/api/kalshi/finder/series": { site: "demo", series: [S("KXX", `Solana <b>monthly</b>${bad}`, "monthly", "monthly", ["<i>tag</i>"])], src: "s" },
      "/api/kalshi/finder/markets": { site: "demo", series: null, events: [{ event_ticker: "KXX-1", title: `<b>event</b>`, sub_title: bad, markets: [market("KXX-1-A", "KXX-1", `<script>x</script>`, 30)] }], cursor: "", src: "s" },
    });
    await tap(`Crypto${bad}`);
    expect(panel().textContent).toContain("<i>tag</i>");
    await tap(`Solana <b>monthly</b>${bad}`);
    expect(panel().textContent).toContain("<b>event</b>");
    expect(panel().textContent).toContain("<script>x</script>");
    expect(root.querySelectorAll("img, b, i, script").length).toBe(0);
  });

  it("a late answer for a category, series or search no longer shown is dropped", async () => {
    let release: (v: unknown) => void = () => {};
    const slow = new Promise((r) => (release = r));
    const { panel, tap, crumb } = await opened({
      "/api/kalshi/finder/series": (path: string) => {
        const c = new URL(path, "http://x").searchParams.get("category");
        if (c === "AI") return slow.then(() => ({ site: "demo", series: [S("KXLATE", "Late series", "weekly", "weekly", [])], src: "s" }));
        return { site: "demo", series: [GOLD15], src: "s" };
      },
    });
    await tap("AI");
    await tap("All", panel().querySelector(".kf-crumb") as HTMLElement);
    await tap("Commodities");
    release(null);
    await settle();
    expect(crumb()).toBe("All › Commodities");
    expect(panel().textContent).toContain("Gold 15-minute");
    expect(panel().textContent).not.toContain("Late series");
  });

  it("a list read for another site is never shown", async () => {
    const { panel, tap } = await opened({ "/api/kalshi/finder/series": { site: "live", series: [GOLD15], src: "s" } });
    await tap("Commodities");
    expect(panel().textContent).not.toContain("Gold 15-minute");
    expect(panel().textContent).toContain("Read for another site than this page shows: Refresh.");
  });

  it("a series read that fails says so in one line and the search box still works", async () => {
    const { panel, tap, type } = await opened({
      "/api/kalshi/finder/series": { error: "Kalshi had a problem on its side (HTTP 500); try again later" },
      "/api/kalshi/search": { site: "demo", series: [], series_note: "Kalshi's series list could not be read: Kalshi had a problem on its side (HTTP 500); try again later", markets: [{ ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63 }], src: "s" },
    });
    await tap("Crypto");
    expect(panel().querySelectorAll(".note.bad")).toHaveLength(1);
    expect(panel().textContent).toContain("Kalshi's series could not be read: Kalshi had a problem on its side (HTTP 500)");
    await type("fed");
    expect(panel().querySelectorAll(".note.bad")).toHaveLength(1);
    expect(panel().querySelector("tr[data-ticker=KXFED]")).not.toBeNull();
  });

  it("a series with nothing open says so in one line", async () => {
    const { panel, tap } = await opened();
    await tap("Commodities");
    await tap("Gold Daily");
    expect(panel().textContent).toContain("No open market in this series.");
  });

  it("a starred series is kept on this device and a recurring one opens its market that closes soonest", async () => {
    const { panel, tap, root, calls } = await opened();
    await tap("Commodities");
    (panel().querySelector('button[aria-label="Keep Gold 15-minute"]') as HTMLButtonElement).click();
    expect(readKept(`${STARS_KEY}.demo`).map((s) => s.ticker)).toEqual(["KXGOLD15M"]);
    expect(panel().querySelector(".kf-kept")!.textContent).toBe("★ Gold 15-minute");
    root.remove();
    const two = await opened();
    await two.tap("★ Gold 15-minute");
    expect(two.calls.filter((c) => c.startsWith("/api/kalshi/pick?")).pop()).toBe("/api/kalshi/pick?ticker=KXGOLD15M-26NOV292000-00");
    expect(calls.length).toBeGreaterThan(0);
  });

  it("a change of the site in use clears the lists, the crumb, the results and the ticket at once, says which site, and keeps stars per site", async () => {
    let live = false;
    const site = () => (live ? "live" : "demo");
    const { panel, tap, type, box, root, crumb } = await opened({
      "/api/kalshi/prices": () => ({ quotes: {}, index: {}, site_in_use: site() }),
      "/api/kalshi/finder/categories": () => ({ ...(BASE["/api/kalshi/finder/categories"] as any), site: site() }),
      "/api/kalshi/site": () => ({ site: site(), state: "ok" }),
      "/api/kalshi": () => ({ ...VIEW, site: site() }),
    });
    await tap("Commodities");
    (panel().querySelector('button[aria-label="Keep Gold 15-minute"]') as HTMLButtonElement).click();
    await type("gold");
    await tap("Gold 15-minute");
    expect(panel().querySelectorAll("tr[data-ticker]").length).toBeGreaterThan(0);
    live = true;
    await tap("Target Price: $59,962.57");
    await settle();
    expect(panel().querySelector(".note.warn")!.textContent).toBe("Cleared: the site in use is now Live.");
    expect(crumb()).toBe("");
    expect(box.value).toBe("");
    expect(panel().querySelectorAll("tr[data-ticker], .kf-s").length).toBe(0);
    expect(panel().querySelector(".kf-kept")!.textContent).not.toContain("Gold");
    expect(readKept(`${STARS_KEY}.demo`).map((s) => s.ticker)).toEqual(["KXGOLD15M"]);
    expect(readKept(`${STARS_KEY}.live`)).toEqual([]);
    expect(root.textContent).toContain("Ticket · pick a market");
    expect((root.querySelector('input[aria-label="Limit ¢"]') as HTMLInputElement).value).toBe("");
    expect((root.querySelector('input[aria-label="Stop ¢"]') as HTMLInputElement).value).toBe("");
    const preview = [...root.querySelectorAll("button")].find((b) => b.textContent === "Preview") as HTMLButtonElement;
    preview.click();
    await settle();
    expect(root.textContent).toContain("Pick a market first.");
    expect([...panel().querySelectorAll(".kf-row:not(.kf-chips) > button")].map((b) => b.textContent)).toEqual(["AI", "Commodities", "Crypto"]);
  });

  it("says on the list, where it applies, which series cannot be listed and how many", async () => {
    const edge = "185 series in Sports have no tag, so they cannot be listed.";
    const { panel, tap, type } = await opened({
      "/api/kalshi/finder/series": (path: string) => {
        const c = new URL(path, "http://x").searchParams.get("category");
        return { site: "demo", category: c, series: c === "Crypto" ? CRYPTO : [], by_tags: c === "Crypto", edge: c === "Crypto" ? edge : null, src: "s" };
      },
      "/api/kalshi/search": (path: string) => ({ ...search(path), series_edges: edge }),
    });
    await tap("Commodities");
    expect(panel().querySelector(".kf-edge")).toBeNull();
    await tap("All", panel().querySelector(".kf-crumb") as HTMLElement);
    await tap("Crypto");
    expect(panel().querySelector(".kf-edge")!.textContent).toBe(edge);
    await type("gold");
    expect(panel().querySelector(".kf-edge")!.textContent).toBe(edge);
  });

  it("Watch shows series kept before it without starring again, and a recurring row opens the market open now", async () => {
    localStorage.setItem(`${STARS_KEY}.demo`, JSON.stringify([GOLD15]));
    const PV = { ok: true, preview: { words: "BUY 1 YES resting at 43¢", opening: true, cost_cents: 43, fee_cents: 2, most_loss_cents: 45, pays_cents: 100, per_order_left_cents: 960, total_left_cents: 4960, daily_left_cents: 2000 }, src: "s" };
    const { panel, tap, type, calls, root } = await opened({ "/api/kalshi/preview": PV });
    const press = (name: string) => ([...root.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement).click();
    await type("miami");
    await tap("Miami at Cleveland Winner?: Miami");
    (root.querySelector('input[aria-label="Limit ¢"]') as HTMLInputElement).value = "43";
    press("Preview");
    await settle();
    expect(root.textContent).toContain("BUY 1 YES resting at 43¢");
    await type("");
    await tap("Watch");
    expect(panel().querySelector('.kf-chips button[aria-pressed="true"]')!.textContent).toBe("Watch");
    expect(panel().textContent).toContain("Open now");
    await tap("Gold 15-minute · Target Price: $59,962.57");
    expect(calls.filter((c) => c.startsWith("/api/kalshi/pick?")).pop()).toBe("/api/kalshi/pick?ticker=KXGOLD15M-26NOV292000-00");
    expect(root.textContent).not.toContain("BUY 1 YES resting at 43¢");
    root.remove();
  });

  it("a watched market is kept in this browser per site, its row carries nothing a ticket could take, and Live's Watch is its own", async () => {
    let live = false;
    const site = () => (live ? "live" : "demo");
    const { panel, tap, type, root } = await opened({
      "/api/kalshi/prices": () => ({ quotes: {}, index: {}, site_in_use: site() }),
      "/api/kalshi/finder/categories": () => ({ ...(BASE["/api/kalshi/finder/categories"] as any), site: site() }),
      "/api/kalshi/site": () => ({ site: site(), state: "ok" }),
      "/api/kalshi": () => ({ ...VIEW, site: site() }),
      "/api/kalshi/names": { site: "demo", names: {} },
    });
    await type("miami");
    (panel().querySelector('button[aria-label="Watch Miami at Cleveland Winner?: Miami"]') as HTMLButtonElement).click();
    expect(readKept(`${WATCH_KEY}.demo`).map((s) => s.ticker)).toEqual(["KXNBAGAME-26NOV29MIACLE-MIA"]);
    await type("");
    await tap("Watch");
    const rows = [...panel().querySelectorAll("tr[data-ticker]")] as HTMLElement[];
    expect(rows.map((r) => r.dataset.ticker)).toEqual(["KXNBAGAME-26NOV29MIACLE-MIA"]);
    for (const r of rows) for (const k of ["side", "count", "cost"]) expect(r.dataset[k]).toBeUndefined();
    live = true;
    await tap("Crypto");
    await settle();
    await tap("Watch");
    expect(panel().textContent).toContain("Nothing watched");
    expect(readKept(`${WATCH_KEY}.live`)).toEqual([]);
    root.remove();
  });

  it("stars kept before they were per site go to Demo, once", async () => {
    localStorage.setItem(STARS_KEY, JSON.stringify([GOLD15]));
    const { panel } = await opened();
    expect(localStorage.getItem(STARS_KEY)).toBeNull();
    expect(readKept(`${STARS_KEY}.demo`).map((s) => s.ticker)).toEqual(["KXGOLD15M"]);
    expect(panel().querySelector(".kf-kept")!.textContent).toBe("★ Gold 15-minute");
  });

  it("a kept market chip tapped while a kept series is read wins: the series' late answer picks nothing", async () => {
    localStorage.setItem(STARS_KEY, JSON.stringify([GOLD15]));
    localStorage.setItem(`${RECENT_KEY}.demo`, JSON.stringify([{ ticker: "KXBTC15M-26NOV292000-00", name: "Bitcoin chip", series: "KXBTC15M", frequency: "fifteen_min" }]));
    let release: (v: unknown) => void = () => {};
    const slow = new Promise((r) => (release = r));
    const { panel, tap, calls } = await opened({ "/api/kalshi/finder/markets": (p: string) => slow.then(() => seriesOfMarkets(p)) });
    await tap("★ Gold 15-minute");
    await tap("Bitcoin chip", panel().querySelector(".kf-kept") as HTMLElement);
    release(null);
    await settle();
    const asked = calls.filter((c) => c.startsWith("/api/kalshi/pick?"));
    expect(asked).toEqual(["/api/kalshi/pick?ticker=KXBTC15M-26NOV292000-00"]);
    expect(panel().textContent).toContain("Gold 15 min · $3,679.55 target");
  });

  it("a starred series whose soonest close holds several markets shows their list", async () => {
    localStorage.setItem(STARS_KEY, JSON.stringify([CRYPTO[2]]));
    const { panel, tap, calls } = await opened();
    await tap("★ Bitcoin price Above/below");
    expect(calls.some((c) => c.startsWith("/api/kalshi/pick?"))).toBe(false);
    expect(panel().querySelectorAll("tr[data-ticker]")).toHaveLength(2);
  });

  it("the last eight markets picked show when the box is empty", async () => {
    const { panel, tap, type, box } = await opened();
    for (const [c, s] of [["Commodities", "Gold 15-minute"], ["Crypto", "Bitcoin price up down"]]) {
      await tap("All", panel().querySelector(".kf-crumb") as HTMLElement).catch(() => undefined);
      await tap(c);
      await tap(s);
      await tap("Target Price: $59,962.57", panel().querySelector(".kf-ev") as HTMLElement);
    }
    const recent = readKept(`${RECENT_KEY}.demo`);
    expect(recent.map((r) => r.ticker)).toEqual(["KXBTC15M-26NOV292000-00", "KXGOLD15M-26NOV292000-00"]);
    expect(recent[0].series).toBe("KXBTC15M");
    expect(panel().querySelector(".kf-kept")!.textContent).toBe("Target Price: $59,962.57Target Price: $59,962.57");
    await type("gold");
    expect(panel().querySelector(".kf-kept")!.textContent).toBe("");
    box.value = "";
    box.dispatchEvent(new Event("input"));
    expect(panel().querySelectorAll(".kf-kept button")).toHaveLength(2);
    localStorage.setItem(`${RECENT_KEY}.demo`, JSON.stringify(Array.from({ length: 12 }, (_, i) => ({ ticker: `KX${i}`, name: `M${i}` }))));
    box.dispatchEvent(new Event("input"));
    expect(panel().querySelectorAll(".kf-kept button")).toHaveLength(8);
  });

  it("a device that refuses to keep anything changes nothing", async () => {
    const set = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("refused");
    });
    const read = vi.spyOn(Storage.prototype, "getItem").mockReturnValue("{not a list");
    const { panel, tap, calls } = await opened();
    await tap("Commodities");
    (panel().querySelector('button[aria-label="Keep Gold 15-minute"]') as HTMLButtonElement).click();
    await tap("Gold 15-minute");
    await tap("Target Price: $59,962.57");
    expect(calls).toContain("/api/kalshi/pick?ticker=KXGOLD15M-26NOV292000-00");
    expect(panel().querySelector(".kf-kept")!.textContent).toBe("");
    set.mockRestore();
    read.mockRestore();
  });

  it("Next ▸ shows once a daily series' market closes while picked, reading nothing until tapped", async () => {
    const daily = { ...market("KXGOLDD-26NOV29-T3700", "KXGOLDD-26NOV29", "Above $3,700", 0), close_time: new Date(Date.now() + 1_500).toISOString() };
    const brief = { site: "demo", series: GOLDD, events: [{ event_ticker: "KXGOLDD-26NOV29", title: "Gold today", sub_title: "", more: 0, markets: [daily] }], cursor: "", src: "s" };
    const { panel, tap, root, calls } = await opened({
      "/api/kalshi/finder/markets": () => brief,
      "/api/kalshi/market": (path: string) => ({ ...picked(path), ...daily }),
    });
    await tap("Commodities");
    await tap("Gold Daily");
    await tap("Above $3,700");
    const inst = root.querySelector(".k-inst") as HTMLElement;
    expect(inst.textContent).not.toContain("Next ▸");
    const before = calls.length;
    await new Promise((r) => setTimeout(r, 1_800));
    await settle();
    expect(inst.textContent).toContain("Next ▸");
    expect(calls.slice(before).filter((c) => !c.startsWith("/api/kalshi/prices"))).toEqual([]);
    expect(root.querySelector(".k-closed-row")).toBeNull();
    expect(panel()).not.toBeNull();
  });

  describe("a 15-minute or hourly market that closes in view", () => {
    const A = "KXETH15M-26NOV292000-00";
    const B = "KXETH15M-26NOV292015-00";
    async function rolling(nextEvents: (at: (ms: number) => string) => any[], by: Record<string, Handler> = {}, shape?: (m: any, t: string, n: number) => unknown) {
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"], now: Date.now() });
      const at = (ms: number) => new Date(Date.now() + ms).toISOString();
      const a = { ...market(A, "KXETH15M-26NOV292000", "Target Price: $1,655.40", 0), close_time: at(8_000) };
      const events = [{ event_ticker: "KXETH15M-26NOV292000", title: "ETH 8:00", sub_title: "", more: 0, markets: [a] }, ...nextEvents(at)];
      const all = events.flatMap((e) => e.markets);
      const said = { result: "" };
      const reads: Record<string, number> = {};
      const o = await opened({
        "/api/kalshi/finder/markets": () => ({ ...(MARKETS.KXETH15M as any), events }),
        "/api/kalshi/market": (p: string) => {
          const t = new URL(p, "http://x").searchParams.get("ticker") ?? "";
          const m = all.find((x: any) => x.ticker === t) ?? a;
          const v = { ...m, no_bid: 62, no_ask: 63, rules: [], site: "demo", src: `${SRC}GET /markets/${t}`, read_at: new Date().toISOString(), result: t === A && said.result ? said.result : null };
          reads[t] = (reads[t] ?? 0) + 1;
          return shape ? shape(v, t, reads[t]) : v;
        },
        "/api/kalshi/preview": { ok: true, preview: { words: "BUY 1 YES resting at 40¢", opening: true, cost_cents: 40, fee_cents: 2, most_loss_cents: 42, pays_cents: 100, per_order_left_cents: 960, total_left_cents: 4960, daily_left_cents: 2000 }, src: "s" },
        ...by,
      });
      await o.tap("Crypto");
      await o.tap("ETH 15M price up down");
      await o.tap("Target Price: $1,655.40");
      return { ...o, said, step: async (ms: number) => (await vi.advanceTimersByTimeAsync(ms), await settle()) };
    }
    const field = (root: HTMLElement, l: string) => root.querySelector(`input[aria-label="${l}"]`) as HTMLInputElement;
    const picksOf = (calls: string[], t: string) => calls.filter((c) => c === `/api/kalshi/pick?ticker=${t}` || c === `/api/kalshi/pick?ticker=${t}&ahead=1`);
    const press = (root: HTMLElement, name: string) => ([...root.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement).click();

    it("stays listed greyed with its result once Kalshi gives it, and the view goes straight to the next market, read a few seconds before the close, with the ticket emptied", async () => {
      const { root, calls, said, step } = await rolling((at) => [{ event_ticker: "KXETH15M-26NOV292015", title: "ETH 8:15", sub_title: "", more: 0, markets: [{ ...market(B, "KXETH15M-26NOV292015", "Target Price: $1,660.10", 0, 50, 52), close_time: at(908_000) }] }]);
      expect(field(root, "Limit ¢").value).toBe("38");
      field(root, "Limit ¢").value = "40";
      field(root, "Stop ¢").value = "30";
      field(root, "Stop ¢").dispatchEvent(new Event("input"));
      await step(2_000);
      expect(picksOf(calls, B)).toHaveLength(0);
      await step(1_500);
      expect(picksOf(calls, B)).toHaveLength(1);
      expect((root.querySelector(".k-inst") as HTMLElement).textContent).toContain(A);
      await step(5_000);
      const inst = root.querySelector(".k-inst") as HTMLElement;
      expect(inst.textContent).toContain(B);
      expect(inst.textContent).not.toContain("Next ▸");
      expect(picksOf(calls, B)).toHaveLength(1);
      expect(["Limit ¢", "Stop ¢", "Sell no lower than ¢"].map((l) => field(root, l).value)).toEqual(["", "", ""]);
      const row = () => root.querySelector(`.k-closed-row[data-ticker="${A}"]`) as HTMLElement;
      expect(row().textContent).toContain("Target Price: $1,655.40");
      expect(row().textContent).toContain("result pending");
      await step(10_000);
      expect(row().textContent).toContain("result pending");
      said.result = "yes";
      await step(10_000);
      expect(row().textContent).toContain("Result: YES");
    });

    it("a Preview made before the close is void after it: Send sends nothing for the next market", async () => {
      const { root, calls, step } = await rolling((at) => [{ event_ticker: "KXETH15M-26NOV292015", title: "ETH 8:15", sub_title: "", more: 0, markets: [{ ...market(B, "KXETH15M-26NOV292015", "Target Price: $1,660.10", 0, 50, 52), close_time: at(908_000) }] }]);
      press(root, "Preview");
      await settle();
      expect(root.textContent).toContain("BUY 1 YES resting at 40¢");
      await step(8_500);
      expect((root.querySelector(".k-inst") as HTMLElement).textContent).toContain(B);
      expect(root.textContent).not.toContain("BUY 1 YES resting at 40¢");
      press(root, "Send (demo)");
      await settle();
      expect(calls.some((c) => c.startsWith("/api/kalshi/send"))).toBe(false);
      expect(root.textContent).toContain("Limit: whole cents, 1 to 99.");
    });

    const NEXT_B = (at: (ms: number) => string) => [{ event_ticker: "KXETH15M-26NOV292015", title: "ETH 8:15", sub_title: "", more: 0, markets: [{ ...market(B, "KXETH15M-26NOV292015", "Target Price: $1,660.10", 0, 50, 52), close_time: at(908_000) }] }];
    const PV = { ok: true, preview: { words: "BUY 1 YES resting at 38¢", opening: true, cost_cents: 38, fee_cents: 2, most_loss_cents: 40, pays_cents: 100, per_order_left_cents: 960, total_left_cents: 4960, daily_left_cents: 2000 }, src: "s" };
    const late = (v: unknown) => () => new Promise((r) => setTimeout(() => r(v), 9_000));

    it("a Preview tapped before the roll whose answer lands after it is not drawn", async () => {
      const { root, step } = await rolling(NEXT_B, { "/api/kalshi/preview": late(PV) });
      press(root, "Preview");
      await settle();
      await step(8_500);
      expect((root.querySelector(".k-inst") as HTMLElement).textContent).toContain(B);
      await step(1_000);
      expect(root.textContent).not.toContain("BUY 1 YES resting at 38¢");
    });

    it("a Send tapped before the roll whose answer lands after it is said with its own market, not in the next market's ticket", async () => {
      const sent = { ok: true, sent: { words: "BUY 1 YES resting at 38¢" }, instrument: "ETH 8:00 · Target Price: $1,655.40" };
      const { root, calls, step } = await rolling(NEXT_B, { "/api/kalshi/send": late(sent) });
      press(root, "Send (demo)");
      await settle();
      expect(calls.filter((c) => c.startsWith("/api/kalshi/send"))).toHaveLength(1);
      await step(8_500);
      const inst = root.querySelector(".k-inst") as HTMLElement;
      expect(inst.textContent).toContain(B);
      await step(1_000);
      const ticket = inst.closest("section") as HTMLElement;
      expect(ticket.textContent).not.toContain("BUY 1 YES resting at 38¢");
      expect(root.textContent).toContain("ETH 8:00 · Target Price: $1,655.40 (no longer in view) · BUY 1 YES resting at 38¢");
      expect(calls.filter((c) => c.startsWith("/api/kalshi/send"))).toHaveLength(1);
    });

    it("the read-ahead is used only for the roll: a tap on the next market reads it again", async () => {
      const { tap, calls, step } = await rolling(NEXT_B);
      await step(3_500);
      expect(picksOf(calls, B)).toHaveLength(1);
      await tap("Target Price: $1,660.10");
      expect(picksOf(calls, B)).toHaveLength(2);
    });

    it("the read-ahead leaves the live book where it is; the roll that uses it asks the server to follow the new market once", async () => {
      const { tap, calls, step } = await rolling(NEXT_B);
      await step(3_500);
      expect(calls.filter((c) => c.startsWith(`/api/kalshi/pick?ticker=${B}`))).toEqual([`/api/kalshi/pick?ticker=${B}&ahead=1`]);
      expect(calls.filter((c) => c.startsWith("/api/kalshi/follow"))).toEqual([]);
      await step(5_000);
      expect(calls.filter((c) => c.startsWith("/api/kalshi/follow"))).toEqual([`/api/kalshi/follow?ticker=${B}`]);
      await tap("Target Price: $1,660.10");
      expect(calls.filter((c) => c.startsWith(`/api/kalshi/pick?ticker=${B}`)).at(-1)).toBe(`/api/kalshi/pick?ticker=${B}`);
      expect(calls.filter((c) => c.startsWith("/api/kalshi/follow"))).toHaveLength(1);
    });

    it("after a roll the header names the ticker and the event only until a read after the open lands, then Kalshi's own outcome", async () => {
      const shape = (m: any, t: string, n: number) => (t === B && n < 2 ? { ...m, name: "Target Price: $1,650.00", outcome: "Target Price: $1,650.00" } : m);
      const ev = (p: string) => ({ title: new URL(p, "http://x").searchParams.get("ticker") === "KXETH15M-26NOV292015" ? "ETH price at 8:15 PM" : "ETH price at 8:00 PM" });
      const { root, calls, step } = await rolling(NEXT_B, { "/api/kalshi/event": ev }, shape);
      await step(8_500);
      const head = () => (root.querySelector(".k-inst") as HTMLElement).textContent ?? "";
      const title = () => [...root.querySelectorAll("h2")].find((x) => x.textContent?.startsWith("Ticket"))!.textContent ?? "";
      expect(head()).toContain(B);
      expect(head()).toContain("ETH price at 8:15 PM");
      expect(head()).not.toContain("$");
      expect(head()).not.toContain("Target Price");
      expect(title()).toBe(`Ticket · ${B}`);
      expect(calls.filter((c) => c === `/api/kalshi/market?ticker=${B}`)).toHaveLength(0);
      await step(2_500);
      expect(calls.filter((c) => c === `/api/kalshi/market?ticker=${B}`)).toHaveLength(1);
      expect(head()).toContain("Target Price: $1,660.10");
      expect(head()).toContain("ETH price at 8:15 PM");
      expect(title()).toContain("Target Price: $1,660.10");
      expect(head() + title()).not.toContain("1,650");
    });

    it("after a roll whose reads all fail the header keeps the ticker and the event only", async () => {
      const shape = (m: any, t: string, n: number) => (t === B && n >= 2 ? { error: "Kalshi answered HTTP 500" } : t === B ? { ...m, outcome: "Target Price: $1,650.00", name: "Target Price: $1,650.00" } : m);
      const ev = () => ({ title: "ETH price at 8:15 PM" });
      const { root, calls, step } = await rolling(NEXT_B, { "/api/kalshi/event": ev }, shape);
      await step(60_000);
      expect(calls.filter((c) => c === `/api/kalshi/market?ticker=${B}`)).toHaveLength(6);
      const head = (root.querySelector(".k-inst") as HTMLElement).textContent ?? "";
      expect(head).toContain(B);
      expect(head).toContain("ETH price at 8:15 PM");
      expect(head).not.toContain("$");
      expect([...root.querySelectorAll("h2")].find((x) => x.textContent?.startsWith("Ticket"))!.textContent).toBe(`Ticket · ${B}`);
    });

    describe("a rolled coin market's strike", () => {
      const ETH_RULES = ["If the simple average of the sixty seconds of CF Benchmarks' Ether Real-Time Index (ETHUSD_RTI) before 8:15 PM EST is above the target price, then the market resolves to Yes."];
      const strikeOf = (t: string, n: number) => (t === A ? 1655.4 : n < 2 ? 1650 : 1660.1);
      const coinMk = (m: any, t: string, n: number) => ({ ...m, rules: ETH_RULES, floor_strike: strikeOf(t, n), strike_type: "greater", yes_pays: `YES pays $1 if above $${strikeOf(t, n)}` });
      const idx = (p: string) => ({ ticker: new URL(p, "http://x").searchParams.get("ticker"), site: "demo", id: "ETHUSD_RTI", points: [[Math.floor(Date.now() / 1000) - 1, 1658]], src: "c" });
      const lines = () => drawn[drawn.length - 1]?.lines.map((l) => l.price) ?? [];
      const reads = (calls: string[]) => calls.filter((c) => c === `/api/kalshi/market?ticker=${B}`).length;
      const words = (root: HTMLElement) => root.querySelector(".k-form")!.textContent ?? "";
      const writes = (calls: string[]) => calls.filter((c) => /^\/api\/kalshi\/(preview|send|cancel|close|stop|sell|move)/.test(c));

      it("draws no strike, close or pays line from the read-ahead, then Kalshi's own from a read after the open, with the ticket untouched", async () => {
        const { root, calls, step } = await rolling(NEXT_B, { "/api/kalshi/index": idx }, coinMk);
        await settle();
        expect(lines()).toEqual([1655.4]);
        await step(8_500);
        expect(root.querySelector(".k-inst")!.textContent).toContain(B);
        expect(lines()).toEqual([]);
        expect(words(root)).toContain("strike not read yet");
        expect(words(root)).not.toContain("1,65");
        expect(root.querySelector('[data-k="closes"]')!.textContent).toBe("Close not read yet · ");
        expect(root.querySelector(".k-kind")!.textContent).toBe("PREDICTION");
        expect(root.querySelector(".k-pays")).toBeNull();
        expect(reads(calls)).toBe(0);
        field(root, "Limit ¢").value = "45";
        field(root, "Stop ¢").value = "30";
        await step(2_500);
        expect(reads(calls)).toBe(1);
        expect(lines()).toEqual([1660.1]);
        expect(words(root)).toContain("strike $1,660.10");
        expect(root.querySelector(".k-kind")!.textContent).toMatch(/^PREDICTION · closes /);
        expect(root.querySelector('[data-k="closes"]')!.textContent).toMatch(/^Closes in \d+ min · $/);
        expect(root.querySelector(".k-pays")!.textContent).toBe("YES pays $1 if above $1660.1");
        expect(["Limit ¢", "Stop ¢"].map((l) => field(root, l).value)).toEqual(["45", "30"]);
        await step(30_000);
        expect(reads(calls)).toBe(1);
        expect(writes(calls)).toEqual([]);
      });

      it("a read after the open that fails or is for another site leaves the strike grey and is tried again", async () => {
        const shape = (m: any, t: string, n: number) => (t === B && n === 2 ? { error: "Kalshi answered HTTP 500" } : t === B && n === 3 ? { ...coinMk(m, t, n), site: "live" } : coinMk(m, t, n));
        const { root, calls, step } = await rolling(NEXT_B, { "/api/kalshi/index": idx }, shape);
        await step(10_500);
        expect(reads(calls)).toBe(1);
        expect(words(root)).toContain("strike not read yet: Kalshi answered HTTP 500");
        expect(lines()).toEqual([]);
        await step(5_000);
        expect(reads(calls)).toBe(2);
        expect(words(root)).toContain("strike not read yet");
        expect(lines()).toEqual([]);
        expect(root.querySelector('[data-k="closes"]')!.textContent).toBe("Close not read yet · ");
        await step(5_000);
        expect(reads(calls)).toBe(3);
        expect(lines()).toEqual([1660.1]);
        expect(writes(calls)).toEqual([]);
      });

      it("a coin market read after its open with no strike yet shows its close at once and keeps looking for the strike", async () => {
        const shape = (m: any, t: string, n: number) => (t === B && n === 2 ? { ...coinMk(m, t, n), floor_strike: null } : coinMk(m, t, n));
        const { root, calls, step } = await rolling(NEXT_B, { "/api/kalshi/index": idx }, shape);
        await step(10_500);
        expect(reads(calls)).toBe(1);
        expect(root.querySelector('[data-k="closes"]')!.textContent).toMatch(/^Closes in \d+ min · $/);
        expect(words(root)).toContain("strike not in Kalshi's read yet");
        expect(lines()).toEqual([]);
        await step(5_000);
        expect(reads(calls)).toBe(2);
        expect(lines()).toEqual([1660.1]);
      });

      it("a read after the open that lands after another pick is dropped", async () => {
        const shape = (m: any, t: string, n: number) => (t === B && n === 2 ? new Promise((r) => setTimeout(() => r({ ...coinMk(m, t, n), floor_strike: 1999 }), 9_000)) : coinMk(m, t, n));
        const { root, tap, step } = await rolling(NEXT_B, { "/api/kalshi/index": idx }, shape);
        await step(11_000);
        await tap("Target Price: $1,660.10");
        await settle();
        expect(lines()).toEqual([1660.1]);
        await step(10_000);
        expect(lines()).toEqual([1660.1]);
        expect(words(root)).not.toContain("1,999");
      });
    });

    it("the close is worked from the server's clock: a device five seconds fast does not roll early", async () => {
      const { root, step } = await rolling(NEXT_B, { "/api/kalshi/prices": () => ({ quotes: {}, index: {}, site_in_use: "demo", read_at: new Date(Date.now() - 5_000).toISOString() }) });
      await step(8_500);
      expect((root.querySelector(".k-inst") as HTMLElement).textContent).toContain(A);
      await step(5_500);
      expect((root.querySelector(".k-inst") as HTMLElement).textContent).toContain(B);
    });

    it("an hourly-style close with several next markets goes to the series' list, picking none", async () => {
      const { root, panel, calls, step } = await rolling((at) => [
        {
          event_ticker: "KXETH15M-26NOV292015",
          title: "ETH 8:15",
          sub_title: "",
          more: 0,
          markets: [
            { ...market(B, "KXETH15M-26NOV292015", "Target Price: $1,660.10", 0), close_time: at(908_000) },
            { ...market("KXETH15M-26NOV292015-01", "KXETH15M-26NOV292015", "Target Price: $1,670.00", 0), close_time: at(908_000) },
          ],
        },
      ]);
      await step(8_500);
      expect(calls.some((c) => c.startsWith(`/api/kalshi/pick?ticker=KXETH15M-26NOV292015`))).toBe(false);
      expect(root.querySelector(".k-inst")!.textContent).toBe("Pick a market");
      expect(root.querySelector(`.k-closed-row[data-ticker="${A}"]`)!.textContent).toContain("result pending");
      const names = [...panel().querySelectorAll("button")].map((b) => b.textContent);
      expect(names).toContain("Target Price: $1,660.10");
      expect(names).toContain("Target Price: $1,670.00");
    });
  });

  it("Next ▸ for a market already closed when picked goes to the series' market open now", async () => {
    localStorage.setItem(`${RECENT_KEY}.demo`, JSON.stringify([{ ticker: "KXBTC15M-26NOV291945-00", name: "Closed one", series: "KXBTC15M", frequency: "fifteen_min" }]));
    const closed = { ticker: "KXBTC15M-26NOV291945-00", name: "Closed one", event_ticker: "KXBTC15M-26NOV291945", status: "closed", close_time: soon(-5), yes_bid: null, yes_ask: null, site: "demo", rules: [] };
    const { root, tap, calls } = await opened({
      "/api/kalshi/market": (path: string) => (path.includes("26NOV291945") ? closed : picked(path)),
    });
    await tap("Closed one");
    (root.querySelector('input[aria-label="Stop ¢"]') as HTMLInputElement).value = "30";
    (root.querySelector('input[aria-label="Limit ¢"]') as HTMLInputElement).value = "44";
    const inst = root.querySelector(".k-inst") as HTMLElement;
    expect(inst.textContent).toContain("Next ▸");
    await tap("Next ▸", inst);
    expect(calls.filter((c) => c.startsWith("/api/kalshi/pick?")).pop()).toBe("/api/kalshi/pick?ticker=KXBTC15M-26NOV292000-00");
    expect((root.querySelector('input[aria-label="Stop ¢"]') as HTMLInputElement).value).toBe("");
    expect((root.querySelector('input[aria-label="Limit ¢"]') as HTMLInputElement).value).toBe("38");
    expect(inst.textContent).not.toContain("Next ▸");
  });

  it("Next ▸'s late answer after a later tap on a kept market picks nothing", async () => {
    localStorage.setItem(
      `${RECENT_KEY}.demo`,
      JSON.stringify([
        { ticker: "KXBTC15M-26NOV291945-00", name: "Closed one", series: "KXBTC15M", frequency: "fifteen_min" },
        { ticker: "KXETH15M-26NOV292000-00", name: "Ether chip", series: "KXETH15M", frequency: "fifteen_min" },
      ]),
    );
    const closed = { ticker: "KXBTC15M-26NOV291945-00", name: "Closed one", event_ticker: "KXBTC15M-26NOV291945", status: "closed", close_time: soon(-5), yes_bid: null, yes_ask: null, site: "demo", rules: [] };
    let release: (v: unknown) => void = () => {};
    const slow = new Promise((r) => (release = r));
    const { root, panel, tap, calls } = await opened({
      "/api/kalshi/market": (path: string) => (path.includes("26NOV291945") ? closed : picked(path)),
      "/api/kalshi/finder/markets": (p: string) => slow.then(() => seriesOfMarkets(p)),
    });
    await tap("Closed one");
    const inst = root.querySelector(".k-inst") as HTMLElement;
    await tap("Next ▸", inst);
    await tap("Ether chip", panel().querySelector(".kf-kept") as HTMLElement);
    release(null);
    await settle();
    const asked = calls.filter((c) => c.startsWith("/api/kalshi/pick?"));
    expect(asked).toEqual(["/api/kalshi/pick?ticker=KXBTC15M-26NOV291945-00", "/api/kalshi/pick?ticker=KXETH15M-26NOV292000-00"]);
  });

  it("reads at phone width with nothing wider than the panel", async () => {
    Object.defineProperty(window, "innerWidth", { value: 375, configurable: true });
    const { panel, tap } = await opened();
    await tap("Crypto");
    await tap("Bitcoin price Above/below");
    for (const t of panel().querySelectorAll(".kf table")) {
      expect(t.closest(".k-tw")).not.toBeNull();
      expect(t.querySelectorAll("thead th").length).toBeLessThanOrEqual(5);
    }
    expect(panel().querySelectorAll(".kf [style]").length).toBe(0);
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/\.kf-row \{[^}]*flex-wrap: wrap/);
    expect(css).toMatch(/\.kf-s \.kf-name \{[^}]*overflow-wrap: anywhere/);
    expect(css).toMatch(/\.kf-ev td:first-child[^{]*\{[^}]*overflow-wrap: anywhere/);
  });
});

describe("the finder's own rules", () => {
  const list = CRYPTO.map(seriesOf).filter((s): s is Series => !!s);
  it("switches, narrowing and the soonest market", () => {
    expect(switchesFor(list, ["BTC", "15 min", "Hourly", "ETH"])).toEqual({ every: ["15 min", "hourly", "monthly", "yearly"], tags: ["BTC", "ETH"] });
    expect(narrowed(list, "", ["btc"], "").map((s) => s.ticker)).toEqual(["KXBTC15M", "KXBTCMAX150"]);
    expect(narrowed(list, "hourly", [], "ethereum").map((s) => s.ticker)).toEqual(["KXETHD"]);
    const at = (m: number) => ({ ticker: `T${m}`, close_time: soon(m) });
    expect(soonest([{ markets: [at(30), at(10)] }, { markets: [at(20)] }])).toBe("T10");
    const same = soon(10);
    expect(soonest([{ markets: [{ ticker: "A", close_time: same }, { ticker: "B", close_time: same }] }])).toBeNull();
    expect(soonest([])).toBeNull();
    expect(seriesOf({})).toBeNull();
  });

  it("multi-strike events render as a compact option chain with Active/All toggle and one no_cash banner", async () => {
    const chain = {
      site: "demo",
      series: CRYPTO[2],
      events: [
        {
          event_ticker: "KXBTCD-26DEC2000",
          title: "BTC price on Dec 20, 2026 at 12am EST?",
          sub_title: "On Dec 20, 2026 at 12am EST",
          more: 185,
          markets: [
            { ...market("KXBTCD-26DEC2000-T34599.99", "KXBTCD-26DEC2000", "$34,600 or above", 6, 0, 0), yes_bid: null, yes_ask: null, last: null, volume: 0, no_cash: true, yes_pays: "YES pays $1 if the simple average of the sixty seconds of CF Benchmarks' Bitcoin Real-Time Index (BRTI) before 12 AM EST is above 34599.99 at 12 AM EST on Dec 20, 2026" },
            { ...market("KXBTCD-26DEC2000-T46299.99", "KXBTCD-26DEC2000", "$46,300 or above", 6, 62, 64), volume: 3419, no_cash: true, yes_pays: "YES pays $1 if the simple average of the sixty seconds of CF Benchmarks' Bitcoin Real-Time Index (BRTI) before 12 AM EST is above 46299.99 at 12 AM EST on Dec 20, 2026" },
            { ...market("KXBTCD-26DEC2000-T46499.99", "KXBTCD-26DEC2000", "$46,500 or above", 6, 40, 42), volume: 11683, no_cash: true, yes_pays: "YES pays $1 if the simple average of the sixty seconds of CF Benchmarks' Bitcoin Real-Time Index (BRTI) before 12 AM EST is above 46499.99 at 12 AM EST on Dec 20, 2026" },
          ],
        },
      ],
      cursor: "",
      src: `${SRC}GET /events?status=open&series_ticker=KXBTCD&with_nested_markets=true`,
    };
    expect(isStrikeChain(chain.events[0].markets)).toBe(true);
    expect(isStrikeChain([chain.events[0].markets[0]])).toBe(false);

    const { panel, tap } = await opened({
      "/api/kalshi/finder/markets": (p: string) => (p.includes("KXBTCD") ? chain : seriesOfMarkets(p)),
    });
    await tap("Crypto");
    await tap("Bitcoin price Above/below");
    const ev = panel().querySelector(".kf-ev") as HTMLElement;
    expect(ev.querySelector(".k-chain-pill")?.textContent).toBe("OPTION CHAIN");
    expect([...ev.querySelectorAll("thead th")].map((th) => th.textContent)).toEqual(["Strike", "YES", "NO", "Vol"]);
    // Single deduplicated no_cash warning per event
    expect(ev.textContent!.split("No cash on this market's exchange: move some").length - 1).toBe(1);
    // No boilerplate legal text inside strike rows
    expect(ev.querySelector("tbody")!.textContent).not.toContain("simple average of the sixty seconds");
    // Default shows Active (2) only
    expect(ev.querySelectorAll("tbody tr")).toHaveLength(2);
    expect(ev.querySelector('[data-ticker="KXBTCD-26DEC2000-T46499.99"] [data-k="no"]')?.textContent).toBe("60¢");
    expect(ev.querySelector('[data-ticker="KXBTCD-26DEC2000-T46499.99"]')?.textContent).toContain("12K");
    // Toggle to All (3)
    await tap("All (3)", ev);
    expect(ev.querySelectorAll("tbody tr")).toHaveLength(3);
    // Zero inline style attributes anywhere in .kf
    expect(panel().querySelectorAll(".kf [style]").length).toBe(0);
  });
});
