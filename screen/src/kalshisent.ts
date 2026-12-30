import { errorOf, post, type Reply } from "./api";
import { nyTime } from "./fmt";
import { LEAVE, SIGNED_IN, SIGNED_OUT, onPage, orderNotice } from "./orderreq";
import { note } from "./ui";

// Every tap that sends, closes, cancels or moves money at Kalshi goes through `followTap`. It posts once and follows the tap to its
// answer: said on the page it was tapped on, or in the order notes above whatever page is open once that one is gone.

type Line = HTMLElement | null;

export interface Said {
  lines: Line[];
  /** False: nothing read here says whether it went through. */
  known: boolean;
  /** Turned away before Kalshi was asked for anything: nothing there changed. */
  untouched?: boolean;
  data?: any;
}

export interface Tap {
  site: string;
  words: string;
  path: string;
  body: unknown;
  /** An answer in lines, or null when it says neither what was done nor why not. */
  read: (data: any) => Said | null;
  /** The page's row it was tapped on, marked while it waits. The same tap on that row again waits with the first. */
  row?: string;
  /** Where to look when the answer is not known. */
  check?: string;
  /** Put before the first line, as things are when the answer comes. */
  lead?: (data: any) => string;
  /** The page it was tapped on. Without one, the caller shows the answer. */
  page?: { root: HTMLElement; show: (...lines: Line[]) => void };
}

const CHECK = "It is not known whether it went through. Check on Kalshi itself before you try again; nothing is sent again by itself.";
/** The program keeps its watched stops itself: Kalshi knows nothing of them. */
export const CHECK_STOPS = "It is not known whether it was done. Look at Stops on the Kalshi page before you try again.";
const ON_WAY = "On its way, no answer yet. The answer is shown when it comes.";
/** Builder defaults: no answer is said after this long; the server's longest Kalshi job is over well before the other. */
export const LATE_MS = 30_000;
export const STALE_MS = 5 * 60_000;

interface Waiting {
  tap: Tap;
  id: string;
  /** Its page was on the screen when it was tapped, and the site that page showed. */
  on: boolean;
  at?: string;
  left: boolean;
  late: boolean;
  notice: HTMLElement | null;
  /** Its lines on the page now open, gone with its answer. */
  marks: HTMLElement[];
  answer: Promise<Said>;
}
const waiting = new Set<Waiting>();
const pages = new Set<{ root: HTMLElement; load: () => void; site: () => string }>();
/** Signed out, by a tap or found so by an answer: what the page shows is about to go, and the notes wait for the next sign-in. */
let out = false;

const headOf = (t: Tap) => `Kalshi ${t.site.toUpperCase()} · ${t.words}`;
const gone = (w: Waiting) => w.left || (w.on && !w.tap.page!.root.isConnected);
const copy = (lines: Line[]) => lines.map((x) => (x ? (x.cloneNode(true) as HTMLElement) : null));
/** Closed by its own ×, which also puts the notes' box away when it was the last. */
const end = (row: HTMLElement | null | undefined) => row?.querySelector("button")?.click();
const stopped = (words: string) => (/[.!?]$/.test(words) ? words : `${words}.`);

/** The Kalshi page now open: read again whenever an answer comes, whichever page it was tapped on. */
export const kalshiOpen = (root: HTMLElement, load: () => void, site: () => string) => void pages.add({ root, load, site });
const shows = (root?: HTMLElement) => [...pages].find((p) => p.root === root)?.site();

function readAgain(w: Waiting) {
  for (const p of pages) if (p.root.isConnected || (p.root === w.tap.page?.root && !gone(w))) p.load();
}

/** A line for each tap not answered yet: this site's on one row, or, with no row, this site's on none and all of the other site's, named. */
export const wayMarks = (site: string, row?: string): HTMLElement[] =>
  [...waiting]
    .filter((w) => (w.tap.site === site ? w.tap.row === row : !row))
    .map((w) => {
      const line = note(`On its way, no answer yet${row ? "" : `: ${w.tap.site === site ? w.tap.words : headOf(w.tap)}`}`, "warn");
      w.marks.push(line);
      return line;
    });

export function followTap(tap: Tap): Promise<Said> {
  const body = JSON.stringify(tap.body);
  const same = tap.row ? [...waiting].find((w) => !w.late && w.tap.path === tap.path && JSON.stringify(w.tap.body) === body) : undefined;
  if (same)
    return same.answer.then((a) => {
      if (tap.page?.root.isConnected) tap.page.show(...copy(a.lines));
      return { ...a, lines: copy(a.lines) };
    });
  const id = `${Date.now()}-${Math.random()}`;
  const w: Waiting = { tap, id, on: !!tap.page?.root.isConnected, at: shows(tap.page?.root), left: false, late: false, notice: null, marks: [], answer: Promise.resolve({ lines: [], known: false }) };
  waiting.add(w);
  save([...saved(), { id, head: headOf(tap), at: Date.now(), check: tap.check ?? CHECK, left: false }]);
  const timer = setTimeout(() => late(w), LATE_MS);
  w.answer = post(tap.path, tap.body).then((r) => {
    clearTimeout(timer);
    return settle(w, judge(r, tap));
  });
  return w.answer;
}

function late(w: Waiting) {
  w.late = true;
  const line = () => note(`No answer for ${LATE_MS / 1000} seconds. ${w.tap.check ?? CHECK} If the answer still comes, it is shown.`, "warn");
  if (!gone(w)) w.tap.page?.show(line());
  end(w.notice);
  w.notice = orderNotice(`${headOf(w.tap)}:`, line());
  readAgain(w);
}

function settle(w: Waiting, a: Said): Said {
  const { page } = w.tap;
  const off = gone(w);
  waiting.delete(w);
  for (const x of w.marks) x.remove();
  end(w.notice);
  const lines = copy(a.lines);
  const first = lines.find((x) => x);
  // The page shows the other site by now.
  if (page && shows(page.root) !== w.at) first?.prepend(`${headOf(w.tap)}: `);
  if (!off) page?.show(...lines);
  // Its place on the page is folded away, or behind the other tab.
  const folded = !off && w.on && !onPage(first);
  // Another tap of this page still waits: its answer will take this one's place.
  const taken = [...waiting].some((x) => x.on && x.tap.page!.root === page?.root);
  // One not known stays above the page until it is closed, even through a reload.
  const row = !a.known || out || (page && (off || folded || taken)) ? orderNotice(`${headOf(w.tap)}:`, ...copy(a.lines)) : null;
  if (row && (!a.known || out)) {
    if (a.known) unseen.add(w.id);
    save(saved().map((x) => (x.id === w.id ? { ...x, left: true } : x)));
    // Followed only where the browser kept it: a note it could not keep is closed by hand alone.
    if (saved().some((x) => x.id === w.id)) told.set(w.id, row);
  } else forget(w.id);
  if (!a.untouched) readAgain(w);
  return a;
}

/** Turned away before its turn came: another Kalshi job was still running, and nothing was sent. */
const BUSY = /^Kalshi is (still )?busy/;

function judge(r: Reply, t: Tap): Said {
  const err = errorOf(r);
  const d = r.data;
  const lead = t.lead?.(d) ?? "";
  const no = (why: string): Said => ({ lines: [note(lead + why, "bad")], known: true, data: d });
  if (err && !r.unreadable && ((r.status >= 400 && r.status < 500) || (r.status === 503 && BUSY.test(err)))) return { ...no(err), untouched: true };
  const whole = !err && !r.unreadable && !!d && typeof d === "object";
  if (whole && d.refused && !d.sent) return no(String(d.refused));
  const a = whole ? t.read(d) : null;
  if (a) {
    if (lead) a.lines.find((x) => x)?.prepend(lead);
    return { ...a, data: d };
  }
  const why = r.status && err && !r.unreadable ? stopped(err) : "The answer was lost.";
  return { lines: [note(`${lead}${why} ${t.check ?? CHECK}`, "warn")], known: false, data: d };
}

const unsure = (s: any) => s.status === "unknown" || s.status === "sending";
/** Kalshi has it. One found only by the read back after a lost answer carries no `ok`. */
const went = (s: any) => s.ok === true || s.status === "resting" || s.status === "executed";
const short = (s: any) => s.unfilled > 0 || (s.ok !== true && s.status === "executed" && s.filled < s.asked);

function notSeen(d: any): Line {
  const u: string[] = Array.isArray(d.not_seen) ? d.not_seen : [];
  return u.length ? note(`Kalshi's reads do not show this yet (not seen yet; Refresh in a moment): ${u.join(" · ")}`, "warn") : null;
}

/** The answer about one order, cancel or move. */
export function readOne(d: any): Said | null {
  const s = d.sent;
  if (!s || typeof s !== "object" || Array.isArray(s)) return null;
  const words = String(s.words ?? "");
  if (unsure(s)) return { known: false, lines: [note(`${stopped(words)} ${CHECK}`, "warn"), notSeen(d)] };
  const done = (d.ok === true || went(s)) && !s.stop_failed;
  if (!done && !words) return null;
  return { known: true, lines: [note(words || "Done.", done ? "good" : "bad"), notSeen(d)] };
}

/** The answer about several, each in its own group. */
export function readAll(d: any): Said | null {
  if (!Array.isArray(d.sent)) return null;
  const sent: any[] = d.sent.filter((s: any) => s && typeof s === "object");
  const open = sent.filter(unsure);
  const bad = sent.filter((s) => !open.includes(s) && (!went(s) || short(s)));
  const good = sent.filter((s) => !open.includes(s) && !bad.includes(s));
  const words = (list: any[]) => list.map((s) => s.words).join(" · ");
  return {
    known: !open.length,
    lines: [
      open.length ? note(`Not known: ${stopped(words(open))} ${CHECK}`, "warn") : null,
      bad.length ? note(`Not done (still held or listed): ${words(bad)}`, "bad") : null,
      good.length ? note(`Done: ${words(good)}`, "good") : null,
      sent.length ? null : note("Nothing to do.", "info"),
      notSeen(d),
    ],
  };
}

// What waits is kept in the browser too: a window closed or loaded again with a tap on its way takes the answer with it,
// so the next page opened, or another window, says that it is not known.

interface Kept {
  id: string;
  head: string;
  at: number;
  check: string;
  left: boolean;
}
const KEY = "kalshi.sent";
const told = new Map<string, HTMLElement>();
/** Answers that came while signed out: kept as not known only until they are shown. */
const unseen = new Set<string>();
let next: ReturnType<typeof setTimeout> | undefined;

function saved(): Kept[] {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => x && typeof x.id === "string" && typeof x.head === "string" && Number.isFinite(x.at)) : [];
  } catch {
    return [];
  }
}

function save(list: Kept[]) {
  try {
    if (list.length) localStorage.setItem(KEY, JSON.stringify(list));
    else localStorage.removeItem(KEY);
  } catch {
    /* kept only where the browser allows it */
  }
}

const forget = (id: string) => save(saved().filter((x) => x.id !== id));

/** Notes closed here are dropped, here and in every other window; those closed or answered in another one go from here. */
function sweep() {
  for (const [id, row] of told) {
    if (row.parentElement && saved().some((x) => x.id === id)) continue;
    told.delete(id);
    if (row.parentElement) end(row);
    else forget(id);
  }
}

function tellLeft() {
  sweep();
  clearTimeout(next);
  const mine = new Set([...waiting].map((w) => w.id));
  for (const x of saved()) {
    if (told.has(x.id) || mine.has(x.id)) continue;
    // Not said to be left, and not old: its own window may still be waiting for it.
    const wait = x.left ? 0 : x.at + STALE_MS - Date.now();
    if (wait > 0) next = setTimeout(tellLeft, wait);
    else told.set(x.id, orderNotice(`${x.head} · ${nyTime(new Date(x.at).toISOString())}:`, note(`No clear answer reached this screen. ${x.check}`, "warn")));
  }
}

if (typeof window !== "undefined") {
  window.addEventListener(LEAVE, () => {
    pages.clear();
    for (const w of waiting) {
      if (!w.left && !w.late) w.notice = orderNotice(`${headOf(w.tap)}:`, note(ON_WAY, "warn"));
      w.left = true;
    }
  });
  for (const ev of [SIGNED_OUT, "station:logged-out"]) window.addEventListener(ev, () => void (out = true));
  window.addEventListener(SIGNED_IN, () => {
    out = false;
    for (const id of unseen) {
      told.delete(id);
      forget(id);
    }
    unseen.clear();
    tellLeft();
  });
  window.addEventListener("storage", (e) => (e.key === KEY || e.key === null) && tellLeft());
  document.addEventListener("click", () => told.size && sweep());
  window.addEventListener("pagehide", () => {
    sweep();
    const mine = new Set([...waiting].map((w) => w.id));
    if (mine.size) save(saved().map((x) => (mine.has(x.id) ? { ...x, left: true } : x)));
  });
}
