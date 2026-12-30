import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, TODAY, fakeTimers, pinClock, reset, server, session } from "./schwabstub";
import { chartClock } from "../src/chart";
import { chartPanel } from "../src/pages/workspace";

afterEach(reset);

const ny = (h: number, m: number, s = 0, day = 1) => Date.UTC(2026, 11, day, h + 5, m, s);

function ones(behind: () => number | null) {
  const late = behind();
  if (late === null) return { bars: [], problem: "IBKR refused these bars", read_at_utc: new Date(chartClock.now()).toISOString() };
  const read = Math.min(chartClock.now(), ny(16, 0));
  const from = Date.UTC(2026, 11, 1, 9, 30) / 1000;
  const n = Math.floor((read / 1000 - late * 60 - 5 * 3600 - from) / 60);
  return { bars: session(n, 60), src: "made-up 1m", read_at_utc: new Date(chartClock.now()).toISOString(), session: TODAY, source: "ibkr" };
}

const OUT = " Schwab is signed out: sign in on Setup for real-time.";
const ON_TIME = `IBKR bars, measured on time: IBKR's last bar is 1 minute old.${OUT}`;
const USUAL = `IBKR bars: this account's are about 15 minutes late.${OUT}`;
const USUAL_BOX = "The chart is about 15 minutes late: the live price may differ.";

async function open(at: number, behind: () => number | null) {
  fakeTimers();
  pinClock(at);
  server({ status: () => ({ ...SAFE, signed_in: false }), bars: (s) => (s === "1m" ? ones(behind) : undefined) });
  const panel = await chartPanel({ symbol: "SCHX", state: { range: "1D", size: "1m" }, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
  document.body.append(panel.el);
  await panel.show("SCHX");
  await vi.advanceTimersByTimeAsync(50);
  const line = panel.el.querySelector(".cv-src-line") as HTMLElement;
  const box = panel.el.querySelector("aside.obox .ob-late") as HTMLElement;
  return {
    panel,
    line: () => (line.hidden ? null : [...line.childNodes].filter((n) => !(n as Element).classList?.contains("hint")).map((n) => n.textContent).join("")),
    box: () => (box.hidden ? null : box.textContent),
    until: async (to: number, ms = 60_000) => {
      pinClock(to);
      await vi.advanceTimersByTimeAsync(ms);
    },
  };
}

describe("a measured on time never outlives what it measured", () => {
  it("a feed that turns delayed: the next minute's reading says it at once (the newest decides)", async () => {
    let behind = 0;
    const c = await open(ny(11, 0), () => behind);
    expect(c.line()).toBe(ON_TIME);
    expect(c.box()).toBeNull();
    behind = 15;
    await c.until(ny(11, 1));
    expect(c.line()).toBe(`IBKR bars, about 15 minutes late (measured: IBKR's last bar is 15 minutes old).${OUT}`);
    expect(c.box()).toBe("The chart is about 15 minutes late (measured): the live price may differ.");
    behind = 0;
    await c.until(ny(11, 2));
    expect(c.line()).toBe(ON_TIME);
    expect(c.box()).toBeNull();
    c.panel.stop();
  });

  it("a chart left open across the close, overnight and into the next premarket: back to the usual words", async () => {
    const c = await open(ny(15, 59), () => 0);
    expect(c.line()).toBe(ON_TIME);
    await c.until(ny(16, 0, 30), 15_000);
    expect(c.line()).toBe(USUAL);
    expect(c.box()).toBe(USUAL_BOX);
    await c.until(ny(16, 30));
    expect(c.line()).toBe(USUAL);
    await c.until(ny(3, 0, 0, 2));
    expect(c.line()).toBe(USUAL);
    expect(c.box()).toBe(USUAL_BOX);
    await c.until(ny(8, 0, 0, 2));
    expect(c.line()).toBe(USUAL);
    expect(c.box()).toBe(USUAL_BOX);
    c.panel.stop();
  });

  it("a reading counts only while it is surely under 2 minutes old (the server's 45-second keeping counted), in the session too", async () => {
    let behind: number | null = 0;
    const c = await open(ny(11, 0), () => behind);
    expect(c.line()).toBe(ON_TIME);
    behind = null;
    await c.until(ny(11, 1, 10), 5_000);
    expect(c.line()).toBe(ON_TIME);
    await c.until(ny(11, 1, 16), 5_000);
    expect(c.line()).toBe(USUAL);
    expect(c.box()).toBe(USUAL_BOX);
    c.panel.stop();
  });

  it("a feed read each minute stays measured: the tighter bound does not make the line flicker between reads", async () => {
    const c = await open(ny(11, 0), () => 0);
    for (let s = 5; s <= 180; s += 5) {
      await c.until(ny(11, 0, s), 5_000);
      expect(c.line(), `at 11:00 + ${s} s`).toBe(ON_TIME);
    }
    c.panel.stop();
  });

  it("a reading heard before this device's clock jumped (it slept, or was set) no longer counts", async () => {
    const c = await open(ny(11, 0), () => 0);
    expect(c.line()).toBe(ON_TIME);
    chartClock.now = () => ny(11, 0, 10);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(c.line()).toBe(USUAL);
    expect(c.box()).toBe(USUAL_BOX);
    c.panel.stop();
  });

  it("a hidden tab shown again: the old reading no longer counts until a new one is read", async () => {
    const c = await open(ny(11, 0), () => 0);
    expect(c.line()).toBe(ON_TIME);
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    pinClock(ny(11, 5));
    delete (document as any).hidden;
    document.dispatchEvent(new Event("visibilitychange"));
    expect(c.line()).toBe(USUAL);
    expect(c.box()).toBe(USUAL_BOX);
    await c.until(ny(11, 6));
    expect(c.line()).toBe(ON_TIME);
    expect(c.box()).toBeNull();
    c.panel.stop();
  });
});
