import {
  TRADE_PRICE_EVENT,
  getActiveBroker,
  onActiveBroker,
  type ActiveBroker,
} from "../activeBroker";
import {
  ORDERS_CHANGED_EVENT,
  QUICK_SELL_EVENT,
  emitOrderDraft,
  emitOrdersChanged,
  fmtMarkPx,
  fmtMarkQty,
  sameOrderSym,
  type QuickSellDetail,
} from "../chartOrders";
import { onAccounts, type Acct, type Work } from "../money";
import { NOT_FROM_HERE, askCancel, ticketCancelAsk, workWords } from "../brokercancel";
import { BROWSER_ONLY } from "../exitrow";
import { NO_TICKET, TICKET_NOW_EVENT, askTicket, priceText, ticketNow, type Hours } from "../stageorder";
import {
  QUASI_EVENT,
  effectiveStopPrice,
  effectiveTargetPrice,
  formatRulePx,
  removeQuasiRule,
  rulesForSymbol,
  upsertQuasiRule,
  type StopMode,
  type TargetMode,
} from "../quasistops";
import { detectInstrumentKind } from "../tradinghours";
import { clear, h, note, wpanel } from "../ui";
import { renderQuotesCard } from "./quotes";

export { ORDER_ENTRY_STAGE_EVENT, type OrderEntryStageDetail } from "../stageorder";

export type OrderEntryStrategy = "single" | "first_trigger_stop" | "bracket" | "trailing_stop";
export type OrderEntryTab = "entry" | "quotes" | "positions";

const HOURS: [Hours, string][] = [
  ["regular", "Regular Hours"],
  ["extended", "Extended"],
  ["overnight", "Overnight 24H"],
];
const hoursOf = (broker: string): Hours[] =>
  broker === "schwab" ? ["regular"] : broker === "ibkr" ? ["regular", "extended"] : ["regular", "extended", "overnight"];

function defaultPhaseSession(): Hours {
  try {
    const ny = new Intl.DateTimeFormat("en-US", {
      timeZone: "America/New_York",
      hour12: false,
      hour: "2-digit",
      minute: "2-digit",
    }).format(new Date());
    const [hh, mm] = ny.split(":").map(Number);
    const mins = (hh || 0) * 60 + (mm || 0);
    if (mins >= 570 && mins < 960) return "regular";
    if (mins >= 240 && mins < 1200) return "extended";
    return "overnight";
  } catch {
    return "regular";
  }
}

export function orderEntryPanel(opts: { symbol: string; onSymbol?: (sym: string) => void }) {
  let curSym = (opts.symbol ?? "").trim().toUpperCase() || "SPY";
  let activeBroker: ActiveBroker = getActiveBroker();
  let activeTab: OrderEntryTab = "entry";
  let latestAccts: Acct[] = [];
  let stopped = false;
  let quoteHandle: ReturnType<typeof renderQuotesCard> | null = null;

  let strategy: OrderEntryStrategy = "single";
  let side: "BUY" | "SELL" = "BUY";
  let qtyVal = "100";
  let orderType: "limit" | "market" | "stop" | "trail" = "limit";
  let stopVal = "";
  let stopUnit: "$" | "%" = "$";
  let limitVal = "";
  let tif: "DAY" | "GTC" = "DAY";
  let hoursWanted: Hours = defaultPhaseSession();
  let hours: Hours = hoursWanted;

  let slEnabled = false;
  let slMode: StopMode = "pct";
  let slVal = "5";
  let tpEnabled = false;
  let tpMode: TargetMode = "pct";
  let tpVal = "10";

  /** The prices typed are the last symbol's. */
  const setSym = (sym: string) => {
    if (sym !== curSym) limitVal = stopVal = "";
    curSym = sym;
  };

  const body = h("div", { class: "oe-wrap" });
  const msgEl = h("div", { class: "oe-msg", "aria-live": "polite" });
  const asked = h("div", { class: "oe-msg", "aria-live": "polite" });
  const el = wpanel(10, "ORDER ENTRY", "orderentry", [], body);

  const brokerNow = (): string => ticketNow()?.broker ?? activeBroker;
  const matchedAccts = () => latestAccts.filter((a) => !a.hidden && a.broker.toLowerCase() === brokerNow());
  /** The accounts of the ticket an order here goes to: none with no ticket open. */
  const ticketAccts = () => {
    const t = ticketNow();
    return t ? matchedAccts().filter((a) => a.live === t.live) : [];
  };
  const currentAcct = (): Acct | null => {
    const m = ticketAccts();
    const key = ticketNow()?.account;
    return key ? (m.find((a) => a.key === key) ?? null) : (m[0] ?? null);
  };

  const posForSym = (sym: string): { qty: number; avg: number | null; last: number | null; acct: Acct } | null => {
    const own = currentAcct();
    for (const a of detectInstrumentKind(sym) === "crypto" || !own ? ticketAccts() : [own]) {
      for (const p of a.positions ?? []) {
        if (!sameOrderSym(String(p?.symbol ?? ""), sym)) continue;
        const q = Number(p?.qty ?? p?.shares ?? p?.quantity ?? 0);
        if (Number.isFinite(q) && q > 0) {
          return {
            qty: q,
            avg: typeof p?.avg === "number" ? p.avg : typeof p?.avg_price === "number" ? p.avg_price : null,
            last: typeof p?.price === "number" ? p.price : typeof p?.market_price === "number" ? p.market_price : null,
            acct: a,
          };
        }
      }
    }
    return null;
  };

  const pushDraft = () => {
    const lim = Number(limitVal);
    const qn = Number(qtyVal);
    const sln = Number(slVal);
    const tpn = Number(tpVal);
    emitOrderDraft({
      symbol: curSym,
      side,
      qty: Number.isFinite(qn) && qn > 0 ? qn : 0,
      orderType,
      limitPrice: orderType === "limit" && Number.isFinite(lim) && lim > 0 ? lim : null,
      stopPrice: Number(stopVal) > 0 ? Number(stopVal) : null,
      stopLoss: slEnabled && sln > 0 ? { mode: slMode, value: sln } : null,
      takeProfit: tpEnabled && tpMode !== "none" && tpn > 0 ? { mode: tpMode, value: tpn } : null,
      broker: brokerNow(),
    });
  };

  const armBracketRules = () => {
    const entry = Number(limitVal) > 0 ? Number(limitVal) : posForSym(curSym)?.last ?? posForSym(curSym)?.avg ?? 0;
    const asked = Number(qtyVal) || posForSym(curSym)?.qty || 1;
    const qty = detectInstrumentKind(curSym) === "crypto" ? Math.max(0.0001, asked) : asked > 0 ? asked : 1;
    if (!(entry > 0)) {
      return clear(msgEl, note("Enter a Limit Price (or hold a priced position) before arming SL/TP/Trail.", "warn"));
    }
    if (!slEnabled && !tpEnabled) {
      return clear(msgEl, note("Check Stop-Loss and/or Take-Profit first.", "warn"));
    }
    const ruleSide: "LONG" | "SHORT" = side === "SELL" && !posForSym(curSym) ? "SHORT" : "LONG";
    upsertQuasiRule({
      id: `oe-${curSym}-${Date.now()}`,
      symbol: curSym,
      side: ruleSide,
      qty,
      entryPrice: entry,
      stopMode: slEnabled ? slMode : "price",
      stopValue: slEnabled ? Math.max(0, Number(slVal) || 0) : 0,
      targetMode: tpEnabled ? tpMode : "none",
      targetValue: tpEnabled ? Math.max(0, Number(tpVal) || 0) : 0,
      sessions: { regular: true, pre: true, post: true, overnight: true },
      limitOffsetType: detectInstrumentKind(curSym) === "crypto" ? "pct" : "cents",
      limitOffsetValue: detectInstrumentKind(curSym) === "crypto" ? 1 : 5,
      triggerSource: "last",
      state: "armed",
      trailHigh: ruleSide === "LONG" ? entry : undefined,
      trailLow: ruleSide === "SHORT" ? entry : undefined,
      createdAt: Date.now(),
      updatedAt: Date.now(),
    });
    clear(msgEl, note(`Armed all-session SL/TP/Trail rule for ${curSym} — drag lines directly on the chart.`, "good"));
    emitOrdersChanged();
  };

  const stageToQuickTrade = (runPreview: boolean) => {
    const lim = Number(limitVal);
    const stp = Number(stopVal);
    const qty = Number(qtyVal);
    if (!(qty > 0)) {
      return clear(msgEl, note("Enter a positive quantity first.", "warn"));
    }
    const said = askTicket({
      symbol: curSym,
      side,
      qty,
      orderType,
      limitPrice: orderType === "limit" && Number.isFinite(lim) && lim > 0 ? lim : null,
      stopPrice: Number.isFinite(stp) && stp > 0 ? stp : null,
      tif,
      session: hours,
      runPreview,
      target: ticketNow() ?? undefined,
    });
    if (!said) return clear(msgEl, note(NO_TICKET, "warn"));
    const watched = said.ok && (slEnabled || tpEnabled) ? " The stop-loss and take-profit are not sent to the broker: Arm SL/TP/Trail watches them here while the app is open." : "";
    clear(msgEl, note(said.ok ? `${said.words} is in the ticket: ${said.previewed === false ? "tap" : "check its"} Preview, then Send.${watched}` : said.words, said.ok && !watched ? "info" : "warn"));
    if (said.ok) pushDraft();
  };

  const quickExit = (fraction: 0.5 | 1, symbol: string, a?: Acct) => {
    if (!ticketNow()) return clear(msgEl, note(NO_TICKET, "warn"));
    const from = a ? { broker: a.broker.toLowerCase(), live: a.live, account: a.key } : ticketNow()!;
    window.dispatchEvent(new CustomEvent<QuickSellDetail>(QUICK_SELL_EVENT, { detail: { fraction, symbol, from } }));
  };

  const paintEntryTab = (container: HTMLElement) => {
    const acct = currentAcct();
    const pos = posForSym(curSym);
    const estPx = Number(limitVal) > 0 ? Number(limitVal) : pos?.last ?? pos?.avg ?? 0;
    const qtyNum = Number(qtyVal) || 0;
    const estAmt = estPx > 0 && qtyNum > 0 ? estPx * qtyNum : 0;
    const bp = acct?.available ?? null;
    const maxBuy = bp !== null && estPx > 0 ? Math.floor(bp / estPx) : null;

    const stratSel = h(
      "select",
      { "aria-label": "Order Strategy" },
      h("option", { value: "single", selected: strategy === "single" }, "Single"),
      h("option", { value: "first_trigger_stop", selected: strategy === "first_trigger_stop" }, "1st Trigger Stop"),
      h("option", { value: "bracket", selected: strategy === "bracket" }, "Bracket (SL+TP)"),
      h("option", { value: "trailing_stop", selected: strategy === "trailing_stop" }, "Trailing Stop"),
    ) as HTMLSelectElement;
    stratSel.addEventListener("change", () => {
      strategy = stratSel.value as OrderEntryStrategy;
      if (strategy === "single") {
        slEnabled = false;
        tpEnabled = false;
      } else if (strategy === "first_trigger_stop") {
        slEnabled = true;
        tpEnabled = false;
        if (slMode.startsWith("trail")) slMode = "pct";
      } else if (strategy === "bracket") {
        slEnabled = true;
        tpEnabled = true;
      } else if (strategy === "trailing_stop") {
        slEnabled = true;
        tpEnabled = false;
        slMode = "trail_pct";
        if (!Number(slVal)) slVal = "3";
      }
      paint();
      pushDraft();
    });

    const symIn = h("input", {
      type: "text",
      class: "oe-sym",
      value: curSym,
      "aria-label": "Order Entry Symbol",
      maxlength: "12",
    }) as HTMLInputElement;
    symIn.addEventListener("change", () => {
      const next = symIn.value.trim().toUpperCase();
      if (!next) return;
      setSym(next);
      opts.onSymbol?.(curSym);
      pushDraft();
      paint();
    });

    const sideSel = h(
      "select",
      { "aria-label": "Side" },
      h("option", { value: "BUY", selected: side === "BUY" }, "Buy"),
      h("option", { value: "SELL", selected: side === "SELL" }, "Sell"),
    ) as HTMLSelectElement;
    sideSel.addEventListener("change", () => {
      side = sideSel.value === "SELL" ? "SELL" : "BUY";
      pushDraft();
      paint();
    });

    const qtyIn = h("input", {
      name: "qty",
      type: "number",
      step: "any",
      min: "0",
      value: qtyVal,
      "aria-label": "Quantity",
    }) as HTMLInputElement;
    qtyIn.addEventListener("input", () => {
      qtyVal = qtyIn.value;
      pushDraft();
      updateEst();
    });

    const typeSel = h(
      "select",
      { "aria-label": "Order Type" },
      h("option", { value: "limit", selected: orderType === "limit" }, "Limit"),
      h("option", { value: "market", selected: orderType === "market" }, "Market"),
      h("option", { value: "stop", disabled: true }, "Stop"),
      h("option", { value: "trail", disabled: true }, "Trail Stop"),
    ) as HTMLSelectElement;
    typeSel.addEventListener("change", () => {
      orderType = typeSel.value as typeof orderType;
      pushDraft();
      paint();
    });

    const stopIn = h("input", {
      type: "number",
      step: "0.01",
      value: stopVal,
      placeholder: orderType === "stop" || orderType === "trail" ? (stopUnit === "%" ? "3%" : "0.00") : "--",
      disabled: orderType !== "stop" && orderType !== "trail",
      "aria-label": "Stop Price",
    }) as HTMLInputElement;
    stopIn.addEventListener("input", () => {
      stopVal = stopIn.value;
      pushDraft();
    });

    const stopUnitBtn = h(
      "button",
      {
        type: "button",
        class: "mini",
        disabled: orderType !== "trail",
        onclick: () => {
          stopUnit = stopUnit === "$" ? "%" : "$";
          paint();
        },
      },
      stopUnit,
    );

    const limIn = h("input", {
      type: "number",
      step: "0.01",
      value: limitVal,
      placeholder: orderType === "limit" ? "0.00" : "--",
      disabled: orderType === "market",
      "aria-label": "Limit Price",
    }) as HTMLInputElement;
    limIn.addEventListener("input", () => {
      limitVal = limIn.value;
      pushDraft();
      updateEst();
    });

    const gtc = brokerNow() === "schwab";
    if (!gtc) tif = "DAY";
    const tifSel = h(
      "select",
      { "aria-label": "Time in Force" },
      h("option", { value: "DAY", selected: tif === "DAY" }, "DAY"),
      h("option", { value: "GTC", selected: tif === "GTC", disabled: !gtc }, "GTC"),
    ) as HTMLSelectElement;
    tifSel.addEventListener("change", () => {
      tif = tifSel.value === "GTC" ? "GTC" : "DAY";
    });

    const takes = hoursOf(brokerNow());
    hours = takes.includes(hoursWanted) ? hoursWanted : "regular";
    const hrsSel = h(
      "select",
      { "aria-label": "Trading Hours" },
      ...HOURS.map(([id, label]) => h("option", { value: id, selected: hours === id, disabled: !takes.includes(id) }, label)),
    ) as HTMLSelectElement;
    hrsSel.addEventListener("change", () => {
      hours = hoursWanted = hrsSel.value as Hours;
    });

    const slChk = h("input", { type: "checkbox", checked: slEnabled, "aria-label": "Enable Stop-Loss" }) as HTMLInputElement;
    slChk.addEventListener("change", () => {
      slEnabled = slChk.checked;
      pushDraft();
      paint();
    });
    const slModeSel = h(
      "select",
      { "aria-label": "Stop-Loss Mode", disabled: !slEnabled },
      h("option", { value: "pct", selected: slMode === "pct" }, "Fixed -%"),
      h("option", { value: "price", selected: slMode === "price" }, "Fixed $"),
      h("option", { value: "trail_pct", selected: slMode === "trail_pct" }, "Trail %"),
      h("option", { value: "trail_dollar", selected: slMode === "trail_dollar" }, "Trail $"),
    ) as HTMLSelectElement;
    slModeSel.addEventListener("change", () => {
      slMode = slModeSel.value as StopMode;
      pushDraft();
    });
    const slIn = h("input", { type: "number", step: "0.01", value: slVal, disabled: !slEnabled, "aria-label": "Stop-Loss Value" }) as HTMLInputElement;
    slIn.addEventListener("input", () => {
      slVal = slIn.value;
      pushDraft();
    });

    const tpChk = h("input", { type: "checkbox", checked: tpEnabled, "aria-label": "Enable Take-Profit" }) as HTMLInputElement;
    tpChk.addEventListener("change", () => {
      tpEnabled = tpChk.checked;
      pushDraft();
      paint();
    });
    const tpModeSel = h(
      "select",
      { "aria-label": "Take-Profit Mode", disabled: !tpEnabled },
      h("option", { value: "pct", selected: tpMode === "pct" }, "Target +%"),
      h("option", { value: "price", selected: tpMode === "price" }, "Target $"),
      h("option", { value: "r_multiple", selected: tpMode === "r_multiple" }, "R-Multiple"),
    ) as HTMLSelectElement;
    tpModeSel.addEventListener("change", () => {
      tpMode = tpModeSel.value as TargetMode;
      pushDraft();
    });
    const tpIn = h("input", { type: "number", step: "0.01", value: tpVal, disabled: !tpEnabled, "aria-label": "Take-Profit Value" }) as HTMLInputElement;
    tpIn.addEventListener("input", () => {
      tpVal = tpIn.value;
      pushDraft();
    });

    const estAmtEl = h("strong", {}, estAmt > 0 ? `$${estAmt.toFixed(2)}` : "—");
    const maxShEl = h("strong", {}, maxBuy !== null ? String(maxBuy) : "—");
    const updateEst = () => {
      const px = Number(limitVal) > 0 ? Number(limitVal) : pos?.last ?? pos?.avg ?? 0;
      const qn = Number(qtyVal) || 0;
      estAmtEl.textContent = px > 0 && qn > 0 ? `$${(px * qn).toFixed(2)}` : "—";
      maxShEl.textContent = bp !== null && px > 0 ? String(Math.floor(bp / px)) : "—";
    };

    const grid = h(
      "div",
      { class: "scroll-x" },
      h(
        "table",
        { class: "oe-grid" },
        h(
          "thead",
          {},
          h("tr", {}, ...["", "Strategy", "Symbol", "Side", "Quantity", "Order Type", "Stop Price", "Limit Price", "TIF", "Trading Hours"].map((t) => h("th", {}, t))),
        ),
        h(
          "tbody",
          {},
          h(
            "tr",
            { class: side === "SELL" ? "oe-row-sell" : "oe-row-buy" },
            h("td", {}, ""),
            h("td", {}, stratSel),
            h("td", {}, symIn),
            h("td", {}, sideSel),
            h("td", {}, qtyIn),
            h("td", {}, typeSel),
            h("td", {}, h("span", { style: "display:inline-flex;gap:2px;align-items:center" }, stopIn, orderType === "trail" ? stopUnitBtn : null)),
            h("td", {}, limIn),
            h("td", {}, tifSel),
            h("td", {}, hrsSel),
          ),
          h(
            "tr",
            { class: "oe-row-sl" },
            h("td", {}, slChk),
            h("td", { class: slEnabled ? "down" : "dim" }, "Stop-Loss"),
            h("td", { class: "dim" }, curSym),
            h("td", { class: "down" }, side === "BUY" ? "Sell" : "Buy"),
            h("td", { class: "dim" }, qtyVal || "—"),
            h("td", {}, slModeSel),
            h("td", {}, slIn),
            h("td", { class: "dim" }, "--"),
            h("td", { class: "dim" }, "ALL-SESS"),
            h("td", { class: "dim" }, "Pre/Reg/Post/ON"),
          ),
          h(
            "tr",
            { class: "oe-row-tp" },
            h("td", {}, tpChk),
            h("td", { class: tpEnabled ? "up" : "dim" }, "Take-Profit"),
            h("td", { class: "dim" }, curSym),
            h("td", { class: "down" }, side === "BUY" ? "Sell" : "Buy"),
            h("td", { class: "dim" }, qtyVal || "—"),
            h("td", {}, tpModeSel),
            h("td", { class: "dim" }, "--"),
            h("td", {}, tpIn),
            h("td", { class: "dim" }, "ALL-SESS"),
            h("td", { class: "dim" }, "Pre/Reg/Post/ON"),
          ),
        ),
      ),
    );

    const activeRows = buildActiveRows();
    clear(
      container,
      grid,
      h(
        "div",
        { class: "oe-foot" },
        h(
          "div",
          { class: "oe-stats" },
          h("span", {}, "Est. Amt: ", estAmtEl),
          h("span", {}, "Est. Fee: ", h("strong", {}, "$0.00")),
          h("span", {}, "Max Buy: ", maxShEl),
          bp !== null ? h("span", {}, "BP: ", h("strong", {}, `$${bp.toFixed(2)}`)) : null,
          pos ? h("span", { class: "cyan" }, `Pos: ${fmtMarkQty(pos.qty)} @ ${pos.avg ? fmtMarkPx(pos.avg) : "—"}`) : null,
        ),
        h(
          "div",
          { class: "oe-acts" },
          h("button", { type: "button", class: "mini oe-sell-half", onclick: () => quickExit(0.5, curSym, pos?.acct) }, "Sell 50%"),
          h("button", { type: "button", class: "mini oe-sell-all", onclick: () => quickExit(1, curSym, pos?.acct) }, "Sell 100%"),
          h("button", { type: "button", class: "mini", onclick: () => armBracketRules() }, "Arm SL/TP/Trail"),
          h("button", { type: "button", class: "mini primary", onclick: () => stageToQuickTrade(true) }, "Preview Order"),
        ),
        h("div", { class: "small dim" }, `Arm: ${BROWSER_ONLY}`),
      ),
      msgEl,
      asked,
      activeRows.length ? h("div", { class: "oe-active-list" }, ...activeRows) : null,
    );
  };

  const buildActiveRows = (): HTMLElement[] => {
    const out: HTMLElement[] = [];
    for (const a of matchedAccts()) {
      for (const w of a.working ?? []) {
        if (!sameOrderSym(String(w.symbol ?? ""), curSym)) continue;
        const isSell = String(w.side ?? "").toUpperCase().includes("SELL");
        out.push(
          h(
            "div",
            { class: "oe-active-row" },
            h(
              "span",
              {},
              h("strong", { class: isSell ? "down" : "up" }, `${isSell ? "S" : "B"}: ${fmtMarkQty(w.filled ?? 0)}/${fmtMarkQty(w.qty ?? 0)}`),
              ` ${w.symbol} ${w.kind}${w.price ? ` @ ${fmtMarkPx(w.price)}` : ""} · `,
              h("span", { class: "cyan" }, w.status),
              h("span", { class: "dim" }, ` · ${a.label}`),
            ),
            typeof w.id === "number"
              ? h("button", { type: "button", class: "mini", onclick: () => askCancel(asked, workCancel(a, w), emitOrdersChanged) }, "Cancel")
              : h("span", { class: "dim small" }, NOT_FROM_HERE(a.broker.toLowerCase())),
          ),
        );
      }
    }
    for (const r of rulesForSymbol(curSym).filter((x) => x.state === "armed")) {
      const sl = effectiveStopPrice(r);
      const tp = effectiveTargetPrice(r);
      out.push(
        h(
          "div",
          { class: "oe-active-row" },
          h(
            "span",
            {},
            h("strong", {}, r.stopMode.startsWith("trail") ? "TRAIL" : "BRACKET"),
            ` ${r.symbol} ${r.side} ${fmtMarkQty(r.qty)} · SL ${formatRulePx(sl)} · TP ${formatRulePx(tp)}`,
          ),
          h("button", { type: "button", class: "mini", onclick: () => removeQuasiRule(r.id) }, "Remove"),
        ),
      );
    }
    return out;
  };

  const workCancel = (a: Acct, w: Work) =>
    ticketCancelAsk({ broker: a.broker.toLowerCase() as "webull" | "alpaca", live: a.live, id: w.id!, words: workWords(w), where: a.label }, () => !stopped);

  const paintPositionsTab = (container: HTMLElement) => {
    const rows = matchedAccts().flatMap((a) => (a.positions ?? []).map((p: any) => ({ p, a })));
    if (!rows.length) {
      return clear(container, h("p", { class: "dim small" }, `No open ${brokerNow().toUpperCase()} positions.`));
    }
    clear(
      container,
      h(
        "div",
        { class: "scroll-x" },
        h(
          "table",
          { class: "dense" },
          h("thead", {}, h("tr", {}, ...["Acct", "Symbol", "Qty", "Avg", "Last", "P&L", "Quick Exit"].map((t) => h("th", {}, t)))),
          h(
            "tbody",
            {},
            ...rows.map(({ p, a }) => {
              const sym = String(p.symbol ?? "");
              const q = Number(p.qty ?? p.shares ?? p.quantity ?? 0);
              const avg = typeof p.avg === "number" ? p.avg : typeof p.avg_price === "number" ? p.avg_price : null;
              const last = typeof p.price === "number" ? p.price : typeof p.market_price === "number" ? p.market_price : null;
              const pl = typeof p.pl === "number" ? p.pl : typeof p.unrealized_pl === "number" ? p.unrealized_pl : avg && last ? (last - avg) * q : null;
              return h(
                "tr",
                {},
                h("td", { class: "dim small" }, a.label),
                h("td", {}, h("button", { type: "button", class: "quiet", onclick: () => { setSym(sym); opts.onSymbol?.(sym); paint(); } }, sym)),
                h("td", { class: "r" }, fmtMarkQty(q)),
                h("td", { class: "r" }, avg !== null ? fmtMarkPx(avg) : "—"),
                h("td", { class: "r" }, last !== null ? fmtMarkPx(last) : "—"),
                h("td", { class: `r ${pl !== null ? (pl >= 0 ? "up" : "down") : ""}` }, pl !== null ? `${pl >= 0 ? "+" : ""}${pl.toFixed(2)}` : "—"),
                h(
                  "td",
                  { class: "r" },
                  h("button", { type: "button", class: "mini ob-qbtn oe-sell-half", onclick: () => quickExit(0.5, sym, a) }, "50%"),
                  " ",
                  h("button", { type: "button", class: "mini ob-qbtn oe-sell-all", onclick: () => quickExit(1, sym, a) }, "100%"),
                ),
              );
            }),
          ),
        ),
      ),
      msgEl,
    );
  };

  function paint() {
    if (stopped) return;
    quoteHandle?.stop();
    quoteHandle = null;

    const t = ticketNow();
    const acct = currentAcct();
    const tabBtn = (id: OrderEntryTab, label: string) =>
      h(
        "button",
        {
          type: "button",
          class: `mini${activeTab === id ? " on" : ""}`,
          onclick: () => {
            activeTab = id;
            paint();
          },
        },
        label,
      );

    const head = h(
      "div",
      { class: "oe-tabs" },
      h("div", { class: "oe-tab-btns" }, tabBtn("entry", "Order Entry"), tabBtn("quotes", "Quotes"), tabBtn("positions", "Positions")),
      h(
        "div",
        { class: "oe-meta" },
        h("span", { class: t?.live ? "bad small" : "cyan small" }, t ? `${t.broker.toUpperCase()} · ${t.unread ? "MODE UNKNOWN" : t.live ? "LIVE" : "PAPER"}` : `${activeBroker.toUpperCase()} · no ticket open`),
        acct ? h("span", { class: "dim small" }, acct.label) : null,
      ),
    );

    const content = h("div", {});
    clear(body, head, content);

    if (activeTab === "entry") paintEntryTab(content);
    else if (activeTab === "quotes") quoteHandle = renderQuotesCard(content, curSym);
    else paintPositionsTab(content);
  }

  const offAccts = onAccounts((accts) => {
    latestAccts = accts;
    if (!stopped && (activeTab === "entry" || activeTab === "positions")) paint();
  });
  const offBroker = onActiveBroker((b) => {
    activeBroker = b;
    if (!stopped) paint();
  });
  const onPricePick = (ev: Event) => {
    const d = (ev as CustomEvent<{ symbol?: string; price?: number }>).detail;
    if (!d || typeof d.price !== "number" || !Number.isFinite(d.price) || d.price <= 0) return;
    if (d.symbol && !sameOrderSym(d.symbol, curSym)) return;
    limitVal = priceText(curSym, d.price);
    if (orderType === "market") orderType = "limit";
    if (!stopped && activeTab === "entry") paint();
  };
  const onTicketNow = () => {
    if (!stopped && activeTab !== "quotes") paint();
  };
  const onQuasi = () => {
    if (!stopped && activeTab === "entry") paint();
  };
  const onChanged = () => {
    if (!stopped && (activeTab === "entry" || activeTab === "positions")) paint();
  };
  if (typeof window !== "undefined") {
    window.addEventListener(TRADE_PRICE_EVENT, onPricePick);
    window.addEventListener(QUASI_EVENT, onQuasi);
    window.addEventListener(ORDERS_CHANGED_EVENT, onChanged);
    window.addEventListener(TICKET_NOW_EVENT, onTicketNow);
  }

  paint();

  return {
    el,
    currentSymbol: () => curSym,
    show(nextSym: string) {
      const clean = nextSym.trim().toUpperCase();
      if (!clean || clean === curSym) return;
      setSym(clean);
      if (activeTab === "quotes" && quoteHandle) quoteHandle.show(curSym);
      else paint();
    },
    stop() {
      stopped = true;
      quoteHandle?.stop();
      offAccts();
      offBroker();
      if (typeof window !== "undefined") {
        window.removeEventListener(TRADE_PRICE_EVENT, onPricePick);
        window.removeEventListener(QUASI_EVENT, onQuasi);
        window.removeEventListener(ORDERS_CHANGED_EVENT, onChanged);
        window.removeEventListener(TICKET_NOW_EVENT, onTicketNow);
      }
    },
  };
}
