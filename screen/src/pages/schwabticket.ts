import { get, post, errorOf, type Reply } from "../api";
import { quoteWords } from "../chartdata";
import { readFresh, type Fresh } from "../freshquote";
import { loadTrackPrice, pickTrackedQuote, saveTrackPrice } from "../trackprice";
import { h, num, panel, panelHint, hint, note, clear } from "../ui";
import { schwabFeeLine } from "../feeline";
import { tapButtons, type Proof } from "../keys";
import { toggle } from "../toggle";
import { attachTicketGuards } from "../ticketguard";
import { emitOrdersChanged } from "../chartOrders";
import { trackButtons, typeLine, type TypeLine } from "../typeline";
import { limitIsFor } from "../stageorder";
import { say } from "../notices";
import { hides, loadShown, onShown, shownNow } from "../acctshown";
import { isClearedId, loadCleared, markClearedIds, shortRow } from "../ticketclear";

const ACCOUNT_KEY = "schwab.account";
export const VIEW_MS = 15_000;
const NAME_KEEP_MS = 60_000;

const HELP = "Real money at Schwab. Preview asks Schwab without sending; Confirm sends once within 60 s. Any edit clears Confirm. Limits are on Limits.";

let onItsWay = false;
export function schwabBusy(): boolean {
  return onItsWay;
}

export function sameSymbol(a: unknown, b: unknown): boolean {
  const s = (x: unknown) => String(x ?? "").replace(/\s+/g, "").toUpperCase();
  return !!s(a) && s(a) === s(b);
}

export interface SchwabTicket {
  symbol: string;
  option: boolean;
  side: "BUY" | "SELL";
  quantity: number | string;
  order_type: "MARKET" | "LIMIT";
  limit?: string;
  duration: "DAY" | "GTC";
}

export const FRACTION_MARKET = "Schwab takes fractions only as MARKET orders.";

export function isFraction(option: boolean, text: string): boolean {
  const u = quantityUnits(text);
  return !option && u !== null && u % 10000 !== 0;
}

export function quantityUnits(text: string): number | null {
  const m = /^(\d{0,6})(?:\.(\d{1,4}))?$/.exec(text.trim());
  if (!m || (!m[1] && m[2] === undefined)) return null;
  return parseInt(m[1] || "0", 10) * 10000 + parseInt((m[2] ?? "").padEnd(4, "0"), 10);
}

export function quantityText(units: number): string {
  const w = Math.floor(units / 10000);
  const f = units % 10000;
  return f === 0 ? String(w) : `${w}.${String(f).padStart(4, "0").replace(/0+$/, "")}`;
}

export function ticketOf(v: { symbol: string; option: boolean; side: string; quantity: string; order_type: string; limit: string; duration: string }): SchwabTicket | string {
  const symbol = v.option ? v.symbol : v.symbol.trim().toUpperCase();
  if (!symbol) return "Type a symbol.";
  if (!v.option && !/^[A-Z][A-Z0-9.\-]{0,9}$/.test(symbol)) return "A stock or fund symbol: capital letters, digits, . or -.";
  const units = quantityUnits(v.quantity);
  const wholeWords = v.option ? "Contracts: a whole number, 1 or more." : "Shares: a whole number, 1 or more.";
  const fractionWords = "Shares: 0.0001 to 100,000, up to 4 decimals.";
  let q: number | string;
  if (units !== null && units % 10000 === 0) {
    q = units / 10000;
    if (q < 1 || q > 100000) return wholeWords;
  } else if (v.option) return wholeWords;
  else if (units === null || units > 100000 * 10000) return fractionWords;
  else q = quantityText(units);
  const side = v.side === "SELL" ? "SELL" : "BUY";
  const order_type = v.option || v.order_type === "LIMIT" ? "LIMIT" : "MARKET";
  const t: SchwabTicket = { symbol, option: v.option, side, quantity: q, order_type, duration: v.duration === "GTC" ? "GTC" : "DAY" };
  if (order_type === "LIMIT") {
    const p = v.limit.trim();
    if (!/^\d{0,7}(\.\d{1,4})?$/.test(p) || !(Number(p) > 0)) return "A limit price, like 12.34.";
    t.limit = p;
  }
  return t;
}

export function schwabTicketPath(side: "BUY" | "SELL", symbol: string): string {
  return `/schwab-ticket?symbol=${encodeURIComponent(symbol)}&side=${side}`;
}

const ELSEWHERE = "not this moment's prices: a market order may fill elsewhere";
const quoteSaid = (q: any, v: any) => quoteWords(q, v?.phase ?? "closed", v?.day ? { day: v.day, trading: true, close: "" } : undefined);

export function confirmError(r: Reply): string | null {
  const err = errorOf(r);
  if (!err) return null;
  if (r.status === 0 || r.status >= 500)
    return "Answer not clear: the order may be out. Look at Working orders here and in Schwab's own app before you try again.";
  return err;
}

export function unclearView(list: any[] | undefined, release?: (u: any) => Promise<string | null>): HTMLElement | null {
  if (!list?.length) return null;
  const releaseFor = (u: any) => {
    const box = h("span", {});
    const ask = h("button", { type: "button", class: "quiet" }, "I looked: it is not at Schwab");
    ask.addEventListener("click", () =>
      clear(
        box,
        `Release ${u.what}? Only if Schwab's own app shows no such order. `,
        h("button", { type: "button", onclick: async () => {
          clear(box, "Looking at Schwab's orders once more…");
          const said = await release!(u);
          if (said) clear(box, said);
        } }, "Yes, release it"),
        " ",
        h("button", { type: "button", class: "quiet", onclick: () => clear(box, ask) }, "No"),
      ),
    );
    clear(box, ask);
    return box;
  };
  return h(
    "div",
    {},
    ...list.map((u: any) =>
      h(
        "div",
        { class: `note ${u.order_id ? "warn" : "bad"}` },
        u.order_id
          ? `${u.what} (${u.at}): answer was not clear; possibly order ${u.order_id}${u.state ? `, ${u.state}` : ""}. Check it in Working orders.`
          : `${u.kind === "cancel" ? "Cancel" : "Send"} ${u.what} (${u.at}): answer not clear${u.answer ? ` (Schwab's answer: ${u.answer})` : ""}. Look at Working orders here and in Schwab's own app before you try again.${u.took ? " Schwab said it took an order: it may be there; this one cannot be released." : u.kind === "place" && !u.releasable && u.release_from ? ` From ${u.release_from} you may release it if it is not at Schwab.` : ""}`,
        u.releasable && release ? h("div", {}, releaseFor(u)) : null,
      ),
    ),
  );
}

export function noCash(a: { cash?: number | null; buying_power?: number | null }): boolean {
  const read = [a.cash, a.buying_power].filter((x): x is number => typeof x === "number" && Number.isFinite(x));
  return read.length > 0 && read.every((x) => x <= 0);
}

export function heldWords(why: string, at: number, now: number): string {
  const s = Math.max(0, Math.round((now - at) / 1000));
  return `Not read again: ${why.replace(/\.$/, "")}. The lists below are as read at ${nyClock(new Date(at).toISOString())} New York (${s} s ago).`;
}

export function acctWords(a: any): string {
  return `${a.masked}${a.type ? ` (${a.type})` : ""}`;
}

export function countdown(left: number): string {
  return `Confirm at SCHWAB · ${Math.max(0, Math.ceil(left))} s`;
}

const money = (x: unknown) => (typeof x === "number" && Number.isFinite(x) ? `${x < 0 ? "-" : ""}$${Math.abs(x).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}` : "—");
const p2 = (x: unknown) => (typeof x === "number" && Number.isFinite(x) ? x.toFixed(2) : "—");
const qty = (x: unknown) => (typeof x === "number" ? String(Math.round(x * 10000) / 10000) : "—");
const nyClock = (iso: unknown) =>
  typeof iso === "string" ? new Date(iso).toLocaleTimeString("en-US", { timeZone: "America/New_York", hour: "numeric", minute: "2-digit", second: "2-digit" }) : "—";

export function previewView(r: any): HTMLElement {
  const p = r.preview ?? {};
  const acct = r.account_words ?? p.account ?? "";
  const words = (title: string, list: string[] | undefined, kind: "bad" | "warn" | "info") =>
    list?.length ? h("div", {}, h("div", { class: "label" }, title), ...list.map((w) => note(w, kind))) : null;
  const short = [p.projected_buying_power, p.projected_available_fund].some((x) => typeof x === "number" && x < 0);
  const passed = p.confirm || (p.preview_only && !p.problem && !p.rejects?.length);
  return panel(
    passed ? "Schwab's preview" : "Schwab's preview: cannot be confirmed",
    h("p", { class: "sw-what" }, `${p.what ?? ""} · account ${acct}`),
    p.problem ? note(p.problem, "bad") : null,
    p.rejects?.length ? h("div", {}, ...p.rejects.map((w: string) => note(w, "bad"))) : null,
    short ? note(`Account ${p.account ?? acct} does not have enough cash for this order.`, "bad") : null,
    words("Schwab warns", p.warns, "warn"),
    words("Schwab will review", p.reviews, "warn"),
    words("Schwab alerts", p.alerts, "warn"),
    h(
      "div",
      { class: "fields" },
      h("div", { class: "field" }, h("span", { class: "label" }, /\(1 contract = 100 shares\)/.test(p.what ?? "") ? "Price × 100 × contracts" : "Price × shares"), num(money(p.terminal_value), "worked out by the terminal from the ticket")),
      h("div", { class: "field" }, h("span", { class: "label" }, "Schwab's value"), typeof p.order_value === "number" ? num(money(p.order_value), r.src) : h("span", { class: "warn" }, "Schwab gave no value")),
      h("div", { class: "field" }, h("span", { class: "label" }, "Buying power after"), num(money(p.projected_buying_power), r.src)),
      h("div", { class: "field" }, h("span", { class: "label" }, "Available after"), num(money(p.projected_available_fund), r.src)),
    ),
    schwabFeeLine(r),
    words("Schwab notes", p.accepts, "info"),
    r.limit_note ? note(r.limit_note, "warn") : null,
    p.value_note ? note(p.value_note, "warn") : null,
    ...(r.notes ?? []).map((n: string) => note(n, "info")),
    p.fill_note ? note(p.fill_note, "warn") : null,
  );
}

function orderRow(o: any, cancel?: (o: any) => void): HTMLElement {
  return h(
    "tr",
    {},
    cancel ? h("td", { class: "sw-cancel" }, o.cancelable ? h("button", { type: "button", class: "mini", onclick: () => cancel(o) }, "Cancel") : "") : null,
    h("td", {}, o.status),
    h("td", {}, `${String(o.instruction ?? "").replace(/_/g, " ")} ${qty(o.quantity)} ${o.shown ?? o.symbol}`, o.named ? h("div", { class: "small dim" }, o.named) : null),
    h("td", { class: "r" }, o.order_type === "MARKET" ? "MKT" : p2(o.price)),
    h("td", { class: "r" }, `${qty(o.filled)}${o.fill_price ? ` @ ${p2(o.fill_price)}` : ""}`),
    h("td", {}, o.duration === "GOOD_TILL_CANCEL" ? "GTC" : o.duration),
    h("td", { class: "small dim sw-id" }, o.id),
  );
}

export function orderTable(list: any[], cancel?: (o: any) => void): HTMLElement {
  if (!list.length) return h("p", { class: "dim" }, "None.");
  return h(
    "table",
    { class: "dense sw-table" },
    h("thead", {}, h("tr", {}, cancel ? h("th", {}, h("span", { class: "sr" }, "Cancel")) : null, h("th", {}, "STATE"), h("th", {}, "ORDER"), h("th", { class: "r" }, "PRICE"), h("th", { class: "r" }, "FILLED"), h("th", {}, "TIF"), h("th", {}, "ID"))),
    h("tbody", {}, ...list.map((o) => orderRow(o, cancel))),
  );
}

export function positionsTable(list: any[] | undefined, v: any): HTMLElement {
  if (!list?.length) return h("p", { class: "dim" }, "None.");
  return h(
    "table",
    { class: "dense sw-table" },
    h("thead", {}, h("tr", {}, h("th", {}, "SYMBOL"), h("th", { class: "r" }, "QTY"), h("th", { class: "r" }, "AVG"), h("th", { class: "r" }, "LAST"), h("th", { class: "r" }, "CHG"))),
    h(
      "tbody",
      {},
      ...list.map((p: any) =>
        h(
          "tr",
          {},
          h("td", {}, p.shown, p.named ? h("div", { class: "small dim" }, p.named) : null),
          h("td", { class: "r" }, num(qty(p.long - p.short), v?.src?.positions)),
          h("td", { class: "r" }, p2(p.average)),
          h("td", { class: "r" }, p.last != null ? num(p2(p.last), v?.src?.quote) : "—", p.last != null ? h("div", { class: "small dim" }, quoteSaid(p, v).text) : ""),
          h("td", { class: `r ${p.net_change > 0 ? "up" : p.net_change < 0 ? "down" : ""}` }, p2(p.net_change)),
        ),
      ),
    ),
  );
}

export function stepResult(status: string | null | undefined, answered: boolean): { word: string; kind: "good" | "bad" | "warn" } {
  if (!answered) return { word: "No answer yet", kind: "warn" };
  if (status === "ok") return { word: "OK", kind: "good" };
  if (status === "refused") return { word: "Refused", kind: "bad" };
  if (status === "not_sent") return { word: "Not sent", kind: "warn" };
  return { word: "Unclear", kind: "warn" };
}

export function journalView(list: any[] | undefined, watched?: { times: number; last: string } | null): HTMLElement {
  const folded = watched?.times ? h("p", { class: "small dim" }, `Watched ${watched.times} times for an unclear send, last at ${String(watched.last).replace(/ New York$/, "")}.`) : null;
  if (!list?.length) return h("div", {}, folded, h("p", { class: "dim" }, "No step yet."));
  return h(
    "div",
    {},
    folded,
    h("div", { class: "sw-steps-head small dim" }, h("span", {}, "TIME (NEW YORK)"), h("span", {}, "STEP"), h("span", {}, "WHAT"), h("span", {}, "RESULT")),
    h(
      "ol",
      { class: "sw-steps" },
      ...list.map((s: any) => {
        const r = stepResult(s.status, !!s.answered);
        return h(
          "li",
          { class: `sw-step ${s.status === "unclear" ? "is-unclear" : ""}` },
          h("span", { class: "small" }, String(s.at ?? "").replace(/ New York$/, "")),
          h("span", {}, s.kind),
          h("span", { class: "small" }, `${s.what} · account ${s.account}`, s.order_id ? h("div", { class: "dim" }, `order ${s.order_id}${s.state ? `, ${s.state}` : ""}`) : null),
          h(
            "span",
            { class: "small", title: s.http ? `Schwab's answer code: ${s.http}` : "" },
            h("strong", { class: r.kind }, r.word),
            s.answer ? h("div", { class: "sw-words" }, s.answer) : null,
          ),
        );
      }),
    ),
  );
}

export function instrumentView(i: any, v: any): HTMLElement {
  if (!i) return h("p", { class: "dim" }, "Type a symbol, e.g. SCHB.");
  const o = i.option;
  const qte = i.quote;
  const big = o ? `${o.underlying} ${o.expiration} ${o.strike} ${o.put_call}` : i.shown;
  const sale = i.sale ? note(i.sale, "info") : null;
  const stopKind = i.sale ? "warn" : "bad";
  const heldLine = i.held
    ? h(
        "div",
        { class: "small" },
        "Held: ",
        num(`${qty(i.held.long)} ${o ? "contracts" : "shares"}`, v?.src?.positions),
        i.held.working_sell ? `, ${qty(i.held.working_sell)} already working to sell (${qty(i.held.free)} free)` : "",
        i.held.short ? ` · short ${qty(i.held.short)}` : "",
      )
    : null;
  if (i.problem) return h("div", {}, h("div", { class: "sw-big" }, big), note(`Schwab's quote for ${i.shown} could not be read: ${i.problem}`, stopKind), heldLine, sale);
  if (i.known === false) return h("div", {}, h("div", { class: "sw-big" }, big), note(i.cannot ?? `Schwab does not know ${i.shown}`, stopKind), heldLine, sale);
  const said = qte ? quoteSaid(qte, v) : null;
  return h(
    "div",
    {},
    h("div", { class: "sw-big" }, big, i.name && !o ? h("span", { class: "sw-name" }, ` · ${i.name}`) : null),
    o ? h("div", { class: "small" }, `${i.shown} · expires in ${o.days} days · 1 contract = 100 shares`) : null,
    i.kind || i.exchange || (o && i.underlying_name)
      ? h("div", { class: "sw-where" }, num([o && i.underlying_name ? `on ${i.underlying_name}` : null, i.kind, i.exchange].filter(Boolean).join(" · "), i.src ?? v?.src?.quote))
      : i.known
        ? h("div", { class: "small dim" }, "Schwab gave no type or exchange for it.")
        : null,
    i.cannot ? note(i.cannot, stopKind) : null,
    i.ask ? note(i.ask, "warn") : null,
    heldLine,
    sale,
    qte && (qte.bid || qte.ask || qte.last)
      ? h(
          "div",
          { class: "small" },
          "Buyers pay (bid) ",
          num(p2(qte.bid), v?.src?.quote),
          " · Sellers ask (ask) ",
          num(p2(qte.ask), v?.src?.quote),
          " · Last trade ",
          num(p2(qte.last), v?.src?.quote),
          said!.warn ? h("span", { class: "warn" }, ` · ${said!.text} · ${ELSEWHERE}`) : ` · ${said!.text}`,
        )
      : i.known
        ? note(`Schwab knows ${i.shown} but shows no buyers' or sellers' price for it right now (a closed market or a halt).`, "warn")
        : null,
  );
}

export function schwabTradingPanel(): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const load = async () => {
    const r = await get("/api/schwab/ticket/trading");
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    const older = h("div", {}, ...((r.data.older ?? []) as string[]).map((w) => note(w, "warn")));
    if (r.data.on) {
      const off = toggle({
        name: "Schwab trading",
        label: "Schwab trading",
        on: true,
        real: true,
        onToggle: async () => {
          const r1 = await post("/api/schwab/ticket/trading", { on: false });
          clear(msg, note(errorOf(r1) ?? "Schwab trading is off.", errorOf(r1) ? "bad" : "good"));
          void load();
        },
      });
      return clear(
        body,
        older,
        h("p", {}, off),
        h("p", {}, "Schwab orders can be sent from the Schwab ticket."),
        h("p", { class: "sw-setup-acts" }, h("a", { class: "button real", "data-nav": "1", href: "/schwab-ticket" }, "Open Schwab ticket")),
      );
    }
    const pw = h("input", { type: "password", autocomplete: "current-password" }) as HTMLInputElement;
    const on = h("button", { type: "button", class: "real" }, "Turn on");
    const turnOn = async (p: Proof) => {
      const r1 = await post("/api/schwab/ticket/trading", { on: true, ...p });
      pw.value = "";
      clear(msg, note(errorOf(r1) ?? "Schwab trading is on.", errorOf(r1) ? "bad" : "good"));
      if (r1.status === 403 || r1.status === 429) return pw.focus();
      void load();
    };
    on.addEventListener("click", () => turnOn({ password: pw.value }));
    clear(
      body,
      older,
      h("p", {}, toggle({ name: "Schwab trading", label: "Schwab trading", on: false, real: true, onToggle: () => pw.focus() })),
      h("p", {}, "Off: the Schwab ticket shows and prepares but sends nothing; Cancel works."),
      h("label", { class: "sw-pw" }, h("span", { class: "label" }, "Screen password (the one you log in to this terminal with)"), pw),
      h("p", { class: "sw-setup-acts" }, on, tapButtons("schwab_trading_on", turnOn, msg)),
    );
  };
  void load();
  return panelHint(
    "SCHWAB TRADING",
    "Real money at Schwab. Off after install (Cancel still works). Enabling requires your screen password; disabling is one tap.",
    body,
    msg,
  );
}

const SCHWAB_JOURNAL_CLEAR_KEY = "station.ticket.cleared.schwab.journal";

const journalRowKey = (s: any): string =>
  s?.id != null && String(s.id).trim() !== ""
    ? String(s.id)
    : `${String(s?.at ?? s?.ts ?? "")}:${String(s?.kind ?? s?.action ?? "")}:${String(s?.symbol ?? s?.what ?? "")}`;

export async function schwabTicketPage(root: HTMLElement, o: { onView?: (v: any) => void; /** As F3Opts has it. */ onRead?: (ok: boolean) => void; /** A draft put its order in the form. */ onFill?: (symbol: string, side: "BUY" | "SELL") => void; /** The three as F3Opts has them. */ compact?: boolean; notes?: HTMLElement; held?: HTMLElement } = {}) {
  const compact = o.compact === true;
  const q = new URLSearchParams(location.search);
  let option = q.get("option") === "1";
  let symbol = (q.get("symbol") ?? "").trim();
  let account = localStorage.getItem(ACCOUNT_KEY) ?? "";
  let confirmId: string | null = null;
  let confirmAt = 0;
  let confirmFor = 60;
  let tick: number | null = null;
  let viewTimer: number | null = null;
  let view: any = null;

  const acctBox = h("label", { class: "row sw-acct" });
  const confirmSays = h("p", { class: "small sw-confirm-says", "aria-live": "polite" }, "Preview first.");
  let named: any = null;
  let namedFor = "";
  let namedTimer: number | null = null;
  const namedKept = new Map<string, { at: number; data: any }>();
  let readSeq = 0;
  let lastLists: { at: number; v: any } | null = null;
  const viewFor = (typed: string) => (view?.instrument && sameSymbol(view.instrument.symbol, typed) ? view.instrument : null);
  const instrument = h("div", { class: "sw-inst" });
  const instNotes = h("div", {});
  const optName = h("div", {});
  const unclearBox = h("div", { role: "alert" });
  const out = h("div", { class: compact ? "qt-answer" : null, "aria-live": "polite" });
  const right = h("div", { class: "sw-account" }, note("Reading Schwab…"));
  const drafts = h("div", {});
  const journal = h("div", {});

  const symInput = h("input", { name: "symbol", value: option ? "" : symbol, autocomplete: "off", autocapitalize: "characters", placeholder: "e.g. SCHB", maxlength: "10" }) as HTMLInputElement;
  const sideBuy = h("input", { type: "radio", name: "side", value: "BUY", checked: q.get("side") !== "SELL" }) as HTMLInputElement;
  const sideSell = h("input", { type: "radio", name: "side", value: "SELL", checked: q.get("side") === "SELL" }) as HTMLInputElement;
  const buyWord = h("span", {}, " BUY");
  const sellWord = h("span", {}, " SELL");
  const qtyInput = h("input", { name: "quantity", type: "number", min: "1", step: "1", inputmode: "numeric", value: "1", "aria-label": "Quantity" }) as HTMLInputElement;
  const qtyWord = h("span", {}, "Shares ");
  const typeSel = h("select", { name: "order_type", "aria-label": "Order type" }, h("option", { value: "LIMIT" }, "LIMIT"), h("option", { value: "MARKET" }, "MARKET")) as HTMLSelectElement;
  const limitInput = h("input", { name: "limit", inputmode: "decimal", autocomplete: "off", placeholder: "0.00", "aria-label": "Limit price" }) as HTMLInputElement;
  const limitLabel = h("label", { class: "row limit-label" }, "Limit ", limitInput);
  const trackBtn = h(
    "button",
    {
      type: "button",
      class: "mini limit-track-btn",
      "aria-pressed": "false",
      title: "Check live quote every 3s and update Limit automatically",
    },
    "Track price",
  ) as HTMLButtonElement;
  const liveSyncBtn = h(
    "button",
    {
      type: "button",
      class: "mini limit-sync-btn",
      hidden: true,
      title: "Update Limit to live price and re-preview",
    },
    "",
  ) as HTMLButtonElement;
  const limitRow = h("div", { class: "limit-row" }, limitLabel, h("div", { class: "limit-track-bar" }, trackBtn, liveSyncBtn));
  let trackOn = loadTrackPrice();
  let fq: Fresh | null = null;
  let fqSym = "";
  let fqAsking = false;
  let trackTimer: number | null = null;
  const trackedNow = () => {
    if (option || typeSel.value !== "LIMIT") return null;
    const s = symInput.value.trim().toUpperCase();
    if (!s) return null;
    return pickTrackedQuote(fqSym === s ? fq : null, sideSell.checked ? "sell" : "buy", viewFor(s)?.quote);
  };
  function paintTrack() {
    const tracked = trackOn ? trackedNow() : null;
    trackButtons({
      track: trackBtn,
      sync: liveSyncBtn,
      limit: limitInput,
      compact,
      show: !option && typeSel.value === "LIMIT",
      on: trackOn,
      moved: tracked && confirmId !== null && !onItsWay && tracked.text !== limitInput.value.trim() ? tracked.text : null,
    });
  }
  function applyTrackedPrice() {
    if (trackOn && !option && typeSel.value === "LIMIT" && !confirmId && !onItsWay) {
      const tracked = trackedNow();
      if (tracked) limitIsFor(form);
      if (tracked && limitInput.value !== tracked.text) {
        limitInput.value = tracked.text;
        shape();
        if (view && (view.account?.key ?? account) === account) o.onView?.(view);
      }
    }
    paintTrack();
  }
  async function readTrackQuote() {
    if (!root.isConnected) {
      if (trackTimer !== null) clearInterval(trackTimer);
      trackTimer = null;
      return;
    }
    if (!trackOn || option || typeSel.value !== "LIMIT") return;
    const s = symInput.value.trim().toUpperCase();
    if (!s || fqAsking) return;
    fqAsking = true;
    const f = await readFresh(s, 4000);
    fqAsking = false;
    if (!root.isConnected || s !== symInput.value.trim().toUpperCase()) return;
    fq = f;
    fqSym = s;
    applyTrackedPrice();
  }
  function syncTrackTimer() {
    if (trackOn && !option && typeSel.value === "LIMIT") {
      if (trackTimer === null) trackTimer = window.setInterval(() => void readTrackQuote(), 3000);
    } else if (trackTimer !== null) {
      clearInterval(trackTimer);
      trackTimer = null;
    }
  }
  const fracLine = h("p", { class: "small sw-frac", hidden: true }, FRACTION_MARKET);
  const tifSel = h("select", { name: "duration", "aria-label": "Time in force" }, h("option", { value: "DAY" }, "DAY"), h("option", { value: "GTC" }, "GTC")) as HTMLSelectElement;
  const meets = h("p", { class: "small", hidden: true });
  const previewBtn = h("button", { type: "submit" }, "Preview") as HTMLButtonElement;
  const confirmBtn = h("button", { type: "button", class: "primary live", disabled: true }, "Confirm at SCHWAB") as HTMLButtonElement;
  const actions = h("div", { class: "actions" }, previewBtn, confirmBtn);
  const typeRow = h("label", { class: "row" }, "Type ", typeSel);
  const tifRow = h("label", { class: "row" }, "Time in force ", tifSel);
  const noLimit = h("p", { class: "small dim ot-nolimit", hidden: true }, "A MARKET order has no limit.");
  // As values() reads the form for the Preview.
  const kind: TypeLine | null = compact
    ? typeLine(() => {
        const v = values();
        return { type: v.order_type, when: v.duration === "GTC" ? "regular hours, GTC" : "regular hours" };
      }, acctBox, typeRow, tifRow, instrument)
    : null;
  const form = h(
    "form",
    { class: "ticket sw-form" },
    ...(kind ? [] : [h("div", { class: "ticket-top" }, hint(HELP, "Schwab's ticket"), actions), acctBox]),
    h("label", { class: "row sym-row sw-sym", hidden: option }, "Symbol ", symInput),
    optName,
    h("div", { class: "seg ot-sides", role: "radiogroup", "aria-label": "Side" }, h("label", {}, sideBuy, buyWord), h("label", {}, sideSell, sellWord)),
    h("label", { class: "row" }, qtyWord, qtyInput),
    ...(kind ? [noLimit, limitRow, kind.el, actions, confirmSays, fracLine, meets] : [typeRow, fracLine, limitRow, tifRow, meets]),
  ) as HTMLFormElement;

  let fracHeld = false;
  let tg: ReturnType<typeof attachTicketGuards> | null = null;
  function shape() {
    buyWord.textContent = option ? " BUY TO OPEN" : " BUY";
    sellWord.textContent = option ? " SELL TO CLOSE" : " SELL";
    qtyWord.textContent = option ? "Contracts " : "Shares ";
    qtyInput.min = qtyInput.step = option ? "1" : "0.0001";
    qtyInput.inputMode = option ? "numeric" : "decimal";
    (typeSel.querySelector('option[value="MARKET"]') as HTMLOptionElement).disabled = option;
    if (option) typeSel.value = "LIMIT";
    // Schwab accepts fractional stock quantities at MARKET only.
    const frac = isFraction(option, qtyInput.value);
    if (frac) typeSel.value = "MARKET";
    else if (fracHeld) typeSel.value = "LIMIT";
    fracHeld = frac;
    typeSel.disabled = frac;
    fracLine.hidden = !frac;
    limitRow.hidden = typeSel.value !== "LIMIT";
    limitLabel.hidden = limitRow.hidden;
    noLimit.hidden = !limitRow.hidden;
    kind?.say();
    syncTrackTimer();
    paintTrack();
    const qte = viewFor(option ? symbol : symInput.value.trim().toUpperCase())?.quote;
    meets.hidden = typeSel.value !== "MARKET";
    const said = qte ? quoteSaid(qte, view) : null;
    meets.classList.toggle("warn", !said || said.warn);
    // The compact form's quote box, which says it too, is behind the "⋯".
    meets.textContent = said
      ? `A market order buys from sellers at their price (ask ${p2(qte?.ask)}) or sells to buyers at theirs (bid ${p2(qte?.bid)}): Schwab's prices, ${said.text}${compact && said.warn ? ` · ${ELSEWHERE}` : ""}.`
      : "Schwab shows no buyers' or sellers' price for this symbol now: a market buy cannot be previewed, and what a market sale would get is not known.";
    tg?.refresh();
  }

  function values() {
    return {
      symbol: option ? symbol : symInput.value,
      option,
      side: sideSell.checked ? "SELL" : "BUY",
      quantity: qtyInput.value,
      order_type: typeSel.value,
      limit: limitInput.value,
      duration: tifSel.value,
    };
  }

  tg = attachTicketGuards({
    broker: "schwab",
    live: true,
    form,
    sym: symInput,
    qty: qtyInput,
    limit: limitInput,
    getSide: () => (sideSell.checked ? "SELL" : "BUY"),
    getType: () => (typeSel.value === "MARKET" ? "MARKET" : "LIMIT"),
    getOption: () => option,
    getEntryFallback: () => {
      const qte = viewFor(option ? symbol : symInput.value.trim().toUpperCase())?.quote;
      const raw = sideSell.checked ? (qte?.bid ?? qte?.last) : (qte?.ask ?? qte?.last);
      const n = Number(raw);
      return Number.isFinite(n) && n > 0 ? n : null;
    },
    onAutoQty: () => shape(),
    onStopChange: () => stopConfirm(true),
    folded: compact,
  });
  if (kind) {
    kind.more.append(tg.box);
    form.append(tg.says, ...(o.notes ? [o.notes] : []));
  } else form.append(tg.box);

  function stopConfirm(tellServer: boolean, says = "Preview first.") {
    if (confirmId && tellServer) void post("/api/schwab/ticket/end", {});
    confirmId = null;
    if (tick !== null) clearInterval(tick);
    tick = null;
    confirmBtn.disabled = true;
    confirmBtn.hidden = false;
    confirmBtn.textContent = "Confirm at SCHWAB";
    confirmSays.textContent = says;
    paintTrack();
  }

  function startConfirm(id: string, secs: number, what?: string) {
    if (what) confirmSays.textContent = `Confirm sends: ${what}`;
    confirmId = id;
    confirmAt = Date.now();
    confirmFor = secs;
    confirmBtn.disabled = false;
    paintTrack();
    const step = () => {
      const left = confirmFor - (Date.now() - confirmAt) / 1000;
      if (left <= 0 || !root.isConnected) {
        stopConfirm(false);
        if (root.isConnected) out.prepend(note(`The 60 seconds ran out at ${nyClock(new Date(confirmAt + confirmFor * 1000).toISOString())} New York: Preview again.`, "warn"));
        return;
      }
      confirmBtn.textContent = countdown(left);
    };
    step();
    tick = window.setInterval(step, 250);
  }

  form.addEventListener("input", () => {
    stopConfirm(true);
    shape();
  });
  limitInput.addEventListener("input", () => {
    if (trackOn) {
      trackOn = false;
      saveTrackPrice(false);
      syncTrackTimer();
      paintTrack();
    }
  });
  for (const r of [sideBuy, sideSell]) r.addEventListener("change", () => applyTrackedPrice());
  tifSel.addEventListener("change", () => kind?.say());
  trackBtn.addEventListener("click", () => {
    trackOn = !trackOn;
    saveTrackPrice(trackOn);
    syncTrackTimer();
    applyTrackedPrice();
    if (trackOn) void readTrackQuote();
  });
  liveSyncBtn.addEventListener("click", () => {
    if (onItsWay) return;
    const tracked = trackedNow();
    if (!tracked) return;
    const hadConfirm = confirmId !== null;
    stopConfirm(true);
    limitInput.value = tracked.text;
    limitIsFor(form);
    shape();
    if (view && (view.account?.key ?? account) === account) o.onView?.(view);
    paintTrack();
    if (hadConfirm) void preview(false);
  });
  symInput.addEventListener("change", () => {
    symbol = symInput.value.trim().toUpperCase();
    void readNamed(symbol);
    void read();
  });
  symInput.addEventListener("input", () => {
    if (namedTimer !== null) clearTimeout(namedTimer);
    const typed = symInput.value.trim().toUpperCase();
    if (typed.length < 2) return;
    namedTimer = window.setTimeout(() => void readNamed(typed), 500);
  });

  async function readNamed(sym: string) {
    namedFor = sym;
    if (!sym) {
      named = null;
      return drawInstrument();
    }
    const kept = namedKept.get(sym);
    let data: any;
    if (kept && Date.now() - kept.at < NAME_KEEP_MS) data = kept.data;
    else {
      const r = await get(`/api/schwab/ticket/instrument?symbol=${encodeURIComponent(sym)}${option ? "&option=1" : ""}`);
      const err = errorOf(r);
      data = err ? { symbol: sym, shown: sym, problem: err } : r.data;
      if (!err && !data.problem) namedKept.set(sym, { at: Date.now(), data });
    }
    if (sym !== namedFor || sym !== (option ? symbol : symInput.value.trim().toUpperCase())) return;
    named = data;
    drawInstrument();
  }

  async function preview(sure: boolean) {
    stopConfirm(true);
    if (!account) return clear(out, note("Pick the Schwab account first.", "bad"));
    const t = ticketOf(values());
    if (typeof t === "string") return clear(out, note(t, "bad"));
    clear(out, note("Asking Schwab's preview…"));
    previewBtn.disabled = true;
    const stop = tg!.stopValue();
    const pBody: Record<string, unknown> = { account, ticket: t, sure };
    if (stop && !option) pBody.stop_price = stop;
    const r = await post("/api/schwab/ticket/preview", pBody);
    previewBtn.disabled = false;
    if (account !== pBody.account || JSON.stringify(ticketOf(values())) !== JSON.stringify(t)) return clear(out, note("The order changed while Schwab was reading it: Preview again.", "warn"));
    const err = errorOf(r);
    if (err) return clear(out, note(err, "bad"));
    const d = r.data;
    if (d.ask_sure)
      return clear(
        out,
        h(
          "div",
          { class: "note warn" },
          d.ask_sure,
          " ",
          h("button", { type: "button", onclick: () => preview(account === pBody.account && JSON.stringify(ticketOf(values())) === JSON.stringify(t)) }, "Yes, preview"),
          " ",
          h("button", { type: "button", class: "quiet", onclick: () => clear(out) }, "No"),
        ),
      );
    if (d.refused) return clear(out, note(`Not previewed: ${d.refused}`, "bad"));
    clear(out, previewView(d));
    if (d.preview?.confirm) startConfirm(d.preview.confirm, d.confirm_for ?? 60, `${d.preview.what} · account ${d.account_words ?? d.preview.account}`);
    else if (d.preview?.preview_only) {
      stopConfirm(false, d.preview.preview_only);
      confirmBtn.hidden = true;
    } else stopConfirm(false, "Schwab would refuse this order: nothing to confirm. Change it and Preview again.");
  }

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    void preview(false);
  });

  confirmBtn.addEventListener("click", async () => {
    const t = ticketOf(values());
    const id = confirmId;
    if (typeof t === "string" || typeof t.quantity === "string" || !id) return;
    stopConfirm(false);
    confirmBtn.textContent = "Sending…";
    onItsWay = true;
    const stop = tg!.stopValue();
    const cBody: Record<string, unknown> = { account, ticket: t, confirm: id };
    if (stop && !option) cBody.stop_price = stop;
    const r = await post("/api/schwab/ticket/confirm", cBody).finally(() => (onItsWay = false));
    confirmBtn.textContent = "Confirm at SCHWAB";
    emitOrdersChanged();
    const err = confirmError(r);
    if (err) {
      out.prepend(note(err, "bad"));
      return void read();
    }
    const d = r.data;
    if (d.refused && d.confirm_left > 0) {
      startConfirm(id, d.confirm_left, confirmSays.textContent?.replace(/^Confirm sends: /, ""));
      return out.prepend(note(d.refused, "warn"));
    }
    if (d.refused) return out.prepend(note(`Not sent: ${d.refused}`, "bad"));
    const p = d.placed ?? {};
    const kind = p.status === "placed" ? "good" : p.status === "unclear" ? "warn" : "bad";
    const head =
      p.status === "placed"
        ? `Sent: order ${p.order_id}${p.read ? `, read back ${p.read.status}` : ", not read back yet"}.`
        : p.ran_out_at
          ? `Not sent: the 60 seconds ran out at ${nyClock(p.ran_out_at)} New York, before the send began. Preview again.`
          : p.status === "not_sent"
            ? `Not sent: ${p.words}`
            : p.words;
    clear(
      out,
      note(head, kind),
      p.journal_failed ? note(p.journal_failed, "bad") : null,
      p.found?.length ? panel("Possibly this one", orderTable(p.found)) : null,
    );
    if (fromDraft != null) {
      await post("/api/schwab/ticket/draft/dismiss", { id: fromDraft });
      fromDraft = null;
    }
    void read();
  });

  async function cancel(o: any) {
    const r = await post("/api/schwab/ticket/cancel", { account, order_id: o.id });
    const err = errorOf(r);
    if (err) return out.prepend(note(err, "bad"));
    if (r.data.refused) return out.prepend(note(r.data.refused, "bad"));
    const ask = h(
      "div",
      { class: "note warn" },
      r.data.question,
      " ",
      h(
        "button",
        {
          type: "button",
          class: "primary live",
          onclick: async () => {
            ask.remove();
            onItsWay = true;
            const y = await post("/api/schwab/ticket/cancel/confirm", { account, order_id: o.id, confirm: r.data.confirm }).finally(() => (onItsWay = false));
            emitOrdersChanged();
            const e2 = confirmError(y);
            const c = y.data?.cancelled ?? {};
            out.prepend(
              e2
                ? note(e2, "bad")
                : y.data.refused
                  ? note(y.data.refused, "bad")
                  : note(c.status === "cancelled" ? `Cancelled order ${c.order_id}: read back CANCELED.` : c.words, c.status === "cancelled" ? "good" : "warn"),
            );
            void read();
          },
        },
        "Yes",
      ),
      " ",
      h("button", { type: "button", class: "quiet", onclick: () => ask.remove() }, "No"),
    );
    out.prepend(ask);
  }

  let fromDraft: number | null = null;
  function fill(d: any) {
    fromDraft = d.id;
    option = !!d.option;
    symbol = d.symbol;
    symInput.value = option ? "" : d.symbol;
    (form.querySelector(".sw-sym") as HTMLElement).hidden = option;
    sideBuy.checked = d.side !== "SELL";
    sideSell.checked = d.side === "SELL";
    if (!option) o.onFill?.(d.symbol, d.side === "SELL" ? "SELL" : "BUY");
    qtyInput.value = String(d.quantity);
    tg?.asTyped();
    typeSel.value = d.order_type;
    limitInput.value = d.limit_price ?? "";
    limitIsFor(form, d.symbol);
    tifSel.value = d.duration;
    stopConfirm(true);
    fracHeld = false;
    shape();
    clear(out, note("Filled in from ASKJ's ticket. Check it, then Preview; nothing is sent until you Confirm.", "info"));
    void read();
  }

  function drawInstrument() {
    const typed = option ? symbol : symInput.value.trim().toUpperCase();
    const i = viewFor(typed) ?? (named && sameSymbol(named.symbol, typed) ? named : null);
    clear(instrument, typed || option ? instrumentView(i, view) : h("p", { class: "dim" }, "Type a symbol, e.g. SCHB."));
    clear(optName, option ? instrument.querySelector<HTMLElement>(".sw-big") : null);
    // The facts are behind the column's "⋯"; what it warns of never is.
    if (compact) clear(instNotes, ...instrument.querySelectorAll<HTMLElement>(".note"));
    shape();
  }

  let autoSkippedSchwab = "";
  /** An account hidden on Setup is not offered, unless the ticket is on it. */
  function acctOptions(v: any): HTMLElement[] {
    const sh = shownNow();
    const all: any[] = v.accounts ?? [];
    const offer = all.filter((a: any) => a.key === v.account?.key || !hides(sh, "Schwab", `schwab:${a.key}`));
    return [
      v.pick ? h("option", { value: "", selected: true, disabled: true }, "Pick the account") : null,
      ...(offer.length ? offer : all).map((a: any) => {
        const on = a.key === v.account?.key;
        return h("option", { value: a.key, selected: on }, acctWords(on ? v.account : a));
      }),
    ].filter((x): x is HTMLElement => !!x);
  }
  void loadShown();
  const offShown = onShown(() => {
    const sel = acctBox.querySelector("select.sw-acct-sel") as HTMLSelectElement | null;
    if (!sel || !view) return;
    if (!acctBox.isConnected) return offShown();
    const was = sel.value;
    clear(sel, ...acctOptions(view));
    if ([...sel.options].some((o) => o.value === was)) sel.value = was;
  });

  function drawAccount() {
    const v = view;
    if (!v) return;
    const sh = shownNow();
    const activeKey = v.account?.key ? String(v.account.key) : "";
    if (activeKey && !hides(sh, "Schwab", `schwab:${activeKey}`)) autoSkippedSchwab = "";
    else if (activeKey && activeKey !== autoSkippedSchwab) {
      const visible = (v.accounts ?? []).find((a: any) => !hides(sh, "Schwab", `schwab:${a.key}`));
      if (visible) {
        autoSkippedSchwab = activeKey;
        account = String(visible.key);
        localStorage.setItem(ACCOUNT_KEY, account);
        stopConfirm(true);
        o.onView?.(null);
        void read();
        return;
      }
    }
    if (v.pick || v.accounts?.length > 1) {
      const sel = h("select", { class: "sw-acct-sel" }, ...acctOptions(v)) as HTMLSelectElement;
      sel.addEventListener("change", () => {
        account = sel.value;
        localStorage.setItem(ACCOUNT_KEY, account);
        stopConfirm(true);
        o.onView?.(null);
        void read();
      });
      clear(acctBox, "Account ", sel);
    } else clear(acctBox, ...(v.account ? ["Account ", h("strong", {}, acctWords(v.account))] : []));
    if (v.account && noCash(v.account)) say("schwab.no-cash", `Schwab ${v.account.masked} has no cash to trade with.`);
    previewBtn.disabled = !!v.pick;
    if (v.pick) return clear(right, note("Pick the Schwab account this device trades in (above). Nothing is read or previewed until you do.", "warn"));
    if (v.problem) return drawHeld(v.problem);
    lastLists = { at: Date.now(), v };
    clear(right, ...lists(v));
    drawDrafts(v);
  }

  function workingRow(o: any, v: any): HTMLElement {
    const type = String(o.order_type ?? "");
    const words = `${String(o.instruction ?? "").replace(/_/g, " ")} ${qty(o.quantity)} ${o.shown ?? o.symbol}, ${type === "MARKET" ? type : `${type} ${p2(o.price)}`}, ${o.duration === "GOOD_TILL_CANCEL" ? "GTC" : o.duration}`;
    const state = String(o.status ?? "").toLowerCase().replace(/_/g, " ");
    const filled = o.filled ? ` · filled ${qty(o.filled)}${o.fill_price ? ` at ${p2(o.fill_price)}` : ""}` : "";
    const btn = o.cancelable ? h("button", { type: "button", class: "mini", "aria-label": `Cancel: ${words}`, onclick: () => cancel(o) }, "Cancel") : null;
    return shortRow("sw-row", { id: o.id, words, state, working: state === "working", src: v?.src?.orders }, option ? "" : symInput.value.trim().toUpperCase(), btn, [filled]);
  }

  function lists(v: any): HTMLElement[] {
    if (compact) {
      const working: any[] = v.working ?? [];
      const cut = v.orders_cut ? note("Not every order could be read: one still working to sell may be missing here.", "warn") : null;
      return cut || working.length ? [h("div", { class: "sw-own" }, cut, ...working.map((o) => workingRow(o, v)))] : [];
    }
    return [
      panel("Working orders", v.orders_cut ? note("Not every order could be read: one still working to sell may be missing here.", "warn") : null, orderTable(v.working ?? [], cancel)),
      panel("Today's orders", orderTable(v.today ?? [])),
      panel("Positions", positionsTable(v.positions, v)),
    ];
  }

  function drawJournal() {
    if (compact) return clear(journal);
    if (!view) return;
    const wm = loadCleared(SCHWAB_JOURNAL_CLEAR_KEY);
    const all: any[] = Array.isArray(view.journal) ? view.journal : [];
    const shownRows = all.filter((s) => !isClearedId(journalRowKey(s), wm));
    const clearBtn = shownRows.length
      ? h(
          "button",
          {
            type: "button",
            class: "mini quiet sw-clear-journal",
            title: "Hide old journal entries here (audit history stays in the database)",
            onclick: () => {
              markClearedIds(SCHWAB_JOURNAL_CLEAR_KEY, all.map(journalRowKey));
              drawJournal();
            },
          },
          "Clear old",
        )
      : null;
    clear(journal, h("section", { class: "panel" }, h("div", { class: "sw-journal-head" }, h("h2", {}, "Journal"), clearBtn), journalView(shownRows, view.watched)));
  }

  function drawHeld(why: string) {
    const kept = lastLists && sameSymbol(lastLists.v.account?.key, account) ? lastLists : null;
    if (!kept) return clear(right, note(why, "bad"));
    clear(right, note(heldWords(why, kept.at, Date.now()), "warn"), ...lists(kept.v));
  }

  function drawDrafts(v: any) {
    clear(
      drafts,
      v.drafts?.length
        ? panel(
            "Prepared by ASKJ (not sent)",
            ...v.drafts.map((d: any) =>
              h(
                "div",
                { class: "item" },
                h("span", { class: "violet" }, `${d.side} ${d.quantity} ${String(d.symbol).replace(/\s+/g, " ")} ${d.order_type}${d.limit_price ? ` ${d.limit_price}` : ""} ${d.duration}`),
                d.note ? h("span", { class: "violet small" }, d.note) : null,
                h("button", { type: "button", onclick: () => fill(d) }, "Fill ticket"),
                h("button", { type: "button", class: "quiet", onclick: async () => { await post("/api/schwab/ticket/draft/dismiss", { id: d.id }); void read(); } }, "Dismiss"),
              ),
            ),
          )
        : null,
    );
  }

  async function release(u: any): Promise<string | null> {
    const r = await post("/api/schwab/ticket/release", { id: u.id });
    const err = errorOf(r);
    if (err) return err;
    if (r.data.refused) {
      if (r.data.found?.length) out.prepend(panel("Possibly this one", orderTable(r.data.found)));
      return r.data.refused;
    }
    out.prepend(note(`Released: ${r.data.released}`, "good"));
    void read();
    return null;
  }

  async function read() {
    const p = new URLSearchParams();
    if (account) p.set("account", account);
    if (symbol) p.set("symbol", symbol);
    if (option) p.set("option", "1");
    const seq = ++readSeq;
    const asked = account;
    const r = await get(`/api/schwab/ticket?${p}`);
    if (seq !== readSeq || asked !== account) return;
    const err = errorOf(r);
    o.onRead?.(!err);
    if (err) return drawHeld(err);
    view = r.data;
    tg!.setView(view);
    o.onView?.(view);
    clear(
      unclearBox,
      view.trading_on === false ? note("Schwab trading is off: Preview and Confirm send nothing; Cancel of a working order works. Turn it on on Setup.", "warn") : null,
      view.limits_problem ? note(view.limits_problem, "bad") : null,
      unclearView(view.unclear, release),
    );
    drawJournal();
    if (view.signed_in === false) {
      clear(instrument);
      return clear(right, note(view.problem ?? "Schwab is signed out: sign in on Setup", "bad"));
    }
    drawInstrument();
    drawAccount();
  }

  const onVisible = () => {
    if (!document.hidden && root.isConnected) void read();
  };
  document.addEventListener("visibilitychange", onVisible);
  viewTimer = window.setInterval(() => {
    if (!root.isConnected) {
      if (viewTimer !== null) clearInterval(viewTimer);
      document.removeEventListener("visibilitychange", onVisible);
      stopConfirm(false);
      return;
    }
    if (!document.hidden) void read();
  }, VIEW_MS);

  shape();
  if (symbol) void readNamed(option ? symbol : symbol.toUpperCase());
  const rest = compact ? [instNotes, out, o.held, right, drafts] : [confirmSays, out, instrument, right, drafts, journal];
  clear(root, h("div", { class: "sw" }, unclearBox, tg!.banner, form, ...rest));
  await read();
}
