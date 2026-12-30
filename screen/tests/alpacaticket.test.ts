import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_CONFIG, handleGlobalHotkey, saveHotkeyConfig } from "../src/hotkeys";
import { alpacaBooksPanel, alpacaLivePanel, alpacaTicketPage, wantOf, SELL_TYPED, NOT_CHECKED, WHOLE_ONLY, HOURS_MOVED, paintOrders, mayReach, stillOpen } from "../src/pages/alpacaticket";
import { CancelCells } from "../src/cancelcells";
import { oneTicket } from "../src/pages/oneticket";
import { keysKept } from "../src/keys";
import { PREVIEW_UNUSABLE as PREVIEW_NOT_READ, LEAVE, orderNotices, HELD_ENDED } from "../src/orderreq";
import { fillFor, fillPreview, fillView } from "./fill";
import { wordsOf } from "../src/api";
import { setServerPhase } from "../src/tradinghours";

function later<T = any>() {
  let done!: (v: T) => void;
  const p = new Promise<T>((r) => (done = r));
  return { p, done };
}

const VIEW = {
  on: true,
  account: { buying_power: 2000, cash: 1000, blocked: false, src: "Alpaca's paper account" },
  positions: [{ symbol: "SPY", qty: "10", free: "4", src: "p" }],
  orders: [
    { id: 7, words: "BUY 2 SPY, LIMIT 100, DAY, Alpaca paper", state: "accepted", status: "sent", working: true, filled_qty: "0", src: "table alpaca_orders, row 7" },
    { id: 8, words: "BUY 1 SPY, LIMIT 99, DAY, Alpaca paper", state: "new", status: "sent", working: true, filled_qty: "0", src: "table alpaca_orders, row 8" },
  ],
  src: "x",
};

type Answer = any | (() => any) | (() => Promise<any>);

function server(answers: Record<string, Answer>) {
  const calls: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    calls.push({ method, path, body: init.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(answers).find((k) => path.startsWith(k));
    const v = key ? answers[key] : { error: "no such endpoint" };
    const got = typeof v === "function" ? await v() : v;
    // A raw answer goes as it is, with its own status: nothing is filled in.
    if (got && got[RAW]) return new Response(got.text ?? JSON.stringify(got.body), { status: got.status ?? 200 });
    const a = whole(path, method, got, init.body ? JSON.parse(String(init.body)) : null);
    return new Response(JSON.stringify(a), { status: key ? (a?.error ? 400 : 200) : 404 });
  });
  return calls;
}

const RAW = Symbol("raw");
/** An answer sent exactly as given. */
const raw = (body: any, status = 200, text?: string) => ({ [RAW]: true, body, status, text });

/** Answers as the ticket writes them, where a test leaves a field out: a view names its mode and its account's key, says its positions are fresh, and each row its symbol and mode; a Preview with a ref says ok, its mode, whether it opens and, if so, its account's key. */
function whole(path: string, method: string, a: any, asked: any): any {
  if (!a || typeof a !== "object") return a;
  const mode = path.startsWith("/api/alpaca/live/") ? "live" : "paper";
  if (method === "POST" && /\/preview$/.test(path) && typeof a.ref === "string") {
    const p = fillPreview("alpaca", mode === "live", a, asked);
    // A LIVE Preview says it is live only where the test says so.
    if (mode === "live" && !("mode" in a)) delete p.mode;
    return p;
  }
  if (method !== "GET" || !/^\/api\/alpaca(\/live)?\/ticket/.test(path) || typeof a.on !== "boolean" || !Array.isArray(a.orders)) return fillFor(method, path, a, asked);
  const account = a.account && typeof a.account === "object" ? { key: mode === "live" ? "KL" : "KP", ...a.account } : a.account;
  const orders = a.orders.map((o: any) => (o && typeof o === "object" ? { symbol: wordsOf(o.words)?.symbol ?? "SPY", mode, working: false, ...o } : o));
  return fillView("alpaca", { mode, ...(Array.isArray(a.positions) ? { positions_fresh: true } : {}), ...a, account, orders });
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function page() {
  const box = document.createElement("div");
  document.body.append(box);
  await alpacaTicketPage(box);
  await settle();
  return box;
}

const form = (box: HTMLElement) => box.querySelector("form.ap-form") as HTMLFormElement;
const btn = (box: HTMLElement, words: string) => [...box.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
const type = (box: HTMLElement, name: string, v: string) => {
  const i = form(box).elements.namedItem(name) as HTMLInputElement;
  i.value = v;
  i.dispatchEvent(new Event("input", { bubbles: true }));
};

afterEach(() => {
  setServerPhase(null);
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  history.replaceState(null, "", "/");
  localStorage.clear();
});

describe("the Alpaca paper ticket", () => {
  it("Cancel asks with the order's words on a line of its own, and Yes sends the same cancel as before", async () => {
    const sold = { id: 5, words: "BUY 1 SNDL, LIMIT 1.00, DAY, Alpaca paper", state: "new", status: "sent", working: true, filled_qty: "0", src: "s" };
    const calls = server({ "/api/alpaca/ticket": { ...VIEW, orders: [sold] }, "/api/alpaca/cancel": { ok: true, words: "Cancel asked." } });
    const box = await page();
    btn(box, "Cancel").click();
    const cx = box.querySelector(".cx.ask")!;
    expect(cx.textContent).toBe("Cancel BUY 1 SNDL, LIMIT 1.00, DAY, Alpaca paper? Yes, cancel No");
    expect([...cx.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Yes, cancel", "No"]);
    btn(box, "Yes, cancel").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/alpaca/cancel").map((c) => c.body)).toEqual([{ id: 5 }]);
  });

  it("after a cancel the order is one row with its final state, and the old answers are gone", async () => {
    let state = "new";
    const words = "BUY 1 SNDL, LIMIT 1.00, DAY, Alpaca paper";
    const row = () => ({ id: 5, words, state, status: "sent", working: state === "new", answer: "Sent: accepted.", filled_qty: "0", src: "s" });
    server({
      "/api/alpaca/ticket": () => ({ ...VIEW, orders: [row()] }),
      "/api/alpaca/cancel": () => {
        state = "canceled";
        return { ok: true, words: "Cancel asked." };
      },
    });
    const box = await page();
    btn(box, "Cancel").click();
    btn(box, "Yes, cancel").click();
    await settle();
    const rows = [...box.querySelectorAll(".ap-own .ap-row")];
    expect(rows.map((r) => r.textContent)).toEqual([`${words} · canceled`]);
    expect(box.querySelector(".ap-own")!.textContent).not.toContain("Sent: accepted.");
    expect(box.querySelector(".ob-told")).toBeNull();
    expect(box.querySelector(".cx")).toBeNull();
  });

  it("BUY | SELL is the shared side control, so the chosen side shows filled and the other dimmed", async () => {
    server({ "/api/alpaca/ticket": VIEW });
    const box = await page();
    const sides = form(box).querySelector('[aria-label="Side"]')!;
    expect(sides.classList.contains("ot-sides")).toBe(true);
    expect([...sides.querySelectorAll("label")].map((l) => l.textContent)).toEqual(["BUY", "SELL"]);
    expect((sides.querySelector('input[value="buy"]') as HTMLInputElement).checked).toBe(true);
  });

  it("a refused SELL reads the view again, so the next size is of what is held now; a refused BUY does not", async () => {
    const calls = server({ "/api/alpaca/ticket": VIEW, "/api/alpaca/preview": { error: "Over what is free to sell." } });
    const box = await page();
    for (const [side, more] of [["buy", 0], ["sell", 1]] as const) {
      (form(box).querySelector(`input[value="${side}"]`) as HTMLInputElement).click();
      type(box, "symbol", "spy");
      type(box, "qty", "2");
      type(box, "limit_price", "100.00");
      const views = () => calls.filter((c) => c.path.startsWith("/api/alpaca/ticket")).length;
      const before = views();
      form(box).requestSubmit();
      await settle();
      expect(box.textContent).toContain("Over what is free to sell.");
      expect(views() - before).toBe(more);
    }
  });

  it("Send posts only the ref of the Preview on screen, once", async () => {
    const calls = server({
      "/api/alpaca/ticket": VIEW,
      "/api/alpaca/preview": { ok: true, ref: "r1", words: "BUY 2 SPY, LIMIT 100.00, DAY, Alpaca paper", facts: [], src: "s" },
      "/api/alpaca/send": { ok: true, status: "sent", words: "Sent: accepted." },
    });
    const box = await page();
    type(box, "symbol", "spy");
    type(box, "qty", "2");
    type(box, "limit_price", "100.00");
    expect(btn(box, "Send").disabled).toBe(true);
    form(box).requestSubmit();
    await settle();
    expect(calls.find((c) => c.path === "/api/alpaca/preview")?.body).toEqual({ symbol: "SPY", side: "buy", order_type: "limit", qty: "2", limit_price: "100.00", account_key: expect.any(String) });
    expect(btn(box, "Send").disabled).toBe(false);
    btn(box, "Send").click();
    btn(box, "Send").click();
    await settle();
    const sends = calls.filter((c) => c.path === "/api/alpaca/send");
    expect(sends.map((c) => c.body)).toEqual([{ ref: "r1" }]);
  });

  it("any change to the form takes the Preview away", async () => {
    const calls = server({ "/api/alpaca/ticket": VIEW, "/api/alpaca/preview": { ok: true, ref: "r2", words: "BUY 2 SPY", facts: [], src: "s" } });
    const box = await page();
    type(box, "symbol", "SPY");
    type(box, "qty", "2");
    type(box, "limit_price", "100");
    form(box).requestSubmit();
    await settle();
    expect(btn(box, "Send").disabled).toBe(false);
    type(box, "qty", "3");
    expect(btn(box, "Send").disabled).toBe(true);
    expect(box.textContent).toContain("The form changed: preview again.");
    btn(box, "Send").click();
    await settle();
    expect(calls.some((c) => c.path === "/api/alpaca/send")).toBe(false);
  });

  it("a Preview answer that comes after the form changed is dropped", async () => {
    let answer: (v: any) => void = () => {};
    server({ "/api/alpaca/ticket": VIEW, "/api/alpaca/preview": () => new Promise((r) => (answer = r)) });
    const box = await page();
    type(box, "symbol", "SPY");
    type(box, "qty", "2");
    type(box, "limit_price", "100");
    form(box).requestSubmit();
    await settle();
    type(box, "qty", "5");
    answer({ ok: true, ref: "late", words: "THE LATE ANSWER", facts: [], src: "s" });
    await settle();
    expect(btn(box, "Send").disabled).toBe(true);
    expect(box.textContent).not.toContain("THE LATE ANSWER");
    expect(box.textContent).toContain("The form changed: preview again.");
  });

  it("dollars go as a MARKET order with no shares or limit", async () => {
    server({ "/api/alpaca/ticket": VIEW });
    const box = await page();
    type(box, "symbol", "SPY");
    (box.querySelector('button[data-unit="dollars"]') as HTMLButtonElement).click();
    type(box, "notional", "250");
    expect(wantOf(form(box))).toEqual({ symbol: "SPY", side: "buy", order_type: "market", notional: "250" });
  });

  it("a session outside Regular goes as a whole-share LIMIT and names itself; Regular adds nothing", async () => {
    server({ "/api/alpaca/ticket": VIEW });
    const box = await page();
    type(box, "symbol", "SOFI");
    (box.querySelector('button[data-unit="dollars"]') as HTMLButtonElement).click();
    const sel = form(box).elements.namedItem("session") as HTMLSelectElement;
    sel.value = "overnight";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    type(box, "qty", "10");
    type(box, "limit_price", "9.50");
    expect(wantOf(form(box))).toEqual({ symbol: "SOFI", side: "buy", order_type: "limit", qty: "10", limit_price: "9.50", session: "overnight" });
    expect((form(box).elements.namedItem("order_type") as HTMLSelectElement).disabled).toBe(true);
    sel.value = "regular";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    expect(wantOf(form(box))).toEqual({ symbol: "SOFI", side: "buy", order_type: "limit", qty: "10", limit_price: "9.50" });
  });

  it("its own working orders show with Cancel first, and Cancel all mine for two or more", async () => {
    server({ "/api/alpaca/ticket": VIEW });
    const box = await page();
    const rows = [...box.querySelectorAll(".ap-row")];
    expect(rows.length).toBe(2);
    expect(rows[0].firstElementChild?.querySelector("button")?.textContent).toBe("Cancel");
    expect(btn(box, "Cancel all mine")).toBeTruthy();
  });

  it("off, it says so and asks nothing more", async () => {
    const calls = server({ "/api/alpaca/ticket": { on: false, account: null, orders: [] } });
    const box = await page();
    expect(box.textContent).toContain("Alpaca paper trading is off: switch it on in Setup.");
    expect(box.querySelector("form.ap-form")).toBeNull();
    expect(calls.filter((c) => c.method === "POST")).toEqual([]);
  });

  it("Books shows ALPACA PAPER only while the switch is on", async () => {
    server({ "/api/alpaca/ticket": { on: false, orders: [] } });
    let el = alpacaBooksPanel();
    document.body.append(el);
    await settle();
    expect(el.hidden).toBe(true);
    document.body.replaceChildren();
    server({ "/api/alpaca/ticket": VIEW });
    el = alpacaBooksPanel();
    document.body.append(el);
    await settle();
    expect(el.hidden).toBe(false);
    expect(el.querySelector("h2")?.textContent).toBe("ALPACA PAPER");
    expect(el.querySelectorAll(".ap-row").length).toBe(2);
  });
});

describe("the Alpaca paper ticket, when an answer or a read fails", () => {
  const cases: [string, () => Response][] = [
    ["a body that breaks off", () => ({ status: 200, json: () => Promise.reject(new Error("cut off")) }) as unknown as Response],
    ["malformed JSON", () => new Response("{", { status: 200 })],
    ["a 200 with no outcome", () => new Response(JSON.stringify({ ok: true }), { status: 200 })],
    ["not ok with blank words", () => new Response(JSON.stringify({ ok: false, words: "" }), { status: 200 })],
    ["ok with status refused", () => new Response(JSON.stringify({ ok: true, status: "refused", words: "Refused." }), { status: 200 })],
    ["no status", () => new Response(JSON.stringify({ ok: true, words: "Sent." }), { status: 200 })],
  ];
  for (const [what, make] of cases)
    it(`a Send answer that cannot be read (${what}) says the order may be out, posted once`, async () => {
      const calls = server({ "/api/alpaca/ticket": VIEW, "/api/alpaca/preview": { ok: true, ref: "r1", words: "BUY 2 SPY", facts: [], src: "s" } });
      vi.stubGlobal(
        "fetch",
        ((inner) => async (p: string, init: RequestInit = {}) => {
          if (p === "/api/alpaca/send") {
            calls.push({ method: "POST", path: p, body: JSON.parse(String(init.body)) });
            return make();
          }
          return inner(p, init);
        })(globalThis.fetch as any),
      );
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "2");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      btn(box, "Send").click();
      await settle();
      expect(box.textContent).toContain("The answer to Send was lost: the order may be out.");
      expect(box.textContent).not.toContain("Not sent");
      btn(box, "Send").click();
      await settle();
      expect(calls.filter((c) => c.path === "/api/alpaca/send").length).toBe(1);
    });

  const PENDING = [
    { id: 9, words: "BUY 3 SPY, LIMIT 90, DAY, Alpaca paper", status: "unclear", working: false, src: "row 9" },
    { id: 10, words: "BUY 4 SPY, LIMIT 91, DAY, Alpaca paper", status: "sending", working: false, src: "row 10" },
  ];
  const cancels = (box: HTMLElement) => [...box.querySelectorAll("button")].filter((b) => b.textContent === "Cancel");

  it("a failed read keeps the last list, stale and without Cancel; the list comes back on recovery", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let fail = false;
      server({ "/api/alpaca/ticket": () => (fail ? { error: "Alpaca did not answer" } : { ...VIEW, orders: [...VIEW.orders, ...PENDING] }) });
      const box = await page();
      expect(cancels(box).length).toBeGreaterThan(0);
      fail = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(box.textContent).toContain("not read now (Alpaca did not answer)");
      expect(box.textContent).toContain("BUY 3 SPY, LIMIT 90");
      expect(box.textContent).toContain("BUY 4 SPY, LIMIT 91");
      expect(cancels(box).length).toBe(0);
      fail = false;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(box.textContent).not.toContain("not read now");
      expect(cancels(box).length).toBeGreaterThan(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("off with sending and unclear orders shows them with no Cancel; on again brings the form back", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let on = false;
      server({ "/api/alpaca/ticket": () => ({ ...VIEW, on, orders: on ? VIEW.orders : PENDING }) });
      const box = await page();
      expect(box.textContent).toContain("BUY 3 SPY, LIMIT 90");
      expect(box.textContent).toContain("BUY 4 SPY, LIMIT 91");
      expect(form(box)).toBeNull();
      expect(cancels(box).length).toBe(0);
      on = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(form(box)).not.toBeNull();
      expect(cancels(box).length).toBeGreaterThan(0);
    } finally {
      vi.useRealTimers();
    }
  });

  for (const [what, answer] of [
    ["no ref", { ok: true, words: "BUY 2 SPY", facts: [], src: "s" }],
    ["blank words", { ok: true, ref: "r1", words: "", facts: [], src: "s" }],
  ] as const)
    it(`a Preview answer with ${what} gives no Send`, async () => {
      const calls = server({ "/api/alpaca/ticket": VIEW, "/api/alpaca/preview": answer });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "2");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      expect(box.textContent).toContain(PREVIEW_NOT_READ);
      expect(btn(box, "Send").disabled).toBe(true);
      btn(box, "Send").click();
      await settle();
      expect(calls.some((c) => c.path === "/api/alpaca/send")).toBe(false);
    });

  it("a 200 that is not a view keeps the last list, stale and without Cancel, here and on the Desk", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let broken = false;
      server({ "/api/alpaca/ticket": () => (broken ? { ok: true } : { ...VIEW, orders: [...VIEW.orders, ...PENDING] }) });
      const box = await page();
      const el = alpacaBooksPanel();
      document.body.append(el);
      await settle();
      broken = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      for (const where of [box, el]) {
        expect(where.textContent).toContain("not read now");
        expect(where.textContent).toContain("BUY 3 SPY, LIMIT 90");
        expect(cancels(where).length).toBe(0);
      }
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("ALPACA in the one ticket", () => {
  it("switched on, ALPACA is a button; its band says ALPACA · PAPER and its corner paper only", async () => {
    server({ "/api/alpaca/trading": { on: true, src: "x" }, "/api/alpaca/ticket": VIEW, "/api/live": { modes: { me: { mode: "paper", src: "m" } } } });
    history.replaceState(null, "", "/ticket?broker=alpaca");
    const root = document.createElement("div");
    document.body.append(root);
    await oneTicket(root);
    await settle();
    expect([...root.querySelectorAll(".ot-pick button")].map((b) => b.textContent)).toContain("ALPACA");
    expect(root.querySelector(".ot-words")?.textContent).toBe("ALPACA · PAPER");
    expect([...root.querySelectorAll(".ot-flip button, .ot-flip a")].map((b) => b.textContent)).toEqual(["PAPER", "LIVE"]);
    expect(root.querySelector(".ot-flip a")?.getAttribute("href")).toBe("/setup?tab=brokers");
    expect((root.querySelector(".ot") as HTMLElement).classList.contains("ot-live")).toBe(false);
    expect(root.querySelector("form.ap-form")).not.toBeNull();
  });
});

const LIVE_VIEW = {
  on: true,
  mode: "live",
  cap: 500,
  account: { buying_power: 20000, cash: 1000, blocked: false, status: "ACTIVE", pattern_day_trader: false, daytrade_count: 1, src: "Alpaca's live account" },
  positions: [{ symbol: "SPY", qty: "10", free: "4", src: "p" }],
  orders: [{ id: 3, mode: "live", words: "BUY $100.00 of SPY, MARKET, DAY, Alpaca LIVE", state: "accepted", status: "sent", working: true, filled_qty: "0", src: "table alpaca_live_orders, row 3" }],
  src: "x",
};

async function livePage() {
  const box = document.createElement("div");
  document.body.append(box);
  await alpacaTicketPage(box, { mode: "live" });
  await settle();
  return box;
}

describe("the Alpaca LIVE ticket (real money)", () => {
  const answers = (extra: Record<string, Answer> = {}) => ({
    "/api/alpaca/live/ticket": LIVE_VIEW,
    "/api/alpaca/live/trading": { on: true, keys: true, cap: 500, src: "x" },
    "/api/alpaca/live/preview": { ok: true, mode: "live", ref: "L1", words: "BUY $100.00 of SPY, MARKET, DAY, Alpaca LIVE", facts: [], src: "s" },
    "/api/alpaca/live/arm": { ok: true, armed_until: "t", arm_for_s: 60 },
    "/api/alpaca/live/send": { ok: true, status: "sent", words: "Sent to Alpaca LIVE: accepted." },
    ...extra,
  });

  async function previewed(extra: Record<string, Answer> = {}) {
    const calls = server(answers(extra));
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    form(box).requestSubmit();
    await settle();
    return { calls, box };
  }

  const pick = (box: HTMLElement, name: string, v: string) => {
    const s = form(box).elements.namedItem(name) as HTMLSelectElement;
    s.value = v;
    s.dispatchEvent(new Event("change", { bubbles: true }));
  };
  const unit = (box: HTMLElement, u: string) => (box.querySelector(`button[data-unit="${u}"]`) as HTMLButtonElement).click();

  for (const [session, said] of [["extended", "EXTENDED HOURS"], ["overnight", "OVERNIGHT"]] as const)
    it(`${session}: the Preview asks for whole shares at a limit in that session, and Send · LIVE arms and sends it`, async () => {
      const words = `BUY 2 SPY, LIMIT 100.00, DAY, ${said}, Alpaca LIVE`;
      const calls = server(answers({ "/api/alpaca/live/preview": { ok: true, mode: "live", ref: "L1", words, facts: [], src: "s" } }));
      const box = await livePage();
      type(box, "symbol", "spy");
      pick(box, "session", session);
      const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
      expect([form(box).dataset.unit, typeSel.value, typeSel.disabled]).toEqual(["shares", "limit", true]);
      expect((box.querySelector('button[data-unit="dollars"]') as HTMLButtonElement).disabled).toBe(true);
      expect(form(box).textContent).toContain(WHOLE_ONLY);
      type(box, "qty", "2");
      type(box, "limit_price", "100.00");
      form(box).requestSubmit();
      await settle();
      expect(calls.filter((c) => c.path === "/api/alpaca/live/preview").map((c) => c.body)).toEqual([
        { symbol: "SPY", side: "buy", order_type: "limit", qty: "2", limit_price: "100.00", session, account_key: expect.any(String) },
      ]);
      expect(box.querySelector(".ap-preview")?.textContent).toContain(words);
      btn(box, "Send · LIVE").click();
      await settle();
      expect(calls.filter((c) => c.path === "/api/alpaca/live/arm").map((c) => c.body)).toEqual([{ ref: "L1" }]);
    });

  it("an answer for another session than the one asked is not used", async () => {
    server(answers({ "/api/alpaca/live/preview": { ok: true, mode: "live", ref: "L1", words: "BUY 2 SPY, LIMIT 100.00, DAY, Alpaca LIVE", facts: [], src: "s", terms: { side: "buy", symbol: "SPY", qty: "2", notional: null, order_type: "limit", limit_price: "100.00", session: "regular" } }, "/api/alpaca/live/end": { ok: true } }));
    const box = await livePage();
    type(box, "symbol", "spy");
    pick(box, "session", "extended");
    type(box, "qty", "2");
    type(box, "limit_price", "100.00");
    form(box).requestSubmit();
    await settle();
    expect(box.textContent).toContain(PREVIEW_NOT_READ);
    expect(btn(box, "Send · LIVE").disabled).toBe(true);
  });

  it("another session picked ends the Preview: Send sends nothing", async () => {
    const calls = server(answers({ "/api/alpaca/live/preview": { ok: true, mode: "live", ref: "L1", facts: [], src: "s" }, "/api/alpaca/live/end": { ok: true } }));
    const box = await livePage();
    type(box, "symbol", "spy");
    unit(box, "shares");
    pick(box, "order_type", "limit");
    type(box, "qty", "2");
    type(box, "limit_price", "100.00");
    form(box).requestSubmit();
    await settle();
    expect(btn(box, "Send · LIVE").disabled).toBe(false);
    pick(box, "session", "extended");
    expect(btn(box, "Send · LIVE").disabled).toBe(true);
    btn(box, "Send · LIVE").click();
    await settle();
    expect(calls.filter((c) => /\/(arm|send)$/.test(c.path))).toEqual([]);
  });

  it("the clock moving on changes nothing under a held Preview", async () => {
    const { box } = await previewed();
    const before = [form(box).dataset.unit, wantOf(form(box)), box.querySelector(".ap-preview")?.textContent];
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "post" } }));
    await settle();
    expect([form(box).dataset.unit, wantOf(form(box)), box.querySelector(".ap-preview")?.textContent]).toEqual(before);
    expect(btn(box, "Send · LIVE").disabled).toBe(false);
  });

  it("starts on dollars with no share count, whatever PAPER was on", async () => {
    localStorage.setItem("ticket.unit.alpaca.paper", "shares");
    server(answers({ "/api/alpaca/ticket": VIEW }));
    const paper = await page();
    type(paper, "qty", "100");
    paper.remove();
    const box = await livePage();
    expect(form(box).dataset.unit).toBe("dollars");
    expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("");
  });

  it("in regular hours takes MARKET or LIMIT in shares, and dollars at MARKET, with a Send that says LIVE", async () => {
    server(answers());
    const box = await livePage();
    expect(form(box).dataset.mode).toBe("live");
    expect(form(box).classList.contains("ap-live")).toBe(true);
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    expect([typeSel.closest("label")?.hidden, typeSel.disabled, typeSel.value]).toEqual([false, true, "market"]);
    expect(btn(box, "Send · LIVE")).toBeTruthy();
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    expect(wantOf(form(box))).toEqual({ symbol: "SPY", side: "buy", order_type: "market", notional: "100" });
    (box.querySelector('button[data-unit="shares"]') as HTMLButtonElement).click();
    type(box, "qty", "2");
    expect(wantOf(form(box))).toEqual({ symbol: "SPY", side: "buy", order_type: "market", qty: "2" });
    pick(box, "order_type", "limit");
    type(box, "limit_price", "100.00");
    expect(wantOf(form(box))).toEqual({ symbol: "SPY", side: "buy", order_type: "limit", qty: "2", limit_price: "100.00" });
  });

  it("Send · LIVE asks for arm, reads the switch fresh, and posts the ref once; double-click posts once", async () => {
    const { calls, box } = await previewed();
    expect(calls.find((c) => c.path === "/api/alpaca/live/preview")?.body).toEqual({ symbol: "SPY", side: "buy", order_type: "market", notional: "100", account_key: expect.any(String) });
    const before = calls.filter((c) => c.path === "/api/alpaca/live/trading").length;
    btn(box, "Send · LIVE").click();
    btn(box, "Send · LIVE").click();
    await settle();
    expect(box.querySelector(".ap-confirm")).toBeNull();
    expect(calls.filter((c) => c.path === "/api/alpaca/live/arm").map((c) => c.body)).toEqual([{ ref: "L1" }]);
    expect(calls.filter((c) => c.path === "/api/alpaca/live/trading").length).toBe(before + 1);
    expect(calls.filter((c) => c.path === "/api/alpaca/live/send").map((c) => c.body)).toEqual([{ ref: "L1" }]);
    expect(calls.some((c) => c.path === "/api/alpaca/send" || c.path === "/api/alpaca/preview")).toBe(false);
  });

  it("a form change while arm is in flight ends the Preview: nothing is sent", async () => {
    const arm = later();
    const { calls, box } = await previewed({ "/api/alpaca/live/arm": () => arm.p });
    btn(box, "Send · LIVE").click();
    await settle();
    type(box, "notional", "200");
    expect(btn(box, "Send · LIVE").disabled).toBe(true);
    arm.done({ ok: true, arm_for_s: 60 });
    await settle();
    expect(calls.some((c) => c.path === "/api/alpaca/live/send")).toBe(false);
  });

  it("an arm refusal sends nothing and ends the Preview", async () => {
    const { calls, box } = await previewed({ "/api/alpaca/live/arm": raw({ error: "Not armed right now." }, 400) });
    btn(box, "Send · LIVE").click();
    await settle();
    expect(calls.some((c) => c.path === "/api/alpaca/live/send")).toBe(false);
    expect(btn(box, "Send · LIVE").disabled).toBe(true);
    expect(box.textContent).toContain("Not armed right now.");
  });

  it("a switch read as off, or unread, on Send · LIVE sends nothing", async () => {
    for (const trading of [{ on: false, src: "x" }, { error: "no" }]) {
      document.body.replaceChildren();
      const { calls, box } = await previewed({ "/api/alpaca/live/trading": trading });
      btn(box, "Send · LIVE").click();
      await settle();
      expect(calls.some((c) => c.path === "/api/alpaca/live/send")).toBe(false);
      expect(box.textContent).toContain("on" in trading ? "was read as off" : "could not be read as on");
    }
  });

  it("a live Preview that does not say it is live never lights Send", async () => {
    const { box } = await previewed({ "/api/alpaca/live/preview": { ok: true, mode: "paper", ref: "L9", words: "w", facts: [], src: "s" } });
    expect(btn(box, "Send · LIVE").disabled).toBe(true);
    expect(box.textContent).toContain("did not say it is live");
  });

  it("off, it says so, with the screen password, and shows no form", async () => {
    server({ "/api/alpaca/live/ticket": { on: false, orders: [] } });
    const box = await livePage();
    expect(box.textContent).toContain("Alpaca LIVE trading is off");
    expect(box.querySelector("form.ap-form")).toBeNull();
  });

  it("its own working orders cancel on the live route", async () => {
    const calls = server(answers({ "/api/alpaca/live/cancel": { ok: true, words: "Cancel asked." } }));
    const box = await livePage();
    const cancel = [...box.querySelectorAll(".ap-row button")].find((b) => b.textContent === "Cancel") as HTMLButtonElement;
    cancel.click();
    await settle();
    (btn(box, "Yes, cancel") as HTMLButtonElement).click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/alpaca/live/cancel").map((c) => c.body)).toEqual([{ id: 3 }]);
    expect(calls.some((c) => c.path === "/api/alpaca/cancel")).toBe(false);
  });

  it("Books shows ALPACA LIVE · REAL MONEY while the live switch is on", async () => {
    server({ "/api/alpaca/live/ticket": LIVE_VIEW });
    const el = alpacaBooksPanel("live");
    document.body.append(el);
    await settle();
    expect(el.hidden).toBe(false);
    expect(el.querySelector("h2")?.textContent).toBe("ALPACA LIVE · REAL MONEY");
    expect(el.querySelectorAll(".ap-row").length).toBe(1);
  });
});

describe("the live switch on Setup", () => {
  it("turns on with the screen password and a confirm, off with one tap, and lowers the cap", async () => {
    let on = false;
    const calls = server({
      "/api/alpaca/live/trading": () => ({ on, keys: true, cap: 500, cap_default: 500, src: "x" }),
      "/api/alpaca/live/cap": { saved: true, cap: 100 },
    });
    const real = fetch;
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      if (init.method === "POST" && path === "/api/alpaca/live/trading") {
        on = JSON.parse(String(init.body)).on;
        calls.push({ method: "POST", path, body: JSON.parse(String(init.body)) });
        return new Response(JSON.stringify({ saved: true, on }), { status: 200 });
      }
      return real(path, init);
    });
    const el = alpacaLivePanel();
    document.body.append(el);
    await settle();
    const pw = el.querySelector('input[type="password"]') as HTMLInputElement;
    pw.value = "my password";
    btn(el, "Turn on").click();
    await settle();
    expect(calls.filter((c) => c.method === "POST").map((c) => c.body)).toEqual([{ on: true, confirm: true, password: "my password" }]);
    expect(pw.value).toBe("");
    (el.querySelector("button.onoff") as HTMLButtonElement).click();
    await settle();
    expect(calls.filter((c) => c.method === "POST").map((c) => c.body).at(-1)).toEqual({ on: false });
    const cap = el.querySelector('input[type="number"]') as HTMLInputElement;
    cap.value = "100";
    btn(el, "Set limit").click();
    await settle();
    expect(calls.find((c) => c.path === "/api/alpaca/live/cap")?.body).toEqual({ dollars: 100 });
    const asked: string[] = [];
    vi.stubGlobal("confirm", (t: string) => (asked.push(t), true));
    (el.querySelector('input[aria-label="Screen password to raise the limit"]') as HTMLInputElement).value = "my password";
    (el.querySelector('input[type="number"]') as HTMLInputElement).value = "2000";
    btn(el, "Set limit").click();
    await settle();
    expect(asked).toEqual(["Raise the live BUY limit from $500 to $2000? REAL MONEY."]);
    expect(calls.filter((c) => c.path === "/api/alpaca/live/cap").at(-1)?.body).toEqual({ dollars: 2000, from: 500, confirm: true, password: "my password" });
  });
});

describe("keys on the live switch", () => {
  const keyed = async (on: boolean) => {
    (window as any).PublicKeyCredential = function () {};
    const calls = server({
      "/api/keys/tap": (): any => ({ challenge: "Y2g", rp_id: "x", origin: location.origin, allow: ["a2V5"], user_verification: "required", handle: "aA", action: "x", timeout_ms: 60000 }),
      "/api/keys": { keys: [{ id: 1, kind: "device" }], here: location.origin },
      "/api/alpaca/live/trading": { on, keys: true, cap: 500, cap_default: 500, src: "x" },
      "/api/alpaca/live/cap": { saved: true, cap: 2000 },
    });
    vi.stubGlobal("navigator", {
      credentials: {
        get: async () => ({ id: "a2V5", response: { clientDataJSON: new ArrayBuffer(1), authenticatorData: new ArrayBuffer(1), signature: new ArrayBuffer(1) } }),
      },
    });
    await keysKept(true);
    const el = alpacaLivePanel();
    document.body.append(el);
    await settle();
    return { calls, el };
  };
  const taps = (el: HTMLElement) => [...el.querySelectorAll("button")].filter((b) => b.textContent === "Use fingerprint or key");

  it("turning on sends a key, not the password", async () => {
    const { calls, el } = await keyed(false);
    expect(taps(el).length).toBe(2);
    (el.querySelector('input[type="password"]') as HTMLInputElement).value = "typed";
    taps(el)[0].click();
    await settle();
    const tap = calls.find((c) => c.path === "/api/keys/tap");
    expect(tap?.body).toEqual({ action: "alpaca_live_on" });
    const sent = calls.find((c) => c.method === "POST" && c.path === "/api/alpaca/live/trading")?.body;
    expect(sent.on).toBe(true);
    expect(sent.confirm).toBe(true);
    expect(sent.key.id).toBe("a2V5");
    expect(sent.password).toBeUndefined();
  });

  it("raising the limit confirms with both amounts, then sends a key", async () => {
    const { calls, el } = await keyed(true);
    expect(taps(el).length).toBe(1);
    const asked: string[] = [];
    vi.stubGlobal("confirm", (t: string) => (asked.push(t), true));
    (el.querySelector('input[type="number"]') as HTMLInputElement).value = "2000";
    taps(el)[0].click();
    await settle();
    expect(calls.find((c) => c.path === "/api/keys/tap")?.body).toEqual({ action: "alpaca_live_cap_raise" });
    expect(asked).toEqual(["Raise the live BUY limit from $500 to $2000? REAL MONEY."]);
    const sent = calls.find((c) => c.path === "/api/alpaca/live/cap")?.body;
    expect(sent).toMatchObject({ dollars: 2000, from: 500, confirm: true });
    expect(sent.key.id).toBe("a2V5");
    expect(sent.password).toBeUndefined();
  });
});

describe("ALPACA LIVE in the one ticket", () => {
  const root = async (liveOn = true) => {
    const calls = server({
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": VIEW,
      "/api/alpaca/live/trading": liveOn ? { on: true, keys: true, cap: 500, src: "live row" } : { on: false, keys: true, cap: 500, src: "live row" },
      "/api/alpaca/live/ticket": LIVE_VIEW,
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=alpaca");
    const el = document.createElement("div");
    document.body.append(el);
    await oneTicket(el);
    await settle();
    return { el, calls };
  };
  const frame = (el: HTMLElement) => el.querySelector(".ot") as HTMLElement;

  it("opens on PAPER, and LIVE turns the whole ticket red with ALPACA · LIVE · REAL MONEY and the live routes", async () => {
    const { el, calls } = await root();
    expect(el.querySelector(".ot-words")?.textContent).toBe("ALPACA · PAPER");
    expect(frame(el).classList.contains("ot-live")).toBe(false);
    const liveBtn = [...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement;
    liveBtn.click();
    await settle();
    expect(el.querySelector(".ot-words")?.textContent).toBe("ALPACA · LIVE · REAL MONEY");
    expect(frame(el).classList.contains("ot-live")).toBe(true);
    expect(form(el).dataset.mode).toBe("live");
    expect(calls.some((c) => c.path === "/api/alpaca/live/ticket")).toBe(true);
    const paperBtn = [...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "PAPER") as HTMLButtonElement;
    paperBtn.click();
    await settle();
    expect(el.querySelector(".ot-words")?.textContent).toBe("ALPACA · PAPER");
    expect(frame(el).classList.contains("ot-live")).toBe(false);
    expect(form(el).dataset.mode).toBe("paper");
  });

  it("a flip takes a Preview away: the new form has none and the old one cannot send", async () => {
    const { el, calls } = await root();
    type(el, "symbol", "SPY");
    type(el, "qty", "2");
    type(el, "limit_price", "100");
    server({
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": VIEW,
      "/api/alpaca/preview": { ok: true, ref: "r1", words: "BUY 2 SPY", facts: [], src: "s" },
      "/api/alpaca/live/trading": { on: true, keys: true, cap: 500, src: "live row" },
      "/api/alpaca/live/ticket": LIVE_VIEW,
      "/api/alpaca/send": { ok: true, status: "sent", words: "x" },
    });
    form(el).requestSubmit();
    await settle();
    const old = btn(el, "Send");
    expect(old.disabled).toBe(false);
    ([...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    expect(btn(el, "Send · LIVE").disabled).toBe(true);
    old.click();
    await settle();
    expect(calls.some((c) => c.path === "/api/alpaca/send")).toBe(false);
  });

  it("a LIVE Send whose switch read is slow: flips wait for it, and a form left meanwhile sends nothing", async () => {
    let slow = false;
    let let_go!: (v: any) => void;
    const gate = new Promise((r) => (let_go = r));
    const calls = server({
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/webull/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": VIEW,
      "/api/alpaca/live/trading": () => (slow ? gate : { on: true, keys: true, cap: 500, src: "live row" }),
      "/api/alpaca/live/ticket": LIVE_VIEW,
      "/api/alpaca/live/preview": { ok: true, mode: "live", ref: "L1", words: "BUY $100.00 of SPY, MARKET, DAY, Alpaca LIVE", facts: [], src: "s" },
      "/api/alpaca/live/arm": { ok: true, armed_until: "t", arm_for_s: 60 },
      "/api/alpaca/live/send": { ok: true, status: "sent", words: "Sent." },
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=alpaca");
    const el = document.createElement("div");
    document.body.append(el);
    await oneTicket(el);
    await settle();
    ([...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    type(el, "symbol", "spy");
    type(el, "notional", "100");
    form(el).requestSubmit();
    await settle();
    slow = true;
    btn(el, "Send · LIVE").click();
    await settle();
    ([...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "PAPER") as HTMLButtonElement).click();
    ([...el.querySelectorAll(".ot-pick button")].find((b) => b.textContent === "WEBULL") as HTMLButtonElement).click();
    await settle();
    expect(el.querySelector(".ot-words")?.textContent).toBe("ALPACA · LIVE · REAL MONEY");
    expect(el.textContent).toContain("An order is on its way: its answer first.");
    el.remove();
    let_go({ on: true, keys: true, cap: 500, src: "live row" });
    await settle();
    expect(calls.some((c) => c.path === "/api/alpaca/live/send")).toBe(false);
  });

  it("LIVE is a link to Setup while its switch is off, never a button", async () => {
    const { el } = await root(false);
    expect([...el.querySelectorAll(".ot-flip button")].map((b) => b.textContent)).toEqual(["PAPER"]);
    expect(el.querySelector(".ot-flip a")?.textContent).toBe("LIVE");
  });

  it("a mode that cannot be read says mode unknown, red or not, and the form shows no live Send", async () => {
    let n = 0;
    server({
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": VIEW,
      "/api/alpaca/live/trading": () => (n++ < 1 ? { on: true, keys: true, cap: 500, src: "live row" } : { error: "down" }),
      "/api/alpaca/live/ticket": () => ({ error: "down" }),
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=alpaca");
    const el = document.createElement("div");
    document.body.append(el);
    await oneTicket(el);
    await settle();
    ([...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    expect(el.querySelector(".ot-words")?.textContent).toBe("ALPACA · mode unknown");
    expect(frame(el).classList.contains("ot-unknown")).toBe(true);
  });

  it("the address never carries LIVE: a visit always opens on PAPER", async () => {
    history.replaceState(null, "", "/ticket?broker=alpaca&mode=live&amode=live");
    server({
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": VIEW,
      "/api/alpaca/live/trading": { on: true, keys: true, cap: 500, src: "x" },
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    const el = document.createElement("div");
    document.body.append(el);
    await oneTicket(el);
    await settle();
    expect(el.querySelector(".ot-words")?.textContent).toBe("ALPACA · PAPER");
  });
});

describe("the Alpaca LIVE form's requests are its own (raw answers, nothing filled in)", () => {
  const view = (key: string | null, on = true) =>
    raw(fillView("alpaca", { ...LIVE_VIEW, on, positions_fresh: true, account: key === null ? null : { ...LIVE_VIEW.account, masked: "LV…34", key }, orders: [] }));
  const TERMS = { side: "buy", symbol: "SPY", qty: null, notional: "100", order_type: "market", limit_price: null, session: "regular" };
  const preview = raw({ ok: true, mode: "live", opening: true, account_checked: true, account_key: "KA", ref: "L1", words: "BUY $100.00 of SPY, MARKET, DAY, Alpaca LIVE", facts: [], src: "s", market_closed: false, expires_at: "2099-01-01T00:00:00Z", hold_for_s: 120, terms: TERMS });
  function liveServer(extra: Record<string, Answer> = {}) {
    let key: string | null = "KA";
    let on = true;
    const calls = server({
      "/api/alpaca/live/ticket": () => view(key, on),
      "/api/alpaca/live/trading": { on: true, keys: true, cap: 500, src: "x" },
      "/api/alpaca/live/preview": preview,
      "/api/alpaca/live/arm": raw({ ok: true, armed_until: "t", arm_for_s: 60 }),
      "/api/alpaca/live/end": raw({ ok: true, words: "Preview ended: nothing was sent." }),
      "/api/alpaca/live/send": raw({ ok: true, status: "sent", words: "Sent to Alpaca LIVE: accepted." }),
      ...extra,
    });
    return { calls, set: (k: string | null) => (key = k), off: (v: boolean) => (on = !v) };
  }
  const ends = (calls: any[]) => calls.filter((c) => c.path === "/api/alpaca/live/end").map((c) => c.body);
  const sends = (calls: any[]) => calls.filter((c) => c.path === "/api/alpaca/live/send");

  it("a key change while reading the switch ends the Preview and sends nothing", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const sw = later();
      let slow = false;
      const s = liveServer({ "/api/alpaca/live/trading": () => (slow ? sw.p : { on: true, keys: true, cap: 500, src: "x" }) });
      const box = await livePage();
      type(box, "symbol", "spy");
      type(box, "notional", "100");
      form(box).requestSubmit();
      await settle();
      slow = true;
      const go = btn(box, "Send · LIVE");
      go.click();
      await settle();
      s.set("KB");
      vi.advanceTimersByTime(10_000);
      await settle();
      sw.done({ on: true, keys: true, cap: 500, src: "x" });
      await settle();
      expect(ends(s.calls)).toContainEqual({ ref: "L1" });
      expect(sends(s.calls).length).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("A, then no account, then B: the dollars typed in A are emptied; the next Preview asks for nothing of A's", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const s = liveServer();
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    s.set(null);
    vi.advanceTimersByTime(10_000);
    await settle();
    s.set("KB");
    vi.advanceTimersByTime(10_000);
    await settle();
    expect((form(box).elements.namedItem("notional") as HTMLInputElement).value).toBe("");
    form(box).requestSubmit();
    await settle();
    for (const c of s.calls.filter((c) => c.path === "/api/alpaca/live/preview")) expect(c.body.notional).not.toBe("100");
    vi.useRealTimers();
  });

  it("dollars typed before the account is read are emptied when it is read", async () => {
    const first = later();
    let n = 0;
    server({ "/api/alpaca/live/ticket": () => (++n === 1 ? first.p : view("KA")) });
    const box = document.createElement("div");
    document.body.append(box);
    const done = alpacaTicketPage(box, { mode: "live" });
    type(box, "notional", "100");
    first.done(view("KA"));
    await done;
    await settle();
    expect((form(box).elements.namedItem("notional") as HTMLInputElement).value).toBe("");
    expect(box.textContent).toContain("set before the account was read");
  });

  it("off with the same account: Preview waits; the held Preview ends", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const s = liveServer();
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    form(box).requestSubmit();
    await settle();
    s.off(true);
    vi.advanceTimersByTime(10_000);
    await settle();
    expect(ends(s.calls)).toContainEqual({ ref: "L1" });
    vi.useRealTimers();
  });

  for (const how of ["the form alone is taken out", "the page is hidden into the back cache", "the shell leaves"] as const)
    it(`a Send reading the switch, then ${how}: nothing is sent, the Preview is ended, the answer is not lost`, async () => {
      const sw = later();
      let slow = false;
      const s = liveServer({ "/api/alpaca/live/trading": () => (slow ? sw.p : { on: true, keys: true, cap: 500, src: "x" }) });
      const box = await livePage();
      type(box, "symbol", "spy");
      type(box, "notional", "100");
      form(box).requestSubmit();
      await settle();
      slow = true;
      btn(box, "Send · LIVE").click();
      await settle();
      if (how === "the form alone is taken out") form(box).remove();
      else if (how === "the page is hidden into the back cache") window.dispatchEvent(new Event("pagehide"));
      else window.dispatchEvent(new Event(LEAVE));
      sw.done({ on: true, keys: true, cap: 500, src: "x" });
      await settle();
      expect(sends(s.calls).length).toBe(0);
      expect(ends(s.calls)).toContainEqual({ ref: "L1" });
    });

  it("a Send whose answer comes after the form is left shows above the page with its words", async () => {
    const answer = later();
    const s = liveServer({ "/api/alpaca/live/send": () => answer.p });
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    form(box).requestSubmit();
    await settle();
    btn(box, "Send · LIVE").click();
    await settle();
    window.dispatchEvent(new Event(LEAVE));
    box.remove();
    expect(orderNotices()!.textContent).toContain("A Send was on its way");
    answer.done(raw({ ok: true, status: "sent", words: "Sent to Alpaca LIVE: accepted." }));
    await settle();
    expect(orderNotices()!.textContent).toContain("BUY $100.00 of SPY");
    expect(orderNotices()!.textContent).toContain("Sent to Alpaca LIVE: accepted.");
    expect(sends(s.calls).length).toBe(1);
  });

  it("a Preview with no account key for a dollar BUY, or a Send answered 408, is never usable or refused", async () => {
    const s = liveServer({ "/api/alpaca/live/preview": raw({ ok: true, mode: "live", ref: "L1", words: "BUY $100.00 of SPY", src: "s" }) });
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    form(box).requestSubmit();
    await settle();
    expect(btn(box, "Send · LIVE").disabled).toBe(true);
    expect(box.textContent).toContain(PREVIEW_NOT_READ);
    expect(ends(s.calls)).toContainEqual({ ref: "L1" });
    document.body.replaceChildren();
    const t = liveServer({ "/api/alpaca/live/send": raw({ error: "Request timed out" }, 408) });
    const box2 = await livePage();
    type(box2, "symbol", "spy");
    type(box2, "notional", "100");
    form(box2).requestSubmit();
    await settle();
    btn(box2, "Send · LIVE").click();
    await settle();
    expect(box2.textContent).toContain("may be out");
    expect(sends(t.calls).length).toBe(1);
  });

  it("an order opened under another key is not named with the account read now", async () => {
    server({
      "/api/alpaca/live/ticket": () => raw(fillView("alpaca", { ...LIVE_VIEW, account: { ...LIVE_VIEW.account, masked: "LV…34", key: "KA" }, orders: [{ ...LIVE_VIEW.orders[0], symbol: "SPY", account_key: "OLD" }] })),
    });
    const box = await livePage();
    expect(box.textContent).toContain("account not checked");
    btn(box, "Cancel").click();
    expect(box.querySelector(".cx.ask")!.textContent).not.toContain("LV…34");
  });

  async function confirming(extra: Record<string, Answer> = {}) {
    const sw = later();
    let slow = false;
    const s = liveServer({ "/api/alpaca/live/trading": () => (slow ? sw.p : { on: true, keys: true, cap: 500, src: "x" }), ...extra });
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    form(box).requestSubmit();
    await settle();
    slow = true;
    btn(box, "Send · LIVE").click();
    await settle();
    return { s, sw, box };
  }

  it("signed out while Send reads the switch: nothing is sent, the Preview is ended", async () => {
    const { SIGNED_IN, SIGNED_OUT } = await import("../src/orderreq");
    try {
      const { s, sw } = await confirming();
      window.dispatchEvent(new Event(SIGNED_OUT));
      sw.done({ on: true, keys: true, cap: 500, src: "x" });
      await settle();
      expect(sends(s.calls).length).toBe(0);
      expect(ends(s.calls)).toContainEqual({ ref: "L1" });
    } finally {
      window.dispatchEvent(new Event(SIGNED_IN));
    }
  });

  it("the form taken out and put back in the same task while Send reads the switch: nothing is sent", async () => {
    const { s, sw, box } = await confirming();
    const f = form(box);
    const parent = f.parentNode!;
    const next = f.nextSibling;
    f.remove();
    parent.insertBefore(f, next);
    sw.done({ on: true, keys: true, cap: 500, src: "x" });
    await settle();
    expect(sends(s.calls).length).toBe(0);
    expect(ends(s.calls)).toContainEqual({ ref: "L1" });
  });

  it("a view read with positions not fresh while Send reads the switch: nothing is sent, the Preview stays held", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let fresh = true;
      const { s, sw } = await confirming({ "/api/alpaca/live/ticket": () => raw(fillView("alpaca", { ...LIVE_VIEW, positions_fresh: fresh, account: { ...LIVE_VIEW.account, masked: "LV…34", key: "KA" }, orders: [] })) });
      fresh = false;
      vi.advanceTimersByTime(10_000);
      await settle();
      sw.done({ on: true, keys: true, cap: 500, src: "x" });
      await settle();
      expect(sends(s.calls).length).toBe(0);
      expect(ends(s.calls)).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a Send interrupted by a read not whole, its switch answering after a whole read: nothing is sent or ended, and a new Send · LIVE sends the same ref", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let fresh = true;
      const { s, sw, box } = await confirming({ "/api/alpaca/live/ticket": () => raw(fillView("alpaca", { ...LIVE_VIEW, positions_fresh: fresh, account: { ...LIVE_VIEW.account, masked: "LV…34", key: "KA" }, orders: [] })) });
      fresh = false;
      vi.advanceTimersByTime(10_000);
      await settle();
      fresh = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      sw.done({ on: true, keys: true, cap: 500, src: "x" });
      await settle();
      expect(sends(s.calls).length).toBe(0);
      expect(ends(s.calls)).toEqual([]);
      expect(btn(box, "Send · LIVE").disabled).toBe(false);
      btn(box, "Send · LIVE").click();
      await settle();
      expect(sends(s.calls).map((c: any) => c.body)).toEqual([{ ref: "L1" }]);
      expect(ends(s.calls)).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  for (const when of ["before click", "during arm", "during trading"] as const)
    for (const how of [
      "modifyWords",
      "emptyLine",
      "hideLine",
      "hideWordsEl",
      "hideSend",
      "detachReinsertLine",
      "hiddenDigit",
      "hiddenSpanWrap",
      "changeAria",
      "relabelSend",
      "sendHiddenSpan",
      "sendAriaLabel",
      "sendAriaLabelledBy",
      "wordsAriaLabelledBy",
      "opacityZero",
      "ariaHidden",
      "riskLabelForSend",
      "addedLabelForSend",
      "ariaHiddenUpper",
      "opacityCalcZero",
    ] as const)
      it(`displayed order ${how} ${when}: sends nothing and ends the Preview`, async () => {
        const sw = later();
        const arm = later();
        let slow = false;
        let holdArm = false;
        const s = liveServer({
          "/api/alpaca/live/arm": () => (holdArm ? arm.p : raw({ ok: true, armed_until: "t", arm_for_s: 60 })),
          "/api/alpaca/live/trading": () => (slow ? sw.p : { on: true, keys: true, cap: 500, src: "x" }),
        });
        const box = await livePage();
        type(box, "symbol", "spy");
        type(box, "notional", "100");
        form(box).requestSubmit();
        await settle();
        const shown = box.querySelector(".ap-preview") as HTMLElement;
        const lineP = shown.querySelector("p") as HTMLElement;
        const wordsEl = lineP.querySelector(".num") as HTMLElement;
        const send = btn(box, "Send · LIVE");
        let trigger = () => send.click();
        const tamper = () => {
          if (how === "modifyWords") wordsEl.textContent = "SELL 99 XYZ";
          else if (how === "emptyLine") lineP.replaceChildren();
          else if (how === "hideLine") lineP.hidden = true;
          else if (how === "hideWordsEl") wordsEl.hidden = true;
          else if (how === "hideSend") send.hidden = true;
          else if (how === "hiddenDigit") wordsEl.innerHTML = wordsEl.textContent!.replace("$100", "$10<span hidden>0</span>");
          else if (how === "hiddenSpanWrap") wordsEl.innerHTML = `<span hidden>${wordsEl.textContent}</span>`;
          else if (how === "changeAria") wordsEl.setAttribute("aria-label", "SELL 99 XYZ, from s");
          else if (how === "relabelSend") (send.firstChild as Text).data = "Preview";
          else if (how === "sendHiddenSpan") send.innerHTML = "Send<span hidden> · LIVE</span>";
          else if (how === "sendAriaLabel") send.setAttribute("aria-label", "Preview paper order");
          else if (how === "sendAriaLabelledBy") send.setAttribute("aria-labelledby", "fake-lbl");
          else if (how === "wordsAriaLabelledBy") wordsEl.setAttribute("aria-labelledby", "fake-lbl");
          else if (how === "opacityZero") wordsEl.style.opacity = "0";
          else if (how === "ariaHidden") wordsEl.setAttribute("aria-hidden", "true");
          else if (how === "riskLabelForSend") {
            const risk = box.querySelector('input[name="risk_dollars"]')!.closest("label") as HTMLLabelElement;
            send.id = "place-ap";
            risk.htmlFor = send.id;
            trigger = () => risk.click();
          } else if (how === "addedLabelForSend") {
            const lbl = document.createElement("label");
            lbl.htmlFor = "place-ap2";
            lbl.textContent = "Preview paper order";
            send.id = "place-ap2";
            box.append(lbl);
            trigger = () => lbl.click();
          } else if (how === "ariaHiddenUpper") wordsEl.setAttribute("aria-hidden", "TRUE");
          else if (how === "opacityCalcZero") wordsEl.style.opacity = "calc(0)";
          else {
            const next = lineP.nextSibling;
            lineP.remove();
            shown.insertBefore(lineP, next);
          }
        };
        const swBefore = s.calls.filter((c) => c.path === "/api/alpaca/live/trading").length;
        if (when === "before click") {
          tamper();
          trigger();
        } else if (when === "during arm") {
          holdArm = true;
          send.click();
          await settle();
          tamper();
          arm.done(raw({ ok: true, armed_until: "t", arm_for_s: 60 }));
        } else {
          slow = true;
          send.click();
          await settle();
          tamper();
          sw.done({ on: true, keys: true, cap: 500, src: "x" });
        }
        await settle();
        expect(sends(s.calls).length).toBe(0);
        expect(ends(s.calls)).toContainEqual({ ref: "L1" });
        expect(s.calls.filter((c) => c.path === "/api/alpaca/live/arm").length).toBe(when === "before click" ? 0 : 1);
        if (when !== "during trading") expect(s.calls.filter((c) => c.path === "/api/alpaca/live/trading").length).toBe(swBefore);
      });

  for (const kind of ["stale30s", "nullReadAt", "positionsNotFresh"] as const)
    it(`${kind} during in-flight arm followed by fresh recovery: sends nothing on the interrupted click, then explicit Send · LIVE sends once`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        let bad = false;
        let arms = 0;
        const arm = later();
        const s = liveServer({
          "/api/alpaca/live/arm": () => (++arms === 1 ? arm.p : raw({ ok: true, armed_until: "t", arm_for_s: 60 })),
          "/api/alpaca/live/ticket": () => {
            const base = fillView("alpaca", { ...LIVE_VIEW, positions_fresh: true, account: { ...LIVE_VIEW.account, masked: "LV…34", key: "KA" }, orders: [] });
            if (!bad) return raw(base);
            if (kind === "stale30s") return raw({ ...base, read_at: new Date(Date.now() - 30_000).toISOString() });
            if (kind === "nullReadAt") return raw({ ...base, read_at: null });
            return raw({ ...base, positions_fresh: false });
          },
        });
        const box = await livePage();
        type(box, "symbol", "spy");
        type(box, "notional", "100");
        form(box).requestSubmit();
        await settle();
        btn(box, "Send · LIVE").click();
        await settle();
        bad = true;
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(btn(box, "Send · LIVE").disabled).toBe(true);
        bad = false;
        vi.advanceTimersByTime(10_000);
        await settle();
        arm.done(raw({ ok: true, armed_until: "t", arm_for_s: 60 }));
        await settle();
        expect(sends(s.calls).length).toBe(0);
        expect(ends(s.calls)).toEqual([]);
        expect(btn(box, "Send · LIVE").disabled).toBe(false);
        btn(box, "Send · LIVE").click();
        await settle();
        expect(sends(s.calls).map((c: any) => c.body)).toEqual([{ ref: "L1" }]);
        expect(ends(s.calls)).toEqual([]);
      } finally {
        vi.useRealTimers();
      }
    });

  for (const during of ["arm", "trading"] as const)
    it(`between-timer freshness expiry and replacement during ${during}: blocks continuation, keeps hold, and sends on next explicit tap`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      const T0 = 1_700_000_000_000;
      let t = T0;
      const clock = vi.spyOn(Date, "now").mockImplementation(() => t);
      try {
        const flush = async () => {
          await new Promise((r) => setTimeout(r, 0));
          for (let i = 0; i < 16; i++) await Promise.resolve();
        };
        let poll = 0;
        const poll20 = later();
        let arms = 0;
        let holdsArm = true;
        let holdsSw = false;
        const arm = later();
        const sw = later();
        let snapSeq = 0;
        const mkView = (readMs: number, snapMs: number) =>
          raw({
            ...LIVE_VIEW,
            whole: true,
            positions_fresh: true,
            account: { ...LIVE_VIEW.account, masked: "LV…34", key: "KA" },
            orders: [],
            read_at: new Date(readMs).toISOString(),
            snap_us: snapMs * 1000 + ++snapSeq,
          });
        const s = liveServer({
          "/api/alpaca/live/arm": () => (during === "arm" && holdsArm && ++arms === 1 ? arm.p : raw({ ok: true, armed_until: "t", arm_for_s: 60 })),
          "/api/alpaca/live/trading": () => (during === "trading" && holdsSw ? sw.p : { on: true, keys: true, cap: 500, src: "x" }),
          "/api/alpaca/live/ticket": () => {
            poll++;
            if (poll === 1) return mkView(T0, T0 + 1);
            if (poll === 2) return mkView(T0 + 2_000, T0 + 10_000);
            if (poll === 3) return poll20.p;
            return mkView(t, t + 1);
          },
        });
        const box = await livePage();
        type(box, "symbol", "spy");
        type(box, "notional", "100");
        form(box).requestSubmit();
        await flush();

        t = T0 + 10_000;
        vi.advanceTimersByTime(10_000);
        await flush();

        t = T0 + 20_000;
        vi.advanceTimersByTime(10_000);
        await flush();

        for (const ms of [22_000, 24_000, 26_000]) {
          t = T0 + ms;
          vi.advanceTimersByTime(2_000);
        }
        await flush();
        expect(btn(box, "Send · LIVE").disabled).toBe(false);

        t = T0 + 26_500;
        if (during === "trading") holdsSw = true;
        btn(box, "Send · LIVE").click();
        await flush();

        t = T0 + 27_400;
        poll20.done(mkView(T0 + 27_300, T0 + 27_400));
        await flush();

        t = T0 + 27_500;
        holdsArm = false;
        holdsSw = false;
        if (during === "arm") arm.done(raw({ ok: true, armed_until: "t", arm_for_s: 60 }));
        else sw.done({ on: true, keys: true, cap: 500, src: "x" });
        await flush();

        expect(sends(s.calls).length).toBe(0);
        expect(ends(s.calls)).toEqual([]);
        expect(btn(box, "Send · LIVE").disabled).toBe(false);

        t = T0 + 27_600;
        btn(box, "Send · LIVE").click();
        await flush();
        expect(sends(s.calls).map((c: any) => c.body)).toEqual([{ ref: "L1" }]);
        expect(ends(s.calls)).toEqual([]);
      } finally {
        clock.mockRestore();
        vi.useRealTimers();
      }
    });

  it("idle same-account stale or null read_at recovery preserves manually entered planned stop and blocks Preview only while stale", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let stamp: "fresh" | "stale30s" | "nullReadAt" = "fresh";
      const s = liveServer({
        "/api/setup/ticket-guards": { stop_required: true, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "1.00" },
        "/api/alpaca/live/ticket": () => {
          const base = fillView("alpaca", { ...LIVE_VIEW, positions_fresh: true, account: { ...LIVE_VIEW.account, masked: "LV…34", key: "KA" }, orders: [] });
          if (stamp === "fresh") return raw(base);
          if (stamp === "stale30s") return raw({ ...base, read_at: new Date(Date.now() - 30_000).toISOString() });
          return raw({ ...base, read_at: null });
        },
      });
      const box = await livePage();
      type(box, "symbol", "spy");
      type(box, "notional", "100");
      type(box, "stop_price", "90");
      await settle();
      const stopIn = box.querySelector('input[name="stop_price"]') as HTMLInputElement;
      expect(stopIn.value).toBe("90");

      for (const bad of ["stale30s", "nullReadAt"] as const) {
        stamp = bad;
        vi.advanceTimersByTime(10_000);
        await settle();
        form(box).requestSubmit();
        await settle();
        expect(s.calls.filter((c) => c.path === "/api/alpaca/live/preview").length).toBe(0);

        stamp = "fresh";
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(stopIn.value).toBe("90");
      }

      form(box).requestSubmit();
      await settle();
      expect(stopIn.value).toBe("90");
      expect(s.calls.filter((c) => c.path === "/api/alpaca/live/preview").map((c) => c.body.stop_price)).toEqual(["90"]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the one ticket's switch read ends a held Alpaca LIVE Preview", () => {
  for (const [what, answer] of [
    ["off", { on: false, keys: true, cap: 500, src: "x" }],
    ["not read", raw({ error: "down" }, 503)],
  ] as const)
    it(`the switch read ${what} on coming back to the tab: the old Send · LIVE sends nothing`, async () => {
      let sw: any = { on: true, keys: true, cap: 500, src: "live row" };
      const calls = server({
        "/api/alpaca/trading": { on: true, src: "x" },
        "/api/alpaca/ticket": VIEW,
        "/api/alpaca/live/trading": () => sw,
        "/api/alpaca/live/ticket": LIVE_VIEW,
        "/api/alpaca/live/preview": { ok: true, mode: "live", ref: "L1", words: "BUY $100.00 of SPY, MARKET, DAY, Alpaca LIVE", facts: [], src: "s" },
        "/api/alpaca/live/arm": { ok: true, armed_until: "t", arm_for_s: 60 },
        "/api/alpaca/live/end": { ok: true, words: "Preview ended: nothing was sent." },
        "/api/alpaca/live/send": { ok: true, status: "sent", words: "Sent." },
        "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
      });
      history.replaceState(null, "", "/ticket?broker=alpaca");
      const el = document.createElement("div");
      document.body.append(el);
      await oneTicket(el);
      await settle();
      ([...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
      await settle();
      type(el, "symbol", "spy");
      type(el, "notional", "100");
      form(el).requestSubmit();
      await settle();
      const go = btn(el, "Send · LIVE");
      sw = answer;
      document.dispatchEvent(new Event("visibilitychange"));
      await settle();
      expect(go.disabled).toBe(true);
      sw = { on: true, keys: true, cap: 500, src: "live row" };
      go.click();
      await settle();
      expect(calls.some((c) => c.path === "/api/alpaca/live/send")).toBe(false);
      expect(calls.filter((c) => c.path === "/api/alpaca/live/end").map((c) => c.body)).toContainEqual({ ref: "L1" });
    });
});

describe("a SELL on the paper form goes only with shares typed", () => {
  it("shares the sizer worked out for a BUY: SELL empties them and previews nothing", async () => {
    const calls = server({
      "/api/setup/ticket-guards": { stop_required: true, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.20" },
      "/api/alpaca/ticket": { ...VIEW, account: { ...VIEW.account, masked: "PA…12", key: "KP" } },
      "/api/alpaca/preview": { ok: true, ref: "r1", words: "SELL 500 QQQ", facts: [], src: "s" },
    });
    const box = await page();
    type(box, "symbol", "QQQ");
    type(box, "risk_dollars", "100");
    type(box, "limit_price", "100");
    const qty = form(box).elements.namedItem("qty") as HTMLInputElement;
    expect(qty.value).toBe("500");
    (form(box).querySelector('input[value="sell"]') as HTMLInputElement).click();
    form(box).requestSubmit();
    await settle();
    expect(qty.value).toBe("");
    expect(box.textContent).not.toContain(SELL_TYPED);
    expect(calls.some((c) => c.path === "/api/alpaca/preview")).toBe(false);
  });
});

describe("a finished order opened under another key", () => {
  it("says the account was not checked", async () => {
    server({ "/api/alpaca/ticket": { ...VIEW, account: { ...VIEW.account, masked: "PA…12", key: "KP" }, orders: [{ id: 9, words: "BUY 1 SPY, LIMIT 98, DAY, Alpaca paper", state: "filled", status: "sent", working: false, filled_qty: "1", account_key: "OLD", src: "s" }] } });
    const box = await page();
    expect(box.textContent).toContain("BUY 1 SPY, LIMIT 98");
    expect(box.textContent).toContain(NOT_CHECKED);
  });
});

describe("the Alpaca form posts nothing past its owner", () => {
  it("signed out: Preview posts nothing, and a Cancel already asked posts nothing on Yes", async () => {
    const { SIGNED_IN, SIGNED_OUT } = await import("../src/orderreq");
    const calls = server({
      "/api/alpaca/ticket": { ...VIEW, account: { ...VIEW.account, masked: "PA…12", key: "KP" } },
      "/api/alpaca/preview": { ok: true, ref: "r1", words: "BUY 2 SPY, LIMIT 100, DAY, Alpaca paper", facts: [], src: "s" },
      "/api/alpaca/cancel": { ok: true, words: "Cancel asked." },
    });
    const box = await page();
    type(box, "symbol", "spy");
    type(box, "qty", "2");
    type(box, "limit_price", "100");
    btn(box, "Cancel").click();
    try {
      window.dispatchEvent(new Event(SIGNED_OUT));
      btn(box, "Yes, cancel")?.click();
      form(box).requestSubmit();
      await settle();
      expect(calls.some((c) => c.path === "/api/alpaca/cancel")).toBe(false);
      expect(calls.some((c) => c.path === "/api/alpaca/preview")).toBe(false);
    } finally {
      window.dispatchEvent(new Event(SIGNED_IN));
    }
  });

  it("shares typed stay typed when the account goes unread for one read and comes back the same", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let account: any = { ...VIEW.account, masked: "PA…12", key: "KP" };
      const calls = server({
        "/api/alpaca/ticket": () => ({ ...VIEW, account }),
        "/api/alpaca/preview": { ok: true, ref: "r1", words: "BUY 2 SPY, LIMIT 100, DAY, Alpaca paper", facts: [], src: "s" },
      });
      const box = await page();
      type(box, "symbol", "spy");
      type(box, "qty", "2");
      type(box, "limit_price", "100");
      account = null;
      vi.advanceTimersByTime(10_000);
      await settle();
      account = { ...VIEW.account, masked: "PA…12", key: "KP" };
      vi.advanceTimersByTime(10_000);
      await settle();
      expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("2");
      form(box).requestSubmit();
      await settle();
      expect(calls.find((c) => c.path === "/api/alpaca/preview")?.body.qty).toBe("2");
    } finally {
      vi.useRealTimers();
    }
  });

  it("LIVE: the Confirm button alone taken out while Confirm reads the switch: nothing is sent", async () => {
    const sw = later();
    let slow = false;
    const calls = server({
      "/api/alpaca/live/ticket": () => raw(fillView("alpaca", { ...LIVE_VIEW, positions_fresh: true, account: { ...LIVE_VIEW.account, masked: "LV…34", key: "KA" }, orders: [] })),
      "/api/alpaca/live/trading": () => (slow ? sw.p : { on: true, keys: true, cap: 500, src: "x" }),
      "/api/alpaca/live/preview": { ok: true, mode: "live", account_key: "KA", ref: "L1", words: "BUY $100.00 of SPY, MARKET, DAY, Alpaca LIVE", facts: [], src: "s" },
      "/api/alpaca/live/arm": { ok: true, armed_until: "t", arm_for_s: 60 },
      "/api/alpaca/live/end": { ok: true },
      "/api/alpaca/live/send": { ok: true, status: "sent", words: "Sent to Alpaca LIVE: accepted." },
    });
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    form(box).requestSubmit();
    await settle();
    slow = true;
    const go = btn(box, "Send · LIVE");
    go.click();
    await settle();
    go.remove();
    sw.done({ on: true, keys: true, cap: 500, src: "x" });
    await settle();
    expect(calls.some((c) => c.path === "/api/alpaca/live/send")).toBe(false);
    expect(calls.filter((c) => c.path === "/api/alpaca/live/end").map((c) => c.body)).toContainEqual({ ref: "L1" });
  });

  it("the one ticket: a slow switch read that fails after a newer one said on still ends the held Preview", async () => {
    const slowRead = later();
    let n = 0;
    const calls = server({
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": VIEW,
      "/api/alpaca/live/trading": () => {
        n++;
        return n === 3 ? slowRead.p : { on: true, keys: true, cap: 500, src: "live row" };
      },
      "/api/alpaca/live/ticket": LIVE_VIEW,
      "/api/alpaca/live/preview": { ok: true, mode: "live", ref: "L1", words: "BUY $100.00 of SPY, MARKET, DAY, Alpaca LIVE", facts: [], src: "s" },
      "/api/alpaca/live/arm": { ok: true, armed_until: "t", arm_for_s: 60 },
      "/api/alpaca/live/end": { ok: true, words: "Preview ended: nothing was sent." },
      "/api/alpaca/live/send": { ok: true, status: "sent", words: "Sent." },
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=alpaca");
    const el = document.createElement("div");
    document.body.append(el);
    await oneTicket(el);
    await settle();
    ([...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    type(el, "symbol", "spy");
    type(el, "notional", "100");
    form(el).requestSubmit();
    await settle();
    const go = btn(el, "Send · LIVE");
    const before = n;
    while (n < 3) {
      document.dispatchEvent(new Event("visibilitychange"));
      await settle();
    }
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(n).toBeGreaterThan(3);
    slowRead.done(raw({ error: "down" }, 503));
    await settle();
    expect(go.disabled).toBe(true);
    go.click();
    await settle();
    expect(before).toBeLessThan(3);
    expect(calls.some((c) => c.path === "/api/alpaca/live/send")).toBe(false);
    expect(calls.filter((c) => c.path === "/api/alpaca/live/end").map((c) => c.body)).toContainEqual({ ref: "L1" });
  });
});

describe("a Send already taken may still reach the broker", () => {
  it("its row says so and has no Cancel; a working row keeps Cancel", () => {
    const list = document.createElement("div");
    document.body.append(list);
    const cells = new CancelCells();
    const v = {
      account: { key: "KP" },
      orders: [
        { id: 1, words: "BUY 1 SPY, LIMIT 100, DAY, Alpaca paper", status: "sending", working: false, account_key: "KP", src: "s" },
        { id: 2, words: "BUY 2 SPY, LIMIT 99, DAY, Alpaca paper", status: "sent", state: "new", working: true, account_key: "KP", src: "s" },
      ],
    };
    paintOrders(list, v, cells);
    const rows = [...list.querySelectorAll(".ap-row")];
    const sending = rows.find((r) => r.textContent!.includes("BUY 1 SPY"))!;
    expect(sending.textContent).toContain(mayReach("Alpaca"));
    expect(sending.querySelector(".cx-btn")).toBeNull();
    const working = rows.find((r) => r.textContent!.includes("BUY 2 SPY"))!;
    expect(working.textContent).not.toContain(mayReach("Alpaca"));
    expect(working.querySelector(".cx-btn")?.textContent).toBe("Cancel");
  });

  it("turning a live switch off says working orders and Sends on their way apart", () => {
    expect(stillOpen(0, 0, "Alpaca")).toBe("");
    expect(stillOpen(2, 0, "Alpaca")).toContain("2 live orders are still working or unclear");
    const s = stillOpen(0, 1, "Webull");
    expect(s).toContain("1 live Send is on its way");
    expect(s).toContain(mayReach("Webull"));
    expect(s).not.toContain("with Cancel");
  });
});

describe("the held line names the account only where the ticket checked it", () => {
  const STILL = "Alpaca paper trading is off; the Preview is still held: send again.";
  const paperView = { ...VIEW, account: { ...VIEW.account, masked: "PA…12", key: "KP" } };
  const liveView = { ...LIVE_VIEW, account: { ...LIVE_VIEW.account, masked: "LA…34", key: "KL" } };

  async function sell(live: boolean, preview: any, send: Answer = { ok: true, status: "sent", words: "accepted" }) {
    const base = live ? "/api/alpaca/live" : "/api/alpaca";
    const calls = server({
      [`${base}/ticket`]: live ? liveView : paperView,
      ...(live ? { "/api/alpaca/live/trading": { on: true, keys: true, cap: 500, src: "x" }, "/api/alpaca/live/arm": { ok: true, armed_until: "t", arm_for_s: 60 } } : {}),
      [`${base}/preview`]: live ? { ...preview, mode: "live" } : preview,
      [`${base}/send`]: send,
    });
    const box = live ? await livePage() : await page();
    (form(box).querySelector('input[value="sell"]') as HTMLInputElement).click();
    type(box, "symbol", "spy");
    if (live) (box.querySelector('button[data-unit="shares"]') as HTMLButtonElement).click();
    type(box, "qty", "2");
    if (!live) type(box, "limit_price", "100");
    form(box).requestSubmit();
    await settle();
    return { calls, box, base };
  }

  const words = (live: boolean) => (live ? "SELL 2 SPY, MARKET, DAY, Alpaca LIVE" : "SELL 2 SPY, LIMIT 100.00, DAY, Alpaca paper");
  const line = (box: HTMLElement) => box.querySelector(".ap-preview")?.textContent ?? "";

  for (const live of [false, true]) {
    const mode = live ? "LIVE" : "paper";
    it(`${mode}: an exit not checked says "account not checked" and never the account the view shows`, async () => {
      const { box } = await sell(live, { ok: true, ref: "x1", words: words(live), opening: false, account_checked: false, account_key: undefined });
      const text = line(box);
      expect(text).toContain(`${words(live)} · account not checked`);
      expect(text).not.toContain(live ? "LA…34" : "PA…12");
      expect(btn(box, live ? "Send · LIVE" : "Send").disabled).toBe(false);
    });

    it(`${mode}: a checked exit says the account it was checked in`, async () => {
      const { box } = await sell(live, { ok: true, ref: "x2", words: words(live), opening: false });
      const text = line(box);
      expect(text).toContain(`${words(live)} · account ${live ? "LA…34" : "PA…12"}`);
      expect(text).not.toContain("account not checked");
    });
  }

  it("paper: a Send the ticket says is still held keeps its Preview, says so, and Send sends the same ref again", async () => {
    let n = 0;
    const { calls, box } = await sell(false, { ok: true, ref: "h1", words: words(false), opening: false }, () =>
      ++n === 1 ? raw({ error: STILL, still_held: true }, 400) : { ok: true, status: "sent", words: "accepted" },
    );
    btn(box, "Send").click();
    await settle();
    expect(line(box)).toContain(STILL);
    expect(line(box)).toContain(`${words(false)} · account PA…12`);
    expect(line(box)).not.toMatch(/nothing was sent/i);
    expect(calls.some((c) => c.path === "/api/alpaca/end")).toBe(false);
    expect(btn(box, "Send").disabled).toBe(false);
    btn(box, "Send").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/alpaca/send").map((c) => c.body)).toEqual([{ ref: "h1" }, { ref: "h1" }]);
  });

  it("LIVE: a still-held answer keeps the Preview held so a second Send · LIVE click sends the same ref once more", async () => {
    let n = 0;
    const live = STILL.replace("paper", "live");
    const { calls, box } = await sell(true, { ok: true, ref: "h2", words: words(true), opening: false }, () =>
      ++n === 1 ? raw({ error: live, still_held: true }, 400) : { ok: true, status: "sent", words: "accepted" },
    );
    btn(box, "Send · LIVE").click();
    await settle();
    expect(line(box)).toContain(live);
    expect(calls.filter((c) => c.path === "/api/alpaca/live/send")).toHaveLength(1);
    btn(box, "Send · LIVE").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/alpaca/live/arm").map((c) => c.body)).toEqual([{ ref: "h2" }, { ref: "h2" }]);
    expect(calls.filter((c) => c.path === "/api/alpaca/live/send").map((c) => c.body)).toEqual([{ ref: "h2" }, { ref: "h2" }]);
  });

  it("LIVE: backend NOT_ARMED still_held translates away obsolete second-tap confirm instructions", async () => {
    let n = 0;
    const NOT_ARMED = "This live Preview has no real-money confirm, or its minute is over: confirm it first (the second tap), then send within a minute. The Preview is still held.";
    const { calls, box } = await sell(true, { ok: true, ref: "h4", words: words(true), opening: false }, () =>
      ++n === 1 ? raw({ error: NOT_ARMED, still_held: true }, 400) : { ok: true, status: "sent", words: "accepted" },
    );
    btn(box, "Send · LIVE").click();
    await settle();
    expect(line(box)).toContain("The live check expired. The Preview is still held. Tap Send · LIVE again only if you want to place this order after the checks.");
    expect(line(box)).not.toContain("confirm it first");
    btn(box, "Send · LIVE").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/alpaca/live/send").map((c) => c.body)).toEqual([{ ref: "h4" }, { ref: "h4" }]);
  });

  it("a still-held answer after the form changed ends the Preview and offers no Send", async () => {
    const gate = later<any>();
    const { calls, box } = await sell(false, { ok: true, ref: "h3", words: words(false), opening: false }, () => gate.p);
    btn(box, "Send").click();
    await settle();
    type(box, "qty", "3");
    gate.done(raw({ error: STILL, still_held: true }, 400));
    await settle();
    expect(calls.filter((c) => c.path === "/api/alpaca/end").map((c) => c.body)).toContainEqual({ ref: "h3" });
    expect(btn(box, "Send").disabled).toBe(true);
    expect(document.body.textContent).toContain(HELD_ENDED);
    expect(document.body.textContent).not.toMatch(/send again/i);
  });
});

describe("CRYPTO on the Alpaca ticket", () => {
  it("CRYPTO takes a LIMIT in coins with no session or stop, says 24/7 · no close, and Send posts only its ref", async () => {
    const terms = { side: "buy", symbol: "BTC/USD", qty: "0.001", notional: null, order_type: "limit", limit_price: "50000", session: "regular", asset: "crypto" };
    const calls = server({
      "/api/alpaca/ticket": { ...VIEW, crypto_on: true },
      "/api/alpaca/coins": { coins: [{ symbol: "BTC/USD", tradable: true }], problem: null, src: "s" },
      "/api/alpaca/preview": { ref: "c1", words: "BUY 0.001 BTC/USD, LIMIT 50000, GTC CRYPTO, Alpaca paper", terms },
      "/api/alpaca/send": { ok: true, status: "sent", words: "Sent: accepted." },
    });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    expect(calls.some((c) => c.path === "/api/alpaca/coins?live=false")).toBe(true);
    expect((box.querySelector(".ap-crypto-line") as HTMLElement).hidden).toBe(false);
    btn(box, "Coins").click();
    type(box, "symbol", "BTC/USD");
    type(box, "qty", "0.001");
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    typeSel.value = "limit";
    typeSel.dispatchEvent(new Event("change", { bubbles: true }));
    type(box, "limit_price", "50000");
    form(box).requestSubmit();
    await settle();
    expect(calls.find((c) => c.path === "/api/alpaca/preview")?.body).toEqual({ symbol: "BTC/USD", side: "buy", order_type: "limit", qty: "0.001", limit_price: "50000", asset: "crypto", account_key: expect.any(String) });
    expect(btn(box, "Send").disabled).toBe(false);
    btn(box, "Send").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/alpaca/send").map((c) => c.body)).toEqual([{ ref: "c1" }]);
  });

  // Order rule C5: a reply not exactly a coin's Preview is not usable.
  it("a coin Preview whose terms are not a coin's is never held; with the crypto switch off it says so", async () => {
    server({
      "/api/alpaca/ticket": { ...VIEW, crypto_on: false },
      "/api/alpaca/coins": { coins: [], problem: null, src: "s" },
      "/api/alpaca/preview": { ref: "c2", words: "BUY 0.001 BTC/USD, LIMIT 50000, DAY, Alpaca paper" },
    });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    expect((box.querySelector(".ap-crypto-off") as HTMLElement).hidden).toBe(false);
    btn(box, "Coins").click();
    type(box, "symbol", "BTC/USD");
    type(box, "qty", "0.001");
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    typeSel.value = "limit";
    typeSel.dispatchEvent(new Event("change", { bubbles: true }));
    type(box, "limit_price", "50000");
    form(box).requestSubmit();
    await settle();
    expect(btn(box, "Send").disabled).toBe(true);
    btn(box, "STOCK").click();
    expect(wantOf(form(box)).asset).toBeUndefined();
  });

  it("a coin LIMIT in dollars is a LIMIT to the stop guard, as it is to the Preview", async () => {
    server({ "/api/alpaca/ticket": { ...VIEW, crypto_on: true }, "/api/alpaca/coins": { coins: [], problem: null, src: "s" } });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    btn(box, "$").click();
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    typeSel.value = "limit";
    typeSel.dispatchEvent(new Event("change", { bubbles: true }));
    type(box, "symbol", "BTC/USD");
    type(box, "notional", "10");
    type(box, "limit_price", "50000");
    type(box, "stop_offset", "100");
    expect(wantOf(form(box)).order_type).toBe("limit");
    expect(form(box).dataset.tgStop).toBe("49900.00");
  });
});

describe("a held Preview outlives a view that is not whole or not read", () => {
  for (const how of ["not whole", "failed"] as const)
    it(`a ${how} read keeps the Preview held, ends nothing and waits; a whole read lets the same ref go`, async () => {
      const { WAIT_WHOLE } = await import("../src/orderreq");
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        let now: "whole" | typeof how = "whole";
        const calls = server({
          "/api/alpaca/ticket": () => (now === "whole" ? VIEW : now === "failed" ? { error: "Alpaca did not answer" } : { ...VIEW, whole: false, problem: "coin orders: more of this ticket's orders than one read looks up" }),
          "/api/alpaca/preview": { ok: true, ref: "r1", words: "BUY 2 SPY", facts: [], src: "s" },
          "/api/alpaca/end": { ok: true },
          "/api/alpaca/send": { ok: true, status: "sent", words: "Sent: accepted." },
        });
        const box = await page();
        type(box, "symbol", "SPY");
        type(box, "qty", "2");
        type(box, "limit_price", "100");
        form(box).requestSubmit();
        await settle();
        expect(btn(box, "Send").disabled).toBe(false);
        now = how;
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(box.textContent).toContain(WAIT_WHOLE);
        expect(btn(box, "Send").disabled).toBe(true);
        btn(box, "Send").click();
        await settle();
        expect(calls.some((c) => c.path === "/api/alpaca/send")).toBe(false);
        now = "whole";
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(calls.some((c) => c.path === "/api/alpaca/end")).toBe(false);
        expect(btn(box, "Send").disabled).toBe(false);
        btn(box, "Send").click();
        await settle();
        expect(calls.filter((c) => c.path === "/api/alpaca/send").map((c) => c.body)).toEqual([{ ref: "r1" }]);
      } finally {
        vi.useRealTimers();
      }
    });
});

describe("a Preview the ticket holds is kept through reads that fail or name no account", () => {
  const STILL = "This program's own pace holds it back. This Send stopped before Alpaca was asked; the Preview is still held: send again.";
  const PREVIEW = { ok: true, ref: "r1", words: "BUY 2 SPY", facts: [], src: "s" };
  const fill = (box: HTMLElement) => {
    type(box, "symbol", "SPY");
    type(box, "qty", "2");
    type(box, "limit_price", "100");
    form(box).requestSubmit();
  };
  const sends = (calls: { path: string; body: any }[]) => calls.filter((c) => c.path === "/api/alpaca/send").map((c) => c.body.ref);
  const ended = (calls: { path: string }[]) => calls.some((c) => c.path === "/api/alpaca/end");

  it("a read that fails while a Send is on its way ends nothing; answered still held, the same ref goes on the next whole read", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let now: "whole" | "failed" = "whole";
      const later: { answer?: (v: any) => void } = {};
      let n = 0;
      const calls = server({
        "/api/alpaca/ticket": () => (now === "whole" ? VIEW : { error: "Alpaca did not answer" }),
        "/api/alpaca/preview": PREVIEW,
        "/api/alpaca/end": { ok: true },
        "/api/alpaca/send": () => (++n === 1 ? new Promise((res) => (later.answer = res)) : { ok: true, status: "sent", words: "Sent: accepted." }),
      });
      const box = await page();
      fill(box);
      await settle();
      btn(box, "Send").click();
      await settle();
      expect(later.answer).toBeDefined();
      now = "failed";
      vi.advanceTimersByTime(10_000);
      await settle();
      later.answer?.(raw({ error: STILL, still_held: true }, 400));
      await settle();
      expect(ended(calls)).toBe(false);
      expect(btn(box, "Send").disabled).toBe(true);
      now = "whole";
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(btn(box, "Send").disabled).toBe(false);
      btn(box, "Send").click();
      await settle();
      expect(sends(calls)).toEqual(["r1", "r1"]);
      expect(ended(calls)).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  for (const at of ["Preview", "Send"] as const)
    it(`shares the sizer wrote stay through a read on but not whole while the ${at} is on its way: nothing is ended, Send waits, then the same ref goes once on a whole read`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        let now: "whole" | "part" = "whole";
        const later: { answer?: (v: any) => void } = {};
        let n = 0;
        const SIZED = { ok: true, ref: "r1", words: "BUY 500 SPY", facts: [], src: "s" };
        const calls = server({
          "/api/setup/ticket-guards": { stop_required: true, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.20" },
          "/api/alpaca/ticket": () => (now === "whole" ? VIEW : { ...VIEW, whole: false, problem: "orders: not read" }),
          "/api/alpaca/preview": () => (at === "Preview" ? new Promise((res) => (later.answer = res)) : SIZED),
          "/api/alpaca/end": { ok: true },
          "/api/alpaca/send": () => (at === "Send" && ++n === 1 ? new Promise((res) => (later.answer = res)) : { ok: true, status: "sent", words: "Sent: accepted." }),
        });
        const box = await page();
        type(box, "symbol", "SPY");
        type(box, "risk_dollars", "100");
        type(box, "limit_price", "100");
        const qty = form(box).elements.namedItem("qty") as HTMLInputElement;
        expect(qty.value).toBe("500");
        form(box).requestSubmit();
        await settle();
        if (at === "Send") {
          btn(box, "Send").click();
          await settle();
        }
        expect(later.answer).toBeDefined();
        now = "part";
        vi.advanceTimersByTime(10_000);
        await settle();
        later.answer?.(at === "Preview" ? SIZED : raw({ error: STILL, still_held: true }, 400));
        await settle();
        expect(ended(calls)).toBe(false);
        expect(qty.value).toBe("500");
        expect(btn(box, "Send").disabled).toBe(true);
        now = "whole";
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(btn(box, "Send").disabled).toBe(false);
        btn(box, "Send").click();
        await settle();
        expect(sends(calls)).toEqual(at === "Send" ? ["r1", "r1"] : ["r1"]);
        expect(ended(calls)).toBe(false);
        expect(calls.filter((c) => c.path === "/api/alpaca/preview").map((c) => c.body.qty)).toEqual(["500"]);
      } finally {
        vi.useRealTimers();
      }
    });

  for (const asking of [false, true])
    it(`a read on, not whole and naming no account ${asking ? "while a Preview is asked" : "while one is held"} keeps it held; a whole read lets the same ref go`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        let now: "whole" | "none" = "whole";
        const later: { answer?: (v: any) => void } = {};
        const calls = server({
          "/api/alpaca/ticket": () => (now === "whole" ? VIEW : { ...VIEW, account: null, whole: false, problem: "account: not read" }),
          "/api/alpaca/preview": asking ? () => new Promise((res) => (later.answer = res)) : PREVIEW,
          "/api/alpaca/end": { ok: true },
          "/api/alpaca/send": { ok: true, status: "sent", words: "Sent: accepted." },
        });
        const box = await page();
        fill(box);
        await settle();
        now = "none";
        vi.advanceTimersByTime(10_000);
        await settle();
        if (asking) {
          expect(later.answer).toBeDefined();
          later.answer?.(PREVIEW);
          await settle();
        }
        expect(ended(calls)).toBe(false);
        expect(btn(box, "Send").disabled).toBe(true);
        now = "whole";
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(btn(box, "Send").disabled).toBe(false);
        btn(box, "Send").click();
        await settle();
        expect(sends(calls)).toEqual(["r1"]);
        expect(ended(calls)).toBe(false);
      } finally {
        vi.useRealTimers();
      }
    });

  it("Send held back on a read no newer than the last comes back on the next fresh whole read, for the same ref", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let stamp: "fresh" | "old" = "fresh";
      const calls = server({
        "/api/alpaca/ticket": () => (stamp === "fresh" ? VIEW : { ...VIEW, read_at: new Date(Date.now() - 60_000).toISOString() }),
        "/api/alpaca/preview": PREVIEW,
        "/api/alpaca/end": { ok: true },
        "/api/alpaca/send": { ok: true, status: "sent", words: "Sent: accepted." },
      });
      const box = await page();
      fill(box);
      await settle();
      stamp = "old";
      vi.advanceTimersByTime(10_000);
      await settle();
      btn(box, "Send").click();
      await settle();
      expect(sends(calls)).toEqual([]);
      expect(btn(box, "Send").disabled).toBe(true);
      stamp = "fresh";
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(btn(box, "Send").disabled).toBe(false);
      btn(box, "Send").click();
      await settle();
      expect(sends(calls)).toEqual(["r1"]);
      expect(ended(calls)).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("session-aware auto-defaults on Alpaca tickets", () => {
  it("paper ticket selects overnight + shares + locked limit during night phase, extended during pre, and sends session", async () => {
    const calls = server({
      "/api/alpaca/ticket": { ...VIEW, phase: "night" },
      "/api/alpaca/preview": { ok: true, ref: "n1", words: "BUY 2 SPY, LIMIT 100.00, OVERNIGHT, Alpaca paper", facts: [], src: "s" },
    });
    const box = await page();
    const sel = form(box).elements.namedItem("session") as HTMLSelectElement;
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    expect(sel.value).toBe("overnight");
    expect(form(box).dataset.unit).toBe("shares");
    expect(typeSel.value).toBe("limit");
    expect(typeSel.disabled).toBe(true);
    type(box, "symbol", "SPY");
    type(box, "qty", "2");
    type(box, "limit_price", "100.00");
    form(box).requestSubmit();
    await settle();
    expect(calls.find((c) => c.path === "/api/alpaca/preview")?.body).toMatchObject({
      symbol: "SPY",
      order_type: "limit",
      qty: "2",
      session: "overnight",
    });

    // Clear held preview via input, then transition to pre-market.
    type(box, "qty", "3");
    await settle();
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "pre" } }));
    await settle();
    expect(sel.value).toBe("extended");
    expect(form(box).dataset.unit).toBe("shares");
    expect(typeSel.value).toBe("limit");
    expect(typeSel.disabled).toBe(true);
  });

  async function live(phase: string) {
    const calls = server({ "/api/alpaca/live/ticket": { ...LIVE_VIEW, phase } });
    const box = document.createElement("div");
    document.body.append(box);
    await alpacaTicketPage(box, { mode: "live" });
    await settle();
    const val = (n: string) => (form(box).elements.namedItem(n) as HTMLInputElement).value;
    return { box, now: () => [val("session"), form(box).dataset.unit, val("order_type")], val, calls };
  }
  const clock = (phase: string) => window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase } }));

  it("LIVE follows the clock as PAPER does, with an empty share count, and is back on dollars at the open", async () => {
    const { box, now, val } = await live("night");
    expect(now()).toEqual(["overnight", "shares", "limit"]);
    expect(val("qty")).toBe("");
    expect(form(box).textContent).toContain(WHOLE_ONLY);
    clock("pre");
    expect(now()).toEqual(["extended", "shares", "limit"]);
    clock("regular");
    expect(now().slice(0, 2)).toEqual(["regular", "dollars"]);
    expect(wantOf(form(box)).order_type).toBe("market");
    expect(form(box).textContent).not.toContain(WHOLE_ONLY);
  });

  it("LIVE's Preview and Send do not move while the pointer is on them", async () => {
    const { box, now } = await live("regular");
    const actions = form(box).querySelector(".actions") as HTMLElement;
    const over = vi.spyOn(actions, "matches").mockReturnValue(true);
    clock("post");
    expect(now().slice(0, 2)).toEqual(["regular", "dollars"]);
    over.mockReturnValue(false);
    actions.dispatchEvent(new Event("mouseleave"));
    expect(now().slice(0, 2)).toEqual(["extended", "shares"]);
  });

  it.each([[true, "regular"], [false, "extended"]])("a LIVE Preview tapped as the hours change is not asked for in the old ones (pointer on it: %s)", async (on, after) => {
    const { box, now, calls } = await live("regular");
    vi.spyOn(form(box).querySelector(".actions") as HTMLElement, "matches").mockReturnValue(true);
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    clock("post");
    if (!on) vi.restoreAllMocks();
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path.endsWith("/preview"))).toEqual([]);
    expect(box.querySelector(".ap-preview")?.textContent).toContain(HOURS_MOVED);
    expect(now()[0]).toBe(after);
  });

  it("Regular picked by hand after the close is asked for as picked", async () => {
    const { box, calls } = await live("post");
    const ses = form(box).elements.namedItem("session") as HTMLSelectElement;
    ses.value = "regular";
    ses.dispatchEvent(new Event("change", { bubbles: true }));
    type(box, "symbol", "spy");
    type(box, "notional", "100");
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path.endsWith("/preview")).map((c) => c.body)).toEqual([expect.objectContaining({ order_type: "market", notional: "100" })]);
  });

  it("LIVE shares typed before the open stay shares at the open", async () => {
    const { box, now, val } = await live("pre");
    type(box, "qty", "3");
    clock("regular");
    expect(now().slice(0, 2)).toEqual(["regular", "shares"]);
    expect(val("qty")).toBe("3");
  });

  /** LIVE in regular hours on shares, at MARKET, with 5 typed. */
  async function atMarket() {
    const t = await live("regular");
    (t.box.querySelector('button[data-unit="shares"]') as HTMLButtonElement).click();
    type(t.box, "symbol", "spy");
    type(t.box, "qty", "5");
    const sel = form(t.box).elements.namedItem("order_type") as HTMLSelectElement;
    sel.value = "market";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    return t;
  }

  it("LIVE shares at MARKET are at a limit through the night, and at MARKET again at the open", async () => {
    const { box, now, val, calls } = await atMarket();
    for (const [phase, session] of [["post", "extended"], ["night", "overnight"], ["pre", "extended"]]) {
      clock(phase);
      expect(now()).toEqual([session, "shares", "limit"]);
    }
    clock("regular");
    expect(now()).toEqual(["regular", "shares", "market"]);
    expect(val("qty")).toBe("5");
    expect((form(box).elements.namedItem("order_type") as HTMLSelectElement).disabled).toBe(false);
    expect((box.querySelector(".limit-row") as HTMLElement).hidden).toBe(true);
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path.endsWith("/preview")).map((c) => c.body)).toEqual([expect.objectContaining({ order_type: "market", qty: "5" })]);
  });

  it("a limit typed while LIVE was locked to LIMIT is a pick: it stays at the open", async () => {
    const { box, now, val } = await atMarket();
    clock("post");
    type(box, "limit_price", "101.50");
    clock("regular");
    expect(now()).toEqual(["regular", "shares", "limit"]);
    expect(val("limit_price")).toBe("101.50");
  });

  it("LIVE's coins open after the close on the type they do before it", async () => {
    const { box, val } = await atMarket();
    clock("post");
    (box.querySelector('button[data-asset="crypto"]') as HTMLButtonElement).click();
    expect([val("order_type"), val("qty"), val("session")]).toEqual(["market", "", "regular"]);
    clock("regular");
    expect(val("order_type")).toBe("market");
  });

  it("a session never brings back shares left in the box under dollars", async () => {
    const { box, val } = await live("regular");
    (box.querySelector('button[data-unit="shares"]') as HTMLButtonElement).click();
    type(box, "qty", "100");
    (box.querySelector('button[data-unit="dollars"]') as HTMLButtonElement).click();
    clock("post");
    expect(form(box).dataset.unit).toBe("shares");
    expect(val("qty")).toBe("");
  });
});

describe.each([["paper", "/api/alpaca/ticket", VIEW], ["live", "/api/alpaca/live/ticket", LIVE_VIEW]] as const)("Track price toggle on Alpaca %s ticket", (mode, path, view) => {
  it("polls /api/schwab/quote only while Track price is ON, updates limit_price, and stops polling when OFF", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let ask = 200.5;
      const calls = server({
        [path]: { ...view, phase: "regular" },
        "/api/schwab/quote": () => ({ symbol: "SPY", realtime: true, age_s: 0, bid: 200.4, ask, last: ask, src: "schwab" }),
      });
      const box = document.createElement("div");
      document.body.append(box);
      await alpacaTicketPage(box, { mode });
      await settle();
      // LIVE opens on dollars, which go at MARKET.
      (box.querySelector('button[data-unit="shares"]') as HTMLButtonElement).click();
      const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
      typeSel.value = "limit";
      typeSel.dispatchEvent(new Event("change", { bubbles: true }));
      type(box, "symbol", "SPY");
      const trackBtn = box.querySelector(".limit-track-btn") as HTMLButtonElement;
      const lim = form(box).elements.namedItem("limit_price") as HTMLInputElement;
      expect(trackBtn.getAttribute("aria-pressed")).toBe("false");

      // OFF: zero quote requests.
      vi.advanceTimersByTime(4000);
      await settle();
      expect(calls.filter((c) => c.path.startsWith("/api/schwab/quote")).length).toBe(0);

      // ON: fetches quote immediately and updates limit_price.
      trackBtn.click();
      await settle();
      expect(trackBtn.getAttribute("aria-pressed")).toBe("true");
      expect(lim.value).toBe("200.50");
      const before = calls.filter((c) => c.path.startsWith("/api/schwab/quote")).length;
      expect(before).toBeGreaterThanOrEqual(1);

      ask = 201.15;
      vi.advanceTimersByTime(2000);
      await settle();
      expect(lim.value).toBe("201.15");

      // OFF again: stops polling.
      trackBtn.click();
      const afterOff = calls.filter((c) => c.path.startsWith("/api/schwab/quote")).length;
      vi.advanceTimersByTime(4000);
      await settle();
      expect(calls.filter((c) => c.path.startsWith("/api/schwab/quote")).length).toBe(afterOff);
    } finally {
      vi.useRealTimers();
      localStorage.removeItem("jz.ticket.trackPrice.v1");
    }
  });
});

describe.each([["paper", "/api/alpaca/ticket", VIEW], ["live", "/api/alpaca/live/ticket", LIVE_VIEW]] as const)("Track price overnight on Alpaca %s ticket", (mode, path, view) => {
  it.each([[2, 200.5, "200.50"], [6265, 200.5, "200.50"], [17 * 3600, 200.5, ""], [2, null, ""]])("an overnight quote %i s old with the ask %s puts '%s' in the box when Schwab's is from before 8 pm", async (age, ask, want) => {
    server({
      [path]: { ...view, phase: "night" },
      "/api/schwab/quote": { symbol: "SPY", realtime: true, age_s: 6265, bid: 210, ask: 211, last: 211, src: "schwab" },
      "/api/alpaca/quotes?symbols=SPY&overnight=true": () => ({ quotes: [{ symbol: "SPY", last: 200, bid: 200.4, ask, quote_time_ms: Date.now() - age * 1000 }] }),
    });
    const box = document.createElement("div");
    document.body.append(box);
    await alpacaTicketPage(box, { mode });
    await settle();
    (box.querySelector('button[data-unit="shares"]') as HTMLButtonElement).click();
    type(box, "symbol", "SPY");
    const f = form(box);
    const typeSel = f.elements.namedItem("order_type") as HTMLSelectElement;
    typeSel.value = "limit";
    typeSel.dispatchEvent(new Event("change", { bubbles: true }));
    const s = f.elements.namedItem("session") as HTMLSelectElement;
    s.value = "overnight";
    s.dispatchEvent(new Event("change", { bubbles: true }));
    (box.querySelector(".limit-track-btn") as HTMLButtonElement).click();
    await settle();
    expect((f.elements.namedItem("limit_price") as HTMLInputElement).value).toBe(want);
  });

  it("takes the extended session's price out of the box when tonight has no ask yet", async () => {
    let schwab: any = { age_s: 1, bid: 210, ask: 211 };
    server({
      [path]: { ...view, phase: "post" },
      "/api/schwab/quote": () => ({ symbol: "SPY", realtime: true, last: 211, src: "schwab", ...schwab }),
      "/api/alpaca/quotes?symbols=SPY&overnight=true": () => ({ quotes: [{ symbol: "SPY", last: 200, bid: 200.4, quote_time_ms: Date.now() - 1000 }] }),
    });
    const box = document.createElement("div");
    document.body.append(box);
    await alpacaTicketPage(box, { mode });
    await settle();
    (box.querySelector('button[data-unit="shares"]') as HTMLButtonElement).click();
    type(box, "symbol", "SPY");
    const f = form(box);
    const pick = (name: string, v: string) => {
      const e = f.elements.namedItem(name) as HTMLSelectElement;
      e.value = v;
      e.dispatchEvent(new Event("change", { bubbles: true }));
    };
    pick("order_type", "limit");
    pick("session", "extended");
    const track = box.querySelector(".limit-track-btn") as HTMLButtonElement;
    track.click();
    await settle();
    const limit = () => (f.elements.namedItem("limit_price") as HTMLInputElement).value;
    expect(limit()).toBe("211.00");
    schwab = { age_s: 6265, bid: 210, ask: 211 };
    pick("session", "overnight");
    await new Promise((r) => setTimeout(r, 2100));
    await settle();
    expect(limit()).toBe("");
    expect(track.textContent).toBe("Track price: ON, no ask now");
  });
});

describe("purge old finished order notifications", () => {
  const clearKey = "station.ticket.cleared.alpaca.paper";

  it("compact mode hides finished/refused/cancelled/not_sent rows and empty heading, while keeping working, sending, and unclear rows", async () => {
    const oldRows = [
      { id: 10, words: "BUY 1 AAA, LIMIT 1.00, DAY, Alpaca paper", status: "sent", state: "filled", working: false, answer: "accepted", src: "s" },
      { id: 11, words: "BUY 2 BBB, LIMIT 2.00, DAY, Alpaca paper", status: "sent", state: "canceled", working: false, answer: "", src: "s" },
      { id: 12, words: "BUY 3 CCC, LIMIT 3.00, DAY, Alpaca paper", status: "not_sent", state: "not_sent", working: false, answer: "stale quote", src: "s" },
      { id: 13, words: "BUY 4 DDD, LIMIT 4.00, DAY, Alpaca paper", status: "refused", state: "refused", working: false, answer: "rejected", src: "s" },
    ];
    server({ "/api/alpaca/ticket": { ...VIEW, orders: oldRows } });
    const emptyBox = document.createElement("div");
    document.body.append(emptyBox);
    await alpacaTicketPage(emptyBox, { compact: true });
    await settle();
    expect(emptyBox.querySelectorAll(".ap-own .ap-row").length).toBe(0);
    expect((emptyBox.querySelector(".ap-ord-head") as HTMLElement).hidden).toBe(true);
    expect(emptyBox.textContent).not.toContain("No Alpaca paper order of yours is working.");
    emptyBox.remove();

    const mixedRows = [
      ...oldRows,
      { id: 20, words: "BUY 5 WORK, LIMIT 5.00, DAY, Alpaca paper", status: "sent", state: "new", working: true, src: "s" },
      { id: 21, words: "BUY 6 SEND, LIMIT 6.00, DAY, Alpaca paper", status: "sending", state: "sending", working: false, src: "s" },
      { id: 22, words: "BUY 7 UNCL, LIMIT 7.00, DAY, Alpaca paper", status: "unclear", state: "unclear", working: false, src: "s" },
    ];
    server({ "/api/alpaca/ticket": { ...VIEW, orders: mixedRows } });
    const box = document.createElement("div");
    document.body.append(box);
    await alpacaTicketPage(box, { compact: true });
    await settle();
    expect((box.querySelector(".ap-ord-head") as HTMLElement).hidden).toBe(false);
    expect((box.querySelector(".ap-clear-old") as HTMLElement).hidden).toBe(true);
    const text = box.querySelector(".ap-own")!.textContent!;
    expect(text).toContain("BUY 5 WORK");
    expect(text).toContain("BUY 6 SEND");
    expect(text).toContain("BUY 7 UNCL");
    expect(text).not.toContain("BUY 1 AAA");
    expect(text).not.toContain("BUY 2 BBB");
    expect(text).not.toContain("BUY 3 CCC");
    expect(text).not.toContain("BUY 4 DDD");
    expect(box.querySelector('.ap-own .ap-row[data-id="20"] .cx-btn')?.textContent).toBe("Cancel");
  });

  it("Clear old on full ticket persists watermark, hides old finished rows across mounts, preserves working/pending, and shows newer finished rows", async () => {
    try {
      localStorage.removeItem(clearKey);
      let orders = [
        { id: 10, words: "BUY 1 AAA, LIMIT 1.00, DAY, Alpaca paper", status: "sent", state: "filled", working: false, answer: "done", src: "s" },
        { id: 12, words: "BUY 2 BBB, LIMIT 2.00, DAY, Alpaca paper", status: "refused", state: "refused", working: false, answer: "403", src: "s" },
        { id: 15, words: "BUY 3 WORK, LIMIT 3.00, DAY, Alpaca paper", status: "sent", state: "new", working: true, src: "s" },
        { id: 16, words: "BUY 4 SEND, LIMIT 4.00, DAY, Alpaca paper", status: "sending", state: "sending", working: false, src: "s" },
      ];
      server({ "/api/alpaca/ticket": () => ({ ...VIEW, orders }) });
      const box = await page();
      const clearBtn = box.querySelector(".ap-clear-old") as HTMLButtonElement;
      expect(clearBtn.hidden).toBe(false);
      clearBtn.click();
      expect(clearBtn.hidden).toBe(true);
      expect(JSON.parse(localStorage.getItem(clearKey) || "{}").maxId).toBe(12);
      const afterClear = box.querySelector(".ap-own")!.textContent!;
      expect(afterClear).not.toContain("BUY 1 AAA");
      expect(afterClear).not.toContain("BUY 2 BBB");
      expect(afterClear).toContain("BUY 3 WORK");
      expect(afterClear).toContain("BUY 4 SEND");
      box.remove();

      orders = [
        ...orders,
        { id: 18, words: "BUY 5 NEWDONE, LIMIT 5.00, DAY, Alpaca paper", status: "sent", state: "filled", working: false, answer: "fresh", src: "s" },
      ];
      const box2 = await page();
      const afterRemount = box2.querySelector(".ap-own")!.textContent!;
      expect(afterRemount).not.toContain("BUY 1 AAA");
      expect(afterRemount).not.toContain("BUY 2 BBB");
      expect(afterRemount).toContain("BUY 3 WORK");
      expect(afterRemount).toContain("BUY 4 SEND");
      expect(afterRemount).toContain("BUY 5 NEWDONE");
      expect((box2.querySelector(".ap-clear-old") as HTMLButtonElement).hidden).toBe(false);
    } finally {
      localStorage.removeItem(clearKey);
    }
  });
});

describe("the reason no Preview can be made, in the order column", () => {
  const flat = { ...VIEW, positions: [], orders: [] };

  it("stands while a read is not whole, with nothing held or working, and goes with the next whole one", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const box = document.createElement("div");
    try {
      let now: any = flat;
      const calls = server({ "/api/alpaca/ticket": () => now, "/api/alpaca/preview": { ok: true, ref: "r1", words: "BUY 2 SPY", facts: [], src: "s" }, "/api/alpaca/end": { ok: true } });
      const list = () => box.querySelector(".ap-own")!.textContent!;
      const again = async (v: any) => {
        now = v;
        vi.advanceTimersByTime(10_000);
        await settle();
      };
      const previews = async () => {
        type(box, "symbol", "SPY");
        type(box, "qty", "2");
        type(box, "limit_price", "100");
        form(box).requestSubmit();
        await settle();
        return calls.filter((c) => c.path === "/api/alpaca/preview").length;
      };
      document.body.append(box);
      await alpacaTicketPage(box, { compact: true });
      await settle();
      expect(list()).toBe("");
      const part = { ...flat, whole: false, problem: "balance: Alpaca did not answer" };
      await again(part);
      expect(list()).toContain("Alpaca: balance: Alpaca did not answer");
      await again(part);
      expect(list()).toContain("Alpaca: balance: Alpaca did not answer");
      expect(await previews()).toBe(0);
      expect(box.textContent).toContain("Reading the account: preview again in a moment.");
      // A read that is whole can be acted on, whatever else it says: that is said once.
      await again({ ...flat, problem: "order 7: not at Alpaca in this account" });
      expect(list()).toBe("");
      await again(flat);
      expect(list()).toBe("");
      expect(await previews()).toBe(1);
    } finally {
      box.remove();
      vi.useRealTimers();
    }
  });
});

describe("the dials in the size boxes", () => {
  const turn = (el: HTMLElement, key: string) => {
    el.focus();
    const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
    el.dispatchEvent(e);
    const took = handleGlobalHotkey(e);
    return took && e.defaultPrevented;
  };
  const fine = (steps: Partial<typeof DEFAULT_CONFIG.steps>) => {
    const c = structuredClone(DEFAULT_CONFIG);
    c.bindings["trade.sizeUp"] = "F17";
    c.bindings["trade.sizeDown"] = "F16";
    Object.assign(c.steps, steps);
    saveHotkeyConfig(c);
  };
  const input = (box: HTMLElement, name: string) => form(box).elements.namedItem(name) as HTMLInputElement;
  const unitTo = (box: HTMLElement, u: string) => (box.querySelector(`button[data-unit="${u}"]`) as HTMLButtonElement).click();

  it("Up and Down take the big steps in Shares, the other dial takes ones, and a comma is read", async () => {
    server({ "/api/alpaca/ticket": VIEW });
    fine({ shares: 1 });
    const box = await page();
    unitTo(box, "shares");
    type(box, "symbol", "SPY");
    type(box, "qty", "100");
    const qty = input(box, "qty");
    expect(turn(qty, "ArrowUp")).toBe(true);
    expect(qty.value).toBe("200");
    expect(turn(qty, "F17")).toBe(true);
    expect(qty.value).toBe("201");
    turn(qty, "F16");
    turn(qty, "F16");
    expect(qty.value).toBe("199");
    qty.value = "1,000";
    turn(qty, "F17");
    expect(qty.value).toBe("1001");
    expect(wantOf(form(box)).qty).toBe("1001");
  });

  it("with % picked both dials move the percent shown, to 100 at most, and never the Shares behind it", async () => {
    server({ "/api/alpaca/ticket": VIEW });
    fine({ percent: 1 });
    const box = await page();
    unitTo(box, "shares");
    type(box, "qty", "50");
    unitTo(box, "percent");
    type(box, "percent", "25");
    const pct = input(box, "percent");
    turn(pct, "ArrowUp");
    expect(pct.value).toBe("35");
    turn(pct, "F17");
    expect(pct.value).toBe("36");
    pct.value = "95";
    turn(pct, "ArrowUp");
    expect(pct.value).toBe("100");
    pct.blur();
    handleGlobalHotkey(new KeyboardEvent("keydown", { key: "F16", cancelable: true }));
    expect(pct.value).toBe("99");
    unitTo(box, "shares");
    expect(["50", ""]).toContain(input(box, "qty").value);
  });

  it("Up and Down are left alone in the symbol and limit boxes, and with no box clicked", async () => {
    server({ "/api/alpaca/ticket": VIEW });
    const box = await page();
    unitTo(box, "shares");
    type(box, "qty", "100");
    type(box, "limit_price", "9.50");
    expect(turn(input(box, "symbol"), "ArrowUp")).toBe(false);
    expect(turn(input(box, "limit_price"), "ArrowUp")).toBe(false);
    (document.activeElement as HTMLElement).blur();
    expect(handleGlobalHotkey(new KeyboardEvent("keydown", { key: "ArrowUp", cancelable: true }))).toBe(false);
    expect([input(box, "qty").value, input(box, "limit_price").value]).toEqual(["100", "9.50"]);
  });

  it.each(["ArrowUp", "F17"])("%s after a Preview ends it: nothing can be sent without a new one", async (key) => {
    const calls = server({ "/api/alpaca/ticket": VIEW, "/api/alpaca/preview": { ok: true, ref: "p1", words: "BUY 1 SPY, LIMIT 9.50", facts: [], src: "s" } });
    fine({ shares: 1 });
    const box = await page();
    unitTo(box, "shares");
    type(box, "symbol", "SPY");
    type(box, "qty", "1");
    type(box, "limit_price", "9.50");
    btn(box, "Preview").click();
    await settle();
    expect(calls.filter((c) => c.path.startsWith("/api/alpaca/preview")).length).toBe(1);
    expect(btn(box, "Send").disabled).toBe(false);
    turn(input(box, "qty"), key);
    await settle();
    expect(input(box, "qty").value).toBe("2");
    const send = btn(box, "Send");
    expect(!send || send.disabled).toBe(true);
    expect(calls.some((c) => c.method === "POST" && /\/send$/.test(c.path))).toBe(false);
  });
});
