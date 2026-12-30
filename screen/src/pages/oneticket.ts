import { get, getWithin, errorOf, READ_MS } from "../api";
import { h, clear, note, num, hint } from "../ui";
import { modeSwitch } from "../live";
import { NO_MODE, NO_PREVIEW_MODE, limitUnits, moneyWords, previewMode, stepBusy, workingOrderWords, type Ticket, type TicketControl } from "../ibkrticket";
import { CancelCells, asWorkingOrder, ownCancelAsk } from "../cancelcells";
import { optionBusy, optionTicketPage } from "../optionticket";
import { hoursWords, typeLine } from "../typeline";
import { ticket, TICKET_HELP } from "./ticket";
import { quantityUnits, sameSymbol, schwabBusy, schwabTicketPage } from "./schwabticket";
import { alpacaBusy, alpacaTicketPage, quickSizesFor, type AlpacaMode } from "./alpacaticket";
import { webullBusy, webullTicketPage, type WebullMode } from "./webullticket";
import { webullName } from "../webullname";
import { accountWords } from "../ticketguard";
import { brokerGone, loadShown, onShown, shownNow, viewHidden, type Shown } from "../acctshown";
import { onAccounts, type Acct } from "../money";
import { switchAnswer, switchRead } from "../orderreq";
import { getLastTradingBroker, getSavedModeForBroker, setActiveBroker, setSavedModeForBroker } from "../activeBroker";
import { detectInstrumentKind } from "../tradinghours";
import { linkControl, linkParam, setParams, symbolParam } from "../windows";
import { haltNote, ofTicket, ticketBuy } from "../haltlines";
import { haltBadge } from "../halts";

export type Broker = "ibkr" | "schwab" | "kalshi" | "alpaca" | "webull";

/** In the account strip's order. */
export const BROKERS: { id: Broker; name: string }[] = [
  { id: "webull", name: "WEBULL" },
  { id: "alpaca", name: "ALPACA" },
  { id: "schwab", name: "SCHWAB" },
  { id: "ibkr", name: "IBKR" },
  { id: "kalshi", name: "KALSHI" },
];
export const COMING_BROKERS: string[] = [];
export const ALPACA_GREY = "ALPACA · switch on in Setup";
export const WEBULL_GREY = "WEBULL · switch on in Setup";

const SHOWN_NAME: Partial<Record<Broker, string>> = { schwab: "Schwab", kalshi: "Kalshi", alpaca: "Alpaca", webull: "Webull" };

/** A broker hidden on Setup, itself or by all its accounts, has no tab, unless it is the one open. */
export function brokerTab(s: Shown, id: Broker, open: Broker, accts: Acct[] | null): boolean {
  const name = SHOWN_NAME[id];
  return id === open || !name || !brokerGone(s, name, accts);
}

// Default to last used trading broker (Webull initially); crypto prefers Webull/Alpaca; Alpaca and Webull open on the mode used last.
export function brokerOf(q: URLSearchParams): Broker {
  const b = q.get("broker");
  if (b === "ibkr" || b === "schwab" || b === "kalshi" || b === "alpaca" || b === "webull") return b;
  const last = getLastTradingBroker();
  if (q.get("asset") === "crypto" || detectInstrumentKind(q.get("symbol") ?? "") === "crypto") {
    return last === "webull" || last === "alpaca" ? last : "alpaca";
  }
  return last;
}

export function oldTicketPath(path: string, search: string): string | null {
  const rest = search.replace(/^\?/, "");
  const head = path === "/schwab-ticket" ? "broker=schwab" : path === "/option-ticket" ? "broker=ibkr&tab=option" : null;
  return head ? `/ticket?${head}${rest ? `&${rest}` : ""}` : null;
}

export interface Mode {
  state: "reading" | "known" | "unknown";
  live?: boolean;
  word?: string;
  src?: string;
  why?: string;
}

export function bandWords(name: string, m: Mode): string {
  if (m.state === "reading") return `${name} · …`;
  if (m.state === "unknown") return `${name} · mode unknown`;
  return m.live ? `${name} · LIVE · REAL MONEY` : `${name} · ${m.word}`;
}

export const MODE_UNKNOWN = "Mode unknown: no Send until the mode is read. Preview again.";

export const FLIP_STARTED = "A mode change started: preview again.";

export function modeHeld(p: any, m: Mode): string | null {
  if (m.state !== "known") return MODE_UNKNOWN;
  const pm = previewMode(p);
  if (!pm) return NO_PREVIEW_MODE;
  if (pm !== (m.live ? "live" : "paper")) return `This ticket read ${m.word} but the Preview ran in ${pm.toUpperCase()}: preview again.`;
  return null;
}

export function meModeOf(r: { status: number; data: any }): Mode {
  const err = errorOf(r);
  const m = err ? undefined : r.data?.modes?.me;
  if (m?.mode === "live") return { state: "known", live: true, word: "LIVE", src: m.src };
  if (m?.mode === "paper") return { state: "known", live: false, word: "PAPER", src: m.src };
  return { state: "unknown", why: err ?? "the me book's mode was not in the answer" };
}

export function kalshiModeOf(r: { status: number; data: any }): Mode {
  const err = errorOf(r);
  const s = err ? undefined : r.data?.site;
  if (s === "live") return { state: "known", live: true, word: "LIVE", src: r.data.src };
  if (s === "demo") return { state: "known", live: false, word: "DEMO", src: r.data.src };
  return { state: "unknown", why: err ?? "the site in use was not in the answer" };
}

const SCHWAB_MODE: Mode = { state: "known", live: true, word: "LIVE", src: "Schwab has no paper account: every Schwab order is real money" };

const fixedMode = (b: Broker): Mode => (b === "schwab" ? SCHWAB_MODE : { state: "reading" });

export function alpacaModeOf(sel: AlpacaMode, r: { status: number; data: any }, who = "Alpaca"): Mode {
  const err = errorOf(r);
  if (err) return { state: "unknown", why: err };
  if (typeof r.data?.on !== "boolean") return { state: "unknown", why: `${who}'s switch was not in the answer` };
  return sel === "live" ? { state: "known", live: true, word: "LIVE", src: r.data.src } : { state: "known", live: false, word: "PAPER", src: r.data.src };
}

const KALSHI_HERE = "Kalshi's ticket is on its page.";
const KALSHI_WHY = "Market search, live prices and watched stops live on the Kalshi page.";

const EXPLAIN =
  "Red band = real money. Mode is read from the server (Send stays off if unknown). Alpaca and Webull open on the mode used last.";

const busyNow = () => stepBusy() || optionBusy() || schwabBusy() || alpacaBusy() || webullBusy();

export const QUICK_SHARES = [10, 50, 100, 500];
export const QUICK_DOLLARS = [50, 100, 500, 1000];
export const QUICK_CONTRACTS = [1, 2, 5, 10];

function fillBox(input: HTMLInputElement, v: number) {
  input.value = String(v);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

export function quickSizes(values: number[], input: HTMLInputElement, dollars = false, label = dollars ? "Quick dollars" : "Quick shares"): HTMLElement {
  return h(
    "span",
    { class: "ot-quick", role: "group", "aria-label": label },
    ...values.map((v) => h("button", { type: "button", class: "mini", onclick: () => fillBox(input, v) }, dollars ? `$${v}` : String(v))),
  );
}

export interface EstLine {
  label: string;
  value: string;
  src: string;
  cls?: string;
}

export function drawEstimate(box: HTMLElement, lines: EstLine[]) {
  box.hidden = !lines.length;
  const one = (l: EstLine) => {
    const value = num(l.value, l.src, l.cls);
    const acct = l.label === "Account";
    // Its name can be cut where there is little room.
    if (acct) value.title = `${l.value}, from ${l.src}`;
    return h("div", { class: acct ? "field ot-acct" : "field" }, h("span", { class: "label" }, l.label), value);
  };
  clear(box, ...lines.map(one));
}

/** The lines about the account, not the order. */
const ACCOUNT_LINES = new Set(["Account", "Buying power", "Buy cap"]);
/** Where a page keeps a place for them; none: they stay with the order's own. */
type AccountTop = () => HTMLElement | null;

const noCents = (l: EstLine): EstLine => ({ ...l, value: l.value.replace(/\.\d\d$/, "") });

/** Draws a form's lines: under the form, or in the order column what it comes to beside the type and the rest behind its "⋯". */
function estimates(form: HTMLFormElement, place?: AccountTop): (lines: EstLine[]) => void {
  const short = form.querySelector<HTMLElement>(".tl-est");
  const est = form.querySelector<HTMLElement>(".tl-rest") ?? h("div", { class: "ot-est", "aria-live": "polite" });
  if (!short) form.after(est);
  return (lines) => {
    const at = place?.() ?? null;
    const own = at ? lines.filter((l) => !ACCOUNT_LINES.has(l.label)) : lines;
    // An account that is as it should be says nothing of itself there.
    if (at) drawEstimate(at, lines.filter((l) => ACCOUNT_LINES.has(l.label) && (l.label !== "Account" || l.cls === "warn")).map(noCents));
    const amount = short && own.find((l) => l.label === "Est. amount");
    if (short) clear(short, ...(amount ? ["≈ ", num(amount.value.replace("about ", ""), amount.src)] : []));
    drawEstimate(est, amount ? own.filter((l) => l !== amount) : own);
  };
}

const cents = (dollars: number) => moneyWords(Math.round(dollars * 100));
const rowOf = (form: HTMLFormElement, name: string) => (form.elements.namedItem(name) as HTMLInputElement | null)?.closest("label") as HTMLElement | null;

/** `notes` is the order column's: its form then has the order of the other brokers' there. */
export function dressIbkr(form: HTMLFormElement, preview: () => { p: any; t: Ticket } | null, fresh: () => boolean = () => true, notes?: HTMLElement): () => void {
  form.noValidate = true;
  form.querySelector('.seg[aria-label="Side"]')?.classList.add("ot-sides");
  rowOf(form, "symbol")!.classList.add("sym-row");
  const shares = form.elements.namedItem("shares") as HTMLInputElement;
  const dollars = form.elements.namedItem("dollars") as HTMLInputElement;
  const sharesRow = rowOf(form, "shares")!;
  const dollarsRow = rowOf(form, "dollars")!;
  const quick = h("span", {});
  const unitBtn = (u: "shares" | "dollars", words: string) => h("button", { type: "button", "data-unit": u, onclick: () => unit(u) }, words);
  const units = h("div", { class: "seg ot-units", role: "group", "aria-label": "Shares or dollars" }, unitBtn("shares", "Shares"), unitBtn("dollars", "$"), quick);
  sharesRow.before(units);
  function unit(u: "shares" | "dollars") {
    sharesRow.hidden = u === "dollars";
    dollarsRow.hidden = u === "shares";
    for (const b of units.querySelectorAll<HTMLButtonElement>("button[data-unit]")) b.setAttribute("aria-pressed", b.dataset.unit === u ? "true" : "false");
    clear(quick, u === "dollars" ? quickSizes(QUICK_DOLLARS, dollars, true) : quickSizes(QUICK_SHARES, shares));
  }
  unit("shares");
  const actions = form.querySelector(".actions") as HTMLElement;
  const typeSel = form.elements.namedItem("order_type") as HTMLSelectElement;
  const limitRow = rowOf(form, "limit_price")!;
  const noLimit = h("p", { class: "small dim ot-nolimit" }, "A MARKET order has no limit.");
  // As ticketBody reads the form for the Preview.
  const sizes = form.querySelector(".ticket-sizes") as HTMLElement;
  const help = h("p", { class: "small" });
  // Its two ways to size, behind the dots; what they come to stays in view.
  while (notes && sizes.firstChild && !(sizes.firstChild as HTMLElement).classList?.contains("ticket-typed")) help.append(sizes.firstChild);
  const kind = notes
    ? typeLine(
        () => (typeSel.value === "limit" ? { type: "limit", when: hoursWords((form.elements.namedItem("session") as HTMLSelectElement).value) } : { type: "market", when: "at the open" }),
        rowOf(form, "order_type"),
        rowOf(form, "session"),
        help,
      )
    : null;
  if (kind) form.append(noLimit, limitRow, kind.el, actions, sizes, notes!);
  else form.prepend(h("div", { class: "ticket-top" }, actions));
  const draw = estimates(form);
  const paint = () => {
    kind?.say();
    noLimit.hidden = !limitRow.hidden;
    const lines: EstLine[] = [];
    const n = Number(shares.value);
    const type = (form.elements.namedItem("order_type") as HTMLSelectElement).value;
    const u = type === "limit" ? limitUnits(Number((form.elements.namedItem("limit_price") as HTMLInputElement).value)) : null;
    if (u !== null && Number.isInteger(n) && n > 0) lines.push({ label: "Est. amount", value: moneyWords(Math.round((n * u) / 100)), src: "the shares × your limit price, before commission" });
    ticketBuy(form, u === null ? null : u / 10_000, n);
    const last = preview();
    const sym = String((form.elements.namedItem("symbol") as HTMLInputElement).value).trim().toUpperCase();
    const book = last && last.t.symbol === sym && fresh() ? last.p?.book : null;
    if (book && typeof book.cash === "number") {
      lines.push({ label: "Book cash", value: cents(book.cash), src: `${book.src ?? "the Preview"} (at the last Preview)` });
      const side = (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value;
      if (side === "BUY" && u !== null) lines.push({ label: "Max shares", value: String(Math.max(0, Math.floor((book.cash * 10_000) / u))), src: `the book's cash at the last Preview ÷ your limit price (${book.src ?? "the Preview"})` });
    }
    draw(lines);
  };
  form.addEventListener("input", paint);
  form.addEventListener("change", paint);
  paint();
  return paint;
}

export function dressSchwab(form: HTMLFormElement, view: () => any, place?: AccountTop): () => void {
  form.querySelector('.seg[aria-label="Side"]')?.classList.add("ot-sides");
  const qty = form.elements.namedItem("quantity") as HTMLInputElement;
  const qtyRow = qty.closest("label") as HTMLElement;
  const option = () => (form.querySelector(".sw-sym") as HTMLElement | null)?.hidden === true;
  const quick = h("div", { class: "ot-units" }, quickSizes(QUICK_SHARES, qty));
  qtyRow.before(quick);
  const draw = estimates(form, place);
  const paint = () => {
    quick.hidden = option();
    const v = view();
    const lines: EstLine[] = [];
    ticketBuy(form, null, null);
    if (option() || !v) return draw(lines);
    const sym = String((form.elements.namedItem("symbol") as HTMLInputElement).value).trim().toUpperCase();
    const i = v.instrument && sameSymbol(v.instrument.symbol, sym) ? v.instrument : null;
    const side = (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value;
    const type = (form.elements.namedItem("order_type") as HTMLSelectElement).value;
    const lim = Number((form.elements.namedItem("limit") as HTMLInputElement).value);
    const q = i?.quote;
    const mkt = Number(side === "SELL" ? q?.bid : q?.ask);
    const price = type === "LIMIT" ? (lim > 0 ? lim : null) : mkt > 0 ? mkt : null;
    const u = quantityUnits(qty.value);
    ticketBuy(form, price, u === null ? null : u / 10_000, v, Number(q?.last));
    if (price !== null && u !== null && u > 0)
      lines.push({
        label: "Est. amount",
        value: `${type === "LIMIT" ? "" : "about "}${cents((u / 10_000) * price)}`,
        src: type === "LIMIT" ? "the shares × your limit price, before fees" : `the shares × Schwab's ${side === "SELL" ? "bid" : "ask"} (${v.src?.quote ?? "Schwab's quote"}): the fill may differ`,
      });
    const bp = v.account?.buying_power;
    if (typeof bp === "number") lines.push({ label: "Buying power", value: cents(bp), src: v.src?.positions ?? "Schwab's account read" });
    if (side === "BUY" && typeof bp === "number" && price !== null) lines.push({ label: "Max shares", value: String(Math.max(0, Math.floor(bp / price))), src: `buying power ÷ ${type === "LIMIT" ? "your limit price" : "Schwab's ask"} (whole shares)` });
    if (side === "SELL" && typeof i?.held?.free === "number") lines.push({ label: "Max shares", value: String(i.held.free), src: `held at Schwab less what is working to sell (${v.src?.positions ?? "Schwab's account read"})` });
    draw(lines);
  };
  form.addEventListener("input", paint);
  form.addEventListener("change", paint);
  paint();
  return paint;
}

export function dressAlpaca(form: HTMLFormElement, view: () => any, mode: AlpacaMode = "paper", place?: AccountTop): () => void {
  const live = mode === "live";
  const qty = form.elements.namedItem("qty") as HTMLInputElement;
  const notional = form.elements.namedItem("notional") as HTMLInputElement;
  const units = form.querySelector(".ot-units") as HTMLElement;
  const quick = h("span", {});
  units.append(quick);
  const draw = estimates(form, place);
  const paint = () => {
    const dollars = form.dataset.unit === "dollars";
    if (form.dataset.unit === "percent") clear(quick);
    else clear(quick, dollars ? quickSizes(quickSizesFor(mode), notional, true) : quickSizes(QUICK_SHARES, qty));
    const v = view();
    const lines: EstLine[] = [];
    const sym = String((form.elements.namedItem("symbol") as HTMLInputElement).value).trim().toUpperCase();
    const side = (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value;
    const type = (form.elements.namedItem("order_type") as HTMLSelectElement).value;
    const lim = Number((form.elements.namedItem("limit_price") as HTMLInputElement).value);
    const n = Number(qty.value);
    const d = Number(notional.value);
    ticketBuy(form, type === "limit" && lim > 0 ? lim : null, form.dataset.unit === "shares" ? n : null);
    if (dollars && d > 0) lines.push({ label: "Est. amount", value: cents(d), src: "the dollars you typed; Alpaca buys what they fill at the market" });
    else if (form.dataset.unit === "shares" && type === "limit" && lim > 0 && n > 0) lines.push({ label: "Est. amount", value: cents(n * lim), src: "the shares × your limit price" });
    const bp = v?.account?.buying_power;
    if (typeof bp === "number") lines.push({ label: "Buying power", value: cents(bp), src: v.account.src });
    const top = Number(v?.cap ?? 0);
    if (live && side === "buy") lines.push({ label: "Buy cap", value: cents(typeof bp === "number" ? Math.min(top, bp) : top), src: "your live cap or the live account's buying power, whichever is lower (checked again at Preview and at Send)" });
    if (live && v?.account) {
      lines.push({ label: "Account", value: String(v.account.status ?? "not read"), src: v.account.src, cls: /^active$/i.test(v.account.status ?? "") ? "" : "warn" });
    }
    const pos = (v?.positions ?? []).find((p: any) => p.symbol === sym);
    if (side === "sell" && pos) lines.push({ label: "Max shares", value: String(pos.free), src: `held at Alpaca less what is working to sell (${pos.src})` });
    draw(lines);
  };
  form.addEventListener("input", paint);
  form.addEventListener("change", paint);
  paint();
  return paint;
}

export function dressWebull(form: HTMLFormElement, view: () => any, mode: WebullMode = "paper", place?: AccountTop): () => void {
  const qty = form.elements.namedItem("qty") as HTMLInputElement;
  const quick = quickSizes(QUICK_SHARES, qty);
  form.querySelector(".ot-units")!.append(quick);
  const draw = estimates(form, place);
  const paint = () => {
    quick.hidden = form.dataset.unit === "percent";
    const v = view();
    const lines: EstLine[] = [];
    const sym = String((form.elements.namedItem("symbol") as HTMLInputElement).value).trim().toUpperCase();
    const side = (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value;
    const type = (form.elements.namedItem("order_type") as HTMLSelectElement).value;
    const lim = Number((form.elements.namedItem("limit_price") as HTMLInputElement).value);
    const n = form.dataset.unit === "percent" ? 0 : Number(qty.value);
    const q = v?.quote && v.quote.symbol === sym ? v.quote : null;
    const mkt = Number(side === "sell" ? (q?.bid ?? q?.price) : (q?.ask ?? q?.price));
    ticketBuy(form, type === "limit" ? lim : mkt, n, v, Number(q?.price));
    // A coin form shows the crypto account, never a stock account's buying power or shares.
    const coin = form.dataset.asset === "crypto";
    const ca = v?.crypto_account;
    const listSrc = mode === "live" ? "Webull's account list" : "Webull's sandbox account list";
    if (coin) {
      if (ca?.account_id) lines.push({ label: "Account", value: String(ca.label ?? `crypto …${String(ca.account_id).slice(-4)}`), src: ca.src ?? listSrc });
    } else if (v?.account?.label && !viewHidden("webull", mode === "live", v)) lines.push({ label: "Account", value: v.account.account_id ? webullName(v, v.account.account_id) : String(v.account.label), src: v.account.src ?? listSrc });
    if (type === "limit" && lim > 0 && n > 0) lines.push({ label: "Est. amount", value: cents(n * lim), src: "the shares × your limit price" });
    else if (type === "market" && mkt > 0 && n > 0) lines.push({ label: "Est. amount", value: `about ${cents(n * mkt)}`, src: `the shares × ${q?.src ?? "the terminal's quote"}` });
    const bp = coin ? undefined : v?.account?.buying_power;
    if (typeof bp === "number") lines.push({ label: "Buying power", value: cents(bp), src: v.account.src });
    const capped = mode === "live" ? Number(v?.cap ?? 0) : 0;
    if (side === "buy" && capped > 0)
      lines.push({
        label: "Buy cap",
        value: cents(typeof bp === "number" ? Math.min(capped, bp) : capped),
        src: "the live limit (Setup, Webull card) or the account's buying power, whichever is lower (checked again at Preview and Send)",
      });
    const pos = (v?.positions ?? []).find((p: any) => p.symbol === sym);
    if (side === "sell" && pos && !coin) lines.push({ label: "Max shares", value: String(pos.free), src: `held at Webull less what is working to sell (${pos.src})` });
    draw(lines);
  };
  form.addEventListener("input", paint);
  form.addEventListener("change", paint);
  paint();
  return paint;
}

export async function oneTicket(root: HTMLElement) {
  const q = () => new URLSearchParams(location.search);
  let broker = brokerOf(q());
  let tab: "stock" | "option" = q().get("tab") === "option" ? "option" : "stock";
  let mode: Mode = fixedMode(broker);
  let modeSeq = 0;
  let live: any = null;
  let ctl: TicketControl | null = null;
  let optStale: ((why: string) => void) | null = null;
  let lastPreview: { p: any; t: Ticket } | null = null;

  const band = h("strong", { class: "ot-words" });
  const who = h("span", { class: "ot-who" });
  let whoView: any = null;
  const sayWho = (view: any) => {
    whoView = view;
    const isLive = broker === "schwab" || (broker === "alpaca" ? alpacaSel : webullSel) === "live";
    const words = viewHidden(broker, isLive, view) ? null : accountWords(broker, view);
    who.textContent = words ? ` · ${words}` : "";
  };
  const flip = h("div", { class: "ot-flip" });
  const said = h("div", { class: "ot-said", "aria-live": "polite" });
  const tabs = h("div", { class: "seg ot-tabs", role: "tablist", "aria-label": "Stock or option" });
  const body = h("div", { class: "ot-body" });
  const pickBtns = new Map<Broker, HTMLButtonElement>();
  const picker = h(
    "div",
    { class: "seg ot-pick", role: "group", "aria-label": "Broker" },
    ...BROKERS.map((b) => {
      const btn = h("button", { type: "button", "data-broker": b.id }, b.name) as HTMLButtonElement;
      btn.addEventListener("click", () => pick(b.id));
      pickBtns.set(b.id, btn);
      return btn;
    }),
    ...COMING_BROKERS.map((n) => h("span", { class: "ot-coming dim" }, `${n} · not built yet`)),
  );
  const alpacaGrey = h("span", { class: "ot-coming dim" }, ALPACA_GREY);
  pickBtns.get("alpaca")!.replaceWith(alpacaGrey);
  // Keep the last trading mode (live or paper) used for each broker.
  const avail = { paper: false, live: false };
  let alpacaSel: AlpacaMode = getSavedModeForBroker("alpaca");
  const showAlpaca = () => {
    const on = avail.paper || avail.live;
    const btn = pickBtns.get("alpaca")!;
    if (on && alpacaGrey.isConnected) alpacaGrey.replaceWith(btn);
    if (!on && btn.isConnected) btn.replaceWith(alpacaGrey);
    if (broker === "alpaca") paintFlip();
  };
  // Every switch read here is told too: off or not read ends what any form holds.
  void get("/api/alpaca/trading").then((r) => {
    const on = switchAnswer(r);
    switchRead("alpaca", false, on);
    avail.paper = on === true;
    showAlpaca();
  });
  void get("/api/alpaca/live/trading").then((r) => {
    const on = switchAnswer(r);
    switchRead("alpaca", true, on);
    avail.live = !errorOf(r) && r.data?.keys === true && (on === true || Number(r.data?.working ?? 0) > 0);
    showAlpaca();
  });
  const webullGrey = h("span", { class: "ot-coming dim" }, WEBULL_GREY);
  pickBtns.get("webull")!.replaceWith(webullGrey);
  const wbAvail = { paper: false, live: false };
  let webullSel: WebullMode = getSavedModeForBroker("webull");
  const showWebull = () => {
    const on = wbAvail.paper || wbAvail.live;
    const btn = pickBtns.get("webull")!;
    if (on && webullGrey.isConnected) webullGrey.replaceWith(btn);
    if (!on && btn.isConnected) btn.replaceWith(webullGrey);
    if (broker === "webull") paintFlip();
  };
  void get("/api/webull/trading").then((r) => {
    const on = switchAnswer(r);
    switchRead("webull", false, on);
    wbAvail.paper = on === true;
    showWebull();
  });
  void get("/api/webull/live/trading").then((r) => {
    const on = switchAnswer(r);
    switchRead("webull", true, on);
    wbAvail.live = !errorOf(r) && r.data?.keys === true && (on === true || Number(r.data?.working ?? 0) > 0);
    showWebull();
  });
  let lockedSym: string | null = symbolParam(q().get("symlock"));
  const readTicketSym = () => {
    const inp = body.querySelector("form")?.elements.namedItem("symbol") as HTMLInputElement | null;
    return symbolParam(inp?.value ?? "") ?? symbolParam(q().get("symbol")) ?? "SPY";
  };
  const applyTicketSym = (sym: string) => {
    if (busyNow()) return;
    const form = body.querySelector("form") as HTMLFormElement | null;
    const inp = form?.elements.namedItem("symbol") as HTMLInputElement | null;
    if (inp && inp.value.trim().toUpperCase() !== sym) {
      inp.value = sym;
      inp.dispatchEvent(new Event("input", { bubbles: true }));
      inp.dispatchEvent(new Event("change", { bubbles: true }));
    }
    if (frame.isConnected) setParams({ symbol: sym });
  };
  const linkCtl = linkControl({
    initial: linkParam(q().get("link"), "none"),
    onSymbol: (s) => {
      if (!frame.isConnected || lockedSym) return;
      applyTicketSym(s);
    },
    onChange: (l) => frame.isConnected && setParams({ link: l === "none" ? null : l }),
    symbolLock: {
      get: () => lockedSym,
      current: readTicketSym,
      set: (sym) => {
        lockedSym = sym;
        if (frame.isConnected) setParams({ symlock: sym });
        if (sym) applyTicketSym(sym);
      },
    },
  });
  // Outside the ticket's box, on a line kept for it: a halt never touches the form or moves Send.
  const halt = haltBadge(() => (body.querySelector("form")?.elements.namedItem("symbol") as HTMLInputElement | null)?.value ?? "", { leaves: true, short: true });
  for (const e of ["input", "change"]) body.addEventListener(e, halt.update);
  const lines = ofTicket(() => body.querySelector("form"));
  const haltLines = haltNote({ ...lines, symbol: () => (tab === "option" ? "" : lines.symbol()), leaves: true });
  const frame = h("div", { class: "ot" }, h("div", { class: "ot-band" }, picker, h("div", { class: "ot-mode" }, h("span", { class: "ot-name" }, band, who), flip, hint(EXPLAIN, "the one ticket"), linkCtl.wrap)), said, h("div", { class: "halt-line" }, halt.el, haltLines.row()), body);

  const name = () => BROKERS.find((b) => b.id === broker)!.name;

  let accts: Acct[] | null = null;
  // Display only: a tab left out changes no account an order goes to.
  function paintPick() {
    const sh = shownNow();
    for (const b of BROKERS) {
      const btn = pickBtns.get(b.id)!;
      const keep = brokerTab(sh, b.id, broker, accts);
      btn.hidden = !keep;
      const grey = b.id === "alpaca" ? alpacaGrey : b.id === "webull" ? webullGrey : null;
      if (grey) grey.hidden = !keep;
    }
  }
  void loadShown();
  const left = () => !frame.isConnected && !!frame.dataset.broker;
  const offPick = onShown(() => (left() ? (linkCtl.stop(), offPick()) : (paintPick(), sayWho(whoView))));
  const offHeld = onAccounts((l) => {
    if (left()) {
      linkCtl.stop();
      return offHeld();
    }
    accts = l;
    paintPick();
  });

  function paint() {
    paintPick();
    for (const [id, b] of pickBtns) b.setAttribute("aria-pressed", id === broker ? "true" : "false");
    band.textContent = bandWords(name(), mode);
    frame.classList.toggle("ot-live", mode.state === "known" && !!mode.live);
    frame.classList.toggle("ot-unknown", mode.state !== "known");
    frame.dataset.broker = broker;
    paintFlip();
  }

  let flipKey = "";
  function paintFlip() {
    const key = JSON.stringify([broker, mode, live?.modes?.me ?? null, !!live?.login_set, alpacaSel, avail, webullSel, wbAvail]);
    if (key === flipKey && flip.firstChild) return;
    flipKey = key;
    if (broker === "schwab") return clear(flip, h("span", { class: "ot-fixed" }, "LIVE"), " ", h("span", { class: "small" }, "Schwab has no paper"));
    if (broker === "alpaca") {
      const paper = h("button", { type: "button", "aria-pressed": alpacaSel === "paper" ? "true" : "false" }, "PAPER");
      paper.addEventListener("click", () => flipAlpaca("paper"));
      const real =
        avail.live || alpacaSel === "live"
          ? h("button", { type: "button", class: "live", "aria-pressed": alpacaSel === "live" ? "true" : "false" }, "LIVE")
          : h("a", { class: "button", href: "/setup?tab=brokers", "data-nav": "1", title: "Switch ALPACA LIVE TRADING on in Setup (it needs the live keys and your screen password)" }, "LIVE");
      real.addEventListener("click", () => flipAlpaca("live"));
      return clear(flip, h("span", { class: "seg ot-sw", role: "group", "aria-label": "Alpaca paper or live" }, paper, real));
    }
    if (broker === "webull") {
      const paper = h("button", { type: "button", "aria-pressed": webullSel === "paper" ? "true" : "false" }, "PAPER");
      paper.addEventListener("click", () => flipWebull("paper"));
      const real =
        wbAvail.live || webullSel === "live"
          ? h("button", { type: "button", class: "live", "aria-pressed": webullSel === "live" ? "true" : "false" }, "LIVE")
          : h("a", { class: "button", href: "/setup?tab=brokers", "data-nav": "1", title: "Switch WEBULL LIVE TRADING on in Setup (it needs the live keys, Webull access and your screen password)" }, "LIVE");
      real.addEventListener("click", () => flipWebull("live"));
      return clear(flip, h("span", { class: "seg ot-sw", role: "group", "aria-label": "Webull paper or live" }, paper, real));
    }
    const where = (href: string, words: string) => h("a", { class: "button", href, "data-nav": "1" }, words);
    if (broker === "kalshi") {
      if (mode.state === "reading") return clear(flip, h("span", {}, "Site …"));
      if (mode.state !== "known") return clear(flip, note(`Site not read: ${mode.why}`, "warn"), where("/setup?tab=brokers", "Setup"));
      return clear(flip, num(`Site ${mode.word}`, mode.src), " ", where("/setup?tab=brokers", "Change on Setup"));
    }
    const shown = (live: boolean | null) =>
      h(
        "span",
        { class: "seg ot-sw", role: "group", "aria-label": "IBKR paper or live" },
        h("button", { type: "button", disabled: true, "aria-pressed": live === false ? "true" : "false" }, "PAPER"),
        h("button", { type: "button", disabled: true, class: live ? "live" : "", "aria-pressed": live ? "true" : "false" }, "LIVE"),
      );
    if (mode.state === "reading") return clear(flip, shown(null));
    if (mode.state !== "known") return clear(flip, shown(null), " ", note(`Mode not read: ${mode.why}`, "warn"), where("/strategies", "Strategies"));
    const me = live?.modes?.me;
    if (!live?.login_set)
      return clear(
        flip,
        h(
          "span",
          { class: "seg ot-sw", role: "group", "aria-label": "IBKR paper or live" },
          h("button", { type: "button", disabled: true, title: mode.src ?? "", "aria-pressed": mode.live ? "false" : "true" }, "PAPER"),
          h("a", { class: "button", href: "/strategies", "data-nav": "1", title: "The live login is set on Strategies" }, "LIVE"),
        ),
      );
    const done = (words: string) => {
      clear(said, note(words, "good"));
      void readMode();
    };
    clear(flip, modeSwitch("me", me.mode, me.src, true, me.switching ?? undefined, !!me.not_taken, { who: "IBKR", done, starting: flipStarting, loginAt: "/strategies" }));
  }

  function flipAlpaca(sel: AlpacaMode) {
    if (sel === alpacaSel) return;
    if (busyNow()) return clear(said, note("An order is on its way: its answer first.", "warn"));
    alpacaSel = sel;
    setSavedModeForBroker("alpaca", sel);
    mode = { state: "reading" };
    flipKey = "";
    paint();
    mount();
    void readMode();
  }

  function flipWebull(sel: WebullMode) {
    if (sel === webullSel) return;
    if (busyNow()) return clear(said, note("An order is on its way: its answer first.", "warn"));
    webullSel = sel;
    setSavedModeForBroker("webull", sel);
    mode = { state: "reading" };
    flipKey = "";
    paint();
    mount();
    void readMode();
  }

  function flipStarting() {
    ctl?.stale();
    optStale?.(FLIP_STARTED);
    repaintEst();
    clear(said, note(FLIP_STARTED, "warn"));
  }
  let repaintEst = () => {};

  async function readMode(): Promise<Mode> {
    if (broker === "webull") {
      const mine = ++modeSeq;
      const sel = webullSel;
      const r = await getWithin(sel === "live" ? "/api/webull/live/trading" : "/api/webull/trading", READ_MS);
      // Told the moment it comes, whichever read is the latest: off or not read ends what every form at this ticket and mode holds.
      switchRead("webull", sel === "live", switchAnswer(r));
      const got = alpacaModeOf(sel, r, "Webull");
      if (mine !== modeSeq || broker !== "webull" || sel !== webullSel) return got;
      // Off, or not read: the form's Previews end.
      switchedForm?.(switchAnswer(r));
      mode = got;
      paint();
      return mode;
    }
    if (broker === "schwab") {
      mode = fixedMode(broker);
      paint();
      return mode;
    }
    if (broker === "alpaca") {
      const mine = ++modeSeq;
      const sel = alpacaSel;
      const r = await getWithin(sel === "live" ? "/api/alpaca/live/trading" : "/api/alpaca/trading", READ_MS);
      // Told the moment it comes, whichever read is the latest: off or not read ends what every form at this ticket and mode holds.
      switchRead("alpaca", sel === "live", switchAnswer(r));
      const got = alpacaModeOf(sel, r);
      if (mine !== modeSeq || broker !== "alpaca" || sel !== alpacaSel) return got;
      // Off, or not read: the form's Previews end.
      switchedForm?.(switchAnswer(r));
      mode = got;
      paint();
      return mode;
    }
    const mine = ++modeSeq;
    const was = mode;
    const asked = broker;
    const r = await get(asked === "kalshi" ? "/api/kalshi/site" : "/api/live");
    const got = asked === "kalshi" ? kalshiModeOf(r) : meModeOf(r);
    if (mine !== modeSeq || asked !== broker) return got;
    if (asked === "ibkr") live = errorOf(r) ? null : r.data;
    mode = got;
    if (mode.state !== "known" || was.live !== mode.live || was.state !== "known") {
      const why = mode.state === "known" ? `The mode is now ${mode.word}: preview again.` : MODE_UNKNOWN;
      const had = ctl?.fresh();
      if (had || (was.state !== "reading" && (was.state !== mode.state || was.live !== mode.live))) ctl?.stale();
      if (had) {
        repaintEst();
        clear(said, note(why, "warn"));
      }
      if (was.state !== "reading") optStale?.(why);
    }
    paint();
    if (asked === "ibkr" && (was.state !== mode.state || was.live !== mode.live)) void readOwn();
    return mode;
  }

  async function gate(p: any): Promise<string | null> {
    return modeHeld(p, await readMode());
  }

  function paintTabs() {
    if (broker !== "ibkr") return clear(tabs);
    const t = (id: "stock" | "option", words: string) => {
      const b = h("button", { type: "button", role: "tab", "aria-selected": tab === id ? "true" : "false", "aria-pressed": tab === id ? "true" : "false" }, words);
      b.addEventListener("click", () => {
        if (tab === id) return;
        if (busyNow()) return clear(said, note("An order is on its way: its answer first.", "warn"));
        tab = id;
        address();
        mount();
      });
      return b;
    };
    clear(tabs, t("stock", "Stock"), t("option", "Option"));
  }

  function address() {
    const now = q();
    const u = new URLSearchParams();
    u.set("broker", broker);
    if (broker === "ibkr" && tab === "option") u.set("tab", "option");
    for (const [k, v] of now) if (k !== "broker" && k !== "tab") u.set(k, v);
    history.replaceState(history.state, "", `/ticket?${u}`);
  }

  let mountGen = 0;
  // The form on the page now: made again, it ends what the old one held.
  let leaveForm: (() => void) | null = null;
  const leave = (fn: () => void) => (leaveForm = fn);
  // The Alpaca or Webull form on the page now, told each switch read.
  let switchedForm: ((on: boolean | null) => void) | null = null;
  const onSwitch = (fn: (on: boolean | null) => void) => (switchedForm = fn);
  function mount() {
    leaveForm?.();
    leaveForm = null;
    switchedForm = null;
    const gen = ++mountGen;
    const current = () => gen === mountGen;
    ctl = null;
    optStale = null;
    repaintEst = () => {};
    ownCells = null;
    clear(said);
    sayWho(null);
    paintTabs();
    const box = h("div", { class: "ot-ticket" });
    clear(body, tabs, box);
    if (broker === "kalshi")
      return void clear(box, h("p", {}, KALSHI_HERE, " ", hint(KALSHI_WHY, "Kalshi's ticket")), h("a", { class: "button", href: "/kalshi", "data-nav": "1" }, "Open Kalshi ticket"));
    if (broker === "alpaca") {
      let v: any = null;
      let repaint = () => {};
      const sel = alpacaSel;
      const shown = alpacaTicketPage(box, {
        mode: sel,
        current,
        leave,
        onSwitch,
        onView: (x) => {
          if (!current()) return;
          v = x;
          sayWho(x);
          avail[sel] = x?.on === true;
          showAlpaca();
          repaint();
        },
      });
      const form = box.querySelector("form.ap-form") as HTMLFormElement | null;
      if (form) repaint = dressAlpaca(form, () => v, sel);
      return void shown;
    }
    if (broker === "webull") {
      let v: any = null;
      let repaint = () => {};
      const sel = webullSel;
      const shown = webullTicketPage(box, {
        mode: sel,
        current,
        leave,
        onSwitch,
        onView: (x) => {
          if (!current()) return;
          v = x;
          sayWho(x);
          // null: another account was picked and is not read yet; the estimate empties, the switch stays as read.
          if (x) {
            wbAvail[sel] = x.on === true;
            showWebull();
          }
          repaint();
        },
      });
      const form = box.querySelector("form.wb-form") as HTMLFormElement | null;
      if (form) repaint = dressWebull(form, () => v, sel);
      return void shown;
    }
    if (broker === "schwab") {
      let v: any = null;
      let repaint = () => {};
      const shown = schwabTicketPage(box, {
        onView: (x) => {
          if (!current()) return;
          v = x;
          sayWho(x);
          repaint();
        },
      });
      const form = box.querySelector("form.sw-form") as HTMLFormElement | null;
      if (form) repaint = dressSchwab(form, () => v);
      return void shown;
    }
    if (tab === "option")
      return void optionTicketPage(box, {
        sendOff: (p) => modeHeld(p, mode),
        sendCheck: gate,
        bind: (c) => {
          if (box.isConnected) optStale = c.stale;
        },
        dress: (contracts) => contracts.closest("label")?.after(h("span", { class: "ot-units" }, quickSizes(QUICK_CONTRACTS, contracts, false, "Quick contracts"))),
      });
    lastPreview = null;
    let repaint = () => {};
    ctl = ticket(box, {
      gate: async (p, t) => {
        lastPreview = { p, t };
        repaint();
        return gate(p);
      },
      sent: () => void readOwn(),
      previewed: () => repaint(),
      staled: () => repaint(),
      bare: true,
    });
    const form = box.querySelector("form.ticket") as HTMLFormElement | null;
    const c = ctl;
    if (form) repaint = dressIbkr(form, () => lastPreview, () => c.fresh());
    form?.querySelector(".ticket-top")?.prepend(tabs, hint(TICKET_HELP, "Order ticket"));
    repaintEst = () => repaint();
    ownCells = new CancelCells(() => void readOwn());
    box.append(h("h3", {}, "Working orders"), ownCells.told, ownList);
    void readOwn();
  }

  let ownCells: CancelCells | null = null;
  const ownList = h("div", { class: "ot-own" });
  let ownSeq = 0;
  async function readOwn() {
    const cells = ownCells;
    if (!cells || broker !== "ibkr" || tab !== "stock") return;
    const mine = ++ownSeq;
    const m = mode;
    if (m.state !== "known") return clear(ownList, note(m.state === "reading" ? "Reading the mode…" : NO_MODE, m.state === "reading" ? "info" : "warn"));
    const r = await get("/api/workspace");
    if (mine !== ownSeq || cells !== ownCells || mode !== m) return;
    const err = errorOf(r);
    if (err) return clear(ownList, note(`Your orders could not be read: ${err}`, "warn"));
    const md = m.live ? "live" : "paper";
    const book = (r.data?.books ?? []).find((b: any) => b.strategy === "me" && b.mode === md);
    const working: any[] = book?.working ?? [];
    if (!working.length) return clear(ownList, h("p", { class: "dim" }, "No order of your book is working."));
    clear(ownList, ...working.map((w) => h("p", { class: "ot-own-row" }, cells.cell(ownCancelAsk(asWorkingOrder(w), md)), " ", num(workingOrderWords(asWorkingOrder(w)), w.src ?? book.src))));
    cells.done();
  }

  function pick(b: Broker) {
    if (b === broker) return;
    if (busyNow()) return clear(said, note("An order is on its way: its answer first.", "warn"));
    broker = b;
    mode = fixedMode(b);
    live = null;
    if (b === "alpaca") alpacaSel = getSavedModeForBroker("alpaca");
    if (b === "webull") webullSel = getSavedModeForBroker("webull");
    if (b !== "kalshi") setActiveBroker(b, { syncChart: false });
    const now = q();
    if (now.get("option") === "1") {
      now.delete("option");
      now.delete("symbol");
    }
    history.replaceState(history.state, "", `/ticket?${now}`);
    address();
    paint();
    mount();
    void readMode();
  }

  const onVisible = () => {
    if (!frame.isConnected) {
      linkCtl.stop();
      return document.removeEventListener("visibilitychange", onVisible);
    }
    if (!document.hidden) void readMode();
  };
  document.addEventListener("visibilitychange", onVisible);
  // Brought back from the browser's back cache: an Alpaca or Webull form ended at pagehide, so a new one is made; the other tickets stay as they were.
  const onShow = (e: PageTransitionEvent) => {
    if (!frame.isConnected) return window.removeEventListener("pageshow", onShow);
    if (e.persisted && (broker === "alpaca" || broker === "webull")) mount();
  };
  window.addEventListener("pageshow", onShow);

  address();
  paint();
  clear(root, frame);
  mount();
  await readMode();
}
