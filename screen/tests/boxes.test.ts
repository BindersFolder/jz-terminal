// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from "vitest";
import { DAY_TRADE, GAP, STOCK, apartNow, drop, fromShares, grow, halve, least, readKept, seed, toShares, withCharts, writeKept, type Boxes } from "../src/boxes";
import { AREAS_MAX, BUILT_INS, copyDoc, readLayout, type LayoutDoc } from "../src/layouts";

const day = () => copyDoc(BUILT_INS[DAY_TRADE]);
const setsOf = (d: LayoutDoc) => (id: string) => {
  const l = d.areas.find((a) => a.id === id)!.link;
  return d.areas.filter((a) => a.link === l).map((a) => a.id);
};
const alone = (id: string) => [id];
const room = { w: 2250, h: 1200 };
const sizes = (b: Boxes, not: string[] = []) => Object.fromEntries(Object.entries(b).filter(([k]) => !not.includes(k)).map(([k, v]) => [k, [v.w, v.h]]));
const of = (d: LayoutDoc, link: string) => d.areas.filter((a) => a.link === link).map((a) => a.id);

describe("boxes with their own size", () => {
  beforeEach(() => localStorage.clear());

  it("Day trade is three stocks side by side, each a chart, a ticket, Level 2 and the ladder on one color", () => {
    const d = day();
    expect(readLayout(d).ok).toBe(true);
    for (const l of ["2", "3", "4"]) expect(d.areas.filter((a) => a.link === l).map((a) => a.panel)).toEqual(["chart", "trade", "level2", "level2"]);
    const b = seed(d, room, setsOf(d));
    expect(apartNow(b)).toBe(true);
    const charts = d.areas.filter((a) => a.panel === "chart").map((a) => b[a.id]);
    expect(new Set(charts.map((c) => c.y)).size).toBe(1);
    expect(Math.max(...charts.map((c) => c.x + c.w))).toBeLessThanOrEqual(room.w + 1);
  });

  it("in a narrow window the stocks go under each other, none too small to use", () => {
    const d = day();
    for (const w of [700, 1100, 1300, 1440, 1900]) {
      const b = seed(d, { w, h: 800 }, setsOf(d));
      expect(apartNow(b)).toBe(true);
      for (const a of d.areas) {
        const [lw, lh] = least(a);
        expect(b[a.id].w).toBeGreaterThanOrEqual(lw);
        expect(b[a.id].h).toBeGreaterThanOrEqual(lh);
      }
    }
    expect(new Set(of(d, "2").concat(of(d, "3")).map((i) => seed(d, { w: 700, h: 800 }, setsOf(d))[i].y > 780)).size).toBe(2);
  });

  it("one made bigger takes nothing from another, and covers none", () => {
    const d = day();
    const start = seed(d, room, setsOf(d));
    for (const together of [setsOf(d), alone])
      for (const a of d.areas)
        for (const [dx, dy] of [[150, 0], [0, 200], [400, 300], [5, 5], [-80, 60]]) {
          const b = grow(start, d, a.id, dx, dy, together);
          expect(apartNow(b)).toBe(true);
          expect(sizes(b, [a.id])).toEqual(sizes(start, [a.id]));
          expect(b[a.id].w).toBeGreaterThanOrEqual(least(a)[0]);
        }
  });

  it("a wider chart moves the next stock's boxes by the same way, all of them", () => {
    const d = day();
    const start = seed(d, room, setsOf(d));
    const chart = d.areas.find((a) => a.link === "2" && a.panel === "chart")!.id;
    const b = grow(start, d, chart, 150, 0, setsOf(d));
    for (const l of ["3", "4"]) expect(of(d, l).map((i) => Math.round(b[i].x - start[i].x))).toEqual([150, 150, 150, 150].map(() => b[of(d, l)[0]].x - start[of(d, l)[0]].x));
    expect(of(d, "2").slice(1).map((i) => b[i])).toEqual(of(d, "2").slice(1).map((i) => start[i]));
  });

  it("a stock let go on another one trades places with it", () => {
    const d = day();
    const start = seed(d, room, setsOf(d));
    const [one, three] = [of(d, "2"), of(d, "4")];
    const to = start[three[0]];
    const b = drop(start, d, one, 1500, 40, { x: to.x + 50, y: to.y + 50 }, setsOf(d), room);
    expect(apartNow(b)).toBe(true);
    expect(sizes(b)).toEqual(sizes(start));
    expect(b[three[0]].x).toBeLessThan(b[of(d, "3")[0]].x);
    expect(b[one[0]].x).toBeGreaterThan(b[of(d, "3")[0]].x);
  });

  it("let go anywhere, no box covers another or changes its size", () => {
    const d = day();
    const start = seed(d, room, setsOf(d));
    let n = 7;
    const rnd = () => ((n = (n * 48271) % 2147483647) / 2147483647);
    let b = start;
    for (let i = 0; i < 400; i++) {
      const together = i % 3 ? setsOf(d) : alone;
      const ids = together(d.areas[Math.floor(rnd() * d.areas.length)].id);
      const [dx, dy] = [(rnd() - 0.5) * 3000, (rnd() - 0.5) * 2000];
      b = drop(b, d, ids, dx, dy, { x: rnd() * 2400, y: rnd() * 1400 }, together, room);
      expect(apartNow(b)).toBe(true);
      expect(sizes(b)).toEqual(sizes(start));
      expect(Object.values(b).every((v) => v.x >= 0 && v.y >= 0)).toBe(true);
    }
  });

  describe("Day trade in a window three stocks wide", () => {
    const win = { w: 2250, h: 1130 };
    const shape = (b: Boxes, ids: string[]) => ids.map((i) => [Math.round(b[i].x - b[ids[0]].x), Math.round(b[i].y - b[ids[0]].y)]);
    /** The highest empty strip across the whole page. */
    const strip = (b: Boxes) => {
      let [low, most] = [0, 0];
      for (const x of Object.values(b).sort((p, q) => p.y - q.y)) {
        most = Math.max(most, x.y - low);
        low = Math.max(low, x.y + x.h);
      }
      return most;
    };

    it("let go anywhere, again and again: no stock leaves the window, none is broken apart, no empty screen above one", () => {
      let seedNo = 11;
      const pick = (n: number) => (seedNo = (seedNo * 48271) % 2147483647) % n;
      const d = day();
      const links = ["2", "3", "4"];
      const was = links.map((l) => of(d, l));
      let b = seed(d, win, setsOf(d));
      const shapes = was.map((ids) => shape(b, ids));
      for (let n = 0; n < 1500; n++) {
        const ids = was[pick(3)];
        const held = b[ids[pick(4)]];
        const [x, y] = [held.x + pick(Math.round(held.w)), held.y + pick(20)];
        const to = pick(3) ? b[d.areas[pick(12)].id] : { x: pick(2250), y: pick(3400), w: 1, h: 1 };
        const at = { x: to.x + to.w / 2, y: to.y + to.h / 2 };
        const out = drop(b, d, ids, at.x - x, at.y - y, at, setsOf(d), win);
        const say = `${n}: ${ids[0]} to ${JSON.stringify(at)}: ${JSON.stringify(b)} to ${JSON.stringify(out)}`;
        expect(apartNow(out), say).toBe(true);
        expect(sizes(out), say).toEqual(sizes(b));
        expect(Math.max(...Object.values(out).map((v) => v.x + v.w)), say).toBeLessThanOrEqual(win.w + 2);
        expect(Math.min(...Object.values(out).map((v) => Math.min(v.x, v.y))), say).toBeGreaterThanOrEqual(0);
        expect(was.map((i) => shape(out, i)), say).toEqual(shapes);
        expect(strip(out), say).toBeLessThan(130);
        b = out;
      }
    });

    it("each box by itself: none leaves the window either", () => {
      let seedNo = 5;
      const pick = (n: number) => (seedNo = (seedNo * 48271) % 2147483647) % n;
      const d = day();
      let b = seed(d, win, setsOf(d));
      for (let n = 0; n < 1500; n++) {
        const id = d.areas[pick(12)].id;
        const at = { x: pick(2250), y: pick(2600) };
        const out = drop(b, d, [id], at.x - b[id].x - 20, at.y - b[id].y - 10, at, alone, win);
        expect(apartNow(out)).toBe(true);
        expect(sizes(out)).toEqual(sizes(b));
        expect(Math.max(...Object.values(out).map((v) => v.x + v.w)), `${n}: ${id} ${JSON.stringify(b)} to ${JSON.stringify(out)}`).toBeLessThanOrEqual(win.w + 2);
        expect(strip(out)).toBeLessThan(130);
        b = out;
      }
    });

    it("a page thrown past the edge by an older version opens as the usual three stocks; one a person arranged since stays", () => {
      const d = day();
      const thrown = Object.fromEntries(d.areas.map((a, i) => [a.id, { x: 0.3 + i * 0.1, y: 0, w: 0.05, h: 0.2 }]));
      for (const v of [{}, { v: 2 }, { v: 3 }]) {
        localStorage.setItem("ws.boxes.v1", JSON.stringify({ [DAY_TRADE]: { ...v, doc: d, boxes: thrown } }));
        expect(readKept(DAY_TRADE)).toBeNull();
      }
      const kept = Object.fromEntries(d.areas.map((a, i) => [a.id, { x: (i % 6) * 0.16, y: Math.floor(i / 6) * 0.5, w: 0.15, h: 0.4 }]));
      localStorage.setItem("ws.boxes.v1", JSON.stringify({ [DAY_TRADE]: { doc: d, boxes: kept } }));
      expect(readKept(DAY_TRADE)!.boxes).toEqual(kept);
      writeKept(DAY_TRADE, { doc: d, boxes: thrown });
      expect(readKept(DAY_TRADE)!.boxes).toEqual(thrown);
      // The page of December 28: each begins inside the window, two end past its edge, a stock is two screens down.
      const at = [[0.581, 1.332, 0.496, 0.473], [0, 2.063, 0.251, 0.516], [0.259, 1.766, 0.241, 0.292], [0.259, 2.069, 0.241, 0.285], [0.523, 0, 0.496, 0.473], [0.523, 0.484, 0.241, 0.516], [0.777, 0.484, 0.242, 0.219], [0.777, 0.715, 0.242, 0.285], [0.004, 0, 0.496, 0.473], [0.004, 0.483, 0.241, 0.517], [0.258, 0.483, 0.241, 0.22], [0.258, 1, 0.241, 0.285]];
      localStorage.setItem("ws.boxes.v1", JSON.stringify({ [DAY_TRADE]: { v: 3, doc: d, boxes: Object.fromEntries(d.areas.map((a, i) => [a.id, { x: at[i][0], y: at[i][1], w: at[i][2], h: at[i][3] }])) } }));
      expect(readKept(DAY_TRADE)).toBeNull();
    });

    it("three stocks that fill the window: whichever is let go wherever in it, all three stay in it", () => {
      const d = day();
      const was = ["2", "3", "4"].map((l) => of(d, l));
      for (const room of [win, { w: 2302, h: 1145 }]) {
        const start = seed(d, room, setsOf(d));
        let seedNo = 7;
        const pick = (n: number) => (seedNo = (seedNo * 48271) % 2147483647) % n;
        let b = start;
        for (let n = 0; n < 1500; n++) {
          const ids = was[pick(3)];
          const held = b[ids[0]];
          const [x, y] = [held.x + pick(Math.round(held.w)), held.y + pick(20)];
          const at = { x: pick(room.w), y: pick(Math.round(room.h * 0.45)) };
          const out = drop(b, d, ids, at.x - x, at.y - y, at, setsOf(d), room);
          for (const v of Object.values(out)) expect(v.x >= 0 && v.x + v.w <= room.w + 2 && v.y + v.h <= room.h + 2, `${n}: ${ids[0]} by ${at.x - x},${at.y - y}: ${JSON.stringify(b)} to ${JSON.stringify(out)}`).toBe(true);
          expect(apartNow(out)).toBe(true);
          b = out;
        }
      }
    });

    it("a wider box makes the ones beside it narrower: none leaves the window", () => {
      const d = day();
      const start = seed(d, win, setsOf(d));
      const wide = grow(start, d, "a1", 200, 0, setsOf(d), win);
      expect(wide.a1.w).toBe(start.a1.w + 200);
      expect(wide.a9.x + wide.a9.w).toBeLessThanOrEqual(win.w + 2);
      expect(wide.a5.w).toBeLessThan(start.a5.w);
      let seedNo = 13;
      const pick = (n: number) => (seedNo = (seedNo * 48271) % 2147483647) % n;
      let b = start;
      for (let n = 0; n < 1500; n++) {
        const id = d.areas[pick(12)].id;
        const ids = setsOf(d)(id);
        const at = { x: pick(win.w), y: pick(win.h) };
        const out = n % 2 ? grow(b, d, id, pick(1600) - 700, pick(2) ? 0 : pick(200) - 120, setsOf(d), win) : drop(b, d, ids, at.x - b[id].x, at.y - b[id].y, at, setsOf(d), win);
        expect(apartNow(out)).toBe(true);
        expect(Math.max(...Object.values(out).map((v) => v.x + v.w)), `${n}: ${id} ${JSON.stringify(b)} to ${JSON.stringify(out)}`).toBeLessThanOrEqual(win.w + 2);
        for (const a of d.areas) expect(out[a.id].w).toBeGreaterThanOrEqual(least(a)[0]);
        b = out;
      }
    });
  });

  describe("a stock's own window", () => {
    const win = { w: 1400, h: 1540 };
    const one = () => withCharts(BUILT_INS[STOCK], "1Y.1D");
    const mid = (b: Boxes, i: string) => ({ x: b[i].x + b[i].w / 2, y: b[i].y + b[i].h / 2 });
    const fits = (b: Boxes, high = win.h) => Object.values(b).every((x) => x.x >= 0 && x.y >= 0 && x.x + x.w <= win.w + 2 && x.y + x.h <= high + 2);

    it("one chart let go on the other trades places with it, and no other box moves", () => {
      const d = one();
      const start = seed(d, win, () => d.areas.map((a) => a.id));
      const [a, b] = d.areas.filter((x) => x.panel === "chart").map((x) => x.id);
      for (const [from, to] of [[a, b], [b, a]]) {
        const out = drop(start, d, [from], start[to].x - start[from].x, 0, mid(start, to), alone, win);
        expect([out[from].x, out[to].x]).toEqual([start[to].x, start[from].x]);
        for (const k of d.areas.map((x) => x.id).filter((k) => k !== a && k !== b)) expect(out[k]).toEqual(start[k]);
      }
    });

    it("any box let go on any other: none goes past the right edge, all keep their size", () => {
      const d = one();
      const ids = d.areas.map((a) => a.id);
      const start = seed(d, win, () => ids);
      expect(fits(start)).toBe(true);
      for (const i of ids)
        for (const j of ids.filter((x) => x !== i)) {
          const [p, q] = [mid(start, i), mid(start, j)];
          const out = drop(start, d, [i], q.x - p.x, q.y - p.y, q, alone, win);
          expect(apartNow(out), `${i} on ${j}`).toBe(true);
          expect(sizes(out)).toEqual(sizes(start));
          expect(fits(out, win.h * 1.5), `${i} on ${j}: ${JSON.stringify(out)}`).toBe(true);
        }
    });

    it("a chart as wide as the window let go on a narrow box, and any box again and again: none goes past the right edge", () => {
      const d = one();
      const ids = d.areas.map((a) => a.id);
      const [first, , , , wide] = ids;
      let b = seed(d, win, () => ids);
      b[first] = { ...b[first], w: 1400, h: 360 };
      b[wide] = { ...b[wide], x: 0, y: 372, w: 1400, h: 360 };
      expect(apartNow(b)).toBe(true);
      let seedNo = 7;
      const pick = (n: number) => (seedNo = (seedNo * 48271) % 2147483647) % n;
      for (let n = 0; n < 1500; n++) {
        const i = n ? ids[pick(5)] : wide;
        const j = n ? ids.filter((x) => x !== i)[pick(4)] : ids[1];
        const [p, q] = [mid(b, i), mid(b, j)];
        const out = drop(b, d, [i], q.x - p.x, q.y - p.y, q, alone, win);
        expect(apartNow(out), `${n}: ${i} on ${j}`).toBe(true);
        expect(sizes(out)).toEqual(sizes(b));
        expect(fits(out, 1e9), `${n}: ${i} on ${j}: ${JSON.stringify(b)} to ${JSON.stringify(out)}`).toBe(true);
        b = out;
      }
    });

    it("places thrown past the edge by the older version are not used again, what is in the window is", () => {
      const d = one();
      const thrown = Object.fromEntries(d.areas.map((a, i) => [a.id, { x: 0.5 + i * 0.2, y: 0, w: 0.1, h: 0.2 }]));
      localStorage.setItem("ws.boxes.v1", JSON.stringify({ [STOCK]: { doc: d, boxes: thrown }, "STOCK 3": { doc: d, boxes: thrown } }));
      for (const n of [STOCK, "STOCK 3"]) {
        expect(readKept(n)!.boxes).toBeNull();
        expect(readKept(n)!.doc.areas.map((a) => a.panel)).toEqual(d.areas.map((a) => a.panel));
      }
      writeKept(STOCK, { doc: d, boxes: thrown });
      expect(readKept(STOCK)!.boxes, "put there by a person since").toEqual(thrown);
    });
  });

  it("the news strip shown or hidden, or a window a little smaller or larger, moves no arranged box by more than that", () => {
    for (const name of [DAY_TRADE, STOCK]) {
      const d = copyDoc(BUILT_INS[name]);
      const set = name === STOCK ? alone : setsOf(d);
      const home = name === STOCK ? { w: 1060, h: 1150 } : { w: 2302, h: 1145 };
      let seedNo = 3;
      const pick = (n: number) => (seedNo = (seedNo * 48271) % 2147483647) % n;
      let b = seed(d, home, name === STOCK ? () => d.areas.map((a) => a.id) : set);
      for (let n = 0; n < 150; n++) {
        const id = d.areas[pick(d.areas.length)].id;
        if (n) b = pick(3) ? grow(b, d, id, pick(160) - 80, pick(160) - 80, set) : drop(b, d, set(id), pick(1200) - 600, pick(600) - 300, { x: pick(home.w), y: pick(home.h) }, set, home);
        const k = toShares(b, home);
        const same = fromShares(k, d, home);
        for (const [dw, dh] of [[0, -40], [0, 40], [-45, 0], [45, 0], [-20, -7], [90, 60]]) {
          const out = fromShares(k, d, { w: home.w + dw, h: home.h + dh });
          expect(apartNow(out)).toBe(true);
          const deep = Math.max(1, ...Object.values(b).map((v) => (v.x + v.w) / home.w), ...Object.values(b).map((v) => (v.y + v.h) / home.h));
          for (const a of d.areas)
            for (const p of ["x", "y"] as const)
              expect(Math.abs(out[a.id][p] - same[a.id][p]), `${name} ${n} ${dw} ${dh} ${a.id} ${JSON.stringify(b)}`).toBeLessThanOrEqual(Math.abs(p === "x" ? dw : dh) * deep + 45);
        }
      }
    }
  });

  it("an added chart takes its room from the chart it is added to, and no other box moves", () => {
    const d = withCharts(BUILT_INS[STOCK], "1Y.1D,5Y.1W,bad.9x");
    expect(d.areas.filter((a) => a.panel === "chart").map((a) => a.state.size)).toEqual(["1m", "1D", "1W"]);
    expect(readLayout(d).ok).toBe(true);
    const all = () => d.areas.map((a) => a.id);
    expect(apartNow(seed(d, { w: 850, h: 1200 }, all))).toBe(true);
    const e = day();
    const start = seed(e, room, setsOf(e));
    const id = e.areas[0].id;
    e.areas.push({ ...JSON.parse(JSON.stringify(e.areas[0])), id: "a13" });
    const b = halve(start, e, id, "a13", setsOf(e));
    expect(apartNow(b)).toBe(true);
    expect(b.a13.y).toBe(start[id].y);
    expect(b[id].w + b.a13.w + GAP).toBe(start[id].w);
    expect(Object.fromEntries(Object.entries(b).filter(([k]) => k !== id && k !== "a13"))).toEqual(Object.fromEntries(Object.entries(start).filter(([k]) => k !== id)));
    expect(12 + 6).toBeLessThanOrEqual(AREAS_MAX);
  });

  it("is kept as parts of the window, with no stock written for a linked box; a damaged one is not used", () => {
    const d = day();
    d.areas[0].tabs[0].state.symbol = "QMVR";
    const start = seed(d, room, setsOf(d));
    writeKept(DAY_TRADE, { doc: d, boxes: toShares(start, room), apart: true });
    const k = readKept(DAY_TRADE)!;
    expect(k.apart).toBe(true);
    expect(k.doc.areas[0].tabs[0].state.symbol).toBeUndefined();
    const back = fromShares(k.boxes!, k.doc, room);
    for (const i of Object.keys(start)) for (const p of ["x", "y", "w", "h"] as const) expect(Math.abs(back[i][p] - start[i][p])).toBeLessThanOrEqual(1);
    expect(apartNow(fromShares(k.boxes!, k.doc, { w: 1100, h: 700 }))).toBe(true);
    const raw = JSON.parse(localStorage.getItem("ws.boxes.v1")!);
    raw[DAY_TRADE].boxes.a3 = { x: "0", y: 0, w: 1, h: 1 };
    localStorage.setItem("ws.boxes.v1", JSON.stringify(raw));
    expect(readKept(DAY_TRADE)!.boxes).toBeNull();
    localStorage.setItem("ws.boxes.v1", "{not json");
    expect(readKept(DAY_TRADE)).toBeNull();
  });
});
