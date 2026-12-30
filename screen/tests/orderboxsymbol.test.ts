import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, days, reset } from "./schwabstub";
import { workspace } from "../src/pages/workspace";
import { setBusFactory } from "../src/windows";

afterEach(() => {
  setBusFactory(null);
  reset();
});

const REF = "me-20261202-GLDM-SELL";
const BOOK = { strategy: "me", mode: "paper", money: 5000, cash: 5000, value: 5000, value_src: "table books", autonomy: "auto", autonomy_src: "x", positions: [], working: [{ id: 41, order_ref: REF, side: "SELL", symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4, status: "working", src: "table orders, row id=41" }] };
const DESK = { now: "2026-12-02T16:00:00Z", mode: "paper", pause: false, connection: { ok: true }, disk: { state: "ok" }, settings_notes: [], refused: {}, halts: [], clock: { ny_day: "WED 2 DEC", open: true, words: "NY OPEN" }, plans: [], orders: [], books: [BOOK] };
const WORDS = "The symbol changed during the drag: nothing was filled in.";

function server() {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
    if (path.startsWith("/api/schwab/chart")) return ok(SAFE);
    if (path.startsWith("/api/market/bars")) return ok({ bars: days(22).map((b) => ({ ...b, open: 31, high: 34, low: 30, close: 32 })), src: "made-up" });
    if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
    if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
    if (path === "/api/workspace") return ok(DESK);
    return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
  });
  return calls;
}

function links() {
  const subs = new Set<(m: any) => void>();
  setBusFactory(() => ({
    post: () => {},
    on: (fn) => {
      subs.add(fn);
      return () => subs.delete(fn);
    },
  }));
  return (symbol: string) => [...subs].forEach((f) => f({ from: "another window", link: "1", symbol }));
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function open() {
  const fire = links();
  const calls = server();
  history.replaceState(null, "", "/?symbol=GLDM&link=1");
  const root = document.createElement("div");
  document.body.append(root);
  await workspace(root);
  await settle();
  (root.querySelector("a.buy") as HTMLAnchorElement).click();
  await settle();
  ([...document.querySelectorAll(".order-at a")].find((a) => a.textContent?.startsWith("Interactive Brokers")) as HTMLAnchorElement).click();
  await settle();
  expect((root.querySelector("aside.obox") as HTMLElement).hidden).toBe(false);
  const tag = (key: string) => root.querySelector(`.cv-mark[data-key="${key}"] .cv-mark-tag`) as HTMLElement | null;
  const at = (price: number) => ({ bubbles: true, clientY: (40 - price) * 30 });
  const limit = root.querySelector('input[name="limit_price"]') as HTMLInputElement;
  const cut = () => [...root.querySelectorAll(".ob-cut")].map((e) => e.textContent);
  const sent = () => calls.filter((c) => !c.startsWith("GET"));
  return { root, fire, tag, at, limit, cut, sent };
}

const inputs: [string, (t: Awaited<ReturnType<typeof open>>) => void][] = [
  ["the command line", () => window.dispatchEvent(new CustomEvent("station:symbol", { detail: "spy" }))],
  [
    "another window's LINK message",
    (t) => {
      t.fire("SPY");
      ([...t.root.querySelectorAll(".ws-pause button")].find((b) => b.textContent === "Show SPY") as HTMLButtonElement).click();
    },
  ],
];

describe("a symbol change during an order line's drag", () => {
  for (const [name, change] of inputs) {
    it(`the order line, ${name}: the new symbol's Limit price is empty, one line says so, later moves fill nothing, nothing is sent`, async () => {
      const t = await open();
      t.limit.value = "31.80";
      t.limit.dispatchEvent(new Event("input", { bubbles: true }));
      const tag = t.tag("order")!;
      tag.dispatchEvent(new MouseEvent("pointerdown", t.at(31.8)));
      tag.dispatchEvent(new MouseEvent("pointermove", t.at(33)));
      expect(t.limit.value).toBe("33.00");
      change(t);
      await settle();
      expect((t.root.querySelector('form.ob-form input[name="symbol"]') as HTMLInputElement).value).toBe("SPY");
      expect(t.limit.value).toBe("");
      expect(t.cut()).toEqual([WORDS]);
      expect(t.root.querySelector('.cv-mark[data-key="order"]')?.textContent ?? "").not.toContain("31.80");
      tag.dispatchEvent(new MouseEvent("pointermove", t.at(32.5)));
      t.tag("order")?.dispatchEvent(new MouseEvent("pointermove", t.at(32.5)));
      tag.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
      t.tag("order")?.dispatchEvent(new MouseEvent("pointermove", t.at(32.2)));
      expect(t.limit.value).toBe("");
      expect(t.cut()).toEqual([WORDS]);
      expect(t.sent()).toEqual([]);
    });

    it(`a working order's line, ${name}: the Change form the drag opened is closed, one line says so, nothing is sent`, async () => {
      const t = await open();
      const tag = t.tag("working-41")!;
      tag.dispatchEvent(new MouseEvent("pointerdown", t.at(33.4)));
      tag.dispatchEvent(new MouseEvent("pointermove", t.at(33.1)));
      expect((t.root.querySelector('input[name="new_price"]') as HTMLInputElement).value).toBe("33.10");
      change(t);
      await settle();
      expect(t.root.querySelector('input[name="new_price"]')).toBeNull();
      expect(t.limit.value).toBe("");
      expect(t.cut()).toEqual([WORDS]);
      tag.dispatchEvent(new MouseEvent("pointermove", t.at(32.9)));
      expect(t.root.querySelector('input[name="new_price"]')).toBeNull();
      expect(t.sent()).toEqual([]);
    });
  }

  it("a symbol change with no drag says nothing of a drag", async () => {
    const t = await open();
    window.dispatchEvent(new CustomEvent("station:symbol", { detail: "spy" }));
    await settle();
    expect(t.cut()).toEqual([]);
  });
});
