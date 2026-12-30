import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_CONFIG, handleGlobalHotkey, saveHotkeyConfig } from "../src/hotkeys";

const marks: any[] = [];
/** What the tile listens to on its chart. */
const onChart: Record<string, (...a: any[]) => void> = {};
/** What the tile last asked its chart for. */
let chartAsked: any = null;
const sayOnce = vi.hoisted(() => vi.fn());
vi.mock("../src/notices", async (real) => ({ ...(await real<typeof import("../src/notices")>()), say: sayOnce }));
vi.mock("../src/chart", async () => {
  const api = await import("../src/api");
  return {
    sharedRead: (url: string) => api.get(url),
    getActiveChart: () => null,
    schwabStatus: async () => ({ signed_in: true, offers: [], ext: true, offers_src: "", safe: true, phase: "regular" }),
    webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
    chartView: (o: any) => ((chartAsked = o), {
      el: document.createElement("div"),
      menus: document.createElement("div"),
      show: async () => {},
      dispose: () => {},
      setMarks: (m: any[]) => marks.splice(0, marks.length, ...m),
      onMarkDrag: (f: any) => (onChart.drag = f),
      onMarkDragEdge: (f: any) => (onChart.edge = f),
    }),
  };
});

import * as money from "../src/money";
import * as shown from "../src/acctshown";
import { daytradePage, sendToTile, KEPT, KEPT_POP, OFF_WORDS, loadKept, tileSend } from "../src/daytrade/page";
import { styles, wins } from "./csswins";
import { closeQty, nudge, emptyTile, checkTile, END_WAIT_MS, MAY_BE_OUT, UNCONFIRMED, READING, REPRICED, RESIZED, PRICE_OLD } from "../src/daytrade/tile";
import { paintOrders as alpacaOrders, NOT_CHECKED, UNREADABLE_ACCOUNT } from "../src/pages/alpacaticket";
import { paintOrders as webullOrders, webullBooksPanel } from "../src/pages/webullticket";
import { CancelCells } from "../src/cancelcells";
import { PREVIEW_UNUSABLE as PREVIEW_NOT_READ, ARM_UNUSABLE as ARM_NOT_READ, orderNotices, LEAVE, CANCEL_LOST, HELD_ENDED, WAIT_WHOLE } from "../src/orderreq";
import { bucketOf, BUCKETS, sharesFor } from "../src/daytrade/buckets";
import { pagesList } from "../src/pagesmenu";
import { listAddon, listedPages } from "../src/nav";
import { parseCommand } from "../src/command";
import { setBusFactory } from "../src/windows";
import { loadQuasiRules } from "../src/quasistops";
import { cutQty } from "../src/stageorder";
import { setServerPhase } from "../src/tradinghours";
import { fillFor, fillView } from "./fill";

const heard = new Map<string, Set<(m: any) => void>>();
setBusFactory((name) => ({
  post: () => {},
  on: (fn) => {
    const s = heard.get(name) ?? new Set();
    heard.set(name, s);
    s.add(fn);
    return () => s.delete(fn);
  },
}));

type Call = { method: string; path: string; body: any };

const QUOTE = { last: 1.0, bid: 0.98, ask: 1.05, net_pct: 5, high: 1.2, low: 0.9, src: "Schwab's quotes" };
const GUARDS = { stop_required: true, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.20" };

function server(answers: Record<string, any>) {
  const calls: Call[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    calls.push({ method, path, body: init.body ? JSON.parse(String(init.body)) : null });
    const bare = path.split("?")[0];
    const key = `${method} ${bare}`;
    const v = key in answers ? answers[key] : bare in answers && method === "GET" ? answers[bare] : undefined;
    if (v === undefined) return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    const asked = init.body ? JSON.parse(String(init.body)) : null;
    const got = typeof v === "function" ? await v(asked) : v;
    // A raw answer goes as it is, with its own status: nothing is filled in.
    if (got && got[RAW]) return new Response(JSON.stringify(got.body), { status: got.status });
    const a = fillFor(method, path, wholeView(key, got), asked);
    // A numeric status is the HTTP status, never part of the body.
    if (typeof a?.status === "number") {
      const { status, ...body } = a;
      return new Response(JSON.stringify(body), { status });
    }
    return new Response(JSON.stringify(a), { status: a?.error ? 400 : 200 });
  });
  return calls;
}

const RAW = Symbol("raw");
/** An answer sent exactly as given. */
const raw = (body: any, status = 200) => ({ [RAW]: true, body, status });

/** A ticket's view as the ticket writes it: Alpaca's account carries its key, Webull's view says its mode and its account's balance, each row its mode and whether it works, and the positions are fresh, unless the test says otherwise. */
function wholeView(key: string, a: any): any {
  const m = /^GET \/api\/(alpaca|webull)(\/live)?\/ticket$/.exec(key);
  if (!m || !a || typeof a !== "object" || typeof a.on !== "boolean") return a;
  const live = !!m[2];
  const rows = (x: any) => (Array.isArray(x.orders) ? { ...x, orders: x.orders.map((o: any) => (o && typeof o === "object" ? { ...(m[1] === "webull" ? { live } : { mode: live ? "live" : "paper" }), working: false, ...o } : o)) } : x);
  const fresh = "positions_fresh" in a || !Array.isArray(a.positions) ? a : { ...a, positions_fresh: true };
  if (m[1] === "webull") {
    const v = "live" in fresh ? fresh : { ...fresh, live };
    return rows(v.account && typeof v.account === "object" && !("buying_power" in v.account) ? { ...v, account: { ...v.account, buying_power: 100000 } } : v);
  }
  const acct = (x: any) => (x.account && typeof x.account === "object" ? { ...x, account: { key: live ? "KL" : "KP", scope: live ? "SL" : "SP", ...x.account } } : x);
  return rows(acct(fresh));
}

const switches = (on: string[]) =>
  Object.fromEntries(BUCKETS.map((b) => [b.switchPath, { on: on.includes(b.id) }]));

function base(on: string[], extra: Record<string, any> = {}) {
  return server({
    "/api/daytrade": { on: true },
    "/api/schwab/quote": QUOTE,
    "/api/setup/ticket-guards": GUARDS,
    "/api/alpaca/ticket": { on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key: "KP" } },
    "/api/alpaca/live/ticket": { on: true, mode: "live", positions: [], orders: [], account: { masked: "LV…34", key: "KL" } },
    "/api/webull/ticket": { on: true, live: false, accounts: [{ account_id: "W1", account_type: "CASH" }], account: { account_id: "W1", label: "CASH" }, positions: [], orders: [] },
    "/api/webull/live/ticket": { on: true, live: true, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL" }, positions: [], orders: [] },
    ...switches(on),
    ...extra,
  });
}

const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
};

/** The account base() reads for each bucket: a kept size names it, as a tile that set it would. */
const READ_AS: Record<string, string> = { "alpaca-paper": "KP", "alpaca-live": "KL", "webull-paper": "W1", "webull-live": "WL" };
function keep(layout: number, tiles: any[]) {
  const at = (t: any) => (t.size && t.bucket in READ_AS ? { sizeAt: `${t.bucket}|${t.account || READ_AS[t.bucket]}` } : {});
  localStorage.setItem(KEPT, JSON.stringify({ layout, tiles: tiles.map((t) => ({ ...emptyTile(), ...at(t), ...t })) }));
}

async function open(): Promise<HTMLElement> {
  const root = document.createElement("div");
  document.body.append(root);
  await daytradePage(root);
  await settle();
  return root;
}

const button = (root: ParentNode, label: string) => [...root.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label) as HTMLButtonElement;
const posts = (calls: Call[], path: string) => calls.filter((c) => c.method === "POST" && c.path === path);
const SENDS = /\/(send|arm|confirm)$/;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  localStorage.clear();
  sayOnce.mockClear();
  marks.length = 0;
});

afterEach(() => {
  document.body.replaceChildren();
  vi.advanceTimersByTime(2000);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  listAddon("/daytrade", false);
});

describe("the add-on's listing", () => {
  it("off: the page says so and is not in PAGES; on: it is, with its command word", async () => {
    server({});
    const root = document.createElement("div");
    await daytradePage(root);
    expect(root.textContent).toContain(OFF_WORDS);
    expect(root.querySelector(".dt-grid")).toBeNull();
    const links = () => [...pagesList().querySelectorAll("a")].map((a) => a.getAttribute("href"));
    expect(links()).not.toContain("/daytrade");
    expect(parseCommand("daytrade").kind).toBe("claude");
    listAddon("/daytrade", true);
    expect(links()).toContain("/daytrade");
    expect(parseCommand("daytrade")).toEqual({ kind: "page", path: "/daytrade" });
    expect(parseCommand("day trade")).toEqual({ kind: "page", path: "/daytrade" });
  });

  it("the scanner's Send to tile shows only while on and puts the symbol in that tile", async () => {
    expect(tileSend("XYZ")).toBeNull();
    listAddon("/daytrade", true);
    const el = tileSend("XYZ")!;
    const sel = el.querySelector("select") as HTMLSelectElement;
    sel.value = "3";
    sel.dispatchEvent(new Event("change"));
    expect(loadKept().tiles[2].symbol).toBe("XYZ");
    sendToTile("QRS", 0);
    expect(loadKept().tiles[0].symbol).toBe("QRS");
  });
});

describe("tiles and layouts", () => {
  it("lays out 1, 2, 4, 6 or 8 tiles, kept in this browser", async () => {
    base([]);
    keep(2, [{ symbol: "ABC" }, { symbol: "XYZ" }]);
    const root = await open();
    expect(root.querySelectorAll(".dt-tile").length).toBe(2);
    button(root, "6").click();
    await settle();
    expect(root.querySelectorAll(".dt-tile").length).toBe(6);
    expect(loadKept().layout).toBe(6);
    expect((root.querySelectorAll(".dt-sym")[1] as HTMLInputElement).value).toBe("XYZ");
  });

  it("filters hidden flat buckets on the first accounts read and unsubscribes on disposal", async () => {
    base(["alpaca-paper"], { "/api/accounts": { accounts: [] } });
    keep(1, [{}]);
    shown.setShown({ brokers: ["Alpaca"] });
    const { onShown } = shown;
    const { onAccounts } = money;
    const offShown = vi.fn();
    const offAccounts = vi.fn();
    const watchShown = vi.spyOn(shown, "onShown").mockImplementationOnce(f => offShown.mockImplementation(onShown(f)));
    const watchAccounts = vi.spyOn(money, "onAccounts").mockImplementationOnce(f => offAccounts.mockImplementation(onAccounts(f)));
    try {
      const root = await open();
      const picker = root.querySelector(".dt-acct")!;
      document.body.append(money.moneyStrip());
      await settle();
      expect(picker.textContent).toBe("Account");
      root.remove();
      vi.advanceTimersByTime(2000);
      expect(offShown).toHaveBeenCalledOnce();
      expect(offAccounts).toHaveBeenCalledOnce();
    } finally {
      watchShown.mockRestore();
      watchAccounts.mockRestore();
      shown.setShown({});
    }
  });

  it("a tile left on an account hidden since lets go of it, holding something or not", async () => {
    const held = { key: "alpaca:paper", broker: "Alpaca", mode: "paper", live: false, label: "Alpaca", kind: "stock", read: true, read_at: null, age_s: 1, stale: false, problem: null, available: 1, figures: [], pnls: [], working: [], working_read: true, positions_read: true, positions: [{ symbol: "ABC", qty: "1" }] };
    for (const accounts of [[held], []]) {
      base(["alpaca-paper", "webull-live"], { "/api/accounts": { accounts, totals: [], shown: { brokers: ["Alpaca"] } } });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper" }]);
      try {
        const root = await open();
        document.body.append(money.moneyStrip());
        await settle();
        expect(loadKept().tiles[0].bucket).toBe("");
        expect((root.querySelector(".dt-acct") as HTMLSelectElement).value).toBe("");
        expect(root.textContent).not.toMatch(/hidden/i);
        root.remove();
      } finally {
        shown.setShown({});
        document.body.replaceChildren();
      }
    }
  });

  it("a tile on a hidden Webull account goes to the one shown, where Webull offers no picker either", async () => {
    const two = [{ account_id: "W1", account_type: "CASH", label: "CASH · W1" }, { account_id: "W2", account_type: "MARGIN", label: "MARGIN · W2" }];
    const calls: Call[] = base(["webull-paper"], {
      "/api/webull/ticket": () => {
        const id = new URL(calls[calls.length - 1].path, "http://x").searchParams.get("account_id") ?? "W1";
        return { on: true, live: false, picker: false, accounts: two, account: two.find((a) => a.account_id === id), positions: [{ symbol: "ABC", qty: "1", free: "1" }], orders: [] };
      },
      "/api/setup/accounts-shown": { shown: { accounts: ["webull:paper:W1"] } },
    });
    shown.setShown({ accounts: ["webull:paper:W1"] });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", account: "W1" }]);
    try {
      const root = await open();
      await settle();
      expect(loadKept().tiles[0].account).toBe("W2");
      expect((root.querySelector(".dt-acct-hero-name") as HTMLElement).textContent).toContain("MARGIN");
      expect(root.textContent).not.toMatch(/hidden|CASH · W1/i);
    } finally {
      shown.setShown({});
    }
  });

  it("only the accounts whose ticket is on are offered; LIVE ones read LIVE", async () => {
    base(["alpaca-paper", "webull-live"]);
    keep(1, [{ symbol: "ABC" }]);
    const root = await open();
    const opts = [...root.querySelectorAll(".dt-acct option")].map((o) => o.textContent);
    expect(opts).toEqual(["Account", "Alpaca paper", "Webull LIVE"]);
  });
});

describe("BUY and SELL go through the ticket of the account shown", () => {
  it("Alpaca paper: BUY opens that ticket's Preview, Send sends it, and only the Send tap does", async () => {
    const calls = base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC LIMIT 1.05", mode: "paper", src: "s" },
      "POST /api/alpaca/send": { ok: true, status: "sent", words: "Sent." },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    const tile = root.querySelector(".dt-tile") as HTMLElement;
    expect(tile.classList.contains("dt-live")).toBe(false);
    button(tile, "Tile 1 BUY").click();
    await settle();
    const p = posts(calls, "/api/alpaca/preview");
    expect(p.length).toBe(1);
    expect(p[0].body).toEqual({ symbol: "ABC", side: "buy", order_type: "limit", qty: "10", limit_price: "1.05", stop_price: "0.85", account_key: "KP" });
    const send = tile.querySelector(".dt-send") as HTMLButtonElement;
    expect(send.hidden).toBe(false);
    for (const el of [document.body, tile, send, ...tile.querySelectorAll("input")])
      for (const key of ["Enter", " ", "F12", "b", "s"]) el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
    await settle();
    expect(calls.some((c) => c.method === "POST" && SENDS.test(c.path))).toBe(false);
    send.click();
    await settle();
    expect(posts(calls, "/api/alpaca/send").map((c) => c.body)).toEqual([{ ref: "r1" }]);
    expect(tile.textContent).toContain("Sent.");
  });

  it("SELL takes the bid and carries no planned stop", async () => {
    const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r2", words: "SELL", mode: "paper" } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "3" }]);
    const root = await open();
    button(root, "Tile 1 SELL").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview")[0].body).toEqual({ symbol: "ABC", side: "sell", order_type: "limit", qty: "3", limit_price: "0.98", account_key: expect.any(String) });
  });

  it("one tap nudges a limit by a cent", async () => {
    const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r3", words: "BUY", mode: "paper" } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "BUY up a cent").click();
    button(root, "BUY up a cent").click();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview")[0].body.limit_price).toBe("1.07");
  });

  it("switching the account clears the Preview and Send sends nothing", async () => {
    const calls = base(["alpaca-paper", "webull-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    const send = root.querySelector(".dt-send") as HTMLButtonElement;
    expect(send.hidden).toBe(false);
    const acct = root.querySelector(".dt-acct") as HTMLSelectElement;
    acct.value = "webull-paper";
    acct.dispatchEvent(new Event("change"));
    await settle();
    expect(send.hidden).toBe(true);
    expect(root.textContent).toContain("Account changed: preview again.");
    send.click();
    await settle();
    expect(calls.some((c) => c.method === "POST" && SENDS.test(c.path))).toBe(false);
  });

  it("a change of size clears the Preview", async () => {
    base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY", mode: "paper" } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    const qty = root.querySelector('input[name="qty"]') as HTMLInputElement;
    qty.value = "11";
    qty.dispatchEvent(new Event("input", { bubbles: true }));
    expect((root.querySelector(".dt-send") as HTMLButtonElement).hidden).toBe(true);
  });

  it("Alpaca LIVE: red frame, market by dollars, then arm, the switch read on, then send", async () => {
    const calls = base(["alpaca-live"], {
      "POST /api/alpaca/live/preview": { ref: "L1", words: "BUY $50 of ABC", mode: "live" },
      "POST /api/alpaca/live/arm": { ok: true, arm_for_s: 60 },
      "POST /api/alpaca/live/send": { ok: true, status: "sent", words: "Sent live." },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-live", unit: "dollars", type: "market", size: "50" }]);
    const root = await open();
    const tile = root.querySelector(".dt-tile") as HTMLElement;
    expect(tile.classList.contains("dt-live")).toBe(true);
    // Its account line says it, once.
    expect(tile.querySelector(".dt-acct-hero-real")!.textContent).toBe("REAL MONEY");
    expect(tile.textContent!.split("REAL MONEY")).toHaveLength(2);
    const live = tile.querySelector(".dt-bal-mode") as HTMLElement;
    expect(live.textContent).toBe("LIVE");
    expect(wins(await styles(), live, "background")).toBe("var(--red-solid)");
    button(tile, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/live/preview")[0].body).toMatchObject({ symbol: "ABC", side: "buy", order_type: "market", notional: "50" });
    const send = tile.querySelector(".dt-send") as HTMLButtonElement;
    expect(send.textContent).toBe("Send · LIVE");
    send.click();
    send.click();
    await settle();
    expect(tile.querySelector(".dt-confirm")).toBeNull();
    expect(posts(calls, "/api/alpaca/live/arm").map((c) => c.body)).toEqual([{ ref: "L1" }]);
    const after = calls.slice(calls.findIndex((c) => c.path === "/api/alpaca/live/arm"));
    expect(after.map((c) => `${c.method} ${c.path}`).filter((x) => /live\/(arm|trading|send)/.test(x))).toEqual([
      "POST /api/alpaca/live/arm",
      "GET /api/alpaca/live/trading",
      "POST /api/alpaca/live/send",
    ]);
  });

  it("a Preview that does not say LIVE on a LIVE tile has no Send", async () => {
    base(["webull-live"], { "POST /api/webull/live/preview": { ref: "W9", words: "BUY 1 ABC", live: false } });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect((root.querySelector(".dt-send") as HTMLButtonElement).hidden).toBe(true);
    expect(root.textContent).toContain("did not say it is LIVE");
  });

  it("a Webull BUY sized or priced from the quote sends that price; a typed size or limit sends none", async () => {
    const calls = base(["webull-paper"], {
      "/api/schwab/quote": { ...QUOTE, last: 9.5, bid: 9.9, ask: 10.015 },
      "POST /api/webull/preview": (b: any) => ({ ref: "r1", words: `${b.side.toUpperCase()} ${b.qty} ABC`, live: false, account_id: "W1" }),
      "POST /api/webull/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "market", size: "" }]);
    const root = await open();
    const set = (name: string, v: string) => {
      const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
    };
    set("risk_dollars", "10");
    set("stop_price", "9");
    await settle();
    button(root, "Tile 1 BUY").click();
    await settle();
    const sent = () => posts(calls, "/api/webull/preview").map((c) => c.body);
    expect(sent()[0].order_type).toBe("market");
    expect(sent()[0].quote_price).toBe("10.015");
    set("qty", "3");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sent()[1].qty).toBe("3");
    expect(sent()[1]).not.toHaveProperty("quote_price");
  });

  it("LIMIT orders on Webull tiles do not send follows_quote/quote_price, and Track button toggles auto-tracking off and on", async () => {
    let ask = 10.05;
    const calls = base(["webull-paper"], {
      "/api/schwab/quote": () => ({ ...QUOTE, last: ask - 0.01, bid: ask - 0.02, ask }),
      "POST /api/webull/preview": (b: any) => ({ ref: "r1", words: `${b.side.toUpperCase()} ${b.qty} ABC`, live: false, account_id: "W1" }),
      "POST /api/webull/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "2" }]);
    const root = await open();
    const px = (r: ParentNode) => (r.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement).value;
    const track = root.querySelector(".dt-track-btn") as HTMLButtonElement;
    expect(track.getAttribute("aria-pressed")).toBe("true");
    expect(track.textContent).toBe("Track: ON");
    expect(px(root)).toBe("10.05");

    // LIMIT preview must omit follows_quote and quote_price.
    button(root, "Tile 1 BUY").click();
    await settle();
    const first = posts(calls, "/api/webull/preview")[0].body;
    expect(first).not.toHaveProperty("follows_quote");
    expect(first).not.toHaveProperty("quote_price");

    // Clear held preview, toggle Track OFF, move quote: limit stays put.
    button(root, "Clear").click();
    await settle();
    track.click();
    expect(track.getAttribute("aria-pressed")).toBe("false");
    expect(track.textContent).toBe("Track");
    ask = 10.42;
    vi.advanceTimersByTime(2000);
    await settle();
    expect(px(root)).toBe("10.05");

    // Toggle Track ON again: snaps immediately to latest ask.
    track.click();
    expect(track.getAttribute("aria-pressed")).toBe("true");
    expect(track.textContent).toBe("Track: ON");
    expect(px(root)).toBe("10.42");
  });

  it("Webull sends the account the tile shows", async () => {
    const calls = base(["webull-paper"], { "POST /api/webull/preview": { ref: "W1", words: "BUY 2 ABC", live: false } });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "2" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/webull/preview")[0].body).toMatchObject({ account_id: "W1", qty: "2", side: "buy" });
  });

  it("a Schwab tile kept from before loads as Pick the account", async () => {
    base(["alpaca-paper"]);
    keep(1, [{ symbol: "ABC", bucket: "schwab-live", unit: "shares", type: "limit", size: "5" }]);
    const root = await open();
    expect((root.querySelector(".dt-acct") as HTMLSelectElement).value).toBe("");
    expect(root.textContent).toContain("Pick the account");
    expect(checkTile({ symbol: "abc", bucket: "schwab-live", unit: "shares", type: "limit", size: "5" })).toMatchObject({ bucket: "", size: "" });
  });
});

describe("the position, working orders and Close", () => {
  it("shows the position up or down, draws entry, working orders and the day's high and low", async () => {
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": {
        on: true,
        mode: "paper",
        positions: [{ symbol: "ABC", qty: "100", free: "100", avg_cost: 0.9, current_price: 1.0, src: "p" }],
        orders: [{ id: 5, symbol: "ABC", side: "sell", status: "sent", working: true, limit_price: "1.10", words: "SELL 100 ABC LIMIT 1.10", src: "o" }],
        account: { masked: "PA…12" },
      },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    const pos = root.querySelector(".dt-pos") as HTMLElement;
    expect(pos.textContent).toContain("100 @ 0.90");
    expect(pos.textContent).toContain("+10.00 (+11.11%)");
    expect(root.querySelector(".dt-orders")!.textContent).toContain("SELL 100 ABC, LIMIT 1.10, DAY, Alpaca paper");
    expect(marks.map((m) => `${m.kind} ${m.price}`).sort()).toEqual(["level 0.9", "level 1.2", "position 0.9", "working 1.1"]);
    expect(marks.find((m) => m.kind === "working").cancel).toBe(false);
  });

  it("Close sells what is free through the ticket's Preview, and waits for Send", async () => {
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": { on: true, mode: "paper", positions: [{ symbol: "ABC", qty: "100", free: "60", avg_cost: 0.9, src: "p" }], orders: [], account: { masked: "PA…12" } },
      "POST /api/alpaca/preview": { ref: "c1", words: "SELL 60 ABC", mode: "paper" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "percent", type: "limit", size: "5" }]);
    const root = await open();
    button(root, "Close").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview")[0].body).toEqual({ symbol: "ABC", side: "sell", order_type: "limit", qty: "60", limit_price: "0.98", account_key: expect.any(String) });
    expect(calls.some((c) => c.method === "POST" && SENDS.test(c.path))).toBe(false);
  });

  it("a Webull sale takes a fraction only up to 1 share", () => {
    expect(closeQty(bucketOf("webull-paper")!, 2.5)).toEqual({ qty: "2", left: "0.5" });
    expect(closeQty(bucketOf("webull-paper")!, 0.5)).toEqual({ qty: "0.5", left: null });
    expect(closeQty(bucketOf("alpaca-paper")!, 2.5)).toEqual({ qty: "2.5", left: null });
  });

  it("outside regular hours an Alpaca sale is whole shares, rounded down", () => {
    expect(closeQty(bucketOf("alpaca-live")!, "5.42", true)).toEqual({ qty: "5", left: "0.42" });
    expect(closeQty(bucketOf("alpaca-live")!, "5.999999999999", true)).toEqual({ qty: "5", left: "0.999999999" });
    expect(closeQty(bucketOf("alpaca-live")!, "0.42", true)).toEqual({ qty: "0", left: "0.42" });
    expect(closeQty(bucketOf("alpaca-live")!, "5", true)).toEqual({ qty: "5", left: null });
  });

  it("nudge moves a cent and never below one", () => {
    expect(nudge("1.05", 0.01)).toBe("1.06");
    expect(nudge("0.01", -0.01)).toBe("0.01");
    expect(nudge("", 0.01)).toBe("");
  });
});

describe("what each broker takes here", () => {
  it("matches each ticket", () => {
    const t = Object.fromEntries(BUCKETS.map((b) => [b.id, { units: b.units, starts: b.starts, types: b.types, live: b.live }]));
    expect(t).toEqual({
      "alpaca-paper": { units: ["shares", "dollars", "percent"], starts: "shares", types: ["limit", "market"], live: false },
      "alpaca-live": { units: ["shares", "dollars", "percent"], starts: "dollars", types: ["limit", "market"], live: true },
      "webull-paper": { units: ["shares", "dollars", "percent"], starts: "shares", types: ["limit", "market"], live: false },
      "webull-live": { units: ["shares", "dollars", "percent"], starts: "shares", types: ["limit", "market"], live: true },
    });
  });

  it("every tile's size buttons stand as Shares, $, %; Alpaca LIVE still starts on dollars, the others on shares", async () => {
    const ids = BUCKETS.map((b) => b.id);
    base(ids);
    keep(4, ids.map(() => ({ symbol: "ABC" })));
    const root = await open();
    const said = [];
    for (const [i, t] of ([...root.querySelectorAll(".dt-tile")] as HTMLElement[]).entries()) {
      const pick = t.querySelector(".dt-acct") as HTMLSelectElement;
      pick.value = ids[i];
      pick.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
      const units = [...t.querySelectorAll<HTMLButtonElement>(".dt-units button")];
      said.push([ids[i], units.map((b) => b.textContent).join(" "), units.find((b) => b.getAttribute("aria-pressed") === "true")?.textContent]);
      expect(loadKept().tiles[i].unit).toBe(bucketOf(ids[i])!.starts);
    }
    expect(said).toEqual([
      ["alpaca-paper", "Shares $ %", "Shares"],
      ["alpaca-live", "Shares $ %", "$"],
      ["webull-paper", "Shares $ %", "Shares"],
      ["webull-live", "Shares $ %", "Shares"],
    ]);
  });
});

const sendOf = (root: ParentNode) => root.querySelector(".dt-send") as HTMLButtonElement;
const saysOf = (root: ParentNode) => root.querySelector(".dt-says") as HTMLElement;
const bodies = (calls: Call[], path: string) => posts(calls, path).map((c) => c.body);
const ALPACA_POS = (free: string) => ({ on: true, mode: "paper", positions: [{ symbol: "ABC", qty: "100", free, avg_cost: 0.9, src: "p" }], orders: [], account: { masked: "PA…12" } });

async function assertNoSend(root: HTMLElement, calls: Call[]) {
  expect(sendOf(root).hidden).toBe(true);
  expect(saysOf(root).hidden).toBe(true);
  sendOf(root).click();
  await settle();
  expect(calls.some((c) => c.method === "POST" && SENDS.test(c.path))).toBe(false);
}

describe("the line beside Send", () => {
  it("says exactly what Send sends: side, size, symbol, type and price, account, LIVE", async () => {
    base(["webull-live"], { "POST /api/webull/live/preview": { ref: "W2", words: "BUY 2 ABC, LIMIT 1.05, DAY, Webull LIVE", live: true, account_id: "WL" } });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "2" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    expect(saysOf(root).hidden).toBe(false);
    expect(saysOf(root).textContent).toBe("Sends: BUY 2 ABC, LIMIT 1.05, DAY, Webull LIVE · account CASH (…\u2060WL)");
    expect(saysOf(root).classList.contains("real")).toBe(true);
  });

  it("names the account on paper", async () => {
    base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC, LIMIT 1.05, DAY, Alpaca paper", mode: "paper" } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(saysOf(root).textContent).toBe("Sends: BUY 10 ABC, LIMIT 1.05, DAY, Alpaca paper · account PA…12");
    expect(saysOf(root).classList.contains("real")).toBe(false);
  });
});

describe("a refusal in the tile ends the Preview held", () => {
  it("SELL refused for its price, with a BUY held", async () => {
    const calls = base(["alpaca-paper"], {
      "/api/schwab/quote": { symbol: "ABC", ask: 1.05, bid: 0, src: "q" },
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    button(root, "Tile 1 SELL").click();
    await settle();
    expect(root.querySelector(".dt-out")!.textContent).toContain("A limit price");
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    await assertNoSend(root, calls);
  });

  it("Close with nothing free, with a BUY held", async () => {
    const calls = base(["alpaca-paper"], { "/api/alpaca/ticket": ALPACA_POS("0"), "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Close").click();
    await settle();
    expect(root.textContent).toContain("Nothing free to sell");
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    await assertNoSend(root, calls);
  });

  it("a bad symbol, with a BUY held: the box shows the symbol the tile still has", async () => {
    const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    const sym = root.querySelector(".dt-sym") as HTMLInputElement;
    sym.value = "BRK/B";
    sym.dispatchEvent(new Event("change"));
    await settle();
    expect(sym.value).toBe("ABC");
    expect(root.textContent).toContain("BRK/B");
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    await assertNoSend(root, calls);
  });
});

describe("a Preview's answer lies over the chart and goes again", () => {
  const PREVIEW = { ref: "r1", words: "BUY 10 ABC", mode: "paper" };
  const paper = (extra: Record<string, any> = {}) => base(["alpaca-paper"], { "POST /api/alpaca/preview": PREVIEW, "POST /api/alpaca/end": { ok: true }, ...extra });
  const tiles = (n = 1) => keep(n, Array.from({ length: n }, () => ({ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" })));
  const answer = (t: ParentNode) => t.querySelector(".dt-answer") as HTMLElement;
  const isOpen = (t: ParentNode) => answer(t).classList.contains("is-open");
  const esc = () => (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  const buy = async (root: HTMLElement, n = 1) => {
    button(root, `Tile ${n} BUY`).click();
    await settle();
  };
  /** The timers set to shut it, run at once. */
  const later = () => {
    const set = vi.spyOn(globalThis, "setTimeout");
    return () => set.mock.calls.filter(([, ms]) => ms === 8000).forEach(([f]) => (f as () => void)());
  };

  it("a held Preview shows with its Send; no row of the tile changes its place, and it never shuts while held", async () => {
    paper();
    tiles();
    const root = await open();
    const t = root.querySelector(".dt-tile") as HTMLElement;
    const rows = [...t.children];
    expect(isOpen(t)).toBe(false);
    const run = later();
    await buy(root);
    expect(isOpen(t)).toBe(true);
    expect(sendOf(answer(t)).hidden).toBe(false);
    expect([...t.children]).toEqual(rows);
    run();
    (t.querySelector(".dt-answer-x") as HTMLButtonElement).click();
    expect(isOpen(t)).toBe(true);
  });

  it("Clear and Esc end it at the ticket and shut it", async () => {
    const calls = paper();
    tiles();
    const root = await open();
    for (const [i, end] of [() => button(root, "Clear").click(), esc].entries()) {
      await buy(root);
      end();
      await settle();
      expect(bodies(calls, "/api/alpaca/end")).toHaveLength(i + 1);
      expect([isOpen(root), sendOf(root).hidden]).toEqual([false, true]);
    }
    expect(posts(calls, "/api/alpaca/send")).toHaveLength(0);
  });

  it("what was sent goes by itself; a refusal stays until Esc or its ×", async () => {
    let refuse = false;
    paper({ "POST /api/alpaca/preview": () => (refuse ? { error: "Not enough buying power." } : PREVIEW), "POST /api/alpaca/send": { ok: true, status: "sent", words: "Sent." } });
    tiles();
    const root = await open();
    await buy(root);
    let run = later();
    sendOf(root).click();
    await settle();
    expect(root.querySelector(".dt-out .note.good")).not.toBeNull();
    expect(isOpen(root)).toBe(true);
    run();
    expect(isOpen(root)).toBe(false);
    refuse = true;
    for (const shut of [esc, () => (root.querySelector(".dt-answer-x") as HTMLButtonElement).click()]) {
      run = later();
      await buy(root);
      run();
      expect(root.querySelector(".dt-out")!.textContent).toContain("Not enough buying power.");
      expect(isOpen(root)).toBe(true);
      shut();
      expect(isOpen(root)).toBe(false);
    }
  });

  it("Esc is for what else is open first, and for the tile last touched", async () => {
    const calls = paper();
    tiles(2);
    const root = await open();
    await buy(root, 1);
    await buy(root, 2);
    const [one, two] = [...root.querySelectorAll<HTMLElement>(".dt-tile")];
    const tip = document.createElement("span");
    tip.className = "hint open";
    document.body.append(tip);
    esc();
    tip.remove();
    (one.querySelector(".dt-sym") as HTMLElement).focus();
    esc();
    (document.activeElement as HTMLElement).blur();
    await settle();
    expect([isOpen(one), isOpen(two), bodies(calls, "/api/alpaca/end").length]).toEqual([true, true, 0]);
    one.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
    esc();
    await settle();
    expect([isOpen(one), isOpen(two)]).toEqual([false, true]);
    esc();
    await settle();
    expect([isOpen(two), bodies(calls, "/api/alpaca/end").length]).toEqual([false, 2]);
  });
});

describe("a tile's rows: its head, its price, its account and its stop", () => {
  const at = (bucket: string) => keep(1, [{ symbol: "ABC", bucket, unit: "shares", type: "limit", size: "" }]);
  const shown = (t: ParentNode, sel: string) => t.querySelector(sel)?.textContent ?? null;

  it("the head says bid, ask and spread; the price has its own row, unless the chart shows one", async () => {
    base(["alpaca-paper"]);
    at("alpaca-paper");
    const root = await open();
    expect(shown(root, ".dt-quote")).toBe("0.98 × 1.050.07 (6.90%)");
    expect(shown(root, ".dt-price .qh-last")).toBe("1.00");
    const cv = document.createElement("div");
    cv.className = "cv";
    cv.innerHTML = '<div class="qh-host">its own</div>';
    root.querySelector(".dt-chart")!.append(cv);
    vi.advanceTimersByTime(2000);
    await settle();
    expect(shown(root, ".dt-price")).toBe("");
  });

  it("an old quote is a mark with its reason: no words, nothing is moved, and the figures stay", async () => {
    let age = 0;
    base(["alpaca-paper"], { "/api/schwab/quote": () => ({ ...QUOTE, age_s: age }) });
    at("alpaca-paper");
    const root = await open();
    const row = () => [...root.querySelector(".dt-sizerow")!.children].filter((e) => !(e as HTMLElement).hidden);
    const [before, head] = [row(), root.querySelector(".dt-quote")!.children.length];
    expect(shown(root, ".dt-quote .qh-old")).toBe("");
    age = 40;
    vi.advanceTimersByTime(2000);
    await settle();
    const mark = root.querySelector(".dt-quote .qh-old") as HTMLElement;
    expect([mark.textContent, mark.title]).toEqual(["old", "Nothing is priced or sized from this quote: 40 s old."]);
    expect(root.querySelector(".dt-price")!.classList.contains("price-old")).toBe(true);
    expect(shown(root, ".dt-quote")).toContain("0.98 × 1.05");
    expect(root.textContent).not.toContain("Not priced from");
    expect(root.querySelector(".dt-quote")!.children.length).toBe(head);
    // What fills the empty limits from the old price comes after all that stood there.
    expect(row().slice(0, before.length)).toEqual(before);
  });

  it("no quote at all is a mark, and said once", async () => {
    base(["alpaca-paper"], { "/api/schwab/quote": { error: "no such symbol" } });
    at("alpaca-paper");
    const root = await open();
    expect([shown(root, ".dt-quote"), shown(root, ".dt-price")]).toEqual(["no quote", ""]);
    expect(sayOnce.mock.calls.filter(([key]) => key === "quote.none")[0][1]).toBe("No quote for ABC: no such symbol");
  });

  it("the account is named once, LIVE with REAL MONEY even while it cannot be read", async () => {
    let down = false;
    base(["alpaca-live"], { "/api/alpaca/live/ticket": () => (down ? { error: "down" } : { on: true, mode: "live", positions: [], orders: [], account: { masked: "LV…34", key: "KL" } }) });
    at("alpaca-live");
    const root = await open();
    const says = () => [root.querySelectorAll(".tg-banner").length, shown(root, ".dt-acct-hero .dt-bal-mode"), shown(root, ".dt-acct-hero-real"), shown(root, ".dt-acct-hero-name")];
    expect(says()).toEqual([0, "LIVE", "REAL MONEY", "LV…34"]);
    down = true;
    vi.advanceTimersByTime(30_000);
    await settle();
    expect(shown(root, ".dt-acct-hero-state")).toBe("STALE");
    expect(says()).toEqual([0, "LIVE", "REAL MONEY", "LV…34 (last read)"]);
  });

  it("the stop, Risk $ and the planned stop share a row, which says the planned stop once", async () => {
    base(["alpaca-paper"]);
    at("alpaca-paper");
    const root = await open();
    const row = root.querySelector(".dt-planrow") as HTMLElement;
    expect(row.textContent).toContain("No stop or target");
    expect((row.querySelector('[name="stop_price"]') as HTMLInputElement).placeholder).toBe("auto 0.85");
    expect(row.querySelector('[name="risk_dollars"]')).not.toBeNull();
    expect(row.textContent!.split("Planned stop")).toHaveLength(2);
  });

  it("grouping, moving and floating stand behind the tile's ⋯; a floating tile says so on it", async () => {
    base(["alpaca-paper"]);
    keep(2, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }, {}]);
    const root = await open();
    const t = root.querySelector(".dt-tile") as HTMLElement;
    const more = t.querySelector(".dt-head .more-btn") as HTMLButtonElement;
    const pop = t.querySelector(".dt-head .fold-pop") as HTMLElement;
    expect([...pop.children].map((b) => b.textContent)).toEqual(["Group…", "◀ Move left", "Move right ▶", "↗ Float"]);
    more.click();
    (t.querySelector(".dt-tile-grp-add") as HTMLButtonElement).click();
    expect(t.querySelector(".dt-head .fold")!.classList.contains("more")).toBe(false);
    const menu = t.querySelector(".dt-grp-menu") as HTMLElement;
    expect([menu.hidden, pop.contains(menu), menu.contains(document.activeElement)]).toEqual([false, false, true]);
    expect(more.textContent).toBe("⋯");
    (t.querySelector(".dt-tile-float") as HTMLButtonElement).click();
    await settle();
    expect(more.textContent).toBe("⋯floating");
  });
});

describe("a Preview's hold is ended at once", () => {
  it("a new Preview ends the old one at the ticket before it asks", async () => {
    let n = 0;
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": ALPACA_POS("60"),
      "POST /api/alpaca/preview": () => ({ ref: `r${++n}`, words: "SELL 60 ABC", mode: "paper" }),
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Close").click();
    await settle();
    button(root, "Close").click();
    await settle();
    const seen = calls.filter((c) => c.method === "POST" && /\/api\/alpaca\/(preview|end)$/.test(c.path)).map((c) => `${c.path} ${c.body.ref ?? ""}`.trim());
    expect(seen).toEqual(["/api/alpaca/preview", "/api/alpaca/end r1", "/api/alpaca/preview"]);
    expect(sendOf(root).hidden).toBe(false);
  });

  it("Clear, a change of account and closing the page each end it; Send does not", async () => {
    let n = 0;
    const calls = base(["alpaca-paper", "webull-paper"], {
      "POST /api/alpaca/preview": () => ({ ref: `r${++n}`, words: "BUY 10 ABC", mode: "paper" }),
      "POST /api/alpaca/send": { ok: true, status: "sent", words: "Sent." },
      "POST /api/webull/preview": { ref: "W1", words: "BUY 1 ABC", live: false, account_id: "W1" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/alpaca/send")).toEqual([{ ref: "r1" }]);
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Clear").click();
    await settle();
    expect(root.textContent).toContain("Cleared: nothing was sent.");
    expect(saysOf(root).hidden).toBe(true);
    button(root, "Tile 1 BUY").click();
    await settle();
    const acct = root.querySelector(".dt-acct") as HTMLSelectElement;
    acct.value = "webull-paper";
    acct.dispatchEvent(new Event("change"));
    await settle();
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r2" }, { ref: "r3" }]);
    (root.querySelector('input[name="qty"]') as HTMLInputElement).value = "1";
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    window.dispatchEvent(new Event("pagehide"));
    await settle();
    expect(bodies(calls, "/api/webull/end")).toEqual([{ ref: "W1" }]);
    expect(posts(calls, "/api/alpaca/send").length).toBe(1);
  });

  it("a Preview whose 2 minutes ran out is ended in the tile, with nothing to end at the ticket", async () => {
    const now = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(now);
    try {
      const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper", hold_for_s: 120 } });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(sendOf(root).hidden).toBe(false);
      clock.mockReturnValue(now + 121_000);
      vi.advanceTimersByTime(2000);
      await settle();
      expect(root.textContent).toContain("The 2 minutes ran out");
      expect(posts(calls, "/api/alpaca/end").length).toBe(0);
      await assertNoSend(root, calls);
    } finally {
      clock.mockRestore();
    }
  });
});

describe("the switch, read again", () => {
  it("off before a Preview: nothing is previewed and the tiles end", async () => {
    let on = true;
    const calls = base(["alpaca-paper"], {
      "/api/daytrade": () => (on ? { on: true } : { status: 404, error: "not found" }),
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    on = false;
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
    expect(root.textContent).toContain(OFF_WORDS);
    expect(root.querySelector(".dt-tile")).toBeNull();
  });

  it("off is read within a minute: the tiles end and their Previews with them", async () => {
    let on = true;
    const calls = base(["alpaca-paper"], {
      "/api/daytrade": () => (on ? { on: true } : { status: 404, error: "not found" }),
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    on = false;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(root.textContent).toContain(OFF_WORDS);
    expect(root.querySelector(".dt-tile")).toBeNull();
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
  });
});

describe("size and what is kept", () => {
  it("the size is emptied when the unit or the account changes", async () => {
    base(["alpaca-paper", "webull-paper"]);
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "dollars", type: "market", size: "500" }]);
    const root = await open();
    expect((root.querySelector('input[name="notional"]') as HTMLInputElement).value).toBe("500");
    button(root, "Shares").click();
    const qty = root.querySelector('input[name="qty"]') as HTMLInputElement;
    expect(qty.value).toBe("");
    qty.value = "50";
    qty.dispatchEvent(new Event("input", { bubbles: true }));
    expect(loadKept().tiles[0].size).toBe("50");
    const acct = root.querySelector(".dt-acct") as HTMLSelectElement;
    acct.value = "webull-paper";
    acct.dispatchEvent(new Event("change"));
    await settle();
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
    expect(loadKept().tiles[0].size).toBe("");
  });

  it("kept fields are checked against what the tile knows", () => {
    expect(checkTile({ symbol: "brk/b", bucket: "nowhere", account: "X", unit: "lots", type: "stop", session: "night", size: "1e9", chart: "1h" })).toEqual(emptyTile());
    expect(checkTile({ symbol: "abc", bucket: "webull-live", unit: "dollars", type: "limit", size: "5" })).toMatchObject({ symbol: "ABC", bucket: "webull-live", unit: "dollars", type: "limit", size: "5" });
    expect(checkTile({ symbol: "abc", bucket: "webull-live", unit: "shares", type: "limit", size: "5", sizeAt: "webull-live|WL" })).toMatchObject({ size: "5", sizeAt: "webull-live|WL" });
    expect(checkTile({ bucket: "alpaca-live", type: "limit" }).type).toBe("limit");
    expect(checkTile("junk")).toEqual(emptyTile());
  });

  it("each tile writes only its own part, and a pop-out keeps its own", async () => {
    base([]);
    keep(2, [{ symbol: "ABC" }, { symbol: "DEF" }]);
    const root = await open();
    const other = loadKept();
    other.tiles[1] = { ...other.tiles[1], symbol: "XYZ" };
    localStorage.setItem(KEPT, JSON.stringify(other));
    const sym = root.querySelector(".dt-sym") as HTMLInputElement;
    sym.value = "QQQ";
    sym.dispatchEvent(new Event("change"));
    expect(loadKept().tiles.slice(0, 2).map((t) => t.symbol)).toEqual(["QQQ", "XYZ"]);
    document.body.replaceChildren();
    vi.advanceTimersByTime(2000);
    history.replaceState(null, "", "/daytrade?w=1");
    try {
      const pop = await open();
      const s2 = pop.querySelector(".dt-sym") as HTMLInputElement;
      expect(s2.value).toBe("QQQ");
      s2.value = "SPY";
      s2.dispatchEvent(new Event("change"));
      expect(loadKept(KEPT_POP).tiles[0].symbol).toBe("SPY");
      expect(loadKept().tiles[0].symbol).toBe("QQQ");
    } finally {
      history.replaceState(null, "", "/");
    }
  });
});

function later<T = any>() {
  let done!: (v: T) => void;
  const p = new Promise<T>((r) => (done = r));
  return { p, done };
}

describe("an answer that comes back after a change", () => {
  it("a Preview answer dropped by a change on its way is ended at the ticket at once", async () => {
    const answer = later();
    const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": () => answer.p, "POST /api/alpaca/end": { ok: true } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    const qty = root.querySelector('input[name="qty"]') as HTMLInputElement;
    qty.value = "11";
    qty.dispatchEvent(new Event("input", { bubbles: true }));
    answer.done({ ref: "late1", words: "BUY 10 ABC", mode: "paper" });
    await settle();
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "late1" }]);
    await assertNoSend(root, calls);
  });

  it("a Preview that does not say LIVE on a LIVE tile is ended at that ticket", async () => {
    const calls = base(["webull-live"], { "POST /api/webull/live/preview": { ref: "W9", words: "BUY 1 ABC", live: false }, "POST /api/webull/live/end": { ok: true } });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(bodies(calls, "/api/webull/live/end")).toEqual([{ ref: "W9" }]);
    await assertNoSend(root, calls);
  });

  it("a Webull account the list does not name is shown masked beside Send", async () => {
    base(["webull-paper"], {
      "/api/webull/ticket": { on: true, accounts: [{ account_id: "W1", account_type: "CASH" }, { account_id: "ZZZZ98765" }], account: { account_id: "ZZZZ98765" }, positions: [], orders: [] },
      "POST /api/webull/preview": { ref: "W1", words: "BUY 2 ABC", live: false, account_id: "ZZZZ98765" },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "2", sizeAt: "webull-paper|ZZZZ98765" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(saysOf(root).textContent).toBe("Sends: BUY 2 ABC, LIMIT 1.05, DAY, Webull paper · account …\u20608765");
  });

  it("a Preview the ticket bound to another account than the one shown has no Send and is ended", async () => {
    const calls = base(["webull-paper"], { "POST /api/webull/preview": { ref: "W1", words: "BUY 2 ABC", live: false, account_id: "ZZZZ98765" }, "POST /api/webull/end": { ok: true } });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "2" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(root.textContent).toContain("not for the account shown");
    expect(bodies(calls, "/api/webull/end")).toEqual([{ ref: "W1" }]);
    await assertNoSend(root, calls);
  });

  it("a new Preview waits for the old one's end at most END_WAIT_MS", async () => {
    let n = 0;
    const calls = base(["alpaca-paper"], {
      "POST /api/alpaca/preview": () => ({ ref: `r${++n}`, words: "BUY 10 ABC", mode: "paper" }),
      "POST /api/alpaca/end": () => new Promise(() => {}),
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    vi.useRealTimers();
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
    button(root, "Tile 1 BUY").click();
    await vi.advanceTimersByTimeAsync(END_WAIT_MS - 100);
    expect(posts(calls, "/api/alpaca/preview").length).toBe(1);
    await vi.advanceTimersByTimeAsync(200);
    expect(posts(calls, "/api/alpaca/preview").length).toBe(2);
    expect(sendOf(root).hidden).toBe(false);
  });

  it("a page brought back by the back button draws its tiles anew", async () => {
    const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" }, "POST /api/alpaca/end": { ok: true } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    const was = root.querySelector(".dt-tile");
    window.dispatchEvent(new Event("pagehide"));
    await settle();
    const back = new Event("pageshow");
    Object.defineProperty(back, "persisted", { value: true });
    window.dispatchEvent(back);
    await settle();
    const now = root.querySelector(".dt-tile");
    expect(now).not.toBeNull();
    expect(now).not.toBe(was);
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview").length).toBe(1);
    expect(sendOf(root).hidden).toBe(false);
  });
});


const WB2 = (orders: any[], chosen = "WA") => fillView("webull", {
  on: true,
  live: false,
  picker: true,
  accounts: [
    { account_id: "WA", account_type: "CASH", label: "CASH · A" },
    { account_id: "WB", account_type: "CASH", label: "CASH · B" },
  ],
  account: { account_id: chosen, label: chosen === "WA" ? "CASH · A" : "CASH · B", buying_power: 100000 },
  positions_fresh: true,
  positions: [{ symbol: "ABC", qty: "10", free: "10", avg_cost: 1, src: `p ${chosen}` }],
  orders,
});
const SAME = (id: number, account_id: string) => ({ id, account_id, live: false, symbol: "ABC", side: "buy", status: "sent", working: true, limit_price: "1.00", words: "BUY 1 ABC, LIMIT 1.00, DAY, Webull paper", src: `o${id}` });
const sub = (root: ParentNode) => root.querySelector(".dt-sub") as HTMLSelectElement;
const pickSub = (root: ParentNode, v: string) => {
  sub(root).value = v;
  sub(root).dispatchEvent(new Event("change"));
};

describe("a tile acts only in its own resolved account", () => {
  it("two identical orders in two Webull accounts: the tile lists and cancels only its own, and asks naming it", async () => {
    const orders = [SAME(1, "WA"), SAME(2, "WB")];
    const calls = base(["webull-paper"], {
      "/api/webull/ticket": () => WB2(orders, "WB"),
      "POST /api/webull/cancel": { ok: true, words: "Cancel asked." },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", account: "WB", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    const rows = root.querySelectorAll(".dt-ord");
    expect(rows.length).toBe(1);
    button(root, "Cancel: BUY 1 ABC, LIMIT 1.00, DAY, Webull paper").click();
    expect(root.querySelector(".cx.ask")!.textContent).toContain("account CASH · B");
    button(root, "Yes, cancel").click();
    await settle();
    expect(bodies(calls, "/api/webull/cancel")).toEqual([{ id: 2 }]);
  });

  it("after a switch the tile shows and cancels the new account's order only", async () => {
    const orders = [SAME(1, "WA"), SAME(2, "WB")];
    const calls = base(["webull-paper"], { "POST /api/webull/cancel": { ok: true, words: "Cancel asked." } });
    vi.stubGlobal(
      "fetch",
      ((inner) => async (path: string, init: RequestInit = {}) => {
        if (path.startsWith("/api/webull/ticket")) {
          calls.push({ method: "GET", path, body: null });
          return new Response(JSON.stringify(WB2(orders, path.includes("account_id=WB") ? "WB" : "WA")), { status: 200 });
        }
        return inner(path, init);
      })(globalThis.fetch as any),
    );
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", account: "WA", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    pickSub(root, "WB");
    await settle();
    expect(root.querySelectorAll(".dt-ord").length).toBe(1);
    button(root, "Cancel: BUY 1 ABC, LIMIT 1.00, DAY, Webull paper").click();
    button(root, "Yes, cancel").click();
    await settle();
    expect(bodies(calls, "/api/webull/cancel")).toEqual([{ id: 2 }]);
  });

  it("a switch clears the old view, Close and Cancels at once; nothing previews until the new account is read, then with its id", async () => {
    const orders = [SAME(1, "WA"), SAME(2, "WB")];
    const slow = later();
    const calls = base(["webull-paper"], { "POST /api/webull/preview": (b: any) => ({ ref: "R", words: "BUY 1 ABC", live: false, account_id: b.account_id }) });
    vi.stubGlobal(
      "fetch",
      ((inner) => async (path: string, init: RequestInit = {}) => {
        if (path.startsWith("/api/webull/ticket")) {
          calls.push({ method: "GET", path, body: null });
          if (path.includes("account_id=WB")) await slow.p;
          return new Response(JSON.stringify(WB2(orders, path.includes("account_id=WB") ? "WB" : "WA")), { status: 200 });
        }
        return inner(path, init);
      })(globalThis.fetch as any),
    );
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", account: "WA", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    expect(button(root, "Close")).toBeTruthy();
    expect(root.querySelectorAll(".dt-ord").length).toBe(1);
    pickSub(root, "WB");
    expect(button(root, "Close")).toBeUndefined();
    expect(root.querySelectorAll(".dt-ord").length).toBe(0);
    expect(root.querySelector(".dt-pos")!.textContent).toContain("Reading");
    (root.querySelector('input[name="qty"]') as HTMLInputElement).value = "1";
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/webull/preview").length).toBe(0);
    expect(root.textContent).toContain(READING);
    slow.done(null);
    await settle();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(bodies(calls, "/api/webull/preview").map((b) => b.account_id)).toEqual(["WB"]);
    expect(saysOf(root).textContent).toContain("account CASH · B");
  });

  it("a Webull Preview answer that comes back after a switch is ended, and Send does not show", async () => {
    const answer = later();
    const calls = base(["webull-paper"], { "POST /api/webull/preview": () => answer.p, "POST /api/webull/end": { ok: true } });
    vi.stubGlobal(
      "fetch",
      ((inner) => async (path: string, init: RequestInit = {}) => {
        if (path.startsWith("/api/webull/ticket")) return new Response(JSON.stringify(WB2([], path.includes("account_id=WB") ? "WB" : "WA")), { status: 200 });
        return inner(path, init);
      })(globalThis.fetch as any),
    );
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", account: "WA", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    pickSub(root, "WB");
    answer.done({ ref: "RA", words: "BUY 1 ABC", live: false, account_id: "WA" });
    await settle();
    expect(bodies(calls, "/api/webull/end")).toEqual([{ ref: "RA" }]);
    await assertNoSend(root, calls);
  });

});

const ROW = (id: number, status: string, extra: any = {}) => ({ id, symbol: "ABC", side: "buy", status, state: status === "sent" ? "new" : status, working: status === "sent", limit_price: "1.00", words: `BUY ${id} ABC LIMIT 1.00`, src: `table, row ${id}`, ...extra });
/** A ROW's words as its ticket says them. */
const W = (id: number, name = "Alpaca paper") => `BUY ${id} ABC, LIMIT 1.00, DAY, ${name}`;

describe("sending and unclear orders are always listed with their state", () => {
  const newer = Array.from({ length: 31 }, (_, i) => ROW(100 + i, "refused"));

  it("in the tile, outside the history, with Cancel only where its ticket offers one", async () => {
    base(["alpaca-paper", "webull-live"], {
      "/api/alpaca/ticket": { on: true, mode: "paper", positions: [], orders: [...newer, ROW(3, "unclear"), ROW(2, "sending"), ROW(1, "sent")], account: { masked: "PA…12" } },
      "/api/webull/live/ticket": { on: true, accounts: [{ account_id: "WL" }], account: { account_id: "WL" }, positions: [], orders: [ROW(5, "unclear", { account_id: "WL" }), ROW(6, "sending", { account_id: "WL" })] },
    });
    keep(2, [
      { symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" },
      { symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "1" },
    ]);
    const root = await open();
    const [t1, t2] = [...root.querySelectorAll(".dt-tile")] as HTMLElement[];
    const lines1 = [...t1.querySelectorAll(".dt-ord")].map((p) => p.textContent);
    expect(lines1.some((t) => t!.includes(`${W(3)} · unclear: it may be at the broker`))).toBe(true);
    expect(lines1.some((t) => t!.includes(`${W(2)} · sending: it may be at the broker`))).toBe(true);
    expect(t1.querySelectorAll(".cx-btn").length).toBe(1);
    const cancels2 = [...t2.querySelectorAll(".cx-btn")].map((b) => b.getAttribute("aria-label"));
    expect(cancels2).toEqual([`Cancel: ${W(5, "Webull LIVE")}`]);
    expect(t2.textContent).toContain(`${W(6, "Webull LIVE")} · sending`);
  });

  it("on F3, past 31 newer finished rows, and Cancel all mine names only cancellable ids", async () => {
    const calls = base([], { "POST /api/alpaca/cancel": { ok: true, words: "ok" }, "POST /api/webull/live/cancel": { ok: true, words: "ok" } });
    const list = document.createElement("div");
    document.body.append(list);
    alpacaOrders(list, fillView("alpaca", { on: true, mode: "paper", orders: [...newer, ROW(4, "sent"), ROW(3, "unclear"), ROW(2, "sending"), ROW(1, "sent")] }), new CancelCells(), true, "paper");
    expect(list.textContent).toContain(`${W(3)} · unclear`);
    expect(list.textContent).toContain(`${W(2)} · sending`);
    expect([...list.querySelectorAll(".cx-btn[aria-label]")].map((b) => b.getAttribute("aria-label"))).toEqual([`Cancel: ${W(4)}`, `Cancel: ${W(1)}`]);
    button(list, "Cancel all mine").click();
    button(list, "Yes, cancel all").click();
    await settle();
    expect(bodies(calls, "/api/alpaca/cancel")).toEqual([{ id: 4 }, { id: 1 }]);
    const wl = document.createElement("div");
    document.body.append(wl);
    webullOrders(wl, fillView("webull", { on: true, live: true, orders: [...newer, ROW(7, "unclear", { account_id: "WL1234" }), ROW(8, "sending", { account_id: "WL1234" }), ROW(9, "sent", { account_id: "WL1234" })] }), new CancelCells(), true, "live");
    expect(wl.textContent).toContain(`${W(8, "Webull LIVE")} · sending · account …\u20601234`);
    expect([...wl.querySelectorAll(".cx-btn[aria-label]")].map((b) => b.getAttribute("aria-label"))).toEqual([`Cancel: ${W(7, "Webull LIVE")}`, `Cancel: ${W(9, "Webull LIVE")}`]);
    button(wl, "Cancel all mine").click();
    button(wl, "Yes, cancel all (LIVE)").click();
    await settle();
    expect(bodies(calls, "/api/webull/live/cancel")).toEqual([{ id: 7 }, { id: 9 }]);
  });

  it("on the Desk: Webull LIVE has a panel, and sending and unclear rows show", async () => {
    base([], {
      "/api/webull/live/ticket": { on: false, orders: [...newer.map((r) => ({ ...r, account_id: "WL1234" })), ROW(7, "unclear", { account_id: "WL1234" }), ROW(8, "sending", { account_id: "WL1234" })] },
    });
    const el = webullBooksPanel("live");
    document.body.append(el);
    await settle();
    expect(el.hidden).toBe(false);
    expect(el.textContent).toContain("WEBULL LIVE");
    expect(el.textContent).toContain(`${W(7, "Webull LIVE")} · unclear`);
    expect(el.textContent).toContain(`${W(8, "Webull LIVE")} · sending`);
    expect(el.textContent).not.toContain("refused");
  });
});

describe("Close and every change end a pending tap before any field changes", () => {
  it("Close while a BUY Preview is on its way: the BUY never gets a Send and is ended", async () => {
    const answer = later();
    const calls = base(["alpaca-paper"], { "/api/alpaca/ticket": ALPACA_POS("60"), "POST /api/alpaca/preview": () => answer.p, "POST /api/alpaca/end": { ok: true } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Close").click();
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("10");
    answer.done({ ref: "B1", words: "BUY 10 ABC", mode: "paper" });
    await settle();
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "B1" }]);
    await assertNoSend(root, calls);
  });

  it("Close while the gate is read: the BUY is never asked for", async () => {
    const gate = later();
    let n = 0;
    const calls = base(["alpaca-paper"], {
      "/api/daytrade": () => (++n === 2 ? gate.p : { on: true }),
      "/api/alpaca/ticket": ALPACA_POS("60"),
      "POST /api/alpaca/preview": { ref: "S1", words: "SELL 60 ABC", mode: "paper" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Close").click();
    gate.done({ on: true });
    await settle();
    expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
    expect(root.textContent).toContain("tap Close again");
    button(root, "Close").click();
    await settle();
    expect(bodies(calls, "/api/alpaca/preview").map((b) => `${b.side} ${b.qty}`)).toEqual(["sell 60"]);
  });

  it("Close while a LIVE arm is on its way: sends nothing", async () => {
    const arm = later();
    const calls = base(["webull-live"], {
      "/api/webull/live/ticket": { on: true, accounts: [{ account_id: "WL" }], account: { account_id: "WL" }, positions: [{ symbol: "ABC", qty: "5", free: "5", src: "p" }], orders: [] },
      "POST /api/webull/live/preview": { ref: "L1", words: "BUY 1 ABC, Webull LIVE", live: true, account_id: "WL" },
      "POST /api/webull/live/arm": () => arm.p,
      "POST /api/webull/live/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    button(root, "Close").click();
    arm.done({ armed: true, arm_for_s: 60 });
    await settle();
    expect(posts(calls, "/api/webull/live/trading").length).toBe(0);
    expect(posts(calls, "/api/webull/live/send").length).toBe(0);
  });
});

describe("a Send the ticket says is still held keeps its Preview on the tile", () => {
  it("Alpaca and Webull: the ticket's words show, nothing is ended, and Send sends the same ref again", async () => {
    for (const [id, api, extra, still] of [
      ["alpaca-paper", "/api/alpaca", { mode: "paper" }, "Alpaca paper trading is off; the Preview is still held: send again."],
      ["webull-paper", "/api/webull", { live: false, account_id: "W1" }, "Webull paper trading is off; the Preview is still held: send again."],
    ] as const) {
      document.body.replaceChildren();
      const calls = base([id], { [`POST ${api}/preview`]: { ref: "r1", words: "BUY 1 ABC", ...extra }, [`POST ${api}/end`]: { ok: true } });
      let n = 0;
      rawAt(calls, `${api}/send`, () =>
        ++n === 1 ? new Response(JSON.stringify({ error: still, still_held: true }), { status: 400 }) : new Response(JSON.stringify({ ok: true, status: "sent", words: "Sent." }), { status: 200 }),
      );
      keep(1, [{ symbol: "ABC", bucket: id, unit: "shares", type: "limit", size: "1" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      sendOf(root).click();
      await settle();
      const t = root.querySelector(".dt-out")!.textContent ?? "";
      expect(t).toContain(still);
      expect(t).not.toMatch(/nothing was sent|not sent/i);
      expect(posts(calls, `${api}/end`)).toHaveLength(0);
      expect(sendOf(root).hidden).toBe(false);
      sendOf(root).click();
      await settle();
      expect(posts(calls, `${api}/send`).map((c) => c.body)).toEqual([{ ref: "r1" }, { ref: "r1" }]);
    }
  });

  it("a still-held answer after the account changed ends the Preview and offers no Send", async () => {
    const calls = base(["alpaca-paper", "webull-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 1 ABC", mode: "paper" }, "POST /api/alpaca/end": { ok: true } });
    rawAt(calls, "/api/alpaca/send", () => new Response(JSON.stringify({ error: "Alpaca paper trading is off; the Preview is still held: send again.", still_held: true }), { status: 400 }));
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    const sel = root.querySelector(".dt-acct") as HTMLSelectElement;
    sel.value = "webull-paper";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(posts(calls, "/api/alpaca/end").map((c) => c.body)).toContainEqual({ ref: "r1" });
    expect(sendOf(root).hidden).toBe(true);
    expect(document.body.textContent).toContain(HELD_ENDED);
    expect(document.body.textContent).not.toMatch(/send again/i);
  });
});

describe("a Send that fails is never sent again by itself", () => {
  it("a read failure at Send ends the ref; the next Close previews anew and the old ref is sent once only", async () => {
    let n = 0;
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": ALPACA_POS("60"),
      "POST /api/alpaca/preview": () => ({ ref: `c${++n}`, words: "SELL 60 ABC", mode: "paper" }),
      "POST /api/alpaca/send": (b: any) => (b.ref === "c1" ? { status: 400, error: "The paper account could not be read: timeout. Nothing was sent; send again.", not_sent: true } : { ok: true, status: "sent", words: "Sent." }),
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Close").click();
    await settle();
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "c1" }]);
    expect(root.textContent).toContain("This Preview is ended here");
    expect(sendOf(root).hidden).toBe(true);
    button(root, "Close").click();
    await settle();
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/alpaca/send")).toEqual([{ ref: "c1" }, { ref: "c2" }]);
  });

  it("a lost answer says the order may be out, and nothing is sent again", async () => {
    const calls = base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/send": { status: 502, error: "bad gateway" },
      "POST /api/alpaca/end": { status: 400, error: "nothing ended" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    expect(root.textContent).toContain(MAY_BE_OUT);
    expect(sendOf(root).hidden).toBe(true);
    sendOf(root).click();
    await settle();
    expect(posts(calls, "/api/alpaca/send").length).toBe(1);
  });
});

describe("fix-soon: prices, reads, sizes, precision, release, listing", () => {
  it("a new symbol drops a typed limit and the typed stop; no ask leaves the BUY price empty", async () => {
    base(["alpaca-paper"], { "/api/schwab/quote": (_: any) => ({ bid: 2.0, src: "q" }) });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    const buy = root.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement;
    buy.dataset.auto = "0";
    buy.value = "9.99";
    buy.dispatchEvent(new Event("input", { bubbles: true }));
    const stop = root.querySelector('input[name="stop_price"]') as HTMLInputElement;
    stop.value = "9.50";
    const sym = root.querySelector(".dt-sym") as HTMLInputElement;
    sym.value = "XYZ";
    sym.dispatchEvent(new Event("change"));
    await settle();
    expect(buy.value).toBe("");
    expect(stop.value).toBe("");
    expect((root.querySelector('[aria-label="Tile 1 SELL limit"]') as HTMLInputElement).value).toBe("2.00");
  });

  it("a failed read keeps the last view and says so; an unfresh one has a mark by the position, no sentence", async () => {
    let fail = false;
    base(["alpaca-paper"], { "/api/alpaca/ticket": () => (fail ? { status: 503, error: "down" } : { ...ALPACA_POS("60"), positions_fresh: false }) });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    const mark = root.querySelector(".dt-pos .qh-old") as HTMLElement;
    expect([mark.textContent, mark.title]).toEqual(["old", "The positions are not fresh: the next read is within 10 seconds."]);
    expect(root.textContent).not.toContain("not fresh");
    expect(sayOnce).not.toHaveBeenCalledWith("daytrade.not-read", expect.anything(), expect.anything());
    fail = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(root.querySelector(".dt-pos")!.textContent).toContain("Not read now (down)");
  });

  it("a failed read with nothing held or working in the symbol: a mark, and said once instead of a sentence that stays", async () => {
    let fail = false;
    base(["alpaca-paper"], { "/api/alpaca/ticket": () => (fail ? { status: 503, error: "down" } : ALPACA_POS("60")) });
    keep(1, [{ symbol: "XYZ", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    const pos = root.querySelector(".dt-pos") as HTMLElement;
    expect(pos.textContent).toBe("No position");
    fail = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(pos.textContent).toBe("No positionold");
    expect((pos.querySelector(".qh-old") as HTMLElement).title).toContain("Not read now (down)");
    const said = sayOnce.mock.calls.filter(([key]) => key === "daytrade.not-read");
    expect(said[0][1]).toContain("Alpaca paper: Not read now (down)");
    expect(said[0][2].still()).toBe(true);
    // The account still says so, and its symbol still held keeps the sentence.
    expect(root.querySelector(".dt-acct-hero-state")!.textContent).toBe("STALE");
    const sym = root.querySelector(".dt-sym") as HTMLInputElement;
    sym.value = "ABC";
    sym.dispatchEvent(new Event("change"));
    await settle();
    expect(pos.textContent).toContain("Not read now (down)");
  });

  it("Shares, then %, then Extended: no earlier share size comes back", async () => {
    base(["alpaca-paper"]);
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "40" }]);
    const root = await open();
    button(root, "%").click();
    const pct = root.querySelector('input[name="percent"]') as HTMLInputElement;
    pct.value = "5";
    pct.dispatchEvent(new Event("input", { bubbles: true }));
    const ses = root.querySelector(".dt-session") as HTMLSelectElement;
    ses.value = "extended";
    ses.dispatchEvent(new Event("change"));
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
    expect(loadKept().tiles[0]).toMatchObject({ unit: "shares", size: "" });
  });

  it("Close takes the free quantity to the places each ticket takes, never rounding up", () => {
    expect(cutQty("0.123456789123", 9)).toBe("0.123456789");
    expect(cutQty("0.12346", 4)).toBe("0.1234");
    expect(closeQty(bucketOf("alpaca-paper")!, "0.12346")).toEqual({ qty: "0.12346", left: null });
    expect(closeQty(bucketOf("webull-paper")!, "0.1234567")).toEqual({ qty: "0.12345", left: null });
    expect(closeQty(bucketOf("webull-paper")!, "3.999999")).toEqual({ qty: "3", left: "0.99999" });
    expect(closeQty(bucketOf("alpaca-paper")!, 60)).toEqual({ qty: "60", left: null });
  });

  it("an end whose answer did not come back is said", async () => {
    base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" }, "POST /api/alpaca/end": { status: 500, error: "x" } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Clear").click();
    await settle();
    expect(root.textContent).toContain(UNCONFIRMED);
  });

  it("the switch read off takes the page out of the menu", async () => {
    let on = true;
    base(["alpaca-paper"], { "/api/daytrade": () => (on ? { on: true } : { status: 404, error: "not found" }) });
    listAddon("/daytrade", true);
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    await open();
    on = false;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(listedPages().some((p) => p.path === "/daytrade")).toBe(false);
  });
});

const broke = (): Response => ({ status: 200, json: () => Promise.reject(new Error("cut off")) }) as unknown as Response;
const BROKEN: [string, () => Response][] = [
  ["a body that breaks off", broke],
  ["malformed JSON", () => new Response("{", { status: 200 })],
  ["a 200 with no outcome", () => new Response(JSON.stringify({ ok: true }), { status: 200 })],
  ["not ok with blank words", () => new Response(JSON.stringify({ ok: false, words: "" }), { status: 200 })],
  ["ok with status refused", () => new Response(JSON.stringify({ ok: true, status: "refused", words: "Refused." }), { status: 200 })],
  ["no status", () => new Response(JSON.stringify({ ok: true, words: "Sent." }), { status: 200 })],
  ["not ok, status sent", () => new Response(JSON.stringify({ ok: false, status: "sent", words: "Sent." }), { status: 200 })],
];

function rawAt(calls: Call[], path: string, make: () => Response) {
  vi.stubGlobal(
    "fetch",
    ((inner) => async (p: string, init: RequestInit = {}) => {
      if (p === path && init.method === "POST") {
        calls.push({ method: "POST", path: p, body: init.body ? JSON.parse(String(init.body)) : null });
        return make();
      }
      return inner(p, init);
    })(globalThis.fetch as any),
  );
}

describe("an answer to Send or Confirm that cannot be read says the order may be out", () => {
  for (const [what, make] of BROKEN) {
    it(`Alpaca and Webull Send: ${what}`, async () => {
      for (const [id, api, extra] of [
        ["alpaca-paper", "/api/alpaca", { mode: "paper" }],
        ["webull-paper", "/api/webull", { live: false, account_id: "W1" }],
      ] as const) {
        document.body.replaceChildren();
        const calls = base([id], { [`POST ${api}/preview`]: { ref: "r1", words: "BUY 1 ABC", ...extra }, [`POST ${api}/end`]: { ok: true } });
        rawAt(calls, `${api}/send`, make);
        keep(1, [{ symbol: "ABC", bucket: id, unit: "shares", type: "limit", size: "1" }]);
        const root = await open();
        button(root, "Tile 1 BUY").click();
        await settle();
        sendOf(root).click();
        await settle();
        const t = root.querySelector(".dt-out")!.textContent ?? "";
        expect(t).toContain(MAY_BE_OUT);
        expect(t).not.toContain("Not sent");
        sendOf(root).click();
        await settle();
        expect(posts(calls, `${api}/send`).length).toBe(1);
      }
    });

    it(`Webull LIVE Send: ${what}`, async () => {
      const calls = base(["webull-live"], {
        "POST /api/webull/live/preview": { ref: "L1", words: "BUY 1 ABC, Webull LIVE", live: true, account_id: "WL" },
        "POST /api/webull/live/arm": { armed: true, until: "2099-01-01T00:00:00Z", arm_for_s: 60, words: "Armed." },
        "/api/webull/live/trading": { on: true },
        "POST /api/webull/live/end": { ok: true },
      });
      rawAt(calls, "/api/webull/live/send", make);
      keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "1" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      sendOf(root).click();
      await settle();
      const t = root.querySelector(".dt-out")!.textContent ?? "";
      expect(t).toContain(MAY_BE_OUT);
      expect(t).not.toContain("Not sent");
      expect(sendOf(root).hidden).toBe(true);
      expect(posts(calls, "/api/webull/live/send").length).toBe(1);
    });
  }
});

describe("a Preview or arm answer that is not whole gives no Send", () => {
  const HALF: [string, any][] = [
    ["no ref", { words: "BUY 1 ABC", mode: "paper" }],
    ["blank words", { ref: "r1", words: " ", mode: "paper" }],
    ["not an object", ["r1"]],
  ];
  for (const [what, answer] of HALF) {
    it(`Preview with ${what}`, async () => {
      const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": answer, "POST /api/alpaca/end": { ok: true } });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(root.textContent).toContain(PREVIEW_NOT_READ);
      await assertNoSend(root, calls);
    });
  }

  it("an arm answer with no time ends Preview and sends nothing", async () => {
    const calls = base(["alpaca-live"], {
      "POST /api/alpaca/live/preview": { ref: "L1", words: "BUY $50 of ABC", mode: "live" },
      "POST /api/alpaca/live/arm": raw({ ok: true }),
      "POST /api/alpaca/live/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-live", unit: "dollars", type: "market", size: "50" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    expect(root.textContent).toContain(ARM_NOT_READ);
    expect(sendOf(root).hidden).toBe(true);
    expect(posts(calls, "/api/alpaca/live/send").length).toBe(0);
  });
});

describe("a Send answer that comes after its tile changed", () => {
  it("after a change of account: a page notice with the order's words and the answer, never in the tile", async () => {
    const answer = later();
    const calls = base(["alpaca-paper", "webull-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/send": () => answer.p,
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    const acct = root.querySelector(".dt-acct") as HTMLSelectElement;
    acct.value = "webull-paper";
    acct.dispatchEvent(new Event("change"));
    await settle();
    answer.done({ ok: true, status: "sent", words: "Sent: accepted." });
    await settle();
    const n = orderNotices()!.textContent ?? "";
    expect(n).toContain("Tile 1 · Alpaca paper");
    expect(n).toContain("BUY 10 ABC");
    expect(n).toContain("Sent: accepted.");
    expect(root.querySelector(".dt-out")!.textContent).not.toContain("Sent: accepted.");
    expect(posts(calls, "/api/alpaca/send").length).toBe(1);
  });

  it("after a change of symbol, a lost answer: the notice names where to look", async () => {
    const answer = later();
    base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/send": () => answer.p,
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    const sym = root.querySelector(".dt-sym") as HTMLInputElement;
    sym.value = "XYZ";
    sym.dispatchEvent(new Event("change"));
    await settle();
    answer.done({ status: 502 });
    await settle();
    const n = orderNotices()!.textContent ?? "";
    expect(n).toContain("BUY 10 ABC");
    expect(n).toContain("the Alpaca paper orders (this tile, and the ticket page F3)");
    expect(root.querySelector(".dt-out")!.textContent).not.toContain("may be out");
  });
});

describe("a failed read or an account not resolved keeps the last pending rows in sight", () => {
  const VIEW = { on: true, mode: "paper", positions: [], orders: [ROW(3, "unclear"), ROW(2, "sending"), ROW(1, "sent")], account: { masked: "PA…12" } };
  const cancels = (root: ParentNode) => [...root.querySelectorAll("button")].filter((b) => (b.getAttribute("aria-label") ?? "").startsWith("Cancel"));

  it("a failed read: stale, said, no Cancel; the live list comes back on recovery", async () => {
    let fail = false;
    base(["alpaca-paper"], { "/api/alpaca/ticket": () => (fail ? { status: 500, error: "Alpaca did not answer" } : VIEW) });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    expect(cancels(root).length).toBeGreaterThan(0);
    fail = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    const tile = () => root.querySelector(".dt-tile")!.textContent ?? "";
    const t = tile();
    expect(t).toContain("Alpaca did not answer");
    expect(t).toContain("no Close or Cancel until it is read again");
    for (const id of [3, 2, 1]) expect(t).toContain(`BUY ${id} ABC`);
    expect(cancels(root).length).toBe(0);
    fail = false;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(tile()).not.toContain("no Close or Cancel until it is read again");
    expect(tile()).toContain("BUY 3 ABC,");
    expect(cancels(root).length).toBeGreaterThan(0);
  });

  it("an account not resolved: the last rows stay, stale, with the problem said", async () => {
    let chosen = "WA";
    base(["webull-paper"], { "/api/webull/ticket": () => ({ ...WB2([SAME(1, "WA")], chosen), problem: chosen === "WA" ? undefined : "Webull could not say which account" }) });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", account: "WA", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    expect(root.querySelectorAll(".dt-ord").length).toBe(1);
    chosen = "WB";
    vi.advanceTimersByTime(10_000);
    await settle();
    const t = root.querySelector(".dt-tile")!.textContent ?? "";
    expect(t).toContain("As last read, account CASH · A");
    expect(t).toContain("BUY 1 ABC, LIMIT 1.00, DAY, Webull paper");
    expect(cancels(root).length).toBe(0);
  });
});

describe("the account is pinned before any wait", () => {
  it("the default account moving while a tap waits on the switch previews nothing for the other account", async () => {
    const gate = later();
    let slow = false;
    let chosen = "WA";
    const view = () => {
      const v = WB2([], chosen);
      return chosen === "WA" ? v : { ...v, accounts: [...v.accounts].reverse() };
    };
    const calls = base(["webull-paper"], {
      "/api/daytrade": () => (slow ? gate.p : { on: true }),
      "/api/webull/ticket": view,
      "POST /api/webull/preview": (b: any) => ({ ref: "R", words: "BUY 1 ABC", live: false, account_id: b.account_id }),
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "1", sizeAt: "webull-paper|WA" }]);
    const root = await open();
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("1");
    slow = true;
    button(root, "Tile 1 BUY").click();
    await settle();
    chosen = "WB";
    vi.advanceTimersByTime(10_000);
    await settle();
    gate.done({ on: true });
    await settle();
    expect(posts(calls, "/api/webull/preview").length).toBe(0);
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
  });

  it("Close pins its account: a change while it waits previews nothing", async () => {
    const gate = later();
    let slow = false;
    const calls = base(["alpaca-paper", "webull-paper"], {
      "/api/daytrade": () => (slow ? gate.p : { on: true }),
      "/api/alpaca/ticket": ALPACA_POS("100"),
      "POST /api/alpaca/preview": { ref: "r1", words: "SELL 100 ABC", mode: "paper" },
      "POST /api/webull/preview": { ref: "W1", words: "SELL 100 ABC", live: false, account_id: "W1" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    slow = true;
    button(root, "Close").click();
    await settle();
    const acct = root.querySelector(".dt-acct") as HTMLSelectElement;
    acct.value = "webull-paper";
    acct.dispatchEvent(new Event("change"));
    await settle();
    gate.done({ on: true });
    await settle();
    expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
    expect(posts(calls, "/api/webull/preview").length).toBe(0);
  });
});

describe("the size shown is the size previewed", () => {
  it("a moving ask with a fixed stop: the sized shares follow it, and a typed size is kept", async () => {
    let ask = 10;
    const calls = base(["alpaca-paper"], {
      "/api/schwab/quote": () => ({ ...QUOTE, last: ask, bid: ask - 0.1, ask }),
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY", mode: "paper" },
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    const set = (name: string, v: string) => {
      const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
    };
    set("risk_dollars", "10");
    set("stop_price", "9");
    expect(root.querySelector(".tg-status")!.textContent).toContain("Sized: 10 sh");
    ask = 11;
    vi.advanceTimersByTime(2000);
    await settle();
    expect(root.querySelector(".tg-status")!.textContent).toContain("Sized: 5 sh");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview")[0].body).toMatchObject({ qty: "5", limit_price: "11.00" });
    button(root, "Clear").click();
    await settle();
    set("qty", "7");
    ask = 12;
    vi.advanceTimersByTime(2000);
    await settle();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview")[1].body).toMatchObject({ qty: "7", limit_price: "12.00" });
  });
});

describe.each([["alpaca-paper", "/api/alpaca"], ["alpaca-live", "/api/alpaca/live"]] as const)("the hours at %s", (id, at) => {
  const live = id === "alpaca-live";
  afterEach(() => setServerPhase(null));
  const said = (root: HTMLElement) => root.querySelector(".dt-out")!.textContent ?? "";
  const ses = (root: HTMLElement) => root.querySelector(".dt-session") as HTMLSelectElement;
  const unit = (root: HTMLElement) => [...root.querySelectorAll<HTMLButtonElement>('.dt-sizerow button[aria-pressed="true"]')].map((b) => b.textContent);
  const world = (phase: string, free = "0", extra: Record<string, any> = {}) =>
    base([id], {
      [`${at}/ticket`]: { on: true, mode: live ? "live" : "paper", phase, positions: Number(free) ? [{ symbol: "ABC", qty: free, free, avg_cost: 0.9, src: "p" }] : [], orders: [], account: { masked: "A…1" } },
      [`POST ${at}/preview`]: { ref: "h1", mode: live ? "live" : "paper" },
      [`POST ${at}/end`]: { ok: true },
      ...extra,
    });
  const tile = (over: any = {}) => keep(1, [{ symbol: "ABC", bucket: id, unit: "shares", type: "limit", size: "", ...over }]);

  it.each([["pre", "extended"], ["post", "extended"], ["night", "overnight"]])("BUY in %s goes as whole shares at a limit, session %s", async (phase, session) => {
    const calls = world(phase);
    tile({ session, size: "10" });
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(bodies(calls, `${at}/preview`)).toEqual([expect.objectContaining({ symbol: "ABC", side: "buy", order_type: "limit", qty: "10", limit_price: "1.05", session })]);
    expect(sendOf(root).hidden).toBe(false);
  });

  it("another session picked ends the Preview", async () => {
    const calls = world("post");
    tile({ session: "extended", size: "10" });
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    ses(root).value = "overnight";
    ses(root).dispatchEvent(new Event("change"));
    await settle();
    await assertNoSend(root, calls);
  });

  it("an answer for another session is not used", async () => {
    const calls = world("post", "0", { [`POST ${at}/preview`]: { ref: "h1", mode: live ? "live" : "paper", terms: { side: "buy", symbol: "ABC", qty: "10", notional: null, order_type: "limit", limit_price: "1.05", session: "regular" } } });
    tile({ session: "extended", size: "10" });
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(said(root)).toContain(PREVIEW_NOT_READ);
    await assertNoSend(root, calls);
  });

  it("Close of 5.42 outside regular hours sells 5 at a limit and says what stays", async () => {
    const calls = world("post", "5.42");
    tile();
    const root = await open();
    button(root, "Close").click();
    await settle();
    expect(bodies(calls, `${at}/preview`)).toEqual([expect.objectContaining({ side: "sell", order_type: "limit", qty: "5", limit_price: "0.98", session: "extended" })]);
    expect(said(root)).toContain("0.42 share stays: it can only be sold in regular hours.");
  });

  it("Close of 0.42 outside regular hours asks for nothing and says why", async () => {
    const calls = world("post", "0.42");
    tile();
    const root = await open();
    button(root, "Close").click();
    await settle();
    expect(bodies(calls, `${at}/preview`)).toEqual([]);
    expect(said(root)).toContain("0.42 share can't be sold now: outside regular hours only whole shares sell.");
  });

  it("Close of 5.42 in regular hours sells all of it at MARKET and says so", async () => {
    const calls = world("regular", "5.42");
    tile();
    const root = await open();
    button(root, "Close").click();
    await settle();
    expect(bodies(calls, `${at}/preview`)).toEqual([{ symbol: "ABC", side: "sell", order_type: "market", qty: "5.42", account_key: expect.any(String) }]);
    expect(said(root)).toContain("Part of a share sells at MARKET only.");
  });

  if (live) {
    it("a tile on dollars goes to empty shares after the close, says why, and is back on dollars at the open", async () => {
      world("post");
      tile({ unit: "dollars", type: "market", size: "100" });
      const root = await open();
      expect(unit(root)[0]).toBe("Shares");
      expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
      expect(said(root)).toContain("Outside regular hours the size is in whole shares, at a LIMIT.");
      expect(loadKept().tiles[0]).toMatchObject({ unit: "dollars", size: "" });
      window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "regular" } }));
      expect(ses(root).value).toBe("regular");
      expect(unit(root)[0]).toBe("$");
    });

    it("the close comes while a Preview is held: it stays, and the next tap never asks in the old hours", async () => {
      const calls = world("regular");
      tile({ unit: "dollars", type: "market", size: "100" });
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(sendOf(root).hidden).toBe(false);
      window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "post" } }));
      expect([ses(root).value, sendOf(root).hidden, unit(root)[0]]).toEqual(["regular", false, "$"]);
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(bodies(calls, `${at}/preview`)).toHaveLength(1);
      expect(said(root)).toContain("The market hours changed");
      expect([ses(root).value, unit(root)[0]]).toEqual(["extended", "Shares"]);
    });

    const clock = (phase: string) => window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase } }));

    it.each([["no quote", { problem: "signed out" }], ["a quote", {}]])("shares at MARKET are at a limit through the night, and Close at the open is at MARKET again with %s", async (_n, quote) => {
      const calls = world("regular", "5", "problem" in quote ? { "/api/schwab/quote": quote } : {});
      tile({ type: "market" });
      const root = await open();
      for (const phase of ["post", "night", "pre"]) {
        clock(phase);
        expect(unit(root).slice(0, 2)).toEqual(["Shares", "Limit"]);
        expect(loadKept().tiles[0]).toMatchObject({ unit: "shares", type: "market" });
      }
      clock("regular");
      expect(unit(root).slice(0, 2)).toEqual(["Shares", "Market"]);
      button(root, "Close").click();
      await settle();
      expect(bodies(calls, `${at}/preview`)).toEqual([{ symbol: "ABC", side: "sell", order_type: "market", qty: "5", account_key: expect.any(String) }]);
    });

    it("Close's own shares on a tile of dollars after the close do not hold it at LIMIT: Close at the open is at MARKET", async () => {
      const calls = world("regular", "5", { "/api/schwab/quote": { bid: 0.98, ask: 1.05, last: 1 } });
      tile({ unit: "dollars", type: "market" });
      const root = await open();
      clock("post");
      button(root, "Close").click();
      await settle();
      button(root, "Clear").click();
      await settle();
      expect(loadKept().tiles[0]).toMatchObject({ type: "market", size: "5" });
      clock("regular");
      button(root, "Close").click();
      await settle();
      expect(bodies(calls, `${at}/preview`).map((b: any) => [b.order_type, b.qty])).toEqual([["limit", "5"], ["market", "5"]]);
    });

    it("a tile opened after the close on shares at MARKET is back at MARKET at the open", async () => {
      world("night");
      tile({ type: "market", session: "overnight", size: "10" });
      const root = await open();
      expect(unit(root).slice(0, 2)).toEqual(["Shares", "Limit"]);
      clock("regular");
      expect(unit(root).slice(0, 2)).toEqual(["Shares", "Market"]);
      expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("10");
    });

    it.each([
      ["Limit tapped", (root: HTMLElement) => button(root, "Limit").click()],
      ["a price set by hand", (root: HTMLElement) => (root.querySelector(".dt-track-btn") as HTMLElement).click()],
    ])("%s while locked to LIMIT is a pick: it stays at the open", async (_n, pick) => {
      world("post");
      tile({ type: "market" });
      const root = await open();
      pick(root);
      clock("regular");
      expect(unit(root).slice(0, 2)).toEqual(["Shares", "Limit"]);
    });

    it("shares typed in place of dollars before the open stay at a limit", async () => {
      world("pre");
      tile({ unit: "dollars", type: "market" });
      const root = await open();
      const qty = root.querySelector('input[name="qty"]') as HTMLInputElement;
      qty.value = "3";
      qty.dispatchEvent(new Event("input", { bubbles: true }));
      clock("regular");
      expect(unit(root).slice(0, 2)).toEqual(["Shares", "Limit"]);
    });

    it("PAPER's 100 shares are never LIVE's: dollars, and no size", async () => {
      base(["alpaca-paper", "alpaca-live"]);
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "100" }]);
      const root = await open();
      const pick = root.querySelector(".dt-acct") as HTMLSelectElement;
      pick.value = "alpaca-live";
      pick.dispatchEvent(new Event("change"));
      await settle();
      expect(loadKept().tiles[0]).toMatchObject({ bucket: "alpaca-live", unit: "dollars", size: "" });
      for (const n of ["qty", "notional"]) expect((root.querySelector(`input[name="${n}"]`) as HTMLInputElement).value).toBe("");
    });
  }
});

describe("Close from percent changes the unit in place", () => {
  for (const layout of [1, 2]) {
    it(`a typed SELL limit and the account stay, and the Preview opens (${layout} tile${layout > 1 ? "s" : ""} on the account)`, async () => {
      const calls = base(["webull-paper"], {
        "/api/webull/ticket": () => WB2([], "WA"),
        "POST /api/webull/preview": (b: any) => ({ ref: "R", words: "SELL 10 ABC", live: false, account_id: b.account_id }),
      });
      const t = { symbol: "ABC", bucket: "webull-paper", account: "WA", unit: "percent", type: "limit", size: "50" };
      keep(layout, Array.from({ length: layout }, () => t));
      const root = await open();
      const tile = root.querySelector(".dt-tile") as HTMLElement;
      const sell = tile.querySelector('input[aria-label="Tile 1 SELL limit"]') as HTMLInputElement;
      sell.dataset.auto = "0";
      sell.value = "1.23";
      button(tile, "Close").click();
      await settle();
      expect(bodies(calls, "/api/webull/preview")).toEqual([expect.objectContaining({ side: "sell", qty: "10", limit_price: "1.23", account_id: "WA" })]);
      expect(sendOf(tile).hidden).toBe(false);
    });
  }
});

describe("a Preview's end that is not confirmed is said", () => {
  it("an end answered 401 is not taken as ended, and the next Preview still says so", async () => {
    base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/end": { status: 401, error: "Log in again." },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Clear").click();
    await settle();
    expect(root.querySelector(".dt-out")!.textContent).toContain(UNCONFIRMED);
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(root.querySelector(".dt-out")!.textContent).toContain(UNCONFIRMED);
  });

  it("a refused Send whose end fails says the refusal and that the hold may still run", async () => {
    const calls = base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/send": { error: "Over the day's limit: not sent.", not_sent: true },
      "POST /api/alpaca/end": { status: 500, error: "store busy" },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    const t = root.querySelector(".dt-out")!.textContent ?? "";
    expect(t).toContain("Over the day's limit: not sent.");
    expect(t).toContain(UNCONFIRMED);
    expect(t).not.toContain("This Preview is ended here");
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
  });
});

const WL2 = (chosen: string) => fillView("webull", {
  on: true,
  live: true,
  picker: true,
  accounts: [
    { account_id: "LA", account_type: "CASH", label: "CASH · LA" },
    { account_id: "LB", account_type: "CASH", label: "CASH · LB" },
  ],
  account: { account_id: chosen, buying_power: 100000 },
  positions_fresh: true,
  positions: [{ symbol: "ABC", qty: "5", free: "5", src: "p" }],
  orders: [],
});

describe("a LIVE Send acts only for what it was armed for", () => {
  it("Close during Send's read of the switch sends nothing", async () => {
    const sw = later();
    let slow = false;
    const calls = base(["webull-live"], {
      "/api/webull/live/ticket": WL2("LA"),
      "/api/webull/live/trading": () => (slow ? sw.p : { on: true }),
      "POST /api/webull/live/preview": { ref: "L1", words: "BUY 1 ABC, Webull LIVE", live: true, account_id: "LA" },
      "POST /api/webull/live/arm": { armed: true, arm_for_s: 60 },
      "POST /api/webull/live/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", account: "LA", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    slow = true;
    sendOf(root).click();
    await settle();
    button(root, "Close").click();
    sw.done({ on: true });
    await settle();
    expect(posts(calls, "/api/webull/live/send").length).toBe(0);
  });

  it("a switch of account while the arm is on its way: ends Preview, nothing sent", async () => {
    const arm = later();
    const calls = base(["webull-live"], {
      "/api/webull/live/ticket": (b: any) => b,
      "POST /api/webull/live/preview": { ref: "L1", words: "BUY 1 ABC, Webull LIVE", live: true, account_id: "LA" },
      "POST /api/webull/live/arm": () => arm.p,
      "POST /api/webull/live/end": { ok: true },
    });
    vi.stubGlobal(
      "fetch",
      ((inner) => async (path: string, init: RequestInit = {}) => {
        if (path.startsWith("/api/webull/live/ticket")) return new Response(JSON.stringify(WL2(path.includes("account_id=LB") ? "LB" : "LA")), { status: 200 });
        return inner(path, init);
      })(globalThis.fetch as any),
    );
    keep(1, [{ symbol: "ABC", bucket: "webull-live", account: "LA", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    pickSub(root, "LB");
    arm.done({ armed: true, arm_for_s: 60 });
    await settle();
    expect(sendOf(root).hidden).toBe(true);
    expect(posts(calls, "/api/webull/live/send").length).toBe(0);
  });
});

describe("an answer whose tile is gone still shows", () => {
  it("the screen switched off while a Send is on its way: the answer shows above the off words", async () => {
    const answer = later();
    let on = true;
    base(["alpaca-paper"], {
      "/api/daytrade": () => (on ? { on: true } : { status: 404, error: "not found" }),
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/send": () => answer.p,
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    on = false;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(root.textContent).toContain(OFF_WORDS);
    expect(orderNotices()!.textContent).toContain("A Send was on its way when the screen went off");
    answer.done({ ok: true, status: "sent", words: "Sent: accepted." });
    await settle();
    const n = orderNotices()!;
    expect(n.isConnected).toBe(true);
    expect(n.textContent).toContain("BUY 10 ABC");
    expect(n.textContent).toContain("Sent: accepted.");
  });

  it("a tile taken away by a smaller layout: its Send's answer shows at the top", async () => {
    const answer = later();
    base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/send": () => answer.p,
      "POST /api/alpaca/end": { ok: true },
    });
    keep(2, [{ symbol: "DEF" }, { symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    const t2 = root.querySelectorAll(".dt-tile")[1] as HTMLElement;
    button(t2, "Tile 2 BUY").click();
    await settle();
    sendOf(t2).click();
    await settle();
    button(root, "1").click();
    await settle();
    answer.done({ status: 502 });
    await settle();
    const n = orderNotices()!.textContent ?? "";
    expect(n).toContain("BUY 10 ABC");
    expect(n).toContain("may be out");
  });
});

describe("pending rows through the switch timer, broken reads and off", () => {
  const VIEW = { on: true, mode: "paper", positions: [], orders: [ROW(3, "unclear"), ROW(1, "sent")], account: { masked: "PA…12" } };

  it("a switch read that fails keeps the tiles and their rows", async () => {
    let fail = false;
    base(["alpaca-paper"], { "/api/alpaca/ticket": VIEW, "/api/alpaca/trading": () => (fail ? { status: 500, error: "down" } : { on: true }) });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    fail = true;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(root.querySelector(".dt-tile")).not.toBeNull();
    expect(root.textContent).toContain("BUY 3 ABC,");
  });

  it("a 200 that is not a view keeps the last rows, stale, with no Cancel", async () => {
    let broken = false;
    base(["alpaca-paper"], { "/api/alpaca/ticket": () => (broken ? { ok: true } : VIEW) });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    broken = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    const t = root.querySelector(".dt-tile")!.textContent ?? "";
    expect(t).toContain("BUY 3 ABC,");
    expect(t).toContain("no Close or Cancel until it is read again");
    expect(root.querySelectorAll(".dt-tile .cx-btn").length).toBe(0);
  });

  it("a ticket read off: its rows stay with no Cancel and a link to its F3 page; on again gives Cancel back", async () => {
    let on = false;
    base(["alpaca-paper"], { "/api/alpaca/ticket": () => ({ ...VIEW, on }) });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    const tile = () => root.querySelector(".dt-tile") as HTMLElement;
    expect(tile().textContent).toContain("BUY 3 ABC,");
    expect(tile().textContent).toContain("Alpaca paper is off");
    expect(tile().querySelectorAll(".cx-btn").length).toBe(0);
    expect(tile().querySelector('a[href="/ticket?broker=alpaca"]')).not.toBeNull();
    on = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    // A view read off counts as the switch read off until the next minute's read of the switch says on.
    expect(tile().querySelectorAll(".cx-btn").length).toBe(0);
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(tile().querySelectorAll(".cx-btn").length).toBeGreaterThan(0);
  });

  it("a tile with no earlier read links its ticket page", async () => {
    base(["webull-live"], { "/api/webull/live/ticket": { status: 503, error: "Webull did not answer" } });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    const t = root.querySelector(".dt-tile") as HTMLElement;
    expect(t.textContent).toContain("Webull did not answer");
    expect(t.querySelector('a[href="/ticket?broker=webull"]')).not.toBeNull();
  });
});

describe("a kept size stays with its account", () => {
  it("the default account moved since the size was kept: the size is emptied and said", async () => {
    const calls = base(["webull-paper"], { "/api/webull/ticket": () => WB2([], "WB"), "POST /api/webull/preview": (b: any) => ({ ref: "R", words: "BUY 5 ABC", live: false, account_id: b.account_id }) });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "5", sizeAt: "webull-paper|WA" }]);
    const root = await open();
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
    expect(root.textContent).toContain("The size kept was set in another account: it is emptied.");
    expect(loadKept().tiles[0].size).toBe("");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(bodies(calls, "/api/webull/preview").filter((b) => b.qty === "5")).toEqual([]);
  });

  it("an account read that fails or names no account: nothing previews", async () => {
    for (const view of [{ status: 500, error: "down" }, { on: true, accounts: [], account: null, positions: [], orders: [] }]) {
      document.body.replaceChildren();
      const calls = base(["webull-paper"], { "/api/webull/ticket": view, "POST /api/webull/preview": { ref: "R", words: "BUY 5 ABC", live: false, account_id: "W1" } });
      keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "5" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(posts(calls, "/api/webull/preview").length).toBe(0);
    }
  });
});

describe("the sized shares and what Preview sends agree", () => {
  const set = (root: ParentNode, name: string, v: string) => {
    const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
    i.value = v;
    i.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const sized = (root: ParentNode) => Number(/Sized: (\d+) sh/.exec(root.querySelector(".tg-status")!.textContent ?? "")?.[1]);

  it("a held limit, then Market with no further quote: the line and the Preview carry the same shares", async () => {
    const calls = base(["alpaca-paper"], {
      "/api/schwab/quote": { ...QUOTE, last: 9.5, bid: 9.9, ask: 10 },
      "POST /api/alpaca/preview": (b: any) => ({ ref: `r${b.order_type}`, words: `BUY ${b.qty} ABC`, mode: "paper" }),
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    set(root, "risk_dollars", "10");
    set(root, "stop_price", "9");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview")[0].body.qty).toBe(String(sized(root)));
    button(root, "Market").click();
    await settle();
    const shown = sized(root);
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview")[1].body).toMatchObject({ order_type: "market", qty: String(shown) });
  });

  it("while a Preview is held the sized shares stay as previewed", async () => {
    let ask = 10;
    base(["alpaca-paper"], {
      "/api/schwab/quote": () => ({ ...QUOTE, last: ask, bid: ask - 0.1, ask }),
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "market", size: "" }]);
    const root = await open();
    set(root, "risk_dollars", "10");
    set(root, "stop_price", "9");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    ask = 11;
    vi.advanceTimersByTime(2000);
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    expect(root.querySelector(".tg-status")!.textContent).toMatch(/Sized: 10 sh/);
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("10");
    button(root, "Clear").click();
    await settle();
    vi.advanceTimersByTime(2000);
    await settle();
    expect(root.querySelector(".tg-status")!.textContent).toContain("Sized: 5 sh");
  });
});

describe("an end is taken as done only when the ticket says so", () => {
  for (const [what, end] of [
    ["an unrelated 400", { status: 400, error: "Something else went wrong." }],
    ["a 2xx that says nothing", { done: 1 }],
  ] as const) {
    it(`${what} is said as not confirmed`, async () => {
      base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" }, "POST /api/alpaca/end": end });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      button(root, "Clear").click();
      await settle();
      expect(root.textContent).toContain(UNCONFIRMED);
    });
  }

  it("the ticket's own 'nothing held' is taken as ended", async () => {
    base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/end": { status: 400, error: "No Preview is held at Alpaca paper with this ref: nothing ended." },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Clear").click();
    await settle();
    expect(root.textContent).not.toContain(UNCONFIRMED);
  });
});

const LIVE_TILE = {
  "alpaca-live": {
    api: "/api/alpaca/live",
    preview: { ref: "L1", words: "BUY $50 ABC MARKET, Alpaca LIVE", mode: "live", account_key: "KL" },
    arm: { ok: true, armed_until: "t", arm_for_s: 60 },
    kept: { symbol: "ABC", bucket: "alpaca-live", unit: "dollars", type: "market", size: "50" },
  },
  "webull-live": {
    api: "/api/webull/live",
    preview: { ref: "L1", words: "BUY 1 ABC LIMIT 1.05, Webull LIVE", live: true, account_id: "WL" },
    arm: { armed: true, until: "t", arm_for_s: 60, words: "Armed." },
    kept: { symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "1" },
  },
} as const;

describe("a tile's requests are its own, and end with it", () => {
  for (const id of ["alpaca-live", "webull-live"] as const)
    for (const how of ["the shell says it leaves", "the page is replaced without a word"] as const)
      it(`${id}: Send reading the switch, then ${how}: nothing is sent, the Preview is ended`, async () => {
        const t = LIVE_TILE[id];
        const sw = later();
        let slow = false;
        const calls = base([id], {
          [`${t.api}/trading`]: () => (slow ? sw.p : { on: true }),
          [`POST ${t.api}/preview`]: t.preview,
          [`POST ${t.api}/arm`]: t.arm,
          [`POST ${t.api}/end`]: { ok: true },
        });
        keep(1, [t.kept]);
        const root = await open();
        button(root, "Tile 1 BUY").click();
        await settle();
        slow = true;
        sendOf(root).click();
        await settle();
        if (how === "the shell says it leaves") window.dispatchEvent(new Event(LEAVE));
        root.replaceChildren();
        sw.done({ on: true });
        await settle();
        expect(posts(calls, `${t.api}/send`).length).toBe(0);
        if (how === "the shell says it leaves") expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
      });

  it("an answer that is not a whole one: a blank refusal and the ticket's own 'unclear' both say the order may be out, once each", async () => {
    let n = 0;
    const calls = base(["alpaca-paper"], {
      "POST /api/alpaca/preview": () => ({ ref: `r${++n}`, words: `BUY 10 ABC #${n}`, mode: "paper" }),
      "POST /api/alpaca/send": () => (n === 1 ? { status: 400, error: "   " } : { ok: false, status: "unclear", words: "Not sent." }),
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    for (let i = 0; i < 2; i++) {
      button(root, "Tile 1 BUY").click();
      await settle();
      sendOf(root).click();
      await settle();
      expect(root.querySelector(".dt-out")!.textContent).toContain(MAY_BE_OUT);
      expect(root.querySelector(".dt-out")!.textContent).not.toContain("preview again");
    }
    expect(orderNotices()!.textContent!.split("BUY 10 ABC, LIMIT 1.05, DAY, Alpaca paper").length - 1).toBeGreaterThanOrEqual(2);
    expect(orderNotices()!.textContent).not.toContain("Not sent.");
    expect(posts(calls, "/api/alpaca/send").length).toBe(2);
  });

  it("a Preview that says ok: false, or an arm in the other ticket's words, gives no next step", async () => {
    const calls = base(["webull-live"], {
      "POST /api/webull/live/preview": { ok: false, ref: "L0", words: "BUY 1 ABC", live: true, account_id: "WL" },
      "POST /api/webull/live/end": { ok: true },
    });
    keep(1, [LIVE_TILE["webull-live"].kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(true);
    expect(root.textContent).toContain(PREVIEW_NOT_READ);
    expect(bodies(calls, "/api/webull/live/end")).toEqual([{ ref: "L0" }]);
    document.body.replaceChildren();
    const calls2 = base(["webull-live"], {
      "POST /api/webull/live/preview": LIVE_TILE["webull-live"].preview,
      "POST /api/webull/live/arm": { ok: true, arm_for_s: 60 },
      "POST /api/webull/live/end": { ok: true },
    });
    const root2 = await open();
    button(root2, "Tile 1 BUY").click();
    await settle();
    sendOf(root2).click();
    await settle();
    expect(sendOf(root2).hidden).toBe(true);
    expect(root2.textContent).toContain(ARM_NOT_READ);
    expect(posts(calls2, "/api/webull/live/send").length).toBe(0);
  });

  it("Alpaca: the account changing behind the same mode ends the held Preview; a size kept for another account is emptied", async () => {
    let key = "KP";
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => ({ on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key } }),
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper", account_key: "KP" },
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    key = "KQ";
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(sendOf(root).hidden).toBe(true);
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
    expect(root.textContent).toContain("The account's key changed");
    document.body.replaceChildren();
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10", sizeAt: "alpaca-paper|KP" }]);
    const again = await open();
    expect((again.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
    expect(again.textContent).toContain("The size kept was set in another account");
  });

  it("a Preview the ticket bound to another Alpaca account than the one read has no Send and is ended", async () => {
    const calls = base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper", account_key: "OTHER" },
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(true);
    expect(root.textContent).toContain("not for the account shown");
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
  });

  for (const [from, to] of [
    ["alpaca-paper", "webull-live"],
    ["alpaca-paper", "alpaca-live"],
  ] as const)
    it(`the old account's sizer writes nothing into the new one: ${from} to ${to}`, async () => {
      const calls = base([from, to], {
        "/api/schwab/quote": { ...QUOTE, last: 9.5, bid: 9.9, ask: 10 },
        "POST /api/webull/live/preview": (b: any) => ({ ref: "L1", words: `BUY ${b.qty} ABC`, live: true, account_id: "WL" }),
        "POST /api/alpaca/live/preview": (b: any) => ({ ref: "L1", words: `BUY ${b.qty ?? b.notional} ABC`, mode: "live", account_key: "KL" }),
      });
      keep(1, [{ symbol: "ABC", bucket: from, unit: "shares", type: "limit", size: "" }]);
      const root = await open();
      const set = (name: string, v: string) => {
        const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
        i.value = v;
        i.dispatchEvent(new Event("input", { bubbles: true }));
      };
      set("risk_dollars", "10");
      set("stop_price", "9");
      await settle();
      expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("10");
      const acct = root.querySelector(".dt-acct") as HTMLSelectElement;
      acct.value = to;
      acct.dispatchEvent(new Event("change"));
      await settle();
      expect((root.querySelector('input[name="qty"]') as HTMLInputElement | null)?.value ?? "").toBe("");
      expect(loadKept().tiles[0].size).toBe("");
      button(root, "Tile 1 BUY").click();
      await settle();
      for (const c of calls.filter((c) => c.method === "POST" && c.path.endsWith("/preview"))) expect(c.body.qty).not.toBe("10");
    });

  it("leaving the page with a Send on its way: its answer shows above the next page, with its words", async () => {
    const answer = later();
    const calls = base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/send": () => answer.p,
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    window.dispatchEvent(new Event(LEAVE));
    root.replaceChildren(document.createTextNode("another page"));
    expect(orderNotices()!.textContent).toContain("A Send was on its way when the page was left");
    answer.done({ ok: true, status: "sent", words: "Sent: accepted." });
    await settle();
    const n = orderNotices()!;
    expect(n.isConnected).toBe(true);
    expect(n.textContent).toContain("Tile 1 · Alpaca paper · BUY 10 ABC");
    expect(n.textContent).toContain("Sent: accepted.");
    expect(posts(calls, "/api/alpaca/send").length).toBe(1);
  });

  it("a reader retired by a rebuild, answering late, replaces nothing: the newer rows stay through a read that fails", async () => {
    const slow = later();
    let n = 0;
    let both = false;
    base(["webull-paper"], {
      "/api/webull/ticket": () => {
        n++;
        if (n === 1) return slow.p;
        if (n === 2) return { ...WB2([ROW(3, "unclear", { account_id: "WA" })], "WA") };
        return { status: 503, error: "Webull did not answer" };
      },
      "/api/alpaca/trading": () => ({ on: both }),
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", account: "WA", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    both = true;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(root.textContent).toContain("BUY 3 ABC,");
    slow.done(WB2([], "WA"));
    await settle();
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(root.textContent).toContain("BUY 3 ABC,");
    expect(root.textContent).toContain("Not read now");
  });

  it("a market BUY sized from the quote: tapped again after the ask moved while held, the new count is shown and nothing is asked; then that count is previewed", async () => {
    let ask = 10;
    const calls = base(["alpaca-paper"], {
      "/api/schwab/quote": () => ({ ...QUOTE, last: ask, bid: ask - 0.1, ask }),
      "POST /api/alpaca/preview": (b: any) => ({ ref: `r${b.qty}`, words: `BUY ${b.qty} ABC`, mode: "paper" }),
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "market", size: "" }]);
    const root = await open();
    const set = (name: string, v: string) => {
      const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
    };
    set("risk_dollars", "10");
    set("stop_price", "9");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(bodies(calls, "/api/alpaca/preview").map((b) => b.qty)).toEqual(["10"]);
    ask = 11;
    vi.advanceTimersByTime(2000);
    await settle();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(bodies(calls, "/api/alpaca/preview").length).toBe(1);
    expect(root.textContent).toContain("The sized shares changed");
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("5");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(bodies(calls, "/api/alpaca/preview").map((b) => b.qty)).toEqual(["10", "5"]);
  });

  it("the ask moving while the gate is read changes nothing: the request is what the tap read", async () => {
    let ask = 10;
    const gate = later();
    let g = 0;
    const calls = base(["alpaca-paper"], {
      "/api/daytrade": () => (++g === 2 ? gate.p : { on: true }),
      "/api/schwab/quote": () => ({ ...QUOTE, last: ask, bid: ask - 0.1, ask }),
      "POST /api/alpaca/preview": (b: any) => ({ ref: "r1", words: `BUY ${b.qty} ABC`, mode: "paper" }),
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "market", size: "" }]);
    const root = await open();
    const set = (name: string, v: string) => {
      const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
    };
    set("risk_dollars", "10");
    set("stop_price", "9");
    button(root, "Tile 1 BUY").click();
    await settle();
    ask = 11;
    vi.advanceTimersByTime(2000);
    await settle();
    gate.done({ on: true });
    await settle();
    expect(bodies(calls, "/api/alpaca/preview").map((b) => b.qty)).toEqual(["10"]);
    expect(sendOf(root).hidden).toBe(false);
    expect(root.textContent).not.toContain("The sized shares changed");
  });

  for (const [what, gate] of [
    ["a 200 that does not say on", { on: false }],
    ["a 200 that is not the switch", { ok: true }],
  ] as const)
    it(`the screen's switch read as ${what}: nothing is previewed`, async () => {
      let g = 0;
      const calls = base(["alpaca-paper"], { "/api/daytrade": () => (++g === 1 ? { on: true } : gate) });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
      expect(root.textContent).toContain("could not be read as on");
    });

  it("a broker switch that cannot be read at the start is said as such, not as off", async () => {
    base([], { "/api/webull/live/trading": { status: 503, error: "busy" } });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    expect(root.textContent).toContain("Webull LIVE's switch could not be read");
    expect(root.textContent).not.toContain("Webull LIVE is off");
  });

  it("a view with a row that is not whole is not a view: the last rows stay, stale", async () => {
    let broken = false;
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => ({ on: true, mode: "paper", positions: [], orders: broken ? [null] : [ROW(3, "unclear")], account: { masked: "PA…12", key: "KP" } }),
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    broken = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(root.textContent).toContain("BUY 3 ABC,");
    expect(root.textContent).toContain("not whole");
  });

  it("a LIVE tile's links say to pick LIVE on F3; a Webull account carries the end of its id", async () => {
    base(["webull-live"], { "/api/webull/live/ticket": { status: 503, error: "down" } });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    expect(root.textContent).toContain("Webull LIVE ticket (F3: pick LIVE there)");
    document.body.replaceChildren();
    base(["webull-paper"], { "/api/webull/ticket": WB2([], "WA") });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", account: "WA", unit: "shares", type: "limit", size: "" }]);
    const again = await open();
    expect(again.querySelector(".dt-acct-hero-name")!.textContent).toContain("(…\u2060WA)");
  });

  it("a tile taken away with a Preview held whose end fails: said above the page, with its words", async () => {
    base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/end": { status: 500, error: "x" },
    });
    keep(2, [{ symbol: "DEF" }, { symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    const t2 = root.querySelectorAll(".dt-tile")[1] as HTMLElement;
    button(t2, "Tile 2 BUY").click();
    await settle();
    button(root, "1").click();
    await settle();
    expect(orderNotices()!.textContent).toContain(UNCONFIRMED);
    expect(orderNotices()!.textContent).toContain("BUY 10 ABC");
  });

  it("a Cancel answer that cannot be read says so", async () => {
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": { on: true, mode: "paper", positions: [], orders: [ROW(3, "sent")], account: { masked: "PA…12", key: "KP" } },
      "POST /api/alpaca/cancel": {},
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    button(root, `Cancel: ${W(3)}`).click();
    button(root, "Yes, cancel").click();
    await settle();
    expect(root.textContent).toContain(CANCEL_LOST);
    expect(root.textContent).not.toContain("undefined");
  });

  it("rows kept from the last read say when it was read; no Close on a read that failed, only F3", async () => {
    let fail = false;
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": () =>
        fail ? { status: 503, error: "down" } : { on: true, mode: "paper", positions: [{ symbol: "ABC", qty: "5", free: "5", avg_cost: 1, src: "p" }], orders: [ROW(3, "unclear")], account: { masked: "PA…12", key: "KP" } },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    expect(button(root, "Close")).toBeDefined();
    fail = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(button(root, "Close")).toBeUndefined();
    expect(root.textContent).toContain("Close on Alpaca paper ticket (F3)");
    document.body.replaceChildren();
    base(["alpaca-paper"], { "/api/alpaca/ticket": { status: 503, error: "down" } });
    const again = await open();
    expect(again.textContent).not.toContain("(read at");
  });

  it("a size typed before the account was read is emptied once it is read, and said", async () => {
    const first = later();
    let n = 0;
    base(["webull-paper"], { "/api/webull/ticket": () => (++n === 1 ? first.p : WB2([], "WA")) });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    const q = root.querySelector('input[name="qty"]') as HTMLInputElement;
    q.value = "7";
    q.dispatchEvent(new Event("input", { bubbles: true }));
    first.done(WB2([], "WA"));
    await settle();
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
    expect(root.textContent).toContain("set before the account was read");
  });
});

describe("round 8: what a tile may act on, and what it says", () => {
  for (const id of ["alpaca-live", "webull-live"] as const)
    it(`${id}: a symbol typed, not yet left, while the Confirm reads the switch: nothing is sent, the Preview is ended`, async () => {
      const t = LIVE_TILE[id];
      const sw = later();
      let slow = false;
      const calls = base([id], {
        [`${t.api}/trading`]: () => (slow ? sw.p : { on: true }),
        [`POST ${t.api}/preview`]: t.preview,
        [`POST ${t.api}/arm`]: t.arm,
        [`POST ${t.api}/end`]: { ok: true },
      });
      keep(1, [t.kept]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      slow = true;
      sendOf(root).click();
      await settle();
      const sym = root.querySelector(".dt-sym") as HTMLInputElement;
      sym.value = "XYZ";
      sym.dispatchEvent(new Event("input", { bubbles: true }));
      sw.done({ on: true });
      await settle();
      expect(posts(calls, `${t.api}/send`).length).toBe(0);
      expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
    });

  it("a tile taken out under a page still on screen ends what it holds and sends nothing", async () => {
    const t = LIVE_TILE["alpaca-live"];
    const calls = base(["alpaca-live"], {
      [`POST ${t.api}/preview`]: t.preview,
      [`POST ${t.api}/arm`]: t.arm,
      [`POST ${t.api}/end`]: { ok: true },
    });
    keep(1, [t.kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    const send = sendOf(root);
    root.querySelector(".dt-grid")!.replaceChildren();
    send.click();
    await settle();
    vi.advanceTimersByTime(2000);
    await settle();
    expect(posts(calls, `${t.api}/arm`).length).toBe(0);
    expect(posts(calls, `${t.api}/send`).length).toBe(0);
    expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
  });

  for (const how of ["a read that fails", "a view read as off with the same account"] as const)
    it(`Alpaca LIVE: ${how}: off ends the held Preview, a failed read keeps it waiting`, async () => {
      const t = LIVE_TILE["alpaca-live"];
      let state: "good" | "bad" = "good";
      const view = (on: boolean) => ({ on, mode: "live", positions: [], orders: [], account: { masked: "LV…34", key: "KL" } });
      const calls = base(["alpaca-live"], {
        "/api/alpaca/live/ticket": () => (state === "good" ? view(true) : how === "a read that fails" ? { status: 503, error: "down" } : view(false)),
        [`POST ${t.api}/preview`]: t.preview,
        [`POST ${t.api}/arm`]: t.arm,
        [`POST ${t.api}/end`]: { ok: true },
        [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "Sent." },
      });
      keep(1, [t.kept]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      const send = sendOf(root);
      state = "bad";
      vi.advanceTimersByTime(10_000);
      await settle();
      if (how === "a read that fails") {
        expect(bodies(calls, `${t.api}/end`)).toEqual([]);
        expect(root.textContent).toContain(WAIT_WHOLE);
        expect(send.disabled).toBe(true);
      } else {
        expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
        expect(send.hidden).toBe(true);
      }
      send.click();
      await settle();
      expect(posts(calls, `${t.api}/send`).length).toBe(0);
      state = "good";
      // A view read off counts as the switch read off until the next minute's read of the switch.
      vi.advanceTimersByTime(how === "a read that fails" ? 10_000 : 60_000);
      await settle();
      if (how === "a read that fails") expect(send.disabled).toBe(false);
      else expect(send.hidden).toBe(true);
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(sendOf(root).hidden).toBe(false);
    });

  it("a sized count that can no longer be worked out goes; a SELL never takes the BUY's sized shares", async () => {
    let quote: any = { ...QUOTE, last: 9.5, bid: 9.9, ask: 10 };
    const calls = base(["webull-paper"], {
      "/api/schwab/quote": () => quote,
      "POST /api/webull/preview": (b: any) => ({ ref: "r1", words: `${b.side.toUpperCase()} ${b.qty} ABC`, live: false, account_id: "W1" }),
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "market", size: "" }]);
    const root = await open();
    const set = (name: string, v: string) => {
      const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
    };
    set("risk_dollars", "10");
    set("stop_price", "9");
    await settle();
    const qty = () => (root.querySelector('input[name="qty"]') as HTMLInputElement).value;
    expect(qty()).toBe("10");
    button(root, "Tile 1 SELL").click();
    await settle();
    expect(root.textContent).toContain("type the shares to sell");
    expect(posts(calls, "/api/webull/preview").length).toBe(0);
    quote = { ...QUOTE, last: null, bid: null, ask: null };
    vi.advanceTimersByTime(2000);
    await settle();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(qty()).toBe("");
    expect(posts(calls, "/api/webull/preview").length).toBe(0);
    expect(loadKept().tiles[0].size).toBe("");
  });

  it("Risk $ and offset are kept per tile, account and mode: Webull paper's do not come to Webull LIVE", async () => {
    base(["webull-paper", "webull-live"]);
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    const box = (name: string) => root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
    box("risk_dollars").value = "10";
    box("risk_dollars").dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    const acct = root.querySelector(".dt-acct") as HTMLSelectElement;
    acct.value = "webull-live";
    acct.dispatchEvent(new Event("change"));
    await settle();
    expect(box("risk_dollars").value).toBe("");
    acct.value = "webull-paper";
    acct.dispatchEvent(new Event("change"));
    await settle();
    expect(box("risk_dollars").value).toBe("10");
  });

  for (const [what, reply] of [
    ["a timeout", raw({ error: "Request timed out" }, 408)],
    ["a refusal that also says sent", raw({ error: "No.", ok: true, status: "sent" }, 400)],
    ["unclear that says Not sent", raw({ ok: false, status: "unclear", words: "Not sent." })],
  ] as const)
    it(`a Send answered with ${what}: the order may be out, posted once, and never "Not sent"`, async () => {
      const calls = base(["alpaca-paper"], {
        "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
        "POST /api/alpaca/send": reply,
        "POST /api/alpaca/end": { ok: true },
      });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      sendOf(root).click();
      await settle();
      const said = root.querySelector(".dt-out")!.textContent!;
      expect(said).toContain(MAY_BE_OUT);
      expect(said).not.toContain("Not sent");
      expect(orderNotices()!.textContent).not.toContain("Not sent");
      expect(posts(calls, "/api/alpaca/send").length).toBe(1);
    });

  it("an Alpaca dollar BUY Preview that gives no account key has no Send", async () => {
    const t = LIVE_TILE["alpaca-live"];
    const calls = base(["alpaca-live"], {
      [`POST ${t.api}/preview`]: raw({ ok: true, ref: "L1", words: "BUY $50 ABC", mode: "live" }),
      [`POST ${t.api}/end`]: { ok: true },
    });
    keep(1, [t.kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(true);
    expect(root.textContent).toContain(PREVIEW_NOT_READ);
    expect(bodies(calls, `${t.api}/end`)).toEqual([{ ref: "L1" }]);
  });

  for (const [what, row] of [
    ["a row of the other mode", { id: 3, symbol: "ABC", words: "BUY 1 ABC", status: "sent", state: "new", working: true, mode: "paper", src: "s" }],
    ["a row with no working flag", { id: 3, symbol: "ABC", words: "BUY 1 ABC", status: "sent", state: "new", mode: "live", src: "s" }],
  ] as const)
    it(`a LIVE view with ${what} is not a view: the last rows stay, with no Cancel`, async () => {
      let n = 0;
      const good = { on: true, mode: "live", positions: [], account: { masked: "LV…34", key: "KL" }, orders: [{ id: 2, symbol: "ABC", words: "BUY 2 ABC", status: "sent", state: "new", working: true, mode: "live", account_key: "KL", src: "t" }] };
      base(["alpaca-live"], { "/api/alpaca/live/ticket": () => (++n === 1 ? good : raw(fillView("alpaca", { ...good, positions_fresh: true, orders: [row] }))) });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-live", unit: "dollars", type: "market", size: "" }]);
      const root = await open();
      expect(button(root, "Cancel")).toBeDefined();
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(root.textContent).toContain("BUY 2 ABC");
      expect(root.textContent).toContain("not whole");
      expect(button(root, "Cancel")).toBeUndefined();
    });

  it("an Alpaca order opened under another key is never named with the account read now", async () => {
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": { on: true, mode: "paper", positions: [], account: { masked: "PA…12", key: "KP" }, orders: [{ id: 4, symbol: "ABC", words: "BUY 3 ABC", status: "sent", state: "new", working: true, account_key: "OLD", src: "t" }] },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    expect(root.textContent).toContain("account not checked");
    button(root, "Cancel").click();
    expect(root.querySelector(".cx.ask")!.textContent).not.toContain("PA…12");
  });

  it("a gate read that fails after one that was on ends what the tiles hold; they stay", async () => {
    let gate: any = { on: true };
    const calls = base(["alpaca-paper"], {
      "/api/daytrade": () => gate,
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    gate = { status: 503, error: "down" };
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(sendOf(root).hidden).toBe(true);
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    expect(root.querySelector(".dt-grid")).not.toBeNull();
  });

  it("positions not fresh: no Close; a read that fails then says the time the ticket read the broker", async () => {
    const at = "2026-12-04T15:04:05Z";
    let fail = false;
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": () =>
        fail
          ? { status: 503, error: "down" }
          : { on: true, mode: "paper", read_at: at, positions_fresh: false, positions: [{ symbol: "ABC", qty: "5", free: "5", avg_cost: 1, src: "p" }], orders: [], account: { masked: "PA…12", key: "KP" } },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    expect(button(root, "Close")).toBeUndefined();
    expect(root.textContent).toContain("Close on Alpaca paper ticket (F3)");
    fail = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    const clock = new Date(Date.parse(at)).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
    expect(root.textContent).toContain(`read at ${clock}`);
  });

  it("notices hide while signed out and come back at the next sign-in", async () => {
    const { orderNotice, SIGNED_IN, SIGNED_OUT } = await import("../src/orderreq");
    orderNotice("Tile 1 · BUY 1 ABC:", null);
    expect(orderNotices()).not.toBeNull();
    window.dispatchEvent(new Event(SIGNED_OUT));
    expect(orderNotices()).toBeNull();
    window.dispatchEvent(new Event(SIGNED_IN));
    expect(orderNotices()!.textContent).toContain("BUY 1 ABC");
  });
});

describe("a tile posts only while it is whole, signed in, on and freshly read", () => {
  const armed = async (id: "alpaca-live" | "webull-live", extra: Record<string, any> = {}) => {
    const t = LIVE_TILE[id];
    const sw = later();
    let slow = false;
    const calls = base([id], {
      [`${t.api}/trading`]: () => (slow ? sw.p : { on: true }),
      [`POST ${t.api}/preview`]: t.preview,
      [`POST ${t.api}/arm`]: t.arm,
      [`POST ${t.api}/end`]: { ok: true },
      [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "Sent." },
      ...extra,
    });
    keep(1, [t.kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    slow = true;
    sendOf(root).click();
    await settle();
    return { t, sw, calls, root };
  };

  for (const id of ["alpaca-live", "webull-live"] as const) {
    it(`${id}: the order area taken out while Send reads the switch: nothing is sent, the Preview is ended`, async () => {
      const { t, sw, calls, root } = await armed(id);
      root.querySelector(".dt-order")!.remove();
      sw.done({ on: true });
      await settle();
      expect(posts(calls, `${t.api}/send`).length).toBe(0);
      expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
    });

    it(`${id}: the order area taken out and put back in the same task: nothing is sent`, async () => {
      const { t, sw, calls, root } = await armed(id);
      const box = root.querySelector(".dt-order")!;
      const parent = box.parentNode!;
      const next = box.nextSibling;
      box.remove();
      parent.insertBefore(box, next);
      sw.done({ on: true });
      await settle();
      expect(posts(calls, `${t.api}/send`).length).toBe(0);
      expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
    });

    it(`${id}: signed out while Send reads the switch: nothing is sent, the Preview is ended`, async () => {
      const { SIGNED_IN, SIGNED_OUT } = await import("../src/orderreq");
      try {
        const { t, sw, calls } = await armed(id);
        window.dispatchEvent(new Event(SIGNED_OUT));
        sw.done({ on: true });
        await settle();
        expect(posts(calls, `${t.api}/send`).length).toBe(0);
        expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
      } finally {
        window.dispatchEvent(new Event(SIGNED_IN));
      }
    });

    it(`${id}: the view read with positions not fresh while Send reads the switch: nothing is sent, the Preview stays held`, async () => {
      const t = LIVE_TILE[id];
      let fresh = true;
      const view =
        id === "alpaca-live"
          ? () => ({ on: true, mode: "live", positions_fresh: fresh, positions: [], orders: [], account: { masked: "LV…34", key: "KL" } })
          : () => ({ on: true, live: true, positions_fresh: fresh, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL" }, positions: [], orders: [] });
      const { sw, calls } = await armed(id, { [`${t.api}/ticket`]: view });
      fresh = false;
      vi.advanceTimersByTime(10_000);
      await settle();
      sw.done({ on: true });
      await settle();
      expect(posts(calls, `${t.api}/send`).length).toBe(0);
      expect(bodies(calls, `${t.api}/end`)).toEqual([]);
    });
  }

  it("only the answer line taken out while a Send is on its way: the answer shows above the page", async () => {
    const sent = later();
    const calls = base(["alpaca-paper"], {
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/send": () => sent.p,
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    root.querySelector(".dt-out")!.remove();
    await settle();
    sent.done({ ok: true, status: "sent", words: "Sent ABC to Alpaca paper." });
    await settle();
    expect(posts(calls, "/api/alpaca/send").length).toBe(1);
    expect(orderNotices()!.textContent).toContain("Sent ABC to Alpaca paper.");
  });

  it("a LIVE Send that reads the switch off ends the other tiles' Previews on that account", async () => {
    const t = LIVE_TILE["alpaca-live"];
    let on = true;
    const calls = base(["alpaca-live"], {
      [`${t.api}/trading`]: () => ({ on }),
      [`POST ${t.api}/preview`]: (b: any) => ({ ...t.preview, ref: b.notional === "60" ? "L2" : "L1" }),
      [`POST ${t.api}/arm`]: t.arm,
      [`POST ${t.api}/end`]: { ok: true },
    });
    keep(2, [t.kept, { ...t.kept, size: "60" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Tile 2 BUY").click();
    await settle();
    const tiles = root.querySelectorAll(".dt-tile");
    on = false;
    sendOf(tiles[1]).click();
    await settle();
    expect(posts(calls, `${t.api}/send`).length).toBe(0);
    expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
    expect(sendOf(tiles[0]).hidden).toBe(true);
  });

  it("a switch the 60-second read cannot read ends the Preview held on that account", async () => {
    let sw: any = { on: true };
    const calls = base(["alpaca-paper"], {
      [BUCKETS.find((b) => b.id === "alpaca-paper")!.switchPath]: () => sw,
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    sw = { status: 503, error: "down" };
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    sendOf(root).click();
    await settle();
    expect(posts(calls, "/api/alpaca/send").length).toBe(0);
  });

  it("a gate that fails while another tile's Preview is on its way: both are ended, neither has Send", async () => {
    let gate: any = { on: true };
    const second = later();
    const calls = base(["alpaca-paper"], {
      "/api/daytrade": () => gate,
      "POST /api/alpaca/preview": (b: any) => (b.qty === "20" ? second.p : { ref: "r1", words: "BUY 10 ABC", mode: "paper" }),
      "POST /api/alpaca/end": { ok: true },
    });
    keep(2, [
      { symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" },
      { symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "20" },
    ]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Tile 2 BUY").click();
    await settle();
    gate = { status: 503, error: "down" };
    vi.advanceTimersByTime(60_000);
    await settle();
    second.done({ ok: true, ref: "r2", words: "BUY 20 ABC", mode: "paper", opening: true, account_key: "KP" });
    await settle();
    expect(bodies(calls, "/api/alpaca/end")).toEqual(expect.arrayContaining([{ ref: "r1" }, { ref: "r2" }]));
    for (const t of root.querySelectorAll(".dt-tile")) expect(sendOf(t).hidden).toBe(true);
  });

  for (const [what, reply] of [
    ["a ref with status refused", raw({ ok: true, status: "refused", ref: "r1", words: "BUY 10 ABC", mode: "paper", opening: true, account_key: "KP" })],
    ["words for another symbol", raw({ ok: true, ref: "r1", words: "BUY 10 XYZ", mode: "paper", opening: true, account_key: "KP" })],
    ["words for the other side", raw({ ok: true, ref: "r1", words: "SELL 10 ABC", mode: "paper", opening: true, account_key: "KP" })],
  ] as const)
    it(`a Preview answered with ${what}: Preview not usable, no Send, its hold ended`, async () => {
      const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": reply, "POST /api/alpaca/end": { ok: true } });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(sendOf(root).hidden).toBe(true);
      expect(root.textContent).toContain(PREVIEW_NOT_READ);
      expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    });

  for (const [what, reply] of [
    ["ok and sent with words that say not sent", raw({ ok: true, status: "sent", words: "Not sent." })],
    ["a refusal marked not sent whose words say it was sent", raw({ error: "Sent to Alpaca paper: accepted.", not_sent: true }, 409)],
  ] as const)
    it(`a Send answered with ${what}: the order may be out`, async () => {
      base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" }, "POST /api/alpaca/send": reply, "POST /api/alpaca/end": { ok: true } });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      sendOf(root).click();
      await settle();
      expect(root.querySelector(".dt-out")!.textContent).toContain(MAY_BE_OUT);
    });

  for (const [what, reply, said] of [
    ["a refusal", { status: 400, error: "Too big." }, "Too big."],
    ["an answer that cannot be used", raw({ ok: true, words: "BUY 10 ABC" }), PREVIEW_NOT_READ],
  ] as const)
    it(`${what} to a Preview, after the account was picked again: said above the page with what was asked and its account`, async () => {
      const p = later();
      base(["alpaca-paper", "webull-paper"], { "POST /api/alpaca/preview": () => p.p });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      const acct = root.querySelector(".dt-acct") as HTMLSelectElement;
      acct.value = "webull-paper";
      acct.dispatchEvent(new Event("change"));
      await settle();
      p.done(reply);
      await settle();
      const n = orderNotices()!.textContent!;
      expect(n).toContain("BUY 10 ABC, LIMIT 1.05, Alpaca paper · account PA…12");
      expect(n).toContain(said);
      expect(root.querySelector(".dt-out")!.textContent).not.toContain(said);
    });

  it("positions_fresh missing: no Close and no Preview", async () => {
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": raw({ on: true, mode: "paper", positions: [{ symbol: "ABC", qty: "5", free: "5", avg_cost: 1, src: "p" }], orders: [], account: { masked: "PA…12", key: "KP" } }),
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    expect(button(root, "Close")).toBeUndefined();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
  });

  it("Webull with no buying power read: no Preview", async () => {
    const calls = base(["webull-paper"], {
      "/api/webull/ticket": { on: true, live: false, accounts: [{ account_id: "W1", account_type: "CASH" }], account: { account_id: "W1", buying_power: null }, positions: [], orders: [] },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "2" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/webull/preview").length).toBe(0);
  });

  it("a view not heard for 25 seconds keeps the Preview held but waiting, and gives no new one", async () => {
    const hang = later();
    let slow = false;
    const view = { on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key: "KP" } };
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => (slow ? hang.p : view),
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "market", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(sendOf(root).hidden).toBe(false);
    slow = true;
    const t0 = Date.now();
    const now = vi.spyOn(Date, "now").mockImplementation(() => t0 + 30_000);
    try {
      vi.advanceTimersByTime(2000);
      await settle();
      expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
      expect(sendOf(root).disabled).toBe(true);
      sendOf(root).click();
      await settle();
      expect(posts(calls, "/api/alpaca/send").length).toBe(0);
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(posts(calls, "/api/alpaca/preview").length).toBe(1);
    } finally {
      hang.done(view);
      await settle();
      now.mockRestore();
    }
  });
});

describe("a size in dollars on Webull goes as the whole shares shown", () => {
  const LIVE = "/api/webull/live/preview";
  const dollars = (root: ParentNode, v: string) => {
    (([...root.querySelectorAll(".dt-units button")] as HTMLButtonElement[]).find((b) => b.textContent === "$") as HTMLButtonElement).click();
    const i = root.querySelector('input[name="notional"]') as HTMLInputElement;
    i.value = v;
    i.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const are = (root: ParentNode) => root.querySelector(".dt-dollars-are")!.textContent;
  const said = (root: ParentNode) => root.querySelector(".dt-out")!.textContent;
  const two = (ask: number, bid: number) => ({ ...QUOTE, ask, bid });
  const start = (type: string, more: Record<string, any> = {}, tile: any = {}) => {
    const calls = base(["webull-live"], {
      [`POST ${LIVE}`]: (b: any) => ({ ref: "W1", words: `${b.side} ${b.qty} ABC`, live: true, account_id: b.account_id }),
      "POST /api/webull/live/end": { ended: true },
      ...more,
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type, size: "7", ...tile }]);
    return calls;
  };

  it("rounds down, by whole cents, and takes nothing that is not dollars and cents", () => {
    expect([sharesFor("500", 12.34), sharesFor("33.30", 1.11), sharesFor("29.99", 29.99), sharesFor("1", 0.0001), sharesFor("5", 6)]).toEqual([40, 30, 1, 10_000, 0]);
    for (const v of ["", "0", "-5", "1e3", "5.001", "1,000", ".5", "NaN"]) expect(sharesFor(v, 10)).toBeNull();
    for (const v of [0, -1, NaN, Infinity]) expect(sharesFor("500", v)).toBeNull();
  });

  it("dollars typed while a Preview is on its way are counted when it is over: what is shown is what goes", async () => {
    let answer: (v: any) => void = () => {};
    const calls = start("limit", { "/api/schwab/quote": two(12.5, 12.3), [`POST ${LIVE}`]: () => new Promise((r) => (answer = r)) });
    const root = await open();
    dollars(root, "500");
    button(root, "Tile 1 BUY").click();
    await settle();
    dollars(root, "5000");
    answer({ ref: "W1", words: "BUY 40 ABC", live: true, account_id: "WL" });
    await settle();
    expect(are(root)).toBe("= 400 buy, 406 sell");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, LIVE).map((c) => c.body.qty)).toEqual(["40", "400"]);
    answer({ ref: "W2", words: "BUY 400 ABC", live: true, account_id: "WL" });
    await settle();
  });

  it("at a limit too, a count that is not the one on the screen at the tap previews nothing", async () => {
    const calls = start("limit", { "/api/schwab/quote": two(12.5, 12.3) });
    const root = await open();
    dollars(root, "500");
    root.querySelector(".dt-dollars-are")!.textContent = "= 7 sh";
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, LIVE)).toHaveLength(0);
    expect(said(root)).toContain(RESIZED);
    expect(are(root)).toBe("= 40 sh");
  });

  it("a working order's mark dragged to a price ends what was previewed at the old one, and the count follows", async () => {
    const calls = start("limit", {
      "/api/schwab/quote": two(12.5, 12.3),
      "/api/webull/live/ticket": { on: true, live: true, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL" }, positions: [], orders: [{ id: 5, account_id: "WL", symbol: "ABC", side: "buy", status: "sent", working: true, limit_price: "12.00", words: "BUY 5 ABC LIMIT 12.00", src: "o" }] },
    });
    const root = await open();
    dollars(root, "500");
    button(root, "Tile 1 BUY").click();
    await settle();
    const send = root.querySelector(".dt-send") as HTMLButtonElement;
    expect(send.hidden, said(root) ?? "").toBe(false);
    const key = marks.find((m) => String(m.key).startsWith("w-"))?.key;
    expect(key).toBeTruthy();
    onChart.drag(key, 5);
    onChart.edge(key, "end");
    await settle();
    expect(send.hidden).toBe(true);
    expect(are(root)).toBe("= 100 buy, 40 sell");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, LIVE).at(-1)!.body).toMatchObject({ qty: "100", limit_price: "5.00" });
  });

  describe("a working order's mark, dragged", () => {
    const ORDERS = [
      { id: 5, account_id: "WL", symbol: "ABC", side: "buy", status: "sent", working: true, limit_price: "12.00", words: "BUY 5 ABC LIMIT 12.00", src: "o" },
      { id: 6, account_id: "WL", symbol: "ABC", side: "sell", status: "sent", working: true, limit_price: "13.00", words: "SELL 5 ABC LIMIT 13.00", src: "o" },
    ];
    const go = async (type = "limit") => {
      const calls = start(type, {
        "/api/schwab/quote": two(12.5, 12.3),
        "/api/webull/live/ticket": { on: true, live: true, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL" }, positions: [], orders: ORDERS },
      });
      const root = await open();
      const px = (side: string) => (root.querySelector(`[aria-label="Tile 1 ${side} limit"]`) as HTMLInputElement).value;
      return { calls, root, px, prices: () => [px("BUY"), px("SELL")] };
    };

    it.each([["w-5", 5], ["w-6", 20]])("%s, cut off: the ticket's prices, its Preview and its count are never touched", async (key, to) => {
      const t = await go();
      dollars(t.root, "500");
      button(t.root, "Tile 1 BUY").click();
      await settle();
      const send = t.root.querySelector(".dt-send") as HTMLButtonElement;
      const was = [t.prices(), are(t.root), said(t.root), send.hidden];
      expect(was).toEqual([["12.50", "12.30"], "= 40 sh", said(t.root), false]);
      const now = () => [t.prices(), are(t.root), said(t.root), send.hidden];
      onChart.edge(key, "start");
      onChart.drag(key, to);
      expect(now(), "during the drag").toEqual(was);
      expect(marks.find((m) => m.key === key).price).toBe(to);
      onChart.edge(key, "cut", "esc");
      await settle();
      expect(now(), "after it").toEqual(was);
      expect(marks.find((m) => m.key === key).price).toBe(key === "w-5" ? 12 : 13);
      expect(posts(t.calls, "/api/webull/live/end")).toEqual([]);
    });

    it.each([["w-5", 5, ["5.00", "12.30"]], ["w-6", 20, ["12.50", "20.00"]]])("%s, let go: its price is in its own side's box, once", async (key, to, want) => {
      const t = await go();
      onChart.edge(key, "start");
      onChart.drag(key, 7);
      onChart.drag(key, to);
      onChart.edge(key, "end");
      await settle();
      expect(t.prices()).toEqual(want);
      expect(said(t.root)).toContain(`Staged limit ${(to as number).toFixed(2)}`);
    });

    it("a tap on it that moves nothing fills nothing in", async () => {
      const t = await go();
      onChart.edge("w-5", "start");
      onChart.edge("w-5", "end");
      expect(t.prices()).toEqual(["12.50", "12.30"]);
      expect(said(t.root)).not.toContain("Staged");
    });

    it("on Market, where there is no price to fill in, it is not said to be staged", async () => {
      const t = await go("market");
      onChart.edge("w-5", "start");
      onChart.drag("w-5", 5);
      onChart.edge("w-5", "end");
      expect(said(t.root)).toContain("set to Market: the price was not filled in");
      expect(said(t.root)).not.toContain("Staged");
    });
  });

  it("SL/TP/Trail arms with the shares shown, and with none it arms nothing", async () => {
    start("limit", { "/api/schwab/quote": two(12.5, 12.3) });
    const root = await open();
    const rules = () => loadQuasiRules().map((r) => r.qty);
    dollars(root, "12");
    button(root, "Arm").click();
    expect(rules()).toEqual([]);
    expect(said(root)).toContain("nothing was armed");
    dollars(root, "500");
    button(root, "Arm").click();
    expect(rules()).toEqual([40]);
  });

  it("at a limit: each side's shares at its own price, sent as shares and never as dollars", async () => {
    const calls = start("limit", { "/api/schwab/quote": two(12.5, 12.3) });
    const root = await open();
    dollars(root, "500");
    expect(are(root)).toBe("= 40 sh");
    dollars(root, "1000.50");
    expect(are(root)).toBe("= 80 buy, 81 sell");
    expect(loadKept().tiles[0]).toMatchObject({ unit: "dollars", type: "limit", size: "1000.50" });
    button(root, "Tile 1 BUY").click();
    await settle();
    button(root, "Tile 1 SELL").click();
    await settle();
    const p = posts(calls, LIVE).map((c) => c.body);
    expect(p[0]).toMatchObject({ side: "buy", qty: "80", order_type: "limit", limit_price: "12.50" });
    expect(p[1]).toMatchObject({ side: "sell", qty: "81", order_type: "limit", limit_price: "12.30" });
    for (const b of p) for (const key of ["notional", "percent"]) expect(b).not.toHaveProperty(key);
  });

  it("a limit typed by hand sizes it", async () => {
    const calls = start("limit", { "/api/schwab/quote": two(12.5, 12.3) });
    const root = await open();
    dollars(root, "500");
    const px = root.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement;
    px.dataset.auto = "0";
    px.value = "10";
    px.dispatchEvent(new Event("input", { bubbles: true }));
    expect(are(root)).toBe("= 50 buy, 40 sell");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, LIVE)[0].body).toMatchObject({ qty: "50", limit_price: "10" });
  });

  it("at market: sized from the fresh ask, which goes with it; a quote that moved the count previews nothing", async () => {
    let q: any = two(12.5, 12.3);
    const calls = start("market", { "/api/schwab/quote": () => q });
    const root = await open();
    dollars(root, "500");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, LIVE)).toHaveLength(1);
    expect(posts(calls, LIVE)[0].body).toMatchObject({ qty: "40", order_type: "market", quote_price: "12.5" });
    // Held, the count shown stays the one previewed.
    q = two(20, 19.9);
    vi.advanceTimersByTime(2000);
    await settle();
    expect(are(root)).toBe("= 40 sh");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, LIVE)).toHaveLength(1);
    expect(said(root)).toContain(RESIZED);
    expect(are(root)).toBe("= 25 sh");
  });

  it("with no price, less than one share, or not an amount, nothing is previewed", async () => {
    let q: any = two(12.5, 12.3);
    const calls = start("market", { "/api/schwab/quote": () => q });
    const root = await open();
    dollars(root, "12");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(said(root)).toContain("$12 is less than one share at 12.50.");
    dollars(root, "12.345");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(said(root)).toContain("A dollar size, like 500 or 500.50.");
    dollars(root, "500");
    q = { status: 503, error: "down" };
    vi.advanceTimersByTime(2000);
    await settle();
    expect(are(root)).toBe("= needs a price");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(said(root)).toContain("No fresh price");
    expect(posts(calls, LIVE)).toHaveLength(0);
  });

  it("works outside regular hours at a limit, and Close goes back to shares", async () => {
    const calls = start("limit", {
      "/api/schwab/quote": two(12.5, 12.3),
      "/api/webull/live/ticket": { on: true, live: true, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL" }, positions: [{ symbol: "ABC", qty: "9", avg: "10", free: "9" }], orders: [] },
    });
    const root = await open();
    const ses = root.querySelector(".dt-session") as HTMLSelectElement;
    ses.value = "overnight";
    ses.dispatchEvent(new Event("change", { bubbles: true }));
    dollars(root, "500");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, LIVE)[0].body).toMatchObject({ qty: "40", session: "overnight", order_type: "limit" });
    expect(loadKept().tiles[0]).toMatchObject({ unit: "dollars", session: "overnight", size: "500" });
    ([...root.querySelectorAll(".dt-units button")] as HTMLButtonElement[])[0].click();
    expect(are(root)).toBe("");
    expect((root.querySelector('input[name="qty"]') as HTMLInputElement).value).toBe("");
  });
});

describe("prices come only from a fresh quote", () => {
  const px = (root: ParentNode) => (root.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement).value;

  it("a quote read that fails empties the price that followed it", async () => {
    let q: any = QUOTE;
    base(["alpaca-paper"], { "/api/schwab/quote": () => q });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    expect(px(root)).toBe("1.05");
    q = { status: 503, error: "down" };
    vi.advanceTimersByTime(2000);
    await settle();
    expect(px(root)).toBe("");
  });

  it("a quote not read again for 7 seconds is dropped, and its price with it", async () => {
    const hang = later();
    let slow = false;
    base(["alpaca-paper"], { "/api/schwab/quote": () => (slow ? hang.p : QUOTE) });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    expect(px(root)).toBe("1.05");
    slow = true;
    vi.advanceTimersByTime(2000);
    await settle();
    const t0 = Date.now();
    const now = vi.spyOn(Date, "now").mockImplementation(() => t0 + 7000);
    try {
      vi.advanceTimersByTime(2000);
      await settle();
      expect(px(root)).toBe("");
    } finally {
      hang.done(QUOTE);
      await settle();
      now.mockRestore();
    }
  });

  it("a quote that moved while a LIMIT Preview was held: the next tap shows the new price and previews nothing", async () => {
    let q: any = QUOTE;
    const calls = base(["alpaca-paper"], {
      "/api/schwab/quote": () => q,
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABC", mode: "paper" },
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    q = { ...QUOTE, ask: 1.1 };
    vi.advanceTimersByTime(2000);
    await settle();
    expect(px(root)).toBe("1.05");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(px(root)).toBe("1.10");
    expect(root.textContent).toContain(REPRICED);
    expect(posts(calls, "/api/alpaca/preview").length).toBe(1);
  });

  it("a chart mark for an order opened under another Alpaca key says the account was not checked", async () => {
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": { on: true, mode: "paper", positions: [], account: { masked: "PA…12", key: "KP" }, orders: [{ id: 4, symbol: "ABC", words: "BUY 3 ABC", status: "sent", state: "new", working: true, limit_price: "1.1", account_key: "OLD", src: "t" }] },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    await open();
    expect(marks.find((m) => m.kind === "working")?.words).toContain(NOT_CHECKED);
  });

  it("a view that gave no read time, then a read that fails: the time it was heard is said as heard", async () => {
    let fail = false;
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => (fail ? { status: 503, error: "down" } : { on: true, mode: "paper", positions: [], orders: [ROW(3, "unclear")], account: { masked: "PA…12", key: "KP" }, read_at: undefined }),
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    fail = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(root.textContent).toContain("heard at");
    expect(root.textContent).not.toContain("read at");
  });

  it("Risk $ is kept per window layout: the pop-out's is not the main window's", async () => {
    base(["webull-paper"]);
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    const risk = (r: ParentNode) => r.querySelector('input[name="risk_dollars"]') as HTMLInputElement;
    risk(root).value = "10";
    risk(root).dispatchEvent(new Event("input", { bubbles: true }));
    document.body.replaceChildren();
    vi.advanceTimersByTime(2000);
    history.replaceState(null, "", "/daytrade?w=1");
    try {
      localStorage.setItem(KEPT_POP, localStorage.getItem(KEPT)!);
      const pop = await open();
      // A new window starts from the last Risk $ set, then keeps its own.
      expect(risk(pop).value).toBe("10");
      risk(pop).value = "20";
      risk(pop).dispatchEvent(new Event("input", { bubbles: true }));
      const keys = Array.from({ length: localStorage.length }, (_, i) => localStorage.key(i) ?? "").filter((k) => k.startsWith("tg.risk.webull."));
      const at = (kept: string) => new RegExp(`\\.${kept.replace(/\./g, "\\.")}\\.[^.]+\\.tile0\\.`);
      expect(keys.some((k) => at(KEPT).test(k) && localStorage.getItem(k) === "10")).toBe(true);
      expect(keys.some((k) => at(KEPT_POP).test(k) && localStorage.getItem(k) === "20")).toBe(true);
    } finally {
      history.replaceState(null, "", "/");
    }
  });

  it("shares typed, then sized to the same count: they are the sizer's, and go with the quote", async () => {
    let quote: any = { ...QUOTE, last: 9.5, bid: 9.9, ask: 10 };
    const calls = base(["webull-paper"], { "/api/schwab/quote": () => quote, "POST /api/webull/preview": { ref: "r1", words: "BUY 10 ABC", live: false, account_id: "W1" } });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "market", size: "" }]);
    const root = await open();
    const set = (name: string, v: string) => {
      const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
    };
    set("qty", "10");
    set("risk_dollars", "10");
    set("stop_price", "9");
    await settle();
    const qty = () => (root.querySelector('input[name="qty"]') as HTMLInputElement).value;
    expect(qty()).toBe("10");
    quote = { ...QUOTE, last: null, bid: null, ask: null };
    vi.advanceTimersByTime(2000);
    await settle();
    expect(qty()).toBe("");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/webull/preview").length).toBe(0);
  });

  it("a nudged price stays when the quote moves", async () => {
    let q: any = QUOTE;
    base(["alpaca-paper"], { "/api/schwab/quote": () => q });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    button(root, "BUY up a cent").click();
    q = { ...QUOTE, ask: 1.2 };
    vi.advanceTimersByTime(2000);
    await settle();
    expect(px(root)).toBe("1.06");
  });
});

/** A LIVE tile Previewed and its Send tapped, the switch read waiting. */
async function confirmWaiting(id: "alpaca-live" | "webull-live", extra: Record<string, any> = {}) {
  const t = LIVE_TILE[id];
  const sw = later();
  let slow = false;
  const calls = base([id], {
    [`${t.api}/trading`]: () => (slow ? sw.p : { on: true }),
    [`POST ${t.api}/preview`]: t.preview,
    [`POST ${t.api}/arm`]: t.arm,
    [`POST ${t.api}/end`]: { ok: true },
    [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "accepted." },
    ...extra,
  });
  keep(1, [t.kept]);
  const root = await open();
  button(root, "Tile 1 BUY").click();
  await settle();
  slow = true;
  sendOf(root).click();
  await settle();
  return { t, sw, calls, root };
}

describe("each action is posted only while its whole form is on the page, signed in", () => {
  const CUTS: [string, (root: HTMLElement) => void][] = [
    ["the Send button alone is taken out", (root) => sendOf(root).remove()],
    ["the line beside Send is taken out", (root) => saysOf(root).remove()],
    ["the size box is taken out", (root) => root.querySelector(".dt-sizerow input")!.remove()],
    [
      "the tile is taken out and put back",
      (root) => {
        const t = root.querySelector(".dt-tile")!;
        const at = t.parentNode!;
        const next = t.nextSibling;
        t.remove();
        at.insertBefore(t, next);
      },
    ],
  ];
  for (const id of ["alpaca-live", "webull-live"] as const)
    for (const [how, cut] of CUTS)
      it(`${id}: Send reading the switch, then ${how}: no Send, the Preview is ended`, async () => {
        const { t, sw, calls, root } = await confirmWaiting(id);
        cut(root);
        sw.done({ on: true });
        await settle();
        expect(posts(calls, `${t.api}/send`).length).toBe(0);
        expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
      });

  it("signed out: a BUY previews nothing, and a Cancel already asked posts nothing", async () => {
    const { SIGNED_IN, SIGNED_OUT } = await import("../src/orderreq");
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": { on: true, mode: "paper", positions: [], orders: [ROW(3, "sent")], account: { masked: "PA…12", key: "KP" } },
      "POST /api/alpaca/preview": { ref: "r1", mode: "paper" },
      "POST /api/alpaca/cancel": { ok: true, words: "Cancel asked." },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, `Cancel: ${W(3)}`).click();
    try {
      window.dispatchEvent(new Event(SIGNED_OUT));
      button(root, "Yes, cancel")?.click();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(posts(calls, "/api/alpaca/cancel").length).toBe(0);
      expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
    } finally {
      window.dispatchEvent(new Event(SIGNED_IN));
    }
  });
});

describe("a switch read off or unread anywhere ends every held Preview at that ticket and mode", () => {
  it("two Webull LIVE tiles: A's Preview is edited away while its switch read waits, the read fails: B's Send sends nothing", async () => {
    const t = LIVE_TILE["webull-live"];
    const sw = later();
    let slow = false;
    let n = 0;
    const calls = base(["webull-live"], {
      [`${t.api}/trading`]: () => (slow ? sw.p : { on: true }),
      [`POST ${t.api}/preview`]: () => ({ ...t.preview, ref: `L${++n}` }),
      [`POST ${t.api}/arm`]: t.arm,
      [`POST ${t.api}/end`]: { ok: true },
      [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "accepted." },
    });
    keep(2, [t.kept, t.kept]);
    const root = await open();
    const [a, b] = [...root.querySelectorAll(".dt-tile")] as HTMLElement[];
    button(a, "Tile 1 BUY").click();
    await settle();
    button(b, "Tile 2 BUY").click();
    await settle();
    const goB = sendOf(b);
    expect(goB.hidden).toBe(false);
    slow = true;
    sendOf(a).click();
    await settle();
    const size = a.querySelector(".dt-sizerow input") as HTMLInputElement;
    size.value = "3";
    size.dispatchEvent(new Event("input", { bubbles: true }));
    sw.done(raw({ error: "down" }, 503));
    await settle();
    slow = false;
    expect(goB.hidden).toBe(true);
    goB.click();
    await settle();
    expect(posts(calls, `${t.api}/send`).length).toBe(0);
    expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L2" });
  });

  it("the minute's switch read: a LIVE switch that fails ends its Preview while another ticket's read still waits", async () => {
    const t = LIVE_TILE["alpaca-live"];
    let failing = false;
    const hang = later();
    const calls = base(["alpaca-live", "webull-paper"], {
      [`${t.api}/trading`]: () => (failing ? raw({ error: "down" }, 503) : { on: true }),
      "/api/webull/trading": () => (failing ? hang.p : { on: true }),
      [`POST ${t.api}/preview`]: t.preview,
      [`POST ${t.api}/arm`]: t.arm,
      [`POST ${t.api}/end`]: { ok: true },
      [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "accepted." },
    });
    keep(1, [t.kept]);
    try {
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      const go = sendOf(root);
      failing = true;
      vi.advanceTimersByTime(60_000);
      await settle();
      expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
      expect(go.hidden).toBe(true);
      go.click();
      await settle();
      expect(posts(calls, `${t.api}/send`).length).toBe(0);
    } finally {
      hang.done({ on: true });
      await settle();
    }
  });
});

describe("the full window, whose tiles have no order sheet", () => {
  it("another account switched on, read once a minute: its tiles are made again and the held Preview is ended", async () => {
    const t = LIVE_TILE["alpaca-live"];
    let paper = false;
    const calls = base(["alpaca-live"], {
      "/api/webull/trading": () => ({ on: paper }),
      [`POST ${t.api}/preview`]: t.preview,
      [`POST ${t.api}/end`]: { ok: true },
    });
    keep(1, [t.kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    const was = root.querySelector(".dt-tile")!;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(root.querySelector(".dt-tile")).toBe(was);
    paper = true;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(root.querySelector(".dt-tile")).not.toBe(was);
    expect(bodies(calls, `${t.api}/end`)).toEqual([{ ref: "L1" }]);
  });

  it("left with a Preview held: it ends as before, with no notice", async () => {
    const t = LIVE_TILE["alpaca-live"];
    const calls = base(["alpaca-live"], { [`POST ${t.api}/preview`]: t.preview, [`POST ${t.api}/end`]: { ok: true } });
    keep(1, [t.kept]);
    const root = await open();
    for (const n of orderNotices()?.querySelectorAll(".order-notice") ?? []) n.remove();
    button(root, "Tile 1 BUY").click();
    await settle();
    window.dispatchEvent(new CustomEvent(LEAVE));
    await settle();
    expect(bodies(calls, `${t.api}/end`)).toEqual([{ ref: "L1" }]);
    expect(document.querySelectorAll(".order-notice").length).toBe(0);
  });

  it("says that Send waits under the Preview's words, and keeps 50% and Close as close as they were", async () => {
    const t = LIVE_TILE["alpaca-live"];
    let whole = true;
    base(["alpaca-live"], {
      "/api/alpaca/live/ticket": () => ({ on: true, mode: "live", positions: [{ symbol: "ABC", qty: "5", free: "5", avg_cost: 1, src: "p" }], orders: [], account: { masked: "LV…34", key: "KL" }, whole }),
      [`POST ${t.api}/preview`]: t.preview,
      [`POST ${t.api}/end`]: { ok: true },
    });
    keep(1, [t.kept]);
    const root = await open();
    expect((root.querySelector(".dt-close-grp") as HTMLElement).style.gap).toBe("3px");
    button(root, "Tile 1 BUY").click();
    await settle();
    whole = false;
    vi.advanceTimersByTime(10_000);
    await settle();
    const out = root.querySelector(".dt-out")!;
    expect(out.children.length).toBeGreaterThan(1);
    expect(out.lastElementChild!.textContent).toContain(WAIT_WHOLE);
  });
});

describe("the session ends while a tile waits for an answer, and the log out then fails", () => {
  const PREVIEW_OVER = "Signed out: this Preview is ended. Preview again.";
  const tile = { symbol: "ABCD", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" };
  const HELD = { ref: "r1", words: "BUY 10 ABCD", mode: "paper" };
  const outOf = (root: HTMLElement) => root.querySelector(".dt-out")!.textContent;
  async function cutAnd(event: string, then: () => void) {
    const { SIGNED_IN } = await import("../src/orderreq");
    try {
      window.dispatchEvent(new Event(event));
      await settle();
    } finally {
      window.dispatchEvent(new Event(SIGNED_IN));
    }
    then();
    await settle();
  }
  beforeEach(() => {
    for (const n of orderNotices()?.querySelectorAll(".order-notice") ?? []) n.remove();
  });

  it.each(["station:signed-out", "station:logged-out"])("a Preview asked for: the tile says that it is ended, and holds none (%s)", async (event) => {
    const answer = later();
    const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": () => answer.p, "POST /api/alpaca/end": { ok: true } });
    keep(1, [tile]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(outOf(root)).toBe("Checking…");
    await cutAnd(event, () => answer.done(HELD));
    expect(outOf(root)).toBe(PREVIEW_OVER);
    expect(sendOf(root).hidden).toBe(true);
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
  });

  it("a Preview not posted yet: the same words, and it is never posted", async () => {
    const gate = later();
    let slow = false;
    const calls = base(["alpaca-paper"], { "/api/daytrade": () => (slow ? gate.p : { on: true }), "POST /api/alpaca/preview": HELD });
    keep(1, [tile]);
    const root = await open();
    slow = true;
    button(root, "Tile 1 BUY").click();
    await settle();
    await cutAnd("station:signed-out", () => gate.done({ on: true }));
    expect(outOf(root)).toBe(PREVIEW_OVER);
    expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
  });

  it("a Send on its way: the tile says where its answer shows and to check the broker, never that it did not go", async () => {
    const answer = later();
    const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": HELD, "POST /api/alpaca/send": () => answer.p });
    keep(1, [tile]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    await cutAnd("station:signed-out", () => {
      expect(outOf(root)).toMatch(/Send .*on its way.* top of the page.* broker/);
      answer.done({ ok: true, status: "sent", words: "Accepted." });
    });
    expect(outOf(root)).toMatch(/top of the page/);
    expect(outOf(root)).not.toMatch(/not sent|nothing|ended|did not/i);
    expect(orderNotices()!.textContent).toContain("Accepted.");
    expect(posts(calls, "/api/alpaca/send").length).toBe(1);
  });

  it("nothing on its way: the tile's line stays as it was", async () => {
    base(["alpaca-paper"]);
    keep(1, [{ ...tile, size: "" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    const was = outOf(root);
    expect(was).not.toBe("");
    await cutAnd("station:signed-out", () => {});
    expect(outOf(root)).toBe(was);
  });
});

describe("only a whole, newer read gives the right to act", () => {
  it("a view read with a part not whole sends nothing and keeps the Preview held: Send waits for a whole read", async () => {
    const t = LIVE_TILE["alpaca-live"];
    let whole = true;
    const calls = base(["alpaca-live"], {
      "/api/alpaca/live/ticket": () => ({ on: true, mode: "live", positions: [], orders: [], account: { masked: "LV…34", key: "KL" }, whole }),
      [`POST ${t.api}/preview`]: t.preview,
      [`POST ${t.api}/arm`]: t.arm,
      [`POST ${t.api}/end`]: { ok: true },
      [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "accepted." },
    });
    keep(1, [t.kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    const go = sendOf(root);
    whole = false;
    vi.advanceTimersByTime(10_000);
    await settle();
    go.click();
    await settle();
    expect(posts(calls, `${t.api}/send`).length).toBe(0);
    expect(bodies(calls, `${t.api}/end`)).toEqual([]);
    expect(root.textContent).toContain(WAIT_WHOLE);
    expect(go.hidden).toBe(false);
    expect(go.disabled).toBe(true);
    whole = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(go.disabled).toBe(false);
    expect(bodies(calls, `${t.api}/end`)).toEqual([]);
  });

  for (const how of ["failed", "not whole"])
    it(`a paper read that is ${how} keeps the Preview held; a whole read lets the same ref go once`, async () => {
      let now = "whole";
      const view = () => (now === "failed" ? { status: 502, error: "Alpaca did not answer" } : { on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key: "KP" }, whole: now === "whole" });
      const calls = base(["alpaca-paper"], {
        "/api/alpaca/ticket": view,
        "POST /api/alpaca/preview": { ref: "r1", words: "BUY 1 ABC", mode: "paper" },
        "POST /api/alpaca/end": { ok: true },
        "POST /api/alpaca/send": { ok: true, status: "sent", words: "Sent." },
      });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(sendOf(root).disabled).toBe(false);
      now = how;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(root.textContent).toContain(WAIT_WHOLE);
      expect(sendOf(root).disabled).toBe(true);
      sendOf(root).click();
      await settle();
      expect(posts(calls, "/api/alpaca/send").length).toBe(0);
      now = "whole";
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
      expect(sendOf(root).disabled).toBe(false);
      sendOf(root).click();
      await settle();
      expect(bodies(calls, "/api/alpaca/send")).toEqual([{ ref: "r1" }]);
    });

  it("the same broker read served again and again does not renew the right to act", async () => {
    const now = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(now);
    try {
      const readAt = new Date(now).toISOString();
      const calls = base(["alpaca-paper"], {
        "/api/alpaca/ticket": () => ({ on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key: "KP" }, read_at: readAt }),
        "POST /api/alpaca/preview": { ref: "r1", mode: "paper" },
      });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
      const root = await open();
      for (let s = 10; s <= 30; s += 10) {
        clock.mockReturnValue(now + s * 1000);
        vi.advanceTimersByTime(10_000);
        await settle();
      }
      expect(root.querySelector<HTMLElement>(".dt-pos .qh-old")!.title).toContain("Not read in time");
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
    } finally {
      clock.mockRestore();
    }
  });

  it("a view whose rows were read before the last one's replaces nothing", async () => {
    let n = 0;
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => (++n === 1 ? { on: true, mode: "paper", positions: [], orders: [ROW(3, "sent")], account: { masked: "PA…12", key: "KP" } } : { on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key: "KP" }, snap_us: 1 }),
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    expect(root.textContent).toContain("BUY 3 ABC,");
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(root.textContent).toContain("BUY 3 ABC,");
  });
});

describe("prices and sizes come only from a quote dated fresh by Schwab, for the symbol asked", () => {
  const px = (root: ParentNode) => (root.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement).value;
  for (const [what, q] of [
    ["10 seconds old", { ...QUOTE, age_s: 10 }],
    ["for another symbol", { ...QUOTE, symbol: "XYZ" }],
    ["delayed by Schwab's word", { ...QUOTE, realtime: false }],
    ["with no time", { ...QUOTE, age_s: undefined }],
  ] as const)
    it(`a quote ${what}: no BUY price, and BUY previews nothing`, async () => {
      const calls = base(["alpaca-paper"], { "/api/schwab/quote": q, "POST /api/alpaca/preview": { ref: "r1", mode: "paper" } });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
      const root = await open();
      expect(px(root)).toBe("");
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
    });

  it("a price that stops being fresh while the tap waits is abandoned: nothing is previewed", async () => {
    const now = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(now);
    try {
      const gate = later();
      let slow = false;
      const calls = base(["alpaca-paper"], { "/api/daytrade": () => (slow ? gate.p : { on: true }), "POST /api/alpaca/preview": { ref: "r1", mode: "paper" } });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
      const root = await open();
      expect(px(root)).toBe("1.05");
      slow = true;
      button(root, "Tile 1 BUY").click();
      await settle();
      clock.mockReturnValue(now + 7000);
      gate.done({ on: true });
      await settle();
      expect(posts(calls, "/api/alpaca/preview").length).toBe(0);
      expect(root.textContent).toContain(PRICE_OLD);
    } finally {
      clock.mockRestore();
    }
  });
});

describe("the sizer is each window's and each tile's, and typed shares stay typed", () => {
  const risk = (r: ParentNode) => r.querySelector('input[name="risk_dollars"]') as HTMLInputElement;
  it("two pop-outs keep their own Risk $; a new one starts from the last set", async () => {
    base(["webull-paper"]);
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
    history.replaceState(null, "", "/daytrade?w=1");
    const name = window.name;
    const again = async (win: string) => {
      document.body.replaceChildren();
      vi.advanceTimersByTime(2000);
      window.name = win;
      return open();
    };
    try {
      window.name = "jz.dt.popa";
      localStorage.setItem(KEPT_POP, localStorage.getItem(KEPT)!);
      const a = await open();
      risk(a).value = "10";
      risk(a).dispatchEvent(new Event("input", { bubbles: true }));
      const b = await again("jz.dt.popb");
      expect(risk(b).value).toBe("10");
      risk(b).value = "20";
      risk(b).dispatchEvent(new Event("input", { bubbles: true }));
      expect(risk(await again("jz.dt.popa")).value).toBe("10");
      expect(risk(await again("jz.dt.popb")).value).toBe("20");
    } finally {
      window.name = name;
      history.replaceState(null, "", "/");
    }
  });

  it("a window that started from the last set keeps that value when another window sets a new one", async () => {
    base(["webull-paper"]);
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
    history.replaceState(null, "", "/daytrade?w=1");
    const name = window.name;
    const again = async (win: string) => {
      document.body.replaceChildren();
      vi.advanceTimersByTime(2000);
      window.name = win;
      return open();
    };
    try {
      window.name = "jz.dt.popa";
      localStorage.setItem(KEPT_POP, localStorage.getItem(KEPT)!);
      const a = await open();
      risk(a).value = "10";
      risk(a).dispatchEvent(new Event("input", { bubbles: true }));
      // B starts from 10 without an edit of its own.
      expect(risk(await again("jz.dt.popb")).value).toBe("10");
      const a2 = await again("jz.dt.popa");
      risk(a2).value = "20";
      risk(a2).dispatchEvent(new Event("input", { bubbles: true }));
      expect(risk(await again("jz.dt.popb")).value).toBe("10");
    } finally {
      window.name = name;
      history.replaceState(null, "", "/");
    }
  });

  it("shares typed under a Risk $ come back typed: the Preview asks for them", async () => {
    const calls = base(["webull-paper"], { "POST /api/webull/preview": { ref: "r1", live: false, account_id: "W1" } });
    keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
    let root = await open();
    risk(root).value = "10";
    risk(root).dispatchEvent(new Event("input", { bubbles: true }));
    const size = () => root.querySelector(".dt-sizerow input") as HTMLInputElement;
    size().value = "2";
    size().dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    document.body.replaceChildren();
    vi.advanceTimersByTime(2000);
    root = await open();
    expect(size().value).toBe("2");
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(posts(calls, "/api/webull/preview")[0]?.body.qty).toBe("2");
  });

  it("an Alpaca account keeps its Risk $ when the service starts again with a new key", async () => {
    let key = "K1";
    base(["alpaca-paper"], { "/api/alpaca/ticket": () => ({ on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key, scope: "S1" } }) });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    let root = await open();
    risk(root).value = "10";
    risk(root).dispatchEvent(new Event("input", { bubbles: true }));
    document.body.replaceChildren();
    vi.advanceTimersByTime(2000);
    key = "K2";
    root = await open();
    expect(risk(root).value).toBe("10");
  });
});

describe("answers and rows that say two things", () => {
  it("a Preview whose words are not its terms has no Send, and is ended", async () => {
    const calls = base(["webull-live"], { "POST /api/webull/live/preview": { ref: "W9", words: "BUY 200 ABC, MARKET, DAY, Webull paper", live: true, account_id: "WL" }, "POST /api/webull/live/end": { ok: true } });
    keep(1, [LIVE_TILE["webull-live"].kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(bodies(calls, "/api/webull/live/end")).toEqual([{ ref: "W9" }]);
    await assertNoSend(root, calls);
  });

  for (const [what, answer] of [
    ["a 408 that says not sent", raw({ error: "Request timed out", not_sent: true }, 408)],
    ["sent and not sent at once", raw({ ok: true, status: "sent", not_sent: true, words: "Sent to Alpaca paper: accepted." })],
    ["not sent with words that say it went", raw({ ok: false, status: "not_sent", words: "Order accepted." })],
    ["a ref used once already", raw({ error: "This Preview was used once already: nothing is sent again (now sent): look at the order." }, 400)],
  ] as const)
    it(`Send answered with ${what}: the order may be out, and nothing says preview again`, async () => {
      const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", mode: "paper" }, "POST /api/alpaca/send": answer, "POST /api/alpaca/end": { ok: true } });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      sendOf(root).click();
      await settle();
      const out = root.querySelector(".dt-out")!.textContent ?? "";
      expect(out).toContain(MAY_BE_OUT);
      expect(out).not.toContain("preview again");
      expect(posts(calls, "/api/alpaca/send").length).toBe(1);
    });

  for (const [what, bad] of [
    ["refused, NEW and not working", { status: "refused", state: "NEW", working: false }],
    ["words of another order", { words: "SELL 9 XYZ, MARKET, DAY, Webull LIVE" }],
  ] as const)
    it(`a LIVE row ${what} is not a view: the last rows stay, with no Cancel`, async () => {
      let n = 0;
      const row = { id: 7, symbol: "ABC", side: "buy", limit_price: "1.00", words: "BUY 1 ABC, LIMIT 1.00, DAY, Webull LIVE", status: "sent", state: "NEW", working: true, account_id: "WL", src: "t" };
      base(["webull-live"], { "/api/webull/live/ticket": () => ({ on: true, live: true, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL" }, positions: [], orders: [++n === 1 ? row : { ...row, ...bad }] }) });
      keep(1, [{ symbol: "ABC", bucket: "webull-live", unit: "shares", type: "limit", size: "" }]);
      const root = await open();
      expect(button(root, `Cancel: ${row.words}`)).toBeDefined();
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(root.textContent).toContain(row.words);
      expect(root.textContent).toContain("not whole");
      expect(root.querySelectorAll(".dt-tile .cx-btn").length).toBe(0);
    });

  it("an unclear Alpaca row under a key not read now says its account can no longer be read here", async () => {
    base(["alpaca-paper"], { "/api/alpaca/ticket": { on: true, mode: "paper", positions: [], orders: [ROW(3, "unclear", { account_key: "OLD" })], account: { masked: "PA…12", key: "KP" } } });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    expect(root.textContent).toContain(UNREADABLE_ACCOUNT);
  });
});

describe("a late answer is said with its own request", () => {
  it("an end not confirmed after the account changed is said above the page, not in the tile now showing another account", async () => {
    let key = "KP";
    base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => ({ on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key } }),
      "POST /api/alpaca/preview": { ref: "r1", mode: "paper" },
      "POST /api/alpaca/end": raw({ error: "down" }, 503),
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    key = "KQ";
    vi.advanceTimersByTime(10_000);
    await settle();
    await settle();
    expect(root.querySelector(".dt-out")!.textContent).not.toContain(UNCONFIRMED);
    expect(orderNotices()!.textContent).toContain(UNCONFIRMED);
    expect(orderNotices()!.textContent).toContain("BUY 1 ABC, LIMIT 1.05, DAY, Alpaca paper");
  });
});

describe("a Close's leftover fraction is said only on the Close it belongs to", () => {
  for (const [what, change] of [
    ["the symbol changes", (root: HTMLElement) => {
      const sym = root.querySelector(".dt-sym") as HTMLInputElement;
      sym.value = "XYZ";
      sym.dispatchEvent(new Event("change"));
    }],
    ["nothing changes", (_: HTMLElement) => {}],
  ] as const)
    it(`a Close of 2.5 Webull shares whose Preview answers after ${what}`, async () => {
      const answer = later();
      base(["webull-paper"], {
        "/api/webull/ticket": { on: true, accounts: [{ account_id: "W1", account_type: "CASH" }], account: { account_id: "W1", label: "CASH" }, positions: [{ symbol: "ABC", qty: "2.5", free: "2.5", src: "p" }], orders: [] },
        "POST /api/webull/preview": () => answer.p,
        "POST /api/webull/end": { ok: true },
      });
      keep(1, [{ symbol: "ABC", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
      const root = await open();
      button(root, "Close").click();
      await settle();
      change(root);
      answer.done({ ref: "R", live: false, account_id: "W1" });
      await settle();
      const said = root.textContent?.includes("0.5 is left for an order of its own") ?? false;
      expect(said).toBe(what === "nothing changes");
    });
});

describe("a tile keeps a Preview the ticket holds through reads that fail or name no account while a request is on its way", () => {
  const STILL = "This program's own pace holds it back. This Send stopped before Alpaca was asked; the Preview is still held: send again.";
  const ok = { on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key: "KP" } };

  it("a paper read that fails while a Send is on its way ends nothing; answered still held, the same ref goes on a whole read", async () => {
    let now = "whole";
    const later: { answer?: (v: any) => void } = {};
    let n = 0;
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => (now === "failed" ? { status: 502, error: "Alpaca did not answer" } : ok),
      "POST /api/alpaca/preview": { ref: "r1", words: "BUY 1 ABC", mode: "paper" },
      "POST /api/alpaca/end": { ok: true },
      "POST /api/alpaca/send": () => (++n === 1 ? new Promise((res) => (later.answer = res)) : { ok: true, status: "sent", words: "Sent." }),
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    expect(later.answer).toBeDefined();
    now = "failed";
    vi.advanceTimersByTime(10_000);
    await settle();
    later.answer?.(raw({ error: STILL, still_held: true }, 400));
    await settle();
    expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
    expect(sendOf(root).disabled).toBe(true);
    now = "whole";
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(sendOf(root).disabled).toBe(false);
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/alpaca/send")).toEqual([{ ref: "r1" }, { ref: "r1" }]);
    expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
  });

  it("a paper read on but naming no account while a Preview is asked keeps its answer; Send waits, then the same ref goes on a whole read", async () => {
    let now = "whole";
    const later: { answer?: (v: any) => void } = {};
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => (now === "none" ? { ...ok, account: null, whole: false } : ok),
      "POST /api/alpaca/preview": () => new Promise((res) => (later.answer = res)),
      "POST /api/alpaca/end": { ok: true },
      "POST /api/alpaca/send": { ok: true, status: "sent", words: "Sent." },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    now = "none";
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(later.answer).toBeDefined();
    later.answer?.({ ref: "r1", words: "BUY 1 ABC", mode: "paper" });
    await settle();
    expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
    expect(sendOf(root).hidden).toBe(false);
    expect(sendOf(root).disabled).toBe(true);
    now = "whole";
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(sendOf(root).disabled).toBe(false);
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/alpaca/send")).toEqual([{ ref: "r1" }]);
    expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
  });

  for (const at of ["Preview", "Send"] as const)
    it(`shares the sizer wrote stay through a read on but not whole while the ${at} is on its way: nothing is ended, Send waits, then the same ref goes once on a whole read`, async () => {
      let now = "whole";
      const later: { answer?: (v: any) => void } = {};
      let n = 0;
      const calls = base(["alpaca-paper"], {
        "/api/schwab/quote": { ...QUOTE, last: 10, bid: 9.9, ask: 10 },
        "/api/alpaca/ticket": () => (now === "part" ? { ...ok, whole: false, problem: "orders: not read" } : ok),
        "POST /api/alpaca/preview": () => (at === "Preview" ? new Promise((res) => (later.answer = res)) : { ref: "r1", words: "BUY 10 ABC", mode: "paper" }),
        "POST /api/alpaca/end": { ok: true },
        "POST /api/alpaca/send": () => (at === "Send" && ++n === 1 ? new Promise((res) => (later.answer = res)) : { ok: true, status: "sent", words: "Sent." }),
      });
      keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "market", size: "" }]);
      const root = await open();
      const set = (name: string, v: string) => {
        const i = root.querySelector(`input[name="${name}"]`) as HTMLInputElement;
        i.value = v;
        i.dispatchEvent(new Event("input", { bubbles: true }));
      };
      set("risk_dollars", "10");
      set("stop_price", "9");
      expect(root.querySelector(".tg-status")!.textContent).toContain("Sized: 10 sh");
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(posts(calls, "/api/alpaca/preview")[0].body.qty).toBe("10");
      if (at === "Send") {
        sendOf(root).click();
        await settle();
      }
      expect(later.answer).toBeDefined();
      now = "part";
      vi.advanceTimersByTime(10_000);
      await settle();
      later.answer?.(at === "Preview" ? { ref: "r1", words: "BUY 10 ABC", mode: "paper" } : raw({ error: STILL, still_held: true }, 400));
      await settle();
      expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
      expect(sendOf(root).hidden).toBe(false);
      expect(sendOf(root).disabled).toBe(true);
      now = "whole";
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(sendOf(root).disabled).toBe(false);
      sendOf(root).click();
      await settle();
      expect(bodies(calls, "/api/alpaca/send")).toEqual(at === "Send" ? [{ ref: "r1" }, { ref: "r1" }] : [{ ref: "r1" }]);
      expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
      expect(posts(calls, "/api/alpaca/preview").length).toBe(1);
    });

  it("a Preview answered after the read stopped being fresh, before the tile's next tick, is kept; Send waits, then the same ref goes on a fresh read", async () => {
    const later: { answer?: (v: any) => void } = {};
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": ok,
      "POST /api/alpaca/preview": () => new Promise((res) => (later.answer = res)),
      "POST /api/alpaca/end": { ok: true },
      "POST /api/alpaca/send": { ok: true, status: "sent", words: "Sent." },
    });
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    expect(later.answer).toBeDefined();
    const t = Date.now();
    const clock = vi.spyOn(Date, "now").mockImplementation(() => t + 30_000);
    try {
      later.answer?.({ ref: "r1", words: "BUY 1 ABC", mode: "paper" });
      await settle();
      expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
      expect(sendOf(root).hidden).toBe(false);
      expect(sendOf(root).disabled).toBe(true);
    } finally {
      clock.mockRestore();
    }
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(sendOf(root).disabled).toBe(false);
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/alpaca/send")).toEqual([{ ref: "r1" }]);
    expect(bodies(calls, "/api/alpaca/end")).toEqual([]);
  });

  it("a LIVE Send interrupted by a failed read, its switch answering after a whole read: nothing is sent or ended, and a new Send · LIVE sends the same ref", async () => {
    const sw = later();
    let slow = false;
    let down = false;
    const calls = base(["webull-live"], {
      "/api/webull/live/ticket": () => (down ? { status: 503, error: "down" } : WL2("LA")),
      "/api/webull/live/trading": () => (slow ? sw.p : { on: true }),
      "POST /api/webull/live/preview": { ref: "L1", words: "BUY 1 ABC, Webull LIVE", live: true, account_id: "LA" },
      "POST /api/webull/live/arm": { armed: true, arm_for_s: 60 },
      "POST /api/webull/live/end": { ok: true },
      "POST /api/webull/live/send": { ok: true, status: "sent", words: "Sent." },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", account: "LA", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    slow = true;
    sendOf(root).click();
    await settle();
    down = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    down = false;
    vi.advanceTimersByTime(10_000);
    await settle();
    slow = false;
    sw.done({ on: true });
    await settle();
    expect(posts(calls, "/api/webull/live/send").length).toBe(0);
    expect(posts(calls, "/api/webull/live/end").length).toBe(0);
    expect(root.textContent).not.toContain(WAIT_WHOLE);
    expect(sendOf(root).disabled).toBe(false);
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/webull/live/send")).toEqual([{ ref: "L1" }]);
    expect(posts(calls, "/api/webull/live/end").length).toBe(0);
  });

  it("a LIVE Send interrupted by a failed read during arm clears the wait text on recovery and sends only on a fresh click", async () => {
    const arm = later();
    let arms = 0;
    let down = false;
    const calls = base(["webull-live"], {
      "/api/webull/live/ticket": () => (down ? { status: 503, error: "down" } : WL2("LA")),
      "/api/webull/live/trading": { on: true },
      "POST /api/webull/live/preview": { ref: "L1", words: "BUY 1 ABC, Webull LIVE", live: true, account_id: "LA" },
      "POST /api/webull/live/arm": () => (++arms === 1 ? arm.p : { armed: true, arm_for_s: 60 }),
      "POST /api/webull/live/end": { ok: true },
      "POST /api/webull/live/send": { ok: true, status: "sent", words: "Sent." },
    });
    keep(1, [{ symbol: "ABC", bucket: "webull-live", account: "LA", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    down = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(root.textContent).toContain(WAIT_WHOLE);
    expect(sendOf(root).disabled).toBe(true);
    down = false;
    vi.advanceTimersByTime(10_000);
    await settle();
    arm.done({ armed: true, arm_for_s: 60 });
    await settle();
    expect(posts(calls, "/api/webull/live/send").length).toBe(0);
    expect(posts(calls, "/api/webull/live/end").length).toBe(0);
    expect(root.textContent).not.toContain(WAIT_WHOLE);
    expect(sendOf(root).disabled).toBe(false);
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/webull/live/send")).toEqual([{ ref: "L1" }]);
    expect(posts(calls, "/api/webull/live/end").length).toBe(0);
  });

  it("hiding the tile form before Send · LIVE or during its switch read ends the Preview and sends nothing", async () => {
    const t = LIVE_TILE["alpaca-live"];
    const sw = later();
    let slow = false;
    const calls = base(["alpaca-live"], {
      [`${t.api}/trading`]: () => (slow ? sw.p : { on: true }),
      [`POST ${t.api}/preview`]: t.preview,
      [`POST ${t.api}/arm`]: t.arm,
      [`POST ${t.api}/end`]: { ok: true },
      [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "Sent." },
    });
    keep(1, [t.kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    (root.querySelector(".dt-order form") as HTMLElement).hidden = true;
    sendOf(root).click();
    await settle();
    expect(posts(calls, `${t.api}/send`).length).toBe(0);
    expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });

    document.body.replaceChildren();
    slow = false;
    const sw2 = later();
    const calls2 = base(["alpaca-live"], {
      [`${t.api}/trading`]: () => (slow ? sw2.p : { on: true }),
      [`POST ${t.api}/preview`]: t.preview,
      [`POST ${t.api}/arm`]: t.arm,
      [`POST ${t.api}/end`]: { ok: true },
      [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "Sent." },
    });
    const root2 = await open();
    button(root2, "Tile 1 BUY").click();
    await settle();
    slow = true;
    sendOf(root2).click();
    await settle();
    (root2.querySelector(".dt-order form") as HTMLElement).hidden = true;
    sw2.done({ on: true });
    await settle();
    expect(posts(calls2, `${t.api}/send`).length).toBe(0);
    expect(bodies(calls2, `${t.api}/end`)).toContainEqual({ ref: "L1" });
  });

  it("Day Trade help states that Send · LIVE places the live order immediately and distinguishes temporary waits from hold-ending events", async () => {
    base(["alpaca-live"]);
    const root = await open();
    const helpBtn = root.querySelector('button[aria-label="Explain the day-trade screen"]') as HTMLButtonElement;
    expect(helpBtn).toBeTruthy();
    helpBtn.click();
    const tip = document.getElementById(helpBtn.getAttribute("aria-describedby")!)!;
    expect(tip.textContent).toContain("Send · LIVE places the live order immediately after the checks, with no further confirmation");
    expect(tip.textContent).toContain("Send waits and the Preview stays held for a fresh read");
    expect(tip.textContent).not.toContain("asks you to confirm once more");
  });

  for (const during of ["arm", "trading"] as const)
    it(`LIVE tile: between-timer freshness expiry and replacement during ${during} blocks continuation and sends on next explicit tap`, async () => {
      vi.useRealTimers();
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
      const T0 = 1_700_000_000_000;
      let nowMs = T0;
      const clock = vi.spyOn(Date, "now").mockImplementation(() => nowMs);
      try {
        const t = LIVE_TILE["alpaca-live"];
        const arm = later();
        const sw = later();
        let arms = 0;
        let holdsArm = true;
        let holdsSw = false;
        let poll = 0;
        const poll20 = later();
        let snapSeq = 0;
        const mkView = (readMs: number, snapMs: number) => ({
          on: true,
          mode: "live",
          whole: true,
          positions_fresh: true,
          positions: [],
          orders: [],
          account: { masked: "LV…34", key: "KL" },
          read_at: new Date(readMs).toISOString(),
          snap_us: snapMs * 1000 + ++snapSeq,
        });
        const calls = base(["alpaca-live"], {
          "/api/alpaca/live/ticket": () => {
            poll++;
            if (poll === 1) return mkView(T0, T0 + 1);
            if (poll === 2) return mkView(T0 + 2_000, T0 + 10_000);
            if (poll === 3) return poll20.p;
            return mkView(nowMs, nowMs + 1);
          },
          [`${t.api}/trading`]: () => (during === "trading" && holdsSw ? sw.p : { on: true }),
          [`POST ${t.api}/preview`]: t.preview,
          [`POST ${t.api}/arm`]: () => (during === "arm" && holdsArm && ++arms === 1 ? arm.p : t.arm),
          [`POST ${t.api}/end`]: { ok: true },
          [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "Sent." },
        });
        keep(1, [t.kept]);
        const root = document.createElement("div");
        document.body.append(root);
        await daytradePage(root);
        await vi.advanceTimersByTimeAsync(0);
        button(root, "Tile 1 BUY").click();
        await vi.advanceTimersByTimeAsync(0);

        nowMs = T0 + 10_000;
        await vi.advanceTimersByTimeAsync(10_000);

        nowMs = T0 + 20_000;
        await vi.advanceTimersByTimeAsync(10_000);

        for (const ms of [22_000, 24_000, 26_000]) {
          nowMs = T0 + ms;
          await vi.advanceTimersByTimeAsync(2_000);
        }
        expect(sendOf(root).disabled).toBe(false);

        nowMs = T0 + 26_500;
        if (during === "trading") holdsSw = true;
        sendOf(root).click();
        await vi.advanceTimersByTimeAsync(0);

        nowMs = T0 + 27_400;
        poll20.done(mkView(T0 + 27_300, T0 + 27_400));
        await vi.advanceTimersByTimeAsync(0);

        nowMs = T0 + 27_500;
        holdsArm = false;
        holdsSw = false;
        if (during === "arm") arm.done(t.arm);
        else sw.done({ on: true });
        await vi.advanceTimersByTimeAsync(0);

        expect(posts(calls, `${t.api}/send`).length).toBe(0);
        expect(posts(calls, `${t.api}/end`).length).toBe(0);
        expect(sendOf(root).disabled).toBe(false);

        nowMs = T0 + 27_600;
        sendOf(root).click();
        await vi.advanceTimersByTimeAsync(0);
        expect(bodies(calls, `${t.api}/send`)).toEqual([{ ref: "L1" }]);
        expect(posts(calls, `${t.api}/end`).length).toBe(0);
      } finally {
        clock.mockRestore();
      }
    });

  for (const when of ["before click", "during arm", "during trading"] as const)
    for (const how of [
      "hiddenDigit",
      "relabelSend",
      "sendHiddenSpan",
      "sendAriaLabel",
      "sendAriaLabelledBy",
      "saysAriaLabelledBy",
      "opacityZero",
      "ariaHidden",
      "riskLabelForSend",
      "addedLabelForSend",
      "ariaHiddenUpper",
      "opacityCalcZero",
    ] as const)
      it(`LIVE tile: displayed order ${how} ${when} blocks send and ends Preview without calling /trading`, async () => {
        const t = LIVE_TILE["alpaca-live"];
        const arm = later();
        const sw = later();
        let holdArm = false;
        let holdSw = false;
        const calls = base(["alpaca-live"], {
          [`${t.api}/trading`]: () => (holdSw ? sw.p : { on: true }),
          [`POST ${t.api}/preview`]: t.preview,
          [`POST ${t.api}/arm`]: () => (holdArm ? arm.p : t.arm),
          [`POST ${t.api}/end`]: { ok: true },
          [`POST ${t.api}/send`]: { ok: true, status: "sent", words: "Sent." },
        });
        keep(1, [t.kept]);
        const root = await open();
        button(root, "Tile 1 BUY").click();
        await settle();
        const says = saysOf(root);
        const send = sendOf(root);
        let trigger = () => send.click();
        const tamper = () => {
          if (how === "hiddenDigit") says.innerHTML = says.textContent!.replace("$50", "$5<span hidden>0</span>");
          else if (how === "relabelSend") (send.firstChild as Text).data = "Preview";
          else if (how === "sendHiddenSpan") send.innerHTML = "Send<span hidden> · LIVE</span>";
          else if (how === "sendAriaLabel") send.setAttribute("aria-label", "Preview paper order");
          else if (how === "sendAriaLabelledBy") send.setAttribute("aria-labelledby", "fake-lbl");
          else if (how === "saysAriaLabelledBy") says.setAttribute("aria-labelledby", "fake-lbl");
          else if (how === "opacityZero") says.style.opacity = "0";
          else if (how === "ariaHidden") says.setAttribute("aria-hidden", "true");
          else if (how === "riskLabelForSend") {
            const risk = root.querySelector('input[name="risk_dollars"]')!.closest("label") as HTMLLabelElement;
            send.id = "place-dt";
            risk.htmlFor = send.id;
            trigger = () => risk.click();
          } else if (how === "addedLabelForSend") {
            const lbl = document.createElement("label");
            lbl.htmlFor = "place-dt2";
            lbl.textContent = "Preview paper order";
            send.id = "place-dt2";
            root.append(lbl);
            trigger = () => lbl.click();
          } else if (how === "ariaHiddenUpper") says.setAttribute("aria-hidden", "TRUE");
          else says.style.opacity = "calc(0)";
        };
        const swBefore = calls.filter((c) => c.path === `${t.api}/trading`).length;
        if (when === "before click") {
          tamper();
          trigger();
        } else if (when === "during arm") {
          holdArm = true;
          send.click();
          await settle();
          tamper();
          arm.done(t.arm);
        } else {
          holdSw = true;
          send.click();
          await settle();
          tamper();
          sw.done({ on: true });
        }
        await settle();
        expect(posts(calls, `${t.api}/send`).length).toBe(0);
        expect(bodies(calls, `${t.api}/end`)).toContainEqual({ ref: "L1" });
        expect(posts(calls, `${t.api}/arm`).length).toBe(when === "before click" ? 0 : 1);
        if (when !== "during trading") expect(calls.filter((c) => c.path === `${t.api}/trading`).length).toBe(swBefore);
      });

  it("LIVE tile: backend NOT_ARMED still_held translates away obsolete second-tap confirm instructions", async () => {
    const t = LIVE_TILE["webull-live"];
    let n = 0;
    const NOT_ARMED = "This live Preview has no real-money confirm, or its minute is over: confirm it first (the second tap), then send within a minute. The Preview is still held.";
    const calls = base(["webull-live"], {
      "POST /api/webull/live/preview": t.preview,
      "POST /api/webull/live/arm": t.arm,
      "POST /api/webull/live/end": { ok: true },
    });
    rawAt(calls, "/api/webull/live/send", () =>
      ++n === 1 ? new Response(JSON.stringify({ error: NOT_ARMED, still_held: true }), { status: 400 }) : new Response(JSON.stringify({ ok: true, status: "sent", words: "Sent." }), { status: 200 }),
    );
    keep(1, [t.kept]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    sendOf(root).click();
    await settle();
    expect(root.querySelector(".dt-out")?.textContent).toContain("The live check expired. The Preview is still held. Tap Send · LIVE again only if you want to place this order after the checks.");
    expect(root.querySelector(".dt-out")?.textContent).not.toContain("confirm it first");
    sendOf(root).click();
    await settle();
    expect(bodies(calls, "/api/webull/live/send")).toEqual([{ ref: "L1" }, { ref: "L1" }]);
  });
});

describe("no order screen posts an order step past its owner", () => {
  it("Preview, arm, Send, Confirm and Cancel are posted only through the owner's gate or cancelPost", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const dir = `${(globalThis as any).process.cwd()}/src`;
    const files = ["daytrade/tile.ts", "daytrade/page.ts", "daytrade/buckets.ts", "pages/alpacaticket.ts", "pages/webullticket.ts", "pages/oneticket.ts", "cancelcells.ts"];
    for (const f of files) {
      const text = readFileSync(`${dir}/${f}`, "utf8") as string;
      expect(text).not.toMatch(/\b(post|fetch|beacon)\([^)]*\/(preview|arm|send|confirm|cancel)\b/);
    }
  });
});

describe("day trade tile: Preview labels, Webull % outside hours, overnight quote autofill, and hidden sub-account sync", () => {
  it("labels action buttons Preview BUY / Preview SELL while keeping aria-labels", async () => {
    base(["webull-live"]);
    keep(1, [{ symbol: "ATPC", bucket: "webull-live", unit: "shares", type: "limit", size: "5" }]);
    const root = await open();
    const buy = root.querySelector(".dt-buy") as HTMLButtonElement;
    const sell = root.querySelector(".dt-sell") as HTMLButtonElement;
    expect(buy.textContent).toBe("Preview BUY");
    expect(sell.textContent).toBe("Preview SELL");
    expect(buy.getAttribute("aria-label")).toBe("Tile 1 BUY");
    expect(sell.getAttribute("aria-label")).toBe("Tile 1 SELL");
  });

  it("enables % sizing on Webull during Overnight and posts percent in Preview", async () => {
    const calls = base(["webull-live"], {
      "/api/webull/live/ticket": {
        on: true,
        live: true,
        picker: true,
        accounts: [{ account_id: "WM", account_type: "MARGIN", label: "MARGIN · ...463" }],
        account: { account_id: "WM", label: "MARGIN · ...463", buying_power: 1000 },
        positions_fresh: true,
        positions: [],
        orders: [],
      },
      "POST /api/webull/live/preview": (b: any) => ({ ref: "W1", words: "BUY 25% ATPC", live: true, account_id: b.account_id }),
    });
    keep(1, [{ symbol: "ATPC", bucket: "webull-live", account: "WM", unit: "shares", type: "limit", session: "overnight", size: "5" }]);
    const root = await open();
    const pctBtn = [...root.querySelectorAll(".dt-units button")].find((b) => b.textContent === "%") as HTMLButtonElement;
    expect(pctBtn.disabled).toBe(false);
    pctBtn.click();
    const pctIn = root.querySelector('input[name="percent"]') as HTMLInputElement;
    pctIn.value = "25";
    pctIn.dispatchEvent(new Event("input", { bubbles: true }));
    expect(loadKept().tiles[0]).toMatchObject({ unit: "percent", type: "limit", session: "overnight", size: "25" });
    button(root, "Tile 1 BUY").click();
    await settle();
    const p = posts(calls, "/api/webull/live/preview");
    expect(p.length).toBe(1);
    expect(p[0].body).toMatchObject({ percent: "25", order_type: "limit", session: "overnight", symbol: "ATPC", account_id: "WM" });
  });

  it("autofills limit prices from Webull live overnight quotes when Schwab is stale, and offers Fill button when both are stale", async () => {
    const freshMs = Date.now() - 2000;
    base(["webull-live"], {
      "/api/schwab/quote": { symbol: "ATPC", last: 1.72, bid: 1.72, ask: 1.74, realtime: true, age_s: 7640, src: "Schwab" },
      "/api/webull/quotes": {
        quotes: [
          {
            symbol: "ATPC",
            overnight_last: 1.81,
            overnight_bid: 1.8,
            overnight_ask: 1.82,
            overnight_trade_ms: freshMs,
            close: 1.7,
            src: "Webull live",
          },
        ],
      },
      "/api/webull/live/ticket": {
        on: true,
        live: true,
        accounts: [{ account_id: "WM", account_type: "MARGIN", label: "MARGIN · ...463" }],
        account: { account_id: "WM", label: "MARGIN · ...463", buying_power: 1000 },
        positions_fresh: true,
        positions: [],
        orders: [],
      },
    });
    keep(1, [{ symbol: "ATPC", bucket: "webull-live", account: "WM", unit: "shares", type: "limit", session: "overnight", size: "1" }]);
    const root = await open();
    expect((root.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement).value).toBe("1.82");
    expect((root.querySelector('[aria-label="Tile 1 SELL limit"]') as HTMLInputElement).value).toBe("1.80");
    expect((root.querySelector(".dt-fill-px") as HTMLButtonElement).hidden).toBe(true);
    root.remove();

    // When both Schwab and Webull are stale: auto-fill stays blank, Fill 1.74/1.72 fills both & pauses Track.
    const staleMs = Date.now() - 120_000;
    base(["webull-live"], {
      "/api/schwab/quote": { symbol: "ATPC", last: 1.72, bid: 1.72, ask: 1.74, realtime: true, age_s: 7640, src: "Schwab" },
      "/api/webull/quotes": {
        quotes: [{ symbol: "ATPC", overnight_last: 1.73, overnight_bid: 1.72, overnight_ask: 1.74, overnight_trade_ms: staleMs, src: "Webull" }],
      },
      "/api/webull/live/ticket": {
        on: true,
        live: true,
        accounts: [{ account_id: "WM", account_type: "MARGIN", label: "MARGIN · ...463" }],
        account: { account_id: "WM", label: "MARGIN · ...463", buying_power: 1000 },
        positions_fresh: true,
        positions: [],
        orders: [],
      },
    });
    const root2 = await open();
    const buyIn = root2.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement;
    const sellIn = root2.querySelector('[aria-label="Tile 1 SELL limit"]') as HTMLInputElement;
    const fillBtn = root2.querySelector(".dt-fill-px") as HTMLButtonElement;
    expect(buyIn.value).toBe("");
    expect(fillBtn.hidden).toBe(false);
    expect(fillBtn.textContent).toBe("Fill 1.74/1.72");
    fillBtn.click();
    expect(buyIn.value).toBe("1.74");
    expect(sellIn.value).toBe("1.72");
    expect(buyIn.dataset.auto).toBe("0");
    expect(sellIn.dataset.auto).toBe("0");
    expect((root2.querySelector(".dt-track-btn") as HTMLButtonElement).textContent).toBe("Track");
  });

  it("auto-skips a hidden flat Webull sub-account and re-follows the visible sub-account", async () => {
    shown.setShown({ brokers: [], accounts: ["webull:live:CASH_HID"] });
    const calls = base(["webull-live"], {
      "/api/accounts": {
        accounts: [
          { key: "webull:live:CASH_HID", broker: "Webull", live: true, label: "CASH · ...HU3", cash: 0.51, available: 0.51, figures: [], pnls: [], positions: [], working: [] },
          { key: "webull:live:MARGIN_VIS", broker: "Webull", live: true, label: "MARGIN · ...463", cash: 500, available: 500, figures: [], pnls: [], positions: [], working: [] },
        ],
      },
    });
    vi.stubGlobal(
      "fetch",
      ((inner) => async (path: string, init: RequestInit = {}) => {
        if (path.startsWith("/api/webull/live/ticket")) {
          calls.push({ method: "GET", path, body: null });
          const id = new URLSearchParams(path.split("?")[1] ?? "").get("account_id") || "CASH_HID";
          return new Response(
            JSON.stringify(
              fillView("webull", {
                on: true,
                live: true,
                picker: true,
                accounts: [
                  { account_id: "CASH_HID", account_type: "CASH", label: "CASH · ...HU3" },
                  { account_id: "MARGIN_VIS", account_type: "MARGIN", label: "MARGIN · ...463" },
                ],
                account: {
                  account_id: id,
                  account_type: id === "MARGIN_VIS" ? "MARGIN" : "CASH",
                  label: id === "MARGIN_VIS" ? "MARGIN · ...463" : "CASH · ...HU3",
                  buying_power: id === "MARGIN_VIS" ? 500 : 0.51,
                },
                positions_fresh: true,
                positions: [],
                orders: [],
              }),
            ),
            { status: 200 },
          );
        }
        return inner(path, init);
      })(globalThis.fetch),
    );
    keep(1, [{ symbol: "ATPC", bucket: "webull-live", account: "", unit: "shares", type: "limit", size: "1" }]);
    const root = await open();
    await settle();
    expect(loadKept().tiles[0].account).toBe("MARGIN_VIS");
    expect(calls.some((c) => c.path.includes("account_id=MARGIN_VIS"))).toBe(true);
    expect((root.querySelector(".dt-sub") as HTMLSelectElement).value).toBe("MARGIN_VIS");
    expect(root.querySelector(".dt-acct-hero")?.textContent).toContain("MARGIN · ...463");
    expect(root.querySelector(".dt-acct-hero")?.textContent).not.toContain("CASH · ...HU3");
  });
});

describe("an account read that fails while a request is on its way", () => {
  const tile = { symbol: "ABCD", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" };
  const HELD = { ref: "r1", words: "BUY 10 ABCD", mode: "paper" };
  const VIEW = { on: true, mode: "paper", positions: [], orders: [], account: { masked: "PA…12", key: "KP" } };
  const outOf = (root: HTMLElement) => root.querySelector(".dt-out")!.textContent;
  /** One tile with its Preview asked for, or that Preview's Send on its way: answer gives what it waits for, read the next read of its account. */
  async function onItsWay(what: "Preview" | "Send") {
    let down = false;
    let other = true;
    const answer = later();
    const calls = base(["alpaca-paper"], {
      "/api/alpaca/ticket": () => (down ? { status: 502, error: "Alpaca did not answer" } : VIEW),
      "/api/webull/trading": () => (other ? { on: true } : raw({ error: "down" }, 503)),
      "POST /api/alpaca/preview": () => (what === "Send" ? HELD : answer.p),
      "POST /api/alpaca/send": () => answer.p,
      "POST /api/alpaca/end": { ok: true },
    });
    keep(1, [tile]);
    const root = await open();
    button(root, "Tile 1 BUY").click();
    await settle();
    if (what === "Send") {
      sendOf(root).click();
      await settle();
      expect(posts(calls, "/api/alpaca/send").length).toBe(1);
    }
    const read = async (whole: boolean, ms = 10_000) => {
      down = !whole;
      vi.advanceTimersByTime(ms);
      await settle();
    };
    return { calls, root, answer, read, otherFails: () => (other = false) };
  }

  it("a Send: the tile never says that its Preview is still held, before its answer or after", async () => {
    const { calls, root, answer, read } = await onItsWay("Send");
    await read(false);
    expect(outOf(root)).not.toContain(WAIT_WHOLE);
    answer.done({ ok: true, status: "sent", words: "Accepted." });
    await settle();
    expect(orderNotices()!.textContent).toContain("Accepted.");
    for (const whole of [false, true]) {
      expect(outOf(root)).not.toContain(WAIT_WHOLE);
      await read(whole);
    }
    expect(outOf(root)).not.toContain(WAIT_WHOLE);
    expect(sendOf(root).hidden).toBe(true);
    expect(posts(calls, "/api/alpaca/send").length).toBe(1);
  });

  it("a Preview still being checked: it says that Send waits", async () => {
    const { root, answer, read } = await onItsWay("Preview");
    await read(false);
    expect(outOf(root)).toContain(WAIT_WHOLE);
    answer.done(HELD);
    await settle();
    expect(outOf(root)).toContain(WAIT_WHOLE);
    expect(sendOf(root).disabled).toBe(true);
    await read(true);
    expect(outOf(root)).not.toContain(WAIT_WHOLE);
    expect(sendOf(root).disabled).toBe(false);
  });

  it("a Preview already ended by a change: it never says that it is still held", async () => {
    const { calls, root, answer, read } = await onItsWay("Preview");
    const size = root.querySelector('input[name="qty"]') as HTMLInputElement;
    size.value = "20";
    size.dispatchEvent(new Event("input", { bubbles: true }));
    await read(false);
    expect(outOf(root)).not.toContain(WAIT_WHOLE);
    answer.done(HELD);
    await settle();
    expect(outOf(root)).not.toContain(WAIT_WHOLE);
    expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
  });

  it("a Preview ended after Send was said to wait: the next read takes those words away", async () => {
    const { root, read, otherFails } = await onItsWay("Preview");
    await read(false);
    expect(outOf(root)).toContain(WAIT_WHOLE);
    otherFails();
    await read(false, 60_000);
    await read(false);
    expect(outOf(root)).not.toContain(WAIT_WHOLE);
  });

  it.each([
    ["Send", "Signed out with a Send on its way: its answer shows at the top of the page. Check the broker too."],
    ["Preview", "Signed out: this Preview is ended. Preview again."],
  ] as const)("signed out with a %s on its way: only that is said", async (what, words) => {
    const { SIGNED_IN } = await import("../src/orderreq");
    const { root, read } = await onItsWay(what);
    try {
      window.dispatchEvent(new Event("station:signed-out"));
      await settle();
      expect(outOf(root)).toBe(words);
      await read(false);
      await read(false);
      expect(outOf(root)).toBe(words);
    } finally {
      window.dispatchEvent(new Event(SIGNED_IN));
    }
  });
});

describe("the switches read once a minute", () => {
  const HOLDS = { symbol: "ABCD", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" };
  const tilesOf = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>(".dt-tile")];
  const minute = async () => {
    vi.advanceTimersByTime(60_000);
    await settle();
  };

  it("a tile whose account stays off: no tile is made again, and another's held Preview stays", async () => {
    const calls = base(["alpaca-paper"], { "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABCD", mode: "paper" }, "POST /api/alpaca/end": { ok: true } });
    keep(2, [HOLDS, { symbol: "LMNO", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    const was = tilesOf(root);
    expect(was[1].textContent).toContain("Webull paper is off");
    button(root, "Tile 1 BUY").click();
    await settle();
    for (let i = 0; i < 3; i++) {
      await minute();
      expect(tilesOf(root).map((t, i) => t === was[i])).toEqual([true, true]);
      expect(sendOf(was[0]).hidden).toBe(false);
      expect(sendOf(was[0]).disabled).toBe(false);
    }
    expect(posts(calls, "/api/alpaca/end").length).toBe(0);
  });

  for (const [shows, second] of [
    ["one a tile shows", "webull-paper"],
    ["one no tile shows", "alpaca-paper"],
  ] as const)
    it(`an off account not read once, ${shows}: a Preview held on another tile is said to be ended`, async () => {
      let down = false;
      base(["alpaca-paper"], {
        "/api/webull/trading": () => (down ? raw({ error: "down" }, 503) : { on: false }),
        "POST /api/alpaca/preview": { ref: "r1", words: "BUY 10 ABCD", mode: "paper" },
        "POST /api/alpaca/end": { ok: true },
      });
      keep(2, [HOLDS, { symbol: "LMNO", bucket: second, unit: "shares", type: "limit", size: "" }]);
      const root = await open();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(sendOf(tilesOf(root)[0]).hidden).toBe(false);
      const notices = () => orderNotices()?.textContent ?? "";
      for (const next of [true, false]) {
        for (const n of orderNotices()?.querySelectorAll(".order-notice") ?? []) n.remove();
        down = next;
        await minute();
        expect(sendOf(tilesOf(root)[0]).hidden).toBe(true);
        expect(notices()).toContain("Tile 1 \u00b7 ABCD:");
        expect(notices()).toContain("the tiles were made again: what was previewed is ended and was not sent");
        button(root, "Tile 1 BUY").click();
        await settle();
        expect(sendOf(tilesOf(root)[0]).hidden).toBe(false);
      }
    });

  it("an account that really changes is noticed each time, and only then", async () => {
    let now: "on" | "off" | "not read" = "not read";
    base([], { "/api/webull/trading": () => (now === "not read" ? raw({ error: "down" }, 503) : { on: now === "on" }) });
    keep(1, [{ symbol: "LMNO", bucket: "webull-paper", unit: "shares", type: "limit", size: "" }]);
    const root = await open();
    const says = { on: "Preview BUY", off: "Webull paper is off", "not read": "Webull paper's switch could not be read" };
    expect(root.textContent).toContain(says["not read"]);
    for (const [next, again] of [
      ["off", true],
      ["off", false],
      ["not read", true],
      ["not read", false],
      ["off", true],
      ["on", true],
      ["on", false],
      ["off", true],
      ["off", false],
      ["on", true],
    ] as const) {
      const [was] = tilesOf(root);
      now = next;
      await minute();
      expect(tilesOf(root)[0] !== was, `${next}: made again`).toBe(again);
      expect(root.textContent).toContain(says[next]);
    }
    // One that was on and is not read keeps its form, until it is read as off.
    const [was] = tilesOf(root);
    now = "not read";
    await minute();
    expect(tilesOf(root)[0]).toBe(was);
    now = "off";
    await minute();
    expect(tilesOf(root)[0]).not.toBe(was);
    expect(root.textContent).toContain(says.off);
  });

  for (const [what, gate] of [
    ["failed", raw({ error: "busy" }, 503)],
    ["not read as on", { on: false }],
  ] as const) {
    const ENDED = /^The day-trade screen could not be read.*: what was previewed is ended and was not sent\. Preview again\.$/;
    const two = async () => {
      let ok = true;
      let n = 0;
      const calls = base(["alpaca-paper"], {
        "/api/daytrade": () => (ok ? { on: true } : gate),
        "POST /api/alpaca/preview": (b: any) => ({ ref: `r${++n}`, words: `BUY 10 ${b.symbol}`, mode: "paper" }),
        "POST /api/alpaca/end": { ok: true },
      });
      keep(2, [HOLDS, { ...HOLDS, symbol: "LMNO" }]);
      const root = await open();
      return { calls, root, breaks: () => (ok = false), out: (i: number) => tilesOf(root)[i].querySelector(".dt-out")!.textContent };
    };

    it(`the screen's own switch, ${what} at a tap: the tile that held a Preview says it is ended and was not sent, the one tapped that nothing was previewed`, async () => {
      const { calls, root, breaks, out } = await two();
      button(root, "Tile 2 BUY").click();
      await settle();
      expect(sendOf(tilesOf(root)[1]).hidden).toBe(false);
      breaks();
      button(root, "Tile 1 BUY").click();
      await settle();
      expect(out(0)).toMatch(/^The day-trade screen could not be read.*: nothing previewed\.$/);
      expect(out(1)).toMatch(ENDED);
      expect(sendOf(tilesOf(root)[1]).hidden).toBe(true);
      expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
      expect(posts(calls, "/api/alpaca/preview").length).toBe(1);
    });

    it(`the screen's own switch, ${what} at the minute's read: the same, and a tile that held none says nothing`, async () => {
      const { calls, root, breaks, out } = await two();
      button(root, "Tile 2 BUY").click();
      await settle();
      breaks();
      await minute();
      expect(out(0)).toBe("");
      expect(out(1)).toMatch(ENDED);
      expect(bodies(calls, "/api/alpaca/end")).toEqual([{ ref: "r1" }]);
    });
  }
});

it("a picked chart source is the tile's default source, not a source its size was chosen on", async () => {
  keep(1, [{ symbol: "AAA", bucket: "alpaca-paper", chart: "5m", chartSource: "schwab" }]);
  base(["alpaca-paper"]);
  await open();
  expect(chartAsked.defaultSource).toBe("schwab");
  expect(chartAsked.state).toMatchObject({ range: "1D", size: "5m" });
  expect(chartAsked.state).not.toHaveProperty("source");
});

describe("the dials in a tile's size box", () => {
  const turn = (el: HTMLElement, key: string) => {
    el.focus();
    const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
    el.dispatchEvent(e);
    return handleGlobalHotkey(e);
  };

  it("move only the tile clicked in, and send nothing", async () => {
    const calls = base(["alpaca-paper"]);
    const c = structuredClone(DEFAULT_CONFIG);
    c.bindings["trade.sizeUp"] = "F17";
    c.steps.shares = 1;
    saveHotkeyConfig(c);
    const t = { bucket: "alpaca-paper", unit: "shares", type: "limit" };
    keep(2, [{ symbol: "ABC", size: "500", ...t }, { symbol: "XYZ", size: "100", ...t }]);
    const root = await open();
    const [a, b] = [...root.querySelectorAll("input.dt-size[name=qty]")] as HTMLInputElement[];
    expect([a.value, b.value]).toEqual(["500", "100"]);
    expect(turn(b, "ArrowUp")).toBe(true);
    expect(turn(b, "F17")).toBe(true);
    expect([a.value, b.value]).toEqual(["500", "201"]);
    await settle();
    expect(calls.some((x) => x.method === "POST" && /preview|send|arm|confirm/.test(x.path))).toBe(false);
  });

  it("leave a tile's limit and symbol boxes to their own keys", async () => {
    base(["alpaca-paper"]);
    keep(1, [{ symbol: "ABC", bucket: "alpaca-paper", unit: "shares", type: "limit", size: "10" }]);
    const root = await open();
    const px = root.querySelector('[aria-label="Tile 1 BUY limit"]') as HTMLInputElement;
    const was = px.value;
    expect(turn(px, "ArrowUp")).toBe(false);
    expect([px.value, (root.querySelector("input.dt-size[name=qty]") as HTMLInputElement).value]).toEqual([was, "10"]);
  });
});
