import { h } from "./ui";

export type InstrumentKind = "stock" | "crypto" | "option" | "future";
export type HoursState = "open" | "pre" | "post" | "overnight" | "maint" | "closed";

export interface InstrumentHoursStatus {
  symbol: string;
  kind: InstrumentKind;
  state: HoursState;
  operational: boolean;
  badge: string;
  hours: string;
  detail: string;
}

const HOLIDAYS = new Set([
  "2024-01-01", "2024-01-15", "2024-02-19", "2024-03-29", "2024-05-27", "2024-06-19", "2024-07-04", "2024-09-02", "2024-11-28", "2024-12-25",
  "2025-01-01", "2025-01-09", "2025-01-20", "2025-02-17", "2025-04-18", "2025-05-26", "2025-06-19", "2025-07-04", "2025-09-01", "2025-11-27", "2025-12-25",
  "2026-01-01", "2026-01-19", "2026-02-16", "2026-04-03", "2026-05-25", "2026-06-19", "2026-07-03", "2026-09-07", "2026-11-26", "2026-12-25",
  "2027-01-01", "2027-01-18", "2027-02-15", "2027-03-26", "2027-05-31", "2027-06-18", "2027-07-05", "2027-09-06", "2027-11-25", "2027-12-24",
  "2028-01-17", "2028-02-21", "2028-04-14", "2028-05-29", "2028-06-19", "2028-07-04", "2028-09-04", "2028-11-23", "2028-12-25",
]);

const EARLY_CLOSES = new Set([
  "2024-07-03", "2024-11-29", "2024-12-24",
  "2025-07-03", "2025-11-28", "2025-12-24",
  "2026-11-27", "2026-12-24",
  "2027-11-26",
  "2028-07-03", "2028-11-24",
]);

const ET_FMT = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  weekday: "short",
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
});

function etParts(now: Date) {
  const map: Record<string, string> = {};
  for (const p of ET_FMT.formatToParts(now)) {
    if (p.type !== "literal") map[p.type] = p.value;
  }
  const hour = Number(map.hour === "24" ? "0" : map.hour);
  const minute = Number(map.minute);
  const date = `${map.year}-${map.month}-${map.day}`;
  const dowMap: Record<string, number> = { Sun: 0, Mon: 1, Tue: 2, Wed: 3, Thu: 4, Fri: 5, Sat: 6 };
  return {
    date,
    dow: dowMap[map.weekday] ?? 0,
    min: hour * 60 + minute,
  };
}

function addUtcDays(dateStr: string, delta: number): string {
  const [y, m, d] = dateStr.split("-").map(Number);
  const dt = new Date(Date.UTC(y, m - 1, d + delta));
  return dt.toISOString().slice(0, 10);
}

/** When regular hours end on a trading day, in minutes since midnight. */
export const usCloseMinute = (dateStr: string): number => (EARLY_CLOSES.has(dateStr) ? 13 : 16) * 60;

export function isUsTradingDay(dateStr: string): boolean {
  const [y, m, d] = dateStr.split("-").map(Number);
  const dow = new Date(Date.UTC(y, m - 1, d)).getUTCDay();
  return dow >= 1 && dow <= 5 && !HOLIDAYS.has(dateStr);
}

export function detectInstrumentKind(symbol: string, explicitKind?: string | null): InstrumentKind {
  const ek = String(explicitKind ?? "").trim().toLowerCase();
  if (ek === "crypto") return "crypto";
  if (ek === "future" || ek === "futures") return "future";
  if (ek === "option" || ek === "options") return "option";
  if (ek === "stock" || ek === "fund" || ek === "etf") return "stock";

  const sym = String(symbol ?? "").trim().toUpperCase();
  if (!sym) return "stock";
  if (/^[A-Z]{1,6}\s*\d{6}[CP]\d{8}$/.test(sym)) return "option";
  if (
    /^[A-Z0-9]{2,10}[\/-](USD|USDT|USDC|EUR|BTC|ETH)$/.test(sym) ||
    /^(BTC|ETH|SOL|DOGE|XRP|ADA|AVAX|LINK|LTC|BCH|SHIB|DOT|UNI|AAVE|PEPE|SUI|NEAR|ARB|OP|APT|PAXG|XLM|HBAR|ETC|USDC|MATIC|POL|ATOM|CRV|MKR|GRT|XTZ|YFI|BAT|SUSHI)USDT?$/.test(sym)
  ) {
    return "crypto";
  }
  if (/^\/[A-Z]{1,4}\d{0,2}$/.test(sym) || /^(ES|NQ|YM|RTY|CL|NG|GC|SI|HG|ZB|ZN|ZF|ZT|ZC|ZW|ZS|6E|6J|6B|MBT)[FGHJKMNQUVXZ]\d{1,2}$/.test(sym)) {
    return "future";
  }
  return "stock";
}

export function toAlpacaCryptoSymbol(sym: string): string {
  const s = sym.trim().toUpperCase();
  if (/^[A-Z0-9]{2,10}\/USD$/.test(s)) return s;
  if (/^[A-Z0-9]{2,10}-USD$/.test(s)) return s.replace("-", "/");
  if (s.length >= 5 && !s.includes("/") && s.endsWith("USD")) return `${s.slice(0, -3)}/USD`;
  return s;
}

export function toWebullCryptoSymbol(sym: string): string {
  return sym.trim().toUpperCase().replace(/[\/-]/g, "");
}

export type OrderSession = "regular" | "extended" | "overnight";

const VALID_PHASES = new Set(["pre", "regular", "post", "night", "closed"]);
let latestServerPhase: string | null = null;

function normalizePhase(raw: string | null | undefined): string | null {
  const p = String(raw ?? "").trim().toLowerCase();
  return VALID_PHASES.has(p) ? p : null;
}

export function getServerPhase(): string | null {
  return latestServerPhase;
}

export function setServerPhase(phase: string | null | undefined): void {
  latestServerPhase = normalizePhase(phase);
}

export function workingOrderSessionForPhase(
  phase: string | null | undefined,
  opts: { supportsExtended?: boolean; supportsOvernight?: boolean } = {},
): OrderSession {
  const ext = opts.supportsExtended ?? true;
  const ovn = opts.supportsOvernight ?? true;
  const p = String(phase ?? "").trim().toLowerCase();
  if (p === "pre" || p === "post") return ext ? "extended" : "regular";
  if (p === "night" || p === "overnight" || p === "maint") return ovn ? "overnight" : ext ? "extended" : "regular";
  return "regular";
}

if (typeof window !== "undefined") {
  window.addEventListener("station:clock", (e) => {
    setServerPhase((e as CustomEvent).detail?.phase);
  });
}

export function instrumentHoursStatus(
  symbol: string,
  opts: { kind?: string | null; now?: Date; serverPhase?: string | null } = {},
): InstrumentHoursStatus {
  const sym = String(symbol ?? "").trim().toUpperCase() || "—";
  const kind = detectInstrumentKind(sym, opts.kind);
  const now = opts.now ?? new Date();

  if (kind === "crypto") {
    return {
      symbol: sym,
      kind,
      state: "open",
      operational: true,
      badge: "● OPEN 24/7",
      hours: "24/7 · Crypto",
      detail: `${sym} (Crypto): Operational 24/7 (365 days/year). Limit and market orders depend on broker support.`,
    };
  }

  const et = etParts(now);

  if (kind === "future") {
    const friClose = et.dow === 5 && et.min >= 17 * 60;
    const satClosed = et.dow === 6;
    const sunPreOpen = et.dow === 0 && et.min < 18 * 60;
    const dailyMaint = et.dow >= 1 && et.dow <= 4 && et.min >= 17 * 60 && et.min < 18 * 60;
    if (dailyMaint) {
      return {
        symbol: sym,
        kind,
        state: "maint",
        operational: false,
        badge: "○ MAINT",
        hours: "Break 17:00–18:00 ET",
        detail: `${sym} (Futures): Daily Globex maintenance pause 17:00–18:00 ET (opens Sun 18:00 ET – Fri 17:00 ET).`,
      };
    }
    if (friClose || satClosed || sunPreOpen) {
      return {
        symbol: sym,
        kind,
        state: "closed",
        operational: false,
        badge: "○ CLOSED",
        hours: "Sun 18:00–Fri 17:00 ET",
        detail: `${sym} (Futures): Closed for weekend. Resumes Sunday 18:00 ET (Sun 18:00–Fri 17:00 ET, daily break 17:00–18:00 ET).`,
      };
    }
    return {
      symbol: sym,
      kind,
      state: "open",
      operational: true,
      badge: "● OPEN",
      hours: "Globex · Sun 18:00–Fri 17:00 ET",
      detail: `${sym} (Futures): Operational on CME Globex (Sun 18:00–Fri 17:00 ET; daily pause 17:00–18:00 ET).`,
    };
  }

  const tradingToday = isUsTradingDay(et.date);
  const earlyClose = EARLY_CLOSES.has(et.date);
  const closeMin = earlyClose ? 13 * 60 : 16 * 60;
  const closeStr = earlyClose ? "13:00" : "16:00";
  const postEndMin = earlyClose ? 17 * 60 : 20 * 60;
  const postEndStr = earlyClose ? "17:00" : "20:00";

  if (kind === "option") {
    const open = tradingToday && et.min >= 9 * 60 + 30 && et.min < closeMin;
    return {
      symbol: sym,
      kind,
      state: open ? "open" : "closed",
      operational: open,
      badge: open ? "● OPEN" : "○ CLOSED",
      hours: `Options 09:30–${closeStr} ET`,
      detail: `${sym} (Options): ${open ? "Operational now" : "Closed now"}. Standard US options hours: 09:30–${closeStr} ET (no extended/overnight session).`,
    };
  }

  let state: HoursState = "closed";
  if (et.min < 4 * 60) {
    state = tradingToday ? "overnight" : "closed";
  } else if (et.min >= 21 * 60) {
    state = isUsTradingDay(addUtcDays(et.date, 1)) ? "overnight" : "closed";
  } else if (et.min >= 20 * 60) {
    state = isUsTradingDay(addUtcDays(et.date, 1)) ? "maint" : "closed";
  } else if (tradingToday) {
    if (et.min < 9 * 60 + 30) state = "pre";
    else if (et.min < closeMin) state = "open";
    else if (et.min < postEndMin) state = "post";
    else state = "closed";
  }

  if (state === "closed" && opts.serverPhase) {
    const sp = opts.serverPhase.toLowerCase();
    if (sp === "regular") state = "open";
    else if (sp === "pre") state = "pre";
    else if (sp === "post") state = "post";
    else if (sp === "night") state = "overnight";
  }

  const fullHours = `Pre 04:00–09:30 · Reg 09:30–${closeStr} · After ${closeStr}–${postEndStr} · Pause 20:00–21:00 · Overnight 21:00–04:00 ET (ATS 20:00)`;
  switch (state) {
    case "open":
      return {
        symbol: sym,
        kind,
        state,
        operational: true,
        badge: "● OPEN",
        hours: `Reg 09:30–${closeStr} ET`,
        detail: `${sym} (US Equity): Operational — Regular Session active.\n${fullHours}`,
      };
    case "pre":
      return {
        symbol: sym,
        kind,
        state,
        operational: true,
        badge: "◐ PRE-MKT",
        hours: `Pre 04:00–09:30 ET · Reg 09:30–${closeStr}`,
        detail: `${sym} (US Equity): Operational — Pre-Market active (limit orders).\n${fullHours}`,
      };
    case "post":
      return {
        symbol: sym,
        kind,
        state,
        operational: true,
        badge: "◐ AFTER-HRS",
        hours: `After ${closeStr}–${postEndStr} ET · Overnight 21:00`,
        detail: `${sym} (US Equity): Operational — After-Hours active (limit orders).\n${fullHours}`,
      };
    case "maint":
      return {
        symbol: sym,
        kind,
        state,
        operational: false,
        badge: "○ PAUSE",
        hours: "20:00–21:00 ET · Opens 21:00 (ATS 20:00)",
        detail: `${sym} (US Equity): Exchange 23/5 daily clearing pause (20:00–21:00 ET). Exchange overnight opens 21:00 ET; select ATS venues run 20:00–04:00 ET.\n${fullHours}`,
      };
    case "overnight":
      return {
        symbol: sym,
        kind,
        state,
        operational: true,
        badge: "☾ OVERNIGHT",
        hours: "21:00–04:00 ET · Limit (ATS 20:00)",
        detail: `${sym} (US Equity): Operational — Overnight 23/5 session active (limit orders on supported venues; select ATS starts 20:00 ET).\n${fullHours}`,
      };
    default:
      return {
        symbol: sym,
        kind,
        state: "closed",
        operational: false,
        badge: "○ CLOSED",
        hours: `Reg 09:30–${closeStr} ET`,
        detail: `${sym} (US Equity): Closed now.\n${fullHours}`,
      };
  }
}

export function tradingHoursBadge(
  getSymbol: () => string,
  opts: { kind?: () => string | null | undefined; phase?: () => string | null | undefined; compact?: boolean } = {},
) {
  let symOverride: string | undefined;
  let kindOverride: string | null | undefined;
  let phaseOverride: string | null | undefined;

  const badgeEl = h("span", { class: "mkt-badge mkt-closed", role: "status" });
  const textEl = h("span", { class: "mkt-state" });
  const hoursEl = h("span", { class: "mkt-hours" });
  badgeEl.append(textEl, " ", hoursEl);

  const paint = () => {
    const sym = symOverride ?? getSymbol();
    const st = instrumentHoursStatus(sym, {
      kind: kindOverride ?? opts.kind?.(),
      serverPhase: phaseOverride ?? opts.phase?.(),
    });
    badgeEl.className = `mkt-badge mkt-${st.state}`;
    badgeEl.title = st.detail;
    textEl.textContent = st.badge;
    hoursEl.textContent = opts.compact ? st.hours.split(" · ")[0] : st.hours;
  };

  const onClock = () => paint();
  if (typeof window !== "undefined") window.addEventListener("station:clock", onClock);
  const timer = typeof setInterval !== "undefined" ? setInterval(paint, 30_000) : null;
  paint();

  return {
    el: badgeEl,
    update(sym?: string, kind?: string | null, phase?: string | null) {
      if (sym !== undefined) symOverride = sym;
      if (kind !== undefined) kindOverride = kind;
      if (phase !== undefined) phaseOverride = phase;
      paint();
    },
    dispose() {
      if (typeof window !== "undefined") window.removeEventListener("station:clock", onClock);
      if (timer !== null) clearInterval(timer);
    },
  };
}
