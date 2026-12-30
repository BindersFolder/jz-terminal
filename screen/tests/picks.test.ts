import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FakeStream, inplayFake } from "./inplayfake";

let f: ReturnType<typeof inplayFake>;
let live: FakeStream[];
let picks: typeof import("../src/picks");
let menu: typeof import("../src/stockmenu");
let heard: EventListener;

const settle = () => vi.advanceTimersByTimeAsync(20);
const pop = () => document.querySelector<HTMLElement>(".stock-menu");
const words = () => [...pop()!.querySelectorAll<HTMLElement>(".sm-item, .askj-menu")];
const say = (b: Element) => b.firstChild?.textContent;
const word = (w: string) => words().find((b) => say(b) === w)!;
const press = (b: Element) => {
  b.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 }));
  return settle();
};
const rightClick = (on: Element) => {
  const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 50, clientY: 60 });
  on.dispatchEvent(e);
  return e.defaultPrevented;
};
const put = <T extends Element>(el: T): T => (document.body.append(el), el);
const row = (symbol: string, price?: number, list?: number) => {
  const el = document.createElement("div");
  el.innerHTML = `<b class="name">Some words</b><input><textarea></textarea>`;
  return put(menu.stockAt(el, symbol, price, list));
};

beforeEach(async () => {
  vi.resetModules();
  vi.useFakeTimers();
  document.body.replaceChildren();
  f = inplayFake("PLMF");
  live = [];
  vi.stubGlobal("fetch", f.fetch);
  (await import("../src/newsstream")).setEventSourceFactory((url) => {
    const es = new FakeStream(url);
    live.push(es);
    return es as any;
  });
  picks = await import("../src/picks");
  menu = await import("../src/stockmenu");
  const listen = vi.spyOn(document, "addEventListener");
  menu.rightClicks();
  heard = listen.mock.calls.at(-1)![1] as EventListener;
  listen.mockRestore();
});
afterEach(async () => {
  document.removeEventListener("contextmenu", heard);
  (await import("../src/newsstream")).stopNewsStream();
  window.dispatchEvent(new CustomEvent("station:leave"));
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the button Add", () => {
  it("one tap puts the stock on Day with the price shown, one more takes it off, and every button of it says so", async () => {
    const [a, b, other] = [picks.addButton("QMVR", "row", () => 4.86), picks.addButton("qmvr", "line"), picks.addButton("GRTW", "big")].map(put);
    await settle();
    expect([a, b, other].map((x) => x.textContent)).toEqual(["Add", "Add", "Add"]);
    await press(a);
    expect(f.posts()).toEqual([{ to: "POST /api/picks", body: { do: "put", to: "day", price: 4.86, from: null, symbol: "QMVR" } }]);
    expect([a, b, other].map((x) => x.textContent)).toEqual(["Day", "Day", "Add"]);
    expect(a.getAttribute("aria-pressed")).toBe("true");
    await press(b);
    expect(f.posts().at(-1)!.body).toEqual({ do: "remove", from: null, symbol: "QMVR" });
    expect(a.textContent).toBe("Add");
  });

  it("a stock on Keep is not lost by a tap: its menu opens", async () => {
    f.picks.keep.symbols = ["QMVR"];
    const b = put(picks.addButton("QMVR", "row"));
    await settle();
    expect(b.textContent).toBe("Keep");
    await press(b);
    expect(f.posts()).toEqual([]);
    expect(words().map(say)).toEqual(["Add", "Keep", "Open", "Move", "Remove", "Set", "Note", "AskJ"]);
    expect(word("Keep").getAttribute("aria-pressed")).toBe("true");
  });

  it("follows another window at once, over the one news connection, and says why when it was not done", async () => {
    const b = put(picks.addButton("QMVR", "row"));
    await settle();
    expect(live.length).toBe(1);
    live[0].emit("picks", { picks: { day: { id: 21, symbols: ["QMVR"] }, keep: { id: 22, symbols: [] }, notes: {} } });
    expect(b.textContent).toBe("Day");
    f.instead = (to) => (to === "POST /api/picks" ? { status: 500, data: { error: "The store is busy." } } : undefined);
    await press(b);
    expect(pop() ?? document.querySelector(".askj-pop")).toHaveProperty("textContent", "The store is busy.");
    expect(b.textContent).toBe("Day");
  });

  it("a tap on it is not a tap on its row, and it hides for what is no stock", async () => {
    const opened = vi.fn();
    const r = put(document.createElement("div"));
    r.addEventListener("click", opened);
    r.addEventListener("keydown", opened);
    const b = picks.addButton("QMVR", "row");
    const more = menu.rowMore("QMVR")!;
    r.append(b, more);
    for (const x of [b, more]) {
      await press(x);
      x.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    }
    expect(opened).not.toHaveBeenCalled();
    picks.addAbout(b, "/NQ");
    expect(b.style.visibility).toBe("hidden");
    expect([menu.rowMore("/NQ"), menu.rowMore()]).toEqual([null, null]);
  });
});

describe("the menu", () => {
  it("has Record where the window can record, lit for the stock recorded, and not over a replay", async () => {
    const tap = vi.fn();
    menu.recordBy({ now: () => "QMVR", tap });
    rightClick(row("QMVR", 4.86).querySelector(".name")!);
    await settle();
    expect(words().map((b) => b.textContent)).toEqual(["Add", "Keep", "Open", "Record", "Move", "Remove", "Set", "Note", "AskJ"]);
    expect(word("Record").getAttribute("aria-pressed")).toBe("true");
    await press(word("Record"));
    expect([tap.mock.calls, pop()]).toEqual([[["QMVR"]], null]);
    const was = location.pathname;
    history.replaceState(null, "", "/replay");
    rightClick(row("ZLTX", 2.1).querySelector(".name")!);
    await settle();
    expect(words().map((b) => b.textContent)).not.toContain("Record");
    history.replaceState(null, "", was);
    menu.recordBy(null);
  });

  it("opens on a right-click with one word each, and the ? explains them", async () => {
    const r = row("QMVR", 4.86);
    expect(rightClick(r.querySelector(".name")!)).toBe(true);
    await settle();
    expect(words().map((b) => b.textContent)).toEqual(["Add", "Keep", "Open", "Move", "Remove", "Set", "Note", "AskJ"]);
    expect((word("Remove") as HTMLButtonElement).disabled).toBe(true);
    await press(pop()!.querySelector(".sm-help")!);
    expect(words().every((b) => (b.querySelector("small")?.textContent ?? "").length > 5)).toBe(true);
    await press(word("Add"));
    expect(f.posts().at(-1)!.body).toMatchObject({ do: "put", to: "day", symbol: "QMVR", price: 4.86 });
    expect(pop()).toBeNull();
  });

  it("leaves text boxes, marked words and what is about no stock to the browser", () => {
    const r = row("QMVR");
    expect(rightClick(r.querySelector("input")!)).toBe(false);
    expect(rightClick(r.querySelector("textarea")!)).toBe(false);
    expect(rightClick(document.body)).toBe(false);
    expect(rightClick(row("/NQ"))).toBe(false);
    const range = document.createRange();
    range.selectNodeContents(r);
    getSelection()!.addRange(range);
    expect(rightClick(r.querySelector(".name")!)).toBe(false);
    getSelection()!.removeAllRanges();
    expect(pop()).toBeNull();
  });

  it("a symbol by its name is that stock, and a headline about several asks which", async () => {
    const chart = row("QMVR", 4.86);
    chart.insertAdjacentHTML("beforeend", `<b class="sym">GRTW</b>`);
    rightClick(chart.querySelector(".sym")!);
    expect(pop()!.getAttribute("aria-label")).toBe("GRTW");
    const li = put(document.createElement("li"));
    li.innerHTML = "<span>Two companies agree</span>";
    li.append(menu.rowMore("PLMF", "QMVR", "PLMF")!);
    rightClick(li.firstElementChild!);
    expect(words().map(say)).toEqual(["PLMF", "QMVR"]);
    await press(word("QMVR"));
    expect(pop()!.querySelector("b")!.textContent).toBe("QMVR");
    expect(words().length).toBe(8);
  });

  it("Open shows its chart, and Remove takes it off the list its row stands on", async () => {
    const opened: string[] = [];
    window.addEventListener(menu.OPEN, (e) => opened.push((e as CustomEvent).detail), { once: true });
    const r = row("QMVR", undefined, 5);
    rightClick(r);
    await press(word("Open"));
    expect(opened).toEqual(["QMVR"]);
    rightClick(r);
    await press(word("Remove"));
    expect(f.posts().at(-1)!.body).toEqual({ do: "remove", from: 5, symbol: "QMVR" });
  });

  it("Tile puts the stock in one of Day trade's tiles, only while that page is on", async () => {
    const { listAddon } = await import("../src/nav");
    const day = await import("../src/daytrade/page");
    const el = row("QMVR", 4.86);
    rightClick(el);
    expect(words().map(say)).not.toContain("Tile");
    listAddon("/daytrade", true);
    try {
      day.sendToTile("GRTW", 0);
      const n = 3;
      rightClick(el);
      await press(word("Tile"));
      await settle();
      expect(words().map((b) => b.textContent)).toEqual(Array.from({ length: n }, (_, i) => (i ? String(i + 1) : "1 GRTW")));
      await press(words()[n - 1]);
      expect(pop()).toBeNull();
      expect(day.loadKept().tiles[n - 1].symbol).toBe("QMVR");
      expect(JSON.parse(localStorage.getItem("jz.link.last.v1")!)["4"]).toBe("QMVR");
    } finally {
      listAddon("/daytrade", false);
      localStorage.clear();
    }
  });

  it("Move offers Day, Keep and the user's own lists, never the scanner's days, and can make a new one", async () => {
    f.lists = [
      { id: 2, name: "Scanner Dec 24", role: "scanner", items: [] },
      { id: 5, name: "Ships", role: null, items: [] },
      { id: 21, name: "Day", role: "day", items: [] },
      { id: 6, name: "Chips", role: null, items: [] },
    ];
    const r = row("QMVR", 4.86, 5);
    rightClick(r);
    await press(word("Move"));
    expect(words().map(say)).toEqual(["Day", "Keep", "Chips"]);
    await press(word("Chips"));
    expect(f.posts().at(-1)!.body).toEqual({ do: "put", to: 6, price: 4.86, from: 5, symbol: "QMVR" });
    rightClick(r);
    await press(word("Move"));
    pop()!.querySelector("input")!.value = "Swing";
    pop()!.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await settle();
    expect(f.posts().slice(-2).map((p) => p.body)).toEqual([{ name: "Swing" }, { do: "put", to: 77, price: 4.86, from: 5, symbol: "QMVR" }]);
  });

  it("Set makes a price alert at the price typed, and Note keeps words for the stock", async () => {
    const r = row("QMVR", 4.86);
    rightClick(r);
    await press(word("Set"));
    const at = pop()!.querySelector("input")!;
    expect(at.value).toBe("4.86");
    at.value = "5.2";
    await press([...pop()!.querySelectorAll("button")].find((b) => b.textContent === "Above")!);
    expect(f.posts().at(-1)).toEqual({ to: "POST /api/watches", body: { kind: "price", symbol: "QMVR", cond: "above", level: 5.2 } });
    expect(pop()!.textContent).toBe("Set: QMVR above 5.2");
    await vi.advanceTimersByTimeAsync(2000);
    expect(pop()).toBeNull();
    rightClick(r);
    await press(word("Note"));
    pop()!.querySelector("input")!.value = "gap and go";
    pop()!.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await settle();
    expect(picks.noteOf("QMVR")).toBe("gap and go");
    expect(pop()).toBeNull();
  });

  it("AskJ is a switch in it, the arrows go through it, and Escape gives the focus back", async () => {
    const more = put(menu.rowMore("QMVR")!);
    more.focus();
    more.click();
    await settle();
    expect(say(document.activeElement!)).toBe("?");
    const down = () => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
    down();
    expect(say(document.activeElement!)).toBe("Add");
    await press(word("AskJ"));
    expect(f.posts().at(-1)).toEqual({ to: "POST /api/inplay", body: { do: "add", symbol: "QMVR" } });
    more.click();
    await settle();
    expect(word("AskJ").getAttribute("aria-pressed")).toBe("true");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect([pop(), document.activeElement]).toEqual([null, more]);
  });
});

it("Day and Keep stand first and the scanner's days last, the rest as they came", () => {
  const l = (name: string, role: string | null = null) => ({ name, role });
  const all = [l("Bot 1"), l("Scanner Dec 11", "scanner"), l("Keep", "keep"), l("Ships"), l("Day", "day")];
  expect(picks.inOrder(all).map((x) => x.name)).toEqual(["Day", "Keep", "Bot 1", "Ships", "Scanner Dec 11"]);
});

it("never overwrites Setup pick chips that also carry data-pick", async () => {
  const chip = document.createElement("button");
  chip.type = "button";
  chip.className = "pick pick-ok";
  chip.dataset.pick = "alpaca";
  chip.setAttribute("aria-pressed", "true");
  chip.textContent = "ALPACA on";
  document.body.append(chip);
  const add = picks.addButton("QMVR", "row");
  document.body.append(add);
  await settle();
  expect(add.textContent).toBe("Add");
  expect(chip.textContent).toBe("ALPACA on");
  expect(chip.getAttribute("aria-pressed")).toBe("true");
  chip.remove();
  add.remove();
});

it("onFocusLive delivers remote symbol focus events from the live stream", async () => {
  const { onFocusLive } = await import("../src/newsstream");
  const got: Array<{ symbol: string; target: string; tile?: number | null }> = [];
  const off = onFocusLive((ev) => got.push(ev));
  const es = live.at(-1)!;
  es.emit("focus", { focus: { symbol: "snti", target: "tile", tile: 2 } });
  es.emit("focus", { focus: { symbol: "ktra", target: "trade" } });
  off();
  expect(got).toEqual([
    { symbol: "SNTI", target: "tile", tile: 2 },
    { symbol: "KTRA", target: "trade", tile: null },
  ]);
});
