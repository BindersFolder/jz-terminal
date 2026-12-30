import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { aBot, aTrade, botFake, signal, type Fake } from "./botfake";

const NOTHING = "Watches only, sends no order";
let f: Fake;

beforeEach(() => {
  vi.resetModules();
  vi.useFakeTimers();
  localStorage.clear();
  document.body.replaceChildren();
});
afterEach(() => {
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const settle = () => vi.advanceTimersByTimeAsync(20);
const text = (el: Element | null | undefined) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();

/** AskJ's chat with its answers 810 and 812. */
async function chat(...bots: any[]) {
  f = botFake(bots);
  f.other["/api/claude"] = {
    conversation: 3,
    messages: [
      { id: 809, role: "user", text: "How is QMVR?" },
      { id: 810, role: "assistant", text: "Quiet so far.", status: "done" },
      { id: 811, role: "user", text: "Hey bot, buy QMVR over 5 with a stop at 4.80" },
      { id: 812, role: "assistant", text: "Here is the rule.", status: "done" },
    ],
    tool_calls: [],
    drafts: [],
  };
  vi.stubGlobal("fetch", f.fetch);
  const { claudeView } = await import("../src/claude");
  const v = claudeView();
  document.body.append(v.el);
  await v.refresh();
  await settle();
  return v;
}

const card = () => document.querySelector<HTMLElement>(".bot-card")!;
const button = (words: string, at: ParentNode = card()) => [...at.querySelectorAll<HTMLButtonElement>("button")].find((b) => text(b) === words);
const line = (key: string) => card().querySelector<HTMLElement>(`[data-line="${key}"]`)!;
const tapLine = (key: string) => line(key).querySelector<HTMLButtonElement>(".bot-v")!.click();
const field = (name: string) => card().querySelector<HTMLInputElement>(`[name="${name}"], [aria-label="${name}"]`)!;
const save = () => card().querySelector<HTMLFormElement>(".bot-edit")!.requestSubmit();

describe("a bot's card in AskJ's chat", () => {
  it("stands under the answer the bot came from, with its lines, what AskJ filled in, and that it sends no order", async () => {
    await chat(aBot(), aBot({ id: 8, message_id: 555, name: "OTHER" }), aBot({ id: 9, message_id: null, name: "TYPED ON THE PAGE" }));
    const cards = document.querySelectorAll(".bot-card");
    expect(cards.length).toBe(1);
    const under = card().closest(".cmsg")!;
    expect(text(under)).toContain("Here is the rule.");
    for (const w of ["QMVR over $5.00", "Runs Mon Dec 28, until 3:45 PM", "QMVR trades over $5.00", "now $4.91", "The price is already over $5.00.", "AskJ filled this in"]) expect(text(card())).toContain(w);
    expect(text(card())).toContain(NOTHING);
    expect([...card().querySelectorAll(".violet")].map(text)).toEqual(["once, paying up to $5.05", "or 3:45 PM"]);
    expect([...card().querySelectorAll(".bot-acts button")].map(text)).toEqual(["Start", "Cancel"]);
  });

  it("does not say that AskJ filled something in when it did not", async () => {
    await chat(aBot({ lines: aBot().lines.map((l: any) => ({ ...l, parts: l.parts.map((p: any) => ({ t: p.t })) })) }));
    expect(text(card())).not.toContain("AskJ filled this in");
  });

  it("a tapped line opens its fields in place, and Save sends the whole rule with its version", async () => {
    await chat(aBot());
    tapLine("do");
    expect(field("not_over").value).toBe("5.05");
    expect(field("Stop: value").value).toBe("4.80");
    expect(field("times").value).toBe("1");
    expect(document.activeElement).toBe(field("not_over"));
    field("not_over").value = "$5.10";
    save();
    await settle();
    const sent = f.posts();
    expect(sent.map((s) => s.to)).toEqual(["POST /api/bots/7/rule"]);
    expect(sent[0].body.version).toBe(1);
    expect(sent[0].body.rule).toEqual({ ...aBot().rule, do: { act: "buy", not_over: "5.10", stop: { price: "4.80" }, times: 1 } });
    expect(card().querySelector(".bot-edit")).toBeNull();
    expect(text(line("do"))).toContain("paying up to $5.10");
  });

  it("the other lines change what they say: when, until, then and how much", async () => {
    await chat(aBot());
    const pick = (label: string, v: string) => {
      const s = card().querySelector<HTMLSelectElement>(`select[aria-label="${label}"]`)!;
      s.value = v;
      s.dispatchEvent(new Event("change"));
    };
    tapLine("watch");
    pick("When", "up_percent");
    expect(field("When: value").value).toBe("");
    field("When: value").value = "3%";
    save();
    await settle();
    tapLine("size");
    pick("How much", "shares");
    field("How much: value").value = "25";
    save();
    await settle();
    tapLine("until");
    button("+ Add")!.click();
    const rows = card().querySelectorAll<HTMLElement>(".bot-ends .bot-pair");
    expect(rows.length).toBe(3);
    rows[0].querySelector<HTMLButtonElement>("button")!.click();
    const last = rows[2].querySelector("select")!;
    last.value = "lost";
    last.dispatchEvent(new Event("change"));
    rows[2].querySelector("input")!.value = "15";
    pick("Then", "keep_stop");
    save();
    await settle();
    const rule = f.posts().at(-1)!.body.rule;
    expect(rule.watch).toEqual({ stock: "QMVR", when: { up_percent: "3" } });
    expect(rule.size).toEqual({ shares: 25 });
    expect(rule.until).toEqual([{ clock: "15:45" }, { lost: "15" }]);
    expect(rule.then).toBe("keep_stop");
    expect(f.posts().map((p) => p.body.version)).toEqual([1, 2, 3]);
  });

  it("Esc and a tap elsewhere put the line back and send nothing; the same tap does not also start the bot", async () => {
    await chat(aBot());
    tapLine("do");
    field("not_over").value = "9";
    field("not_over").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(card().querySelector(".bot-edit")).toBeNull();
    expect(text(line("do"))).toContain("paying up to $5.05");
    expect(document.activeElement).toBe(line("do").querySelector(".bot-v"));

    tapLine("do");
    field("not_over").value = "9";
    button("Start")!.click();
    await settle();
    expect(card().querySelector(".bot-edit")).toBeNull();
    expect(text(card())).toContain("Not saved: the line is as it was.");
    expect(f.posts()).toEqual([]);

    // Nothing typed: the tap does what it says.
    tapLine("do");
    tapLine("watch");
    expect(field("When: value").value).toBe("5.00");
    document.body.click();
    expect(card().querySelector(".bot-edit")).toBeNull();
    button("Start")!.click();
    await settle();
    expect(f.posts().map((p) => p.to)).toEqual(["POST /api/bots/7/move"]);
  });

  it("neither the reads every few seconds nor the chat drawn again take away what is being typed", async () => {
    const v = await chat(aBot());
    tapLine("do");
    field("not_over").value = "5.1";
    const input = field("not_over");
    f.bots[0].lines[0].side = "now $4.97";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(line("watch"))).toContain("now $4.97");
    await v.refresh();
    await settle();
    expect(document.querySelectorAll(".bot-card").length).toBe(1);
    expect(field("not_over")).toBe(input);
    expect(input.value).toBe("5.1");
    expect(document.activeElement).toBe(input);
  });

  it("a read draws a line again only where its words changed, so a tap just then is not lost", async () => {
    await chat(aBot());
    const at = (key: string) => line(key).querySelector(".bot-v")!;
    const were = ["watch", "do", "until", "size"].map(at);
    const numbers = button("Your numbers ›");
    const seen: Node[] = [];
    const watch = new MutationObserver((all) => seen.push(...all.map((m) => m.target)));
    watch.observe(card(), { childList: true, characterData: true, subtree: true });
    await vi.advanceTimersByTimeAsync(5_100);
    expect(seen).toEqual([]);
    // A new price beside the first line leaves the part that is tapped.
    f.bots[0].lines[0].side = "now $4.97";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(line("watch"))).toContain("now $4.97");
    expect(seen.length).toBeGreaterThan(0);
    expect(seen.every((n) => line("watch").contains(n) && !at("watch").contains(n))).toBe(true);
    f.bots[0].lines[1].parts = [{ t: "Buy 75 shares, paying up to $5.05" }];
    f.bots[0].need = ["risk"];
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(at("do"))).toBe("Buy 75 shares, paying up to $5.05");
    expect(["watch", "do", "until", "size"].map(at)).toEqual(were);
    expect(button("Your numbers ›")).toBe(numbers);
    expect(numbers!.classList.contains("warn")).toBe(true);
    watch.disconnect();
  });

  it("the name of a bot that runs stays the same link while its price moves", async () => {
    await chat(aBot({ state: "on", now_words: "Waiting, now $4.91" }));
    const name = card().querySelector("h3 a")!;
    f.bots[0].now_words = "Waiting, now $4.97";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(card())).toContain("Waiting, now $4.97");
    expect(card().querySelector("h3 a")).toBe(name);
  });

  it("a line changed while its fields are open shows the new words once they are put back", async () => {
    await chat(aBot());
    tapLine("do");
    f.bots[0].lines[1].parts = [{ t: "Buy 75 shares, paying up to $5.05" }];
    await vi.advanceTimersByTimeAsync(5_100);
    expect(card().querySelector(".bot-edit")).not.toBeNull();
    field("not_over").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(text(line("do").querySelector(".bot-v"))).toBe("Buy 75 shares, paying up to $5.05");
  });

  it("a choice knows how long its words are, so that the phone gives it the room for them", async () => {
    await chat(aBot());
    tapLine("until");
    const [price, time] = [...card().querySelectorAll<HTMLSelectElement>(".bot-ends select")];
    const room = (s: HTMLSelectElement) => s.style.getPropertyValue("--chars");
    expect([room(price), room(time)]).toEqual(["Goes over $".length, "At, New York time".length].map(String));
    price.value = "down_percent";
    price.dispatchEvent(new Event("change"));
    expect(room(price)).toBe(String("Down from the buy %".length));
  });

  it("a refused change shows the program's words and keeps the fields open", async () => {
    await chat(aBot());
    f.instead = (to) => (to.endsWith("/rule") ? { status: 400, data: { error: "The stop must be under the price it buys at." } } : undefined);
    tapLine("do");
    field("Stop: value").value = "6";
    save();
    await settle();
    expect(text(card())).toContain("The stop must be under the price it buys at.");
    expect(field("Stop: value").value).toBe("6");
  });

  it("a question's choices are buttons that answer in their own words", async () => {
    await chat(aBot({ state: "asking", lines: [], notes: [], questions: [{ words: "Over which price?", choices: ["Over $5.12, today's high", "Over $5.00"] }] }));
    expect(text(card())).toContain("Over which price?");
    expect(button("Start")).toBeUndefined();
    f.read = (t, id) => ({ kind: "draft", words: "", bot: Object.assign(f.bots[0], aBot({ id, version: 2, said: t })) });
    button("Over $5.12, today's high")!.click();
    button("Over $5.12, today's high")!.click();
    expect(text(card())).toContain("Reading it…");
    await settle();
    expect(f.posts()).toEqual([{ to: "POST /api/bots/words", body: { text: "Over $5.12, today's high", bot_id: 7 } }]);
    expect(button("Start")).toBeDefined();
    expect(text(card())).not.toContain("Reading it…");
  });

  it("a question in the chat can be answered in one's own words on its card", async () => {
    await chat(aBot({ state: "asking", lines: [], notes: [], questions: [{ words: "Over which price?", choices: [] }] }));
    const i = card().querySelector<HTMLInputElement>('input[aria-label="Your answer"]')!;
    i.value = "over 7.50";
    i.form!.requestSubmit();
    await settle();
    expect(f.posts()).toEqual([{ to: "POST /api/bots/words", body: { text: "over 7.50", bot_id: 7 } }]);
  });

  it("two taps on Start start it once, and the card stays and says what it does now", async () => {
    await chat(aBot());
    button("Start")!.click();
    button("Start")!.click();
    await settle();
    expect(f.posts()).toEqual([{ to: "POST /api/bots/7/move", body: { to: "on", version: 1 } }]);
    expect(text(card())).toContain("Waiting, now $4.91");
    expect(text(card()).split(NOTHING).length).toBe(2); // once, though its notes say it too
    expect([...card().querySelectorAll(".bot-acts button")].map(text)).toEqual(["Pause", "End bot"]);
    expect(card().querySelector(".violet")).toBeNull();
    button("Pause")!.focus();
    f.bots[0].now_words = "Holding 80, now $5.21";
    f.bots[0].result = "12.80";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(card())).toContain("Holding 80, now $5.21");
    expect(text(card().querySelector(".bot-result"))).toBe("+$12.80");
    expect(document.activeElement).toBe(button("Pause"));
    expect(text(card().querySelector(".bot-now"))).toBe("Holding 80, now $5.21 Result +$12.80");
    f.bots[0].now_words = "Holding 80, now $5.21, +$12.80";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(card().querySelector(".bot-now"))).toBe("Holding 80, now $5.21, +$12.80");
    // Whole dollars, and words after the result.
    f.bots[0].now_words = "Would have bought 80 at $5.03, now $4.47, -$45. Paused, and this trade is still followed";
    f.bots[0].result = "-45.00";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(card().querySelector(".bot-now"))).toBe(f.bots[0].now_words);
    f.bots[0].result = "12.80";
    // A price that only looks like the result does not hide it.
    f.bots[0].now_words = "Waiting, now $112.80";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(card().querySelector(".bot-now"))).toBe("Waiting, now $112.80 Result +$12.80");
    f.bots[0].now_words = "Waiting, stopped at $20.00";
    f.bots[0].result = "-20.00";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(card().querySelector(".bot-now"))).toBe("Waiting, stopped at $20.00 Result −$20.00");
    // A loss is said without its sign.
    f.bots[0].now_words = "Would have lost $20.00, stop $4.80";
    await vi.advanceTimersByTimeAsync(5_100);
    expect(text(card().querySelector(".bot-now"))).toBe("Would have lost $20.00, stop $4.80");
    button("Pause")!.click();
    await settle();
    expect([...card().querySelectorAll(".bot-acts button")].map(text)).toEqual(["Resume", "End bot"]);
  });

  it("no answer to Start: what the program holds is shown, not a failure that was none", async () => {
    await chat(aBot());
    f.instead = (to) => {
      if (!to.endsWith("/move")) return undefined;
      Object.assign(f.bots[0], { state: "on", version: 2, now_words: "Waiting, now $4.91" });
      return null;
    };
    button("Start")!.click();
    await settle();
    expect(text(card())).toContain("Waiting, now $4.91");
    expect(text(card().querySelector(".bot-say"))).toBe("");
  });

  it("a number missing opens the four boxes with that one marked, and Start waits for a tap of its own", async () => {
    await chat(aBot({ need: ["risk"] }));
    f.numbers = { money: "2000", risk: null, day_loss: null, at_once: null, set: false, suggested: { risk: "20", day_loss: "60" } };
    await vi.advanceTimersByTimeAsync(5_100);
    button("Start")!.click();
    await settle();
    expect(text(card())).toContain("Type your risk a trade first.");
    expect(["money", "risk", "day_loss", "at_once"].map((n) => field(n).value)).toEqual(["2000", "20", "60", ""]);
    expect(field("risk").classList.contains("need")).toBe(true);
    expect(document.activeElement).toBe(field("risk"));
    expect(text(card().querySelector(".bot-edit"))).toContain("Type your risk a trade first.");
    field("at_once").value = "3";
    save();
    await settle();
    expect(f.posts().map((p) => p.to)).toEqual(["POST /api/bots/7/move", "POST /api/bots/numbers"]);
    expect(f.posts()[1].body).toEqual({ money: "2000", risk: "20", day_loss: "60", at_once: 3 });
    expect(card().querySelector(".bot-edit")).toBeNull();
    expect(button("Start")).toBeDefined();
  });

  it("boxes Start asked for close when the numbers were set in another window", async () => {
    await chat(aBot({ need: ["risk"] }));
    button("Start")!.click();
    await settle();
    expect(field("risk")).not.toBeNull();
    f.bots[0].need = [];
    await vi.advanceTimersByTimeAsync(5_100);
    expect(card().querySelector(".bot-edit")).toBeNull();
    expect(text(card())).not.toContain("Type your risk a trade first.");
  });

  it("Resume with a number missing opens the four boxes, as Start does", async () => {
    await chat(aBot({ state: "paused", now_words: "Paused", need: ["risk"] }));
    button("Resume")!.click();
    await settle();
    expect(document.activeElement).toBe(field("risk"));
    expect(text(card().querySelector(".bot-edit"))).toContain("Type your risk a trade first.");
  });

  it("the numbers open from the card too", async () => {
    await chat(aBot());
    button("Your numbers ›")!.click();
    expect(field("money").value).toBe("2000");
    expect(card().querySelector(".need")).toBeNull();
  });

  it("a rule changed meanwhile: the program's words, and the newer rule", async () => {
    await chat(aBot());
    Object.assign(f.bots[0], { version: 4, name: "QMVR over $5.20" });
    button("Start")!.click();
    await settle();
    expect(text(card())).toContain("This rule was changed meanwhile. Look at it again.");
    expect(text(card())).toContain("QMVR over $5.20");
    button("Start")!.click();
    await settle();
    expect(text(card())).toContain("Waiting, now $4.91");
  });

  it("a line changed in another window is not written over by one typed before it", async () => {
    await chat(aBot());
    tapLine("do");
    field("not_over").value = "5.20";
    const b = f.bots[0];
    f.bots[0] = { ...b, version: 2, rule: { ...b.rule, do: { ...b.rule.do, not_over: "5.10" } }, lines: b.lines.map((l: any) => (l.key === "do" ? { ...l, parts: [{ t: "Buy, paying up to $5.10" }] } : l)) };
    await vi.advanceTimersByTimeAsync(5_100);
    expect(field("not_over").value).toBe("5.20");
    save();
    await settle();
    expect(f.posts().map((p) => p.body.version)).toEqual([1]);
    expect(card().querySelector(".bot-edit")).toBeNull();
    expect(text(line("do"))).toContain("paying up to $5.10");
    expect(text(card())).toContain("This rule was changed meanwhile. Look at it again.");
  });

  it("Cancel throws the draft away", async () => {
    const v = await chat(aBot());
    button("Cancel")!.click();
    await settle();
    expect(f.posts()[0].body).toEqual({ to: "gone", version: 1 });
    expect(text(card())).toBe("Thrown away.");
    await v.refresh();
    await settle();
    expect(card()).toBeNull();
  });

  it("End bot ends at once with no trade open, and asks what becomes of an open one", async () => {
    await chat(aBot({ state: "on", now_words: "Waiting, now $4.91" }));
    button("End bot")!.click();
    await settle();
    expect(f.posts()[0].body).toEqual({ to: "ended", version: 1 });
    expect([...card().querySelectorAll(".bot-acts button")].map(text)).toEqual(["Copy as a new rule"]);

    document.body.replaceChildren();
    vi.resetModules();
    await chat(aBot({ state: "on", now_words: "Holding 80, now $5.21" }));
    f.signals[7] = [signal("2026-12-28T15:31:00Z", { trade: aTrade() })];
    button("End bot")!.click();
    await settle();
    expect(f.posts()).toEqual([]);
    expect(text(card())).toContain("End the pretend trade now, or let it run to its stop?");
    expect(text(card())).toContain(NOTHING);
    await vi.advanceTimersByTimeAsync(5_100);
    expect(button("Let it run")).toBeDefined();
    button("Back")!.click();
    expect(button("Let it run")).toBeUndefined();
    expect(button("Pause")).toBeDefined();
    button("End bot")!.click();
    await settle();
    button("Let it run")!.click();
    await settle();
    expect(f.posts()[0].body).toEqual({ to: "ended", version: 1, trade: "run" });
    expect(button("Copy as a new rule")).toBeDefined();
  });

  it("a chat without a bot asks for them only when it is drawn", async () => {
    await chat();
    const reads = () => f.sent.filter((s) => s.to === "GET /api/bots").length;
    const n = reads();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(reads()).toBe(n);
  });

  it("answers of another shape change nothing in the chat", async () => {
    await chat(aBot());
    document.body.replaceChildren();
    vi.resetModules();
    f.instead = (to) => (to === "GET /api/bots" ? { status: 404, data: { error: "no" } } : undefined);
    vi.stubGlobal("fetch", f.fetch);
    const { claudeView } = await import("../src/claude");
    const v = claudeView();
    document.body.append(v.el);
    await v.refresh();
    await settle();
    expect(text(v.el)).toContain("Here is the rule.");
    expect(card()).toBeNull();
  });
});
