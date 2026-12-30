import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../src/chart", async () => {
  const api = await import("../src/api");
  return {
    sharedRead: (url: string) => api.get(url),
    schwabStatus: async () => ({ signed_in: true, offers: [], ext: true, offers_src: "", safe: true, phase: "regular" }),
    webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
    chartView: () => ({ el: document.createElement("div"), menus: document.createElement("div"), show: async () => {}, dispose: () => {}, setMarks: () => {} }),
  };
});

const said = vi.hoisted(() => [] as [string, string][]);
vi.mock("../src/notices", async (real) => ({ ...(await real<object>()), say: (key: string, words: string) => void said.push([key, words]) }));

import { holdingsPage, linesOf, sumOf, loadHoldings, ageOf, KEPT_HOLDINGS, HELD_BUCKETS, money, pct } from "../src/daytrade/holdings";
import { loadKept, OFF_WORDS } from "../src/daytrade/page";
import { bucketOf, BUCKETS } from "../src/daytrade/buckets";
import { listAddon } from "../src/nav";
import { parseCommand } from "../src/command";
import { keptSize, HOLDINGS_SIZE, setBusFactory } from "../src/windows";
import shape from "./holdings-view.json";

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

type Call = { method: string; url: string };

/** The view's positions exactly as the program sends them (pinned by crates/web/tests/holdings_shape.rs). */
const SHAPED = { on: true, positions: shape.positions, positions_fresh: true, read_at: shape.read_at, orders: [], problem: null };
const ALPACA = { ...SHAPED, positions: [shape.positions[0]] };
const OLD_READ = "2026-12-11T15:00:00.000Z";
const WEBULL = { accounts: [{ account_id: "W1", account_type: "CASH" }], account: { account_id: "W1", label: "CASH" } };

/** A ticket view as the tickets send it: its mode, whole, and a newer snap_us each read, unless the stub says otherwise. */
let snap = 0;
function asTicket(path: string, a: any): any {
  if (!/\/ticket$/.test(path) || !a || typeof a !== "object" || a.error || !Array.isArray(a.orders)) return a;
  const live = path.includes("/live/");
  return { mode: live ? "live" : "paper", live, whole: true, snap_us: ++snap, ...a };
}

function server(answer: (path: string, q: URLSearchParams) => any) {
  const calls: Call[] = [];
  vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
    calls.push({ method: init.method ?? "GET", url });
    const [path, query] = url.split("?");
    const a = asTicket(path, answer(path, new URLSearchParams(query ?? "")));
    if (a === undefined) return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    return new Response(JSON.stringify(a), { status: a?.error ? (a.status ?? 400) : 200 });
  });
  return calls;
}

const switches = (on: string[]) => Object.fromEntries(BUCKETS.map((b) => [b.switchPath, { on: on.includes(b.id) }]));

function station(on: string[], views: Record<string, (q: URLSearchParams) => any>, gate: () => any = () => ({ on: true })) {
  const sw = switches(on);
  return server((path, q) => {
    if (path === "/api/daytrade") return gate();
    if (path in sw) return sw[path];
    if (path in views) return views[path](q);
    return undefined;
  });
}

const settle = async () => {
  for (let i = 0; i < 30; i++) await new Promise((r) => setTimeout(r, 0));
};

async function open(): Promise<HTMLElement> {
  const root = document.createElement("div");
  document.body.append(root);
  await holdingsPage(root);
  await settle();
  return root;
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "performance"] });
  localStorage.clear();
});

afterEach(() => {
  document.body.replaceChildren();
  vi.advanceTimersByTime(2000);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  listAddon("/holdings", false);
});

describe("the numbers", () => {
  it("the view's real shape: $ and % from average and last; a line without a price is left out", () => {
    const lines = linesOf(bucketOf("alpaca-paper")!, SHAPED);
    expect(lines.map((l) => [l.symbol, l.qty])).toEqual([
      ["ABC", 10],
      ["FRA", 0.5],
      ["NOP", 3],
      ["DUP", 3],
      ["DUP", 2],
    ]);
    expect(lines[0].pl).toBeCloseTo(5);
    expect(lines[0].plPct).toBeCloseTo(25);
    expect(lines[1].pl).toBeCloseTo(2);
    expect(lines[2].pl).toBeNull();
    const s = sumOf(lines);
    expect(s.pl).toBeCloseTo(12);
    expect(s.plPct).toBeCloseTo(10);
    expect(s.left).toBe(1);
    expect(money(-1234.5)).toBe("−$1,234.50");
    expect(pct(2)).toBe("+2.00%");
  });

  it("Last says where it comes from: Webull's own last price for the position, or the value over the shares", () => {
    const v = { positions: [{ symbol: "ABCD", qty: "5", avg_cost: 10, current_price: 11, src: "the positions read" }] };
    const said = (id: any) => linesOf(bucketOf(id)!, v)[0].lastSrc;
    for (const id of ["webull-paper", "webull-live"]) expect(said(id)).toBe("Webull's last price for the position, from the positions read");
    for (const id of ["alpaca-paper", "alpaca-live"]) expect(said(id)).toBe("market value ÷ shares, from the positions read");
  });

  it("a symbol on more than one line is flagged on each, never added together; a long and a short say so", () => {
    const lines = linesOf(bucketOf("alpaca-paper")!, SHAPED);
    expect(lines.filter((l) => l.flag === "listed on 2 lines")).toHaveLength(2);
    expect(lines[0].flag).toBeNull();
    const both = linesOf(bucketOf("webull-paper")!, {
      positions: [
        { symbol: "X", qty: "5", avg_cost: 10, current_price: 11, src: "s" },
        { symbol: "X", qty: "-5", avg_cost: 12, current_price: 11, src: "s" },
      ],
    });
    expect(both.map((l) => [l.qty, l.flag])).toEqual([
      [5, "long and short both held"],
      [-5, "long and short both held"],
    ]);
    expect(both[1].pl).toBeCloseTo(5);
    expect(sumOf(both).pl).toBeCloseTo(10);
  });

  it("Holdings shows Alpaca and Webull only", () => {
    expect(HELD_BUCKETS.map((b) => b.id)).toEqual(["alpaca-paper", "alpaca-live", "webull-paper", "webull-live"]);
  });

  it("age is this window's own count from when a read reached it", () => {
    expect(ageOf(null, 5_000)).toBeNull();
    expect(ageOf(1_000, 31_000)).toBe(30_000);
  });
});

describe("the window", () => {
  it("off: it says so; the PAGES listing and the command follow the switch", async () => {
    station([], {}, () => undefined);
    const root = document.createElement("div");
    await holdingsPage(root);
    expect(root.textContent).toContain(OFF_WORDS);
    expect(parseCommand("holdings").kind).toBe("claude");
    listAddon("/holdings", true);
    expect(parseCommand("holdings")).toEqual({ kind: "page", path: "/holdings" });
    expect(parseCommand("win holdings")).toMatchObject({ path: "/holdings" });
  });

  it("lists each open Alpaca and Webull account, LIVE in red, totals; never asks Schwab and sends nothing", async () => {
    const calls = station(["alpaca-paper", "webull-live", "schwab-live"], {
      "/api/alpaca/ticket": () => ALPACA,
      "/api/webull/live/ticket": () => ({ ...WEBULL, ...ALPACA, positions: [{ ...shape.positions[1], src: "Webull's live positions" }] }),
    });
    const root = await open();
    const accts = [...root.querySelectorAll(".hd-acct")];
    expect(accts).toHaveLength(2);
    expect(accts[0].textContent).toContain("Alpaca paper");
    expect(accts[0].classList.contains("hd-live")).toBe(false);
    expect(accts[1].classList.contains("hd-live")).toBe(true);
    expect(accts[1].querySelector(".hd-name.real")!.textContent).toContain("Webull LIVE CASH");
    expect(accts[0].textContent).toContain("+$5.00");
    expect(accts[1].textContent).toContain("+$2.00");
    expect(root.textContent).not.toContain("Schwab");
    expect(root.querySelector(".hd-total")!.textContent).toContain("+$7.00");
    const src = accts[0].querySelector("[data-src]") as HTMLElement;
    expect(src.dataset.src).toBe("Alpaca's paper positions less its working sells");

    const sel = root.querySelector(".hd-tile") as HTMLSelectElement;
    sel.value = "1";
    sel.dispatchEvent(new Event("change"));
    (accts[1].querySelector(".hd-sym") as HTMLButtonElement).click();
    expect(loadKept().tiles[1].symbol).toBe("FRA");
    expect(loadHoldings().tile).toBe(1);

    vi.advanceTimersByTime(60_000);
    await settle();
    expect(calls.filter((c) => c.method !== "GET")).toEqual([]);
    expect(calls.some((c) => c.url.includes("symbol="))).toBe(false);
    expect(calls.some((c) => c.url.startsWith("/api/schwab"))).toBe(false);
  });

  it("the view's real shape on screen: each line, the flag on a symbol listed twice, and what the totals leave out", async () => {
    station(["alpaca-paper"], { "/api/alpaca/ticket": () => SHAPED });
    const root = await open();
    const acct = root.querySelector(".hd-acct")!;
    expect(acct.querySelectorAll("tbody tr")).toHaveLength(5);
    expect([...acct.querySelectorAll("tbody tr")].filter((r) => r.textContent!.includes("listed on 2 lines"))).toHaveLength(2);
    expect(acct.textContent).toContain("0.5");
    expect(acct.querySelector("tfoot")!.textContent).toContain("(1 without a price left out)");
    expect(acct.querySelector("tfoot")!.textContent).toContain("+$12.00");
    const total = root.querySelector(".hd-total")!.textContent!;
    expect(total).toContain("+$12.00");
    expect(total).toContain("+10.00%");
    expect(total).toContain("1 account, 4 lines, 1 without a price, left out");
  });

  it("an account switched off is kept so and no longer read; shown again, its old numbers are stale at once", async () => {
    let k = 0;
    const calls = station(["alpaca-paper", "webull-paper"], {
      "/api/alpaca/ticket": () => ({ ...ALPACA, read_at: `2026-12-11T15:00:${String(k++ % 60).padStart(2, "0")}.000Z` }),
      "/api/webull/ticket": () => ({ ...WEBULL, ...ALPACA }),
    });
    const root = await open();
    const alp = root.querySelector(".hd-acct") as HTMLElement;
    expect(alp.querySelector(".hd-stale")).toBeNull();
    const box = [...root.querySelectorAll(".hd-shows input")][0] as HTMLInputElement;
    box.checked = false;
    box.dispatchEvent(new Event("change"));
    expect(JSON.parse(localStorage.getItem(KEPT_HOLDINGS)!).hidden).toEqual(["alpaca-paper:"]);
    expect(alp.hidden).toBe(true);
    const before = calls.filter((c) => c.url === "/api/alpaca/ticket").length;
    vi.advanceTimersByTime(40_000);
    await settle();
    expect(calls.filter((c) => c.url === "/api/alpaca/ticket").length).toBe(before);
    expect(calls.filter((c) => c.url === "/api/webull/ticket?account_id=W1").length).toBeGreaterThan(1);
    box.checked = true;
    box.dispatchEvent(new Event("change"));
    expect(alp.hidden).toBe(false);
    expect(alp.querySelector(".hd-head .hd-stale")!.textContent).toMatch(/^stale, as of /);
    expect(root.querySelector(".hd-total")!.textContent).toContain("2 stale");
    await settle();
    expect(alp.querySelector(".hd-stale")).toBeNull();
  });

  it("stale is counted by this window's own timer from a read's arrival, whatever this browser's clock says", async () => {
    let at = "2001-01-01T00:00:00.000Z";
    station(["alpaca-paper"], { "/api/alpaca/ticket": () => ({ ...ALPACA, read_at: at }) });
    const root = await open();
    const acct = root.querySelector(".hd-acct")!;
    expect(acct.querySelector(".hd-stale")).toBeNull();
    vi.advanceTimersByTime(30_000);
    await settle();
    expect(acct.querySelector(".hd-stale")).toBeNull();
    vi.advanceTimersByTime(2_000);
    await settle();
    expect(acct.querySelector(".hd-head .hd-stale")!.textContent).toMatch(/^stale, as of /);
    expect(root.querySelector(".hd-total")!.textContent).toContain("stale");
    at = "2099-01-01T00:00:00.000Z";
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(acct.querySelector(".hd-stale")).toBeNull();
  });

  it("a view that says its positions are not current is stale at once", async () => {
    station(["alpaca-paper"], { "/api/alpaca/ticket": () => ({ ...ALPACA, positions_fresh: false, read_at: OLD_READ }) });
    const root = await open();
    expect(root.querySelector(".hd-acct .hd-stale")!.textContent).toMatch(/^stale, as of \d\d:00:00$/);
    expect(root.querySelector(".hd-total")!.textContent).toContain("stale");
  });

  it("a failed read names the account and why; old numbers are marked stale with their time", async () => {
    let fail = false;
    station(["alpaca-paper", "webull-paper"], {
      "/api/alpaca/ticket": () => (fail ? { error: "Alpaca did not answer", status: 502 } : ALPACA),
      "/api/webull/ticket": () => ({ ...WEBULL, ...ALPACA, positions_fresh: false, read_at: OLD_READ }),
    });
    const root = await open();
    const [alp, wb] = [...root.querySelectorAll(".hd-acct")];
    expect(wb.textContent).toContain("Webull paper CASH");
    expect(wb.querySelector(".hd-stale")!.textContent).toMatch(/^stale, as of \d\d:00:00$/);
    expect(alp.querySelector(".hd-stale")).toBeNull();
    fail = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(alp.textContent).toContain("Alpaca paper could not be read: Alpaca did not answer");
    expect(alp.querySelector(".hd-stale")).not.toBeNull();
    expect(alp.textContent).toContain("+$5.00");
  });

  it("a failed read of an account that held nothing is a mark, and its reason goes to the notices", async () => {
    let fail = false;
    station(["alpaca-paper"], { "/api/alpaca/ticket": () => (fail ? { error: "Alpaca did not answer", status: 502 } : { ...ALPACA, positions: [] }) });
    const root = await open();
    const alp = root.querySelector(".hd-acct")!;
    expect(alp.textContent).toContain("Nothing held.");
    said.length = 0;
    fail = true;
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(alp.querySelector(".hd-head .hd-stale")).not.toBeNull();
    expect(alp.textContent).not.toContain("could not be read");
    expect(said).toContainEqual(["holdings.not-read", "Alpaca paper could not be read: Alpaca did not answer"]);
  });

  it("positions not read are said so, not as nothing held, and left out of the total", async () => {
    const webull = { ...WEBULL, positions: [], positions_fresh: false, read_at: null, orders: [] };
    station(["alpaca-paper", "webull-paper"], { "/api/alpaca/ticket": () => ALPACA, "/api/webull/ticket": () => webull });
    const root = await open();
    const wb = root.querySelectorAll(".hd-acct")[1];
    expect(wb.textContent).toContain("not read yet");
    expect(wb.textContent).not.toContain("Nothing held.");
    const total = root.querySelector(".hd-total")!.textContent!;
    expect(total).toContain("1 account, 1 line, 1 not read, left out");
    expect(total).not.toContain("stale");
  });

  it("a symbol a tile cannot take is said and not sent; nor is an empty one", async () => {
    let sym = "BRK/B";
    station(["alpaca-paper"], { "/api/alpaca/ticket": () => ({ ...ALPACA, positions: [{ ...shape.positions[0], symbol: sym }] }) });
    let root = await open();
    (root.querySelector(".hd-sym") as HTMLButtonElement).click();
    expect(root.textContent).toContain("BRK/B cannot go to a tile.");
    expect(loadKept().tiles[0].symbol).toBe("");
    document.body.replaceChildren();
    vi.advanceTimersByTime(2000);
    // A position with no symbol makes the whole view unreadable: nothing to click.
    sym = "";
    root = await open();
    expect(root.querySelector(".hd-sym")).toBeNull();
    expect(root.textContent).toContain("could not be read: the positions in the answer were not whole");
    expect(loadKept().tiles[0].symbol).toBe("");
  });

  it("the switch turned off ends the window and every read", async () => {
    let on = true;
    const calls = station(["alpaca-paper"], { "/api/alpaca/ticket": () => ALPACA }, () => (on ? { on: true } : undefined));
    const root = await open();
    on = false;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(root.textContent).toContain(OFF_WORDS);
    const n = calls.length;
    vi.advanceTimersByTime(120_000);
    await settle();
    expect(calls.length).toBe(n);
  });

  it("the window's size is kept, within bounds", () => {
    expect(keptSize()).toEqual([620, 640]);
    localStorage.setItem(HOLDINGS_SIZE, JSON.stringify({ w: 700, h: 500 }));
    expect(keptSize()).toEqual([700, 500]);
    localStorage.setItem(HOLDINGS_SIZE, JSON.stringify({ w: 1e9, h: 500 }));
    expect(keptSize()).toEqual([620, 640]);
  });

  it("a switch that cannot be read keeps its account and is named in the notices", async () => {
    let failing = false;
    const sw = switches(["alpaca-paper"]);
    server((path) => {
      if (path === "/api/daytrade") return { on: true };
      if (path === "/api/alpaca/trading" && failing) return { error: "the program did not answer", status: 502 };
      if (path in sw) return sw[path];
      if (path === "/api/alpaca/ticket") return ALPACA;
      return undefined;
    });
    const root = await open();
    expect(root.querySelectorAll(".hd-acct")).toHaveLength(1);
    failing = true;
    vi.advanceTimersByTime(60_000);
    await settle();
    expect(root.querySelectorAll(".hd-acct")).toHaveLength(1);
    expect(said).toContainEqual(["holdings.switch", "Switch not read, shown as before: Alpaca paper (the program did not answer)"]);
    expect(root.textContent).not.toContain("Switch not read");
  });
});
