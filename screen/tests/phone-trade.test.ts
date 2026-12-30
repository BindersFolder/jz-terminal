import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const drawnAs = vi.hoisted(() => ({ size: "1m", tell: null as any }));
vi.mock("../src/chart", async () => {
  const api = await import("../src/api");
  return {
    sharedRead: (url: string) => api.get(url),
    schwabStatus: async () => ({ signed_in: true, offers: [], ext: true, offers_src: "", safe: true, phase: "regular" }),
    webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
    chartView: (o: any) => (drawnAs.tell = o.onState, { state: () => ({ size: drawnAs.size }), el: document.createElement("div"), menus: document.createElement("div"), show: async () => {}, dispose: () => {}, setMarks: () => {} }),
  };
});
vi.mock("../src/phone/welcome", () => ({ welcome: () => {} }));

import { phoneShell } from "../src/phone/shell";
import { leavePhone, phoneMode, phonePath, tabOf } from "../src/phone/mode";
import { KEPT } from "../src/daytrade/page";
import { checkTile, checkTileOf } from "../src/daytrade/tile";
import { LEAVE, onPage, orderNotices, SWITCH_UNREAD, UNCONFIRMED, WAIT_WHOLE } from "../src/orderreq";
import { pickSymbol, tradeView } from "../src/phone/trade";
import type { PhoneDo } from "../src/phone/views";
import { setServerPhase } from "../src/tradinghours";
import { setBusFactory } from "../src/windows";
import { styles, wins } from "./csswins";
import { fillFor } from "./fill";

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

type Call = { method: string; path: string; body: any };
let calls: Call[] = [];
let answers: Record<string, (b: any) => any> = {};
let turn: () => void = () => {};
let onSide = false;
let hidden = false;
const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
};
const LIVE = "/api/webull/live";
const went: string[] = [];

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  for (const n of orderNotices()?.querySelectorAll(".order-notice") ?? []) n.remove();
  document.body.innerHTML = "";
  calls = [];
  went.length = 0;
  onSide = hidden = false;
  answers = {
    "GET /api/daytrade": () => ({ on: true }),
    "GET /api/schwab/quote": () => ({ last: 12.4, bid: 12.3, ask: 12.5, net_pct: 5, high: 13, low: 12, src: "Schwab's quotes" }),
    "GET /api/setup/ticket-guards": () => ({ stop_required: false, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.20" }),
    [`GET ${LIVE}/trading`]: () => ({ on: true }),
    [`GET ${LIVE}/ticket`]: () => ({ on: true, live: true, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL", buying_power: 100000 }, positions: [{ symbol: "ABC", qty: "9", avg: "10", free: "9" }], positions_fresh: true, orders: [] }),
    [`POST ${LIVE}/preview`]: (b) => ({ ref: "W1", words: `${b.side} ${b.qty} ABC`, live: true, account_id: "WL" }),
    [`POST ${LIVE}/end`]: () => ({ ok: true }),
  };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const bare = path.split("?")[0];
    const f = answers[`${method} ${bare}`];
    if (!f) return new Response(JSON.stringify(bare.endsWith("/trading") ? { on: false } : { error: "no such endpoint" }), { status: bare.endsWith("/trading") ? 200 : 404 });
    return new Response(JSON.stringify(fillFor(method, path, await f(body), body)), { status: 200 });
  });
  vi.stubGlobal("matchMedia", (q: string) => ({ get matches() { return q.includes("landscape") && onSide; }, addEventListener: (_: string, f: () => void) => { if (q.includes("landscape")) turn = f; }, removeEventListener: () => {} }));
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  localStorage.setItem("phone.tile", JSON.stringify({ symbol: "ABC", bucket: "webull-live", account: "", unit: "dollars", type: "limit", session: "regular", size: "500", sizeAt: "webull-live|WL", chart: "15m" }));
});
afterEach(() => {
  endView();
  endView = () => {};
  vi.useRealTimers();
  window.dispatchEvent(new CustomEvent(LEAVE));
  delete (document as any).hidden;
  vi.unstubAllGlobals();
});

async function open(path = "/phone") {
  history.replaceState(null, "", path);
  const app = document.createElement("div");
  app.id = "app";
  document.body.append(app);
  phoneShell(app, { go: (p) => void went.push(p), logout: () => {}, pages: {} });
  await settle();
  return app;
}
let endView = () => {};
/** The Trade tab as a tap on a symbol in another tab opens it, with a side for its order sheet. */
async function tapped(symbol: string, side?: "buy" | "sell") {
  pickSymbol(symbol);
  const root = document.createElement("main");
  document.body.append(root);
  endView = tradeView(root, { go: (p: string) => void went.push(p) } as unknown as PhoneDo, side);
  await settle();
  return root;
}
const q = (sel: string) => document.querySelector(sel) as HTMLElement;
/** The lines a user can see: one in a shut sheet does not count. */
const seen = () => [...document.querySelectorAll("p")].filter((p) => onPage(p)).map((p) => p.textContent).join(" | ");
const fail = () => {
  throw new Error("down");
};
/** Only the page's own repeats are moved on: its reads keep their real time. */
const fakeRepeats = () => vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
async function after(ms: number) {
  vi.advanceTimersByTime(ms);
  await settle();
}
const sides = (sel: string) => [...document.querySelectorAll<HTMLElement>(`.dt-side-pick${sel}`)].map((b) => b.textContent);
const posts = (path: string) => calls.filter((c) => c.method === "POST" && c.path === path);
const sheet = () => q(".dt-sheet");
const send = () => q(".dt-send") as HTMLButtonElement;
async function preview(side: "buy" | "sell" = "buy") {
  q(`.ph-${side}`).click();
  q(`.dt-sheet .dt-${side}`).click();
  await settle();
  expect(send().hidden, q(".dt-out").textContent ?? "").toBe(false);
}

describe("the phone's Trade tab", () => {
  it("is the Day trade tile with the phone's bar sizes; the order form waits in its sheet", async () => {
    await open();
    expect(document.querySelectorAll(".dt-tile")).toHaveLength(1);
    expect([...document.querySelectorAll(".dt-csize button")].map((b) => `${b.textContent}${b.getAttribute("aria-pressed") === "true" ? "*" : ""}`)).toEqual(["1m", "5m", "15m*", "1h", "1D"]);
    expect(sheet().hidden).toBe(true);
    expect(q(".ph-last").textContent).toBe("12.40");
    expect(posts(`${LIVE}/preview`)).toHaveLength(0);
  });

  it("shows a halt in the order sheet, which covers the chart's own, and keeps the held Preview", async () => {
    let on = false;
    answers["GET /api/halts"] = () => ({ ...{ as_of: new Date(Date.now()).toISOString(), stale: false, cut: false, problem: "", src: "x", rows: [{ symbol: "ABC", halted_at: new Date(Date.now() - 60_000).toISOString(), resume_at: null, code: "LUDP", reason: "volatility pause" }] }, ...(on ? {} : { rows: [] }) });
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "performance"] });
    try {
      await open();
      await preview();
      const badge = () => sheet().querySelector<HTMLElement>(".dt-sheet-head .halt-badge")!;
      const btn = send();
      vi.advanceTimersByTime(1000);
      await settle();
      expect(badge().classList.contains("on")).toBe(false);
      on = true;
      vi.advanceTimersByTime(6000);
      await settle();
      expect(badge().hidden).toBe(false);
      expect(badge().textContent).toContain("HALTED");
      expect(send()).toBe(btn);
      expect(btn.hidden).toBe(false);
      expect(posts(`${LIVE}/end`)).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("the lit candle button is the size drawn, and a press on the size kept goes back to it", async () => {
    await open();
    const lit = () => [...document.querySelectorAll(".dt-csize button[aria-pressed=true]")].map((b) => b.textContent);
    expect(lit()).toEqual(["15m"]);
    drawnAs.size = "5m";
    const first = drawnAs.tell;
    first();
    expect(lit()).toEqual(["5m"]);
    [...document.querySelectorAll<HTMLButtonElement>(".dt-csize button")].find((b) => b.textContent === "15m")!.click();
    await settle();
    expect(lit()).toEqual(["15m"]);
    expect(drawnAs.tell).not.toBe(first);
  });

  it("keeps its own tile: Day trade's tiles are not changed, and take only their own bar sizes", async () => {
    localStorage.setItem(KEPT, "{\"layout\":2}");
    await open();
    (document.querySelectorAll(".dt-csize button")[3] as HTMLButtonElement).click();
    await settle();
    expect(JSON.parse(localStorage.getItem("phone.tile")!).chart).toBe("1h");
    expect(localStorage.getItem(KEPT)).toBe("{\"layout\":2}");
    expect(checkTile({ symbol: "ABC", chart: "1h" }).chart).toBe("1m");
    expect(checkTileOf(["1m", "1h"], { symbol: "ABC", chart: "1h" }).chart).toBe("1h");
  });

  it("Buy opens the sheet over the tabs, $500 previews 40 shares, and nothing is sent before Send", async () => {
    await open();
    await preview();
    expect(sheet().hidden).toBe(false);
    expect(sheet().dataset.side).toBe("buy");
    expect(q(".ph-nav").hasAttribute("inert")).toBe(true);
    expect(q(".ph-bs").hasAttribute("inert")).toBe(true);
    expect(posts(`${LIVE}/preview`)[0].body).toMatchObject({ side: "buy", qty: "40", order_type: "limit", limit_price: "12.50", account_id: "WL" });
    expect(calls.filter((c) => /\/(arm|send|confirm)$/.test(c.path))).toHaveLength(0);
  });

  it.each([
    ["the sheet is shut", () => q(".dt-sheet-x").click(), true],
    ["the other side is picked", () => q(".dt-side-pick.is-sell").click(), false],
    ["the phone is turned on its side", () => ((onSide = true), turn()), true],
    ["the phone locks or another app opens", () => ((hidden = true), document.dispatchEvent(new Event("visibilitychange"))), false],
    ["another tab is opened", () => window.dispatchEvent(new CustomEvent(LEAVE)), null],
    ["the page is put away", () => window.dispatchEvent(new Event("pagehide")), null],
  ] as Array<[string, () => void, boolean | null]>)("a held Preview ends when %s", async (_, act, shut) => {
    await open();
    await preview();
    const btn = send();
    act();
    await settle();
    expect(btn.hidden || !btn.isConnected || btn.disabled).toBe(true);
    expect(posts(`${LIVE}/end`).map((c) => c.body.ref)).toEqual(["W1"]);
    btn.click();
    await settle();
    expect(calls.filter((c) => /\/(arm|send|confirm)$/.test(c.path))).toHaveLength(0);
    if (shut !== null) expect(sheet().hidden).toBe(shut);
    if (shut !== false) expect(q(".ph-nav").hasAttribute("inert")).toBe(false);
  });

  it("the sheet stays open while a Send is on its way, and its answer is said there", async () => {
    let answer: (v: any) => void = () => {};
    answers[`POST ${LIVE}/arm`] = () => ({ armed: true });
    answers[`POST ${LIVE}/send`] = () => new Promise((r) => (answer = r));
    await open();
    await preview();
    send().click();
    await settle();
    expect(posts(`${LIVE}/send`)).toHaveLength(1);
    q(".dt-sheet-x").click();
    onSide = true;
    turn();
    expect(sheet().hidden).toBe(false);
    answer({ ok: true });
    await settle();
    expect(q(".dt-out").textContent).not.toBe("");
    q(".dt-sheet-x").click();
    expect(sheet().hidden).toBe(true);
    expect(posts(`${LIVE}/send`)).toHaveLength(1);
  });

  it("a page the browser brings back is drawn anew", async () => {
    await open();
    const was = q(".dt-tile");
    window.dispatchEvent(new Event("pagehide"));
    window.dispatchEvent(Object.assign(new Event("pageshow"), { persisted: true }));
    await settle();
    expect(q(".dt-tile")).not.toBe(was);
    await preview();
  });

  it("a link's symbol opens on the chart; one that is not a symbol is dropped", async () => {
    await open("/phone?symbol=lmno");
    expect(location.pathname + location.search).toBe("/phone");
    expect(q('.ph-chips [aria-pressed="true"]').textContent).toBe("LMNO");
    window.dispatchEvent(new CustomEvent(LEAVE));
    document.body.innerHTML = "";
    await open("/phone?symbol=%3Cb%3E");
    expect(q('.ph-chips [aria-pressed="true"]').textContent).toBe("LMNO");
  });

  it("says so when the day-trade screen is off, and shows no order form", async () => {
    answers["GET /api/daytrade"] = () => ({ on: false });
    const app = await open();
    expect(app.querySelector(".dt-tile")).toBeNull();
    expect(app.querySelector(".ph-buy")).toBeNull();
    expect(app.textContent).toContain("Setup");
  });
});

const PAPER = "GET /api/webull/trading";
const TURN = "Turn the phone upright to order";
const CLOSED = "The order form was closed: what was previewed is ended and was not sent.";
const nothingWent = () => expect(calls.filter((c) => /\/(send|confirm)$/.test(c.path))).toHaveLength(0);

describe("the chart under an open order sheet", () => {
  it("is not to be reached while the sheet is open, and the form still is", async () => {
    await open();
    const wrap = () => q(".dt-chartwrap").hasAttribute("inert");
    expect(wrap()).toBe(false);
    await preview();
    expect(wrap()).toBe(true);
    expect(onPage(q(".dt-order"))).toBe(true);
    q(".dt-sheet-x").click();
    expect(wrap()).toBe(false);
  });
});

describe("another account's switch, read once a minute", () => {
  beforeEach(fakeRepeats);

  it("not read: the sheet stays and says why the Preview ended; read again later, nothing more ends", async () => {
    await open();
    await preview();
    const was = q(".dt-tile");
    const good = answers[PAPER];
    answers[PAPER] = fail;
    await after(60_000);
    expect(q(".dt-tile")).toBe(was);
    expect(sheet().hidden).toBe(false);
    expect(seen()).toContain(SWITCH_UNREAD);
    expect(posts(`${LIVE}/end`).map((c) => c.body.ref)).toEqual(["W1"]);
    answers[`POST ${LIVE}/preview`] = (b) => ({ ref: "W2", words: `${b.side} ${b.qty} ABC`, live: true, account_id: "WL" });
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect(send().hidden).toBe(false);
    if (good) answers[PAPER] = good;
    else delete answers[PAPER];
    await after(60_000);
    expect(q(".dt-tile")).toBe(was);
    expect(sheet().hidden).toBe(false);
    expect(send().hidden).toBe(false);
    expect(posts(`${LIVE}/end`)).toHaveLength(1);
    nothingWent();
  });

  it("switched on: the account list has it, and the held Preview stays", async () => {
    await open();
    await preview();
    const list = () => [...q(".dt-acct").querySelectorAll("option")].map((x) => x.textContent);
    expect(list()).not.toContain("Webull paper");
    answers[PAPER] = () => ({ on: true });
    await after(60_000);
    expect(list()).toContain("Webull paper");
    expect(send().hidden).toBe(false);
    expect(send().disabled).toBe(false);
    expect(posts(`${LIVE}/end`)).toHaveLength(0);
  });
});

describe("the form's own switch changed, read once a minute", () => {
  beforeEach(fakeRepeats);

  it("the form is made again with its sheet open on the same side, says why, and holds no Preview", async () => {
    await open();
    await preview("sell");
    const was = q(".dt-tile");
    answers[`GET ${LIVE}/trading`] = () => ({ on: false });
    await after(60_000);
    expect(q(".dt-tile")).not.toBe(was);
    expect(sheet().hidden).toBe(false);
    expect(sheet().dataset.side).toBe("sell");
    expect(sides('[aria-pressed="true"]')).toEqual(["Sell"]);
    expect(q(".ph-nav").hasAttribute("inert")).toBe(true);
    expect(seen()).toContain("Webull LIVE is switched off now: this form was made again. What was previewed and not sent is ended.");
    expect(send().hidden).toBe(true);
    expect(posts(`${LIVE}/end`).map((c) => c.body.ref)).toEqual(["W1"]);
    answers[`GET ${LIVE}/trading`] = () => ({ on: true });
    await after(60_000);
    expect(seen()).toContain("Webull LIVE is switched on now: this form was made again.");
    expect(sheet().hidden).toBe(false);
    expect(sheet().dataset.side).toBe("sell");
    expect(send().hidden).toBe(true);
    expect(posts(`${LIVE}/preview`)).toHaveLength(1);
    nothingWent();
  });

  it("the whole screen read as off: it says so, and that the Preview is ended", async () => {
    await open();
    await preview();
    delete answers["GET /api/daytrade"];
    await after(60_000);
    expect(q(".dt-tile")).toBeNull();
    expect(seen()).toContain("The day-trade screen is off: switch it on in Setup. What was previewed is ended: it was not sent.");
    expect(posts(`${LIVE}/end`).map((c) => c.body.ref)).toEqual(["W1"]);
    nothingWent();
  });

  it("with the sheet shut, it stays shut", async () => {
    await open();
    answers[`GET ${LIVE}/trading`] = () => ({ on: false });
    await after(60_000);
    expect(sheet().hidden).toBe(true);
    expect(q(".ph-nav").hasAttribute("inert")).toBe(false);
  });
});

describe("the first read of the Trade tab", () => {
  const gates = () => calls.filter((c) => c.path === "/api/daytrade").length;
  const good = () => (answers["GET /api/daytrade"] = () => ({ on: true }));
  beforeEach(() => {
    fakeRepeats();
    answers["GET /api/daytrade"] = fail;
  });

  it("failed: it says so and reads again by itself every few seconds until it is read", async () => {
    await open();
    expect(seen()).toContain("could not be read");
    expect(gates()).toBe(1);
    await after(5000);
    expect(gates()).toBe(2);
    const btn = [...document.querySelectorAll("button")].find((b) => b.textContent === "Try again")!;
    await after(5000);
    expect(btn.isConnected).toBe(true);
    good();
    await after(5000);
    expect(q(".dt-tile")).not.toBeNull();
    expect(btn.isConnected).toBe(false);
    const n = gates();
    await after(20_000);
    expect(gates()).toBe(n);
    await preview();
  });

  it("failed: Try again reads it at once", async () => {
    await open();
    good();
    [...document.querySelectorAll("button")].find((b) => b.textContent === "Try again")!.click();
    await settle();
    expect(q(".dt-tile")).not.toBeNull();
  });

  it("failed: not read while the phone is locked, and at once when it is unlocked", async () => {
    await open();
    hidden = true;
    document.dispatchEvent(new Event("visibilitychange"));
    const n = gates();
    await after(20_000);
    expect(gates()).toBe(n);
    good();
    hidden = false;
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(q(".dt-tile")).not.toBeNull();
  });

  it("not answered yet: it says so, and an unlock asks anew without waiting for the old read", async () => {
    answers["GET /api/daytrade"] = () => new Promise(() => {});
    await open();
    expect(seen()).toContain("Reading");
    good();
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(document.querySelectorAll(".dt-tile")).toHaveLength(1);
  });

  it("read as off, or not there: said once and not asked again", async () => {
    for (const off of [() => (answers["GET /api/daytrade"] = () => ({ on: false })), () => void delete answers["GET /api/daytrade"]]) {
      off();
      await open();
      expect(seen()).toContain("The day-trade screen is off");
      const n = gates();
      await after(20_000);
      document.dispatchEvent(new Event("visibilitychange"));
      await settle();
      expect(gates()).toBe(n);
      window.dispatchEvent(new CustomEvent(LEAVE));
      document.body.innerHTML = "";
    }
  });

  it("failed, and the tab left: it is not read again", async () => {
    await open();
    window.dispatchEvent(new CustomEvent(LEAVE));
    const n = gates();
    await after(20_000);
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(gates()).toBe(n);
  });
});

describe("a symbol tapped in another tab", () => {
  it("opens its own order sheet though the browser keeps nothing, and is used once", async () => {
    const full = vi.spyOn(Storage.prototype, "setItem").mockImplementation(fail);
    try {
      await tapped("LMNO", "buy");
      expect(sheet().hidden).toBe(false);
      expect(q(".dt-sheet-name").textContent).toMatch(/^LMNO\b/);
      endView();
      document.body.innerHTML = "";
      endView = tradeView(document.body.appendChild(document.createElement("main")), {} as PhoneDo, "buy");
      await settle();
      // No symbol was tapped for this one: no sheet opens for the one kept.
      expect(sheet().hidden).toBe(true);
    } finally {
      full.mockRestore();
    }
  });
});

describe("the phone on its side", () => {
  const upright = () => ((onSide = false), turn());

  it("opens no order sheet from another tab: it says to turn the phone, and opens it then for that side", async () => {
    onSide = true;
    await tapped("LMNO", "sell");
    expect(sheet().hidden).toBe(true);
    expect(seen()).toContain(TURN);
    upright();
    expect(sheet().hidden).toBe(false);
    expect(sheet().dataset.side).toBe("sell");
    expect(seen()).not.toContain(TURN);
    onSide = true;
    turn();
    expect(sheet().hidden).toBe(true);
    upright();
    expect(sheet().hidden).toBe(true);
  });

  it.each([
    ["another symbol is shown", () => q('.ph-chips [data-symbol="WXYZ"]').click()],
    ["the phone was locked", () => ((hidden = true), document.dispatchEvent(new Event("visibilitychange")), (hidden = false), document.dispatchEvent(new Event("visibilitychange")))],
    ["the tab was left", () => endView()],
  ] as Array<[string, () => void]>)("turned upright after %s, it opens nothing by itself", async (_, act) => {
    localStorage.setItem("phone.symbols", '["WXYZ"]');
    onSide = true;
    await tapped("LMNO", "buy");
    act();
    await settle();
    upright();
    await settle();
    expect(sheet().hidden).toBe(true);
    expect(seen()).not.toContain(TURN);
  });
});

describe("a held order dropped with its sheet", () => {
  const shut: Array<[string, () => void]> = [
    ["the sheet is shut", () => q(".dt-sheet-x").click()],
    ["the phone is turned on its side", () => ((onSide = true), turn())],
  ];

  it.each(shut)("says so in sight when %s", async (_, act) => {
    await open();
    await preview();
    act();
    expect(sheet().hidden).toBe(true);
    expect(seen()).toContain(CLOSED);
    onSide = false;
    turn();
    expect(sheet().hidden).toBe(true);
    expect(seen()).toContain(CLOSED);
    q(".ph-buy").click();
    expect(q(".ph-says").hidden).toBe(true);
  });

  it.each(shut)("a Send already answered: it never says that nothing was sent when %s", async (_, act) => {
    answers[`POST ${LIVE}/arm`] = () => ({ armed: true });
    answers[`POST ${LIVE}/send`] = () => ({ ok: true, status: "sent", words: "The order is accepted." });
    await open();
    await preview();
    send().click();
    await settle();
    expect(posts(`${LIVE}/send`)).toHaveLength(1);
    expect(q(".dt-out").textContent).toContain("The order is accepted.");
    act();
    await settle();
    expect(sheet().hidden).toBe(true);
    expect(seen()).not.toMatch(/not sent|nothing was sent/);
  });

  it.each(shut)("Send tapped and its order check on its way: a notice names the order when %s", async (_, act) => {
    let answer: (v: any) => void = () => {};
    answers[`POST ${LIVE}/arm`] = () => new Promise((r) => (answer = r));
    await open();
    await preview();
    send().click();
    await settle();
    act();
    answer({ armed: true });
    await settle();
    nothingWent();
    expect(orderNotices()?.textContent).toContain("BUY 40 ABC, LIMIT 12.50, Webull LIVE");
    expect(orderNotices()?.textContent).toContain("nothing was sent");
  });

  it("says nothing when nothing was held", async () => {
    await open();
    q(".ph-buy").click();
    q(".dt-sheet-x").click();
    expect(seen()).not.toContain(CLOSED);
  });

  it.each([...shut, ["the tab is left", () => window.dispatchEvent(new CustomEvent(LEAVE))]] as Array<[string, () => void]>)("Send tapped and its last check on its way: a notice names the order when %s", async (_, act) => {
    let answer: (v: any) => void = () => {};
    answers[`POST ${LIVE}/arm`] = () => ({ armed: true });
    await open();
    await preview();
    answers[`GET ${LIVE}/trading`] = () => new Promise((r) => (answer = r));
    send().click();
    await settle();
    expect(posts(`${LIVE}/arm`)).toHaveLength(1);
    act();
    answer({ on: true });
    await settle();
    nothingWent();
    expect(orderNotices()?.textContent).toContain("BUY 40 ABC, LIMIT 12.50, Webull LIVE");
    expect(orderNotices()?.textContent).toContain("The order form was closed before the order was sent: nothing was sent.");
  });

  it("Send tapped and the other side picked in its last check: said in the sheet, with no notice", async () => {
    let answer: (v: any) => void = () => {};
    answers[`POST ${LIVE}/arm`] = () => ({ armed: true });
    await open();
    await preview();
    answers[`GET ${LIVE}/trading`] = () => new Promise((r) => (answer = r));
    send().click();
    await settle();
    q(".dt-side-pick.is-sell").click();
    answer({ on: true });
    await settle();
    nothingWent();
    expect(q(".dt-out").textContent).toContain("Changed: preview again.");
    expect(orderNotices()).toBeNull();
  });
});

describe("Send waiting for a whole read", () => {
  it("says why at the top of the Preview's words, scrolled into view", async () => {
    fakeRepeats();
    await open();
    await preview();
    const out = q(".dt-out");
    const first = out.firstElementChild!;
    out.scrollTop = 60;
    answers[`GET ${LIVE}/ticket`] = fail;
    await after(10_000);
    expect(send().hidden).toBe(false);
    expect(send().disabled).toBe(true);
    expect(out.firstElementChild!.textContent).toContain(WAIT_WHOLE);
    expect(out.scrollTop).toBe(0);
    expect(out.children[1]).toBe(first);
    expect(out.querySelectorAll(".note")).toHaveLength(1);
    expect(posts(`${LIVE}/end`)).toHaveLength(0);
  });
});

const OWN = `GET ${LIVE}/trading`;
const locks = (on: boolean) => ((hidden = on), document.dispatchEvent(new Event("visibilitychange")));
const notices = () => [...(orderNotices()?.querySelectorAll(".order-notice") ?? [])].map((n) => n.textContent ?? "");

describe("the form's own switch, not read", () => {
  const reads = () => calls.filter((c) => c.path === `${LIVE}/trading`).length;
  const on = () => (answers[OWN] = () => ({ on: true }));
  beforeEach(() => {
    fakeRepeats();
    answers[OWN] = fail;
  });

  it("when the tab opens: read again every few seconds until it is, then once a minute", async () => {
    await open();
    expect(q(".dt-close")).toBeNull();
    q(".ph-buy").click();
    expect(seen()).toContain("Webull LIVE's switch could not be read: it is read again every few seconds.");
    on();
    await after(5000);
    expect(q(".dt-close")).not.toBeNull();
    const n = reads();
    await after(20_000);
    expect(reads()).toBe(n);
    await after(40_000);
    expect(reads()).toBe(n + 1);
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect(send().hidden).toBe(false);
  });

  it("not read while the phone is locked, and at once when it is unlocked", async () => {
    await open();
    locks(true);
    const n = reads();
    await after(20_000);
    expect(reads()).toBe(n);
    on();
    locks(false);
    await settle();
    expect(q(".dt-close")).not.toBeNull();
  });

  it("one read at a time: a slow one is waited for", async () => {
    await open();
    let answer = (_: any) => {};
    answers[OWN] = () => new Promise((r) => (answer = r));
    const n = reads();
    for (let i = 0; i < 4; i++) await after(5000);
    locks(false);
    await settle();
    expect(reads()).toBe(n + 1);
    // Left open, the read runs out seconds later and takes a later test's right to act away.
    answer({ on: true });
    await settle();
  });

  it("once the form is there: Close is back without waiting for the minute", async () => {
    on();
    await open();
    answers[OWN] = fail;
    await after(60_000);
    expect(q(".dt-close")).toBeNull();
    on();
    await after(5000);
    await after(10_000);
    expect(q(".dt-close")).not.toBeNull();
  });

  it("read as on after all: it says so, not that it was switched on, and names no Preview", async () => {
    await open();
    q(".ph-buy").click();
    on();
    await after(60_000);
    expect(sheet().hidden).toBe(false);
    expect(seen()).toContain("Webull LIVE is read as on again: this form was made again.");
    expect(seen()).not.toMatch(/switched on|previewed/);
  });
});

describe("a form made again, or gone: a Preview is named only if there was one", () => {
  const GONE = "The day-trade screen is off: switch it on in Setup.";
  beforeEach(fakeRepeats);

  it("switched off and on again: names no Preview", async () => {
    await open();
    q(".ph-buy").click();
    for (const [now, words] of [[false, "off"], [true, "on"]] as const) {
      answers[OWN] = () => ({ on: now });
      await after(60_000);
      expect(seen()).toContain(`Webull LIVE is switched ${words} now: this form was made again.`);
      expect(seen()).not.toContain("previewed");
    }
  });

  it("a Preview ended by its account going off: still said when the form is made yet again, or the screen goes", async () => {
    await open();
    await preview();
    answers[OWN] = () => ({ on: false });
    for (let i = 0; i < 3; i++) {
      await after(60_000);
      expect(seen()).toContain("Webull LIVE is switched off now: this form was made again. What was previewed and not sent is ended.");
    }
    delete answers["GET /api/daytrade"];
    await after(60_000);
    expect(seen()).toContain(`${GONE} What was previewed is ended: it was not sent.`);
  });

  it("the screen found gone by the first tap on Preview: it says only that", async () => {
    await open();
    q(".ph-buy").click();
    delete answers["GET /api/daytrade"];
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect(q(".dt-tile")).toBeNull();
    expect(seen()).toContain(GONE);
    expect(seen()).not.toContain("previewed");
    expect(posts(`${LIVE}/preview`)).toHaveLength(0);
  });

  it("the screen found gone by a tap that ended a held Preview: it says that one is ended", async () => {
    await open();
    await preview();
    delete answers["GET /api/daytrade"];
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect(seen()).toContain(`${GONE} What was previewed is ended: it was not sent.`);
    expect(posts(`${LIVE}/end`).map((c) => c.body.ref)).toEqual(["W1"]);
  });

  it("the screen found gone with a Preview asked for: it says that one is ended", async () => {
    await open();
    answers[`POST ${LIVE}/preview`] = () => new Promise(() => {});
    q(".ph-buy").click();
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect(posts(`${LIVE}/preview`)).toHaveLength(1);
    delete answers["GET /api/daytrade"];
    await after(60_000);
    expect(seen()).toContain(`${GONE} What was previewed is ended: it was not sent.`);
  });

  it("the screen found gone with a Send on its way: it never says that it was not sent", async () => {
    answers[`POST ${LIVE}/arm`] = () => ({ armed: true });
    answers[`POST ${LIVE}/send`] = () => new Promise(() => {});
    await open();
    await preview();
    send().click();
    await settle();
    expect(posts(`${LIVE}/send`)).toHaveLength(1);
    delete answers["GET /api/daytrade"];
    await after(60_000);
    expect(seen()).toContain(GONE);
    expect(seen()).not.toContain("not sent");
    expect(notices()).toHaveLength(1);
    expect(notices()[0]).toContain("A Send was on its way");
  });
});

describe("the Trade tab left with a Preview", () => {
  const LEFT = "The page was left: what was previewed is ended and was not sent.";
  const leave = () => window.dispatchEvent(new CustomEvent(LEAVE));

  it.each([
    ["another tab is opened", leave],
    ["the page is put away", () => window.dispatchEvent(new Event("pagehide"))],
  ] as Array<[string, () => void]>)("held: one notice names the order and says it is ended when %s", async (_, act) => {
    await open();
    await preview();
    act();
    await settle();
    expect(notices()).toHaveLength(1);
    expect(notices()[0]).toContain("BUY 40 ABC, LIMIT 12.50, Webull LIVE");
    expect(notices()[0]).toContain(LEFT);
    expect(posts(`${LIVE}/end`).map((c) => c.body.ref)).toEqual(["W1"]);
    nothingWent();
  });

  it("none held: no notice", async () => {
    await open();
    q(".ph-buy").click();
    leave();
    await settle();
    expect(notices()).toEqual([]);
  });

  it.each(["arm", "trading"])("Send tapped and its check on its way (%s): one notice only", async (check) => {
    let answer: (v: any) => void = () => {};
    const waits = () => new Promise((r) => (answer = r));
    answers[`POST ${LIVE}/arm`] = () => ({ armed: true });
    await open();
    await preview();
    answers[check === "arm" ? `POST ${LIVE}/arm` : OWN] = waits;
    send().click();
    await settle();
    leave();
    answer(check === "arm" ? { armed: true } : { on: true });
    await settle();
    nothingWent();
    expect(notices()).toHaveLength(1);
    expect(notices()[0]).toContain("nothing was sent");
  });

  it("the screen found gone: said on the page, with no notice that the page was left", async () => {
    fakeRepeats();
    await open();
    await preview();
    delete answers["GET /api/daytrade"];
    await after(60_000);
    expect(seen()).toContain("What was previewed is ended: it was not sent.");
    expect(notices()).toEqual([]);
  });
});

describe("a switch read that fails while a Preview is asked", () => {
  beforeEach(fakeRepeats);

  it.each([
    ["another account's", PAPER],
    ["the form's own", OWN],
  ])("%s: the sheet says that the Preview is ended, and one can be asked again", async (_, path) => {
    let answer: (v: any) => void = () => {};
    const good = answers[`POST ${LIVE}/preview`];
    answers[`POST ${LIVE}/preview`] = () => new Promise((r) => (answer = r));
    await open();
    q(".ph-buy").click();
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect(q(".dt-out").textContent).toBe("Checking…");
    const was = answers[path];
    answers[path] = fail;
    await after(60_000);
    answer({ ref: "W1", words: "buy 40 ABC", live: true, account_id: "WL" });
    await settle();
    expect(q(".dt-out").textContent).toBe("This Preview is ended: nothing was sent. Preview again.");
    expect(onPage(q(".dt-out"))).toBe(true);
    expect(send().hidden).toBe(true);
    expect(posts(`${LIVE}/end`).map((c) => c.body.ref)).toEqual(["W1"]);
    if (was) answers[path] = was;
    else delete answers[path];
    answers[`POST ${LIVE}/preview`] = good;
    await after(5000);
    await after(10_000);
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect(send().hidden).toBe(false);
    nothingWent();
  });
});

describe("a Preview that says the order is big", () => {
  it("the sheet shows it as one amber line, and Send is there", async () => {
    const over = "Over $5,000 in one order: check the size.";
    answers[`POST ${LIVE}/preview`] = (b) => ({ ref: "W1", words: `${b.side} ${b.qty} ABC`, live: true, account_id: "WL", facts: ["Comes to $6,000.00", over] });
    await open();
    q(".ph-buy").click();
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect([...q(".dt-out").querySelectorAll(".note.warn")].map((n) => n.textContent)).toEqual([over]);
    expect(send().hidden).toBe(false);
    expect(send().disabled).toBe(false);
  });
});

describe("an old Preview's end not confirmed, and Send waiting", () => {
  it("why Send waits is said first, then the old Preview", async () => {
    fakeRepeats();
    let answer: (v: any) => void = () => {};
    await open();
    await preview();
    answers[`POST ${LIVE}/end`] = fail;
    answers[`POST ${LIVE}/preview`] = () => new Promise((r) => (answer = r));
    q(".dt-sheet .dt-buy").click();
    await settle();
    expect(posts(`${LIVE}/preview`)).toHaveLength(2);
    answers[`GET ${LIVE}/ticket`] = fail;
    await after(10_000);
    answer({ ref: "W2", words: "buy 40 ABC", live: true, account_id: "WL" });
    await settle();
    expect(send().hidden).toBe(false);
    expect(send().disabled).toBe(true);
    const lines = [...q(".dt-out").children].map((c) => c.textContent);
    expect(lines[0]).toContain(WAIT_WHOLE);
    expect(lines[1]).toBe(UNCONFIRMED);
    expect(lines[2]).toContain("BUY 40 ABC");
    expect(lines.filter((l) => l === UNCONFIRMED)).toHaveLength(1);
  });
});

/** The tile kept from before, changed. */
const keptAs = (over: Record<string, unknown>) => localStorage.setItem("phone.tile", JSON.stringify({ ...JSON.parse(localStorage.getItem("phone.tile")!), ...over }));

describe("a Close's leftover fraction, and Send waiting", () => {
  it("why Send waits is said first, then what is left", async () => {
    fakeRepeats();
    let answer: (v: any) => void = () => {};
    const view = answers[`GET ${LIVE}/ticket`]({});
    answers[`GET ${LIVE}/ticket`] = () => ({ ...view, positions: [{ symbol: "ABCD", qty: "2.5", avg: "10", free: "2.5" }] });
    answers[`POST ${LIVE}/preview`] = () => new Promise((r) => (answer = r));
    keptAs({ symbol: "ABCD" });
    await open();
    q(".dt-close").click();
    await settle();
    expect(posts(`${LIVE}/preview`).map((c) => c.body.qty)).toEqual(["2"]);
    answers[`GET ${LIVE}/ticket`] = fail;
    await after(10_000);
    answer({ ref: "W1", words: "sell 2 ABCD", live: true, account_id: "WL" });
    await settle();
    expect(send().hidden).toBe(false);
    expect(send().disabled).toBe(true);
    const lines = [...q(".dt-out").children].map((c) => c.textContent);
    expect(lines[0]).toContain(WAIT_WHOLE);
    expect(lines[1]).toContain("0.5 is left for an order of its own");
    expect(lines[2]).toContain("SELL 2 ABCD");
  });
});

describe("Alpaca LIVE outside regular hours", () => {
  const AT = "/api/alpaca/live";
  beforeEach(() => {
    answers[`GET ${AT}/trading`] = () => ({ on: true });
    answers[`GET ${AT}/ticket`] = () => ({ on: true, mode: "live", phase: "night", account: { key: "KL", masked: "…34", buying_power: 1000 }, positions: [{ symbol: "ABC", qty: "5.42", free: "5.42", avg_cost: "10" }], positions_fresh: true, orders: [] });
    answers[`POST ${AT}/preview`] = () => ({ ref: "L1", mode: "live" });
    answers[`POST ${AT}/end`] = () => ({ ok: true });
  });
  afterEach(() => setServerPhase(null));

  it("the sheet's BUY asks for whole shares at a limit, overnight", async () => {
    keptAs({ bucket: "alpaca-live", unit: "shares", type: "limit", session: "overnight", size: "3", sizeAt: "alpaca-live|KL" });
    await open();
    await preview();
    expect(posts(`${AT}/preview`).map((c) => c.body)).toEqual([expect.objectContaining({ symbol: "ABC", side: "buy", order_type: "limit", qty: "3", limit_price: "12.50", session: "overnight" })]);
  });

  it("Close sells the whole shares and says what stays", async () => {
    keptAs({ bucket: "alpaca-live", unit: "dollars", type: "market", session: "regular", size: "", sizeAt: "" });
    await open();
    q(".dt-close").click();
    await settle();
    expect(posts(`${AT}/preview`).map((c) => c.body)).toEqual([expect.objectContaining({ side: "sell", order_type: "limit", qty: "5", session: "overnight" })]);
    expect(q(".dt-out").textContent).toContain("0.42 share stays: it can only be sold in regular hours.");
  });
});

describe("a Send on its way and an account read that fails", () => {
  it("the sheet never says that its Preview is still held, before the answer or after", async () => {
    fakeRepeats();
    let answer: (v: any) => void = () => {};
    answers[`POST ${LIVE}/arm`] = () => ({ armed: true });
    answers[`POST ${LIVE}/send`] = () => new Promise((r) => (answer = r));
    await open();
    await preview();
    send().click();
    await settle();
    expect(posts(`${LIVE}/send`)).toHaveLength(1);
    answers[`GET ${LIVE}/ticket`] = fail;
    await after(10_000);
    expect(seen()).not.toContain(WAIT_WHOLE);
    answer({ ok: true, status: "sent", words: "The order is accepted." });
    await settle();
    expect(notices()[0]).toContain("The order is accepted.");
    expect(seen()).not.toContain(WAIT_WHOLE);
    expect(posts(`${LIVE}/send`)).toHaveLength(1);
  });
});

describe("no account picked yet, and the switches not read", () => {
  const SWITCHES = [OWN, PAPER, "GET /api/alpaca/trading", "GET /api/alpaca/live/trading"];
  const reads = () => calls.filter((c) => c.path === `${LIVE}/trading`).length;
  const list = () => [...q(".dt-acct").querySelectorAll("option")].map((x) => x.textContent);
  beforeEach(() => {
    fakeRepeats();
    for (const s of SWITCHES) answers[s] = fail;
    keptAs({ symbol: "ABCD", bucket: "", size: "", sizeAt: "" });
  });
  const back = () => {
    for (const s of SWITCHES) answers[s] = () => ({ on: s === OWN });
  };

  it("one account listed and another not read: no fast reads, so none is on its way when the account is picked", async () => {
    answers[OWN] = () => ({ on: true });
    await open();
    expect(list()).toEqual(["Account", "Webull LIVE"]);
    const n = reads();
    await after(20_000);
    expect(reads()).toBe(n);
    await after(40_000);
    expect(reads()).toBe(n + 1);
  });

  it("read again every few seconds until they are, then once a minute", async () => {
    await open();
    expect(list()).toEqual(["Account"]);
    back();
    await after(5000);
    expect(list()).toEqual(["Account", "Webull LIVE"]);
    const n = reads();
    await after(20_000);
    expect(reads()).toBe(n);
    await after(40_000);
    expect(reads()).toBe(n + 1);
  });

  it("not read while the phone is locked, and at once when it is unlocked", async () => {
    await open();
    locks(true);
    const n = reads();
    await after(20_000);
    expect(reads()).toBe(n);
    back();
    locks(false);
    await settle();
    expect(list()).toEqual(["Account", "Webull LIVE"]);
  });
});

describe("a Preview whose 2 minutes ran out", () => {
  it("a form made again right after still says that it is ended", async () => {
    fakeRepeats();
    await open();
    await preview();
    const now = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(now + 121_000);
    try {
      await after(2000);
      expect(seen()).toContain("The 2 minutes ran out: preview again.");
      expect(send().hidden).toBe(true);
      answers[OWN] = () => ({ on: false });
      await after(60_000);
      expect(seen()).toContain("Webull LIVE is switched off now: this form was made again. What was previewed and not sent is ended.");
      nothingWent();
    } finally {
      clock.mockRestore();
    }
  });
});

describe("the Trade tab's boxes and buttons", () => {
  it("leaves a typed ticker as it is typed", async () => {
    await open();
    expect(q(".ph-add").getAttribute("autocorrect")).toBe("off");
  });

  it("keeps 50% and Close a finger apart", async () => {
    await open();
    expect(parseInt(q(".dt-close-grp").style.gap, 10)).toBeGreaterThanOrEqual(8);
  });

  it("has styles that keep the chart's bars under the sheet, and every control of the sheet 44px high on a short screen", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/phone/trade.css`, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const has = (sel: string, decl: string) => [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].some((m) => m[1].trim() === sel && m[2].includes(decl));
    expect(has(".phone-app .ph-tile .dt-chart", "isolation: isolate")).toBe(true);
    expect(has(".phone-app .ph-tile .dt-pos button", "min-height: 44px")).toBe(true);
    const short = css.slice(css.indexOf("@media (max-height: 700px)"));
    expect(short).not.toMatch(/min-height: (?!44px|0)/);
    expect(has(".phone-app .dt-sheet :is(.dt-buy, .dt-sell)", "min-height: 54px")).toBe(true);
    expect(has(".phone-app .dt-sheet .dt-send", "min-height: 54px")).toBe(true);
    // Which account, and LIVE or PAPER, is said once and stays in sight.
    expect(has(".phone-app .dt-sheet .tg-banner", "position: sticky")).toBe(true);
    expect(has(".phone-app .dt-sheet .tg-banner.tg-live", "background: var(--red-solid)")).toBe(true);
  });
});

describe("the sheet's Send", () => {
  it("is the laptop's red for real money on either side, green for a PAPER buy, and gray while it cannot be pressed", async () => {
    const css = await styles("phone/phone.css", "phone/trade.css");
    const bg = (side: string, cls: string, off = false) => {
      document.body.innerHTML = `<div class="phone-app"><div class="dt-sheet" data-side="${side}"><button class="${cls}"${off ? " disabled" : ""}></button></div></div>`;
      return wins(css, document.querySelector("button")!, "background");
    };
    for (const side of ["buy", "sell"]) {
      expect(bg(side, "dt-send primary real")).toBe("var(--red-solid)");
      expect(bg(side, "dt-send primary real", true)).toBe("var(--key)");
    }
    expect(bg("buy", "dt-send primary")).toBe("var(--greenfill)");
    document.body.innerHTML = "";
  });
});

describe("the phone layout's paths", () => {
  it("is asked for by /phone, kept for the window, and left by Full layout", () => {
    history.replaceState(null, "", "/");
    expect(phoneMode()).toBe(false);
    history.replaceState(null, "", "/phone/scan");
    expect(phoneMode()).toBe(true);
    history.replaceState(null, "", "/options");
    expect(phoneMode()).toBe(true);
    leavePhone();
    expect(phoneMode()).toBe(false);
  });
  it("sends the full layout's links to the tab that has them", () => {
    expect(tabOf("/phone/accounts")).toBe("accounts");
    expect(tabOf("/bots")).toBe("askj");
    expect(tabOf("/options")).toBe("more");
    expect(phonePath("/daytrade")).toBe("/phone");
    expect(phonePath("/scanner")).toBe("/phone/scan");
    expect(phonePath("/options")).toBe("/options");
  });
});
