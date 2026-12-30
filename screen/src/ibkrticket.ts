// The Interactive Brokers ticket's own logic, used by the ticket page and by
// the order box on a chart: the form, every check made here and every word,
// the Preview and the Send, what makes a Preview stale, and the words of
// the answers. Both send exactly the same requests to the same endpoints;
// the server checks everything again.
import { get, post, errorOf } from "./api";
import { clock, money, price, shares } from "./fmt";
import { h, num, panel, note, field, clear, hint } from "./ui";
import { sendingOrder, sendingStep } from "./leftorder";

// One order at a time on the page: a Send, a cancel or a price change. From
// its tap until its answer is shown nothing else is sent.
let onItsWay = false;

export function stepBusy(): boolean {
  return onItsWay;
}

export interface Ticket {
  symbol: string;
  side: string;
  shares: number;
  order_type: string;
  limit_price?: number;
  // "extended" only: a limit outside regular trading hours. Absent: regular.
  session?: string;
  go_ahead?: boolean;
  unclear_ok?: boolean;
  // What was typed when the order was said in dollars, for the record and
  // the server's own check: the order is in shares.
  dollars?: string;
}

export function ticketBody(f: FormData): Ticket | string {
  const symbol = String(f.get("symbol") ?? "").trim().toUpperCase();
  const side = String(f.get("side") ?? "BUY");
  const n = Number(f.get("shares"));
  const type = String(f.get("order_type") ?? "moo");
  const byDollars = f.get("sized_by") === "dollars";
  if (!/^[A-Z0-9.\-]{1,12}$/.test(symbol)) return "Type a symbol.";
  const typed = byDollars ? dollarsCents(String(f.get("dollars") ?? "")) : 0;
  if (typeof typed === "string") return typed;
  if (byDollars && (String(f.get("shares") ?? "") === "" || !Number.isInteger(n) || n < 1))
    return "Nothing to preview yet: the dollars come to no whole share (the line under Dollars says why).";
  if (!Number.isInteger(n) || n < 1) return "Shares: a whole number, 1 or more (IBKR takes whole shares only).";
  const t: Ticket = { symbol, side, shares: n, order_type: type };
  if (type === "limit") {
    const p = Number(f.get("limit_price"));
    if (!(p > 0)) return "A limit order needs a limit price.";
    t.limit_price = p;
  }
  if (f.get("session") === "extended") {
    if (type !== "limit") return "Extended hours take a limit order.";
    t.session = "extended";
  }
  if (byDollars) t.dollars = centsText(typed);
  return t;
}

// ---- dollars or shares: two ways to say one order. The order is always
// in whole shares; the server works the shares out again at its Preview.

export const DOLLARS_MAX_CENTS = 100_000_000;
// The most shares one ticket takes (the server's rule).
export const SHARES_MAX = 100_000;

// Dollars as typed ("500", "500.5", "1,000.00", "$500"), in whole cents,
// or why not, in words. The server reads them by the same rules.
export function dollarsCents(typed: string): number | string {
  const t = typed.trim().replace(/^\$/, "").replace(/,/g, "");
  const m = /^(\d{1,9})(?:\.(\d{0,2}))?$/.exec(t);
  if (!m) return `Dollars: an amount like 500 or 500.25 ("${typed.trim()}" is not one).`;
  const c = Number(m[1]) * 100 + Number((m[2] ?? "").padEnd(2, "0"));
  if (c === 0) return "Dollars: more than $0.00.";
  if (c > DOLLARS_MAX_CENTS) return "Dollars: at most $1,000,000.00 on one order.";
  return c;
}

// "500.00", as the request carries it.
export function centsText(c: number): string {
  return `${Math.floor(c / 100)}.${String(c % 100).padStart(2, "0")}`;
}

// "$1,000.00"
export function moneyWords(c: number): string {
  return `$${Math.floor(c / 100).toLocaleString("en-US")}.${String(c % 100).padStart(2, "0")}`;
}

// A price in ten-thousandths of a dollar, so money stays in whole numbers.
export function priceUnits(p: number): number | null {
  if (!Number.isFinite(p) || p <= 0 || p >= 1_000_000) return null;
  const u = Math.round(p * 10_000);
  return u > 0 ? u : null;
}

// A limit as the server keeps it (whole cents), in ten-thousandths.
export function limitUnits(p: number): number | null {
  if (!Number.isFinite(p) || p <= 0 || p >= 1_000_000) return null;
  const c = Math.round(p * 100);
  return c > 0 ? c * 100 : null;
}

// "320.60", or four decimals where the price has them.
export function priceText(u: number): string {
  const d = Math.floor(u / 10_000);
  const r = u % 10_000;
  return r % 100 === 0 ? `${d}.${String(r / 100).padStart(2, "0")}` : `${d}.${String(r).padStart(4, "0")}`;
}

// Whole shares the cents come to at a price: rounded down, never more.
export function sharesFor(cents: number, units: number): number {
  const a = cents * 100;
  let q = Math.floor(a / units);
  while (q > 0 && q * units > a) q--;
  while ((q + 1) * units <= a) q++;
  return q;
}

export function shareWords(n: number): string {
  return n === 1 ? "1 share" : `${n} shares`;
}

// The quote's kind in the line's words (the server says it the same way).
export function quoteKind(t: unknown): string {
  const s = typeof t === "string" ? t : "";
  if (s === "live") return "live";
  if (s.startsWith("delayed frozen")) return "delayed, the last values before the close";
  if (s.startsWith("delayed")) return "delayed about 15 minutes";
  if (s.startsWith("frozen")) return "the last live values before the close";
  return "kind not said";
}

export const SIZING_HELP =
  "Shares or dollars: two ways to say one order; fill in either, and the one typed last is the one meant. The order is always whole shares (IBKR takes no fractions here). A buy by dollars is rounded down, so it never costs more than the amount (before commission); a sale by dollars is rounded down too and is never more than your book holds free to sell. The price used: for a limit order, the limit itself (exact); for market on open, the ask of IBKR's quote for a buy and the bid for a sale, an estimate (the fill may differ). With no usable quote (none read, between 8:20 and 9:35 am, or the side missing) a market order by dollars is not converted. Preview works the shares out again from its own quote and refuses when they differ; every limit and check runs on the shares.";

const PRICE_MOVED_EVENT = "ticket-price-moved";

const QUOTE_TRIES = 6;
const QUOTE_RETRY_MS = 1_500;
const QUOTE_WAIT_MS = 300;

export interface Sizer {
  // Shares are what was meant (a prepared ticket filled in, a fresh box).
  useShares(): void;
  // The limit was set from the chart: shares again from the dollars.
  limitMoved(): void;
  // The side was set by a BUY or SELL tap: shares again from the dollars.
  refresh(): void;
}

// The two boxes kept in step. Nothing is ever sent from here; when the
// dollars were typed last the shares box is filled in (or emptied, with
// the reason), and the form's input event tells the Preview it is stale.
function sizer(form: HTMLFormElement, dollarsInput: HTMLInputElement, by: HTMLInputElement, line: HTMLElement, mark: HTMLElement): Sizer {
  const input = (name: string) => form.elements.namedItem(name) as HTMLInputElement;
  const sharesInput = input("shares");
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;

  const typeNow = () => (form.querySelector("select") as HTMLSelectElement).value;
  const sideNow = () => (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value ?? "BUY";
  const symbolNow = () => input("symbol").value.trim().toUpperCase();
  const locked = () => sharesInput.disabled;

  function say(words: string, cls = "dim") {
    line.textContent = words;
    line.className = `small ticket-sizing ${cls}`;
  }
  function paintMark() {
    const typed = by.value === "dollars" ? dollarsCents(dollarsInput.value) : null;
    mark.textContent =
      by.value === "dollars"
        ? typeof typed === "number"
          ? `you typed: ${moneyWords(typed)}`
          : ""
        : sharesInput.value !== ""
          ? `you typed: ${shareWords(Number(sharesInput.value))}`
          : "";
  }
  // Shares set from the dollars: the form changed, so any Preview is stale.
  function setShares(v: string) {
    if (sharesInput.value === v) return;
    sharesInput.value = v;
    form.dispatchEvent(new Event("input"));
  }

  // Shares typed: the dollars shown for a limit (exact); for market on
  // open nothing is read, and the Preview says the value.
  function showDollars() {
    const n = Number(sharesInput.value);
    const u = typeNow() === "limit" ? limitUnits(Number(input("limit_price").value)) : null;
    dollarsInput.value = u !== null && Number.isInteger(n) && n > 0 ? centsText((n * u) / 100) : "";
    say("");
  }

  function convert(moved: string) {
    seq++;
    if (timer !== null) clearTimeout(timer);
    timer = null;
    if (locked()) return;
    if (dollarsInput.value.trim() === "") {
      say("");
      return setShares("");
    }
    const cents = dollarsCents(dollarsInput.value);
    if (typeof cents === "string") {
      say(cents, "bad");
      return setShares("");
    }
    const side = sideNow();
    const sym = symbolNow();
    // The shares before this change, for "(was …)": the box is emptied
    // while a read is on its way.
    const was = Number(sharesInput.value);
    if (typeNow() === "limit") {
      const u = limitUnits(Number(input("limit_price").value));
      if (u === null) {
        say("Type the limit price: the dollars are worked out at it.");
        return setShares("");
      }
      if (side === "BUY") return done(cents, u, `LIMIT ${priceText(u)}`, false, null, moved, was);
    }
    if (!/^[A-Z0-9.\-]{1,12}$/.test(sym)) {
      say("Type a symbol: the dollars are worked out at its price.");
      return setShares("");
    }
    say(typeNow() === "limit" ? "Reading what your book holds…" : "Reading IBKR's quote…");
    setShares("");
    const mine = seq;
    timer = setTimeout(() => void read(mine, cents, side, sym, moved, was, 1), QUOTE_WAIT_MS);
  }

  async function read(mine: number, cents: number, side: string, sym: string, moved: string, was: number, tries: number) {
    const r = await get(`/api/ticket/quote?symbol=${encodeURIComponent(sym)}`);
    if (mine !== seq || locked()) return;
    const err = errorOf(r);
    if (err) return say(`Not converted: ${err}`, "bad");
    const d = r.data;
    const free = Math.max(0, Math.floor(Number(d.held ?? 0) - Number(d.selling ?? 0) + 1e-9));
    const held = side === "SELL" ? { free, held: Number(d.held ?? 0), selling: Number(d.selling ?? 0) } : null;
    if (typeNow() === "limit") {
      const u = limitUnits(Number(input("limit_price").value));
      if (u === null) return say("Type the limit price: the dollars are worked out at it.");
      return done(cents, u, `LIMIT ${priceText(u)}`, false, held, moved, was);
    }
    const q = d.quote ?? {};
    const again = () => {
      timer = setTimeout(() => void read(mine, cents, side, sym, moved, was, tries + 1), QUOTE_RETRY_MS);
    };
    if (q.state === "reading" || q.stale === true) {
      if (d.quiet) return say("Not converted: between 8:20 and 9:35 am the terminal reads no quote from IBKR (the Gateway is kept for the morning runs). Type a share count, or pick a limit and its price.", "warn");
      if (tries < QUOTE_TRIES) return again();
      return say("Not converted: IBKR's quote did not come. Type a share count, or pick a limit and its price.", "warn");
    }
    const word = side === "BUY" ? "ask" : "bid";
    const u = priceUnits(Number(side === "BUY" ? q.ask : q.bid));
    if (u === null) return say(`Not converted: IBKR's quote has no ${word} now (a ${side === "BUY" ? "buy" : "sale"} by dollars at market is worked out at the ${word}). Type a share count, or pick a limit and its price.`, "warn");
    done(cents, u, `the ${word} of ${priceText(u)} (IBKR, ${quoteKind(q.data_type)}, read ${clock(q.read_at, true)})`, true, held, moved, was);
  }

  function done(cents: number, u: number, at: string, estimate: boolean, held: { free: number; held: number; selling: number } | null, moved: string, was: number) {
    const n = sharesFor(cents, u);
    const asked = moneyWords(cents);
    const about = estimate ? "about " : "";
    const sym = symbolNow() || "this symbol";
    if (n === 0) {
      const [verb, one] = sideNow() === "BUY" ? ["buys", "costs"] : ["sells", "brings"];
      say(`${asked} ${verb} 0 shares of ${sym} at ${about}${at}: one share ${one} ${about}${moneyWords(Math.round(u / 100))}. Nothing to preview.`, "warn");
      return setShares("");
    }
    if (n > SHARES_MAX) {
      say(`${asked} at ${about}${at} comes to ${n.toLocaleString("en-US")} shares; a ticket takes at most 100,000 shares on one order. Type a smaller amount.`, "bad");
      return setShares("");
    }
    if (held && n > held.free) {
      say(`${asked} of ${sym} at ${about}${at} is ${shareWords(n)}; your book holds ${shareWords(held.free)} free to sell (${held.held} held, ${held.selling} in working sales). A sale is never more than the book holds: type at most ${held.free}.`, "bad");
      return setShares("");
    }
    const cost = Math.round((n * u) / 100);
    const rest = estimate
      ? `${about}${shareWords(n)} at ${at}: the fill may differ`
      : `${shareWords(n)} at ${at} = ${moneyWords(cost)}; ${moneyWords(cents - cost)} ${sideNow() === "BUY" ? "not used" : "not reached"}`;
    say(moved && was > 0 && was !== n ? `${moved}${asked} now comes to ${shareWords(n)} (was ${was}): ${rest}.` : moved ? `${moved}${rest}.` : `${rest}.`);
    setShares(String(n));
  }

  form.addEventListener("input", (e) => {
    const el = e.target as HTMLInputElement;
    if (el === (form as unknown) || locked()) return;
    if (el === dollarsInput) by.value = "dollars";
    else if (el === sharesInput) {
      by.value = "shares";
      seq++;
    }
    sharesInput.required = by.value !== "dollars";
    if (by.value === "dollars") convert("");
    else showDollars();
    paintMark();
  });
  (form.querySelector("select") as HTMLSelectElement).addEventListener("change", () => {
    if (locked()) return;
    if (by.value === "dollars") convert("");
    else showDollars();
  });
  // The Preview found the price moved: the quote it read is the one read
  // here now, so the next Preview agrees.
  form.addEventListener(PRICE_MOVED_EVENT, () => {
    if (!locked() && by.value === "dollars") convert("The price moved: ");
  });

  return {
    useShares() {
      seq++;
      by.value = "shares";
      sharesInput.required = true;
      showDollars();
      paintMark();
    },
    limitMoved() {
      if (locked()) return;
      if (by.value !== "dollars") return showDollars();
      const p = Number(input("limit_price").value);
      convert(p > 0 ? `The limit moved to ${p.toFixed(2)}: ` : "");
    },
    refresh() {
      if (locked()) return;
      if (by.value === "dollars") convert("");
      else showDollars();
    },
  };
}

// The me book's mode in a word; a read that failed is said, never PAPER.
export function modeWord(meMode: string | undefined): string {
  return meMode === "live" ? "LIVE" : meMode === "paper" ? "PAPER" : "mode not read";
}

// Where an order from this ticket goes, as the chart's box says it.
export function destWords(meMode: string | undefined): string {
  return `Interactive Brokers · your book · ${meMode === "live" ? "LIVE (REAL MONEY)" : modeWord(meMode)}`;
}

// The Send button's words after a Preview: the me book's mode decides the
// Gateway, and the button says which.
export function sendLabel(p: { mode?: string; reason?: string }): string {
  return p.mode === "live" || p.reason === "live_gateway_starting" ? "Send (LIVE)" : "Send (paper)";
}

export function sendWords(meMode: string | undefined): string {
  return sendLabel({ mode: meMode });
}

// An order in full, in words: side, shares, symbol, type and price.
export function orderWords(t: Ticket): string {
  const how =
    t.order_type === "limit" && typeof t.limit_price === "number"
      ? `LIMIT ${t.limit_price.toFixed(2)}${t.session === "extended" ? " EXTENDED HOURS" : ""}`
      : "MARKET ON OPEN";
  const asked = typeof t.dollars === "string" ? dollarsCents(t.dollars) : null;
  return `${t.side} ${t.shares} ${t.symbol} ${how}${typeof asked === "number" ? ` (you asked for ${moneyWords(asked)})` : ""}`;
}

export const SESSION_HELP =
  "Regular: 9:30 am to 4:00 pm. Extended: a limit for the day that may also fill in pre-market (4:00 to 9:30 am) and after hours (4:00 to 8:00 pm); sent only in those hours, at most 10% from IBKR's last trade of the last 60 seconds, and it ends unfilled at 8:00 pm. Its price is not changed in place: cancel it and enter a new one. IBKR has no overnight session here: it closed its OVERNIGHT venue on Dec 6, 2026.";

// The form: symbol, side, shares, order type, limit price, Preview and Send.
// `fixed` makes the symbol the caller's (a chart's), shown but not typed.
export function ticketForm(o: { symbol: string; side: "BUY" | "SELL"; shares: string; fixed?: boolean; cls?: string }) {
  const sendBtn = h("button", { type: "button", class: "primary", disabled: true }, "Send (paper)") as HTMLButtonElement;
  const limitRow = h(
    "label",
    { class: "row", hidden: true },
    "Limit price ",
    h("input", { name: "limit_price", type: "number", step: "0.01", min: "0.01", inputmode: "decimal" }),
  );
  const dollarsInput = h("input", { name: "dollars", type: "text", inputmode: "decimal", autocomplete: "off", placeholder: "or an amount" }) as HTMLInputElement;
  const by = h("input", { type: "hidden", name: "sized_by", value: "shares" }) as HTMLInputElement;
  const dollarsRow = h("label", { class: "row" }, "Dollars ", dollarsInput, by);
  const mark = h("span", { class: "ticket-typed" });
  const line = h("span", { class: "small ticket-sizing dim", "aria-live": "polite" });
  const sizing = h("p", { class: "small ticket-sizes" }, "Shares or dollars: the same order, fill in either. ", hint(SIZING_HELP, "shares or dollars"), " ", mark, " ", line);
  const symbolAttrs = o.fixed
    ? { name: "symbol", value: o.symbol, readonly: true, tabindex: "-1", "aria-label": "Symbol: the chart's" }
    : { name: "symbol", value: o.symbol, autocomplete: "off", autocapitalize: "characters", required: true };
  const form = h(
    "form",
    { class: o.cls ?? "ticket" },
    h("label", { class: "row" }, "Symbol ", h("input", symbolAttrs)),
    h(
      "div",
      { class: "seg", role: "radiogroup", "aria-label": "Side" },
      h("label", {}, h("input", { type: "radio", name: "side", value: "BUY", checked: o.side === "BUY" }), " Buy"),
      h("label", {}, h("input", { type: "radio", name: "side", value: "SELL", checked: o.side === "SELL" }), " Sell"),
    ),
    h("label", { class: "row" }, "Shares ", h("input", { name: "shares", type: "number", min: "1", step: "1", inputmode: "numeric", required: true, value: o.shares || null })),
    dollarsRow,
    sizing,
    h(
      "label",
      { class: "row" },
      "Order type ",
      h(
        "select",
        { name: "order_type" },
        h("option", { value: "moo" }, "Market on open (by 9:15 am)"),
        h("option", { value: "limit" }, "Limit, for the day (market hours)"),
      ),
    ),
    limitRow,
    h(
      "label",
      { class: "row" },
      "Session ",
      h(
        "select",
        { name: "session" },
        h("option", { value: "regular" }, "Regular"),
        h("option", { value: "extended" }, "Extended (pre + after)"),
      ),
      " ",
      hint(SESSION_HELP, "session"),
    ),
    h("div", { class: "actions" }, h("button", { type: "submit" }, "Preview"), sendBtn),
  ) as HTMLFormElement;
  const typeSel = form.querySelector('select[name="order_type"]') as HTMLSelectElement;
  const sessionSel = form.querySelector('select[name="session"]') as HTMLSelectElement;
  const moo = typeSel.querySelector('option[value="moo"]') as HTMLOptionElement;
  typeSel.addEventListener("change", () => (limitRow.hidden = typeSel.value !== "limit"));
  sessionSel.addEventListener("change", () => {
    const ext = sessionSel.value === "extended";
    moo.disabled = ext;
    if (ext && typeSel.value !== "limit") {
      typeSel.value = "limit";
      limitRow.hidden = false;
    }
  });
  const sizes = sizer(form, dollarsInput, by, line, mark);
  sizes.useShares();
  return { form, sendBtn, limitRow, typeSel, sizer: sizes };
}

// The form moved away from what a Preview was of.
export const CHANGED = "Changed since the Preview: preview again.";

export interface TicketControl {
  // The Preview is gone: Send is off until the next one.
  stale(): void;
  // Whether a Preview that passed is of exactly what the form holds now.
  fresh(): boolean;
  // A Send or a Go ahead is on its way: the form is locked until its answer
  // is shown.
  busy(): boolean;
}

// A Preview's answer that names no mode: nothing it shows can be sent.
export const NO_PREVIEW_MODE = "The Preview did not say its mode: no Send. Preview again.";

// The mode a Preview ran in, only ever "paper" or "live".
export function previewMode(p: any): "paper" | "live" | null {
  return p?.mode === "paper" || p?.mode === "live" ? p.mode : null;
}

// Said in place of a Go ahead whose order is no longer the one in the form.
export const NOT_OFFERED = "Go ahead is not offered: the form no longer holds this order. Preview it again.";

// The Preview and the Send of a ticket form. `gate` may keep Send off after
// a Preview that passed (the box's mode check); `afterSent` runs once an
// answer to a Send is in, before its words are shown. `tell` puts a Send's
// answer where it is seen, decided when the answer comes; by default in
// `out`, in place of all else (`replace`) or above it.
//
// One order at a time: from the tap on Send or Go ahead until its answer is
// shown the form is locked, no Preview starts and a Preview asked before the
// tap is not shown after it. A Go ahead sends the order its answer was for,
// kept with its line, and is taken away once the form moves off that order.
export function ticketControl(o: {
  form: HTMLFormElement;
  sendBtn: HTMLButtonElement;
  out: HTMLElement;
  gate?: (p: any, t: Ticket) => Promise<string | null>;
  afterSent?: (s: any, t: Ticket) => Promise<void>;
  onStale?: () => void;
  tell?: (t: Ticket, answer: HTMLElement, replace: boolean) => void;
  // The Preview's warnings and refusals before its numbers (the box).
  alertsFirst?: boolean;
  // A Preview's answer is in `out`.
  onPreview?: () => void;
  // A Send's answer is shown and the form unlocked.
  onIdle?: () => void;
}): TicketControl {
  const { form, sendBtn, out } = o;
  let previewed: string | null = null;
  // The answer of that Preview: its mode goes with the Send.
  let previewedP: any = null;
  // The reference the Preview named, and its "Send anyway" tick when an
  // earlier order of the same symbol and side has no clear answer.
  let previewedRef: string | null = null;
  let unclearBox: HTMLInputElement | null = null;
  let sending = false;
  let sends = 0;
  let previews = 0;
  const locked: (HTMLInputElement | HTMLButtonElement | HTMLSelectElement)[] = [];
  // Go ahead buttons on show, each with the order it sends.
  const goAheads = new Set<HTMLButtonElement>();
  const tell = o.tell ?? ((_t: Ticket, a: HTMLElement, replace: boolean) => (replace ? clear(out, a) : out.prepend(a)));
  const formNow = () => JSON.stringify(ticketBody(new FormData(form)));

  function withdraw() {
    for (const b of goAheads) b.replaceWith(h("span", { class: "dim" }, NOT_OFFERED));
    goAheads.clear();
  }

  // Moved on by every stale(): a Preview's answer asked before it is dropped.
  let epoch = 0;
  function stale() {
    epoch++;
    previewed = null;
    previewedP = null;
    sendBtn.disabled = true;
    withdraw();
    o.onStale?.();
  }
  form.addEventListener("input", stale);

  function lock() {
    sending = true;
    onItsWay = true;
    sends++;
    sendBtn.disabled = true;
    for (const el of Array.from(form.elements) as (HTMLInputElement | HTMLButtonElement | HTMLSelectElement)[])
      if (!el.disabled) {
        el.disabled = true;
        locked.push(el);
      }
    for (const b of goAheads) b.disabled = true;
  }

  // Send stays off whatever the answer: only a new Preview lights it.
  function unlock() {
    for (const el of locked.splice(0)) if (el !== sendBtn) el.disabled = false;
    for (const b of goAheads) b.disabled = false;
    sending = false;
    onItsWay = false;
  }

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (sending) return;
    const t = ticketBody(new FormData(form));
    if (typeof t === "string") return clear(out, note(t, "bad"));
    const running = note("Running the engine's checks and IBKR's what-if…");
    clear(out, running);
    const mine = ++previews;
    const at = sends;
    const ep = epoch;
    // A later Preview, a Send tapped or a stale() meanwhile: this answer is not shown.
    const dropped = () => mine !== previews || at !== sends || ep !== epoch;
    const gone = () => (ep !== epoch && running.isConnected ? running.replaceWith(note(CHANGED, "warn")) : running.remove());
    const r = await post("/api/ticket/preview", t);
    if (dropped()) return gone();
    const err = errorOf(r);
    if (err) {
      clear(out, note(err, "bad"));
      if (err.startsWith("The price moved:")) form.dispatchEvent(new Event(PRICE_MOVED_EVENT));
      return o.onPreview?.();
    }
    const p = r.data;
    let held = p.passed && !previewMode(p) ? NO_PREVIEW_MODE : p.passed && o.gate ? await o.gate(p, t) : null;
    if (dropped()) return gone();
    // Something changed while the Preview was on its way.
    if (p.passed && !held && JSON.stringify(ticketBody(new FormData(form))) !== JSON.stringify(t)) held = CHANGED;
    const heldNote = held ? note(held, "bad") : null;
    unclearBox = p.passed && p.need_unclear_ok ? (h("input", { type: "checkbox", name: "unclear_ok" }) as HTMLInputElement) : null;
    const tick = unclearBox ? h("label", { class: "row" }, unclearBox, " Send anyway") : null;
    if (o.alertsFirst) clear(out, heldNote, tick, previewPanel(t, p, true));
    else clear(out, previewPanel(t, p), heldNote, tick);
    previewed = p.passed && !held ? JSON.stringify(t) : null;
    previewedP = previewed ? p : null;
    previewedRef = p.passed && typeof p.order_ref === "string" ? p.order_ref : null;
    sendBtn.disabled = !p.passed || !!held;
    sendBtn.textContent = sendLabel(p);
    sendBtn.classList.toggle("live", p.mode === "live");
    o.onPreview?.();
  });

  // `t` is the order sent, read at the tap; every answer is about it.
  async function send(t: Ticket, goAhead: boolean) {
    lock();
    const keep = JSON.stringify(t);
    const done = sendingOrder(orderWords(t));
    try {
      const said = previewedRef;
      // The mode read again just before the request leaves: only the mode
      // the Preview ran in sends.
      const p = previewedP;
      const expected = previewMode(p);
      const off = !expected ? NO_PREVIEW_MODE : o.gate ? await o.gate(p, t) : null;
      if (off) {
        done();
        stale();
        unlock();
        tell(t, note(off, "bad"), false);
        return;
      }
      const r = await post("/api/ticket/send", { ...t, expected_mode: expected, go_ahead: goAhead, ...(unclearBox?.checked ? { unclear_ok: true } : {}) });
      done();
      const err = errorOf(r);
      const s = r.data;
      const held = !err && (s.need_go_ahead || s.need_unclear_ok);
      if (!err && !held) {
        previewed = null;
        await o.afterSent?.(s, t);
      }
      unlock();
      // Its Preview is not spent by this answer: Send again once ticked.
      if (!err && s.need_unclear_ok && previewed === keep && formNow() === keep) sendBtn.disabled = false;
      if (err) tell(t, note(err, "bad"), false);
      else if (s.need_unclear_ok) tell(t, note(String(s.detail), "warn"), false);
      else if (!s.need_go_ahead) tell(t, sentNote(s, said), true);
      else {
        // Offered only while the form still holds this order, its Preview unspent.
        const offer = previewed === keep && formNow() === keep;
        const go = h("button", { type: "button", class: "primary go-ahead" }, "Go ahead") as HTMLButtonElement;
        go.addEventListener("click", () => {
          if (sending || onItsWay || !goAheads.has(go)) return;
          goAheads.delete(go);
          if (previewed !== keep || formNow() !== keep) return go.replaceWith(h("span", { class: "dim" }, NOT_OFFERED));
          go.disabled = true;
          void send(t, true);
        });
        if (offer) goAheads.add(go);
        tell(t, h("div", { class: "note warn" }, s.detail, " ", offer ? go : h("span", { class: "dim" }, NOT_OFFERED)), false);
      }
    } finally {
      if (sending) unlock();
      o.onIdle?.();
    }
  }
  sendBtn.addEventListener("click", () => {
    if (sending || onItsWay) return;
    const t = ticketBody(new FormData(form));
    if (typeof t === "string" || JSON.stringify(t) !== previewed) return;
    void send(t, false);
  });

  return {
    stale,
    fresh: () => !sending && previewed !== null && previewed === formNow(),
    busy: () => sending || onItsWay,
  };
}

// ---- a working order of your book: cancel it, or change a limit's price

export interface WorkingOrder {
  order_ref: string;
  side: string;
  symbol: string;
  shares: number;
  order_type: string;
  limit_price?: number | null;
  status?: string;
}

const n4 = (n: number) => (Number.isInteger(n) ? String(n) : n.toFixed(4));

export function modeWords(mode: string | undefined): string {
  return mode === "live" ? "LIVE (REAL MONEY)" : modeWord(mode);
}

// "BUY 10 GLDM LIMIT 71.80 · DAY"
export function workingOrderWords(o: WorkingOrder): string {
  const how =
    o.order_type === "LMT" && typeof o.limit_price === "number"
      ? `LIMIT ${o.limit_price.toFixed(2)} · DAY`
      : o.order_type === "MOO"
        ? "MARKET ON OPEN"
        : String(o.order_type);
  return `${String(o.side).toUpperCase()} ${n4(Number(o.shares))} ${o.symbol} ${how}`;
}

export function cancelQuestion(o: WorkingOrder, mode: string): string {
  return `Cancel ${workingOrderWords(o)} · Interactive Brokers · ${modeWords(mode)}?`;
}

export function dayRuleWords(o: WorkingOrder): string {
  const sell = String(o.side).toUpperCase() === "SELL";
  const rule = sell
    ? "The cancelled order still counts toward today's limit."
    : "Once cancelled and read back from IBKR, only what it filled counts toward today's limit.";
  return `A cancel ends this order only: ${o.symbol} may be ${sell ? "sold" : "bought"} again today from the ticket, as a new order with its own Preview. ${rule}`;
}

export const NOT_HERE = "Not here: changing the quantity, stop and target lines, a bot's orders.";
export const NO_MODE = "Mode not read: no Cancel or Change from here.";

function answerNote(v: any): HTMLElement {
  const kind = v.done === "cancelled" || v.done === "changed" || v.done === "taken" ? "good" : v.done === "refused" || v.done === "rejected" ? "bad" : "warn";
  return note(String(v.words ?? ""), kind);
}

export const TAKE_HELP =
  "Amber words on a working order (and its line on the chart): IBKR's list, read at a change's Preview or Confirm or at Take IBKR's price, showed another price than the books'. Take IBKR's price reads IBKR's list again, names both prices, and on Yes sets the books' price to IBKR's with a row in Changes; nothing is sent to IBKR. A change of that order waits until then. A read-back never sets a price.";

// A change IBKR's list did not confirm: its answer offers Take IBKR's price.
export const TAKE_AFTER = ["not_seen", "unclear", "not_written"];

// The mark on a working order of your book: IBKR's list, last read, showed
// another price than the books'. "IBKR holds 71.60; the books say 71.80 …"
export function markWords(o: any): string | null {
  const m = o?.price_differs;
  return m && typeof m.words === "string" ? m.words : null;
}

// IBKR's own word on a working order of your book, as the books hold it,
// with when it was given.
// "IBKR said at 9:31:05 am: PreSubmitted (held by IBKR, not at the exchange yet)"
export function ibkrStatusWords(o: any): string | null {
  const s = o?.ibkr_status;
  return s && typeof s.words === "string" ? s.words : null;
}

// "Take IBKR's price": IBKR's list is read when this opens and both prices
// are named; Yes sets the books' price to IBKR's. Nothing is sent to IBKR.
export function takeStep(o: WorkingOrder, mode: string | undefined, hooks: StepHooks): HTMLElement {
  if (mode !== "paper" && mode !== "live") return h("div", { class: "own-step" }, note(NO_MODE, "warn"));
  const keep = h("button", { type: "button" }, "Keep it") as HTMLButtonElement;
  const out = h("div", { class: "own-out", "aria-live": "polite" }, note("Reading IBKR's open orders…"));
  const el = h(
    "div",
    { class: `own-step${mode === "live" ? " live" : ""}`, role: "group", "aria-label": "Take IBKR's price" },
    h("strong", {}, `Take IBKR's price · ${workingOrderWords(o)} · Interactive Brokers · ${modeWords(mode)}`),
    out,
    h("div", { class: "actions" }, keep),
  );
  keep.addEventListener("click", () => {
    if (!onItsWay) hooks.onClose?.();
  });
  void (async () => {
    const r = await post("/api/ticket/price/look", { account: mode, order_ref: o.order_ref });
    const err = errorOf(r);
    if (err) return clear(out, note(err, "bad"));
    const v = r.data;
    if (v.done !== "differs") return clear(out, note(String(v.words ?? ""), v.done === "same" ? "good" : "warn"));
    const yes = h("button", { type: "button", class: `primary${mode === "live" ? " live" : ""}` }, "Yes, take it") as HTMLButtonElement;
    clear(out, h("p", {}, h("strong", {}, String(v.confirm))), h("div", { class: "actions" }, yes));
    yes.addEventListener("click", async () => {
      if (onItsWay) return;
      yes.disabled = keep.disabled = true;
      const named = `TAKE IBKR'S PRICE ${workingOrderWords(o)} · ${modeWords(mode)}`;
      const t = await step(named, () => post("/api/ticket/price/take", { account: mode, order_ref: o.order_ref, books_price: v.books, ibkr_price: v.ibkr }));
      if (t === null) {
        yes.disabled = keep.disabled = false;
        return;
      }
      const e = errorOf(t);
      hooks.tell(named, e ? note(e, "bad") : answerNote(t.data));
      hooks.onIdle?.();
    });
  })();
  return el;
}

// A cancel or a change on its way: the page's one lock, and the words kept
// in case the page goes.
async function step<T>(words: string, f: () => Promise<T>): Promise<T | null> {
  if (onItsWay) return null;
  onItsWay = true;
  const done = sendingStep(words);
  try {
    return await f();
  } finally {
    done();
    onItsWay = false;
  }
}

export interface StepHooks {
  // The answer, named with the order, where it is seen.
  tell: (named: string, answer: HTMLElement) => void;
  // The step's buttons were let go (answer shown, or kept).
  onIdle?: () => void;
  onClose?: () => void;
}

// The confirm for a cancel. Nothing is asked of the server until Yes.
export function cancelStep(o: WorkingOrder, mode: string | undefined, hooks: StepHooks): HTMLElement {
  if (mode !== "paper" && mode !== "live") return h("div", { class: "own-step" }, note(NO_MODE, "warn"));
  const yes = h("button", { type: "button", class: `primary${mode === "live" ? " live" : ""}` }, mode === "live" ? "Yes, cancel (LIVE)" : "Yes, cancel") as HTMLButtonElement;
  const keep = h("button", { type: "button" }, "Keep it") as HTMLButtonElement;
  const el = h(
    "div",
    { class: `own-step${mode === "live" ? " live" : ""}`, role: "group", "aria-label": "Cancel this order" },
    h("strong", {}, cancelQuestion(o, mode)),
    h("p", { class: "dim small" }, dayRuleWords(o)),
    h("div", { class: "actions" }, yes, keep),
  );
  keep.addEventListener("click", () => hooks.onClose?.());
  yes.addEventListener("click", async () => {
    if (onItsWay) return;
    yes.disabled = keep.disabled = true;
    const named = `CANCEL ${workingOrderWords(o)} · ${modeWords(mode)}`;
    const r = await step(named, () => post("/api/ticket/cancel", { account: mode, order_ref: o.order_ref }));
    if (r === null) {
      yes.disabled = keep.disabled = false;
      return;
    }
    const err = errorOf(r);
    hooks.tell(named, err ? note(err, "bad") : answerNote(r.data));
    hooks.onIdle?.();
  });
  return el;
}

export interface ChangeStep {
  el: HTMLElement;
  // A price from the chart's drag: fills the form, nothing is asked.
  setPrice(p: number): void;
}

// Preview change, then Confirm change: the new price of a working limit.
export function changeStep(o: WorkingOrder, mode: string | undefined, hooks: StepHooks & { onPrice?: (p: number | null) => void; onTake?: () => void }): ChangeStep {
  if (mode !== "paper" && mode !== "live") return { el: h("div", { class: "own-step" }, note(NO_MODE, "warn")), setPrice: () => {} };
  const input = h("input", { name: "new_price", type: "number", step: "0.01", min: "0.01", inputmode: "decimal", "aria-label": "New limit price" }) as HTMLInputElement;
  const previewBtn = h("button", { type: "button" }, "Preview change") as HTMLButtonElement;
  const confirmBtn = h("button", { type: "button", class: `primary${mode === "live" ? " live" : ""}`, disabled: true }, mode === "live" ? "Confirm change (LIVE)" : "Confirm change") as HTMLButtonElement;
  const closeBtn = h("button", { type: "button" }, "Keep it") as HTMLButtonElement;
  const out = h("div", { class: "own-out", "aria-live": "polite" });
  const el = h(
    "div",
    { class: `own-step${mode === "live" ? " live" : ""}`, role: "group", "aria-label": "Change this order's price" },
    h("strong", {}, `Change ${workingOrderWords(o)} · Interactive Brokers · ${modeWords(mode)}`),
    h("label", { class: "row" }, "New price ", input),
    h("div", { class: "actions" }, previewBtn, closeBtn),
    out,
    h("div", { class: "actions" }, confirmBtn),
    h("p", { class: "dim small" }, "Same order, same shares; only its price. ", NOT_HERE),
  );
  let passed: { old: number; new: number; at: string; fillsNow: boolean } | null = null;
  let fillNow: HTMLInputElement | null = null;
  let previews = 0;
  const priceNow = () => Math.round(Number(input.value) * 100) / 100;
  function stale() {
    if (passed && out.querySelector(".panel")) clear(out, note(CHANGED, "warn"));
    passed = null;
    confirmBtn.disabled = true;
  }
  input.addEventListener("input", () => {
    stale();
    hooks.onPrice?.(input.value !== "" && priceNow() > 0 ? priceNow() : null);
  });
  closeBtn.addEventListener("click", () => {
    if (!onItsWay) hooks.onClose?.();
  });
  previewBtn.addEventListener("click", async () => {
    if (onItsWay) return;
    const p = priceNow();
    if (!(p > 0)) return clear(out, note("Type the new price.", "bad"));
    const mine = ++previews;
    clear(out, note("Running the engine's checks and IBKR's what-if…"));
    const r = await post("/api/ticket/change/preview", { account: mode, order_ref: o.order_ref, new_price: p });
    if (mine !== previews || onItsWay || priceNow() !== p) return;
    const err = errorOf(r);
    if (err) return clear(out, note(err, "bad"));
    const v = r.data;
    if (!v.passed) {
      passed = null;
      confirmBtn.disabled = true;
      return clear(out, panel("Preview change: refused", note(`${v.reason}: ${v.detail}`, "bad"), v.reason === "price_differs" ? takeButton() : null));
    }
    const fillsNow = v.market?.fills_now === true;
    passed = { old: v.old, new: v.new, at: input.value, fillsNow };
    fillNow = fillsNow ? (h("input", { type: "checkbox", name: "fill_now" }) as HTMLInputElement) : null;
    fillNow?.addEventListener("change", () => {
      confirmBtn.disabled = !fillNow?.checked;
    });
    clear(
      out,
      panel(
        "Preview change: every check passed",
        v.market ? h("p", { class: `note ${fillsNow ? "bad" : "warn"}`, title: v.market.src }, v.market.words) : null,
        fillNow ? h("label", { class: "row" }, fillNow, " I want it to fill now") : null,
        ...(v.notices ?? []).map((n: string) => note(n, "warn")),
        v.broker?.warning ? note(`IBKR: ${v.broker.warning}`, "warn") : null,
        h("p", {}, h("strong", {}, v.words)),
        v.rest_words ? h("p", {}, v.rest_words) : null,
        h(
          "div",
          { class: "fields" },
          field("Value", num(money(v.value), "the unfilled rest at the new price")),
          field("Engine's cost", num(money(v.est_cost), v.est_cost_src)),
          field("IBKR commission", num(money(v.broker?.commission), v.broker?.src)),
        ),
      ),
    );
    confirmBtn.disabled = fillsNow;
  });
  async function confirm(goAhead: boolean) {
    if (onItsWay || !passed || input.value !== passed.at) return;
    if (passed.fillsNow && !fillNow?.checked) return;
    const what = passed;
    confirmBtn.disabled = previewBtn.disabled = closeBtn.disabled = input.disabled = true;
    const named = `CHANGE ${workingOrderWords(o)} -> ${what.new.toFixed(2)} · ${modeWords(mode)}`;
    const r = await step(named, () =>
      post("/api/ticket/change/confirm", {
        account: mode,
        order_ref: o.order_ref,
        old_price: what.old,
        new_price: what.new,
        ...(goAhead ? { go_ahead: true } : {}),
        ...(what.fillsNow ? { fill_now: true } : {}),
      }),
    );
    previewBtn.disabled = closeBtn.disabled = input.disabled = false;
    if (r === null) return void (confirmBtn.disabled = false);
    const err = errorOf(r);
    if (!err && r.data?.need_go_ahead) {
      confirmBtn.disabled = false;
      const go = h("button", { type: "button", class: "primary go-ahead" }, "Go ahead") as HTMLButtonElement;
      go.addEventListener("click", () => {
        if (passed !== what || input.value !== what.at) return go.replaceWith(h("span", { class: "dim" }, NOT_OFFERED));
        go.disabled = true;
        void confirm(true);
      });
      out.prepend(h("div", { class: "note warn" }, r.data.words, " ", go));
      return;
    }
    passed = null;
    const answer = err ? note(err, "bad") : answerNote(r.data);
    const tb = !err && TAKE_AFTER.includes(String(r.data?.done)) ? takeButton() : null;
    if (tb) answer.append(" ", tb);
    hooks.tell(named, answer);
    hooks.onIdle?.();
  }
  function takeButton(): HTMLElement | null {
    const take = hooks.onTake;
    return take ? h("button", { type: "button", class: "mini", onclick: () => take() }, "Take IBKR's price") : null;
  }
  confirmBtn.addEventListener("click", () => void confirm(false));
  return {
    el,
    setPrice: (p: number) => {
      if (onItsWay || !(p > 0)) return;
      input.value = p.toFixed(2);
      stale();
      hooks.onPrice?.(p);
    },
  };
}

// `previewedRef`: the reference the Preview named; said when the order went
// under another number (an order sent from another window took it first).
export function sentNote(s: any, previewedRef?: string | null): HTMLElement {
  const base = (r: string) => r.replace(/-\d+$/, "");
  const moved =
    s.sent && previewedRef && typeof s.order_ref === "string" && s.order_ref !== previewedRef && base(s.order_ref) === base(previewedRef)
      ? ` The Preview said ${previewedRef}: another order took that reference first.`
      : "";
  return s.sent
    ? note(`${s.unknown ? "Sent; IBKR's answer did not come, so it is saved as unknown and will not be resent: " : "Sent: "}${s.order_ref}${s.status ? ` (${s.status})` : ""}.${moved}`, s.unknown || moved ? "warn" : "good")
    : note(`Not sent: ${s.detail && s.reason ? `${s.detail} (${s.reason})` : s.detail || s.reason}`, "bad");
}

// `alertsFirst`: the notices, IBKR's warning and the refusal before the
// numbers, as the box shows them; the ticket page keeps them last.
export function previewPanel(t: Ticket, p: any, alertsFirst = false): HTMLElement {
  const b = p.book ?? {};
  const fields = h(
    "div",
    { class: "fields" },
    field("Order", `${t.side} ${shares(t.shares)} ${t.symbol}`),
    field("Value", num(money(p.value), p.price_src)),
    field("At", num(price(p.est_price), p.price_src)),
    p.passed ? field("Engine's cost", num(money(p.est_cost), p.est_cost_src)) : null,
    p.passed ? field("IBKR commission", num(money(p.broker.commission), p.broker.src)) : null,
    p.passed ? field("Margin change", num(money(p.broker.initial_margin_change), p.broker.src)) : null,
    field("me cash", num(money(b.cash), b.src)),
    field(`me ${t.symbol}`, num(shares(b.held), b.src)),
  );
  const sale = b.closes ? note("This sale closes the position: nothing stops it.", "good") : b.reduces ? note("This sale only reduces a position: nothing stops it.", "good") : null;
  const alerts = [
    ...(p.notices ?? []).map((n: string) => note(n, "warn")),
    p.passed && p.broker.warning ? note(`IBKR: ${p.broker.warning}`, "warn") : null,
    p.passed ? null : note(`${p.reason}: ${p.detail}`, "bad"),
  ];
  const title = p.passed ? "Preview: every check passed" : "Preview: refused";
  // Dollars typed: both ways in full, first, as the server worked them out.
  const asked = typeof p.dollars?.words === "string" ? h("p", { class: "ticket-dollars", title: String(p.dollars.src ?? "") }, h("strong", {}, p.dollars.words)) : null;
  if (asked) return alertsFirst ? panel(title, asked, ...alerts, fields, sale) : panel(title, asked, fields, sale, ...alerts);
  return alertsFirst ? panel(title, ...alerts, fields, sale) : panel(title, fields, sale, ...alerts);
}
