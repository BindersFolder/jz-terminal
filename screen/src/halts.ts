import { clock } from "./fmt";
import { h, num } from "./ui";
import { detectInstrumentKind } from "./tradinghours";

/** One symbol's halt, as /api/halts gives it. */
export interface HaltRow {
  symbol: string;
  halted_at: string;
  resume_at: string | null;
  code: string;
  reason: string;
}

export interface HaltSays {
  /** All of it, for a chart and the scanner's card. */
  text: string;
  /** The same in few words, what matters most first, for a ticket's narrow line. */
  short: string;
  /** The fewest words, for one line of the order column. */
  line: string;
  /** What follows "Halted" on the scanner's card. A Yes or a No only with the time of the list behind it. */
  fact: string;
  /** on: halted when last read; back: trading resumed; old: the list is not read, or not all of it; clear: not on a list
   * that is new and whole; unknown: a symbol the list cannot be searched for; none: not a stock. */
  kind: "on" | "back" | "old" | "clear" | "unknown" | "none";
  /** The list says so now, with nothing since to doubt it. */
  sure: boolean;
}

export const HALT_POLL_MS = 5_000;
export const HALT_SRC = "From Nasdaq's trade-halt list, read once a minute: a halt, or its end, can show a minute or two late.";
const TICK_MS = 1_000;
const ANSWER_MS = 8_000;
/** The program has not answered for this long: what is shown is old. */
const SILENT_MS = 30_000;
/** Nasdaq made the list longer ago than this: it is old. The program's own line (halts.rs). */
const STALE_MS = 3 * 60_000;
const RESUMED_MS = 10 * 60_000;
/** A volatility pause is five minutes, and the list gives its end only afterwards. */
const PAUSES = ["LUDP", "LUDS", "M"];
const PAUSE_MS = 5 * 60_000;

let rows = new Map<string, HaltRow>();
/** When Nasdaq made the list. All that is said from it is said as of then. */
let asOf: string | null = null;
let serverStale = false;
let cut = false;
let problem = "";
/** When the program last answered: on a clock that setting the time does not move, and on one that a sleep does not stop. */
let answered: { run: number; wall: number } | null = null;
let failing = false;
/** The program's clock less this device's. */
let ahead = 0;

const now = () => Date.now() + ahead;
/** How long ago, on a clock that setting the time does not move. */
const since = (t: number) => {
  const d = performance.now() - t;
  return d < 0 ? Infinity : d;
};

/** The ending of a share class, preferred, warrant or unit in one form each; "" when it is not known here. */
function ending(e: string): string {
  if (/^W[ST]?$/.test(e)) return "WS";
  if (/^UN?$/.test(e)) return "U";
  if (e === "PR") return e;
  const series = /^PR?([A-Z])$/.exec(e);
  if (series) return `PR${series[1]}`;
  // Not R, a right: how the list writes one is not known.
  return /^[A-QS-Z]$/.test(e) ? e : "";
}

/**
 * The names a symbol can have here, likeliest first, and whether its ending is known. The same as halts.rs.
 * The list writes a preferred BW-A or CEQP-, a warrant SBEV.W, a unit SPCE= and a share class LGF.B.
 * Brokers write BW.PRA, SBEV/WS, SPCE.U and LGF B, and some write a share class LGF-B too.
 */
function namesOf(symbol: string): { names: string[]; known: boolean } {
  const s = symbol.trim().toUpperCase();
  const root = /^[A-Z0-9]*/.exec(s)![0];
  const rest = s.slice(root.length);
  if (!rest) return { names: [s], known: true };
  const mark = rest[0];
  const end = rest.slice(1).replace(/[ ./-]/g, "");
  const usual = " ./-".includes(mark);
  let ends: string[] = [];
  if (!end) ends = [({ "=": "U", "+": "WS", "-": "PR" } as Record<string, string>)[mark] ?? ""];
  else if (mark === "-" && end.length === 1) ends = [ending(`PR${end}`), ending(end)];
  else if (usual) ends = [ending(end)];
  ends = ends.filter(Boolean);
  const known = ends.length > 0;
  if (!known) ends = [usual ? end : rest];
  return { names: ends.map((e) => `${root} ${e}`), known };
}

const nyDay = (ms: number) => new Date(ms).toLocaleDateString("en-US", { timeZone: "America/New_York" });

/** A New York time, with its day when that is not today. */
function when(iso: string, seconds = true): string {
  const ms = Date.parse(iso);
  if (nyDay(ms) === nyDay(now())) return clock(iso, seconds).toUpperCase();
  const year = nyDay(ms).split("/")[2];
  const day = new Date(ms).toLocaleDateString("en-US", {
    timeZone: "America/New_York",
    month: "short",
    day: "numeric",
    ...(year === nyDay(now()).split("/")[2] ? {} : { year: "numeric" }),
  });
  return `${day}, ${clock(iso).toUpperCase()}`;
}

/** The same in fewer words: with no seconds, and of another day only the day. */
const brief = (iso: string) => when(iso, false).split(",")[0];

let listSaid = { for: "", words: "" };
/** The time of the list, or "" while there is none. Kept for the minute, as every ticker in a list asks for it. */
function listTime(): string {
  const key = `${asOf} ${Math.floor(now() / 60_000)}`;
  if (key !== listSaid.for) listSaid = { for: key, words: asOf ? when(asOf, false) : "" };
  return listSaid.words;
}
const sinceList = () => (asOf ? ` since ${listTime()}` : "");

/** Old by any of three clocks, so neither a hidden page, a sleeping laptop nor a program that is down leaves it looking new. */
const isOld = () =>
  serverStale || !asOf || now() - Date.parse(asOf) > STALE_MS || !answered || since(answered.run) > SILENT_MS || Math.abs(Date.now() - answered.wall) > SILENT_MS;

const CUT = "Halts list cut short";

/** What stands in for the list as a whole when it cannot be relied on, or null when it can. */
function listSays(): HaltSays | null {
  const says = (text: string, line: string, fact: string): HaltSays => ({ text, short: text, line, fact, kind: "old", sure: false });
  if (!answered && !failing) return says("Reading halts…", "Reading halts…", "reading…");
  if (isOld()) return says(`Halts not read${sinceList()}`, "Halts not read", `not read${sinceList()}`);
  if (cut) return says(CUT, CUT, "not known: the list is cut short");
  return null;
}

function countdown(ms: number): string {
  const s = Math.ceil(ms / 1000);
  return s >= 3600 ? "" : ` (in ${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")})`;
}

/** A halt in words, or null when trading resumed a while ago. */
function rowSays(row: HaltRow): HaltSays | null {
  const old = isOld();
  const back = row.resume_at ? Date.parse(row.resume_at) : NaN;
  const list = listTime();
  // Resumed only once a list made at that time or later still says so: before it, the time is a plan that can be put off.
  if (asOf && Date.parse(asOf) >= back) {
    if (now() >= back + RESUMED_MS) return null;
    const t = when(row.resume_at!);
    if (old) {
      const text = `Halts not read${sinceList()} · trading had resumed ${t}`;
      return { text, short: text, line: "Halts not read", fact: `not read${sinceList()}`, kind: "old", sure: false };
    }
    if (cut) return { text: `Trading resumed ${t}, per the list as of ${list} · ${CUT}`, short: `Trading resumed ${t} · list ${list}, cut short`, line: `Resumed ${brief(row.resume_at!)} · list cut short`, fact: "not known: the list is cut short", kind: "back", sure: false };
    return { text: `Trading resumed ${t}, per the list as of ${list}`, short: `Trading resumed ${t} · list ${list}`, line: `Resumed ${brief(row.resume_at!)}`, fact: `No · list as of ${list}`, kind: "back", sure: true };
  }
  const halted = when(row.halted_at);
  const t = row.resume_at ? when(row.resume_at) : "";
  const due = now() >= back;
  if (old) {
    const end = !t ? "may have resumed" : due ? `was due to resume ${t}, not confirmed` : `was to resume ${t}`;
    return {
      text: `Halts not read${sinceList()} · was HALTED ${halted} · ${row.reason} · ${end}`,
      short: `Halts not read${sinceList()} · was HALTED ${halted} · ${row.reason}`,
      line: `Was HALTED${asOf ? ` · last read ${brief(asOf)}` : ""}`,
      fact: `was halted, not read${sinceList()}`,
      kind: "on",
      sure: false,
    };
  }
  const over = !t && PAUSES.includes(row.code) && now() - Date.parse(row.halted_at) > PAUSE_MS;
  const [end, few] = !t
    ? over
      ? ["may have resumed, not on the list yet", "may have resumed"]
      : ["no resume time yet", "no resume time yet"]
    : due
      ? [`was due to resume ${t}, not confirmed`, `due ${t}, not confirmed`]
      : [`trading resumes ${t}${countdown(back - now())}`, `resumes ${t}`];
  return {
    text: `HALTED ${halted} · ${row.reason} · ${end} · list as of ${list}`,
    short: `HALTED ${halted} · ${few} · list ${list} · ${row.reason}`,
    // Only one of the two times has room there.
    line: t ? `HALTED · ${due ? "was due" : "resumes"} ${t.replace(/^(.*, .*?):00 /, "$1 ")}` : `HALTED ${brief(row.halted_at)} · ${over ? "may be over" : "no resume time"}`,
    fact: over || due ? `${end} · list as of ${list}` : `Yes · list as of ${list}`,
    kind: "on",
    sure: !over && !due,
  };
}

/** What the list says about a symbol now. */
export function haltSays(symbol: string): HaltSays {
  if (!symbol.trim() || detectInstrumentKind(symbol) !== "stock") return { text: "", short: "", line: "", fact: "not known", kind: "none", sure: false };
  const { names, known } = namesOf(symbol);
  const said = names.flatMap((n) => rows.get(n) ?? []).flatMap((r) => rowSays(r) ?? []);
  const says = said.find((s) => s.kind === "on") ?? said[0] ?? listSays();
  if (says) return says;
  if (!known) return { text: "Halts not known for this symbol", short: "Halts not known for this symbol", line: "Halts not known for this symbol", fact: "not known", kind: "unknown", sure: false };
  return { text: "", short: "", line: "", fact: `No · list as of ${listTime()}`, kind: "clear", sure: true };
}

/** On the list as read last, though trading may have resumed since. */
export const wasHalted = (symbol: string) => namesOf(symbol).names.some((n) => rows.has(n));

interface User {
  el: HTMLElement;
  paint: () => void;
  /** Dropped by itself once its element has left the page. */
  leaves: boolean;
  seen: boolean;
  /** An order column's: the symbol whose halt it says. */
  says?: () => string;
}

const users = new Set<User>();
let timer: ReturnType<typeof setInterval> | null = null;
let askedAt = -Infinity;
let asking = false;

/** Read by itself, not through api.ts: a chart's recorder sets its clock by every reply that comes that way. */
async function read(): Promise<{ d: any; at: number }> {
  let t: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, no) => (t = setTimeout(() => no(new Error("no answer")), ANSWER_MS)));
  const asked = async () => {
    const res = await fetch("/api/halts", { credentials: "same-origin" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const at = Number(res.headers.get("x-station-now-ms") ?? NaN) - Date.now();
    return { d: await res.json(), at };
  };
  try {
    return await Promise.race([asked(), late]);
  } finally {
    clearTimeout(t);
  }
}

async function ask() {
  asking = true;
  askedAt = performance.now();
  try {
    const { d, at } = await read();
    if (!Array.isArray(d?.rows) || typeof d.stale !== "boolean") {
      failing = true;
      return;
    }
    failing = false;
    answered = { run: performance.now(), wall: Date.now() };
    if (Number.isFinite(at)) ahead = at;
    rows = new Map(d.rows.map((x: HaltRow) => [namesOf(String(x.symbol)).names[0], x]));
    asOf = typeof d.as_of === "string" ? d.as_of : null;
    serverStale = d.stale;
    cut = d.cut === true;
    problem = typeof d.problem === "string" ? d.problem : "";
  } catch {
    failing = true;
  } finally {
    asking = false;
    for (const u of users) u.paint();
  }
}

function tick() {
  for (const u of [...users]) {
    if (u.el.isConnected) u.seen = true;
    else if (u.leaves && u.seen) drop(u);
  }
  if (typeof document === "undefined" || document.hidden) return;
  if (!asking && since(askedAt) >= HALT_POLL_MS && [...users].some((u) => u.el.isConnected)) void ask();
  for (const u of users) u.paint();
}

function use(u: User) {
  users.add(u);
  u.paint();
  timer ??= setInterval(tick, TICK_MS);
}

function drop(u: User) {
  users.delete(u);
  if (users.size || timer === null) return;
  clearInterval(timer);
  timer = null;
}

/** Sets an element from what the list says. Its one text node is kept, so nothing on the page is taken off or moved. */
function set(el: HTMLElement, text: Text, s: HaltSays, shown = s.text) {
  if (text.data !== shown) text.data = shown;
  el.hidden = !shown;
  el.classList.toggle("on", s.kind === "on");
  el.classList.toggle("back", s.kind === "back");
  el.toggleAttribute("data-unread", s.kind === "old" && !!(answered || failing));
  const tip = shown ? `${s.text ? `${s.text}. ` : ""}${HALT_SRC}${problem ? ` Now: ${problem}.` : ""}` : "";
  if (el.title === tip) return;
  el.title = tip;
  // A press shows it too.
  if (tip) el.dataset.src = tip;
  else delete el.dataset.src;
}

/** An order column in sight says this symbol's halt already: beside it the chart does not say it again. */
function besideColumn(symbol: string, el: HTMLElement): boolean {
  if (!symbol.trim() || el.closest(".full-chart")) return false;
  return [...users].some((u) => {
    const line = u.says && namesOf(u.says()).names[0] === namesOf(symbol).names[0] ? u.el.parentElement?.getBoundingClientRect() : null;
    if (!line || !(line.height > 0 && line.bottom > 0 && line.top < innerHeight && line.right > 0 && line.left < innerWidth)) return false;
    // Whole in the panel that scrolls it, to a pixel: scrolled out of that, its place may still be inside the window.
    const panel = u.el.closest(".wp-body")?.getBoundingClientRect();
    return !panel || (line.top >= panel.top - 1 && line.bottom <= panel.bottom + 1);
  });
}

/**
 * A symbol's halt in words: empty and taking no space when there is nothing to say. It only informs.
 * leaves: for a page with no end of its own, the badge ends when it is taken off the page.
 * short: few words, for a line whose height is kept for it, or while there is little room.
 * line: the fewest, for one line of the order column.
 * quiet: asked at each paint, true while the column has nothing to say about it that it has not said once.
 * once: for a chart, which leaves it to an order column of the same symbol beside it.
 */
export function haltBadge(symbolOf: () => string, opts: { leaves?: boolean; short?: boolean | (() => boolean); line?: boolean; quiet?: () => boolean; once?: boolean } = {}) {
  const text = document.createTextNode("");
  const el = h("span", { class: "halt-badge", hidden: true }, text);
  const paint = () => {
    const symbol = symbolOf();
    const s = haltSays(opts.quiet?.() ? "" : symbol);
    set(el, text, s, opts.once && s.text && besideColumn(symbol, el) ? "" : opts.line ? s.line : (typeof opts.short === "function" ? opts.short() : opts.short) ? s.short : s.text);
  };
  const u: User = { el, paint, leaves: !!opts.leaves, seen: false, says: opts.line ? symbolOf : undefined };
  use(u);
  return { el, update: u.paint, dispose: () => drop(u) };
}

const listed = new WeakMap<HTMLElement, () => void>();

/** An element about one symbol that haltList keeps current for as long as it is in the list. */
function inList(symbol: string, el: HTMLElement, paint: (s: HaltSays) => void): HTMLElement {
  el.setAttribute("data-halt", symbol);
  const again = () => paint(haltSays(symbol));
  listed.set(el, again);
  again();
  return el;
}

/** A small HALT beside a ticker in a list, HALT? when it may be over, empty unless that symbol was halted when last read. */
export function haltChip(symbol: string): HTMLElement {
  const text = document.createTextNode("");
  const el = h("span", { class: "halt-chip" }, text);
  return inList(symbol, el, (s) => set(el, text, s, s.kind !== "on" ? "" : s.sure ? "HALT" : "HALT?"));
}

/** Yes, No, or why neither can be said: always something, with the time of the list behind it. */
export function haltFact(symbol: string): HTMLElement {
  const text = document.createTextNode("");
  const el = h("span", { class: "halt-fact" }, text);
  return inList(symbol, el, (s) => set(el, text, s, s.fact));
}

/** The halt in words on a line of its own, hidden unless there is one: haltFact beside it says the rest. */
export function haltLine(symbol: string): HTMLElement {
  const words = num(" ", HALT_SRC);
  const text = words.firstChild as Text;
  const el = h("div", { class: "hl halt-row" }, h("span", { class: "t ev halt" }, "HALT"), words);
  return inList(symbol, el, (s) => {
    const shown = s.kind === "on" || s.kind === "back" ? s.text : "";
    if (text.data !== shown) {
      text.data = shown;
      words.setAttribute("aria-label", `${shown}, from ${HALT_SRC}`);
    }
    el.hidden = !shown;
  });
}

/** Keeps every halt element under root current. Its el says how new the list is, as a row without a chip cannot. */
export function haltList(root: HTMLElement) {
  const text = document.createTextNode("");
  const el = h("span", { class: "halt-badge", hidden: true }, text);
  const paint = () => {
    for (const c of root.querySelectorAll<HTMLElement>("[data-halt]")) listed.get(c)?.();
    set(el, text, listSays() ?? { text: `Halts as of ${listTime()}`, short: "", line: "", fact: "", kind: "clear", sure: true });
  };
  const u: User = { el: root, paint, leaves: true, seen: false };
  use(u);
  return { el, dispose: () => drop(u) };
}
