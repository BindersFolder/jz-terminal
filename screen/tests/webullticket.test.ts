import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_CONFIG, handleGlobalHotkey, saveHotkeyConfig } from "../src/hotkeys";
import { webullBooksPanel, webullLivePanel, webullTicketPage, webullTradingSwitch, wantOf } from "../src/pages/webullticket";
import { oneTicket, dressWebull } from "../src/pages/oneticket";
import { cryptoPanel } from "../src/pages/setupcards";
import { PREVIEW_UNUSABLE as PREVIEW_NOT_READ, LEAVE, orderNotices } from "../src/orderreq";
import { fillFor, fillPreview, fillView } from "./fill";
import { wordsOf } from "../src/api";
import { setServerPhase } from "../src/tradinghours";

const said: [string, string][] = [];
vi.mock("../src/notices", async (real) => ({ ...(await real<object>()), say: (key: string, words: string) => void said.push([key, words]) }));

const VIEW_ONE_CASH = {
  on: true,
  picker: false,
  accounts: [
    { account_id: "wb-cash-1", account_type: "CASH", label: "CASH · ****1111" },
    { account_id: "wb-margin-1", account_type: "MARGIN", label: "MARGIN · ****2222" },
  ],
  account: { account_id: "wb-cash-1", account_type: "CASH", label: "CASH · ****1111", buying_power: 2000, cash: 1000, src: "Webull's sandbox account" },
  quote: { symbol: "SPY", bid: 499.9, ask: 500.1, price: 500.1, src: "IBKR's ask quote for SPY" },
  positions: [{ symbol: "SPY", qty: "10", free: "4", src: "p" }],
  orders: [
    { id: 7, words: "BUY 2 SPY, LIMIT 100, DAY, Webull paper", state: "SUBMITTED", status: "sent", working: true, filled_qty: "0", src: "table webull_orders, row 7" },
    { id: 8, words: "BUY 1 SPY, LIMIT 99, DAY, Webull paper", state: "SUBMITTED", status: "sent", working: true, filled_qty: "0", src: "table webull_orders, row 8" },
  ],
  src: "x",
};

const VIEW_MULTI_CASH = {
  ...VIEW_ONE_CASH,
  picker: true,
  accounts: [
    { account_id: "wb-cash-1", account_type: "CASH", label: "CASH · ****1111" },
    { account_id: "wb-margin-1", account_type: "MARGIN", label: "MARGIN · ****2222" },
    { account_id: "wb-cash-2", account_type: "CASH", label: "CASH · ****3333" },
  ],
};

type Answer = any | ((path: string, body: any) => any) | ((path: string, body: any) => Promise<any>);

function server(answers: Record<string, Answer>) {
  const calls: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const key = Object.keys(answers).find((k) => path.startsWith(k));
    const v = key ? answers[key] : { error: "no such endpoint" };
    const a = whole(path, method, typeof v === "function" ? await v(path, body) : v, body);
    return new Response(JSON.stringify(a), { status: key ? (a?.error ? 400 : 200) : 404 });
  });
  return calls;
}

/** Answers as the ticket writes them, where a test leaves a field out: a view says its mode, that its positions are fresh, and each row its symbol, account, mode and whether it works; a paper Preview says it is not live. */
function whole(path: string, method: string, a: any, asked: any = null): any {
  if (!a || typeof a !== "object") return a;
  const live = path.startsWith("/api/webull/live/");
  if (method === "POST" && /\/preview$/.test(path.split("?")[0]) && typeof a.ref === "string") {
    const p = fillPreview("webull", live, a, asked);
    // A LIVE Preview says it is live only where the test says so.
    if (live && !("live" in a)) delete p.live;
    return p;
  }
  if (method !== "GET" || !/^\/api\/webull(\/live)?\/ticket/.test(path) || typeof a.on !== "boolean" || !Array.isArray(a.orders)) return fillFor(method, path, a, asked);
  const acct = String(a.account?.account_id ?? "wb-cash-1");
  const orders = a.orders.map((o: any) => (o && typeof o === "object" ? { symbol: wordsOf(o.words)?.symbol ?? "SPY", account_id: acct, live, working: false, ...o } : o));
  return fillView("webull", { live, ...(Array.isArray(a.positions) ? { positions_fresh: true } : {}), ...a, orders });
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function page() {
  const box = document.createElement("div");
  document.body.append(box);
  await webullTicketPage(box);
  await settle();
  return box;
}

const form = (box: HTMLElement) => box.querySelector("form.wb-form") as HTMLFormElement;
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

describe("the Webull paper ticket", () => {
  it("Cancel asks with the order's words on a line of its own, and Yes sends the same cancel as before", async () => {
    const sold = { id: 5, words: "BUY 1 SNDL, LIMIT 1.00, DAY, Webull paper", state: "new", status: "sent", working: true, filled_qty: "0", src: "s" };
    const calls = server({ "/api/webull/ticket": { ...VIEW_ONE_CASH, orders: [sold] }, "/api/webull/cancel": { ok: true, words: "Cancel asked." } });
    const box = await page();
    btn(box, "Cancel").click();
    const cx = box.querySelector(".cx.ask")!;
    expect(cx.textContent).toBe("Cancel BUY 1 SNDL, LIMIT 1.00, DAY, Webull paper · account CASH · ****1111 (…\u2060sh-1)? Yes, cancel No");
    expect([...cx.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Yes, cancel", "No"]);
    btn(box, "Yes, cancel").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/cancel").map((c) => c.body)).toEqual([{ id: 5 }]);
  });

  it("after a cancel the order is one row with its final state, and the old answers are gone", async () => {
    let state = "new";
    const words = "BUY 1 SNDL, LIMIT 1.00, DAY, Webull paper";
    const row = () => ({ id: 5, words, state, status: "sent", working: state === "new", answer: "Sent: accepted.", filled_qty: "0", src: "s" });
    server({
      "/api/webull/ticket": () => ({ ...VIEW_ONE_CASH, orders: [row()] }),
      "/api/webull/cancel": () => {
        state = "CANCELLED";
        return { ok: true, words: "Cancel asked." };
      },
    });
    const box = await page();
    btn(box, "Cancel").click();
    btn(box, "Yes, cancel").click();
    await settle();
    const rows = [...box.querySelectorAll(".wb-own .wb-row")];
    expect(rows.map((r) => r.textContent)).toEqual([`${words} · CANCELLED · account CASH · ****1111 (…\u2060sh-1)`]);
    expect(box.querySelector(".wb-own")!.textContent).not.toContain("Sent: accepted.");
    expect(box.querySelector(".ob-told")).toBeNull();
    expect(box.querySelector(".cx")).toBeNull();
  });

  it("BUY | SELL is the shared side control, so the chosen side shows filled and the other dimmed", async () => {
    server({ "/api/webull/ticket": VIEW_ONE_CASH });
    const box = await page();
    const sides = form(box).querySelector('[aria-label="Side"]')!;
    expect(sides.classList.contains("ot-sides")).toBe(true);
    expect([...sides.querySelectorAll("label")].map((l) => l.textContent)).toEqual(["BUY", "SELL"]);
    expect((sides.querySelector('input[value="buy"]') as HTMLInputElement).checked).toBe(true);
  });

  it("a refused SELL reads the view again, so the next size is of what is held now; a refused BUY does not", async () => {
    const calls = server({ "/api/webull/ticket": VIEW_ONE_CASH, "/api/webull/preview": { error: "Over what is free to sell." } });
    const box = await page();
    for (const [side, more] of [["buy", 0], ["sell", 1]] as const) {
      (form(box).querySelector(`input[value="${side}"]`) as HTMLInputElement).click();
      type(box, "symbol", "spy");
      type(box, "qty", "2");
      type(box, "limit_price", "100.00");
      const views = () => calls.filter((c) => c.path.startsWith("/api/webull/ticket")).length;
      const before = views();
      form(box).requestSubmit();
      await settle();
      expect(box.textContent).toContain("Over what is free to sell.");
      expect(views() - before).toBe(more);
    }
  });

  it("Send posts only the ref of the Preview on screen, once", async () => {
    const calls = server({
      "/api/webull/ticket": VIEW_ONE_CASH,
      "/api/webull/preview": { ok: true, ref: "r1", words: "BUY 2 SPY, LIMIT 100.00, DAY, Webull paper", facts: [], src: "s", account_id: "wb-cash-1" },
      "/api/webull/send": { ok: true, status: "sent", words: "Sent: accepted by Webull's gateway." },
    });
    const box = await page();
    type(box, "symbol", "spy");
    type(box, "qty", "2");
    type(box, "limit_price", "100.00");
    expect(btn(box, "Send").disabled).toBe(true);
    form(box).requestSubmit();
    await settle();
    expect(calls.find((c) => c.path === "/api/webull/preview")?.body).toEqual({
      symbol: "SPY",
      side: "buy",
      order_type: "limit",
      qty: "2",
      limit_price: "100.00",
      account_id: "wb-cash-1",
    });
    expect(btn(box, "Send").disabled).toBe(false);
    btn(box, "Send").click();
    btn(box, "Send").click();
    await settle();
    const sends = calls.filter((c) => c.path === "/api/webull/send");
    expect(sends.map((c) => c.body)).toEqual([{ ref: "r1" }]);
  });

  it("any change to the form takes the Preview away", async () => {
    const calls = server({ "/api/webull/ticket": VIEW_ONE_CASH, "/api/webull/preview": { ok: true, ref: "r2", words: "BUY 2 SPY", facts: [], src: "s", account_id: "wb-cash-1" } });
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
    expect(calls.some((c) => c.path === "/api/webull/send")).toBe(false);
  });

  it("a Preview answer that comes after the form changed is dropped", async () => {
    let answer: (v: any) => void = () => {};
    server({ "/api/webull/ticket": VIEW_ONE_CASH, "/api/webull/preview": () => new Promise((r) => (answer = r)) });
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

  it("Extended or Overnight goes as a LIMIT and names its session; Regular adds nothing", async () => {
    server({ "/api/webull/ticket": VIEW_ONE_CASH });
    const box = await page();
    type(box, "symbol", "SOFI");
    type(box, "qty", "10");
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    typeSel.value = "market";
    const sel = form(box).elements.namedItem("session") as HTMLSelectElement;
    sel.value = "extended";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    type(box, "limit_price", "9.50");
    const w = wantOf(form(box));
    expect([w.order_type, w.limit_price, w.session]).toEqual(["limit", "9.50", "extended"]);
    expect(typeSel.disabled).toBe(true);
    sel.value = "regular";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    expect(wantOf(form(box)).session).toBeUndefined();
  });

  it("hides the account picker for one CASH account, shows it for multiple CASH accounts, and changing account drops Preview", async () => {
    server({ "/api/webull/ticket": VIEW_ONE_CASH });
    let box = await page();
    expect((box.querySelector(".wb-acct") as HTMLElement).hidden).toBe(true);
    expect(wantOf(form(box)).account_id).toBe("wb-cash-1");
    document.body.replaceChildren();

    const calls = server({
      "/api/webull/ticket": (path: string) =>
        path.includes("account_id=wb-cash-2")
          ? { ...VIEW_MULTI_CASH, account: { ...VIEW_MULTI_CASH.account, account_id: "wb-cash-2", label: "CASH · ****3333" } }
          : VIEW_MULTI_CASH,
      "/api/webull/preview": { ok: true, ref: "r3", words: "BUY 2 SPY", facts: [], src: "s", account_id: "wb-cash-1" },
    });
    box = await page();
    const acctRow = box.querySelector(".wb-acct") as HTMLElement;
    const sel = box.querySelector('select[name="account_id"]') as HTMLSelectElement;
    expect(acctRow.hidden).toBe(false);
    expect(sel.value).toBe("wb-cash-1");
    type(box, "symbol", "SPY");
    type(box, "qty", "1");
    type(box, "limit_price", "100");
    form(box).requestSubmit();
    await settle();
    expect(btn(box, "Send").disabled).toBe(false);
    sel.value = "wb-cash-2";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(btn(box, "Send").disabled).toBe(true);
    expect(calls.some((c) => c.path.includes("account_id=wb-cash-2"))).toBe(true);
  });

  it("opens on a shown account when the usual one is hidden, holding something or not, and says nothing of it", async () => {
    const { setShown, webullKey } = await import("../src/acctshown");
    setShown({ accounts: [webullKey(false, "wb-cash-1")] });
    try {
      for (const positions of [VIEW_MULTI_CASH.positions, []]) {
        server({
          "/api/webull/ticket": (path: string) => {
            const id = new URL(path, "http://x").searchParams.get("account_id") ?? "wb-cash-1";
            const account = { ...VIEW_MULTI_CASH.account, ...VIEW_MULTI_CASH.accounts.find((a) => a.account_id === id) };
            return { ...VIEW_MULTI_CASH, account, positions: id === "wb-cash-1" ? positions : [], orders: [] };
          },
        });
        const box = await page();
        const sel = box.querySelector('select[name="account_id"]') as HTMLSelectElement;
        expect(sel.value).toBe("wb-cash-2");
        expect(wantOf(form(box)).account_id).toBe("wb-cash-2");
        expect([...sel.options].map((x) => x.value)).not.toContain("wb-cash-1");
        expect(box.textContent).not.toMatch(/hidden|skipped|switched|1111/i);
        document.body.replaceChildren();
      }
    } finally {
      setShown({});
    }
  });

  it("its own working orders show with Cancel first, and Cancel all mine for two or more", async () => {
    const calls = server({
      "/api/webull/ticket": VIEW_ONE_CASH,
      "/api/webull/cancel": { ok: true, words: "cancel asked" },
    });
    const box = await page();
    const rows = [...box.querySelectorAll(".wb-row")];
    expect(rows.length).toBe(2);
    expect(rows[0].firstElementChild?.querySelector("button")?.textContent).toBe("Cancel");
    expect(btn(box, "Cancel all mine")).toBeTruthy();
    (rows[0].firstElementChild?.querySelector("button") as HTMLButtonElement).click();
    btn(box, "Yes, cancel").click();
    await settle();
    expect(calls.find((c) => c.path === "/api/webull/cancel")?.body).toEqual({ id: 7 });
    expect(box.textContent).toContain("cancel asked");
  });

  it("off, it says so and asks nothing more", async () => {
    const calls = server({ "/api/webull/ticket": { on: false, account: null, orders: [] } });
    const box = await page();
    expect(box.textContent).toContain("Webull paper trading is off: switch it on in Setup.");
    expect(box.querySelector("form.wb-form")).toBeNull();
    expect(calls.filter((c) => c.method === "POST")).toEqual([]);
  });

  it("the Setup switch confirms before turning on and turns off in one tap", async () => {
    let on = false;
    const calls = server({
      "/api/webull/trading": (_path: string, body: any) => {
        if (body) on = Boolean(body.on);
        return { on, src: "table webull_trading" };
      },
    });
    const sw = webullTradingSwitch();
    document.body.append(sw);
    await settle();
    expect(sw.querySelector('[role="switch"]')?.textContent).toBe("OFF");
    (sw.querySelector('[role="switch"]') as HTMLButtonElement).click();
    expect(sw.textContent).toContain("Turn Webull paper trading on?");
    expect(calls.filter((c) => c.method === "POST")).toHaveLength(0);
    btn(sw, "Yes, turn on").click();
    await settle();
    expect(calls.filter((c) => c.method === "POST").map((c) => c.body)).toEqual([{ on: true, confirm: true }]);
    expect(sw.textContent).toContain("ON");
    (sw.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await settle();
    expect(calls.filter((c) => c.method === "POST").pop()?.body).toEqual({ on: false });
  });

  it("Books shows WEBULL PAPER only while the switch is on", async () => {
    server({ "/api/webull/ticket": { on: false, orders: [] } });
    let el = webullBooksPanel();
    document.body.append(el);
    await settle();
    expect(el.hidden).toBe(true);
    document.body.replaceChildren();
    server({ "/api/webull/ticket": VIEW_ONE_CASH });
    el = webullBooksPanel();
    document.body.append(el);
    await settle();
    expect(el.hidden).toBe(false);
    expect(el.querySelector("h2")?.textContent).toBe("WEBULL PAPER");
    expect(el.querySelectorAll(".wb-row").length).toBe(2);
  });
});

describe("WEBULL in the one ticket", () => {
  it("switched on, WEBULL is a button; its band says WEBULL · PAPER and LIVE leads to Setup while off", async () => {
    server({
      "/api/alpaca/trading": { on: false, src: "x" },
      "/api/webull/trading": { on: true, src: "x" },
      "/api/webull/ticket": VIEW_ONE_CASH,
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=webull&symbol=SPY");
    const root = document.createElement("div");
    document.body.append(root);
    await oneTicket(root);
    await settle();
    expect([...root.querySelectorAll(".ot-pick button")].map((b) => b.textContent)).toContain("WEBULL");
    expect(root.querySelector(".ot-words")?.textContent).toBe("WEBULL · PAPER");
    expect([...root.querySelectorAll(".ot-flip button, .ot-flip a")].map((b) => b.textContent)).toEqual(["PAPER", "LIVE"]);
    expect(root.querySelector(".ot-flip a")?.getAttribute("href")).toBe("/setup?tab=brokers");
    expect((root.querySelector(".ot") as HTMLElement).classList.contains("ot-live")).toBe(false);
    expect(root.querySelector("form.wb-form")).not.toBeNull();
    expect(root.querySelector(".ot-est")?.textContent).toContain("Buying power$2,000.00");
    expect(root.querySelector(".ot-est")?.textContent).not.toContain("Buy cap");
  });
});

const LIVE_VIEW = {
  ...VIEW_ONE_CASH,
  live: true,
  cap: 500,
  accounts: [{ account_id: "wl-cash-1", account_type: "CASH", label: "CASH · ****9999" }],
  account: { account_id: "wl-cash-1", account_type: "CASH", label: "CASH · ****9999", buying_power: 20000, cash: 1000, src: "Webull's live account" },
  orders: [{ id: 3, words: "BUY 1 SPY, LIMIT 50, DAY, Webull LIVE", state: "SUBMITTED", status: "sent", working: true, filled_qty: "0", src: "table webull_live_orders, row 3" }],
};

const liveAnswers = (extra: Record<string, Answer> = {}) => ({
  "/api/webull/live/ticket": LIVE_VIEW,
  "/api/webull/live/trading": { on: true, keys: true, cap: 500, cap_default: 500, access: { state: "normal", words: "Access until Dec 21, 2026.", usable: true }, src: "x" },
  "/api/webull/live/preview": { ok: true, live: true, ref: "L1", words: "BUY 1 SPY, LIMIT 50, DAY, Webull LIVE", facts: [], src: "s", account_id: "wl-cash-1" },
  "/api/webull/live/arm": { armed: true, until: "t", arm_for_s: 60, words: "REAL MONEY: press Confirm within one minute." },
  "/api/webull/live/send": { ok: true, status: "sent", words: "Sent to Webull LIVE: SUBMITTED." },
  ...extra,
});

async function livePage() {
  const box = document.createElement("div");
  document.body.append(box);
  await webullTicketPage(box, { mode: "live" });
  await settle();
  return box;
}

async function livePreviewed(extra: Record<string, Answer> = {}) {
  const calls = server(liveAnswers(extra));
  const box = await livePage();
  type(box, "symbol", "spy");
  type(box, "qty", "1");
  type(box, "limit_price", "50");
  form(box).requestSubmit();
  await settle();
  return { calls, box };
}

describe("the Webull LIVE ticket (real money)", () => {
  it("is its own form on the live routes, with a Send that says LIVE and the limit with a change link", async () => {
    server(liveAnswers());
    const box = await livePage();
    expect(form(box).dataset.mode).toBe("live");
    expect(form(box).classList.contains("wb-live")).toBe(true);
    expect(btn(box, "Send · LIVE")).toBeTruthy();
    expect(box.querySelector(".wb-limit")?.textContent).toBe("BUY limit $500 change");
    expect(box.querySelector(".wb-limit a")?.getAttribute("href")).toBe("/setup?tab=brokers");
  });

  it("Send · LIVE asks for arm, reads the switch fresh, and posts the ref once; double-click posts once", async () => {
    const { calls, box } = await livePreviewed();
    expect(calls.find((c) => c.path === "/api/webull/live/preview")?.body).toEqual({ symbol: "SPY", side: "buy", order_type: "limit", qty: "1", limit_price: "50", account_id: "wl-cash-1" });
    expect(calls.some((c) => c.path.startsWith("/api/webull/preview"))).toBe(false);
    const before = calls.filter((c) => c.path === "/api/webull/live/trading").length;
    btn(box, "Send · LIVE").click();
    btn(box, "Send · LIVE").click();
    await settle();
    expect(box.querySelector(".wb-confirm")).toBeNull();
    expect(calls.filter((c) => c.path === "/api/webull/live/arm").map((c) => c.body)).toEqual([{ ref: "L1" }]);
    expect(calls.filter((c) => c.path === "/api/webull/live/trading").length).toBe(before + 1);
    expect(calls.filter((c) => c.path === "/api/webull/live/send").map((c) => c.body)).toEqual([{ ref: "L1" }]);
  });

  it("a form change while arm is in flight ends the Preview, and a switch read as off sends nothing", async () => {
    let resolveArm!: (v: any) => void;
    const armP = new Promise<any>((r) => (resolveArm = r));
    let { calls, box } = await livePreviewed({ "/api/webull/live/arm": () => armP });
    btn(box, "Send · LIVE").click();
    await settle();
    type(box, "qty", "2");
    expect(btn(box, "Send · LIVE").disabled).toBe(true);
    resolveArm({ ok: true, armed_until: "t", arm_for_s: 60 });
    await settle();
    expect(calls.some((c) => c.path === "/api/webull/live/send")).toBe(false);
    document.body.replaceChildren();
    ({ calls, box } = await livePreviewed());
    server(liveAnswers({ "/api/webull/live/trading": { on: false, keys: true, cap: 500 } }));
    btn(box, "Send · LIVE").click();
    await settle();
    expect(calls.some((c) => c.path === "/api/webull/live/send")).toBe(false);
    expect(box.textContent).toContain("Trading was read as off: what was previewed is ended. Nothing was sent.");
  });

  it("a live Preview that does not say it is live never lights Send", async () => {
    const { box } = await livePreviewed({ "/api/webull/live/preview": { ok: true, live: false, ref: "L9", words: "w", facts: [], src: "s" } });
    expect(btn(box, "Send · LIVE").disabled).toBe(true);
    expect(box.textContent).toContain("The Preview did not say it is live");
  });

  it("off, a live order whose answer was not clear is listed with Cancel on the live route", async () => {
    const unclear = { id: 4, words: "BUY 1 SPY, LIMIT 50, DAY, Webull LIVE", state: "unclear", status: "unclear", working: false, filled_qty: "0", src: "table webull_live_orders, row 4" };
    const calls = server(liveAnswers({ "/api/webull/live/ticket": { ...LIVE_VIEW, on: false, orders: [unclear] }, "/api/webull/live/cancel": { ok: false, words: "cancel refused. Its state at Webull is not known yet." } }));
    const box = await livePage();
    expect(box.textContent).toContain("Webull LIVE trading is off");
    btn(box, "Cancel").click();
    await settle();
    btn(box, "Yes, cancel").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/live/cancel").map((c) => c.body)).toEqual([{ id: 4 }]);
    expect(box.textContent).toContain("not known yet");
  });

  it("off, it says so and shows no form; its own working orders still cancel on the live route", async () => {
    const calls = server(liveAnswers({ "/api/webull/live/ticket": { ...LIVE_VIEW, on: false }, "/api/webull/live/cancel": { ok: true, words: "Cancel asked." } }));
    const box = await livePage();
    expect(box.textContent).toContain("Webull LIVE trading is off");
    expect(box.querySelector("form.wb-form")).toBeNull();
    btn(box, "Cancel").click();
    await settle();
    btn(box, "Yes, cancel").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/live/cancel").map((c) => c.body)).toEqual([{ id: 3 }]);
    expect(calls.some((c) => c.path === "/api/webull/cancel")).toBe(false);
  });
});

describe("WEBULL LIVE in the one ticket", () => {
  it("LIVE rebuilds the form on the live routes, the band turns red WEBULL · LIVE · REAL MONEY; mode unknown keeps Send off", async () => {
    const calls = server({
      "/api/alpaca/trading": { on: false, src: "x" },
      "/api/webull/trading": { on: true, src: "x" },
      "/api/webull/ticket": VIEW_ONE_CASH,
      ...liveAnswers(),
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=webull&symbol=SPY");
    const root = document.createElement("div");
    document.body.append(root);
    await oneTicket(root);
    await settle();
    expect(root.querySelector(".ot-words")?.textContent).toBe("WEBULL · PAPER");
    const paperForm = root.querySelector("form.wb-form");
    const live = [...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement;
    live.click();
    await settle();
    expect(root.querySelector(".ot-words")?.textContent).toBe("WEBULL · LIVE · REAL MONEY");
    expect((root.querySelector(".ot") as HTMLElement).classList.contains("ot-live")).toBe(true);
    const liveForm = root.querySelector("form.wb-form") as HTMLFormElement;
    expect(liveForm).not.toBe(paperForm);
    expect(liveForm.dataset.mode).toBe("live");
    expect(root.querySelector(".ot-est")?.textContent).toContain("Buy cap$500.00");
    expect(calls.some((c) => c.path.startsWith("/api/webull/live/ticket"))).toBe(true);
  });

  it("a live switch that cannot be read says mode unknown", async () => {
    server({
      "/api/alpaca/trading": { on: false, src: "x" },
      "/api/webull/trading": { on: true, src: "x" },
      "/api/webull/ticket": VIEW_ONE_CASH,
      "/api/webull/live/ticket": LIVE_VIEW,
      "/api/webull/live/trading": (_p: string) => ({ keys: true, working: 1 }),
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=webull&symbol=SPY");
    const root = document.createElement("div");
    document.body.append(root);
    await oneTicket(root);
    await settle();
    ([...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    expect(root.querySelector(".ot-words")?.textContent).toBe("WEBULL · mode unknown");
    expect((root.querySelector(".ot") as HTMLElement).classList.contains("ot-unknown")).toBe(true);
  });
});

describe("a ticket read that outlives its PAPER | LIVE flip", () => {
  it("paints nothing and tells nothing once a newer ticket took its place, even in a box still on the page", async () => {
    let release: (v: any) => void = () => {};
    server({ "/api/webull/live/ticket": () => new Promise((r) => (release = r)) });
    const box = document.createElement("div");
    document.body.append(box);
    let current = true;
    const told: any[] = [];
    void webullTicketPage(box, { mode: "live", current: () => current, onView: (v) => told.push(v) });
    await settle();
    const before = box.innerHTML;
    current = false;
    release({ ...LIVE_VIEW, on: false });
    await settle();
    expect(told).toEqual([]);
    expect(box.innerHTML).toBe(before);
    expect(box.textContent).not.toContain("trading is off");
  });

  it("LIVE then back to PAPER: the live read still on its way changes neither the flip nor the paper form", async () => {
    let release: (v: any) => void = () => {};
    server({
      "/api/alpaca/trading": { on: false, src: "x" },
      "/api/webull/trading": { on: true, src: "x" },
      "/api/webull/ticket": VIEW_ONE_CASH,
      ...liveAnswers({ "/api/webull/live/ticket": () => new Promise((r) => (release = r)) }),
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=webull&symbol=SPY");
    const root = document.createElement("div");
    document.body.append(root);
    await oneTicket(root);
    await settle();
    const flipTo = (w: string) => ([...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === w) as HTMLButtonElement).click();
    flipTo("LIVE");
    await settle();
    flipTo("PAPER");
    await settle();
    const paperForm = root.querySelector("form.wb-form") as HTMLFormElement;
    expect(paperForm.dataset.mode).not.toBe("live");
    release({ ...LIVE_VIEW, on: false, orders: [] });
    await settle();
    expect(root.querySelector("form.wb-form")).toBe(paperForm);
    expect(root.querySelector(".ot-words")?.textContent).toBe("WEBULL · PAPER");
    expect([...root.querySelectorAll(".ot-flip button")].map((b) => b.textContent)).toEqual(["PAPER", "LIVE"]);
    expect(root.textContent).not.toContain("LIVE trading is off");
  });
});

describe("Setup's Webull live", () => {
  it("Request access asks once, says to approve in the app, and looks again until Webull says it is approved", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let checks = 0;
    const calls = server({
      "/api/webull/live/trading": () => ({
        on: false,
        keys: true,
        cap: 500,
        cap_default: 500,
        access: checks < 2 ? { state: "none", words: "No Webull access yet: press Request access.", usable: false } : { state: "normal", words: "Access until Dec 21, 2026.", usable: true },
        src: "x",
      }),
      "/api/webull/live/access/check": () => ({ access: ++checks < 2 ? { state: "pending", words: "Approve it in your Webull app (Webull asks you to confirm)." } : { state: "normal", words: "Access until Dec 21, 2026.", usable: true } }),
      "/api/webull/live/access": { asked: true, access: { state: "pending", words: "Approve it in your Webull app (Webull asks you to confirm)." } },
    });
    const el = webullLivePanel();
    document.body.append(el);
    await vi.advanceTimersByTimeAsync(0);
    expect(el.textContent).toContain("No Webull access yet");
    btn(el, "Request access").click();
    await vi.advanceTimersByTimeAsync(0);
    expect(el.textContent).toContain("Approve it in your Webull app (Webull asks you to confirm).");
    await vi.advanceTimersByTimeAsync(5000);
    await vi.advanceTimersByTimeAsync(5000);
    expect(el.textContent).toContain("Access until Dec 21, 2026.");
    expect(calls.filter((c) => c.path === "/api/webull/live/access" && c.method === "POST")).toHaveLength(1);
    expect(checks).toBe(2);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(checks).toBe(2);
    vi.useRealTimers();
  });

  it("Request access with usable access kept asks first: No sends nothing, Yes sends its confirm", async () => {
    const calls = server({
      "/api/webull/live/trading": { on: false, keys: true, cap: 500, cap_default: 500, access: { state: "normal", words: "Access until Dec 8, 2026.", warn: "Webull access ends in 1 day.", usable: true }, src: "x" },
      "/api/webull/live/access": { asked: true, access: { state: "pending", words: "Approve it in your Webull app (Webull asks you to confirm)." } },
    });
    const asked: string[] = [];
    let yes = false;
    vi.stubGlobal("confirm", (m: string) => (asked.push(m), yes));
    const el = webullLivePanel();
    document.body.append(el);
    await settle();
    btn(el, "Request access").click();
    await settle();
    expect(asked).toHaveLength(1);
    expect(asked[0]).toContain("live data and live orders stop until you approve the new one");
    expect(calls.filter((c) => c.method === "POST" && c.path === "/api/webull/live/access")).toHaveLength(0);
    yes = true;
    btn(el, "Request access").click();
    await settle();
    expect(calls.filter((c) => c.method === "POST" && c.path === "/api/webull/live/access").map((c) => c.body)).toEqual([{ confirm: true }]);
    expect(el.textContent).toContain("Approve it in your Webull app");
  });

  it("access that ends in some days is said once in the notices; on its last day it stays beside the date", async () => {
    const access = { state: "normal", words: "Access until Dec 8, 2026.", warn: "Webull access ends soon.", usable: true };
    const shown = async (last_day: boolean) => {
      said.length = 0;
      server({ "/api/webull/live/trading": { on: false, keys: true, cap: 500, cap_default: 500, access: { ...access, last_day }, src: "x" } });
      const el = webullLivePanel();
      document.body.append(el);
      await settle();
      return [el.querySelector(".wb-access .warn")?.textContent, said];
    };
    expect(await shown(false)).toEqual([undefined, [["webull.access-ends", "Webull access ends soon."]]]);
    expect(await shown(true)).toEqual(["Webull access ends soon.", []]);
  });

  it("Request access with no approved access kept asks no confirm", async () => {
    const calls = server({
      "/api/webull/live/trading": { on: false, keys: true, cap: 500, cap_default: 500, access: { state: "none", words: "No Webull access yet: press Request access.", usable: false }, src: "x" },
      "/api/webull/live/access": { asked: true, access: { state: "pending", words: "Approve it in your Webull app (Webull asks you to confirm)." } },
    });
    const asked: string[] = [];
    vi.stubGlobal("confirm", (m: string) => (asked.push(m), false));
    const el = webullLivePanel();
    document.body.append(el);
    await settle();
    btn(el, "Request access").click();
    await settle();
    expect(asked).toHaveLength(0);
    expect(calls.filter((c) => c.method === "POST" && c.path === "/api/webull/live/access").map((c) => c.body)).toEqual([{}]);
  });

  it("a card read before access was approved is read again after the refusal, so the next tap asks its confirm", async () => {
    let reads = 0;
    const calls = server({
      "/api/webull/live/trading": () => ({ on: false, keys: true, cap: 500, cap_default: 500, access: ++reads < 2 ? { state: "none", words: "No Webull access yet: press Request access.", usable: false } : { state: "normal", words: "Access until Dec 21, 2026.", usable: true }, src: "x" }),
      "/api/webull/live/access": (_p: string, b: any) => (b?.confirm ? { asked: true, access: { state: "pending", words: "Approve it in your Webull app (Webull asks you to confirm)." } } : { error: "Webull access is approved now. A new request replaces it." }),
    });
    const asked: string[] = [];
    vi.stubGlobal("confirm", (m: string) => (asked.push(m), true));
    const el = webullLivePanel();
    document.body.append(el);
    await settle();
    btn(el, "Request access").click();
    await settle();
    expect(el.textContent).toContain("Webull access is approved now.");
    expect(reads).toBe(2);
    btn(el, "Request access").click();
    await settle();
    expect(asked).toHaveLength(1);
    expect(calls.filter((c) => c.method === "POST" && c.path === "/api/webull/live/access").map((c) => c.body)).toEqual([{}, { confirm: true }]);
  });

  it("Turn on posts the password with its confirm; raising the limit names the old amount", async () => {
    const calls = server({
      "/api/webull/live/trading": (_p: string, b: any) => (b ? { saved: true, on: true } : { on: false, keys: true, cap: 500, cap_default: 500, access: { state: "normal", words: "Access until Dec 21, 2026.", usable: true }, src: "x" }),
      "/api/webull/live/cap": { saved: true, cap: 900 },
      "/api/keys": { keys: [] },
    });
    vi.stubGlobal("confirm", () => true);
    const el = webullLivePanel();
    document.body.append(el);
    await settle();
    (el.querySelector('input[aria-label="Screen password for Webull live"]') as HTMLInputElement).value = "pw";
    btn(el, "Turn on").click();
    await settle();
    expect(calls.filter((c) => c.method === "POST" && c.path === "/api/webull/live/trading").map((c) => c.body)).toEqual([{ on: true, confirm: true, password: "pw" }]);
    const cap = el.querySelector('input[aria-label="Webull live limit in dollars"]') as HTMLInputElement;
    cap.value = "900";
    (el.querySelector('input[aria-label="Screen password to raise the Webull limit"]') as HTMLInputElement).value = "pw";
    btn(el, "Set limit").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/live/cap").map((c) => c.body)).toEqual([{ dollars: 900, from: 500, confirm: true, password: "pw" }]);
  });
});

function heldAt(calls: { method: string; path: string; body: any }[], test: (path: string) => boolean) {
  const waiting: ((r: Response) => void)[] = [];
  let holding = false;
  vi.stubGlobal(
    "fetch",
    ((inner) => async (p: string, init: RequestInit = {}) => {
      if (holding && test(p)) {
        calls.push({ method: init.method ?? "GET", path: p, body: init.body ? JSON.parse(String(init.body)) : null });
        return new Promise<Response>((r) => waiting.push(r));
      }
      return inner(p, init);
    })(globalThis.fetch as any),
  );
  return {
    hold: (on: boolean) => (holding = on),
    answer: (a: any) => waiting.shift()!(a instanceof Response ? a : new Response(JSON.stringify(a), { status: 200 })),
  };
}

const LIVE_VIEW_TWO = {
  ...LIVE_VIEW,
  picker: true,
  accounts: [
    { account_id: "wl-cash-1", account_type: "CASH", label: "CASH · ****9999" },
    { account_id: "wl-cash-2", account_type: "CASH", label: "CASH · ****8888" },
  ],
};

describe("the Webull ticket, when an answer, a read or the account changes", () => {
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
      const calls = server({ "/api/webull/ticket": VIEW_ONE_CASH, "/api/webull/preview": { ok: true, ref: "r1", words: "BUY 2 SPY", facts: [], src: "s", account_id: "wb-cash-1" } });
      const send = heldAt(calls, (p) => p === "/api/webull/send");
      send.hold(true);
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "2");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      btn(box, "Send").click();
      await settle();
      send.answer(make());
      await settle();
      expect(box.textContent).toContain("The answer to Send was lost: the order may be out.");
      expect(box.textContent).not.toContain("Not sent");
      btn(box, "Send").click();
      await settle();
      expect(calls.filter((c) => c.path === "/api/webull/send").length).toBe(1);
    });

  const viewOf = (path: string) =>
    path.includes("account_id=wb-cash-2") ? { ...VIEW_MULTI_CASH, account: { ...VIEW_MULTI_CASH.account, account_id: "wb-cash-2", label: "CASH · ****3333" } } : VIEW_MULTI_CASH;

  it("a read for the old account that comes after the pick is dropped; the Preview and its words are the new account's", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const calls = server({ "/api/webull/ticket": viewOf, "/api/webull/preview": (_: string, b: any) => ({ ok: true, ref: "rB", words: "BUY 1 SPY", facts: [], src: "s", account_id: b.account_id }) });
      const slow = heldAt(calls, (p) => p.startsWith("/api/webull/ticket") && p.includes("account_id=wb-cash-1"));
      const box = await page();
      slow.hold(true);
      vi.advanceTimersByTime(10_000);
      await settle();
      slow.hold(false);
      const sel = box.querySelector('select[name="account_id"]') as HTMLSelectElement;
      sel.value = "wb-cash-2";
      sel.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
      slow.answer(VIEW_MULTI_CASH);
      await settle();
      expect(sel.value).toBe("wb-cash-2");
      type(box, "symbol", "SPY");
      type(box, "qty", "1");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      expect(calls.find((c) => c.path === "/api/webull/preview")?.body.account_id).toBe("wb-cash-2");
      expect(box.textContent).toContain("BUY 1 SPY, LIMIT 100, DAY, Webull paper · account CASH · ****3333");
      btn(box, "Send").click();
      await settle();
      expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body)).toEqual([{ ref: "rB" }]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("LIVE: a switch of account during Send's read of the switch sends nothing", async () => {
    const view = (p: string) => ({
      ...LIVE_VIEW_TWO,
      account: { account_id: p.includes("account_id=wl-cash-2") ? "wl-cash-2" : "wl-cash-1", buying_power: 20000 },
    });
    const calls = server(liveAnswers({ "/api/webull/live/ticket": view, "/api/webull/live/preview": { ok: true, live: true, ref: "L1", words: "BUY 1 SPY, Webull LIVE", facts: [], src: "s", account_id: "wl-cash-1" } }));
    const sw = heldAt(calls, (p) => p === "/api/webull/live/trading");
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "qty", "1");
    type(box, "limit_price", "50");
    form(box).requestSubmit();
    await settle();
    sw.hold(true);
    btn(box, "Send · LIVE").click();
    await settle();
    const sel = box.querySelector('select[name="account_id"]') as HTMLSelectElement;
    sel.value = "wl-cash-2";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    sw.answer({ on: true, keys: true, cap: 500 });
    await settle();
    expect(calls.some((c) => c.path === "/api/webull/live/send")).toBe(false);
  });

  const PENDING = [
    { id: 9, words: "BUY 3 SPY, LIMIT 90, DAY, Webull paper", status: "unclear", working: false, account_id: "wb-cash-1", src: "row 9" },
    { id: 10, words: "BUY 4 SPY, LIMIT 91, DAY, Webull paper", status: "sending", working: false, account_id: "wb-cash-1", src: "row 10" },
  ];
  const cancels = (box: HTMLElement) => [...box.querySelectorAll("button")].filter((b) => b.textContent === "Cancel");

  it("a failed read keeps the last list, stale and without Cancel; the list comes back on recovery", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let fail = false;
      server({ "/api/webull/ticket": () => (fail ? { error: "Webull did not answer" } : { ...VIEW_ONE_CASH, orders: [...VIEW_ONE_CASH.orders, ...PENDING] }) });
      const box = await page();
      expect(cancels(box).length).toBeGreaterThan(0);
      fail = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(box.textContent).toContain("not read now (Webull did not answer)");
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
      server({ "/api/webull/ticket": () => ({ ...VIEW_ONE_CASH, on, orders: on ? VIEW_ONE_CASH.orders : PENDING }) });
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
    ["no ref", { ok: true, words: "BUY 2 SPY", facts: [], src: "s", account_id: "wb-cash-1" }],
    ["blank words", { ok: true, ref: "r1", words: " ", facts: [], src: "s", account_id: "wb-cash-1" }],
  ] as const)
    it(`a Preview answer with ${what} gives no Send, and a ref it made is ended`, async () => {
      const calls = server({ "/api/webull/ticket": VIEW_ONE_CASH, "/api/webull/preview": answer, "/api/webull/end": { ok: true } });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "2");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      expect(box.textContent).toContain(PREVIEW_NOT_READ);
      expect(btn(box, "Send").disabled).toBe(true);
      const ends = calls.filter((c) => c.path === "/api/webull/end").map((c) => c.body);
      expect(ends).toEqual("ref" in answer ? [{ ref: "r1" }] : []);
      btn(box, "Send").click();
      await settle();
      expect(calls.some((c) => c.path === "/api/webull/send")).toBe(false);
    });

  it("a change of account empties the size and waits for that account's read before a Preview", async () => {
    let let_go!: (v: any) => void;
    const slow = new Promise((r) => (let_go = r));
    const calls = server({
      "/api/webull/ticket": (p: string) => (p.includes("account_id=wb-cash-2") ? slow : VIEW_MULTI_CASH),
      "/api/webull/preview": (_: string, b: any) => ({ ok: true, ref: "rB", words: "BUY 1 SPY", facts: [], src: "s", account_id: b.account_id }),
    });
    const box = await page();
    type(box, "symbol", "SPY");
    type(box, "qty", "7");
    type(box, "limit_price", "100");
    const sel = box.querySelector('select[name="account_id"]') as HTMLSelectElement;
    sel.value = "wb-cash-2";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("");
    type(box, "qty", "1");
    form(box).requestSubmit();
    await settle();
    expect(calls.some((c) => c.path === "/api/webull/preview")).toBe(false);
    expect(box.textContent).toContain("Reading the account");
    let_go({ ...VIEW_MULTI_CASH, account: { ...VIEW_MULTI_CASH.account, account_id: "wb-cash-2", label: "CASH · ****3333" } });
    await settle();
    // Typed while no account was read: not this account's, so emptied and said.
    expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("");
    expect(box.textContent).toContain("set before the account was read");
    type(box, "qty", "1");
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/preview").map((c) => [c.body.account_id, c.body.qty])).toEqual([["wb-cash-2", "1"]]);
  });

  it("a market quote that moves: the sized shares shown are the shares previewed", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let ask = 500.1;
      const calls = server({
        "/api/webull/ticket": VIEW_ONE_CASH,
        "/api/schwab/quote": () => ({ last: ask, bid: 499.9, ask, src: "Schwab's quotes" }),
        "/api/webull/preview": (_: string, b: any) => ({ ok: true, ref: "r1", words: `BUY ${b.qty} SPY`, facts: [], src: "s", account_id: "wb-cash-1" }),
      });
      const box = await page();
      type(box, "symbol", "SPY");
      (form(box).elements.namedItem("symbol") as HTMLInputElement).dispatchEvent(new Event("change"));
      (form(box).elements.namedItem("order_type") as HTMLSelectElement).value = "market";
      form(box).dispatchEvent(new Event("change", { bubbles: true }));
      type(box, "risk_dollars", "100");
      type(box, "stop_price", "499.10");
      // One quote read at a time: the first is answered before the price moves.
      await settle();
      ask = 500.6;
      vi.advanceTimersByTime(10_000);
      await settle();
      const shown = Number(/Sized: (\d+) sh/.exec(box.querySelector(".tg-status")?.textContent ?? "")?.[1]);
      expect(shown).toBe(66);
      form(box).requestSubmit();
      await settle();
      expect(calls.find((c) => c.path === "/api/webull/preview")?.body.qty).toBe(String(shown));
    } finally {
      vi.useRealTimers();
    }
  });

  it("a 200 that is not a view keeps the last list, stale and without Cancel, here and on the Desk", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let broken = false;
      server({ "/api/webull/ticket": () => (broken ? { ok: true } : { ...VIEW_ONE_CASH, orders: [...VIEW_ONE_CASH.orders, ...PENDING] }) });
      const box = await page();
      const el = webullBooksPanel();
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

  it("Desk's Webull LIVE panel keeps its open orders, stale and without Cancel, when a read fails", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let fail = false;
      const open = [
        { id: 21, words: "BUY 1 SPY, LIMIT 50, DAY, Webull LIVE", status: "sent", state: "SUBMITTED", working: true, account_id: "wl-cash-1", src: "row 21" },
        { id: 22, words: "BUY 2 SPY, LIMIT 51, DAY, Webull LIVE", status: "unclear", working: false, account_id: "wl-cash-1", src: "row 22" },
      ];
      server({ "/api/webull/live/ticket": () => (fail ? { error: "Webull did not answer" } : { on: true, accounts: [{ account_id: "wl-cash-1", account_type: "CASH" }], account: { account_id: "wl-cash-1" }, orders: open }) });
      const el = webullBooksPanel("live");
      document.body.append(el);
      await settle();
      expect(el.hidden).toBe(false);
      expect(cancels(el).length).toBeGreaterThan(0);
      fail = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(el.hidden).toBe(false);
      expect(el.textContent).toContain("not read now (Webull did not answer)");
      expect(el.textContent).toContain("BUY 1 SPY, LIMIT 50");
      expect(el.textContent).toContain("BUY 2 SPY, LIMIT 51");
      expect(cancels(el).length).toBe(0);
      fail = false;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(el.textContent).not.toContain("not read now");
      expect(cancels(el).length).toBeGreaterThan(0);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the Webull form's requests are its own", () => {
  const PENDING = [
    { id: 9, words: "BUY 3 SPY, LIMIT 90, DAY, Webull paper", status: "unclear", working: false, account_id: "wb-cash-1", src: "row 9" },
    { id: 10, words: "BUY 4 SPY, LIMIT 91, DAY, Webull paper", status: "sending", working: false, account_id: "wb-cash-1", src: "row 10" },
  ];
  const later = () => {
    let answer!: (v: any) => void;
    const p = new Promise<any>((r) => (answer = r));
    return { p, answer };
  };

  it("LIVE: the account read as none and then as the same one during Send's switch read: that click sends nothing and the Preview stays for a new Send", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let acct: any = LIVE_VIEW.account;
      let slow = false;
      let answer!: (v: any) => void;
      const sw = new Promise<any>((r) => (answer = r));
      const { calls, box } = await livePreviewed({
        "/api/webull/live/ticket": () => ({ ...LIVE_VIEW, account: acct }),
        "/api/webull/live/trading": () => (slow ? sw : { on: true, keys: true, cap: 500 }),
        "/api/webull/live/end": { ok: true },
      });
      slow = true;
      btn(box, "Send · LIVE").click();
      await settle();
      acct = null;
      vi.advanceTimersByTime(10_000);
      await settle();
      acct = LIVE_VIEW.account;
      vi.advanceTimersByTime(10_000);
      await settle();
      answer({ on: true, keys: true, cap: 500 });
      await settle();
      expect(calls.some((c) => c.path === "/api/webull/live/send")).toBe(false);
      expect(calls.some((c) => c.path === "/api/webull/live/end")).toBe(false);
      expect(btn(box, "Send · LIVE").disabled).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  for (const what of ["another account is picked", "the ticket is read as off", "the page is left"] as const)
    it(`a Send on its way when ${what}: its answer shows above the page with the order's words and account`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        const sent = later();
        let off = false;
        const calls = server({
          "/api/webull/ticket": (path: string) => (off ? { ...VIEW_MULTI_CASH, on: false } : { ...VIEW_MULTI_CASH, account: path.includes("wb-cash-2") ? { ...VIEW_MULTI_CASH.account, account_id: "wb-cash-2" } : VIEW_MULTI_CASH.account }),
          "/api/webull/preview": { ok: true, ref: "r1", words: "BUY 2 SPY", facts: [], src: "s", account_id: "wb-cash-1" },
          "/api/webull/send": () => sent.p,
          "/api/webull/end": { ok: true },
        });
        const box = await page();
        type(box, "symbol", "SPY");
        type(box, "qty", "2");
        type(box, "limit_price", "100");
        form(box).requestSubmit();
        await settle();
        btn(box, "Send").click();
        await settle();
        if (what === "another account is picked") {
          const sel = box.querySelector('select[name="account_id"]') as HTMLSelectElement;
          sel.value = "wb-cash-2";
          sel.dispatchEvent(new Event("change", { bubbles: true }));
        } else if (what === "the ticket is read as off") {
          off = true;
          vi.advanceTimersByTime(10_000);
        } else {
          window.dispatchEvent(new Event(LEAVE));
          box.remove();
        }
        await settle();
        sent.answer({ ok: true, status: "sent", words: "Sent: accepted." });
        await settle();
        const n = orderNotices()!.textContent ?? "";
        expect(n).toContain("BUY 2 SPY, LIMIT 100, DAY, Webull paper");
        expect(n).toContain("account CASH · ****1111");
        expect(n).toContain("Sent: accepted.");
        expect(calls.filter((c) => c.path === "/api/webull/send").length).toBe(1);
      } finally {
        vi.useRealTimers();
      }
    });

  it("a read of a newly picked account that fails keeps the mode's pending rows, stale", async () => {
    server({ "/api/webull/ticket": (path: string) => (path.includes("wb-cash-2") ? { error: "Webull did not answer" } : { ...VIEW_MULTI_CASH, orders: [...VIEW_MULTI_CASH.orders, ...PENDING] }) });
    const box = await page();
    expect(box.textContent).toContain("BUY 3 SPY, LIMIT 90");
    const sel = box.querySelector('select[name="account_id"]') as HTMLSelectElement;
    sel.value = "wb-cash-2";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(box.textContent).toContain("BUY 3 SPY, LIMIT 90");
    expect(box.textContent).toContain("not read now");
  });

  it("the Desk: one read at a time; a slow read is answered before the next is asked", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const slow = later();
      let n = 0;
      const calls = server({ "/api/webull/ticket": () => (++n === 1 ? slow.p : { ...VIEW_ONE_CASH, orders: PENDING }) });
      const el = webullBooksPanel();
      document.body.append(el);
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(calls.filter((c) => c.path.startsWith("/api/webull/ticket")).length).toBe(1);
      slow.answer({ ...VIEW_ONE_CASH, orders: [] });
      await settle();
      expect(el.textContent).toContain("BUY 3 SPY, LIMIT 90");
    } finally {
      vi.useRealTimers();
    }
  });

  it("a second Preview after the quote moved while the first was held: the new count is shown and that tap asks nothing; the next asks the new count", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let ask = 10;
      const calls = server({
        "/api/webull/ticket": VIEW_ONE_CASH,
        "/api/schwab/quote": () => ({ bid: ask - 0.1, ask, last: ask, src: "q" }),
        "/api/webull/preview": (_: string, b: any) => ({ ok: true, ref: `r${b.qty}`, words: `BUY ${b.qty} SPY`, facts: [], src: "s", account_id: "wb-cash-1" }),
        "/api/webull/end": { ok: true },
      });
      const box = await page();
      type(box, "symbol", "SPY");
      (form(box).elements.namedItem("symbol") as HTMLInputElement).dispatchEvent(new Event("change"));
      (form(box).elements.namedItem("order_type") as HTMLSelectElement).value = "market";
      form(box).dispatchEvent(new Event("change", { bubbles: true }));
      type(box, "risk_dollars", "10");
      type(box, "stop_price", "9");
      await settle();
      form(box).requestSubmit();
      await settle();
      const previews = () => calls.filter((c) => c.path === "/api/webull/preview").map((c) => c.body.qty);
      expect(previews()).toEqual(["10"]);
      ask = 11;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("10");
      form(box).requestSubmit();
      await settle();
      expect(previews()).toEqual(["10"]);
      expect(box.textContent).toContain("The sized shares changed");
      expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("5");
      form(box).requestSubmit();
      await settle();
      expect(previews()).toEqual(["10", "5"]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the Webull form, round 8", () => {
  it("a sized count that can no longer be worked out goes, and is never previewed", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let quote: any = { bid: 9.9, ask: 10, last: 10, src: "q" };
      const calls = server({
        "/api/webull/ticket": VIEW_ONE_CASH,
        "/api/schwab/quote": () => quote ?? { error: "no quote" },
        "/api/webull/preview": (_: string, b: any) => ({ ok: true, ref: "r1", words: `BUY ${b.qty} SPY`, facts: [], src: "s", account_id: "wb-cash-1" }),
        "/api/webull/end": { ok: true },
      });
      const box = await page();
      type(box, "symbol", "SPY");
      (form(box).elements.namedItem("symbol") as HTMLInputElement).dispatchEvent(new Event("change"));
      (form(box).elements.namedItem("order_type") as HTMLSelectElement).value = "market";
      form(box).dispatchEvent(new Event("change", { bubbles: true }));
      type(box, "risk_dollars", "10");
      type(box, "stop_price", "9");
      await settle();
      expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("10");
      quote = null;
      vi.advanceTimersByTime(10_000);
      await settle();
      form(box).requestSubmit();
      await settle();
      expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("");
      expect(calls.filter((c) => c.path === "/api/webull/preview").length).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("Risk $ kept on Webull paper is not Webull LIVE's", async () => {
    server({ "/api/webull/ticket": VIEW_ONE_CASH, ...liveAnswers() });
    const box = await page();
    type(box, "risk_dollars", "10");
    document.body.replaceChildren();
    const live = document.createElement("div");
    document.body.append(live);
    await webullTicketPage(live, { mode: "live" });
    await settle();
    expect((form(live).elements.namedItem("risk_dollars") as HTMLInputElement).value).toBe("");
  });

  for (const how of ["the form alone is taken out", "the page is hidden into the back cache"] as const)
    it(`a Preview held, then ${how}: it is ended and Send sends nothing`, async () => {
      const calls = server({
        "/api/webull/ticket": VIEW_ONE_CASH,
        "/api/webull/preview": { ok: true, ref: "r1", words: "BUY 1 SPY", facts: [], src: "s", account_id: "wb-cash-1" },
        "/api/webull/end": { ok: true },
      });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "1");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      const send = btn(box, "Send");
      expect(send.disabled).toBe(false);
      if (how === "the form alone is taken out") form(box).remove();
      else window.dispatchEvent(new Event("pagehide"));
      send.click();
      await settle();
      expect(calls.some((c) => c.path === "/api/webull/send")).toBe(false);
      expect(calls.filter((c) => c.path === "/api/webull/end").map((c) => c.body)).toContainEqual({ ref: "r1" });
    });

  it("finished rows name their account", async () => {
    server({ "/api/webull/ticket": { ...VIEW_MULTI_CASH, orders: [{ id: 9, words: "BUY 1 SPY", status: "sent", state: "FILLED", working: false, account_id: "wb-cash-2", src: "s" }] } });
    const box = await page();
    expect(box.querySelector(".wb-row.dim")!.textContent).toContain("3333");
  });

  it("Webull LIVE, then Alpaca, then Webull again remembers LIVE", async () => {
    server({
      "/api/webull/trading": { on: true, src: "x" },
      "/api/webull/ticket": VIEW_ONE_CASH,
      ...liveAnswers(),
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": { on: true, mode: "paper", account: { key: "K", masked: "PA…1" }, positions: [], orders: [] },
      "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    });
    history.replaceState(null, "", "/ticket?broker=webull");
    const el = document.createElement("div");
    document.body.append(el);
    await oneTicket(el);
    await settle();
    const tap = (words: string) => [...el.querySelectorAll("button")].find((b) => b.textContent === words)!.click();
    ([...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    expect(el.querySelector("form.wb-form")?.getAttribute("data-mode")).toBe("live");
    tap("ALPACA");
    await settle();
    tap("WEBULL");
    await settle();
    expect(el.querySelector("form.wb-form")?.getAttribute("data-mode")).toBe("live");
  });
});

describe("the Webull form posts only while it is whole, signed in, on and freshly read", () => {
  const ON = liveAnswers()["/api/webull/live/trading"];
  const ends = (calls: any[]) => calls.filter((c) => c.path === "/api/webull/live/end").map((c) => c.body);
  const sends = (calls: any[]) => calls.filter((c) => c.path === "/api/webull/live/send");
  const cancels = (box: HTMLElement) => [...box.querySelectorAll("button")].filter((b) => b.textContent === "Cancel");

  async function confirming(extra: Record<string, Answer> = {}) {
    let answer!: (v: any) => void;
    const sw = new Promise<any>((r) => (answer = r));
    let slow = false;
    const { calls, box } = await livePreviewed({ "/api/webull/live/trading": () => (slow ? sw : ON), "/api/webull/live/end": { ok: true }, ...extra });
    slow = true;
    btn(box, "Send · LIVE").click();
    await settle();
    return { calls, box, answer };
  }

  it("signed out while Send reads the switch: nothing is sent, the Preview is ended", async () => {
    const { SIGNED_IN, SIGNED_OUT } = await import("../src/orderreq");
    try {
      const { calls, answer } = await confirming();
      window.dispatchEvent(new Event(SIGNED_OUT));
      answer(ON);
      await settle();
      expect(sends(calls).length).toBe(0);
      expect(ends(calls)).toContainEqual({ ref: "L1" });
    } finally {
      window.dispatchEvent(new Event(SIGNED_IN));
    }
  });

  it("the form taken out and put back in the same task while Send reads the switch: nothing is sent", async () => {
    const { calls, box, answer } = await confirming();
    const f = form(box);
    const parent = f.parentNode!;
    const next = f.nextSibling;
    f.remove();
    parent.insertBefore(f, next);
    answer(ON);
    await settle();
    expect(sends(calls).length).toBe(0);
    expect(ends(calls)).toContainEqual({ ref: "L1" });
  });

  it("a view read with positions not fresh while Send reads the switch: nothing is sent, the Preview stays held and Send waits for a whole read", async () => {
    const { WAIT_WHOLE } = await import("../src/orderreq");
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let fresh = true;
      const { calls, box, answer } = await confirming({ "/api/webull/live/ticket": () => ({ ...LIVE_VIEW, positions_fresh: fresh }) });
      fresh = false;
      vi.advanceTimersByTime(10_000);
      await settle();
      answer(ON);
      await settle();
      expect(sends(calls).length).toBe(0);
      expect(ends(calls)).toEqual([]);
      expect(box.textContent).toContain(WAIT_WHOLE);
      expect(btn(box, "Send · LIVE").disabled).toBe(true);
      fresh = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(btn(box, "Send · LIVE").disabled).toBe(false);
      expect(ends(calls)).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a Send interrupted by a read not whole, its switch answering after a whole read: nothing is sent or ended, and a new Send · LIVE sends the same ref", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let fresh = true;
      const { calls, box, answer } = await confirming({ "/api/webull/live/ticket": () => ({ ...LIVE_VIEW, positions_fresh: fresh }) });
      fresh = false;
      vi.advanceTimersByTime(10_000);
      await settle();
      fresh = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      answer(ON);
      await settle();
      expect(sends(calls).length).toBe(0);
      expect(ends(calls)).toEqual([]);
      expect(btn(box, "Send · LIVE").disabled).toBe(false);
      btn(box, "Send · LIVE").click();
      await settle();
      expect(sends(calls).map((c) => c.body)).toEqual([{ ref: "L1" }]);
      expect(ends(calls)).toEqual([]);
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
        let resolveArm!: (v: any) => void;
        const armP = new Promise<any>((r) => (resolveArm = r));
        let resolveSw!: (v: any) => void;
        const swP = new Promise<any>((r) => (resolveSw = r));
        let holdArm = false;
        let holdSw = false;
        const ARMED = liveAnswers()["/api/webull/live/arm"];
        const { calls, box } = await livePreviewed({
          "/api/webull/live/arm": () => (holdArm ? armP : ARMED),
          "/api/webull/live/trading": () => (holdSw ? swP : ON),
          "/api/webull/live/end": { ok: true },
        });
        const shown = box.querySelector(".wb-preview") as HTMLElement;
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
          else if (how === "hiddenDigit") wordsEl.innerHTML = wordsEl.textContent!.replace("50", "5<span hidden>0</span>");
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
            send.id = "place-wb";
            risk.htmlFor = send.id;
            trigger = () => risk.click();
          } else if (how === "addedLabelForSend") {
            const lbl = document.createElement("label");
            lbl.htmlFor = "place-wb2";
            lbl.textContent = "Preview paper order";
            send.id = "place-wb2";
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
        const swBefore = calls.filter((c) => c.path === "/api/webull/live/trading").length;
        if (when === "before click") {
          tamper();
          trigger();
        } else if (when === "during arm") {
          holdArm = true;
          send.click();
          await settle();
          tamper();
          resolveArm(ARMED);
        } else {
          holdSw = true;
          send.click();
          await settle();
          tamper();
          resolveSw(ON);
        }
        await settle();
        expect(sends(calls).length).toBe(0);
        expect(ends(calls)).toContainEqual({ ref: "L1" });
        expect(calls.filter((c) => c.path === "/api/webull/live/arm").length).toBe(when === "before click" ? 0 : 1);
        if (when !== "during trading") expect(calls.filter((c) => c.path === "/api/webull/live/trading").length).toBe(swBefore);
      });

  for (const kind of ["stale30s", "nullReadAt"] as const)
    it(`${kind} during in-flight arm followed by fresh recovery: sends nothing on the interrupted click, then explicit Send · LIVE sends once`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        let bad = false;
        let arms = 0;
        let resolveArm!: (v: any) => void;
        const armP = new Promise<any>((r) => (resolveArm = r));
        const ARMED = liveAnswers()["/api/webull/live/arm"];
        const { calls, box } = await livePreviewed({
          "/api/webull/live/arm": () => (++arms === 1 ? armP : ARMED),
          "/api/webull/live/end": { ok: true },
          "/api/webull/live/ticket": () => {
            if (!bad) return LIVE_VIEW;
            return {
              ...LIVE_VIEW,
              read_at: kind === "stale30s" ? new Date(Date.now() - 30_000).toISOString() : null,
            };
          },
        });
        btn(box, "Send · LIVE").click();
        await settle();
        bad = true;
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(btn(box, "Send · LIVE").disabled).toBe(true);
        bad = false;
        vi.advanceTimersByTime(10_000);
        await settle();
        resolveArm(ARMED);
        await settle();
        expect(sends(calls).length).toBe(0);
        expect(ends(calls)).toEqual([]);
        expect(btn(box, "Send · LIVE").disabled).toBe(false);
        btn(box, "Send · LIVE").click();
        await settle();
        expect(sends(calls).map((c) => c.body)).toEqual([{ ref: "L1" }]);
        expect(ends(calls)).toEqual([]);
      } finally {
        vi.useRealTimers();
      }
    });

  for (const during of ["arm", "trading"] as const)
    it(`stock: between-timer freshness expiry and replacement during ${during}: blocks continuation, keeps hold, and sends on next explicit tap`, async () => {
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
        let resolvePoll20!: (v: any) => void;
        const poll20P = new Promise<any>((r) => (resolvePoll20 = r));
        let arms = 0;
        let holdsArm = true;
        let holdsSw = false;
        let resolveArm!: (v: any) => void;
        const armP = new Promise<any>((r) => (resolveArm = r));
        let resolveSw!: (v: any) => void;
        const swP = new Promise<any>((r) => (resolveSw = r));
        const ARMED = liveAnswers()["/api/webull/live/arm"];
        let snapSeq = 0;
        const mkView = (readMs: number, snapMs: number) => ({
          ...LIVE_VIEW,
          whole: true,
          positions_fresh: true,
          orders: [],
          read_at: new Date(readMs).toISOString(),
          snap_us: snapMs * 1000 + ++snapSeq,
        });
        const calls = server(
          liveAnswers({
            "/api/webull/live/arm": () => (during === "arm" && holdsArm && ++arms === 1 ? armP : ARMED),
            "/api/webull/live/trading": () => (during === "trading" && holdsSw ? swP : ON),
            "/api/webull/live/end": { ok: true },
            "/api/webull/live/ticket": () => {
              poll++;
              if (poll === 1) return mkView(T0, T0 + 1);
              if (poll === 2) return mkView(T0 + 2_000, T0 + 10_000);
              if (poll === 3) return poll20P;
              return mkView(t, t + 1);
            },
          }),
        );
        const box = await livePage();
        type(box, "symbol", "spy");
        type(box, "qty", "1");
        type(box, "limit_price", "50");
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
        resolvePoll20(mkView(T0 + 27_300, T0 + 27_400));
        await flush();

        t = T0 + 27_500;
        holdsArm = false;
        holdsSw = false;
        if (during === "arm") resolveArm(ARMED);
        else resolveSw(ON);
        await flush();

        expect(sends(calls).length).toBe(0);
        expect(ends(calls)).toEqual([]);
        expect(btn(box, "Send · LIVE").disabled).toBe(false);

        t = T0 + 27_600;
        btn(box, "Send · LIVE").click();
        await flush();
        expect(sends(calls).map((c) => c.body)).toEqual([{ ref: "L1" }]);
        expect(ends(calls)).toEqual([]);
      } finally {
        clock.mockRestore();
        vi.useRealTimers();
      }
    });

  it("crypto: between-timer seenNow expiry and replacement during arm blocks continuation and sends on next explicit tap", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const T0 = 1_700_000_000_000;
    let t = T0;
    const clock = vi.spyOn(Date, "now").mockImplementation(() => t);
    try {
      const flush = async () => {
        await new Promise((r) => setTimeout(r, 0));
        for (let i = 0; i < 16; i++) await Promise.resolve();
      };
      let heldDelayed = false;
      let resolveDelayed!: (v: any) => void;
      const delayedP = new Promise<any>((r) => (resolveDelayed = r));
      let arms = 0;
      let holdsArm = true;
      let resolveArm!: (v: any) => void;
      const armP = new Promise<any>((r) => (resolveArm = r));
      const ARMED = liveAnswers()["/api/webull/live/arm"];
      let snapSeq = 0;
      const mkCrypto = (snapMs: number) => ({
        ...LIVE_VIEW,
        whole: false,
        positions_fresh: false,
        account: null,
        crypto_on: true,
        crypto_account: { account_id: "wl-crypto-1" },
        orders: [],
        read_at: null,
        snap_us: snapMs * 1000 + ++snapSeq,
      });
      const calls = server(
        liveAnswers({
          "/api/webull/live/coins": { coins: [{ symbol: "BTCUSD", tradable: true }], problem: null, src: "s" },
          "/api/webull/live/preview": {
            ok: true,
            live: true,
            ref: "C1",
            words: "BUY 0.0002 BTCUSD, MARKET, IOC CRYPTO, Webull LIVE",
            terms: { side: "buy", symbol: "BTCUSD", qty: "0.0002", notional: null, order_type: "market", limit_price: null, session: "regular", asset: "crypto" },
            facts: [],
            src: "s",
            account_id: "wl-crypto-1",
          },
          "/api/webull/live/arm": () => (holdsArm && ++arms === 1 ? armP : ARMED),
          "/api/webull/live/end": { ok: true },
          "/api/webull/live/ticket": () => {
            if (t === T0) return mkCrypto(T0 + 1);
            if (!heldDelayed && t >= T0 + 10_000) {
              heldDelayed = true;
              return delayedP;
            }
            return mkCrypto(t + 1);
          },
        }),
      );
      const box = await livePage();
      btn(box, "CRYPTO").click();
      await flush();
      btn(box, "$").click();
      type(box, "symbol", "BTCUSD");
      type(box, "notional", "10");
      const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
      typeSel.value = "market";
      typeSel.dispatchEvent(new Event("change", { bubbles: true }));
      form(box).requestSubmit();
      await flush();

      // Hold the 10s read across seen expiry (T0 + 25_000), finishing at T0 + 25_400 before the 26s watch.
      t = T0 + 10_000;
      vi.advanceTimersByTime(10_000);
      await flush();

      for (const ms of [12_000, 14_000, 16_000, 18_000, 20_000, 22_000, 24_000]) {
        t = T0 + ms;
        vi.advanceTimersByTime(2_000);
      }
      await flush();
      expect(btn(box, "Send · LIVE").disabled).toBe(false);

      t = T0 + 24_500;
      btn(box, "Send · LIVE").click();
      await flush();

      // seenNow expires at T0 + 25_000, then held poll arrives at T0 + 25_400 before next 26s watch.
      t = T0 + 25_400;
      resolveDelayed(mkCrypto(T0 + 25_400));
      await flush();

      t = T0 + 25_500;
      holdsArm = false;
      resolveArm(ARMED);
      await flush();

      expect(sends(calls).length).toBe(0);
      expect(ends(calls)).toEqual([]);
      expect(btn(box, "Send · LIVE").disabled).toBe(false);

      t = T0 + 25_600;
      btn(box, "Send · LIVE").click();
      await flush();
      expect(sends(calls).map((c) => c.body)).toEqual([{ ref: "C1" }]);
      expect(ends(calls)).toEqual([]);
    } finally {
      clock.mockRestore();
      vi.useRealTimers();
    }
  });

  it("idle same-account stale or null read_at recovery preserves planned stop 9 and sized qty 10", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let stamp: "fresh" | "stale30s" | "nullReadAt" = "fresh";
      const calls = server(
        liveAnswers({
          "/api/setup/ticket-guards": { stop_required: true, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.10" },
          "/api/webull/live/ticket": () => ({
            ...LIVE_VIEW,
            orders: [],
            read_at: stamp === "fresh" ? new Date(Date.now()).toISOString() : stamp === "stale30s" ? new Date(Date.now() - 30_000).toISOString() : null,
          }),
          "/api/webull/live/preview": (_: string, b: any) => ({ ok: true, live: true, ref: "L1", words: `BUY ${b.qty} SPY`, facts: [], src: "s", account_id: "wl-cash-1" }),
        }),
      );
      const box = await livePage();
      const qtyIn = form(box).elements.namedItem("qty") as HTMLInputElement;
      const stopIn = form(box).elements.namedItem("stop_price") as HTMLInputElement;
      type(box, "symbol", "SPY");
      type(box, "limit_price", "10");
      type(box, "risk_dollars", "10");
      type(box, "stop_price", "9");
      await settle();
      expect(stopIn.value).toBe("9");
      expect(qtyIn.value).toBe("10");

      for (const bad of ["stale30s", "nullReadAt"] as const) {
        stamp = bad;
        vi.advanceTimersByTime(10_000);
        await settle();
        form(box).requestSubmit();
        await settle();
        expect(calls.filter((c) => c.path === "/api/webull/live/preview").length).toBe(0);

        stamp = "fresh";
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(stopIn.value).toBe("9");
        expect(qtyIn.value).toBe("10");
      }

      form(box).requestSubmit();
      await settle();
      expect(calls.filter((c) => c.path === "/api/webull/live/preview").map((c) => c.body.qty)).toEqual(["10"]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("LIVE: backend NOT_ARMED still_held translates away obsolete second-tap confirm instructions", async () => {
    let n = 0;
    const NOT_ARMED = "This live Preview has no real-money confirm, or its minute is over: confirm it first (the second tap), then send within a minute. The Preview is still held.";
    const { calls, box } = await livePreviewed({
      "/api/webull/live/send": () => (++n === 1 ? { error: NOT_ARMED, still_held: true } : { ok: true, status: "sent", words: "Sent." }),
    });
    btn(box, "Send · LIVE").click();
    await settle();
    expect(box.querySelector(".wb-preview")?.textContent).toContain("The live check expired. The Preview is still held. Tap Send · LIVE again only if you want to place this order after the checks.");
    expect(box.querySelector(".wb-preview")?.textContent).not.toContain("confirm it first");
    btn(box, "Send · LIVE").click();
    await settle();
    expect(sends(calls).map((c) => c.body)).toEqual([{ ref: "L1" }, { ref: "L1" }]);
  });

  for (const at of ["arm", "switch"] as const)
    it(`a read listing no accounts while ${at === "arm" ? "arm is asked" : "Send reads the switch"}: nothing is sent or ended, and the same ref goes after a whole read`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        let none = false;
        let armed!: (v: any) => void;
        const armNow = new Promise<any>((r) => (armed = r));
        const NONE = { ...LIVE_VIEW, accounts: [], account: null, crypto_account: null, whole: false, problem: "accounts: not asked" };
        const ARMED = liveAnswers()["/api/webull/live/arm"];
        let arms = 0;
        const extra = { "/api/webull/live/ticket": () => (none ? NONE : LIVE_VIEW), "/api/webull/live/arm": () => (at === "arm" && ++arms === 1 ? armNow : ARMED) };
        let calls: any[];
        let box: HTMLElement;
        if (at === "switch") {
          const c = await confirming(extra);
          ({ calls, box } = c);
          none = true;
          vi.advanceTimersByTime(10_000);
          await settle();
          c.answer(ON);
        } else {
          ({ calls, box } = await livePreviewed({ ...extra, "/api/webull/live/end": { ok: true } }));
          btn(box, "Send · LIVE").click();
          await settle();
          none = true;
          vi.advanceTimersByTime(10_000);
          await settle();
          armed(ARMED);
        }
        await settle();
        expect(sends(calls).length).toBe(0);
        expect(ends(calls)).toEqual([]);
        none = false;
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(btn(box, "Send · LIVE").disabled).toBe(false);
        btn(box, "Send · LIVE").click();
        await settle();
        expect(sends(calls).map((c) => c.body)).toEqual([{ ref: "L1" }]);
        expect(ends(calls)).toEqual([]);
      } finally {
        vi.useRealTimers();
      }
    });

  it("no buying power read: no Preview", async () => {
    const calls = server(liveAnswers({ "/api/webull/live/ticket": { ...LIVE_VIEW, account: { ...LIVE_VIEW.account, buying_power: null } } }));
    const box = await livePage();
    type(box, "symbol", "spy");
    type(box, "qty", "1");
    type(box, "limit_price", "50");
    form(box).requestSubmit();
    await settle();
    expect(calls.some((c) => c.path === "/api/webull/live/preview")).toBe(false);
  });

  for (const [what, answer] of [
    ["off", { ...ON, on: false }],
    ["not read", { error: "down" }],
  ] as const)
    it(`the one ticket's switch read ${what} on coming back to the tab: the old Send · LIVE sends nothing`, async () => {
      let sw: any = ON;
      const calls = server({
        "/api/webull/trading": { on: true, src: "x" },
        "/api/webull/ticket": VIEW_ONE_CASH,
        ...liveAnswers({ "/api/webull/live/trading": () => sw, "/api/webull/live/end": { ok: true } }),
        "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
      });
      history.replaceState(null, "", "/ticket?broker=webull");
      const el = document.createElement("div");
      document.body.append(el);
      await oneTicket(el);
      await settle();
      ([...el.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
      await settle();
      type(el, "symbol", "spy");
      type(el, "qty", "1");
      type(el, "limit_price", "50");
      form(el).requestSubmit();
      await settle();
      const go = btn(el, "Send · LIVE");
      sw = answer;
      document.dispatchEvent(new Event("visibilitychange"));
      await settle();
      expect(go.disabled).toBe(true);
      sw = ON;
      go.click();
      await settle();
      expect(sends(calls).length).toBe(0);
      expect(ends(calls)).toContainEqual({ ref: "L1" });
    });

  it("shares the sizer worked out for a BUY: SELL empties them and previews nothing", async () => {
    const calls = server({
      "/api/setup/ticket-guards": { stop_required: true, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.20" },
      "/api/webull/ticket": VIEW_ONE_CASH,
      "/api/webull/preview": { ok: true, ref: "r1", words: "SELL 500 QQQ", facts: [], src: "s", account_id: "wb-cash-1" },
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
    expect(calls.some((c) => c.path === "/api/webull/preview")).toBe(false);
  });

  for (const [what, row] of [
    ["a sent order said not working", { id: 30, words: "BUY 5 SPY, LIMIT 80, DAY, Webull paper", status: "sent", state: "NEW", working: false }],
    ["a row of the other mode", { id: 7, words: "BUY 2 SPY, LIMIT 100, DAY, Webull paper", status: "sent", state: "SUBMITTED", working: true, live: true }],
  ] as const)
    it(`a view with ${what} is not a view: the last rows stay, stale and without Cancel, here and on the Desk`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        let broken = false;
        server({ "/api/webull/ticket": () => (broken ? { ...VIEW_ONE_CASH, orders: [VIEW_ONE_CASH.orders[1], row] } : VIEW_ONE_CASH) });
        const box = await page();
        const el = webullBooksPanel();
        document.body.append(el);
        await settle();
        expect(cancels(box).length).toBeGreaterThan(0);
        broken = true;
        vi.advanceTimersByTime(10_000);
        await settle();
        for (const where of [box, el]) {
          expect(where.textContent).toContain("BUY 2 SPY, LIMIT 100");
          expect(where.textContent).toContain("not read now");
          expect(cancels(where).length).toBe(0);
        }
      } finally {
        vi.useRealTimers();
      }
    });
});

describe("the Webull form sizes only from a fresh quote, and keeps what was typed", () => {
  for (const [what, q] of [
    ["10 seconds old", { age_s: 10 }],
    ["delayed by Schwab's word", { realtime: false }],
    ["for another symbol", { symbol: "QQQ" }],
  ] as const)
    it(`a quote ${what} sizes nothing and previews nothing`, async () => {
      const calls = server({
        "/api/webull/ticket": VIEW_ONE_CASH,
        "/api/schwab/quote": () => ({ bid: 9.9, ask: 10, last: 10, src: "q", ...q }),
        "/api/webull/preview": (_: string, b: any) => ({ ok: true, ref: "r1", words: `BUY ${b.qty} SPY`, facts: [], src: "s", account_id: "wb-cash-1" }),
      });
      const box = await page();
      type(box, "symbol", "SPY");
      (form(box).elements.namedItem("symbol") as HTMLInputElement).dispatchEvent(new Event("change"));
      (form(box).elements.namedItem("order_type") as HTMLSelectElement).value = "market";
      form(box).dispatchEvent(new Event("change", { bubbles: true }));
      type(box, "risk_dollars", "10");
      type(box, "stop_price", "9");
      await settle();
      expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("");
      form(box).requestSubmit();
      await settle();
      expect(calls.filter((c) => c.path === "/api/webull/preview").length).toBe(0);
    });

  it("shares typed stay typed when the account goes unread for one read and comes back the same", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let view: any = VIEW_ONE_CASH;
      const calls = server({
        "/api/webull/ticket": () => view,
        "/api/webull/preview": (_: string, b: any) => ({ ok: true, ref: "r1", words: `BUY ${b.qty} SPY, LIMIT 100, DAY, Webull paper`, facts: [], src: "s", account_id: "wb-cash-1" }),
      });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "2");
      type(box, "limit_price", "100");
      view = { ...VIEW_ONE_CASH, account: null };
      vi.advanceTimersByTime(10_000);
      await settle();
      view = VIEW_ONE_CASH;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect((form(box).elements.namedItem("qty") as HTMLInputElement).value).toBe("2");
      form(box).requestSubmit();
      await settle();
      expect(calls.find((c) => c.path === "/api/webull/preview")?.body.qty).toBe("2");
    } finally {
      vi.useRealTimers();
    }
  });

  it("a Preview that names another account: its words are never said with the account picked", async () => {
    const calls = server({
      "/api/webull/ticket": VIEW_MULTI_CASH,
      "/api/webull/preview": { ok: true, ref: "r1", words: "BUY 1 SPY, LIMIT 100, DAY, Webull paper · account CASH · ****3333", facts: [], src: "s", account_id: "wb-cash-2" },
      "/api/webull/end": { error: "down" },
    });
    const box = await page();
    type(box, "symbol", "SPY");
    type(box, "qty", "1");
    type(box, "limit_price", "100");
    form(box).requestSubmit();
    await settle();
    await settle();
    expect(box.textContent).toContain("not for the account picked");
    expect(calls.filter((c) => c.path === "/api/webull/end").map((c) => c.body)).toEqual([{ ref: "r1" }]);
    const told = (orderNotices()?.textContent ?? "").split("×").find((t) => t.includes("BUY 1 SPY, LIMIT 100")) ?? "";
    expect(told).toContain("The ticket said: BUY 1 SPY, LIMIT 100, DAY, Webull paper · account CASH · ****3333");
    expect(told).not.toContain("DAY, Webull paper · account CASH · ****1111");
    expect(btn(box, "Send")?.disabled ?? true).toBe(true);
  });

  it("signed out: Preview posts nothing", async () => {
    const { SIGNED_IN, SIGNED_OUT } = await import("../src/orderreq");
    const calls = server({
      "/api/webull/ticket": VIEW_ONE_CASH,
      "/api/webull/preview": { ok: true, ref: "r1", words: "BUY 1 SPY, LIMIT 100, DAY, Webull paper", facts: [], src: "s", account_id: "wb-cash-1" },
    });
    const box = await page();
    type(box, "symbol", "SPY");
    type(box, "qty", "1");
    type(box, "limit_price", "100");
    try {
      window.dispatchEvent(new Event(SIGNED_OUT));
      form(box).requestSubmit();
      await settle();
      expect(calls.some((c) => c.path === "/api/webull/preview")).toBe(false);
    } finally {
      window.dispatchEvent(new Event(SIGNED_IN));
    }
  });
});

const COIN_TERMS = { side: "buy", symbol: "BTCUSD", qty: "0.0002", notional: null, order_type: "market", limit_price: null, session: "regular", asset: "crypto" };
const coinPreview = (account_id: string) => ({ ok: true, ref: "c1", account_id, words: "BUY 0.0002 BTCUSD, MARKET, IOC CRYPTO, Webull paper", terms: COIN_TERMS, facts: [], src: "s" });
const market = (box: HTMLElement) => {
  const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
  typeSel.value = "market";
  typeSel.dispatchEvent(new Event("change", { bubbles: true }));
};
const COIN_ACCT = { account_id: "wb-crypto-9", label: "CRYPTO · ****9999", src: "Webull's sandbox account list, its crypto account" };
const COIN_VIEW = { ...VIEW_ONE_CASH, crypto_on: true, crypto_account: COIN_ACCT };
// A crypto-only key: no stock account is listed or read.
const COIN_ONLY_VIEW = { ...COIN_VIEW, picker: false, accounts: [], account: null, whole: false, positions: [], positions_fresh: false, read_at: null };

describe("CRYPTO on the Webull ticket", () => {
  it("CRYPTO hides the session and the account, says 24/7 · no close, lists Webull's tradable coins, and previews dollars with no account", async () => {
    const calls = server({
      "/api/webull/ticket": COIN_VIEW,
      "/api/webull/coins": { coins: [{ symbol: "BTCUSD", tradable: true }, { symbol: "NOPEUSD", tradable: false }], problem: null, src: "s" },
      "/api/webull/preview": coinPreview("wb-crypto-9"),
      "/api/webull/send": { ok: true, status: "sent", words: "Sent: accepted by Webull's gateway." },
    });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    expect(calls.some((c) => c.path === "/api/webull/coins?live=false")).toBe(true);
    expect(calls.some((c) => c.path.startsWith("/api/webull/ticket") && c.path.includes("asset=crypto"))).toBe(true);
    expect([...box.querySelectorAll("datalist option")].map((o) => (o as HTMLOptionElement).value)).toEqual(["BTCUSD"]);
    expect((box.querySelector(".wb-crypto-line") as HTMLElement).hidden).toBe(false);
    expect(box.querySelector(".wb-crypto-line")?.textContent).toBe("24/7 · no close");
    expect((form(box).elements.namedItem("session") as HTMLElement).closest("label")?.hidden).toBe(true);
    btn(box, "$").click();
    type(box, "symbol", "btcusd");
    type(box, "notional", "10");
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    typeSel.value = "market";
    typeSel.dispatchEvent(new Event("change", { bubbles: true }));
    form(box).requestSubmit();
    await settle();
    expect(calls.find((c) => c.path === "/api/webull/preview")?.body).toEqual({ symbol: "BTCUSD", side: "buy", order_type: "market", notional: "10", asset: "crypto" });
    expect(box.textContent).toContain("crypto account …to-9");
    expect(btn(box, "Send").disabled).toBe(false);
    btn(box, "Send").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body)).toEqual([{ ref: "c1" }]);
  });

  it("a coin Preview that names a stock account is not held, and STOCK brings the session back", async () => {
    const calls = server({ "/api/webull/ticket": COIN_VIEW, "/api/webull/coins": { coins: [], problem: null, src: "s" }, "/api/webull/preview": coinPreview("wb-cash-1") });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    type(box, "symbol", "BTCUSD");
    type(box, "qty", "0.0002");
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    typeSel.value = "market";
    typeSel.dispatchEvent(new Event("change", { bubbles: true }));
    form(box).requestSubmit();
    await settle();
    expect(btn(box, "Send").disabled).toBe(true);
    expect(box.textContent).toContain("named a stock account");
    btn(box, "STOCK").click();
    await settle();
    expect((form(box).elements.namedItem("session") as HTMLElement).closest("label")?.hidden).toBe(false);
    expect(wantOf(form(box)).asset).toBeUndefined();
    expect(calls.filter((c) => c.path === "/api/webull/send")).toHaveLength(0);
  });

  it("with its crypto switch off, CRYPTO says so and points to Setup", async () => {
    server({ "/api/webull/ticket": { ...VIEW_ONE_CASH, crypto_on: false }, "/api/webull/coins": { coins: [], problem: null, src: "s" } });
    const box = await page();
    const off = box.querySelector(".wb-crypto-off") as HTMLElement;
    expect(off.hidden).toBe(true);
    expect(btn(box, "$")).toBeUndefined();
    btn(box, "CRYPTO").click();
    await settle();
    expect(off.hidden).toBe(false);
    expect(off.textContent).toContain("Webull crypto is off for this mode");
    expect(off.textContent).toContain("A sale of coins held still goes.");
    expect(btn(box, "$")).toBeDefined();
  });

  it("a crypto-only key with no stock account read still previews and sends a coin sale, bound to the crypto account", async () => {
    const sale = { ...coinPreview("wb-crypto-9"), words: "SELL 0.0002 BTCUSD, MARKET, IOC CRYPTO, Webull paper", terms: { ...COIN_TERMS, side: "sell" } };
    const calls = server({
      "/api/webull/ticket": COIN_ONLY_VIEW,
      "/api/webull/coins": { coins: [{ symbol: "BTCUSD", tradable: true }], problem: null, src: "s" },
      "/api/webull/preview": sale,
      "/api/webull/send": { ok: true, status: "sent", words: "Sent: accepted by Webull's gateway." },
    });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    (form(box).querySelector('input[value="sell"]') as HTMLInputElement).click();
    type(box, "symbol", "BTCUSD");
    type(box, "qty", "0.0002");
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    typeSel.value = "market";
    typeSel.dispatchEvent(new Event("change", { bubbles: true }));
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/preview")).toHaveLength(1);
    expect(box.textContent).toContain("crypto account …to-9");
    btn(box, "Send").click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body)).toEqual([{ ref: "c1" }]);
  });

  it("a coin Preview that names another crypto account than the view's is not held", async () => {
    const calls = server({ "/api/webull/ticket": COIN_ONLY_VIEW, "/api/webull/coins": { coins: [], problem: null, src: "s" }, "/api/webull/preview": coinPreview("wb-crypto-7") });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    type(box, "symbol", "BTCUSD");
    type(box, "qty", "0.0002");
    market(box);
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/preview")).toHaveLength(1);
    expect(btn(box, "Send").disabled).toBe(true);
    expect(box.textContent).toContain("not for the crypto account shown");
  });

  it("a crypto-only key previews a coin buy too", async () => {
    const calls = server({ "/api/webull/ticket": COIN_ONLY_VIEW, "/api/webull/coins": { coins: [], problem: null, src: "s" }, "/api/webull/preview": coinPreview("wb-crypto-9") });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    type(box, "symbol", "BTCUSD");
    type(box, "qty", "0.0002");
    market(box);
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/preview")).toHaveLength(1);
    expect(btn(box, "Send").disabled).toBe(false);
  });

  it("a crypto-only view not read within 25 seconds, or a read that failed: a coin Preview posts nothing", async () => {
    let fail = false;
    const calls = server({
      "/api/webull/ticket": () => (fail ? { error: "Webull did not answer" } : COIN_ONLY_VIEW),
      "/api/webull/coins": { coins: [], problem: null, src: "s" },
      "/api/webull/preview": coinPreview("wb-crypto-9"),
    });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    type(box, "symbol", "BTCUSD");
    type(box, "qty", "0.0002");
    market(box);
    const real = Date.now.bind(Date);
    const later = vi.spyOn(Date, "now").mockImplementation(() => real() + 26_000);
    try {
      form(box).requestSubmit();
      await settle();
    } finally {
      later.mockRestore();
    }
    expect(calls.filter((c) => c.path === "/api/webull/preview")).toHaveLength(0);
    expect(box.textContent).toContain("Reading the account");
    fail = true;
    (form(box).elements.namedItem("symbol") as HTMLInputElement).dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/preview")).toHaveLength(0);
  });

  it("no crypto account named: a coin Preview posts nothing", async () => {
    const calls = server({ "/api/webull/ticket": { ...COIN_ONLY_VIEW, crypto_account: null }, "/api/webull/coins": { coins: [], problem: null, src: "s" }, "/api/webull/preview": coinPreview("wb-crypto-9") });
    const box = await page();
    btn(box, "CRYPTO").click();
    await settle();
    type(box, "symbol", "BTCUSD");
    type(box, "qty", "0.0002");
    market(box);
    form(box).requestSubmit();
    await settle();
    expect(calls.filter((c) => c.path === "/api/webull/preview")).toHaveLength(0);
    expect(box.textContent).toContain("Reading the account");
  });

  it("the coin estimate names the crypto account, with no stock buying power or Max shares", async () => {
    server({ "/api/webull/ticket": COIN_VIEW, "/api/webull/coins": { coins: [], problem: null, src: "s" } });
    const box = await page();
    const f = form(box);
    const paint = dressWebull(f, () => ({ ...COIN_VIEW, positions: [{ symbol: "BTCUSD", qty: "1", free: "1", src: "p" }] }));
    btn(box, "CRYPTO").click();
    await settle();
    (f.querySelector('input[value="sell"]') as HTMLInputElement).click();
    type(box, "symbol", "BTCUSD");
    paint();
    const est = box.querySelector(".ot-est")?.textContent ?? "";
    expect(est).toContain("CRYPTO · ****9999");
    expect(est).not.toContain("CASH · ****1111");
    expect(est).not.toContain("Buying power");
    expect(est).not.toContain("Max shares");
    btn(box, "STOCK").click();
    await settle();
    paint();
    expect(box.querySelector(".ot-est")?.textContent ?? "").toContain("Buying power");
  });
});

describe("Setup's crypto switches", () => {
  it("each mode reads off, turns on with the password and a confirm, and off in one tap", async () => {
    let on = false;
    const calls = server({
      "/api/crypto/trading": (_p: string, body: any) => {
        if (body) on = Boolean(body.on);
        return { webull: { paper: { on, set_at: null }, live: { on: false, set_at: null } }, alpaca: { paper: { on: false }, live: { on: false } }, src: "table crypto_trading" };
      },
    });
    vi.stubGlobal("confirm", () => true);
    const el = cryptoPanel("webull");
    document.body.append(el);
    await settle();
    expect(el.querySelectorAll(".crypto-row")).toHaveLength(2);
    const pw = el.querySelector('input[aria-label="Screen password for Webull paper crypto"]') as HTMLInputElement;
    pw.value = "secret phrase";
    btn(el, "Turn on").click();
    await settle();
    expect(calls.filter((c) => c.method === "POST").map((c) => c.body)).toEqual([{ ticket: "webull", live: false, on: true, confirm: true, password: "secret phrase" }]);
    expect(pw.value).toBe("");
    (el.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await settle();
    expect(calls.filter((c) => c.method === "POST").pop()?.body).toEqual({ ticket: "webull", live: false, on: false });
  });

  it("Off says a sale still goes, warns of a coin Send already taken, and says so when it did not read back off", async () => {
    let answer: any = { saved: true, on: false, sending: 1 };
    server({
      "/api/crypto/trading": (_p: string, body: any) =>
        body ? answer : { webull: { paper: { on: true, set_at: null }, live: { on: false, set_at: null } }, alpaca: { paper: { on: false }, live: { on: false } }, src: "table crypto_trading" },
    });
    const el = cryptoPanel("webull");
    document.body.append(el);
    await settle();
    (el.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await settle();
    expect(el.textContent).toContain("Webull paper crypto is off: coin buys stop; a sale of coins held still goes.");
    expect(el.textContent).toContain("1 coin Send already taken may still reach Webull.");
    answer = { saved: true, on: true, sending: 0 };
    (el.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await settle();
    expect(el.textContent).toContain("Webull paper crypto did not read back as off");
    expect(el.textContent).not.toContain("may still reach");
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
          "/api/webull/ticket": () => (now === "whole" ? VIEW_ONE_CASH : now === "failed" ? { error: "Webull did not answer" } : { ...VIEW_ONE_CASH, positions_fresh: false, problem: "positions: late" }),
          "/api/webull/preview": { ok: true, ref: "r1", words: "BUY 4 SPY", facts: [], src: "s", account_id: "wb-cash-1" },
          "/api/webull/end": { ok: true },
          "/api/webull/send": { ok: true, status: "sent", words: "sent" },
        });
        const box = await page();
        type(box, "symbol", "SPY");
        type(box, "qty", "4");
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
        expect(calls.some((c) => c.path === "/api/webull/send")).toBe(false);
        now = "whole";
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
        expect(btn(box, "Send").disabled).toBe(false);
        btn(box, "Send").click();
        await settle();
        expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body.ref)).toEqual(["r1"]);
      } finally {
        vi.useRealTimers();
      }
    });
});

describe("a Preview the ticket holds is kept through reads that fail or name no account while a request is on its way", () => {
  const STILL = "This program's own pace holds it back. This Send stopped before Webull was asked; the Preview is still held: send again.";
  const PREVIEW = { ok: true, ref: "r1", words: "BUY 4 SPY", facts: [], src: "s", account_id: "wb-cash-1" };

  it("a read that fails while a Send is on its way ends nothing; answered still held, the same ref goes on the next whole read", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let now: "whole" | "failed" = "whole";
      const later: { answer?: (v: any) => void } = {};
      let sends = 0;
      const calls = server({
        "/api/webull/ticket": () => (now === "whole" ? VIEW_ONE_CASH : { error: "Webull did not answer" }),
        "/api/webull/preview": PREVIEW,
        "/api/webull/end": { ok: true },
        "/api/webull/send": () => (++sends === 1 ? new Promise((res) => (later.answer = res)) : { ok: true, status: "sent", words: "sent" }),
      });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "4");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      btn(box, "Send").click();
      await settle();
      expect(later.answer).toBeDefined();
      now = "failed";
      vi.advanceTimersByTime(10_000);
      await settle();
      later.answer?.({ error: STILL, still_held: true });
      await settle();
      expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
      expect(btn(box, "Send").disabled).toBe(true);
      now = "whole";
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(btn(box, "Send").disabled).toBe(false);
      btn(box, "Send").click();
      await settle();
      expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body.ref)).toEqual(["r1", "r1"]);
      expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a read naming no account while a Preview is asked keeps its answer held; Send waits, then the ref goes on a whole read", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let now: "whole" | "none" = "whole";
      const later: { answer?: (v: any) => void } = {};
      const calls = server({
        "/api/webull/ticket": () => (now === "whole" ? VIEW_ONE_CASH : { ...VIEW_ONE_CASH, account: null, whole: false, problem: "account: not read" }),
        "/api/webull/preview": () => new Promise((res) => (later.answer = res)),
        "/api/webull/end": { ok: true },
        "/api/webull/send": { ok: true, status: "sent", words: "sent" },
      });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "4");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      now = "none";
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(later.answer).toBeDefined();
      later.answer?.(PREVIEW);
      await settle();
      expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
      expect(btn(box, "Send").disabled).toBe(true);
      now = "whole";
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(btn(box, "Send").disabled).toBe(false);
      btn(box, "Send").click();
      await settle();
      expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body.ref)).toEqual(["r1"]);
      expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  const NO_ACCOUNTS = { accounts: [], account: null, crypto_account: null, whole: false, problem: "accounts: not asked: 1 of this request to Webull within 2 seconds already" };

  for (const asset of ["stock", "crypto"] as const)
    for (const at of ["preview", "send"] as const)
      it(`a ${asset} form's read listing no accounts while its ${at === "preview" ? "Preview is asked" : "Send is on its way"} ends nothing; the same ref goes after a whole read`, async () => {
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        try {
          const coin = asset === "crypto";
          const whole = coin ? COIN_VIEW : VIEW_ONE_CASH;
          let none = false;
          const later: { answer?: (v: any) => void } = {};
          let sends = 0;
          const answer = coin ? coinPreview("wb-crypto-9") : PREVIEW;
          const calls = server({
            "/api/webull/ticket": () => (none ? { ...whole, ...NO_ACCOUNTS } : whole),
            "/api/webull/coins": { coins: [{ symbol: "BTCUSD", tradable: true }], problem: null, src: "s" },
            "/api/webull/preview": () => (at === "preview" ? new Promise((res) => (later.answer = res)) : answer),
            "/api/webull/end": { ok: true },
            "/api/webull/send": () => (at === "send" && ++sends === 1 ? new Promise((res) => (later.answer = res)) : { ok: true, status: "sent", words: "sent" }),
          });
          const box = await page();
          if (coin) {
            btn(box, "CRYPTO").click();
            await settle();
            type(box, "symbol", "BTCUSD");
            type(box, "qty", "0.0002");
            market(box);
          } else {
            type(box, "symbol", "SPY");
            type(box, "qty", "4");
            type(box, "limit_price", "100");
          }
          form(box).requestSubmit();
          await settle();
          if (at === "send") {
            btn(box, "Send").click();
            await settle();
          }
          expect(later.answer).toBeDefined();
          none = true;
          vi.advanceTimersByTime(10_000);
          await settle();
          later.answer?.(at === "preview" ? answer : { error: STILL, still_held: true });
          await settle();
          expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
          expect(btn(box, "Send").disabled).toBe(true);
          none = false;
          vi.advanceTimersByTime(10_000);
          await settle();
          expect(btn(box, "Send").disabled).toBe(false);
          btn(box, "Send").click();
          await settle();
          const ref = coin ? "c1" : "r1";
          expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body.ref)).toEqual(at === "send" ? [ref, ref] : [ref]);
          expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
        } finally {
          vi.useRealTimers();
        }
      });

  for (const at of ["preview", "send"] as const)
    it(`shares the sizer wrote stay through a read of the same account not whole while the ${at === "preview" ? "Preview is asked" : "Send is on its way"}: nothing is ended, Send waits, then the same ref goes once on a whole read`, async () => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      try {
        let part = false;
        const later: { answer?: (v: any) => void } = {};
        let n = 0;
        const SIZED = { ok: true, ref: "r1", words: "BUY 500 SPY", facts: [], src: "s", account_id: "wb-cash-1" };
        const calls = server({
          "/api/setup/ticket-guards": { stop_required: true, no_avg_down: false, default_risk_dollars: null, default_stop_offset: "0.20" },
          "/api/webull/ticket": () => (part ? { ...VIEW_ONE_CASH, whole: false, problem: "orders: not read" } : VIEW_ONE_CASH),
          "/api/webull/preview": () => (at === "preview" ? new Promise((res) => (later.answer = res)) : SIZED),
          "/api/webull/end": { ok: true },
          "/api/webull/send": () => (at === "send" && ++n === 1 ? new Promise((res) => (later.answer = res)) : { ok: true, status: "sent", words: "sent" }),
        });
        const box = await page();
        type(box, "symbol", "SPY");
        type(box, "risk_dollars", "100");
        type(box, "limit_price", "100");
        const qty = form(box).elements.namedItem("qty") as HTMLInputElement;
        expect(qty.value).toBe("500");
        form(box).requestSubmit();
        await settle();
        if (at === "send") {
          btn(box, "Send").click();
          await settle();
        }
        expect(later.answer).toBeDefined();
        part = true;
        vi.advanceTimersByTime(10_000);
        await settle();
        later.answer?.(at === "preview" ? SIZED : { error: STILL, still_held: true });
        await settle();
        expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
        expect(qty.value).toBe("500");
        expect(btn(box, "Send").disabled).toBe(true);
        part = false;
        vi.advanceTimersByTime(10_000);
        await settle();
        expect(btn(box, "Send").disabled).toBe(false);
        btn(box, "Send").click();
        await settle();
        expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body.ref)).toEqual(at === "send" ? ["r1", "r1"] : ["r1"]);
        expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
        expect(calls.filter((c) => c.path === "/api/webull/preview").map((c) => c.body.qty)).toEqual(["500"]);
      } finally {
        vi.useRealTimers();
      }
    });

  it("a read naming another account while a Preview is asked still ends it", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let other = false;
      const later: { answer?: (v: any) => void } = {};
      const OTHER = { ...VIEW_ONE_CASH, accounts: [{ account_id: "wb-cash-2", account_type: "CASH", label: "CASH · ****2222" }], account: { ...VIEW_ONE_CASH.account, account_id: "wb-cash-2" } };
      const calls = server({
        "/api/webull/ticket": () => (other ? OTHER : VIEW_ONE_CASH),
        "/api/webull/preview": () => new Promise((res) => (later.answer = res)),
        "/api/webull/end": { ok: true },
      });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "4");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      other = true;
      vi.advanceTimersByTime(10_000);
      await settle();
      later.answer?.(PREVIEW);
      await settle();
      expect(calls.filter((c) => c.path === "/api/webull/end").map((c) => c.body)).toEqual([{ ref: "r1" }]);
      expect(calls.some((c) => c.path === "/api/webull/send")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("Send held back on a read no newer than the last comes back on the next fresh whole read, for the same ref", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let stamp: "fresh" | "old" = "fresh";
      const calls = server({
        "/api/webull/ticket": () => (stamp === "fresh" ? VIEW_ONE_CASH : { ...VIEW_ONE_CASH, read_at: new Date(Date.now() - 60_000).toISOString() }),
        "/api/webull/preview": PREVIEW,
        "/api/webull/end": { ok: true },
        "/api/webull/send": { ok: true, status: "sent", words: "sent" },
      });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "4");
      type(box, "limit_price", "100");
      form(box).requestSubmit();
      await settle();
      stamp = "old";
      vi.advanceTimersByTime(10_000);
      await settle();
      btn(box, "Send").click();
      await settle();
      expect(calls.some((c) => c.path === "/api/webull/send")).toBe(false);
      expect(btn(box, "Send").disabled).toBe(true);
      stamp = "fresh";
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(btn(box, "Send").disabled).toBe(false);
      btn(box, "Send").click();
      await settle();
      expect(calls.filter((c) => c.path === "/api/webull/send").map((c) => c.body.ref)).toEqual(["r1"]);
      expect(calls.some((c) => c.path === "/api/webull/end")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the coin form says when Webull's coin minute is used up", () => {
  it("says it with when it frees, only on the coin form, and drops it on the first read with room", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let full: number | null = 40;
      server({
        "/api/webull/ticket": () => ({ ...COIN_VIEW, coin_minute_full_s: full }),
        "/api/webull/coins": { coins: [{ symbol: "BTCUSD", tradable: true }], problem: null, src: "s" },
      });
      const box = await page();
      const line = () => box.querySelector(".wb-coin-full") as HTMLElement;
      expect(line().hidden).toBe(true);
      btn(box, "CRYPTO").click();
      await settle();
      expect(line().hidden).toBe(false);
      expect(line().textContent).toBe("Webull's coin requests for this minute are used up: room again in about 40 s.");
      full = null;
      vi.advanceTimersByTime(10_000);
      await settle();
      expect(line().hidden).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("session-aware auto-defaults on Webull ticket", () => {
  it("selects overnight + locked limit during night phase, extended during pre/post, respects manual override within phase, updates on phase transitions, never mutates a held preview, and restores working session on crypto -> stock", async () => {
    const calls = server({
      "/api/webull/ticket": { ...VIEW_ONE_CASH, phase: "night" },
      "/api/webull/preview": { ok: true, ref: "n1", words: "BUY 2 SPY, LIMIT 100.00, OVERNIGHT, Webull paper", facts: [], src: "s", account_id: "wb-cash-1" },
      "/api/webull/coins": { coins: [{ symbol: "BTCUSD", tradable: true }], problem: null, src: "s" },
    });
    const box = await page();
    const sel = form(box).elements.namedItem("session") as HTMLSelectElement;
    const typeSel = form(box).elements.namedItem("order_type") as HTMLSelectElement;
    expect(sel.value).toBe("overnight");
    expect(typeSel.value).toBe("limit");
    expect(typeSel.disabled).toBe(true);

    // Manual override sticks while still in night phase.
    sel.value = "regular";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "night" } }));
    await settle();
    expect(sel.value).toBe("regular");
    expect(typeSel.disabled).toBe(false);

    // Phase transition to pre selects extended + locked limit.
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "pre" } }));
    await settle();
    expect(sel.value).toBe("extended");
    expect(typeSel.value).toBe("limit");
    expect(typeSel.disabled).toBe(true);

    // Phase transition back to night selects overnight and sends session: "overnight".
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "night" } }));
    await settle();
    expect(sel.value).toBe("overnight");
    type(box, "symbol", "SPY");
    type(box, "qty", "2");
    type(box, "limit_price", "100.00");
    form(box).requestSubmit();
    await settle();
    expect(calls.find((c) => c.path === "/api/webull/preview")?.body).toMatchObject({
      symbol: "SPY",
      order_type: "limit",
      session: "overnight",
    });

    // While a preview is held, a clock transition must NOT mutate the form.
    window.dispatchEvent(new CustomEvent("station:clock", { detail: { phase: "regular" } }));
    await settle();
    expect(sel.value).toBe("overnight");
    expect(typeSel.disabled).toBe(true);

    // Switching CRYPTO -> STOCK restores the working session for the view's night phase.
    btn(box, "CRYPTO").click();
    await settle();
    expect(sel.value).toBe("regular");
    btn(box, "STOCK").click();
    await settle();
    expect(sel.value).toBe("overnight");
    expect(typeSel.value).toBe("limit");
    expect(typeSel.disabled).toBe(true);
  });
});

describe("Track price toggle and dynamic hold duration on Webull ticket", () => {
  it("tracks live ask/bid on toggle ON, persists, pauses on manual edit, freezes while held with Now <px> ↻ sync chip, and displays dynamic 10-minute hold copy", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let ask = 100.25;
      let bid = 100.1;
      const calls = server({
        "/api/webull/ticket": { ...VIEW_ONE_CASH, phase: "regular" },
        "/api/schwab/quote": () => ({ symbol: "SPY", realtime: true, age_s: 0, bid, ask, last: ask, src: "schwab" }),
        "/api/webull/preview": (_p: string, b: any) => ({
          ok: true,
          ref: `p-${b.limit_price}`,
          words: `${b.side.toUpperCase()} ${b.qty} ${b.symbol}, LIMIT ${b.limit_price}, DAY, Webull paper`,
          facts: [],
          hold_for_s: 600,
          src: "s",
          account_id: "wb-cash-1",
        }),
        "/api/webull/end": { ok: true },
      });
      const box = await page();
      type(box, "symbol", "SPY");
      type(box, "qty", "2");
      const trackBtn = box.querySelector(".limit-track-btn") as HTMLButtonElement;
      const syncBtn = box.querySelector(".limit-sync-btn") as HTMLButtonElement;
      const lim = form(box).elements.namedItem("limit_price") as HTMLInputElement;
      expect(trackBtn.getAttribute("aria-pressed")).toBe("false");
      expect(syncBtn.hidden).toBe(true);

      // Toggle ON: updates BUY limit to ask and persists.
      trackBtn.click();
      await settle();
      expect(trackBtn.getAttribute("aria-pressed")).toBe("true");
      expect(trackBtn.textContent).toBe("Track price: ON");
      expect(localStorage.getItem("jz.ticket.trackPrice.v1")).toBe("1");
      expect(lim.value).toBe("100.25");

      // Switching to SELL tracks bid.
      (form(box).querySelector('input[value="sell"]') as HTMLInputElement).click();
      await settle();
      expect(lim.value).toBe("100.10");

      // Switch back to BUY, preview, verify dynamic 10-minute copy and freeze while held.
      (form(box).querySelector('input[value="buy"]') as HTMLInputElement).click();
      await settle();
      expect(lim.value).toBe("100.25");
      form(box).requestSubmit();
      await settle();
      expect(box.textContent).toContain("Held for 10 minutes.");

      // Quote moves while held: limit stays frozen and Now <px> ↻ appears.
      ask = 100.6;
      vi.advanceTimersByTime(2000);
      await settle();
      expect(lim.value).toBe("100.25");
      expect(syncBtn.hidden).toBe(false);
      expect(syncBtn.textContent).toBe("Now 100.60 ↻");

      // Clicking Now <px> ↻ updates limit and re-previews.
      syncBtn.click();
      await settle();
      expect(lim.value).toBe("100.60");
      expect(syncBtn.hidden).toBe(true);
      const previews = calls.filter((c) => c.path === "/api/webull/preview");
      expect(previews.length).toBe(2);
      expect(previews[1].body.limit_price).toBe("100.60");

      // Manual edit turns Track price OFF cleanly.
      type(box, "limit_price", "99.50");
      expect(trackBtn.getAttribute("aria-pressed")).toBe("false");
      expect(localStorage.getItem("jz.ticket.trackPrice.v1")).toBe("0");
    } finally {
      vi.useRealTimers();
      localStorage.removeItem("jz.ticket.trackPrice.v1");
    }
  });
});

describe("purge old finished order notifications", () => {
  const clearKey = "station.ticket.cleared.webull.paper";

  it("compact mode hides finished/refused/cancelled/not_sent rows and empty heading, while keeping working, sending, and unclear rows", async () => {
    const oldRows = [
      { id: 10, words: "BUY 1 AAA, LIMIT 1.00, DAY, Webull paper", status: "sent", state: "FILLED", working: false, answer: "accepted", src: "s" },
      { id: 11, words: "BUY 2 BBB, LIMIT 2.00, DAY, Webull paper", status: "sent", state: "CANCELLED", working: false, answer: "", src: "s" },
      { id: 12, words: "BUY 3 CCC, LIMIT 3.00, DAY, Webull paper", status: "not_sent", state: "not_sent", working: false, answer: "stale quote", src: "s" },
      { id: 13, words: "BUY 4 DDD, LIMIT 4.00, DAY, Webull paper", status: "refused", state: "refused", working: false, answer: "417 closed", src: "s" },
    ];
    server({ "/api/webull/ticket": { ...VIEW_ONE_CASH, orders: oldRows } });
    const emptyBox = document.createElement("div");
    document.body.append(emptyBox);
    await webullTicketPage(emptyBox, { compact: true });
    await settle();
    expect(emptyBox.querySelectorAll(".wb-own .wb-row").length).toBe(0);
    expect((emptyBox.querySelector(".wb-ord-head") as HTMLElement).hidden).toBe(true);
    expect(emptyBox.textContent).not.toContain("No Webull paper order of yours is working.");
    emptyBox.remove();

    const mixedRows = [
      ...oldRows,
      { id: 20, words: "BUY 5 WORK, LIMIT 5.00, DAY, Webull paper", status: "sent", state: "new", working: true, src: "s" },
      { id: 21, words: "BUY 6 SEND, LIMIT 6.00, DAY, Webull paper", status: "sending", state: "sending", working: false, src: "s" },
      { id: 22, words: "BUY 7 UNCL, LIMIT 7.00, DAY, Webull paper", status: "unclear", state: "unclear", working: false, src: "s" },
    ];
    server({ "/api/webull/ticket": { ...VIEW_ONE_CASH, orders: mixedRows } });
    const box = document.createElement("div");
    document.body.append(box);
    await webullTicketPage(box, { compact: true });
    await settle();
    expect((box.querySelector(".wb-ord-head") as HTMLElement).hidden).toBe(false);
    expect((box.querySelector(".wb-clear-old") as HTMLElement).hidden).toBe(true);
    const text = box.querySelector(".wb-own")!.textContent!;
    expect(text).toContain("BUY 5 WORK");
    expect(text).toContain("BUY 6 SEND");
    expect(text).toContain("BUY 7 UNCL");
    expect(text).not.toContain("BUY 1 AAA");
    expect(text).not.toContain("BUY 2 BBB");
    expect(text).not.toContain("BUY 3 CCC");
    expect(text).not.toContain("BUY 4 DDD");
    expect(box.querySelector('.wb-own .wb-row[data-id="20"] .cx-btn')?.textContent).toBe("Cancel");
  });

  it("Clear old on full ticket persists watermark, hides old finished rows across mounts, preserves working/pending, and shows newer finished rows", async () => {
    try {
      localStorage.removeItem(clearKey);
      let orders = [
        { id: 10, words: "BUY 1 AAA, LIMIT 1.00, DAY, Webull paper", status: "sent", state: "FILLED", working: false, answer: "done", src: "s" },
        { id: 12, words: "BUY 2 BBB, LIMIT 2.00, DAY, Webull paper", status: "refused", state: "refused", working: false, answer: "417", src: "s" },
        { id: 15, words: "BUY 3 WORK, LIMIT 3.00, DAY, Webull paper", status: "sent", state: "new", working: true, src: "s" },
        { id: 16, words: "BUY 4 SEND, LIMIT 4.00, DAY, Webull paper", status: "sending", state: "sending", working: false, src: "s" },
      ];
      server({ "/api/webull/ticket": () => ({ ...VIEW_ONE_CASH, orders }) });
      const box = await page();
      const clearBtn = box.querySelector(".wb-clear-old") as HTMLButtonElement;
      expect(clearBtn.hidden).toBe(false);
      clearBtn.click();
      expect(clearBtn.hidden).toBe(true);
      expect(JSON.parse(localStorage.getItem(clearKey) || "{}").maxId).toBe(12);
      const afterClear = box.querySelector(".wb-own")!.textContent!;
      expect(afterClear).not.toContain("BUY 1 AAA");
      expect(afterClear).not.toContain("BUY 2 BBB");
      expect(afterClear).toContain("BUY 3 WORK");
      expect(afterClear).toContain("BUY 4 SEND");
      box.remove();

      orders = [
        ...orders,
        { id: 18, words: "BUY 5 NEWDONE, LIMIT 5.00, DAY, Webull paper", status: "sent", state: "FILLED", working: false, answer: "fresh", src: "s" },
      ];
      const box2 = await page();
      const afterRemount = box2.querySelector(".wb-own")!.textContent!;
      expect(afterRemount).not.toContain("BUY 1 AAA");
      expect(afterRemount).not.toContain("BUY 2 BBB");
      expect(afterRemount).toContain("BUY 3 WORK");
      expect(afterRemount).toContain("BUY 4 SEND");
      expect(afterRemount).toContain("BUY 5 NEWDONE");
      expect((box2.querySelector(".wb-clear-old") as HTMLButtonElement).hidden).toBe(false);
    } finally {
      localStorage.removeItem(clearKey);
    }
  });
});

describe("Track price on the overnight session", () => {
  const OLD = Date.now() - 6_265_000;
  /** Schwab's and Webull's prices stopped at 8 pm; the view's own quote says no time. */
  const answers = (night: any) => ({
    "/api/webull/ticket": { ...VIEW_ONE_CASH, phase: "night", quote: { symbol: "FBLG", bid: 1.44, ask: 1.64, price: 1.64, src: "s" } },
    "/api/schwab/quote": { symbol: "FBLG", realtime: true, age_s: 6265, bid: 1.44, ask: 1.64, last: 1.61, src: "schwab" },
    "/api/webull/quotes": { quotes: [{ symbol: "FBLG", last: 1.61, bid: 1.44, ask: 1.64, quote_time_ms: OLD, last_trade_ms: OLD }] },
    "/api/alpaca/quotes": night,
  });
  const overnight = async (box: HTMLElement) => {
    type(box, "symbol", "FBLG");
    const s = form(box).elements.namedItem("session") as HTMLSelectElement;
    s.value = "overnight";
    s.dispatchEvent(new Event("change", { bubbles: true }));
    btn(box, "Track price").click();
    await settle();
    return (form(box).elements.namedItem("limit_price") as HTMLInputElement).value;
  };

  it("follows Alpaca's overnight ask when Schwab's and Webull's are old", async () => {
    const calls = server(answers(() => ({ quotes: [{ symbol: "FBLG", last: 1.5, bid: 1.5, ask: 1.55, quote_time_ms: Date.now() - 2000 }] })));
    expect(await overnight(await page())).toBe("1.55");
    expect(calls.some((c) => c.path === "/api/alpaca/quotes?symbols=FBLG&overnight=true")).toBe(true);
  });

  it.each([["buy", { bid: 1.2 }], ["sell", { ask: 1.3 }]])("puts no old last trade in the box when tonight's quote has no price for a %s", async (side, one) => {
    server(answers(() => ({ quotes: [{ symbol: "FBLG", last: 1.61, day_last: true, ...one, quote_time_ms: Date.now() - 2000 }] })));
    const box = await page();
    if (side === "sell") (form(box).querySelector('input[value="sell"]') as HTMLInputElement).click();
    expect(await overnight(box)).toBe("");
  });

  it.each(["session", "symbol", "side"])("takes its own older price out of the box when the %s changes to one with no price now", async (what) => {
    let live: any = { age_s: 1, bid: 1.7, ask: 1.75 };
    let night: any = {};
    server({
      ...answers(() => ({ quotes: ["FBLG", "GMEX"].map((symbol) => ({ symbol, last: 1.2, ...night, quote_time_ms: Date.now() - 1000 })) })),
      "/api/schwab/quote": () => ({ symbol: "FBLG", realtime: true, last: 1.7, src: "schwab", ...live }),
    });
    const box = await page();
    const read = async () => {
      await new Promise((r) => setTimeout(r, 2100));
      await settle();
    };
    if (what === "side") night = { ask: 1.55 };
    if (what !== "session") live = { age_s: 6265, bid: 1.44, ask: 1.64 };
    if (what === "symbol") night = { ask: 1.55 };
    const limit = () => (form(box).elements.namedItem("limit_price") as HTMLInputElement).value;
    type(box, "symbol", "FBLG");
    const s = form(box).elements.namedItem("session") as HTMLSelectElement;
    s.value = what === "session" ? "extended" : "overnight";
    s.dispatchEvent(new Event("change", { bubbles: true }));
    btn(box, "Track price").click();
    await settle();
    expect(limit()).toBe(what === "session" ? "1.75" : "1.55");
    if (what !== "side") night = { bid: 1.2 };
    live = { age_s: 6265, bid: 1.44, ask: 1.64 };
    if (what === "session") {
      s.value = "overnight";
      s.dispatchEvent(new Event("change", { bubbles: true }));
    } else if (what === "symbol") type(box, "symbol", "GMEX");
    else (form(box).querySelector('input[value="sell"]') as HTMLInputElement).click();
    await read();
    expect(limit()).toBe("");
    expect(btn(box, `Track price: ON, no ${what === "side" ? "bid" : "ask"} now`)).toBeTruthy();
    // It fills again as soon as there is one.
    night = { bid: 1.5, ask: 1.56 };
    await read();
    expect(limit()).toBe(what === "side" ? "1.50" : "1.56");
  });

  it("puts no price in the box when no source has one from tonight", async () => {
    server(answers(() => ({ quotes: [{ symbol: "FBLG", last: 1.5, bid: 1.5, ask: 1.55, quote_time_ms: Date.now() - 17 * 3600_000 }] })));
    expect(await overnight(await page())).toBe("");
  });
});

describe("the reason no Preview can be made, in the order column", () => {
  const flat = { ...VIEW_ONE_CASH, positions: [], orders: [] };
  const opened = async () => {
    const box = document.createElement("div");
    document.body.append(box);
    await webullTicketPage(box, { compact: true });
    await settle();
    return { box, list: () => box.querySelector(".wb-own")!.textContent! };
  };
  const previewed = (calls: { path: string }[]) => calls.filter((c) => c.path === "/api/webull/preview").length;

  it("stands while a read is not whole, with nothing held or working, and goes with the next whole one", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let now: any = flat;
      const calls = server({ "/api/webull/ticket": () => now, "/api/webull/preview": { ok: true, ref: "r1", words: "BUY 1 SPY", facts: [], src: "s", account_id: "wb-cash-1" }, "/api/webull/end": { ok: true } });
      const { box, list } = await opened();
      const again = async (v: any) => {
        now = v;
        vi.advanceTimersByTime(10_000);
        await settle();
      };
      const preview = async () => {
        type(box, "symbol", "SPY");
        type(box, "qty", "1");
        type(box, "limit_price", "100");
        form(box).requestSubmit();
        await settle();
      };
      expect(list()).toBe("");
      const part = { ...flat, whole: false, problem: "balance: Webull did not answer" };
      await again(part);
      expect(list()).toContain("Webull: balance: Webull did not answer");
      await again(part);
      expect(list()).toContain("Webull: balance: Webull did not answer");
      await preview();
      expect(previewed(calls)).toBe(0);
      expect(box.textContent).toContain("Reading the account: preview again in a moment.");
      // A read that is whole can be acted on, whatever else it says: that is said once.
      await again({ ...flat, problem: "order 7: not at Webull in this account" });
      expect(list()).toBe("");
      await again(flat);
      expect(list()).toBe("");
      await preview();
      expect(previewed(calls)).toBe(1);
      box.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("a coin form says why it has no crypto account; a stock account not read does not stand there", async () => {
    const why = "Webull lists no crypto account for this key";
    const coins = { coins: [], problem: null, src: "s" };
    let now: any = { ...flat, crypto_account: null, crypto_problem: why };
    const calls = server({ "/api/webull/ticket": () => now, "/api/webull/coins": coins, "/api/webull/preview": coinPreview("wb-crypto-9") });
    const { box, list } = await opened();
    // The stock form does not need it.
    expect(list()).toBe("");
    btn(box, "CRYPTO").click();
    await settle();
    expect(list()).toContain(`Webull: ${why}`);
    const preview = async () => {
      type(box, "symbol", "BTCUSD");
      type(box, "qty", "0.0002");
      market(box);
      form(box).requestSubmit();
      await settle();
    };
    await preview();
    expect(previewed(calls)).toBe(0);
    // Named again: a stock balance not read holds no coin back.
    now = { ...flat, crypto_account: COIN_ACCT, crypto_problem: null, whole: false, problem: "balance: Webull did not answer" };
    (form(box).elements.namedItem("symbol") as HTMLInputElement).dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(list()).toBe("");
    await preview();
    expect(previewed(calls)).toBe(1);
    box.remove();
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
    server({ "/api/webull/ticket": VIEW_ONE_CASH });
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
    server({ "/api/webull/ticket": VIEW_ONE_CASH });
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
    server({ "/api/webull/ticket": VIEW_ONE_CASH });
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
    const calls = server({ "/api/webull/ticket": VIEW_ONE_CASH, "/api/webull/preview": { ok: true, ref: "p1", words: "BUY 1 SPY, LIMIT 9.50", facts: [], src: "s", account_id: "wb-cash-1" } });
    fine({ shares: 1 });
    const box = await page();
    unitTo(box, "shares");
    type(box, "symbol", "SPY");
    type(box, "qty", "1");
    type(box, "limit_price", "9.50");
    btn(box, "Preview").click();
    await settle();
    expect(calls.filter((c) => c.path.startsWith("/api/webull/preview")).length).toBe(1);
    expect(btn(box, "Send").disabled).toBe(false);
    turn(input(box, "qty"), key);
    await settle();
    expect(input(box, "qty").value).toBe("2");
    const send = btn(box, "Send");
    expect(!send || send.disabled).toBe(true);
    expect(calls.some((c) => c.method === "POST" && /\/send$/.test(c.path))).toBe(false);
  });
});
