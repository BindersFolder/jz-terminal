import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { mainPane } from "./chartlibstub";
import { SAFE, fakeTimers, mount, reset, server } from "./schwabstub";
import { freeTop, type PriceMark } from "../src/chart";

/** The made-up chart shows 40 at its top and 30 at its foot, 300 px below. */
const TALL = 300;
const SCALE = 56;
let wide = 600;
let read = 40;

/** jsdom lays nothing out: each part gets the size and place its style gives it. */
const has = (e: Element, c: string) => e.classList.contains(c);
const px = (v: string) => parseFloat(v) || 0;
const SIZES: Record<string, (e: HTMLElement) => number | undefined> = {
  offsetWidth: (e) => (has(e, "cv-mark-tag") ? 36 : 12 + 6 * (e.textContent ?? "").length),
  offsetHeight: (e) => (has(e, "cv-over") ? read : has(e, "cv-halt") ? 20 : has(e, "cv-edge") ? 22 : has(e, "pill") ? (e.closest(".cv-tight") ? 13 : 21) : 17),
  offsetTop: (e) => {
    if (has(e, "cv-over")) return 2 + px(e.style.getPropertyValue("--roof"));
    if (has(e, "cv-halt")) return 4;
    if (has(e, "cv-edge")) return px(e.style.top);
    if (has(e, "cv-mark-tag")) return -9;
    return has(e, "cv-mark-label") ? (has(e, "pill") ? -11 : -17) + px(e.style.marginTop) : 0;
  },
  offsetLeft: (e) => {
    if (has(e, "cv-halt")) return 4;
    if (has(e, "cv-mark-tag")) return wide - 36;
    const right = has(e.parentElement!, "halt") || has(e, "halt") ? 2 : has(e.parentElement!, "level") ? 0 : has(e.parentElement!, "filled-pos") ? (e.style.right ? px(e.style.right) : 90) : null;
    if (has(e, "cv-over") || has(e, "chart")) return 0;
    return right === null ? px(e.style.left) || 10 : wide - right - SIZES.offsetWidth(e)! - px(e.parentElement!.style.left);
  },
  clientWidth: (e) => (has(e, "cv-marks") ? wide : has(e, "chart") ? wide + SCALE : 0),
  clientHeight: (e) => (has(e, "chart") ? TALL : 0),
};
const ends: (() => void)[] = [];
beforeEach(() => {
  for (const [k, f] of Object.entries(SIZES)) {
    const was = Object.getOwnPropertyDescriptor(HTMLElement.prototype, k);
    Object.defineProperty(HTMLElement.prototype, k, { configurable: true, get(this: HTMLElement) { return f(this); } });
    ends.push(() => (was ? Object.defineProperty(HTMLElement.prototype, k, was) : delete (HTMLElement.prototype as any)[k]));
  }
});
afterEach(() => {
  [read, mainPane.height] = [40, TALL];
  ends.splice(0).forEach((f) => f());
  reset();
});

const edge = (name: string) => ({ name });
const position = (price: number): PriceMark => ({ key: "pos", price, badge: "P: 100", words: "@12.60", kind: "filled-pos", tone: "blue" });
const order = (key: string, price: number): PriceMark => ({ key, price, badge: "S: 0/?", words: "LMT@12.80", kind: "working", tone: "sell" });
const stop = (price: number): PriceMark => ({ key: "stop", price, badge: "PAPER", words: "Stop 12.10", kind: "exit", edge: edge("Stop 12.10"), look: { line: "red", back: "black", text: "red" } });
const halt = (key: string, price: number): PriceMark => ({ key, price, words: "HALT about 13.64", kind: "halt", edge: edge("HALT about 13.64") });
const day = (key: string, price: number): PriceMark => ({ key, price, words: key === "h" ? "Day H" : "Day L", kind: "level" });

async function chart(halted = false) {
  fakeTimers();
  server();
  const { v, host } = mount(SAFE);
  ends.push(() => v.dispose());
  await v.show("SCHX");
  await vi.advanceTimersByTimeAsync(50);
  const strip = host.querySelector<HTMLElement>(".cv-halt")!;
  const put = (marks: PriceMark[]) => {
    strip.hidden = !halted;
    v.setMarks(marks);
  };
  /** Every name in sight, with the room it takes. */
  const names = () =>
    [...host.querySelectorAll<HTMLElement>(".cv-mark:not([hidden]) > .cv-mark-label, .cv-edge, .cv-halt")]
      .filter((e) => !e.hidden && e.style.visibility !== "hidden")
      .map((e) => {
        const top = e.offsetTop + (has(e, "cv-mark-label") ? px(e.parentElement!.style.top) : 0);
        return { words: e.textContent!, key: e.parentElement!.dataset.key ?? "", left: e.offsetLeft, right: e.offsetLeft + e.offsetWidth, top, bottom: top + e.offsetHeight };
      });
  const top = (key: string) => names().find((n) => n.key === key)?.top;
  return { v, host, put, names, top };
}
const pairs = <T,>(list: T[]) => list.flatMap((a, i) => list.slice(i + 1).map((b) => [a, b] as const));

describe("names on a chart", () => {
  it.each([[false, 1000], [true, 1000], [false, 235], [true, 235]])("none covers another, a halt on %s, %i px wide", async (halted, w) => {
    wide = w;
    const t = await chart(halted);
    for (let k = 0; k < 60; k++) {
      const at = (n: number) => 39.9 - ((k * n) % 97) / 10.5;
      t.put([position(at(7)), order("a", at(11)), stop(at(17)), halt("up", at(23)), halt("down", at(29)), day("h", at(31)), day("l", at(41))]);
      const names = t.names();
      for (const [a, b] of pairs(names)) {
        const cover = a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1;
        expect(cover, `${k}: ${a.words} ${Math.round(a.top)} and ${b.words} ${Math.round(b.top)}`).toBe(false);
      }
      expect(names.map((n) => n.key)).toEqual(expect.arrayContaining(["pos", "a", "stop"]));
      // By the scale a name is near its line or not there.
      for (const n of names.filter((x) => ["up", "down", "h", "l"].includes(x.key))) {
        const line = px(t.host.querySelector<HTMLElement>(`[data-key="${n.key}"]`)!.style.top);
        expect(Math.min(Math.abs(n.top - line), Math.abs(n.bottom - line)), n.words).toBeLessThanOrEqual(50);
      }
    }
  });

  it.each([600, 235])("a position's orders stay apart under a halt in a very short chart, %i px wide", async (w) => {
    [wide, read, mainPane.height] = [w, 18, 100];
    const t = await chart(true);
    t.put([position(39), order("a", 39.2), order("b", 38.9), order("c", 39.4), stop(38.4)]);
    const names = t.names();
    expect(names).toHaveLength(6);
    for (const [a, b] of pairs(names)) expect(a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1, `${a.words} and ${b.words}`).toBe(false);
    for (const n of names) expect(n.bottom, n.words).toBeLessThanOrEqual(mainPane.height + 1);
    // Room again: each name goes back to its usual place and size.
    mainPane.height = TALL;
    t.put([position(38), order("a", 35)]);
    const label = t.host.querySelector<HTMLElement>('[data-key="a"] .cv-mark-label')!;
    expect([label.style.left, label.style.marginTop, !!t.host.querySelector(".cv-tight")]).toEqual(["", "", false]);
  });

  it("an order and a position whose lines run through the candle's prices have their names under them, however tall those are", async () => {
    [wide, read] = [600, 57];
    const t = await chart();
    for (const price of [39.8, 39, 38.4]) {
      t.put([position(price - 0.3), order("a", price)]);
      for (const n of t.names()) expect(n.top, `${n.words} at ${price}`).toBeGreaterThan(1.9 + read);
      expect(t.top("a")! < t.top("pos")!, `a sale over the position at ${price}`).toBe(true);
      expect(t.host.querySelector<HTMLElement>('[data-key="a"]')!.style.top, "its line stays at its price").toBe(`${(40 - price) * 30}px`);
    }
  });

  it("an order stays at its line; a halt line beside it moves, and the day's high after that", async () => {
    wide = 235;
    const t = await chart();
    t.put([day("h", 35), halt("up", 35), order("a", 35)]);
    expect(t.host.querySelector<HTMLElement>('[data-key="a"] .cv-mark-label')!.style.marginTop).toBe("");
    const [a, up, h] = ["a", "up", "h"].map((k) => t.top(k)!);
    expect(new Set([a, up, h].map(Math.round)).size).toBe(3);
    expect(t.host.querySelector('[data-key="h"] .cv-mark-label')!.textContent).toBe("Day H 35.00");
    // The lines themselves stay at their price.
    expect(["a", "up", "h"].map((k) => t.host.querySelector<HTMLElement>(`[data-key="${k}"]`)!.style.top)).toEqual(["150px", "150px", "150px"]);
  });

  it("in a narrow chart a name by the scale goes under the candle's prices, in a wide one it stays beside them", async () => {
    for (const [w, moved] of [[235, true], [1000, false]] as const) {
      wide = w;
      const t = await chart();

      t.put([day("h", 39)]);
      expect(t.top("h")! >= 42).toBe(moved);
      ends.pop()!();
    }
  });

  it("a halt line or a day's high starts beside the candle's prices at their height, not through them", async () => {
    wide = 600;
    const t = await chart();
    const [line, name] = [(k: string) => t.host.querySelector<HTMLElement>(`[data-key="${k}"]`)!, (k: string) => t.names().find((n) => n.key === k)!];
    const marks = (price: number) => [halt("up", price), day("h", price), order("a", price)];
    t.put(marks(35));
    expect(["up", "h", "a"].map((k) => line(k).style.left)).toEqual(["", "", ""]);
    const usual = wide - 2 - name("up").right;
    t.put(marks(39.5));
    const over = t.host.querySelector<HTMLElement>(".cv-over")!;
    expect(["up", "h", "a"].map((k) => line(k).style.left)).toEqual([`${over.offsetWidth + 4}px`, `${over.offsetWidth + 4}px`, ""]);
    expect(line("up").style.top).toBe("15px");
    // Painted again it stays there, and its name is still by the scale.
    t.put(marks(39.5));
    expect(line("up").style.left).toBe(`${over.offsetWidth + 4}px`);
    expect(wide - 2 - (name("up").right + px(line("up").style.left))).toBe(usual);
    // Too near the chart's end to stand clear of its own line, it gets a dark ground.
    const ground = () => line("up").querySelector(".cv-mark-label")!.classList.contains("on-line");
    t.put([halt("up", 30.3)]);
    expect(ground()).toBe(true);
    t.put([halt("up", 35)]);
    expect([line("up").style.left, ground()]).toEqual(["", false]);
    // So does one that another line of its kind runs through.
    t.put([halt("up", 35), day("h", 35.3), day("l", 34.7)]);
    expect(ground()).toBe(true);
  });

  it("a stop out of sight is said above the candle's prices, which start under it", async () => {
    wide = 600;
    const t = await chart();
    t.put([stop(48)]);
    const roof = () => t.host.querySelector<HTMLElement>(".cv-over")!.style.getPropertyValue("--roof");
    expect(roof()).toBe("30px");
    t.put([]);
    expect(roof()).toBe("0px");
  });

  it("a position wider than the room left of its price is still whole", async () => {
    wide = 150;
    const t = await chart();
    t.put([{ ...position(35), words: "@12.60 +$123.40" }]);
    expect(t.names()[0].left).toBeGreaterThanOrEqual(0);
  });

  it("freeTop: where it wants to be if it can, else the nearest free height, else nowhere", () => {
    const taken = [{ left: 0, right: 50, top: 40, bottom: 60 }];
    expect(freeTop(45, { left: 60, right: 90 }, 20, taken, 100)).toBe(45);
    expect(freeTop(45, { left: 40, right: 90 }, 20, taken, 100)).toBe(60);
    expect(freeTop(25, { left: 40, right: 90 }, 20, taken, 100)).toBe(20);
    expect(freeTop(-9, { left: 60, right: 90 }, 20, taken, 100)).toBe(0);
    expect(freeTop(45, { left: 40, right: 90 }, 70, taken, 100)).toBe(null);
  });
});
