import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../src/chart", () => ({
  schwabStatus: async () => ({}),
  webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
  moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
  alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
  chartView: () => ({
    menus: document.createElement("span"),
    el: document.createElement("div"),
    show: async () => {},
    dispose() {},
  }),
}));

import { newsPage } from "../src/news";
import {
  setEventSourceFactory,
  setMySymbols,
  setScannerSymbols,
  setTickerVisible,
  stopNewsStream,
  streamOpenCount,
  type EventSourceLike,
} from "../src/newsstream";
import { scannerPage } from "../src/pages/scanner";
import { newsTickerStrip } from "../src/ticker";
import { setBusFactory } from "../src/windows";

type Call = { method: string; path: string; body: any };

function answer(by: Record<string, unknown>) {
  const calls: Call[] = [];
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    calls.push({
      method: init?.method ?? "GET",
      path,
      body: init?.body ? JSON.parse(String(init.body)) : null,
    });
    const key = Object.keys(by)
      .sort((a, b) => b.length - a.length)
      .find((k) => path.startsWith(k));
    const v = key ? by[key] : { error: "no such endpoint" };
    return new Response(JSON.stringify(typeof v === "function" ? (v as any)(path) : v), {
      status: key ? 200 : 404,
    });
  });
  return calls;
}

class FakeEventSource implements EventSourceLike {
  readonly url: string;
  closed = false;
  onerror: ((ev: unknown) => void) | null = null;
  private handlers = new Map<string, Set<(ev: MessageEvent) => void>>();

  constructor(url: string) {
    this.url = url;
  }

  addEventListener(type: string, listener: (ev: MessageEvent) => void) {
    let set = this.handlers.get(type);
    if (!set) {
      set = new Set();
      this.handlers.set(type, set);
    }
    set.add(listener);
  }

  close() {
    this.closed = true;
  }

  emit(type: string, payload: unknown) {
    const ev = new MessageEvent(type, { data: JSON.stringify(payload) });
    for (const fn of this.handlers.get(type) ?? []) fn(ev);
  }
}

const settle = () => new Promise((r) => setTimeout(r, 0));
const flush = async () => {
  for (let i = 0; i < 8; i++) await settle();
};

afterEach(() => {
  stopNewsStream();
  setEventSourceFactory(null);
  setBusFactory(null);
  localStorage.clear();
  vi.unstubAllGlobals();
  history.replaceState(null, "", "/");
  document.body.innerHTML = "";
});

describe("NEWS TICKER strip", () => {
  it("scrolls, pauses on hover, filters My symbols / Scanner rows / All, mutes, and click opens story + shares linked symbol", async () => {
    const opened: FakeEventSource[] = [];
    setEventSourceFactory((url) => {
      const es = new FakeEventSource(url);
      opened.push(es);
      return es;
    });

    const busPosts: { name: string; m: any }[] = [];
    setBusFactory((name) => ({
      post: (m) => busPosts.push({ name, m }),
      on: () => () => {},
    }));

    const calls = answer({
      "/api/news/story": {
        id: 101,
        published_at: "2026-12-06T14:30:10Z",
        source: "ALPACA",
        from: "Alpaca news (Benzinga and partner wires)",
        headline: "NVDA announces next-generation datacenter rack",
        symbols: ["NVDA"], card: "NVDA",
        summary: { text: "Full rack ships in Q1.", from: "Alpaca news summary" },
        link: "https://www.benzinga.com/news/nvda-rack",
        site: "benzinga.com",
        reads: "link",
      },
      "/api/news": {
        my_symbols: ["AAPL"],
        sources: [{ code: "ALPACA", name: "Alpaca", state: "ok", brought: "Alpaca: 3" }],
        items: [
          {
            id: 10,
            published_at: "2026-12-06T14:10:00Z",
            source: "SEC",
            headline: "AAPL filed a Form 8-K",
            symbols: ["AAPL"], card: "AAPL",
            topics: [],
          },
          {
            id: 11,
            published_at: "2026-12-06T14:12:00Z",
            source: "FINNHUB",
            headline: "ABCD wins clinical contract",
            symbols: ["ABCD"], card: "ABCD",
            topics: [],
          },
          {
            id: 12,
            published_at: "2026-12-06T14:14:00Z",
            source: "REUTERS",
            headline: "Macro oil inventory report",
            symbols: [],
            topics: ["OIL"],
          },
        ],
      },
      "/api/scanner": {
        on: true,
        rows: [{ symbol: "ABCD" }],
        reversal_lane: { rows: [] },
      },
    });

    void setTickerVisible(true, false);
    setMySymbols(["AAPL"]);
    setScannerSymbols(["ABCD"]);

    const strip = newsTickerStrip();
    document.body.append(strip);
    await flush();

    expect(opened.length).toBe(1);
    expect(opened[0].url).toBe("/api/news/stream");
    expect(strip.hidden).toBe(false);
    // A headline on no stock has no card.
    expect([...strip.querySelectorAll(".nt-item .nt-sym")].map((x) => x.textContent)).toEqual(["AAPL", "ABCD"]);

    expect(strip.dataset.paused).toBe("false");
    strip.dispatchEvent(new MouseEvent("mouseenter"));
    expect(strip.dataset.paused).toBe("true");
    strip.dispatchEvent(new MouseEvent("mouseleave"));
    expect(strip.dataset.paused).toBe("false");

    const btnMine = strip.querySelector('button[data-ticker-filter="mine"]') as HTMLButtonElement;
    const btnScan = strip.querySelector('button[data-ticker-filter="scanner"]') as HTMLButtonElement;
    const btnAll = strip.querySelector('button[data-ticker-filter="all"]') as HTMLButtonElement;

    btnMine.click();
    expect(btnMine.getAttribute("aria-pressed")).toBe("true");
    expect([...strip.querySelectorAll(".nt-item")].map((x) => x.textContent)).toEqual([
      expect.stringContaining("AAPL filed a Form 8-K"),
    ]);

    btnScan.click();
    await flush();
    expect(btnScan.getAttribute("aria-pressed")).toBe("true");
    expect([...strip.querySelectorAll(".nt-item")].map((x) => x.textContent)).toEqual([
      expect.stringContaining("ABCD wins clinical contract"),
    ]);

    btnAll.click();
    expect(strip.querySelectorAll(".nt-item").length).toBe(2);

    opened[0].emit("news", {
      items: [
        {
          id: 101,
          published_at: "2026-12-06T14:30:10Z",
          source: "ALPACA",
          headline: "Breaking: NVDA announces next-generation datacenter rack",
          symbols: ["NVDA"], card: "NVDA",
          topics: [],
        },
        {
          id: 102,
          published_at: "2026-12-06T14:30:49Z",
          source: "FINNHUB",
          headline: "NVDA announces next-generation datacenter rack",
          symbols: ["NVDA"], card: "NVDA",
          topics: [],
        },
      ],
    });
    expect(strip.querySelectorAll(".nt-item").length).toBe(3);
    const firstItem = strip.querySelector('.nt-item[data-id="101"]') as HTMLElement;
    expect(firstItem.classList.contains("news-fresh")).toBe(true);
    expect(firstItem.querySelector(".nt-new")?.textContent).toBe("NEW");

    const symbolEvents: string[] = [];
    const onSym = (e: Event) => symbolEvents.push(String((e as CustomEvent).detail));
    window.addEventListener("station:symbol", onSym);
    firstItem.querySelector<HTMLElement>(".nt-open")!.click();
    await flush();
    // Its headline is read; only its ticker takes the linked windows with it.
    expect(symbolEvents).toEqual([]);
    firstItem.querySelector<HTMLElement>(".nt-who")!.click();
    window.removeEventListener("station:symbol", onSym);

    expect(busPosts.some((p) => p.name === "jz.link" && p.m.symbol === "NVDA")).toBe(true);
    expect(localStorage.getItem("ws.symbol")).toBe("NVDA");
    expect(symbolEvents).toContain("NVDA");
    expect(calls.some((c) => c.path === "/api/news/story?id=101")).toBe(true);
    const reader = strip.querySelector(".nt-reader") as HTMLElement;
    expect(reader.hidden).toBe(false);
    expect(reader.textContent).toContain("Full rack ships in Q1.");

    const muteBtn = strip.querySelector("button[data-ticker-mute]") as HTMLButtonElement;
    muteBtn.click();
    expect(muteBtn.getAttribute("aria-pressed")).toBe("true");
    expect(muteBtn.textContent).toBe("Muted");
    expect(strip.dataset.paused).toBe("true");
    expect(strip.dataset.muted).toBe("true");

  });
});

describe("Single shared SSE connection + live updates without reload", () => {
  it("shares one /api/news/stream connection across ticker, News page (F7) and Scanner, updating and highlighting all three live", async () => {
    const opened: FakeEventSource[] = [];
    setEventSourceFactory((url) => {
      const es = new FakeEventSource(url);
      opened.push(es);
      return es;
    });

    const nowIso = "2026-12-06T15:00:12Z";
    const calls = answer({
      "/api/news": {
        my_symbols: ["ABCD"],
        words: "Sources ok.",
        sources_src: "table news_sources",
        sources: [{ code: "ALPACA", name: "Alpaca", state: "ok", brought: "Alpaca: 1" }],
        items: [
          {
            id: 1,
            published_at: "2026-12-06T14:00:00Z",
            source: "SEC",
            headline: "Earlier filing on AAPL",
            symbols: ["AAPL"], card: "AAPL",
            topics: [],
            src: "table news_items, row id=1",
          },
        ],
      },
      "/api/scanner/alerts": {
        on: true,
        sound: false,
        newest_id: 5,
        kinds: [
          { key: "new_high", words: "NEW HIGH", on: true },
          { key: "news", words: "NEWS", on: true },
        ],
        alerts: [],
      },
      "/api/scanner/quote": {
        on: true,
        symbol: "ABCD",
        in_table: true,
        row: {
          symbol: "ABCD",
          rank: 1,
          price: 7.25,
          change_pct: 28.0,
          relvol: 8.4,
          relvol_days: 50,
          volume: 2_400_000,
          float: { state: "known", shares: 6_000_000, as_of: "2026-12-01", source: "SEC" },
          news: { state: "none_found" },
          news_lane: { lane: "none", label: "No news" },
          score: { shown: "4/5", group: "one_short", checks: [["news", "fail"]] },
        },
        headlines: [],
        news: { state: "none_found", asked_at: "2026-12-06T14:50:00Z" },
      },
      "/api/scanner/checklist": { items: [], checked: [] },
      "/api/scanner/audit": { days: 90, metrics: {} },
      "/api/tradelog": { rows: [], week: {} },
      "/api/reportcard": { days: [], summary: {} },
      "/api/scanner": {
        on: true,
        preset: "5 PILLARS",
        sort: "rank",
        news_lane: "all",
        news_lane_counts: { all: 1, fresh: 0, older: 0, none: 1 },
        rows: [
          {
            symbol: "ABCD",
            rank: 1,
            price: 7.25,
            change_pct: 28.0,
            relvol: 8.4,
            relvol_days: 50,
            volume: 2_400_000,
            float: { state: "known", shares: 6_000_000, as_of: "2026-12-01", source: "SEC" },
            news: { state: "none_found" },
            news_fresh: null,
            news_lane: { lane: "none", label: "No news" },
            score: { shown: "4/5", group: "one_short", checks: [["news", "fail"]] },
            missing: ["news"],
            src_line: "quotes",
          },
        ],
        reversal_lane: { count: 0, rows: [] },
      },
    });

    history.replaceState(null, "", "/scanner?symbol=ABCD");
    const strip = newsTickerStrip();
    const newsRoot = document.createElement("div");
    const scannerRoot = document.createElement("div");
    document.body.append(strip, newsRoot, scannerRoot);

    await newsPage(newsRoot);
    await scannerPage(scannerRoot);
    await flush();

    expect(streamOpenCount()).toBe(1);
    expect(opened.length).toBe(1);

    const rowBefore = scannerRoot.querySelector('tr[data-s="ABCD"]')!;
    expect(rowBefore.textContent).toContain("NONE ✕");
    expect(scannerRoot.textContent).toContain("No alerts yet today.");

    // The ticker's cards read their prices; the news itself is asked for by nobody.
    const asked = () => calls.filter((c) => !c.path.startsWith("/api/alpaca/quotes")).length;
    const callsBeforePush = asked();

    opened[0].emit("news", {
      items: [
        {
          id: 501,
          published_at: nowIso,
          source: "ALPACA",
          headline: "ABCD granted FDA breakthrough designation",
          link: "https://www.benzinga.com/news/abcd-fda",
          symbols: ["ABCD"], card: "ABCD",
          topics: [],
          src: "table news_items, row id=501",
        },
      ],
    });

    expect(asked()).toBe(callsBeforePush);

    const freshLi = newsRoot.querySelector("ul.news li.news-fresh") as HTMLElement;
    expect(freshLi).not.toBeNull();
    expect(freshLi.textContent).toContain("NEW");
    expect(freshLi.textContent).toContain("ABCD granted FDA breakthrough designation");

    const rowAfter = scannerRoot.querySelector('tr[data-s="ABCD"]')!;
    expect(rowAfter.textContent).not.toContain("NONE ✕");
    const newsTd = rowAfter.querySelector("td.news-fresh") as HTMLElement;
    expect(newsTd).not.toBeNull();
    expect(newsTd.querySelector(".nt-new")?.textContent).toBe("NEW");
    expect(newsTd.querySelector(".lane.fresh")?.textContent).toContain("Fresh <24h");

    const freshChip = scannerRoot.querySelector('button[data-lane="fresh"]') as HTMLButtonElement;
    expect(freshChip.classList.contains("news-fresh")).toBe(true);
    expect(freshChip.textContent).toContain("Fresh news (<24h) (1)");

    const quoteHl = scannerRoot.querySelector(".hl.news-fresh") as HTMLElement;
    expect(quoteHl).not.toBeNull();
    expect(quoteHl.textContent).toContain("ABCD granted FDA breakthrough designation");

    const alertTr = scannerRoot.querySelector("table.al tbody tr.news-fresh") as HTMLElement;
    expect(alertTr).not.toBeNull();
    expect(alertTr.textContent).toContain("ABCD");
    expect(alertTr.textContent).toContain("NEW");
    expect(alertTr.textContent).toContain("ALPACA: ABCD granted FDA breakthrough designation");
  });
});

describe("REACHABLE: the ticker + Setup -> News and data switch", () => {
  it("a window has newsTickerStrip in its title row, and Setup -> News and data switches it live", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const mainSrc = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/main.ts`, "utf8") as string;

    expect(mainSrc).toContain("newsTickerStrip()");

    let serverTickerOn = true;
    const calls: Call[] = [];
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      const body = init?.body ? JSON.parse(String(init.body)) : null;
      calls.push({ method, path, body });
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (path === "/api/setup/news-ticker") {
        serverTickerOn = Boolean(body?.on);
        return ok({
          saved: true,
          news_ticker: { on: serverTickerOn, src: "table screen_marks, row key=news_ticker_off" },
        });
      }
      if (path === "/api/setup/status") {
        return ok({
          may_send_secrets: true,
          paper_account: "DU1234520",
          kalshi: { set: false, site: "demo" },
          news_ticker: { on: serverTickerOn, src: "no row key=news_ticker_off in table screen_marks (on by default)" },
          news_providers: [
            { code: "BRFG", name: "Briefing.com", kind: "ibkr", on: true, state: "ok", items: 2, src: "x" },
          ],
          logins: {},
        });
      }
      if (path === "/api/keys") return ok({ keys: [], max: 10, here: location.origin });
      if (path === "/api/news/scoreboard") return ok({ sources: [] });
      if (path === "/api/setup/claude") {
        return ok({
          models: ["model-a"],
          efforts: ["low"],
          settings: {
            quick_model: "model-a",
            quick_effort: "low",
            deep_model: "model-a",
            deep_effort: "low",
            daily_budget: 5,
            daily_limit: 10,
            monthly_credit: 100,
            research_limit: 0,
            pack_tokens: 60000,
            web_on: true,
            web_allowed: [],
            web_blocked: [],
          },
          cap_max: 100,
          spent_today: 0,
          month_spent: 0,
          web_uses: 5,
          src: { daily_budget: "table claude_settings" },
        });
      }
      if (path === "/api/setup/pack") return ok({ built_at: null });
      if (path === "/api/scanner") return ok({ on: false, rows: [], reversal_lane: { rows: [] } });
      if (path === "/api/alpaca/trading" || path === "/api/alpaca/live/trading" || path === "/api/webull/trading") {
        return ok({ on: false });
      }
      if (path === "/api/setup/schwab" || path === "/api/schwab/ticket/trading") {
        return new Response(JSON.stringify({ error: "not set" }), { status: 500 });
      }
      if (path.startsWith("/api/news")) return ok({ my_symbols: [], sources: [], items: [] });
      return ok({});
    });

    history.replaceState(null, "", "/setup?tab=news");
    const { setup } = await import("../src/pages/setup");
    const strip = newsTickerStrip();
    const setupRoot = document.createElement("div");
    document.body.append(strip, setupRoot);

    await setup(setupRoot);
    await flush();

    expect(strip.hidden).toBe(false);
    const newsPane = setupRoot.querySelector("#setup-pane-news") as HTMLElement;
    expect(newsPane.hidden).toBe(false);
    const sw = newsPane.querySelector('[role="switch"][aria-label="News ticker"]') as HTMLButtonElement;
    expect(sw).not.toBeNull();
    expect(sw.getAttribute("aria-checked")).toBe("true");

    const hideBtn = strip.querySelector("button[data-ticker-hide]") as HTMLButtonElement;
    hideBtn.click();
    await flush();
    expect(strip.hidden).toBe(true);
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(calls.some((c) => c.method === "POST" && c.path === "/api/setup/news-ticker" && c.body?.on === false)).toBe(
      true,
    );

    sw.click();
    await flush();
    expect(strip.hidden).toBe(false);
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(calls.some((c) => c.method === "POST" && c.path === "/api/setup/news-ticker" && c.body?.on === true)).toBe(
      true,
    );
  });
});
