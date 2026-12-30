// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { styles, wins } from "./csswins";

/** Made-up stocks and headlines. */
const NOW = Date.parse("2026-12-23T15:06:20Z"); // 10:06:20 AM New York
let nextId = 1;
const news = (symbol: string, over: Record<string, unknown> = {}) => ({
  id: nextId++,
  published_at: "2026-12-23T15:06:12Z",
  source: "WIREALPHA",
  headline: `${symbol} wins a made-up supply contract`,
  link: "https://www.prnewswire.com/news-releases/made-up.html",
  symbols: [symbol],
  topics: [],
  breaking: { symbol, why: "scanner", kind: "CONTRACT", change: "+2.1%" },
  ...over,
});

class Source {
  closed = false;
  onerror = null;
  private on = new Map<string, ((e: MessageEvent) => void)[]>();
  addEventListener(type: string, f: (e: MessageEvent) => void) {
    this.on.set(type, [...(this.on.get(type) ?? []), f]);
  }
  close() {
    this.closed = true;
  }
  say(type: string, data: unknown) {
    if (!this.closed) this.on.get(type)?.forEach((f) => f({ data: JSON.stringify(data) } as MessageEvent));
  }
}

let hover: Element | null = null;
/** The line's width with all of it said, then with less and less. */
const needs = [500, 400, 300, 280, 240, 200, 150];
let room = 600;

async function open(phone = false) {
  vi.resetModules();
  const stream = await import("../src/newsstream");
  const notices = await import("../src/notices");
  const { SIGNED_IN, SIGNED_OUT } = await import("../src/orderreq");
  const { breakingLine, breakingSwitch } = await import("../src/breaking");
  const sources: Source[] = [];
  stream.setEventSourceFactory(() => (sources.push(new Source()), sources[sources.length - 1]));
  const app = document.createElement("div");
  app.id = "app";
  const act = { chart: vi.fn(), story: vi.fn(), news: vi.fn() };
  const spot = notices.noticeSpot();
  if (phone) app.className = "phone-app";
  else app.append(notices.noticesMenu(), spot);
  document.body.append(app);
  spot.append(breakingLine(act));
  const line = spot.querySelector<HTMLElement>(".brk")!;
  const part = (name: string) => line.querySelector<HTMLElement>(`.brk-${name}`)!;
  return {
    stream, notices, sources, app, act, spot, line, part, breakingLine, breakingSwitch,
    five: (symbol: string, at = new Date().toISOString()) => sources[sources.length - 1].say("five", { five: { symbol, change: "+42.1%", words: "All 5 pillars: $4.86, 12x volume, 3.2M float, FDA news", at } }),
    push: (items: unknown[], at = new Date().toISOString()) => sources[sources.length - 1].say("news", { items, at }),
    symbol: () => (line.hidden ? null : part("symbol").firstChild!.textContent),
    change: () => part("symbol").lastElementChild!,
    said: () => (line.hidden ? null : [...line.querySelectorAll(":not(:has(*), .brk-brief, .brk-brief *)")].map((c) => c.textContent).filter(Boolean)),
    log: () => {
      app.querySelector<HTMLElement>(".notices-btn")!.click();
      const said = [...app.querySelectorAll(".notice-said")].map((l) => l.firstChild!.textContent);
      app.querySelector<HTMLElement>(".notices-btn")!.click();
      return said;
    },
    /** The pointer comes to rest there, moved by a hand or not. */
    point: (on: boolean, moved = on) => {
      hover = on ? line : null;
      if (moved) line.dispatchEvent(Object.assign(new Event("pointermove"), { movementX: 3, movementY: 0 }));
    },
    signOut: () => window.dispatchEvent(new Event(SIGNED_OUT)),
    signIn: () => window.dispatchEvent(new Event(SIGNED_IN)),
  };
}
const held = (symbol: string, over: Record<string, unknown> = {}) => news(symbol, { published_at: new Date().toISOString(), breaking: { symbol, why: "held", kind: "OFFERING", change: "-30.0%" }, ...over });
const wait = (s: number) => vi.advanceTimersByTimeAsync(s * 1000);

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  localStorage.clear();
  document.body.replaceChildren();
  hover = null;
  room = 600;
  // The program does not answer: the log is this page's own.
  vi.stubGlobal("fetch", async () => new Response("{}", { status: 503 }));
  const matches = Element.prototype.matches;
  vi.spyOn(Element.prototype, "matches").mockImplementation(function (this: Element, s: string) {
    return s === ":hover" ? this === hover : matches.call(this, s);
  });
  vi.spyOn(Element.prototype, "clientWidth", "get").mockImplementation(() => room);
  vi.spyOn(Element.prototype, "scrollWidth", "get").mockImplementation(function (this: Element) {
    return needs[Number((this as HTMLElement).dataset.less)] ?? 0;
  });
});
afterEach(() => {
  window.dispatchEvent(new Event("pagehide"));
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("the breaking line", () => {
  it("says the time, symbol, change, headline, source and age, and goes away after 60 seconds", async () => {
    const w = await open();
    expect(w.line.hidden).toBe(true);
    w.push([news("PLMF")]);
    expect(w.said()).toEqual(["PLMF", "+2.1%", "PLMF wins a made-up supply contract", "10:06:12 AM", "PR Newswire,", "just now", "×"]);
    expect(w.change().className).toBe("up");
    expect(w.part("story").title).toBe("PLMF wins a made-up supply contract");
    const said = w.spot.querySelector('[role="status"]')!;
    expect(said.textContent).toBe("Breaking news, PLMF +2.1%: PLMF wins a made-up supply contract, PR Newswire");
    await wait(58);
    expect(w.part("by").textContent).toContain("PR Newswire,1 min");
    expect(said.textContent).not.toContain("min");
    await wait(3);
    expect([w.line.hidden, said.textContent]).toEqual([true, ""]);
  });

  it("shows a fall in red, and no change where none is known", async () => {
    const w = await open();
    w.push([news("ZLTX", { breaking: { symbol: "ZLTX", why: "held", kind: "OFFERING", change: "-3.4%" } })]);
    expect([w.change().textContent, w.change().className]).toEqual(["-3.4%", "down"]);
    w.push([news("QMVR", { breaking: { symbol: "QMVR", why: "held", kind: "OFFERING" } })]);
    expect([w.symbol(), w.change().textContent, w.change().className]).toEqual(["QMVR", "", ""]);
  });

  it("says who posted a story that no wire brought, for the news may be older", async () => {
    const w = await open();
    w.push([news("PLMF", { source: "ALPACA", link: "https://www.benzinga.com/made-up", published_at: "2026-12-23T15:05:12Z" })]);
    expect(w.part("by").textContent).toBe("10:05:12 AMAlpaca posted,1 min");
    expect(w.spot.querySelector('[role="status"]')!.textContent).toMatch(/, Alpaca posted$/);
    expect(w.log()).toEqual(["PLMF +2.1%: PLMF wins a made-up supply contract (Alpaca posted)"]);
    // Where the name goes, the age says it.
    expect(w.part("late").textContent).toBe("1 min");
    expect(await styles("breaking.css")).toMatch(/\[data-less="2"\][^{]*\) \.brk-late::before \{ content: "posted "; \}/);
    w.push([news("ZLTX", { source: "FINNHUB", link: "https://finnhub.io/made-up" })]);
    expect(w.part("from").textContent).toBe("Finnhub posted,");
    w.push([news("GRTW")]);
    expect(w.line.querySelector(".brk-late")).toBeNull();
  });

  it("gives its place to a newer one and counts the others; an older one is only counted", async () => {
    const w = await open();
    w.push([news("PLMF")]);
    await wait(40);
    w.push([news("ZLTX", { published_at: "2026-12-23T15:06:50Z" }), news("QMVR", { published_at: "2026-12-23T15:06:30Z" })]);
    expect([w.symbol(), w.part("more").textContent]).toEqual(["ZLTX", "2 more"]);
    await wait(30);
    w.push([news("HPRQ", { published_at: "2026-12-23T15:01:00Z" })]);
    expect([w.symbol(), w.part("more").textContent]).toEqual(["ZLTX", "3 more"]);
    w.part("more").click();
    expect(w.act.news).toHaveBeenCalledOnce();
    // Its own minute, not the older one's.
    await wait(29);
    expect(w.symbol()).toBe("ZLTX");
    await wait(2);
    expect(w.symbol()).toBeNull();
    w.push([news("BNKO", { published_at: new Date().toISOString() })]);
    expect([w.symbol(), w.part("more").textContent]).toEqual(["BNKO", ""]);
  });

  it("stays while the pointer or the focus is on it, and no other takes its place under the finger", async () => {
    const w = await open();
    w.push([news("PLMF")]);
    await wait(40);
    w.point(true);
    await wait(40);
    w.push([news("ZLTX", { published_at: new Date().toISOString() })]);
    await wait(5);
    expect([w.symbol(), w.part("more").textContent]).toEqual(["PLMF", "1 more"]);
    w.point(false);
    await wait(1);
    expect(w.symbol()).toBe("ZLTX");
    w.part("symbol").focus();
    await wait(50);
    w.part("symbol").dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
    await wait(50);
    expect(w.symbol()).toBe("ZLTX");
    w.part("symbol").blur();
    await wait(1);
    expect(w.symbol()).toBeNull();
  });

  it("is not kept by a pointer that only lay there, nor for more than a minute after its last move", async () => {
    const w = await open();
    w.point(true, false);
    w.push([news("PLMF")]);
    await wait(5);
    w.push([held("ZLTX")]);
    expect(w.symbol()).toBe("ZLTX");
    await wait(61);
    expect(w.symbol()).toBeNull();
    w.push([news("QMVR", { published_at: new Date().toISOString() })]);
    w.point(true);
    await wait(20);
    w.push([held("HPRQ")]);
    await wait(38);
    expect(w.symbol()).toBe("QMVR");
    await wait(4);
    expect(w.symbol()).toBe("HPRQ");
    // As wide as its words: beside them the pointer is not on it.
    expect(wins(await styles("breaking.css"), w.line, "width")).toBe("fit-content");
  });

  it("puts a stock held or on AskJ's list first; one on the scanner waits for its minute, and each of the others has its own", async () => {
    const w = await open();
    w.push([news("PLMF")]);
    await wait(10);
    // A slower wire: published before the one shown.
    w.push([held("ZLTX", { published_at: "2026-12-23T15:03:20Z" }), held("QMVR", { published_at: "2026-12-23T15:02:20Z", breaking: { symbol: "QMVR", why: "list", kind: "OTHER" } })]);
    expect([w.symbol(), w.part("more").textContent]).toEqual(["ZLTX", "2 more"]);
    w.push([news("HPRQ", { published_at: new Date().toISOString() })]);
    expect([w.symbol(), w.part("more").textContent]).toEqual(["ZLTX", "3 more"]);
    await wait(61);
    expect(w.symbol()).toBe("QMVR");
    await wait(61);
    expect(w.symbol()).toBe("HPRQ");
    await wait(61);
    expect(w.symbol()).toBeNull();
  });

  it("closed by hand, lets the one that waited come, and not the older ones", async () => {
    const w = await open();
    w.push([news("PLMF"), news("BNKO", { published_at: "2026-12-23T15:01:00Z" })]);
    w.point(true);
    await wait(5);
    w.push([held("ZLTX")]);
    expect([w.symbol(), w.part("more").textContent]).toEqual(["PLMF", "2 more"]);
    w.part("shut").click();
    expect([w.symbol(), w.part("more").textContent]).toEqual(["ZLTX", ""]);
    w.part("shut").click();
    expect(w.symbol()).toBeNull();
    await wait(5);
    expect(w.symbol()).toBeNull();
  });

  it("does not show one that waited past its 15 minutes, nor any after a sleep", async () => {
    const w = await open();
    w.push([news("PLMF")]);
    w.point(true);
    await wait(1);
    w.push([news("ZLTX", { published_at: new Date().toISOString() })]);
    for (let i = 0; i < 50; i++) {
      await wait(30);
      w.point(true);
    }
    expect(w.symbol()).toBe("PLMF");
    w.point(false);
    await wait(1);
    expect(w.symbol()).toBeNull();

    const notice = document.createElement("span");
    notice.className = "notice-now";
    w.spot.append(notice);
    w.push([held("QMVR")]);
    vi.setSystemTime(Date.now() + 3 * 3600_000);
    notice.hidden = true;
    await wait(1);
    expect(w.symbol()).toBeNull();

    w.push([news("HPRQ", { published_at: new Date().toISOString() })]);
    w.point(true);
    await wait(1);
    w.push([held("BNKO")]);
    vi.setSystemTime(Date.now() + 3 * 3600_000);
    await wait(1);
    expect(w.symbol()).toBeNull();
  });

  it("gives its place to a remark that waited before the next story has it", async () => {
    const w = await open();
    const remark = () => w.app.querySelector<HTMLElement>(".notice-now:not([hidden]) .notice-words")?.textContent ?? null;
    await wait(3);
    w.push([news("PLMF", { published_at: new Date().toISOString() })]);
    w.notices.say("level2.lost", "Level 2 stopped");
    w.notices.say("bars.late", "Bars are late");
    await wait(40);
    expect([w.symbol(), remark()]).toEqual(["PLMF", null]);
    w.push([news("ZLTX", { published_at: new Date().toISOString() })]);
    await wait(4);
    expect([w.symbol(), remark()]).toEqual([null, "Level 2 stopped"]);
    await wait(16);
    expect([w.symbol(), remark()]).toEqual(["ZLTX", null]);
    w.push([news("QMVR", { published_at: new Date().toISOString() })]);
    await wait(4);
    expect([w.symbol(), remark()]).toEqual([null, "10:06 am · Bars are late"]);
    await wait(16);
    expect([w.symbol(), remark()]).toEqual(["QMVR", null]);
    w.push([news("HPRQ", { published_at: new Date().toISOString() })]);
    expect(w.symbol()).toBe("HPRQ");
  });

  it("sends the chart to the symbol, opens the story, closes, and leaves the focus where it was", async () => {
    const w = await open();
    const box = document.createElement("input");
    document.body.append(box);
    box.focus();
    const item = news("PLMF");
    w.push([item]);
    expect(document.activeElement).toBe(box);
    const press = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    w.part("symbol").dispatchEvent(press);
    expect(press.defaultPrevented).toBe(true);
    w.part("symbol").click();
    expect(w.act.chart).toHaveBeenCalledWith(expect.objectContaining({ id: item.id }));
    w.part("story").click();
    expect(w.act.story).toHaveBeenCalledWith(expect.objectContaining({ id: item.id }));
    w.part("shut").click();
    expect([w.symbol(), document.activeElement]).toEqual([null, box]);
  });

  it("says less in less room: the time goes first, then the source; where no headline fits, the symbol, the change and the kind of news stand", async () => {
    const w = await open();
    const css = await styles("breaking.css");
    const hidden = (e: Element): boolean => e !== w.line && (wins(css, e, "display") === "none" || hidden(e.parentElement!));
    const parts = () => ({ symbol: w.part("symbol"), change: w.change(), headline: w.part("words"), at: w.part("at"), from: w.part("from"), more: w.part("more"), brief: w.part("brief"), news: w.part("brief").querySelector("span")! });
    w.push([news("ZLTX")]);
    const letters = (n: number) => `calc(min(${n}, var(--letters)) * 1ch)`;
    for (const [width, out, least, form] of [
      [600, ["brief", "news"], letters(36), "flex"],
      [450, ["at", "brief", "news"], letters(36), "flex"],
      [350, ["at", "from", "brief", "news"], letters(30), "flex"],
      // Small letters bring the source back.
      [290, ["at", "brief", "news"], letters(8), "grid"],
      [250, ["at", "from", "brief", "news"], letters(8), "grid"],
      [210, ["headline", "at", "from", "more"], "max-content", "grid"],
      [160, ["headline", "at", "from", "more", "news"], "max-content", "grid"],
    ] as const) {
      room = width;
      w.push([news("PLMF", { published_at: new Date().toISOString() })]);
      expect(Object.entries(parts()).filter(([, e]) => hidden(e)).map(([k]) => k)).toEqual([...out]);
      expect(wins(css, w.part("story"), "min-width")).toBe(least);
      expect(wins(css, w.line, "display")).toBe(form);
      expect(wins(css, w.line, "visibility")).toBeNull();
    }
    expect(w.part("story").style.getPropertyValue("--letters")).toBe(String("PLMF wins a made-up supply contract".length));
    expect([w.part("brief").textContent, w.part("story").title, w.part("story").ariaLabel]).toEqual(["contract news", "PLMF wins a made-up supply contract", "PLMF wins a made-up supply contract"]);
    w.push([held("QMVR", { breaking: { symbol: "QMVR", why: "held", kind: "OTHER" } })]);
    expect(w.part("brief").textContent).toBe("news");
    room = 100;
    await wait(1);
    expect(wins(css, w.line, "visibility")).toBe("hidden");
  });

  it("cuts no headline while the time or the source could go instead, and shows no stump of one", async () => {
    const w = await open();
    const headline = "Palm Foods Wins $48 Million Contract to Supply Frozen Meals to the Navy";
    let [whole, tall] = [0, 45];
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(30);
    vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(() => (Number(w.line.dataset.less) < whole ? tall : 30));
    for (const less of [0, 1, 2, 3, 9]) {
      whole = less;
      w.push([news("PLMF", { headline })]);
      expect(w.line.dataset.less).toBe(String(Math.min(less, 3)));
    }
    // Three rows of four would be out of sight.
    tall = 120;
    w.push([news("PLMF", { headline })]);
    expect(w.line.dataset.less).toBe("5");
  });

  it("lies out of the flow, in a place that is not a button's", async () => {
    const w = await open();
    const css = await styles("notices.css", "breaking.css");
    const box = w.spot.querySelector(".brk-room")!;
    expect([wins(css, box, "position"), wins(css, box, "inset"), wins(css, box, "pointer-events")]).toEqual(["absolute", "0", "none"]);
    expect([wins(css, w.spot, "position"), wins(css, w.spot, "min-width"), wins(css, w.spot, "flex")]).toEqual(["relative", "0", "1 1 0"]);
    expect(w.spot.children).toHaveLength(1);
  });

  it("puts every one in the Notices log, quietly", async () => {
    const w = await open();
    await wait(2);
    w.push([news("PLMF"), news("ZLTX", { link: null, source: "ALPACA" })]);
    await wait(5);
    expect(w.app.querySelector<HTMLElement>(".notice-now")?.hidden ?? true).toBe(true);
    expect(w.log().sort()).toEqual(["PLMF +2.1%: PLMF wins a made-up supply contract (PR Newswire)", "ZLTX +2.1%: ZLTX wins a made-up supply contract (Alpaca posted)"]);
  });

  it("waits for a notice in the same place to go", async () => {
    const w = await open();
    const notice = document.createElement("span");
    notice.className = "notice-now";
    w.spot.append(notice);
    w.push([news("PLMF")]);
    expect(w.symbol()).toBeNull();
    notice.hidden = true;
    await wait(1);
    expect(w.symbol()).toBe("PLMF");
  });

  it("shows nothing for a headline without the mark, with a bad one, or older than 15 minutes", async () => {
    const w = await open();
    const old = { published_at: "2026-12-23T14:51:00Z" };
    for (const over of [{ breaking: undefined }, { breaking: null }, { breaking: "PLMF" }, { breaking: { symbol: "<b>" } }, { breaking: { change: "+1.0%" } }, old]) w.push([news("PLMF", over)]);
    expect(w.symbol()).toBeNull();
    expect(w.log()).toEqual([]);
    w.push([news("ZLTX", { breaking: { symbol: "ZLTX", change: { up: 1 } } })]);
    expect([w.symbol(), w.change().textContent]).toEqual(["ZLTX", ""]);
  });

  it("names the wire of a release MarketNewsAPI passed on", async () => {
    const w = await open();
    w.push([news("PLMF", { source: "MARKETNEWS", link: "https://www.accessnewswire.com/made-up" })]);
    expect(w.part("by").textContent).toContain("ACCESS Newswire,");
    w.push([news("ZLTX", { source: "MARKETNEWS", link: "https://www.newsfilecorp.com/made-up", published_at: "2026-12-23T15:06:13Z" })]);
    expect(w.part("by").textContent).toContain("Newsfile,");
  });

  it("goes by the program's clock when this computer's is wrong", async () => {
    vi.setSystemTime(NOW + 3 * 3600_000);
    const w = await open();
    w.push([news("PLMF", { published_at: "2026-12-23T15:04:12Z" })], "2026-12-23T15:06:20Z");
    expect(w.part("by").textContent).toContain("PR Newswire,2 min");
    w.push([news("ZLTX", { published_at: "2026-12-23T14:50:12Z" })], "2026-12-23T15:06:20Z");
    expect(w.part("more").textContent).toBe("");
  });

  it("shows a story once: not again after a reconnect, nor for a second source", async () => {
    const w = await open();
    const [a, b] = [news("PLMF"), news("PLMF", { source: "ALPACA" })];
    w.push([a]);
    w.part("shut").click();
    w.push([a, b]);
    expect(w.symbol()).toBeNull();
    expect(w.sources).toHaveLength(1);
  });

  it("shows a story whose mark comes with the second source's copy, and the lists do not get it twice", async () => {
    const w = await open();
    const listed: number[] = [];
    w.stream.onLiveNews((items) => listed.push(...items.map((i) => i.id)));
    const [a, b] = [news("PLMF", { breaking: undefined }), news("PLMF", { source: "ALPACA" })];
    w.push([a]);
    expect(w.symbol()).toBeNull();
    w.push([b]);
    expect(w.symbol()).toBe("PLMF");
    expect(listed).toEqual([a.id]);
  });

  it("uses the one news connection there is", async () => {
    const w = await open();
    w.stream.onLiveNews(() => {});
    w.stream.onScannerLive(() => {});
    w.breakingLine(w.act);
    expect(w.stream.streamOpenCount()).toBe(1);
  });

  it("ends with the session and starts with the next one", async () => {
    const w = await open();
    w.push([news("PLMF")]);
    w.signOut();
    expect([w.symbol(), w.sources[0].closed]).toEqual([null, true]);
    await wait(20);
    expect(w.sources).toHaveLength(1);
    w.signIn();
    expect(w.sources).toHaveLength(2);
    w.push([news("ZLTX")]);
    expect(w.symbol()).toBe("ZLTX");
  });

  it("goes on with its minute on the next page, and shows none that comes where it has no place", async () => {
    const w = await open();
    w.push([news("PLMF")]);
    const box = w.spot.firstChild!;
    box.remove();
    w.push([news("ZLTX", { published_at: new Date().toISOString() })]);
    w.spot.append(w.breakingLine(w.act));
    expect([w.symbol(), w.part("more").textContent]).toEqual(["PLMF", ""]);
    expect(w.log()).toHaveLength(2);
  });

  it("is hidden and brought back by its switch, kept on this screen; the log has them either way", async () => {
    const w = await open();
    const btn = w.breakingSwitch();
    expect([btn.textContent, btn.dataset.odd]).toEqual(["Hide the breaking line", ""]);
    w.push([news("PLMF")]);
    btn.click();
    expect([btn.textContent, btn.dataset.odd, w.symbol()]).toEqual(["Show the breaking line", "breaking line hidden", null]);
    w.push([news("ZLTX")]);
    expect(w.symbol()).toBeNull();
    expect(w.log()).toHaveLength(2);
    const next = await open();
    expect(next.breakingSwitch().textContent).toBe("Show the breaking line");
    const again = next.breakingSwitch();
    again.click();
    next.push([news("QMVR")]);
    expect(next.symbol()).toBe("QMVR");
    // Hidden from the News window: here too.
    localStorage.setItem("news.breaking.on", "0");
    window.dispatchEvent(new StorageEvent("storage", { key: "news.breaking.on" }));
    expect([next.symbol(), again.textContent]).toEqual([null, "Show the breaking line"]);
  });
});

describe("the breaking line on the phone", () => {
  const box = (left: number, top: number, right: number, bottom: number) => ({ left, top, right, bottom, width: right - left, height: bottom - top }) as DOMRect;
  const place = (el: Element, r: DOMRect) => vi.spyOn(el, "getBoundingClientRect").mockReturnValue(r);

  async function phone(html: string) {
    const w = await open(true);
    w.app.innerHTML = html;
    w.app.append(w.spot.firstChild!);
    place(document.getElementById("page")!, box(0, 0, 393, 795));
    const at = () => {
      const s = w.app.querySelector<HTMLElement>(".brk-room")!.style;
      return s.visibility === "hidden" ? null : [s.left, s.top, s.width, s.height].map(parseFloat);
    };
    return { ...w, at };
  }

  it("lies over the title, beside what can be pressed there, and goes when the title scrolls away", async () => {
    const w = await phone('<main id="page" class="ph-page ph-accounts"><div class="ph-row ph-top"><h1>Accounts</h1><span>checked</span><button>Refresh</button></div><button>Buy</button></main>');
    const row = w.app.querySelector(".ph-row")!;
    const of = place(row, box(14, 6, 379, 50));
    place(row.querySelector("button")!, box(290, 6, 379, 50));
    w.push([news("PLMF")]);
    expect(w.symbol()).toBe("PLMF");
    expect(w.at()).toEqual([14, 6, 272, 44]);
    of.mockReturnValue(box(14, -20, 379, 24));
    window.dispatchEvent(new Event("scroll"));
    expect(w.at()).toBeNull();
    of.mockReturnValue(box(14, 6, 379, 50));
    window.dispatchEvent(new Event("scroll"));
    expect(w.at()).not.toBeNull();
  });

  it("never stays over a button", async () => {
    const w = await phone('<header class="ph-back"><button>‹ More</button><b>News</b></header><main id="page" class="ph-page ph-full"></main>');
    place(w.app.querySelector(".ph-back")!, box(0, 0, 393, 53));
    place(w.app.querySelector("button")!, box(10, 4, 86, 48));
    place(w.app.querySelector(".brk")!, box(90, 4, 389, 48));
    // From the top one down, as the browser gives them.
    const over: Element[] = [w.app.querySelector(".ph-back")!, w.app.querySelector("button")!];
    (document as any).elementsFromPoint = () => over;
    w.push([news("PLMF")]);
    expect(w.at()).toEqual([90, 4.5, 303, 44]);
    over.reverse();
    await wait(1);
    expect(w.at()).toBeNull();
    delete (document as any).elementsFromPoint;
  });

  it("stands at the chart's foot on the Trade tab, and nowhere before there is a chart", async () => {
    const w = await phone('<main id="page" class="ph-page ph-trade"><div class="ph-tile"></div></main>');
    w.push([news("PLMF")]);
    expect(w.at()).toBeNull();
    const chart = document.createElement("div");
    chart.className = "dt-chart";
    place(chart, box(0, 144, 393, 727));
    w.app.querySelector(".ph-tile")!.append(chart);
    await wait(1);
    expect(w.at()).toEqual([48, 649, 279, 44]);
  });
});

describe("a stock that meets all five pillars", () => {
  const rings = async () => {
    const { chimes } = await import("../src/sounds");
    const played: string[] = [];
    vi.spyOn(chimes, "play").mockImplementation((k) => (played.push(k), true));
    return played;
  };

  it("stands in the line at once with a soft sound, before the scanner's news, and a tap opens its chart", async () => {
    const o = await open();
    const played = await rings();
    o.push([news("GRTW")]);
    expect(o.symbol()).toBe("GRTW");
    o.five("QMVR");
    expect([o.symbol(), o.change().textContent, played]).toEqual(["QMVR", "+42.1%", ["chime"]]);
    expect(o.part("words").textContent).toBe("All 5 pillars: $4.86, 12x volume, 3.2M float, FDA news");
    expect(o.part("brief").textContent).toBe("5/5 pillars");
    expect(o.line.parentElement!.querySelector('[role="status"]')!.textContent).toBe("QMVR +42.1%: All 5 pillars: $4.86, 12x volume, 3.2M float, FDA news, Scanner");
    o.part("story").click();
    expect([o.act.chart.mock.calls.length, o.act.story.mock.calls.length]).toEqual([1, 0]);
    expect(o.log().some((l) => l!.includes("QMVR +42.1%: All 5 pillars"))).toBe(true);
  });

  it("comes also with the news line hidden, rings once for all windows, and is silent when the scanner is muted or its sound is off", async () => {
    const o = await open();
    const played = await rings();
    localStorage.setItem("news.breaking.on", "0");
    const at = new Date().toISOString();
    o.five("QMVR", at);
    o.five("QMVR", at);
    expect([o.symbol(), played.length]).toEqual(["QMVR", 1]);
    localStorage.setItem("sc.hod.sound", "0");
    o.five("PLMF");
    localStorage.removeItem("sc.hod.sound");
    localStorage.setItem("sc.sound.all_five", "silent");
    o.five("GRTW");
    expect(played.length).toBe(1);
    localStorage.setItem("sc.sound.all_five", "ding");
    o.five("ZLTX");
    expect(played).toEqual(["chime", "ding"]);
  });
});
