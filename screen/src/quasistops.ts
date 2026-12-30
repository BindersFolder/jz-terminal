import { detectInstrumentKind, instrumentHoursStatus, type HoursState, type InstrumentKind } from "./tradinghours";
import { answerOf, exitWant, formTicket, isOrderForm, coinPrice, priceText, ruleWant, stageOrder, NOTHING_STAGED, type StageAnswer } from "./stageorder";
import { clear, h, note, pageBanners } from "./ui";
import type { ExitPlace, ExitPlan, ExitSaid } from "./exitapi";
import { protectPanel, rowWhere } from "./exitlist";
import { BROWSER_ONLY, decimal, sameStock } from "./exitrow";
import { onAccounts, type Acct } from "./money";
import { webullName } from "./webullname";

export type SessionKey = "regular" | "pre" | "post" | "overnight";
export type StopMode = "price" | "pct" | "trail_pct" | "trail_dollar";
export type TargetMode = "none" | "price" | "pct" | "r_multiple";
export type LimitOffsetType = "cents" | "pct";
export type TriggerSource = "last" | "bid_ask";

export interface QuasiRule {
  id: string;
  symbol: string;
  side: "LONG" | "SHORT";
  qty: number;
  entryPrice: number;
  stopMode: StopMode;
  stopValue: number;
  targetMode: TargetMode;
  targetValue: number;
  sessions: Record<SessionKey, boolean>;
  limitOffsetType: LimitOffsetType;
  limitOffsetValue: number;
  triggerSource: TriggerSource;
  state: "armed" | "paused" | "triggered";
  trailHigh?: number;
  trailLow?: number;
  createdAt: number;
  updatedAt: number;
  triggeredAt?: number;
  triggerReason?: string;
  triggerPrice?: number;
  triggerSession?: string;
  exitLimitPrice?: number;
}

export interface QuasiStageDetail {
  symbol: string;
  side: "BUY" | "SELL";
  qty: number;
  limitPrice: number;
  reason: string;
  ruleId: string;
  /** Quick Trade puts its answer here before the dispatch returns. */
  results?: StageAnswer[];
}

export const QUASI_STORAGE_KEY = "jz.quasistops.v1";
export const QUASI_EVENT = "jz:quasistops";
export const QUASI_STAGE_EVENT = "jz:quasistops:stage";

function roundPx(p: number): number {
  const clean = Math.max(1e-9, p);
  return Number(clean.toFixed(clean >= 1 ? 4 : 9));
}

export function formatRulePx(p: number | null): string {
  if (p === null || !Number.isFinite(p)) return "—";
  return p >= 1 ? p.toFixed(2) : p >= 0.01 ? p.toFixed(4) : p.toFixed(9).replace(/\.?0+$/, "");
}

export function loadQuasiRules(): QuasiRule[] {
  try {
    const raw = localStorage.getItem(QUASI_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as QuasiRule[]) : [];
  } catch {
    return [];
  }
}

export function saveQuasiRules(rules: QuasiRule[]) {
  try {
    localStorage.setItem(QUASI_STORAGE_KEY, JSON.stringify(rules));
  } catch {
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(QUASI_EVENT));
  }
}

export function upsertQuasiRule(rule: QuasiRule): QuasiRule[] {
  const all = loadQuasiRules();
  const norm = { ...rule, symbol: rule.symbol.trim().toUpperCase(), updatedAt: Date.now() };
  const idx = all.findIndex((r) => r.id === norm.id);
  if (idx >= 0) all[idx] = norm;
  else all.unshift(norm);
  saveQuasiRules(all);
  return all;
}

export function removeQuasiRule(id: string): QuasiRule[] {
  const next = loadQuasiRules().filter((r) => r.id !== id);
  saveQuasiRules(next);
  return next;
}

export function rulesForSymbol(symbol: string): QuasiRule[] {
  const sym = symbol.trim().toUpperCase();
  if (!sym) return [];
  return loadQuasiRules().filter((r) => r.symbol.trim().toUpperCase() === sym);
}

export function effectiveStopPrice(rule: QuasiRule): number | null {
  const val = Number(rule.stopValue);
  const entry = Number(rule.entryPrice);
  if (!Number.isFinite(val) || val <= 0) return null;

  switch (rule.stopMode) {
    case "price":
      return roundPx(val);
    case "pct":
      if (!Number.isFinite(entry) || entry <= 0) return null;
      return roundPx(rule.side === "LONG" ? entry * (1 - val / 100) : entry * (1 + val / 100));
    case "trail_pct": {
      const base =
        rule.side === "LONG"
          ? Math.max(Number(rule.trailHigh ?? 0) || 0, entry || 0)
          : Math.min(Number(rule.trailLow ?? Infinity) || Infinity, entry > 0 ? entry : Infinity);
      if (!Number.isFinite(base) || base <= 0) return null;
      return roundPx(rule.side === "LONG" ? base * (1 - val / 100) : base * (1 + val / 100));
    }
    case "trail_dollar": {
      const base =
        rule.side === "LONG"
          ? Math.max(Number(rule.trailHigh ?? 0) || 0, entry || 0)
          : Math.min(Number(rule.trailLow ?? Infinity) || Infinity, entry > 0 ? entry : Infinity);
      if (!Number.isFinite(base) || base <= 0) return null;
      return roundPx(rule.side === "LONG" ? base - val : base + val);
    }
  }
}

export function effectiveTargetPrice(rule: QuasiRule): number | null {
  const val = Number(rule.targetValue);
  const entry = Number(rule.entryPrice);
  if (rule.targetMode === "none" || !Number.isFinite(val) || val <= 0) return null;

  switch (rule.targetMode) {
    case "price":
      return roundPx(val);
    case "pct":
      if (!Number.isFinite(entry) || entry <= 0) return null;
      return roundPx(rule.side === "LONG" ? entry * (1 + val / 100) : entry * (1 - val / 100));
    case "r_multiple": {
      if (!Number.isFinite(entry) || entry <= 0) return null;
      const stopVal = Number(rule.stopValue);
      let initialStop: number | null = null;
      if (rule.stopMode === "trail_pct" && stopVal > 0) {
        initialStop = rule.side === "LONG" ? entry * (1 - stopVal / 100) : entry * (1 + stopVal / 100);
      } else if (rule.stopMode === "trail_dollar" && stopVal > 0) {
        initialStop = rule.side === "LONG" ? entry - stopVal : entry + stopVal;
      } else {
        initialStop = effectiveStopPrice(rule);
      }
      if (initialStop === null) return null;
      const risk = Math.abs(entry - initialStop);
      if (!(risk > 0)) return null;
      return roundPx(rule.side === "LONG" ? entry + val * risk : entry - val * risk);
    }
  }
}

/** What a browser rule asks for, as the server takes it; null: it cannot do this one. */
export function planOfRule(r: QuasiRule): ExitPlan | null {
  if (r.side !== "LONG" || r.state === "triggered" || detectInstrumentKind(r.symbol) === "crypto") return null;
  const text = (v: number | null) => (v === null || !Number.isFinite(v) ? null : decimal(String(Number(v.toFixed(v >= 1 ? 2 : 4)))));
  const stop = text(Number(r.stopValue));
  if (stop === null) return null;
  // A multiple of the risk is a price by now.
  const target = r.targetMode === "none" ? null : text(r.targetMode === "pct" ? Number(r.targetValue) : effectiveTargetPrice(r));
  return {
    stop: { kind: r.stopMode === "trail_dollar" ? "trail_dollars" : r.stopMode, value: stop },
    target: target === null ? null : { kind: r.targetMode === "pct" ? "pct" : "price", value: target },
    sale: "market",
    no_lower: null,
    floor_pct: 10,
  };
}

/** Where the server's stop is not the browser rule it takes over from. */
export function movedOtherwise(r: QuasiRule, d: { qty: string; exit: ExitSaid }): string[] {
  const said: string[] = [];
  const other = (what: string, about: string | null, was: number | null) => {
    const now = Number(about);
    if (now > 0 && was !== null && Math.abs(now - was) >= (was >= 1 ? 0.01 : 0.0001)) said.push(`${what} about ${about}. The browser rule's is at ${formatRulePx(was)}.`);
  };
  if (Number(d.qty) > 0 && Number(d.qty) !== Number(r.qty)) said.push(`This covers ${d.qty} shares. The browser rule is for ${r.qty}.`);
  other("Stop", d.exit.stop_about, effectiveStopPrice(r));
  other("Target", d.exit.target_about, effectiveTargetPrice(r));
  if (!Object.values(r.sessions ?? {}).every(Boolean)) said.push("This sells in any session. The browser rule has some turned off.");
  if (r.state === "paused") said.push("The browser rule is paused. This starts at once.");
  return said;
}

export function marketableLimitPrice(rule: QuasiRule, triggerPrice: number, _kind: "stop" | "target"): number {
  const px = Number.isFinite(triggerPrice) && triggerPrice > 0 ? triggerPrice : Math.max(0.01, rule.entryPrice || 1);
  const offVal = Math.max(0, Number(rule.limitOffsetValue) || 0);
  const coin = detectInstrumentKind(rule.symbol) === "crypto";
  // A few cents can be more than a cheap coin's whole price.
  const offset = rule.limitOffsetType === "pct" ? px * (offVal / 100) : coin ? Math.min(offVal / 100, px * 0.01) : offVal / 100;
  // Exit LONG by selling (limit at or below trigger); exit SHORT by buying (limit at or above trigger).
  const raw = Math.max(coin ? 1e-9 : 0.0001, rule.side === "LONG" ? px - offset : px + offset);
  if (coin) return coinPrice(raw);
  return raw >= 1 ? Number(raw.toFixed(2)) : Number(raw.toFixed(4));
}

export function isSessionEnabled(rule: QuasiRule, state: HoursState, kind: InstrumentKind): boolean {
  if (state === "closed" || state === "maint") return false;
  if (kind === "crypto") {
    return state === "open" && (rule.sessions.regular === true || rule.sessions.overnight === true);
  }
  switch (state) {
    case "open":
      return rule.sessions.regular === true;
    case "pre":
      return rule.sessions.pre === true;
    case "post":
      return rule.sessions.post === true;
    case "overnight":
      return rule.sessions.overnight === true;
  }
}

export function evaluateQuasiRules(
  symbol: string,
  tick: { last: number; bid?: number | null; ask?: number | null; now?: Date; serverPhase?: string | null },
): { triggered: QuasiRule[]; updated: boolean } {
  const sym = symbol.trim().toUpperCase();
  if (!sym || !Number.isFinite(tick.last) || tick.last <= 0) {
    return { triggered: [], updated: false };
  }

  const st = instrumentHoursStatus(sym, { now: tick.now, serverPhase: tick.serverPhase });
  const all = loadQuasiRules();
  const triggered: QuasiRule[] = [];
  let updated = false;

  for (const rule of all) {
    if (rule.state !== "armed" || rule.symbol.trim().toUpperCase() !== sym) continue;
    if (!isSessionEnabled(rule, st.state, st.kind)) continue;

    const useQuote = rule.triggerSource === "bid_ask";
    const quotePx =
      rule.side === "LONG"
        ? typeof tick.bid === "number" && Number.isFinite(tick.bid) && tick.bid > 0
          ? tick.bid
          : tick.last
        : typeof tick.ask === "number" && Number.isFinite(tick.ask) && tick.ask > 0
          ? tick.ask
          : tick.last;
    const evalPx = useQuote ? quotePx : tick.last;

    if (rule.side === "LONG") {
      const prevHigh = rule.trailHigh;
      const nextHigh = Math.max(prevHigh ?? (rule.entryPrice || evalPx), evalPx);
      if (prevHigh === undefined || nextHigh > prevHigh) {
        rule.trailHigh = nextHigh;
        rule.updatedAt = Date.now();
        updated = true;
      }
    } else {
      const prevLow = rule.trailLow;
      const nextLow = Math.min(prevLow ?? (rule.entryPrice > 0 ? rule.entryPrice : evalPx), evalPx);
      if (prevLow === undefined || nextLow < prevLow) {
        rule.trailLow = nextLow;
        rule.updatedAt = Date.now();
        updated = true;
      }
    }

    const stopPx = effectiveStopPrice(rule);
    const targetPx = effectiveTargetPrice(rule);
    const stopHit = stopPx !== null && (rule.side === "LONG" ? evalPx <= stopPx : evalPx >= stopPx);
    const targetHit = targetPx !== null && (rule.side === "LONG" ? evalPx >= targetPx : evalPx <= targetPx);

    if (stopHit || targetHit) {
      const kind: "stop" | "target" = stopHit ? "stop" : "target";
      const label = stopHit
        ? rule.stopMode.startsWith("trail")
          ? "Trailing Stop"
          : "Quasi Stop"
        : "Profit Target";
      rule.state = "triggered";
      rule.triggeredAt = Date.now();
      rule.updatedAt = rule.triggeredAt;
      rule.triggerPrice = evalPx;
      rule.triggerSession = st.badge;
      rule.triggerReason = `${label} (${st.badge})`;
      rule.exitLimitPrice = marketableLimitPrice(rule, evalPx, kind);
      triggered.push({ ...rule });
      updated = true;
    }
  }

  if (updated) saveQuasiRules(all);
  return { triggered, updated };
}

/** Puts the exit in the ticket on the page: Quick Trade's, else the page's own. Never previews, never sends. */
export function stageQuasiExit(rule: QuasiRule): StageAnswer {
  const side: "BUY" | "SELL" = rule.side === "LONG" ? "SELL" : "BUY";
  // What an armed or paused rule kept from a trigger before is not its price now.
  const last = rule.state === "armed" || rule.state === "paused" ? null : rule;
  const limitPrice = last?.exitLimitPrice ?? marketableLimitPrice(rule, last?.triggerPrice ?? effectiveStopPrice(rule) ?? rule.entryPrice, "stop");
  const detail: QuasiStageDetail = {
    symbol: rule.symbol.trim().toUpperCase(),
    side,
    qty: rule.qty,
    limitPrice,
    reason: rule.triggerReason ?? "Quasi Exit",
    ruleId: rule.id,
  };
  window.dispatchEvent(new CustomEvent<QuasiStageDetail>(QUASI_STAGE_EVENT, { detail }));
  const heard = answerOf(detail.results);
  if (heard) return heard;
  // A chart's own order box trades that chart's symbol only, and is there even while closed.
  const form = [...document.querySelectorAll<HTMLFormElement>("form.ticket:not(.ob-form)")].find((f) => isOrderForm(f) && !f.closest("[hidden]"));
  if (!form) return { ok: false, words: "No order ticket is open here: open TRADE, then stage the exit." };
  const { broker, live } = formTicket(form);
  const exit = exitWant(form, broker, ruleWant(broker, live, { symbol: detail.symbol, side, qty: detail.qty, type: "limit", limitPrice, tif: "DAY" }));
  if (!exit.want) return { ok: false, words: `${exit.says} ${NOTHING_STAGED}` };
  const said = stageOrder(form, broker, live, exit.want);
  return said.ok && exit.says ? { ...said, words: `${said.words}. ${exit.says}` } : said;
}

/** Armed again as new: nothing of its last trigger prices its next exit. */
function armAgain(rule: QuasiRule) {
  upsertQuasiRule({ ...rule, state: "armed", triggeredAt: undefined, triggerReason: undefined, triggerPrice: undefined, triggerSession: undefined, exitLimitPrice: undefined });
}

function playAlertChime() {
  try {
    const AC = (window as any).AudioContext ?? (window as any).webkitAudioContext;
    if (!AC) return;
    const ctx = new AC();
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "triangle";
    osc.frequency.setValueAtTime(880, ctx.currentTime);
    osc.frequency.setValueAtTime(1175, ctx.currentTime + 0.08);
    gain.gain.setValueAtTime(0.06, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.25);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.26);
    setTimeout(() => void ctx.close?.().catch(() => {}), 350);
  } catch {
  }
}

export function showQuasiAlertBanner(rule: QuasiRule) {
  if (typeof document === "undefined") return;
  playAlertChime();

  const host = pageBanners();

  const bannerId = `qs-banner-${rule.id}`;
  document.getElementById(bannerId)?.remove();

  const exitSide = rule.side === "LONG" ? "SELL" : "BUY";
  const lim = rule.exitLimitPrice ?? rule.triggerPrice ?? rule.entryPrice;
  const told = h("span", { class: "small qs-banner-told" });
  const el = h(
    "div",
    { class: "qs-banner", id: bannerId, role: "alert" },
    h(
      "div",
      { class: "qs-banner-main" },
      h("strong", {}, `${rule.symbol} ${rule.triggerReason ?? "TRIGGERED"}`),
      h(
        "span",
        { class: "small" },
        ` @ ${formatRulePx(rule.triggerPrice ?? null)} · Exit ${exitSide} ${rule.qty} LMT ${priceText(rule.symbol, lim)}`,
      ),
      told,
    ),
    h(
      "div",
      { class: "qs-banner-acts" },
      h(
        "button",
        {
          type: "button",
          class: "mini primary",
          onclick: () => {
            const said = stageQuasiExit(rule);
            if (said.ok) return el.remove();
            told.textContent = said.words;
          },
        },
        "Stage Exit",
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            armAgain(rule);
            el.remove();
          },
        },
        "Re-Arm",
      ),
      h("button", { type: "button", class: "mini", onclick: () => el.remove() }, "Dismiss"),
    ),
  );
  host.prepend(el);
}

export function syncQuasiPriceLines(main: any, symbol: string): () => void {
  if (!main || typeof main.createPriceLine !== "function") return () => {};
  const rules = rulesForSymbol(symbol).filter((r) => r.state === "armed");
  const lines: any[] = [];

  for (const r of rules) {
    const sl = effectiveStopPrice(r);
    if (sl !== null) {
      lines.push(
        main.createPriceLine({
          price: sl,
          color: "#f23645",
          lineWidth: 1,
          lineStyle: 2,
          axisLabelVisible: true,
          title: `${r.stopMode.startsWith("trail") ? "TRAIL SL" : "QUASI SL"} ${r.qty}`,
        }),
      );
    }
    const tp = effectiveTargetPrice(r);
    if (tp !== null) {
      lines.push(
        main.createPriceLine({
          price: tp,
          color: "#089981",
          lineWidth: 1,
          lineStyle: 2,
          axisLabelVisible: true,
          title: `QUASI TP ${r.qty}`,
        }),
      );
    }
  }

  return () => {
    for (const l of lines) {
      try {
        main.removePriceLine?.(l);
      } catch {
      }
    }
  };
}

/** Where a stock's rule can go on the server: Alpaca's two, and each Webull account that was last read holding the stock. */
function serverPlaces(symbol: string): ExitPlace[] {
  let accts: Acct[] = [];
  onAccounts((a) => (accts = a))();
  const holds = (a: Acct) => (a.positions ?? []).some((p) => sameStock(String(p?.symbol ?? ""), symbol) && Number(p.qty) > 0 && (p.asset === undefined || p.asset === "stock"));
  const webull = accts.flatMap((a): ExitPlace[] => {
    const id = /^webull:(?:live|paper):(.+)$/.exec(a.key)?.[1];
    if (!id || !holds(a)) return [];
    const label = a.label.replace(/^Webull\s*/, "");
    return [{ broker: "webull", mode: a.live ? "live" : "paper", account: id, name: webullName({ accounts: [{ account_id: id, label }] }, id) }];
  });
  return [{ broker: "alpaca", mode: "paper" }, { broker: "alpaca", mode: "live" }, ...webull];
}

export function renderQuasiStopsTab(
  host: HTMLElement,
  ctx: { getSymbol: () => string; getLastPrice: () => number | null },
): () => void {
  const symNow = () => ctx.getSymbol().trim().toUpperCase() || "SPY";
  const lastNow = () => ctx.getLastPrice() ?? 100;

  let side: "LONG" | "SHORT" = "LONG";
  const qtyIn = h("input", { type: "number", step: "1", value: "100", "aria-label": "Quantity" }) as HTMLInputElement;
  const entryIn = h("input", { type: "number", step: "0.01", value: formatRulePx(lastNow()), "aria-label": "Entry price" }) as HTMLInputElement;
  const stopModeSel = h(
    "select",
    { "aria-label": "Stop mode" },
    h("option", { value: "trail_pct", selected: true }, "Trailing %"),
    h("option", { value: "trail_dollar" }, "Trailing $"),
    h("option", { value: "pct" }, "Fixed Stop %"),
    h("option", { value: "price" }, "Fixed Price $"),
  ) as HTMLSelectElement;
  const stopValIn = h("input", { type: "number", step: "0.01", value: "2", "aria-label": "Stop value" }) as HTMLInputElement;
  const targetModeSel = h(
    "select",
    { "aria-label": "Target mode" },
    h("option", { value: "r_multiple", selected: true }, "R-Multiple"),
    h("option", { value: "pct" }, "Target %"),
    h("option", { value: "price" }, "Fixed Price $"),
    h("option", { value: "none" }, "None"),
  ) as HTMLSelectElement;
  const targetValIn = h("input", { type: "number", step: "0.1", value: "2", "aria-label": "Target value" }) as HTMLInputElement;
  const offTypeSel = h(
    "select",
    { "aria-label": "Offset type" },
    h("option", { value: "cents", selected: true }, "Cents ¢"),
    h("option", { value: "pct" }, "Percent %"),
  ) as HTMLSelectElement;
  const offValIn = h("input", { type: "number", step: "0.5", value: "5", "aria-label": "Limit offset" }) as HTMLInputElement;
  const trigSrcSel = h(
    "select",
    { "aria-label": "Trigger price source" },
    h("option", { value: "last", selected: true }, "Last Trade"),
    h("option", { value: "bid_ask" }, "Bid / Ask"),
  ) as HTMLSelectElement;

  const sessChecks: Record<SessionKey, HTMLInputElement> = {
    regular: h("input", { type: "checkbox", checked: true }) as HTMLInputElement,
    pre: h("input", { type: "checkbox", checked: true }) as HTMLInputElement,
    post: h("input", { type: "checkbox", checked: true }) as HTMLInputElement,
    overnight: h("input", { type: "checkbox", checked: true }) as HTMLInputElement,
  };

  const previewEl = h("div", { class: "small dim" });
  const listEl = h("div", { class: "qs-list" });
  // Apart from the list, which is drawn again on every change of a rule.
  const moveBox = h("div", { class: "qs-move", "aria-live": "polite" });
  let moving: { id: string; panel: ReturnType<typeof protectPanel> } | null = null;
  const endMove = () => {
    moving?.panel.stop();
    moving = null;
    clear(moveBox);
  };
  const move = (r: QuasiRule, plan: ExitPlan) => {
    endMove();
    const panel = protectPanel({
      symbol: r.symbol,
      places: serverPlaces(r.symbol),
      start: plan,
      price: () => (r.entryPrice > 0 ? r.entryPrice : null),
      beside: (d) => movedOtherwise(loadQuasiRules().find((x) => x.id === r.id) ?? r, d),
      // The browser's own goes only once the server says it has it.
      started: (row) => {
        // A late answer for one shut since leaves the one open now alone.
        const here = moving?.panel === panel;
        removeQuasiRule(r.id);
        if (!here) return;
        endMove();
        clear(moveBox, note(`On your server: ${rowWhere(row)}. The browser rule is gone.`, "good"));
      },
      shut: endMove,
    });
    moving = { id: r.id, panel };
    clear(moveBox, panel.el);
    panel.focus();
  };
  const longBtn = h("button", { type: "button", class: "mini", "aria-pressed": "true" }, "LONG") as HTMLButtonElement;
  const shortBtn = h("button", { type: "button", class: "mini", "aria-pressed": "false" }, "SHORT") as HTMLButtonElement;

  const draftRule = (): QuasiRule => {
    const entry = Number(entryIn.value) || lastNow();
    return {
      id: `qs-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      symbol: symNow(),
      side,
      qty: Number(qtyIn.value) < 0 ? 1 : Number(qtyIn.value) || 100,
      entryPrice: entry,
      stopMode: stopModeSel.value as StopMode,
      stopValue: Number(stopValIn.value) || 0,
      targetMode: targetModeSel.value as TargetMode,
      targetValue: Number(targetValIn.value) || 0,
      sessions: {
        regular: sessChecks.regular.checked,
        pre: sessChecks.pre.checked,
        post: sessChecks.post.checked,
        overnight: sessChecks.overnight.checked,
      },
      limitOffsetType: offTypeSel.value as LimitOffsetType,
      limitOffsetValue: Math.max(0, Number(offValIn.value) || 0),
      triggerSource: trigSrcSel.value as TriggerSource,
      state: "armed",
      trailHigh: side === "LONG" ? entry : undefined,
      trailLow: side === "SHORT" ? entry : undefined,
      createdAt: Date.now(),
      updatedAt: Date.now(),
    };
  };

  const paintPreview = () => {
    const r = draftRule();
    const sl = effectiveStopPrice(r);
    const tp = effectiveTargetPrice(r);
    const exitLim = sl !== null ? marketableLimitPrice(r, sl, "stop") : null;
    const enabledSess = (Object.entries(r.sessions) as [SessionKey, boolean][])
      .filter(([, on]) => on)
      .map(([k]) => k.toUpperCase())
      .join("/") || "NONE";
    previewEl.textContent = `${r.symbol} ${r.side}: SL ${formatRulePx(sl)} (Mkt Exit LMT ${formatRulePx(exitLim)}) · TP ${formatRulePx(tp)} · Sessions: ${enabledSess}`;
  };

  longBtn.addEventListener("click", () => {
    side = "LONG";
    longBtn.setAttribute("aria-pressed", "true");
    shortBtn.setAttribute("aria-pressed", "false");
    paintPreview();
  });
  shortBtn.addEventListener("click", () => {
    side = "SHORT";
    longBtn.setAttribute("aria-pressed", "false");
    shortBtn.setAttribute("aria-pressed", "true");
    paintPreview();
  });

  for (const el of [qtyIn, entryIn, stopModeSel, stopValIn, targetModeSel, targetValIn, offTypeSel, offValIn, trigSrcSel, ...Object.values(sessChecks)]) {
    el.addEventListener("input", paintPreview);
    el.addEventListener("change", paintPreview);
  }

  const paintList = () => {
    const all = loadQuasiRules();
    const curSym = symNow();
    if (moving && !all.some((r) => r.id === moving!.id)) endMove();
    const sorted = [...all].sort((a, b) => Number(b.symbol === curSym) - Number(a.symbol === curSym) || b.updatedAt - a.updatedAt);
    if (!sorted.length) {
      clear(listEl, h("p", { class: "dim small" }, "No Quasi Stops or Profit Targets armed yet. Alerts & marketable exit staging work across Pre, Regular, After-Hours, Overnight & 24/7 Crypto."));
      return;
    }
    clear(
      listEl,
      ...sorted.map((r) => {
        const sl = effectiveStopPrice(r);
        const tp = effectiveTargetPrice(r);
        const sessTag =
          r.sessions.regular && r.sessions.pre && r.sessions.post && r.sessions.overnight
            ? "ALL SESSIONS"
            : (Object.entries(r.sessions) as [SessionKey, boolean][])
                .filter(([, on]) => on)
                .map(([k]) => k.toUpperCase())
                .join("/");
        const told = h("span", { class: "small", "aria-live": "polite" });
        const plan = planOfRule(r);
        return h(
          "div",
          { class: `qs-row qs-state-${r.state}` },
          h(
            "div",
            {},
            h("strong", {}, `${r.symbol} ${r.side} ${r.qty}`),
            h("span", { class: "small" }, ` · SL ${formatRulePx(sl)} · TP ${formatRulePx(tp)} · ${sessTag} · `),
            h("span", { class: "small dim" }, r.state === "triggered" ? `TRIGGERED: ${r.triggerReason ?? ""}` : r.state.toUpperCase()),
            told,
          ),
          h(
            "div",
            { class: "hk-acts" },
            h("button", { type: "button", class: "mini", onclick: () => (told.textContent = ` · ${stageQuasiExit(r).words}`) }, "Stage Exit"),
            h(
              "button",
              {
                type: "button",
                class: "mini",
                onclick: () => {
                  if (r.state === "armed") upsertQuasiRule({ ...r, state: "paused" });
                  else armAgain(r);
                },
              },
              r.state === "armed" ? "Pause" : "Re-Arm",
            ),
            plan ? h("button", { type: "button", class: "mini", onclick: () => move(r, plan) }, "Move to server") : null,
            h("button", { type: "button", class: "mini", onclick: () => removeQuasiRule(r.id) }, "Delete"),
          ),
        );
      }),
    );
  };

  const armBtn = h(
    "button",
    {
      type: "button",
      class: "mini primary",
      onclick: () => {
        upsertQuasiRule(draftRule());
        paintList();
      },
    },
    "Arm All-Session Rule",
  );

  const form = h(
    "div",
    { class: "qs-form" },
    h(
      "div",
      { class: "qt-param-row" },
      h("div", { class: "seg" }, longBtn, shortBtn),
      h("label", { class: "qt-param" }, "Qty", qtyIn),
      h("label", { class: "qt-param" }, "Entry", entryIn),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            entryIn.value = formatRulePx(lastNow());
            paintPreview();
          },
        },
        "Use Last",
      ),
    ),
    h(
      "div",
      { class: "qt-param-row" },
      h("label", { class: "qt-param" }, "Stop", stopModeSel),
      stopValIn,
      h("label", { class: "qt-param" }, "Target", targetModeSel),
      targetValIn,
      h("label", { class: "qt-param" }, "Exit Offset", offTypeSel),
      offValIn,
      h("label", { class: "qt-param" }, "Trigger", trigSrcSel),
    ),
    h(
      "div",
      { class: "qt-param-row" },
      h("span", { class: "label" }, "ACTIVE IN"),
      h("label", { class: "qt-param" }, sessChecks.regular, "Regular"),
      h("label", { class: "qt-param" }, sessChecks.pre, "Pre-Market"),
      h("label", { class: "qt-param" }, sessChecks.post, "After-Hours"),
      h("label", { class: "qt-param" }, sessChecks.overnight, "Overnight 24H"),
      armBtn,
    ),
    previewEl,
    h("p", { class: "small dim" }, BROWSER_ONLY),
  );

  const onRules = () => paintList();
  if (typeof window !== "undefined") window.addEventListener(QUASI_EVENT, onRules);
  clear(host, form, moveBox, listEl);
  paintPreview();
  paintList();

  return () => {
    moving?.panel.stop();
    if (typeof window !== "undefined") window.removeEventListener(QUASI_EVENT, onRules);
  };
}
