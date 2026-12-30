import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, chartNow, fakeTimers, mount, reset, server } from "./schwabstub";
import { saveHaltLinesOn } from "../src/haltlines";

let ends: (() => void)[] = [];
afterEach(() => {
  ends.splice(0).forEach((f) => f());
  saveHaltLinesOn(true);
  reset();
});

const line = (over: Record<string, unknown> = {}) => ({ up: "38.50", down: "31.50", src: "official", at: "2026-12-23T15:04:05Z", pct: 10, halted: false, ...over });
/** The made-up chart shows 30 to 40: 38.50 is 45 px down. */
async function open(symbol: string, x: unknown, over: Record<string, unknown> = {}) {
  fakeTimers();
  server();
  const inner = globalThis.fetch;
  const asked: string[] = [];
  const now = { x, over };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    if (!String(path).startsWith("/api/haltlines")) return inner(path, init);
    asked.push(String(path));
    return new Response(JSON.stringify({ open: true, words: null, lines: now.x ? { [symbol]: now.x } : {}, none: {}, ...now.over }), { status: 200 });
  });
  const { v, host } = mount(SAFE);
  ends.push(() => v.dispose());
  await v.show(symbol);
  await vi.advanceTimersByTimeAsync(3_000);
  const marks = () => [...host.querySelectorAll<HTMLElement>(".cv-mark.halt")];
  const edges = () => [...host.querySelectorAll<HTMLButtonElement>(".cv-edge")];
  const words = () => marks().map((e) => `${e.querySelector(".cv-mark-words")!.textContent}${e.hidden ? " (off)" : ` @${e.style.top}`}`);
  return { v, host, asked, marks, edges, words, now };
}

describe("a chart's halt lines", () => {
  it("are two marks at their prices, with their words by the scale and their source on a tap", async () => {
    const c = await open("AAAA", line());
    expect(c.words()).toEqual(["HALT 38.50 @45px", "HALT 31.50 @255px"]);
    expect(c.edges()).toEqual([]);
    const label = c.marks()[0].querySelector<HTMLElement>(".cv-mark-label")!;
    expect(label.dataset.src).toContain("The official halt lines");
    // Nothing to drag, and no × that could be taken for an order's.
    expect(label.classList.contains("drag")).toBe(false);
    expect([...c.marks()[0].querySelectorAll<HTMLElement>("button")].every((b) => b.hidden)).toBe(true);
  });

  it("say about where they are worked out", async () => {
    const c = await open("BBBB", line({ src: "worked out" }));
    expect(c.words()[0]).toContain("HALT about 38.50");
  });

  it("are one mark for a stock with no lower line", async () => {
    const c = await open("JJJJ", line({ down: null }));
    expect(c.words()).toEqual(["HALT 38.50 @45px"]);
  });

  it("out of sight stand at the edge with an arrow, below any stop said there, and a tap brings one in", async () => {
    const c = await open("CCCC", line({ up: "44.00", down: "20.00" }));
    expect(c.edges().map((e) => [e.textContent, e.className]).sort()).toEqual([["↑ HALT 44.00", "cv-edge halt"], ["↓ HALT 20.00", "cv-edge halt"]]);
    const up = c.edges().find((e) => e.textContent!.startsWith("↑"))!;
    const alone = up.style.top;
    c.v.setMarks([{ key: "s", price: 47, words: "", kind: "exit", edge: { name: "Target 47.00" } }]);
    const at = Object.fromEntries(c.edges().map((e) => [e.textContent, e.style.top]));
    expect(at["Target 47.00 above"]).toBe(alone);
    expect(parseFloat(at["↑ HALT 44.00"])).toBeGreaterThan(parseFloat(alone));
    // Until it is tapped the candles alone set the scale.
    const candles = chartNow().series[0];
    expect(candles.opts.autoscaleInfoProvider).toBeUndefined();
    up.click();
    expect(candles.opts.autoscaleInfoProvider(() => ({ priceRange: { minValue: 30, maxValue: 40 } })).priceRange).toEqual({ minValue: 30, maxValue: 44 });
  });

  it("move no order's label", async () => {
    const c = await open("DDDD", null);
    const look = { line: "red", back: "black", text: "red" };
    c.v.setMarks([{ key: "s", price: 38.45, words: "Stop", kind: "exit", look }]);
    const stop = () => (c.host.querySelector('.cv-mark[data-key="s"] .cv-mark-label') as HTMLElement).style.marginTop;
    const was = stop();
    c.now.x = line();
    vi.spyOn(performance, "now").mockReturnValue(performance.now() + 6_000);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(c.marks()).toHaveLength(2);
    expect(stop()).toBe(was);
    vi.restoreAllMocks();
  });

  it("are dimmed while the stock is halted, and not drawn outside trading hours", async () => {
    const c = await open("EEEE", line({ halted: true }));
    expect(c.marks().map((e) => e.dataset.tone)).toEqual(["dim", "dim"]);
    const shut = await open("FFFF", line(), { open: false, words: "No halt lines before 9:30 am." });
    expect(shut.marks()).toEqual([]);
  });

  it("go at once with the switch, and with another symbol", async () => {
    const c = await open("GGGG", line());
    saveHaltLinesOn(false);
    expect(c.marks()).toEqual([]);
    saveHaltLinesOn(true);
    expect(c.marks()).toHaveLength(2);
    void c.v.show("HHHH");
    expect(c.marks()).toEqual([]);
  });

  it("are not asked for while the switch is off", async () => {
    saveHaltLinesOn(false);
    const c = await open("IIII", line());
    expect(c.asked).toEqual([]);
  });
});
