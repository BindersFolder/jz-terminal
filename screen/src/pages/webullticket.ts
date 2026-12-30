import { askYes } from "../asknow";
import { get, getWithin, post, errorOf, partsOk, ViewFeed, READ_MS } from "../api";
import { webullName } from "../webullname";
import { say } from "../notices";
import { hides, loadShown, onShown, shownNow, webullKey } from "../acctshown";
import { getSavedAccountForBroker } from "../activeBroker";
import { readFresh, readNightQuote, quoteOfNow, priceNow, sidePrice, type Fresh } from "../freshquote";
import { loadTrackPrice, pickTrackedQuote, saveTrackPrice } from "../trackprice";
import {
  Owner,
  freeze,
  lateHeld,
  lateArm,
  lateSaid,
  askedWords,
  orderNotice,
  previewAnswer,
  otherMode,
  armAnswer,
  sendAnswer,
  cancelAnswer,
  cancelPost,
  onPage,
  actionButtonOk,
  windowId,
  switchAnswer,
  switchRead,
  PREVIEW_UNUSABLE,
  ARM_UNUSABLE,
  LEAVE,
  HELD_ENDED,
  WAIT_WHOLE,
  sameAccount,
  type HeldReq,
  type OrderReq,
} from "../orderreq";
import { h, clear, note, num, hint } from "../ui";
import { feeLines } from "../feeline";
import { paperSwitch } from "./papersw";
import { toggle } from "../toggle";
import { CancelCells, type CancelAsk } from "../cancelcells";
import { tapButtons, type Proof } from "../keys";
import { attachTicketGuards } from "../ticketguard";
import { attachExitRow, exitReads, factLines, type ExitRowCtl } from "../exitrow";
import { accountWords, exitList, sellElsewhere, sellWhileOff } from "../exitlist";
import { tradingOff } from "../exitoff";
import type { ExitPlan } from "../exitapi";
import { detectInstrumentKind, getServerPhase, toWebullCryptoSymbol, workingOrderSessionForPhase, type OrderSession } from "../tradinghours";
import { PERCENT_HELP, CRYPTO_LINE, keepUnit, keptUnit, sendLine, offeredBy, mayReach, stillOpen, SELL_TYPED, SWITCH_NOT_ON, F3_TOUCHED, F3_CHANGED, CANCEL_NOT_NOW, type Offered, type SizeUnit, type F3Opts } from "./alpacaticket";
import { isClearedId, loadCleared, markClearedIds, type OrderPart, orderText, type PaintOrdersCounts, partly, shortRow, type PaintOrdersOpts, unsureOrder } from "../ticketclear";
import { limitIsFor, sizeStays } from "../stageorder";
import { hoursWords, trackButtons, typeLine, type TypeLine } from "../typeline";
import { padTicket, takesPad, type PadPress } from "../padpress";

/** How often the form reads its own quote, and how long it waits for one. */
const QUOTE_EVERY_MS = 2000;
const QUOTE_WAIT_MS = 4000;
export const PRICE_OLD = "The quote its size came from is no longer fresh: nothing was previewed. Preview again.";

export type WebullMode = "paper" | "live";

export const apiOf = (m: WebullMode) => (m === "live" ? "/api/webull/live" : "/api/webull");

export const WEBULL_OFF = "Webull paper trading is off: switch it on in Setup.";
export const WEBULL_LIVE_OFF = "Webull LIVE trading is off: switch it on in Setup, with your screen password.";
export const ACCESS_POLL_MS = 5000;
export const ACCESS_POLL_FOR_MS = 5 * 60_000;
export const LOOK_MS = 10_000;

let busy = false;
export const webullBusy = () => busy;

export interface WebullWant {
  symbol: string;
  side: "buy" | "sell";
  order_type: "market" | "limit";
  qty?: string;
  notional?: string;
  percent?: string;
  limit_price?: string;
  stop_price?: string;
  account_id?: string;
  session?: string;
  asset?: "crypto";
  exit?: ExitPlan;
}

export const WEBULL_CRYPTO_OFF = "Webull crypto is off for this mode: switch it on in Setup. A sale of coins held still goes.";
export const NOT_CRYPTO_ACCT = "The Preview named a stock account for a coin: no Send. Preview again.";

export const SESSION_HELP =
  "Regular: 9:30 am–4:00 pm (CORE). Extended: 4:00–9:30 am & 4:00–8:00 pm (ALL). Overnight: 8:00 pm–4:00 am Sun–Thu (NIGHT). Outside Regular: whole-share DAY LIMIT.";

export function wantOf(form: HTMLFormElement): WebullWant {
  const v = (n: string) => String((form.elements.namedItem(n) as HTMLInputElement | null)?.value ?? "").trim();
  const side = (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value === "sell" ? "sell" : "buy";
  const type = v("order_type") === "limit" ? "limit" : "market";
  const w: WebullWant = { symbol: v("symbol").toUpperCase(), side, order_type: type };
  // A coin goes to the crypto account Webull lists, 24/7: no session, no stock account.
  const crypto = form.dataset.asset === "crypto";
  if (form.dataset.unit === "percent") w.percent = v("percent");
  else if (crypto && form.dataset.unit === "dollars") w.notional = v("notional");
  else w.qty = v("qty");
  if (type === "limit") w.limit_price = v("limit_price");
  const stop = v("stop_price") || form.dataset.tgStop || "";
  if (stop) w.stop_price = stop;
  if (crypto) {
    w.asset = "crypto";
    return w;
  }
  const acct = v("account_id");
  if (acct) w.account_id = acct;
  const session = v("session");
  if (session === "extended" || session === "overnight") w.session = session;
  return w;
}

export function webullTradingSwitch(onChange?: () => void): HTMLElement {
  return paperSwitch(
    {
      path: "/api/webull/trading",
      cls: "wb-ask",
      name: "Webull paper trading",
      hint: "Sandbox paper money only (live is below). Off after install; on takes one confirm, off is one tap.",
      onLine: "Sandbox paper orders from the ticket (F3).",
      offLine: "Nothing is asked of Webull's sandbox host.",
      changeOn: "Webull paper trading is on.",
      changeOff: "Webull paper trading is off.",
      ask: "Turn Webull paper trading on? ",
      off: (ask, done) => tradingOff({ broker: "webull", mode: "paper", path: "/api/webull/trading", ask, done }),
    },
    onChange,
  );
}

export async function webullAccountTest(): Promise<{ ok: boolean; detail: string }> {
  const r = await post("/api/webull/test", {});
  const err = errorOf(r);
  if (err) return { ok: false, detail: `Sandbox accounts: ${err}` };
  return { ok: !!r.data.ok, detail: String(r.data.detail ?? "") };
}

export const ACCESS_HELP =
  "Approve in the Webull app within 5 min; lasts 15 days from last use. Token is stored locally and never logged.";

export const REPLACE_ASK =
  "Request new Webull access? The access approved now is replaced: Webull live data and live orders stop until you approve the new one in the Webull app. Until then no LIVE stop can sell.";

function accessPart(onChange: () => void): HTMLElement {
  const line = h("p", {});
  const msg = h("div", { "aria-live": "polite" });
  let polling = 0;
  let usable = false;
  const paint = (a: any) => {
    usable = !!a?.usable;
    // Its last day stays in view: after it no LIVE stop can sell.
    if (a?.warn && !a.last_day) say("webull.access-ends", String(a.warn));
    clear(line, num(String(a?.words ?? ""), a?.src), a?.last_day ? note(String(a.warn ?? ""), "warn") : null);
  };
  const poll = (started: number) => {
    const mine = ++polling;
    const look = async () => {
      if (mine !== polling || !line.isConnected) return;
      const r = await post(apiOf("live") + "/access/check", {});
      if (mine !== polling) return;
      const err = errorOf(r);
      if (err) {
        clear(msg, note(err, "bad"));
        if (/417|EXCEED|NO_AVAILABLE_DEVICE/.test(err)) return;
      } else {
        paint(r.data.access);
        if (r.data.access?.state !== "pending") return onChange();
      }
      if (Date.now() - started < ACCESS_POLL_FOR_MS) setTimeout(look, ACCESS_POLL_MS);
      else clear(msg, note("Not approved within 5 minutes: request access again.", "warn"));
    };
    setTimeout(look, ACCESS_POLL_MS);
  };
  const ask = h("button", { type: "button" }, "Request access") as HTMLButtonElement;
  ask.addEventListener("click", async () => {
    const kept = usable;
    if (kept && !(await askYes(REPLACE_ASK))) return;
    ask.disabled = true;
    const r = await post(apiOf("live") + "/access", kept ? { confirm: true } : {});
    ask.disabled = false;
    const err = errorOf(r);
    if (err) {
      clear(msg, note(err, "bad"));
      return onChange();
    }
    clear(msg);
    paint(r.data.access);
    if (r.data.access?.state === "pending") poll(Date.now());
  });
  const el = h("div", { class: "wb-access" }, line, h("p", {}, ask, " ", hint(ACCESS_HELP, "Webull access")), msg);
  return Object.assign(el, { paint, poll });
}

export function webullLivePanel(onChange?: () => void): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const path = apiOf("live") + "/trading";
  const access = accessPart(() => void load()) as HTMLElement & { paint: (a: any) => void; poll: (t: number) => void };
  let polled = false;
  const load = async () => {
    const r = await get(path);
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    access.paint(r.data.access);
    if (r.data.access?.state === "pending" && !polled) {
      polled = true;
      access.poll(Date.now());
    }
    const was = Number(r.data.cap);
    const cap = h("input", { type: "number", min: "1", step: "1", value: String(was), "aria-label": "Webull live limit in dollars" }) as HTMLInputElement;
    const capPw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password to raise the Webull limit" }) as HTMLInputElement;
    const step = (by: number) => {
      cap.value = String(Math.max(1, Math.floor(Number(cap.value) || was) + by));
    };
    const less = h("button", { type: "button", "aria-label": "Limit down $50" }, "−");
    less.addEventListener("click", () => step(-50));
    const more = h("button", { type: "button", "aria-label": "Limit up $50" }, "+");
    more.addEventListener("click", () => step(50));
    const setCap = async (proof?: Proof) => {
      const dollars = Math.floor(Number(cap.value));
      if (!(dollars >= 1)) return clear(msg, note("The limit is a whole number of dollars, 1 or more.", "bad"));
      if (dollars === was) return clear(msg, note("The limit is already $" + was + ".", "warn"));
      const raise = dollars > was;
      if (raise && !(await askYes("Raise the Webull live BUY limit from $" + was + " to $" + dollars + "? REAL MONEY."))) return;
      const r1 = await post(apiOf("live") + "/cap", raise ? { dollars, from: was, confirm: true, ...(proof ?? { password: capPw.value }) } : { dollars });
      capPw.value = "";
      clear(msg, note(errorOf(r1) ?? "Webull live limit is now $" + r1.data.cap + ".", errorOf(r1) ? "bad" : "good"));
      void load();
    };
    const setBtn = h("button", { type: "button", class: "real" }, "Set limit");
    setBtn.addEventListener("click", () => void setCap());
    const capTaps = tapButtons("webull_live_cap_raise", (p) => setCap(p), msg);
    const capLine = h("p", { class: "wb-cap" }, num("Limit per BUY: $" + r.data.cap + " ($" + r.data.cap_default + " until set; lowering is one tap, raising needs your screen password)", r.data.src), " ", less, " ", cap, " ", more, " ", setBtn, " ", capPw, capTaps);
    if (r.data.on) {
      const ask = h("div", { class: "xl-ask", hidden: true });
      const off = toggle({
        name: "Webull live trading",
        label: "Webull live trading",
        on: true,
        real: true,
        onToggle: tradingOff({
          broker: "webull",
          mode: "live",
          path,
          ask,
          done: async (r1, why, stops) => {
            const n = Number(r1.data?.working ?? 0);
            const s = Number(r1.data?.sending ?? 0);
            clear(msg, note(why ?? "Webull live trading is off." + stillOpen(n, s, "Webull"), why ? "bad" : n + s > 0 ? "warn" : "good"), ...stops);
            await load();
            onChange?.();
          },
        }),
      });
      return clear(body, h("p", {}, off), ask, h("p", {}, "Live stock orders from the ticket (F3), REAL MONEY."), capLine);
    }
    const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password for Webull live" }) as HTMLInputElement;
    const on = h("button", { type: "button", class: "real" }, "Turn on");
    const turnOn = async (proof?: Proof) => {
      if (!(await askYes("Turn Webull LIVE trading on? REAL MONEY."))) return;
      const r1 = await post(path, { on: true, confirm: true, ...(proof ?? { password: pw.value }) });
      pw.value = "";
      clear(msg, note(errorOf(r1) ?? "Webull live trading is on.", errorOf(r1) ? "bad" : "good"));
      if (r1.status === 403 || r1.status === 429) return pw.focus();
      await load();
      onChange?.();
    };
    on.addEventListener("click", () => void turnOn());
    const taps = tapButtons("webull_live_on", turnOn, msg);
    clear(
      body,
      h("p", {}, toggle({ name: "Webull live trading", label: "Webull live trading", on: false, real: true, onToggle: () => pw.focus() })),
      r.data.keys ? null : note("The live keys are not saved: station vendor-key webull-live", "warn"),
      h("label", { class: "wb-pw" }, h("span", { class: "label" }, "Screen password"), pw),
      h("p", {}, on, taps),
      capLine,
    );
  };
  void load();
  return h("div", { class: "wb-live-switch" }, h("h3", {}, "Webull live"), access, body, msg);
}

export { webullName };

/** The Webull account an order is in, named as the picker names it: the list holds every account of the mode. */
export const acctOf = (o: any, v?: any) => (o.account_id ? `account ${webullName(v, o.account_id)}` : "");

function cancelAsk(o: any, mode: WebullMode, v: any, offered: Offered): CancelAsk {
  return {
    key: `webull-${mode}-${o.id}`,
    question: `Cancel ${[o.words, acctOf(o, v)].filter(Boolean).join(" · ")}?`,
    yes: "Yes, cancel",
    live: mode === "live",
    named: o.words,
    // Posted only if, at that moment, signed in and the order still offered by the last whole read.
    send: async () => {
      const r = cancelPost(apiOf(mode) + "/cancel", { id: o.id }, () => offered(String(o.id)));
      return r ? cancelAnswer(await r) : note(CANCEL_NOT_NOW, "warn");
    },
  };
}

const cancellable = (o: any, mode: WebullMode) => o.working || (mode === "live" && o.status === "unclear");
/** Sending or unclear and not cancellable here: it may be at Webull, so it is always listed with its state. */
export const pendingRow = (o: any, mode: WebullMode) => !cancellable(o, mode) && (o.status === "sending" || o.status === "unclear");

function orderLine(o: any, cells: CancelCells | null, mode: WebullMode, v: any, offered: Offered, short?: PaintOrdersOpts["short"]): HTMLElement {
  const filled = o.filled_qty && o.filled_qty !== "0" ? ` · filled ${o.filled_qty}${o.filled_avg_price ? ` at ${o.filled_avg_price}` : ""}` : "";
  const sending = o.status === "sending";
  const cell = cancellable(o, mode) && !sending && cells ? cells.cell(cancelAsk(o, mode, v, offered)) : null;
  const acct = acctOf(o, v);
  const after: OrderPart[] = [`${filled}${acct ? ` · ${acct}` : ""}`, { warn: sending ? ` · ${mayReach("Webull")}` : "" }];
  if (short) return shortRow("wb-row", o, short.symbol, cell, after);
  return h("p", { class: "wb-row", "data-id": String(o.id) }, cell, cell ? " " : null, orderText(o.src, `${o.words} · `, unsureOrder(o) ? { warn: o.state || o.status } : String(o.state || o.status), ...after));
}

function doneLine(o: any, v?: any): HTMLElement {
  const state = String(o.state || o.status || "");
  const cancelled = /cancel/i.test(state);
  return h("p", { class: "wb-row dim" }, num([o.words, state, acctOf(o, v)].filter(Boolean).join(" · "), o.src), o.answer && !cancelled ? h("span", { class: "small" }, ` ${o.answer}`) : null);
}

export function paintOrders(
  list: HTMLElement,
  v: any,
  cells: CancelCells | null,
  all = false,
  mode: WebullMode = "paper",
  offered: Offered = () => list.isConnected,
  opts: PaintOrdersOpts = {},
): PaintOrdersCounts {
  const orders: any[] = v?.orders ?? [];
  const working = orders.filter((o) => cancellable(o, mode));
  const pending = orders.filter((o) => pendingRow(o, mode));
  const allRest = orders.filter((o) => !cancellable(o, mode) && !pendingRow(o, mode));
  const rest = opts.hideFinished ? [] : allRest.filter((o) => !isClearedId(o.id, opts.cleared)).slice(0, 5);
  const allCell =
    all && cells && working.length >= 2 ? cells.allCell(working.map((o) => cancelAsk(o, mode, v, offered)), "Cancel all mine", "of your Webull " + mode + " orders, in every account") : null;
  const emptyLine =
    working.length || pending.length || opts.hideFinished ? null : h("p", { class: "dim" }, "No Webull " + mode + " order of yours is working.");
  clear(
    list,
    allCell,
    emptyLine,
    ...working.map((o) => orderLine(o, cells, mode, v, offered, opts.short)),
    ...pending.map((o) => orderLine(o, cells, mode, v, offered, opts.short)),
    ...rest.map((o) => doneLine(o, v)),
  );
  for (const o of allRest) cells?.settled(`webull-${mode}-${o.id}`);
  cells?.done();
  return { working: working.length, pending: pending.length, rest: rest.length };
}

/** The last read's list kept, with no Cancel, while the ticket cannot be read now. */
export function paintKept(list: HTMLElement, v: any, why: string, mode: WebullMode, opts: PaintOrdersOpts = {}): PaintOrdersCounts {
  const counts = paintOrders(list, v, null, false, mode, () => list.isConnected, opts);
  list.prepend(note(`Webull ${mode}: ${why}. As last read, with no Cancel until it is read again:`, "warn"));
  return counts;
}

function every(el: HTMLElement, f: () => void) {
  const t = setInterval(() => {
    if (!el.isConnected) return clearInterval(t);
    f();
  }, LOOK_MS);
}

export const WEBULL_FRESH_MS = 60_000;

/** Reads Webull's live quote endpoint as a session-aware Fresh fallback when Schwab is stale/unavailable. */
export async function readWebullLiveQuote(sym: string, isOvernight: boolean, ms: number): Promise<Fresh | null> {
  const r = await getWithin(`/api/webull/quotes?symbols=${encodeURIComponent(sym)}`, ms);
  if (errorOf(r) || r.unreadable) return null;
  const list: any[] = Array.isArray(r.data?.quotes) ? r.data.quotes : [];
  const q = list.find((x) => String(x?.symbol ?? "").trim().toUpperCase() === sym);
  if (!q || typeof q !== "object") return null;
  const pos = (v: unknown): number | null => {
    const n = Number(v);
    return Number.isFinite(n) && n > 0 ? n : null;
  };
  const last = isOvernight
    ? pos(q.overnight_last) ?? pos(q.ext_last) ?? pos(q.last)
    : pos(q.ext_last) ?? pos(q.last);
  const ask = isOvernight
    ? pos(q.overnight_ask) ?? pos(q.ask) ?? last
    : pos(q.ask) ?? last;
  const bid = isOvernight
    ? pos(q.overnight_bid) ?? pos(q.bid) ?? last
    : pos(q.bid) ?? last;
  if (ask === null && bid === null && last === null) return null;
  const times = [q.overnight_trade_ms, q.ext_trade_ms, q.quote_time_ms, q.last_trade_ms]
    .map((x) => (typeof x === "number" && Number.isFinite(x) ? x : 0));
  const atMs = Math.max(0, ...times);
  const ageS = atMs > 0 ? Math.max(0, (Date.now() - atMs) / 1000) : null;
  const close = pos(q.close);
  const netPct =
    close !== null && last !== null
      ? ((last - close) / close) * 100
      : typeof q.change_ratio === "number" && Number.isFinite(q.change_ratio)
        ? q.change_ratio * 100
        : undefined;
  const norm = {
    symbol: sym,
    last: last ?? undefined,
    bid: bid ?? undefined,
    ask: ask ?? undefined,
    net_pct: netPct,
    high: pos(q.high) ?? undefined,
    low: pos(q.low) ?? undefined,
    src: String(q.src ?? "Webull's live quote"),
    realtime: true,
    age_s: ageS ?? undefined,
  };
  if (ageS !== null && ageS * 1000 < WEBULL_FRESH_MS) {
    return { q: norm, until: Date.now() + WEBULL_FRESH_MS - ageS * 1000 };
  }
  return {
    problem: ageS !== null ? `${Math.round(ageS)} s old` : "Webull gave no time for it",
    old: norm,
    age: ageS ?? undefined,
  };
}

export async function webullTicketPage(box: HTMLElement, o: Omit<F3Opts, "mode"> & { mode?: WebullMode } = {}) {
  const mode: WebullMode = o.mode ?? "paper";
  const live = mode === "live";
  const api = apiOf(mode);
  const who = `Webull ${live ? "LIVE" : "paper"} ticket (F3)`;
  const said = h("div", { class: "wb-said", "aria-live": "polite" });
  const list = h("div", { class: "wb-own" });
  const cells = new CancelCells(
    () => void read(),
    (q, ans) => orderNotice(`${who} · ${q}`, ans),
  );
  // The account's facts (size, quote, banner), the mode-wide order list, and the account resolved now are kept apart.
  let view: any = null;
  let listView: any = null;
  let resolved: string | null = null;
  // The account held read since as not whole, not fresh or not at all: why Send waits. What is held stays held.
  let paused: string | null = null;
  const viewUrl = () => {
    const params = new URLSearchParams();
    if (chosenAcct) params.set("account_id", chosenAcct);
    const s = sym.value.trim().toUpperCase();
    if (s) params.set("symbol", s);
    if (crypto()) params.set("asset", "crypto");
    const qs = params.toString();
    return `${api}/ticket${qs ? `?${qs}` : ""}`;
  };
  const feed = new ViewFeed({ broker: "webull", live }, viewUrl, () => heard());
  const read = () => feed.read();
  let held: HeldReq | null = null;
  // The line showing the held Preview's words: Send goes only while it is on the page.
  let heldLine: HTMLElement | null = null;
  let heldWordsEl: HTMLElement | null = null;
  let heldTextNode: Text | null = null;
  let heldAria: string | null = null;
  let sendBtnText: Text | null = null;
  // Every line of the held Preview: a wait says why under them, never in their place.
  let heldParts: HTMLElement[] = [];
  // The form's own quote: the sizer's price for a MARKET BUY, only while fresh by Schwab's time.
  let fq: Fresh | null = null;
  let fqSym = "";
  let fqAt = 0;
  let fqAsking = false;
  let asking = false;
  let interrupted = false;
  let chosenAcct = "";
  let offShown = false;
  // The account the sizes shown were set in; null: set before any account was read.
  let sizeFor: string | null = null;
  let left = false;
  // This form is still the one on the page: a switch of mode, broker or page ends what it held.
  const alive = () => typeof document !== "undefined" && typeof window !== "undefined" && !left && box.isConnected && (o.current?.() ?? true);
  /** The account to act in: the one picked, its last read whole, on, newer than the one before and within 25 seconds of its broker read; else null. */
  const actAcct = () => (resolved !== null && paused === null && (crypto() ? feed.seenNow : feed.fresh) ? resolved : null);
  /** A coin form's account: the crypto account the view names, whatever the stock accounts read. */
  const coinAcct = (): string | null => (crypto() && view?.on ? String(view?.crypto_account?.account_id ?? "") || null : null);
  const isCoin = (p: OrderReq) => (p.body as Record<string, unknown>).asset === "crypto";
  /** Where a request may still be posted from: its whole form and answer line on the page, not the off view. */
  const mounted = () => alive() && !offShown && box.contains(form) && box.contains(shown) && controls().every((c) => c.isConnected && form.contains(c));
  /** The held Preview's Send: its visible single-text words, line and button on the page. */
  const sendLineOk = (p: HeldReq) =>
    mounted() &&
    !!heldLine &&
    !!heldWordsEl &&
    !!heldTextNode &&
    shown.contains(heldLine) &&
    heldLine.childNodes.length === 1 &&
    heldLine.firstChild === heldWordsEl &&
    heldWordsEl.childNodes.length === 1 &&
    heldWordsEl.firstChild === heldTextNode &&
    heldTextNode.nodeType === Node.TEXT_NODE &&
    heldTextNode.data === p.words &&
    heldWordsEl.getAttribute("aria-label") === heldAria &&
    heldWordsEl.getAttribute("aria-labelledby") === null &&
    heldWordsEl.getAttribute("id") === null &&
    (!("labels" in heldWordsEl) || ((heldWordsEl as HTMLButtonElement).labels?.length ?? 0) === 0) &&
    !heldWordsEl.closest("label") &&
    heldLine.getAttribute("aria-label") === null &&
    heldLine.getAttribute("aria-labelledby") === null &&
    onPage(heldLine) &&
    onPage(heldWordsEl) &&
    actions.contains(sendBtn) &&
    actionButtonOk(sendBtn, sendBtnText, live ? "Send · LIVE" : "Send");
  const sendWhole = (p: HeldReq) => sendLineOk(p) && !sendBtn.disabled;
  const sendReady = (p: HeldReq) => sendLineOk(p);
  // An end not confirmed is said above the page by the owner, with its words.
  const own = new Owner({
    alive,
    permit: () => (resolved === null ? "The account is not read as on right now: what was previewed is ended. Preview again once it is." : null),
    wait: () => (actAcct() === null ? `${paused ?? "Not read fresh now"}: ${WAIT_WHOLE}` : null),
    lost: (why) => {
      held = null;
      heldLine = null;
      heldWordsEl = null;
      heldTextNode = null;
      heldAria = null;
      sendBtn.disabled = true;
      if (shown.isConnected) clear(shown, note(why, "warn"));
    },
    serves: () => ({ broker: "webull", live }),
    // Its switch read as off or not read, by any tap or read: nothing acts until a read asked after now comes back whole and on.
    switchLost: () => {
      resolved = null;
      feed.revoke();
    },
  });
  const setShown = (...nodes: (Node | string | false | null | undefined)[]) =>
    own.selfMutate(() => {
      heldLine = null;
      heldWordsEl = null;
      heldTextNode = null;
      heldAria = null;
      clear(shown, ...nodes);
    });
  const keepShown = (...nodes: (Node | string | false | null | undefined)[]) => own.selfMutate(() => clear(shown, ...nodes));
  let onClock: ((e: Event) => void) | null = null;
  const onLeave = () => {
    left = true;
    if (typeof window !== "undefined") {
      window.removeEventListener(LEAVE, onLeave);
      window.removeEventListener("pagehide", onLeave);
      if (onClock) window.removeEventListener("station:clock", onClock);
    }
    clearInterval(watch);
    held = null;
    heldLine = null;
    heldWordsEl = null;
    heldTextNode = null;
    heldAria = null;
    sendBtn.disabled = true;
    tg.retire();
    xr?.stop();
    xl.stop();
    feed.stop();
    void own.kill();
  };
  window.addEventListener(LEAVE, onLeave);
  // Into the browser's back cache: ended here; brought back, the ticket page makes a new form.
  window.addEventListener("pagehide", onLeave);
  o.leave?.(onLeave);
  // Its box, form, answer line, held order line or any field or button taken off the page by anything but the form, even if put back: done for good.
  const touched = () => {
    const was = box.isConnected;
    onLeave();
    if (was && shown.isConnected) clear(shown, note(F3_TOUCHED, "bad"));
  };
  own.watch(() => [box, form, shown, heldLine, heldWordsEl, heldTextNode, sendBtnText, ...controls()], touched);
  // The switch read by the page as anything but on: what is held ends, and only a new read as on lets it act again.
  o.onSwitch?.((on) => {
    if (on === true || left) return;
    resolved = null;
    stale(SWITCH_NOT_ON);
  });
  // A view that stops coming in time pauses Send while keeping the Preview held; the form's own quote is read again.
  const watch = setInterval(() => {
    if (!alive()) return onLeave();
    own.check();
    const w = own.waiting();
    if (held && w !== null) waitToSend(w);
    syncSend();
    kind?.say();
    xr?.refresh();
    void readQuote();
  }, QUOTE_EVERY_MS);

  /** Schwab's quote, or, asked further, the newest of Webull's own and the overnight one where that is not of now. */
  async function askQuote(s: string, further: boolean): Promise<Fresh> {
    const still = () => !left && s === sym.value.trim().toUpperCase();
    let f = await readFresh(s, QUOTE_WAIT_MS);
    if (f.problem !== undefined && further && still()) {
      const wb = await readWebullLiveQuote(s, sessionSel.value === "overnight", QUOTE_WAIT_MS);
      if (wb && wb.problem === undefined) f = wb;
      else if (wb && wb.old && (!f.old || (typeof wb.age === "number" && (typeof f.age !== "number" || wb.age < f.age)))) {
        f = wb;
      }
      if (f.problem !== undefined && sessionSel.value === "overnight" && still()) {
        const night = await readNightQuote(s, QUOTE_WAIT_MS);
        if (night.problem === undefined) f = night;
      }
    }
    return f;
  }

  /** One quote read at a time, the form's own: applied only while it is for the symbol shown. */
  async function readQuote() {
    const s = sym.value.trim().toUpperCase();
    // A coin is priced by Webull's own crypto quote at the Preview, never by this stock quote.
    if (!s || fqAsking || left || crypto()) return;
    fqAsking = true;
    const f = await askQuote(s, trackOn);
    fqAsking = false;
    if (left || s !== sym.value.trim().toUpperCase()) return;
    fq = f;
    fqSym = s;
    fqAt = Date.now();
    applyTrackedPrice();
    if (!held && !busy) tg.refresh();
  }
  /** The form's quote, while fresh and for the symbol shown. */
  const quoteNow = (): any => (fqSym === sym.value.trim().toUpperCase() ? priceNow(fq) : null);

  const acctSel = h("select", { name: "account_id", "aria-label": live ? "Webull account" : "Sandbox account" }) as HTMLSelectElement;
  const acctRow = h("label", { class: "row wb-acct", hidden: true }, "Account ", acctSel);
  const sym = h("input", { name: "symbol", autocomplete: "off", spellcheck: "false", "aria-label": "Symbol" }) as HTMLInputElement;
  const radios: HTMLInputElement[] = [];
  const side = (v: string, words: string, checked: boolean) => {
    const i = h("input", { type: "radio", name: "side", value: v, checked }) as HTMLInputElement;
    radios.push(i);
    return h("label", {}, i, words);
  };
  const qty = h("input", { name: "qty", inputmode: "decimal", autocomplete: "off", "aria-label": "Shares" }) as HTMLInputElement;
  const typeSel = h("select", { name: "order_type", "aria-label": "Type" }, h("option", { value: "limit" }, "LIMIT"), h("option", { value: "market" }, "MARKET")) as HTMLSelectElement;
  const limit = h("input", { name: "limit_price", inputmode: "decimal", autocomplete: "off", "aria-label": "Limit price" }) as HTMLInputElement;
  const qtyWord = h("span", {}, "Shares ");
  const qtyRow = h("label", { class: "row" }, qtyWord, qty);
  const percent = h("input", { name: "percent", inputmode: "decimal", autocomplete: "off", "aria-label": "Percent" }) as HTMLInputElement;
  const percentRow = h("label", { class: "row", hidden: true }, "Percent ", percent, " ", hint(PERCENT_HELP, "percent"));
  const notional = h("input", { name: "notional", inputmode: "decimal", autocomplete: "off", "aria-label": "Dollars" }) as HTMLInputElement;
  const dollarsRow = h("label", { class: "row", hidden: true }, "$ ", notional);
  const unitBtn = (u: SizeUnit, words: string) => h("button", { type: "button", "data-unit": u, onclick: () => pick(u) }, words);
  const sharesBtn = unitBtn("shares", "Shares");
  // $ is a coin's only: on the page only while CRYPTO is picked.
  const dollarsBtn = unitBtn("dollars", "$");
  const percentBtn = unitBtn("percent", "%");
  const units = h("div", { class: "seg ot-units wb-units", role: "group", "aria-label": "Size unit" }, sharesBtn, percentBtn);
  const assetBtn = (a: "stock" | "crypto", words: string) => h("button", { type: "button", "data-asset": a, onclick: () => setAsset(a) }, words);
  const assets = h("div", { class: "seg wb-assets", role: "group", "aria-label": "Stock or crypto" }, assetBtn("stock", "STOCK"), assetBtn("crypto", "CRYPTO"));
  const coinList = h("datalist", { id: `wb-coins-${mode}` });
  const cryptoOff = h("p", { class: "wb-crypto-off", hidden: true }, note(WEBULL_CRYPTO_OFF, "warn"), " ", h("a", { href: "/setup?tab=brokers", "data-nav": "1" }, "Setup"));
  const coinFull = h("p", { class: "small warn wb-coin-full", hidden: true });
  const limitLabel = h("label", { class: "row limit-label" }, "Limit ", limit);
  const trackBtn = h(
    "button",
    {
      type: "button",
      class: "mini limit-track-btn",
      "aria-pressed": "false",
      title: "Check live quote every 2s and update Limit automatically",
    },
    "Track price",
  ) as HTMLButtonElement;
  const compact = o.compact === true;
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
  const sideNow = (): "buy" | "sell" =>
    (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value === "sell" ? "sell" : "buy";
  const trackedNow = () => {
    if (crypto() || typeSel.value !== "limit") return null;
    const s = sym.value.trim().toUpperCase();
    if (!s) return null;
    // That quote has no time of its own: overnight it is the price from before 8 pm.
    const fb = view?.quote?.symbol === s && sessionSel.value !== "overnight" ? view.quote : null;
    return pickTrackedQuote(fqSym === s ? fq : null, sideNow(), fb);
  };
  /** What Track price last put in the box. */
  let trackWrote = "";
  /** The quote is of now and has no price for the side. */
  const noSideNow = () => typeSel.value === "limit" && !!quoteNow() && trackedNow() === null;
  function paintTrack() {
    const tracked = trackOn ? trackedNow() : null;
    trackButtons({
      track: trackBtn,
      sync: liveSyncBtn,
      limit,
      compact,
      show: !crypto() && typeSel.value === "limit",
      on: trackOn,
      none: noSideNow() ? `no ${sideNow() === "sell" ? "bid" : "ask"} now` : "",
      moved: tracked && held !== null && !busy && tracked.text !== limit.value.trim() ? tracked.text : null,
    });
  }
  function applyTrackedPrice() {
    if (trackOn && !crypto() && typeSel.value === "limit" && !held && !busy && !asking && own.sending.length === 0) {
      const tracked = trackedNow();
      if (tracked) limitIsFor(form);
      // With no price now, what this put in the box before is another side's, symbol's or session's.
      const text = tracked?.text ?? (noSideNow() && limit.value === trackWrote ? "" : limit.value);
      if (limit.value !== text) {
        limit.value = text;
        xr?.refresh();
        tg.reprice();
        if (view) o.onView?.(view);
      }
      if (tracked) trackWrote = text;
    }
    paintTrack();
  }
  const sessionSel = h(
    "select",
    { name: "session", "aria-label": "Session" },
    h("option", { value: "regular" }, "Regular"),
    h("option", { value: "extended" }, "Extended (pre + after)"),
    h("option", { value: "overnight" }, "Overnight"),
  ) as HTMLSelectElement;
  const previewBtn = h("button", { type: "submit" }, "Preview") as HTMLButtonElement;
  const sendBtn = h("button", { type: "button", class: live ? "primary real" : "primary", disabled: true }, live ? "Send · LIVE" : "Send") as HTMLButtonElement;
  sendBtnText = sendBtn.firstChild instanceof Text ? sendBtn.firstChild : null;
  const shown = h("div", { class: compact ? "wb-preview qt-answer" : "wb-preview", "aria-live": "polite" });
  const limitNote = h("span", { class: "wb-limit" });
  const actions = h("div", { class: "actions" }, previewBtn, sendBtn);
  const controls = (): Element[] => [acctSel, sym, ...radios, qty, notional, percent, typeSel, limit, sessionSel, previewBtn, sendBtn];
  const sessionRow = h("label", { class: "row" }, "Session ", sessionSel, " ", hint(SESSION_HELP, "session"));
  const stockLine = h("p", { class: "small dim" }, live ? "REAL MONEY. DAY. Fractional shares (0, 1] go as MARKET and at least $5.00. " : "DAY. Fractional shares (0, 1] go as MARKET and at least $5.00.", live ? limitNote : null);
  const cryptoLine = h("p", { class: "small dim wb-crypto-line", hidden: true }, live ? `REAL MONEY. ${CRYPTO_LINE}` : CRYPTO_LINE);
  const typeRow = h("label", { class: "row" }, "Type ", typeSel);
  const noLimit = h("p", { class: "small dim ot-nolimit", hidden: true }, "A MARKET order has no limit.");
  // As wantOf reads the form for the Preview.
  const kind: TypeLine | null = compact
    ? typeLine(
        () => {
          const w = wantOf(form);
          return { type: w.order_type, when: w.asset === "crypto" ? "24/7" : hoursWords(w.session) };
        },
        assets,
        acctRow,
        typeRow,
        sessionRow,
        stockLine,
        cryptoLine,
      )
    : null;
  const form = h(
    "form",
    { class: live ? "ticket wb-form wb-live" : "ticket wb-form", "data-mode": mode },
    ...(kind ? [] : [h("div", { class: "ticket-top" }, assets, actions), acctRow]),
    h("label", { class: "row sym-row" }, "Symbol ", sym, coinList),
    h("div", { class: "seg ot-sides", role: "radiogroup", "aria-label": "Side" }, side("buy", "BUY", true), side("sell", "SELL", false)),
    units,
    qtyRow,
    dollarsRow,
    percentRow,
    ...(kind ? [noLimit, limitRow, kind.el] : [typeRow, limitRow, sessionRow, stockLine, cryptoLine, cryptoOff, coinFull]),
  ) as HTMLFormElement;
  form.noValidate = true;
  form.dataset.asset = "stock";
  const crypto = () => form.dataset.asset === "crypto";
  sizeStays(form, () => resolved !== null && resolved === (crypto() ? coinAcct() : String(view?.account?.account_id ?? "")));
  // Any edit in the form, the account and sizer included, ends what it holds; the form must be shown when a request posts.
  own.edits(form, () => [form]);

  const paintType = () => {
    limitRow.hidden = typeSel.value !== "limit";
    // The limit's place is never empty in the column: what is under it stays where it is.
    noLimit.hidden = !limitRow.hidden;
    paintTrack();
    kind?.say();
  };

  /** Any change ends every Preview this form holds, at the ticket, at once. */
  function stale(why = "The form changed: preview again.") {
    const had = held || asking;
    held = null;
    sendBtn.disabled = true;
    if (had) setShown(note(why, "warn"));
    else {
      heldLine = null;
      heldWordsEl = null;
      heldTextNode = null;
      heldAria = null;
    }
    void own.drop();
    paintTrack();
    kind?.say();
  }
  let xr: ExitRowCtl | null = null;
  // The side of a pad key being pressed, while its stop and target are read.
  let padSide: "buy" | "sell" | null = null;
  const stops = exitReads();
  /** The stops of the account this ticket acts in: with none named now, as with the login lapsed, the last one it showed. */
  const stopsHere = () => stops(view, "webull", chosenAcct);
  /** Every account's: a stop in one this ticket cannot show has no other place to be sold or taken off from. */
  const stopsAll = () => stops(view, "webull");
  const canPick = (id: unknown) => !acctRow.hidden && [...acctSel.options].some((x) => x.value === id);
  const tg = attachTicketGuards({
    broker: "webull",
    live,
    form,
    sym,
    qty,
    limit,
    getSide: () =>
      (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value === "sell" ? "SELL" : "BUY",
    getType: () => (typeSel.value === "limit" ? "LIMIT" : "MARKET"),
    // A coin is never sized into shares; its stop is still the ticket guard's.
    isDollars: () => form.dataset.unit === "percent" || crypto(),
    // Only the form's own quote, fresh by Schwab's time and for the symbol shown: never the view's display price.
    getEntryFallback: () =>
      sidePrice(quoteNow(), (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value === "sell" ? "sell" : "buy"),
    onStopChange: () => stale(),
    rowStop: () => xr?.stopPrice(),
    // The sized shares follow the quote and the view; while a Preview is asked, held or its Send on its way they stay as previewed; with no account read, none are written.
    follow: true,
    frozen: () => held !== null || asking || own.sending.length > 0,
    ready: () => actAcct() !== null,
    // Risk $ and offset are this mode's and this account's.
    scope: () => (resolved === null ? null : `${windowId()}.f3.webull.${mode}.${resolved}`),
    lastScope: () => (resolved === null ? null : `f3.webull.${mode}.${resolved}`),
    onAutoQty: () => {
      sizeFor = resolved;
      stale();
    },
    folded: compact,
  });
  // The stock typed in full: letter by letter it is not yet another one.
  let symDone = sym.value.trim().toUpperCase();
  const symNow = () => {
    if (document.activeElement !== sym) symDone = sym.value.trim().toUpperCase();
    return symDone;
  };
  const exitBox = h("div");
  const exitEdit = h("div", { class: "xe-host" });
  xr = attachExitRow({
    box: exitBox,
    editBox: exitEdit,
    broker: "webull",
    mode,
    account: () => chosenAcct,
    buys: () => !crypto() && (padSide ?? sideNow()) === "buy",
    symbol: symNow,
    // The server checks the lines of a pad key's order against the price it goes at.
    price: () => (padSide ? null : typeSel.value === "limit" ? (Number(limit.value) > 0 ? Number(limit.value) : null) : sidePrice(quoteNow(), "buy")),
    qty: () => (form.dataset.unit === "shares" && Number(qty.value) > 0 ? Number(qty.value) : null),
    rows: () => stopsHere().rows,
    planned: () => live && !!view && view.exits_live_on !== true,
    busy: () => inPlay(),
    offInEdit: true,
    onChange: () => {
      stale();
      tg.refresh();
    },
  });
  const xl = exitList({
    rows: () => stopsAll().rows,
    symbol: () => (offShown ? null : crypto() ? "" : symNow() || null),
    fresh: () => feed.err === null,
    unread: () => stopsAll().unread,
    sellAt: (r) => {
      if (offShown) return sellWhileOff("webull", mode);
      const own = !r.account || !chosenAcct || r.account === chosenAcct;
      return own ? "To sell now, use SELL on the ticket." : sellElsewhere(r, canPick(r.account) ? accountWords(r, view) : null);
    },
    who: (r) => accountWords(r, view),
    reread: () => void read(),
  });
  form.addEventListener("input", () => paintExits());
  form.addEventListener("change", (e) => {
    if (e.target === sym) symDone = sym.value.trim().toUpperCase();
    paintExits();
  });
  function paintExits() {
    xr?.refresh();
    xl.paint();
  }
  if (kind) {
    kind.more.append(tg.box);
    form.append(exitBox, actions, cryptoOff, coinFull, tg.says, shown, ...(o.notes ? [o.notes] : []));
  } else form.append(exitBox, tg.box);
  // The unit buttons, the sizer's fields and the line that says the type are what a request stands on too.
  own.watch(() => [units, ...units.querySelectorAll("button"), assets, ...assets.querySelectorAll("button"), exitBox, tg.box, tg.says, ...tg.box.querySelectorAll("input"), ...(kind ? [kind.el] : [])], touched);
  // A size typed belongs to the account read when it was typed.
  for (const i of [qty, notional, percent]) i.addEventListener("input", () => (sizeFor = resolved));

  function pick(u: SizeUnit) {
    if (u !== "dollars") keepUnit("webull", mode, u);
    unit(u);
  }
  function unit(u: SizeUnit) {
    form.dataset.unit = u;
    qtyRow.hidden = u !== "shares";
    dollarsRow.hidden = u !== "dollars";
    percentRow.hidden = u !== "percent";
    for (const b of units.querySelectorAll<HTMLButtonElement>("button[data-unit]")) b.setAttribute("aria-pressed", b.dataset.unit === u ? "true" : "false");
    stale();
    tg.refresh();
    form.dispatchEvent(new Event("change"));
  }

  let coinsRead = false;
  async function loadCoins() {
    if (coinsRead) return;
    coinsRead = true;
    const r = await get(`/api/webull/coins?live=${live}`);
    const coins: any[] = Array.isArray(r.data?.coins) ? r.data.coins : [];
    if (errorOf(r) || !coins.length) coinsRead = false;
    clear(coinList, ...coins.filter((c) => c.tradable).map((c) => h("option", { value: String(c.symbol) })));
  }
  const paintCryptoOff = () => {
    cryptoOff.hidden = !(crypto() && view && view.on && view.crypto_on !== true);
    // The coin lane's minute used up: said with when it frees, gone on the first read with room.
    const s = crypto() && view?.on ? view.coin_minute_full_s : null;
    coinFull.hidden = typeof s !== "number";
    coinFull.textContent = typeof s === "number" ? `Webull's coin requests for this minute are used up: room again in about ${s} s.` : "";
  };
  function setAsset(a: "stock" | "crypto") {
    if (form.dataset.asset === a) return;
    form.dataset.asset = a;
    const c = a === "crypto";
    for (const b of assets.querySelectorAll<HTMLButtonElement>("button[data-asset]")) b.setAttribute("aria-pressed", b.dataset.asset === a ? "true" : "false");
    // A stock symbol is not a coin, nor a coin a stock: the symbol and size start empty.
    sym.value = qty.value = notional.value = percent.value = "";
    if (c) sym.setAttribute("list", coinList.id);
    else sym.removeAttribute("list");
    qtyWord.textContent = c ? "Coins " : "Shares ";
    sharesBtn.textContent = c ? "Coins" : "Shares";
    own.selfMutate(() => (c ? units.insertBefore(dollarsBtn, percentBtn) : dollarsBtn.remove()));
    sessionSel.value = "regular";
    typeSel.disabled = false;
    sessionRow.hidden = c;
    stockLine.hidden = c;
    cryptoLine.hidden = !c;
    acctRow.hidden = c || acctRow.hidden;
    if (!c) {
      sessionManual = false;
      lastAppliedPhase = null;
      const want = workingOrderSessionForPhase(view?.phase ?? getServerPhase(), { supportsExtended: true, supportsOvernight: true });
      applySession(want, false);
    }
    if (!c && form.dataset.unit === "dollars") unit("shares");
    else {
      stale();
      tg.refresh();
    }
    paintCryptoOff();
    paintExits();
    if (c) void loadCoins();
    void read();
  }
  for (const b of assets.querySelectorAll<HTMLButtonElement>("button[data-asset]")) b.setAttribute("aria-pressed", b.dataset.asset === "stock" ? "true" : "false");

  let sessionManual = false;
  let lastAppliedPhase: string | null = null;
  function applySession(next: OrderSession, markStale: boolean) {
    sessionSel.value = next;
    const out = next !== "regular";
    if (out) typeSel.value = "limit";
    typeSel.disabled = out;
    paintType();
    if (markStale) stale();
  }
  function syncAutoSession(phaseRaw: string | null | undefined) {
    if (crypto() || busy || asking || held !== null || own.sending.length > 0) return;
    const p = String(phaseRaw ?? "").trim().toLowerCase();
    if (p !== "pre" && p !== "regular" && p !== "post" && p !== "night" && p !== "closed") return;
    if (p !== lastAppliedPhase) {
      lastAppliedPhase = p;
      sessionManual = false;
    }
    if (sessionManual) return;
    const want = workingOrderSessionForPhase(p, { supportsExtended: true, supportsOvernight: true });
    if (sessionSel.value !== want || (want !== "regular" && (typeSel.value !== "limit" || !typeSel.disabled))) {
      applySession(want, false);
      tg.refresh();
    }
  }
  onClock = (e: Event) => {
    if (alive()) syncAutoSession((e as CustomEvent).detail?.phase);
  };
  if (typeof window !== "undefined") window.addEventListener("station:clock", onClock);

  form.addEventListener("input", () => stale());
  limit.addEventListener("input", () => {
    if (trackOn) {
      trackOn = false;
      saveTrackPrice(false);
      paintTrack();
    }
  });
  for (const r of radios) r.addEventListener("change", () => applyTrackedPrice());
  trackBtn.addEventListener("click", () => {
    trackOn = !trackOn;
    saveTrackPrice(trackOn);
    applyTrackedPrice();
    if (trackOn) void readQuote();
  });
  liveSyncBtn.addEventListener("click", () => {
    if (busy) return;
    const tracked = trackedNow();
    if (!tracked) return;
    const wasHeld = held !== null;
    stale("Limit updated to live price.");
    limit.value = tracked.text;
    limitIsFor(form);
    xr?.refresh();
    tg.reprice();
    if (view) o.onView?.(view);
    paintTrack();
    if (wasHeld) form.requestSubmit();
  });
  typeSel.addEventListener("change", () => {
    paintType();
    stale();
    applyTrackedPrice();
  });
  sessionSel.addEventListener("change", () => {
    sessionManual = true;
    applySession(sessionSel.value as OrderSession, true);
  });
  // Nothing of the old account carries over: its size, its view and what it said go until the new one is read.
  // The mode-wide order list stays: it is the same list for every account.
  function forgetAccount(why = "") {
    stale();
    resolved = null;
    view = null;
    qty.value = "";
    notional.value = "";
    percent.value = "";
    tg.setView(null);
    paintExits();
    o.onView?.(null);
    setShown(...(why ? [note(why, "warn")] : []));
  }
  acctSel.addEventListener("change", () => {
    chosenAcct = acctSel.value;
    forgetAccount("Account changed: reading it. Preview once it shows.");
    feed.forget();
    void read();
  });
  sym.addEventListener("change", () => {
    void read();
    void readQuote();
  });

  const q = new URLSearchParams(location.search);
  const rawSym = (q.get("symbol") ?? "").trim().toUpperCase();
  const isCryptoInit = q.get("asset") === "crypto" || detectInstrumentKind(rawSym) === "crypto";
  if ((q.get("side") ?? "").toUpperCase() === "SELL") (form.querySelector('input[value="sell"]') as HTMLInputElement).checked = true;
  unit(live ? "shares" : (keptUnit("webull", mode, ["shares", "percent"]) ?? "shares"));
  if (isCryptoInit) {
    setAsset("crypto");
    sym.value = rawSym ? toWebullCryptoSymbol(rawSym) : "";
  } else {
    sym.value = rawSym;
  }
  paintType();
  syncAutoSession(getServerPhase());

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (busy) return;
    // What was held ends first, so the sizer is free; then it works the shares out from what shows now: a new count is shown and this tap ends.
    stale();
    symDone = sym.value.trim().toUpperCase();
    paintExits();
    const g0 = own.now;
    tg.refresh();
    if (own.now !== g0) return setShown(note(qty.value ? "The sized shares changed: the size shown is the new one. Preview again." : "The shares could not be sized from what shows now: type them, or wait for a price.", "warn"));
    const w = wantOf(form);
    // The sizer works out a BUY: a SELL in shares goes only with shares typed.
    if (w.side === "sell" && form.dataset.unit === "shares" && tg.qtyAuto()) return setShown(note(SELL_TYPED, "warn"));
    if (!(w.qty ?? w.notional ?? w.percent)) return setShown(note("Type the size, or wait for a price to size it.", "warn"));
    const noExit = xr?.problem() ?? null;
    if (noExit !== null) return setShown(note(noExit, "warn"));
    const plan = xr?.plan() ?? null;
    if (plan) {
      w.exit = plan;
      // One stop on the ticket: the server works out its price.
      if (plan.stop) delete w.stop_price;
    }
    const without = xr?.missing() ?? null;
    // The account picked now is the one asked for, the one the ticket must bind, and the one Send sends in; it must be read now.
    // A coin acts in the crypto account the view names, never one of the stock accounts.
    const coin = w.asset === "crypto";
    const asked = coin ? (coinAcct() ?? "") : chosenAcct;
    if (!asked || actAcct() !== asked || (!coin && acctSel.value !== asked)) return setShown(note("Reading the account: preview again in a moment.", "warn"));
    // Shares sized from the quote's ask are good only while that quote is.
    const fromQuote = !coin && w.order_type === "market" && w.side === "buy" && form.dataset.unit === "shares" && tg.qtyAuto();
    const until = fq && fq.problem === undefined ? fq.until : 0;
    // The price it was sized from: the ticket holds it only while that is its own quote.
    const px = fromQuote ? sidePrice(quoteNow(), "buy") : null;
    // The request is made here, once: nothing after the wait reads the form again.
    const req = freeze({
      gen: own.now,
      api,
      broker: "webull" as const,
      live,
      account: asked,
      where: webullName(view, asked),
      who,
      // A coin names no account: Webull's own crypto account is the one the Preview finds and names.
      body: freeze(coin ? { ...w } : { ...w, account_id: asked, ...(px ? { quote_price: String(px) } : {}) }),
      priceUntil: fromQuote ? until : undefined,
    });
    if (fromQuote && Date.now() >= until) return setShown(note(PRICE_OLD, "warn"));
    // The one post of this Preview: the owner checks, at this moment, that it is still its latest, signed in, free to act and its form whole.
    const posting = own.preview(req, mounted);
    if (!posting) return setShown(note(F3_CHANGED, "warn"));
    sendBtn.disabled = true;
    busy = true;
    asking = true;
    setShown(note("Checking…"));
    const r = await posting;
    busy = false;
    asking = false;
    const a = previewAnswer(r, "webull", live, req.body);
    const here = () => mineNow(req);
    const holding = (ref: string, words: string, secs: number): HeldReq => freeze({ ...req, ref, words, until: Date.now() + secs * 1000 });
    // In the form while nothing changed there; else above the page, with what was asked.
    const tell = (why: string, kind: "bad" | "warn") => (here() ? setShown(note(why, kind)) : lateSaid(req, why));
    if (a.kind === "refused") {
      // Over what is free: the holding this page shows may be older than the sale before.
      if (req.body.side === "sell") void read();
      return tell(a.why, "bad");
    }
    if (a.kind === "unusable") {
      if (a.ref) void own.end(holding(a.ref, `a Preview not usable · ${askedWords(req)}`, 120));
      if (otherMode(r, "webull", live)) return tell("The Preview did not say it is " + mode + ": no Send. Preview again.", "bad");
      return tell(a.why ?? PREVIEW_UNUSABLE, "warn");
    }
    const hold = typeof a.data.hold_for_s === "number" ? a.data.hold_for_s : 120;
    // Its words are never paired with the account asked for when the ticket names another.
    // A coin's Preview names the crypto account, never one of the stock accounts listed here.
    const stockAcct = (id: string | null) => ((view?.accounts ?? []) as any[]).some((x) => String(x.account_id) === id);
    if (coin && (a.account === null || stockAcct(a.account) || a.account !== req.account)) {
      void own.end(holding(a.ref, `${a.words} · account ${webullName(view, String(a.account ?? ""))}`, hold));
      return tell(a.account !== null && !stockAcct(a.account) ? "The Preview is not for the crypto account shown: no Send. Preview again." : NOT_CRYPTO_ACCT, "bad");
    }
    if (!coin && a.account !== req.account) {
      void own.end(holding(a.ref, `${a.words} · account ${webullName(view, String(a.account ?? ""))}`, hold));
      return tell("The Preview is not for the account picked: no Send. Preview again.", "bad");
    }
    const words = coin ? `${a.words} · crypto account …${String(a.account).slice(-4)}` : `${a.words} · account ${req.where}`;
    const p = holding(a.ref, words, hold);
    // An answer to a form that changed is ended, never shown on what the form shows now.
    if (!here()) return lateHeld(own, p);
    held = p;
    own.keep(p);
    sendBtn.disabled = own.waiting() !== null;
    const holdMins = Math.max(1, Math.round(hold / 60));
    const holdLabel = `Held for ${holdMins} ${holdMins === 1 ? "minute" : "minutes"}.`;
    heldWordsEl = num(words, a.data.src);
    heldTextNode = heldWordsEl.firstChild instanceof Text ? heldWordsEl.firstChild : null;
    heldAria = heldWordsEl.getAttribute("aria-label");
    heldLine = h("p", {}, heldWordsEl);
    heldParts = [
      heldLine,
      ...factLines(a.data, without),
      ...feeLines(a.data),
      h("p", { class: "small dim" }, live ? `${holdLabel} Send places this live order.` : `${holdLabel} Send sends exactly this.`),
    ];
    keepShown(...heldParts);
    paintTrack();
    // Read not whole while it was asked: it waits, said.
    const waitsNow = own.waiting();
    if (waitsNow !== null) waitToSend(waitsNow);
  });

  const pad = padTicket({
    broker: "webull",
    live,
    api,
    who,
    own,
    sym,
    symbol: symNow,
    coin: crypto,
    account: () => (chosenAcct && resolved === chosenAcct && acctSel.value === chosenAcct ? { id: chosenAcct, where: webullName(view, chosenAcct) } : null),
    quote: () => (fqSym === symNow() ? quoteOfNow(fq, fqAt) : null),
    readQuote: async () => quoteOfNow(await askQuote(symNow(), true), Date.now()),
    exit: (p) => padExit(p),
    endHeld: () => {
      const ref = held?.ref ?? null;
      if (held) stale();
      return ref;
    },
    mounted,
    show: (...nodes) => setShown(...nodes),
    sendLine: (s) => sendLine(s, "Webull"),
    sent: (p) => p.side === "buy" && xr?.sent(),
    reread: () => {
      if (alive()) void read();
    },
  });
  takesPad(form, (p) => void pad(p));
  /** The stop and target on this ticket go with a pad key's buy, whichever side the ticket shows. */
  function padExit(p: PadPress) {
    padSide = p.side;
    try {
      return { why: xr?.problem() ?? null, plan: xr?.plan() ?? null };
    } finally {
      padSide = null;
    }
  }

  /** Nothing changed since the request, the form is on the page, and no other account is named now. */
  const mineNow = (p: OrderReq) =>
    own.ok(p.gen) && (isCoin(p) ? sameAccount(p.account, coinAcct()) : p.account === chosenAcct && sameAccount(chosenAcct, acctSel.value)) && resolved === p.account && mounted();
  const mine = (p: HeldReq) => held === p && mineNow(p);
  function dead() {
    held = null;
    heldLine = null;
    heldWordsEl = null;
    heldTextNode = null;
    heldAria = null;
    sendBtn.disabled = true;
    void own.drop();
    paintTrack();
  }
  /** Send waits, saying why; the Preview stays held. */
  function waitToSend(why: string) {
    interrupted = true;
    sendBtn.disabled = true;
    if (held && heldLine && shown.contains(heldLine) && !shown.textContent?.includes(why)) keepShown(...heldParts, note(why, "warn"));
  }
  /** Read whole again for the account held: Send comes back. */
  function readWhole() {
    paused = null;
    syncSend();
  }
  /** A Preview held, asked or a Send on its way: a read that fails or names no account keeps it. */
  function inPlay() {
    return held !== null || asking || own.sending.length > 0;
  }
  /** Send for the Preview held, worked out again from what is on the page now: never left off once it may go. */
  function syncSend() {
    const p = held;
    if (!p || !heldLine || busy || !mine(p) || own.waiting() !== null) return;
    if (!shown.contains(heldLine)) return;
    if (sendBtn.disabled) {
      sendBtn.disabled = false;
      keepShown(...heldParts);
    }
  }

  async function place(p: HeldReq, whole: () => boolean) {
    // Checked once more right before the post.
    if (!mine(p)) return dead();
    // The one post of this Send: the owner checks, at this moment, that it is still held, free to act, and its line and button on the page.
    const sending = own.send(p, whole);
    const waits = own.waiting();
    if (!sending && waits !== null) return waitToSend(waits);
    if (!sending) return dead();
    const shownFor = heldLine;
    held = null;
    sendBtn.disabled = true;
    busy = true;
    const r = await sending;
    busy = false;
    own.settled(p);
    const s = sendAnswer(r, "webull", live);
    // Still held at the ticket: Send stays here while nothing changed.
    if (s.kind === "held") {
      if (own.back(p)) {
        held = p;
        if (mine(p) && heldLine) {
          const w = own.waiting();
          sendBtn.disabled = w !== null;
          keepShown(...heldParts, note(s.words, "warn"), ...(w !== null ? [note(w, "warn")] : []));
          if (alive()) void read();
          return;
        }
        dead();
      }
    } else if (s.kind !== "sent") void own.end(p);
    // A held answer not kept here never says to send again.
    const line = () => (s.kind === "held" ? note(HELD_ENDED, "warn") : sendLine(s, "Webull"));
    const here = own.ok(p.gen) && mounted() && sameAccount(p.account, isCoin(p) ? coinAcct() : chosenAcct);
    // In the form only while nothing changed there; else, and always when it may be out, above the page.
    if (here) setShown(h("p", { class: "small" }, p.words), line());
    else {
      if (shownFor?.isConnected) setShown(note("That order's answer is above the page.", "info"));
      heldLine = null;
      heldWordsEl = null;
      heldTextNode = null;
      heldAria = null;
    }
    if (!here || s.kind === "unclear") orderNotice(`${p.who} · ${p.words}:`, line());
    if (s.kind === "sent" && p.body.side === "buy" && !isCoin(p)) xr?.sent();
    if (alive()) void read();
  }

  sendBtn.addEventListener("click", async () => {
    const p = held;
    if (!p || busy) return;
    if (!mine(p)) {
      dead();
      if (alive()) setShown(note("Account changed: nothing was sent. Preview again.", "warn"));
      return;
    }
    if (!live) return void (await place(p, () => sendWhole(p)));
    const feedLapses = () => (isCoin(p) ? feed.seenLapses : feed.freshLapses);
    interrupted = false;
    const lapse0 = feedLapses();
    const arming = own.arm(p, () => sendWhole(p));
    sendBtn.disabled = true;
    const waits = own.waiting();
    if (!arming && waits !== null) return waitToSend(waits);
    if (!arming) return dead();
    busy = true;
    const r = await arming;
    busy = false;
    if (!mine(p)) {
      dead();
      return lateArm(p);
    }
    const a = armAnswer(r, "webull");
    if (a.kind !== "armed") {
      dead();
      return setShown(note(a.kind === "refused" ? a.why : ARM_UNUSABLE, "bad"));
    }
    const stillWaits = own.waiting();
    if (stillWaits !== null) return waitToSend(stillWaits);
    if (interrupted || feedLapses() !== lapse0) return syncSend();
    if (!sendLineOk(p)) {
      own.touch();
      return dead();
    }
    busy = true;
    const m = await getWithin(api + "/trading", READ_MS);
    busy = false;
    const on = switchAnswer(m);
    switchRead("webull", live, on);
    if (!mine(p)) return dead();
    if (on !== true) {
      dead();
      return setShown(note("Webull LIVE trading could not be read as on: nothing was sent. Preview again.", "bad"));
    }
    const waitsBeforeSend = own.waiting();
    if (waitsBeforeSend !== null) return waitToSend(waitsBeforeSend);
    if (interrupted || feedLapses() !== lapse0) return syncSend();
    await place(p, () => sendReady(p));
  });

  let autoSkippedAcct = "";
  function paintAccounts(v: any) {
    const list: any[] = Array.isArray(v?.accounts) ? v.accounts : [];
    // Only the account the view names is the one read: a view with none resolves nothing, and Preview waits.
    const active = String(v?.account?.account_id ?? "");
    const sh = shownNow();
    const gone = (id: string) => hides(sh, "Webull", webullKey(live, id));
    // A hidden account is never the one traded here while another is shown.
    if (active && !gone(active)) autoSkippedAcct = "";
    else if (!crypto() && !inPlay() && active && active !== autoSkippedAcct) {
      const visible = list.filter((a) => !gone(String(a.account_id)));
      if (visible.length > 0) {
        const saved = getSavedAccountForBroker("webull");
        const matchSaved = saved
          ? visible.find((a) => webullKey(live, String(a.account_id)) === saved || saved.endsWith(`:${a.account_id}`))
          : undefined;
        // A cash account first, as the server picks when none is asked.
        const cash = visible.find((a) => String(a.account_type ?? "").toUpperCase() === "CASH");
        const next = String((matchSaved ?? cash ?? visible[0]).account_id);
        autoSkippedAcct = active;
        chosenAcct = next;
        acctSel.value = next;
        forgetAccount();
        feed.forget();
        void read();
        return;
      }
    }
    // The ticket now reads another account than the one shown: what was previewed for it, and its size, go.
    if (active && chosenAcct && active !== chosenAcct && !crypto()) {
      forgetAccount("The account shown changed: the size is emptied. Preview again.");
      view = v;
    }
    if (active) chosenAcct = active;
    const showing = active || chosenAcct;
    const cashCount = list.filter((a) => String(a.account_type ?? "").toUpperCase() === "CASH").length;
    const showPicker = Boolean(v?.picker) || cashCount > 1;
    pickerOff = !showPicker || crypto();
    fillAccounts(v, list, showing);
  }

  let lastAccounts: [any, any[], string] | null = null;
  let pickerOff = true;
  /** The picker's options: a hidden account is not one, unless the ticket is on it. */
  function fillAccounts(v: any, list: any[], showing: string) {
    lastAccounts = [v, list, showing];
    const sh = shownNow();
    // With every account here hidden there is no picker to name one.
    acctRow.hidden = pickerOff || (list.length > 0 && list.every((a) => hides(sh, "Webull", webullKey(live, String(a.account_id)))));
    const shownHere = list.filter((a) => String(a.account_id) === showing || !hides(sh, "Webull", webullKey(live, String(a.account_id))));
    const opts = shownHere.map((a) => h("option", { value: a.account_id, selected: String(a.account_id) === showing }, webullName(v, a.account_id)));
    clear(acctSel, ...opts);
    if (showing && [...acctSel.options].some((o) => o.value === showing)) acctSel.value = showing;
    else if (acctSel.options.length > 0) acctSel.value = acctSel.options[0].value;
  }
  void loadShown();
  const offPicker = onShown(() => {
    if (!lastAccounts) return;
    if (!acctSel.isConnected) return offPicker();
    fillAccounts(lastAccounts[0], lastAccounts[1], acctSel.value || lastAccounts[2]);
  });

  const clearKey = `station.ticket.cleared.webull.${mode}`;
  const clearOldBtn = h(
    "button",
    {
      type: "button",
      class: "mini quiet wb-clear-old",
      hidden: true,
      title: "Hide finished, cancelled, and refused order notes here (full history stays in Orders)",
    },
    "Clear old",
  ) as HTMLButtonElement;
  const ordHead = h("div", { class: "wb-ord-head", hidden: compact }, h("h3", {}, live ? "Your Webull LIVE orders" : "Your Webull paper orders"), clearOldBtn);
  const paintOpts = (): PaintOrdersOpts => (compact ? { hideFinished: true, short: { symbol: sym.value.trim().toUpperCase() } } : { cleared: loadCleared(clearKey) });
  let lastListCells: CancelCells | null = null;
  let lastListAll = false;
  let lastListKeptWhy: string | null = null;
  /** The accounts whose positions were read here. */
  const heldKnown = new Set<string>();
  const renderOrders = (v: any, activeCells: CancelCells | null, showAll: boolean, keptWhy: string | null = null) => {
    lastListCells = activeCells;
    lastListAll = showAll;
    lastListKeptWhy = keptWhy;
    const opts = paintOpts();
    const counts =
      keptWhy !== null
        ? paintKept(list, v, `not read now (${keptWhy})`, mode, opts)
        : paintOrders(list, v, activeCells, showAll, mode, offered, opts);
    const acct = String(v?.account?.account_id ?? "");
    if (v && v.positions_fresh !== false) heldKnown.add(acct);
    // A coin form acts in the crypto account alone.
    const noCoin = crypto() && coinAcct() === null;
    const blocks = noCoin || (!crypto() && !partsOk("webull", v));
    if (keptWhy === null) list.prepend(partly("Webull", (noCoin && v?.crypto_problem) || v?.problem, !compact || blocks || !heldKnown.has(acct) || counts.working + counts.pending + counts.rest + (v?.positions?.length ?? 0) > 0) ?? "");
    clearOldBtn.hidden = compact || counts.rest === 0;
    ordHead.hidden = compact && counts.working === 0 && counts.pending === 0 && keptWhy === null;
    return counts;
  };
  clearOldBtn.addEventListener("click", () => {
    const orders: any[] = listView?.orders ?? [];
    const oldIds = orders.filter((x) => !cancellable(x, mode) && !pendingRow(x, mode)).map((x) => x.id);
    if (!oldIds.length) return;
    markClearedIds(clearKey, oldIds);
    clear(said);
    clear(cells.told);
    renderOrders(listView, lastListCells, lastListAll, lastListKeptWhy);
  });
  if (compact) sym.addEventListener("input", () => (listView ? renderOrders(listView, lastListCells, lastListAll, lastListKeptWhy) : null));
  const mount = () =>
    own.selfMutate(() => {
      clear(box, tg.banner, form, exitEdit, compact ? null : shown, said, o.held, xl.el, ordHead, cells.told, list);
      // A note said while the form was off the page was put above it.
      if (compact && o.notes && !form.contains(o.notes)) shown.after(o.notes);
    });
  const offered = offeredBy(feed, list, "webull", live, () => alive() && !own.gone);

  /** A read the feed took: one read at a time, a good one only when its rows were read later than the last and for the account still picked; a failure newer than the last good one keeps its rows, stale. */
  function heard() {
    if (!box.isConnected && listView) return;
    if (o.current && !o.current()) return;
    const err = feed.err;
    o.onRead?.(!err);
    if (err) {
      // Not read now: no Preview or Send goes until it is read whole again; what is held, asked or on its way stays.
      if (resolved !== null && inPlay()) {
        paused = `Not read now (${err})`;
        waitToSend(`${paused}: ${WAIT_WHOLE}`);
      } else if (resolved !== null) {
        stale("The account could not be read: preview again.");
        resolved = null;
        tg.refresh();
      }
      xl.paint();
      if (listView) {
        renderOrders(listView, null, false, err);
        return;
      }
      clearOldBtn.hidden = true;
      ordHead.hidden = false;
      return clear(list, note(`Webull ${mode} could not be read: ${err}`, "warn"));
    }
    view = feed.view;
    listView = feed.view;
    if (live && typeof view.cap === "number")
      clear(limitNote, `BUY limit $${view.cap} `, h("a", { href: "/setup?tab=brokers", "data-nav": "1", title: "The limit is set on Setup's Webull card" }, "change"));
    if (!view.on) {
      stale();
      // Off is not an account to act in: only a read as on, then a new Preview, sends. A view saying off is a switch read as off, told to every form at this ticket and mode.
      resolved = null;
      switchRead("webull", live, false);
      tg.setView(view);
      o.onView?.(view);
      offShown = true;
      paintExits();
      const off = [tg.banner, note(live ? WEBULL_LIVE_OFF : WEBULL_OFF, "warn"), h("a", { class: "button", href: "/setup?tab=brokers", "data-nav": "1" }, "Setup")];
      if (!hasOpen(view)) return own.selfMutate(() => clear(box, ...off, o.held, xl.el));
      // Paper's orders still show while off, with no Cancel; LIVE's keep theirs.
      own.selfMutate(() => clear(box, ...off, o.held, xl.el, ordHead, cells.told, list));
      renderOrders(view, live ? cells : null, live);
      return;
    }
    if (offShown) {
      offShown = false;
      mount();
    }
    paintAccounts(view);
    // It went to another account: that one's read is on its way.
    if (!view) return;
    paintCryptoOff();
    syncAutoSession(view?.phase ?? getServerPhase());
    // Resolved only when this read names the account picked; another account, or a loss with nothing held, ends what was held.
    const named = String(view.account?.account_id ?? "");
    const freshOk = crypto() ? feed.seenNow : feed.fresh;
    // One to act in only read whole, with its positions fresh and its balance read.
    // A coin form's is the crypto account the view names: a stock account not read does not hold it back.
    const complete = view.whole === true && view.positions_fresh === true && typeof view.account?.buying_power === "number";
    const next = crypto() ? coinAcct() : named && named === chosenAcct && complete ? named : null;
    // The account held read again but not whole, not fresh, or no account named: Send waits for a whole read; what is held, asked or on its way stays.
    const namedNow = crypto() ? String(view.crypto_account?.account_id ?? "") : named;
    const freshWaits = inPlay() && resolved !== null && next === resolved && !freshOk;
    const waits = (inPlay() && resolved !== null && next === null && (namedNow === resolved || namedNow === "")) || freshWaits;
    if (waits) {
      paused = freshWaits ? "Not read fresh now" : view.problem ? `Not read whole now (${view.problem})` : "Not read whole now";
      waitToSend(`${paused}: ${WAIT_WHOLE}`);
    } else if (next !== null && next === resolved && freshOk) readWhole();
    if (next !== resolved && !waits) {
      paused = null;
      if (held || asking) stale("The account changed or could not be read: preview again.");
      else void own.drop();
      resolved = next;
      if (next !== null) {
        // A size set in another account, or before any was read, is not this one's.
        if (sizeFor !== next && [qty, notional, percent].some((i) => i.value.trim())) {
          qty.value = notional.value = percent.value = "";
          said.replaceChildren(note(sizeFor === null ? "The size was set before the account was read: it is emptied. Type it again." : "The account changed: the size is emptied. Type it again.", "warn"));
        }
        sizeFor = next;
        tg.rescope();
      }
    }
    tg.setView(view);
    paintExits();
    o.onView?.(view);
    renderOrders(view, cells, true);
    syncSend();
  }

  mount();
  every(box, () => void read());
  void readQuote();
  await read();
}

function hasOpen(view: any): boolean {
  return ((view?.orders ?? []) as any[]).some((o) => o.working || o.status === "unclear" || o.status === "sending");
}

export function webullBooksPanel(mode: WebullMode = "paper"): HTMLElement {
  const list = h("div", { class: "wb-own" });
  const cells = new CancelCells(() => void read());
  const el = h("section", { class: mode === "live" ? "panel wb-books wb-live" : "panel wb-books", hidden: true }, h("h2", {}, mode === "live" ? "WEBULL LIVE · REAL MONEY" : "WEBULL PAPER"), cells.told, list);
  let last: any = null;
  const feed = new ViewFeed({ broker: "webull", live: mode === "live" }, () => apiOf(mode) + "/ticket", () => heard());
  const read = () => feed.read();
  const offered = offeredBy(feed, list, "webull", mode === "live");
  const open = (v: any) => ({ accounts: v?.accounts, orders: ((v?.orders ?? []) as any[]).filter((o) => cancellable(o, mode) || pendingRow(o, mode)) });
  /** One read at a time; a good one replaces the last only when its rows were read later; a failure keeps the last open orders, stale. */
  function heard() {
    const err = feed.err;
    if (err) {
      // The last read's open orders stay, said as such, with no Cancel.
      const kept = open(last);
      if (!kept.orders.length) return void (el.hidden = true);
      el.hidden = false;
      return paintKept(list, kept, `not read now (${err})`, mode);
    }
    last = feed.view;
    const now = open(last);
    if (!last?.on && !now.orders.length) return void (el.hidden = true);
    el.hidden = false;
    paintOrders(list, now, last?.on || mode === "live" ? cells : null, false, mode, offered);
    if (last?.problem) list.prepend(note(`Webull: ${last.problem}`, "warn"));
  }
  every(el, () => void read());
  void read();
  return el;
}
