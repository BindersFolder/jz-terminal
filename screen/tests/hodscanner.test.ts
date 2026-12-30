// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  HOD_LAYOUT_KEY,
  HOD_STRATEGIES,
  applyHodViewMode,
  collapseBursts,
  chartBoxOf,
  defaultHodLayout,
  hasActiveCaution,
  strong,
  hodScannerView,
  loadHodLayout,
  mergeJzEnrichment,
  moveHodItem,
  orderedRankedMetas,
  parseHodCsv,
  resizeHodPanel,
  saveHodLayout,
  type HodAlertEvent,
} from "../src/scanner/hodview";
import { setBusFactory } from "../src/windows";

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
  setBusFactory(null);
  document.body.replaceChildren();
});

function makeEv(over: Partial<HodAlertEvent>): HodAlertEvent {
  return {
    id: 1,
    timestamp_ms: 1_700_000_000_000,
    symbol: "SKIL",
    price: 5.31,
    volume: 1_200_000,
    float_shares: 3_500_000,
    relative_volume_daily: 6.2,
    relative_volume_5m_pct: 2400,
    gap_pct: 18.5,
    change_from_close_pct: 45.3,
    strategy: "low_float_high_rel_vol",
    strategy_name: "Low Float - High Rel Vol",
    row_color: "#23FF0A",
    matched_strategies: ["low_float_high_rel_vol"],
    news_freshness: "none",
    ...over,
  };
}

describe("hodview helpers", () => {
  it("defines all 11 calibrated HOD strategies", () => {
    expect(HOD_STRATEGIES).toHaveLength(11);
    expect(new Set(HOD_STRATEGIES.map((s) => s.kind)).size).toBe(11);
  });

  it("collapses 6-second same-symbol bursts and preserves confluence badges", () => {
    const t0 = 1_700_000_000_000;
    const events: HodAlertEvent[] = [
      makeEv({ id: 1, timestamp_ms: t0, symbol: "SKIL", matched_strategies: ["low_float_high_rel_vol"] }),
      makeEv({ id: 2, timestamp_ms: t0 + 3000, symbol: "SKIL", price: 5.45, matched_strategies: ["squeeze_up5_in5_min"] }),
      makeEv({ id: 3, timestamp_ms: t0 + 15000, symbol: "SKIL", price: 5.6, matched_strategies: ["squeeze_up10_in10_min"] }),
    ];

    const collapsed = collapseBursts(events, 6);
    expect(collapsed).toHaveLength(2);
    // Newest burst is standalone t0+15s; earlier burst merges t0 and t0+3s.
    expect(collapsed[0].latest.id).toBe(3);
    expect(collapsed[1].burst_count).toBe(2);
    expect(collapsed[1].burst_span_secs).toBe(3);
    expect(collapsed[1].latest.matched_strategies).toEqual(["low_float_high_rel_vol", "squeeze_up5_in5_min"]);

    const unique = applyHodViewMode(collapsed, "unique");
    expect(unique).toHaveLength(1);
    expect(unique[0].burst_count).toBe(3);
    expect(unique[0].latest.matched_strategies).toContain("squeeze_up10_in10_min");
  });

  it("a number is strong from the same place as when it had a fill, and JZ enrichment badges", () => {
    for (const [kind, at, below] of [["chg", 50, 49.9], ["rvol", 10, 9.9], ["rvol5m", 2000, 1999], ["float", 5_000_000, 5_000_001]] as const) {
      expect([strong(kind, at), strong(kind, below), strong(kind, null)]).toEqual([" strong", "", ""]);
    }

    const jz = mergeJzEnrichment("SKIL", {
      SKIL: {
        symbol: "SKIL",
        score: { met: 5, total: 5 },
        caution: { china_hk: { flagged: true, label: "CN/HK" } },
      },
    });
    expect(jz?.score?.met).toBe(5);
    expect(hasActiveCaution(jz)).toBe(true);
    expect(hasActiveCaution(null)).toBe(false);
  });

  it("parses CSV exports into replayable HOD events", () => {
    const csv = [
      "time_et,symbol,strategy,price,volume,float_shares,relative_volume_daily,relative_volume_5m_pct,gap_pct,change_from_close_pct,headline",
      '09:35:01,MEI,Low Float - High Rel Vol,7.93,1.2M,4.5M,5.2,2100,15.0,32.5,"Contract win"',
      "09:35:05,GVAI,Squeeze Alert - Up 5% in 5min,5.75,450K,8.1M,3.1,420,8.2,14.1,",
    ].join("\n");
    const parsed = parseHodCsv(csv);
    expect(parsed).toHaveLength(2);
    expect(parsed[0].symbol).toBe("MEI");
    expect(parsed[0].volume).toBe(1_200_000);
    expect(parsed[0].float_shares).toBe(4_500_000);
    expect(parsed[0].news?.headline).toBe("Contract win");
    expect(parsed[1].symbol).toBe("GVAI");
    expect(parsed[1].strategy).toBe("squeeze_up5_in5_min");
  });
});

function ptEvt(type: string, clientX: number, clientY: number): Event {
  return Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
    clientX,
    clientY,
    button: 0,
  });
}

function sampleHodApi() {
  return {
    on: true,
    stats: { tracked_symbols: 3, alert_rows: 1 },
    ranked_meta: [
      { kind: "five_pillars", name: "5 Pillars Scan", primary_metric: "5P" },
      { kind: "top_gainers", name: "Top Gainers", primary_metric: "CHG%" },
      { kind: "most_active", name: "Most Active", primary_metric: "VOL" },
    ],
    scanners: {
      five_pillars: [{ symbol: "JUNS", price: 3.26, change_from_close_pct: 225.7, relative_volume_daily: 219.6 }],
      top_gainers: [{ symbol: "OMSW", price: 1.06, change_from_close_pct: 102.5, relative_volume_daily: 245.4 }],
      most_active: [{ symbol: "CGTL", price: 1.92, change_from_close_pct: 31.5, relative_volume_daily: 10.9 }],
    },
    alerts: [
      {
        group_id: 1,
        latest: makeEv({ id: 1, symbol: "ASSX", price: 1.7 }),
        burst_count: 1,
        burst_span_secs: 0,
        children: [makeEv({ id: 1, symbol: "ASSX", price: 1.7 })],
      },
    ],
    jz_by_symbol: {
      JUNS: { symbol: "JUNS", score: { met: 4, total: 5 } },
      OMSW: { symbol: "OMSW", score: { met: 2, total: 5 } },
    },
  };
}

describe("hod scanner layout helpers & movable/lockable UI", () => {
  it("loads, sanitizes, clamps, moves, orders, and resizes HOD layout state safely", () => {
    const def = defaultHodLayout();
    expect(def.locked).toBe(true);
    expect(def.dashPanels.map((p) => p.id)).toEqual(["momentum", "ranked-1", "ranked-2"]);
    expect(loadHodLayout()).toEqual(def);

    localStorage.setItem(HOD_LAYOUT_KEY, "{bad json");
    expect(loadHodLayout()).toEqual(def);

    // Out-of-range values, duplicate IDs, missing momentum panel get normalized
    localStorage.setItem(
      HOD_LAYOUT_KEY,
      JSON.stringify({
        locked: false,
        drawerWidthPx: 9999,
        dashPanels: [
          { id: "ranked-1", kind: "ranked", scanner: "top_gainers", cols: 24, rows: 2, heightPx: 50 },
          { id: "ranked-1", kind: "ranked", scanner: "most_active", cols: 4, rows: 1, heightPx: 300 },
        ],
        rankedOrder: ["top_gainers", "", "top_gainers"],
        rankedSizes: { top_gainers: { cols: 1, heightPx: 5000 } },
      }),
    );
    const loaded = loadHodLayout();
    expect(loaded.locked).toBe(false);
    expect(loaded.drawerWidthPx).toBe(4000);
    expect([loaded.chartSide, loaded.chartHeightPx]).toEqual(["right", null]);
    expect(loaded.dashPanels[0].kind).toBe("momentum");
    expect(loaded.dashPanels.map((p) => p.id)).toEqual(["momentum", "ranked-1"]);
    expect(loaded.dashPanels[1]).toMatchObject({ cols: 12, rows: 1, heightPx: 180 });
    expect(loaded.rankedOrder).toEqual(["top_gainers"]);
    expect(loaded.rankedSizes.top_gainers).toEqual({ cols: 3, heightPx: 4000 });

    // moveHodItem handles before/after and index shift cleanly
    expect(moveHodItem(["a", "b", "c"], 0, 2, "after")).toEqual(["b", "c", "a"]);
    expect(moveHodItem(["a", "b", "c"], 0, 2, "before")).toEqual(["b", "a", "c"]);
    expect(moveHodItem(["a", "b", "c"], 2, 0, "before")).toEqual(["c", "a", "b"]);
    expect(moveHodItem(["a", "b", "c"], 1, 1, "before")).toEqual(["a", "b", "c"]);
    expect(moveHodItem(["a", "b", "c"], -1, 1, "before")).toEqual(["a", "b", "c"]);

    // orderedRankedMetas preserves saved order then appends unseen kinds
    expect(
      orderedRankedMetas([{ kind: "a" }, { kind: "b" }, { kind: "c" }], ["c", "missing", "a"]).map((m) => m.kind),
    ).toEqual(["c", "a", "b"]);

    // resizeHodPanel clamps, to a tenth of a column, and clears 2R at full width
    const p2r = { id: "m", kind: "momentum" as const, cols: 8, rows: 2 as const, heightPx: 560 };
    expect(resizeHodPanel(p2r, { cols: 20 })).toMatchObject({ cols: 12, rows: 1 });
    expect(resizeHodPanel(p2r, { heightPx: 320 })).toMatchObject({ cols: 8, rows: 2, heightPx: 320 });
    expect(resizeHodPanel(p2r, { cols: 6.34 })).toMatchObject({ cols: 6.3, rows: 2, heightPx: 560 });

    saveHodLayout(loaded);
    expect(loadHodLayout()).toEqual(loaded);
  });

  it("lists fill the window until one is given a height, which is kept", async () => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(sampleHodApi()), { status: 200 }));
    const base = defaultHodLayout();
    base.dashPanels[2] = { ...base.dashPanels[2], heightPx: 320 };
    localStorage.setItem(HOD_LAYOUT_KEY, JSON.stringify(base));
    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));
    const card = (id: string) => host.querySelector<HTMLElement>(`[data-hod-panel-id="${id}"]`)!.style;
    expect(card("momentum").minHeight).toContain("--hod-left");
    expect(card("ranked-1").height).toContain("--hod-left");
    expect(card("ranked-2").height).toBe("320px");
    view.stop();
    host.remove();
    localStorage.removeItem(HOD_LAYOUT_KEY);
  });

  it("an edge is dragged without Arrange: the lists beside give the room, and the size is kept", async () => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(sampleHodApi()), { status: 200 }));
    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));
    // 1,200 px across: 10 px a column. The usual widths have given the stream 87 of them.
    const box = (left: number, right: number, top: number, bottom: number) => () => ({ left, right, top, bottom, width: right - left, height: bottom - top, x: left, y: top, toJSON() {} }) as DOMRect;
    const place = () => {
      host.querySelector<HTMLElement>(".hod-dash-grid")!.getBoundingClientRect = box(0, 1200, 0, 600);
      const at = { momentum: box(0, 858, 0, 600), "ranked-1": box(870, 1188, 0, 294), "ranked-2": box(870, 1188, 306, 600) };
      for (const [id, r] of Object.entries(at)) host.querySelector<HTMLElement>(`[data-hod-panel-id="${id}"]`)!.getBoundingClientRect = r;
    };
    const drag = (id: string, edge: "e" | "s", dx: number, dy: number) => {
      place();
      host.querySelector(`[data-hod-panel-id="${id}"] .hod-resize-${edge}`)!.dispatchEvent(ptEvt("pointerdown", 500, 300));
      window.dispatchEvent(ptEvt("pointermove", 500 + dx, 300 + dy));
      window.dispatchEvent(ptEvt("pointerup", 500 + dx, 300 + dy));
    };
    const cols = () => loadHodLayout().dashPanels.map((p) => p.cols);
    const before = localStorage.getItem(HOD_LAYOUT_KEY);
    drag("momentum", "e", 0, 0);
    expect(localStorage.getItem(HOD_LAYOUT_KEY), "a press alone changes nothing").toBe(before);
    drag("momentum", "e", -100, 0);
    expect(cols()).toEqual([7.7, 4.3, 4.3]);
    expect(host.querySelector(".hod-dash-grid.is-sized")).not.toBeNull();
    drag("momentum", "e", 100, 0);
    expect(cols(), "a list keeps three columns").toEqual([9, 3, 3]);
    drag("ranked-1", "e", 200, 0);
    expect(cols(), "the page's edge is the end").toEqual([9, 3, 3]);
    drag("momentum", "s", 0, -200);
    expect(loadHodLayout().dashPanels[0]).toMatchObject({ heightPx: 400, rows: 2 });
    expect(host.querySelector<HTMLElement>('[data-hod-panel-id="momentum"]')!.style.height).toBe("400px");
    view.stop();
    host.remove();
    localStorage.removeItem(HOD_LAYOUT_KEY);
  });

  it("containment wraps every scanner card in .scroll and supports lock/unlock, move buttons, drag-to-move, resize, add/remove, reset, and persistence", async () => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(sampleHodApi()), { status: 200 }));

    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));

    const ids = () => [...host.querySelectorAll<HTMLElement>(".hod-card[data-hod-panel-id]")].map((el) => el.dataset.hodPanelId);
    const lockBtn = () => host.querySelector<HTMLButtonElement>(".hod-lock-btn")!;

    // 1) Starts locked: edges to drag, no other edit controls, every card has .scroll containment
    expect(lockBtn().textContent).toBe("Arrange");
    expect(host.querySelector(".hod-shell")!.classList.contains("is-unlocked")).toBe(false);
    expect(host.querySelector(".hod-grip")).toBeNull();
    expect(host.querySelectorAll(".hod-resize-e")).toHaveLength(3);
    expect(ids()).toEqual(["momentum", "ranked-1", "ranked-2"]);
    for (const card of host.querySelectorAll<HTMLElement>(".hod-card[data-hod-panel-id]")) {
      expect(card.querySelector(":scope > .scroll")).not.toBeNull();
    }

    // Attempted drag while locked changes nothing
    const lockedCard = host.querySelector<HTMLElement>('[data-hod-panel-id="momentum"]')!;
    const lockedHead = lockedCard.querySelector<HTMLElement>(".hod-card-head")!;
    lockedHead.dispatchEvent(ptEvt("pointerdown", 10, 10));
    window.dispatchEvent(ptEvt("pointermove", 500, 10));
    window.dispatchEvent(ptEvt("pointerup", 500, 10));
    expect(ids()).toEqual(["momentum", "ranked-1", "ranked-2"]);

    // 2) Unlock: reveals grips, move buttons, resize handles, + Add Scanner, Reset Layout
    lockBtn().click();
    expect(lockBtn().textContent).toBe("Done");
    expect(lockBtn().getAttribute("aria-pressed")).toBe("true");
    expect(host.querySelector(".hod-shell")!.classList.contains("is-unlocked")).toBe(true);
    expect(host.querySelector(".hod-grip")).not.toBeNull();
    expect(host.querySelector(".hod-resize-e")).not.toBeNull();
    expect(host.querySelector(".hod-resize-s")).not.toBeNull();
    expect(host.querySelector(".hod-resize-se")).not.toBeNull();

    // 3) Reorder using Move Later button & verify persistence
    const firstCard = host.querySelector<HTMLElement>('[data-hod-panel-id="momentum"]')!;
    firstCard.querySelector<HTMLButtonElement>('button[aria-label="Move scanner later"]')!.click();
    expect(ids()).toEqual(["ranked-1", "momentum", "ranked-2"]);
    expect(loadHodLayout().dashPanels.map((p) => p.id)).toEqual(["ranked-1", "momentum", "ranked-2"]);

    // 4) Pointer drag reorder (`ranked-2` -> before `ranked-1`)
    const cards = [...host.querySelectorAll<HTMLElement>(".hod-card[data-hod-panel-id]")];
    cards[0].getBoundingClientRect = () => ({ left: 0, right: 300, top: 0, bottom: 250, width: 300, height: 250, x: 0, y: 0, toJSON() {} } as DOMRect);
    cards[1].getBoundingClientRect = () => ({ left: 310, right: 900, top: 0, bottom: 500, width: 590, height: 500, x: 310, y: 0, toJSON() {} } as DOMRect);
    cards[2].getBoundingClientRect = () => ({ left: 910, right: 1200, top: 0, bottom: 250, width: 290, height: 250, x: 910, y: 0, toJSON() {} } as DOMRect);

    const srcHead = cards[2].querySelector<HTMLElement>(".hod-card-head")!;
    srcHead.dispatchEvent(ptEvt("pointerdown", 950, 20));
    window.dispatchEvent(ptEvt("pointermove", 50, 40)); // left side of card[0] -> "before"
    expect(cards[0].classList.contains("hod-drop-before")).toBe(true);
    expect(document.querySelector(".hod-drag-ghost")).not.toBeNull();
    window.dispatchEvent(ptEvt("pointerup", 50, 40));
    expect(document.querySelector(".hod-drag-ghost")).toBeNull();
    expect(ids()).toEqual(["ranked-2", "ranked-1", "momentum"]);

    // Escape cancels drag without altering order
    const nowCards = [...host.querySelectorAll<HTMLElement>(".hod-card[data-hod-panel-id]")];
    nowCards[0].getBoundingClientRect = () => ({ left: 0, right: 300, top: 0, bottom: 250, width: 300, height: 250, x: 0, y: 0, toJSON() {} } as DOMRect);
    nowCards[1].getBoundingClientRect = () => ({ left: 310, right: 610, top: 0, bottom: 250, width: 300, height: 250, x: 310, y: 0, toJSON() {} } as DOMRect);
    nowCards[0].querySelector<HTMLElement>(".hod-card-head")!.dispatchEvent(ptEvt("pointerdown", 20, 20));
    window.dispatchEvent(ptEvt("pointermove", 550, 40));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(ids()).toEqual(["ranked-2", "ranked-1", "momentum"]);

    // 5) + Add Scanner, Width cycle, 1R/2R toggle, Remove, Resize edge
    const addBtn = [...host.querySelectorAll<HTMLButtonElement>(".hod-nav button")].find((b) => b.textContent?.includes("Add Scanner"))!;
    addBtn.click();
    expect(ids()).toEqual(["ranked-2", "ranked-1", "momentum", "ranked-3"]);
    expect(loadHodLayout().dashPanels[3].scanner).toBe("most_active");

    const r3 = host.querySelector<HTMLElement>('[data-hod-panel-id="ranked-3"]')!;
    const widthBtn = [...r3.querySelectorAll<HTMLButtonElement>(".hod-card-tools button")].find((b) => b.textContent?.endsWith("/12"))!;
    expect(widthBtn.textContent).toBe("4/12");
    widthBtn.click();
    expect(loadHodLayout().dashPanels.find((p) => p.id === "ranked-3")!.cols).toBe(6);

    const rowBtn = [...host.querySelectorAll<HTMLButtonElement>('[data-hod-panel-id="ranked-3"] .hod-card-tools button')].find((b) => b.textContent === "1R" || b.textContent === "2R")!;
    rowBtn.click();
    expect(loadHodLayout().dashPanels.find((p) => p.id === "ranked-3")!.rows).toBe(2);

    host.querySelector<HTMLButtonElement>('[data-hod-panel-id="ranked-2"] button[aria-label="Remove scanner"]')!.click();
    expect(ids()).toEqual(["ranked-1", "momentum", "ranked-3"]);

    // Lock again -> edit controls removed, custom layout preserved across remount
    lockBtn().click();
    expect(lockBtn().textContent).toBe("Arrange");
    expect(host.querySelector(".hod-grip")).toBeNull();
    view.stop();

    const host2 = document.createElement("div");
    document.body.append(host2);
    const view2 = hodScannerView(host2, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));
    expect([...host2.querySelectorAll<HTMLElement>(".hod-card[data-hod-panel-id]")].map((el) => el.dataset.hodPanelId)).toEqual(["ranked-1", "momentum", "ranked-3"]);

    // Unlock and Reset Layout
    host2.querySelector<HTMLButtonElement>(".hod-lock-btn")!.click();
    const resetBtn = [...host2.querySelectorAll<HTMLButtonElement>(".hod-nav button")].find((b) => b.textContent === "Reset Layout")!;
    resetBtn.click();
    expect([...host2.querySelectorAll<HTMLElement>(".hod-card[data-hod-panel-id]")].map((el) => el.dataset.hodPanelId)).toEqual(["momentum", "ranked-1", "ranked-2"]);
    view2.stop();
  });

  it("supports unlock/reorder/persistence on the 14 Ranked Scanners tab", async () => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(sampleHodApi()), { status: 200 }));

    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));

    const rankedTabBtn = [...host.querySelectorAll<HTMLButtonElement>(".hod-nav button")].find((b) => b.textContent === "14 Ranked Scanners")!;
    rankedTabBtn.click();
    expect([...host.querySelectorAll<HTMLElement>(".hod-ranked-grid .hod-card")].map((e) => e.dataset.hodPanelId)).toEqual([
      "five_pillars",
      "top_gainers",
      "most_active",
    ]);

    host.querySelector<HTMLButtonElement>(".hod-lock-btn")!.click();
    host.querySelector<HTMLButtonElement>('[data-hod-panel-id="top_gainers"] button[aria-label="Move scanner earlier"]')!.click();
    expect([...host.querySelectorAll<HTMLElement>(".hod-ranked-grid .hod-card")].map((e) => e.dataset.hodPanelId)).toEqual([
      "top_gainers",
      "five_pillars",
      "most_active",
    ]);
    expect(loadHodLayout().rankedOrder).toEqual(["top_gainers", "five_pillars", "most_active"]);
    const saved = Object.keys(localStorage).find((k) => localStorage.getItem(k)?.includes('"rankedOrder"'))!;
    localStorage.setItem(saved, localStorage.getItem(saved)!.replaceAll('"five_pillars"', '"ross_five_pillars"'));
    expect(loadHodLayout().rankedOrder).toEqual(["top_gainers", "five_pillars", "most_active"]);

    host.querySelector<HTMLButtonElement>(".hod-lock-btn")!.click();
    view.stop();

    const host2 = document.createElement("div");
    document.body.append(host2);
    const view2 = hodScannerView(host2, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));
    view2.setTab("ranked");
    expect([...host2.querySelectorAll<HTMLElement>(".hod-ranked-grid .hod-card")].map((e) => e.dataset.hodPanelId)).toEqual([
      "top_gainers",
      "five_pillars",
      "most_active",
    ]);
    view2.stop();
  });

  it("collapses and restores scanner cards via Hide button even when locked, and broadcasts symbol on active link color", async () => {
    const posted: any[] = [];
    setBusFactory((name) => ({
      post: (m) => posted.push({ name, m }),
      on: () => () => {},
    }));
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(sampleHodApi()), { status: 200 }));

    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));

    const mom = host.querySelector<HTMLElement>('[data-hod-panel-id="momentum"]')!;
    const hideBtn = mom.querySelector<HTMLButtonElement>(".hod-hide-btn")!;
    expect(hideBtn.textContent).toBe("Hide");
    hideBtn.click();

    const momAfter = host.querySelector<HTMLElement>('[data-hod-panel-id="momentum"]')!;
    expect(momAfter.classList.contains("is-collapsed")).toBe(true);
    expect(loadHodLayout().dashPanels.find((p) => p.id === "momentum")!.cols).toBe(8);
    expect(loadHodLayout().dashPanels.find((p) => p.id === "momentum")!.collapsed).toBe(true);

    // Switch scanner link dot to Link 2 (Blue) and click a row -> broadcasts over jz.link
    host.querySelector<HTMLButtonElement>(".hod-bar-right .link-dot")!.click();
    const blueBtn = [...document.querySelectorAll<HTMLButtonElement>(".wp-link-pop button")].find((b) => b.textContent?.includes("Blue"))!;
    blueBtn.click();
    host.querySelector<HTMLElement>(".hod-row")!.click();
    expect(posted).toEqual([{ name: "jz.link", m: { from: expect.any(String), link: "2", symbol: "ASSX" } }]);
    view.stop();
  });

  it("keeps the scanner drawer chart preview unclipped and prevents header/readout/footer overlap", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;

    expect(css).toMatch(/\.qh-host,\s*\.draw-info\s*\{[^}]*flex-shrink:\s*0/);
    expect(css).toMatch(/\.cv-read\s*\{[^}]*flex-shrink:\s*0/);
    expect(css).toMatch(/\.cv-ind-strip\s*\{[^}]*flex-shrink:\s*0/);
    expect(css).toMatch(/\.cv-foot\s*\{[^}]*flex-shrink:\s*0/);
    expect(css).toMatch(/\.hod-drawer\s*\{[^}]*max-height:\s*calc\(100vh - 24px\)[^}]*overflow-y:\s*auto/);
    expect(css).toMatch(/\.hod-drawer-chart\s*\{[^}]*height:\s*auto/);
    expect(css).toMatch(/\.hod-drawer-chart \.cv-body\s*\{[^}]*height:\s*var\(--hod-chart-h, 300px\)[^}]*overflow:\s*hidden/);
    expect(css).toMatch(/\.hod-drawer-chart \.cv-body > \.chart,\s*\.hod-drawer-chart \.chart\s*\{[^}]*height:\s*100%[^}]*min-height:\s*0/);
    expect(css).toMatch(/\.hod-drawer-chart \.cv-body > \.draw-tools[^}]*display:\s*none/);
    expect(css).toMatch(/\.hod-drawer-facts \.row\s*\{[^}]*display:\s*flex[^}]*flex-wrap:\s*nowrap/);
  });

  it("skips overlapping polls and preserves focused drawer float input", async () => {
    vi.useFakeTimers();
    try {
      let hodCalls = 0;
      let releaseSecond!: () => void;
      vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        if (!url.includes("/api/scanner/hod")) {
          return new Response(JSON.stringify({}), { status: 200 });
        }
        hodCalls += 1;
        if (hodCalls === 2) {
          await new Promise<void>((r) => {
            releaseSecond = r;
          });
        }
        return new Response(
          JSON.stringify({
            ...sampleHodApi(),
            jz_by_symbol: {
              ASSX: { symbol: "ASSX", score: { met: hodCalls, total: 5 } },
            },
          }),
          { status: 200 },
        );
      });

      const host = document.createElement("div");
      document.body.append(host);
      const view = hodScannerView(host, { onOpenClassic: () => {} });
      await vi.advanceTimersByTimeAsync(20);
      expect(hodCalls).toBe(1);

      view.selectSymbol("ASSX");
      const input = host.querySelector<HTMLInputElement>(".hod-drawer-facts input")!;
      input.focus();
      input.value = "4.2";

      await vi.advanceTimersByTimeAsync(5000);
      expect(hodCalls).toBe(2);
      await vi.advanceTimersByTimeAsync(6000);
      expect(hodCalls).toBe(2);

      releaseSecond();
      await vi.advanceTimersByTimeAsync(20);
      expect(host.querySelector<HTMLInputElement>(".hod-drawer-facts input")).toBe(input);
      expect(input.value).toBe("4.2");

      view.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("a halted symbol has a HALT chip beside its ticker, in the momentum list and the ranked tables, and only while halted", async () => {
    vi.useFakeTimers();
    try {
      const at = new Date(Date.now() - 60_000).toISOString();
      let halts: any = { as_of: at, stale: false, rows: ["ASSX", "OMSW"].map((symbol) => ({ symbol, state: "halted", halted_at: at, resume_at: null, code: "LUDP", reason: "volatility pause", market: "NASDAQ" })) };
      vi.stubGlobal("fetch", async (u: string) => new Response(JSON.stringify(String(u) === "/api/halts" ? halts : String(u).includes("/api/scanner/hod") ? sampleHodApi() : {}), { status: 200 }));
      const host = document.createElement("div");
      document.body.append(host);
      const view = hodScannerView(host, { onOpenClassic: () => {} });
      await vi.advanceTimersByTimeAsync(7000);
      const beside = (sym: string) => [...host.querySelectorAll<HTMLElement>("strong.sym")].filter((e) => e.textContent === sym).map((e) => e.parentElement!.querySelector<HTMLElement>(".halt-chip")!);
      expect(beside("ASSX").length).toBeGreaterThan(0);
      expect(beside("OMSW").length).toBeGreaterThan(0);
      for (const c of [...beside("ASSX"), ...beside("OMSW")]) expect([c.className, c.textContent, c.hidden]).toEqual(["halt-chip on", "HALT", false]);
      expect(beside("ASSX")[0].closest('[data-hod-panel-id="momentum"]')).not.toBeNull();
      for (const c of beside("JUNS")) expect([c.textContent, c.hidden]).toEqual(["", true]);
      expect(host.querySelector(".hod-filters .halt-badge")!.textContent).toMatch(/^Halts as of /);
      halts = { as_of: at, stale: true, rows: [] };
      await vi.advanceTimersByTimeAsync(7000);
      expect(beside("ASSX").map((c) => c.textContent).join("")).toBe("");
      expect(host.querySelector(".hod-filters .halt-badge")!.textContent).toContain("Halts not read since");
      view.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("mounts chart source/indicator menus and exposes 10s–1D quick buttons in the drawer", async () => {
    vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/scanner/hod")) {
        return new Response(JSON.stringify({ alerts: [], scanners: {}, scanner_meta: [], jz_by_symbol: {} }), { status: 200 });
      }
      if (url.includes("/api/schwab/chart")) {
        return new Response(JSON.stringify({ signed_in: true, offers: [["5m", "5 D"]], ext: true, safe: true, phase: "closed" }), { status: 200 });
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));

    view.selectSymbol("BNR");
    await new Promise((r) => setTimeout(r, 40));

    const sizes = [...host.querySelectorAll(".hod-drawer-head .seg button")].map((b) => b.textContent);
    expect(sizes).toEqual(["10s", "1m", "5m", "15m", "1h", "1D"]);
    expect(host.querySelector(".hod-drawer-head .seg button.on")?.textContent).toBe("5m");
    expect(host.querySelector(".hod-drawer-chart .cmenu")).not.toBeNull();
    view.stop();
  });
});

describe("the picked stock's chart", () => {
  const base = { chartSide: "right" as const, drawerWidthPx: null, chartHeightPx: null };

  it("starts as half the page and wider than it is tall, and is as big as it was dragged where there is room", () => {
    const b = chartBoxOf(base, 1300, 1000);
    expect(b).toEqual({ side: "right", w: 650, h: 390, lists: 640 });
    expect(chartBoxOf({ ...base, drawerWidthPx: 900, chartHeightPx: 700 }, 1300, 1000)).toMatchObject({ w: 900, h: 700, lists: 390 });
    // Never so wide that the lists are gone, nor taller than the window.
    expect(chartBoxOf({ ...base, drawerWidthPx: 2400, chartHeightPx: 2400 }, 1300, 1000)).toMatchObject({ w: 970, h: 840, lists: 320 });
    // Too little room for both: over or under the lists.
    expect(chartBoxOf(base, 700, 1000)).toMatchObject({ side: "bottom", w: 700, lists: 700 });
    expect(chartBoxOf({ ...base, chartSide: "left" }, 700, 1000).side).toBe("top");
    for (const chartSide of ["top", "bottom"] as const) expect(chartBoxOf({ ...base, chartSide }, 1300, 1000)).toMatchObject({ side: chartSide, w: 1300, lists: 1300 });
  });

  it("the width every chart had before anyone could choose is no choice, one that was dragged is kept", () => {
    const read = (o: object) => {
      localStorage.setItem(HOD_LAYOUT_KEY, JSON.stringify({ ...defaultHodLayout(), ...o }));
      return loadHodLayout();
    };
    expect(read({ drawerWidthPx: 480 }).drawerWidthPx).toBeNull();
    expect(read({ drawerWidthPx: 620 }).drawerWidthPx).toBe(620);
    expect(read({ chartSide: "up", chartHeightPx: 5 })).toMatchObject({ chartSide: "right", chartHeightPx: 160 });
    localStorage.removeItem(HOD_LAYOUT_KEY);
  });

  it("is sized by its bars and moved by its head without unlocking anything, and kept", async () => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(sampleHodApi()), { status: 200 }));
    localStorage.removeItem(HOD_LAYOUT_KEY);
    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));
    const box = host.querySelector<HTMLElement>(".hod-layout")!;
    Object.defineProperty(box, "clientWidth", { value: 1300 });
    box.getBoundingClientRect = () => ({ left: 0, right: 1300, top: 100, bottom: 900, width: 1300, height: 800, x: 0, y: 100, toJSON() {} } as DOMRect);
    expect(box.dataset.chart).toBe("");
    view.selectSymbol("BNR");
    await new Promise((r) => setTimeout(r, 40));
    expect(box.dataset.chart).toBe("right");
    expect(box.style.getPropertyValue("--hod-drawer-w")).toBe("650px");

    const drag = (el: Element, from: [number, number], to: [number, number], end: Event = ptEvt("pointerup", ...to)) => {
      el.dispatchEvent(ptEvt("pointerdown", ...from));
      window.dispatchEvent(ptEvt("pointermove", ...to));
      window.dispatchEvent(end);
    };
    drag(host.querySelector(".hod-split")!, [650, 300], [450, 300]);
    expect(box.style.getPropertyValue("--hod-drawer-w")).toBe("850px");
    drag(host.querySelector(".hod-chart-foot")!, [900, 500], [900, 550]);
    expect(loadHodLayout()).toMatchObject({ locked: true, drawerWidthPx: 850, chartSide: "right" });
    const h = loadHodLayout().chartHeightPx!;
    expect(box.style.getPropertyValue("--hod-chart-h")).toBe(`${h}px`);
    // Escape puts it back.
    drag(host.querySelector(".hod-split")!, [450, 300], [700, 300], new KeyboardEvent("keydown", { key: "Escape" }));
    expect(loadHodLayout().drawerWidthPx).toBe(850);
    expect(box.style.getPropertyValue("--hod-drawer-w")).toBe("850px");

    const head = () => host.querySelector(".hod-drawer-head")!;
    head().dispatchEvent(ptEvt("pointerdown", 900, 110));
    window.dispatchEvent(ptEvt("pointermove", 40, 500));
    expect(box.dataset.drop).toBe("left");
    expect(document.querySelector(".hod-drag-ghost")!.textContent).toBe("BNR chart");
    window.dispatchEvent(ptEvt("pointerup", 40, 500));
    expect(box.dataset.drop).toBeUndefined();
    expect(document.querySelector(".hod-drag-ghost")).toBeNull();
    expect(box.dataset.chart).toBe("left");
    // At the left, dragging right makes it wider.
    drag(host.querySelector(".hod-split")!, [850, 300], [900, 300]);
    expect(loadHodLayout()).toMatchObject({ chartSide: "left", drawerWidthPx: 900 });
    // A press on a button of the head moves nothing, and neither does a mere click.
    drag(head().querySelector("button")!, [20, 110], [1290, 500]);
    drag(head(), [100, 110], [101, 110]);
    expect(loadHodLayout().chartSide).toBe("left");
    drag(head(), [100, 110], [650, 104]);
    expect(box.dataset.chart).toBe("top");

    host.querySelector(".hod-chart-foot")!.dispatchEvent(new Event("dblclick"));
    expect(loadHodLayout().chartHeightPx).toBeNull();
    [...host.querySelectorAll<HTMLButtonElement>(".hod-drawer-head button")].find((b) => b.textContent === "×")!.click();
    expect(box.dataset.chart).toBe("");
    view.stop();
    host.remove();
    localStorage.removeItem(HOD_LAYOUT_KEY);
  });
});

describe("the scanner's two rows", () => {
  const open = async (api: any = sampleHodApi()) => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(api), { status: 200 }));
    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));
    const more = (row: string) => host.querySelector<HTMLButtonElement>(`${row} .more-btn`)!;
    return { host, view, more, pills: () => [...host.querySelectorAll<HTMLButtonElement>(".hod-strat-pill")] };
  };
  const seen = () => new Promise((r) => setTimeout(r, 0));

  it("keeps the single strategies behind a ⋯ that stays open while several are pressed, and says how many are on", async () => {
    const { host, view, more, pills } = await open();
    const btn = more(".hod-filters");
    expect(btn.textContent).toBe("⋯");
    btn.click();
    for (const i of [0, 3, 7]) pills()[i].click();
    await seen();
    expect(btn.getAttribute("aria-expanded")).toBe("true");
    expect(btn.isConnected).toBe(true);
    expect(btn.textContent).toBe("⋯8 of 11 on");
    expect(pills().map((b) => b.getAttribute("aria-pressed")).filter((x) => x === "true")).toHaveLength(8);
    [...host.querySelectorAll<HTMLButtonElement>(".hod-filters button")].find((b) => b.textContent === "Enable All")!.click();
    await seen();
    expect(btn.textContent).toBe("⋯");
    view.stop();
  });

  it("has Arrange in the row, the link and both CSV buttons behind the ⋯, which says what is not as usual", async () => {
    const { view, more } = await open();
    const btn = more(".hod-nav");
    const pop = btn.parentElement!.querySelector<HTMLElement>(".fold-pop")!;
    expect(btn.textContent).toBe("⋯");
    for (const words of ["LINK", "Save CSV", "Replay CSV"]) expect(pop.textContent).toContain(words);
    for (const words of ["Arrange", "Sound", "Dashboard", "Every alert"]) expect(pop.textContent).not.toContain(words);
    const nav = btn.closest(".hod-nav")!;
    const shown = () => [...nav.querySelectorAll<HTMLButtonElement>(".hod-bar-right > button")].filter((b) => !b.hidden).map((b) => b.textContent);
    expect(shown()).toContain("Arrange");
    nav.querySelector<HTMLButtonElement>(".hod-lock-btn")!.click();
    expect(shown()).toEqual(expect.arrayContaining(["+ Add Scanner", "Reset Layout", "Done"]));
    pop.querySelector<HTMLButtonElement>('.link-ctl-wrap [aria-haspopup="menu"]')!.click();
    [...document.querySelectorAll<HTMLButtonElement>(".wp-link-pop button")].find((b) => b.textContent!.includes("Blue"))!.click();
    await seen();
    expect(btn.textContent).toBe("⋯Link 2");
    view.stop();
  });

  it("has the counts and how new the halts are at the right end of the second row, and no fill on a number", async () => {
    const { host, view } = await open();
    expect(host.querySelector(".hod-filters .hod-bar-right")!.textContent).toMatch(/\d+ syms · \d+ alerts/);
    expect(host.querySelector(".hod-filters .hod-bar-right .halt-badge")).not.toBeNull();
    expect(host.querySelector('[class*="heat-"]')).toBeNull();
    expect([...host.querySelectorAll(".hod-table th")].map((e) => e.firstChild!.textContent)).toContain("PILLARS / SETUP");
    view.stop();
  });
});

describe("one row per symbol in the momentum stream", () => {
  const T0 = 1_700_000_000_000;
  const pop = (id: number, symbol: string, atSec: number, price: number, chg: number, over: Record<string, unknown> = {}) => {
    const ev = makeEv({ id, symbol, timestamp_ms: T0 + atSec * 1000, price, change_from_close_pct: chg });
    return { group_id: id, latest: ev, burst_count: 1, burst_span_secs: 0, children: [ev], ...over };
  };
  const mount = async (first: any[]) => {
    const api = { ...sampleHodApi(), alerts: first };
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(api), { status: 200 }));
    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await vi.advanceTimersByTimeAsync(50);
    const stream = () => host.querySelector<HTMLElement>('[data-hod-panel-id="momentum"]')!;
    return {
      view,
      stream,
      host,
      poll: async (alerts: any[]) => {
        api.alerts = alerts;
        await vi.advanceTimersByTimeAsync(5100);
      },
      syms: () => [...stream().querySelectorAll(".hod-row .sym")].map((e) => e.textContent),
      count: () => stream().querySelector<HTMLButtonElement>(".hod-row .hod-burst-btn")!,
      lines: () => [...stream().querySelectorAll<HTMLElement>(".hod-pop-row")].map((e) => [...e.children].map((c) => c.textContent)),
      button: (text: string) => [...host.querySelectorAll<HTMLButtonElement>(".hod-nav button")].find((b) => b.textContent === text)!,
    };
  };
  const htcr = () => [
    pop(9, "HTCR", 300, 3.1, 150.1, { burst_count: 8, burst_span_secs: 11 }),
    pop(5, "JUNS", 200, 3.19, 12.3),
    pop(4, "HTCR", 100, 2.89, 133.2),
    pop(1, "HTCR", 0, 2.95, 138.0),
  ];

  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("starts with each symbol once, even where the old stream choice was saved, and counts the times it came up", async () => {
    localStorage.setItem("sc.hod.mode", "consolidated");
    const s = await mount(htcr());
    expect(s.syms()).toEqual(["HTCR", "JUNS"]);
    expect(s.count().textContent).toContain("×3");
    expect(s.stream().querySelectorAll(".hod-row .hod-burst-btn")).toHaveLength(1);
    expect(s.stream().querySelector(".hod-card-head")!.textContent).toContain("2 symbols · 4 alerts");
    s.view.stop();
  });

  it("lists every time under the symbol, newest first, with the move since the time before", async () => {
    const s = await mount(htcr());
    expect(s.lines()).toEqual([]);
    s.count().click();
    const lines = s.lines();
    expect(lines).toHaveLength(3);
    expect(lines.map((l) => l[2])).toEqual(["3.10", "2.89", "2.95"]);
    expect(lines.map((l) => l[8]!.replace(/ since .*/, ""))).toEqual(["+0.21", "−0.06", ""]);
    // "since" names the line below, the one it is compared with.
    expect(lines.slice(0, 2).map((l) => l[8]!.split(" since ")[1])).toEqual(lines.slice(1).map((l) => l[0]!.replace("↳ ", "")));
    expect(lines.map((l) => l[3])).toEqual(["+150.1%", "+133.2%", "+138.0%"]);
    expect(lines.map((l) => l[1])).toEqual(["8 in 11s", "", ""]);
    s.count().click();
    expect(s.lines()).toEqual([]);
    s.view.stop();
  });

  it("stays open under its own row when the symbol comes up again and when the sort changes", async () => {
    const s = await mount(htcr());
    s.count().click();
    await s.poll([pop(12, "HTCR", 400, 3.3, 166.0), pop(11, "AIIO", 390, 9.66, 200.5), ...htcr()]);
    expect(s.syms()).toEqual(["HTCR", "AIIO", "JUNS"]);
    expect(s.count().textContent).toContain("×4");
    expect(s.lines()).toHaveLength(4);
    [...s.stream().querySelectorAll<HTMLElement>("th")].find((e) => e.textContent!.startsWith("CHG%"))!.click();
    expect(s.syms()).toEqual(["AIIO", "HTCR", "JUNS"]);
    const trs = [...s.stream().querySelectorAll<HTMLElement>("tbody tr")];
    expect(trs.map((e) => e.classList.contains("hod-pop-row"))).toEqual([false, false, true, true, true, true, false]);
    s.view.stop();
  });

  it("keeps an open burst open when the symbol comes up a second time, and shows the newest burst on the row", async () => {
    const hit = (id: number, price: number) => makeEv({ id, symbol: "HTCR", timestamp_ms: T0 + id * 1000, price });
    const first = pop(3, "HTCR", 3, 3.0, 10, { burst_count: 3, burst_span_secs: 2, children: [hit(3, 3.0), hit(2, 2.97), hit(1, 2.93)] });
    const s = await mount([first]);
    s.count().click();
    expect(s.stream().querySelectorAll(".hod-child-row")).toHaveLength(2);
    await s.poll([pop(60, "HTCR", 60, 3.3, 20, { burst_count: 20, burst_span_secs: 40 }), first]);
    expect(s.count().textContent).toBe("×2 ▴");
    expect(s.lines().map((l) => l[1])).toEqual(["20 in 40s", "3 in 2s"]);
    expect(s.stream().querySelector(".hod-row td")!.textContent).toContain("20 in 40s");
    s.view.stop();
  });

  it("opens a long list ten at a time, with the rest one click away", async () => {
    const s = await mount(Array.from({ length: 17 }, (_, i) => pop(100 - i, "HTCR", 1000 - i * 60, 3 - i / 100, 50)));
    expect(s.count().textContent).toContain("×17");
    s.count().click();
    expect(s.lines()).toHaveLength(10);
    expect([s.lines()[9][2], s.lines()[9][8]!.split(" since ")[0]]).toEqual(["2.91", "+0.01"]);
    const all = s.stream().querySelector<HTMLButtonElement>(".hod-pops-all")!;
    expect(all.textContent).toBe("Show all 17");
    all.click();
    expect(s.lines()).toHaveLength(17);
    expect(s.stream().querySelector(".hod-pops-all")).toBeNull();
    s.count().click();
    s.count().click();
    expect(s.lines()).toHaveLength(10);
    s.view.stop();
  });

  it("works the move out from the prices as shown", async () => {
    const s = await mount([pop(4, "X", 40, 1.02, 1), pop(3, "X", 30, 0.98, 1), pop(2, "X", 20, 3.1051, 1), pop(1, "X", 10, 3.1049, 1), pop(0, "X", 0, 3.1, 1)]);
    s.count().click();
    expect(s.lines().map((l) => l[2])).toEqual(["1.02", "0.9800", "3.11", "3.10", "3.10"]);
    expect(s.lines().map((l) => l[8]!.split(" since ")[0])).toEqual(["+0.0400", "−2.1300", "+0.01", "0.00", ""]);
    s.view.stop();
  });

  it("keeps the keyboard on the count while the list redraws, and says when filters hide some", async () => {
    const s = await mount(htcr());
    s.count().focus();
    s.count().click();
    expect(document.activeElement).toBe(s.count());
    await s.poll(htcr());
    expect(document.activeElement).toBe(s.count());
    expect(s.count().getAttribute("aria-label")).toBe("HTCR came up 3 times");
    expect(s.count().title).not.toContain("filters");
    [...s.host.querySelectorAll<HTMLButtonElement>(".hod-strat-pill")].at(-1)!.click();
    expect(s.count().title).toContain("counting only what your filters show");
    s.view.stop();
  });

  it("shows only the newest alert's strategies on the row", () => {
    const rows = htcr();
    rows[3].latest.matched_strategies = ["squeeze52_wk_breakout"];
    const one = applyHodViewMode(rows as any, "unique");
    expect(one[0].latest.matched_strategies).toEqual(["low_float_high_rel_vol"]);
    expect(rows.map((r) => r.group_id)).toEqual([9, 5, 4, 1]);
  });

  it("goes back to a row for every alert, and remembers it", async () => {
    const s = await mount(htcr());
    s.button("Every alert").click();
    expect(s.syms()).toEqual(["HTCR", "JUNS", "HTCR", "HTCR"]);
    expect(s.count().textContent).toBe("8 in 11s ▾");
    expect(s.stream().querySelector(".hod-card-head")!.textContent).toContain("4 rows");
    s.view.stop();
    s.host.remove();
    const again = await mount(htcr());
    expect(again.syms()).toHaveLength(4);
    again.view.stop();
  });

});

describe("ranked scanner columns and new scanner views", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it("shows 2W% on Continuation, RANGE% on 5 Pillars, and full ranked columns", async () => {
    const customSnap = {
      ...sampleHodApi(),
      ranked_meta: [
        { kind: "five_pillars", name: "5 Pillars (Strict)", primary_metric: "Relative Volume (Daily)" },
        { kind: "continuation", name: "Continuation (2-Week)", primary_metric: "Moving - 2 Week (%)" },
        { kind: "outside_pillars", name: "Outside the Pillars", primary_metric: "Change From Close (%)" },
        { kind: "penny_top_gainers", name: "Penny / Micro-Cap", primary_metric: "Change From Close (%)" },
      ],
      scanners: {
        five_pillars: [
          { symbol: "BODI", price: 2.8, change_from_close_pct: 42.5, relative_volume_daily: 86.9, relative_volume_5m_pct: 7500, volume: 2_030_000, float_shares: 3_110_000, dollar_volume: 5_280_000, gap_pct: 6.9, pos_in_range_pct: 84, news_freshness: "same_day" },
        ],
        continuation: [
          { symbol: "CSAI", price: 2.73, change_from_close_pct: 29.0, moving_2w_pct: 555.6, relative_volume_daily: 0.3, relative_volume_5m_pct: 14, volume: 2_850_000, float_shares: 2_090_000, dollar_volume: 7_150_000, gap_pct: 0.0, news_freshness: "none" },
        ],
        outside_pillars: [
          { symbol: "BDAI", price: 2.53, change_from_close_pct: 91.7, relative_volume_daily: 6179, relative_volume_5m_pct: 65090, volume: 41_750_000, float_shares: 12_980_000, dollar_volume: 102_460_000, gap_pct: 1.7, news_freshness: "none" },
        ],
        penny_top_gainers: [
          { symbol: "SXTC", price: 0.81, change_from_close_pct: 97.1, relative_volume_daily: 108.4, relative_volume_5m_pct: 11601, volume: 96_790_000, float_shares: 410_000, dollar_volume: 69_830_000, gap_pct: 4.1, news_freshness: "same_day" },
        ],
      },
    };
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(customSnap), { status: 200 }));
    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));
    view.setTab("ranked");
    await new Promise((r) => setTimeout(r, 20));

    const fiveHeads = [...host.querySelectorAll('[data-hod-panel-id="five_pillars"] th')].map((e) => e.textContent);
    expect(fiveHeads).toContain("RANGE%");
    expect(fiveHeads).toContain("FLOAT");
    expect(fiveHeads).toContain("$VOL");
    expect(fiveHeads).toContain("5m RVOL");
    expect(host.querySelector('[data-hod-panel-id="five_pillars"]')?.textContent).toContain("84%");

    const contHeads = [...host.querySelectorAll('[data-hod-panel-id="continuation"] th')].map((e) => e.textContent);
    expect(contHeads).toContain("2W%");
    expect(host.querySelector('[data-hod-panel-id="continuation"]')?.textContent).toContain("+555.6%");

    expect(host.querySelector('[data-hod-panel-id="outside_pillars"]')?.textContent).toContain("BDAI");
    expect(host.querySelector('[data-hod-panel-id="penny_top_gainers"]')?.textContent).toContain("SXTC");
    view.stop();
    host.remove();
  });
});

describe("Reversal scanner view and Short Interest column", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it("renders the Reversal tab with RSI 2m, consecutive 1m/5m candles, Short Int, and burst children", async () => {
    const revSnap = {
      ...sampleHodApi(),
      reversals: [
        {
          group_id: 101,
          burst_count: 2,
          burst_span_secs: 4,
          latest: {
            id: 102,
            timestamp_ms: 1700000004000,
            symbol: "XRX",
            event: "new_high",
            event_label: "New High",
            price: 6.45,
            rsi_2m: 88.4,
            consec_1m: 7,
            consec_5m: 6,
            volume: 1_250_000,
            float_shares: 12_000_000,
            short_interest: 2_400_000,
            relative_volume_daily: 3.4,
            relative_volume_5m_pct: 420,
            change_from_close_pct: 14.5,
            strategy: "consecutive_candles5m",
            strategy_name: "Consecutive Candles (5min)",
            row_color: "#4B8FCD",
            news: null,
            news_freshness: "none",
          },
          children: [
            {
              id: 102,
              timestamp_ms: 1700000004000,
              symbol: "XRX",
              event: "new_high",
              event_label: "New High",
              price: 6.45,
              rsi_2m: 88.4,
              consec_1m: 7,
              consec_5m: 6,
              volume: 1_250_000,
              float_shares: 12_000_000,
              short_interest: 2_400_000,
              relative_volume_daily: 3.4,
              relative_volume_5m_pct: 420,
              change_from_close_pct: 14.5,
              strategy: "consecutive_candles5m",
              strategy_name: "Consecutive Candles (5min)",
              row_color: "#4B8FCD",
              news: null,
              news_freshness: "none",
            },
            {
              id: 101,
              timestamp_ms: 1700000000000,
              symbol: "XRX",
              event: "new_high",
              event_label: "New High",
              price: 6.38,
              rsi_2m: 85.1,
              consec_1m: 6,
              consec_5m: 6,
              volume: 1_200_000,
              float_shares: 12_000_000,
              short_interest: 2_400_000,
              relative_volume_daily: 3.3,
              relative_volume_5m_pct: 390,
              change_from_close_pct: 13.2,
              strategy: "consecutive_candles5m",
              strategy_name: "Consecutive Candles (5min)",
              row_color: "#4B8FCD",
              news: null,
              news_freshness: "none",
            },
          ],
        },
        {
          group_id: 201,
          burst_count: 1,
          burst_span_secs: 0,
          latest: {
            id: 201,
            timestamp_ms: 1700000001000,
            symbol: "BLSH",
            event: "new_low",
            event_label: "New Low",
            price: 9.8,
            rsi_2m: 17.5,
            consec_1m: -5,
            consec_5m: -4,
            volume: 680_000,
            float_shares: null,
            short_interest: 540_000,
            relative_volume_daily: 1.6,
            relative_volume_5m_pct: 180,
            change_from_close_pct: -6.2,
            strategy: "bottom_reversal",
            strategy_name: "Bottom Reversal",
            row_color: "#FFE4E0",
            news: null,
            news_freshness: "none",
          },
          children: [],
        },
      ],
    };
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify(revSnap), { status: 200 }));
    const host = document.createElement("div");
    document.body.append(host);
    const view = hodScannerView(host, { onOpenClassic: () => {} });
    await new Promise((r) => setTimeout(r, 20));
    view.setTab("reversal");
    await new Promise((r) => setTimeout(r, 20));

    const panel = host.querySelector('[data-hod-panel-id="reversal-solo"]');
    expect(panel).not.toBeNull();
    const heads = [...panel!.querySelectorAll("th")].map((e) => e.textContent);
    expect(heads).toEqual(["TIME", "EVENT", "SYM", "PRICE", "RSI 2m", "1m", "5m", "VOL", "RVOL", "5m RVOL", "SHORT INT", "STRATEGY"]);
    expect(panel!.textContent).toContain("New High");
    expect(panel!.textContent).toContain("New Low");
    expect(panel!.textContent).toContain("88.4");
    expect(panel!.textContent).toContain("2.40M");
    expect(panel!.textContent).toContain("Consecutive Candles (5min)");
    expect(panel!.textContent).toContain("Bottom Reversal");

    const burstBtn = panel!.querySelector<HTMLButtonElement>(".hod-burst-btn");
    expect(burstBtn).not.toBeNull();
    burstBtn!.click();
    await new Promise((r) => setTimeout(r, 10));
    expect(host.querySelectorAll('[data-hod-panel-id="reversal-solo"] .hod-child-row').length).toBe(1);

    view.stop();
    host.remove();
  });
});
