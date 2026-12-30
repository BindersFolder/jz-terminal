import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const apiMock = vi.hoisted(() => ({
  get: vi.fn(),
  post: vi.fn(),
}));

vi.mock("../src/api", () => ({
  get: apiMock.get,
  post: apiMock.post,
  errorOf: (r: any) => (r?.status === 200 ? null : (r?.data?.error ?? "error")),
}));

import { EXAMPLE_STRATEGIES, computeSeasonals, createQtDock, tradesCsv } from "../src/qtdock";

describe("qtdock Strategy Tester, Seasonals, and Quasi Stops Dock", () => {
  beforeEach(() => {
    localStorage.clear();
    document.body.innerHTML = "";
    vi.clearAllMocks();
  });

  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("computes multi-year Seasonals from prior year's close, complete-year avg, and monthly returns", () => {
    const bars = [
      { time: "2024-01-02", open: 100, high: 102, low: 99, close: 105 },
      { time: "2024-12-30", open: 118, high: 121, low: 117, close: 120 }, // +20% 2024
      { time: "2025-01-03", open: 121, high: 127, low: 120, close: 126 }, // +5% over 2024 close 120
      { time: "2025-02-14", open: 126, high: 133, low: 125, close: 132 }, // +10% YTD over 120
      { time: "2025-12-29", open: 148, high: 151, low: 147, close: 150 }, // +25% YTD complete year
    ];
    const s = computeSeasonals(bars);
    expect(s.years).toHaveLength(2);
    expect(s.years[0].total).toBeCloseTo(20, 4);
    expect(s.years[1].total).toBeCloseTo(25, 4);
    expect(s.years[1].complete).toBe(true);
    expect(s.completeYears).toBe(1);
    expect(s.average.length).toBe(366);
    expect(s.monthly[0].months[0]).toBeCloseTo(5, 4); // Jan 2024 (+5%)
    expect(s.monthly[1].months[0]).toBeCloseTo(5, 4); // Jan 2025 (+5%)
    expect(s.monthAvg[0]?.avg).toBeCloseTo(5, 4); // (+5% Jan 2024 + 5% Jan 2025) / 2
    expect(s.monthAvg[0]?.upPct).toBe(100);
  });

  it("exports CSV cleanly and exposes all 5 JZ Charts preset strategies", () => {
    expect(Object.keys(EXAMPLE_STRATEGIES)).toEqual([
      "EMA cross (9/21)",
      "RSI mean reversion (30/55)",
      "Supertrend follow",
      "MACD + 200 EMA trend filter",
      "Bollinger breakout",
    ]);
    const csv = tradesCsv([
      {
        side: "long",
        entryTime: 1700000000,
        exitTime: 1700003600,
        entryPrice: 100,
        exitPrice: 105,
        qty: 10,
        pnl: 50,
        pnlPct: 5,
        bars: 4,
        entryReason: "fast > slow",
        exitReason: "TP",
      },
    ]);
    expect(csv).toContain("side,entry_time,exit_time");
    expect(csv).toContain("long,2023-11-14T22:13:20.000Z,2023-11-14T23:13:20.000Z,100,105,10,50.00,5.00,4,fast > slow,TP");
  });

  it("opens dock, runs POST /api/qt/backtest, fetches Seasonals, and mounts Stops tab", async () => {
    apiMock.post.mockResolvedValue({
      status: 200,
      data: {
        stats: {
          netProfitPct: 14.2,
          buyHoldPct: 8.5,
          maxDrawdownPct: 4.1,
          totalTrades: 3,
          winRatePct: 66.7,
          profitFactor: 2.1,
          sharpe: 1.45,
          sortino: 2.05,
          avgTradePct: 4.5,
          exposurePct: 42,
          feesAndSlippage: "0.1% fee",
        },
        equity: [
          { time: 1700000000, value: 10000 },
          { time: 1700003600, value: 11420 },
        ],
        trades: [
          {
            side: "long",
            entryTime: 1700000000,
            exitTime: 1700003600,
            entryPrice: 100,
            exitPrice: 114.2,
            qty: 100,
            pnl: 1420,
            pnlPct: 14.2,
            bars: 10,
            exitReason: "exitLong",
          },
        ],
        quantChecks: { passed: true, gates: [{ label: "Min trades", value: "3", pass: true }] },
      },
    });
    apiMock.get.mockResolvedValue({
      status: 200,
      data: {
        bars: [
          { time: "2024-01-03", open: 100, high: 104, low: 99, close: 102 },
          { time: "2024-12-30", open: 110, high: 112, low: 109, close: 111 },
        ],
      },
    });

    const ctx = {
      symbol: "NVDA",
      source: "alpaca",
      range: "1Y",
      size: "1D",
      ext: true,
      span: "1Y",
      bars: [
        { time: 1700000000, open: 100, high: 105, low: 99, close: 104, volume: 1000 },
        { time: 1700003600, open: 104, high: 115, low: 103, close: 114.2, volume: 1500 },
      ],
    };

    const dock = createQtDock(() => ctx);
    document.body.append(dock.dockBtn, dock.dockEl);
    expect(dock.dockEl.hidden).toBe(true);

    dock.dockBtn.click();
    expect(dock.dockEl.hidden).toBe(false);

    const runBtn = [...dock.dockEl.querySelectorAll("button")].find((b) => b.textContent === "Run on Chart")!;
    runBtn.click();
    await new Promise((r) => setTimeout(r, 20));

    expect(apiMock.post).toHaveBeenCalledWith(
      "/api/qt/backtest",
      expect.objectContaining({ with_equity: true, with_quant: true }),
    );
    expect(dock.dockEl.textContent).toContain("+14.2%");
    expect(dock.dockEl.textContent).toContain("Quant Checks: PASSED");
    expect(dock.dockEl.querySelector("svg.qt-svg")).not.toBeNull();

    const seasTab = [...dock.dockEl.querySelectorAll("button")].find((b) => b.textContent === "SEASONALS")!;
    seasTab.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(apiMock.get).toHaveBeenCalledWith(expect.stringContaining("/api/market/bars?symbol=NVDA&size=1d&span=10Y"));
    expect(dock.dockEl.textContent).toContain("calendar years");

    const stopsTab = [...dock.dockEl.querySelectorAll("button")].find((b) => b.textContent === "STOPS (24H)")!;
    stopsTab.click();
    expect(dock.dockEl.textContent).toContain("Arm All-Session Rule");

    dock.dispose();
  });
});
