import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { st } from "./chartlibstub";
import { chartPanel, workspace } from "../src/pages/workspace";
import { ticket } from "../src/pages/ticket";
import { market } from "../src/pages/market";
import { singlePanel } from "../src/pages/single";
import { setBusFactory } from "../src/windows";
import { chartPrice, bookMarks, workingWords, BOX_WORDS } from "../src/orderbox";
import { NOT_OFFERED } from "../src/ibkrticket";
import { halfHours } from "./chartlibstub";

const HEAD = '{"content-type":"application/json","x-station":"1"}';
const LATE = "IBKR bars, about 15 minutes late";

function bars(close = 32.63) {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 8, 1); t <= Date.UTC(2026, 11, 1); t += 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.push({ time: d.toISOString().slice(0, 10), open: 31, high: 33, low: 30, close, volume: 1000 });
  }
  return out;
}

const PASSED = (mode = "paper") => ({
  passed: true,
  order_ref: "me-20261202-GLDM-BUY",
  value: 95.4,
  est_price: 31.8,
  price_src: "your limit price",
  est_cost: 1,
  est_cost_src: "the cost model",
  broker: { status: "PreSubmitted", commission: 1, initial_margin_change: 0, warning: null, notices: [], src: "IBKR what-if preview (nothing placed)" },
  notices: [],
  book: { cash: 5000, held: 0, reduces: false, closes: false, src: "table books, row strategy=me mode=paper" },
  mode,
});

const DESK = {
  books: [
    {
      strategy: "me",
      mode: "paper",
      positions: [{ symbol: "GLDM", shares: 10, avg_price: 31.2, last_close: 32.5, src: "table positions, row strategy=me mode=paper symbol=GLDM", last_close_src: "table bars" }],
      working: [
        { id: 41, side: "SELL", symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4, status: "working", src: "table orders, row id=41" },
        { id: 42, side: "BUY", symbol: "GLDM", shares: 2, order_type: "MOO", limit_price: null, status: "sending", src: "table orders, row id=42" },
        { id: 43, side: "BUY", symbol: "SPY", shares: 1, order_type: "LMT", limit_price: 35, status: "working", src: "table orders, row id=43" },
      ],
    },
    { strategy: "me", mode: "live", positions: [{ symbol: "GLDM", shares: 3, avg_price: 35, src: "table positions, row strategy=me mode=live symbol=GLDM" }], working: [] },
    { strategy: "bot1", mode: "paper", positions: [{ symbol: "GLDM", shares: 50, avg_price: 30, src: "x" }], working: [] },
  ],
};

type Answer = { status?: number; body: unknown };

function held() {
  let go: () => void = () => {};
  const p = new Promise<void>((r) => (go = r));
  return { p, go: () => go() };
}

const INFO = (symbol: string) => ({
  symbol,
  name: `${symbol} fund`,
  sec_type: "STK",
  kind: "fund",
  details_src: "IBKR contract details",
  quote: { last: 32.6, bid: 32.5, ask: 32.7, close: 32.4, src: "IBKR quote", words: "Delayed", state: "delayed" },
  brokers: { ibkr: "Interactive Brokers", kalshi: "not on Kalshi" },
  ticket: "yes",
});

type Opts = {
  mode?: string | null;
  preview?: Answer[];
  send?: Answer[];
  desk?: unknown;
  hold?: Promise<void>;
  liveHold?: Promise<void>;
  previewHold?: Promise<void>;
  bars?: Record<string, { close: number; hold?: Promise<void> }>;
  schwab?: boolean;
  steps?: Record<string, unknown>;
  stepHold?: Promise<void>;
};

function server(o: Opts = {}) {
  const calls: string[] = [];
  const preview = o.preview ?? [{ body: PASSED(o.mode ?? "paper") }];
  const send = o.send ?? [{ body: { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" } }];
  const next = (a: Answer[]) => (a.length > 1 ? (a.shift() as Answer) : a[0]);
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const m = init.method ?? "GET";
    calls.push(m === "GET" ? `GET ${path}` : `${m} ${path} ${init.credentials} ${JSON.stringify(init.headers)} ${init.body}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path.startsWith("/api/market/bars")) {
      const sym = new URLSearchParams(path.split("?")[1]).get("symbol") ?? "GLDM";
      const b = o.bars?.[sym];
      if (b?.hold) await b.hold;
      return ok({ symbol: sym, bars: /[?&]size=1d(&|$)/.test(path) ? bars(b?.close) : halfHours(b?.close), src: "made-up bars", read_at_utc: "2026-12-01T16:00:00Z" });
    }
    if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
    if (path.startsWith("/api/schwab/chart") && o.schwab) return ok({ signed_in: true, offers: [], words: null });
    if (path === "/api/live") {
      if (o.liveHold) await o.liveHold;
      return o.mode === null ? ok({ error: "the program did not answer" }, 500) : ok({ modes: { me: { mode: o.mode ?? "paper" } } });
    }
    if (path === "/api/workspace") return ok(o.desk ?? DESK);
    if (path === "/api/ticket/preview") {
      const a = next(preview);
      if (o.previewHold) await o.previewHold;
      return ok(a.body, a.status);
    }
    if (path === "/api/ticket/send") {
      const a = next(send);
      if (o.hold) await o.hold;
      return ok(a.body, a.status);
    }
    if (path === "/api/ticket/cancel" || path.startsWith("/api/ticket/change/") || path.startsWith("/api/ticket/price/")) {
      if (o.stepHold) await o.stepHold;
      return ok(o.steps?.[path] ?? { error: "no answer set" }, o.steps?.[path] ? 200 : 400);
    }
    if (path.startsWith("/api/ticket/drafts")) return ok({ drafts: [] });
    if (path.startsWith("/api/watchlists")) return ok({ lists: [] });
    if (path.startsWith("/api/quotes")) return ok({ quotes: {} });
    if (path.startsWith("/api/news")) return ok({ items: [], sources: [], my_symbols: [] });
    if (path.startsWith("/api/market/info")) return ok(INFO(new URLSearchParams(path.split("?")[1]).get("symbol") ?? ""));
    if (path.startsWith("/api/market/search")) return ok({ matches: [{ symbol: "SPY", sec_type: "STK", kind: "fund", exchange: "ARCA", currency: "USD", description: "" }], src: "IBKR search" });
    return ok({ error: "no such endpoint" }, 404);
  });
  return calls;
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function mount(symbol = "GLDM") {
  const panel = await chartPanel({ symbol, state: { range: "1Y", size: "1D" }, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
  document.body.append(panel.el);
  await panel.show(symbol);
  await settle();
  const c = st.charts[st.charts.length - 1];
  const el = panel.el;
  const q = <T extends Element>(s: string) => el.querySelector(s) as unknown as T;
  const box = () => q<HTMLElement>("aside.obox");
  const form = () => q<HTMLFormElement>("form.ob-form");
  const send = () => [...box().querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
  const input = (n: string) => form().elements.namedItem(n) as HTMLInputElement;
  const set = (n: string, v: string) => {
    input(n).value = v;
    input(n).dispatchEvent(new Event("input", { bubbles: true }));
  };
  const side = (v: "BUY" | "SELL") => {
    const r = form().querySelector(`input[name="side"][value="${v}"]`) as HTMLInputElement;
    r.checked = true;
    r.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const type = (v: string) => {
    const s = form().querySelector("select") as HTMLSelectElement;
    s.value = v;
    s.dispatchEvent(new Event("change", { bubbles: true }));
    s.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const preview = async () => {
    form().dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
  };
  const clickAt = (price: number) => c.click?.({ point: { x: 100, y: (40 - price) * 30 }, paneIndex: 0, logical: 3 });
  const drag = (price: number) => {
    const tag = q<HTMLElement>('.cv-mark[data-key="order"] .cv-mark-tag');
    tag.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientY: (40 - 31) * 30 }));
    tag.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientY: (40 - price) * 30 }));
    tag.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
  };
  const buy = q<HTMLAnchorElement>("a.buy");
  const sell = q<HTMLAnchorElement>("a.sell");
  const out = () => q<HTMLElement>(".ob-out").textContent ?? "";
  const marks = () => [...el.querySelectorAll(".cv-mark")].filter((m) => !(m as HTMLElement).hidden).map((m) => m.querySelector(".cv-mark-label")!.textContent);
  return { panel, el, c, box, form, send, input, set, side, type, preview, clickAt, drag, buy, sell, out, marks };
}

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  history.replaceState(null, "", "/");
  localStorage.clear();
});

describe("the order box is the regular ticket", () => {
  it("BUY opens the box with that side; its Preview and Send send exactly what the ticket page sends for the same order", async () => {
    let calls = server();
    history.replaceState(null, "", "/ticket?symbol=GLDM&side=BUY&shares=3");
    const root = document.createElement("div");
    document.body.append(root);
    ticket(root);
    await settle();
    const tf = root.querySelector("form.ticket") as HTMLFormElement;
    const ts = tf.querySelector("select") as HTMLSelectElement;
    ts.value = "limit";
    ts.dispatchEvent(new Event("change"));
    (tf.elements.namedItem("limit_price") as HTMLInputElement).value = "31.80";
    tf.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Send (paper)") as HTMLButtonElement).click();
    await settle();
    const fromTicket = calls.filter((c) => c.includes("/api/ticket/") && !c.includes("drafts"));
    root.remove();
    history.replaceState(null, "", "/");

    calls = server();
    const b = await mount();
    expect(b.box().hidden).toBe(true);
    b.buy.click();
    await settle();
    expect(b.box().hidden).toBe(false);
    expect((b.form().querySelector('input[value="BUY"]') as HTMLInputElement).checked).toBe(true);
    b.set("shares", "3");
    b.clickAt(31.8012);
    expect(b.input("limit_price").value).toBe("31.80");
    await b.preview();
    expect(b.send().disabled).toBe(false);
    expect(b.send().textContent).toBe("Send (paper)");
    b.send().click();
    await settle();
    const fromBox = calls.filter((c) => c.includes("/api/ticket/"));
    expect(fromBox).toEqual(fromTicket);
    expect(fromBox).toEqual([
      `POST /api/ticket/preview same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":3,"order_type":"limit","limit_price":31.8}`,
      `POST /api/ticket/send same-origin ${HEAD} {"symbol":"GLDM","side":"BUY","shares":3,"order_type":"limit","limit_price":31.8,"expected_mode":"paper","go_ahead":false}`,
    ]);
    expect(b.out()).toBe("BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).");
  });

  it("SELL opens it on the sell side; the box offers only the ticket's two order types and says what a click does", async () => {
    server();
    const b = await mount();
    b.sell.click();
    await settle();
    expect((b.form().querySelector('input[value="SELL"]') as HTMLInputElement).checked).toBe(true);
    expect([...b.form().querySelectorAll<HTMLOptionElement>('select[name="order_type"] option')].map((x) => [x.value, x.textContent])).toEqual([
      ["moo", "Market on open (by 9:15 am)"],
      ["limit", "Limit, for the day (market hours)"],
    ]);
    expect(b.box().textContent).toContain(BOX_WORDS);
    expect(b.input("symbol").value).toBe("GLDM");
    expect(b.input("symbol").readOnly).toBe(true);
    expect(b.el.querySelector(".ob-at")?.textContent).toBe("Order at: Interactive Brokers · your book · PAPER");
  });

  it("Send is off until a Preview of exactly this order passes; a click on Send then does nothing", async () => {
    const calls = server({ preview: [{ body: { ...PASSED(), passed: false, reason: "over_order_limit", detail: "over" } }] });
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    expect(b.send().disabled).toBe(true);
    b.send().disabled = false;
    b.send().click();
    await settle();
    await b.preview();
    expect(b.send().disabled).toBe(true);
    expect(b.out()).toContain("over_order_limit: over");
    b.send().disabled = false;
    b.send().click();
    await settle();
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toEqual([]);
  });

  it("every change makes the Preview stale at once and says so: side, shares, type, price, a click, a drag, a LINK", async () => {
    const changes: [string, (b: Awaited<ReturnType<typeof mount>>) => Promise<void> | void][] = [
      ["side", (b) => b.side("SELL")],
      ["shares", (b) => b.set("shares", "4")],
      ["type", (b) => b.type("moo")],
      ["price", (b) => b.set("limit_price", "31.85")],
      ["a click on the chart", (b) => b.clickAt(32.2)],
      ["a drag of the amber line", (b) => b.drag(32.4)],
      ["BUY again", (b) => void b.sell.click()],
      ["a LINK to another symbol", (b) => b.panel.show("SPY")],
    ];
    for (const [what, change] of changes) {
      const calls = server();
      const b = await mount();
      b.buy.click();
      await settle();
      b.set("shares", "3");
      b.set("limit_price", "31.80");
      await b.preview();
      expect(b.send().disabled, what).toBe(false);
      await change(b);
      await settle();
      expect(b.send().disabled, what).toBe(true);
      expect(b.out(), what).toMatch(/preview again\.$/);
      b.send().disabled = false;
      b.send().click();
      await settle();
      expect(calls.filter((c) => c.includes("/api/ticket/send")), what).toEqual([]);
      b.panel.stop();
      document.body.replaceChildren();
      vi.unstubAllGlobals();
    }
  });

  it("a LINK to another symbol under a previewed order: the symbol follows, the price is cleared, and it is said", async () => {
    server();
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    await b.panel.show("SPY");
    await settle();
    expect(b.input("symbol").value).toBe("SPY");
    expect(b.input("limit_price").value).toBe("");
    expect(b.out()).toBe("The chart now shows SPY: the limit price is cleared; preview again.");
    expect(b.send().disabled).toBe(true);
  });

  it("a click and a drag on the chart make no request of any kind; with FROM CHART off a click sets nothing", async () => {
    const calls = server();
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    await settle();
    const before = calls.length;
    b.clickAt(31.5);
    b.drag(32.25);
    b.clickAt(33.1);
    await settle();
    expect(calls.length).toBe(before);
    expect(b.input("limit_price").value).toBe("33.10");
    const pick = b.box().querySelector(".ob-pick") as HTMLButtonElement;
    expect(pick.getAttribute("aria-pressed")).toBe("true");
    pick.click();
    b.clickAt(31.0);
    await settle();
    expect(b.input("limit_price").value).toBe("33.10");
    expect(calls.length).toBe(before);
  });

  it("a drawing tool picked turns FROM CHART off; FROM CHART on puts the tools back to the crosshair", async () => {
    server();
    const b = await mount();
    b.buy.click();
    await settle();
    const pick = b.box().querySelector(".ob-pick") as HTMLButtonElement;
    expect(pick.getAttribute("aria-pressed")).toBe("true");
    const level = b.el.querySelector('.draw-bar button[title="Level"]') as HTMLButtonElement;
    level.click();
    expect(level.getAttribute("aria-pressed")).toBe("true");
    expect(pick.getAttribute("aria-pressed")).toBe("false");
    expect(b.box().textContent).toContain("off: clicks go to the chart");
    b.clickAt(32.0);
    expect(b.input("limit_price").value).toBe("");
    pick.click();
    expect(pick.getAttribute("aria-pressed")).toBe("true");
    expect(level.getAttribute("aria-pressed")).toBe("false");
    expect((b.el.querySelector('.draw-bar button[title="Crosshair"]') as HTMLButtonElement).getAttribute("aria-pressed")).toBe("true");
    b.clickAt(32.0);
    expect(b.input("limit_price").value).toBe("32.00");
  });

  it("two quick taps of Send send once; two boxes each send once and the server refuses the second by its order reference", async () => {
    const calls = server({
      send: [
        { body: { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" } },
        { body: { sent: false, order_ref: "me-20261202-GLDM-BUY", reason: "working_order", detail: "reference me-20261202-GLDM-BUY was already used for this session day" } },
      ],
    });
    const a = await mount();
    const b = await mount();
    for (const x of [a, b]) {
      x.buy.click();
      await settle();
      x.set("shares", "3");
      x.set("limit_price", "31.80");
      await x.preview();
    }
    a.send().click();
    a.send().click();
    await settle();
    b.send().click();
    await settle();
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toHaveLength(2);
    expect(a.out()).toBe("BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).");
    expect(b.out()).toBe("BUY 3 GLDM LIMIT 31.80 · Not sent: reference me-20261202-GLDM-BUY was already used for this session day (working_order)");
    a.send().click();
    await settle();
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toHaveLength(2);
  });
});

describe("one order at a time through the ticket logic", () => {
  const ASK = { body: { sent: false, need_go_ahead: true, detail: "GLDM is on your exclusion list \"Gold\". Press Go ahead to trade it once." } };
  const SENT = { body: { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" } };
  const ORDER = '{"symbol":"GLDM","side":"BUY","shares":3,"order_type":"limit","limit_price":31.8';
  const sends = (calls: string[]) => calls.filter((c) => c.includes("/api/ticket/send")).map((c) => c.split(`${HEAD} `)[1]);
  const previews = (calls: string[]) => calls.filter((c) => c.includes("/api/ticket/preview"));

  async function sendFromBox(b: Awaited<ReturnType<typeof mount>>) {
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    expect(b.send().disabled).toBe(false);
    b.send().click();
    await settle();
  }

  async function tryChange(b: Awaited<ReturnType<typeof mount>>) {
    if (!b.input("shares").disabled) b.set("shares", "5");
    const pv = b.form().querySelector('button[type="submit"]') as HTMLButtonElement;
    if (!pv.disabled) await b.preview();
    b.clickAt(30.5);
    b.drag(30.25);
    b.buy.click();
    b.sell.click();
    await settle();
  }

  it("a Go ahead sends the order its line names, never what the form came to hold while the Send was out", async () => {
    const h = held();
    const calls = server({ hold: h.p, send: [ASK, SENT] });
    const b = await mount();
    await sendFromBox(b);
    for (const n of ["symbol", "shares", "limit_price", "order_type"]) expect(b.input(n).disabled, n).toBe(true);
    expect((b.form().querySelector('button[type="submit"]') as HTMLButtonElement).disabled).toBe(true);
    await tryChange(b);
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(b.send().disabled).toBe(true);
    expect(b.input("shares").value).toBe("3");
    expect(b.input("limit_price").value).toBe("31.80");
    expect(previews(calls)).toHaveLength(1);
    h.go();
    await settle();
    expect(b.input("shares").disabled).toBe(false);
    const go = b.box().querySelector(".go-ahead") as HTMLButtonElement;
    expect(go.closest(".ob-told")?.textContent).toContain("BUY 3 GLDM LIMIT 31.80 · ");
    go.click();
    go.click();
    await settle();
    expect(sends(calls)).toEqual([`${ORDER},"expected_mode":"paper","go_ahead":false}`, `${ORDER},"expected_mode":"paper","go_ahead":true}`]);
    expect(b.out()).toBe("BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).");
  });

  it("a Go ahead the box can no longer act on is not offered, and says so: the box closed and opened again while the Send was out", async () => {
    const h = held();
    const calls = server({ hold: h.p, send: [ASK] });
    const b = await mount();
    await sendFromBox(b);
    (b.box().querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    b.buy.click();
    await settle();
    h.go();
    await settle();
    expect(b.box().querySelector(".go-ahead")).toBeNull();
    expect(b.out()).toContain("BUY 3 GLDM LIMIT 31.80 · GLDM is on your exclusion list");
    expect(b.out()).toContain(NOT_OFFERED);
    expect(sends(calls)).toHaveLength(1);
  });

  it("a Go ahead on show gives way as soon as the form moves off its order; no button is left that does nothing", async () => {
    const calls = server({ send: [ASK] });
    const b = await mount();
    await sendFromBox(b);
    const go = b.box().querySelector(".go-ahead") as HTMLButtonElement;
    expect(go.isConnected).toBe(true);
    b.set("shares", "4");
    expect(go.isConnected).toBe(false);
    expect(b.box().querySelector(".go-ahead")).toBeNull();
    go.click();
    await settle();
    expect(sends(calls)).toHaveLength(1);
  });

  it("a Preview answer that comes while a Send is awaited is dropped; after Sent nothing is lit that cannot act", async () => {
    const h = held();
    const opts: Opts = { hold: h.p, preview: [{ body: PASSED() }, { body: { ...PASSED(), notices: ["the second Preview's answer"] } }] };
    const calls = server(opts);
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    const late = held();
    opts.previewHold = late.p;
    b.form().dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    expect(b.send().disabled).toBe(false);
    b.send().click();
    await settle();
    late.go();
    await settle();
    expect(b.out()).not.toContain("the second Preview's answer");
    expect(b.send().disabled).toBe(true);
    h.go();
    await settle();
    expect(b.out()).toBe("BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).");
    expect(b.send().disabled).toBe(true);
    expect(b.box().querySelector(".go-ahead")).toBeNull();
    b.send().click();
    await settle();
    expect(previews(calls)).toHaveLength(2);
    expect(sends(calls)).toEqual([`${ORDER},"expected_mode":"paper","go_ahead":false}`]);
  });
});

describe("the page's grow mark", () => {
  it("a box left behind cannot take it from a newer box when its timer finds it gone", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      server();
      const app = document.createElement("div");
      app.id = "app";
      document.body.append(app);
      const a = await mount();
      app.append(a.el);
      a.buy.click();
      await settle();
      expect(app.classList.contains("ob-open")).toBe(true);
      a.el.remove();
      const b = await mount();
      app.append(b.el);
      b.buy.click();
      await settle();
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(app.classList.contains("ob-open")).toBe(true);
      (b.box().querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
      expect(app.classList.contains("ob-open")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("a Send's answer is brought into view as a Preview's is", () => {
  it("a Go ahead line, an error and a kept answer above the chart", async () => {
    const seen: Element[] = [];
    (Element.prototype as any).scrollIntoView = function (this: Element) {
      seen.push(this);
    };
    try {
      const h = held();
      server({
        hold: h.p,
        send: [
          { body: { sent: false, need_go_ahead: true, detail: "GLDM is on your exclusion list \"Gold\". Press Go ahead to trade it once." } },
          { status: 400, body: { error: "preview this ticket first" } },
          { body: { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" } },
        ],
      });
      h.go();
      const b = await mount();
      b.buy.click();
      await settle();
      b.set("shares", "3");
      b.set("limit_price", "31.80");
      await b.preview();
      b.send().click();
      await settle();
      const ask = b.box().querySelector(".go-ahead")?.closest(".ob-told") as HTMLElement;
      expect(seen).toContain(ask);
      (ask.querySelector(".go-ahead") as HTMLButtonElement).click();
      await settle();
      const err = [...b.box().querySelectorAll(".ob-told")].find((x) => x.textContent?.includes("preview this ticket first")) as HTMLElement;
      expect(seen).toContain(err);
      await b.preview();
      b.send().click();
      (b.box().querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
      await settle();
      const kept = b.el.querySelector(".ob-toldhost .ob-told") as HTMLElement;
      expect(kept.textContent).toContain("BUY 3 GLDM LIMIT 31.80 · Sent:");
      expect(seen).toContain(kept);
    } finally {
      delete (Element.prototype as any).scrollIntoView;
    }
  });
});

describe("an order that was sent is always told, whatever happens to the page meanwhile", () => {
  const WSDESK = {
    now: "2026-12-02T16:00:00Z",
    mode: "paper",
    pause: false,
    connection: { ok: true },
    disk: { state: "ok" },
    settings_notes: [],
    refused: {},
    halts: [],
    clock: { ny_day: "WED 2 DEC", open: true, words: "NY OPEN" },
    plans: [],
    orders: [],
    books: DESK.books.map((b) => ({ money: 5000, cash: 5000, value: 5000, value_src: "table books", autonomy: "auto", autonomy_src: "x", ...b })),
  };
  const GO_AHEAD = { body: { sent: false, need_go_ahead: true, detail: "GLDM is on your exclusion list \"Gold\". Press Go ahead to trade it once." } };

  function links() {
    const subs = new Set<(m: any) => void>();
    setBusFactory(() => ({
      post: () => {},
      on: (fn) => {
        subs.add(fn);
        return () => subs.delete(fn);
      },
    }));
    return (symbol: string) => [...subs].forEach((f) => f({ from: "another window", link: "1", symbol }));
  }

  async function sendHeld(root: HTMLElement) {
    (root.querySelector("a.buy, button.buy") as HTMLElement).click();
    await settle();
    const form = root.querySelector("form.ob-form") as HTMLFormElement;
    for (const [n, v] of [
      ["shares", "3"],
      ["limit_price", "31.80"],
    ]) {
      const i = form.elements.namedItem(n) as HTMLInputElement;
      i.value = v;
      i.dispatchEvent(new Event("input", { bubbles: true }));
    }
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    const send = [...(root.querySelector("aside.obox") as HTMLElement).querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
    expect(send.disabled).toBe(false);
    send.click();
    await settle();
  }

  const toldText = (root: HTMLElement) => [...root.querySelectorAll(".ob-toldhost .ob-told")].map((x) => x.textContent);

  afterEach(() => setBusFactory(null));

  it("/w/chart: a LINK while the Send is on its way; the answer names the order in full above the chart", async () => {
    const fire = links();
    const h = held();
    const calls = server({ hold: h.p });
    history.replaceState(null, "", "/w/chart?symbol=GLDM&range=1Y&size=1D&link=1");
    const root = document.createElement("div");
    document.body.append(root);
    await singlePanel(root, "chart", document.createElement("div"));
    await settle();
    await sendHeld(root);
    fire("SPY");
    await settle();
    expect((root.querySelector('form.ob-form input[name="symbol"]') as HTMLInputElement).value).toBe("SPY");
    h.go();
    await settle();
    const host = root.querySelector(".ob-toldhost") as HTMLElement;
    expect(host.isConnected).toBe(true);
    expect(toldText(root)).toEqual(["BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).×"]);
    expect(host.closest("aside.obox")).toBeNull();
    expect(host.compareDocumentPosition(root.querySelector(".cv-trade")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toHaveLength(1);
  });

  it("/w/chart: an answer that asks Go ahead, after the box moved on, names the order and offers no Go ahead", async () => {
    const fire = links();
    const h = held();
    const calls = server({ hold: h.p, send: [GO_AHEAD] });
    history.replaceState(null, "", "/w/chart?symbol=GLDM&range=1Y&size=1D&link=1");
    const root = document.createElement("div");
    document.body.append(root);
    await singlePanel(root, "chart", document.createElement("div"));
    await settle();
    await sendHeld(root);
    fire("SPY");
    await settle();
    h.go();
    await settle();
    const [line] = toldText(root);
    expect(line).toContain("BUY 3 GLDM LIMIT 31.80 · ");
    expect(line).toContain("GLDM is on your exclusion list");
    expect(line).toContain(NOT_OFFERED);
    expect(root.querySelector(".go-ahead")).toBeNull();
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toHaveLength(1);
  });

  it("/w/chart: the box closed while the Send is on its way: the answer is still told", async () => {
    links();
    const h = held();
    server({ hold: h.p });
    history.replaceState(null, "", "/w/chart?symbol=GLDM&range=1Y&size=1D");
    const root = document.createElement("div");
    document.body.append(root);
    await singlePanel(root, "chart", document.createElement("div"));
    await settle();
    await sendHeld(root);
    (root.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    h.go();
    await settle();
    expect(toldText(root)).toEqual(["BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).×"]);
  });

  it("the workspace: a LINK while the Send is on its way; the answer names the order above the chart", async () => {
    const fire = links();
    const h = held();
    server({ hold: h.p, desk: WSDESK });
    history.replaceState(null, "", "/?symbol=GLDM&link=1");
    const root = document.createElement("div");
    document.body.append(root);
    await workspace(root);
    await settle();
    await sendHeld(root);
    fire("SPY");
    await settle();
    ([...root.querySelectorAll(".ws-pause button")].find((b) => b.textContent === "Show SPY") as HTMLButtonElement).click();
    await settle();
    h.go();
    await settle();
    expect(root.querySelector(".wp-strip h2#wp-chart")?.textContent).toBe("3 · CHART · SPY");
    expect(toldText(root)).toEqual(["BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).×"]);
    expect((root.querySelector(".ob-toldhost") as HTMLElement).closest(".area-chart")).not.toBeNull();
  });

  it("the Market page: a search pick rebuilds the chart while the Send is on its way; the answer is kept above it", async () => {
    links();
    const h = held();
    server({ hold: h.p });
    history.replaceState(null, "", "/market?symbol=GLDM");
    const root = document.createElement("div");
    document.body.append(root);
    await market(root);
    await settle();
    await sendHeld(root);
    const oldBox = root.querySelector("aside.obox") as HTMLElement;
    const search = root.querySelector("form.search") as HTMLFormElement;
    (search.querySelector("input") as HTMLInputElement).value = "SPY";
    search.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    (root.querySelector(".matches button") as HTMLButtonElement).click();
    await settle();
    expect(oldBox.isConnected).toBe(false);
    h.go();
    await settle();
    expect(toldText(root)).toEqual(["BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).×"]);
    expect((root.querySelector('form.ob-form input[name="symbol"]') as HTMLInputElement).value).toBe("SPY");
  });

  it("the Market page: a LINK while the Send is on its way; Go ahead is not offered for the old box", async () => {
    const fire = links();
    const h = held();
    server({ hold: h.p, send: [GO_AHEAD] });
    history.replaceState(null, "", "/market?symbol=GLDM&link=1");
    const root = document.createElement("div");
    document.body.append(root);
    await market(root);
    await settle();
    await sendHeld(root);
    fire("SPY");
    await settle();
    h.go();
    await settle();
    const [line] = toldText(root);
    expect(line).toContain("BUY 3 GLDM LIMIT 31.80 · ");
    expect(line).toContain("Not offered here");
    expect(root.querySelector(".go-ahead")).toBeNull();
  });

  it("with the box still on the order, the answer is in the box, named in full, and Go ahead acts on it", async () => {
    const calls = server({ send: [GO_AHEAD, { body: { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" } }] });
    const root = document.createElement("div");
    document.body.append(root);
    history.replaceState(null, "", "/w/chart?symbol=GLDM&range=1Y&size=1D");
    await singlePanel(root, "chart", document.createElement("div"));
    await settle();
    await sendHeld(root);
    expect(toldText(root)).toEqual([]);
    const go = root.querySelector("aside.obox .go-ahead") as HTMLButtonElement;
    expect(go.closest(".ob-told")?.textContent).toContain("BUY 3 GLDM LIMIT 31.80 · ");
    go.click();
    await settle();
    expect(root.querySelector(".ob-out")?.textContent).toBe("BUY 3 GLDM LIMIT 31.80 · Sent: me-20261202-GLDM-BUY (PreSubmitted).");
    expect(calls.filter((c) => c.includes("/api/ticket/send")).map((c) => c.endsWith('"go_ahead":true}'))).toEqual([false, true]);
  });
});

describe("after Sent, after a symbol change, after the box or window comes back, on a Schwab chart", () => {
  it("after Sent the amber line goes; one plain line until the books read the order back, then the blue working line", async () => {
    const opts: Opts = { desk: { books: [{ strategy: "me", mode: "paper", positions: [], working: [] }] } };
    server(opts);
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    expect(b.marks()).toEqual(["BUY 3 LIMIT 31.80 · not sent"]);
    b.send().click();
    await settle();
    expect(b.marks()).toEqual(["BUY 3 LIMIT 31.80 · sent: waiting for the broker's read-back"]);
    expect(b.el.querySelector('.cv-mark[data-key="sent"]')?.classList.contains("sent")).toBe(true);
    b.panel.setDesk({
      books: [
        {
          strategy: "me",
          mode: "paper",
          positions: [],
          working: [{ id: 50, order_ref: "me-20261202-GLDM-BUY", side: "BUY", symbol: "GLDM", shares: 3, order_type: "LMT", limit_price: 31.8, status: "working", src: "table orders, row id=50" }],
        },
      ],
    });
    expect(b.marks()).toEqual(["WORKING · BUY 3 LIMIT 31.80 · WORKING"]);
    b.set("shares", "4");
    expect(b.marks()).toEqual(["WORKING · BUY 3 LIMIT 31.80 · WORKING", "BUY 4 LIMIT 31.80 · not sent"]);
  });

  it("a limit that fills at once: the plain line goes when the position moves", async () => {
    server({ desk: { books: [{ strategy: "me", mode: "paper", positions: [], working: [] }] } });
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    b.send().click();
    await settle();
    expect(b.marks()).toEqual(["BUY 3 LIMIT 31.80 · sent: waiting for the broker's read-back"]);
    b.panel.setDesk({ books: [{ strategy: "me", mode: "paper", positions: [{ symbol: "GLDM", shares: 3, avg_price: 31.8, src: "p" }], working: [] }] });
    expect(b.marks()).toEqual([`POSITION · 3 shares at 31.80 · +$2.49 at 32.63, ${LATE}`]);
  });

  async function sentFromBox(desk: unknown) {
    server({ desk });
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    b.send().click();
    await settle();
    expect(b.marks()).toContain("BUY 3 LIMIT 31.80 · sent: waiting for the broker's read-back");
    return b;
  }
  const book = (positions: unknown[] = []) => ({ strategy: "me", mode: "paper", positions, working: [] });
  const row = (state: string) => ({ book: "me", side: "BUY", shares: 3, symbol: "GLDM", limit_price: 31.8, state, src: "table orders, row id=50" });

  it("the plain line goes when the order is read back as rejected or cancelled, and one line says so", async () => {
    for (const state of ["rejected", "cancelled"]) {
      const b = await sentFromBox({ books: [book()] });
      b.panel.setDesk({ mode: "paper", books: [book()], orders: [row(state)] });
      expect(b.marks()).toEqual([]);
      expect(b.out()).toContain(`BUY 3 GLDM LIMIT 31.80 · The books read it back as ${state.toUpperCase()}: look at Orders.`);
      document.body.replaceChildren();
    }
  });

  it("the plain line goes after two reads of the books without the order, and one line says so; never early when the books were not read at the Send", async () => {
    const b = await sentFromBox({ error: "not yet" });
    b.panel.setDesk({ books: [book([{ symbol: "GLDM", shares: 5, avg_price: 30, src: "p" }])] });
    expect(b.marks()).toContain("BUY 3 LIMIT 31.80 · sent: waiting for the broker's read-back");
    b.panel.setDesk({ books: [book([{ symbol: "GLDM", shares: 5, avg_price: 30, src: "p" }])] });
    expect(b.marks().some((m) => m?.includes("sent: waiting"))).toBe(false);
    expect(b.out()).toContain("BUY 3 GLDM LIMIT 31.80 · Not in the books' last two reads: look at Orders.");
    expect(b.out()).not.toMatch(/rejected|cancelled|filled/i);
  });

  it("after a symbol change no gain is shown until a price of the new symbol is in", async () => {
    const spy = held();
    server({
      desk: { books: [{ strategy: "me", mode: "paper", positions: [{ symbol: "SPY", shares: 2, avg_price: 31, src: "table positions, row strategy=me mode=paper symbol=SPY" }], working: [] }] },
      bars: { SPY: { close: 32, hold: spy.p } },
    });
    const b = await mount();
    b.buy.click();
    await settle();
    expect(b.marks()).toEqual([]);
    const showing = b.panel.show("SPY");
    await settle();
    expect(b.marks().some((m) => /[+−]\$/.test(m ?? ""))).toBe(false);
    spy.go();
    await showing;
    await settle();
    expect(b.marks()).toEqual([`POSITION · 2 shares at 31.00 · +$2.00 at 32.00, ${LATE}`]);
    const spyBook = { positions: [{ symbol: "SPY", shares: 2, avg_price: 31, src: "p" }], working: [] };
    expect(bookMarks(spyBook, "SPY", { price: 32.63, src: "the chart's last bar", symbol: "GLDM" }).map((m) => m.extra?.text)).toEqual(["no last price"]);
  });

  it("the mode is read again when the box is opened again, before anything can be previewed", async () => {
    const opts: Opts = { mode: "paper" };
    server(opts);
    const b = await mount();
    const dest = () => b.box().querySelector(".ob-dest")?.textContent;
    const previewBtn = () => b.form().querySelector('button[type="submit"]') as HTMLButtonElement;
    b.buy.click();
    await settle();
    expect(dest()).toBe("Interactive Brokers · your book · PAPER");
    (b.box().querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    opts.mode = "live";
    const l = held();
    opts.liveHold = l.p;
    b.buy.click();
    await settle();
    expect(dest()).toBe("Interactive Brokers · your book · reading the mode…");
    expect(previewBtn().disabled).toBe(true);
    expect(b.send().disabled).toBe(true);
    l.go();
    await settle();
    expect(dest()).toBe("Interactive Brokers · your book · LIVE (REAL MONEY)");
    expect(previewBtn().disabled).toBe(false);
  });

  it("the mode is read again when a hidden window is shown again; Send waits for it and goes if the mode moved", async () => {
    let hidden = false;
    Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
    try {
      const opts: Opts = { mode: "paper" };
      server(opts);
      const b = await mount();
      const dest = () => b.box().querySelector(".ob-dest")?.textContent;
      const previewBtn = () => b.form().querySelector('button[type="submit"]') as HTMLButtonElement;
      b.buy.click();
      await settle();
      b.set("shares", "3");
      b.set("limit_price", "31.80");
      await b.preview();
      expect(b.send().disabled).toBe(false);
      const back = async (mode: string) => {
        hidden = true;
        document.dispatchEvent(new Event("visibilitychange"));
        opts.mode = mode;
        const l = held();
        opts.liveHold = l.p;
        hidden = false;
        document.dispatchEvent(new Event("visibilitychange"));
        await settle();
        expect(dest()).toBe("Interactive Brokers · your book · reading the mode…");
        expect(b.send().disabled).toBe(true);
        expect(previewBtn().disabled).toBe(true);
        l.go();
        await settle();
      };
      await back("paper");
      expect(dest()).toBe("Interactive Brokers · your book · PAPER");
      expect(b.send().disabled).toBe(false);
      await back("live");
      expect(dest()).toBe("Interactive Brokers · your book · LIVE (REAL MONEY)");
      expect(b.send().disabled).toBe(true);
      expect(b.out()).toBe("The mode is now LIVE: preview again.");
    } finally {
      delete (document as any).hidden;
    }
  });

  it("on a Schwab chart a Shift, Ctrl or Cmd click, or a middle click, on BUY or SELL also asks where the order goes", async () => {
    server({ schwab: true });
    const b = await mount();
    for (const k of ["shiftKey", "ctrlKey", "metaKey"]) {
      const e = new MouseEvent("click", { bubbles: true, cancelable: true, [k]: true });
      b.buy.dispatchEvent(e);
      expect(e.defaultPrevented, k).toBe(true);
      await settle();
      expect(b.el.querySelector(".order-at"), k).not.toBeNull();
      expect(b.box().hidden, k).toBe(true);
      (b.el.querySelector('.order-at button[aria-label="Close"]') as HTMLButtonElement).click();
      expect(b.el.querySelector(".order-at"), k).toBeNull();
    }
    const mid = new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 });
    b.sell.dispatchEvent(mid);
    expect(mid.defaultPrevented).toBe(true);
    await settle();
    expect(b.el.querySelector(".order-at")?.getAttribute("aria-label")).toBe("SELL GLDM: order at");
  });
});

describe("the Preview's answer is seen before Send can be used", () => {
  it("Send comes after the answer's last line; warnings and the refusal first; brought into view; no ancestor clips or scrolls it", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css = document.createElement("style");
    css.textContent = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    document.head.append(css);
    const seen: Element[] = [];
    const into = vi.fn(function (this: Element) {
      seen.push(this);
    });
    (Element.prototype as any).scrollIntoView = into;
    try {
      server({
        preview: [
          { body: { ...PASSED(), notices: ['GLDM is on your exclusion list "Gold".'], broker: { ...PASSED().broker, warning: "Order price is far from the last" } } },
          { body: { ...PASSED(), passed: false, reason: "over_order_limit", detail: "$9,000.00 is over the $7,500.00 per order" } },
        ],
      });
      const b = await mount();
      b.buy.click();
      await settle();
      b.set("shares", "3");
      b.set("limit_price", "31.80");
      await b.preview();
      const out = b.box().querySelector(".ob-out") as HTMLElement;
      let last: Node = out;
      while (last.lastChild) last = last.lastChild;
      expect(out.contains(last) && last !== out).toBe(true);
      expect(last.compareDocumentPosition(b.send()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(b.send().disabled).toBe(false);
      const p = out.querySelector(".panel") as HTMLElement;
      const kids = [...p.children];
      const firstNote = kids.findIndex((k) => k.classList.contains("note"));
      expect(kids[firstNote].textContent).toBe('GLDM is on your exclusion list "Gold".');
      expect(kids[firstNote + 1].textContent).toBe("IBKR: Order price is far from the last");
      expect(kids[firstNote].classList.contains("warn")).toBe(true);
      expect(firstNote).toBeLessThan(kids.findIndex((k) => k.classList.contains("fields")));
      expect(seen).toContain(out);
      for (let a: Element | null = out; a; a = a.parentElement) {
        const s = getComputedStyle(a);
        for (const v of [s.overflow, s.overflowX, s.overflowY]) expect(["", "visible"], `${a.tagName}.${a.className}`).toContain(v);
      }
      await b.preview();
      const r = out.querySelector(".panel") as HTMLElement;
      const firstR = [...r.children].find((k) => k.classList.contains("note")) as HTMLElement;
      expect(firstR.textContent).toBe("over_order_limit: $9,000.00 is over the $7,500.00 per order");
      expect(firstR.classList.contains("bad")).toBe(true);
      expect(b.send().disabled).toBe(true);
      expect(out.compareDocumentPosition(b.send()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    } finally {
      css.remove();
      delete (Element.prototype as any).scrollIntoView;
    }
  });
});

describe("where the order goes, in words and colour", () => {
  it("PAPER", async () => {
    server({ mode: "paper" });
    const b = await mount();
    b.buy.click();
    await settle();
    const d = b.box().querySelector(".ob-dest") as HTMLElement;
    expect(d.textContent).toBe("Interactive Brokers · your book · PAPER");
    expect(d.classList.contains("paper")).toBe(true);
    expect(b.send().textContent).toBe("Send (paper)");
    expect(b.send().hidden).toBe(false);
  });

  it("LIVE (REAL MONEY): the line in red, Send (LIVE) after the Preview", async () => {
    server({ mode: "live" });
    const b = await mount();
    b.buy.click();
    await settle();
    const d = b.box().querySelector(".ob-dest") as HTMLElement;
    expect(d.textContent).toBe("Interactive Brokers · your book · LIVE (REAL MONEY)");
    expect(d.classList.contains("live")).toBe(true);
    expect(b.box().classList.contains("ob-live")).toBe(true);
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    expect(b.send().textContent).toBe("Send (LIVE)");
    expect(b.send().classList.contains("live")).toBe(true);
    expect(b.send().disabled).toBe(false);
  });

  it("mode not read: said, and no Send even after a Preview that passed", async () => {
    const calls = server({ mode: null });
    const b = await mount();
    b.buy.click();
    await settle();
    expect(b.box().querySelector(".ob-dest")?.textContent).toBe("Interactive Brokers · your book · mode not read");
    expect(b.send().hidden).toBe(true);
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    expect(b.send().disabled).toBe(true);
    expect(b.out()).toContain("The mode was not read: no Send from this box.");
    b.send().click();
    await settle();
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toEqual([]);
  });

  it("a Preview that ran in another mode than the box read keeps Send off", async () => {
    server({ mode: "paper", preview: [{ body: PASSED("live") }] });
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    expect(b.send().disabled).toBe(true);
    expect(b.out()).toContain("This box read PAPER but the Preview ran in LIVE: preview again.");
  });

  it("Send reads the mode fresh: a flip after the Preview sends nothing and says why", async () => {
    const opts: Opts = { mode: "paper" };
    const calls = server(opts);
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    expect(b.send().disabled).toBe(false);
    const reads = calls.filter((c) => c === "GET /api/live").length;
    opts.mode = "live";
    b.send().click();
    await settle();
    expect(calls.filter((c) => c === "GET /api/live")).toHaveLength(reads + 1);
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toEqual([]);
    expect(document.body.textContent).toContain("This box read LIVE but the Preview ran in PAPER: preview again.");
    expect(b.send().disabled).toBe(true);
  });

  it("Go ahead reads the mode fresh: a flip after the first answer sends nothing more", async () => {
    const ask = { body: { sent: false, need_go_ahead: true, detail: "GLDM is on your exclusion list \"Gold\". Press Go ahead to trade it once." } };
    const opts: Opts = { mode: "paper", send: [ask] };
    const calls = server(opts);
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    b.send().click();
    await settle();
    const go = document.querySelector(".go-ahead") as HTMLButtonElement;
    expect(go).not.toBeNull();
    opts.mode = "live";
    go.click();
    await settle();
    expect(calls.filter((c) => c.includes("/api/ticket/send"))).toHaveLength(1);
    expect(document.body.textContent).toContain("This box read LIVE but the Preview ran in PAPER: preview again.");
  });

  it("a Send's mode read overtaken by a poll's read sends nothing, even when it answers the Preview's mode", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const opts: Opts = { mode: "paper" };
      const calls = server(opts);
      const b = await mount();
      b.buy.click();
      await settle();
      b.set("shares", "3");
      b.set("limit_price", "31.80");
      await b.preview();
      expect(b.send().disabled).toBe(false);
      const base = globalThis.fetch;
      const a = held();
      let first = true;
      vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
        if (path === "/api/live" && first) {
          first = false;
          await a.p;
          return new Response(JSON.stringify({ modes: { me: { mode: "paper" } } }));
        }
        return base(path, init);
      });
      b.send().click();
      await settle();
      expect(first).toBe(false);
      opts.mode = "live";
      vi.advanceTimersByTime(10_000);
      await settle();
      opts.mode = "paper";
      a.go();
      await settle();
      expect(calls.filter((c) => c.includes("/api/ticket/send"))).toEqual([]);
      expect(document.body.textContent).toContain("The mode changed while it was read: preview again.");
    } finally {
      vi.useRealTimers();
    }
  });

  it("the mode is read again at each Preview tap, and never sends a Preview by itself", async () => {
    const calls = server();
    const b = await mount();
    b.buy.click();
    await settle();
    expect(calls.filter((c) => c === "GET /api/live")).toHaveLength(1);
    expect(calls.filter((c) => c.includes("/api/ticket"))).toEqual([]);
    b.set("shares", "3");
    b.set("limit_price", "31.80");
    await b.preview();
    expect(calls.filter((c) => c === "GET /api/live")).toHaveLength(2);
  });
});

describe("the price from the chart", () => {
  it("is rounded to whole cents, as the ticket sends it", () => {
    expect(chartPrice(31.8012)).toBe(31.8);
    expect(chartPrice(31.8049)).toBe(31.8);
    expect(chartPrice(31.8051)).toBe(31.81);
    expect(chartPrice(0.004)).toBe(0);
    expect(chartPrice(1234.567)).toBe(1234.57);
  });

  it("the amber line says the order being prepared and not sent; its tag drags the price", async () => {
    server();
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "10");
    b.clickAt(31.8);
    expect(b.marks()).toContain("BUY 10 LIMIT 31.80 · not sent");
    b.drag(32.456);
    expect(b.input("limit_price").value).toBe("32.46");
    expect(b.marks()).toContain("BUY 10 LIMIT 32.46 · not sent");
    b.type("moo");
    expect(b.marks().some((m) => m?.includes("not sent"))).toBe(false);
  });
});

describe("the me book's lines", () => {
  it("the position at its average with its gain at the chart's last price, and working orders with a price; LINES hides them", async () => {
    server();
    const b = await mount();
    b.buy.click();
    await settle();
    const m = b.marks();
    expect(m).toContain(`POSITION · 10 shares at 31.20 · +$14.30 at 32.63, ${LATE}`);
    expect(m).toContain("WORKING · SELL 10 LIMIT 33.40 · WORKING");
    expect(m.some((x) => x?.includes("SPY"))).toBe(false);
    expect(m.some((x) => x?.includes("50 shares"))).toBe(false);
    expect(b.box().textContent).toContain("WORKING · BUY 2 AT OPEN · SENDING");
    expect(b.box().textContent).not.toContain("not from the terminal yet");
    expect([...b.box().querySelectorAll(".ob-working button")]).toEqual([]);
    const pos = b.el.querySelector('.cv-mark[data-key="position"] .cv-mark-label') as HTMLElement;
    expect(pos.dataset.src).toContain("table positions, row strategy=me mode=paper symbol=GLDM");
    expect(pos.dataset.src).toContain("the chart's last bar");
    expect(pos.title).toContain("cost as booked; the chart's bars may be adjusted for splits; gain at Schwab's quote whenever Schwab has one");
    expect((b.el.querySelector(".cv-marks") as HTMLElement).style.right).toBe("60px");
    (b.box().querySelector('button[title^="Show or hide"]') as HTMLButtonElement).click();
    expect(b.marks()).toEqual([]);
  });

  it("the live book's in LIVE; nothing when flat; nothing while the box is closed", async () => {
    server({ mode: "live" });
    const b = await mount();
    expect(b.marks()).toEqual([]);
    b.buy.click();
    await settle();
    expect(b.marks()).toEqual([`POSITION · 3 shares at 35.00 · −$7.11 at 32.63, ${LATE}`]);
    vi.unstubAllGlobals();
    server({ mode: "paper", desk: { books: [{ strategy: "me", mode: "paper", positions: [], working: [] }] } });
    const f = await mount();
    f.buy.click();
    await settle();
    expect(f.marks()).toEqual([]);
    (f.box().querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    expect(f.box().hidden).toBe(true);
  });

  it("from the book's own rows, never made up", () => {
    expect(bookMarks(null, "GLDM", null)).toEqual([]);
    const marks = bookMarks(DESK.books[0], "GLDM", null);
    expect(marks.map((m) => m.words + (m.extra?.text ?? ""))).toEqual(["POSITION · 10 shares at 31.20 · +$13.00 at 32.50, the book's last close", "WORKING · SELL 10 LIMIT 33.40 · WORKING"]);
    expect(workingWords({ side: "buy", shares: 5, order_type: "STP", stop_price: 30.1, status: "working" })).toBe("BUY 5 STOP 30.10 · WORKING");
  });
});

describe("no way from the chart to an order", () => {
  it("chart.ts knows nothing of the ticket; only ibkrticket.ts calls the order endpoints", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const src = (f: string) => fs.readFileSync(`${(globalThis as any).process.cwd()}/src/${f}`, "utf8") as string;
    for (const f of ["chart.ts", "orderbox.ts", "pages/workspace.ts", "pages/market.ts", "pages/single.ts", "drawings/panel.ts", "drawings/layer.ts"]) {
      expect(src(f), f).not.toContain("/api/ticket/preview");
      expect(src(f), f).not.toContain("/api/ticket/send");
    }
    expect(src("chart.ts")).not.toMatch(/ibkrticket|orderbox|ticket/);
  });
});

const MINE = "me-20261202-GLDM-SELL";
const MINE_DESK = (mode = "paper") => ({
  books: [
    {
      strategy: "me",
      mode,
      positions: [],
      working: [{ id: 41, order_ref: MINE, side: "SELL", symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4, status: "working", src: "table orders, row id=41" }],
    },
  ],
});
const stepCalls = (calls: string[]) => calls.filter((c) => c.includes("/api/ticket/cancel") || c.includes("/api/ticket/change/"));
const button = (el: Element, words: string) => [...el.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
const dragWorking = (el: HTMLElement, price: number) => {
  const tag = el.querySelector('.cv-mark[data-key="working-41"] .cv-mark-tag') as HTMLElement;
  tag.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientY: (40 - 33.4) * 30 }));
  tag.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientY: (40 - price) * 30 }));
  tag.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
};

describe("cancel or change a working order of your book", () => {
  it("the line's x opens the confirm, naming the order and the mode, and asks nothing of the server", async () => {
    const calls = server({ desk: MINE_DESK() });
    const b = await mount();
    b.buy.click();
    await settle();
    const x = b.el.querySelector('.cv-mark[data-key="working-41"] .cv-mark-x') as HTMLButtonElement;
    expect(x.hidden).toBe(false);
    x.click();
    await settle();
    expect(b.box().textContent).toContain("Cancel SELL 10 GLDM LIMIT 33.40 · DAY · Interactive Brokers · PAPER?");
    expect(b.box().textContent).toContain("A cancel ends this order only: GLDM may be sold again today from the ticket, as a new order with its own Preview.");
    expect(b.box().textContent).not.toContain("cannot be sold again");
    expect(b.box().textContent).toContain("The cancelled order still counts toward today's limit.");
    expect(stepCalls(calls)).toEqual([]);
    button(b.box(), "No").click();
    expect(b.box().textContent).not.toContain("Cancel SELL 10 GLDM");
    expect(stepCalls(calls)).toEqual([]);
  });

  it("Yes sends one cancel of that order in its mode; the answer is told in full", async () => {
    const calls = server({ desk: MINE_DESK(), steps: { "/api/ticket/cancel": { done: "cancelled", words: "Cancelled. None of it filled." } } });
    const b = await mount();
    b.buy.click();
    await settle();
    button(b.box(), "Cancel").click();
    const yes = button(b.box(), "Yes, cancel");
    yes.click();
    yes.click();
    await settle();
    const sent = stepCalls(calls);
    expect(sent.length).toBe(1);
    expect(sent[0]).toContain('{"account":"paper","order_ref":"me-20261202-GLDM-SELL"}');
    expect(b.box().textContent).toContain("CANCEL SELL 10 GLDM LIMIT 33.40 · DAY · PAPER · Cancelled. None of it filled.");
  });

  it("LIVE says LIVE (REAL MONEY); with the mode not read there is no Cancel and no Change", async () => {
    server({ mode: "live", desk: MINE_DESK("live") });
    const b = await mount();
    b.buy.click();
    await settle();
    button(b.box(), "Cancel").click();
    expect(b.box().textContent).toContain("· Interactive Brokers · LIVE (REAL MONEY)?");
    expect(button(b.box(), "Yes, cancel (LIVE)")).toBeTruthy();
    vi.unstubAllGlobals();
    document.body.replaceChildren();
    const calls = server({ mode: null, desk: MINE_DESK() });
    const u = await mount();
    u.buy.click();
    await settle();
    expect(button(u.box(), "Cancel")).toBeUndefined();
    expect(button(u.box(), "Change price")).toBeUndefined();
    expect(u.box().textContent).toContain("mode not read");
    expect((u.el.querySelector('.cv-mark[data-key="working-41"]') as HTMLElement | null)?.hidden ?? true).toBe(true);
    expect(stepCalls(calls)).toEqual([]);
    const { cancelStep, changeStep } = await import("../src/ibkrticket");
    const o = { order_ref: MINE, side: "SELL", symbol: "GLDM", shares: 10, order_type: "LMT", limit_price: 33.4 };
    for (const el of [cancelStep(o, undefined, { tell: () => {} }), changeStep(o, undefined, { tell: () => {} }).el]) {
      expect(el.textContent).toBe("Mode not read: no Cancel or Change from here.");
      expect(el.querySelectorAll("button").length).toBe(0);
    }
  });

  it("a drag of the working line only fills the Change form and draws 'change to … · not sent'; Preview change then Confirm change", async () => {
    const calls = server({
      desk: MINE_DESK(),
      steps: {
        "/api/ticket/change/preview": { passed: true, old: 33.4, new: 33.1, filled: 0, rest: 10, words: "SELL 10 GLDM LIMIT 33.40 -> 33.10", value: 331, est_cost: 1, broker: { commission: 1 }, notices: [] },
        "/api/ticket/change/confirm": { done: "changed", words: "Changed: SELL 10 GLDM LIMIT 33.40 -> 33.10." },
      },
    });
    const b = await mount();
    b.buy.click();
    await settle();
    dragWorking(b.el, 33.1);
    await settle();
    const price = b.box().querySelector('input[name="new_price"]') as HTMLInputElement;
    expect(price.value).toBe("33.10");
    expect(b.marks()).toContain("change to 33.10 · not sent");
    expect(stepCalls(calls)).toEqual([]);
    const confirm = button(b.box(), "Confirm change");
    expect(confirm.disabled).toBe(true);
    button(b.box(), "Preview change").click();
    await settle();
    expect(b.box().textContent).toContain("SELL 10 GLDM LIMIT 33.40 -> 33.10");
    expect(confirm.disabled).toBe(false);
    confirm.click();
    await settle();
    const sent = stepCalls(calls);
    expect(sent.length).toBe(2);
    expect(sent[1]).toContain('{"account":"paper","order_ref":"me-20261202-GLDM-SELL","old_price":33.4,"new_price":33.1}');
    expect(b.box().textContent).toContain("Changed: SELL 10 GLDM LIMIT 33.40 -> 33.10.");
    dragWorking(b.el, 33.2);
    expect(button(b.box(), "Confirm change").disabled).toBe(true);
  });

  it("a change through the market: its red line first, and Confirm only after its own tick, sent as fill_now", async () => {
    const calls = server({
      desk: MINE_DESK(),
      steps: {
        "/api/ticket/change/preview": {
          passed: true, old: 33.4, new: 33.0, filled: 0, rest: 10, words: "SELL 10 GLDM LIMIT 33.40 -> 33.00", value: 330, est_cost: 1, broker: { commission: 1 }, notices: [],
          market: { words: "At 33.00 this order would fill at once: buyers bid 33.12 now.", fills_now: true, src: "IBKR quote" },
        },
        "/api/ticket/change/confirm": { done: "changed", words: "Changed." },
      },
    });
    const b = await mount();
    b.buy.click();
    await settle();
    dragWorking(b.el, 33.0);
    await settle();
    button(b.box(), "Preview change").click();
    await settle();
    const line = b.box().querySelector(".own-out .note.bad") as HTMLElement;
    expect(line.textContent).toBe("At 33.00 this order would fill at once: buyers bid 33.12 now.");
    const confirm = button(b.box(), "Confirm change");
    expect(confirm.disabled).toBe(true);
    confirm.click();
    await settle();
    expect(stepCalls(calls).length).toBe(1);
    const tick = b.box().querySelector('input[name="fill_now"]') as HTMLInputElement;
    expect(tick.parentElement?.textContent).toContain("I want it to fill now");
    tick.checked = true;
    tick.dispatchEvent(new Event("change"));
    expect(confirm.disabled).toBe(false);
    confirm.click();
    await settle();
    const sent = stepCalls(calls);
    expect(sent.length).toBe(2);
    expect(sent[1]).toContain('"fill_now":true');
  });

  it("one at a time: while a cancel is on its way no Send, no other cancel and no change goes", async () => {
    const hold = held();
    const calls = server({ desk: MINE_DESK(), stepHold: hold.p, steps: { "/api/ticket/cancel": { done: "cancelled", words: "Cancelled." } } });
    const b = await mount();
    b.buy.click();
    await settle();
    b.set("shares", "1");
    b.set("limit_price", "31.80");
    await b.preview();
    expect(b.send().disabled).toBe(false);
    button(b.box(), "Cancel").click();
    button(b.box(), "Yes, cancel").click();
    await settle();
    b.send().click();
    await settle();
    expect(calls.some((c) => c.includes("/api/ticket/send"))).toBe(false);
    hold.go();
    await settle();
    expect(stepCalls(calls).length).toBe(1);
  });
});

describe("the Orders panel's Cancel", () => {
  it("only on your book's working rows with a reference; the same confirm; nothing sent until Yes", async () => {
    const calls = server({ steps: { "/api/ticket/cancel": { done: "part_cancelled", words: "Partly filled, then cancelled: 4 of 10 filled; your book holds 4 GLDM." } } });
    const { ordersPanel } = await import("../src/pages/workspace");
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({
      mode: "paper",
      orders: [
        { when: "x", book: "me", mode: "paper", order_ref: MINE, order_type: "LMT", side: "SELL", shares: 10, symbol: "GLDM", instrument: "fund", order_kind: "limit", limit_price: 33.4, state: "working", src: "r" },
        { when: "x", book: "bot1", mode: "paper", order_ref: null, order_type: "LMT", side: "BUY", shares: 1, symbol: "QQQM", instrument: "fund", order_kind: "limit", limit_price: 100, state: "working", src: "r" },
        { when: "x", book: "me", mode: "paper", order_ref: "me-20261202-SPY-BUY", order_type: "LMT", side: "BUY", shares: 1, symbol: "SPY", instrument: "fund", order_kind: "limit", limit_price: 1, state: "cancelled", src: "r" },
      ],
      books: [],
    });
    const cancels = [...p.el.querySelectorAll("button")].filter((x) => x.textContent === "Cancel");
    expect(cancels.length).toBe(1);
    cancels[0].click();
    expect(p.el.textContent).toContain("Cancel SELL 10 GLDM LIMIT 33.40 · DAY · Interactive Brokers · PAPER?");
    expect(stepCalls(calls)).toEqual([]);
    button(p.el, "Yes, cancel").click();
    await settle();
    expect(stepCalls(calls).length).toBe(1);
    expect(p.el.textContent).toContain("Partly filled, then cancelled: 4 of 10 filled; your book holds 4 GLDM.");
  });
});

const MARK = { ibkr: 33.1, books: 33.4, read_at: "2026-12-02T14:41:03Z", words: "IBKR holds 33.10; the books say 33.40 (IBKR's list read 9:41:03 am)", src: "table notes" };
const MARKED_DESK = () => {
  const d: any = MINE_DESK();
  d.books[0].working[0].price_differs = MARK;
  return d;
};
const LOOKED = {
  done: "differs", books: 33.4, ibkr: 33.1,
  confirm: "Take IBKR's price for SELL 10 GLDM LIMIT 33.40 · DAY · Interactive Brokers · PAPER? IBKR holds 33.10; the books say 33.40. Nothing is sent to IBKR: the books' price becomes 33.10, with a row in Changes.",
};
const priceCalls = (calls: string[]) => calls.filter((c) => c.includes("/api/ticket/price/"));

describe("a working order whose price IBKR's list showed otherwise", () => {
  it("its line is amber with both prices in words and cannot be dragged; its row offers Take IBKR's price, not Change price", async () => {
    const calls = server({ desk: MARKED_DESK() });
    const b = await mount();
    b.buy.click();
    await settle();
    const line = b.el.querySelector('.cv-mark[data-key="working-41"]') as HTMLElement;
    expect(line.className).toBe("cv-mark differs");
    expect(line.querySelector(".cv-mark-label")?.textContent).toContain("IBKR holds 33.10; the books say 33.40");
    expect(line.querySelector(".cv-mark-tag")?.classList.contains("drag")).toBe(false);
    expect((line.querySelector(".cv-mark-x") as HTMLButtonElement).hidden).toBe(false);
    expect(b.box().querySelector(".ob-differs")?.textContent).toBe(MARK.words);
    expect(button(b.box(), "Change price")).toBeUndefined();
    expect(button(b.box(), "Cancel")).toBeTruthy();
    expect(button(b.box(), "Take IBKR's price")).toBeTruthy();
    expect(stepCalls(calls).concat(priceCalls(calls))).toEqual([]);
  });

  it("Take IBKR's price reads IBKR's list and names both prices; only Yes takes it, once", async () => {
    const calls = server({
      desk: MARKED_DESK(),
      steps: {
        "/api/ticket/price/look": LOOKED,
        "/api/ticket/price/take": { done: "taken", words: "Taken: the books hold it at 33.10 now (was 33.40), as IBKR's list shows; a row is in Changes. Nothing was sent to IBKR." },
      },
    });
    const b = await mount();
    b.buy.click();
    await settle();
    button(b.box(), "Take IBKR's price").click();
    await settle();
    expect(b.box().textContent).toContain(LOOKED.confirm);
    expect(priceCalls(calls).length).toBe(1);
    expect(priceCalls(calls)[0]).toContain('/api/ticket/price/look');
    const yes = button(b.box(), "Yes, take it");
    yes.click();
    yes.click();
    await settle();
    const sent = priceCalls(calls);
    expect(sent.length).toBe(2);
    expect(sent[1]).toContain('{"account":"paper","order_ref":"me-20261202-GLDM-SELL","books_price":33.4,"ibkr_price":33.1}');
    expect(b.box().textContent).toContain("TAKE IBKR'S PRICE SELL 10 GLDM LIMIT 33.40 · DAY · PAPER · Taken: the books hold it at 33.10 now");
    expect(stepCalls(calls)).toEqual([]);
  });

  it("a change not confirmed ends with the next step and offers Take IBKR's price", async () => {
    server({
      desk: MINE_DESK(),
      steps: {
        "/api/ticket/change/preview": { passed: true, old: 33.4, new: 33.1, filled: 0, rest: 10, words: "SELL 10 GLDM LIMIT 33.40 -> 33.10", value: 331, est_cost: 1, broker: { commission: 1 }, notices: [] },
        "/api/ticket/change/confirm": { done: "not_seen", words: "Not confirmed: asked for 33.10 … When IBKR's app shows the new price, tap Take IBKR's price." },
        "/api/ticket/price/look": LOOKED,
      },
    });
    const b = await mount();
    b.buy.click();
    await settle();
    button(b.box(), "Change price").click();
    const price = b.box().querySelector('input[name="new_price"]') as HTMLInputElement;
    price.value = "33.10";
    price.dispatchEvent(new Event("input"));
    button(b.box(), "Preview change").click();
    await settle();
    button(b.box(), "Confirm change").click();
    await settle();
    expect(b.box().textContent).toContain("When IBKR's app shows the new price, tap Take IBKR's price.");
    button(b.box(), "Take IBKR's price").click();
    await settle();
    expect(b.box().textContent).toContain(LOOKED.confirm);
  });

  it("the Orders panel shows the mark in words and offers Take IBKR's price", async () => {
    const calls = server({ steps: { "/api/ticket/price/look": LOOKED } });
    const { ordersPanel } = await import("../src/pages/workspace");
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({
      mode: "paper",
      orders: [{ when: "x", book: "me", mode: "paper", order_ref: MINE, order_type: "LMT", side: "SELL", shares: 10, symbol: "GLDM", instrument: "fund", order_kind: "limit", limit_price: 33.4, state: "working", src: "r", price_differs: MARK }],
      books: [],
    });
    expect(p.el.querySelector("td .differs")?.textContent).toBe(MARK.words);
    expect(priceCalls(calls)).toEqual([]);
    button(p.el, "Take IBKR's price").click();
    await settle();
    expect(p.el.textContent).toContain(LOOKED.confirm);
    expect(priceCalls(calls).length).toBe(1);
  });
});

const STATUS = {
  word: "PreSubmitted",
  at: "2026-12-02T14:31:05.000Z",
  words: "IBKR said at 9:31:05 am: PreSubmitted (held by IBKR, not at the exchange yet)",
  src: "table orders, row id=41, columns detail and updated_at",
};

describe("IBKR's status word on a working order of mine", () => {
  it("the order box's working row says it, with its source on hover; none without it", async () => {
    const d: any = MINE_DESK();
    d.books[0].working[0].ibkr_status = STATUS;
    server({ desk: d });
    const b = await mount();
    b.buy.click();
    await settle();
    const s = b.box().querySelector(".ob-w-row .ibkr-status") as HTMLElement;
    expect(s.textContent).toBe(STATUS.words);
    expect(s.title).toBe(STATUS.src);
    document.body.replaceChildren();
    server({ desk: MINE_DESK() });
    const c = await mount();
    c.buy.click();
    await settle();
    expect(c.box().querySelector(".ibkr-status")).toBeNull();
  });

  it("the Orders panel says it under the state", async () => {
    server({});
    const { ordersPanel } = await import("../src/pages/workspace");
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({
      mode: "paper",
      orders: [{ when: "x", book: "me", mode: "paper", order_ref: MINE, order_type: "LMT", side: "SELL", shares: 10, symbol: "GLDM", instrument: "fund", order_kind: "limit", limit_price: 33.4, state: "working", src: "r", ibkr_status: STATUS }],
      books: [],
    });
    const s = p.el.querySelector("td .ibkr-status") as HTMLElement;
    expect(s.textContent).toBe(STATUS.words);
    expect(s.title).toBe(STATUS.src);
    expect(s.parentElement?.textContent).toBe(`WORKING${STATUS.words}`);
  });
});
