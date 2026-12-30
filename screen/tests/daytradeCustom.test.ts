import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const l2Calls: { shown: string[]; stopped: number } = { shown: [], stopped: 0 };
vi.mock("../src/panels/level2", () => ({
  level2Panel: (o: { symbol: () => string }) => {
    const el = document.createElement("div");
    el.className = "mock-l2";
    el.textContent = `L2:${o.symbol()}`;
    l2Calls.shown.push(o.symbol());
    return {
      el,
      show: (s: string) => {
        el.textContent = `L2:${s}`;
        l2Calls.shown.push(s);
      },
      stop: () => {
        l2Calls.stopped++;
      },
    };
  },
}));

vi.mock("../src/chart", async () => {
  const api = await import("../src/api");
  return {
    sharedRead: (url: string) => api.get(url),
    schwabStatus: async () => ({ signed_in: true, offers: [], ext: true, offers_src: "", safe: true, phase: "regular" }),
    webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
    alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
    chartView: () => ({
      el: document.createElement("div"),
      menus: document.createElement("div"),
      show: async () => {},
      dispose: () => {},
      setMarks: () => {},
    }),
  };
});

import { pullEdge } from "../src/daytrade/layoutctl";
import {
  DAYTRADE_PREFS_KEY,
  DOCK_MAX_H,
  DOCK_MAX_W,
  DOCK_MIN_H,
  DOCK_MIN_W,
  addAdjacentTicker,
  addDock,
  applyPodPreset,
  assignTileToDock,
  countFloating,
  defaultDaytradePrefs,
  dockAllFloating,
  dockForTile,
  groupTilesTogether,
  loadDaytradePrefs,
  moveDock,
  moveTileOrder,
  orderedTileIndices,
  removeAdjacentTicker,
  reorderTile,
  resetDaytradePrefs,
  resizeDock,
  saveDaytradePrefs,
  setDockFloat,
  setDockSide,
  setPodFloat,
  setTileFloat,
  setTileSize,
  setTracks,
  swapDocks,
  toggleDockTile,
} from "../src/daytrade/prefs";
import { daytradePage, KEPT } from "../src/daytrade/page";
import { moneyStrip, stripSees } from "../src/money";
import { LEAVE } from "../src/orderreq";
import { setBusFactory } from "../src/windows";
import { fillFor, fillPreview, fillView } from "./fill";
import { setServerPhase } from "../src/tradinghours";
import { styles, wins } from "./csswins";

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

const settle = async () => {
  for (let i = 0; i < 15; i++) await new Promise((r) => setTimeout(r, 0));
};

beforeEach(() => {
  localStorage.clear();
  l2Calls.shown.length = 0;
  l2Calls.stopped = 0;
});

afterEach(() => {
  setServerPhase(null);
  window.dispatchEvent(new Event(LEAVE));
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

describe("daytrade prefs pure helpers", () => {
  it("applyPodPreset scales cleanly across 4, 6, and 8 tiles", () => {
    const p4 = applyPodPreset(defaultDaytradePrefs(), 4);
    expect(p4.docks).toHaveLength(1);
    expect(p4.docks[0].tiles).toEqual([0, 1, 2, 3]);

    const p6 = applyPodPreset(defaultDaytradePrefs(), 6);
    expect(p6.docks.map((d) => d.tiles)).toEqual([
      [0, 1, 2],
      [3, 4, 5],
    ]);

    const p8 = applyPodPreset(defaultDaytradePrefs(), 8);
    expect(p8.docks.map((d) => d.tiles)).toEqual([
      [0, 1, 2, 3],
      [4, 5, 6, 7],
    ]);
  });

  it("toggleDockTile enforces exclusivity across docks, and adjacent tickers dedupe/persist", () => {
    let p = applyPodPreset(defaultDaytradePrefs(), 6);
    p = toggleDockTile(p, p.docks[1].id, 1);
    expect(p.docks[0].tiles).toEqual([0, 2]);
    expect(p.docks[1].tiles).toEqual([1, 3, 4, 5]);
    expect(dockForTile(p, 1)?.id).toBe(p.docks[1].id);

    p = addAdjacentTicker(p, p.docks[0].id, "amd");
    p = addAdjacentTicker(p, p.docks[0].id, "AMD");
    expect(p.docks[0].adjacent.filter((s) => s === "AMD")).toHaveLength(1);
    p = removeAdjacentTicker(p, p.docks[0].id, "AMD");
    expect(p.docks[0].adjacent).not.toContain("AMD");

    p = addDock(p, 8);
    expect(p.docks).toHaveLength(3);
    saveDaytradePrefs(p);
    expect(localStorage.getItem(DAYTRADE_PREFS_KEY)).toBeTruthy();
    expect(loadDaytradePrefs().docks).toHaveLength(3);

    const r = resetDaytradePrefs();
    expect(r.docks).toEqual([]);
    expect(localStorage.getItem(DAYTRADE_PREFS_KEY)).toBeNull();
  });

  it("loads legacy daytrade.prefs.v1 objects with safe defaults for new fields", () => {
    localStorage.setItem(
      DAYTRADE_PREFS_KEY,
      JSON.stringify({
        columns: 2,
        chartHeight: 260,
        showNewsPins: false,
        docks: [{ id: "dock-1", name: "Main", color: "green", tiles: [0, 2], activeTile: 2, adjacent: ["SPY"], collapsed: false }],
        nextDockSeq: 2,
      }),
    );
    const loaded = loadDaytradePrefs();
    expect(loaded.columns).toBe(2);
    expect(loaded.showNewsPins).toBe(false);
    expect(loaded.tileOrder).toEqual([]);
    expect(loaded.tileSizes).toEqual({});
    expect(loaded.tileFloats).toEqual({});
    expect(loaded.docks[0].side).toBe("right");
    expect(loaded.docks[0].widthPx).toBe(320);
    expect(loaded.docks[0].heightPx).toBe(460);
    expect(loaded.docks[0].dockFloat.floating).toBe(false);
    expect(loaded.docks[0].podFloat.floating).toBe(false);
  });

  it("a tile's edge moves the line between two columns by what it was pulled, and the page stays full", () => {
    const two = [600, 600];
    expect(pullEdge(two, 12, 0, 1, 600, -80)).toEqual({ px: [520, 680], span: 1 });
    expect(pullEdge(two, 12, 0, 1, 600, 150)).toEqual({ px: [750, 450], span: 1 });
    // Neither tile gets too narrow to use; pulled across its neighbour it is two wide, and back again.
    expect(pullEdge(two, 12, 0, 1, 600, -500)).toEqual({ px: [260, 940], span: 1 });
    expect(pullEdge(two, 12, 0, 1, 600, 450)).toEqual({ px: [940, 260], span: 1 });
    expect(pullEdge(two, 12, 0, 1, 600, 600)).toEqual({ px: two, span: 2 });
    expect(pullEdge(two, 12, 0, 2, 1212, -600)).toEqual({ px: two, span: 1 });
    // At the page's edge the tile itself gives way.
    expect(pullEdge(two, 12, 1, 1, 600, -100)).toEqual({ px: two, span: 1, widthPx: 500 });
    expect(pullEdge(two, 12, 1, 1, 500, 100)).toEqual({ px: two, span: 1 });
    expect(pullEdge([400, 400, 400], 12, 1, 1, 400, 50)).toEqual({ px: [400, 450, 350], span: 1 });

    let p = setTracks(defaultDaytradePrefs(), 2, [0.8, 1.2]);
    expect(p.tracks).toEqual({ 2: [0.8, 1.2] });
    p = setTracks(p, 3, [1, 1.1, 0.9]);
    saveDaytradePrefs(p);
    expect(loadDaytradePrefs().tracks).toEqual({ 2: [0.8, 1.2], 3: [1, 1.1, 0.9] });
    expect(setTracks(setTracks(p, 2, null), 3, [5, 1]).tracks).toBeUndefined();
  });

  it("supports side, clamped resize, float, reorder, group-together, and dockAll helpers", () => {
    let p = applyPodPreset(defaultDaytradePrefs(), 6);
    const [d1, d2] = [p.docks[0].id, p.docks[1].id];

    p = setDockSide(p, d1, "left");
    expect(p.docks[0].side).toBe("left");

    p = resizeDock(p, d1, { widthPx: 9999, heightPx: 10 });
    expect(p.docks[0].widthPx).toBe(DOCK_MAX_W);
    expect(p.docks[0].heightPx).toBe(DOCK_MIN_H);
    p = resizeDock(p, d1, { widthPx: 50, heightPx: 5000 });
    expect(p.docks[0].widthPx).toBe(DOCK_MIN_W);
    expect(p.docks[0].heightPx).toBe(DOCK_MAX_H);

    p = moveDock(p, d2, -1);
    expect(p.docks.map((d) => d.id)).toEqual([d2, d1]);
    p = swapDocks(p, d1, d2);
    expect(p.docks.map((d) => d.id)).toEqual([d1, d2]);

    p = setTileSize(p, 0, { colSpan: 9, chartHeightPx: 90, widthPx: 100 });
    expect(p.tileSizes[0]).toEqual({ colSpan: 4, chartHeightPx: 120, widthPx: 260 });
    p = setTileSize(p, 0, null);
    expect(p.tileSizes[0]).toBeUndefined();

    p = moveTileOrder(p, 2, -1, 4);
    expect(orderedTileIndices(p, 4)).toEqual([0, 2, 1, 3]);
    p = reorderTile(p, 3, 0, 4);
    expect(orderedTileIndices(p, 4)).toEqual([3, 0, 2, 1]);

    p = setDockFloat(p, d1, { floating: true, x: 100, y: 120, w: 420, h: 500 });
    p = setPodFloat(p, d2, { floating: true });
    p = setTileFloat(p, 1, { floating: true, x: 40, y: 60 });
    expect(countFloating(p, 6)).toBe(3);

    p = assignTileToDock(p, 1, d2);
    expect(dockForTile(p, 1)?.id).toBe(d2);
    expect(p.tileFloats[1].floating).toBe(false);

    p = dockAllFloating(p);
    expect(countFloating(p, 6)).toBe(0);

    // Grouping two ungrouped tiles creates a fresh dock containing both
    let fresh = defaultDaytradePrefs();
    fresh = setTileFloat(fresh, 2, { floating: true });
    fresh = groupTilesTogether(fresh, 2, 0);
    expect(fresh.docks).toHaveLength(1);
    expect(fresh.docks[0].tiles).toEqual([0, 2]);
    expect(fresh.docks[0].activeTile).toBe(0);
    expect(fresh.tileFloats[2].floating).toBe(false);

    // Grouping another tile onto one already in a group joins that same group
    fresh = groupTilesTogether(fresh, 3, 2);
    expect(fresh.docks).toHaveLength(1);
    expect(fresh.docks[0].tiles).toEqual([0, 2, 3]);
  });
});

describe("daytrade customize bar & group-locked L2 + adjacent tickers", () => {
  it("toggles chrome visibility classes, sets Cols & Chart H, activates 1 L2 / 3-4 Tiles, and routes adjacent ticker clicks", async () => {
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/daytrade") return new Response(JSON.stringify({ on: true }), { status: 200 });
      if (url.endsWith("/trading")) return new Response(JSON.stringify({ on: false }), { status: 200 });
      if (url.startsWith("/api/schwab/quote")) return new Response(JSON.stringify({ last: 10, bid: 9.9, ask: 10.1, src: "q" }), { status: 200 });
      return new Response(JSON.stringify({}), { status: 200 });
    });
    localStorage.setItem(
      KEPT,
      JSON.stringify({
        layout: 4,
        tiles: [
          { symbol: "QQQ", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "NVDA", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "GLD", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "SPY", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
        ],
      }),
    );

    const root = document.createElement("div");
    document.body.append(root);
    await daytradePage(root);
    await settle();

    // Open Customize bar
    (root.querySelector(".dt-custom-toggle") as HTMLButtonElement).click();
    const clickCustom = (label: string) => {
      const btn = [...root.querySelectorAll<HTMLButtonElement>(".dt-custom-bar button")].find((b) => b.textContent === label)!;
      expect(btn, label).toBeDefined();
      btn.click();
    };

    clickCustom("News [N]");
    clickCustom("Draw Tools");
    clickCustom("Ranges");
    clickCustom("L (340)");
    clickCustom("2");

    const page = root.querySelector(".dt-page") as HTMLElement;
    expect(page.classList.contains("dt-hide-news")).toBe(true);
    expect(page.classList.contains("dt-hide-draw")).toBe(true);
    expect(page.classList.contains("dt-hide-ranges")).toBe(true);
    expect(page.style.getPropertyValue("--dt-chart-h")).toBe("340px");
    expect(root.querySelector(".dt-grid")!.classList.contains("dt-cols-2")).toBe(true);

    // Enable 1 L2 / 3-4 Tiles preset
    clickCustom("1 L2 / 3–4 Tiles");
    await settle();
    expect(root.querySelectorAll(".dt-dock")).toHaveLength(1);
    expect(root.querySelector(".mock-l2")?.textContent).toBe("L2:QQQ");

    // Switch locked active tile to #2 NVDA
    const nvdaBtn = [...root.querySelectorAll<HTMLButtonElement>(".dt-dock-tiles button")].find((b) => b.textContent?.includes("#2 NVDA"))!;
    nvdaBtn.click();
    expect(root.querySelector(".mock-l2")?.textContent).toBe("L2:NVDA");

    // Click Adjacent ticker TSLA -> updates tile #2 & L2 immediately
    const tslaBtn = [...root.querySelectorAll<HTMLButtonElement>(".dt-adj-chip button")].find((b) => b.textContent === "TSLA")!;
    tslaBtn.click();
    expect(root.querySelector(".mock-l2")?.textContent).toBe("L2:TSLA");
  });

  it("shows prominent account balance hero and top summary bar from ticket reads", async () => {
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/daytrade") return new Response(JSON.stringify({ on: true }), { status: 200 });
      if (url === "/api/setup/ticket-guards") {
        return new Response(JSON.stringify({ stop_required: true, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.20" }), { status: 200 });
      }
      if (url === "/api/alpaca/trading") return new Response(JSON.stringify({ on: true }), { status: 200 });
      if (url.endsWith("/trading")) return new Response(JSON.stringify({ on: false }), { status: 200 });
      if (url === "/api/alpaca/ticket") {
        return new Response(
          JSON.stringify(
            fillView("alpaca", {
              on: true,
              mode: "paper",
              positions_fresh: true,
              account: {
                masked: "…1234",
                key: "k-paper",
                scope: "s-paper",
                buying_power: 24500.5,
                cash: 12100.25,
                src: "Alpaca paper account",
              },
              positions: [],
              orders: [],
            }),
          ),
          { status: 200 },
        );
      }
      if (url.startsWith("/api/schwab/quote")) return new Response(JSON.stringify({ last: 100, bid: 99.9, ask: 100.1, src: "q" }), { status: 200 });
      return new Response(JSON.stringify({}), { status: 200 });
    });
    localStorage.setItem(
      KEPT,
      JSON.stringify({
        layout: 1,
        tiles: [{ symbol: "SPY", bucket: "alpaca-paper", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" }],
      }),
    );

    const root = document.createElement("div");
    document.body.append(root);
    await daytradePage(root);
    await settle();

    const hero = root.querySelector(".dt-acct-hero") as HTMLElement;
    expect(hero.textContent).toContain("PAPER");
    expect(hero.textContent).toContain("$24,500.50");
    expect(hero.textContent).toContain("$12,100.25");

    const balBar = root.querySelector(".dt-balance-bar") as HTMLElement;
    // Behind one button, which says when a balance in it is not the newest.
    const more = root.querySelector(".dt-balances > .more-btn") as HTMLButtonElement;
    expect((more.parentElement as HTMLElement).hidden).toBe(false);
    expect(more.getAttribute("aria-label")).toBe("All balances: more");
    expect(more.parentElement!.contains(balBar)).toBe(true);
    more.click();
    expect(more.getAttribute("aria-expanded")).toBe("true");
    expect(balBar.textContent).toContain("$24,500.50");
    expect(balBar.textContent).toContain("$12,100.25");
  });

  it("All balances: the accounts the open tiles trade come first, each with its LIVE or PAPER; the button says STALE for one not read", async () => {
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/daytrade") return Response.json({ on: true });
      if (url === "/api/alpaca/trading") return Response.json({ on: true, mode: "paper" });
      return Response.json({});
    });
    const acct = (broker: string, live: boolean) => ({ key: `${broker}:${live}`, broker, mode: live ? "live" : "paper", live, label: `${broker} ${live ? "live" : "paper"}`, read: true, available: 10, cash: 5, figures: [], pnls: [], positions: [] });
    document.body.append(moneyStrip());
    const hear = (accounts: any[]) => stripSees({ accounts });
    hear([acct("Webull", true), acct("Alpaca", true), acct("Webull", false), acct("Alpaca", false)]);
    const tile = (bucket: string) => ({ symbol: "SPY", bucket, account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" });
    localStorage.setItem(KEPT, JSON.stringify({ layout: 2, tiles: [tile("alpaca-paper"), tile("alpaca-live"), tile("webull-paper")] }));
    const root = document.createElement("div");
    document.body.append(root);
    await daytradePage(root);
    await settle();
    const bar = root.querySelector(".dt-balance-bar") as HTMLElement;
    const cards = () => [...bar.querySelectorAll<HTMLElement>(".dt-bal-card")].map((c) => `${c.querySelector(".dt-bal-mode")!.textContent} ${c.querySelector(".dt-bal-name")!.textContent}`);
    expect(cards()).toEqual(["PAPER Alpaca paper", "LIVE Alpaca live", "LIVE Webull live", "PAPER Webull paper"]);

    const more = root.querySelector(".dt-balances > .more-btn") as HTMLElement;
    expect(more.textContent).toBe("⋯");
    hear([acct("Alpaca", true), { ...acct("Alpaca", false), stale: true }]);
    expect(cards()).toEqual(["PAPER Alpaca paper", "LIVE Alpaca live"]);
    await settle();
    expect(more.querySelector(".warn")?.textContent).toBe("STALE");
    hear([]);
  });

  it("undocks and re-docks tiles, L2 docks, and pods in place without stopping L2 or firing TOUCHED", async () => {
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/daytrade") return new Response(JSON.stringify({ on: true }), { status: 200 });
      if (url.endsWith("/trading")) return new Response(JSON.stringify({ on: false }), { status: 200 });
      if (url.startsWith("/api/schwab/quote")) return new Response(JSON.stringify({ last: 10, bid: 9.9, ask: 10.1, src: "q" }), { status: 200 });
      return new Response(JSON.stringify({}), { status: 200 });
    });
    localStorage.setItem(
      KEPT,
      JSON.stringify({
        layout: 4,
        tiles: [
          { symbol: "QQQ", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "NVDA", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "GLD", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "SPY", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
        ],
      }),
    );

    const root = document.createElement("div");
    document.body.append(root);
    await daytradePage(root);
    await settle();

    // Create 1 L2 / 3-4 Tiles pod
    (root.querySelector(".dt-custom-toggle") as HTMLButtonElement).click();
    const presetBtn = [...root.querySelectorAll<HTMLButtonElement>(".dt-custom-bar button")].find((b) => b.textContent === "1 L2 / 3–4 Tiles")!;
    presetBtn.click();
    await settle();

    const stoppedBefore = l2Calls.stopped;
    const tile1 = root.querySelector('.dt-tile[data-tile="0"]') as HTMLElement;
    const podEl = root.querySelector(".dt-pod") as HTMLElement;
    const dockEl = root.querySelector(".dt-dock") as HTMLElement;
    const dockAllBtn = root.querySelector(".dt-dock-all") as HTMLButtonElement;
    expect(dockAllBtn.hidden).toBe(true);

    // Undock tile 1 -> same DOM node stays mounted, no TOUCHED text
    const tileFloatBtn = tile1.querySelector(".dt-tile-float") as HTMLButtonElement;
    tileFloatBtn.click();
    expect(tile1.classList.contains("is-floating")).toBe(true);
    expect(root.querySelector('.dt-tile[data-tile="0"]')).toBe(tile1);
    expect(tile1.textContent).not.toContain("changed outside itself");
    expect(dockAllBtn.hidden).toBe(false);
    expect(dockAllBtn.textContent).toBe("Dock all (1)");

    // Undock L2 dock -> keeps live L2 mounted without stopping it
    const dockFloatBtn = dockEl.querySelector(".dt-dock-float-btn") as HTMLButtonElement;
    dockFloatBtn.click();
    expect(dockEl.classList.contains("is-floating")).toBe(true);
    expect(podEl.classList.contains("dock-floating")).toBe(true);
    expect(l2Calls.stopped).toBe(stoppedBefore);
    expect(dockAllBtn.textContent).toBe("Dock all (2)");

    // Undock whole pod group
    const podFloatBtn = podEl.querySelector(".dt-pod-float-btn") as HTMLButtonElement;
    podFloatBtn.click();
    expect(podEl.classList.contains("is-floating")).toBe(true);
    expect(l2Calls.stopped).toBe(stoppedBefore);
    expect(dockAllBtn.textContent).toBe("Dock all (3)");

    // Dock all snaps everything cleanly back in
    dockAllBtn.click();
    expect(tile1.classList.contains("is-floating")).toBe(false);
    expect(dockEl.classList.contains("is-floating")).toBe(false);
    expect(podEl.classList.contains("dock-floating")).toBe(false);
    expect(podEl.classList.contains("is-floating")).toBe(false);
    expect(dockAllBtn.hidden).toBe(true);
    expect(l2Calls.stopped).toBe(stoppedBefore);

    // Switch L2 dock side to Left, then Bottom
    const leftBtn = podEl.querySelector('.dt-side-btn[data-side="left"]') as HTMLButtonElement;
    leftBtn.click();
    expect(podEl.dataset.dockSide).toBe("left");
    const bottomBtn = podEl.querySelector('.dt-side-btn[data-side="bottom"]') as HTMLButtonElement;
    bottomBtn.click();
    expect(podEl.dataset.dockSide).toBe("bottom");
    expect(loadDaytradePrefs().docks[0].side).toBe("bottom");

    // Drag tile south resize handle to resize chart height and persist
    const rhS = tile1.querySelector(".dt-tile-rh-s") as HTMLElement;
    rhS.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientY: 100 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientY: 180 }));
    window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientY: 180 }));
    expect(loadDaytradePrefs().tileSizes[0]?.chartHeightPx).toBe(320);
    expect(tile1.style.getPropertyValue("--dt-tile-chart-h")).toBe("320px");
  });

  it("supports creating a new group and moving tiles between groups via tile group menu, plus reordering pods", async () => {
    vi.stubGlobal("fetch", async (url: string) => {
      if (url === "/api/daytrade") return new Response(JSON.stringify({ on: true }), { status: 200 });
      if (url.endsWith("/trading")) return new Response(JSON.stringify({ on: false }), { status: 200 });
      if (url.startsWith("/api/schwab/quote")) return new Response(JSON.stringify({ last: 10, bid: 9.9, ask: 10.1, src: "q" }), { status: 200 });
      return new Response(JSON.stringify({}), { status: 200 });
    });
    localStorage.setItem(
      KEPT,
      JSON.stringify({
        layout: 4,
        tiles: [
          { symbol: "QQQ", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "NVDA", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "GLD", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
          { symbol: "SPY", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" },
        ],
      }),
    );

    const root = document.createElement("div");
    document.body.append(root);
    await daytradePage(root);
    await settle();

    // Group tile 1 into a new group via its +Grp menu
    const t0Add = root.querySelector('.dt-tile[data-tile="0"] .dt-tile-grp-add') as HTMLButtonElement;
    t0Add.click();
    const newGrpBtn = [...root.querySelectorAll<HTMLButtonElement>('.dt-tile[data-tile="0"] .dt-grp-opt')].find((b) => b.textContent === "+ New group")!;
    newGrpBtn.click();
    await settle();
    expect(root.querySelectorAll(".dt-pod")).toHaveLength(1);
    expect(loadDaytradePrefs().docks[0].tiles).toEqual([0]);

    // Group tile 2 into another new group
    const t1Add = root.querySelector('.dt-tile[data-tile="1"] .dt-tile-grp-add') as HTMLButtonElement;
    t1Add.click();
    const newGrpBtn2 = [...root.querySelectorAll<HTMLButtonElement>('.dt-tile[data-tile="1"] .dt-grp-opt')].find((b) => b.textContent === "+ New group")!;
    newGrpBtn2.click();
    await settle();
    const pods = [...root.querySelectorAll<HTMLElement>(".dt-pod")];
    expect(pods).toHaveLength(2);
    const firstId = pods[0].dataset.podId;
    const secondId = pods[1].dataset.podId;

    // Move second pod up
    const upBtn = pods[1].querySelector('button[title="Move group up"]') as HTMLButtonElement;
    upBtn.click();
    await settle();
    const podsAfter = [...root.querySelectorAll<HTMLElement>(".dt-pod")];
    expect(podsAfter[0].dataset.podId).toBe(secondId);
    expect(podsAfter[1].dataset.podId).toBe(firstId);
  });

  it("auto-switches stale regular session on webull-live and alpaca-paper tiles during night/pre without mutating a held preview", async () => {
    vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
      if (url === "/api/daytrade") return new Response(JSON.stringify({ on: true }), { status: 200 });
      if (url.endsWith("/trading")) return new Response(JSON.stringify({ on: true }), { status: 200 });
      if (url.startsWith("/api/webull/live/ticket")) {
        return new Response(
          JSON.stringify(
            fillView("webull", {
              on: true,
              live: true,
              phase: "night",
              picker: false,
              accounts: [{ account_id: "wl-1", account_type: "MARGIN", label: "MARGIN · ****1111" }],
              account: { account_id: "wl-1", account_type: "MARGIN", label: "MARGIN · ****1111", buying_power: 1000, cash: 1000 },
              positions: [],
              positions_fresh: true,
              orders: [],
              cap: 500,
              src: "s",
            }),
          ),
          { status: 200 },
        );
      }
      if (url.startsWith("/api/alpaca/ticket")) {
        return new Response(
          JSON.stringify(
            fillView("alpaca", {
              on: true,
              mode: "paper",
              phase: "night",
              account: { key: "KP", buying_power: 2000, cash: 1000, blocked: false },
              positions: [],
              positions_fresh: true,
              orders: [],
              src: "s",
            }),
          ),
          { status: 200 },
        );
      }
      if (init.method === "POST" && url.includes("/preview")) {
        const body = init.body ? JSON.parse(String(init.body)) : {};
        return new Response(
          JSON.stringify(
            fillPreview(
              "alpaca",
              false,
              {
                ok: true,
                ref: "dt-1",
                words: "BUY 10 ABC, LIMIT 1.05, OVERNIGHT, Alpaca paper",
                facts: [],
                src: "s",
              },
              body,
            ),
          ),
          { status: 200 },
        );
      }
      if (url.startsWith("/api/schwab/quote")) {
        const now = Date.now();
        return new Response(JSON.stringify({ last: 1.05, bid: 1.04, ask: 1.05, trade_time: now, quote_time: now, age_s: 1, realtime: true, phase: "night", src: "q" }), { status: 200 });
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    localStorage.setItem(
      KEPT,
      JSON.stringify({
        layout: 2,
        tiles: [
          { symbol: "ABC", bucket: "webull-live", account: "wl-1", unit: "shares", type: "market", session: "regular", size: "10", sizeAt: "webull-live|wl-1", chart: "1m" },
          { symbol: "ABC", bucket: "alpaca-paper", account: "KP", unit: "dollars", type: "market", session: "regular", size: "100", sizeAt: "alpaca-paper|KP", chart: "1m" },
        ],
      }),
    );

    const root = document.createElement("div");
    document.body.append(root);
    await daytradePage(root);
    await settle();

    const wbSel = root.querySelector('.dt-tile[data-tile="0"] select[name="session"]') as HTMLSelectElement;
    const apSel = root.querySelector('.dt-tile[data-tile="1"] select[name="session"]') as HTMLSelectElement;
    const wbType = root.querySelector('.dt-tile[data-tile="0"] select[name="order_type"]') as HTMLSelectElement;
    const apType = root.querySelector('.dt-tile[data-tile="1"] select[name="order_type"]') as HTMLSelectElement;
    expect(wbSel.value).toBe("overnight");
    expect(wbType.value).toBe("limit");
    expect(apSel.value).toBe("overnight");
    expect(apType.value).toBe("limit");
    expect((root.querySelector('.dt-tile[data-tile="1"] form.dt-form') as HTMLFormElement).dataset.unit).toBe("shares");

    // Pre-market clock transition switches both to extended + limit.
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "pre" } }));
    await settle();
    expect(wbSel.value).toBe("extended");
    expect(apSel.value).toBe("extended");

    // Back to night, size alpaca tile, preview it, then verify clock transition does NOT mutate held preview.
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "night" } }));
    await settle();
    expect(apSel.value).toBe("overnight");
    const apQty = root.querySelector('.dt-tile[data-tile="1"] input[name="qty"]') as HTMLInputElement;
    apQty.value = "10";
    apQty.dispatchEvent(new Event("input", { bubbles: true }));
    const apLimit = root.querySelector('.dt-tile[data-tile="1"] input[aria-label="Tile 2 BUY limit"]') as HTMLInputElement;
    apLimit.value = "1.05";
    apLimit.dataset.auto = "0";
    apLimit.dispatchEvent(new Event("input", { bubbles: true }));
    (root.querySelector('.dt-tile[data-tile="1"] button.dt-buy') as HTMLButtonElement).click();
    await settle();
    const apTile = root.querySelector('.dt-tile[data-tile="1"]') as HTMLElement;
    expect((apTile.querySelector(".dt-send") as HTMLButtonElement).hidden, apTile.querySelector(".dt-out")?.textContent ?? "").toBe(false);
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "regular" } }));
    await settle();
    expect(apSel.value).toBe("overnight");
    expect(wbSel.value).toBe("regular");
  });

  describe("the chart's size and moving tiles", () => {
    const LIVE_VIEW = () => ({
      on: true, live: true, accounts: [{ account_id: "WL", account_type: "CASH" }], account: { account_id: "WL", buying_power: 1000 }, positions: [], positions_fresh: true, orders: [],
    });
    const rects = new Map<string, { left: number; top: number; width: number; height: number }>();
    const real = Element.prototype.getBoundingClientRect;
    const HIGH = window.innerHeight;
    const high = (px: number) => {
      window.innerHeight = px;
      window.dispatchEvent(new Event("resize"));
    };
    let sized: Array<() => void> = [];
    let scrolled: number[] = [];
    beforeEach(() => {
      sized = [];
      scrolled = [];
      vi.stubGlobal("ResizeObserver", class {
        constructor(cb: () => void) {
          sized.push(cb);
        }
        observe() {}
        disconnect() {}
      });
      vi.spyOn(window, "scrollBy").mockImplementation(((_x: number, y: number) => void scrolled.push(y)) as any);
      vi.spyOn(window, "scrollTo").mockImplementation((() => {}) as any);
    });
    afterEach(() => {
      Element.prototype.getBoundingClientRect = real;
      rects.clear();
      delete (Element.prototype as any).scrollIntoView;
      window.innerHeight = HIGH;
      vi.restoreAllMocks();
    });
    const box = (el: Element) => {
      const tile = el.closest(".dt-tile") as HTMLElement | null;
      if (el === tile) return rects.get(`tile${tile.dataset.tile}`);
      if (el.classList.contains("dt-pod")) return rects.get((el as HTMLElement).dataset.podId!);
      for (const c of ["chart", "cv-body", "dt-big-btn", "fkeys", "dt-grid", "dt-chart", "dt-chart-bar", "dt-sides", "hlines"]) if (el.classList.contains(c)) return rects.get(c);
      return undefined;
    };
    const place = () => {
      Element.prototype.getBoundingClientRect = function (this: Element) {
        const b = box(this) ?? { left: 0, top: 0, width: 0, height: 0 };
        return { ...b, x: b.left, y: b.top, right: b.left + b.width, bottom: b.top + b.height, toJSON: () => b } as DOMRect;
      };
    };
    const open = async (layout: number, prefs: any = {}, symbols: string[] = []) => {
      vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
        const bare = url.split("?")[0];
        const say = (b: any) => new Response(JSON.stringify(fillFor(init.method ?? "GET", url, b, init.body ? JSON.parse(String(init.body)) : null)), { status: 200 });
        if (bare === "/api/daytrade") return say({ on: true });
        if (bare === "/api/webull/live/trading") return say({ on: true });
        if (bare.endsWith("/trading")) return say({ on: false });
        if (bare === "/api/webull/live/ticket") return say(LIVE_VIEW());
        if (bare === "/api/webull/live/preview") return say({ ref: "W2", words: "BUY 5 ABC", live: true, account_id: "WL" });
        if (bare === "/api/schwab/quote") return say({ last: 1, bid: 0.98, ask: 1.05, src: "q" });
        return say({});
      });
      localStorage.setItem(
        KEPT,
        JSON.stringify({
          layout,
          tiles: Array.from({ length: layout }, (_, i) => ({ symbol: symbols[i] ?? "ABC", bucket: "webull-live", account: "", unit: "shares", type: "limit", session: "regular", size: "5", sizeAt: "webull-live|WL", chart: "1m" })),
        }),
      );
      localStorage.setItem("daytrade.prefs.v1", JSON.stringify(prefs));
      const root = document.createElement("div");
      document.body.append(root);
      await daytradePage(root);
      await settle();
      return root;
    };
    const tileOf = (root: ParentNode, i: number) => root.querySelector(`.dt-tile[data-tile="${i}"]`) as HTMLElement;
    const ptr = (el: EventTarget, kind: string, at: [number, number], more: any = {}) => {
      const { pointerId, pointerType, isPrimary, ...init } = more;
      const ev = new MouseEvent(kind, { bubbles: true, cancelable: true, button: 0, clientX: at[0], clientY: at[1], ...init });
      Object.defineProperties(ev, { pointerId: { value: pointerId ?? 1 }, pointerType: { value: pointerType ?? "mouse" }, isPrimary: { value: isPrimary ?? true } });
      el.dispatchEvent(ev);
    };
    const drag = (el: Element, from: [number, number], to: [number, number], end = true) => {
      ptr(el, "pointerdown", from, { buttons: 1 });
      ptr(window, "pointermove", to, { buttons: 1 });
      if (end) ptr(window, "pointerup", to);
    };
    const hint = () => document.querySelector(".dt-drop-hint")?.textContent ?? null;
    const shown = (root: ParentNode) => [...root.querySelectorAll<HTMLElement>(".dt-tile")].map((x) => x.dataset.tile).join("");
    const chartH = (t: HTMLElement) => t.style.getPropertyValue("--dt-tile-chart-h");
    const preview = async (t: HTMLElement) => {
      (t.querySelector(".dt-buy") as HTMLButtonElement).click();
      await settle();
      const send = t.querySelector(".dt-send") as HTMLButtonElement;
      expect(send.hidden).toBe(false);
      return send;
    };
    const four = () => [0, 1, 2, 3].forEach((i) => rects.set(`tile${i}`, { left: (i % 2) * 500, top: i > 1 ? 400 : 0, width: 500, height: 400 }));
    const withChart = (t: HTMLElement) => {
      const cv = document.createElement("div");
      cv.className = "cv-body";
      const chart = document.createElement("div");
      chart.className = "chart";
      cv.append(chart);
      t.querySelector(".dt-chart")!.append(cv);
    };

    it("Big chart gives the chart the window's height, shortens the rest, keeps a held Preview and its Send, and is kept", async () => {
      const seen = vi.fn();
      (Element.prototype as any).scrollIntoView = seen;
      place();
      rects.set("tile0", { left: 0, top: 200, width: 1500, height: 900 });
      rects.set("cv-body", { left: 0, top: 260, width: 1500, height: 360 });
      window.innerHeight = 1290;
      const root = await open(1);
      const t = tileOf(root, 0);
      withChart(t);
      const send = await preview(t);
      const says = t.querySelector(".dt-says")!.textContent;
      expect(says).toContain("BUY 5 ABC");
      const big = t.querySelector(".dt-big-btn") as HTMLButtonElement;
      big.click();
      await settle();
      expect(t.classList.contains("dt-big")).toBe(true);
      expect(big.getAttribute("aria-pressed")).toBe("true");
      expect(seen).toHaveBeenCalled();
      // The window less 16 and the rows around the chart (900 - 360).
      expect(chartH(t)).toBe("734px");
      expect(tileOf(root, 0)).toBe(t);
      expect(t.querySelector(".dt-send")).toBe(send);
      expect(send.hidden).toBe(false);
      expect(t.querySelector(".dt-says")!.textContent).toBe(says);
      expect(t.textContent).toContain("REAL MONEY");
      for (const c of [".dt-acct", ".dt-buy", ".dt-sell", ".dt-order", ".dt-sendrow"]) expect((t.querySelector(c) as HTMLElement).hidden).toBe(false);
      expect(loadDaytradePrefs().bigTile).toBe(0);

      big.click();
      await settle();
      expect(t.classList.contains("dt-big")).toBe(false);
      expect(t.style.getPropertyValue("--dt-tile-chart-h")).toBe("");
      expect(send.hidden).toBe(false);
      expect(loadDaytradePrefs().bigTile).toBeNull();
    });

    describe("a chart nobody gave a height", () => {
      const wide = (px: number) => vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(px);
      const fit = async (prefs: any = {}, layout = 1, symbols: string[] = []) => {
        vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(min-width: 761px)", addEventListener() {}, removeEventListener() {} }));
        place();
        rects.set("dt-grid", { left: 0, top: 200, width: 700, height: 800 });
        rects.set("tile0", { left: 0, top: 200, width: 700, height: 800 });
        rects.set("cv-body", { left: 0, top: 260, width: 700, height: 360 });
        rects.set("dt-chart", { left: 0, top: 250, width: 700, height: 400 });
        rects.set("dt-chart-bar", { left: 0, top: 650, width: 700, height: 12 });
        rects.set("dt-sides", { left: 0, top: 670, width: 700, height: 180 });
        rects.set("hlines", { left: 0, top: 850, width: 700, height: 40 });
        const root = await open(layout, prefs, symbols);
        withChart(tileOf(root, 0));
        return { root, t: tileOf(root, 0), gridH: () => (root.querySelector(".dt-grid") as HTMLElement).style.getPropertyValue("--dt-chart-h") };
      };

      it("takes what the window leaves over the order area, and waits while a Preview is held", async () => {
        wide(700);
        const { t, gridH } = await fit();
        high(1230);
        // The window from the tiles down (1230 - 200), less the rows round the chart (376).
        expect(gridH()).toBe("654px");
        expect(t.classList.contains("dt-wide")).toBe(false);
        await preview(t);
        high(1130);
        expect(gridH()).toBe("654px");
        (t.querySelector(".dt-clear, .dt-sendrow button:not(.dt-send)") as HTMLButtonElement).click();
        await settle();
        high(1130);
        expect(gridH()).toBe("554px");
      });

      it("is not held up by a tile with no symbol, but waits for a chart that is still to come", async () => {
        wide(700);
        rects.set("tile1", { left: 710, top: 200, width: 700, height: 800 });
        const one = await fit({}, 2, ["ABC", ""]);
        high(1230);
        expect(one.gridH()).toBe("654px");
        one.root.remove();
        const two = await fit({}, 2);
        high(1230);
        expect(two.gridH()).toBe("");
      });

      it("gives way to the order rows from the start, down to its least, and says what is still out of view", async () => {
        wide(700);
        const { root, t, gridH } = await fit();
        const said = () => {
          const note = root.querySelector(".dt-fit-note") as HTMLElement;
          return note.hidden ? "" : note.textContent;
        };
        // The prices, the halts and a position's line are in view.
        high(740);
        expect([gridH(), said()]).toEqual(["164px", ""]);
        // A Preview's answer takes no room.
        await preview(t);
        for (const f of sized) f();
        expect(gridH()).toBe("164px");
        (t.querySelector(".dt-clear, .dt-sendrow button:not(.dt-send)") as HTMLButtonElement).click();
        await settle();
        // Without the position's line, then without the halts.
        high(700);
        expect([gridH(), said()]).toEqual(["166px", ""]);
        high(650);
        expect([gridH(), said()]).toEqual(["156px", ""]);
        // Not even the prices: a small chart would gain nothing.
        high(600);
        expect([gridH(), said()]).toEqual(["360px", "Scroll down for Preview"]);
        high(1230);
        expect([gridH(), said()]).toEqual(["654px", ""]);
      });

      it("changes with a tile's rows, but not under a finger on a touch screen", async () => {
        wide(700);
        const { gridH } = await fit();
        high(1230);
        expect(gridH()).toBe("654px");
        rects.set("hlines", { left: 0, top: 850, width: 700, height: 80 });
        const media = (touch: boolean) => vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(min-width: 761px)" || (touch && q === "(hover: none)"), addEventListener() {}, removeEventListener() {} }));
        media(true);
        for (const f of sized) f();
        expect(gridH()).toBe("654px");
        media(false);
        for (const f of sized) f();
        expect(gridH()).toBe("614px");
      });

      it("has the order area beside it in a wide tile", async () => {
        wide(1200);
        const { t, gridH } = await fit();
        high(1290);
        expect(t.classList.contains("dt-wide")).toBe(true);
        expect(t.style.getPropertyValue("--dt-order-w")).toBe("444px");
        expect(gridH()).toBe("970px");
      });

      it("floated has no order area beside it, also with a Preview held, and has it again once docked", async () => {
        wide(1200);
        const { t } = await fit();
        high(1290);
        const float = t.querySelector(".dt-tile-float") as HTMLButtonElement;
        const wideNow = () => [t.classList.contains("is-floating"), t.classList.contains("dt-wide")];
        expect(wideNow()).toEqual([false, true]);
        float.click();
        expect(wideNow()).toEqual([true, false]);
        float.click();
        expect(wideNow()).toEqual([false, true]);
        const send = await preview(t);
        float.click();
        expect(wideNow()).toEqual([true, false]);
        expect(send.hidden).toBe(false);
      });

      it("floated keeps its answer under its head, or in a low tile up to the tile's edge, and all of it in reach", async () => {
        wide(640);
        const { t } = await fit({ tileFloats: { 0: { floating: true, x: 20, y: 60, w: 640, h: 720 } } });
        const answer = t.querySelector(".dt-answer") as HTMLElement;
        const head = t.querySelector(".dt-head") as HTMLElement;
        const at = (chartFoot: number) => {
          Object.defineProperty(answer, "offsetTop", { configurable: true, value: chartFoot });
          for (const f of sized) f();
          return answer.style.getPropertyValue("--dt-answer-room");
        };
        Object.defineProperties(head, { offsetTop: { value: 8 }, offsetHeight: { value: 90 } });
        Object.defineProperty(answer, "offsetTop", { configurable: true, value: 400 });
        await preview(t);
        expect(answer.style.getPropertyValue("--dt-answer-room")).toBe("302px");
        // Made low while it shows: over the head, but never above the tile, where nothing scrolls to it.
        expect(at(250)).toBe("160px");
        expect(at(136)).toBe("136px");
        const css = await styles();
        const sheet = t.querySelector(".dt-answer-sheet")!;
        expect(wins(css, sheet, "max-height")).toBe("var(--dt-answer-room, 240px)");
        expect(wins(css, sheet, "overflow-y")).toBe("auto");
        expect(wins(css, t.querySelector(".dt-out")!, "min-height")).toBe("calc(36px * var(--fs-k))");
      });

      it("a narrow group leaves its tiles room for an answer, however many stand side by side", async () => {
        const css = await styles();
        const pod = document.createElement("div");
        pod.className = "dt-pod is-floating";
        pod.innerHTML = '<div class="dt-pod-body"><div class="dt-pod-grid"></div></div>';
        const body = pod.firstElementChild!;
        const tiles = body.firstElementChild!;
        const columns = (el: Element) => wins(css, el, "grid-template-columns");
        expect(columns(body)).toBe("minmax(min-content, 1fr) 8px minmax(200px, var(--dt-dock-w, 320px))");
        expect(columns(tiles)).toBe("repeat(2, minmax(160px, 1fr))");
        for (const n of [1, 2, 3, 4]) {
          tiles.className = `dt-pod-grid dt-cols-${n}`;
          expect(columns(tiles)).toContain("minmax(160px, 1fr)");
        }
        for (const set of [() => (pod.dataset.dockSide = "left"), () => (pod.dataset.dockSide = "bottom"), () => pod.classList.add("collapsed"), () => pod.classList.add("dock-floating")]) {
          set();
          expect(columns(body)).toContain("minmax(min-content, 1fr)");
        }
      });

      it("keeps the height chosen in Customize", async () => {
        wide(1200);
        const { gridH } = await fit({ chartHeight: 260 });
        high(1290);
        expect(gridH()).toBe("");
      });
    });

    it("Big chart makes the other tiles small, keeps a held Preview in one, and gives each its own size back", async () => {
      const root = await open(4);
      drag(tileOf(root, 1).querySelector(".dt-chart-bar")!, [10, 100], [10, 160]);
      expect(chartH(tileOf(root, 1))).toBe("300px");
      const other = tileOf(root, 0);
      const send = await preview(other);
      const says = other.querySelector(".dt-says")!.textContent;
      const big = tileOf(root, 2).querySelector(".dt-big-btn") as HTMLButtonElement;
      big.click();
      await settle();
      for (const i of [0, 1, 3]) {
        const t = tileOf(root, i);
        expect(t.classList.contains("dt-small")).toBe(true);
        expect(chartH(t)).toBe("150px");
      }
      expect(tileOf(root, 2).classList.contains("dt-small")).toBe(false);
      expect(other.querySelector(".dt-send")).toBe(send);
      expect(send.hidden).toBe(false);
      expect(other.querySelector(".dt-says")!.textContent).toBe(says);

      big.click();
      await settle();
      expect(root.querySelectorAll(".dt-small")).toHaveLength(0);
      expect(chartH(tileOf(root, 0))).toBe("");
      expect(chartH(tileOf(root, 1))).toBe("300px");
      expect(send.hidden).toBe(false);
    });

    it("the bar under the chart sets its height; Customize's height takes it back", async () => {
      const root = await open(1);
      const t = tileOf(root, 0);
      const bar = t.querySelector(".dt-chart-bar") as HTMLElement;
      expect(bar.previousElementSibling!.classList.contains("dt-chartwrap")).toBe(true);
      drag(bar, [10, 100], [10, 400]);
      expect(loadDaytradePrefs().tileSizes[0]?.chartHeightPx).toBe(540);
      bar.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
      expect(loadDaytradePrefs().tileSizes[0]).toBeUndefined();

      drag(bar, [10, 100], [10, 160]);
      expect(t.style.getPropertyValue("--dt-tile-chart-h")).toBe("300px");
      (root.querySelector(".dt-custom-toggle") as HTMLButtonElement).click();
      [...root.querySelectorAll<HTMLButtonElement>(".dt-custom-bar button")].find((b) => b.textContent === "XL (440)")!.click();
      expect(t.style.getPropertyValue("--dt-tile-chart-h")).toBe("");
    });

    it("a tile dragged by its title bar goes where another is, or floats inside the window; a small move or Escape does nothing", async () => {
      place();
      rects.set("tile0", { left: 0, top: 0, width: 500, height: 400 });
      rects.set("tile1", { left: 500, top: 0, width: 500, height: 400 });
      const root = await open(2);
      const t = tileOf(root, 0);
      const head = () => tileOf(root, 0).querySelector(".dt-head") as HTMLElement;

      drag(head(), [100, 10], [110, 14]);
      expect(loadDaytradePrefs().tileFloats[0]?.floating ?? false).toBe(false);
      drag(head(), [100, 10], [300, 700], false);
      expect(document.querySelector(".dt-drop-hint")!.textContent).toBe("Let go to float it here");
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
      window.dispatchEvent(new MouseEvent("pointerup", { clientX: 300, clientY: 700 }));
      expect(document.querySelector(".dt-drop-hint")).toBeNull();
      expect(t.style.left + t.style.top).toBe("");
      expect(loadDaytradePrefs().tileFloats[0]?.floating ?? false).toBe(false);
      // From a button or the symbol box nothing moves.
      drag(t.querySelector(".dt-sym")!, [100, 10], [300, 700]);
      expect(loadDaytradePrefs().tileFloats[0]?.floating ?? false).toBe(false);

      drag(head(), [100, 10], [300, 5000]);
      const f = loadDaytradePrefs().tileFloats[0];
      expect(f.floating).toBe(true);
      expect(f.y + f.h).toBeLessThanOrEqual(window.innerHeight);
      expect(tileOf(root, 0)).toBe(t);
      (root.querySelector(".dt-dock-all") as HTMLButtonElement).click();

      drag(head(), [100, 10], [700, 100]);
      await settle();
      expect(loadDaytradePrefs().tileFloats[0]?.floating).toBe(false);
      expect([...root.querySelectorAll<HTMLElement>(".dt-tile")].map((x) => x.dataset.tile)).toEqual(["1", "0"]);
    });

    it("a big chart keeps its height while a Preview is held or on its way, whatever the window does, and is fitted once it ends", async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        place();
        rects.set("tile0", { left: 0, top: 0, width: 1500, height: 900 });
        rects.set("cv-body", { left: 0, top: 60, width: 1500, height: 360 });
        window.innerHeight = 1290;
        const root = await open(1);
        const t = tileOf(root, 0);
        withChart(t);
        (t.querySelector(".dt-big-btn") as HTMLButtonElement).click();
        expect(chartH(t)).toBe("734px");
        high(1200);
        expect(chartH(t)).toBe("644px");

        // On its way: from the tap itself, before the ticket is asked.
        (t.querySelector(".dt-buy") as HTMLButtonElement).click();
        high(1100);
        expect(chartH(t)).toBe("644px");
        await settle();
        const send = t.querySelector(".dt-send") as HTMLButtonElement;
        expect(send.hidden).toBe(false);
        high(1000);
        sized.forEach((f) => f());
        t.dispatchEvent(new Event("pointerleave"));
        vi.advanceTimersByTime(2000);
        expect(chartH(t)).toBe("644px");
        expect(send.hidden).toBe(false);

        (t.querySelector(".dt-clear") as HTMLButtonElement).click();
        await settle();
        const over = vi.spyOn(t, "matches").mockReturnValue(true);
        vi.advanceTimersByTime(2000);
        expect(chartH(t)).toBe("644px");
        over.mockRestore();
        vi.advanceTimersByTime(2000);
        expect(chartH(t)).toBe("444px");
      } finally {
        vi.useRealTimers();
      }
    });

    it("a big chart keeps its height while another tile holds a Preview", async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        place();
        four();
        rects.set("cv-body", { left: 0, top: 60, width: 500, height: 100 });
        window.innerHeight = 900;
        const root = await open(4, { bigTile: 0 });
        const t = tileOf(root, 0);
        withChart(t);
        sized.forEach((f) => f());
        expect(chartH(t)).toBe("584px");
        const send = await preview(tileOf(root, 1));
        rects.set("tile0", { left: 0, top: 0, width: 500, height: 437 });
        sized.forEach((f) => f());
        t.dispatchEvent(new Event("pointerleave"));
        vi.advanceTimersByTime(2000);
        expect(chartH(t)).toBe("584px");
        expect(send.hidden).toBe(false);
        (tileOf(root, 1).querySelector(".dt-clear") as HTMLButtonElement).click();
        await settle();
        vi.advanceTimersByTime(2000);
        expect(chartH(t)).toBe("547px");
      } finally {
        vi.useRealTimers();
      }
    });

    it("a floating tile whose drop is refused stays where it was let go; another number of tiles waits for a held Preview", async () => {
      place();
      four();
      const root = await open(4, { tileOrder: [1, 0, 2, 3], tileFloats: { 2: { floating: true, x: 100, y: 100, w: 400, h: 300 } } });
      const held = tileOf(root, 1);
      const send = await preview(held);
      drag(tileOf(root, 2).querySelector(".dt-head")!, [110, 110], [160, 140]);
      await settle();
      expect(loadDaytradePrefs().tileFloats[2]).toMatchObject({ floating: true, x: 150, y: 130 });
      ([...root.querySelectorAll(".seg button")] as HTMLButtonElement[]).find((b) => b.textContent === "2")!.click();
      await settle();
      expect(tileOf(root, 1)).toBe(held);
      expect(send.hidden).toBe(false);
      expect(root.querySelector(".dt-layout-note")!.textContent).toContain("A Preview is held");
    });

    it("a big chart is never smaller than its usual height, and a tile made again under the pointer is fitted", async () => {
      place();
      four();
      rects.set("cv-body", { left: 0, top: 60, width: 500, height: 100 });
      window.innerHeight = 500;
      const root = await open(4, { bigTile: 1 });
      const t = tileOf(root, 1);
      withChart(t);
      sized.forEach((f) => f());
      expect(chartH(t)).toBe("240px");
      high(900);
      expect(chartH(t)).toBe("584px");

      const over = vi.spyOn(Element.prototype, "matches").mockReturnValue(true);
      (t.querySelector('[aria-label^="Move tile 2"]') as HTMLButtonElement).click();
      const again = tileOf(root, 1);
      expect(again).not.toBe(t);
      expect(chartH(again)).toBe("");
      withChart(again);
      sized.forEach((f) => f());
      expect(chartH(again)).toBe("584px");
      over.mockRestore();
    });

    it("leaving Big keeps what was pressed under the pointer, and the big tile takes no width by hand", async () => {
      place();
      four();
      rects.set("dt-big-btn", { left: 900, top: 20, width: 80, height: 20 });
      const root = await open(4, { bigTile: 3 });
      const t = tileOf(root, 3);
      drag(t.querySelector(".dt-tile-rh-e")!, [500, 100], [100, 100]);
      expect(loadDaytradePrefs().tileSizes[3]).toBeUndefined();
      drag(t.querySelector(".dt-tile-rh-se")!, [500, 100], [100, 160]);
      expect(loadDaytradePrefs().tileSizes[3]).toEqual({ chartHeightPx: 300 });
      expect(loadDaytradePrefs().bigTile).toBeNull();

      const big = t.querySelector(".dt-big-btn") as HTMLButtonElement;
      big.click();
      scrolled = [];
      const was = Element.prototype.getBoundingClientRect;
      Element.prototype.getBoundingClientRect = function (this: Element) {
        if (this === big) return { top: t.classList.contains("dt-big") ? 20 : 1043 } as DOMRect;
        return was.call(this);
      };
      big.click();
      expect(scrolled).toEqual([1023]);
    });

    it("in a narrow window the bar starts from the chart's own height, so grabbing it adds nothing", async () => {
      place();
      rects.set("cv-body", { left: 0, top: 0, width: 600, height: 281 });
      rects.set("chart", { left: 0, top: 41, width: 600, height: 240 });
      vi.stubGlobal("matchMedia", (q: string) => ({ matches: q.includes("760px"), addEventListener: () => {}, removeEventListener: () => {} }));
      const root = await open(1);
      const t = tileOf(root, 0);
      withChart(t);
      drag(t.querySelector(".dt-chart-bar")!, [10, 100], [10, 102]);
      expect(loadDaytradePrefs().tileSizes[0]?.chartHeightPx).toBe(242);
    });

    it("no tile is dropped while a Preview is held: the drag says why and the Preview stays; floating one keeps it", async () => {
      place();
      four();
      const root = await open(4);
      const held = tileOf(root, 1);
      const send = await preview(held);
      drag(tileOf(root, 0).querySelector(".dt-head")!, [100, 10], [700, 100], false);
      expect(hint()).toBe("A Preview is held: send it or clear it before moving tiles.");
      ptr(window, "pointerup", [700, 100]);
      await settle();
      expect(shown(root)).toBe("0123");
      expect(tileOf(root, 1)).toBe(held);
      expect(send.hidden).toBe(false);
      expect(root.querySelector(".dt-layout-note")!.textContent).toContain("A Preview is held");

      drag(held.querySelector(".dt-head")!, [600, 10], [600, 5000]);
      expect(loadDaytradePrefs().tileFloats[1]?.floating).toBe(true);
      expect(tileOf(root, 1)).toBe(held);
      expect(send.hidden).toBe(false);
    });

    it("dropped on another the two change places and no other moves; the big one is only floated", async () => {
      place();
      four();
      const root = await open(4);
      drag(tileOf(root, 3).querySelector(".dt-head")!, [600, 410], [100, 100], false);
      expect(hint()).toBe("Let go to change places with tile 1");
      ptr(window, "pointerup", [100, 100]);
      await settle();
      expect(shown(root)).toBe("3120");
      (tileOf(root, 0).querySelector(".dt-big-btn") as HTMLButtonElement).click();
      drag(tileOf(root, 0).querySelector(".dt-head")!, [600, 410], [700, 100], false);
      expect(hint()).toBe("Let go to float it here");
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
      expect(shown(root)).toBe("3120");
    });

    it("a drop goes to what is seen at the pointer, not to a tile under a floating group", async () => {
      place();
      four();
      const float = { floating: true, x: 500, y: 0, w: 400, h: 300 };
      const root = await open(4, { docks: [{ id: "a", name: "Group A", color: "blue", tiles: [3], activeTile: 3, adjacent: [], collapsed: false, side: "right", widthPx: 320, heightPx: 460, podFloat: float }], nextDockSeq: 2 });
      rects.set("tile3", { left: 0, top: 0, width: 0, height: 0 });
      rects.set("a", { left: 500, top: 0, width: 400, height: 300 });
      drag(tileOf(root, 0).querySelector(".dt-head")!, [100, 10], [700, 100], false);
      expect(hint()).toBe("Let go to move it to Group A");
      ptr(window, "pointermove", [700, 350], { buttons: 1 });
      expect(hint()).toBe("Let go to change places with tile 2");
      ptr(window, "pointermove", [700, 100], { buttons: 1 });
      ptr(window, "pointerup", [700, 100]);
      await settle();
      expect(loadDaytradePrefs().docks[0].tiles).toEqual([0, 3]);
    });

    it("a drag follows one press: not a ctrl-click, a second finger, or a mouse whose button was let go unseen", async () => {
      place();
      four();
      const root = await open(4);
      const head = tileOf(root, 0).querySelector(".dt-head")!;
      ptr(head, "pointerdown", [100, 10], { ctrlKey: true, buttons: 1 });
      ptr(window, "pointermove", [700, 100], { buttons: 1 });
      expect(hint()).toBeNull();
      ptr(head, "pointerdown", [100, 10], { pointerType: "touch", isPrimary: false, buttons: 1 });
      ptr(window, "pointermove", [700, 100], { pointerType: "touch", buttons: 1 });
      expect(hint()).toBeNull();

      ptr(head, "pointerdown", [100, 10], { pointerType: "touch", pointerId: 5, buttons: 1 });
      ptr(window, "pointermove", [110, 100], { pointerType: "touch", pointerId: 5, buttons: 1 });
      expect(hint()).toBe("Let go to float it here");
      ptr(window, "pointermove", [700, 100], { pointerType: "touch", pointerId: 6, buttons: 1 });
      ptr(window, "pointerup", [700, 100], { pointerType: "touch", pointerId: 6 });
      expect(hint()).toBe("Let go to float it here");
      ptr(window, "pointercancel", [110, 100], { pointerType: "touch", pointerId: 5 });
      expect(hint()).toBeNull();

      ptr(head, "pointerdown", [100, 10], { buttons: 1 });
      ptr(window, "pointermove", [700, 100], { buttons: 1 });
      expect(hint()).toBe("Let go to change places with tile 2");
      ptr(window, "pointermove", [710, 100], { buttons: 0 });
      expect(hint()).toBeNull();
      ptr(window, "pointerup", [710, 100]);
      await settle();
      expect(shown(root)).toBe("0123");
      expect(loadDaytradePrefs().tileFloats[0]?.floating ?? false).toBe(false);

      // An engine that never says a button is down still drags.
      ptr(head, "pointerdown", [100, 10], { buttons: 0 });
      ptr(window, "pointermove", [700, 100], { buttons: 0 });
      ptr(window, "pointermove", [710, 100], { buttons: 0 });
      ptr(window, "pointerup", [710, 100]);
      await settle();
      expect(shown(root)).toBe("1023");
    });

    it("groups change places, and a tile moves to another group, by dragging", async () => {
      place();
      const dock = (id: string, name: string, tiles: number[]) => ({ id, name, color: "blue", tiles, activeTile: tiles[0], adjacent: [], collapsed: false, side: "right", widthPx: 320, heightPx: 460 });
      rects.set("a", { left: 0, top: 0, width: 1000, height: 300 });
      rects.set("b", { left: 0, top: 300, width: 1000, height: 300 });
      const root = await open(2, { docks: [dock("a", "Group A", [0]), dock("b", "Group B", [1])], nextDockSeq: 3 });
      const pods = () => [...root.querySelectorAll<HTMLElement>(".dt-pod")].map((p) => p.dataset.podId);
      expect(pods()).toEqual(["a", "b"]);
      drag(root.querySelector('.dt-pod[data-pod-id="a"] .dt-pod-head')!, [500, 10], [500, 400]);
      await settle();
      expect(pods()).toEqual(["b", "a"]);
      drag(tileOf(root, 0).querySelector(".dt-head")!, [100, 20], [500, 400]);
      await settle();
      expect(loadDaytradePrefs().docks.find((d) => d.id === "b")!.tiles).toEqual([0, 1]);
    });
  });
});
