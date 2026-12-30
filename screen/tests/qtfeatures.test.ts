import type { Time } from "lightweight-charts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CHART_GRID_PRESETS, buildChartGridDoc, detectChartGrid } from "../src/chartgrid";
import { readLayout } from "../src/layouts";
import { QT_ALERTS_KEY, evaluateAlertRules, loadQtAlerts, openCreateAlertModal, upsertQtAlert } from "../src/qtalerts";
import { QT_CATALOG } from "../src/qtcatalog";
import { sessionBands } from "../src/sessionbands";
import { createQtChartAddon, lineName, linePoints } from "../src/qtcharts";
import { CUSTOM_IND_TEMPLATE, QT_MATH_HELPERS, evaluateCustomIndicator, loadCustomIndicators, upsertCustomIndicator } from "../src/qtcustom";
import {
  FIB_LEVELS,
  fibWords,
  JZ_DRAW_COLORS,
  JZ_DRAW_TOOLS,
  JzDrawingsPrimitive,
  constrain45,
  loadQtDrawings,
  parseJzSpan,
  saveQtDrawings,
  snapToOHLC,
} from "../src/qtdrawings";
import { drawingHosts, mountDrawings } from "../src/drawings/panel";

const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");

describe("JZ Charts parity features: custom indicators, alerts, drawings, and multi-chart grids", () => {
  beforeEach(() => {
    localStorage.clear();
    document.body.innerHTML = "";
    vi.clearAllMocks();
  });

  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("evaluates custom indicators and math helpers cleanly", () => {
    const bars = Array.from({ length: 30 }, (_, i) => ({
      time: 1700000000 + i * 60,
      open: 100 + i * 0.5,
      high: 101 + i * 0.5,
      low: 99 + i * 0.5,
      close: 100.5 + i * 0.5,
      volume: 1000,
    }));
    expect(QT_MATH_HELPERS.sma([1, 2, 3, 4], 2)).toEqual([null, 1.5, 2.5, 3.5]);
    expect(QT_MATH_HELPERS.rsi(bars.map((b) => b.close), 14).at(-1)).toBeCloseTo(100, 1);

    const def = {
      id: "custom:test1",
      name: "EMA Ribbon",
      overlay: true,
      code: CUSTOM_IND_TEMPLATE,
      updatedAt: 1,
    };
    upsertCustomIndicator(def);
    expect(loadCustomIndicators()).toHaveLength(1);
    const out = evaluateCustomIndicator(def, bars);
    expect(out.error).toBeUndefined();
    expect(out.outputs.fast).toHaveLength(30);
    expect(out.outputs.slow).toHaveLength(30);
  });

  it("evaluates multi-condition alerts (crossesAbove, EMA operand, all/any) and supports 5-condition modal", () => {
    const bars = Array.from({ length: 25 }, (_, i) => ({
      time: 1700000000 + i * 3600,
      open: 100,
      high: 101,
      low: 99,
      close: i < 24 ? 100 : 108,
      volume: 500,
    }));

    upsertQtAlert({
      id: "al-cross",
      symbol: "NVDA",
      scope: "symbol",
      tf: "1h",
      conditions: [
        { left: "close", op: "crossesAbove", right: "value", rightValue: 105 },
        { left: "close", op: ">", right: "ema9" },
      ],
      match: "all",
      trigger: "once",
      message: "NVDA broke above 105 & EMA 9",
      webhook: "",
      state: "armed",
      createdAt: 1,
      updatedAt: 1,
    });

    const hits = evaluateAlertRules("NVDA", bars);
    expect(hits).toHaveLength(1);
    expect(loadQtAlerts()[0].state).toBe("triggered");

    // Modal creation flow (up to 5 conditions)
    openCreateAlertModal({ symbol: "BTCUSD", tf: "90m", lastPrice: 95000 });
    const dlg = document.querySelector(".qt-alert-modal-back")!;
    expect(dlg).not.toBeNull();
    const addBtn = [...dlg.querySelectorAll("button")].find((b) => b.textContent === "+ Condition")!;
    addBtn.click();
    expect(dlg.querySelectorAll(".qt-alert-cond")).toHaveLength(2);
    const createBtn = [...dlg.querySelectorAll("button")].find((b) => b.textContent === "Create alert")!;
    createBtn.click();
    expect(JSON.parse(localStorage.getItem(QT_ALERTS_KEY) ?? "[]")).toHaveLength(2);
  });

  it("a prior day's high is flat, never joined by a slant to the next day's", () => {
    const times = [1, 2, 3, 4, 5] as unknown as Time[];
    const clear = "rgba(0, 0, 0, 0)";
    expect(linePoints(times, [null, 10, 10, 12, 12], [true, false, false, true, false])).toEqual([
      { time: 2, value: 10 },
      { time: 3, value: 10, color: clear },
      { time: 4, value: 12 },
      { time: 5, value: 12 },
    ]);
    expect([lineName({ id: "pdhl", params: { period: "day" } }, "high"), lineName({ id: "pdhl", params: { period: "week" } }, "low")]).toEqual(["Prev day high", "Prev week low"]);
    expect(["p", "r1", "s3"].map((o) => lineName({ id: "pivots" }, o))).toEqual(["Pivot", "R1", "S3"]);
    // The newest point keeps its colour, and a line without periods is drawn whole.
    expect(linePoints(times, [1, 2, 3, 4, 5, 6], [true, false, false, false, false, true]).some((p) => p.color)).toBe(false);
    expect(linePoints(times, [1, 2], [])).toEqual([{ time: 1, value: 1 }, { time: 2, value: 2 }]);
  });

  it("a row of the session bands is a row also when the library asks for it without its color", () => {
    const { isWhitespace } = sessionBands();
    expect([isWhitespace({ time: 1, value: 1 } as any), isWhitespace({ time: 1 } as any)]).toEqual([false, true]);
  });

  it("Fibonacci words that would print on each other stay off, the ends and the middle first", () => {
    const at = (px: number) => FIB_LEVELS.map((lv) => 100 + px * lv);
    expect(fibWords(at(400), 800)).toEqual(FIB_LEVELS.map(() => true));
    const tight = fibWords(at(50), 800);
    const shown = at(50).filter((_, i) => tight[i]).sort((x, y) => x - y);
    expect(shown.length).toBeGreaterThan(2);
    for (let i = 1; i < shown.length; i++) expect(shown[i] - shown[i - 1]).toBeGreaterThanOrEqual(14);
    expect([0, 0.5, 1].map((lv) => tight[FIB_LEVELS.indexOf(lv)])).toEqual([true, true, true]);
    expect(fibWords(at(5), 800).filter(Boolean)).toHaveLength(1);
    // A level off the chart has no words at its edge.
    expect(fibWords([-5, 20, null, 60, 90, 120, 400, 900], 300)).toEqual([false, true, false, true, true, true, false, false]);
  });

  it("ports all 14 JZ Charts tools into one unified bar with canvas primitive, drag/click placement, handles, R:R, Shift 45°, snap, alert, hide, delete, and clear", async () => {
    expect(FIB_LEVELS).toEqual([0, 0.236, 0.382, 0.5, 0.618, 0.786, 1, 1.618]);
    expect(JZ_DRAW_TOOLS).toHaveLength(14);
    expect(constrain45({ x: 10, y: 10 }, { x: 40, y: 12 }).axis).toBe("h");
    expect(snapToOHLC({ open: 10, high: 15, low: 8, close: 12 }, 14.3)).toBe(15);
    expect(parseJzSpan("90m")).toBe(5400);
    expect(parseJzSpan("36h")).toBe(36 * 3600);
    expect(parseJzSpan("2W")).toBe(14 * 86400);
    expect(parseJzSpan("3M")).toBe(90 * 86400);
    expect(parseJzSpan("1Y")).toBe(365 * 86400);
    expect(parseJzSpan("bad")).toBeNull();

    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ drawings: [], overlays: [], cap: 100, src: "test" }), { status: 200 }));
    const bars = Array.from({ length: 12 }, (_, i) => ({
      time: `2026-11-${String(i + 2).padStart(2, "0")}`,
      open: 100 + i,
      high: 105 + i,
      low: 98 + i,
      close: 102 + i,
    }));
    const ts = {
      logicalToCoordinate: (l: number) => l * 40,
      coordinateToLogical: (x: number) => x / 40,
      width: () => 500,
      subscribeVisibleLogicalRangeChange() {},
      unsubscribeVisibleLogicalRangeChange() {},
    };
    const chart: any = { timeScale: () => ts, panes: () => [{ getHeight: () => 400 }], applyOptions: vi.fn() };
    const series: any = { priceToCoordinate: (p: number) => (140 - p) * 5, coordinateToPrice: (y: number) => 140 - y / 5 };
    const box = document.createElement("div");
    const hosts = drawingHosts();
    document.body.append(hosts.tools, box, hosts.info);
    const onAlert = vi.fn();
    const undo = mountDrawings({ symbol: "SPY", chart, series, bars, box, tools: hosts.tools, info: hosts.info, onAlert });
    const settle = () => new Promise((r) => setTimeout(r, 25));
    await settle();

    const btns = [...hosts.tools.querySelectorAll<HTMLButtonElement>(".draw-bar button")];
    expect(btns).toHaveLength(19);
    const btn = (sr: string) => btns.find((b) => b.title === sr)!;
    const layer = box.querySelector(".draw-layer") as HTMLElement;
    const ev = (el: Element, type: string, x: number, y: number, extra: Record<string, unknown> = {}) =>
      el.dispatchEvent(new MouseEvent(type, { clientX: x, clientY: y, bubbles: true, cancelable: true, ...extra }));

    // Alert bell fires callback
    btn("Alert").click();
    expect(onAlert).toHaveBeenCalledTimes(1);

    // 1-point Horizontal ray + Vertical line
    btn("Horizontal ray").click();
    ev(layer, "pointerdown", 80, 150);
    btn("Vertical line").click();
    ev(layer, "pointerdown", 120, 160);
    expect(loadQtDrawings("SPY").map((d) => d.type)).toEqual(["hray", "vline"]);

    // 2-point drag-to-draw Ray
    btn("Ray").click();
    ev(layer, "pointerdown", 40, 200);
    ev(layer, "pointermove", 200, 120);
    ev(layer, "pointerup", 200, 120);
    // 2-point click-click Fib retracement with Shift 45° lock
    btn("Fib retracement").click();
    ev(layer, "pointerdown", 40, 200);
    ev(layer, "pointerup", 40, 200);
    ev(layer, "pointerdown", 200, 205, { shiftKey: true });
    // 2-point Extended line with Ctrl OHLC snap
    btn("Extended line").click();
    ev(layer, "pointerdown", 80, 190, { ctrlKey: true });
    ev(layer, "pointerup", 80, 190);
    ev(layer, "pointerdown", 200, 120, { ctrlKey: true });
    // 3-point Parallel channel
    btn("Parallel channel").click();
    ev(layer, "pointerdown", 40, 220);
    ev(layer, "pointerup", 40, 220);
    ev(layer, "pointerdown", 200, 140);
    ev(layer, "pointerup", 200, 140);
    ev(layer, "pointerdown", 120, 180);
    // Long & Short position tools
    btn("Long position").click();
    ev(layer, "pointerdown", 80, 200);
    ev(layer, "pointermove", 200, 225);
    ev(layer, "pointerup", 200, 225);
    expect(box.querySelector(".jz-sel-bar")!.hasAttribute("hidden")).toBe(false);

    // Switching to any drawing tool hides .jz-sel-bar so it never blocks placement; Cursor restores it
    btn("Line").click();
    expect(box.querySelector(".jz-sel-bar")!.hasAttribute("hidden")).toBe(true);
    btn("Crosshair").click();
    expect(box.querySelector(".jz-sel-bar")!.hasAttribute("hidden")).toBe(false);

    // Recolor & R:R update via .jz-sel-bar
    const swatch = box.querySelectorAll<HTMLButtonElement>(".jz-swatch")[1];
    swatch.click();
    const rr3 = [...box.querySelectorAll<HTMLButtonElement>(".jz-sel-rr button")].find((b) => b.textContent === "3R")!;
    rr3.click();
    let saved = loadQtDrawings("SPY");
    const longItem = saved.find((d) => d.type === "long")!;
    expect(longItem.color).toBe(JZ_DRAW_COLORS[1]);
    expect(longItem.rr).toBe(3);

    // Drag Long position Target handle in Cursor mode to adjust R:R
    const tgtY = series.priceToCoordinate(longItem.points[0].price + Math.abs(longItem.points[0].price - longItem.points[1].price) * 3);
    const x1 = Math.min(80, 200);
    const tgtX = x1 + Math.max(Math.abs(200 - 80), 40) / 2;
    ev(box, "pointerdown", tgtX, tgtY);
    ev(window as any, "pointermove", tgtX, tgtY - 50);
    ev(window as any, "pointerup", tgtX, tgtY - 50);
    saved = loadQtDrawings("SPY");
    expect(saved.find((d) => d.type === "long")!.rr).toBeGreaterThan(3);

    // Single hide/show then delete via Delete key
    const countBeforeDel = saved.length;
    btn("Hide").click();
    expect(loadQtDrawings("SPY").find((d) => d.type === "long")!.hidden).toBe(true);
    btn("Hide").click();
    expect(loadQtDrawings("SPY").find((d) => d.type === "long")!.hidden).toBe(false);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    expect(loadQtDrawings("SPY")).toHaveLength(countBeforeDel - 1);

    // Mock 2D Canvas smoke test for all 14 drawing types
    const ctx: any = {
      save() {}, restore() {}, beginPath() {}, moveTo() {}, lineTo() {}, stroke() {}, closePath() {},
      fill() {}, fillRect() {}, strokeRect() {}, fillText() {}, arc() {}, setLineDash() {},
      measureText: () => ({ width: 50 }),
    };
    const prim = new JzDrawingsPrimitive({
      timeToX: (u) => (u - 1700000000) / 60,
      priceToY: (p) => 200 - p,
      logicalOf: (u) => (u - 1700000000) / 3600,
    });
    const allTypes = JZ_DRAW_TOOLS.filter((t) => t.id !== "cursor").map((t, i) => ({
      key: `k:${i}`,
      type: t.id as any,
      points:
        t.points === 1
          ? [{ time: 1700003600, price: 100 }]
          : t.points === 3
            ? [{ time: 1700003600, price: 100 }, { time: 1700007200, price: 120 }, { time: 1700005400, price: 105 }]
            : [{ time: 1700003600, price: 100 }, { time: 1700007200, price: 110 }],
      text: "Hello",
      selected: i % 2 === 0,
    }));
    prim.setState(allTypes, null, { x: 10, y: 20 });
    expect(() => prim.draw(ctx, { width: 500, height: 300 })).not.toThrow();

    // Clear all removes remaining JZ drawings
    btn("Clear all").click();
    await settle();
    expect(loadQtDrawings("SPY")).toHaveLength(0);
    saveQtDrawings("SPY", []);
    undo();
    vi.unstubAllGlobals();
  });

  it("builds valid LayoutDocs for all 8 multi-chart grids (1 to 16) with Sync support", () => {
    for (const [id, , colsN, rowsN] of CHART_GRID_PRESETS) {
      const synced = buildChartGridDoc(id, true);
      expect(readLayout(synced).ok, `${id} synced`).toBe(true);
      expect(synced.areas).toHaveLength(colsN * rowsN);
      expect(synced.areas.every((a) => a.link === "1")).toBe(true);
      expect(detectChartGrid(synced)).toBe(id);

      const ind = buildChartGridDoc(id, false);
      expect(readLayout(ind).ok, `${id} unsynced`).toBe(true);
      expect(detectChartGrid(ind)).toBe(id);
    }
  });

  it("ships static QT_CATALOG matching all 89 builtin_meta.json indicators", () => {
    const raw = JSON.parse(readFileSync("../crates/qtmath/src/maths/builtin_meta.json", "utf8")) as { id: string }[];
    expect(QT_CATALOG).toHaveLength(89);
    expect(QT_CATALOG.map((m) => m.id)).toEqual(raw.map((r) => r.id));

    const byId = new Map(QT_CATALOG.map((m) => [m.id, m]));
    expect(byId.get("markov")).toMatchObject({ category: "trend", overlay: false });
    expect(byId.get("vpvr")).toMatchObject({ category: "profiles", overlay: true });
    expect(byId.get("sma")).toMatchObject({ category: "averages", overlay: true });
    expect(byId.get("ema")).toMatchObject({ category: "averages", overlay: true });
    expect(byId.get("rsi")).toMatchObject({ category: "momentum", overlay: false });
    expect(byId.get("macd")).toMatchObject({ category: "momentum", overlay: false });
  });

  it("consolidates built-in, Quant, and custom indicators into ONE INDICATORS menu with zero fetch() on open", () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    upsertCustomIndicator({
      id: "custom:my_ind",
      name: "My Band",
      overlay: true,
      code: CUSTOM_IND_TEMPLATE,
      updatedAt: 1,
    });
    const enabled = new Set<string>(["volume"]);
    let volMode: "separate_pane" | "overlaid" | "off" = "separate_pane";
    const onChange = vi.fn();
    const addon = createQtChartAddon(onChange, {
      items: [
        ["volume", "Volume"],
        ["ema9", "EMA 9"],
      ],
      isOn: (k) => enabled.has(k),
      toggle: (k) => {
        if (enabled.has(k)) enabled.delete(k);
        else enabled.add(k);
      },
      volumeMode: () => (enabled.has("volume") ? volMode : "off"),
      toggleVolumeMode: () => {
        enabled.add("volume");
        volMode = volMode === "overlaid" ? "separate_pane" : "overlaid";
      },
    }) as any;

    expect(addon.fxBtn).toBeUndefined();
    expect(addon.indMenu.btn.textContent).toBe("Indicators ▾");
    document.body.append(addon.indMenu.el);

    addon.indMenu.btn.click();
    expect(fetchSpy).not.toHaveBeenCalled();

    const studio = document.querySelector(".cmenu-list.qt-ind-studio") as HTMLElement;
    expect(studio.parentElement, "over the whole page, not inside a chart column that scrolls").toBe(document.body);
    expect(studio.hidden).toBe(false);
    const volBtn = [...studio.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Volume")!;
    const emaBtn = [...studio.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "EMA 9")!;
    const volModeBtn = studio.querySelector<HTMLButtonElement>(".qt-vol-mode")!;
    expect(volBtn.getAttribute("aria-checked")).toBe("true");
    expect(emaBtn.getAttribute("aria-checked")).toBe("false");
    expect(volModeBtn.textContent).toBe("Separate pane");
    expect(volModeBtn.getAttribute("aria-pressed")).toBe("false");

    volModeBtn.click();
    expect(volMode).toBe("overlaid");
    expect(volModeBtn.textContent).toBe("Overlay (behind)");
    expect(volModeBtn.getAttribute("aria-pressed")).toBe("true");
    expect(volBtn.textContent).toBe("Volume");
    volModeBtn.click();
    expect(volModeBtn.textContent).toBe("Separate pane");

    emaBtn.click();
    expect(enabled.has("ema9")).toBe(true);
    expect(emaBtn.getAttribute("aria-checked")).toBe("true");
    expect(studio.hidden).toBe(false);

    // Custom & Quant rows live in clickable divs (not <button>) and increment badge count
    const rows = [...studio.querySelectorAll<HTMLElement>(".qt-cat-row.clickable")];
    const markovRow = rows.find((r) => r.textContent?.includes("Markov"))!;
    const customRow = rows.find((r) => r.textContent?.includes("My Band"))!;
    expect(markovRow).toBeTruthy();
    expect(customRow).toBeTruthy();
    expect([...studio.querySelectorAll("button")].some((b) => b.textContent === "New custom indicator")).toBe(true);

    const docClick = (e: Event) => {
      if (!(e.target as Element | null)?.closest?.(".cmenu")) addon.indMenu.close();
    };
    document.addEventListener("click", docClick);
    try {
      markovRow.click();
      expect(addon.indMenu.btn.textContent).toBe("Indicators · 1 ▾");
      expect(onChange).toHaveBeenCalled();
      // The word on hidden ones is a part of its own: a narrow chart leaves it out and keeps its buttons in one line.
      addon.indMenu.say("1 hidden");
      expect(addon.indMenu.btn.textContent).toBe("Indicators · 1 · 1 hidden ▾");
      expect(addon.indMenu.btn.querySelector(".cv-odd")!.textContent).toBe(" · 1 hidden");
      addon.indMenu.say("");
      expect(addon.indMenu.btn.textContent).toBe("Indicators · 1 ▾");
      expect(studio.hidden).toBe(false);

      const hideBtn = [...studio.querySelectorAll<HTMLButtonElement>(".qt-active-row button")].find((b) => b.textContent === "Hide")!;
      hideBtn.click();
      expect(studio.hidden).toBe(false);

      const showBtn = [...studio.querySelectorAll<HTMLButtonElement>(".qt-active-row button")].find((b) => b.textContent === "Show")!;
      showBtn.click();
      expect(studio.hidden).toBe(false);

      const remBtn = [...studio.querySelectorAll<HTMLButtonElement>(".qt-active-row button")].find((b) => b.textContent === "Remove")!;
      remBtn.click();
      expect(addon.indMenu.btn.textContent).toBe("Indicators ▾");
      expect(studio.hidden).toBe(false);

      const doneBtn = [...studio.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Done")!;
      doneBtn.click();
      expect(studio.hidden).toBe(true);

      addon.indMenu.btn.click();
      expect(studio.hidden).toBe(false);
      studio.click();
      expect(studio.hidden).toBe(true);

      // Esc gives the keyboard back to the button that opened it.
      addon.indMenu.btn.click();
      expect(studio.contains(document.activeElement)).toBe(true);
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      expect([studio.hidden, document.activeElement === addon.indMenu.btn]).toEqual([true, true]);
    } finally {
      document.removeEventListener("click", docClick);
    }

    addon.dispose();
    vi.unstubAllGlobals();
  });

  it("locks Qt sub-pane height firmly and updates in place without removing/re-adding series on live ticks", async () => {
    upsertCustomIndicator({
      id: "custom:osc",
      name: "Custom Osc",
      overlay: false,
      code: "return { value: h.rsi(bars.map((b) => b.close), 5) };",
      updatedAt: 1,
    });
    const addon = createQtChartAddon(vi.fn());
    document.body.append(addon.indMenu.el);
    addon.indMenu.btn.click();
    const oscRow = [...document.querySelectorAll<HTMLElement>("body > .qt-ind-studio .qt-cat-row.clickable")].find((r) => r.textContent?.includes("Custom Osc"))!;
    oscRow.click();

    const paneHeights: number[] = [220];
    const panes = [
      { getHeight: () => paneHeights[0], setHeight: (h: number) => { paneHeights[0] = h; } },
    ];
    let addCalls = 0;
    let removeCalls = 0;
    const seriesList: { pane: number; setDataSpy: any }[] = [];
    const mockChart: any = {
      panes: () => panes,
      addSeries: (_def: any, _opts: any, paneIndex = 0) => {
        addCalls++;
        while (paneHeights.length <= paneIndex) {
          const idx = paneHeights.length;
          paneHeights.push(200);
          panes.push({ getHeight: () => paneHeights[idx], setHeight: (h: number) => { paneHeights[idx] = h; } });
        }
        const setDataSpy = vi.fn();
        const s = { setData: setDataSpy };
        seriesList.push({ pane: paneIndex, setDataSpy });
        return s;
      },
      removeSeries: () => {
        removeCalls++;
      },
    };
    const mockMain: any = { createPriceLine: () => ({}), priceScale: () => ({ applyOptions() {} }) };
    const mkBars = (n: number) =>
      Array.from({ length: n }, (_, i) => ({
        time: 1700000000 + i * 60,
        open: 100 + i,
        high: 101 + i,
        low: 99 + i,
        close: 100.5 + i,
        volume: 100,
      }));

    await addon.sync({ chart: mockChart, main: mockMain, bars: mkBars(15), source: "ibkr", range: "1D", size: "1m", ext: false, symbol: "SPY", span: "1 D" });
    expect(addCalls).toBe(1);
    expect(paneHeights[1]).toBe(90);

    // Simulate user manually dragging the lower pane taller
    paneHeights[1] = 135;

    await addon.sync({ chart: mockChart, main: mockMain, bars: mkBars(16), source: "ibkr", range: "1D", size: "1m", ext: false, symbol: "SPY", span: "1 D", inPlace: true });
    expect(addCalls).toBe(1);
    expect(removeCalls).toBe(0);
    expect(seriesList[0].setDataSpy).toHaveBeenCalledTimes(2);
    expect(paneHeights[1]).toBe(135);

    addon.dispose();
  });
});
