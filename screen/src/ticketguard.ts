import { viewHidden } from "./acctshown";
import { errorOf, get, post } from "./api";
import { toggle } from "./toggle";
import { clear, h, note, num, panelHint } from "./ui";
import { webullName } from "./webullname";

export type GuardBroker = "alpaca" | "webull" | "schwab";

export interface GuardConfig {
  stop_required: boolean;
  no_avg_down: boolean;
  default_risk_dollars: string | null;
  default_stop_offset: string | null;
  daily_loss_on?: boolean;
  daily_loss_dollars?: string | null;
  max_trades_on?: boolean;
  max_trades_per_day?: number | null;
  cooldown_on?: boolean;
  cooldown_minutes?: number | null;
  fat_finger_on?: boolean;
  fat_finger_pct?: string | null;
  fat_finger_dollars?: string | null;
  stale_quote_on?: boolean;
  stale_quote_seconds?: number | null;
  giveback_on?: boolean;
  giveback_pct?: string | null;
  giveback_min_peak?: string | null;
  strikes_on?: boolean;
  strikes?: number | null;
  morning_check_on?: boolean;
  morning_check_day?: string | null;
  trading_hours_on?: boolean;
  no_buys_before?: string | null;
  no_buys_after?: string | null;
  src?: string;
}

const riskKey = (b: GuardBroker) => `tg.risk.${b}`;
const offsetKey = (b: GuardBroker) => `tg.offset.${b}`;

function readStore(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStore(key: string, v: string) {
  try {
    localStorage.setItem(key, v);
  } catch {
    // ignore storage errors
  }
}

export function sizeShares(
  side: "BUY" | "SELL",
  risk: number,
  entry: number,
  stop: number,
): number | null {
  if (!Number.isFinite(risk) || risk <= 0) return null;
  if (!Number.isFinite(entry) || entry <= 0) return null;
  if (!Number.isFinite(stop) || stop <= 0) return null;
  const diff = side === "BUY" ? entry - stop : side === "SELL" ? stop - entry : NaN;
  if (!(diff > 0)) return null;
  return Math.floor(risk / diff + 1e-9);
}

export function resolveStop(p: {
  side: "BUY" | "SELL";
  limitPrice: number;
  typedStop: string;
  offset: number;
}): { stop: string; derived: boolean } | null {
  const typed = p.typedStop.trim();
  if (typed) return { stop: typed, derived: false };
  if (Number.isFinite(p.limitPrice) && p.limitPrice > 0 && Number.isFinite(p.offset) && p.offset > 0) {
    const px = p.side === "SELL" ? p.limitPrice + p.offset : p.limitPrice - p.offset;
    if (px > 0) return { stop: px.toFixed(2), derived: true };
  }
  return null;
}

export function avgDownCheck(p: {
  side: "BUY" | "SELL";
  symbol: string;
  positions?: any[];
  fresh?: boolean;
  /** The ticket view's own quote, where it has one. */
  quote?: any;
  /** The Preview goes by the position's own value before any quote, as Schwab's does. */
  byValue?: boolean;
  /** The form's own price of this moment, null while it has none: `quote` can be a minute old, and says no refusal then. */
  live?: number | null;
}): { status: "ok" | "blocked" | "unchecked"; text: string } {
  if (p.side !== "BUY") return { status: "ok", text: "" };
  if (p.fresh !== true) return { status: "unchecked", text: "No avg down: unchecked (no fresh position read)" };
  const sym = p.symbol.trim().toUpperCase();
  if (!sym) return { status: "ok", text: "" };
  const isSym = (x: any) => String(x?.symbol ?? "").replace(/\s+/g, "").toUpperCase() === sym;
  const pos = (p.positions ?? []).find(isSym);
  if (!pos) return { status: "ok", text: "" };
  const held = Number(pos.long ?? pos.qty ?? 0);
  if (!(held > 0)) return { status: "ok", text: "" };
  const avg = Number(pos.avg_cost ?? pos.average ?? NaN);
  const derivedCur =
    Number(pos.market_value ?? 0) > 0 ? Number(pos.market_value) / held : NaN;
  // The last trade, as the Preview goes by, else the ask; never the quote's price, which can be the regular close.
  const quoted = !p.byValue && isSym(p.quote) ? [p.quote.last, p.quote.ask].map(Number).find((x) => x > 0) : undefined;
  const now = !p.byValue && typeof p.live === "number" && p.live > 0 ? p.live : undefined;
  const cur = now ?? quoted ?? Number(pos.current_price ?? pos.last ?? derivedCur);
  if (!(avg > 0) || !(cur > 0)) {
    return { status: "unchecked", text: "No avg down: unchecked (price/cost unavailable)" };
  }
  if (cur < avg) {
    // The position's price can be an old one, like the regular close after hours: the Preview may let the buy go.
    if (now === undefined && (quoted === undefined || p.live === null) && !p.byValue) {
      return {
        status: "unchecked",
        text: `May be refused: averaging down (${cur.toFixed(2)} < avg ${avg.toFixed(2)}). Preview checks live price`,
      };
    }
    return {
      status: "blocked",
      text: `Blocked: averaging down (price ${cur.toFixed(2)} < avg ${avg.toFixed(2)})`,
    };
  }
  return { status: "ok", text: "" };
}

export function bannerText(broker: string, live: boolean, masked?: string | null): string {
  const head = `${broker.toUpperCase()} · ${live ? "LIVE · REAL MONEY" : "PAPER"}`;
  const m = String(masked ?? "").trim();
  return m ? `${head} · ${m}` : head;
}

/** The view's account in few words, as the banner says it. */
export function accountWords(broker: string, view: any): string | null {
  const a = view?.account;
  if (broker === "webull" && a?.account_id) return webullName(view, a.account_id);
  return a?.masked ?? a?.label ?? (a?.number ? `…${String(a.number).slice(-4)}` : null);
}

export function accountBanner(p: { broker: string; live: boolean; masked?: string | null }): HTMLElement {
  return h(
    "div",
    { class: p.live ? "tg-banner tg-live" : "tg-banner", role: "status" },
    bannerText(p.broker, p.live, p.masked),
  );
}

export interface TicketGuardOpts {
  broker: GuardBroker;
  live: boolean;
  form: HTMLFormElement;
  sym: HTMLInputElement;
  qty: HTMLInputElement;
  limit: HTMLInputElement;
  getSide: () => "BUY" | "SELL";
  getType: () => "MARKET" | "LIMIT";
  getOption?: () => boolean;
  isDollars?: () => boolean;
  getEntryFallback?: () => number | null;
  onAutoQty?: () => void;
  onStopChange?: () => void;
  /** Every repaint writes the sized shares, unless typed: the size shown is the size sent. */
  follow?: boolean;
  /** While this says true (a Preview is held), the shares stay as previewed and the line says so. */
  frozen?: () => boolean;
  /** While this says false (the account is not read yet), the sizer writes no shares. */
  ready?: () => boolean;
  /** Risk $ and offset are kept per this key (broker, mode and account); null: not known, nothing kept. Without it, one per broker. */
  scope?: () => string | null;
  /** The stop the ticket's own row asks for: its price, null while it has none to count from, undefined with no stop there. It takes the planned stop's place. */
  rowStop?: () => string | null | undefined;
  /** The same key without the window: the last value set in any window, which a window with none of its own starts from. */
  lastScope?: () => string | null;
  /** The boxes are behind a "⋯": the planned stop, typed or worked out, is said in the line that stays in view. */
  folded?: boolean;
}

export interface TicketGuardCtl {
  banner: HTMLElement;
  /** Its boxes, and `says` under them until a ticket puts it elsewhere in its form. */
  box: HTMLElement;
  /** What it says: the size worked out and every warning. Never folded away. */
  says: HTMLElement;
  stopValue: () => string | null;
  setView: (v: any) => void;
  refresh: () => void;
  /** A price written by the program: the sizer's share count follows it unless the shares were typed. */
  reprice: () => void;
  /** Its form is gone: it paints, keeps and sizes nothing more. */
  retire: () => void;
  /** Another account: its own Risk $ and offset, no stop, and no sized count carried over. True when it sized a new count there. */
  rescope: () => boolean;
  /** The shares shown were written by the sizer, not typed. */
  qtyAuto: () => boolean;
  /** The shares shown were put in by the program for the person: they stay, as typed ones do. */
  asTyped: () => void;
}

export function attachTicketGuards(opts: TicketGuardOpts): TicketGuardCtl {
  const banner = accountBanner({ broker: opts.broker, live: opts.live });
  const riskInput = h("input", {
    name: "risk_dollars",
    inputmode: "decimal",
    autocomplete: "off",
    placeholder: "Off",
    "aria-label": "Risk dollars",
  }) as HTMLInputElement;
  const stopInput = h("input", {
    name: "stop_price",
    inputmode: "decimal",
    autocomplete: "off",
    placeholder: "Limit − offset",
    "aria-label": "Stop price",
  }) as HTMLInputElement;
  const offsetInput = h("input", {
    name: "stop_offset",
    inputmode: "decimal",
    autocomplete: "off",
    placeholder: "0.20",
    "aria-label": "Stop offset",
  }) as HTMLInputElement;
  const plannedEl = h("label", { title: "Used for sizing and checks only. No stop order is sent to the broker." }, "Planned stop (not sent) ", stopInput);
  const offsetEl = h("label", {}, "Offset $ ", offsetInput);
  const statusEl = h("div", { class: "tg-status", "aria-live": "polite" });
  const riskStatusEl = h("div", { class: "tg-risk-status", "aria-live": "polite" });
  const says = h("div", { class: "tg-says" }, riskStatusEl, statusEl);
  const box = h("div", { class: "tg-box" }, h("div", { class: "tg-fields" }, h("label", {}, "Risk $ ", riskInput), plannedEl, offsetEl), says);

  // With a scope, nothing is kept or read until the account is known.
  const keyOf = (base: (b: GuardBroker) => string): string | null => {
    if (!opts.scope) return base(opts.broker);
    const s = opts.scope();
    return s === null ? null : `${base(opts.broker)}.${s}`;
  };
  const lastOf = (base: (b: GuardBroker) => string): string | null => {
    const s = opts.lastScope?.() ?? null;
    return s === null ? null : `${base(opts.broker)}.last.${s}`;
  };
  const load = (k: string | null, base?: (b: GuardBroker) => string, fallback?: string | null) => {
    const own = k === null ? null : readStore(k);
    if (own !== null || k === null || !base) return own;
    const last = lastOf(base);
    const seed = (last === null ? null : readStore(last)) ?? fallback ?? null;
    // This window's start is its own once taken, the default included: a later set elsewhere does not reach it.
    if (seed !== null && !retired) writeStore(k, seed);
    return seed;
  };
  const keep = (k: string | null, v: string, base?: (b: GuardBroker) => string) => {
    if (k === null || retired) return;
    writeStore(k, v);
    const last = base ? lastOf(base) : null;
    if (last !== null) writeStore(last, v);
  };

  let view: any = null;
  let manualQty = false;
  // Following: shares already in the box were put there by hand (a kept size); while shown they are never replaced without an edit.
  let keptQty = !!opts.follow && !!opts.qty.value.trim();
  const typed = () => manualQty || (keptQty && !!opts.qty.value.trim());
  let progQty = false;
  // The shares shown were written by the sizer.
  let autoQty = false;
  let retired = false;
  let lastAutoStop: string | null = null;
  let cfg: GuardConfig | null = null;

  function loadKept() {
    const r = load(keyOf(riskKey), riskKey, cfg?.default_risk_dollars || null);
    const o = load(keyOf(offsetKey), offsetKey, cfg?.default_stop_offset || null);
    riskInput.value = r ?? cfg?.default_risk_dollars ?? "";
    offsetInput.value = o ?? cfg?.default_stop_offset ?? "";
  }
  if (opts.scope) loadKept();
  else {
    const savedRisk = readStore(riskKey(opts.broker));
    const savedOffset = readStore(offsetKey(opts.broker));
    if (savedRisk !== null) riskInput.value = savedRisk;
    if (savedOffset !== null) offsetInput.value = savedOffset;
  }

  const planned = () => {
    const lim = opts.getType() === "LIMIT" ? Number(opts.limit.value) : NaN;
    return resolveStop({
      side: opts.getSide(),
      limitPrice: lim,
      typedStop: stopInput.value,
      offset: Number(offsetInput.value),
    });
  };
  const currentResolved = () => {
    if (opts.getOption?.()) return null;
    const row = opts.rowStop?.();
    if (row !== undefined) return row === null ? null : { stop: row, derived: false };
    return planned();
  };

  function paint(allowQtyFill: boolean) {
    if (retired) return;
    const opt = !!opts.getOption?.();
    box.hidden = opt;
    banner.className = opts.live ? "tg-banner tg-live" : "tg-banner";
    banner.textContent = bannerText(opts.broker, opts.live, viewHidden(opts.broker, opts.live, view) ? null : accountWords(opts.broker, view));
    if (opt) {
      clear(statusEl);
      clear(riskStatusEl);
      lastAutoStop = null;
      return;
    }

    riskStatusEl.textContent =
      typeof view?.risk_status === "string" ? view.risk_status : "";

    // One stop on the ticket: with one in the row, the planned one goes and its room stays.
    const rowHas = opts.rowStop?.() !== undefined;
    for (const e of [plannedEl, offsetEl]) e.classList.toggle("tg-away", rowHas);
    const res = currentResolved();
    const stopStr = res?.stop ?? null;
    if (stopStr && !opt && !rowHas) opts.form.dataset.tgStop = stopStr;
    else delete opts.form.dataset.tgStop;
    if (stopStr !== lastAutoStop) {
      lastAutoStop = stopStr;
      if (res?.derived) opts.onStopChange?.();
    }

    const off = Number(offsetInput.value);
    const market = opts.getType() !== "LIMIT";
    stopInput.placeholder = res?.derived
      ? `auto ${res.stop}`
      : off > 0 && !market
        ? `auto (−${off.toFixed(2)})`
        : off > 0
          ? "Type a stop (auto needs a limit)"
          : "Required on BUY";

    const side = opts.getSide();
    const parts: (HTMLElement | string)[] = [];
    const risk = Number(riskInput.value);
    const lim = opts.getType() === "LIMIT" ? Number(opts.limit.value) : NaN;
    const fb = opts.getEntryFallback?.() ?? null;
    const entry = lim > 0 ? lim : fb && fb > 0 ? fb : NaN;
    const stopNum = stopStr ? Number(stopStr) : NaN;
    const shares = sizeShares(side, risk, entry, stopNum);
    const wrongSide =
      Number.isFinite(entry) &&
      entry > 0 &&
      Number.isFinite(stopNum) &&
      stopNum > 0 &&
      (side === "BUY" ? stopNum >= entry : stopNum <= entry);

    const frozen = !!opts.follow && !!opts.frozen?.();
    const waiting = opts.ready ? !opts.ready() : false;
    // The sizer sizes a BUY only: a SELL goes with the shares typed.
    const sells = side === "SELL";
    if ((allowQtyFill || opts.follow) && !frozen && !waiting && !sells && !typed() && shares !== null && !opts.isDollars?.()) {
      const nextVal = String(shares);
      // Following, a count the sizer arrives at is its own even where it equals the one typed before: it goes when it can no longer be worked out.
      if (opts.qty.value !== nextVal || (opts.follow && !autoQty)) {
        progQty = true;
        opts.qty.value = nextVal;
        progQty = false;
        autoQty = true;
        opts.onAutoQty?.();
      }
    } else if ((opts.follow || sells) && !frozen && !typed() && autoQty && opts.qty.value && (shares === null || waiting || sells) && !opts.isDollars?.()) {
      // A sized count that can no longer be worked out from what shows now is not left to be sent.
      progQty = true;
      opts.qty.value = "";
      progQty = false;
      autoQty = false;
      opts.onAutoQty?.();
    }

    // With the boxes in view, theirs says it.
    if (opts.folded && stopStr && !rowHas) parts.push(`Planned stop ${stopStr} (not sent)`);
    if (wrongSide) {
      parts.push(h("span", { class: "bad" }, "stop on wrong side"));
    } else if (shares !== null && !opts.isDollars?.()) {
      parts.push(typed() ? `Sizer: ${shares} sh (manual qty)` : frozen ? `Sized: ${opts.qty.value} sh (as previewed)` : `Sized: ${shares} sh`);
    } else if (risk > 0 && !(entry > 0) && stopNum > 0 && !opts.isDollars?.()) {
      parts.push("Sizer needs limit or quote price");
    }

    const fresh = view ? view.positions_fresh === true : false;
    const avg =
      cfg?.no_avg_down === false
        ? { status: "ok" as const, text: "" }
        : avgDownCheck({
            side: opts.getSide(),
            symbol: opts.sym.value,
            positions: view?.positions,
            fresh,
            quote: view?.quote,
            byValue: opts.broker === "schwab",
            live: opts.getEntryFallback?.(),
          });
    if (avg.status === "blocked") parts.push(h("span", { class: "bad" }, avg.text));
    else if (avg.status === "unchecked") parts.push(h("span", { class: "warn" }, avg.text));

    clear(statusEl, ...parts.flatMap((p, i) => (i === 0 ? [p] : [" · ", p])));
  }

  opts.qty.addEventListener("input", () => {
    if (!progQty) {
      manualQty = true;
      autoQty = false;
    }
    paint(false);
  });
  riskInput.addEventListener("input", () => {
    keep(keyOf(riskKey), riskInput.value.trim(), riskKey);
    manualQty = keptQty = false;
    paint(true);
  });
  offsetInput.addEventListener("input", () => {
    keep(keyOf(offsetKey), offsetInput.value.trim(), offsetKey);
    manualQty = keptQty = false;
    paint(true);
  });
  stopInput.addEventListener("input", () => {
    manualQty = keptQty = false;
    paint(true);
  });
  // Shares typed stay whatever else changes; an emptied box is sized again.
  const elsewhere = () => {
    if (!opts.qty.value.trim()) manualQty = keptQty = false;
    paint(true);
  };
  for (const el of [opts.limit, opts.sym]) el.addEventListener("input", elsewhere);
  opts.form.addEventListener("change", (e) => {
    if (e.target !== opts.qty) elsewhere();
  });

  void get("/api/setup/ticket-guards").then((r) => {
    if (retired || r.status !== 200 || errorOf(r) || !r.data) return;
    cfg = r.data as GuardConfig;
    if (opts.scope) {
      if (opts.scope() !== null) {
        riskInput.value = load(keyOf(riskKey), riskKey, cfg.default_risk_dollars || null) ?? riskInput.value;
        offsetInput.value = load(keyOf(offsetKey), offsetKey, cfg.default_stop_offset || null) ?? offsetInput.value;
      }
    } else {
      if (readStore(riskKey(opts.broker)) === null && cfg.default_risk_dollars) {
        riskInput.value = cfg.default_risk_dollars;
      }
      if (readStore(offsetKey(opts.broker)) === null && cfg.default_stop_offset) {
        offsetInput.value = cfg.default_stop_offset;
      }
    }
    paint(true);
  });

  paint(false);
  return {
    banner,
    box,
    says,
    stopValue: () => currentResolved()?.stop ?? null,
    setView: (v: any) => {
      view = v;
      paint(false);
    },
    refresh: () => paint(false),
    reprice: () => paint(true),
    retire: () => {
      retired = true;
    },
    rescope: () => {
      if (retired) return false;
      const before = opts.qty.value;
      loadKept();
      stopInput.value = "";
      if (autoQty) {
        progQty = true;
        opts.qty.value = "";
        progQty = false;
        autoQty = false;
      }
      manualQty = false;
      // Typed shares kept for this account stay typed.
      keptQty = !!opts.follow && !!opts.qty.value.trim();
      paint(false);
      // True only when the sizer worked out a new count here.
      return autoQty && !!opts.qty.value && opts.qty.value !== before;
    },
    qtyAuto: () => autoQty && !!opts.qty.value,
    asTyped: () => {
      manualQty = true;
      autoQty = false;
    },
  };
}

export function ticketGuardsCard(): HTMLElement {
  const host = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const sec = panelHint(
    "Ticket guards",
    "Stock ticket safety rules for Alpaca, Webull, and Schwab (both PAPER and LIVE). IBKR and options are unaffected.",
    host,
    msg,
  );
  (async () => {
    const r = await get("/api/setup/ticket-guards");
    const err = errorOf(r);
    if (err) return clear(host, note(err, "bad"));
    const d = r.data as GuardConfig;
    let stopReq = d.stop_required !== false;
    let noAvg = d.no_avg_down !== false;

    const flipSwitch = (wrap: HTMLElement, on: boolean) => {
      const b = wrap.querySelector("button")!;
      b.className = `onoff ${on ? "on" : "off"}`;
      b.setAttribute("aria-checked", on ? "true" : "false");
      b.querySelector(".word")!.textContent = on ? "ON" : "OFF";
    };
    const stopSw = toggle({
      name: "Stop required on BUY",
      label: "Stop required on BUY",
      on: stopReq,
      onToggle: () => {
        stopReq = !stopReq;
        flipSwitch(stopSw, stopReq);
      },
    });
    const avgSw = toggle({
      name: "No averaging down",
      label: "No averaging down",
      on: noAvg,
      onToggle: () => {
        noAvg = !noAvg;
        flipSwitch(avgSw, noAvg);
      },
    });
    const ruleSwitch = (name: string, initial?: boolean) => {
      let on = initial === true;
      const wrap = toggle({
        name,
        label: name,
        on,
        onToggle: () => {
          on = !on;
          flipSwitch(wrap, on);
        },
      });
      return { wrap, on: () => on };
    };
    const dailySw = ruleSwitch("Daily loss lockout", d.daily_loss_on);
    const tradesSw = ruleSwitch("Max trades a day", d.max_trades_on);
    const cooldownSw = ruleSwitch("Cooldown after a loss", d.cooldown_on);
    const fatSw = ruleSwitch("Fat-finger", d.fat_finger_on);
    const staleSw = ruleSwitch("Stale quote", d.stale_quote_on);
    const givebackSw = ruleSwitch("Giveback lockout", d.giveback_on);
    const strikesSw = ruleSwitch("Three strikes", d.strikes_on);
    const morningSw = ruleSwitch("Morning check", d.morning_check_on);
    const hoursSw = ruleSwitch("Trading hours", d.trading_hours_on);
    const input = (name: string, label: string, value: string | number | null | undefined) =>
      h("input", {
        name,
        inputmode: "decimal",
        autocomplete: "off",
        placeholder: "Set",
        value: value == null ? "" : String(value),
        "aria-label": label,
      }) as HTMLInputElement;
    const riskIn = h("input", {
      name: "default_risk_dollars",
      inputmode: "decimal",
      autocomplete: "off",
      placeholder: "Off until set",
      value: d.default_risk_dollars ?? "",
      "aria-label": "Default risk in dollars",
    }) as HTMLInputElement;
    const offsetIn = h("input", {
      name: "default_stop_offset",
      inputmode: "decimal",
      autocomplete: "off",
      placeholder: "0.20",
      value: d.default_stop_offset ?? "0.20",
      "aria-label": "Default stop offset in dollars",
    }) as HTMLInputElement;
    const dailyIn = input("daily_loss_dollars", "Daily loss, in dollars or percent", d.daily_loss_dollars?.replace(/^(?=.*\d$)/, "$"));
    dailyIn.inputMode = "text";
    dailyIn.placeholder = "$ or %";
    const tradesIn = input("max_trades_per_day", "Max trades per day", d.max_trades_per_day);
    const cooldownIn = input("cooldown_minutes", "Cooldown minutes", d.cooldown_minutes);
    const fatPctIn = input("fat_finger_pct", "Fat-finger percent", d.fat_finger_pct);
    const fatDollarsIn = input("fat_finger_dollars", "Fat-finger dollars", d.fat_finger_dollars);
    const staleIn = input("stale_quote_seconds", "Stale quote seconds", d.stale_quote_seconds);
    const givebackPctIn = input("giveback_pct", "Giveback percent", d.giveback_pct ?? "50");
    const givebackMinIn = input(
      "giveback_min_peak",
      "Giveback minimum peak dollars",
      d.giveback_min_peak ?? "100",
    );
    const strikesIn = input("strikes", "Consecutive losing trades", d.strikes ?? 3);
    const beforeIn = input(
      "no_buys_before",
      "No buys before New York time",
      d.no_buys_before ?? "09:45",
    );
    const afterIn = input(
      "no_buys_after",
      "No buys after New York time",
      d.no_buys_after ?? "15:30",
    );
    const morningBtn = h(
      "button",
      { type: "button" },
      "Morning check done",
    ) as HTMLButtonElement;
    const form = h(
      "form",
      { class: "ticket" },
      h("div", { class: "row" }, stopSw),
      h("div", { class: "row" }, avgSw),
      h("label", { class: "row" }, "Default risk $ ", riskIn),
      h("label", { class: "row" }, "Default stop offset $ ", offsetIn),
      h("div", { class: "row" }, dailySw.wrap, h("label", {}, dailyIn)),
      h("div", { class: "row" }, tradesSw.wrap, h("label", {}, "Trades ", tradesIn)),
      h("div", { class: "row" }, cooldownSw.wrap, h("label", {}, "Minutes ", cooldownIn)),
      h(
        "div",
        { class: "row" },
        fatSw.wrap,
        h("label", {}, "% BP ", fatPctIn),
        h("label", {}, "$ cap ", fatDollarsIn),
      ),
      h("div", { class: "row" }, staleSw.wrap, h("label", {}, "Seconds ", staleIn)),
      h(
        "div",
        { class: "row" },
        givebackSw.wrap,
        h("label", {}, "Giveback % ", givebackPctIn),
        h("label", {}, "Min peak $ ", givebackMinIn),
      ),
      h("div", { class: "row" }, strikesSw.wrap, h("label", {}, "Strikes ", strikesIn)),
      h("div", { class: "row" }, morningSw.wrap, morningBtn),
      h(
        "div",
        { class: "row" },
        hoursSw.wrap,
        h("label", {}, "Before ", beforeIn),
        h("label", {}, "After ", afterIn),
        h("span", { class: "dim" }, "New York"),
      ),
      d.src ? h("p", { class: "dim small" }, num("Server defaults", d.src)) : null,
      h("button", { type: "submit", class: "primary" }, "Save"),
    ) as HTMLFormElement;
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      const intOrNull = (el: HTMLInputElement) => (el.value.trim() ? Number(el.value) : null);
      const body = {
        stop_required: stopReq,
        no_avg_down: noAvg,
        default_risk_dollars: riskIn.value.trim() || null,
        default_stop_offset: offsetIn.value.trim() || null,
        daily_loss_on: dailySw.on(),
        daily_loss_dollars: dailyIn.value.trim() || null,
        max_trades_on: tradesSw.on(),
        max_trades_per_day: intOrNull(tradesIn),
        cooldown_on: cooldownSw.on(),
        cooldown_minutes: intOrNull(cooldownIn),
        fat_finger_on: fatSw.on(),
        fat_finger_pct: fatPctIn.value.trim() || null,
        fat_finger_dollars: fatDollarsIn.value.trim() || null,
        stale_quote_on: staleSw.on(),
        stale_quote_seconds: intOrNull(staleIn),
        giveback_on: givebackSw.on(),
        giveback_pct: givebackPctIn.value.trim() || null,
        giveback_min_peak: givebackMinIn.value.trim() || null,
        strikes_on: strikesSw.on(),
        strikes: intOrNull(strikesIn),
        morning_check_on: morningSw.on(),
        trading_hours_on: hoursSw.on(),
        no_buys_before: beforeIn.value.trim() || null,
        no_buys_after: afterIn.value.trim() || null,
      };
      const res = await post("/api/setup/ticket-guards", body);
      const e2 = errorOf(res);
      clear(msg, e2 ? note(e2, "bad") : note("Saved.", "good"));
    });
    morningBtn.addEventListener("click", async () => {
      const res = await post("/api/setup/ticket-guards/morning-check", {});
      const e2 = errorOf(res);
      const day = res.data?.morning_check_day;
      clear(
        msg,
        e2
          ? note(e2, "bad")
          : note(`Morning check done${typeof day === "string" ? ` for ${day}` : ""}.`, "good"),
      );
    });
    clear(host, form);
  })();
  return sec;
}
