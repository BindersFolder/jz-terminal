import { afterEach, describe, expect, it, vi } from "vitest";
import { alpacaTicketPage, wantOf as alpacaWant } from "../src/pages/alpacaticket";
import { webullTicketPage, wantOf as webullWant } from "../src/pages/webullticket";

const ALPACA = { on: true, account: { buying_power: 2000, cash: 1000, src: "a" }, positions: [], orders: [], src: "x" };
const WEBULL = {
  on: true,
  picker: false,
  accounts: [{ account_id: "wb-cash-1", account_type: "CASH", label: "CASH · ****1111" }],
  account: { account_id: "wb-cash-1", account_type: "CASH", label: "CASH · ****1111", buying_power: 2000, cash: 1000, src: "w" },
  positions: [],
  orders: [],
  src: "x",
};

function server(answers: Record<string, any>) {
  vi.stubGlobal("fetch", async (path: string) => {
    const key = Object.keys(answers).find((k) => path.startsWith(k));
    return new Response(JSON.stringify(key ? answers[key] : { error: "no such endpoint" }), { status: key ? 200 : 404 });
  });
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function mount(f: (box: HTMLElement) => Promise<void>) {
  const box = document.createElement("div");
  document.body.append(box);
  await f(box);
  await settle();
  return box;
}

const form = (box: HTMLElement) => box.querySelector("form") as HTMLFormElement;
const unitBtn = (box: HTMLElement, u: string) => box.querySelector(`button[data-unit="${u}"]`) as HTMLButtonElement;
const pressed = (box: HTMLElement) => [...box.querySelectorAll<HTMLButtonElement>("button[data-unit]")].filter((b) => b.getAttribute("aria-pressed") === "true").map((b) => b.dataset.unit);
const rowOf = (box: HTMLElement, name: string) => (form(box).elements.namedItem(name) as HTMLInputElement).closest("label") as HTMLElement;
const type = (box: HTMLElement, name: string, v: string) => {
  const i = form(box).elements.namedItem(name) as HTMLInputElement;
  i.value = v;
  i.dispatchEvent(new Event("input", { bubbles: true }));
};
const pick = (box: HTMLElement, name: string, v: string) => {
  const s = form(box).elements.namedItem(name) as HTMLSelectElement;
  s.value = v;
  s.dispatchEvent(new Event("change", { bubbles: true }));
};

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  localStorage.clear();
});

describe("the $ / % / Shares control on the Alpaca ticket", () => {
  const paper = () => mount((b) => alpacaTicketPage(b));

  it("offers Shares, $ and %; % shows its own box with a ? and sends only the percent", async () => {
    server({ "/api/alpaca/ticket": ALPACA });
    const box = await paper();
    expect([...box.querySelectorAll<HTMLButtonElement>("button[data-unit]")].map((b) => b.textContent)).toEqual(["Shares", "$", "%"]);
    type(box, "symbol", "spy");
    type(box, "qty", "7");
    unitBtn(box, "percent").click();
    expect(pressed(box)).toEqual(["percent"]);
    expect(rowOf(box, "percent").hidden).toBe(false);
    expect(rowOf(box, "qty").hidden).toBe(true);
    expect(rowOf(box, "notional").hidden).toBe(true);
    expect(rowOf(box, "percent").querySelector('button[aria-label="Explain percent"]')).toBeTruthy();
    (form(box).querySelector('input[value="sell"]') as HTMLInputElement).click();
    pick(box, "order_type", "market");
    type(box, "percent", "50");
    expect(alpacaWant(form(box))).toEqual({ symbol: "SPY", side: "sell", order_type: "market", percent: "50" });
    // A percent is not forced to MARKET the way dollars are.
    pick(box, "order_type", "limit");
    type(box, "limit_price", "10");
    expect(alpacaWant(form(box))).toEqual({ symbol: "SPY", side: "sell", order_type: "limit", percent: "50", limit_price: "10" });
    unitBtn(box, "shares").click();
    expect(alpacaWant(form(box))).toEqual({ symbol: "SPY", side: "sell", order_type: "limit", qty: "7", limit_price: "10" });
  });

  it("keeps the last choice per ticket in local storage; the live ticket always opens on $", async () => {
    server({ "/api/alpaca/ticket": ALPACA, "/api/alpaca/live/ticket": ALPACA, "/api/alpaca/live/trading": { on: true, keys: true, cap: 500, src: "x" } });
    let box = await paper();
    expect(pressed(box)).toEqual(["shares"]);
    unitBtn(box, "percent").click();
    expect(localStorage.getItem("ticket.unit.alpaca.paper")).toBe("percent");
    document.body.replaceChildren();
    box = await paper();
    expect(pressed(box)).toEqual(["percent"]);

    const live = () => mount((b) => alpacaTicketPage(b, { mode: "live" }));
    box = await live();
    expect(pressed(box)).toEqual(["dollars"]);
    unitBtn(box, "shares").click();
    expect(localStorage.getItem("ticket.unit.alpaca.live")).toBe("shares");
    document.body.replaceChildren();
    box = await live();
    expect(pressed(box)).toEqual(["dollars"]);
    unitBtn(box, "percent").click();
    document.body.replaceChildren();
    box = await live();
    expect(pressed(box)).toEqual(["dollars"]);
    expect(rowOf(box, "percent").hidden).toBe(true);
    expect(localStorage.getItem("ticket.unit.alpaca.paper")).toBe("percent");
  });

  it("the live ticket opens on $ even when % is kept for it", async () => {
    server({ "/api/alpaca/live/ticket": ALPACA, "/api/alpaca/live/trading": { on: true, keys: true, cap: 500, src: "x" } });
    localStorage.setItem("ticket.unit.alpaca.live", "percent");
    const box = await mount((b) => alpacaTicketPage(b, { mode: "live" }));
    expect(pressed(box)).toEqual(["dollars"]);
    expect(rowOf(box, "percent").hidden).toBe(true);
    type(box, "symbol", "spy");
    type(box, "notional", "50");
    type(box, "percent", "50");
    const w = alpacaWant(form(box));
    expect(w.notional).toBe("50");
    expect(w.percent).toBeUndefined();
  });
});

describe("the Shares / % control on the Webull ticket", () => {
  const paper = () => mount((b) => webullTicketPage(b));

  it("offers Shares and % only; % sends the percent and no shares", async () => {
    server({ "/api/webull/ticket": WEBULL });
    const box = await paper();
    expect([...box.querySelectorAll<HTMLButtonElement>("button[data-unit]")].map((b) => b.textContent)).toEqual(["Shares", "%"]);
    expect(pressed(box)).toEqual(["shares"]);
    expect(rowOf(box, "percent").hidden).toBe(true);
    type(box, "symbol", "spy");
    type(box, "qty", "3");
    pick(box, "order_type", "market");
    unitBtn(box, "percent").click();
    expect(rowOf(box, "qty").hidden).toBe(true);
    expect(rowOf(box, "percent").querySelector('button[aria-label="Explain percent"]')).toBeTruthy();
    type(box, "percent", "25");
    const w = webullWant(form(box));
    expect(w.percent).toBe("25");
    expect(w.qty).toBeUndefined();
    unitBtn(box, "shares").click();
    expect(webullWant(form(box)).qty).toBe("3");
    expect(webullWant(form(box)).percent).toBeUndefined();
  });

  it("keeps the last choice in local storage and ignores one it does not take", async () => {
    server({ "/api/webull/ticket": WEBULL });
    let box = await paper();
    unitBtn(box, "percent").click();
    expect(localStorage.getItem("ticket.unit.webull.paper")).toBe("percent");
    document.body.replaceChildren();
    box = await paper();
    expect(pressed(box)).toEqual(["percent"]);
    localStorage.setItem("ticket.unit.webull.paper", "dollars");
    document.body.replaceChildren();
    box = await paper();
    expect(pressed(box)).toEqual(["shares"]);
  });

  it("the live ticket opens on Shares even when % was picked there last", async () => {
    server({
      "/api/webull/ticket": WEBULL,
      "/api/webull/live/ticket": { ...WEBULL, live: true, cap: 500 },
      "/api/webull/live/trading": { on: true, keys: true, cap: 500, src: "x" },
    });
    let box = await paper();
    unitBtn(box, "percent").click();
    document.body.replaceChildren();
    const live = () => mount((b) => webullTicketPage(b, { mode: "live" }));
    box = await live();
    expect(pressed(box)).toEqual(["shares"]);
    unitBtn(box, "percent").click();
    expect(pressed(box)).toEqual(["percent"]);
    document.body.replaceChildren();
    localStorage.setItem("ticket.unit.webull.live", "percent");
    box = await live();
    expect(pressed(box)).toEqual(["shares"]);
    expect(rowOf(box, "percent").hidden).toBe(true);
    type(box, "symbol", "spy");
    type(box, "qty", "5");
    type(box, "percent", "5");
    const w = webullWant(form(box));
    expect(w.qty).toBe("5");
    expect(w.percent).toBeUndefined();
  });
});
