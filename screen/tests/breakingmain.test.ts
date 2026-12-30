import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { pushLiveItemsForTest } from "../src/newsstream";

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 40));
};
const calls: string[] = [];
/** Made-up stocks and headlines. */
let nextId = 700;
const push = (symbol: string) => {
  const id = nextId++;
  pushLiveItemsForTest([{ id, published_at: new Date().toISOString(), source: "WIREALPHA", headline: `${symbol} wins a made-up contract`, symbols: [symbol], topics: [], breaking: { symbol, why: "held", kind: "CONTRACT", change: "+2.1%" } }]);
  return id;
};
const app = () => document.getElementById("app")!;
const line = () => app().querySelector<HTMLElement>(".brk:not([hidden])");
const drawer = () => app().querySelector<HTMLElement>(".drawer");
const visit = async (path: string) => {
  history.replaceState(null, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await settle();
};
/** The bar without the line, the log's number and the clock. */
const bar = () => {
  const copy = app().querySelector("header.top")!.cloneNode(true) as HTMLElement;
  copy.querySelectorAll(".brk-room, .notice-n, .notice-now, .notices-lines, .clock").forEach((e) => e.remove());
  return copy.outerHTML;
};

beforeEach(async () => {
  localStorage.clear();
  calls.length = 0;
  vi.stubGlobal("fetch", async (path: string) => {
    calls.push(path);
    const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
    if (path === "/api/session") return ok({ logged_in: true, mode: "paper" });
    if (path.startsWith("/api/watchlists")) return ok({ lists: [] });
    if (path.startsWith("/api/news/story")) return ok({ headline: "The made-up story", source: "WIREALPHA" });
    if (path.startsWith("/api/news")) return ok({ items: [], sources: [] });
    return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
  });
  if (!document.getElementById("app")) document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
  history.replaceState(null, "", "/?symbol=QMVR");
  await import("../src/main");
  await visit("/?symbol=QMVR");
  line()?.querySelector<HTMLElement>(".brk-shut")!.click();
});
afterEach(() => vi.unstubAllGlobals());

describe("breaking news in the main window", () => {
  it.each(["/?symbol=QMVR", "/daytrade", "/scanner", "/ticket", "/news", "/setup"])("changes nothing else in the bar of %s", async (path) => {
    await visit(path);
    const [was, at] = [bar(), document.activeElement];
    push("PLMF");
    expect(line()!.closest(".top-mid > .notice-spot")).not.toBeNull();
    expect(bar()).toBe(was);
    push("ZLTX");
    expect(bar()).toBe(was);
    line()!.querySelector<HTMLElement>(".brk-shut")!.click();
    expect([line(), bar(), document.activeElement]).toEqual([null, was, at]);
  });

  it("sends the chart to the symbol, and opens the story in News, with the page staying", async () => {
    push("PLMF");
    line()!.querySelector<HTMLElement>(".brk-symbol")!.click();
    await settle();
    expect(new URLSearchParams(location.search).get("symbol")).toBe("PLMF");

    await visit("/ticket");
    const page = document.getElementById("page");
    const id = push("ZLTX");
    line()!.querySelector<HTMLElement>(".brk-story")!.click();
    await settle();
    expect(drawer()!.querySelector(".nreader:not([hidden]) h3")!.textContent).toBe("The made-up story");
    expect(calls.filter((c) => c === `/api/news/story?id=${id}`)).toHaveLength(1);
    expect(document.getElementById("page")).toBe(page);

    // News is open there: in it.
    const second = push("HPRQ");
    line()!.querySelector<HTMLElement>(".brk-story")!.click();
    await settle();
    expect(calls.filter((c) => c === `/api/news/story?id=${second}`)).toHaveLength(1);
    expect(app().querySelectorAll(".drawer")).toHaveLength(1);
    drawer()!.querySelector<HTMLButtonElement>('[aria-label="Close News"]')!.click();

    await visit("/news");
    push("BNKO");
    line()!.querySelector<HTMLElement>(".brk-story")!.click();
    await settle();
    expect(drawer()).toBeNull();
    expect(app().querySelector("#page .nreader:not([hidden]) h3")!.textContent).toBe("The made-up story");
  });

  it("has a switch behind the dots of News, beside the ticker's", async () => {
    app().querySelector<HTMLElement>('[data-drawer="news"]')!.click();
    await settle();
    const btn = (words: string) => [...drawer()!.querySelectorAll<HTMLElement>(".fold-pop button")].find((b) => b.textContent === words)!;
    const dots = () => drawer()!.querySelector<HTMLElement>(".wp-strip .fold > .more-btn")!.textContent;
    expect(btn("Hide the breaking line").previousElementSibling).toBe(btn("Hide the news ticker"));
    btn("Hide the breaking line").click();
    await settle();
    expect(dots()).toBe("⋯breaking line hidden");
    push("PLMF");
    expect(line()).toBeNull();
    btn("Show the breaking line").click();
    await settle();
    expect(dots()).toBe("⋯");
    push("ZLTX");
    expect(line()!.textContent).toContain("ZLTX");
    drawer()!.querySelector<HTMLButtonElement>('[aria-label="Close News"]')!.click();
  });

  it("is not over a day played again", async () => {
    await visit("/replay");
    push("PLMF");
    expect(app().querySelector(".brk-room")).toBeNull();
    await visit("/kalshi");
    expect(line()).toBeNull();
    push("ZLTX");
    expect(line()).not.toBeNull();
  });

  it("is not in a window of its own; the News window has the switch", async () => {
    await visit("/w/news");
    push("PLMF");
    expect([...app().querySelectorAll(".win-top button")].map((b) => b.textContent)).toEqual(expect.arrayContaining(["Hide the news ticker", "Hide the breaking line"]));
    expect(app().querySelector(".brk-room")).toBeNull();
  });
});

describe("breaking news on the phone", () => {
  it("opens the story on the News page, from the symbol too", async () => {
    await visit("/phone/more");
    // Those of the pages before would have the place first.
    const noRemarks = () => window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: true }));
    for (const part of ["story", "symbol"]) {
      noRemarks();
      const id = push("PLMF");
      line()!.querySelector<HTMLElement>(`.brk-${part}`)!.click();
      await settle();
      expect(location.pathname).toBe("/news");
      expect(calls.filter((c) => c === `/api/news/story?id=${id}`)).toHaveLength(1);
      expect(app().querySelector("#page .nreader:not([hidden]) h3")!.textContent).toBe("The made-up story");
      noRemarks();
      line()!.querySelector<HTMLElement>(".brk-shut")!.click();
      await visit("/phone/more");
    }
    await visit("/replay");
    expect(app().querySelector(".brk-room")).toBeNull();
  });
});
