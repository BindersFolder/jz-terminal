import { getWithin, errorOf, READ_MS } from "../api";
import {
  ACTIVE_ACCT_EVENT,
  TRADE_PRICE_EVENT,
  type TradePriceDetail,
  getLastTradingBroker,
  getSavedAccountForBroker,
  getSavedModeForBroker,
  onActiveBroker,
  setActiveBroker,
  setSavedModeForBroker,
  type ActiveBroker,
  brokerMeta,
} from "../activeBroker";
import { modeSwitch } from "../live";
import { switchAnswer, switchRead } from "../orderreq";
import { type Ticket, type TicketControl, NO_MODE, stepBusy } from "../ibkrticket";
import { optionBusy } from "../optionticket";
import { schwabBusy, schwabTicketPage } from "../pages/schwabticket";
import { alpacaBusy, alpacaTicketPage, type AlpacaMode } from "../pages/alpacaticket";
import { readWebullLiveQuote, webullBusy, webullTicketPage, type WebullMode } from "../pages/webullticket";
import { priceNow, readFresh, sidePrice, type Fresh } from "../freshquote";
import { ticket } from "../pages/ticket";
import {
  alpacaModeOf,
  dressAlpaca,
  dressIbkr,
  dressSchwab,
  dressWebull,
  meModeOf,
  modeHeld,
  type Mode,
} from "../pages/oneticket";
import { h, clear, fold, note } from "../ui";
import { brokerGone, hides, loadShown, onShown, shownNow } from "../acctshown";
import { ageWords, isOld, moneyMode, onAccounts, pnlResult, shortName, signed, tone, type Acct } from "../money";
import {
  QUICK_SELL_EVENT,
  computeQuickSellQty,
  emitOrderDraft,
  emitOrdersChanged,
  exitsAway,
  posNumbers,
  sameOrderSym,
  type QuickSellDetail,
} from "../chartOrders";
import { BUCKETS } from "../daytrade/buckets";
import type { ExitBroker } from "../exitapi";
import { troubleWords } from "../exitlines";
import { exitsOf } from "../exitrow";
import { detectInstrumentKind } from "../tradinghours";
import { haltNote, ofTicket } from "../haltlines";
import { haltBadge, haltSays, wasHalted } from "../halts";
import { askjAbout, askjButton } from "../inplay";
import { addAbout, addButton } from "../picks";
import { recordAbout, recordDot } from "../record";
import { say } from "../notices";
import { aimPad } from "../padpress";
import { ticketPrice } from "../ticketprice";
import { lastText } from "../watchrow";
import {
  NOTHING_STAGED,
  ORDER_ENTRY_STAGE_EVENT,
  clearTicketLimit,
  clearTicketSize,
  limitIsFor,
  limitSymbol,
  clickPreview,
  exitWant,
  isTicketNow,
  orderWords,
  priceText,
  ruleWant,
  setTicketNow,
  ticketStock,
  setTicketPrice,
  setTicketSide,
  setTicketSymbol,
  stageOrder,
  stageProblem,
  ticketLimit,
  ticketSize,
  ticketSymbol,
  ticketType,
  ticketWords,
  useTicket,
  type OrderEntryStageDetail,
  type StageAnswer,
  type StageWant,
  type TicketTarget,
} from "../stageorder";
import { QUASI_EVENT, QUASI_STAGE_EVENT, effectiveStopPrice, effectiveTargetPrice, formatRulePx, rulesForSymbol, type QuasiStageDetail } from "../quasistops";

export type TradeBroker = "webull" | "alpaca" | "schwab" | "ibkr";

const TRADE_BROKERS: { id: TradeBroker; label: string }[] = [
  { id: "webull", label: "Webull" },
  { id: "alpaca", label: "Alpaca" },
  { id: "schwab", label: "Schwab" },
  { id: "ibkr", label: "IBKR" },
];

const isTradeBroker = (b: ActiveBroker): b is TradeBroker =>
  b === "webull" || b === "alpaca" || b === "schwab" || b === "ibkr";

const QUOTE_WAIT_MS = 4000;

const qtyText = (x: number) => String(Math.round(x * 1e8) / 1e8);
const workWords = (w: { side: string; qty: number | null; price: number | null; kind: string }) =>
  `${w.side.toUpperCase()} ${w.qty === null ? "" : qtyText(w.qty)}${w.price === null ? ` ${w.kind}` : ` at ${lastText(w.price)}`}`;

const busyNow = () => stepBusy() || optionBusy() || schwabBusy() || alpacaBusy() || webullBusy();

export function quickTradePanel(
  root: HTMLElement,
  opts: { symbol?: string; side?: "BUY" | "SELL"; onSymbol?: (sym: string) => void; own?: string } = {},
) {
  // One of several tickets: its broker is its own, kept under this name.
  const ownKey = opts.own ? `ticket.broker.${opts.own}` : null;
  const ownBroker = (): TradeBroker | null => {
    try {
      const b = ownKey && localStorage.getItem(ownKey);
      return TRADE_BROKERS.find((x) => x.id === b)?.id ?? null;
    } catch {
      return null;
    }
  };
  let broker: TradeBroker = ownBroker() ?? getLastTradingBroker();
  let curSymbol = (opts.symbol ?? "").trim().toUpperCase() || "SPY";
  let curSide: "BUY" | "SELL" = opts.side === "SELL" ? "SELL" : "BUY";
  // Keep the last trading mode (live or paper) used for each broker.
  let webullMode: WebullMode = getSavedModeForBroker("webull");
  let alpacaMode: AlpacaMode = getSavedModeForBroker("alpaca");
  let latestAccts: Acct[] = [];
  let acctsAt = 0;
  let lastView: any = null;
  let readFailed = false;
  let mode: Mode = broker === "schwab" ? { state: "known", live: true, word: "LIVE" } : { state: "reading" };
  let ibkrLive: any = null;
  let modeSeq = 0;
  let mountGen = 0;
  let stopped = false;
  let syncingField = false;
  // Counts what was put in the ticket: a Quick Sell still reading its bid gives way to anything newer.
  let staged = 0;
  let previewTaps = 0;

  const quietly = (fn: () => void) => {
    syncingField = true;
    try {
      fn();
    } finally {
      syncingField = false;
    }
  };
  const setSymField = (form: HTMLFormElement, val: string) => quietly(() => setTicketSymbol(form, broker, val));

  const bindSymbolInput = (form: HTMLFormElement) => {
    const el = form.elements.namedItem("symbol") as HTMLInputElement | null;
    if (!el) return;
    el.addEventListener("change", () => {
      if (syncingField || stopped) return;
      const clean = el.value.trim().toUpperCase();
      if (!clean || clean === curSymbol) return;
      curSymbol = clean;
      dropOldLimit(form);
      syncHeader();
      opts.onSymbol?.(curSymbol);
    });
  };

  let ctl: TicketControl | null = null;
  let lastPreview: { p: any; t: Ticket } | null = null;
  let leaveForm: (() => void) | null = null;
  let switchedForm: ((on: boolean | null) => void) | null = null;
  let repaintEst = () => {};

  const avail = {
    webull: { paper: false, live: false },
    alpaca: { paper: false, live: false },
  };

  const bodyEl = h("div", { class: "qt-body" });
  const titleSym = h("strong", { class: "qt-sym" }, curSymbol);
  const watchBtn = askjButton(curSymbol, "line");
  const addBtn = addButton(curSymbol, "line");
  const recBtn = recordDot(curSymbol);
  const price = ticketPrice({ symbol: () => curSymbol, broker: () => broker, changed: () => drawHeld() });
  // Outside the ticket's box, on a line kept for it: a halt never touches the form or moves a button.
  const halt = haltBadge(() => curSymbol, { line: true, quiet: haltUnread });
  const lines = ofTicket(() => currentForm());
  const haltLines = haltNote({ ...lines, symbol: () => (currentForm() ? lines.symbol() : curSymbol), shape: "few" });
  const qsPill = h("span", { class: "qs-pill", hidden: true });
  const modePill = h("span", { class: "qt-mode" }, "…");
  const modeBar = h("div", { class: "qt-modebar" });
  const msgEl = h("div", { class: "qt-msg", "aria-live": "polite" });
  const acctEl = h("div", { class: "qt-acct", hidden: true });
  const dayEl = h("div", { class: "qt-day" });
  const noAcct = () => {
    clear(acctEl);
    acctEl.hidden = true;
  };
  const showMsg = (text: string, kind: "good" | "warn" | "bad" | "info") => {
    // It may have gone with the ticket it was in.
    if (!frame.contains(msgEl)) bodyEl.before(msgEl);
    clear(
      msgEl,
      h(
        "div",
        { class: "qt-msg-row" },
        note(text, kind),
        h(
          "button",
          {
            type: "button",
            class: "mini quiet qt-msg-x",
            "aria-label": "Dismiss note",
            onclick: () => clear(msgEl),
          },
          "×",
        ),
      ),
    );
  };

  const brokerBtns = new Map<TradeBroker, HTMLButtonElement>();
  const brokerRows = h(
    "div",
    { class: "qt-brokers", role: "group", "aria-label": "Broker" },
    ...TRADE_BROKERS.map((b) => {
      const btn = h("button", { type: "button", "data-broker": b.id, onclick: () => (acctMenu.close(), switchBroker(b.id, true)) }, b.label) as HTMLButtonElement;
      brokerBtns.set(b.id, btn);
      return btn;
    }),
  );
  const acctRows = h("div", { class: "qt-accts", role: "group", "aria-label": "Account" });
  const acctMenu = fold([brokerRows, acctRows], "Account", () => (lastView?.pick && !onCoins() ? h("span", { class: "warn" }, "pick account") : null), acctName);
  // A ticket can fill its picker only after it gave its view.
  acctMenu.el.addEventListener("click", () => drawAcctRows(), true);

  const sellHalfBtn = h("button", { type: "button", class: "qt-sell-half", onclick: () => quickSell(0.5) }, "SELL 50%") as HTMLButtonElement;
  const sellAllBtn = h("button", { type: "button", class: "qt-sell-all", onclick: () => quickSell(1) }, "SELL 100%") as HTMLButtonElement;
  // The stock the two sell, named beside what is held while the symbol's box says another or is not finished.
  const sellOf = h("span", { class: "qt-sell-of", hidden: true });
  const heldQty = h("b", { class: "num" });
  const heldAt = h("span", {});
  const heldPl = h("span", { class: "num" });
  const heldRow = h("div", { class: "qt-held-row" }, h("span", { class: "dim" }, "Held"), heldQty, sellOf, heldAt, heldPl);
  const alsoEl = h("div", { class: "qt-also" });
  // The ticket lists its own broker's stops; one in trouble anywhere else is said here, and nothing stands here without one.
  const troubleEl = h("div", { class: "qt-trouble", "aria-live": "polite", hidden: true });
  const away = exitsAway(() => drawTrouble());
  let troubleShown = "[]";
  // The ticket keeps it under its answer, over its stops and orders.
  const heldEl = h("div", { class: "qt-held" }, heldRow, h("div", { class: "qt-quick-sells" }, sellHalfBtn, sellAllBtn), alsoEl, troubleEl, qsPill);
  const worksEl = h("div", { class: "qt-works" });

  const frame = h(
    "div",
    { class: "qt-compact", "data-broker": broker },
    h("div", { class: "qt-head" }, titleSym, h("div", { class: "qt-tags" }, watchBtn, addBtn, recBtn), price.el),
    h("div", { class: "qt-halt" }, haltLines.line, halt.el),
    h("div", { class: "qt-strip" }, acctMenu.el, modeBar),
    h("div", { class: "qt-money" }, modePill, acctEl),
    dayEl,
    msgEl,
    bodyEl,
  );
  clear(root, frame);

  function currentForm() {
    return bodyEl.querySelector("form") as HTMLFormElement | null;
  }

  function syncQuasiPill() {
    const armed = rulesForSymbol(curSymbol).filter((r) => r.state === "armed");
    if (!armed.length) {
      qsPill.hidden = true;
      qsPill.textContent = "";
      return;
    }
    const r = armed[0];
    const sl = formatRulePx(effectiveStopPrice(r));
    const tp = formatRulePx(effectiveTargetPrice(r));
    const extra = armed.length > 1 ? ` (+${armed.length - 1})` : "";
    qsPill.textContent = `24H SL ${sl} · TP ${tp}${extra}`;
    qsPill.title = `${armed.length} armed all-session Quasi Stop/Target rule(s) for ${curSymbol}`;
    qsPill.hidden = false;
  }

  function syncHeader() {
    titleSym.textContent = curSymbol;
    askjAbout(watchBtn, curSymbol);
    addAbout(addBtn, curSymbol);
    recordAbout(recBtn, curSymbol);
    price.update();
    halt.update();
    haltLines.update();
    syncQuasiPill();
    for (const [id, btn] of brokerBtns) {
      btn.setAttribute("aria-pressed", id === broker ? "true" : "false");
      btn.hidden = id !== broker && brokerGone(shownNow(), brokerMeta(id).label, latestAccts);
    }
    const isLive = mode.state === "known" && !!mode.live;
    frame.classList.toggle("is-live", isLive);
    frame.dataset.broker = broker;
    modePill.className = `qt-mode ${isLive ? "is-live" : mode.state === "known" ? "is-paper" : "is-unk"}`;
    modePill.textContent =
      mode.state === "reading"
        ? "CHECKING…"
        : mode.state === "unknown"
          ? "MODE UNKNOWN"
          : broker === "webull" || broker === "alpaca"
            ? `${broker.toUpperCase()} · ${isLive ? "Real money" : "Paper"}`
            : isLive
              ? "LIVE"
              : "PAPER";
    renderModeBar();
    publishTicket();
  }

  /** A coin at Webull is in its crypto account, whichever stock account the ticket is on. */
  function onCoins(): boolean {
    return broker === "webull" && currentForm()?.dataset.asset === "crypto";
  }

  /** Its key, or null while Webull has not said it. */
  function coinAccount(): string | null {
    const id = lastView?.crypto_account?.account_id;
    return id ? `webull:${webullMode}:${id}` : null;
  }

  /** The account an order in the ticket goes to, as the accounts were read last. */
  function ownAcct(): Acct | null {
    const own = onCoins() ? coinAccount() : ticketAccount();
    return latestAccts.find((a) => (own ? a.key === own : broker === "ibkr" && atTicket(a))) ?? null;
  }
  function atTicket(a: Acct): boolean {
    return a.broker.toLowerCase() === broker && a.live === liveNow();
  }

  function acctName(): string {
    const own = onCoins() ? lastView?.crypto_account : lastView?.account;
    const key = onCoins() ? coinAccount() : ticketAccount();
    const name = TRADE_BROKERS.find((b) => b.id === broker)!.label;
    // A hidden account is not named, on its own ticket either.
    if (key && hides(shownNow(), name, key)) return name;
    return shortName(ownAcct() ?? ({ broker: name, label: String(own?.masked ?? own?.label ?? "") } as Acct));
  }

  /** The ticket's own picker of accounts: its choices stand in the menu too. */
  const acctSelect = () => (bodyEl.querySelector('select[name="account_id"], select.sw-acct-sel') as HTMLSelectElement | null);
  let acctsShown = "";
  function drawAcctRows() {
    const sel = onCoins() ? null : acctSelect();
    const all = [...(sel?.options ?? [])].filter((x) => x.value);
    const now = JSON.stringify([sel?.value, sel?.disabled, all.map((x) => [x.value, x.textContent])]);
    if (now === acctsShown) return;
    acctsShown = now;
    clear(
      acctRows,
      ...(all.length > 1 || (all.length && !sel!.value) ? all : []).map((x) =>
        h(
          "button",
          {
            type: "button",
            disabled: sel!.disabled,
            "aria-pressed": String(x.value === sel!.value),
            onclick: () => {
              acctMenu.close();
              const s = acctSelect();
              if (!s || s.value === x.value) return;
              s.value = x.value;
              s.dispatchEvent(new Event("change", { bubbles: true }));
            },
          },
          x.textContent,
        ),
      ),
    );
  }

  function drawDay() {
    const a = ownAcct();
    const p = a?.read ? (a.pnls.find((x) => x.key === "day") ?? null) : null;
    const old = !!a && isOld(a, (Date.now() - acctsAt) / 1000);
    clear(dayEl, h("span", { class: "dim" }, "Day"), h("span", { class: `num ${p ? tone(p.dollars) : "dim"}${old ? " is-old" : ""}`, title: a ? `Read ${ageWords(a, (Date.now() - acctsAt) / 1000)}` : "" }, p ? pnlResult(p) : "–"));
  }

  /** Another account in short: its broker only where that is not the ticket's. */
  const whereIs = (a: Acct) => `${a.broker.toLowerCase() === broker ? "" : `${a.broker} `}${moneyMode(a)}${shortName(a).slice(a.broker.length)}`;

  /** What other accounts hold or have working in the symbol, one line each. */
  function elsewhere(): string[] {
    const own = ticketAccount();
    const coin = detectInstrumentKind(curSymbol) === "crypto";
    const out: string[] = [];
    for (const a of latestAccts) {
      if (a.hidden || (atTicket(a) && (broker === "ibkr" || coin || own === null || a.key === own))) continue;
      const where = whereIs(a);
      const at = posNumbers((a.positions ?? []).find((p) => sameOrderSym(String(p?.symbol ?? ""), curSymbol)));
      if (at) out.push(`${qtyText(at.qty)} in ${where}`);
      for (const w of a.working ?? []) if (sameOrderSym(w.symbol, curSymbol)) out.push(`${workWords(w)} in ${where}`);
    }
    return out;
  }

  /** What Webull's crypto account holds is not read here, and the ticket's own positions are a stock account's. */
  function coinUnread(): boolean {
    return broker === "webull" && detectInstrumentKind(curSymbol) === "crypto";
  }

  /** Whether the ticket's own positions are read: null before its first answer or with trading off. An empty list says nothing is held only when this is true. */
  function heldRead(): boolean | null {
    if (coinUnread()) return null;
    if (broker === "ibkr" || (!lastView && !readFailed)) return ownAcct()?.positions_read ? true : null;
    if (lastView?.on === false) return null;
    return !readFailed && lastView.positions_fresh !== false && (broker !== "schwab" || !!lastView.account);
  }

  /** What is held in the ticket's account, and what its two SELL buttons sell. */
  function drawHeld() {
    const form = currentForm();
    sellOf.textContent = curSymbol;
    sellOf.hidden = !form || sameOrderSym(ticketSymbol(form), curSymbol);
    const typed = (form?.elements.namedItem("symbol") as HTMLInputElement | null)?.closest("[hidden]") ? false : !sellOf.hidden;
    frame.classList.toggle("is-typing", typed);

    const own = ownPosition(curSymbol);
    const acct = ownAcct();
    const listed = hasContracts(curSymbol) ? null : (acct?.positions ?? []).find(isShown);
    const free = findHeldOrRecentQty(curSymbol);
    const at = posNumbers(own) ?? (own || !free ? null : posNumbers(listed));
    const qty = at?.qty || free;
    const avg = at?.avg ?? (qty ? (posNumbers(listed)?.avg ?? null) : null);
    const read = heldRead();
    heldQty.textContent = qty ? qtyText(qty) : read ? "none" : read === null ? "–" : "not read";
    heldQty.className = `num${!qty && read === false ? " warn" : ""}`;
    heldQty.title = !qty && coinUnread() ? "The terminal does not read what Webull's crypto account holds." : "";
    heldAt.textContent = qty && avg ? `at ${lastText(avg)}` : "";
    const now = price.now();
    const pl = qty && avg && now ? (now.price - avg) * qty : qty ? (posNumbers(listed)?.pl ?? null) : null;
    const pct = pl !== null && avg ? (pl / Math.abs(avg * qty)) * 100 : null;
    heldPl.textContent = pl === null ? "" : `${signed(pl)}${pct === null ? "" : ` ${pct < 0 ? "−" : "+"}${Math.abs(pct).toFixed(2)}%`}`;
    heldPl.className = `num ${pl === null ? "" : tone(pl)}${now?.old ? " is-old" : ""}`;
    for (const [btn, part] of [[sellHalfBtn, 0.5], [sellAllBtn, 1]] as const) {
      const n = computeQuickSellQty(free, part, detectInstrumentKind(curSymbol) === "crypto");
      btn.title = n > 0 ? `Puts SELL ${qtyText(n)} ${curSymbol} in the ticket and previews it` : "";
    }
    const others = elsewhere();
    const selling = qty > free ? `${qtyText(free)} free to sell` : "";
    const also = others.length ? `Also ${others[0]}${others.length > 1 ? ` +${others.length - 1} more` : ""}` : "";
    // The last buy may not be all there is, so it is never said to be what is held.
    const bought = !qty && coinUnread() && coinAccount() ? justBought(curSymbol, coinAccount()) : 0;
    const last = bought ? `Last buy here ${qtyText(bought)}` : "";
    clear(alsoEl, last || null, last && also ? " · " : null, selling ? qtyText(free) : null, selling ? h("span", { class: "dim" }, " free to sell") : null, selling && also ? " · " : null, also || null);
    const all = [last, selling, ...others.map((x) => `Also ${x}`)].filter(Boolean).join(". ");
    if (all) alsoEl.dataset.src = alsoEl.title = all;
    else {
      delete alsoEl.dataset.src;
      alsoEl.title = "";
    }
    drawTrouble();
    // The other tickets list their own orders, with a Cancel. IBKR's is in Orders.
    const works = broker === "ibkr" ? (acct?.working ?? []).filter((w) => sameOrderSym(w.symbol, curSymbol)) : [];
    clear(worksEl, ...works.map((w) => h("p", { class: "qt-work" }, h("span", { class: "dim" }, "Working "), workWords(w))));
  }

  function isShown(l: any): boolean {
    return sameOrderSym(String(l?.symbol ?? ""), curSymbol);
  }
  /** An account that holds the symbol, long or short, or has an order working in it. */
  function holds(a: Acct): boolean {
    return (a.positions ?? []).some((p) => isShown(p) && posNumbers(p)) || (a.working ?? []).some(isShown);
  }

  /** The places whose stops the ticket does not list: LIVE always, as reading its list asks nothing of the broker; PAPER where the symbol is held, long or short, or ordered. */
  function drawTrouble() {
    const mine = broker === "alpaca" ? `alpaca-${alpacaMode}` : broker === "webull" ? `webull-${webullMode}` : "";
    const there = (b: { broker: string; live: boolean }, a: Acct) => a.broker.toLowerCase() === b.broker && a.live === b.live;
    away.want(BUCKETS.filter((b) => b.id !== mine && (b.live || latestAccts.some((a) => there(b, a) && holds(a)))).map((b) => b.id));
    // The ticket's list warns of its own, but for a sale that is only slow.
    const slow = mine ? exitsOf(lastView, broker as ExitBroker).filter((r) => r.status === "selling" && r.watch !== "halted" && r.watch !== "not_checked") : [];
    const lines = [...slow, ...away.rows()].flatMap((r) => {
      const words = isShown(r) ? troubleWords(r) : null;
      if (!words) return [];
      const live = r.mode === "live";
      const at = latestAccts.filter((a) => there({ broker: r.broker, live }, a));
      const named = r.account ? at.find((a) => a.key === `${r.broker}:${r.mode}:${r.account}`) : at[0];
      const none = { broker: r.broker === "alpaca" ? "Alpaca" : "Webull", mode: r.mode, live, label: r.account ? `…${r.account.slice(-4)}` : "" } as Acct;
      return [{ says: `${words} in ${whereIs(named ?? none)}`, more: [r.words, r.watch_words].filter(Boolean).join(" ") }];
    });
    const now = JSON.stringify(lines);
    if (now === troubleShown) return;
    troubleShown = now;
    troubleEl.hidden = !lines.length;
    clear(troubleEl, ...lines.map((l) => h("p", { class: "warn", title: l.more }, l.says)));
  }

  /** The halts list cannot be read, and this symbol is only looked at, held and ordered in no account: said once, not kept on the ticket. */
  function haltUnread(): boolean {
    const says = haltSays(curSymbol);
    if (says.kind !== "old" && says.kind !== "unknown") return false;
    if (wasHalted(curSymbol) || posNumbers(ownPosition(curSymbol)) || findHeldOrRecentQty(curSymbol) > 0) return false;
    if (/^Reading/.test(says.text)) return true;
    // Held elsewhere counts as well, and what the ticket could not read may be held.
    if (latestAccts.some(holds) || heldRead() === false) return false;
    if (says.kind === "old") say("halts.read", `${says.text}. A halt may not show.`);
    return true;
  }

  function publishTicket() {
    acctMenu.say();
    drawAcctRows();
    drawDay();
    drawHeld();
    if (!stopped) setTicketNow(root, { broker, live: liveNow(), account: ticketAccount(), ...(broker === "ibkr" && mode.state !== "known" ? { unread: true } : {}) });
  }

  function renderModeBar() {
    if (broker === "schwab") {
      return clear(modeBar, h("span", { class: "ot-fixed", title: "Real money only" }, "LIVE"));
    }
    if (broker === "webull" || broker === "alpaca") {
      const sel = broker === "webull" ? webullMode : alpacaMode;
      const canLive = broker === "webull" ? avail.webull.live : avail.alpaca.live;
      const pBtn = h(
        "button",
        {
          type: "button",
          class: "mini",
          "aria-pressed": sel === "paper" ? "true" : "false",
          onclick: () => flipPaperLive("paper"),
        },
        "PAPER",
      );
      const lBtn =
        canLive || sel === "live"
          ? h(
              "button",
              {
                type: "button",
                class: "mini qt-live-btn",
                "aria-pressed": sel === "live" ? "true" : "false",
                onclick: () => flipPaperLive("live"),
              },
              "LIVE",
            )
          : h(
              "a",
              {
                class: "mini dim",
                href: "/setup?tab=brokers",
                "data-nav": "1",
                title: `Enable live ${broker} trading in Setup`,
              },
              "LIVE",
            );
      return clear(modeBar, h("span", { class: "seg qt-sw", role: "group", "aria-label": "Trading mode" }, pBtn, lBtn));
    }
    if (mode.state !== "known" || !ibkrLive?.login_set || !ibkrLive?.modes?.me) {
      return clear(
        modeBar,
        mode.state === "known" ? h("span", { class: mode.live ? "ot-fixed" : "qt-paper" }, mode.live ? "LIVE" : "PAPER") : null,
        " ",
        h("a", { class: "mini", href: "/strategies", "data-nav": "1" }, "IBKR mode"),
      );
    }
    const me = ibkrLive.modes.me;
    return clear(
      modeBar,
      modeSwitch("me", me.mode, me.src, true, me.switching ?? undefined, !!me.not_taken, {
        who: "IBKR",
        done: (w) => {
          showMsg(w, "good");
          void readMode();
        },
        starting: () => {
          ctl?.stale();
          repaintEst();
          showMsg("Mode change started: preview again.", "warn");
        },
        loginAt: "/strategies",
      }),
    );
  }

  function flipPaperLive(sel: "paper" | "live") {
    if (busyNow()) return showMsg("Finish the in-flight order before switching mode.", "warn");
    if (broker === "webull") {
      if (webullMode === sel) return;
      webullMode = sel;
      setSavedModeForBroker("webull", sel);
    } else if (broker === "alpaca") {
      if (alpacaMode === sel) return;
      alpacaMode = sel;
      setSavedModeForBroker("alpaca", sel);
    }
    mode = { state: "reading" };
    syncHeader();
    mountTicket();
    void readMode();
  }

  function applyPendingToForm() {
    const form = currentForm();
    if (!form) return;
    const symEl = form.elements.namedItem("symbol") as HTMLInputElement | null;
    if (symEl && symEl.value.trim().toUpperCase() !== curSymbol) {
      setSymField(form, curSymbol);
    }
    setTicketSide(form, curSide);
  }

  async function readMode(): Promise<Mode> {
    if (stopped) return mode;
    if (broker === "schwab") {
      mode = { state: "known", live: true, word: "LIVE" };
      syncHeader();
      return mode;
    }
    if (broker === "webull") {
      const mine = ++modeSeq;
      const sel = webullMode;
      const r = await getWithin(sel === "live" ? "/api/webull/live/trading" : "/api/webull/trading", READ_MS);
      switchRead("webull", sel === "live", switchAnswer(r));
      const got = alpacaModeOf(sel, r, "Webull");
      if (mine !== modeSeq || broker !== "webull" || sel !== webullMode || stopped) return got;
      switchedForm?.(switchAnswer(r));
      mode = got;
      syncHeader();
      return mode;
    }
    if (broker === "alpaca") {
      const mine = ++modeSeq;
      const sel = alpacaMode;
      const r = await getWithin(sel === "live" ? "/api/alpaca/live/trading" : "/api/alpaca/trading", READ_MS);
      switchRead("alpaca", sel === "live", switchAnswer(r));
      const got = alpacaModeOf(sel, r, "Alpaca");
      if (mine !== modeSeq || broker !== "alpaca" || sel !== alpacaMode || stopped) return got;
      switchedForm?.(switchAnswer(r));
      mode = got;
      syncHeader();
      return mode;
    }
    const mine = ++modeSeq;
    const was = mode;
    const r = await getWithin("/api/live", READ_MS);
    const got = meModeOf(r);
    if (mine !== modeSeq || broker !== "ibkr" || stopped) return got;
    ibkrLive = errorOf(r) ? null : r.data;
    mode = got;
    if (mode.state !== "known" || was.live !== mode.live) {
      if (ctl?.fresh()) {
        ctl.stale();
        repaintEst();
        showMsg(mode.state === "known" ? `Mode is now ${mode.word}: preview again.` : NO_MODE, "warn");
      }
    }
    syncHeader();
    return mode;
  }

  function emitDraftFromForm(form: HTMLFormElement) {
    const orderType = ticketType(form);
    const px = ticketLimit(form);
    emitOrderDraft({
      symbol: curSymbol,
      side: curSide,
      qty: ticketSize(form),
      orderType,
      limitPrice: orderType === "limit" && px > 0 ? px : null,
      broker,
    });
  }

  /** A limit set for another symbol is not this one's. */
  function dropOldLimit(form: HTMLFormElement) {
    const was = limitSymbol(form);
    if (was && !sameOrderSym(was, ticketSymbol(form))) clearTicketLimit(form);
  }

  function wireDraftSync(form: HTMLFormElement) {
    const onEdit = (e: Event) => {
      if (/^limit/.test((e.target as HTMLInputElement | null)?.name ?? "")) limitIsFor(form);
      if (stopped) return;
      const side = e.target as HTMLInputElement | null;
      if (side?.name === "side" && side.checked && !syncingField) {
        curSide = side.value.toUpperCase() === "SELL" ? "SELL" : "BUY";
        syncHeader();
      } else publishTicket();
      emitDraftFromForm(form);
    };
    form.addEventListener("input", onEdit);
    form.addEventListener("change", onEdit);
    form.addEventListener("submit", () => previewTaps++);
    form.addEventListener("click", (e) => {
      const btn = (e.target as HTMLElement | null)?.closest("button");
      if (btn && /send/i.test(btn.textContent ?? "")) {
        setTimeout(() => emitOrdersChanged(), 800);
      }
    });
  }

  /** The ticket's own rows of a symbol. */
  function ownRows(sym: string): any[] {
    return (Array.isArray(lastView?.positions) ? lastView.positions : []).filter((x: any) => sameOrderSym(String(x?.symbol ?? ""), sym));
  }
  /** Webull lists an option under its stock's symbol. The Accounts list has it too, but does not say which it is. */
  function isContract(x: any): boolean {
    return broker === "webull" && x?.asset === "other";
  }
  function hasContracts(sym: string): boolean {
    return ownRows(sym).some(isContract);
  }

  function ownPosition(sym: string): any {
    const p = ownRows(sym).find((x) => !isContract(x));
    if (!p || broker !== "schwab") return p;
    // Schwab's list has no free count: its working sales are taken off.
    const long = Number(p.long ?? 0);
    const selling = (Array.isArray(lastView.working) ? lastView.working : [])
      .filter((o: any) => /^SELL/.test(String(o?.instruction)) && sameOrderSym(String(o?.symbol ?? ""), sym))
      .reduce((n: number, o: any) => n + Math.max(0, Number(o.quantity ?? 0) - Number(o.filled ?? 0)), 0);
    return { ...p, qty: long || -Number(p.short ?? 0), free: Math.max(0, long - selling) };
  }

  /** Held, with every share in a sale already working. */
  function allInSales(p: any): boolean {
    return Number(p?.free ?? NaN) === 0 && Number(p?.qty ?? 0) > 0;
  }

  function findHeldOrRecentQty(sym: string): number {
    const hit = ownPosition(sym);
    const freeRaw = Number(hit?.free ?? hit?.qty ?? hit?.shares ?? hit?.long ?? 0);
    if (Number.isFinite(freeRaw) && (freeRaw > 0 || allInSales(hit))) return freeRaw;

    const own = ticketAccount();
    const matched = latestAccts.filter((a) => a.broker.toLowerCase() === broker && a.live === liveNow() && (broker === "ibkr" || detectInstrumentKind(sym) === "crypto" || a.key === own));
    // The ticket's own fresh read of nothing held is the newer word.
    const readFlat = hasContracts(sym) || (!hit && lastView?.positions_fresh === true && detectInstrumentKind(sym) !== "crypto");
    for (const a of readFlat ? [] : matched) {
      for (const p of a.positions ?? []) {
        if (!sameOrderSym(String(p?.symbol ?? ""), sym)) continue;
        const q = Number(p?.qty ?? p?.shares ?? p?.quantity ?? 0);
        if (Number.isFinite(q) && q > 0) return q;
      }
    }

    // Just-bought fallback: inspect most recent filled/sent BUY order row if position snapshot lags.
    return justBought(sym, own);
  }

  /** What the last filled BUY in this account left, less what was sold after it. */
  function justBought(sym: string, own: string | null): number {
    const orders: any[] = Array.isArray(lastView?.orders) ? lastView.orders : [];
    let sold = 0;
    for (const o of orders) {
      if (!sameOrderSym(String(o?.symbol ?? ""), sym)) continue;
      if (o?.account_id && own !== `webull:${liveNow() ? "live" : "paper"}:${o.account_id}`) continue;
      const fq = Number(o?.filled_qty ?? 0);
      if (!String(o?.side ?? "").toUpperCase().includes("BUY")) {
        if (fq > 0) sold += fq;
        continue;
      }
      const st = `${o?.status ?? ""} ${o?.state ?? ""}`.toLowerCase();
      if (st.includes("cancel") || st.includes("reject") || st.includes("refus") || st.includes("fail")) continue;
      if (Number.isFinite(fq) && fq > 0) return Math.max(0, Math.round((fq - sold) * 1e9) / 1e9);
    }
    return 0;
  }

  function liveNow(): boolean {
    return broker === "webull" ? webullMode === "live" : broker === "alpaca" ? alpacaMode === "live" : broker === "schwab" || (mode.state === "known" && !!mode.live);
  }

  /** The Accounts card key of the account the ticket shows, or null while it is not read. */
  function ticketAccount(): string | null {
    const word = liveNow() ? "live" : "paper";
    if (broker === "alpaca") return `alpaca:${word}`;
    if (broker === "schwab") return lastView?.account?.key ? `schwab:${lastView.account.key}` : null;
    if (broker !== "webull") return null;
    const picked = (currentForm()?.elements.namedItem("account_id") as HTMLSelectElement | null)?.value;
    const id = picked || lastView?.account?.account_id;
    return id ? `webull:${word}:${id}` : null;
  }

  /** Why an order meant for one ticket cannot go in the one shown, or null. */
  function wrongTicket(t: TicketTarget | null | undefined, sym: string): string | null {
    if (!t) return null;
    const there = ticketWords(t.broker, t.live);
    const here = ticketWords(broker, liveNow());
    if (t.broker.toLowerCase() !== broker || t.live !== liveNow())
      return `That is at ${there}, and Quick Trade is on ${here}: ${t.broker.toLowerCase() !== broker ? "pick the broker" : `tap ${t.live ? "LIVE" : "PAPER"}`} there first.`;
    if (!t.account || broker === "ibkr" || detectInstrumentKind(sym) === "crypto") return null;
    const own = ticketAccount();
    if (own === null) return `The ${here} ticket has not read its account yet: try again in a moment.`;
    const label = (key: string) => latestAccts.find((a) => a.key === key)?.label ?? `…${key.slice(-4)}`;
    return own === t.account ? null : `That is in ${label(t.account)}, and the ${here} ticket is on ${label(own)}: pick the account in the ticket first.`;
  }

  /** Every helper's way into the ticket: the whole order as asked, or nothing and why. */
  function stage(w: StageWant, o: { target?: TicketTarget | null; dry?: boolean; preview?: boolean } = {}): StageAnswer {
    const no = (words: string): StageAnswer => ({ ok: false, words: `${words} ${NOTHING_STAGED}` });
    const wrong = wrongTicket(o.target, w.symbol);
    if (wrong) return { ...no(wrong), elsewhere: true };
    if (busyNow()) return no("Finish the order in flight first.");
    const form = currentForm();
    if (!form) return no("The ticket is not open.");
    const problem = stageProblem(form, broker, liveNow(), w);
    if (problem) return no(problem);
    if (o.dry) return { ok: true, words: orderWords(w) };
    staged++;
    let said!: StageAnswer;
    quietly(() => (said = stageOrder(form, broker, liveNow(), w)));
    if (said.ok) {
      curSymbol = w.symbol.trim().toUpperCase();
      curSide = w.side;
      syncHeader();
      dropOldLimit(form);
    }
    emitDraftFromForm(form);
    return said.ok && o.preview && !clickPreview(form) ? { ...said, previewed: false } : said;
  }

  function bidNow(sym: string): number {
    const q = sameOrderSym(String(lastView?.quote?.symbol ?? ""), sym) ? lastView.quote : sameOrderSym(String(lastView?.instrument?.symbol ?? ""), sym) ? lastView.instrument.quote : null;
    const bid = Number(q?.bid ?? q?.price ?? q?.last ?? 0);
    return Number.isFinite(bid) && bid > 0 ? bid : 0;
  }

  /** The bid of the quote Day trade prices this stock from, 0 with none fresh: the ticket's own view has no quote. */
  async function readBid(sym: string, overnight: boolean): Promise<number> {
    let f: Fresh | null = await readFresh(sym, QUOTE_WAIT_MS, broker);
    if (f.problem !== undefined && overnight) f = await readWebullLiveQuote(sym, true, QUOTE_WAIT_MS);
    return sidePrice(priceNow(f), "sell") ?? 0;
  }

  /** The price the ticket's own account values the position at. For a stock at Webull or Alpaca it can be an old trade: no price to sell at. */
  function heldPrice(sym: string): number {
    if (broker === "webull" || (broker === "alpaca" && detectInstrumentKind(sym) !== "crypto")) return 0;
    const p = ownPosition(sym);
    const px = Number(p?.current_price ?? (p?.market_value && p?.long ? p.market_value / p.long : 0));
    return Number.isFinite(px) && px > 0 ? px : 0;
  }

  /** bid: the one read for this tap, for an Alpaca stock at a limit. */
  function quickSell(fraction: 0.5 | 1, symOverride?: string, from?: TicketTarget | null, bid?: number): boolean {
    const no = (words: string) => (showMsg(words, "warn"), false);
    if (stopped) return false;
    const sym = symOverride?.trim().toUpperCase() || curSymbol;
    const wrong = wrongTicket(from, sym);
    if (wrong) return no(`${wrong} ${NOTHING_STAGED}`);
    const form = currentForm();
    if (!form) return false;
    const coin = detectInstrumentKind(sym) === "crypto";
    const sellQty = computeQuickSellQty(findHeldOrRecentQty(sym), fraction, coin);
    const unread = broker !== "ibkr" && (!lastView || (broker === "schwab" && !lastView.account));
    if (!(sellQty > 0) && unread)
      return no(`${lastView?.problem ? `Schwab could not be read just now (${lastView.problem}).` : `The ${ticketWords(broker, liveNow())} ticket has not read its account yet: try again in a moment.`} ${NOTHING_STAGED}`);
    if (!(sellQty > 0) && coin && broker === "webull") return no(`The terminal does not read what Webull's crypto account holds: type the size to sell. ${NOTHING_STAGED}`);
    if (!(sellQty > 0))
      return no(allInSales(ownPosition(sym)) ? `All your ${sym} on ${ticketWords(broker, liveNow())} is in a sale already working: cancel that one first.` : `No open or recent BUY position found for ${sym} on ${ticketWords(broker, liveNow())}.`);
    const type = ticketType(form);
    const price = bid || bidNow(sym) || heldPrice(sym) || (type === "limit" && sameOrderSym(sym, limitSymbol(form)) ? ticketLimit(form) : 0);
    const asked: StageWant = { symbol: sym, side: "SELL", qty: sellQty, type, limitPrice: price, tif: "DAY" };
    const { want, says } = exitWant(form, broker, asked);
    if (!want) return no(`${says} ${NOTHING_STAGED}`);
    const hours = (form.elements.namedItem("session") as HTMLSelectElement | null)?.value ?? "regular";
    if (want.type === "limit" && broker === "alpaca" && !coin && bid === undefined) {
      const gen = mountGen;
      const n = ++staged;
      const shows = () => `${ticketSymbol(form)} ${curSide} ${previewTaps}`;
      const was = shows();
      showMsg(`Reading the bid for ${sym}…`, "info");
      void readBid(sym, hours === "overnight").then((b) => {
        if (stopped || gen !== mountGen || n !== staged) return;
        if (shows() !== was) return no(`The ticket changed while the bid for ${sym} was read: sell again. ${NOTHING_STAGED}`);
        quickSell(fraction, sym, from, b);
      });
      return true;
    }
    if (want.type === "limit" && !(price > 0)) return no(`No live price for ${sym} yet: type its limit${broker === "ibkr" || (!coin && hours !== "regular") ? "" : " or pick MARKET"}, then sell again. ${NOTHING_STAGED}`);
    const said = stage(want, { preview: true });
    showMsg(said.ok ? `Quick Sell ${Math.round(fraction * 100)}%: ${said.words}. ${says ? `${says} ` : ""}${said.previewed === false ? "Tap" : "Check the"} Preview, then Send.` : said.words, "warn");
    return said.ok;
  }

  function mountTicket() {
    leaveForm?.();
    leaveForm = null;
    switchedForm = null;
    ctl = null;
    lastPreview = null;
    // The old ticket's positions and prices are not this one's.
    lastView = null;
    readFailed = false;
    repaintEst = () => {};
    clear(msgEl);
    bodyEl.before(msgEl);
    noAcct();

    const gen = ++mountGen;
    const current = () => !stopped && gen === mountGen;
    // The account's lines show only as read now and with trading on; else they go nowhere: under the form they would be as old.
    let on = false;
    let unread = false;
    const nowhere = h("div");
    const acctTop = () => (current() && on && !unread ? acctEl : nowhere);
    const onRead = (ok: boolean) => {
      if (!current()) return;
      unread = readFailed = !ok;
      if (ok) return;
      clear(acctEl, h("span", { class: "warn" }, "Account not read now"));
      acctEl.hidden = false;
      drawHeld();
    };
    const leave = (fn: () => void) => (leaveForm = fn);
    const onSwitch = (fn: (on: boolean | null) => void) => (switchedForm = fn);

    const box = h("div", { class: "qt-ticket" });
    clear(bodyEl, box);

    if (broker === "webull") {
      let v: any = null;
      let repaint = () => {};
      const sel = webullMode;
      void webullTicketPage(box, {
        mode: sel,
        compact: true,
        notes: msgEl,
        held: heldEl,
        current,
        leave,
        onSwitch,
        onView: (x) => {
          if (!current()) return;
          v = x;
          lastView = x;
          on = x?.on === true;
          if (x) {
            avail.webull[sel] = on;
            syncHeader();
          }
          repaint();
          if (!on) noAcct();
        },
        onRead,
      });
      const form = box.querySelector("form.wb-form") as HTMLFormElement | null;
      if (form) {
        repaint = dressWebull(form, () => v, sel, acctTop);
        // The account over the ticket is the one of what it trades now.
        form.addEventListener("click", (e) => (e.target as Element).closest("button[data-asset]") && syncHeader());
        applyPendingToForm();
        bindSymbolInput(form);
        wireDraftSync(form);
      }
      return;
    }

    if (broker === "alpaca") {
      let v: any = null;
      let repaint = () => {};
      const sel = alpacaMode;
      void alpacaTicketPage(box, {
        mode: sel,
        compact: true,
        notes: msgEl,
        held: heldEl,
        current,
        leave,
        onSwitch,
        onView: (x) => {
          if (!current()) return;
          v = x;
          lastView = x;
          avail.alpaca[sel] = on = x?.on === true;
          syncHeader();
          repaint();
          if (!on) noAcct();
        },
        onRead,
      });
      const form = box.querySelector("form.ap-form") as HTMLFormElement | null;
      if (form) {
        repaint = dressAlpaca(form, () => v, sel, acctTop);
        applyPendingToForm();
        bindSymbolInput(form);
        wireDraftSync(form);
      }
      return;
    }

    if (broker === "schwab") {
      let v: any = null;
      let repaint = () => {};
      void schwabTicketPage(box, {
        compact: true,
        notes: msgEl,
        held: heldEl,
        onFill: (symbol, side) => {
          if (!current()) return;
          curSymbol = symbol.trim().toUpperCase();
          curSide = side;
          syncHeader();
        },
        onView: (x) => {
          if (!current()) return;
          v = x;
          lastView = x;
          on = !!x;
          publishTicket();
          repaint();
          if (!on) noAcct();
        },
        onRead,
      });
      const form = box.querySelector("form.sw-form") as HTMLFormElement | null;
      if (form) {
        repaint = dressSchwab(form, () => v, acctTop);
        applyPendingToForm();
        bindSymbolInput(form);
        wireDraftSync(form);
      }
      return;
    }

    let repaint = () => {};
    ctl = ticket(box, {
      gate: async (p, t) => {
        lastPreview = { p, t };
        repaint();
        return modeHeld(p, await readMode());
      },
      previewed: () => repaint(),
      staled: () => repaint(),
    });
    const form = box.querySelector("form.ticket") as HTMLFormElement | null;
    const c = ctl;
    box.after(heldEl, worksEl);
    if (form) {
      repaint = dressIbkr(form, () => lastPreview, () => c.fresh(), msgEl);
      repaintEst = () => repaint();
      applyPendingToForm();
      bindSymbolInput(form);
      wireDraftSync(form);
    }
  }

  function switchBroker(next: TradeBroker, userInitiated: boolean) {
    if (next === broker) return;
    if (busyNow()) {
      if (userInitiated) showMsg("Finish the in-flight order before switching broker.", "warn");
      return;
    }
    broker = next;
    if (userInitiated && ownKey) {
      try {
        localStorage.setItem(ownKey, next);
      } catch {
        // Kept until the page is left.
      }
    }
    if (userInitiated) setActiveBroker(next, { syncChart: false });
    mode = next === "schwab" ? { state: "known", live: true, word: "LIVE" } : { state: "reading" };
    syncHeader();
    mountTicket();
    void readMode();
  }

  function show(sym: string) {
    const clean = sym.trim().toUpperCase();
    if (!clean) return;
    if (clean !== curSymbol) clear(msgEl);
    curSymbol = clean;
    syncHeader();
    const form = currentForm();
    if (!form) return;
    setSymField(form, curSymbol);
    drawHeld();
    dropOldLimit(form);
  }

  /** Another window's stock: no shares and no price typed for the one before stay. */
  function showFresh(sym: string) {
    const other = sym.trim().toUpperCase() !== curSymbol;
    show(sym);
    const form = currentForm();
    if (other && form) {
      clearTicketSize(form);
      clearTicketLimit(form);
    }
  }

  function setSide(side: "BUY" | "SELL") {
    curSide = side;
    syncHeader();
    const form = currentForm();
    if (form) setTicketSide(form, side);
  }

  function probeSwitch(b: "webull" | "alpaca") {
    void getWithin(`/api/${b}/trading`, READ_MS).then((r) => {
      const on = switchAnswer(r);
      switchRead(b, false, on);
      avail[b].paper = on === true;
      if (broker === b) syncHeader();
    });
    void getWithin(`/api/${b}/live/trading`, READ_MS).then((r) => {
      const on = switchAnswer(r);
      switchRead(b, true, on);
      avail[b].live = !errorOf(r) && r.data?.keys === true && (on === true || Number(r.data?.working ?? 0) > 0);
      if (broker === b) syncHeader();
    });
  }

  void loadShown();
  const offAccts = onAccounts((accts, at) => {
    latestAccts = accts;
    acctsAt = at;
    syncHeader();
  });
  const offShown = onShown(() => syncHeader());

  probeSwitch("webull");
  probeSwitch("alpaca");
  syncHeader();
  mountTicket();
  void readMode();

  const onPricePick = (ev: Event) => {
    const d = (ev as CustomEvent<TradePriceDetail>).detail;
    if (!d || typeof d.price !== "number" || !Number.isFinite(d.price) || d.price <= 0) return;
    const form = currentForm();
    if (d.symbol && !sameOrderSym(d.symbol, curSymbol) && !(form && sameOrderSym(d.symbol, ticketSymbol(form)))) return;
    const px = priceText(d.symbol ?? curSymbol, d.price);
    const why = !form
      ? `The ticket is not open: the price ${px} was not used.`
      : busyNow()
        ? `Finish the order in flight first: the price ${px} was not used.`
        : setTicketPrice(form, d.price, d.symbol);
    (d.results ??= []).push({ ok: !why, words: why ?? `Limit ${px} is in the ticket.` });
    if (why) showMsg(why, "warn");
  };
  if (typeof window !== "undefined") {
    window.addEventListener(TRADE_PRICE_EVENT, onPricePick);
  }

  const offStock = ticketStock(root, () => (opts.own ? curSymbol : ""));
  const offBroker = onActiveBroker((b) => {
    if (!ownKey && isTradeBroker(b)) switchBroker(b, false);
  });

  // Sync top-bar account selection into mounted ticket select if present.
  const onAcct = (e: Event) => {
    // An account picked at another broker says nothing of this ticket: it stays on PAPER or LIVE as it shows.
    if ((e as CustomEvent).detail?.broker !== broker) return;
    if (broker === "webull" || broker === "alpaca") {
      const savedMode = getSavedModeForBroker(broker);
      const curMode = broker === "webull" ? webullMode : alpacaMode;
      if (savedMode !== curMode && !busyNow()) flipPaperLive(savedMode);
    }
    const acctId = getSavedAccountForBroker(broker);
    const form = currentForm();
    if (!form || !acctId) return;
    const sel = form.elements.namedItem("account_id") as HTMLSelectElement | null;
    if (sel && [...sel.options].some((o) => o.value === acctId) && sel.value !== acctId) {
      sel.value = acctId;
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    }
  };
  const onQuasiUpdate = () => syncQuasiPill();
  const onQuasiStage = (ev: Event) => {
    const d = (ev as CustomEvent<QuasiStageDetail>).detail;
    if (!d || !d.symbol || !isTicketNow(root, null, d.symbol)) return;
    const form = currentForm();
    const asked: StageWant = { symbol: d.symbol, side: d.side, qty: d.qty, type: "limit", limitPrice: d.limitPrice, tif: "DAY" };
    const free = ownPosition(d.symbol)?.free;
    const { want, says } = form ? exitWant(form, broker, ruleWant(broker, liveNow(), asked), free == null || !(Number(free) >= 0) ? null : Number(free)) : { want: asked, says: "" };
    const said: StageAnswer = want ? stage(want) : { ok: false, words: `${says} ${NOTHING_STAGED}` };
    (d.results ??= []).push(said);
    showMsg(said.ok ? `${d.reason}: ${said.words} is in the ticket at ${ticketWords(broker, liveNow())}.${says ? ` ${says}` : ""} Preview, then Send.` : said.words, "warn");
  };
  const onQuickSell = (ev: Event) => {
    const d = (ev as CustomEvent<QuickSellDetail>).detail;
    if (!d || d.taken || (d.fraction !== 0.5 && d.fraction !== 1)) return;
    if (d.owner ? !(d.owner.contains(root) || root.contains(d.owner)) : !isTicketNow(root, d.from, d.symbol)) return;
    d.taken = quickSell(d.fraction, d.symbol, d.from);
  };
  const onEntryStage = (ev: Event) => {
    const d = (ev as CustomEvent<OrderEntryStageDetail>).detail;
    if (!d || !d.symbol || !isTicketNow(root, d.target, d.symbol)) return;
    const said = stage(
      { symbol: d.symbol, side: d.side, qty: d.qty, type: d.orderType, limitPrice: d.limitPrice, tif: d.tif, session: d.session },
      { target: d.target, dry: d.dry, preview: d.runPreview },
    );
    (d.results ??= []).push(said);
    if (!d.dry && !said.elsewhere) showMsg(said.ok ? `${said.words} is in the ticket.` : said.words, said.ok ? "info" : "warn");
  };
  for (const touch of ["click", "focusin"]) root.addEventListener(touch, () => {
    if (syncingField) return;
    useTicket(root);
    aimPad(root);
  });
  if (typeof window !== "undefined") {
    window.addEventListener(ACTIVE_ACCT_EVENT, onAcct);
    window.addEventListener(QUASI_EVENT, onQuasiUpdate);
    window.addEventListener(QUASI_STAGE_EVENT, onQuasiStage);
    window.addEventListener(QUICK_SELL_EVENT, onQuickSell);
    window.addEventListener(ORDER_ENTRY_STAGE_EVENT, onEntryStage);
  }

  return {
    showFresh,
    currentSymbol: () => curSymbol,
    show,
    setSide,
    quickSell,
    stop() {
      stopped = true;
      setTicketNow(root, null);
      price.dispose();
      halt.dispose();
      haltLines.dispose();
      mountGen++;
      leaveForm?.();
      leaveForm = null;
      offStock();
      offBroker();
      offAccts();
      offShown();
      away.stop();
      if (typeof window !== "undefined") {
        window.removeEventListener(TRADE_PRICE_EVENT, onPricePick);
        window.removeEventListener(ACTIVE_ACCT_EVENT, onAcct);
        window.removeEventListener(QUASI_EVENT, onQuasiUpdate);
        window.removeEventListener(QUASI_STAGE_EVENT, onQuasiStage);
        window.removeEventListener(QUICK_SELL_EVENT, onQuickSell);
        window.removeEventListener(ORDER_ENTRY_STAGE_EVENT, onEntryStage);
      }
    },
  };
}
