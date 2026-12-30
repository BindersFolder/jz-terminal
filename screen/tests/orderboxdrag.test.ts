import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, days, fakeTimers, reset } from "./schwabstub";
import { chartPanel } from "../src/pages/workspace";
import { pickIn } from "./chartpick";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

afterEach(reset);

const CUT = "The chart was redrawn during the drag: the line is back where it was; nothing was filled in.";

const REF = "me-20261202-GLDM-SELL";
const DESK = { books: [{ strategy: "me", mode: "paper", positions: [], working: [{ id: 41, order_ref: REF, side: "SELL", symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4, status: "working", src: "table orders, row id=41" }] }] };

function server(status: () => unknown = () => SAFE) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
    if (path.startsWith("/api/schwab/chart")) return ok(status());
    if (path.startsWith("/api/market/bars")) return ok({ bars: days(22).map((b) => ({ ...b, open: 31, high: 34, low: 30, close: 32 })), src: "made-up" });
    if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
    if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
    if (path === "/api/workspace") return ok(DESK);
    return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
  });
  return calls;
}

let faked = false;
const settle = async () => {
  if (faked) return void (await vi.advanceTimersByTimeAsync(50));
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
afterEach(() => (faked = false));

async function open(status?: () => unknown) {
  if (status) {
    fakeTimers();
    faked = true;
  }
  const calls = server(status);
  const panel = await chartPanel({ symbol: "GLDM", state: {}, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
  document.body.append(panel.el);
  await panel.show("GLDM");
  await settle();
  expect(panel.state().source).toBe("schwab");
  (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
  await settle();
  ([...document.querySelectorAll(".order-at a")].find((a) => a.textContent?.startsWith("Interactive Brokers")) as HTMLAnchorElement).click();
  await settle();
  expect((panel.el.querySelector("aside.obox") as HTMLElement).hidden).toBe(false);
  const tag = (key: string) => panel.el.querySelector(`.cv-mark[data-key="${key}"] .cv-mark-tag`) as HTMLElement;
  const at = (price: number) => ({ bubbles: true, clientY: (40 - price) * 30 });
  const toIbkr = async () => {
    pickIn(panel.el, "source", "IBKR");
    await settle();
    expect(panel.state().source).toBe("ibkr");
  };
  const cut = () => [...panel.el.querySelectorAll(".ob-cut")].map((e) => e.textContent);
  return { calls, panel, tag, at, toIbkr, cut };
}

describe("a drag cut short by a source switch", () => {
  it("the order line: the limit price goes back, one line says so, later moves do nothing, nothing is sent", async () => {
    const t = await open();
    const limit = t.panel.el.querySelector('input[name="limit_price"]') as HTMLInputElement;
    limit.value = "31.80";
    limit.dispatchEvent(new Event("input", { bubbles: true }));
    const tag = t.tag("order");
    tag.dispatchEvent(new MouseEvent("pointerdown", t.at(31.8)));
    tag.dispatchEvent(new MouseEvent("pointermove", t.at(33)));
    expect(limit.value).toBe("33.00");
    await t.toIbkr();
    expect(limit.value).toBe("31.80");
    expect(t.panel.el.querySelector('.cv-mark[data-key="order"] .cv-mark-label')?.textContent).toContain("LIMIT 31.80");
    expect(t.cut()).toEqual([CUT]);
    tag.dispatchEvent(new MouseEvent("pointermove", t.at(32.5)));
    t.tag("order").dispatchEvent(new MouseEvent("pointermove", t.at(32.5)));
    tag.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    t.tag("order").dispatchEvent(new MouseEvent("pointermove", t.at(32.2)));
    expect(limit.value).toBe("31.80");
    expect(t.calls.filter((c) => !c.startsWith("GET"))).toEqual([]);
    t.panel.stop();
  });

  it("a working line: the Change form the drag opened is closed again; nothing is sent", async () => {
    const t = await open();
    const tag = t.tag("working-41");
    tag.dispatchEvent(new MouseEvent("pointerdown", t.at(33.4)));
    tag.dispatchEvent(new MouseEvent("pointermove", t.at(33.1)));
    expect((t.panel.el.querySelector('input[name="new_price"]') as HTMLInputElement).value).toBe("33.10");
    await t.toIbkr();
    expect(t.panel.el.querySelector('input[name="new_price"]')).toBeNull();
    expect(t.cut().length).toBe(1);
    expect(t.calls.filter((c) => !c.startsWith("GET"))).toEqual([]);
    t.panel.stop();
  });

  it("a working line that goes away under the pointer: that is said, not a redraw", async () => {
    const t = await open();
    const [book] = DESK.books;
    const working = book.working;
    const tag = t.tag("working-41");
    tag.dispatchEvent(new MouseEvent("pointerdown", t.at(33.4)));
    tag.dispatchEvent(new MouseEvent("pointermove", t.at(33.1)));
    try {
      book.working = [];
      document.dispatchEvent(new Event("visibilitychange"));
      await settle();
    } finally {
      book.working = working;
    }
    expect(t.tag("working-41")).toBeNull();
    expect(t.panel.el.querySelector('input[name="new_price"]')).toBeNull();
    expect(t.cut()).toEqual(["The line left the chart during the drag: nothing was filled in."]);
    t.panel.stop();
  });

  it("a drag that ends before a switch is kept and nothing is said", async () => {
    const t = await open();
    const limit = t.panel.el.querySelector('input[name="limit_price"]') as HTMLInputElement;
    limit.value = "31.80";
    limit.dispatchEvent(new Event("input", { bubbles: true }));
    const tag = t.tag("order");
    tag.dispatchEvent(new MouseEvent("pointerdown", t.at(31.8)));
    tag.dispatchEvent(new MouseEvent("pointermove", t.at(32.4)));
    tag.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    await t.toIbkr();
    expect(limit.value).toBe("32.40");
    expect(t.cut()).toEqual([]);
    t.panel.stop();
  });
});

describe("a redraw the program asks for during a drag", () => {
  const OUT = { ...SAFE, signed_in: false, words: "Schwab is signed out: sign in on Setup" };

  async function dragging() {
    let status: unknown = SAFE;
    const t = await open(() => status);
    const limit = t.panel.el.querySelector('input[name="limit_price"]') as HTMLInputElement;
    limit.value = "31.80";
    limit.dispatchEvent(new Event("input", { bubbles: true }));
    const tag = t.tag("order");
    tag.dispatchEvent(new MouseEvent("pointerdown", t.at(31.8)));
    tag.dispatchEvent(new MouseEvent("pointermove", t.at(33)));
    expect(limit.value).toBe("33.00");
    status = OUT;
    await vi.advanceTimersByTimeAsync(60_000);
    return { ...t, limit, tagEl: tag };
  }

  it("waits for the pointer: the drag keeps its price, nothing is said, then the redraw goes", async () => {
    const t = await dragging();
    expect(t.panel.state().source).toBe("schwab");
    t.tagEl.dispatchEvent(new MouseEvent("pointermove", t.at(32.6)));
    expect(t.limit.value).toBe("32.60");
    t.tagEl.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    await vi.advanceTimersByTimeAsync(50);
    expect(t.panel.state().source).toBe("ibkr");
    expect(t.limit.value).toBe("32.60");
    expect(t.cut()).toEqual([]);
    expect(t.calls.filter((c) => !c.startsWith("GET"))).toEqual([]);
    t.panel.stop();
  });

  it("held 10 seconds: the redraw goes, the drag is ended as for a tap on the source, one line says so", async () => {
    const t = await dragging();
    await vi.advanceTimersByTimeAsync(9_000);
    expect(t.panel.state().source).toBe("schwab");
    expect(t.limit.value).toBe("33.00");
    await vi.advanceTimersByTimeAsync(1_100);
    expect(t.panel.state().source).toBe("ibkr");
    expect(t.limit.value).toBe("31.80");
    expect(t.cut()).toEqual([CUT]);
    t.tagEl.dispatchEvent(new MouseEvent("pointermove", t.at(32.5)));
    t.tag("order").dispatchEvent(new MouseEvent("pointermove", t.at(32.5)));
    t.tagEl.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    await vi.advanceTimersByTimeAsync(50);
    expect(t.limit.value).toBe("31.80");
    expect(t.cut()).toEqual([CUT]);
    expect(t.calls.filter((c) => !c.startsWith("GET"))).toEqual([]);
    t.panel.stop();
  });
});
