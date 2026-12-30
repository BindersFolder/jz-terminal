import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { exitList, JUST_MOVED, protectPanel, resumeQuestion, rowPrices, sellQuestion, type ExitListOpts, type ProtectOpts } from "../src/exitlist";
import type { ExitPlan, ExitRow } from "../src/exitapi";
import { orderNotices } from "../src/orderreq";

const plan: ExitPlan = { stop: { kind: "pct", value: "2" }, target: null, sale: "market", no_lower: null, floor_pct: 10 };
const row = (x: Partial<ExitRow> = {}): ExitRow => ({
  id: 7, broker: "alpaca", mode: "paper", symbol: "ABCD", status: "on", version: 3, qty: "100", entry: "10.00",
  stop: { kind: "pct", value: "2", price: "9.80" }, target: { kind: "pct", value: "4", price: "10.40" },
  sale: "market", no_lower: null, floor: "8.82", watch: "yes", watch_words: "Watched by your server", checked_at: null, bid: "9.95", src: null, selling: null, words: "On since 10:02 am.", since: "2026-01-02T15:00:00Z", ...x,
});

type Call = { path: string; body: any };
let calls: Call[] = [];
let answers: Record<string, (b: any) => any> = {};
/** The clock before a test holds it still. */
const real = setTimeout;
const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => real(r, 0));
};
/** Schwab's quote route as the server answers it: the bid now, or none fresh. */
let bid: number | null = null;
let quotes: string[] = [];
/** How far this browser's clock has gone since the test began. */
let ahead = 0;
const calm = () => void (ahead += 1500);
beforeEach(() => {
  calls = [];
  answers = {};
  bid = null;
  quotes = [];
  ahead = 0;
  const now = Date.now.bind(Date);
  vi.spyOn(Date, "now").mockImplementation(() => now() + ahead);
  for (const n of orderNotices()?.querySelectorAll(".order-notice") ?? []) n.remove();
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    if (path.startsWith("/api/schwab/quote")) {
      quotes.push(path);
      const symbol = new URLSearchParams(path.split("?")[1]).get("symbol");
      return new Response(JSON.stringify(bid === null ? { problem: "no quote", symbol } : { symbol, bid, ask: bid + 0.01, last: bid, realtime: true, age_s: 0, src: "made up" }));
    }
    const body = JSON.parse(String(init.body));
    calls.push({ path, body });
    const a = await answers[path.replace("/api/alpaca/exits/", "")]?.(body);
    if (a === undefined) throw new Error("down");
    return new Response(typeof a === "string" ? a : JSON.stringify(a), { status: a?.error ? 409 : 200 });
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});
const button = (root: ParentNode, words: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
/** The buttons there to press: one that is away keeps its place and nothing else. */
const names = (root: ParentNode) => [...root.querySelectorAll("button")].filter((b) => !b.classList.contains("xl-away")).map((b) => b.textContent);

describe("the open rows under a ticket", () => {
  let rows: ExitRow[] = [];
  let reads = 0;
  let list: ReturnType<typeof exitList>;
  const mount = (symbol: string | null = "ABCD", fresh = () => true, x: Partial<ExitListOpts> = {}) => {
    reads = 0;
    list = exitList({ rows: () => rows, symbol: () => symbol, fresh, reread: () => void reads++, ...x });
    document.body.append(list.el);
    list.paint();
    calm();
  };

  const told = () => list.el.querySelector(".xl-told")!.textContent;

  it("shows this stock's rows with the server's words, and none of another's", () => {
    rows = [row(), row({ id: 8, symbol: "WXYZ" })];
    mount();
    expect(list.el.querySelectorAll(".xl-row")).toHaveLength(1);
    expect(list.el.querySelector(".xl-words")!.textContent).toBe("Stop 9.80 · Target 10.40 · 100 ABCD On since 10:02 am. Watched by your server");
    expect(names(list.el)).toEqual(["Sell now", "Remove"]);
    rows = [];
    list.paint();
    expect(list.el.hidden).toBe(true);
  });

  it("two brokers' rows of one number: a question asked of one is gone with it, and each is asked of its own broker", async () => {
    rows = [row()];
    mount();
    button(list.el, "Sell now").click();
    expect(button(list.el, "Yes, sell")).toBeDefined();
    rows = [row({ broker: "webull", account: "W1" })];
    list.paint();
    calm();
    expect(button(list.el, "Yes, sell")).toBeUndefined();
    button(list.el, "Remove").click();
    await settle();
    expect(calls).toEqual([{ path: "/api/webull/exits/remove", body: { id: 7, version: 3, which: "both" } }]);
  });

  it.each([
    ["in its words", { words: "Only one trade at 9.70, under your stop. Waiting for a second." }],
    ["where it is watched", { watch_words: "Only one trade at 9.70, under your stop. Waiting for a second." }],
  ])("waiting for a second trade, said %s: the server's words, in amber", (_n, x) => {
    rows = [row()];
    mount();
    expect(list.el.querySelector(".xl-words .warn")).toBeNull();
    rows = [row(x)];
    list.paint();
    expect(list.el.querySelector(".xl-words .warn")!.textContent).toContain("Only one trade at 9.70, under your stop. Waiting for a second.");
  });

  it("one taken off names its account: another account's on the same stock may still be on", async () => {
    rows = [row({ broker: "webull", account: "W1" }), row({ id: 8, broker: "webull", account: "W2" })];
    mount("ABCD", () => true, { who: (r) => `CASH ${r.account}` });
    const answer = { exit: { ...rows[0], status: "ended" } };
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(answer)));
    button(list.el, "Remove").click();
    await settle();
    expect(told()).toBe("Off: nothing sells ABCD in CASH W1 for you now.");
  });

  it("Resume's question names the account it would sell from", () => {
    const r = row({ broker: "webull", mode: "live", account: "W1", qty: "40", status: "needs_you", target: null });
    expect(resumeQuestion(r, 9.7, "CASH W1")).toBe("REAL MONEY. ABCD is 9.70, under your stop of 9.80. Resume sells 40 from CASH W1 now.");
    expect(resumeQuestion(r, null, "CASH W1")).toContain("Resume sells 40 from CASH W1 as soon as a price is read.");
  });

  it("asks that of the row's own account", async () => {
    rows = [row({ broker: "webull", account: "W1", status: "needs_you" })];
    mount("ABCD", () => true, { who: (r) => `CASH ${r.account}` });
    bid = 9.7;
    button(list.el, "Resume").click();
    await settle();
    expect(list.el.querySelector(".xl-ask")!.textContent).toContain("Resume sells 100 from CASH W1 now.");
  });

  it("offers what each state can do", () => {
    const at = (x: Partial<ExitRow>) => {
      rows = [row(x)];
      mount(null);
      const n = names(list.el);
      list.el.remove();
      return n;
    };
    expect(at({ status: "waiting" })).toEqual(["Remove"]);
    // The server sells for its owner only from a row it watches or sells, so that is not offered here.
    expect(at({ status: "needs_you" })).toEqual(["Resume", "Remove"]);
    expect(at({ status: "selling" })).toEqual(["Stop selling"]);
    expect(at({ status: "sold" })).toEqual([]);
    expect(at({ status: "ended" })).toEqual([]);
  });

  it("says when it is not checked, and when what it shows is an old read", () => {
    rows = [row({ watch: "not_checked", watch_words: "Not checked: no fresh price." })];
    mount("ABCD", () => false);
    expect(list.el.querySelector(".warn")!.textContent).toBe("On since 10:02 am. Not checked: no fresh price. As last read.");
  });

  it("Remove acts at once, on the version shown, and says it is off only when the answer does", async () => {
    rows = [row()];
    mount();
    answers.remove = () => ({ exit: row({ status: "ended", version: 4 }) });
    button(list.el, "Remove").click();
    button(list.el, "Remove").click();
    await settle();
    expect(calls).toEqual([{ path: "/api/alpaca/exits/remove", body: { id: 7, version: 3, which: "both" } }]);
    expect(told()).toBe("Off: nothing sells ABCD for you now.");
    expect(reads).toBe(1);
    answers.remove = () => ({ exit: row() });
    button(list.el, "Remove").click();
    await settle();
    expect(told()).toBe("The answer does not say it is done. It is not known whether that was done. Look at the position, its orders and this list before you try again.");
  });

  it("Sell now asks first, in dollars; Keep sends nothing", async () => {
    rows = [row({ mode: "live" })];
    mount();
    button(list.el, "Sell now").click();
    const ask = list.el.querySelector<HTMLElement>(".xl-ask")!;
    expect(ask.hidden).toBe(false);
    expect(ask.querySelector("p")!.textContent).toBe("REAL MONEY. Sell 100 ABCD now? About $995.00, at a bid of 9.95.");
    expect(document.activeElement).toBe(button(ask, "Keep"));
    button(ask, "Keep").click();
    expect(ask.hidden).toBe(true);
    await settle();
    expect(calls).toEqual([]);
    answers["sell-now"] = () => ({ exit: row({ status: "selling", version: 4 }) });
    button(list.el, "Sell now").click();
    const yes = button(list.el, "Yes, sell");
    yes.click();
    yes.click();
    await settle();
    expect(calls).toEqual([{ path: "/api/alpaca/exits/sell-now", body: { id: 7, version: 3 } }]);
    expect(told()).toBe("Your server is selling 100 ABCD.");
    expect(sellQuestion(row({ bid: null }))).toBe("Sell 100 ABCD now? No price is known now.");
  });

  it("a row that changed under the question closes it: only what was asked about is sold", async () => {
    rows = [row()];
    mount();
    button(list.el, "Sell now").click();
    const yes = button(list.el, "Yes, sell");
    rows = [row({ qty: "150" })];
    list.paint();
    expect(told()).toBe("It changed: look again.");
    yes.click();
    await settle();
    expect(calls).toEqual([]);
    // A bid that moved is not a change of the row.
    calm();
    button(list.el, "Sell now").click();
    rows = [row({ qty: "150", bid: "9.90" })];
    list.paint();
    expect(list.el.querySelector<HTMLElement>(".xl-ask")!.hidden).toBe(false);
  });

  it("a refusal is said in the server's words; a lost answer is never said as done or not done", async () => {
    rows = [row({ status: "needs_you" })];
    bid = 9.95;
    mount();
    answers.resume = () => ({ error: "Alpaca still has a sale of ABCD open." });
    button(list.el, "Resume").click();
    await settle();
    expect(told()).toBe("Alpaca still has a sale of ABCD open.");
    delete answers.resume;
    button(list.el, "Resume").click();
    await settle();
    expect(told()).toContain("It is not known whether that was done.");
    expect(calls.map((c) => c.path)).toEqual(["/api/alpaca/exits/resume", "/api/alpaca/exits/resume"]);
  });

  it("no answer in 15 seconds is said as not known, and one that comes for a page left goes to the top of the screen", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    rows = [row()];
    mount();
    answers["sell-now"] = () => new Promise(() => {});
    button(list.el, "Sell now").click();
    button(list.el, "Yes, sell").click();
    await vi.advanceTimersByTimeAsync(15_000);
    await settle();
    expect(told()).toMatch(/^No answer in 15 seconds\. It is not known whether that was done\./);
    answers.remove = () => ({ exit: row({ status: "ended" }) });
    button(list.el, "Remove").click();
    list.stop();
    await settle();
    expect(orderNotices()!.textContent).toContain("Off: nothing sells ABCD for you now.");
  });
});

describe("a row under a finger", () => {
  let rows: ExitRow[] = [];
  let list: ReturnType<typeof exitList>;
  let reads = 0;
  const mount = (x: Partial<ExitListOpts> = {}) => {
    reads = 0;
    list = exitList({ rows: () => rows, symbol: () => "ABCD", fresh: () => true, reread: () => void reads++, ...x });
    document.body.append(list.el);
    list.paint();
    calm();
  };
  const words = () => list.el.querySelector(".xl-words")!.textContent!;
  const told = () => list.el.querySelector(".xl-told")!.textContent;
  const there = (name: string) => names(list.el).includes(name);
  /** The very button on the screen, by its words, whatever it now does. */
  const all = (name: string) => [...list.el.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement;

  it("Stop selling comes in a place of its own, and a tap within a second of it does nothing", async () => {
    rows = [row()];
    mount();
    const sell = all("Sell now");
    answers.remove = () => ({ exit: row({ status: "ended", version: 5 }) });
    rows = [row({ status: "selling", version: 4, qty: "0", selling: { kind: "stop", qty: "100", price: "9.59" } })];
    list.paint();
    // The button that was there is the same one, out of reach; none has come in its place.
    expect(all("Sell now")).toBe(sell);
    expect([sell.disabled, sell.classList.contains("xl-away")]).toEqual([true, true]);
    const stop = all("Stop selling");
    expect(there("Stop selling")).toBe(true);
    const others = ["Sell now", "Resume", "Remove"].map((n) => all(n));
    expect(others.some((b) => b === stop)).toBe(false);
    stop.click();
    await settle();
    expect(calls).toEqual([]);
    expect(told()).toBe(JUST_MOVED);
    calm();
    stop.click();
    await settle();
    expect(calls).toEqual([{ path: "/api/alpaca/exits/remove", body: { id: 7, version: 4, which: "both" } }]);
  });

  it("another row that comes, goes or changes holds every button for a second too; a read that moves nothing holds none", async () => {
    rows = [row({ id: 8, status: "waiting" }), row()];
    mount();
    answers.remove = () => ({ exit: row({ status: "ended" }) });
    rows = [row()];
    list.paint();
    all("Remove").click();
    await settle();
    expect(calls).toEqual([]);
    expect(told()).toBe(JUST_MOVED);
    calm();
    rows = [row({ bid: "9.90" })];
    list.paint();
    all("Remove").click();
    await settle();
    expect(calls).toHaveLength(1);
  });

  it("the list moved as a whole holds no button, a row moved in it does", async () => {
    let [top, inner] = [500, 40];
    // As a browser answers: from the window's top, and zero for what is not laid out.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const y = this.classList.contains("xl") ? top : this.hidden ? 0 : top + inner;
      return { top: y, bottom: y } as DOMRect;
    });
    rows = [row({ id: 8, status: "sold" }), row()];
    mount();
    answers.remove = () => ({ exit: row({ status: "ended" }) });
    [top, inner] = [462, 40];
    list.paint();
    const remove = [...list.el.querySelectorAll<HTMLButtonElement>(".xl-b-remove")][1];
    remove.click();
    await settle();
    expect(calls).toHaveLength(1);
    calm();
    list.paint();
    calm();
    [top, inner] = [462, 59];
    list.paint();
    remove.click();
    await settle();
    expect(calls).toHaveLength(1);
    expect(list.el.textContent).toContain(JUST_MOVED);
  });

  it("the answer Yes to a question is held as well", async () => {
    rows = [row({ id: 8, status: "waiting" }), row()];
    mount();
    const mine = [...list.el.querySelectorAll<HTMLElement>(".xl-row")][1];
    [...mine.querySelectorAll("button")].find((b) => b.textContent === "Sell now")!.click();
    rows = [row()];
    list.paint();
    all("Yes, sell").click();
    await settle();
    expect(calls).toEqual([]);
    answers["sell-now"] = () => ({ exit: row({ status: "selling" }) });
    calm();
    all("Yes, sell").click();
    await settle();
    expect(calls.map((c) => c.path)).toEqual(["/api/alpaca/exits/sell-now"]);
  });

  it("a row that needs its owner says where to sell from", () => {
    rows = [row({ status: "needs_you", watch: "not_checked", watch_words: "Not watched", words: "Alpaca refused it twice." })];
    mount();
    expect(words()).toBe("Stop 9.80 · Target 10.40 · 100 ABCD Alpaca refused it twice. Not watched. To sell now, use SELL on the ticket.");
    expect(all("Sell now").disabled).toBe(true);
  });

  it("Resume at a price through a line asks first, at a bid read now and not the row's old one", async () => {
    rows = [row({ status: "needs_you", watch: "not_checked", qty: "10", bid: "9.95", stop: { kind: "price", value: "9.80", price: "9.80" } })];
    mount();
    answers.resume = () => ({ exit: row({ status: "on", version: 4 }) });
    const ask = () => list.el.querySelector<HTMLElement>(".xl-ask")!;
    for (const [at, says] of [
      [9.19, "ABCD is 9.19, under your stop of 9.80. Resume sells 10 now."],
      [9.8, "ABCD is 9.80, at your stop of 9.80. Resume sells 10 now."],
      [10.5, "ABCD is 10.50, over your target of 10.40. Resume sells 10 now."],
      [null, "No fresh price of ABCD now (last read 9.95). If it is at or under your stop of 9.80, or at or over your target of 10.40, Resume sells 10 as soon as a price is read."],
    ] as const) {
      bid = at;
      all("Resume").click();
      await settle();
      expect(ask().hidden).toBe(false);
      expect(ask().querySelector("p")!.textContent).toBe(says);
      expect(calls).toEqual([]);
      all("Keep").click();
    }
    expect(quotes[0]).toBe("/api/schwab/quote?symbol=ABCD&for=alpaca");
    bid = 9.19;
    all("Resume").click();
    await settle();
    all("Yes, resume").click();
    await settle();
    expect(calls).toEqual([{ path: "/api/alpaca/exits/resume", body: { id: 7, version: 3 } }]);
    expect(resumeQuestion(row({ mode: "live", qty: "10" }), 9.19)).toBe("REAL MONEY. ABCD is 9.19, under your stop of 9.80. Resume sells 10 now.");
  });

  it("Resume between its prices just resumes, and its note goes once the row is in another state", async () => {
    rows = [row({ status: "needs_you", watch: "not_checked" })];
    bid = 9.95;
    mount();
    answers.resume = () => ({ exit: row({ version: 4 }) });
    all("Resume").click();
    await settle();
    expect(calls).toHaveLength(1);
    expect(told()).toBe("Your server watches ABCD again.");
    // The read from before the answer, then the ones after it.
    list.paint();
    rows = [row({ version: 4 })];
    list.paint();
    expect(told()).toBe("Your server watches ABCD again.");
    rows = [row({ status: "needs_you", version: 5 })];
    list.paint();
    expect(told()).toBe("");
  });

  it("while it sells it says the shares of its sale, and while it waits none", () => {
    expect(rowPrices(row({ status: "selling", qty: "0", selling: { kind: "stop", qty: "100", price: "9.59" } }))).toBe("Stop 9.80 · Target 10.40 · 100 ABCD");
    expect(rowPrices(row({ status: "waiting", qty: "0" }))).toBe("Stop 9.80 · Target 10.40 · ABCD");
  });

  it("while the market is closed Sell now is not to be pressed, and it says when it is; an old read of that keeps nobody out", () => {
    let fresh = true;
    rows = [row({ watch: "closed", watch_words: "Market closed. Watched again Sun 8:00 pm" })];
    mount({ fresh: () => fresh });
    expect(all("Sell now").disabled).toBe(true);
    expect(there("Sell now")).toBe(true);
    expect(words()).toContain("Market closed. Watched again Sun 8:00 pm. Sell now works again Sun 8:00 pm.");
    fresh = false;
    list.paint();
    expect(all("Sell now").disabled).toBe(false);
    fresh = true;
    rows = [row()];
    list.paint();
    expect(all("Sell now").disabled).toBe(false);
  });

  it("Stop selling that leaves the row to its owner is an answer: the row's own words", async () => {
    rows = [row({ status: "selling", selling: { kind: "stop", qty: "100", price: null } })];
    mount();
    const says = "You stopped the sale, but one may still go through. Alpaca has not said yet how it ended.";
    answers.remove = () => ({ exit: row({ status: "needs_you", version: 5, words: says }) });
    all("Stop selling").click();
    await settle();
    expect(told()).toBe(says);
    expect(list.el.querySelector(".xl-told .warn")).not.toBeNull();
  });

  it("a stop reached and not sold is amber, edge and words", () => {
    rows = [row()];
    mount();
    expect(list.el.querySelector(".xl-row")!.classList.contains("xl-warn")).toBe(false);
    rows = [row({ words: "ABCD is 8.70, under your floor of 8.82. Not sold. Sell now sells it at any price." })];
    list.paint();
    expect(list.el.querySelector(".xl-row")!.classList.contains("xl-warn")).toBe(true);
    expect(list.el.querySelector(".xl-words .warn")!.textContent).toContain("under your floor of 8.82. Not sold.");
  });

  it("a read without the stops says so and keeps the last ones", () => {
    let unread = false;
    rows = [row()];
    mount({ unread: () => unread });
    unread = true;
    list.paint();
    expect(list.el.textContent).toContain("Stops not read now: these are the last ones read.");
    expect(words()).toContain("As last read.");
    rows = [];
    list.paint();
    expect(list.el.hidden).toBe(false);
    expect(list.el.textContent).toBe("Stops not read now: there may be one on ABCD.");
    unread = false;
    list.paint();
    expect(list.el.hidden).toBe(true);
  });
});

describe("Protect", () => {
  const SAID = { on: true, stop_about: "9.80", target_about: null, floor: "8.82", joins: null, words: ["Stop 9.80, 2% under your cost."] };
  let on: ExitRow[] = [];
  let p: ReturnType<typeof protectPanel>;
  const mount = (x: Partial<ProtectOpts> = {}) => {
    on = [];
    p = protectPanel({ symbol: "ABCD", places: [{ broker: "alpaca", mode: "paper" }], start: plan, price: () => 10, qty: () => 100, started: (r) => void on.push(r), shut: () => p.stop(), ...x });
    document.body.append(p.el);
  };
  const out = () => p.el.querySelector(".xp-out")!.textContent;
  const turnOn = () => [...p.el.querySelectorAll("button")].find((b) => b.textContent!.startsWith("Turn on")) as HTMLButtonElement;

  it("Preview, then Turn on: the words first, the ref once", async () => {
    mount();
    expect(turnOn().disabled).toBe(true);
    answers.preview = () => ({ ref: "X1", exit: SAID, qty: "100", words: ["Covers the 100 you hold.", ...SAID.words] });
    answers.start = () => ({ exit: row({ target: null }) });
    button(p.el, "Preview").click();
    await settle();
    expect(calls[0]).toEqual({ path: "/api/alpaca/exits/preview", body: { mode: "paper", symbol: "ABCD", plan } });
    expect(out()).toBe("Covers the 100 you hold.Stop 9.80, 2% under your cost.");
    expect(turnOn().disabled).toBe(false);
    turnOn().click();
    turnOn().click();
    await settle();
    expect(calls.slice(1)).toEqual([{ path: "/api/alpaca/exits/start", body: { ref: "X1" } }]);
    expect(on.map((r) => r.id)).toEqual([7]);
    expect(out()).toBe(`On: ${rowPrices(row({ target: null }))}.`);
  });

  it("any change ends what was previewed", async () => {
    mount();
    answers.preview = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
    button(p.el, "Preview").click();
    await settle();
    const v = p.el.querySelector<HTMLInputElement>("[aria-label='Stop value']")!;
    v.value = "3";
    v.dispatchEvent(new Event("input", { bubbles: true }));
    expect(turnOn().disabled).toBe(true);
    expect(out()).toBe("Changed: preview again.");
  });

  it("an answer without the stop asked for, or with stops for real money off, offers no Turn on", async () => {
    mount({ places: [{ broker: "alpaca", mode: "live" }] });
    for (const [a, words] of [
      [{ ref: "X1", qty: "100", words: ["ok"] }, "not whole"],
      [{ exit: SAID, qty: "100", words: SAID.words }, "not whole"],
      [{ ref: "X1", exit: { ...SAID, on: false }, qty: "100", words: SAID.words }, "Stops for real money are off"],
      [{ error: "You hold no ABCD here." }, "You hold no ABCD here."],
    ] as const) {
      answers.preview = () => a;
      button(p.el, "Preview").click();
      await settle();
      expect(out()).toContain(words);
      expect(turnOn().disabled).toBe(true);
    }
  });

  it("with two accounts it asks which, and a changed pick ends the Preview", async () => {
    mount({ places: [{ broker: "alpaca", mode: "paper" }, { broker: "alpaca", mode: "live" }] });
    button(p.el, "Preview").click();
    await settle();
    expect(out()).toBe("Pick the account: paper or LIVE.");
    expect(calls).toEqual([]);
    answers.preview = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
    button(p.el, "Alpaca paper").click();
    button(p.el, "Preview").click();
    await settle();
    expect(turnOn().disabled).toBe(false);
    button(p.el, "Alpaca LIVE").click();
    expect(turnOn().disabled).toBe(true);
    expect(turnOn().textContent).toBe("Turn on · LIVE");
  });

  it("names the account at a broker with several, sends it, and never takes another account's row for its own", async () => {
    const place = { broker: "webull" as const, mode: "paper" as const, account: "W1", name: "CASH · ****1111" };
    mount({ places: [place] });
    expect(p.el.querySelector("strong")!.textContent).toBe("Protect ABCD · CASH · ****1111");
    answers["/api/webull/exits/preview"] = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
    answers["/api/webull/exits/start"] = () => ({ exit: row({ account: "W2" }) });
    button(p.el, "Preview").click();
    await settle();
    expect(calls).toEqual([{ path: "/api/webull/exits/preview", body: { mode: "paper", symbol: "ABCD", plan, account: "W1" } }]);
    turnOn().click();
    await settle();
    expect(on).toEqual([]);
    expect(out()).toContain("It may be on.");
    p.stop();
    p.el.remove();
    mount({ places: [{ broker: "alpaca", mode: "paper" }, place] });
    button(p.el, "Preview").click();
    await settle();
    expect(out()).toBe("Pick the account first.");
    expect(button(p.el, "Webull paper · CASH · ****1111")).toBeDefined();
  });

  it("a lost or wrong answer to Turn on is never taken for on", async () => {
    let reads = 0;
    mount({ reread: () => void reads++ });
    answers.preview = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
    for (const [a, words] of [
      [undefined, "It may be on."],
      [{ exit: row({ symbol: "WXYZ" }) }, "It may be on."],
      [{ exit: row({ status: "ended" }) }, "It may be on."],
      [{ error: "ABCD has an open row now." }, "ABCD has an open row now."],
    ] as const) {
      answers.start = () => a;
      button(p.el, "Preview").click();
      await settle();
      turnOn().click();
      await settle();
      expect(out()).toContain(words);
      expect(turnOn().disabled).toBe(true);
    }
    expect([on, reads]).toEqual([[], 4]);
  });
});

describe("the room the rows and Protect take", () => {
  // jsdom lays nothing out: what the stylesheet says of each place.
  let css = "";
  beforeAll(async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
  });
  const rule = (name: string) => css.split("\n").filter((l) => l.startsWith(`${name} {`)).join(" ");

  it("a button that is away keeps its place, and Stop selling shares its own with none", () => {
    expect(rule(".xl-away")).toContain("visibility: hidden");
    const column = (l: string) => /grid-column: ([0-9])/.exec(css.split("\n").find((r) => new RegExp(`^(\\.xl-b-[a-z]+, )*\\.xl-b-${l}\\b[^{]*\\{ grid-column`).test(r)) ?? "")?.[1];
    expect(["stop", "sell", "resume", "remove"].map(column)).toEqual(["1", "2", "2", "3"]);
  });

  it("where words and buttons do not fit side by side the buttons go under them", () => {
    expect(rule(".xl-row")).toMatch(/display: flex; flex-wrap: wrap/);
    expect(rule(".xl-words")).toMatch(/flex: 1 1 16em/);
  });

  it("what Protect's Preview says is never cut off or behind a scroll", () => {
    expect(rule(".xp-out")).toMatch(/min-height: 14\.5em/);
    expect(rule(".xp-out")).not.toMatch(/overflow|[ {]height:/);
  });
});
