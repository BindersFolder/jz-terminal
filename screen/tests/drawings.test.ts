import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  drawingProblems,
  intraTimeOk,
  timeOk,
  capProblem,
  snap,
  priceAtIndex,
  priceAtLatest,
  indexOfDate,
  upsert,
  removeById,
  pricesOf,
  type Bar,
  type Drawing,
} from "../src/drawings/model";
import { loadDrawings, createDrawing, updateDrawing, deleteDrawing } from "../src/drawings/client";
import { drawingLabel } from "../src/drawings/layer";

const P = (time: string, price: number) => ({ time, price });

describe("drawing checks, before anything is sent", () => {
  it("each kind takes its number of points", () => {
    expect(drawingProblems({ kind: "level", points: [P("2026-11-02", 30)], text: "" })).toEqual([]);
    expect(drawingProblems({ kind: "note", points: [P("2026-11-02", 30)], text: "hi" })).toEqual([]);
    expect(drawingProblems({ kind: "trendline", points: [P("2026-11-02", 30), P("2026-11-09", 31)], text: "" })).toEqual([]);
    expect(drawingProblems({ kind: "box", points: [P("2026-11-02", 30), P("2026-11-09", 31)], text: "" })).toEqual([]);
    expect(drawingProblems({ kind: "level", points: [P("2026-11-02", 30), P("2026-11-03", 30)], text: "" })[0]).toContain("1 point");
    expect(drawingProblems({ kind: "note", points: [], text: "" })[0]).toContain("1 point");
    expect(drawingProblems({ kind: "trendline", points: [P("2026-11-02", 30)], text: "" })[0]).toContain("2 points");
    expect(drawingProblems({ kind: "box", points: [P("2026-11-02", 30)], text: "" })[0]).toContain("2 points");
    expect(drawingProblems({ kind: "circle" as any, points: [], text: "" })[0]).toContain("not a kind");
  });
  it("text over 200 characters is refused", () => {
    expect(drawingProblems({ kind: "note", points: [P("2026-11-02", 30)], text: "x".repeat(200) })).toEqual([]);
    expect(drawingProblems({ kind: "note", points: [P("2026-11-02", 30)], text: "x".repeat(201) })[0]).toContain("201 characters");
  });
  it("prices must be finite and above zero; dates YYYY-MM-DD", () => {
    for (const bad of [0, -1, NaN, Infinity, "30" as any])
      expect(drawingProblems({ kind: "level", points: [P("2026-11-02", bad)], text: "" })[0]).toContain("above $0");
    for (const bad of ["2026-11-2", "11/02/2026", "2026-02-30", "", "2026-11-02T00:00:00Z"])
      expect(drawingProblems({ kind: "level", points: [P(bad, 30)], text: "" })[0]).toContain("YYYY-MM-DD");
  });
  it("no new drawing past the symbol's cap", () => {
    const d = { kind: "level" as const, points: [P("2026-11-02", 30)], text: "" };
    expect(drawingProblems(d, { count: 99, cap: 100 })).toEqual([]);
    expect(drawingProblems(d, { count: 100, cap: 100 })[0]).toContain("most it can hold (100)");
    expect(capProblem(3, 3)).toContain("Delete one");
    expect(capProblem(2, 3)).toBeNull();
  });
});

describe("snapping to the nearest candle's open, high, low or close", () => {
  const bar: Bar = { time: "2026-11-02", open: 30, high: 32, low: 29, close: 31 };
  const y = (p: number) => (40 - p) * 30;
  it("within 8 px it takes that price", () => {
    expect(snap(32.5, y(32) + 5, bar, y)).toEqual({ price: 32, snapped: "high" });
    expect(snap(28.3, y(29) + 7, bar, y)).toEqual({ price: 29, snapped: "low" });
    expect(snap(31.0, y(31) - 8, bar, y)).toEqual({ price: 31, snapped: "close" });
    const tight: Bar = { time: "2026-11-03", open: 30, high: 30.2, low: 29.9, close: 30.1 };
    expect(snap(30.05, y(30) - 1, tight, y)).toEqual({ price: 30, snapped: "open" });
    expect(snap(30.05, y(30.1) + 1, tight, y)).toEqual({ price: 30.1, snapped: "close" });
  });
  it("beyond it, the pointer's own price in cents", () => {
    expect(snap(33.456, y(32) - 9, bar, y)).toEqual({ price: 33.46, snapped: null });
    expect(snap(35.001, y(35.001), bar, y)).toEqual({ price: 35, snapped: null });
    expect(snap(12.345, 0, null, y)).toEqual({ price: 12.35, snapped: null });
  });
});

describe("a trendline's price at the latest bar, by bar index", () => {
  const bars = ["2026-11-02", "2026-11-03", "2026-11-04", "2026-11-05", "2026-11-06", "2026-11-09", "2026-11-10"].map((time) => ({ time }));
  it("extends by bars, not calendar days", () => {
    const pts = [P("2026-11-02", 10), P("2026-11-04", 12)];
    expect(priceAtIndex(pts, bars, 6)).toBeCloseTo(16, 10);
    expect(priceAtLatest(pts, bars)).toBeCloseTo(16, 10);
    expect(priceAtLatest(pts, bars)).not.toBeCloseTo(18, 5);
  });
  it("a point whose date is not a loaded bar stands on the nearest bar by date", () => {
    expect(indexOfDate(bars, "2026-11-07")).toBe(4);
    expect(indexOfDate(bars, "2026-11-08")).toBe(5);
    expect(indexOfDate(bars, "2026-10-01")).toBe(0);
    expect(indexOfDate(bars, "2027-01-01")).toBe(6);
    const pts = [P("2026-11-02", 10), P("2026-11-08", 15)];
    expect(priceAtLatest(pts, bars)).toBeCloseTo(16, 10);
    const shown = pricesOf({ kind: "trendline", points: pts }, bars);
    expect(shown.map((s) => s[1])).toEqual([10, 15, 16]);
    expect(shown[2][0]).toContain("2026-11-10");
  });
});

describe("the list of drawings", () => {
  it("adds, replaces and removes by id", () => {
    const a = { id: 1, text: "a" } as Drawing;
    const b = { id: 2, text: "b" } as Drawing;
    let l = upsert(upsert([], a), b);
    l = upsert(l, { ...a, text: "a2" });
    expect(l.map((d) => d.text)).toEqual(["a2", "b"]);
    expect(removeById(l, 1).map((d) => d.id)).toEqual([2]);
  });
});

function fakeServer() {
  const rows = new Map<number, Drawing>();
  let next = 1;
  const calls: string[] = [];
  const answer = (status: number, data: unknown) => ({ status, json: async () => data });
  const fetchFn = vi.fn(async (path: string, init?: RequestInit) => {
    calls.push(path);
    const u = new URL(path, "http://station.local");
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : null;
    if (method === "GET" && u.pathname === "/api/drawings") {
      const symbol = u.searchParams.get("symbol");
      const timeframe = u.searchParams.get("timeframe");
      const drawings = [...rows.values()].filter((d) => d.symbol === symbol && (d.timeframe === timeframe || (timeframe === "INTRA" && d.timeframe === "1D" && d.kind === "level")));
      return answer(200, { symbol, timeframe, cap: 100, total: [...rows.values()].filter((d) => d.symbol === symbol).length, drawings, overlays: [{ name: "QQQ 200-day average (bot1 core's trend switch)", strategy: "bot1", kind: "level", price: 31, src: "table bot1_signals, rows symbol=QQQ" }], src: `table drawings, rows symbol=${symbol} timeframe=${timeframe}` });
    }
    if (method !== "POST" || (init?.headers as any)?.["x-station"] !== "1") return answer(400, { error: "bad request" });
    if (u.pathname === "/api/drawings") {
      if ("author" in body) return answer(400, { error: "the author is set by the server" });
      const now = "2026-11-27T15:00:00Z";
      const d: Drawing = { id: next++, symbol: body.symbol, timeframe: body.timeframe, kind: body.kind, points: body.points, text: body.text, author: "jeszie", created_at: now, updated_at: now, watch_id: null, src: "" };
      d.src = `table drawings, row id=${d.id}`;
      rows.set(d.id, d);
      return answer(200, { drawing: d });
    }
    const m = u.pathname.match(/^\/api\/drawings\/(\d+)(\/delete)?$/);
    if (m) {
      const id = Number(m[1]);
      const d = rows.get(id);
      if (!d) return answer(404, { error: `There is no drawing ${id}.` });
      if (m[2]) {
        rows.delete(id);
        return answer(200, { deleted: true, id });
      }
      if (body.points.length !== d.points.length) return answer(400, { error: "A drawing keeps its number of points." });
      const nd = { ...d, points: body.points, text: body.text, updated_at: "2026-11-27T15:05:00Z" };
      rows.set(id, nd);
      return answer(200, { drawing: nd });
    }
    return answer(404, { error: "no such page" });
  });
  return { fetchFn, calls };
}

describe("a saved drawing comes back on reload", () => {
  let server: ReturnType<typeof fakeServer>;
  beforeEach(() => {
    server = fakeServer();
    vi.stubGlobal("fetch", server.fetchFn);
  });
  afterEach(() => vi.unstubAllGlobals());

  it("create, reload, move, edit and delete all round-trip through the server", async () => {
    const made = await createDrawing("GLDM", { kind: "trendline", points: [P("2026-11-02", 30.12), P("2026-11-09", 31.5)], text: "neckline" });
    expect(made.ok).toBe(true);
    if (!made.ok) return;
    const id = made.value.id;

    let again = await loadDrawings("GLDM");
    expect(again.ok).toBe(true);
    if (!again.ok) return;
    expect(again.value.cap).toBe(100);
    expect(again.value.drawings).toHaveLength(1);
    const back = again.value.drawings[0];
    expect(back).toMatchObject({ id, kind: "trendline", points: [P("2026-11-02", 30.12), P("2026-11-09", 31.5)], text: "neckline", author: "jeszie", watch_id: null });
    const other = await loadDrawings("QQQ");
    expect(other.ok && other.value.drawings.length).toBe(0);

    const moved = await updateDrawing(id, { points: [P("2026-11-03", 30.5), P("2026-11-10", 32)], text: "neckline, moved" });
    expect(moved.ok).toBe(true);
    again = await loadDrawings("GLDM");
    expect(again.ok && again.value.drawings[0]).toMatchObject({ id, points: [P("2026-11-03", 30.5), P("2026-11-10", 32)], text: "neckline, moved" });

    const wrong = await updateDrawing(id, { points: [P("2026-11-03", 30.5)], text: "" });
    expect(wrong).toEqual({ ok: false, error: "A drawing keeps its number of points." });

    const gone = await deleteDrawing(id);
    expect(gone).toEqual({ ok: true, value: id });
    again = await loadDrawings("GLDM");
    expect(again.ok && again.value.drawings.length).toBe(0);
    expect(await deleteDrawing(id)).toEqual({ ok: false, error: `There is no drawing ${id}.` });

    for (const c of server.calls) expect(c.startsWith("/api/drawings")).toBe(true);
    expect(server.calls.filter((c) => c.includes("?")).every((c) => c.includes("timeframe=1D"))).toBe(true);
  });
});

describe("no HTML from a drawing's text", () => {
  it("the label shows the text as text", () => {
    const evil = "<img src=x onerror=alert(1)>";
    const el = drawingLabel({ id: 7, kind: "note", points: [P("2026-11-02", 30)], text: evil, author: "claude" }, [{ time: "2026-11-02" }]);
    document.body.appendChild(el);
    expect(el.querySelector("img")).toBeNull();
    expect(document.querySelector("img")).toBeNull();
    expect(el.querySelector(".d-text")?.textContent).toBe(evil);
    expect(el.querySelector(".d-author")?.textContent).toBe("Claude's");
    expect(el.textContent).toContain("$30.00");
    el.remove();
  });
});

describe("no path from a drawing to an order", async () => {
  const { readFileSync, readdirSync } = await import(/* @vite-ignore */ "node:" + "fs");
  const root: string = (globalThis as any).process.cwd();
  const dir = `${root}/src/drawings`;
  const files: string[] = readdirSync(dir).filter((f: string) => f.endsWith(".ts"));
  const read = (f: string) => readFileSync(`${dir}/${f}`, "utf8") as string;

  it("the drawing files never mention the ticket", () => {
    expect(files.sort()).toEqual(["client.ts", "layer.ts", "model.ts", "panel.ts"]);
    for (const f of files) {
      const s = read(f);
      expect(s, f).not.toContain("/api/ticket");
      expect(s, f).not.toContain("/ticket");
      expect(s, f).not.toMatch(/\/api\/orders?\b/);
    }
  });

  it("the drawing parts of the Market page never mention the ticket", () => {
    const m = readFileSync(`${root}/src/pages/market.ts`, "utf8") as string;
    const parts = [...m.matchAll(/\/\/ drawings: begin([\s\S]*?)\/\/ drawings: end/g)].map((x) => x[1]);
    expect(parts.length).toBeGreaterThanOrEqual(3);
    for (const p of parts) expect(p).not.toContain("ticket");
    for (const line of m.split("\n").filter((l) => /draw/i.test(l))) expect(line).not.toContain("ticket");
  });

  it("the client only calls /api/drawings", () => {
    const s = read("client.ts");
    const paths = [...s.matchAll(/["'`](\/[^"'`]*)/g)].map((x) => x[1]);
    expect(paths.length).toBeGreaterThanOrEqual(4);
    for (const p of paths) expect(p.startsWith("/api/drawings")).toBe(true);
  });
});

describe("the tools on a stand-in chart (jsdom cannot draw the real one)", () => {
  afterEach(() => vi.unstubAllGlobals());
  it("a level snaps and saves; a line drags; a move saves; a refused delete puts the drawing back", async () => {
    const { mountDrawings, drawingHosts } = await import("../src/drawings/panel");
    const server = fakeServer();
    vi.stubGlobal("fetch", server.fetchFn);
    const bars = Array.from({ length: 10 }, (_, i) => ({ time: `2026-11-${String(i + 2).padStart(2, "0")}`, open: 30, high: 32, low: 29, close: 31 }));
    const ts = { logicalToCoordinate: (l: number) => l * 50, coordinateToLogical: (x: number) => x / 50, width: () => 500, subscribeVisibleLogicalRangeChange() {}, unsubscribeVisibleLogicalRangeChange() {} };
    const chart: any = { timeScale: () => ts };
    const series: any = { priceToCoordinate: (p: number) => (40 - p) * 30, coordinateToPrice: (y: number) => 40 - y / 30 };
    const box = document.createElement("div");
    const host = drawingHosts();
    document.body.append(host.tools, box, host.info);
    const undo = mountDrawings({ symbol: "GLDM", chart, series, bars, box, tools: host.tools, info: host.info });
    const settle = () => new Promise((r) => setTimeout(r, 40));
    await settle();
    const btn = (t: string) => [...host.tools.querySelectorAll("button"), ...host.info.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    const layer = box.querySelector(".draw-layer") as HTMLElement;
    const PE: any = (globalThis as any).PointerEvent ?? MouseEvent;
    const ev = (el: Element, type: string, x: number, y: number) => el.dispatchEvent(new PE(type, { clientX: x, clientY: y, bubbles: true }));
    expect(layer.classList.contains("active")).toBe(false);

    btn("Level").click();
    expect(layer.classList.contains("active")).toBe(true);
    ev(layer, "pointerdown", 100, 242);
    await settle();
    let r = await loadDrawings("GLDM");
    expect(r.ok && r.value.drawings[0]).toMatchObject({ kind: "level", points: [P("2026-11-04", 32)], author: "jeszie" });
    expect(host.info.textContent).toContain("Watch below");

    btn("Line").click();
    ev(layer, "pointerdown", 0, 300);
    ev(layer, "pointermove", 200, 200);
    ev(layer, "pointerup", 200, 200);
    await settle();
    r = await loadDrawings("GLDM");
    expect(r.ok && r.value.drawings[1].points).toEqual([P("2026-11-02", 30), P("2026-11-06", 33.33)]);
    expect(box.querySelector(".draw-labels")?.textContent).toContain("latest $");

    const hit = box.querySelector('.hit[data-id="2"]') as Element;
    ev(hit, "pointerdown", 100, 250);
    ev(layer, "pointermove", 150, 220);
    ev(layer, "pointerup", 150, 220);
    await settle();
    r = await loadDrawings("GLDM");
    expect(r.ok && r.value.drawings[1].points).toEqual([P("2026-11-03", 31), P("2026-11-07", 34.33)]);

    const ov = box.querySelector("button.ov-label") as HTMLElement;
    expect(ov.dataset.src).toBe("table bot1_signals, rows symbol=QQQ");
    const press = new PE("pointerdown", { clientX: 5, clientY: 270, bubbles: true, cancelable: true });
    ov.dispatchEvent(press);
    expect(press.defaultPrevented).toBe(false);
    expect((box.querySelector('.d-label[data-id="2"]') as HTMLElement).dataset.src).toBe("table drawings, row id=2");

    server.fetchFn.mockImplementationOnce(async () => ({ status: 500, json: async () => ({ error: "The store is read-only." }) }));
    btn("Delete").click();
    await settle();
    expect(host.info.querySelector(".note.bad")?.textContent).toBe("The store is read-only.");
    expect(host.info.textContent).toContain("2 of 100 drawings");
    expect(document.querySelector("a")).toBeNull();
    undo();
    expect(box.querySelector(".draw-layer")).toBeNull();
  });

  it("a drawing saved before the first read answers is not hidden by that read's older list: the save waits for it", async () => {
    const { mountDrawings, drawingHosts } = await import("../src/drawings/panel");
    let answer: () => void = () => {};
    const held = new Promise<void>((r) => (answer = r));
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      calls.push(`${init.method ?? "GET"} ${path}`);
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (init.method === "POST") {
        const b = JSON.parse(String(init.body));
        return ok({ drawing: { id: 7, symbol: "GLDM", timeframe: "1D", kind: b.kind, points: b.points, text: "", author: "jeszie", hidden: false, src: "table drawings, row id=7" } });
      }
      await held;
      return ok({ drawings: [], overlays: [], cap: 100, src: "table drawings" });
    });
    const bars = Array.from({ length: 10 }, (_, i) => ({ time: `2026-11-${String(i + 2).padStart(2, "0")}`, open: 30, high: 32, low: 29, close: 31 }));
    const ts = { logicalToCoordinate: (l: number) => l * 50, coordinateToLogical: (x: number) => x / 50, width: () => 500, subscribeVisibleLogicalRangeChange() {}, unsubscribeVisibleLogicalRangeChange() {} };
    const chart: any = { timeScale: () => ts };
    const series: any = { priceToCoordinate: (p: number) => (40 - p) * 30, coordinateToPrice: (y: number) => 40 - y / 30 };
    const box = document.createElement("div");
    const host = drawingHosts();
    document.body.append(host.tools, box, host.info);
    const undo = mountDrawings({ symbol: "GLDM", chart, series, bars, box, tools: host.tools, info: host.info });
    const settle = () => new Promise((r) => setTimeout(r, 40));
    const btn = (t: string) => [...host.tools.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    const layer = box.querySelector(".draw-layer") as HTMLElement;
    btn("Level").click();
    layer.dispatchEvent(new MouseEvent("pointerdown", { clientX: 100, clientY: 242, bubbles: true }));
    await settle();
    expect(calls).toEqual(["GET /api/drawings?symbol=GLDM&timeframe=1D"]);
    expect(host.info.textContent).toContain("Saving once the drawings have been read…");
    answer();
    await settle();
    expect(calls).toEqual(["GET /api/drawings?symbol=GLDM&timeframe=1D", "POST /api/drawings"]);
    expect(host.info.textContent).toContain("1 of 100 drawings");
    expect(host.info.querySelector(".draw-items")?.textContent).toContain("Level");
    expect(host.info.textContent).not.toContain("Saving once");
    undo();
  });

  it("a first read that does not answer holds the save 5 seconds at most: it is saved, said, and read again once that read answers", async () => {
    const { mountDrawings, drawingHosts, SLOW_WORDS } = await import("../src/drawings/panel");
    let answer: () => void = () => {};
    const held = new Promise<void>((r) => (answer = r));
    const calls: string[] = [];
    let saved: unknown[] = [];
    let first = true;
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      calls.push(`${init.method ?? "GET"} ${path}`);
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (init.method === "POST") {
        const b = JSON.parse(String(init.body));
        const d = { id: 7, symbol: "GLDM", timeframe: "1D", kind: b.kind, points: b.points, text: "", author: "jeszie", hidden: false, src: "table drawings, row id=7" };
        saved = [d];
        return ok({ drawing: d });
      }
      if (first) {
        first = false;
        await held;
        return ok({ drawings: [], overlays: [], cap: 100, src: "table drawings" });
      }
      return ok({ drawings: saved, overlays: [], cap: 100, src: "table drawings" });
    });
    const bars = Array.from({ length: 10 }, (_, i) => ({ time: `2026-11-${String(i + 2).padStart(2, "0")}`, open: 30, high: 32, low: 29, close: 31 }));
    const ts = { logicalToCoordinate: (l: number) => l * 50, coordinateToLogical: (x: number) => x / 50, width: () => 500, subscribeVisibleLogicalRangeChange() {}, unsubscribeVisibleLogicalRangeChange() {} };
    const chart: any = { timeScale: () => ts };
    const series: any = { priceToCoordinate: (p: number) => (40 - p) * 30, coordinateToPrice: (y: number) => 40 - y / 30 };
    const box = document.createElement("div");
    const host = drawingHosts();
    document.body.append(host.tools, box, host.info);
    const undo = mountDrawings({ symbol: "GLDM", chart, series, bars, box, tools: host.tools, info: host.info });
    const settle = (ms = 40) => new Promise((r) => setTimeout(r, ms));
    const btn = (t: string) => [...host.tools.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    btn("Level").click();
    (box.querySelector(".draw-layer") as HTMLElement).dispatchEvent(new MouseEvent("pointerdown", { clientX: 100, clientY: 242, bubbles: true }));
    await settle(4_000);
    expect(calls).toEqual(["GET /api/drawings?symbol=GLDM&timeframe=1D"]);
    await settle(1_200);
    expect(calls).toEqual(["GET /api/drawings?symbol=GLDM&timeframe=1D", "POST /api/drawings"]);
    expect(host.info.textContent).toContain(SLOW_WORDS);
    expect(host.info.textContent).toContain("1 of 100 drawings");
    answer();
    await settle();
    expect(calls).toEqual(["GET /api/drawings?symbol=GLDM&timeframe=1D", "POST /api/drawings", "GET /api/drawings?symbol=GLDM&timeframe=1D"]);
    expect(host.info.textContent).toContain("1 of 100 drawings");
    expect(host.info.textContent).not.toContain(SLOW_WORDS);
    undo();
  }, 15_000);
});

describe("intraday drawings", () => {
  afterEach(() => vi.unstubAllGlobals());
  const bars = ["10:25", "10:30", "10:35", "10:40"].map((t) => ({ time: `2026-12-16T${t}`, open: 30, high: 32, low: 29, close: 31 }));
  const daily = [{ ...bars[0], time: "2026-12-16" }];
  const draft = { kind: "level" as const, points: [P(bars[0].time, 30)], text: "" };

  it("requires canonical minutes and maps times to the containing candle", () => {
    expect(intraTimeOk(bars[0].time)).toBe(true);
    expect(timeOk(bars[0].time)).toBe(false);
    expect(timeOk(bars[0].time, "INTRA")).toBe(true);
    expect(drawingProblems(draft, undefined, "INTRA")).toEqual([]);
    for (const t of ["2026-12-16", "2026-12-16T9:05", "2026-12-16T24:00", "2026-12-16 10:30", "2026-02-29T10:30"]) {
      expect(intraTimeOk(t)).toBe(false);
      expect(drawingProblems({ ...draft, points: [P(t, 30)] }, undefined, "INTRA")).toEqual([`"${t}" is not a time written YYYY-MM-DDTHH:MM.`]);
    }
    const t = "2026-12-16T10:34";
    expect(indexOfDate(bars, t)).toBe(1);
    expect(indexOfDate([], t)).toBe(-1);
    expect(indexOfDate(bars, "2026-12-16T09:30")).toBe(0);
    const line = { kind: "trendline" as const, points: [P(bars[0].time, 30), P(t, 31)] };
    expect(pricesOf(line, bars)).toEqual([["2026-12-16 10:25", 30], ["2026-12-16 10:34", 31], ["latest bar 2026-12-16 10:40", 33]]);
    expect(pricesOf(line, bars.slice(1))).toHaveLength(2);
    expect(pricesOf({ kind: "trendline", points: [P(bars[1].time, 30), P("2026-12-16T12:00", 31)] }, bars.slice(0, 3))).toHaveLength(2);
    expect(pricesOf(line, [])).toHaveLength(2);
  });

  async function stand(timeframe = "INTRA") {
    const { mountDrawings, drawingHosts } = await import("../src/drawings/panel");
    const ts = { logicalToCoordinate: (l: number) => l * 50, coordinateToLogical: (x: number) => x / 50, width: () => 500, subscribeVisibleLogicalRangeChange() {}, unsubscribeVisibleLogicalRangeChange() {} };
    const chart: any = { timeScale: () => ts };
    const series: any = { priceToCoordinate: (p: number) => (40 - p) * 30, coordinateToPrice: (y: number) => 40 - y / 30 };
    const box = document.createElement("div");
    const host = drawingHosts();
    const undo = mountDrawings({ ...host, symbol: "XLY", chart, series, bars: daily, box, timeframe });
    const frame = (tf: string) => undo.setFrame({ series, timeframe: tf, bars: tf === "1D" ? daily : bars, daily, aggregated: false, readonly: false, barSecs: 300 });
    frame(timeframe);
    const btn = (t: string) => [...host.tools.querySelectorAll("button"), ...host.info.querySelectorAll("button")].find((b) => b.textContent === t)!;
    const layer = box.querySelector(".draw-layer")!;
    const ev = (type: string, x: number, y: number, target = layer) => target.dispatchEvent(new MouseEvent(type, { clientX: x, clientY: y, bubbles: true }));
    return { ...host, box, undo, frame, btn, ev };
  }
  const settle = () => new Promise((r) => setTimeout(r, 45));

  it("moves a daily level without changing its date, watches levels only and preserves inputs on refresh", async () => {
    const server = fakeServer();
    vi.stubGlobal("fetch", server.fetchFn);
    await createDrawing("XLY", { ...draft, points: [P("2026-12-10", 30)] });
    const { box, info, undo, btn, ev, frame } = await stand();
    await settle();
    expect(server.calls.filter((c) => c.includes("?"))).toHaveLength(1);
    expect(info.querySelector(".draw-list")?.textContent).toContain("1D");
    btn("Crosshair").click();
    ev("pointerdown", 50, 300, box.querySelector('.hit[data-id="1"]')!);
    ev("pointermove", 100, 240);
    undo.syncBars(bars, daily);
    ev("pointerup", 100, 240);
    await settle();
    const r = await loadDrawings("XLY");
    expect(r.ok && r.value.drawings[0].points).toEqual([P("2026-12-10", 32)]);
    expect(info.querySelector(".draw-sel")?.textContent).toContain("1D");
    btn("Level").click();
    ev("pointerdown", 50, 300);
    await settle();
    expect(btn("Watch above")).toBeDefined();
    expect(btn("Watch below")).toBeDefined();
    btn("Edit label").click();
    const edit = info.querySelector("input")!;
    edit.value = "label";
    undo.syncBars(bars, daily);
    frame("INTRA");
    expect(info.querySelector("input")).toBe(edit);
    btn("Cancel").click();
    btn("Line").click();
    ev("pointerdown", 0, 300);
    undo.syncBars(bars, daily);
    ev("pointermove", 100, 240);
    ev("pointerup", 100, 240);
    await settle();
    expect(info.querySelector(".draw-sel")?.textContent).toContain("10:35");
    expect(info.textContent).not.toContain("Watch");
    btn("Note").click();
    ev("pointerdown", 50, 300);
    const note = info.querySelector("input")!;
    note.value = "keep";
    undo.syncBars(bars, daily);
    frame("INTRA");
    expect(info.querySelector("input")?.value).toBe("keep");
    expect(info.textContent).toContain("2026-12-16 10:30");
    frame("1D");
    await settle();
    expect(info.querySelector("input")).toBeNull();
    expect(info.textContent).toContain("1 shown (3 of 100 drawings)");
    undo();
  });

  it("ignores a late daily response and hides off-window shapes except levels", async () => {
    const server = fakeServer();
    vi.stubGlobal("fetch", server.fetchFn);
    const points = [P("2026-12-16T10:45", 30), P("2026-12-16T10:50", 31)];
    for (const kind of ["box", "trendline", "note", "level"] as const)
      await createDrawing("XLY", { kind, points: kind === "note" || kind === "level" ? points.slice(0, 1) : points, text: kind }, "INTRA");
    await createDrawing("XLY", { kind: "trendline", points: [P("2026-12-16T09:30", 29), P("2026-12-16T10:30", 31)], text: "partial" }, "INTRA");
    await createDrawing("XLY", { kind: "trendline", points: [P("2026-12-16T10:31", 30), P("2026-12-16T10:33", 31)], text: "samebar" }, "INTRA");
    let release!: () => void;
    const gate = new Promise<void>((resolve) => (release = resolve));
    server.fetchFn.mockImplementationOnce(async () => {
      await gate;
      return { status: 200, json: async () => ({ drawings: [] }) };
    });
    const { frame, undo, box, info } = await stand("1D");
    frame("INTRA");
    await settle();
    release();
    await settle();
    expect(info.textContent).toContain("6 of 100 drawings");
    expect(box.querySelectorAll(".shape:not(.ext)")).toHaveLength(2);
    expect(box.querySelector('.hit[data-id="4"]')).not.toBeNull();
    expect(box.querySelector('.hit[data-id="5"]')).toBeNull();
    expect([...box.querySelectorAll('.d-label[data-id="6"]')].map((e) => e.textContent).join(" ")).not.toContain("latest");
    undo();
  });

  it("marks initial read done even when an interleaved failure triggers refresh", async () => {
    vi.useFakeTimers();
    try {
      let releaseFirst!: () => void;
      const firstGate = new Promise<void>((resolve) => (releaseFirst = resolve));
      const calls: string[] = [];
      let getCount = 0;
      let postCount = 0;
      vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
        calls.push(`${init.method ?? "GET"} ${path}`);
        if ((init.method ?? "GET") === "GET") {
          getCount++;
          if (getCount === 1) await firstGate;
          return new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, total: 0, src: "table drawings" }), { status: 200 });
        }
        postCount++;
        if (postCount === 1) return new Response(JSON.stringify({ error: "temporary failure" }), { status: 500 });
        const b = JSON.parse(String(init.body));
        return new Response(JSON.stringify({ drawing: { id: 9, symbol: "XLY", timeframe: b.timeframe, kind: b.kind, points: b.points, text: b.text, author: "jeszie", hidden: false, src: "table drawings, row id=9" } }), { status: 200 });
      });
      const { box, info, undo, btn, ev } = await stand("INTRA");
      btn("Level").click();
      ev("pointerdown", 50, 300);
      await vi.advanceTimersByTimeAsync(5_100);
      expect(getCount).toBe(2);
      releaseFirst();
      await vi.advanceTimersByTimeAsync(20);
      calls.length = 0;
      expect(btn("Level").getAttribute("aria-pressed")).toBe("true");
      ev("pointerdown", 100, 270);
      await vi.advanceTimersByTimeAsync(20);
      expect(info.textContent).not.toContain("Saved before the drawings could be read");
      expect(calls).toEqual(["POST /api/drawings"]);
      expect(box.querySelector(".draw-layer")).not.toBeNull();
      undo();
    } finally {
      vi.useRealTimers();
    }
  });

  it("clamps canvas hline/hray labels inside the viewport when drawn near the top edge", async () => {
    const { JzDrawingsPrimitive } = await import("../src/qtdrawings");
    const prim = new JzDrawingsPrimitive({
      timeToX: () => 50,
      priceToY: () => 5,
      logicalOf: () => 0,
    });
    prim.setState(
      [{ key: "q1", type: "hline", points: [{ time: 1, price: 150 }], text: "TOP" }],
      null,
      null,
    );
    const drawn: { txt: string; y: number }[] = [];
    const ctx: any = {
      save() {},
      restore() {},
      beginPath() {},
      moveTo() {},
      lineTo() {},
      stroke() {},
      fill() {},
      fillRect() {},
      setLineDash() {},
      measureText: (t: string) => ({ width: t.length * 6 }),
      fillText: (txt: string, _x: number, y: number) => drawn.push({ txt, y }),
      font: "",
      strokeStyle: "",
      fillStyle: "",
      lineWidth: 1,
      globalAlpha: 1,
      textAlign: "left",
      textBaseline: "middle",
    };
    const views = prim.paneViews();
    views[0].renderer()!.draw({
      useMediaCoordinateSpace: (fn: (s: any) => void) =>
        fn({ context: ctx, mediaSize: { width: 400, height: 200 } }),
    } as any);
    expect(drawn.length).toBeGreaterThanOrEqual(1);
    for (const d of drawn) {
      expect(d.y).toBeGreaterThanOrEqual(12);
      expect(d.y).toBeLessThanOrEqual(188);
    }
  });
});
