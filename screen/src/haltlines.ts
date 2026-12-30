import "./haltlines.css";
import type { PriceMark } from "./chart";
import { clock, money } from "./fmt";
import { h } from "./ui";
import { detectInstrumentKind } from "./tradinghours";

/** The two prices a US stock is paused at, as /api/haltlines gives them. */
export interface Line {
  up: string;
  /** null for a stock so cheap that it has no lower line. */
  down: string | null;
  src: "official" | "worked out";
  at: string;
  halted: boolean;
}

export const HALTLINES_POLL_MS = 5_000;
export const HALTLINES_MAX = 60;
const TICK_MS = 1_000;
const ANSWER_MS = 8_000;
/** Lines older than this are dimmed and say so. */
const OLD_MS = 15_000;
/** The price is this near a line, in percent: amber. */
const CLOSE_PCT = 2;

type Stamp = { run: number; wall: number };
interface Kept extends Stamp {
  open: boolean;
  words: string;
  line: Line | null;
  none: string;
}

const kept = new Map<string, Kept>();

const stamp = (): Stamp => ({ run: performance.now(), wall: Date.now() });
/** On a clock that setting the time does not move, and on one that a sleep does not stop: the older of the two. */
const ageOf = (s: Stamp) => {
  const run = performance.now() - s.run;
  return run < 0 ? Infinity : Math.max(run, Math.abs(Date.now() - s.wall));
};
const ageWords = (ms: number) => (ms < 60_000 ? `${Math.floor(ms / 5_000) * 5} sec old` : ms < Infinity ? `${Math.floor(ms / 60_000)} min old` : "old");

const text = (x: unknown) => (typeof x === "string" ? x.trim() : "");
const isPrice = (x: unknown): x is string => typeof x === "string" && /^\d+(\.\d+)?$/.test(x) && Number(x) > 0;
/** As sent, with two decimals at least. */
const px = (s: string) => {
  const [whole, part = ""] = s.split(".");
  return `${whole}.${part.padEnd(2, "0")}`;
};

/** A stock's name as it is asked for; "" for anything that has no such lines. */
function stockName(symbol: string): string {
  const s = symbol.trim().toUpperCase();
  return /^[A-Z][A-Z0-9 ./-]{0,11}$/.test(s) && detectInstrumentKind(s) === "stock" ? s : "";
}

function lineOf(x: any): Line | null {
  if (!isPrice(x?.up) || (x.down !== null && !(isPrice(x.down) && Number(x.down) < Number(x.up)))) return null;
  // Anything not said to be official is told as worked out.
  return { up: px(x.up), down: x.down && px(x.down), src: x.src === "official" ? "official" : "worked out", at: text(x.at), halted: x.halted === true };
}

// ---- one request for every symbol on the page

interface User {
  el: HTMLElement;
  symbol: () => string;
  paint: () => void;
  /** Dropped by itself once its element has been off the page a few seconds. */
  leaves: boolean;
  away: number;
}

const users = new Set<User>();
let timer: ReturnType<typeof setInterval> | null = null;
let askedAt = -Infinity;
let asking = false;
let asked = new Set<string>();
let before = new Set<string>();

/** Read by itself, not through api.ts: a chart's recorder sets its clock by every reply that comes that way. */
async function read(list: string[]): Promise<any> {
  let t: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, no) => (t = setTimeout(() => no(new Error("no answer")), ANSWER_MS)));
  const got = async () => {
    const res = await fetch(`/api/haltlines?symbols=${list.map(encodeURIComponent).join(",")}`, { credentials: "same-origin" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return res.json();
  };
  try {
    return await Promise.race([got(), late]);
  } finally {
    clearTimeout(t);
  }
}

async function ask(list: string[]) {
  asking = true;
  askedAt = performance.now();
  asked = new Set(list);
  const some = async (part: string[]) => {
    const d = await read(part);
    if (typeof d?.open !== "boolean") return;
    const now = stamp();
    for (const s of part) {
      const line = d.open ? lineOf(d.lines?.[s]) : null;
      kept.set(s, { ...now, open: d.open, words: text(d.words), line, none: line ? "" : text(d.none?.[s]) });
    }
  };
  const parts: string[][] = [];
  for (let i = 0; i < list.length; i += HALTLINES_MAX) parts.push(list.slice(i, i + HALTLINES_MAX));
  // Not read: what was read last stays, and its age says so.
  await Promise.allSettled(parts.map(some));
  asking = false;
  for (const u of users) u.paint();
}

/** What is looked at: nothing inside a closed drop-down or a shut sheet. */
function wanted(): Set<string> {
  const list = new Set<string>();
  for (const u of users) {
    const s = u.el.isConnected && !u.el.parentElement?.closest("[hidden]") ? stockName(u.symbol()) : "";
    if (s) list.add(s);
  }
  return list;
}

function tick() {
  for (const u of [...users]) {
    u.away = u.el.isConnected ? 0 : u.away + 1;
    if (u.leaves && u.away > 5) drop(u);
  }
  if (typeof document === "undefined" || document.hidden) return;
  const list = wanted();
  // A symbol is asked for once it has stood for two looks: not each letter as it is typed.
  const steady = [...list].filter((s) => before.has(s));
  before = list;
  for (const [s, k] of kept) if (!list.has(s) && ageOf(k) > OLD_MS) kept.delete(s);
  const due = performance.now() - askedAt >= HALTLINES_POLL_MS || performance.now() < askedAt;
  if (!asking && steady.length && (due || steady.some((s) => !asked.has(s)))) void ask(steady.sort());
  for (const u of users) u.paint();
}

/** Painted from the next look on, or by its host: a tile asks for its line before its own prices are there. */
function use(u: User) {
  users.add(u);
  timer ??= setInterval(tick, TICK_MS);
}

function drop(u: User) {
  users.delete(u);
  if (users.size || timer === null) return;
  clearInterval(timer);
  timer = null;
}

// ---- the words

/** The price the distances are from, and whose it is. */
export interface From {
  at: number;
  what: string;
}

export interface Says {
  /** Before the lower line, between the two, and each line: all "" but the first when there are no lines to give. */
  lead: string;
  down: string;
  and: string;
  up: string;
  near: "down" | "up" | null;
  /** The price is within 2% of the nearer one. */
  close: boolean;
  dim: boolean;
  tip: string;
}

const NOTHING: Says = { lead: "", down: "", and: "", up: "", near: null, close: false, dim: false, tip: "" };
const pctTo = (line: string, price: number) => ((Number(line) - price) / price) * 100;
const pctWords = (p: number, short: boolean) => `${p < 0 ? "−" : "+"}${Math.abs(p).toFixed(short && Math.abs(p) >= 9.95 ? 0 : 1)}%`;

function whence(l: Line): string {
  const at = Number.isFinite(Date.parse(l.at)) ? ` As of ${clock(l.at, true)}.` : "";
  return l.src === "official"
    ? `The official halt lines: a stock that stays at one for 15 seconds is paused for 5 minutes or more.${at}`
    : `Worked out from recent trades by the published rule. Usually within 2 or 3% of the real line, at times 5%.${at}`;
}

/**
 * A stock's halt lines in words. from: the price the distances are measured from, null when none is fresh.
 * shape: long for a line of its own, few where a panel can be 240px wide, pair for one line over the other.
 * cost: with few, what a buy loses by the lower line stands in for the distances.
 */
export function haltLinesSay(symbol: string, from: From | null = null, shape: "long" | "few" | "pair" = "long", cost = ""): Says {
  const k = kept.get(stockName(symbol));
  if (!k) return NOTHING;
  const age = ageOf(k);
  const old = age > OLD_MS;
  if (!k.line) {
    const words = !k.open ? k.words : !k.none ? "" : /halt line/i.test(k.none) ? k.none : `No halt lines: ${k.none}`;
    return !words || shape === "pair" ? NOTHING : { ...NOTHING, lead: old ? `${words} (${ageWords(age)})` : words, dim: old, tip: words };
  }
  const l = k.line;
  const dim = old || l.halted;
  const about = l.src === "worked out";
  // Halted or old, the lines alone: how far off they are says nothing then.
  const at = !dim && from && from.at > 0 ? from.at : 0;
  const up = at ? pctTo(l.up, at) : null;
  const down = at && l.down ? pctTo(l.down, at) : null;
  const near = up === null ? null : down !== null && Math.abs(down) <= Math.abs(up) ? "down" : "up";
  const close = near !== null && Math.abs(near === "down" ? down! : up!) <= CLOSE_PCT;
  const far = (p: number | null, short = false) => (p === null ? "" : ` (${pctWords(p, short)})`);
  const long = {
    lead: `Halts${old ? `, ${ageWords(age)}:` : " at"} ${about ? "about " : ""}`,
    down: l.down ? `${l.down}${far(down)}` : "",
    and: l.down ? " and " : "",
    up: `${l.up}${far(up)}`,
  };
  const cheap = l.down ? "" : " It is too cheap to have a lower one.";
  const basis = at ? ` Distances are from ${from!.what}, ${at < 1 ? at.toFixed(4) : at.toFixed(2)}.` : "";
  const rest = { near, close, dim, tip: `${long.lead}${long.down}${long.and}${long.up}. ${whence(l)}${cheap}${basis}` } as const;
  if (shape === "long") return { ...long, ...rest };
  const sign = about ? "≈" : "";
  if (shape === "pair") return { lead: "", down: l.down ? `Halt ${sign}${l.down}` : "", and: "", up: `Halt ${sign}${l.up}`, ...rest };
  const lose = dim ? "" : cost;
  return {
    lead: `Halts ${old ? `${ageWords(age)}: ` : ""}${sign}`,
    down: l.down ? `${l.down}${lose ? ` (${lose})` : far(down, true)}` : "",
    and: l.down ? " · " : "",
    up: `${l.up}${lose ? "" : far(up, true)}`,
    ...rest,
  };
}

/** A buy as its ticket has it now. */
export interface Buy {
  entry: number | null;
  shares: number | null;
}

/** What a buy loses if the price goes to the lower line, or null when that cannot be said. */
export function toLowerLine(symbol: string, buy: Buy | null): { cost: string; words: string; size: string; tip: string; dim: boolean } | null {
  const k = kept.get(stockName(symbol));
  if (!k?.line?.down || !buy) return null;
  const { entry, shares } = buy;
  const down = Number(k.line.down);
  if (entry === null || shares === null || !Number.isFinite(entry) || !Number.isFinite(shares) || !(shares > 0) || !(entry > down)) return null;
  const about = k.line.src === "worked out";
  // In ten-thousandths of a dollar, so 5.30 less 4.35 is 0.95.
  const loss = ((Math.round(entry * 10_000) - Math.round(down * 10_000)) * shares) / 10_000;
  const cost = money(-(about && loss >= 10 ? Math.round(loss) : loss)).replace(/\.00$/, "");
  const size = `${shares.toLocaleString("en-US", { maximumFractionDigits: 2 })} ${shares === 1 ? "share" : "shares"}`;
  const at = entry < 1 ? entry.toFixed(4) : entry.toFixed(2);
  return {
    cost,
    words: `To the lower line: ${about ? "about " : ""}${cost} `,
    size: `at ${size}`,
    tip: `What ${size} bought at ${at} would be down at ${k.line.down}. After a halt a stock can open well below its line.`,
    dim: ageOf(k) > OLD_MS || k.line.halted,
  };
}

// ---- the short line, and what a buy loses by the lower one

const setText = (t: Text, words: string) => {
  if (t.data !== words) t.data = words;
};
const setTip = (el: HTMLElement, tip: string) => {
  if (el.title === tip) return;
  el.title = tip;
  // A tap shows it too.
  if (tip) el.dataset.src = tip;
  else delete el.dataset.src;
};

export interface HaltNoteOpts {
  symbol: () => string;
  from?: () => From | null;
  /** The buy typed; left out where nothing is bought. */
  buy?: () => Buy | null;
  shape?: "long" | "few" | "pair";
  /** For a place with no end of its own. */
  leaves?: boolean;
}

/**
 * One symbol's halt lines, and under them what the buy typed would lose by the lower one. They only inform.
 * Every node is kept and only its words change: a ticket's Preview ends when something of its page is taken off.
 */
export function haltNote(o: HaltNoteOpts) {
  const pair = o.shape === "pair";
  const [lead, down, and, up, costs, size] = Array.from({ length: 6 }, () => document.createTextNode(""));
  const downEl = h("span", { class: "hlines-one" }, down);
  const upEl = h("span", { class: "hlines-one" }, up);
  const line = pair
    ? h("span", { class: "hlines-at is-pair", hidden: true }, h("span", { class: "hlines-both" }, downEl, upEl))
    : h("span", { class: "hlines-at", hidden: true }, lead, downEl, and, upEl);
  const cost = h("span", { class: "hlines-cost", hidden: true }, costs, h("span", { class: "hlines-one" }, size));
  const paint = () => {
    const symbol = o.symbol();
    const lose = toLowerLine(symbol, o.buy?.() ?? null);
    const s = haltLinesSay(symbol, o.from?.() ?? null, o.shape, lose?.cost);
    setText(lead, s.lead);
    setText(down, s.down);
    setText(and, s.and);
    setText(up, s.up);
    line.hidden = !(s.lead || s.up);
    line.classList.toggle("is-dim", s.dim);
    for (const [el, name] of [[downEl, "down"], [upEl, "up"]] as const) {
      el.classList.toggle("is-near", s.near === name);
      el.classList.toggle("is-close", s.near === name && s.close);
    }
    // Shortened for a narrow place, all of it is in the tip.
    const few = o.shape === "few";
    setTip(line, few && lose ? `${lose.words}${lose.size}. ${lose.tip} ${s.tip}` : s.tip);
    setText(costs, few ? "" : (lose?.words ?? ""));
    setText(size, few ? "" : (lose?.size ?? ""));
    cost.hidden = !costs.data;
    cost.classList.toggle("is-dim", !!lose?.dim);
    setTip(cost, few ? "" : (lose?.tip ?? ""));
  };
  const u: User = { el: line, symbol: o.symbol, paint, leaves: !!o.leaves, away: 0 };
  use(u);
  return { line, cost, row: () => h("div", { class: "hlines" }, line, cost), update: paint, dispose: () => drop(u) };
}

/** The short line for one stock of a list, in its drop-down: asked for only while that is open. */
export function haltLinesFor(symbol: string, price: () => number | null): HTMLElement {
  const from = () => {
    const at = price();
    return at ? { at, what: "the price shown" } : null;
  };
  const n = haltNote({ symbol: () => symbol, from, leaves: true });
  n.update();
  return h("div", { class: "hlines" }, n.line);
}

// ---- what a broker's ticket is about to buy

interface Typed extends Buy {
  last: number | null;
  view: object | null;
}
const typed = new WeakMap<HTMLFormElement, Typed>();
const viewAt = new WeakMap<object, Stamp>();
/** A price from a view older than this is not the price now. */
const VIEW_MS = 25_000;

let painting = false;
function repaint() {
  painting = false;
  for (const u of users) u.paint();
}

/** Told by a ticket each time it works out its estimate: the price it uses for a buy, the shares typed, and its broker's last price with the read that gave it. */
export function ticketBuy(form: HTMLFormElement, entry: number | null, shares: number | null, view: object | null = null, last: number | null = null) {
  if (view && !viewAt.has(view)) viewAt.set(view, stamp());
  typed.set(form, { entry, shares, last, view });
  // After the ticket's own work, never inside it.
  if (!painting) queueMicrotask(repaint);
  painting = true;
}

/** haltNote's answers for a ticket's form. A SELL is not told what a buy would lose. */
export function ofTicket(formOf: () => HTMLFormElement | null) {
  const input = () => formOf()?.elements.namedItem("symbol") as HTMLInputElement | null;
  const isBuy = () => (formOf()?.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value.toUpperCase() === "BUY";
  const now = () => typed.get(formOf()!) ?? null;
  return {
    // An option's ticket keeps the stock's box, put away.
    symbol: () => (input()?.closest("[hidden]") ? "" : (input()?.value ?? "")),
    buy: () => (isBuy() ? now() : null),
    from: (): From | null => {
      const t = now();
      if (!t) return null;
      const at = t.view ? viewAt.get(t.view) : undefined;
      // Never from the limit typed: a low bid is not a stock about to be halted.
      return t.last !== null && t.last > 0 && at && ageOf(at) < VIEW_MS ? { at: t.last, what: "the last price" } : null;
    },
  };
}

// ---- the lines on a chart

const SHOW_KEY = "chart.haltlines";
export const HALTLINES_HELP =
  "Two dashed lines where trading in a US stock is paused: at either one for 15 seconds, it stops for 5 minutes or more. They move with the price, from 9:30 am to 4:00 pm. Kept in this browser.";
const heard = new Set<() => void>();
let held: boolean | null = null;

export function haltLinesOn(): boolean {
  try {
    const raw = localStorage.getItem(SHOW_KEY);
    return raw === null ? (held ?? true) : raw !== "false";
  } catch {
    return held ?? true;
  }
}

export function saveHaltLinesOn(on: boolean) {
  held = on;
  try {
    localStorage.setItem(SHOW_KEY, String(on));
  } catch {
    // Kept for this page only.
  }
  for (const fn of heard) fn();
}

function marksOf(symbol: string): PriceMark[] {
  const name = stockName(symbol);
  const k = kept.get(name);
  if (!k?.line) return [];
  const l = k.line;
  const age = ageOf(k);
  const old = age > OLD_MS;
  const one = (side: "up" | "down"): PriceMark => {
    const says = `HALT ${l.src === "worked out" ? "about " : ""}${l[side]}`;
    return {
      // By symbol, so a line brought into view on one stock does not stretch the next one's scale.
      key: `halt-${side}-${name}`,
      price: Number(l[side]),
      words: old ? `${says} · ${ageWords(age)}` : says,
      kind: "halt",
      src: whence(l),
      edge: { name: says, state: old ? ageWords(age) : undefined },
      ...(old || l.halted ? { tone: "dim" as const } : {}),
    };
  };
  return l.down ? [one("up"), one("down")] : [one("up")];
}

/** Keeps a chart's two halt lines current: set is told only when they change. */
export function chartHaltLines(el: HTMLElement, symbolOf: () => string, set: (marks: PriceMark[]) => void) {
  const shown = () => (haltLinesOn() ? symbolOf() : "");
  let was = "[]";
  const paint = () => {
    const marks = marksOf(shown());
    const key = JSON.stringify(marks);
    if (key === was) return;
    was = key;
    set(marks);
  };
  const u: User = { el, symbol: shown, paint, leaves: false, away: 0 };
  heard.add(paint);
  use(u);
  return {
    update: paint,
    dispose() {
      heard.delete(paint);
      drop(u);
    },
  };
}
