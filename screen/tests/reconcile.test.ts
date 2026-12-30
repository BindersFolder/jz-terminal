import { afterEach, describe, expect, it, vi } from "vitest";
import { desk } from "../src/pages/desk";

function answer(by: Record<string, unknown>) {
  const calls: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    calls.push({ method: init.method ?? "GET", path, body: init.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(by).find((k) => path === k);
    const v: any = key ? by[key] : { error: "no such endpoint" };
    const status = v?.status ?? (key ? 200 : 404);
    return new Response(JSON.stringify(v?.status ? v.body : v), { status });
  });
  return calls;
}

const settle = () => new Promise((r) => setTimeout(r, 0));
afterEach(() => vi.unstubAllGlobals());

const book = (strategy: string, mode: string, extra: object = {}) => ({
  strategy, mode, money: 5000, cash: 65.5, borrowed: 0, result: 0, result_src: "r", cash_put_in: 0, undo: null, src: "s", positions: [], working: [], ...extra,
});

const CLOSED = "Buying or selling the difference is not yet open for a live account. Use My trade, or Make this book match the broker.";

const DESK = (account: string) => ({
  mode: "paper",
  pause: false,
  refused: {},
  halts: [{ strategy: "bot1", reason: "books_mismatch", detail: "GLDM: the books hold 138, the broker's paper account holds 0", since: "2026-12-01T13:35:00Z", src: "table halts, row id=1" }],
  reconcile: {
    funds: [{ account, symbol: "GLDM", text: "GLDM: the books hold 138, the broker's account holds 0", halted: ["bot1"], books: [], src: "table halts", can_act: true, order_closed: account === "live" ? CLOSED : null }],
    orders: [],
    adjustments: [],
  },
  books: [book("bot1", "paper", { undo: { batch: 3, words: ["bot1 paper: no GLDM"], src: "x" } }), book("me", "live")],
  plans: [],
  connection: { ok: true, account: "DU…520", src: "x" },
});

const LOOK = (account: string) => ({
  account, symbol: "GLDM", read_at: "2026-12-01T15:00:00Z", account_holds: 0, own: 0, broker: 0, broker_src: "b", own_src: "o",
  books: [{ strategy: "bot1", shares: 69, avg_price: 71.5, src: "p1" }, { strategy: "bot1_ai", shares: 69, avg_price: 71.5, src: "p2" }],
  books_total: 138, difference: 138, proposal: { bot1: 0, bot1_ai: 0 }, blocked: [], last_close: { date: "2026-11-30", close: 70, src: "bars" }, halted: ["bot1"], real_money: account === "live",
  other_kinds: account === "paper" ? "The paper account also holds 5 OPT under GLDM, not its stock: Reconcile counts the stock only (0)" : "",
});

describe("Reconcile on the Books page", () => {
  it("paper: Look, then Match broker sends the shares after one confirm tap", async () => {
    const calls = answer({ "/api/desk": DESK("paper"), "/api/reconcile/look": LOOK("paper"), "/api/reconcile/books": { saved: true, words: "The books and the broker agree in GLDM." } });
    const root = document.createElement("div");
    await desk(root);
    expect(root.textContent).toContain("Reconcile GLDM");
    expect(root.textContent).toContain("PAPER");
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    btn("Look").click();
    await settle();
    await settle();
    expect(root.textContent).toContain("After adds up to 0");
    expect(root.textContent).toContain("also holds 5 OPT under GLDM");
    const worth = () => root.querySelector(".value-line")!.textContent;
    expect(worth()).toContain("bot1 +$4,933.50");
    const after = root.querySelector('input[aria-label="bot1 after"]') as HTMLInputElement;
    after.value = "70";
    after.dispatchEvent(new Event("input"));
    expect(worth()).toContain("bot1 −$70.00");
    after.value = "0";
    after.dispatchEvent(new Event("input"));
    btn("Match broker").click();
    expect(calls.some((c) => c.path === "/api/reconcile/books")).toBe(false);
    btn("Confirm").click();
    await settle();
    await settle();
    const sent = calls.find((c) => c.path === "/api/reconcile/books")!;
    expect(sent.body).toMatchObject({ account: "paper", symbol: "GLDM", shares: { bot1: 0, bot1_ai: 0 }, cash: "none", confirm: true });
    expect(root.textContent).toContain("agree in GLDM");
    expect(btn("Undo")).toBeTruthy();
  });

  it("live: REAL MONEY, the password asked and sent, never a confirm alone", async () => {
    const calls = answer({ "/api/desk": DESK("live"), "/api/reconcile/look": LOOK("live"), "/api/reconcile/books": { saved: true, words: "ok" }, "/api/reconcile/cash": { saved: true, words: "ok", broker: "This changes the terminal's books only: no money moved at the broker." } });
    const root = document.createElement("div");
    await desk(root);
    expect(root.textContent).toContain("REAL MONEY");
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    btn("Look").click();
    await settle();
    await settle();
    expect(btn("My trade")).toBeTruthy();
    const order = btn("Buy difference");
    expect(order.disabled).toBe(true);
    expect(root.textContent).toContain(CLOSED);
    order.click();
    await settle();
    expect(calls.some((c) => c.path.startsWith("/api/reconcile/order"))).toBe(false);
    btn("Match broker").click();
    const pw = root.querySelector('input[type="password"]') as HTMLInputElement;
    expect(pw).toBeTruthy();
    pw.value = "secret phrase";
    btn("Confirm").click();
    await settle();
    await settle();
    const sent = calls.find((c) => c.path === "/api/reconcile/books")!;
    expect(sent.body.password).toBe("secret phrase");
    expect(sent.body.confirm).toBeUndefined();
    expect(root.textContent).toContain("no money moves at the broker");
  });

  it("paper: Send carries the preview this screen was shown, its id and its limit", async () => {
    const preview = { account: "paper", symbol: "GLDM", side: "BUY", shares: 138, limit: 70.7, preview_id: "1764600000000-7", words: "BUY 138 GLDM, a limit of $70.70 for the day", real_money: false };
    const calls = answer({ "/api/desk": DESK("paper"), "/api/reconcile/look": LOOK("paper"), "/api/reconcile/order/preview": preview, "/api/reconcile/order/send": { saved: true, words: "Reconcile order sent" } });
    const root = document.createElement("div");
    await desk(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    btn("Look").click();
    await settle();
    await settle();
    btn("Buy difference").click();
    await settle();
    await settle();
    expect(root.textContent).toContain("a limit of $70.70");
    btn("Send BUY 138").click();
    btn("Confirm").click();
    await settle();
    await settle();
    const sent = calls.find((c) => c.path === "/api/reconcile/order/send")!;
    expect(sent.body).toMatchObject({ account: "paper", symbol: "GLDM", preview_id: "1764600000000-7", side: "BUY", shares: 138, limit: 70.7, confirm: true });
  });

  it("another contract under the symbol: named as yours, Match broker and My trade open", async () => {
    const LINE = "Your IBKR account also holds short 1 option contract under GLDM: that is yours and is not counted.";
    const calls = answer({
      "/api/desk": DESK("live"),
      "/api/reconcile/look": { ...LOOK("live"), other_kinds: LINE },
      "/api/live/own-trade": { saved: true, words: "your own GLDM in the live account: 10 to 13" },
    });
    const root = document.createElement("div");
    await desk(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    btn("Look").click();
    await settle();
    await settle();
    expect(root.textContent).toContain(LINE);
    expect(btn("Match broker").disabled).toBe(false);
    expect(btn("My trade").disabled).toBe(false);
    btn("Match broker").click();
    expect(root.querySelector('input[type="password"]')).not.toBeNull();
    btn("My trade").click();
    await settle();
    expect(calls.some((c) => c.path === "/api/live/own-trade")).toBe(true);
    expect(root.textContent).not.toContain("Check the IBKR app");
  });

  it("another contract under a book's fund, shares agreeing: one line, no panel", async () => {
    const LINE = "Your IBKR account also holds 2 option contracts under GLDM: that is yours and is not counted.";
    answer({
      "/api/desk": {
        ...DESK("live"),
        halts: [],
        reconcile: { funds: [], orders: [], adjustments: [], others: [{ account: "live", symbol: "GLDM", words: LINE, src: "the live broker's positions at the last read-back" }] },
      },
    });
    const root = document.createElement("div");
    await desk(root);
    const line = root.querySelector("#others-live-GLDM") as HTMLElement;
    expect(line.textContent).toBe(LINE);
    expect(line.querySelector("[data-src]")?.getAttribute("data-src")).toBe("the live broker's positions at the last read-back");
    expect(root.textContent).not.toContain("Reconcile GLDM");
  });

  it("live: a mistyped password stays on the page with the tries left", async () => {
    answer({
      "/api/desk": DESK("live"),
      "/api/reconcile/look": LOOK("live"),
      "/api/reconcile/books": { status: 403, body: { error: "wrong password, 4 tries left; nothing changed" } },
    });
    let out = 0;
    const gone = () => out++;
    window.addEventListener("station:logged-out", gone);
    const root = document.createElement("div");
    document.body.append(root);
    await desk(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    btn("Look").click();
    await settle();
    await settle();
    btn("Match broker").click();
    const pw = root.querySelector('input[type="password"]') as HTMLInputElement;
    pw.value = "typo";
    btn("Confirm").click();
    await settle();
    await settle();
    window.removeEventListener("station:logged-out", gone);
    expect(root.textContent).toContain("wrong password, 4 tries left");
    expect(out).toBe(0);
    expect(pw.isConnected).toBe(true);
    expect(pw.value).toBe("");
    expect(document.activeElement).toBe(pw);
    expect(btn("Confirm").disabled).toBe(false);
    root.remove();
  });

  const setCash = async (reply: () => Response | Promise<Response>) => {
    const sent: any[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      if (path !== "/api/reconcile/cash") return new Response("{}", { status: 404 });
      sent.push(JSON.parse(String(init.body)));
      return reply();
    });
    const { bookTools } = await import("../src/pages/reconcile");
    const t = bookTools(book("me", "live"), () => {});
    document.body.append(t);
    const btn = (w: string) => [...t.querySelectorAll("button")].find((b) => b.textContent === w) as HTMLButtonElement | undefined;
    btn("Set cash")!.click();
    (t.querySelector('[aria-label="Amount"]') as HTMLInputElement).value = "25";
    btn("Save")!.click();
    const pw = t.querySelector('input[type="password"]') as HTMLInputElement;
    pw.value = "secret phrase";
    btn("Confirm")!.click();
    await settle();
    await settle();
    return { t, sent, pw, btn };
  };

  it("live Set cash: a lost answer, a 5xx or another 4xx closes the ask, and nothing is sent again without a fresh ask", async () => {
    const replies: [string, () => Response | Promise<Response>][] = [
      ["a lost answer", () => Promise.reject(new TypeError("network"))],
      ["a 5xx", () => new Response(JSON.stringify({ error: "the store could not be written" }), { status: 500 })],
      ["a 409", () => new Response(JSON.stringify({ error: "the broker cannot be read now" }), { status: 409 })],
      ["another 403", () => new Response(JSON.stringify({ error: "a password is taken only from this machine" }), { status: 403 })],
    ];
    for (const [what, reply] of replies) {
      const { t, sent, pw, btn } = await setCash(reply);
      expect(sent, what).toHaveLength(1);
      expect(pw.isConnected, what).toBe(false);
      expect(btn("Confirm"), what).toBeUndefined();
      expect(btn("Save"), what).toBeTruthy();
      expect(t.querySelector(".out")!.textContent, what).not.toBe("");
      t.remove();
    }
  });

  it("live Set cash: Confirm and the tap wait for each other, and a touch that comes while Confirm's request is out sends nothing", async () => {
    (window as any).PublicKeyCredential = function () {};
    let touched: (v: unknown) => void = () => {};
    const buf = (s: string) => new TextEncoder().encode(s).buffer;
    const touch = { id: "a2V5", response: { clientDataJSON: buf("cd"), authenticatorData: buf("ad"), signature: buf("sg"), userHandle: null } };
    vi.stubGlobal("navigator", { credentials: { get: () => new Promise((ok) => (touched = ok)) } });
    const sent: any[] = [];
    let answer: () => void = () => {};
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      if (path === "/api/keys") return new Response(JSON.stringify({ keys: [{ id: 7, kind: "security_key" }], max: 10, here: location.origin }));
      if (path === "/api/keys/tap") return new Response(JSON.stringify({ challenge: "dGFw", rp_id: "x", origin: location.origin, handle: "aA", action: "reconcile:cash:me", timeout_ms: 60000 }));
      if (path !== "/api/reconcile/cash") return new Response("{}", { status: 404 });
      sent.push(JSON.parse(String(init.body)));
      await new Promise<void>((ok) => (answer = ok));
      return new Response(JSON.stringify({ error: "wrong password, 4 tries left; nothing changed" }), { status: 403 });
    });
    vi.resetModules();
    const { bookTools } = await import("../src/pages/reconcile");
    const t = bookTools(book("me", "live"), () => {});
    document.body.append(t);
    const btn = (w: string) => [...t.querySelectorAll("button")].find((b) => b.textContent === w) as HTMLButtonElement;
    btn("Set cash").click();
    (t.querySelector('[aria-label="Amount"]') as HTMLInputElement).value = "25";
    btn("Save").click();
    await settle();
    await settle();
    const tap = btn("Use fingerprint or key");
    expect(tap).toBeTruthy();
    (t.querySelector('input[type="password"]') as HTMLInputElement).value = "secret phrase";
    btn("Confirm").click();
    await settle();
    expect(sent).toHaveLength(1);
    expect(tap.disabled).toBe(true);
    answer();
    await settle();
    await settle();
    expect(tap.disabled).toBe(false);
    tap.click();
    await settle();
    touched(touch);
    await settle();
    await settle();
    expect(sent).toHaveLength(2);
    expect(sent[1].key).toBeTruthy();
    expect(btn("Confirm").disabled).toBe(true);
    btn("Confirm").click();
    answer();
    await settle();
    await settle();
    expect(sent).toHaveLength(2);
    tap.click();
    await settle();
    btn("Confirm").click();
    await settle();
    expect(sent).toHaveLength(3);
    touched(touch);
    await settle();
    await settle();
    expect(sent).toHaveLength(3);
    answer();
    await settle();
    expect(sent).toHaveLength(3);
    t.remove();
    delete (window as any).PublicKeyCredential;
  });

  it("live Set cash: a wrong password, a refused tap or the lock keeps the ask, its box emptied and focused", async () => {
    const replies: [number, string][] = [
      [403, "wrong password, 4 tries left; nothing changed"],
      [403, "the key was not taken: another action; nothing changed"],
      [429, "too many wrong tries; try again in 60 seconds"],
    ];
    for (const [status, error] of replies) {
      const { t, sent, pw, btn } = await setCash(() => new Response(JSON.stringify({ error }), { status }));
      expect(sent, error).toHaveLength(1);
      expect(t.textContent, error).toContain(error);
      expect(pw.isConnected && pw.value, error).toBe("");
      expect(document.activeElement, error).toBe(pw);
      expect(btn("Confirm")!.disabled, error).toBe(false);
      t.remove();
    }
  });
});
