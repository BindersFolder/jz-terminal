import { afterEach, describe, expect, it, vi } from "vitest";
import { oneTicket, oldTicketPath, bandWords, brokerOf, modeHeld, MODE_UNKNOWN, FLIP_STARTED } from "../src/pages/oneticket";
import { NO_PREVIEW_MODE } from "../src/ibkrticket";
import { PAGES } from "../src/nav";
import { setBusFactory } from "../src/windows";
import { styles, wins } from "./csswins";
import { fillView } from "./fill";

const PREVIEW = { passed: true, order_ref: "me-20261203-GLDM-BUY", value: 95.4, est_price: 31.8, price_src: "your limit price", est_cost: 1, est_cost_src: "c", broker: { status: "PreSubmitted", commission: 1, initial_margin_change: 0, warning: null, notices: [], src: "w" }, notices: [], book: { cash: 5000, held: 0, reduces: false, closes: false, src: "b" }, mode: "paper" };

function server(answers: Record<string, any>) {
  const calls: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    calls.push({ method, path, body: init.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(answers).find((k) => path.startsWith(k));
    const v = key ? answers[key] : path.startsWith("/api/ticket/drafts") ? { drafts: [] } : { error: "no such endpoint" };
    const a = typeof v === "function" ? v() : v;
    if (a && a.__status) return new Response(JSON.stringify(a.body), { status: a.__status });
    return new Response(JSON.stringify(a), { status: key || path.startsWith("/api/ticket/drafts") ? 200 : 404 });
  });
  return calls;
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function mount(url: string) {
  history.replaceState(null, "", url);
  const root = document.createElement("div");
  document.body.append(root);
  await oneTicket(root);
  await settle();
  return root;
}

const frame = (root: HTMLElement) => root.querySelector(".ot") as HTMLElement;
const words = (root: HTMLElement) => (root.querySelector(".ot-words") as HTMLElement).textContent;
const pickBtn = (root: HTMLElement, name: string) => [...root.querySelectorAll(".ot-pick button")].find((b) => b.textContent === name) as HTMLButtonElement;

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  localStorage.clear();
});

describe("the one ticket", () => {
  it("picks the brokers in the account strip's order, KALSHI last; ALPACA and WEBULL are greyed text while their switches are off, not buttons", async () => {
    server({
      "/api/live": { modes: { me: { mode: "paper", src: "made-up mode row" } }, login_set: false },
      "/api/alpaca/trading": { on: false, src: "x" },
      "/api/webull/trading": { on: false, src: "x" },
    });
    const root = await mount("/ticket?broker=ibkr");
    expect([...root.querySelectorAll(".ot-pick button")].map((b) => b.textContent)).toEqual(["SCHWAB", "IBKR", "KALSHI"]);
    expect([...root.querySelectorAll(".ot-coming")].map((s) => s.textContent)).toEqual(["WEBULL · switch on in Setup", "ALPACA · switch on in Setup"]);
    expect([...root.querySelector(".ot-pick")!.children].map((b) => b.textContent!.split(" ")[0])).toEqual(["WEBULL", "ALPACA", "SCHWAB", "IBKR", "KALSHI"]);
    expect(pickBtn(root, "IBKR").getAttribute("aria-pressed")).toBe("true");
    expect([...root.querySelectorAll(".ot-tabs button")].map((b) => b.textContent)).toEqual(["Stock", "Option"]);
    expect(root.querySelector("form.ticket")).not.toBeNull();
  });

  it("defaults to Webull (or last trading broker) unless named in query", () => {
    expect(brokerOf(new URLSearchParams("symbol=SPY"))).toBe("webull");
    expect(brokerOf(new URLSearchParams("broker=schwab"))).toBe("schwab");
    expect(brokerOf(new URLSearchParams("broker=alpaca"))).toBe("alpaca");
    expect(brokerOf(new URLSearchParams("broker=webull"))).toBe("webull");
    expect(brokerOf(new URLSearchParams("broker=ibkr"))).toBe("ibkr");
    expect(brokerOf(new URLSearchParams("broker=unknown"))).toBe("webull");
    localStorage.setItem("station.activeBroker", "ibkr");
    expect(brokerOf(new URLSearchParams("symbol=SPY"))).toBe("ibkr");
    expect(brokerOf(new URLSearchParams("broker=unknown"))).toBe("ibkr");
    localStorage.clear();
  });

  it("the colour follows the mode: IBKR paper is calm, IBKR live is red with REAL MONEY", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper", src: "made-up mode row" } }, login_set: false } });
    let root = await mount("/ticket?broker=ibkr");
    expect(words(root)).toBe("IBKR · PAPER");
    expect(frame(root).classList.contains("ot-live")).toBe(false);
    expect(root.querySelector('.ot-flip a[href="/strategies"]')?.textContent).toBe("LIVE");
    document.body.replaceChildren();
    server({ "/api/live": { modes: { me: { mode: "live", src: "made-up mode row" } }, login_set: true } });
    root = await mount("/ticket?broker=ibkr");
    expect(words(root)).toBe("IBKR · LIVE · REAL MONEY");
    expect(frame(root).classList.contains("ot-live")).toBe(true);
    const css = await styles();
    const live = [...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE")!;
    expect([wins(css, live, "background"), wins(css, live, "color"), wins(css, live, "box-shadow")]).toEqual(["var(--red-solid)", "var(--white)", "none"]);
  });

  it("IBKR's flip is the Strategies switch for the me book, its CONFIRM naming the broker", async () => {
    const calls = server({
      "/api/live": { modes: { me: { mode: "paper", src: "made-up mode row" } }, login_set: true },
      "/api/strategies/mode": { saved: false, confirm: "c1", preview: ["made-up: what happens"], src: "made-up" },
    });
    const root = await mount("/ticket?broker=ibkr");
    const live = [...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement;
    live.click();
    await settle();
    expect(calls.find((c) => c.path === "/api/strategies/mode")!.body).toEqual({ strategy: "me", mode: "live" });
    expect([...root.querySelectorAll(".ot-flip button")].some((b) => b.textContent === "CONFIRM IBKR LIVE")).toBe(true);
    expect(calls.filter((c) => c.path === "/api/strategies/mode").length).toBe(1);
  });

  it("Kalshi: DEMO calm, LIVE red, its ticket a button to its page, its site changed on Setup", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper" } } }, "/api/kalshi/site": { site: "demo", src: "made-up site" } });
    let root = await mount("/ticket?broker=kalshi");
    expect(words(root)).toBe("KALSHI · DEMO");
    expect(frame(root).classList.contains("ot-live")).toBe(false);
    expect(root.querySelector('.ot-body a[href="/kalshi"]')?.textContent).toBe("Open Kalshi ticket");
    expect(root.querySelector('.ot-flip a[href="/setup?tab=brokers"]')).not.toBeNull();
    document.body.replaceChildren();
    server({ "/api/kalshi/site": { site: "live", src: "made-up site" } });
    root = await mount("/ticket?broker=kalshi");
    expect(words(root)).toBe("KALSHI · LIVE · REAL MONEY");
    expect(frame(root).classList.contains("ot-live")).toBe(true);
  });

  it("Schwab is real money only: red, and its flip fixed", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper" } } }, "/api/schwab": { signed_in: false, problem: "made-up: signed out" } });
    const root = await mount("/ticket?broker=ibkr");
    pickBtn(root, "SCHWAB").click();
    await settle();
    expect(location.search).toContain("broker=schwab");
    expect(words(root)).toBe("SCHWAB · LIVE · REAL MONEY");
    expect(frame(root).classList.contains("ot-live")).toBe(true);
    expect(root.querySelector(".ot-flip")!.textContent).toContain("Schwab has no paper");
    expect(wins(await styles(), root.querySelector(".ot-flip .ot-fixed")!, "background")).toBe("var(--red-solid)");
    expect(root.querySelector(".ot-tabs button")).toBeNull();
  });

  it("a mode that cannot be read says mode unknown, and Send stays off after a Preview that passed", async () => {
    const calls = server({ "/api/live": { __status: 500, body: { error: "made-up: no answer" } }, "/api/ticket/preview": PREVIEW });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    expect(words(root)).toBe("IBKR · mode unknown");
    expect(frame(root).classList.contains("ot-unknown")).toBe(true);
    const form = root.querySelector("form.ticket") as HTMLFormElement;
    (form.elements.namedItem("shares") as HTMLInputElement).value = "3";
    form.dispatchEvent(new Event("submit"));
    await settle();
    expect(calls.some((c) => c.path === "/api/ticket/preview")).toBe(true);
    const send = [...form.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
    expect(send.disabled).toBe(true);
    expect(root.textContent).toContain(MODE_UNKNOWN);
  });

  it("with the mode read, the same Preview lights Send", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/ticket/preview": PREVIEW });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = root.querySelector("form.ticket") as HTMLFormElement;
    (form.elements.namedItem("shares") as HTMLInputElement).value = "3";
    form.dispatchEvent(new Event("submit"));
    await settle();
    const send = [...form.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
    expect(send.disabled).toBe(false);
  });

  it("the band's words", () => {
    expect(bandWords("IBKR", { state: "reading" })).toBe("IBKR · …");
    expect(bandWords("KALSHI", { state: "unknown" })).toBe("KALSHI · mode unknown");
    expect(bandWords("KALSHI", { state: "known", live: false, word: "DEMO" })).toBe("KALSHI · DEMO");
    expect(bandWords("SCHWAB", { state: "known", live: true, word: "LIVE" })).toBe("SCHWAB · LIVE · REAL MONEY");
  });
});

describe("the old ticket addresses", () => {
  it("open the one ticket with that broker or tab, the rest of the address kept", () => {
    expect(oldTicketPath("/schwab-ticket", "?symbol=GLDM&side=SELL")).toBe("/ticket?broker=schwab&symbol=GLDM&side=SELL");
    expect(oldTicketPath("/option-ticket", "?symbol=SPY&w=1")).toBe("/ticket?broker=ibkr&tab=option&symbol=SPY&w=1");
    expect(oldTicketPath("/schwab-ticket", "")).toBe("/ticket?broker=schwab");
    expect(oldTicketPath("/ticket", "?symbol=SPY")).toBeNull();
  });
  it("the nav has one ticket", () => {
    expect(PAGES.map((p) => p.path)).not.toContain("/schwab-ticket");
    expect(PAGES.map((p) => p.path)).not.toContain("/option-ticket");
    expect(PAGES.map((p) => p.path)).toContain("/ticket");
  });
});

describe("the form's layout", () => {
  const est = (root: HTMLElement) => (root.querySelector(".ot-est") as HTMLElement).textContent ?? "";
  const acct = (live: boolean) => () => fillView("alpaca", { on: true, mode: live ? "live" : "paper", cap: 500, positions_fresh: true, account: { key: "k", masked: live ? "…001" : "…042", buying_power: 1000, cash: 1000, blocked: false, src: "a" }, positions: [], orders: [] });
  const ON = {
    "/api/live": { modes: { me: { mode: "paper", src: "m" } } },
    "/api/alpaca/trading": { on: true, src: "a" },
    "/api/alpaca/live/trading": { on: true, keys: true, cap: 500, src: "a" },
    "/api/alpaca/ticket": acct(false),
    "/api/alpaca/live/ticket": acct(true),
    "/api/webull/trading": { on: true, src: "w" },
    "/api/webull/live/trading": { on: false, src: "w" },
  };

  it.each([
    ["webull", ["STOCK", "CRYPTO", "Preview", "Send"]],
    ["alpaca", ["STOCK", "CRYPTO", "Preview", "Send"]],
    ["schwab", ["?", "Preview", "Confirm at SCHWAB"]],
    ["ibkr", ["Stock", "Option", "?", "Preview", "Send (paper)"]],
  ])("%s: Preview and Send end the form's first row, and its answer and orders are beside the form, not in it", async (b, row) => {
    server(ON);
    const root = await mount(`/ticket?broker=${b}&symbol=SPY`);
    const form = root.querySelector("form.ticket") as HTMLFormElement;
    const top = form.firstElementChild as HTMLElement;
    expect([top.className, top.lastElementChild!.className]).toEqual(["ticket-top", "actions"]);
    expect([...top.querySelectorAll("button")].map((x) => x.textContent)).toEqual(row);
    expect(form.querySelector(".ot-est, .ap-preview, .wb-preview, .sw-confirm-says, .note.bad")).toBeNull();
    expect(form.nextElementSibling!.className).toBe("ot-est");
  });

  it("the band names the account that is read, and none while another is on its way", async () => {
    server({ ...ON, "/api/alpaca/live/ticket": { error: "not read" } });
    const root = await mount("/ticket?broker=alpaca&symbol=SPY");
    const says = () => root.querySelector(".ot-name")!.textContent;
    expect(says()).toBe("ALPACA · PAPER · …042");
    ([...root.querySelectorAll(".ot-flip button")].find((x) => x.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    expect(says()).toBe("ALPACA · LIVE · REAL MONEY");
  });

  it("IBKR: a big BUY | SELL, quick sizes that only fill the box, shares or $, and the estimate", async () => {
    const calls = server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/ticket/preview": PREVIEW });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = root.querySelector("form.ticket") as HTMLFormElement;
    expect(form.querySelector(".ot-sides")).not.toBeNull();
    const shares = form.elements.namedItem("shares") as HTMLInputElement;
    const quick = (words: string) => [...form.querySelectorAll(".ot-quick button")].find((b) => b.textContent === words) as HTMLButtonElement;
    quick("10").click();
    expect(shares.value).toBe("10");
    expect(calls.some((c) => c.method === "POST")).toBe(false);
    (form.querySelector('button[data-unit="dollars"]') as HTMLButtonElement).click();
    expect((shares.closest("label") as HTMLElement).hidden).toBe(true);
    expect([...form.querySelectorAll(".ot-quick button")].map((b) => b.textContent)).toEqual(["$50", "$100", "$500", "$1000"]);
    (form.querySelector('button[data-unit="shares"]') as HTMLButtonElement).click();
    const type = form.elements.namedItem("order_type") as HTMLSelectElement;
    type.value = "limit";
    type.dispatchEvent(new Event("change"));
    const lim = form.elements.namedItem("limit_price") as HTMLInputElement;
    lim.value = "2.5";
    lim.dispatchEvent(new Event("input", { bubbles: true }));
    expect(est(root)).toContain("Est. amount$25.00");
    expect(est(root)).not.toContain("Book cash");
    form.dispatchEvent(new Event("submit"));
    await settle();
    expect(est(root)).toContain("Book cash$5,000.00");
    expect(est(root)).toContain("Max shares2000");
  });

  it("Schwab: the same toggle and quick shares; amount, buying power and max shares from the page's own read", async () => {
    const view = {
      signed_in: true,
      accounts: [{ key: "a1", masked: "…222" }],
      account: { key: "a1", masked: "…222", cash: 10000, buying_power: 10000 },
      positions: [],
      working: [],
      today: [],
      drafts: [],
      src: { positions: "made-up positions", orders: "made-up orders", quote: "made-up quote" },
      instrument: { symbol: "SPY", shown: "SPY", held: { long: 3, short: 0, working_sell: 0, free: 3 }, quote: { bid: 399, ask: 400, last: 399.5 } },
    };
    localStorage.setItem("schwab.account", "a1");
    server({ "/api/live": { modes: { me: { mode: "paper" } } }, "/api/schwab/ticket": view, "/api/schwab": view });
    const root = await mount("/ticket?broker=schwab&symbol=SPY");
    const form = root.querySelector("form.sw-form") as HTMLFormElement;
    expect(form.querySelector(".ot-sides")).not.toBeNull();
    const qty = form.elements.namedItem("quantity") as HTMLInputElement;
    ([...form.querySelectorAll(".ot-quick button")].find((b) => b.textContent === "50") as HTMLButtonElement).click();
    expect(qty.value).toBe("50");
    expect(est(root)).toContain("Buying power$10,000.00");
    const type = form.elements.namedItem("order_type") as HTMLSelectElement;
    type.value = "MARKET";
    form.dispatchEvent(new Event("input"));
    expect(est(root)).toContain("Est. amountabout $20,000.00");
    expect(est(root)).toContain("Max shares25");
    (form.querySelector('input[value="SELL"]') as HTMLInputElement).checked = true;
    form.dispatchEvent(new Event("input"));
    expect(est(root)).toContain("Max shares3");
  });
});

describe("your own orders on the IBKR Stock tab", () => {
  const W = { books: [{ strategy: "me", mode: "paper", src: "table books, row strategy=me mode=paper", working: [{ id: 7, order_ref: "me-20261203-GLDM-BUY", side: "BUY", symbol: "GLDM", shares: 3, order_type: "limit", limit_price: 31.8, status: "working", src: "table orders, row id=7" }] }] };

  it("follow the broker and mode read, Cancel first in each row", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/workspace": W });
    const root = await mount("/ticket?broker=ibkr");
    const row = root.querySelector(".ot-own-row") as HTMLElement;
    expect(row).not.toBeNull();
    expect((row.firstElementChild as HTMLElement).textContent).toContain("Cancel");
    expect(row.textContent).toContain("GLDM");
  });

  it("offer no Cancel while the mode is unknown", async () => {
    const calls = server({ "/api/live": { __status: 500, body: { error: "made-up" } }, "/api/workspace": W });
    const root = await mount("/ticket?broker=ibkr");
    expect(root.querySelector(".ot-own-row")).toBeNull();
    expect(root.querySelector(".ot-own")!.textContent).toContain("Mode not read");
    expect(calls.some((c) => c.path === "/api/workspace")).toBe(false);
  });
});

const sendOf = (form: HTMLElement) => [...form.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
const sends = (calls: { path: string }[]) => calls.filter((c) => c.path === "/api/ticket/send");

async function previewed(root: HTMLElement) {
  const form = root.querySelector("form.ticket") as HTMLFormElement;
  (form.elements.namedItem("shares") as HTMLInputElement).value = "3";
  form.dispatchEvent(new Event("submit"));
  await settle();
  return form;
}

function holdPath(path: string) {
  let go: () => void = () => {};
  const p = new Promise<void>((r) => (go = r));
  const inner = globalThis.fetch;
  vi.stubGlobal("fetch", async (u: string, init?: RequestInit) => {
    if (u === path) await p;
    return inner(u, init);
  });
  return go;
}

async function flipLive(root: HTMLElement) {
  ([...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
  await settle();
  ([...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "CONFIRM IBKR LIVE") as HTMLButtonElement).click();
  await settle();
}

describe("a Preview's answer from before a flip", () => {
  const flipping = () => {
    let me = "paper";
    let asked = 0;
    return {
      "/api/live": () => ({ modes: { me: { mode: me, src: "s" } }, login_set: true }),
      "/api/strategies/mode": () => (asked++ ? ((me = "live"), { saved: true, words: "me is live", preview: [] }) : { saved: false, confirm: "c1", preview: ["made-up"], src: "made-up" }),
    };
  };

  it("stock: a Preview on its way, a flip confirmed, the late answer is dropped and Send stays off", async () => {
    const calls = server({ ...flipping(), "/api/ticket/preview": { ...PREVIEW, mode: "live" }, "/api/ticket/send": { sent: true } });
    const go = holdPath("/api/ticket/preview");
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = await previewed(root);
    await flipLive(root);
    expect(words(root)).toBe("IBKR · LIVE · REAL MONEY");
    go();
    await settle();
    expect(sendOf(form).disabled).toBe(true);
    expect(root.textContent).not.toContain("Preview: every check passed");
    sendOf(form).click();
    await settle();
    expect(sends(calls)).toEqual([]);
  });

  it("option: a Preview on its way, a flip confirmed, the late answer is dropped and no Send is offered", async () => {
    const OPT = { passed: true, preview_id: "p1", words: "BUY TO OPEN 1 SPY 18 Dec 26 600 CALL", mode: "live", broker: { commission: 1 }, needs: [] };
    const calls = server({ ...flipping(), "/api/options/book": { orders: [] }, "/api/ticket/option/preview": OPT, "/api/ticket/option/send": { sent: true } });
    const go = holdPath("/api/ticket/option/preview");
    const root = await mount("/ticket?broker=ibkr&tab=option&under=SPY&exp=2026-12-18&strike=600&right=C");
    const form = root.querySelector("form.opt-form") as HTMLFormElement;
    (form.elements.namedItem("limit") as HTMLInputElement).value = "3.1";
    form.dispatchEvent(new Event("submit"));
    await settle();
    await flipLive(root);
    expect(words(root)).toBe("IBKR · LIVE · REAL MONEY");
    go();
    await settle();
    expect(root.querySelector(".opt-send button")).toBeNull();
    expect(calls.some((c) => c.path === "/api/ticket/option/send")).toBe(false);
  });
});

describe("a Send only in the mode its Preview ran in", () => {
  it("carries the Preview's mode, read fresh just before it leaves", async () => {
    const calls = server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/ticket/preview": PREVIEW, "/api/ticket/send": { sent: true, order_ref: "me-20261203-GLDM-BUY", status: "working" } });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = await previewed(root);
    const reads = calls.filter((c) => c.path === "/api/live").length;
    sendOf(form).click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/live").length).toBeGreaterThan(reads);
    expect(sends(calls).map((c) => (c as any).body.expected_mode)).toEqual(["paper"]);
  });

  it("a flip started here takes the Preview away at once; confirmed, Send is refused and nothing is sent", async () => {
    let me = "paper";
    let asked = 0;
    const calls = server({
      "/api/live": () => ({ modes: { me: { mode: me, src: "s" } }, login_set: true }),
      "/api/ticket/preview": PREVIEW,
      "/api/ticket/send": { sent: true },
      "/api/strategies/mode": () => (asked++ ? ((me = "live"), { saved: true, words: "me is live", preview: [] }) : { saved: false, confirm: "c1", preview: ["made-up"], src: "made-up" }),
    });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = await previewed(root);
    expect(sendOf(form).disabled).toBe(false);
    ([...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    expect(sendOf(form).disabled).toBe(true);
    expect(root.querySelector(".ot-said")!.textContent).toContain(FLIP_STARTED);
    await settle();
    ([...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "CONFIRM IBKR LIVE") as HTMLButtonElement).click();
    await settle();
    sendOf(form).click();
    await settle();
    expect(sendOf(form).disabled).toBe(true);
    expect(sends(calls)).toEqual([]);
    expect(words(root)).toBe("IBKR · LIVE · REAL MONEY");
  });

  it("a flip in another window: the fresh read at Send refuses, and nothing is sent", async () => {
    let me = "paper";
    const calls = server({ "/api/live": () => ({ modes: { me: { mode: me, src: "s" } } }), "/api/ticket/preview": PREVIEW, "/api/ticket/send": { sent: true } });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = await previewed(root);
    expect(sendOf(form).disabled).toBe(false);
    me = "live";
    sendOf(form).click();
    await settle();
    expect(sends(calls)).toEqual([]);
    expect(sendOf(form).disabled).toBe(true);
    expect(root.textContent).toContain("preview again");
  });

  it("a mode that turns unknown at Send refuses, and nothing is sent", async () => {
    let up = true;
    const calls = server({ "/api/live": () => (up ? { modes: { me: { mode: "paper", src: "s" } } } : { __status: 500, body: { error: "made-up" } }), "/api/ticket/preview": PREVIEW, "/api/ticket/send": { sent: true } });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = await previewed(root);
    up = false;
    sendOf(form).click();
    await settle();
    expect(sends(calls)).toEqual([]);
    expect(root.textContent).toContain(MODE_UNKNOWN);
  });

  it("a Preview whose answer names no mode leaves Send off", async () => {
    const { mode: _, ...noMode } = PREVIEW;
    const calls = server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/ticket/preview": noMode, "/api/ticket/send": { sent: true } });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = await previewed(root);
    expect(sendOf(form).disabled).toBe(true);
    expect(root.textContent).toContain(NO_PREVIEW_MODE);
    sendOf(form).click();
    await settle();
    expect(sends(calls)).toEqual([]);
    expect(modeHeld({ mode: "PAPER" }, { state: "known", live: false, word: "PAPER" })).toBe(NO_PREVIEW_MODE);
    expect(modeHeld({}, { state: "known", live: false, word: "PAPER" })).toBe(NO_PREVIEW_MODE);
    expect(modeHeld({ mode: "paper" }, { state: "known", live: false, word: "PAPER" })).toBeNull();
  });

  it("Go ahead after a flip is refused, and nothing more is sent", async () => {
    let me = "paper";
    const calls = server({
      "/api/live": () => ({ modes: { me: { mode: me, src: "s" } } }),
      "/api/ticket/preview": PREVIEW,
      "/api/ticket/send": { sent: false, need_go_ahead: true, detail: "GLDM is on your exclusion list. Press Go ahead to trade it once." },
    });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = await previewed(root);
    sendOf(form).click();
    await settle();
    expect(sends(calls).length).toBe(1);
    const go = root.querySelector(".go-ahead") as HTMLButtonElement;
    expect(go).not.toBeNull();
    me = "live";
    go.click();
    await settle();
    expect(sends(calls).length).toBe(1);
    expect(root.textContent).toContain("preview again");
  });
});

describe("the IBKR switch in the ticket's corner", () => {
  it("is there before the live login is set: PAPER shown, LIVE goes to Strategies, no login form here", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper", src: "made-up mode row" } }, login_set: false } });
    const root = await mount("/ticket?broker=ibkr");
    const sw = root.querySelector(".ot-band .ot-flip .ot-sw") as HTMLElement;
    expect(sw).not.toBeNull();
    expect(([...sw.querySelectorAll("button")].find((b) => b.textContent === "PAPER") as HTMLButtonElement).getAttribute("aria-pressed")).toBe("true");
    const live = sw.querySelector('a[href="/strategies"]') as HTMLAnchorElement;
    expect(live.textContent).toBe("LIVE");
    expect(live.dataset.nav).toBe("1");
    expect(root.querySelector('input[type="password"]')).toBeNull();
  });

  it("a login forgotten elsewhere: LIVE's answer sends to Strategies, no login form here", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } }, login_set: true }, "/api/strategies/mode": { need_login: true } });
    const root = await mount("/ticket?broker=ibkr");
    ([...root.querySelectorAll(".ot-flip button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    expect(root.querySelector('input[type="password"]')).toBeNull();
    expect(root.querySelector('.ot-flip a[href="/strategies"]')?.textContent).toBe("Set live login");
  });

  it("is there while the mode is read and when it cannot be", async () => {
    server({ "/api/live": { __status: 500, body: { error: "made-up" } } });
    const root = await mount("/ticket?broker=ibkr");
    expect([...root.querySelectorAll(".ot-flip .ot-sw button")].map((b) => b.textContent)).toEqual(["PAPER", "LIVE"]);
  });

  it("each broker's mode sits in the same corner", async () => {
    server({ "/api/kalshi/site": { site: "demo", src: "made-up site" }, "/api/schwab": { signed_in: false, problem: "made-up" } });
    let root = await mount("/ticket?broker=kalshi");
    expect(root.querySelector(".ot-band .ot-flip")!.textContent).toContain("Site DEMO");
    document.body.replaceChildren();
    root = await mount("/ticket?broker=schwab");
    expect(root.querySelector(".ot-band .ot-flip")!.textContent).toContain("LIVE");
  });
});

describe("IBKR's Max shares", () => {
  const est = (root: HTMLElement) => (root.querySelector(".ot-est") as HTMLElement).textContent ?? "";
  const limitOf = (form: HTMLFormElement, v: string) => {
    const type = form.elements.namedItem("order_type") as HTMLSelectElement;
    type.value = "limit";
    type.dispatchEvent(new Event("change"));
    const lim = form.elements.namedItem("limit_price") as HTMLInputElement;
    lim.value = v;
    lim.dispatchEvent(new Event("input", { bubbles: true }));
  };

  it("only from a Preview of what the form holds now, and never for a sale", async () => {
    server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/ticket/preview": { ...PREVIEW, book: { ...PREVIEW.book, held: 40 } } });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const form = root.querySelector("form.ticket") as HTMLFormElement;
    (form.elements.namedItem("shares") as HTMLInputElement).value = "3";
    limitOf(form, "2.5");
    form.dispatchEvent(new Event("submit"));
    await settle();
    expect(est(root)).toContain("Max shares2000");
    const shares = form.elements.namedItem("shares") as HTMLInputElement;
    shares.value = "4";
    shares.dispatchEvent(new Event("input", { bubbles: true }));
    expect(est(root)).not.toContain("Max shares");
    expect(est(root)).not.toContain("Book cash");
    (form.querySelector('input[value="SELL"]') as HTMLInputElement).checked = true;
    form.dispatchEvent(new Event("input"));
    form.dispatchEvent(new Event("submit"));
    await settle();
    expect(est(root)).toContain("Book cash");
    expect(est(root)).not.toContain("Max shares");
  });
});

describe("the option tab", () => {
  const OPT = { passed: true, preview_id: "p1", words: "BUY TO OPEN 1 SPY 18 Dec 26 600 CALL", mode: "paper", broker: { commission: 1 }, needs: [] };
  const URL = "/ticket?broker=ibkr&tab=option&under=SPY&exp=2026-12-18&strike=600&right=C";
  const optSend = (root: HTMLElement) => root.querySelector(".opt-send button") as HTMLButtonElement | null;
  async function optPreview(root: HTMLElement) {
    const form = root.querySelector("form.opt-form") as HTMLFormElement;
    (form.elements.namedItem("limit") as HTMLInputElement).value = "3.1";
    form.dispatchEvent(new Event("submit"));
    await settle();
  }

  it("quick contracts only fill the box, and the premium line is left out until a price is known", async () => {
    const calls = server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/options/book": { orders: [] } });
    const root = await mount(URL);
    const n = root.querySelector('input[name="contracts"]') as HTMLInputElement;
    const sum = root.querySelector(".opt-sum") as HTMLElement;
    expect([...root.querySelectorAll('.ot-quick[aria-label="Quick contracts"] button')].map((b) => b.textContent)).toEqual(["1", "2", "5", "10"]);
    ([...root.querySelectorAll(".ot-quick button")].find((b) => b.textContent === "5") as HTMLButtonElement).click();
    expect(n.value).toBe("5");
    expect(calls.some((c) => c.method === "POST")).toBe(false);
    expect(sum.hidden).toBe(true);
    const lim = root.querySelector('input[name="limit"]') as HTMLInputElement;
    lim.value = "3.1";
    lim.dispatchEvent(new Event("input", { bubbles: true }));
    expect(sum.hidden).toBe(false);
    expect(sum.textContent).toBe("Premium: 3.10 x 100 x 5 = $1,550.00");
  });

  it("its Send goes when the mode changes or cannot be read, and its tap reads the mode fresh", async () => {
    let me: string | null = "paper";
    const calls = server({
      "/api/live": () => (me ? { modes: { me: { mode: me, src: "s" } } } : { __status: 500, body: { error: "made-up" } }),
      "/api/options/book": { orders: [] },
      "/api/ticket/option/preview": OPT,
      "/api/ticket/option/send": { sent: true },
    });
    const root = await mount(URL);
    await optPreview(root);
    expect(optSend(root)!.disabled).toBe(false);
    me = "live";
    optSend(root)!.click();
    await settle();
    expect(calls.some((c) => c.path === "/api/ticket/option/send")).toBe(false);
    expect(optSend(root)).toBeNull();
    me = "paper";
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    await optPreview(root);
    expect(optSend(root)!.disabled).toBe(false);
    me = null;
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(optSend(root)).toBeNull();
    expect(root.textContent).toContain(MODE_UNKNOWN);
    expect(calls.some((c) => c.path === "/api/ticket/option/send")).toBe(false);
  });

  it("a Preview whose answer names no mode leaves its Send off", async () => {
    const { mode: _, ...noMode } = OPT;
    server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/options/book": { orders: [] }, "/api/ticket/option/preview": noMode });
    const root = await mount(URL);
    await optPreview(root);
    expect(optSend(root)!.disabled).toBe(true);
    expect(root.textContent).toContain(NO_PREVIEW_MODE);
  });
});

describe("back from the browser's back cache", () => {
  it("an IBKR ticket is left as it was; an Alpaca one is made again", async () => {
    server({
      "/api/live": { modes: { me: { mode: "paper", src: "s" } } },
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": { on: true, mode: "paper", positions_fresh: true, positions: [], orders: [], account: { masked: "PA…12", key: "KP" } },
    });
    const root = await mount("/ticket?broker=ibkr");
    const ibkr = root.querySelector("form.ticket");
    expect(ibkr).not.toBeNull();
    window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
    await settle();
    expect(root.querySelector("form.ticket")).toBe(ibkr);
    pickBtn(root, "ALPACA").click();
    await settle();
    const alpaca = root.querySelector("form.ap-form");
    expect(alpaca).not.toBeNull();
    window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
    await settle();
    expect(root.querySelector("form.ap-form")).not.toBe(alpaca);
  });
});

describe("the one ticket's broker tabs and Setup's Accounts shown", () => {
  it("leave out a hidden broker, whatever it holds; the one open stays, plainly named", async () => {
    const { moneyStrip } = await import("../src/money");
    const { setShown } = await import("../src/acctshown");
    const card = (broker: string, key: string, over: any = {}) => ({ key, broker, mode: "live", live: true, label: broker, kind: "stock", read: true, read_at: null, age_s: 1, stale: false, problem: null, available: 1, cash: 1, figures: [], pnls: [], positions: [], positions_src: "", orders: { working: 0, filled: 0, failed: 0, src: "rows" }, view: "", note: null, ...over });
    server({
      "/api/live": { modes: { me: { mode: "paper", src: "made-up mode row" } }, login_set: false },
      "/api/alpaca/trading": { on: false, src: "x" },
      "/api/webull/trading": { on: false, src: "x" },
      "/api/accounts": {
        accounts: [card("Schwab", "schwab:k1", { orders: { working: 1, filled: 0, failed: 0, src: "table schwab_orders" } }), card("Kalshi", "kalshi:demo", { mode: "demo", live: false })],
        totals: [],
        shown: { brokers: ["Schwab", "Kalshi", "Alpaca"] },
      },
    });
    document.body.append(moneyStrip());
    await settle();
    const root = await mount("/ticket?broker=ibkr");
    const btn = (id: string) => root.querySelector(`.ot-pick button[data-broker="${id}"]`) as HTMLButtonElement;
    expect(btn("ibkr").hidden).toBe(false);
    expect(btn("schwab").hidden).toBe(true);
    expect(btn("kalshi").hidden).toBe(true);
    expect([...root.querySelectorAll<HTMLElement>(".ot-coming")].map((g) => [g.textContent!.split(" ")[0], g.hidden])).toEqual([["WEBULL", false], ["ALPACA", true]]);
    expect(pickBtn(root, "IBKR").getAttribute("aria-pressed")).toBe("true");
    root.remove();
    const open = await mount("/ticket?broker=kalshi");
    const k = open.querySelector('.ot-pick button[data-broker="kalshi"]') as HTMLButtonElement;
    expect(k.hidden).toBe(false);
    expect(k.textContent).toBe("KALSHI");
    expect(k.getAttribute("aria-pressed")).toBe("true");
    setShown({});
    expect(k.textContent).toBe("KALSHI");
  });
});

describe("the one ticket's heading", () => {
  it("does not name a hidden account, and names it again once shown", async () => {
    const { setShown } = await import("../src/acctshown");
    server({
      "/api/live": { modes: { me: { mode: "paper", src: "s" } } },
      "/api/alpaca/trading": { on: true, src: "x" },
      "/api/alpaca/ticket": () => fillView("alpaca", { on: true, mode: "paper", positions_fresh: true, positions: [], orders: [], account: { masked: "PA…12", key: "KP", buying_power: 1000 } }),
    });
    try {
      const root = await mount("/ticket?broker=alpaca");
      const who = root.querySelector(".ot-who")!;
      await vi.waitFor(() => expect(who.textContent).toBe(" · PA…12"));
      setShown({ accounts: ["alpaca:paper"] });
      expect(who.textContent).toBe("");
      expect(root.textContent).not.toMatch(/hidden/i);
      setShown({});
      expect(who.textContent).toBe(" · PA…12");
    } finally {
      setShown({});
    }
  });
});

describe("the one ticket's color link and symbol lock", () => {
  it("syncs symbol over its color link, clears Preview stale on symbol update, and respects symbol lock", async () => {
    const subs = new Map<string, Set<(m: any) => void>>();
    setBusFactory((name) => ({
      post: () => {},
      on: (fn) => {
        if (!subs.has(name)) subs.set(name, new Set());
        subs.get(name)!.add(fn);
        return () => subs.get(name)!.delete(fn);
      },
    }));
    const deliver = (link: string, symbol: string) =>
      [...(subs.get("jz.link") ?? [])].forEach((fn) => fn({ from: "other-win", link, symbol }));

    try {
      server({ "/api/live": { modes: { me: { mode: "paper", src: "s" } } }, "/api/ticket/preview": PREVIEW });
      const root = await mount("/ticket?broker=ibkr&symbol=GLDM&link=2");
      expect(root.querySelector(".ot-band .link-dot")?.textContent).toBe("LINK 2");
      const form = root.querySelector("form.ticket") as HTMLFormElement;
      const sym = form.elements.namedItem("symbol") as HTMLInputElement;
      expect(sym.value).toBe("GLDM");

      // Incoming Blue link update moves symbol to NVDA
      deliver("2", "NVDA");
      await settle();
      expect(sym.value).toBe("NVDA");

      // Preview lights Send, then incoming symbol update makes Send stale again
      (form.elements.namedItem("shares") as HTMLInputElement).value = "3";
      form.dispatchEvent(new Event("submit"));
      await settle();
      const send = [...form.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
      expect(send.disabled).toBe(false);

      deliver("2", "AAPL");
      await settle();
      expect(sym.value).toBe("AAPL");
      expect(send.disabled).toBe(true);

      // Lock symbol via ▾ menu -> subsequent link 2 broadcast for TSLA is ignored
      (root.querySelector(".ot-band .link-ctl-wrap button:last-child") as HTMLButtonElement).click();
      const pinBtn = [...document.querySelectorAll<HTMLButtonElement>(".wp-link-pop button")].find((b) => b.textContent?.includes("Pin AAPL"))!;
      pinBtn.click();
      expect(root.querySelector(".ot-band .link-ctl-wrap")?.textContent).toContain("🔒 AAPL");

      deliver("2", "TSLA");
      await settle();
      expect(sym.value).toBe("AAPL");
    } finally {
      setBusFactory(null);
    }
  });
});

describe("a trading halt on the one ticket", () => {
  it("shows on its own line above the ticket's box, follows the symbol, and leaves a passed Preview standing", async () => {
    const at = new Date(Date.now() - 60_000).toISOString();
    server({
      "/api/live": { modes: { me: { mode: "paper", src: "s" } } },
      "/api/ticket/preview": PREVIEW,
      "/api/halts": { as_of: new Date().toISOString(), stale: false, rows: [{ symbol: "GLDM", state: "halted", halted_at: at, resume_at: null, code: "LUDP", reason: "volatility pause", market: "NYSE" }] },
    });
    const root = await mount("/ticket?broker=ibkr&symbol=GLDM");
    const badge = root.querySelector(".ot > .halt-line > .halt-badge") as HTMLElement;
    const form = root.querySelector("form.ticket") as HTMLFormElement;
    expect(badge.textContent).not.toContain("HALTED");
    (form.elements.namedItem("shares") as HTMLInputElement).value = "3";
    form.dispatchEvent(new Event("submit"));
    await settle();
    const send = [...form.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
    expect(send.disabled).toBe(false);
    await vi.waitFor(() => expect(badge.textContent).toMatch(/^HALTED .* · no resume time yet · list .* · volatility pause$/), { timeout: 8000 });
    expect(send.disabled).toBe(false);
    expect(root.querySelector(".ot-ticket .halt-badge, form .halt-badge")).toBeNull();
    const sym = form.elements.namedItem("symbol") as HTMLInputElement;
    sym.value = "SPY";
    sym.dispatchEvent(new Event("input", { bubbles: true }));
    expect(badge.textContent).toBe("");
  }, 15_000);
});
