import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, TODAY, bars, fakeTimers, mount, pinClock, reset, server, session } from "./schwabstub";
import { QUIET_WORDS, chartClock, serverClock } from "../src/chart";
import { gatewayQuiet } from "../src/chartdata";
import { pickIn } from "./chartpick";

afterEach(reset);

const ny = (h: number, m: number) => Date.UTC(2026, 11, 1, h + 5, m);
const lineText = (host: Element) => {
  const l = host.querySelector(".cv-src-line") as HTMLElement;
  return l.hidden ? "" : [...l.childNodes].filter((n) => !(n as Element).classList?.contains("hint")).map((n) => n.textContent).join("");
};
const ibkrBars = (calls: string[]) => bars(calls).filter((c) => !c.includes("source=schwab"));

describe("the quiet window, as the server's calendar has it", () => {
  it("8:20 to 9:35 on a trading day, by the server's word on today's session", () => {
    const at = (h: number, m: number) => new Date(ny(h, m));
    expect(gatewayQuiet(at(8, 19), TODAY)).toBe(false);
    expect(gatewayQuiet(at(8, 20), TODAY)).toBe(true);
    expect(gatewayQuiet(at(9, 34), TODAY)).toBe(true);
    expect(gatewayQuiet(at(9, 35), TODAY)).toBe(false);
    expect(gatewayQuiet(at(8, 30), { ...TODAY, trading: false })).toBe(false);
    expect(gatewayQuiet(at(8, 30))).toBe(true);
    expect(gatewayQuiet(new Date(Date.UTC(2026, 11, 5, 13, 30)))).toBe(false);
  });
});

describe("no IBKR bars read started in the quiet window by a fall-back or a sign-out", () => {
  it("Schwab's bars fail at 8:30: no IBKR read, said, Schwab asked each minute; IBKR's bars after 9:35", async () => {
    fakeTimers();
    pinClock(ny(8, 30));
    const calls = server({ bars: (_s, u) => (u.searchParams.get("source") === "schwab" ? { problem: "Schwab answered 500" } : undefined) });
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(ibkrBars(calls)).toEqual([]);
    expect(lineText(host)).toBe(
      `${QUIET_WORDS} Schwab's bars could not be read: Schwab answered 500. Schwab is asked again each minute; IBKR's bars come at 9:35 if Schwab has not answered. SCHWAB`,
    );
    expect(host.querySelector(".chart-empty")?.textContent).toBe(QUIET_WORDS);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(bars(calls).filter((c) => c.includes("source=schwab")).length).toBe(2);
    expect(ibkrBars(calls)).toEqual([]);
    pinClock(ny(9, 36));
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ibkrBars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20Y"]);
    expect(v.source()).toBe("ibkr");
    expect(lineText(host)).toContain("IBKR bars: this account's are about 15 minutes late.");
    v.dispose();
  });

  it("a sign-out seen at 8:40 on a SCHWAB chart: no IBKR read until 9:35", async () => {
    fakeTimers();
    pinClock(ny(8, 40));
    server();
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("schwab");
    const calls = server({ status: () => ({ ...SAFE, signed_in: false, words: "Schwab is signed out: sign in on Setup" }) });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ibkrBars(calls)).toEqual([]);
    expect(lineText(host)).toBe(`${QUIET_WORDS} Schwab is signed out: sign in on Setup. Schwab is asked again each minute; IBKR's bars come at 9:35 if Schwab has not answered. `);
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    expect(ibkrBars(calls)).toEqual([]);
    pinClock(ny(9, 38));
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ibkrBars(calls)).toEqual([]);
    pinClock(ny(9, 39));
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ibkrBars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20Y"]);
    expect(v.source()).toBe("ibkr");
    v.dispose();
  });

  it("in the window a chart opened signed out, and IBKR picked from the menu, still read: those are asked for", async () => {
    fakeTimers();
    pinClock(ny(8, 45));
    const calls = server();
    const a = mount({ ...SAFE, signed_in: false });
    await a.v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(ibkrBars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20Y"]);
    a.v.dispose();
    const more = server();
    const b = mount(SAFE);
    await b.v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    pickIn(b.host, "source", "IBKR");
    await vi.advanceTimersByTimeAsync(50);
    expect(ibkrBars(more)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20Y"]);
    b.v.dispose();
  });
});

describe("the quiet window is judged by the server's clock, not this device's", () => {
  const failing = (serverAt: () => number) => (_s: string, u: URL) =>
    u.searchParams.get("source") === "schwab" ? { problem: "Schwab answered 500", read_at_utc: new Date(serverAt()).toISOString() } : { bars: [{ time: "2026-11-30", open: 1, high: 2, low: 1, close: 2 }], src: "made-up", read_at_utc: new Date(serverAt()).toISOString() };

  it("this device 20 minutes slow (8:05 here, 8:25 at the server): a fall-back reads no IBKR bars", async () => {
    fakeTimers();
    pinClock(ny(8, 5));
    const calls = server({ bars: failing(() => ny(8, 25)) });
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(ibkrBars(calls)).toEqual([]);
    expect(lineText(host)).toContain(QUIET_WORDS);
    v.dispose();
  });

  it("this device 20 minutes fast (8:30 here, 8:10 at the server): the fall-back reads IBKR's bars at once", async () => {
    fakeTimers();
    pinClock(ny(8, 30));
    const calls = server({ bars: failing(() => ny(8, 10)) });
    const { v } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(ibkrBars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20Y"]);
    expect(v.source()).toBe("ibkr");
    v.dispose();
  });

  it("the clock: what was heard before this device's clock was set is dropped, so a clock set forward never runs the page ahead", () => {
    let dev = ny(9, 0);
    let mono = 0;
    const c = serverClock(() => dev, () => mono);
    c.hear(ny(9, 20));
    expect(c.now()).toBe(ny(9, 20));
    dev += 20 * 60_000;
    expect(c.now()).toBe(ny(9, 20));
    dev += 10 * 60_000;
    mono += 10 * 60_000;
    expect(c.now()).toBe(ny(9, 30));
    const d = serverClock(() => dev, () => mono);
    d.hear(dev + 60_000);
    dev += 6 * 60_000;
    mono += 6 * 60_000;
    expect(d.now()).toBe(dev + 60_000);
  });

  it("overnight on IBKR, signed out: this device's clock set 20 minutes forward does not bring the minute's read before 9:35", async () => {
    fakeTimers();
    let server_ = ny(9, 0);
    pinClock(ny(8, 40));
    const calls = server({ bars: (s) => ({ bars: session(85, 300), src: `made-up ${s}`, read_at_utc: new Date(server_).toISOString(), session: TODAY }) });
    const { v } = mount({ ...SAFE, signed_in: false }, { range: "1D", size: "5m" });
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    const n = ibkrBars(calls).length;
    chartClock.now = () => ny(9, 25);
    chartClock.mono = () => ny(9, 5);
    server_ = ny(9, 25);
    await vi.advanceTimersByTimeAsync(3 * 60_000);
    expect(ibkrBars(calls).length).toBe(n);
    chartClock.now = () => ny(9, 36);
    chartClock.mono = () => ny(9, 16);
    server_ = ny(9, 36);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ibkrBars(calls).length).toBe(n + 1);
    v.dispose();
  });

  it("this device 20 minutes fast, asleep overnight (a jump of its clock): the minute's read waits for 9:35 by the server's clock too", async () => {
    fakeTimers();
    let server_ = ny(8, 10);
    pinClock(ny(8, 30));
    const calls = server({ bars: (s) => ({ bars: session(85, 300), src: `made-up ${s}`, read_at_utc: new Date(server_).toISOString(), session: TODAY }) });
    const { v } = mount({ ...SAFE, signed_in: false }, { range: "1D", size: "5m" });
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    const n = ibkrBars(calls).length;
    chartClock.now = () => ny(9, 40);
    chartClock.mono = () => ny(8, 30);
    server_ = ny(9, 20);
    await vi.advanceTimersByTimeAsync(3 * 60_000);
    expect(ibkrBars(calls).length).toBe(n);
    chartClock.now = () => ny(9, 56);
    chartClock.mono = () => ny(8, 46);
    server_ = ny(9, 36);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ibkrBars(calls).length).toBe(n + 1);
    v.dispose();
  });

  it("the minute's read: 11:00 here but 9:25 at the server is the quiet window: no read until the server's 9:35", async () => {
    fakeTimers();
    let server_ = ny(9, 25);
    pinClock(ny(11, 0));
    const calls = server({ bars: (s) => ({ bars: session(85, 300), src: `made-up ${s}`, read_at_utc: new Date(server_).toISOString(), session: TODAY }) });
    const { v } = mount({ ...SAFE, signed_in: false }, { range: "1D", size: "5m" });
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    const n = ibkrBars(calls).length;
    await vi.advanceTimersByTimeAsync(3 * 60_000);
    expect(ibkrBars(calls).length).toBe(n);
    server_ = ny(9, 36);
    await v.show("SCHB");
    await vi.advanceTimersByTimeAsync(50);
    const m = ibkrBars(calls).length;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ibkrBars(calls).length).toBe(m + 1);
    v.dispose();
  });
});
