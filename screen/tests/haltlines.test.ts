// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Owner } from "../src/orderreq";
import type { Buy, From } from "../src/haltlines";

type Mod = typeof import("../src/haltlines");
let m: Mod;
let urls: string[] = [];
let answer: (symbols: string[]) => Response | Promise<Response>;

const NOW = "2026-12-23T15:04:06Z"; // 10:04:06 am New York
const AT = "2026-12-23T15:04:05Z";
const line = (over: Record<string, unknown> = {}) => ({ up: "5.31", down: "4.35", src: "official", at: AT, pct: 10, halted: false, ...over });
const says = (lines: Record<string, unknown>, over: Record<string, unknown> = {}) => () => new Response(JSON.stringify({ open: true, words: null, lines, none: {}, ...over }), { status: 200 });

beforeEach(async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(NOW));
  localStorage.clear();
  urls = [];
  answer = says({ ABCD: line() });
  vi.stubGlobal("fetch", async (u: string) => {
    urls.push(String(u));
    return answer(new URL(String(u), "http://x").searchParams.get("symbols")!.split(","));
  });
  vi.resetModules();
  m = await import("../src/haltlines");
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

const wait = (s: number) => vi.advanceTimersByTimeAsync(s * 1000);
const price = (at: number): (() => From) => () => ({ at, what: "the last price" });
function note(symbol: string | (() => string), o: Partial<Parameters<Mod["haltNote"]>[0]> = {}) {
  const n = m.haltNote({ symbol: typeof symbol === "string" ? () => symbol : symbol, ...o });
  document.body.append(n.row());
  return n;
}
const lit = (n: { line: HTMLElement }) => [...n.line.querySelectorAll(".is-near")].map((e) => `${e.textContent}${e.classList.contains("is-close") ? " amber" : ""}`);

describe("the short line", () => {
  it("gives both lines with how far each is from the price, and the nearer one brighter", async () => {
    const n = note("abcd", { from: price(4.823) });
    expect([n.line.hidden, n.cost.hidden]).toEqual([true, true]);
    await wait(2);
    expect(n.line.textContent).toBe("Halts at 4.35 (−9.8%) and 5.31 (+10.1%)");
    expect(lit(n)).toEqual(["4.35 (−9.8%)"]);
    expect(n.line.title).toBe("Halts at 4.35 (−9.8%) and 5.31 (+10.1%). The official halt lines: a stock that stays at one for 15 seconds is paused for 5 minutes or more. As of 10:04:05 am. Distances are from the last price, 4.82.");
    // A tap shows the same words where there is no pointer to rest on it.
    expect(n.line.dataset.src).toBe(n.line.title);
  });

  it("turns amber within 2% of a line, and not a hair before", async () => {
    let at = 5.2;
    const n = note("ABCD", { from: () => ({ at, what: "the last price" }) });
    await wait(2);
    expect(lit(n)).toEqual(["5.31 (+2.1%)"]);
    at = 5.21;
    n.update();
    expect(lit(n)).toEqual(["5.31 (+1.9%) amber"]);
    at = 4.4;
    n.update();
    expect(lit(n)).toEqual(["4.35 (−1.1%) amber"]);
  });

  it("with no fresh price gives the lines alone: no distance, none brighter", async () => {
    const n = note("ABCD", { from: () => null });
    await wait(2);
    expect(n.line.textContent).toBe("Halts at 4.35 and 5.31");
    expect(lit(n)).toEqual([]);
  });

  it("says about for lines worked out, and why in one sentence", async () => {
    answer = says({ ABCD: line({ src: "worked out" }) });
    const n = note("ABCD", { from: price(4.823) });
    await wait(2);
    expect(n.line.textContent).toBe("Halts at about 4.35 (−9.8%) and 5.31 (+10.1%)");
    expect(n.line.title).toContain("Worked out from recent trades by the published rule. Usually within 2 or 3% of the real line, at times 5%.");
    expect(n.line.title).not.toContain("official");
  });

  it("anything not said to be official is told as worked out", async () => {
    answer = says({ ABCD: line({ src: "a guess" }) });
    const n = note("ABCD");
    await wait(2);
    expect(n.line.textContent).toBe("Halts at about 4.35 and 5.31");
  });

  it("outside trading hours says the server's words, and no line with them", async () => {
    answer = says({ ABCD: line() }, { open: false, words: "No halt lines before 9:30 am." });
    const n = note("ABCD", { from: price(4.823), buy: () => ({ entry: 4.88, shares: 1000 }) });
    await wait(2);
    expect(n.line.textContent).toBe("No halt lines before 9:30 am.");
    expect([n.cost.hidden, lit(n)]).toEqual([true, []]);
  });

  it("says why a stock's lines are not known", async () => {
    answer = says({}, { none: { LMNO: "No trades in the last 5 minutes." } });
    const n = note("LMNO");
    await wait(2);
    expect(n.line.textContent).toBe("No halt lines: No trades in the last 5 minutes.");
  });

  it("while the stock is halted keeps the lines, dimmed, with neither brighter", async () => {
    answer = says({ ABCD: line({ halted: true }) });
    const n = note("ABCD", { from: price(4.36) });
    await wait(2);
    // How far off they were says nothing now.
    expect(n.line.textContent).toBe("Halts at 4.35 and 5.31");
    expect([n.line.hidden, n.line.classList.contains("is-dim"), lit(n)]).toEqual([false, true, []]);
  });

  it("dims once the answer is over 15 seconds old, says how old, and comes back with the next one", async () => {
    const n = note("ABCD", { from: price(4.36) });
    await wait(2);
    const good = answer;
    answer = () => new Response("{}", { status: 502 });
    await wait(15);
    expect([n.line.textContent, n.line.classList.contains("is-dim")]).toEqual(["Halts at 4.35 (−0.2%) and 5.31 (+21.8%)", false]);
    await wait(1);
    expect([n.line.textContent, n.line.classList.contains("is-dim"), lit(n)]).toEqual(["Halts, 15 sec old: 4.35 and 5.31", true, []]);
    await wait(120);
    expect(n.line.textContent).toMatch(/^Halts, 2 min old: /);
    answer = good;
    await wait(6);
    expect([n.line.textContent, n.line.classList.contains("is-dim")]).toEqual(["Halts at 4.35 (−0.2%) and 5.31 (+21.8%)", false]);
  });

  it("a laptop that slept does not show the old lines as new", async () => {
    const n = note("ABCD");
    await wait(2);
    vi.setSystemTime(new Date(Date.parse(NOW) + 3_600_000));
    n.update();
    expect(n.line.textContent).toBe("Halts, 59 min old: 4.35 and 5.31");
  });

  it.each([
    ["not there", () => new Response("{}", { status: 404 })],
    ["not JSON", () => new Response("<html>", { status: 200 })],
    ["another shape", () => new Response(JSON.stringify({ lines: { ABCD: line() } }), { status: 200 })],
    ["a network that fails", () => Promise.reject(new Error("down"))],
    ["lines the wrong way round", says({ ABCD: line({ up: "4.35", down: "5.31" }) })],
    ["a price that is a number, not text", says({ ABCD: line({ up: 5.31 }) })],
    ["missing its lower line without saying so", says({ ABCD: line({ down: undefined }) })],
  ] as [string, () => Response | Promise<Response>][])("stays empty for an answer that is %s", async (_, a) => {
    answer = a;
    const n = note("ABCD", { from: price(4.82), buy: () => ({ entry: 4.88, shares: 10 }) });
    await wait(12);
    expect([n.line.hidden, n.line.textContent, n.cost.hidden]).toEqual([true, "", true]);
  });

  it("a stock too cheap to have a lower line shows the upper one alone, and nothing about a loss", async () => {
    answer = says({ ABCD: line({ up: "0.27", down: null }) });
    const n = note("ABCD", { from: price(0.12), buy: () => ({ entry: 0.12, shares: 1000 }) });
    const pair = note("ABCD", { from: price(0.12), shape: "pair" });
    await wait(2);
    expect([n.line.textContent, lit(n), n.cost.hidden]).toEqual(["Halts at 0.27 (+125.0%)", ["0.27 (+125.0%)"], true]);
    expect(n.line.title).toContain("It is too cheap to have a lower one.");
    expect(pair.line.textContent).toBe("Halt 0.27");
  });

  it("never shows one stock's lines beside another's name", async () => {
    let sym = "ABCD";
    const n = note(() => sym);
    await wait(2);
    sym = "LMNO";
    n.update();
    expect(n.line.hidden).toBe(true);
  });

  it("shortened for a narrow panel, the buy's loss stands beside the lower line", async () => {
    let buy: Buy | null = null;
    const n = note("ABCD", { from: price(4.823), shape: "few", buy: () => buy });
    await wait(2);
    expect(n.line.textContent).toBe("Halts 4.35 (−9.8%) · 5.31 (+10%)");
    buy = { entry: 4.88, shares: 1000 };
    n.update();
    expect([n.line.textContent, n.cost.hidden]).toEqual(["Halts 4.35 (−$530) · 5.31", true]);
    // What was left out, and what the dollars are, is in its tip.
    expect(n.line.title).toMatch(/^To the lower line: −\$530 at 1,000 shares\. What 1,000 shares bought at 4\.88 would be down at 4\.35\. .* Halts at 4\.35 \(−9\.8%\) and 5\.31 \(\+10\.1%\)\. /);
    answer = says({ ABCD: line({ src: "worked out" }) });
    await wait(6);
    expect(n.line.textContent).toBe("Halts ≈4.35 (−$530) · 5.31");
    answer = says({ ABCD: line({ halted: true }) });
    await wait(6);
    expect(n.line.textContent).toBe("Halts 4.35 · 5.31");
  });

  it("in a narrow panel a price is never past the room there is, 33 letters", async () => {
    for (const [up, down, at] of [["5.31", "4.35", 4.823], ["13.64", "11.16", 12.4], ["19.80", "16.20", 18.01]] as const)
      for (const src of ["official", "worked out"])
        for (const buy of [null, { entry: at, shares: 10_000 }]) {
          answer = says({ ABCD: line({ up, down, src }) });
          const n = note("ABCD", { from: price(at), shape: "few", buy: () => buy });
          await wait(7);
          expect(n.line.textContent!.indexOf(up) + up.length, n.line.textContent!).toBeLessThanOrEqual(33);
          n.dispose();
        }
  });

  it("over each other beside the phone's price, and nothing there outside trading hours", async () => {
    const n = note("ABCD", { from: price(4.823), shape: "pair" });
    await wait(2);
    expect([...n.line.querySelectorAll(".hlines-one")].map((e) => e.textContent)).toEqual(["Halt 4.35", "Halt 5.31"]);
    expect(n.line.title).toContain("Halts at 4.35 (−9.8%) and 5.31 (+10.1%). ");
    answer = says({}, { open: false, words: "No halt lines before 9:30 am." });
    await wait(6);
    expect(n.line.hidden).toBe(true);
  });
});

describe("what a buy loses by the lower line", () => {
  const cost = (entry: number | null, shares: number | null, over = {}) => {
    answer = says({ ABCD: line(over) });
    return wait(2).then(() => m.toLowerLine("ABCD", { entry, shares }));
  };
  const said = (x: ReturnType<Mod["toLowerLine"]>) => `${x!.words}${x!.size}`;
  beforeEach(() => void note("ABCD"));

  it("is the shares times the way from the ticket's price to the line", async () => {
    expect(said(await cost(4.88, 1000))).toBe("To the lower line: −$530 at 1,000 shares");
    expect(said(m.toLowerLine("ABCD", { entry: 5.3, shares: 1 }))).toBe("To the lower line: −$0.95 at 1 share");
    expect(said(m.toLowerLine("ABCD", { entry: 4.8251, shares: 37 }))).toBe("To the lower line: −$17.58 at 37 shares");
    expect(said(m.toLowerLine("ABCD", { entry: 4.85, shares: 103.0928 }))).toBe("To the lower line: −$51.55 at 103.09 shares");
    expect(said(m.toLowerLine("ABCD", { entry: 5, shares: 1_000_000 }))).toBe("To the lower line: −$650,000 at 1,000,000 shares");
  });

  it("says about, in whole dollars, for a line worked out", async () => {
    expect(said(await cost(4.8251, 1000, { src: "worked out" }))).toBe("To the lower line: about −$475 at 1,000 shares");
  });

  it("says nothing with no price, no size, or a price at the line or under it", async () => {
    await cost(4.88, 1000);
    for (const [e, s] of [[null, 100], [4.88, null], [4.88, 0], [4.88, -5], [NaN, 100], [4.88, NaN], [4.35, 100], [4.2, 100]] as [number | null, number | null][])
      expect(m.toLowerLine("ABCD", { entry: e, shares: s })).toBeNull();
    expect(m.toLowerLine("ABCD", null)).toBeNull();
    expect(m.toLowerLine("ZZZZ", { entry: 4.88, shares: 1000 })).toBeNull();
  });

  it("says that a halt can open lower still", async () => {
    expect((await cost(4.88, 1000))!.tip).toBe("What 1,000 shares bought at 4.88 would be down at 4.35. After a halt a stock can open well below its line.");
  });
});

describe("a stock's drop-down in a list", () => {
  it("has the same line from the row's price, is asked for only while open, and is let go with its row", async () => {
    let at: number | null = 4.823;
    const row = document.createElement("div");
    row.hidden = true;
    row.append(m.haltLinesFor("ABCD", () => at));
    document.body.append(row);
    await wait(8);
    expect(urls).toEqual([]);
    row.hidden = false;
    await wait(2);
    const el = row.querySelector<HTMLElement>(".hlines-at")!;
    expect(el.textContent).toBe("Halts at 4.35 (−9.8%) and 5.31 (+10.1%)");
    at = null;
    await wait(1);
    expect(el.textContent).toBe("Halts at 4.35 and 5.31");
    row.remove();
    await wait(8);
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("the request", () => {
  it("is one for every stock on the page, each named once, every five seconds", async () => {
    for (const s of ["LMNO", "ABCD", "abcd ", "BTC/USD", "ESZ6", ""]) note(s);
    await wait(2);
    expect(urls).toEqual(["/api/haltlines?symbols=ABCD,LMNO"]);
    await wait(4);
    expect(urls).toHaveLength(1);
    await wait(1);
    expect(urls).toEqual(Array(2).fill("/api/haltlines?symbols=ABCD,LMNO"));
  });

  it("is sent in parts of sixty", async () => {
    const names = Array.from({ length: 61 }, (_, i) => `A${String.fromCharCode(65 + Math.floor(i / 26))}${String.fromCharCode(65 + (i % 26))}`);
    for (const s of names) note(s);
    await wait(2);
    expect(urls.map((u) => u.split("=")[1].split(",").length)).toEqual([60, 1]);
  });

  it("goes at once for a new stock, and not for each letter as it is typed", async () => {
    let sym = "ABCD";
    note(() => sym);
    await wait(2);
    for (const s of ["L", "LM", "LMN", "LMNO"]) {
      sym = s;
      await wait(1);
    }
    await wait(1);
    expect(urls.map((u) => u.split("=")[1])).toEqual(["ABCD", "LMNO"]);
  });

  it("is not made for what is closed, off the page or on a hidden page", async () => {
    const shut = document.createElement("div");
    shut.hidden = true;
    document.body.append(shut);
    const n = m.haltNote({ symbol: () => "ABCD" });
    shut.append(n.line);
    m.haltNote({ symbol: () => "LMNO" });
    await wait(12);
    expect(urls).toEqual([]);
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    shut.hidden = false;
    await wait(12);
    expect(urls).toEqual([]);
    delete (document as any).hidden;
    await wait(2);
    expect(urls).toEqual(["/api/haltlines?symbols=ABCD"]);
  });

  it("stops when nothing on the page wants it", async () => {
    const n = note("ABCD");
    const gone = note("LMNO", { leaves: true });
    await wait(2);
    gone.line.parentElement!.remove();
    await wait(10);
    expect(urls.at(-1)).toBe("/api/haltlines?symbols=ABCD");
    n.dispose();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("one that is never answered does not hold up the next", async () => {
    const good = answer;
    answer = () => new Promise<Response>(() => {});
    const n = note("ABCD");
    await wait(9);
    answer = good;
    await wait(3);
    expect(n.line.hidden).toBe(false);
  });
});

describe("a held Preview", () => {
  it("is not ended by the lines or the note coming, changing or going", async () => {
    const box = document.createElement("form");
    const size = document.createElement("input");
    const n = m.haltNote({ symbol: () => "ABCD", from: price(4.823), buy: () => ({ entry: 4.88, shares: 1000 }) });
    box.append(size, n.line, n.cost);
    document.body.append(box);
    const own = new Owner({} as never);
    let ends = 0;
    own.watch(() => [box, size, n.line, n.cost, ...n.line.querySelectorAll("span")], () => void ends++);
    const was = [...n.line.childNodes, ...n.cost.childNodes];
    await wait(2);
    expect(n.cost.textContent).toBe("To the lower line: −$530 at 1,000 shares");
    answer = says({ ABCD: line({ down: "4.40", src: "worked out" }) });
    await wait(6);
    answer = says({}, { open: false, words: "No halt lines after 4:00 pm." });
    await wait(6);
    expect(n.line.textContent).toBe("No halt lines after 4:00 pm.");
    expect([...n.line.childNodes, ...n.cost.childNodes]).toEqual(was);
    expect(ends).toBe(0);
  });
});

describe("the switch", () => {
  it("is on until it is put off, and is remembered in this browser", () => {
    expect(m.haltLinesOn()).toBe(true);
    m.saveHaltLinesOn(false);
    expect([m.haltLinesOn(), localStorage.getItem("chart.haltlines")]).toEqual([false, "false"]);
    m.saveHaltLinesOn(true);
    expect(m.haltLinesOn()).toBe(true);
  });

  it("works where the browser keeps nothing", () => {
    const deny = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("full");
    });
    m.saveHaltLinesOn(false);
    expect(m.haltLinesOn()).toBe(false);
    deny.mockRestore();
  });
});

describe("its styles", () => {
  it("never hide the lines for a halt", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = readFileSync("src/haltlines.css", "utf8");
    const hides = css.split("}").filter((r) => /display: none/.test(r)).map((r) => r.split("{").at(-2)!.trim());
    expect(hides.filter((r) => /\.on\b/.test(r))).toEqual([]);
  });
});
