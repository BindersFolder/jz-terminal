import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_CONFIG, handleGlobalHotkey, saveHotkeyConfig } from "../src/hotkeys";
import { schwabTicketPage, schwabTradingPanel, ticketOf, countdown, schwabTicketPath, instrumentView, journalView, acctWords } from "../src/pages/schwabticket";
import { schwabLimits } from "../src/pages/limits";

const said: [string, string][] = [];
vi.mock("../src/notices", async (real) => ({ ...(await real<object>()), say: (key: string, words: string) => void said.push([key, words]) }));

const VIEW = {
  signed_in: true,
  accounts: [
    { key: "a1", masked: "…222" },
    { key: "a2", masked: "…444" },
  ],
  account: { key: "a1", masked: "…222" },
  positions: [{ symbol: "GLDM", shown: "GLDM", asset: "EQUITY", long: 10, short: 0, average: 70.1, last: 71.5, net_change: 0.2 }],
  working: [{ id: "987654321", status: "WORKING", instruction: "BUY", quantity: 1, shown: "SPY", order_type: "LIMIT", price: 400, filled: 0, duration: "DAY", cancelable: true }],
  today: [],
  limits: { per_order_cents: 50000, per_day: 10, far_pct: 5 },
  today_count: 0,
  regular: true,
  phase: "regular",
  day: "2026-12-01",
  drafts: [],
  confirm_left: null,
  src: { positions: "made-up positions", orders: "made-up orders", quote: "made-up quote" },
  instrument: {
    symbol: "SPY   261218C00600000",
    shown: "SPY 261218C00600000",
    option: { underlying: "SPY", expiration: "2026-12-18", days: 17, strike: 600, put_call: "CALL" },
    held: { long: 0, short: 0, working_sell: 0, free: 0 },
    quote: { bid: 6.4, ask: 6.5, last: 6.45, quote_at: "2026-12-01T15:52:03Z", quote_time: Date.parse("2026-12-01T15:52:03Z"), age_s: 3, realtime: true },
  },
};

const PREVIEW = {
  ok: true,
  preview: { confirm: "C1", what: "BUY TO OPEN 1 contract of SPY 2026-12-18 600 CALL (1 contract = 100 shares), LIMIT 6.45, day", account: "…222", order_value: 645, terminal_value: 645, commission: 0.65, fees: 0.02, projected_buying_power: 9000, warns: ["A made-up warning"], rejects: [], reviews: [], alerts: [], accepts: [] },
  notes: [],
  confirm_for: 60,
  src: "made-up preview",
};

function server(answers: Record<string, any> = {}) {
  const calls: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    calls.push({ method, path, body: init.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(answers).find((k) => path.startsWith(k));
    const data = key ? answers[key] : path.startsWith("/api/schwab/ticket?") || path === "/api/schwab/ticket" ? VIEW : { ok: true };
    return new Response(JSON.stringify(typeof data === "function" ? data() : data), { status: 200 });
  });
  return calls;
}

async function mount(url: string, picked: string | null = "a1") {
  if (picked) localStorage.setItem("schwab.account", picked);
  history.replaceState(null, "", url);
  const root = document.createElement("div");
  document.body.append(root);
  await schwabTicketPage(root);
  return root;
}

const flush = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  localStorage.clear();
});

describe("the Schwab ticket", () => {
  it("builds the ticket from the form, or says why not", () => {
    const base = { symbol: "spy", option: false, side: "BUY", quantity: "2", order_type: "LIMIT", limit: "400.5", duration: "GTC" };
    expect(ticketOf(base)).toEqual({ symbol: "SPY", option: false, side: "BUY", quantity: 2, order_type: "LIMIT", limit: "400.5", duration: "GTC" });
    expect(ticketOf({ ...base, order_type: "MARKET" })).toEqual({ symbol: "SPY", option: false, side: "BUY", quantity: 2, order_type: "MARKET", duration: "GTC" });
    expect(ticketOf({ ...base, symbol: "SPY   261218C00600000", option: true, quantity: "1.5" })).toContain("whole number");
    expect(ticketOf({ ...base, limit: "" })).toContain("limit price");
    expect((ticketOf({ ...base, symbol: "SPY   261218C00600000", option: true, order_type: "MARKET", limit: "6.45" }) as any).order_type).toBe("LIMIT");
    expect(countdown(57.2)).toBe("Confirm at SCHWAB · 58 s");
    expect(schwabTicketPath("SELL", "GLDM")).toBe("/schwab-ticket?symbol=GLDM&side=SELL");
  });

  it("says SCHWAB · LIVE · REAL MONEY, the account, the option in full, what is held and the live quote", async () => {
    server();
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    const t = root.textContent ?? "";
    expect(t).toContain("SCHWAB · LIVE · REAL MONEY · …222");
    expect(t).toContain("SPY 2026-12-18 600 CALL");
    expect(t).toContain("1 contract = 100 shares");
    expect(t).toContain("Held: 0 contracts");
    expect(t).toContain("SCHWAB · REAL-TIME");
    expect(t).toContain("SCHWAB · REAL-TIME · 10:52:03");
    expect(t).not.toContain("NOT LIVE");
    expect(t).toContain("BUY TO OPEN");
    expect(t).toContain("SELL TO CLOSE");
    expect([...root.querySelectorAll(".sw-acct-sel option")].map((o) => o.textContent)).toEqual(["…222", "…444"]);
    expect(root.querySelector(".sw-acct")!.textContent).toMatch(/^Account/);
    expect((root.querySelector('select[name="order_type"] option[value="MARKET"]') as HTMLOptionElement).disabled).toBe(true);
    expect(t).toContain("Working orders");
    expect(t).toContain("Positions");
  });

  it("Preview shows Schwab's words; Confirm counts down and sends the same ticket with the confirmation once", async () => {
    const calls = server({ "/api/schwab/ticket/preview": PREVIEW, "/api/schwab/ticket/confirm": { ok: true, placed: { status: "placed", order_id: "5", read: { status: "WORKING" } } } });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "6.45";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    expect(root.textContent).toContain("A made-up warning");
    expect(root.textContent).toContain("Schwab's value$645.00");
    expect(root.textContent).toContain("Price × 100 × contracts$645.00");
    const confirm =[...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm at SCHWAB ·")) as HTMLButtonElement;
    expect(confirm.disabled).toBe(false);
    confirm.click();
    await flush();
    await flush();
    const sent = calls.filter((c) => c.path === "/api/schwab/ticket/confirm");
    expect(sent.length).toBe(1);
    const previewed = calls.find((c) => c.path === "/api/schwab/ticket/preview")!.body;
    expect(sent[0].body).toEqual({ account: "a1", ticket: previewed.ticket, confirm: "C1" });
    expect(root.textContent).toContain("Sent: order 5, read back WORKING.");
    expect(confirm.disabled).toBe(true);
  });

  it("a Confirm held by the pace before anything was sent keeps its countdown and can be tapped again", async () => {
    const calls = server({
      "/api/schwab/ticket/preview": PREVIEW,
      "/api/schwab/ticket/confirm": { ok: false, refused: "not sent: positions not read: 18 of the ticket's own 18 Schwab requests in the last minute. Your Confirm still holds for 41 s: tap it again shortly.", confirm_left: 41 },
    });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "6.45";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    const confirm = [...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm")) as HTMLButtonElement;
    confirm.click();
    await flush();
    await flush();
    expect(root.textContent).toContain("Your Confirm still holds for 41 s");
    expect(confirm.disabled).toBe(false);
    expect(confirm.textContent).toMatch(/· 4[01] s$/);
    confirm.click();
    await flush();
    await flush();
    const sent = calls.filter((c) => c.path === "/api/schwab/ticket/confirm");
    expect(sent.length).toBe(2);
    expect(sent[1].body.confirm).toBe("C1");
  });

  it("a buy past the Limits page's numbers is one amber line and Confirm still sends", async () => {
    const said = "Limits page: about $645.00 is over $500.00 an order.";
    server({ "/api/schwab/ticket/preview": { ...PREVIEW, limit_note: said } });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "6.45";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    expect([...root.querySelectorAll(".note.warn")].filter((n) => n.textContent === said)).toHaveLength(1);
    expect(([...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm at SCHWAB ·")) as HTMLButtonElement).disabled).toBe(false);
  });

  it("an option's own value is always shown; with no value from Schwab it says so and Confirm still holds", async () => {
    const none = { ...PREVIEW, preview: { ...PREVIEW.preview, order_value: null, value_note: "Schwab gave no value: the terminal's price × 100 × contracts is used" } };
    server({ "/api/schwab/ticket/preview": none });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "6.45";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    const t = root.textContent ?? "";
    expect(t).toContain("Price × 100 × contracts$645.00");
    expect(t).toContain("Schwab's valueSchwab gave no value");
    expect(t).toContain("the terminal's price × 100 × contracts is used");
    expect(([...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm at SCHWAB ·")) as HTMLButtonElement).disabled).toBe(false);
  });

  it("a stock's fraction goes as its digits, worked out in ten-thousandths; whole numbers as before", () => {
    const base = { symbol: "snow", option: false, side: "BUY", quantity: "0.5", order_type: "LIMIT", limit: "120", duration: "DAY" };
    const q = (quantity: string, option = false) => {
      const t = ticketOf({ ...base, quantity, option, symbol: option ? "SPY   261218C00600000" : "snow" });
      return typeof t === "string" ? t : t.quantity;
    };
    expect(q("0.5")).toBe("0.5");
    expect(q("0.50")).toBe("0.5");
    expect(q(".5")).toBe("0.5");
    expect(q("1.25")).toBe("1.25");
    expect(q("0.0771")).toBe("0.0771");
    expect(q("0.0001")).toBe("0.0001");
    expect(q("99999.9999")).toBe("99999.9999");
    expect(q("1.0")).toBe(1);
    expect(q("2")).toBe(2);
    expect(q("0.12345")).toBe("Shares: 0.0001 to 100,000, up to 4 decimals.");
    expect(q("100000.5")).toBe("Shares: 0.0001 to 100,000, up to 4 decimals.");
    expect(q("abc")).toBe("Shares: 0.0001 to 100,000, up to 4 decimals.");
    expect(q("0")).toBe("Shares: a whole number, 1 or more.");
    expect(q("100001")).toBe("Shares: a whole number, 1 or more.");
    expect(q("0.5", true)).toBe("Contracts: a whole number, 1 or more.");
    expect(q("3", true)).toBe(3);
  });

  it("a fractional preview shows Schwab's answer with its line, no Confirm, and says why", async () => {
    const only = "Fractions can be previewed only for now: this test shows whether Schwab takes them from a program.";
    const fill = "A preview that passes does not prove an order would fill.";
    const calls = server({
      "/api/schwab/ticket/preview": {
        ok: true,
        preview: { confirm: null, what: "BUY 0.5 share of SPY, LIMIT 400.00, day", account: "…222", order_value: 200, terminal_value: 200, commission: 0, fees: 0.01, warns: ["A made-up warning"], rejects: [], reviews: [], alerts: [], accepts: [], preview_only: only, fill_note: fill },
        notes: [],
        value_cents: 20000,
        src: "made-up preview",
      },
    });
    const root = await mount("/schwab-ticket?symbol=SPY");
    const qty = root.querySelector('input[name="quantity"]') as HTMLInputElement;
    expect([qty.min, qty.step, qty.inputMode]).toEqual(["0.0001", "0.0001", "decimal"]);
    qty.value = "0.5";
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "400";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    const sent = calls.find((c) => c.path === "/api/schwab/ticket/preview")!.body;
    expect(sent.ticket.quantity).toBe("0.5");
    const t = root.textContent ?? "";
    expect(t).toContain("BUY 0.5 share of SPY, LIMIT 400.00, day");
    expect(t).toContain("A made-up warning");
    expect(t).toContain(fill);
    expect(t).toContain(only);
    expect(t).not.toContain("cannot be confirmed");
    const confirm = [...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm at SCHWAB")) as HTMLButtonElement;
    expect(confirm.hidden).toBe(true);
    expect(confirm.disabled).toBe(true);
    confirm.click();
    await flush();
    expect(calls.some((c) => c.path === "/api/schwab/ticket/confirm")).toBe(false);
  });

  it("a fraction switches the type to MARKET by itself, locked and said in one line; whole shares free it again", async () => {
    server();
    const root = await mount("/schwab-ticket?symbol=SPY");
    const form = root.querySelector("form") as HTMLFormElement;
    const qty = root.querySelector('input[name="quantity"]') as HTMLInputElement;
    const type = root.querySelector('select[name="order_type"]') as HTMLSelectElement;
    const line = root.querySelector(".sw-frac") as HTMLElement;
    expect(type.value).toBe("LIMIT");
    expect(line.hidden).toBe(true);
    qty.value = "0.5";
    qty.dispatchEvent(new Event("input", { bubbles: true }));
    expect(type.value).toBe("MARKET");
    expect(type.disabled).toBe(true);
    expect(line.hidden).toBe(false);
    expect(line.textContent).toBe("Schwab takes fractions only as MARKET orders.");
    expect((root.querySelector('input[name="limit"]')!.closest("label") as HTMLElement).hidden).toBe(true);
    qty.value = "2";
    qty.dispatchEvent(new Event("input", { bubbles: true }));
    expect(type.disabled).toBe(false);
    expect(line.hidden).toBe(true);
    type.value = "LIMIT";
    form.dispatchEvent(new Event("input"));
    expect(type.value).toBe("LIMIT");
  });

  it("whole shares after a fraction put LIMIT back by itself, unlocked, with no line; a MARKET chosen with whole shares stays", async () => {
    server();
    const root = await mount("/schwab-ticket?symbol=SPY");
    const form = root.querySelector("form") as HTMLFormElement;
    const qty = root.querySelector('input[name="quantity"]') as HTMLInputElement;
    const type = root.querySelector('select[name="order_type"]') as HTMLSelectElement;
    const line = root.querySelector(".sw-frac") as HTMLElement;
    const typed = (v: string) => {
      qty.value = v;
      qty.dispatchEvent(new Event("input", { bubbles: true }));
    };
    typed("0.25");
    expect(type.value).toBe("MARKET");
    const notes = root.querySelectorAll(".note").length;
    typed("3");
    expect(type.value).toBe("LIMIT");
    expect(type.disabled).toBe(false);
    expect(line.hidden).toBe(true);
    expect((root.querySelector('input[name="limit"]')!.closest("label") as HTMLElement).hidden).toBe(false);
    expect(root.querySelectorAll(".note").length).toBe(notes);
    type.value = "MARKET";
    form.dispatchEvent(new Event("input"));
    typed("4");
    expect(type.value).toBe("MARKET");
  });

  it("an ASKJ draft of whole shares at MARKET filled in right after a typed fraction stays MARKET", async () => {
    const draft = { id: "d1", option: false, symbol: "SPY", side: "BUY", quantity: 3, order_type: "MARKET", limit_price: null, duration: "DAY", note: null };
    server({ "/api/schwab/ticket?": { ...VIEW, drafts: [draft] } });
    const root = await mount("/schwab-ticket?symbol=SPY");
    await flush();
    const qty = root.querySelector('input[name="quantity"]') as HTMLInputElement;
    const type = root.querySelector('select[name="order_type"]') as HTMLSelectElement;
    qty.value = "0.25";
    qty.dispatchEvent(new Event("input", { bubbles: true }));
    expect(type.value).toBe("MARKET");
    const fill = [...root.querySelectorAll("button")].find((b) => b.textContent === "Fill ticket") as HTMLButtonElement;
    fill.click();
    expect(qty.value).toBe("3");
    expect(type.value).toBe("MARKET");
    expect(type.disabled).toBe(false);
    expect((root.querySelector(".sw-frac") as HTMLElement).hidden).toBe(true);
    expect((root.querySelector('input[name="limit"]')!.closest("label") as HTMLElement).hidden).toBe(true);
  });

  it("any change to the form takes Confirm away and tells the server", async () => {
    const calls = server({ "/api/schwab/ticket/preview": PREVIEW });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "6.45";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    const q = root.querySelector('input[name="quantity"]') as HTMLInputElement;
    q.value = "2";
    q.dispatchEvent(new Event("input", { bubbles: true }));
    const confirm = [...root.querySelectorAll("button")].find((b) => b.textContent === "Confirm at SCHWAB") as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);
    expect(calls.some((c) => c.path === "/api/schwab/ticket/end")).toBe(true);
  });

  it("asks before a limit far through the market, and an unclear answer says check before you try again", async () => {
    let n = 0;
    server({
      "/api/schwab/ticket/preview": () => (n++ === 0 ? { ok: false, ask_sure: "Your buy limit 7.00 is 7.7% above the ask 6.50. Are you sure?" } : PREVIEW),
      "/api/schwab/ticket/confirm": { ok: false, placed: { status: "unclear", words: "answer not clear: check before you try again. No matching order was found.", found: [] } },
    });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "7";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    expect(root.textContent).toContain("Are you sure?");
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Yes, preview") as HTMLButtonElement).click();
    await flush();
    await flush();
    ([...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm at SCHWAB ·")) as HTMLButtonElement).click();
    await flush();
    await flush();
    expect(root.textContent).toContain("answer not clear: check before you try again");
  });

  it("a Confirm with no answer, or a send left unclear, says the order may be out and where to look", async () => {
    const unclear = [{ kind: "place", account: "…222", what: "BUY 1 share of SPY, LIMIT 400.00, day", at: "10:00:05 am New York", order_id: null, state: null }];
    server({
      "/api/schwab/ticket/preview": PREVIEW,
      "/api/schwab/ticket?": { ...VIEW, unclear },
      "/api/schwab/ticket/confirm": () => {
        throw new TypeError("network");
      },
    });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    const red = root.querySelector('[role="alert"] .note.bad');
    expect(red?.textContent).toContain("BUY 1 share of SPY");
    expect(red?.textContent).toContain("Look at Working orders here and in Schwab's own app");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "6.45";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    ([...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm at SCHWAB ·")) as HTMLButtonElement).click();
    await flush();
    await flush();
    expect(root.textContent).toContain("Answer not clear: the order may be out.");
    expect(root.textContent).not.toContain("Is the trading service running?");
  });

  it("an unclear send with nothing found offers the release after five minutes, with one more tap", async () => {
    const early = [{ id: 7, kind: "place", account: "…222", what: "BUY 1 share of SPY", at: "10:00:05 am New York", order_id: null, state: null, releasable: false, release_from: "10:05:05 am New York" }];
    server({ "/api/schwab/ticket?": { ...VIEW, unclear: early } });
    let root = await mount("/schwab-ticket?symbol=SPY");
    expect(root.textContent).toContain("From 10:05:05 am New York you may release it if it is not at Schwab.");
    expect(root.textContent).not.toContain("I looked: it is not at Schwab");
    document.body.replaceChildren();
    const ready = [{ ...early[0], releasable: true }];
    const calls = server({
      "/api/schwab/ticket?": { ...VIEW, unclear: ready },
      "/api/schwab/ticket/release": { ok: true, released: "BUY 1 share of SPY (sent at 10:00:05 am New York, answer not clear): you looked and it is not at Schwab." },
    });
    root = await mount("/schwab-ticket?symbol=SPY");
    const button = (text: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === text) as HTMLButtonElement;
    button("I looked: it is not at Schwab").click();
    expect(root.textContent).toContain("Release BUY 1 share of SPY? Only if Schwab's own app shows no such order.");
    expect(calls.filter((c) => c.path === "/api/schwab/ticket/release").length).toBe(0);
    button("Yes, release it").click();
    await flush();
    await flush();
    const sent = calls.filter((c) => c.path === "/api/schwab/ticket/release");
    expect(sent.map((c) => c.body)).toEqual([{ id: 7 }]);
    expect(root.textContent).toContain("Released: BUY 1 share of SPY");
  });

  it("says Not sent only for an order known not to have gone; a refusal in Schwab's words as read", async () => {
    let answer: any = { ok: false, placed: { status: "refused", words: "Schwab refused it (Schwab answered 400: bad). The account's orders were read after it: no order like it." } };
    server({ "/api/schwab/ticket/preview": PREVIEW, "/api/schwab/ticket/confirm": () => answer });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    const go = async () => {
      (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "6.45";
      (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
      await flush();
      await flush();
      ([...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Confirm at SCHWAB ·")) as HTMLButtonElement).click();
      await flush();
      await flush();
    };
    await go();
    expect(root.textContent).toContain("Schwab refused it (Schwab answered 400");
    expect(root.textContent).not.toContain("Not sent");
    answer = { ok: false, placed: { status: "not_sent", words: "no connection to Schwab" } };
    await go();
    expect(root.textContent).toContain("Not sent: no connection to Schwab");
    answer = { ok: false, placed: { status: "not_sent", words: "ran out", ran_out_at: "2026-12-01T15:01:02Z" } };
    await go();
    expect(root.textContent).toContain("the 60 seconds ran out at 10:01:02 AM New York, before the send began");
  });

  it("an old or delayed quote is said with its date and age, and what it means for a market order", async () => {
    const yesterday = Date.parse("2026-11-30T20:59:00Z");
    const old = { ...VIEW.instrument.quote, quote_time: yesterday, age_s: 68000, realtime: true };
    server({ "/api/schwab/ticket?": { ...VIEW, instrument: { ...VIEW.instrument, option: null, symbol: "SPY", shown: "SPY", quote: old } } });
    let root = await mount("/schwab-ticket?symbol=SPY");
    let t = root.textContent ?? "";
    expect(t).toContain("19 H OLD");
    expect(t).toContain("Mon Nov 30 15:59:00");
    expect(t).toContain("not this moment's prices: a market order may fill elsewhere");
    expect([...root.querySelectorAll(".warn")].some((x) => /19 H OLD.*a market order may fill elsewhere/.test(x.textContent!))).toBe(true);
    document.body.replaceChildren();
    server({ "/api/schwab/ticket?": { ...VIEW, instrument: { ...VIEW.instrument, option: null, symbol: "SPY", shown: "SPY", quote: { ...old, quote_time: VIEW.instrument.quote.quote_time, age_s: 2, realtime: false } } } });
    root = await mount("/schwab-ticket?symbol=SPY");
    t = root.textContent ?? "";
    expect(t).toContain("SCHWAB · DELAYED");
    expect(t).toContain("not this moment's prices: a market order may fill elsewhere");
  });

  it("the order column says it by a market order alone, where it can be seen, and only while it is so", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const fresh = VIEW.instrument.quote;
    let quote: any = fresh;
    server({ "/api/schwab/ticket?": () => ({ ...VIEW, instrument: { ...VIEW.instrument, option: null, symbol: "SPY", shown: "SPY", quote } }) });
    history.replaceState(null, "", "/?symbol=SPY");
    const root = document.createElement("div");
    document.body.append(root);
    await schwabTicketPage(root, { compact: true });
    // What is behind the "⋯" is not seen.
    const seen = () => [...root.querySelectorAll<HTMLElement>(".sw-form p.warn")].filter((x) => !x.closest(".fold-pop, [hidden]")).map((x) => x.textContent!);
    const type = root.querySelector('select[name="order_type"]') as HTMLSelectElement;
    const pick = (v: string) => {
      type.value = v;
      type.dispatchEvent(new Event("input", { bubbles: true }));
    };
    const read = async (q: any) => {
      quote = q;
      vi.advanceTimersByTime(60_000);
      await flush();
      await flush();
    };
    pick("MARKET");
    expect(seen()).toEqual([]);
    // The same quote, grown old.
    await read({ ...fresh, age_s: 200 });
    expect(seen()).toHaveLength(1);
    expect(seen()[0]).toMatch(/OLD.*not this moment's prices: a market order may fill elsewhere/);
    pick("LIMIT");
    expect(seen()).toEqual([]);
    pick("MARKET");
    await read({ ...fresh, realtime: false });
    expect(seen()[0]).toContain("DELAYED");
    await read(fresh);
    expect(seen()).toEqual([]);
  });

  it("shows the journal under the ticket, every step with its time", async () => {
    const journal = [
      { id: 2, at: "10:00:05 am New York", kind: "place", account: "…222", what: "BUY 1 share of SPY", status: "unclear", answered: false, http: null, order_id: null, state: null, answer: null },
      { id: 1, at: "10:00:01 am New York", kind: "preview", account: "…222", what: "BUY 1 share of SPY", status: "ok", answered: true, http: 200, order_id: null, state: null, answer: "previewed" },
    ];
    server({ "/api/schwab/ticket?": { ...VIEW, journal, watched: { times: 40, last: "10:41:02 am New York" } } });
    const root = await mount("/schwab-ticket?symbol=SPY");
    const t = root.textContent ?? "";
    expect(t).toContain("Journal");
    expect(t).toContain("TIME (NEW YORK)");
    expect(t).toContain("10:00:05 am");
    expect(t).not.toContain("10:00:05 am New York");
    expect(t).toContain("No answer yet");
    expect(t).toContain("OKpreviewed");
    expect(t).not.toContain("ok 200");
    const ok = [...root.querySelectorAll(".sw-step strong")].find((x) => x.textContent === "OK") as HTMLElement;
    expect(ok.className).toBe("good");
    expect(ok.parentElement!.title).toContain("200");
    expect(t).toContain("Watched 40 times for an unclear send, last at 10:41:02 am.");
  });

  it("SCHWAB TRADING: off says so on the ticket; on needs the password, off is one tap", async () => {
    let on = false;
    const calls = server({
      "/api/schwab/ticket?": () => ({ ...VIEW, trading_on: on }),
      "/api/schwab/ticket/trading": () => ({ on }),
    });
    const root = await mount("/schwab-ticket?symbol=SPY");
    expect(root.textContent).toContain("SCHWAB · LIVE · REAL MONEY");
    expect(root.textContent).toContain("Schwab trading is off");
    const p = schwabTradingPanel();
    document.body.append(p);
    await flush();
    await flush();
    expect(p.textContent).toContain("Off:");
    (p.querySelector('input[type="password"]') as HTMLInputElement).value = "pw";
    on = true;
    ([...p.querySelectorAll("button")].find((b) => b.textContent === "Turn on") as HTMLButtonElement).click();
    await flush();
    await flush();
    const turnOn = calls.find((c) => c.path === "/api/schwab/ticket/trading" && c.method === "POST")!;
    expect(turnOn.body).toEqual({ on: true, password: "pw" });
    expect((p.querySelector('input[type="password"]') as HTMLInputElement | null)?.value ?? "").toBe("");
    await flush();
    on = false;
    (p.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await flush();
    const offs = calls.filter((c) => c.path === "/api/schwab/ticket/trading" && c.method === "POST");
    expect(offs[1].body).toEqual({ on: false });
  });

  it("on a phone the red band stays in view, Confirm says SCHWAB, and the page is named REAL", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    const band = css.match(/\.ot-band \{([^}]*)\}/)![1];
    expect(band).toContain("position: sticky");
    expect(band).toContain("top: 0");
    for (const wrap of [/^\.ot \{([^}]*)\}/m, /^main \{([^}]*)\}/m, /^main\.pg \{([^}]*)\}/m, /^#app \{([^}]*)\}/m])
      expect(css.match(wrap)?.[1] ?? "").not.toContain("overflow");
    expect(css).toMatch(/nav\.fkeys \.fkey\.real \{[^}]*background: var\(--red\)/);
    server({ "/api/schwab/ticket/preview": PREVIEW });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    expect([...root.querySelectorAll("button")].some((b) => b.textContent === "Confirm at SCHWAB")).toBe(true);
    const { oldTicketPath } = await import("../src/pages/oneticket");
    expect(oldTicketPath("/schwab-ticket", "?symbol=SPY")).toBe("/ticket?broker=schwab&symbol=SPY");
    const { parseCommand } = await import("../src/command");
    expect(parseCommand("schwab ticket")).toEqual({ kind: "page", path: "/schwab-ticket" });
  });

  it("Setup says when a row put back from an older store reads as off or as the starting limits", async () => {
    server({ "/api/schwab/ticket/trading": { on: false, older: ["SCHWAB TRADING's row is older than the number kept beside the Schwab keys (a copy of the store put back, or a row from before this build): it reads as off."] } });
    const p = schwabTradingPanel();
    document.body.append(p);
    await flush();
    await flush();
    expect(p.querySelector(".note.warn")?.textContent).toContain("SCHWAB TRADING's row is older");
    expect(p.textContent).toContain("Off:");
  });

  it("takes no account by default: the first time on a device it asks, and nothing is previewed until then", async () => {
    const calls = server({
      "/api/schwab/ticket?": { ...VIEW, account: null, pick: true, positions: [], working: [], instrument: null },
      "/api/schwab/ticket/preview": PREVIEW,
    });
    const root = await mount("/schwab-ticket?symbol=SPY", null);
    const sel = root.querySelector(".sw-acct-sel") as HTMLSelectElement;
    expect(sel.value).toBe("");
    expect([...sel.options].map((o) => o.textContent)).toEqual(["Pick the account", "…222", "…444"]);
    expect(root.textContent).toContain("Pick the Schwab account");
    const previewBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Preview") as HTMLButtonElement;
    expect(previewBtn.disabled).toBe(true);
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    expect(calls.some((c) => c.path === "/api/schwab/ticket/preview")).toBe(false);
    expect(calls.every((c) => !c.path.includes("account="))).toBe(true);
    expect(localStorage.getItem("schwab.account")).toBeNull();
    sel.value = "a2";
    sel.dispatchEvent(new Event("change"));
    await flush();
    expect(localStorage.getItem("schwab.account")).toBe("a2");
    expect(calls.some((c) => c.path.includes("account=a2"))).toBe(true);
  });

  it("the Limits page says its Schwab numbers only warn, counts sales, and asks the password", async () => {
    const calls = server({
      "/api/schwab/ticket/limits": () => ({ limits: { per_order_cents: 50000, per_day: 10, far_pct: 5 }, today_count: 3, today_sales: 1, ok: true }),
    });
    const box = schwabLimits();
    document.body.append(box);
    await flush();
    await flush();
    const t = box.textContent ?? "";
    expect(t).toContain("A buy over these shows a note at Preview and can still be sent.");
    expect(t).not.toMatch(/\bMax\b/);
    expect(t).toContain("3 sent today, 1 of them sales of what you hold");
    (box.querySelector('input[type="password"]') as HTMLInputElement).value = "pw";
    ([...box.querySelectorAll("button")].find((b) => b.textContent === "Save") as HTMLButtonElement).click();
    await flush();
    const saved = calls.find((c) => c.path === "/api/schwab/ticket/limits" && c.method === "POST")!;
    expect(saved.body).toEqual({ per_order_dollars: 500, per_day: 10, far_pct: 5, password: "pw" });
    expect((box.querySelector('input[type="password"]') as HTMLInputElement).value).toBe("");
  });

  it("Cancel asks once more, then Yes cancels that order", async () => {
    const calls = server({
      "/api/schwab/ticket/cancel/confirm": { ok: true, cancelled: { status: "cancelled", order_id: "987654321", read: { status: "CANCELED" } } },
      "/api/schwab/ticket/cancel": { ok: true, confirm: "K1", question: "Cancel order 987654321 (BUY 1 SPY, WORKING) in account …222?" },
    });
    const root = await mount("/schwab-ticket?symbol=SPY");
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Cancel") as HTMLButtonElement).click();
    await flush();
    await flush();
    expect(root.textContent).toContain("Cancel order 987654321");
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Yes") as HTMLButtonElement).click();
    await flush();
    await flush();
    const y = calls.find((c) => c.path === "/api/schwab/ticket/cancel/confirm")!;
    expect(y.body).toEqual({ account: "a1", order_id: "987654321", confirm: "K1" });
    expect(root.textContent).toContain("Cancelled order 987654321: read back CANCELED.");
  });

  it("a cancel Schwab took that does not read back CANCELED is not said as cancelled", async () => {
    server({
      "/api/schwab/ticket/cancel/confirm": { ok: false, cancelled: { status: "taken", order_id: "987654321", words: "Schwab took the cancel; read back FILLED: not cancelled yet. Watch Working and Today's orders.", read: { status: "FILLED" } } },
      "/api/schwab/ticket/cancel": { ok: true, confirm: "K1", question: "Cancel order 987654321?" },
    });
    const root = await mount("/schwab-ticket?symbol=SPY");
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Cancel") as HTMLButtonElement).click();
    await flush();
    await flush();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Yes") as HTMLButtonElement).click();
    await flush();
    await flush();
    expect(root.textContent).toContain("read back FILLED: not cancelled yet");
    expect(root.textContent).not.toContain("Cancelled order");
    expect(root.querySelector(".note.good")).toBeNull();
  });
});

describe("what and where, in words (stand-in answers, not Schwab's)", () => {
  const SCHB = { symbol: "SCHB", shown: "SCHB", known: true, name: "Schwab U.S. Broad Market ETF", kind: "ETF", exchange: "NYSE Arca", words: "Schwab U.S. Broad Market ETF · ETF · NYSE Arca", cannot: null, quote: { bid: 25.1, ask: 25.11, last: 25.1, quote_time: Date.parse("2026-12-01T15:52:03Z"), age_s: 2, realtime: true } };

  it("the instrument line names the security, its type and exchange; unknown, no prices or a failed read each say so", () => {
    const v = { phase: "regular", day: "2026-12-01" };
    let t = instrumentView(SCHB, v).textContent ?? "";
    expect(t).toContain("SCHB · Schwab U.S. Broad Market ETF");
    expect(t).toContain("ETF · NYSE Arca");
    expect(t.match(/Schwab U\.S\. Broad Market ETF/g)!.length).toBe(1);
    expect(t).toContain("Buyers pay (bid) 25.10");
    expect(t).toContain("Sellers ask (ask) 25.11");
    t = instrumentView({ symbol: "ETF", shown: "ETF", known: false, cannot: "Schwab does not know ETF" }, v).textContent ?? "";
    expect(t).toBe("ETFSchwab does not know ETF");
    t = instrumentView({ ...SCHB, quote: null }, v).textContent ?? "";
    expect(t).toContain("Schwab knows SCHB but shows no buyers' or sellers' price for it right now");
    t = instrumentView({ symbol: "SCHB", shown: "SCHB", problem: "Schwab answered 500" }, v).textContent ?? "";
    expect(t).toContain("Schwab's quote for SCHB could not be read: Schwab answered 500");
    t = instrumentView({ symbol: "$SPX", shown: "$SPX", cannot: "$SPX is an index ($ in front): an index itself cannot be bought or sold" }, v).textContent ?? "";
    expect(t).toContain("is an index");
    for (const x of [SCHB, { symbol: "ETF", shown: "ETF", known: false }]) expect(instrumentView(x, v).textContent).not.toMatch(/two-sided|\?/);
  });

  it("what is held says it can still be sold, whatever the read said; an unknown type word is a question, not a stop", () => {
    const v = { phase: "regular", day: "2026-12-01" };
    const held = { long: 3, short: 0, working_sell: 0, free: 3 };
    const sale = "Schwab gave no name for SPY right now; you hold 3 shares: you can still sell them. Schwab's own preview judges the sale.";
    for (const i of [
      { symbol: "SPY", shown: "SPY", known: false, cannot: "Schwab does not know SPY", held, sale },
      { symbol: "SPY", shown: "SPY", problem: "Schwab answered 500", held, sale },
      { ...SCHB, cannot: "Schwab lists SCHB as a mutual fund", held, sale },
    ]) {
      const el = instrumentView(i, v);
      expect(el.textContent).toContain("you can still sell them");
      expect(el.textContent).toContain("Held: 3 shares");
      expect(el.querySelector(".note.bad")).toBeNull();
    }
    const el = instrumentView({ ...SCHB, ask: "Schwab lists SCHB as \"etf\" (its word: ETF), a word this ticket does not know; Schwab's own preview will judge the order." }, v);
    expect(el.querySelector(".note.warn")!.textContent).toContain("its word: ETF");
    expect(el.querySelector(".note.bad")).toBeNull();
  });

  it("as a symbol is typed, the line is read once after a pause and only the box's symbol is drawn", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const calls = server({ "/api/schwab/ticket/instrument": () => ({ symbol: "ETF", shown: "ETF", known: false, cannot: "Schwab does not know ETF" }), "/api/schwab/ticket?": { ...VIEW, instrument: null } });
    const root = await mount("/schwab-ticket");
    const input = root.querySelector('input[name="symbol"]') as HTMLInputElement;
    expect(input.placeholder).toBe("e.g. SCHB");
    expect(root.querySelector(".sw-inst")!.textContent).toContain("Type a symbol, e.g. SCHB");
    for (const v of ["E", "ET", "ETF"]) {
      input.value = v;
      input.dispatchEvent(new Event("input", { bubbles: true }));
    }
    await vi.advanceTimersByTimeAsync(600);
    await flush();
    expect(calls.filter((c) => c.path.startsWith("/api/schwab/ticket/instrument")).map((c) => c.path)).toEqual(["/api/schwab/ticket/instrument?symbol=ETF"]);
    expect(root.querySelector(".sw-inst")!.textContent).toBe("ETFSchwab does not know ETF");
  });

  it("one letter is not read while typing, and a name read is kept for a minute", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const calls = server({ "/api/schwab/ticket/instrument": () => ({ symbol: "SPY", shown: "SPY", known: true, name: "Made-up SPY", quote: null }), "/api/schwab/ticket?": { ...VIEW, instrument: null } });
    const root = await mount("/schwab-ticket");
    const input = root.querySelector('input[name="symbol"]') as HTMLInputElement;
    const type = async (v: string) => {
      input.value = v;
      input.dispatchEvent(new Event("input", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(600);
      await flush();
    };
    const named = () => calls.filter((c) => c.path.startsWith("/api/schwab/ticket/instrument")).map((c) => c.path);
    await type("S");
    expect(named()).toEqual([]);
    await type("SPY");
    await type("SP");
    await type("SPY");
    expect(named().filter((p) => p.endsWith("=SPY"))).toEqual(["/api/schwab/ticket/instrument?symbol=SPY"]);
    expect(root.querySelector(".sw-inst")!.textContent).toContain("Made-up SPY");
  });

  it("a late page read never draws over a newer one, and a held read keeps the last lists with their age", async () => {
    const order = (id: string) => ({ ...VIEW.working[0], id });
    let release = (): void => {};
    let n = 0;
    let fail = false;
    vi.stubGlobal("fetch", async (path: string) => {
      if (!path.startsWith("/api/schwab/ticket?")) return new Response(JSON.stringify({ ok: true }), { status: 200 });
      n += 1;
      if (fail) return new Response(JSON.stringify({ error: "Schwab's requests of this minute are used: try again shortly" }), { status: 429 });
      const body = JSON.stringify({ ...VIEW, instrument: null, working: [order(n === 2 ? "OLD" : `NEW${n}`)] });
      if (n === 2) await new Promise<void>((r) => (release = r));
      return new Response(body, { status: 200 });
    });
    const root = await mount("/schwab-ticket?symbol=SPY");
    const input = root.querySelector('input[name="symbol"]') as HTMLInputElement;
    input.dispatchEvent(new Event("change"));
    await flush();
    input.dispatchEvent(new Event("change"));
    await flush();
    await flush();
    expect(root.textContent).toContain("NEW3");
    release();
    await flush();
    await flush();
    expect(root.textContent).toContain("NEW3");
    expect(root.textContent).not.toContain("OLD");
    fail = true;
    input.dispatchEvent(new Event("change"));
    await flush();
    await flush();
    const t = root.querySelector(".sw-account")!.textContent ?? "";
    expect(t).toMatch(/Not read again: .*The lists below are as read at .* New York \(\d+ s ago\)\./);
    expect(t).toContain("NEW3");
    expect([...root.querySelectorAll(".sw-account button")].some((b) => b.textContent === "Cancel")).toBe(true);
  });

  it("the Ticket's ? sits in the row of its buttons; Confirm is grey and says Preview first until a preview of this order", async () => {
    server({ "/api/schwab/ticket/preview": { ok: false, account_words: "…314 (Margin)", preview: { confirm: null, what: "BUY 1 share of SCHB, LIMIT 12.34, day · Schwab U.S. Broad Market ETF · ETF · NYSE Arca", account: "…314", problem: "Schwab would refuse this order, so it cannot be sent. Schwab's reason:", rejects: ["You do not have enough available cash/buying power for this order."], warns: ["A made-up warning"], projected_buying_power: -12.5, projected_available_fund: -12.5 } } });
    const root = await mount("/schwab-ticket?symbol=SPY");
    expect([...root.querySelector("form > .ticket-top")!.children].map((c) => c.className)).toEqual([expect.stringMatching(/^hint/), "actions"]);
    const confirm = [...root.querySelectorAll("button")].find((b) => b.textContent === "Confirm at SCHWAB") as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);
    expect(root.textContent).toContain("Preview first.");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "12.34";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    expect(confirm.disabled).toBe(true);
    expect(root.textContent).toContain("Schwab would refuse this order: nothing to confirm");
    const box = root.querySelector(".sw-what")!.parentElement!;
    const lines = [...box.querySelectorAll(".note")].map((n) => n.textContent);
    expect(lines.slice(0, 4)).toEqual([
      "Schwab would refuse this order, so it cannot be sent. Schwab's reason:",
      "You do not have enough available cash/buying power for this order.",
      "Account …314 does not have enough cash for this order.",
      "A made-up warning",
    ]);
    expect(box.querySelector(".sw-what")!.textContent).toBe("BUY 1 share of SCHB, LIMIT 12.34, day · Schwab U.S. Broad Market ETF · ETF · NYSE Arca · account …314 (Margin)");
  });

  it("a live preview's Confirm step repeats what, where and the account", async () => {
    server({ "/api/schwab/ticket/preview": { ...PREVIEW, account_words: "…222 (Margin)" } });
    const root = await mount("/schwab-ticket?symbol=SPY%20%20%20261218C00600000&option=1");
    (root.querySelector('input[name="limit"]') as HTMLInputElement).value = "6.45";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await flush();
    await flush();
    expect(root.querySelector(".sw-confirm-says")!.textContent).toBe(`Confirm sends: ${PREVIEW.preview.what} · account …222 (Margin)`);
  });

  it("the account picker is the form's own row, with its label, under Preview and Confirm", async () => {
    expect(acctWords({ masked: "…314", type: "Margin" })).toBe("…314 (Margin)");
    server({ "/api/schwab/ticket?": { ...VIEW, account: { key: "a1", masked: "…222", type: "Cash", cash: 0, buying_power: 0 } } });
    const root = await mount("/schwab-ticket?symbol=SPY");
    expect([...root.querySelectorAll(".sw-acct-sel option")].map((o) => o.textContent)).toEqual(["…222 (Cash)", "…444"]);
    const row = root.querySelector(".sw-acct") as HTMLElement;
    expect([row.tagName, row.className, row.firstChild!.textContent, row.previousElementSibling!.className]).toEqual(["LABEL", "row sw-acct", "Account ", "ticket-top"]);
  });

  it("the Journal wraps in its box: a grid of cells that may shrink, a card on a phone", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/\.sw-step > span \{ min-width: 0; overflow-wrap: anywhere; \}/);
    expect(css).toMatch(/:is\(\.ot-ticket, \.ot \.sw\):has\(> form\.ticket\) > :not\(form\) \{ grid-column: 2; min-width: 0; \}/);
    expect(css).toMatch(/\.sw table\.sw-table thead \{ display: none; \}/);
    const long = "You do not have enough available cash/buying power for this order. ".repeat(4);
    const j = journalView([{ id: 3, at: "2:34:17 pm New York", kind: "preview", account: "…314", what: "BUY 1 share of SCHB", status: "refused", answered: true, http: 200, answer: long }]);
    const strong = j.querySelector(".sw-step strong") as HTMLElement;
    expect(strong.textContent).toBe("Refused");
    expect(strong.className).toBe("bad");
    expect(j.textContent).not.toContain("refused 200");
    expect(j.querySelector(".sw-step")!.children.length).toBe(4);
  });

  it("no cash is said once in the notices, for any account type whose cash and buying power read zero", async () => {
    const { noCash } = await import("../src/pages/schwabticket");
    expect(noCash({ cash: 0, buying_power: 0 })).toBe(true);
    expect(noCash({ cash: null, buying_power: 0 })).toBe(true);
    expect(noCash({ buying_power: -5 })).toBe(true);
    expect(noCash({ cash: 0, buying_power: 100 })).toBe(false);
    expect(noCash({ cash: null, buying_power: null })).toBe(false);
    server({ "/api/schwab/ticket?": { ...VIEW, account: { key: "a1", masked: "…222", type: "Margin", cash: null, buying_power: 0 } } });
    said.length = 0;
    const root = await mount("/schwab-ticket?symbol=SPY");
    expect(said).toContainEqual(["schwab.no-cash", "Schwab …222 has no cash to trade with."]);
    expect(root.textContent).not.toContain("no cash to trade with");
  });

  it("Working orders, Today's orders and Positions wrap in their boxes, and Cancel comes first in its row", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    const old = css.indexOf("table.dense td { white-space: nowrap; }");
    const over = css.indexOf(".sw table.sw-table td, .sw table.sw-table th { white-space: normal;");
    expect(old).toBeGreaterThan(-1);
    expect(over).toBeGreaterThan(old);
    expect(css).toMatch(/\.sw table\.sw-table td\.sw-cancel \{ display: block; width: auto;[^}]*\}/);
    expect(css).toMatch(/\.sw table\.sw-table td\.sw-cancel button \{ width: 100%; \}/);
    const long = "A very long name Schwab gives for a security, far wider than the box it sits in ".repeat(2);
    const order = { id: "987654321", status: "WORKING", instruction: "SELL", quantity: 3, shown: "SCHB", named: long, order_type: "LIMIT", price: 25.1, filled: 0, duration: "DAY", cancelable: true };
    const working = (await import("../src/pages/schwabticket")).orderTable([order], () => {});
    const row = working.querySelector("tbody tr")!;
    expect(row.firstElementChild!.className).toBe("sw-cancel");
    expect(row.firstElementChild!.querySelector("button")!.textContent).toBe("Cancel");
    expect(working.querySelector("thead th")!.textContent).toBe("Cancel");
    expect(working.className).toBe("dense sw-table");
    const today = (await import("../src/pages/schwabticket")).orderTable([order]);
    expect(today.querySelector(".sw-cancel")).toBeNull();
    expect(today.querySelectorAll("thead th").length).toBe(today.querySelector("tbody tr")!.children.length);
    const pos = (await import("../src/pages/schwabticket")).positionsTable([{ symbol: "SCHB", shown: "SCHB", named: long, long: 3, short: 0, average: 25 }], {});
    expect(pos.className).toBe("dense sw-table");
    expect(pos.textContent).toContain(long);
  });

  it("Setup's SCHWAB TRADING reads top to bottom and names which password; on, it links to the ticket", async () => {
    let on = false;
    server({ "/api/schwab/ticket/trading": () => ({ on }) });
    const p = schwabTradingPanel();
    document.body.append(p);
    await flush();
    const label = p.querySelector("label.sw-pw") as HTMLElement;
    expect(label.textContent).toBe("Screen password (the one you log in to this terminal with)");
    expect(label.querySelector('input[type="password"]')).not.toBeNull();
    expect(p.querySelector("h2 .hint-btn")).not.toBeNull();
    on = true;
    p.remove();
    const q = schwabTradingPanel();
    document.body.append(q);
    await flush();
    expect(q.querySelector('a[href="/schwab-ticket"]')!.textContent).toBe("Open Schwab ticket");
  });
});

describe("the dials in Schwab's size box", () => {
  it("Up and Down take the big steps, the other dial takes ones, and nothing is posted", async () => {
    const calls = server();
    const c = structuredClone(DEFAULT_CONFIG);
    c.bindings["trade.sizeUp"] = "F17";
    c.steps.shares = 1;
    saveHotkeyConfig(c);
    const turn = (key: string) => handleGlobalHotkey(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    const root = await mount("/schwab-ticket?symbol=SPY");
    const q = root.querySelector("input[name=quantity]") as HTMLInputElement;
    q.value = "100";
    q.focus();
    expect(turn("ArrowUp")).toBe(true);
    expect(q.value).toBe("200");
    expect(turn("F17")).toBe(true);
    expect(q.value).toBe("201");
    await flush();
    expect(calls.filter((x) => x.method === "POST")).toEqual([]);
  });
});
