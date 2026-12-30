import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.resetModules();
  document.body.innerHTML = "";
});

const tick = async (n = 10) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
const testBtn = (p: HTMLElement) => [...p.querySelectorAll("button")].find((b) => b.textContent === "Test") as HTMLButtonElement;

describe("Moomoo on Setup", () => {
  it("a missing key says where its files go and Test stays off", async () => {
    const asked: string[] = [];
    vi.stubGlobal("fetch", async (path: string) => {
      asked.push(path);
      return ok({ key: { present: false, dir: "/home/u/moomoo-key", files: ["appkey_id", "moomoo_ed25519.pem"] }, tested: null, rest: { used: 0, ceiling: 50 }, socket: {} });
    });
    const { moomooPanel } = await import("../src/moomoo");
    const p = moomooPanel();
    document.body.append(p);
    await tick();
    expect(p.textContent).toContain("Key: missing");
    expect(p.textContent).toContain("appkey_id and moomoo_ed25519.pem go in /home/u/moomoo-key");
    expect(testBtn(p).disabled).toBe(true);
    expect(asked).toEqual(["/api/moomoo/status"]);
  });

  it("a tested key shows the levels and Level 2 venues", async () => {
    vi.stubGlobal("fetch", async () =>
      ok({
        key: { present: true, dir: "/k", files: [] },
        tested: { ok: true, at: "10:00", words: "Moomoo answered", totalview: true, arca: true, sub_limit: 100, history_limit: 100, levels: [{ market: "US", category: "STOCK", level: "LV3" }], src: "s" },
        rest: { used: 1, ceiling: 50 },
        socket: { connected: false, slots: { used: 0, limit: 100 } },
      }),
    );
    const { moomooPanel } = await import("../src/moomoo");
    const p = moomooPanel();
    document.body.append(p);
    await tick();
    expect(p.textContent).toContain("US STOCK LV3");
    expect(p.textContent).toContain("TotalView yes, Arca yes");
    expect(testBtn(p).disabled).toBe(false);
  });
});

describe("Moomoo on the chart", () => {
  it("the box shows the live quote, says plainly when the slots are full, and stops asking once stopped", async () => {
    const asked: string[] = [];
    vi.stubGlobal("fetch", async (path: string) => {
      asked.push(path);
      return ok({ connected: true, quote: { last: 101.5, change: 1.5, change_pct: 1.5 }, full_words: "Moomoo's 100 subscription slots are in use: AAPL not subscribed", src: "sock" });
    });
    const { moomooBox } = await import("../src/moomoo");
    const b = moomooBox();
    document.body.append(b.el);
    b.show("AAPL");
    await tick();
    expect(b.el.hidden).toBe(false);
    expect(b.el.textContent).toContain("MOOMOO 101.50 +1.50 (1.50%)");
    expect(b.el.textContent).toContain("subscription slots are in use");
    b.stop();
    const n = asked.length;
    await new Promise((r) => setTimeout(r, 1100));
    expect(asked.length).toBe(n);
    b.show(null);
    expect(b.el.hidden).toBe(true);
  });

  it("BOOK lists each venue and time and sales", async () => {
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/moomoo/book"))
        return ok({ venues: [{ exchange: "NASDAQ", bids: [{ price: 100, size: 5, count: 2 }], asks: [{ price: 100.1, size: 3, count: 1 }] }, { exchange: "ARCA", bids: [], asks: [] }], src: "b" });
      if (path.startsWith("/api/moomoo/ticks")) return ok({ ticks: [{ time: "09:31:00", price: 100.05, size: 10, side: "BUY" }], src: "t" });
      return ok({ connected: false, quote: null });
    });
    const { moomooBox } = await import("../src/moomoo");
    const b = moomooBox();
    document.body.append(b.el);
    b.show("AAPL");
    (b.el.querySelector("button") as HTMLButtonElement).click();
    await tick();
    expect(b.el.textContent).toContain("NASDAQ");
    expect(b.el.textContent).toContain("ARCA");
    expect(b.el.textContent).toContain("Time and sales");
    expect(b.el.textContent).toContain("09:31:00");
    b.stop();
  });

  it("picks session price via moomooSessionPrice and streams ticks over SSE with poll fallback", async () => {
    const { moomooBox, moomooSessionPrice } = await import("../src/moomoo");
    const q = { last: 10, pre: 11, after: 12, overnight: 13 };
    expect(moomooSessionPrice(q, "regular")).toBe(10);
    expect(moomooSessionPrice(q, "pre")).toBe(11);
    expect(moomooSessionPrice(q, "post")).toBe(12);
    expect(moomooSessionPrice(q, "night")).toBe(13);
    expect(moomooSessionPrice({ last: null, pre: 11.2, overnight: null }, "regular")).toBe(11.2);

    const sources: FakeES[] = [];
    class FakeES {
      url: string;
      listeners = new Map<string, ((e: Event) => void)[]>();
      onerror: ((e: Event) => void) | null = null;
      closed = false;
      constructor(url: string) {
        this.url = url;
        sources.push(this);
      }
      addEventListener(kind: string, fn: (e: Event) => void) {
        const list = this.listeners.get(kind) ?? [];
        list.push(fn);
        this.listeners.set(kind, list);
      }
      emit(kind: string, data: unknown) {
        const ev = { data: JSON.stringify(data) } as MessageEvent;
        for (const fn of this.listeners.get(kind) ?? []) fn(ev);
      }
      close() {
        this.closed = true;
      }
    }
    vi.stubGlobal("EventSource", FakeES);
    const livePolls: string[] = [];
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/moomoo/live")) {
        livePolls.push(path);
        return ok({ connected: true, quote: { last: 11.5, pre: 11.5, data_time_ms: 1_766_066_402_000, change: 1.5, change_pct: 15 }, src: "poll" });
      }
      return ok({});
    });

    const trades: { sym: string; price: number; at: number | undefined }[] = [];
    const b = moomooBox(
      (sym, price, at) => trades.push({ sym, price, at }),
      () => "pre",
    );
    document.body.append(b.el);
    b.show("NVDA");
    await tick();
    expect(sources).toHaveLength(1);
    expect(sources[0].url).toBe("/api/moomoo/stream?symbol=NVDA");
    expect(livePolls).toEqual([]);

    sources[0].emit("ready", { connected: true, quote: { last: 10.0, pre: 11.2, data_time_ms: 1_766_066_400_000 }, src: "sse" });
    sources[0].emit("tick", { last: 10.1, pre: 11.35, data_time_ms: 1_766_066_401_000, change: 1.35, change_pct: 13.5 });
    expect(trades).toEqual([
      { sym: "NVDA", price: 11.2, at: 1_766_066_400_000 },
      { sym: "NVDA", price: 11.35, at: 1_766_066_401_000 },
    ]);
    expect(b.el.textContent).toContain("MOOMOO 11.35");

    // SSE error falls back to /api/moomoo/live polling automatically
    sources[0].onerror?.(new Event("error"));
    await tick();
    expect(sources[0].closed).toBe(true);
    expect(livePolls.length).toBeGreaterThanOrEqual(1);
    expect(trades.at(-1)).toEqual({ sym: "NVDA", price: 11.5, at: 1_766_066_402_000 });
    b.stop();
  });
});
