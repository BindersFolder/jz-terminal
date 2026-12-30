import { detectInstrumentKind, getServerPhase, toAlpacaCryptoSymbol, toWebullCryptoSymbol, workingOrderSessionForPhase } from "./tradinghours";

export type StageBroker = "webull" | "alpaca" | "schwab" | "ibkr";

export interface StageWant {
  symbol: string;
  side: "BUY" | "SELL";
  qty: number;
  type: string;
  limitPrice?: number | null;
  tif?: "DAY" | "GTC";
  /** Left out, the ticket keeps the session it shows. */
  session?: Hours;
}

export interface StageAnswer {
  ok: boolean;
  words: string;
  /** Refused only because it is meant for another ticket than this one. */
  elsewhere?: boolean;
  /** False when the Preview asked for with it could not be started. */
  previewed?: false;
}

/** Of several open tickets' answers: the one that took it, else the one it was meant for. */
export const answerOf = (all: StageAnswer[] | undefined): StageAnswer | null => all?.find((r) => r.ok) ?? all?.find((r) => !r.elsewhere) ?? all?.[0] ?? null;

/** The ticket an order or a position belongs to; `account` is an Accounts card's key. */
export interface TicketTarget {
  broker: string;
  live: boolean;
  account?: string | null;
  /** IBKR's mode is not read yet: live says nothing. */
  unread?: boolean;
}

export type Hours = "regular" | "extended" | "overnight";

export const ORDER_ENTRY_STAGE_EVENT = "station:orderentry-stage";

export interface OrderEntryStageDetail {
  symbol: string;
  side: "BUY" | "SELL";
  qty: number;
  orderType: "limit" | "market" | "stop" | "trail";
  limitPrice: number | null;
  stopPrice: number | null;
  tif?: "DAY" | "GTC";
  /** Left out, the ticket keeps the session it shows. */
  session?: Hours;
  runPreview: boolean;
  /** Only checks whether the ticket can take it: nothing is put in. */
  dry?: boolean;
  /** The ticket it must go in. */
  target?: TicketTarget;
  /** Quick Trade puts its answer here before the dispatch returns. */
  results?: StageAnswer[];
}

/** Asks the open ticket to take, or with dry only to check, one order; null with no ticket open. */
export function askTicket(d: Omit<OrderEntryStageDetail, "results">): StageAnswer | null {
  const detail: OrderEntryStageDetail = { ...d };
  window.dispatchEvent(new CustomEvent<OrderEntryStageDetail>(ORDER_ENTRY_STAGE_EVENT, { detail }));
  return answerOf(detail.results);
}
export const NO_TICKET = "Quick Trade is not open: open the TRADE panel first.";

export const NOTHING_STAGED = "Nothing was put in the ticket.";

const NAMES: Record<string, string> = { webull: "Webull", alpaca: "Alpaca", schwab: "Schwab", ibkr: "IBKR", moomoo: "Moomoo" };

export function ticketWords(broker: string, live: boolean | null): string {
  const name = NAMES[broker] ?? broker;
  return (broker === "webull" || broker === "alpaca") && live !== null ? `${name} ${live ? "LIVE" : "PAPER"}` : name;
}

/** What each open Quick Trade shows, the one opened or used last at the end. */
const shownBy = new Map<object, TicketTarget>();
/** Each open ticket's stock, and the ticket a person tapped or typed in last. */
const stockOf = new Map<object, () => string>();
let touched: object | null = null;
/** Said once by a ticket that opens; what it returns is called when it closes. */
export function ticketStock(owner: object, symbol: () => string): () => void {
  stockOf.set(owner, symbol);
  return () => {
    stockOf.delete(owner);
    if (touched === owner) touched = null;
  };
}
/** The ticket tapped or typed in last, or null with none touched yet. */
export const touchedTicket = (): object | null => touched;
export const TICKET_NOW_EVENT = "station:ticket-now";
export function setTicketNow(owner: object, t: TicketTarget | null) {
  if (JSON.stringify(t) === JSON.stringify(shownBy.get(owner) ?? null)) return;
  // A read that changes it leaves its place: only opening or using a ticket makes it the one in use.
  if (t) shownBy.set(owner, t);
  else shownBy.delete(owner);
  if (typeof window !== "undefined") window.dispatchEvent(new CustomEvent(TICKET_NOW_EVENT));
}
/** The ticket in use, or null with none open. */
export const ticketNow = (): TicketTarget | null => [...shownBy.values()].pop() ?? null;
/** Whether this is the one ticket to answer: the last used of those on that broker, mode and account, else the one in use. */
export function isTicketNow(owner: object, at?: TicketTarget | null, symbol?: string): boolean {
  const open = [...shownBy];
  const same = at ? open.filter(([, t]) => t.broker === at.broker.toLowerCase() && t.live === at.live) : [];
  const own = same.filter(([, t]) => t.account === at?.account);
  const answer = [own, same, open].find((x) => x.length) ?? [];
  // Of several, the one on that stock.
  const on = symbol ? answer.filter(([o]) => plain(stockOf.get(o)?.() ?? "") === plain(symbol)) : [];
  return (on.length ? on : answer).at(-1)?.[0] === owner;
}
/** A ticket a person taps or types in is the one in use. */
export function useTicket(owner: object) {
  const t = shownBy.get(owner);
  touched = owner;
  if (!t || isTicketNow(owner)) return;
  shownBy.delete(owner);
  shownBy.set(owner, t);
  window.dispatchEvent(new CustomEvent(TICKET_NOW_EVENT));
}

const isCoin = (symbol: string) => detectInstrumentKind(symbol) === "crypto";
const plain = (s: string) => s.trim().toUpperCase().replace(/[\s/-]+/g, "");
const trimmed = (v: number, places: number) => v.toFixed(places).replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "");

export function priceText(symbol: string, price: number): string {
  if (isCoin(symbol)) return trimmed(price, 9);
  return price.toFixed(price >= 1 ? 2 : 4);
}
/** A coin's price at 4 digits: enough for the cheapest, and within the steps a broker takes. */
export const coinPrice = (px: number): number => (px > 0 ? Number(px.toFixed(Math.min(9, Math.max(2, 3 + Math.ceil(-Math.log10(px)))))) : 0);
export const qtyText = (qty: number) => trimmed(qty, 9);

type Field = HTMLInputElement | HTMLSelectElement;
const field = (form: HTMLFormElement, name: string) => form.elements.namedItem(name) as Field | null;
const sizeField = (form: HTMLFormElement) => field(form, "quantity") ?? field(form, "qty") ?? field(form, "shares");
const limitField = (form: HTMLFormElement) => field(form, "limit_price") ?? field(form, "limit");
const optionOf = (sel: Field | null, value: string) =>
  sel instanceof HTMLSelectElement ? [...sel.options].find((o) => o.value.toLowerCase() === value && !o.disabled) : undefined;

export function ticketSize(form: HTMLFormElement): number {
  const n = Number(sizeField(form)?.value ?? "");
  return Number.isFinite(n) && n > 0 ? n : 0;
}
export const ticketLimit = (form: HTMLFormElement): number => Number(limitField(form)?.value ?? "") || 0;
export const ticketType = (form: HTMLFormElement): string => String(field(form, "order_type")?.value ?? "limit").toLowerCase();

function put(el: Field, value: string) {
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}

function pickOption(form: HTMLFormElement, name: string, value: string, always = false) {
  const sel = field(form, name);
  const o = optionOf(sel, value);
  if (!sel || !o || (sel.value === o.value && !always)) return;
  sel.value = o.value;
  sel.dispatchEvent(new Event("change", { bubbles: true }));
}

export function setTicketSymbol(form: HTMLFormElement, broker: StageBroker, symbol: string) {
  const el = field(form, "symbol");
  if (!el) return;
  let next = symbol;
  if (broker === "webull" || broker === "alpaca") {
    const coin = isCoin(symbol);
    if ((form.dataset.asset === "crypto") !== coin) form.querySelector<HTMLButtonElement>(`button[data-asset="${coin ? "crypto" : "stock"}"]`)?.click();
    if (coin) next = broker === "webull" ? toWebullCryptoSymbol(symbol) : toAlpacaCryptoSymbol(symbol);
  }
  put(el, next);
}

export function setTicketSide(form: HTMLFormElement, side: "BUY" | "SELL") {
  const hit = [...form.querySelectorAll<HTMLInputElement>('input[name="side"]')].find((r) => r.value.toUpperCase() === side);
  if (!hit || hit.checked) return;
  hit.click();
  if (!hit.checked) {
    hit.checked = true;
    hit.dispatchEvent(new Event("change", { bubbles: true }));
  }
}

const staysBy = new WeakMap<HTMLFormElement, () => boolean>();
/** A ticket that empties a size set before its account is read says here whether one set now stays. */
export const sizeStays = (form: HTMLFormElement, now: () => boolean) => void staysBy.set(form, now);

/** The session a stock order goes in: its own, else the one the ticket shows, or will show once it leaves coins. */
function hoursFor(form: HTMLFormElement, w: StageWant): Hours {
  const onCoins = form.dataset.asset === "crypto";
  const s = w.session ?? (onCoins ? workingOrderSessionForPhase(getServerPhase()) : field(form, "session")?.value);
  return s === "extended" || s === "overnight" ? s : "regular";
}

const OPTION_HELD = "The Schwab ticket holds an option contract now.";
const holdsOption = (form: HTMLFormElement) => (form.querySelector(".sw-sym") as HTMLElement | null)?.hidden === true;

/** The symbol the limit in the box was set for. */
export const limitSymbol = (form: HTMLFormElement): string => limitField(form)?.dataset.for ?? "";
export function limitIsFor(form: HTMLFormElement, symbol = ticketSymbol(form)) {
  const box = limitField(form);
  if (box) box.dataset.for = symbol;
}

/** Empties a limit set for the symbol before. Told to the form, not the box: nobody typed, so Track price stays as it was. */
export function clearTicketLimit(form: HTMLFormElement) {
  const box = limitField(form);
  if (!box?.value) return;
  box.value = "";
  form.dispatchEvent(new Event("input", { bubbles: true }));
}

export function clearTicketSize(form: HTMLFormElement) {
  const box = sizeField(form);
  if (box?.value) put(box, "");
}

/** The symbol a ticket's form shows: another than its panel's while a draft fills it. */
export const ticketSymbol = (form: HTMLFormElement): string => String(field(form, "symbol")?.value ?? "").trim().toUpperCase();

/** Puts a clicked price in the limit box, or changes nothing and says why. */
export function setTicketPrice(form: HTMLFormElement, price: number, of?: string): string | null {
  const symbol = ticketSymbol(form);
  if (holdsOption(form)) return `${OPTION_HELD} The price ${priceText(symbol, price)} was not used.`;
  if (of && plain(of) !== plain(symbol)) return `The ticket is on ${symbol || "no symbol"}, not ${of.toUpperCase()}: the price ${priceText(of, price)} was not used.`;
  const type = field(form, "order_type");
  const box = limitField(form);
  const typeStays = type instanceof HTMLSelectElement && type.disabled && type.value.toLowerCase() !== "limit";
  if (!box || !optionOf(type, "limit") || typeStays) {
    const why = form.dataset.unit === "dollars" ? "A size in dollars goes at MARKET only" : "This ticket takes no limit price now";
    return `${why}: the price ${priceText(symbol, price)} was not used.`;
  }
  pickOption(form, "order_type", "limit");
  put(box, priceText(symbol, price));
  return null;
}

/** Why this ticket cannot take exactly this order, or null. Reads the form, changes nothing. */
export function stageProblem(form: HTMLFormElement, broker: StageBroker, live: boolean, w: StageWant): string | null {
  const name = ticketWords(broker, live);
  const coin = isCoin(w.symbol);
  const px = Number(w.limitPrice ?? 0);
  if (!w.symbol.trim()) return "No symbol was given.";
  if (!(w.qty > 0) || !Number.isFinite(w.qty)) return "Type a size first.";
  if (detectInstrumentKind(w.symbol) === "option") return "Quick Trade takes no option contracts from here.";
  if (w.type !== "limit" && w.type !== "market" && !(broker === "ibkr" && w.type === "moo")) return `${name} takes no stop or trailing order from here yet.`;
  if (w.type === "limit" && !(px > 0 && Number.isFinite(px))) return "Type a limit price first.";
  if (coin && broker !== "webull" && broker !== "alpaca") return `The ${name} ticket takes no coins.`;
  if (holdsOption(form)) return OPTION_HELD;
  // Webull's coins are another account: its ticket empties the size when it reads that one.
  if (broker === "webull" && (form.dataset.asset === "crypto") !== coin) return `The Webull ticket is on ${coin ? "stocks" : "coins"}: tap ${coin ? "CRYPTO" : "STOCK"} in it first.`;
  if (w.tif === "GTC" && !coin && !optionOf(field(form, "duration"), "gtc")) return `The ${name} ticket sends DAY orders only, not GTC.`;
  if (!coin && hoursFor(form, w) !== "regular") {
    if (w.session && !optionOf(field(form, "session"), w.session)) return `The ${name} ticket sends regular hours only, not ${w.session}.`;
    if (w.type === "market") return "Outside regular hours only a limit order works, not MARKET.";
  }
  if (staysBy.get(form)?.() === false) return `The ${name} ticket has not read its account yet: try again in a moment.`;
  const whole = Number.isInteger(w.qty);
  if (!coin && !whole && (broker === "webull" || broker === "alpaca") && w.type === "limit") return `${name} takes part of a share at MARKET only: use whole shares first.`;
  if (!coin && !whole && broker === "webull" && w.qty > 1) return "Webull takes part of a share only up to 1 share: use whole shares first.";
  if (broker === "schwab" && w.type === "limit" && !whole) return "Schwab takes part of a share at MARKET only: pick MARKET, or whole shares.";
  if (broker === "ibkr" && w.type === "market") return "The IBKR ticket has no market order for the day: use a limit.";
  if (broker === "ibkr" && !whole) return "IBKR takes whole shares only.";
  return null;
}

export function orderWords(w: StageWant): string {
  const how = w.type === "limit" ? `LMT ${priceText(w.symbol, Number(w.limitPrice))}` : w.type === "moo" ? "MARKET ON OPEN" : "MARKET";
  return `${w.side} ${qtyText(w.qty)} ${w.symbol.trim().toUpperCase()} ${how}${w.tif === "GTC" ? " GTC" : ""}${w.session && w.session !== "regular" && !isCoin(w.symbol) ? `, ${w.session} hours` : ""}`;
}

/** What the ticket shows that is not what was asked. */
function notTaken(form: HTMLFormElement, w: StageWant): string | null {
  const side = (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value.toUpperCase();
  if (plain(String(field(form, "symbol")?.value ?? "")) !== plain(w.symbol)) return "symbol";
  if (side !== w.side) return "side";
  if (form.dataset.unit !== undefined && form.dataset.unit !== "shares") return "size unit";
  if (ticketType(form) !== w.type) return "order type";
  if (sizeField(form)?.value !== qtyText(w.qty)) return "size";
  if (w.type === "limit" && limitField(form)?.value !== priceText(w.symbol, Number(w.limitPrice))) return "limit price";
  const session = field(form, "session");
  if (session && w.session && !isCoin(w.symbol) && session.value !== w.session) return "session";
  const tif = field(form, "duration");
  if (tif && w.tif && tif.value !== w.tif) return "time in force";
  return null;
}

/** Puts exactly this order in the ticket, or changes nothing and says why. Never previews, never sends. */
export function stageOrder(form: HTMLFormElement, broker: StageBroker, live: boolean, w: StageWant): StageAnswer {
  const no = stageProblem(form, broker, live, w);
  if (no) return { ok: false, words: `${no} ${NOTHING_STAGED}` };
  setTicketSymbol(form, broker, w.symbol);
  setTicketSide(form, w.side);
  // The session first: outside regular hours a ticket locks its type, and picking one can change its size unit. Always told, so the ticket's own clock leaves it as picked.
  if (w.session && !isCoin(w.symbol)) pickOption(form, "session", w.session, true);
  if (form.dataset.unit !== "shares") form.querySelector<HTMLButtonElement>('button[data-unit="shares"]')?.click();
  const size = sizeField(form)!;
  // Schwab locks the type to MARKET while the box holds part of a share.
  if (broker === "schwab") put(size, qtyText(w.qty));
  pickOption(form, "order_type", w.type);
  if (w.type === "limit") put(limitField(form)!, priceText(w.symbol, Number(w.limitPrice)));
  put(size, qtyText(w.qty));
  if (w.tif) pickOption(form, "duration", w.tif.toLowerCase());
  const off = notTaken(form, w);
  if (off) {
    put(size, "");
    return { ok: false, words: `The ticket did not take the ${off} as asked, so its size was emptied: check it before Preview.` };
  }
  // Left as it was, a GTC is said.
  return { ok: true, words: orderWords(field(form, "duration")?.value === "GTC" ? { ...w, tif: "GTC" } : w) };
}

/** A size cut, never rounded, to a number of places. */
export function cutQty(text: string, places: number): string {
  const m = /^(\d+)(?:\.(\d*))?$/.exec(text.trim());
  if (!m) return "";
  const frac = (m[2] ?? "").slice(0, places).replace(/0+$/, "");
  const whole = m[1].replace(/^0+(?=\d)/, "");
  return frac ? `${whole}.${frac}` : whole;
}

export const PART_STAYS = (left: string) => `${left} share stays: it can only be sold in regular hours.`;
export const PART_WAITS = (left: string) => `${left} share can't be sold now: outside regular hours only whole shares sell.`;
export const PART_MARKET = "Part of a share sells at MARKET only.";

/** An Alpaca stock sale as Alpaca takes it, and what that changed, in words: never more than is free (null: not known), part of a share only at MARKET in regular hours, whole shares at a limit outside them. No want: nothing can be sold now. */
export function exitWant(form: HTMLFormElement, broker: StageBroker, w: StageWant, free: number | null = null): { want: StageWant | null; says: string } {
  if (broker !== "alpaca" || w.side !== "SELL" || isCoin(w.symbol) || !(w.qty > 0) || !Number.isFinite(w.qty)) return { want: w, says: "" };
  if (free === 0) return { want: null, says: `All your ${w.symbol} is in a sale already working: cancel that one first.` };
  const over = free !== null && free < w.qty;
  const text = cutQty((over ? free! : w.qty).toFixed(12), 9);
  const [whole, part] = text.split(".");
  const says = over ? [`Only ${text} free to sell.`] : [];
  const inRegular = hoursFor(form, w) === "regular";
  if (part && inRegular) {
    if (w.type !== "market") says.push(PART_MARKET);
    return { want: { ...w, qty: Number(text), type: "market", limitPrice: null }, says: says.join(" ") };
  }
  if (part && whole === "0") return { want: null, says: PART_WAITS(text) };
  if (part) says.push(PART_STAYS(`0.${part}`));
  return { want: { ...w, qty: Number(whole), type: inRegular ? w.type : "limit" }, says: says.join(" ") };
}

/** A stop or target's exit: at MARKET at Alpaca LIVE, so that it fills; exitWant puts it back at its limit outside regular hours. */
export const ruleWant = (broker: StageBroker, live: boolean, w: StageWant): StageWant => (broker === "alpaca" && live && w.side === "SELL" && !isCoin(w.symbol) ? { ...w, type: "market" } : w);

/** Setup's forms wear the same class as a ticket's. */
export const isOrderForm = (form: HTMLFormElement) => !!(field(form, "symbol") && field(form, "order_type") && sizeField(form) && limitField(form));

/** A ticket page's own form, read for its broker and mode. */
export function formTicket(form: HTMLFormElement): { broker: StageBroker; live: boolean } {
  const c = form.classList;
  const broker: StageBroker = c.contains("wb-form") ? "webull" : c.contains("ap-form") ? "alpaca" : c.contains("sw-form") ? "schwab" : "ibkr";
  return { broker, live: broker === "schwab" || form.dataset.mode === "live" };
}

export function clickPreview(form: HTMLFormElement): boolean {
  const b = [...form.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")].find((x) => x.textContent?.trim().toLowerCase() === "preview");
  b?.click();
  return b !== undefined;
}
