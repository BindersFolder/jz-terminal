import { askNumbers, botCard, endBot, resultEl, ruleEl, type BotCard } from "../botcard";
import { BOTS_MS, botsNow, botsSeen, followBots, moveBot, notesOf, openBot, readBot, sendWords, SENDS_NOTHING, WORDS_MAX, type Bot, type BotSignal, type Done, type Move } from "../bots";
import { clock, money } from "../fmt";
import { clear, fold, h, note, type Child } from "../ui";
import { params } from "../windows";

const EXAMPLE = "Hey bot, watch NVDA. If it is up 3% on the day, buy with a stop 2% under, until it is 4% over the buy.";
const KINDER = "Pretend fills are kinder than real ones, and no costs are taken off.";

const link = (href: string, words: string, cls = "") => h("a", { href, "data-nav": "1", class: cls }, words);
const button = (words: string, act: () => void, cls = "") => h("button", { type: "button", class: cls, onclick: act }, words) as HTMLButtonElement;
const isDraft = (b: Bot) => b.state === "draft" || b.state === "asking";
/** Over, and so is its trade: one that ended can leave a trade that is followed to its end. */
const isOver = (b: Bot) => b.state === "ended" && !b.now_words.startsWith("Would have bought");

/** What it does now. The result of one that ended stands beside this, so here is only how it ended. */
function nowWords(b: Bot): string {
  if (b.state !== "ended") return b.now_words || (b.state === "draft" ? "Not started" : b.state === "asking" ? "Has a question for you" : "");
  if (b.result === null) return b.now_words || "Over";
  const same = (t: string) => Math.abs(Number(t.replace(/[$,]/g, "")) - Number(b.result)) < 0.01;
  return b.now_words.replace(/^Would have (?:made|lost) [+-]?\$\d[\d,]*(\.\d+)?(?=,|$)/, "Over").replace(/, ([+-]\$\d[\d,]*(?:\.\d+)?)/, (all, t) => (same(t) ? "" : all)) || "Over";
}

/** What waits for the user, then what runs, then what is over. */
const place = (b: Bot) => (isDraft(b) ? 0 : isOver(b) ? 2 : 1);
/** More than these that are over are folded. */
const FEW = 5;

/** Pause or Resume and what the "⋯" holds, for a row and for a bot's own page, where End bot has a button; `under` says why not, and asks. */
function controls(first: Bot, own: boolean, gone: () => void) {
  let bot = first;
  let busy = false;
  let shown = "";
  /** The four boxes are open because Resume asked for them. */
  let asked = false;
  const main = h("span", { class: "bot-main" });
  const menu = h("span");
  const under = h("div", { class: "bot-under", role: "status" });

  const shut = () => {
    asked = false;
    clear(under);
  };
  const told = (d: Done) => {
    if (d.bot) set(d.bot);
    asked = d.need.length > 0;
    if (asked) askNumbers(under, d.need, d.err, () => (shut(), main.querySelector("button")?.focus()));
    else clear(under, d.err ? h("span", { class: "warn" }, d.err) : null);
  };
  const run = async (what: () => Promise<Done | void>) => {
    if (busy) return;
    busy = true;
    shut();
    const d = await what();
    busy = false;
    if (d) told(d);
  };
  const move = (to: Move) =>
    run(async () => {
      const d = await moveBot(bot, to);
      if (!d.err && to === "gone") return gone();
      if (!d.err && to === "copy" && d.bot) return openBot(d.bot.id);
      return d;
    });
  const end = () => run(() => endBot(bot, under, () => clear(under), told));

  function set(b: Bot) {
    bot = b;
    // Set in another window meanwhile.
    if (asked && !b.need.length) shut();
    if (shown === b.state) return;
    // The question is about a bot that still ran.
    if (shown && !busy) shut();
    shown = b.state;
    const on = b.state === "on";
    const runs = on || b.state === "paused";
    const f = fold(
      [
        runs && !own ? button("End bot", () => (f.close(), void end())) : null,
        b.state === "asking" ? null : button("Copy as a new rule", () => (f.close(), void move("copy"))),
        isDraft(b) ? button("Throw away", () => (f.close(), void move("gone"))) : null,
      ],
      b.name,
    );
    clear(main, runs ? button(on ? "Pause" : "Resume", () => void move(on ? "paused" : "on")) : null, runs && own ? button("End bot", () => void end()) : null);
    clear(menu, f.el);
  }
  set(first);
  return { main, menu, under, set };
}

function botRow(first: Bot) {
  const name = link(`/bots?id=${first.id}`, first.name, "bot-name");
  /** Only where it is not as the page's line says. */
  const mode = h("small");
  const now = h("span", { class: "bot-row-now" });
  const today = h("span", { class: "bot-row-today" });
  const c = controls(first, false, () => {});
  const el = h("div", { class: "bot-row", "data-bot": String(first.id) }, h("span", { class: "bot-row-name" }, name, mode), now, today, c.main, c.menu, c.under);
  const set = (b: Bot) => {
    el.dataset.state = isOver(b) ? "over" : b.state;
    name.textContent = b.name;
    mode.textContent = b.mode === "watch" ? "" : b.mode.toUpperCase();
    // It stays in the list for weeks: the day, where that is not today.
    now.textContent = isOver(b) && /^Ran (?!today)/.test(b.runs) ? `${nowWords(b)}, r${b.runs.slice(1)}` : nowWords(b);
    clear(today, resultEl(b.result));
    c.set(b);
  };
  set(first);
  return { el, set };
}

/** One line to type a rule in, and the way to a bot's own page once it is read. */
function newBot(): HTMLElement {
  let busy = false;
  const input = h("input", { "aria-label": "What the bot should do", placeholder: "What should the bot watch, and do?", autocomplete: "off", required: true, maxlength: String(WORDS_MAX) }) as HTMLInputElement;
  const said = h("p", { class: "bot-say", role: "status" }, "For example: ", h("button", { type: "button", class: "link", onclick: () => ((input.value = EXAMPLE), input.focus()) }, EXAMPLE));
  const send = async (e: Event) => {
    e.preventDefault();
    const text = input.value.trim();
    if (busy || !text) return;
    busy = true;
    said.className = "bot-say";
    clear(said, "Reading it…");
    const a = await sendWords(text, null);
    busy = false;
    if (a.bot) return openBot(a.bot.id);
    said.className = "bot-say warn";
    clear(said, a.words || "That was not read as a rule.");
  };
  return h("div", { class: "bots-new" }, h("form", { class: "bot-new", onsubmit: send }, input, h("button", { type: "submit", class: "primary" }, "Read it")), said);
}


/** Why what is shown may be old, or what the bots cannot do now. */
function trouble(): string {
  const { view, err, readAt } = botsNow();
  if (err) return view ? `Not read since ${clock(new Date(readAt).toISOString())}: ${err}` : `Not read: ${err}`;
  return view?.problem ?? "";
}

function listPage(root: HTMLElement) {
  const says = h("span", { class: "bots-says warn", role: "status" });
  const form = h("div", { hidden: true });
  const plus = button("+ New bot", () => {
    form.hidden = !form.hidden;
    plus.setAttribute("aria-expanded", String(!form.hidden));
    if (!form.firstChild) form.append(newBot());
    form.querySelector("input")!.focus();
  });
  plus.setAttribute("aria-expanded", "false");
  /** Those that Pause all could not pause, until they are. */
  let failed: number[] = [];
  const all = button("Pause all", async () => {
    all.disabled = true;
    failed = [];
    for (const b of botsNow().view?.bots ?? []) if (b.state === "on" && (await moveBot(b, "paused")).err) failed.push(b.id);
    heard();
  });
  const totals = h("div", { class: "bots-totals" });
  const top = h("div", { class: "bots-top", hidden: true }, totals, h("span", { class: "bots-nothing" }, SENDS_NOTHING));
  const list = h("div", { class: "bots-list" });
  const cols = h("div", { class: "bots-cols", "aria-hidden": "true" }, h("span", {}, "Bot"), h("span", {}, "Now"), h("span", {}, "Result"));
  let open = false;
  const over = button("", () => ((open = !open), heard()), "bots-over");
  const rows = new Map<number, ReturnType<typeof botRow>>();
  let empty: HTMLElement | null = null;

  function heard() {
    const { view } = botsNow();
    const not = (view?.bots ?? []).filter((b) => b.state === "on" && failed.includes(b.id)).map((b) => b.name);
    says.textContent = [not.length ? `Not paused: ${not.join(", ")}` : "", trouble()].filter(Boolean).join(". ");
    all.disabled = !view?.bots.some((b) => b.state === "on");
    if (!view) return;
    botsSeen();
    const { today: t, numbers: n } = view;
    const day = resultEl(t.result);
    clear(
      totals,
      h("span", {}, "Money in use ", h("b", {}, money(Number(t.in_use))), n.money ? ` of ${money(Number(n.money))}` : ""),
      h("span", {}, "Planned risk ", h("b", {}, money(Number(t.planned_risk)))),
      h("span", {}, "Today ", day),
      t.limit_hit ? h("span", { class: "warn" }, `The most to lose a day${n.day_loss ? `, ${money(Number(n.day_loss))},` : ""} is reached: no new pretend trades today`) : null,
    );
    top.hidden = !view.bots.length;
    plus.hidden = !view.bots.length;
    for (const [id, r] of rows) if (!view.bots.some((b) => b.id === id)) (r.el.remove(), rows.delete(id));
    if (!view.bots.length) {
      form.hidden = true;
      empty ??= h("div", { class: "bots-empty" }, h("p", {}, "Type what a bot should watch, and what it should do then."), newBot(), h("p", { class: "dim" }, `${SENDS_NOTHING}.`));
      if (!empty.isConnected) list.replaceChildren(empty);
      return;
    }
    empty?.remove();
    empty = null;
    const bots = [...view.bots].sort((a, b) => place(a) - place(b) || b.id - a.id);
    const ended = bots.filter(isOver).length;
    // Those in sight stay so when one more ends.
    if (ended <= FEW) open = true;
    over.hidden = ended <= FEW;
    over.textContent = `${ended} ended`;
    over.setAttribute("aria-expanded", String(open));
    const els = bots.map((b) => {
      const r = rows.get(b.id) ?? botRow(b);
      rows.set(b.id, r);
      r.set(b);
      r.el.hidden = isOver(b) && !open;
      return r.el;
    });
    els.splice(els.length - ended, 0, over);
    // From the end up, so that only a row with a new place is moved: the others keep an open menu, a question and the keyboard.
    let next: Element | null = null;
    for (const el of [cols, ...els].reverse()) {
      if (el.parentElement !== list || el.nextElementSibling !== next) list.insertBefore(el, next);
      next = el;
    }
  }

  clear(root, h("div", { class: "bots-page" }, h("header", { class: "bots-head" }, h("h1", {}, "Bots"), plus, says, all), form, top, list));
  followBots(list, heard, () => BOTS_MS);
}

const signalRow = (s: BotSignal): HTMLElement =>
  h(
    "div",
    { class: "bot-sig", "data-did": s.did },
    h("span", { class: "dim" }, clock(s.at)),
    h("b", {}, s.symbol),
    h("span", {}, s.words, s.trade?.words ? h("small", {}, s.trade.words) : null),
    s.trade?.result ? resultEl(s.trade.result) : h("span", { class: "dim" }, s.trade?.state === "open" ? "Open" : ""),
  );

function turnedOut(b: Bot, signals: BotSignal[]): Child[] {
  const trades = signals.flatMap((s) => s.trade ?? []);
  const over = trades.filter((t) => t.state === "over").map((t) => Number(t.result));
  const some = (words: string, n: number) => h("span", {}, `${words} `, h("b", {}, String(n)));
  return [some("Trades", trades.length), some("Won", over.filter((n) => n > 0).length), some("Lost", over.filter((n) => n < 0).length), h("span", {}, "Result ", b.result === null ? h("b", {}, "none yet") : resultEl(b.result)), h("span", { class: "dim" }, KINDER)];
}

function onePage(root: HTMLElement, id: number) {
  const name = h("h1", {});
  const now = h("span", { class: "bots-now" });
  const result = h("span");
  const tools = h("span", { class: "bots-tools" });
  const says = h("div", { class: "bots-trouble" });
  const body = h("div");
  const back = link("/bots", "‹ Bots", "bots-back");
  const done = () => back.click();
  let bot: Bot | null = null;
  let card: BotCard | null = null;
  let c: ReturnType<typeof controls> | null = null;
  let signals: BotSignal[] | null = null;
  let seen = "";
  let reading = false;
  let drawn = "";
  const typed = h("p", { class: "bot-typed" });
  const rule = h("section", { class: "bot-rule" });
  const list = h("section", { class: "bot-sigs" });
  const out = h("section", { class: "bot-out" });

  function draw() {
    if (!bot) return;
    name.textContent = isDraft(bot) ? "New bot" : bot.name;
    if (isDraft(bot)) {
      now.textContent = "";
      // A question's card has the words as its name.
      typed.hidden = bot.state === "asking";
      clear(typed, "You typed: ", h("span", {}, bot.said));
      if (card) return card.set(bot);
      card = botCard(bot, { answer: true, gone: done, copied: (b) => openBot(b.id) });
      clear(tools);
      return clear(body, typed, card.el);
    }
    card = null;
    const what = JSON.stringify([bot, signals]);
    if (what === drawn) return;
    drawn = what;
    now.textContent = nowWords(bot);
    clear(result, resultEl(bot.result));
    if (!c) {
      c = controls(bot, true, done);
      clear(tools, h("span", { class: "bot-chip" }, SENDS_NOTHING), result, c.main, c.menu);
      clear(body, c.under, h("div", { class: "bot-one" }, rule, h("div", { class: "bot-right" }, list, out)));
    }
    c.set(bot);
    clear(rule, h("h2", {}, "The rule"), ...ruleEl(bot), ...[bot.runs, ...notesOf(bot)].filter(Boolean).map((n) => h("p", { class: "dim" }, n)), h("p", { class: "bot-typed" }, "You typed: ", h("span", {}, bot.said)));
    clear(list, h("h2", {}, "Signals"), ...(signals?.length ? signals.map(signalRow) : [h("p", { class: "dim" }, signals ? "None yet." : "Reading…")]));
    clear(out, h("h2", {}, "How it turned out"), h("div", { class: "bots-totals" }, ...turnedOut(bot, signals ?? [])));
  }

  async function heard() {
    botsSeen();
    const listed = botsNow().view?.bots.find((b) => b.id === id);
    if (listed) bot = listed;
    clear(says, trouble() ? note(trouble(), "warn") : null);
    draw();
    // Its signals are read when something about it changed, a draft has none.
    const at = listed ? JSON.stringify([listed.version, listed.state, listed.now_words, listed.result, listed.trades, listed.last]) : "once";
    if (reading || at === seen || (listed && isDraft(listed))) return;
    reading = true;
    const r = await readBot(id);
    reading = false;
    if (r.gone) return clear(body, note("This bot was thrown away."));
    if (r.err) return clear(says, note(`Its signals were not read: ${r.err}`, "warn"));
    seen = at;
    signals = r.signals;
    bot ??= r.bot;
    draw();
  }

  clear(root, h("div", { class: "bots-page" }, h("header", { class: "bots-head" }, back, name, now, tools), says, body));
  followBots(body, () => void heard(), () => BOTS_MS);
}

/** Every bot in a row, or with ?id= one bot: its rule, its signals and how it turned out. */
export function botsPage(root: HTMLElement) {
  const id = Number(params().get("id"));
  if (Number.isSafeInteger(id) && id > 0) onePage(root, id);
  else listPage(root);
}
