import { describe, expect, it } from "vitest";
import { sourceRemarks } from "../src/news";

describe("The news panel's source notes", () => {
  it("says a feed read only in part, and nothing for a feed that read in full", () => {
    const said = sourceRemarks([
      { code: "NASDAQ-HALTS", name: "Nasdaq Trader trade halts", kind: "feed", state: "ok", detail: "the halts feed is longer than can be read: the newest 5400 are shown", items: 5400 },
      { code: "FRB", name: "Federal Reserve Board", kind: "feed", state: "ok", detail: "", items: 20 },
      { code: "SEC", name: "SEC", kind: "sec", state: "ok", detail: "read every minute", items: 0 },
    ]);
    expect(said).toEqual([["news.source.nasdaq-halts", "Nasdaq Trader trade halts: the halts feed is longer than can be read: the newest 5400 are shown."]]);
  });
});
