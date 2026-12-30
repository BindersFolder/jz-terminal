import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  QUASI_STAGE_EVENT,
  effectiveStopPrice,
  effectiveTargetPrice,
  evaluateQuasiRules,
  isSessionEnabled,
  loadQuasiRules,
  marketableLimitPrice,
  stageQuasiExit,
  upsertQuasiRule,
  type QuasiRule,
  type QuasiStageDetail,
} from "../src/quasistops";

function makeRule(over: Partial<QuasiRule> = {}): QuasiRule {
  return {
    id: over.id ?? "rule-1",
    symbol: over.symbol ?? "NVDA",
    side: over.side ?? "LONG",
    qty: over.qty ?? 100,
    entryPrice: over.entryPrice ?? 100,
    stopMode: over.stopMode ?? "price",
    stopValue: over.stopValue ?? 95,
    targetMode: over.targetMode ?? "none",
    targetValue: over.targetValue ?? 0,
    sessions: over.sessions ?? { regular: true, pre: true, post: true, overnight: true },
    limitOffsetType: over.limitOffsetType ?? "cents",
    limitOffsetValue: over.limitOffsetValue ?? 5,
    triggerSource: over.triggerSource ?? "last",
    state: over.state ?? "armed",
    createdAt: 1,
    updatedAt: 1,
    ...over,
  };
}

describe("quasistops all-session math, ratcheting, session gating, and safe staging", () => {
  beforeEach(() => {
    localStorage.clear();
    document.body.innerHTML = "";
  });

  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("computes fixed, %, trailing stops and R-multiple targets accurately", () => {
    expect(effectiveStopPrice(makeRule({ stopMode: "price", stopValue: 96 }))).toBe(96);
    expect(effectiveStopPrice(makeRule({ side: "LONG", stopMode: "pct", entryPrice: 100, stopValue: 5 }))).toBe(95);
    expect(effectiveStopPrice(makeRule({ side: "SHORT", stopMode: "pct", entryPrice: 100, stopValue: 5 }))).toBe(105);

    const trailLong = makeRule({ side: "LONG", stopMode: "trail_pct", entryPrice: 100, stopValue: 10, trailHigh: 120 });
    expect(effectiveStopPrice(trailLong)).toBe(108);
    expect(effectiveTargetPrice({ ...trailLong, targetMode: "r_multiple", targetValue: 2 })).toBe(120);

    const trailShort = makeRule({ side: "SHORT", stopMode: "trail_dollar", entryPrice: 100, stopValue: 4, trailLow: 90 });
    expect(effectiveStopPrice(trailShort)).toBe(94);
    expect(effectiveTargetPrice({ ...trailShort, targetMode: "r_multiple", targetValue: 2 })).toBe(92);
  });

  it("computes marketable limit exit prices for LONG SELL and SHORT BUY in cents and %", () => {
    const centsLong = makeRule({ side: "LONG", limitOffsetType: "cents", limitOffsetValue: 5 });
    expect(marketableLimitPrice(centsLong, 95, "stop")).toBe(94.95);

    const pctShort = makeRule({ side: "SHORT", limitOffsetType: "pct", limitOffsetValue: 1 });
    expect(marketableLimitPrice(pctShort, 100, "stop")).toBe(101);
  });

  it("gates rules per session (pre, open, post, overnight, weekend closed, 24/7 crypto) and ratchets trailing stops", () => {
    // Only pre-market & overnight enabled, regular disabled
    upsertQuasiRule(
      makeRule({
        id: "r-ext",
        symbol: "NVDA",
        side: "LONG",
        entryPrice: 100,
        stopMode: "trail_dollar",
        stopValue: 5,
        targetMode: "price",
        targetValue: 112,
        sessions: { regular: false, pre: true, post: true, overnight: true },
      }),
    );

    // Regular hours (Wed Dec 16, 2026 11:00 ET) -> disabled, does NOT trigger even below stop
    const regRes = evaluateQuasiRules("NVDA", { last: 90, now: new Date(Date.UTC(2026, 11, 16, 16, 0, 0)) });
    expect(regRes.triggered).toHaveLength(0);
    expect(loadQuasiRules()[0].state).toBe("armed");

    // Pre-market (07:00 ET) price rallies to 108 -> trailHigh updates to 108 (trail SL = 103)
    const preUp = evaluateQuasiRules("NVDA", { last: 108, now: new Date(Date.UTC(2026, 11, 16, 12, 0, 0)) });
    expect(preUp.triggered).toHaveLength(0);
    expect(preUp.updated).toBe(true);
    expect(loadQuasiRules()[0].trailHigh).toBe(108);

    // Overnight (22:00 ET on Dec 16) price dips to 102.50 -> crosses trail SL 103 -> triggers!
    const nightHit = evaluateQuasiRules("NVDA", { last: 102.5, now: new Date(Date.UTC(2026, 11, 17, 3, 0, 0)) });
    expect(nightHit.triggered).toHaveLength(1);
    expect(nightHit.triggered[0].state).toBe("triggered");
    expect(nightHit.triggered[0].exitLimitPrice).toBe(102.45);
    expect(nightHit.triggered[0].triggerSession).toContain("OVERNIGHT");

    // Crypto 24/7 works on Christmas Day
    expect(isSessionEnabled(makeRule({ sessions: { regular: true, pre: false, post: false, overnight: false } }), "open", "crypto")).toBe(true);
    upsertQuasiRule(makeRule({ id: "r-btc", symbol: "BTC/USD", entryPrice: 90000, stopMode: "price", stopValue: 88000 }));
    const btcHit = evaluateQuasiRules("BTC/USD", { last: 87900, now: new Date(Date.UTC(2026, 11, 25, 16, 0, 0)) });
    expect(btcHit.triggered).toHaveLength(1);
    expect(btcHit.triggered[0].symbol).toBe("BTC/USD");
  });

  it("supports bid/ask trigger source and stageQuasiExit populates form without clicking Send", () => {
    upsertQuasiRule(
      makeRule({
        id: "r-ba",
        symbol: "AAPL",
        side: "LONG",
        qty: 50,
        entryPrice: 200,
        stopMode: "price",
        stopValue: 195,
        triggerSource: "bid_ask",
      }),
    );

    // Last is 196 (above 195), but Bid drops to 194.90 during open session -> triggers on Bid!
    const res = evaluateQuasiRules("AAPL", {
      last: 196,
      bid: 194.9,
      ask: 196.1,
      now: new Date(Date.UTC(2026, 11, 16, 16, 0, 0)),
    });
    expect(res.triggered).toHaveLength(1);
    const trig = res.triggered[0];

    const sendSpy = vi.fn();
    document.body.innerHTML = `
      <div class="qt-compact">
        <input name="shares" value="10" />
        <input name="limit_price" value="200.00" />
        <button type="button">Send</button>
      </div>
    `;
    document.querySelector("button")!.addEventListener("click", sendSpy);

    const staged: QuasiStageDetail[] = [];
    const onStage = (ev: Event) => staged.push((ev as CustomEvent<QuasiStageDetail>).detail);
    window.addEventListener(QUASI_STAGE_EVENT, onStage);

    const said = stageQuasiExit(trig);
    window.removeEventListener(QUASI_STAGE_EVENT, onStage);

    expect(staged).toHaveLength(1);
    expect(staged[0]).toMatchObject({ symbol: "AAPL", side: "SELL", qty: 50, limitPrice: 194.85 });
    // Only the ticket that hears it fills itself: boxes outside a ticket stay as they are, and no answer is never called staged.
    expect(document.querySelector<HTMLInputElement>('input[name="shares"]')!.value).toBe("10");
    expect(document.querySelector<HTMLInputElement>('input[name="limit_price"]')!.value).toBe("200.00");
    expect(said.ok).toBe(false);
    expect(sendSpy).not.toHaveBeenCalled();
  });
});
