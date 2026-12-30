// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ticketPrice } from "../src/ticketprice";
import { setServerPhase } from "../src/tradinghours";

const NOW = Date.parse("2026-12-23T15:35:00Z"); // 10:35 AM New York, a Wednesday
let answers: Record<string, any> = {};
let asked: string[] = [];
let made: ReturnType<typeof ticketPrice>[] = [];
let [symbol, broker] = ["ABCD", "alpaca"];
let changed = 0;

const alpaca = (age_s: number | null, over: any = {}) => () => ({ stream_connected: true, quotes: [{ symbol, last: 4.87, close: 2.19, bid: 4.86, ask: 4.88, ...(age_s === null ? {} : { last_trade_ms: NOW - age_s * 1000 }), ...over }] });
const schwab = (over: any = {}) => ({ symbol: "ABCD", last: 5.1, prev_close: 2.19, realtime: true, age_s: 0, stream_connected: true, phase: "regular", ...over });

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  setServerPhase("regular");
  [answers, asked, symbol, broker, changed] = [{}, [], "ABCD", "alpaca", 0];
  vi.stubGlobal("fetch", async (path: string) => {
    const key = String(path).split("?")[0];
    asked.push(key);
    const a = answers[key];
    return new Response(JSON.stringify(a === undefined ? { error: "off" } : typeof a === "function" ? a() : a), { status: a === undefined ? 404 : 200 });
  });
});
afterEach(() => {
  made.splice(0).forEach((p) => p.dispose());
  vi.unstubAllGlobals();
  vi.useRealTimers();
  setServerPhase(null);
  document.body.replaceChildren();
});

async function open() {
  const p = ticketPrice({ symbol: () => symbol, broker: () => broker, changed: () => changed++ });
  made.push(p);
  document.body.append(p.el);
  p.update();
  await vi.advanceTimersByTimeAsync(5);
  return p;
}
const text = (cls: string) => document.querySelector(cls)!.textContent;
const old = () => [document.querySelector(".qt-price")!.classList.contains("price-old"), text(".qt-old")];

it("shows the price with the day's change under it, from the ticket's own broker first", async () => {
  answers["/api/alpaca/quotes"] = alpaca(1);
  answers["/api/schwab/quote"] = schwab();
  const p = await open();
  expect([text(".qt-last"), text(".qt-chg")]).toEqual(["4.87", "+2.68 +122.37%"]);
  expect([p.now(), asked]).toEqual([{ price: 4.87, old: false }, ["/api/alpaca/quotes"]]);
  document.body.replaceChildren();
  broker = "webull";
  await open();
  expect(text(".qt-last")).toBe("5.10");
});

it("on a live stream a price that stands for 60 seconds is quiet, not old; past that it is marked, and so is what it is counted in", async () => {
  answers["/api/alpaca/quotes"] = alpaca(20);
  const p = await open();
  expect(old()).toEqual([false, ""]);
  await vi.advanceTimersByTimeAsync(35_000);
  expect(old()).toEqual([false, ""]);
  const was = changed;
  await vi.advanceTimersByTimeAsync(10_000);
  expect(old()).toEqual([true, expect.stringMatching(/^old/)]);
  expect(p.now()).toEqual({ price: 4.87, old: true });
  expect(changed).toBeGreaterThan(was);
});

it("with no stream the same age is old at once, and a price with no time of its own gets no mark and no guess", async () => {
  answers["/api/alpaca/quotes"] = () => ({ ...alpaca(40)(), stream_connected: false });
  await open();
  expect(old()[0]).toBe(true);
  document.body.replaceChildren();
  answers["/api/alpaca/quotes"] = alpaca(null);
  await open();
  expect(old()).toEqual([false, ""]);
});

it("outside regular hours a price that stands is not marked: the time it carries stands beside the change, dim, and today's or its day", async () => {
  setServerPhase("post");
  for (const [age, words] of [[30, ""], [2700, "9:50 AM"], [86400, "Dec 22"]] as const) {
    answers["/api/alpaca/quotes"] = alpaca(age);
    const p = await open();
    expect([old()[0], text(".qt-old")!.replace(/\s/g, " "), document.querySelector(".qt-old")!.classList.contains("is-time")]).toEqual([false, words, true]);
    expect(p.now()!.old).toBe(false);
    document.body.replaceChildren();
  }
  answers["/api/alpaca/quotes"] = alpaca(null);
  await open();
  expect(old(), "no time, no guess").toEqual([false, ""]);
});

it("reads on while it shows, and when no answer comes any more the price it holds says so", async () => {
  answers["/api/alpaca/quotes"] = alpaca(0);
  await open();
  await vi.advanceTimersByTimeAsync(5000);
  expect(asked.length).toBeGreaterThan(3);
  delete answers["/api/alpaca/quotes"];
  await vi.advanceTimersByTimeAsync(15_000);
  expect([text(".qt-last"), old()[0]]).toEqual(["4.87", true]);
});

it("another symbol never stands under the price of the one before it", async () => {
  answers["/api/alpaca/quotes"] = alpaca(0);
  const p = await open();
  symbol = "EFGH";
  delete answers["/api/alpaca/quotes"];
  p.update();
  await vi.advanceTimersByTimeAsync(5);
  expect([text(".qt-last"), text(".qt-chg"), p.now()]).toEqual(["–", "", null]);
});
