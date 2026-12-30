import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PhoneDo } from "../src/phone/views";

let to: PhoneDo;
const strips: HTMLElement[] = [];
vi.mock("../src/phone/scan", () => ({ scanView: (_: HTMLElement, t: PhoneDo) => ((to = t), () => {}) }));
vi.mock("../src/phone/welcome", () => ({ welcome: () => {} }));
vi.mock("../src/phone/trade", () => ({ pickSymbol: (s: string) => void picked.push(s), tradeView: (_: HTMLElement, __: PhoneDo, side?: string) => (sides.push(side), () => {}) }));
vi.mock("../src/money", async (real) => ({
  ...(await real<typeof import("../src/money")>()),
  moneyStrip: () => {
    const el = document.createElement("div");
    el.className = "money-strip";
    strips.push(el);
    return el;
  },
}));
const picked: string[] = [];
const sides: (string | undefined)[] = [];

import { phoneShell } from "../src/phone/shell";
import { LEAVE } from "../src/orderreq";

const went: string[] = [];
let app: HTMLElement;
function open(path: string) {
  window.dispatchEvent(new CustomEvent(LEAVE));
  history.replaceState(null, "", path);
  phoneShell(app, { go: (p) => void went.push(p), logout: () => {}, pages: new Proxy({}, { get: () => () => {} }) as any });
}

beforeEach(() => {
  app = document.createElement("div");
  document.body.replaceChildren(app);
  document.head.innerHTML = "";
  went.length = picked.length = sides.length = strips.length = 0;
  vi.stubGlobal("fetch", async () => new Response("{}", { status: 200 }));
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
});
afterEach(() => vi.unstubAllGlobals());

describe("the phone's frame", () => {
  it("opens no order sheet for a symbol the Trade tab would refuse: it would be the last symbol's", () => {
    open("/phone/scan");
    for (const s of ["", "AB CD", "ABC$", "TOOLONGSYMBOL12345"]) to.trade(s, "buy");
    expect(picked).toEqual([]);
    expect(went).toEqual([]);
    open("/phone");
    expect(sides).toEqual([undefined]);
    open("/phone/scan");
    to.trade("abcd", "buy");
    expect(picked).toEqual(["abcd"]);
    expect(went).toEqual(["/phone"]);
    open("/phone");
    expect(sides).toEqual([undefined, "buy"]);
  });

  it("reads the accounts on every tab with one strip, unseen", () => {
    for (const p of ["/phone/scan", "/phone", "/phone/more", "/phone/scan"]) {
      open(p);
      const seen = app.querySelectorAll(".money-strip");
      expect(seen).toHaveLength(1);
      expect(seen[0].closest<HTMLElement>("[hidden]")).not.toBeNull();
    }
    expect(strips).toHaveLength(1);
  });

  it("is a Home Screen app, marked once", () => {
    open("/phone/scan");
    open("/phone");
    expect(document.head.querySelectorAll('link[rel="manifest"]')).toHaveLength(1);
  });

  it.each([
    ["/phone/", "/phone", "Trade"],
    ["/phone/scan/", "/phone/scan", "Scan"],
    ["/phone/options", "/phone", "Trade"],
    ["/phone/?symbol=ABCD", "/phone", "Trade"],
    ["/", "/phone", "Trade"],
    ["/daytrade", "/phone", "Trade"],
    ["/scanner?source=x", "/phone/scan?source=x", "Scan"],
    ["/accounts", "/phone/accounts", "Accounts"],
    ["/holdings/", "/phone/accounts", "Accounts"],
    ["/askj", "/phone/askj?tab=chat", "AskJ"],
    ["/w/chart?symbol=LMNO", "/phone", "Trade"],
    ["/no-such-page", "/phone", "Trade"],
    ["/options/?symbol=ABCD", "/options?symbol=ABCD", "More"],
    ["/ticket", "/ticket", "More"],
  ])("%s is shown as %s, under %s", (at, shown, tab) => {
    open(at);
    expect(location.pathname + location.search).toBe(shown);
    expect(app.querySelector('.ph-nav [aria-current="page"]')?.textContent).toBe(tab);
    // Only a page of the full layout's own is drawn under the back button.
    expect(app.querySelector(".ph-back b")?.textContent ?? null).toBe(tab === "More" ? (shown.startsWith("/options") ? "Options" : "Ticket") : null);
    if (at.includes("symbol=") && tab === "Trade") expect(picked).toEqual([at.split("=")[1]]);
  });
});
