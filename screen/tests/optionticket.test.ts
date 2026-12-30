import { describe, expect, it } from "vitest";
import { optionRows, leftOut } from "../src/optionrows";
import { linesBody } from "../src/optionlimits";

describe("the option lines on Limits", () => {
  it("takes four percents, a first line never above its second", () => {
    const f = (o: Record<string, string>) => {
      const d = new FormData();
      for (const [k, v] of Object.entries(o)) d.set(k, v);
      return d;
    };
    expect(linesBody(f({ order_pct: "10", day_pct: "35", order_second_pct: "25", day_second_pct: "65" }))).toEqual({ order_pct: 10, day_pct: 35, order_second_pct: 25, day_second_pct: 65 });
    expect(linesBody(f({ order_pct: "30", day_pct: "35", order_second_pct: "25", day_second_pct: "65" }))).toMatch(/above its second/);
    expect(linesBody(f({ order_pct: "0", day_pct: "35", order_second_pct: "25", day_second_pct: "65" }))).toMatch(/percent/);
  });
});
import { ibkrRow, headFrom, sendLabel, headerWords, premiumWords, rowOf, ibkrTicketHref, rowFromParams, previewBody, sendBody, previewView, sendWordsOf, whereWords } from "../src/optionticket";

const ROW = { underlying: "SPY", expiry: "2026-12-18", strike: 600, right: "C" as const, root: "SPY" };

describe("the option ticket", () => {
  it("says what is bought, which account and where it goes", () => {
    expect(headerWords(ROW, "BUY_TO_OPEN", 2, 3.1, "paper")).toBe("BUY TO OPEN 2 SPY 18 Dec 26 600 CALL · LIMIT 3.10 · day · Interactive Brokers · PAPER (your own book)");
    expect(headerWords({ ...ROW, right: "P" }, "SELL_TO_CLOSE", 1, 2, "live")).toBe("SELL TO CLOSE 1 SPY 18 Dec 26 600 PUT · LIMIT 2.00 · day · Interactive Brokers · LIVE (REAL MONEY) (your own book)");
    expect(whereWords(undefined)).toContain("mode not read");
  });

  it("always gives a premium its dollar sum", () => {
    expect(premiumWords(3.1, 2)).toBe("3.10 x 100 x 2 = $620.00");
    expect(premiumWords(12.5, 10)).toBe("12.50 x 100 x 10 = $12,500.00");
  });

  it("reads the chain row from the card and carries it in the address", () => {
    const r = rowOf("spy", { symbol: "SPY   261218C00600000", strike: 600, root: "SPY" })!;
    expect(r).toEqual(ROW);
    const q = new URLSearchParams(ibkrTicketHref(r).split("?")[1]);
    expect(rowFromParams(q)).toEqual(ROW);
    expect(rowOf("SPY", { symbol: "not an option", strike: 1 })).toBeNull();
  });

  it("checks contracts and the price step before a Preview", () => {
    expect(previewBody(ROW, "BUY_TO_OPEN", 0, 3.1)).toMatch(/whole number/);
    expect(previewBody(ROW, "BUY_TO_OPEN", 1.5, 3.1)).toMatch(/whole number/);
    expect(previewBody(ROW, "BUY_TO_OPEN", 1, 3.105)).toMatch(/cents/);
    expect(previewBody(ROW, "BUY_TO_OPEN", 1, 3.1)).toEqual({ ...ROW, side: "BUY_TO_OPEN", contracts: 1, limit: 3.1 });
  });

  it("sends only the Preview's id and the ticks", () => {
    expect(sendBody("abc", {})).toEqual({ preview_id: "abc" });
    expect(Object.keys(sendBody("abc", { tick: true, margin_tick: true }, { password: "x" })).sort()).toEqual(["margin_tick", "password", "preview_id", "tick"]);
  });

  it("shows the Preview in full and a refusal in its own words", () => {
    const p = previewView({
      passed: true,
      words: "BUY TO OPEN 2 SPY 18 Dec 26 600 CALL · LIMIT 3.10 · day · Interactive Brokers · PAPER (your own book)",
      premium: { words: "3.10 x 100 x 2 = $620.00", src: "sum" },
      broker: { commission: 1.3, initial_margin_change: 0, src: "IBKR what-if" },
      book: { cash: 5000, words: "Your book holds 0 of this contract; 0 already working to sell.", src: "books" },
      cash_after: 4378.7,
      lines: { words: "This order is 12.4% of your book's value for today ($5,000.00). Today's option buys so far: 0%. Your lines: 10% an order, 35% a day; above 25% or 65% a proof as well." },
      needs: [{ plain: "This order is over your 10% line (or 35% a day). Tick to go on.", proof: false }],
    });
    const t = p.textContent ?? "";
    expect(t).toContain("3.10 x 100 x 2 = $620.00");
    expect(t).toContain("$5,000.00");
    expect(t).toContain("$4,378.70");
    expect(t).toContain("Tick to go on");
    expect(t).toContain("Your lines: 10% an order, 35% a day");
    const r = previewView({ passed: false, words: "SELL TO CLOSE 2 …", detail: "sells 2 contracts but the book holds 1 with 0 already in working sales: a sale only closes" });
    expect(r.textContent).toContain("Refused: sells 2 contracts but the book holds 1");
  });

  it("lists the book's options in words, on one underlying for the order box", async () => {
    const { CancelCells } = await import("../src/cancelcells");
    const d = {
      positions: [
        { underlying: "SPY", line: "SPY 18 Dec 26 600 CALL: 1 held, cost $310.00 (3.10 x 100 x 1), value $340.00 (mark 3.40, Schwab chain, read 2:31 pm)", src: "option_positions" },
        { underlying: "QQQ", line: "QQQ 18 Dec 26 500 PUT: 1 held, cost $200.00 (2.00 x 100 x 1), value $200.00 (at cost: no price read)", src: "option_positions" },
      ],
      orders: [{ underlying: "SPY", order_ref: "meopt-20261202-1-SELL", words: "SELL TO CLOSE 1 SPY 18 Dec 26 600 CALL · LIMIT 3.50 · day · Interactive Brokers · PAPER (your own book) · working", src: "option_orders" }],
      halts: [{ words: "Options halted: SPY 18 Dec 26 600 CALL: the books hold 2, the IBKR paper account holds 1" }],
    };
    const spy = optionRows(d, { under: "SPY", cells: new CancelCells() }).map((e) => e.textContent).join("\n");
    expect(spy).toContain("mark 3.40, Schwab chain, read 2:31 pm");
    expect(spy).toContain("Options halted: SPY 18 Dec 26 600 CALL: the books hold 2");
    expect(spy).toContain("OPT");
    expect(spy).toContain("Cancel");
    expect(spy).not.toContain("QQQ");
    expect(optionRows(d, { cells: new CancelCells() }).map((e) => e.textContent).join("\n")).toContain("at cost: no price read");
  });

  it("never draws a premium on the price scale", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    for (const f of ["optionticket.ts", "optionrows.ts"]) {
      const src: string = readFileSync(`${(globalThis as any).process.cwd()}/src/${f}`, "utf8");
      expect(src).not.toMatch(/from "\.\/chart/);
      expect(src).not.toMatch(/PriceMark|priceLine|setMarks|createPriceLine/);
    }
    const box: string = readFileSync(`${(globalThis as any).process.cwd()}/src/orderbox.ts`, "utf8");
    const part = box.slice(box.indexOf("async function paintOptionWords"), box.indexOf("const el = h("));
    expect(part.length).toBeGreaterThan(100);
    expect(part).not.toMatch(/\bview\b|PriceMark|paintMarks|paintBookLines/);
  });

  it("tells every answer and asks to preview again when the server forgot the Preview", () => {
    expect(sendWordsOf({ sent: false, preview_again: true, detail: "The terminal no longer knows this Preview" }).text).toMatch(/Preview again\.$/);
    expect(sendWordsOf({ sent: true, said: "Sent and working at IBKR" }).kind).toBe("good");
    expect(sendWordsOf({ sent: true, unknown: true, said: "no clear answer" }).kind).toBe("warn");
  });
});

describe("the ticket's header follows the server", () => {
  it("is drawn again from each Preview and Send answer, never kept as PAPER above a LIVE order", () => {
    const head = document.createElement("p");
    head.textContent = headerWords(ROW, "BUY_TO_OPEN", 2, 3.1, "paper");
    const own = (m: string | undefined) => headerWords(ROW, "BUY_TO_OPEN", 2, 3.1, m);
    const live = "BUY TO OPEN 2 SPY 18 Dec 26 600 CALL · LIMIT 3.10 · day · Interactive Brokers · LIVE (REAL MONEY)";
    expect(headFrom(head, { mode: "live", words: live }, own)).toBe("live");
    expect(head.textContent).toBe(live);
    expect(head.classList.contains("live")).toBe(true);
    expect(headFrom(head, { mode: "paper", passed: false }, own)).toBe("paper");
    expect(head.textContent).toMatch(/PAPER \(your own book\)$/);
    expect(head.classList.contains("live")).toBe(false);
    expect(headFrom(head, { preview_again: true }, own)).toBeUndefined();
    expect(head.textContent).toMatch(/PAPER/);
  });

  it("names the broker and the mode on the Send button", () => {
    expect(sendLabel("paper")).toBe("Send to Interactive Brokers · PAPER");
    expect(sendLabel("live")).toBe("Send to Interactive Brokers · LIVE");
  });
});

describe("the chain card offers the IBKR ticket only where IBKR can take it", () => {
  it("not on an index, an adjusted contract, another multiplier or another root", () => {
    const k = { symbol: "SPY   261218C00600000", strike: 600, root: "SPY", multiplier: 100, non_standard: false };
    expect(ibkrRow("SPY", k)).toEqual(ROW);
    expect(ibkrRow("$SPX", { ...k, symbol: "SPXW  261218C06000000", strike: 6000, root: "SPXW" })).toBeNull();
    expect(ibkrRow("SPY", { ...k, non_standard: true })).toBeNull();
    expect(ibkrRow("SPY", { ...k, multiplier: 10 })).toBeNull();
    expect(ibkrRow("SPY", { ...k, root: "SPY1" })).toBeNull();
  });
});

describe("the book's result and value say they leave options out", () => {
  it("beside the me book only, on Books and in the workspace", async () => {
    expect(leftOut("me", "below")?.textContent).toBe("options not included: see Options below");
    expect(leftOut("me", "panel 4")?.textContent).toBe("options not included: see Options in panel 4");
    expect(leftOut("bot1", "below")).toBeNull();
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const at = (f: string) => readFileSync(`${(globalThis as any).process.cwd()}/src/pages/${f}`, "utf8") as string;
    expect(at("desk.ts")).toMatch(/field\("Result",[^\n]*leftOut\(b\.strategy, "below"\)/);
    expect(at("workspace.ts")).toMatch(/money\(b\.value\)[^\n]*leftOut\(b\.strategy, "panel 4"\)/);
  });
});
