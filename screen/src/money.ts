import { closeDetachedPopup, moneyPopup } from "./moneyPopup";
import { get, errorOf } from "./api";
import { h, clear, fitNow, fitRow, hint, moreButton } from "./ui";
import { money } from "./fmt";
import { brokerGone, setShown, shownNow } from "./acctshown";
import type { Period } from "./periods";
import {
  ACTIVE_BROKERS,
  brokerMeta,
  ACTIVE_BROKER_KEY,
  BROKER_EVENT,
  brokerMatchesAcct,
  getActiveBroker,
  getSavedAccountForBroker,
  pickBrokerAccount,
  setActiveBroker,
  setSavedAccountForBroker,
  type ActiveBroker,
} from "./activeBroker";

export interface Figure {
  key: string;
  label: string;
  value: number;
  src: string;
}
export interface Pnl {
  key: string;
  label: string;
  dollars: number;
  pct: number | null;
  src: string;
  /** Added up by this program from what the broker gave, not a figure the broker reported. */
  worked?: boolean;
}
export interface Orders {
  working: number;
  filled: number;
  failed: number;
  src: string;
}
export interface Work {
  symbol: string;
  side: string;
  qty: number | null;
  filled: number | null;
  price: number | null;
  kind: string;
  status: string;
  /** The app's own row for this order, or null when the app did not send it: only this names it for a Cancel. */
  id?: number | null;
  /** The app sent it, though it may take no Cancel here any more. */
  ours?: boolean;
}
export interface Acct {
  key: string;
  broker: string;
  mode: string;
  live: boolean;
  label: string;
  kind: string;
  read: boolean;
  read_at: string | null;
  age_s: number | null;
  stale: boolean;
  problem: string | null;
  available: number | null;
  cash: number | null;
  figures: Figure[];
  pnls: Pnl[];
  periods?: Period[];
  /** Why it lacks a period. */
  periods_why?: string | null;
  positions: any[];
  positions_read?: boolean;
  positions_read_at?: string | null;
  positions_age_s?: number | null;
  positions_src: string;
  working?: Work[];
  working_read?: boolean;
  working_read_at?: string | null;
  working_age_s?: number | null;
  working_src?: string;
  /** Why the page's open did not read the positions and working orders. */
  held_why?: string | null;
  lines_worked?: string;
  orders: Orders | null;
  view: string;
  note: string | null;
  blocked?: string | null;
  /** The page's open is reading this account now. */
  reading?: boolean;
  /** Hidden on Setup's Accounts shown: out of the strip, its totals, the chips and the pickers. */
  hidden?: boolean;
}

export const STRIP_EVERY_MS = 15_000;
const KEEP = "acct.pick";
const FIG = (k: string) => `acct.fig.${k}`;
const PNL = (k: string) => `acct.pnl.${k}`;

function kept(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function keep(key: string, v: string) {
  try {
    localStorage.setItem(key, v);
  } catch {
    /* a browser that keeps nothing shows the default next time */
  }
}

/** The account the strip shows: the one picked before while it is still listed, else the first read one. */
export function pickAccount(list: Acct[], was: string | null): Acct | null {
  return list.find((a) => a.key === was) ?? list.find((a) => a.read) ?? list[0] ?? null;
}

/** The money figure shown: the one picked for this account, else buying power, else cash. Never one the broker did not give. */
export function pickFigure(a: Acct, was: string | null): Figure | null {
  const by = (k: string | null) => a.figures.find((f) => f.key === k);
  return by(was) ?? by("buying_power") ?? by("cash") ?? a.figures[0] ?? null;
}

export function pickPnl(a: Acct, was: string | null): Pnl | null {
  const by = (k: string | null) => a.pnls.find((p) => p.key === k);
  return by(was) ?? by("open") ?? a.pnls[0] ?? null;
}

const SHORT: Record<string, string> = { open: "Open", day: "Day", day_realized: "Realized" };

export function pnlResult(p: Pnl) {
  const pct = p.pct !== null && Number.isFinite(p.pct) ? ` ${p.pct >= 0 ? "+" : "−"}${Math.abs(p.pct).toFixed(2)}%` : "";
  return signed(p.dollars) + pct + (p.worked ? " ≈" : "");
}

/** Builder default, as the server's: a read older than this is said stale. */
export const STALE_AFTER_S = 90;

/** The read's age, `since_s` more than the server said (the time since its answer came). */
export function ageWords(a: Acct, since_s = 0): string {
  if (!a.read || a.age_s === null) return "not read";
  const s = a.age_s + Math.max(0, Math.floor(since_s));
  return a.stale || s > STALE_AFTER_S ? `stale ${span(s)}` : `${span(s)} ago`;
}
const span = (s: number) => (s < 60 ? `${s} s` : s < 3600 ? `${Math.floor(s / 60)} min` : `${Math.floor(s / 3600)} h`);

/** Beside a holding whose figures are old, by the older of its money and its positions; amber when the last read failed. */
export function oldMark(a: Acct, since_s = 0): HTMLElement | null {
  const s = Math.max(a.age_s ?? Infinity, a.positions_age_s ?? 0) + Math.max(0, Math.floor(since_s));
  if (!a.problem && s <= STALE_AFTER_S) return null;
  return h("span", { class: `small ${a.problem ? "warn" : "dim"}`, title: a.problem ?? "" }, ` ${s > STALE_AFTER_S ? (Number.isFinite(s) ? `stale ${span(s)}` : "not read") : "not read now"}`);
}

export function modeWord(a: Pick<Acct, "mode">): string {
  return a.mode === "live" ? "LIVE" : a.mode === "demo" ? "demo" : "paper";
}

/** The read is past STALE_AFTER_S, `since_s` after the server's answer, or was never read. */
export function isOld(a: Acct, since_s = 0): boolean {
  return !a.read || a.age_s === null || a.stale || a.age_s + Math.max(0, Math.floor(since_s)) > STALE_AFTER_S;
}

/** The server's totals with each side's and each broker's stale count taken again `since_s` after its answer. */
export function agedTotals(totals: any[], accts: Acct[], since_s: number): any[] {
  // A side whose every account is hidden is no side.
  return totals.filter((t) => !(t?.accounts === 0 && t.hidden)).map((t) => {
    if (typeof t?.available?.value !== "number") return t;
    const mine = accts.filter((a) => !a.hidden && a.live === (t?.side === "live") && typeof a.available === "number" && isOld(a, since_s));
    const stale = mine.length;
    const by_broker = Array.isArray(t.by_broker) ? t.by_broker.map((b: any) => ({ ...b, stale: mine.filter((a) => a.broker === b?.broker).length })) : t.by_broker;
    return { ...t, available: { ...t.available, stale }, by_broker };
  });
}

/** What some accounts have to trade with, and what the sum leaves out. */
export function availableWords(accts: (Acct & { uncounted?: boolean })[], since_s: number): string {
  const read = accts.filter((a) => typeof a.available === "number");
  const stale = read.filter((a) => isOld(a, since_s)).length;
  const left = accts.filter((a) => typeof a.available !== "number" && !a.uncounted).length;
  if (!read.length) return "not read";
  const out = [stale ? `${stale} stale` : "", left ? `${left} not read` : ""].filter(Boolean).join(", ");
  return `available ${money(read.reduce((sum, a) => sum + a.available!, 0))}${out ? ` (${out})` : ""}`;
}

export function totalWords(t: any): string {
  const side = t?.side === "live" ? "LIVE" : "PAPER";
  const v = t?.available?.value;
  const left = t?.available?.left_out ?? 0;
  const stale = t?.available?.stale ?? 0;
  if (typeof v !== "number") return `${side} not read`;
  const said = [stale ? `${stale} stale` : "", left ? `${left} not read` : ""].filter(Boolean).join(", ");
  return `${side} ${money(v)}${said ? ` (${said})` : ""}`;
}

/** A LIVE card's link to a ticket that opens on paper says so; the paper default stays. */
export function viewTitle(a: Acct): string | null {
  return a.live && (a.broker === "Alpaca" || a.broker === "Webull") ? "The ticket opens on paper" : null;
}

const FIGURE_NAMES = new Map(Object.entries({
  buying_power: "BP", option_buying_power: "Options BP", options_buying_power: "Options BP",
  day_buying_power: "Intraday BP", daytrading_buying_power: "Intraday BP",
  overnight_buying_power: "Overnight BP", night_trading_buying_power: "Night trading BP",
  regt_buying_power: "Reg T BP", non_marginable_buying_power: "Non-marginable BP",
  settled: "Settled cash", unsettled: "Unsettled cash", portfolio_value: "Portfolio value",
  positions_value: "Positions value", available_funds: "Available funds",
}));

export function figureName(f: Figure): string {
  if (f.key === "cash") return /^cash available$/i.test(f.label) ? "Cash available" : "Cash";
  if (f.key === "equity") return /^total assets$/i.test(f.label) ? "Total assets" : "Value";
  return FIGURE_NAMES.get(f.key) ?? (f.label.trim() || f.key);
}

export function moneyMode(a: Acct): string {
  return a.live === true ? "LIVE" : a.mode === "demo" ? "DEMO" : "PAPER";
}

const types = new Map("Cash Margin Individual Joint Traditional Roth IRA Rollover Brokerage Crypto Stock Corporate Trust SEP SIMPLE Custodial 401k 403b 457b 529".split(" ").map(x => [x.toLowerCase(), x]));

export function shortName(a: Acct): string {
  const parts = [a.broker];
  const tails: string[] = [];
  for (const word of a.label.replace(/[·,|()_:/]+/g, " ").trim().split(/\s+/)) {
    const lower = word.toLowerCase();
    if (!word || lower === a.broker.toLowerCase() || /^(live|paper|demo|[-–—])$/i.test(word)) continue;
    if (/^(…|\.{2,}|[*•]+|x{3,})/i.test(word)) tails.push(word);
    else if (types.has(lower)) parts.push(types.get(lower)!);
    else if (/^[a-z0-9-]*\d[a-z0-9-]*$/i.test(word)) tails.push("…" + word.slice(-4));
    else parts.push(word);
  }
  return [...parts, ...tails].join(" ");
}

function mode(text: string) {
  return h("span", { class: "money-mode" + (text === "LIVE" ? " money-real" : "") }, text);
}

export function identity(a: Acct) {
  return h("span", { class: "money-name" + (a.live ? " money-live-name" : "") }, mode(moneyMode(a)), " ", h("span", {}, shortName(a)));
}

export function availability(a: Acct) {
  const cash = a.broker === "Kalshi";
  const key = cash ? "cash" : "buying_power";
  return { key, label: cash ? "Cash" : "BP", value: amount(a.available), src: a.figures.find(f => f.key === key)?.src ?? "not given" };
}

const amount = (v: number | null) => Number.isFinite(v) ? money(v) : "–";
export const signed = (v: number) => (v > 0 ? "+" : "") + amount(v);
export const tone = (v: number) => v > 0 ? "up" : v < 0 ? "down" : "";

export function figureWords(f: Figure | null, a: Acct): string {
  return f ? figureName(f) + " " + amount(f.value) : a.problem || "not read";
}

export function stripTotalWords(t: any) {
  return totalWords(t).replace(" ", " Available ");
}

function icon(card = false) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("class", card ? "money-card-icon" : "money-chevron");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", card ? "M2 4h12v9H2zM2 7h12M10 10h2" : "M3 6l5 5 5-5");
  svg.append(path);
  return svg;
}

function describe(el: HTMLElement, a: Acct, age: string, ...notes: (string | undefined)[]) {
  el.title = [a.label, ...notes, a.read_at, age].filter(Boolean).join(" · ");
  el.setAttribute("aria-description", el.title);
}

function pair(label: string, value: string, cls = "") {
  return h("span", { class: "money-pair" }, h("span", {}, label), " ", h("span", { class: "money-value " + cls }, value));
}

const EXPLAIN = `LIVE is real money. PAPER and DEMO are simulated. Show paper expands this list only. Choosing an account here changes the display only. This browser remembers your account, figure and P&L.

BP means buying power. Options BP applies to options. Cash and Value are separate figures. The first amount in each row is what the strip will show. Available totals use BP and Kalshi cash, with Demo under PAPER.

Open and Day show P&L. ≈ marks a calculation. Pos counts positions and Wkg counts working orders. Filled shows this program’s orders today in New York. A dash means unavailable. Reads older than 90 seconds are stale. Positions and orders can have different ages.

The strip checks saved readings every 15 seconds while visible. Broker updates vary. Open Accounts for sources and read times. Customize chips in Setup → Brokers → Accounts shown.`;

/** Build a display-only Acct view for IBKR from /api/workspace ("me" book). */
export function ibkrAcctFromDesk(d: any): Acct | null {
  const me = (d?.books ?? []).find((b: any) => b.strategy === "me");
  if (!me) return null;
  const mode = String(me.mode ?? d?.mode ?? "paper") === "live" ? "live" : "paper";
  const live = mode === "live";
  const ok = Boolean(d?.connection?.ok);
  const positions = (me.positions ?? []).map((p: any) => {
    const shares = Number(p.shares ?? 0);
    const avg = typeof p.avg_price === "number" ? p.avg_price : null;
    const last = typeof p.last_close === "number" ? p.last_close : null;
    const value = last !== null ? shares * last : null;
    const pl = avg !== null && last !== null ? (last - avg) * shares : null;
    return { symbol: p.symbol, qty: shares, avg, price: last, value, pl };
  });
  const openDollars = positions.reduce((s: number, p: any) => s + (typeof p.pl === "number" ? p.pl : 0), 0);
  const hasOpen = positions.some((p: any) => typeof p.pl === "number");
  const meOrders = (d?.orders ?? []).filter((o: any) => o.book === "me");
  const filled = meOrders.filter((o: any) => String(o.state) === "filled").length;
  const failed = meOrders.filter((o: any) => ["rejected", "cancelled"].includes(String(o.state))).length;
  const working = (me.working ?? []).map((w: any) => ({
    symbol: w.symbol,
    side: String(w.side ?? ""),
    qty: typeof w.shares === "number" ? w.shares : null,
    filled: null,
    price: typeof w.limit_price === "number" ? w.limit_price : typeof w.stop_price === "number" ? w.stop_price : null,
    kind: String(w.order_type ?? ""),
    status: String(w.status ?? "working"),
  }));
  const cash = typeof me.cash === "number" ? me.cash : null;
  const val = typeof me.value === "number" ? me.value : null;
  return {
    key: `ibkr:${mode}:me`,
    broker: "IBKR",
    mode,
    live,
    label: `IBKR ${live ? "Live" : "Paper"} (me)`,
    kind: "stock",
    read: ok,
    read_at: null,
    age_s: ok ? 0 : null,
    stale: !ok,
    problem: ok ? null : String(d?.connection?.problem ?? "IBKR Gateway disconnected"),
    available: cash ?? val,
    cash,
    figures: [
      ...(cash !== null ? [{ key: "buying_power", label: "Cash", value: cash, src: me.value_src ?? "table books (me)" }] : []),
      ...(val !== null ? [{ key: "equity", label: "Account Value", value: val, src: me.value_src ?? "table books (me)" }] : []),
    ],
    pnls: hasOpen ? [{ key: "open", label: "Open P&L", dollars: openDollars, pct: null, src: "worked out from me positions & last close", worked: true }] : [],
    positions,
    positions_read: true,
    positions_src: "table books (me)",
    working,
    working_read: true,
    working_src: "table orders (me)",
    orders: { working: working.length, filled, failed, src: "table orders (me)" },
    view: "/ticket?broker=ibkr",
    note: null,
  };
}

export function moneyStrip(): HTMLElement {
  const button = (cls: string) => h("button", { type: "button", class: "cmenu-btn " + cls, hidden: true });
  const acctBtn = button("money-acct");
  acctBtn.hidden = false;
  acctBtn.textContent = "…";
  const figBtn = button("money-figure");
  const pnlBtn = button("money-pnl");
  const ordBtn = button("money-orders");
  const ibpInline = h("span", { class: "money-inline money-ibp", hidden: true });
  const dayInline = h("span", { class: "money-inline money-day", hidden: true });
  const countInline = h("span", { class: "money-inline money-counts", hidden: true });
  const liveRead = h("span", { class: "money-live-read", hidden: true });
  const emptyStatus = h("span", { class: "money-empty dim", hidden: true });
  const age = h("span", { class: "money-age", hidden: true });
  const sums = h("a", { href: "/accounts", "data-nav": "1", class: "money-sums" }, "All Accounts ↗");
  let data: { accounts: Acct[]; totals: any[] } = { accounts: [], totals: [] };
  let deskAcct: Acct | null = null;
  let ibkrAsked = false;
  let got = Date.now();
  const since = () => (Date.now() - got) / 1000;
  let activeBroker: ActiveBroker = getActiveBroker();
  const brokerBtns = new Map<ActiveBroker, HTMLButtonElement>();
  const brokerBar = h(
    "span",
    { class: "money-brokers seg", role: "group", "aria-label": "Active broker" },
    ...ACTIVE_BROKERS.map((b) => {
      const btn = h(
        "button",
        {
          type: "button",
          class: "money-broker-btn",
          "data-broker": b.id,
          "aria-pressed": String(b.id === activeBroker),
          title: b.canTrade ? `Switch active broker to ${b.label}` : `Switch market view to ${b.label} (read-only)`,
          onclick: () => setActiveBroker(b.id),
        },
        b.name,
      ) as HTMLButtonElement;
      brokerBtns.set(b.id, btn);
      return btn;
    }),
  );
  const listed = () => data.accounts.filter((a) => !a.hidden);
  const pool = (): Acct[] => {
    if (activeBroker === "ibkr") return deskAcct ? [deskAcct] : [];
    const matched = listed().filter((a) => brokerMatchesAcct(activeBroker, a));
    if (matched.length > 0) return matched;
    if (typeof localStorage !== "undefined" && !kept(ACTIVE_BROKER_KEY)) return listed();
    return [];
  };
  const shown = (): Acct | null => {
    const items = pool();
    if (!items.length) return null;
    if (activeBroker === "ibkr") return items[0];
    const savedKey = getSavedAccountForBroker(activeBroker) ?? (kept(KEEP) && items.some((a) => a.key === kept(KEEP)) ? kept(KEEP) : null);
    return pickBrokerAccount(items, activeBroker, savedKey) ?? pickAccount(items, kept(KEEP));
  };
  const figure = (a: Acct) => pickFigure(a, kept(FIG(a.key)));
  const pnl = (a: Acct) => pickPnl(a, kept(PNL(a.key)));
  const header = (a: Acct) => {
    const line = h("span", { class: "money-row" }, identity(a));
    describe(line, a, ageWords(a, since()), figure(a)?.src);
    return line;
  };
  const group = (name: string, rows: HTMLElement[]) => h("div", { role: "menu", "aria-label": name }, ...rows);
  const item = (a: Acct, storage: string, key: string, checked: boolean, ...notes: string[]) => {
    const row = h("button", {
      type: "button",
      role: "menuitemradio",
      "aria-checked": String(checked),
      "data-choice": key,
      onclick: () => {
        if (storage === KEEP) setSavedAccountForBroker(activeBroker, key);
        else keep(storage, key);
        menus.forEach((m) => m.close(true));
        draw();
      },
    });
    describe(row, a, ageWords(a, since()), ...notes);
    return row;
  };
  const accountRow = (a: Acct, selected: Acct | null) => {
    const f = figure(a);
    const bp = availability(a);
    const compare = f && f.key !== bp.key;
    const row = item(a, KEEP, a.key, a.key === selected?.key, f?.label ?? bp.label, f?.src ?? bp.src, compare ? bp.src : "");
    row.className = "money-choice";
    const primary = pair(f ? figureName(f) : bp.label, f ? amount(f.value) : "–");
    const status = !f || !a.read ? "not read" : isOld(a, since()) ? "stale" : "";
    row.append(identity(a), " ", primary);
    if (status) row.append(" ");
    row.append(h("span", { class: "money-status" }, status));
    if (compare) {
      const second = pair(bp.label, bp.value);
      second.classList.add("money-compare");
      row.append(" ", second);
    }
    return row;
  };
  let expanded = false;
  const acctMenu = moneyPopup(acctBtn, "Accounts", (opening) => {
    const selected = shown();
    if (opening) expanded = !!selected && !selected.live;
    const all = pool();
    const live = all.filter((a) => a.live);
    const paper = all.filter((a) => !a.live);
    const rows = (accounts: Acct[]) => accounts.map((a) => accountRow(a, selected));
    const result = live.length ? [group("LIVE", rows(live))] : [];
    if (!paper.length) return result;
    const simulated = group("Paper and demo", rows(paper));
    if (live.length) {
      simulated.id = acctMenu.list.id + "-paper";
      const toggle = h("button", { type: "button", class: "money-toggle", "data-choice": "paper-toggle", "aria-controls": simulated.id });
      const sync = () => {
        simulated.hidden = !expanded;
        toggle.setAttribute("aria-expanded", String(expanded));
        clear(toggle, icon(), (expanded ? "Hide" : "Show") + " paper (" + paper.length + ")");
      };
      toggle.onclick = () => {
        expanded = !expanded;
        sync();
        acctMenu.position();
        toggle.focus({ preventScroll: true });
        if (expanded) simulated.firstElementChild?.scrollIntoView?.({ block: "nearest" });
      };
      sync();
      result.push(toggle);
    }
    return [...result, simulated];
  });
  acctMenu.list.classList.add("money-picker");
  const figMenu = moneyPopup(figBtn, "Money figures", () => {
    const a = shown();
    if (!a?.figures.length) return [];
    const current = figure(a);
    return [header(a), group("Figures", a.figures.map((f) => {
      const row = item(a, FIG(a.key), f.key, f.key === current?.key, f.label, f.src);
      row.append(pair(figureName(f), amount(f.value)));
      return row;
    }))];
  });
  const pnlMenu = moneyPopup(pnlBtn, "Profit and loss", () => {
    const a = shown();
    if (!a?.pnls.length) return [];
    const current = pnl(a);
    return [header(a), group("P&L", a.pnls.map((p) => {
      const row = item(a, PNL(a.key), p.key, p.key === current?.key, p.label, p.src);
      row.append(pair(p.label, pnlResult(p), tone(p.dollars)));
      return row;
    }))];
  });
  const ordMenu = moneyPopup(ordBtn, "Orders", () => {
    const a = shown();
    if (!a?.orders) return [];
    const o = a.orders;
    const count = (name: string, n: number) => h("span", { class: "money-row", title: o.src }, name + ": " + n);
    const rows = [header(a), count("Working Orders", o.working), count("Filled Today", o.filled), count("Canceled & Failed", o.failed)];
    if (a.view && a.broker !== "Moomoo") rows.push(h("a", { href: a.view, "data-nav": "1", class: "money-row", title: viewTitle(a) }, "View All Orders"));
    return rows;
  });
  const menus = [acctMenu, figMenu, pnlMenu, ordMenu];
  let previous: string | undefined;
  const draw = () => {
    activeBroker = getActiveBroker();
    for (const [id, b] of brokerBtns) {
      b.setAttribute("aria-pressed", String(id === activeBroker));
      b.hidden = id !== activeBroker && brokerGone(shownNow(), brokerMeta(id).label, data.accounts);
    }
    const a = shown();
    if (previous !== a?.key) menus.forEach((m) => m.close());
    previous = a?.key;
    if (activeBroker === "ibkr" && !deskAcct && !ibkrAsked) {
      ibkrAsked = true;
      void get("/api/workspace").then((wr) => {
        if (!el.isConnected || errorOf(wr)) return;
        const nextDesk = ibkrAcctFromDesk(wr.data);
        if (nextDesk) {
          deskAcct = nextDesk;
          draw();
        }
      });
    }
    acctBtn.hidden = !a;
    emptyStatus.hidden = !!a;
    if (!a) {
      const name = ACTIVE_BROKERS.find((x) => x.id === activeBroker)?.label ?? activeBroker;
      emptyStatus.textContent = data.accounts.length || deskAcct ? `${name}: not connected yet` : "Reading accounts…";
    }
    acctBtn.setAttribute("aria-disabled", String(!a));
    clear(acctBtn, icon(true), a ? identity(a) : "Accounts", a && icon());
    age.hidden = figMenu.wrap.hidden = figBtn.hidden = !a;
    const p = a && pnl(a);
    pnlMenu.wrap.hidden = pnlBtn.hidden = !p;
    ordMenu.wrap.hidden = ordBtn.hidden = !a?.orders;
    ibpInline.hidden = true;
    dayInline.hidden = true;
    countInline.hidden = true;
    liveRead.hidden = true;
    clear(ibpInline);
    clear(dayInline);
    clear(countInline);
    clear(liveRead);
    for (const btn of [acctBtn, figBtn, pnlBtn, ordBtn, age]) {
      btn.removeAttribute("title");
      btn.removeAttribute("aria-description");
      btn.removeAttribute("aria-label");
      if (btn.hidden) clear(btn);
    }
    if (!a) return fitNow(el);
    const old = isOld(a, since());
    liveRead.hidden = false;
    liveRead.className = `money-live-read ${a.live ? (old ? "is-stale" : "is-live") : "is-sim"}`;
    liveRead.textContent = a.live ? (old ? "STALE" : "LIVE READING") : a.mode === "demo" ? "DEMO" : "PAPER";
    liveRead.title = a.problem ? `${a.label}: ${a.problem}` : `${a.label} · ${ageWords(a, since())}`;
    const f = figure(a);
    const when = ageWords(a, since());
    describe(acctBtn, a, when, f?.label, f?.src);
    describe(figBtn, a, when, f?.label, f?.src);
    figBtn.setAttribute("aria-disabled", String(!f));
    clear(figBtn, f ? pair(figureName(f), amount(f.value)) : figureWords(null, a), f && icon());
    const ibp = a.figures.find((x) => x.key === "day_buying_power" || x.key === "daytrading_buying_power");
    if (ibp && ibp.key !== f?.key) {
      ibpInline.hidden = false;
      ibpInline.title = ibp.src;
      ibpInline.append(pair("IBP", amount(ibp.value)));
    }
    age.title = a.read_at ?? "";
    age.textContent = when;
    age.classList.toggle("bad", old);
    if (p) {
      describe(pnlBtn, a, when, p.label, p.src);
      pnlBtn.setAttribute("aria-label", p.label + " " + pnlResult(p));
      clear(pnlBtn, pair(SHORT[p.key] ?? p.label, pnlResult(p), tone(p.dollars)), icon());
      const dayP = a.pnls.find((x) => x.key === "day");
      if (dayP && dayP.key !== p.key) {
        dayInline.hidden = false;
        dayInline.title = dayP.src;
        dayInline.append(pair("Day", pnlResult(dayP), tone(dayP.dollars)));
      }
    }
    if (a.orders) {
      describe(ordBtn, a, when, a.orders.src);
      clear(ordBtn, pair("Filled", String(a.orders.filled)), icon());
    }
    if (a.positions_read || a.working_read) {
      const posN = a.positions_read ? String(a.positions.length) : "–";
      const wkgN = a.working_read ? String((a.working ?? []).length) : a.orders ? String(a.orders.working) : "–";
      countInline.hidden = false;
      countInline.append(pair("Pos", posN), " ", pair("Wkg", wkgN));
    }
    menus.forEach((m) => m.update());
    fitNow(el);
  };
  const el = h(
    "div",
    { class: "money-strip one-line", "aria-live": "off" },
    brokerBar,
    acctMenu.wrap,
    liveRead,
    emptyStatus,
    pnlMenu.wrap,
    dayInline,
    ordMenu.wrap,
    h("span", { class: "money-with-age" }, figMenu.wrap, ibpInline, countInline, age),
    h("span", { class: "money-end" }, sums, hint(EXPLAIN, "the money strip")),
  );
  el.append(moreButton(el, "Account"));
  fitRow(el);
  const onBroker = () => {
    if (!el.isConnected) return;
    draw();
  };
  const onDesk = (e: Event) => {
    if (!el.isConnected) return;
    const next = ibkrAcctFromDesk((e as CustomEvent).detail);
    if (next) {
      deskAcct = next;
      if (activeBroker === "ibkr") draw();
    }
  };
  if (typeof window !== "undefined") {
    window.addEventListener(BROKER_EVENT, onBroker);
    window.addEventListener("station:desk", onDesk);
  }
  let busy = false;
  // Each answer shown is newer than the last: a read asked before the Accounts page's own is dropped.
  let asked = 0;
  const look = async () => {
    if (busy || document.hidden) return;
    busy = true;
    try {
      const mine = ++asked;
      const r = await get("/api/accounts");
      if (!el.isConnected || mine !== asked) return;
      if (!errorOf(r) && Array.isArray(r.data?.accounts)) {
        data = { accounts: r.data.accounts, totals: Array.isArray(r.data.totals) ? r.data.totals : [] };
        got = Date.now();
        heard(r.data, got);
      } else {
        for (const afn of aging) afn();
      }
      draw();
    } finally {
      busy = false;
    }
  };
  void look();
  const timer = setInterval(() => {
    if (!el.isConnected) {
      closeDetachedPopup();
      if (fresh === accept) fresh = null;
      if (typeof window !== "undefined") {
        window.removeEventListener(BROKER_EVENT, onBroker);
        window.removeEventListener("station:desk", onDesk);
      }
      return clearInterval(timer);
    }
    void look();
  }, STRIP_EVERY_MS);
  const accept = (d: any) => {
    if (!el.isConnected || !Array.isArray(d?.accounts)) return;
    asked++;
    data = { accounts: d.accounts, totals: Array.isArray(d.totals) ? d.totals : [] };
    got = Date.now();
    heard(d, got);
    draw();
  };
  fresh = accept;
  return el;
}

let last: { accounts: Acct[]; at: number } | null = null;
const aging = new Set<() => void>();
const hearers = new Set<(accounts: Acct[], at: number) => void>();

function heard(d: any, at: number) {
  last = { accounts: d.accounts, at };
  if (d?.shown) setShown(d.shown);
  for (const f of [...hearers]) f(last.accounts, at);
}

/** An account whose last read shows a working order (this program's rows or the broker's read) or a position; true while nothing is read yet. */
export function holding(key: string | ((a: Acct) => boolean)): boolean {
  if (!last) return true;
  const which = typeof key === "string" ? (a: Acct) => a.key === key : key;
  return last.accounts.some((a) => which(a) && ((a.orders?.working ?? 0) > 0 || (a.working ?? []).length > 0 || a.positions.length > 0));
}

/** The strip's newest answer of GET /api/accounts, now and each time one comes: the chips read only this. */
export function onAccounts(f: (accounts: Acct[], at: number) => void, onFailedRead?: () => void): () => void {
  hearers.add(f);
  if (onFailedRead) aging.add(onFailedRead);
  if (last) f(last.accounts, last.at);
  return () => {
    hearers.delete(f);
    if (onFailedRead) aging.delete(onFailedRead);
  };
}

let fresh: ((d: any) => void) | null = null;
/** A page's own read, shown at once in the strip. A window without the strip passes it on itself. */
export function stripSees(d: any) {
  fresh ? fresh(d) : heard(d, Date.now());
}
