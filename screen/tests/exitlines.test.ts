import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, fakeTimers, mount, reset, server } from "./schwabstub";
import { attachExitLines, exitMarks, serverLegs, snapPrice } from "../src/exitlines";
import type { ExitMode, ExitRow } from "../src/exitapi";

let ends: (() => void)[] = [];
afterEach(() => {
  ends.splice(0).forEach((f) => f());
  reset();
});

const row = (over: Partial<ExitRow> = {}): ExitRow => ({
  id: 7, broker: "alpaca", mode: "paper", symbol: "AMD", status: "on", version: 3, qty: "100", entry: "35.70",
  stop: { kind: "price", value: "35.00", price: "35.00" }, target: { kind: "price", value: "37.00", price: "37.00" },
  sale: "market", no_lower: null, floor: "31.50", watch: "yes", watch_words: "Watched by your server", checked_at: "2026-12-23T15:00:00Z",
  bid: "35.60", src: "Alpaca (all exchanges)", selling: null, words: "On.", since: "2026-12-23T14:00:00Z", ...over,
});
const words = (rows: ExitRow[], mode: ExitMode = "paper") => exitMarks(rows, mode).map((m) => m.words.replace(/ /g, " "));

describe("the words of each state", () => {
  it.each([
    ["watched", {}, ["Stop 35.00 · 100 · your server", "Target 37.00 · 100 · your server"]],
    ["not checked", { watch: "not_checked", checked_at: "2026-12-23T09:12:00Z" }, ["Stop 35.00 · NOT CHECKED since 4:12 am", "Target 37.00 · NOT CHECKED since 4:12 am"]],
    ["never checked", { watch: "not_checked", checked_at: null, target: null }, ["Stop 35.00 · NOT CHECKED"]],
    ["closed", { watch: "closed", watch_words: "Not watched until 4:00 am", target: null }, ["Stop 35.00 · waits for 4:00 am"]],
    ["closed over a weekend", { watch: "closed", watch_words: "Market closed. Watched again Sun 8:00 pm", target: null }, ["Stop 35.00 · waits for Sun 8:00 pm"]],
    ["closed, both times named", { watch: "closed", watch_words: "Closed at 8:00 pm. Watched again at 4:00 am.", target: null }, ["Stop 35.00 · waits for 4:00 am"]],
    ["closed, no time said", { watch: "closed", watch_words: "Market closed", target: null }, ["Stop 35.00 · market closed"]],
    ["halted", { watch: "halted", target: null }, ["Stop 35.00 · HALTED"]],
    ["reached, and under its floor", { words: "AMD is 31.10, under your floor of 31.50. Not sold. Sell now sells it at any price." }, ["Stop 35.00 · NOT SOLD, under your floor", "Target 37.00 · 100 · your server"]],
    ["reached with no price to sell at", { words: "No fresh price for AMD, so nothing was sent.", target: null }, ["Stop 35.00 · NOT SOLD, no fresh price"]],
    ["a target reached with part of a share left", { bid: "37.10", words: "Only part of a share is left, and it cannot go at a limit price." }, ["Stop 35.00 · 100 · your server", "Target 37.00 · NOT SOLD, part of a share"]],
    ["under its floor, but not checked since", { watch: "not_checked", checked_at: null, words: "AMD is 31.10, under your floor of 31.50. Not sold.", target: null }, ["Stop 35.00 · NOT CHECKED"]],
    // What it covers is nought while its sale holds the shares.
    ["selling all it covers", { status: "selling", qty: "0", selling: { kind: "stop", qty: "100", price: "34.65" } }, ["Selling 100 at 34.65", "Target 37.00 · 100"]],
    ["one trade under the stop", { words: "Only one trade at 34.90, under your stop. Waiting for a second." }, ["Stop 35.00 · Only one trade at 34.90, under your stop. Waiting for a second.", "Target 37.00 · 100 · your server"]],
    ["one trade, said where it is watched, after other words", { words: "On since 10:02 am.", watch_words: "Watched by your server. Only one trade at 34.90, under your stop. Waiting for a second.", target: null }, ["Stop 35.00 · Only one trade at 34.90, under your stop. Waiting for a second."]],
    ["one trade, but not checked since", { watch: "not_checked", checked_at: null, words: "Only one trade at 34.90, under your stop. Waiting for a second.", target: null }, ["Stop 35.00 · NOT CHECKED"]],
    ["waiting", { status: "waiting", target: null }, ["Stop 35.00 · 100 · waits for your buy to fill"]],
    ["needs you", { status: "needs_you", target: null }, ["Stop 35.00 · NEEDS YOU"]],
    ["selling", { status: "selling", target: null, selling: { kind: "stop", qty: "100", price: "34.91" } }, ["Selling 100 at 34.91"]],
    ["selling at the market", { status: "selling", target: null, selling: { kind: "stop", qty: "60", price: null } }, ["Selling 60 at the market"]],
    ["trailing by percent", { stop: { kind: "trail_pct", value: "2", price: "35.00" }, target: null }, ["Trailing stop 35.00 (2%) · 100 · your server"]],
    ["trailing by dollars", { stop: { kind: "trail_dollars", value: "0.50", price: "35.00" }, target: null }, ["Trailing stop 35.00 ($0.5) · 100 · your server"]],
    ["under a dollar", { stop: { kind: "price", value: "0.4512", price: "0.4512" }, target: null, qty: "2500" }, ["Stop 0.4512 · 2500 · your server"]],
    ["sold", { status: "sold" }, []],
    ["ended", { status: "ended" }, []],
    ["the other mode's", { mode: "live" }, []],
  ] as [string, Partial<ExitRow>, string[]][])("%s", (_n, over, want) => {
    expect(words([row(over)])).toEqual(want);
  });

  it("can be dragged only while it is not selling; no line has a cancel", () => {
    const drags = (status: ExitRow["status"]) => exitMarks([row({ status, selling: status === "selling" ? { kind: "stop", qty: "100", price: "34.9" } : null })], "paper").map((m) => m.drag);
    expect([drags("on"), drags("waiting"), drags("needs_you"), drags("selling")]).toEqual([[true, true], [true, true], [true, true], [false, false]]);
    expect(exitMarks([row()], "paper").some((m) => m.cancel)).toBe(false);
  });

  it("stop, target and trailing each have a colour, none of them an order's or a browser rule's", () => {
    const lines = [...exitMarks([row()], "paper"), ...exitMarks([row({ stop: { kind: "trail_pct", value: "2", price: "35" }, target: null })], "paper")].map((m) => m.look!.line);
    expect(new Set(lines).size).toBe(3);
    for (const taken of ["#00c087", "#f23645", "#1d7ff2", "#089981", "#f59e0b", "#8fa8ff"]) expect(lines).not.toContain(taken);
    const alarm = exitMarks([row({ status: "needs_you" })], "paper")[0].look!;
    expect(alarm.back).not.toBe(exitMarks([row()], "paper")[0].look!.back);
    const one = exitMarks([row({ words: "Only one trade at 34.90, under your stop. Waiting for a second." })], "paper").map((m) => m.look!.back);
    expect(one).toEqual([alarm.back, exitMarks([row()], "paper")[1].look!.back]);
    const kept = exitMarks([row({ words: "AMD is 31.10, under your floor of 31.50. Not sold." })], "paper");
    expect(kept.map((m) => [m.look!.back, m.long])).toEqual([[alarm.back, true], [exitMarks([row()], "paper")[1].look!.back, undefined]]);
  });

  it("what is said of it at the chart's edge: its name and price, and a state only where it is not calm", () => {
    const edge = (over: Partial<ExitRow>) => exitMarks([row({ target: null, ...over })], "paper")[0].edge;
    expect(edge({})).toEqual({ name: "Stop 35.00" });
    expect(edge({ status: "needs_you" })).toEqual({ name: "Stop 35.00", state: "NEEDS YOU" });
    expect(edge({ words: "AMD is 31.10, under your floor of 31.50. Not sold." })).toEqual({ name: "Stop 35.00", state: "NOT SOLD, under your floor" });
    expect(edge({ status: "selling", selling: { kind: "stop", qty: "60", price: "34.65" } })).toEqual({ name: "Selling at 34.65" });
  });

  it("at the edge too, whose it is where the chart names accounts", () => {
    const edge = (over: Partial<ExitRow>) => exitMarks([row({ target: null, ...over })], "paper", { tag: () => "…0001" })[0].edge;
    expect(edge({})).toEqual({ name: "Stop 35.00", tag: "…0001" });
    expect(edge({ status: "needs_you" })).toEqual({ name: "Stop 35.00", tag: "…0001", state: "NEEDS YOU" });
    expect(edge({ status: "selling", selling: { kind: "stop", qty: "60", price: "34.65" } })).toEqual({ name: "Selling at 34.65", tag: "…0001" });
  });

  it("which browser rules a server row stands for", () => {
    expect(serverLegs([row({ target: null })], "amd")).toEqual({ stop: true, target: false });
    expect(serverLegs([row({ status: "sold" })], "AMD")).toEqual({ stop: false, target: false });
    expect(serverLegs([row({ symbol: "BRK.B" })], "BRK-B").stop).toBe(true);
    expect(serverLegs([row({ symbol: "ABC.D" })], "ABCD").stop).toBe(false);
  });

  it.each([[9.604, "9.60"], [1.006, "1.01"], [0.99996, "1.00"], [0.45678, "0.4568"], [0.00001, null], [-1, null], [NaN, null]] as [number, string | null][])("a drop at %s asks for %s", (v, want) => {
    expect(snapPrice(v)).toBe(want);
  });
});

type Answer = { status?: number; body?: any; raw?: string } | "never";
async function open(first: ExitRow[], mode: ExitMode = "paper") {
  fakeTimers();
  server();
  const { v, host } = mount(SAFE);
  await v.show("SCHX");
  await vi.advanceTimersByTimeAsync(50);
  const posts: { path: string; body: any }[] = [];
  const answers: Answer[] = [];
  const waiting: ((a: Exclude<Answer, "never">) => void)[] = [];
  const inner = globalThis.fetch;
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    if (!path.startsWith("/api/alpaca/exits/")) return inner(path, init);
    posts.push({ path: path.slice("/api/alpaca/exits/".length), body: JSON.parse(String(init.body)) });
    const next = answers.shift() ?? "never";
    const a = next === "never" ? await new Promise<Exclude<Answer, "never">>((r) => waiting.push(r)) : next;
    return new Response(a.raw ?? JSON.stringify(a.body), { status: a.status ?? 200 });
  });
  const t = { rows: first, symbol: "AMD", rereads: 0 };
  const said = document.createElement("div");
  document.body.append(said);
  const lines = attachExitLines({ chart: v, broker: "alpaca", mode, symbol: () => t.symbol, rows: () => t.rows, say: (n) => said.replaceChildren(...n), reread: () => void t.rereads++ });
  ends.push(() => (lines.stop(), v.dispose()));
  const el = (which: string, id = 7) => host.querySelector(`.cv-mark[data-key="xl-${mode}-${id}-${which}"]`) as HTMLElement | null;
  const label = (which: string, id = 7) => el(which, id)?.querySelector(".cv-mark-words")?.textContent?.replace(/ /g, " ") ?? null;
  const price = (which: string) => el(which)?.querySelector(".cv-mark-tag")?.textContent ?? null;
  let last = 0;
  const at = (p: number) => ({ bubbles: true, cancelable: true, clientY: (last = (40 - p) * 30) });
  const down = (which: string, p: number) => el(which)!.querySelector(".cv-mark-label")!.dispatchEvent(new MouseEvent("pointerdown", at(p)));
  const move = (which: string, p: number) => el(which)!.querySelector(".cv-mark-label")!.dispatchEvent(new MouseEvent("pointermove", at(p)));
  const up = (which: string, p?: number) => el(which)!.querySelector(".cv-mark-label")!.dispatchEvent(new MouseEvent("pointerup", p === undefined ? { bubbles: true, clientY: last } : at(p)));
  const tick = () => vi.advanceTimersByTimeAsync(5);
  const drag = async (which: string, from: number, to: number) => {
    down(which, from);
    move(which, to);
    up(which);
    await tick();
  };
  const button = (name: string) => [...said.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement | undefined;
  const heard = (r: ExitRow[]) => ((t.rows = r), lines.paint());
  return { t, v, host, lines, posts, answers, waiting, said, el, label, price, down, move, up, drag, tick, button, heard };
}
const moved = (over: Partial<ExitRow>) => ({ body: { moved: true, exit: row({ version: 4, ...over }) } });
const stop = (price: string): Partial<ExitRow> => ({ stop: { kind: "price", value: price, price } });

describe("dragging a stop", () => {
  it("the solid line stays at the server's price, a dashed one follows, let go sends once, and the line moves when the server says so", async () => {
    const x = await open([row()]);
    x.down("stop", 35);
    x.move("stop", 34.6);
    expect([x.price("stop"), x.price("to"), x.label("to")]).toEqual(["35.00", "34.60", "Stop 34.60"]);
    expect(x.el("to")!.style.borderTopStyle).toBe("dashed");
    expect(x.posts).toEqual([]);
    x.up("stop");
    await x.tick();
    expect(x.posts).toEqual([{ path: "move", body: { id: 7, version: 3, which: "stop", price: "34.60" } }]);
    expect([x.price("stop"), x.label("to")]).toEqual(["35.00", "moving to 34.60..."]);
    // Stop and target share the version: neither is dragged until the answer.
    await x.drag("stop", 35, 34);
    await x.drag("target", 37, 38);
    expect(x.posts.length).toBe(1);
    x.waiting[0](moved(stop("34.60")));
    await x.tick();
    expect([x.price("stop"), x.el("to"), x.t.rereads, x.said.textContent]).toEqual(["34.60", null, 1, ""]);
    // A read asked before the move comes after it.
    x.heard([row()]);
    expect(x.price("stop")).toBe("34.60");
    x.answers.push(moved({ ...stop("34.20"), version: 5 }));
    await x.drag("stop", 34.6, 34.2);
    expect(x.posts[1].body.version).toBe(4);
    expect(x.price("stop")).toBe("34.20");
    // The same version with a price the server moved itself: the read's.
    x.heard([row({ version: 5, ...stop("34.25") })]);
    expect(x.price("stop")).toBe("34.25");
  });

  it("a target moves the same way", async () => {
    const x = await open([row()]);
    x.answers.push({ body: { moved: true, exit: row({ version: 4, target: { kind: "price", value: "38.50", price: "38.50" } }) } });
    await x.drag("target", 37, 38.5);
    expect(x.posts[0].body).toEqual({ id: 7, version: 3, which: "target", price: "38.50" });
    expect(x.price("target")).toBe("38.50");
  });

  it.each([["pointercancel"], ["lostpointercapture"], ["Escape"]])("%s during the drag sends nothing", async (how) => {
    const x = await open([row()]);
    x.down("stop", 35);
    x.move("stop", 34);
    const l = x.el("stop")!.querySelector(".cv-mark-label")!;
    if (how === "Escape") document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    else l.dispatchEvent(new MouseEvent(how, { bubbles: true }));
    x.move("stop", 33);
    x.up("stop");
    await x.tick();
    expect([x.posts, x.price("stop"), x.el("to"), x.said.textContent]).toEqual([[], "35.00", null, ""]);
  });

  it("a click, a drop within a tick, and a drag back to where it was send nothing; a whole tick is a move", async () => {
    const y = await open([row()]);
    y.down("stop", 35);
    y.up("stop");
    await y.drag("stop", 35, 35);
    y.down("stop", 35);
    y.move("stop", 36);
    y.move("stop", 35.004);
    expect(y.label("to")).toContain("drag to a new price");
    y.up("stop");
    await y.tick();
    expect(y.posts).toEqual([]);
    // By the hooks alone: a cent is less than a pixel on this chart.
    let hands: any;
    let shown: any[] = [];
    const bare = { markLayer: (h: any) => ((hands = h), { set: (m: any[]) => (shown = m), stop: () => {} }) };
    ends.push(attachExitLines({ chart: bare as any, broker: "alpaca", mode: "paper", symbol: () => "AMD", rows: () => [row()], say: () => {}, reread: () => {} }).stop);
    const key = "xl-paper-7-stop";
    for (const [to, sent] of [[35.009, 0], [34.991, 0], [35.01, 1]]) {
      hands.edge(key, "start");
      hands.drag(key, to);
      const said = shown.find((m) => m.ghost).words;
      hands.edge(key, "end");
      await y.tick();
      expect([y.posts.length, /drag to a new price/.test(said)], String(to)).toEqual([sent, !sent]);
    }
    expect(y.posts[0].body.price).toBe("35.01");
  });

  it("under a dollar the price goes to a hundredth of a cent", async () => {
    const x = await open([row({ ...stop("0.4500"), target: null })]);
    let hands: any;
    const bare = { markLayer: (h: any) => ((hands = h), { set: () => {}, stop: () => {} }) };
    ends.push(attachExitLines({ chart: bare as any, broker: "alpaca", mode: "paper", symbol: () => "AMD", rows: () => x.t.rows, say: () => {}, reread: () => {} }).stop);
    hands.edge("xl-paper-7-stop", "start");
    hands.drag("xl-paper-7-stop", 0.62347);
    hands.edge("xl-paper-7-stop", "end");
    await x.tick();
    expect(x.posts[0].body.price).toBe("0.6235");
  });

  it.each([["under the pane, over the volume", 29.5], ["far under it", 2], ["over it", 40.5]])("let go %s, where no line shows: nothing is sent", async (_n, to) => {
    const x = await open([row()]);
    x.down("stop", 35);
    x.move("stop", 33);
    expect(x.label("to")).toBe("Stop 33.00");
    x.move("stop", to);
    expect([x.label("to"), x.price("to")], "the dashed line is back at the stop").toEqual(["Stop 35.00 · drag to a new price", "35.00"]);
    x.up("stop");
    await x.tick();
    expect([x.posts, x.price("stop"), x.el("to"), x.said.textContent]).toEqual([[], "35.00", null, ""]);
    // Let go there with no move seen on the way; and back over the pane it goes on as before.
    x.down("stop", 35);
    x.move("stop", 33);
    x.up("stop", to);
    await x.tick();
    expect(x.posts).toEqual([]);
    x.down("stop", 35);
    x.move("stop", to);
    x.move("stop", 34);
    x.up("stop");
    await x.tick();
    expect(x.posts.map((p) => p.body.price)).toEqual(["34.00"]);
  });

  it("a trailing stop: the dashed line says the new distance, and what the server answers still trails", async () => {
    const trail = (price: string, value: string): Partial<ExitRow> => ({ stop: { kind: "trail_pct", value, price }, target: null });
    const x = await open([row(trail("35.28", "2"))]);
    x.down("stop", 35.28);
    x.move("stop", 34.56);
    expect(x.label("to")).toBe("Trailing stop 34.56 · about 4% under the high");
    x.answers.push(moved(trail("34.56", "4")));
    x.up("stop");
    await x.tick();
    expect(x.posts[0].body).toEqual({ id: 7, version: 3, which: "stop", price: "34.56" });
    expect(x.label("stop")).toBe("Trailing stop 34.56 (4%) · 100 · your server");
  });

  it("the sale starting under the pointer: the drag ends, nothing is sent, and it is said", async () => {
    const x = await open([row()]);
    x.down("stop", 35);
    x.move("stop", 34);
    x.heard([row({ version: 4, status: "selling", words: "Selling 100 at 34.91.", selling: { kind: "stop", qty: "100", price: "34.91" } })]);
    x.up("stop");
    await x.tick();
    expect(x.posts).toEqual([]);
    expect(x.said.textContent).toContain("Nothing was moved");
    expect(x.label("stop")).toBe("Selling 100 at 34.91");
  });

  it("the version a drag began with is the one sent", async () => {
    const x = await open([row()]);
    x.down("stop", 35);
    x.move("stop", 34);
    x.heard([row({ version: 4, ...stop("34.70") })]);
    x.answers.push({ body: { moved: false, why: "version", words: "", exit: row({ version: 4, ...stop("34.70") }) } });
    x.up("stop");
    await x.tick();
    expect(x.posts[0].body.version).toBe(3);
    expect(x.said.textContent).toContain("Changed elsewhere, now 34.70.");
    expect(x.price("stop")).toBe("34.70");
  });
});

describe("when the server does not move it", () => {
  it("changed elsewhere: the price it has now; taken off elsewhere: that", async () => {
    const x = await open([row()]);
    x.answers.push({ body: { moved: false, why: "version", exit: row({ version: 5, ...stop("34.70") }) } }, { body: { moved: false, why: "version", exit: row({ version: 6, stop: null }) } });
    await x.drag("stop", 35, 34);
    expect(x.said.textContent).toContain("Changed elsewhere, now 34.70.");
    expect([x.price("stop"), x.el("to"), x.t.rereads]).toEqual(["34.70", null, 1]);
    await x.drag("stop", 34.7, 34);
    expect(x.said.textContent).toContain("Changed elsewhere, the stop was taken off.");
    expect(x.el("stop")).toBeNull();
    expect(x.label("target")).toContain("Target 37.00");
  });

  it("refused in words: the dashed line goes, the reason shows, the old stop stays", async () => {
    const x = await open([row()]);
    x.answers.push({ status: 400, body: { error: "A stop has to be above zero." } });
    await x.drag("stop", 35, 34);
    expect(x.said.textContent).toContain("A stop has to be above zero.");
    expect([x.price("stop"), x.el("to"), x.t.rereads]).toEqual(["35.00", null, 1]);
  });

  it.each([
    ["no price", { moved: false, why: "no_price", words: "There is no fresh price for AMD.", exit: row() }, /no fresh price for AMD\. The stop stays at 35\.00\./],
    ["selling", { moved: false, why: "selling", words: "It is selling now.", exit: row({ version: 4, status: "selling", selling: { kind: "stop", qty: "100", price: "34.9" } }) }, /It is selling now\./],
    ["ended", { moved: false, why: "ended", words: "It has ended.", exit: row({ version: 4, status: "ended" }) }, /It has ended\./],
  ] as [string, any, RegExp][])("%s: said, and nothing offers to sell", async (_n, body, said) => {
    const x = await open([row()]);
    x.answers.push({ body });
    await x.drag("stop", 35, 34);
    expect(x.said.textContent).toMatch(said);
    expect(x.button("Sell now")).toBeUndefined();
    expect(x.posts.length).toBe(1);
  });

  it.each([
    ["no answer in time", "never" as Answer, /No answer yet: the move to 34\.00 may or may not have been made/],
    ["an answer that cannot be read", { raw: "<html>" } as Answer, /could not be read|may or may not/],
    ["an answer about another row", { body: { moved: true, exit: row({ id: 9, version: 4 }) } } as Answer, /could not be read/],
  ])("%s: nothing is guessed, the list is read again, and the line is held until it is", async (_n, a, said) => {
    const x = await open([row()]);
    x.answers.push(a);
    await x.drag("stop", 35, 34);
    if (a === "never") {
      expect(x.label("to")).toBe("moving to 34.00...");
      await vi.advanceTimersByTimeAsync(15_000);
    }
    expect(x.said.textContent).toMatch(said);
    expect([x.price("stop"), x.el("to"), x.t.rereads]).toEqual(["35.00", null, 1]);
    expect(x.label("stop")).toContain("reading it again");
    await x.drag("stop", 35, 33);
    expect(x.posts.length, "held").toBe(1);
    x.heard([row({ version: 4, ...stop("34.00") })]);
    expect(x.label("stop")).toBe("Stop 34.00 · 100 · your server");
    await x.drag("stop", 34, 33);
    expect(x.posts[1].body.version).toBe(4);
  });

  it("an answer that comes late is taken by its version, and said", async () => {
    const x = await open([row()]);
    await x.drag("stop", 35, 34);
    await vi.advanceTimersByTimeAsync(15_000);
    x.waiting[0](moved(stop("34.00")));
    await x.tick();
    expect(x.price("stop")).toBe("34.00");
    expect(x.said.textContent).toContain("Your server has answered: now 34.00.");
    // A late one older than what was read since changes nothing.
    const y = await open([row()]);
    await y.drag("stop", 35, 34);
    await vi.advanceTimersByTimeAsync(15_000);
    y.heard([row({ version: 9, ...stop("33.00") })]);
    y.waiting[0](moved(stop("34.00")));
    await y.tick();
    expect(y.price("stop")).toBe("33.00");
  });
});

describe("a stop that would sell at once", () => {
  const would = (over: Partial<ExitRow> = {}, w = "") => ({ body: { moved: false, why: "would_sell", words: w, exit: row({ bid: "35.55", ...over }) } });
  const asked = async (over: Partial<ExitRow> = {}, w = "", mode: ExitMode = "paper") => {
    const x = await open([row({ mode })], mode);
    x.answers.push(would({ mode, ...over }, w));
    await x.drag("stop", 35, 35.6);
    return x;
  };

  it("asks in dollars, the old stop stays, and only a tap on Sell now sells", async () => {
    const x = await asked();
    expect(x.said.textContent).toContain("AMD is 35.55. A stop at 35.60 sells 100 now at about 35.55. Sell now?");
    expect([...x.said.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Sell now", "Keep the old stop"]);
    expect([x.price("stop"), x.label("stop"), x.el("to")]).toEqual(["35.00", "Stop 35.00 · 100 · your server", null]);
    expect(x.posts.length).toBe(1);
    x.answers.push({ body: { exit: row({ version: 4, status: "selling", words: "Selling 100 at 35.50.", selling: { kind: "stop", qty: "100", price: "35.50" } }) } });
    const b = x.button("Sell now")!;
    b.click();
    b.click();
    await x.tick();
    expect(x.posts.slice(1)).toEqual([{ path: "sell-now", body: { id: 7, version: 3 } }]);
    expect(x.label("stop")).toBe("Selling 100 at 35.50");
    expect(x.said.textContent).toContain("Selling 100 at 35.50.");
  });

  it("Keep the old stop: the question goes, nothing is sold, and it can be dragged again", async () => {
    const x = await asked();
    const sell = x.button("Sell now")!;
    x.button("Keep the old stop")!.click();
    sell.click();
    await x.tick();
    expect([x.posts.length, x.said.textContent, x.price("stop")]).toEqual([1, "", "35.00"]);
    await x.drag("stop", 35, 34);
    expect(x.posts[1].path).toBe("move");
  });

  it("the question is brought into sight; other words do not move the page", async () => {
    const seen: string[] = [];
    (HTMLElement.prototype as any).scrollIntoView = function () {
      seen.push(this.textContent);
    };
    try {
      const x = await asked();
      expect(seen.length).toBe(1);
      expect(seen[0]).toContain("Sell now?");
      x.heard([row({ version: 4, ...stop("34.00") })]);
      expect(seen.length).toBe(1);
    } finally {
      delete (HTMLElement.prototype as any).scrollIntoView;
    }
  });

  it("LIVE says so, and that it is real money", async () => {
    const x = await asked({}, "", "live");
    expect(x.said.textContent).toContain("Alpaca LIVE · REAL MONEY");
  });

  it("a target asks as a target", async () => {
    const x = await open([row()]);
    x.answers.push(would({ bid: "36.10" }));
    await x.drag("target", 37, 36);
    expect(x.said.textContent).toContain("AMD is 36.10. A target at 36.00 sells 100 now at about 36.10. Sell now?");
    expect(x.button("Keep the old target")).toBeDefined();
  });

  it("with no bid, or a price it may not reach, the server's words are the question", async () => {
    const x = await asked({ bid: null }, "A stop at 35.60 sells 100 AMD now.");
    expect(x.said.textContent).toContain("A stop at 35.60 sells 100 AMD now. Sell now?");
    const y = await asked({ sale: "no_lower", no_lower: "36.00" }, "It would sell 100 AMD now, no lower than 36.00.");
    expect(y.said.textContent).toContain("no lower than 36.00. Sell now?");
    expect(y.said.textContent).not.toContain("at about");
  });

  it.each([
    ["the server's words", "Nothing can be sold until trading opens Sun 8:00 pm. The last price is 35.55, from 4:00 pm.", "Nothing can be sold until trading opens Sun 8:00 pm. The last price is 35.55, from 4:00 pm. The stop stays at 35.00."],
    ["no words", "", "Nothing can be sold until trading opens. The stop stays at 35.00."],
  ])("while the market is closed nothing offers to sell, %s", async (_n, w, said) => {
    const x = await asked({ watch: "closed", watch_words: "Watched again Sun 8:00 pm" }, w);
    expect(x.said.textContent).toContain(said);
    expect([...x.said.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["OK"]);
    expect([x.posts.length, x.price("stop"), x.el("to")]).toEqual([1, "35.00", null]);
  });

  it("the market closes over the question: it goes, and says why; the read from before it does not count", async () => {
    const x = await open([row({ watch: "closed", watch_words: "Watched again 9:30 am" })]);
    x.answers.push(would());
    await x.drag("stop", 35, 35.6);
    expect(x.button("Sell now"), "opened since that read").toBeDefined();
    const sell = x.button("Sell now")!;
    x.heard([row({ bid: "35.55" })]);
    expect(x.button("Sell now")).toBeDefined();
    x.heard([row({ watch: "closed", watch_words: "Watched again Sun 8:00 pm" })]);
    expect(x.said.textContent).toContain("Trading has closed: nothing can be sold until it opens. Nothing was sold. The stop stays at 35.00.");
    expect(x.button("Sell now")).toBeUndefined();
    sell.click();
    await x.tick();
    expect(x.posts.length).toBe(1);
  });

  it.each(["the row changes", "it begins to sell", "the chart shows another stock", "a minute passes", "the lines are taken off"])("%s: the question is gone and its button sells nothing", async (how) => {
    const x = await asked();
    const sell = x.button("Sell now")!;
    if (how === "the row changes") x.heard([row({ version: 4, ...stop("34.00") })]);
    if (how === "it begins to sell") x.heard([row({ version: 4, status: "selling", selling: { kind: "stop", qty: "100", price: "34.9" } })]);
    if (how === "the chart shows another stock") ((x.t.symbol = "NVDA"), x.lines.paint());
    if (how === "a minute passes") await vi.advanceTimersByTimeAsync(60_000);
    if (how === "the lines are taken off") x.lines.stop();
    expect(x.button("Sell now")).toBeUndefined();
    sell.click();
    await x.tick();
    expect(x.posts.length).toBe(1);
  });

  it("Sell now with no answer: it may have been sent, and it is held until read again", async () => {
    const x = await asked();
    x.button("Sell now")!.click();
    await vi.advanceTimersByTimeAsync(15_000);
    expect(x.said.textContent).toContain("the sale may have been sent");
    expect(x.button("Sell now")).toBeUndefined();
    await x.drag("stop", 35, 35.6);
    expect(x.posts.length).toBe(2);
    expect(x.t.rereads).toBeGreaterThanOrEqual(2);
  });

  it("Sell now refused: the reason", async () => {
    const x = await asked();
    x.answers.push({ status: 409, body: { error: "The stop has changed: look again." } });
    x.button("Sell now")!.click();
    await x.tick();
    expect(x.said.textContent).toContain("The stop has changed: look again.");
  });
});

describe("whose lines a chart shows", () => {
  it("only the shown stock's; a drag does not go on over another stock's prices", async () => {
    const x = await open([row(), row({ id: 8, symbol: "NVDA", ...stop("33.00") })]);
    expect([!!x.el("stop"), !!x.el("stop", 8)]).toEqual([true, false]);
    x.down("stop", 35);
    x.move("stop", 34);
    x.t.symbol = "NVDA";
    x.lines.paint();
    expect([!!x.el("stop"), !!x.el("stop", 8), !!x.el("to")]).toEqual([false, true, false]);
    await x.tick();
    expect(x.posts).toEqual([]);
  });

  it("two brokers' rows of one number are two lines, and each chart part draws its own broker's", async () => {
    const theirs = row({ broker: "webull", account: "W1", ...stop("34.50") });
    const x = await open([row(), theirs]);
    const other = attachExitLines({ chart: x.v, broker: "webull", mode: "paper", symbol: () => "AMD", rows: () => x.t.rows, say: () => {}, reread: () => {} });
    const at = (k: string) => [...x.host.querySelectorAll(`[data-key="${k}"] .cv-mark-tag`)].map((e) => e.textContent);
    expect([at("xl-paper-7-stop"), at("xl-webull-paper-7-stop")]).toEqual([["35.00"], ["34.50"]]);
    other.stop();
    expect([at("xl-paper-7-stop"), at("xl-webull-paper-7-stop")]).toEqual([["35.00"], []]);
  });

  it("paper and LIVE of one stock are two lines, each named, and a drag moves its own", async () => {
    const x = await open([row()]);
    const live = attachExitLines({ chart: x.v, broker: "alpaca", mode: "live", symbol: () => "AMD", rows: () => [row({ id: 7, mode: "live", version: 11, ...stop("35.02") })], say: () => {}, reread: () => {} });
    const badge = (k: string) => x.host.querySelector(`[data-key="${k}"] .cv-mark-badge`)!.textContent;
    expect([badge("xl-paper-7-stop"), badge("xl-live-7-stop")]).toEqual(["PAPER", "LIVE"]);
    await x.drag("stop", 35, 34);
    expect(x.posts.map((p) => p.body.version)).toEqual([3]);
    live.stop();
    expect(x.host.querySelector('[data-key="xl-live-7-stop"]')).toBeNull();
    expect(x.el("stop")).not.toBeNull();
  });

  it.each([
    ["no read comes", () => null],
    ["each read brings the same old look", () => row({ target: null })],
  ] as [string, () => ExitRow | null][])("%s: after a minute and a half the line no longer says it is watched", async (_n, next) => {
    let now = Date.parse("2026-12-23T15:00:01Z");
    const spy = vi.spyOn(Date, "now").mockImplementation(() => now);
    try {
      const x = await open([row({ target: null })]);
      const pass = async (s: number) => {
        for (let k = 0; k < s; k += 10) {
          now += 10_000;
          const r = next();
          if (r) x.t.rows = [r];
          await vi.advanceTimersByTimeAsync(10_000);
        }
      };
      await pass(80);
      expect(x.label("stop")).toBe("Stop 35.00 · 100 · your server");
      await pass(20);
      expect(x.label("stop")).toBe("Stop 35.00 · NOT CHECKED since 10:00 am");
      x.heard([row({ target: null, checked_at: "2026-12-23T15:01:40Z" })]);
      expect(x.label("stop")).toBe("Stop 35.00 · 100 · your server");
    } finally {
      spy.mockRestore();
    }
  });

  it("a sentence wraps inside a narrow chart, two lines at most, and the ordinary words stay on one", async () => {
    expect(exitMarks([row({ words: "Only one trade at 34.90, under your stop. Waiting for a second." })], "paper").map((m) => m.long)).toEqual([true, undefined]);
    expect(exitMarks([row()], "paper").map((m) => m.long)).toEqual([undefined, undefined]);
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    const rule = (name: string) => css.split("\n").find((l) => l.startsWith(`${name} {`)) ?? "";
    expect(rule(".cv-mark.long .cv-mark-label.pill")).toMatch(/max-width: max\(100% - \d+px, \d+px\)/);
    expect(rule(".cv-mark.long .cv-mark-label.pill > .cv-mark-words")).toMatch(/min-width: 0; white-space: normal;.*-webkit-line-clamp: 2; overflow: hidden/);
  });

  it("a chart without layers has no lines and no fault", () => {
    const l = attachExitLines({ chart: {} as any, broker: "alpaca", mode: "paper", symbol: () => "AMD", rows: () => [row()], say: () => {}, reread: () => {} });
    l.paint();
    l.stop();
  });
});
