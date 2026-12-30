import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { exitCard } from "../src/exitcard";
import { EXIT_PRESET_EVENT } from "../src/exitrow";
import type { ExitPlan, SentRow } from "../src/exitapi";

const PLAN: ExitPlan = { stop: { kind: "pct", value: "2" }, target: { kind: "pct", value: "4" }, sale: "market", no_lower: null, floor_pct: 10 };
const row = (id: number, symbol: string): SentRow => ({
  id, mode: "live", symbol, status: "on", version: 1, qty: "100", entry: "10.00", stop: { kind: "pct", value: "2", price: "9.80" }, target: null,
  sale: "market", no_lower: null, floor: "8.82", watch: "yes", watch_words: "Watched by your server", checked_at: null, bid: "9.95", src: null, selling: null, words: "On.", since: "2026-01-02T15:00:00Z",
});
const PRESET = "/api/setup/exit-preset";
const LIVE = "/api/alpaca/live/exits";
const WLIVE = "/api/webull/live/exits";

let calls: { key: string; body: any }[] = [];
let answers: Record<string, (b: any) => any> = {};
const real = setTimeout;
const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => real(r, 0));
};
beforeEach(() => {
  calls = [];
  answers = { [`GET ${PRESET}`]: () => ({ plan: PLAN, saved_at: "x" }), [`GET ${LIVE}`]: () => ({ on: false, open: [] }), [`GET ${WLIVE}`]: () => ({ on: false, open: [] }) };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const key = `${init.method ?? "GET"} ${path}`;
    const body = init.body ? JSON.parse(String(init.body)) : null;
    calls.push({ key, body });
    const a = await answers[key]?.(body);
    if (a === undefined) throw new Error("down");
    return new Response(JSON.stringify(a), { status: a.error ? 400 : 200 });
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

async function card() {
  const el = exitCard();
  document.body.append(el);
  await settle();
  return el;
}
const btn = (el: ParentNode, words: string) => [...el.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
const field = (el: ParentNode, name: string) => el.querySelector(`[aria-label="${name}"]`) as HTMLInputElement;
const type = (el: ParentNode, name: string, v: string) => {
  const f = field(el, name);
  f.value = v;
  f.dispatchEvent(new Event(f.matches("select") ? "change" : "input", { bubbles: true }));
};
const posts = (path: string) => calls.filter((c) => c.key === `POST ${path}`).map((c) => c.body);
const save = async (el: ParentNode) => {
  el.querySelector("form")!.dispatchEvent(new Event("submit", { cancelable: true }));
  await settle();
};

describe("the usual stop on Setup", () => {
  it("shows what is saved, saves a change, and tells the tickets on this page", async () => {
    let told = 0;
    const hear = () => void told++;
    window.addEventListener(EXIT_PRESET_EVENT, hear);
    const el = await card();
    expect([field(el, "Stop kind").value, field(el, "Stop value").value, field(el, "Target value").value]).toEqual(["pct", "2", "4"]);
    // A usual stop is for any stock: no price in dollars is offered.
    expect([...field(el, "Stop kind").querySelectorAll("option")].map((o) => o.value)).not.toContain("price");
    answers[`POST ${PRESET}`] = (b) => ({ plan: b.plan, saved_at: "y" });
    type(el, "Stop value", "3");
    await save(el);
    expect(posts(PRESET)).toEqual([{ plan: { ...PLAN, stop: { kind: "pct", value: "3" } } }]);
    expect(el.textContent).toContain("Saved: ");
    expect(told).toBe(1);
    type(el, "Stop kind", "");
    type(el, "Target kind", "");
    await save(el);
    expect(posts(PRESET)[1]).toEqual({ plan: null });
    expect(el.textContent).toContain("Saved: no usual stop. Buys start with none.");
    window.removeEventListener(EXIT_PRESET_EVENT, hear);
  });

  it("a bad number is not sent; a refusal is said; a lost answer is not said as saved", async () => {
    const el = await card();
    type(el, "Stop value", "x");
    await save(el);
    expect(posts(PRESET)).toEqual([]);
    expect(el.textContent).toContain("Stop: a number, like 2 or 9.80.");
    type(el, "Stop value", "3");
    answers[`POST ${PRESET}`] = () => ({ error: "A stop of 0.1% to 50%." });
    await save(el);
    expect(el.textContent).toContain("A stop of 0.1% to 50%.");
    delete answers[`POST ${PRESET}`];
    await save(el);
    expect(el.textContent).toContain("it may not be saved");
    expect(el.textContent).not.toContain("Saved: ");
  });

  it("one that could not be read shows no form to save over it", async () => {
    answers[`GET ${PRESET}`] = () => ({ error: "The database is down." });
    const el = await card();
    expect(el.querySelector("form")).toBeNull();
    expect(el.textContent).toContain("The database is down.");
  });
});

describe("the switch for real money", () => {
  /** Alpaca's switch, with its own words and buttons. */
  const alpaca = async () => (await card()).querySelector<HTMLElement>(".xc-live")!;
  it("on takes the screen password, and is on only when the answer says so", async () => {
    const el = await alpaca();
    const pw = field(el, "Screen password for real-money stops");
    answers[`POST ${LIVE}`] = () => ({ error: "Wrong password." });
    pw.value = "nope";
    btn(el, "Turn on").click();
    await settle();
    expect(posts(LIVE)).toEqual([{ on: true, confirm: true, password: "nope" }]);
    expect(pw.value).toBe("");
    expect(el.textContent).toContain("Wrong password.");
    answers[`POST ${LIVE}`] = () => ({ on: true, open: [] });
    answers[`GET ${LIVE}`] = () => ({ on: true, open: [] });
    pw.value = "made-up";
    btn(el, "Turn on").click();
    await settle();
    expect(el.textContent).toContain("On: a LIVE buy sent with a stop or target sells by itself.");
    expect(btn(el, "Turn on")).toBeUndefined();
  });

  it("off names the stops that are on, asks once, and ends exactly those", async () => {
    answers[`GET ${LIVE}`] = () => ({ on: true, open: [row(4, "ABCD"), row(9, "WXYZ")] });
    const el = await alpaca();
    const sw = () => el.querySelector('[role="switch"]') as HTMLButtonElement;
    sw().click();
    await settle();
    const ask = el.querySelector<HTMLElement>(".xl-ask")!;
    expect(ask.hidden).toBe(false);
    expect([...ask.querySelectorAll("li")].map((x) => x.textContent)).toEqual(["Stop 9.80 · 100 ABCD", "Stop 9.80 · 100 WXYZ"]);
    btn(ask, "Keep on").click();
    expect(ask.hidden).toBe(true);
    expect(posts(LIVE)).toEqual([]);
    sw().click();
    await settle();
    // One that came on after the question is not in it: it is not ended, and is said.
    answers[`POST ${LIVE}`] = () => ({ on: false, open: [row(12, "LATE")] });
    btn(ask, "Turn off").click();
    await settle();
    expect(posts(LIVE)).toEqual([{ on: false, ids: [4, 9] }]);
    expect(el.textContent).toContain("Off. Ended: ABCD, WXYZ. Nothing sells by itself with real money.");
    expect(el.textContent).toContain("Still open: Stop 9.80 · 100 LATE.");
  });

  const sale = (id: number, symbol: string, price: string | null = "9.70") => ({ ...row(id, symbol), status: "selling" as const, version: 2, words: "Selling.", selling: { kind: "stop" as const, qty: "60", price } });

  it("off names what is selling too, says its open sale stays at Alpaca, and sends only what can be ended", async () => {
    answers[`GET ${LIVE}`] = () => ({ on: true, open: [row(4, "ABCD"), sale(5, "SOLD"), row(9, "WXYZ"), sale(6, "MKT", null)] });
    const el = await alpaca();
    (el.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await settle();
    const ask = el.querySelector<HTMLElement>(".xl-ask")!;
    const [first, second] = [...ask.querySelectorAll("ul")].map((u) => [...u.querySelectorAll("li")].map((x) => x.textContent));
    expect(first).toEqual(["Stop 9.80 · 100 ABCD", "Stop 9.80 · 100 WXYZ"]);
    expect(second).toEqual(["60 SOLD at 9.70", "60 MKT at the market"]);
    expect(ask.textContent).toContain("This ends these 2 stops.");
    expect(ask.textContent).toContain("Selling now. These open sales stay at Alpaca unless you cancel them on the LIVE ticket.");
    // WXYZ begins to sell between the question and the tap.
    answers[`POST ${LIVE}`] = () => ({ on: false, open: [sale(5, "SOLD"), sale(6, "MKT", null), sale(9, "WXYZ")] });
    btn(ask, "Turn off").click();
    await settle();
    expect(posts(LIVE)).toEqual([{ on: false, ids: [4, 9] }]);
    expect(el.textContent).toContain("Off. Ended: ABCD. No new sale is sent with real money.");
    expect(el.textContent).toContain("Still selling: 60 SOLD at 9.70; 60 MKT at the market; 60 WXYZ at 9.70. These open sales stay at Alpaca unless you cancel them on the LIVE ticket.");
    expect(el.textContent).not.toContain("Nothing sells by itself with real money.");
  });

  it("off with only a sale on its way still asks, ends nothing, and does not say it did", async () => {
    answers[`GET ${LIVE}`] = () => ({ on: true, open: [sale(5, "SOLD")] });
    const el = await alpaca();
    (el.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await settle();
    const ask = el.querySelector<HTMLElement>(".xl-ask")!;
    expect(posts(LIVE)).toEqual([]);
    expect(ask.textContent).toContain("Selling now. This open sale stays at Alpaca unless you cancel it on the LIVE ticket.");
    expect(ask.textContent).not.toContain("This ends");
    // An answer without its list: what was selling is not said to be over.
    answers[`POST ${LIVE}`] = () => ({ on: false });
    btn(ask, "Turn off").click();
    await settle();
    expect(posts(LIVE)).toEqual([{ on: false, ids: [] }]);
    expect(el.textContent).toContain("Still selling: 60 SOLD at 9.70.");
    expect(el.textContent).not.toContain("Ended:");
  });

  it("turns nothing off while the stops that are on cannot be read", async () => {
    answers[`GET ${LIVE}`] = () => ({ on: true, open: [] });
    const el = await alpaca();
    answers[`GET ${LIVE}`] = () => ({ error: "The database is down." });
    (el.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await settle();
    expect(posts(LIVE)).toEqual([]);
    expect(el.textContent).toContain("The database is down: nothing was turned off.");
  });

  it("not read: no switch, and Try again reads it", async () => {
    answers[`GET ${LIVE}`] = () => ({ error: "Down." });
    const el = await alpaca();
    expect(el.querySelector('[role="switch"]')).toBeNull();
    answers[`GET ${LIVE}`] = () => ({ on: false, open: [] });
    btn(el, "Try again").click();
    await settle();
    expect(el.querySelector('[role="switch"]')!.getAttribute("aria-checked")).toBe("false");
  });

  it("Webull's is a switch of its own: its own password, address and stops, each with its account", async () => {
    const el = await card();
    const names = () => [...el.querySelectorAll('[role="switch"]')].map((x) => [x.getAttribute("aria-label") ?? x.textContent, x.getAttribute("aria-checked")]);
    expect(names().map((n) => n[1])).toEqual(["false", "false"]);
    expect(names()[0][0]).toContain("Alpaca");
    expect(names()[1][0]).toContain("Webull");
    const pw = field(el, "Screen password for Webull real-money stops");
    pw.value = "made-up";
    answers[`POST ${WLIVE}`] = () => ({ on: true, open: [] });
    const open = [{ ...row(4, "ABCD"), account: "wb-cash-1" }, { ...row(5, "ABCD"), account: "wb-cash-2" }];
    answers[`GET ${WLIVE}`] = () => ({ on: true, open });
    [...el.querySelectorAll("button")].filter((b) => b.textContent === "Turn on")[1].click();
    await settle();
    expect(posts(WLIVE)).toEqual([{ on: true, confirm: true, password: "made-up" }]);
    expect(posts(LIVE)).toEqual([]);
    expect(names().map((n) => n[1])).toEqual(["false", "true"]);
    (el.querySelectorAll('[role="switch"]')[1] as HTMLButtonElement).click();
    await settle();
    const ask = el.querySelector<HTMLElement>(".xl-ask:not([hidden])")!;
    expect([...ask.querySelectorAll("li")].map((x) => x.textContent)).toEqual(["Stop 9.80 · 100 ABCD · …\u2060sh-1", "Stop 9.80 · 100 ABCD · …\u2060sh-2"]);
    answers[`POST ${WLIVE}`] = () => ({ on: false, open: [] });
    btn(ask, "Turn off").click();
    await settle();
    expect(posts(WLIVE)[1]).toEqual({ on: false, ids: [4, 5] });
  });
});
