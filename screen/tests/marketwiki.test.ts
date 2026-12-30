import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
vi.mock("../src/chart", () => ({
  schwabStatus: async () => ({ signed_in: false, offers: [], ext: false, offers_src: "", safe: true, phase: "regular" }),
  webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
  moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
  alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
  chartView: () => ({
    el: document.createElement("div"),
    menus: document.createElement("div"),
    show: async () => {},
    dispose: () => {},
    setStaticQuote: () => {},
    setMarks: () => {},
    source: () => "ibkr",
    lastPrice: () => null,
    onLate: () => {},
    restDrawing: () => {},
    onPricePick: () => {},
    onMarkDrag: () => {},
    onMarkDragEdge: () => {},
    onPrice: () => {},
    onMarkCancel: () => {},
    onDrawingTool: () => {},
    endDrag: () => {},
  }),
}));

import {
  EMPTY_WIKI_FILTER,
  WIKI_INSTRUMENTS,
  facetCounts,
  filterWiki,
  findWikiBySymbol,
  relatedInstruments,
} from "../src/marketwiki";
import { market } from "../src/pages/market";

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};

describe("marketwiki bidirectional facet engine", () => {
  it("supports forward traversal: Metals -> Gold shows Futures, Micro, ETF, Spot, Perp, and Event", () => {
    const metals = filterWiki({ ...EMPTY_WIKI_FILTER, sector: "Metals" });
    expect(metals.length).toBeGreaterThanOrEqual(10);

    const metalCounts = facetCounts({ ...EMPTY_WIKI_FILTER, sector: "Metals" });
    const topicNames = metalCounts.underlyings.filter((u) => u.count > 0).map((u) => u.name);
    expect(topicNames).toEqual(expect.arrayContaining(["Gold", "Silver", "Copper", "Platinum"]));
    expect(topicNames).not.toContain("Crude Oil");

    const goldMetals = filterWiki({ ...EMPTY_WIKI_FILTER, sector: "Metals", underlying: "Gold" });
    expect(goldMetals.map((i) => i.symbol)).toEqual(expect.arrayContaining(["/GC", "/MGC", "GLD", "GLDM", "IAU", "PAXG/USD", "XAU-PERP"]));

    // Without restricting sector to Metals, Gold also reaches Prediction Event contracts
    const allGold = filterWiki({ ...EMPTY_WIKI_FILTER, underlying: "Gold" });
    expect(allGold.map((i) => i.symbol)).toContain("KXGOLD");
  });

  it("supports reverse traversal: Micro -> Gold lands on /MGC", () => {
    const micros = filterWiki({ ...EMPTY_WIKI_FILTER, vehicle: "Micro" });
    expect(micros.map((i) => i.symbol)).toEqual(expect.arrayContaining(["/MGC", "/SIL", "/MES", "/MNQ", "/MCL", "/MBT"]));

    const microCounts = facetCounts({ ...EMPTY_WIKI_FILTER, vehicle: "Micro" });
    expect(microCounts.sectors.get("Metals")).toBeGreaterThanOrEqual(2);
    expect(microCounts.underlyings.find((u) => u.name === "Gold")?.count).toBe(1);

    const microGold = filterWiki({ ...EMPTY_WIKI_FILTER, vehicle: "Micro", underlying: "Gold" });
    expect(microGold.map((i) => i.symbol)).toEqual(["/MGC"]);
  });

  it("supports broad token search across symbol, name, tags, and vehicles", () => {
    expect(filterWiki({ ...EMPTY_WIKI_FILTER, query: "gld" }).map((i) => i.symbol)).toEqual(expect.arrayContaining(["GLD", "GLDM"]));
    expect(filterWiki({ ...EMPTY_WIKI_FILTER, query: "gold micro" }).map((i) => i.symbol)).toEqual(["/MGC"]);
    expect(filterWiki({ ...EMPTY_WIKI_FILTER, query: "perp" }).map((i) => i.symbol)).toEqual(expect.arrayContaining(["XAU-PERP", "BTC-PERP", "ETH-PERP", "SOL-PERP"]));
    expect(filterWiki({ ...EMPTY_WIKI_FILTER, query: "oil" }).map((i) => i.symbol)).toEqual(expect.arrayContaining(["/CL", "/MCL", "USO"]));
    expect(filterWiki({ ...EMPTY_WIKI_FILTER, query: "btc" }).map((i) => i.symbol)).toEqual(expect.arrayContaining(["BTC/USD", "/BTC", "/MBT", "BTC-PERP", "IBIT"]));
  });

  it("builds wiki cross-links for same underlying and same vehicle", () => {
    const mgc = findWikiBySymbol("/MGC")!;
    expect(mgc).toBeDefined();
    const relMgc = relatedInstruments(mgc);
    expect(relMgc.sameUnderlying.map((x) => x.symbol)).toEqual(expect.arrayContaining(["/GC", "GLD", "PAXG/USD", "XAU-PERP", "KXGOLD"]));
    expect(relMgc.sameVehicle.map((x) => x.symbol)).toEqual(expect.arrayContaining(["/SIL", "/MES", "/MNQ"]));

    const gld = findWikiBySymbol("gld")!;
    const relGld = relatedInstruments(gld);
    expect(relGld.sameUnderlying.map((x) => x.symbol)).toContain("/MGC");
    expect(WIKI_INSTRUMENTS.length).toBeGreaterThanOrEqual(55);
  });
});

describe("Market page wiki UI & IBKR-offline search fallback", () => {
  beforeEach(() => {
    history.replaceState(null, "", "/market");
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.startsWith("/api/market/search")) {
        return new Response(
          JSON.stringify({
            matches: [],
            ibkr_offline: true,
            problem: "symbol search: not connected: connect to 127.0.0.1:4002 failed: Connection refused (os error 111)",
          }),
          { status: 200 },
        );
      }
      if (url.startsWith("/api/market/info")) {
        const q = new URLSearchParams(url.split("?")[1] ?? "");
        const sym = (q.get("symbol") ?? "GLD").toUpperCase();
        const sec = (q.get("sec_type") ?? "STK").toUpperCase();
        return new Response(
          JSON.stringify({
            symbol: sym,
            sec_type: sec,
            kind: sec === "FUT" ? "future" : "fund",
            name: sym === "GLD" ? "SPDR Gold Shares" : sym,
            details_src: "test",
            quote: { state: "missing", words: "No quote", src: "test" },
            brokers: { ibkr: "Interactive Brokers offline.", kalshi: "Kalshi trades events." },
            ticket: sec === "STK" ? "yes" : "coming",
          }),
          { status: 200 },
        );
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });
  });

  afterEach(() => {
    document.body.replaceChildren();
    vi.unstubAllGlobals();
  });

  it("navigates Metals -> Gold and reverses Micro -> Gold in the UI", async () => {
    const root = document.createElement("div");
    document.body.append(root);
    await market(root);

    const clickPill = (groupLabel: string, startsWith: string) => {
      const grp = root.querySelector(`[aria-label="${groupLabel}"]`)!;
      const btn = [...grp.querySelectorAll("button")].find((b) => b.textContent!.startsWith(startsWith)) as HTMLButtonElement;
      expect(btn, `${groupLabel}: ${startsWith}`).toBeDefined();
      btn.click();
    };

    // Forward: Metals -> Gold
    clickPill("Filter by sector", "Metals");
    clickPill("Filter by underlying topic", "Gold");
    const forwardSyms = [...root.querySelectorAll(".mw-sym")].map((b) => b.textContent);
    expect(forwardSyms).toEqual(expect.arrayContaining(["/GC", "/MGC", "GLD", "PAXG/USD", "XAU-PERP"]));

    // Clear all, then reverse: Micro -> Gold
    (root.querySelector(".mw-clear") as HTMLButtonElement).click();
    clickPill("Filter by vehicle", "Micro");
    clickPill("Filter by underlying topic", "Gold");
    const reverseSyms = [...root.querySelectorAll(".mw-sym")].map((b) => b.textContent);
    expect(reverseSyms).toEqual(["/MGC"]);
  });

  it("shows Spotlight on landing without dumping 60 cards, browse-all reveals them, and Equities shows the uniform note", async () => {
    const root = document.createElement("div");
    document.body.append(root);
    await market(root);
    await settle();

    expect(root.textContent).toContain("Hot Today / Spotlight");
    expect(root.querySelectorAll(".mw-row")).toHaveLength(0);

    const browseBtn = root.querySelector(".mw-browse-all") as HTMLButtonElement;
    expect(browseBtn).not.toBeNull();
    expect(browseBtn.textContent).toMatch(/^Browse all \d+ instruments$/);
    browseBtn.click();
    expect(root.querySelectorAll(".mw-row").length).toBeGreaterThanOrEqual(55);

    const grp = root.querySelector('[aria-label="Filter by sector"]')!;
    const eqBtn = [...grp.querySelectorAll("button")].find((b) => b.textContent!.startsWith("Equities & Sectors")) as HTMLButtonElement;
    eqBtn.click();
    expect(root.textContent).toContain("Individual stocks aren't listed one by one here");
  });

  it("falls back to Instrument Wiki + direct open button when IBKR Gateway is offline", async () => {
    const root = document.createElement("div");
    document.body.append(root);
    await market(root);

    const form = root.querySelector("form.search") as HTMLFormElement;
    const inp = form.querySelector("input") as HTMLInputElement;
    inp.value = "gld";
    inp.dispatchEvent(new Event("input"));
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();

    // Said once in the notices, not over the list.
    expect(root.textContent).not.toContain("IBKR does not answer");
    const matchBtn = [...root.querySelectorAll(".matches button")].find((b) => b.textContent!.startsWith("GLD")) as HTMLButtonElement;
    expect(matchBtn).toBeDefined();
    matchBtn.click();
    await settle();

    expect(root.textContent).toContain("SPDR Gold Shares");
    expect(root.textContent).toContain("Gold — other vehicles");
    expect(root.textContent).toContain("/MGC · Micro/Futures");
  });

  it("shows direct spot crypto wording, Chart & Quote, and crypto Trade link without Proxy IBIT", async () => {
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.startsWith("/api/market/info")) {
        const q = new URLSearchParams(url.split("?")[1] ?? "");
        const sym = (q.get("symbol") ?? "BTC/USD").toUpperCase();
        return new Response(
          JSON.stringify({
            symbol: sym,
            sec_type: "CRYPTO",
            kind: "crypto",
            details_src: "test",
            quote: { state: "live", words: "From Alpaca: live 24/7 spot crypto.", last: 95000, src: "test" },
            brokers: {
              alpaca: "Alpaca trades 24/7 spot crypto (BTC/USD) — whole coins, fractional coins, or dollars.",
              webull: "Webull trades 24/7 spot crypto (BTCUSD) — whole coins, fractional coins, or dollars.",
              ibkr: "Interactive Brokers stock ticket does not place spot crypto; use Alpaca or Webull.",
              kalshi: "Kalshi trades event contracts and perpetuals, not spot crypto.",
            },
            ticket: "yes",
          }),
          { status: 200 },
        );
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    for (const sym of ["BTC/USD", "ETH/USD", "SOL/USD", "XRP/USD", "DOGE/USD"]) {
      const entry = findWikiBySymbol(sym)!;
      expect(entry.contractSpec).toMatch(/^Spot .+ \(whole or fractional\)$/);
    }
    expect(findWikiBySymbol("BTC/USD")?.chartProxy).toBeUndefined();
    expect(findWikiBySymbol("ETH/USD")?.chartProxy).toBeUndefined();
    expect(findWikiBySymbol("PAXG/USD")?.chartProxy).toBeUndefined();

    const root = document.createElement("div");
    document.body.append(root);
    await market(root);

    const grp = root.querySelector('[aria-label="Filter by sector"]')!;
    const cryptoBtn = [...grp.querySelectorAll("button")].find((b) => b.textContent!.startsWith("Crypto")) as HTMLButtonElement;
    cryptoBtn.click();

    const btcCard = [...root.querySelectorAll(".mw-row")].find((c) => c.querySelector(".mw-sym")?.textContent === "BTC/USD")!;
    expect(btcCard.textContent).toContain("Spot BTC (whole or fractional)");
    expect(btcCard.textContent).toContain("Chart & Quote");
    expect(btcCard.textContent).not.toContain("Proxy IBIT");
    const tradeLink = [...btcCard.querySelectorAll("a")].find((a) => a.textContent === "Trade");
    expect(tradeLink?.getAttribute("href")).toBe("/ticket?symbol=BTC%2FUSD&asset=crypto");

    const chartBtn = [...btcCard.querySelectorAll("button")].find((b) => b.textContent === "Chart & Quote") as HTMLButtonElement;
    chartBtn.click();
    await settle();

    expect(root.querySelector('.fields [data-src^="From Alpaca: live 24/7 spot crypto."]')).not.toBeNull();
    expect(root.textContent).toContain("Trade BTC/USD");
    expect(root.textContent).not.toContain("Ticket: coming");
    expect(root.textContent).toContain("Chart");
    // Its chart stands before the words about it, and the sector buttons with the list they pick from.
    const heads = [...root.querySelectorAll("section.panel > h2")].map((x) => x.textContent ?? "");
    expect(heads.findIndex((x) => x.startsWith("Chart · "))).toBe(0);
    expect(root.querySelector(".mw-hero .mw-hero-pills")).toBeNull();
    expect(root.querySelector(".mw-hero-pills + .mw-panel")).not.toBeNull();
  });
});
