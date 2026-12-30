import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TRADE_PRICE_EVENT } from "../src/activeBroker";
import { level2Panel } from "../src/panels/level2";
import { setServerPhase } from "../src/tradinghours";

class FakeEventSource {
  static all: FakeEventSource[] = [];
  url: string;
  listeners = new Map<string, ((ev: Event) => void)[]>();
  onerror: ((ev: Event) => void) | null = null;
  closed = false;
  constructor(url: string) {
    this.url = url;
    FakeEventSource.all.push(this);
  }
  addEventListener(kind: string, fn: (ev: Event) => void) {
    const list = this.listeners.get(kind) ?? [];
    list.push(fn);
    this.listeners.set(kind, list);
  }
  emit(kind: string, data: unknown) {
    const ev = { data: JSON.stringify(data) } as MessageEvent;
    for (const fn of this.listeners.get(kind) ?? []) fn(ev);
  }
  close() {
    this.closed = true;
  }
}

beforeEach(() => {
  FakeEventSource.all = [];
  localStorage.clear();
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

describe("level2Panel Schwab Streamer + Moomoo fallback", () => {
  it("opens Schwab book SSE, renders NASDAQ/NYSE MPIDs, fills limit price, and closes cleanly", async () => {
    const fetches: string[] = [];
    vi.stubGlobal("fetch", async (url: string) => {
      fetches.push(url);
      return new Response(JSON.stringify({ venues: [], ticks: [] }), { status: 200 });
    });
    const picked: number[] = [];
    const dispatched: CustomEvent[] = [];
    const onEv = (e: Event) => dispatched.push(e as CustomEvent);
    window.addEventListener(TRADE_PRICE_EVENT, onEv);

    const p = level2Panel({
      symbol: () => "MSFT",
      onPricePick: (px) => picked.push(px),
    });
    document.body.append(p.el);
    await vi.advanceTimersByTimeAsync(20);

    expect(FakeEventSource.all).toHaveLength(1);
    expect(FakeEventSource.all[0].url).toBe("/api/schwab/stream?symbol=MSFT&book=1");

    const es = FakeEventSource.all[0];
    es.emit("ready", {
      ok: true,
      symbol: "MSFT",
      signed_in: true,
      stream_connected: true,
      quote: { symbol: "MSFT", last: 441.52, bid: 441.5, ask: 441.55, close: 440.0, volume: 1200000, src: "Schwab Streamer (real-time)" },
      book: {
        symbol: "MSFT",
        src: "Schwab Streamer (NASDAQ + NYSE Level 2)",
        venues: [
          { exchange: "NASDAQ", bids: [{ price: 441.5, size: 300 }], asks: [{ price: 441.55, size: 200 }] },
          { exchange: "NYSE", bids: [{ price: 441.48, size: 500 }], asks: [{ price: 441.56, size: 400 }] },
        ],
      },
      recent_trades: [{ time: 1765000000, time_ms: 1765000000000, price: 441.52, size: 100, side: "BUY" }],
    });

    const txt = p.el.textContent ?? "";
    expect(txt).toContain("SCHWAB WS · LIVE");
    expect(txt).toContain("NSDQ");
    expect(p.el.querySelector(".l2-depth .mm-v")!.getAttribute("title")).toBe("NASDAQ");
    expect(txt).toContain("NYSE");
    expect(txt).toContain("441.52");
    expect(txt).toContain("B 800 / A 600");

    // Clicking bid price fills ticket price.
    const bidBtn = p.el.querySelector(".l2-px-btn.up") as HTMLButtonElement;
    bidBtn.click();
    expect(picked).toEqual([441.5]);
    expect(dispatched[0]?.detail).toEqual({ symbol: "MSFT", price: 441.5, side: "bid" });

    // Live tick prepends to Time & Sales.
    es.emit("tick", { time: 1765000005, time_ms: 1765000005000, price: 441.55, size: 250, side: "BUY" });
    expect(p.el.querySelector(".l2-tape-tbl tbody tr")?.textContent).toContain("441.55");
    expect(p.el.querySelector(".l2-tape-tbl tbody tr")?.textContent).toContain("250");
    expect(p.el.querySelector<HTMLElement>(".l2-quote")!.title).toContain("Previous close");

    // Symbol switch closes old EventSource and opens a new one.
    p.show("NVDA");
    await vi.advanceTimersByTimeAsync(20);
    expect(es.closed).toBe(true);
    expect(FakeEventSource.all[1].url).toBe("/api/schwab/stream?symbol=NVDA&book=1");

    // Pause closes active stream; stop closes permanently.
    p.setPaused(true);
    expect(FakeEventSource.all[1].closed).toBe(true);
    p.setPaused(false);
    expect(FakeEventSource.all[2].url).toBe("/api/schwab/stream?symbol=NVDA&book=1");
    p.stop();
    expect(FakeEventSource.all[2].closed).toBe(true);
    window.removeEventListener(TRADE_PRICE_EVENT, onEv);
    expect(fetches.filter((u) => u.startsWith("/api/moomoo/book"))).toHaveLength(0);
  });

  it("falls back to Moomoo in AUTO when Schwab L2 is empty, then upgrades when Schwab book arrives", async () => {
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.startsWith("/api/moomoo/book")) {
        return new Response(
          JSON.stringify({
            symbol: "AAPL",
            venues: [{ exchange: "TOTALVIEW", bids: [{ price: 225.1, size: 100 }], asks: [{ price: 225.12, size: 150 }] }],
            src: "Moomoo order book",
          }),
          { status: 200 },
        );
      }
      if (url.startsWith("/api/moomoo/ticks")) {
        return new Response(
          JSON.stringify({
            symbol: "AAPL",
            ticks: [{ time: 1765000010, price: 225.11, size: 40, side: "SELL" }],
            src: "Moomoo ticks",
          }),
          { status: 200 },
        );
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    const p = level2Panel({ symbol: () => "AAPL" });
    document.body.append(p.el);
    await vi.advanceTimersByTimeAsync(20);

    const es = FakeEventSource.all[0];
    es.emit("ready", { ok: true, symbol: "AAPL", signed_in: true, stream_connected: true, book: null, recent_trades: [] });
    await vi.advanceTimersByTimeAsync(20);

    expect(p.el.textContent).toContain("MOOMOO");
    expect(p.el.textContent).toContain("TOTALVIEW");

    // When Schwab L2 depth arrives later, it automatically replaces Moomoo.
    es.emit("book", {
      symbol: "AAPL",
      src: "Schwab Streamer (NASDAQ + NYSE Level 2)",
      venues: [{ exchange: "ARCA", bids: [{ price: 225.11, size: 700 }], asks: [{ price: 225.12, size: 300 }] }],
    });
    expect(p.el.textContent).toContain("SCHWAB WS · LIVE");
    expect(p.el.textContent).toContain("ARCA");

    // Source selector switches to MOOMOO and closes Schwab stream.
    const sel = p.el.querySelector(".l2-src-sel") as HTMLSelectElement;
    sel.value = "moomoo";
    sel.dispatchEvent(new Event("change"));
    expect(es.closed).toBe(true);
    expect(localStorage.getItem("ts.l2.source")).toBe("moomoo");

    p.stop();
  });

  it("defaults to 30 rows, expands to ALL or shrinks to 15 without reconnecting, and persists depth", async () => {
    const fetches: string[] = [];
    vi.stubGlobal("fetch", async (url: string) => {
      fetches.push(url);
      return new Response(JSON.stringify({ venues: [], ticks: [] }), { status: 200 });
    });

    const bids = Array.from({ length: 45 }, (_, i) => ({ price: 2.0 - i * 0.01, size: 100 + i }));
    const asks = Array.from({ length: 45 }, (_, i) => ({ price: 2.01 + i * 0.01, size: 200 + i }));

    // A panel that is all Level 2 has room for more, until a depth is chosen.
    const whole = level2Panel({ symbol: () => "ALT", bare: true });
    expect(whole.el.querySelector<HTMLSelectElement>(".l2-depth-sel")!.value).toBe("50");
    whole.stop();
    FakeEventSource.all.length = 0;

    const p = level2Panel({ symbol: () => "ALT" });
    document.body.append(p.el);
    await vi.advanceTimersByTimeAsync(20);

    const es = FakeEventSource.all[0];
    es.emit("ready", {
      ok: true,
      symbol: "ALT",
      signed_in: true,
      stream_connected: true,
      book: {
        symbol: "ALT",
        src: "Schwab Streamer (NASDAQ + NYSE Level 2)",
        venues: [{ exchange: "ARCX", bids, asks }],
      },
      recent_trades: Array.from({ length: 60 }, (_, i) => ({ time: 1765000000 - i, price: 10, size: 100, side: "BUY" })),
    });

    // The tape by itself has the panel, so it shows every print it has.
    const prints = () => p.el.querySelectorAll(".l2-tape-tbl tbody tr").length;
    const tab = (label: string) => [...p.el.querySelectorAll("button")].find((b) => b.textContent === label)!.click();
    expect(prints()).toBe(30);
    tab("TAPE");
    expect(prints()).toBe(60);
    tab("BOTH");

    const depthSel = p.el.querySelector(".l2-depth-sel") as HTMLSelectElement;
    expect(depthSel).toBeTruthy();
    expect(depthSel.value).toBe("30");
    expect(p.el.querySelectorAll(".l2-depth tbody tr")).toHaveLength(30);
    expect(p.el.querySelector(".l2-depth-meta")?.textContent).toBe("30/45 rows");

    const fetchesBefore = fetches.length;
    depthSel.value = "all";
    depthSel.dispatchEvent(new Event("change"));
    expect(FakeEventSource.all).toHaveLength(1);
    expect(fetches).toHaveLength(fetchesBefore);
    expect(p.el.querySelectorAll(".l2-depth tbody tr")).toHaveLength(45);
    expect(p.el.querySelector(".l2-depth-meta")?.textContent).toBe("45 rows");
    expect(localStorage.getItem("ts.l2.depth")).toBe("all");

    depthSel.value = "15";
    depthSel.dispatchEvent(new Event("change"));
    expect(p.el.querySelectorAll(".l2-depth tbody tr")).toHaveLength(15);
    expect(p.el.querySelector(".l2-depth-meta")?.textContent).toBe("15/45 rows");
    expect(localStorage.getItem("ts.l2.depth")).toBe("15");

    p.stop();

    // Fresh panel restores saved depth from localStorage.
    localStorage.setItem("ts.l2.depth", "50");
    const p2 = level2Panel({ symbol: () => "ALT" });
    document.body.append(p2.el);
    await vi.advanceTimersByTimeAsync(20);
    const depthSel2 = p2.el.querySelector(".l2-depth-sel") as HTMLSelectElement;
    expect(depthSel2.value).toBe("50");
    FakeEventSource.all[1].emit("ready", {
      ok: true,
      symbol: "ALT",
      signed_in: true,
      stream_connected: true,
      book: {
        symbol: "ALT",
        src: "Schwab Streamer (NASDAQ + NYSE Level 2)",
        venues: [{ exchange: "ARCX", bids, asks }],
      },
      recent_trades: [],
    });
    expect(p2.el.querySelectorAll(".l2-depth tbody tr")).toHaveLength(45);
    expect(p2.el.querySelector(".l2-depth-meta")?.textContent).toBe("45 rows");
    p2.stop();
  });

  it("a book whose stream stopped is dim and says so until it is back, and an old quote is marked", async () => {
    vi.stubGlobal("fetch", async () => new Response("{}", { status: 200 }));
    setServerPhase("regular");
    const p = level2Panel({ symbol: () => "ABCD" });
    document.body.append(p.el);
    await vi.advanceTimersByTimeAsync(20);
    const venues = [{ exchange: "NASDAQ", bids: [{ price: 5, size: 100 }], asks: [{ price: 5.01, size: 100 }] }];
    const es = FakeEventSource.all[0];
    es.emit("ready", { stream_connected: true, quote: { last: 5, age_s: 0 }, book: { venues }, recent_trades: [] });
    const bookEl = p.el.querySelector(".l2-book")!;
    expect(bookEl.classList.contains("is-lost")).toBe(false);
    expect(bookEl.querySelector(".warn")).toBeNull();
    es.emit("status", { stream_connected: false });
    expect(bookEl.classList.contains("is-lost")).toBe(true);
    expect(bookEl.querySelector(".warn")!.textContent).toBe("● not live");
    es.emit("quote", { last: 5.02, age_s: 90 });
    expect(p.el.querySelector(".l2-quote")!.textContent).toContain("old 2 min");
    es.emit("book", { venues });
    expect(bookEl.classList.contains("is-lost")).toBe(false);
    p.stop();
    setServerPhase(null);
  });

  it("sorts equal-price asks largest size first to match bids", async () => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ venues: [], ticks: [] }), { status: 200 }));

    const p = level2Panel({ symbol: () => "ALT" });
    document.body.append(p.el);
    await vi.advanceTimersByTimeAsync(20);

    FakeEventSource.all[0].emit("ready", {
      ok: true,
      symbol: "ALT",
      signed_in: true,
      stream_connected: true,
      book: {
        symbol: "ALT",
        src: "Schwab Streamer (NASDAQ + NYSE Level 2)",
        venues: [
          { exchange: "AMEX", bids: [{ price: 1.61, size: 100 }], asks: [{ price: 1.62, size: 100 }] },
          { exchange: "ARCX", bids: [{ price: 1.61, size: 11900 }], asks: [{ price: 1.62, size: 17200 }] },
          { exchange: "NSDQ", bids: [{ price: 1.61, size: 1600 }], asks: [{ price: 1.62, size: 7826 }] },
        ],
      },
      recent_trades: [],
    });

    const rows = [...p.el.querySelectorAll(".l2-depth tbody tr")];
    expect(rows).toHaveLength(3);
    const askVenues = rows.map((tr) => tr.children[5]?.textContent);
    const bidVenues = rows.map((tr) => tr.children[0]?.textContent);
    expect(bidVenues).toEqual(["ARCX", "NSDQ", "AMEX"]);
    expect(askVenues).toEqual(["ARCX", "NSDQ", "AMEX"]);

    p.stop();
  });
});

describe("level2Panel Moomoo gateway", () => {
  const GW = "/api/moomoo/gateway/stream?symbol=ABCD";
  const book = (bid: number, ask: number, extra: object = {}) => ({
    symbol: "ABCD",
    connected: true,
    said: null,
    venues: [{ exchange: "MOOMOO", bids: [{ price: bid, size: 300 }], asks: [{ price: ask, size: 200 }] }],
    time_ms: Date.parse("2026-01-05T14:40:08Z"),
    src: "Moomoo's gateway",
    ...extra,
  });
  const away = { symbol: "ABCD", connected: false, said: "Moomoo's gateway is not reached", venues: [], time_ms: null };
  const open = () => FakeEventSource.all.filter((e) => !e.closed).map((e) => e.url);
  const last = (url: string) => FakeEventSource.all.filter((e) => e.url === url).at(-1)!;
  let fetches: string[] = [];

  beforeEach(() => {
    fetches = [];
    vi.stubGlobal("fetch", async (url: string) => {
      fetches.push(url);
      const web = { venues: [{ exchange: "ARCA", bids: [{ price: 4.5, size: 10 }], asks: [{ price: 4.6, size: 10 }] }], ticks: [] };
      return new Response(JSON.stringify(url.startsWith("/api/moomoo/book") ? web : {}), { status: 200 });
    });
  });

  async function shown(source?: string) {
    if (source) localStorage.setItem("ts.l2.source", source);
    const p = level2Panel({ symbol: () => "ABCD" });
    document.body.append(p.el);
    await vi.advanceTimersByTimeAsync(20);
    return p;
  }

  it("picked by name, it alone gives the book, with its time and no venue", async () => {
    const p = await shown("gateway");
    expect(open()).toEqual([GW]);
    expect(p.el.textContent).toContain("Reaching Moomoo's gateway");
    last(GW).emit("book", book(5, 5.01));
    const txt = p.el.querySelector(".l2-book")!.textContent!;
    expect(txt).toContain("MOOMOO GATEWAY");
    expect(txt).toContain("9:40:08 am");
    expect(txt).toContain("B 300 / A 200");
    expect(txt).not.toMatch(/LOCKED|CROSSED/);
    expect(fetches.some((u) => u.startsWith("/api/moomoo/book"))).toBe(false);
    p.stop();
    expect(open()).toEqual([]);
  });

  it("a lost gateway leaves no price to click, and a new book brings them back", async () => {
    const p = await shown("gateway");
    last(GW).emit("book", book(5, 5.01));
    expect(p.el.querySelectorAll(".l2-depth .l2-px-btn")).toHaveLength(2);
    last(GW).emit("book", away);
    expect(p.el.querySelectorAll(".l2-depth .l2-px-btn")).toHaveLength(0);
    expect(p.el.textContent).toContain("Moomoo's gateway is not reached");
    last(GW).emit("book", book(5.02, 5.03));
    expect(p.el.querySelector(".l2-depth .l2-px-btn.up")!.textContent).toBe("5.02");
    p.stop();
  });

  it("a failed stream clears the book, rests, then opens again", async () => {
    const p = await shown("gateway");
    last(GW).emit("book", book(5, 5.01));
    last(GW).onerror!(new Event("error"));
    expect(open()).toEqual([]);
    expect(p.el.querySelectorAll(".l2-depth .l2-px-btn")).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(open()).toEqual([]);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(open()).toEqual([GW]);
    p.stop();
  });

  it("says when the best bid meets or passes the best ask", async () => {
    const p = await shown("gateway");
    last(GW).emit("book", book(5, 5));
    expect(p.el.textContent).toContain("LOCKED");
    last(GW).emit("book", book(5.01, 5));
    expect(p.el.textContent).toContain("CROSSED");
    p.stop();
  });

  it("AUTO asks the gateway only while Schwab has no book, over Moomoo's web data", async () => {
    const p = await shown();
    const schwab = FakeEventSource.all[0];
    expect(open()).toEqual([schwab.url]);
    schwab.emit("ready", { stream_connected: true, book: null, recent_trades: [] });
    await vi.advanceTimersByTimeAsync(20);
    expect(open()).toEqual([schwab.url, GW]);
    expect(p.el.querySelector(".l2-depth .l2-px-btn.up")!.textContent).toBe("4.50");
    last(GW).emit("book", book(5, 5.01));
    fetches = [];
    await vi.advanceTimersByTimeAsync(6_000);
    expect(p.el.querySelector(".l2-depth .l2-px-btn.up")!.textContent).toBe("5.00");
    expect(fetches.some((u) => u.startsWith("/api/moomoo/book"))).toBe(false);
    last(GW).emit("book", away);
    await vi.advanceTimersByTimeAsync(3_000);
    expect(p.el.querySelector(".l2-depth .l2-px-btn.up")!.textContent).toBe("4.50");
    schwab.emit("book", { venues: [{ exchange: "NSDQ", bids: [{ price: 5.05, size: 1 }], asks: [{ price: 5.06, size: 1 }] }] });
    expect(open()).toEqual([schwab.url]);
    expect(p.el.textContent).toContain("SCHWAB WS");
    p.stop();
  });

  it("SCHWAB and MOOMOO never open the gateway, and leaving it closes it", async () => {
    for (const s of ["schwab", "moomoo"]) {
      const p = await shown(s);
      await vi.advanceTimersByTimeAsync(6_000);
      expect(FakeEventSource.all.some((e) => e.url === GW)).toBe(false);
      p.stop();
    }
    const p = await shown("gateway");
    const sel = p.el.querySelector(".l2-src-sel") as HTMLSelectElement;
    expect(open()).toEqual([GW]);
    sel.value = "moomoo";
    sel.dispatchEvent(new Event("change"));
    await vi.advanceTimersByTimeAsync(20);
    expect(open()).toEqual([]);
    expect(localStorage.getItem("ts.l2.source")).toBe("moomoo");
    p.stop();
  });

  it("a paused panel holds no slot and shows no old book", async () => {
    const p = await shown("gateway");
    last(GW).emit("book", book(5, 5.01));
    p.setPaused(true);
    expect(open()).toEqual([]);
    expect(p.el.querySelectorAll(".l2-depth .l2-px-btn")).toHaveLength(0);
    p.setPaused(false);
    await vi.advanceTimersByTimeAsync(20);
    expect(open()).toEqual([GW]);
    p.stop();
  });

  it("keeps the pressed price in place until the press ends", async () => {
    const picked: number[] = [];
    localStorage.setItem("ts.l2.source", "gateway");
    const p = level2Panel({ symbol: () => "ABCD", onPricePick: (x) => picked.push(x) });
    document.body.append(p.el);
    await vi.advanceTimersByTimeAsync(20);
    last(GW).emit("book", book(5, 5.01));
    const btn = p.el.querySelector(".l2-depth .l2-px-btn.up") as HTMLButtonElement;
    btn.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    last(GW).emit("book", book(5.02, 5.03));
    expect(btn.isConnected).toBe(true);
    window.dispatchEvent(new Event("pointerup"));
    btn.click();
    await vi.advanceTimersByTimeAsync(5);
    expect(picked).toEqual([5]);
    expect(p.el.querySelector(".l2-depth .l2-px-btn.up")!.textContent).toBe("5.02");
    p.stop();
  });

  it("a press never keeps a lost book, another symbol's price, or a still picture", async () => {
    localStorage.setItem("ts.l2.source", "gateway");
    let sym = "ABCD";
    const p = level2Panel({ symbol: () => sym });
    document.body.append(p.el);
    await vi.advanceTimersByTimeAsync(20);
    const up = () => p.el.querySelector(".l2-depth .l2-px-btn.up");
    const press = (button = 0) => up()!.dispatchEvent(Object.assign(new Event("pointerdown", { bubbles: true }), { button }));

    last(GW).emit("book", book(5, 5.01));
    press(2);
    last(GW).emit("book", book(5.02, 5.03));
    expect(up()!.textContent).toBe("5.02");

    press();
    last(GW).emit("book", book(5.04, 5.05));
    expect(up()!.textContent).toBe("5.02");
    await vi.advanceTimersByTimeAsync(900);
    expect(up()!.textContent).toBe("5.04");

    press();
    last(GW).emit("book", away);
    expect(up()).toBeNull();

    last(GW).emit("book", book(5.06, 5.07));
    press();
    sym = "WXYZ";
    p.show(sym);
    expect(up()).toBeNull();
    p.stop();
  });
});
