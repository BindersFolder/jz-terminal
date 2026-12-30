import { nameless } from "./you";

export interface Reply<T = any> {
  status: number;
  data: T;
  /** The body came back but could not be read. */
  unreadable?: true;
  serverNow?: number;
  serverNowExact?: boolean;
  receivedMono?: number;
  receivedDevice?: number;
  sentMono?: number;
  sentDevice?: number;
  sentSeq?: number;
  wireClock?: Record<string, unknown>;
}

let nextRequestSeq = 0;
export const currentRequestSeq = (): number => nextRequestSeq;

export interface WireClockEvent {
  kind: "send" | "recv";
  sentSeq: number;
  sentMono?: number;
  sentDevice: number;
  receivedMono?: number;
  receivedDevice?: number;
  serverNow?: number;
  serverNowExact?: boolean;
  wireClock: Record<string, unknown>;
}

const wireClockListeners = new Set<(e: WireClockEvent) => void>();
export function onWireClock(fn: (e: WireClockEvent) => void): () => void {
  wireClockListeners.add(fn);
  return () => {
    wireClockListeners.delete(fn);
  };
}
function emitWireClock(e: WireClockEvent): void {
  for (const fn of wireClockListeners) {
    try {
      fn(e);
    } catch {}
  }
}

async function call<T>(method: string, path: string, body?: unknown, extra?: Record<string, string>): Promise<Reply<T>> {
  const init: RequestInit = { method, credentials: "same-origin", headers: {} };
  if (method !== "GET") {
    init.headers = { "content-type": "application/json", "x-station": "1", ...extra };
    init.body = JSON.stringify(body ?? {});
  }
  const wireClock: Record<string, unknown> = {};
  const sentSeq = ++nextRequestSeq;
  const sentMono = typeof performance !== "undefined" && typeof performance.now === "function" ? performance.now() : undefined;
  const sentDevice = Date.now();
  emitWireClock({ kind: "send", sentSeq, sentMono, sentDevice, wireClock });
  let res: Response;
  try {
    res = await fetch(path, init);
  } catch {
    const failedMono = typeof performance !== "undefined" && typeof performance.now === "function" ? performance.now() : undefined;
    const failedDevice = Date.now();
    emitWireClock({
      kind: "recv",
      sentSeq,
      sentMono,
      sentDevice,
      receivedMono: failedMono,
      receivedDevice: failedDevice,
      wireClock,
    });
    return { status: 0, data: { error: "The program did not answer. Is the trading service running?" } as T };
  }
  const receivedMono = typeof performance !== "undefined" && typeof performance.now === "function" ? performance.now() : undefined;
  const receivedDevice = Date.now();
  const rawNow = res.headers?.get?.("x-station-now-ms");
  const rawDate = res.headers?.get?.("date");
  const exactNow = Boolean(rawNow && /^\d+$/.test(rawNow));
  const parsedNow = exactNow ? Number(rawNow) : rawDate ? Date.parse(rawDate) : NaN;
  emitWireClock({
    kind: "recv",
    sentSeq,
    sentMono,
    sentDevice,
    receivedMono,
    receivedDevice,
    ...(Number.isFinite(parsedNow) ? { serverNow: parsedNow, serverNowExact: exactNow } : {}),
    wireClock,
  });
  const wireTiming =
    Number.isFinite(parsedNow) && receivedMono !== undefined
      ? {
          serverNow: parsedNow,
          serverNowExact: exactNow,
          receivedMono,
          receivedDevice,
          ...(sentMono !== undefined ? { sentMono } : {}),
          sentDevice,
          sentSeq,
          wireClock,
        }
      : {};
  let data: any = null;
  let unreadable = false;
  try {
    data = nameless(await res.json());
  } catch {
    data = { error: `HTTP ${res.status}` };
    unreadable = true;
  }
  if (res.status === 401 && path !== "/api/login") window.dispatchEvent(new Event("station:logged-out"));
  return unreadable ? { status: res.status, data, unreadable: true, ...wireTiming } : { status: res.status, data, ...wireTiming };
}

export const pageBuild = () => document.querySelector('meta[name="station-build"]')?.getAttribute("content") ?? "";

export const get = <T = any>(path: string) => call<T>("GET", path);
/** What moves no money and cancels nothing, some of it slow. A post to any other path, a new one too, may be an order's. */
const NO_ORDER = /^\/api\/(login|logout|keys|qt|claude|askj|inplay|research|replays|scanner|news|bots\/words|drawings|layouts|layout-marks|chart-settings|notices|watchlists|tradelog|report-card)(\/|$)/;
let onTheirWay = 0;
/** Posts not answered yet that may move money or cancel: the answer comes to this page only. */
export const postsOnTheirWay = () => onTheirWay;
export const post = <T = any>(path: string, body?: unknown, extra?: Record<string, string>) => {
  if (NO_ORDER.test(path)) return call<T>("POST", path, body, extra);
  onTheirWay++;
  const back = () => void onTheirWay--;
  const r = call<T>("POST", path, body, extra);
  r.then(back, back);
  return r;
};

export function getWithin<T = any>(path: string, ms: number): Promise<Reply<T>> {
  let t: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<Reply<T>>((done) => {
    t = setTimeout(() => done({ status: 0, data: { error: `No answer from the program in ${Math.round(ms / 1000)} s` } as T }), ms);
  });
  return Promise.race([call<T>("GET", path), late]).finally(() => clearTimeout(t));
}

export function errorOf(r: Reply): string | null {
  if (r.status >= 200 && r.status < 300) return null;
  return (r.data && r.data.error) || `HTTP ${r.status}`;
}

const said = (x: unknown): x is string => typeof x === "string" && x.trim() !== "";

/** Whose view a ticket view must be: the mode it names, and the fields its rows need. */
export interface ViewOf {
  broker: "alpaca" | "webull";
  live: boolean;
}

/** Every state a ticket's order row is kept in; a view lists none that was only previewed or ended. */
export const ROW_STATUSES = ["previewed", "sending", "sent", "refused", "not_sent", "unclear", "ended"];
const LISTED = ["sending", "sent", "refused", "not_sent", "unclear"];
/** The broker states after which an order no longer works, as each ticket keeps them. */
const ENDED_STATES: Record<ViewOf["broker"], string[]> = {
  alpaca: ["filled", "canceled", "expired", "replaced", "rejected"],
  webull: ["FILLED", "CANCELLED", "FAILED"],
};

const isObj = (o: any) => !!o && typeof o === "object" && !Array.isArray(o);
/** Every mode word given agrees: the one the ticket must give, and the other if it is there. */
const modeOk = (o: any, of: ViewOf) => {
  const word = of.live ? "live" : "paper";
  return of.broker === "alpaca" ? o.mode === word && (o.live === undefined || o.live === of.live) : o.live === of.live && (o.mode === undefined || o.mode === word);
};

/** The ticket's name for a mode, as it says it. */
export const ticketName = (broker: ViewOf["broker"], live: boolean) => `${broker === "alpaca" ? "Alpaca" : "Webull"} ${live ? "LIVE" : "paper"}`;

/** An order as a ticket words it: "BUY 2 ABC, LIMIT 1.05, DAY, Webull paper". */
export interface Worded {
  side: "buy" | "sell";
  symbol: string;
  qty: string | null;
  /** Dollars as worded, "$1,000.00". */
  dollars: string | null;
  limit: string | null;
  session: "regular" | "extended" | "overnight";
  /** A crypto order: its time in force as worded (DAY, GTC or IOC), else null. */
  crypto: string | null;
  name: string;
}

const WORDED =
  /^(BUY|SELL) (?:(\$[\d,]+\.\d\d) of (\S+)|(\d+(?:\.\d+)?) (\S+)|(\S+)), (?:MARKET|LIMIT (\d+(?:\.\d+)?)), (?:DAY(, EXTENDED HOURS|, OVERNIGHT)?|(DAY|GTC|IOC) CRYPTO), ((?:Alpaca|Webull) (?:paper|LIVE))$/;

/** A ticket's words read back into their parts; null when they are not in the ticket's own form. */
export function wordsOf(words: unknown): Worded | null {
  const m = typeof words === "string" ? WORDED.exec(words) : null;
  if (!m) return null;
  return {
    side: m[1] === "SELL" ? "sell" : "buy",
    symbol: m[3] ?? m[5] ?? m[6],
    qty: m[4] ?? null,
    dollars: m[2] ?? null,
    limit: m[7] ?? null,
    session: m[8] === ", EXTENDED HOURS" ? "extended" : m[8] === ", OVERNIGHT" ? "overnight" : "regular",
    crypto: m[9] ?? null,
    name: m[10],
  };
}

const sameNum = (a: unknown, b: unknown) => {
  const x = typeof a === "string" ? Number(a) : typeof a === "number" ? a : NaN;
  const y = typeof b === "string" ? Number(b) : typeof b === "number" ? b : NaN;
  return Number.isFinite(x) && x === y;
};

/** Said after the words of a sale the server made itself. */
const BY_EXIT = / · by your (?:stop|target|Sell now)$/;

/** A row's words say the side, symbol, ticket and (for a limit order) the limit the row's own fields say. */
function rowWordsOk(o: any, of: ViewOf): boolean {
  const w = wordsOf(o.side === "sell" ? o.words.replace(BY_EXIT, "") : o.words);
  if (!w || w.name !== ticketName(of.broker, of.live) || w.side !== o.side || w.symbol !== String(o.symbol).trim().toUpperCase()) return false;
  // A size as its ticket takes one: shares above nought; dollars only for an Alpaca BUY.
  if (w.qty !== null ? !(Number(w.qty) > 0) : of.broker === "webull" || w.side === "sell" || w.dollars === null) return false;
  // A market order may have been kept with a price it does not use; its words say MARKET.
  return w.limit === null || sameNum(w.limit, o.limit_price);
}

/** The words each ticket gives a row it no longer reads back. */
const NO_LONGER_READ = "unclear: no longer read";

/** A row's lifecycle exactly as its ticket writes it: state names the status until sent; once sent, a Webull row works until its state ends it, an Alpaca row only while its state has not ended it. */
function lifeOk(o: any, b: ViewOf["broker"]): boolean {
  if (typeof o.state !== "string") return false;
  const ended = ENDED_STATES[b].includes(o.state);
  if (o.status !== "sent") return !o.working && (o.state === o.status || (b === "webull" && o.status === "unclear" && o.state.startsWith(NO_LONGER_READ)));
  // A sent row's state is the broker's word (or "cancel asked"), never one of this program's own row statuses.
  if (ROW_STATUSES.includes(o.state)) return false;
  if (b === "webull") return o.working === !ended;
  return !o.working || !ended;
}

const rowOk = (o: any, of?: ViewOf) =>
  isObj(o) &&
  Number.isSafeInteger(o.id) &&
  o.id > 0 &&
  said(o.symbol) &&
  (of ? LISTED : ROW_STATUSES).includes(o.status) &&
  typeof o.working === "boolean" &&
  said(o.words) &&
  (!of ||
    ((o.side === "buy" || o.side === "sell") &&
      modeOk(o, of) &&
      lifeOk(o, of.broker) &&
      rowWordsOk(o, of) &&
      (of.broker !== "webull" || said(o.account_id))));

const numberOk = (v: unknown) => (typeof v === "number" || (typeof v === "string" && v.trim() !== "")) && Number.isFinite(Number(v));
/** A position: its symbol, and with a mode asked for, its quantity and (when given) its free shares as numbers. */
const positionOk = (p: any, strict: boolean) => isObj(p) && said(p.symbol) && (!strict || (numberOk(p.qty) && (p.free === undefined || numberOk(p.free))));

/** The account named: Alpaca's by its key, Webull's by its id, each a string. */
function accountOk(a: any, of?: ViewOf): boolean {
  if (a === undefined || a === null) return true;
  if (!isObj(a)) return false;
  if (!of) return true;
  return of.broker === "alpaca" ? said(a.key) && (a.masked === undefined || typeof a.masked === "string") : said(a.account_id);
}

/** A ticket's view: why it cannot be used, or null. A body that cannot be read, holds no order list, names another mode anywhere, has a row without its fields, of another mode, in a state its ticket never writes or with words that are not its own, two rows with one id, a list with a hole in it, or an account not named as its ticket names one, is not a view. With a mode asked for it must also say whether its reads were whole and when its rows were read. */
export function viewErrOf(r: Reply, of?: ViewOf): string | null {
  if (r.status < 200 || r.status >= 300) return (r.data && said(r.data.error) && r.data.error.trim()) || `HTTP ${r.status}`;
  if (r.unreadable) return `the answer could not be read (HTTP ${r.status})`;
  const d = r.data;
  if (!isObj(d) || d.error !== undefined || d.ok !== undefined || typeof d.on !== "boolean" || !Array.isArray(d.orders)) return "the answer was not a ticket's view";
  if (of && !modeOk(d, of)) return `the answer was not the ${of.live ? "LIVE" : "paper"} ticket's view`;
  if (of && (typeof d.whole !== "boolean" || !Number.isSafeInteger(d.snap_us) || d.snap_us <= 0)) return "the answer did not say when it was read";
  if (!d.orders.every((o: any) => rowOk(o, of))) return "an order in the answer was not whole";
  if (new Set(d.orders.map((o: any) => o.id)).size !== d.orders.length) return "two orders in the answer had one id";
  if (d.positions !== undefined && (!Array.isArray(d.positions) || !d.positions.every((p: any) => positionOk(p, !!of)))) return "the positions in the answer were not whole";
  if (d.positions_fresh !== undefined && typeof d.positions_fresh !== "boolean") return "the answer did not say whether its positions are fresh";
  if (d.positions_fresh === true && !Array.isArray(d.positions)) return "the answer said its positions are fresh and gave none";
  if (d.accounts !== undefined && (!Array.isArray(d.accounts) || !d.accounts.every((a: any) => isObj(a) && said(a.account_id)))) return "the accounts in the answer were not whole";
  if (!accountOk(d.account, of)) return "the account in the answer was not whole";
  if (of?.broker === "webull" && isObj(d.account) && (!Array.isArray(d.accounts) || !d.accounts.some((a: any) => a.account_id === d.account.account_id))) return "the account in the answer is not in its list";
  return null;
}

/** The time the ticket says it read the broker, in ms; null when it gives none. */
export function readAtOf(v: any): number | null {
  const t = typeof v?.read_at === "string" ? Date.parse(v.read_at) : NaN;
  return Number.isFinite(t) && t > 0 ? t : null;
}

/** A view whose every part was read to act on: on, its account, positions and orders read whole, its positions fresh, and (Webull) its balance read. */
export function partsOk(broker: ViewOf["broker"], v: any): boolean {
  return (
    !!v &&
    v.on === true &&
    v.whole === true &&
    v.positions_fresh === true &&
    Array.isArray(v.positions) &&
    (broker !== "webull" || typeof v.account?.buying_power === "number")
  );
}

/** A view stops being one to act on this long after its broker read, by the ticket's own clock and then this one's. */
export const FRESH_MS = 25_000;

/**
 * One ticket view, read one read at a time, each within READ_MS. A good answer replaces the last only when its rows were
 * read later (snap_us); a failure newer than the last good answer takes away the right to act and keeps the last rows,
 * stale. The right to act comes only with a whole read whose broker read is newer than the last one taken, and lasts
 * FRESH_MS from that broker read.
 */
export class ViewFeed {
  view: any = null;
  err: string | null = null;
  /** When the last good view came. */
  at: number | null = null;
  private busy = false;
  private again = false;
  private asked = 0;
  private goodN = 0;
  private skip = 0;
  private snap = 0;
  private boot: string | null = null;
  private readAt = 0;
  private until = 0;
  private seen = 0;
  private _freshLapses = 0;
  private _seenLapses = 0;
  private after = 0;
  private stopped = false;

  constructor(
    private of: ViewOf,
    private url: () => string,
    private heard: (f: ViewFeed) => void,
  ) {}

  async read(): Promise<void> {
    if (this.stopped) return;
    if (this.busy) {
      this.again = true;
      return;
    }
    this.busy = true;
    this.again = false;
    const n = ++this.asked;
    const t0 = Date.now();
    const r = await getWithin(this.url(), READ_MS);
    this.busy = false;
    if (this.stopped) return;
    if (n > this.skip) this.take(r, n, t0);
    if (this.again) void this.read();
  }

  private take(r: Reply, n: number, t0: number) {
    const now = Date.now();
    const wasFreshExpired = this.err === null && this.until > 0 && now >= this.until;
    const wasSeenExpired = this.err === null && this.seen > 0 && now >= this.seen;
    const err = viewErrOf(r, this.of);
    if (err) {
      if (n <= this.goodN) return;
      if (wasFreshExpired || this.until > 0) this._freshLapses++;
      if (wasSeenExpired || this.seen > 0) this._seenLapses++;
      this.err = err;
      this.until = 0;
      this.seen = 0;
      return this.heard(this);
    }
    const d = r.data;
    // Another start of the service begins its stamps anew.
    if (typeof d.boot === "string" && d.boot !== this.boot) {
      this.boot = d.boot;
      this.snap = 0;
      this.readAt = 0;
    }
    // A snapshot no newer than the one shown: its rows are not taken, and the right to act goes until a newer one comes.
    if (d.snap_us <= this.snap) {
      if (n <= this.goodN) return;
      if (wasFreshExpired || this.until > 0) this._freshLapses++;
      if (wasSeenExpired || this.seen > 0) this._seenLapses++;
      this.until = 0;
      this.seen = 0;
      this.err = "a read older than the one shown came: not read now";
      return this.heard(this);
    }
    if (wasFreshExpired) this._freshLapses++;
    if (wasSeenExpired) this._seenLapses++;
    this.snap = d.snap_us;
    this.goodN = n;
    this.view = d;
    this.err = null;
    this.at = now;
    if (n > this.after) this.seen = t0 + FRESH_MS;
    if (this.seen > 0 && now >= this.seen) {
      this.seen = 0;
      if (!wasSeenExpired) this._seenLapses++;
    }
    const readAt = readAtOf(d);
    const age = readAt === null ? NaN : d.snap_us / 1000 - readAt;
    // The broker read must be newer than the last one taken: the same one keeps its time, an older one gives none.
    if (!partsOk(this.of.broker, d) || readAt === null || !(age >= 0 && age < FRESH_MS) || readAt < this.readAt) {
      this.until = 0;
      if (!wasFreshExpired) this._freshLapses++;
    } else if (n > this.after && readAt > this.readAt) {
      this.readAt = readAt;
      // Counted from when it was asked: the time on its way is charged to it.
      this.until = t0 + FRESH_MS - age;
      if (now >= this.until) {
        this.until = 0;
        if (!wasFreshExpired) this._freshLapses++;
      }
    } else if (this.until > 0 && now >= this.until) {
      this.until = 0;
    }
    this.heard(this);
  }

  /** A view kept from an earlier feed of the same thing: nothing older than it is taken. */
  floor(v: any) {
    if (!isObj(v) || !Number.isSafeInteger(v.snap_us)) return;
    this.boot = typeof v.boot === "string" ? v.boot : null;
    this.snap = Math.max(this.snap, v.snap_us);
    this.readAt = Math.max(this.readAt, readAtOf(v) ?? 0);
  }

  /** Whether the last read gives the right to act now. */
  get fresh(): boolean {
    return this.err === null && Date.now() < this.until;
  }

  /** A good read asked within FRESH_MS, by this screen's clock, whatever its stock parts read: a coin form's right to act. */
  get seenNow(): boolean {
    return this.err === null && Date.now() < this.seen;
  }

  /** Monotonic count of freshness lapses (including an active expired window before a replacement arrives). */
  get freshLapses(): number {
    return this._freshLapses + (this.until > 0 && Date.now() >= this.until ? 1 : 0);
  }

  /** Monotonic count of seen-window lapses for crypto (including an active expired window before a replacement arrives). */
  get seenLapses(): number {
    return this._seenLapses + (this.seen > 0 && Date.now() >= this.seen ? 1 : 0);
  }

  /** No right to act until a read asked after now comes back whole. */
  revoke() {
    this._freshLapses++;
    this._seenLapses++;
    this.until = 0;
    this.seen = 0;
    this.after = this.asked;
  }

  /** Another account or symbol asked for: nothing read before counts, and reads on their way are not applied. */
  forget() {
    this._freshLapses++;
    this._seenLapses++;
    this.view = null;
    this.err = null;
    this.at = null;
    this.until = 0;
    this.seen = 0;
    this.readAt = 0;
    this.skip = this.after = this.goodN = this.asked;
  }

  stop() {
    this.stopped = true;
  }
}

/** How long a read may take before it counts as failed. */
export const READ_MS = 8000;

/** Reads of one thing, each within a deadline: an answer is applied only when newer than the last one applied, so a slow one never undoes a newer one and a failure is never lost to a later start. */
export class Reads {
  private asked = 0;
  private applied = 0;
  async get<T = any>(path: string, ms = READ_MS): Promise<{ r: Reply<T>; newest: boolean }> {
    const n = ++this.asked;
    const r = await getWithin<T>(path, ms);
    const newest = n > this.applied;
    if (newest) this.applied = n;
    return { r, newest };
  }
  /** What is on its way now is for something no longer shown: none of it is applied. */
  forget() {
    this.applied = this.asked;
  }
}
