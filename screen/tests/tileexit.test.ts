import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** The chart's own part, to its signature: what the tile hands it, and how it hears back. */
const lines: any[] = [];
vi.mock("../src/exitlines", async (real) => ({
  ...(await real<typeof import("../src/exitlines")>()),
  attachExitLines: (o: any) => {
    const l = { o, painted: 0, stopped: false };
    lines.push(l);
    return { paint: () => void l.painted++, stop: () => void (l.stopped = true) };
  },
}));
vi.mock("../src/chart", async () => {
  const api = await import("../src/api");
  return {
    sharedRead: (url: string) => api.get(url),
    schwabStatus: async () => ({ signed_in: true, offers: [], ext: true, offers_src: "", safe: true, phase: "regular" }),
    webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
    chartView: () => ({ el: document.createElement("div"), menus: document.createElement("div"), show: async () => {}, dispose: () => {}, setMarks: () => {}, onMarkDrag: () => {}, onMarkDragEdge: () => {} }),
  };
});
vi.mock("../src/phone/welcome", () => ({ welcome: () => {} }));

import { daytradePage, KEPT } from "../src/daytrade/page";
import { emptyTile, PRICE_GONE } from "../src/daytrade/tile";
import { phoneShell } from "../src/phone/shell";
import { BROWSER_ONLY, EXITS_OFF_LINE } from "../src/exitrow";
import { EXIT_UNSAID, LEAVE } from "../src/orderreq";
import { listAddon } from "../src/nav";
import { setBusFactory } from "../src/windows";
import type { ExitPlan, SentRow } from "../src/exitapi";
import { fillFor } from "./fill";

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

const PLAN: ExitPlan = { stop: { kind: "pct", value: "2" }, target: { kind: "pct", value: "4" }, sale: "market", no_lower: null, floor_pct: 10 };
const SAID = { on: true, stop_about: "9.80", target_about: "10.40", floor: "8.82", joins: null, words: ["Stop 9.80: about $20.00 lost.", "Target 10.40: about $40.00 made."] };
const row = (x: Partial<SentRow> = {}): SentRow => ({
  id: 7, mode: "paper", symbol: "ABCD", status: "on", version: 3, qty: "100", entry: "10.00", stop: { kind: "pct", value: "2", price: "9.80" }, target: null,
  sale: "market", no_lower: null, floor: "8.82", watch: "yes", watch_words: "Watched by your server", checked_at: null, bid: "9.95", src: null, selling: null, words: "On.", since: "2026-01-02T15:00:00Z", ...x,
});
/** The same for Webull, whose rows say their account. */
const wrow = (x: Partial<SentRow> = {}) => row({ account: "W1", ...x });
const HELD = [{ symbol: "ABCD", qty: "100", free: "100", avg_cost: "10", current_price: "10", src: "p" }];

let calls: { method: string; path: string; body: any }[] = [];
let answers: Record<string, (b: any, q: URLSearchParams) => any> = {};
const settle = async () => {
  for (let i = 0; i < 25; i++) await new Promise((r) => setTimeout(r, 0));
};
const view = (mode: "paper" | "live", x: any = {}) => ({ on: true, mode, positions: [], positions_fresh: true, orders: [], account: { masked: "PA…12", key: mode === "live" ? "KL" : "KP", scope: "S", buying_power: 50000 }, exits: [], ...(mode === "live" ? { exits_live_on: true } : {}), ...x });

const WACCTS = [{ account_id: "W1", account_type: "CASH", label: "CASH · ****1111" }, { account_id: "W2", account_type: "CASH", label: "CASH · ****2222" }];
const wview = (mode: "paper" | "live", x: any = {}) => ({ on: true, live: mode === "live", picker: true, accounts: WACCTS, account: { ...WACCTS[0], buying_power: 100000 }, positions: [], positions_fresh: true, orders: [], ...(mode === "live" ? { exits_live_on: true } : {}), ...x });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  localStorage.clear();
  sessionStorage.clear();
  lines.length = 0;
  calls = [];
  answers = {
    "GET /api/daytrade": () => ({ on: true }),
    "GET /api/schwab/quote": () => ({ last: 10, bid: 9.99, ask: 10, net_pct: 5, high: 11, low: 9, src: "Schwab's quotes" }),
    "GET /api/setup/ticket-guards": () => ({ stop_required: false, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.50" }),
    "GET /api/setup/exit-preset": () => ({ plan: PLAN, saved_at: null }),
    "GET /api/alpaca/trading": () => ({ on: true }),
    "GET /api/alpaca/live/trading": () => ({ on: true }),
    "GET /api/webull/trading": () => ({ on: true }),
    "GET /api/alpaca/ticket": () => view("paper"),
    "GET /api/alpaca/live/ticket": () => view("live"),
    "GET /api/webull/ticket": () => wview("paper"),
    "POST /api/alpaca/preview": (b) => ({ ref: "r1", facts: [], ...(b.exit ? { exit: SAID } : {}) }),
    "POST /api/alpaca/live/preview": (b) => ({ ref: "L1", facts: [], ...(b.exit ? { exit: SAID } : {}) }),
    "GET /api/webull/live/trading": () => ({ on: true }),
    "GET /api/webull/live/ticket": () => wview("live"),
    "POST /api/webull/preview": (b) => ({ ref: "W1", ...(b.exit ? { exit: SAID } : {}) }),
    "POST /api/webull/live/preview": (b) => ({ ref: "WL", ...(b.exit ? { exit: SAID } : {}) }),
    "POST /api/alpaca/end": () => ({ ok: true }),
    "POST /api/alpaca/live/end": () => ({ ok: true }),
    "POST /api/webull/end": () => ({ ok: true }),
    "POST /api/webull/live/end": () => ({ ok: true }),
  };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const bare = path.split("?")[0];
    const f = answers[`${method} ${bare}`];
    if (!f) return new Response(JSON.stringify(bare.endsWith("/trading") ? { on: false } : { error: "no such endpoint" }), { status: bare.endsWith("/trading") ? 200 : 404 });
    const a = await f(body, new URLSearchParams(path.split("?")[1]));
    return new Response(JSON.stringify(a?.error ? a : fillFor(method, path, a, body)), { status: a?.error ? 400 : 200 });
  });
});
afterEach(() => {
  window.dispatchEvent(new CustomEvent(LEAVE));
  document.body.replaceChildren();
  vi.advanceTimersByTime(2000);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  listAddon("/daytrade", false);
});

const AT: Record<string, string> = { "alpaca-paper": "KP", "alpaca-live": "KL", "webull-paper": "W1", "webull-live": "W1" };
async function tile(bucket: string, x: any = {}) {
  localStorage.setItem(KEPT, JSON.stringify({ layout: 1, tiles: [{ ...emptyTile(), symbol: "ABCD", bucket, unit: "shares", type: "limit", size: "100", sizeAt: `${bucket}|${AT[bucket]}`, ...x }] }));
  const root = document.createElement("div");
  document.body.append(root);
  await daytradePage(root);
  await settle();
  return root.querySelector(".dt-tile") as HTMLElement;
}
const btn = (box: ParentNode, words: string) => [...box.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
const posts = (path: string) => calls.filter((c) => c.method === "POST" && c.path === path).map((c) => c.body);
const set = (box: ParentNode, name: string, v: string) => {
  const i = box.querySelector(`[aria-label="${name}"]`) as HTMLInputElement;
  i.value = v;
  i.dispatchEvent(new Event(i.matches("select") ? "change" : "input", { bubbles: true }));
};
const buy = async (t: ParentNode) => {
  (t.querySelector(".dt-buy") as HTMLElement).click();
  await settle();
};
const send = (t: ParentNode) => t.querySelector(".dt-send") as HTMLButtonElement;
/** The browser's own stop, target and trail, with its Arm button. */
const own = (t: ParentNode) => btn(t, "Arm").closest("details") as HTMLDetailsElement;
const rowOf = (t: ParentNode) => t.querySelector(".xr") as HTMLElement;
const off = (t: ParentNode) => t.querySelector(".xr-x") as HTMLButtonElement;
const protect = (t: ParentNode) => t.querySelector(".dt-protect") as HTMLButtonElement;

describe("the tile's stop and target", () => {
  it("on Alpaca paper the row is there, the browser's own is not, and BUY asks for the plan with one stop", async () => {
    const t = await tile("alpaca-paper");
    expect(rowOf(t).textContent).toContain("Stop 2%");
    expect(own(t).hidden).toBe(true);
    await buy(t);
    expect(posts("/api/alpaca/preview")).toEqual([{ symbol: "ABCD", side: "buy", order_type: "limit", qty: "100", limit_price: "10.00", account_key: "KP", exit: PLAN }]);
    expect(send(t).hidden).toBe(false);
    expect(t.querySelector(".dt-out")!.textContent).toContain(SAID.words[0]);
  });

  it("× leaves the body as it was before there was a row", async () => {
    const t = await tile("alpaca-paper");
    off(t).click();
    await buy(t);
    expect(posts("/api/alpaca/preview")).toEqual([{ symbol: "ABCD", side: "buy", order_type: "limit", qty: "100", limit_price: "10.00", stop_price: "9.50", account_key: "KP" }]);
  });

  it("an edit ends the held Preview; SELL asks for no stop", async () => {
    answers["GET /api/alpaca/ticket"] = () => view("paper", { positions: HELD });
    const t = await tile("alpaca-paper");
    await buy(t);
    btn(t, "Edit").click();
    set(t, "Stop value", "3");
    await settle();
    expect(send(t).hidden || send(t).disabled).toBe(true);
    expect(posts("/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    (t.querySelector(".dt-sell") as HTMLElement).click();
    await settle();
    const p = posts("/api/alpaca/preview");
    expect(p[1].side).toBe("sell");
    expect("exit" in p[1]).toBe(false);
  });

  it("a half-typed stop asks for nothing and says why", async () => {
    const t = await tile("alpaca-paper");
    btn(t, "Edit").click();
    set(t, "Stop value", "");
    await buy(t);
    expect(posts("/api/alpaca/preview")).toEqual([]);
    expect(t.querySelector(".dt-out")!.textContent).toBe("Stop: a number, like 2 or 9.80.");
  });

  it("an answer that does not say it took the stop offers no Send", async () => {
    answers["POST /api/alpaca/preview"] = () => ({ ref: "r1", facts: [] });
    const t = await tile("alpaca-paper");
    await buy(t);
    expect(t.textContent).toContain(EXIT_UNSAID);
    expect(send(t).hidden || send(t).disabled).toBe(true);
  });

  it("LIVE with the switch off, or not said, works as today with one line more", async () => {
    for (const off of [{ exits_live_on: false }, { exits_live_on: undefined }]) {
      answers["GET /api/alpaca/live/ticket"] = () => view("live", { ...off, positions: HELD });
      calls = [];
      const t = await tile("alpaca-live");
      expect(own(t).hidden).toBe(false);
      expect(rowOf(t).textContent).toContain(EXITS_OFF_LINE);
      expect(protect(t).hidden).toBe(true);
      await buy(t);
      expect(posts("/api/alpaca/live/preview")).toEqual([{ symbol: "ABCD", side: "buy", order_type: "limit", qty: "100", limit_price: "10.00", stop_price: "9.50", account_key: "KL" }]);
      document.body.replaceChildren();
    }
  });

  it("LIVE with the switch on: the row, Protect, and no browser row", async () => {
    answers["GET /api/alpaca/live/ticket"] = () => view("live", { positions: HELD });
    const t = await tile("alpaca-live");
    expect([own(t).hidden, protect(t).hidden]).toEqual([true, false]);
    await buy(t);
    expect(posts("/api/alpaca/live/preview")[0].exit).toEqual(PLAN);
    expect(lines.at(-1).o.mode).toBe("live");
  });

  it("a coin keeps the browser's own row, labelled, and gets nothing of the server's", async () => {
    for (const [bucket, x] of [["alpaca-paper", { symbol: "BTCUSD" }], ["webull-paper", { symbol: "BTCUSD" }]] as const) {
      const t = await tile(bucket, x);
      expect(own(t).hidden).toBe(false);
      const says = [...own(t).querySelectorAll("span")].find((s) => s.textContent!.includes(BROWSER_ONLY))!;
      expect(says.hidden).toBe(false);
      expect(rowOf(t)?.classList.contains("xr-away") ?? true).toBe(true);
      expect(protect(t).hidden).toBe(true);
      document.body.replaceChildren();
    }
  });

  it("Protect on a held position: Preview, then Turn on; gone once a row covers it", async () => {
    let rows: SentRow[] = [];
    answers["GET /api/alpaca/ticket"] = () => view("paper", { positions: HELD, exits: rows });
    answers["POST /api/alpaca/exits/preview"] = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
    answers["POST /api/alpaca/exits/start"] = () => {
      rows = [row()];
      return { exit: row() };
    };
    const t = await tile("alpaca-paper");
    protect(t).click();
    const p = t.querySelector(".xp") as HTMLElement;
    btn(p, "Preview").click();
    await settle();
    expect(posts("/api/alpaca/exits/preview")).toEqual([{ mode: "paper", symbol: "ABCD", plan: PLAN }]);
    btn(p, "Turn on").click();
    await settle();
    expect(posts("/api/alpaca/exits/start")).toEqual([{ ref: "X1" }]);
    expect(t.querySelector(".xp")).toBeNull();
    expect(protect(t).hidden).toBe(true);
    expect(t.querySelector(".xl-row")!.textContent).toContain("Stop 9.80 · 100 ABCD");
  });

  it("a read that leaves the stops out keeps the row and the chart's line, says so, and offers no Protect", async () => {
    let exits: SentRow[] | undefined = [row({ qty: "50" })];
    answers["GET /api/alpaca/ticket"] = () => view("paper", { positions: HELD, exits });
    const t = await tile("alpaca-paper");
    const kept = lines.at(-1).o.rows()[0];
    expect(protect(t).hidden).toBe(false);
    exits = undefined;
    lines.at(-1).o.reread();
    await settle();
    expect(t.querySelector(".xl-row")!.textContent).toContain("Stop 9.80 · 50 ABCD");
    expect(t.querySelector(".xl")!.textContent).toContain("Stops not read now");
    expect(lines.at(-1).o.rows()[0]).toBe(kept);
    expect(protect(t).hidden).toBe(true);
    exits = [];
    lines.at(-1).o.reread();
    await settle();
    expect(t.querySelector(".xl-row")).toBeNull();
    expect(protect(t).hidden).toBe(false);
  });

  it("asks for the price an Alpaca order may be made from; another broker's order is never priced from it", async () => {
    let src = "Alpaca (all exchanges)";
    answers["GET /api/schwab/quote"] = () => ({ last: 10, bid: 9.99, ask: 10, src });
    const quotes = () => calls.filter((c) => c.path.startsWith("/api/schwab/quote")).map((c) => c.path);
    const t = await tile("alpaca-paper");
    expect(new Set(quotes())).toEqual(new Set(["/api/schwab/quote?symbol=ABCD&for=alpaca"]));
    const limit = () => (t.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement).value;
    expect(limit()).toBe("10.00");
    calls = [];
    answers["GET /api/schwab/quote"] = () => ({ problem: "no quote" });
    const pick = [...t.querySelectorAll("select")].find((s) => [...s.options].some((o) => o.value === "webull-paper"))!;
    pick.value = "webull-paper";
    pick.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(quotes()[0]).toBe("/api/schwab/quote?symbol=ABCD");
    expect(limit()).toBe("");
  });

  it("a limit that went with its quote is said as gone, never as a new price", async () => {
    const t = await tile("alpaca-paper");
    const now = Date.now.bind(Date);
    const spy = vi.spyOn(Date, "now").mockImplementation(() => now() + 10_000);
    try {
      await buy(t);
      expect(t.querySelector(".dt-out")!.textContent).toBe(PRICE_GONE);
      expect(posts("/api/alpaca/preview")).toEqual([]);
    } finally {
      spy.mockRestore();
    }
  });

  it("nothing held, no Protect", async () => {
    expect(protect(await tile("alpaca-paper")).hidden).toBe(true);
  });

  it("hands the chart this account's mode, stock and rows, a place for its words, and ends it with the chart", async () => {
    answers["GET /api/alpaca/ticket"] = () => view("paper", { positions: HELD, exits: [row()] });
    const t = await tile("alpaca-paper");
    const l = lines.at(-1);
    expect([l.o.mode, l.o.symbol(), l.o.rows().map((r: SentRow) => r.id)]).toEqual(["paper", "ABCD", [7]]);
    expect(l.painted).toBeGreaterThan(0);
    const word = document.createElement("span");
    word.textContent = "Move the stop to 9.70?";
    l.o.say([word]);
    expect(t.querySelector(".dt-line-said")!.textContent).toBe("Move the stop to 9.70?");
    l.o.say([]);
    expect(t.querySelector(".dt-line-said")!.textContent).toBe("");
    const n = calls.filter((c) => c.path.startsWith("/api/alpaca/ticket")).length;
    l.o.reread();
    await settle();
    expect(calls.filter((c) => c.path.startsWith("/api/alpaca/ticket")).length).toBe(n + 1);
    const pick = [...t.querySelectorAll("select")].find((s) => [...s.options].some((o) => o.value === "webull-paper"))!;
    pick.value = "webull-paper";
    pick.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(l.stopped).toBe(true);
  });
});

describe("the tile's stop and target on Webull", () => {
  const WPLAIN = { symbol: "ABCD", side: "buy", order_type: "limit", qty: "100", limit_price: "10.00", account_id: "W1" };
  const pickAccount = async (t: ParentNode, id: string) => {
    const pick = [...t.querySelectorAll("select")].find((s) => [...s.options].some((o) => o.value === id))!;
    pick.value = id;
    pick.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
  };

  it.each(["paper", "live"] as const)("%s: BUY asks for the plan in the tile's account; × leaves the body as it was", async (mode) => {
    const PV = mode === "live" ? "/api/webull/live/preview" : "/api/webull/preview";
    const t = await tile(`webull-${mode}`);
    expect(rowOf(t).textContent).toContain("Stop 2%");
    expect(own(t).hidden).toBe(true);
    await buy(t);
    expect(posts(PV)).toEqual([{ ...WPLAIN, exit: PLAN }]);
    expect(send(t).hidden).toBe(false);
    expect(t.querySelector(".dt-out")!.textContent).toContain(SAID.words[0]);
    off(t).click();
    await settle();
    await buy(t);
    expect(posts(PV)[1]).toEqual({ ...WPLAIN, stop_price: "9.50" });
  });

  it("LIVE with the switch off, or not said, works as today with one line more", async () => {
    for (const off of [{ exits_live_on: false }, { exits_live_on: undefined }]) {
      answers["GET /api/webull/live/ticket"] = () => wview("live", { ...off, positions: HELD });
      calls = [];
      const t = await tile("webull-live");
      expect(own(t).hidden).toBe(false);
      expect(rowOf(t).textContent).toContain(EXITS_OFF_LINE);
      expect(protect(t).hidden).toBe(true);
      await buy(t);
      expect(posts("/api/webull/live/preview")).toEqual([{ ...WPLAIN, stop_price: "9.50" }]);
      document.body.replaceChildren();
    }
  });

  it("Protect previews and turns on in the account shown, and names it", async () => {
    let rows: SentRow[] = [];
    answers["GET /api/webull/ticket"] = () => wview("paper", { positions: HELD, exits: rows });
    answers["POST /api/webull/exits/preview"] = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
    answers["POST /api/webull/exits/start"] = () => {
      rows = [wrow()];
      return { exit: wrow() };
    };
    const t = await tile("webull-paper");
    protect(t).click();
    const p = t.querySelector(".xp") as HTMLElement;
    expect(p.querySelector("strong")!.textContent).toContain("CASH · ****1111");
    btn(p, "Preview").click();
    await settle();
    expect(posts("/api/webull/exits/preview")).toEqual([{ mode: "paper", symbol: "ABCD", plan: PLAN, account: "W1" }]);
    btn(p, "Turn on").click();
    await settle();
    expect(posts("/api/webull/exits/start")).toEqual([{ ref: "X1" }]);
    expect(t.querySelector(".xp")).toBeNull();
    expect(protect(t).hidden).toBe(true);
    expect(t.querySelector(".xl-row")!.textContent).toContain("Stop 9.80 · 100 ABCD · CASH · ****1111");
  });

  it("two accounts with the same stock: both are listed; cover, lines and Protect are only the one shown", async () => {
    const exits = [wrow({ id: 1 }), wrow({ id: 2, account: "W2", qty: "40", stop: { kind: "price", value: "9.10", price: "9.10" } })];
    answers["GET /api/webull/ticket"] = (_, q) => wview("paper", { account: { ...WACCTS.find((a) => a.account_id === (q.get("account_id") || "W1")), buying_power: 100000 }, positions: HELD, exits });
    const t = await tile("webull-paper");
    const shown = () => [...t.querySelectorAll(".xl-row strong")].map((x) => x.textContent);
    const both = [expect.stringContaining("Stop 9.80 · 100 ABCD · CASH · ****1111"), expect.stringContaining("Stop 9.10 · 40 ABCD · CASH · ****2222")];
    expect(shown()).toEqual(both);
    expect(protect(t).hidden).toBe(true);
    expect(lines.at(-1).o.rows().map((r: SentRow) => r.id)).toEqual([1]);
    await pickAccount(t, "W2");
    expect(shown()).toEqual(both);
    expect(protect(t).hidden).toBe(false);
    expect(lines.at(-1).o.rows().map((r: SentRow) => r.id)).toEqual([2]);
    // Opened for one account, it never acts in another.
    protect(t).click();
    expect(t.querySelector(".xp strong")!.textContent).toContain("****2222");
    await pickAccount(t, "W1");
    expect(t.querySelector(".xp")).toBeNull();
    expect(posts("/api/webull/exits/preview")).toEqual([]);
  });

  const MARGIN = { account_id: "W9", account_type: "MARGIN", label: "MARGIN · ****9999" };
  /** One CASH account and one MARGIN: the ticket offers no picker, and shows CASH. */
  const unpicked = (x: any = {}) => wview("live", { picker: false, accounts: [WACCTS[0], MARGIN], positions: HELD, exits: [wrow({ id: 2, mode: "live", account: "W9", qty: "40" })], ...x });

  it("with no picker, the MARGIN account's stop is listed and stands for none of the shares shown", async () => {
    answers["GET /api/webull/live/ticket"] = () => unpicked();
    const t = await tile("webull-live");
    expect((t.querySelector(".dt-sub") as HTMLElement).hidden).toBe(true);
    expect([...t.querySelectorAll(".xl-row strong")].map((x) => x.textContent)).toEqual([expect.stringContaining("Stop 9.80 · 40 ABCD · MARGIN · ****9999")]);
    expect([btn(t, "Sell now").disabled, btn(t, "Remove").disabled]).toEqual([false, false]);
    expect(protect(t).hidden).toBe(false);
    expect(lines.at(-1).o.rows()).toEqual([]);
    expect(rowOf(t).textContent).toContain("Stop 2%");
  });

  it("the MARGIN account's stop that cannot sell stays when the login lapses, and never points at this tile's SELL", async () => {
    let gone = false;
    const words = "Cannot sell: Webull's LIVE access has run out.";
    const r = wrow({ id: 2, mode: "live", account: "W9", qty: "40", status: "needs_you", words, watch_words: "" });
    answers["GET /api/webull/live/ticket"] = () => (gone ? unpicked({ account: null, accounts: [], positions: [], problem: "Sign in again.", exits: [r] }) : unpicked({ exits: [r] }));
    const t = await tile("webull-live");
    const says = () => t.querySelector(".xl-row")!.textContent;
    expect(says()).toContain(`${words} SELL here is for another account. To sell now, use Webull's own app.`);
    gone = true;
    lines.at(-1).o.reread();
    await settle();
    expect(says()).toContain(words);
    expect(says()).not.toContain("use SELL here.");
    expect(btn(t, "Resume").disabled).toBe(false);
  });

  it("where the account can be picked, a stop there that cannot sell says to pick it", async () => {
    answers["GET /api/webull/ticket"] = (_, q) => wview("paper", { account: { ...WACCTS.find((a) => a.account_id === (q.get("account_id") || "W1")), buying_power: 100000 }, exits: [wrow({ id: 2, account: "W2", status: "needs_you", words: "Cannot sell.", watch_words: "" })] });
    const t = await tile("webull-paper");
    const says = () => t.querySelector(".xl-words span")!.textContent;
    expect(says()).toMatch(/^Cannot sell\. SELL here is for another account\. To sell now, pick CASH · \*{4}2222 .+ first\.$/);
    await pickAccount(t, "W2");
    expect(says()).toBe("Cannot sell. To sell now, use SELL here.");
  });

  it("an option listed under the stock's symbol is not shares to protect", async () => {
    for (const [asset, hidden] of [["option", true], [null, true], ["stock", false]] as const) {
      answers["GET /api/webull/ticket"] = () => wview("paper", { positions: [{ ...HELD[0], asset }] });
      expect(protect(await tile("webull-paper")).hidden, String(asset)).toBe(hidden);
      document.body.replaceChildren();
    }
  });

  it("a LIVE login that has lapsed keeps its row and says so; Protect waits", async () => {
    let gone = false;
    const words = "Webull's LIVE login has run out: not watched until you sign in again.";
    const r = wrow({ mode: "live", qty: "50" });
    answers["GET /api/webull/live/ticket"] = () => (gone ? wview("live", { account: null, accounts: [], picker: false, positions: [], problem: "Sign in again.", exits: [{ ...r, watch: "not_checked", watch_words: words }] }) : wview("live", { positions: HELD, exits: [r] }));
    const t = await tile("webull-live");
    expect(protect(t).hidden).toBe(false);
    gone = true;
    lines.at(-1).o.reread();
    await settle();
    expect(t.querySelector(".xl-row")!.textContent).toContain(words);
    expect(t.querySelector(".xl-row")!.textContent).toContain("Stop 9.80 · 50 ABCD");
    expect(protect(t).hidden).toBe(true);
  });

  it("the same row number at the other broker is another row: each tile's lines are its own", async () => {
    answers["GET /api/alpaca/ticket"] = () => view("paper", { exits: [row()] });
    answers["GET /api/webull/ticket"] = () => wview("paper", { exits: [wrow({ stop: { kind: "price", value: "9.10", price: "9.10" } })] });
    const t = await tile("alpaca-paper");
    const a = lines.at(-1);
    const pick = [...t.querySelectorAll("select")].find((s) => [...s.options].some((o) => o.value === "webull-paper"))!;
    pick.value = "webull-paper";
    pick.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(a.stopped).toBe(true);
    const w = lines.at(-1);
    expect([w.o.broker, w.o.rows().map((r: any) => [r.broker, r.stop.price])]).toEqual(["webull", [["webull", "9.10"]]]);
    expect([...t.querySelectorAll(".xl-row strong")].map((x) => x.textContent)).toEqual([expect.stringContaining("Stop 9.10")]);
  });
});

describe("the phone's Trade tab", () => {
  const q = (sel: string) => document.querySelector(sel) as HTMLElement;
  async function phone(bucket = "alpaca-paper") {
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
    localStorage.setItem("phone.tile", JSON.stringify({ symbol: "ABCD", bucket, account: "", unit: "shares", type: "limit", session: "regular", size: "100", sizeAt: `${bucket}|${AT[bucket]}`, chart: "15m" }));
    history.replaceState(null, "", "/phone");
    const app = document.createElement("div");
    app.id = "app";
    document.body.append(app);
    phoneShell(app, { go: () => {}, logout: () => {}, pages: {} });
    await settle();
  }

  it("has the row in its buy sheet, says it in dollars before the Preview, edits it and takes it off", async () => {
    await phone();
    q(".ph-buy").click();
    const sheet = q(".dt-sheet");
    expect(rowOf(sheet).textContent).toContain("Stop 2%");
    expect(q(".dt-out").dataset.exit).toContain("about $9.80");
    btn(sheet, "Edit").click();
    set(sheet, "Stop value", "3");
    await buy(sheet);
    expect(posts("/api/alpaca/preview")[0].exit.stop).toEqual({ kind: "pct", value: "3" });
    expect(q(".dt-out").textContent).toContain(SAID.words[0]);
    // The sheet's own × is another one: this is the row's.
    off(sheet).click();
    await settle();
    expect(send(sheet).hidden || send(sheet).disabled).toBe(true);
    await buy(sheet);
    expect("exit" in posts("/api/alpaca/preview")[1]).toBe(false);
  });

  it("LIVE with the switch off says so there", async () => {
    answers["GET /api/alpaca/live/ticket"] = () => view("live", { exits_live_on: false });
    await phone("alpaca-live");
    q(".ph-buy").click();
    expect(rowOf(q(".dt-sheet")).textContent).toContain(EXITS_OFF_LINE);
    await buy(q(".dt-sheet"));
    expect("exit" in posts("/api/alpaca/live/preview")[0]).toBe(false);
  });

  it("lists the stop of a Webull account it cannot show, and sells it from there", async () => {
    const r = wrow({ id: 2, mode: "live", account: "W9", qty: "40" });
    answers["GET /api/webull/live/ticket"] = () => wview("live", { picker: false, accounts: [WACCTS[0], { account_id: "W9", account_type: "MARGIN", label: "MARGIN · ****9999" }], exits: [r] });
    answers["POST /api/webull/exits/sell-now"] = () => ({ exit: { ...r, status: "selling" } });
    const now = Date.now.bind(Date);
    const spy = vi.spyOn(Date, "now").mockImplementation(() => now());
    try {
      await phone("webull-live");
      expect(q(".xl-row strong").textContent).toContain("Stop 9.80 · 40 ABCD · MARGIN · ****9999");
      spy.mockImplementation(() => now() + 1500);
      btn(document, "Sell now").click();
      expect(q(".xl-ask").textContent).toContain("REAL MONEY. Sell 40 ABCD now from MARGIN · ****9999");
      btn(document, "Yes, sell").click();
      await settle();
      expect(posts("/api/webull/exits/sell-now")).toEqual([{ id: 2, version: 3 }]);
    } finally {
      spy.mockRestore();
    }
  });

  it("has Webull's row in the same sheet, for the account shown", async () => {
    await phone("webull-paper");
    q(".ph-buy").click();
    const sheet = q(".dt-sheet");
    expect(q(".dt-out").dataset.exit).toContain("about $9.80");
    await buy(sheet);
    expect(posts("/api/webull/preview")[0]).toMatchObject({ account_id: "W1", exit: PLAN });
  });
});
