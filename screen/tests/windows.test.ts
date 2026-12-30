import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { singlePanel, DEFAULT_LINK } from "../src/pages/single";
import { workspace, deskPoll } from "../src/pages/workspace";
import { parseCommand, windowPath } from "../src/command";
import { chartParams, chartStateOf, openWindow, panelOf, setBusFactory, windowHref, windowMode, withParams, PANEL_KEYS, PANELS, windowHead } from "../src/windows";
import { halfHours } from "./chartlibstub";
import { clearTimersAfterEach } from "./timers";
import { pickIn, sizeOn, typeOn } from "./chartpick";

clearTimersAfterEach();

function weekdays() {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 8, 1); t <= Date.UTC(2026, 11, 4); t += 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    const i = out.length;
    out.push({ time: d.toISOString().slice(0, 10), open: 30 + (i % 3) * 0.1, high: 32, low: 29, close: 31 - (i % 2) * 0.5, volume: 1000 + i });
  }
  return out;
}

const WS = {
  mode: "paper",
  connection: { ok: true },
  disk: { state: "ok" },
  clock: { ny_day: "TUE 1 DEC", open: true, words: "NY OPEN" },
  books: [{ strategy: "bot1", value: 5000, value_src: "table books", autonomy: "auto", autonomy_src: "x", positions: [{ symbol: "GLDM", shares: 69, avg_price: 72, last_close: 72.5, src: "s", reason: "core" }] }],
  plans: [],
  orders: [{ when: "2026-12-01 open", book: "bot1", side: "BUY", shares: 1, symbol: "QQQ", instrument: "fund", order_kind: "at open", state: "saved", reason: "r", src: "t" }],
};
const LISTS = { lists: [{ id: 3, name: "Mine", items: ["SPY", "QQQ", "NVDA"].map((symbol) => ({ symbol, kind: "stock" })) }] };
const CLAUDE = { ready: true, messages: [], tool_calls: [], drafts: [], spent_today: 0, cap: 5, budget_pct: 0 };

type Body = unknown | ((path: string) => unknown);
function server(extra: Record<string, Body> = {}) {
  const calls: string[] = [];
  const table: Record<string, Body> = {
    "/api/market/bars": (p: string) => ({ symbol: new URL(p, "http://x").searchParams.get("symbol"), bars: new URL(p, "http://x").searchParams.get("size") === "1d" ? weekdays() : halfHours(), src: "made-up bars", read_at_utc: "2026-12-01T16:00:00Z", session: { day: "2026-12-01", trading: true, close: "16:00" } }),
    "/api/drawings": { drawings: [], overlays: [], cap: 100 },
    "/api/workspace": WS,
    "/api/watchlists": LISTS,
    "/api/quotes": { quotes: {} },
    "/api/news": { items: [], sources: [], my_symbols: [] },
    "/api/claude": CLAUDE,
    ...extra,
  };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    const key = Object.keys(table).sort((a, b) => b.length - a.length).find((k) => path.startsWith(k));
    if (!key) return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    const v = table[key];
    return new Response(JSON.stringify(typeof v === "function" ? (v as (p: string) => unknown)(path) : v), { status: 200 });
  });
  return calls;
}

function hub() {
  const subs = new Map<string, Set<(m: any) => void>>();
  const posted: { name: string; m: any }[] = [];
  const deliver = (name: string, m: any) => [...(subs.get(name) ?? [])].forEach((f) => f(m));
  setBusFactory((name) => ({
    post: (m) => {
      posted.push({ name, m });
      deliver(name, { ...(m as object), from: "another window" });
    },
    on: (fn) => {
      if (!subs.has(name)) subs.set(name, new Set());
      subs.get(name)!.add(fn);
      return () => subs.get(name)!.delete(fn);
    },
  }));
  return { posted, deliver };
}

const stubOpen = () => vi.spyOn(window, "open").mockImplementation(() => null);

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 40));
};

async function open(url: string) {
  history.replaceState(null, "", url);
  const root = document.createElement("main");
  const extra = document.createElement("span");
  document.body.append(extra, root);
  await singlePanel(root, panelOf(location.pathname)!, extra);
  await settle();
  return { root, extra, url: () => location.pathname + location.search };
}

const rangeBtn = (host: HTMLElement, r: string) => [...host.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === r) as HTMLButtonElement;
const pressedRange = (host: HTMLElement) => [...host.querySelectorAll(".cv-ranges button[aria-pressed=true]")].map((b) => b.textContent);
const chartSymbol = (host: HTMLElement) => host.querySelector("#wp-chart")?.textContent;

beforeEach(() => setBusFactory(null));
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  document.body.replaceChildren();
  localStorage.clear();
  setBusFactory(null);
  history.replaceState(null, "", "/");
});

describe("the addresses of windows", () => {
  it("a single panel or w=1 is a window of its own; values change in place and the rest stay", () => {
    expect(PANEL_KEYS.map((k) => PANELS[k].path)).toEqual(["/w/chart", "/w/watchlists", "/w/books", "/w/orders", "/w/news", "/w/askj", "/w/level2", "/w/trade"]);
    expect(windowMode({ pathname: "/w/news", search: "" })).toBe(true);
    expect(windowMode({ pathname: "/market", search: "?symbol=SPY&w=1" })).toBe(true);
    expect(windowMode({ pathname: "/market", search: "?symbol=SPY" })).toBe(false);
    expect(windowMode({ pathname: "/", search: "" })).toBe(false);
    expect(withParams("/options", "?symbol=SPY&w=1&link=2", { symbol: "QQQ", exp: null })).toBe("/options?symbol=QQQ&w=1&link=2");
    expect(windowHref("/ticket?symbol=SPY&side=BUY")).toBe("/ticket?symbol=SPY&side=BUY&w=1");
    expect(windowHref("/w/chart?symbol=SPY")).toBe("/w/chart?symbol=SPY");
    const s = { source: "schwab" as const, range: "5D" as const, size: "15m" as const, type: "heikin" as const, inds: ["volume" as const, "rsi" as const], ext: true };
    const kept = { range: s.range, size: s.size, type: s.type, inds: s.inds, ext: s.ext };
    expect(chartStateOf(new URLSearchParams(withParams("/w/chart", "", chartParams(s)).split("?")[1]))).toEqual(kept);
    expect(withParams("/w/chart", "?symbol=SPY&src=ibkr", chartParams({ ...s, source: "ibkr" }))).toBe("/w/chart?symbol=SPY&range=5D&size=15m&type=heikin&ind=volume%2Crsi&ext=1");
    expect(chartStateOf(new URLSearchParams("type=pie&ind=volume,nope&range=2Y&size=1D&src=kalshi&ext=yes"))).toEqual({});
  });

  it("window.open returning null (the Mac app) is not read as blocked", () => {
    const opened = stubOpen();
    expect(() => openWindow("/market?symbol=SPY")).not.toThrow();
    expect(opened).toHaveBeenCalledWith("/market?symbol=SPY&w=1", "_blank", "popup,width=1200,height=900");
    openWindow("/w/news?symbol=SPY");
    expect(opened).toHaveBeenLastCalledWith("/w/news?symbol=SPY", "_blank", "popup,width=520,height=900");
  });

  it("the command line opens a panel or a page in a window; WIN alone stays a symbol", () => {
    expect(parseCommand("win chart nvda")).toEqual({ kind: "window", path: "/w/chart", symbol: "NVDA" });
    expect(parseCommand("win orders")).toEqual({ kind: "window", path: "/w/orders", symbol: null });
    expect(parseCommand("win watchlist")).toEqual({ kind: "window", path: "/w/watchlists", symbol: null });
    expect(parseCommand("win ticket aapl")).toEqual({ kind: "window", path: "/ticket", symbol: "AAPL" });
    expect(parseCommand("WIN")).toEqual({ kind: "symbol", symbol: "WIN" });
    expect(parseCommand("win orders now please").kind).toBe("claude");
    expect(windowPath({ path: "/w/chart", symbol: "NVDA" })).toBe("/w/chart?symbol=NVDA");
  });
});

describe("each panel alone in its window", () => {
  it("the same panel the workspace builds, no key strip, its name in the window's title", async () => {
    server();
    const seen: Record<string, { area: string; title: string; link: string | null }> = {};
    for (const k of PANEL_KEYS) {
      const w = await open(k === "chart" ? "/w/chart?symbol=NVDA" : PANELS[k].path);
      const panels = w.root.querySelectorAll("section.wpanel");
      expect(panels.length).toBe(1);
      expect(w.root.querySelector("nav.fkeys")).toBeNull();
      expect(w.root.querySelector(".pop-out")).toBeNull();
      seen[k] = { area: panels[0].className, title: document.title, link: w.extra.querySelector(".link-dot")?.textContent ?? null };
      w.root.remove();
      w.extra.remove();
    }
    expect(seen).toEqual({
      chart: { area: "wpanel area-chart", title: "NVDA 1m · Chart · JZ Terminal", link: "LINK —" },
      watchlists: { area: "wpanel area-watch", title: "Watchlist · JZ Terminal", link: "LINK 1" },
      books: { area: "wpanel area-books", title: "Books · JZ Terminal", link: null },
      orders: { area: "wpanel area-orders", title: "Orders and positions · JZ Terminal", link: "LINK 1" },
      news: { area: "wpanel area-news", title: "News · JZ Terminal", link: "LINK 1" },
      askj: { area: "wpanel area-claude", title: "ASKJ · JZ Terminal", link: null },
      level2: { area: "wpanel area-level2", title: "SPY · Level 2 & Tape · JZ Terminal", link: "LINK 1" },
      trade: { area: "wpanel area-trade", title: "SPY · Quick Trade · JZ Terminal", link: "LINK 1" },
    });
    expect(DEFAULT_LINK).toEqual({ chart: "none", watchlists: "1", books: "none", orders: "1", news: "1", askj: "none", level2: "1", trade: "1" });
  });

  it("the chart alone does what it does in the workspace: menus, ranges, NEWS, OPTIONS, BUY and SELL, a box for the symbol", async () => {
    server();
    const opened = stubOpen();
    const w = await open("/w/chart?symbol=NVDA");
    const strip = w.root.querySelector(".area-chart")!;
    expect([sizeOn(strip), typeOn(strip)]).toEqual(["1m", "Candles▸"]);
    expect((strip.querySelector("a.buy") as HTMLAnchorElement).getAttribute("href")).toBe("/ticket?symbol=NVDA&side=BUY");
    expect((strip.querySelector("a.sell") as HTMLAnchorElement).getAttribute("href")).toBe("/ticket?symbol=NVDA&side=SELL");
    expect(w.root.querySelectorAll(".cv-ranges button").length).toBe(9);
    ([...strip.querySelectorAll("button")].find((b) => b.textContent === "News of NVDA") as HTMLButtonElement).click();
    expect(opened).toHaveBeenCalledWith("/w/news?symbol=NVDA", "_blank", "popup,width=520,height=900");
    const box = strip.querySelector("form.cv-sym") as HTMLFormElement;
    (box.querySelector("input") as HTMLInputElement).value = "amd";
    box.dispatchEvent(new Event("submit"));
    await settle();
    expect(chartSymbol(w.root)).toBe("3 · CHART · AMD");
    expect(new URLSearchParams(location.search).get("symbol")).toBe("AMD");
    expect(document.title).toBe("AMD 1m · Chart · JZ Terminal");
  });

  it("orders: a symbol in a row is a button that goes to the linked windows", async () => {
    server();
    const h = hub();
    const w = await open("/w/orders");
    const b = [...w.root.querySelectorAll(".area-orders button.link.sym")].map((x) => x.textContent);
    expect(b).toEqual(["QQQ", "GLDM"]);
    (w.root.querySelector(".area-orders button.link.sym") as HTMLButtonElement).click();
    expect(h.posted.filter((p) => p.name === "jz.link").map((p) => [p.m.link, p.m.symbol])).toEqual([["1", "QQQ"]]);
  });
});

describe("state in the address", () => {
  it("read from the address, written back at each change, and a reload shows the same", async () => {
    const calls = server();
    const w = await open("/w/chart?symbol=NVDA&src=ibkr&range=5Y&size=1W&type=line&ind=volume,ma50&ext=0");
    expect(calls.filter((c) => c.includes("/api/market/bars"))).toEqual(["GET /api/market/bars?symbol=NVDA&size=1d&span=5%20Y"]);
    expect(pressedRange(w.root)).toEqual(["5Y"]);
    expect(typeOn(w.root)).toBe("CandlesLine ▸");
    let q = new URLSearchParams(location.search);
    expect([q.get("range"), q.get("size"), q.get("type"), q.get("ind"), q.get("link")]).toEqual(["5Y", "1W", "line", "volume,ma50", "none"]);
    rangeBtn(w.root, "1Y").click();
    await settle();
    pickIn(w.root, "type", "Area");
    pickIn(w.root, "ind", "RSI 14");
    await settle();
    q = new URLSearchParams(location.search);
    expect([q.get("symbol"), q.get("range"), q.get("size"), q.get("type"), q.get("ind")]).toEqual(["NVDA", "1Y", "1D", "area", "volume,ma50,rsi"]);
    expect(q.get("src")).toBeNull();
    const saved = w.url();
    w.root.remove();
    localStorage.setItem("chart.type", '"bars"');
    localStorage.setItem("chart.view", JSON.stringify({ range: "5D", size: "5m" }));
    localStorage.setItem("chart.ind", '["macd"]');
    localStorage.setItem("ws.symbol", "TSLA");
    const again = await open(saved);
    expect(chartSymbol(again.root)).toBe("3 · CHART · NVDA");
    expect(pressedRange(again.root)).toEqual(["1Y"]);
    expect(sizeOn(again.root)).toBe("1D");
    expect(typeOn(again.root)).toBe("CandlesArea ▸");
    expect(again.url()).toBe(saved);
  });

  it("two chart windows with different symbols stay different after a reload", async () => {
    server();
    const a = await open("/w/chart?symbol=NVDA");
    pickIn(a.root, "type", "Line");
    await settle();
    const urlA = a.url();
    const b = await open("/w/chart?symbol=SPY");
    expect(typeOn(b.root)).toBe("CandlesLine ▸");
    pickIn(b.root, "type", "Bars");
    rangeBtn(b.root, "5Y").click();
    await settle();
    const urlB = b.url();
    expect(typeOn(a.root)).toBe("CandlesLine ▸");
    expect(pressedRange(a.root)).toEqual(["1D"]);
    a.root.remove();
    b.root.remove();
    const a2 = await open(urlA);
    const b2 = await open(urlB);
    expect([chartSymbol(a2.root), typeOn(a2.root), pressedRange(a2.root)[0]]).toEqual(["3 · CHART · NVDA", "CandlesLine ▸", "1D"]);
    expect([chartSymbol(b2.root), typeOn(b2.root), pressedRange(b2.root)[0]]).toEqual(["3 · CHART · SPY", "CandlesBars ▸", "5Y"]);
  });

  it("the workspace keeps its own symbol, list and chart in its address, before this device's last", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper" } } } });
    localStorage.setItem("ws.symbol", "GLDM");
    history.replaceState(null, "", "/?layout=DESK&symbol=QQQ&type=line&list=3&filter=fed");
    const root = document.createElement("div");
    document.body.append(root);
    await workspace(root);
    await settle();
    expect(chartSymbol(root)).toBe("3 · CHART · QQQ");
    const q = new URLSearchParams(location.search);
    expect([q.get("symbol"), q.get("type"), q.get("list"), q.get("filter"), q.get("range"), q.get("size")]).toEqual(["QQQ", "line", "3", "fed", "1D", "1m"]);
    expect(root.querySelector('.news-filters button[aria-pressed="true"]')?.textContent).toBe("FED");
    const h = hub();
    ([...root.querySelectorAll(".area-watch button.link.sym")].find((b) => b.textContent === "NVDA") as HTMLButtonElement).click();
    await settle();
    expect(chartSymbol(root)).toBe("3 · CHART · NVDA");
    expect(new URLSearchParams(location.search).get("symbol")).toBe("NVDA");
    expect(h.posted).toEqual([]);
  });

  it("each workspace panel pops out on its own address, with what it shows; the workspace keeps it", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper" } } } });
    const opened = stubOpen();
    history.replaceState(null, "", "/?layout=DESK&symbol=SPY&list=3");
    const root = document.createElement("div");
    document.body.append(root);
    await workspace(root);
    await settle();
    const pops = [...root.querySelectorAll(".wp-strip .pop-out")] as HTMLButtonElement[];
    expect(pops.map((b) => b.title)).toEqual(Array(6).fill("Open in its own window"));
    pops.forEach((b) => b.click());
    expect(opened.mock.calls.map((c) => c[0])).toEqual([
      "/w/watchlists?list=3",
      "/w/chart?symbol=SPY&range=1D&size=1m&type=candles&ind=volume&ext=0",
      "/w/level2?symbol=SPY&tab=both",
      "/w/trade?symbol=SPY",
      "/w/news?filter=mine&symbol=SPY",
      "/w/askj",
    ]);
    expect(opened.mock.calls.every((c) => c[1] === "_blank" && String(c[2]).startsWith("popup,width="))).toBe(true);
    expect(root.querySelectorAll("section.wpanel").length).toBe(6);
    expect(root.textContent).not.toMatch(/blocked/i);
  });
});

describe("a window's head", () => {
  it("has its dots only while they hide something, and they say what is not as usual there", async () => {
    const head = windowHead("NVDA 1D · Chart", false);
    document.body.append(head.el);
    expect([".win-name", ".win-about"].map((s) => head.el.querySelector(s)?.textContent)).toEqual(["Chart", "NVDA 1D"]);
    const dots = head.el.querySelector<HTMLElement>(".fold")!;
    expect(dots.hidden).toBe(true);
    const row = document.createElement("div");
    head.more(row);
    expect(dots.hidden).toBe(false);
    const says = async (odd: string, warn = false) => {
      row.dataset.odd = odd;
      row.toggleAttribute("data-odd-warn", warn);
      row.className = `x${odd}`;
      await settle();
      return dots.querySelector(".more-btn")?.textContent;
    };
    expect(await says("Sync off")).toBe("⋯Sync off");
    expect(dots.querySelector(".more-btn .warn")).toBeNull();
    expect(await says("budget full", true)).toBe("⋯budget full");
    expect(dots.querySelector(".more-btn .warn")).not.toBeNull();
    expect(await says("")).toBe("⋯");
    head.el.remove();
  });
});

describe("links between windows", () => {
  it("a tap in the watchlist window moves the charts on its link, and only those", async () => {
    server();
    const h = hub();
    const linked = await open("/w/chart?symbol=QQQ&link=1");
    const alone = await open("/w/chart?symbol=QQQ");
    const other = await open("/w/chart?symbol=QQQ&link=2");
    const watch = await open("/w/watchlists");
    expect(watch.extra.querySelector(".link-dot")?.textContent).toBe("LINK 1");
    ([...watch.root.querySelectorAll("button.link.sym")].find((b) => b.textContent === "NVDA") as HTMLButtonElement).click();
    await settle();
    expect(chartSymbol(linked.root)).toBe("3 · CHART · NVDA");
    expect(chartSymbol(alone.root)).toBe("3 · CHART · QQQ");
    expect(chartSymbol(other.root)).toBe("3 · CHART · QQQ");
    expect(watch.root.querySelector(".wl-row.on")?.textContent).toContain("NVDA");
    h.deliver("jz.link", { from: "x", link: "1", symbol: "<img src=x>" });
    await settle();
    expect(chartSymbol(linked.root)).toBe("3 · CHART · NVDA");
    const dot = linked.extra.querySelector(".link-dot") as HTMLButtonElement;
    dot.click();
    expect(dot.textContent).toBe("LINK 1");
    [...document.querySelectorAll<HTMLButtonElement>(".wp-link-pop button")].find((b) => b.textContent === "None")!.click();
    expect(dot.textContent).toBe("LINK —");
    h.deliver("jz.link", { from: "x", link: "1", symbol: "AMD" });
    await settle();
    expect(chartSymbol(linked.root)).toBe("3 · CHART · NVDA");
    const news = await open("/w/news");
    h.deliver("jz.link", { from: "x", link: "1", symbol: "AMD" });
    await settle();
    expect(news.root.querySelector(".news-filters .sym")?.textContent).toContain("AMD");
    expect(document.title).toBe("AMD · News · JZ Terminal");
  });

  it("detached /w/level2 and /w/trade sync by color group and honor ?symlock and header lock", async () => {
    server();
    const h = hub();
    const l2 = await open("/w/level2?symbol=QQQ&link=2");
    const tr = await open("/w/trade?symbol=QQQ&link=2");
    const pinned = await open("/w/level2?symbol=QQQ&link=2&symlock=MSFT");
    expect(l2.root.textContent).toContain("QQQ");
    expect(pinned.extra.querySelector(".link-ctl-wrap")?.classList.contains("is-sym-locked")).toBe(true);
    expect(pinned.extra.textContent).toContain("🔒 MSFT");

    h.deliver("jz.link", { from: "x", link: "2", symbol: "NVDA" });
    await settle();
    expect(l2.root.textContent).toContain("NVDA");
    expect(tr.url()).toContain("symbol=NVDA");
    expect(pinned.root.textContent).toContain("MSFT");
    expect(pinned.root.textContent).not.toContain("NVDA");

    // Lock /w/level2 onto NVDA via ▾ menu -> subsequent link 2 update is ignored while /w/trade moves
    (l2.extra.querySelector(".link-ctl-wrap button:last-child") as HTMLButtonElement).click();
    const pinBtn = [...document.querySelectorAll<HTMLButtonElement>(".wp-link-pop button")].find((b) => b.textContent?.includes("Pin NVDA"))!;
    pinBtn.click();
    expect(l2.extra.textContent).toContain("🔒 NVDA");

    h.deliver("jz.link", { from: "x", link: "2", symbol: "AMD" });
    await settle();
    expect(l2.root.textContent).toContain("NVDA");
    expect(tr.url()).toContain("symbol=AMD");
  });
});

describe("many windows, few calls", () => {
  it("a hidden window's books and orders are not read until it shows again", async () => {
    vi.useFakeTimers();
    const calls = server();
    let hidden = true;
    Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
    const root = document.createElement("div");
    document.body.append(root);
    const p = deskPoll(root, () => {});
    const reads = () => calls.filter((c) => c === "GET /api/workspace").length;
    expect(reads()).toBe(1);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(reads()).toBe(1);
    hidden = false;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(reads()).toBe(2);
    p.stop();
    vi.useRealTimers();
    delete (document as any).hidden;
  });
});

describe("a page torn down while its timers run", () => {
  it("the workspace's and a window's timers return quietly once window and document are gone", async () => {
    vi.useFakeTimers();
    server();
    const ws = document.createElement("main");
    document.body.append(ws);
    const mounted = workspace(ws);
    await vi.advanceTimersByTimeAsync(500);
    await mounted;
    history.replaceState(null, "", "/w/news");
    const win = document.createElement("main");
    const extra = document.createElement("span");
    document.body.append(extra, win);
    const opened = singlePanel(win, panelOf("/w/news")!, extra);
    await vi.advanceTimersByTimeAsync(500);
    await opened;
    expect(vi.getTimerCount()).toBeGreaterThan(5);

    const thrown: unknown[] = [];
    let left = -1;
    vi.stubGlobal("document", undefined);
    vi.stubGlobal("window", undefined);
    try {
      vi.advanceTimersByTime(61_000);
      await Promise.resolve();
      left = vi.getTimerCount();
    } catch (e) {
      thrown.push(e);
    } finally {
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
    expect(thrown.map(String)).toEqual([]);
    // Only the chart's status read stays; it returns on its own when the page is gone.
    expect(left).toBe(1);
  });
});
