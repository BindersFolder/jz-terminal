import { describe, expect, it, vi } from "vitest";
import { previewAnswer, Owner } from "../src/orderreq";
import { feeLines, schwabFeeLine } from "../src/feeline";
import { fillPreview } from "./fill";

const ok = (data: any) => ({ status: 200, data });
const BUY1 = { symbol: "ABC", side: "buy", order_type: "limit", qty: "1", limit_price: "1" };
const TABLE = "the terminal's fee table, crates/web/src/fees.rs";
const FEES = { line: "Fees under $0.01 est. · possible: up to $0.01 Webull microcap", parts: "Commission $0 · CAT under $0.01", src: TABLE };
const ACCT = { line: "Buying power $8,000.00", src: "the Alpaca paper account read" };

describe("the fee line is shown beside a Preview and never decides it", () => {
  it("a Preview with its fee line and limits is held as before, on both tickets", () => {
    const a = fillPreview("alpaca", false, { ref: "r1", account_key: "K1", fees: FEES, limits: [ACCT] }, BUY1);
    expect(previewAnswer(ok(a), "alpaca", false, BUY1)).toMatchObject({ kind: "held", account: "K1" });
    const w = fillPreview("webull", false, { ref: "r2", fees: FEES }, { account_id: "W1", ...BUY1 });
    expect(previewAnswer(ok(w), "webull", false, { ...BUY1, account_id: "W1" })).toMatchObject({ kind: "held", account: "W1" });
  });

  it("a fee line that is not whole is left out, and the Preview is still held", () => {
    const a = fillPreview("alpaca", false, { ref: "r1", account_key: "K1", fees: 7, limits: "x" }, BUY1);
    expect(previewAnswer(ok(a), "alpaca", false, BUY1).kind).toBe("held");
    expect(feeLines(a)).toEqual([]);
    expect(feeLines({ limits: [{ src: "s" }, "bare"] })).toEqual([]);
  });

  it("any other key still makes the answer unusable", () => {
    const a = fillPreview("alpaca", false, { ref: "r1", account_key: "K1", surprise: 1 }, BUY1);
    expect(previewAnswer(ok(a), "alpaca", false, BUY1).kind).toBe("unusable");
  });

  it("one quiet line with its source on the number and its parts behind ?, then each limit with its own", () => {
    const els = feeLines({ fees: FEES, limits: [ACCT] });
    expect(els.map(said)).toEqual([FEES.line, ACCT.line]);
    expect(els[0].className).toContain("dim");
    expect(els[0].querySelector("[data-src]")?.getAttribute("data-src")).toBe(TABLE);
    expect(els[1].querySelector("[data-src]")?.getAttribute("data-src")).toBe(ACCT.src);
    expect(feeLines({})).toEqual([]);
  });

  it("the parts are reached on hover and on tap, not hidden under the source's own title", () => {
    const [el] = feeLines({ fees: FEES });
    document.body.append(el);
    const btn = el.querySelector(".hint-btn") as HTMLButtonElement;
    expect(btn).not.toBeNull();
    expect(el.querySelector(".hint-tip")?.textContent).toBe(FEES.parts);
    expect(el.querySelector(".hint-tip")?.closest("[data-src]")).toBeNull();
    btn.click();
    expect(el.querySelector(".hint")?.classList.contains("open")).toBe(true);
    expect(el.querySelector("[data-src]")?.getAttribute("title")).toBe(TABLE);
    el.remove();
  });

  it("Schwab: its own figures, said as Schwab's with its preview as source; the estimate only when Schwab gave none", () => {
    const own = schwabFeeLine({ preview: { commission: 0, fees: 0.02 }, src: "Schwab's preview" })!;
    expect(said(own)).toBe("Fees $0.02 · Schwab's");
    expect(tip(own)).toBe("Commission $0.00 · Fees $0.02, from Schwab's preview");
    expect(own.querySelector("[data-src]")?.getAttribute("data-src")).toBe("Schwab's preview");
    expect(said(schwabFeeLine({ preview: { commission: 0, fees: 0 } })!)).toBe("Fees $0 · Schwab's");
    expect(said(schwabFeeLine({ preview: { commission: 0, fees: 0.001 } })!)).toBe("Fees under $0.01 · Schwab's");
    const est = schwabFeeLine({ preview: { commission: null, fees: null }, fees_est: { line: "Fees under $0.01 est.", parts: "est.", src: TABLE } })!;
    expect(said(est)).toBe("Fees under $0.01 est.");
    expect(est.querySelector("[data-src]")?.getAttribute("data-src")).toBe(TABLE);
    expect(schwabFeeLine({ preview: {} })).toBeNull();
  });

  it("Schwab: a figure it left out is said unknown, never added as zero", () => {
    const noFees = schwabFeeLine({ preview: { commission: 0 }, src: "s" })!;
    expect(said(noFees)).toBe("Commission $0 · fees not known · Schwab's");
    expect(tip(noFees)).toContain("Fees not given");
    const noCommission = schwabFeeLine({ preview: { fees: 0.02, commission: null }, src: "s" })!;
    expect(said(noCommission)).toBe("Fees $0.02 · commission not known · Schwab's");
    expect(said(noCommission)).not.toMatch(/^Fees \$0 /);
  });
});

/** The line as said: the number's own text, without the ? and its tip. */
const said = (e: HTMLElement) => e.querySelector(".num")?.textContent ?? "";
const tip = (e: HTMLElement) => e.querySelector(".hint-tip")?.textContent ?? "";

const SELL1 = { symbol: "ABC", side: "sell", order_type: "limit", qty: "1", limit_price: "1" };
const COIN_A = { symbol: "BTC/USD", side: "sell", order_type: "market", qty: "0.01", asset: "crypto" };
const COIN_W = { symbol: "BTCUSD", side: "sell", order_type: "limit", qty: "0.01", limit_price: "50000", asset: "crypto", account_id: "W1" };
const coinTerms = (a: any) => ({ side: "sell", symbol: a.symbol, qty: "0.01", notional: null, order_type: a.order_type, limit_price: a.limit_price ?? null, session: "regular", asset: "crypto" });
/** Each exit, a stock's and a coin's, at each ticket, as its Preview is held. */
const EXITS: [("alpaca" | "webull"), any, any][] = [
  ["alpaca", SELL1, { ref: "r1" }],
  ["alpaca", COIN_A, { ref: "r1", terms: coinTerms(COIN_A), words: "SELL 0.01 BTC/USD, MARKET, IOC CRYPTO, Alpaca paper" }],
  ["webull", { account_id: "W1", ...SELL1 }, { ref: "r2" }],
  ["webull", COIN_W, { ref: "r2", terms: coinTerms(COIN_W), words: "SELL 0.01 BTCUSD, LIMIT 50000, GTC CRYPTO, Webull paper" }],
];

describe("a screen loaded before the fee line still takes every Preview", () => {
  it("a stock and a coin exit are held by the new reader with the fee lines and without them", () => {
    for (const [b, asked, base] of EXITS) {
      expect(previewAnswer(ok(fillPreview(b, false, base, asked)), b, false, asked).kind).toBe("held");
      expect(previewAnswer(ok(fillPreview(b, false, { ...base, fees: FEES, limits: [ACCT] }, asked)), b, false, asked).kind).toBe("held");
    }
  });

  it("a foreign key is unusable with the fee lines and without them", () => {
    for (const [b, asked, base] of EXITS)
      for (const extra of [{ surprise: 1 }, { surprise: 1, fees: FEES }]) expect(previewAnswer(ok(fillPreview(b, false, { ...base, ...extra }, asked)), b, false, asked).kind).toBe("unusable");
  });

  it("the Preview's post carries the header that asks for the fee lines, and only the Preview's", () => {
    const seen: { path: string; headers: any }[] = [];
    vi.stubGlobal("fetch", (path: string, init: any) => {
      seen.push({ path, headers: init?.headers });
      return new Promise(() => {});
    });
    try {
      const o = new Owner({ alive: () => true });
      expect(o.preview({ gen: o.now, api: "/api/alpaca", body: {} } as any, () => true)).not.toBeNull();
      expect(seen[0].path).toBe("/api/alpaca/preview");
      expect(seen[0].headers["x-shows-fees"]).toBe("1");
      expect(seen[0].headers["x-station"]).toBe("1");
      void o.kill();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
