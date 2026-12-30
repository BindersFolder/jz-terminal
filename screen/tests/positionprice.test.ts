import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, TODAY, days, fakeTimers, reset } from "./schwabstub";
import { chartPanel } from "../src/pages/workspace";
import { pickIn } from "./chartpick";

afterEach(reset);

const BOOK = { strategy: "me", mode: "paper", positions: [{ symbol: "GLDM", shares: 10, avg_price: 31, src: "table positions, row strategy=me mode=paper symbol=GLDM" }], working: [] };
const LIVE_QUOTE = { symbol: "GLDM", last: 33.1, regular_last: 33.1, trade_time: Date.UTC(2026, 11, 1, 15, 59), quote_time: Date.UTC(2026, 11, 1, 15, 59, 59), age_s: 1, realtime: true, phase: "regular", session: TODAY, src: "made-up quote" };

function server(o: { status: unknown; quote?: unknown }) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
    if (path.startsWith("/api/schwab/chart")) return ok(typeof o.status === "function" ? o.status() : o.status);
    if (path.startsWith("/api/schwab/quote")) return ok(o.quote ?? LIVE_QUOTE);
    if (path.startsWith("/api/market/bars")) return ok({ bars: days(22).map((b) => ({ ...b, open: 31, high: 34, low: 30, close: 32 })), src: "made-up bars", read_at_utc: "2026-12-01T15:56:00Z" });
    if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
    if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
    if (path === "/api/workspace") return ok({ books: [BOOK] });
    return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
  });
  return calls;
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function open(o: { status: unknown; quote?: unknown }) {
  const calls = server(o);
  const panel = await chartPanel({ symbol: "GLDM", state: { range: "1Y", size: "1D" }, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
  document.body.append(panel.el);
  await panel.show("GLDM");
  await settle();
  (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
  await settle();
  ([...document.querySelectorAll(".order-at a")].find((a) => a.textContent?.startsWith("Interactive Brokers")) as HTMLAnchorElement | undefined)?.click();
  await settle();
  const position = () => panel.el.querySelector('.cv-mark[data-key="position"] .cv-mark-label')?.textContent ?? null;
  const toIbkr = async () => {
    pickIn(panel.el, "source", "IBKR");
    await settle();
    expect(panel.state().source).toBe("ibkr");
  };
  const quoteReads = () => calls.filter((c) => c.startsWith("GET /api/schwab/quote"));
  return { panel, calls, position, toIbkr, quoteReads };
}

describe("the position line's price", () => {
  it("SCHWAB chart: Schwab's live quote, named", async () => {
    const t = await open({ status: SAFE });
    expect(t.panel.state().source).toBe("schwab");
    expect(t.position()).toBe("POSITION · 10 shares at 31.00 · +$21.00 at 33.10, Schwab, live");
    t.panel.stop();
  });

  it("the chart on IBKR's bars with Schwab signed in: Schwab's live quote is still used and named, read with the foot's own request", async () => {
    const t = await open({ status: SAFE });
    await t.toIbkr();
    const before = t.quoteReads().length;
    await new Promise((r) => setTimeout(r, 1100));
    await settle();
    expect(t.quoteReads().length).toBeGreaterThan(before);
    expect(t.quoteReads().every((c) => c === "GET /api/schwab/quote?symbol=GLDM")).toBe(true);
    expect(t.position()).toBe("POSITION · 10 shares at 31.00 · +$21.00 at 33.10, Schwab, live");
    expect(t.panel.state().source).toBe("ibkr");
    expect(t.panel.el.querySelector(".cv-src-line")?.textContent).toContain("IBKR bars: this account's are about 15 minutes late.");
    expect(t.panel.el.querySelector(".cv-src")?.textContent).toBe("IBKRlate 15 min");
    t.panel.stop();
  });

  it("Schwab signed out: the chart's own price, named as late; no quote read", async () => {
    const t = await open({ status: { ...SAFE, signed_in: false, words: "Schwab is signed out: sign in on Setup" } });
    expect(t.panel.state().source).toBe("ibkr");
    expect(t.position()).toBe("POSITION · 10 shares at 31.00 · +$10.00 at 32.00, IBKR bars, about 15 minutes late");
    expect(t.quoteReads()).toEqual([]);
    t.panel.stop();
  });

  it("a Schwab quote that is old: named by its age, never live", async () => {
    const t = await open({ status: SAFE, quote: { ...LIVE_QUOTE, age_s: 120 } });
    await t.toIbkr();
    await new Promise((r) => setTimeout(r, 1100));
    await settle();
    const p = t.position() ?? "";
    expect(p).toMatch(/^POSITION · 10 shares at 31\.00 · \+\$21\.00 at 33\.10, Schwab, \d+ min old$/);
    expect(p).not.toContain("live");
    t.panel.stop();
  });

  it("a Schwab quote that is not real-time: named delayed, never live", async () => {
    const t = await open({ status: SAFE, quote: { ...LIVE_QUOTE, realtime: false } });
    expect(t.position()).toBe("POSITION · 10 shares at 31.00 · +$21.00 at 33.10, Schwab, delayed");
    t.panel.stop();
  });

  it("a quote no longer read is aged from when it was heard: never live once it is older than the foot allows", async () => {
    let hang = false;
    const t = await open({ status: SAFE });
    expect(t.position()).toContain("Schwab, live");
    const inner = globalThis.fetch;
    vi.stubGlobal("fetch", (path: string, init?: RequestInit) => (hang && path.startsWith("/api/schwab/quote") ? new Promise(() => {}) : inner(path, init)));
    hang = true;
    await new Promise((r) => setTimeout(r, 6000));
    t.panel.setDesk({ books: [BOOK] });
    const p = t.position() ?? "";
    expect(p).toMatch(/^POSITION · 10 shares at 31\.00 · \+\$21\.00 at 33\.10, Schwab, \d+ s old$/);
    t.panel.stop();
  }, 15_000);

  it("quotes that stop answering: the words are aged each second by themselves, with no other read to redraw them", async () => {
    const t = await open({ status: SAFE });
    expect(t.position()).toContain("Schwab, live");
    const inner = globalThis.fetch;
    vi.stubGlobal("fetch", (path: string, init?: RequestInit) => (path.startsWith("/api/schwab/quote") || path === "/api/workspace" ? new Promise(() => {}) : inner(path, init)));
    await new Promise((r) => setTimeout(r, 6500));
    expect(t.position()).toMatch(/, Schwab, \d+ s old$/);
    t.panel.stop();
  }, 15_000);

  it("a sign-out seen on a chart put on IBKR: the line is back on the chart's price at once, named late", async () => {
    let signed = true;
    fakeTimers();
    const calls = server({ status: () => ({ ...SAFE, signed_in: signed }) });
    const panel = await chartPanel({ symbol: "GLDM", state: { range: "1Y", size: "1D" }, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
    document.body.append(panel.el);
    await panel.show("GLDM");
    await vi.advanceTimersByTimeAsync(50);
    (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
    await vi.advanceTimersByTimeAsync(50);
    ([...document.querySelectorAll(".order-at a")].find((a) => a.textContent?.startsWith("Interactive Brokers")) as HTMLAnchorElement).click();
    await vi.advanceTimersByTimeAsync(50);
    pickIn(panel.el, "source", "IBKR");
    await vi.advanceTimersByTimeAsync(1_100);
    const position = () => panel.el.querySelector('.cv-mark[data-key="position"] .cv-mark-label')?.textContent ?? null;
    expect(position()).toContain("Schwab, live");
    const before = calls.length;
    const inner = globalThis.fetch;
    vi.stubGlobal("fetch", (path: string, init?: RequestInit) => (path === "/api/workspace" ? new Promise(() => {}) : inner(path, init)));
    signed = false;
    let seen = false;
    for (let i = 0; i < 70 && !seen; i++) {
      await vi.advanceTimersByTimeAsync(1_000);
      seen = calls.slice(before).some((c) => c.startsWith("GET /api/schwab/chart"));
    }
    expect(seen).toBe(true);
    await vi.advanceTimersByTimeAsync(50);
    expect(position()).toBe("POSITION · 10 shares at 31.00 · +$10.00 at 32.00, IBKR bars, about 15 minutes late");
    panel.stop();
  });

  it("a Schwab quote that cannot be read: the chart's own price, named", async () => {
    const t = await open({ status: SAFE, quote: { problem: "Schwab answered 500" } });
    await t.toIbkr();
    await new Promise((r) => setTimeout(r, 1100));
    await settle();
    expect(t.position()).toBe("POSITION · 10 shares at 31.00 · +$10.00 at 32.00, IBKR bars, about 15 minutes late");
    expect(t.panel.el.textContent).not.toContain("quote could not be read");
    expect([...t.panel.el.querySelectorAll("button")].some((b) => b.textContent === "USE IBKR")).toBe(false);
    expect(t.panel.state().source).toBe("ibkr");
    t.panel.stop();
  });

  for (const ibkr of [false, true])
    it(`quotes landing during a drag of the order line do not move it back (${ibkr ? "IBKR" : "SCHWAB"} chart)`, async () => {
      const t = await open({ status: SAFE });
      if (ibkr) await t.toIbkr();
      const limit = t.panel.el.querySelector('input[name="limit_price"]') as HTMLInputElement;
      limit.value = "31.80";
      limit.dispatchEvent(new Event("input", { bubbles: true }));
      await settle();
      const tag = () => t.panel.el.querySelector('.cv-mark[data-key="order"] .cv-mark-tag') as HTMLElement;
      const at = (price: number) => ({ bubbles: true, clientY: (40 - price) * 30 });
      const held = tag();
      const before = t.quoteReads().length;
      held.dispatchEvent(new MouseEvent("pointerdown", at(31.8)));
      held.dispatchEvent(new MouseEvent("pointermove", at(32.6)));
      await new Promise((r) => setTimeout(r, 1100));
      await settle();
      expect(t.quoteReads().length).toBeGreaterThan(before);
      expect(tag()).toBe(held);
      held.dispatchEvent(new MouseEvent("pointermove", at(33)));
      held.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
      await settle();
      expect(limit.value).toBe("33.00");
      expect(t.panel.el.querySelector(".ob-cut")).toBeNull();
      t.panel.stop();
    });
});
