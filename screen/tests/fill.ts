import { wordsOf, ticketName } from "../src/api";

type Broker = "alpaca" | "webull";

let lastRead = 0;
/** A broker read time that only rises, as the ticket's does, a ms apart at least, with its stamp just after. */
function nextRead(): { readAt: number; snap: number } {
  lastRead = Math.max(Date.now(), lastRead + 1);
  return { readAt: lastRead, snap: lastRead * 1000 + 1 };
}
/** A stamp for a view's rows that only rises, as the ticket's does. */
export const nextSnap = () => nextRead().snap;

const dollars = (n: string) => `$${Number(n).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;

/** A row's state as its ticket writes it, where a test leaves it out. */
function stateOf(broker: Broker, o: any): string {
  if (o.status !== "sent") return String(o.status ?? "");
  if (broker === "webull") return o.working ? "SUBMITTED" : "FILLED";
  return o.working ? "new" : "filled";
}

/** A view as the ticket writes it, where a test leaves a field out: read whole, now, with a stamp newer than the last; each row its side and state. */
export function fillView(broker: Broker, a: any): any {
  if (!a || typeof a !== "object" || typeof a.on !== "boolean" || !Array.isArray(a.orders)) return a;
  const live = broker === "alpaca" ? a.mode === "live" : a.live === true;
  const orders = a.orders.map((o: any) => {
    if (!o || typeof o !== "object") return o;
    let words = o.words;
    let w = wordsOf(words);
    // Shorthand a test gave ("SELL 100 ABC LIMIT 1.10") said as the ticket says it.
    const s = !w && typeof words === "string" ? /^(BUY|SELL) (\S+) (\S+)(?: (?:LIMIT|@) (\d+(?:\.\d+)?))?$/.exec(words) : null;
    if (s) {
      const limit = "limit_price" in o ? o.limit_price : (s[4] ?? null);
      const t = { side: s[1] === "SELL" ? "sell" : "buy", symbol: s[3], qty: s[2].startsWith("$") ? null : s[2], notional: s[2].startsWith("$") ? s[2].slice(1) : null, order_type: limit ? "limit" : "market", limit_price: limit, session: "regular" };
      words = wordsFor(t, broker, live);
      w = wordsOf(words);
    }
    const side = "side" in o ? o.side : (w?.side ?? "buy");
    const limit = "limit_price" in o ? o.limit_price : (w?.limit ?? null);
    const row = { side, limit_price: limit, ...o, words };
    return "state" in row ? row : { ...row, state: stateOf(broker, row) };
  });
  const t = nextRead();
  // The ticket always lists its stops; a test of a read without them says `exits: undefined`.
  return { whole: true, read_at: new Date(t.readAt).toISOString(), exits: [], ...a, snap_us: "snap_us" in a ? a.snap_us : t.snap, orders };
}

/** The terms a ticket holds for what was asked: as asked; a percent made shares from the words, or dollars for a BUY at market with no shares said. */
export function termsOf(asked: any, words?: string): any {
  const w = wordsOf(words);
  const limit = asked?.order_type === "limit";
  const t: any = {
    side: asked?.side === "sell" ? "sell" : "buy",
    symbol: String(asked?.symbol ?? "").trim().toUpperCase(),
    qty: asked?.qty ? String(asked.qty) : null,
    notional: asked?.notional ? String(asked.notional) : null,
    order_type: limit ? "limit" : "market",
    limit_price: limit ? String(asked.limit_price ?? "") : null,
    session: asked?.session || "regular",
  };
  if (!t.qty && !t.notional && asked?.percent) {
    if (w?.dollars) t.notional = String(Number(w.dollars.replace(/[$,]/g, "")));
    else t.qty = w?.qty ?? "1";
  }
  return t;
}

/** The words a ticket gives its terms. */
export function wordsFor(t: any, broker: Broker, live: boolean): string {
  const size = t.qty ? `${t.qty} ${t.symbol}` : t.notional ? `${dollars(t.notional)} of ${t.symbol}` : t.symbol;
  const kind = t.order_type === "limit" ? `LIMIT ${t.limit_price}` : "MARKET";
  const hours = t.session === "extended" ? ", EXTENDED HOURS" : t.session === "overnight" ? ", OVERNIGHT" : "";
  return `${t.side === "sell" ? "SELL" : "BUY"} ${size}, ${kind}, DAY${hours}, ${ticketName(broker, live)}`;
}

/** A Preview with a ref as the ticket writes it, where a test leaves a field out: its terms are what was asked and its words say them. */
export function fillPreview(broker: Broker, live: boolean, a: any, asked: any): any {
  if (!a || typeof a !== "object" || typeof a.ref !== "string") return a;
  const terms = "terms" in a ? a.terms : termsOf(asked, a.words);
  // Words a test gave in shorthand ("BUY 10 ABC LIMIT 1.05") are said as the ticket says them; blank or other-ticket words are kept as given.
  const shorthand = typeof a.words === "string" && a.words.trim() !== "" && !wordsOf(a.words);
  const words = "words" in a && !shorthand ? a.words : wordsFor(terms, broker, live);
  const common = { ok: true, facts: [], expires_at: "2099-01-01T00:00:00Z", hold_for_s: 120, src: "table orders, row 1", terms, words };
  if (broker === "alpaca") {
    const opening = "opening" in a ? a.opening : asked?.side !== "sell";
    // The account read gives its key, an opening's or an exit's; a test that says it was not read gives none.
    const checked = "account_checked" in a ? a.account_checked : !("account_key" in a) || a.account_key !== undefined;
    const key = checked && !("account_key" in a) ? { account_key: asked?.account_key ?? (live ? "KL" : "KP") } : {};
    return { ...common, mode: live ? "live" : "paper", market_closed: false, opening, account_checked: checked, ...key, ...a, words };
  }
  return { ...common, account_id: asked?.account_id ?? "", live, cap: 1, ...a, words };
}

/** A Send's answer in the ticket's own words, where a test gives an outcome whose words do not start as the ticket's do. */
export function fillSend(broker: Broker, live: boolean, a: any): any {
  if (!a || typeof a !== "object" || Object.keys(a).sort().join() !== "ok,status,words" || typeof a.words !== "string" || !a.words.trim()) return a;
  const w: string = a.words;
  if (a.status === "sent" && a.ok === true && !w.startsWith("Sent to ") && !w.startsWith("The answer was not clear (")) return { ...a, words: `Sent to ${ticketName(broker, live)}: ${w}` };
  const name = broker === "alpaca" ? "Alpaca" : "Webull";
  if (a.status === "refused" && a.ok === false && !w.startsWith(`${name} refused it (`)) return { ...a, words: `${name} refused it (422): ${w}` };
  if (a.status === "not_sent" && a.ok === false && !w.startsWith("Not sent: ")) return { ...a, words: `Not sent: ${w}` };
  return a;
}

/** An arm's answer in the ticket's shape, where a test gives only that it armed. */
export function fillArm(broker: Broker, a: any): any {
  if (!a || typeof a !== "object") return a;
  if (broker === "alpaca") return a.ok === true && !("armed_until" in a) ? { armed_until: "2099-01-01T00:00:00Z", arm_for_s: 30, ...a } : a;
  return a.armed === true && !("until" in a) ? { until: "2099-01-01T00:00:00Z", arm_for_s: 30, words: "Armed.", ...a } : a;
}

/** An end's answer in the ticket's words, where a test gives only ok: true. */
export const fillEnd = (a: any): any => (a && typeof a === "object" && a.ok === true && Object.keys(a).length === 1 ? { ok: true, words: "Preview ended: nothing was sent." } : a);

/** Every answer a test gives, filled in for its endpoint where the test leaves a field out. */
export function fillFor(method: string, path: string, a: any, asked: any): any {
  const bare = path.split("?")[0];
  if (method === "GET" && bare === "/api/schwab/quote") return fillQuote(a, path);
  const m = /^\/api\/(alpaca|webull)(\/live)?\/(ticket|preview|arm|send|confirm|end)$/.exec(bare);
  if (!m) return a;
  const broker = m[1] as Broker;
  const live = !!m[2];
  switch (m[3]) {
    case "ticket":
      return method === "GET" ? fillView(broker, a) : a;
    case "preview":
      return fillPreview(broker, live, a, asked);
    case "arm":
      return fillArm(broker, a);
    case "send":
    case "confirm":
      return fillSend(broker, live, a);
    default:
      return fillEnd(a);
  }
}

/** A quote as /api/schwab/quote gives it, where a test leaves a field out: for the symbol asked, real-time and just now. */
export function fillQuote(a: any, path: string): any {
  if (!a || typeof a !== "object" || a.problem || a.error) return a;
  const sym = new URL(path, "http://x").searchParams.get("symbol") ?? "";
  return { realtime: true, age_s: 0, symbol: sym.toUpperCase(), ...a };
}
