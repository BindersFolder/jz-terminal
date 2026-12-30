import { afterEach, describe, expect, it, vi } from "vitest";
import { ticket } from "../src/pages/ticket";

const HEAD = '{"content-type":"application/json","x-station":"1"}';

type Answer = { status?: number; body: unknown; hold?: Promise<void> };

function stub(answers: Record<string, Answer | Answer[]>) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    const m = init?.method ?? "GET";
    calls.push(m === "GET" ? `GET ${path} ${init.credentials}` : `${m} ${path} ${init.credentials} ${JSON.stringify(init.headers)} ${init.body}`);
    const key = Object.keys(answers).find((k) => path.startsWith(k));
    let a: Answer = { body: {} };
    if (key) {
      const v = answers[key];
      a = Array.isArray(v) ? (v.length > 1 ? (v.shift() as Answer) : v[0]) : v;
    }
    if (a.hold) await a.hold;
    return new Response(JSON.stringify(a.body), { status: a.status ?? 200 });
  });
  return calls;
}

const flush = async () => {
  for (let i = 0; i < 4; i++) await new Promise((r) => setTimeout(r, 0));
};

function mount(url: string) {
  history.replaceState(null, "", url);
  const root = document.createElement("div");
  document.body.append(root);
  ticket(root);
  const form = root.querySelector("form.ticket") as HTMLFormElement;
  const send = [...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
  const input = (name: string) => form.elements.namedItem(name) as HTMLInputElement;
  const set = (name: string, v: string) => {
    const el = input(name);
    el.value = v;
    el.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const type = (v: string) => {
    const sel = form.querySelector("select") as HTMLSelectElement;
    sel.value = v;
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    sel.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const side = (v: "BUY" | "SELL") => {
    const r = form.querySelector(`input[name="side"][value="${v}"]`) as HTMLInputElement;
    r.checked = true;
    r.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const preview = async () => {
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    await flush();
  };
  const said = () => ({ out: (root.lastElementChild as HTMLElement).textContent, send: `${send.textContent}${send.disabled ? " [off]" : " [on]"}${send.classList.contains("live") ? " [live]" : ""}` });
  return { root, form, send, input, set, type, side, preview, said };
}

const PASSED = {
  passed: true,
  order_ref: "me-20261202-GLDM-BUY",
  value: 215.4,
  est_price: 71.8,
  price_src: "your limit price",
  est_cost: 1.06,
  est_cost_src: "the cost model",
  broker: { status: "PreSubmitted", commission: 1, initial_margin_change: 0, warning: null, notices: [], src: "IBKR what-if preview (nothing placed)" },
  notices: [],
  book: { cash: 5000, held: 0, reduces: false, closes: false, src: "table books, row strategy=me mode=paper" },
  mode: "paper",
};

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  history.replaceState(null, "", "/");
});

describe("the regular ticket's requests and words, pinned", () => {
  it("market on open, paper: the preview's and the send's requests byte for byte, and every word", async () => {
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: { ...PASSED, order_ref: "me-20261202-GLDM-BUY", est_price: 71.8, price_src: "IBKR quote at t (delayed)" } },
      "/api/ticket/send": { body: { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" } },
    });
    const t = mount("/ticket?symbol=gldm&side=BUY&shares=3");
    await flush();
    expect(t.said()).toMatchSnapshot("before a preview");
    t.set("symbol", " gldm ");
    await t.preview();
    expect(t.said()).toMatchSnapshot("passed, paper");
    t.send.click();
    await flush();
    expect(t.said()).toMatchSnapshot("sent");
    expect(calls).toEqual([
      "GET /api/ticket/drafts same-origin",
      `POST /api/ticket/preview same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo"}`,
      `POST /api/ticket/send same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":false}`,
    ]);
  });

  it("a limit sale: its price in the body; a sale that closes or reduces is said", async () => {
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": [
        { body: { ...PASSED, book: { cash: 10, held: 3, reduces: true, closes: true, src: "b" } } },
        { body: { ...PASSED, book: { cash: 10, held: 5, reduces: true, closes: false, src: "b" }, notices: ["SPY is on your exclusion list \"x\"."], broker: { ...PASSED.broker, warning: "Order price is far from the last" } } },
      ],
    });
    const t = mount("/ticket");
    await flush();
    t.set("symbol", "spy");
    t.side("SELL");
    t.set("shares", "3");
    t.type("limit");
    t.set("limit_price", "71.8");
    await t.preview();
    expect(t.said()).toMatchSnapshot("closes");
    t.set("limit_price", "71.80");
    expect(t.said().send).toBe("Send (paper) [off]");
    await t.preview();
    expect(t.said()).toMatchSnapshot("reduces, a notice, IBKR's warning");
    expect(calls).toEqual([
      "GET /api/ticket/drafts same-origin",
      `POST /api/ticket/preview same-origin ${HEAD} {"symbol":"SPY","side":"SELL","shares":3,"order_type":"limit","limit_price":71.8}`,
      `POST /api/ticket/preview same-origin ${HEAD} {"symbol":"SPY","side":"SELL","shares":3,"order_type":"limit","limit_price":71.8}`,
    ]);
  });

  it("live: Send (LIVE) in its colour; the live Gateway starting is said and Send stays off", async () => {
    stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": [{ body: { ...PASSED, mode: "live" } }, { body: { passed: false, sent: false, reason: "live_gateway_starting", detail: "your book is live: the live Gateway is starting for the ticket" } }],
    });
    const t = mount("/ticket?symbol=GLDM&shares=1");
    await flush();
    await t.preview();
    expect(t.said()).toMatchSnapshot("passed, live");
    await t.preview();
    expect(t.said()).toMatchSnapshot("live Gateway starting");
  });

  it("a refusal, a server error, a check on the page: each said, nothing sent", async () => {
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": [
        { body: { passed: false, reason: "over_order_limit", detail: "$9,000.00 is over the $7,500.00 per order", value: 9000, est_price: 90, price_src: "q", book: { cash: 5000, held: 0, src: "b" }, mode: "paper" } },
        { status: 400, body: { error: "no price for ZZZ to run the checks on (no quote); use a limit order" } },
      ],
    });
    const t = mount("/ticket?symbol=GLDM&shares=100");
    await flush();
    await t.preview();
    expect(t.said()).toMatchSnapshot("refused");
    t.set("symbol", "ZZZ");
    await t.preview();
    expect(t.said()).toMatchSnapshot("server error");
    t.set("shares", "1.5");
    await t.preview();
    expect(t.said()).toMatchSnapshot("whole shares");
    t.set("shares", "2");
    t.type("limit");
    await t.preview();
    expect(t.said()).toMatchSnapshot("no limit price");
    t.set("symbol", "");
    await t.preview();
    expect(t.said()).toMatchSnapshot("no symbol");
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toEqual([]);
    expect(calls.filter((c) => c.includes("/api/ticket/preview"))).toHaveLength(2);
  });

  it("a change after the Preview takes Send away; a double click sends once", async () => {
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: PASSED },
      "/api/ticket/send": { body: { sent: true, unknown: true, order_ref: "me-20261202-GLDM-BUY", detail: "no answer" } },
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    t.set("shares", "4");
    expect(t.said().send).toBe("Send (paper) [off]");
    t.send.disabled = false;
    t.send.click();
    await flush();
    expect(calls.filter((c) => c.includes("/send"))).toEqual([]);
    await t.preview();
    t.send.click();
    t.send.click();
    await flush();
    expect(t.said()).toMatchSnapshot("sent, answer unknown");
    expect(calls.filter((c) => c.includes("/send"))).toEqual([`POST /api/ticket/send same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":4,"order_type":"moo","expected_mode":"paper","go_ahead":false}`]);
  });

  it("an excluded ticker: Go ahead sends once more with go_ahead; two quick taps of Go ahead send once and say it once", async () => {
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: PASSED },
      "/api/ticket/send": [
        { body: { sent: false, need_go_ahead: true, detail: "GLDM is on your exclusion list \"Gold\". Press Go ahead to trade it once." } },
        { body: { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" } },
        { body: { sent: false, order_ref: "me-20261202-GLDM-BUY", reason: "working_order", detail: "reference me-20261202-GLDM-BUY was already used for this session day" } },
      ],
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    t.send.click();
    await flush();
    expect(t.said()).toMatchSnapshot("need go ahead");
    const go = [...t.root.querySelectorAll("button")].find((b) => b.textContent === "Go ahead") as HTMLButtonElement;
    go.click();
    go.click();
    await flush();
    expect(t.said()).toMatchSnapshot("sent once");
    go.click();
    await flush();
    expect(calls.filter((c) => c.includes("/send"))).toEqual([
      `POST /api/ticket/send same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":false}`,
      `POST /api/ticket/send same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":true}`,
    ]);
  });

  it("a send the server refuses before the engine (no fresh preview) is said above", async () => {
    stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: PASSED },
      "/api/ticket/send": { status: 400, body: { error: "preview this ticket first (Preview runs every check and IBKR's what-if); then send" } },
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    t.send.click();
    await flush();
    expect(t.said()).toMatchSnapshot("server wants a preview");
  });

  it("Claude's draft: filled in, then used up once sent", async () => {
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [{ id: 7, symbol: "GLDM", side: "SELL", shares: 3, order_type: "limit", limit_price: 72.5, note: "a note" }] } },
      "/api/ticket/preview": { body: PASSED },
      "/api/ticket/send": { body: { sent: true, order_ref: "me-20261202-GLDM-SELL", status: "Submitted" } },
    });
    const t = mount("/ticket?draft=7");
    await flush();
    expect(t.said()).toMatchSnapshot("filled from the draft");
    expect(t.root.firstElementChild!.textContent).toMatchSnapshot("the drafts");
    await t.preview();
    t.send.click();
    await flush();
    expect(calls).toEqual([
      "GET /api/ticket/drafts same-origin",
      `POST /api/ticket/preview same-origin ${HEAD} {"symbol":"GLDM","side":"SELL","shares":3,"order_type":"limit","limit_price":72.5}`,
      `POST /api/ticket/send same-origin ${HEAD} {"symbol":"GLDM","side":"SELL","shares":3,"order_type":"limit","limit_price":72.5,"expected_mode":"paper","go_ahead":false}`,
      `POST /api/ticket/drafts/7/dismiss same-origin ${HEAD} {}`,
      "GET /api/ticket/drafts same-origin",
    ]);
  });

  it("one ticket logic: the checks, the calls and the words live only in ibkrticket.ts", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const src = (f: string) => fs.readFileSync(`${(globalThis as any).process.cwd()}/src/${f}`, "utf8") as string;
    const words = [
      "/api/ticket/preview",
      "/api/ticket/send",
      "Type a symbol.",
      "IBKR takes whole shares only",
      "A limit order needs a limit price.",
      "Running the engine's checks",
      "Preview: every check passed",
      "Send (LIVE)",
      "Send (paper)",
      "Go ahead",
      "will not be resent",
      "mode not read",
      "Market on open (by 9:15 am)",
    ];
    const one = src("ibkrticket.ts");
    for (const w of words) expect(one, w).toContain(w);
    for (const f of ["pages/ticket.ts", "pages/workspace.ts", "pages/market.ts", "pages/single.ts", "chart.ts", "orderbox.ts"]) {
      const s = src(f);
      for (const w of words) expect(s, `${f}: ${w}`).not.toContain(w);
    }
  });

  it("the page's own words: the form, its labels, its ?", async () => {
    stub({ "/api/ticket/drafts": { body: { drafts: [] } } });
    const t = mount("/ticket");
    await flush();
    expect(t.root.innerHTML).toMatchSnapshot("the page");
  });

  it("a field changed while the Preview is on its way: no lit Send, and it is said", async () => {
    let answer: () => void = () => {};
    const later = new Promise<void>((r) => (answer = r));
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      calls.push(`${init?.method ?? "GET"} ${path}`);
      if (path === "/api/ticket/preview") await later;
      return new Response(JSON.stringify(path === "/api/ticket/preview" ? PASSED : { drafts: [] }), { status: 200 });
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    t.form.dispatchEvent(new Event("submit", { cancelable: true }));
    await flush();
    t.set("shares", "4");
    answer();
    await flush();
    expect(t.said().send).toBe("Send (paper) [off]");
    expect(t.said().out).toBe("Changed since the Preview: preview again.");
    t.send.disabled = false;
    t.send.click();
    await flush();
    expect(calls.filter((c) => c.includes("/send"))).toEqual([]);
  });
});

describe("one order at a time on the ticket page", () => {
  const ASK = { sent: false, need_go_ahead: true, detail: "GLDM is on your exclusion list \"Gold\". Press Go ahead to trade it once." };
  const SENT = { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" };
  const sends = (calls: string[]) => calls.filter((c) => c.includes("/api/ticket/send")).map((c) => c.split(`${HEAD} `)[1]);
  function later() {
    let go: () => void = () => {};
    const p = new Promise<void>((r) => (go = r));
    return { p, go: () => go() };
  }
  const goAhead = (root: HTMLElement) => [...root.querySelectorAll("button")].find((b) => b.textContent === "Go ahead") as HTMLButtonElement | undefined;

  it("a Go ahead sends the order its line names, never what the form came to hold while the Send was out", async () => {
    const h = later();
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: PASSED },
      "/api/ticket/send": [{ body: ASK, hold: h.p }, { body: SENT }],
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    t.send.click();
    await flush();
    for (const n of ["symbol", "shares", "order_type"]) expect(t.input(n).disabled, n).toBe(true);
    const pv = t.form.querySelector('button[type="submit"]') as HTMLButtonElement;
    expect(pv.disabled).toBe(true);
    if (!t.input("shares").disabled) t.set("shares", "4");
    if (!pv.disabled) await t.preview();
    h.go();
    await flush();
    expect(t.input("shares").disabled).toBe(false);
    expect(pv.disabled).toBe(false);
    expect(t.said().out?.startsWith(`${ASK.detail} Go ahead`)).toBe(true);
    expect(t.said().send).toBe("Send (paper) [off]");
    goAhead(t.root)!.click();
    await flush();
    expect(sends(calls)).toEqual([
      '{"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":false}',
      '{"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":true}',
    ]);
    expect(calls.filter((c) => c.includes("/api/ticket/preview"))).toHaveLength(1);
  });

  it("a Go ahead on show gives way to words once the form moves off its order; nothing is left that does nothing", async () => {
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: PASSED },
      "/api/ticket/send": { body: ASK },
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    t.send.click();
    await flush();
    const go = goAhead(t.root)!;
    t.set("shares", "4");
    expect(go.isConnected).toBe(false);
    expect(goAhead(t.root)).toBeUndefined();
    expect(t.said().out).toContain("Go ahead is not offered: the form no longer holds this order. Preview it again.");
    go.click();
    await flush();
    expect(sends(calls)).toHaveLength(1);
  });

  it("a Preview answer that comes while a Send is awaited is dropped; after Sent nothing is lit that cannot act", async () => {
    const h = later();
    const p = later();
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": [{ body: PASSED }, { body: { ...PASSED, notices: ["the second Preview's answer"] }, hold: p.p }],
      "/api/ticket/send": { body: SENT, hold: h.p },
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    t.form.dispatchEvent(new Event("submit", { cancelable: true }));
    await flush();
    t.send.click();
    await flush();
    p.go();
    await flush();
    expect(t.said().out).not.toContain("the second Preview's answer");
    expect(t.said().send).toBe("Send (paper) [off]");
    h.go();
    await flush();
    expect(t.said()).toEqual({ out: "Sent: me-20261202-GLDM-BUY (PreSubmitted).", send: "Send (paper) [off]" });
    expect(goAhead(t.root)).toBeUndefined();
    expect(sends(calls)).toEqual(['{"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":false}']);
  });
});

describe("more than one order a day in your own book", () => {
  const UNCLEAR = "An earlier order of this symbol and side today has no clear answer: look at Orders (me-20261202-GLDM-BUY, unknown).";
  const sends = (calls: string[]) => calls.filter((c) => c.includes("/api/ticket/send")).map((c) => c.split(`${HEAD} `)[1]);

  it("an earlier order with no clear answer: Send anyway must be ticked, and only then is unclear_ok sent", async () => {
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: { ...PASSED, order_ref: "me-20261202-GLDM-BUY-2", notices: [UNCLEAR], need_unclear_ok: true } },
      "/api/ticket/send": [
        { body: { sent: false, need_unclear_ok: true, detail: `${UNCLEAR} Tick "Send anyway" on the Preview to go on.` } },
        { body: { sent: true, order_ref: "me-20261202-GLDM-BUY-2", status: "PreSubmitted" } },
      ],
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    expect(t.said().out).toContain(UNCLEAR);
    const tick = t.root.querySelector('input[name="unclear_ok"]') as HTMLInputElement;
    expect(tick.closest("label")?.textContent).toBe(" Send anyway");
    t.send.click();
    await flush();
    expect(t.root.textContent).toContain('Tick "Send anyway" on the Preview to go on.');
    expect(t.said().send).toBe("Send (paper) [on]");
    tick.checked = true;
    t.send.click();
    await flush();
    expect(t.said().out).toContain("Sent: me-20261202-GLDM-BUY-2 (PreSubmitted).");
    expect(sends(calls)).toEqual([
      '{"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":false}',
      '{"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":false,"unclear_ok":true}',
    ]);
  });

  it("an order that turned unclear after the Preview: the answer says Preview again, no tick, Send stays off", async () => {
    const AGAIN = `Preview again: the earlier order's warning was not shown. ${UNCLEAR}`;
    const calls = stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: { ...PASSED, order_ref: "me-20261202-GLDM-BUY-2" } },
      "/api/ticket/send": { body: { sent: false, reason: "working_order", detail: AGAIN } },
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    expect(t.root.querySelector('input[name="unclear_ok"]')).toBeNull();
    t.send.click();
    await flush();
    expect(t.said().out).toContain(`Not sent: ${AGAIN} (working_order)`);
    expect(t.root.querySelector('input[name="unclear_ok"]')).toBeNull();
    expect(t.said().send).toBe("Send (paper) [off]");
    t.send.click();
    await flush();
    expect(sends(calls)).toEqual(['{"symbol":"GLDM","side":"BUY","shares":3,"order_type":"moo","expected_mode":"paper","go_ahead":false}']);
  });

  it("an order sent under another number than its Preview named is said", async () => {
    stub({
      "/api/ticket/drafts": { body: { drafts: [] } },
      "/api/ticket/preview": { body: { ...PASSED, order_ref: "me-20261202-GLDM-BUY-2" } },
      "/api/ticket/send": { body: { sent: true, order_ref: "me-20261202-GLDM-BUY-3", status: "PreSubmitted" } },
    });
    const t = mount("/ticket?symbol=GLDM&shares=3");
    await flush();
    await t.preview();
    t.send.click();
    await flush();
    expect(t.said().out).toBe("Sent: me-20261202-GLDM-BUY-3 (PreSubmitted). The Preview said me-20261202-GLDM-BUY-2: another order took that reference first.");
  });
});
