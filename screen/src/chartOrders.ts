import { READ_MS, errorOf, getWithin } from "./api";
import { ACTIVE_ACCT_EVENT, TRADE_PRICE_EVENT, brokerMeta, getActiveBroker, getSavedAccountForBroker, onActiveBroker, type ActiveBroker, type TradePriceDetail } from "./activeBroker";
import { NOT_FROM_HERE, askCancel, ownLine, pxWords, readRow, showIn, tell, ticketApi, ticketCancelAsk, waitOrderEnd, workWords } from "./brokercancel";
import type { ChartView, PriceMark } from "./chart";
import { bucketOf, follow, readNow, type BucketId } from "./daytrade/buckets";
import { readLiveExits, within, type ExitBroker, type ExitMode, type ExitRow, type SentRow } from "./exitapi";
import { UNHEARD_MS, attachExitLines, serverLegs } from "./exitlines";
import { accountWords } from "./exitlist";
import { exitReads, exitsOf } from "./exitrow";
import { hides, shownNow } from "./acctshown";
import { onAccounts, type Acct, type Work } from "./money";
import { cancelAnswer, cancelPost } from "./orderreq";
import {
  QUASI_EVENT,
  effectiveStopPrice,
  effectiveTargetPrice,
  loadQuasiRules,
  removeQuasiRule,
  rulesForSymbol,
  upsertQuasiRule,
  type QuasiRule,
} from "./quasistops";
import { NO_TICKET, TICKET_NOW_EVENT, askTicket, coinPrice, ticketNow, type TicketTarget } from "./stageorder";
import { detectInstrumentKind, getServerPhase, workingOrderSessionForPhase, type OrderSession } from "./tradinghours";
import { h, note, pageBanners } from "./ui";
import { webullName } from "./webullname";
import { bus } from "./windows";

/** The account of a broker whose login has several, in this mode: the one the order ticket in use is on, else the one picked; "" is its ticket's own first one. */
function pickedAccount(broker: ExitBroker, mode: ExitMode): string {
  const at = `${broker}:${mode}:`;
  const own = ticketNow()?.account;
  const key = broker === "webull" ? (own?.startsWith(at) ? own : (getSavedAccountForBroker(broker) ?? "")) : "";
  return key.startsWith(at) ? key.slice(at.length) : "";
}

export const ORDER_DRAFT_EVENT = "station:order-draft";
export const ORDERS_CHANGED_EVENT = "station:orders-changed";
export const QUICK_SELL_EVENT = "station:quick-sell";

export interface OrderDraftDetail {
  symbol: string;
  side: "BUY" | "SELL";
  qty: number;
  orderType: string;
  limitPrice: number | null;
  stopPrice?: number | null;
  stopLoss?: { mode: "price" | "pct" | "trail_pct" | "trail_dollar"; value: number } | null;
  takeProfit?: { mode: "price" | "pct" | "r_multiple"; value: number } | null;
  broker?: string;
}

export interface QuickSellDetail {
  /** Of several tickets, the one a key was pressed for. */
  owner?: Element;
  fraction: 0.5 | 1;
  symbol?: string;
  /** Where the position is, when a position's own row asked. */
  from?: TicketTarget;
  /** Set by the ticket that took it: with two open, only one does. */
  taken?: boolean;
}

let lastDraft: OrderDraftDetail | null = null;
const CANCEL_MS = 15_000;
/** One move at a time on the whole page: the ticket holds one order. */
let moving = false;
/** What the last move left in the ticket: its size and price may have been changed there since. */
let lastMove: { symbol: string; side: "BUY" | "SELL" } | null = null;
const inTicket = () => (lastDraft ? `${lastDraft.side} ${fmtMarkQty(lastDraft.qty)} ${lastDraft.symbol}` : "");

export function emitOrderDraft(d: OrderDraftDetail | null) {
  lastDraft = d && d.symbol ? { ...d, symbol: normalizeChartSym(d.symbol) } : null;
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent<OrderDraftDetail | null>(ORDER_DRAFT_EVENT, { detail: lastDraft }));
  }
}

export function emitOrdersChanged() {
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(ORDERS_CHANGED_EVENT));
  }
}

export function getLastOrderDraft(): OrderDraftDetail | null {
  return lastDraft;
}

export function normalizeChartSym(raw: string): string {
  return String(raw ?? "")
    .trim()
    .toUpperCase()
    .replace(/[\s/-]+/g, "");
}

export function sameOrderSym(a: string, b: string): boolean {
  const na = normalizeChartSym(a);
  const nb = normalizeChartSym(b);
  return Boolean(na) && na === nb;
}

export function fmtMarkPx(v: number): string {
  if (!Number.isFinite(v)) return "—";
  if (v !== 0 && Math.abs(v) < 0.01) return v.toFixed(9).replace(/0+$/, "");
  return Math.abs(v) < 1 ? v.toFixed(4) : v.toFixed(2);
}

export function fmtMarkQty(v: number | null | undefined): string {
  if (typeof v !== "number" || !Number.isFinite(v)) return "0";
  if (Math.abs(v - Math.round(v)) < 1e-6) return String(Math.round(v));
  return String(Math.round(v * 100000) / 100000);
}

export function fmtSignedDollar(v: number): string {
  const abs = Math.abs(v).toFixed(2);
  return `${v > 0 ? "+" : v < 0 ? "-" : ""}${abs}`;
}

export function computeQuickSellQty(rawQty: number, fraction: 0.5 | 1, isCrypto: boolean): number {
  if (!(rawQty > 0) || !Number.isFinite(rawQty)) return 0;
  if (fraction === 1) return rawQty;
  if (isCrypto || rawQty < 1) {
    return Math.floor(rawQty * 0.5 * 1_000_000) / 1_000_000;
  }
  if (rawQty === 1) return 1;
  return Math.max(1, Math.floor(rawQty / 2));
}

/** The browser's own rules for a stock. `server`: the server's rows its chart draws, whose stop or target is then not drawn twice. */
export function buildQuasiMarks(symbol: string, server: SentRow[] = []): PriceMark[] {
  if (!symbol) return [];
  const has = serverLegs(server, symbol);
  const rules = rulesForSymbol(symbol).filter((r) => r.state === "armed");
  const out: PriceMark[] = [];
  for (const r of rules) {
    const sl = effectiveStopPrice(r);
    if (sl !== null && sl > 0 && !has.stop) {
      const isTrail = r.stopMode === "trail_pct" || r.stopMode === "trail_dollar";
      const suffix =
        r.stopMode === "trail_pct"
          ? ` (-${r.stopValue}%)`
          : r.stopMode === "trail_dollar"
            ? ` (-$${r.stopValue})`
            : r.stopMode === "pct"
              ? ` (-${r.stopValue}%)`
              : "";
      out.push({
        key: `${isTrail ? "qs-trail" : "qs-sl"}-${r.id}`,
        price: sl,
        badge: isTrail ? "TRAIL" : "SL",
        words: `${isTrail ? "TRL" : "STP"}@${fmtMarkPx(sl)}${suffix}`,
        kind: isTrail ? "trail-stop" : "stop-loss",
        drag: true,
        cancel: true,
        src: `${r.symbol} ${r.side} ${r.qty} armed rule (drag to adjust, × to remove)`,
      });
    }
    const tp = effectiveTargetPrice(r);
    if (tp !== null && tp > 0 && !has.target) {
      const suffix =
        r.targetMode === "r_multiple"
          ? ` (${r.targetValue}R)`
          : r.targetMode === "pct"
            ? ` (+${r.targetValue}%)`
            : "";
      out.push({
        key: `qs-tp-${r.id}`,
        price: tp,
        badge: "TP",
        words: `LMT@${fmtMarkPx(tp)}${suffix}`,
        kind: "take-profit",
        drag: true,
        cancel: true,
        src: `${r.symbol} ${r.side} ${r.qty} target rule (drag to adjust, × to remove)`,
      });
    }
  }
  return out;
}

export function roundOrderPx(v: number, symbol = ""): number {
  if (!Number.isFinite(v) || v <= 0) return 0;
  if (detectInstrumentKind(symbol) === "crypto") return coinPrice(v);
  return v < 1 ? Math.round(v * 10000) / 10000 : Math.round(v * 100) / 100;
}

export function applyQuasiMarkDrag(key: string, rawPrice: number, lastPrice?: number | null): QuasiRule | null {
  const isTrail = key.startsWith("qs-trail-");
  const isSl = key.startsWith("qs-sl-");
  const isTp = key.startsWith("qs-tp-");
  if (!isTrail && !isSl && !isTp) return null;
  const id = key.slice(isTrail ? 9 : 6);
  const existing = loadQuasiRules().find((r) => r.id === id);
  const px = roundOrderPx(rawPrice, existing?.symbol);
  if (!existing || !(px > 0)) return null;

  let next: QuasiRule;
  if (isTp) {
    next = { ...existing, targetMode: "price", targetValue: px };
  } else if (isSl) {
    next = { ...existing, stopMode: "price", stopValue: px };
  } else {
    const anchor =
      existing.side === "LONG"
        ? Math.max(existing.trailHigh ?? 0, lastPrice ?? 0, existing.entryPrice)
        : Math.min(
            existing.trailLow && existing.trailLow > 0 ? existing.trailLow : Infinity,
            lastPrice && lastPrice > 0 ? lastPrice : Infinity,
            existing.entryPrice,
          );
    if (existing.stopMode === "trail_pct" && Number.isFinite(anchor) && anchor > 0) {
      const dist = existing.side === "LONG" ? anchor - px : px - anchor;
      const pct = Math.max(0.1, Math.round((dist / anchor) * 10000) / 100);
      next = { ...existing, stopValue: pct };
    } else if (existing.stopMode === "trail_dollar" && Number.isFinite(anchor) && anchor > 0) {
      const dist = existing.side === "LONG" ? anchor - px : px - anchor;
      const dollars = Math.max(detectInstrumentKind(existing.symbol) === "crypto" ? 1e-9 : 0.01, roundOrderPx(dist, existing.symbol));
      next = { ...existing, stopValue: dollars };
    } else {
      next = { ...existing, stopMode: "price", stopValue: px };
    }
  }
  upsertQuasiRule(next);
  return next;
}

export function cancelQuasiMark(key: string): boolean {
  const isTrail = key.startsWith("qs-trail-");
  const isSl = key.startsWith("qs-sl-");
  const isTp = key.startsWith("qs-tp-");
  if (!isTrail && !isSl && !isTp) return false;
  const id = key.slice(isTrail ? 9 : 6);
  const existing = loadQuasiRules().find((r) => r.id === id);
  if (!existing) return false;
  if (isTp) {
    if (existing.stopValue <= 0 && existing.stopMode !== "price") removeQuasiRule(id);
    else upsertQuasiRule({ ...existing, targetMode: "none", targetValue: 0 });
  } else {
    if (existing.targetMode === "none") removeQuasiRule(id);
    else upsertQuasiRule({ ...existing, stopMode: "price", stopValue: 0 });
  }
  return true;
}

/** A position as any broker's row gives it, or null for none. */
export function posNumbers(p: any): { qty: number; avg: number | null; pl: number | null } | null {
  const qty = Number(p?.qty ?? p?.shares ?? p?.quantity ?? 0);
  if (!Number.isFinite(qty) || Math.abs(qty) <= 0) return null;
  const given = (x: unknown) => (x == null || x === "" ? NaN : Number(x));
  const avgAt = given(p?.avg ?? p?.avg_price ?? p?.avg_cost ?? p?.average ?? p?.cost);
  const avg = Number.isFinite(avgAt) && avgAt > 0 ? avgAt : null;
  const plAt = given(p?.pl ?? p?.unrealized_pl ?? p?.open_pl);
  const pl = Number.isFinite(plAt) ? plAt : null;
  return { qty, avg, pl };
}

function workingKindShort(kind: string): string {
  const k = kind.trim().toUpperCase();
  if (k.includes("TRAIL")) return "TRL";
  if (k.includes("STOP") && k.includes("LIMIT")) return "STP-LMT";
  if (k.includes("STOP")) return "STP";
  if (k.includes("MARKET") || k === "MKT") return "MKT";
  return "LMT";
}

/** How often the stops of a place no ticket here shows are read, by all windows together: a default. */
const AWAY_MS = 10_000;

/** The stops at places the ticket on this page does not show, read only while wanted, and once for every window. */
export function exitsAway(refresh: () => void): { want(ids: BucketId[]): void; rows(): ExitRow[]; stop(): void } {
  interface Away {
    /** When any window asked last. */
    asked: number;
    rows: ExitRow[];
    /** When each row was last heard to be looked after, and the check it was heard with; null: never read. */
    heard: Map<number, { check: string | null; at: number }> | null;
  }
  const places = new Map<BucketId, Away>();
  const wires = bus("jz.exits");
  let wanted: BucketId[] = [];
  let timer: ReturnType<typeof setInterval> | null = null;
  let stopped = false;

  const placeOf = (id: BucketId): Away => {
    let p = places.get(id);
    if (!p) places.set(id, (p = { asked: 0, rows: [], heard: null }));
    return p;
  };
  function took(id: BucketId, rows: ExitRow[]) {
    const p = placeOf(id);
    const now = Date.now();
    const was = p.heard;
    p.heard = new Map(
      rows.map((r) => {
        const w = was?.get(r.id);
        // Only a stop that is on is checked again and again: one that waits for its buy, or sells, is well as long as it is read.
        return [r.id, w && r.status === "on" && r.watch === "yes" && w.check === r.checked_at ? w : { check: r.checked_at, at: now }];
      }),
    );
    p.rows = rows;
  }
  async function read(id: BucketId) {
    const b = bucketOf(id)!;
    placeOf(id).asked = Date.now();
    wires.post({ id });
    // LIVE has a list of its own, which asks nothing of the broker.
    let rows: ExitRow[] | null = null;
    if (b.live) {
      const r = await within(readLiveExits(b.broker), READ_MS);
      if (r.ok && Array.isArray(r.data.open)) rows = r.data.open;
    } else {
      const r = await getWithin(b.view, READ_MS);
      if (!errorOf(r) && Array.isArray(r.data?.exits)) rows = exitsOf(r.data, b.broker);
    }
    // Not read, or a read without its list: the last rows stay, and age into NOT CHECKED.
    if (stopped || !rows) return;
    took(id, rows);
    wires.post({ id, rows });
    refresh();
  }
  const offWires = wires.on((m) => {
    if (!m || !bucketOf(m.id)) return;
    placeOf(m.id).asked = Date.now();
    if (!Array.isArray(m.rows)) return;
    took(m.id, m.rows);
    if (wanted.includes(m.id)) refresh();
  });
  function tick() {
    // A second's grace: the timers of two windows never beat quite together.
    for (const id of wanted) if (Date.now() - placeOf(id).asked >= AWAY_MS - 1000) void read(id);
    refresh();
  }
  return {
    want(ids) {
      if (stopped) return;
      const fresh = ids.filter((id) => !wanted.includes(id));
      wanted = ids;
      for (const id of fresh) {
        const old = Date.now() - placeOf(id).asked >= AWAY_MS;
        // What was read before it was left alone says nothing of now.
        if (old) places.delete(id);
        if (!placeOf(id).heard) void read(id);
      }
      if (wanted.length && !timer) timer = setInterval(tick, AWAY_MS);
      if (!wanted.length && timer) {
        clearInterval(timer);
        timer = null;
      }
    },
    rows: () =>
      wanted.flatMap((id) => {
        const p = placeOf(id);
        return p.rows.map((r) => (Date.now() - (p.heard?.get(r.id)?.at ?? 0) > UNHEARD_MS ? { ...r, watch: "not_checked" as const } : r));
      }),
    stop() {
      stopped = true;
      wanted = [];
      if (timer) clearInterval(timer);
      timer = null;
      offWires();
    },
  };
}

export function attachChartOrders(opts: {
  chart: ChartView;
  getSymbol: () => string;
  isBusy: () => boolean;
  bannerHost?: HTMLElement;
}): { refresh: () => void; rebind: () => void; stop: () => void } {
  let latestAccts: Acct[] = [];
  let activeBroker: ActiveBroker = getActiveBroker();
  let stopped = false;
  let draftHiddenForSym = "";
  const dragPrices = new Map<string, number>();
  const workingByKey = new Map<string, { work: Work; acct: Acct }>();
  const shownSym = () => opts.chart.lastPrice()?.symbol || opts.getSymbol();
  /** Whose holdings, orders and stops are drawn: the account of the order ticket in use, or with none open every one of the broker picked. */
  const drawn = (broker: string, live: boolean, account?: string) => {
    const t = ticketNow();
    if (broker !== (t ? t.broker : activeBroker)) return false;
    if (t?.unread) return true;
    if (t && live !== t.live) return false;
    if (t?.account && account === t.account) return true;
    const key = account ?? t?.account ?? (broker === "alpaca" ? `alpaca:${live ? "live" : "paper"}` : (getSavedAccountForBroker(activeBroker) ?? ""));
    if (!t || !t.account) return !hides(shownNow(), brokerMeta(broker as ActiveBroker).label, key);
    // A broker keeps coins in an account of their own.
    return !account || (detectInstrumentKind(shownSym()) === "crypto" && !hides(shownNow(), brokerMeta(broker as ActiveBroker).label, key));
  };

  opts.chart.setSuppressStaticQuasiLines?.(true);

  const showBanner = (node: HTMLElement | null) => {
    if (opts.bannerHost) showIn(opts.bannerHost, node);
  };

  /** Stops and targets the server watches, drawn beside this chart's own lines. */
  const exits = (["alpaca", "webull"] as ExitBroker[]).flatMap((broker) => (["paper", "live"] as ExitMode[]).map((mode) => exitsAt(broker, mode)));
  function exitsAt(broker: ExitBroker, mode: ExitMode) {
    const bucket = bucketOf(`${broker}-${mode}` as BucketId)!;
    const reads = exitReads();
    let rows: ExitRow[] = [];
    let view: any = null;
    let account = "";
    let off: (() => void) | null = null;
    let box: HTMLElement | null = null;
    const lines = attachExitLines({
      chart: opts.chart,
      broker,
      mode,
      symbol: shownSym,
      rows: () => rows,
      who: (r) => accountWords(r, view),
      tag: (r) => webullName(null, r.account),
      // A place of its own: a cancel's question never takes it, nor it that one's.
      say: (nodes) => {
        box?.remove();
        box = nodes.length ? h("div", { class: "co-banner", role: "alert" }, ...nodes) : null;
        if (!box) return;
        box.dataset.keep = "";
        (opts.bannerHost?.isConnected ? opts.bannerHost : pageBanners()).prepend(box);
      },
      reread: () => readNow(bucket, account),
    });
    return {
      rows: () => rows,
      paint: () => lines.paint(),
      reread: () => off && readNow(bucket, account),
      /** Read only while its lines can be drawn. */
      follow() {
        const on = drawn(broker, mode === "live");
        const want = pickedAccount(broker, mode);
        if ((on === !!off && (!on || want === account)) || !opts.chart.markLayer) return;
        off?.();
        off = null;
        rows = [];
        view = null;
        account = want;
        if (on)
          off = follow(bucket, account, (v) => {
            view = v;
            // A read without its list says nothing of the stops: the last rows stay, and age into NOT CHECKED.
            if (Array.isArray(v?.exits)) rows = reads(v, broker, broker === "webull" ? v.account?.account_id || account : null).rows;
            refresh();
          });
        else lines.paint();
      },
      stop() {
        off?.();
        off = null;
        lines.stop();
      },
    };
  }

  function buildMarks(): PriceMark[] {
    const sym = shownSym();
    if (!sym) return [];
    const marks: PriceMark[] = [];
    workingByKey.clear();

    const matched = latestAccts.filter((a) => drawn(a.broker.toLowerCase(), a.live, a.key));
    const livePx = opts.chart.lastPrice()?.price ?? null;

    // 1. Filled position (immovable Webull blue pill)
    for (const a of matched) {
      for (const p of a.positions ?? []) {
        if (!sameOrderSym(String(p?.symbol ?? ""), sym)) continue;
        const pn = posNumbers(p);
        if (!pn || !pn.avg) continue;
        const pl = pn.pl ?? (livePx !== null ? (livePx - pn.avg) * pn.qty : null);
        marks.push({
          key: `pos-${a.key}-${normalizeChartSym(sym)}`,
          price: pn.avg,
          badge: `P: ${fmtMarkQty(pn.qty)}`,
          extra: pl !== null ? { text: ` ${fmtSignedDollar(pl)} `, cls: pl > 0 ? "up" : pl < 0 ? "down" : "" } : undefined,
          words: `@${fmtMarkPx(pn.avg)}`,
          kind: "filled-pos",
          drag: false,
          cancel: false,
          src: `${a.label} position · filled (immovable)`,
        });
      }
    }

    // 2. Working broker orders (draggable green/red pills)
    let wIdx = 0;
    for (const a of matched) {
      for (const w of a.working ?? []) {
        if (!sameOrderSym(String(w?.symbol ?? ""), sym)) continue;
        if (typeof w.price !== "number" || !Number.isFinite(w.price) || w.price <= 0) continue;
        // An order's own number, so a list that changes under a drag never swaps one order for another.
        const key = typeof w.id === "number" ? `w-${a.key}#${w.id}` : `w-${wIdx++}`;
        workingByKey.set(key, { work: w, acct: a });
        const isSell = String(w.side ?? "").toUpperCase().includes("SELL");
        const px = dragPrices.get(key) ?? w.price;
        const filled = w.filled ?? 0;
        const total = w.qty ?? 0;
        marks.push({
          key,
          price: px,
          badge: `${isSell ? "S" : "B"}: ${fmtMarkQty(filled)}/${fmtMarkQty(total)}`,
          // Dragged, it says the price it works at and the one asked for.
          words: `${workingKindShort(w.kind)}@${px === w.price ? "" : `${fmtMarkPx(w.price)} → `}${fmtMarkPx(px)}`,
          kind: isSell ? "working-sell" : "working-buy",
          drag: true,
          cancel: true,
          src: `${a.label} working order · ${w.status} (drag to stage new price, × to cancel)`,
        });
      }
    }

    // 3. Staged / draft limit order pill (draggable, hidden after user clicks × until changed)
    const draft = lastDraft;
    // While it is dragged it stays, whatever price it passes.
    const held = dragPrices.has("draft-limit");
    if (draft && sameOrderSym(draft.symbol, sym) && draft.limitPrice && draft.limitPrice > 0 && draftHiddenForSym !== `${draft.symbol}:${draft.side}:${draft.limitPrice}`) {
      const sameWorking = [...workingByKey.values()].some(
        (x) =>
          (x.work.side.toUpperCase().includes("SELL") ? "SELL" : "BUY") === draft.side &&
          typeof x.work.price === "number" &&
          roundOrderPx(x.work.price, draft.symbol) === roundOrderPx(draft.limitPrice!, draft.symbol),
      );
      if (held || !sameWorking) {
        const key = "draft-limit";
        const px = dragPrices.get(key) ?? draft.limitPrice;
        const isSell = draft.side === "SELL";
        marks.push({
          key,
          price: px,
          badge: `${isSell ? "S" : "B"}: DRAFT`,
          words: `${draft.qty > 0 ? `${fmtMarkQty(draft.qty)} ` : ""}LMT@${fmtMarkPx(px)}`,
          kind: isSell ? "working-sell" : "working-buy",
          drag: true,
          cancel: true,
          src: "Draft limit price (drag to move price in ticket, nothing is sent)",
        });
      }
    }

    // 4. Armed Quasi Stop-Loss / Trailing Stop / Take-Profit pills (draggable)
    for (const qm of buildQuasiMarks(sym, exits.flatMap((x) => x.rows()))) {
      const dragPx = dragPrices.get(qm.key);
      if (dragPx !== undefined) {
        marks.push({ ...qm, price: dragPx, words: qm.words.replace(/@[\d.]+/, `@${fmtMarkPx(dragPx)}`) });
      } else {
        marks.push(qm);
      }
    }

    return marks;
  }

  function refresh() {
    if (stopped) return;
    for (const x of exits) x.paint();
    if (opts.isBusy()) return;
    opts.chart.setMarks(buildMarks());
  }

  const brokerOf = (a: Acct) => a.broker.toLowerCase() as "webull" | "alpaca";
  const told = (words: string, tone: "good" | "warn" | "bad" | "info" = "warn") => tell(opts.bannerHost, note(words, tone));

  function confirmWorkingCancel(key: string) {
    const info = workingByKey.get(key);
    if (!info || !opts.bannerHost) return;
    const { work, acct } = info;
    if (typeof work.id !== "number") return told(NOT_FROM_HERE(brokerOf(acct)));
    askCancel(opts.bannerHost, ticketCancelAsk({ broker: brokerOf(acct), live: acct.live, id: work.id, words: workWords(work), where: acct.label }, () => !stopped), emitOrdersChanged);
  }

  /** Its question has gone, so the order is shown at the price it has. */
  const dropDrags = (but?: string) => {
    for (const k of dragPrices.keys()) if (k.startsWith("w-") && k !== but) dragPrices.delete(k);
    refresh();
  };

  /** Cancels the old order by its own number, sees it end, then puts what is left of it in the ticket at the new price. Its answer is what to say. */
  async function moveOrder(work: Work, acct: Acct, price: number, line: ReturnType<typeof ownLine>): Promise<HTMLElement[]> {
    const say = (words: string, tone: "warn" | "info" = "warn") => [note(words, tone)];
    const broker = brokerOf(acct);
    const id = work.id!;
    const total = work.qty ?? 0;
    const side: "BUY" | "SELL" = String(work.side).toUpperCase().includes("SELL") ? "SELL" : "BUY";
    const own = detectInstrumentKind(work.symbol) === "crypto" ? null : acct.key;
    const row = await readRow(broker, acct.live, id, own);
    if (!row) return say("The order could not be read, so it was not cancelled.");
    if (row.working !== true) return say("That order is no longer working: there is nothing to move.", "info");
    // Extended and overnight orders are taken only during those hours: outside the old order's, the new one goes in the hours open now.
    const hours = (): { session?: OrderSession; moved: string } => {
      const was = row.session;
      if (was !== "extended" && was !== "overnight") return { session: was ?? undefined, moved: "" };
      const phase = getServerPhase();
      const now = phase === null ? was : workingOrderSessionForPhase(phase);
      return { session: now, moved: now === was ? "" : ` The old order was for ${was} hours, which are not open now: the new one is for ${now} hours only.` };
    };
    const ask = (qty: number, dry: boolean, session = hours().session) =>
      askTicket({
        symbol: work.symbol,
        side,
        qty,
        orderType: "limit",
        limitPrice: price,
        stopPrice: null,
        session,
        runPreview: false,
        dry,
        target: { broker, live: acct.live, account: acct.key },
      });
    const can = ask(total - (work.filled ?? 0), true);
    if (!can?.ok) return say(`${can?.words ?? NO_TICKET} The order was not cancelled.`);
    const req = cancelPost(`${ticketApi(broker, acct.live)}/cancel`, { id }, () => !stopped);
    if (!req) return say("Not signed in, or the screen changed: nothing was cancelled.");
    line.show(note("Cancelling the old order, then waiting for the broker to end it…"));
    const before = inTicket();
    // With no answer in time the order itself still tells how it ended.
    const r = await Promise.race([req, new Promise<null>((late) => setTimeout(() => late(null), CANCEL_MS))]);
    emitOrdersChanged();
    if (r && (errorOf(r) || r.data?.ok !== true)) return [cancelAnswer(r), note("The old order may still be working. Nothing new was put in the ticket.", "warn")];
    // From here it goes on with the chart gone: an order asked to cancel is always followed to its end and told.
    const end = await waitOrderEnd(broker, acct.live, id, own);
    emitOrdersChanged();
    if (end.state !== "ended") return say("The cancel was asked, but the old order was not seen to end: it may still be working. Nothing new was put in the ticket.");
    if (end.filled === null) return say("The old order has ended, but how much of it filled could not be read. Nothing new was put in the ticket: look at your position first.");
    const left = Math.round((total - end.filled) * 1e9) / 1e9;
    if (left <= 0) return say("The old order filled before the cancel: there is nothing left to move.", "info");
    const part = end.filled > 0 ? ` ${fmtMarkQty(end.filled)} of ${fmtMarkQty(total)} had filled.` : "";
    const put = () => h("button", { type: "button", class: "mini primary", onclick: () => line.end(...refill()) }, "Put in ticket");
    const refill = (): HTMLElement[] => {
      const { session, moved } = hours();
      const said = ask(left, false, session);
      if (!said?.ok) return [...say(`The old order is cancelled.${part} ${said?.words ?? NO_TICKET} No order is working for it now. It was to be ${side} ${fmtMarkQty(left)} ${work.symbol} LMT ${pxWords(price)}.`), put()];
      lastMove = { symbol: work.symbol, side };
      return say(`The old order is cancelled.${part} ${said.words} is in the ticket.${moved} No order is working for it until you Preview and Send.`);
    };
    if (inTicket() === before) return refill();
    return [
      ...say(`The old order is cancelled.${part} The ticket was changed meanwhile, so it was left alone. No order is working for the old one now.`),
      put(),
    ];
  }

  async function startMove(work: Work, acct: Acct, price: number) {
    if (moving) return told("Another order is still being moved: wait for it, then move this one. Nothing was cancelled.");
    moving = true;
    const line = ownLine(opts.bannerHost, h("strong", {}, `Move ${workWords(work)} · ${acct.label}`));
    line.show(note("Checking the ticket…"));
    try {
      line.end(...(await moveOrder(work, acct, price, line)));
    } finally {
      moving = false;
    }
  }

  /** The move being asked: the order as last read, its question and the words in it. */
  let asking: { key: string; acct: string; work: Work; price: number; box: HTMLElement; words: HTMLElement; drop: () => void } | null = null;
  const askWords = (work: Work, acct: Acct, price: number) =>
    note(`Move ${workWords(work)} (${acct.label}) to ${pxWords(price)}? The old order is cancelled first, then the new one waits in the ticket for your Send.`, acct.live ? "bad" : "warn");

  /** The broker's newest word on the order asked about: changed there, the question says so; gone, it goes too. */
  function recheckMove() {
    const q = asking;
    if (!q) return;
    if (!q.box.isConnected) return q.drop();
    const acct = latestAccts.find((a) => a.key === q.acct);
    const work = acct?.working?.find((w) => w.id === q.work.id);
    if (acct && work) {
      const was = q.work;
      q.work = work;
      if (typeof work.price === "number" && roundOrderPx(work.price, work.symbol) === q.price) {
        q.drop();
        showBanner(null);
      } else if (work.price !== was.price || work.qty !== was.qty) {
        const words = askWords(work, acct, q.price);
        q.words.replaceWith(words);
        q.words = words;
      }
    } else if (acct?.working_read && !acct.stale) {
      q.drop();
      told("That order is no longer working: there is nothing to move.", "info");
    }
  }

  function confirmWorkingMove(key: string, newPrice: number) {
    const info = workingByKey.get(key);
    const oldPx = info?.work.price;
    const rounded = roundOrderPx(newPrice, info?.work.symbol);
    const reset = () => {
      if (asking?.key === key) asking = null;
      dragPrices.delete(key);
      refresh();
    };
    if (!info || !oldPx || !(rounded > 0) || rounded === roundOrderPx(oldPx, info.work.symbol)) return reset();
    const { work, acct } = info;
    dropDrags(key);
    const waiting =
      lastMove && lastDraft && sameOrderSym(lastDraft.symbol, lastMove.symbol) && lastDraft.side === lastMove.side
        ? `${inTicket()} ${lastDraft.limitPrice ? `LMT ${pxWords(lastDraft.limitPrice)}` : "MARKET"}`
        : null;
    if (typeof work.id !== "number") {
      reset();
      return told(NOT_FROM_HERE(brokerOf(acct)));
    }
    const words = askWords(work, acct, rounded);
    const box = h(
      "div",
      { class: "co-banner", role: "alert" },
      words,
      waiting ? note(`This takes the place of ${waiting} in the ticket. If you have not sent that one, send it first.`, "warn") : null,
      h(
        "div",
        { class: "co-banner-acts" },
        h(
          "button",
          {
            type: "button",
            class: "mini primary",
            onclick: () => {
              const newest = asking?.box === box ? asking.work : work;
              reset();
              showBanner(null);
              void startMove(newest, acct, rounded);
            },
          },
          "Cancel & Refill",
        ),
        h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: () => {
              reset();
              const detail: TradePriceDetail = { symbol: work.symbol, price: rounded };
              window.dispatchEvent(new CustomEvent<TradePriceDetail>(TRADE_PRICE_EVENT, { detail }));
              const said = detail.results?.[0];
              told(`${said?.words ?? "No order ticket is open on this symbol: the price was not used."} The old order is still working.`, said?.ok ? "info" : "warn");
            },
          },
          "Price Only",
        ),
        h("button", { type: "button", class: "mini", onclick: () => (reset(), showBanner(null)) }, "Reset"),
      ),
    );
    asking = { key, acct: acct.key, work, price: rounded, box, words, drop: reset };
    showBanner(box);
  }

  function bindHooks() {
    opts.chart.onMarkDrag?.((key, price) => {
      if (stopped || opts.isBusy()) return;
      const rounded = roundOrderPx(price, opts.getSymbol());
      if (!(rounded > 0)) return;
      dragPrices.set(key, rounded);
      refresh();
    });

    opts.chart.onMarkDragEdge?.((key, edge) => {
      if (stopped || opts.isBusy()) return;
      if (edge === "cut") {
        dragPrices.delete(key);
        refresh();
        return;
      }
      if (edge !== "end") return;
      const dragged = dragPrices.get(key);
      if (dragged === undefined) return;
      if (key === "draft-limit") {
        dragPrices.delete(key);
        // Into the ticket only when let go: a drag that is cut off has then changed nothing there.
        if (lastDraft && lastDraft.limitPrice !== dragged) {
          lastDraft = { ...lastDraft, limitPrice: dragged };
          window.dispatchEvent(new CustomEvent(TRADE_PRICE_EVENT, { detail: { symbol: opts.getSymbol(), price: dragged } }));
        }
        refresh();
        return;
      }
      if (key.startsWith("qs-")) {
        dragPrices.delete(key);
        applyQuasiMarkDrag(key, dragged, opts.chart.lastPrice()?.price ?? null);
        refresh();
        return;
      }
      if (key.startsWith("w-")) {
        confirmWorkingMove(key, dragged);
      }
    });

    opts.chart.onMarkCancel?.((key) => {
      if (stopped || opts.isBusy()) return;
      if (key === "draft-limit" && lastDraft) {
        draftHiddenForSym = `${lastDraft.symbol}:${lastDraft.side}:${lastDraft.limitPrice}`;
        dragPrices.delete(key);
        refresh();
        return;
      }
      if (key.startsWith("qs-")) {
        dragPrices.delete(key);
        cancelQuasiMark(key);
        refresh();
        return;
      }
      if (key.startsWith("w-")) {
        dropDrags();
        confirmWorkingCancel(key);
      }
    });

    opts.chart.onPrice?.(() => refresh());
  }

  const offAccts = onAccounts((accts) => {
    latestAccts = accts;
    refresh();
    recheckMove();
  });
  const offBroker = onActiveBroker((b) => {
    activeBroker = b;
    onTicket();
  });
  let at = JSON.stringify(ticketNow());
  /** Another broker, mode or account: a price dragged for the last one's order is not kept. */
  function onTicket() {
    const now = JSON.stringify(ticketNow());
    if (now !== at || !ticketNow()) dragPrices.clear();
    at = now;
    followExits();
    refresh();
  }
  const onQuasi = () => refresh();
  const onDraft = () => {
    draftHiddenForSym = "";
    refresh();
  };
  const onChanged = () => {
    for (const x of exits) x.reread();
    refresh();
  };
  function followExits() {
    for (const x of exits) x.follow();
  }
  // Another account of the same broker picked: its lines are drawn in place of the last one's.
  const onAcct = () => followExits();
  if (typeof window !== "undefined") {
    window.addEventListener(QUASI_EVENT, onQuasi);
    window.addEventListener(ORDER_DRAFT_EVENT, onDraft);
    window.addEventListener(ORDERS_CHANGED_EVENT, onChanged);
    window.addEventListener(ACTIVE_ACCT_EVENT, onAcct);
    window.addEventListener(TICKET_NOW_EVENT, onTicket);
  }
  bindHooks();

  followExits();
  refresh();
  return {
    refresh,
    rebind() {
      if (stopped || opts.isBusy()) return;
      bindHooks();
      refresh();
    },
    stop() {
      stopped = true;
      for (const x of exits) x.stop();
      opts.chart.setSuppressStaticQuasiLines?.(false);
      opts.chart.onMarkDrag?.(null);
      opts.chart.onMarkDragEdge?.(null);
      opts.chart.onMarkCancel?.(null);
      offAccts();
      offBroker();
      if (typeof window !== "undefined") {
        window.removeEventListener(QUASI_EVENT, onQuasi);
        window.removeEventListener(ORDER_DRAFT_EVENT, onDraft);
        window.removeEventListener(ORDERS_CHANGED_EVENT, onChanged);
        window.removeEventListener(ACTIVE_ACCT_EVENT, onAcct);
        window.removeEventListener(TICKET_NOW_EVENT, onTicket);
      }
    },
  };
}
