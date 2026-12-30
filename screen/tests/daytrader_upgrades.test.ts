import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  applyQuasiMarkDrag,
  buildQuasiMarks,
  cancelQuasiMark,
  computeQuickSellQty,
  QUICK_SELL_EVENT,
} from "../src/chartOrders";
import { DEFAULT_CONFIG, runHotkeyAction } from "../src/hotkeys";
import { upsertQuasiRule, loadQuasiRules, saveQuasiRules } from "../src/quasistops";
import { orderEntryPanel } from "../src/panels/orderentry";
import { orderNotice, orderNotices } from "../src/orderreq";

vi.mock("../src/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../src/api")>();
  return {
    ...actual,
    get: vi.fn(async () => ({ status: 200, data: { symbol: "METC", name: "Ramaco", quote: { last: 6.2, close: 6.0, high: 6.5, low: 5.9, open: 6.05, bid: 6.19, ask: 6.21, volume: 1_200_000 } } })),
    post: vi.fn(async () => ({ status: 200, data: { ok: true } })),
    getWithin: vi.fn(async () => ({ status: 200, data: { on: true, keys: true, working: 0 } })),
    errorOf: (r: any) => (r?.status >= 400 ? String(r?.data?.error ?? "err") : null),
    READ_MS: 5000,
  };
});

beforeEach(() => {
  localStorage.clear();
  saveQuasiRules([]);
  document.body.replaceChildren();
});

describe("Quick Sell 50% / 100% math", () => {
  it("handles even, odd, single share, and fractional crypto quantities", () => {
    expect(computeQuickSellQty(100, 0.5, false)).toBe(50);
    expect(computeQuickSellQty(5, 0.5, false)).toBe(2);
    expect(computeQuickSellQty(1, 0.5, false)).toBe(1);
    expect(computeQuickSellQty(100, 1, false)).toBe(100);
    expect(computeQuickSellQty(0.42064, 0.5, true)).toBe(0.21032);
    expect(computeQuickSellQty(0.42064, 1, true)).toBe(0.42064);
    expect(computeQuickSellQty(0, 0.5, false)).toBe(0);
  });
});

describe("Quasi chart mark pills and drag adjustments", () => {
  it("builds draggable SL/TP/Trailing pills, updates trailing offset on drag, and removes legs on cancel", () => {
    upsertQuasiRule({
      id: "r1",
      symbol: "METC",
      side: "LONG",
      qty: 100,
      entryPrice: 10,
      stopMode: "trail_pct",
      stopValue: 10,
      targetMode: "price",
      targetValue: 12,
      sessions: { regular: true, pre: true, post: true, overnight: true },
      limitOffsetType: "cents",
      limitOffsetValue: 5,
      triggerSource: "last",
      state: "armed",
      trailHigh: 10,
      createdAt: 1,
      updatedAt: 1,
    });

    const marks = buildQuasiMarks("METC");
    expect(marks.map((m) => [m.key, m.kind, m.badge, m.drag, m.cancel])).toEqual([
      ["qs-trail-r1", "trail-stop", "TRAIL", true, true],
      ["qs-tp-r1", "take-profit", "TP", true, true],
    ]);

    const dragged = applyQuasiMarkDrag("qs-trail-r1", 9.5, 10);
    expect(dragged?.stopMode).toBe("trail_pct");
    expect(dragged?.stopValue).toBeCloseTo(5, 1);

    const draggedTp = applyQuasiMarkDrag("qs-tp-r1", 12.75, 10);
    expect(draggedTp?.targetMode).toBe("price");
    expect(draggedTp?.targetValue).toBe(12.75);

    expect(cancelQuasiMark("qs-tp-r1")).toBe(true);
    expect(loadQuasiRules()[0].targetMode).toBe("none");

    expect(cancelQuasiMark("qs-trail-r1")).toBe(true);
    expect(loadQuasiRules()).toEqual([]);
  });
});

describe("Hotkeys Sell 50% and Sell 100%", () => {
  it("dispatches station:quick-sell with fraction 0.5 and 1", () => {
    const seen: number[] = [];
    const listener = (ev: Event) => {
      seen.push((ev as CustomEvent<{ fraction: number }>).detail.fraction);
    };
    window.addEventListener(QUICK_SELL_EVENT, listener);
    try {
      expect(DEFAULT_CONFIG.bindings["trade.sell50"]).toBe("Alt+Shift+5");
      expect(DEFAULT_CONFIG.bindings["trade.sell100"]).toBe("Alt+Shift+0");
      expect(runHotkeyAction("trade.sell50", DEFAULT_CONFIG.steps)).toBe(true);
      expect(runHotkeyAction("trade.sell100", DEFAULT_CONFIG.steps)).toBe(true);
      expect(seen).toEqual([0.5, 1]);
    } finally {
      window.removeEventListener(QUICK_SELL_EVENT, listener);
    }
  });
});

describe("Order Entry panel", () => {
  it("renders strategy rows, switches to Trailing Stop, and supports Quotes/Positions tabs", () => {
    const oe = orderEntryPanel({ symbol: "METC" });
    document.body.append(oe.el);
    expect(oe.el.textContent).toContain("Order Entry");
    expect(oe.el.textContent).toContain("Stop-Loss");
    expect(oe.el.textContent).toContain("Take-Profit");
    expect(oe.el.textContent).toContain("Sell 50%");
    expect(oe.el.textContent).toContain("Sell 100%");

    const strat = oe.el.querySelector('select[aria-label="Order Strategy"]') as HTMLSelectElement;
    strat.value = "trailing_stop";
    strat.dispatchEvent(new Event("change", { bubbles: true }));
    expect((oe.el.querySelector('select[aria-label="Stop-Loss Mode"]') as HTMLSelectElement).value).toBe("trail_pct");
    expect((oe.el.querySelector('input[aria-label="Enable Take-Profit"]') as HTMLInputElement).checked).toBe(false);

    const quotesTab = [...oe.el.querySelectorAll("button")].find((b) => b.textContent === "Quotes")!;
    quotesTab.click();
    expect(oe.el.querySelector(".qcard")).not.toBeNull();
    oe.stop();
  });
});

describe("Order notices Clear all", () => {
  it("shows Clear all only when 2+ notices are stacked and clears them all on click", () => {
    orderNotice("First notice");
    expect(orderNotices()?.querySelectorAll(".order-notice").length).toBe(1);
    expect(orderNotices()?.querySelector(".order-notices-bar")).toBeNull();

    orderNotice("Second notice");
    const box = orderNotices()!;
    expect(box.querySelectorAll(".order-notice").length).toBe(2);
    const clearAll = box.querySelector(".order-notices-bar button") as HTMLButtonElement;
    expect(clearAll.textContent).toBe("Clear all");
    clearAll.click();
    expect(orderNotices()).toBeNull();
    expect(document.querySelector(".order-notices")).toBeNull();
  });
});
