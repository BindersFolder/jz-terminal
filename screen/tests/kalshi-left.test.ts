import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
vi.mock("../src/phone/welcome", () => ({ welcome: () => {} }));
vi.mock("../src/phone/scan", () => ({ scanView: () => () => {} }));

import { askCancel, kalshiCancelAsk } from "../src/brokercancel";
import { LATE_MS, STALE_MS } from "../src/kalshisent";
import { LEAVE, SIGNED_IN } from "../src/orderreq";
import { clear } from "../src/ui";
import { setBusFactory } from "../src/windows";
import { isPick, pickOf } from "./kpick";

// A tap on the Kalshi page whose answer comes once the page is left, whatever it was and wherever they went.

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

const T = "KXFED-26DEC-T4.00";
const HEAD = "Kalshi DEMO · ";
const NOT_KNOWN = "It is not known whether it went through. Check on Kalshi itself before you try again; nothing is sent again by itself.";
const STOP_NOT_KNOWN = "It is not known whether it was done. Look at Stops on the Kalshi page before you try again.";
const ON_WAY = "On its way, no answer yet. The answer is shown when it comes.";

const DEMO = {
  set: true,
  site: "demo",
  balance: "$1,000.00",
  positions: [{ ticker: T, name: "Fed above 4%", side: "YES", count: 10, avg_cents: 45, now_cents: 50, pl_cents: 50, exposure_cents: 450 }],
  orders: [{ order_id: "o1", ticker: T, words: "BUY NO 2 @ 40¢", left: 2 }],
  cash_by_index: [{ index: 0, cash: "$900.00", cents: 90000 }, { index: 3, cash: "$100.00", cents: 10000 }],
  limits: { per_order_cents: 1000, total_cents: 5000, daily_loss_cents: 2000 },
  mine: [],
  stops: [{ id: 7, ticker: T, side: "yes", count: 2, stop_cents: 30, how: "at market", status: "armed", detail: "" }],
  read_at: "2026-11-29T14:00:00Z",
};
let view: any = DEMO;
/** The site the program says is in use, when it is not the page's; and the page's read turned away. */
let inUse: string | undefined;
let busy = false;
let signedIn = true;
let loggedOut: (() => void) | null = null;
const MARKET = { ticker: T, name: "Fed above 4%", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-29T14:00:00Z" };
const BUSY = "Kalshi is still busy with Close (started 20 seconds ago); nothing else is sent until it ends. Try again in a moment.";
const SELL = `SELL 10 YES ${T} now at 48¢ or better`;

interface Held {
  path: string;
  body: any;
  answer: (b: unknown, status?: number) => void;
  /** An answer that is not the program's own. */
  page: (status: number) => void;
  fail: () => void;
}
let held: Held[] = [];
let calls: string[] = [];
const say = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });

/** What a first tap asks: nothing is sent by it. */
const ASKED: Record<string, unknown> = {
  "/api/kalshi/close": { ok: true, confirm: SELL, worst_cents: 48 },
  "/api/kalshi/cancel-all": { ok: true, plan: ["cancel"], site: "demo", account: "D1", hold: [] },
  "/api/kalshi/sell-everything": { ok: true, plan: [SELL], site: "demo", account: "D1", hold: [] },
  "/api/kalshi/move": { ok: true, confirm: "Move $5.00?" },
  "/api/kalshi/stops/disarm": { confirm: "Disarm 1 Live stop?", ids: [7], stops: ["KXFED YES 2 at 30¢"] },
};

const settle = async () => {
  for (let i = 0; i < 12; i++) await vi.advanceTimersByTimeAsync(0);
};
const app = () => document.getElementById("app")!;
const button = (words: string, within: ParentNode = app()) => [...within.querySelectorAll("button")].find((b) => b.textContent!.trim().startsWith(words)) as HTMLButtonElement;
const box = (label: string) => app().querySelector(`[aria-label="${label}"]`) as HTMLInputElement;
async function goTo(path: string) {
  history.pushState(null, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await settle();
}
/** The order notes: each one's name, then its lines with their colour. */
const notes = () => [...document.querySelectorAll(".order-notices .order-notice")].map((n) => [n.querySelector("p.small")!.textContent, ...[...n.querySelectorAll(".note")].map((p) => `${p.className.replace("note ", "")}: ${p.textContent}`)]);
const dismiss = () => {
  for (const x of document.querySelectorAll<HTMLButtonElement>('.order-notice [aria-label="Dismiss"]')) x.click();
};
const reads = () => calls.filter((c) => c === "GET /api/kalshi").length;
const kept = () => JSON.parse(localStorage.getItem("kalshi.sent") ?? "[]");

const LAYOUTS: Record<string, { open: () => Promise<void>; away: string }> = {
  "full layout": { open: () => goTo("/kalshi"), away: "/market" },
  "pop-out window": { open: () => goTo("/kalshi?w=1"), away: "/fills?w=1" },
  phone: { open: async () => (await goTo("/phone/more"), await goTo("/kalshi")), away: "/phone/more" },
};

interface Case {
  /** Every tap up to the one that posts. */
  tap: () => Promise<void>;
  path: string;
  name: string;
  done: [body: unknown, says: string[]];
  check?: string;
  /** What marks it on the page come back to. */
  mark?: () => Element | null | undefined;
}
const click = async (words: string, within?: ParentNode) => {
  button(words, within).click();
  await settle();
};
const row = (words: string) => [...app().querySelectorAll("tr, p")].find((x) => x.textContent!.includes(words) && button("C", x));
const sentOne = (words: string, over: any = {}) => ({ ok: true, sent: { ok: true, status: "resting", asked: 1, filled: 0, unfilled: 0, words, ...over }, not_seen: [] });
const sentAll = (words: string) => ({ ok: true, sent: [{ ok: true, status: "executed", asked: 10, filled: 10, unfilled: 0, words }], not_seen: [] });

const CASES: Record<string, Case> = {
  Send: {
    tap: async () => {
      const q = box("Find a market by words or ticker");
      q.value = "fed";
      q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
      await settle();
      await click("Fed above 4%", app().querySelector(".k-find, .k-finder, #page") ?? app());
      box("Count").value = "1";
      box("Limit ¢").value = "50";
      await click("Send (demo)");
    },
    path: "/api/kalshi/send",
    name: `Send BUY 1 YES ${T} at 50¢`,
    done: [{ ...sentOne("BUY 1 YES at 50¢: resting"), instrument: "Fed above 4%" }, ["good: Fed above 4% · BUY 1 YES at 50¢: resting"]],
  },
  Close: {
    tap: async () => {
      await click("Close", app().querySelector(`tr[data-ticker="${T}"]`)!);
      await click("Confirm:");
    },
    path: "/api/kalshi/close",
    name: `Close: ${SELL}`,
    done: [sentAll(`${SELL}: 10 filled`), [`good: Done: ${SELL}: 10 filled`]],
    mark: () => app().querySelector(`tr[data-ticker="${T}"] .note`),
  },
  Cancel: {
    tap: () => click("Cancel", row("BUY NO 2 @ 40¢")!),
    path: "/api/kalshi/cancel",
    name: `Cancel ${T} BUY NO 2 @ 40¢`,
    done: [sentOne("BUY NO 2 @ 40¢: cancelled", { status: "canceled" }), ["good: BUY NO 2 @ 40¢: cancelled"]],
    mark: () => row("BUY NO 2 @ 40¢")?.querySelector(".note"),
  },
  "Cancel all": {
    tap: async () => (await click("Cancel all"), await click("Confirm")),
    path: "/api/kalshi/cancel-all",
    name: "Cancel all",
    done: [sentAll("BUY NO 2 @ 40¢: cancelled"), ["good: Done: BUY NO 2 @ 40¢: cancelled"]],
  },
  "Sell everything": {
    tap: async () => {
      box("Slippage ¢ for Sell everything").value = "2";
      await click("Sell everything");
      await click("Confirm");
    },
    path: "/api/kalshi/sell-everything",
    name: "Sell everything",
    done: [sentAll(`${SELL}: 10 filled`), [`good: Done: ${SELL}: 10 filled`]],
  },
  "Move cash": {
    tap: async () => {
      if (!box("Amount $").closest("[hidden]")) throw new Error("Exchanges is folded when the page opens");
      await click("Exchanges");
      box("Amount $").value = "5";
      await click("Move cash");
      await click("Confirm");
    },
    path: "/api/kalshi/move",
    name: "Move $5.00 from exchange 0 to 3",
    done: [sentOne("Move $5.00: moved", { status: "done" }), ["good: Move $5.00: moved"]],
  },
  "a stop's Cancel": {
    tap: () => click("Cancel", row("at 30¢, at market")!),
    path: "/api/kalshi/stops/7/cancel",
    name: `Cancel the stop on ${T} YES 2 at 30¢`,
    done: [{ ok: true }, [`good: Stop taken away: ${T} YES 2 at 30¢`]],
    check: STOP_NOT_KNOWN,
    mark: () => row("at 30¢, at market")?.querySelector(".note"),
  },
  "Disarm all": {
    tap: async () => {
      view = { ...DEMO, site: "live", live_on: false, live_armed_off: ["KXFED YES 2 at 30¢"] };
      await click("Refresh");
      await click("Disarm all");
      await click("Disarm", [...app().querySelectorAll("p")].find((p) => p.textContent!.includes("Disarm 1 Live stop?"))!);
    },
    path: "/api/kalshi/stops/disarm",
    name: "Disarm all",
    done: [{ taken: ["KXFED YES 2 at 30¢"], left: [] }, ["good: Taken away: KXFED YES 2 at 30¢"]],
    check: STOP_NOT_KNOWN,
  },
};
const headOf = (what: string) => `${what === "Disarm all" ? "Kalshi LIVE · " : HEAD}${CASES[what].name}:`;
const EACH = Object.keys(CASES);

/** Tapped on the Kalshi page, posted once and not answered. */
async function tapped(what: string, layout = "full layout") {
  await LAYOUTS[layout].open();
  await CASES[what].tap();
  expect(held.map((x) => x.path)).toEqual([CASES[what].path]);
}
async function left(what: string, layout = "full layout") {
  await tapped(what, layout);
  await goTo(LAYOUTS[layout].away);
  expect(notes()).toEqual([[headOf(what), `warn: ${ON_WAY}`]]);
}
const postedOnce = () => expect(held).toHaveLength(1);

beforeAll(async () => {
  localStorage.clear();
  sessionStorage.clear();
  document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push(`${method} ${path}`);
    if (method === "POST" && path.startsWith("/api/kalshi/")) {
      if (path in ASKED && !body.confirm) return say(ASKED[path]);
      return new Promise<Response>((yes, no) => held.push({ path, body, answer: (b, status) => yes(say(b, status)), page: (status) => yes(new Response("<html>", { status })), fail: () => no(new TypeError("Load failed")) }));
    }
    if (isPick(path)) return say(await pickOf({ "/api/kalshi/market": MARKET, "/api/kalshi/history": { candles: [] }, "/api/kalshi/book": {} }, path));
    if (path === "/api/session") return say({ logged_in: signedIn, mode: "paper" });
    if (path === "/api/logout") return new Promise<Response>((yes) => (loggedOut = () => ((signedIn = false), yes(say({ ok: true })))));
    if (path === "/api/kalshi") return busy ? say({ error: BUSY }, 503) : say(view);
    if (path.startsWith("/api/kalshi/prices")) return say({ quotes: {}, index: {}, site_in_use: inUse });
    if (path.startsWith("/api/kalshi/search")) return say({ markets: [{ ticker: T, name: "Fed above 4%", yes_bid: 61, yes_ask: 63 }] });
    return say({ error: "no such endpoint" }, 404);
  });
  history.replaceState(null, "", "/market");
  await import("../src/main");
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
});
afterAll(() => vi.unstubAllGlobals());

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
  view = DEMO;
  inUse = undefined;
  busy = false;
  signedIn = true;
  held = [];
  calls = [];
  sessionStorage.removeItem("phone.mode");
});
afterEach(async () => {
  for (const x of held) x.answer({ refused: "over" });
  await settle();
  signedIn = true;
  await goTo("/market");
  dismiss();
  document.querySelector(".qs-banner-host")?.remove();
  localStorage.removeItem("kalshi.sent");
  vi.useRealTimers();
});

describe.each(Object.keys(LAYOUTS))("%s: the Kalshi page is left before the answer comes", (layout) => {
  it.each(EACH)("%s: the note above the next page says it is on its way, then its answer", async (what) => {
    await left(what, layout);
    held[0].answer(CASES[what].done[0]);
    await settle();
    expect(notes()).toEqual([[headOf(what), ...CASES[what].done[1]]]);
    expect(kept()).toEqual([]);
    postedOnce();
  });
});

describe("the page is left before the answer comes", () => {
  it.each(EACH)("%s: a refusal is said as one", async (what) => {
    await left(what);
    held[0].answer({ ok: false, refused: "over your limit" });
    await settle();
    expect(notes()).toEqual([[headOf(what), "bad: over your limit"]]);
    postedOnce();
  });

  it.each(EACH)("%s: turned away while Kalshi is busy, nothing was sent, and it is not called unknown", async (what) => {
    await left(what);
    held[0].answer({ error: "Kalshi is still busy with Send (started 12 seconds ago); nothing else is sent until it ends. Try again in a moment." }, 503);
    await settle();
    expect(notes()).toEqual([[headOf(what), "bad: Kalshi is still busy with Send (started 12 seconds ago); nothing else is sent until it ends. Try again in a moment."]]);
  });

  it.each(EACH)("%s: a lost, broken or empty answer is not known: never sent, never failed", async (what) => {
    const check = CASES[what].check ?? NOT_KNOWN;
    const ends: [(x: Held) => void, string][] = [
      [(x) => x.fail(), "The answer was lost."],
      [(x) => x.answer({}), "The answer was lost."],
      [(x) => x.answer({ error: "Kalshi did not finish it in time" }, 504), "Kalshi did not finish it in time."],
    ];
    for (const [end, why] of ends) {
      held = [];
      await left(what);
      end(held[0]);
      await settle();
      expect(notes()).toEqual([[headOf(what), `warn: ${why} ${check}`]]);
      postedOnce();
      dismiss();
      expect(kept()).toEqual([]);
      view = DEMO;
    }
  });

  it.each(EACH)("%s: no answer at all is said after a while, and one that still comes takes its place", async (what) => {
    await left(what);
    await vi.advanceTimersByTimeAsync(LATE_MS);
    await settle();
    expect(notes()).toEqual([[headOf(what), `warn: No answer for 30 seconds. ${CASES[what].check ?? NOT_KNOWN} If the answer still comes, it is shown.`]]);
    await vi.advanceTimersByTimeAsync(10 * LATE_MS);
    expect(notes()).toHaveLength(1);
    postedOnce();
    held[0].answer(CASES[what].done[0]);
    await settle();
    expect(notes()).toEqual([[headOf(what), ...CASES[what].done[1]]]);
    postedOnce();
  });

  it.each(EACH)("%s: come back to, the page says it is on its way, and is read again when the answer comes", async (what) => {
    await left(what);
    const { open } = LAYOUTS["full layout"];
    await open();
    const mark = CASES[what].mark;
    const says = () => (mark ? (mark()?.textContent ?? "") : app().textContent!);
    const way = mark ? "On its way, no answer yet" : `On its way, no answer yet: ${CASES[what].name}`;
    expect(says()).toContain(way);
    const before = reads();
    held[0].answer(CASES[what].done[0]);
    await settle();
    expect(reads()).toBe(before + 1);
    expect(says()).not.toContain("On its way");
    expect(notes()).toEqual([[headOf(what), ...CASES[what].done[1]]]);
    postedOnce();
  });

  it.each([
    ["Send", { ok: false, sent: { ok: false, status: "unknown", asked: 1, filled: 0, unfilled: 0, words: "BUY 1 YES: no clear answer; read back: not seen yet" }, not_seen: [] }, `warn: BUY 1 YES: no clear answer; read back: not seen yet. ${NOT_KNOWN}`],
    ["Cancel", { ok: false, sent: { ok: false, status: "unknown", words: "not cancelled as far as Kalshi shows" }, not_seen: [] }, `warn: not cancelled as far as Kalshi shows. ${NOT_KNOWN}`],
    ["Close", { ok: false, sent: [{ ok: false, status: "unknown", asked: 10, filled: 0, unfilled: 10, words: "SELL 10 YES: no clear answer" }], not_seen: [] }, `warn: Not known: SELL 10 YES: no clear answer. ${NOT_KNOWN}`],
  ])("%s: Kalshi's own answer not clear is not called failed", async (what, body, says) => {
    await left(what);
    held[0].answer(body);
    await settle();
    expect(notes()).toEqual([[headOf(what), says]]);
  });

  it("an order found resting by the read back after a lost answer is said as sent", async () => {
    await left("Send");
    held[0].answer({ ...sentOne("BUY 1 YES at 50¢: no clear answer; read back: resting", { ok: false }), ok: false });
    await settle();
    expect(notes()[0][1]).toBe("good: BUY 1 YES at 50¢: no clear answer; read back: resting");
  });

  it("Cancel tapped again on the page come back to waits with the first: one is sent", async () => {
    await left("Cancel");
    await goTo("/kalshi");
    await CASES.Cancel.tap();
    postedOnce();
    held[0].answer(CASES.Cancel.done[0]);
    await settle();
    expect(app().textContent).toContain("BUY NO 2 @ 40¢: cancelled");
    postedOnce();
  });

  it("a browser that keeps nothing still shows an answer not known until it is closed", async () => {
    const full = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("full");
    });
    await left("Send");
    held[0].fail();
    await settle();
    document.body.click();
    expect(notes()).toEqual([[headOf("Send"), `warn: The answer was lost. ${NOT_KNOWN}`]]);
    full.mockRestore();
  });

  it.each(["Send", "Close"])("%s: left, come back to and left again, it keeps one note and is posted once", async (what) => {
    await left(what);
    await goTo("/kalshi");
    await goTo("/market");
    expect(notes()).toEqual([[headOf(what), `warn: ${ON_WAY}`]]);
    held[0].answer(CASES[what].done[0]);
    await settle();
    expect(notes()).toEqual([[headOf(what), ...CASES[what].done[1]]]);
    await goTo("/kalshi");
    expect(app().textContent).not.toContain("On its way");
    postedOnce();
  });

  it.each(EACH)("%s: an answer that is not the program's own is not a refusal", async (what) => {
    await left(what);
    held[0].page(408);
    await settle();
    expect(notes()).toEqual([[headOf(what), `warn: The answer was lost. ${CASES[what].check ?? NOT_KNOWN}`]]);
  });

  it("come back to while the program is busy with it, the page says so, and is read once it is answered", async () => {
    await left("Close");
    busy = true;
    await goTo("/kalshi");
    expect(app().textContent).toContain(`Not read: ${BUSY}`);
    expect(notes()).toEqual([[headOf("Close"), `warn: ${ON_WAY}`]]);
    busy = false;
    held[0].answer(CASES.Close.done[0]);
    await settle();
    expect(app().textContent).not.toContain("Not read");
    expect(row("BUY NO 2 @ 40¢")).toBeTruthy();
    expect(notes()).toEqual([[headOf("Close"), ...CASES.Close.done[1]]]);
  });

  it("Disarm all is on its way on a page that shows Demo too, named as Live", async () => {
    await goTo("/kalshi");
    view = { ...DEMO, live_armed_off: ["KXFED YES 2 at 30¢"] };
    await click("Refresh");
    await click("Disarm all");
    await click("Disarm", [...app().querySelectorAll("p")].find((p) => p.textContent!.includes("Disarm 1 Live stop?"))!);
    await goTo("/market");
    await goTo("/kalshi");
    expect(app().textContent).toContain("On its way, no answer yet: Kalshi LIVE · Disarm all");
    held[0].answer(CASES["Disarm all"].done[0]);
    await settle();
    expect(app().textContent).not.toContain("On its way");
    postedOnce();
  });

  it("two on their way keep a note each, with its own answer", async () => {
    await tapped("Close");
    await CASES.Cancel.tap();
    await goTo("/market");
    held[1].answer(CASES.Cancel.done[0]);
    held[0].fail();
    await settle();
    expect(notes()).toEqual(
      expect.arrayContaining([
        [headOf("Cancel"), ...CASES.Cancel.done[1]],
        [headOf("Close"), `warn: The answer was lost. ${NOT_KNOWN}`],
      ]),
    );
    expect(notes()).toHaveLength(2);
  });
});

describe("the page still open", () => {
  it.each(EACH)("%s: the answer is said on it, and in no note", async (what) => {
    await tapped(what);
    held[0].answer(CASES[what].done[0]);
    await settle();
    expect(app().textContent).toContain(CASES[what].done[1][0].slice("good: ".length));
    expect(notes()).toEqual([]);
    postedOnce();
  });

  it("no answer: it is said there and above, and Send may be tapped again; nothing goes by itself", async () => {
    await tapped("Send");
    expect(button("Send (demo)").disabled).toBe(true);
    await vi.advanceTimersByTimeAsync(LATE_MS);
    await settle();
    expect(app().textContent).toContain(`No answer for 30 seconds. ${NOT_KNOWN}`);
    expect(notes()).toHaveLength(1);
    expect(button("Send (demo)").disabled).toBe(false);
    postedOnce();
    held[0].answer(CASES.Send.done[0]);
    await settle();
    expect(app().textContent).not.toContain("No answer for");
    expect(notes()).toEqual([]);
  });

  it.each(["Close", "Cancel", "Cancel all"])("%s: Refresh while it is on its way keeps saying so, until its answer, a refusal too", async (what) => {
    await tapped(what);
    await click("Refresh");
    const says = () => (CASES[what].mark ? (CASES[what].mark!()?.textContent ?? "") : app().textContent!);
    expect(says()).toContain("On its way, no answer yet");
    held[0].answer({ error: "Kalshi is still busy with Send" }, 503);
    await settle();
    expect(says()).not.toContain("On its way");
    expect(app().textContent).toContain("Kalshi is still busy with Send");
  });

  it.each([
    ["Move cash", "Exchanges"],
    ["Close", "PERPS"],
    ["Send", "PERPS"],
  ])("%s: its place put away by %s before the answer, it is said above", async (what, away) => {
    await tapped(what);
    await click(away);
    expect(notes()).toEqual([]);
    held[0].answer(CASES[what].done[0]);
    await settle();
    expect(notes()).toEqual([[headOf(what), ...CASES[what].done[1]]]);
    await click(away === "PERPS" ? "PREDICTIONS" : away);
  });

  it.each([
    ["turned away may be tapped again", { error: "Kalshi is still busy with Send" }, 503, false],
    ["taken may not", CASES.Cancel.done[0], 200, true],
  ])("a Cancel %s", async (_, body, status, off) => {
    await tapped("Cancel");
    const cancel = button("Cancel", row("BUY NO 2 @ 40¢")!);
    expect(cancel.disabled).toBe(true);
    held[0].answer(body, status);
    await settle();
    expect(cancel.disabled).toBe(off);
  });
});

describe("two on their way on the page still open", () => {
  it.each([
    ["a refusal", (x: Held) => x.answer({ ok: false, refused: "not closed: over" }), "bad: not closed: over"],
    ["its answer", (x: Held) => x.answer(CASES.Close.done[0]), CASES.Close.done[1][0]],
  ])("the first's line, %s, is not lost to the second's", async (_, end, says) => {
    await tapped("Close");
    await CASES.Cancel.tap();
    end(held[0]);
    await settle();
    held[1].answer(CASES.Cancel.done[0]);
    await settle();
    expect(app().textContent).toContain("BUY NO 2 @ 40¢: cancelled");
    expect(notes()).toEqual([[headOf("Close"), says]]);
    expect(held).toHaveLength(2);
  });
});

describe("one tapped while an earlier one has had no answer for a while", () => {
  it("its refusal is not lost to the earlier one's answer", async () => {
    await tapped("Close");
    await vi.advanceTimersByTimeAsync(LATE_MS);
    await settle();
    await CASES.Cancel.tap();
    held[1].answer({ error: BUSY }, 503);
    await settle();
    held[0].answer(CASES.Close.done[0]);
    await settle();
    expect(app().textContent).toContain(CASES.Close.done[1][0].slice("good: ".length));
    expect(notes()).toEqual([[headOf("Cancel"), `bad: ${BUSY}`]]);
    expect(held).toHaveLength(2);
  });
});

describe("the site in use changes before the answer comes", () => {
  it("the answer on a page that shows Live now names Demo", async () => {
    await tapped("Cancel all");
    view = { ...DEMO, site: "live" };
    inUse = "live";
    await vi.advanceTimersByTimeAsync(2000);
    await settle();
    expect(app().textContent).toContain("The site in use is now Live.");
    expect(app().textContent).toContain("On its way, no answer yet: Kalshi DEMO · Cancel all");
    held[0].answer(CASES["Cancel all"].done[0]);
    await settle();
    expect(app().textContent).toContain("Kalshi DEMO · Cancel all: Done: BUY NO 2 @ 40¢: cancelled");
    postedOnce();
  });
});

describe("signed out before the answer comes", () => {
  const signIn = async () => {
    signedIn = true;
    await goTo("/market");
  };

  it.each(EACH)("%s: answered while the page still shows, it is said at the next sign-in", async (what) => {
    await tapped(what);
    await click("Log out");
    held[0].answer(CASES[what].done[0]);
    await settle();
    loggedOut!();
    await settle();
    expect(document.getElementById("page")).toBeNull();
    expect(notes()).toEqual([]);
    await signIn();
    expect(notes()).toEqual([[headOf(what), ...CASES[what].done[1]]]);
    expect(kept()).toEqual([]);
    postedOnce();
  });

  it.each(["Send", "Close"])("%s: answered at the sign-in page, it is said at the next sign-in, and kept until then for a window loaded again", async (what) => {
    await tapped(what);
    await click("Log out");
    loggedOut!();
    await settle();
    held[0].answer(CASES[what].done[0]);
    await settle();
    expect(notes()).toEqual([]);
    expect(kept()).toMatchObject([{ left: true }]);
    await signIn();
    expect(notes()).toEqual([[headOf(what), ...CASES[what].done[1]]]);
    expect(kept()).toEqual([]);
    postedOnce();
  });

  it.each(EACH)("%s: turned away because the sign-in ran out, it is said at the next one", async (what) => {
    await tapped(what);
    signedIn = false;
    held[0].answer({ error: "log in first" }, 401);
    await settle();
    expect(document.getElementById("page")).toBeNull();
    await signIn();
    expect(notes()).toEqual([[headOf(what), "bad: log in first"]]);
    postedOnce();
  });
});

describe("the window is closed or loaded again before the answer comes", () => {
  /** What the program loaded last listens to, taken off when it is loaded again. */
  const heard: (() => void)[] = [];
  /** The program loaded anew, as the next page or another window has it. */
  const fresh = async () => {
    for (const off of heard.splice(0)) off();
    vi.resetModules();
    const spies = [window, document].map((on: any) => {
      const add = on.addEventListener.bind(on);
      return vi.spyOn(on, "addEventListener").mockImplementation((...a: any[]) => {
        heard.push(() => on.removeEventListener(...a));
        add(...a);
      });
    });
    await import("../src/kalshisent");
    for (const x of spies) x.mockRestore();
    window.dispatchEvent(new Event(SIGNED_IN));
    await settle();
  };
  afterEach(() => {
    for (const off of heard.splice(0)) off();
  });
  const storage = () => window.dispatchEvent(Object.assign(new Event("storage"), { key: "kalshi.sent" }));

  it.each(EACH)("%s: the next one says it is not known, until it is closed", async (what) => {
    await tapped(what);
    window.dispatchEvent(new Event("pagehide"));
    await fresh();
    expect(notes()).toHaveLength(1);
    expect(notes()[0][0]).toContain(headOf(what).slice(0, -1));
    expect(notes()[0][1]).toBe(`warn: No clear answer reached this screen. ${CASES[what].check ?? NOT_KNOWN}`);
    dismiss();
    expect(kept()).toEqual([]);
    await fresh();
    expect(notes()).toEqual([]);
    postedOnce();
  });

  it("the note goes when the answer reached another window after all", async () => {
    await tapped("Close");
    window.dispatchEvent(new Event("pagehide"));
    await fresh();
    expect(notes()).toHaveLength(1);
    held[0].answer(CASES.Close.done[0]);
    await settle();
    storage();
    expect(notes()).toEqual([]);
  });

  it("an answer not known is still said after a reload", async () => {
    await left("Send");
    held[0].fail();
    await settle();
    expect(kept()).toHaveLength(1);
    await fresh();
    expect(notes().some((n) => n[1] === `warn: No clear answer reached this screen. ${NOT_KNOWN}`)).toBe(true);
  });

  it("one whose window went without a word is said once it is old, not while another window may be waiting for it", async () => {
    localStorage.setItem("kalshi.sent", JSON.stringify([{ id: "x", head: "Kalshi LIVE · Send BUY 1 YES KXA at 50¢", at: Date.now(), check: NOT_KNOWN, left: false }]));
    window.dispatchEvent(new Event(SIGNED_IN));
    await settle();
    expect(notes()).toEqual([]);
    await vi.advanceTimersByTimeAsync(STALE_MS);
    expect(notes()).toHaveLength(1);
    expect(notes()[0][0]).toContain("Kalshi LIVE · Send BUY 1 YES KXA at 50¢");
  });
});

describe("a cancel asked for in the command bar", () => {
  const ask = () => kalshiCancelAsk({ order_id: "o1", ticker: T, words: "BUY NO 2 @ 40¢" }, "demo");
  const banner = () => document.querySelector(".qs-banner-host")?.textContent ?? "";
  const yes = async () => {
    const host = document.createElement("div");
    document.body.append(host);
    askCancel(host, ask(), () => {});
    await click("Yes, cancel", host);
    postedOnce();
    return host;
  };

  it.each([
    ["its answer", (x: Held) => x.answer(sentOne("BUY NO 2 @ 40¢: cancelled", { status: "canceled" })), "BUY NO 2 @ 40¢: cancelled", []],
    ["a lost answer, with where to look", (x: Held) => x.fail(), `The answer was lost. ${NOT_KNOWN}`, [[headOf("Cancel"), `warn: The answer was lost. ${NOT_KNOWN}`]]],
  ])("its line emptied by a change of page, %s is still said", async (_, end, says, above) => {
    const host = await yes();
    window.dispatchEvent(new Event(LEAVE));
    clear(host);
    expect(notes()).toEqual([[`${HEAD}Cancel ${T} BUY NO 2 @ 40¢:`, `warn: ${ON_WAY}`]]);
    end(held[0]);
    await settle();
    expect(notes()).toEqual(above);
    expect(banner()).toContain(says);
    expect(banner()).not.toContain("Schwab");
    host.remove();
  });

  it("an answer lost to a window loaded again is not known on the next page, until it is closed", async () => {
    const host = await yes();
    window.dispatchEvent(new Event("pagehide"));
    held[0].fail();
    await settle();
    expect(kept()).toMatchObject([{ left: true, check: NOT_KNOWN }]);
    dismiss();
    expect(kept()).toEqual([]);
    host.remove();
  });

  it("asked for on the Kalshi page too, one is sent and each place keeps its answer", async () => {
    await tapped("Cancel");
    const host = await yes();
    held[0].answer(CASES.Cancel.done[0]);
    await settle();
    expect(app().textContent).toContain("BUY NO 2 @ 40¢: cancelled");
    expect(host.textContent).toContain("BUY NO 2 @ 40¢: cancelled");
    host.remove();
  });
});
