import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
const said: [string, string][] = [];
vi.mock("../src/notices", async (real) => ({ ...(await real<object>()), say: (key: string, words: string) => void said.push([key, words]) }));
import { chartClock as clock, chartView } from "../src/chart";
import { SAFE, TODAY, chartNow, mount, pinClock, reset, server, sourceSays } from "./schwabstub";

const AT = Date.UTC(2026, 11, 1, 15, 52, 3);
const quote = (over: object = {}) => ({ symbol: "SPY", last: 600.5, regular_last: 600.5, prev_close: 599, trade_time: AT, quote_time: AT, age_s: 1, realtime: true, phase: "regular", session: TODAY, src: "made-up", ...over });
const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms);
const markOf = (host: Element) => host.querySelector<HTMLElement>(".cv-src-mark")!;

class Stream {
  static last: Stream;
  heard = new Map<string, (e: unknown) => void>();
  onerror: (() => void) | null = null;
  constructor() {
    Stream.last = this;
  }
  addEventListener(kind: string, fn: (e: unknown) => void) {
    this.heard.set(kind, fn);
  }
  emit(kind: string, data: unknown) {
    this.heard.get(kind)!({ data: JSON.stringify(data) });
  }
  close() {}
}

async function open(q: () => unknown, status: any = SAFE) {
  vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  vi.setSystemTime(AT + 1000);
  server({ quote: q as never });
  const { v, host } = mount(status);
  document.body.append(host);
  await v.show("SPY");
  await wait(50);
  return { v, host, old: () => host.querySelector(".cv")!.classList.contains("price-old"), beside: () => host.querySelector(".qh-old")?.textContent };
}

afterEach(() => {
  reset();
  said.length = 0;
  document.body.replaceChildren();
  document.documentElement.classList.remove("phone");
});

describe("a chart's source", () => {
  it("with a good quote is its name alone: no strip, no mark, nothing said", async () => {
    const c = await open(() => quote({ age_s: 1 }));
    expect(c.host.querySelector(".cv-line")).toBeNull();
    expect(c.host.querySelector(".cv-src")!.textContent).toBe("Schwab");
    expect(markOf(c.host).hidden).toBe(true);
    expect(c.old()).toBe(false);
    expect(said).toEqual([]);
    c.v.dispose();
  });

  it("no strip stands over the chart whatever is wrong: the chart's first rows are its own", async () => {
    const c = await open(() => ({ problem: "Schwab answered 500" }));
    const kids = [...c.host.querySelector(".cv")!.children].map((e) => e.className);
    expect(kids.slice(0, kids.findIndex((k) => k.startsWith("cv-body"))).filter((k) => !/qh-host|mm/.test(k))).toEqual([]);
    c.v.dispose();
  });

  it("a quote that stops coming goes on ageing: the price turns dim and marked, though nothing new is read", async () => {
    const c = await open(() => quote());
    const real = globalThis.fetch;
    vi.stubGlobal("fetch", (path: string, init?: RequestInit) => (path.startsWith("/api/schwab/quote") ? new Promise(() => {}) : real(path, init)));
    await wait(3000);
    expect(c.old()).toBe(false);
    await wait(3000);
    expect(markOf(c.host).textContent).toMatch(/^old [5-8] s$/);
    expect(c.beside()).toBe(markOf(c.host).textContent);
    expect(c.old()).toBe(true);
    expect(chartNow().series[0].opts.priceLineColor).toBe("#787b86");
    expect(c.host.querySelector(".qh-last")?.textContent).toContain("600.5");
    c.v.dispose();
  });

  describe("on Schwab's live stream", () => {
    const live = async (over: object = {}) => {
      vi.stubGlobal("EventSource", Stream);
      const c = await open(() => quote({ age_s: 0, ...over }));
      Stream.last.emit("ready", { stream_connected: true, recent_trades: [] });
      Stream.last.emit("quote", { ...quote({ age_s: 0 }), ...over });
      return c;
    };

    it("a quiet stock's price is not old: no mark, not dim, nothing said, until a whole minute without a change", async () => {
      const c = await live();
      for (let i = 0; i < 11; i++) {
        await wait(5000);
        expect(markOf(c.host).hidden, `after ${(i + 1) * 5} s`).toBe(true);
        expect(c.old()).toBe(false);
      }
      expect(said).toEqual([]);
      expect(c.host.querySelector(".cv-quote-line")!.textContent).toContain("REAL-TIME");
      await wait(8000);
      expect(markOf(c.host).textContent).toMatch(/^old 6\d s$/);
      Stream.last.emit("quote", quote({ age_s: 0 }));
      expect(markOf(c.host).hidden).toBe(true);
      expect(c.old()).toBe(false);
      c.v.dispose();
    });

    it("the stream lost: the price that stands still is marked at once", async () => {
      const c = await live();
      await wait(20_000);
      expect(markOf(c.host).hidden).toBe(true);
      Stream.last.emit("status", { stream_connected: false });
      expect(markOf(c.host).textContent).toBe("old 20 s");
      expect(c.old()).toBe(true);
      await wait(3000);
      expect(said, "a short gap is not said").toEqual([]);
      await wait(4000);
      expect(said[0]).toEqual(["chart.old-price", "Schwab has sent no new price for SPY. The last one is drawn dim until a new one comes."]);
      c.v.dispose();
    });

    it("the stream lost before the open is marked too, once nothing has come for ten seconds", async () => {
      const c = await live({ phase: "pre" });
      vi.setSystemTime(Date.UTC(2026, 11, 1, 13, 0, 0));
      Stream.last.emit("quote", quote({ age_s: 0, phase: "pre" }));
      Stream.last.emit("status", { stream_connected: false });
      await wait(6000);
      expect(markOf(c.host).hidden).toBe(true);
      await wait(8000);
      expect(markOf(c.host).textContent).toMatch(/^old 1\d s$/);
      expect(c.old()).toBe(true);
      c.v.dispose();
    });
  });

  describe("on Alpaca and Webull", () => {
    /** The program's time, as the bars say it. */
    const NOW = Date.UTC(2026, 11, 1, 15, 56);
    const usable = { usable: true, configured: true, offers: [["1m", "1 D"], ["1d", "1 Y"]], words: "", src: "made-up" };
    async function on(name: "alpaca" | "webull", row: () => object, stream: boolean, phase = "regular") {
      vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
      vi.setSystemTime(AT + 1000);
      server();
      const real = globalThis.fetch;
      vi.stubGlobal("fetch", async (path: string, init?: RequestInit) =>
        path.startsWith(`/api/${name}/quotes`) ? new Response(JSON.stringify({ quotes: [{ symbol: "SPY", last: 600.5, ...row() }], feed: "sip", stream_connected: stream }), { status: 200 }) : real(path, init),
      );
      if (stream) vi.stubGlobal("EventSource", Stream);
      const src = { ...usable, feed: "sip", stream_connected: stream };
      const v = chartView({ schwab: { ...SAFE, signed_in: false, phase }, [name]: src, avoidIbkr: true, defaultSource: name, state: { range: "1Y", size: "1D" } } as any);
      const host = document.createElement("div");
      host.append(v.el);
      document.body.append(host);
      await v.show("SPY");
      await wait(50);
      return { v, host, words: () => (markOf(host).hidden ? "" : markOf(host).textContent), old: () => host.querySelector(".cv")!.classList.contains("price-old") };
    }

    it("a stream that is up: quiet for a minute, then old; a new bid or ask counts, a trade ends it", async () => {
      const c = await on("alpaca", () => ({ last_trade_ms: NOW, quote_time_ms: NOW }), true);
      Stream.last.emit("ready", { stream_connected: true, feed: "sip", quote: { last: 600.5, trade_ms: NOW - 90_000 } });
      await wait(50_000);
      expect(c.words()).toBe("");
      Stream.last.emit("tick", { last: null, bid: 600.4, ask: 600.6, trade_ms: null, feed: "sip" });
      await wait(50_000);
      expect(c.words()).toBe("");
      await wait(17_000);
      expect(c.words()).toMatch(/^old 6\d s$/);
      expect(c.old()).toBe(true);
      expect(said.at(-1)![1]).toContain("Alpaca has sent no new price for SPY.");
      Stream.last.emit("tick", { last: 600.7, trade_ms: NOW, feed: "sip" });
      expect(c.words()).toBe("");
      expect(c.old()).toBe(false);
      c.v.dispose();
    });

    it("asked for without its stream: Alpaca's price is old by the time it carries", async () => {
      const c = await on("alpaca", () => ({ last_trade_ms: NOW - 20_000, quote_time_ms: NOW - 12_000 }), false);
      await wait(1200);
      expect(c.words()).toMatch(/^old 1[23] s$/);
      c.v.dispose();
    });

    it("a price with no time gets no mark and no guess, until it stops coming", async () => {
      let mute = false;
      const c = await on("webull", () => (mute ? { last: null } : {}), false);
      await wait(20_000);
      expect(c.words()).toBe("");
      mute = true;
      await wait(14_000);
      expect(c.words()).toMatch(/^old 1\d s$/);
      c.v.dispose();
    });

    it("outside regular hours an old trade is no news", async () => {
      pinClock(Date.UTC(2026, 11, 1, 22, 0, 0));
      const c = await on("webull", () => ({ last_trade_ms: clock.now() - 900_000 }), false, "post");
      await wait(2000);
      expect(c.words()).toBe("");
      expect(c.host.querySelector(".cv-src-name")!.textContent, "the time it carries stands beside the source instead").toMatch(/^Webull (\d+:\d\d\s[AP]M|[A-Z][a-z]+ \d+)$/);
      c.v.dispose();
    });
  });

  it("a quote that cannot be read keeps the last price, dim, and is said once by its kind", async () => {
    let bad = false;
    const c = await open(() => (bad ? { problem: "Schwab answered 429" } : quote({ age_s: 0 })));
    bad = true;
    await wait(1500);
    expect(markOf(c.host).textContent).toBe("no quote");
    expect(c.host.querySelector<HTMLElement>(".qh-host")!.hidden).toBe(false);
    expect(c.old()).toBe(true);
    expect(new Set(said.map(([k]) => k))).toEqual(new Set(["chart.schwab-quote"]));
    bad = false;
    await wait(1500);
    expect(markOf(c.host).hidden).toBe(true);
    expect(c.old()).toBe(false);
    expect(chartNow().series[0].opts.priceLineColor).toBe("");
    c.v.dispose();
  });

  it("alone in its window it has the day's figures in a line of their own, not behind the close", async () => {
    vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    vi.setSystemTime(AT + 1000);
    server({ quote: () => quote({ high: 602, low: 597, volume: 1_200_000 }) as never });
    const dayLine = document.createElement("div");
    const v = chartView({ schwab: SAFE as never, dayLine });
    document.body.append(dayLine, v.el);
    await v.show("SPY");
    await wait(50);
    expect(dayLine.querySelector(".qh-main")?.textContent).toContain("600.50");
    expect([...dayLine.querySelectorAll("dt")].map((d) => d.textContent)).toEqual(expect.arrayContaining(["High", "Low", "Vol", "Open"]));
    expect(v.el.querySelector(".quote-header")).toBeNull();
    v.dispose();
  });

  it("a press on the mark says it in full with the way to switch; Esc and a press elsewhere close it, and its words go when it is over", async () => {
    let bad = true;
    const c = await open(() => (bad ? { problem: "Schwab answered 429" } : quote({ age_s: 0 })));
    const box = c.host.querySelector<HTMLElement>(".cv-src-says")!;
    expect(box.hidden).toBe(true);
    markOf(c.host).click();
    expect(box.hidden).toBe(false);
    expect(sourceSays(c.host).full).toContain("Schwab answered 429");
    const use = [...box.querySelectorAll("button")].find((b) => b.textContent === "USE IBKR")!;
    await wait(2000);
    expect(use.isConnected, "the same button while it says the same").toBe(true);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(box.hidden).toBe(true);
    markOf(c.host).click();
    document.body.click();
    expect(box.hidden).toBe(true);
    markOf(c.host).click();
    bad = false;
    await wait(1500);
    expect(sourceSays(c.host).full).not.toContain("429");
    c.v.dispose();
  });

  it("an empty chart has the way to switch in its own place", async () => {
    const c = await open(() => quote(), { ...SAFE, offers: [] });
    const b = c.host.querySelector<HTMLButtonElement>(".chart-empty button")!;
    expect(b.textContent).toBe("USE IBKR");
    b.click();
    await wait(50);
    expect(c.v.source()).toBe("ibkr");
    c.v.dispose();
  });

  it("on the phone, which has no foot, the mark stands on the chart", async () => {
    document.documentElement.classList.add("phone");
    const c = await open(() => ({ problem: "Schwab answered 429" }));
    expect(markOf(c.host).parentElement!.className).toBe("cv-over");
    expect(markOf(c.host).hidden).toBe(false);
    c.v.dispose();
  });
});
