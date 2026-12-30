import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { changeLine, inSessionSpan, watchRow } from "../src/watchrow";
import { quoteHeader } from "../src/quoteHeader";
import { PROBED, mount, reset, server } from "./schwabstub";

let fs: any;
let css = "";
const src = (f: string) => fs.readFileSync(`${(globalThis as any).process.cwd()}/src/${f}`, "utf8") as string;
beforeAll(async () => {
  fs = await import(/* @vite-ignore */ "node:" + "fs");
  css = src("style.css");
});
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const et = (d: number, hh: number, mm = 0) => Date.UTC(2026, 11, d, hh + 5, mm);
const row = (q: any, phase: string, now?: number) =>
  watchRow({ symbol: "SPY", kind: "fund" }, q, { phase, on: false, ibkrFallback: false, pick: () => {}, remove: () => {}, listName: "One", now });

afterEach(() => reset());

describe("an old price on the watchlist", () => {
  const now = et(15, 11);
  const last = (q: object, phase = "regular") => row({ shown: 4.87, src: "made-up", heard: now, ...q }, phase, now).querySelector<HTMLElement>(".wl-last > *")!;

  it("is dim with a mark, and says how old on a press; a quiet one inside a minute is not", () => {
    expect(last({ age_s: 50 }).className).not.toContain("is-old");
    const old = last({ age_s: 130 });
    expect(old.className).toContain("is-old");
    expect(old.dataset.src).toBe("old 2 min. made-up");
  });
  it("outside regular hours its own time says little, but reads that stopped do", () => {
    expect(last({ age_s: 4000 }, "post").className).not.toContain("is-old");
    expect(last({ age_s: 1, heard: now - 60_000 }, "post").dataset.src).toBe("old 60 s. made-up");
  });
  it("has no mark where the source gives no time", () => {
    expect(last({ age_s: null }).className).not.toContain("is-old");
  });
});

describe("watchlist rows outside regular hours", () => {
  it("keeps the day change when the quote has no price for the session", () => {
    const el = row({ shown: 101.5, change_pct: 1.5, src: "Schwab's quotes" }, "pre");
    expect(el.textContent).not.toContain("Pre —");
    expect(el.querySelector(".wl-chg.up")?.textContent).toBe("▲ +1.50%");
    expect(changeLine({ change_pct: -2 }, "night").textContent).toBe("▼ -2.00%");
  });

  it("shows Schwab's own pre-market move only when the trade is in this morning's pre-market", () => {
    const q = { shown: 102, regular_last: 100, change_pct: 2, src: "Schwab's quotes" };
    const pre = row({ ...q, trade_time: et(15, 7) }, "pre", et(15, 8));
    expect(pre.querySelector(".wl-chg.up")?.textContent).toBe("▲ Pre +2.00%");
    const stale = row({ ...q, trade_time: et(14, 19, 30) }, "pre", et(15, 4, 30));
    expect(stale.textContent).not.toContain("Pre");
    expect(stale.querySelector(".wl-chg")?.textContent).toBe("▲ +2.00%");
    const flat = row({ ...q, shown: 100, trade_time: et(15, 7) }, "pre", et(15, 8));
    expect(flat.textContent).not.toContain("Pre");
  });

  it("puts a trade in a session only inside that session's own hours", () => {
    expect(inSessionSpan(et(15, 21), "night", et(15, 22))).toBe(true);
    expect(inSessionSpan(et(15, 21), "night", et(16, 2))).toBe(true);
    expect(inSessionSpan(et(15, 19, 30), "night", et(15, 22))).toBe(false);
    expect(inSessionSpan(et(14, 21), "night", et(16, 2))).toBe(false);
    expect(inSessionSpan(et(15, 17), "post", et(15, 18))).toBe(true);
    expect(inSessionSpan(et(15, 7), "post", et(15, 18))).toBe(false);
    expect(inSessionSpan(undefined, "pre", et(15, 8))).toBe(false);
  });

  it("never calls a trade from regular hours After", () => {
    const q = { shown: 102, regular_last: 100, change_pct: 2, src: "Schwab's quotes" };
    expect(inSessionSpan(et(15, 10), "post", et(15, 18))).toBe(false);
    expect(inSessionSpan(et(15, 15, 59), "post", et(15, 18))).toBe(false);
    expect(inSessionSpan(et(15, 16), "post", et(15, 18))).toBe(true);
    const late = row({ ...q, trade_time: et(15, 15, 59) }, "post", et(15, 18));
    expect(late.textContent).not.toContain("After");
    expect(late.querySelector(".wl-chg")?.textContent).toBe("▲ +2.00%");
    const after = row({ ...q, trade_time: et(15, 16, 30) }, "post", et(15, 18));
    expect(after.querySelector(".wl-chg.up")?.textContent).toBe("▲ After +2.00%");
  });
});

describe("quote header", () => {
  it("leaves out Avg vol and Market cap and keeps the other stats blank when missing", () => {
    const el = quoteHeader({ last: 8, prev_close: 10, src: "trade" }, null);
    expect(el.querySelector('[data-stat="Avg vol"]')).toBeNull();
    expect(el.querySelector('[data-stat="Market cap"]')).toBeNull();
    expect(el.querySelector('[data-stat="52w high"] .num')?.textContent).toBe("");
    const withRvol = quoteHeader({ last: 8, prev_close: 10, volume: 12_500_000, avg_vol_20d: 2_500_000, rel_vol: 5, src: "trade" }, null);
    expect(withRvol.querySelector('[data-stat="Avg vol"]')).toBeNull();
    expect(withRvol.querySelector('[data-stat="Market cap"]')).toBeNull();
    const rvolEl = withRvol.querySelector('[data-stat="Vol"] .qh-rvol');
    expect(rvolEl?.textContent).toBe("5x");
    expect(rvolEl?.classList.contains("cv-rvol-hot")).toBe(true);
  });

  it("labels a price Night only when its trade is from tonight's overnight session", () => {
    const q = { last: 8, regular_last: 10, prev_close: 10, src: "trade" };
    expect(quoteHeader({ ...q, trade_time: et(15, 19, 30) }, "night", et(15, 22)).querySelector(".qh-session")?.textContent).toBe("Night —");
    expect(quoteHeader({ ...q }, "night", et(15, 22)).querySelector(".qh-session")?.textContent).toBe("Night —");
    expect(quoteHeader({ ...q, trade_time: et(15, 21) }, "night", et(15, 22)).querySelector(".qh-session")?.textContent).toContain("Night 8.00");
    expect(quoteHeader({ ...q, trade_time: et(15, 15, 59) }, "post", et(15, 18)).querySelector(".qh-session")?.textContent).toBe("After —");
    expect(quoteHeader({ ...q, trade_time: et(15, 17) }, "post", et(15, 18)).querySelector(".qh-session")?.textContent).toContain("After 8.00");
  });

  it("is cleared at once when the chart leaves the symbol", async () => {
    server();
    const { v, host } = mount(PROBED);
    await v.show("SPY");
    await tick();
    expect(host.querySelector<HTMLElement>(".qh-host")!.hidden).toBe(false);
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    void v.show("QQQ");
    await tick();
    expect(host.querySelector<HTMLElement>(".qh-host")?.hidden ?? true).toBe(true);
    expect(host.querySelector(".quote-header")).toBeNull();
    v.dispose();
  });
});

describe("layout styles", () => {
  it("lets the keyboard reach a watchlist row's remove button", () => {
    expect(css).not.toMatch(/\.wl-row \.x \{ visibility: hidden/);
    expect(css).toContain(".wl-row .x { opacity: 0; }");
    expect(css).toMatch(/\.wl-row:focus-within \.x/);
    expect(css).toMatch(/\.wl-row \.x:focus-visible/);
  });

  it("gives the tape the spacer's room", () => {
    expect(css).toContain("nav.fkeys .wtape:not([hidden]) + .spacer { display: none; }");
  });

  it("counts a stacked chart's own symbol and settings against the budget", () => {
    expect(src("pages/workspace.ts")).toContain("budgetProblemFor(panel, stack ? { ...stack.state, symbol: stack.symbol } : { symbol })");
  });

  it("says the watchlist keeps the day's change when the quote has no price for the session", () => {
    const text = src("pages/workspace.ts");
    expect(text).toContain("else the day's change");
    expect(text).not.toContain("else a dash");
  });
});
