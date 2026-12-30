import "./bots.css";
import { errorOf, getWithin, post, READ_MS, type Reply } from "./api";
import { h } from "./ui";

/** Said on every card and page of a bot, and once for the list of them. */
/** The most characters of typed words the program reads. */
export const WORDS_MAX = 1000;
export const SENDS_NOTHING = "Watches only, sends no order";
/** A bot's notes without that sentence: where they show, it has a place of its own. */
export const notesOf = (b: Bot) => b.notes.filter((n) => n !== `${SENDS_NOTHING}.`);

export type BotState = "asking" | "draft" | "on" | "paused" | "ended";
export type NumberKey = "money" | "risk" | "day_loss" | "at_once";

export interface BotLine {
  key: string;
  label: string;
  parts: { t: string; filled?: boolean }[];
  side?: string;
}

/** A bot as the program words it; the screen only shows its words. */
export interface Bot {
  id: number;
  name: string;
  said: string;
  state: BotState;
  mode: string;
  message_id: number | null;
  version: number;
  day: string;
  rule: any;
  filled_in: string[];
  lines: BotLine[];
  notes: string[];
  questions: { words: string; choices: string[] }[];
  runs: string;
  now_words: string;
  result: string | null;
  need: NumberKey[];
  trades: number;
  last: { at: string; words: string } | null;
}

export interface BotNumbers {
  money: string | null;
  risk: string | null;
  day_loss: string | null;
  at_once: number | null;
  set: boolean;
  suggested?: { risk?: string | null; day_loss?: string | null };
}

export interface BotsView {
  now: string;
  last_look: string | null;
  problem: string | null;
  numbers: BotNumbers;
  today: { in_use: string; planned_risk: string; result: string; limit_hit: boolean };
  bots: Bot[];
}

export interface BotSignal {
  at: string;
  symbol: string;
  did: "bought" | "told" | "no_buy" | "missed";
  words: string;
  trade: null | { shares: number; in_price: string; in_at: string; out_price: string | null; out_at: string | null; stop: string | null; target: string | null; state: "open" | "over"; result: string | null; words: string };
}

let view: BotsView | null = null;
let err: string | null = null;
let readAt = 0;

/** The last good answer, when it came, and why the newest read failed. */
export const botsNow = () => ({ view, err, readAt });

/* One read for everything on the page that shows bots: as often as the part that needs it most, and none out of sight. */

/** While a page or a card of a bot that runs is shown. */
export const BOTS_MS = 5_000;
/** For the number on the AskJ icon alone. */
export const COUNT_MS = 30_000;

interface Follower {
  heard: () => void;
  every: () => number;
}
const followers = new Map<Element, Follower>();
let timer: ReturnType<typeof setTimeout> | undefined;
let reading: Promise<void> | null = null;
/** Counts what this page changed: a read that began before a change is not taken. */
let changes = 0;

/** Calls `heard` after every read while `el` is on the page, and at once with what is known; `every` says how often it needs a read, 0 for never by itself. */
export function followBots(el: Element, heard: () => void, every: () => number): void {
  followers.set(el, { heard, every });
  setTimeout(() => {
    if (!here() || !el.isConnected) return;
    if (view) heard();
    if (every() > 0 && (err || Date.now() - readAt >= every())) void readBots();
    else plan();
  }, 0);
}

const here = () => {
  for (const el of followers.keys()) if (!el.isConnected) followers.delete(el);
  return followers.size > 0;
};

function plan() {
  clearTimeout(timer);
  timer = undefined;
  if (!here()) return;
  const next = Math.min(...[...followers.values()].map((f) => f.every()).filter((ms) => ms > 0));
  if (Number.isFinite(next)) timer = setTimeout(() => (document.hidden ? plan() : void readBots()), next);
}
document.addEventListener("visibilitychange", () => void (!document.hidden && here() && readBots()));

const tell = () => {
  if (here()) for (const f of [...followers.values()]) f.heard();
};

/** Reads the bots now. While one read is on its way, that one is waited for. */
export function readBots(): Promise<void> {
  return (reading ??= read().finally(() => {
    reading = null;
    tell();
    plan();
  }));
}

async function read(): Promise<void> {
  for (;;) {
    const at = changes;
    const r = await getWithin<BotsView>("/api/bots", READ_MS);
    if (at !== changes) continue;
    if (r.status === 200 && Array.isArray(r.data?.bots)) {
      view = r.data;
      err = null;
      readAt = Date.now();
    } else err = errorOf(r) ?? "The answer could not be read.";
    return;
  }
}

/** Takes a bot from an answer, so that it shows at once. */
function put(bot: Bot) {
  changes++;
  if (!view) return void readBots();
  const at = view.bots.findIndex((b) => b.id === bot.id);
  view = { ...view, bots: at < 0 ? [bot, ...view.bots] : view.bots.map((b) => (b.id === bot.id ? bot : b)) };
  tell();
}

function drop(id: number) {
  changes++;
  if (view) view = { ...view, bots: view.bots.filter((b) => b.id !== id) };
  tell();
}

export interface Done {
  bot: Bot | null;
  /** Why it was not done, in the program's words. */
  err: string | null;
  /** The numbers that Start still needs. */
  need: NumberKey[];
}

const isBot = (b: any): b is Bot => !!b && typeof b === "object" && Number.isSafeInteger(b.id) && typeof b.state === "string";

async function taken(id: number, r: Reply): Promise<Done> {
  const e = errorOf(r);
  if (!e && isBot(r.data?.bot)) {
    put(r.data.bot);
    return { bot: r.data.bot, err: null, need: [] };
  }
  // Refused, or not answered: what the program holds now is what counts.
  changes++;
  await readBots();
  return { bot: view?.bots.find((b) => b.id === id) ?? null, err: e ?? "The answer could not be read.", need: Array.isArray(r.data?.need) ? r.data.need : [] };
}

export type Move = "on" | "paused" | "ended" | "copy" | "gone";

/** Starts, pauses, ends, copies or throws away. `trade` goes with "ended" while a pretend trade is open. */
export async function moveBot(bot: Bot, to: Move, trade?: "now" | "run"): Promise<Done> {
  const r = await post(`/api/bots/${bot.id}/move`, { to, version: bot.version, ...(trade ? { trade } : {}) });
  if (to === "gone" && !errorOf(r)) {
    drop(bot.id);
    return { bot: null, err: null, need: [] };
  }
  const done = await taken(bot.id, r);
  // No answer came, and it was done all the same.
  if (r.status === 0 && (to === "gone" ? !done.bot && !err : done.bot?.state === to)) return { ...done, err: null };
  return done;
}

/** A tapped line, changed: a new version of the draft. */
export const saveRule = async (bot: Bot, rule: unknown): Promise<Done> => taken(bot.id, await post(`/api/bots/${bot.id}/rule`, { version: bot.version, rule }));

export async function saveNumbers(n: Record<NumberKey, unknown>): Promise<string | null> {
  const e = errorOf(await post("/api/bots/numbers", n));
  if (!e) {
    changes++;
    await readBots();
  }
  return e;
}

export interface Answer {
  kind: "draft" | "asking" | "not_yet" | "none" | "refused";
  bot: Bot | null;
  words: string;
}

/** Typed words to a rule. With a bot's id they answer its question. */
export async function sendWords(text: string, botId: number | null): Promise<Answer> {
  const r = await post<Answer>("/api/bots/words", { text, bot_id: botId });
  const e = errorOf(r);
  if (e) return { kind: "refused", bot: null, words: e };
  if (isBot(r.data?.bot)) put(r.data.bot);
  return r.data;
}

/** One bot with its signals, newest first. */
export async function readBot(id: number): Promise<{ bot: Bot | null; signals: BotSignal[]; err: string | null; gone: boolean }> {
  const r = await getWithin(`/api/bots/${id}`, READ_MS);
  const e = errorOf(r) ?? (isBot(r.data?.bot) && Array.isArray(r.data.signals) ? null : "The answer could not be read.");
  return { bot: e ? null : r.data.bot, signals: e ? [] : r.data.signals, err: e, gone: r.status === 404 };
}

/** Opens a bot's own page, as a tap on a link to it would. */
export function openBot(id: number) {
  const a = h("a", { href: `/bots?id=${id}`, "data-nav": "1", hidden: true });
  document.body.append(a);
  a.click();
  a.remove();
}

/* The number on the AskJ icon: signals since the Bots page was last open in this browser. */

const SEEN = "bots.seen";
let unseen = 0;
const signalTimes = new Map<number, { last: string; at: number[] }>();

/** For a browser that keeps nothing. */
let mark: number | null = null;

const seenAt = (): number | null => {
  try {
    const t = Date.parse(localStorage.getItem(SEEN) ?? "");
    if (Number.isFinite(t)) return t;
  } catch {
    // the mark below
  }
  return mark;
};

/** The Bots page shows them: all up to the program's own time are seen. */
export function botsSeen() {
  const now = Date.parse(view?.now ?? "");
  if (!(now > (seenAt() ?? 0))) return;
  mark = now;
  try {
    localStorage.setItem(SEEN, view!.now);
  } catch {
    // kept for this page only
  }
  void count();
}

let counting = false;
let again = false;

async function count() {
  again = counting;
  if (counting || !view) return;
  // Nothing is old news in a new browser: it counts from its first read.
  if (seenAt() === null) return botsSeen();
  counting = true;
  let n = 0;
  for (const b of view.bots) {
    const last = b.last?.at ?? "";
    if (!(Date.parse(last) > seenAt()!)) continue;
    let known = signalTimes.get(b.id);
    if (known?.last !== last) {
      const r = await readBot(b.id);
      known = { last, at: r.signals.map((s) => Date.parse(s.at)) };
      if (!r.err) signalTimes.set(b.id, known);
    }
    n += Math.max(1, known.at.filter((t) => t > seenAt()!).length);
  }
  counting = false;
  if (again) return count();
  unseen = n;
  for (const el of document.querySelectorAll<HTMLElement>(".bot-n")) paintCount(el);
}
window.addEventListener("storage", (e) => void (e.key === SEEN && count()));

function paintCount(el: HTMLElement) {
  el.textContent = unseen ? String(Math.min(unseen, 99)) : "";
  el.title = unseen ? `${unseen} new from your bots` : "";
}

/** The number itself: nothing while there is none. */
export function signalCount(): HTMLElement {
  const el = h("span", { class: "bot-n" });
  paintCount(el);
  followBots(el, () => void count(), () => COUNT_MS);
  return el;
}
