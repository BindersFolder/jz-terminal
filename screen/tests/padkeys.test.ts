import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { setActiveBroker } from "../src/activeBroker";
import { workspace } from "../src/pages/workspace";
import { rememberLinkSymbol, setBusFactory } from "../src/windows";
import { DEFAULT_CONFIG, PAD_KEYS, handleGlobalHotkey, handlePadKey, openHotkeysModal, saveHotkeyConfig, type PadKeyId } from "../src/hotkeys";
import { alpacaTicketPage } from "../src/pages/alpacaticket";
import { webullTicketPage } from "../src/pages/webullticket";
import { aimPad, padLimit, PAD_BROKERS, PAD_NO_TICKET } from "../src/padpress";
import { orderNotices } from "../src/orderreq";
import { setServerPhase } from "../src/tradinghours";
import { fillFor, fillQuote } from "./fill";

// A pretend broker only: nothing here reaches a server.
type Broker = "webull" | "alpaca";
type Answers = Record<string, any>;

const VIEWS = {
  webull: (live: boolean) => ({
    on: true,
    live,
    cap: 500,
    accounts: [{ account_id: "wb-1", account_type: "CASH", label: "CASH · ****1111" }],
    account: { account_id: "wb-1", account_type: "CASH", label: "CASH · ****1111", buying_power: 2000, cash: 1000, src: "s" },
    positions: [{ symbol: "SPY", qty: "10", free: "4", src: "p" }],
    positions_fresh: true,
    orders: [],
    src: "x",
  }),
  alpaca: (live: boolean) => ({
    on: true,
    mode: live ? "live" : "paper",
    account: { key: "K1", buying_power: 2000, cash: 1000, blocked: false, src: "s" },
    positions: [{ symbol: "SPY", qty: "10", free: "4", src: "p" }],
    positions_fresh: true,
    orders: [],
    src: "x",
  }),
};

const base = (b: Broker, live: boolean) => `/api/${b}${live ? "/live" : ""}`;
const place = (b: Broker, live: boolean) => `${b === "webull" ? "Webull" : "Alpaca"} ${live ? "LIVE" : "paper"}`;
const sentAnswer = (b: Broker, live: boolean) => ({ ok: true, status: "sent", words: `Sent to ${place(b, live)}: accepted.`, order: `BUY 9 SPY, LIMIT 100.15, DAY, ${place(b, live)}` });

function server(b: Broker, live: boolean, extra: Answers = {}) {
  const calls: { method: string; path: string; body: any }[] = [];
  const answers: Answers = {
    [`${base(b, live)}/press`]: sentAnswer(b, live),
    [`${base(b, live)}/ticket`]: VIEWS[b](live),
    [`${base(b, live)}/trading`]: { on: true, keys: true, cap: 500, cap_default: 500, access: { state: "normal", words: "w", usable: true }, src: "x" },
    "/api/schwab/quote": { bid: 100, ask: 100.2, last: 100.1, src: "q" },
    ...extra,
  };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ method, path, body });
    const key = Object.keys(extra).find((k) => path.startsWith(k)) ?? Object.keys(answers).find((k) => path.startsWith(k));
    let v = key ? answers[key] : { error: "no such endpoint" };
    if (typeof v === "function") v = await v(body);
    const a = path.startsWith("/api/schwab/quote") ? fillQuote(v, path) : fillFor(method, path, v, body);
    return new Response(JSON.stringify(a), { status: key ? (a?.error ? 400 : 200) : 404 });
  });
  const presses = () => calls.filter((c) => c.path.endsWith("/press"));
  const orders = () => calls.filter((c) => c.method === "POST" && /\/(press|send|preview|arm)$/.test(c.path));
  return { calls, presses, orders };
}

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};

const field = (root: Element, name: string) => root.querySelector(`[name="${name}"]`) as HTMLInputElement;
const type = (root: Element, name: string, v: string) => {
  const i = field(root, name);
  i.value = v;
  i.dispatchEvent(new Event("input", { bubbles: true }));
};

async function ticket(b: Broker, live: boolean, symbol = "SPY") {
  const root = document.createElement("div");
  root.className = "qt-compact";
  document.body.append(root);
  await (b === "webull" ? webullTicketPage : alpacaTicketPage)(root, live ? { mode: "live" } : undefined);
  await settle();
  if (symbol) {
    type(root, "symbol", symbol);
    field(root, "symbol").dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
  }
  return root;
}

/** Each key as a Mac hears it from the pad: the sign it types, its code, and what is held. */
const HEARD: Record<PadKeyId, KeyboardEventInit> = {
  "pad.buy10pct": { key: "s", code: "KeyS", ctrlKey: true },
  "pad.buy25pct": { key: "b", code: "KeyB", ctrlKey: true },
  "pad.buy50pct": { key: "n", code: "KeyN", ctrlKey: true },
  "pad.buy75pct": { key: "z", code: "KeyZ", ctrlKey: true },
  "pad.buy100pct": { key: "h", code: "KeyH", ctrlKey: true },
  "pad.buy10": { key: "!", code: "Digit1", shiftKey: true },
  "pad.buy25": { key: "#", code: "Digit3", shiftKey: true },
  "pad.buy50": { key: "$", code: "Digit4", shiftKey: true },
  "pad.buy100": { key: "^", code: "Digit6", shiftKey: true },
  "pad.buy500": { key: "&", code: "Digit7", shiftKey: true },
  "pad.buy1000": { key: "*", code: "Digit8", shiftKey: true },
  "pad.sell10pct": { key: "o", code: "KeyO", ctrlKey: true },
  "pad.sell25pct": { key: "S", code: "KeyS", shiftKey: true },
  "pad.sell50pct": { key: "F", code: "KeyF", shiftKey: true },
  "pad.sell75pct": { key: "1", code: "Digit1", ctrlKey: true },
  "pad.sell100pct": { key: "(", code: "Digit9", shiftKey: true },
};
/** What each key is on Jeszie's pad, written out apart from the code's own list. */
const ASKED: Record<PadKeyId, object> = {
  "pad.buy10pct": { side: "buy", percent: "10", over: 0.05 },
  "pad.buy25pct": { side: "buy", percent: "25", over: 0.05 },
  "pad.buy50pct": { side: "buy", percent: "50", over: 0.05 },
  "pad.buy75pct": { side: "buy", percent: "75", over: 0.05 },
  "pad.buy100pct": { side: "buy", percent: "100", over: 0.02 },
  "pad.buy10": { side: "buy", qty: "10", over: 0.05 },
  "pad.buy25": { side: "buy", qty: "25", over: 0.05 },
  "pad.buy50": { side: "buy", qty: "50", over: 0.05 },
  "pad.buy100": { side: "buy", qty: "100", over: 0.05 },
  "pad.buy500": { side: "buy", qty: "500", over: 0.07 },
  "pad.buy1000": { side: "buy", qty: "1000", over: 0.05 },
  "pad.sell10pct": { side: "sell", percent: "10" },
  "pad.sell25pct": { side: "sell", percent: "25" },
  "pad.sell50pct": { side: "sell", percent: "50" },
  "pad.sell75pct": { side: "sell", percent: "75" },
  "pad.sell100pct": { side: "sell", percent: "100" },
};
const IDS = Object.keys(HEARD) as PadKeyId[];

const down = (init: KeyboardEventInit, at: Element = (document.activeElement ?? document.body)) => {
  const e = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  at.dispatchEvent(e);
  return e;
};
const press = (id: PadKeyId, more: KeyboardEventInit = {}) => down({ ...HEARD[id], ...more });
const said = () => orderNotices()?.textContent ?? "";

beforeEach(() => {
  localStorage.clear();
  setServerPhase("rth");
  aimPad(document.createElement("div"));
  window.addEventListener("keydown", handlePadKey, true);
  window.addEventListener("keydown", handleGlobalHotkey);
});
afterEach(async () => {
  await settle();
  window.removeEventListener("keydown", handlePadKey, true);
  window.removeEventListener("keydown", handleGlobalHotkey);
  setServerPhase(null);
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  history.replaceState(null, "", "/");
  localStorage.clear();
});

describe("one press of a pad key is the whole order", () => {
  for (const b of ["webull", "alpaca"] as const)
    for (const live of [false, true])
      it(`${place(b, live)}: each of the 16 keys sends its own order once, with no Preview and no Send`, async () => {
        const s = server(b, live);
        await ticket(b, live);
        expect(IDS.length).toBe(16);
        for (const id of IDS) {
          const n = s.presses().length;
          const e = press(id);
          expect(e.defaultPrevented, id).toBe(true);
          await settle();
          expect(s.presses().length, id).toBe(n + 1);
          const c = s.presses()[n];
          expect(c.path, id).toBe(`${base(b, live)}/press`);
          const { limit_price, press_id, ...rest } = c.body;
          expect(press_id, id).toBeTruthy();
          expect(rest, id).toEqual({ symbol: "SPY", ...ASKED[id], ...(b === "webull" ? { account_id: "wb-1" } : { account_key: "K1" }) });
          if (limit_price !== undefined) expect(limit_price, id).toMatch(/^\d+\.\d\d$/);
        }
        expect(s.orders().every((c) => c.path.endsWith("/press"))).toBe(true);
        expect(new Set(s.presses().map((c) => c.body.press_id)).size).toBe(16);
      });

  it("goes in the same moment: the order is on its way before the key's own event is over", async () => {
    const s = server("webull", true);
    await ticket("webull", true);
    press("pad.buy100");
    await Promise.resolve();
    expect(s.presses().length).toBe(1);
  });

  it("shows the order as it went and the broker's answer on the ticket", async () => {
    server("webull", true);
    const root = await ticket("webull", true);
    press("pad.buy25pct");
    await settle();
    expect(root.textContent).toContain("BUY 9 SPY, LIMIT 100.15, DAY, Webull LIVE");
    expect(root.textContent).toContain("Sent to Webull LIVE: accepted.");
  });

  it("a refusal is said on the ticket, and the next press goes", async () => {
    const s = server("webull", true, { "/api/webull/live/press": { error: "Over what is free to sell. Nothing was sent.", not_sent: true } });
    const root = await ticket("webull", true);
    press("pad.sell100pct");
    await settle();
    expect(root.textContent).toContain("Over what is free to sell. Nothing was sent.");
    press("pad.sell50pct");
    await settle();
    expect(s.presses().length).toBe(2);
  });

  it("an answer that cannot be read is said to be unclear, never that nothing went", async () => {
    server("webull", true, { "/api/webull/live/press": { odd: 1 } });
    const root = await ticket("webull", true);
    press("pad.buy100");
    await settle();
    expect(root.textContent).not.toContain("Nothing was sent");
    expect(said()).toContain("SPY");
  });

  it("the session is the one of now", async () => {
    const s = server("webull", true);
    await ticket("webull", true);
    setServerPhase("post");
    press("pad.buy10");
    await settle();
    expect(s.presses()[0].body.session).toBe("extended");
  });

  it("goes also where the keyboard says the digit and not the sign", async () => {
    const s = server("webull", false);
    await ticket("webull", false);
    down({ key: "4", code: "Digit4", shiftKey: true });
    await settle();
    expect(s.presses().map((c) => c.body.qty)).toEqual(["50"]);
  });
});

describe("a press waits for nothing", () => {
  const never = () => new Promise(() => {});
  for (const b of ["webull", "alpaca"] as const) {
    it(`${b}: quick presses all go at once, in order, each its own order, and each answer is shown`, async () => {
      const done: ((v: any) => void)[] = [];
      const s = server(b, true, { [`${base(b, true)}/press`]: () => new Promise((r) => done.push(r)) });
      const root = await ticket(b, true);
      press("pad.buy100");
      press("pad.buy100");
      press("pad.sell50pct");
      await Promise.resolve();
      expect(s.presses().map((c) => [c.body.side, c.body.qty ?? c.body.percent])).toEqual([["buy", "100"], ["buy", "100"], ["sell", "50"]]);
      await settle();
      ["BUY one", "BUY two", "SELL three"].forEach((order, i) => done[i]({ ...sentAnswer(b, true), order }));
      await settle();
      for (const order of ["BUY one", "BUY two", "SELL three"]) expect(root.textContent + said()).toContain(order);
      expect(s.presses().length).toBe(3);
    });

    it(`${b}: a press after a first answer does not wait for the ticket's new look`, async () => {
      let hang = false;
      const s = server(b, true, { [`${base(b, true)}/ticket`]: () => (hang ? never() : VIEWS[b](true)) });
      await ticket(b, true);
      hang = true;
      press("pad.buy100");
      await settle();
      press("pad.sell50pct");
      await Promise.resolve();
      expect(s.presses().map((c) => c.body.side)).toEqual(["buy", "sell"]);
    });

    it(`${b}: a price gone old here holds nothing back: the server has its own`, async () => {
      let hang = false;
      const s = server(b, true, { "/api/schwab/quote": () => (hang ? never() : { bid: 100, ask: 100.2, last: 100.1, src: "q" }) });
      await ticket(b, true);
      hang = true;
      vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 10_000 });
      try {
        press("pad.buy100");
        await Promise.resolve();
        expect(s.presses().length).toBe(1);
        expect(s.presses()[0].body).not.toHaveProperty("limit_price");
        press("pad.sell100pct");
        await Promise.resolve();
        expect(s.presses().length).toBe(2);
      } finally {
        vi.useRealTimers();
      }
    });

    it(`${b}: with no price at the server either, one is read and the order goes once`, async () => {
      let priced = false;
      const s = server(b, true, {
        "/api/schwab/quote": () => (priced ? { bid: 100, ask: 100.2, last: 100.1, src: "q" } : { problem: "no quote" }),
        [`${base(b, true)}/press`]: (body: any) => {
          priced = true;
          return body.limit_price ? sentAnswer(b, true) : { error: "No live price for SPY right now. Nothing was sent.", not_sent: true };
        },
      });
      const root = await ticket(b, true);
      press("pad.buy100");
      await settle();
      expect(s.presses().map((c) => c.body.limit_price)).toEqual([undefined, "100.15"]);
      expect(new Set(s.presses().map((c) => c.body.press_id)).size).toBe(2);
      expect(root.textContent).toContain("accepted");
    });
  }

  it("a Preview still held on the ticket is ended by the press itself, before its shares are counted", async () => {
    const s = server("webull", true, {
      "/api/webull/live/preview": { ok: true, live: true, ref: "held-1", words: "BUY 4 SPY, LIMIT 101, DAY, Webull LIVE", facts: [], src: "s", account_id: "wb-1" },
      "/api/webull/live/end": () => never(),
    });
    const root = await ticket("webull", true);
    type(root, "qty", "4");
    type(root, "limit_price", "101");
    ([...root.querySelectorAll("button")].find((b) => /^preview/i.test(b.textContent ?? "")) as HTMLButtonElement).click();
    await settle();
    press("pad.sell50pct");
    await Promise.resolve();
    expect(s.presses().length).toBe(1);
    expect(s.presses()[0].body.ends).toBe("held-1");
    press("pad.sell50pct");
    await Promise.resolve();
    expect(s.presses()[1].body).not.toHaveProperty("ends");
  });

  it("any other refusal is not tried again", async () => {
    const s = server("webull", true, { "/api/schwab/quote": { problem: "no quote" }, "/api/webull/live/press": { error: "Over what is free to sell. Nothing was sent.", not_sent: true } });
    await ticket("webull", true);
    press("pad.sell100pct");
    await settle();
    expect(s.presses().length).toBe(1);
  });

  it("an answer that comes after the ticket went to another stock is still said", async () => {
    let done!: (v: any) => void;
    server("webull", true, { "/api/webull/live/press": () => new Promise((r) => (done = r)) });
    const root = await ticket("webull", true);
    press("pad.buy100");
    await settle();
    type(root, "symbol", "QQQ");
    field(root, "symbol").dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    done({ ...sentAnswer("webull", true), order: "BUY 100 SPY" });
    await settle();
    expect(said()).toContain("BUY 100 SPY");
  });
});

describe("hot keys saved before the pad keys were added", () => {
  it("all 16 keys work beside the dial keys kept in this browser", async () => {
    const bindings = Object.fromEntries(Object.entries(DEFAULT_CONFIG.bindings).filter(([id]) => !id.startsWith("pad.")));
    const old = { ...bindings, "trade.sell50": "Shift+Alt+5", "trade.sell100": "Shift+Alt+0", "trade.priceUp": "Shift+Alt+ArrowUp", "trade.priceDown": "Shift+Alt+ArrowDown", "trade.sizeUp": "ArrowUp", "trade.sizeDown": "ArrowDown" };
    localStorage.setItem("jz.hotkeys.v1", JSON.stringify({ enabled: true, bindings: old, steps: { ...DEFAULT_CONFIG.steps, shares: 1 } }));
    const s = server("webull", true);
    await ticket("webull", true);
    for (const id of IDS) press(id);
    await settle();
    expect(s.presses().map((c) => { const { symbol: _s, account_id: _a, limit_price: _l, press_id: _p, ...rest } = c.body; return rest; })).toEqual(IDS.map((id) => ASKED[id]));
  });
});

describe("a pad key never sends by accident", () => {
  it("a key held down is one press", async () => {
    const s = server("webull", true);
    await ticket("webull", true);
    press("pad.buy100");
    for (let i = 0; i < 5; i++) expect(press("pad.buy100", { repeat: true }).defaultPrevented).toBe(true);
    await settle();
    press("pad.buy100", { repeat: true });
    await settle();
    expect(s.presses().length).toBe(1);
  });

  it("typing in any box that is not a ticket's sends nothing, and the letters go in the box", async () => {
    const s = server("webull", true);
    await ticket("webull", true);
    for (const make of [() => document.createElement("input"), () => document.createElement("textarea")]) {
      const box = make();
      document.body.append(box);
      box.focus();
      for (const id of IDS) {
        const e = press(id);
        if (HEARD[id].shiftKey) expect(e.defaultPrevented, id).toBe(false);
      }
      box.remove();
    }
    const words = document.createElement("div");
    words.setAttribute("contenteditable", "true");
    words.tabIndex = 0;
    Object.defineProperty(words, "isContentEditable", { value: true });
    document.body.append(words);
    words.focus();
    for (const id of IDS) press(id);
    await settle();
    expect(s.orders()).toEqual([]);
  });

  it("in the ticket's own boxes: a stock's letters are typed, everything else goes", async () => {
    const s = server("webull", true);
    const root = await ticket("webull", true);
    field(root, "symbol").focus();
    expect(press("pad.sell25pct").defaultPrevented).toBe(false);
    expect(press("pad.sell50pct").defaultPrevented).toBe(false);
    await settle();
    expect(s.presses()).toEqual([]);
    press("pad.buy50");
    await settle();
    field(root, "qty").focus();
    press("pad.sell50pct");
    await settle();
    press("pad.buy75pct");
    await settle();
    expect(s.presses().map((c) => [c.body.side, c.body.qty ?? c.body.percent])).toEqual([["buy", "50"], ["sell", "50"], ["buy", "75"]]);
  });

  it("a stock being typed is not bought by its first letters, and neither is the one before it", async () => {
    const s = server("webull", true);
    const root = await ticket("webull", true);
    field(root, "symbol").focus();
    for (const typed of ["TS", "TSL"]) {
      type(root, "symbol", typed);
      press("pad.buy50");
      await settle();
    }
    expect(s.presses()).toEqual([]);
    expect(root.textContent + said()).toContain("Nothing was sent");
  });

  it("with the HOTKEYS window open the keys are only shown", async () => {
    const s = server("webull", true);
    await ticket("webull", true);
    openHotkeysModal();
    expect(document.querySelector("[aria-label=\"Hotkeys & Macro Pad Studio\"]")).not.toBeNull();
    for (const id of IDS) press(id);
    await settle();
    expect(s.orders()).toEqual([]);
    expect(document.body.textContent).toContain("ONE PRESS SENDS THE ORDER");
    for (const id of IDS) expect(document.body.textContent).toContain(PAD_KEYS[id].label);
    [...document.querySelectorAll("[role=dialog] button")].forEach((b) => b.textContent === "Done" && (b as HTMLButtonElement).click());
    press("pad.buy100");
    await settle();
    expect(s.presses().length).toBe(1);
  });

  it("hot keys switched off send nothing", async () => {
    const s = server("webull", true);
    await ticket("webull", true);
    saveHotkeyConfig({ ...structuredClone(DEFAULT_CONFIG), enabled: false });
    for (const id of IDS) press(id);
    await settle();
    expect(s.orders()).toEqual([]);
  });

  it("the plain letters, digits and Mac shortcuts beside them send nothing", async () => {
    const s = server("webull", true);
    await ticket("webull", true);
    for (const id of IDS) {
      const { ctrlKey: _c, shiftKey: _s, ...bare } = HEARD[id];
      down({ ...bare, key: String(bare.key).toLowerCase() });
      down({ ...HEARD[id], metaKey: true });
      down({ ...HEARD[id], altKey: true });
      down({ ...HEARD[id], ctrlKey: true, shiftKey: true });
    }
    await settle();
    expect(s.orders()).toEqual([]);
  });

  it("no ticket, or another broker's: a line says why", async () => {
    const s = server("webull", true);
    press("pad.buy100");
    await settle();
    expect(said()).toContain(PAD_NO_TICKET);
    const other = document.createElement("div");
    other.className = "qt-compact";
    other.append(document.createElement("form"));
    document.body.append(other);
    press("pad.buy100");
    await settle();
    expect(said()).toContain(PAD_BROKERS);
    expect(s.orders()).toEqual([]);
  });

  it("a ticket with no stock, and one whose account is not read, send nothing", async () => {
    let s = server("webull", true);
    let root = await ticket("webull", true, "");
    type(root, "symbol", "");
    press("pad.buy100");
    await settle();
    expect(s.orders()).toEqual([]);
    root.remove();
    s = server("webull", true, { "/api/webull/live/ticket": { error: "down" } });
    root = await ticket("webull", true);
    press("pad.buy100");
    await settle();
    expect(s.orders()).toEqual([]);
  });
});

describe("with several tickets open", () => {
  it("a press goes to the one tapped last, and to none before that", async () => {
    const s = server("webull", true);
    const a = await ticket("webull", true, "SPY");
    const b = await ticket("webull", true, "QQQ");
    (document.activeElement as HTMLElement | null)?.blur?.();
    press("pad.buy10");
    await settle();
    expect(s.presses()).toEqual([]);
    expect(said()).toContain(PAD_NO_TICKET);
    aimPad(b);
    expect([a, b].map((t) => t.classList.contains("pad-aim"))).toEqual([false, true]);
    press("pad.buy10");
    await settle();
    aimPad(a);
    press("pad.buy10");
    await settle();
    expect(s.presses().map((c) => c.body.symbol)).toEqual(["QQQ", "SPY"]);
  });

  it("the stock tapped last wins over a box left with the keyboard in another ticket, and a stock with no ticket gets none", async () => {
    const s = server("webull", true);
    const a = await ticket("webull", true, "SPY");
    const b = await ticket("webull", true, "QQQ");
    aimPad(b);
    field(a, "qty").focus();
    press("pad.buy10");
    await settle();
    aimPad("none");
    press("pad.buy10");
    await settle();
    expect(s.presses().map((c) => c.body.symbol)).toEqual(["QQQ"]);
  });
});

describe("the page's own limit", () => {
  const buy = { side: "buy" as const, over: 0.05 };
  const sell = { side: "sell" as const };
  it("a buy is a little over the last trade, a sale at the bid", () => {
    expect(padLimit({ bid: 100, ask: 100.2, last: 100.1 }, buy)).toBe("100.15");
    expect(padLimit({ bid: 100, ask: 100.2, last: 99 }, buy)).toBe("100.05");
    expect(padLimit({ bid: 100, ask: 100.2, last: 104 }, buy)).toBe("100.25");
    expect(padLimit({ bid: 100, ask: 100.2, last: 100.1 }, sell)).toBe("100.00");
    expect(padLimit({ bid: 0.5123, ask: 0.52, last: 0.515 }, sell)).toBe("0.5123");
    expect(padLimit({ bid: 1, ask: 200, last: 100 }, sell)).toBe("90.00");
    expect(padLimit({ bid: 0, ask: 0, last: 0 }, buy)).toBeNull();
    expect(padLimit(null, sell)).toBeNull();
  });
});

describe("on the Day trade page, three stocks side by side", () => {
  it("a tap on a stock: its chart, its Level 2 or its ticket: the press goes to that stock and no other", async () => {
    history.replaceState(null, "", "/daytrade?layout=DAY%20TRADE");
    const stocks = { "2": "AAA", "3": "BBB", "4": "CCC" } as const;
    for (const [link, sym] of Object.entries(stocks)) rememberLinkSymbol(link, sym);
    setBusFactory(() => ({ post: () => {}, on: () => () => {} }));
    setActiveBroker("webull", { syncChart: false });
    const s = server("webull", false, { "/api/webull/live/trading": { on: false, keys: true, cap: 500 } });
    const root = document.createElement("div");
    document.body.append(root);
    await workspace(root);
    await settle();
    await settle();
    const tickets = [...root.querySelectorAll(".qt-compact")];
    expect(tickets.length).toBe(3);
    expect(tickets.map((t) => field(t, "symbol").value)).toEqual(["AAA", "BBB", "CCC"]);
    const areas = [...root.querySelectorAll<HTMLElement>("[data-area]")];
    const tap = (el: Element) => el.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
    const ofPanel = (sel: string) => areas.filter((a) => a.querySelector(sel) || a.matches(sel));
    const charts = ofPanel(".cv-body");
    const books = areas.filter((a) => !charts.includes(a) && !a.querySelector(".qt-compact"));
    expect([charts.length, books.length]).toEqual([3, 6]);
    press("pad.buy10");
    await settle();
    expect(s.presses()).toEqual([]);
    for (const at of [charts[1], tickets[2], charts[0], charts[2], books[0], books[5], tickets[1]]) {
      tap(at);
      press("pad.buy10");
      await settle();
    }
    expect(s.presses().map((c) => c.body.symbol)).toEqual(["BBB", "CCC", "AAA", "CCC", "AAA", "CCC", "BBB"]);
    expect(tickets.map((t) => t.classList.contains("pad-aim"))).toEqual([false, true, false]);
  });
});
