import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { alpacaLivePanel, alpacaTicketPage } from "../src/pages/alpacaticket";
import { quickTradePanel } from "../src/panels/quicktrade";
import { orderEntryPanel } from "../src/panels/orderentry";
import { setActiveBroker } from "../src/activeBroker";
import { EXIT_UNASKED, EXIT_UNSAID, orderNotices } from "../src/orderreq";
import { BROWSER_ONLY, EXIT_PLANNED, EXIT_UNREAD } from "../src/exitrow";
import { loadQuasiRules, renderQuasiStopsTab, upsertQuasiRule, type QuasiRule } from "../src/quasistops";
import type { ExitPlan, SentRow } from "../src/exitapi";
import { moneyStrip, stripSees } from "../src/money";
import { fillFor } from "./fill";

const PLAN: ExitPlan = { stop: { kind: "pct", value: "2" }, target: { kind: "pct", value: "4" }, sale: "market", no_lower: null, floor_pct: 10 };
const SAID = { on: true, stop_about: "9.80", target_about: "10.40", floor: "8.82", joins: null, words: ["Stop 9.80: about $20.00 lost on 100.", "Target 10.40: about $40.00 made on 100."] };
const row = (x: Partial<SentRow> = {}): SentRow => ({
  id: 7, mode: "paper", symbol: "ABCD", status: "on", version: 3, qty: "100", entry: "10.00", stop: { kind: "price", value: "9.60", price: "9.60" }, target: null,
  sale: "market", no_lower: null, floor: "8.64", watch: "yes", watch_words: "Watched by your server", checked_at: null, bid: "9.95", src: null, selling: null, words: "On.", since: "2026-01-02T15:00:00Z", ...x,
});

let calls: { method: string; path: string; body: any }[] = [];
let answers: Record<string, (b: any) => any> = {};
const settle = async () => {
  for (let i = 0; i < 15; i++) await new Promise((r) => setTimeout(r, 0));
};
const view = (mode: "paper" | "live", x: any = {}) => ({ on: true, mode, positions: [], positions_fresh: true, orders: [], account: { masked: "PA…12", key: mode === "live" ? "KL" : "KP", buying_power: 50000 }, exits: [], ...(mode === "live" ? { exits_live_on: true } : {}), ...x });
const stops: (() => void)[] = [];

beforeEach(() => {
  localStorage.clear();
  calls = [];
  answers = {
    "GET /api/alpaca/ticket": () => view("paper"),
    "GET /api/alpaca/live/ticket": () => view("live"),
    "GET /api/alpaca/trading": () => ({ on: true }),
    "GET /api/alpaca/live/trading": () => ({ on: true, keys: true, cap: 5000 }),
    "GET /api/setup/exit-preset": () => ({ plan: PLAN, saved_at: null }),
    "GET /api/setup/ticket-guards": () => ({ stop_required: true, no_avg_down: false, default_risk_dollars: "50", default_stop_offset: "0.50" }),
    "POST /api/alpaca/preview": (b) => ({ ref: "r1", facts: ["About $1,000.00."], ...(b.exit ? { exit: SAID } : {}) }),
    "POST /api/alpaca/live/preview": (b) => ({ ref: "L1", facts: [], ...(b.exit ? { exit: SAID } : {}) }),
    "POST /api/alpaca/end": () => ({ ok: true }),
    "POST /api/alpaca/live/end": () => ({ ok: true }),
  };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const f = answers[`${method} ${path.split("?")[0]}`];
    if (!f) return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    const a = await f(body);
    return new Response(JSON.stringify(a?.error ? a : fillFor(method, path, a, body)), { status: a?.error ? 400 : 200 });
  });
});
afterEach(() => {
  for (const s of stops.splice(0)) s();
  for (const n of orderNotices()?.querySelectorAll(".order-notice") ?? []) n.remove();
  document.body.replaceChildren();
  vi.unstubAllGlobals();
  history.replaceState(null, "", "/");
  localStorage.clear();
});

async function f3() {
  const box = document.createElement("div");
  document.body.append(box);
  await alpacaTicketPage(box);
  await settle();
  return box;
}
async function quick(mode: "paper" | "live" = "paper") {
  setActiveBroker("alpaca", { syncChart: false });
  const box = document.createElement("div");
  document.body.append(box);
  const qt = quickTradePanel(box, { symbol: "ABCD" });
  stops.push(() => qt.stop());
  await settle();
  if (mode === "live") {
    btn(box, "LIVE").click();
    await settle();
  }
  return box;
}
const form = (box: ParentNode) => box.querySelector("form.ap-form") as HTMLFormElement;
const btn = (box: ParentNode, words: string) => [...box.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
/** The row's own ×, in the order column in its Edit panel. */
const takeOff = (box: ParentNode) => (btn(box, "×") ?? (btn(box, "Edit").click(), btn(box, "Take off"))).click();
const sendBtn = (box: ParentNode) => [...form(box).querySelectorAll("button")].find((b) => b.textContent!.startsWith("Send")) as HTMLButtonElement;
const type = (box: ParentNode, name: string, v: string) => {
  const i = form(box).elements.namedItem(name) as HTMLInputElement;
  i.value = v;
  i.dispatchEvent(new Event(i.matches("select") ? "change" : "input", { bubbles: true }));
};
const set = (box: ParentNode, name: string, v: string) => {
  const i = box.querySelector(`[aria-label="${name}"]`) as HTMLInputElement;
  i.value = v;
  i.dispatchEvent(new Event(i.matches("select") ? "change" : "input", { bubbles: true }));
};
const posts = (path: string) => calls.filter((c) => c.method === "POST" && c.path === path).map((c) => c.body);
const PV = "/api/alpaca/preview";
function fill(box: ParentNode) {
  // LIVE opens in dollars.
  btn(form(box), "Shares").click();
  type(box, "symbol", "ABCD");
  type(box, "qty", "100");
  type(box, "order_type", "limit");
  type(box, "limit_price", "10");
}
async function preview(box: ParentNode) {
  btn(form(box), "Preview").click();
  await settle();
}

describe.each([["F3", f3], ["Quick Trade", quick]] as const)("the stop and target on %s", (_, open) => {
  it("fills from the usual setup, goes with the Preview as asked, and its words come first", async () => {
    const box = await open();
    fill(box);
    expect(box.querySelector(".xr")!.textContent).toContain("Stop 2%");
    expect(box.querySelector(".xr")!.textContent).toContain("about $9.80");
    await preview(box);
    expect(posts(PV)).toHaveLength(1);
    expect(posts(PV)[0].exit).toEqual(PLAN);
    // One stop on the ticket: the planned one is out of sight and does not go.
    expect(posts(PV)[0].stop_price).toBeUndefined();
    const planned = [...box.querySelectorAll(".tg-box label")].filter((l) => /Planned stop|Offset/.test(l.textContent!));
    expect(planned.map((l) => l.classList.contains("tg-away"))).toEqual([true, true]);
    const words = box.textContent!;
    expect(words.indexOf(SAID.words[0])).toBeGreaterThan(-1);
    expect(words.indexOf(SAID.words[0])).toBeLessThan(words.indexOf("About $1,000.00."));
    expect(sendBtn(box).disabled).toBe(false);
  });

  it("taken off: the body has no exit and the planned stop is back", async () => {
    const box = await open();
    fill(box);
    takeOff(box);
    await preview(box);
    expect("exit" in posts(PV)[0]).toBe(false);
    expect(posts(PV)[0].stop_price).toBe("9.50");
    expect(box.querySelectorAll(".tg-box label.tg-away")).toHaveLength(0);
  });

  it("an edit ends the held Preview and the next one asks for the new stop; nothing else on the form changes", async () => {
    const box = await open();
    fill(box);
    await preview(box);
    const was = ["symbol", "qty", "order_type", "limit_price", "session"].map((n) => (form(box).elements.namedItem(n) as HTMLInputElement).value);
    btn(box, "Edit").click();
    set(box, "Stop value", "3");
    await settle();
    expect(sendBtn(box).disabled).toBe(true);
    expect(posts("/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    expect(["symbol", "qty", "order_type", "limit_price", "session"].map((n) => (form(box).elements.namedItem(n) as HTMLInputElement).value)).toEqual(was);
    await preview(box);
    expect(posts(PV)[1].exit.stop).toEqual({ kind: "pct", value: "3" });
  });

  it("an answer that does not say it took the stop offers no Send", async () => {
    answers[`POST ${PV}`] = () => ({ ref: "r1", facts: [] });
    const box = await open();
    fill(box);
    await preview(box);
    expect(box.textContent).toContain(EXIT_UNSAID);
    expect(sendBtn(box).disabled).toBe(true);
    sendBtn(box).click();
    await settle();
    expect(posts("/api/alpaca/send")).toEqual([]);
  });

  it("a SELL asks for none", async () => {
    answers["GET /api/alpaca/ticket"] = () => view("paper", { positions: [{ symbol: "ABCD", qty: "100", free: "100", avg_cost: "10", src: "p" }] });
    const box = await open();
    fill(box);
    (form(box).querySelector('input[name="side"][value="sell"]') as HTMLInputElement).click();
    type(box, "qty", "100");
    await preview(box);
    expect(posts(PV)[0]).toMatchObject({ side: "sell", symbol: "ABCD" });
    expect("exit" in posts(PV)[0]).toBe(false);
  });
});

describe("the stop and target on the Alpaca ticket", () => {
  it("sizes the risk from the row's stop", async () => {
    const box = await f3();
    type(box, "symbol", "ABCD");
    type(box, "order_type", "limit");
    type(box, "limit_price", "10");
    // $50 at risk, 20 cents a share.
    expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("250");
    btn(box, "Edit").click();
    set(box, "Stop value", "5");
    expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("100");
  });

  it("a refusal is said in the server's words, with no Send", async () => {
    answers[`POST ${PV}`] = () => ({ error: "ABCD already has an open row that is selling." });
    const box = await f3();
    fill(box);
    await preview(box);
    expect(box.textContent).toContain("ABCD already has an open row that is selling.");
    expect(sendBtn(box).disabled).toBe(true);
  });

  it("planned only is said before Send", async () => {
    answers[`POST ${PV}`] = () => ({ ref: "r1", facts: [], exit: { ...SAID, on: false, words: ["Stop 9.80.", "Target 10.40."] } });
    const box = await f3();
    fill(box);
    await preview(box);
    expect([...box.querySelectorAll(".warn")].map((x) => x.textContent)).toContain(EXIT_PLANNED);
  });

  it("an answer that names a stop nobody asked for offers no Send", async () => {
    answers[`POST ${PV}`] = () => ({ ref: "r1", facts: [], exit: SAID });
    const box = await f3();
    fill(box);
    takeOff(box);
    await preview(box);
    expect(box.textContent).toContain(EXIT_UNASKED);
    expect(sendBtn(box).disabled).toBe(true);
  });

  it("a buy that goes without the usual stop because it could not be read says so", async () => {
    answers["GET /api/setup/exit-preset"] = () => ({ error: "down" });
    const box = await f3();
    fill(box);
    await preview(box);
    expect("exit" in posts(PV)[0]).toBe(false);
    expect(box.textContent).toContain(EXIT_UNREAD);
  });

  it("a sent buy starts the next one from the usual setup again", async () => {
    answers["POST /api/alpaca/send"] = () => ({ ok: true, status: "sent", words: "ok" });
    const box = await f3();
    fill(box);
    takeOff(box);
    await preview(box);
    sendBtn(box).click();
    await settle();
    expect(posts("/api/alpaca/send")).toEqual([{ ref: "r1" }]);
    expect(box.querySelector(".xr")!.textContent).toContain("Stop 2%");
  });

  it("shows the stock's open rows with their buttons", async () => {
    answers["GET /api/alpaca/ticket"] = () => view("paper", { exits: [row(), row({ id: 8, symbol: "WXYZ" })] });
    const box = await f3();
    type(box, "symbol", "ABCD");
    await settle();
    expect(box.querySelectorAll(".xl-row")).toHaveLength(1);
    expect(box.querySelector(".xl-row")!.textContent).toContain("Stop 9.60 · 100 ABCD");
    expect(btn(box, "Sell now")).toBeDefined();
    // A second buy joins the stop in force.
    expect(box.querySelector(".xr")!.textContent).toContain("Stop at 9.60");
  });

  it("a read that leaves the stops out keeps the last ones, and the stop a buy joins, and says so", async () => {
    let whole = true;
    answers["GET /api/alpaca/ticket"] = () => view("paper", { exits: whole ? [row()] : undefined });
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const box = await f3();
      type(box, "symbol", "ABCD");
      await settle();
      whole = false;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(box.querySelector(".xl-row")!.textContent).toContain("Stop 9.60 · 100 ABCD");
      expect(box.querySelector(".xl")!.textContent).toContain("Stops not read now");
      expect(box.querySelector(".xr")!.textContent).toContain("Stop at 9.60");
    } finally {
      document.body.replaceChildren();
      vi.advanceTimersByTime(20_000);
      vi.useRealTimers();
    }
  });

  it("Track price on an Alpaca ticket asks for the price an Alpaca order may be made from", async () => {
    answers["GET /api/schwab/quote"] = () => ({ last: 10, bid: 9.99, ask: 10, src: "Alpaca (all exchanges)" });
    const box = await f3();
    fill(box);
    btn(form(box), "Track price").click();
    await settle();
    expect(calls.filter((c) => c.path.startsWith("/api/schwab/quote")).map((c) => c.path)).toEqual(["/api/schwab/quote?symbol=ABCD&for=alpaca"]);
  });

  it("LIVE with the switch off, or not said, says planned only before the Preview and before Send", async () => {
    answers["POST /api/alpaca/live/preview"] = () => ({ ref: "L1", facts: [], exit: { ...SAID, on: false } });
    for (const off of [{ exits_live_on: false }, { exits_live_on: undefined }]) {
      answers["GET /api/alpaca/live/ticket"] = () => view("live", off);
      const box = await quick("live");
      fill(box);
      expect(box.querySelector(".xr")!.textContent).toContain("Stop 2%planned $9.80Target 4%planned $10.40");
      calls = [];
      await preview(box);
      expect(posts("/api/alpaca/live/preview")[0].exit).toEqual(PLAN);
      expect([...box.querySelectorAll(".warn")].map((x) => x.textContent)).toContain(EXIT_PLANNED);
      for (const s of stops.splice(0)) s();
      document.body.replaceChildren();
    }
  });

  it("LIVE with the switch on asks for it", async () => {
    const box = await quick("live");
    fill(box);
    expect(box.querySelector(".xr")!.textContent).toContain("Stop 2%about $9.80");
    await preview(box);
    expect(posts("/api/alpaca/live/preview")[0].exit).toEqual(PLAN);
  });

  it("a coin has no row", async () => {
    const box = await f3();
    btn(box, "CRYPTO").click();
    await settle();
    expect(box.querySelector(".xr")!.classList.contains("xr-away")).toBe(true);
  });
});

describe("Move to server", () => {
  const rule = (x: Partial<QuasiRule> = {}): QuasiRule => ({
    id: "b1", symbol: "ABCD", side: "LONG", qty: 100, entryPrice: 10, stopMode: "trail_dollar", stopValue: 0.5, targetMode: "r_multiple", targetValue: 2,
    sessions: { regular: true, pre: true, post: true, overnight: true }, limitOffsetType: "cents", limitOffsetValue: 5, triggerSource: "last", state: "armed", createdAt: 1, updatedAt: 1, ...x,
  });
  const tab = () => {
    const host = document.createElement("div");
    document.body.append(host);
    stops.push(renderQuasiStopsTab(host, { getSymbol: () => "ABCD", getLastPrice: () => 10 }));
    return host;
  };
  const XP = "/api/alpaca/exits/preview";
  const START = "/api/alpaca/exits/start";

  it("fills Protect from the browser's rule, asks which account, and deletes the rule only when the server has it", async () => {
    upsertQuasiRule(rule());
    const host = tab();
    expect(host.textContent).toContain(BROWSER_ONLY);
    btn(host, "Move to server").click();
    answers[`POST ${XP}`] = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
    btn(host, "Preview").click();
    await settle();
    expect(posts(XP)).toEqual([]);
    btn(host, "Alpaca paper").click();
    btn(host, "Preview").click();
    await settle();
    // Two times what the stop risks: 50 cents a share from 10.00.
    expect(posts(XP)).toEqual([{ mode: "paper", symbol: "ABCD", plan: { ...PLAN, stop: { kind: "trail_dollars", value: "0.5" }, target: { kind: "price", value: "11" } } }]);
    expect(loadQuasiRules()).toHaveLength(1);
    answers[`POST ${START}`] = () => ({ error: "You hold no ABCD here." });
    btn(host, "Turn on").click();
    await settle();
    expect(loadQuasiRules()).toHaveLength(1);
    btn(host, "Preview").click();
    await settle();
    delete answers[`POST ${START}`];
    btn(host, "Turn on").click();
    await settle();
    expect(loadQuasiRules()).toHaveLength(1);
    btn(host, "Preview").click();
    await settle();
    answers[`POST ${START}`] = () => ({ exit: row() });
    btn(host, "Turn on").click();
    await settle();
    expect(loadQuasiRules()).toEqual([]);
    expect(host.textContent).toContain("The browser rule is gone.");
  });

  it("offers the Webull accounts read as holding the stock, by name, and no other", async () => {
    document.body.append(moneyStrip());
    const acct = (key: string, positions: any[], live = false) => ({ key, broker: "Webull", mode: live ? "live" : "paper", live, label: "Webull CASH", kind: "stock", read: true, read_at: null, age_s: 1, stale: false, problem: null, available: 1, cash: 1, figures: [], pnls: [], positions, positions_read: true, positions_src: "p", working: [], working_read: true, orders: { working: 0, filled: 0, failed: 0, src: "o" }, view: "/", note: null });
    stripSees({ accounts: [acct("webull:paper:wb-cash-1", [{ symbol: "ABCD", qty: 100 }]), acct("webull:live:wb-cash-9", [{ symbol: "ABCD", qty: 5 }], true), acct("webull:paper:wb-cash-2", [{ symbol: "WXYZ", qty: 5 }]), acct("webull:paper:wb-cash-3", [{ symbol: "ABCD", qty: -5 }])], totals: [], shown: {} });
    try {
      upsertQuasiRule(rule());
      const host = tab();
      btn(host, "Move to server").click();
      expect([...host.querySelectorAll('.xp [aria-label="Account"] button')].map((b) => b.textContent)).toEqual(["Alpaca paper", "Alpaca LIVE", "Webull paper · CASH (…\u2060sh-1)", "Webull LIVE · CASH (…\u2060sh-9)"]);
      answers["POST /api/webull/exits/preview"] = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
      answers["POST /api/webull/exits/start"] = () => ({ exit: row({ account: "wb-cash-1" }) });
      btn(host, "Webull paper · CASH (…\u2060sh-1)").click();
      btn(host, "Preview").click();
      await settle();
      expect(posts("/api/webull/exits/preview")[0]).toMatchObject({ mode: "paper", symbol: "ABCD", account: "wb-cash-1" });
      btn(host, "Turn on").click();
      await settle();
      expect(loadQuasiRules()).toEqual([]);
    } finally {
      stripSees({ accounts: [], totals: [], shown: {} });
    }
  });

  it("says at Preview where the server's stop is not the browser's: size, price, sessions, paused", async () => {
    upsertQuasiRule(rule({ qty: 50, stopMode: "trail_pct", stopValue: 2, trailHigh: 11, targetMode: "none", sessions: { regular: true, pre: false, post: true, overnight: true }, state: "paused" }));
    const host = tab();
    btn(host, "Move to server").click();
    btn(host, "Alpaca paper").click();
    answers[`POST ${XP}`] = () => ({ ref: "X1", exit: { ...SAID, target_about: null, words: ["Stop 9.80."] }, qty: "100", words: ["Stop 9.80."] });
    btn(host, "Preview").click();
    await settle();
    expect([...host.querySelectorAll(".xp-out > *")].map((x) => x.textContent)).toEqual([
      "This covers 100 shares. The browser rule is for 50.",
      "Stop about 9.80. The browser rule's is at 10.78.",
      "This sells in any session. The browser rule has some turned off.",
      "The browser rule is paused. This starts at once.",
      "Stop 9.80.",
    ]);
    // Same size, price and sessions: only the server's words.
    btn(host, "Close").click();
    localStorage.clear();
    upsertQuasiRule(rule({ id: "b3", stopMode: "price", stopValue: 9.8, targetMode: "price", targetValue: 10.4 }));
    btn(host, "Move to server").click();
    btn(host, "Alpaca paper").click();
    answers[`POST ${XP}`] = () => ({ ref: "X2", exit: SAID, qty: "100", words: SAID.words });
    btn(host, "Preview").click();
    await settle();
    expect(host.querySelector(".xp-out")!.textContent).toBe(SAID.words.join(""));
  });

  it("a late yes for one shut since deletes its own rule and leaves the one open now", async () => {
    upsertQuasiRule(rule());
    upsertQuasiRule(rule({ id: "b2", symbol: "WXYZ" }));
    const host = tab();
    const move = (sym: string) => [...host.querySelectorAll("button")].filter((b) => b.textContent === "Move to server").find((b) => b.closest(".qs-list > *")!.textContent!.includes(sym))!.click();
    let yes!: (a: any) => void;
    answers[`POST ${XP}`] = () => ({ ref: "X1", exit: SAID, qty: "100", words: SAID.words });
    answers[`POST ${START}`] = () => new Promise((r) => (yes = r));
    move("ABCD");
    btn(host, "Alpaca paper").click();
    btn(host, "Preview").click();
    await settle();
    btn(host, "Turn on").click();
    await settle();
    move("WXYZ");
    yes({ exit: row() });
    await settle();
    expect(loadQuasiRules().map((r) => r.id)).toEqual(["b2"]);
    expect(host.querySelector(".xp strong")!.textContent).toBe("Protect WXYZ");
    expect(orderNotices()!.textContent).toContain("On: Stop 9.60 · 100 ABCD.");
  });

  it("Order Entry's Arm says it is this browser only", () => {
    const oe = orderEntryPanel({ symbol: "ABCD" });
    stops.push(() => oe.stop());
    document.body.append(oe.el);
    expect(btn(oe.el, "Arm SL/TP/Trail")).toBeDefined();
    expect(oe.el.textContent).toContain(`Arm: ${BROWSER_ONLY}`);
  });

  it("is not offered for a short, a coin, or a rule that already fired", () => {
    for (const x of [{ side: "SHORT" }, { symbol: "BTC/USD" }, { state: "triggered" }] as Partial<QuasiRule>[]) {
      localStorage.clear();
      upsertQuasiRule(rule(x));
      const host = tab();
      expect(btn(host, "Delete")).toBeDefined();
      expect(btn(host, "Move to server")).toBeUndefined();
      host.remove();
    }
  });
});

describe("Alpaca live trading switched off with stops still on", () => {
  const A = row({ mode: "live" });
  const B = row({ id: 8, symbol: "WXYZ", mode: "live", status: "selling", qty: "0", selling: { kind: "stop", qty: "5", price: "9.50" } });
  let ahead = 0;
  let open: SentRow[] = [];
  let on = true;
  beforeEach(() => {
    [ahead, open, on] = [0, [A, B], true];
    const now = Date.now.bind(Date);
    vi.spyOn(Date, "now").mockImplementation(() => now() + ahead);
    answers["GET /api/alpaca/live/trading"] = () => ({ on, keys: true, cap: 500, cap_default: 500, src: "x" });
    answers["POST /api/alpaca/live/trading"] = () => ((on = false), { saved: true, on: false, working: 0, sending: 0, exits: open });
    answers["GET /api/alpaca/live/exits"] = () => ({ on: true, open });
    answers["POST /api/alpaca/exits/off-all"] = (b) => {
      const ended = b.ids.filter((id: number) => id === 7);
      open = open.filter((r) => !ended.includes(r.id));
      return { ended, left: open };
    };
  });
  afterEach(() => {
    document.body.replaceChildren();
    vi.restoreAllMocks();
  });
  const panel = async () => {
    const el = alpacaLivePanel();
    document.body.append(el);
    await settle();
    return el;
  };
  const rows = (el: ParentNode) => [...el.querySelectorAll(".xl-row strong")].map((x) => x.textContent);

  it("names each with its prices, and Turn off all ends exactly those", async () => {
    const el = await panel();
    expect(el.querySelector<HTMLElement>(".xl-left")!.hidden).toBe(true);
    (el.querySelector("button.onoff") as HTMLButtonElement).click();
    await settle();
    expect(rows(el)).toEqual(["Stop 9.60 · 100 ABCD", "Stop 9.60 · 5 WXYZ"]);
    expect(el.textContent).toContain("These 2 LIVE stops are still on: your server still sells them with live trading off.");
    // Just come under the finger: nothing is ended by that tap.
    btn(el, "Turn off all").click();
    await settle();
    expect(posts("/api/alpaca/exits/off-all")).toEqual([]);
    ahead += 1500;
    btn(el, "Turn off all").click();
    await settle();
    expect(posts("/api/alpaca/exits/off-all")).toEqual([{ mode: "live", ids: [7, 8] }]);
    expect(el.textContent).toContain("Off: ABCD. Nothing sells it for you now.");
    expect(el.textContent).toContain("WXYZ is selling: Stop selling ends that.");
    expect(rows(el)).toEqual(["Stop 9.60 · 5 WXYZ"]);
  });

  it("keeps them listed while it is off, each with Sell now and Remove; on, the tickets have them", async () => {
    on = false;
    const el = await panel();
    ahead += 1500;
    expect(rows(el)).toEqual(["Stop 9.60 · 100 ABCD", "Stop 9.60 · 5 WXYZ"]);
    answers["POST /api/alpaca/exits/sell-now"] = () => ({ exit: { ...A, status: "selling" } });
    btn(el, "Sell now").click();
    btn(el, "Yes, sell").click();
    await settle();
    expect(posts("/api/alpaca/exits/sell-now")).toEqual([{ id: 7, version: 3 }]);
    document.body.replaceChildren();
    on = true;
    expect((await panel()).querySelector<HTMLElement>(".xl-left")!.hidden).toBe(true);
  });

  it("a list that cannot be read is never said as none", async () => {
    on = false;
    answers["GET /api/alpaca/live/exits"] = () => ({ error: "The database is locked" });
    const el = await panel();
    expect(el.querySelector(".xl-left")!.textContent).toContain("LIVE stops could not be read: The database is locked. Some may still be on, and would still sell.");
    answers["GET /api/alpaca/live/exits"] = () => ({ on: true, open: [] });
    btn(el, "Try again").click();
    await settle();
    expect(el.querySelector<HTMLElement>(".xl-left")!.hidden).toBe(true);
  });
});
