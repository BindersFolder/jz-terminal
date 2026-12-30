// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  ACTIVE_BROKER_KEY,
  BROKER_EVENT,
  LAST_TRADING_BROKER_KEY,
  TRADE_PRICE_EVENT,
  getActiveBroker,
  getLastTradingBroker,
  getSavedAccountForBroker,
  onActiveBroker,
  pickBrokerAccount,
  setActiveBroker,
  setSavedAccountForBroker,
} from "../src/activeBroker";

describe("activeBroker", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("defaults to webull instead of schwab or ibkr", () => {
    expect(getActiveBroker()).toBe("webull");
    expect(getLastTradingBroker()).toBe("webull");
  });

  it("persists broker selection and syncs chart.source by default", () => {
    const seen: string[] = [];
    const off = onActiveBroker((b) => seen.push(b));
    setActiveBroker("alpaca");
    expect(localStorage.getItem(ACTIVE_BROKER_KEY)).toBe("alpaca");
    expect(localStorage.getItem(LAST_TRADING_BROKER_KEY)).toBe("alpaca");
    expect(localStorage.getItem("chart.source")).toBe(JSON.stringify("alpaca"));
    expect(getActiveBroker()).toBe("alpaca");
    expect(seen).toEqual(["alpaca"]);

    setActiveBroker("moomoo", { syncChart: true });
    expect(getActiveBroker()).toBe("moomoo");
    expect(getLastTradingBroker()).toBe("alpaca");
    expect(localStorage.getItem("chart.source")).toBe(JSON.stringify("moomoo"));
    off();
  });

  it("dispatches BROKER_EVENT and filters accounts LIVE-first by active broker", () => {
    const events: any[] = [];
    const listener = (e: Event) => events.push((e as CustomEvent).detail);
    window.addEventListener(BROKER_EVENT, listener);
    setActiveBroker("schwab");
    window.removeEventListener(BROKER_EVENT, listener);

    expect(events).toEqual([{ broker: "schwab", syncChart: true }]);

    const accounts = [
      { key: "wb-paper", broker: "Webull", live: false, read: true, available: 100000 },
      { key: "wb-live", broker: "Webull", live: true, read: true, available: 500 },
      { key: "sw-live", broker: "Schwab", live: true, read: true, available: 200 },
    ];
    expect(pickBrokerAccount(accounts, "webull", null)?.key).toBe("wb-live");
    expect(pickBrokerAccount(accounts, "schwab", null)?.key).toBe("sw-live");

    setSavedAccountForBroker("webull", "wb-paper");
    expect(getSavedAccountForBroker("webull")).toBe("wb-paper");
    expect(pickBrokerAccount(accounts, "webull", getSavedAccountForBroker("webull"))?.key).toBe("wb-paper");
  });

  it("supports TRADE_PRICE_EVENT dispatch between L2 and Quick Trade", () => {
    const fn = vi.fn();
    window.addEventListener(TRADE_PRICE_EVENT, fn);
    window.dispatchEvent(new CustomEvent(TRADE_PRICE_EVENT, { detail: { symbol: "SKIL", price: 5.31, side: "ask" } }));
    window.removeEventListener(TRADE_PRICE_EVENT, fn);
    expect(fn).toHaveBeenCalledTimes(1);
  });
});
