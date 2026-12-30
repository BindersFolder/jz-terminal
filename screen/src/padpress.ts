import { errorOf, type Reply } from "./api";
import { freeze, orderNotice, sendAnswer, askedWords, onPage, type HeldReq, type OrderBroker, type Owner } from "./orderreq";
import type { ExitPlan } from "./exitapi";
import { getServerPhase, workingOrderSessionForPhase } from "./tradinghours";
import { h, note } from "./ui";

/** What one pad key asks for: a share of the buying power or of the shares held, or a number of shares. */
export interface PadPress {
  side: "buy" | "sell";
  percent?: number;
  qty?: number;
  /** Dollars a buy goes over the last price. */
  over?: number;
}

export const NOTHING_SENT = "Nothing was sent.";
export const PAD_NO_TICKET = `Click the ticket you want first. ${NOTHING_SENT}`;
export const PAD_BROKERS = `The Buy and Sell keys work on Webull and Alpaca tickets. ${NOTHING_SENT}`;
export const PAD_GONE = `The ticket is closed. ${NOTHING_SENT}`;
export const PAD_CHANGED = `The ticket changed. ${NOTHING_SENT}`;

const takers = new WeakMap<Element, (p: PadPress) => void>();

/** Said by a ticket whose form takes the pad keys. */
export const takesPad = (form: Element, take: (p: PadPress) => void) => void takers.set(form, take);

let aim: Element | "none" | null = null;
const ofOne = (t: Element, el: Element) => t === el || el.contains(t) || t.contains(el);

/** With several tickets open: the one the keys go to, marked; "none" after a tap on a stock that has no ticket. */
export function aimPad(at: Element | "none") {
  aim = at;
  const tickets = [...document.querySelectorAll(".qt-compact")];
  for (const t of tickets) t.classList.toggle("pad-aim", tickets.length > 1 && at !== "none" && ofOne(t, at));
}

/** The ticket the keys go to of the several open: undefined with none tapped yet, or one that is gone. */
export function aimedPad(tickets: Element[]): Element | null | undefined {
  if (aim === "none") return null;
  const at = aim;
  return at ? tickets.find((t) => ofOne(t, at)) : undefined;
}

/** One press, for the ticket in use: it goes at once, or a line says why not. */
export function padPress(root: Element | null, p: PadPress): void {
  if (!root) return void orderNotice("Pad key:", note(PAD_NO_TICKET, "warn"));
  const form = [root, ...root.querySelectorAll("form")].find((f) => takers.has(f));
  if (!form) return void orderNotice("Pad key:", note(PAD_BROKERS, "warn"));
  takers.get(form)!(p);
}

export interface PadTicket {
  broker: OrderBroker;
  live: boolean;
  api: string;
  who: string;
  own: Owner;
  sym: HTMLInputElement;
  /** The stock the ticket is on: what is still being typed is not it yet. */
  symbol: () => string;
  coin: () => boolean;
  account: () => { id: string; where: string } | null;
  /** The page's quote for this stock while it is of now, or null: used where the server hears no price. */
  quote: () => any;
  /** Asks every source once more, where neither had a price. */
  readQuote: () => Promise<any>;
  /** The stop and target a buy takes with it, or why it may not go with them. */
  exit: (p: PadPress) => { plan: ExitPlan | null; why: string | null };
  /** Ends a Preview held here, if any: its ref, which the server ends before it counts the shares. */
  endHeld: () => string | null;
  mounted: () => boolean;
  show: (...nodes: HTMLElement[]) => void;
  sendLine: (s: ReturnType<typeof sendAnswer>) => HTMLElement;
  sent: (p: PadPress) => void;
  reread: () => void;
}

const pos = (x: unknown): number | null => (Number.isFinite(Number(x)) && Number(x) > 0 ? Number(x) : null);

/** The page's own limit, worked out as the server does (press_price): a buy a little over the last trade, a sale at the bid. */
export function padLimit(q: any, p: PadPress): string | null {
  if (!q) return null;
  const [bid, ask, last] = [pos(q.bid), pos(q.ask), pos(q.last)];
  let base: number;
  if (p.side === "buy") {
    const from = last ?? ask;
    if (from === null) return null;
    base = Math.min(Math.max(from, bid ?? 0), ask ?? Infinity) + (p.over ?? 0);
  } else {
    const from = bid ?? last;
    if (from === null) return null;
    base = Math.max(from, (last ?? 0) * 0.9);
  }
  const places = base >= 1 ? 2 : 4;
  const k = 10 ** places;
  const whole = p.side === "buy" ? Math.ceil(base * k - 1e-6) : Math.floor(base * k + 1e-6);
  return whole > 0 ? (whole / k).toFixed(places) : null;
}

/** The answer of a press: a Send's, with the order it went as. */
function pressAnswer(r: Reply, t: PadTicket): { s: ReturnType<typeof sendAnswer>; order: string | null } {
  if (errorOf(r) !== null || !r.data || typeof r.data !== "object" || Array.isArray(r.data)) return { s: sendAnswer(r, t.broker, t.live), order: null };
  const { order, ...data } = r.data as Record<string, unknown>;
  return { s: sendAnswer({ ...r, data }, t.broker, t.live), order: typeof order === "string" && order.trim() ? order : null };
}

/** The server found no price for a press that brought none. */
const noPrice = (r: Reply) => r.data?.not_sent === true && String(errorOf(r) ?? "").startsWith("No live price for ");

/**
 * Makes a ticket take the pad keys: one press is the whole order, checked and sent by the server in one request. Each goes the
 * moment it is pressed, whatever is still on its way: the server takes them in turn, each on what the one before it left.
 */
export function padTicket(t: PadTicket): (p: PadPress) => Promise<void> {
  // The lines of the presses that ran together, shown under each other on the ticket.
  let lines: HTMLElement[] = [];
  let going = 0;
  return async (p) => {
    const no = (why: string) => {
      const line = note(why.includes(NOTHING_SENT) ? why : `${why} ${NOTHING_SENT}`, "warn");
      if (going === 0 && t.mounted() && onPage(t.sym.form)) t.show(line);
      else orderNotice(`${t.who}:`, line);
    };
    const symbol = t.symbol();
    if (!symbol) return no("No stock is on this ticket.");
    if (t.coin()) return no("The Buy and Sell keys are for stocks.");
    if (t.sym.value.trim().toUpperCase() !== symbol) return no(`The ticket is still on ${symbol}: press Enter in its Symbol box first.`);
    const at = t.account();
    if (!at) return no("The account is not read yet.");
    const { plan, why } = p.side === "buy" ? t.exit(p) : { plan: null, why: null };
    if (why !== null) return no(why);
    const ends = t.endHeld();
    const session = workingOrderSessionForPhase(getServerPhase());
    let asked = "";
    const press = (limit: string | null): Promise<Reply> | null => {
      const req = {
        gen: t.own.now,
        api: t.api,
        broker: t.broker,
        live: t.live,
        account: at.id,
        where: at.where,
        who: t.who,
        body: freeze({
          symbol,
          side: p.side,
          ...(p.percent !== undefined ? { percent: String(p.percent) } : { qty: String(p.qty) }),
          ...(p.side === "buy" && p.over ? { over: p.over } : {}),
          ...(limit !== null ? { limit_price: limit } : {}),
          ...(session === "regular" ? {} : { session }),
          ...(t.broker === "alpaca" ? { account_key: at.id } : { account_id: at.id }),
          ...(plan ? { exit: plan } : {}),
          ...(ends ? { ends } : {}),
          // A browser may send one request twice: the server takes each name once.
          press_id: `${Date.now()}-${Math.random()}`,
        }),
      };
      asked = askedWords({ ...req, body: { ...req.body, order_type: "limit" } }).replace(", MARKET,", ",");
      const held: HeldReq = freeze({ ...req, ref: "", words: asked, until: 0 });
      return t.own.press(held, t.mounted)?.finally(() => t.own.settled(held)) ?? null;
    };
    const same = () => t.mounted() && t.symbol() === symbol && !t.coin() && t.account()?.id === at.id;
    const limit = padLimit(t.quote(), p);
    const posting = press(limit);
    if (!posting) {
      const off = t.own.why();
      return no(off === "gone" ? PAD_GONE : (off ?? PAD_CHANGED));
    }
    if (going++ === 0) lines = [];
    const line = h("div", {}, note("Sending…"));
    lines.push(line);
    t.show(...lines);
    let r: Reply;
    try {
      r = await posting;
      if (limit === null && noPrice(r)) {
        const found = padLimit(await t.readQuote(), p);
        const again = found !== null && same() ? press(found) : null;
        if (again) r = await again;
      }
    } finally {
      going--;
    }
    const { s, order } = pressAnswer(r, t);
    const words = order ? `${order} · account ${at.where}` : asked;
    const here = same() && onPage(line);
    if (here) line.replaceChildren(h("p", { class: "small" }, words), t.sendLine(s));
    if (!here || s.kind === "unclear") orderNotice(`${t.who} · ${words}:`, t.sendLine(s));
    if (s.kind === "sent") t.sent(p);
    t.reread();
  };
}
