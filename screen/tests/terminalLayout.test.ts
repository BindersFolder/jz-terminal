import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { listedPages, keyFor, listAddon } from "../src/nav";
import { watchPanel } from "../src/pages/workspace";
import { moomooBox } from "../src/moomoo";
import { dressAlpaca, dressWebull } from "../src/pages/oneticket";
import { PROBED, mount, quotes, reset, server } from "./schwabstub";

const ok = (data: unknown) => new Response(JSON.stringify(data), { status: 200 });
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const change = (select: HTMLSelectElement, value: string) => {
  select.value = value;
  select.dispatchEvent(new Event("change", { bubbles: true }));
};

afterEach(() => {
  reset();
  listAddon("/daytrade", false);
  listAddon("/holdings", false);
});

it("reaches every listed page from an icon, its tabs and the list in the top bar, with a distinct icon each, and the same hotkeys", async () => {
  const { pageRail, pageTabs } = await import("../src/rail");
  const { pagesList } = await import("../src/pagesmenu");
  for (const on of [false, true]) {
    listAddon("/daytrade", on);
    listAddon("/holdings", on);
    const nav = pageRail("/accounts", document.createElement("button"));
    const links = [...nav.querySelectorAll("a")];
    const all = new Set(listedPages().map((p) => p.path));
    expect(new Set([...pagesList().querySelectorAll("a")].map((a) => a.pathname))).toEqual(all);
    const reached = [...links, ...pageRail("/strategies").querySelectorAll("a")].flatMap((a) => [a.pathname, ...[...pageTabs(a.pathname === "/" ? "/ticket" : a.pathname).querySelectorAll("a")].map((t) => t.pathname)]);
    expect(new Set(reached)).toEqual(all);
    expect(nav.querySelectorAll('[aria-current="page"]')).toHaveLength(1);
    expect(nav.querySelector('[aria-current="page"]')?.textContent).toBe("Accounts");
    expect(new Set(links.map((a) => a.querySelector("svg path")?.getAttribute("d"))).size).toBe(links.length);
    for (const a of links) {
      expect(a.textContent).toMatch(/^\w+( trade)?$/);
      expect(a.dataset.nav).toBe("1");
      expect(a.getAttribute("aria-keyshortcuts")).toBe(keyFor(a.pathname));
    }
  }
});

describe("watchlist and tape", () => {
  it("shares the panel read across two lists, marks gaps, and keeps the tape pick without asking again", async () => {
    const { watchTape } = await import("../src/watchTape");
    const tape = watchTape();
    localStorage.setItem("ws.list.source", "moomoo");
    const item = { symbol: "ABC", name: "A & B", kind: "stock" };
    const lists = [{ id: 1, name: "One", items: [item] }, { id: 2, name: "Two", items: [item, { symbol: "XYZ", kind: "fund" }] }];
    const fetch = vi.fn(async (url: string) => url === "/api/watchlists" ? ok({ lists }) :
      ok({ quotes: { ABC: { shown: 10, pre: 11, after: 9, overnight: 10.25, source: "moomoo", src: "stock quote", state: "delayed" } } }));
    vi.stubGlobal("fetch", fetch);
    const pick = vi.fn();
    const w = watchPanel({ list: 1, symbol: () => "ABC", pick, onList: vi.fn(), tape });
    document.body.append(w.el, tape.el);
    await w.ready;
    await tick();
    w.setPhase("pre");
    expect(tape.el.hidden).toBe(true);
    const row = w.el.querySelector(".wl-row")!;
    expect(row.querySelector(".wl-name")?.textContent).toBe("A & B");
    expect(row.querySelector(".wl-flag")?.textContent).toContain("D");
    expect(row.querySelector(".up")?.textContent).toContain("Pre +10.00%");
    expect(row.querySelector(".wl-last")?.textContent).toBe("10.00");
    row.querySelector<HTMLButtonElement>("button.sym")!.click();
    expect(pick).toHaveBeenCalledWith("ABC");
    const select = w.el.querySelector<HTMLSelectElement>('select[aria-label="Tape list"]')!;
    change(select, "2");
    expect(tape.el.hidden).toBe(false);
    expect(tape.el.querySelector("time")?.textContent).toMatch(/\d+:\d+:\d+/);
    expect(tape.el.textContent).toContain("XYZ");
    expect(tape.el.textContent).toContain("—");
    expect(tape.el.querySelector(".up")?.textContent).toContain("Pre +10.00%");
    w.setPhase("night");
    expect(tape.el.textContent).toContain("Night +2.50%");
    w.setPhase("post");
    expect(tape.el.querySelector(".down")?.textContent).toContain("After -10.00%");
    expect(tape.el.querySelector("[data-src]")?.getAttribute("data-src")).toContain("stock quote");
    const restored = watchTape();
    expect(restored.selection()).toBe(2);
    restored.stop();
    change(select, "");
    expect(tape.el.hidden).toBe(true);
    expect(fetch.mock.calls.map(([url]) => url)).toEqual(["/api/picks", "/api/watchlists", "/api/moomoo/quotes?symbols=ABC"]);
    w.stop();
    tape.stop();
  });

  it("does not invent an extended price or percentage from the day's change", async () => {
    const { quoteHeader } = await import("../src/quoteHeader");
    const el = quoteHeader({ last: 8, prev_close: 10, change_pct: -20, src: "trade" }, "night");
    expect(el.querySelector(".qh-session")?.textContent).toBe("Night —");
    expect(el.querySelector(".qh-last")?.textContent).toContain("8.00");
    expect(el.querySelector('[data-stat="Market cap"]')).toBeNull();
    expect(el.querySelector('[data-stat="52w low"] .num')?.textContent).toBe("");
    expect(el.querySelector('[data-stat="Prev close"] [data-src]')?.textContent).toBe("10.00");
  });
});

describe("ticker tape", () => {
  const lists = [{ id: 7, name: "Seven", items: [{ symbol: "ABC", kind: "stock" }, { symbol: "XYZ", kind: "fund" }] }];
  const quotes = { ABC: { shown: 10, change_pct: 5, src: "stock quote" }, XYZ: { shown: 2.5, change_pct: -1, src: "stock quote" } };

  afterEach(() => vi.restoreAllMocks());

  it("skips hidden clock writes and stops ticking after removal", async () => {
    const { watchTape } = await import("../src/watchTape");
    vi.useFakeTimers();
    try {
      const visible = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
      const tape = watchTape();
      const time = tape.el.querySelector("time")!;
      expect(time.dateTime).toBeTruthy();
      const writes = vi.spyOn(time, "setAttribute");
      document.body.append(tape.el);
      vi.advanceTimersByTime(1000);
      expect(writes).not.toHaveBeenCalled();
      tape.select(7);
      tape.feed({}, { lists, quotes, phase: null });
      expect(writes).toHaveBeenCalledTimes(1);
      visible.mockReturnValue(true);
      vi.advanceTimersByTime(1000);
      expect(writes).toHaveBeenCalledTimes(1);
      visible.mockReturnValue(false);
      vi.advanceTimersByTime(1000);
      expect(writes).toHaveBeenCalledTimes(2);
      tape.el.remove();
      vi.advanceTimersByTime(1000);
      expect(writes).toHaveBeenCalledTimes(2);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("moves at one pace from its own width, pauses under the pointer, and sits still under reduced motion", async () => {
    const { watchTape } = await import("../src/watchTape");
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    const rect = vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ width: 1200 } as DOMRect);
    const tape = watchTape();
    document.body.append(tape.el);
    tape.select(7);
    tape.feed({}, { lists, quotes, phase: null });
    const track = tape.el.querySelector<HTMLElement>(".wt-track")!;
    const secs = () => Number.parseFloat(track.style.getPropertyValue("--wt-secs"));
    expect(track.classList.contains("scrolling")).toBe(true);
    const first = secs();
    expect(first).toBeGreaterThan(0);
    rect.mockReturnValue({ width: 2400 } as DOMRect);
    tape.feed({}, { lists, quotes, phase: null });
    expect(secs()).toBeCloseTo(first * 2);
    const sets = tape.el.querySelectorAll(".wt-set");
    expect(sets).toHaveLength(2);
    expect([...sets[0].querySelectorAll("button.wt-sym")].map((b) => b.textContent)).toEqual(["ABC", "XYZ"]);
    expect(sets[0].querySelector("button.wt-sym")?.hasAttribute("tabindex")).toBe(false);
    expect(sets[1].getAttribute("aria-hidden")).toBe("true");
    expect(sets[1].hasAttribute("inert")).toBe(false);
    expect([...sets[1].querySelectorAll("button.wt-sym")].map((b) => b.getAttribute("tabindex"))).toEqual(["-1", "-1"]);
    const opened: string[] = [];
    const onSym = (e: Event) => opened.push(String((e as CustomEvent).detail));
    window.addEventListener("station:symbol", onSym);
    sets[1].querySelector<HTMLButtonElement>("button.wt-sym")!.click();
    window.removeEventListener("station:symbol", onSym);
    expect(opened).toEqual(["ABC"]);
    tape.el.dispatchEvent(new Event("mouseenter"));
    expect(tape.el.dataset.paused).toBe("true");
    tape.el.dispatchEvent(new Event("mouseleave"));
    expect(tape.el.dataset.paused).toBe("false");
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q.includes("prefers-reduced-motion: reduce") }));
    tape.feed({}, { lists, quotes, phase: null });
    expect(track.classList.contains("scrolling")).toBe(false);
    expect(tape.el.querySelectorAll(".wt-set")).toHaveLength(1);
    expect(fetch).not.toHaveBeenCalled();
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/\.wtape:hover \.wt-track[^{]*\{[^}]*animation-play-state: paused/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\) \{\s*\.wt-view \{ overflow-x: auto; \}\s*\.wt-track\.scrolling \{ animation: none; \}/);
    tape.stop();
  });

  it("keeps its nodes and focus on a quote refresh, and re-times only when the width really changes", async () => {
    const { watchTape } = await import("../src/watchTape");
    const rect = vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ width: 1200 } as DOMRect);
    const tape = watchTape();
    document.body.append(tape.el);
    tape.select(7);
    tape.feed({}, { lists, quotes, phase: null });
    const track = tape.el.querySelector<HTMLElement>(".wt-track")!;
    const secs = () => Number.parseFloat(track.style.getPropertyValue("--wt-secs"));
    const nums = () => [...tape.el.querySelectorAll(".wt-set")[0].querySelectorAll(".num")];
    const first = tape.el.querySelector<HTMLButtonElement>("button.wt-sym")!;
    first.focus();
    const children = [...track.children];
    const shown = nums();
    expect(shown.map((n) => n.textContent)).toEqual(["10.00", "▲ +5.00%", "2.50", "▼ -1.00%"]);
    const kept = secs();
    const native = (Element.prototype as any).getAnimations;
    const anim = {
      currentTime: 5000,
      effect: { getComputedTiming: () => ({ progress: 0.25, duration: Number.parseFloat(track.style.getPropertyValue("--wt-secs")) * 1000 }) },
    };
    (Element.prototype as any).getAnimations = () => [anim];
    tape.feed({}, { lists, quotes: { ABC: { shown: 11, change_pct: 6, src: "stock quote" }, XYZ: quotes.XYZ }, phase: null });
    expect(track.children).toHaveLength(children.length);
    expect([...track.children].every((c, n) => c === children[n])).toBe(true);
    expect(nums().every((n, i) => n === shown[i])).toBe(true);
    expect(nums().map((n) => n.textContent)).toEqual(["11.00", "▲ +6.00%", "2.50", "▼ -1.00%"]);
    expect(document.activeElement).toBe(first);
    expect(secs()).toBe(kept);
    rect.mockReturnValue({ width: 1201 } as DOMRect);
    tape.feed({}, { lists, quotes, phase: null });
    expect(secs()).toBe(kept);
    rect.mockReturnValue({ width: 2400 } as DOMRect);
    tape.feed({}, { lists, quotes, phase: null });
    expect(secs()).toBeCloseTo(kept * 2);
    expect(anim.currentTime).toBe(10000);
    if (native) (Element.prototype as any).getAnimations = native;
    else delete (Element.prototype as any).getAnimations;
    tape.stop();
  });

  it("keeps every button of a copy out of the tab order, through a refresh", async () => {
    const { watchTape } = await import("../src/watchTape");
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ width: 1200 } as DOMRect);
    const tape = watchTape();
    document.body.append(tape.el);
    tape.select(7);
    tape.feed({}, { lists, quotes, phase: null });
    const copyButtons = () => [...tape.el.querySelectorAll(".wt-set")].slice(1).flatMap((s) => [...s.querySelectorAll("button")]);
    expect(copyButtons().length).toBeGreaterThan(2);
    expect(copyButtons().some((b) => b.classList.contains("sourced"))).toBe(true);
    expect(copyButtons().every((b) => b.getAttribute("tabindex") === "-1")).toBe(true);
    tape.feed({}, { lists, quotes: { ABC: { shown: 11, change_pct: 6, src: "stock quote" }, XYZ: quotes.XYZ }, phase: null });
    expect(copyButtons().every((b) => b.getAttribute("tabindex") === "-1")).toBe(true);
    const first = tape.el.querySelectorAll(".wt-set")[0];
    expect([...first.querySelectorAll("button")].some((b) => b.hasAttribute("tabindex"))).toBe(false);
    tape.stop();
  });

  it("shows no tape for a chosen list with nothing in it", async () => {
    const { watchTape } = await import("../src/watchTape");
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ width: 1200 } as DOMRect);
    const tape = watchTape();
    document.body.append(tape.el);
    tape.select(9);
    tape.feed({}, { lists: [{ id: 9, name: "Empty", items: [] }], quotes: {}, phase: null });
    expect(tape.el.hidden).toBe(true);
    expect(tape.el.querySelectorAll(".wt-set")).toHaveLength(0);
    expect(tape.el.querySelector(".wt-track")!.classList.contains("scrolling")).toBe(false);
    tape.feed({}, { lists, quotes, phase: null });
    tape.select(7);
    expect(tape.el.hidden).toBe(false);
    tape.stop();
  });

  it("leaves no stray space when a price goes away and comes back", async () => {
    const { watchTape } = await import("../src/watchTape");
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ width: 1200 } as DOMRect);
    const tape = watchTape();
    document.body.append(tape.el);
    tape.select(7);
    const item = () => tape.el.querySelector(".wt-set .wt-item")!;
    tape.feed({}, { lists, quotes, phase: null });
    const before = item().childNodes.length;
    for (let n = 0; n < 3; n++) {
      tape.feed({}, { lists, quotes: { XYZ: quotes.XYZ }, phase: null });
      tape.feed({}, { lists, quotes, phase: null });
    }
    expect(item().childNodes.length).toBe(before);
    tape.stop();
  });

  it("repeats a short list until it fills the strip", async () => {
    const { watchTape } = await import("../src/watchTape");
    const tape = watchTape();
    document.body.append(tape.el);
    tape.select(7);
    tape.feed({}, { lists, quotes, phase: null });
    const widths = (el: Element) => ({ width: el.classList.contains("wt-view") ? 500 : 100 } as DOMRect);
    tape.el.querySelector(".wt-view")!.getBoundingClientRect = () => widths(tape.el.querySelector(".wt-view")!);
    tape.el.querySelector(".wt-set")!.getBoundingClientRect = () => widths(tape.el.querySelector(".wt-set")!);
    tape.feed({}, { lists, quotes, phase: null });
    const sets = tape.el.querySelectorAll(".wt-set");
    expect(sets).toHaveLength(10);
    expect([...sets].map((s) => s.getAttribute("aria-hidden"))).toEqual([null, ...Array(9).fill("true")]);
    expect([...sets].map((s) => s.querySelectorAll("button.wt-sym").length)).toEqual(Array(10).fill(2));
    const track = tape.el.querySelector<HTMLElement>(".wt-track")!;
    expect(Number.parseFloat(track.style.getPropertyValue("--wt-secs"))).toBeCloseTo(500 / 60, 1);
    tape.stop();
  });

  it("opens a symbol with the event the workspace opens one with, and reads nothing for it", async () => {
    const { watchTape } = await import("../src/watchTape");
    localStorage.setItem("ws.list.source", "moomoo");
    const fetch = vi.fn(async (url: string) => url === "/api/watchlists" ? ok({ lists }) : ok({ quotes }));
    vi.stubGlobal("fetch", fetch);
    const pick = vi.fn();
    const tape = watchTape();
    tape.select(7);
    const w = watchPanel({ list: 7, symbol: () => "ABC", pick, onList: vi.fn(), tape });
    document.body.append(w.el, tape.el);
    await w.ready;
    await tick();
    expect(tape.el.hidden).toBe(false);
    w.el.querySelector<HTMLButtonElement>(".wl-row button.sym")!.click();
    expect(pick).toHaveBeenCalledWith("ABC");
    const opened: string[] = [];
    const onSym = (e: Event) => opened.push(String((e as CustomEvent).detail));
    window.addEventListener("station:symbol", onSym);
    const reads = fetch.mock.calls.length;
    tape.el.querySelector<HTMLButtonElement>("button.wt-sym")!.click();
    window.removeEventListener("station:symbol", onSym);
    expect(opened).toEqual(["ABC"]);
    expect(pick).toHaveBeenCalledTimes(1);
    expect(fetch.mock.calls.length).toBe(reads);
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const src = readFileSync(`${(globalThis as any).process.cwd()}/src/pages/workspace.ts`, "utf8") as string;
    expect(src).toContain('window.addEventListener("station:symbol", onSymbol);');
    expect(src).toMatch(/const onSymbol = \(e: Event\) => \{[\s\S]*?pick\(String\(\(e as CustomEvent\)\.detail\)\.toUpperCase\(\), true\);/);
    w.stop();
    tape.stop();
  });
});

it("uses the chart's own quote and updates the high, volume and change without a second quote read", async () => {
  const calls = server({ quote: () => ({ symbol: "SPY", last: 32, high: 34, low: 29, open: 31, prev_close: 30, volume: 1234, phase: "regular", src: "live quote" }) });
  const { v, host } = mount(PROBED);
  await v.show("SPY");
  await tick();
  const el = host.querySelector(".quote-header")!;
  expect(el.querySelector(".qh-last")?.textContent).toBe("32.00");
  expect(el.querySelector(".up")?.textContent).toContain("+6.67%");
  expect(el.querySelector('[data-stat="High"] .num')?.textContent).toBe("34.00");
  expect(el.querySelector('[data-stat="Vol"] .num')?.textContent).toBe("1,234");
  expect(el.querySelector(".qh-session")).toBeNull();
  expect(quotes(calls)).toHaveLength(1);
  v.dispose();
});

it("pairs depth by venue, scales both sides together and filters only the returned prints", async () => {
  const fetch = vi.fn(async (url: string) => {
    if (url.startsWith("/api/moomoo/book")) return ok({ venues: [{ exchange: "ARCA", bids: [{ price: 9, size: 4, count: 2 }], asks: [{ price: 10, size: 8 }, { price: 11, size: 3 }] }], src: "levels" });
    if (url.startsWith("/api/moomoo/ticks")) return ok({ ticks: [
      { time: "09:31", price: 10, side: "BUY", size: 3, session: "NORMAL" },
      { time: "09:28", price: 9, side: "SELL", size: 5, session: "PRE" },
      { time: "09:27", price: 9.5, size: 7, session: "PRE" },
    ], src: "prints" });
    return ok({ connected: true, quote: { last: 10 } });
  });
  vi.stubGlobal("fetch", fetch);
  const box = moomooBox();
  document.body.append(box.el);
  box.show("ABC");
  box.el.querySelector<HTMLButtonElement>("button[aria-pressed]")!.click();
  await tick();
  const levels = box.el.querySelectorAll(".mm-depth tbody tr");
  expect(levels).toHaveLength(2);
  expect(levels[0].textContent).toContain("ARCA");
  expect([...levels[0].querySelectorAll<HTMLElement>(".mm-bar")].map((b) => b.style.width)).toEqual(["50%", "100%"]);
  expect(levels[1].textContent).toContain("11.00");
  const prints = box.el.querySelector(".mm-ticks")!;
  expect(prints.querySelector(".up")?.textContent).toContain("09:31");
  expect(prints.querySelector(".down")?.textContent).toContain("09:28");
  change(prints.querySelector("select")!, "PRE");
  expect(prints.textContent).not.toContain("09:31");
  expect(prints.querySelectorAll("tbody tr")).toHaveLength(2);
  expect(prints.querySelectorAll("tr.up, tr.down")).toHaveLength(1);
  expect(fetch).toHaveBeenCalledTimes(3);
  box.stop();
});

it.each([dressAlpaca, dressWebull])("a buy cap is shown LIVE only: on paper the account's buying power is the limit", (dress) => {
  const est = (mode: "paper" | "live") => {
    const form = document.createElement("form");
    form.dataset.unit = "shares";
    form.innerHTML =
      '<input name="symbol" value="ABC"><input type="radio" name="side" value="buy" checked><span class="ot-units"></span><label><input name="qty"></label><input name="notional"><input name="order_type" value="limit"><input name="limit_price" value="3">';
    document.body.append(form);
    dress(form, () => ({ cap: 5000, account: { buying_power: 200000, status: "ACTIVE", src: "account" } }), mode);
    return form.nextElementSibling!.textContent;
  };
  expect(est("paper")).toContain("Buying power$200,000.00");
  expect(est("paper")).not.toContain("Buy cap");
  expect(est("live")).toContain("Buy cap$5,000.00");
});

it("stock presets only fill shares and use the usual input event, never submit or change units", () => {
  const form = document.createElement("form");
  form.dataset.unit = "shares";
  form.dataset.asset = "stock";
  form.innerHTML = '<input name="symbol" value="ABC"><div class="ot-units"></div><label><input name="qty"></label><input name="order_type" value="limit"><input name="limit_price" value="3">';
  document.body.append(form);
  const submit = vi.fn();
  const edit = vi.fn();
  form.addEventListener("submit", submit);
  form.addEventListener("input", edit);
  const paint = dressWebull(form, () => ({ account: { buying_power: 2000, src: "account" } }));
  const buttons = [...form.querySelectorAll<HTMLButtonElement>(".ot-quick button")];
  expect(buttons.map((b) => b.textContent)).toEqual(["10", "50", "100", "500"]);
  buttons[3].click();
  expect(form.querySelector<HTMLInputElement>('[name="qty"]')?.value).toBe("500");
  expect(form.dataset.unit).toBe("shares");
  expect(edit).toHaveBeenCalledTimes(1);
  expect(submit).not.toHaveBeenCalled();
  const est = form.nextElementSibling!;
  expect(est.textContent).toContain("Est. amount$1,500.00");
  expect(est.textContent).toContain("Buying power$2,000.00");
  expect(est.textContent).not.toContain("Max shares");
  form.dataset.unit = "percent";
  paint();
  expect(form.querySelector(".ot-quick")?.closest("[hidden]")).not.toBeNull();
});
