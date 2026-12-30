import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { fillFor } from "./fill";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
vi.mock("../src/phone/welcome", () => ({ welcome: () => {} }));
vi.mock("../src/phone/scan", () => ({ scanView: () => () => {} }));

import { post, postsOnTheirWay } from "../src/api";
import { orderNotices } from "../src/orderreq";
import { setBusFactory } from "../src/windows";

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

const LIVE = "/api/webull/live";
const WAITS = "Not loaded: an order is on its way. Wait for its answer.";
/** Something posted that no ticket calls its own order. */
const UNSURE = "Not loaded: something you sent is not answered yet, and it may be an order. Wait for its answer.";
const UPDATED = "JZ Terminal was updated";
let build = "aaaa";
/** What /phone answers with: a page of the program, or what stands in front of it while it starts again. */
let front: "up" | "502" | "no stamp" = "up";
let hidden = false;
let ideas: any[] = [];
const loads: string[] = [];
const calls: string[] = [];
/** POSTs held back, by path, with what gives each its answer. */
const holdBack = new Set<string>();
const held: { path: string; body: any; answer: (b: unknown, status?: number) => void; fail: () => void }[] = [];

const answers: Record<string, (b: any) => any> = {
  "GET /api/session": () => ({ logged_in: true, mode: "paper" }),
  "GET /api/daytrade": () => ({ on: true }),
  "GET /api/schwab/quote": () => ({ last: 12.4, bid: 12.3, ask: 12.5, net_pct: 5, high: 13, low: 12, src: "Schwab's quotes" }),
  "GET /api/setup/ticket-guards": () => ({ stop_required: false, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.20" }),
  [`GET ${LIVE}/trading`]: () => ({ on: true }),
  [`GET ${LIVE}/ticket`]: () => ({ on: true, live: true, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL", buying_power: 100000 }, positions: [], positions_fresh: true, orders: [] }),
  "GET /api/ideas": () => ({ ideas }),
  "GET /api/kalshi": () => ({ set: true, site: "demo", balance: "$1,000.00", positions: [], orders: [], limits: { per_order_cents: 1000, total_cents: 5000, daily_loss_cents: 2000 }, mine: [], stops: [], read_at: "2026-11-29T14:00:00Z" }),
  [`POST ${LIVE}/preview`]: (b) => ({ ref: "W1", words: `${b.side} ${b.qty} LMNO`, live: true, account_id: "WL" }),
  "POST /api/kalshi/sell-everything": () => ({ ok: true, plan: ["SELL 5 YES of ABCD"], site: "demo", account: "D1", hold: [] }),
  "POST /api/kalshi/cancel-all": () => ({ ok: true, plan: ["cancel ABCD BUY NO 2 @ 40¢"], site: "demo", account: "D1", hold: [] }),
};

const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
};
const app = () => document.getElementById("app")!;
const page = () => document.getElementById("page")!;
const button = (words: string, within: ParentNode = app()) => [...within.querySelectorAll("button")].find((b) => b.textContent!.trim().startsWith(words)) as HTMLButtonElement;
const bar = () => app().querySelector<HTMLElement>(".ph-bar")!;
const barSays = () => (bar().hidden ? "" : bar().querySelector("span")!.textContent);
const close = () => (bar().querySelector('[aria-label="Close"]') as HTMLButtonElement).click();
async function see(on: boolean) {
  hidden = !on;
  document.dispatchEvent(new Event("visibilitychange"));
  await settle();
}
async function goTo(path: string) {
  history.pushState(null, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await settle();
}
/** The update's line is up, with its Reload. */
async function updated(to: string) {
  build = to;
  await see(true);
  expect(barSays()).toBe(UPDATED);
}

beforeAll(async () => {
  sessionStorage.clear();
  localStorage.clear();
  localStorage.setItem("phone.tile", JSON.stringify({ symbol: "LMNO", bucket: "webull-live", account: "", unit: "dollars", type: "limit", session: "regular", size: "500", sizeAt: "webull-live|WL", chart: "15m" }));
  document.head.innerHTML = '<meta name="station-build" content="aaaa" />';
  document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
  const real = window.location;
  vi.stubGlobal("location", new Proxy({} as any, { get: (_, k) => (k === "assign" ? (u: string) => void loads.push(u) : k === "reload" ? () => void loads.push("reload") : (real as any)[k]) }));
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push(`${method} ${path}`);
    const say = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path === "/phone") {
      if (front === "502") return new Response("<html><body>Bad gateway</body></html>", { status: 502 });
      return new Response(`<!doctype html><html><head>${front === "up" ? `<meta name="station-build" content="${build}" />` : ""}</head><body></body></html>`, { status: 200 });
    }
    if (method === "POST" && holdBack.has(path)) return new Promise<Response>((yes, no) => held.push({ path, body, answer: (b, status) => yes(say(b, status)), fail: () => no(new TypeError("Load failed")) }));
    const f = answers[`${method} ${path.split("?")[0]}`];
    if (!f) return path.endsWith("/trading") ? say({ on: false }) : say({ error: "no such endpoint" }, 404);
    return say(fillFor(method, path, f(body), body));
  });
  history.replaceState(null, "", "/phone/more");
  await import("../src/main");
  await settle();
});
afterAll(async () => {
  document.body.innerHTML = "";
  await settle();
  delete (document as any).hidden;
  vi.unstubAllGlobals();
});
beforeEach(() => {
  loads.length = calls.length = held.length = 0;
  holdBack.clear();
  front = "up";
  ideas = [];
});

describe("Open chart on an idea, in the phone layout", () => {
  const shown = () => [app().querySelector('.ph-chips [aria-pressed="true"]')?.textContent, app().querySelector(".dt-sheet-name")?.textContent?.split(" ")[0]];

  it("opens the Trade tab on that idea's symbol, not the last one's", async () => {
    await goTo("/phone");
    expect(shown()).toEqual(["LMNO", "LMNO"]);
    ideas = [{ id: 1, symbol: "ABCD", kind: "scan", source: "scan", title: "ABCD moved", status: "new", created_at: "2026-11-29T14:00:00Z" }];
    await goTo("/ideas");
    button("Open chart", page()).click();
    await settle();
    expect(location.pathname + location.search).toBe("/phone");
    expect(shown()).toEqual(["ABCD", "ABCD"]);
  });

  it("says so when the Trade tab cannot open it: what is shown is the last symbol", async () => {
    ideas = [{ id: 2, symbol: "WXYZ/USD", kind: "scan", source: "scan", title: "WXYZ/USD moved", status: "new", created_at: "2026-11-29T14:00:00Z" }];
    await goTo("/ideas");
    button("Open chart", page()).click();
    await settle();
    expect(shown()).toEqual(["ABCD", "ABCD"]);
    expect(barSays()).toBe("This is not WXYZ/USD: the Trade tab cannot open it.");
    close();
    await goTo("/phone/more");
    expect(barSays()).toBe("");
  });
});

describe("a sale or a cancel on its way", () => {
  const waits = async (what: "Reload" | "Full layout") => {
    if (what === "Reload") button("Reload", bar()).click();
    else button("Full layout").click();
    await settle();
    expect(loads).toEqual([]);
  };

  it("Kalshi's Sell everything: Reload waits, and the refusal is read before the page may go", async () => {
    await goTo("/kalshi");
    await updated("bbbb");
    (page().querySelector('[aria-label="Slippage ¢ for Sell everything"]') as HTMLInputElement).value = "2";
    button("Sell everything", page()).click();
    await settle();
    holdBack.add("/api/kalshi/sell-everything");
    button("Confirm", page()).click();
    await settle();
    expect(held.map((x) => x.body)).toEqual([{ slippage_cents: 2, site: "demo", account: "D1", hold: [], confirm: true }]);
    await waits("Reload");
    expect(barSays()).toBe(UNSURE);
    close();
    held[0].answer({ refused: "Kalshi refused: no bids" });
    await settle();
    expect(page().textContent).toContain("Kalshi refused: no bids");
    button("Reload", bar()).click();
    await settle();
    expect(loads).toEqual(["reload"]);
  });

  it("the Confirm of an idea: Full layout waits too, from another page", async () => {
    ideas = [{ id: 7, symbol: "ABCD", kind: "instruction", source: "claude", title: "Sell ABCD", status: "new", created_at: "2026-11-29T14:00:00Z" }];
    await goTo("/ideas");
    holdBack.add("/api/ideas/7/confirm");
    button("Confirm", page()).click();
    await settle();
    await goTo("/phone/more");
    await waits("Full layout");
    expect(page().textContent).toContain(UNSURE);
    held[0].answer({ ok: true });
    await settle();
    button("Full layout").click();
    await settle();
    expect(loads).toEqual(["/"]);
    window.dispatchEvent(Object.assign(new Event("pageshow"), { persisted: true }));
    await settle();
  });

  it.each(["/api/schwab/ticket/cancel/confirm", "/api/kalshi/cancel-all", "/api/kalshi/move", "/api/webull/live/cancel", "/api/ticket/cancel", "/api/a-path-added-later"])("%s is waited for until it answers or fails", async (path) => {
    await goTo("/phone/more");
    holdBack.add(path);
    for (const end of ["answer", "fail"] as const) {
      held.length = 0;
      const sent = post(path, { x: 1 });
      expect(postsOnTheirWay()).toBe(1);
      await waits("Full layout");
      expect(page().textContent).toContain(UNSURE);
      if (end === "answer") held[0].answer({ ok: true });
      else held[0].fail();
      expect((await sent).status).toBe(end === "answer" ? 200 : 0);
      expect(postsOnTheirWay()).toBe(0);
    }
  });

  it("a page that says Sending… has an order on its way; Setup's Test alone only may be one", async () => {
    await goTo("/kalshi");
    page().append(Object.assign(document.createElement("p"), { textContent: "Sending…" }));
    holdBack.add("/api/setup/test");
    const sent = post("/api/setup/test", {});
    await updated("cccc");
    await waits("Reload");
    expect(barSays()).toBe(WAITS);
    close();
    page().lastElementChild!.remove();
    await waits("Reload");
    expect(barSays()).toBe(UNSURE);
    close();
    held[0].answer({ ok: true });
    await sent;
  });

  it.each(["/api/logout", "/api/qt/compute", "/api/claude/send", "/api/chart-settings", "/api/drawings/3"])("%s moves no money: nothing waits for it", async (path) => {
    await goTo("/phone/more");
    holdBack.add(path);
    const sent = post(path, {});
    expect(postsOnTheirWay()).toBe(0);
    button("Reload", page()).click();
    await settle();
    expect(loads).toEqual(["reload"]);
    held[0].answer({ ok: true });
    await sent;
  });
});

describe("Kalshi's answer to a Confirm, its page left before it came", () => {
  const notes = () => [...(orderNotices()?.querySelectorAll(".order-notice") ?? [])].map((n) => [...n.querySelectorAll("p")].map((p) => p.textContent));
  const lines = (x: Element | null) => x?.textContent ?? "";
  const confirmed = async (what: "Sell everything" | "Cancel all") => {
    await goTo("/kalshi");
    (page().querySelector('[aria-label="Slippage ¢ for Sell everything"]') as HTMLInputElement).value = "2";
    button(what, page()).click();
    await settle();
    holdBack.add(`/api/kalshi/${what === "Cancel all" ? "cancel-all" : "sell-everything"}`);
    button("Confirm", page()).click();
    await settle();
    expect(held).toHaveLength(1);
  };
  const dismiss = () => {
    for (const x of document.querySelectorAll<HTMLButtonElement>('.order-notice [aria-label="Dismiss"]')) x.click();
  };

  it.each([
    ["what sold and what did not", (x: any) => x.answer({ sent: [{ ok: true, unfilled: 0, words: "SELL 5 YES of ABCD: 5 filled" }, { ok: true, unfilled: 3, words: "SELL 3 NO of LMNO: nothing filled" }], not_seen: ["ABCD still listed"] }), ["Not done (still held or listed): SELL 3 NO of LMNO: nothing filled", "Done: SELL 5 YES of ABCD: 5 filled", "Kalshi's reads do not show this yet (not seen yet; Refresh in a moment): ABCD still listed"]],
    ["a refusal", (x: any) => x.answer({ refused: "Kalshi refused: no bids" }), ["Kalshi refused: no bids"]],
    ["an error", (x: any) => x.answer({ error: "Kalshi is still busy with Cancel all" }, 503), ["Kalshi is still busy with Cancel all"]],
  ] as [string, (x: any) => void, string[]][])("Sell everything: %s is said once, in a note at the top", async (_, answer, words) => {
    await confirmed("Sell everything");
    await goTo("/phone/more");
    expect(notes()).toEqual([["Kalshi DEMO · Sell everything:", "On its way, no answer yet. The answer is shown when it comes."]]);
    answer(held[0]);
    await settle();
    expect(notes()).toEqual([["Kalshi DEMO · Sell everything:", ...words]]);
    expect(lines(page())).not.toContain(words[0]);
    // Asked once, as confirmed, and never again.
    expect(calls.filter((c) => c === "POST /api/kalshi/sell-everything")).toHaveLength(2);
    expect(held.map((x) => x.body)).toEqual([{ slippage_cents: 2, site: "demo", account: "D1", hold: [], confirm: true }]);
    dismiss();
    await goTo("/kalshi");
    expect(lines(page())).not.toContain(words[0]);
    expect(notes()).toEqual([]);
  });

  it("a lost answer to Cancel all is said there too", async () => {
    await confirmed("Cancel all");
    await goTo("/phone/scan");
    held[0].fail();
    await settle();
    expect(notes()).toHaveLength(1);
    expect(notes()[0][0]).toBe("Kalshi DEMO · Cancel all:");
    expect(notes()[0][1]).toBeTruthy();
    dismiss();
  });

  it("still on its page, the answer is said there and in no note", async () => {
    await confirmed("Cancel all");
    held[0].answer({ sent: [{ ok: true, unfilled: 0, words: "cancel ABCD: cancelled" }] });
    await settle();
    expect(lines(page())).toContain("Done: cancel ABCD: cancelled");
    expect(notes()).toEqual([]);
  });
});

describe("a Preview held and not sent", () => {
  it("ends with its page, and that is no order on its way: Reload does not wait for it", async () => {
    await goTo("/phone");
    app().querySelector<HTMLButtonElement>(".ph-buy")!.click();
    app().querySelector<HTMLButtonElement>(".dt-sheet .dt-buy")!.click();
    await settle();
    expect(app().querySelector<HTMLButtonElement>(".dt-send")!.hidden).toBe(false);
    holdBack.add(`${LIVE}/end`);
    await goTo("/phone/more");
    expect(held.map((x) => x.path)).toEqual([`${LIVE}/end`]);
    expect(postsOnTheirWay()).toBe(0);
    // Its note, if it left one, is read and closed first.
    for (const x of document.querySelectorAll<HTMLButtonElement>('.order-notice [aria-label="Dismiss"]')) x.click();
    button("Reload", page()).click();
    await settle();
    expect(loads).toEqual(["reload"]);
    held[0].answer({ ok: true });
    await settle();
  });
});

describe("a program that is starting again", () => {
  it.each(["502", "no stamp"] as const)("answers with %s: it is asked again, and a line already up stays", async (how) => {
    await goTo("/phone/more");
    build = "aaaa";
    await see(true);
    expect(barSays()).toBe("");
    front = how;
    build = `new-${how}`;
    await see(true);
    expect(barSays()).toBe("");
    front = "up";
    window.dispatchEvent(new Event("online"));
    await settle();
    expect(barSays()).toBe(UPDATED);
    front = how;
    await see(true);
    expect(barSays()).toBe(UPDATED);
    // The next page opened asks too, and once it is known nothing more is asked.
    front = "up";
    build = "aaaa";
    await goTo("/phone/scan");
    expect(barSays()).toBe("");
    calls.length = 0;
    await goTo("/phone/more");
    expect(calls).not.toContain("GET /phone");
  });
});

describe("the line over the page", () => {
  it("lies on the chart's top edge on the Trade tab, under the symbols, Tools, Shrink and the bar sizes, which are tapped", async () => {
    // jsdom draws nothing: this reads which rule places the line, and by what, on a phone held upright.
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/phone/phone.css`, "utf8").replace(/\/\*[\s\S]*?\*\//g, "").replace(/^@media .*$/gm, "");
    const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ on: m[1].trim(), says: m[2] }));
    const last = (what: RegExp) => rules.filter((r) => what.test(r.says) && bar().matches(r.on)).at(-1)?.says.match(what)?.[1];
    const top = () => last(/(?:^|[\s;])top: ([^;]+);/);
    const rows = () => last(/--rows: (\d+)px/);
    const placedBy = () => rules.filter((r) => r.says.includes("anchor-name: --ph-chart")).flatMap((r) => [...document.querySelectorAll(r.on)]);
    await goTo("/phone");
    expect(top()).toMatch(/^calc\(3px \+ anchor\(--ph-chart top, /);
    expect(placedBy()).toEqual([app().querySelector(".dt-chart")]);
    // Without the chart's place: the rows over them, one fewer when the chart is big, and more with a line to read there.
    const plain = Number(rows());
    expect(last(/--says: (\d+)px/)).toBeUndefined();
    button("Expand").click();
    const big = Number(rows());
    button("Shrink").click();
    expect([plain > big, big > 48]).toEqual([true, true]);
    app().querySelector<HTMLElement>(".ph-says")!.hidden = false;
    expect(Number(last(/--says: (\d+)px/))).toBeGreaterThan(48);
    // Not read yet, the tab has no chart: the line is under Try again and Setup.
    answers["GET /api/daytrade"] = () => ({ nothing: "read" });
    await goTo("/phone/more");
    await goTo("/phone");
    expect(button("Try again")).toBeTruthy();
    expect(placedBy()).toEqual([]);
    expect(Number(last(/--rows: min\((\d+)px/))).toBeGreaterThan(plain);
    await goTo("/phone/more");
    expect(top()).toBe("calc(3px + env(safe-area-inset-top))");
    expect(placedBy()).toEqual([]);
  });
});
