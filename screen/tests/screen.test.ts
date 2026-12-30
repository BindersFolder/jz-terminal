import { describe, expect, it } from "vitest";
import { money, shares, price, localToRfc3339, nyTime } from "../src/fmt";
import { limitProblems, parseTickers, passwordProblem, tickerOk } from "../src/validate";
import { PAGES, COMING, FKEYS, pageFor } from "../src/nav";
import { num, h } from "../src/ui";
import { ticketBody } from "../src/pages/ticket";

describe("formats", () => {
  it("money, shares to four decimals, prices", () => {
    expect(money(4979.04)).toBe("$4,979.04");
    expect(money(-12.5)).toBe("−$12.50");
    expect(money(null)).toBe("—");
    expect(shares(69)).toBe("69.0000");
    expect(price(72.16)).toBe("$72.16");
    expect(localToRfc3339("")).toBeNull();
    expect(localToRfc3339("2026-11-30T09:30:05")).toMatch(/^2026-11-30T\d\d:30:05\.000Z$/);
    expect(nyTime("2026-11-30T14:30:00Z")).toContain("9:30");
  });
});

describe("Limits checks, the same as the server's", () => {
  it("refuses bad caps and books", () => {
    expect(limitProblems([{ strategy: "me", per_order: 200, per_day: 1000 }], 5000)).toEqual([]);
    expect(limitProblems([{ strategy: "me", per_order: 9000, per_day: 100 }], null)[0]).toContain("over the per-day");
    expect(limitProblems([{ strategy: "me", per_order: -1, per_day: 100 }], null)[0]).toContain("above $0");
    expect(limitProblems([{ strategy: "me", per_order: NaN, per_day: 100 }], null).length).toBeGreaterThan(0);
    expect(limitProblems([{ strategy: "nobody", per_order: 1, per_day: 2 }], null)[0]).toContain("not a book");
    expect(limitProblems([], 0)[0]).toContain("me book");
    expect(limitProblems([], 2e6)[0]).toContain("me book");
  });
  it("tickers and passwords", () => {
    expect(parseTickers("msft, meta  GOOG,")).toEqual(["MSFT", "META", "GOOG"]);
    expect(tickerOk("BRK.B") && !tickerOk("NOT A TICKER") && !tickerOk("")).toBe(true);
    expect(passwordProblem("short", "short")).toContain("12");
    expect(passwordProblem("twelve chars", "twelve charz")).toContain("differ");
    expect(passwordProblem("twelve chars", "twelve chars")).toBeNull();
  });
});

describe("the order ticket", () => {
  const form = (o: Record<string, string>) => {
    const f = new FormData();
    for (const [k, v] of Object.entries(o)) f.set(k, v);
    return f;
  };
  it("takes whole shares and names no book", () => {
    const t = ticketBody(form({ symbol: "gldm", side: "BUY", shares: "3", order_type: "moo" }));
    expect(t).toEqual({ symbol: "GLDM", side: "BUY", shares: 3, order_type: "moo" });
    expect(JSON.stringify(t)).not.toContain("strategy");
    expect(ticketBody(form({ symbol: "GLDM", side: "BUY", shares: "1.5", order_type: "moo" }))).toContain("whole");
    expect(ticketBody(form({ symbol: "GLDM", side: "BUY", shares: "1", order_type: "limit" }))).toContain("limit price");
    expect(ticketBody(form({ symbol: "", side: "BUY", shares: "1", order_type: "moo" }))).toContain("symbol");
  });
});

describe("pages and what is coming", () => {
  it("every page has a path; coming items are text, not links or buttons", () => {
    expect(PAGES.map((p) => p.path)).toContain("/ticket");
    expect(pageFor("/nowhere").path).toBe("/");
    expect(COMING).toContain("Claude's own book");
    expect(COMING).not.toContain("Research desk");
    for (const p of PAGES) expect(COMING.join(" ")).not.toContain(p.name);
  });
  it("every page main.ts draws is found by pageFor: none falls back to the Desk", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const src = readFileSync(`${(globalThis as any).process.cwd()}/src/main.ts`, "utf8") as string;
    const block = src.match(/\nconst RENDER[^\n]*\{\n([^}]*)\n\};/)![1];
    const paths = [...block.matchAll(/"([^"]+)":/g)].map((m) => m[1]);
    expect(paths.length).toBeGreaterThan(10);
    expect(paths).not.toContain("/option-ticket");
    for (const path of paths) expect(pageFor(path).path).toBe(path);
    const { oldTicketPath } = await import("../src/pages/oneticket");
    expect(oldTicketPath("/option-ticket", "?symbol=SPY")).toBe("/ticket?broker=ibkr&tab=option&symbol=SPY");
    expect(FKEYS.map((f) => f.path)).not.toContain("/option-ticket");
  });
  it("a number with a source is a button that names it; text goes in as text", () => {
    const b = num("$5,000.00", "table books, row strategy=bot1 mode=paper");
    expect(b.tagName).toBe("BUTTON");
    expect(b.dataset.src).toContain("table books");
    const p = h("p", {}, "<img src=x onerror=alert(1)>");
    expect(p.querySelector("img")).toBeNull();
  });
});

import { barsWords } from "../src/chart";
describe("a chart with no bars", () => {
  it("says why in plain words, error 162 named for what it is", () => {
    expect(barsWords("daily bars: broker: daily bars: [162] Historical Market Data Service error message:Trading TWS session is connected from a different IP address")).toContain("another session");
    expect(barsWords(null)).toContain("IBKR sent none");
  });
});
