import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { headlineRow } from "../src/news";
import { setEventSourceFactory, setTickerVisible, type LiveNewsItem } from "../src/newsstream";
import { newsTickerStrip, stopNewsTicker } from "../src/ticker";
import { setBusFactory } from "../src/windows";

const now = () => new Date().toISOString();
const story = (id: number, symbols: string[], headline: string, more: object = {}) => ({ id, published_at: now(), source: "ALPACA", headline, link: null, symbols, card: symbols[0] ?? null, topics: [], ...more });

let asked: string[];
let quotes: Record<string, any>;
let items: any[];
let send: (list: any[]) => void;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  localStorage.clear();
  asked = [];
  quotes = { PLMF: { symbol: "PLMF", last: 5.64, change_ratio: 0.124 }, QMVR: { symbol: "QMVR", last: 0.5, change_ratio: -0.02 } };
  setBusFactory(() => ({ post: () => {}, on: () => () => {} }));
  setEventSourceFactory(() => {
    const heard: ((e: MessageEvent) => void)[] = [];
    send = (list) => heard.forEach((f) => f(new MessageEvent("news", { data: JSON.stringify({ items: list }) })));
    return { addEventListener: (kind: string, f: any) => void (kind === "news" && heard.push(f)), close: () => {}, onerror: null } as any;
  });
  vi.stubGlobal("fetch", async (path: string) => {
    asked.push(path);
    if (path.startsWith("/api/alpaca/quotes")) {
      const of = new URLSearchParams(path.split("?")[1]).get("symbols")!.split(",");
      return new Response(JSON.stringify({ quotes: of.map((s) => quotes[s]).filter(Boolean) }), { status: 200 });
    }
    return new Response(JSON.stringify({ my_symbols: [], sources: [], items }), { status: 200 });
  });
  void setTickerVisible(true, false);
});
afterEach(() => {
  stopNewsTicker();
  setEventSourceFactory(null);
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
const card = (el: HTMLElement, id: number) => el.querySelector<HTMLElement>(`.nt-item[data-id="${id}"]`)!;

describe("the news ticker's cards", () => {
  it("show the stock with its price and change, marked when it is a press release", async () => {
    items = [story(1, ["PLMF"], "Palmfield wins", { release: true }), story(2, ["QMVR"], "Why it fell"), story(3, ["TLRY", "NEXM"], "No price here", { card: "NEXM" }), story(4, ["DOCS"], "Dr. Martens", { card: null }), story(5, [], "Oil falls")];
    const strip = newsTickerStrip();
    document.body.append(strip);
    await settle();
    expect([...strip.querySelectorAll(".nt-item")].map((c) => c.querySelector(".nt-who")!.textContent)).toEqual(["PPLMF5.64+12.40%", "QQMVR0.5000−2.00%", "NNEXM"]);
    expect(asked.filter((p) => p.includes("quotes"))).toEqual(["/api/alpaca/quotes?glance=true&symbols=PLMF,QMVR,NEXM"]);
    expect([1, 2].map((id) => card(strip, id).querySelector(".nrel")?.textContent)).toEqual(["PR", undefined]);
    expect(card(strip, 1).querySelector(".nt-chg")!.className).toBe("nt-chg up");

    // A new price takes the old one's place in the same card; an answer without it leaves none standing.
    const same = card(strip, 1);
    quotes = { PLMF: { symbol: "PLMF", last: 6, change_ratio: 0.2 } };
    vi.advanceTimersByTime(15_000);
    await settle();
    expect(card(strip, 1)).toBe(same);
    expect([1, 2].map((id) => card(strip, id).querySelector(".nt-who")!.textContent)).toEqual(["PPLMF6.00+20.00%", "QQMVR"]);
  });

  it("on Trade a headline opens its story and only a ticker takes the chart; the order box keeps the focus", async () => {
    items = [story(1, ["PLMF"], "Palmfield wins")];
    const chart = vi.fn();
    const read = vi.fn((i: LiveNewsItem) => i.id);
    const box = document.createElement("input");
    const heard = vi.fn();
    window.addEventListener("station:symbol", heard);
    const strip = newsTickerStrip({ chart, story: read });
    document.body.append(box, strip);
    await settle();
    box.focus();
    const open = card(strip, 1).querySelector<HTMLElement>(".nt-open")!;
    expect(open.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }))).toBe(false);
    open.click();
    expect([read.mock.results[0].value, chart.mock.calls.length, heard.mock.calls.length]).toEqual([1, 0, 0]);
    expect(document.activeElement).toBe(box);
    card(strip, 1).querySelector<HTMLElement>(".nt-who")!.click();
    expect(chart.mock.calls).toEqual([["PLMF"]]);
    window.removeEventListener("station:symbol", heard);
  });

  it("move one by one, the first to the end, and a new one joins where it is not seen", async () => {
    items = [1, 2, 3, 4, 5].map((id) => story(id, ["PLMF"], `Story ${id}`));
    const moves: any[] = [];
    const proto = HTMLElement.prototype as any;
    const had = proto.animate;
    proto.animate = function () {
      const a = { play: vi.fn(), pause: vi.fn(), cancel: vi.fn(), onfinish: null as any };
      moves.push(a);
      return a;
    };
    // Cards of 100 in a strip of 250, wherever they stand in the row.
    const rect = vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      const n = this.classList.contains("nt-item") ? [...this.parentElement!.children].indexOf(this) : 0;
      const width = this.classList.contains("nt-item") ? 100 : this.classList.contains("nt-viewport") ? 250 : 0;
      return { left: n * 100, right: n * 100 + width, width, top: 0, bottom: 0, height: 0, x: 0, y: 0, toJSON() {} } as DOMRect;
    });
    const order = () => [...strip.querySelectorAll<HTMLElement>(".nt-item")].map((c) => Number(c.dataset.id));
    const strip = newsTickerStrip();
    document.body.append(strip);
    await settle();
    expect(order()).toEqual([1, 2, 3, 4, 5]);
    const last = () => moves[moves.length - 1];
    last().onfinish();
    expect(order()).toEqual([2, 3, 4, 5, 1]);
    send([story(9, ["QMVR"], "Just in")]);
    expect(order()).toEqual([2, 3, 4, 9, 5, 1]);
    strip.dispatchEvent(new MouseEvent("mouseenter"));
    expect(last().pause).toHaveBeenCalled();
    strip.dispatchEvent(new MouseEvent("mouseleave"));
    expect(last().play).toHaveBeenCalled();
    rect.mockRestore();
    proto.animate = had;
  });

  it("a press release is marked in the news list too", () => {
    const row = (release: boolean) => headlineRow(story(1, ["PLMF"], "Palmfield wins", { release }));
    expect([true, false].map((r) => row(r).querySelector(".nrel")?.textContent)).toEqual(["PRESS RELEASE", undefined]);
  });
});
