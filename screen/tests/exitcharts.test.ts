import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, fakeTimers, mount, reset, server } from "./schwabstub";
import { setActiveBroker } from "../src/activeBroker";
import { attachChartOrders } from "../src/chartOrders";
import { daytradePage, KEPT } from "../src/daytrade/page";
import { emptyTile } from "../src/daytrade/tile";
import { listAddon } from "../src/nav";
import { LEAVE } from "../src/orderreq";
import { saveQuasiRules, upsertQuasiRule } from "../src/quasistops";
import { setBusFactory } from "../src/windows";
import type { ExitBroker, ExitMode, SentRow } from "../src/exitapi";

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

let ends: (() => void)[] = [];
afterEach(() => {
  ends.splice(0).forEach((f) => f());
  window.dispatchEvent(new CustomEvent(LEAVE));
  document.body.replaceChildren();
  saveQuasiRules([]);
  listAddon("/daytrade", false);
  setActiveBroker("webull", { syncChart: false });
  reset();
});

const row = (mode: ExitMode, over: Partial<SentRow> = {}): SentRow => ({
  id: 7, mode, symbol: "SCHX", status: "on", version: 3, qty: "100", entry: "35.70", stop: { kind: "price", value: "35.00", price: "35.00" }, target: null,
  sale: "market", no_lower: null, floor: "31.50", watch: "yes", watch_words: "Watched by your server", checked_at: null, bid: "35.60", src: "Alpaca (all exchanges)", selling: null, words: "On.", since: "2026-12-23T14:00:00Z", ...over,
});
const at34 = (mode: ExitMode) => row(mode, { version: 4, stop: { kind: "price", value: "34.00", price: "34.00" } });

/** Two Day trade tiles and the main chart, all real, on one stock in one account. `second`: the broker of the second tile. */
async function open(broker: ExitBroker, mode: ExitMode, second = broker) {
  fakeTimers();
  server({ status: () => SAFE, quote: () => ({ symbol: "SCHX", last: 35.7, bid: 35.69, ask: 35.71, src: "made-up quote" }) });
  const mine = (b: ExitBroker) => (b === "webull" ? { account: "W1" } : {});
  // Two brokers number their rows alike.
  const books = { alpaca: { row: row(mode, mine("alpaca")), hold: false }, webull: { row: row(mode, mine("webull")), hold: false } };
  const book = books[broker];
  const waiting: (() => void)[] = [];
  const posts: string[] = [];
  let snap = Date.now() * 1000;
  const inner = globalThis.fetch;
  const json = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const bare = path.split("?")[0];
    if (init.method === "POST") posts.push(bare);
    if (bare === "/api/daytrade") return json({ on: true });
    if (bare.endsWith("/trading")) return json({ on: [broker, second].some((b) => bare.startsWith(`/api/${b}/`)) });
    const b = [broker, second].find((x) => bare.startsWith(`/api/${x}/`));
    if (!b) return inner(path, init);
    const book = books[b];
    if (bare === `/api/${b}/exits/move`) {
      book.row = { ...at34(mode), ...mine(b) };
      return json({ moved: true, exit: book.row });
    }
    const m = bare === `/api/${b}/ticket` ? "paper" : bare === `/api/${b}/live/ticket` ? "live" : null;
    if (!m) return inner(path, init);
    const now = new Date().toISOString();
    const at = { account_id: "W1", label: "CASH · ****1111", buying_power: 5000 };
    const who = b === "webull" ? { live: m === "live", accounts: [at], account: at } : { mode: m, account: { masked: "PA…12", key: m, buying_power: 5000 } };
    const view = { on: true, ...who, whole: true, snap_us: ++snap, read_at: now, positions: [], positions_fresh: true, orders: [], exits: m === mode ? [book.row] : [], ...(m === "live" ? { exits_live_on: true } : {}) };
    if (book.hold) await new Promise<void>((r) => waiting.push(r));
    return json(view);
  });
  setActiveBroker(broker, { syncChart: false });
  const { v, host } = mount(SAFE);
  await v.show("SCHX");
  const co = attachChartOrders({ chart: v, getSymbol: () => "SCHX", isBusy: () => false, bannerHost: document.createElement("div") });
  ends.push(() => (co.stop(), v.dispose()));
  const tile = (b: ExitBroker) => ({ ...emptyTile(), symbol: "SCHX", bucket: `${b}-${mode}`, unit: "shares", type: "limit" });
  localStorage.setItem(KEPT, JSON.stringify({ layout: 2, tiles: [tile(broker), tile(second)] }));
  const root = document.createElement("div");
  document.body.append(root);
  await daytradePage(root);
  await vi.advanceTimersByTimeAsync(200);
  const charts = [host, ...root.querySelectorAll<HTMLElement>(".dt-tile")];
  expect(charts.length).toBe(3);
  const line = (c: HTMLElement) => {
    const b = c === charts[2] ? second : broker;
    return c.querySelector<HTMLElement>(`.cv-mark[data-key="xl-${b === "alpaca" ? "" : `${b}-`}${mode}-7-stop"]`);
  };
  const stops = () => charts.map((c) => line(c)?.querySelector(".cv-mark-tag")?.textContent ?? null);
  const drag = async (c: HTMLElement) => {
    for (const [type, p] of [["pointerdown", 35], ["pointermove", 34], ["pointerup", 34]] as const) line(c)!.querySelector(".cv-mark-label")!.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, clientY: (40 - p) * 30 }));
    await vi.advanceTimersByTimeAsync(20);
  };
  const keys = (c: HTMLElement) => [...c.querySelectorAll<HTMLElement>(".cv-mark")].map((e) => e.dataset.key!);
  return { charts, stops, drag, keys, posts, book, waiting };
}

describe.each([["alpaca", "paper"], ["alpaca", "live"], ["webull", "paper"], ["webull", "live"]] as const)("several charts of one stock, %s %s", (broker, mode) => {
  it("each has the server's line, and the browser's own rule only where the server has none", async () => {
    const x = await open(broker, mode);
    expect(x.stops()).toEqual(["35.00", "35.00", "35.00"]);
    upsertQuasiRule({
      id: "r1", symbol: "SCHX", side: "LONG", qty: 100, entryPrice: 36, stopMode: "price", stopValue: 34, targetMode: "price", targetValue: 38,
      sessions: { regular: true, pre: true, post: true, overnight: true }, limitOffsetType: "cents", limitOffsetValue: 5, triggerSource: "last", state: "armed", createdAt: 1, updatedAt: 1,
    });
    await vi.advanceTimersByTimeAsync(20);
    for (const c of x.charts) expect(x.keys(c).filter((k) => k.startsWith("qs-"))).toEqual(["qs-tp-r1"]);
  });

  it.each([["the main chart", 0], ["a tile", 1], ["the other tile", 2]])("a move on %s is followed by all of them at once", async (_n, i) => {
    const x = await open(broker, mode);
    await x.drag(x.charts[i]);
    expect(x.posts).toEqual([`/api/${broker}/exits/move`]);
    expect(x.stops()).toEqual(["34.00", "34.00", "34.00"]);
  });

  it("a read already on its way when the move is made brings the old price: another is read right after it", async () => {
    const x = await open(broker, mode);
    x.book.hold = true;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(x.waiting.length).toBeGreaterThan(0);
    await x.drag(x.charts[1]);
    expect(x.stops()).toEqual(["35.00", "34.00", "35.00"]);
    x.book.hold = false;
    x.waiting.splice(0).forEach((go) => go());
    await vi.advanceTimersByTimeAsync(20);
    expect(x.stops()).toEqual(["34.00", "34.00", "34.00"]);
  });
});

describe("two brokers with a stop of the same number on one stock", () => {
  it.each([["alpaca", "webull"], ["webull", "alpaca"]] as const)("a move of %s's leaves %s's where it is", async (first, second) => {
    const x = await open(first, "paper", second);
    expect(x.stops()).toEqual(["35.00", "35.00", "35.00"]);
    await x.drag(x.charts[1]);
    expect(x.posts).toEqual([`/api/${first}/exits/move`]);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(x.stops()).toEqual(["34.00", "34.00", "35.00"]);
    await x.drag(x.charts[2]);
    expect(x.posts).toEqual([`/api/${first}/exits/move`, `/api/${second}/exits/move`]);
    expect(x.stops()).toEqual(["34.00", "34.00", "34.00"]);
  });
});
