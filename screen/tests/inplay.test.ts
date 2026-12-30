// @ts-ignore node's own modules have no types here
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FakeStream, inplayFake } from "./inplayfake";

let f: ReturnType<typeof inplayFake>;
let live: FakeStream[];
let mod: typeof import("../src/inplay");

const settle = () => vi.advanceTimersByTimeAsync(20);
const pop = () => document.querySelector<HTMLElement>(".askj-pop");
const press = (b: Element) => {
  // As a mouse does it: a button that takes the focus would hold the scanner's alerts back.
  if (b.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, detail: 1 }))) (b as HTMLElement).focus();
  b.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 }));
  return settle();
};
const put = (symbol: string, size: Parameters<typeof mod.askjButton>[1] = "row") => {
  const b = mod.askjButton(symbol, size);
  document.body.append(b);
  return b;
};
const lit = (b: Element) => b.getAttribute("aria-pressed") === "true";
const swaps = () => [...pop()!.querySelectorAll("button")];

async function start(...symbols: string[]) {
  f = inplayFake(...symbols);
  live = [];
  vi.stubGlobal("fetch", f.fetch);
  const stream = await import("../src/newsstream");
  stream.setEventSourceFactory((url) => {
    const es = new FakeStream(url);
    live.push(es);
    return es as any;
  });
  mod = await import("../src/inplay");
}

beforeEach(() => {
  vi.resetModules();
  vi.useFakeTimers();
  document.body.replaceChildren();
});
afterEach(async () => {
  (await import("../src/newsstream")).stopNewsStream();
  window.dispatchEvent(new CustomEvent("station:leave"));
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the button AskJ", () => {
  it("by the stylesheet lit is one color, and no unlit one has it, in every place, on the computer and on the phone", async () => {
    await start("PLMF");
    const css: string = readFileSync("src/inplay.css", "utf8");
    const style = document.createElement("style");
    style.textContent = css.replace(/var\(--violet\)/g, "violet").replace(/var\(--\w+\)/g, "gray");
    document.head.append(style);
    put("PLMF");
    await settle();
    const colors = (symbol: string) => (["row", "line", "big", "menu"] as const).map((size) => getComputedStyle(put(symbol, size)).color);
    for (const phone of [false, true]) {
      document.documentElement.classList.toggle("phone", phone);
      const on = colors("PLMF");
      expect(new Set(on).size, `phone ${phone}`).toBe(1);
      expect(colors("QMVR"), `phone ${phone}`).not.toContain(on[0]);
    }
    document.documentElement.classList.remove("phone");
    style.remove();
  });

  it("one tap puts the stock on the list, one more takes it off; every button of it follows, with the same word", async () => {
    await start("PLMF");
    const [a, b, held] = [put("QMVR"), put("QMVR", "line"), put("PLMF")];
    await settle();
    expect([a, b, held].map(lit)).toEqual([false, false, true]);
    await press(a);
    expect(f.posts()).toEqual([{ to: "POST /api/inplay", body: { do: "add", symbol: "QMVR" } }]);
    expect([a, b, held].map(lit)).toEqual([true, true, true]);
    expect(a.textContent).toBe("AskJ");
    expect(a.getAttribute("aria-label")).toBe("AskJ watches QMVR");
    await press(b);
    expect(f.posts().at(-1)!.body).toEqual({ do: "remove", symbol: "QMVR" });
    expect([a, b, held].map(lit)).toEqual([false, false, true]);
    expect(pop()).toBeNull();
  });

  it("is lit by the program's answer, not by the tap, and a second tap meanwhile sends nothing", async () => {
    await start();
    const b = put("QMVR");
    await settle();
    let go = () => {};
    f.instead = (to) => (to === "POST /api/inplay" ? new Promise((done) => (go = () => ((f.symbols = ["QMVR"]), done({ status: 200, data: f.view() })))) : undefined);
    await press(b);
    await press(b);
    expect(lit(b)).toBe(false);
    expect(b.hasAttribute("aria-busy")).toBe(true);
    expect(f.posts().length).toBe(1);
    go();
    await settle();
    expect(lit(b)).toBe(true);
    expect(b.hasAttribute("aria-busy")).toBe(false);
  });

  it("a fourth opens one line in place, one tap there swaps", async () => {
    await start("PLMF", "QMVR", "GRTW");
    const b = put("ZLTX");
    const old = put("QMVR");
    await settle();
    await press(b);
    expect(pop()!.textContent).toBe("AskJ watches three. Swap outPLMFQMVRGRTW");
    expect(b.nextElementSibling).toBe(old);
    expect([lit(b), lit(old)]).toEqual([false, true]);
    await press(swaps()[1]);
    expect(f.posts().at(-1)!.body).toEqual({ do: "swap", symbol: "ZLTX", out: "QMVR" });
    expect(pop()).toBeNull();
    expect([lit(b), lit(old)]).toEqual([true, false]);
  });

  it("beside a name the line opens to its left or over it: the account and PAPER or LIVE under it stay in sight", async () => {
    await start("PLMF", "QMVR", "GRTW");
    const b = put("ZLTX", "line");
    await settle();
    const wide = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(300);
    const at = (left: number) => (b.getBoundingClientRect = () => ({ left, top: 90, right: left + 40, bottom: 108, width: 40, height: 18 }) as DOMRect);
    at(900);
    await press(b);
    expect([pop()!.style.left, pop()!.style.top]).toEqual(["594px", "90px"]);
    // No room there.
    document.body.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    at(100);
    await press(b);
    expect(pop()!.style.top).toBe("86px");
    wide.mockRestore();
  });

  it("Tab out of the line closes it, and the button has the focus again", async () => {
    await start("PLMF", "QMVR", "GRTW");
    const b = put("ZLTX");
    await settle();
    b.focus();
    b.click();
    await settle();
    expect(document.activeElement).toBe(swaps()[0]);
    const tab = () => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }));
    tab();
    expect(pop()).not.toBeNull();
    swaps()[2].focus();
    tab();
    expect(pop()).toBeNull();
    expect(document.activeElement).toBe(b);
  });

  it("Escape or a tap elsewhere closes the line and changes nothing; it outlives the row it was opened from", async () => {
    await start("PLMF", "QMVR", "GRTW");
    let b = put("ZLTX");
    await settle();
    await press(b);
    // The scanner draws its rows anew.
    b.remove();
    b = put("ZLTX");
    await vi.advanceTimersByTimeAsync(1000);
    expect(pop()).not.toBeNull();
    const under = vi.fn();
    document.addEventListener("keydown", under);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    document.removeEventListener("keydown", under);
    expect(pop()).toBeNull();
    await press(b);
    expect(pop()).not.toBeNull();
    pop()!.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    expect(pop()).not.toBeNull();
    document.body.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    expect(pop()).toBeNull();
    await press(b);
    window.dispatchEvent(new CustomEvent("station:leave"));
    expect(pop()).toBeNull();
    expect(f.posts().every((p) => p.body.do === "add")).toBe(true);
    expect(f.symbols).toEqual(["PLMF", "QMVR", "GRTW"]);
  });

  it("a mouse's tap leaves the focus where it was; by key the line takes it and gives it back", async () => {
    await start("PLMF", "QMVR", "GRTW");
    const b = put("ZLTX");
    await settle();
    await press(b);
    expect(document.activeElement).toBe(document.body);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    b.focus();
    b.click();
    await settle();
    expect(document.activeElement).toBe(swaps()[0]);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.activeElement).toBe(b);
  });

  it("a tap on it is not a tap on its row", async () => {
    await start();
    const row = document.createElement("div");
    const opened = vi.fn();
    row.addEventListener("click", opened);
    row.addEventListener("keydown", opened);
    row.append(mod.askjButton("QMVR", "row"));
    document.body.append(row);
    for (const b of row.querySelectorAll("button")) {
      await press(b);
      b.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    }
    expect(opened).not.toHaveBeenCalled();
  });

  it("says why when the program did not do it", async () => {
    await start();
    const b = put("QMVR");
    await settle();
    f.instead = (to) => (to === "POST /api/inplay" ? { status: 500, data: { error: "The store is busy." } } : undefined);
    await press(b);
    expect(pop()!.textContent).toBe("The store is busy.");
    expect(lit(b)).toBe(false);
  });

  it("beside a name it follows the stock, and keeps its place for what is no stock", async () => {
    await start("QMVR");
    const b = put("PLMF", "line");
    await settle();
    mod.askjAbout(b, "QMVR");
    expect([lit(b), b.style.visibility]).toEqual([true, ""]);
    mod.askjAbout(b, "/NQ");
    expect([lit(b), b.style.visibility]).toEqual([false, "hidden"]);
  });
});

describe("the list", () => {
  it("is read once for all buttons, over the one news connection, and follows another window", async () => {
    await start("PLMF");
    const all = ["PLMF", "QMVR", "GRTW"].map((s) => put(s));
    await settle();
    expect(f.gets("/api/inplay")).toBe(1);
    expect(live.map((s) => s.url)).toEqual(["/api/news/stream"]);
    live[0].emit("inplay", { list: ["GRTW", "QMVR"] });
    expect(all.map(lit)).toEqual([false, true, true]);
    expect(mod.inplayNow().symbols).toEqual(["GRTW", "QMVR"]);
  });

  it("an answer that began before a change does not put the old list back", async () => {
    await start("PLMF");
    const b = put("QMVR");
    await settle();
    const held: (() => void)[] = [];
    const before = f.view();
    f.instead = (to) => (to === "GET /api/inplay" && !held.length ? new Promise((done) => held.push(() => done({ status: 200, data: before }))) : undefined);
    void mod.readInplay();
    await press(b);
    expect(lit(b)).toBe(true);
    held[0]();
    await settle();
    expect(lit(b)).toBe(true);
    expect(mod.inplayNow().view!.list.map((x) => x.symbol)).toEqual(["PLMF", "QMVR"]);
  });

  it("keeps the last good list when a read fails, and says why", async () => {
    await start("PLMF");
    const b = put("PLMF");
    await settle();
    f.instead = () => ({ status: 500, data: { error: "The store is busy." } });
    await mod.readInplay();
    expect(mod.inplayNow()).toMatchObject({ symbols: ["PLMF"], err: "The store is busy." });
    expect(lit(b)).toBe(true);
  });

  it("words a small cost", async () => {
    await start();
    expect([null, 0, 0.004, 0.312].map(mod.smallUsd)).toEqual(["not known", "nothing", "under 1¢", "$0.31"]);
  });
});
