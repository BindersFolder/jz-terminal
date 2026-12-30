import { afterEach, describe, expect, it, vi } from "vitest";
import { ordersPanel } from "../src/pages/workspace";
import { desk } from "../src/pages/desk";
import { orderLine, optionCancelAsk } from "../src/optionticket";
import { CancelCells } from "../src/cancelcells";

async function readFileSync(path: string, enc: string): Promise<string> {
  const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
  return fs.readFileSync(path, enc);
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

function server(answers: Record<string, unknown> = {}, extra: Record<string, unknown> = {}) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const m = init.method ?? "GET";
    calls.push(m === "GET" ? `GET ${path}` : `${m} ${path} ${init.body}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path in answers) return ok(answers[path]);
    if (path in extra) return ok(extra[path]);
    if (path.startsWith("/api/options/book")) return ok({ mode: "paper", where: "Interactive Brokers · PAPER (your own book)", positions: [], orders: [], halts: [] });
    return ok({ error: "no such endpoint" }, 404);
  });
  return calls;
}
const sent = (calls: string[]) => calls.filter((c) => c.startsWith("POST /api/ticket/cancel") || c.startsWith("POST /api/ticket/option/cancel"));
const button = (el: Element, words: string) => [...el.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement | undefined;

const LONG = "PreSubmitted (held by IBKR, not at the exchange yet) — and a very long reason the broker gave that would push anything after it far to the right";
const row = (ref: string, over: any = {}) => ({
  when: "x", book: "me", mode: "paper", order_ref: ref, order_type: "LMT", side: "BUY", shares: 5, symbol: "SCHB",
  instrument: "fund", order_kind: "limit", limit_price: 25.1, state: "working", src: "r",
  ibkr_status: { words: LONG, src: "IBKR" }, ...over,
});
const BOT = row("bot1-20261203-QQQM-BUY", { book: "bot1", symbol: "QQQM" });

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

describe("the Desk's orders panel: Cancel first, asked in its row", () => {
  it("Cancel is the first cell of each own working row, a long STATE wraps with its full text on hover, and the first column stays in view", async () => {
    server();
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY"), BOT], books: [] });
    const rows = [...p.el.querySelectorAll("tbody tr")] as HTMLTableRowElement[];
    const first = rows[0].firstElementChild as HTMLElement;
    expect(first.className).toBe("cx-cell");
    expect(first.querySelector("button")?.textContent).toBe("Cancel");
    expect(rows[1].querySelectorAll("button.cx-btn").length).toBe(0);
    const state = rows[0].querySelector("td.state") as HTMLElement;
    expect(state.title).toContain(LONG);
    const css = await readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    expect(css).toMatch(/\.cx-cell \{ position: sticky; left: 0;[^}]*background/);
    expect(css).toMatch(/table\.dense td\.state \{ white-space: normal;/);
  });

  it("narrow and scrolled, with a long STATE and the confirm open: the stylesheet's own rules hold the Cancel cell at the left edge and wrap STATE (jsdom has no layout: it applies the rules, it cannot measure pixels)", async () => {
    server();
    const css = await readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    const rules = css.split("\n").filter((l) => /^(\.cx-cell|table\.dense td\.(cx-cell|state)|\.scroll-x|\.cx|\.cx\.ask[^{]*) \{/.test(l));
    expect(rules.length).toBeGreaterThanOrEqual(5);
    const style = document.createElement("style");
    style.textContent = rules.join("\n");
    document.head.append(style);
    try {
      const narrow = document.createElement("div");
      narrow.style.width = "320px";
      document.body.append(narrow);
      const p = ordersPanel();
      narrow.append(p.el);
      p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY")], books: [] });
      const scroller = p.el.querySelector(".scroll-x") as HTMLElement;
      expect(getComputedStyle(scroller).getPropertyValue("overflow-x")).toBe("auto");
      scroller.scrollLeft = 600;
      button(p.el, "Cancel")!.click();
      const tr = p.el.querySelector("tbody tr") as HTMLElement;
      const first = tr.firstElementChild as HTMLElement;
      expect(first.contains(button(tr, "Yes, cancel")!)).toBe(true);
      expect(first.contains(button(tr, "No")!)).toBe(true);
      const cell = getComputedStyle(first);
      expect(cell.getPropertyValue("position")).toBe("sticky");
      expect(parseFloat(cell.getPropertyValue("left"))).toBe(0);
      expect(cell.getPropertyValue("white-space")).toBe("normal");
      expect(getComputedStyle(first.querySelector(".cx")!).getPropertyValue("flex-wrap")).toBe("wrap");
      const state = tr.querySelector("td.state") as HTMLElement;
      expect(state.textContent).toContain("PreSubmitted");
      expect(getComputedStyle(state).getPropertyValue("white-space")).toBe("normal");
      expect(getComputedStyle(state).getPropertyValue("overflow-wrap")).toBe("anywhere");
    } finally {
      style.remove();
    }
  });

  it("Cancel turns into the question with Yes, cancel and No in the same row; a repaint keeps it; one Yes sends one cancel; the answer stays on the row", async () => {
    const calls = server({ "/api/ticket/cancel": { done: "cancelled", words: "Cancelled. None of it filled." } });
    const p = ordersPanel();
    document.body.append(p.el);
    const d = { mode: "paper", orders: [row("me-20261203-SCHB-BUY")], books: [] };
    p.set(d);
    button(p.el, "Cancel")!.click();
    const tr = p.el.querySelector("tbody tr") as HTMLElement;
    expect(tr.textContent).toContain("Cancel BUY 5 SCHB LIMIT 25.10 · DAY · Interactive Brokers · PAPER?");
    expect(button(tr, "Yes, cancel")).toBeTruthy();
    expect(button(tr, "No")).toBeTruthy();
    expect(sent(calls)).toEqual([]);
    p.set(d);
    const yes = button(p.el.querySelector("tbody tr")!, "Yes, cancel")!;
    yes.click();
    yes.click();
    await settle();
    expect(sent(calls)).toEqual(['POST /api/ticket/cancel {"account":"paper","order_ref":"me-20261203-SCHB-BUY"}']);
    p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY", { state: "cancelled" })], books: [] });
    expect(p.el.querySelector("tbody tr")!.textContent).toContain("CANCEL BUY 5 SCHB LIMIT 25.10 · DAY · PAPER · Cancelled. None of it filled.");
  });

  it("No keeps the order and sends nothing; a LIVE row says LIVE (REAL MONEY)", async () => {
    const calls = server();
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY", { mode: "live" })], books: [] });
    button(p.el, "Cancel")!.click();
    expect(p.el.textContent).toContain("Cancel BUY 5 SCHB LIMIT 25.10 · DAY · Interactive Brokers · LIVE (REAL MONEY)?");
    expect(button(p.el, "Yes, cancel (LIVE)")).toBeTruthy();
    button(p.el, "No")!.click();
    expect(button(p.el, "Cancel")).toBeTruthy();
    expect(sent(calls)).toEqual([]);
  });

  it("Cancel all mine: only with two or more of your own; one Yes cancels each, one after another, each answer said; never a bot's", async () => {
    const calls = server({ "/api/ticket/cancel": { done: "cancelled", words: "Cancelled." } });
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY"), BOT], books: [] });
    expect(button(p.el, "Cancel all mine")).toBeUndefined();
    p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY"), row("me-20261203-SCHB-BUY-2", { mode: "live" }), BOT], books: [] });
    button(p.el, "Cancel all mine")!.click();
    expect(p.el.textContent).toContain("Cancel all 2 of your stock orders · PAPER and LIVE (REAL MONEY)?");
    expect(sent(calls)).toEqual([]);
    button(p.el, "Yes, cancel all (LIVE)")!.click();
    await settle();
    expect(sent(calls)).toEqual([
      'POST /api/ticket/cancel {"account":"paper","order_ref":"me-20261203-SCHB-BUY"}',
      'POST /api/ticket/cancel {"account":"live","order_ref":"me-20261203-SCHB-BUY-2"}',
    ]);
    const lines = p.el.querySelector(".cx-lines")!.textContent ?? "";
    expect(lines).toContain("1 of 2: CANCEL BUY 5 SCHB LIMIT 25.10 · DAY · PAPER · Cancelled.");
    expect(lines).toContain("2 of 2: CANCEL BUY 5 SCHB LIMIT 25.10 · DAY · LIVE (REAL MONEY) · Cancelled.");
  });
});

describe("Yes needs a press of its own", () => {
  const pressEnter = (repeat: boolean) => {
    const t = document.activeElement as HTMLElement;
    const ev = new KeyboardEvent("keydown", { key: "Enter", repeat, bubbles: true, cancelable: true });
    if (t.dispatchEvent(ev) && t instanceof HTMLButtonElement) t.click();
  };

  it("a held Enter that opened the question never sends: focus goes to No, and a repeat on Yes does nothing", async () => {
    const calls = server({ "/api/ticket/cancel": { done: "cancelled", words: "Cancelled." } });
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY")], books: [] });
    button(p.el, "Cancel")!.focus();
    pressEnter(false);
    expect(button(p.el, "Yes, cancel")).toBeTruthy();
    expect(document.activeElement?.textContent).toBe("No");
    pressEnter(true);
    pressEnter(true);
    pressEnter(true);
    await settle();
    expect(sent(calls)).toEqual([]);
    button(p.el, "Cancel")!.click();
    const yes = button(p.el, "Yes, cancel")!;
    yes.focus();
    pressEnter(true);
    await settle();
    expect(sent(calls)).toEqual([]);
    pressEnter(false);
    await settle();
    expect(sent(calls)).toEqual(['POST /api/ticket/cancel {"account":"paper","order_ref":"me-20261203-SCHB-BUY"}']);
  });

  it("a double click on Cancel never sends: the second click landing on Yes does nothing; a click of its own sends", async () => {
    const calls = server({ "/api/ticket/cancel": { done: "cancelled", words: "Cancelled." } });
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY"), row("me-20261203-SCHB-BUY-2")], books: [] });
    button(p.el, "Cancel")!.dispatchEvent(new MouseEvent("click", { detail: 1, bubbles: true }));
    const yes = button(p.el, "Yes, cancel")!;
    yes.dispatchEvent(new MouseEvent("click", { detail: 2, bubbles: true }));
    await settle();
    expect(sent(calls)).toEqual([]);
    button(p.el, "Cancel all mine")!.dispatchEvent(new MouseEvent("click", { detail: 1, bubbles: true }));
    button(p.el, "Yes, cancel all")!.dispatchEvent(new MouseEvent("click", { detail: 2, bubbles: true }));
    await settle();
    expect(sent(calls)).toEqual([]);
    yes.dispatchEvent(new MouseEvent("click", { detail: 1, bubbles: true }));
    await settle();
    expect(sent(calls)).toEqual(['POST /api/ticket/cancel {"account":"paper","order_ref":"me-20261203-SCHB-BUY"}']);
  });
});

describe("Books: Cancel first in each working order of your own book", () => {
  const BOOK = (strategy: string, mode: string, working: any[]) => ({ strategy, mode, money: 5000, cash: 5000, borrowed: 0, positions: [], working });
  const W = (ref: string) => ({ order_ref: ref, side: "BUY", shares: 5, symbol: "SCHB", order_type: "LMT", limit_price: 25.1, status: "working", src: "r" });
  const DESK = (books: any[]) => ({ pause: false, halts: [], plans: [], books, now: "2026-12-03T16:00:00Z" });

  it("the me book's rows start with Cancel, asked in place; a bot's have none; Yes sends in that book's mode", async () => {
    const calls = server(
      { "/api/ticket/cancel": { done: "cancelled", words: "Cancelled." } },
      { "/api/desk": DESK([BOOK("me", "live", [W("me-20261203-SCHB-BUY")]), BOOK("bot1", "paper", [W("bot1-20261203-SCHB-BUY")])]) },
    );
    const root = document.createElement("div");
    document.body.append(root);
    await desk(root);
    await settle();
    const lis = [...root.querySelectorAll("ul.orders li")] as HTMLElement[];
    expect((lis[0].firstElementChild as HTMLElement).className).toBe("cx live");
    expect(lis[0].firstElementChild!.textContent).toBe("Cancel");
    expect(lis[1].querySelector(".cx")).toBeNull();
    expect(button(lis[1], "Cancel")).toBeUndefined();
    expect(button(root, "Cancel all mine")).toBeUndefined();
    button(lis[0], "Cancel")!.click();
    expect(lis[0].textContent).toContain("Cancel BUY 5 SCHB LIMIT 25.10 · DAY · Interactive Brokers · LIVE (REAL MONEY)?");
    button(lis[0], "Yes, cancel (LIVE)")!.click();
    await settle();
    expect(sent(calls)).toEqual(['POST /api/ticket/cancel {"account":"live","order_ref":"me-20261203-SCHB-BUY"}']);
    expect(lis[0].textContent).toContain("Cancelled.");
  });

  it("Cancel all mine shows with two of your own working orders", async () => {
    server({}, { "/api/desk": DESK([BOOK("me", "paper", [W("me-20261203-SCHB-BUY"), W("me-20261203-SCHB-BUY-2")])]) });
    const root = document.createElement("div");
    document.body.append(root);
    await desk(root);
    await settle();
    expect(button(root, "Cancel all mine")).toBeTruthy();
  });
});

describe("a working option order of your book", () => {
  it("Cancel first, asked in place, one Yes sends one option cancel", async () => {
    const calls = server({ "/api/ticket/option/cancel": { cancelled: true, said: "Cancelled at IBKR." } });
    const cells = new CancelCells();
    const o = { order_ref: "me-opt-1", words: "BUY TO OPEN 1 SPY 18 Dec 26 600 CALL · LIMIT 3.10 · day · Interactive Brokers · PAPER (your own book) · working", src: "r" };
    const line = orderLine(o, cells, "paper");
    document.body.append(line);
    expect((line.firstElementChild as HTMLElement).textContent).toBe("Cancel");
    button(line, "Cancel")!.click();
    expect(line.textContent).toContain(`Cancel ${o.words}?`);
    expect(sent(calls)).toEqual([]);
    button(line, "Yes, cancel")!.click();
    await settle();
    expect(sent(calls)).toEqual(['POST /api/ticket/option/cancel {"order_ref":"me-opt-1"}']);
    expect(line.textContent).toContain("Cancelled at IBKR.");
  });
});

describe("Cancel all while one order's own cancel is on its way", () => {
  function heldServer(path: string, answer: unknown) {
    const calls: string[] = [];
    let release: () => void = () => {};
    let first = true;
    vi.stubGlobal("fetch", async (p: string, init: RequestInit = {}) => {
      const m = init.method ?? "GET";
      calls.push(m === "GET" ? `GET ${p}` : `${m} ${p} ${init.body}`);
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (p === path) {
        if (first) {
          first = false;
          await new Promise<void>((r) => (release = r));
        }
        return ok(answer);
      }
      if (p.startsWith("/api/options/book")) return ok({ mode: "paper", orders: [] });
      return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    });
    return { calls, release: () => release() };
  }

  it("option orders: the one on its way is said as already being cancelled, never left out", async () => {
    const s = heldServer("/api/ticket/option/cancel", { cancelled: true, said: "Cancelled at IBKR." });
    const cells = new CancelCells();
    const o1 = { order_ref: "me-opt-1", words: "BUY TO OPEN 1 SPY 18 Dec 26 600 CALL · LIMIT 3.10", src: "r" };
    const o2 = { order_ref: "me-opt-2", words: "BUY TO OPEN 1 SPY 18 Dec 26 610 CALL · LIMIT 2.10", src: "r" };
    const l1 = orderLine(o1, cells, "paper");
    const l2 = orderLine(o2, cells, "paper");
    const all = cells.allCell([optionCancelAsk(o1, "paper"), optionCancelAsk(o2, "paper")], "Cancel all mine", "of your option orders");
    document.body.append(l1, l2, all);
    button(l1, "Cancel")!.click();
    button(l1, "Yes, cancel")!.click();
    await settle();
    button(all, "Cancel all mine")!.click();
    button(all, "Yes, cancel all")!.click();
    await settle();
    const lines = all.querySelector(".cx-lines")!.textContent ?? "";
    expect(lines).toContain(`1 of 2: CANCEL ${o1.words} · already being cancelled`);
    expect(lines).toContain(`2 of 2: CANCEL ${o2.words} · Not sent: another order step was on its way.`);
    s.release();
    await settle();
    expect(sent(s.calls)).toEqual(['POST /api/ticket/option/cancel {"order_ref":"me-opt-1"}']);
    expect(l1.textContent).toContain("Cancelled at IBKR.");
  });

  it("stock orders: the same; the batch's Yes is not dropped without a word while a cancel is on its way", async () => {
    const s = heldServer("/api/ticket/cancel", { done: "cancelled", words: "Cancelled." });
    const p = ordersPanel();
    document.body.append(p.el);
    p.set({ mode: "paper", orders: [row("me-20261203-SCHB-BUY"), row("me-20261203-SCHB-BUY-2")], books: [] });
    const first = p.el.querySelector("tbody tr") as HTMLElement;
    button(first, "Cancel")!.click();
    button(first, "Yes, cancel")!.click();
    await settle();
    button(p.el, "Cancel all mine")!.click();
    button(p.el, "Yes, cancel all")!.click();
    await settle();
    const lines = p.el.querySelector(".cx-lines")!.textContent ?? "";
    expect(lines).toContain("1 of 2: CANCEL BUY 5 SCHB LIMIT 25.10 · DAY · PAPER · already being cancelled");
    expect(lines).toContain("2 of 2: CANCEL BUY 5 SCHB LIMIT 25.10 · DAY · PAPER · Not sent: another order step was on its way.");
    s.release();
    await settle();
    expect(sent(s.calls)).toEqual(['POST /api/ticket/cancel {"account":"paper","order_ref":"me-20261203-SCHB-BUY"}']);
  });
});
