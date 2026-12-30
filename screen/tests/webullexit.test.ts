import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { webullLivePanel, webullTicketPage, webullTradingSwitch } from "../src/pages/webullticket";
import { quickTradePanel } from "../src/panels/quicktrade";
import { setActiveBroker } from "../src/activeBroker";
import { EXIT_UNSAID, orderNotices } from "../src/orderreq";
import { EXIT_PLANNED, EXIT_UNREAD } from "../src/exitrow";
import type { ExitPlan, SentRow } from "../src/exitapi";
import { fillFor } from "./fill";

const PLAN: ExitPlan = { stop: { kind: "pct", value: "2" }, target: { kind: "pct", value: "4" }, sale: "market", no_lower: null, floor_pct: 10 };
const SAID = { on: true, stop_about: "9.80", target_about: "10.40", floor: "8.82", joins: null, words: ["Stop 9.80: about $20.00 lost on 100.", "Target 10.40: about $40.00 made on 100."] };
const row = (x: Partial<SentRow> = {}): SentRow => ({
  id: 7, mode: "paper", account: "wb-cash-1", symbol: "ABCD", status: "on", version: 3, qty: "100", entry: "10.00", stop: { kind: "price", value: "9.60", price: "9.60" }, target: null,
  sale: "market", no_lower: null, floor: "8.64", watch: "yes", watch_words: "Watched by your server", checked_at: null, bid: "9.95", src: null, selling: null, words: "On.", since: "2026-01-02T15:00:00Z", ...x,
});
const ACCOUNTS = [
  { account_id: "wb-cash-1", account_type: "CASH", label: "CASH · ****1111" },
  { account_id: "wb-cash-2", account_type: "CASH", label: "CASH · ****3333" },
];
const ONE = "CASH · ****1111 (…\u2060sh-1)";
const TWO = "CASH · ****3333 (…\u2060sh-2)";
const MARGIN = { account_id: "wb-margin-1", account_type: "MARGIN", label: "MARGIN · ****2222" };
const THREE = "MARGIN · ****2222 (…\u2060in-1)";

let calls: { method: string; path: string; body: any }[] = [];
let answers: Record<string, (b: any, q: URLSearchParams) => any> = {};
const settle = async () => {
  for (let i = 0; i < 15; i++) await new Promise((r) => setTimeout(r, 0));
};
/** A ticket read of the account asked for; the first one where none is. */
const view = (mode: "paper" | "live", x: any = {}, q?: URLSearchParams) => {
  const a = ACCOUNTS.find((z) => z.account_id === q?.get("account_id")) ?? ACCOUNTS[0];
  return { on: true, live: mode === "live", picker: true, accounts: ACCOUNTS, positions: [], positions_fresh: true, orders: [], account: { ...a, buying_power: 50000, cash: 50000, src: "w" }, exits: [], ...(mode === "live" ? { exits_live_on: true, cap: 5000 } : {}), ...x };
};
const stops: (() => void)[] = [];

beforeEach(() => {
  localStorage.clear();
  calls = [];
  answers = {
    "GET /api/webull/ticket": (_, q) => view("paper", {}, q),
    "GET /api/webull/live/ticket": (_, q) => view("live", {}, q),
    "GET /api/webull/trading": () => ({ on: true }),
    "GET /api/webull/live/trading": () => ({ on: true, keys: true, cap: 5000 }),
    "GET /api/setup/exit-preset": () => ({ plan: PLAN, saved_at: null }),
    "GET /api/setup/ticket-guards": () => ({ stop_required: true, no_avg_down: false, default_risk_dollars: "50", default_stop_offset: "0.50" }),
    "POST /api/webull/preview": (b) => ({ ref: "r1", facts: ["About $1,000.00."], ...(b.exit ? { exit: SAID } : {}) }),
    "POST /api/webull/live/preview": (b) => ({ ref: "L1", facts: ["About $1,000.00."], ...(b.exit ? { exit: SAID } : {}) }),
    "POST /api/webull/end": () => ({ ok: true }),
    "POST /api/webull/live/end": () => ({ ok: true }),
  };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const [bare, q] = path.split("?");
    const f = answers[`${method} ${bare}`];
    if (!f) return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    const a = await f(body, new URLSearchParams(q));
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

type Mode = "paper" | "live";
async function f3(mode: Mode) {
  const box = document.createElement("div");
  document.body.append(box);
  await webullTicketPage(box, { mode });
  await settle();
  return box;
}
async function quick(mode: Mode) {
  setActiveBroker("webull", { syncChart: false });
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
const form = (box: ParentNode) => box.querySelector("form.wb-form") as HTMLFormElement;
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
const api = (mode: Mode) => (mode === "live" ? "/api/webull/live" : "/api/webull");
function fill(box: ParentNode) {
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
/** A buy as the ticket sent it before it had stops. */
const PLAIN = { symbol: "ABCD", side: "buy", order_type: "limit", qty: "100", limit_price: "10", account_id: "wb-cash-1" };

describe.each([["F3", f3, "paper"], ["F3", f3, "live"], ["Quick Trade", quick, "paper"], ["Quick Trade", quick, "live"]] as const)("Webull's stop and target on %s", (_, open, mode) => {
  const PV = `${api(mode)}/preview`;

  it(`${mode}: fills from the usual setup shared with Alpaca, goes with the Preview, and its words come first`, async () => {
    const box = await open(mode);
    fill(box);
    expect(box.querySelector(".xr")!.textContent).toContain("Stop 2%");
    expect(box.querySelector(".xr")!.textContent).toContain("about $9.80");
    await preview(box);
    // One stop on the ticket: the planned one does not go.
    expect(posts(PV)).toEqual([{ ...PLAIN, exit: PLAN }]);
    const words = form(box).parentElement!.textContent!;
    expect(words.indexOf(SAID.words[0])).toBeGreaterThan(-1);
    expect(words.indexOf(SAID.words[0])).toBeLessThan(words.indexOf("About $1,000.00."));
    expect(sendBtn(box).disabled).toBe(false);
  });

  it(`${mode}: with no stop chosen the body is what it was before there was a row`, async () => {
    for (const how of ["×", "none saved", "not read"]) {
      answers["GET /api/setup/exit-preset"] = () => (how === "not read" ? { error: "down" } : { plan: how === "none saved" ? null : PLAN, saved_at: null });
      calls = [];
      const box = await open(mode);
      fill(box);
      if (how === "×") takeOff(box);
      await preview(box);
      expect(posts(PV), how).toEqual([{ ...PLAIN, stop_price: "9.50" }]);
      expect(sendBtn(box).disabled, how).toBe(false);
      expect(box.textContent!.includes(EXIT_UNREAD), how).toBe(how === "not read");
      for (const s of stops.splice(0)) s();
      document.body.replaceChildren();
    }
  });

  it(`${mode}: a SELL and a coin ask for none`, async () => {
    answers[`GET ${api(mode)}/ticket`] = (_, q) => view(mode, { crypto_on: true, positions: [{ symbol: "ABCD", qty: "100", free: "100", avg_cost: "10", src: "p" }] }, q);
    const box = await open(mode);
    fill(box);
    (form(box).querySelector('input[name="side"][value="sell"]') as HTMLInputElement).click();
    type(box, "qty", "100");
    expect(box.querySelector(".xr")!.classList.contains("xr-away")).toBe(true);
    await preview(box);
    // The planned stop of a sale is a note of the ticket's own, sent as ever.
    expect(posts(PV)).toEqual([{ ...PLAIN, side: "sell", stop_price: "10.50" }]);
    (form(box).querySelector('input[name="side"][value="buy"]') as HTMLInputElement).click();
    expect(box.querySelector(".xr")!.classList.contains("xr-away")).toBe(false);
    btn(box, "CRYPTO").click();
    await settle();
    expect(box.querySelector(".xr")!.classList.contains("xr-away")).toBe(true);
  });

  it(`${mode}: an answer that does not say it took the stop offers no Send`, async () => {
    answers[`POST ${PV}`] = () => ({ ref: "r1", facts: [] });
    const box = await open(mode);
    fill(box);
    await preview(box);
    expect(box.textContent).toContain(EXIT_UNSAID);
    expect(sendBtn(box).disabled).toBe(true);
  });

  it(`${mode}: an edit ends the held Preview, and the next one asks for the new stop`, async () => {
    const box = await open(mode);
    fill(box);
    await preview(box);
    btn(box, "Edit").click();
    set(box, "Stop value", "3");
    await settle();
    expect(sendBtn(box).disabled).toBe(true);
    expect(posts(`${api(mode)}/end`)).toHaveLength(1);
    await preview(box);
    expect(posts(PV)[1]).toEqual({ ...PLAIN, exit: { ...PLAN, stop: { kind: "pct", value: "3" } } });
  });
});

describe("Webull's stops on its ticket", () => {
  it("lists every account's stops, each with its account's name, and joins only the ticket's own", async () => {
    const both = [row(), row({ id: 8, account: "wb-cash-2", stop: { kind: "price", value: "9.10", price: "9.10" } }), row({ id: 9, symbol: "WXYZ" })];
    answers["GET /api/webull/ticket"] = (_, q) => view("paper", { exits: both }, q);
    const box = await f3("paper");
    type(box, "symbol", "ABCD");
    await settle();
    const shown = () => [...box.querySelectorAll(".xl-row strong")].map((x) => x.textContent);
    const all = [`Stop 9.60 · 100 ABCD · ${ONE}`, `Stop 9.10 · 100 ABCD · ${TWO}`];
    expect(shown()).toEqual(all);
    expect(box.querySelector(".xr")!.textContent).toContain("Stop at 9.60");
    const pick = [...form(box).querySelectorAll("select")].find((s) => [...s.options].some((o) => o.value === "wb-cash-2"))!;
    pick.value = "wb-cash-2";
    pick.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(shown()).toEqual(all);
    expect(box.querySelector(".xr")!.textContent).toContain("Stop at 9.10");
  });

  it.each([["F3", f3], ["Quick Trade", quick]] as const)("%s: with no picker, the MARGIN account's stop is there to sell and take off, and no buy joins it", async (_, open) => {
    answers["GET /api/webull/live/ticket"] = () => view("live", { picker: false, accounts: [ACCOUNTS[0], MARGIN], exits: [row({ id: 8, mode: "live", account: "wb-margin-1", qty: "40" })] });
    answers["POST /api/webull/exits/sell-now"] = () => ({ exit: row({ id: 8, mode: "live", account: "wb-margin-1", status: "selling" }) });
    const now = Date.now.bind(Date);
    const spy = vi.spyOn(Date, "now").mockImplementation(() => now());
    try {
      const box = await open("live");
      type(box, "symbol", "ABCD");
      await settle();
      expect((box.querySelector(".wb-acct") as HTMLElement).hidden).toBe(true);
      expect([...box.querySelectorAll(".xl-row strong")].map((x) => x.textContent)).toEqual([`Stop 9.60 · 40 ABCD · ${THREE}`]);
      expect(box.querySelector(".xr")!.textContent).toContain("Stop 2%");
      expect(box.querySelector(".xr")!.textContent).not.toContain("Stop at 9.60");
      expect(btn(box, "Remove").disabled).toBe(false);
      spy.mockImplementation(() => now() + 1500);
      btn(box, "Sell now").click();
      expect(box.querySelector(".xl-ask")!.textContent).toContain(`REAL MONEY. Sell 40 ABCD now from ${THREE}?`);
      btn(box, "Yes, sell").click();
      await settle();
      expect(posts("/api/webull/exits/sell-now")).toEqual([{ id: 8, version: 3 }]);
    } finally {
      spy.mockRestore();
    }
  });

  it("a stop that needs you says where its own shares are sold from: this ticket's SELL is the account shown's", async () => {
    const needs = (id: number, account: string) => row({ id, account, mode: "live", status: "needs_you", words: "Cannot sell.", watch_words: "" });
    const said = async (x: any) => {
      answers["GET /api/webull/live/ticket"] = (_, q) => view("live", x, q);
      document.body.replaceChildren();
      const box = await f3("live");
      type(box, "symbol", "ABCD");
      await settle();
      return [...box.querySelectorAll(".xl-words span")].map((s) => s.textContent);
    };
    const own = "Cannot sell. To sell now, use SELL on the ticket.";
    expect(await said({ picker: false, accounts: [ACCOUNTS[0], MARGIN], exits: [needs(7, "wb-cash-1"), needs(8, "wb-margin-1")] })).toEqual([own, "Cannot sell. SELL here is for another account. To sell now, use Webull's own app."]);
    expect(await said({ exits: [needs(7, "wb-cash-1"), needs(8, "wb-cash-2")] })).toEqual([own, `Cannot sell. SELL here is for another account. To sell now, pick ${TWO} first.`]);
  });

  it("Sell now names the account it sells from and goes to Webull's own server path", async () => {
    answers["GET /api/webull/ticket"] = (_, q) => view("paper", { exits: [row()] }, q);
    answers["POST /api/webull/exits/sell-now"] = () => ({ exit: row({ status: "selling" }) });
    const now = Date.now.bind(Date);
    const spy = vi.spyOn(Date, "now").mockImplementation(() => now());
    try {
      const box = await f3("paper");
      type(box, "symbol", "ABCD");
      await settle();
      spy.mockImplementation(() => now() + 1500);
      btn(box, "Sell now").click();
      expect(box.querySelector(".xl-ask")!.textContent).toContain(`Sell 100 ABCD now from ${ONE}?`);
      btn(box, "Yes, sell").click();
      await settle();
      expect(posts("/api/webull/exits/sell-now")).toEqual([{ id: 7, version: 3 }]);
      expect(calls.some((c) => c.path.startsWith("/api/alpaca/"))).toBe(false);
    } finally {
      spy.mockRestore();
    }
  });

  it("a LIVE login that has lapsed names no account: the row stays, in the server's words", async () => {
    const words = "Webull's LIVE login has run out: not watched until you sign in again. It goes on by itself then.";
    answers["GET /api/webull/live/ticket"] = () => view("live", { account: null, accounts: [], problem: "Sign in to Webull again.", exits: [row({ mode: "live", watch: "not_checked", watch_words: words })] });
    const box = await f3("live");
    type(box, "symbol", "ABCD");
    await settle();
    const l = box.querySelector(".xl-row")!;
    expect(l.textContent).toContain("Stop 9.60 · 100 ABCD");
    expect(l.textContent).toContain(words);
    expect(l.classList.contains("xl-warn")).toBe(true);
  });

  it("trading off, a row still open is listed, with where to sell from", async () => {
    answers["GET /api/webull/ticket"] = () => ({ on: false, live: false, orders: [], exits: [row({ status: "needs_you", words: "Webull refused the sale." })] });
    const box = await f3("paper");
    expect(box.querySelector(".xl-row")!.textContent).toContain("To sell now, turn Webull paper trading on and use SELL on the ticket.");
  });

  it("LIVE with the switch off, or not said, says planned only before the Preview and before Send", async () => {
    answers["POST /api/webull/live/preview"] = () => ({ ref: "L1", facts: [], exit: { ...SAID, on: false } });
    for (const off of [{ exits_live_on: false }, { exits_live_on: undefined }]) {
      answers["GET /api/webull/live/ticket"] = (_, q) => view("live", off, q);
      calls = [];
      const box = await f3("live");
      fill(box);
      expect(box.querySelector(".xr")!.textContent).toContain("Stop 2%planned $9.80Target 4%planned $10.40");
      await preview(box);
      expect(posts("/api/webull/live/preview")).toEqual([{ ...PLAIN, exit: PLAN }]);
      expect([...box.querySelectorAll(".warn")].map((x) => x.textContent)).toContain(EXIT_PLANNED);
      document.body.replaceChildren();
    }
  });

  it("an order a stop sent says so in the order list, and is read like any other", async () => {
    const words = "SELL 100 ABCD, LIMIT 9.55, DAY, Webull paper";
    answers["GET /api/webull/ticket"] = (_, q) =>
      view("paper", { orders: [{ id: 5, side: "sell", symbol: "ABCD", account_id: "wb-cash-1", live: false, words: `${words} · by your stop`, status: "sent", state: "SUBMITTED", working: true, filled_qty: "0", limit_price: "9.55", src: "s" }] }, q);
    const box = await f3("paper");
    expect(box.querySelector(".wb-own")!.textContent).toContain(`${words} · by your stop`);
    expect(btn(box.querySelector(".wb-own")!, "Cancel").disabled).toBe(false);
  });

  it("a sent buy starts the next one from the usual setup again", async () => {
    answers["POST /api/webull/send"] = () => ({ ok: true, status: "sent", words: "ok" });
    const box = await f3("paper");
    fill(box);
    takeOff(box);
    await preview(box);
    sendBtn(box).click();
    await settle();
    expect(posts("/api/webull/send")).toEqual([{ ref: "r1" }]);
    expect(box.querySelector(".xr")!.textContent).toContain("Stop 2%");
  });
});

describe.each(["paper", "live"] as const)("Webull %s trading switched off", (mode) => {
  const PATH = `${api(mode)}/trading`;
  const on = row({ mode });
  const other = row({ id: 8, mode, account: "wb-cash-2", symbol: "WXYZ" });
  const selling = row({ id: 9, mode, symbol: "SOLD", status: "selling", selling: { kind: "stop", qty: "60", price: "9.70" } });
  // The paper list comes with its accounts' names, the LIVE one with their ends only.
  const [first, second] = mode === "paper" ? [ONE, TWO] : ["…\u2060sh-1", "…\u2060sh-2"];
  let open: SentRow[] = [];
  let state = true;
  let post: (b: any) => any;
  beforeEach(() => {
    [open, state] = [[on, other], true];
    post = (b) => {
      state = false;
      return { saved: true, on: false, ...(b.ids ? { ended: b.ids, left: open.filter((r) => !b.ids.includes(r.id)) } : {}) };
    };
    answers[`GET ${PATH}`] = () => ({ on: state, keys: true, cap: 500, cap_default: 500, src: "x" });
    answers[`POST ${PATH}`] = (b) => post(b);
    answers["GET /api/webull/ticket"] = () => view("paper", { exits: open });
    answers["GET /api/webull/live/exits"] = () => ({ on: true, open });
  });
  async function panel() {
    const el = mode === "live" ? webullLivePanel() : webullTradingSwitch();
    document.body.append(el);
    await settle();
    return el;
  }
  const flip = async (el: HTMLElement) => {
    (el.querySelector('[role="switch"], button.onoff') as HTMLButtonElement).click();
    await settle();
  };
  const ask = (el: HTMLElement) => el.querySelector<HTMLElement>(".xl-ask")!;

  it("names the stops that are on, asks once, and says which ended", async () => {
    open = [on, other, selling];
    const el = await panel();
    await flip(el);
    expect(posts(PATH)).toEqual([]);
    expect(ask(el).hidden).toBe(false);
    const items = [...ask(el).querySelectorAll("li")].map((x) => x.textContent);
    expect(items).toEqual([`Stop 9.60 · 100 ABCD · ${first}`, `Stop 9.60 · 100 WXYZ · ${second}`, `60 SOLD at 9.70 · ${first}`]);
    expect(ask(el).textContent).toContain("This ends these 2 stops.");
    expect(ask(el).textContent).toContain("Selling now. This open sale is cancelled at Webull first.");
    btn(el, "Turn off").click();
    await settle();
    expect(posts(PATH)).toEqual([{ on: false, ids: [7, 8, 9] }]);
    expect(el.textContent).toContain(`Ended: ABCD · ${first}, WXYZ · ${second}, SOLD · ${first}. Nothing sells them for you now.`);
    expect(el.textContent).not.toContain("Still selling");
  });

  it("one stock with a stop in two accounts is named with each", async () => {
    open = [on, { ...other, symbol: "ABCD" }];
    const el = await panel();
    await flip(el);
    btn(el, "Turn off").click();
    await settle();
    expect(el.textContent).toContain(`Ended: ABCD · ${first}, ABCD · ${second}. Nothing sells them for you now.`);
  });

  it("a sale whose cancel Webull did not confirm is said to be selling still", async () => {
    open = [on, selling];
    const el = await panel();
    await flip(el);
    post = () => ((state = false), { saved: true, on: false, ended: [7], left: [selling] });
    btn(el, "Turn off").click();
    await settle();
    expect(el.textContent).toContain(`Ended: ABCD · ${first}. Nothing sells it for you now.`);
    expect(el.textContent).toContain(`Still selling: 60 SOLD at 9.70 · ${first}.`);
  });

  it("a stop that sold as the switch went off is told as sold, not as ended", async () => {
    open = [on, other, selling];
    const el = await panel();
    await flip(el);
    post = () => ((state = false), { saved: true, on: false, ended: [7, 8, 9], left: [], sold: [
      { id: 9, symbol: "SOLD", account: "wb-cash-1", qty: "60", price: "9.70", left: "0", words: "x" },
      { id: 8, symbol: "WXYZ", account: "wb-cash-2", qty: "4", price: null, left: "6", words: "x" },
    ] });
    btn(el, "Turn off").click();
    await settle();
    expect(el.textContent).toContain(`Sold: 60 SOLD at 9.70 · ${first}; 4 WXYZ · 6 left · ${second}. Nothing sells what is left for you now.`);
    expect(el.textContent).toContain(`Ended: ABCD · ${first}. Nothing sells it for you now.`);
  });

  it("Keep on changes nothing", async () => {
    const el = await panel();
    await flip(el);
    btn(el, "Keep on").click();
    await settle();
    expect([ask(el).hidden, posts(PATH)]).toEqual([true, []]);
  });

  it("with no stop on it goes off as it did before, with the same body and no question", async () => {
    open = [];
    const el = await panel();
    await flip(el);
    expect(posts(PATH)).toEqual([{ on: false }]);
    expect(el.textContent).not.toContain("Ended");
    expect(el.textContent).not.toContain("could not be read");
  });

  it("a list that cannot be read keeps nothing on: the server names them, or it says so", async () => {
    const down = () => ({ error: "The database is locked" });
    if (mode === "live") answers["GET /api/webull/live/exits"] = down;
    else answers["GET /api/webull/ticket"] = down;
    const first = post;
    post = (b) => (b.ids ? first(b) : { saved: false, on: true, exits: open });
    const el = await panel();
    await flip(el);
    expect(posts(PATH)).toEqual([{ on: false }]);
    expect(ask(el).textContent).toContain("ABCD");
    btn(el, "Turn off").click();
    await settle();
    expect(posts(PATH)[1]).toEqual({ on: false, ids: [7, 8] });
    document.body.replaceChildren();
    state = true;
    post = first;
    const old = await panel();
    await flip(old);
    expect(old.textContent).toContain("The stops that were on could not be read: look at them on the ticket.");
  });

  it("a refusal leaves it on and says why", async () => {
    post = () => ({ error: "ABCD changed: look again." });
    const el = await panel();
    await flip(el);
    btn(el, "Turn off").click();
    await settle();
    expect(el.textContent).toContain("ABCD changed: look again.");
    expect(el.textContent).not.toContain("Ended");
  });
});
