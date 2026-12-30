import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, fakeTimers, mount, reset, server } from "./schwabstub";
import { st } from "./chartlibstub";
import { labelSlots, type MarkHands, type PriceMark } from "../src/chart";

afterEach(reset);

const mark = (over: Partial<PriceMark> = {}): PriceMark => ({ key: "a", price: 35, words: "A 35.00", badge: "S: 0/5", kind: "working-sell", drag: true, cancel: true, ...over });
const own = (over: Partial<PriceMark> = {}): PriceMark => mark({ key: "x", words: "Stop 35.00", badge: "LIVE", kind: "exit", cancel: false, look: { line: "#ff4fd8", back: "#300628", text: "#fff" }, ...over });
const yOf = (price: number) => (40 - price) * 30;

async function chart() {
  fakeTimers();
  server();
  const { v, host } = mount(SAFE);
  await v.show("SCHX");
  await vi.advanceTimersByTimeAsync(50);
  const heard: string[] = [];
  v.onMarkDrag((k, p) => heard.push(`${k} ${p.toFixed(2)}`));
  v.onMarkDragEdge((k, e) => heard.push(`${k} ${e}`));
  const line = (key: string) => host.querySelector(`.cv-mark[data-key="${key}"]`) as HTMLElement;
  const label = (key: string) => line(key).querySelector(".cv-mark-label") as HTMLElement;
  const tag = (key: string) => line(key).querySelector(".cv-mark-tag") as HTMLElement;
  return { v, host, heard, line, label, tag };
}
/** A pointer's event; with no id or type it is the plain mouse event the other tests send. */
function point(el: HTMLElement, type: string, y: number, over: Record<string, unknown> = {}) {
  const e = new MouseEvent(type, { bubbles: true, cancelable: true, clientY: y });
  for (const [k, x] of Object.entries(over)) Object.defineProperty(e, k, { value: x });
  el.dispatchEvent(e);
  return e;
}
const layerOn = (v: any, heard: string[], name = "own") => {
  const hands: MarkHands = { drag: (k, p) => heard.push(`${name}:${k} ${p.toFixed(2)}`), edge: (k, e) => heard.push(`${name}:${k} ${e}`) };
  return v.markLayer(hands);
};
const esc = () => {
  const e = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
  document.body.dispatchEvent(e);
  return e;
};

describe("a drag that is cut off is no drop", () => {
  const KINDS: PriceMark["kind"][] = ["order", "working", "working-buy", "working-sell", "stop-loss", "take-profit", "trail-stop", "exit"];
  const ENDS: [string, (el: HTMLElement) => void][] = [
    ["an interrupted touch", (el) => point(el, "pointercancel", yOf(36))],
    ["a pointer lost", (el) => point(el, "lostpointercapture", yOf(36))],
    ["Esc", () => esc()],
  ];
  it.each(KINDS.flatMap((k) => ENDS.map(([n, f]) => [k, n, f] as const)))("%s line, %s", async (kind, _n, end) => {
    const t = await chart();
    t.v.setMarks([mark({ kind })]);
    for (const el of [t.tag("a"), t.label("a")]) {
      t.heard.length = 0;
      point(el, "pointerdown", yOf(35));
      point(el, "pointermove", yOf(36));
      end(el);
      expect(t.heard).toEqual(["a start", "a 36.00", "a cut"]);
      point(el, "pointermove", yOf(37));
      point(el, "pointerup", yOf(37));
      expect(t.heard.length, "nothing after it").toBe(3);
    }
    t.v.dispose();
  });

  it("let go: one end, and the lost capture that follows it is nothing", async () => {
    const t = await chart();
    t.v.setMarks([mark()]);
    const el = t.tag("a");
    point(el, "pointerdown", yOf(35));
    point(el, "pointermove", yOf(36));
    point(el, "pointerup", yOf(36));
    point(el, "lostpointercapture", yOf(36));
    esc();
    expect(t.heard).toEqual(["a start", "a 36.00", "a end"]);
    t.v.dispose();
  });

  it("Esc during a drag is the drag's alone; without one it is the page's; a disposed chart takes none", async () => {
    const t = await chart();
    t.v.setMarks([mark()]);
    const page = vi.fn();
    document.addEventListener("keydown", page);
    point(t.tag("a"), "pointerdown", yOf(35));
    expect(esc().defaultPrevented).toBe(true);
    expect(page).not.toHaveBeenCalled();
    expect(esc().defaultPrevented).toBe(false);
    expect(page).toHaveBeenCalledTimes(1);
    point(t.tag("a"), "pointerdown", yOf(35));
    t.v.dispose();
    expect(esc().defaultPrevented).toBe(false);
    document.removeEventListener("keydown", page);
  });

  it("a capture that cannot be given back still cuts", async () => {
    const t = await chart();
    t.v.setMarks([mark()]);
    const el = t.tag("a");
    el.setPointerCapture = () => {};
    el.releasePointerCapture = () => {
      throw new Error("NotFoundError");
    };
    point(el, "pointerdown", yOf(35), { pointerId: 7 });
    esc();
    expect(t.heard).toEqual(["a start", "a cut"]);
    t.v.dispose();
  });

  it("a line taken away under the pointer cuts; the same line back does not follow a pointer that passes", async () => {
    const t = await chart();
    t.v.setMarks([mark()]);
    point(t.tag("a"), "pointerdown", yOf(35));
    t.v.setMarks([]);
    expect(t.heard).toEqual(["a start", "a cut"]);
    t.v.setMarks([mark()]);
    point(t.tag("a"), "pointermove", yOf(37));
    point(t.tag("a"), "pointerup", yOf(37));
    expect(t.heard.length).toBe(2);
    t.v.dispose();
  });

  it("a second finger neither moves nor drops the line; a right click takes none", async () => {
    const t = await chart();
    t.v.setMarks([mark()]);
    const el = t.tag("a");
    point(el, "pointerdown", yOf(35), { pointerId: 1 });
    point(el, "pointerdown", yOf(38), { pointerId: 2 });
    point(el, "pointermove", yOf(38), { pointerId: 2 });
    point(el, "pointerup", yOf(38), { pointerId: 2 });
    point(el, "pointermove", yOf(36), { pointerId: 1 });
    point(el, "pointerup", yOf(36), { pointerId: 1 });
    expect(t.heard).toEqual(["a start", "a 36.00", "a end"]);
    point(el, "pointerdown", yOf(35), { pointerId: 1, button: 2 });
    expect(t.heard.length).toBe(3);
    t.v.dispose();
  });
});

describe("a layer: lines of another owner on the same chart", () => {
  it("each owner's list and hooks leave the other's alone", async () => {
    const t = await chart();
    const l = layerOn(t.v, t.heard);
    l.set([own()]);
    t.v.setMarks([mark()]);
    expect([!!t.line("a"), !!t.line("x")]).toEqual([true, true]);
    point(t.tag("x"), "pointerdown", yOf(35));
    t.v.setMarks([]);
    t.v.onMarkDrag(null);
    t.v.onMarkDragEdge(null);
    point(t.tag("x"), "pointermove", yOf(36));
    point(t.tag("x"), "pointerup", yOf(36));
    expect(t.heard).toEqual(["own:x start", "own:x 36.00", "own:x end"]);
    l.stop();
    expect(t.line("x")).toBeNull();
    l.set([own()]);
    expect(t.line("x"), "a stopped layer draws nothing").toBeNull();
    t.v.dispose();
  });

  it.each(["the chart's own endDrag", "the layer stopped", "the line no longer draggable", "the line gone"])("%s cuts its drag", async (how) => {
    const t = await chart();
    const l = layerOn(t.v, t.heard);
    l.set([own()]);
    const el = t.tag("x");
    point(el, "pointerdown", yOf(35));
    if (how === "the chart's own endDrag") t.v.endDrag();
    if (how === "the layer stopped") l.stop();
    if (how === "the line no longer draggable") l.set([own({ drag: false })]);
    if (how === "the line gone") l.set([]);
    point(el, "pointerup", yOf(36));
    expect(t.heard).toEqual(["own:x start", "own:x cut"]);
    t.v.dispose();
  });

  it("taken off its line, the price moves by what the pointer moves; under three pixels it does not move", async () => {
    const t = await chart();
    layerOn(t.v, t.heard).set([own()]);
    const el = t.label("x");
    point(el, "pointerdown", yOf(35) + 9);
    point(el, "pointermove", yOf(35) + 11);
    point(el, "pointermove", yOf(36) + 9);
    point(el, "pointerup", yOf(36) + 9);
    expect(t.heard).toEqual(["own:x start", "own:x 35.00", "own:x 36.00", "own:x end"]);
    t.v.dispose();
  });

  it("its titles say what a drag does; the other lines keep theirs", async () => {
    const t = await chart();
    layerOn(t.v, t.heard).set([own({ dragSays: "Drag and let go: your server moves the stop" })]);
    t.v.setMarks([mark()]);
    expect(t.tag("x").title).toBe("Drag and let go: your server moves the stop");
    expect(t.host.querySelector('[data-key="x"]')!.outerHTML).not.toContain("nothing is sent");
    expect(t.tag("a").title).toBe("Drag to change the price: nothing is sent");
    t.v.dispose();
  });
});

describe("with a finger on a layer's line", () => {
  const touch = { pointerId: 4, pointerType: "touch" };
  it("a brief press, then the drag", async () => {
    const t = await chart();
    layerOn(t.v, t.heard).set([own()]);
    const el = t.label("x");
    point(el, "pointerdown", yOf(35), touch);
    await vi.advanceTimersByTimeAsync(200);
    expect(t.heard).toEqual([]);
    await vi.advanceTimersByTimeAsync(60);
    expect(t.heard).toEqual(["own:x start"]);
    expect(point(el, "contextmenu", yOf(35)).defaultPrevented).toBe(true);
    point(el, "pointermove", yOf(36), touch);
    point(el, "pointerup", yOf(36), touch);
    expect(t.heard).toEqual(["own:x start", "own:x 36.00", "own:x end"]);
    t.v.dispose();
  });

  it.each(["a swipe across it", "a tap", "an interrupted press", "Esc"])("%s moves nothing", async (how) => {
    const t = await chart();
    layerOn(t.v, t.heard).set([own()]);
    const el = t.label("x");
    point(el, "pointerdown", yOf(35), touch);
    await vi.advanceTimersByTimeAsync(80);
    if (how === "a swipe across it") point(el, "pointermove", yOf(35) + 30, touch);
    if (how === "a tap") point(el, "pointerup", yOf(35), touch);
    if (how === "an interrupted press") point(el, "pointercancel", yOf(35), touch);
    if (how === "Esc") esc();
    await vi.advanceTimersByTimeAsync(1_000);
    point(el, "pointermove", yOf(37), touch);
    point(el, "pointerup", yOf(37), touch);
    expect(t.heard).toEqual([]);
    t.v.dispose();
  });

  it("a scroll over the chart itself takes no line", async () => {
    const t = await chart();
    layerOn(t.v, t.heard).set([own()]);
    const el = t.host.querySelector(".cv-body > .chart") as HTMLElement;
    point(el, "pointerdown", yOf(35), touch);
    await vi.advanceTimersByTimeAsync(400);
    point(el, "pointermove", yOf(37), touch);
    point(el, "pointerup", yOf(37), touch);
    expect(t.heard).toEqual([]);
    t.v.dispose();
  });
});

describe("labels of lines close together", () => {
  it("stop, target and average cost a few cents apart: no label covers another, and each line stays at its price", async () => {
    const t = await chart();
    t.v.setMarks([mark({ key: "pos", price: 35, kind: "filled-pos", drag: false, cancel: false })]);
    layerOn(t.v, t.heard).set([own({ key: "stop", price: 34.95 }), own({ key: "target", price: 35.05 }), own({ key: "to", price: 35.02, drag: false, ghost: true })]);
    const at = (k: string) => parseFloat(t.line(k).style.top);
    expect([at("stop"), at("pos"), at("target")]).toEqual([yOf(34.95), yOf(35), yOf(35.05)]);
    const seen = ["stop", "pos", "target"].map((k) => at(k) + (parseFloat(t.label(k).style.marginTop) || 0)).sort((a, b) => a - b);
    for (let i = 1; i < seen.length; i++) expect(seen[i] - seen[i - 1]).toBeGreaterThanOrEqual(22);
    expect(t.label("pos").style.marginTop).toBe("");
    expect(t.line("to").style.borderTopStyle).toBe("dashed");
    expect(t.line("stop").style.borderTopStyle).toBe("solid");
    expect(t.label("to").style.pointerEvents).toBe("none");
    t.v.dispose();
  });

  it("alone, a label is on its line; at an edge it stays inside", () => {
    expect(labelSlots([100], [], 300)).toEqual([100]);
    expect(labelSlots([], [50], 300)).toEqual([]);
    expect(labelSlots([2], [], 300)).toEqual([11.5]);
    expect(labelSlots([299], [], 300)).toEqual([288.5]);
  });

  it("the order of the prices is kept, no label is covered, and none goes further than it has to", () => {
    const fits = (lines: number[], fixed: number[], height: number) => {
      const at = labelSlots(lines, fixed, height);
      for (let i = 0; i < at.length; i++) {
        if (i) expect(at[i] - at[i - 1], `${lines} ${fixed}`).toBeGreaterThanOrEqual(22.9);
        for (const f of fixed) expect(Math.abs(at[i] - f), `${lines} ${fixed}`).toBeGreaterThanOrEqual(22.9);
      }
      return at;
    };
    // A target over a stop with the cost between them and an order just above: both go below the cost.
    expect(fits([95.3, 106.7], [58.2, 99.3], 200).map(Math.round)).toEqual([122, 145]);
    expect(fits([150, 151, 152, 153], [], 300).reduce((n, v, i) => n + Math.abs(v - 150 - i), 0)).toBeLessThan(93);
    // Parts of a pixel, as a real chart gives them.
    for (let k = 0; k < 200; k++) fits([80 + k * 0.37, 81 + k * 0.41, 90 + k * 0.43].sort((a, b) => a - b), [100.1 + k * 0.07], 260);
  });

  it("no label crosses the position or the price now, nor goes far; with no room it stays at its line", () => {
    // The heights it was found at: the stop's line at 449, the price now at 430, the day's low and the position by it.
    expect(labelSlots([449], [455, 430], 700, [430])).toEqual([478]);
    // The target stays over the cost though an order over it leaves no clear place.
    const [target, stop] = labelSlots([95.3, 106.7], [58.2, 99.3], 200, [99.3]);
    expect([target < 99.3, stop > 99.3]).toEqual([true, true]);
    // Between two walls too near each other for a label.
    expect(labelSlots([100], [95, 105], 300, [95, 105])).toEqual([100]);
    // A crowd that would push it 69 away.
    const far = labelSlots([100], [54, 77, 100, 123, 146], 300);
    expect(Math.abs(far[0] - 100)).toBeLessThanOrEqual(46);
  });

  it("no room for them all: each stays at its line", () => {
    expect(labelSlots([20, 21, 22], [30], 60)).toEqual([20, 21, 22]);
    // Room beside each other but not beside the cost: a stop and its target are the pair to tell apart.
    const [target, stop] = labelSlots([28, 32], [30], 60);
    expect(stop - target).toBeGreaterThanOrEqual(22.9);
  });

  it("only the words move, never the price on the scale; what moved is tied to its line", async () => {
    const t = await chart();
    t.v.setMarks([mark({ key: "pos", price: 35, kind: "filled-pos", drag: false, cancel: false })]);
    layerOn(t.v, t.heard).set([own({ key: "stop", price: 34.8 })]);
    const by = parseFloat(t.label("stop").style.marginTop);
    expect(by).toBeGreaterThan(0);
    expect(t.tag("stop").style.marginTop).toBe("");
    const lead = () => t.line("stop").querySelector(".cv-mark-lead") as HTMLElement;
    expect([lead().style.top, lead().style.height, lead().hidden]).toEqual(["0px", `${by}px`, false]);
    layerOn(t.v, t.heard).set([]);
    t.v.setMarks([]);
    expect([t.label("stop").style.marginTop, lead().hidden]).toEqual(["", true]);
    t.v.dispose();
  });

  it("under a halt's words: below them, one under the other, clear of the position", () => {
    expect(labelSlots([100], [], 300, [], 40)).toEqual([100]);
    expect(labelSlots([30], [], 300, [], 40)).toEqual([51.5]);
    // The position's line is up there too: its name went below the words first.
    expect(labelSlots([5, 30], [51.5], 300, [], 40, 23, Infinity)).toEqual([74.5, 97.5]);
  });
});

describe("a stop or target the chart's prices do not reach", () => {
  // The chart in these tests shows 40 down to 30.
  const stop = (price: number, over: Partial<PriceMark> = {}) => own({ key: "stop", price, edge: { name: `Stop ${price.toFixed(2)}` }, ...over });

  it("is said at the edge it is past, and a tap brings it in with the candles still followed", async () => {
    const t = await chart();
    const layer = layerOn(t.v, t.heard);
    layer.set([stop(28), own({ key: "target", price: 41, edge: { name: "Target 41.00", state: "NEEDS YOU" } })]);
    const edges = () => [...t.host.querySelectorAll<HTMLButtonElement>(".cv-edge")];
    expect(t.line("stop").hidden).toBe(true);
    expect(edges().map((e) => e.textContent).sort()).toEqual(["LIVE · Stop 28.00 below", "LIVE · Target 41.00 above · NEEDS YOU"]);
    const below = edges().find((e) => e.textContent!.includes("Stop"))!;
    // The same one under a finger, read after read.
    layer.set([stop(28), own({ key: "target", price: 41, edge: { name: "Target 41.00", state: "NEEDS YOU" } })]);
    expect(edges()).toContain(below);
    below.click();
    const main = st.charts.at(-1).series.find((s: any) => s.opts.autoscaleInfoProvider);
    const range = (of: any) => main.opts.autoscaleInfoProvider(() => of);
    expect(range({ priceRange: { minValue: 33, maxValue: 36 } })).toEqual({ priceRange: { minValue: 28, maxValue: 36 } });
    expect(range(null)).toBeNull();
    // Moved, it is followed; gone, the candles alone set the scale again.
    layer.set([stop(29)]);
    expect(range({ priceRange: { minValue: 33, maxValue: 36 } }).priceRange.minValue).toBe(29);
    layer.set([]);
    expect(range({ priceRange: { minValue: 33, maxValue: 36 } }).priceRange.minValue).toBe(33);
    expect(edges()).toEqual([]);
    t.v.dispose();
  });

  it("in sight, or an order's line, has none", async () => {
    const t = await chart();
    layerOn(t.v, t.heard).set([stop(34)]);
    t.v.setMarks([mark({ price: 20 })]);
    expect(t.host.querySelector(".cv-edge")).toBeNull();
    t.v.dispose();
  });
});
