import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { exitTrouble } from "../src/exitlines";
import { setBusFactory } from "../src/windows";

// The stops at places no ticket on the page shows: one read for all windows, and one not heard for long is said.

const row = (over: any = {}) => ({
  id: 7, mode: "live", symbol: "SPY", status: "on", version: 3, qty: "200", entry: "10.00", stop: { kind: "price", value: "9.60", price: "9.60" }, target: null, sale: "market", no_lower: null, floor: "8.64",
  watch: "yes", watch_words: "Watched by your server", checked_at: new Date().toISOString(), bid: "9.90", src: null, selling: null, words: "On.", since: new Date().toISOString(), ...over,
});
type Away = typeof import("../src/chartOrders").exitsAway;
let asked: string[] = [];
let answer: () => any = () => ({ on: true, open: [row()] });
let ends: (() => void)[] = [];

beforeEach(() => {
  vi.useFakeTimers();
  asked = [];
  answer = () => ({ on: true, open: [row()] });
  vi.stubGlobal("fetch", async (path: string) => {
    asked.push(path);
    const a = answer();
    return new Response(JSON.stringify(a ?? { error: "down" }), { status: a ? 200 : 502 });
  });
});
afterEach(() => {
  ends.splice(0).forEach((f) => f());
  setBusFactory(null);
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** Each window has its own copy of the page's code, joined by the browser's channel. */
const hears: ((m: any) => void)[] = [];
async function windowed(): Promise<Away> {
  vi.resetModules();
  const { setBusFactory: set } = await import("../src/windows");
  const mine: ((m: any) => void)[] = [];
  set(() => ({ post: (m) => hears.filter((f) => !mine.includes(f)).forEach((f) => f(structuredClone(m))), on: (f) => (mine.push(f), hears.push(f), () => {}) }));
  ends.push(() => void hears.splice(0));
  return (await import("../src/chartOrders")).exitsAway;
}
const use = (make: Away) => {
  const a = make(() => {});
  ends.push(() => a.stop());
  return a;
};
const wait = (s: number) => vi.advanceTimersByTimeAsync(s * 1000);
const words = (a: { rows(): any[] }) => a.rows().map((r) => exitTrouble(r));

describe("the stops elsewhere", () => {
  it("are read once every 10 seconds by all windows together, and by none that wants none", async () => {
    const [one, two] = [use(await windowed()), use(await windowed())];
    await wait(30);
    expect(asked).toEqual([]);
    one.want(["alpaca-live"]);
    await wait(3);
    two.want(["alpaca-live"]);
    await wait(57);
    expect(asked.length).toBeGreaterThanOrEqual(5);
    expect(asked.length).toBeLessThanOrEqual(7);
    expect([one.rows().length, two.rows().length]).toEqual([1, 1]);
    one.want([]);
    two.want([]);
    const n = asked.length;
    await wait(60);
    expect([asked.length, one.rows()]).toEqual([n, []]);
  });

  it("a window left open goes on reading when the other one is closed", async () => {
    const [one, two] = [use(await windowed()), use(await windowed())];
    one.want(["webull-live"]);
    await wait(1);
    two.want(["webull-live"]);
    await wait(20);
    one.stop();
    const n = asked.length;
    await wait(40);
    expect(asked.length).toBeGreaterThanOrEqual(n + 3);
  });

  it("one not read, or not checked by the server, for a minute and a half no longer counts as watched", async () => {
    const a = use(await windowed());
    a.want(["alpaca-live"]);
    await wait(30);
    expect(words(a)).toEqual([null]);
    answer = () => null;
    await wait(60);
    expect(words(a)).toEqual([null]);
    await wait(60);
    expect(words(a)[0]).toMatch(/^NOT CHECKED since /);
    answer = () => ({ on: true, open: [row()] });
    await wait(11);
    expect(words(a)).toEqual([null]);
    // Answered, with a check that stands still.
    const at = new Date().toISOString();
    answer = () => ({ on: true, open: [row({ checked_at: at })] });
    await wait(120);
    expect(words(a)[0]).toMatch(/^NOT CHECKED since /);
  });

  it("a stop waiting for its buy and a target being sold have no check of their own: they are well as long as they are read", async () => {
    const a = use(await windowed());
    const at = new Date().toISOString();
    answer = () => ({ on: true, open: [row({ status: "waiting", qty: "0", checked_at: null, watch_words: "Starts when your buy fills" }), row({ id: 8, status: "selling", selling: { kind: "target", qty: "200", price: "11.00" }, target: { kind: "price", value: "11.00", price: "11.00" }, checked_at: at, since: at })] });
    a.want(["alpaca-live"]);
    await wait(200);
    expect(words(a)).toEqual([null, null]);
    answer = () => null;
    await wait(110);
    expect(words(a)[0]).toBe("NOT CHECKED");
  });

  it("nothing is read once the column is closed, whatever still asks", async () => {
    const a = use(await windowed());
    a.stop();
    a.want(["alpaca-live"]);
    await wait(60);
    expect(asked).toEqual([]);
  });

  it("an answer without its list says nothing of the stops, and a stop that ended goes", async () => {
    const a = use(await windowed());
    a.want(["alpaca-paper"]);
    answer = () => ({ on: true, mode: "paper", orders: [], exits: [row({ mode: "paper", status: "needs_you" })] });
    await wait(10);
    expect(asked[0]).toBe("/api/alpaca/ticket");
    expect(words(a)).toEqual(["NEEDS YOU"]);
    answer = () => ({ on: true, mode: "paper", orders: [] });
    await wait(10);
    expect(words(a)).toEqual(["NEEDS YOU"]);
    answer = () => ({ on: true, mode: "paper", orders: [], exits: [] });
    await wait(10);
    expect(a.rows()).toEqual([]);
  });
});
