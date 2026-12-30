import { afterEach, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { chartNow, mount, reset, server, session } from "./schwabstub";
import { chartView, TYPES } from "../src/chart";
import { cleanState } from "../src/layouts";
import { volumeCandle, volumeCandles, volumeWidths } from "../src/volcandles";
import { chartParams, chartStateOf } from "../src/windows";

afterEach(() => {
  vi.restoreAllMocks();
  reset();
});

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};
const main = () => chartNow().series[0];

it("climbs with volume, keeps the quiet close to their neighbours, and leaves the full slot to the spike", () => {
  const w = volumeWidths([0, 1, 10, 20, 30, 40, 50, 60, 70, 80, 90, 180, 1000]);
  expect([...w].sort((a, b) => a - b)).toEqual(w);
  expect(new Set(w).size).toBe(w.length);
  expect(w[0]).toBeGreaterThan(0.65);
  expect(w[w.length - 1]).toBe(1);
  expect(w[w.length - 2]).toBeLessThan(0.92);
  expect(volumeWidths([0, 0, 0])).toEqual([0.8, 0.8, 0.8]);
  expect(volumeWidths([5, 5, 5]).every((x) => x === 0.84)).toBe(true);
});

it("draws a wide body for much volume, a narrower one for little, and always more than the wick", () => {
  const view = volumeCandles();
  const c = (time: number, volume: number) => ({ x: time * 20, time, barColor: "#0f0", originalData: volumeCandle({ time, open: 10, high: 12, low: 9, close: 11, volume }, "#0f0", "#f00") });
  const drawn: number[][] = [];
  const context = { fillStyle: "", fillRect: (...r: number[]) => drawn.push(r) };
  const draw = (v: typeof view, barSpacing: number) => {
    drawn.length = 0;
    v.update({ bars: [c(1, 100), c(2, 50), c(3, 0), ...[4, 5, 6, 7, 8, 9].map((k) => c(k, 90))], visibleRange: { from: 0, to: 9 }, barSpacing } as never, {} as never);
    v.renderer().draw({ useBitmapCoordinateSpace: (f: (s: unknown) => void) => f({ context, horizontalPixelRatio: 1, verticalPixelRatio: 1 }) } as never, ((p: number) => 100 - p) as never, false);
  };
  draw(view, 20);
  const [much, half, none] = [drawn[2][2], drawn[5][2], drawn[8][2]];
  expect(much).toBeGreaterThan(half);
  expect(half).toBeGreaterThan(none);
  expect(none).toBeGreaterThanOrEqual(13);
  expect(much).toBe(19);
  for (const w of [much, half, none]) expect(w % 2).toBe(1);
  draw(view, 4);
  expect(drawn[8][2]).toBe(3);
});

it("is a chart type of its own, beside the candles, with each candle's volume", async () => {
  expect(TYPES.map(([k]) => k)).toContain("volcandles");
  server();
  const { v } = mount(undefined, { range: "1D", size: "1m", type: "volcandles" } as never);
  await v.show("SPY");
  await settle();
  const b = session(85, 300)[0] as { volume: number };
  expect(main().kind).toBe("custom");
  expect(main().data[0]).toMatchObject({ volume: b.volume });
  expect(v.state().type).toBe("volcandles");
});

it("a pick stays on this device, in an address and in a layout", async () => {
  server();
  localStorage.setItem("chart.type", JSON.stringify("volcandles"));
  const v = chartView({});
  document.body.append(v.el);
  expect(v.state().type).toBe("volcandles");
  const q = new URLSearchParams(Object.entries(chartParams(v.state())).filter((e): e is [string, string] => e[1] !== null));
  expect(chartStateOf(q).type).toBe("volcandles");
  expect(cleanState("chart", { type: "volcandles" })).toMatchObject({ type: "volcandles" });
});

it("the Indicators search finds it by candle or volume, and one click turns it on and off", async () => {
  server();
  const { v, host } = mount(undefined, { range: "1D", size: "1m" });
  await v.show("SPY");
  await settle();
  [...host.querySelectorAll("button")].find((b) => b.textContent!.startsWith("Indicators"))!.click();
  const find = (q: string) => {
    const input = document.querySelector<HTMLInputElement>("input[placeholder^=Search]")!;
    input.value = q;
    input.dispatchEvent(new Event("input", { bubbles: true }));
    return [...document.querySelectorAll<HTMLButtonElement>(".qt-ind-pick")].find((b) => b.textContent === "Volume candles");
  };
  expect(find("")).toBeUndefined();
  expect(find("volume")).toBeDefined();
  find("candle")!.click();
  expect(v.state().type).toBe("volcandles");
  expect(find("candle")!.getAttribute("aria-checked")).toBe("true");
  find("candle")!.click();
  expect(v.state().type).toBe("candles");
});
