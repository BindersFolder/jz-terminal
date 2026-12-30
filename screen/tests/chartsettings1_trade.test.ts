// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { chartView } from "../src/chart";
import { resetChartSettingsStateForTests } from "../src/chartsettings";
import { TRADE_TAB_NOTICE, openChartSettingsDialog } from "../src/chartsettings_ui";
import { chartPanel } from "../src/pages/workspace";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

const BARS = [
  { time: "2026-06-01", open: 31.0, high: 32.2, low: 30.5, close: 31.8, volume: 80_000 },
  { time: "2026-06-02", open: 31.8, high: 33.6, low: 31.4, close: 32.63, volume: 95_000 },
];

const DESK = {
  mode: "paper",
  books: [
    {
      strategy: "me",
      mode: "paper",
      positions: [
        {
          symbol: "GLDM",
          shares: 10,
          avg_price: 31.2,
          last_close: 32.5,
          src: "table positions, row strategy=me mode=paper symbol=GLDM",
        },
      ],
      working: [
        { id: 41, order_ref: "me-41", side: "SELL", symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4, status: "working", src: "table orders, row id=41" },
        { id: 42, order_ref: "me-42", side: "BUY", symbol: "GLDM", shares: 5, order_type: "LMT", limit_price: 30.8, status: "working", src: "table orders, row id=42" },
        { id: 43, order_ref: "me-43", side: "BUY", symbol: "SPY", shares: 1, order_type: "LMT", limit_price: 500, status: "working", src: "table orders, row id=43" },
      ],
    },
  ],
};

const OPT_BOOK = {
  mode: "paper",
  positions: [
    { con_id: 701, underlying: "GLDM", words: "GLDM 18 Dec 26 33 CALL", contracts: 2, avg_premium: 1.15, cost: 230, value: 250 },
    { con_id: 702, underlying: "SPY", words: "SPY 18 Dec 26 600 PUT", contracts: 1, avg_premium: 4.2, cost: 420, value: 400 },
  ],
  orders: [],
  halts: [],
};

async function settle() {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
}

describe("Chart Settings 1 — Tab 3: Trade (strictly display only)", () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    resetChartSettingsStateForTests();
    document.body.innerHTML = "";
  });

  it("renders passive cost-basis, open-order and option-strike lines on left or right with zero cancel/drag/click handlers and zero order calls", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any, init?: RequestInit) => {
        const u = typeof input === "string" ? input : input.url;
        const m = init?.method ?? "GET";
        calls.push(`${m} ${u}`);
        if (u.startsWith("/api/market/bars")) {
          return new Response(JSON.stringify({ bars: BARS, src: "IBKR", read_at_utc: "2026-06-02T20:00:00Z" }), { status: 200 });
        }
        if (u === "/api/options/book") {
          return new Response(JSON.stringify(OPT_BOOK), { status: 200 });
        }
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const host = document.createElement("div");
    document.body.append(host);
    const v = chartView({
      state: {
        settings: {
          trade: {
            costBasisLine: true,
            openOrderLines: true,
            optionPositions: false,
            labelPlacement: "left",
          },
        },
      },
    });
    host.append(v.menus, v.el);
    v.setPassiveDesk?.(DESK);
    await v.show("GLDM");
    await settle();

    expect(calls.some((c) => c.includes("/api/workspace"))).toBe(false);
    expect(calls.some((c) => c.includes("/api/options/book"))).toBe(false);
    expect(calls.some((c) => c.includes("/api/ticket"))).toBe(false);

    const passiveLayer = host.querySelector(".cv-passive-marks") as HTMLElement;
    expect(passiveLayer.hidden).toBe(false);
    expect(passiveLayer.classList.contains("right")).toBe(false);
    expect(passiveLayer.style.right).toBe("60px");

    const labels = [...passiveLayer.querySelectorAll(".cv-pmark-lbl")].map((x) => x.textContent);
    expect(labels).toEqual([
      "AVG 31.20 · 10 sh · ▲ +4.58%",
      "▼ SELL 10 LMT @ 33.40",
      "▲ BUY 5 LMT @ 30.80",
    ]);

    expect(passiveLayer.querySelectorAll("button, .cv-mark-x, .drag").length).toBe(0);

    v.setOverrides({
      trade: {
        costBasisLine: true,
        openOrderLines: true,
        optionPositions: true,
        labelPlacement: "right",
      },
    });
    await settle();

    expect(calls.filter((c) => c === "GET /api/options/book").length).toBe(1);
    expect(passiveLayer.classList.contains("right")).toBe(true);
    const labelsWithOpt = [...passiveLayer.querySelectorAll(".cv-pmark-lbl")].map((x) => x.textContent);
    expect(labelsWithOpt).toContain("OPT 33C ×2 · 18 Dec 26");
    expect(labelsWithOpt.some((l) => l?.includes("SPY"))).toBe(false);
    expect(passiveLayer.querySelectorAll("button, .cv-mark-x, .drag").length).toBe(0);
    expect(calls.some((c) => c.startsWith("POST ") || c.includes("/api/ticket"))).toBe(false);

    const dlg = openChartSettingsDialog({
      symbol: () => "GLDM",
      sizeLabel: () => "1D",
      priceAdjustmentSupported: () => true,
      effective: () => v.effectiveSettings(),
      hasOverrides: () => true,
      applyToThisChart: () => {},
      resetThisChart: () => {},
    });
    const tradeTab = [...dlg.el.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find((b) => b.textContent === "Trade")!;
    tradeTab.click();
    expect(dlg.el.querySelector(".cs-trade-notice")?.textContent).toBe(TRADE_TAB_NOTICE);
    dlg.close();
    v.dispose();
  });

  it("yields automatically while orderbox.ts is open so interactive drag + × cancel marks work untouched, and reappears on close", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: any) => {
        const u = typeof input === "string" ? input : input.url;
        if (u === "/api/chart-settings") return new Response(JSON.stringify({ settings: null, version: 1 }), { status: 200 });
        if (u === "/api/schwab/chart") return new Response(JSON.stringify({ signed_in: false, offers: [], ext: false, offers_src: "", safe: true, phase: "closed" }), { status: 200 });
        if (u === "/api/live") return new Response(JSON.stringify({ modes: { me: { mode: "paper" } } }), { status: 200 });
        if (u === "/api/workspace") return new Response(JSON.stringify(DESK), { status: 200 });
        if (u === "/api/options/book") return new Response(JSON.stringify(OPT_BOOK), { status: 200 });
        if (u.startsWith("/api/market/bars")) return new Response(JSON.stringify({ bars: BARS, src: "IBKR", read_at_utc: "2026-06-02T20:00:00Z" }), { status: 200 });
        return new Response(JSON.stringify({ drawings: [] }), { status: 200 });
      }),
    );

    const panel = await chartPanel({
      symbol: "GLDM",
      state: {
        settings: {
          trade: { costBasisLine: true, openOrderLines: true, optionPositions: false, labelPlacement: "left" },
        },
      },
      kindOf: () => "fund",
      onNews: () => {},
      onState: () => {},
    });
    document.body.append(panel.el);
    panel.setDesk(DESK);
    await panel.show("GLDM");
    await settle();

    const passiveLayer = panel.el.querySelector(".cv-passive-marks") as HTMLElement;
    const interactiveLayer = panel.el.querySelector(".cv-marks") as HTMLElement;

    expect(panel.boxOpen()).toBe(false);
    expect(passiveLayer.hidden).toBe(false);
    expect(passiveLayer.querySelectorAll(".cv-pmark").length).toBe(3);
    expect(interactiveLayer.querySelectorAll(".cv-mark").length).toBe(0);

    (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    expect(panel.boxOpen()).toBe(true);
    expect(passiveLayer.hidden).toBe(true);
    expect(passiveLayer.querySelectorAll(".cv-pmark").length).toBe(0);
    expect(interactiveLayer.querySelectorAll(".cv-mark").length).toBeGreaterThan(0);
    expect(interactiveLayer.querySelectorAll(".cv-mark-x:not([hidden])").length).toBeGreaterThan(0);
    expect(interactiveLayer.querySelectorAll(".cv-mark-tag.drag").length).toBeGreaterThan(0);

    const closeBoxBtn = panel.el.querySelector('aside.obox button[aria-label="Close the order box"]') as HTMLButtonElement;
    closeBoxBtn.click();
    await settle();
    expect(panel.boxOpen()).toBe(false);
    expect(interactiveLayer.querySelectorAll(".cv-mark").length).toBe(0);
    expect(passiveLayer.hidden).toBe(false);
    expect(passiveLayer.querySelectorAll(".cv-pmark").length).toBe(3);

    panel.stop();
  });
});
