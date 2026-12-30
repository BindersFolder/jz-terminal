import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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

import {
  setEventSourceFactory,
  stopNewsStream,
  type EventSourceLike,
} from "../src/newsstream";
import { chimes, scannerPage, setSoundChoice, sortScannerRows } from "../src/pages/scanner";
import { newsTickerStrip, stopNewsTicker } from "../src/ticker";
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

const row = (lane: string) => ({
  symbol: "ABCD",
  rank: 1,
  price: 7.25,
  change_pct: 28.0,
  relvol: 8.4,
  relvol_days: 50,
  volume: 2_400_000,
  float: { state: "known", shares: 6_000_000, as_of: "2026-12-01", source: "SEC" },
  news: { state: "found", at: "2026-12-04T14:00:00Z", source: "SEC" },
  news_fresh: null,
  news_lane: { lane, label: lane },
  score: { shown: "4/5", group: "one_short", checks: [["news", "fail"]] },
  missing: [],
  src_line: "quotes",
});

function stubSources() {
  const opened: FakeEventSource[] = [];
  setEventSourceFactory((url) => {
    const es = new FakeEventSource(url);
    opened.push(es);
    return es;
  });
  setBusFactory(() => ({ post: () => {}, on: () => () => {} }));
  return opened;
}

describe("ticker teardown and pagehide", () => {
  it("stopNewsTicker ends the strip's subscriptions and the stream with no later event; each strip ends alone", async () => {
    const opened = stubSources();
    answer({ "/api/news": { my_symbols: [], items: [], sources: [] } });
    const strip = newsTickerStrip();
    document.body.append(strip);
    await flush();
    expect(opened.length).toBe(1);
    expect(opened[0].closed).toBe(false);
    stopNewsTicker();
    expect(opened[0].closed).toBe(true);

    const a = newsTickerStrip();
    const b = newsTickerStrip();
    document.body.append(a, b);
    await flush();
    opened[opened.length - 1].emit("news", {
      items: [{ id: 9, published_at: new Date().toISOString(), source: "ALPACA", headline: "ZZZZ moves", link: null, symbols: ["ZZZZ"], card: "ZZZZ", topics: [] }],
    });
    expect([a, b].map((s) => s.textContent!.includes("ZZZZ moves"))).toEqual([true, true]);
    stopNewsTicker(a);
    expect(opened[opened.length - 1].closed).toBe(false);
    stopNewsTicker(b);
    expect(opened[opened.length - 1].closed).toBe(true);
  });

  it("one story from two sources, minutes apart but with one link, shows once", async () => {
    const opened = stubSources();
    answer({ "/api/news": { my_symbols: [], items: [], sources: [] } });
    const strip = newsTickerStrip();
    document.body.append(strip);
    await flush();
    const at = Date.now() - 600_000;
    const link = "https://www.prnewswire.com/made-up-1";
    const of = (id: number, source: string, minutes: number, headline: string, of_link = link) =>
      ({ id, published_at: new Date(at + minutes * 60_000).toISOString(), source, headline, link: of_link, symbols: ["ZZZZ"], card: "ZZZZ", topics: [] });
    const send = (item: any) => opened[opened.length - 1].emit("news", { items: [item] });
    send(of(1, "WIREALPHA", 0, "ZZZZ moves"));
    send(of(2, "MARKETNEWS", 4, "ZZZZ MOVES again"));
    send(of(3, "MARKETNEWS", 4, "ZZZZ opens a plant", "https://www.prnewswire.com/made-up-2"));
    await flush();
    expect(strip.textContent).toContain("ZZZZ moves");
    expect(strip.textContent).not.toContain("ZZZZ MOVES again");
    expect(strip.textContent).toContain("ZZZZ opens a plant");
  });

  it("pagehide closes the stream", async () => {
    const opened = stubSources();
    answer({ "/api/news": { my_symbols: [], items: [], sources: [] } });
    document.body.append(newsTickerStrip());
    await flush();
    expect(opened[0].closed).toBe(false);
    window.dispatchEvent(new Event("pagehide"));
    expect(opened[0].closed).toBe(true);
  });
});

describe("scanner live news under another lane", () => {
  it("drops a row that moved to Fresh from the Older lane, keeps the MY OWN boxes as typed", async () => {
    const opened = stubSources();
    const nowIso = new Date().toISOString();
    answer({
      "/api/scanner/alerts": { on: true, sound: false, newest_id: 1, kinds: [], alerts: [] },
      "/api/scanner/quote": { on: false },
      "/api/scanner/checklist": { items: [], checked: [] },
      "/api/scanner": {
        on: true,
        preset: "MY OWN",
        sort: "rank",
        news_lane: "older",
        news_lane_counts: { all: 1, fresh: 0, older: 1, none: 0 },
        thresholds: { up_min_pct: 10, relvol_min: 5, price_min: 2, price_max: 20, float_max: 20e6 },
        rows: [row("older")],
        reversal_lane: { count: 0, rows: [] },
      },
    });
    history.replaceState(null, "", "/scanner");
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    expect(root.querySelector('tr[data-s="ABCD"]')).not.toBeNull();
    const box = root.querySelector('input.th') as HTMLInputElement;
    expect(box).not.toBeNull();
    box.value = "33";

    opened[0].emit("news", {
      items: [{ id: 700, published_at: nowIso, source: "ALPACA", headline: "ABCD wins contract", link: null, symbols: ["ABCD"], card: "ABCD", topics: [] }],
    });
    expect(root.querySelector('tr[data-s="ABCD"]')).toBeNull();
    expect((root.querySelector("input.th") as HTMLInputElement).value).toBe("33");
  });
});

describe("scanner live news and the active sort", () => {
  it("sorts like the server for the current key, a row without the number last, rank left alone", () => {
    const rows: any[] = [{ symbol: "N" }, { symbol: "B", relvol: 5 }, { symbol: "A", relvol: 9 }];
    sortScannerRows(rows, "relvol");
    expect(rows.map((r) => r.symbol)).toEqual(["A", "B", "N"]);
    const p: any[] = [{ symbol: "H", price: 9 }, { symbol: "L", price: 2 }];
    sortScannerRows(p, "price");
    expect(p.map((r) => r.symbol)).toEqual(["L", "H"]);
    const k: any[] = [{ symbol: "Z" }, { symbol: "Y" }];
    sortScannerRows(k, "rank");
    expect(k.map((r) => r.symbol)).toEqual(["Z", "Y"]);
  });

  it("puts the row in the place the sort gives after live news, and a typed MY OWN box stays", async () => {
    const opened = stubSources();
    const nowIso = new Date().toISOString();
    const mk = (symbol: string, relvol: number, rank: number) => ({ ...row("fresh"), symbol, relvol, rank });
    answer({
      "/api/scanner/alerts": { on: true, sound: false, newest_id: 1, kinds: [], alerts: [] },
      "/api/scanner/quote": { on: false },
      "/api/scanner/checklist": { items: [], checked: [] },
      "/api/scanner": {
        on: true,
        preset: "MY OWN",
        sort: "relvol",
        news_lane: "all",
        news_lane_counts: { all: 2, fresh: 2, older: 0, none: 0 },
        thresholds: { up_min_pct: 10, relvol_min: 5, price_min: 2, price_max: 20, float_max: 20e6 },
        rows: [mk("LOWR", 5, 1), mk("HIGH", 9, 2)],
        reversal_lane: { count: 0, rows: [] },
      },
    });
    history.replaceState(null, "", "/scanner");
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    const order = () => [...root.querySelectorAll("tr[data-s]")].map((r) => r.getAttribute("data-s"));
    const box = root.querySelector("input.th") as HTMLInputElement;
    box.value = "44";
    opened[0].emit("news", {
      items: [{ id: 701, published_at: nowIso, source: "ALPACA", headline: "LOWR news", link: null, symbols: ["LOWR"], card: "LOWR", topics: [] }],
    });
    expect(order()).toEqual(["HIGH", "LOWR"]);
    expect((root.querySelector("input.th") as HTMLInputElement).value).toBe("44");
  });
});

describe("the 5-Pillars alerts over the live connection", () => {
  /** The kinds of the kept alerts, oldest first; an alert's id is its place here. */
  let kept: string[];
  let failing: boolean;
  let asks: string[];
  let played: string[];
  let quote: Promise<void> | null;
  let opened: FakeEventSource[];
  let root: HTMLElement;
  const tick = (ms: number) => vi.advanceTimersByTimeAsync(ms);
  const alertAsks = () => asks.filter((u) => u.startsWith("/api/scanner/alerts")).length;
  const alertHost = () => root.querySelector<HTMLElement>(".sc-alert-scroll")!;
  const tell = (...kinds: string[]) => {
    for (const k of kinds) {
      kept.push(k);
      opened[0].emit("scanner", { kept: true });
    }
  };

  beforeEach(() => {
    vi.useFakeTimers();
    kept = ["hit"];
    failing = false;
    asks = [];
    played = [];
    quote = null;
    opened = stubSources();
    vi.spyOn(chimes, "play").mockImplementation((k) => (played.push(k), true));
    vi.stubGlobal("fetch", async (path: string) => {
      asks.push(path);
      const reply = (d: unknown, status = 200) => new Response(JSON.stringify(d), { status });
      if (path.startsWith("/api/scanner/alerts")) {
        if (failing) return reply({ error: "the store is busy" }, 503);
        const after = new URL(path, "http://x").searchParams.get("after");
        const kinds = after === null ? [] : kept.slice(Number(after));
        return reply({ on: true, sound: true, newest_id: kept.length, kinds: [], alerts: [], fresh: { count: kinds.length, kinds } });
      }
      if (path.startsWith("/api/scanner/quote")) await quote;
      if (path === "/api/scanner" || path.startsWith("/api/scanner?")) return reply({ on: true, rows: [], reversal_lane: { count: 0, rows: [] } });
      return reply({ on: false, items: [], checked: [] });
    });
    root = document.createElement("div");
    document.body.append(root);
  });
  afterEach(async () => {
    root.remove();
    await tick(5000);
    vi.useRealTimers();
    vi.restoreAllMocks();
  });
  const start = async () => {
    void scannerPage(root);
    await tick(100);
  };

  it("alerts found together ring once, with the strongest sound, and those close behind once more", async () => {
    setSoundChoice("halt", "alarm");
    await start();
    expect(played).toEqual([]);
    tell("hit", "halt", "hit");
    await tick(100);
    expect(played).toEqual(["alarm"]);
    tell("hit");
    await tick(100);
    tell("hit");
    await tick(100);
    expect(played).toEqual(["alarm"]);
    await tick(3000);
    expect(played).toEqual(["alarm", "chime"]);
  });

  it("an alert told while its list is in use rings at once, and is shown when the hand has left", async () => {
    await start();
    const inUse = alertHost().querySelector<HTMLElement>("button")!;
    inUse.focus();
    tell("hit");
    await tick(100);
    expect(played).toEqual(["chime"]);
    expect(inUse.isConnected).toBe(true);
    await tick(5000);
    expect(inUse.isConnected).toBe(true);
    inUse.blur();
    await tick(5000);
    expect(inUse.isConnected).toBe(false);
    expect(played).toEqual(["chime"]);
  });

  it("a control in the list still shows what it asked for, also while another read is on its way", async () => {
    await start();
    const sort = alertHost().querySelector<HTMLElement>('[data-alert-sort]:not([data-alert-sort="time"])')!;
    sort.focus();
    tell("hit");
    sort.click();
    await tick(100);
    expect(asks.filter((u) => u.includes(`sort=${sort.dataset.alertSort}`))).toHaveLength(1);
    expect(sort.isConnected).toBe(false);
  });

  it("a read that failed is tried again at the next refresh", async () => {
    await start();
    const light = () => root.querySelector<HTMLElement>(".sc-top .scan-light")!;
    failing = true;
    tell("hit");
    await tick(100);
    expect(light().textContent).toContain("the store is busy");
    expect(light().dataset.tone).toBe("bad");
    failing = false;
    await tick(5000);
    expect(light().textContent).not.toContain("the store is busy");
    expect(played).toEqual(["chime"]);
  });

  it("hears an alert kept while the rest of the page is still being read", async () => {
    history.replaceState(null, "", "/scanner?symbol=ABCD");
    let go!: () => void;
    quote = new Promise((r) => (go = r));
    await start();
    tell("hit");
    await tick(100);
    expect(played).toEqual(["chime"]);
    go();
  });

  it("a page just left neither asks nor rings", async () => {
    await start();
    tell("hit");
    await tick(100);
    tell("hit");
    await tick(100);
    const before = alertAsks();
    root.remove();
    tell("hit");
    await tick(3000);
    expect(alertAsks()).toBe(before);
    expect(played).toEqual(["chime"]);
  });
});
