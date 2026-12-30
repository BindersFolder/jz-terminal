import { afterEach, describe, expect, it, vi } from "vitest";
import { optionsPage, openTicket, CHAIN_MS } from "../src/pages/options";

const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");

function contract(kind: "C" | "P", strike: number, itm: boolean) {
  return { symbol: `SPY   261218${kind}00${strike}000`, description: `SPY Dec 18 2026 ${strike} ${kind === "C" ? "Call" : "Put"}`, bid: 1.1, ask: 1.2, last: 1.15, volume: 120, open_interest: 4000, iv: 14.25, delta: kind === "C" ? 0.55 : -0.45, gamma: 0.031, theta: -0.21, vega: 0.5, rho: 0.1, in_the_money: itm, strike, expiration: "2026-12-18", days: 18, multiplier: 100, quote_time: Date.UTC(2026, 11, 1, 15, 52, 3) };
}

const CHAIN = {
  symbol: "SPY",
  expiration: "2026-12-18",
  strikes: 12,
  phase: "regular",
  age_s: 1,
  session: { day: "2026-12-01", trading: true, close: "16:00" },
  src: "made-up chain",
  expirations: [
    { date: "2026-12-04", days: 3, kind: "W" },
    { date: "2026-12-18", days: 17, kind: "S" },
  ],
  chain: {
    symbol: "SPY",
    expiration: "2026-12-18",
    underlying_price: 601.3,
    underlying_bid: 601.2,
    underlying_ask: 601.4,
    underlying_time: Date.UTC(2026, 11, 1, 15, 52, 3),
    delayed: false,
    strikes_sent: 40,
    rows: [595, 600, 605, 610].map((k) => ({ strike: k, call: contract("C", k, k < 601.3), put: contract("P", k, k > 601.3) })),
  },
};

function server(answer: (path: string) => any = () => CHAIN) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    return new Response(JSON.stringify(answer(path)), { status: 200 });
  });
  return calls;
}

async function mount(url = "/options?symbol=SPY") {
  history.replaceState(null, "", url);
  const root = document.createElement("div");
  document.body.append(root);
  await optionsPage(root);
  return root;
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  localStorage.clear();
  delete (document as any).hidden;
});

describe("the option chain", () => {
  it("shows as many strikes as the window has room for, until a number is picked", async () => {
    server();
    const open = async () => {
      const root = document.createElement("div");
      Object.defineProperty(root, "clientWidth", { value: 1400 });
      document.body.append(root);
      await optionsPage(root);
      const n = root.querySelector<HTMLSelectElement>('[aria-label="Strikes around the money"]')!.value;
      root.remove();
      return n;
    };
    expect(await open()).toBe("20");
    localStorage.setItem("options.strikes", "8");
    expect(await open()).toBe("8");
  });

  it("calls on the left, strikes down the middle, puts on the right mirrored; in the money shaded; the money marked", async () => {
    const calls = server();
    const root = await mount();
    expect(calls).toEqual(["GET /api/schwab/chain?symbol=SPY&strikes=12"]);
    const heads = [...root.querySelectorAll("thead tr:nth-child(2) th")].map((t) => t.textContent);
    expect(heads).toEqual(["BID", "ASK", "LAST", "VOL", "OI", "IV", "Δ", "STRIKE", "Δ", "IV", "OI", "VOL", "LAST", "BID", "ASK"]);
    const rows = [...root.querySelectorAll("tbody tr")];
    expect(rows.map((r) => r.querySelector(".oc-k")?.textContent)).toEqual(["595", "600", "605", "610"]);
    expect(rows[0].querySelectorAll(".oc-call.itm").length).toBe(7);
    expect(rows[0].querySelectorAll(".oc-put.itm").length).toBe(0);
    expect(rows[2].querySelectorAll(".oc-put.itm").length).toBe(7);
    expect(rows[2].classList.contains("oc-atm")).toBe(true);
    expect(rows[1].querySelector(".oc-call")?.textContent).toBe("1.10");
    expect(root.querySelector(".oc-head")?.textContent).toContain("SCHWAB · REAL-TIME · 10:52:03");
    expect([...root.querySelectorAll("select option")].map((o) => o.textContent)).toContain("2026-12-18 · 17d S");
  });

  it("GREEKS shows gamma, theta, vega and rho on both sides, and is kept on this device", async () => {
    server();
    const root = await mount();
    const greeks = [...root.querySelectorAll("button")].find((b) => b.textContent === "GREEKS") as HTMLButtonElement;
    greeks.click();
    const heads = [...root.querySelectorAll("thead tr:nth-child(2) th")].map((t) => t.textContent);
    expect(heads.length).toBe(23);
    expect(heads.slice(7, 11)).toEqual(["Γ", "Θ", "V", "ρ"]);
    expect(JSON.parse(localStorage.getItem("options.greeks") ?? "null")).toBe(true);
  });

  it("a tap opens the contract's card; Ticket opens the Schwab ticket with that contract", async () => {
    server();
    const root = await mount();
    (root.querySelector("tbody tr:nth-child(2) td.oc-put") as HTMLElement).click();
    const card = root.querySelector(".oc-cardbox") as HTMLElement;
    expect(card.textContent).toContain("SPY 261218P00600000");
    expect(card.textContent).toContain("Open interest");
    const ticket = [...card.querySelectorAll("a")].find((b) => b.textContent === "Ticket · SCHWAB") as HTMLAnchorElement;
    expect(ticket.classList.contains("real")).toBe(true);
    expect(ticket.getAttribute("data-nav")).toBe("1");
    expect(ticket.getAttribute("href")).toBe("/schwab-ticket?symbol=SPY%20%20%20261218P00600000&option=1");
    const where = document.createElement("div");
    openTicket(CHAIN.chain.rows[0].call as any, where);
    expect(where.textContent).toContain("SPY 261218C00595000");
    expect(where.querySelector("a")?.getAttribute("href")).toContain("/schwab-ticket?symbol=");
    expect(where.querySelector("a")?.classList.contains("real")).toBe(true);
    expect(where.textContent).toContain("SCHWAB");
  });

  it("on a phone one side shows at a time", async () => {
    server();
    const root = await mount();
    const box = root.querySelector(".oc") as HTMLElement;
    expect(box.getAttribute("data-side")).toBe("calls");
    ([...root.querySelectorAll(".oc-side button")].find((b) => b.textContent === "PUTS") as HTMLButtonElement).click();
    expect(box.getAttribute("data-side")).toBe("puts");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/\.oc\[data-side="calls"\] \.oc-put, \.oc\[data-side="puts"\] \.oc-call \{ display: none; \}/);
  });

  it("reads again every 5 s while New York is open, every minute when not, and never while hidden", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    let phase = "regular";
    const calls = server(() => ({ ...CHAIN, phase }));
    await mount();
    await vi.advanceTimersByTimeAsync(CHAIN_MS.open);
    expect(calls.length).toBe(2);
    expect(calls[1]).toBe("GET /api/schwab/chain?symbol=SPY&strikes=12&exp=2026-12-18");
    phase = "closed";
    await vi.advanceTimersByTimeAsync(CHAIN_MS.open);
    expect(calls.length).toBe(3);
    await vi.advanceTimersByTimeAsync(CHAIN_MS.open * 2);
    expect(calls.length).toBe(3);
    await vi.advanceTimersByTimeAsync(CHAIN_MS.closed);
    expect(calls.length).toBe(4);
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    await vi.advanceTimersByTimeAsync(CHAIN_MS.closed * 3);
    expect(calls.length).toBe(4);
    expect(calls.every((c) => c.startsWith("GET /api/schwab/chain"))).toBe(true);
  });

  it("signed out: one line says so and names Setup", async () => {
    server(() => ({ problem: "Schwab is signed out: sign in on Setup", signed_out: true }));
    const root = await mount();
    const p = root.querySelector(".note.bad") as HTMLElement;
    expect(p.textContent).toBe("Schwab is signed out: sign in on Setup Setup");
    expect(p.querySelector("a")?.getAttribute("href")).toBe("/setup");
    expect(root.querySelector("table")).toBeNull();
  });

  it("a read that fails after a good one takes the card's numbers away and says when the last good read was", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    let fail = false;
    server(() => (fail ? { problem: "Schwab answered 500: made-up", signed_out: false, phase: "regular" } : { ...CHAIN, read_at: "2026-12-01T15:52:04Z" }));
    const root = await mount();
    (root.querySelector("tbody tr:nth-child(2) td.oc-call") as HTMLElement).click();
    expect(root.querySelector(".oc-cardbox")?.textContent).toContain("1.10");
    fail = true;
    await vi.advanceTimersByTimeAsync(CHAIN_MS.open);
    expect(root.querySelector(".oc-cardbox")).toBeNull();
    expect(root.textContent).not.toContain("1.10");
    expect(root.textContent).toContain("Last good read");
    expect(root.textContent).toContain("10:52:04");
  });

  it("a contract that leaves the strikes shown closes its card and says so", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    let rows = CHAIN.chain.rows;
    server(() => ({ ...CHAIN, chain: { ...CHAIN.chain, rows } }));
    const root = await mount();
    (root.querySelector("tbody tr:nth-child(1) td.oc-call") as HTMLElement).click();
    expect(root.querySelector(".oc-cardbox")?.textContent).toContain("SPY 261218C00595000");
    rows = CHAIN.chain.rows.slice(1);
    await vi.advanceTimersByTimeAsync(CHAIN_MS.open);
    expect(root.querySelector(".oc-cardbox")).toBeNull();
    expect(root.textContent).toContain("no longer among the strikes shown");
  });

  it("an expiration that has passed is let go: the next read asks for the nearest", async () => {
    const calls = server((p) => (p.includes("exp=2026-12-04") ? { problem: "2026-12-04 is not one of SPY's expirations from today on", signed_out: false, expirations: CHAIN.expirations.slice(1) } : CHAIN));
    const root = await mount();
    const sel = root.querySelector('select[aria-label="Expiration"]') as HTMLSelectElement;
    sel.value = "2026-12-04";
    sel.dispatchEvent(new Event("change"));
    await new Promise((r) => setTimeout(r, 20));
    expect(calls.at(-1)).toBe("GET /api/schwab/chain?symbol=SPY&strikes=12");
    expect(root.querySelector("table")).not.toBeNull();
  });

  it("the head's quote time carries its date when it is not today's", async () => {
    server(() => ({ ...CHAIN, session: { day: "2026-12-01", trading: true, close: "16:00" }, phase: "closed", chain: { ...CHAIN.chain, underlying_time: Date.UTC(2026, 10, 28, 0, 59, 58) } }));
    const root = await mount();
    expect(root.querySelector(".oc-head")?.textContent).toContain("Fri Nov 27 19:59:58");
  });

  it("a second contract at a strike has its own row, marked by its root, and its card says how it differs", async () => {
    const adjusted = { ...contract("C", 600, true), symbol: "SPY1  261218C00600000", root: "SPY1", non_standard: true, settlement: "P", bid: 3.3 };
    const rows = CHAIN.chain.rows.map((r) => (r.strike === 600 ? { ...r, call: { ...r.call, root: "SPY", non_standard: false }, call_others: [adjusted], put_others: [] } : r));
    server(() => ({ ...CHAIN, chain: { ...CHAIN.chain, rows } }));
    const root = await mount();
    const trs = [...root.querySelectorAll("tbody tr")];
    expect(trs.map((r) => r.querySelector(".oc-k")?.textContent)).toEqual(["595", "600", "600 SPY1", "605", "610"]);
    expect(trs[2].querySelector(".oc-call")?.textContent).toBe("3.30");
    (trs[2].querySelector("td.oc-call") as HTMLElement).click();
    const card = root.querySelector(".oc-cardbox")?.textContent ?? "";
    expect(card).toContain("SPY1 261218C00600000");
    expect(card).toContain("Non-standard");
    expect(card).toContain("PM");
  });

  it("the page sends nothing: no post, and asks for nothing but the chain", () => {
    const s = readFileSync(`${(globalThis as any).process.cwd()}/src/pages/options.ts`, "utf8") as string;
    expect(s).not.toMatch(/\bpost\(/);
    const paths = [...s.matchAll(/["'`](\/api\/[^"'`?]*)/g)].map((x) => x[1]);
    expect(paths).toEqual(["/api/schwab/chain"]);
  });
});
