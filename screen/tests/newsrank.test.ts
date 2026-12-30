import { beforeEach, describe, expect, it } from "vitest";
import { newsScore, openedHeadline, rankOf, sawHeadline } from "../src/newsrank";
import { setMySymbols, setScannerSymbols } from "../src/newsstream";
import { rememberLinkSymbol } from "../src/windows";

const item = (card: string | null, o: any = {}) => ({ id: 1, published_at: "2026-12-28T14:00:00Z", source: "X", headline: "h", symbols: card ? [card] : [], topics: [], card, ...o });
beforeEach(() => {
  localStorage.clear();
  setMySymbols([]);
  setScannerSymbols([]);
});

describe("which headlines stand out", () => {
  it("a stock open in a stock window stands out, an unknown one does not", () => {
    rememberLinkSymbol("2", "KVLT");
    expect(rankOf(newsScore(item("KVLT")))).toBe("hot");
    expect(rankOf(newsScore(item("ZZZZ")))).toBe("rest");
    expect(rankOf(newsScore(item(null)))).toBe("rest");
  });
  it("five pillars stand out, the scanner's are brighter, one only held is not", () => {
    expect(rankOf(newsScore(item("AAAA", { breaking: { symbol: "AAAA", why: "five", kind: "" } })))).toBe("hot");
    setScannerSymbols(["BBBB"]);
    expect(rankOf(newsScore(item("BBBB")))).toBe("warm");
    setMySymbols(["CCCC"]);
    expect(newsScore(item("CCCC", { breaking: { symbol: "CCCC", why: "held", kind: "" } }))).toBe(0);
  });
  it("a price of 2 to 20 dollars counts", () => {
    expect(newsScore(item("AAAA"), 5) - newsScore(item("AAAA"), 300)).toBe(1);
  });
  it("a stock opened counts more, and less as days go by", () => {
    openedHeadline(item("DDDD"), 0);
    openedHeadline(item("DDDD"), 0);
    expect(newsScore(item("DDDD"), null, 0)).toBe(2);
    expect(newsScore(item("DDDD"), null, 7 * 86_400_000)).toBeCloseTo(1);
    expect(newsScore(item("DDDD"), null, 30 * 86_400_000)).toBe(0);
  });
  it("a kind never opened goes down after enough of them, one opened often goes up", () => {
    for (let n = 0; n < 25; n++) sawHeadline(item("E", { topics: ["DULL"] }));
    for (let n = 0; n < 25; n++) sawHeadline(item("E", { topics: ["GOOD"] }));
    for (let n = 0; n < 5; n++) openedHeadline(item(null, { topics: ["GOOD"] }));
    expect(newsScore(item("F", { topics: ["DULL"] }))).toBe(-1);
    expect(newsScore(item("F", { topics: ["GOOD"] }))).toBe(1);
  });
  it("a spoiled store is an empty one", () => {
    localStorage.setItem("news.taste.v1", "{bad");
    expect(newsScore(item("F"))).toBe(0);
  });
});
