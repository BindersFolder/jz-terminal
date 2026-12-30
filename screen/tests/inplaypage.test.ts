// @ts-ignore node's own modules have no types here
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FakeStream, NOW, inplayFake, telemetry } from "./inplayfake";

const chart = vi.hoisted(() => ({ made: [] as any[], shown: [] as string[], marks: [] as any[], gone: 0 }));
vi.mock("../src/chart", () => ({
  schwabStatus: async () => ({}),
  webullStatus: async () => ({}),
  moomooStatus: async () => ({}),
  alpacaStatus: async () => ({}),
  chartView: (o: any) => {
    chart.made.push(o);
    return { menus: document.createElement("span"), el: document.createElement("div"), show: async (s: string) => void chart.shown.push(s), setMarks: (m: any[]) => void (chart.marks = m), dispose: () => void chart.gone++ };
  },
}));

let f: ReturnType<typeof inplayFake>;
let root: HTMLElement;
let live: FakeStream[];
let hidden = false;

const settle = () => vi.advanceTimersByTimeAsync(20);
const next = () => vi.advanceTimersByTimeAsync(2_600);
const text = (el: Element | null | undefined) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();
const at = (css: string) => root.querySelector<HTMLElement>(css)!;
const button = (words: string) => [...root.querySelectorAll<HTMLButtonElement>("button")].find((b) => text(b) === words)!;
const seen = (css: string) => Boolean(at(css)) && !at(css).closest("[hidden]");
const card = (i: number) => at(`.ip-item:nth-child(${i})`);
const half = (i: number) => at(`.ip-half:nth-child(${i})`);

async function page(search = "") {
  vi.stubGlobal("fetch", f.fetch);
  history.replaceState(null, "", `/inplay${search}`);
  (await import("../src/newsstream")).setEventSourceFactory((url) => {
    const es = new FakeStream(url);
    live.push(es);
    return es as any;
  });
  const { inplayPage } = await import("../src/pages/inplay");
  root = document.createElement("main");
  document.body.append(root);
  inplayPage(root);
  await settle();
}

/** The hours of the market as the top bar hears them, before the page is drawn. */
const phase = async (p: string) => (await import("../src/tradinghours")).setServerPhase(p);
const later = (s: number) => vi.advanceTimersByTimeAsync(s * 1000);
const pos = (over: any) => ({ broker: "Webull", mode: "PAPER", account: "Webull Cash", shares: 0, average: null, read_at: NOW, stop: null, target: null, stop_why: null, orders: [], ...over });

async function look(symbol: string) {
  const box = at(".ip-look") as HTMLInputElement;
  box.value = symbol;
  box.form!.dispatchEvent(new Event("submit", { cancelable: true }));
  await settle();
}

beforeEach(() => {
  vi.resetModules();
  vi.useFakeTimers({ now: Date.parse(NOW) });
  localStorage.clear();
  sessionStorage.clear();
  document.body.replaceChildren();
  Object.assign(chart, { made: [], shown: [], marks: [], gone: 0 });
  live = [];
  hidden = false;
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
});
afterEach(async () => {
  window.dispatchEvent(new CustomEvent("station:leave"));
  (await import("../src/newsstream")).stopNewsStream();
  sessionStorage.clear();
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the page In play", () => {
  it("shows the list with its states and cost, and the first stock with its book, tape, position and news", async () => {
    f = inplayFake("PLMF", "QMVR", "GRTW");
    await page();
    expect([1, 2, 3].map((i) => text(card(i)))).toEqual(["PLMF11.24+62%You hold 40×", "QMVR4.86+53%Halted 10:14×", "GRTW2.71+34%Nothing yet×"]);
    expect(card(1).classList.contains("on")).toBe(true);
    expect(card(2).querySelector(".warn")!.textContent).toBe("Halted 10:14");
    expect([...at(".ip-cost").children].map(text)).toEqual(["This list today: under 1¢", "AskJ in all: $0.31 of $1.00"]);
    expect(text(at(".ip-sym"))).toBe("PLMF");
    expect(text(at(".ip-name"))).toBe("Palmfield Foods");
    expect(at(".ip-title a").getAttribute("href")).toBe("/?symbol=PLMF");
    expect(half(1).querySelectorAll("tbody tr").length).toBe(10);
    expect(text(half(1).querySelector("tbody tr"))).toBe("90011.2311.25700");
    expect(text(half(1).querySelector(".ip-line"))).toBe("No sell wall up to $11.47");
    expect(half(2).querySelectorAll("tbody tr").length).toBe(40);
    expect(text(half(2).querySelector("tbody td"))).toBe("10:04:41");
    expect(text(half(2).querySelector(".ip-line"))).toBe("Last minute 18,400, 61% at the ask");
    expect([...root.querySelectorAll(".ip-age")].map(text)).toEqual(["", ""]);
    expect(text(at(".ip-news-list"))).toBe("A new customer, with first deliveries in spring. No amount is given. AskJ, 9:36 AMForm 8-K: material agreement8:06 AM · SECPalmfield Foods to supply a national grocery chain8:02 AM · WireAlpha · not read by AskJAll its news ›");
    expect(at(".ip-word")).not.toBeNull();
    expect(chart.made[0].state).toMatchObject({ size: "1m", inds: expect.arrayContaining(["vwap"]) });
    expect(chart.shown).toEqual(["PLMF"]);
    expect(chart.marks.map((m) => [m.words, m.price])).toEqual([["You bought · PAPER", 10.86], ["Stop · PAPER", 10.5], ["Target · PAPER", 11.9]]);
    expect(chart.marks.some((m) => m.drag || m.cancel)).toBe(false);
    expect(f.posts()).toEqual([]);
  });

  it("shows broker, account and PAPER or LIVE with every position", async () => {
    f = inplayFake("PLMF");
    f.stock.PLMF = {
      yours: [
        { broker: "Webull", mode: "LIVE", account: "Webull Margin …4021", shares: 40, average: 10.86, read_at: NOW, stop: null, target: null, stop_why: null, orders: [{ side: "SELL", shares: 40, kind: "STOP", limit: null, stop: 10.5, state: "working" }] },
        { broker: "Alpaca", mode: "PAPER", account: "Alpaca Paper", shares: 0, average: null, read_at: NOW, stop: null, target: null, stop_why: null, orders: [{ side: "buy", shares: 20, kind: "MARKET", limit: null, stop: null, state: "held back" }] },
      ],
    };
    await page();
    const [real, paper] = [...root.querySelectorAll(".ip-pos")];
    expect(text(real.querySelector(".money-name"))).toBe("LIVE Webull Margin …4021");
    expect(real.querySelector(".money-real")).not.toBeNull();
    expect(text(real.querySelector(".ip-held"))).toBe("40 shares+$15.20");
    expect(text(real.querySelector(".ip-order"))).toBe("Working Sell 40, stop $10.50");
    expect(text(paper.querySelector(".money-name"))).toBe("PAPER Alpaca");
    expect(paper.querySelector(".money-real")).toBeNull();
    expect(text(paper.querySelector(".ip-held"))).toBe("None held");
    expect(text(paper.querySelector(".ip-order"))).toBe("Held back Buy 20, market");
    expect(chart.marks.map((m) => m.words)).toEqual(["You bought · LIVE Webull"]);
    expect([...root.querySelectorAll(".ip-yours button")].filter((b) => !b.matches(".num, .more-btn"))).toEqual([]);
  });

  it("says each broker's word for a working order the same way", async () => {
    f = inplayFake("PLMF");
    const order = (state: string | null) => ({ side: "BUY", shares: 20, kind: "LIMIT", limit: 4.6, stop: null, state });
    f.stock.PLMF = { yours: [pos({ orders: ["submitted", "accepted", "new", null, "partial filled", "partially filled", "pending cancel"].map(order) })] };
    await page();
    expect([...root.querySelectorAll(".ip-order .dim")].map(text)).toEqual(["Working", "Working", "Working", "Working", "Partly filled", "Partly filled", "Pending cancel"]);
  });

  it("an empty list is one calm line that says how to add a stock", async () => {
    f = inplayFake();
    await page();
    expect(seen(".ip-none")).toBe(true);
    expect(text(at(".ip-none"))).toBe("Nothing in play. Tap AskJ beside a stock in the scanner or on Trade.");
    expect([seen(".ip-middle"), seen(".ip-right")]).toEqual([false, false]);
    expect(f.gets("/api/inplay/stock")).toBe(0);
    expect(chart.made).toEqual([]);
    // Added in another window.
    f.symbols = ["GRTW"];
    live[0].emit("inplay", { list: ["GRTW"] });
    await settle();
    expect(seen(".ip-none")).toBe(false);
    expect(text(at(".ip-sym"))).toBe("GRTW");
    expect(text(at(".ip-yours > :last-child"))).toBe("None in the accounts read");
  });

  it("a trouble is one short line in its place, and what is not known is never guessed", async () => {
    f = inplayFake("QMVR");
    f.stock.QMVR = { price: null, change_pct: null, book: null, book_why: "Schwab is signed out", tape: null, tape_why: "Schwab is signed out", yours_why: "Webull PAPER: no answer." };
    f.cost = { list_usd: null, askj_usd: null, limit_usd: null, words_off: "AskJ's words are off until tomorrow, $1.00 used" };
    await page();
    expect(text(half(1))).toBe("Level 2Figures ▾Reading…Schwab is signed out");
    expect(text(half(2))).toBe("TapeSchwab is signed out");
    expect(text(at(".ip-last"))).toBe("–");
    expect(text(at(".ip-yours .more-btn"))).toBe("Not all was read ▾");
    expect(text(at(".ip-accounts .warn"))).toBe("Webull PAPER: no answer.");
    expect([...at(".ip-cost").children].map(text)).toEqual(["This list today: not known", "AskJ in all: not known", "AskJ's words are off until tomorrow, $1.00 used"]);
  });

  it("a book over five seconds old says its age, also when the answers stop coming", async () => {
    f = inplayFake("PLMF");
    await page();
    f.instead = (to) => (to.includes("/stock") ? { status: 500, data: { error: "The store is busy." } } : undefined);
    await vi.advanceTimersByTimeAsync(9_000);
    expect(text(half(1).querySelector(".ip-age"))).toBe("old 9 s");
    expect(text(half(2).querySelector(".ip-age"))).toBe("last trade 9 s ago");
    expect(half(1).classList.contains("ip-old")).toBe(true);
    expect(half(1).querySelectorAll("tbody tr").length).toBe(10);
    expect(text(at(".ip-name"))).toBe("The store is busy.");
  });

  it("asks only while it is shown, and stops for good when it is left", async () => {
    f = inplayFake("PLMF");
    await page();
    await next();
    expect(f.gets("/api/inplay/stock")).toBe(2);
    hidden = true;
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(30_000);
    const still = f.sent.length;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(f.sent.length).toBe(still);
    expect(f.gets("/api/inplay/stock")).toBe(2);
    hidden = false;
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(f.gets("/api/inplay/stock")).toBe(3);
    window.dispatchEvent(new CustomEvent("station:leave"));
    await vi.advanceTimersByTimeAsync(30_000);
    expect(f.gets("/api/inplay/stock")).toBe(3);
    expect(chart.gone).toBe(1);
    // No live connection but the one of the news.
    expect(live.map((s) => s.url)).toEqual(["/api/news/stream"]);
  });

  it("another stock is looked at without adding it, then can be added; a late answer for the last one is dropped", async () => {
    f = inplayFake("PLMF");
    await page();
    let late = () => {};
    f.instead = (to) => (to.endsWith("symbol=PLMF") ? new Promise((done) => (late = () => done({ status: 200, data: { symbol: "PLMF", yours: [], news: [], words: [], price: 1 } }))) : undefined);
    await next();
    await look("zltx");
    late();
    await settle();
    expect(text(at(".ip-sym"))).toBe("ZLTX");
    expect(text(at(".ip-last"))).toBe("6.18 +41%");
    expect(chart.shown).toEqual(["PLMF", "ZLTX"]);
    expect(location.search).toBe("?symbol=ZLTX");
    expect(f.posts()).toEqual([]);
    expect(root.querySelector(".ip-item.on")).toBeNull();
    const add = at(".ip-title [data-askj]");
    expect(add.getAttribute("aria-pressed")).toBe("false");
    add.click();
    await settle();
    expect(f.symbols).toEqual(["PLMF", "ZLTX"]);
    expect(card(2).classList.contains("on")).toBe(true);
    expect(add.getAttribute("aria-pressed")).toBe("true");
  });

  it("× takes a stock off, and the one being looked at stays, unlit", async () => {
    f = inplayFake("PLMF", "QMVR", "GRTW");
    await page();
    card(1).querySelector<HTMLElement>(".ip-off")!.click();
    await settle();
    expect(f.posts()).toEqual([{ to: "POST /api/inplay", body: { do: "remove", symbol: "PLMF" } }]);
    expect(root.querySelectorAll(".ip-item").length).toBe(2);
    expect([text(at(".ip-sym")), at(".ip-title [data-askj]").getAttribute("aria-pressed"), root.querySelector(".ip-item.on")]).toEqual(["PLMF", "false", null]);
    // Also when another window takes it off.
    card(1).querySelector<HTMLElement>(".ip-pick")!.click();
    f.symbols = ["GRTW"];
    live[0].emit("inplay", { list: ["GRTW"] });
    await next();
    expect(text(at(".ip-sym"))).toBe("QMVR");
  });

  it("Read it asks once and puts the words and the cost on the page; why not is said beside it", async () => {
    f = inplayFake("GRTW");
    await page();
    button("Read it").click();
    expect(button("Read it").disabled).toBe(true);
    await settle();
    expect(f.posts()).toEqual([{ to: "POST /api/inplay/read", body: { symbol: "GRTW" } }]);
    expect(text(at(".ip-word"))).toBe("GRTW is bought at the ask. AskJ, 10:04 AM");
    expect(text(at(".ip-cost").children[0])).toBe("This list today: $0.01");
    // The next answer holds the same words: they stand there once.
    await next();
    expect(root.querySelectorAll(".ip-word").length).toBe(1);
    f.instead = (to) => (to === "POST /api/inplay/read" ? { status: 429, data: { error: "AskJ's words are off until tomorrow, $1.00 used" } } : undefined);
    button("Read it").click();
    await settle();
    expect(text(at(".ip-says"))).toBe("AskJ's words are off until tomorrow, $1.00 used");
  });

  it("Figures hold the raw numbers and are asked for only while open", async () => {
    f = inplayFake("PLMF");
    await page();
    await next();
    expect(f.gets("/api/askj/telemetry")).toBe(0);
    button("Figures ▾").click();
    await settle();
    expect(text(at(".ip-figures"))).toBe("Stateabsorption Spread8.9 bpsMicro price11.243VWAP10.83 (+3.8%)Lean 1+0.42Lean 5+0.31Lean 10-0.18Delta, 15 seconds6,400Delta, all dayrising confirmingPrints a second14.2Schwab live".replace(" Spread", "Spread"));
    await next();
    const open = f.gets("/api/askj/telemetry");
    expect(open).toBeGreaterThan(1);
    button("Figures ▾").click();
    await next();
    await next();
    expect(f.gets("/api/askj/telemetry")).toBe(open);
  });

  it("the quick stocks and Auto-coach stand behind ⋯; the coach is off, reads by itself when ticked, and rests 25 seconds", async () => {
    f = inplayFake("PLMF");
    await page();
    const more = at(".ip-head .more-btn");
    more.click();
    await settle();
    expect([...at(".ip-quick").children].map(text)).toEqual(["SPY", "QQQ", "NVDA", "ZLTX"]);
    const tick = at(".ip-coach input") as HTMLInputElement;
    expect(tick.checked).toBe(false);
    expect(text(at(".ip-head .fold-pop"))).toContain("at most about 7¢ an hour (estimate)");
    expect(f.posts()).toEqual([]);
    f.telemetry = telemetry({ state: "QUIET" });
    tick.click();
    await next();
    expect(f.posts()).toEqual([]);
    f.telemetry = telemetry({ anomalies: [{ kind: "ASK_WALL", note: "Ask wall 5,000 at 11.40" }] });
    await vi.advanceTimersByTimeAsync(20_000);
    // It is a reading of the list: the program keeps it and counts what it cost.
    expect(f.posts()).toEqual([{ to: "POST /api/inplay/read", body: { symbol: "PLMF" } }]);
    expect(text(at(".ip-word"))).toMatch(/^PLMF is bought at the ask\. AskJ, 10:0\d AM$/);
    expect(text(at(".ip-cost").children[0])).toBe("This list today: $0.01");
    await vi.advanceTimersByTimeAsync(10_000);
    expect(f.posts().length).toBe(2);
    more.click();
    button("SPY").click();
    await settle();
    expect(text(at(".ip-sym"))).toBe("SPY");
    expect(root.querySelector(".ip-word")).toBeNull();
  });

  it("a list that empties closes the chart and asks for no stock; the next stock has its chart again", async () => {
    f = inplayFake("PLMF");
    await page("?symbol=PLMF");
    expect(chart.shown).toEqual(["PLMF"]);
    f.symbols = [];
    live[0].emit("inplay", { list: [] });
    await settle();
    expect([seen(".ip-none"), seen(".ip-middle"), chart.gone, location.search]).toEqual([true, false, 1, ""]);
    const asked = f.gets("/api/inplay/stock");
    await vi.advanceTimersByTimeAsync(30_000);
    expect(f.gets("/api/inplay/stock")).toBe(asked);
    f.symbols = ["GRTW"];
    live[0].emit("inplay", { list: ["GRTW"] });
    await settle();
    expect([text(at(".ip-sym")), chart.shown, chart.made.length, chart.gone]).toEqual(["GRTW", ["PLMF", "GRTW"], 2, 1]);
  });

  it("one looked at beside the list stays when the list empties", async () => {
    f = inplayFake("PLMF", "QMVR");
    await page("?symbol=PLMF");
    await look("zltx");
    f.symbols = [];
    live[0].emit("inplay", { list: [] });
    await settle();
    expect([text(at(".ip-sym")), chart.gone]).toEqual(["ZLTX", 0]);
  });

  it("opens with the stock its address names", async () => {
    f = inplayFake("PLMF");
    await page("?symbol=GRTW");
    expect(text(at(".ip-sym"))).toBe("GRTW");
    expect(f.gets("/api/inplay/stock?symbol=PLMF")).toBe(0);
  });

  it("on the phone it has no chart; the full book and tape are one tap away", async () => {
    sessionStorage.setItem("phone.mode", "1");
    f = inplayFake("PLMF", "GRTW");
    await page();
    expect(chart.made).toEqual([]);
    expect(root.querySelector(".ip-chart")).toBeNull();
    expect(at(".ip-two").classList.contains("is-short")).toBe(true);
    expect([...root.querySelectorAll(".ip-line")].map(text)).toEqual(["No sell wall up to $11.47", "Last minute 18,400, 61% at the ask"]);
    const more = button("Full Level 2 and tape");
    more.click();
    expect(at(".ip-two").classList.contains("is-short")).toBe(false);
    expect(more.getAttribute("aria-expanded")).toBe("true");
    expect(text(at(".ip-yours .money-name"))).toBe("PAPER Webull Margin …4021");
  });

  it("an old price is dim with its age, in the list and at the name, and makes no profit in color", async () => {
    f = inplayFake("PLMF", "GRTW");
    await phase("regular");
    await page();
    expect([...root.querySelectorAll(".ip-when")].map(text)).toEqual(["", "", ""]);
    const first = card(1).querySelector(".ip-pick");
    expect(at(".ip-held .num").classList.contains("up")).toBe(true);
    await later(130);
    expect([...root.querySelectorAll(".ip-when")].map(text)).toEqual(["old 2 min", "old 2 min", "old 2 min"]);
    expect([card(1), at(".ip-title")].map((el) => el.classList.contains("ip-past"))).toEqual([true, true]);
    const pnl = at(".ip-held .num");
    expect([text(pnl), pnl.classList.contains("up"), pnl.title]).toEqual(["+$15.20", false, "The price of 10:04 less your average price, times the shares"]);
    // Its age alone draws no card anew.
    expect(card(1).querySelector(".ip-pick")).toBe(first);
  });

  it("outside regular hours an old price has its time", async () => {
    f = inplayFake("PLMF");
    await phase("closed");
    await page();
    await later(130);
    expect(text(card(1).querySelector(".ip-when"))).toBe("10:04 AM");
  });

  it("a halted stock says so at its name, also one only looked at, with the last price its trades had", async () => {
    f = inplayFake("PLMF");
    f.stock.ZLTX = { state: "Halted 10:03", price: null, price_at: null, change_pct: null };
    await phase("regular");
    await page();
    expect(at(".ip-halt").textContent).toBe("");
    await look("zltx");
    expect(text(at(".ip-halt"))).toBe("Halted 10:03");
    expect(text(at(".ip-last"))).toBe("6.17");
    await later(130);
    expect(text(at(".ip-about"))).toBe("Halted 10:03old 2 min");
  });

  it("a card has its words on one line: paper is never what is cut off", async () => {
    f = inplayFake("PLMF");
    const say = async (state: string) => {
      f.view = () => ({ max: 3, list: [{ ...f.list("PLMF"), state }], cost: f.cost });
      await next();
      return [text(at(".ip-state")), at(".ip-state").title];
    };
    await page();
    expect(await say("You held 1,200 on paper at 10:06")).toEqual(["1,200 on paper, 10:06", "You held 1,200 on paper at 10:06"]);
    expect(await say("You hold 40 on paper")).toEqual(["40 on paper", "You hold 40 on paper"]);
    expect(await say("Holdings not read")).toEqual(["Holdings not read", "Holdings not read"]);
  });

  it("more than two accounts are short, each opens by a tap and stays open; what does not sell is said in any case", async () => {
    f = inplayFake("PLMF");
    f.stock.PLMF = {
      yours: [
        pos({ mode: "LIVE", account: "Webull Cash …11", shares: 10, average: 10, stop_why: "Stop $9.70: it is NOT watched" }),
        pos({ account: "Webull Cash …12", shares: 40, average: 10.86, stop: 10.5, orders: null }),
        pos({ broker: "Alpaca", account: "Alpaca", shares: 5, average: 11 }),
      ],
    };
    await page();
    const one = (i: number) => root.querySelectorAll<HTMLElement>(".ip-pos")[i];
    expect([0, 1, 2].map((i) => text(one(i)))).toEqual(["LIVE Webull Cash …11 ▾10 shares+$12.40Stop $9.70: it is NOT watched", "PAPER Webull Cash …12 ▾40 shares+$15.20", "PAPER Alpaca ▾5 shares+$1.20"]);
    one(1).querySelector<HTMLElement>(".ip-whose")!.click();
    expect(text(one(1))).toBe("PAPER Webull Cash …12 ▴40 shares+$15.20Bought at$10.86Stop$10.50Orders not read");
    f.stock.PLMF.yours[1].shares = 60;
    await next();
    expect(text(one(1))).toContain("60 shares+$22.80Bought at");
    expect(text(one(0))).not.toContain("Bought at");
  });

  it("says in one quiet line when the accounts were read; the names are a tap away", async () => {
    f = inplayFake("PLMF");
    const early = "2026-12-28T15:01:00Z";
    f.stock.PLMF = { yours: [pos({ shares: 40, average: 10.86, read_at: early })], accounts: [{ name: "Alpaca LIVE", read_at: null, why: "orders are off, not read" }, { name: "Webull Cash PAPER", read_at: early, why: null }] };
    await page();
    expect(text(at(".ip-yours .more-btn"))).toBe("1 of 2 read, 10:01 ▾");
    expect(at(".ip-yours .warn")).toBeNull();
    expect(at(".ip-yours .ip-wrong")).toBeNull();
    expect([...at(".ip-accounts").children].map(text)).toEqual(["Alpaca LIVE: orders are off, not read", "Webull Cash PAPER as of 10:01"]);
    expect(text(at(".ip-pos .ip-card-head"))).toBe("PAPER Webull Cashas of 10:01");
    f.stock.PLMF = { yours: [], accounts: [{ name: "Webull Cash PAPER", read_at: NOW, why: null }] };
    await next();
    expect([text(at(".ip-yours .more-btn")), text(at(".ip-yours > :last-child"))]).toEqual(["1 account as of 10:04 ▾", "You hold none"]);
    f.stock.PLMF = { yours: [], accounts: [{ name: "Webull Cash PAPER", read_at: null, why: "not read yet" }] };
    await next();
    expect(text(at(".ip-yours > :last-child"))).toBe("Not read yet");
  });

  it("a headline opens its story, and one of another day has its date", async () => {
    f = inplayFake("PLMF");
    const row = (id: number, over: any) => ({ id, at: "2026-12-28T13:06:00Z", source: "SEC", headline: `Headline ${id}`, screen_only: false, link: null, ...over });
    f.stock.PLMF = { words: [], news: [row(3, { link: "https://www.sec.gov/x" }), row(2, { source: "IBKR:DJ" }), row(1, { at: "2026-12-22T13:06:00Z", link: "javascript:alert(1)" })] };
    await page();
    const rows = [...root.querySelectorAll(".ip-headline")];
    expect(rows.map((r) => r.querySelector("a")?.getAttribute("href"))).toEqual(["https://www.sec.gov/x", "/news?symbol=PLMF", undefined]);
    expect(text(rows[2])).toBe("Headline 1Dec 22, 8:06 AM · SEC");
    expect(at(".ip-all").getAttribute("href")).toBe("/news?symbol=PLMF");
  });

  it("slow figures hold up neither the book nor each other", async () => {
    f = inplayFake("PLMF");
    await page();
    f.instead = (to) => (to.includes("/telemetry") ? new Promise(() => {}) : undefined);
    button("Figures ▾").click();
    await settle();
    const asked = f.gets("/api/inplay/stock");
    await next();
    await next();
    expect(f.gets("/api/inplay/stock")).toBe(asked + 2);
    expect(f.gets("/api/askj/telemetry")).toBe(1);
  });

  it("what AskJ is doing stands at the button: nothing under it moves", async () => {
    f = inplayFake("PLMF");
    await page();
    f.instead = (to) => (to === "POST /api/inplay/read" ? new Promise(() => {}) : undefined);
    button("Read it").click();
    const says = at(".ip-says");
    expect([text(says), says.parentElement === button("Read it").parentElement]).toEqual(["Reading…", true]);
  });

  it("says that what was typed is no stock, and writes a large price with its comma", async () => {
    f = inplayFake("PLMF");
    f.stock.ZLTX = { price: 1234.5 };
    await page();
    await look("not one!");
    expect(text(at(".ip-head .warn"))).toBe("Not a stock symbol");
    await look("zltx");
    expect(text(at(".ip-head .warn"))).toBe("");
    expect(text(at(".ip-last"))).toBe("1,234.50 +41%");
  });

  it("on the phone the tape has its last trade while there is no line", async () => {
    sessionStorage.setItem("phone.mode", "1");
    f = inplayFake("PLMF");
    const trades = [{ at: NOW, price: 11.2, size: 100, side: "buy" }];
    f.stock.PLMF = { tape: { at: NOW, age_s: 0, trades, line: null } };
    await page();
    expect(text(half(2).querySelector(".ip-line"))).toBe("Last trade 11.20 at 10:04 am");
  });

  it("by the stylesheet the book keeps a height where the columns stand under each other, and none is forced on the phone", () => {
    const css: string = readFileSync("src/inplay.css", "utf8");
    const narrow = css.slice(css.indexOf("@media (max-width: 1000px)"), css.indexOf("/* On the phone: the list"));
    expect(narrow).toMatch(/\.ip-half \.ip-table \{ flex: none; height: calc\(\d+px/);
    expect(css).toMatch(/\.phone-app \.ip-half \.ip-table \{[^}]*height: auto/);
  });
});
