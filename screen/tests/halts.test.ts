// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { Owner } from "../src/orderreq";

type Halts = typeof import("../src/halts");
let halts: Halts;
let answer: () => Response;
let asked = 0;

const NOW = "2026-12-23T14:35:00Z"; // 9:35:00 AM New York
const row = (symbol: string, halted_at: string, resume_at: string | null = null, reason = "volatility pause", code = "LUDP") => ({
  symbol,
  state: resume_at ? "resuming" : "halted",
  halted_at,
  resume_at,
  code,
  reason,
  market: "NASDAQ",
});
/** A list Nasdaq made half a minute before each answer, unless a time is given. */
const list = (rows: unknown[], over: Record<string, unknown> = {}) => () =>
  new Response(JSON.stringify({ as_of: new Date(Date.now() - 30_000).toISOString(), stale: false, cut: false, problem: null, src: "s", rows, ...over }), { status: 200 });

beforeEach(async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(NOW));
  asked = 0;
  answer = list([]);
  vi.stubGlobal("fetch", async (u: string) => {
    expect(String(u)).toBe("/api/halts");
    asked++;
    return answer();
  });
  vi.resetModules();
  halts = await import("../src/halts");
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

const wait = (s: number) => vi.advanceTimersByTimeAsync(s * 1000);
function badge(symbol: () => string, opts = {}) {
  const b = halts.haltBadge(symbol, opts);
  document.body.append(b.el);
  return b;
}

describe("the halt badge", () => {
  it("says a halt with no resume time in red with the time of the list, and is empty for a symbol with none", async () => {
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00")]);
    let sym = "ABCD";
    const b = badge(() => sym);
    await wait(2);
    expect(b.el.textContent).toBe("HALTED 9:32:59 AM · volatility pause · no resume time yet · list as of 9:34 AM");
    expect(b.el.classList.contains("on")).toBe(true);
    expect(b.el.title).toContain("Nasdaq's trade-halt list, read once a minute");
    sym = "EFGH";
    b.update();
    expect([b.el.textContent, b.el.hidden, b.el.title]).toEqual(["", true, ""]);
    b.dispose();
  });

  it("says trading resumed only once a list made at the resume time or later still says so, for ten minutes", async () => {
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00", "2026-12-23T14:38:02+00:00")]);
    const b = badge(() => "ABCD");
    await wait(2);
    expect(b.el.textContent).toBe("HALTED 9:32:59 AM · volatility pause · trading resumes 9:38:02 AM (in 3:00) · list as of 9:34 AM");
    // The time comes, and the list held is from before it.
    await wait(180);
    expect(b.el.textContent).toBe("HALTED 9:32:59 AM · volatility pause · was due to resume 9:38:02 AM, not confirmed · list as of 9:37 AM");
    expect([b.el.classList.contains("on"), b.el.classList.contains("back")]).toEqual([true, false]);
    await wait(36);
    expect(b.el.textContent).toBe("Trading resumed 9:38:02 AM, per the list as of 9:38 AM");
    expect([b.el.classList.contains("on"), b.el.classList.contains("back")]).toEqual([false, true]);
    await wait(563);
    expect(b.el.textContent).toBe("Trading resumed 9:38:02 AM, per the list as of 9:47 AM");
    await wait(2);
    expect([b.el.textContent, b.el.hidden]).toEqual(["", true]);
    b.dispose();
  });

  it("never says trading resumed from the clock alone, however long no new list comes", async () => {
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00", "2026-12-23T14:35:30+00:00")], { as_of: "2026-12-23T14:34:30Z" });
    const b = badge(() => "ABCD");
    for (const s of [31, 60, 60, 600]) {
      await wait(s);
      expect(b.el.textContent).toContain("was due to resume 9:35:30 AM, not confirmed");
      expect(b.el.textContent).not.toContain("Trading resumed");
      expect(b.el.classList.contains("on")).toBe(true);
    }
    expect(b.el.textContent).toBe("Halts not read since 9:34 AM · was HALTED 9:32:59 AM · volatility pause · was due to resume 9:35:30 AM, not confirmed");
    b.dispose();
  });

  it("a volatility pause over five minutes old with no resume time may have resumed; another halt has not", async () => {
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00"), row("MNOP", "2026-12-23T14:32:59+00:00", null, "volatility pause", "M"), row("QRST", "2026-12-23T14:32:59+00:00", null, "news pending", "T1")]);
    const [a, m, q] = ["ABCD", "MNOP", "QRST"].map((s) => badge(() => s));
    await wait(178);
    expect(a.el.textContent).toContain("no resume time yet");
    await wait(3);
    for (const b of [a, m]) {
      expect(b.el.textContent).toBe("HALTED 9:32:59 AM · volatility pause · may have resumed, not on the list yet · list as of 9:37 AM");
      expect(b.el.classList.contains("on")).toBe(true);
    }
    expect(q.el.textContent).toBe("HALTED 9:32:59 AM · news pending · no resume time yet · list as of 9:37 AM");
    expect(halts.haltSays("ABCD").fact).toBe("may have resumed, not on the list yet · list as of 9:37 AM");
    expect(halts.haltChip("ABCD").textContent).toBe("HALT?");
    expect(halts.haltChip("QRST").textContent).toBe("HALT");
    for (const b of [a, m, q]) b.dispose();
  });

  it("gives the day of a halt from another day", async () => {
    answer = list([
      row("ABCD", "2026-12-18T15:12:04+00:00", null, "Nasdaq asked for information", "T12"),
      row("EFGH", "2019-02-22T21:02:01+00:00", null, "Nasdaq asked for information", "T12"),
    ]);
    const a = badge(() => "ABCD");
    const e = badge(() => "EFGH");
    await wait(2);
    expect(a.el.textContent).toBe("HALTED Dec 18, 10:12 AM · Nasdaq asked for information · no resume time yet · list as of 9:34 AM");
    expect(e.el.textContent).toBe("HALTED Feb 22, 2019, 4:02 PM · Nasdaq asked for information · no resume time yet · list as of 9:34 AM");
    a.dispose();
    e.dispose();
  });

  it("an old or failed read is said, never passed off as no halt", async () => {
    answer = () => new Response("{}", { status: 503 });
    const b = badge(() => "EFGH");
    expect([b.el.textContent, halts.haltSays("EFGH").fact]).toEqual(["Reading halts…", "reading…"]);
    await wait(2);
    expect([b.el.textContent, halts.haltSays("EFGH").fact]).toEqual(["Halts not read", "not read"]);
    answer = list([], { stale: true, as_of: null });
    await wait(5);
    expect([b.el.textContent, b.el.className]).toEqual(["Halts not read", "halt-badge"]);
    answer = list([], { stale: true, as_of: "2026-12-23T14:31:10+00:00", problem: "the last read failed: HTTP 503" });
    await wait(5);
    expect(b.el.textContent).toBe("Halts not read since 9:31 AM");
    expect(b.el.title).toContain("the last read failed: HTTP 503");
    answer = list([]);
    await wait(5);
    expect(b.el.textContent).toBe("");
    // The program answers, and Nasdaq's list is over three minutes old by the clock here.
    answer = list([], { as_of: "2026-12-23T14:32:00+00:00" });
    await wait(5);
    expect(b.el.textContent).toBe("Halts not read since 9:32 AM");
    b.dispose();
  });

  it("is old once the last good answer is over 30 seconds old, whether asks fail, hang or never go out", async () => {
    const b = badge(() => "EFGH");
    await wait(2);
    expect(b.el.textContent).toBe("");
    // An ask that never comes back is no failure yet.
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    await wait(27);
    expect(b.el.textContent).toBe("");
    await wait(4);
    expect(b.el.textContent).toBe("Halts not read since 9:34 AM");
    vi.stubGlobal("fetch", async () => answer());
    await wait(12);
    expect(b.el.textContent).toBe("");
    // A page out of view asks nothing: what it shows on its return is old until the next answer.
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    await wait(40);
    b.update();
    expect(b.el.textContent).toContain("Halts not read since");
    hidden.mockRestore();
    await wait(2);
    expect(b.el.textContent).toBe("");
    // A device that slept: only the clock on the wall moved.
    vi.setSystemTime(new Date(Date.now() + 60_000));
    b.update();
    expect(b.el.textContent).toContain("Halts not read since");
    b.dispose();
  });

  it("a known halt stays, marked, while the list is old", async () => {
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00"), row("EFGH", "2026-12-23T14:30:59+00:00", "2026-12-23T14:34:02+00:00")], { stale: true });
    const b = badge(() => "ABCD");
    await wait(2);
    expect(b.el.textContent).toBe("Halts not read since 9:34 AM · was HALTED 9:32:59 AM · volatility pause · may have resumed");
    expect(b.el.classList.contains("on")).toBe(true);
    expect(halts.haltSays("ABCD").fact).toBe("was halted, not read since 9:34 AM");
    expect(halts.haltChip("ABCD").textContent).toBe("HALT?");
    // One that had resumed can be halted again by now.
    expect(halts.haltSays("EFGH")).toMatchObject({ kind: "old", text: "Halts not read since 9:34 AM · trading had resumed 9:34:02 AM", fact: "not read since 9:34 AM" });
    b.dispose();
  });

  it("a list cut short is said for a symbol not on it, and one that resumed is not a No", async () => {
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00"), row("MNOP", "2026-12-23T14:30:59+00:00", "2026-12-23T14:34:02+00:00")], { cut: true });
    const b = badge(() => "EFGH");
    await wait(2);
    expect(b.el.textContent).toBe("Halts list cut short");
    expect(halts.haltSays("ABCD").fact).toBe("Yes · list as of 9:34 AM");
    expect(halts.haltSays("MNOP").fact).toBe("not known: the list is cut short");
    b.dispose();
  });

  it("says nothing for a coin, a future or no symbol", async () => {
    answer = list([], { stale: true });
    const off = ["BTC/USD", "ESZ6", "", "  "].map((s) => badge(() => s));
    await wait(2);
    for (const b of off) {
      expect(b.el.textContent).toBe("");
      b.dispose();
    }
  });
});

describe("a symbol however it is written", () => {
  // The same cases as halts.rs: as the list writes it, as brokers do, and symbols it must not be taken for.
  it.each([
    ["BW-A", ["BW-A", "BW.PRA", "BW/PRA", "BW PRA", "BW-PA", "bw pr a"], ["BW", "BW.A", "BW.PRB", "BWA", "BW.PR"]],
    ["CEQP-", ["CEQP-", "CEQP.PR", "CEQP/PR", "CEQP PR"], ["CEQP", "CEQP.PRA"]],
    ["SBEV.W", ["SBEV.W", "SBEV.WS", "SBEV/WS", "SBEV WS", "SBEV-WT"], ["SBEV", "SBEV.U", "SBEVW"]],
    ["SPCE=", ["SPCE=", "SPCE.U", "SPCE/U", "SPCE U", "SPCE.UN"], ["SPCE", "SPCE.WS", "SPCEU"]],
    ["LGF.B", ["LGF.B", "LGF B", "LGF/B", "LGF-B"], ["LGF", "LGF.A", "LGF.PRB"]],
  ])("%s on the list", async (listed, same, other) => {
    answer = list([row(listed, "2026-12-23T14:32:59+00:00")]);
    const b = badge(() => "XYZ");
    await wait(2);
    for (const s of same) expect([s, halts.haltSays(s).text]).toEqual([s, expect.stringContaining("HALTED 9:32:59 AM")]);
    for (const s of other) expect([s, halts.haltSays(s).fact]).toEqual([s, "No · list as of 9:34 AM"]);
    b.dispose();
  });

  it("one with an ending not known here is said to be not known, never a No", async () => {
    const b = badge(() => "ABC.RT");
    await wait(2);
    expect(b.el.textContent).toBe("Halts not known for this symbol");
    for (const s of ["ABC.RT", "ABC/RT", "ABC.R", "ABC.WSA", "ABC^", "ABC.PR.CL", "ABC."]) expect([s, halts.haltSays(s).fact]).toEqual([s, "not known"]);
    b.dispose();
  });
});

describe("the one poller", () => {
  it("asks every 5 seconds for all badges together, only while one is on a page in view, and stops with the last", async () => {
    const a = halts.haltBadge(() => "ABCD");
    await wait(12);
    expect(asked).toBe(0);
    document.body.append(a.el);
    const b = badge(() => "EFGH");
    await wait(1);
    expect(asked).toBe(1);
    await wait(20);
    expect(asked).toBe(5);
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    await wait(60);
    expect(asked).toBe(5);
    hidden.mockRestore();
    await wait(1);
    expect(asked).toBe(6);
    a.dispose();
    await wait(5);
    expect(asked).toBe(7);
    b.dispose();
    expect(vi.getTimerCount()).toBe(0);
    await wait(60);
    expect(asked).toBe(7);
  });

  it("a badge that leaves its page ends by itself; a chart's stays until it is disposed", async () => {
    const page = badge(() => "ABCD", { leaves: true });
    await wait(2);
    page.el.remove();
    await wait(2);
    expect(vi.getTimerCount()).toBe(0);
    const chart = badge(() => "ABCD");
    await wait(2);
    chart.el.remove();
    await wait(2);
    document.body.append(chart.el);
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00")]);
    await wait(6);
    expect(chart.el.textContent).toContain("HALTED");
    chart.dispose();
  });
});

describe("the chips in a list", () => {
  it("show HALT for a halted symbol only, in place, and the list says how new it is", async () => {
    const root = document.createElement("div");
    document.body.append(root);
    const l = halts.haltList(root);
    const [a, b] = [halts.haltChip("ABCD"), halts.haltChip("EFGH")];
    root.append(l.el, a, b);
    expect(root.textContent).toBe("Reading halts…");
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00")]);
    await wait(2);
    expect([a.textContent, a.hidden, b.textContent, b.hidden]).toEqual(["HALT", false, "", true]);
    expect(a.title).toContain("HALTED 9:32:59 AM · volatility pause");
    expect(l.el.textContent).toBe("Halts as of 9:34 AM");
    expect(halts.haltChip("ABCD").textContent).toBe("HALT");
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00", "2026-12-23T14:34:03+00:00")]);
    await wait(6);
    expect([a.textContent, a.hidden]).toEqual(["", true]);
    answer = list([], { stale: true });
    await wait(6);
    expect(l.el.textContent).toBe("Halts not read since 9:34 AM");
    l.dispose();
  });
});

describe("the words on a ticket's narrow line", () => {
  // jsdom lays nothing out, so the letters are counted from the stylesheet's own sizes and the font's letter width.
  let css = "";
  beforeAll(async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
  });
  const px = (rule: string, prop: string) => {
    const body = css.slice(css.indexOf(rule) + rule.length).split("}")[0];
    return Number(new RegExp(`(?:^|[ ;{])${prop}:? (?:calc\\()?([0-9.]+)`).exec(body)![1]);
  };

  it("the order column at 300px with Text size L says every halt in full, on one line", async () => {
    const LARGE = 1.2;
    /** IBM Plex Mono: every letter is 0.6 of the size, which here is the page's own 12. */
    const letter = 12 * LARGE * 0.6;
    // A panel's border and its padding on both sides, and the halt's own.
    const room = 300 - 2 - 2 * 8 - 2 * px(".qt-halt > .halt-badge.on {", "padding: 0");
    const cases: [Record<string, unknown>, [string, string?] | null, string][] = [
      [{}, ["2026-12-23T14:32:59Z"], "HALTED 9:32 AM · no resume time"],
      [{}, ["2026-12-18T15:12:04Z"], "HALTED Dec 18 · no resume time"],
      [{}, ["2026-12-23T14:32:59Z", "2026-12-23T15:42:59Z"], "HALTED · resumes 10:42:59 AM"],
      [{}, ["2026-12-23T14:32:59Z", "2026-12-28T14:30:00Z"], "HALTED · resumes Dec 28, 9:30 AM"],
      [{}, ["2026-12-23T14:25:59Z", "2026-12-23T14:35:00Z"], "HALTED · was due 9:35:00 AM"],
      [{ stale: true }, ["2026-12-18T15:12:04Z"], "Was HALTED · last read 9:34 AM"],
      [{ stale: true, as_of: "2026-12-22T16:41:00Z" }, ["2026-12-18T15:12:04Z"], "Was HALTED · last read Dec 22"],
    ];
    const b = badge(() => "ABCD", { line: true });
    for (const [over, at, words] of cases) {
      answer = list([row("ABCD", at![0], at![1] ?? null, "market-wide circuit breaker, from the day before", "MWC0")], over);
      await wait(6);
      vi.setSystemTime(new Date(NOW));
      expect([b.el.textContent, b.el.classList.contains("on")]).toEqual([words, true]);
      expect(words.length * letter, words).toBeLessThanOrEqual(room + letter);
      expect(b.el.title, "the rest of it").toContain("market-wide circuit breaker");
      await wait(0);
    }
    b.dispose();
  });

  it("words that are not a halt leave room on it for the halt lines", async () => {
    const b = badge(() => "ABCD", { line: true });
    answer = list([], { stale: true });
    await wait(6);
    expect(b.el.textContent).toBe("Halts not read");
    expect(b.el.title).toContain("Halts not read since 9:34 AM");
    answer = list([row("ABCD", "2026-12-23T14:25:59Z", "2026-12-23T14:32:00Z")]);
    await wait(6);
    expect([b.el.textContent, b.el.classList.contains("on")]).toEqual(["Resumed 9:32 AM", false]);
    b.dispose();
  });

  it("says the list is not read before anything else, and a pause that may be over", async () => {
    answer = list([row("ABCD", "2026-12-23T14:29:59+00:00")]);
    const b = badge(() => "ABCD", { short: true });
    await wait(2);
    expect(b.el.textContent).toBe("HALTED 9:29:59 AM · may have resumed · list 9:34 AM · volatility pause");
    expect(b.el.title).toContain("may have resumed, not on the list yet");
    answer = list([row("ABCD", "2026-12-23T14:29:59+00:00")], { stale: true });
    await wait(5);
    expect(b.el.textContent).toBe("Halts not read since 9:34 AM · was HALTED 9:29:59 AM · volatility pause");
    b.dispose();
  });
});

describe("a chart beside an order column", () => {
  const box = { height: 24, width: 280, top: 100, bottom: 124, left: 700, right: 980 } as DOMRect;
  it("leaves the halt to the column while that says it for the same symbol in sight, and says it itself otherwise", async () => {
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00"), row("EFGH", "2026-12-23T14:32:59+00:00")]);
    const chart = badge(() => "ABCD", { once: true });
    let of = "ABCD";
    const line = document.createElement("div");
    let quiet = false;
    const column = halts.haltBadge(() => of, { line: true, quiet: () => quiet });
    line.append(column.el);
    document.body.append(line);
    const seen = vi.spyOn(line, "getBoundingClientRect").mockReturnValue(box);
    await wait(2);
    expect([chart.el.textContent, chart.el.hidden]).toEqual(["", true]);
    expect(column.el.textContent).toContain("HALTED");
    of = "EFGH";
    await wait(1);
    expect(chart.el.textContent).toContain("HALTED 9:32:59 AM");
    of = "ABCD";
    await wait(1);
    expect(chart.el.textContent).toBe("");
    // What the column said once and keeps quiet about, the chart beside it does not say either.
    quiet = true;
    await wait(1);
    expect([chart.el.textContent, column.el.textContent]).toEqual(["", ""]);
    quiet = false;
    // The column is folded away, scrolled out of sight, or the chart lies over it.
    seen.mockReturnValue({ ...box, height: 0 });
    await wait(1);
    expect(chart.el.textContent).toContain("HALTED");
    seen.mockReturnValue({ ...box, top: 5000, bottom: 5024 });
    await wait(1);
    expect(chart.el.textContent).toContain("HALTED");
    seen.mockReturnValue(box);
    // Scrolled out of its panel, though its place is still inside the window: over the top, under the foot, or half cut.
    const panel = document.createElement("div");
    panel.className = "wp-body";
    document.body.append(panel);
    panel.append(line);
    const shows = vi.spyOn(panel, "getBoundingClientRect").mockReturnValue({ ...box, top: 40, bottom: 700, height: 660 });
    await wait(1);
    expect(chart.el.textContent).toBe("");
    for (const [top, bottom] of [[130, 790], [-600, 60], [110, 770]]) {
      shows.mockReturnValue({ ...box, top, bottom, height: 660 });
      await wait(1);
      expect(chart.el.textContent).toContain("HALTED");
    }
    shows.mockReturnValue({ ...box, top: 100, bottom: 700, height: 600 });
    await wait(1);
    expect(chart.el.textContent).toBe("");
    const over = document.createElement("div");
    over.className = "full-chart";
    document.body.append(over);
    over.append(chart.el);
    await wait(1);
    expect(chart.el.textContent).toContain("HALTED");
    chart.dispose();
    column.dispose();
  });
});

describe("order safety", () => {
  it("a halt coming, counting down and going takes no node off the page, so a held Preview stands", async () => {
    const page = document.createElement("div");
    const form = document.createElement("form");
    const field = document.createElement("input");
    form.append(field);
    const b = halts.haltBadge(() => "ABCD");
    page.append(b.el, form);
    document.body.append(page);
    const own = new Owner({ alive: () => page.isConnected });
    const ended = vi.fn();
    own.watch(() => [page, form, field], ended);
    own.edits(page, () => [form]);
    const moved: MutationRecord[] = [];
    const seen = new MutationObserver((m) => moved.push(...m));
    seen.observe(document, { childList: true, subtree: true });
    answer = list([row("ABCD", "2026-12-23T14:32:59+00:00", "2026-12-23T14:35:10+00:00")]);
    await wait(5);
    expect(b.el.textContent).toContain("HALTED");
    await wait(10);
    expect(b.el.textContent).toContain("was due to resume 9:35:10 AM");
    await wait(35);
    expect(b.el.textContent).toBe("Trading resumed 9:35:10 AM, per the list as of 9:35 AM");
    await wait(700);
    expect(b.el.textContent).toBe("");
    expect(moved).toEqual([]);
    expect(ended).not.toHaveBeenCalled();
    b.dispose();
  });
});
