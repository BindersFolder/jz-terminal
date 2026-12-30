import { describe, expect, it } from "vitest";
import { weekStrip } from "../src/pages/tradelog";

describe("Week strip", () => {
  it("shows the profit/loss ratio and winners over losers, and a dash without a ratio", () => {
    const text = (w: any) => weekStrip(w).textContent;
    expect(text({ pl_ratio: 1.87, win_loss: "2 / 1", total_usd: 104 })).toContain("P/L ratio1.87");
    expect(text({ pl_ratio: 1.87, win_loss: "2 / 1", total_usd: 104 })).toContain("W / L2 / 1");
    expect(text({ pl_ratio: null, win_loss: "1 / 0", total_usd: 84 })).toContain("P/L ratio—");
    expect(text(null)).toContain("W / L—");
  });
});
