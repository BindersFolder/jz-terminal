import { h, note } from "./ui";
import { post, ticketName, wordsOf, type Reply } from "./api";
import type { ExitSaid } from "./exitapi";

export { ticketName };

/** Said on window before the shell replaces the page: every order form on it ends what it holds. */
export const LEAVE = "station:leave";
/** Said by the shell: signed in and shown, or not; the notices show only while signed in. */
export const SIGNED_IN = "station:signed-in";
export const SIGNED_OUT = "station:signed-out";
export const END_WAIT_MS = 5000;

export type OrderBroker = "alpaca" | "webull";

export const PREVIEW_UNUSABLE = "Preview not usable: its answer was not a whole Preview for this account. No Send; preview again.";
export const ARM_UNUSABLE = "The live order check could not be read: nothing was sent. Preview again.";
export const CANCEL_LOST = "The answer to Cancel was lost: look at the order before trying again.";
/** A Send the ticket stopped with its Preview still held, answered after what it was made for changed here. */
/** A read of the account held that is not whole, not fresh or failed: Send waits, nothing ends. */
export const WAIT_WHOLE = "Send waits for the next whole read of this account; the Preview is still held.";
export const HELD_ENDED ="The ticket still held this Preview, but what it was made for changed here, so it is ended here: preview again.";
export const UNCONFIRMED ="The old Preview's end was not confirmed: its hold runs out by itself within 2 minutes.";
export const ON_ITS_WAY = "A Send was on its way when its form went: its answer shows here.";
export const LATE_PREVIEW = "A Preview answered after its form changed or went: nothing was sent. Its hold is being ended at the ticket; an end not confirmed is said here.";
export const LATE_ARM = "A live order check answered after its form changed or went: nothing was sent.";
export const SIGNED_OUT_WORDS = "Signed out: what was previewed is ended. Preview again once signed in.";
export const SWITCH_OFF = "Trading was read as off: what was previewed is ended. Nothing was sent.";
export const SWITCH_UNREAD = "Trading could not be read as on: what was previewed is ended. Nothing was sent.";
export const PERCENT_COVER = "This percent BUY only buys back a short: use shares for it. No Send.";
export const mayBeOut = (where: string) =>
  `The answer to Send was lost: the order may be out. Read it back: look at ${where} and in the broker's own app before you try again; nothing is sent again by itself.`;

export const FORM_CHANGED = "Changed: preview again.";

const said = (x: unknown): string | null => (typeof x === "string" && x.trim() ? x.trim() : null);
const isObj = (x: unknown): x is Record<string, any> => !!x && typeof x === "object" && !Array.isArray(x);

/** On the page and shown: connected, and neither it nor anything it is in hidden, inert, aria-hidden or invisible. */
export function onPage(n: Element | null | undefined): boolean {
  if (!n || !n.isConnected) return false;
  for (let e: Element | null = n; e; e = e.parentElement) {
    if ((e as HTMLElement).hidden || e.hasAttribute("inert") || (e.getAttribute("aria-hidden") ?? "").trim().toLowerCase() === "true") return false;
    const s = (e as HTMLElement).style;
    if (s) {
      const disp = s.display.trim().toLowerCase();
      const vis = s.visibility.trim().toLowerCase();
      if (disp === "none" || vis === "hidden" || vis === "collapse") return false;
      const opRaw = s.opacity.trim();
      if (opRaw !== "") {
        const pct = opRaw.endsWith("%");
        const op = Number(pct ? opRaw.slice(0, -1) : opRaw);
        if (!Number.isFinite(op) || op <= 0) return false;
      }
    }
  }
  return true;
}

/** A Send action button: visible, exact single original text node, with no associated label or ARIA/type/shortcut override. */
export function actionButtonOk(btn: HTMLButtonElement, textNode: Text | null, expected: string): boolean {
  return (
    onPage(btn) &&
    btn.getAttribute("type") === "button" &&
    btn.getAttribute("id") === null &&
    btn.getAttribute("form") === null &&
    btn.getAttribute("aria-label") === null &&
    btn.getAttribute("aria-labelledby") === null &&
    btn.getAttribute("role") === null &&
    btn.getAttribute("title") === null &&
    btn.getAttribute("accesskey") === null &&
    (btn.labels?.length ?? 0) === 0 &&
    !btn.closest("label") &&
    !!textNode &&
    btn.childNodes.length === 1 &&
    btn.firstChild === textNode &&
    textNode.nodeType === Node.TEXT_NODE &&
    textNode.data === expected
  );
}
/** Every key in need is there, and no key but those and the ones in may. */
const shaped = (d: Record<string, unknown>, need: readonly string[], may: readonly string[] = []) =>
  need.every((k) => k in d) && Object.keys(d).every((k) => need.includes(k) || may.includes(k));
/** A 200 whose body is an object: the only kind of answer a good one comes in. */
const body = (r: Reply): Record<string, any> | null => (!r.unreadable && r.status === 200 && isObj(r.data) ? r.data : null);
/** The statuses the tickets refuse with. */
const REFUSED_AS = [400, 401, 403, 409];
/** Words the program refused with: one of those statuses, with a body that holds only its words. */
const refusal = (r: Reply): string | null => {
  if (r.unreadable || !REFUSED_AS.includes(r.status) || !isObj(r.data)) return null;
  return shaped(r.data, ["error"]) ? said(r.data.error) : null;
};

const num = (x: unknown): number => (typeof x === "string" && x.trim() ? Number(x) : typeof x === "number" ? x : NaN);
const same = (a: unknown, b: unknown) => {
  const x = num(a);
  return Number.isFinite(x) && x === num(b);
};
const textOrNull = (x: unknown) => x === null || said(x) !== null;

export type PreviewAnswer =
  | { kind: "held"; ref: string; words: string; data: any; account: string | null; checked: boolean }
  | { kind: "refused"; why: string }
  | { kind: "unusable"; ref: string | null; why?: string };

/** An order Alpaca's ticket may read as an exit: a SELL, or a BUY in shares (typed, or a percent made whole at a limit) that may cover a short. */
const mayExit = (asked: Readonly<Record<string, unknown>>) =>
  asked.side === "sell" ||
  (asked.side === "buy" && said(asked.notional) === null && (said(asked.qty) !== null || (said(asked.percent) !== null && asked.order_type === "limit")));

/** Shown beside a Preview, never read to hold or send it; sent only to a screen that asks for them. */
const SHOWN_ONLY = ["fees", "limits"];
export const SHOWS_FEES: Readonly<Record<string, string>> = { "x-shows-fees": "1" };
const PREVIEW_KEYS: Record<OrderBroker, { need: string[]; may: string[] }> = {
  alpaca: { need: ["ok", "mode", "ref", "words", "facts", "market_closed", "expires_at", "hold_for_s", "terms", "src", "opening", "account_checked"], may: ["account_key", "exit", ...SHOWN_ONLY] },
  webull: { need: ["ok", "ref", "account_id", "words", "facts", "expires_at", "hold_for_s", "live", "cap", "terms", "src"], may: ["exit", ...SHOWN_ONLY] },
};
const TERM_KEYS = ["side", "symbol", "qty", "notional", "order_type", "limit_price", "session"];

/** The order the ticket holds is the one asked: side, symbol, type, limit and session as asked; the size as asked, or, for a percent, the shares the ticket made of it (Alpaca only: the dollars, for a BUY at market). */
export function termsFit(t: unknown, asked: Readonly<Record<string, unknown>>, broker: OrderBroker = "alpaca"): boolean {
  if (!isObj(t) || !shaped(t, TERM_KEYS, ["asset"]) || ![t.qty, t.notional, t.limit_price].every(textOrNull)) return false;
  if (asked.side !== "buy" && asked.side !== "sell") return false;
  // A coin is held as a coin, a stock as a stock: neither is ever read as the other.
  const crypto = asked.asset === "crypto";
  if (crypto ? t.asset !== "crypto" : "asset" in t) return false;
  const type = asked.order_type === "limit" ? "limit" : "market";
  if (t.side !== asked.side || t.symbol !== String(asked.symbol ?? "").trim().toUpperCase() || t.order_type !== type) return false;
  if (t.session !== (said(asked.session) ?? "regular")) return false;
  if (type === "limit" ? !same(t.limit_price, asked.limit_price) : t.limit_price !== null) return false;
  if (said(asked.qty) !== null) return t.notional === null && same(t.qty, asked.qty);
  // A coin order's dollars or percent were made coins at the Preview, and are never re-sized after.
  if (crypto) return (said(asked.notional) !== null || said(asked.percent) !== null) && t.notional === null && num(t.qty) > 0;
  if (said(asked.notional) !== null) return t.qty === null && same(t.notional, asked.notional);
  if (said(asked.percent) !== null) {
    if (t.qty !== null) return t.notional === null && num(t.qty) > 0;
    return broker === "alpaca" && asked.side === "buy" && type === "market" && num(t.notional) > 0;
  }
  return false;
}

const dollars = (w: string | null) => (w === null ? NaN : Number(w.replace(/[$,]/g, "")));

/** The ticket's words say exactly its terms, at this ticket and mode. */
export function wordsSay(words: unknown, t: Record<string, any>, broker: OrderBroker, live: boolean): boolean {
  const w = wordsOf(words);
  if (!w || w.name !== ticketName(broker, live) || w.side !== t.side || w.symbol !== t.symbol || w.session !== t.session) return false;
  if ((w.crypto !== null) !== (t.asset === "crypto")) return false;
  if (t.order_type === "limit" ? !same(w.limit, t.limit_price) : w.limit !== null) return false;
  if (t.qty !== null) return w.dollars === null && same(w.qty, t.qty);
  return t.notional !== null && w.qty === null && Math.abs(dollars(w.dollars) - num(t.notional)) < 0.005;
}

export const EXIT_UNSAID = "The ticket did not say it took the stop or target: no Send. Preview again, or take them off this ticket.";
export const EXIT_UNASKED = "The ticket named a stop or target that was not asked for: no Send. Preview again.";

/** What a Preview says of the stop and target asked with it, or null when that is not whole. */
export function exitSaid(x: unknown): ExitSaid | null {
  if (!isObj(x) || typeof x.on !== "boolean") return null;
  if (![x.stop_about, x.target_about, x.floor].every(textOrNull)) return null;
  if (x.joins !== null && !Number.isSafeInteger(x.joins)) return null;
  if (!Array.isArray(x.words) || !x.words.length || !x.words.every((w: unknown) => said(w) !== null)) return null;
  return x as unknown as ExitSaid;
}

/** Why a Preview's word on its stop and target cannot be sent on, or null. */
function exitWrong(x: unknown, asked: unknown): string | null {
  if (!isObj(asked)) return x === undefined || x === null ? null : EXIT_UNASKED;
  const e = exitSaid(x);
  if (!e) return EXIT_UNSAID;
  // On, each one asked for is in the answer: priced, or with no price to count from yet, in its words.
  const named = (part: unknown, about: unknown, word: RegExp) => !isObj(part) || num(about) > 0 || (about === null && e.words.some((w) => word.test(w)));
  return e.on && !(named(asked.stop, e.stop_about, /stop/i) && named(asked.target, e.target_about, /target/i)) ? EXIT_UNSAID : null;
}

/** A Preview's answer: held only when it is exactly the ticket's own shape for this mode, its terms are what was asked and its words say them, and (Webull) it names its account or (Alpaca) it gives the key of the account it read, or, for an exit only, its word that the account was not read. */
export function previewAnswer(r: Reply, broker: OrderBroker, live: boolean, asked: Readonly<Record<string, unknown>>): PreviewAnswer {
  const d = body(r);
  if (!d) {
    const why = refusal(r);
    return why ? { kind: "refused", why } : { kind: "unusable", ref: isObj(r.data) ? said(r.data.ref) : null };
  }
  const ref = said(d.ref);
  const k = PREVIEW_KEYS[broker];
  const whole =
    shaped(d, k.need, k.may) &&
    d.ok === true &&
    !!ref &&
    typeof d.words === "string" &&
    Array.isArray(d.facts) &&
    d.facts.every((f: unknown) => typeof f === "string") &&
    said(d.expires_at) !== null &&
    typeof d.hold_for_s === "number" &&
    d.hold_for_s > 0 &&
    d.hold_for_s <= 600 &&
    typeof d.src === "string" &&
    (broker === "alpaca" ? d.mode === (live ? "live" : "paper") && typeof d.market_closed === "boolean" : d.live === live && typeof d.cap === "number");
  if (!whole || !termsFit(d.terms, asked, broker) || !wordsSay(d.words, d.terms, broker, live)) return { kind: "unusable", ref };
  const wrong = exitWrong(d.exit, asked.exit);
  if (wrong !== null) return { kind: "unusable", ref, why: wrong };
  let account: string | null = null;
  let named = false;
  let checked = false;
  let why: string | undefined;
  if (broker === "webull") {
    account = said(d.account_id);
    named = account !== null;
    checked = named;
  } else {
    // Checked: the key of the account read. Not checked: no key at all, and only for an exit.
    const key = said(d.account_key);
    checked = d.account_checked === true && key !== null;
    const unchecked = d.account_checked === false && d.account_key === undefined;
    account = checked ? key : null;
    if (d.opening === true) {
      // No short is opened by these tickets: a sale that opens is not one to send.
      named = checked && asked.side !== "sell";
    } else if (d.opening === false) {
      named = (checked || unchecked) && mayExit(asked);
      if (!named && asked.side === "buy" && said(asked.percent) !== null) why = PERCENT_COVER;
    }
  }
  return named ? { kind: "held", ref: ref!, words: d.words, data: d, account, checked } : { kind: "unusable", ref, why };
}

/** A Preview answer whole but for its mode: said as such, not as unusable. */
export function otherMode(r: Reply, broker: OrderBroker, live: boolean): boolean {
  const d = body(r);
  if (!d || d.ok !== true || !said(d.ref) || !said(d.words)) return false;
  return broker === "alpaca" ? d.mode === (live ? "paper" : "live") : d.live === !live;
}

export type ArmAnswer = { kind: "armed"; secs: number } | { kind: "refused"; why: string } | { kind: "unusable" };

/** A LIVE arm's answer, exactly in that ticket's own shape: Alpaca says ok and until when, Webull says armed, until when and its words. */
export function armAnswer(r: Reply, broker: OrderBroker): ArmAnswer {
  const d = body(r);
  if (!d) {
    const why = refusal(r);
    return why ? { kind: "refused", why } : { kind: "unusable" };
  }
  const s = d.arm_for_s;
  const secs = typeof s === "number" && Number.isFinite(s) && s > 0 && s <= 600;
  const yes =
    broker === "alpaca"
      ? shaped(d, ["ok", "armed_until", "arm_for_s"]) && d.ok === true && said(d.armed_until) !== null
      : shaped(d, ["armed", "until", "arm_for_s", "words"]) && d.armed === true && said(d.until) !== null && said(d.words) !== null;
  return secs && yes ? { kind: "armed", secs: s } : { kind: "unusable" };
}

export type SendAnswer =
  | { kind: "sent"; words: string }
  | { kind: "refused"; words: string }
  | { kind: "held"; words: string }
  | { kind: "unclear"; detail: string | null };

const UNCLEAR_WORDS = "The answer was not clear (";
/** Words that say or may say an order went: never in a refusal that nothing was sent. */
const WENT = /\b(sent to|accepted|placed|filled|may be out|look at the order|read back)\b/i;

/** A Send's answer, exactly as the ticket gives each outcome: sent (or read back as sent), refused by the broker, not sent, or not clear. Anything else may be out. */
export function sendAnswer(r: Reply, broker: OrderBroker, live: boolean): SendAnswer {
  const d = body(r);
  const name = broker === "alpaca" ? "Alpaca" : "Webull";
  if (d) {
    const words = said(d.words);
    if (!shaped(d, ["ok", "status", "words"]) || !words) return { kind: "unclear", detail: null };
    const readBack = words.startsWith(UNCLEAR_WORDS) && words.includes(`); read back by its client_order_id: at ${name}, `);
    if (d.status === "sent" && d.ok === true && (words.startsWith(`Sent to ${ticketName(broker, live)}: `) || readBack)) return { kind: "sent", words };
    if (d.status === "refused" && d.ok === false && words.startsWith(`${name} refused it (`)) return { kind: "refused", words };
    if (d.status === "not_sent" && d.ok === false && words.startsWith("Not sent: ") && !WENT.test(words)) return { kind: "refused", words };
    return { kind: "unclear", detail: d.status === "unclear" && d.ok === false && words.startsWith(UNCLEAR_WORDS) ? words : null };
  }
  if (r.unreadable || !isObj(r.data)) return { kind: "unclear", detail: null };
  // A ref a Send took before: its kept state, never a word that nothing went.
  if (REFUSED_AS.includes(r.status) && shaped(r.data, ["error", "ref_state"]) && said(r.data.error) && said(r.data.ref_state)) return { kind: "unclear", detail: r.data.error };
  // The ticket read its Preview back as still held: this Send stopped and it may be sent again.
  if (r.status === 400 && shaped(r.data, ["error", "still_held"]) && r.data.still_held === true) {
    const why = said(r.data.error);
    if (why && /still held/i.test(why) && !/nothing was sent/i.test(why)) {
      const words = /confirm it first \(the second tap\)/i.test(why)
        ? "The live check expired. The Preview is still held. Tap Send · LIVE again only if you want to place this order after the checks."
        : why;
      return { kind: "held", words };
    }
  }
  // The ticket's own refusal: its status, its words, and its word that nothing went.
  if (REFUSED_AS.includes(r.status) && shaped(r.data, ["error", "not_sent"]) && r.data.not_sent === true) {
    const why = said(r.data.error);
    if (why && !WENT.test(why)) return { kind: "refused", words: why };
  }
  return { kind: "unclear", detail: null };
}

export const ENDED_WORDS = "Preview ended: nothing was sent.";

/** An end counts only when the ticket ended it, or said this ticket holds no such Preview. */
export function endAnswer(r: Reply, name?: string): boolean {
  const d = body(r);
  if (d) return shaped(d, ["ok", "words"]) && d.ok === true && d.words === ENDED_WORDS;
  const why = r.status === 400 ? refusal(r) : null;
  if (!why) return false;
  const m = /^No Preview is held at (.+) with this ref: nothing ended\.$/.exec(why);
  return !!m && (name === undefined || m[1] === name);
}

/** A Cancel's answer as a line. */
export function cancelAnswer(r: Reply): HTMLElement {
  const d = body(r);
  // An End's answer is not a Cancel's: it says a Preview ended, not that an order was asked to stop.
  if (d && shaped(d, ["ok", "words"]) && typeof d.ok === "boolean" && said(d.words) && d.words !== ENDED_WORDS) return note(said(d.words)!, d.ok ? "good" : "warn");
  const why = refusal(r);
  return why ? note(why, "bad") : note(CANCEL_LOST, "warn");
}

const isNum = (v: unknown) => typeof v === "number" && Number.isFinite(v);
// Every key a switch's GET may carry, each with its type: any other key, or a wrong type, is not a switch's answer.
const SWITCH_KEYS: Record<string, (v: unknown) => boolean> = {
  on: (v) => typeof v === "boolean",
  set_at: (v) => v === null || typeof v === "string",
  src: (v) => typeof v === "string",
  keys: (v) => typeof v === "boolean",
  working: isNum,
  sending: isNum,
  cap: isNum,
  cap_default: isNum,
  access: (v) => v === null || (typeof v === "object" && !Array.isArray(v)),
};

/** A switch's answer: on or off as read, or null when it could not be read or is not exactly a switch's answer. */
export function switchAnswer(r: Reply): boolean | null {
  const d = body(r);
  if (!d || Array.isArray(d) || typeof d.on !== "boolean") return null;
  return Object.entries(d).every(([k, v]) => SWITCH_KEYS[k]?.(v) === true) ? d.on : null;
}

/** A POST that still goes when the window closes; true only when the ticket said it ended it, within END_WAIT_MS. */
export function beacon(path: string, data: unknown, name?: string): Promise<boolean> {
  const asked = fetch(path, {
    method: "POST",
    credentials: "same-origin",
    keepalive: true,
    headers: { "content-type": "application/json", "x-station": "1" },
    body: JSON.stringify(data),
  }).then(
    async (res) => {
      let d: any = null;
      let unreadable = false;
      try {
        d = await res.json();
      } catch {
        unreadable = true;
      }
      return endAnswer(unreadable ? { status: res.status, data: null, unreadable: true } : { status: res.status, data: d }, name);
    },
    () => false,
  );
  let t: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<boolean>((done) => (t = setTimeout(() => done(false), END_WAIT_MS)));
  return Promise.race([asked, late]).finally(() => clearTimeout(t));
}

/** What a tap asked for, fixed at the tap: never read from the form again. */
export interface OrderReq {
  readonly gen: number;
  readonly api: string;
  readonly broker: OrderBroker;
  readonly live: boolean;
  /** Webull's account id; Alpaca's account key. */
  readonly account: string;
  /** The account as shown. */
  readonly where: string;
  /** Who asked: "Tile 2 · Alpaca LIVE", or the ticket page. */
  readonly who: string;
  readonly body: Readonly<Record<string, unknown>>;
  /** When the price its size came from stops being fresh; the request is not posted after it. */
  readonly priceUntil?: number;
}

/** A Preview the ticket holds for a request. */
export interface HeldReq extends OrderReq {
  readonly ref: string;
  /** What Send sends, with the account. */
  readonly words: string;
  readonly until: number;
}

export const freeze = <T extends object>(o: T): Readonly<T> => Object.freeze(o);

/** A request in words of its own, from what was asked at the tap. */
export function askedWords(req: OrderReq): string {
  const b = req.body as Record<string, any>;
  const sym = String(b.symbol ?? "");
  const size = b.qty ? `${b.qty} ${sym}` : b.notional ? `$${b.notional} of ${sym}` : b.percent ? `${b.percent}% · ${sym}` : sym;
  const kind = b.order_type === "limit" && b.limit_price ? `LIMIT ${b.limit_price}` : "MARKET";
  return `${b.side === "sell" ? "SELL" : "BUY"} ${size}, ${kind}, ${ticketName(req.broker, req.live)} · account ${req.where}`;
}

// One count for every owner: a request made under one owner is never another's, nor a newer one's.
let gens = 0;
let signedIn = true;
const owners = new Set<Owner>();
let observer: MutationObserver | null = null;

function tell(recs: MutationRecord[], but?: Owner) {
  const gone: Node[] = [];
  for (const r of recs) for (const n of r.removedNodes) gone.push(n);
  if (gone.length) for (const o of [...owners]) if (o !== but) o.removed(gone);
}

/** Every node taken off the page is told to each owner before anything else runs: a removal put back at once is still seen. */
function observe() {
  if (observer || typeof MutationObserver === "undefined" || typeof document === "undefined") return;
  observer = new MutationObserver((recs) => tell(recs));
  observer.observe(document, { childList: true, subtree: true });
}

/** Removals not told yet are told now: called at each dispatch, so none waits behind it. */
function flush() {
  if (observer) tell(observer.takeRecords());
}

/** A Cancel, posted only if at this moment the screen is signed in and the caller's own test holds (its row in the last good read, its panel on the page). */
export function cancelPost(path: string, data: unknown, ok: () => boolean): Promise<Reply> | null {
  flush();
  if (!signedIn || !ok()) return null;
  return post(path, data);
}

export interface OwnerOpts {
  /** False once its form is gone for good. */
  alive: () => boolean;
  /** Why it may not act now and what it holds ends (the account lost or another, off, a switch not read), or null. */
  permit?: () => string | null;
  /** Why nothing may be posted now while what it holds stays held (a read not whole or not fresh), or null. */
  wait?: () => string | null;
  /** Its holds were ended by something other than a tap: the form says so and shows no Send. */
  lost?: (why: string) => void;
  /** An end not confirmed: said above the page with that Preview's words; this hears it too. */
  unconfirmed?: (p: HeldReq) => void;
  /** The ticket and mode it acts at; a switch read there as off or unread ends what it holds. */
  serves?: () => { broker: OrderBroker; live: boolean } | null;
  /** Its switch was read as off or could not be read: no right to act until a read asked after this comes back on. */
  switchLost?: () => void;
  /** A day-trade tile: it also stands on the day-trade screen's own switch. */
  tile?: boolean;
}

/**
 * Whether a request held or on its way still stands on the account it was made in. Only another account named ends it;
 * a read that failed, listed no account or is no longer fresh names none, and the request waits for a whole read. What
 * else ends a held Preview here is its two minutes, the person, a switch read off or not read, and the ticket's answer.
 */
export function sameAccount(asked: string, named: string | null | undefined): boolean {
  return !named || named === asked;
}

/**
 * A tile's or a ticket form's requests. Any change ends every Preview it holds at once, and nothing made before is used
 * again. Once it is seen off the page it is dead for good: put back, it still sends nothing.
 */
export class Owner {
  private gen = ++gens;
  private dead = false;
  private holds = new Set<HeldReq>();
  private going = new Map<HeldReq, HTMLElement | null>();
  private watches: { nodes: () => (Node | null)[]; then: () => void }[] = [];
  /** Every end asked for, so a new Preview can wait for the old one's hold to be freed. */
  ending: Promise<unknown> = Promise.resolve();

  constructor(private o: OwnerOpts) {
    owners.add(this);
    observe();
  }

  get now(): number {
    return this.gen;
  }

  /** Why it may not act now, or null: off the page (then dead for good), signed out, or its form's own reason. */
  why(): string | null {
    if (!this.dead && !this.o.alive()) void this.kill();
    if (this.dead) return "gone";
    if (!signedIn) return SIGNED_OUT_WORDS;
    return this.o.permit?.() ?? null;
  }

  /** Looked at again: a reason not to act ends what it holds, and the form is told. */
  check(): string | null {
    const w = this.why();
    if (w !== null && !this.dead && this.holds.size) this.lose(w);
    return w;
  }

  /** Still this owner's latest, and free to act: nothing changed, on the page, signed in, and permitted. */
  ok(gen: number): boolean {
    return this.check() === null && gen === this.gen;
  }

  /** Why it waits to post, keeping what it holds, or null. */
  waiting(): string | null {
    return this.o.wait?.() ?? null;
  }

  /** The one test at the moment of a post: removals told first, then still its latest, free to act, not waiting, and what it stands on still on the page as asked. */
  private gate(gen: number, mounted: () => boolean): boolean {
    flush();
    if (!this.ok(gen) || this.waiting() !== null) return false;
    if ((!this.root || onPage(this.root)) && mounted()) return true;
    this.touch();
    return false;
  }

  private root: Element | null = null;

  /** Its fields as they are now: any edit in them ends what it holds and makes earlier requests stale; its root must be on the page and shown when a request posts. */
  edits(root: Element, fields: () => (Element | null)[]) {
    this.root = root;
    // At once nothing asked before is used; once the form's own handlers have said why, anything still held ends.
    const edited = (e: Event) => {
      const t = e.target as Node | null;
      if (!t || !fields().some((f) => !!f && (f === t || f.contains(t))) || this.dead) return;
      this.gen = ++gens;
      queueMicrotask(() => {
        if (!this.dead && this.holds.size) this.lose(FORM_CHANGED);
      });
    };
    for (const ev of ["input", "change"]) root.addEventListener(ev, edited, true);
  }

  /** These nodes are what its requests stand on: one taken off the page, even if put back, runs then. */
  watch(nodes: () => (Node | null)[], then: () => void) {
    this.watches.push({ nodes, then });
  }

  removed(gone: Node[]) {
    if (this.dead) return;
    for (const w of this.watches) {
      if (w.nodes().some((n) => !!n && gone.some((g) => g === n || g.contains(n)))) w.then();
      if (this.dead) return;
    }
  }

  /** Its own change to its own form: told removals first, then the change, whose removals are told to every other owner only. */
  selfMutate<T>(fn: () => T): T {
    flush();
    try {
      return fn();
    } finally {
      if (observer) tell(observer.takeRecords(), this);
    }
  }

  /** Something it stands on changed: nothing asked before is used, what it holds ends, and the form is told. */
  touch(why = "changed") {
    if (this.dead) return;
    this.gen = ++gens;
    if (this.holds.size) this.lose(why);
  }

  private lose(why: string) {
    void this.drop();
    this.o.lost?.(why);
  }

  /** Its switch was read as off or not read: what it holds ends, nothing asked before is used, and its right to act is taken away. */
  switched(on: false | null) {
    if (this.dead) return;
    this.o.switchLost?.();
    const why = on === false ? SWITCH_OFF : SWITCH_UNREAD;
    this.gen = ++gens;
    if (this.holds.size) this.lose(why);
  }

  get tile(): boolean {
    return this.o.tile === true;
  }

  serves(broker: OrderBroker, live: boolean): boolean {
    const s = this.o.serves?.();
    return !!s && s.broker === broker && s.live === live;
  }

  keep(p: HeldReq) {
    if (this.dead) return void this.end(p);
    this.holds.add(p);
  }

  /** A Preview: posted only if, at this moment, the request is still this owner's latest, free to act, its form whole on the page, and its price fresh. */
  preview(req: OrderReq, mounted: () => boolean): Promise<Reply> | null {
    if (!this.gate(req.gen, mounted)) return null;
    if (req.priceUntil !== undefined && Date.now() >= req.priceUntil) return null;
    return post(req.api + "/preview", req.body, SHOWS_FEES);
  }

  /** The live check of a held Preview: posted only if, at this moment, it is still this owner's, free to act and on the page. */
  arm(p: HeldReq, mounted: () => boolean): Promise<Reply> | null {
    if (!this.holds.has(p) || !this.gate(p.gen, mounted)) return null;
    return post(p.api + "/arm", { ref: p.ref });
  }

  /** The one way a Send goes: checked at the moment of the post, with nothing awaited between; then it is no longer this owner's to end. */
  send(p: HeldReq, mounted: () => boolean): Promise<Reply> | null {
    if (!this.holds.has(p) || !this.gate(p.gen, mounted)) return null;
    this.holds.delete(p);
    this.going.set(p, null);
    return post(p.api + "/send", { ref: p.ref });
  }

  /**
   * One press of a pad key: the whole order in one post, checked at the moment it goes as a Preview is. The server reads
   * the account itself, so a view here that is late holds nothing back. On its way until `settled`.
   */
  press(p: HeldReq, mounted: () => boolean): Promise<Reply> | null {
    flush();
    if (!this.ok(p.gen) || (this.root && !onPage(this.root)) || !mounted()) return null;
    this.going.set(p, null);
    return post(p.api + "/press", p.body);
  }

  /** A Send the ticket answered as still held: this owner's again only while nothing changed since it went; else it ends. */
  back(p: HeldReq): boolean {
    if (this.dead || !this.ok(p.gen)) {
      void this.end(p);
      return false;
    }
    this.holds.add(p);
    return true;
  }

  /** The Send's answer came: a notice saying it was on its way gives way to the answer. */
  settled(p: HeldReq) {
    this.going.get(p)?.remove();
    this.going.delete(p);
    place();
  }

  /** Sends posted and not answered yet. */
  get sending(): HeldReq[] {
    return [...this.going.keys()];
  }

  /** Ends one Preview at the ticket; one whose end is not confirmed is said with its own words. */
  end(p: HeldReq): Promise<boolean> {
    const t = endHeld(p).then((ok) => {
      if (!ok) {
        orderNotice(`${p.who} · ${askedWords(p)}:`, note(UNCONFIRMED, "warn"), h("p", { class: "small" }, `The ticket said: ${p.words}`));
        this.o.unconfirmed?.(p);
      }
      return ok;
    });
    this.ending = Promise.all([this.ending, t]);
    return t;
  }

  /** Ends every Preview held, at the ticket, now; nothing asked before is used again. */
  drop(): Promise<boolean> {
    this.gen = ++gens;
    const all = [...this.holds];
    this.holds.clear();
    return Promise.all(all.map((p) => this.end(p))).then((v) => v.every(Boolean));
  }

  /** For good: what it holds ends, and each Send still on its way is said above the page, where its answer comes. */
  kill(words = ON_ITS_WAY): Promise<boolean> {
    if (!this.dead) for (const p of this.going.keys()) this.going.set(p, orderNotice(`${p.who} · ${p.words}:`, note(words, "warn")));
    this.dead = true;
    owners.delete(this);
    return this.drop();
  }

  get gone(): boolean {
    return this.dead;
  }
}

const WINDOW_NAME = "jz.dt.";

/** This window's own id, kept in its name across reloads and never given to another window: each window's sizers keep their own Risk $ and offset. */
export function windowId(): string {
  const n = typeof window.name === "string" ? window.name : "";
  if (n.startsWith(WINDOW_NAME)) return n.slice(WINDOW_NAME.length);
  // A name another part of the screen set is left as it is, and read as this window's.
  if (n) return `n${[...n].reduce((a, c) => (a * 31 + c.charCodeAt(0)) >>> 0, 7).toString(36)}`;
  const id = Math.random().toString(36).slice(2, 10);
  window.name = WINDOW_NAME + id;
  return id;
}

/** The day-trade screen's own switch read as anything but on: what every tile holds ends. */
export function endTiles(why: string) {
  for (const o of [...owners]) if (o.tile) o.touch(why);
}

/** A switch read, told the moment it arrives whoever asked: off ends what every owner at that ticket and mode holds; a read that failed or could not be read ends what every owner on the page holds. Those at that ticket and mode lose their right to act until it is read on again. */
export function switchRead(broker: OrderBroker, live: boolean, on: boolean | null) {
  if (on === true) return;
  for (const o of [...owners]) {
    if (o.serves(broker, live)) o.switched(on);
    else if (on === null) o.touch(SWITCH_UNREAD);
  }
}

export function endHeld(p: { api: string; ref: string; until: number; broker?: OrderBroker; live?: boolean }): Promise<boolean> {
  const name = p.broker !== undefined && p.live !== undefined ? ticketName(p.broker, p.live) : undefined;
  return p.until > Date.now() ? beacon(p.api + "/end", { ref: p.ref }, name) : Promise.resolve(true);
}

/** A Preview answer that came after its form changed or went: ended, and said above the page with what was asked and its own words. */
export function lateHeld(own: Owner, p: HeldReq) {
  void own.end(p);
  orderNotice(`${p.who} · ${askedWords(p)}:`, note(LATE_PREVIEW, "info"), h("p", { class: "small" }, `The ticket said: ${p.words}`));
}

/** Any other answer that came after its form changed or went: said above the page with what was asked. */
export function lateSaid(req: OrderReq, words: string) {
  orderNotice(`${req.who} · ${askedWords(req)}:`, note(words, "info"));
}

/** A live check answer that came after its form changed or went: said above the page; its Preview was ended with the change. */
export function lateArm(p: HeldReq) {
  orderNotice(`${p.who} · ${askedWords(p)}:`, note(LATE_ARM, "info"), h("p", { class: "small" }, `The ticket said: ${p.words}`));
}

let box: HTMLElement | null = null;
let bar: HTMLElement | null = null;
let streamSafe = false;
let safeNotice: HTMLElement | null = null;

function place() {
  const count = box ? box.querySelectorAll(".order-notice").length : 0;
  if (!signedIn || !box || !count) {
    if (bar?.isConnected) bar.remove();
    if (box?.isConnected) box.remove();
    if (safeNotice?.isConnected) safeNotice.remove();
    return;
  }
  if (bar) {
    if (count >= 2) {
      if (box.firstChild !== bar) box.prepend(bar);
    } else if (bar.isConnected) {
      bar.remove();
    }
  }
  if (streamSafe) {
    if (box.isConnected) box.remove();
    safeNotice ??= h(
      "div",
      { class: "order-notices order-notices-safe", role: "alert" },
      h("div", { class: "order-notice" }, h("p", { class: "small" }, "Order notice hidden in Stream-Safe mode")),
    );
    if (!safeNotice.isConnected) document.body.append(safeNotice);
    return;
  }
  if (safeNotice?.isConnected) safeNotice.remove();
  if (!box.isConnected) document.body.append(box);
}

/** Answers whose form changed or went, and every answer that may be out: kept outside the page, so leaving it keeps them; hidden while signed out, kept for the next sign-in. */
export function orderNotice(head: string, ...lines: (HTMLElement | null)[]): HTMLElement {
  // Taken out by another hand while shown (the whole document replaced): begun anew.
  if (box && signedIn && !streamSafe && !box.isConnected) {
    box = null;
    bar = null;
  }
  box ??= h("div", { class: "order-notices", role: "alert" });
  bar ??= h(
    "div",
    { class: "order-notices-bar" },
    h(
      "button",
      {
        type: "button",
        class: "quiet mini",
        onclick: () => {
          if (!box) return;
          for (const el of [...box.querySelectorAll(".order-notice")]) el.remove();
          place();
        },
      },
      "Clear all",
    ),
  );
  const x = h("button", { type: "button", class: "quiet mini", "aria-label": "Dismiss" }, "×");
  const row = h("div", { class: "order-notice" }, h("div", {}, h("p", { class: "small" }, head), ...lines), x);
  x.addEventListener("click", () => {
    row.remove();
    place();
  });
  box.prepend(row);
  place();
  return row;
}

export const orderNotices = (): HTMLElement | null => (box && !streamSafe && box.isConnected ? box : null);

if (typeof window !== "undefined") {
  for (const out of [SIGNED_OUT, "station:logged-out"])
    window.addEventListener(out, () => {
      signedIn = false;
      place();
      // Signed out: nothing held goes, nothing asked before is used, and a pending live check sends nothing.
      for (const o of [...owners]) o.touch(SIGNED_OUT_WORDS);
    });
  window.addEventListener(SIGNED_IN, () => {
    signedIn = true;
    place();
  });
  window.addEventListener("station:stream-safe", (e) => {
    streamSafe = Boolean((e as CustomEvent).detail);
    place();
  });
}
