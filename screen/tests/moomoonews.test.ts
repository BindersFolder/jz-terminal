import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  document.body.innerHTML = "";
});

const tick = async (n = 10) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
const page = ["https://www.", "moo", "moo.com/news/post/9"].join("");

const moomooNews = {
  symbol: "AAPL",
  items: [
    { source: "MOOMOO", kind: "research", id: "9", headline: 'Rises <img src=x onerror="window.hit=1">', published_at: "2026-12-04T15:00:00+00:00", link: page, symbols: ["AAPL"] },
    { source: "MOOMOO", kind: "notices", id: "8", headline: "Annual meeting", published_at: null, link: null, symbols: ["AAPL"] },
  ],
  kinds: { news: { problem: "Moomoo's news search answered code 7" } },
};

function serve(asked: string[], mm: unknown = moomooNews) {
  vi.stubGlobal("fetch", async (path: string) => {
    asked.push(path);
    if (path.startsWith("/api/moomoo/news")) return ok(mm);
    if (path.startsWith("/api/news"))
      return ok({ items: [{ id: 1, source: "FINNHUB", headline: "Stored one", published_at: "2026-12-04T14:00:00+00:00", symbols: ["AAPL"], link: "https://example.com/a" }], sources: [], my_symbols: [] });
    return ok({});
  });
}

describe("Moomoo in the news panel", () => {
  it("the symbol in view gets Moomoo's news, notices and research as plain text beside the stored rows", async () => {
    const asked: string[] = [];
    serve(asked);
    const { newsView } = await import("../src/news");
    const v = newsView({ symbol: "AAPL" });
    document.body.append(v.el);
    await v.refresh();
    expect(asked).toContain("/api/moomoo/news?symbol=AAPL");
    const rows = [...v.el.querySelectorAll("ul.news li")];
    expect(rows.length).toBe(3);
    expect(rows[0].hasAttribute("data-moomoo")).toBe(true);
    expect(rows[0].textContent).toContain("MOOMOO");
    expect(rows[0].textContent).toContain("research");
    expect(rows[0].textContent).toContain('Rises <img src=x onerror="window.hit=1">');
    expect(v.el.querySelector("img")).toBeNull();
    expect(rows[1].textContent).toContain("Stored one");
    expect(rows[2].textContent).toContain("notice");
    expect(v.el.querySelector(".hint-tip")!.textContent).toContain("Moomoo news: Moomoo's news search answered code 7");
    expect(v.el.textContent).toContain("1 headlines · 2 from Moomoo");
    (rows[0].querySelector("button.nhead") as HTMLButtonElement).click();
    const a = v.el.querySelector(".nreader a") as HTMLAnchorElement;
    expect(a.textContent).toBe("Open on Moomoo");
    expect(a.getAttribute("href")).toBe(page);
    expect(a.getAttribute("target")).toBe("_blank");
    expect(a.getAttribute("rel")).toBe("noopener noreferrer");
    v.stop();
  });

  it("asks Moomoo nothing without a symbol in view, and shows nothing when it is off on Setup", async () => {
    const asked: string[] = [];
    serve(asked, { symbol: "AAPL", off: true, items: [], words: "Moomoo news is off on Setup: nothing was asked" });
    const { newsView } = await import("../src/news");
    const v = newsView({ filter: "all" });
    document.body.append(v.el);
    await v.refresh();
    expect(asked.some((p) => p.startsWith("/api/moomoo/news"))).toBe(false);
    v.setSymbol("AAPL");
    await tick();
    expect(asked).toContain("/api/moomoo/news?symbol=AAPL");
    expect(v.el.querySelector("[data-moomoo]")).toBeNull();
    expect(v.el.querySelector(".hint-tip")!.textContent).not.toContain("Moomoo news:");
    v.stop();
  });

  it("a symbol Moomoo does not take says so quietly", async () => {
    const asked: string[] = [];
    serve(asked, { symbol: "1234", items: [], odd: true, words: "not a Moomoo symbol" });
    const { newsView } = await import("../src/news");
    const v = newsView({ symbol: "1234" });
    document.body.append(v.el);
    await v.refresh();
    expect(v.el.querySelector(".hint-tip")!.textContent).toContain("Moomoo news: not a Moomoo symbol");
    expect(v.el.querySelector(".note.warn")).toBeNull();
    expect(v.el.textContent).not.toContain("US symbols");
    v.stop();
  });
});

describe("Moomoo on Setup and the chart's BOOK", () => {
  it("the Moomoo news card says when it last searched as a plain clock time", async () => {
    vi.stubGlobal("fetch", async () => ok({}));
    const { moomooNewsCard, newsSwitches } = await import("../src/pages/setupcards");
    const sw = newsSwitches([
      { code: "MOOMOO", on: true, state: "ok", detail: "AAPL news: 2 items", checked_at: "2026-12-15T04:45:01.123456789+00:00", src: "vendor_marks", searches: { used: 1, ceiling: 20 } },
    ]);
    const el = moomooNewsCard(sw);
    expect(el.textContent).toContain("AAPL news: 2 items (11:45 pm)");
    expect(el.textContent).not.toContain("2026-12-15T");
  });

  it("the MOOMOO broker chip says no key, not tested, connected or test failed", async () => {
    vi.stubGlobal("fetch", async () => ok({}));
    const { moomooMark } = await import("../src/pages/setup");
    expect(moomooMark({ moomoo: { key: false, tested: null } })).toEqual({ word: "no key", kind: "off" });
    expect(moomooMark({ moomoo: { key: true, tested: null } }).word).toBe("not tested");
    expect(moomooMark({ moomoo: { key: true, tested: { ok: true } } })).toEqual({ word: "connected", kind: "ok" });
    expect(moomooMark({ moomoo: { key: true, tested: { ok: false, words: "refused" } } })).toEqual({ word: "test failed", kind: "bad", why: "refused" });
  });

  it("open BOOK boxes share one pace and trade times read as clock times", async () => {
    const { bookEveryMs, tradeTime } = await import("../src/moomoo");
    expect(bookEveryMs(1)).toBe(5000);
    expect(bookEveryMs(2)).toBe(10000);
    expect(bookEveryMs(3)).toBe(15000);
    expect(bookEveryMs(0)).toBe(5000);
    expect(tradeTime({ time: Date.UTC(2026, 11, 4, 9, 31, 5) / 1000 })).toBe("09:31:05");
    expect(tradeTime({ time: "09:31:00" })).toBe("09:31:00");
  });

  it("BOOK keeps the best asks, and two open boxes slow each other down", async () => {
    const asks = Array.from({ length: 12 }, (_, i) => ({ price: 100 + i, size: 1, count: 1 }));
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/moomoo/book")) return ok({ venues: [{ exchange: "NASDAQ", bids: [], asks }], src: "b" });
      if (path.startsWith("/api/moomoo/ticks")) return ok({ ticks: [], src: "t" });
      return ok({ connected: false, quote: null });
    });
    const m = await import("../src/moomoo");
    const a = m.moomooBox();
    const b = m.moomooBox();
    document.body.append(a.el, b.el);
    a.show("AAPL");
    b.show("MSFT");
    (a.el.querySelector("button") as HTMLButtonElement).click();
    await tick();
    expect(m.bookEveryMs()).toBe(5000);
    (b.el.querySelector("button") as HTMLButtonElement).click();
    await tick();
    expect(m.bookEveryMs()).toBe(10000);
    const prices = [...a.el.querySelectorAll(".mm-depth td.mm-ask")].map((t) => t.textContent);
    expect(prices.length).toBe(10);
    expect(prices[0]).toBe("100.00");
    expect(prices).not.toContain("110.00");
    a.stop();
    expect(m.bookEveryMs()).toBe(5000);
    b.stop();
    expect(m.bookEveryMs()).toBe(5000);
  });

  it("a good Test turns the MOOMOO chip green at once and Last tested reads as a plain time", async () => {
    const at = "2026-12-15T04:45:01.123456789Z";
    let tested: any = null;
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if (path === "/api/moomoo/test" && init?.method === "POST") {
        tested = { ok: true, at, words: "Moomoo answered" };
        return ok(tested);
      }
      if (path === "/api/moomoo/status") return ok({ key: { present: true }, tested, rest: {}, socket: {} });
      if (path === "/api/setup/status") return ok({ moomoo: { key: true, tested } });
      return ok({});
    });
    const { moomooPanel } = await import("../src/moomoo");
    const { moomooMark } = await import("../src/pages/setup");
    const seen: any[] = [];
    window.addEventListener("station:setup-status", (e) => seen.push((e as CustomEvent).detail));
    const el = moomooPanel();
    document.body.append(el);
    await tick();
    const test = [...el.querySelectorAll("button")].find((b) => b.textContent === "Test") as HTMLButtonElement;
    test.click();
    await tick(20);
    expect(seen.length).toBeGreaterThan(0);
    expect(moomooMark(seen[seen.length - 1])).toEqual({ word: "connected", kind: "ok" });
    expect(el.textContent).toContain("Last tested 11:45 pm: Moomoo answered");
    expect(el.textContent).not.toContain("04:45:01");
  });
});

describe("a coin in the news panel", () => {
  const story = { id: "art_1", headline: "Bitcoin slips below $50K", published_at: "2026-12-04T15:00:00.000Z", from: "Coinpaper", symbols: [], link: "https://example.com/b", site: "example.com", summary: { text: "It fell again." } };
  const world = (asked: string[], archive: () => Response, on = true) =>
    vi.stubGlobal("fetch", async (path: string) => {
      asked.push(path);
      if (path.startsWith("/api/news/archive")) return archive();
      if (path.startsWith("/api/news")) return ok({ items: [], sources: [{ code: "MARKETNEWS", name: "MarketNewsAPI", state: "ok" }], my_symbols: [], archive: on });
      return ok({});
    });
  const open = async () => {
    const { newsView } = await import("../src/news");
    const v = newsView({ symbol: "BTC/USD" });
    document.body.append(v.el);
    await v.refresh();
    return v;
  };
  const list = (v: { el: HTMLElement }) => v.el.querySelector("ul.news")!.textContent;

  it("shows its stories from MarketNewsAPI, opens one, and asks the stock sources nothing", async () => {
    const asked: string[] = [];
    world(asked, () => ok({ items: [story], next: null }));
    const v = await open();
    expect(asked).toEqual(["/api/news/archive?symbol=BTC%2FUSD", "/api/news?symbol=BTC%2FUSD&limit=60"]);
    expect(list(v)).toContain("Bitcoin slips below $50K");
    expect(list(v)).toContain("Coinpaper");
    expect(v.el.textContent).toContain("1 headlines");
    expect(v.el.querySelector("[data-look]")).toBeNull();
    (v.el.querySelector("li[data-archive] button.nhead") as HTMLButtonElement).click();
    expect(v.el.querySelector(".nreader")!.textContent).toContain("It fell again.");
    v.stop();
  });

  it("keeps them when one read fails, and says nothing is there while the source is off", async () => {
    let down = false;
    const bad = () => new Response(JSON.stringify({ error: "MarketNewsAPI's limit is reached for now" }), { status: 400 });
    world([], () => (down ? bad() : ok({ items: [story], next: null })));
    const v = await open();
    down = true;
    await v.refresh();
    expect(list(v)).toContain("Bitcoin slips below $50K");
    v.stop();
    world([], bad, false);
    const off = await open();
    expect(list(off)).toBe("No headlines for BTC/USD in the last 30 days.");
    expect(off.el.querySelector(".bad")).toBeNull();
    off.stop();
  });
});
