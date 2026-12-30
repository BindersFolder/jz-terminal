import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, reset, server, session } from "./schwabstub";
import { chartPanel } from "../src/pages/workspace";

afterEach(reset);

const STEP: Record<string, number> = { "1m": 60, "5m": 300, "15m": 900, "30m": 1800, "1h": 3600, "4h": 14400 };

function feed(size: string, late: number, readAt = "2026-12-01T15:56:00Z") {
  const from = Date.UTC(2026, 11, 1, 9, 30) / 1000;
  const until = Date.UTC(2026, 11, 1, 10, 56) / 1000 - late * 60;
  const step = STEP[size];
  const n = Math.floor((until - from) / step) + 1;
  return { bars: session((n * step) / 60, step), src: `made-up ${size}`, read_at_utc: readAt, source: "ibkr" };
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function open(range: string, size: string, late: number, readAt?: string) {
  server({ status: () => ({ ...SAFE, signed_in: false }), bars: (s) => (s === "1d" ? undefined : feed(s, late, readAt)) });
  const panel = await chartPanel({ symbol: "SCHX", state: { range, size } as object, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
  document.body.append(panel.el);
  await panel.show("SCHX");
  await settle();
  const line = panel.el.querySelector(".cv-src-line") as HTMLElement;
  const box = panel.el.querySelector("aside.obox .ob-late") as HTMLElement;
  return {
    panel,
    line: () => (line.hidden ? null : [...line.childNodes].filter((n) => !(n as Element).classList?.contains("hint")).map((n) => n.textContent).join("")),
    amber: () => !line.hidden && !line.classList.contains("ok"),
    box: () => (box.hidden ? null : box.textContent),
  };
}

const OUT = " Schwab is signed out: sign in on Setup for real-time.";
const USUAL = `IBKR bars: this account's are about 15 minutes late.${OUT}`;
const USUAL_BOX = "The chart is about 15 minutes late: the live price may differ.";

describe("IBKR's late bars on every bar size", () => {
  for (const [range, size] of [["1D", "5m"], ["1D", "15m"], ["1M", "30m"], ["1M", "1h"], ["3M", "4h"]])
    for (const late of [15, 0])
      it(`${size} bars (${range}), IBKR ${late} minutes behind, read in the session: the usual 15 minutes on the chart and in the box`, async () => {
        const c = await open(range, size, late);
        expect(c.panel.state().size).toBe(size);
        expect(c.line()).toBe(USUAL);
        expect(c.amber()).toBe(true);
        expect(c.box()).toBe(USUAL_BOX);
        c.panel.stop();
      });

  it("1-minute bars 14 minutes behind: measured, and said as measured on the chart and in the box", async () => {
    const c = await open("1D", "1m", 15);
    expect(c.line()).toBe(`IBKR bars, about 14 minutes late (measured: IBKR's last bar is 14 minutes old).${OUT}`);
    expect(c.amber()).toBe(true);
    expect(c.box()).toBe("The chart is about 14 minutes late (measured): the live price may differ.");
    c.panel.stop();
  });

  it("1-minute bars on time: the amber line and the box's line go; the chart says how it knows", async () => {
    const c = await open("1D", "1m", 0);
    expect(c.line()).toBe(`IBKR bars, measured on time: IBKR's last bar is 1 minute old.${OUT}`);
    expect(c.amber()).toBe(false);
    expect(c.box()).toBeNull();
    c.panel.stop();
  });

  it("1-minute bars read after the close measure nothing: the usual 15 minutes", async () => {
    const c = await open("1D", "1m", 0, "2026-12-01T21:30:00Z");
    expect(c.line()).toBe(USUAL);
    expect(c.box()).toBe(USUAL_BOX);
    c.panel.stop();
  });
});
