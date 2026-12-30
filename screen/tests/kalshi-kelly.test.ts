import { describe, expect, it } from "vitest";
import { kellyWords } from "../src/kalshi";

describe("Kalshi edge and fractional Kelly", () => {
  it("shows edge, full Kelly, and one-quarter Kelly against the ticket balance", () => {
    expect(kellyWords(50, 70, 1000)).toBe(
      "Edge +20¢ · Kelly 40% · ¼-Kelly $100.00 of $1,000.00",
    );
    expect(kellyWords(40, 60.5, 200)).toBe(
      "Edge +20.5¢ · Kelly 34.2% · ¼-Kelly $17.08 of $200.00",
    );
  });

  it("says No edge at or below the price", () => {
    expect(kellyWords(40, 40, 1000)).toBe("No edge");
    expect(kellyWords(40, 30, 1000)).toBe("No edge");
  });

  it("does not invent a size without a balance or valid inputs", () => {
    expect(kellyWords(50, 70, null)).toBe("Edge +20¢ · Kelly 40%");
    expect(kellyWords(0, 70, 1000)).toBe("");
    expect(kellyWords(100, 70, 1000)).toBe("");
    expect(kellyWords(50, 101, 1000)).toBe("");
    expect(kellyWords(50, NaN, 1000)).toBe("");
  });
});
