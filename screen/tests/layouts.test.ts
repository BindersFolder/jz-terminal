import { describe, expect, it, vi } from "vitest";
import {
  AREAS_MAX,
  BODY_MAX,
  BUILT_INS,
  BUILT_IN_NAMES,
  CAP,
  DESC_MAX,
  LAYOUT_VERSION,
  PANELS_MAX,
  PANEL_GROUPS,
  PANEL_TYPES,
  REGISTRY,
  TABS_MAX,
  TRACKS_MAX,
  codePoints,
  counts,
  decodeArea,
  decodeState,
  encodeArea,
  encodeState,
  gridCss,
  nameProblem,
  orderedNames,
  parseLayoutJson,
  readLayout,
  resizeTracks,
  structureOf,
  syncArea,
  trackMins,
  type LayoutDoc,
} from "../src/layouts";

async function readFile(path: string): Promise<string> {
  const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
  return fs.readFileSync(path, "utf8");
}
const cwd = () => (globalThis as any).process.cwd();

const chart = (col: number, row: number, link = "1") => ({ panel: "chart", col, row, link });
const docV1 = (areas: unknown[], cols = ["1fr", "1fr"], rows = ["1fr", "1fr"]) => ({ version: 1, cols, rows, areas });

describe("the reader (v1 and v2)", () => {
  it("normalizes a version-1 layout to version-2 1-tab areas and preserves chart state.settings", () => {
    const r = readLayout(
      docV1([
        {
          ...chart(1, 1),
          state: { symbol: "nvda", range: "5D", size: "5m", type: "line", inds: ["ma20"], ext: true, settings: { wickUp: "#5fd38d", showGrid: false }, extra: "x" },
        },
        { panel: "news", col: 2, row: 1, rowSpan: 2, state: { filter: "fed" } },
      ]),
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.doc.version).toBe(2);
    const expectedState = {
      symbol: "NVDA",
      range: "5D",
      size: "5m",
      type: "line",
      inds: ["ma20"],
      ext: true,
      settings: { wickUp: "#5fd38d", showGrid: false },
    };
    expect(r.doc.areas[0]).toEqual({
      id: "a1",
      col: 1,
      row: 1,
      colSpan: 1,
      rowSpan: 1,
      tabs: [{ id: "t1", panel: "chart", link: "1", state: expectedState }],
      active: 0,
      panel: "chart",
      link: "1",
      state: expectedState,
    });
    expect(r.doc.areas[1].link).toBe("desk");
    expect(r.doc.areas[1].tabs).toEqual([{ id: "t1", panel: "news", link: "desk", state: { filter: "fed" } }]);
  });

  it("round-trips a version-2 layout with multi-tab areas and locked: true", () => {
    const v2 = {
      version: 2,
      description: "Multi-tab desk",
      locked: true,
      cols: ["240px", "1fr"],
      rows: ["1fr"],
      areas: [
        {
          id: "a1",
          col: 1,
          row: 1,
          active: 0,
          tabs: [{ id: "t1", panel: "watchlist", link: "1", state: { list: 2 } }],
        },
        {
          id: "a2",
          col: 2,
          row: 1,
          active: 1,
          tabs: [
            { id: "t1", panel: "chart", link: "1", state: { symbol: "SPY", range: "1D", size: "1m" } },
            { id: "t2", panel: "news", link: "1", state: { filter: "mine", symbol: "SPY" } },
            { id: "t3", panel: "orders", link: "1", state: {} },
          ],
        },
      ],
    };
    const r = readLayout(v2);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.doc.version).toBe(2);
    expect(r.doc.locked).toBe(true);
    expect(r.doc.areas[1].active).toBe(1);
    expect(r.doc.areas[1].panel).toBe("news");
    expect(r.doc.areas[1].tabs.map((t) => t.panel)).toEqual(["chart", "news", "orders"]);
    expect(counts(r.doc)).toEqual({ panels: 4, charts: 1 });
    const r2 = readLayout(JSON.parse(JSON.stringify(r.doc)));
    expect(r2).toEqual(r);
  });

  it("refuses malformed JSON, > 64 KB, version < 1, version > 2, unknown panel, > TABS_MAX tabs and > PANELS_MAX panels", () => {
    const why = (x: unknown) => {
      const r = readLayout(x);
      return r.ok ? null : r.why;
    };
    expect(parseLayoutJson("{bad").ok).toBe(false);
    if (!parseLayoutJson("{bad").ok) expect((parseLayoutJson("{bad") as { why: string }).why).toMatch(/not JSON/);
    expect(why("nope")).toMatch(/not a layout/);
    expect(why(null)).toMatch(/not a layout/);
    expect(why({ ...docV1([chart(1, 1)]), version: 0 })).toMatch(/not read/);
    expect(why({ ...docV1([chart(1, 1)]), version: 3 })).toMatch(/newer version/);
    expect(why(docV1([{ panel: "unknown_panel", col: 1, row: 1 }]))).toMatch(/not a panel/);
    expect(why(docV1([chart(3, 1)]))).toMatch(/outside the grid/);
    expect(why(docV1([chart(1, 1), chart(1, 1)]))).toMatch(/over another/);
    expect(why(docV1([{ panel: "news", col: 1, row: 1 }, { panel: "news", col: 2, row: 1 }]))).toMatch(/more than once/);
    expect(why(docV1([chart(1, 1)], ["1fr; color:red"]))).toMatch(/sizes/);
    expect(why({ ...docV1([chart(1, 1)]), pad: "x".repeat(70_000) })).toMatch(/KB/);

    const eleven = docV1(
      Array.from({ length: 11 }, (_, i) => chart((i % 6) + 1, Math.floor(i / 6) + 1)),
      Array(6).fill("1fr"),
      ["1fr", "1fr"],
    );
    expect(readLayout(eleven).ok).toBe(true);

    const nineTabs = {
      version: 2,
      cols: ["1fr"],
      rows: ["1fr"],
      areas: [{ col: 1, row: 1, active: 0, tabs: Array.from({ length: TABS_MAX + 1 }, () => ({ panel: "chart", link: "1", state: {} })) }],
    };
    expect(why(nineTabs)).toMatch(/more than 8/);

    const twentyFive = {
      version: 2,
      cols: Array(5).fill("1fr"),
      rows: ["1fr"],
      areas: Array.from({ length: 5 }, (_, i) => ({
        col: i + 1,
        row: 1,
        active: 0,
        tabs: Array.from({ length: 5 }, () => ({ panel: "chart", link: "1", state: {} })),
      })),
    };
    expect(why(twentyFive)).toMatch(/more than 24 panels/);
  });

  it("contains deep nesting, __proto__/constructor/prototype keys, hostile getters, and huge arrays without throwing or polluting Object.prototype", () => {
    const deepNestedState =
      '{"version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[{"panel":"chart","state":{"settings":' +
      '{"x":'.repeat(3000) +
      "1" +
      "}".repeat(3000) +
      "}}]}]}";
    expect(deepNestedState.length).toBeLessThan(BODY_MAX);
    const rDeep = parseLayoutJson(deepNestedState);
    expect(rDeep.ok).toBe(false);

    const protoTop = '{"__proto__":{"polluted":true},"version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[{"panel":"chart"}]}]}';
    const ctorSettings =
      '{"version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[{"panel":"chart","state":{"settings":{"constructor":{"prototype":{"polluted":true}}}}}]}]}';
    const protoLink = '{"version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[{"panel":"chart","link":"constructor"}]}]}';
    for (const bad of [protoTop, ctorSettings, protoLink]) {
      const res = parseLayoutJson(bad);
      expect(res.ok).toBe(false);
    }
    expect(({} as any).polluted).toBeUndefined();

    const hostile = new Proxy(
      {},
      {
        get() {
          throw new Error("hostile getter boom");
        },
        ownKeys() {
          throw new Error("hostile keys boom");
        },
      },
    );
    expect(() => readLayout(hostile)).not.toThrow();
    expect(readLayout(hostile).ok).toBe(false);

    const hugeTop = `[${Array(10_000).fill("0").join(",")}]`;
    const hugeAreas = `{"version":2,"cols":["1fr"],"rows":["1fr"],"areas":[${Array(5_000).fill("0").join(",")}]}`;
    const hugeTabs = `{"version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[${Array(5_000).fill("0").join(",")}]}]}`;
    const hugeSettingsArr = `{"version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[{"panel":"chart","state":{"settings":{"arr":[${Array(25_000).fill("1").join(",")}]}}}]}]}`;
    for (const huge of [hugeTop, hugeAreas, hugeTabs, hugeSettingsArr]) {
      expect(huge.length).toBeLessThan(BODY_MAX);
      const res = parseLayoutJson(huge);
      expect(res.ok).toBe(false);
    }
  });

  it("accepts exact 20,000 nodes and depth 16 and refuses 20,001 nodes and depth 17", () => {
    const countNodes = (v: unknown): number => {
      if (!v || typeof v !== "object") return 1;
      let sum = 1;
      for (const c of Array.isArray(v) ? v : Object.values(v)) sum += countNodes(c);
      return sum;
    };
    const maxContainerDepth = (v: unknown, d = 0): number => {
      if (!v || typeof v !== "object") return -1;
      let best = d;
      for (const c of Array.isArray(v) ? v : Object.values(v)) {
        if (c && typeof c === "object") best = Math.max(best, maxContainerDepth(c, d + 1));
      }
      return best;
    };

    const makeWithNodes = (totalNodes: number) => {
      const doc = {
        version: 2,
        cols: ["1fr"],
        rows: ["1fr"],
        areas: [
          {
            col: 1,
            row: 1,
            active: 0,
            tabs: [
              { panel: "chart" },
              { panel: "chart", state: { settings: { arr: [] as number[] } } },
            ],
          },
        ],
      };
      const baseNodes = countNodes(doc);
      doc.areas[0].tabs[1].state!.settings.arr = Array(totalNodes - baseNodes).fill(0);
      return doc;
    };

    const makeWithDepth = (targetDepth: number) => {
      let inner: Record<string, unknown> = { leaf: 1 };
      for (let d = targetDepth; d > 6; d--) inner = { n: inner };
      return {
        version: 2,
        cols: ["1fr"],
        rows: ["1fr"],
        areas: [{ col: 1, row: 1, active: 0, tabs: [{ panel: "chart", state: { settings: inner } }] }],
      };
    };

    const nodes20000 = makeWithNodes(20_000);
    const nodes20001 = makeWithNodes(20_001);
    expect(countNodes(nodes20000)).toBe(20_000);
    expect(countNodes(nodes20001)).toBe(20_001);
    const json20000 = JSON.stringify(nodes20000);
    const json20001 = JSON.stringify(nodes20001);
    expect(json20000.length).toBeLessThan(BODY_MAX);
    expect(json20001.length).toBeLessThan(BODY_MAX);

    expect(readLayout(nodes20000).ok).toBe(true);
    expect(parseLayoutJson(json20000).ok).toBe(true);
    const r20001 = parseLayoutJson(json20001);
    expect(r20001).toEqual({ ok: false, why: "it has too many nested items" });
    expect(readLayout(nodes20001)).toEqual({ ok: false, why: "it has too many nested items" });

    const depth16 = makeWithDepth(16);
    const depth17 = makeWithDepth(17);
    expect(maxContainerDepth(depth16)).toBe(16);
    expect(maxContainerDepth(depth17)).toBe(17);

    expect(readLayout(depth16).ok).toBe(true);
    expect(parseLayoutJson(JSON.stringify(depth16)).ok).toBe(true);
    expect(readLayout(depth17)).toEqual({ ok: false, why: "it is nested too deeply" });
    expect(parseLayoutJson(JSON.stringify(depth17))).toEqual({ ok: false, why: "it is nested too deeply" });
  });

  it("round-trips primitive settings arrays, settings keys, and v1/v2 state fields identically at 64, 65, 256, 257, and 1000 entries", () => {
    for (const n of [64, 65, 256, 257, 1000]) {
      const primArr = Array.from({ length: n }, (_, i) => i);
      const strArr = Array.from({ length: n }, (_, i) => `k${i}`);
      const manyKeys = Object.fromEntries(Array.from({ length: n }, (_, i) => [`f${i}`, i]));
      const dupInds = Array.from({ length: n }, (_, i) => (i % 2 === 0 ? "volume" : "ma20"));

      const v1 = docV1([
        {
          ...chart(1, 1),
          state: {
            symbol: "SPY",
            range: "1Y",
            size: "1D",
            inds: dupInds,
            settings: { levels: primArr, labels: strArr, nested: manyKeys },
            legacyExtra: primArr,
          },
        },
      ]);
      const r1 = parseLayoutJson(JSON.stringify(v1));
      expect(r1.ok, `v1 n=${n}`).toBe(true);
      if (!r1.ok) continue;
      const st1 = r1.doc.areas[0].tabs[0].state;
      expect(st1.inds, `v1 inds n=${n}`).toEqual(["volume", "ma20"]);
      expect(st1.settings, `v1 settings n=${n}`).toEqual({ levels: primArr, labels: strArr, nested: manyKeys });
      const r1Again = parseLayoutJson(JSON.stringify(r1.doc));
      expect(r1Again, `v1 round-trip n=${n}`).toEqual(r1);

      const v2 = {
        version: 2,
        cols: ["1fr"],
        rows: ["1fr"],
        areas: [
          {
            id: "a1",
            col: 1,
            row: 1,
            active: 0,
            tabs: [
              {
                id: "t1",
                panel: "chart",
                link: "1",
                state: { symbol: "QQQ", settings: { levels: primArr, nested: manyKeys } },
              },
            ],
          },
        ],
      };
      const r2 = parseLayoutJson(JSON.stringify(v2));
      expect(r2.ok, `v2 n=${n}`).toBe(true);
      if (!r2.ok) continue;
      expect(r2.doc.areas[0].tabs[0].state.settings, `v2 settings n=${n}`).toEqual({ levels: primArr, nested: manyKeys });
      const r2Again = parseLayoutJson(JSON.stringify(r2.doc));
      expect(r2Again, `v2 round-trip n=${n}`).toEqual(r2);
    }
  });

  it("names: 1 to 30 letters, digits, spaces or dashes, never a built-in's", () => {
    expect(nameProblem("My day-2")).toBeNull();
    for (const bad of ["", " x", "x".repeat(31), "<b>x</b>", "desk", "Charts 2X2"]) expect(nameProblem(bad)).not.toBeNull();
  });

  it("matches crates/web/src/layouts.rs bounds and panel types identically", async () => {
    const rust = await readFile(`${cwd()}/../crates/web/src/layouts.rs`);
    expect(LAYOUT_VERSION).toBe(2);
    expect(rust).toContain(`pub const VERSION: i64 = ${LAYOUT_VERSION};`);
    expect(rust).toContain(`pub const CAP: usize = ${CAP};`);
    expect(rust).toContain(`pub const DESC_MAX: usize = ${DESC_MAX};`);
    expect(rust).toContain(`pub const TRACKS_MAX: usize = ${TRACKS_MAX};`);
    expect(rust).toContain(`pub const AREAS_MAX: usize = ${AREAS_MAX};`);
    expect(rust).toContain(`pub const TABS_MAX: usize = ${TABS_MAX};`);
    expect(rust).toContain(`pub const PANELS_MAX: usize = ${PANELS_MAX};`);
    expect(BODY_MAX).toBe(64 * 1024);
  });

  it("counts Unicode code points identically to Rust for non-ASCII descriptions and bodies and refuses near-64 KB v1 layouts that normalize over 64 KB", () => {
    const emoji140 = "📈".repeat(DESC_MAX);
    expect(emoji140.length).toBe(280);
    expect(codePoints(emoji140)).toBe(140);
    expect(readLayout({ ...docV1([chart(1, 1)]), description: emoji140 }).ok).toBe(true);
    expect(readLayout({ ...docV1([chart(1, 1)]), description: "📈".repeat(DESC_MAX + 1) }).ok).toBe(false);

    expect(readLayout({ ...docV1([chart(1, 1)]), description: "日".repeat(DESC_MAX) }).ok).toBe(true);
    expect(readLayout({ ...docV1([chart(1, 1)]), description: "日".repeat(DESC_MAX + 1) }).ok).toBe(false);

    const emojiV2 = JSON.stringify({
      version: 2,
      cols: ["1fr"],
      rows: ["1fr"],
      areas: [
        {
          col: 1,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "chart", link: "1", state: {} },
            { id: "t2", panel: "chart", link: "1", state: { settings: { tag: "📈".repeat(40_000) } } },
          ],
        },
      ],
    });
    expect(emojiV2.length).toBeGreaterThan(BODY_MAX);
    expect(codePoints(emojiV2)).toBeLessThanOrEqual(BODY_MAX);
    expect(parseLayoutJson(emojiV2).ok).toBe(true);
    expect(
      parseLayoutJson(
        JSON.stringify({
          version: 2,
          cols: ["1fr"],
          rows: ["1fr"],
          areas: [{ col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "1", state: { settings: { tag: "📈".repeat(66_000) } } }] }],
        }),
      ).ok,
    ).toBe(false);

    const nearCapV1 = JSON.stringify({
      version: 1,
      cols: ["1fr"],
      rows: ["1fr"],
      areas: [{ id: "a1", panel: "chart", col: 1, row: 1, link: "1", state: { settings: { pad: "x".repeat(36_000) } } }],
    });
    expect(codePoints(nearCapV1)).toBeLessThan(BODY_MAX);
    const resV1 = parseLayoutJson(nearCapV1);
    expect(resV1.ok).toBe(false);
    if (!resV1.ok) expect(resV1.why).toContain("64 KB");
  });
});

describe("the extended panel registry", () => {
  it("registers group, description, availability, deduplicated cost and static SAMPLE preview with zero network fetches", () => {
    const spy = vi.spyOn(globalThis, "fetch");
    for (const id of PANEL_TYPES) {
      const e = REGISTRY[id];
      expect(e.id).toBe(id);
      expect(PANEL_GROUPS).toContain(e.group);
      expect(e.description.length).toBeGreaterThan(10);
      expect(e.available().ok).toBe(true);
      const pv = e.preview();
      expect(pv.querySelector(".cat-sample")?.textContent).toBe("SAMPLE");
      expect(pv.querySelectorAll("img").length).toBe(0);
    }
    expect(spy).not.toHaveBeenCalled();
    spy.mockRestore();

    const c1 = REGISTRY.chart.cost({ symbol: "NVDA", range: "5D", size: "5m" }, { schwabSignedIn: true });
    const c2 = REGISTRY.chart.cost({ symbol: "NVDA", range: "5D", size: "5m" }, { schwabSignedIn: true });
    const c3 = REGISTRY.chart.cost({ symbol: "AMD", range: "5D", size: "5m" }, { schwabSignedIn: true });
    expect(c1.map((x) => x.dedupKey)).toEqual(c2.map((x) => x.dedupKey));
    expect(c1[0].dedupKey).toBe(c3[0].dedupKey);
    expect(c1[1].dedupKey).not.toBe(c3[1].dedupKey);
  });
});

describe("the built-ins", () => {
  it("each read back by the reader, made from the panel registry, each with its own line", () => {
    expect(BUILT_IN_NAMES).toEqual(["MAIN", "READ", "DESK", "DUAL DESK", "TRADE", "DAY", "SWING", "CHARTS 2x2", "CHARTS 3x3", "WATCHLISTS", "ACCOUNT", "RESEARCH", "STOCK 1", "STOCK 2", "STOCK 3", "ORDER", "DAY TRADE", "STOCK"]);
    for (const n of BUILT_IN_NAMES) {
      const d = BUILT_INS[n];
      const r = readLayout(JSON.parse(JSON.stringify(d)));
      expect(r.ok, n).toBe(true);
      if (r.ok) expect(r.doc, n).toEqual(d);
      expect(d.description!.length, n).toBeLessThanOrEqual(140);
      expect(d.areas.every((a) => PANEL_TYPES.includes(a.panel))).toBe(true);
    }
    expect(counts(BUILT_INS["CHARTS 3x3"])).toEqual({ panels: 9, charts: 9 });
    expect(BUILT_INS["CHARTS 3x3"].areas.map((a) => a.link)).toEqual(["1", "1", "1", "2", "2", "2", "3", "3", "3"]);
    expect(BUILT_INS["CHARTS 2x2"].areas.filter((a) => a.panel === "chart").map((a) => a.link)).toEqual(["1", "2", "3", "none"]);
    expect(BUILT_INS.DAY.areas.map((a) => a.panel)).toEqual([
      "watchlist",
      "chart",
      "orderentry",
      "quotes",
      "orders",
      "askj",
      "level2",
      "trade",
    ]);
    expect(BUILT_INS.DAY.areas.filter((a) => a.panel === "chart").map((a) => a.state)).toEqual([
      { range: "1D", size: "1m" },
    ]);
    expect(BUILT_INS.SWING.areas.filter((a) => a.panel === "chart").map((a) => a.state)).toEqual([
      { range: "1Y", size: "1D" },
      { range: "5Y", size: "1W" },
    ]);
  });

  it("DESK is today's grid: the style sheet's columns, rows and areas", async () => {
    const css = await readFile(`${cwd()}/src/style.css`);
    expect(css).toContain("grid-template-columns: 235px minmax(0, 2.1fr) 310px 275px;");
    expect(css).toContain("grid-template-rows: minmax(0, 1fr) minmax(0, 1fr);");
    expect(css).toContain(`grid-template-areas: "watch chart level2 news" "watch chart trade claude";`);
    const d = BUILT_INS.DESK;
    expect(d.cols).toEqual(["235px", "2.1fr", "310px", "275px"]);
    expect(d.rows).toEqual(["1fr", "1fr"]);
    const at = Object.fromEntries(d.areas.map((a) => [a.panel, [a.col, a.row]]));
    expect(at).toEqual({ watchlist: [1, 1], chart: [2, 1], level2: [3, 1], trade: [3, 2], news: [4, 1], askj: [4, 2] });
    expect(d.areas.map((a) => a.panel)).toEqual(["watchlist", "chart", "level2", "trade", "news", "askj"]);
  });
});

describe("a panel's state in the address", () => {
  it("keeps exact v1 encoding for 1-tab areas and @active:state for multi-tab areas", () => {
    const s = { symbol: "BRK.B", range: "5D", size: "5m", type: "candles", inds: ["volume", "ma20"], ext: false };
    expect(encodeState("chart", s)).toBe("BRK.B~5D~5m~candles~volume,ma20~0");
    expect(decodeState("chart", encodeState("chart", s))).toEqual(s);
    expect(decodeState("chart", "<img>~5D~5m~nope~evil~1")).toEqual({ range: "5D", size: "5m", ext: true });
    expect(encodeState("watchlist", { list: 3 })).toBe("3");
    expect(decodeState("watchlist", "3")).toEqual({ list: 3 });
    expect(encodeState("news", { filter: "fed", symbol: "NVDA" })).toBe("fed~NVDA");
    expect(decodeState("news", "fed~NVDA")).toEqual({ filter: "fed", symbol: "NVDA" });
    expect(encodeState("books", {})).toBeNull();

    const multi = syncArea({
      id: "a2",
      col: 2,
      row: 1,
      colSpan: 1,
      rowSpan: 1,
      active: 1,
      tabs: [
        { id: "t1", panel: "chart", link: "1", state: {} },
        { id: "t2", panel: "news", link: "1", state: {} },
      ],
    });
    const enc = encodeArea(multi, { filter: "fed", symbol: "NVDA" });
    expect(enc).toBe("@1:fed~NVDA");
    expect(decodeArea(multi, enc)).toEqual({ active: 1, state: { filter: "fed", symbol: "NVDA" } });
  });
});

describe("resizing", () => {
  it("moves the gap, keeps each track's smallest size, fr tracks keep their share", () => {
    expect(resizeTracks(["1fr", "1fr"], [500, 500], 0, 100, [100, 100])).toEqual(["1.2fr", "0.8fr"]);
    expect(resizeTracks(["1fr", "1fr"], [500, 500], 0, 900, [100, 320])).toEqual(["1.36fr", "0.64fr"]);
    expect(resizeTracks(["250px", "1fr", "330px"], [250, 860, 330], 0, 50, [180, 320, 220])).toEqual(["300px", "1fr", "330px"]);
    expect(resizeTracks(["250px", "1fr", "330px"], [250, 860, 330], 0, -200, [180, 320, 220])[0]).toBe("180px");
  });

  it("the smallest sizes come from all tabs in each track", () => {
    expect(trackMins(BUILT_INS.DESK, "col")).toEqual([180, REGISTRY.chart.minW, 240, 240]);
    expect(trackMins(BUILT_INS.DESK, "row")).toEqual([180, 220]);
  });
});

describe("the grid's own rules", () => {
  it("only on a desktop; every area placed; the open box's row grows with it", () => {
    const d = BUILT_INS["CHARTS 3x3"];
    const css = gridCss(d);
    expect(css.startsWith("@media (min-width: 1100px) {")).toBe(true);
    expect(css).toContain("grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) minmax(0, 1fr)");
    for (const a of d.areas) expect(css).toContain(`[data-area="${a.id}"] { grid-area: ${a.row} / ${a.col} / span 1 / span 1; }`);
    expect(css).not.toContain("ob-open");
    const open = gridCss(d, d.areas[4]);
    const rows = /#app\.ob-open \.ws-grid\.ws-lay \{ grid-template-rows: ([^;]+);/.exec(open)![1];
    expect(rows).toBe("calc((100vh - 48px) * 0.3333) minmax(calc((100vh - 48px) * 0.3333), max-content) calc((100vh - 48px) * 0.3333)");
    expect(open).toContain("grid-template-columns: minmax(0, 1fr) minmax(620px, 1fr) minmax(0, 1fr)");
  });

  it("a symbol, range, indicator or active-tab switch is not a change of structure; a move, tab change, lock or link is", () => {
    const d = JSON.parse(JSON.stringify(BUILT_INS.TRADE)) as LayoutDoc;
    const s0 = structureOf(d);
    d.areas[1].state = { symbol: "NVDA", range: "5D", size: "5m", inds: ["rsi"] };
    expect(structureOf(d)).toBe(s0);
    d.areas[1].link = "2";
    expect(structureOf(d)).not.toBe(s0);
  });
});

describe("stars and checkmarks", () => {
  it("starred first in each group; unchecked leave the Pick list but not the library; MAIN, DESK and the open one always shown", () => {
    const saved = [
      { name: "Mine", doc: BUILT_INS.TRADE, description: "" },
      { name: "Alpha", doc: BUILT_INS.DAY, description: "" },
    ];
    const marks = { starred: ["Alpha", "SWING"], hidden: ["DAY", "Mine", "MAIN", "DESK", "TRADE"] };
    const all = orderedNames(saved, marks, false, "TRADE");
    expect(all.map((r) => r.name)).toEqual(["SWING", "MAIN", "READ", "DESK", "DUAL DESK", "TRADE", "DAY", "CHARTS 2x2", "CHARTS 3x3", "WATCHLISTS", "ACCOUNT", "RESEARCH", "STOCK 1", "STOCK 2", "STOCK 3", "ORDER", "DAY TRADE", "STOCK", "Alpha", "Mine"]);
    expect(orderedNames(saved, marks, true, "TRADE").map((r) => r.name)).toEqual(["SWING", "MAIN", "READ", "DESK", "DUAL DESK", "TRADE", "CHARTS 2x2", "CHARTS 3x3", "WATCHLISTS", "ACCOUNT", "RESEARCH", "STOCK 1", "STOCK 2", "STOCK 3", "ORDER", "DAY TRADE", "STOCK", "Alpha"]);
  });
});
