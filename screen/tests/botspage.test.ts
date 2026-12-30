import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { aBot, aTrade, botFake, signal, type Fake } from "./botfake";

const NOTHING = "Watches only, sends no order";
let f: Fake;
let root: HTMLElement;
let went: string[];

const settle = () => vi.advanceTimersByTimeAsync(20);
const text = (el: Element | null | undefined) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();
const button = (words: string, at: ParentNode = root) => [...at.querySelectorAll<HTMLButtonElement>("button")].find((b) => text(b) === words)!;
const row = (id: number) => root.querySelector<HTMLElement>(`.bot-row[data-bot="${id}"]`)!;
const onTap = (e: Event) => {
  const a = (e.target as HTMLElement).closest("a[data-nav]");
  if (!a) return;
  e.preventDefault();
  went.push(a.getAttribute("href")!);
};

const waiting = (over = {}) => aBot({ state: "on", now_words: "Waiting, now $4.91", filled_in: [], ...over });
/** As the program words one that is over. */
const ended = (over = {}) => aBot({ id: 3, state: "ended", now_words: "Would have lost $12.00", runs: "Ran today", result: "-12.00", trades: 1, filled_in: [], ...over });
const order = () => [...root.querySelectorAll<HTMLElement>(".bot-row")].map((r) => Number(r.dataset.bot));
const shown = () => [...root.querySelectorAll<HTMLElement>(".bot-row")].filter((r) => !r.closest("[hidden]")).map((r) => Number(r.dataset.bot));
const next = () => vi.advanceTimersByTimeAsync(5_100);
const holding = (over = {}) => aBot({ id: 8, name: "ABCD over $2.10", state: "on", now_words: "Holding 80, now $5.21", result: "12.80", trades: 1, last: { at: "2026-12-28T15:31:00Z", words: "Would have bought 80 at $5.05" }, ...over });

async function page(search = "", ...bots: any[]) {
  f = f ?? botFake(bots);
  if (bots.length) f.bots = bots;
  vi.stubGlobal("fetch", f.fetch);
  history.replaceState(null, "", `/bots${search}`);
  const { botsPage } = await import("../src/pages/bots");
  root = document.createElement("main");
  document.body.append(root);
  botsPage(root);
  await settle();
}

beforeEach(() => {
  vi.resetModules();
  vi.useFakeTimers();
  localStorage.clear();
  f = botFake();
  went = [];
  document.body.replaceChildren();
  document.addEventListener("click", onTap);
});
afterEach(() => {
  document.removeEventListener("click", onTap);
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the Bots page", () => {
  it("says in one line how the day stands and, once for all of them, that they send no order; every bot has a row", async () => {
    await page("", waiting(), holding(), aBot({ id: 9, name: "A DRAFT" }));
    expect(text(root.querySelector(".bots-totals"))).toBe("Money in use $404.00 of $2,000.00Planned risk $20.00Today +$12.80");
    expect(text(root.querySelector(".bots-top > .bots-nothing"))).toBe(NOTHING);
    expect(root.querySelectorAll(".bot-row").length).toBe(3);
    expect(text(root).split(NOTHING).length).toBe(2);
    expect(text(row(7))).toContain("Waiting, now $4.91");
    expect(text(row(8).querySelector(".bot-row-today"))).toBe("+$12.80");
    expect(text(row(9))).toContain("Not started");
    expect(row(7).querySelector("a.bot-name")!.getAttribute("href")).toBe("/bots?id=7");
    expect([...row(8).querySelectorAll(".fold-pop button")].map(text)).toEqual(["End bot", "Copy as a new rule"]);
    expect([...row(9).querySelectorAll(".fold-pop button")].map(text)).toEqual(["Copy as a new rule", "Throw away"]);
  });

  it("a row says how it runs only where that differs from the page's line", async () => {
    await page("", waiting(), holding({ mode: "paper" }));
    expect(text(row(7).querySelector(".bot-row-name"))).toBe("QMVR over $5.00");
    expect(text(row(8).querySelector(".bot-row-name"))).toBe("ABCD over $2.10PAPER");
  });

  it("one that is over shows its result once, in its column, and beside it how it ended or on which day", async () => {
    await page(
      "",
      ended(),
      ended({ id: 2, now_words: "Would have made +$1,048.80, $5.60 reached", result: "1048.80" }),
      ended({ id: 1, now_words: "Did not fire", result: null, runs: "Ran Wed Dec 23" }),
    );
    const now = (id: number) => text(row(id).querySelector(".bot-row-now"));
    expect([now(3), now(2), now(1)]).toEqual(["Over", "Over, $5.60 reached", "Did not fire, ran Wed Dec 23"]);
    expect(text(row(3).querySelector(".bot-row-today"))).toBe("−$12.00");
    expect(text(row(3)).match(/12/g)!.length).toBe(1);
    expect(text(row(2).querySelector(".bot-row-today"))).toBe("+$1,048.80");
  });

  it("what waits for the user comes first, then what runs, then what is over, each the newest first", async () => {
    await page("", ended({ id: 12 }), waiting({ id: 11 }), waiting({ id: 10, state: "paused", now_words: "Paused" }), aBot({ id: 9 }), ended({ id: 8 }), aBot({ id: 7, state: "asking" }), waiting({ id: 6 }));
    expect(order()).toEqual([9, 7, 11, 10, 6, 12, 8]);
    // Neither a price, nor Pause, nor the program's own order moves a row.
    const rows = [...root.querySelectorAll(".bot-row")];
    f.bots.reverse();
    f.bots.find((b) => b.id === 6).now_words = "Waiting, now $4.97";
    button("Pause", row(11)).click();
    await settle();
    await next();
    expect(text(row(11))).toContain("Resume");
    expect([...root.querySelectorAll(".bot-row")]).toEqual(rows);
  });

  it("one that ended while its trade is still followed stays with those that run, until the trade is over", async () => {
    await page("", ended({ id: 9, now_words: "Would have bought 80 at $5.03, now $4.47, -$45. Over, and this trade is still followed", result: "-45.00" }), waiting());
    expect(order()).toEqual([9, 7]);
    expect(text(row(9).querySelector(".bot-row-now"))).toBe("Would have bought 80 at $5.03, now $4.47. Over, and this trade is still followed");
    f.bots[0].now_words = "Would have lost $45.00";
    await next();
    expect(order()).toEqual([7, 9]);
  });

  it("a row that ends moves alone: a neighbour keeps its open question and the keyboard", async () => {
    await page("", waiting({ id: 9 }), holding(), waiting());
    f.signals[8] = [signal("2026-12-28T15:31:00Z", { trade: aTrade() })];
    button("End bot", row(8)).click();
    await settle();
    expect(document.activeElement).toBe(button("End it now", row(8)));
    const moved: Node[] = [];
    const watch = new MutationObserver((all) => moved.push(...all.flatMap((m) => [...m.removedNodes])));
    watch.observe(root.querySelector(".bots-list")!, { childList: true, subtree: true });
    Object.assign(f.bots[0], ended({ id: 9 }));
    await next();
    expect(order()).toEqual([8, 7, 9]);
    expect(document.activeElement).toBe(button("End it now", row(8)));
    expect(moved.filter((n) => (n as Element).classList?.contains("bot-row"))).toEqual([row(9)]);
    watch.disconnect();
  });

  it("more than five that are over fold behind one line with their number, and stay as the user put them", async () => {
    const over = (n: number) => Array.from({ length: n }, (_, i) => ended({ id: 20 - i }));
    await page("", waiting({ id: 30 }), ...over(6));
    const line = () => root.querySelector<HTMLButtonElement>(".bots-over")!;
    expect(text(line())).toBe("6 ended");
    expect(line().getAttribute("aria-expanded")).toBe("false");
    expect(shown()).toEqual([30]);
    line().click();
    expect(line().getAttribute("aria-expanded")).toBe("true");
    expect(shown()).toEqual([30, 20, 19, 18, 17, 16, 15]);
    f.bots.push(ended({ id: 14 }));
    await next();
    expect(text(line())).toBe("7 ended");
    expect(shown().length).toBe(8);
    line().click();
    await next();
    expect(shown()).toEqual([30]);
  });

  it("five that are over just stand there, and a sixth takes none of them out of sight", async () => {
    await page("", waiting({ id: 30 }), ...Array.from({ length: 5 }, (_, i) => ended({ id: 20 - i })));
    const line = root.querySelector<HTMLElement>(".bots-over")!;
    expect(line.hidden).toBe(true);
    expect(shown().length).toBe(6);
    Object.assign(f.bots[0], ended({ id: 30 }));
    await next();
    expect(line.hidden).toBe(false);
    expect(text(line)).toBe("6 ended");
    expect(shown().length).toBe(6);
  });

  it("Resume with a number missing opens the four boxes in the row, with that one marked, and then waits for a tap of its own", async () => {
    f.numbers = { money: "2000", risk: null, day_loss: null, at_once: null, set: false, suggested: { risk: "20", day_loss: "60" } };
    await page("", waiting({ state: "paused", now_words: "Paused", need: ["risk"] }));
    const box = (name: string) => row(7).querySelector<HTMLInputElement>(`[name="${name}"]`)!;
    button("Resume", row(7)).click();
    await settle();
    expect(text(row(7))).toContain("Type your risk a trade first.");
    expect(["money", "risk", "day_loss", "at_once"].map((n) => box(n).value)).toEqual(["2000", "20", "60", ""]);
    expect(box("risk").classList.contains("need")).toBe(true);
    expect(document.activeElement).toBe(box("risk"));
    // A read meanwhile leaves what is typed.
    box("at_once").value = "3";
    await next();
    expect(box("at_once").value).toBe("3");
    f.instead = (to) => (to.endsWith("/numbers") ? { status: 400, data: { error: "Trades at once: 1 or more" } } : undefined);
    box("at_once").form!.requestSubmit();
    await settle();
    expect(text(row(7))).toContain("Trades at once: 1 or more");
    expect(box("at_once").value).toBe("3");
    f.instead = () => undefined;
    box("at_once").form!.requestSubmit();
    await settle();
    expect(f.posts().at(-1)).toEqual({ to: "POST /api/bots/numbers", body: { money: "2000", risk: "20", day_loss: "60", at_once: 3 } });
    expect(box("risk")).toBeNull();
    expect(document.activeElement).toBe(button("Resume", row(7)));
    button("Resume", row(7)).click();
    await settle();
    expect(button("Pause", row(7))).toBeDefined();
  });

  it("those boxes go with Back, with Esc, and when the numbers were set in another window", async () => {
    await page("", waiting({ state: "paused", now_words: "Paused", need: ["risk"] }));
    const boxes = () => row(7).querySelector(".bot-edit");
    const resume = async () => {
      button("Resume", row(7)).click();
      await settle();
      expect(boxes()).not.toBeNull();
    };
    await resume();
    button("Back", row(7)).click();
    expect(boxes()).toBeNull();
    await resume();
    boxes()!.querySelector("input")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(boxes()).toBeNull();
    await resume();
    f.bots[0].need = [];
    await next();
    expect(boxes()).toBeNull();
    expect(text(row(7).querySelector(".bot-under"))).toBe("");
  });

  it("the day's limit reached is said in the line of totals", async () => {
    f.limit_hit = true;
    await page("", waiting());
    expect(text(root.querySelector(".bots-totals .warn"))).toContain("The most to lose a day, $60.00, is reached");
  });

  it("an empty page says what to type and offers the example, which opens the rule it is read as", async () => {
    await page();
    expect(root.querySelectorAll(".bot-row").length).toBe(0);
    expect(text(root.querySelector(".bots-empty > p"))).toBe("Type what a bot should watch, and what it should do then.");
    expect(text(root.querySelector(".bots-empty"))).toContain(NOTHING);
    const input = root.querySelector<HTMLInputElement>("input")!;
    root.querySelector<HTMLButtonElement>(".bots-new .link")!.click();
    expect(input.value).toMatch(/^Hey bot, watch NVDA/);
    f.read = () => ({ kind: "draft", words: "", bot: aBot({ id: 12, message_id: null }) });
    input.form!.requestSubmit();
    input.form!.requestSubmit();
    expect(text(root)).toContain("Reading it…");
    await settle();
    expect(f.posts()).toEqual([{ to: "POST /api/bots/words", body: { text: input.value, bot_id: null } }]);
    expect(went).toEqual(["/bots?id=12"]);
  });

  it("+ New bot opens the same line over the list, and says what it cannot do yet in the program's words", async () => {
    await page("", waiting());
    expect(root.querySelector(".bots-new")).toBeNull();
    button("+ New bot").click();
    const input = root.querySelector<HTMLInputElement>(".bots-new input")!;
    expect(document.activeElement).toBe(input);
    f.read = () => ({ kind: "not_yet", words: "A bot cannot sell short yet.", bot: null });
    input.value = "Hey bot, short QMVR";
    input.form!.requestSubmit();
    await settle();
    expect(text(root.querySelector(".bots-new"))).toContain("A bot cannot sell short yet.");
    expect(input.value).toBe("Hey bot, short QMVR");
    expect(went).toEqual([]);
  });

  it("a read that fails keeps the last rows and says since when; the next good one takes that away", async () => {
    await page("", waiting());
    f.instead = (to) => (to === "GET /api/bots" ? { status: 500, data: { error: "The store is busy." } } : undefined);
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(root.querySelector(".bots-says"))).toMatch(/^Not read since \d+:\d\d [ap]m: The store is busy\.$/);
    expect(text(row(7))).toContain("Waiting, now $4.91");
    f.instead = () => undefined;
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(root.querySelector(".bots-says"))).toBe("");
    f.problem = "No prices since 10:31 am: the bots wait.";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(root.querySelector(".bots-says"))).toBe("No prices since 10:31 am: the bots wait.");
  });

  it("Pause all pauses each bot that runs, one after the other, and names the one it could not", async () => {
    await page("", waiting(), holding(), waiting({ id: 10, name: "ZZZ", state: "paused" }));
    f.instead = (to) => (to === "POST /api/bots/8/move" ? { status: 500, data: { error: "no" } } : undefined);
    button("Pause all").click();
    await settle();
    expect(f.posts().map((p) => [p.to, p.body.to])).toEqual([["POST /api/bots/7/move", "paused"], ["POST /api/bots/8/move", "paused"]]);
    expect(text(root.querySelector(".bots-says"))).toBe("Not paused: ABCD over $2.10");
    expect(button("Resume", row(7))).toBeDefined();
    // Said beside what the program itself has to say, and only as long as it is true.
    f.problem = "Nothing has looked at a price since 10:31 am.";
    await next();
    expect(text(root.querySelector(".bots-says"))).toBe("Not paused: ABCD over $2.10. Nothing has looked at a price since 10:31 am.");
    f.bots.find((b) => b.id === 8).state = "paused";
    await next();
    expect(text(root.querySelector(".bots-says"))).toBe("Nothing has looked at a price since 10:31 am.");
  });

  it("End bot in a row asks only while a pretend trade is open, and a read meanwhile leaves the question", async () => {
    await page("", waiting(), holding());
    f.signals[8] = [signal("2026-12-28T15:31:00Z", { trade: aTrade() })];
    button("End bot", row(8)).click();
    await settle();
    expect(text(row(8))).toContain("End the pretend trade now, or let it run to its stop?");
    const was = row(8);
    await vi.advanceTimersByTimeAsync(5_100);
    expect(row(8)).toBe(was);
    button("End it now", row(8)).click();
    await settle();
    expect(f.posts()).toEqual([{ to: "POST /api/bots/8/move", body: { to: "ended", version: 1, trade: "now" } }]);
    expect(text(row(8))).not.toContain("End the pretend trade now");
    button("End bot", row(7)).click();
    await settle();
    expect(f.posts().at(-1)).toEqual({ to: "POST /api/bots/7/move", body: { to: "ended", version: 1 } });
  });

  it("Copy as a new rule opens the copy, and Throw away takes the draft's row off", async () => {
    await page("", holding(), aBot({ id: 9 }));
    button("Copy as a new rule", row(8)).click();
    await settle();
    expect(went).toEqual(["/bots?id=90"]);
    button("Throw away", row(9)).click();
    await settle();
    expect(row(9)).toBeNull();
  });

  it("nothing of the first bots is left on it", async () => {
    await page("", waiting());
    expect(root.querySelector('a[href="/oldbots"], a[href="/strategies"], a[href="/fills"]')).toBeNull();
  });

  it("asks nothing while the window is out of sight, and again as soon as it is back", async () => {
    await page("", waiting());
    const reads = () => f.sent.filter((s) => s.to === "GET /api/bots").length;
    const n = reads();
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(reads()).toBe(n);
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(reads()).toBe(n + 1);
    hidden.mockRestore();
  });
});

describe("one bot", () => {
  it("shows its rule, its signals and how it turned out", async () => {
    f.signals[8] = [
      signal("2026-12-28T15:31:00Z", { trade: aTrade() }),
      signal("2026-12-28T14:45:00Z", { words: "Would have bought 80 at $4.99", trade: aTrade({ state: "over", result: "-20.00", words: "Stopped at $4.74" }) }),
      signal("2026-12-28T14:40:00Z", { did: "missed", words: "Missed: the price ran past $5.05" }),
    ];
    await page("?id=8", waiting(), holding({ trades: 2 }));
    expect(text(root.querySelector("h1"))).toBe("ABCD over $2.10");
    expect(text(root).split(NOTHING).length).toBe(2);
    expect(text(root.querySelector(".bot-rule"))).toContain("QMVR trades over $5.00");
    expect(text(root.querySelector(".bot-rule"))).toContain("Hey bot, buy QMVR over 5 with a stop at 4.80");
    const sigs = [...root.querySelectorAll(".bot-sig")].map(text);
    expect(sigs.length).toBe(3);
    expect(sigs[0]).toContain("10:31 am");
    expect(sigs[0]).toContain("Holding 80, now $5.21");
    expect(sigs[1]).toContain("−$20.00");
    expect(sigs[2]).toContain("Missed: the price ran past $5.05");
    expect(text(root.querySelector(".bot-out"))).toBe("How it turned outTrades 2Won 0Lost 1Result +$12.80Pretend fills are kinder than real ones, and no costs are taken off.");
  });

  it("one that is over shows its result beside its name once", async () => {
    await page("?id=3", ended({ now_words: "Would have lost $12.00, 3:45 PM" }));
    expect(text(root.querySelector("header .bots-now"))).toBe("Over, 3:45 PM");
    expect(text(root.querySelector("header .bot-result"))).toBe("−$12.00");
    expect(text(root.querySelector("header"))).toContain(NOTHING);
  });

  it("Resume with a number missing opens the four boxes here too", async () => {
    await page("?id=7", waiting({ state: "paused", now_words: "Paused", need: ["risk"] }));
    button("Resume").click();
    await settle();
    expect(document.activeElement).toBe(root.querySelector(`.bot-under [name="risk"]`));
  });

  it("reads its signals again only when something about it changed", async () => {
    await page("?id=8", holding());
    const reads = () => f.sent.filter((s) => s.to === "GET /api/bots/8").length;
    expect(reads()).toBe(1);
    await vi.advanceTimersByTimeAsync(15_000);
    expect(reads()).toBe(1);
    f.bots[0].now_words = "Holding 80, now $5.30";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(reads()).toBe(2);
    expect(text(root.querySelector("header"))).toContain("Holding 80, now $5.30");
  });

  it("a draft is the card, with room to type an answer; once started it is the bot's page", async () => {
    await page("?id=7", aBot({ state: "asking", lines: [], questions: [{ words: "Over which price?", choices: [] }] }));
    // Its words are the card's name, and stand there once.
    expect(root.querySelector<HTMLElement>(".bot-typed")!.hidden).toBe(true);
    const input = root.querySelector<HTMLInputElement>(".bot-card input")!;
    input.value = "over 5";
    f.read = (t, id) => ({ kind: "draft", words: "", bot: Object.assign(f.bots[0], aBot({ id, version: 2, said: t })) });
    input.form!.requestSubmit();
    await settle();
    expect(f.posts()[0].body).toEqual({ text: "over 5", bot_id: 7 });
    expect(root.querySelector<HTMLElement>(".bot-typed")!.hidden).toBe(false);
    button("Start").click();
    await settle();
    expect(root.querySelector(".bot-card")).toBeNull();
    expect(root.querySelector(".bot-rule")).not.toBeNull();
    expect([...root.querySelectorAll(".bot-main button")].map(text)).toEqual(["Pause", "End bot"]);
  });

  it("one that was thrown away says so, and the way back is there", async () => {
    await page("?id=44", waiting());
    expect(text(root)).toContain("This bot was thrown away.");
    expect(root.querySelector(".bots-back")!.getAttribute("href")).toBe("/bots");
  });
});

describe("the phone", () => {
  it("has a word for In play and one for the Bots page beside AskJ's chat, and the full screen, with them in the top bar, does not", async () => {
    vi.stubGlobal("fetch", f.fetch);
    const { askjPage } = await import("../src/pages/askj");
    const words = async () => {
      root = document.createElement("main");
      document.body.replaceChildren(root);
      askjPage(root);
      await settle();
      return [...root.querySelectorAll(".askj-tab")].map(text);
    };
    expect(await words()).not.toContain("Bots");
    document.documentElement.classList.add("phone");
    expect((await words()).slice(0, 3)).toEqual(["Copilot Chat", "In play", "Bots"]);
    document.documentElement.classList.remove("phone");
    for (const a of root.querySelectorAll<HTMLAnchorElement>("a.askj-tab")) a.click();
    expect(went).toEqual(["/inplay", "/bots"]);
  });
});

describe("the number on the AskJ icon", () => {
  const at = (m: number) => `2026-12-28T15:${m}:00Z`;
  const count = () => document.querySelector<HTMLElement>(".rail .bot-n")!;
  async function rail() {
    vi.stubGlobal("fetch", f.fetch);
    const { pageRail } = await import("../src/rail");
    const { COUNT_MS } = await import("../src/bots");
    document.body.append(pageRail("/"));
    await settle();
    return COUNT_MS + 100;
  }

  it("counts the signals since the Bots page was last open, asks twice a minute, and none old when new here", async () => {
    f.bots = [holding(), waiting({ id: 10 })];
    f.signals[8] = [signal(at(31))];
    const wait = await rail();
    expect(count().closest("a")!.textContent).toBe("AskJ");
    expect(text(count())).toBe("");
    f.now = at(40);
    f.signals[8] = [signal(at(39)), signal(at(38)), signal(at(31))];
    f.bots[0].last = { at: at(39), words: "" };
    f.signals[10] = [signal(at(37), { did: "told" })];
    f.bots[1].last = { at: at(37), words: "" };
    const before = f.sent.length;
    await vi.advanceTimersByTimeAsync(wait);
    expect(text(count())).toBe("3");
    expect(f.sent.slice(before).map((s) => s.to)).toEqual(["GET /api/bots", "GET /api/bots/8", "GET /api/bots/10"]);
    await vi.advanceTimersByTimeAsync(wait);
    expect(f.sent.length).toBe(before + 4);
  });

  it("the Bots page takes it away, and a rail drawn again keeps it", async () => {
    localStorage.setItem("bots.seen", at(30));
    f.bots = [holding()];
    f.signals[8] = [signal(at(31))];
    await rail();
    expect(text(count())).toBe("1");
    const { pageRail } = await import("../src/rail");
    document.querySelector(".rail")!.replaceWith(pageRail("/bots"));
    expect(text(count())).toBe("1");
    const { botsPage } = await import("../src/pages/bots");
    root = document.createElement("main");
    document.body.append(root);
    botsPage(root);
    await settle();
    expect(text(count())).toBe("");
    expect(localStorage.getItem("bots.seen")).toBe(f.now);
  });

  it("another window that opened the page takes it away here too", async () => {
    localStorage.setItem("bots.seen", at(30));
    f.bots = [holding()];
    f.signals[8] = [signal(at(31))];
    await rail();
    expect(text(count())).toBe("1");
    localStorage.setItem("bots.seen", at(32));
    window.dispatchEvent(new StorageEvent("storage", { key: "bots.seen", newValue: at(32) }));
    await settle();
    expect(text(count())).toBe("");
  });
});
