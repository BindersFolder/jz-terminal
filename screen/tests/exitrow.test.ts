import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { aboutOf, attachExitRow, decimal, EXIT_PLANNED, EXIT_PRESET_EVENT, EXIT_READING, EXIT_UNREAD, EXITS_OFF_LINE, exitReads, exitsOf, factLines, openRow, planOf, planSums, sameStock, type ExitRowCtl, type ExitRowOpts } from "../src/exitrow";
import type { ExitPlan, ExitRow } from "../src/exitapi";

const plan = (x: Partial<ExitPlan> = {}): ExitPlan => ({ stop: { kind: "pct", value: "2" }, target: { kind: "pct", value: "4" }, sale: "market", no_lower: null, floor_pct: 10, ...x });
const row = (x: Partial<ExitRow> = {}): ExitRow => ({
  id: 7, broker: "alpaca", mode: "paper", symbol: "ABCD", status: "on", version: 3, qty: "100", entry: "10.00",
  stop: { kind: "pct", value: "2", price: "9.80" }, target: { kind: "pct", value: "4", price: "10.40" },
  sale: "market", no_lower: null, floor: "8.82", watch: "yes", watch_words: "Watched by your server", checked_at: null, bid: "9.95", src: null, selling: null, words: "On.", since: "2026-01-02T15:00:00Z", ...x,
});

let usual: () => Response | Promise<Response>;
let reads = 0;
const says = (body: any, status = 200) => () => new Response(JSON.stringify(body), { status });
/** The clock before a test holds it still. */
const real = setTimeout;
const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => real(r, 0));
};

let ctl: ExitRowCtl;
let at: { symbol: string; price: number | null; qty: number | null; buys: boolean; busy: boolean; off: string | null; rows: ExitRow[] };
let changed = 0;
const box = document.createElement("div");
const edits = document.createElement("div");
function mount(x: Partial<ExitRowOpts> = {}) {
  ctl = attachExitRow({ box, editBox: edits, broker: "alpaca", mode: "paper", buys: () => at.buys, symbol: () => at.symbol, price: () => at.price, qty: () => at.qty, rows: () => at.rows, off: () => at.off, busy: () => at.busy, onChange: () => void changed++, ...x });
}
const btn = (words: string) => [...box.querySelectorAll("button"), ...edits.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
const field = (name: string) => edits.querySelector(`[aria-label="${name}"]`) as HTMLInputElement;
const type = (name: string, v: string) => {
  const f = field(name);
  f.value = v;
  f.dispatchEvent(new Event(f.matches("select") ? "change" : "input", { bubbles: true }));
};
const said = () => [...box.querySelectorAll<HTMLElement>(".xr-one")].filter((e) => !e.hidden).map((e) => [...e.children].map((c) => c.textContent).join(" ").trim());

beforeEach(() => {
  usual = says({ plan: plan(), saved_at: null });
  reads = changed = 0;
  at = { symbol: "ABCD", price: 10, qty: 100, buys: true, busy: false, off: null, rows: [] };
  document.body.append(box, edits);
  vi.stubGlobal("fetch", async (path: string) => {
    expect(path).toBe("/api/setup/exit-preset");
    reads++;
    return usual();
  });
});
afterEach(() => {
  ctl?.stop();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

describe("the words and sums of a plan", () => {
  it("says a stop and a target in dollars from the ticket's price and size", () => {
    expect(aboutOf(plan(), 10)).toEqual({ stop: 9.8, target: 10.4, floor: 8.82 });
    expect(planSums(plan(), 10, 100)).toBe("Stop about $9.80, about $20.00 lost on 100 shares. Target about $10.40, about $40.00 made on 100 shares. After hours: no lower than about $8.82.");
    expect(planSums(plan({ stop: { kind: "trail_dollars", value: "0.5" }, target: null }), null, null)).toBe("Trail $0.5, counted from your fill. After hours: no lower than 10% under the stop.");
    expect(planSums(plan({ target: null, sale: "no_lower", no_lower: "9.50" }), 10, null)).toBe("Stop about $9.80. Sells no lower than $9.50, so it may not sell.");
    // Under a dollar the cents have parts.
    expect(aboutOf(plan(), 0.5)).toEqual({ stop: 0.49, target: 0.52, floor: 0.441 });
    // A stop of more dollars than the price has no price.
    expect(aboutOf(plan({ stop: { kind: "dollars", value: "12" } }), 10).stop).toBeNull();
  });

  /** From the server's own tests (`crates/engine/src/exits.rs`), and the ones it was found to differ on: a plan, its fill, and what the server answers. */
  const leg = (kind: any, value: string) => ({ kind, value });
  it.each([
    [leg("pct", "2"), leg("pct", "4"), 10, 10, [9.8, 10.4, 8.82]],
    [leg("dollars", "0.25"), leg("dollars", "1"), 10, 10, [9.75, 11, 8.77]],
    [leg("price", "9.50"), leg("price", "12.00"), 10, 10, [9.5, 12, 8.55]],
    [leg("trail_pct", "2"), null, 10, 10, [9.8, null, 8.82]],
    [leg("trail_dollars", "0.50"), null, 10, 10, [9.5, null, 8.55]],
    [leg("pct", "2"), null, 10.003333333, 10, [9.8, null, 8.82]],
    [leg("pct", "2"), null, 1.02, 10, [0.9996, null, 0.8996]],
    [leg("pct", "2"), null, 1.03, 10, [1, null, 0.9]],
    [leg("pct", "2"), null, 1.0204, 10, [0.9999, null, 0.8999]],
    [leg("pct", "2"), null, 1.0205, 10, [1, null, 0.9]],
    [leg("pct", "3"), null, 0.5, 10, [0.485, null, 0.4365]],
    [leg("pct", "1"), null, 0.03, 10, [0.0297, null, 0.0267]],
    [leg("pct", "2"), null, 10.01, 10, [9.8, null, 8.82]],
    [leg("pct", "2"), null, 10.03, 10, [9.82, null, 8.83]],
    [leg("pct", "2"), null, 20.02, 10, [19.61, null, 17.64]],
    [null, leg("pct", "2"), 0.99, 10, [null, 1, null]],
    [null, leg("pct", "1"), 0.99, 10, [null, 0.9999, null]],
    [null, leg("dollars", "0.10"), 0.9876, 10, [null, 1.08, null]],
    // A target that would round onto the fill is one step over it; a stop at nothing is none.
    [null, leg("pct", "0.01"), 10, 10, [null, 10.01, null]],
    [leg("dollars", "0.50"), null, 0.45, 10, [null, null, null]],
  ] as const)("comes to the server's own prices: %j %j from %d", (stop, target, from, floor_pct, [s, t, f]) => {
    expect(aboutOf(plan({ stop, target, floor_pct } as Partial<ExitPlan>), from)).toEqual({ stop: s, target: t, floor: f });
  });

  it("a row's after-hours percent is the one it was set with, sent or worked out from its floor", () => {
    const of = (stop: string, floor: string | null, x: Partial<ExitRow> = {}) => planOf(row({ stop: { kind: "pct", value: "2", price: stop }, floor, ...x }))!.floor_pct;
    // 1% under 1.05 is 1.03 once rounded down, which reads as nearly 2%.
    expect(of("1.05", "1.03")).toBe(1);
    // Every percent, at a price each kind of stock has: back to itself.
    for (const at of ["0.4850", "1.55", "9.80", "19.61", "1209.86"])
      for (let pct = 1; pct <= 50; pct++) expect(of(at, String(aboutOf(plan({ stop: { kind: "price", value: at }, target: null, floor_pct: pct }), null).floor)), `${pct}% under ${at}`).toBe(pct);
    expect(of("9.80", "8.82", { floor_pct: 11 })).toBe(11);
    expect(of("9.80", null)).toBe(10);
  });

  it("a read that leaves the stops out keeps the last ones of that account, the very same rows, and says they are unread", () => {
    const reads = exitReads();
    const read = (v: any, key: string) => reads(v && { account: key ? { key } : undefined, ...v }, "alpaca");
    const mine = row();
    expect(read({ on: true, exits: [mine] }, "a")).toMatchObject({ rows: [mine], unread: false });
    const after = read({ on: true }, "a");
    expect(after.unread).toBe(true);
    expect(after.rows[0]).toBe(mine);
    expect(read({ on: true }, "a").rows[0]).toBe(mine);
    expect(read({ on: true, exits: [] }, "a")).toMatchObject({ rows: [], unread: false });
    read({ on: true, exits: [mine] }, "a");
    expect(read({ on: true }, "b")).toMatchObject({ rows: [], unread: true });
    read({ on: true, exits: [mine] }, "a");
    // A read that names no account is of the one shown.
    expect(read({ on: true }, "").rows).toEqual([mine]);
    expect(read(null, "a")).toMatchObject({ rows: [], unread: false });
    expect(read({ on: true }, "a")).toMatchObject({ rows: [], unread: true });
  });

  it("takes a number as a person types it, and nothing else", () => {
    expect(["2", " 9.80 ", "$9.80", "2%", ".5", "9."].map(decimal)).toEqual(["2", "9.80", "9.80", "2", "0.5", "9"]);
    expect(["", "0", "-1", "1e3", "1,000", "abc", "9.80.1", "Infinity"].map(decimal)).toEqual(Array(8).fill(null));
  });

  it("finds the open row of this stock and this account's mode only", () => {
    const rows = [row({ id: 1, status: "ended" }), row({ id: 2, mode: "live" }), row({ id: 3, symbol: "ABC" }), row({ id: 4 })];
    expect(openRow(rows, "paper", "abcd")?.id).toBe(4);
    expect(openRow(rows, "live", "ABCD")?.id).toBe(2);
    expect(openRow(rows, "paper", "")).toBeNull();
    expect(sameStock("BRK/B", "brk.b")).toBe(true);
    expect(exitsOf({ exits: [row(), null, { id: "7" }, "x"] }, "alpaca")).toHaveLength(1);
    expect(exitsOf(null, "alpaca")).toEqual([]);
    expect(planOf(row())).toEqual(plan());
  });
});

describe("the row on a ticket", () => {
  it("fills from the usual setup, says it in dollars, and asks for exactly that", async () => {
    mount();
    expect(said()).toEqual(["Reading your usual stop"]);
    expect(ctl.problem()).toBe(EXIT_READING);
    await settle();
    expect(said()).toEqual(["Stop 2% about $9.80", "Target 4% about $10.40"]);
    expect(ctl.problem()).toBeNull();
    expect(ctl.plan()).toEqual(plan());
    expect(ctl.stopPrice()).toBe("9.80");
    // What was asked for changed once: a held Preview ends then, and not at each look after.
    expect(changed).toBe(1);
    ctl.refresh();
    expect(changed).toBe(1);
  });

  it("with no usual setup it starts empty, and Add opens the fields", async () => {
    usual = says({ plan: null, saved_at: null });
    mount();
    await settle();
    expect(said()).toEqual(["No stop or target"]);
    expect([ctl.plan(), ctl.stopPrice(), ctl.problem(), ctl.missing()]).toEqual([null, undefined, null, null]);
    btn("Add").click();
    type("Stop kind", "price");
    expect(ctl.problem()).toBe("Stop: a number, like 2 or 9.80.");
    type("Stop value", "9.75");
    expect(ctl.plan()).toEqual(plan({ stop: { kind: "price", value: "9.75" }, target: null }));
    expect(ctl.stopPrice()).toBe("9.75");
  });

  it("edits in place, for this ticket: each kind, no lower than, and the floor", async () => {
    mount();
    await settle();
    btn("Edit").click();
    expect(edits.querySelector<HTMLElement>(".xe-panel")!.hidden).toBe(false);
    // A kind picked again keeps what it came to: 2% of 10.00 is 20 cents is 9.80.
    type("Stop kind", "dollars");
    expect(field("Stop value").value).toBe("0.2000");
    type("Stop kind", "price");
    expect(field("Stop value").value).toBe("9.80");
    type("Stop kind", "trail_pct");
    type("Stop value", "3");
    type("Target kind", "");
    expect(ctl.plan()).toEqual(plan({ stop: { kind: "trail_pct", value: "3" }, target: null }));
    type("Stop sells", "no_lower");
    expect(ctl.plan()).toBeNull();
    expect(ctl.problem()).toBe("No lower than: a price, like 9.50.");
    expect(ctl.stopPrice()).toBeNull();
    type("No lower than", "9.5");
    expect(ctl.plan()).toEqual(plan({ stop: { kind: "trail_pct", value: "3" }, target: null, sale: "no_lower", no_lower: "9.5" }));
    type("Stop sells", "market");
    for (const bad of ["0", "51", "2.5", ""]) {
      type("After hours, percent under the stop", bad);
      expect(ctl.problem()).toBe("After hours: a whole percent, 1 to 50.");
    }
    type("After hours, percent under the stop", "5");
    expect(ctl.plan()!.floor_pct).toBe(5);
    btn("Undo").click();
    expect(ctl.plan()).toEqual(plan());
    // Nothing was saved: one read, no post.
    expect(reads).toBe(1);
  });

  it("a half-typed field stops the Preview; Done puts back what the ticket asked for", async () => {
    mount();
    await settle();
    btn("Edit").click();
    type("Stop value", "x");
    expect(ctl.plan()).toBeNull();
    expect(ctl.problem()).toBe("Stop: a number, like 2 or 9.80.");
    btn("Done").click();
    expect(ctl.plan()).toEqual(plan());
    expect(ctl.problem()).toBeNull();
  });

  it("× takes it off this ticket only; the next stock and the next order start from the usual one again", async () => {
    mount();
    await settle();
    const before = changed;
    btn("×").click();
    expect(changed).toBe(before + 1);
    expect([ctl.plan(), ctl.stopPrice(), ctl.problem()]).toEqual([null, undefined, null]);
    expect(said()).toEqual(["No stop or target"]);
    // Its place is kept and takes no second tap.
    expect(btn("×").disabled).toBe(true);
    at.symbol = "WXYZ";
    ctl.refresh();
    expect(ctl.plan()).toEqual(plan());
    btn("×").click();
    ctl.sent();
    expect(ctl.plan()).toEqual(plan());
  });

  it("a stop over the price, or a target under it, is stopped here and said", async () => {
    mount();
    await settle();
    btn("Edit").click();
    type("Stop kind", "price");
    type("Stop value", "10.5");
    expect(ctl.problem()).toBe("A stop at 10.5 is not under your price of 10.00: it would sell at once.");
    type("Stop value", "9.5");
    type("Target kind", "price");
    type("Target value", "9.9");
    expect(ctl.problem()).toBe("A target at 9.9 is not over your price of 10.00: it would sell at once.");
  });

  it("asks for nothing on a SELL or where the server does not do it, and keeps its room", async () => {
    mount();
    await settle();
    at.buys = false;
    ctl.refresh();
    expect([ctl.plan(), ctl.stopPrice(), ctl.problem()]).toEqual([null, undefined, null]);
    expect(box.querySelector(".xr")!.classList.contains("xr-away")).toBe(true);
    at.buys = true;
    at.off = EXITS_OFF_LINE;
    ctl.refresh();
    expect([ctl.plan(), ctl.stopPrice(), ctl.problem(), ctl.missing()]).toEqual([null, undefined, null, null]);
    expect(said()).toEqual([EXITS_OFF_LINE]);
    expect(box.querySelector<HTMLAnchorElement>("a.xr-setup")!.hidden).toBe(false);
    expect(btn("Edit").hidden && btn("×").hidden).toBe(true);
  });

  it("shows the stop in force on a stock that has one, not the usual setup", async () => {
    at.rows = [row({ stop: { kind: "price", value: "9.60", price: "9.60" }, target: null, floor: "8.64" })];
    mount();
    await settle();
    expect(said()).toEqual(["Stop at 9.60 now $9.60", "No target"]);
    expect(ctl.plan()).toEqual(plan({ stop: { kind: "price", value: "9.60" }, target: null }));
    expect(ctl.stopPrice()).toBe("9.60");
    at.rows = [row({ status: "selling" })];
    ctl.refresh();
    expect(ctl.problem()).toBe("Your server is selling ABCD now. Take the stop off this ticket to buy without one, or wait.");
    at.rows = [row({ status: "needs_you" })];
    ctl.refresh();
    expect(ctl.problem()).toContain("needs you first");
    btn("×").click();
    expect(ctl.problem()).toBeNull();
  });

  it("changes nothing by itself while a Preview is out", async () => {
    mount();
    await settle();
    const n = changed;
    at.busy = true;
    at.rows = [row({ stop: { kind: "price", value: "9.60", price: "9.60" } })];
    usual = says({ plan: plan({ target: null }), saved_at: null });
    window.dispatchEvent(new Event(EXIT_PRESET_EVENT));
    await settle();
    expect([changed, ctl.plan()]).toEqual([n, plan()]);
    at.busy = false;
    at.rows = [];
    ctl.refresh();
    expect(ctl.plan()).toEqual(plan({ target: null }));
    expect(changed).toBe(n + 1);
  });

  it("a setup that cannot be read is said beside the Preview, and is asked for again", async () => {
    usual = says({ error: "down" }, 500);
    mount();
    await settle();
    expect([ctl.plan(), ctl.problem(), ctl.missing()]).toEqual([null, null, EXIT_UNREAD]);
    expect(said()).toEqual(["No stop or target Your usual one could not be read."]);
    usual = says({ plan: plan(), saved_at: null });
    vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 16_000 });
    ctl.refresh();
    await settle();
    expect([ctl.plan(), ctl.missing()]).toEqual([plan(), null]);
  });

  it("a setup that makes no sense is not taken for none", async () => {
    usual = says({ plan: { stop: "2%" }, saved_at: null });
    mount();
    await settle();
    expect([ctl.plan(), ctl.missing()]).toEqual([null, EXIT_UNREAD]);
  });

  it("waits four seconds for a slow setup, then lets the buy go without it, and takes it when it comes", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    let answer!: (r: Response) => void;
    usual = () => new Promise<Response>((r) => (answer = r));
    mount();
    await settle();
    expect(ctl.problem()).toBe(EXIT_READING);
    await vi.advanceTimersByTimeAsync(4000);
    await settle();
    expect([ctl.problem(), ctl.missing()]).toEqual([null, EXIT_UNREAD]);
    answer(says({ plan: plan(), saved_at: null })());
    await settle();
    expect([ctl.plan(), ctl.missing()]).toEqual([plan(), null]);
  });
});

describe("Edit on the phone", () => {
  const at0 = (el: Element, top: number, bottom: number) => vi.spyOn(el, "getBoundingClientRect").mockReturnValue({ top, bottom } as DOMRect);
  /** The sheet as it lies at 390 by 844, its fields under the row they open from. */
  async function open(sheet: string) {
    const part = document.createElement("div");
    const outer = document.createElement("div");
    outer.className = sheet;
    part.className = "dt-order";
    outer.append(part);
    part.append(box, edits);
    document.body.append(outer);
    mount();
    await settle();
    at0(part, 216, 593);
    return part;
  }

  it("brings the fields it opens into sight, moving only the part that scrolls", async () => {
    const part = await open("dt-sheet");
    at0(edits.querySelector(".xe-panel")!, 573, 900);
    btn("Edit").click();
    expect(part.scrollTop).toBe(307);
    expect(document.documentElement.scrollTop).toBe(0);
  });

  it("fields higher than that part show from their first", async () => {
    const part = await open("dt-sheet");
    at0(edits.querySelector(".xe-panel")!, 573, 1100);
    btn("Edit").click();
    expect(part.scrollTop).toBe(357);
  });

  it("in sight already, or on a wide screen, nothing moves", async () => {
    const part = await open("dt-sheet");
    at0(edits.querySelector(".xe-panel")!, 260, 590);
    btn("Edit").click();
    expect(part.scrollTop).toBe(0);
    ctl.stop();
    const tile = await open("dt-tile");
    at0(edits.querySelector(".xe-panel")!, 573, 900);
    btn("Edit").click();
    expect(tile.scrollTop).toBe(0);
  });
});

describe("what a Preview said, before Send", () => {
  const texts = (d: any, w: string | null = null) => factLines(d, w).map((e) => `${e.className.includes("warn") ? "! " : ""}${e.textContent}`);
  it("the stop and target come first and are said once", () => {
    expect(texts({ facts: ["About $1,000.", "Stop 9.80."], exit: { on: true, words: ["Stop 9.80.", "Target 10.40."] } })).toEqual(["Stop 9.80.", "Target 10.40.", "About $1,000."]);
    expect(texts({ facts: ["About $1,000."] })).toEqual(["About $1,000."]);
  });
  it("planned only is a warning, whether or not the server's words say it", () => {
    expect(texts({ facts: [], exit: { on: false, words: [EXIT_PLANNED] } })).toEqual([`! ${EXIT_PLANNED}`]);
    expect(texts({ facts: [], exit: { on: false, words: ["Stop 9.80."] } })).toEqual([`! ${EXIT_PLANNED}`, "Stop 9.80."]);
    expect(texts({ facts: ["a"] }, EXIT_UNREAD)).toEqual([`! ${EXIT_UNREAD}`, "a"]);
  });
  it("a paper order over $5,000 is one amber line ahead of the other facts, and no other fact is amber", () => {
    const over = "Over $5,000 in one order: check the size.";
    const cap = "Cap $200,000.00 (the paper account's buying power)";
    expect(texts({ facts: ["Comes to $6,000.00", over, cap], exit: { on: true, words: ["Stop 9.80."] } })).toEqual(["Stop 9.80.", `! ${over}`, "Comes to $6,000.00", cap]);
    expect(texts({ facts: ["Comes to $5,000.00", cap] })).toEqual(["Comes to $5,000.00", cap]);
  });
});

describe("the row's room in Quick Trade", () => {
  // jsdom lays nothing out, so the room is counted from the stylesheet's own sizes and the font's letter width.
  let css = "";
  beforeAll(async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
  });
  /** What stands between the braces after `head`, looked for from `from` on. */
  const body = (head: string, from = 0) => {
    const at = css.indexOf(head, from);
    if (at < 0) return "";
    let i = css.indexOf("{", at);
    const start = i + 1;
    for (let deep = 0; i < css.length; i++) if (css[i] === "{") deep++;
      else if (css[i] === "}" && !--deep) break;
    return css.slice(start, i);
  };
  const rule = (block: string, name: string) => block.split("\n").map((l) => l.trim()).filter((l) => l.startsWith(`${name} {`)).map((l) => l.slice(name.length)).join(" ");
  const num = (text: string, re: RegExp) => Number(re.exec(text)?.[1] ?? NaN);
  const WIDE = 330;
  const LETTER = 0.6;
  const EM = 12 * 1.1;
  const LARGE = 12 * 1.2;
  const under = () => num(css.slice(css.indexOf(".xr-box {")), /@container \(max-width: ([0-9]+)px\)/);
  const narrow = () => body(`@container (max-width: ${under()}px)`, css.indexOf(".xr-box {"));
  const finger = () => body("@media (max-width: 760px) and (pointer: coarse)", css.indexOf(".xr-box {"));

  it("is as high as the buttons where they grow for a finger, and one height for every state", () => {
    const button = num(body("@media (max-width: 760px) and (pointer: coarse)", css.indexOf("prefers-reduced-motion")), /button\.mini,[^{]*\{ min-height: ([0-9.]+)px/);
    expect(button).toBe(44);
    expect(num(rule(finger(), ".xr"), /height: max\([^,]+, ([0-9.]+)px\)/)).toBeGreaterThanOrEqual(button);
    // No state of the row has a height of its own.
    expect(css.match(/\.xr[.:][^{},]*\{[^}]*[ {]height:/g)).toBeNull();
  });

  it("a ticket's own form has the two lines, and no width cuts a price off", () => {
    expect(under()).toBeGreaterThan(16 * num(css, /form\.ticket \{[^}]*max-width: ([0-9.]+)rem/));
    expect(rule(css, ".xr-one")).not.toMatch(/nowrap|ellipsis/);
  });

  it("planned only is amber, what the server will watch is not", async () => {
    const style = document.createElement("style");
    // The rules of these words alone, in their order: the whole sheet is slow to lay on.
    const own = css.split("\n").filter((l) => /^\.xr-(one|planned)\b.*\bspan\b/.test(l)).join("\n");
    style.textContent = own.replaceAll("var(--warn)", "rgb(255, 176, 0)").replaceAll("var(--dim)", "rgb(184, 184, 184)");
    document.head.append(style);
    try {
      const colors = () => [...box.querySelectorAll<HTMLElement>(".xr-one span")].map((e) => getComputedStyle(e).color);
      let only = false;
      mount({ mode: "live", planned: () => only });
      await settle();
      expect(colors()).toEqual(["rgb(184, 184, 184)", "rgb(184, 184, 184)"]);
      only = true;
      ctl.refresh();
      expect(said()[0]).toContain("planned");
      expect(colors()).toEqual(["rgb(255, 176, 0)", "rgb(255, 176, 0)"]);
    } finally {
      style.remove();
    }
  });

  it("holds the words of a ticket with no price, and a price with its lowest sale, in full", async () => {
    at.price = null;
    mount();
    await settle();
    expect(said()).toEqual(["Stop 2% under your fill", "Target 4% over your fill"]);
    const small = rule(narrow(), ".xr-one span");
    expect(small).toContain("white-space: normal");
    const size = num(small, /font-size: ([0-9.]+)em/);
    const lines = (words: string, room: number) => {
      let n = 1;
      let len = 0;
      for (const w of words.split(" ")) {
        if (len && len + 1 + w.length > room) [n, len] = [n + 1, w.length];
        else len += (len ? 1 : 0) + w.length;
      }
      return n;
    };
    at.price = 1234.56;
    ctl.refresh();
    btn("Edit").click();
    type("Stop sells", "no_lower");
    type("No lower than", "1150.00");
    const two = said()[0].replace("Stop 2% ", "");
    // 1,209.8688, rounded down as the server does.
    expect(two).toBe("$1,209.86, min $1150.00");
    for (const em of [EM, LARGE])
      for (const [pad, gap] of [[6, 8], [num(rule(finger(), ".xr button.mini"), /padding: 0 ([0-9.]+)px/), num(rule(finger(), ".xr"), /column-gap: ([0-9.]+)px/)]]) {
        const buttons = 5 * LETTER * em + 4 * pad + 4;
        const room = Math.floor((WIDE - 3 * gap - buttons) / 2 / (LETTER * em * size));
        for (const words of ["under your fill", "about $1,209.87", two]) expect(lines(words, room), `${words} at ${em}`).toBeLessThanOrEqual(2);
        if (em === EM) expect(lines("under your fill", room)).toBe(1);
      }
    // The name and two lines under it are no higher than the row.
    const high = num(rule(narrow(), ".xr-one b, .xr-one span"), /line-height: ([0-9.]+)/) + 2 * size * num(small, /line-height: ([0-9.]+)/);
    expect(num(rule(narrow(), ".xr"), /height: ([0-9.]+)em/)).toBeGreaterThanOrEqual(high);
    // The order column can be narrower still: there the name may take two lines as well.
    const tight = body("@container (max-width: 262px)", css.indexOf(".xr-box {"));
    const gap = num(rule(tight, ".xr"), /column-gap: ([0-9.]+)px/);
    const col = (232 - 3 * gap - (5 * LETTER * EM + 4 * 6 + 4)) / 2;
    expect(lines("Target 12.5%", Math.floor(col / (LETTER * EM)))).toBeLessThanOrEqual(2);
    expect(lines("under your fill", Math.floor(col / (LETTER * EM * size)))).toBeLessThanOrEqual(2);
    const name = num(rule(narrow(), ".xr-one b, .xr-one span"), /line-height: ([0-9.]+)/);
    expect(num(rule(tight, ".xr"), /height: ([0-9.]+)em/)).toBeGreaterThanOrEqual(high + name);
  });
});
