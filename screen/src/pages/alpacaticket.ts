import { askYes } from "../asknow";
import { get, getWithin, post, errorOf, partsOk, ViewFeed, READ_MS, type Reply } from "../api";
import { readFresh, readNightQuote, quoteOfNow, type Fresh, priceNow } from "../freshquote";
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
  mayBeOut,
  PREVIEW_UNUSABLE,
  ARM_UNUSABLE,
  LEAVE,
  HELD_ENDED,
  WAIT_WHOLE,
  type HeldReq,
  type OrderBroker,
} from "../orderreq";
import { h, clear, note, num, hint } from "../ui";
import { feeLines } from "../feeline";
import { paperSwitch } from "./papersw";
import { toggle } from "../toggle";
import { CancelCells, type CancelAsk } from "../cancelcells";
import { tapButtons, type Proof } from "../keys";
import { attachTicketGuards } from "../ticketguard";
import { detectInstrumentKind, getServerPhase, toAlpacaCryptoSymbol, workingOrderSessionForPhase, type OrderSession } from "../tradinghours";
import { isClearedId, loadCleared, markClearedIds, type OrderPart, orderText, type PaintOrdersCounts, partly, shortRow, type PaintOrdersOpts, unsureOrder } from "../ticketclear";
import { limitIsFor, sizeStays } from "../stageorder";
import { hoursWords, trackButtons, typeLine, type TypeLine } from "../typeline";
import { padTicket, takesPad, type PadPress } from "../padpress";
import type { ExitPlan, ExitRow } from "../exitapi";
import { attachExitRow, exitReads, exitsOf, factLines, type ExitRowCtl } from "../exitrow";
import { exitList, sellWhileOff, stopsLeft } from "../exitlist";

export type AlpacaMode = "paper" | "live";

export const apiOf = (m: AlpacaMode) => (m === "live" ? "/api/alpaca/live" : "/api/alpaca");

export const ALPACA_OFF = "Alpaca paper trading is off: switch it on in Setup.";
export const ALPACA_LIVE_OFF = "Alpaca LIVE trading is off: switch it on in Setup, with your screen password.";
export const LOOK_MS = 10_000;
export const QUICK_LIVE_DOLLARS = [25, 50, 100, 500];
export const QUICK_PAPER_DOLLARS = [50, 100, 500, 1000];
export const quickSizesFor = (m: AlpacaMode) => (m === "live" ? QUICK_LIVE_DOLLARS : QUICK_PAPER_DOLLARS);

let busy = false;
export const alpacaBusy = () => busy;

export interface AlpacaWant {
  symbol: string;
  side: "buy" | "sell";
  order_type: "market" | "limit";
  qty?: string;
  notional?: string;
  percent?: string;
  limit_price?: string;
  stop_price?: string;
  session?: string;
  asset?: "crypto";
  /** The stop and target the server starts when this buy fills. */
  exit?: ExitPlan;
}

export const CRYPTO_LINE = "24/7 · no close";
export const ALPACA_CRYPTO_OFF ="Alpaca crypto is off for this mode: switch it on in Setup. A sale of coins held still goes.";

export const SESSION_HELP =
  "Regular: 9:30 am–4:00 pm. Extended: 4:00–9:30 am & 4:00–8:00 pm. Overnight: 8:00 pm–4:00 am Sun–Thu. Outside Regular: whole-share DAY LIMIT.";

export const WHOLE_ONLY = "Outside regular hours the size is in whole shares, at a LIMIT.";
export const HOURS_MOVED = "The market hours changed: check the type, size and price, then preview again.";

export type SizeUnit = "shares" | "dollars" | "percent";

export const PERCENT_HELP = "%: a BUY is that share of the broker's buying power, a SELL that share of the shares free to sell (rounded down). The size is fixed at Preview.";

const unitKey = (broker: string, mode: string) => `ticket.unit.${broker}.${mode}`;

/** The last size unit picked on this ticket, if it is one the ticket takes. */
export function keptUnit(broker: string, mode: string, takes: SizeUnit[]): SizeUnit | null {
  try {
    const u = localStorage.getItem(unitKey(broker, mode)) as SizeUnit | null;
    return u && takes.includes(u) ? u : null;
  } catch {
    return null;
  }
}

export function keepUnit(broker: string, mode: string, u: SizeUnit) {
  try {
    localStorage.setItem(unitKey(broker, mode), u);
  } catch {
    // a convenience only
  }
}

export function wantOf(form: HTMLFormElement): AlpacaWant {
  const v = (n: string) => String((form.elements.namedItem(n) as HTMLInputElement | null)?.value ?? "").trim();
  const side = (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value === "sell" ? "sell" : "buy";
  const dollars = form.dataset.unit === "dollars";
  // A coin takes LIMIT or MARKET in any size unit, paper or live, 24/7: no session.
  const crypto = form.dataset.asset === "crypto";
  const type = dollars && !crypto ? "market" : v("order_type") === "limit" ? "limit" : "market";
  const w: AlpacaWant = { symbol: v("symbol").toUpperCase(), side, order_type: type };
  if (dollars) w.notional = v("notional");
  else if (form.dataset.unit === "percent") w.percent = v("percent");
  else w.qty = v("qty");
  if (type === "limit") w.limit_price = v("limit_price");
  const stop = v("stop_price") || form.dataset.tgStop || "";
  if (stop) w.stop_price = stop;
  if (crypto) {
    w.asset = "crypto";
    return w;
  }
  const session = v("session");
  if (session === "extended" || session === "overnight") w.session = session;
  return w;
}

export function alpacaTradingSwitch(onChange?: () => void): HTMLElement {
  return paperSwitch(
    {
      path: "/api/alpaca/trading",
      cls: "ap-ask",
      name: "Alpaca paper trading",
      hint: "Paper money only. Off after install; on takes one confirm, off is one tap.",
      onLine: "Paper orders from the ticket (F3).",
      offLine: "Nothing is asked of Alpaca's trading host.",
      changeOn: "Alpaca paper trading is on.",
      changeOff: "Alpaca paper trading is off.",
      ask: "Turn Alpaca paper trading on? ",
    },
    onChange,
  );
}

export function alpacaLivePanel(onChange?: () => void): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  // Off here ends no stop: the ones still on show under the switch, as no ticket or tile has them then.
  const left = stopsLeft("alpaca");
  const path = apiOf("live") + "/trading";
  /** The stops the answer to Off named, for the read that comes after it. */
  let named: ExitRow[] | null = null;
  const load = async () => {
    const r = await get(path);
    const err = errorOf(r);
    if (err) {
      if (named) left.show(named);
      return clear(body, note(err, "bad"));
    }
    if (r.data.on) left.hide();
    else left.show(named);
    named = null;
    const was = Number(r.data.cap);
    const cap = h("input", { type: "number", min: "1", step: "1", value: String(was), "aria-label": "Live limit in dollars" }) as HTMLInputElement;
    const capPw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password to raise the limit" }) as HTMLInputElement;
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
      if (raise && !(await askYes("Raise the live BUY limit from $" + was + " to $" + dollars + "? REAL MONEY."))) return;
      const r1 = await post(apiOf("live") + "/cap", raise ? { dollars, from: was, confirm: true, ...(proof ?? { password: capPw.value }) } : { dollars });
      capPw.value = "";
      clear(msg, note(errorOf(r1) ?? "Live limit is now $" + r1.data.cap + ".", errorOf(r1) ? "bad" : "good"));
      void load();
    };
    const setBtn = h("button", { type: "button", class: "real" }, "Set limit");
    setBtn.addEventListener("click", () => void setCap());
    const capTaps = tapButtons("alpaca_live_cap_raise", (p) => setCap(p), msg);
    const capLine = h("p", {}, num("Limit per BUY: $" + r.data.cap + " ($" + r.data.cap_default + " until set; lowering is one tap, raising needs your screen password)", r.data.src), " ", less, " ", cap, " ", more, " ", setBtn, " ", capPw, capTaps);
    if (r.data.on) {
      const off = toggle({
        name: "Alpaca live trading",
        label: "Alpaca live trading",
        on: true,
        real: true,
        onToggle: async () => {
          const r1 = await post(path, { on: false });
          const n = Number(r1.data?.working ?? 0);
          const s = Number(r1.data?.sending ?? 0);
          named = errorOf(r1) || !Array.isArray(r1.data?.exits) ? null : exitsOf(r1.data, "alpaca");
          clear(msg, note(errorOf(r1) ?? "Alpaca live trading is off." + stillOpen(n, s, "Alpaca"), errorOf(r1) ? "bad" : n + s > 0 || named?.length ? "warn" : "good"));
          await load();
          onChange?.();
        },
      });
      return clear(body, h("p", {}, off), h("p", {}, "Live orders from the ticket (F3), REAL MONEY."), capLine);
    }
    const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password" }) as HTMLInputElement;
    const on = h("button", { type: "button", class: "real" }, "Turn on");
    const turnOn = async (proof?: Proof) => {
      const r1 = await post(path, { on: true, confirm: true, ...(proof ?? { password: pw.value }) });
      pw.value = "";
      clear(msg, note(errorOf(r1) ?? "Alpaca live trading is on.", errorOf(r1) ? "bad" : "good"));
      if (r1.status === 403 || r1.status === 429) return pw.focus();
      await load();
      onChange?.();
    };
    on.addEventListener("click", () => void turnOn());
    const taps = tapButtons("alpaca_live_on", turnOn, msg);
    clear(
      body,
      h("p", {}, toggle({ name: "Alpaca live trading", label: "Alpaca live trading", on: false, real: true, onToggle: () => pw.focus() })),
      r.data.keys ? null : note("The live keys are not saved: station vendor-key alpaca-live", "warn"),
      h("label", { class: "ap-pw" }, h("span", { class: "label" }, "Screen password"), pw),
      h("p", {}, on, taps),
      capLine,
    );
  };
  void load();
  return h("div", { class: "ap-live-switch" }, h("h3", {}, "Alpaca live"), body, msg, left.el);
}

export async function alpacaAccountTest(): Promise<{ ok: boolean; detail: string }> {
  const r = await post("/api/alpaca/test", {});
  const err = errorOf(r);
  if (err) return { ok: false, detail: `Paper account: ${err}` };
  return { ok: !!r.data.ok, detail: String(r.data.detail ?? "") };
}

export const NOT_CHECKED = "account not checked: opened before the service started again, or in another account";
/** An unclear row whose kept key is not the account read now: the ticket reads it back in the account read now, where it cannot be. */
export const UNREADABLE_ACCOUNT = "unclear, and its account cannot be checked here (the service started again since, or another account is read now): look in Alpaca's own app";
export const SELL_TYPED = "SELL: type the shares to sell; the sized shares are for a BUY.";
export const SWITCH_NOT_ON = "The switch was not read as on: what was previewed is ended. Preview again once it is.";
export const F3_TOUCHED = "This form was changed outside itself: it sends nothing more. Reload the page.";
export const F3_CHANGED = "The form changed: preview again.";
export const CANCEL_NOT_NOW = "Not read now, or no longer listed as working: nothing was cancelled.";

/** The account a row was opened in, as words: the one read now only when the key kept with the row is its key; null when none was kept (an exit, an older row). */
export function rowAccount(o: any, v?: any): string | null {
  const key = typeof o?.account_key === "string" && o.account_key ? o.account_key : null;
  if (key === null) return null;
  const masked = String(v?.account?.masked ?? "");
  return key === v?.account?.key && masked ? `account ${masked}` : NOT_CHECKED;
}

/** Whether a Cancel of this row may be posted at this moment; with none given, while the list it shows in is on the page. */
export type Offered = (id: string) => boolean;

/** The last whole read of a feed still lists this order as one to cancel, and the list is on the page. */
/** A Cancel is offered for this id only while, at that moment, its list is shown, its form (if any) is still alive, and the last good read lists it as working. */
export function offeredBy(feed: ViewFeed, list: HTMLElement, broker: OrderBroker, live: boolean, alive: () => boolean = () => true): Offered {
  return (id) =>
    alive() &&
    onPage(list) &&
    feed.err === null &&
    Array.isArray(feed.view?.orders) &&
    feed.view.orders.some((o: any) => String(o.id) === id && (o.working === true || (broker === "webull" && live && o.status === "unclear")));
}

function cancelAsk(o: any, mode: AlpacaMode, v: any, offered: Offered): CancelAsk {
  const acct = rowAccount(o, v);
  return {
    key: `alpaca-${mode}-${o.id}`,
    question: `Cancel ${o.words}${acct ? ` · ${acct}` : ""}${mode === "live" ? " · LIVE" : ""}?`,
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

function orderLine(o: any, cells: CancelCells | null, mode: AlpacaMode, v: any, offered: Offered, short?: PaintOrdersOpts["short"]): HTMLElement {
  const filled = o.filled_qty && o.filled_qty !== "0" ? ` · filled ${o.filled_qty}${o.filled_avg_price ? ` at ${o.filled_avg_price}` : ""}` : "";
  const sending = o.status === "sending";
  const cell = o.working && !sending && cells ? cells.cell(cancelAsk(o, mode, v, offered)) : null;
  const other = rowAccount(o, v) === NOT_CHECKED;
  const state = other && o.status === "unclear" ? UNREADABLE_ACCOUNT : o.state || o.status;
  const after: OrderPart[] = [filled, { warn: `${other ? ` · ${NOT_CHECKED}` : ""}${sending ? ` · ${mayReach("Alpaca")}` : ""}` }];
  if (short) return shortRow("ap-row", { ...o, state }, short.symbol, cell, after);
  return h("p", { class: "ap-row", "data-id": String(o.id) }, cell, cell ? " " : null, orderText(o.src, `${o.words} · `, unsureOrder(o) ? { warn: state } : state, ...after));
}

function doneLine(o: any, v?: any): HTMLElement {
  const state = String(o.state || o.status || "");
  const cancelled = /cancel/i.test(state);
  const other = rowAccount(o, v) === NOT_CHECKED ? NOT_CHECKED : "";
  return h("p", { class: "ap-row dim" }, num([o.words, state, other].filter(Boolean).join(" · "), o.src), o.answer && !cancelled ? h("span", { class: "small" }, ` ${o.answer}`) : null);
}

/** Sending or unclear: it may be at Alpaca, so it is always listed with its state, whatever the history shows. */
/** Said on each row still being sent, and when a switch is turned off with one. */
export const mayReach = (broker: string) => `a Send already taken may still reach ${broker}`;

/** What a live switch turned off leaves: working or unclear orders with Cancel, and Sends already taken. */
export function stillOpen(working: number, sending: number, broker: string): string {
  const w = working > 0 ? ` ${working} live order${working === 1 ? " is" : "s are"} still working or unclear: they stay on the ticket (F3) with Cancel.` : "";
  const s = sending > 0 ? ` ${sending} live Send${sending === 1 ? " is" : "s are"} on ${sending === 1 ? "its" : "their"} way: ${mayReach(broker)}; look at the ticket (F3).` : "";
  return w + s;
}

export const pendingRow = (o: any) =>!o.working && (o.status === "sending" || o.status === "unclear");

export function paintOrders(
  list: HTMLElement,
  v: any,
  cells: CancelCells | null,
  all = false,
  mode: AlpacaMode = "paper",
  offered: Offered = () => list.isConnected,
  opts: PaintOrdersOpts = {},
): PaintOrdersCounts {
  const orders: any[] = v?.orders ?? [];
  const working = orders.filter((o) => o.working);
  const pending = orders.filter(pendingRow);
  const allRest = orders.filter((o) => !o.working && !pendingRow(o));
  const rest = opts.hideFinished ? [] : allRest.filter((o) => !isClearedId(o.id, opts.cleared)).slice(0, 5);
  const allCell =
    all && cells && working.length >= 2 ? cells.allCell(working.map((o) => cancelAsk(o, mode, v, offered)), "Cancel all mine", "of your Alpaca " + mode + " orders") : null;
  const emptyLine =
    working.length || pending.length || opts.hideFinished ? null : h("p", { class: "dim" }, "No Alpaca " + mode + " order of yours is working.");
  clear(
    list,
    allCell,
    emptyLine,
    ...working.map((o) => orderLine(o, cells, mode, v, offered, opts.short)),
    ...pending.map((o) => orderLine(o, cells, mode, v, offered, opts.short)),
    ...rest.map((o) => doneLine(o, v)),
  );
  for (const o of allRest) cells?.settled(`alpaca-${mode}-${o.id}`);
  cells?.done();
  return { working: working.length, pending: pending.length, rest: rest.length };
}

/** The last read's list kept, with no Cancel, while the ticket cannot be read now. */
export function paintKept(list: HTMLElement, v: any, why: string, mode: AlpacaMode, opts: PaintOrdersOpts = {}): PaintOrdersCounts {
  const counts = paintOrders(list, v, null, false, mode, () => list.isConnected, opts);
  list.prepend(note(`Alpaca ${mode}: ${why}. As last read, with no Cancel until it is read again:`, "warn"));
  return counts;
}

function every(el: HTMLElement, f: () => void) {
  const t = setInterval(() => {
    if (!el.isConnected) return clearInterval(t);
    f();
  }, LOOK_MS);
}

export interface F3Opts {
  onView?: (v: any) => void;
  /** Told of each read, before its view: after one that failed, the view last given is old. */
  onRead?: (ok: boolean) => void;
  mode?: AlpacaMode;
  /** The order column: Preview and Send after the limit and the stop, what is used less behind a "⋯", and everything that comes and goes under the buttons. */
  compact?: boolean;
  /** The column's own: what it says about the ticket, and what is held, over the stops and orders. */
  notes?: HTMLElement;
  held?: HTMLElement;
  current?: () => boolean;
  leave?: (fn: () => void) => void;
  /** Told each time the page reads this mode's switch: anything but on ends what the form holds. */
  onSwitch?: (fn: (on: boolean | null) => void) => void;
}

export async function alpacaTicketPage(box: HTMLElement, o: F3Opts = {}) {
  const mode: AlpacaMode = o.mode ?? "paper";
  const live = mode === "live";
  const api = apiOf(mode);
  const who = `Alpaca ${live ? "LIVE" : "paper"} ticket (F3)`;
  const said = h("div", { class: "ap-said", "aria-live": "polite" });
  const list = h("div", { class: "ap-own" });
  const cells = new CancelCells(
    () => void read(),
    (q, ans) => orderNotice(`${who} · ${q}`, ans),
  );
  // The last good read, for its list; the account it resolved to is kept apart and is null while not one to act in.
  let view: any = null;
  let key: string | null = null;
  // The account held read since as not whole, not fresh or not at all: why Send waits. What is held stays held.
  let paused: string | null = null;
  // The sizer's name for that account, from the same read.
  let scopeNow: string | null = null;
  const feed = new ViewFeed({ broker: "alpaca", live }, () => api + "/ticket", () => heard());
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
  let asking = false;
  let interrupted = false;
  // The account the sizes shown were set in; null: set before any account was read.
  let sizeFor: string | null = null;
  let left = false;
  let offShown = false;
  // This form is still the one on the page: a switch of mode, broker or page ends what it held.
  const alive = () => typeof document !== "undefined" && typeof window !== "undefined" && !left && box.isConnected && (o.current?.() ?? true);
  /** The account to act in: its last read whole, on, newer than the one before and within 25 seconds of its broker read; else null. */
  const actKey = () => (key !== null && paused === null && feed.fresh ? key : null);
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
    permit: () => (key === null ? "The account is not read as on right now: what was previewed is ended. Preview again once it is." : null),
    wait: () => (actKey() === null ? `${paused ?? "Not read fresh now"}: ${WAIT_WHOLE}` : null),
    lost: (why) => {
      held = null;
      heldLine = null;
      heldWordsEl = null;
      heldTextNode = null;
      heldAria = null;
      sendBtn.disabled = true;
      if (shown.isConnected) clear(shown, note(why, "warn"));
    },
    serves: () => ({ broker: "alpaca", live }),
    // Its switch read as off or not read, by any tap or read: nothing acts until a read asked after now comes back whole and on.
    switchLost: () => {
      key = null;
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
    key = null;
    stale(SWITCH_NOT_ON);
  });
  let fq: Fresh | null = null;
  let fqSym = "";
  let fqAt = 0;
  let fqAsking = false;
  async function askQuote(s: string): Promise<Fresh> {
    const f = await readFresh(s, 4000, "alpaca");
    if (f.problem !== undefined && sessionSel.value === "overnight" && !left && s === sym.value.trim().toUpperCase()) {
      const night = await readNightQuote(s, 4000);
      if (night.problem === undefined) return night;
    }
    return f;
  }
  async function readQuote() {
    if (!trackOn || crypto() || typeSel.value !== "limit") return;
    const s = sym.value.trim().toUpperCase();
    if (!s || fqAsking || left) return;
    fqAsking = true;
    const f = await askQuote(s);
    fqAsking = false;
    if (left || s !== sym.value.trim().toUpperCase()) return;
    fq = f;
    fqSym = s;
    fqAt = Date.now();
    applyTrackedPrice();
    if (!held && !busy) tg.refresh();
  }
  // A view that stops coming in time pauses Send while keeping the Preview held.
  const watch = setInterval(() => {
    if (!alive()) return onLeave();
    own.check();
    const w = own.waiting();
    if (held && w !== null) waitToSend(w);
    syncSend();
    kind?.say();
    xr?.refresh();
    void readQuote();
  }, 2000);

  const sym = h("input", { name: "symbol", autocomplete: "off", spellcheck: "false", "aria-label": "Symbol" }) as HTMLInputElement;
  const radios: HTMLInputElement[] = [];
  const side = (v: string, words: string, checked: boolean) => {
    const i = h("input", { type: "radio", name: "side", value: v, checked }) as HTMLInputElement;
    radios.push(i);
    return h("label", {}, i, words);
  };
  const qty = h("input", { name: "qty", inputmode: "decimal", autocomplete: "off", "aria-label": "Shares" }) as HTMLInputElement;
  const notional = h("input", { name: "notional", inputmode: "decimal", autocomplete: "off", "aria-label": "Dollars" }) as HTMLInputElement;
  const percent = h("input", { name: "percent", inputmode: "decimal", autocomplete: "off", "aria-label": "Percent" }) as HTMLInputElement;
  const typeSel = h("select", { name: "order_type", "aria-label": "Type" }, h("option", { value: "limit" }, "LIMIT"), h("option", { value: "market" }, "MARKET")) as HTMLSelectElement;
  const limit = h("input", { name: "limit_price", inputmode: "decimal", autocomplete: "off", "aria-label": "Limit price" }) as HTMLInputElement;
  const qtyWord = h("span", {}, "Shares ");
  const qtyRow = h("label", { class: "row" }, qtyWord, qty);
  const dollarsRow = h("label", { class: "row", hidden: true }, "Dollars ", notional);
  const percentRow = h("label", { class: "row", hidden: true }, "Percent ", percent, " ", hint(PERCENT_HELP, "percent"));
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
    return pickTrackedQuote(fqSym === s ? fq : null, sideNow());
  };
  /** What Track price last put in the box. */
  let trackWrote = "";
  /** The quote is of now and has no price for the side. */
  const noSideNow = () => typeSel.value === "limit" && fqSym === sym.value.trim().toUpperCase() && !!priceNow(fq) && trackedNow() === null;
  function paintTrack() {
    const tracked = trackOn ? trackedNow() : null;
    trackButtons({
      track: trackBtn,
      sync: liveSyncBtn,
      limit,
      compact,
      show: !crypto() && form.dataset.unit !== "dollars" && typeSel.value === "limit",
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
        tg.reprice();
        xr?.refresh();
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
  const dollarLine = h("p", { class: compact ? "dim ot-nolimit" : "small", hidden: true }, "Dollars go as MARKET orders only.");
  const typeRow = h("label", { class: "row" }, "Type ", typeSel);
  const limitNote = h("span", {});
  const hoursNote = h("span", { class: "ap-hours" });
  const previewBtn = h("button", { type: "submit" }, "Preview") as HTMLButtonElement;
  const sendBtn = h("button", { type: "button", class: live ? "primary real" : "primary", disabled: true }, live ? "Send · LIVE" : "Send") as HTMLButtonElement;
  sendBtnText = sendBtn.firstChild instanceof Text ? sendBtn.firstChild : null;
  const shown = h("div", { class: compact ? "ap-preview qt-answer" : "ap-preview", "aria-live": "polite" });
  const unitBtn = (u: SizeUnit, words: string) => h("button", { type: "button", "data-unit": u, onclick: () => pick(u) }, words);
  const sharesBtn = unitBtn("shares", "Shares");
  const units = h("div", { class: "seg ot-units", role: "group", "aria-label": "Shares, dollars or percent" }, sharesBtn, unitBtn("dollars", "$"), unitBtn("percent", "%"));
  const assetBtn = (a: "stock" | "crypto", words: string) => h("button", { type: "button", "data-asset": a, onclick: () => setAsset(a) }, words);
  const assets = h("div", { class: "seg ap-assets", role: "group", "aria-label": "Stock or crypto" }, assetBtn("stock", "STOCK"), assetBtn("crypto", "CRYPTO"));
  const coinList = h("datalist", { id: `ap-coins-${mode}` });
  const cryptoOff = h("p", { class: "ap-crypto-off", hidden: true }, note(ALPACA_CRYPTO_OFF, "warn"), " ", h("a", { href: "/setup?tab=brokers", "data-nav": "1" }, "Setup"));
  const actions = h("div", { class: "actions" }, previewBtn, sendBtn);
  const controls = (): Element[] => [sym, ...radios, qty, notional, percent, typeSel, limit, sessionSel, previewBtn, sendBtn];
  const sessionRow = h("label", { class: "row" }, "Session ", sessionSel, " ", hint(SESSION_HELP, "session"));
  const stockLine = h("p", { class: "small dim ap-day" }, live ? "REAL MONEY. DAY only. " : "DAY only. ", hoursNote, limitNote);
  const cryptoLine = h("p", { class: "small dim ap-crypto-line", hidden: true }, live ? `REAL MONEY. ${CRYPTO_LINE}` : CRYPTO_LINE);
  // As wantOf reads the form for the Preview.
  const kind: TypeLine | null = compact
    ? typeLine(
        () => {
          const w = wantOf(form);
          return { type: w.order_type, when: w.asset === "crypto" ? "24/7" : hoursWords(w.session) };
        },
        assets,
        typeRow,
        sessionRow,
        stockLine,
        cryptoLine,
      )
    : null;
  const form = h(
    "form",
    { class: live ? "ticket ap-form ap-live" : "ticket ap-form", "data-mode": mode },
    compact ? null : h("div", { class: "ticket-top" }, assets, actions),
    h("label", { class: "row sym-row" }, "Symbol ", sym, coinList),
    h("div", { class: "seg ot-sides", role: "radiogroup", "aria-label": "Side" }, side("buy", "BUY", true), side("sell", "SELL", false)),
    units,
    qtyRow,
    dollarsRow,
    percentRow,
    ...(kind ? [dollarLine, limitRow, kind.el] : [typeRow, dollarLine, limitRow, sessionRow, stockLine, cryptoLine, cryptoOff]),
  ) as HTMLFormElement;
  form.noValidate = true;
  form.dataset.asset = "stock";
  const crypto = () => form.dataset.asset === "crypto";
  sizeStays(form, () => key !== null);
  // Any edit in the form, the sizer included, ends what it holds; the form must be shown when a request posts.
  own.edits(form, () => [form]);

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
  const tg = attachTicketGuards({
    broker: "alpaca",
    live,
    form,
    sym,
    qty,
    limit,
    getSide: () =>
      (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value === "sell" ? "SELL" : "BUY",
    getType: () =>
      form.dataset.unit === "dollars" && !crypto() ? "MARKET" : typeSel.value === "limit" ? "LIMIT" : "MARKET",
    // A coin is never sized into shares; its stop is still the ticket guard's.
    isDollars: () => form.dataset.unit !== "shares" || crypto(),
    onStopChange: () => stale(),
    rowStop: () => xr?.stopPrice(),
    // The sized shares follow what shows; while a Preview is asked, held or its Send on its way they stay as previewed; with no account read as on, none are written.
    follow: true,
    frozen: () => held !== null || asking || own.sending.length > 0,
    ready: () => actKey() !== null,
    // Risk $ and offset are this window's, mode's and account's, by the name the ticket keeps for it across starts, as the read now gives it.
    scope: () => (key === null || scopeNow === null ? null : `${windowId()}.f3.alpaca.${mode}.${scopeNow}`),
    lastScope: () => (key === null || scopeNow === null ? null : `f3.alpaca.${mode}.${scopeNow}`),
    onAutoQty: () => {
      sizeFor = key;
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
    broker: "alpaca",
    mode,
    buys: () => !crypto() && (padSide ?? sideNow()) === "buy",
    symbol: symNow,
    // The server checks the lines of a pad key's order against the price it goes at.
    price: () => (padSide ? null : typeSel.value === "limit" && Number(limit.value) > 0 ? Number(limit.value) : null),
    qty: () => (form.dataset.unit === "shares" && Number(qty.value) > 0 ? Number(qty.value) : null),
    rows: () => stops(view, "alpaca").rows,
    planned: () => live && !!view && view.exits_live_on !== true,
    busy: () => inPlay(),
    offInEdit: true,
    onChange: () => {
      stale();
      tg.refresh();
    },
  });
  const xl = exitList({
    rows: () => stops(view, "alpaca").rows,
    symbol: () => (offShown ? null : symNow() || null),
    fresh: () => feed.err === null,
    unread: () => stops(view, "alpaca").unread,
    ...(live ? { sellAt: () => (offShown ? sellWhileOff("alpaca") : "To sell now, use SELL on the ticket.") } : {}),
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
    form.append(exitBox, actions, cryptoOff, tg.says, shown, ...(o.notes ? [o.notes] : []));
  } else form.append(exitBox, tg.box);
  // The unit buttons, the sizer's fields and the line that says the type are what a request stands on too.
  own.watch(() => [units, ...units.querySelectorAll("button"), assets, ...assets.querySelectorAll("button"), exitBox, tg.box, tg.says, ...tg.box.querySelectorAll("input"), ...(kind ? [kind.el] : [])], touched);
  // A size typed belongs to the account read when it was typed.
  for (const i of [qty, notional, percent]) i.addEventListener("input", () => (sizeFor = key));

  function pick(u: SizeUnit) {
    keepUnit("alpaca", mode, u);
    unit(u);
  }
  function unit(u: SizeUnit) {
    form.dataset.unit = u;
    qtyRow.hidden = u !== "shares";
    dollarsRow.hidden = u !== "dollars";
    percentRow.hidden = u !== "percent";
    for (const b of units.querySelectorAll<HTMLButtonElement>("button[data-unit]")) b.setAttribute("aria-pressed", b.dataset.unit === u ? "true" : "false");
    const marketOnly = u === "dollars" && !crypto();
    if (marketOnly) typeSel.value = "market";
    typeSel.disabled = marketOnly;
    paintType();
    stale();
    tg.refresh();
    form.dispatchEvent(new Event("change"));
  }
  const paintType = () => {
    limitRow.hidden = typeSel.value !== "limit" || (form.dataset.unit === "dollars" && !crypto());
    paintTrack();
    kind?.say();
    // The limit's place is never empty: what is under it stays where it is.
    dollarLine.hidden = compact ? !limitRow.hidden : !(form.dataset.unit === "dollars" && !crypto());
    dollarLine.textContent = form.dataset.unit === "dollars" && !crypto() ? "Dollars go as MARKET orders only." : "A MARKET order has no limit.";
  };

  let coinsRead = false;
  async function loadCoins() {
    if (coinsRead) return;
    coinsRead = true;
    const r = await get(`/api/alpaca/coins?live=${live}`);
    const coins: any[] = Array.isArray(r.data?.coins) ? r.data.coins : [];
    if (errorOf(r) || !coins.length) coinsRead = false;
    clear(coinList, ...coins.filter((c) => c.tradable).map((c) => h("option", { value: String(c.symbol) })));
  }
  const paintCryptoOff = () => (cryptoOff.hidden = !(crypto() && view && view.on && view.crypto_on !== true));
  function setAsset(a: "stock" | "crypto") {
    if (form.dataset.asset === a) return;
    // A coin has no session: the unit and type the session took away come back first.
    if (unitWas || typeWas) {
      qty.value = "";
      applySession("regular", false);
    }
    form.dataset.asset = a;
    const c = a === "crypto";
    for (const b of assets.querySelectorAll<HTMLButtonElement>("button[data-asset]")) b.setAttribute("aria-pressed", b.dataset.asset === a ? "true" : "false");
    // A stock symbol is not a coin, nor a coin a stock: the symbol and size start empty.
    sym.value = qty.value = notional.value = percent.value = "";
    if (c) sym.setAttribute("list", coinList.id);
    else sym.removeAttribute("list");
    qtyWord.textContent = c ? "Coins " : "Shares ";
    sharesBtn.textContent = c ? "Coins" : "Shares";
    sessionSel.value = "regular";
    hoursNote.textContent = "";
    for (const b of units.querySelectorAll<HTMLButtonElement>("button[data-unit]")) b.disabled = false;
    sessionRow.hidden = c;
    stockLine.hidden = c;
    cryptoLine.hidden = !c;
    unit(form.dataset.unit as SizeUnit);
    if (!c) {
      sessionManual = false;
      lastAppliedPhase = null;
      syncAutoSession(view?.phase ?? getServerPhase());
    }
    paintCryptoOff();
    if (c) void loadCoins();
  }
  for (const b of assets.querySelectorAll<HTMLButtonElement>("button[data-asset]")) b.setAttribute("aria-pressed", b.dataset.asset === "stock" ? "true" : "false");

  let sessionManual = false;
  let lastAppliedPhase: string | null = null;
  // LIVE's unit and type when a session took them away.
  let unitWas: SizeUnit | null = null;
  let typeWas: string | null = null;
  function applySession(next: OrderSession, markStale: boolean) {
    sessionSel.value = next;
    const out = next !== "regular";
    if (out) {
      if (live && typeSel.value !== "limit") typeWas = typeSel.value;
      if (form.dataset.unit !== "shares") {
        if (live) unitWas = form.dataset.unit as SizeUnit;
        // Shares left in the box from before never come back unasked.
        qty.value = "";
        unit("shares");
      }
      typeSel.value = "limit";
    } else {
      // Back to them, unless shares were set in place of dollars meanwhile.
      const back = !unitWas || !qty.value.trim();
      if (typeWas && back) typeSel.value = typeWas;
      if (unitWas && back) unit(unitWas);
      unitWas = typeWas = null;
    }
    typeSel.disabled = out || form.dataset.unit === "dollars";
    for (const b of units.querySelectorAll<HTMLButtonElement>("button[data-unit]")) b.disabled = out;
    hoursNote.textContent = out ? `${WHOLE_ONLY} ` : "";
    paintType();
    if (markStale) stale();
  }
  function syncAutoSession(phaseRaw: string | null | undefined) {
    const p = String(phaseRaw ?? "").trim().toLowerCase();
    if (p !== "pre" && p !== "regular" && p !== "post" && p !== "night" && p !== "closed") return;
    if (p !== lastAppliedPhase) {
      lastAppliedPhase = p;
      sessionManual = false;
    }
    if (crypto() || busy || asking || held !== null || own.sending.length > 0) return;
    // LIVE's Preview and Send never move under the pointer: the form follows once it leaves them.
    if (live && actions.matches(":hover")) return;
    if (sessionManual) return;
    const want = workingOrderSessionForPhase(p, { supportsExtended: true, supportsOvernight: true });
    if (sessionSel.value !== want || (want !== "regular" && (form.dataset.unit !== "shares" || typeSel.value !== "limit" || !typeSel.disabled))) {
      applySession(want, false);
      tg.refresh();
    }
  }
  if (live) actions.addEventListener("mouseleave", () => syncAutoSession(lastAppliedPhase));
  /** The form still shows the hours before the change, and nobody picked them. */
  const hoursOff = () => !crypto() && !sessionManual && lastAppliedPhase !== null && workingOrderSessionForPhase(lastAppliedPhase) !== sessionSel.value;
  onClock = (e: Event) => {
    if (alive()) syncAutoSession((e as CustomEvent).detail?.phase);
  };
  if (typeof window !== "undefined") window.addEventListener("station:clock", onClock);

  form.addEventListener("input", () => stale());
  limit.addEventListener("input", () => {
    // A price typed or put here is for a limit order.
    typeWas = null;
    if (trackOn) {
      trackOn = false;
      saveTrackPrice(false);
      paintTrack();
    }
  });
  sym.addEventListener("change", () => {
    void readQuote();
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

  const q = new URLSearchParams(location.search);
  const rawSym = (q.get("symbol") ?? "").trim().toUpperCase();
  const isCryptoInit = q.get("asset") === "crypto" || detectInstrumentKind(rawSym) === "crypto";
  if ((q.get("side") ?? "").toUpperCase() === "SELL") (form.querySelector('input[value="sell"]') as HTMLInputElement).checked = true;
  const first = live ? "dollars" : (keptUnit("alpaca", mode, ["shares", "dollars", "percent"]) ?? "shares");
  form.dataset.unit = first;
  unit(first);
  if (isCryptoInit) {
    setAsset("crypto");
    sym.value = rawSym ? toAlpacaCryptoSymbol(rawSym) : "";
  } else {
    sym.value = rawSym;
  }
  syncAutoSession(getServerPhase());

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (busy) return;
    // What was held ends first; then the sizer works the form out once more: a change it makes ends this tap.
    stale();
    if (live) {
      // An order for the hours before is never asked for: it would wait for the next open.
      const was = sessionSel.value;
      syncAutoSession(lastAppliedPhase);
      if (hoursOff()) return setShown(note(`${HOURS_MOVED} Move off the button first.`, "warn"));
      if (sessionSel.value !== was) return setShown(note(HOURS_MOVED, "warn"));
    }
    symDone = sym.value.trim().toUpperCase();
    paintExits();
    const g0 = own.now;
    tg.refresh();
    if (own.now !== g0) return setShown(note(qty.value ? "The sized shares changed: the size shown is the new one. Preview again." : "The shares could not be sized from what shows now: type them, or wait for a price.", "warn"));
    if (actKey() === null) return setShown(note(view && view.on !== true ? "Alpaca is not read as on: preview again once it is." : "Reading the account: preview again in a moment.", "warn"));
    const w: AlpacaWant & { account_key: string } = { ...wantOf(form), account_key: actKey()! };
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
    // The request is made here, once: nothing after the wait reads the form again.
    const req = freeze({
      gen: own.now,
      api,
      broker: "alpaca" as const,
      live,
      account: actKey()!,
      where: String(view?.account?.masked ?? "") || "this mode's account",
      who,
      body: freeze({ ...w }),
    });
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
    const a = previewAnswer(r, "alpaca", live, req.body);
    const here = () => own.ok(req.gen) && key === req.account && mounted();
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
      if (otherMode(r, "alpaca", live)) return tell(`The Preview did not say it is ${live ? "live" : "paper"}: no Send. Preview again.`, "bad");
      return tell(a.why ?? PREVIEW_UNUSABLE, "warn");
    }
    const hold = typeof a.data.hold_for_s === "number" ? a.data.hold_for_s : 120;
    // Its words are never paired with the account asked for when the ticket names another.
    if (a.account !== null && a.account !== req.account) {
      void own.end(holding(a.ref, a.words, hold));
      return tell("The Preview is not for the account shown: no Send. Preview again.", "bad");
    }
    const p = holding(a.ref, `${a.words} · ${a.checked ? `account ${req.where}` : "account not checked"}`, hold);
    // An answer to a form that changed is ended, never shown on what the form shows now.
    if (!here()) return lateHeld(own, p);
    held = p;
    own.keep(p);
    sendBtn.disabled = own.waiting() !== null;
    const holdMins = Math.max(1, Math.round(hold / 60));
    const holdLabel = `Held for ${holdMins} ${holdMins === 1 ? "minute" : "minutes"}.`;
    heldWordsEl = num(p.words, a.data.src);
    heldTextNode = heldWordsEl.firstChild instanceof Text ? heldWordsEl.firstChild : null;
    heldAria = heldWordsEl.getAttribute("aria-label");
    heldLine = h("p", {}, heldWordsEl);
    heldParts = [heldLine, ...factLines(a.data, without), ...feeLines(a.data), h("p", { class: "small dim" }, live ? `${holdLabel} Send places this live order.` : `${holdLabel} Send sends exactly this.`)];
    keepShown(...heldParts);
    paintTrack();
    // Read not whole while it was asked: it waits, said.
    const waitsNow = own.waiting();
    if (waitsNow !== null) waitToSend(waitsNow);
  });

  const pad = padTicket({
    broker: "alpaca",
    live,
    api,
    who,
    own,
    sym,
    symbol: symNow,
    coin: crypto,
    account: () => (key !== null ? { id: key, where: String(view?.account?.masked ?? "") || "this mode's account" } : null),
    quote: () => (fqSym === symNow() ? quoteOfNow(fq, fqAt) : null),
    readQuote: async () => quoteOfNow(await askQuote(symNow()), Date.now()),
    exit: (p) => padExit(p),
    endHeld: () => {
      const ref = held?.ref ?? null;
      if (held) stale();
      return ref;
    },
    mounted,
    show: (...nodes) => setShown(...nodes),
    sendLine: (s) => sendLine(s, "Alpaca"),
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

  /** Still this form's own: held, nothing changed since, the same account, and the form on the page. */
  const mine = (p: HeldReq) => held === p && own.ok(p.gen) && key === p.account && mounted();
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
    const s = sendAnswer(r, "alpaca", live);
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
    const line = () => (s.kind === "held" ? note(HELD_ENDED, "warn") : sendLine(s, "Alpaca"));
    // In the form only while nothing changed there; else, and always when it may be out, above the page.
    const here = own.ok(p.gen) && mounted();
    if (here) setShown(h("p", { class: "small" }, p.words), line());
    else {
      if (shownFor?.isConnected) setShown(note("That order's answer is above the page.", "info"));
      heldLine = null;
      heldWordsEl = null;
      heldTextNode = null;
      heldAria = null;
    }
    if (!here || s.kind === "unclear") orderNotice(`${p.who} · ${p.words}:`, line());
    if (s.kind === "sent" && p.body.side === "buy") xr?.sent();
    if (alive()) void read();
  }

  sendBtn.addEventListener("click", async () => {
    const p = held;
    if (!p || busy) return;
    if (!mine(p)) return dead();
    if (!live) return void (await place(p, () => sendWhole(p)));
    interrupted = false;
    const lapse0 = feed.freshLapses;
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
    const a = armAnswer(r, "alpaca");
    if (a.kind !== "armed") {
      dead();
      return setShown(note(a.kind === "refused" ? a.why : ARM_UNUSABLE, "bad"));
    }
    const stillWaits = own.waiting();
    if (stillWaits !== null) return waitToSend(stillWaits);
    if (interrupted || feed.freshLapses !== lapse0) return syncSend();
    if (!sendLineOk(p)) {
      own.touch();
      return dead();
    }
    busy = true;
    const m = await getWithin(api + "/trading", READ_MS);
    busy = false;
    const on = switchAnswer(m);
    switchRead("alpaca", live, on);
    if (!mine(p)) return dead();
    if (on !== true) {
      dead();
      return setShown(note("Alpaca LIVE trading could not be read as on: nothing was sent. Preview again.", "bad"));
    }
    const waitsBeforeSend = own.waiting();
    if (waitsBeforeSend !== null) return waitToSend(waitsBeforeSend);
    if (interrupted || feed.freshLapses !== lapse0) return syncSend();
    await place(p, () => sendReady(p));
  });

  const clearKey = `station.ticket.cleared.alpaca.${mode}`;
  const clearOldBtn = h(
    "button",
    {
      type: "button",
      class: "mini quiet ap-clear-old",
      hidden: true,
      title: "Hide finished, cancelled, and refused order notes here (full history stays in Orders)",
    },
    "Clear old",
  ) as HTMLButtonElement;
  const ordHead = h("div", { class: "ap-ord-head", hidden: compact }, h("h3", {}, live ? "Your Alpaca LIVE orders" : "Your Alpaca paper orders"), clearOldBtn);
  const paintOpts = (): PaintOrdersOpts => (compact ? { hideFinished: true, short: { symbol: sym.value.trim().toUpperCase() } } : { cleared: loadCleared(clearKey) });
  let lastListCells: CancelCells | null = null;
  let lastListAll = false;
  let lastListKeptWhy: string | null = null;
  const renderOrders = (v: any, activeCells: CancelCells | null, showAll: boolean, keptWhy: string | null = null) => {
    lastListCells = activeCells;
    lastListAll = showAll;
    lastListKeptWhy = keptWhy;
    const opts = paintOpts();
    const counts =
      keptWhy !== null
        ? paintKept(list, v, `not read now (${keptWhy})`, mode, opts)
        : paintOrders(list, v, activeCells, showAll, mode, offered, opts);
    if (keptWhy === null) list.prepend(partly("Alpaca", v?.problem, !compact || !partsOk("alpaca", v) || counts.working + counts.pending + counts.rest + (v?.positions?.length ?? 0) > 0) ?? "");
    clearOldBtn.hidden = compact || counts.rest === 0;
    ordHead.hidden = compact && counts.working === 0 && counts.pending === 0 && keptWhy === null;
    return counts;
  };
  clearOldBtn.addEventListener("click", () => {
    const orders: any[] = view?.orders ?? [];
    const oldIds = orders.filter((x) => !x.working && !pendingRow(x)).map((x) => x.id);
    if (!oldIds.length) return;
    markClearedIds(clearKey, oldIds);
    clear(said);
    clear(cells.told);
    renderOrders(view, lastListCells, lastListAll, lastListKeptWhy);
  });
  if (compact) sym.addEventListener("input", () => (view ? renderOrders(view, lastListCells, lastListAll, lastListKeptWhy) : null));
  const mount = () =>
    own.selfMutate(() => {
      clear(box, tg.banner, form, exitEdit, compact ? null : shown, said, o.held, xl.el, ordHead, cells.told, list);
      // A note said while the form was off the page was put above it.
      if (compact && o.notes && !form.contains(o.notes)) shown.after(o.notes);
    });
  const offered = offeredBy(feed, list, "alpaca", live, () => alive() && !own.gone);

  /** A read the feed took: one read at a time, a good one only when its rows were read later than the last; a failure newer than the last good one keeps its rows, stale. */
  function heard() {
    if (!box.isConnected && view) return;
    if (o.current && !o.current()) return;
    const err = feed.err;
    o.onRead?.(!err);
    const d = feed.view;
    // Only an account read now, whole, with trading on and its positions fresh, is one to act in.
    const named = err || !d || d.on !== true ? null : typeof d.account?.key === "string" && d.account.key.trim() ? d.account.key.trim() : null;
    const next = named !== null && d.positions_fresh === true && d.whole === true ? named : null;
    // The account held read again but not whole, not fresh, not read, or no account named: Send waits for a whole read; what is held, asked or on its way stays. Off, or another account, ends it.
    const off = !err && d?.on !== true;
    const freshWaits = inPlay() && key !== null && next === key && !feed.fresh;
    const waits = (inPlay() && key !== null && next === null && !off && (err ? true : named === key || named === null)) || freshWaits;
    if (waits) {
      paused = err ? `Not read now (${err})` : freshWaits ? "Not read fresh now" : d?.problem ? `Not read whole now (${d.problem})` : "Not read whole now";
      waitToSend(`${paused}: ${WAIT_WHOLE}`);
    } else if (next !== null && next === key && feed.fresh) readWhole();
    // The sizer's name for the account comes from this read, never from the one shown before it.
    const nextScope = next === null ? null : typeof d?.account?.scope === "string" && d.account.scope ? `s${d.account.scope}` : next;
    if (next !== null && next === key && nextScope !== scopeNow) {
      if (held || asking) stale("The account changed or could not be read: preview again.");
      scopeNow = nextScope;
      tg.rescope();
    }
    // Another account, or the account lost with nothing held, ends what was held; it comes back only with a new Preview.
    if (next !== key && !waits) {
      paused = null;
      if (held || asking) stale("The account changed or could not be read: preview again.");
      else void own.drop();
      key = next;
      scopeNow = nextScope;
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
    if (err) {
      xl.paint();
      if (view) {
        renderOrders(view, null, false, err);
        return;
      }
      clearOldBtn.hidden = true;
      ordHead.hidden = false;
      return clear(list, note(`Alpaca ${mode} could not be read: ${err}`, "warn"));
    }
    view = d;
    tg.setView(view);
    paintExits();
    if (live && typeof view.cap === "number") limitNote.textContent = "BUY limit $" + view.cap + ".";
    o.onView?.(view);
    if (!view.on) {
      stale();
      // A view saying off is a switch read as off: every form at this ticket and mode is told.
      switchRead("alpaca", live, false);
      offShown = true;
      // Stops already on still sell with the switch off: every one shows, with what can be done.
      xl.paint();
      const off = [tg.banner, note(live ? ALPACA_LIVE_OFF : ALPACA_OFF, "warn"), h("a", { class: "button", href: live ? "/setup?tab=brokers" : "/setup?tab=news", "data-nav": "1" }, "Setup")];
      if (!hasOpen(view)) return own.selfMutate(() => clear(box, ...off, o.held, xl.el));
      // Paper's orders still show while off, with no Cancel; LIVE's keep theirs.
      own.selfMutate(() => clear(box, ...off, o.held, xl.el, ordHead, cells.told, list));
      renderOrders(view, live ? cells : null, live);
      return;
    }
    if (offShown) {
      offShown = false;
      xl.paint();
      mount();
    }
    paintCryptoOff();
    syncAutoSession(view?.phase ?? getServerPhase());
    renderOrders(view, cells, true);
    syncSend();
  }

  mount();
  every(box, () => void read());
  await read();
}

/** A Send's answer as a line: the order may be out unless the ticket said whole what happened. */
export function sendLine(s: ReturnType<typeof sendAnswer>, broker: string): HTMLElement {
  if (s.kind === "sent") return note(s.words, "good");
  if (s.kind === "refused") return note(s.words, "bad");
  if (s.kind === "held") return note(s.words, "warn");
  return h("div", {}, note(mayBeOut(`your ${broker} orders on this ticket (F3)`), "warn"), s.detail ? h("p", { class: "small" }, `The ticket said: ${s.detail}`) : null);
}

/** The same, from the answer itself. */
export const sendSaid = (r: Reply, broker: OrderBroker, live: boolean): HTMLElement => sendLine(sendAnswer(r, broker, live), broker === "alpaca" ? "Alpaca" : "Webull");

function hasOpen(view: any): boolean {
  return ((view?.orders ?? []) as any[]).some((o) => o.working || o.status === "unclear" || o.status === "sending");
}

export function alpacaBooksPanel(mode: AlpacaMode = "paper"): HTMLElement {
  const list = h("div", { class: "ap-own" });
  const cells = new CancelCells(() => void read());
  const el = h("section", { class: mode === "live" ? "panel ap-books ap-live" : "panel ap-books", hidden: true }, h("h2", {}, mode === "live" ? "ALPACA LIVE · REAL MONEY" : "ALPACA PAPER"), cells.told, list);
  let last: any = null;
  const feed = new ViewFeed({ broker: "alpaca", live: mode === "live" }, () => apiOf(mode) + "/ticket", () => heard());
  const read = () => feed.read();
  const offered = offeredBy(feed, list, "alpaca", mode === "live");
  const open = (v: any) => ({ account: v?.account, orders: ((v?.orders ?? []) as any[]).filter((o) => o.working || pendingRow(o)) });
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
    if (last?.problem) list.prepend(note(`Alpaca: ${last.problem}`, "warn"));
  }
  every(el, () => void read());
  void read();
  return el;
}
