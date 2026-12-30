// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { onScannerLive, setEventSourceFactory, stopNewsStream, streamOpenCount, type EventSourceLike } from "../src/newsstream";
import { scanView } from "../src/phone/scan";
import { hodScannerView } from "../src/scanner/hodview";
import { forgetLight, healthLight, hearLight, lightSays, LiveRows, newAlerts, type ScannerLight } from "../src/scanner/live";
import { setBusFactory } from "../src/windows";

const said: string[][] = [];
vi.mock("../src/notices", async (real) => ({ ...(await real<object>()), say: (key: string, words: string) => void said.push([key, words]) }));

class FakeSource implements EventSourceLike {
  onerror: ((ev: unknown) => void) | null = null;
  readyState = 1;
  private handlers = new Map<string, (ev: MessageEvent) => void>();
  addEventListener(type: string, fn: (ev: MessageEvent) => void) {
    this.handlers.set(type, fn);
  }
  close() {
    this.readyState = 2;
  }
  say(type: string, data: unknown) {
    this.handlers.get(type)?.(new MessageEvent(type, { data: JSON.stringify(data) }));
  }
  /** `state` 0: the browser is trying again by itself. 2: it gave up. */
  drop(state: 0 | 2) {
    this.readyState = state;
    this.onerror?.(new Event("error"));
  }
}

/** Wed Dec 23 2026, 10:00:00 am in New York. */
const NOW = Date.UTC(2026, 11, 23, 15, 0, 0);
const RUN = 7;
const row = (symbol: string, seq: number, over: any = {}) => ({
  group_id: seq,
  is_group_update: false,
  burst_count: 1,
  burst_span_secs: 0,
  children: [],
  ...over,
  latest: {
    id: seq,
    timestamp_ms: NOW + seq * 1000,
    symbol,
    price: 5 + seq / 100,
    volume: 1_200_000,
    float_shares: 3_500_000,
    relative_volume_daily: 6.2,
    relative_volume_5m_pct: 2400,
    gap_pct: 18.5,
    change_from_close_pct: 45.3,
    strategy: "low_float_high_rel_vol",
    strategy_name: "Low Float - High Rel Vol",
    row_color: "#23FF0A",
    matched_strategies: ["low_float_high_rel_vol"],
    news_freshness: "none",
    ...over.latest,
  },
});
const light = (over: Partial<ScannerLight> = {}): ScannerLight => ({
  now: Date.now(),
  on: true,
  open: true,
  opened_at: NOW - 6 * 3_600_000,
  started_at: NOW - 9 * 3_600_000,
  turns_at: NOW + 10 * 3_600_000,
  data_at: Date.now() - 2000,
  read_at: Date.now() - 3000,
  slow_s: 40,
  lost_s: 120,
  read_late_s: 60,
  ...over,
});
/** The server's list: rows oldest first. */
const list = (seq: number, rows: any[], over: any = {}) => ({
  on: true,
  day: "2026-12-23",
  updated_at: new Date().toISOString(),
  run: RUN,
  seq,
  alerts: [...rows].reverse(),
  scanners: {},
  ranked_meta: [],
  jz_by_symbol: {},
  stats: { tracked_symbols: 3, alert_rows: rows.length },
  light: light(),
  ...over,
});
const live = (symbol: string, seq: number, over: any = {}) => ({ run: RUN, seq, alert: row(symbol, seq, over), jz: { symbol, score: { met: 4, total: 5 } } });

let sources: FakeSource[];
let answer: any;
let asks: string[];
let host: HTMLElement;
let rings: number;
let end: (() => void) | undefined;
const source = () => sources[sources.length - 1];
const tick = (ms: number) => vi.advanceTimersByTimeAsync(ms);
const hodAsks = () => asks.filter((u) => u === "/api/scanner/hod").length;

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  sources = [];
  asks = [];
  rings = 0;
  setEventSourceFactory(() => {
    sources.push(new FakeSource());
    return source();
  });
  setBusFactory(() => ({ post: () => {}, on: () => () => {} }) as any);
  vi.stubGlobal("fetch", async (url: string) => {
    asks.push(url);
    const a = url === "/api/scanner/hod" ? (typeof answer === "function" ? answer() : answer) : {};
    if (typeof a === "number") return new Response(JSON.stringify({ error: "the store is busy" }), { status: a });
    return new Response(JSON.stringify(await a), { status: 200, headers: { "x-station-now-ms": String(Date.now()) } });
  });
  const part = () => ({ connect() {}, start() {}, stop() {}, type: "", frequency: { setValueAtTime() {}, exponentialRampToValueAtTime() {} }, gain: { setValueAtTime() {}, exponentialRampToValueAtTime() {} } });
  vi.stubGlobal(
    "AudioContext",
    class {
      currentTime = 0;
      createOscillator() {
        rings++;
        return part();
      }
      createGain = part;
      close = async () => {};
    },
  );
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => {
  end?.();
  end = undefined;
  forgetLight();
  stopNewsStream();
  setEventSourceFactory(null);
  setBusFactory(null);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  localStorage.clear();
  document.body.replaceChildren();
  delete (document as any).hidden;
});

describe("the live rows and the read list", () => {
  const symbols = (d: any) => d.alerts.map((a: any) => a.latest.symbol);

  it("adds each live row once, in place of its burst's last one, and asks again only after a gap", () => {
    const rows = new LiveRows();
    const d = list(1, [row("AAAA", 1)]);
    expect(rows.land(d)).toBe(false);
    expect(rows.take(d, live("BBBB", 2))).toBe(false);
    expect(rows.take(d, live("BBBB", 2))).toBe(false);
    expect(rows.take(d, live("BBBB", 3, { group_id: 2, is_group_update: true, burst_count: 2 }))).toBe(false);
    expect(symbols(d)).toEqual(["BBBB", "AAAA"]);
    expect(d.alerts[0].burst_count).toBe(2);
    expect(d.stats.alert_rows).toBe(2);
    expect((d.jz_by_symbol as any).BBBB.score.met).toBe(4);

    expect(rows.take(d, live("DDDD", 5))).toBe(true);
    expect(rows.take(d, live("EEEE", 6))).toBe(false);
    expect(symbols(d)).toEqual(["EEEE", "DDDD", "BBBB", "AAAA"]);
    const whole = list(6, [row("AAAA", 1), row("BBBB", 3), row("CCCC", 4), row("DDDD", 5), row("EEEE", 6)]);
    expect(rows.land(whole)).toBe(false);
    expect(symbols(whole)).toEqual(["EEEE", "DDDD", "CCCC", "BBBB", "AAAA"]);
  });

  it("a list read before a live row came keeps that row", () => {
    const rows = new LiveRows();
    rows.land(list(1, [row("AAAA", 1)]));
    rows.take(null, live("BBBB", 2));
    const old = list(1, [row("AAAA", 1)]);
    expect(rows.land(old)).toBe(false);
    expect(symbols(old)).toEqual(["BBBB", "AAAA"]);
    rows.take(old, live("CCCC", 3));
    expect(rows.land(list(0, []))).toBe(true);
  });

  it("a restart begins the count again: the old list is not mixed with the new", () => {
    const rows = new LiveRows();
    const d = list(9, [row("AAAA", 9)]);
    rows.land(d);
    expect(rows.take(d, { ...live("BBBB", 1), run: RUN + 1 })).toBe(true);
    expect(symbols(d)).toEqual(["AAAA"]);
    const fresh = list(1, [row("BBBB", 1)], { run: RUN + 1 });
    expect(rows.land(fresh)).toBe(false);
    expect(rows.take(fresh, { ...live("CCCC", 2), run: RUN + 1 })).toBe(false);
    expect(symbols(fresh)).toEqual(["CCCC", "BBBB"]);
  });

  it("new means newer than any seen, also after an empty list and after a restart", () => {
    const isNew = newAlerts();
    expect(isNew(list(0, []))).toBe(false);
    expect(isNew(list(1, [row("AAAA", 1)]))).toBe(true);
    expect(isNew(list(1, [row("AAAA", 1)]))).toBe(false);
    expect(isNew(list(0, [], { run: RUN + 1 }))).toBe(false);
    expect(isNew(list(1, [row("AAAA", 1)], { run: RUN + 1 }))).toBe(true);
    expect(newAlerts()(list(3, [row("AAAA", 3)]))).toBe(false);
  });
});

describe("the live connection", () => {
  it("opens again after the browser gives up, not while it tries by itself, and not once nobody listens", async () => {
    const said: any[] = [];
    end = onScannerLive((m) => said.push(m));
    expect(streamOpenCount()).toBe(1);
    source().say("ready", { ok: true });
    source().say("scanner", { kept: true });
    expect(said).toEqual([{ missed: true }, { kept: true }]);
    source().drop(0);
    await tick(20_000);
    expect(streamOpenCount()).toBe(1);
    source().drop(2);
    await tick(4900);
    expect(streamOpenCount()).toBe(1);
    await tick(200);
    expect(streamOpenCount()).toBe(2);
    source().drop(2);
    end();
    await tick(20_000);
    expect(streamOpenCount()).toBe(2);
  });
});

describe("the scanner page", () => {
  const start = async () => {
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    end = () => view.stop();
    await tick(1);
    source().say("ready", { ok: true });
    await tick(600);
    return view;
  };
  const shown = () => [...host.querySelectorAll<HTMLElement>('[data-hod-panel-id="momentum"] tr.hod-row')].map((r) => /([A-D])\1{3}/.exec(r.textContent!)![0]);

  it("shows and rings a new alert the moment it comes, without asking, and keeps one row per symbol", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    expect(shown()).toEqual(["AAAA"]);
    expect(rings).toBe(0);
    const before = hodAsks();

    source().say("scanner", live("BBBB", 2));
    expect(shown()).toEqual(["BBBB", "AAAA"]);
    expect(rings).toBe(1);
    source().say("scanner", live("AAAA", 3));
    source().say("scanner", live("AAAA", 4));
    await tick(300);
    expect(shown()).toEqual(["AAAA", "BBBB"]);
    expect(hodAsks()).toBe(before);
    expect(host.querySelector(".hod-filters .hod-bar-right")!.textContent).toContain("3 syms · 4 alerts");

    const more = host.querySelector<HTMLButtonElement>("button.hod-pops-btn")!;
    expect(more.textContent).toContain("3");
    more.click();
    expect(host.querySelectorAll(".hod-pop-row")).toHaveLength(3);

    expect(rings).toBe(1);
    await tick(2800);
    expect(rings).toBe(2);
  });

  it("a tap on a row's AskJ neither opens the row nor holds back the next alert, and the button is there in its new row", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    const tap = () => host.querySelector<HTMLElement>('tr.hod-row .askj-tap[data-askj="AAAA"]')!;
    const drawer = host.querySelector<HTMLElement>(".hod-drawer")?.hidden;
    if (tap().dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }))) tap().focus();
    tap().click();
    await tick(50);
    expect(host.querySelector<HTMLElement>(".hod-drawer")?.hidden).toBe(drawer);
    source().say("scanner", live("BBBB", 2));
    expect(shown()).toEqual(["BBBB", "AAAA"]);
    expect(tap().textContent).toBe("AskJ");
  });

  it("a list that left before a live row, and lands after it, neither loses it nor rings again", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    let land!: (d: any) => void;
    answer = () => new Promise((r) => (land = r));
    await tick(5000);
    source().say("scanner", live("BBBB", 2));
    land(list(1, [row("AAAA", 1)]));
    await tick(4000);
    expect(shown()).toEqual(["BBBB", "AAAA"]);
    expect(rings).toBe(1);
  });

  it("a connection that drops and comes back gives what was missed once, with one ring", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    answer = 502;
    source().drop(2);
    await tick(5100);
    expect(sources).toHaveLength(2);
    answer = list(3, [row("AAAA", 1), row("BBBB", 2), row("CCCC", 3)]);
    const before = hodAsks();
    source().say("ready", { ok: true });
    await tick(300);
    expect(hodAsks()).toBe(before + 1);
    expect(shown()).toEqual(["CCCC", "BBBB", "AAAA"]);
    source().say("scanner", live("CCCC", 3));
    source().say("scanner", live("DDDD", 4));
    await tick(300);
    expect(shown()).toEqual(["DDDD", "CCCC", "BBBB", "AAAA"]);
    expect(host.querySelector("button.hod-pops-btn")).toBeNull();
    await tick(3000);
    expect(rings).toBe(2);
  });

  it("a page just left does not ring beside the one opened after it, nor finish a ring it had waiting", async () => {
    answer = list(1, [row("AAAA", 1)]);
    const left = await start();
    source().say("scanner", live("BBBB", 2));
    await tick(500);
    source().say("scanner", live("CCCC", 3));
    expect(rings).toBe(1);
    host.remove();
    host = document.createElement("div");
    document.body.append(host);
    answer = list(3, [row("AAAA", 1), row("BBBB", 2), row("CCCC", 3)]);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    end = () => {
      left.stop();
      view.stop();
    };
    await tick(3000);
    expect(rings).toBe(1);
    source().say("scanner", live("DDDD", 4));
    await tick(300);
    expect(rings).toBe(2);
  });

  it("asks at once when some were missed, and by itself every five seconds with no live connection", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    let before = hodAsks();
    answer = list(3, [row("AAAA", 1), row("BBBB", 2), row("CCCC", 3)]);
    source().say("scanner", live("CCCC", 3));
    await tick(300);
    expect(hodAsks()).toBe(before + 1);
    expect(shown()).toEqual(["CCCC", "BBBB", "AAAA"]);
    source().say("scanner", { missed: true });
    await tick(1);
    expect(hodAsks()).toBe(before + 2);
    source().drop(0);
    before = hodAsks();
    answer = list(4, [row("AAAA", 1), row("BBBB", 2), row("CCCC", 3), row("DDDD", 4)]);
    await tick(5000);
    expect(hodAsks()).toBe(before + 1);
    expect(shown()[0]).toBe("DDDD");
  });

  it("after a restart shows the new list alone and still rings", async () => {
    answer = list(40, [row("AAAA", 40)]);
    await start();
    answer = list(1, [row("BBBB", 1)], { run: RUN + 1 });
    source().say("scanner", { ...live("BBBB", 1), run: RUN + 1 });
    await tick(300);
    expect(shown()).toEqual(["BBBB"]);
    expect(rings).toBe(1);
  });

  it("holds the rows still under a pressed pointer, so the click lands", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    const pressed = host.querySelector('[data-hod-panel-id="momentum"] tr.hod-row')!;
    pressed.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    source().say("scanner", live("BBBB", 2));
    await tick(300);
    expect(pressed.isConnected).toBe(true);
    window.dispatchEvent(new Event("pointerup"));
    await tick(100);
    expect(shown()).toEqual(["BBBB", "AAAA"]);
  });

  it("while hidden takes nothing, and asks at once when seen again", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    answer = list(2, [row("AAAA", 1), row("BBBB", 2)]);
    source().say("scanner", live("BBBB", 2));
    await tick(20_000);
    expect(shown()).toEqual(["AAAA"]);
    delete (document as any).hidden;
    document.dispatchEvent(new Event("visibilitychange"));
    await tick(1);
    expect(shown()).toEqual(["BBBB", "AAAA"]);
    expect(rings).toBe(1);
  });

  it("a read that fails turns the light red until one lands: said once, the rows stay, and an empty list says why", async () => {
    said.length = 0;
    answer = 502;
    await start();
    const el = host.querySelector<HTMLElement>(".hod-bar-right .scan-light")!;
    expect([el.dataset.tone, said]).toEqual(["bad", []]);
    expect(host.querySelector(".hod-empty")!.textContent).toContain("Alerts could not be read: the store is busy");
    answer = list(1, [row("AAAA", 1)]);
    await tick(5000);
    expect([el.dataset.tone, shown()]).toEqual(["good", ["AAAA"]]);
    answer = 502;
    await tick(5000);
    expect([el.dataset.tone, shown()]).toEqual(["bad", ["AAAA"]]);
    expect(said.map((x) => x[0])).toEqual(["scanner.alerts-read"]);
    expect(host.querySelector(".hod-msg")!.textContent).toBe("");
    answer = list(1, [row("AAAA", 1)]);
    await tick(5000);
    expect(el.dataset.tone).toBe("good");
  });

  it("takes a hundred alerts in ten seconds with the strategies open: every one lands, they ring at most every three seconds, and the ⋯ stays open", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    const more = host.querySelector<HTMLButtonElement>(".hod-filters .more-btn")!;
    more.click();
    let painted = 0;
    const seen = new MutationObserver((all) => (painted += all.filter((m) => (m.target as HTMLElement).className === "hod-body" && m.addedNodes.length).length));
    seen.observe(host, { childList: true, subtree: true });
    for (let i = 0; i < 100; i++) {
      source().say("scanner", live("ABCD"[i % 4].repeat(4), i + 2));
      await tick(100);
    }
    await tick(300);
    seen.disconnect();
    expect(shown()).toEqual(["DDDD", "CCCC", "BBBB", "AAAA"]);
    expect(host.querySelector(".hod-card-head")!.textContent).toContain("4 symbols · 101 alerts");
    expect(rings).toBeLessThanOrEqual(4);
    expect(painted).toBeLessThanOrEqual(45);
    expect(more.getAttribute("aria-expanded")).toBe("true");
  });

  it("has the light in its header, the same one after the nav is drawn again", async () => {
    answer = list(1, [row("AAAA", 1)]);
    const view = await start();
    const el = host.querySelector<HTMLElement>(".hod-bar-right .scan-light")!;
    expect(el.dataset.tone).toBe("good");
    view.setTab("momentum");
    expect(host.querySelector(".scan-light")).toBe(el);
  });
});

describe("the light", () => {
  const at = (l: ScannerLight, secs = 0) => {
    const s = lightSays(l, NOW + secs * 1000);
    return [s.tone, s.words];
  };

  it("goes by the price's own time: green, amber, red", () => {
    const l = light({ data_at: NOW - 2000, read_at: NOW + 200_000 });
    expect(at(l)).toEqual(["good", "Live, 2 seconds behind"]);
    expect(at(l, -1)).toEqual(["good", "Live, 1 second behind"]);
    expect(at(l, -9)).toEqual(["good", "Live, 0 seconds behind"]);
    expect(at(l, 43)).toEqual(["warn", "Slow: last price 45 seconds ago"]);
    expect(at(l, 100)).toEqual(["warn", "Slow: last price 2 minutes ago"]);
    expect(at(l, 120)).toEqual(["bad", "No data since 9:59 am"]);
  });

  it("says when the scanner itself is late though prices come", () => {
    expect(at(light({ data_at: NOW, read_at: NOW - 75_000 }))).toEqual(["warn", "Slow: last full read 75 seconds ago"]);
  });

  it("says what the program found wrong with the scanner's own numbers", () => {
    const l = light({ data_at: NOW, read_at: NOW });
    const close = { tone: "warn" as const, words: "Yesterday's close looks wrong for 9 of 40 stocks, check their %" };
    const quiet = { tone: "bad" as const, words: "No new prices since 5:28 am" };
    expect(at({ ...l, faults: [] })[0]).toBe("good");
    expect(at({ ...l, faults: [close] })).toEqual(["warn", close.words]);
    expect(at({ ...l, faults: [close, quiet] })).toEqual(["bad", quiet.words]);
    expect(at({ ...l, on: false, faults: [quiet] })[0]).toBe("off");
  });

  it("says when no list of top movers answers any more though prices come", () => {
    const l = light({ data_at: NOW, read_at: NOW, movers_at: NOW - 299_000, movers_late_s: 300 });
    expect(at(l)[0]).toBe("good");
    expect(at({ ...l, movers_at: NOW - 360_000 })).toEqual(["warn", "Slow: the top movers lists last answered 6 minutes ago"]);
    // Last evening's answer is not late in the first minutes of a new day.
    expect(at({ ...l, movers_at: NOW - 9 * 3_600_000, opened_at: NOW - 60_000 })[0]).toBe("good");
    expect(at({ ...l, movers_at: null })[0]).toBe("good");
  });

  it("waits for the day's first price, and does not count yesterday's", () => {
    const opened = NOW - 60_000;
    const l = light({ opened_at: opened, data_at: opened - 8 * 3_600_000, read_at: null });
    expect(at(l)).toEqual(["warn", "Waiting for the first price"]);
    expect(at(l, 120)).toEqual(["bad", "No data since 9:59 am"]);
    expect(at(light({ data_at: null, read_at: null, started_at: NOW - 5000 }))).toEqual(["warn", "Waiting for the first price"]);
  });

  it("says closed, never red, out of hours, and turns by itself at the open and the close", () => {
    const shut = light({ open: false, opened_at: null, turns_at: NOW + 3_600_000, data_at: NOW - 50 * 3_600_000, read_at: null });
    expect(at(shut)).toEqual(["off", "Market closed"]);
    expect(at(shut, 3605)).toEqual(["warn", "Waiting for the first price"]);
    const open = light({ turns_at: NOW + 60_000, data_at: NOW });
    expect(at(open, 30)[0]).toBe("good");
    expect(at(open, 61)).toEqual(["off", "Market closed"]);
    expect(at(light({ on: false }))).toEqual(["off", "Scanner off"]);
  });

  it("turns amber then red when nothing more is heard, and opens its words on a tap", async () => {
    const l = healthLight();
    end = () => l.stop();
    host.append(l.el);
    expect(l.el.textContent).toContain("Not read yet");
    // The server's clock is an hour ahead of this one: the age is still the server's.
    const theirs = NOW + 3_600_000;
    hearLight({ light: light({ now: theirs, data_at: theirs - 2000, read_at: theirs }) });
    expect(l.el.dataset.tone).toBe("good");
    expect(l.el.querySelector("button")!.getAttribute("aria-label")).toBe("Scanner data: Live, 2 seconds behind");
    await tick(41_000);
    expect(l.el.dataset.tone).toBe("warn");
    await tick(80_000);
    expect(l.el.dataset.tone).toBe("bad");
    expect(l.el.querySelector("button")!.textContent).toBe("No data");
    l.el.querySelector("button")!.click();
    expect(l.el.classList.contains("open")).toBe(true);
    l.hold({ short: "Replay", words: "A saved file, not live" });
    expect(l.el.dataset.tone).toBe("off");
    l.hold(null);
    expect(l.el.dataset.tone).toBe("bad");
  });

  it("after a sleep gives the next answer a moment before it turns red", async () => {
    const l = healthLight();
    end = () => l.stop();
    hearLight({ light: light() });
    vi.setSystemTime(NOW + 3_600_000);
    await tick(2000);
    expect(l.el.dataset.tone).toBe("good");
    await tick(3000);
    expect(l.el.dataset.tone).toBe("bad");
  });
});

describe("the phone's Scan tab", () => {
  const start = async () => {
    end = scanView(host, { trade: () => {}, go: () => {} } as any) as any;
    await tick(1);
    source().say("ready", { ok: true });
    await tick(300);
  };
  const shown = () => [...host.querySelectorAll<HTMLElement>(".scan-item")].map((r) => r.dataset.row);

  it("shows a live alert at once, one row per stock, with the light by the page's name", async () => {
    answer = list(1, [row("AAAA", 1)]);
    await start();
    expect(shown()).toEqual(["AAAA"]);
    expect(host.querySelector<HTMLElement>(".scan-head .scan-light")!.dataset.tone).toBe("good");
    const before = hodAsks();
    source().say("scanner", live("AAAA", 2));
    await tick(300);
    expect(shown()).toEqual(["AAAA"]);
    expect(host.querySelector(".scan-item")!.textContent).toContain("×2");
    expect(hodAsks()).toBe(before);

    answer = list(4, [row("AAAA", 1), row("AAAA", 2), row("AAAA", 3), row("AAAA", 4)]);
    source().drop(2);
    await tick(5100);
    source().say("ready", { ok: true });
    source().say("scanner", live("AAAA", 4));
    await tick(300);
    expect(host.querySelector(".scan-item")!.textContent).toContain("×4");
    expect(rings).toBe(0);
  });

  it("with the market closed keeps the light's word, and says it when a read failed", async () => {
    answer = list(1, [row("AAAA", 1)], { updated_at: new Date(NOW - 3_600_000).toISOString(), light: light({ open: false, turns_at: NOW + 3_600_000 }) });
    await start();
    const head = host.querySelector<HTMLElement>(".scan-head")!;
    expect(head.querySelector<HTMLElement>(".scan-light")!.textContent).toContain("Closed");
    expect(head.querySelector(".scan-at")!.className).toContain("is-late");
    expect(head.querySelector(".scan-at")!.classList.contains("is-failed")).toBe(false);
    answer = 503;
    await tick(5100);
    expect(head.querySelector(".scan-at")!.classList.contains("is-failed")).toBe(true);
    expect(head.querySelector<HTMLElement>(".scan-light")!.dataset.tone).toBe("off");
  });

  /** My list of one stock. Its prices wait for `hold` when there is one. */
  let hold: Promise<void> | null = null;
  const mine = () => {
    hold = null;
    localStorage.setItem("phone.scan.list", "mine");
    answer = list(1, [row("AAAA", 1)]);
    const others: Record<string, any> = {
      "/api/watchlists": { lists: [{ id: 1, name: "Mine", items: [{ symbol: "AAAA", kind: "stock" }] }] },
      "/api/quotes": { quotes: { AAAA: { shown: 5.1, change_pct: 3, read_at: new Date(NOW).toISOString() } }, schwab: null },
    };
    const hod = globalThis.fetch;
    vi.stubGlobal("fetch", async (url: string) => {
      const o = others[url.split("?")[0]];
      if (!o) return hod(url);
      asks.push(url);
      if (url.startsWith("/api/quotes")) await hold;
      return new Response(JSON.stringify(o), { status: 200 });
    });
  };
  const quotes = () => asks.filter((u) => u.startsWith("/api/quotes")).length;
  const three = () => list(3, [row("AAAA", 1), row("AAAA", 2), row("AAAA", 3)]);

  it("My list catches up on alerts without asking the broker for prices again", async () => {
    mine();
    await start();
    expect(quotes()).toBe(1);
    answer = three();
    source().say("scanner", live("AAAA", 3));
    await tick(300);
    expect(host.querySelector(".scan-item")!.textContent).toContain("×3");
    expect(quotes()).toBe(1);
  });

  it("My list catches up on a gap told before its first read was in", async () => {
    mine();
    let go!: () => void;
    hold = new Promise((r) => (go = r));
    await start();
    expect(shown()).toEqual([]);
    answer = three();
    go();
    await tick(300);
    expect(host.querySelector(".scan-item")!.textContent).toContain("×3");
    expect(quotes()).toBe(1);
  });

  it("My list keeps what a gap missed when a whole read that left before it lands first", async () => {
    mine();
    await start();
    let go!: () => void;
    hold = new Promise((r) => (go = r));
    await tick(15_000);
    expect(quotes()).toBe(2);
    let land!: (d: any) => void;
    answer = () => new Promise((r) => (land = r));
    source().say("scanner", { missed: true });
    go();
    await tick(300);
    land(three());
    await tick(300);
    expect(host.querySelector(".scan-item")!.textContent).toContain("×3");
    expect(quotes()).toBe(2);
  });
});
