import { errorOf, post } from "./api";
import { QT_MATH_HELPERS, vwapFrom } from "./qtcustom";
import { parseCustomTf, type OhlcBar } from "./qtseries";
import { clear, h } from "./ui";

export type AlertOp = "crossesAbove" | "crossesBelow" | ">" | "<" | ">=" | "<=";
export type AlertOperand =
  | "close"
  | "high"
  | "low"
  | "open"
  | "volume"
  | "ema9"
  | "ema21"
  | "sma20"
  | "sma50"
  | "sma200"
  | "rsi14"
  | "vwap"
  | "bb_upper"
  | "bb_lower"
  | "value";
export type AlertTrigger = "once" | "oncePerBar" | "oncePerBarClose";

export interface AlertCondition {
  left: AlertOperand;
  op: AlertOp;
  right: AlertOperand;
  rightValue?: number;
}

export interface QtAlertRule {
  id: string;
  symbol: string;
  scope: "symbol" | "all";
  tf: string;
  conditions: AlertCondition[];
  match: "all" | "any";
  trigger: AlertTrigger;
  message: string;
  webhook: string;
  state: "armed" | "paused" | "triggered";
  lastTriggerBarTime?: number | string;
  triggeredAt?: number;
  createdAt: number;
  updatedAt: number;
}

export const QT_ALERTS_KEY = "jz.qtalerts.v1";
export const QT_ALERTS_EVENT = "jz:qtalerts";

export const ALERT_OPERANDS: [AlertOperand, string][] = [
  ["close", "Price (close)"],
  ["high", "High"],
  ["low", "Low"],
  ["open", "Open"],
  ["volume", "Volume"],
  ["ema9", "EMA 9"],
  ["ema21", "EMA 21"],
  ["sma20", "SMA 20"],
  ["sma50", "SMA 50"],
  ["sma200", "SMA 200"],
  ["rsi14", "RSI 14"],
  ["vwap", "VWAP"],
  ["bb_upper", "BB Upper (20, 2)"],
  ["bb_lower", "BB Lower (20, 2)"],
  ["value", "Value"],
];

export const ALERT_OPS: [AlertOp, string][] = [
  ["crossesAbove", "crosses above"],
  ["crossesBelow", "crosses below"],
  [">", "greater than"],
  ["<", "less than"],
  [">=", ">="],
  ["<=", "<="],
];

export function loadQtAlerts(): QtAlertRule[] {
  try {
    const raw = localStorage.getItem(QT_ALERTS_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as QtAlertRule[]) : [];
  } catch {
    return [];
  }
}

export function saveQtAlerts(list: QtAlertRule[]) {
  try {
    localStorage.setItem(QT_ALERTS_KEY, JSON.stringify(list));
  } catch {
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(QT_ALERTS_EVENT));
  }
}

export function upsertQtAlert(rule: QtAlertRule): QtAlertRule[] {
  const all = loadQtAlerts();
  const clean: QtAlertRule = { ...rule, symbol: rule.symbol.trim().toUpperCase(), updatedAt: Date.now() };
  const idx = all.findIndex((r) => r.id === clean.id);
  if (idx >= 0) all[idx] = clean;
  else all.unshift(clean);
  saveQtAlerts(all);
  return all;
}

export function removeQtAlert(id: string): QtAlertRule[] {
  const next = loadQtAlerts().filter((r) => r.id !== id);
  saveQtAlerts(next);
  return next;
}

function buildOperandResolver(bars: readonly OhlcBar[], dayFrom: number) {
  const closes = bars.map((b) => b.close);
  const cache = new Map<string, (number | null)[]>();

  return (op: AlertOperand, val?: number): (number | null)[] => {
    if (op === "value") {
      const n = Number(val ?? 0);
      return new Array(bars.length).fill(Number.isFinite(n) ? n : null);
    }
    const cached = cache.get(op);
    if (cached) return cached;
    let out: (number | null)[];
    switch (op) {
      case "close":
        out = closes;
        break;
      case "open":
        out = bars.map((b) => b.open);
        break;
      case "high":
        out = bars.map((b) => b.high);
        break;
      case "low":
        out = bars.map((b) => b.low);
        break;
      case "volume":
        out = bars.map((b) => b.volume ?? 0);
        break;
      case "ema9":
        out = QT_MATH_HELPERS.ema(closes, 9);
        break;
      case "ema21":
        out = QT_MATH_HELPERS.ema(closes, 21);
        break;
      case "sma20":
        out = QT_MATH_HELPERS.sma(closes, 20);
        break;
      case "sma50":
        out = QT_MATH_HELPERS.sma(closes, 50);
        break;
      case "sma200":
        out = QT_MATH_HELPERS.sma(closes, 200);
        break;
      case "rsi14":
        out = QT_MATH_HELPERS.rsi(closes, 14);
        break;
      case "vwap":
        out = vwapFrom(bars, dayFrom);
        break;
      case "bb_upper":
      case "bb_lower": {
        const mid = QT_MATH_HELPERS.sma(closes, 20);
        const sd = QT_MATH_HELPERS.stdev(closes, 20);
        out = mid.map((m, i) => {
          const s = sd[i];
          if (m === null || s === null) return null;
          return op === "bb_upper" ? m + 2 * s : m - 2 * s;
        });
        break;
      }
    }
    cache.set(op, out);
    return out;
  };
}

function checkConditionAt(cond: AlertCondition, idx: number, resolve: ReturnType<typeof buildOperandResolver>): boolean {
  if (idx < 0) return false;
  const ls = resolve(cond.left);
  const rs = resolve(cond.right, cond.rightValue);
  const l = ls[idx];
  const r = rs[idx];
  // The very first candle has none before it: a price is taken to come from that candle's open.
  const before = (v: (number | null)[]) => (idx ? v[idx - 1] : cond.left === "close" && cond.right === "value" ? (v === ls ? resolve("open")[0] : v[0]) : null);
  if (l === null || r === null || l === undefined || r === undefined) return false;
  switch (cond.op) {
    case ">":
      return l > r;
    case "<":
      return l < r;
    case ">=":
      return l >= r;
    case "<=":
      return l <= r;
    case "crossesAbove": {
      const pl = before(ls);
      const pr = before(rs);
      return pl !== null && pr !== null && pl <= pr && l > r;
    }
    case "crossesBelow": {
      const pl = before(ls);
      const pr = before(rs);
      return pl !== null && pr !== null && pl >= pr && l < r;
    }
  }
}

const PRICES: AlertOperand[] = ["open", "high", "low", "close"];
/** A price against a number is the same on any candles; the rest differs with their length. */
const onAnyCandles = (c: AlertCondition) => (c.right === "value" && PRICES.includes(c.left)) || (c.left === "value" && PRICES.includes(c.right));
const sameLength = (a: string, b: string) => parseCustomTf(a)?.seconds === parseCustomTf(b)?.seconds;

/** dayFrom: where the day shown starts, when the bars hold earlier days too. tf: the length of these candles. */
export function evaluateAlertRules(symbol: string, rawBars: readonly OhlcBar[], livePrice?: number, dayFrom = 0, tf?: string): QtAlertRule[] {
  const sym = symbol.trim().toUpperCase();
  if (!sym || !rawBars.length) return [];

  const bars = rawBars.map((b, i) =>
    i === rawBars.length - 1 && typeof livePrice === "number" && Number.isFinite(livePrice) && livePrice > 0
      ? {
          ...b,
          close: livePrice,
          high: Math.max(b.high, livePrice),
          low: Math.min(b.low, livePrice),
        }
      : b,
  );
  const all = loadQtAlerts();
  const candidates = all.filter((r) => r.state === "armed" && (r.scope === "all" || r.symbol.trim().toUpperCase() === sym));
  if (!candidates.length) return [];

  const resolve = buildOperandResolver(bars, dayFrom);
  const triggered: QtAlertRule[] = [];
  let changed = false;

  for (const rule of candidates) {
    if (!rule.conditions.length) continue;
    const evalIdx = rule.trigger === "oncePerBarClose" ? bars.length - 2 : bars.length - 1;
    if (evalIdx < 0) continue;
    const barTime = bars[evalIdx].time;
    if (rule.trigger !== "once" && rule.lastTriggerBarTime === barTime) continue;

    const own = !tf || !rule.tf || sameLength(rule.tf, tf);
    const results = rule.conditions.map((c) => (own || onAnyCandles(c)) && checkConditionAt(c, evalIdx, resolve));
    const hit = rule.match === "any" ? results.some(Boolean) : results.every(Boolean);
    if (!hit) continue;

    rule.lastTriggerBarTime = barTime;
    rule.triggeredAt = Date.now();
    rule.updatedAt = rule.triggeredAt;
    if (rule.trigger === "once") rule.state = "triggered";
    triggered.push({ ...rule });
    changed = true;
  }

  if (changed) saveQtAlerts(all);
  return triggered;
}

export function notifyAlertTriggered(rule: QtAlertRule, price: number) {
  const txt = rule.message || `${rule.symbol} alert (${rule.tf}) triggered @ ${price >= 1 ? price.toFixed(2) : price.toFixed(4)}`;

  if (typeof document !== "undefined") {
    let host = document.querySelector(".qs-banner-host") as HTMLElement | null;
    if (!host) {
      host = h("div", { class: "qs-banner-host" });
      document.body.append(host);
    }
    const id = `qt-alert-banner-${rule.id}`;
    document.getElementById(id)?.remove();
    const banner = h(
      "div",
      { class: "qs-banner", id, role: "alert" },
      h("div", { class: "qs-banner-main" }, h("strong", {}, `${rule.symbol} ALERT`), h("span", { class: "small" }, txt)),
      h(
        "div",
        { class: "qs-banner-acts" },
        h("button", { type: "button", class: "mini", onclick: () => banner.remove() }, "Dismiss"),
      ),
    );
    host.prepend(banner);
  }

  try {
    const AC = (window as any).AudioContext ?? (window as any).webkitAudioContext;
    if (AC) {
      const ctx = new AC();
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.frequency.setValueAtTime(784, ctx.currentTime);
      gain.gain.setValueAtTime(0.05, ctx.currentTime);
      gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.22);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start();
      osc.stop(ctx.currentTime + 0.23);
      setTimeout(() => void ctx.close?.().catch(() => {}), 320);
    }
  } catch {
  }

  try {
    if (typeof Notification !== "undefined" && Notification.permission === "granted") {
      new Notification(`${rule.symbol} Alert`, { body: txt });
    }
  } catch {
  }

  if (rule.webhook && /^https:\/\//i.test(rule.webhook)) {
    try {
      void fetch(rule.webhook, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ content: txt, text: txt, symbol: rule.symbol, price }),
      }).catch(() => {});
    } catch {
    }
  }
}

export function describeAlert(rule: QtAlertRule): string {
  if (rule.message) return rule.message;
  const opMap = Object.fromEntries(ALERT_OPS);
  const nameMap = Object.fromEntries(ALERT_OPERANDS);
  return rule.conditions
    .map((c) => {
      const rTxt = c.right === "value" ? String(c.rightValue ?? 0) : (nameMap[c.right] ?? c.right);
      return `${nameMap[c.left] ?? c.left} ${opMap[c.op] ?? c.op} ${rTxt}`;
    })
    .join(rule.match === "any" ? " OR " : " AND ");
}

export function openCreateAlertModal(ctx: { symbol: string; tf: string; lastPrice: number }) {
  if (typeof document === "undefined") return;
  document.querySelector(".qt-alert-modal-back")?.remove();

  const symIn = h("input", { type: "text", value: ctx.symbol.trim().toUpperCase() || "NVDA", "aria-label": "Symbol" }) as HTMLInputElement;
  const scopeSel = h(
    "select",
    { "aria-label": "Check scope" },
    h("option", { value: "symbol", selected: true }, "Just this symbol"),
    h("option", { value: "all" }, "Any active chart symbol"),
  ) as HTMLSelectElement;
  const tfIn = h("input", { type: "text", value: ctx.tf || "1D", "aria-label": "Timeframe" }) as HTMLInputElement;

  const conds: AlertCondition[] = [
    {
      left: "close",
      op: "crossesAbove",
      right: "value",
      rightValue: Number((ctx.lastPrice || 100).toPrecision(6)),
    },
  ];
  const condListEl = h("div", { class: "qt-dlg-active" });

  const renderConditions = () => {
    clear(
      condListEl,
      ...conds.map((c, idx) => {
        const lSel = h(
          "select",
          {
            "aria-label": "Left operand",
            onchange: () => (c.left = lSel.value as AlertOperand),
          },
          ...ALERT_OPERANDS.filter(([k]) => k !== "value").map(([k, lbl]) =>
            h("option", { value: k, selected: c.left === k }, lbl),
          ),
        ) as HTMLSelectElement;

        const opSel = h(
          "select",
          {
            "aria-label": "Condition operator",
            onchange: () => (c.op = opSel.value as AlertOp),
          },
          ...ALERT_OPS.map(([k, lbl]) => h("option", { value: k, selected: c.op === k }, lbl)),
        ) as HTMLSelectElement;

        const valIn = h("input", {
          type: "number",
          step: "any",
          value: String(c.rightValue ?? ctx.lastPrice ?? 0),
          "aria-label": "Threshold value",
          hidden: c.right !== "value",
          onchange: () => (c.rightValue = Number(valIn.value) || 0),
        }) as HTMLInputElement;

        const rSel = h(
          "select",
          {
            "aria-label": "Right operand",
            onchange: () => {
              c.right = rSel.value as AlertOperand;
              valIn.hidden = c.right !== "value";
            },
          },
          ...ALERT_OPERANDS.map(([k, lbl]) => h("option", { value: k, selected: c.right === k }, lbl)),
        ) as HTMLSelectElement;

        const rmBtn = h(
          "button",
          {
            type: "button",
            class: "mini",
            "aria-label": "Remove condition",
            onclick: () => {
              if (conds.length <= 1) return;
              conds.splice(idx, 1);
              renderConditions();
            },
          },
          "×",
        );

        return h("div", { class: "qt-alert-cond" }, lSel, opSel, rSel, valIn, rmBtn);
      }),
    );
  };
  renderConditions();

  const matchSel = h(
    "select",
    { "aria-label": "Fire when" },
    h("option", { value: "all", selected: true }, "all are true"),
    h("option", { value: "any" }, "any is true"),
  ) as HTMLSelectElement;

  const trigSel = h(
    "select",
    { "aria-label": "Trigger mode" },
    h("option", { value: "once", selected: true }, "Only once"),
    h("option", { value: "oncePerBar" }, "Once per bar"),
    h("option", { value: "oncePerBarClose" }, "Once per bar close"),
  ) as HTMLSelectElement;

  const msgIn = h("input", { type: "text", placeholder: "BTC broke out", "aria-label": "Message" }) as HTMLInputElement;
  const hookIn = h("input", {
    type: "url",
    placeholder: "Discord, Slack or Telegram webhook URL",
    "aria-label": "Webhook URL",
  }) as HTMLInputElement;
  const hookStatus = h("span", { class: "small dim" });
  const stationWatchChk = h("input", { type: "checkbox" }) as HTMLInputElement;

  const addCondBtn = h(
    "button",
    {
      type: "button",
      class: "mini",
      onclick: () => {
        if (conds.length >= 5) {
          hookStatus.textContent = "An alert can have up to 5 conditions.";
          return;
        }
        conds.push({
          left: "close",
          op: ">",
          right: "value",
          rightValue: Number((ctx.lastPrice || 100).toPrecision(6)),
        });
        renderConditions();
      },
    },
    "+ Condition",
  );

  const testBtn = h(
    "button",
    {
      type: "button",
      class: "mini",
      onclick: async () => {
        const url = hookIn.value.trim();
        if (!/^https:\/\//i.test(url)) {
          hookStatus.textContent = "Enter an https:// webhook URL first.";
          return;
        }
        hookStatus.textContent = "Sending test…";
        try {
          const res = await fetch(url, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ content: `JZ Terminal test alert for ${symIn.value.trim()}`, text: `JZ Terminal test alert` }),
          });
          hookStatus.className = res.ok ? "small dim" : "small warn";
          hookStatus.textContent = res.ok ? "Test message sent." : `Webhook replied HTTP ${res.status}`;
        } catch (err: any) {
          hookStatus.className = "small warn";
          hookStatus.textContent = `Webhook request failed (${err?.message ?? err})`;
        }
      },
    },
    "Test",
  );

  const closeModal = () => backdrop.remove();

  const createBtn = h(
    "button",
    {
      type: "button",
      class: "mini primary",
      onclick: async () => {
        const sym = symIn.value.trim().toUpperCase();
        if (!sym) return;
        const rule: QtAlertRule = {
          id: `al-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
          symbol: sym,
          scope: scopeSel.value === "all" ? "all" : "symbol",
          tf: tfIn.value.trim() || "1D",
          conditions: structuredClone(conds),
          match: matchSel.value === "any" ? "any" : "all",
          trigger: (trigSel.value as AlertTrigger) || "once",
          message: msgIn.value.trim(),
          webhook: hookIn.value.trim(),
          state: "armed",
          createdAt: Date.now(),
          updatedAt: Date.now(),
        };
        upsertQtAlert(rule);

        if (stationWatchChk.checked && conds[0]?.left === "close" && conds[0]?.right === "value") {
          const opWord = conds[0].op === "<" || conds[0].op === "<=" || conds[0].op === "crossesBelow" ? "below" : "above";
          const r = await post("/api/watches", {
            kind: "price",
            symbol: sym,
            cond: opWord,
            level: Number(conds[0].rightValue ?? ctx.lastPrice),
          });
          const err = errorOf(r);
          if (err) {
            hookStatus.textContent = `Saved locally; Station watch note: ${err}`;
          }
        }

        try {
          if (typeof Notification !== "undefined" && Notification.permission === "default") {
            void Notification.requestPermission();
          }
        } catch {
        }
        closeModal();
      },
    },
    "Create alert",
  );

  const card = h(
    "div",
    { class: "qt-modal-card", role: "dialog", "aria-modal": "true", "aria-label": "Create alert" },
    h("div", { class: "qt-modal-head" }, h("strong", {}, "Create alert"), h("button", { type: "button", class: "mini", onclick: closeModal }, "×")),
    h(
      "div",
      { class: "qt-alert-grid" },
      h("label", { class: "qt-param" }, "Symbol", symIn),
      h("label", { class: "qt-param" }, "Check", scopeSel),
      h("label", { class: "qt-param" }, "Timeframe", tfIn),
    ),
    h("div", { class: "label" }, "CONDITIONS"),
    condListEl,
    h(
      "div",
      { class: "qt-param-row" },
      addCondBtn,
      h("label", { class: "qt-param" }, "Fire when", matchSel),
      h("span", { class: "small dim" }, "Up to 5."),
    ),
    h(
      "div",
      { class: "qt-alert-grid" },
      h("label", { class: "qt-param" }, "Trigger", trigSel),
      h("label", { class: "qt-param" }, "Message (optional)", msgIn),
    ),
    h("div", { class: "label" }, "ALSO SEND TO (OPTIONAL)"),
    h("div", { class: "qt-modal-filter" }, hookIn, testBtn),
    h("div", { class: "small dim" }, "Telegram: https://api.telegram.org/bot<token>/sendMessage?chat_id=<your id>. Alerts are checked while the app runs."),
    h("div", { class: "qt-param-row" }, h("label", { class: "qt-param" }, stationWatchChk, "Also save server Station Watch (price threshold)"), hookStatus),
    h("div", { class: "qt-modal-foot" }, h("span", {}), createBtn),
  );

  const backdrop = h("div", { class: "qt-modal-back qt-alert-modal-back" }, card);
  backdrop.addEventListener("click", (e) => {
    if (e.target === backdrop) closeModal();
  });
  document.body.append(backdrop);
  symIn.focus();
}

export function renderAlertsTab(
  host: HTMLElement,
  ctx: { getSymbol: () => string; getTf: () => string; getLastPrice: () => number },
): () => void {
  const listEl = h("div", { class: "qs-list" });
  const newBtn = h(
    "button",
    {
      type: "button",
      class: "mini primary",
      onclick: () =>
        openCreateAlertModal({
          symbol: ctx.getSymbol(),
          tf: ctx.getTf(),
          lastPrice: ctx.getLastPrice(),
        }),
    },
    "+ Create alert",
  );

  const paint = () => {
    const items = loadQtAlerts();
    if (!items.length) {
      return clear(listEl, h("p", { class: "dim small" }, "No multi-condition alerts yet. Click + Create alert or press the Bell icon on the drawing toolbar."));
    }
    clear(
      listEl,
      ...items.map((a) =>
        h(
          "div",
          { class: `qs-row qs-state-${a.state}` },
          h(
            "div",
            {},
            h("strong", {}, `${a.symbol} (${a.tf})`),
            h("span", { class: "small" }, ` · ${describeAlert(a)} · `),
            a.conditions.every(onAnyCandles) ? null : h("span", { class: "small dim" }, `checked only on ${a.tf} candles · `),
            h("span", { class: "small dim" }, a.state.toUpperCase()),
          ),
          h(
            "div",
            { class: "hk-acts" },
            h(
              "button",
              {
                type: "button",
                class: "mini",
                onclick: () =>
                  upsertQtAlert({
                    ...a,
                    state: a.state === "armed" ? "paused" : "armed",
                    lastTriggerBarTime: a.state === "armed" ? a.lastTriggerBarTime : undefined,
                  }),
              },
              a.state === "armed" ? "Pause" : "Re-Arm",
            ),
            h("button", { type: "button", class: "mini", onclick: () => removeQtAlert(a.id) }, "Delete"),
          ),
        ),
      ),
    );
  };

  const onEvt = () => paint();
  if (typeof window !== "undefined") window.addEventListener(QT_ALERTS_EVENT, onEvt);
  clear(host, h("div", { class: "qt-param-row" }, newBtn, h("span", { class: "small dim" }, "Up to 5 conditions per alert · EMA/SMA/RSI/VWAP/BB/Price")), listEl);
  paint();
  return () => {
    if (typeof window !== "undefined") window.removeEventListener(QT_ALERTS_EVENT, onEvt);
  };
}
