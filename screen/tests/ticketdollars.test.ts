import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { st } from "./chartlibstub";
import { chartPanel } from "../src/pages/workspace";
import { ticket } from "../src/pages/ticket";
import { dollarsCents, sharesFor, priceUnits, limitUnits, priceText, moneyWords, centsText, ticketBody, dayRuleWords, sentNote } from "../src/ibkrticket";

const HEAD = '{"content-type":"application/json","x-station":"1"}';

const PASSED = {
  passed: true,
  order_ref: "me-20261202-SNOW-BUY",
  value: 320.6,
  est_price: 320.6,
  price_src: "your limit price",
  est_cost: 1.1,
  est_cost_src: "the cost model",
  broker: { status: "PreSubmitted", commission: 1, initial_margin_change: 0, warning: null, notices: [], src: "IBKR what-if preview (nothing placed)" },
  notices: [],
  book: { cash: 5000, held: 0, reduces: false, closes: false, src: "b" },
  mode: "paper",
};

type Q = { quote?: any; quiet?: boolean; held?: number; selling?: number };

function server(o: { quote?: Q | Q[]; preview?: any; previewErrors?: string[] } = {}) {
  const calls: string[] = [];
  const quotes = Array.isArray(o.quote) ? o.quote : [o.quote ?? {}];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const m = init.method ?? "GET";
    calls.push(m === "GET" ? `GET ${path}` : `${m} ${path} ${JSON.stringify(init.headers)} ${init.body}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path.startsWith("/api/ticket/quote")) {
      const q = quotes.length > 1 ? (quotes.shift() as Q) : quotes[0];
      return ok({ symbol: "SNOW", quote: q.quote ?? { state: "reading", stale: true }, quiet: q.quiet ?? false, mode: "paper", held: q.held ?? 0, selling: q.selling ?? 0, held_src: "t" });
    }
    if (path === "/api/ticket/preview") {
      const e = o.previewErrors?.shift();
      return e ? ok({ error: e }, 400) : ok(o.preview ?? PASSED);
    }
    if (path === "/api/ticket/send") return ok({ sent: true, order_ref: "me-20261202-SNOW-BUY", status: "PreSubmitted" });
    if (path.startsWith("/api/ticket/drafts")) return ok({ drafts: [] });
    if (path.startsWith("/api/market/bars")) return ok({ symbol: "SNOW", bars: bars(), src: "made-up bars", read_at_utc: "2026-12-01T16:00:00Z" });
    if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
    if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
    if (path === "/api/workspace") return ok({ books: [] });
    if (path.startsWith("/api/quotes")) return ok({ quotes: {} });
    if (path.startsWith("/api/news")) return ok({ items: [], sources: [], my_symbols: [] });
    return ok({ error: "no such endpoint" }, 404);
  });
  return calls;
}

function bars() {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 8, 1); t <= Date.UTC(2026, 11, 1); t += 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.push({ time: d.toISOString().slice(0, 10), open: 31, high: 33, low: 30, close: 32, volume: 1000 });
  }
  return out;
}

const flush = async () => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
};
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

function page(url = "/ticket?symbol=SNOW") {
  history.replaceState(null, "", url);
  const root = document.createElement("div");
  document.body.append(root);
  ticket(root);
  const form = root.querySelector("form.ticket") as HTMLFormElement;
  const input = (n: string) => form.elements.namedItem(n) as HTMLInputElement;
  const set = (n: string, v: string) => {
    input(n).value = v;
    input(n).dispatchEvent(new Event("input", { bubbles: true }));
  };
  const type = (v: string) => {
    const s = form.querySelector("select") as HTMLSelectElement;
    s.value = v;
    s.dispatchEvent(new Event("change", { bubbles: true }));
    s.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const side = (v: "BUY" | "SELL") => {
    const r = form.querySelector(`input[name="side"][value="${v}"]`) as HTMLInputElement;
    r.checked = true;
    r.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const send = [...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
  const preview = async () => {
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    await flush();
  };
  const line = () => (form.querySelector(".ticket-sizing") as HTMLElement).textContent;
  const typed = () => (form.querySelector(".ticket-typed") as HTMLElement).textContent;
  const out = () => (root.lastElementChild as HTMLElement).textContent;
  return { root, form, input, set, type, side, send, preview, line, typed, out };
}

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  history.replaceState(null, "", "/");
});

describe("the conversion's arithmetic, in whole cents", () => {
  it("reads dollars as typed and refuses what is not an amount", () => {
    expect(dollarsCents("1000")).toBe(100_000);
    expect(dollarsCents("1,000.00")).toBe(100_000);
    expect(dollarsCents("$999.99")).toBe(99_999);
    expect(dollarsCents("0.01")).toBe(1);
    expect(dollarsCents("5.")).toBe(500);
    for (const bad of ["", "-1", "1e3", "NaN", "Infinity", ".5", "5.001", "12a", "9999999999"])
      expect(typeof dollarsCents(bad), bad).toBe("string");
    expect(dollarsCents("0")).toBe("Dollars: more than $0.00.");
    expect(dollarsCents("1000000.01")).toBe("Dollars: at most $1,000,000.00 on one order.");
    expect(dollarsCents("-500")).toBe('Dollars: an amount like 500 or 500.25 ("-500" is not one).');
    expect(centsText(100_000)).toBe("1000.00");
    expect(moneyWords(100_000)).toBe("$1,000.00");
    expect(moneyWords(5)).toBe("$0.05");
  });

  it("whole shares, rounded down: on a share boundary, one cent under, a price of 0, a very large amount", () => {
    const at = (p: number) => priceUnits(p)!;
    expect(sharesFor(64_120, at(320.6))).toBe(2);
    expect(sharesFor(64_119, at(320.6))).toBe(1);
    expect(sharesFor(10_000, at(320.6))).toBe(0);
    expect(sharesFor(100_000, limitUnits(100)!)).toBe(10);
    expect(sharesFor(100_000, at(0.1234))).toBe(8103);
    expect(sharesFor(100_000_000, at(0.0001))).toBe(10_000_000_000);
    expect(priceUnits(0)).toBeNull();
    expect(priceUnits(-1)).toBeNull();
    expect(priceUnits(Number.NaN)).toBeNull();
    expect(limitUnits(0)).toBeNull();
    expect(limitUnits(320.604)).toBe(3_206_000);
    expect(priceText(at(320.6))).toBe("320.60");
    expect(priceText(at(0.1234))).toBe("0.1234");
  });

  it("a body in shares is as it was: no dollars field", () => {
    const f = new FormData();
    f.set("symbol", "snow");
    f.set("side", "BUY");
    f.set("shares", "3");
    f.set("order_type", "moo");
    f.set("dollars", "500");
    f.set("sized_by", "shares");
    expect(JSON.stringify(ticketBody(f))).toBe('{"symbol":"SNOW","side":"BUY","shares":3,"order_type":"moo"}');
    f.set("sized_by", "dollars");
    expect(JSON.stringify(ticketBody(f))).toBe('{"symbol":"SNOW","side":"BUY","shares":3,"order_type":"moo","dollars":"500.00"}');
  });

  it("a regular session adds nothing to the body; extended takes a limit and says so", () => {
    const f = new FormData();
    f.set("symbol", "sofi");
    f.set("side", "BUY");
    f.set("shares", "10");
    f.set("order_type", "limit");
    f.set("limit_price", "9.5");
    f.set("session", "regular");
    expect(JSON.stringify(ticketBody(f))).toBe('{"symbol":"SOFI","side":"BUY","shares":10,"order_type":"limit","limit_price":9.5}');
    f.set("session", "extended");
    expect(JSON.stringify(ticketBody(f))).toBe('{"symbol":"SOFI","side":"BUY","shares":10,"order_type":"limit","limit_price":9.5,"session":"extended"}');
    f.set("order_type", "moo");
    expect(ticketBody(f)).toBe("Extended hours take a limit order.");
  });

  it("picking Extended turns the order into a limit and takes market on open away", () => {
    const { form } = page();
    const sel = form.querySelector('select[name="session"]') as HTMLSelectElement;
    const typeSel = form.querySelector('select[name="order_type"]') as HTMLSelectElement;
    expect(sel.value).toBe("regular");
    sel.value = "extended";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    expect(typeSel.value).toBe("limit");
    expect((typeSel.querySelector('option[value="moo"]') as HTMLOptionElement).disabled).toBe(true);
  });
});

describe("a cancel's words on the day's limit", () => {
  it("a buy gives back what did not fill once read back; a sale still counts", () => {
    const o = (side: string) => ({ side, symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4 }) as any;
    expect(dayRuleWords(o("BUY"))).toBe(
      "A cancel ends this order only: GLDM may be bought again today from the ticket, as a new order with its own Preview. Once cancelled and read back from IBKR, only what it filled counts toward today's limit.",
    );
    expect(dayRuleWords(o("SELL"))).toBe(
      "A cancel ends this order only: GLDM may be sold again today from the ticket, as a new order with its own Preview. The cancelled order still counts toward today's limit.",
    );
  });
});

describe("dollars on the ticket page", () => {
  it("a limit buy by dollars: shares worked out at the limit, the one typed marked, both in the request and on the Preview", async () => {
    const calls = server({ preview: { ...PASSED, dollars: { words: "BUY 1 share of SNOW (you asked for $500.00) at LIMIT 320.60 = $320.60; $179.40 of your $500.00 is not used.", src: "s" } } });
    const t = page();
    await flush();
    t.type("limit");
    t.set("limit_price", "320.60");
    t.set("dollars", "500");
    expect(t.input("shares").value).toBe("1");
    expect(t.typed()).toBe("you typed: $500.00");
    expect(t.line()).toBe("1 share at LIMIT 320.60 = $320.60; $179.40 not used.");
    await t.preview();
    expect(t.out()).toContain("BUY 1 share of SNOW (you asked for $500.00) at LIMIT 320.60 = $320.60; $179.40 of your $500.00 is not used.");
    expect(t.send.disabled).toBe(false);
    t.send.click();
    await flush();
    expect(calls).toEqual([
      "GET /api/ticket/drafts",
      `POST /api/ticket/preview ${HEAD} {"symbol":"SNOW","side":"BUY","shares":1,"order_type":"limit","limit_price":320.6,"dollars":"500.00"}`,
      `POST /api/ticket/send ${HEAD} {"symbol":"SNOW","side":"BUY","shares":1,"order_type":"limit","limit_price":320.6,"dollars":"500.00","expected_mode":"paper","go_ahead":false}`,
    ]);
  });

  it("less than one share: said in words, nothing to preview, nothing asked", async () => {
    const calls = server();
    const t = page();
    await flush();
    t.type("limit");
    t.set("limit_price", "320.60");
    t.set("dollars", "100");
    expect(t.input("shares").value).toBe("");
    expect(t.line()).toBe("$100.00 buys 0 shares of SNOW at LIMIT 320.60: one share costs $320.60. Nothing to preview.");
    await t.preview();
    expect(t.out()).toBe("Nothing to preview yet: the dollars come to no whole share (the line under Dollars says why).");
    expect(calls).toEqual(["GET /api/ticket/drafts"]);
  });

  it("shares typed last: the order is in shares and the body has no dollars field; the dollars are shown for a limit", async () => {
    const calls = server();
    const t = page();
    await flush();
    t.type("limit");
    t.set("limit_price", "320.60");
    t.set("dollars", "1000");
    expect(t.input("shares").value).toBe("3");
    t.set("shares", "2");
    expect(t.typed()).toBe("you typed: 2 shares");
    expect(t.input("dollars").value).toBe("641.20");
    await t.preview();
    expect(calls[calls.length - 1]).toBe(`POST /api/ticket/preview ${HEAD} {"symbol":"SNOW","side":"BUY","shares":2,"order_type":"limit","limit_price":320.6}`);
  });

  it("market on open: at the ask of IBKR's quote, about, with its kind and time; no ask, or the quiet window: not converted", async () => {
    const quote = { state: "delayed", bid: 320.1, ask: 320.6, data_type: "delayed (15 to 20 minutes)", read_at: "2026-12-03T01:00:00Z", stale: false };
    let calls = server({ quote: [{ quote: { state: "reading", stale: true } }, { quote }] });
    let t = page();
    await flush();
    t.set("dollars", "500");
    expect(t.line()).toBe("Reading IBKR's quote…");
    await wait(2_000);
    expect(t.input("shares").value).toBe("1");
    expect(t.line()).toBe("about 1 share at the ask of 320.60 (IBKR, delayed about 15 minutes, read 8:00:00 pm): the fill may differ.");
    expect(calls.filter((c) => c.startsWith("GET /api/ticket/quote"))).toEqual(["GET /api/ticket/quote?symbol=SNOW", "GET /api/ticket/quote?symbol=SNOW"]);
    document.body.replaceChildren();
    calls = server({ quote: { quote: { ...quote, ask: null } } });
    t = page();
    await flush();
    t.set("dollars", "500");
    await wait(400);
    expect(t.input("shares").value).toBe("");
    expect(t.line()).toBe("Not converted: IBKR's quote has no ask now (a buy by dollars at market is worked out at the ask). Type a share count, or pick a limit and its price.");
    document.body.replaceChildren();
    server({ quote: { quote: { state: "reading", stale: true }, quiet: true } });
    t = page();
    await flush();
    t.set("dollars", "500");
    await wait(400);
    expect(t.line()).toBe("Not converted: between 8:20 and 9:35 am the terminal reads no quote from IBKR (the Gateway is kept for the morning runs). Type a share count, or pick a limit and its price.");
    expect(t.input("shares").value).toBe("");
  }, 10_000);

  it("the price moved at the Preview: the quote is read again and the shares worked out again, so one more Preview is enough", async () => {
    const quote = (ask: number) => ({ quote: { state: "delayed", bid: ask - 0.5, ask, data_type: "delayed (15 to 20 minutes)", read_at: "2026-12-03T01:00:00Z", stale: false } });
    const calls = server({
      quote: [quote(100.25), quote(130)],
      previewErrors: ["The price moved: 4 shares now cost more than $500.00 (at about the ask of 130.00 (IBKR, delayed about 15 minutes, read 8:00:00 pm)). Preview again."],
    });
    const t = page();
    await flush();
    t.set("dollars", "500");
    await wait(400);
    expect(t.input("shares").value).toBe("4");
    await t.preview();
    await wait(400);
    expect(t.input("shares").value).toBe("3");
    expect(t.line()).toBe("The price moved: $500.00 now comes to 3 shares (was 4): about 3 shares at the ask of 130.00 (IBKR, delayed about 15 minutes, read 8:00:00 pm): the fill may differ.");
    await t.preview();
    const previews = calls.filter((c) => c.startsWith("POST /api/ticket/preview"));
    expect(previews.map((c) => JSON.parse(c.slice(c.lastIndexOf(" {")))["shares"])).toEqual([4, 3]);
    expect(calls.filter((c) => c.startsWith("GET /api/ticket/quote"))).toHaveLength(2);
    expect(t.send.disabled).toBe(false);
  });

  it("a sale by dollars under one share says it sells none, at what one share brings", async () => {
    server({ quote: { held: 3 } });
    const t = page();
    await flush();
    t.side("SELL");
    t.type("limit");
    t.set("limit_price", "320.60");
    t.set("dollars", "100");
    await wait(400);
    expect(t.input("shares").value).toBe("");
    expect(t.line()).toBe("$100.00 sells 0 shares of SNOW at LIMIT 320.60: one share brings $320.60. Nothing to preview.");
  });

  it("dollars that come to more than 100,000 shares: the cap is said under Dollars", async () => {
    server();
    const t = page();
    await flush();
    t.type("limit");
    t.set("limit_price", "0.01");
    t.set("dollars", "1000001");
    expect(t.line()).toBe("Dollars: at most $1,000,000.00 on one order.");
    t.set("dollars", "1000.01");
    expect(t.input("shares").value).toBe("");
    expect(t.line()).toBe("$1,000.01 at LIMIT 0.01 comes to 100,001 shares; a ticket takes at most 100,000 shares on one order. Type a smaller amount.");
    t.set("dollars", "1000");
    expect(t.input("shares").value).toBe("100000");
  });

  it("a refused Send says the engine's words and its reason's code", () => {
    expect(sentNote({ sent: false, reason: "preview_failed", detail: "Order rejected - reason: no trading permissions" }).textContent).toBe(
      "Not sent: Order rejected - reason: no trading permissions (preview_failed)",
    );
    expect(sentNote({ sent: false, reason: "working_order" }).textContent).toBe("Not sent: working_order");
  });

  it("a sale by dollars is rounded down and never more than the book holds free", async () => {
    server({ quote: { held: 3, selling: 1 } });
    const t = page();
    await flush();
    t.side("SELL");
    t.type("limit");
    t.set("limit_price", "320.60");
    t.set("dollars", "1000");
    await wait(400);
    expect(t.input("shares").value).toBe("");
    expect(t.line()).toBe("$1,000.00 of SNOW at LIMIT 320.60 is 3 shares; your book holds 2 shares free to sell (3 held, 1 in working sales). A sale is never more than the book holds: type at most 2.");
    t.set("dollars", "700");
    await wait(400);
    expect(t.input("shares").value).toBe("2");
    expect(t.line()).toBe("2 shares at LIMIT 320.60 = $641.20; $58.80 not reached.");
  });
});

describe("dollars in the chart's order box", () => {
  it("a limit set from the chart while dollars were typed works the shares out again and says so", async () => {
    server();
    const panel = await chartPanel({ symbol: "SNOW", state: { range: "1Y", size: "1D" }, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
    document.body.append(panel.el);
    await panel.show("SNOW");
    await flush();
    const c = st.charts[st.charts.length - 1];
    (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
    await flush();
    const form = panel.el.querySelector("form.ob-form") as HTMLFormElement;
    const input = (n: string) => form.elements.namedItem(n) as HTMLInputElement;
    input("limit_price").value = "31.00";
    input("limit_price").dispatchEvent(new Event("input", { bubbles: true }));
    input("dollars").value = "500";
    input("dollars").dispatchEvent(new Event("input", { bubbles: true }));
    expect(input("shares").value).toBe("16");
    c.click?.({ point: { x: 100, y: (40 - 33) * 30 }, paneIndex: 0, logical: 3 });
    await flush();
    expect(input("limit_price").value).toBe("33.00");
    expect(input("shares").value).toBe("15");
    expect((form.querySelector(".ticket-sizing") as HTMLElement).textContent).toBe("The limit moved to 33.00: $500.00 now comes to 15 shares (was 16): 15 shares at LIMIT 33.00 = $495.00; $5.00 not used.");
    expect((form.querySelector(".ticket-typed") as HTMLElement).textContent).toBe("you typed: $500.00");
  });

  it("a sale: the limit moved from the chart says the shares it was", async () => {
    server({ quote: { held: 100 } });
    const panel = await chartPanel({ symbol: "SNOW", state: { range: "1Y", size: "1D" }, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
    document.body.append(panel.el);
    await panel.show("SNOW");
    await flush();
    const c = st.charts[st.charts.length - 1];
    (panel.el.querySelector("a.sell") as HTMLAnchorElement).click();
    await flush();
    const form = panel.el.querySelector("form.ob-form") as HTMLFormElement;
    const input = (n: string) => form.elements.namedItem(n) as HTMLInputElement;
    input("limit_price").value = "31.00";
    input("limit_price").dispatchEvent(new Event("input", { bubbles: true }));
    input("dollars").value = "500";
    input("dollars").dispatchEvent(new Event("input", { bubbles: true }));
    await wait(400);
    expect(input("shares").value).toBe("16");
    c.click?.({ point: { x: 100, y: (40 - 33) * 30 }, paneIndex: 0, logical: 3 });
    await wait(400);
    expect(input("limit_price").value).toBe("33.00");
    expect(input("shares").value).toBe("15");
    expect((form.querySelector(".ticket-sizing") as HTMLElement).textContent).toBe("The limit moved to 33.00: $500.00 now comes to 15 shares (was 16): 15 shares at LIMIT 33.00 = $495.00; $5.00 not reached.");
  });
});
