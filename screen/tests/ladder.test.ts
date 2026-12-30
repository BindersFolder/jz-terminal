import { describe, expect, it, vi } from "vitest";
import { ladderRungs, ladderTable, newLadder, steadyRungs } from "../src/panels/ladder";

const l = (price: number, size: number, venue = "") => ({ price, size, venue });
const px = (v: number) => v.toFixed(v < 1 ? 4 : 2);
const seen = (r: ReturnType<typeof ladderRungs>) => r.map((x) => (x ? `${px(x.price)} ${x.bid}/${x.ask}` : "gap"));

describe("the price ladder", () => {
  it("adds up the venues at one price and keeps the empty prices between", () => {
    expect(seen(ladderRungs([l(10.0, 100, "NSDQ"), l(10.0, 200, "ARCA"), l(9.97, 50)], [l(10.01, 300), l(10.03, 400)]))).toEqual([
      "10.03 0/400", "10.02 0/0", "10.01 0/300", "10.00 300/0", "9.99 0/0", "9.98 0/0", "9.97 50/0",
    ]);
  });
  it("shows a small spread price by price and a wide one as a single gap", () => {
    expect(seen(ladderRungs([l(5, 1)], [l(5.03, 1)]))).toEqual(["5.03 0/1", "5.02 0/0", "5.01 0/0", "5.00 1/0"]);
    expect(seen(ladderRungs([l(5, 1)], [l(6, 1)]))).toEqual(["6.00 0/1", "gap", "5.00 1/0"]);
  });
  it("goes no further than its rows and never past the book's own end", () => {
    const r = ladderRungs([l(20, 1), l(1, 1)], [l(20.01, 1), l(90, 1)], 5);
    expect(r).toHaveLength(10);
    expect(px(r[0]!.price)).toBe("20.05");
    expect(px(r[9]!.price)).toBe("19.96");
  });
  it("steps by a hundredth of a cent under a dollar", () => {
    expect(seen(ladderRungs([l(0.5, 1)], [l(0.5002, 2)]))).toEqual(["0.5002 0/2", "0.5001 0/0", "0.5000 1/0"]);
  });
  it("shows each price once when the book is crossed or locked", () => {
    for (const [b, a] of [[10.02, 10.0], [10, 10]] as const) {
      const p = ladderRungs([l(b, 1), l(9.99, 1)], [l(a, 2), l(10.04, 2)]).map((x) => px(x!.price));
      expect(new Set(p).size).toBe(p.length);
      expect(p).toContain(px(b));
      expect(p).toContain(px(a));
    }
  });
  it("is empty without a book, and shows a book with one side", () => {
    expect(ladderRungs([], [])).toEqual([]);
    expect(seen(ladderRungs([], [l(3, 7)]))).toEqual(["3.00 0/7"]);
    expect(seen(ladderRungs([l(3, 7)], []))).toEqual(["3.00 7/0"]);
  });
  it("hands a clicked price over and marks the last price", () => {
    const pick = vi.fn();
    const t = ladderTable([l(10, 100)], [l(10.01, 300)], 10, px, pick);
    const at = (p: string) => [...t.querySelectorAll("button")].find((b) => b.textContent === p)!;
    at("10.01").click();
    at("10.00").click();
    expect(pick.mock.calls).toEqual([[10.01, "ask"], [10, "bid"]]);
    expect(t.querySelector(".is-last")?.textContent).toContain("10.00");
  });
  const top = (r: ReturnType<typeof steadyRungs>) => px(r![0].price);
  it("keeps its prices in place while the market moves among them, and comes back near an end", () => {
    const v = newLadder();
    const first = top(steadyRungs([l(10, 1)], [l(10.01, 1)], v, 20));
    expect(top(steadyRungs([l(10.03, 1)], [l(10.04, 1)], v, 20))).toBe(first);
    expect(top(steadyRungs([l(10.07, 1)], [l(10.08, 1)], v, 20))).not.toBe(first);
  });
  it("does not move under a pointer until the market has left it", () => {
    const v = newLadder();
    const first = top(steadyRungs([l(10, 1)], [l(10.01, 1)], v, 20));
    expect(top(steadyRungs([l(10.07, 1)], [l(10.08, 1)], v, 20, true))).toBe(first);
    expect(top(steadyRungs([l(10.4, 1)], [l(10.41, 1)], v, 20, true))).not.toBe(first);
  });
  it("turns the last price green going up and red going down, and marks a changed size", () => {
    const v = newLadder();
    const draw = (size: number, last: number) => ladderTable([l(10, size)], [l(10.01, 300)], last, px, () => {}, v, 20);
    expect(draw(100, 10).querySelector(".is-up, .is-down, .is-new")).toBeNull();
    const up = draw(200, 10.01);
    expect(up.querySelector(".is-last.is-up")?.textContent).toContain("10.01");
    expect([...up.querySelectorAll(".is-new")].map((x) => x.textContent)).toEqual(["200"]);
    expect(draw(200, 10.01).querySelector(".is-last.is-up")).not.toBeNull();
    expect(draw(200, 10).querySelector(".is-last.is-down")?.textContent).toContain("10.00");
  });
  it("leaves a very wide spread to the short form", () => {
    expect(steadyRungs([l(10, 1)], [l(11, 1)], newLadder(), 20)).toBeNull();
  });
});
