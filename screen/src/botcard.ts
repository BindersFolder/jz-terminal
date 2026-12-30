import { BOTS_MS, botsNow, followBots, moveBot, notesOf, openBot, readBot, readBots, saveNumbers, saveRule, sendWords, SENDS_NOTHING, WORDS_MAX, type Bot, type BotLine, type Done, type Move, type NumberKey } from "./bots";
import { money } from "./fmt";
import { clear, h, type Child } from "./ui";

/** "+$12.80", in green or red. */
export function resultEl(result: string | null): HTMLElement {
  const n = result === null ? NaN : Number(result);
  return h("b", { class: `bot-result ${n > 0 ? "up" : n < 0 ? "down" : ""}` }, Number.isFinite(n) ? `${n > 0 ? "+" : ""}${money(n)}` : "");
}

/** What AskJ filled in stands out until the bot is started: with that it is taken as read. */
const words = (l: BotLine, draft: boolean): Child[] => l.parts.map((p) => h("span", { class: draft && p.filled ? "violet" : "" }, p.t));

/** The rule, a line under each label, to read only. */
export const ruleEl = (b: Bot): HTMLElement[] => b.lines.map((l) => h("div", { class: "bot-ln" }, h("span", { class: "bot-k" }, l.label), h("span", { class: "bot-v" }, ...words(l, false)), l.side ? h("span", { class: "bot-side" }, l.side) : null));

const drawn = new WeakMap<Element, string>();
/** Draws what is in `el` again only when `what` it shows has changed: a tap just then would be lost. */
function draw(el: HTMLElement, what: unknown, kids: () => Child[]) {
  const now = JSON.stringify(what);
  if (drawn.get(el) === now) return;
  drawn.set(el, now);
  clear(el, ...kids());
}

/* A line's own fields */

type Kinds = [key: string, words: string, unit?: "$" | "%"][];
const WHEN: Kinds = [["over", "Goes over", "$"], ["under", "Goes under", "$"], ["up_percent", "Up on the day", "%"], ["down_percent", "Down on the day", "%"], ["clock", "At, New York time"]];
const STOP: Kinds = [["price", "Stop at", "$"], ["dollars", "Stop under the buy", "$"], ["percent", "Stop under the buy", "%"], ["trail_percent", "Trailing stop", "%"], ["trail_dollars", "Trailing stop", "$"], ["", "No stop"]];
const UNTIL: Kinds = [["over", "Goes over", "$"], ["under", "Goes under", "$"], ["clock", "At, New York time"], ["won", "Made", "$"], ["lost", "Lost", "$"], ["up_percent", "Up from the buy", "%"], ["down_percent", "Down from the buy", "%"]];
const SIZE: Kinds = [["", "From your risk"], ["shares", "Shares"], ["dollars", "Dollars", "$"]];

const typed = (i: HTMLInputElement) => i.value.replace(/[$,%\s]/g, "");
/** Counts go as numbers and prices as text, as they were typed. */
const whole = (v: string) => (/^\d{1,9}$/.test(v) ? Number(v) : v);

interface Pair {
  els: HTMLElement[];
  /** {"over":"5.00"}, or null for the kind without a value. */
  read: () => Record<string, string> | null;
}

/** One choice of what is meant, and its value: {"over":"5.00"}. */
function pair(name: string, kinds: Kinds, now: Record<string, unknown> | null | undefined): Pair {
  const had = Object.keys(now ?? {})[0] ?? "";
  const kind = h("select", { "aria-label": name }, ...kinds.map(([k, w, unit]) => h("option", { value: k, selected: k === had }, unit ? `${w} ${unit}` : w))) as HTMLSelectElement;
  const value = h("input", { "aria-label": `${name}: value`, value: String(now?.[had] ?? ""), autocomplete: "off", required: true }) as HTMLInputElement;
  const fit = () => {
    value.type = kind.value === "clock" ? "time" : "text";
    value.inputMode = "decimal";
    value.pattern = kind.value === "shares" ? COUNT.pattern : ".*";
    value.title = kind.value === "shares" ? COUNT.title : "";
    value.hidden = value.disabled = kind.value === "";
    // The phone gives the choice the room its words need.
    kind.style.setProperty("--chars", String(kind.selectedOptions[0]?.text.length ?? 0));
  };
  kind.addEventListener("change", () => {
    fit();
    value.value = kind.value === had ? String(now?.[had] ?? "") : "";
    if (!value.hidden) value.focus();
  });
  fit();
  return { els: [kind, value], read: () => (kind.value ? { [kind.value]: kind.value === "clock" ? value.value : typed(value) } : null) };
}

const box = (words: string, input: HTMLElement) => h("label", { class: "bot-box" }, h("span", {}, words), input);
const COUNT = { pattern: "[\\d,]{1,9}", title: "A whole number" };
const plain = (name: string, value: unknown, need = false, count = false) => h("input", { name, value: String(value ?? ""), inputmode: "decimal", autocomplete: "off", required: need, ...(count ? COUNT : {}) }) as HTMLInputElement;

/** What a tapped line opens: its fields, and how they change the rule. Null for a line with nothing to change. */
function fieldsOf(key: string, rule: any): { els: HTMLElement[]; into: (rule: any) => void } | null {
  if (key === "watch") {
    const when = pair("When", WHEN, rule.watch?.when);
    return { els: when.els, into: (r) => (r.watch.when = when.read()) };
  }
  if (key === "do" && rule.do?.act === "buy") {
    const limit = plain("not_over", rule.do.not_over);
    const times = plain("times", rule.do.times, false, true);
    const stop = pair("Stop", STOP, rule.do.stop);
    // Left empty, the program fills it in again.
    const put = (r: any, k: string, v: unknown) => (v === "" ? delete r.do[k] : (r.do[k] = v));
    return {
      els: [box("Pay at most $", limit), h("span", { class: "bot-pair" }, ...stop.els), box("Times", times)],
      into: (r) => (put(r, "not_over", typed(limit)), put(r, "times", whole(typed(times))), (r.do.stop = stop.read())),
    };
  }
  if (key === "until") {
    const ends: { p: Pair; el: HTMLElement }[] = [];
    const list = h("div", { class: "bot-ends" });
    const add = (now?: Record<string, unknown>) => {
      const p = pair("Until", UNTIL, now ?? { over: "" });
      const end = { p, el: h("span", { class: "bot-pair" }, ...p.els, h("button", { type: "button", class: "quiet", "aria-label": "Take this end off", onclick: () => (end.el.remove(), void ends.splice(ends.indexOf(end), 1)) }, "×")) };
      ends.push(end);
      list.append(end.el);
    };
    for (const u of Array.isArray(rule.until) ? rule.until : []) add(u);
    const then = h("select", { "aria-label": "Then" }, ...[["sell", "Then sell"], ["keep_stop", "Then keep the stop"]].map(([k, w]) => h("option", { value: k, selected: rule.then === k }, w))) as HTMLSelectElement;
    return {
      els: [list, h("button", { type: "button", onclick: () => add() }, "+ Add"), ...(rule.do?.act === "buy" ? [then] : [])],
      into: (r) => {
        r.until = ends.map((e) => e.p.read());
        if (r.do?.act === "buy") r.then = then.value;
      },
    };
  }
  if (key === "size" && rule.do?.act === "buy") {
    const size = pair("How much", SIZE, rule.size);
    return {
      els: size.els,
      into: (r) => {
        const v = size.read();
        r.size = v?.shares === undefined ? v : { shares: whole(v.shares) };
      },
    };
  }
  return null;
}

/* The four numbers */

const NUMBERS: [NumberKey, string][] = [["money", "Money for bots $"], ["risk", "Risk a trade $"], ["day_loss", "Most to lose a day $"], ["at_once", "Trades at once"]];

function numberBoxes(need: NumberKey[], why: string | null) {
  const n = botsNow().view?.numbers;
  const from = (k: NumberKey) => n?.[k] ?? (k === "risk" || k === "day_loss" ? n?.suggested?.[k] : null);
  const guess = NUMBERS.some(([k]) => (n?.[k] ?? null) === null && from(k));
  const inputs = NUMBERS.map(([k, w]) => {
    const i = plain(k, from(k), true, k === "at_once");
    if (need.includes(k)) i.classList.add("need");
    return [k, w, i] as const;
  });
  return {
    els: [...(why ? [h("p", { class: "bot-say warn" }, why)] : []), ...inputs.map(([, w, i]) => box(w, i)), h("p", { class: "bot-say" }, guess ? "For all bots together. What is filled in comes from your saved risk, and counts once you save." : "For all bots together.")],
    read: () => Object.fromEntries(inputs.map(([k, , i]) => [k, k === "at_once" ? whole(typed(i)) : typed(i)])) as Record<NumberKey, unknown>,
  };
}

const firstBox = (els: HTMLElement[]) => els.map((b) => b.querySelector<HTMLInputElement>(".need")).find(Boolean) ?? null;

/** The four boxes where no card holds them. `back` puts them away: once saved, with Back and with Esc. */
export function askNumbers(host: HTMLElement, need: NumberKey[], why: string | null, back: () => void) {
  const n = numberBoxes(need, why);
  const said = h("p", { class: "bot-say warn", role: "status" });
  let busy = false;
  const save = async (e: Event) => {
    e.preventDefault();
    if (busy) return;
    busy = true;
    const not = await saveNumbers(n.read());
    busy = false;
    if (not) said.textContent = not;
    else back();
  };
  const form = h("form", { class: "bot-edit", onsubmit: save }, ...n.els, said, h("button", { type: "submit", class: "primary" }, "Save"), h("button", { type: "button", class: "quiet", onclick: back }, "Back"));
  form.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    back();
  });
  clear(host, form);
  const first = firstBox(n.els) ?? form.querySelector("input");
  first?.focus();
  first?.select();
}

/* Ending a bot */

const isOpen = (s: { trade: { state: string } | null }) => s.trade?.state === "open";

/** Ends a bot. While a pretend trade is open it first asks, in `host`, what becomes of it. */
export async function endBot(bot: Bot, host: HTMLElement, back: () => void, done: (d: Done) => void) {
  const r = await readBot(bot.id);
  if (r.err) return done({ bot, err: r.err, need: [] });
  const now = r.bot!;
  const end = async (trade?: "now" | "run") => done(await moveBot(now, "ended", trade));
  if (!r.signals.some(isOpen)) return end();
  const ask = (words: string, trade: "now" | "run") => h("button", { type: "button", onclick: (e: Event) => ((e.currentTarget as HTMLElement).parentElement!.querySelectorAll("button").forEach((b) => (b.disabled = true)), void end(trade)) }, words) as HTMLButtonElement;
  const first = ask("End it now", "now");
  clear(host, h("span", { class: "bot-ask" }, "End the pretend trade now, or let it run to its stop?"), first, ask("Let it run", "run"), h("button", { type: "button", class: "quiet", onclick: back }, "Back"));
  first.focus();
}

/* The card */

export interface BotCard {
  el: HTMLElement;
  set: (bot: Bot) => void;
}

export interface CardPlace {
  /** On the Bots page a question can be answered in the card itself; in the chat the box is under it. */
  answer?: boolean;
  /** The card's bot was thrown away. */
  gone?: () => void;
  /** A copy was made: a new draft. */
  copied?: (bot: Bot) => void;
}

/** A bot's rule in lines, with what can be done to it now. */
export function botCard(first: Bot, at: CardPlace = {}): BotCard {
  let bot = first;
  /** The line whose fields are open, or "numbers" for the four boxes. */
  let open: string | null = null;
  /** The four boxes are open because Start asked for them. */
  let asked = false;
  let shut: () => void = () => {};
  let busy = false;

  const name = h("h3");
  const runs = h("span", { class: "bot-runs" });
  const now = h("span", { class: "bot-now" });
  const head = h("div", { class: "bot-head" }, name, runs, now);
  const lines = h("div", { class: "bot-lines" });
  const more = h("div", { class: "bot-more" });
  const ask = h("div", { class: "bot-under" });
  const acts = h("div", { class: "bot-acts" });
  const said = h("p", { class: "bot-say", role: "status", "aria-live": "polite" });
  const el = h("section", { class: "bot-card", "aria-live": "off" }, head, lines, more, ask, acts, said);
  const say = (w: string | null, kind = "warn") => {
    said.className = `bot-say ${kind}`;
    said.textContent = w ?? "";
    if (w) said.scrollIntoView?.({ block: "nearest" });
  };

  /** One thing at a time, and never the same twice: a second tap finds the first on its way. */
  async function once(what: () => Promise<Done | void>) {
    if (busy) return;
    busy = true;
    say(null);
    clear(ask);
    el.setAttribute("aria-busy", "true");
    const d = await what();
    busy = false;
    el.removeAttribute("aria-busy");
    if (d) told(d);
    paint();
  }

  function told(d: Done) {
    if (d.bot) bot = d.bot;
    if (d.need.length) return openNumbers(d.need, d.err);
    if (d.err) say(d.err);
  }

  const move = (to: Move) =>
    once(async () => {
      const d = await moveBot(bot, to);
      if (to === "copy" && !d.err && d.bot) return void at.copied?.(d.bot);
      if (to === "gone" && !d.bot && !d.err) {
        clear(el, h("p", { class: "bot-say" }, "Thrown away."));
        return void at.gone?.();
      }
      return d;
    });

  /** Opens fields in a row, in the place of its words. Esc or a tap elsewhere puts the row back; so does Save, once taken. */
  function edit(key: string, row: HTMLElement, els: HTMLElement[], from: HTMLElement | null, changed: () => boolean, save: () => Promise<Done | string | null>) {
    shut();
    const began = bot.version;
    const form = h(
      "form",
      {
        class: "bot-edit",
        onsubmit: (e: Event) => {
          e.preventDefault();
          void once(async () => {
            const d = await save();
            const why = d && typeof d === "object" ? d.err : d;
            if (d && typeof d === "object" && d.bot) bot = d.bot;
            // Changed elsewhere meanwhile: the line shows what it is now.
            if (!why || bot.version !== began) close(true);
            if (why) say(why);
          });
        },
      },
      ...els,
      h("button", { type: "submit", class: "primary" }, "Save"),
    ) as HTMLFormElement;
    // A tap that began in the fields, as when their text is picked with the mouse, is not one elsewhere.
    let inside = false;
    const down = (e: Event) => (inside = row.contains(e.target as Node));
    const outside = (e: Event) => {
      const at = e.target as Node;
      if (inside || row.contains(at) || busy) return void (inside = false);
      if (changed()) {
        say("Not saved: the line is as it was.", "");
        // The same tap does not also start the bot without what was typed.
        if (el.contains(at)) (e.preventDefault(), e.stopPropagation());
      }
      close(false);
    };
    const close = (focus: boolean) => {
      if (open !== key) return;
      open = null;
      shut = () => {};
      document.removeEventListener("pointerdown", down, true);
      document.removeEventListener("click", outside, true);
      form.remove();
      row.classList.remove("open");
      paint();
      if (focus) lines.querySelector<HTMLElement>(`[data-open="${key}"]`)?.focus();
    };
    form.addEventListener("keydown", (e) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      close(true);
    });
    open = key;
    shut = () => close(false);
    row.classList.add("open");
    row.append(form);
    document.addEventListener("pointerdown", down, true);
    document.addEventListener("click", outside, true);
    form.scrollIntoView?.({ block: "nearest" });
    const to = from ?? form.querySelector<HTMLElement>("input:not([hidden])") ?? form.querySelector("select");
    to?.focus();
    if (to instanceof HTMLInputElement) to.select();
  }

  const rowOf = (key: string) => lines.querySelector<HTMLElement>(`[data-line="${key}"]`);

  function openLine(key: string) {
    const f = fieldsOf(key, bot.rule);
    const row = rowOf(key);
    if (!f || !row || busy) return;
    say(null);
    // A change goes against the version it was typed for, never over a newer one.
    const from = bot;
    const made = () => {
      const r = JSON.parse(JSON.stringify(from.rule));
      f.into(r);
      return r;
    };
    const was = JSON.stringify(made());
    edit(key, row, f.els, null, () => JSON.stringify(made()) !== was, () => saveRule(from, made()));
  }

  function openNumbers(need: NumberKey[], why: string | null) {
    const row = rowOf("size");
    if (!row) return say(why);
    say(null);
    asked = need.length > 0;
    const n = numberBoxes(need, why);
    const was = JSON.stringify(n.read());
    edit("numbers", row, n.els, firstBox(n.els), () => JSON.stringify(n.read()) !== was, async () => {
      const e = await saveNumbers(n.read());
      if (!e) bot = botsNow().view?.bots.find((b) => b.id === bot.id) ?? bot;
      return e;
    });
  }

  /** A line that stays on the page: only what it says is drawn again. */
  function lineRow(key: string) {
    const label = h("span", { class: "bot-k" });
    let val = h("span", { class: "bot-v" });
    const side = h("span");
    const numbers = key === "size" ? h("button", { type: "button", class: "link", "data-open": "numbers", onclick: () => (busy ? undefined : openNumbers(bot.need, null)) }, "Your numbers ›") : null;
    const el = h("div", { class: "bot-ln", "data-line": key }, label, val, h("span", { class: "bot-side" }, side, numbers));
    const set = (l: BotLine) => {
      const draft = bot.state === "draft";
      const can = draft && !!bot.rule && !!fieldsOf(key, bot.rule);
      if (can !== val.matches("button")) {
        const to = can ? h("button", { type: "button", class: "bot-v", "data-open": key, title: "Change", onclick: () => openLine(key) }) : h("span", { class: "bot-v" });
        val.replaceWith(to);
        val = to;
      }
      draw(label, l.label, () => [l.label]);
      draw(val, [l.parts, draft], () => words(l, draft));
      draw(side, l.side ?? "", () => [l.side]);
      numbers?.classList.toggle("warn", bot.need.length > 0);
      if (numbers) numbers.hidden = bot.state === "ended";
    };
    return { el, set };
  }
  const rows = new Map<string, ReturnType<typeof lineRow>>();

  const answer = (text: string) =>
    once(async () => {
      say("Reading it…", "");
      const a = await sendWords(text, bot.id);
      if (a.bot?.id === bot.id) bot = a.bot;
      say(a.kind === "draft" || a.kind === "asking" ? null : a.words);
    });

  function question(q: Bot["questions"][number]): HTMLElement {
    return h("div", { class: "bot-q" }, h("p", {}, q.words), h("div", { class: "bot-choices" }, ...q.choices.map((c) => h("button", { type: "button", onclick: () => void answer(c) }, c))));
  }

  function typedAnswer(): HTMLElement {
    const i = h("input", { "aria-label": "Your answer", placeholder: "Or type your answer", autocomplete: "off", required: true, maxlength: String(WORDS_MAX) }) as HTMLInputElement;
    return h("form", { class: "bot-new", onsubmit: (e: Event) => (e.preventDefault(), void answer(i.value.trim())) }, i, h("button", { type: "submit" }, "Answer"));
  }

  const button = (words: string, act: () => void, cls = "") =>
    h("button", { type: "button", class: cls, onclick: act }, words);

  /** The result after the words, unless they say it: "now $5.02, -$45". */
  function result(): Child[] {
    if (bot.result === null) return [];
    const said = [...bot.now_words.matchAll(/(lost |[+-]?)\$([\d,]+(?:\.\d+)?)/g)].map((m) => Number(m[1].replace("lost ", "-") + m[2].replace(/,/g, "")));
    return said.includes(Number(bot.result)) ? [] : [h("span", { class: "dim" }, " Result "), resultEl(bot.result)];
  }

  const hasFilled = () => bot.lines.some((l) => l.parts.some((p) => p.filled));

  function actions(): Child[] {
    const nothing = h("span", { class: "bot-nothing" }, `${SENDS_NOTHING}.`);
    const end = button("End bot", () => {
      void once(() => endBot(bot, ask, () => clear(ask), (d) => (clear(ask), told(d), paint())));
    });
    switch (bot.state) {
      case "draft":
        return [
          button("Start", () => void move("on"), "bot-go"),
          button("Cancel", () => void move("gone")),
          hasFilled() ? h("span", { class: "bot-filled" }, "AskJ filled this in") : null,
          nothing,
        ];
      case "asking":
        return [button("Cancel", () => void move("gone")), nothing];
      case "on":
        return [button("Pause", () => void move("paused")), end, nothing];
      case "paused":
        return [button("Resume", () => void move("on")), end, nothing];
      default:
        return [button("Copy as a new rule", () => void move("copy")), nothing];
    }
  }

  /** What is being typed in stays as it is; the rest follows the program. */
  function paint() {
    if (!el.contains(head)) return; // thrown away
    el.dataset.state = bot.state;
    if (open && open !== "numbers" && bot.state !== "draft") shut();
    // Set in another window meanwhile.
    if (open === "numbers" && asked && !bot.need.length) shut();
    if (bot.state === "ended") clear(ask);
    const started = bot.state === "on" || bot.state === "paused" || bot.state === "ended";
    draw(name, [bot.name, started], () => [started ? h("a", { href: `/bots?id=${bot.id}`, "data-nav": "1" }, bot.name) : bot.name]);
    draw(runs, bot.runs, () => [bot.runs]);
    draw(now, started && [bot.now_words, bot.result], () => (started ? [bot.now_words, ...result()] : []));
    for (const [key, r] of rows) if (!bot.lines.some((l) => l.key === key)) (r.el.remove(), rows.delete(key));
    bot.lines.forEach((l, i) => {
      const r = rows.get(l.key) ?? lineRow(l.key);
      rows.set(l.key, r);
      r.set(l);
      if (lines.children[i] !== r.el) lines.insertBefore(r.el, lines.children[i] ?? null);
    });
    if (bot.state === "asking") draw(more, bot.version, () => [...bot.questions.map(question), at.answer ? typedAnswer() : null]);
    else draw(more, notesOf(bot), () => notesOf(bot).map((n) => h("p", {}, n)));
    draw(acts, [bot.state, hasFilled()], actions);
  }

  paint();
  return {
    el,
    set: (b) => {
      // An answer on its way decides what is shown next.
      if (busy) return;
      bot = b;
      paint();
    },
  };
}

/* In the chat */

/** The cards of the bots made in a chat, each under the answer it came from. `keepEnd` runs a change and stays at the end of the chat. */
export function chatCards(msgs: HTMLElement, keepEnd: (change: () => void) => void) {
  const cards = new Map<number, BotCard>();
  let answers = new Map<number, HTMLElement>();
  const live = () => [...cards.values()].some((c) => c.el.isConnected && c.el.dataset.state !== "ended");

  function place() {
    const { view, err } = botsNow();
    if (!view) return;
    // Thrown away elsewhere: here, the card itself says so.
    if (!err) for (const [id, c] of cards) if (!c.el.hasAttribute("aria-busy") && !view.bots.some((b) => b.id === id)) (c.el.remove(), cards.delete(id));
    for (const b of view.bots) {
      const under = b.message_id === null ? undefined : answers.get(b.message_id);
      if (!under) continue;
      const was = cards.get(b.id);
      if (was) was.set(b);
      const card = was ?? botCard(b, { answer: true, gone: () => cards.delete(b.id), copied: (c) => openBot(c.id) });
      if (!was) cards.set(b.id, card);
      if (card.el.parentElement !== under) keepEnd(() => under.append(card.el));
    }
  }

  return {
    /** The chat was drawn again: its answers by their number. What is being typed in a card keeps the keyboard. */
    drawn(by: Map<number, HTMLElement>, typing: () => void) {
      answers = by;
      place();
      typing();
      if (!by.size) return;
      followBots(msgs, place, () => (live() ? BOTS_MS : 0));
      void readBots();
    },
    /** Remembers the field in use; call it before the chat is drawn again. */
    typing(): () => void {
      const a = document.activeElement;
      if (!(a instanceof HTMLElement) || !msgs.contains(a) || !a.closest(".bot-card")) return () => {};
      const at = a instanceof HTMLInputElement && a.type === "text" ? ([a.selectionStart, a.selectionEnd] as const) : null;
      return () => {
        a.focus({ preventScroll: true });
        if (at) (a as HTMLInputElement).setSelectionRange(...at);
      };
    },
  };
}
