import { describe, expect, it, vi } from "vitest";
import { previewAnswer, armAnswer, sendAnswer, endAnswer, cancelAnswer, switchAnswer, switchRead, otherMode, termsFit, wordsSay, Owner, CANCEL_LOST, PERCENT_COVER, ENDED_WORDS } from "../src/orderreq";
import { freshOf, sidePrice } from "../src/freshquote";
import { Reads, ViewFeed, viewErrOf, wordsOf } from "../src/api";
import { fillPreview, fillView } from "./fill";

const ok = (data: any, status = 200) => ({ status, data });
const lost = (status = 200) => ({ status, data: null, unreadable: true as const });

const SELL1 = { symbol: "ABC", side: "sell", order_type: "limit", qty: "1", limit_price: "1" };
const BUY1 = { ...SELL1, side: "buy" };
/** An Alpaca Preview exactly as the ticket writes it, for what was asked. */
const alpaca = (asked: any, live = false, extra: any = {}) => fillPreview("alpaca", live, { ref: "r1", ...extra }, asked);
/** A Webull Preview exactly as the ticket writes it, for what was asked. */
const webull = (asked: any, live = false, extra: any = {}) => fillPreview("webull", live, { ref: "r2", ...extra }, { account_id: "W1", ...asked });

describe("one reader per answer: only a whole good answer or a whole refusal counts", () => {
  it("Preview: held only in the ticket's exact shape, its own mode, its terms as asked and its words saying them; Webull with its account, Alpaca with its key for an order that opens or its word that this one does not", () => {
    const sell = alpaca(SELL1);
    expect(sell.opening).toBe(false);
    // An exit gives the key of the account it read, or, read failed, no key and its word that it was not checked.
    expect(previewAnswer(ok(sell), "alpaca", false, SELL1)).toMatchObject({ kind: "held", ref: "r1", account: "KP", checked: true });
    const unread = alpaca(SELL1, false, { account_checked: false });
    expect(unread.account_key).toBeUndefined();
    expect(previewAnswer(ok(unread), "alpaca", false, SELL1)).toMatchObject({ kind: "held", account: null, checked: false });
    expect(previewAnswer(ok({ ...unread, account_key: "KP" }), "alpaca", false, SELL1).kind).toBe("unusable");
    const { account_key: ____, ...keyless } = sell;
    expect(previewAnswer(ok(keyless), "alpaca", false, SELL1).kind).toBe("unusable");
    const { account_checked: _____, ...unsaidChecked } = sell;
    expect(previewAnswer(ok(unsaidChecked), "alpaca", false, SELL1).kind).toBe("unusable");
    expect(previewAnswer(ok(alpaca(BUY1, false, { account_checked: false })), "alpaca", false, BUY1).kind).toBe("unusable");
    expect(previewAnswer(ok(alpaca(BUY1, false, { account_key: "K1" })), "alpaca", false, BUY1)).toMatchObject({ kind: "held", account: "K1" });
    expect(previewAnswer(ok(alpaca(BUY1, false, { account_key: " " })), "alpaca", false, BUY1).kind).toBe("unusable");
    const { account_key: _, ...nokey } = alpaca(BUY1);
    expect(previewAnswer(ok(nokey), "alpaca", false, BUY1).kind).toBe("unusable");
    const { opening: __, ...unsaid } = sell;
    expect(previewAnswer(ok(unsaid), "alpaca", false, SELL1).kind).toBe("unusable");
    expect(previewAnswer(ok({ ...sell, ok: false }), "alpaca", false, SELL1)).toEqual({ kind: "unusable", ref: "r1" });
    expect(previewAnswer(ok({ ...sell, mode: "live" }), "alpaca", false, SELL1).kind).toBe("unusable");
    expect(previewAnswer(ok({ ...sell, words: "  " }), "alpaca", false, SELL1).kind).toBe("unusable");
    expect(previewAnswer(ok({ ...sell, hold_for_s: 0 }), "alpaca", false, SELL1).kind).toBe("unusable");
    // One key too many, or one missing, is not the ticket's shape.
    expect(previewAnswer(ok({ ...sell, extra: 1 }), "alpaca", false, SELL1).kind).toBe("unusable");
    const { facts: ___, ...nofacts } = sell;
    expect(previewAnswer(ok(nofacts), "alpaca", false, SELL1).kind).toBe("unusable");
    const w = webull(BUY1, true);
    expect(previewAnswer(ok(w), "webull", true, { ...BUY1, account_id: "W1" })).toMatchObject({ kind: "held", account: "W1" });
    expect(previewAnswer(ok({ ...w, account_id: undefined }), "webull", true, BUY1).kind).toBe("unusable");
    expect(previewAnswer(ok({ ...w, live: undefined }), "webull", true, BUY1).kind).toBe("unusable");
    expect(previewAnswer(ok({ error: "Too big." }, 400), "webull", true, BUY1)).toEqual({ kind: "refused", why: "Too big." });
    expect(previewAnswer(ok({ error: "   " }, 400), "webull", true, BUY1)).toEqual({ kind: "unusable", ref: null });
    expect(previewAnswer(lost(), "webull", true, BUY1)).toEqual({ kind: "unusable", ref: null });
    expect(otherMode(ok({ ...w, live: false }), "webull", true)).toBe(true);
    expect(otherMode(ok({ ...w, ref: "" }), "webull", false)).toBe(false);
  });

  it("terms and words: other size, symbol, side, type, limit, session or ticket is never what was asked", () => {
    const t = alpaca(BUY1, false, { account_key: "K" }).terms;
    expect(termsFit(t, BUY1)).toBe(true);
    for (const bad of [{ qty: "2" }, { symbol: "XYZ" }, { side: "sell" }, { order_type: "market", limit_price: null }, { limit_price: "1.01" }, { session: "extended" }, { notional: "1" }])
      expect(termsFit({ ...t, ...bad }, BUY1)).toBe(false);
    expect(termsFit({ ...t, extra: 1 }, BUY1)).toBe(false);
    expect(wordsSay("BUY 1 ABC, LIMIT 1, DAY, Alpaca paper", t, "alpaca", false)).toBe(true);
    expect(wordsSay("BUY 1 ABC, LIMIT 1, DAY, Alpaca LIVE", t, "alpaca", false)).toBe(false);
    expect(wordsSay("BUY 1 ABC, LIMIT 1, DAY, Webull paper", t, "alpaca", false)).toBe(false);
    expect(wordsSay("BUY 2 ABC, LIMIT 1, DAY, Alpaca paper", t, "alpaca", false)).toBe(false);
    expect(wordsSay("BUY 1 ABC, LIMIT 1, DAY, EXTENDED HOURS, Alpaca paper", t, "alpaca", false)).toBe(false);
    expect(wordsSay("BUY 1 ABC LIMIT 1", t, "alpaca", false)).toBe(false);
  });

  it("arm: each ticket's own shape, with its seconds as a number; the other ticket's word or a flag does not arm", () => {
    expect(armAnswer(ok({ ok: true, armed_until: "t", arm_for_s: 60 }), "alpaca")).toEqual({ kind: "armed", secs: 60 });
    expect(armAnswer(ok({ armed: true, until: "t", arm_for_s: 60, words: "REAL MONEY." }), "webull")).toEqual({ kind: "armed", secs: 60 });
    expect(armAnswer(ok({ armed: true, until: "t", arm_for_s: 60 }), "webull").kind).toBe("unusable");
    expect(armAnswer(ok({ ok: true, arm_for_s: 60 }), "webull").kind).toBe("unusable");
    expect(armAnswer(ok({ armed: true, arm_for_s: 60 }), "alpaca").kind).toBe("unusable");
    expect(armAnswer(ok({ ok: true, armed_until: "t", arm_for_s: true }), "alpaca").kind).toBe("unusable");
    expect(armAnswer(ok({ ok: true, armed_until: "t", arm_for_s: 60, armed: false }), "alpaca").kind).toBe("unusable");
    expect(armAnswer(ok({ armed: true, until: "t", arm_for_s: 60, words: "x", ok: false }), "webull").kind).toBe("unusable");
    expect(armAnswer(ok({ error: "Not held." }, 400), "webull")).toEqual({ kind: "refused", why: "Not held." });
  });

  it("Send: sent or refused only when said whole in the ticket's own words; a blank refusal, contradicting fields or the ticket's own unclear may be out", () => {
    const send = (d: any, status = 200) => sendAnswer(ok(d, status), "alpaca", false);
    expect(send({ ok: true, status: "sent", words: "Sent to Alpaca paper: accepted." })).toEqual({ kind: "sent", words: "Sent to Alpaca paper: accepted." });
    expect(send({ ok: true, status: "sent", words: "Sent to Alpaca LIVE: accepted." }).kind).toBe("unclear");
    expect(send({ ok: true, status: "sent", words: "Sent." }).kind).toBe("unclear");
    expect(send({ ok: false, status: "refused", words: "Alpaca refused it (422): No." })).toEqual({ kind: "refused", words: "Alpaca refused it (422): No." });
    expect(send({ ok: false, status: "refused", words: "Webull refused it (422): No." }).kind).toBe("unclear");
    expect(send({ ok: false, status: "not_sent", words: "Not sent: the Preview ran out." })).toEqual({ kind: "refused", words: "Not sent: the Preview ran out." });
    expect(send({ ok: false, status: "unclear", words: "Not sent." })).toEqual({ kind: "unclear", detail: null });
    expect(send({ ok: false, status: "unclear", words: "The answer was not clear (timeout): look at the orders." })).toEqual({ kind: "unclear", detail: "The answer was not clear (timeout): look at the orders." });
    expect(send({ ok: true, status: "refused", words: "Alpaca refused it (422): No." }).kind).toBe("unclear");
    expect(send({ ok: false, status: "sent", words: "Sent to Alpaca paper: accepted." }).kind).toBe("unclear");
    expect(send({ error: "   " }, 400).kind).toBe("unclear");
    expect(send({ error: "the Alpaca send task stopped: look at the orders" }, 400).kind).toBe("unclear");
    expect(send({ error: "Preview again.", not_sent: true }, 409)).toEqual({ kind: "refused", words: "Preview again." });
    expect(send({ error: "Preview again." }, 409).kind).toBe("unclear");
    expect(send({ error: "x" }, 502).kind).toBe("unclear");
    expect(sendAnswer(lost(), "alpaca", false).kind).toBe("unclear");
  });

  it("End counts only the ticket's own ending or its exact 'not held'; Cancel and the switch say what they cannot read", () => {
    expect(endAnswer(ok({ ok: true, words: "Preview ended: nothing was sent." }))).toBe(true);
    expect(endAnswer(ok({ ok: true }))).toBe(false);
    expect(endAnswer(ok({ ok: true, words: "Preview ended: nothing was sent.", status: "sent" }))).toBe(false);
    expect(endAnswer(ok({ error: "No Preview is held at Alpaca paper with this ref: nothing ended." }, 400))).toBe(true);
    expect(endAnswer(ok({ error: "No Preview is held at Alpaca paper with this ref: nothing ended." }, 400), "Alpaca LIVE")).toBe(false);
    expect(endAnswer(ok({ error: "Oops. No Preview is held at Alpaca paper with this ref: nothing ended. Or is it?" }, 400))).toBe(false);
    expect(endAnswer(ok({ done: 1 }))).toBe(false);
    expect(cancelAnswer(ok({})).textContent).toBe(CANCEL_LOST);
    expect(cancelAnswer(ok({ ok: true, words: "Cancel asked." })).textContent).toBe("Cancel asked.");
    expect(cancelAnswer(ok({ ok: true, words: "Cancel asked.", status: "sent" })).textContent).toBe(CANCEL_LOST);
    expect(switchAnswer(ok({ on: "yes" }))).toBeNull();
    expect(switchAnswer(ok({ on: false }))).toBe(false);
  });

  it("answers that contradict themselves or are not a known refusal are never read as a refusal or a usable Preview", () => {
    const send = (d: any, status = 200) => sendAnswer(ok(d, status), "alpaca", true);
    // A timeout, or a 400 that also says it was sent: may be out, never "refused".
    expect(send({ error: "Request timed out" }, 408).kind).toBe("unclear");
    expect(send({ error: "Request timed out", not_sent: true }, 408).kind).toBe("unclear");
    expect(send({ error: "No.", ok: true, status: "sent" }, 400).kind).toBe("unclear");
    expect(send({ ok: true, status: "sent", words: "Sent to Alpaca LIVE: accepted.", error: "x" }).kind).toBe("unclear");
    expect(send({ ok: true, status: "sent", words: "Sent to Alpaca LIVE: accepted.", not_sent: true }).kind).toBe("unclear");
    // An Alpaca dollar BUY cannot be an exit: an answer that says so, or gives no key, is not usable.
    const buy = { symbol: "SPY", side: "buy", order_type: "market", notional: "50" };
    const p = alpaca(buy, true, { account_key: "K" });
    expect(p.words).toBe("BUY $50.00 of SPY, MARKET, DAY, Alpaca LIVE");
    const { account_key: _, ...unkeyed } = p;
    expect(previewAnswer(ok({ ...unkeyed, opening: false }), "alpaca", true, buy).kind).toBe("unusable");
    expect(previewAnswer(ok(unkeyed), "alpaca", true, buy).kind).toBe("unusable");
    expect(previewAnswer(ok(p), "alpaca", true, buy)).toMatchObject({ kind: "held", account: "K" });
    // A share BUY may cover a short: unbound is allowed only for it, and only with words that say those shares.
    const cover = { symbol: "SPY", side: "buy", order_type: "market", qty: "2" };
    const c = alpaca(cover, true, { opening: false });
    expect(c.words).toBe("BUY 2 SPY, MARKET, DAY, Alpaca LIVE");
    expect(previewAnswer(ok(c), "alpaca", true, cover).kind).toBe("held");
    expect(previewAnswer(ok({ ...c, words: "BUY $50.00 of SPY, MARKET, DAY, Alpaca LIVE" }), "alpaca", true, cover).kind).toBe("unusable");
    // Webull: a mode word as well, or an error beside ok, is not its shape.
    const w = webull({ ...BUY1, symbol: "A" }, true);
    expect(previewAnswer(ok({ ...w, mode: "paper" }), "webull", true, { ...BUY1, symbol: "A" }).kind).toBe("unusable");
    expect(previewAnswer(ok({ ...w, error: "x" }), "webull", true, { ...BUY1, symbol: "A" }).kind).toBe("unusable");
  });

  it("bodies that say two things: never a usable Preview, never armed, never sent, never refused, never a switch", () => {
    const buy = { symbol: "ABC", side: "buy", order_type: "limit", qty: "2", limit_price: "1" };
    const p = alpaca(buy, false, { account_key: "K" });
    expect(previewAnswer(ok(p), "alpaca", false, buy).kind).toBe("held");
    expect(previewAnswer(ok({ ...p, status: "refused" }), "alpaca", false, buy).kind).toBe("unusable");
    expect(previewAnswer(ok({ ...p, words: "BUY 2 XYZ, LIMIT 1, DAY, Alpaca paper" }), "alpaca", false, buy).kind).toBe("unusable");
    expect(previewAnswer(ok({ ...p, words: "SELL 2 ABC, LIMIT 1, DAY, Alpaca paper" }), "alpaca", false, buy).kind).toBe("unusable");
    expect(previewAnswer(ok({ ...p, words: "SELL 2 ABC, LIMIT 1, DAY, Alpaca paper" }), "alpaca", false, { ...buy, side: "sell" }).kind).toBe("unusable");
    expect(armAnswer(ok({ ok: true, armed_until: "t", arm_for_s: 60, status: "sent" }), "alpaca").kind).toBe("unusable");
    expect(armAnswer(ok({ armed: true, until: "t", arm_for_s: 60, words: "x", status: "refused" }), "webull").kind).toBe("unusable");
    expect(sendAnswer(ok({ ok: true, status: "sent", words: "Not sent." }), "alpaca", false).kind).toBe("unclear");
    expect(sendAnswer(ok({ error: "Sent to Alpaca: accepted.", not_sent: true }, 409), "alpaca", false).kind).toBe("unclear");
    expect(sendAnswer(ok({ error: "Request timed out" }, 400), "alpaca", false).kind).toBe("unclear");
    expect(sendAnswer(ok({ error: "No.", not_sent: true, ok: false }, 409), "alpaca", false).kind).toBe("unclear");
    expect(switchAnswer(ok({ ok: false, on: true }))).toBeNull();
    expect(switchAnswer(ok({ on: true, words: "x" }))).toBeNull();
    expect(switchAnswer(ok({ on: true }, 503))).toBeNull();
  });

  it("a percent BUY: held unbound only at a limit; at market it says to use shares; opening with no key is not usable", () => {
    const pct = { symbol: "ABC", side: "buy", order_type: "limit", percent: "100", limit_price: "1" };
    const p = fillPreview("alpaca", false, { ref: "r1", opening: false, words: "BUY 3 ABC, LIMIT 1, DAY, Alpaca paper" }, pct);
    expect(p.terms.qty).toBe("3");
    expect(previewAnswer(ok(p), "alpaca", false, pct).kind).toBe("held");
    const mkt = { ...pct, order_type: "market", limit_price: undefined };
    const m = fillPreview("alpaca", false, { ref: "r1", opening: false, words: "BUY 3 ABC, MARKET, DAY, Alpaca paper" }, mkt);
    expect(previewAnswer(ok(m), "alpaca", false, mkt)).toEqual({ kind: "unusable", ref: "r1", why: PERCENT_COVER });
    const { account_key: _, ...open } = fillPreview("alpaca", false, { ref: "r1", opening: true, words: "BUY 3 ABC, LIMIT 1, DAY, Alpaca paper" }, pct);
    expect(previewAnswer(ok(open), "alpaca", false, pct).kind).toBe("unusable");
  });
});

describe("a ticket's view", () => {
  it("the same id in each mode is each mode's own; a row of the other mode, or a Webull order sent and not working, spoils the view", () => {
    const row = (live: boolean, extra: any = {}) => ({ id: 2, symbol: "ABC", side: "buy", limit_price: null, words: `BUY 1 ABC, MARKET, DAY, Webull ${live ? "LIVE" : "paper"}`, status: "sent", state: "SUBMITTED", working: true, live, account_id: "W1", ...extra });
    const view = (live: boolean, orders: any[]) => ok(fillView("webull", { on: true, live, orders, accounts: [{ account_id: "W1" }], account: { account_id: "W1" } }));
    expect(viewErrOf(view(false, [row(false)]), { broker: "webull", live: false })).toBeNull();
    expect(viewErrOf(view(true, [row(true)]), { broker: "webull", live: true })).toBeNull();
    expect(viewErrOf(view(false, [row(true)]), { broker: "webull", live: false })).not.toBeNull();
    expect(viewErrOf(view(false, [row(false, { state: "NEW", working: false })]), { broker: "webull", live: false })).not.toBeNull();
    expect(viewErrOf(view(false, [row(false, { state: "FILLED", working: false })]), { broker: "webull", live: false })).toBeNull();
    const a = (mode: string) => ({ id: 2, symbol: "ABC", side: "buy", limit_price: null, words: "BUY 1 ABC, MARKET, DAY, Alpaca LIVE", status: "sent", state: "new", working: true, mode });
    const av = (orders: any[]) => ok(fillView("alpaca", { on: true, mode: "live", orders, account: { key: "K" } }));
    expect(viewErrOf(av([a("live")]), { broker: "alpaca", live: true })).toBeNull();
    expect(viewErrOf(av([a("paper")]), { broker: "alpaca", live: true })).not.toBeNull();
  });

  it("a row whose fields and words say two things spoils the view", () => {
    const a = { id: 2, symbol: "ABC", side: "buy", limit_price: "1", words: "BUY 1 ABC, LIMIT 1, DAY, Alpaca paper", status: "sent", state: "new", working: true, mode: "paper" };
    const of = { broker: "alpaca" as const, live: false };
    const v = (o: any) => ok(fillView("alpaca", { on: true, mode: "paper", orders: [o], account: { key: "K" } }));
    expect(viewErrOf(v(a), of)).toBeNull();
    expect(viewErrOf(v({ ...a, side: "sell" }), of)).not.toBeNull();
    expect(viewErrOf(v({ ...a, symbol: "XYZ" }), of)).not.toBeNull();
    expect(viewErrOf(v({ ...a, limit_price: "2" }), of)).not.toBeNull();
    expect(viewErrOf(v({ ...a, words: "BUY 1 ABC, LIMIT 1, DAY, Alpaca LIVE" }), of)).not.toBeNull();
    expect(viewErrOf(v({ ...a, state: "filled" }), of)).not.toBeNull();
    expect(viewErrOf(v({ ...a, status: "sending", state: "sending", working: true }), of)).not.toBeNull();
    // A view that does not say whether it read whole, or when, is not one to act on.
    const { whole: _, ...unsaid } = fillView("alpaca", { on: true, mode: "paper", orders: [a], account: { key: "K" } });
    expect(viewErrOf(ok(unsaid), of)).not.toBeNull();
  });

  // Each row as the server's own route writes it: every field, its maker in `exit` and after its words.
  const sale = (mode: "paper" | "live", exit: "stop" | "target" | "sell_now", x: any = {}) => ({
    id: 12, mode, words: `SELL 100 RSTU, MARKET, DAY, Alpaca ${mode === "live" ? "LIVE" : "paper"} · by your ${{ stop: "stop", target: "target", sell_now: "Sell now" }[exit]}`,
    symbol: "RSTU", side: "sell", qty: "100", notional: null, order_type: "market", limit_price: null, status: "sent", state: "new", filled_qty: "0", filled_avg_price: null, answer: "accepted",
    working: true, session: "regular", account_key: null, created_at: "2026-01-02T15:00:00Z", answered_at: "2026-01-02T15:00:01Z", read_at: "2026-01-02T15:00:02Z", src: "row 12", exit, ...x,
  });
  it.each(["paper", "live"] as const)("%s: a sale made by a stop, a target or a Sell now is a whole order, working, filled or after hours", (mode) => {
    const of = { broker: "alpaca" as const, live: mode === "live" };
    const v = (...orders: any[]) => ok({ on: true, crypto_on: false, mode, account: { key: "K" }, positions: [], positions_fresh: true, orders, read_at: "2026-01-02T15:00:02Z", whole: true, snap_us: 1, exits: [] });
    const name = mode === "live" ? "LIVE" : "paper";
    for (const by of ["stop", "target", "sell_now"] as const) {
      expect(viewErrOf(v(sale(mode, by)), of)).toBeNull();
      expect(viewErrOf(v(sale(mode, by, { state: "filled", working: false, filled_qty: "100", filled_avg_price: "9.59" })), of)).toBeNull();
    }
    const late = { words: `SELL 100 RSTU, LIMIT 9.59, DAY, OVERNIGHT, Alpaca ${name} · by your stop`, order_type: "limit", limit_price: "9.59", session: "overnight" };
    expect(viewErrOf(v(sale(mode, "stop", late)), of)).toBeNull();
    // The rest of its words are still held to what its fields say, and only a sale has a maker.
    expect(viewErrOf(v(sale(mode, "stop", { ...late, limit_price: "9.60" })), of)).not.toBeNull();
    expect(viewErrOf(v(sale(mode, "stop", { symbol: "WXYZ" })), of)).not.toBeNull();
    expect(viewErrOf(v(sale(mode, "stop", { words: `SELL 100 RSTU, MARKET, DAY, Alpaca ${name} · by someone` })), of)).not.toBeNull();
    expect(viewErrOf(v(sale(mode, "stop", { side: "buy", words: `BUY 100 RSTU, MARKET, DAY, Alpaca ${name} · by your stop` })), of)).not.toBeNull();
  });

  it("Webull's list takes the same sales, and holds the rest of their words as strictly", () => {
    const of = { broker: "webull" as const, live: false };
    const sold = (x: any = {}) => ({ id: 12, account_id: "A1", live: false, symbol: "RSTU", side: "sell", qty: "100", order_type: "limit", limit_price: "9.59", words: "SELL 100 RSTU, LIMIT 9.59, DAY, Webull paper · by your stop", status: "sent", state: "SUBMITTED", filled_qty: "0", working: true, src: "row 12", exit: "stop", ...x });
    const v = (o: any) => ok(fillView("webull", { on: true, live: false, accounts: [{ account_id: "A1" }], account: { account_id: "A1" }, positions: [], positions_fresh: true, orders: [o] }));
    expect(viewErrOf(v(sold()), of)).toBeNull();
    expect(viewErrOf(v(sold({ symbol: "WXYZ" })), of)).not.toBeNull();
    expect(viewErrOf(v(sold({ words: "SELL 100 RSTU, LIMIT 9.59, DAY, Webull paper · by someone" })), of)).not.toBeNull();
    expect(viewErrOf(v(sold({ side: "buy", words: "BUY 100 RSTU, LIMIT 9.59, DAY, Webull paper · by your stop" })), of)).not.toBeNull();
  });

  it("a Preview's words never carry a sale's maker", () => {
    expect(wordsOf("SELL 100 RSTU, MARKET, DAY, Alpaca paper · by your stop")).toBeNull();
  });
});

describe("reads", () => {
  it("a slow read that fails after a later one answered is not applied; a read past its time says so", async () => {
    vi.useFakeTimers();
    const first = later();
    let n = 0;
    vi.stubGlobal("fetch", () => (++n === 1 ? first.p : Promise.resolve(new Response(JSON.stringify({ on: true }), { status: 200 }))));
    try {
      const reads = new Reads();
      const a = reads.get("/v");
      const b = await reads.get("/v");
      expect(b.newest).toBe(true);
      first.done(new Response(JSON.stringify({ error: "down" }), { status: 503 }));
      expect((await a).newest).toBe(false);
      n = 0;
      const c = reads.get("/v", 50);
      vi.advanceTimersByTime(60);
      const got = await c;
      expect(got.r.status).toBe(0);
      expect(got.newest).toBe(true);
    } finally {
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("a view's rows are replaced only by a view read later by the ticket; the right to act only by a newer broker read", async () => {
    const of = { broker: "alpaca" as const, live: false };
    const at = Date.now();
    const v = (snap: number, readAt: number, orders: any[] = []) =>
      fillView("alpaca", { on: true, mode: "paper", whole: true, positions: [], positions_fresh: true, account: { key: "KP" }, orders, snap_us: snap, read_at: new Date(readAt).toISOString() });
    const row = { id: 3, symbol: "ABC", words: "BUY 3 ABC LIMIT 1.00", status: "sent", working: true, mode: "paper" };
    let next: any = null;
    vi.stubGlobal("fetch", () => Promise.resolve(new Response(JSON.stringify(next), { status: 200 })));
    try {
      const feed = new ViewFeed(of, () => "/api/alpaca/ticket", () => {});
      next = v(at * 1000 + 2000, at, [row]);
      await feed.read();
      expect(feed.view.orders.length).toBe(1);
      expect(feed.fresh).toBe(true);
      next = v(at * 1000 + 1000, at + 1);
      await feed.read();
      expect(feed.view.orders.length).toBe(1);
      feed.revoke();
      next = v(at * 1000 + 3000, at);
      await feed.read();
      expect(feed.view.snap_us).toBe(at * 1000 + 3000);
      expect(feed.fresh).toBe(false);
      next = v(at * 1000 + 4000, at + 1);
      await feed.read();
      expect(feed.fresh).toBe(true);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("the browser's guarantees, each by its class", () => {
  it("a switch's answer is exactly a switch's: any other key or kind is not read as on or off", () => {
    expect(switchAnswer(ok({ on: true, set_at: null, src: "s" }))).toBe(true);
    expect(switchAnswer(ok({ on: false, set_at: "t", keys: true, working: 0, cap: 1, cap_default: 1, src: "s" }))).toBe(false);
    expect(switchAnswer(ok({ on: true, set_at: "t", keys: true, access: { state: "none" }, working: 2, cap: 1, cap_default: 1, src: "s" }))).toBe(true);
    for (const bad of [{ on: true, problem: "unreadable" }, { on: true, live: false, mode: "paper" }, { on: true, working: "1" }, { on: true, keys: "yes" }, { on: true, access: [] }])
      expect(switchAnswer(ok(bad))).toBeNull();
  });

  it("a switch read that fails ends what every owner on the page holds; one read off ends only that ticket's", async () => {
    const ended: string[] = [];
    vi.stubGlobal("fetch", (_p: string, i: any) => {
      ended.push(JSON.parse(i.body).ref);
      return Promise.resolve(new Response(JSON.stringify({ ok: true, words: ENDED_WORDS }), { status: 200 }));
    });
    try {
      const own = (broker: "alpaca" | "webull") => {
        const o = new Owner({ alive: () => true, serves: () => ({ broker, live: true }) });
        o.keep({ api: "/a", ref: `${broker}-r`, until: Date.now() + 60_000, gen: o.now } as any);
        return o;
      };
      const [a, w] = [own("alpaca"), own("webull")];
      switchRead("alpaca", true, false);
      await Promise.resolve();
      expect(ended).toEqual(["alpaca-r"]);
      a.keep({ api: "/a", ref: "alpaca-2", until: Date.now() + 60_000, gen: a.now } as any);
      switchRead("alpaca", true, null);
      await Promise.resolve();
      expect(ended.sort()).toEqual(["alpaca-2", "alpaca-r", "webull-r"]);
      void a.kill();
      void w.kill();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("an edit in an owner's fields, or its form hidden, posts nothing it asked before", () => {
    const posted: string[] = [];
    vi.stubGlobal("fetch", (p: string) => {
      posted.push(p);
      return new Promise(() => {});
    });
    try {
      const form = document.createElement("form");
      const input = document.createElement("input");
      form.append(input);
      document.body.append(form);
      const o = new Owner({ alive: () => form.isConnected });
      o.edits(form, () => [form]);
      const req = { gen: o.now, api: "/api/alpaca", body: {} } as any;
      input.dispatchEvent(new Event("input", { bubbles: true }));
      expect(o.preview(req, () => true)).toBeNull();
      const again = { ...req, gen: o.now };
      form.hidden = true;
      expect(o.preview(again, () => true)).toBeNull();
      form.hidden = false;
      expect(o.preview({ ...req, gen: o.now }, () => true)).not.toBeNull();
      expect(posted).toEqual(["/api/alpaca/preview"]);
      void o.kill();
      form.remove();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("a Send's answer: only the found read-back is sent; a kept state or a refusal saying it went is may be out", () => {
    const send = (d: any, status = 200) => sendAnswer(ok(d, status), "alpaca", false);
    expect(send({ error: "This Preview was used once already: nothing is sent again (now sent): look at the order.", ref_state: "sent" }, 400).kind).toBe("unclear");
    expect(send({ error: "Order accepted.", not_sent: true }, 400).kind).toBe("unclear");
    expect(send({ ok: true, status: "sent", words: "The answer was not clear (timeout); read back by its client_order_id: nothing found yet." }).kind).toBe("unclear");
    expect(send({ ok: true, status: "sent", words: "The answer was not clear (timeout); read back by its client_order_id: at Alpaca, new." }).kind).toBe("sent");
    expect(send({ error: "Alpaca paper trading is off. Nothing was sent.", not_sent: true }, 400)).toEqual({ kind: "refused", words: "Alpaca paper trading is off. Nothing was sent." });
    expect(cancelAnswer(ok({ ok: true, words: ENDED_WORDS })).textContent).toBe(CANCEL_LOST);
  });

  it("a coin is held as a coin: its terms say crypto, its dollars or percent are coins, its words say its CRYPTO time in force", () => {
    const asked = { symbol: "BTC/USD", side: "buy", order_type: "market", notional: "10", asset: "crypto" };
    const t = { side: "buy", symbol: "BTC/USD", qty: "0.0001", notional: null, order_type: "market", limit_price: null, session: "regular", asset: "crypto" };
    expect(termsFit(t, asked, "alpaca")).toBe(true);
    expect(termsFit({ ...t, qty: null, notional: "10" }, asked, "alpaca")).toBe(false);
    expect(termsFit({ ...t, qty: "0" }, asked, "alpaca")).toBe(false);
    const { asset: _, ...stockTerms } = t;
    expect(termsFit(stockTerms, asked, "alpaca")).toBe(false);
    const { asset: __, ...stockAsked } = asked;
    expect(termsFit(t, stockAsked, "alpaca")).toBe(false);
    expect(termsFit({ ...t, asset: "stock" }, asked, "alpaca")).toBe(false);
    const coins = { ...asked, notional: undefined, qty: "0.0001" };
    expect(termsFit(t, coins, "webull")).toBe(true);
    expect(termsFit({ ...t, qty: "0.0002" }, coins, "webull")).toBe(false);
    expect(wordsSay("BUY 0.0001 BTC/USD, MARKET, IOC CRYPTO, Alpaca paper", t, "alpaca", false)).toBe(true);
    expect(wordsSay("BUY 0.0001 BTC/USD, MARKET, IOC CRYPTO, Alpaca LIVE", t, "alpaca", true)).toBe(true);
    expect(wordsSay("BUY 0.0001 BTC/USD, MARKET, DAY, Alpaca paper", t, "alpaca", false)).toBe(false);
    expect(wordsSay("BUY 0.0001 BTC/USD, MARKET, IOC CRYPTO, Alpaca paper", stockTerms, "alpaca", false)).toBe(false);
    const limit = { ...t, symbol: "BTCUSD", order_type: "limit", limit_price: "50000" };
    expect(wordsSay("BUY 0.0001 BTCUSD, LIMIT 50000, DAY CRYPTO, Webull LIVE", limit, "webull", true)).toBe(true);
    expect(wordsSay("BUY 0.0001 BTCUSD, LIMIT 50000, GTC CRYPTO, Webull paper", limit, "webull", false)).toBe(true);
  });

  it("a percent MARKET BUY is held only as its ticket makes it: Alpaca dollars, Webull shares", () => {
    const asked = { symbol: "ABC", side: "buy", order_type: "market", percent: "10" };
    const t = { side: "buy", symbol: "ABC", qty: null, notional: "50", order_type: "market", limit_price: null, session: "regular" };
    expect(termsFit(t, asked, "alpaca")).toBe(true);
    expect(termsFit(t, asked, "webull")).toBe(false);
    expect(termsFit({ ...t, qty: "3", notional: null }, asked, "webull")).toBe(true);
  });

  it("a quote is a price only real-time, dated, and young counted from when it was asked; never its last trade", () => {
    const now = Date.now();
    const q = (a: any) => ok({ symbol: "ABC", realtime: true, age_s: 0, bid: 9.9, ask: 10, last: 9, ...a });
    expect(freshOf(q({}), "ABC", now).problem).toBeUndefined();
    expect(freshOf(q({ realtime: undefined }), "ABC", now).problem).toBe("not said to be real-time");
    expect(freshOf(q({ age_s: 5 }), "ABC", now).problem).toBe("5 s old");
    // Asked 3 seconds ago, 2 seconds old by Schwab: past 6 with the second added.
    const old = freshOf(q({ age_s: 2 }), "ABC", now - 3000);
    expect(old.problem).toBe("2 s old");
    expect((old as any).old.ask).toBe(10);
    expect(sidePrice({ last: 9 }, "buy")).toBeNull();
    expect(sidePrice({ ask: 10, bid: 9.9 }, "sell")).toBe(9.9);
  });

  it("a view: an older snapshot or an older broker read takes the right to act away; the rows stay", async () => {
    const of = { broker: "alpaca" as const, live: false };
    const at = Date.now();
    const v = (snap: number, readAt: number, extra: any = {}) =>
      fillView("alpaca", { on: true, mode: "paper", whole: true, positions: [], positions_fresh: true, account: { key: "KP" }, orders: [], snap_us: snap, read_at: new Date(readAt).toISOString(), ...extra });
    let next: any = null;
    vi.stubGlobal("fetch", () => Promise.resolve(new Response(JSON.stringify(next), { status: 200 })));
    try {
      const feed = new ViewFeed(of, () => "/api/alpaca/ticket", () => {});
      next = v(at * 1000, at);
      await feed.read();
      expect(feed.fresh).toBe(true);
      next = v(at * 1000 - 1, at + 1);
      await feed.read();
      expect(feed.fresh).toBe(false);
      expect(feed.err).toContain("older");
      expect(feed.view.snap_us).toBe(at * 1000);
      next = v(at * 1000 + 10, at - 5000);
      await feed.read();
      expect(feed.err).toBeNull();
      expect(feed.fresh).toBe(false);
      // A new feed of the same account takes nothing older than the rows kept.
      const again = new ViewFeed(of, () => "/api/alpaca/ticket", () => {});
      again.floor(feed.view);
      next = v(at * 1000 + 5, at + 2);
      await again.read();
      expect(again.view).toBeNull();
      // Another start of the service begins anew.
      next = v(5, at + 3, { boot: "b2" });
      await again.read();
      expect(again.view.snap_us).toBe(5);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("a view's rows: a sale or a Webull row in dollars, a sent row with a program state, a position with no count, is not a view", () => {
    const wof = { broker: "webull" as const, live: true };
    const row = { id: 7, symbol: "ABC", side: "sell", limit_price: null, words: "SELL $200.00 of ABC, MARKET, DAY, Webull LIVE", status: "sent", state: "SUBMITTED", working: true, account_id: "WL", live: true, src: "t" };
    const view = (orders: any[], positions: any[] = []) => ok({ on: true, live: true, whole: true, snap_us: 1, positions, positions_fresh: true, orders });
    expect(viewErrOf(view([row]), wof)).not.toBeNull();
    const shares = { ...row, words: "SELL 2 ABC, MARKET, DAY, Webull LIVE" };
    expect(viewErrOf(view([shares]), wof)).toBeNull();
    expect(viewErrOf(view([{ ...shares, state: "refused" }]), wof)).not.toBeNull();
    expect(viewErrOf(view([shares], [{ symbol: "ABC" }]), wof)).not.toBeNull();
    expect(viewErrOf(view([shares], [{ symbol: "ABC", qty: "2", free: "2" }]), wof)).toBeNull();
  });
});

function later<T = any>() {
  let done!: (v: T) => void;
  const p = new Promise<T>((r) => (done = r));
  return { p, done };
}
